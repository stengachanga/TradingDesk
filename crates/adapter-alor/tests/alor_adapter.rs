mod mock_alor {
    include!("common/mock_alor.rs");
}

use desk_adapter_alor::{
    alor_account_id, default_urls, map_alor_security, map_http_status, portfolios_from_jwt,
    split_account_id, split_symbol, AlorAdapter, AlorSecret, ALOR_BASE_URL, ALOR_DEV_BASE_URL,
};
use desk_core::{
    AccountKey, AccountMode, AccountProvider, BrokerId, CandleInterval, ConnectionId,
    DecimalString, ErrorCode, MarketDataProvider, OperationsProvider, PlaceOrderRequest, Side,
    TradingProvider,
};
use mock_alor::start_mock;

fn adapter(base: &str, secret: &str) -> AlorAdapter {
    AlorAdapter::new(
        ConnectionId::parse("alor-dev").unwrap(),
        AccountMode::Sandbox,
        secret,
        Some(base),
        Some(base),
    )
    .unwrap()
}

fn key(account: &str) -> AccountKey {
    AccountKey::new(
        ConnectionId::parse("alor-dev").unwrap(),
        BrokerId::Alor,
        account,
    )
    .unwrap()
}

#[test]
fn secrets_are_masked_in_debug_and_display() {
    let s = AlorSecret::new("alor-refresh-XYZ");
    assert_eq!(format!("{s:?}"), "AlorSecret(***)");
    assert_eq!(format!("{s}"), "***");
}

#[test]
fn contours_follow_connection_mode() {
    assert_eq!(default_urls(AccountMode::Sandbox).0, ALOR_DEV_BASE_URL);
    assert_eq!(default_urls(AccountMode::Live).0, ALOR_BASE_URL);
    let live = AlorAdapter::new(
        ConnectionId::parse("alor-live").unwrap(),
        AccountMode::Live,
        "alor-refresh-XYZ",
        None,
        None,
    )
    .unwrap();
    assert_eq!(live.client().base_url(), ALOR_BASE_URL);
    assert_eq!(live.client().auth_url(), "https://oauth.alor.ru");
    let bad = AlorAdapter::new(
        ConnectionId::parse("alor-bad").unwrap(),
        AccountMode::Sandbox,
        "x",
        Some("http://evil.example"),
        None,
    );
    assert_eq!(bad.unwrap_err().code, ErrorCode::InvalidArgument);
}

#[tokio::test]
async fn adapter_debug_never_prints_secret() {
    let mock = start_mock().await;
    let a = adapter(&mock.base_url, "alor-refresh-XYZ");
    let text = format!("{a:?} {:?}", a.client());
    assert!(!text.contains("alor-refresh-XYZ"));
}

#[test]
fn account_and_symbol_mapping() {
    assert_eq!(
        split_account_id("MOEX.D12345"),
        ("MOEX".into(), "D12345".into())
    );
    assert_eq!(split_account_id("spbx:D1"), ("SPBX".into(), "D1".into()));
    assert_eq!(split_account_id("D12345"), ("MOEX".into(), "D12345".into()));
    assert_eq!(alor_account_id("moex", "D12345"), "MOEX.D12345");
    assert!(key("MOEX.D12345").to_canonical_string() == "alor-dev:alor:MOEX.D12345");
    assert_eq!(split_symbol("sber", None), ("SBER".into(), "MOEX".into()));
    assert_eq!(
        split_symbol("SBER", Some("MISX")),
        ("SBER".into(), "MOEX".into())
    );
    assert_eq!(
        split_symbol("AAPL", Some("SPBX")),
        ("AAPL".into(), "SPBX".into())
    );
    assert_eq!(
        split_symbol("SPBX:AAPL", None),
        ("AAPL".into(), "SPBX".into())
    );
}

#[test]
fn canonical_key_uses_isin_and_exchange() {
    let sec = serde_json::json!({ "symbol": "SBER", "exchange": "MOEX", "ISIN": "RU0009029540",
        "lotsize": 10, "minstep": 0.01, "currency": "rub", "shortname": "Сбербанк" });
    let instrument = map_alor_security(&sec, "MOEX").unwrap();
    assert_eq!(instrument.lot, 10);
    assert_eq!(instrument.currency, "RUB");
    let reference = desk_adapter_alor::alor_instrument_ref(&instrument, "MOEX").unwrap();
    assert_eq!(
        reference.canonical.to_canonical_string(),
        "isin:RU0009029540@MOEX"
    );
    assert_eq!(reference.broker_symbol, "MOEX:SBER");
    assert_eq!(reference.broker_id, BrokerId::Alor);
}

#[test]
fn http_errors_are_normalized() {
    assert_eq!(
        map_http_status(401, "x", None).code,
        ErrorCode::Unauthenticated
    );
    assert_eq!(
        map_http_status(400, "x", None).code,
        ErrorCode::InvalidArgument
    );
    assert_eq!(map_http_status(404, "x", None).code, ErrorCode::NotFound);
    let limited = map_http_status(429, "x", None);
    assert_eq!(limited.code, ErrorCode::Unavailable);
    assert_eq!(map_http_status(503, "x", None).code, ErrorCode::Unavailable);
}

#[tokio::test]
async fn refresh_token_is_exchanged_once_and_portfolios_become_accounts() {
    let mock = start_mock().await;
    let a = adapter(&mock.base_url, "alor-refresh-XYZ");
    let accounts = a.accounts().await.unwrap();
    let ids: Vec<String> = accounts.iter().map(|x| x.account_id.clone()).collect();
    assert_eq!(ids, vec!["MOEX.D12345", "SPBX.D12345", "MOEX.7500ABC"]);
    let _ = a.accounts().await.unwrap();
    assert_eq!(mock.state().refreshes, 1, "JWT is cached");
    let refresh_path = mock.state().requests[0].1.clone();
    assert!(refresh_path.starts_with("/refresh?token="));
    let summaries = a.list_accounts().await.unwrap();
    assert_eq!(summaries.len(), 3);
    assert!(summaries
        .iter()
        .all(|s| s.account_key.broker_id() == BrokerId::Alor));
}

#[tokio::test]
async fn jwt_portfolios_claim_is_read() {
    let jwt = mock_alor::fake_jwt("D1 D2");
    assert_eq!(portfolios_from_jwt(&jwt), vec!["D1", "D2"]);
}

#[tokio::test]
async fn bad_refresh_token_is_unauthenticated() {
    let mock = start_mock().await;
    let a = adapter(&mock.base_url, "wrong");
    let err = a.accounts().await.unwrap_err();
    assert_eq!(err.code, ErrorCode::Unauthenticated);
    assert!(!err.message.contains("wrong"));
}

#[tokio::test]
async fn expired_jwt_is_refreshed_once() {
    let mock = start_mock().await;
    let a = adapter(&mock.base_url, "alor-refresh-XYZ");
    a.accounts().await.unwrap();
    mock.state().jwt_expired_once = true;
    let p = a.portfolio_json("MOEX.D12345").await.unwrap();
    assert_eq!(p["valuation"], "149000.25");
    assert_eq!(mock.state().refreshes, 2);
}

#[tokio::test]
async fn portfolio_maps_positions_and_cash() {
    let mock = start_mock().await;
    let a = adapter(&mock.base_url, "alor-refresh-XYZ");
    let p = a.portfolio_json("MOEX.D12345").await.unwrap();
    assert_eq!(p["accountId"], "MOEX.D12345");
    let positions = p["positions"].as_array().unwrap();
    assert_eq!(positions.len(), 1, "zero position skipped, cash separated");
    assert_eq!(positions[0]["ticker"], "SBER");
    assert_eq!(positions[0]["venue"], "MOEX");
    assert_eq!(positions[0]["qty"], "20");
    assert_eq!(p["balances"][0]["currency"], "RUB");
    let view = a.get_portfolio(&key("SPBX.D12345")).await.unwrap();
    assert_eq!(view.positions[0].ticker, "AAPL");
    assert_eq!(view.positions[0].venue, "SPBX");
    let err = a
        .get_portfolio(&AccountKey::parse("alor-dev:finam:MOEX.D12345").unwrap())
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::AccountMismatch);
}

#[tokio::test]
async fn search_and_instrument_resolution() {
    let mock = start_mock().await;
    let a = adapter(&mock.base_url, "alor-refresh-XYZ");
    let found = a.search("sber", Some(10)).await.unwrap();
    assert_eq!(found[0].ticker, "SBER");
    let facts = a.resolve_instrument("GAZP", Some("MOEX")).await.unwrap();
    assert_eq!(facts.instrument.price_step.unwrap().as_str(), "0.05");
    assert_eq!(
        facts.reference.canonical.to_canonical_string(),
        "isin:RU0007661625@MOEX"
    );
    let missing = a.resolve_instrument("NOPE", None).await.unwrap_err();
    assert_eq!(missing.code, ErrorCode::NotFound);
}

#[tokio::test]
async fn quotes_orderbook_and_candles() {
    let mock = start_mock().await;
    let a = adapter(&mock.base_url, "alor-refresh-XYZ");
    let q = a.get_quote("SBER", None).await.unwrap();
    assert_eq!(q.last.unwrap().as_str(), "273.97");
    assert_eq!(q.bid.unwrap().as_str(), "273.95");
    assert_eq!(q.venue, "MOEX");
    let book = a.get_orderbook("SBER", None, 5).await.unwrap();
    assert_eq!(book.bids.len(), 1);
    assert_eq!(book.asks[0].price, "274.0");
    let candles = a
        .get_candles("SBER", None, CandleInterval::D1)
        .await
        .unwrap();
    assert_eq!(candles.len(), 1);
    assert_eq!(candles[0].close.as_str(), "273.97");
}

#[tokio::test]
async fn place_requires_opt_in_checks_step_sends_idempotency_then_cancels() {
    let mock = start_mock().await;
    let a = adapter(&mock.base_url, "alor-refresh-XYZ");
    let account = key("MOEX.D12345");
    let facts = a.resolve_instrument("SBER", None).await.unwrap();
    let err = a
        .place_limit(&account, &facts, Side::Buy, 2, "273.97", Some("cid-1"))
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::LiveDisabled);
    assert!(mock.state().placed.is_empty());

    a.set_live_opt_in(true);
    let err = a
        .place_limit(&account, &facts, Side::Buy, 2, "273.975", None)
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::PriceStep);

    let placed = a
        .place_limit(&account, &facts, Side::Buy, 2, "273.97", Some("cid-1"))
        .await
        .unwrap();
    assert_eq!(placed.order_id, "1001");
    {
        let st = mock.state();
        assert_eq!(st.placed[0]["quantity"], 2, "Alor quantity is in lots");
        assert_eq!(st.placed[0]["user"]["portfolio"], "D12345");
        assert_eq!(st.placed[0]["instrument"]["exchange"], "MOEX");
        let place_req = st
            .requests
            .iter()
            .find(|r| r.1.ends_with("/orders/actions/limit"))
            .unwrap();
        let headers = place_req.4.to_ascii_lowercase();
        assert!(headers.contains("x-reqid: d12345;cid-1"), "{headers}");
        assert!(
            headers.contains("x-alor-reqheader: d12345;cid-1"),
            "{headers}"
        );
    }

    let rows = a.order_rows(&account).await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].status, "new");
    assert_eq!(rows[0].qty_lots, 2);
    assert_eq!(rows[0].qty_units, "20");
    assert!(rows[0].cancellable);
    let listed = a.list_orders(&account).await.unwrap();
    assert_eq!(listed[0].order_id, "1001");

    a.cancel(&account, "1001").await.unwrap();
    let rows = a.order_rows(&account).await.unwrap();
    assert_eq!(rows[0].status, "cancelled");

    let market = a
        .place_market(&account, &facts, Side::Sell, 1, None)
        .await
        .unwrap();
    assert_eq!(market.order_id, "1002");

    let request = PlaceOrderRequest {
        account: account.clone(),
        instrument: facts.reference.clone(),
        side: Side::Buy,
        qty_lots: 1,
        price: DecimalString::parse("273.97").unwrap(),
        client_order_id: None,
    };
    let placed = a.place_limit_order(request).await.unwrap();
    assert_eq!(placed.order_id, "1003");
    a.cancel_order(&account, "1003").await.unwrap();
}

#[tokio::test]
async fn operations_history_is_unsupported() {
    let mock = start_mock().await;
    let a = adapter(&mock.base_url, "alor-refresh-XYZ");
    let err = a.list_operations(&key("MOEX.D12345")).await.unwrap_err();
    assert_eq!(err.code, ErrorCode::AdapterUnavailable);
}

#[tokio::test]
async fn broker_errors_map_to_unavailable() {
    let mock = start_mock().await;
    let a = adapter(&mock.base_url, "alor-refresh-XYZ");
    mock.state().fail_status = Some(429);
    let err = a.portfolio_json("MOEX.D12345").await.unwrap_err();
    assert_eq!(err.code, ErrorCode::Unavailable);
    mock.state().fail_status = Some(503);
    for _ in 0..3 {
        let _ = a.portfolio_json("MOEX.D12345").await;
    }
    assert!(a.client().breaker().is_open());
}

#[tokio::test]
async fn connection_refused_is_unavailable() {
    let a = adapter("http://127.0.0.1:9", "alor-refresh-XYZ");
    let err = a.accounts().await.unwrap_err();
    assert!(matches!(
        err.code,
        ErrorCode::Unavailable | ErrorCode::Timeout
    ));
}

#[tokio::test]
async fn universal_conformance_suite() {
    use desk_core::conformance::{
        assert_adapter_conformance, assert_debug_redacts_secret, ConformanceConfig,
    };

    let mock = start_mock().await;
    let secret = "alor-refresh-XYZ";
    let locked = adapter(&mock.base_url, secret);
    let live = adapter(&mock.base_url, secret);
    live.set_live_opt_in(true);
    assert_debug_redacts_secret(&locked, secret);

    let facts = locked
        .resolve_instrument("SBER", Some("MOEX"))
        .await
        .unwrap();
    let cfg = ConformanceConfig {
        expected_broker: BrokerId::Alor,
        expected_connection: ConnectionId::parse("alor-dev").unwrap(),
        expected_mode: desk_core::AccountMode::Sandbox,
        sample_ticker: "SBER".to_string(),
        sample_venue: Some("MOEX".to_string()),
        own_account: key("MOEX.D12345"),
        instrument_ref: facts.reference,
        valid_price: DecimalString::parse("100.00").unwrap(),
        off_step_price: Some(DecimalString::parse("100.005").unwrap()),
        check_reads: true,
        check_live_cycle: true,
    };
    assert_adapter_conformance(&locked, Some(&live), &cfg).await;
}
