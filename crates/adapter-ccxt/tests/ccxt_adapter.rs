mod common;

use common::mock_ccxt::start_mock_ccxt;
use desk_adapter_ccxt::CcxtAdapter;
use desk_core::conformance::{assert_adapter_conformance, ConformanceConfig};
use desk_core::{
    AccountKey, AccountMode, AccountProvider, BrokerId, BrokerInstrumentRef, CandleInterval,
    CanonicalInstrumentKey, ConnectionId, DecimalString, ErrorCode, InstrumentKind,
    MarketDataProvider, OperationsProvider, PlaceOrderRequest, Side, TradingProvider,
    TradingStatus,
};

#[tokio::test]
async fn conformance_suite_passes_for_ccxt_read_only_adapter() {
    let mock = start_mock_ccxt().await;
    let conn = ConnectionId::parse("ccxt-binance").unwrap();
    let adapter = CcxtAdapter::new(conn.clone(), "binance", Some(&mock.base_url)).unwrap();

    let canonical = CanonicalInstrumentKey::ticker_venue("BTC/USDT", "BINANCE").unwrap();
    let cfg = ConformanceConfig {
        expected_broker: BrokerId::Ccxt,
        expected_connection: conn,
        expected_mode: AccountMode::Sandbox,
        sample_ticker: "BTC/USDT".to_string(),
        sample_venue: Some("BINANCE".to_string()),
        own_account: adapter.account_key(),
        instrument_ref: BrokerInstrumentRef {
            broker_id: BrokerId::Ccxt,
            canonical,
            ticker: "BTC/USDT".to_string(),
            venue: "BINANCE".to_string(),
            broker_symbol: "binance:BTC/USDT".to_string(),
            figi: None,
            instrument_uid: Some("binance:BTC/USDT".to_string()),
            lot: 1,
            price_step: Some(DecimalString::parse("0.01").unwrap()),
            currency: "USDT".to_string(),
            trading_status: TradingStatus::Trading,
            api_trade_available: false,
        },
        valid_price: DecimalString::parse("10000.00").unwrap(),
        off_step_price: None,
        check_reads: true,
        check_live_cycle: false,
    };

    assert_adapter_conformance(&adapter, None, &cfg).await;
}

#[tokio::test]
async fn btc_usdt_key_is_isolated_from_moex_and_other_exchanges() {
    let mock = start_mock_ccxt().await;
    let binance = CcxtAdapter::new(
        ConnectionId::parse("ccxt-binance").unwrap(),
        "binance",
        Some(&mock.base_url),
    )
    .unwrap();
    let bybit = CcxtAdapter::new(
        ConnectionId::parse("ccxt-bybit").unwrap(),
        "bybit",
        Some(&mock.base_url),
    )
    .unwrap();

    let inst_binance = binance
        .get_instrument("BTC/USDT", Some("BINANCE"))
        .await
        .unwrap();
    let inst_bybit = bybit
        .get_instrument("BTC/USDT", Some("BYBIT"))
        .await
        .unwrap();

    let key_binance = CanonicalInstrumentKey::from_instrument(&inst_binance).unwrap();
    let key_bybit = CanonicalInstrumentKey::from_instrument(&inst_bybit).unwrap();
    assert_eq!(inst_binance.ticker, "BTC/USDT");
    assert_eq!(inst_binance.venue, "BINANCE");
    assert_eq!(inst_binance.kind, InstrumentKind::Crypto);
    assert_eq!(key_binance.to_canonical_string(), "tv:BTC/USDT@BINANCE");
    assert_eq!(key_bybit.to_canonical_string(), "tv:BTC/USDT@BYBIT");
    assert_ne!(key_binance, key_bybit);

    let moex_key = CanonicalInstrumentKey::ticker_venue("BTC/USDT", "MOEX").unwrap();
    assert_ne!(key_binance, moex_key);

    // Explicitly passing venue=MOEX to ccxt adapter must return NotFound, never merge.
    let err = binance
        .get_instrument("BTC/USDT", Some("MOEX"))
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::NotFound);

    let quote_err = binance
        .get_quote("BTC/USDT", Some("MOEX"))
        .await
        .unwrap_err();
    assert_eq!(quote_err.code, ErrorCode::NotFound);

    let quote = binance
        .get_quote("BTC/USDT", Some("BINANCE"))
        .await
        .unwrap();
    assert_eq!(quote.bid.as_ref().map(|d| d.as_str()), Some("10000.00"));
    assert_eq!(quote.ask.as_ref().map(|d| d.as_str()), Some("10005.00"));

    let ob = binance
        .get_orderbook("BTC/USDT", Some("BINANCE"), 5)
        .await
        .unwrap();
    assert_eq!(ob.venue, "BINANCE");
    assert_eq!(ob.bids.len(), 2);

    let candles = binance
        .get_candles("BTC/USDT", Some("BINANCE"), CandleInterval::H1)
        .await
        .unwrap();
    assert_eq!(candles.len(), 2);
}

#[tokio::test]
async fn p6_2_trading_and_portfolio_return_adapter_unavailable_and_isolate_accounts() {
    let mock = start_mock_ccxt().await;
    let adapter = CcxtAdapter::new(
        ConnectionId::parse("ccxt-binance").unwrap(),
        "binance",
        Some(&mock.base_url),
    )
    .unwrap();
    let own = adapter.account_key();
    let foreign = AccountKey::parse("other:tinvest:12345").unwrap();

    assert_eq!(
        adapter.get_portfolio(&own).await.unwrap_err().code,
        ErrorCode::AdapterUnavailable
    );
    assert_eq!(
        adapter.get_portfolio(&foreign).await.unwrap_err().code,
        ErrorCode::AccountMismatch
    );
    assert!(adapter.list_orders(&own).await.unwrap().is_empty());
    assert_eq!(
        adapter.list_operations(&own).await.unwrap_err().code,
        ErrorCode::AdapterUnavailable
    );

    let canonical = CanonicalInstrumentKey::ticker_venue("BTC/USDT", "BINANCE").unwrap();
    let req = PlaceOrderRequest {
        account: own.clone(),
        instrument: BrokerInstrumentRef {
            broker_id: BrokerId::Ccxt,
            canonical,
            ticker: "BTC/USDT".to_string(),
            venue: "BINANCE".to_string(),
            broker_symbol: "binance:BTC/USDT".to_string(),
            figi: None,
            instrument_uid: None,
            lot: 1,
            price_step: Some(DecimalString::parse("0.01").unwrap()),
            currency: "USDT".to_string(),
            trading_status: TradingStatus::Trading,
            api_trade_available: false,
        },
        side: Side::Buy,
        qty_lots: 1,
        price: DecimalString::parse("10000.00").unwrap(),
        client_order_id: Some("p6-1-test".to_string()),
    };
    assert_eq!(
        adapter.place_limit_order(req).await.unwrap_err().code,
        ErrorCode::LiveDisabled
    );
    assert_eq!(
        adapter.cancel_order(&own, "ord-1").await.unwrap_err().code,
        ErrorCode::LiveDisabled
    );
    assert_eq!(own.broker_id(), BrokerId::Ccxt);
}

#[tokio::test]
async fn unreachable_bridge_returns_adapter_unavailable() {
    let adapter = CcxtAdapter::new(
        ConnectionId::parse("ccxt-offline").unwrap(),
        "binance",
        Some("http://127.0.0.1:1"),
    )
    .unwrap();
    let err = adapter.find_instruments("BTC", Some(5)).await.unwrap_err();
    assert_eq!(err.code, ErrorCode::AdapterUnavailable);
}

#[tokio::test]
async fn search_rows_with_foreign_bridge_venue_are_dropped() {
    let mock = start_mock_ccxt().await;
    let adapter = CcxtAdapter::new(
        ConnectionId::parse("ccxt-binance").unwrap(),
        "binance",
        Some(&mock.base_url),
    )
    .unwrap();
    let all = adapter.find_instruments("", Some(50)).await.unwrap();
    assert!(all.iter().all(|i| i.venue == "BINANCE"), "{all:?}");
    assert!(all.iter().all(|i| i.exchange.as_deref() == Some("BINANCE")));
    // SOL/USDT is reported by the mock with venue MOEX -> dropped.
    let sol = adapter.find_instruments("SOL", Some(20)).await.unwrap();
    assert!(sol.is_empty(), "{sol:?}");
    let err = adapter
        .get_instrument("SOL/USDT", Some("BINANCE"))
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::NotFound);
}

#[tokio::test]
async fn get_instrument_uses_exact_market_lookup() {
    let mock = start_mock_ccxt().await;
    let adapter = CcxtAdapter::new(
        ConnectionId::parse("ccxt-kraken").unwrap(),
        "kraken",
        Some(&mock.base_url),
    )
    .unwrap();
    // The mock lists AAVE/BTC and ADA/BTC before BTC/USDT; exact lookup still finds BTC/USDT.
    let inst = adapter.get_instrument("btc/usdt", None).await.unwrap();
    assert_eq!(inst.ticker, "BTC/USDT");
    assert_eq!(inst.venue, "KRAKEN");
    let err = adapter.get_instrument("DOGE/USDT", None).await.unwrap_err();
    assert_eq!(err.code, ErrorCode::NotFound);
}

#[tokio::test]
async fn p6_2_market_rules_come_from_bridge_market_endpoint() {
    let mock = start_mock_ccxt().await;
    let adapter = CcxtAdapter::new(
        ConnectionId::parse("ccxt-binance").unwrap(),
        "binance",
        Some(&mock.base_url),
    )
    .unwrap();
    let rules = adapter
        .market_rules("BTC/USDT", Some("BINANCE"))
        .await
        .unwrap();
    assert_eq!(rules.symbol, "BTC/USDT");
    assert_eq!(
        rules
            .amount_step
            .map(|d| d.normalize().to_string())
            .as_deref(),
        Some("0.0001")
    );
    assert_eq!(
        rules
            .price_step
            .map(|d| d.normalize().to_string())
            .as_deref(),
        Some("0.01")
    );
    assert_eq!(
        rules.min_cost.map(|d| d.normalize().to_string()).as_deref(),
        Some("5")
    );
    assert_eq!(
        rules.maker.map(|d| d.normalize().to_string()).as_deref(),
        Some("0.0008")
    );
    assert!(rules.active);

    let missing = adapter
        .market_rules("DOGE/USDT", Some("BINANCE"))
        .await
        .unwrap_err();
    assert_eq!(missing.code, ErrorCode::NotFound);
    assert!(
        missing.message.contains("не найдена"),
        "{}",
        missing.message
    );

    let foreign = adapter
        .market_rules("BTC/USDT", Some("KRAKEN"))
        .await
        .unwrap_err();
    assert_eq!(foreign.code, ErrorCode::NotFound);
    assert!(
        foreign.message.contains("не относится"),
        "{}",
        foreign.message
    );
}

#[tokio::test]
async fn p6_2b_testnet_place_list_status_cancel_and_error_modes() {
    let mock = start_mock_ccxt().await;
    let adapter = CcxtAdapter::new(
        ConnectionId::parse("ccxt-bin").unwrap(),
        "binance",
        Some(&mock.base_url),
    )
    .unwrap();
    let own = adapter.account_key();

    // Gate OFF -> LiveDisabled
    let err = adapter
        .place_testnet_limit(
            &own,
            "BTC/USDT",
            Some("BINANCE"),
            Side::Buy,
            "0.00155",
            "10000.005",
            None,
        )
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::LiveDisabled);

    // Gate ON -> rounds qty/price via P6-2 dry-run and places on mock testnet
    adapter.set_live_opt_in(true);
    let placed = adapter
        .place_testnet_limit(
            &own,
            "BTC/USDT",
            Some("BINANCE"),
            Side::Buy,
            "0.00155",
            "10000.005",
            Some("cid-1"),
        )
        .await
        .unwrap();
    assert_eq!(placed.amount, "0.0015");
    assert_eq!(placed.price, "10000");
    assert_eq!(placed.symbol, "BTC/USDT");

    let open = adapter.list_testnet_orders(&own, None).await.unwrap();
    assert_eq!(open.len(), 1);
    assert_eq!(open[0].order_id, placed.order_id);

    let status = adapter
        .get_testnet_order(&own, &placed.order_id, Some("BTC/USDT"))
        .await
        .unwrap();
    assert_eq!(status.order_id, placed.order_id);

    adapter
        .cancel_testnet_order(&own, &placed.order_id, Some("BTC/USDT"))
        .await
        .unwrap();
    assert!(adapter
        .list_testnet_orders(&own, None)
        .await
        .unwrap()
        .is_empty());

    // Exchange without sandbox -> Unsupported (501)
    let no_sb = CcxtAdapter::new(
        ConnectionId::parse("ccxt-nosb").unwrap(),
        "nosandbox",
        Some(&mock.base_url),
    )
    .unwrap();
    no_sb.set_live_opt_in(true);
    let nosb_err = no_sb
        .place_testnet_limit(
            &no_sb.account_key(),
            "BTC/USDT",
            Some("NOSANDBOX"),
            Side::Buy,
            "0.0015",
            "10000",
            None,
        )
        .await
        .unwrap_err();
    assert_eq!(nosb_err.code, ErrorCode::Unsupported);

    // Missing testnet keys -> Unauthenticated (401)
    let no_keys = CcxtAdapter::new(
        ConnectionId::parse("ccxt-nokeys").unwrap(),
        "nokeys",
        Some(&mock.base_url),
    )
    .unwrap();
    no_keys.set_live_opt_in(true);
    let nokeys_err = no_keys
        .place_testnet_limit(
            &no_keys.account_key(),
            "BTC/USDT",
            Some("NOKEYS"),
            Side::Buy,
            "0.0015",
            "10000",
            None,
        )
        .await
        .unwrap_err();
    assert_eq!(nokeys_err.code, ErrorCode::Unauthenticated);
}
