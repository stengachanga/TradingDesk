//! MCP v1 tool definitions and handlers (§16.1 & §16.2 of docs/spec-ru.md).
//!
//! All tools share the exact same domain types, safety gates, and `ApiError`
//! envelope as the UI and local HTTP feed.

use desk_adapter_tinvest::{
    classify_adapter_error, load_candles, load_instrument_card, load_orderbook, load_quote_bbo,
    parse_instrument_kind, sandbox_live_opt_in, search_instruments, validate_isin_filter,
    InstrumentSearchFilter, MAX_ORDERBOOK_DEPTH,
};
use desk_core::{ApiError, ErrorCode, Side};
use desk_engine::build_label;
use serde::Deserialize;
use serde_json::{json, Value};

/// Execution context for MCP tool calls (injectable for deterministic unit tests).
#[derive(Clone)]
pub struct McpContext {
    pub live_trading: bool,
    pub token_configured: bool,
    /// Shared backend: connections, accountKey routing and the SQLite order journal.
    pub backend: std::sync::Arc<desk_backend::DeskBackend>,
}

impl std::fmt::Debug for McpContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpContext")
            .field("live_trading", &self.live_trading)
            .field("token_configured", &self.token_configured)
            .finish()
    }
}

impl McpContext {
    pub fn from_env() -> Self {
        let backend = std::sync::Arc::new(desk_backend::DeskBackend::from_env());
        Self {
            live_trading: sandbox_live_opt_in(),
            token_configured: backend.manager.default_token_configured(),
            backend,
        }
    }

    /// Test context with an in-memory backend (no files, no OS keychain).
    pub fn in_memory(live_trading: bool, token_configured: bool) -> Self {
        Self {
            live_trading,
            token_configured,
            backend: std::sync::Arc::new(desk_backend::DeskBackend::in_memory(live_trading)),
        }
    }
}

/// `accountKey: "all"` aggregates every account of every broker (V2-5, read-only).
fn is_all_scope(args: &Value) -> bool {
    args.get("accountKey")
        .and_then(|v| v.as_str())
        .map(str::trim)
        == Some("all")
}

fn key_arg(args: &Value) -> Result<Option<desk_core::AccountKey>, ApiError> {
    desk_backend::parse_account_key_value(args.get("accountKey"))
}

/// Complete MCP v1 tool catalog (§16.1).
pub fn tool_definitions() -> Vec<Value> {
    vec![
        json!({
            "name": "get_status",
            "description": "Return Desk Terminal runtime status: liveTrading, brokerEnv, engine, product, connected, tokenConfigured.",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        }),
        json!({
            "name": "get_accounts",
            "description": "List T-Invest sandbox accounts.",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        }),
        json!({
            "name": "find_instruments",
            "description": "Search instruments in T-Invest sandbox by query, ticker, ISIN, venue, kind, and limit. Empty matches return { items: [] }.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Substring of ticker, name, or ISIN." },
                    "ticker": { "type": "string", "description": "Exact ticker match." },
                    "isin": { "type": "string", "description": "Exact ISO 6166 ISIN (12 alphanumeric chars)." },
                    "venue": { "type": "string", "description": "Venue filter (e.g. MOEX, SPBXM)." },
                    "kind": { "type": "string", "enum": ["share", "bond", "etf", "future", "option", "currency", "metal", "index", "other"] },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 200 },
                    "accountKey": { "type": "string", "description": "TRANSAQ accountKey routes search to that connection." }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "get_instrument",
            "description": "Get full instrument card (lot, priceStep, currency, ISIN, tradingStatus, secondary FIGI, firstCandleAt) by ticker and optional venue.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "ticker": { "type": "string" },
                    "venue": { "type": "string", "description": "Defaults to MOEX (TQBR)." },
                    "accountKey": { "type": "string" }
                },
                "required": ["ticker"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "get_quote",
            "description": "Get top-of-book BBO quote (last, bid, ask, bidQty, askQty). Not an order book ladder.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "ticker": { "type": "string" },
                    "venue": { "type": "string" },
                    "accountKey": { "type": "string" }
                },
                "required": ["ticker"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "get_orderbook",
            "description": "Get order book ladder (bids/asks) capped at depth <= 50.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "ticker": { "type": "string" },
                    "venue": { "type": "string" },
                    "depth": { "type": "integer", "minimum": 1, "maximum": 50, "default": 10 },
                    "accountKey": { "type": "string" }
                },
                "required": ["ticker"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "get_candles",
            "description": "Get historical OHLCV candles for an instrument.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "ticker": { "type": "string" },
                    "interval": { "type": "string", "enum": ["1m", "5m", "1h", "D", "1d"], "default": "D" },
                    "venue": { "type": "string" },
                    "accountKey": { "type": "string" }
                },
                "required": ["ticker"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "get_balances",
            "description": "Get cash balances (available, blocked, total) for a sandbox account.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "accountId": { "type": "string" }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "get_positions",
            "description": "Get open positions for a sandbox account.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "accountId": { "type": "string" }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "get_portfolio",
            "description": "Get portfolio valuation summary, cash balances, and positions for a sandbox account.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "accountId": { "type": "string" }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "get_orders",
            "description": "Get sandbox orders (blotter) with optional accountId, status, and ticker filters.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "accountId": { "type": "string" },
                    "status": { "type": "string", "description": "Filter by status (e.g. new, partiallyFilled, filled, cancelled, rejected)." },
                    "ticker": { "type": "string", "description": "Filter by exact ticker (case-insensitive)." }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "preview_order",
            "description": "Locally validate a limit order (lot size, price step, notional) without touching the broker order book. For ccxt crypto accounts (P6-2): dry-run of a fractional limit order against exchange rules (amount/price step, min amount, min cost) with notional and estimated maker fee; market orders are Unsupported.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "ticker": { "type": "string" },
                    "side": { "type": "string", "enum": ["buy", "sell"], "default": "buy" },
                    "type": { "type": "string", "enum": ["limit"], "default": "limit" },
                    "qtyLots": { "type": ["integer", "number", "string"], "description": "Lots for brokers; for ccxt accounts a fractional quantity is accepted." },
                    "qty": { "type": ["string", "number"], "description": "P6-2: fractional crypto quantity for ccxt accounts, e.g. 0.0015. Takes precedence over qtyLots." },
                    "venue": { "type": "string" },
                    "accountKey": { "type": "string" },
                    "price": { "type": "string", "description": "Decimal price string, e.g. \"273.97\"." }
                },
                "required": ["ticker", "price"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "place_order",
            "description": "Place a limit order (sandbox/testnet). Defaults to dryRun=true. Placement requires dryRun=false AND per-connection live opt-in. For ccxt accounts (P6-2b): TESTNET (ccxt sandbox) only, fractional qty supported, mainnet impossible.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "ticker": { "type": "string" },
                    "venue": { "type": "string" },
                    "accountKey": { "type": "string" },
                    "side": { "type": "string", "enum": ["buy", "sell"], "default": "buy" },
                    "type": { "type": "string", "enum": ["limit"], "default": "limit" },
                    "qtyLots": { "type": ["integer", "number", "string"], "description": "Lots for brokers; fractional quantity accepted for ccxt." },
                    "qty": { "type": ["string", "number"], "description": "P6-2b: fractional crypto quantity for ccxt accounts." },
                    "price": { "type": "string", "description": "Decimal price string, e.g. \"273.97\"." },
                    "clientOrderId": { "type": "string" },
                    "dryRun": { "type": "boolean", "default": true }
                },
                "required": ["ticker", "price"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "modify_order",
            "description": "Modify price and/or total quantity (lots) of a working limit order. Defaults to dryRun=true (validates price step, lot, partial-fill guard and broker capability). Live modify requires dryRun=false AND account live opt-in.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "orderId": { "type": "string" },
                    "ticker": { "type": "string" },
                    "venue": { "type": "string" },
                    "side": { "type": "string", "enum": ["buy", "sell"], "default": "buy" },
                    "qtyLots": { "type": "integer", "minimum": 1 },
                    "filledQtyLots": { "type": "integer", "minimum": 0, "default": 0 },
                    "price": { "type": "string", "description": "New decimal limit price string." },
                    "clientOrderId": { "type": "string" },
                    "dryRun": { "type": "boolean", "default": true }
                },
                "required": ["orderId", "ticker", "qtyLots", "price"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "cancel_order",
            "description": "Cancel an active sandbox order. Defaults to dryRun=true. Live cancel requires dryRun=false AND TINVEST_SANDBOX_LIVE=1.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "orderId": { "type": "string" },
                    "accountKey": { "type": "string" },
                    "ticker": { "type": "string", "description": "Optional symbol (e.g. BTC/USDT) for ccxt cancelOrder." },
                    "symbol": { "type": "string", "description": "Optional symbol alias for ccxt cancelOrder." },
                    "dryRun": { "type": "boolean", "default": true }
                },
                "required": ["orderId"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "get_portfolio_analytics",
            "description": "Read-only portfolio analytics summary from local SQLite history: NAV, TWR, MWR/XIRR, absolute P&L, drawdown, risk, P&L and allocation for one accountKey or the aggregate. Never trades.",
            "annotations": { "readOnlyHint": true, "destructiveHint": false, "idempotentHint": true },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "accountKey": { "type": "string", "description": "connectionId:brokerId:accountId, comma-separated list, or \"all\". Omitted = all accounts with local history." },
                    "accountKeys": { "type": "string", "description": "Alias of accountKey for a comma-separated list." },
                    "from": { "type": "string", "description": "Start date YYYY-MM-DD." },
                    "to": { "type": "string", "description": "End date YYYY-MM-DD." },
                    "period": { "type": "string", "enum": ["1m", "3m", "6m", "ytd", "1y", "all"], "description": "Used when from is omitted." },
                    "baseCurrency": { "type": "string", "description": "Three-letter base currency, default RUB." },
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "get_allocation",
            "description": "Read-only allocation by asset class, sector, currency, account, broker and ticker, with HHI and top-N weight, for one accountKey or the aggregate. Never trades.",
            "annotations": { "readOnlyHint": true, "destructiveHint": false, "idempotentHint": true },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "accountKey": { "type": "string", "description": "connectionId:brokerId:accountId, comma-separated list, or \"all\". Omitted = all accounts with local history." },
                    "accountKeys": { "type": "string", "description": "Alias of accountKey for a comma-separated list." },
                    "from": { "type": "string", "description": "Start date YYYY-MM-DD." },
                    "to": { "type": "string", "description": "End date YYYY-MM-DD." },
                    "period": { "type": "string", "enum": ["1m", "3m", "6m", "ytd", "1y", "all"], "description": "Used when from is omitted." },
                    "baseCurrency": { "type": "string", "description": "Three-letter base currency, default RUB." },
                    "topN": { "type": "integer", "minimum": 1, "maximum": 100, "description": "Top-N holdings for concentration, default 5." },
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "get_equity_curve",
            "description": "Read-only equity curve points (NAV, external flow, TWR index, drawdown) and maximum drawdown for one accountKey or the aggregate. Never trades.",
            "annotations": { "readOnlyHint": true, "destructiveHint": false, "idempotentHint": true },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "accountKey": { "type": "string", "description": "connectionId:brokerId:accountId, comma-separated list, or \"all\". Omitted = all accounts with local history." },
                    "accountKeys": { "type": "string", "description": "Alias of accountKey for a comma-separated list." },
                    "from": { "type": "string", "description": "Start date YYYY-MM-DD." },
                    "to": { "type": "string", "description": "End date YYYY-MM-DD." },
                    "period": { "type": "string", "enum": ["1m", "3m", "6m", "ytd", "1y", "all"], "description": "Used when from is omitted." },
                    "baseCurrency": { "type": "string", "description": "Three-letter base currency, default RUB." },
                    "benchmark": { "type": "string", "description": "Benchmark series id, e.g. IMOEX, if loaded." },
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "get_operations_summary",
            "description": "Read-only summary of stored operations (counts and signed amounts by kind, currency and account, sync state) for one accountKey or the aggregate. Never trades.",
            "annotations": { "readOnlyHint": true, "destructiveHint": false, "idempotentHint": true },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "accountKey": { "type": "string", "description": "connectionId:brokerId:accountId, comma-separated list, or \"all\". Omitted = all accounts with local history." },
                    "accountKeys": { "type": "string", "description": "Alias of accountKey for a comma-separated list." },
                    "from": { "type": "string", "description": "Start date YYYY-MM-DD." },
                    "to": { "type": "string", "description": "End date YYYY-MM-DD." },
                    "period": { "type": "string", "enum": ["1m", "3m", "6m", "ytd", "1y", "all"], "description": "Used when from is omitted." },
                    "baseCurrency": { "type": "string", "description": "Three-letter base currency, default RUB." },
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "get_trade_journal",
            "description": "Read-only trade journal of executed fills stored in local SQLite with source tags, UTC timestamps, canonical instrument, fees and FIFO realized P&L per closed round-trip. Never trades.",
            "annotations": { "readOnlyHint": true, "destructiveHint": false, "idempotentHint": true },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "accountKey": { "type": "string", "description": "connectionId:brokerId:accountId or \"all\". Omitted = all accounts." },
                    "ticker": { "type": "string", "description": "Filter by ticker or canonical instrument substring." },
                    "from": { "type": "string", "description": "Start date YYYY-MM-DD or ISO-8601 UTC." },
                    "to": { "type": "string", "description": "End date YYYY-MM-DD or ISO-8601 UTC." },
                    "side": { "type": "string", "enum": ["buy", "sell"], "description": "Optional side filter." },
                    "sync": { "type": "boolean", "description": "If true, pull fresh fills from connected adapters before reading. Default false." },
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "run_backtest",
            "description": "Run a deterministic historical backtest of a built-in strategy or Phase 4 robot on historical candles (connected adapter, CSV text, or explicit bars). Strictly read-only: never places real orders.",
            "annotations": { "readOnlyHint": true, "destructiveHint": false, "idempotentHint": true },
            "inputSchema": {
                "type": "object",
                "properties": {
                    "source": { "type": "string", "enum": ["adapter", "csv", "bars"], "description": "Data source: adapter candles, CSV text, or explicit bars." },
                    "ticker": { "type": "string", "description": "Instrument ticker (e.g. BTC/USDT or DEMO)." },
                    "venue": { "type": "string", "description": "Venue / exchange (e.g. MOEX, BINANCE)." },
                    "accountKey": { "type": "string", "description": "Optional connectionId:brokerId:accountId for adapter candles." },
                    "interval": { "type": "string", "enum": ["1m", "5m", "15m", "1h", "D", "1d", "W"], "default": "D" },
                    "strategy": { "type": "string", "enum": ["sma_cross", "rsi_reversion", "buy_and_hold", "limit_grid", "robot_ipc"], "default": "sma_cross" },
                    "params": { "type": "object", "description": "Strategy parameters (e.g. fastPeriod, slowPeriod, qty, orderType)." },
                    "initialCash": { "type": "number", "default": 100000 },
                    "commissionBps": { "type": "number", "default": 5 },
                    "slippageBps": { "type": "number", "default": 2 },
                    "lotSize": { "type": "number", "default": 1 },
                    "priceStep": { "type": "number", "default": 0.01 },
                    "fractional": { "type": "boolean", "default": false },
                    "from": { "type": "integer", "description": "Optional start unix timestamp (seconds)." },
                    "to": { "type": "integer", "description": "Optional end unix timestamp (seconds)." },
                    "csv": { "type": "string", "description": "OHLCV CSV text when source=csv." },
                    "bars": { "type": "array", "description": "Explicit OHLCV bars when source=bars." }
                },
                "additionalProperties": false
            }
        }),
    ]
}

fn default_buy() -> Side {
    Side::Buy
}

fn default_true() -> bool {
    true
}

fn default_limit_type() -> String {
    "limit".to_string()
}

fn default_interval() -> String {
    "D".to_string()
}

fn default_depth() -> i32 {
    10
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FindInstrumentsArgs {
    query: Option<String>,
    ticker: Option<String>,
    isin: Option<String>,
    venue: Option<String>,
    kind: Option<String>,
    limit: Option<usize>,
    account_key: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TickerVenueArgs {
    ticker: String,
    venue: Option<String>,
    account_key: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OrderBookArgs {
    ticker: String,
    venue: Option<String>,
    #[serde(default = "default_depth")]
    depth: i32,
    account_key: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CandlesArgs {
    ticker: String,
    venue: Option<String>,
    #[serde(default = "default_interval")]
    interval: String,
    account_key: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct AccountOptionalArgs {
    account_id: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct OrdersArgs {
    account_id: Option<String>,
    status: Option<String>,
    ticker: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PreviewOrderArgs {
    ticker: String,
    #[serde(default = "default_buy")]
    side: Side,
    #[serde(rename = "type", default = "default_limit_type")]
    order_type: String,
    #[serde(default)]
    qty_lots: Option<Value>,
    /// P6-2: fractional crypto quantity (ccxt), decimal string or number.
    #[serde(default)]
    qty: Option<Value>,
    price: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PlaceOrderArgs {
    ticker: String,
    #[serde(default = "default_buy")]
    side: Side,
    #[serde(rename = "type", default = "default_limit_type")]
    order_type: String,
    #[serde(default)]
    qty_lots: Option<Value>,
    #[serde(default)]
    qty: Option<Value>,
    price: String,
    #[serde(default = "default_true")]
    dry_run: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CancelOrderArgs {
    order_id: String,
    #[serde(default = "default_true")]
    dry_run: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[allow(dead_code)]
struct ModifyOrderArgs {
    account_key: Option<String>,
    preview_account_key: Option<String>,
    preview_broker_id: Option<String>,
    preview_mode: Option<String>,
    order_id: String,
    ticker: String,
    venue: Option<String>,
    side: Option<String>,
    qty_lots: Value,
    #[serde(default)]
    filled_qty_lots: Option<Value>,
    price: String,
    client_order_id: Option<String>,
    #[serde(default = "default_true")]
    dry_run: bool,
}

/// Filters shared by the read-only analytics tools (V2-7). Same validation as HTTP.
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AnalyticsToolArgs {
    account_key: Option<Value>,
    account_keys: Option<Value>,
    from: Option<Value>,
    to: Option<Value>,
    period: Option<Value>,
    base_currency: Option<Value>,
    benchmark: Option<Value>,
    top_n: Option<Value>,
}

fn analytics_text(
    value: Option<Value>,
    field: &str,
    tool: &str,
) -> Result<Option<String>, ApiError> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s)),
        Some(_) => Err(ApiError::new(
            ErrorCode::InvalidArgument,
            format!("{field} должен быть строкой ({tool})."),
        )
        .with_detail("field", field)),
    }
}

fn analytics_params(
    args: Value,
    tool: &str,
    allow_benchmark: bool,
    allow_top_n: bool,
) -> Result<desk_backend::analytics::AnalyticsParams, ApiError> {
    let parsed: AnalyticsToolArgs =
        parse_args(if args.is_null() { json!({}) } else { args }, tool)?;
    if parsed.benchmark.is_some() && !allow_benchmark {
        return Err(ApiError::new(
            ErrorCode::InvalidArgument,
            format!("benchmark поддерживается только в get_equity_curve ({tool})."),
        )
        .with_detail("field", "benchmark"));
    }
    if parsed.top_n.is_some() && !allow_top_n {
        return Err(ApiError::new(
            ErrorCode::InvalidArgument,
            format!("topN поддерживается только в get_allocation ({tool})."),
        )
        .with_detail("field", "topN"));
    }
    let top_n = match parsed.top_n {
        None | Some(Value::Null) => None,
        Some(Value::Number(n)) => Some(n.to_string()),
        Some(Value::String(s)) => Some(s),
        Some(_) => {
            return Err(ApiError::new(
                ErrorCode::InvalidArgument,
                format!("topN должен быть целым числом ({tool})."),
            )
            .with_detail("field", "topN"))
        }
    };
    let account_key = analytics_text(parsed.account_key, "accountKey", tool)?;
    Ok(desk_backend::analytics::AnalyticsParams {
        account_key,
        account_keys: analytics_text(parsed.account_keys, "accountKeys", tool)?,
        from: analytics_text(parsed.from, "from", tool)?,
        to: analytics_text(parsed.to, "to", tool)?,
        period: analytics_text(parsed.period, "period", tool)?,
        base_currency: analytics_text(parsed.base_currency, "baseCurrency", tool)?,
        benchmark: analytics_text(parsed.benchmark, "benchmark", tool)?,
        top_n,
    })
}

fn parse_args<T: for<'de> Deserialize<'de>>(args: Value, tool: &str) -> Result<T, ApiError> {
    let normalized = if args.is_null() { json!({}) } else { args };
    serde_json::from_value(normalized).map_err(|_| {
        ApiError::new(
            ErrorCode::InvalidArgument,
            format!("Некорректные аргументы для инструмента {tool}."),
        )
        .with_detail("operation", tool)
    })
}

/// Basic ISO 6166 ISIN validation (shared with the HTTP feed via `desk-core`).
pub use desk_core::is_valid_isin;

/// Execute an MCP tool by name and return either JSON value or structured `ApiError`.
pub async fn call_tool(name: &str, args: Value, ctx: &McpContext) -> Result<Value, ApiError> {
    match name {
        "get_status" => Ok(json!({
            "liveTrading": ctx.live_trading,
            "brokerEnv": "sandbox",
            "engine": build_label(),
            "product": "Desk Terminal",
            "connected": ctx.token_configured,
            "tokenConfigured": ctx.token_configured,
            "adapterNotice": ctx.backend.adapter_notice(),
        })),
        "get_accounts" => ctx.backend.accounts().await,
        "find_instruments" => {
            let parsed: FindInstrumentsArgs = parse_args(args, "find_instruments")?;
            validate_isin_filter(parsed.isin.as_deref())?;
            let kind = match parsed.kind.as_deref() {
                Some(raw) if !raw.trim().is_empty() => match parse_instrument_kind(raw) {
                    Some(k) => Some(k),
                    None => {
                        return Err(ApiError::new(
                            ErrorCode::InvalidFilter,
                            format!("Неизвестный класс инструмента: {raw}."),
                        )
                        .with_detail("field", "kind"));
                    }
                },
                _ => None,
            };
            if let Some(adapter) = ctx
                .backend
                .ccxt_market_route(parsed.account_key.as_deref())
                .await?
            {
                let q = parsed
                    .query
                    .clone()
                    .or(parsed.ticker.clone())
                    .unwrap_or_default();
                return ctx.backend.ccxt_search(&adapter, &q, parsed.limit).await;
            }
            if let Some(adapter) = ctx
                .backend
                .quik_market_route(parsed.account_key.as_deref())
                .await?
            {
                let q = parsed
                    .query
                    .clone()
                    .or(parsed.ticker.clone())
                    .unwrap_or_default();
                return ctx.backend.quik_search(&adapter, &q, parsed.limit).await;
            }
            if let Some(adapter) = ctx
                .backend
                .transaq_market_route(parsed.account_key.as_deref())
                .await?
            {
                let q = parsed
                    .query
                    .clone()
                    .or(parsed.ticker.clone())
                    .unwrap_or_default();
                return ctx.backend.transaq_search(&adapter, &q, parsed.limit).await;
            }
            let filter = InstrumentSearchFilter {
                query: parsed.query,
                ticker: parsed.ticker,
                isin: parsed.isin,
                venue: parsed.venue,
                kind,
                limit: parsed.limit,
            };
            let items = search_instruments(&filter).await?;
            Ok(json!({ "items": items }))
        }
        "get_instrument" => {
            let parsed: TickerVenueArgs = parse_args(args, "get_instrument")?;
            if let Some(adapter) = ctx
                .backend
                .ccxt_market_route(parsed.account_key.as_deref())
                .await?
            {
                return ctx
                    .backend
                    .ccxt_instrument(&adapter, &parsed.ticker, parsed.venue.as_deref())
                    .await;
            }
            if let Some(adapter) = ctx
                .backend
                .quik_market_route(parsed.account_key.as_deref())
                .await?
            {
                return ctx
                    .backend
                    .quik_instrument(&adapter, &parsed.ticker, parsed.venue.as_deref())
                    .await;
            }
            if let Some(adapter) = ctx
                .backend
                .transaq_market_route(parsed.account_key.as_deref())
                .await?
            {
                return ctx
                    .backend
                    .transaq_instrument(&adapter, &parsed.ticker, parsed.venue.as_deref())
                    .await;
            }
            let card = load_instrument_card(&parsed.ticker, parsed.venue.as_deref()).await?;
            serde_json::to_value(card).map_err(|_| {
                ApiError::new(
                    ErrorCode::Internal,
                    "Ошибка сериализации карточки инструмента.",
                )
            })
        }
        "get_quote" => {
            let parsed: TickerVenueArgs = parse_args(args, "get_quote")?;
            if let Some(adapter) = ctx
                .backend
                .ccxt_market_route(parsed.account_key.as_deref())
                .await?
            {
                return ctx
                    .backend
                    .ccxt_quote(&adapter, &parsed.ticker, parsed.venue.as_deref())
                    .await;
            }
            if let Some(adapter) = ctx
                .backend
                .quik_market_route(parsed.account_key.as_deref())
                .await?
            {
                return ctx
                    .backend
                    .quik_quote(&adapter, &parsed.ticker, parsed.venue.as_deref())
                    .await;
            }
            if let Some(adapter) = ctx
                .backend
                .transaq_market_route(parsed.account_key.as_deref())
                .await?
            {
                return ctx
                    .backend
                    .transaq_quote(&adapter, &parsed.ticker, parsed.venue.as_deref())
                    .await;
            }
            let quote = load_quote_bbo(&parsed.ticker, parsed.venue.as_deref()).await?;
            serde_json::to_value(quote).map_err(|_| {
                ApiError::new(ErrorCode::Internal, "Ошибка сериализации котировки BBO.")
            })
        }
        "get_orderbook" => {
            let parsed: OrderBookArgs = parse_args(args, "get_orderbook")?;
            if parsed.depth < 1 || parsed.depth > MAX_ORDERBOOK_DEPTH {
                return Err(ApiError::new(
                    ErrorCode::InvalidArgument,
                    format!("Глубина стакана должна быть от 1 до {MAX_ORDERBOOK_DEPTH}."),
                )
                .with_detail("field", "depth"));
            }
            if let Some(adapter) = ctx
                .backend
                .ccxt_market_route(parsed.account_key.as_deref())
                .await?
            {
                return ctx
                    .backend
                    .ccxt_orderbook(
                        &adapter,
                        &parsed.ticker,
                        parsed.venue.as_deref(),
                        parsed.depth,
                    )
                    .await;
            }
            if let Some(adapter) = ctx
                .backend
                .quik_market_route(parsed.account_key.as_deref())
                .await?
            {
                return ctx
                    .backend
                    .quik_orderbook(
                        &adapter,
                        &parsed.ticker,
                        parsed.venue.as_deref(),
                        parsed.depth,
                    )
                    .await;
            }
            if let Some(adapter) = ctx
                .backend
                .transaq_market_route(parsed.account_key.as_deref())
                .await?
            {
                return ctx
                    .backend
                    .transaq_orderbook(
                        &adapter,
                        &parsed.ticker,
                        parsed.venue.as_deref(),
                        parsed.depth,
                    )
                    .await;
            }
            let ob = load_orderbook(&parsed.ticker, parsed.venue.as_deref(), parsed.depth).await?;
            serde_json::to_value(ob)
                .map_err(|_| ApiError::new(ErrorCode::Internal, "Ошибка сериализации стакана."))
        }
        "get_candles" => {
            let parsed: CandlesArgs = parse_args(args, "get_candles")?;
            if parsed.ticker.trim().is_empty() {
                return Err(ApiError::new(
                    ErrorCode::InvalidArgument,
                    "Не указан тикер для свечей.",
                )
                .with_detail("field", "ticker"));
            }
            if let Some(adapter) = ctx
                .backend
                .ccxt_market_route(parsed.account_key.as_deref())
                .await?
            {
                return ctx
                    .backend
                    .ccxt_candles(
                        &adapter,
                        &parsed.ticker,
                        parsed.venue.as_deref(),
                        &parsed.interval,
                    )
                    .await;
            }
            if let Some(adapter) = ctx
                .backend
                .quik_market_route(parsed.account_key.as_deref())
                .await?
            {
                return ctx
                    .backend
                    .quik_candles(
                        &adapter,
                        &parsed.ticker,
                        parsed.venue.as_deref(),
                        &parsed.interval,
                    )
                    .await;
            }
            if let Some(adapter) = ctx
                .backend
                .transaq_market_route(parsed.account_key.as_deref())
                .await?
            {
                return ctx
                    .backend
                    .transaq_candles(
                        &adapter,
                        &parsed.ticker,
                        parsed.venue.as_deref(),
                        &parsed.interval,
                    )
                    .await;
            }
            let bars = load_candles(&parsed.ticker, &parsed.interval)
                .await
                .map_err(|err| classify_adapter_error(&err, "get_candles"))?;
            Ok(json!({ "items": bars }))
        }
        "get_balances" => {
            let parsed: AccountOptionalArgs = parse_args(args.clone(), "get_balances")?;
            let key = key_arg(&args)?;
            let snap = ctx
                .backend
                .portfolio(key.as_ref(), parsed.account_id.as_deref())
                .await?;
            Ok(json!({
                "accountId": snap.get("accountId").cloned().unwrap_or(Value::Null),
                "accountKey": snap.get("accountKey").cloned().unwrap_or(Value::Null),
                "items": snap.get("balances").cloned().unwrap_or(json!([])),
            }))
        }
        "get_positions" => {
            let parsed: AccountOptionalArgs = parse_args(args.clone(), "get_positions")?;
            let key = key_arg(&args)?;
            let snap = ctx
                .backend
                .portfolio(key.as_ref(), parsed.account_id.as_deref())
                .await?;
            Ok(json!({
                "accountId": snap.get("accountId").cloned().unwrap_or(Value::Null),
                "accountKey": snap.get("accountKey").cloned().unwrap_or(Value::Null),
                "items": snap.get("positions").cloned().unwrap_or(json!([])),
            }))
        }
        "get_portfolio" => {
            let parsed: AccountOptionalArgs = parse_args(args.clone(), "get_portfolio")?;
            if is_all_scope(&args) {
                return ctx.backend.portfolio_all().await;
            }
            let key = key_arg(&args)?;
            ctx.backend
                .portfolio(key.as_ref(), parsed.account_id.as_deref())
                .await
        }
        "get_orders" => {
            let parsed: OrdersArgs = parse_args(args.clone(), "get_orders")?;
            if is_all_scope(&args) {
                let session = |snapshot: Vec<desk_adapter_tinvest::SandboxOrder>,
                               _scope: Option<&str>| snapshot;
                return ctx.backend.orders_all(&session).await;
            }
            let key = key_arg(&args)?;
            let session =
                |snapshot: Vec<desk_adapter_tinvest::SandboxOrder>, _scope: Option<&str>| snapshot;
            let mut body = ctx
                .backend
                .orders(key.as_ref(), parsed.account_id.as_deref(), &session)
                .await?;
            if let Some(items) = body.get_mut("items").and_then(|v| v.as_array_mut()) {
                if let Some(ref status) = parsed.status {
                    let s = status.trim();
                    if !s.is_empty() {
                        items.retain(|o| {
                            o.get("status")
                                .and_then(|v| v.as_str())
                                .map(|v| v.eq_ignore_ascii_case(s))
                                .unwrap_or(false)
                        });
                    }
                }
                if let Some(ref ticker) = parsed.ticker {
                    let t = ticker.trim();
                    if !t.is_empty() {
                        items.retain(|o| {
                            o.get("ticker")
                                .and_then(|v| v.as_str())
                                .map(|v| v.eq_ignore_ascii_case(t))
                                .unwrap_or(false)
                        });
                    }
                }
            }
            Ok(body)
        }
        "preview_order" => {
            let parsed: PreviewOrderArgs = parse_args(args.clone(), "preview_order")?;
            let _ = (
                &parsed.ticker,
                parsed.side,
                &parsed.qty_lots,
                &parsed.qty,
                &parsed.price,
            );
            if !parsed.order_type.eq_ignore_ascii_case("limit") {
                return Err(ApiError::new(
                    ErrorCode::InvalidArgument,
                    "В MVP поддерживается только тип заявки limit.",
                )
                .with_detail("field", "type"));
            }
            ctx.backend.preview(&args).await
        }
        "place_order" => {
            let parsed: PlaceOrderArgs = parse_args(args.clone(), "place_order")?;
            let _ = (
                &parsed.ticker,
                parsed.side,
                &parsed.qty_lots,
                &parsed.qty,
                &parsed.price,
            );
            let key = key_arg(&args)?;
            if !parsed.order_type.eq_ignore_ascii_case("limit") {
                if key
                    .as_ref()
                    .is_some_and(|k| k.broker_id() == desk_core::BrokerId::Ccxt)
                {
                    return Err(ApiError::new(
                        ErrorCode::Unsupported,
                        "Рыночные заявки для крипто-счетов ccxt не поддерживаются: доступны только лимитные заявки (dry-run и тестовая сеть ccxt sandbox).",
                    )
                    .with_detail("brokerId", "ccxt")
                    .with_detail("orderType", parsed.order_type));
                }
                return Err(ApiError::new(
                    ErrorCode::InvalidArgument,
                    "В MVP поддерживается только тип заявки limit.",
                )
                .with_detail("field", "type"));
            }
            // C1: accountKey is required for place, dry-run or not.
            if key.is_none() {
                return Err(desk_backend::missing_account_key("place_order"));
            }
            if parsed.dry_run {
                return ctx.backend.preview(&args).await;
            }
            let (_, _, live) = ctx.backend.check_trade(&args, "place_order", true)?;
            if !live {
                return Err(ApiError::new(
                    ErrorCode::LiveDisabled,
                    "live trading is off for this account; retry with dryRun true or enable live for this connection",
                )
                .with_detail("dryRun", "false")
                .with_detail("liveTrading", "false")
                .with_detail("accountKey", &key.unwrap().to_canonical_string()));
            }
            ctx.backend.place(&args).await
        }
        "modify_order" => {
            let parsed: ModifyOrderArgs = parse_args(args.clone(), "modify_order")?;
            if parsed.order_id.trim().is_empty() {
                return Err(ApiError::new(
                    ErrorCode::InvalidArgument,
                    "Не указан orderId для изменения заявки.",
                )
                .with_detail("field", "orderId"));
            }
            let key = key_arg(&args)?;
            if key.is_none() {
                return Err(desk_backend::missing_account_key("modify_order"));
            }
            if parsed.dry_run {
                return ctx.backend.preview_modify(&args).await;
            }
            let (_, _, live) = ctx.backend.check_trade(&args, "modify_order", true)?;
            if !live {
                return Err(ApiError::new(
                    ErrorCode::LiveDisabled,
                    "live trading is off for this account; retry with dryRun true or enable live for this connection",
                )
                .with_detail("dryRun", "false")
                .with_detail("liveTrading", "false")
                .with_detail("accountKey", &key.unwrap().to_canonical_string()));
            }
            ctx.backend.modify(&args).await
        }
        "cancel_order" => {
            let parsed: CancelOrderArgs = parse_args(args.clone(), "cancel_order")?;
            if parsed.order_id.trim().is_empty() {
                return Err(ApiError::new(
                    ErrorCode::InvalidArgument,
                    "Не указан orderId для отмены заявки.",
                )
                .with_detail("field", "orderId"));
            }
            // C1: accountKey is required for cancel, dry-run or not.
            let key = key_arg(&args)?;
            let Some(key) = key else {
                return Err(desk_backend::missing_account_key("cancel_order"));
            };
            ctx.backend.manager.route_read(Some(&key))?;
            if parsed.dry_run {
                return Ok(json!({
                    "ok": true,
                    "dryRun": true,
                    "orderId": parsed.order_id.trim(),
                    "accountKey": key.to_canonical_string(),
                    "message": "Dry-run: заявка не отменена. Передайте dryRun: false при включённом live этого подключения.",
                }));
            }
            if !ctx.backend.manager.live_allowed(&key) {
                return Err(ApiError::new(
                    ErrorCode::LiveDisabled,
                    "live trading is off for this account; retry with dryRun true or enable live for this connection",
                )
                .with_detail("dryRun", "false")
                .with_detail("liveTrading", "false")
                .with_detail("accountKey", &key.to_canonical_string()));
            }
            let noop = |_: &str| {};
            let none = |_: &str| None;
            ctx.backend.cancel(&args, &noop, &none).await
        }
        "get_portfolio_analytics" => {
            let p = analytics_params(args, "get_portfolio_analytics", false, false)?;
            ctx.backend.analytics_summary(&p).await
        }
        "get_allocation" => {
            let p = analytics_params(args, "get_allocation", false, true)?;
            ctx.backend.analytics_allocation(&p).await
        }
        "get_equity_curve" => {
            let p = analytics_params(args, "get_equity_curve", true, false)?;
            ctx.backend.analytics_equity_curve(&p).await
        }
        "get_operations_summary" => {
            let p = analytics_params(args, "get_operations_summary", false, false)?;
            ctx.backend.analytics_operations_summary(&p).await
        }
        "get_trade_journal" => {
            #[derive(Deserialize, Default)]
            #[serde(rename_all = "camelCase", deny_unknown_fields)]
            struct TradeJournalArgs {
                account_key: Option<String>,
                ticker: Option<String>,
                from: Option<String>,
                to: Option<String>,
                side: Option<String>,
                #[serde(default)]
                sync: bool,
            }
            let parsed: TradeJournalArgs = parse_args(args, "get_trade_journal")?;
            let q = desk_backend::trades::TradeJournalQuery {
                account_key: parsed.account_key,
                instrument: parsed.ticker,
                from: parsed.from,
                to: parsed.to,
                side: parsed.side,
                sync: parsed.sync,
            };
            ctx.backend.trade_journal(&q).await
        }
        "run_backtest" => {
            if !args.is_object() {
                return Err(ApiError::new(
                    ErrorCode::InvalidArgument,
                    "Параметры run_backtest должны быть JSON-объектом.",
                ));
            }
            ctx.backend.run_backtest_sync(&args).await
        }
        _ => Err(ApiError::new(
            ErrorCode::NotFound,
            format!("Неизвестный MCP tool: {name}."),
        )
        .with_detail("tool", name)),
    }
}
