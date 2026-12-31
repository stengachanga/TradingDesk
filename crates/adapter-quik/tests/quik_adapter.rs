use desk_adapter_quik::{
    map_order_status, ticker_venue, MockQuik, QuikAdapter, QuikOrder, QuikPortfolio, QuikTransport,
};
use desk_core::{
    AccountKey, ApiError, BrokerAdapter, BrokerId, Candle, CandleInterval, ConnectionId, ErrorCode,
    Instrument, MarketDataProvider, OrderBookSnapshot, OrderStatus, Quote, Side,
};

struct OrdersOnly(MockQuik);

impl QuikTransport for OrdersOnly {
    fn instruments(&mut self) -> Result<Vec<Instrument>, ApiError> {
        Err(ApiError::new(
            ErrorCode::AdapterUnavailable,
            "Trans2QUIK передаёт заявки.",
        ))
    }
    fn quote(&mut self, _ticker: &str, _class_code: &str) -> Result<Quote, ApiError> {
        self.instruments().map(|_| unreachable!())
    }
    fn orderbook(
        &mut self,
        _ticker: &str,
        _class_code: &str,
        _depth: i32,
    ) -> Result<OrderBookSnapshot, ApiError> {
        Err(ApiError::new(ErrorCode::AdapterUnavailable, "нет стакана"))
    }
    fn candles(
        &mut self,
        _ticker: &str,
        _class_code: &str,
        _interval: CandleInterval,
    ) -> Result<Vec<Candle>, ApiError> {
        Err(ApiError::new(ErrorCode::AdapterUnavailable, "нет свечей"))
    }
    fn accounts(&mut self) -> Result<Vec<String>, ApiError> {
        self.0.accounts()
    }
    fn portfolio(&mut self, account: &str) -> Result<QuikPortfolio, ApiError> {
        self.0.portfolio(account)
    }
    fn orders(&mut self, account: &str) -> Result<Vec<QuikOrder>, ApiError> {
        self.0.orders(account)
    }
    fn place(
        &mut self,
        account: &str,
        class_code: &str,
        ticker: &str,
        side: Side,
        qty_lots: u32,
        price: &str,
    ) -> Result<String, ApiError> {
        self.0
            .place(account, class_code, ticker, side, qty_lots, price)
    }
    fn cancel(&mut self, order_id: &str) -> Result<(), ApiError> {
        self.0.cancel(order_id)
    }
}

fn adapter() -> QuikAdapter {
    QuikAdapter::new(
        ConnectionId::parse("qk-1").unwrap(),
        desk_core::AccountMode::Live,
        "C:\\QUIK",
        None,
        Some("L01-00000F00".into()),
    )
    .with_transport(Box::new(MockQuik::new()))
}

#[test]
fn maps_class_code_and_order_status() {
    assert_eq!(ticker_venue("SBER", "TQBR"), ("SBER".into(), "MOEX".into()));
    assert_eq!(map_order_status(1, 2, 1), OrderStatus::PartiallyFilled);
    assert_eq!(map_order_status(2, 2, 2), OrderStatus::Cancelled);
    assert_eq!(map_order_status(3, 2, 0), OrderStatus::Filled);
}

#[tokio::test]
async fn orders_use_quik_number_and_oms_status() {
    let adapter = adapter();
    let instrument = adapter.get_instrument("SBER", Some("MOEX")).await.unwrap();
    assert_eq!(instrument.venue, "MOEX");
    let daily = adapter
        .get_candles("SBER", Some("MOEX"), desk_core::CandleInterval::D1)
        .await
        .unwrap();
    let minute = adapter
        .get_candles("SBER", Some("MOEX"), desk_core::CandleInterval::M1)
        .await
        .unwrap();
    assert_ne!(daily[0].close.as_str(), minute[0].close.as_str());

    let key = AccountKey::parse("qk-1:quik:L01-00000F00").unwrap();
    let err = adapter
        .place_limit(&key, "SBER", Some("MOEX"), Side::Buy, 1, "270.00")
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::LiveDisabled);

    adapter.set_live_opt_in(true);
    let placed = adapter
        .place_limit(&key, "SBER", Some("MOEX"), Side::Buy, 1, "270.00")
        .await
        .unwrap();
    let rows = adapter.order_rows(&key).await.unwrap();
    assert_eq!(rows[0].order_id, placed.order_id);
    assert_eq!(rows[0].status, "new");
    adapter.cancel(&key, &placed.order_id).await.unwrap();
    let rows = adapter.order_rows(&key).await.unwrap();
    assert_eq!(rows[0].status, "cancelled");
    assert_eq!(adapter.broker_id(), BrokerId::Quik);
}

#[tokio::test]
async fn place_works_when_catalog_is_unavailable() {
    let adapter = QuikAdapter::new(
        ConnectionId::parse("qk-3").unwrap(),
        desk_core::AccountMode::Live,
        "C:\\QUIK",
        None,
        Some("L01-00000F00".into()),
    )
    .with_transport(Box::new(OrdersOnly(MockQuik::new())));
    adapter.set_live_opt_in(true);
    let key = AccountKey::parse("qk-3:quik:L01-00000F00").unwrap();
    let placed = adapter
        .place_limit(&key, "SBER", Some("MOEX"), Side::Buy, 1, "270.00")
        .await
        .unwrap();
    assert!(!placed.order_id.is_empty());
    let err = adapter
        .place_limit(&key, "SBER", Some("MOEX"), Side::Buy, 1, "not-a-price")
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument);
}

#[tokio::test]
async fn missing_dll_is_adapter_unavailable_off_windows() {
    if cfg!(windows) {
        return;
    }
    let adapter = QuikAdapter::new(
        ConnectionId::parse("qk-2").unwrap(),
        desk_core::AccountMode::Live,
        "C:\\QUIK",
        None,
        None,
    );
    let err = adapter
        .get_instrument("SBER", Some("MOEX"))
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::AdapterUnavailable);
}
