//! QUIK client (P5-3).
//!
//! Orders go to an already installed QUIK through `TRANS2QUIK.DLL` from that
//! installation. The DLL is not part of this repository. QUIK stays the
//! broker's terminal. On macOS and Linux calls return `AdapterUnavailable`.

mod dll;
mod mapping;
mod mock;
mod status;
mod transport;

use std::fmt;
use std::sync::{Arc, Mutex};

use desk_core::{
    AccountKey, AccountKind, AccountMode, AccountProvider, AccountStatus, AccountSummary,
    AdapterCapabilities, AdapterFuture, ApiError, BrokerAdapter, BrokerId, BrokerInstrumentRef,
    BrokerOperation, BrokerOrder, Candle, CandleInterval, CanonicalInstrumentKey, ConnectionId,
    DecimalString, ErrorCode, Instrument, MarketDataProvider, OperationsProvider, OrderStatus,
    PlaceOrderRequest, PlacedOrderRef, PortfolioPosition, PortfolioView, Quote, Side,
    TradingProvider,
};

pub use dll::{DIR_ENV, DLL_ENV};
pub use mapping::{class_for_venue, kill_order_transaction, new_order_transaction, ticker_venue};
pub use mock::MockQuik;
pub use status::{map_order_status, status_label};
pub use transport::{QuikOrder, QuikPortfolio, QuikTransport};

pub fn quik_capabilities() -> AdapterCapabilities {
    AdapterCapabilities {
        quotes: true,
        orderbook: true,
        candles: true,
        accounts: true,
        portfolio: true,
        orders: true,
        modify_orders: false,
        sandbox: false,
        live_trading: false,
        operations_history: false,
        trades_history: false,
    }
}

fn quik_error(code: ErrorCode, message: impl Into<String>, op: &str) -> ApiError {
    ApiError::new(code, message)
        .with_detail("operation", op)
        .with_detail("brokerId", "quik")
}

pub struct QuikAdapter {
    connection_id: ConnectionId,
    mode: AccountMode,
    account_hint: Option<String>,
    quik_dir: String,
    dll_path: Option<String>,
    live_opt_in: Arc<std::sync::atomic::AtomicBool>,
    transport: Mutex<Option<Box<dyn QuikTransport>>>,
    injected: Mutex<Option<Box<dyn QuikTransport>>>,
}

impl fmt::Debug for QuikAdapter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("QuikAdapter")
            .field("connection_id", &self.connection_id)
            .field("quik_dir", &self.quik_dir)
            .finish()
    }
}

impl QuikAdapter {
    pub fn new(
        connection_id: ConnectionId,
        mode: AccountMode,
        quik_dir: impl Into<String>,
        dll_path: Option<String>,
        account_hint: Option<String>,
    ) -> Self {
        Self {
            connection_id,
            mode,
            account_hint,
            quik_dir: quik_dir.into(),
            dll_path,
            live_opt_in: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            transport: Mutex::new(None),
            injected: Mutex::new(None),
        }
    }

    pub fn with_transport(self, transport: Box<dyn QuikTransport>) -> Self {
        *self.injected.lock().unwrap_or_else(|p| p.into_inner()) = Some(transport);
        self
    }

    pub fn set_live_opt_in(&self, enabled: bool) {
        self.live_opt_in
            .store(enabled, std::sync::atomic::Ordering::SeqCst);
    }

    fn require_live(&self, op: &str) -> Result<(), ApiError> {
        if self.live_opt_in.load(std::sync::atomic::Ordering::SeqCst) {
            Ok(())
        } else {
            Err(quik_error(
                ErrorCode::LiveDisabled,
                "Торговля выключена для этого подключения QUIK.",
                op,
            ))
        }
    }

    fn check_account(&self, account: &AccountKey, op: &str) -> Result<(), ApiError> {
        if account.connection_id() != &self.connection_id || account.broker_id() != BrokerId::Quik {
            return Err(ApiError::new(
                ErrorCode::AccountMismatch,
                "accountKey принадлежит другому подключению или брокеру.",
            )
            .with_detail("operation", op)
            .with_detail("accountKey", account.to_canonical_string()));
        }
        Ok(())
    }

    fn call<T>(
        &self,
        f: impl FnOnce(&mut dyn QuikTransport) -> Result<T, ApiError>,
    ) -> Result<T, ApiError> {
        let mut slot = self.transport.lock().unwrap_or_else(|p| p.into_inner());
        if slot.is_none() {
            let injected = self
                .injected
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .take();
            let transport = if let Some(transport) = injected {
                transport
            } else if !cfg!(windows) {
                return Err(dll::unavailable_os());
            } else {
                let dll = self
                    .dll_path
                    .clone()
                    .or_else(|| std::env::var(DLL_ENV).ok())
                    .filter(|s| !s.trim().is_empty())
                    .ok_or_else(|| dll::missing_dll(""))?;
                let dir = if self.quik_dir.trim().is_empty() {
                    std::env::var(DIR_ENV).unwrap_or_default()
                } else {
                    self.quik_dir.clone()
                };
                if dir.trim().is_empty() {
                    return Err(quik_error(
                        ErrorCode::InvalidArgument,
                        "Для QUIK нужен каталог установленного терминала (INFO.EXE).",
                        "connect",
                    ));
                }
                dll::open_dll(&dll, &dir)?
            };
            *slot = Some(transport);
        }
        f(slot.as_mut().unwrap().as_mut())
    }

    fn resolve(&self, ticker: &str, venue: Option<&str>) -> Result<(Instrument, String), ApiError> {
        let ticker = mapping::require_ticker(ticker)?;
        let class = mapping::class_for_venue(venue);
        self.call(|transport| {
            let items = match transport.instruments() {
                Ok(items) => items,
                Err(err) if err.code == ErrorCode::AdapterUnavailable => {
                    let class_code = class.clone().unwrap_or_else(|| "TQBR".into());
                    let venue_name = desk_core::venue_from_class_code(&class_code);
                    return Ok((
                        Instrument {
                            ticker: ticker.clone(),
                            venue: venue_name,
                            name: ticker.clone(),
                            isin: None,
                            figi: None,
                            broker_instrument_id: Some(format!("{ticker}@{class_code}")),
                            class_code: Some(class_code.clone()),
                            kind: desk_core::InstrumentKind::Other,
                            currency: "RUB".into(),
                            lot: 1,
                            price_step: None,
                            trading_status: desk_core::TradingStatus::Unknown,
                            api_trade_available: true,
                            for_qual_investor: false,
                            exchange: None,
                            first_candle_at: None,
                        },
                        class_code,
                    ));
                }
                Err(err) => return Err(err),
            };
            let matches: Vec<Instrument> = items
                .into_iter()
                .filter(|item| item.ticker == ticker)
                .filter(|item| match &class {
                    Some(class) => {
                        item.class_code.as_deref() == Some(class.as_str())
                            || item.venue.eq_ignore_ascii_case(venue.unwrap_or(""))
                    }
                    None => true,
                })
                .collect();
            match matches.as_slice() {
                [] => Err(quik_error(
                    ErrorCode::NotFound,
                    "Инструмент QUIK не найден.",
                    "get_instrument",
                )
                .with_detail("ticker", ticker)),
                [one] => Ok((
                    one.clone(),
                    one.class_code.clone().unwrap_or_else(|| "TQBR".into()),
                )),
                many => {
                    if let Some(moex) = many.iter().find(|item| item.venue == "MOEX") {
                        if venue.map(str::trim).unwrap_or("").is_empty() {
                            return Ok((
                                moex.clone(),
                                moex.class_code.clone().unwrap_or_else(|| "TQBR".into()),
                            ));
                        }
                    }
                    Err(quik_error(
                        ErrorCode::InvalidArgument,
                        "Тикер есть на нескольких площадках QUIK. Укажите venue.",
                        "get_instrument",
                    ))
                }
            }
        })
    }

    pub fn resolve_instrument(
        &self,
        ticker: &str,
        venue: Option<&str>,
    ) -> Result<(Instrument, BrokerInstrumentRef), ApiError> {
        let (instrument, class) = self.resolve(ticker, venue)?;
        let reference = BrokerInstrumentRef {
            broker_id: BrokerId::Quik,
            canonical: CanonicalInstrumentKey::from_instrument(&instrument)?,
            ticker: instrument.ticker.clone(),
            venue: instrument.venue.clone(),
            broker_symbol: format!("{}@{}", instrument.ticker, class),
            figi: None,
            instrument_uid: instrument.broker_instrument_id.clone(),
            lot: instrument.lot,
            price_step: instrument.price_step.clone(),
            currency: instrument.currency.clone(),
            trading_status: instrument.trading_status,
            api_trade_available: instrument.api_trade_available,
        };
        Ok((instrument, reference))
    }

    pub async fn accounts(&self) -> Result<Vec<AccountSummary>, ApiError> {
        let mut ids = self.call(|transport| transport.accounts())?;
        if ids.is_empty() {
            if let Some(hint) = self.account_hint.clone().filter(|s| !s.trim().is_empty()) {
                ids.push(hint);
            }
        }
        if ids.is_empty() {
            return Err(quik_error(
                ErrorCode::NotFound,
                "QUIK не вернул торговый счёт. Укажите счёт в clientId.",
                "list_accounts",
            ));
        }
        let mut out = Vec::new();
        for id in ids {
            out.push(AccountSummary {
                account_key: AccountKey::new(self.connection_id.clone(), BrokerId::Quik, &id)?,
                name: format!("QUIK {id}"),
                kind: AccountKind::Brokerage,
                status: AccountStatus::Active,
                mode: self.mode,
            });
        }
        Ok(out)
    }

    pub async fn order_rows(&self, account: &AccountKey) -> Result<Vec<QuikOrderRow>, ApiError> {
        self.check_account(account, "list_orders")?;
        let orders = self.call(|transport| transport.orders(account.account_id()))?;
        Ok(orders
            .into_iter()
            .map(|order| {
                let filled_qty_lots = order.filled_qty_lots();
                QuikOrderRow {
                    order_id: order.order_id,
                    account_id: account.account_id().to_string(),
                    ticker: order.ticker,
                    venue: order.venue,
                    side: match order.side {
                        Side::Buy => "buy".into(),
                        Side::Sell => "sell".into(),
                    },
                    order_type: "limit".into(),
                    qty_lots: order.qty_lots,
                    filled_qty_lots,
                    price: order.price,
                    currency: "RUB".into(),
                    status: status_label(order.status).into(),
                    cancellable: matches!(
                        order.status,
                        OrderStatus::New | OrderStatus::PartiallyFilled
                    ),
                    created_at: None,
                }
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
        if qty_lots == 0 {
            return Err(quik_error(
                ErrorCode::InvalidArgument,
                "Количество лотов должно быть больше нуля.",
                "place_order",
            ));
        }
        DecimalString::parse(price).map_err(|_| {
            quik_error(
                ErrorCode::InvalidArgument,
                "Цена должна быть десятичной строкой.",
                "place_order",
            )
        })?;
        let (instrument, class) = self.resolve(ticker, venue)?;
        let order_id = self.call(|transport| {
            transport.place(
                account.account_id(),
                &class,
                &instrument.ticker,
                side,
                qty_lots,
                price,
            )
        })?;
        Ok(PlacedOrderRef {
            order_id,
            account_key: account.clone(),
            status: OrderStatus::New,
        })
    }

    pub async fn cancel(&self, account: &AccountKey, order_id: &str) -> Result<(), ApiError> {
        self.check_account(account, "cancel_order")?;
        self.require_live("cancel_order")?;
        let account_id = account.account_id().to_string();
        self.call(|transport| {
            let orders = transport.orders(&account_id)?;
            if !orders.iter().any(|order| order.order_id == order_id) {
                return Err(quik_error(
                    ErrorCode::NotFound,
                    "Заявка QUIK не найдена на этом счёте.",
                    "cancel_order",
                ));
            }
            transport.cancel(order_id)
        })
    }

    pub async fn portfolio_json(&self, account_id: &str) -> Result<serde_json::Value, ApiError> {
        let (valuation, positions) = self.call(|transport| transport.portfolio(account_id))?;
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
pub struct QuikOrderRow {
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

impl MarketDataProvider for QuikAdapter {
    fn find_instruments<'a>(
        &'a self,
        query: &'a str,
        limit: Option<usize>,
    ) -> AdapterFuture<'a, Result<Vec<Instrument>, ApiError>> {
        Box::pin(async move {
            let q = query.trim().to_ascii_lowercase();
            let mut items = self.call(|transport| transport.instruments())?;
            items.retain(|item| {
                q.is_empty()
                    || item.ticker.to_ascii_lowercase().contains(&q)
                    || item.name.to_ascii_lowercase().contains(&q)
            });
            items.truncate(limit.unwrap_or(50).max(1));
            Ok(items)
        })
    }

    fn get_instrument<'a>(
        &'a self,
        ticker: &'a str,
        venue: Option<&'a str>,
    ) -> AdapterFuture<'a, Result<Instrument, ApiError>> {
        Box::pin(async move { self.resolve_instrument(ticker, venue).map(|(item, _)| item) })
    }

    fn get_quote<'a>(
        &'a self,
        ticker: &'a str,
        venue: Option<&'a str>,
    ) -> AdapterFuture<'a, Result<Quote, ApiError>> {
        Box::pin(async move {
            let (instrument, class) = self.resolve(ticker, venue)?;
            self.call(|transport| transport.quote(&instrument.ticker, &class))
        })
    }

    fn get_orderbook<'a>(
        &'a self,
        ticker: &'a str,
        venue: Option<&'a str>,
        depth: i32,
    ) -> AdapterFuture<'a, Result<desk_core::OrderBookSnapshot, ApiError>> {
        Box::pin(async move {
            let (instrument, class) = self.resolve(ticker, venue)?;
            self.call(|transport| transport.orderbook(&instrument.ticker, &class, depth))
        })
    }

    fn get_candles<'a>(
        &'a self,
        ticker: &'a str,
        venue: Option<&'a str>,
        interval: CandleInterval,
    ) -> AdapterFuture<'a, Result<Vec<Candle>, ApiError>> {
        Box::pin(async move {
            let (instrument, class) = self.resolve(ticker, venue)?;
            self.call(|transport| transport.candles(&instrument.ticker, &class, interval))
        })
    }
}

impl AccountProvider for QuikAdapter {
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
                self.call(|transport| transport.portfolio(account.account_id()))?;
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

impl TradingProvider for QuikAdapter {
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
            DecimalString::parse(request.price.as_str()).map_err(|_| {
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
                request.price.as_str(),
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
}

impl OperationsProvider for QuikAdapter {
    fn list_operations<'a>(
        &'a self,
        account: &'a AccountKey,
    ) -> AdapterFuture<'a, Result<Vec<BrokerOperation>, ApiError>> {
        Box::pin(async move {
            self.check_account(account, "list_operations")?;
            Err(quik_error(
                ErrorCode::AdapterUnavailable,
                "История операций QUIK не загружается.",
                "list_operations",
            ))
        })
    }
}

impl BrokerAdapter for QuikAdapter {
    fn broker_id(&self) -> BrokerId {
        BrokerId::Quik
    }
    fn connection_id(&self) -> &ConnectionId {
        &self.connection_id
    }
    fn mode(&self) -> AccountMode {
        self.mode
    }
    fn capabilities(&self) -> AdapterCapabilities {
        quik_capabilities()
    }
}
