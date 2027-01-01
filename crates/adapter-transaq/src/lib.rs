//! TRANSAQ adapter (P5-2).
//!
//! On Windows the process loads `TXmlConnector.dll` from a path on the user's
//! machine. The DLL is not part of this repository or the source distribution.
//! On macOS and Linux every call returns `AdapterUnavailable`.
//!
//! Public instrument identity is `ticker` + `venue`. TRANSAQ `seccode` is the
//! ticker; `board` `TQBR` becomes venue `MOEX`. Other boards stay their own venue.

mod dll;
mod mapping;
mod mock;
mod session;
mod transport;
mod xml;

use std::fmt;
use std::sync::{Arc, Mutex};

use desk_core::{
    price_matches_step, AccountKey, AccountKind, AccountMode, AccountProvider, AccountStatus,
    AccountSummary, AdapterCapabilities, AdapterFuture, ApiError, BrokerAdapter, BrokerId,
    BrokerInstrumentRef, BrokerOperation, BrokerOrder, Candle, CandleInterval,
    CanonicalInstrumentKey, ConnectionId, DecimalString, ErrorCode, Instrument, MarketDataProvider,
    ModifiedOrderRef, ModifyOrderRequest, OperationsProvider, OrderStatus, PlaceOrderRequest,
    PlacedOrderRef, PortfolioPosition, PortfolioView, Quote, Side, TradingProvider,
};

pub use dll::DLL_ENV;
pub use mapping::{board_for_venue, ticker_venue};
pub use mock::MockConnector;
pub use session::{parse_interval, ConnectParams, TransaqPortfolio, TransaqSession};
pub use transport::TransaqTransport;

/// Environment fallback for the TRANSAQ password (never written to connections.json).
pub const TRANSAQ_PASSWORD_ENV: &str = "TRANSAQ_PASSWORD";
/// Environment fallback for the TRANSAQ login.
pub const TRANSAQ_LOGIN_ENV: &str = "TRANSAQ_LOGIN";
pub const TRANSAQ_HOST_ENV: &str = "TRANSAQ_HOST";
pub const TRANSAQ_PORT_ENV: &str = "TRANSAQ_PORT";

pub fn transaq_capabilities() -> AdapterCapabilities {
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
        trades_history: false,
    }
}

fn transaq_error(code: ErrorCode, message: impl Into<String>, op: &str) -> ApiError {
    ApiError::new(code, message)
        .with_detail("operation", op)
        .with_detail("brokerId", "transaq")
}

/// Secret password. `Debug` and `Display` are masked.
#[derive(Clone)]
pub struct TransaqSecret(String);

impl TransaqSecret {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for TransaqSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("TransaqSecret(***)")
    }
}

/// One TRANSAQ connection behind [`BrokerAdapter`].
pub struct TransaqAdapter {
    connection_id: ConnectionId,
    mode: AccountMode,
    login: String,
    password: TransaqSecret,
    host: String,
    port: u16,
    dll_path: Option<String>,
    live_opt_in: Arc<std::sync::atomic::AtomicBool>,
    session: Mutex<Option<TransaqSession>>,
    injected: Mutex<Option<Box<dyn TransaqTransport>>>,
}

impl fmt::Debug for TransaqAdapter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TransaqAdapter")
            .field("connection_id", &self.connection_id)
            .field("login", &self.login)
            .field("password", &self.password)
            .field("host", &self.host)
            .field("port", &self.port)
            .finish()
    }
}

impl TransaqAdapter {
    pub fn new(
        connection_id: ConnectionId,
        mode: AccountMode,
        login: impl Into<String>,
        password: impl Into<String>,
        host: impl Into<String>,
        port: u16,
        dll_path: Option<String>,
    ) -> Self {
        Self {
            connection_id,
            mode,
            login: login.into(),
            password: TransaqSecret::new(password),
            host: host.into(),
            port,
            dll_path,
            live_opt_in: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            session: Mutex::new(None),
            injected: Mutex::new(None),
        }
    }

    /// Test-only transport. Production always opens the user's DLL.
    pub fn with_transport(mut self, transport: Box<dyn TransaqTransport>) -> Self {
        self.injected = Mutex::new(Some(transport));
        self
    }

    pub fn set_live_opt_in(&self, enabled: bool) {
        self.live_opt_in
            .store(enabled, std::sync::atomic::Ordering::SeqCst);
    }

    pub fn live_opt_in(&self) -> bool {
        self.live_opt_in.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn require_live(&self, op: &str) -> Result<(), ApiError> {
        if self.live_opt_in() {
            Ok(())
        } else {
            Err(transaq_error(
                ErrorCode::LiveDisabled,
                "Торговля выключена для этого подключения TRANSAQ.",
                op,
            )
            .with_detail("connectionId", self.connection_id.as_str()))
        }
    }

    fn check_account(&self, account: &AccountKey, op: &str) -> Result<(), ApiError> {
        if account.connection_id() != &self.connection_id
            || account.broker_id() != BrokerId::Transaq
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

    fn open_transport(&self) -> Result<Box<dyn TransaqTransport>, ApiError> {
        if let Some(transport) = self
            .injected
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take()
        {
            return Ok(transport);
        }
        if !cfg!(windows) {
            return Err(dll::unavailable_os());
        }
        let path = self
            .dll_path
            .clone()
            .or_else(|| std::env::var(DLL_ENV).ok())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| dll::missing_dll(""))?;
        dll::open_dll(&path)
    }

    fn with_session<T>(
        &self,
        f: impl FnOnce(&mut TransaqSession) -> Result<T, ApiError>,
    ) -> Result<T, ApiError> {
        let mut guard = self.session.lock().unwrap_or_else(|p| p.into_inner());
        if guard.is_none() {
            if self.login.trim().is_empty() || self.password.expose().trim().is_empty() {
                return Err(transaq_error(
                    ErrorCode::Unauthenticated,
                    "Для TRANSAQ нужны логин и пароль.",
                    "connect",
                ));
            }
            if self.host.trim().is_empty() || self.port == 0 {
                return Err(transaq_error(
                    ErrorCode::InvalidArgument,
                    "Для TRANSAQ нужны host и port сервера.",
                    "connect",
                ));
            }
            let transport = self.open_transport()?;
            let mut session = TransaqSession::new(transport);
            session.connect(&ConnectParams {
                login: self.login.clone(),
                password: self.password.expose().to_string(),
                host: self.host.clone(),
                port: self.port,
            })?;
            *guard = Some(session);
        }
        f(guard.as_mut().expect("session"))
    }

    pub fn resolve_instrument(
        &self,
        ticker: &str,
        venue: Option<&str>,
    ) -> Result<(Instrument, BrokerInstrumentRef), ApiError> {
        self.with_session(|session| {
            let (instrument, board) = session.resolve(ticker, venue)?;
            let reference = BrokerInstrumentRef {
                broker_id: BrokerId::Transaq,
                canonical: CanonicalInstrumentKey::from_instrument(&instrument)?,
                ticker: instrument.ticker.clone(),
                venue: instrument.venue.clone(),
                broker_symbol: format!("{}@{}", instrument.ticker, board),
                figi: None,
                instrument_uid: instrument.broker_instrument_id.clone(),
                lot: instrument.lot,
                price_step: instrument.price_step.clone(),
                currency: instrument.currency.clone(),
                trading_status: instrument.trading_status,
                api_trade_available: instrument.api_trade_available,
            };
            Ok((instrument, reference))
        })
    }

    pub async fn accounts(&self) -> Result<Vec<AccountSummary>, ApiError> {
        let clients = self.with_session(|session| session.clients())?;
        let mut out = Vec::new();
        for client in clients {
            out.push(AccountSummary {
                account_key: AccountKey::new(
                    self.connection_id.clone(),
                    BrokerId::Transaq,
                    &client,
                )?,
                name: format!("TRANSAQ {client}"),
                kind: AccountKind::Brokerage,
                status: AccountStatus::Active,
                mode: self.mode,
            });
        }
        Ok(out)
    }

    pub async fn order_rows(&self, account: &AccountKey) -> Result<Vec<TransaqOrderRow>, ApiError> {
        self.check_account(account, "list_orders")?;
        let client = account.account_id().to_string();
        let orders = self.with_session(|session| session.orders(&client))?;
        Ok(orders
            .into_iter()
            .map(|order| TransaqOrderRow {
                order_id: order.order_id,
                account_id: client.clone(),
                ticker: order.ticker,
                venue: order.venue,
                side: match order.side {
                    Side::Buy => "buy".into(),
                    Side::Sell => "sell".into(),
                },
                order_type: "limit".into(),
                qty_lots: order.qty_lots,
                filled_qty_lots: order.filled_qty_lots,
                price: order.price,
                currency: "RUB".into(),
                status: status_label(order.status).into(),
                cancellable: matches!(
                    order.status,
                    OrderStatus::New | OrderStatus::PartiallyFilled
                ),
                created_at: None,
            })
            .collect())
    }

    pub async fn place_limit(
        &self,
        account: &AccountKey,
        ticker: &str,
        venue: Option<&str>,
        side: Side,
        qty_lots: u32,
        price: &str,
    ) -> Result<PlacedOrderRef, ApiError> {
        self.check_account(account, "place_order")?;
        self.require_live("place_order")?;
        let client = account.account_id().to_string();
        let order_id = self
            .with_session(|session| session.place(&client, ticker, venue, side, qty_lots, price))?;
        Ok(PlacedOrderRef {
            order_id,
            account_key: account.clone(),
            status: OrderStatus::New,
        })
    }

    pub async fn cancel(&self, account: &AccountKey, order_id: &str) -> Result<(), ApiError> {
        self.check_account(account, "cancel_order")?;
        self.require_live("cancel_order")?;
        self.with_session(|session| session.cancel(order_id))
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn modify_limit(
        &self,
        account: &AccountKey,
        order_id: &str,
        ticker: &str,
        venue: Option<&str>,
        qty_lots: u32,
        filled_qty_lots: u32,
        price: &str,
    ) -> Result<ModifiedOrderRef, ApiError> {
        self.check_account(account, "modify_order")?;
        self.require_live("modify_order")?;
        let price_dec = DecimalString::parse(price).map_err(|_| {
            transaq_error(
                ErrorCode::InvalidArgument,
                "Цена должна быть десятичной строкой.",
                "modify_order",
            )
        })?;
        if price.trim().starts_with('-')
            || price
                .trim()
                .parse::<f64>()
                .map(|v| v <= 0.0)
                .unwrap_or(true)
        {
            return Err(transaq_error(
                ErrorCode::InvalidArgument,
                "Цена лимитной заявки должна быть положительной.",
                "modify_order",
            ));
        }
        if !ticker.trim().is_empty() {
            if let Ok((inst, _)) = self.resolve_instrument(ticker, venue) {
                if let Some(step) = inst.price_step.as_ref() {
                    if !price_matches_step(&price_dec, step).unwrap_or(false) {
                        return Err(transaq_error(
                            ErrorCode::PriceStep,
                            "Цена не кратна шагу цены инструмента в TRANSAQ.",
                            "modify_order",
                        )
                        .with_detail("priceStep", step.as_str()));
                    }
                }
            }
        }
        let new_id = self
            .with_session(|session| session.modify(order_id, qty_lots, filled_qty_lots, price))?;
        Ok(ModifiedOrderRef {
            order_id: new_id,
            previous_order_id: order_id.trim().to_string(),
            account_key: account.clone(),
            status: OrderStatus::New,
            qty_lots,
            price: price_dec,
        })
    }

    pub async fn portfolio_json(&self, account_id: &str) -> Result<serde_json::Value, ApiError> {
        let (valuation, positions) = self.with_session(|session| session.portfolio(account_id))?;
        let positions: Vec<serde_json::Value> = positions
            .into_iter()
            .map(|(ticker, venue, qty)| {
                serde_json::json!({
                    "ticker": ticker,
                    "venue": venue,
                    "qty": qty,
                    "currency": "RUB",
                })
            })
            .collect();
        Ok(serde_json::json!({
            "accountId": account_id,
            "valuation": valuation,
            "valuationCurrency": "RUB",
            "balances": [{ "currency": "RUB", "available": valuation, "blocked": "0" }],
            "positions": positions,
        }))
    }
}

#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransaqOrderRow {
    pub order_id: String,
    pub account_id: String,
    pub ticker: String,
    pub venue: String,
    pub side: String,
    pub order_type: String,
    pub qty_lots: i64,
    pub filled_qty_lots: i64,
    pub price: Option<String>,
    pub currency: String,
    pub status: String,
    pub cancellable: bool,
    pub created_at: Option<String>,
}

fn status_label(status: OrderStatus) -> &'static str {
    match status {
        OrderStatus::New | OrderStatus::PendingNew => "new",
        OrderStatus::PartiallyFilled => "partiallyFilled",
        OrderStatus::Filled => "filled",
        OrderStatus::Cancelled | OrderStatus::PendingCancel => "cancelled",
        OrderStatus::Rejected => "rejected",
        OrderStatus::Expired => "expired",
    }
}

impl MarketDataProvider for TransaqAdapter {
    fn find_instruments<'a>(
        &'a self,
        query: &'a str,
        limit: Option<usize>,
    ) -> AdapterFuture<'a, Result<Vec<Instrument>, ApiError>> {
        Box::pin(async move { self.with_session(|s| s.find(query, limit.unwrap_or(50))) })
    }

    fn get_instrument<'a>(
        &'a self,
        ticker: &'a str,
        venue: Option<&'a str>,
    ) -> AdapterFuture<'a, Result<Instrument, ApiError>> {
        Box::pin(async move { self.resolve_instrument(ticker, venue).map(|(i, _)| i) })
    }

    fn get_quote<'a>(
        &'a self,
        ticker: &'a str,
        venue: Option<&'a str>,
    ) -> AdapterFuture<'a, Result<Quote, ApiError>> {
        Box::pin(async move { self.with_session(|s| s.quote(ticker, venue)) })
    }

    fn get_orderbook<'a>(
        &'a self,
        ticker: &'a str,
        venue: Option<&'a str>,
        depth: i32,
    ) -> AdapterFuture<'a, Result<desk_core::OrderBookSnapshot, ApiError>> {
        Box::pin(async move { self.with_session(|s| s.orderbook(ticker, venue, depth)) })
    }

    fn get_candles<'a>(
        &'a self,
        ticker: &'a str,
        venue: Option<&'a str>,
        interval: CandleInterval,
    ) -> AdapterFuture<'a, Result<Vec<Candle>, ApiError>> {
        Box::pin(async move { self.with_session(|s| s.candles(ticker, venue, interval)) })
    }
}

impl AccountProvider for TransaqAdapter {
    fn list_accounts(&self) -> AdapterFuture<'_, Result<Vec<AccountSummary>, ApiError>> {
        Box::pin(self.accounts())
    }

    fn get_portfolio<'a>(
        &'a self,
        account: &'a AccountKey,
    ) -> AdapterFuture<'a, Result<PortfolioView, ApiError>> {
        Box::pin(async move {
            self.check_account(account, "get_portfolio")?;
            let (valuation, positions) =
                self.with_session(|s| s.portfolio(account.account_id()))?;
            Ok(PortfolioView {
                account_key: account.clone(),
                valuation,
                valuation_currency: "RUB".into(),
                positions: positions
                    .into_iter()
                    .map(|(ticker, venue, qty)| PortfolioPosition {
                        ticker,
                        venue,
                        qty,
                        currency: "RUB".into(),
                    })
                    .collect(),
            })
        })
    }
}

impl TradingProvider for TransaqAdapter {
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
                    status: OrderStatus::New,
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
            let price = request.price.as_str().to_string();
            DecimalString::parse(&price).map_err(|_| {
                ApiError::new(
                    ErrorCode::InvalidArgument,
                    "Цена должна быть десятичной строкой.",
                )
            })?;
            self.place_limit(
                &request.account,
                &request.instrument.ticker,
                Some(&request.instrument.venue),
                request.side,
                request.qty_lots,
                &price,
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
            if request.instrument.broker_id != BrokerId::Transaq {
                return Err(ApiError::new(
                    ErrorCode::AccountMismatch,
                    "Инструмент задан правилами другого брокера.",
                )
                .with_detail("operation", "modify_order"));
            }
            self.modify_limit(
                &request.account,
                &request.order_id,
                &request.instrument.ticker,
                Some(&request.instrument.venue),
                request.qty_lots,
                request.filled_qty_lots,
                request.price.as_str(),
            )
            .await
        })
    }
}

impl OperationsProvider for TransaqAdapter {
    fn list_operations<'a>(
        &'a self,
        account: &'a AccountKey,
    ) -> AdapterFuture<'a, Result<Vec<BrokerOperation>, ApiError>> {
        Box::pin(async move {
            self.check_account(account, "list_operations")?;
            Err(transaq_error(
                ErrorCode::AdapterUnavailable,
                "История операций TRANSAQ не загружается.",
                "list_operations",
            ))
        })
    }

    fn list_trades<'a>(
        &'a self,
        account: &'a AccountKey,
    ) -> AdapterFuture<'a, Result<Vec<desk_core::BrokerTrade>, ApiError>> {
        Box::pin(async move {
            self.check_account(account, "list_trades")?;
            Err(transaq_error(
                ErrorCode::AdapterUnavailable,
                "История сделок TRANSAQ не загружается; исполненные заявки фиксируются из снимка заявок.",
                "list_trades",
            ))
        })
    }
}

impl BrokerAdapter for TransaqAdapter {
    fn broker_id(&self) -> BrokerId {
        BrokerId::Transaq
    }
    fn connection_id(&self) -> &ConnectionId {
        &self.connection_id
    }
    fn mode(&self) -> AccountMode {
        self.mode
    }
    fn capabilities(&self) -> AdapterCapabilities {
        transaq_capabilities()
    }
}
