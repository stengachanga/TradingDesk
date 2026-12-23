//! MCP v1 tool definitions and handlers (§16.1 & §16.2 of docs/spec-ru.md).
//!
//! All tools share the exact same domain types, safety gates, and `ApiError`
//! envelope as the UI and local HTTP feed.

use desk_adapter_tinvest::{
    cancel_sandbox_order, classify_adapter_error, list_sandbox_accounts, list_sandbox_orders,
    load_candles, load_instrument_card, load_orderbook, load_quote_bbo, load_sandbox_portfolio,
    load_sandbox_token, load_share, parse_instrument_kind, place_sandbox_limit,
    sandbox_live_opt_in, search_instruments, InstrumentSearchFilter, MAX_ORDERBOOK_DEPTH,
};
use desk_core::{preview_limit_order_with_side, ApiError, ErrorCode, Side};
use desk_engine::build_label;
use serde::Deserialize;
use serde_json::{json, Value};

/// Execution context for MCP tool calls (injectable for deterministic unit tests).
#[derive(Clone, Debug)]
pub struct McpContext {
    pub live_trading: bool,
    pub token_configured: bool,
}

impl McpContext {
    pub fn from_env() -> Self {
        Self {
            live_trading: sandbox_live_opt_in(),
            token_configured: load_sandbox_token().is_ok(),
        }
    }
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
                    "limit": { "type": "integer", "minimum": 1, "maximum": 200 }
                },
                "additionalProperties": false
            }
        }),
        json!({
            "name": "get_instrument",
            "description": "Get full instrument card (lot, priceStep, currency, ISIN, tradingStatus, secondary FIGI) by ticker and optional venue.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "ticker": { "type": "string" },
                    "venue": { "type": "string", "description": "Defaults to MOEX (TQBR)." }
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
                    "venue": { "type": "string" }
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
                    "depth": { "type": "integer", "minimum": 1, "maximum": 50, "default": 10 }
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
                    "interval": { "type": "string", "enum": ["1m", "5m", "1h", "D", "1d"], "default": "D" }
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
            "description": "Locally validate a limit order (lot size, price step, notional) without touching the broker order book.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "ticker": { "type": "string" },
                    "side": { "type": "string", "enum": ["buy", "sell"], "default": "buy" },
                    "type": { "type": "string", "enum": ["limit"], "default": "limit" },
                    "qtyLots": { "type": "integer", "minimum": 1 },
                    "price": { "type": "string", "description": "Decimal price string, e.g. \"273.97\"." }
                },
                "required": ["ticker", "qtyLots", "price"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "place_order",
            "description": "Place a limit order in T-Invest sandbox. Defaults to dryRun=true. Live placement requires dryRun=false AND TINVEST_SANDBOX_LIVE=1.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "ticker": { "type": "string" },
                    "side": { "type": "string", "enum": ["buy", "sell"], "default": "buy" },
                    "type": { "type": "string", "enum": ["limit"], "default": "limit" },
                    "qtyLots": { "type": "integer", "minimum": 1 },
                    "price": { "type": "string", "description": "Decimal price string, e.g. \"273.97\"." },
                    "dryRun": { "type": "boolean", "default": true }
                },
                "required": ["ticker", "qtyLots", "price"],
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
                    "dryRun": { "type": "boolean", "default": true }
                },
                "required": ["orderId"],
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
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TickerVenueArgs {
    ticker: String,
    venue: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OrderBookArgs {
    ticker: String,
    venue: Option<String>,
    #[serde(default = "default_depth")]
    depth: i32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CandlesArgs {
    ticker: String,
    #[serde(default = "default_interval")]
    interval: String,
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
    qty_lots: u32,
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
    qty_lots: u32,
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

/// Basic ISO 6166 ISIN validation (12 uppercase ASCII alphanumeric characters: 2 letters + 9 alnum + 1 digit).
pub fn is_valid_isin(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 12 {
        return false;
    }
    bytes[0].is_ascii_alphabetic()
        && bytes[1].is_ascii_alphabetic()
        && bytes[2..11].iter().all(|b| b.is_ascii_alphanumeric())
        && bytes[11].is_ascii_digit()
}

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
        })),
        "get_accounts" => {
            let items = list_sandbox_accounts()
                .await
                .map_err(|err| classify_adapter_error(&err, "get_accounts"))?;
            Ok(json!({ "items": items }))
        }
        "find_instruments" => {
            let parsed: FindInstrumentsArgs = parse_args(args, "find_instruments")?;
            if let Some(ref isin) = parsed.isin {
                let trimmed = isin.trim();
                if !trimmed.is_empty() && !is_valid_isin(trimmed) {
                    return Err(ApiError::new(
                        ErrorCode::InvalidFilter,
                        "isin is not a valid ISO 6166 value",
                    )
                    .with_detail("field", "isin"));
                }
            }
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
            let bars = load_candles(&parsed.ticker, &parsed.interval)
                .await
                .map_err(|err| classify_adapter_error(&err, "get_candles"))?;
            Ok(json!({ "items": bars }))
        }
        "get_balances" => {
            let parsed: AccountOptionalArgs = parse_args(args, "get_balances")?;
            let snapshot = load_sandbox_portfolio(parsed.account_id.as_deref())
                .await
                .map_err(|err| classify_adapter_error(&err, "get_balances"))?;
            match snapshot {
                Some(snap) => Ok(json!({
                    "accountId": snap.account_id,
                    "items": snap.balances,
                })),
                None => Ok(json!({
                    "accountId": Value::Null,
                    "items": [],
                })),
            }
        }
        "get_positions" => {
            let parsed: AccountOptionalArgs = parse_args(args, "get_positions")?;
            let snapshot = load_sandbox_portfolio(parsed.account_id.as_deref())
                .await
                .map_err(|err| classify_adapter_error(&err, "get_positions"))?;
            match snapshot {
                Some(snap) => Ok(json!({
                    "accountId": snap.account_id,
                    "items": snap.positions,
                })),
                None => Ok(json!({
                    "accountId": Value::Null,
                    "items": [],
                })),
            }
        }
        "get_portfolio" => {
            let parsed: AccountOptionalArgs = parse_args(args, "get_portfolio")?;
            let snapshot = load_sandbox_portfolio(parsed.account_id.as_deref())
                .await
                .map_err(|err| classify_adapter_error(&err, "get_portfolio"))?;
            match snapshot {
                Some(snap) => serde_json::to_value(snap).map_err(|_| {
                    ApiError::new(ErrorCode::Internal, "Ошибка сериализации портфеля.")
                }),
                None => Ok(json!({
                    "accountId": Value::Null,
                    "valuation": "0",
                    "valuationCurrency": "RUB",
                    "balances": [],
                    "positions": [],
                })),
            }
        }
        "get_orders" => {
            let parsed: OrdersArgs = parse_args(args, "get_orders")?;
            let mut items = list_sandbox_orders(parsed.account_id.as_deref())
                .await
                .map_err(|err| classify_adapter_error(&err, "get_orders"))?;
            if let Some(ref status) = parsed.status {
                let s = status.trim();
                if !s.is_empty() {
                    items.retain(|o| o.status.eq_ignore_ascii_case(s));
                }
            }
            if let Some(ref ticker) = parsed.ticker {
                let t = ticker.trim();
                if !t.is_empty() {
                    items.retain(|o| o.ticker.eq_ignore_ascii_case(t));
                }
            }
            Ok(json!({ "items": items }))
        }
        "preview_order" => {
            let parsed: PreviewOrderArgs = parse_args(args, "preview_order")?;
            if !parsed.order_type.eq_ignore_ascii_case("limit") {
                return Err(ApiError::new(
                    ErrorCode::InvalidArgument,
                    "В MVP поддерживается только тип заявки limit.",
                )
                .with_detail("field", "type"));
            }
            run_preview(&parsed.ticker, parsed.side, parsed.qty_lots, &parsed.price).await
        }
        "place_order" => {
            let parsed: PlaceOrderArgs = parse_args(args, "place_order")?;
            if !parsed.order_type.eq_ignore_ascii_case("limit") {
                return Err(ApiError::new(
                    ErrorCode::InvalidArgument,
                    "В MVP поддерживается только тип заявки limit.",
                )
                .with_detail("field", "type"));
            }
            if parsed.dry_run {
                return run_preview(&parsed.ticker, parsed.side, parsed.qty_lots, &parsed.price)
                    .await;
            }
            if !ctx.live_trading {
                return Err(ApiError::new(
                    ErrorCode::LiveDisabled,
                    "live trading is off; retry with dryRun true or enable TINVEST_SANDBOX_LIVE=1",
                )
                .with_detail("dryRun", "false")
                .with_detail("liveTrading", "false"));
            }
            match place_sandbox_limit(
                &parsed.ticker,
                parsed.side,
                parsed.qty_lots,
                &parsed.price,
                ctx.live_trading,
            )
            .await
            {
                Ok(Ok(order)) => serde_json::to_value(order).map_err(|_| {
                    ApiError::new(ErrorCode::Internal, "Ошибка сериализации ответа заявки.")
                }),
                Ok(Err(preview)) => serde_json::to_value(preview).map_err(|_| {
                    ApiError::new(ErrorCode::Internal, "Ошибка сериализации ответа preview.")
                }),
                Err(err) => Err(classify_adapter_error(&err, "place_order")
                    .with_detail("ticker", &parsed.ticker)),
            }
        }
        "cancel_order" => {
            let parsed: CancelOrderArgs = parse_args(args, "cancel_order")?;
            if parsed.order_id.trim().is_empty() {
                return Err(ApiError::new(
                    ErrorCode::InvalidArgument,
                    "Не указан orderId для отмены заявки.",
                )
                .with_detail("field", "orderId"));
            }
            if parsed.dry_run {
                return Ok(json!({
                    "ok": true,
                    "dryRun": true,
                    "orderId": parsed.order_id.trim(),
                    "message": "Dry-run: заявка не отменена. Передайте dryRun: false при включённом TINVEST_SANDBOX_LIVE=1.",
                }));
            }
            if !ctx.live_trading {
                return Err(ApiError::new(
                    ErrorCode::LiveDisabled,
                    "live trading is off; retry with dryRun true or enable TINVEST_SANDBOX_LIVE=1",
                )
                .with_detail("dryRun", "false")
                .with_detail("liveTrading", "false"));
            }
            cancel_sandbox_order(&parsed.order_id, ctx.live_trading)
                .await
                .map_err(|err| {
                    classify_adapter_error(&err, "cancel_order")
                        .with_detail("orderId", parsed.order_id.trim())
                })?;
            Ok(json!({
                "ok": true,
                "dryRun": false,
                "orderId": parsed.order_id.trim(),
            }))
        }
        _ => Err(ApiError::new(
            ErrorCode::NotFound,
            format!("Неизвестный MCP tool: {name}."),
        )
        .with_detail("tool", name)),
    }
}

async fn run_preview(
    ticker: &str,
    side: Side,
    qty_lots: u32,
    price: &str,
) -> Result<Value, ApiError> {
    if ticker.trim().is_empty() {
        return Err(
            ApiError::new(ErrorCode::InvalidArgument, "Не указан тикер инструмента.")
                .with_detail("field", "ticker"),
        );
    }
    let share = load_share(ticker).await.map_err(|err| {
        classify_adapter_error(&err, "preview_order").with_detail("ticker", ticker)
    })?;
    let lot = u32::try_from(share.lot).unwrap_or(0);
    let outcome = preview_limit_order_with_side(side, qty_lots, price, &share.price_step, lot);
    Ok(json!({
        "ok": outcome.ok,
        "dryRun": outcome.dry_run,
        "side": side,
        "notional": outcome.notional.as_ref().map(|v| v.as_str()),
        "issues": outcome.issues,
        "lot": share.lot,
        "priceStep": share.price_step,
    }))
}
