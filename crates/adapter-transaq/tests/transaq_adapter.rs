use desk_adapter_transaq::{ticker_venue, MockConnector, TransaqAdapter};
use desk_core::{
    AccountKey, BrokerAdapter, BrokerId, ConnectionId, ErrorCode, MarketDataProvider, Side,
};

fn adapter() -> TransaqAdapter {
    TransaqAdapter::new(
        ConnectionId::parse("tx-1").unwrap(),
        desk_core::AccountMode::Sandbox,
        "login",
        "secret-password",
        "127.0.0.1",
        3900,
        None,
    )
    .with_transport(Box::new(MockConnector::new()))
}

#[test]
fn maps_board_to_public_venue() {
    assert_eq!(ticker_venue("SBER", "TQBR"), ("SBER".into(), "MOEX".into()));
    assert_eq!(ticker_venue("GAZP", "SMAL"), ("GAZP".into(), "SMAL".into()));
}

#[tokio::test]
async fn mock_session_quotes_candles_and_limit() {
    let adapter = adapter();
    let instrument = adapter.get_instrument("SBER", Some("MOEX")).await.unwrap();
    assert_eq!(instrument.ticker, "SBER");
    assert_eq!(instrument.venue, "MOEX");
    assert_eq!(instrument.class_code.as_deref(), Some("TQBR"));

    let quote = adapter.get_quote("SBER", Some("MOEX")).await.unwrap();
    assert_eq!(quote.bid.as_ref().map(|v| v.as_str()), Some("274.50"));
    assert_eq!(quote.ask.as_ref().map(|v| v.as_str()), Some("274.60"));

    let book = adapter
        .get_orderbook("SBER", Some("MOEX"), 10)
        .await
        .unwrap();
    assert!(!book.bids.is_empty());
    assert!(!book.asks.is_empty());

    let daily = adapter
        .get_candles("SBER", Some("MOEX"), desk_core::CandleInterval::D1)
        .await
        .unwrap();
    assert_eq!(daily[0].close.as_str(), "274.55");
    assert_eq!(daily[0].interval, desk_core::CandleInterval::D1);
    let candles = adapter
        .get_candles("SBER", Some("MOEX"), desk_core::CandleInterval::M1)
        .await
        .unwrap();
    assert_eq!(candles[0].close.as_str(), "270.10");
    assert_eq!(candles[0].interval, desk_core::CandleInterval::M1);
    assert_eq!(candles[0].venue, "MOEX");

    let accounts = adapter.accounts().await.unwrap();
    assert_eq!(accounts[0].account_key.account_id(), "CL01");

    let key = AccountKey::parse("tx-1:transaq:CL01").unwrap();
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
    assert!(!placed.order_id.is_empty());
    let rows = adapter.order_rows(&key).await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].order_id, placed.order_id);
    assert_ne!(rows[0].order_id, "9481001");
    adapter.cancel(&key, &placed.order_id).await.unwrap();
    let rows = adapter.order_rows(&key).await.unwrap();
    assert_eq!(rows[0].status, "cancelled");
}

#[tokio::test]
async fn missing_transport_is_adapter_unavailable_off_windows() {
    if cfg!(windows) {
        return;
    }
    let adapter = TransaqAdapter::new(
        ConnectionId::parse("tx-2").unwrap(),
        desk_core::AccountMode::Sandbox,
        "login",
        "secret",
        "127.0.0.1",
        3900,
        None,
    );
    let err = adapter
        .get_instrument("SBER", Some("MOEX"))
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::AdapterUnavailable);
    assert_eq!(adapter.broker_id(), BrokerId::Transaq);
}

#[test]
fn password_debug_is_masked() {
    let adapter = adapter();
    let rendered = format!("{adapter:?}");
    assert!(!rendered.contains("secret-password"));
    assert!(rendered.contains("***"));
}

#[tokio::test]
async fn universal_conformance_suite() {
    use desk_core::conformance::{
        assert_adapter_conformance, assert_debug_redacts_secret, ConformanceConfig,
    };
    use desk_core::{BrokerInstrumentRef, CanonicalInstrumentKey, DecimalString, TradingStatus};

    let locked = adapter();
    let live = adapter();
    live.set_live_opt_in(true);
    assert_debug_redacts_secret(&locked, "secret-password");

    let inst = locked.get_instrument("SBER", Some("MOEX")).await.unwrap();
    let reference = BrokerInstrumentRef {
        broker_id: BrokerId::Transaq,
        canonical: CanonicalInstrumentKey::from_instrument(&inst).unwrap(),
        ticker: inst.ticker.clone(),
        venue: inst.venue.clone(),
        broker_symbol: "TQBR:SBER".to_string(),
        figi: None,
        instrument_uid: None,
        lot: inst.lot,
        price_step: inst.price_step.clone(),
        currency: inst.currency.clone(),
        trading_status: TradingStatus::Trading,
        api_trade_available: true,
    };
    let cfg = ConformanceConfig {
        expected_broker: BrokerId::Transaq,
        expected_connection: ConnectionId::parse("tx-1").unwrap(),
        expected_mode: desk_core::AccountMode::Sandbox,
        sample_ticker: "SBER".to_string(),
        sample_venue: Some("MOEX".to_string()),
        own_account: AccountKey::parse("tx-1:transaq:CL01").unwrap(),
        instrument_ref: reference,
        valid_price: DecimalString::parse("100.00").unwrap(),
        off_step_price: None,
        check_reads: true,
        check_live_cycle: true,
    };
    assert_adapter_conformance(&locked, Some(&live), &cfg).await;
}
