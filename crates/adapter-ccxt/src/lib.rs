//! Crypto market-data adapter via local ccxt HTTP bridge (P6-1).
//!
//! Scope of P6-1 (read-only market data):
//! - Crypto pair `BTC/USDT` is represented as `ticker = "BTC/USDT"` + `venue = "<EXCHANGE>"`
//!   (for example `BINANCE`, `BYBIT`, `OKX`, `KRAKEN`).
//! - Canonical key is `tv:BTC/USDT@BINANCE` — it never merges with MOEX/SPBX instruments.
//! - Supports `find_instruments`, `get_instrument`, `get_quote` (BBO), `get_orderbook`,
//!   `get_candles`, and a read-only market-data account `{conn_id}:ccxt:{VENUE}`.
//! - Portfolio, orders, operations, and trades return `ErrorCode::AdapterUnavailable`
//!   (planned for P6-2).
//!
//! Transport: hyper + hyper-rustls (ring), no `reqwest`. Talks to a local loopback
//! bridge (default `http://127.0.0.1:3931`, script `scripts/ccxt-bridge.mjs`) or an
//! explicit `https://` bridge URL configured on the connection.

mod orders;
pub use orders::{preview_crypto_limit, CcxtMarketRules, CryptoCheck, CryptoOrderPreview};

use std::fmt;
use std::time::Duration;

use bytes::Bytes;
use desk_core::{
    AccountKey, AccountKind, AccountMode, AccountProvider, AccountStatus, AccountSummary,
    AdapterCapabilities, AdapterFuture, ApiError, BrokerAdapter, BrokerId, BrokerOperation,
    BrokerOrder, Candle, CandleInterval, CanonicalInstrumentKey, ConnectionId, DecimalString,
    ErrorCode, Instrument, InstrumentKind, MarketDataProvider, OperationsProvider, OrderBookLevel,
    OrderBookSnapshot, PlaceOrderRequest, PlacedOrderRef, PortfolioView, QtyUnit, Quote,
    TradingProvider, TradingStatus,
};
use http_body_util::{BodyExt, Empty};
use hyper::Request;
use hyper_rustls::HttpsConnectorBuilder;
use hyper_util::client::legacy::{connect::HttpConnector, Client};
use hyper_util::rt::TokioExecutor;
use serde_json::Value;

/// Default local loopback URL of the ccxt bridge (`scripts/ccxt-bridge.mjs`).
pub const CCXT_DEFAULT_BRIDGE_URL: &str = "http://127.0.0.1:3931";
/// Optional environment override for the ccxt bridge URL.
pub const CCXT_BRIDGE_URL_ENV: &str = "CCXT_BRIDGE_URL";
/// Default ccxt exchange id when none is specified on the connection.
pub const CCXT_DEFAULT_EXCHANGE: &str = "binance";
/// Popular ccxt exchanges shown in UI hints (any valid ccxt id is accepted).
pub const CCXT_POPULAR_EXCHANGES: [&str; 4] = ["binance", "bybit", "okx", "kraken"];

const USER_AGENT: &str = "deskterminal.TradingDesk";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const RESERVED_RU_VENUES: [&str; 3] = ["MOEX", "SPBX", "TQBR"];

type HttpClient = Client<hyper_rustls::HttpsConnector<HttpConnector>, Empty<Bytes>>;

/// Capabilities of the P6-1 ccxt adapter (read-only market data).
pub fn ccxt_capabilities() -> AdapterCapabilities {
    AdapterCapabilities {
        quotes: true,
        orderbook: true,
        candles: true,
        accounts: true,
        portfolio: false,
        orders: false,
        modify_orders: false,
        sandbox: true,
        live_trading: false,
        operations_history: false,
        trades_history: false,
    }
}

/// Validates and normalizes a ccxt exchange id (e.g. `"Binance"` -> `"binance"`).
pub fn normalize_exchange(raw: &str) -> Result<String, ApiError> {
    let trimmed = raw.trim().to_ascii_lowercase();
    let value = if trimmed.is_empty() {
        CCXT_DEFAULT_EXCHANGE.to_string()
    } else {
        trimmed
    };
    if value.len() < 2
        || value.len() > 12
        || !value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
    {
        return Err(ApiError::new(
            ErrorCode::InvalidArgument,
            "Идентификатор биржи ccxt должен содержать 2–12 латинских букв или цифр (например binance, bybit, okx, kraken).",
        )
        .with_detail("exchange", raw));
    }
    let upper = value.to_ascii_uppercase();
    if RESERVED_RU_VENUES.contains(&upper.as_str()) {
        return Err(ApiError::new(
            ErrorCode::InvalidArgument,
            "Биржа ccxt не может совпадать с российскими площадками (MOEX/SPBX).",
        )
        .with_detail("exchange", raw));
    }
    Ok(value)
}

/// Canonical venue code for a ccxt exchange id (`"binance"` -> `"BINANCE"`).
pub fn venue_from_exchange(exchange: &str) -> String {
    exchange.trim().to_ascii_uppercase()
}

/// Normalizes a crypto pair ticker (`"btc/usdt"` -> `"BTC/USDT"`).
pub fn normalize_crypto_symbol(raw: &str) -> String {
    raw.trim().to_ascii_uppercase()
}

/// Validates a ccxt bridge URL: allows `http://` only on loopback, or `https://`.
pub fn validate_bridge_url(raw: &str) -> Result<String, ApiError> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Ok(CCXT_DEFAULT_BRIDGE_URL.to_string());
    }
    if let Some(rest) = trimmed.strip_prefix("http://") {
        let host_port = rest.split('/').next().unwrap_or("");
        let is_loopback = host_port == "127.0.0.1"
            || host_port.starts_with("127.0.0.1:")
            || host_port == "localhost"
            || host_port.starts_with("localhost:")
            || host_port == "[::1]"
            || host_port.starts_with("[::1]:");
        if !is_loopback {
            return Err(ApiError::new(
                ErrorCode::InvalidArgument,
                "URL моста ccxt по http:// разрешён только на localhost/127.0.0.1; для удалённого узла нужен https://.",
            ));
        }
        return Ok(trimmed.to_string());
    }
    if trimmed.starts_with("https://") {
        return Ok(trimmed.to_string());
    }
    Err(ApiError::new(
        ErrorCode::InvalidArgument,
        "URL моста ccxt должен начинаться с http://127.0.0.1:... или https://...",
    ))
}

fn build_http_client() -> Result<HttpClient, ApiError> {
    let https = HttpsConnectorBuilder::new()
        .with_provider_and_native_roots(rustls::crypto::ring::default_provider())
        .map_err(|e| {
            ApiError::new(
                ErrorCode::AdapterUnavailable,
                format!("Не удалось загрузить системные TLS-сертификаты для ccxt: {e}"),
            )
        })?
        .https_or_http()
        .enable_http1()
        .build();
    Ok(Client::builder(TokioExecutor::new()).build(https))
}

fn url_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len() * 2);
    for b in value.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => {
                out.push_str(&format!("%{b:02X}"));
            }
        }
    }
    out
}

fn ccxt_error(code: ErrorCode, message: impl Into<String>, op: &str) -> ApiError {
    ApiError::new(code, message)
        .with_detail("brokerId", "ccxt")
        .with_detail("operation", op)
}

fn timeframe_for_interval(interval: CandleInterval) -> &'static str {
    match interval {
        CandleInterval::M1 => "1m",
        CandleInterval::M5 => "5m",
        CandleInterval::M15 => "15m",
        CandleInterval::H1 => "1h",
        CandleInterval::D1 => "1d",
        CandleInterval::W1 => "1w",
    }
}

fn decimal_from_value(v: &Value) -> Option<DecimalString> {
    match v {
        Value::String(s) => DecimalString::parse(s).ok(),
        Value::Number(n) => DecimalString::parse(&n.to_string()).ok(),
        _ => None,
    }
}

/// Read-only crypto market-data adapter backed by a local ccxt HTTP bridge.
#[derive(Clone)]
pub struct CcxtAdapter {
    connection_id: ConnectionId,
    exchange: String,
    venue: String,
    bridge_url: String,
    client: HttpClient,
}

impl fmt::Debug for CcxtAdapter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CcxtAdapter")
            .field("connection_id", &self.connection_id)
            .field("exchange", &self.exchange)
            .field("venue", &self.venue)
            .field("bridge_url", &self.bridge_url)
            .finish()
    }
}

impl CcxtAdapter {
    /// Creates a new ccxt adapter for the given connection, exchange id, and bridge URL.
    pub fn new(
        connection_id: ConnectionId,
        exchange: impl AsRef<str>,
        bridge_url: Option<&str>,
    ) -> Result<Self, ApiError> {
        let exchange = normalize_exchange(exchange.as_ref())?;
        let venue = venue_from_exchange(&exchange);
        let raw_url = bridge_url
            .map(|s| s.to_string())
            .or_else(|| std::env::var(CCXT_BRIDGE_URL_ENV).ok())
            .unwrap_or_else(|| CCXT_DEFAULT_BRIDGE_URL.to_string());
        let bridge_url = validate_bridge_url(&raw_url)?;
        let client = build_http_client()?;
        Ok(Self {
            connection_id,
            exchange,
            venue,
            bridge_url,
            client,
        })
    }

    pub fn exchange(&self) -> &str {
        &self.exchange
    }

    pub fn venue(&self) -> &str {
        &self.venue
    }

    pub fn bridge_url(&self) -> &str {
        &self.bridge_url
    }

    pub fn account_key(&self) -> AccountKey {
        AccountKey::new(self.connection_id.clone(), BrokerId::Ccxt, &self.venue)
            .expect("validated ccxt venue forms a valid AccountKey")
    }

    fn ensure_venue_matches(&self, venue: Option<&str>, op: &str) -> Result<(), ApiError> {
        if let Some(v) = venue.map(str::trim).filter(|s| !s.is_empty()) {
            let requested = v.to_ascii_uppercase();
            if requested != self.venue {
                return Err(ccxt_error(
                    ErrorCode::NotFound,
                    format!(
                        "Площадка {requested} не относится к подключению ccxt ({}): ключи криптопар не склеиваются с MOEX и другими биржами.",
                        self.venue
                    ),
                    op,
                )
                .with_detail("requestedVenue", requested)
                .with_detail("adapterVenue", self.venue.clone()));
            }
        }
        Ok(())
    }

    fn check_account(&self, account: &AccountKey, op: &str) -> Result<(), ApiError> {
        if account.connection_id() != &self.connection_id
            || account.broker_id() != BrokerId::Ccxt
            || account.account_id() != self.venue
        {
            return Err(ApiError::new(
                ErrorCode::AccountMismatch,
                "accountKey принадлежит другому подключению или бирже.",
            )
            .with_detail("operation", op)
            .with_detail("accountKey", account.to_string()));
        }
        Ok(())
    }

    async fn get_json(&self, path: &str, op: &str) -> Result<Value, ApiError> {
        let url = format!("{}{}", self.bridge_url, path);
        let req = Request::builder()
            .method("GET")
            .uri(&url)
            .header("User-Agent", USER_AGENT)
            .header("Accept", "application/json")
            .body(Empty::<Bytes>::new())
            .map_err(|e| {
                ccxt_error(
                    ErrorCode::InvalidArgument,
                    format!("Некорректный URL запроса ccxt: {e}"),
                    op,
                )
            })?;

        let response = tokio::time::timeout(REQUEST_TIMEOUT, self.client.request(req))
            .await
            .map_err(|_| {
                ccxt_error(
                    ErrorCode::Timeout,
                    "Таймаут ответа локального моста ccxt.",
                    op,
                )
            })?
            .map_err(|e| {
                ccxt_error(
                    ErrorCode::AdapterUnavailable,
                    format!(
                        "Локальный мост ccxt недоступен ({}). Запустите node scripts/ccxt-bridge.mjs или проверьте URL моста: {e}",
                        self.bridge_url
                    ),
                    op,
                )
            })?;

        let status = response.status();
        let bytes = tokio::time::timeout(REQUEST_TIMEOUT, response.into_body().collect())
            .await
            .map_err(|_| {
                ccxt_error(
                    ErrorCode::Timeout,
                    "Таймаут чтения ответа локального моста ccxt.",
                    op,
                )
            })?
            .map_err(|e| {
                ccxt_error(
                    ErrorCode::AdapterUnavailable,
                    format!("Ошибка чтения ответа моста ccxt: {e}"),
                    op,
                )
            })?
            .to_bytes();

        let body: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        if !status.is_success() {
            let msg = body
                .get("error")
                .and_then(|v| v.as_str())
                .or_else(|| body.get("message").and_then(|v| v.as_str()))
                .unwrap_or("Ошибка локального моста ccxt.");
            let code = match status.as_u16() {
                400 => ErrorCode::InvalidArgument,
                404 => ErrorCode::NotFound,
                429 => ErrorCode::Unavailable,
                503 => ErrorCode::AdapterUnavailable,
                _ => ErrorCode::AdapterUnavailable,
            };
            return Err(
                ccxt_error(code, msg, op).with_detail("httpStatus", status.as_u16().to_string())
            );
        }
        Ok(body)
    }

    /// P6-2: trading rules (steps, min/max amount and cost, maker/taker fees) of one spot market.
    pub async fn market_rules(
        &self,
        ticker: &str,
        venue: Option<&str>,
    ) -> Result<CcxtMarketRules, ApiError> {
        self.ensure_venue_matches(venue, "preview_order")?;
        let target = normalize_crypto_symbol(ticker);
        let _ = CanonicalInstrumentKey::ticker_venue(&target, &self.venue)?;
        let path = format!(
            "/v1/exchanges/{}/market?symbol={}",
            url_encode(&self.exchange),
            url_encode(&target)
        );
        let payload = self.get_json(&path, "preview_order").await.map_err(|err| {
            if err.code == ErrorCode::NotFound {
                ccxt_error(
                    ErrorCode::NotFound,
                    format!("Криптопара {target} на бирже {} не найдена.", self.venue),
                    "preview_order",
                )
            } else {
                err
            }
        })?;
        let item = payload.get("market").unwrap_or(&payload);
        let mut rules = CcxtMarketRules::from_market_json(item);
        if rules.symbol.is_empty() {
            rules.symbol = target;
        }
        Ok(rules)
    }

    fn parse_instrument(&self, item: &Value) -> Option<Instrument> {
        let raw_symbol = item
            .get("symbol")
            .or_else(|| item.get("ticker"))
            .and_then(Value::as_str)?;
        let symbol = normalize_crypto_symbol(raw_symbol);
        // The venue always comes from this connection, never from the bridge response.
        // A row that names a foreign venue (e.g. MOEX) is dropped so crypto keys
        // can never be relabelled onto MOEX or another exchange.
        if let Some(reported) = item
            .get("venue")
            .and_then(Value::as_str)
            .map(venue_from_exchange)
            .filter(|v| !v.is_empty())
        {
            if reported != self.venue {
                return None;
            }
        }
        let venue = self.venue.clone();
        // Validate canonical key does not violate ticker/venue rules.
        let _ = CanonicalInstrumentKey::ticker_venue(&symbol, &venue).ok()?;
        let name = item
            .get("name")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| format!("{symbol} ({venue})"));
        let currency = item
            .get("quote")
            .or_else(|| item.get("currency"))
            .and_then(Value::as_str)
            .map(|s| s.trim().to_ascii_uppercase())
            .filter(|s| !s.is_empty())
            .or_else(|| symbol.split('/').nth(1).map(str::to_string))
            .unwrap_or_else(|| "USDT".to_string());
        let price_step = item
            .get("priceStep")
            .or_else(|| item.get("price_step"))
            .and_then(decimal_from_value)
            .or_else(|| DecimalString::parse("0.01").ok());
        let active = item.get("active").and_then(Value::as_bool).unwrap_or(true);
        Some(Instrument {
            ticker: symbol.clone(),
            venue: venue.clone(),
            name,
            isin: None,
            figi: None,
            broker_instrument_id: Some(format!("{}:{symbol}", self.exchange)),
            class_code: Some(venue.clone()),
            kind: InstrumentKind::Crypto,
            currency,
            lot: 1,
            price_step,
            trading_status: if active {
                TradingStatus::Trading
            } else {
                TradingStatus::Closed
            },
            api_trade_available: false,
            for_qual_investor: false,
            exchange: Some(venue),
            first_candle_at: None,
        })
    }
}

impl MarketDataProvider for CcxtAdapter {
    fn find_instruments<'a>(
        &'a self,
        query: &'a str,
        limit: Option<usize>,
    ) -> AdapterFuture<'a, Result<Vec<Instrument>, ApiError>> {
        Box::pin(async move {
            let cap = limit.unwrap_or(25).clamp(1, 50);
            let path = format!(
                "/v1/exchanges/{}/markets?query={}&limit={}",
                url_encode(&self.exchange),
                url_encode(query.trim()),
                cap
            );
            let payload = self.get_json(&path, "find_instruments").await?;
            let items = payload
                .get("markets")
                .and_then(Value::as_array)
                .or_else(|| payload.as_array())
                .ok_or_else(|| {
                    ccxt_error(
                        ErrorCode::AdapterUnavailable,
                        "Некорректный формат ответа моста ccxt (ожидался массив markets).",
                        "find_instruments",
                    )
                })?;
            let mut out = Vec::new();
            for item in items {
                if let Some(inst) = self.parse_instrument(item) {
                    out.push(inst);
                    if out.len() >= cap {
                        break;
                    }
                }
            }
            Ok(out)
        })
    }

    fn get_instrument<'a>(
        &'a self,
        ticker: &'a str,
        venue: Option<&'a str>,
    ) -> AdapterFuture<'a, Result<Instrument, ApiError>> {
        Box::pin(async move {
            self.ensure_venue_matches(venue, "get_instrument")?;
            let target = normalize_crypto_symbol(ticker);
            // Exact lookup through the bridge market endpoint: independent of search
            // order and of any search limit.
            let path = format!(
                "/v1/exchanges/{}/market?symbol={}",
                url_encode(&self.exchange),
                url_encode(&target)
            );
            let not_found = || {
                ccxt_error(
                    ErrorCode::NotFound,
                    format!("Криптопара {target} на бирже {} не найдена.", self.venue),
                    "get_instrument",
                )
            };
            let payload = match self.get_json(&path, "get_instrument").await {
                Ok(payload) => payload,
                Err(err) if err.code == ErrorCode::NotFound => return Err(not_found()),
                Err(err) => return Err(err),
            };
            let item = payload.get("market").unwrap_or(&payload);
            self.parse_instrument(item)
                .filter(|i| i.ticker.eq_ignore_ascii_case(&target) && i.venue == self.venue)
                .ok_or_else(not_found)
        })
    }

    fn get_quote<'a>(
        &'a self,
        ticker: &'a str,
        venue: Option<&'a str>,
    ) -> AdapterFuture<'a, Result<Quote, ApiError>> {
        Box::pin(async move {
            self.ensure_venue_matches(venue, "get_quote")?;
            let symbol = normalize_crypto_symbol(ticker);
            let _ = CanonicalInstrumentKey::ticker_venue(&symbol, &self.venue)?;
            let path = format!(
                "/v1/exchanges/{}/ticker?symbol={}",
                url_encode(&self.exchange),
                url_encode(&symbol)
            );
            let payload = self.get_json(&path, "get_quote").await?;
            let bid = payload.get("bid").and_then(decimal_from_value);
            let ask = payload.get("ask").and_then(decimal_from_value);
            let last = payload.get("last").and_then(decimal_from_value);
            let as_of = payload
                .get("asOf")
                .or_else(|| payload.get("timestamp"))
                .and_then(Value::as_str)
                .unwrap_or("1970-01-01T00:00:00Z")
                .to_string();
            Ok(Quote {
                ticker: symbol,
                venue: self.venue.clone(),
                last,
                bid,
                ask,
                trading_status: TradingStatus::Trading,
                qty_unit: QtyUnit::Unit,
                as_of,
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
            self.ensure_venue_matches(venue, "get_orderbook")?;
            let symbol = normalize_crypto_symbol(ticker);
            let _ = CanonicalInstrumentKey::ticker_venue(&symbol, &self.venue)?;
            let cap = depth.clamp(1, 50) as usize;
            let path = format!(
                "/v1/exchanges/{}/orderbook?symbol={}&depth={}",
                url_encode(&self.exchange),
                url_encode(&symbol),
                cap
            );
            let payload = self.get_json(&path, "get_orderbook").await?;
            let parse_levels = |field: &str| -> Vec<OrderBookLevel> {
                payload
                    .get(field)
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .take(cap)
                            .filter_map(|row| {
                                if let Some(pair) = row.as_array() {
                                    let price = pair.first().and_then(decimal_from_value)?;
                                    let qty = pair.get(1).and_then(decimal_from_value)?;
                                    Some(OrderBookLevel {
                                        price: price.as_str().to_string(),
                                        qty: qty.as_str().to_string(),
                                    })
                                } else {
                                    let price = row.get("price").and_then(decimal_from_value)?;
                                    let qty = row
                                        .get("qty")
                                        .or_else(|| row.get("quantity"))
                                        .and_then(decimal_from_value)?;
                                    Some(OrderBookLevel {
                                        price: price.as_str().to_string(),
                                        qty: qty.as_str().to_string(),
                                    })
                                }
                            })
                            .collect()
                    })
                    .unwrap_or_default()
            };
            Ok(OrderBookSnapshot {
                ticker: symbol,
                venue: self.venue.clone(),
                depth: cap as i32,
                bids: parse_levels("bids"),
                asks: parse_levels("asks"),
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
            self.ensure_venue_matches(venue, "get_candles")?;
            let symbol = normalize_crypto_symbol(ticker);
            let _ = CanonicalInstrumentKey::ticker_venue(&symbol, &self.venue)?;
            let tf = timeframe_for_interval(interval);
            let path = format!(
                "/v1/exchanges/{}/ohlcv?symbol={}&timeframe={}&limit=100",
                url_encode(&self.exchange),
                url_encode(&symbol),
                tf
            );
            let payload = self.get_json(&path, "get_candles").await?;
            let rows = payload
                .get("candles")
                .and_then(Value::as_array)
                .or_else(|| payload.as_array())
                .ok_or_else(|| {
                    ccxt_error(
                        ErrorCode::AdapterUnavailable,
                        "Некорректный формат свечей от моста ccxt.",
                        "get_candles",
                    )
                })?;
            let mut out = Vec::with_capacity(rows.len());
            for row in rows {
                let time = row
                    .get("time")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .or_else(|| row.get("ts").and_then(Value::as_i64).map(|n| n.to_string()))
                    .unwrap_or_default();
                let Some(open) = row.get("open").and_then(decimal_from_value) else {
                    continue;
                };
                let Some(high) = row.get("high").and_then(decimal_from_value) else {
                    continue;
                };
                let Some(low) = row.get("low").and_then(decimal_from_value) else {
                    continue;
                };
                let Some(close) = row.get("close").and_then(decimal_from_value) else {
                    continue;
                };
                let volume = row
                    .get("volume")
                    .and_then(decimal_from_value)
                    .unwrap_or_else(|| DecimalString::parse("0").expect("valid decimal"));
                out.push(Candle {
                    ticker: symbol.clone(),
                    venue: self.venue.clone(),
                    interval,
                    open,
                    high,
                    low,
                    close,
                    volume,
                    time,
                    is_complete: true,
                });
            }
            Ok(out)
        })
    }
}

impl AccountProvider for CcxtAdapter {
    fn list_accounts(&self) -> AdapterFuture<'_, Result<Vec<AccountSummary>, ApiError>> {
        Box::pin(async move {
            Ok(vec![AccountSummary {
                account_key: self.account_key(),
                name: format!("ccxt · {} (рыночные данные)", self.venue),
                kind: AccountKind::Other,
                status: AccountStatus::Active,
                mode: AccountMode::Sandbox,
            }])
        })
    }

    fn get_portfolio<'a>(
        &'a self,
        account: &'a AccountKey,
    ) -> AdapterFuture<'a, Result<PortfolioView, ApiError>> {
        Box::pin(async move {
            self.check_account(account, "get_portfolio")?;
            Err(ccxt_error(
                ErrorCode::AdapterUnavailable,
                "Адаптер ccxt в P6-1 работает только на чтение рыночных данных; портфель и ордера запланированы в P6-2.",
                "get_portfolio",
            ))
        })
    }
}

impl TradingProvider for CcxtAdapter {
    fn list_orders<'a>(
        &'a self,
        account: &'a AccountKey,
    ) -> AdapterFuture<'a, Result<Vec<BrokerOrder>, ApiError>> {
        Box::pin(async move {
            self.check_account(account, "list_orders")?;
            Err(ccxt_error(
                ErrorCode::AdapterUnavailable,
                "Ордера ccxt запланированы в срезе P6-2 (сейчас только рыночные данные).",
                "list_orders",
            ))
        })
    }

    fn place_limit_order(
        &self,
        request: PlaceOrderRequest,
    ) -> AdapterFuture<'_, Result<PlacedOrderRef, ApiError>> {
        Box::pin(async move {
            self.check_account(&request.account, "place_limit_order")?;
            Err(ccxt_error(
                ErrorCode::LiveDisabled,
                "Торговля выключена: адаптер ccxt в P6-1 работает только на чтение рыночных данных (ордера запланированы в P6-2).",
                "place_limit_order",
            ))
        })
    }

    fn cancel_order<'a>(
        &'a self,
        account: &'a AccountKey,
        _order_id: &'a str,
    ) -> AdapterFuture<'a, Result<(), ApiError>> {
        Box::pin(async move {
            self.check_account(account, "cancel_order")?;
            Err(ccxt_error(
                ErrorCode::LiveDisabled,
                "Торговля выключена: отмена крипто-ордеров через ccxt запланирована в P6-2.",
                "cancel_order",
            ))
        })
    }
}

impl OperationsProvider for CcxtAdapter {
    fn list_operations<'a>(
        &'a self,
        account: &'a AccountKey,
    ) -> AdapterFuture<'a, Result<Vec<BrokerOperation>, ApiError>> {
        Box::pin(async move {
            self.check_account(account, "list_operations")?;
            Err(ccxt_error(
                ErrorCode::AdapterUnavailable,
                "История операций ccxt не поддерживается в срезе P6-1.",
                "list_operations",
            ))
        })
    }
}

impl BrokerAdapter for CcxtAdapter {
    fn broker_id(&self) -> BrokerId {
        BrokerId::Ccxt
    }

    fn connection_id(&self) -> &ConnectionId {
        &self.connection_id
    }

    fn mode(&self) -> AccountMode {
        AccountMode::Sandbox
    }

    fn capabilities(&self) -> AdapterCapabilities {
        ccxt_capabilities()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exchange_normalization_rejects_moex() {
        assert_eq!(normalize_exchange("Binance").unwrap(), "binance");
        assert_eq!(normalize_exchange("").unwrap(), "binance");
        assert_eq!(venue_from_exchange("bybit"), "BYBIT");
        assert_eq!(
            normalize_exchange("MOEX").unwrap_err().code,
            ErrorCode::InvalidArgument
        );
        assert_eq!(
            normalize_exchange("spbx").unwrap_err().code,
            ErrorCode::InvalidArgument
        );
        assert_eq!(
            normalize_exchange("a").unwrap_err().code,
            ErrorCode::InvalidArgument
        );
    }

    #[test]
    fn bridge_url_validation_allows_loopback_and_https_only() {
        assert_eq!(validate_bridge_url("").unwrap(), CCXT_DEFAULT_BRIDGE_URL);
        assert_eq!(
            validate_bridge_url("http://127.0.0.1:3931/").unwrap(),
            "http://127.0.0.1:3931"
        );
        assert_eq!(
            validate_bridge_url("http://localhost:4000").unwrap(),
            "http://localhost:4000"
        );
        assert_eq!(
            validate_bridge_url("https://bridge.example.internal").unwrap(),
            "https://bridge.example.internal"
        );
        assert_eq!(
            validate_bridge_url("http://10.0.0.5:3931")
                .unwrap_err()
                .code,
            ErrorCode::InvalidArgument
        );
    }
}
