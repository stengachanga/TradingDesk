mod mock_finam {
    include!("common/mock_finam.rs");
}

use desk_adapter_finam::{
    finam_instrument_ref, finam_price_step, finam_symbol, map_finam_asset, map_http_status,
    venue_from_mic, CircuitBreaker, FinamAdapter, FinamSecret,
};
use desk_core::{
    AccountKey, AccountMode, AccountProvider, BrokerId, CandleInterval, ConnectionId,
    DecimalString, ErrorCode, MarketDataProvider, PlaceOrderRequest, Side, TradingProvider,
};
use mock_finam::start_mock;
use serde_json::json;

fn adapter(base: &str, secret: &str) -> FinamAdapter {
    FinamAdapter::new(
        ConnectionId::parse("finam-demo").unwrap(),
        AccountMode::Sandbox,
        secret,
        Some(base),
    )
    .unwrap()
}

fn key(account: &str) -> AccountKey {
    AccountKey::new(
        ConnectionId::parse("finam-demo").unwrap(),
        BrokerId::Finam,
        account,
    )
    .unwrap()
}

#[test]
fn secrets_are_masked_in_debug_and_display() {
    let s = FinamSecret::new("finam-secret-XYZ");
    assert_eq!(format!("{s:?}"), "FinamSecret(***)");
    assert_eq!(format!("{s}"), "***");
}

#[tokio::test]
async fn adapter_debug_never_prints_secret() {
    let mock = start_mock().await;
    let a = adapter(&mock.base_url, "finam-secret-XYZ");
    let text = format!("{a:?}");
    assert!(!text.contains("finam-secret-XYZ"));
}

#[test]
fn symbol_mapping_normalizes_misx_to_moex() {
    assert_eq!(finam_symbol("sber", None), "SBER@MISX");
    assert_eq!(finam_symbol("SBER", Some("MOEX")), "SBER@MISX");
    assert_eq!(finam_symbol("aapl", Some("XNGS")), "AAPL@XNGS");
    assert_eq!(finam_symbol("SBER@MISX", None), "SBER@MISX");
    assert_eq!(venue_from_mic("MISX"), "MOEX");
}

#[test]
fn canonical_key_uses_isin_and_public_venue_and_keeps_finam_rules() {
    let asset = json!({ "board": "TQBR", "id": "3", "ticker": "SBER", "mic": "MISX", "isin": "RU0009029540",
        "type": "EQUITIES", "name": "Сбербанк", "decimals": 2, "min_step": "1", "lot_size": { "value": "10" }, "quote_currency": "rub" });
    let instrument = map_finam_asset(&asset).unwrap();
    assert_eq!(instrument.venue, "MOEX");
    assert_eq!(instrument.lot, 10);
    assert_eq!(
        instrument
            .price_step
            .as_ref()
            .map(|s| s.as_str().to_string()),
        Some("0.01".into())
    );
    assert_eq!(instrument.currency, "RUB");
    let reference = finam_instrument_ref(&instrument, "MISX").unwrap();
    assert_eq!(reference.broker_symbol, "SBER@MISX");
    assert_eq!(reference.broker_id, BrokerId::Finam);
    assert_eq!(
        reference.canonical.to_canonical_string(),
        "isin:RU0009029540@MOEX"
    );
    assert!(reference.figi.is_none());
}

#[test]
fn http_status_mapping_covers_auth_rate_limit_and_unavailable() {
    assert_eq!(
        map_http_status(401, "x", None).code,
        ErrorCode::Unauthenticated
    );
    let limited = map_http_status(429, "x", None);
    assert_eq!(limited.code, ErrorCode::Unavailable);
    assert!(limited.retryable);
    assert_eq!(
        limited.details.unwrap().get("reason").map(String::as_str),
        Some("rateLimited")
    );
    assert_eq!(map_http_status(404, "x", None).code, ErrorCode::NotFound);
    assert_eq!(
        map_http_status(400, "x", None).code,
        ErrorCode::InvalidArgument
    );
    assert_eq!(map_http_status(503, "x", None).code, ErrorCode::Unavailable);
    assert_eq!(map_http_status(504, "x", None).code, ErrorCode::Timeout);
}

#[test]
fn circuit_breaker_opens_after_consecutive_failures() {
    let breaker = CircuitBreaker::default();
    assert!(breaker.check("x").is_ok());
    breaker.on_failure();
    breaker.on_failure();
    assert!(!breaker.is_open());
    breaker.on_failure();
    assert!(breaker.is_open());
    let err = breaker.check("x").unwrap_err();
    assert_eq!(err.code, ErrorCode::Unavailable);
}

#[tokio::test]
async fn auth_exchanges_secret_for_jwt_once_and_lists_accounts() {
    let mock = start_mock().await;
    let a = adapter(&mock.base_url, "finam-secret-XYZ");
    let accounts = a.list_accounts().await.unwrap();
    assert_eq!(accounts.len(), 2);
    assert_eq!(
        accounts[0].account_key.to_canonical_string(),
        "finam-demo:finam:A12345"
    );
    let _ = a.list_accounts().await.unwrap();
    assert_eq!(mock.state().sessions, 1, "JWT is cached");
    let reqs = mock.state().requests.clone();
    let details = reqs.iter().find(|r| r.1 == "/v1/sessions/details").unwrap();
    assert!(details.3.contains("jwt-1"));
    assert!(
        !reqs.iter().any(|r| r.2.contains("finam-secret")),
        "secret only in /v1/sessions body"
    );
}

#[tokio::test]
async fn bad_secret_is_unauthenticated() {
    let mock = start_mock().await;
    let a = adapter(&mock.base_url, "wrong");
    let err = a.list_accounts().await.unwrap_err();
    assert_eq!(err.code, ErrorCode::Unauthenticated);
    assert!(!err.message.contains("wrong"));
}

#[tokio::test]
async fn expired_jwt_is_refreshed_once() {
    let mock = start_mock().await;
    let a = adapter(&mock.base_url, "finam-secret-XYZ");
    mock.state().jwt_expired_once = true;
    let accounts = a.list_accounts().await.unwrap();
    assert_eq!(accounts.len(), 2);
    assert_eq!(mock.state().sessions, 2);
}

#[tokio::test]
async fn portfolio_maps_positions_and_cash() {
    let mock = start_mock().await;
    let a = adapter(&mock.base_url, "finam-secret-XYZ");
    let view = a.get_portfolio(&key("A12345")).await.unwrap();
    assert_eq!(view.valuation, "150000.50");
    assert_eq!(view.positions.len(), 1, "zero positions are dropped");
    assert_eq!(view.positions[0].ticker, "SBER");
    assert_eq!(view.positions[0].venue, "MOEX");
    let json = a.portfolio_json("A12345").await.unwrap();
    assert_eq!(json["balances"][0]["total"], "100000.25");
    let foreign = AccountKey::new(
        ConnectionId::parse("other").unwrap(),
        BrokerId::Finam,
        "A12345",
    )
    .unwrap();
    assert_eq!(
        a.get_portfolio(&foreign).await.unwrap_err().code,
        ErrorCode::AccountMismatch
    );
}

#[tokio::test]
async fn search_and_instrument_resolution() {
    let mock = start_mock().await;
    let a = adapter(&mock.base_url, "finam-secret-XYZ");
    let found = a.find_instruments("sber", Some(10)).await.unwrap();
    assert_eq!(found[0].ticker, "SBER");
    assert_eq!(found[1].ticker, "SBERP");
    let by_isin = a.find_instruments("RU0007661625", None).await.unwrap();
    assert_eq!(by_isin[0].ticker, "GAZP");
    let facts = a
        .resolve_instrument("GAZP", Some("MOEX"), None)
        .await
        .unwrap();
    assert_eq!(facts.instrument.lot, 1);
    assert_eq!(
        facts.instrument.price_step.as_ref().unwrap().as_str(),
        "0.05"
    );
    assert_eq!(facts.reference.broker_symbol, "GAZP@MISX");
    assert!(facts.instrument.api_trade_available);
    let missing = a.get_instrument("NOPE", None).await.unwrap_err();
    assert_eq!(missing.code, ErrorCode::NotFound);
}

#[tokio::test]
async fn quotes_orderbook_and_candles() {
    let mock = start_mock().await;
    let a = adapter(&mock.base_url, "finam-secret-XYZ");
    let q = a.get_quote("SBER", Some("MOEX")).await.unwrap();
    assert_eq!(q.bid.as_ref().unwrap().as_str(), "273.95");
    assert_eq!(q.venue, "MOEX");
    let book = a.get_orderbook("SBER", None, 5).await.unwrap();
    assert_eq!(book.bids.len(), 1);
    assert_eq!(book.asks.len(), 1);
    let bars = a
        .get_candles("SBER", None, CandleInterval::D1)
        .await
        .unwrap();
    assert_eq!(bars.len(), 1);
    assert_eq!(bars[0].close.as_str(), "273.97");
}

#[tokio::test]
async fn place_requires_opt_in_and_checks_finam_price_step_then_cancels() {
    let mock = start_mock().await;
    let a = adapter(&mock.base_url, "finam-secret-XYZ");
    let facts = a
        .resolve_instrument("SBER", Some("MOEX"), None)
        .await
        .unwrap();
    let request = |price: &str, broker_ref: desk_core::BrokerInstrumentRef| PlaceOrderRequest {
        account: key("A12345"),
        instrument: broker_ref,
        side: Side::Buy,
        qty_lots: 2,
        price: DecimalString::parse(price).unwrap(),
        client_order_id: Some("c-1".into()),
    };
    let err = a
        .place_limit_order(request("273.97", facts.reference.clone()))
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::LiveDisabled);
    assert!(mock.state().placed.is_empty());

    a.set_live_opt_in(true);
    let err = a
        .place_limit_order(request("273.975", facts.reference.clone()))
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::PriceStep);

    let mut foreign = facts.reference.clone();
    foreign.broker_id = BrokerId::TInvest;
    let err = a
        .place_limit_order(request("273.97", foreign))
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::AccountMismatch);

    let placed = a
        .place_limit_order(request("273.97", facts.reference.clone()))
        .await
        .unwrap();
    assert_eq!(placed.order_id, "F1");
    {
        let st = mock.state();
        let body = &st.placed[0];
        assert_eq!(body["symbol"], "SBER@MISX");
        assert_eq!(
            body["quantity"]["value"], "20",
            "2 lots * Finam lot 10 = 20 pieces"
        );
        assert_eq!(body["type"], "ORDER_TYPE_LIMIT");
        assert_eq!(body["side"], "SIDE_BUY");
    }
    let rows = a.order_rows(&key("A12345")).await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].qty_lots, 2);
    assert_eq!(rows[0].status, "new");
    assert!(rows[0].cancellable);

    a.cancel_order(&key("A12345"), "F1").await.unwrap();
    let rows = a.order_rows(&key("A12345")).await.unwrap();
    assert_eq!(rows[0].status, "cancelled");
    let err = a.cancel_order(&key("A777"), "missing").await.unwrap_err();
    assert_eq!(err.code, ErrorCode::NotFound);
}

#[tokio::test]
async fn broker_outage_opens_breaker_and_maps_to_unavailable() {
    let mock = start_mock().await;
    let a = adapter(&mock.base_url, "finam-secret-XYZ");
    a.list_accounts().await.unwrap();
    mock.state().fail_status = Some(503);
    for _ in 0..3 {
        let err = a.get_quote("SBER", None).await.unwrap_err();
        assert_eq!(err.code, ErrorCode::Unavailable);
    }
    assert!(a.client().breaker().is_open());
    let before = mock.state().requests.len();
    let err = a.get_quote("SBER", None).await.unwrap_err();
    assert_eq!(
        err.details.unwrap().get("reason").map(String::as_str),
        Some("circuitOpen")
    );
    assert_eq!(
        mock.state().requests.len(),
        before,
        "open circuit fails fast"
    );
}

#[tokio::test]
async fn connection_refused_is_unavailable() {
    let a = adapter("http://127.0.0.1:9", "finam-secret-XYZ");
    let err = a.list_accounts().await.unwrap_err();
    assert!(matches!(
        err.code,
        ErrorCode::Unavailable | ErrorCode::Timeout
    ));
}

#[test]
fn capabilities_are_explicit() {
    let caps = desk_adapter_finam::finam_capabilities();
    assert!(caps.quotes && caps.orders && caps.accounts && caps.portfolio && caps.sandbox);
    assert!(!caps.live_trading);
    assert!(!caps.operations_history);
    let _ = BrokerId::Finam;
}

#[tokio::test]
async fn colon_account_id_works_for_accounts_portfolio_and_orders() {
    // v2.0.1: real Finam account ids look like TRQD05:123456.
    let mock = start_mock().await;
    mock.state().colon_account = true;
    let a = adapter(&mock.base_url, "finam-secret-XYZ");
    let accounts = a.list_accounts().await.unwrap();
    assert_eq!(accounts.len(), 3);
    let colon = accounts
        .iter()
        .find(|x| x.account_key.account_id() == "TRQD05:123456")
        .expect("colon account listed");
    assert_eq!(
        colon.account_key.to_canonical_string(),
        "finam-demo:finam:TRQD05:123456"
    );
    let parsed = AccountKey::parse(&colon.account_key.to_canonical_string()).unwrap();
    assert_eq!(parsed, key("TRQD05:123456"));

    let view = a.get_portfolio(&parsed).await.unwrap();
    assert_eq!(view.valuation, "150000.50");
    let rows = a.order_rows(&parsed).await.unwrap();
    assert!(rows.is_empty());

    let paths: Vec<String> = mock
        .state()
        .requests
        .iter()
        .map(|r| r.1.clone())
        .filter(|p| p.starts_with("/v1/accounts/"))
        .collect();
    assert!(
        paths.iter().any(|p| p == "/v1/accounts/TRQD05%3A123456"),
        "colon must be percent-encoded in the REST path: {paths:?}"
    );
    assert!(!paths.iter().any(|p| p.contains("TRQD05:123456")));
}

#[test]
fn price_step_reads_populated_and_unpopulated_finam_assets() {
    let populated = json!({ "board": "TQBR", "decimals": 2, "min_step": "1" });
    assert_eq!(finam_price_step(&populated).as_deref(), Some("0.01"));
    let half = json!({ "board": "TQBR", "decimals": 1, "min_step": "5" });
    assert_eq!(finam_price_step(&half).as_deref(), Some("0.5"));
    let unpopulated = json!({ "board": "", "decimals": 0, "min_step": "0", "price_cost": 0 });
    assert_eq!(finam_price_step(&unpopulated), None);
    let variable = json!({
        "decimals": 2,
        "min_step": "0",
        "price_step": { "step": { "value": "0.01" }, "threshold_price": { "value": "1" }, "step_from_threshold": { "value": "0.05" } }
    });
    assert_eq!(finam_price_step(&variable).as_deref(), Some("0.01"));
}

#[tokio::test]
async fn missing_price_step_is_retried_once_and_left_unknown() {
    let mock = start_mock().await;
    mock.state().missing_price_step = true;
    let a = adapter(&mock.base_url, "finam-secret-XYZ");
    let facts = a
        .resolve_instrument("SBER", Some("MOEX"), Some("A12345"))
        .await
        .unwrap();
    assert!(facts.instrument.price_step.is_none());
    let asset_calls = mock
        .state()
        .requests
        .iter()
        .filter(|(_, path, _, _)| {
            path.starts_with("/v1/assets/SBER@MISX") && !path.contains("/params")
        })
        .count();
    assert_eq!(asset_calls, 2, "one retry when the step is missing");
}

#[tokio::test]
async fn universal_conformance_suite() {
    use desk_core::conformance::{
        assert_adapter_conformance, assert_debug_redacts_secret, ConformanceConfig,
    };

    let mock = start_mock().await;
    let secret = "finam-secret-XYZ";
    let locked = adapter(&mock.base_url, secret);
    let live = adapter(&mock.base_url, secret);
    live.set_live_opt_in(true);
    assert_debug_redacts_secret(&locked, secret);

    let facts = locked
        .resolve_instrument("SBER", Some("MOEX"), Some("A12345"))
        .await
        .unwrap();
    let cfg = ConformanceConfig {
        expected_broker: BrokerId::Finam,
        expected_connection: ConnectionId::parse("finam-demo").unwrap(),
        expected_mode: desk_core::AccountMode::Sandbox,
        sample_ticker: "SBER".to_string(),
        sample_venue: Some("MOEX".to_string()),
        own_account: key("A12345"),
        instrument_ref: facts.reference,
        valid_price: DecimalString::parse("100.00").unwrap(),
        off_step_price: Some(DecimalString::parse("100.005").unwrap()),
        check_reads: true,
        check_live_cycle: true,
    };
    assert_adapter_conformance(&locked, Some(&live), &cfg).await;
}
