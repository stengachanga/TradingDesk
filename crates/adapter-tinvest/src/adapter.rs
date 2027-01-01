//! T-Invest implementation of the V2-1 `BrokerAdapter` boundary.
//!
//! The adapter is bound to one `ConnectionId` and always addresses accounts by
//! `AccountKey`: it never falls back to the first sandbox account. The MVP HTTP
//! and MCP routes keep calling the existing functions and are not changed.
//!
//! Live gate: the adapter carries its own per-connection opt-in (default
//! `false`). The legacy `TINVEST_SANDBOX_LIVE=1` flag is honoured only by the
//! default T-Invest sandbox connection.

use desk_core::{
    AccountKey, AccountMode, AccountProvider, AccountSummary, AdapterCapabilities, AdapterFuture,
    ApiError, BrokerAdapter, BrokerId, BrokerInstrumentRef, BrokerOperation, BrokerOrder,
    CandleInterval, ConnectionId, DecimalString, ErrorCode, Instrument, MarketDataProvider,
    ModifiedOrderRef, ModifyOrderRequest, OperationsProvider, OrderBookLevel, OrderBookSnapshot,
    OrderStatus, PlaceOrderRequest, PlacedOrderRef, PortfolioPosition, PortfolioView, Quote, Side,
    TradingProvider,
};
use tonic::Request;

use crate::api::sandbox_service_client::SandboxServiceClient;
use crate::api::{CancelOrderRequest, OrderType, PostOrderRequest, Quotation, TimeInForceType};
use crate::{sandbox_channel, InvestHeaders};

/// Capabilities of the T-Invest sandbox adapter.
///
/// Production trading is closed for the whole MVP, so `live_trading` is `false`.
/// Operations history (sandbox, GetSandboxOperationsByCursor) is available since V2-6.
pub const fn tinvest_capabilities() -> AdapterCapabilities {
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
        operations_history: true,
        trades_history: true,
    }
}

/// One T-Invest sandbox connection behind the `BrokerAdapter` traits.
#[derive(Clone, Debug)]
pub struct TInvestAdapter {
    connection_id: ConnectionId,
    live_opt_in: bool,
}

impl TInvestAdapter {
    /// The default connection backed by `TINVEST_SANDBOX_TOKEN`.
    /// Its live opt-in follows the legacy `TINVEST_SANDBOX_LIVE=1` flag.
    pub fn default_sandbox() -> Self {
        Self {
            connection_id: ConnectionId::default_tinvest_sandbox(),
            live_opt_in: crate::sandbox_live_opt_in(),
        }
    }

    /// An additional T-Invest sandbox connection. Live opt-in starts `false`;
    /// the legacy environment flag never applies to it.
    pub fn sandbox_connection(connection_id: ConnectionId) -> Self {
        Self {
            connection_id,
            live_opt_in: false,
        }
    }

    /// Explicit per-connection opt-in.
    pub fn set_live_opt_in(&mut self, enabled: bool) {
        self.live_opt_in = enabled;
    }

    pub fn live_opt_in(&self) -> bool {
        self.live_opt_in
    }

    /// The key must name this connection and T-Invest. Otherwise `AccountMismatch`.
    fn check_account(&self, account: &AccountKey, op: &str) -> Result<(), ApiError> {
        if account.broker_id() != BrokerId::TInvest
            || account.connection_id() != &self.connection_id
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
        if self.live_opt_in {
            Ok(())
        } else {
            Err(ApiError::new(
                ErrorCode::LiveDisabled,
                "Live выключен для этого подключения T-Invest.",
            )
            .with_detail("operation", op)
            .with_detail("connectionId", self.connection_id.as_str()))
        }
    }
}

fn interval_label(interval: CandleInterval) -> &'static str {
    match interval {
        CandleInterval::M1 => "1m",
        CandleInterval::M5 => "5m",
        CandleInterval::M15 => "15m",
        CandleInterval::H1 => "1h",
        CandleInterval::D1 => "1d",
        CandleInterval::W1 => "1w",
    }
}

fn decimal(text: &str) -> Option<DecimalString> {
    DecimalString::parse(text).ok()
}

fn order_status(status: &str) -> OrderStatus {
    match status {
        "pendingNew" => OrderStatus::PendingNew,
        "new" => OrderStatus::New,
        "partiallyFilled" => OrderStatus::PartiallyFilled,
        "filled" => OrderStatus::Filled,
        "pendingCancel" => OrderStatus::PendingCancel,
        "cancelled" => OrderStatus::Cancelled,
        "rejected" => OrderStatus::Rejected,
        "expired" => OrderStatus::Expired,
        _ => OrderStatus::PendingNew,
    }
}

fn side_of(side: &str) -> Side {
    if side == "sell" {
        Side::Sell
    } else {
        Side::Buy
    }
}

/// Ensure the explicit account exists on this sandbox token. Never picks another account.
async fn ensure_account_exists(account_id: &str, op: &str) -> Result<(), ApiError> {
    let accounts = crate::list_sandbox_accounts()
        .await
        .map_err(|err| crate::classify_adapter_error(&err, op))?;
    if accounts.iter().any(|a| a.account_id == account_id) {
        Ok(())
    } else {
        Err(ApiError::new(
            ErrorCode::NotFound,
            "Счёт accountKey не найден в песочнице.",
        )
        .with_detail("operation", op))
    }
}

impl MarketDataProvider for TInvestAdapter {
    fn find_instruments<'a>(
        &'a self,
        query: &'a str,
        limit: Option<usize>,
    ) -> AdapterFuture<'a, Result<Vec<Instrument>, ApiError>> {
        Box::pin(async move {
            let filter = crate::InstrumentSearchFilter {
                query: Some(query.to_string()),
                limit,
                ..crate::InstrumentSearchFilter::default()
            };
            crate::search_instruments(&filter).await
        })
    }

    fn get_instrument<'a>(
        &'a self,
        ticker: &'a str,
        venue: Option<&'a str>,
    ) -> AdapterFuture<'a, Result<Instrument, ApiError>> {
        Box::pin(async move { crate::load_instrument_card(ticker, venue).await })
    }

    fn get_quote<'a>(
        &'a self,
        ticker: &'a str,
        venue: Option<&'a str>,
    ) -> AdapterFuture<'a, Result<Quote, ApiError>> {
        Box::pin(async move {
            let bbo = crate::load_quote_bbo(ticker, venue).await?;
            Ok(Quote {
                ticker: bbo.ticker,
                venue: bbo.venue,
                last: bbo.last.as_deref().and_then(decimal),
                bid: bbo.bid.as_deref().and_then(decimal),
                ask: bbo.ask.as_deref().and_then(decimal),
                trading_status: bbo.trading_status,
                qty_unit: bbo.qty_unit,
                as_of: bbo.as_of.unwrap_or_default(),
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
            let book = crate::load_orderbook(ticker, venue, depth).await?;
            let level = |l: &crate::OrderBookLevel| OrderBookLevel {
                price: l.price.clone(),
                qty: l.qty.clone(),
            };
            Ok(OrderBookSnapshot {
                ticker: book.ticker,
                venue: book.venue,
                depth: book.depth,
                bids: book.bids.iter().map(level).collect(),
                asks: book.asks.iter().map(level).collect(),
            })
        })
    }

    fn get_candles<'a>(
        &'a self,
        ticker: &'a str,
        venue: Option<&'a str>,
        interval: CandleInterval,
    ) -> AdapterFuture<'a, Result<Vec<desk_core::Candle>, ApiError>> {
        Box::pin(async move {
            let bars = crate::load_candles(ticker, interval_label(interval))
                .await
                .map_err(|err| crate::classify_adapter_error(&err, "get_candles"))?;
            let venue = venue.unwrap_or("MOEX").to_string();
            let zero = || DecimalString::parse("0").expect("zero is a decimal");
            Ok(bars
                .into_iter()
                .map(|bar| desk_core::Candle {
                    ticker: ticker.to_string(),
                    venue: venue.clone(),
                    interval,
                    open: decimal(&bar.open).unwrap_or_else(zero),
                    high: decimal(&bar.high).unwrap_or_else(zero),
                    low: decimal(&bar.low).unwrap_or_else(zero),
                    close: decimal(&bar.close).unwrap_or_else(zero),
                    volume: decimal(&bar.volume).unwrap_or_else(zero),
                    time: bar.time.to_string(),
                    is_complete: bar.is_complete,
                })
                .collect())
        })
    }
}

impl AccountProvider for TInvestAdapter {
    fn list_accounts(&self) -> AdapterFuture<'_, Result<Vec<AccountSummary>, ApiError>> {
        Box::pin(async move {
            let accounts = crate::list_sandbox_accounts()
                .await
                .map_err(|err| crate::classify_adapter_error(&err, "get_accounts"))?;
            accounts
                .iter()
                .map(|account| {
                    AccountSummary::from_account(
                        &self.connection_id,
                        BrokerId::TInvest,
                        AccountMode::Sandbox,
                        account,
                    )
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
            ensure_account_exists(account.account_id(), "get_portfolio").await?;
            let snapshot = crate::load_sandbox_portfolio(Some(account.account_id()))
                .await
                .map_err(|err| crate::classify_adapter_error(&err, "get_portfolio"))?
                .ok_or_else(|| ApiError::new(ErrorCode::NotFound, "Портфель счёта не найден."))?;
            Ok(PortfolioView {
                account_key: account.clone(),
                valuation: snapshot.valuation,
                valuation_currency: snapshot.valuation_currency,
                positions: snapshot
                    .positions
                    .into_iter()
                    .map(|p| PortfolioPosition {
                        ticker: p.ticker,
                        venue: p.venue,
                        qty: p.qty,
                        currency: p.currency,
                    })
                    .collect(),
            })
        })
    }
}

impl TradingProvider for TInvestAdapter {
    fn list_orders<'a>(
        &'a self,
        account: &'a AccountKey,
    ) -> AdapterFuture<'a, Result<Vec<BrokerOrder>, ApiError>> {
        Box::pin(async move {
            self.check_account(account, "get_orders")?;
            ensure_account_exists(account.account_id(), "get_orders").await?;
            let orders = crate::list_sandbox_orders(Some(account.account_id()))
                .await
                .map_err(|err| crate::classify_adapter_error(&err, "get_orders"))?;
            Ok(orders
                .into_iter()
                .map(|o| BrokerOrder {
                    order_id: o.order_id,
                    account_key: account.clone(),
                    ticker: o.ticker,
                    venue: o.venue,
                    side: side_of(&o.side),
                    qty_lots: o.qty_lots,
                    filled_qty_lots: o.filled_qty_lots,
                    price: o.price,
                    status: order_status(&o.status),
                    created_at: o.created_at,
                })
                .collect())
        })
    }

    #[allow(deprecated)]
    fn place_limit_order(
        &self,
        request: PlaceOrderRequest,
    ) -> AdapterFuture<'_, Result<PlacedOrderRef, ApiError>> {
        Box::pin(async move {
            self.check_account(&request.account, "place_order")?;
            self.require_live("place_order")?;
            let instrument: &BrokerInstrumentRef = &request.instrument;
            if instrument.broker_id != BrokerId::TInvest {
                return Err(ApiError::new(
                    ErrorCode::AccountMismatch,
                    "Инструмент задан правилами другого брокера.",
                )
                .with_detail("operation", "place_order"));
            }
            if request.qty_lots == 0 {
                return Err(ApiError::new(
                    ErrorCode::LotSize,
                    "Количество лотов должно быть больше нуля.",
                ));
            }
            if let Some(step) = instrument.price_step.as_ref() {
                if !desk_core::price_matches_step(&request.price, step).unwrap_or(false) {
                    return Err(ApiError::new(
                        ErrorCode::PriceStep,
                        "Цена не кратна шагу цены инструмента у этого брокера.",
                    )
                    .with_detail("operation", "place_order"));
                }
            }
            let (units, nano) = desk_core::decimal_to_units_nano(request.price.as_str())
                .map_err(|_| ApiError::new(ErrorCode::InvalidArgument, "Некорректная цена."))?;
            if units < 0 || nano < 0 || (units == 0 && nano == 0) {
                return Err(ApiError::new(
                    ErrorCode::InvalidArgument,
                    "Цена лимитной заявки должна быть положительной.",
                ));
            }
            ensure_account_exists(request.account.account_id(), "place_order").await?;
            let token = crate::load_sandbox_token()
                .map_err(|err| crate::classify_adapter_error(&err, "place_order"))?;
            let channel = sandbox_channel().await.map_err(|_| {
                ApiError::new(ErrorCode::Unavailable, "Песочница T-Invest недоступна.")
            })?;
            let mut sandbox =
                SandboxServiceClient::with_interceptor(channel, InvestHeaders::sandbox(token));
            let order_id = request
                .client_order_id
                .clone()
                .unwrap_or_else(crate::orders::new_client_order_id);
            let response = sandbox
                .post_sandbox_order(Request::new(PostOrderRequest {
                    figi: None,
                    quantity: i64::from(request.qty_lots),
                    price: Some(Quotation { units, nano }),
                    direction: crate::order_direction(request.side),
                    account_id: request.account.account_id().to_string(),
                    order_type: OrderType::Limit as i32,
                    order_id,
                    instrument_id: instrument.broker_symbol.clone(),
                    time_in_force: TimeInForceType::TimeInForceDay as i32,
                    price_type: 0,
                    confirm_margin_trade: false,
                }))
                .await
                .map_err(|status| crate::map_tonic_status(&status, "place_order"))?
                .into_inner();
            Ok(PlacedOrderRef {
                order_id: response.order_id,
                account_key: request.account,
                status: match response.execution_report_status {
                    1 => OrderStatus::Filled,
                    2 => OrderStatus::Rejected,
                    3 => OrderStatus::Cancelled,
                    5 => OrderStatus::PartiallyFilled,
                    _ => OrderStatus::New,
                },
            })
        })
    }

    fn cancel_order<'a>(
        &'a self,
        account: &'a AccountKey,
        order_id: &'a str,
    ) -> AdapterFuture<'a, Result<(), ApiError>> {
        Box::pin(async move {
            self.check_account(account, "cancel_order")?;
            self.require_live("cancel_order")?;
            if order_id.trim().is_empty() {
                return Err(ApiError::new(
                    ErrorCode::InvalidArgument,
                    "Не указан orderId.",
                ));
            }
            ensure_account_exists(account.account_id(), "cancel_order").await?;
            let token = crate::load_sandbox_token()
                .map_err(|err| crate::classify_adapter_error(&err, "cancel_order"))?;
            let channel = sandbox_channel().await.map_err(|_| {
                ApiError::new(ErrorCode::Unavailable, "Песочница T-Invest недоступна.")
            })?;
            let mut sandbox =
                SandboxServiceClient::with_interceptor(channel, InvestHeaders::sandbox(token));
            sandbox
                .cancel_sandbox_order(Request::new(CancelOrderRequest {
                    account_id: account.account_id().to_string(),
                    order_id: order_id.trim().to_string(),
                    order_id_type: None,
                }))
                .await
                .map_err(|status| crate::map_tonic_status(&status, "cancel_order"))?;
            Ok(())
        })
    }

    fn modify_limit_order(
        &self,
        request: ModifyOrderRequest,
    ) -> AdapterFuture<'_, Result<ModifiedOrderRef, ApiError>> {
        Box::pin(async move {
            self.check_account(&request.account, "modify_order")?;
            self.require_live("modify_order")?;
            if request.instrument.broker_id != BrokerId::TInvest {
                return Err(ApiError::new(
                    ErrorCode::AccountMismatch,
                    "Инструмент задан правилами другого брокера.",
                )
                .with_detail("operation", "modify_order"));
            }
            if request.order_id.trim().is_empty() {
                return Err(
                    ApiError::new(ErrorCode::InvalidArgument, "Не указан orderId.")
                        .with_detail("operation", "modify_order"),
                );
            }
            if request.qty_lots == 0 {
                return Err(ApiError::new(
                    ErrorCode::LotSize,
                    "Количество лотов должно быть больше нуля.",
                )
                .with_detail("operation", "modify_order"));
            }
            if request.qty_lots < request.filled_qty_lots {
                return Err(ApiError::new(
                    ErrorCode::InvalidArgument,
                    "Новое количество лотов меньше уже исполненного объёма.",
                )
                .with_detail("operation", "modify_order"));
            }
            ensure_account_exists(request.account.account_id(), "modify_order").await?;
            let result = crate::replace_sandbox_order_on_account(
                request.account.account_id(),
                &request.order_id,
                &request.instrument.ticker,
                request.side,
                request.qty_lots,
                request.filled_qty_lots,
                request.price.as_str(),
                request.client_order_id.as_deref(),
                self.live_opt_in,
            )
            .await
            .map_err(|err| crate::classify_adapter_error(&err, "modify_order"))?;
            match result {
                Ok(placed) => Ok(ModifiedOrderRef {
                    order_id: placed.order_id,
                    previous_order_id: request.order_id,
                    account_key: request.account,
                    status: order_status(&placed.status),
                    qty_lots: request.qty_lots,
                    price: request.price,
                }),
                Err(preview) => {
                    let issue = preview.issues.first();
                    let code = match issue.map(|i| i.code.as_str()) {
                        Some("PriceStep") => ErrorCode::PriceStep,
                        Some("LotSize") => ErrorCode::LotSize,
                        Some("LiveDisabled") => ErrorCode::LiveDisabled,
                        Some("Rejected") => ErrorCode::Rejected,
                        _ => ErrorCode::InvalidArgument,
                    };
                    let msg = issue
                        .map(|i| i.message.clone())
                        .unwrap_or_else(|| "Изменение заявки не прошло проверку.".into());
                    Err(ApiError::new(code, msg).with_detail("operation", "modify_order"))
                }
            }
        })
    }
}

impl OperationsProvider for TInvestAdapter {
    fn list_operations<'a>(
        &'a self,
        account: &'a AccountKey,
    ) -> AdapterFuture<'a, Result<Vec<BrokerOperation>, ApiError>> {
        Box::pin(async move {
            self.check_account(account, "get_operations")?;
            // V2-6: sandbox operations history via GetSandboxOperationsByCursor.
            crate::load_sandbox_operations(account, None).await
        })
    }

    fn list_trades<'a>(
        &'a self,
        account: &'a AccountKey,
    ) -> AdapterFuture<'a, Result<Vec<desk_core::BrokerTrade>, ApiError>> {
        Box::pin(async move {
            self.check_account(account, "list_trades")?;
            let ops = crate::load_sandbox_operations(account, None).await?;
            Ok(operations_to_trades(&ops))
        })
    }
}

/// Convert executed buy/sell `BrokerOperation` rows into `BrokerTrade` fills (R-11).
pub fn operations_to_trades(ops: &[BrokerOperation]) -> Vec<desk_core::BrokerTrade> {
    let mut out = Vec::new();
    for op in ops {
        let side = match op.kind.as_str() {
            "buy" => Side::Buy,
            "sell" => Side::Sell,
            _ => continue,
        };
        let ticker = op.ticker.trim().to_ascii_uppercase();
        if ticker.is_empty() {
            continue;
        }
        let venue = if op.venue.trim().is_empty() {
            "MOEX".to_string()
        } else {
            op.venue.trim().to_ascii_uppercase()
        };
        let price = match op.price.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(p) => p.to_string(),
            None => continue,
        };
        let qty = op.quantity.trim();
        if qty.is_empty() || qty == "0" {
            continue;
        }
        let canonical = desk_core::CanonicalInstrumentKey::ticker_venue(&ticker, &venue)
            .map(|k| k.to_canonical_string())
            .unwrap_or_else(|_| format!("tv:{ticker}@{venue}"));
        out.push(desk_core::BrokerTrade {
            trade_id: op.operation_id.clone(),
            account_key: op.account_key.clone(),
            order_id: None,
            canonical_instrument: canonical,
            ticker,
            venue,
            side,
            qty: qty.trim_start_matches('-').to_string(),
            price,
            currency: if op.currency.trim().is_empty() {
                "RUB".to_string()
            } else {
                op.currency.trim().to_ascii_uppercase()
            },
            fee: op
                .commission
                .as_deref()
                .map(|c| c.trim().trim_start_matches('-').to_string())
                .filter(|c| !c.is_empty() && c != "0"),
            executed_at: op.time.clone(),
            source: "tinvest:operations".to_string(),
        });
    }
    out
}

impl BrokerAdapter for TInvestAdapter {
    fn broker_id(&self) -> BrokerId {
        BrokerId::TInvest
    }

    fn connection_id(&self) -> &ConnectionId {
        &self.connection_id
    }

    fn mode(&self) -> AccountMode {
        AccountMode::Sandbox
    }

    fn capabilities(&self) -> AdapterCapabilities {
        tinvest_capabilities()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block_on<T>(future: impl std::future::Future<Output = T>) -> T {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(future)
    }

    fn request(account: AccountKey, broker: BrokerId) -> PlaceOrderRequest {
        let instrument = BrokerInstrumentRef {
            broker_id: broker,
            canonical: desk_core::CanonicalInstrumentKey::ticker_venue("SBER", "MOEX").unwrap(),
            ticker: "SBER".into(),
            venue: "MOEX".into(),
            broker_symbol: "SBER_TQBR".into(),
            figi: None,
            instrument_uid: None,
            lot: 10,
            price_step: None,
            currency: "RUB".into(),
            trading_status: desk_core::TradingStatus::Unknown,
            api_trade_available: true,
        };
        PlaceOrderRequest {
            account,
            instrument,
            side: Side::Buy,
            qty_lots: 1,
            price: DecimalString::parse("250.00").unwrap(),
            client_order_id: None,
        }
    }

    #[test]
    fn capabilities_describe_sandbox_only_tinvest() {
        let caps = tinvest_capabilities();
        assert!(caps.quotes && caps.orderbook && caps.candles && caps.accounts);
        assert!(caps.portfolio && caps.orders && caps.sandbox);
        assert!(!caps.live_trading);
        assert!(caps.operations_history);
        let adapter: Box<dyn BrokerAdapter> = Box::new(TInvestAdapter::default_sandbox());
        assert_eq!(adapter.broker_id(), BrokerId::TInvest);
        assert_eq!(adapter.mode(), AccountMode::Sandbox);
        assert!(adapter.connection_id().is_default_tinvest_sandbox());
    }

    #[test]
    fn extra_connection_never_inherits_legacy_live_flag() {
        let extra = TInvestAdapter::sandbox_connection(ConnectionId::parse("tinvest-2").unwrap());
        assert!(!extra.live_opt_in());
        let err = extra.require_live("place_order").unwrap_err();
        assert_eq!(err.code, ErrorCode::LiveDisabled);
    }

    #[test]
    fn trading_calls_reject_foreign_account_keys_before_network() {
        let adapter = TInvestAdapter::sandbox_connection(ConnectionId::parse("tinvest-2").unwrap());
        let foreign = AccountKey::default_tinvest_sandbox("acc-1").unwrap();
        let other_broker = AccountKey::new(
            ConnectionId::parse("tinvest-2").unwrap(),
            BrokerId::Finam,
            "acc-1",
        )
        .unwrap();
        for key in [&foreign, &other_broker] {
            let err = block_on(adapter.list_orders(key)).unwrap_err();
            assert_eq!(err.code, ErrorCode::AccountMismatch);
            let err = block_on(adapter.cancel_order(key, "ord-1")).unwrap_err();
            assert_eq!(err.code, ErrorCode::AccountMismatch);
            let err = block_on(adapter.get_portfolio(key)).unwrap_err();
            assert_eq!(err.code, ErrorCode::AccountMismatch);
            let err = block_on(adapter.place_limit_order(request(key.clone(), BrokerId::TInvest)))
                .unwrap_err();
            assert_eq!(err.code, ErrorCode::AccountMismatch);
        }
    }

    #[test]
    fn place_on_own_account_is_live_disabled_without_opt_in_and_checks_broker_rules() {
        let mut adapter =
            TInvestAdapter::sandbox_connection(ConnectionId::parse("tinvest-2").unwrap());
        let own = AccountKey::new(
            ConnectionId::parse("tinvest-2").unwrap(),
            BrokerId::TInvest,
            "acc-1",
        )
        .unwrap();
        let err = block_on(adapter.place_limit_order(request(own.clone(), BrokerId::TInvest)))
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::LiveDisabled);
        let err = block_on(adapter.cancel_order(&own, "ord-1")).unwrap_err();
        assert_eq!(err.code, ErrorCode::LiveDisabled);

        adapter.set_live_opt_in(true);
        let err =
            block_on(adapter.place_limit_order(request(own.clone(), BrokerId::Finam))).unwrap_err();
        assert_eq!(err.code, ErrorCode::AccountMismatch);
        adapter.set_live_opt_in(false);

        // V2-6: operations of another connection are rejected before any network call.
        let foreign = AccountKey::parse("other:tinvest:acc-1").unwrap();
        let err = block_on(adapter.list_operations(&foreign)).unwrap_err();
        assert_eq!(err.code, ErrorCode::AccountMismatch);
    }

    #[test]
    fn status_mapping_covers_blotter_statuses() {
        assert_eq!(order_status("cancelled"), OrderStatus::Cancelled);
        assert_eq!(
            order_status("partiallyFilled"),
            OrderStatus::PartiallyFilled
        );
        assert_eq!(side_of("sell"), Side::Sell);
    }

    #[test]
    fn universal_conformance_suite_offline_guards() {
        use desk_core::conformance::{assert_adapter_conformance, ConformanceConfig};

        let conn = ConnectionId::parse("tinvest-conf").unwrap();
        let locked = TInvestAdapter::sandbox_connection(conn.clone());
        let own = AccountKey::new(conn.clone(), BrokerId::TInvest, "acc-1").unwrap();
        let cfg = ConformanceConfig {
            expected_broker: BrokerId::TInvest,
            expected_connection: conn,
            expected_mode: AccountMode::Sandbox,
            sample_ticker: "DEMO".to_string(),
            sample_venue: Some("MOEX".to_string()),
            own_account: own.clone(),
            instrument_ref: request(own, BrokerId::TInvest).instrument,
            valid_price: DecimalString::parse("100.00").unwrap(),
            off_step_price: None,
            check_reads: false,
            check_live_cycle: false,
        };
        block_on(assert_adapter_conformance(&locked, None, &cfg));
    }
}
