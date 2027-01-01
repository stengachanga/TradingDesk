//! Universal adapter conformance suite (R-1).
//!
//! Any broker adapter implementing [`BrokerAdapter`] can run against
//! [`assert_adapter_conformance`] using its own mock transport or mock HTTP
//! server. [`MockBrokerAdapter`] is the reference in-memory implementation
//! using fictitious prices (no real market data).

use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;

use crate::{
    broker_catalog, price_matches_step, AccountKey, AccountKind, AccountMode, AccountProvider,
    AccountStatus, AccountSummary, AdapterCapabilities, AdapterFuture, ApiError, BrokerAdapter,
    BrokerId, BrokerInstrumentRef, BrokerOperation, BrokerOrder, BrokerTrade, Candle,
    CandleInterval, CanonicalInstrumentKey, ConnectionId, DecimalString, ErrorCode, Instrument,
    InstrumentKind, MarketDataProvider, ModifiedOrderRef, ModifyOrderRequest, OperationsProvider,
    OrderBookLevel, OrderBookSnapshot, OrderStatus, PlaceOrderRequest, PlacedOrderRef,
    PortfolioPosition, PortfolioView, QtyUnit, Quote, Side, TradingProvider, TradingStatus,
};

/// Expectations for running [`assert_adapter_conformance`] against one adapter.
#[derive(Clone, Debug)]
pub struct ConformanceConfig {
    pub expected_broker: BrokerId,
    pub expected_connection: ConnectionId,
    pub expected_mode: AccountMode,
    pub sample_ticker: String,
    pub sample_venue: Option<String>,
    pub own_account: AccountKey,
    pub instrument_ref: BrokerInstrumentRef,
    pub valid_price: DecimalString,
    pub off_step_price: Option<DecimalString>,
    pub check_reads: bool,
    pub check_live_cycle: bool,
}

/// Assert that `Debug` formatting never leaks a credential or password.
pub fn assert_debug_redacts_secret<T: fmt::Debug>(adapter: &T, secret: &str) {
    assert!(!secret.is_empty(), "test secret must be non-empty");
    let rendered = format!("{adapter:?}");
    assert!(
        !rendered.contains(secret),
        "adapter Debug output leaked secret material"
    );
}

fn foreign_account_key(cfg: &ConformanceConfig) -> AccountKey {
    let other_broker = if cfg.expected_broker == BrokerId::TInvest {
        BrokerId::Finam
    } else {
        BrokerId::TInvest
    };
    AccountKey::new(
        ConnectionId::parse("foreign-conn").expect("valid foreign conn"),
        other_broker,
        "foreign-acc-999",
    )
    .expect("valid foreign key")
}

/// Universal conformance suite for any [`BrokerAdapter`].
///
/// `locked` must have live opt-in disabled (the default for every new connection).
/// When `live` is `Some`, it must be a live-enabled adapter pointing to a mock
/// broker so place/cancel rules can be exercised safely without touching real APIs.
pub async fn assert_adapter_conformance(
    locked: &dyn BrokerAdapter,
    live: Option<&dyn BrokerAdapter>,
    cfg: &ConformanceConfig,
) {
    // 1. Metadata & catalog presence
    assert_eq!(locked.broker_id(), cfg.expected_broker);
    assert_eq!(locked.connection_id(), &cfg.expected_connection);
    assert_eq!(locked.mode(), cfg.expected_mode);

    let catalog = broker_catalog(std::env::consts::OS);
    assert!(
        catalog
            .iter()
            .any(|entry| entry.broker_id == cfg.expected_broker),
        "broker {:?} must be present in broker_catalog()",
        cfg.expected_broker
    );

    let caps = locked.capabilities();

    // 2. Foreign accountKey isolation (before network / before live)
    let foreign = foreign_account_key(cfg);
    for (op, res) in [
        (
            "get_portfolio",
            locked.get_portfolio(&foreign).await.map(|_| ()),
        ),
        (
            "list_orders",
            locked.list_orders(&foreign).await.map(|_| ()),
        ),
        (
            "cancel_order",
            locked.cancel_order(&foreign, "ord-foreign").await,
        ),
        (
            "place_limit_order",
            locked
                .place_limit_order(PlaceOrderRequest {
                    account: foreign.clone(),
                    instrument: cfg.instrument_ref.clone(),
                    side: Side::Buy,
                    qty_lots: 1,
                    price: cfg.valid_price.clone(),
                    client_order_id: None,
                })
                .await
                .map(|_| ()),
        ),
    ] {
        let err = res.expect_err(&format!("{op} must reject foreign accountKey"));
        assert!(
            matches!(err.code, ErrorCode::AccountMismatch | ErrorCode::NotFound),
            "{op} with foreign accountKey returned {:?}, expected AccountMismatch or NotFound",
            err.code
        );
    }

    // 3. Live safety gate: locked adapter must refuse place & cancel on own account
    let place_err = locked
        .place_limit_order(PlaceOrderRequest {
            account: cfg.own_account.clone(),
            instrument: cfg.instrument_ref.clone(),
            side: Side::Buy,
            qty_lots: 1,
            price: cfg.valid_price.clone(),
            client_order_id: None,
        })
        .await
        .expect_err("place_limit_order must be refused when live is off");
    assert_eq!(place_err.code, ErrorCode::LiveDisabled);

    let cancel_err = locked
        .cancel_order(&cfg.own_account, "ord-locked-1")
        .await
        .expect_err("cancel_order must be refused when live is off");
    assert_eq!(cancel_err.code, ErrorCode::LiveDisabled);

    // 4. Read path (accounts, portfolio, instruments, quotes, orderbook, candles, orders, operations)
    if cfg.check_reads {
        if caps.accounts {
            let accounts = locked
                .list_accounts()
                .await
                .expect("list_accounts should succeed on mock");
            assert!(
                !accounts.is_empty(),
                "mock must return at least one account"
            );
            for acc in &accounts {
                assert_eq!(acc.account_key.broker_id(), cfg.expected_broker);
                assert_eq!(acc.account_key.connection_id(), &cfg.expected_connection);
                // Round-trip canonical AccountKey string (including colons inside accountId)
                let reparsed = AccountKey::parse(&acc.account_key.to_canonical_string())
                    .expect("canonical AccountKey must round-trip");
                assert_eq!(reparsed, acc.account_key);
            }
        }

        if caps.portfolio {
            let portfolio = locked
                .get_portfolio(&cfg.own_account)
                .await
                .expect("get_portfolio should succeed on mock");
            assert_eq!(portfolio.account_key, cfg.own_account);
            DecimalString::parse(&portfolio.valuation)
                .expect("portfolio valuation must be a valid decimal string");
        }

        let venue = cfg.sample_venue.as_deref();
        let found = locked
            .find_instruments(&cfg.sample_ticker, Some(10))
            .await
            .expect("find_instruments should succeed on mock");
        assert!(
            !found.is_empty(),
            "find_instruments({}) must find the sample instrument",
            cfg.sample_ticker
        );

        let instrument = locked
            .get_instrument(&cfg.sample_ticker, venue)
            .await
            .expect("get_instrument should succeed on mock");
        assert_eq!(instrument.ticker, cfg.sample_ticker);
        assert!(!instrument.venue.is_empty());
        assert!(instrument.lot > 0);
        CanonicalInstrumentKey::from_instrument(&instrument)
            .expect("instrument must produce a valid CanonicalInstrumentKey");

        if caps.quotes {
            let quote = locked
                .get_quote(&cfg.sample_ticker, venue)
                .await
                .expect("get_quote should succeed on mock");
            assert_eq!(quote.ticker, cfg.sample_ticker);
            assert!(!quote.venue.is_empty());
        }

        if caps.orderbook {
            let book = locked
                .get_orderbook(&cfg.sample_ticker, venue, 10)
                .await
                .expect("get_orderbook should succeed on mock");
            assert_eq!(book.ticker, cfg.sample_ticker);
            assert!(book.depth <= 50);
        }

        if caps.candles {
            let candles = locked
                .get_candles(&cfg.sample_ticker, venue, CandleInterval::D1)
                .await
                .expect("get_candles(D1) should succeed on mock");
            assert!(!candles.is_empty(), "mock must return at least one candle");
            assert_eq!(candles[0].ticker, cfg.sample_ticker);
        }

        if caps.orders {
            let _orders = locked
                .list_orders(&cfg.own_account)
                .await
                .expect("list_orders should succeed on mock");
        }

        // Capabilities honesty: unsupported operations_history must return AdapterUnavailable
        if !caps.operations_history {
            let err = locked
                .list_operations(&cfg.own_account)
                .await
                .expect_err("adapter without operations_history must return AdapterUnavailable");
            assert_eq!(err.code, ErrorCode::AdapterUnavailable);
        }

        // Trade journal fills capability honesty + foreign-account isolation (R-11)
        let foreign_trades_err = locked
            .list_trades(&foreign)
            .await
            .expect_err("list_trades with foreign accountKey must fail");
        assert!(
            matches!(
                foreign_trades_err.code,
                ErrorCode::AccountMismatch | ErrorCode::NotFound | ErrorCode::AdapterUnavailable
            ),
            "list_trades(foreign) returned {:?}",
            foreign_trades_err.code
        );
        if caps.trades_history {
            let _trades = locked
                .list_trades(&cfg.own_account)
                .await
                .expect("adapter with trades_history=true must succeed on list_trades");
        } else {
            let err = locked
                .list_trades(&cfg.own_account)
                .await
                .expect_err("adapter without trades_history must return AdapterUnavailable");
            assert_eq!(err.code, ErrorCode::AdapterUnavailable);
        }
    }

    // 5. Live trading path on mock (price step, foreign instrument ref, place -> cancel)
    if cfg.check_live_cycle {
        let live_adapter = live.expect("live adapter required when check_live_cycle is true");

        if let Some(off_step) = &cfg.off_step_price {
            let err = live_adapter
                .place_limit_order(PlaceOrderRequest {
                    account: cfg.own_account.clone(),
                    instrument: cfg.instrument_ref.clone(),
                    side: Side::Buy,
                    qty_lots: 1,
                    price: off_step.clone(),
                    client_order_id: None,
                })
                .await
                .expect_err("off-step price must be rejected");
            assert!(
                matches!(err.code, ErrorCode::PriceStep | ErrorCode::InvalidArgument),
                "off-step price returned {:?}, expected PriceStep or InvalidArgument",
                err.code
            );
        }

        let placed = live_adapter
            .place_limit_order(PlaceOrderRequest {
                account: cfg.own_account.clone(),
                instrument: cfg.instrument_ref.clone(),
                side: Side::Buy,
                qty_lots: 1,
                price: cfg.valid_price.clone(),
                client_order_id: Some("conformance-cid-1".to_string()),
            })
            .await
            .expect("live place_limit_order should succeed on mock");
        assert!(!placed.order_id.is_empty());
        assert_eq!(placed.account_key, cfg.own_account);

        let active_order_id = if caps.modify_orders {
            if let Some(off_step) = &cfg.off_step_price {
                let err = live_adapter
                    .modify_limit_order(ModifyOrderRequest {
                        account: cfg.own_account.clone(),
                        order_id: placed.order_id.clone(),
                        instrument: cfg.instrument_ref.clone(),
                        side: Side::Buy,
                        qty_lots: 2,
                        filled_qty_lots: 0,
                        price: off_step.clone(),
                        client_order_id: None,
                    })
                    .await
                    .expect_err("off-step modify price must be rejected");
                assert!(
                    matches!(err.code, ErrorCode::PriceStep | ErrorCode::InvalidArgument),
                    "off-step modify price returned {:?}, expected PriceStep or InvalidArgument",
                    err.code
                );
            }

            let modified = live_adapter
                .modify_limit_order(ModifyOrderRequest {
                    account: cfg.own_account.clone(),
                    order_id: placed.order_id.clone(),
                    instrument: cfg.instrument_ref.clone(),
                    side: Side::Buy,
                    qty_lots: 2,
                    filled_qty_lots: 0,
                    price: cfg.valid_price.clone(),
                    client_order_id: Some("conformance-mod-1".to_string()),
                })
                .await
                .expect(
                    "live modify_limit_order should succeed on mock when modify_orders is true",
                );
            assert!(!modified.order_id.is_empty());
            assert_eq!(modified.account_key, cfg.own_account);
            assert_eq!(modified.qty_lots, 2);
            modified.order_id
        } else {
            let err = live_adapter
                .modify_limit_order(ModifyOrderRequest {
                    account: cfg.own_account.clone(),
                    order_id: placed.order_id.clone(),
                    instrument: cfg.instrument_ref.clone(),
                    side: Side::Buy,
                    qty_lots: 2,
                    filled_qty_lots: 0,
                    price: cfg.valid_price.clone(),
                    client_order_id: None,
                })
                .await
                .expect_err("adapter with modify_orders=false must return Unsupported");
            assert_eq!(err.code, ErrorCode::Unsupported);
            placed.order_id.clone()
        };

        live_adapter
            .cancel_order(&cfg.own_account, &active_order_id)
            .await
            .expect("live cancel_order should succeed on mock");
    }
}

/// Reference in-memory mock broker implementing [`BrokerAdapter`].
/// Uses strictly fictitious prices (100.00 / 100.50) — no real market data.
pub struct MockBrokerAdapter {
    connection_id: ConnectionId,
    broker_id: BrokerId,
    mode: AccountMode,
    secret: String,
    live_opt_in: AtomicBool,
    next_id: AtomicU64,
    orders: Mutex<Vec<BrokerOrder>>,
    trades: Mutex<Vec<BrokerTrade>>,
    positions: Mutex<Vec<PortfolioPosition>>,
    idempotency: Mutex<Vec<(String, PlacedOrderRef)>>,
    modify_idempotency: Mutex<Vec<(String, ModifiedOrderRef)>>,
    supports_operations: bool,
    supports_modify: bool,
}

impl fmt::Debug for MockBrokerAdapter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MockBrokerAdapter")
            .field("connection_id", &self.connection_id)
            .field("broker_id", &self.broker_id)
            .field("mode", &self.mode)
            .field("secret", &"***")
            .field("live_opt_in", &self.live_opt_in.load(Ordering::Relaxed))
            .finish()
    }
}

impl MockBrokerAdapter {
    pub fn new(
        connection_id: ConnectionId,
        broker_id: BrokerId,
        secret: impl Into<String>,
    ) -> Self {
        Self {
            connection_id,
            broker_id,
            mode: AccountMode::Sandbox,
            secret: secret.into(),
            live_opt_in: AtomicBool::new(false),
            next_id: AtomicU64::new(1),
            orders: Mutex::new(Vec::new()),
            trades: Mutex::new(Vec::new()),
            positions: Mutex::new(vec![PortfolioPosition {
                ticker: "DEMO".to_string(),
                venue: "MOEX".to_string(),
                qty: "10".to_string(),
                currency: "RUB".to_string(),
            }]),
            idempotency: Mutex::new(Vec::new()),
            modify_idempotency: Mutex::new(Vec::new()),
            supports_operations: true,
            supports_modify: true,
        }
    }

    pub fn with_operations_history(mut self, supported: bool) -> Self {
        self.supports_operations = supported;
        self
    }

    pub fn with_modify_orders(mut self, supported: bool) -> Self {
        self.supports_modify = supported;
        self
    }

    pub fn set_live_opt_in(&self, enabled: bool) {
        self.live_opt_in.store(enabled, Ordering::Relaxed);
    }

    pub fn own_account_key(&self) -> AccountKey {
        AccountKey::new(self.connection_id.clone(), self.broker_id, "MOCK-01")
            .expect("valid mock account key")
    }

    pub fn sample_instrument(&self) -> Instrument {
        Instrument {
            ticker: "DEMO".to_string(),
            venue: "MOEX".to_string(),
            name: "Demo Corp".to_string(),
            kind: InstrumentKind::Share,
            currency: "RUB".to_string(),
            lot: 10,
            for_qual_investor: false,
            exchange: Some("MOEX".to_string()),
            price_step: Some(DecimalString::parse("0.50").unwrap()),
            isin: Some("RU0000000001".to_string()),
            figi: None,
            class_code: Some("TQBR".to_string()),
            broker_instrument_id: Some("mock-demo-1".to_string()),
            trading_status: TradingStatus::Trading,
            api_trade_available: true,
            first_candle_at: None,
        }
    }

    pub fn sample_instrument_ref(&self) -> BrokerInstrumentRef {
        let inst = self.sample_instrument();
        BrokerInstrumentRef {
            broker_id: self.broker_id,
            canonical: CanonicalInstrumentKey::from_instrument(&inst).unwrap(),
            ticker: inst.ticker,
            venue: inst.venue,
            broker_symbol: "DEMO@MOEX".to_string(),
            figi: None,
            instrument_uid: inst.broker_instrument_id,
            lot: inst.lot,
            price_step: inst.price_step,
            currency: inst.currency,
            trading_status: inst.trading_status,
            api_trade_available: true,
        }
    }

    /// Simulate a partial or full fill on an existing mock order and update positions.
    pub fn simulate_fill(&self, order_id: &str, fill_lots: i64) -> Result<OrderStatus, ApiError> {
        let mut orders = self.orders.lock().unwrap();
        let order = orders
            .iter_mut()
            .find(|o| o.order_id == order_id)
            .ok_or_else(|| ApiError::new(ErrorCode::NotFound, "Заявка не найдена."))?;
        if matches!(order.status, OrderStatus::Cancelled | OrderStatus::Filled) {
            return Err(ApiError::new(
                ErrorCode::Rejected,
                "Заявка уже в терминальном статусе.",
            ));
        }
        let next_filled = (order.filled_qty_lots + fill_lots).min(order.qty_lots);
        let delta_lots = next_filled - order.filled_qty_lots;
        order.filled_qty_lots = next_filled;
        order.status = if order.filled_qty_lots >= order.qty_lots {
            OrderStatus::Filled
        } else {
            OrderStatus::PartiallyFilled
        };
        let status = order.status;
        let ticker = order.ticker.clone();
        let venue = order.venue.clone();
        let side = order.side;
        let fill_price = order.price.clone().unwrap_or_else(|| "100.00".to_string());
        let account_key = order.account_key.clone();
        let order_id_owned = order.order_id.clone();
        drop(orders);

        if delta_lots > 0 {
            let trade_seq = self.next_id.fetch_add(1, Ordering::Relaxed);
            let canonical = CanonicalInstrumentKey::ticker_venue(&ticker, &venue)
                .map(|k| k.to_canonical_string())
                .unwrap_or_else(|_| format!("tv:{ticker}@{venue}"));
            self.trades.lock().unwrap().push(BrokerTrade {
                trade_id: format!("MOCK-TRD-{trade_seq}"),
                account_key,
                order_id: Some(order_id_owned),
                canonical_instrument: canonical,
                ticker: ticker.clone(),
                venue: venue.clone(),
                side,
                qty: (delta_lots * 10).to_string(),
                price: fill_price,
                currency: "RUB".to_string(),
                fee: Some("0.50".to_string()),
                executed_at: format!("2027-01-01T10:00:{:02}Z", trade_seq % 60),
                source: "mock:trades".to_string(),
            });
            let signed_units = match side {
                Side::Buy => delta_lots * 10,
                Side::Sell => -(delta_lots * 10),
            };
            let mut positions = self.positions.lock().unwrap();
            if let Some(pos) = positions
                .iter_mut()
                .find(|p| p.ticker == ticker && p.venue == venue)
            {
                let cur: i64 = pos.qty.parse().unwrap_or(0);
                let next = cur + signed_units;
                if next == 0 {
                    positions.retain(|p| !(p.ticker == ticker && p.venue == venue));
                } else {
                    pos.qty = next.to_string();
                }
            } else if signed_units != 0 {
                positions.push(PortfolioPosition {
                    ticker,
                    venue,
                    qty: signed_units.to_string(),
                    currency: "RUB".to_string(),
                });
            }
        }
        Ok(status)
    }

    fn check_account(&self, account: &AccountKey) -> Result<(), ApiError> {
        if account.connection_id() != &self.connection_id || account.broker_id() != self.broker_id {
            return Err(ApiError::new(
                ErrorCode::AccountMismatch,
                "accountKey принадлежит другому подключению.",
            ));
        }
        if account.account_id() != "MOCK-01" {
            return Err(ApiError::new(ErrorCode::NotFound, "Счёт не найден."));
        }
        Ok(())
    }

    fn require_live(&self) -> Result<(), ApiError> {
        if !self.live_opt_in.load(Ordering::Relaxed) {
            return Err(ApiError::new(
                ErrorCode::LiveDisabled,
                "Live-торговля выключена для этого подключения.",
            ));
        }
        Ok(())
    }

    #[allow(dead_code)]
    fn secret_len(&self) -> usize {
        self.secret.len()
    }
}

impl MarketDataProvider for MockBrokerAdapter {
    fn find_instruments<'a>(
        &'a self,
        query: &'a str,
        _limit: Option<usize>,
    ) -> AdapterFuture<'a, Result<Vec<Instrument>, ApiError>> {
        let inst = self.sample_instrument();
        let q = query.trim().to_ascii_uppercase();
        Box::pin(async move {
            if q.is_empty()
                || inst.ticker.contains(&q)
                || inst.name.to_ascii_uppercase().contains(&q)
            {
                Ok(vec![inst])
            } else {
                Ok(Vec::new())
            }
        })
    }

    fn get_instrument<'a>(
        &'a self,
        ticker: &'a str,
        _venue: Option<&'a str>,
    ) -> AdapterFuture<'a, Result<Instrument, ApiError>> {
        let inst = self.sample_instrument();
        let matched = ticker.eq_ignore_ascii_case(&inst.ticker);
        Box::pin(async move {
            if matched {
                Ok(inst)
            } else {
                Err(ApiError::new(ErrorCode::NotFound, "Инструмент не найден."))
            }
        })
    }

    fn get_quote<'a>(
        &'a self,
        ticker: &'a str,
        _venue: Option<&'a str>,
    ) -> AdapterFuture<'a, Result<Quote, ApiError>> {
        let matched = ticker.eq_ignore_ascii_case("DEMO");
        Box::pin(async move {
            if !matched {
                return Err(ApiError::new(ErrorCode::NotFound, "Инструмент не найден."));
            }
            Ok(Quote {
                ticker: "DEMO".to_string(),
                venue: "MOEX".to_string(),
                bid: Some(DecimalString::parse("100.00").unwrap()),
                ask: Some(DecimalString::parse("100.50").unwrap()),
                last: Some(DecimalString::parse("100.00").unwrap()),
                trading_status: TradingStatus::Trading,
                qty_unit: QtyUnit::Lot,
                as_of: "2027-01-01T00:00:00Z".to_string(),
            })
        })
    }

    fn get_orderbook<'a>(
        &'a self,
        ticker: &'a str,
        _venue: Option<&'a str>,
        depth: i32,
    ) -> AdapterFuture<'a, Result<OrderBookSnapshot, ApiError>> {
        let matched = ticker.eq_ignore_ascii_case("DEMO");
        let capped = depth.clamp(1, 50);
        Box::pin(async move {
            if !matched {
                return Err(ApiError::new(ErrorCode::NotFound, "Инструмент не найден."));
            }
            Ok(OrderBookSnapshot {
                ticker: "DEMO".to_string(),
                venue: "MOEX".to_string(),
                depth: capped,
                bids: vec![OrderBookLevel {
                    price: "100.00".to_string(),
                    qty: "5".to_string(),
                }],
                asks: vec![OrderBookLevel {
                    price: "100.50".to_string(),
                    qty: "7".to_string(),
                }],
            })
        })
    }

    fn get_candles<'a>(
        &'a self,
        ticker: &'a str,
        _venue: Option<&'a str>,
        interval: CandleInterval,
    ) -> AdapterFuture<'a, Result<Vec<Candle>, ApiError>> {
        let matched = ticker.eq_ignore_ascii_case("DEMO");
        Box::pin(async move {
            if !matched {
                return Err(ApiError::new(ErrorCode::NotFound, "Инструмент не найден."));
            }
            Ok(vec![Candle {
                ticker: "DEMO".to_string(),
                venue: "MOEX".to_string(),
                interval,
                open: DecimalString::parse("99.50").unwrap(),
                high: DecimalString::parse("101.00").unwrap(),
                low: DecimalString::parse("99.00").unwrap(),
                close: DecimalString::parse("100.50").unwrap(),
                volume: DecimalString::parse("100").unwrap(),
                time: "2027-01-01T00:00:00Z".to_string(),
                is_complete: true,
            }])
        })
    }
}

impl AccountProvider for MockBrokerAdapter {
    fn list_accounts(&self) -> AdapterFuture<'_, Result<Vec<AccountSummary>, ApiError>> {
        let key = self.own_account_key();
        let mode = self.mode;
        Box::pin(async move {
            Ok(vec![AccountSummary {
                account_key: key,
                name: "Mock Sandbox".to_string(),
                kind: AccountKind::Brokerage,
                status: AccountStatus::Active,
                mode,
            }])
        })
    }

    fn get_portfolio<'a>(
        &'a self,
        account: &'a AccountKey,
    ) -> AdapterFuture<'a, Result<PortfolioView, ApiError>> {
        let check = self.check_account(account);
        let positions = self.positions.lock().unwrap().clone();
        let key = account.clone();
        Box::pin(async move {
            check?;
            Ok(PortfolioView {
                account_key: key,
                valuation: "100000.00".to_string(),
                valuation_currency: "RUB".to_string(),
                positions,
            })
        })
    }
}

impl TradingProvider for MockBrokerAdapter {
    fn list_orders<'a>(
        &'a self,
        account: &'a AccountKey,
    ) -> AdapterFuture<'a, Result<Vec<BrokerOrder>, ApiError>> {
        let check = self.check_account(account);
        let rows = self.orders.lock().unwrap().clone();
        Box::pin(async move {
            check?;
            Ok(rows)
        })
    }

    fn place_limit_order(
        &self,
        request: PlaceOrderRequest,
    ) -> AdapterFuture<'_, Result<PlacedOrderRef, ApiError>> {
        let res = (|| {
            self.check_account(&request.account)?;
            self.require_live()?;
            if request.instrument.broker_id != self.broker_id {
                return Err(ApiError::new(
                    ErrorCode::AccountMismatch,
                    "Инструмент принадлежит другому брокеру.",
                ));
            }
            if request.qty_lots == 0 {
                return Err(ApiError::new(
                    ErrorCode::InvalidArgument,
                    "Количество лотов должно быть больше нуля.",
                ));
            }
            if let Some(step) = &request.instrument.price_step {
                if !price_matches_step(&request.price, step).unwrap_or(false) {
                    return Err(ApiError::new(
                        ErrorCode::PriceStep,
                        "Цена не кратна шагу цены.",
                    ));
                }
            }
            if let Some(cid) = &request.client_order_id {
                let idem = self.idempotency.lock().unwrap();
                if let Some((_, existing)) = idem.iter().find(|(k, _)| k == cid) {
                    return Ok(existing.clone());
                }
            }
            let seq = self.next_id.fetch_add(1, Ordering::Relaxed);
            let order_id = format!("MOCK-ORD-{seq}");
            let placed = PlacedOrderRef {
                order_id: order_id.clone(),
                account_key: request.account.clone(),
                status: OrderStatus::New,
            };
            self.orders.lock().unwrap().push(BrokerOrder {
                order_id,
                account_key: request.account,
                ticker: request.instrument.ticker,
                venue: request.instrument.venue,
                side: request.side,
                qty_lots: i64::from(request.qty_lots),
                filled_qty_lots: 0,
                price: Some(request.price.as_str().to_string()),
                status: OrderStatus::New,
                created_at: Some("2027-01-01T00:00:00Z".to_string()),
            });
            if let Some(cid) = request.client_order_id {
                self.idempotency.lock().unwrap().push((cid, placed.clone()));
            }
            Ok(placed)
        })();
        Box::pin(async move { res })
    }

    fn modify_limit_order(
        &self,
        request: ModifyOrderRequest,
    ) -> AdapterFuture<'_, Result<ModifiedOrderRef, ApiError>> {
        let res = (|| {
            self.check_account(&request.account)?;
            if !self.supports_modify {
                return Err(ApiError::new(
                    ErrorCode::Unsupported,
                    "Изменение выставленной заявки не поддерживается этим брокером.",
                )
                .with_detail("brokerId", self.broker_id.as_str())
                .with_detail("operation", "modify_order"));
            }
            self.require_live()?;
            if request.instrument.broker_id != self.broker_id {
                return Err(ApiError::new(
                    ErrorCode::AccountMismatch,
                    "Инструмент принадлежит другому брокеру.",
                ));
            }
            if request.qty_lots == 0 {
                return Err(ApiError::new(
                    ErrorCode::LotSize,
                    "Количество лотов должно быть больше нуля.",
                ));
            }
            if request.qty_lots < request.filled_qty_lots {
                return Err(ApiError::new(
                    ErrorCode::InvalidArgument,
                    "Новое количество лотов меньше уже исполненного объёма.",
                ));
            }
            if let Some(step) = &request.instrument.price_step {
                if !price_matches_step(&request.price, step).unwrap_or(false) {
                    return Err(ApiError::new(
                        ErrorCode::PriceStep,
                        "Цена не кратна шагу цены.",
                    ));
                }
            }
            if let Some(cid) = &request.client_order_id {
                let idem = self.modify_idempotency.lock().unwrap();
                if let Some((_, existing)) = idem.iter().find(|(k, _)| k == cid) {
                    return Ok(existing.clone());
                }
            }
            let mut orders = self.orders.lock().unwrap();
            let Some(order) = orders.iter_mut().find(|o| o.order_id == request.order_id) else {
                return Err(ApiError::new(ErrorCode::NotFound, "Заявка не найдена."));
            };
            match order.status {
                OrderStatus::Filled => {
                    return Err(ApiError::new(
                        ErrorCode::AlreadyFilled,
                        "Заявка уже исполнена и не может быть изменена.",
                    ));
                }
                OrderStatus::Cancelled | OrderStatus::Rejected | OrderStatus::Expired => {
                    return Err(ApiError::new(
                        ErrorCode::Rejected,
                        "Заявка уже закрыта и не может быть изменена.",
                    ));
                }
                _ => {}
            }
            if i64::from(request.qty_lots) < order.filled_qty_lots {
                return Err(ApiError::new(
                    ErrorCode::InvalidArgument,
                    "Новое количество лотов меньше уже исполненного объёма.",
                ));
            }
            let previous_order_id = order.order_id.clone();
            let seq = self.next_id.fetch_add(1, Ordering::Relaxed);
            let new_order_id = format!("MOCK-ORD-{seq}");
            order.order_id = new_order_id.clone();
            order.qty_lots = i64::from(request.qty_lots);
            order.price = Some(request.price.as_str().to_string());
            let new_status = if i64::from(request.qty_lots) == order.filled_qty_lots {
                order.status = OrderStatus::Filled;
                OrderStatus::Filled
            } else {
                order.status
            };
            let modified = ModifiedOrderRef {
                order_id: new_order_id,
                previous_order_id,
                account_key: request.account,
                status: new_status,
                qty_lots: request.qty_lots,
                price: request.price,
            };
            if let Some(cid) = request.client_order_id {
                self.modify_idempotency
                    .lock()
                    .unwrap()
                    .push((cid, modified.clone()));
            }
            Ok(modified)
        })();
        Box::pin(async move { res })
    }

    fn cancel_order<'a>(
        &'a self,
        account: &'a AccountKey,
        order_id: &'a str,
    ) -> AdapterFuture<'a, Result<(), ApiError>> {
        let res = (|| {
            self.check_account(account)?;
            self.require_live()?;
            let mut orders = self.orders.lock().unwrap();
            let order = orders
                .iter_mut()
                .find(|o| o.order_id == order_id)
                .ok_or_else(|| ApiError::new(ErrorCode::NotFound, "Заявка не найдена."))?;
            order.status = OrderStatus::Cancelled;
            Ok(())
        })();
        Box::pin(async move { res })
    }
}

impl OperationsProvider for MockBrokerAdapter {
    fn list_operations<'a>(
        &'a self,
        account: &'a AccountKey,
    ) -> AdapterFuture<'a, Result<Vec<BrokerOperation>, ApiError>> {
        let check = self.check_account(account);
        let supported = self.supports_operations;
        Box::pin(async move {
            check?;
            if !supported {
                return Err(ApiError::new(
                    ErrorCode::AdapterUnavailable,
                    "История операций не поддерживается.",
                ));
            }
            Ok(Vec::new())
        })
    }

    fn list_trades<'a>(
        &'a self,
        account: &'a AccountKey,
    ) -> AdapterFuture<'a, Result<Vec<BrokerTrade>, ApiError>> {
        let check = self.check_account(account);
        let supported = self.supports_operations;
        let rows = self.trades.lock().unwrap().clone();
        Box::pin(async move {
            check?;
            if !supported {
                return Err(ApiError::new(
                    ErrorCode::AdapterUnavailable,
                    "История сделок не поддерживается.",
                ));
            }
            Ok(rows)
        })
    }
}

impl BrokerAdapter for MockBrokerAdapter {
    fn broker_id(&self) -> BrokerId {
        self.broker_id
    }

    fn connection_id(&self) -> &ConnectionId {
        &self.connection_id
    }

    fn mode(&self) -> AccountMode {
        self.mode
    }

    fn capabilities(&self) -> AdapterCapabilities {
        AdapterCapabilities {
            quotes: true,
            orderbook: true,
            candles: true,
            accounts: true,
            portfolio: true,
            orders: true,
            modify_orders: self.supports_modify,
            sandbox: true,
            live_trading: false,
            operations_history: self.supports_operations,
            trades_history: self.supports_operations,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::future::Future;
    use std::task::{Context, Poll, RawWaker, RawWakerVTable, Waker};

    use super::*;

    fn block_on<F: Future>(mut future: F) -> F::Output {
        fn clone(_: *const ()) -> RawWaker {
            RawWaker::new(std::ptr::null(), &VTABLE)
        }
        fn noop(_: *const ()) {}
        static VTABLE: RawWakerVTable = RawWakerVTable::new(clone, noop, noop, noop);
        let waker = unsafe { Waker::from_raw(RawWaker::new(std::ptr::null(), &VTABLE)) };
        let mut cx = Context::from_waker(&waker);
        let mut future = unsafe { std::pin::Pin::new_unchecked(&mut future) };
        loop {
            match future.as_mut().poll(&mut cx) {
                Poll::Ready(out) => return out,
                Poll::Pending => std::thread::yield_now(),
            }
        }
    }

    #[test]
    fn mock_broker_passes_universal_conformance_suite() {
        let secret = "super-secret-mock-token-999";
        let conn = ConnectionId::parse("mock-1").unwrap();
        let locked = MockBrokerAdapter::new(conn.clone(), BrokerId::TInvest, secret);
        let live = MockBrokerAdapter::new(conn.clone(), BrokerId::TInvest, secret);
        live.set_live_opt_in(true);
        assert_debug_redacts_secret(&locked, secret);

        let cfg = ConformanceConfig {
            expected_broker: BrokerId::TInvest,
            expected_connection: conn,
            expected_mode: AccountMode::Sandbox,
            sample_ticker: "DEMO".to_string(),
            sample_venue: Some("MOEX".to_string()),
            own_account: locked.own_account_key(),
            instrument_ref: locked.sample_instrument_ref(),
            valid_price: DecimalString::parse("100.00").unwrap(),
            off_step_price: Some(DecimalString::parse("100.25").unwrap()),
            check_reads: true,
            check_live_cycle: true,
        };
        block_on(assert_adapter_conformance(&locked, Some(&live), &cfg));
    }

    #[test]
    fn mock_broker_reports_unsupported_operations_honestly() {
        let conn = ConnectionId::parse("mock-2").unwrap();
        let locked = MockBrokerAdapter::new(conn.clone(), BrokerId::Alor, "sec")
            .with_operations_history(false);
        let cfg = ConformanceConfig {
            expected_broker: BrokerId::Alor,
            expected_connection: conn,
            expected_mode: AccountMode::Sandbox,
            sample_ticker: "DEMO".to_string(),
            sample_venue: Some("MOEX".to_string()),
            own_account: locked.own_account_key(),
            instrument_ref: locked.sample_instrument_ref(),
            valid_price: DecimalString::parse("100.00").unwrap(),
            off_step_price: None,
            check_reads: true,
            check_live_cycle: false,
        };
        block_on(assert_adapter_conformance(&locked, None, &cfg));
    }

    #[test]
    fn mock_partial_fill_cancel_remainder_and_close_position_lifecycle() {
        let conn = ConnectionId::parse("mock-r8").unwrap();
        let live = MockBrokerAdapter::new(conn, BrokerId::TInvest, "sec");
        live.set_live_opt_in(true);
        let key = live.own_account_key();

        // Start with 10 units (1 lot), buy 3 lots at 100.00
        let placed = block_on(live.place_limit_order(PlaceOrderRequest {
            account: key.clone(),
            instrument: live.sample_instrument_ref(),
            side: Side::Buy,
            qty_lots: 3,
            price: DecimalString::parse("100.00").unwrap(),
            client_order_id: Some("r8-buy".to_string()),
        }))
        .unwrap();
        assert_eq!(placed.status, OrderStatus::New);

        // Partial fill of 1 lot -> PartiallyFilled, position grows to 20 units (2 lots)
        let st = live.simulate_fill(&placed.order_id, 1).unwrap();
        assert_eq!(st, OrderStatus::PartiallyFilled);
        let orders = block_on(live.list_orders(&key)).unwrap();
        assert_eq!(orders[0].filled_qty_lots, 1);
        assert_eq!(orders[0].qty_lots, 3);
        let portfolio = block_on(live.get_portfolio(&key)).unwrap();
        assert_eq!(portfolio.positions[0].qty, "20");

        // Cancel remaining 2 lots -> Cancelled with filled_qty_lots = 1
        block_on(live.cancel_order(&key, &placed.order_id)).unwrap();
        let orders = block_on(live.list_orders(&key)).unwrap();
        assert_eq!(orders[0].status, OrderStatus::Cancelled);
        assert_eq!(orders[0].filled_qty_lots, 1);

        // Close entire 2-lot position with opposite sell limit -> Filled, position gone
        let close = block_on(live.place_limit_order(PlaceOrderRequest {
            account: key.clone(),
            instrument: live.sample_instrument_ref(),
            side: Side::Sell,
            qty_lots: 2,
            price: DecimalString::parse("100.50").unwrap(),
            client_order_id: Some("r8-close".to_string()),
        }))
        .unwrap();
        let st = live.simulate_fill(&close.order_id, 2).unwrap();
        assert_eq!(st, OrderStatus::Filled);
        let portfolio = block_on(live.get_portfolio(&key)).unwrap();
        assert!(portfolio.positions.is_empty(), "position must be closed");
    }

    #[test]
    fn mock_modify_order_scenarios_ok_unsupported_race_and_partial_fill() {
        let conn = ConnectionId::parse("mock-mod").unwrap();
        let live = MockBrokerAdapter::new(conn.clone(), BrokerId::TInvest, "sec");
        live.set_live_opt_in(true);
        let key = live.own_account_key();

        // 1. Place 4 lots at 100.00, partially fill 2 lots
        let placed = block_on(live.place_limit_order(PlaceOrderRequest {
            account: key.clone(),
            instrument: live.sample_instrument_ref(),
            side: Side::Buy,
            qty_lots: 4,
            price: DecimalString::parse("100.00").unwrap(),
            client_order_id: Some("mod-place-1".to_string()),
        }))
        .unwrap();
        assert_eq!(
            live.simulate_fill(&placed.order_id, 2).unwrap(),
            OrderStatus::PartiallyFilled
        );

        // 2. Qty below filled (1 < 2) must be rejected
        let err = block_on(live.modify_limit_order(ModifyOrderRequest {
            account: key.clone(),
            order_id: placed.order_id.clone(),
            instrument: live.sample_instrument_ref(),
            side: Side::Buy,
            qty_lots: 1,
            filled_qty_lots: 2,
            price: DecimalString::parse("100.50").unwrap(),
            client_order_id: None,
        }))
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidArgument);

        // 3. Valid modify (3 lots >= 2 filled, price 100.50) succeeds & is idempotent
        let mod_req = ModifyOrderRequest {
            account: key.clone(),
            order_id: placed.order_id.clone(),
            instrument: live.sample_instrument_ref(),
            side: Side::Buy,
            qty_lots: 3,
            filled_qty_lots: 2,
            price: DecimalString::parse("100.50").unwrap(),
            client_order_id: Some("mod-idem-1".to_string()),
        };
        let modified = block_on(live.modify_limit_order(mod_req.clone())).unwrap();
        assert_eq!(modified.previous_order_id, placed.order_id);
        assert_eq!(modified.qty_lots, 3);
        assert_eq!(modified.price.as_str(), "100.50");
        let replay = block_on(live.modify_limit_order(mod_req)).unwrap();
        assert_eq!(replay, modified);

        // 4. Race: fill remaining lot, then modify must return AlreadyFilled
        assert_eq!(
            live.simulate_fill(&modified.order_id, 1).unwrap(),
            OrderStatus::Filled
        );
        let race_err = block_on(live.modify_limit_order(ModifyOrderRequest {
            account: key.clone(),
            order_id: modified.order_id.clone(),
            instrument: live.sample_instrument_ref(),
            side: Side::Buy,
            qty_lots: 3,
            filled_qty_lots: 2,
            price: DecimalString::parse("101.00").unwrap(),
            client_order_id: None,
        }))
        .unwrap_err();
        assert_eq!(race_err.code, ErrorCode::AlreadyFilled);

        // 5. Unsupported broker returns ErrorCode::Unsupported
        let unsupported =
            MockBrokerAdapter::new(conn, BrokerId::Finam, "sec").with_modify_orders(false);
        unsupported.set_live_opt_in(true);
        let unsup_err = block_on(unsupported.modify_limit_order(ModifyOrderRequest {
            account: unsupported.own_account_key(),
            order_id: "ORD-1".to_string(),
            instrument: unsupported.sample_instrument_ref(),
            side: Side::Buy,
            qty_lots: 2,
            filled_qty_lots: 0,
            price: DecimalString::parse("100.00").unwrap(),
            client_order_id: None,
        }))
        .unwrap_err();
        assert_eq!(unsup_err.code, ErrorCode::Unsupported);
    }
}
