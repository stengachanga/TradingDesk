//! Alor OpenAPI adapter (V2-8).
//!
//! Transport: Alor OpenAPI **REST** over HTTPS with hyper + rustls (ring) and the
//! OS certificate store, the same stack as `desk-adapter-finam` (no `reqwest`).
//!
//! Contours: the dev/test contour (`https://apidev.alor.ru` + `https://oauthdev.alor.ru`)
//! is exposed as `sandbox`; the production contour (`https://api.alor.ru` +
//! `https://oauth.alor.ru`) as `live`. Both base URLs can be overridden for a local mock.
//!
//! Auth is two-stage: the user's refresh token is exchanged for a short-lived
//! JWT access token (`POST {oauth}/refresh?token=...`), and the JWT goes into the
//! `Authorization: Bearer` header. Both secrets are masked in `Debug`/`Display`
//! and never logged.
//!
//! Accounts: an Alor portfolio lives on an exchange, so the Desk `accountId` is
//! `EXCHANGE.PORTFOLIO` (for example `MOEX.D12345`); `.` is allowed in `accountId`,
//! while `:` separates the parts of an `accountKey`.

use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use desk_core::{
    price_matches_step, Account, AccountAccess, AccountKey, AccountKind, AccountMode,
    AccountProvider, AccountStatus, AccountSummary, AdapterCapabilities, AdapterFuture, ApiError,
    BrokerAdapter, BrokerEnv, BrokerId, BrokerInstrumentRef, BrokerOperation, BrokerOrder, Candle,
    CandleInterval, CanonicalInstrumentKey, ConnectionId, DecimalString, ErrorCode, Instrument,
    InstrumentKind, MarketDataProvider, ModifiedOrderRef, ModifyOrderRequest, OperationsProvider,
    OrderBookLevel, OrderBookSnapshot, OrderStatus, PlaceOrderRequest, PlacedOrderRef,
    PortfolioPosition, PortfolioView, QtyUnit, Quote, Side, TradingProvider, TradingStatus,
};
use serde_json::{json, Value};

/// Production Alor OpenAPI base URL.
pub const ALOR_BASE_URL: &str = "https://api.alor.ru";
/// Production Alor authorization server.
pub const ALOR_AUTH_URL: &str = "https://oauth.alor.ru";
/// Dev/test Alor OpenAPI base URL (exposed as `sandbox`).
pub const ALOR_DEV_BASE_URL: &str = "https://apidev.alor.ru";
/// Dev/test Alor authorization server.
pub const ALOR_DEV_AUTH_URL: &str = "https://oauthdev.alor.ru";
/// Environment variable read as a fallback refresh token for Alor connections.
pub const ALOR_TOKEN_ENV: &str = "ALOR_REFRESH_TOKEN";
/// Environment variable overriding the Alor API base URL (tests, local mock).
pub const ALOR_BASE_URL_ENV: &str = "ALOR_API_BASE_URL";
/// Environment variable overriding the Alor authorization server (tests, local mock).
pub const ALOR_AUTH_URL_ENV: &str = "ALOR_AUTH_BASE_URL";

const USER_AGENT: &str = "deskterminal.TradingDesk";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
/// Refresh the JWT this long before its `exp` (Alor JWT lives 30 minutes).
const JWT_REFRESH_MARGIN_SECS: u64 = 60;
/// Assumed JWT lifetime when the token carries no readable `exp`.
const JWT_DEFAULT_TTL_SECS: u64 = 25 * 60;
/// Circuit breaker: consecutive transport failures before opening.
const BREAKER_THRESHOLD: u32 = 3;
/// Circuit breaker: how long the circuit stays open.
const BREAKER_COOLDOWN: Duration = Duration::from_secs(15);
/// Exchanges probed for each portfolio of the token.
pub const ALOR_EXCHANGES: [&str; 2] = ["MOEX", "SPBX"];

// ---------------------------------------------------------------------------
// Secrets
// ---------------------------------------------------------------------------

/// Secret string (Alor refresh token or JWT). `Debug` and `Display` are masked.
#[derive(Clone, PartialEq, Eq)]
pub struct AlorSecret(String);

impl AlorSecret {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into().trim().to_string())
    }

    fn expose(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for AlorSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AlorSecret(***)")
    }
}

impl fmt::Display for AlorSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("***")
    }
}

// ---------------------------------------------------------------------------
// Errors and circuit breaker
// ---------------------------------------------------------------------------

fn alor_error(code: ErrorCode, message: impl Into<String>, op: &str) -> ApiError {
    ApiError::new(code, message)
        .with_detail("operation", op)
        .with_detail("brokerId", "alor")
}

/// Map an HTTP status from Alor into the unified `ApiError` envelope.
/// 401 is an auth error, 429 is reported as `Unavailable` with
/// `reason=rateLimited` (retryable), 5xx as `Unavailable`.
pub fn map_http_status(status: u16, op: &str, broker_message: Option<&str>) -> ApiError {
    let mut err = match status {
        400 => alor_error(
            ErrorCode::InvalidArgument,
            "Алор отклонил параметры запроса.",
            op,
        ),
        401 => alor_error(
            ErrorCode::Unauthenticated,
            "Refresh-токен Алора не задан, отозван или отклонён. Проверьте токен подключения.",
            op,
        ),
        403 => alor_error(
            ErrorCode::PermissionDenied,
            "У токена Алора недостаточно прав для этой операции.",
            op,
        ),
        404 => alor_error(
            ErrorCode::NotFound,
            "Запрошенный ресурс не найден у Алора.",
            op,
        ),
        409 => alor_error(ErrorCode::Rejected, "Алор отклонил операцию.", op),
        429 => alor_error(
            ErrorCode::Unavailable,
            "Превышен лимит запросов Alor OpenAPI (429). Повторите позже.",
            op,
        )
        .with_detail("reason", "rateLimited"),
        408 | 504 => alor_error(ErrorCode::Timeout, "Алор не ответил вовремя.", op),
        500 | 502 | 503 => alor_error(
            ErrorCode::Unavailable,
            "Сервис Alor OpenAPI временно недоступен.",
            op,
        ),
        _ => alor_error(ErrorCode::Internal, "Неожиданный ответ Alor OpenAPI.", op),
    };
    err = err.with_detail("httpStatus", status.to_string());
    if let Some(message) = broker_message.map(str::trim).filter(|m| !m.is_empty()) {
        let short: String = message.chars().take(200).collect();
        err = err.with_detail("brokerMessage", short);
    }
    err
}

#[derive(Debug, Default)]
struct BreakerState {
    failures: u32,
    open_until: Option<Instant>,
}

/// Per-connection circuit breaker: after `BREAKER_THRESHOLD` consecutive
/// transport failures calls fail fast with `Unavailable` for the cooldown.
#[derive(Debug, Default)]
pub struct CircuitBreaker {
    state: Mutex<BreakerState>,
}

impl CircuitBreaker {
    fn lock(&self) -> std::sync::MutexGuard<'_, BreakerState> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// `Err(Unavailable)` while the circuit is open.
    pub fn check(&self, op: &str) -> Result<(), ApiError> {
        let mut state = self.lock();
        if let Some(until) = state.open_until {
            if Instant::now() < until {
                return Err(alor_error(
                    ErrorCode::Unavailable,
                    "Подключение Алора временно отключено после серии ошибок (circuit breaker).",
                    op,
                )
                .with_detail("reason", "circuitOpen"));
            }
            state.open_until = None;
            state.failures = BREAKER_THRESHOLD - 1;
        }
        Ok(())
    }

    pub fn on_success(&self) {
        let mut state = self.lock();
        state.failures = 0;
        state.open_until = None;
    }

    /// Transport-level failure (network, timeout, 5xx, 429).
    pub fn on_failure(&self) {
        let mut state = self.lock();
        state.failures += 1;
        if state.failures >= BREAKER_THRESHOLD {
            state.open_until = Some(Instant::now() + BREAKER_COOLDOWN);
        }
    }

    pub fn is_open(&self) -> bool {
        let state = self.lock();
        state.open_until.is_some_and(|until| Instant::now() < until)
    }
}

// ---------------------------------------------------------------------------
// Account and symbol mapping
// ---------------------------------------------------------------------------

/// Split a Desk `accountId` into `(exchange, portfolio)`. Accepted forms:
/// `EXCHANGE.PORTFOLIO`, `EXCHANGE:PORTFOLIO`; a bare portfolio defaults to `MOEX`.
pub fn split_account_id(account_id: &str) -> (String, String) {
    let raw = account_id.trim();
    for sep in ['.', ':'] {
        if let Some((exchange, portfolio)) = raw.split_once(sep) {
            if !exchange.trim().is_empty() && !portfolio.trim().is_empty() {
                return (
                    exchange.trim().to_ascii_uppercase(),
                    portfolio.trim().to_string(),
                );
            }
        }
    }
    ("MOEX".to_string(), raw.to_string())
}

/// Desk `accountId` for an Alor portfolio on an exchange: `EXCHANGE.PORTFOLIO`.
pub fn alor_account_id(exchange: &str, portfolio: &str) -> String {
    format!(
        "{}.{}",
        exchange.trim().to_ascii_uppercase(),
        portfolio.trim()
    )
}

/// Alor exchange code for a public venue (`MISX`/`TQBR` → `MOEX`, `SPBX` stays).
pub fn exchange_from_venue(venue: Option<&str>) -> String {
    let v = venue.unwrap_or("").trim().to_ascii_uppercase();
    match v.as_str() {
        "" | "MISX" | "TQBR" | "MOEX" => "MOEX".to_string(),
        "SPBE" | "SPBX" => "SPBX".to_string(),
        other => other.to_string(),
    }
}

/// Public venue for an Alor exchange code.
pub fn venue_from_exchange(exchange: &str) -> String {
    let e = exchange.trim().to_ascii_uppercase();
    if e.is_empty() {
        "MOEX".to_string()
    } else {
        e
    }
}

/// Parse `EXCHANGE:SYMBOL`, `SYMBOL@EXCHANGE` or a bare symbol.
pub fn split_symbol(symbol: &str, venue: Option<&str>) -> (String, String) {
    let raw = symbol.trim();
    if let Some((exchange, ticker)) = raw.split_once(':') {
        if !exchange.is_empty() && !ticker.is_empty() {
            return (
                ticker.trim().to_ascii_uppercase(),
                exchange.trim().to_ascii_uppercase(),
            );
        }
    }
    if let Some((ticker, exchange)) = raw.split_once('@') {
        if !exchange.is_empty() {
            return (
                ticker.trim().to_ascii_uppercase(),
                exchange_from_venue(Some(exchange)),
            );
        }
    }
    (raw.to_ascii_uppercase(), exchange_from_venue(venue))
}

fn percent_encode(segment: &str) -> String {
    let mut out = String::new();
    for b in segment.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn dec(value: &Value) -> Option<String> {
    let raw = match value {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Object(map) => match map.get("value") {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Number(n)) => n.to_string(),
            _ => return None,
        },
        _ => return None,
    };
    let raw = raw.trim().to_string();
    if raw.is_empty() {
        None
    } else {
        Some(raw)
    }
}

fn field<'a>(value: &'a Value, names: &[&str]) -> Option<&'a Value> {
    names
        .iter()
        .find_map(|n| value.get(*n))
        .filter(|v| !v.is_null())
}

fn field_dec(value: &Value, names: &[&str]) -> Option<String> {
    field(value, names).and_then(dec)
}

fn field_str(value: &Value, names: &[&str]) -> Option<String> {
    field(value, names)
        .and_then(|v| match v {
            Value::String(s) => Some(s.clone()),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        })
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn decimal_opt(value: Option<String>) -> Option<DecimalString> {
    value.and_then(|s| DecimalString::parse(&s).ok())
}

fn parse_f64(text: &str) -> Option<f64> {
    text.trim().parse::<f64>().ok()
}

fn kind_from_alor(security: &Value) -> InstrumentKind {
    let t = field_str(security, &["type", "cfiCode", "cficode"])
        .unwrap_or_default()
        .to_ascii_uppercase();
    let sector = field_str(security, &["market", "sector"])
        .unwrap_or_default()
        .to_ascii_uppercase();
    if t.contains("BOND") || t.starts_with("DB") {
        InstrumentKind::Bond
    } else if t.contains("ETF") || t.contains("FUND") || t.starts_with("CE") {
        InstrumentKind::Etf
    } else if t.contains("FUT") || t.starts_with("F") && t.len() <= 6 && sector == "FORTS" {
        InstrumentKind::Future
    } else if t.contains("OPT") || (t.starts_with("O") && sector == "FORTS") {
        InstrumentKind::Option
    } else if t.contains("CURR") || sector == "CURR" {
        InstrumentKind::Currency
    } else if t.contains("INDEX") || t.contains("INDX") {
        InstrumentKind::Index
    } else if t.contains("SHARE")
        || t.contains("STOCK")
        || t.starts_with("ES")
        || t.starts_with("EP")
    {
        InstrumentKind::Share
    } else {
        InstrumentKind::Other
    }
}

fn lot_from_security(security: &Value) -> i32 {
    field_dec(security, &["lotsize", "lotSize", "lot_size"])
        .and_then(|s| parse_f64(&s))
        .map(|v| v.round() as i32)
        .filter(|v| *v > 0)
        .unwrap_or(1)
}

/// Map an Alor security (`/md/v2/Securities/...`) to the domain instrument.
pub fn map_alor_security(security: &Value, default_exchange: &str) -> Option<Instrument> {
    let ticker = field_str(security, &["symbol"])?.to_ascii_uppercase();
    let exchange = field_str(security, &["exchange"])
        .unwrap_or_else(|| default_exchange.to_string())
        .to_ascii_uppercase();
    let isin = field_str(security, &["ISIN", "isin"]).map(|s| s.to_ascii_uppercase());
    Some(Instrument {
        ticker: ticker.clone(),
        venue: venue_from_exchange(&exchange),
        name: field_str(security, &["shortname", "shortName", "description"])
            .unwrap_or_else(|| ticker.clone()),
        isin,
        figi: None,
        broker_instrument_id: None,
        class_code: field_str(security, &["primary_board", "primaryBoard", "board"]),
        kind: kind_from_alor(security),
        currency: field_str(security, &["currency"])
            .unwrap_or_default()
            .to_ascii_uppercase(),
        lot: lot_from_security(security),
        price_step: decimal_opt(field_dec(security, &["minstep", "minStep", "priceStep"])),
        trading_status: TradingStatus::Unknown,
        api_trade_available: true,
        for_qual_investor: false,
        exchange: Some(exchange),
        first_candle_at: None,
    })
}

/// Alor broker reference: `broker_symbol` is `EXCHANGE:SYMBOL` (for example `MOEX:SBER`).
pub fn alor_instrument_ref(
    instrument: &Instrument,
    exchange: &str,
) -> Result<BrokerInstrumentRef, ApiError> {
    Ok(BrokerInstrumentRef {
        broker_id: BrokerId::Alor,
        canonical: CanonicalInstrumentKey::from_instrument(instrument)?,
        ticker: instrument.ticker.clone(),
        venue: instrument.venue.clone(),
        broker_symbol: format!(
            "{}:{}",
            exchange.trim().to_ascii_uppercase(),
            instrument.ticker
        ),
        figi: None,
        instrument_uid: instrument.class_code.clone(),
        lot: instrument.lot,
        price_step: instrument.price_step.clone(),
        currency: instrument.currency.clone(),
        trading_status: instrument.trading_status,
        api_trade_available: instrument.api_trade_available,
    })
}

/// Map an Alor order status (`working`, `filled`, `canceled`, `rejected`, ...).
pub fn map_order_status(status: &str) -> OrderStatus {
    match status.trim().to_ascii_lowercase().as_str() {
        "working" | "new" | "active" => OrderStatus::New,
        "filled" => OrderStatus::Filled,
        "partiallyfilled" | "partial" => OrderStatus::PartiallyFilled,
        "canceled" | "cancelled" => OrderStatus::Cancelled,
        "rejected" => OrderStatus::Rejected,
        "expired" => OrderStatus::Expired,
        _ => OrderStatus::New,
    }
}

pub fn order_status_label(status: OrderStatus) -> &'static str {
    match status {
        OrderStatus::New => "new",
        OrderStatus::PartiallyFilled => "partiallyFilled",
        OrderStatus::Filled => "filled",
        OrderStatus::Cancelled => "cancelled",
        OrderStatus::Rejected => "rejected",
        OrderStatus::Expired => "expired",
        OrderStatus::PendingCancel => "pendingCancel",
        OrderStatus::PendingNew => "pendingNew",
    }
}

fn side_label(side: &str) -> &'static str {
    match side.trim().to_ascii_lowercase().as_str() {
        "sell" => "sell",
        "buy" => "buy",
        _ => "unknown",
    }
}

fn order_type_label(kind: &str) -> &'static str {
    match kind.trim().to_ascii_lowercase().as_str() {
        "market" => "market",
        "stop" => "stop",
        "stoplimit" => "stopLimit",
        _ => "limit",
    }
}

/// One Alor order mapped to the blotter row shape of `/api/orders`.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlorOrderRow {
    pub order_id: String,
    pub client_order_id: Option<String>,
    pub account_id: String,
    pub ticker: String,
    pub venue: String,
    pub side: String,
    pub order_type: String,
    /// Quantity in lots as reported by Alor.
    pub qty_lots: i64,
    pub filled_qty_lots: i64,
    /// Quantity in pieces (lots × lot size).
    pub qty_units: String,
    pub price: Option<String>,
    pub currency: String,
    pub status: String,
    pub cancellable: bool,
    pub created_at: Option<String>,
    /// Alor symbol `EXCHANGE:SYMBOL`.
    pub broker_symbol: String,
}

/// Format unix seconds as `YYYY-MM-DDTHH:MM:SSZ`.
pub fn iso_utc(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn time_field(value: &Value, names: &[&str]) -> Option<String> {
    let v = field(value, names)?;
    match v {
        Value::Number(n) => n.as_u64().map(|s| {
            // Alor timestamps are seconds or milliseconds.
            iso_utc(if s > 100_000_000_000 { s / 1000 } else { s })
        }),
        Value::String(s) => {
            let s = s.trim();
            if s.is_empty() {
                None
            } else if let Ok(n) = s.parse::<u64>() {
                Some(iso_utc(if n > 100_000_000_000 { n / 1000 } else { n }))
            } else {
                Some(s.to_string())
            }
        }
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Client
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct CachedJwt {
    token: AlorSecret,
    expires_at: Instant,
}

type HttpConnector =
    hyper_rustls::HttpsConnector<hyper_util::client::legacy::connect::HttpConnector>;
type HttpClient =
    hyper_util::client::legacy::Client<HttpConnector, http_body_util::Full<bytes::Bytes>>;

struct TransportError {
    timeout: bool,
}

fn install_crypto_provider() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

fn build_http_client() -> Result<HttpClient, ApiError> {
    install_crypto_provider();
    let https = hyper_rustls::HttpsConnectorBuilder::new()
        .with_provider_and_native_roots({
            #[allow(deprecated)]
            let provider = rustls::crypto::ring::default_provider();
            provider
        })
        .map_err(|_| {
            alor_error(
                ErrorCode::Internal,
                "Не удалось загрузить системные корневые сертификаты.",
                "alor_client",
            )
        })?
        .https_or_http()
        .enable_http1()
        .build();
    Ok(
        hyper_util::client::legacy::Client::builder(hyper_util::rt::TokioExecutor::new())
            .build(https),
    )
}

fn check_url(url: &str, field: &str) -> Result<String, ApiError> {
    let url = url.trim().trim_end_matches('/').to_string();
    let local = url.starts_with("http://127.0.0.1") || url.starts_with("http://localhost");
    if !(url.starts_with("https://") || local) || url.len() > 256 {
        return Err(alor_error(
            ErrorCode::InvalidArgument,
            "Адрес Алора должен быть https:// (http:// разрешён только для локального mock).",
            "alor_client",
        )
        .with_detail("field", field));
    }
    Ok(url)
}

fn env_url(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Default API and auth URLs for a connection mode.
pub fn default_urls(mode: AccountMode) -> (&'static str, &'static str) {
    match mode {
        AccountMode::Sandbox => (ALOR_DEV_BASE_URL, ALOR_DEV_AUTH_URL),
        AccountMode::Live => (ALOR_BASE_URL, ALOR_AUTH_URL),
    }
}

/// Read `exp` from a JWT payload without verifying the signature (cache TTL only).
fn jwt_ttl_secs(token: &str) -> Option<u64> {
    let payload = jwt_payload(token)?;
    let exp = payload.get("exp")?.as_u64()?;
    Some(exp.saturating_sub(now_secs()))
}

/// Decode a JWT payload without verifying the signature (claims only).
pub fn jwt_payload(token: &str) -> Option<Value> {
    let payload = token.split('.').nth(1)?;
    let bytes = base64url_decode(payload)?;
    serde_json::from_slice::<Value>(&bytes).ok()
}

fn base64url_decode(input: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut buffer: u32 = 0;
    let mut bits = 0;
    for c in input.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            b'=' => break,
            _ => return None,
        } as u32;
        buffer = (buffer << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
            buffer &= (1 << bits) - 1;
        }
    }
    Some(out)
}

/// Portfolios listed in the `portfolios` claim of an Alor JWT (space separated).
pub fn portfolios_from_jwt(token: &str) -> Vec<String> {
    jwt_payload(token)
        .and_then(|p| {
            p.get("portfolios").map(|v| match v {
                Value::String(s) => s.split_whitespace().map(str::to_string).collect::<Vec<_>>(),
                Value::Array(items) => items
                    .iter()
                    .filter_map(|i| i.as_str().map(str::to_string))
                    .collect(),
                _ => Vec::new(),
            })
        })
        .unwrap_or_default()
}

/// HTTP client for one Alor connection.
pub struct AlorClient {
    base_url: String,
    auth_url: String,
    refresh_token: AlorSecret,
    http: HttpClient,
    jwt: tokio::sync::Mutex<Option<CachedJwt>>,
    breaker: CircuitBreaker,
    lots: Mutex<HashMap<String, i32>>,
}

impl fmt::Debug for AlorClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AlorClient")
            .field("base_url", &self.base_url)
            .field("auth_url", &self.auth_url)
            .field("refresh_token", &self.refresh_token)
            .finish()
    }
}

impl AlorClient {
    async fn send(
        &self,
        method: http::Method,
        url: &str,
        authorization: Option<&str>,
        extra_headers: &[(&str, String)],
        body: Option<&Value>,
        op: &str,
    ) -> Result<(u16, Value), ApiError> {
        let mut builder = http::Request::builder()
            .method(method)
            .uri(url)
            .header(http::header::USER_AGENT, USER_AGENT)
            .header(http::header::ACCEPT, "application/json");
        if let Some(token) = authorization {
            builder = builder.header(http::header::AUTHORIZATION, format!("Bearer {token}"));
        }
        for (name, value) in extra_headers {
            builder = builder.header(*name, value.as_str());
        }
        let payload = if let Some(body) = body {
            builder = builder.header(http::header::CONTENT_TYPE, "application/json");
            serde_json::to_vec(body).unwrap_or_default()
        } else {
            Vec::new()
        };
        let request = builder
            .body(http_body_util::Full::new(bytes::Bytes::from(payload)))
            .map_err(|_| {
                alor_error(
                    ErrorCode::Internal,
                    "Не удалось собрать HTTP-запрос к Алору.",
                    op,
                )
            })?;
        let response = match tokio::time::timeout(REQUEST_TIMEOUT, self.http.request(request)).await
        {
            Ok(Ok(response)) => response,
            Ok(Err(_)) => {
                return Err(self.transport_error(&TransportError { timeout: false }, op));
            }
            Err(_) => {
                return Err(self.transport_error(&TransportError { timeout: true }, op));
            }
        };
        let status = response.status().as_u16();
        let bytes = match tokio::time::timeout(
            REQUEST_TIMEOUT,
            http_body_util::BodyExt::collect(response.into_body()),
        )
        .await
        {
            Ok(Ok(collected)) => collected.to_bytes(),
            Ok(Err(_)) => {
                return Err(self.transport_error(&TransportError { timeout: false }, op));
            }
            Err(_) => {
                return Err(self.transport_error(&TransportError { timeout: true }, op));
            }
        };
        let value = serde_json::from_slice::<Value>(&bytes).unwrap_or_else(|_| {
            let text = String::from_utf8_lossy(&bytes).trim().to_string();
            if text.is_empty() {
                Value::Null
            } else {
                json!({ "message": text })
            }
        });
        Ok((status, value))
    }

    /// `mode` selects the contour unless explicit URLs are given.
    pub fn new(
        refresh_token: impl Into<String>,
        mode: AccountMode,
        base_url: Option<&str>,
        auth_url: Option<&str>,
    ) -> Result<Self, ApiError> {
        install_crypto_provider();
        let (default_base, default_auth) = default_urls(mode);
        let base = base_url
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| env_url(ALOR_BASE_URL_ENV))
            .unwrap_or_else(|| default_base.to_string());
        let auth = auth_url
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| env_url(ALOR_AUTH_URL_ENV))
            .unwrap_or_else(|| default_auth.to_string());
        let base_url = check_url(&base, "endpoint")?;
        let auth_url = check_url(&auth, "authEndpoint")?;
        let http = build_http_client()?;
        Ok(Self {
            base_url,
            auth_url,
            refresh_token: AlorSecret::new(refresh_token),
            http,
            jwt: tokio::sync::Mutex::new(None),
            breaker: CircuitBreaker::default(),
            lots: Mutex::new(HashMap::new()),
        })
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    pub fn auth_url(&self) -> &str {
        &self.auth_url
    }

    pub fn breaker(&self) -> &CircuitBreaker {
        &self.breaker
    }

    fn transport_error(&self, err: &TransportError, op: &str) -> ApiError {
        self.breaker.on_failure();
        if err.timeout {
            alor_error(ErrorCode::Timeout, "Алор не ответил вовремя.", op)
        } else {
            alor_error(ErrorCode::Unavailable, "Нет связи с Alor OpenAPI.", op)
        }
    }

    fn broker_message(body: &Value) -> Option<String> {
        field_str(body, &["message", "error", "error_description"])
    }

    /// Exchange the refresh token for a JWT (cached until shortly before `exp`).
    pub async fn jwt(&self, op: &str) -> Result<AlorSecret, ApiError> {
        let mut guard = self.jwt.lock().await;
        if let Some(cached) = guard.as_ref() {
            if Instant::now() < cached.expires_at {
                return Ok(cached.token.clone());
            }
        }
        if self.refresh_token.is_empty() {
            return Err(alor_error(
                ErrorCode::Unauthenticated,
                "Для подключения Алора не задан refresh-токен.",
                op,
            ));
        }
        self.breaker.check(op)?;
        let url = format!(
            "{}/refresh?token={}",
            self.auth_url,
            percent_encode(self.refresh_token.expose())
        );
        let (status, body) = self
            .send(http::Method::POST, &url, None, &[], None, op)
            .await?;
        if status != 200 {
            if status >= 500 || status == 429 {
                self.breaker.on_failure();
            }
            // A rejected refresh token is an auth error even if Alor answers 400.
            let status = if status == 400 { 401 } else { status };
            return Err(map_http_status(
                status,
                op,
                Self::broker_message(&body).as_deref(),
            ));
        }
        let token = field_str(&body, &["AccessToken", "accessToken", "access_token"])
            .ok_or_else(|| alor_error(ErrorCode::Internal, "Алор не вернул JWT.", op))?;
        self.breaker.on_success();
        let ttl = jwt_ttl_secs(&token).unwrap_or(JWT_DEFAULT_TTL_SECS);
        let ttl = ttl.saturating_sub(JWT_REFRESH_MARGIN_SECS).max(5);
        let secret = AlorSecret::new(token);
        *guard = Some(CachedJwt {
            token: secret.clone(),
            expires_at: Instant::now() + Duration::from_secs(ttl),
        });
        Ok(secret)
    }

    async fn invalidate_jwt(&self) {
        *self.jwt.lock().await = None;
    }

    /// Authorized request with one JWT refresh on 401.
    async fn call(
        &self,
        method: http::Method,
        path: &str,
        body: Option<Value>,
        extra_headers: &[(&str, String)],
        op: &str,
    ) -> Result<Value, ApiError> {
        for attempt in 0..2 {
            let jwt = self.jwt(op).await?;
            self.breaker.check(op)?;
            let (status, value) = self
                .send(
                    method.clone(),
                    &format!("{}{}", self.base_url, path),
                    Some(jwt.expose()),
                    extra_headers,
                    body.as_ref(),
                    op,
                )
                .await?;
            if status == 401 && attempt == 0 {
                self.invalidate_jwt().await;
                continue;
            }
            if (200..300).contains(&status) {
                self.breaker.on_success();
                return Ok(value);
            }
            if status >= 500 || status == 429 {
                self.breaker.on_failure();
            }
            return Err(map_http_status(
                status,
                op,
                Self::broker_message(&value).as_deref(),
            ));
        }
        Err(map_http_status(401, op, None))
    }

    fn cached_lot(&self, symbol: &str) -> Option<i32> {
        self.lots
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(symbol)
            .copied()
    }

    async fn security(&self, exchange: &str, symbol: &str) -> Result<Value, ApiError> {
        let body = self
            .call(
                http::Method::GET,
                &format!(
                    "/md/v2/Securities/{}/{}",
                    percent_encode(exchange),
                    percent_encode(symbol)
                ),
                None,
                &[],
                "get_instrument",
            )
            .await?;
        if body.is_array() {
            return body
                .as_array()
                .and_then(|a| a.first().cloned())
                .ok_or_else(|| {
                    alor_error(
                        ErrorCode::NotFound,
                        "Инструмент не найден у Алора.",
                        "get_instrument",
                    )
                });
        }
        Ok(body)
    }
}

// ---------------------------------------------------------------------------
// Adapter
// ---------------------------------------------------------------------------

/// Capabilities of the Alor adapter. The dev contour is `sandbox`; trading is
/// gated by the per-connection live opt-in. Operations history is not loaded yet.
pub const fn alor_capabilities() -> AdapterCapabilities {
    AdapterCapabilities {
        quotes: true,
        orderbook: true,
        candles: true,
        accounts: true,
        portfolio: true,
        orders: true,
        modify_orders: true,
        sandbox: true,
        live_trading: false,
        operations_history: false,
        trades_history: true,
    }
}

/// One Alor connection behind the `BrokerAdapter` traits.
#[derive(Clone)]
pub struct AlorAdapter {
    connection_id: ConnectionId,
    mode: AccountMode,
    client: Arc<AlorClient>,
    live_opt_in: Arc<std::sync::atomic::AtomicBool>,
    /// Preferred portfolio hint (`portfolio` or `EXCHANGE:portfolio`).
    portfolio_hint: Option<String>,
}

impl fmt::Debug for AlorAdapter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AlorAdapter")
            .field("connection_id", &self.connection_id)
            .field("mode", &self.mode)
            .field("client", &self.client)
            .field("live_opt_in", &self.live_opt_in())
            .finish()
    }
}

/// Full instrument facts from Alor, including the broker reference.
#[derive(Clone, Debug)]
pub struct AlorInstrument {
    pub instrument: Instrument,
    pub reference: BrokerInstrumentRef,
    pub exchange: String,
}

fn request_id() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("{nanos}-{n}")
}

impl AlorAdapter {
    pub fn new(
        connection_id: ConnectionId,
        mode: AccountMode,
        refresh_token: impl Into<String>,
        base_url: Option<&str>,
        auth_url: Option<&str>,
    ) -> Result<Self, ApiError> {
        Ok(Self {
            connection_id,
            mode,
            client: Arc::new(AlorClient::new(refresh_token, mode, base_url, auth_url)?),
            live_opt_in: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            portfolio_hint: None,
        })
    }

    pub fn with_portfolio_hint(mut self, hint: Option<String>) -> Self {
        self.portfolio_hint = hint.filter(|h| !h.trim().is_empty());
        self
    }

    /// Mirror of the connection's live opt-in (backend sets it before place/cancel).
    pub fn set_live_opt_in(&self, enabled: bool) {
        self.live_opt_in
            .store(enabled, std::sync::atomic::Ordering::SeqCst);
    }

    pub fn live_opt_in(&self) -> bool {
        self.live_opt_in.load(std::sync::atomic::Ordering::SeqCst)
    }

    pub fn client(&self) -> &AlorClient {
        &self.client
    }

    fn check_account(&self, account: &AccountKey, op: &str) -> Result<(), ApiError> {
        if account.broker_id() != BrokerId::Alor || account.connection_id() != &self.connection_id {
            return Err(ApiError::new(
                ErrorCode::AccountMismatch,
                "accountKey принадлежит другому подключению или брокеру.",
            )
            .with_detail("operation", op)
            .with_detail("accountKey", account.to_canonical_string()));
        }
        Ok(())
    }

    fn require_live(&self, op: &str) -> Result<(), ApiError> {
        if self.live_opt_in() {
            Ok(())
        } else {
            Err(alor_error(
                ErrorCode::LiveDisabled,
                "Торговля выключена для этого подключения Алора.",
                op,
            )
            .with_detail("connectionId", self.connection_id.as_str()))
        }
    }

    /// Resolve a public ticker (+ venue) to full Alor instrument facts.
    pub async fn resolve_instrument(
        &self,
        ticker: &str,
        venue: Option<&str>,
    ) -> Result<AlorInstrument, ApiError> {
        if ticker.trim().is_empty() {
            return Err(alor_error(
                ErrorCode::InvalidArgument,
                "Не указан тикер инструмента.",
                "get_instrument",
            ));
        }
        let (symbol, exchange) = split_symbol(ticker, venue);
        let security = self.client.security(&exchange, &symbol).await?;
        let instrument = map_alor_security(&security, &exchange).ok_or_else(|| {
            alor_error(
                ErrorCode::NotFound,
                "Инструмент не найден у Алора.",
                "get_instrument",
            )
            .with_detail("ticker", &symbol)
        })?;
        self.client
            .lots
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(format!("{exchange}:{symbol}"), instrument.lot.max(1));
        let reference = alor_instrument_ref(&instrument, &exchange)?;
        Ok(AlorInstrument {
            instrument,
            reference,
            exchange,
        })
    }

    /// Search Alor securities (`GET /md/v2/Securities?query=`).
    pub async fn search(
        &self,
        query: &str,
        limit: Option<usize>,
    ) -> Result<Vec<Instrument>, ApiError> {
        let q = query.trim().to_ascii_uppercase();
        if q.is_empty() {
            return Err(alor_error(
                ErrorCode::InvalidArgument,
                "Пустой поисковый запрос.",
                "find_instruments",
            ));
        }
        let limit = limit.unwrap_or(20).clamp(1, 100);
        let body = self
            .client
            .call(
                http::Method::GET,
                &format!(
                    "/md/v2/Securities?query={}&limit={}",
                    percent_encode(&q),
                    (limit * 2).min(100)
                ),
                None,
                &[],
                "find_instruments",
            )
            .await?;
        let rows = body.as_array().cloned().unwrap_or_default();
        let mut ranked: Vec<(u8, Instrument)> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for row in &rows {
            let Some(instrument) = map_alor_security(row, "MOEX") else {
                continue;
            };
            if !seen.insert(format!("{}:{}", instrument.venue, instrument.ticker)) {
                continue;
            }
            let isin = instrument.isin.clone().unwrap_or_default();
            let name = instrument.name.to_ascii_uppercase();
            let rank = if instrument.ticker == q {
                0
            } else if instrument.ticker.starts_with(&q) {
                1
            } else if isin == q {
                2
            } else if instrument.ticker.contains(&q) || name.contains(&q) {
                3
            } else {
                4
            };
            ranked.push((rank, instrument));
        }
        ranked.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.ticker.cmp(&b.1.ticker)));
        Ok(ranked.into_iter().take(limit).map(|(_, i)| i).collect())
    }

    /// Portfolios of the token, from the JWT `portfolios` claim.
    async fn portfolios(&self) -> Result<Vec<String>, ApiError> {
        let jwt = self.client.jwt("get_accounts").await?;
        let mut portfolios = portfolios_from_jwt(jwt.expose());
        if let Some(hint) = &self.portfolio_hint {
            let (_, portfolio) = split_account_id(hint);
            if !portfolios.iter().any(|p| p == &portfolio) {
                portfolios.push(portfolio);
            }
        }
        portfolios.retain(|p| !p.trim().is_empty());
        portfolios.dedup();
        Ok(portfolios)
    }

    /// Accounts of this connection: one per (exchange, portfolio) that answers.
    pub async fn accounts(&self) -> Result<Vec<Account>, ApiError> {
        let portfolios = self.portfolios().await?;
        if portfolios.is_empty() {
            return Err(alor_error(
                ErrorCode::NotFound,
                "В токене Алора нет портфелей.",
                "get_accounts",
            ));
        }
        let hint_exchange = self
            .portfolio_hint
            .as_ref()
            .and_then(|h| (h.contains('.') || h.contains(':')).then(|| split_account_id(h).0));
        let mut out = Vec::new();
        let mut last_error: Option<ApiError> = None;
        for portfolio in &portfolios {
            for exchange in ALOR_EXCHANGES {
                if hint_exchange.as_deref().is_some_and(|e| e != exchange) {
                    continue;
                }
                // Derivatives portfolios (75xxxxx) and FX portfolios (Gxxxxx) trade on MOEX only.
                if exchange != "MOEX" && !portfolio.starts_with('D') && !portfolio.starts_with('S')
                {
                    continue;
                }
                let probe = self
                    .client
                    .call(
                        http::Method::GET,
                        &format!(
                            "/md/v2/clients/{}/{}/summary",
                            percent_encode(exchange),
                            percent_encode(portfolio)
                        ),
                        None,
                        &[],
                        "get_accounts",
                    )
                    .await;
                match probe {
                    Ok(_) => {
                        let kind = if portfolio.starts_with('D') || portfolio.starts_with('S') {
                            AccountKind::Brokerage
                        } else {
                            AccountKind::Other
                        };
                        out.push(Account {
                            account_id: alor_account_id(exchange, portfolio),
                            name: format!("{portfolio} · {exchange}"),
                            kind,
                            broker_env: match self.mode {
                                AccountMode::Sandbox => BrokerEnv::Sandbox,
                                AccountMode::Live => BrokerEnv::Prod,
                            },
                            status: AccountStatus::Active,
                            access: AccountAccess::Full,
                        });
                    }
                    Err(err) if err.code == ErrorCode::NotFound => {}
                    Err(err) if matches!(err.code, ErrorCode::PermissionDenied) => {}
                    Err(err) => last_error = Some(err),
                }
            }
        }
        if out.is_empty() {
            if let Some(err) = last_error {
                return Err(err);
            }
        }
        Ok(out)
    }

    async fn lot_for(&self, exchange: &str, symbol: &str) -> i32 {
        let key = format!("{exchange}:{symbol}");
        if let Some(lot) = self.client.cached_lot(&key) {
            return lot;
        }
        match self.client.security(exchange, symbol).await {
            Ok(security) => {
                let lot = lot_from_security(&security);
                self.client
                    .lots
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .insert(key, lot);
                lot
            }
            Err(_) => 1,
        }
    }

    /// Portfolio snapshot in the `/api/portfolio` JSON shape.
    pub async fn portfolio_json(&self, account_id: &str) -> Result<Value, ApiError> {
        let (exchange, portfolio) = split_account_id(account_id);
        let summary = self
            .client
            .call(
                http::Method::GET,
                &format!(
                    "/md/v2/clients/{}/{}/summary",
                    percent_encode(&exchange),
                    percent_encode(&portfolio)
                ),
                None,
                &[],
                "get_portfolio",
            )
            .await?;
        let positions_body = self
            .client
            .call(
                http::Method::GET,
                &format!(
                    "/md/v2/Clients/{}/{}/positions",
                    percent_encode(&exchange),
                    percent_encode(&portfolio)
                ),
                None,
                &[],
                "get_portfolio",
            )
            .await?;
        let mut balances = Vec::new();
        let mut positions = Vec::new();
        for item in positions_body.as_array().cloned().unwrap_or_default() {
            let symbol = field_str(&item, &["symbol"]).unwrap_or_default();
            let is_currency = item
                .get("isCurrency")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
                || symbol.eq_ignore_ascii_case("RUB")
                || symbol.eq_ignore_ascii_case("USD")
                || symbol.eq_ignore_ascii_case("EUR")
                || symbol.eq_ignore_ascii_case("CNY");
            if is_currency {
                let total = field_dec(&item, &["qtyUnits", "qty"]).unwrap_or_else(|| "0".into());
                balances.push(json!({
                    "currency": symbol.to_ascii_uppercase(),
                    "available": total,
                    "blocked": "0",
                    "total": total,
                }));
                continue;
            }
            let qty = field_dec(&item, &["qtyUnits", "qty"]).unwrap_or_else(|| "0".into());
            if parse_f64(&qty).map(|v| v == 0.0).unwrap_or(false) {
                continue;
            }
            let item_exchange = field_str(&item, &["exchange"]).unwrap_or_else(|| exchange.clone());
            positions.push(json!({
                "accountId": alor_account_id(&exchange, &portfolio),
                "ticker": symbol.to_ascii_uppercase(),
                "venue": venue_from_exchange(&item_exchange),
                "kind": "unknown",
                "qty": qty,
                "avgPrice": field_dec(&item, &["avgPrice"]),
                "currentPrice": field_dec(&item, &["currentPrice"]),
                "currency": "",
                "expectedYield": field_dec(&item, &["unrealisedPl", "unrealizedPl"]),
                "dailyYield": field_dec(&item, &["dailyUnrealisedPl"]),
                "blocked": false,
                "brokerSymbol": format!("{}:{}", item_exchange.to_ascii_uppercase(), symbol.to_ascii_uppercase()),
            }));
        }
        let valuation = field_dec(
            &summary,
            &[
                "portfolioLiquidationValue",
                "portfolioEvaluation",
                "liquidationValue",
            ],
        )
        .unwrap_or_else(|| "0".into());
        Ok(json!({
            "accountId": alor_account_id(&exchange, &portfolio),
            "valuation": valuation,
            "valuationCurrency": "RUB",
            "totalShares": null,
            "totalBonds": null,
            "totalEtf": null,
            "totalCurrencies": null,
            "totalFutures": null,
            "expectedYieldPct": field_dec(&summary, &["profitRate"]),
            "dailyYield": field_dec(&summary, &["profit"]),
            "dailyYieldPct": null,
            "balances": balances,
            "positions": positions,
        }))
    }

    /// Orders of one account mapped to blotter rows.
    pub async fn order_rows(&self, account: &AccountKey) -> Result<Vec<AlorOrderRow>, ApiError> {
        self.check_account(account, "get_orders")?;
        let (exchange, portfolio) = split_account_id(account.account_id());
        let body = self
            .client
            .call(
                http::Method::GET,
                &format!(
                    "/md/v2/clients/{}/{}/orders",
                    percent_encode(&exchange),
                    percent_encode(&portfolio)
                ),
                None,
                &[],
                "get_orders",
            )
            .await?;
        let mut rows = Vec::new();
        for order in body.as_array().cloned().unwrap_or_default() {
            let symbol = field_str(&order, &["symbol"])
                .unwrap_or_default()
                .to_ascii_uppercase();
            let order_exchange =
                field_str(&order, &["exchange"]).unwrap_or_else(|| exchange.clone());
            let qty = field_dec(&order, &["qty", "quantity"])
                .and_then(|s| parse_f64(&s))
                .unwrap_or(0.0);
            let filled = field_dec(&order, &["filledQtyBatch", "filled", "filledQty"])
                .and_then(|s| parse_f64(&s))
                .unwrap_or(0.0);
            let mut status = map_order_status(&field_str(&order, &["status"]).unwrap_or_default());
            if status == OrderStatus::New && filled > 0.0 && filled < qty {
                status = OrderStatus::PartiallyFilled;
            }
            let lot = if symbol.is_empty() {
                1
            } else {
                self.lot_for(&order_exchange, &symbol).await
            };
            let cancellable = matches!(status, OrderStatus::New | OrderStatus::PartiallyFilled);
            rows.push(AlorOrderRow {
                order_id: field_str(&order, &["id", "orderNumber"]).unwrap_or_default(),
                client_order_id: None,
                account_id: alor_account_id(&exchange, &portfolio),
                ticker: symbol.clone(),
                venue: venue_from_exchange(&order_exchange),
                side: side_label(&field_str(&order, &["side"]).unwrap_or_default()).into(),
                order_type: order_type_label(&field_str(&order, &["type"]).unwrap_or_default())
                    .into(),
                qty_lots: qty.round() as i64,
                filled_qty_lots: filled.round() as i64,
                qty_units: ((qty * lot.max(1) as f64).round() as i64).to_string(),
                price: field_dec(&order, &["price"]),
                currency: String::new(),
                status: order_status_label(status).into(),
                cancellable,
                created_at: time_field(&order, &["transTime", "time"]),
                broker_symbol: format!("{}:{symbol}", order_exchange.to_ascii_uppercase()),
            });
        }
        Ok(rows)
    }

    fn idempotency_headers(
        portfolio: &str,
        client_order_id: Option<&str>,
    ) -> Vec<(&'static str, String)> {
        let id = client_order_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(request_id);
        let value = format!("{portfolio};{id}");
        vec![("X-REQID", value.clone()), ("X-ALOR-REQHEADER", value)]
    }

    fn placed_id(response: &Value) -> String {
        field_str(response, &["orderNumber", "orderId", "id"]).unwrap_or_default()
    }

    /// Place a limit order. Alor `quantity` is in lots.
    pub async fn place_limit(
        &self,
        account: &AccountKey,
        instrument: &AlorInstrument,
        side: Side,
        qty_lots: u32,
        price: &str,
        client_order_id: Option<&str>,
    ) -> Result<PlacedOrderRef, ApiError> {
        self.check_account(account, "place_order")?;
        self.require_live("place_order")?;
        if instrument.reference.broker_id != BrokerId::Alor {
            return Err(ApiError::new(
                ErrorCode::AccountMismatch,
                "Инструмент задан правилами другого брокера.",
            )
            .with_detail("operation", "place_order"));
        }
        if qty_lots == 0 {
            return Err(alor_error(
                ErrorCode::LotSize,
                "Количество лотов должно быть больше нуля.",
                "place_order",
            ));
        }
        let price_dec = DecimalString::parse(price).map_err(|_| {
            alor_error(
                ErrorCode::InvalidArgument,
                "Некорректная цена.",
                "place_order",
            )
        })?;
        if price.trim().starts_with('-') || parse_f64(price).map(|v| v <= 0.0).unwrap_or(true) {
            return Err(alor_error(
                ErrorCode::InvalidArgument,
                "Цена лимитной заявки должна быть положительной.",
                "place_order",
            ));
        }
        if let Some(step) = instrument.reference.price_step.as_ref() {
            if !price_matches_step(&price_dec, step).unwrap_or(false) {
                return Err(alor_error(
                    ErrorCode::PriceStep,
                    "Цена не кратна шагу цены инструмента у Алора.",
                    "place_order",
                )
                .with_detail("priceStep", step.as_str()));
            }
        }
        let (exchange, portfolio) = split_account_id(account.account_id());
        let exchange = if instrument.exchange.is_empty() {
            exchange
        } else {
            instrument.exchange.clone()
        };
        let price_value = parse_f64(price).unwrap_or(0.0);
        let body = json!({
            "side": match side { Side::Buy => "buy", Side::Sell => "sell" },
            "quantity": qty_lots,
            "price": price_value,
            "instrument": { "symbol": instrument.instrument.ticker, "exchange": exchange },
            "user": { "portfolio": portfolio },
            "timeInForce": "oneday",
        });
        let headers = Self::idempotency_headers(&portfolio, client_order_id);
        let response = self
            .client
            .call(
                http::Method::POST,
                "/commandapi/warptrans/TRADE/v2/client/orders/actions/limit",
                Some(body),
                &headers,
                "place_order",
            )
            .await?;
        Ok(PlacedOrderRef {
            order_id: Self::placed_id(&response),
            account_key: account.clone(),
            status: OrderStatus::New,
        })
    }

    /// Place a market order. Alor `quantity` is in lots.
    pub async fn place_market(
        &self,
        account: &AccountKey,
        instrument: &AlorInstrument,
        side: Side,
        qty_lots: u32,
        client_order_id: Option<&str>,
    ) -> Result<PlacedOrderRef, ApiError> {
        self.check_account(account, "place_order")?;
        self.require_live("place_order")?;
        if qty_lots == 0 {
            return Err(alor_error(
                ErrorCode::LotSize,
                "Количество лотов должно быть больше нуля.",
                "place_order",
            ));
        }
        let (account_exchange, portfolio) = split_account_id(account.account_id());
        let exchange = if instrument.exchange.is_empty() {
            account_exchange
        } else {
            instrument.exchange.clone()
        };
        let body = json!({
            "side": match side { Side::Buy => "buy", Side::Sell => "sell" },
            "quantity": qty_lots,
            "instrument": { "symbol": instrument.instrument.ticker, "exchange": exchange },
            "user": { "portfolio": portfolio },
        });
        let headers = Self::idempotency_headers(&portfolio, client_order_id);
        let response = self
            .client
            .call(
                http::Method::POST,
                "/commandapi/warptrans/TRADE/v2/client/orders/actions/market",
                Some(body),
                &headers,
                "place_order",
            )
            .await?;
        Ok(PlacedOrderRef {
            order_id: Self::placed_id(&response),
            account_key: account.clone(),
            status: OrderStatus::New,
        })
    }

    /// Modify a working limit order via native Alor OpenAPI
    /// `PUT /commandapi/warptrans/TRADE/v2/client/orders/actions/limit/{orderId}`.
    #[allow(clippy::too_many_arguments)]
    pub async fn modify_limit(
        &self,
        account: &AccountKey,
        order_id: &str,
        instrument: &AlorInstrument,
        side: Side,
        qty_lots: u32,
        filled_qty_lots: u32,
        price: &str,
        client_order_id: Option<&str>,
    ) -> Result<ModifiedOrderRef, ApiError> {
        self.check_account(account, "modify_order")?;
        self.require_live("modify_order")?;
        if instrument.reference.broker_id != BrokerId::Alor {
            return Err(ApiError::new(
                ErrorCode::AccountMismatch,
                "Инструмент задан правилами другого брокера.",
            )
            .with_detail("operation", "modify_order"));
        }
        let order_id = order_id.trim();
        if order_id.is_empty() {
            return Err(alor_error(
                ErrorCode::InvalidArgument,
                "Не указан orderId.",
                "modify_order",
            ));
        }
        if qty_lots == 0 {
            return Err(alor_error(
                ErrorCode::LotSize,
                "Количество лотов должно быть больше нуля.",
                "modify_order",
            ));
        }
        if qty_lots < filled_qty_lots {
            return Err(alor_error(
                ErrorCode::InvalidArgument,
                "Новое количество лотов меньше уже исполненного объёма.",
                "modify_order",
            ));
        }
        let price_dec = DecimalString::parse(price).map_err(|_| {
            alor_error(
                ErrorCode::InvalidArgument,
                "Некорректная цена.",
                "modify_order",
            )
        })?;
        if price.trim().starts_with('-') || parse_f64(price).map(|v| v <= 0.0).unwrap_or(true) {
            return Err(alor_error(
                ErrorCode::InvalidArgument,
                "Цена лимитной заявки должна быть положительной.",
                "modify_order",
            ));
        }
        if let Some(step) = instrument.reference.price_step.as_ref() {
            if !price_matches_step(&price_dec, step).unwrap_or(false) {
                return Err(alor_error(
                    ErrorCode::PriceStep,
                    "Цена не кратна шагу цены инструмента у Алора.",
                    "modify_order",
                )
                .with_detail("priceStep", step.as_str()));
            }
        }
        let (exchange, portfolio) = split_account_id(account.account_id());
        let exchange = if instrument.exchange.is_empty() {
            exchange
        } else {
            instrument.exchange.clone()
        };
        let price_value = parse_f64(price).unwrap_or(0.0);
        let body = json!({
            "side": match side { Side::Buy => "buy", Side::Sell => "sell" },
            "quantity": qty_lots,
            "price": price_value,
            "instrument": { "symbol": instrument.instrument.ticker, "exchange": exchange },
            "user": { "portfolio": portfolio },
            "timeInForce": "oneday",
        });
        let headers = Self::idempotency_headers(&portfolio, client_order_id);
        let response = self
            .client
            .call(
                http::Method::PUT,
                &format!(
                    "/commandapi/warptrans/TRADE/v2/client/orders/actions/limit/{}",
                    percent_encode(order_id)
                ),
                Some(body),
                &headers,
                "modify_order",
            )
            .await?;
        let new_id = Self::placed_id(&response);
        Ok(ModifiedOrderRef {
            order_id: if new_id.is_empty() {
                order_id.to_string()
            } else {
                new_id
            },
            previous_order_id: order_id.to_string(),
            account_key: account.clone(),
            status: OrderStatus::New,
            qty_lots,
            price: price_dec,
        })
    }

    pub async fn cancel(&self, account: &AccountKey, order_id: &str) -> Result<(), ApiError> {
        self.check_account(account, "cancel_order")?;
        self.require_live("cancel_order")?;
        if order_id.trim().is_empty() {
            return Err(alor_error(
                ErrorCode::InvalidArgument,
                "Не указан orderId.",
                "cancel_order",
            ));
        }
        let (exchange, portfolio) = split_account_id(account.account_id());
        self.client
            .call(
                http::Method::DELETE,
                &format!(
                    "/commandapi/warptrans/TRADE/v2/client/orders/{}?portfolio={}&exchange={}&stop=false",
                    percent_encode(order_id.trim()),
                    percent_encode(&portfolio),
                    percent_encode(&exchange)
                ),
                None,
                &[],
                "cancel_order",
            )
            .await?;
        Ok(())
    }
}

impl MarketDataProvider for AlorAdapter {
    fn find_instruments<'a>(
        &'a self,
        query: &'a str,
        limit: Option<usize>,
    ) -> AdapterFuture<'a, Result<Vec<Instrument>, ApiError>> {
        Box::pin(self.search(query, limit))
    }

    fn get_instrument<'a>(
        &'a self,
        ticker: &'a str,
        venue: Option<&'a str>,
    ) -> AdapterFuture<'a, Result<Instrument, ApiError>> {
        Box::pin(async move { Ok(self.resolve_instrument(ticker, venue).await?.instrument) })
    }

    fn get_quote<'a>(
        &'a self,
        ticker: &'a str,
        venue: Option<&'a str>,
    ) -> AdapterFuture<'a, Result<Quote, ApiError>> {
        Box::pin(async move {
            let (symbol, exchange) = split_symbol(ticker, venue);
            let body = self
                .client
                .call(
                    http::Method::GET,
                    &format!(
                        "/md/v2/Securities/{}/quotes",
                        percent_encode(&format!("{exchange}:{symbol}"))
                    ),
                    None,
                    &[],
                    "get_quote",
                )
                .await?;
            let quote = body
                .as_array()
                .and_then(|a| a.first().cloned())
                .unwrap_or(body.clone());
            if quote.is_null() {
                return Err(alor_error(
                    ErrorCode::NotFound,
                    "Котировка не найдена у Алора.",
                    "get_quote",
                ));
            }
            Ok(Quote {
                ticker: symbol,
                venue: venue_from_exchange(&exchange),
                last: decimal_opt(field_dec(&quote, &["last_price", "lastPrice", "last"])),
                bid: decimal_opt(field_dec(&quote, &["bid"])),
                ask: decimal_opt(field_dec(&quote, &["ask"])),
                trading_status: TradingStatus::Unknown,
                qty_unit: QtyUnit::Lot,
                as_of: time_field(&quote, &["last_price_timestamp", "timestamp", "time"])
                    .unwrap_or_default(),
            })
        })
    }

    fn get_orderbook<'a>(
        &'a self,
        ticker: &'a str,
        venue: Option<&'a str>,
        depth: i32,
    ) -> AdapterFuture<'a, Result<OrderBookSnapshot, ApiError>> {
        Box::pin(async move {
            let (symbol, exchange) = split_symbol(ticker, venue);
            let depth = if depth <= 0 { 10 } else { depth.min(50) };
            let body = self
                .client
                .call(
                    http::Method::GET,
                    &format!(
                        "/md/v2/orderbooks/{}/{}?depth={depth}",
                        percent_encode(&exchange),
                        percent_encode(&symbol)
                    ),
                    None,
                    &[],
                    "get_orderbook",
                )
                .await?;
            let levels = |name: &str| -> Vec<OrderBookLevel> {
                body.get(name)
                    .and_then(|v| v.as_array())
                    .map(|rows| {
                        rows.iter()
                            .filter_map(|row| {
                                let price = field_dec(row, &["price"])?;
                                let qty = field_dec(row, &["volume", "qty"])
                                    .unwrap_or_else(|| "0".into());
                                Some(OrderBookLevel { price, qty })
                            })
                            .take(depth as usize)
                            .collect()
                    })
                    .unwrap_or_default()
            };
            Ok(OrderBookSnapshot {
                ticker: symbol,
                venue: venue_from_exchange(&exchange),
                depth,
                bids: levels("bids"),
                asks: levels("asks"),
            })
        })
    }

    fn get_candles<'a>(
        &'a self,
        ticker: &'a str,
        venue: Option<&'a str>,
        interval: CandleInterval,
    ) -> AdapterFuture<'a, Result<Vec<Candle>, ApiError>> {
        Box::pin(async move {
            let (symbol, exchange) = split_symbol(ticker, venue);
            let (tf, span_secs) = match interval {
                CandleInterval::M1 => ("60", 3 * 86_400),
                CandleInterval::M5 => ("300", 7 * 86_400),
                CandleInterval::M15 => ("900", 14 * 86_400),
                CandleInterval::H1 => ("3600", 28 * 86_400),
                CandleInterval::D1 => ("D", 360 * 86_400),
                CandleInterval::W1 => ("W", 5 * 360 * 86_400),
            };
            let now = now_secs();
            let body = self
                .client
                .call(
                    http::Method::GET,
                    &format!(
                        "/md/v2/history?symbol={}&exchange={}&tf={tf}&from={}&to={}",
                        percent_encode(&symbol),
                        percent_encode(&exchange),
                        now.saturating_sub(span_secs),
                        now + 60
                    ),
                    None,
                    &[],
                    "get_candles",
                )
                .await?;
            let mut out = Vec::new();
            for bar in body
                .get("history")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default()
            {
                let parse = |k: &str| decimal_opt(field_dec(&bar, &[k]));
                let (Some(open), Some(high), Some(low), Some(close)) =
                    (parse("open"), parse("high"), parse("low"), parse("close"))
                else {
                    continue;
                };
                out.push(Candle {
                    ticker: symbol.clone(),
                    venue: venue_from_exchange(&exchange),
                    interval,
                    open,
                    high,
                    low,
                    close,
                    volume: parse("volume").unwrap_or_else(|| DecimalString::parse("0").unwrap()),
                    time: time_field(&bar, &["time"]).unwrap_or_default(),
                    is_complete: true,
                });
            }
            Ok(out)
        })
    }
}

impl AccountProvider for AlorAdapter {
    fn list_accounts(&self) -> AdapterFuture<'_, Result<Vec<AccountSummary>, ApiError>> {
        Box::pin(async move {
            let accounts = self.accounts().await?;
            accounts
                .iter()
                .map(|a| {
                    AccountSummary::from_account(&self.connection_id, BrokerId::Alor, self.mode, a)
                })
                .collect()
        })
    }

    fn get_portfolio<'a>(
        &'a self,
        account: &'a AccountKey,
    ) -> AdapterFuture<'a, Result<PortfolioView, ApiError>> {
        Box::pin(async move {
            self.check_account(account, "get_portfolio")?;
            let body = self.portfolio_json(account.account_id()).await?;
            let positions = body
                .get("positions")
                .and_then(|v| v.as_array())
                .map(|rows| {
                    rows.iter()
                        .map(|p| PortfolioPosition {
                            ticker: field_str(p, &["ticker"]).unwrap_or_default(),
                            venue: field_str(p, &["venue"]).unwrap_or_default(),
                            qty: field_dec(p, &["qty"]).unwrap_or_else(|| "0".into()),
                            currency: field_str(p, &["currency"]).unwrap_or_default(),
                        })
                        .collect()
                })
                .unwrap_or_default();
            Ok(PortfolioView {
                account_key: account.clone(),
                valuation: field_dec(&body, &["valuation"]).unwrap_or_else(|| "0".into()),
                valuation_currency: "RUB".into(),
                positions,
            })
        })
    }
}

impl TradingProvider for AlorAdapter {
    fn list_orders<'a>(
        &'a self,
        account: &'a AccountKey,
    ) -> AdapterFuture<'a, Result<Vec<BrokerOrder>, ApiError>> {
        Box::pin(async move {
            let rows = self.order_rows(account).await?;
            Ok(rows
                .into_iter()
                .map(|row| BrokerOrder {
                    order_id: row.order_id,
                    account_key: account.clone(),
                    ticker: row.ticker,
                    venue: row.venue,
                    side: match row.side.as_str() {
                        "sell" => Side::Sell,
                        _ => Side::Buy,
                    },
                    qty_lots: row.qty_lots,
                    filled_qty_lots: row.filled_qty_lots,
                    price: row.price,
                    status: match row.status.as_str() {
                        "filled" => OrderStatus::Filled,
                        "partiallyFilled" => OrderStatus::PartiallyFilled,
                        "cancelled" => OrderStatus::Cancelled,
                        "rejected" => OrderStatus::Rejected,
                        "expired" => OrderStatus::Expired,
                        _ => OrderStatus::New,
                    },
                    created_at: row.created_at,
                })
                .collect())
        })
    }

    fn place_limit_order(
        &self,
        request: PlaceOrderRequest,
    ) -> AdapterFuture<'_, Result<PlacedOrderRef, ApiError>> {
        Box::pin(async move {
            self.check_account(&request.account, "place_order")?;
            self.require_live("place_order")?;
            if request.instrument.broker_id != BrokerId::Alor {
                return Err(ApiError::new(
                    ErrorCode::AccountMismatch,
                    "Инструмент задан правилами другого брокера.",
                )
                .with_detail("operation", "place_order"));
            }
            let facts = self
                .resolve_instrument(&request.instrument.broker_symbol, None)
                .await?;
            self.place_limit(
                &request.account,
                &facts,
                request.side,
                request.qty_lots,
                request.price.as_str(),
                request.client_order_id.as_deref(),
            )
            .await
        })
    }

    fn cancel_order<'a>(
        &'a self,
        account: &'a AccountKey,
        order_id: &'a str,
    ) -> AdapterFuture<'a, Result<(), ApiError>> {
        Box::pin(self.cancel(account, order_id))
    }

    fn modify_limit_order(
        &self,
        request: ModifyOrderRequest,
    ) -> AdapterFuture<'_, Result<ModifiedOrderRef, ApiError>> {
        Box::pin(async move {
            self.check_account(&request.account, "modify_order")?;
            self.require_live("modify_order")?;
            if request.instrument.broker_id != BrokerId::Alor {
                return Err(ApiError::new(
                    ErrorCode::AccountMismatch,
                    "Инструмент задан правилами другого брокера.",
                )
                .with_detail("operation", "modify_order"));
            }
            let facts = self
                .resolve_instrument(&request.instrument.broker_symbol, None)
                .await?;
            self.modify_limit(
                &request.account,
                &request.order_id,
                &facts,
                request.side,
                request.qty_lots,
                request.filled_qty_lots,
                request.price.as_str(),
                request.client_order_id.as_deref(),
            )
            .await
        })
    }
}

impl AlorAdapter {
    /// Fetch executed trades/fills from Alor `GET /md/v2/clients/{exchange}/{portfolio}/trades` (R-11).
    pub async fn trade_rows(
        &self,
        account: &AccountKey,
    ) -> Result<Vec<desk_core::BrokerTrade>, ApiError> {
        self.check_account(account, "list_trades")?;
        let (exchange, portfolio) = split_account_id(account.account_id());
        let body = self
            .client
            .call(
                http::Method::GET,
                &format!(
                    "/md/v2/clients/{}/{}/trades",
                    percent_encode(&exchange),
                    percent_encode(&portfolio)
                ),
                None,
                &[],
                "list_trades",
            )
            .await?;
        let mut out = Vec::new();
        for item in body.as_array().cloned().unwrap_or_default() {
            let trade_id = field_str(&item, &["id", "tradeNo"])
                .unwrap_or_default()
                .trim()
                .to_string();
            if trade_id.is_empty() {
                continue;
            }
            let symbol = field_str(&item, &["symbol"])
                .unwrap_or_default()
                .to_ascii_uppercase();
            if symbol.is_empty() {
                continue;
            }
            let trade_exchange =
                field_str(&item, &["exchange"]).unwrap_or_else(|| exchange.clone());
            let venue = venue_from_exchange(&trade_exchange);
            let side = match side_label(&field_str(&item, &["side"]).unwrap_or_default()) {
                "sell" => Side::Sell,
                _ => Side::Buy,
            };
            let qty =
                field_dec(&item, &["qtyUnits", "qty", "qtyBatch"]).unwrap_or_else(|| "0".into());
            let price = field_dec(&item, &["price"]).unwrap_or_else(|| "0".into());
            let fee = field_dec(&item, &["commission", "fee"])
                .map(|s| s.trim_start_matches('-').to_string())
                .filter(|s| !s.is_empty() && s != "0");
            let currency = field_str(&item, &["currency"])
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "RUB".into())
                .to_ascii_uppercase();
            let executed_at = time_field(&item, &["date", "time", "transTime"])
                .unwrap_or_else(|| "1970-01-01T00:00:00Z".into());
            let order_id = field_str(&item, &["orderno", "orderNumber", "orderId"])
                .filter(|s| !s.trim().is_empty());
            let canonical = desk_core::CanonicalInstrumentKey::ticker_venue(&symbol, &venue)
                .map(|k| k.to_canonical_string())
                .unwrap_or_else(|_| format!("tv:{symbol}@{venue}"));
            out.push(desk_core::BrokerTrade {
                trade_id,
                account_key: account.clone(),
                order_id,
                canonical_instrument: canonical,
                ticker: symbol,
                venue,
                side,
                qty,
                price,
                currency,
                fee,
                executed_at,
                source: "alor:trades".to_string(),
            });
        }
        Ok(out)
    }
}

impl OperationsProvider for AlorAdapter {
    fn list_operations<'a>(
        &'a self,
        account: &'a AccountKey,
    ) -> AdapterFuture<'a, Result<Vec<BrokerOperation>, ApiError>> {
        Box::pin(async move {
            self.check_account(account, "list_operations")?;
            Err(alor_error(
                ErrorCode::AdapterUnavailable,
                "История операций Алора пока не загружается; снимки портфеля сохраняются.",
                "list_operations",
            ))
        })
    }

    fn list_trades<'a>(
        &'a self,
        account: &'a AccountKey,
    ) -> AdapterFuture<'a, Result<Vec<desk_core::BrokerTrade>, ApiError>> {
        Box::pin(self.trade_rows(account))
    }
}

impl BrokerAdapter for AlorAdapter {
    fn broker_id(&self) -> BrokerId {
        BrokerId::Alor
    }
    fn connection_id(&self) -> &ConnectionId {
        &self.connection_id
    }
    fn mode(&self) -> AccountMode {
        self.mode
    }
    fn capabilities(&self) -> AdapterCapabilities {
        alor_capabilities()
    }
}
