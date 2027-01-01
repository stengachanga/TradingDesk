//! Finam Trade API adapter (V2-5).
//!
//! Transport: Finam Trade API **REST** gateway (`https://api.finam.ru`), which
//! mirrors the gRPC services one-to-one. REST keeps the build free of `protoc`
//! and of generated gRPC stubs; HTTPS uses hyper + rustls (ring) and the OS certificate store.
//!
//! Auth is two-stage: the user's secret API token is exchanged for a short-lived
//! JWT (`POST /v1/sessions`), and the JWT goes into the `Authorization` header.
//! Both secrets are masked in `Debug`/`Display` and never logged.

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

/// Production Finam Trade API REST base URL (demo accounts use the same host).
pub const FINAM_BASE_URL: &str = "https://api.finam.ru";
/// `source_app_id` sent with the secret -> JWT exchange.
pub const FINAM_SOURCE_APP_ID: &str = "deskterminal.TradingDesk";
/// Environment variable read as a fallback secret for Finam connections.
pub const FINAM_TOKEN_ENV: &str = "FINAM_API_TOKEN";
/// Environment variable overriding the Finam base URL (tests, local mock).
pub const FINAM_BASE_URL_ENV: &str = "FINAM_API_BASE_URL";

const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
/// Refresh the JWT this long before its `exp`.
const JWT_REFRESH_MARGIN_SECS: u64 = 60;
/// Assumed JWT lifetime when the token carries no readable `exp`.
const JWT_DEFAULT_TTL_SECS: u64 = 10 * 60;
/// Assets list cache lifetime.
const ASSETS_TTL: Duration = Duration::from_secs(10 * 60);
/// Circuit breaker: consecutive transport failures before opening.
const BREAKER_THRESHOLD: u32 = 3;
/// Circuit breaker: how long the circuit stays open.
const BREAKER_COOLDOWN: Duration = Duration::from_secs(15);

// ---------------------------------------------------------------------------
// Secrets
// ---------------------------------------------------------------------------

/// Secret string (Finam secret token or JWT). `Debug` and `Display` are masked.
#[derive(Clone, PartialEq, Eq)]
pub struct FinamSecret(String);

impl FinamSecret {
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

impl fmt::Debug for FinamSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("FinamSecret(***)")
    }
}

impl fmt::Display for FinamSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("***")
    }
}

// ---------------------------------------------------------------------------
// Errors and circuit breaker
// ---------------------------------------------------------------------------

fn finam_error(code: ErrorCode, message: impl Into<String>, op: &str) -> ApiError {
    ApiError::new(code, message)
        .with_detail("operation", op)
        .with_detail("brokerId", "finam")
}

/// Map an HTTP status from Finam into the unified `ApiError` envelope.
/// 429 is reported as `Unavailable` with `reason=rateLimited` (retryable).
pub fn map_http_status(status: u16, op: &str, broker_message: Option<&str>) -> ApiError {
    let mut err = match status {
        400 => finam_error(
            ErrorCode::InvalidArgument,
            "Finam отклонил параметры запроса.",
            op,
        ),
        401 => finam_error(
            ErrorCode::Unauthenticated,
            "Секретный токен Финама не задан, истёк или отклонён. Проверьте токен подключения.",
            op,
        ),
        403 => finam_error(
            ErrorCode::PermissionDenied,
            "У токена Финама недостаточно прав для этой операции.",
            op,
        ),
        404 => finam_error(
            ErrorCode::NotFound,
            "Запрошенный ресурс не найден у Финама.",
            op,
        ),
        409 => finam_error(ErrorCode::Rejected, "Финам отклонил операцию.", op),
        429 => finam_error(
            ErrorCode::Unavailable,
            "Превышен лимит запросов Finam Trade API (429). Повторите позже.",
            op,
        )
        .with_detail("reason", "rateLimited"),
        408 | 504 => finam_error(ErrorCode::Timeout, "Финам не ответил вовремя.", op),
        500 | 502 | 503 => finam_error(
            ErrorCode::Unavailable,
            "Сервис Finam Trade API временно недоступен.",
            op,
        ),
        _ => finam_error(
            ErrorCode::Internal,
            "Неожиданный ответ Finam Trade API.",
            op,
        ),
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
                return Err(finam_error(
                    ErrorCode::Unavailable,
                    "Подключение Финама временно отключено после серии ошибок (circuit breaker).",
                    op,
                )
                .with_detail("reason", "circuitOpen"));
            }
            // Half-open: allow a probe.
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
// Symbol mapping
// ---------------------------------------------------------------------------

/// Public venue for a Finam MIC: `MISX` (Moscow Exchange) is `MOEX` in Desk Terminal.
pub fn venue_from_mic(mic: &str) -> String {
    let mic = mic.trim().to_ascii_uppercase();
    match mic.as_str() {
        "MISX" => "MOEX".to_string(),
        _ => mic,
    }
}

/// Finam MIC for a public venue (`MOEX` -> `MISX`).
pub fn mic_from_venue(venue: &str) -> String {
    let venue = venue.trim().to_ascii_uppercase();
    match venue.as_str() {
        "MOEX" | "TQBR" => "MISX".to_string(),
        _ => venue,
    }
}

/// Finam symbol `ticker@mic` for a public `ticker` + `venue`.
pub fn finam_symbol(ticker: &str, venue: Option<&str>) -> String {
    let ticker = ticker.trim();
    if let Some((t, m)) = ticker.split_once('@') {
        return format!(
            "{}@{}",
            t.trim().to_ascii_uppercase(),
            m.trim().to_ascii_uppercase()
        );
    }
    let mic = mic_from_venue(venue.unwrap_or("MOEX"));
    format!("{}@{}", ticker.to_ascii_uppercase(), mic)
}

/// Split `ticker@mic` into (`ticker`, `mic`).
pub fn split_symbol(symbol: &str) -> (String, String) {
    match symbol.trim().split_once('@') {
        Some((t, m)) => (t.trim().to_ascii_uppercase(), m.trim().to_ascii_uppercase()),
        None => (symbol.trim().to_ascii_uppercase(), "MISX".to_string()),
    }
}

fn percent_encode(segment: &str) -> String {
    let mut out = String::new();
    for b in segment.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~' | b'@') {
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

fn decimal_opt(value: Option<&Value>) -> Option<DecimalString> {
    value
        .and_then(dec)
        .and_then(|s| DecimalString::parse(&s).ok())
}

fn parse_f64(text: &str) -> Option<f64> {
    text.trim().parse::<f64>().ok()
}

/// Format a decimal without trailing zeros (max 9 fractional digits).
fn fmt_decimal(value: f64) -> String {
    let mut s = format!("{value:.9}");
    if s.contains('.') {
        while s.ends_with('0') {
            s.pop();
        }
        if s.ends_with('.') {
            s.pop();
        }
    }
    if s == "-0" {
        s = "0".into();
    }
    s
}

fn money_units_nanos(value: &Value) -> Option<String> {
    let units = value.get("units").and_then(|u| match u {
        Value::String(s) => s.parse::<i128>().ok(),
        Value::Number(n) => n.as_i64().map(i128::from),
        _ => None,
    });
    let nanos = value.get("nanos").and_then(|n| n.as_i64()).unwrap_or(0);
    match (units, nanos) {
        (None, 0) => None,
        (u, n) => {
            let u = u.unwrap_or(0);
            let negative = u < 0 || n < 0;
            let whole = u.abs();
            let frac = n.abs();
            let mut s = if frac == 0 {
                whole.to_string()
            } else {
                let mut f = format!("{frac:09}");
                while f.ends_with('0') {
                    f.pop();
                }
                format!("{whole}.{f}")
            };
            if negative {
                s.insert(0, '-');
            }
            Some(s)
        }
    }
}

fn kind_from_finam(kind: &str) -> InstrumentKind {
    let k = kind.trim().to_ascii_uppercase();
    if k.contains("EQUIT") || k.contains("SHARE") || k == "STOCK" || k == "STOCKS" {
        InstrumentKind::Share
    } else if k.contains("BOND") {
        InstrumentKind::Bond
    } else if k.contains("ETF") || k.contains("FUND") {
        InstrumentKind::Etf
    } else if k.contains("FUTURE") {
        InstrumentKind::Future
    } else if k.contains("OPTION") {
        InstrumentKind::Option
    } else if k.contains("CURRENC") || k.contains("FOREX") {
        InstrumentKind::Currency
    } else if k.contains("INDEX") || k.contains("INDICE") {
        InstrumentKind::Index
    } else {
        InstrumentKind::Other
    }
}

/// Price step of a Finam asset: `min_step / 10^decimals`; when `min_step` is 0
/// the step depends on price (`price_step.step`).
pub fn finam_price_step(asset: &Value) -> Option<String> {
    let min_step = asset.get("min_step").and_then(|v| match v {
        Value::String(s) => s.trim().parse::<i128>().ok(),
        Value::Number(n) => n.as_i64().map(i128::from),
        _ => None,
    });
    let decimals = asset
        .get("decimals")
        .and_then(|v| v.as_i64())
        .unwrap_or(0)
        .clamp(0, 12) as u32;
    if let Some(step) = min_step {
        if step > 0 {
            let value = step as f64 / 10f64.powi(decimals as i32);
            return Some(fmt_decimal(value));
        }
    }
    asset
        .get("price_step")
        .and_then(|p| p.get("step"))
        .and_then(dec)
}

fn lot_from_asset(asset: &Value) -> i32 {
    asset
        .get("lot_size")
        .and_then(dec)
        .and_then(|s| parse_f64(&s))
        .map(|v| v.round() as i32)
        .filter(|v| *v > 0)
        .unwrap_or(1)
}

/// Map a Finam asset (list row or GetAsset response) to the domain instrument.
pub fn map_finam_asset(asset: &Value) -> Option<Instrument> {
    let symbol = asset
        .get("symbol")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let ticker = asset
        .get("ticker")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .or_else(|| symbol.as_deref().map(|s| split_symbol(s).0))?;
    let mic = asset
        .get("mic")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .or_else(|| symbol.as_deref().map(|s| split_symbol(s).1))
        .unwrap_or_else(|| "MISX".into());
    let isin = asset
        .get("isin")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_uppercase());
    let archived = asset
        .get("is_archived")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    Some(Instrument {
        ticker: ticker.trim().to_ascii_uppercase(),
        venue: venue_from_mic(&mic),
        name: asset
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or(&ticker)
            .to_string(),
        isin,
        figi: None,
        broker_instrument_id: asset.get("id").and_then(|v| match v {
            Value::String(s) => Some(s.clone()),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        }),
        class_code: asset
            .get("board")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        kind: kind_from_finam(asset.get("type").and_then(|v| v.as_str()).unwrap_or("")),
        currency: asset
            .get("quote_currency")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_ascii_uppercase(),
        lot: if asset.get("lot_size").is_some() {
            lot_from_asset(asset)
        } else {
            0
        },
        price_step: finam_price_step(asset).and_then(|s| DecimalString::parse(&s).ok()),
        trading_status: if archived {
            TradingStatus::Closed
        } else {
            TradingStatus::Unknown
        },
        api_trade_available: !archived,
        for_qual_investor: false,
        exchange: Some(mic.trim().to_ascii_uppercase()),
        first_candle_at: None,
    })
}

/// Finam broker reference: `broker_symbol` is `ticker@mic` (for example `SBER@MISX`).
pub fn finam_instrument_ref(
    instrument: &Instrument,
    mic: &str,
) -> Result<BrokerInstrumentRef, ApiError> {
    let mic = mic.trim().to_ascii_uppercase();
    Ok(BrokerInstrumentRef {
        broker_id: BrokerId::Finam,
        canonical: CanonicalInstrumentKey::from_instrument(instrument)?,
        ticker: instrument.ticker.clone(),
        venue: instrument.venue.clone(),
        broker_symbol: format!("{}@{}", instrument.ticker, mic),
        figi: None,
        instrument_uid: instrument.broker_instrument_id.clone(),
        lot: instrument.lot,
        price_step: instrument.price_step.clone(),
        currency: instrument.currency.clone(),
        trading_status: instrument.trading_status,
        api_trade_available: instrument.api_trade_available,
    })
}

pub fn map_order_status(status: &str) -> OrderStatus {
    match status.trim() {
        "ORDER_STATUS_NEW" | "ORDER_STATUS_WATCHING" | "ORDER_STATUS_WAIT" => OrderStatus::New,
        "ORDER_STATUS_PARTIALLY_FILLED" => OrderStatus::PartiallyFilled,
        "ORDER_STATUS_FILLED"
        | "ORDER_STATUS_EXECUTED"
        | "ORDER_STATUS_SL_EXECUTED"
        | "ORDER_STATUS_TP_EXECUTED" => OrderStatus::Filled,
        "ORDER_STATUS_PENDING_CANCEL" => OrderStatus::PendingCancel,
        "ORDER_STATUS_CANCELED" | "ORDER_STATUS_CANCELLED" | "ORDER_STATUS_DONE_FOR_DAY" => {
            OrderStatus::Cancelled
        }
        "ORDER_STATUS_REJECTED"
        | "ORDER_STATUS_DENIED_BY_BROKER"
        | "ORDER_STATUS_REJECTED_BY_EXCHANGE"
        | "ORDER_STATUS_FAILED"
        | "ORDER_STATUS_DISABLED" => OrderStatus::Rejected,
        "ORDER_STATUS_EXPIRED" => OrderStatus::Expired,
        "ORDER_STATUS_PENDING_NEW" | "ORDER_STATUS_FORWARDING" => OrderStatus::PendingNew,
        _ => OrderStatus::New,
    }
}

/// Blotter status string used by the HTTP/MCP order rows.
pub fn order_status_label(status: OrderStatus) -> &'static str {
    match status {
        OrderStatus::PendingNew => "pendingNew",
        OrderStatus::New => "new",
        OrderStatus::PartiallyFilled => "partiallyFilled",
        OrderStatus::Filled => "filled",
        OrderStatus::PendingCancel => "pendingCancel",
        OrderStatus::Cancelled => "cancelled",
        OrderStatus::Rejected => "rejected",
        OrderStatus::Expired => "expired",
    }
}

fn side_label(side: &str) -> &'static str {
    match side {
        "SIDE_BUY" => "buy",
        "SIDE_SELL" => "sell",
        _ => "unknown",
    }
}

fn order_type_label(kind: &str) -> &'static str {
    match kind {
        "ORDER_TYPE_LIMIT" => "limit",
        "ORDER_TYPE_MARKET" => "market",
        "ORDER_TYPE_STOP" => "stop",
        "ORDER_TYPE_STOP_LIMIT" => "stopLimit",
        _ => "limit",
    }
}

/// One Finam order mapped to the blotter row shape of `/api/orders`.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FinamOrderRow {
    pub order_id: String,
    pub client_order_id: Option<String>,
    pub account_id: String,
    pub ticker: String,
    pub venue: String,
    pub side: String,
    pub order_type: String,
    /// Quantity in lots (pieces / lot), rounded down.
    pub qty_lots: i64,
    pub filled_qty_lots: i64,
    /// Quantity in pieces as reported by Finam.
    pub qty_units: String,
    pub price: Option<String>,
    pub currency: String,
    pub status: String,
    pub cancellable: bool,
    pub created_at: Option<String>,
    /// Finam symbol `ticker@mic`.
    pub broker_symbol: String,
}

fn pieces_to_lots(pieces: Option<String>, lot: i32) -> i64 {
    let pieces = pieces.and_then(|s| parse_f64(&s)).unwrap_or(0.0);
    let lot = if lot > 0 { lot as f64 } else { 1.0 };
    (pieces / lot).floor() as i64
}

// ---------------------------------------------------------------------------
// Client
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct CachedJwt {
    token: FinamSecret,
    expires_at: Instant,
}

struct AssetsCache {
    loaded_at: Instant,
    items: Arc<Vec<Value>>,
}

type HttpConnector =
    hyper_rustls::HttpsConnector<hyper_util::client::legacy::connect::HttpConnector>;
type HttpClient =
    hyper_util::client::legacy::Client<HttpConnector, http_body_util::Full<bytes::Bytes>>;

struct TransportError {
    timeout: bool,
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
            finam_error(
                ErrorCode::Internal,
                "Не удалось загрузить системные корневые сертификаты.",
                "finam_client",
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

impl FinamClient {
    async fn send(
        &self,
        method: http::Method,
        url: &str,
        authorization: Option<&str>,
        body: Option<&Value>,
        op: &str,
    ) -> Result<(u16, Value), ApiError> {
        let mut builder = http::Request::builder()
            .method(method)
            .uri(url)
            .header(http::header::USER_AGENT, FINAM_SOURCE_APP_ID)
            .header(http::header::ACCEPT, "application/json");
        if let Some(token) = authorization {
            builder = builder.header(http::header::AUTHORIZATION, token);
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
                finam_error(
                    ErrorCode::Internal,
                    "Не удалось собрать HTTP-запрос к Финаму.",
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
        let value = serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null);
        Ok((status, value))
    }
}

/// HTTP client for one Finam connection.
pub struct FinamClient {
    base_url: String,
    secret: FinamSecret,
    http: HttpClient,
    jwt: tokio::sync::Mutex<Option<CachedJwt>>,
    breaker: CircuitBreaker,
    assets: Mutex<Option<AssetsCache>>,
    lots: Mutex<HashMap<String, i32>>,
}

impl fmt::Debug for FinamClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FinamClient")
            .field("base_url", &self.base_url)
            .field("secret", &self.secret)
            .finish()
    }
}

fn install_crypto_provider() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

/// Read `exp` from a JWT payload without verifying the signature (cache TTL only).
fn jwt_ttl_secs(token: &str) -> Option<u64> {
    let payload = token.split('.').nth(1)?;
    let bytes = base64url_decode(payload)?;
    let value: Value = serde_json::from_slice(&bytes).ok()?;
    let exp = value.get("exp")?.as_u64()?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_secs();
    Some(exp.saturating_sub(now))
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

impl FinamClient {
    pub fn new(secret: impl Into<String>, base_url: Option<&str>) -> Result<Self, ApiError> {
        install_crypto_provider();
        let base = base_url
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| {
                std::env::var(FINAM_BASE_URL_ENV)
                    .ok()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or_else(|| FINAM_BASE_URL.to_string());
        if !(base.starts_with("https://")
            || base.starts_with("http://127.0.0.1")
            || base.starts_with("http://localhost"))
        {
            return Err(finam_error(
                ErrorCode::InvalidArgument,
                "endpoint Финама должен быть https:// (http:// разрешён только для локального mock).",
                "finam_client",
            )
            .with_detail("field", "endpoint"));
        }
        let http = build_http_client()?;
        Ok(Self {
            base_url: base.trim_end_matches('/').to_string(),
            secret: FinamSecret::new(secret),
            http,
            jwt: tokio::sync::Mutex::new(None),
            breaker: CircuitBreaker::default(),
            assets: Mutex::new(None),
            lots: Mutex::new(HashMap::new()),
        })
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    pub fn breaker(&self) -> &CircuitBreaker {
        &self.breaker
    }

    fn transport_error(&self, err: &TransportError, op: &str) -> ApiError {
        self.breaker.on_failure();
        if err.timeout {
            finam_error(ErrorCode::Timeout, "Финам не ответил вовремя.", op)
        } else {
            finam_error(ErrorCode::Unavailable, "Нет связи с Finam Trade API.", op)
        }
    }

    fn broker_message(body: &Value) -> Option<String> {
        body.get("message")
            .and_then(|m| m.as_str())
            .map(str::to_string)
    }

    /// Exchange the secret token for a JWT (cached until shortly before `exp`).
    pub async fn jwt(&self, op: &str) -> Result<FinamSecret, ApiError> {
        let mut guard = self.jwt.lock().await;
        if let Some(cached) = guard.as_ref() {
            if Instant::now() < cached.expires_at {
                return Ok(cached.token.clone());
            }
        }
        if self.secret.is_empty() {
            return Err(finam_error(
                ErrorCode::Unauthenticated,
                "Для подключения Финама не задан секретный токен.",
                op,
            ));
        }
        self.breaker.check(op)?;
        let (status, body) = self
            .send(
                http::Method::POST,
                &format!("{}/v1/sessions", self.base_url),
                None,
                Some(&json!({ "secret": self.secret.expose(), "source_app_id": FINAM_SOURCE_APP_ID })),
                op,
            )
            .await?;
        if status != 200 {
            if status >= 500 || status == 429 {
                self.breaker.on_failure();
            }
            return Err(map_http_status(
                status,
                op,
                Self::broker_message(&body).as_deref(),
            ));
        }
        let token = body
            .get("token")
            .and_then(|t| t.as_str())
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .ok_or_else(|| finam_error(ErrorCode::Internal, "Финам не вернул JWT.", op))?;
        self.breaker.on_success();
        let ttl = jwt_ttl_secs(token).unwrap_or(JWT_DEFAULT_TTL_SECS);
        let ttl = ttl.saturating_sub(JWT_REFRESH_MARGIN_SECS).max(5);
        let secret = FinamSecret::new(token);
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

    /// Account ids available to the token (`POST /v1/sessions/details`).
    pub async fn account_ids(&self) -> Result<(Vec<String>, bool), ApiError> {
        match self.account_ids_once().await {
            Err(err) if err.code == ErrorCode::Unauthenticated => {
                self.invalidate_jwt().await;
                self.account_ids_once().await
            }
            other => other,
        }
    }

    async fn account_ids_once(&self) -> Result<(Vec<String>, bool), ApiError> {
        let op = "get_accounts";
        let jwt = self.jwt(op).await?;
        self.breaker.check(op)?;
        let (status, body) = self
            .send(
                http::Method::POST,
                &format!("{}/v1/sessions/details", self.base_url),
                None,
                Some(&json!({ "token": jwt.expose() })),
                op,
            )
            .await?;
        if status != 200 {
            if status >= 500 || status == 429 {
                self.breaker.on_failure();
            }
            return Err(map_http_status(
                status,
                op,
                Self::broker_message(&body).as_deref(),
            ));
        }
        self.breaker.on_success();
        let ids = body
            .get("account_ids")
            .and_then(|v| v.as_array())
            .map(|items| {
                items
                    .iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let readonly = body
            .get("readonly")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        Ok((ids, readonly))
    }

    pub async fn account(&self, account_id: &str) -> Result<Value, ApiError> {
        self.call(
            http::Method::GET,
            &format!("/v1/accounts/{}", percent_encode(account_id)),
            None,
            "get_portfolio",
        )
        .await
    }

    async fn assets(&self) -> Result<Arc<Vec<Value>>, ApiError> {
        {
            let cache = self.assets.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(cache) = cache.as_ref() {
                if cache.loaded_at.elapsed() < ASSETS_TTL {
                    return Ok(cache.items.clone());
                }
            }
        }
        let body = self
            .call(http::Method::GET, "/v1/assets", None, "find_instruments")
            .await?;
        let items: Vec<Value> = body
            .get("assets")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let items = Arc::new(items);
        *self.assets.lock().unwrap_or_else(|p| p.into_inner()) = Some(AssetsCache {
            loaded_at: Instant::now(),
            items: items.clone(),
        });
        Ok(items)
    }

    pub async fn asset(&self, symbol: &str, account_id: Option<&str>) -> Result<Value, ApiError> {
        let mut path = format!("/v1/assets/{}", percent_encode(symbol));
        if let Some(account) = account_id {
            path.push_str(&format!("?account_id={}", percent_encode(account)));
        }
        let mut asset = self
            .call(http::Method::GET, &path, None, "get_instrument")
            .await?;
        // Finam sometimes answers GetAsset with min_step "0", decimals 0 and no
        // price_step (seen for SBER@MISX outside the main session). One retry
        // picks up the step when the omission is transient.
        if finam_price_step(&asset).is_none() {
            if let Ok(again) = self
                .call(http::Method::GET, &path, None, "get_instrument")
                .await
            {
                asset = again;
            }
        }
        if let Some(lot) = asset
            .get("lot_size")
            .and_then(dec)
            .and_then(|s| parse_f64(&s))
        {
            self.lots
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .insert(symbol.to_ascii_uppercase(), (lot.round() as i32).max(1));
        }
        Ok(asset)
    }

    pub async fn asset_params(
        &self,
        symbol: &str,
        account_id: Option<&str>,
    ) -> Result<Value, ApiError> {
        let mut path = format!("/v1/assets/{}/params", percent_encode(symbol));
        if let Some(account) = account_id {
            path.push_str(&format!("?account_id={}", percent_encode(account)));
        }
        self.call(http::Method::GET, &path, None, "get_instrument")
            .await
    }

    fn cached_lot(&self, symbol: &str) -> Option<i32> {
        self.lots
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&symbol.to_ascii_uppercase())
            .copied()
    }
}

// ---------------------------------------------------------------------------
// Adapter
// ---------------------------------------------------------------------------

/// Capabilities of the Finam adapter. Finam demo accounts are exposed as
/// `sandbox`; real-money trading stays closed in v2 (`live_trading = false`).
pub const fn finam_capabilities() -> AdapterCapabilities {
    AdapterCapabilities {
        quotes: true,
        orderbook: true,
        candles: true,
        accounts: true,
        portfolio: true,
        orders: true,
        modify_orders: false,
        sandbox: true,
        live_trading: false,
        operations_history: false,
        trades_history: true,
    }
}

/// One Finam connection behind the `BrokerAdapter` traits.
#[derive(Clone)]
pub struct FinamAdapter {
    connection_id: ConnectionId,
    mode: AccountMode,
    client: Arc<FinamClient>,
    live_opt_in: Arc<std::sync::atomic::AtomicBool>,
    /// Preferred account hint (`clientId`), used only for instrument params.
    account_hint: Option<String>,
}

impl fmt::Debug for FinamAdapter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FinamAdapter")
            .field("connection_id", &self.connection_id)
            .field("mode", &self.mode)
            .field("client", &self.client)
            .field("live_opt_in", &self.live_opt_in())
            .finish()
    }
}

/// Full instrument facts from Finam, including the broker reference.
#[derive(Clone, Debug)]
pub struct FinamInstrument {
    pub instrument: Instrument,
    pub reference: BrokerInstrumentRef,
    pub mic: String,
}

impl FinamAdapter {
    pub fn new(
        connection_id: ConnectionId,
        mode: AccountMode,
        secret: impl Into<String>,
        base_url: Option<&str>,
    ) -> Result<Self, ApiError> {
        Ok(Self {
            connection_id,
            mode,
            client: Arc::new(FinamClient::new(secret, base_url)?),
            live_opt_in: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            account_hint: None,
        })
    }

    pub fn with_account_hint(mut self, hint: Option<String>) -> Self {
        self.account_hint = hint.filter(|h| !h.trim().is_empty());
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

    pub fn client(&self) -> &FinamClient {
        &self.client
    }

    fn check_account(&self, account: &AccountKey, op: &str) -> Result<(), ApiError> {
        if account.broker_id() != BrokerId::Finam || account.connection_id() != &self.connection_id
        {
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
            Err(finam_error(
                ErrorCode::LiveDisabled,
                "Торговля выключена для этого подключения Финама.",
                op,
            )
            .with_detail("connectionId", self.connection_id.as_str()))
        }
    }

    /// Resolve a public ticker (+ venue) to full Finam instrument facts.
    pub async fn resolve_instrument(
        &self,
        ticker: &str,
        venue: Option<&str>,
        account_id: Option<&str>,
    ) -> Result<FinamInstrument, ApiError> {
        if ticker.trim().is_empty() {
            return Err(finam_error(
                ErrorCode::InvalidArgument,
                "Не указан тикер инструмента.",
                "get_instrument",
            ));
        }
        let symbol = finam_symbol(ticker, venue);
        let account = account_id
            .map(str::to_string)
            .or_else(|| self.account_hint.clone());
        let asset = self.client.asset(&symbol, account.as_deref()).await?;
        let mut instrument = map_finam_asset(&asset).ok_or_else(|| {
            finam_error(
                ErrorCode::NotFound,
                "Инструмент не найден у Финама.",
                "get_instrument",
            )
        })?;
        if instrument.lot <= 0 {
            instrument.lot = 1;
        }
        let (_, mic) = split_symbol(&symbol);
        let mic = asset
            .get("mic")
            .and_then(|v| v.as_str())
            .map(|s| s.to_ascii_uppercase())
            .unwrap_or(mic);
        // Trading availability for this account, if Finam answers.
        if let Ok(params) = self.client.asset_params(&symbol, account.as_deref()).await {
            let tradeable = params
                .get("is_tradable")
                .or_else(|| params.get("tradeable"))
                .and_then(|v| v.as_bool());
            if let Some(tradeable) = tradeable {
                instrument.api_trade_available = tradeable;
                instrument.trading_status = if tradeable {
                    TradingStatus::Trading
                } else {
                    TradingStatus::Closed
                };
            }
            if let Some(lot) = params
                .get("trade_lot_size")
                .and_then(dec)
                .and_then(|s| parse_f64(&s))
                .map(|v| v.round() as i32)
                .filter(|v| *v > 0)
            {
                instrument.lot = lot;
            }
        }
        let reference = finam_instrument_ref(&instrument, &mic)?;
        Ok(FinamInstrument {
            instrument,
            reference,
            mic,
        })
    }

    /// Search the cached Finam assets list by ticker, ISIN, name or symbol.
    pub async fn search(
        &self,
        query: &str,
        limit: Option<usize>,
    ) -> Result<Vec<Instrument>, ApiError> {
        let q = query.trim().to_ascii_uppercase();
        if q.is_empty() {
            return Err(finam_error(
                ErrorCode::InvalidArgument,
                "Пустой поисковый запрос.",
                "find_instruments",
            ));
        }
        let assets = self.client.assets().await?;
        let mut ranked: Vec<(u8, Instrument)> = Vec::new();
        for asset in assets.iter() {
            let Some(instrument) = map_finam_asset(asset) else {
                continue;
            };
            let symbol = asset
                .get("symbol")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_ascii_uppercase();
            let isin = instrument.isin.clone().unwrap_or_default();
            let name = instrument.name.to_ascii_uppercase();
            let rank = if instrument.ticker == q || symbol == q {
                0
            } else if instrument.ticker.starts_with(&q) {
                1
            } else if isin == q {
                2
            } else if instrument.ticker.contains(&q) || name.contains(&q) {
                3
            } else {
                continue;
            };
            ranked.push((rank, instrument));
        }
        ranked.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.ticker.cmp(&b.1.ticker)));
        let limit = limit.unwrap_or(20).clamp(1, 100);
        Ok(ranked.into_iter().take(limit).map(|(_, i)| i).collect())
    }

    /// Accounts of this connection as domain `Account`s.
    pub async fn accounts(&self) -> Result<Vec<Account>, ApiError> {
        let (ids, readonly) = self.client.account_ids().await?;
        let mut out = Vec::new();
        for id in ids {
            let (kind, status, name) = match self.client.account(&id).await {
                Ok(body) => {
                    let kind = match body.get("type").and_then(|v| v.as_str()).unwrap_or("") {
                        t if t.to_ascii_uppercase().contains("IIS")
                            || t.to_ascii_uppercase().contains("IIA") =>
                        {
                            AccountKind::Iia
                        }
                        "" => AccountKind::Brokerage,
                        _ => AccountKind::Brokerage,
                    };
                    let status = match body
                        .get("status")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_ascii_uppercase()
                        .as_str()
                    {
                        s if s.contains("CLOSED") => AccountStatus::Closed,
                        s if s.contains("BLOCK") => AccountStatus::Blocked,
                        _ => AccountStatus::Active,
                    };
                    (kind, status, id.clone())
                }
                Err(_) => (AccountKind::Brokerage, AccountStatus::Unknown, id.clone()),
            };
            out.push(Account {
                account_id: id,
                name,
                kind,
                broker_env: BrokerEnv::Sandbox,
                status,
                access: if readonly {
                    AccountAccess::ReadOnly
                } else {
                    AccountAccess::Full
                },
            });
        }
        Ok(out)
    }

    /// Portfolio snapshot in the `/api/portfolio` JSON shape.
    pub async fn portfolio_json(&self, account_id: &str) -> Result<Value, ApiError> {
        let body = self.client.account(account_id).await?;
        let equity = body
            .get("equity")
            .and_then(dec)
            .unwrap_or_else(|| "0".into());
        let mut balances = Vec::new();
        if let Some(cash) = body.get("cash").and_then(|v| v.as_array()) {
            for item in cash {
                let total = money_units_nanos(item).unwrap_or_else(|| "0".into());
                balances.push(json!({
                    "currency": item.get("currency_code").and_then(|v| v.as_str()).unwrap_or("").to_ascii_uppercase(),
                    "available": total,
                    "blocked": "0",
                    "total": total,
                }));
            }
        }
        let mut positions = Vec::new();
        if let Some(items) = body.get("positions").and_then(|v| v.as_array()) {
            for item in items {
                let symbol = item.get("symbol").and_then(|v| v.as_str()).unwrap_or("");
                let (ticker, mic) = split_symbol(symbol);
                let qty = item
                    .get("quantity")
                    .and_then(dec)
                    .unwrap_or_else(|| "0".into());
                if parse_f64(&qty).map(|v| v == 0.0).unwrap_or(false) {
                    continue;
                }
                positions.push(json!({
                    "accountId": account_id,
                    "ticker": ticker,
                    "venue": venue_from_mic(&mic),
                    "kind": "unknown",
                    "qty": qty,
                    "avgPrice": item.get("average_price").and_then(dec),
                    "currentPrice": item.get("current_price").and_then(dec),
                    "currency": item
                        .get("current_price_currency")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_ascii_uppercase(),
                    "expectedYield": item.get("unrealized_pnl").and_then(dec),
                    "dailyYield": item.get("daily_pnl").and_then(dec),
                    "blocked": false,
                    "brokerSymbol": symbol,
                }));
            }
        }
        Ok(json!({
            "accountId": account_id,
            "valuation": equity,
            "valuationCurrency": "RUB",
            "totalShares": null,
            "totalBonds": null,
            "totalEtf": null,
            "totalCurrencies": null,
            "totalFutures": null,
            "expectedYieldPct": null,
            "dailyYield": body.get("unrealized_profit").and_then(dec),
            "dailyYieldPct": null,
            "balances": balances,
            "positions": positions,
        }))
    }

    async fn lot_for_symbol(&self, symbol: &str) -> i32 {
        if let Some(lot) = self.client.cached_lot(symbol) {
            return lot;
        }
        match self
            .client
            .asset(symbol, self.account_hint.as_deref())
            .await
        {
            Ok(asset) => lot_from_asset(&asset),
            Err(_) => 1,
        }
    }

    /// Orders of one account mapped to blotter rows.
    pub async fn order_rows(&self, account: &AccountKey) -> Result<Vec<FinamOrderRow>, ApiError> {
        self.check_account(account, "get_orders")?;
        let account_id = account.account_id();
        let body = self
            .client
            .call(
                http::Method::GET,
                &format!("/v1/accounts/{}/orders", percent_encode(account_id)),
                None,
                "get_orders",
            )
            .await?;
        let mut rows = Vec::new();
        for state in body
            .get("orders")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default()
        {
            let order = state.get("order").cloned().unwrap_or(Value::Null);
            let symbol = order
                .get("symbol")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let (ticker, mic) = split_symbol(&symbol);
            let lot = self.lot_for_symbol(&symbol).await;
            let status =
                map_order_status(state.get("status").and_then(|v| v.as_str()).unwrap_or(""));
            let initial = state
                .get("initial_quantity")
                .and_then(dec)
                .or_else(|| order.get("quantity").and_then(dec));
            let executed = state.get("executed_quantity").and_then(dec);
            let cancellable = matches!(
                status,
                OrderStatus::New | OrderStatus::PartiallyFilled | OrderStatus::PendingNew
            );
            rows.push(FinamOrderRow {
                order_id: state
                    .get("order_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                client_order_id: order
                    .get("client_order_id")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .map(str::to_string),
                account_id: account_id.to_string(),
                ticker,
                venue: venue_from_mic(&mic),
                side: side_label(order.get("side").and_then(|v| v.as_str()).unwrap_or("")).into(),
                order_type: order_type_label(
                    order.get("type").and_then(|v| v.as_str()).unwrap_or(""),
                )
                .into(),
                qty_lots: pieces_to_lots(initial.clone(), lot),
                filled_qty_lots: pieces_to_lots(executed, lot),
                qty_units: initial.unwrap_or_else(|| "0".into()),
                price: order.get("limit_price").and_then(dec),
                currency: String::new(),
                status: order_status_label(status).into(),
                cancellable,
                created_at: state
                    .get("transact_at")
                    .or_else(|| state.get("accept_at"))
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
                broker_symbol: symbol,
            });
        }
        Ok(rows)
    }

    /// Place a limit order. `qty_lots` is converted to pieces with the Finam lot.
    pub async fn place_limit(
        &self,
        account: &AccountKey,
        instrument: &FinamInstrument,
        side: Side,
        qty_lots: u32,
        price: &str,
        client_order_id: Option<&str>,
    ) -> Result<PlacedOrderRef, ApiError> {
        self.check_account(account, "place_order")?;
        self.require_live("place_order")?;
        if instrument.reference.broker_id != BrokerId::Finam {
            return Err(ApiError::new(
                ErrorCode::AccountMismatch,
                "Инструмент задан правилами другого брокера.",
            )
            .with_detail("operation", "place_order"));
        }
        if qty_lots == 0 {
            return Err(finam_error(
                ErrorCode::LotSize,
                "Количество лотов должно быть больше нуля.",
                "place_order",
            ));
        }
        let price_dec = DecimalString::parse(price).map_err(|_| {
            finam_error(
                ErrorCode::InvalidArgument,
                "Некорректная цена.",
                "place_order",
            )
        })?;
        if price.trim().starts_with('-') || parse_f64(price).map(|v| v <= 0.0).unwrap_or(true) {
            return Err(finam_error(
                ErrorCode::InvalidArgument,
                "Цена лимитной заявки должна быть положительной.",
                "place_order",
            ));
        }
        if let Some(step) = instrument.reference.price_step.as_ref() {
            if !price_matches_step(&price_dec, step).unwrap_or(false) {
                return Err(finam_error(
                    ErrorCode::PriceStep,
                    "Цена не кратна шагу цены инструмента у Финама.",
                    "place_order",
                )
                .with_detail("priceStep", step.as_str()));
            }
        }
        let lot = instrument.reference.lot.max(1) as u64;
        let pieces = u64::from(qty_lots) * lot;
        let mut body = json!({
            "symbol": instrument.reference.broker_symbol,
            "quantity": { "value": pieces.to_string() },
            "side": match side { Side::Buy => "SIDE_BUY", Side::Sell => "SIDE_SELL" },
            "type": "ORDER_TYPE_LIMIT",
            "time_in_force": "TIME_IN_FORCE_DAY",
            "limit_price": { "value": price.trim() },
        });
        if let Some(id) = client_order_id.filter(|s| !s.trim().is_empty()) {
            body["client_order_id"] = json!(id);
        }
        let response = self
            .client
            .call(
                http::Method::POST,
                &format!(
                    "/v1/accounts/{}/orders",
                    percent_encode(account.account_id())
                ),
                Some(body),
                "place_order",
            )
            .await?;
        Ok(PlacedOrderRef {
            order_id: response
                .get("order_id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            account_key: account.clone(),
            status: map_order_status(
                response
                    .get("status")
                    .and_then(|v| v.as_str())
                    .unwrap_or(""),
            ),
        })
    }

    pub async fn cancel(&self, account: &AccountKey, order_id: &str) -> Result<(), ApiError> {
        self.check_account(account, "cancel_order")?;
        self.require_live("cancel_order")?;
        if order_id.trim().is_empty() {
            return Err(finam_error(
                ErrorCode::InvalidArgument,
                "Не указан orderId.",
                "cancel_order",
            ));
        }
        self.client
            .call(
                http::Method::DELETE,
                &format!(
                    "/v1/accounts/{}/orders/{}",
                    percent_encode(account.account_id()),
                    percent_encode(order_id.trim())
                ),
                None,
                "cancel_order",
            )
            .await?;
        Ok(())
    }
}

impl MarketDataProvider for FinamAdapter {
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
        Box::pin(async move {
            Ok(self
                .resolve_instrument(ticker, venue, None)
                .await?
                .instrument)
        })
    }

    fn get_quote<'a>(
        &'a self,
        ticker: &'a str,
        venue: Option<&'a str>,
    ) -> AdapterFuture<'a, Result<Quote, ApiError>> {
        Box::pin(async move {
            let symbol = finam_symbol(ticker, venue);
            let body = self
                .client
                .call(
                    http::Method::GET,
                    &format!("/v1/instruments/{}/quotes/latest", percent_encode(&symbol)),
                    None,
                    "get_quote",
                )
                .await?;
            let quote = body.get("quote").cloned().unwrap_or(Value::Null);
            let (t, mic) = split_symbol(&symbol);
            Ok(Quote {
                ticker: t,
                venue: venue_from_mic(&mic),
                last: decimal_opt(quote.get("last")),
                bid: decimal_opt(quote.get("bid")),
                ask: decimal_opt(quote.get("ask")),
                trading_status: TradingStatus::Unknown,
                qty_unit: QtyUnit::Unit,
                as_of: quote
                    .get("timestamp")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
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
            let symbol = finam_symbol(ticker, venue);
            let body = self
                .client
                .call(
                    http::Method::GET,
                    &format!("/v1/instruments/{}/orderbook", percent_encode(&symbol)),
                    None,
                    "get_orderbook",
                )
                .await?;
            let mut bids = Vec::new();
            let mut asks = Vec::new();
            for row in body
                .get("orderbook")
                .and_then(|o| o.get("rows"))
                .and_then(|r| r.as_array())
                .cloned()
                .unwrap_or_default()
            {
                let Some(price) = row.get("price").and_then(dec) else {
                    continue;
                };
                if let Some(size) = row.get("buy_size").and_then(dec) {
                    bids.push(OrderBookLevel {
                        price: price.clone(),
                        qty: size,
                    });
                }
                if let Some(size) = row.get("sell_size").and_then(dec) {
                    asks.push(OrderBookLevel { price, qty: size });
                }
            }
            let depth = if depth <= 0 { 10 } else { depth.min(50) } as usize;
            bids.truncate(depth);
            asks.truncate(depth);
            let (t, mic) = split_symbol(&symbol);
            Ok(OrderBookSnapshot {
                ticker: t,
                venue: venue_from_mic(&mic),
                depth: depth as i32,
                bids,
                asks,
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
            let symbol = finam_symbol(ticker, venue);
            let (frame, span_secs) = match interval {
                CandleInterval::M1 => ("TIME_FRAME_M1", 3 * 86_400),
                CandleInterval::M5 => ("TIME_FRAME_M5", 7 * 86_400),
                CandleInterval::M15 => ("TIME_FRAME_M15", 14 * 86_400),
                CandleInterval::H1 => ("TIME_FRAME_H1", 28 * 86_400),
                CandleInterval::D1 => ("TIME_FRAME_D", 360 * 86_400),
                CandleInterval::W1 => ("TIME_FRAME_W", 5 * 360 * 86_400),
            };
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let start = iso_utc(now.saturating_sub(span_secs));
            let end = iso_utc(now + 60);
            let body = self
                .client
                .call(
                    http::Method::GET,
                    &format!(
                        "/v1/instruments/{}/bars?timeframe={frame}&interval.start_time={start}&interval.end_time={end}",
                        percent_encode(&symbol)
                    ),
                    None,
                    "get_candles",
                )
                .await?;
            let (t, mic) = split_symbol(&symbol);
            let mut out = Vec::new();
            for bar in body
                .get("bars")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default()
            {
                let parse = |k: &str| decimal_opt(bar.get(k));
                let (Some(open), Some(high), Some(low), Some(close)) =
                    (parse("open"), parse("high"), parse("low"), parse("close"))
                else {
                    continue;
                };
                out.push(Candle {
                    ticker: t.clone(),
                    venue: venue_from_mic(&mic),
                    interval,
                    open,
                    high,
                    low,
                    close,
                    volume: parse("volume").unwrap_or_else(|| DecimalString::parse("0").unwrap()),
                    time: bar
                        .get("timestamp")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                    is_complete: true,
                });
            }
            Ok(out)
        })
    }
}

/// Format unix seconds as `YYYY-MM-DDTHH:MM:SSZ`.
pub fn iso_utc(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    // Civil-from-days (Howard Hinnant).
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

impl AccountProvider for FinamAdapter {
    fn list_accounts(&self) -> AdapterFuture<'_, Result<Vec<AccountSummary>, ApiError>> {
        Box::pin(async move {
            let accounts = self.accounts().await?;
            accounts
                .iter()
                .map(|a| {
                    AccountSummary::from_account(&self.connection_id, BrokerId::Finam, self.mode, a)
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
            let snapshot = self.portfolio_json(account.account_id()).await?;
            let positions = snapshot
                .get("positions")
                .and_then(|v| v.as_array())
                .map(|items| {
                    items
                        .iter()
                        .map(|p| PortfolioPosition {
                            ticker: p
                                .get("ticker")
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .into(),
                            venue: p.get("venue").and_then(|v| v.as_str()).unwrap_or("").into(),
                            qty: p.get("qty").and_then(|v| v.as_str()).unwrap_or("0").into(),
                            currency: p
                                .get("currency")
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .into(),
                        })
                        .collect()
                })
                .unwrap_or_default();
            Ok(PortfolioView {
                account_key: account.clone(),
                valuation: snapshot
                    .get("valuation")
                    .and_then(|v| v.as_str())
                    .unwrap_or("0")
                    .into(),
                valuation_currency: "RUB".into(),
                positions,
            })
        })
    }
}

impl TradingProvider for FinamAdapter {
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
                    side: if row.side == "sell" {
                        Side::Sell
                    } else {
                        Side::Buy
                    },
                    qty_lots: row.qty_lots,
                    filled_qty_lots: row.filled_qty_lots,
                    price: row.price,
                    status: match row.status.as_str() {
                        "partiallyFilled" => OrderStatus::PartiallyFilled,
                        "filled" => OrderStatus::Filled,
                        "cancelled" => OrderStatus::Cancelled,
                        "rejected" => OrderStatus::Rejected,
                        "expired" => OrderStatus::Expired,
                        "pendingCancel" => OrderStatus::PendingCancel,
                        "pendingNew" => OrderStatus::PendingNew,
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
            if request.instrument.broker_id != BrokerId::Finam {
                return Err(ApiError::new(
                    ErrorCode::AccountMismatch,
                    "Инструмент задан правилами другого брокера.",
                )
                .with_detail("operation", "place_order"));
            }
            let facts = self
                .resolve_instrument(
                    &request.instrument.broker_symbol,
                    None,
                    Some(request.account.account_id()),
                )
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
            Err(finam_error(
                ErrorCode::Unsupported,
                "Finam Trade API v1 не поддерживает нативное изменение заявки; отмените заявку и выставьте новую.",
                "modify_order",
            ))
        })
    }
}

impl FinamAdapter {
    /// Fetch executed trades/fills from Finam `GET /v1/accounts/{account_id}/trades` (R-11).
    pub async fn trade_rows(
        &self,
        account: &AccountKey,
    ) -> Result<Vec<desk_core::BrokerTrade>, ApiError> {
        self.check_account(account, "list_trades")?;
        let account_id = account.account_id();
        let body = self
            .client
            .call(
                http::Method::GET,
                &format!("/v1/accounts/{}/trades", percent_encode(account_id)),
                None,
                "list_trades",
            )
            .await?;
        let mut out = Vec::new();
        for item in body
            .get("trades")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default()
        {
            let trade_id = item
                .get("trade_id")
                .or_else(|| item.get("id"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            if trade_id.is_empty() {
                continue;
            }
            let symbol = item
                .get("symbol")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let (ticker, mic) = split_symbol(&symbol);
            if ticker.is_empty() {
                continue;
            }
            let venue = venue_from_mic(&mic);
            let side = match side_label(item.get("side").and_then(|v| v.as_str()).unwrap_or("")) {
                "sell" => Side::Sell,
                _ => Side::Buy,
            };
            let qty = item
                .get("size")
                .or_else(|| item.get("quantity"))
                .and_then(dec)
                .unwrap_or_else(|| "0".into());
            let price = item
                .get("price")
                .and_then(dec)
                .unwrap_or_else(|| "0".into());
            let fee = item
                .get("commission")
                .or_else(|| item.get("fee"))
                .and_then(dec)
                .map(|s| s.trim_start_matches('-').to_string())
                .filter(|s| !s.is_empty() && s != "0");
            let currency = item
                .get("currency")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("RUB")
                .to_ascii_uppercase();
            let executed_at = item
                .get("timestamp")
                .or_else(|| item.get("executed_at"))
                .and_then(|v| v.as_str())
                .unwrap_or("1970-01-01T00:00:00Z")
                .to_string();
            let order_id = item
                .get("order_id")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let canonical = desk_core::CanonicalInstrumentKey::ticker_venue(&ticker, &venue)
                .map(|k| k.to_canonical_string())
                .unwrap_or_else(|_| format!("tv:{ticker}@{venue}"));
            out.push(desk_core::BrokerTrade {
                trade_id,
                account_key: account.clone(),
                order_id,
                canonical_instrument: canonical,
                ticker,
                venue,
                side,
                qty,
                price,
                currency,
                fee,
                executed_at,
                source: "finam:trades".to_string(),
            });
        }
        Ok(out)
    }
}

impl OperationsProvider for FinamAdapter {
    fn list_operations<'a>(
        &'a self,
        _account: &'a AccountKey,
    ) -> AdapterFuture<'a, Result<Vec<BrokerOperation>, ApiError>> {
        Box::pin(async {
            Err(finam_error(
                ErrorCode::AdapterUnavailable,
                "История операций Финама появится в V2-6.",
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

impl BrokerAdapter for FinamAdapter {
    fn broker_id(&self) -> BrokerId {
        BrokerId::Finam
    }
    fn connection_id(&self) -> &ConnectionId {
        &self.connection_id
    }
    fn mode(&self) -> AccountMode {
        self.mode
    }
    fn capabilities(&self) -> AdapterCapabilities {
        finam_capabilities()
    }
}
