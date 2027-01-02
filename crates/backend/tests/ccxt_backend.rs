//! Backend routing tests for the P6-1 ccxt read-only market-data adapter.

use desk_backend::DeskBackend;
use desk_core::{AccountKey, ErrorCode};
use desk_engine::NewConnection;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::oneshot;

async fn start_simple_mock_ccxt() -> (String, oneshot::Sender<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, mut rx) = oneshot::channel::<()>();
    let orders: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));
    let next_id: Arc<Mutex<u64>> = Arc::new(Mutex::new(0));
    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = &mut rx => break,
                accepted = listener.accept() => {
                    let Ok((mut stream, _)) = accepted else { break; };
                    let orders = orders.clone();
                    let next_id = next_id.clone();
                    tokio::spawn(async move {
                        let mut buf = [0u8; 8192];
                        let n = stream.read(&mut buf).await.unwrap_or(0);
                        let req = String::from_utf8_lossy(&buf[..n]);
                        let first_line = req.lines().next().unwrap_or("");
                        let method = first_line.split_whitespace().next().unwrap_or("GET");
                        let target = first_line.split_whitespace().nth(1).unwrap_or("/");
                        let has_bridge_hdr = req
                            .lines()
                            .any(|l| l.to_ascii_lowercase().starts_with("x-tradingdesk-bridge: 1"));
                        let body_json: Value = req
                            .split_once("\r\n\r\n")
                            .and_then(|(_, b)| serde_json::from_str(b.trim()).ok())
                            .unwrap_or_else(|| json!({}));
                        let (status, body) = if target.ends_with("/capabilities") {
                            ("200 OK", json!({ "sandboxTrading": !target.contains("/kraken/") }))
                        } else if target.contains("/kraken/market?") {
                            ("200 OK", json!({
                                "market": {
                                    "symbol": "BTC/USDT",
                                    "venue": "KRAKEN",
                                    "name": "Bitcoin / Tether (KRAKEN)",
                                    "quote": "USDT",
                                    "active": true,
                                    "sandboxTrading": false,
                                    "rules": {
                                        "symbol": "BTC/USDT",
                                        "venue": "KRAKEN",
                                        "base": "BTC",
                                        "quote": "USDT",
                                        "active": true,
                                        "amountStep": "0.0001",
                                        "priceStep": "0.01",
                                        "minAmount": "0.0001",
                                        "minCost": "5",
                                        "maker": "0.0008"
                                    }
                                },
                                "sandboxTrading": false
                            }))
                        } else if target.contains("/kraken/testnet/orders") {
                            ("500 Internal Server Error", json!({ "error": "Kraken order endpoint must not be called" }))
                        } else if target.contains("/markets") {
                            ("200 OK", json!({
                                "markets": [{
                                    "symbol": "BTC/USDT",
                                    "venue": "BINANCE",
                                    "name": "Bitcoin / Tether (BINANCE)",
                                    "quote": "USDT",
                                    "priceStep": "0.01",
                                    "active": true
                                }]
                            }))
                        } else if target.contains("/market?") {
                            ("200 OK", json!({
                                "market": {
                                    "symbol": "BTC/USDT",
                                    "venue": "BINANCE",
                                    "name": "Bitcoin / Tether (BINANCE)",
                                    "quote": "USDT",
                                    "priceStep": "0.01",
                                    "active": true,
                                    "rules": {
                                        "symbol": "BTC/USDT",
                                        "venue": "BINANCE",
                                        "base": "BTC",
                                        "quote": "USDT",
                                        "active": true,
                                        "amountStep": "0.0001",
                                        "priceStep": "0.01",
                                        "minAmount": "0.0001",
                                        "maxAmount": "9000",
                                        "minPrice": "0.01",
                                        "maxPrice": null,
                                        "minCost": "5",
                                        "maxCost": null,
                                        "taker": "0.001",
                                        "maker": "0.0008"
                                    }
                                }
                            }))
                        } else if target.contains("/ticker") {
                            ("200 OK", json!({
                                "symbol": "BTC/USDT",
                                "venue": "BINANCE",
                                "bid": "10000.00",
                                "ask": "10005.00",
                                "last": "10002.50",
                                "asOf": "2027-01-02T00:00:00Z"
                            }))
                        } else if target.contains("/orderbook") {
                            ("200 OK", json!({
                                "symbol": "BTC/USDT",
                                "venue": "BINANCE",
                                "bids": [["10000.00", "1.50"]],
                                "asks": [["10005.00", "1.25"]],
                                "asOf": "2027-01-02T00:00:00Z"
                            }))
                        } else if target.contains("/ohlcv") {
                            ("200 OK", json!({
                                "candles": [{
                                    "time": "2027-01-02T00:00:00Z",
                                    "open": "9990.00",
                                    "high": "10020.00",
                                    "low": "9980.00",
                                    "close": "10002.50",
                                    "volume": "12.5"
                                }]
                            }))
                        } else if method == "POST" && target.ends_with("/testnet/orders") {
                            if !has_bridge_hdr {
                                ("403 Forbidden", json!({ "error": "Missing X-TradingDesk-Bridge: 1" }))
                            } else {
                                let mut idg = next_id.lock().unwrap();
                                *idg += 1;
                                let oid = format!("tn-be-{}", *idg);
                                let row = json!({
                                    "orderId": oid,
                                    "clientOrderId": body_json.get("clientOrderId").cloned().unwrap_or(Value::Null),
                                    "symbol": body_json["symbol"].as_str().unwrap_or("BTC/USDT"),
                                    "venue": "BINANCE",
                                    "side": body_json["side"].as_str().unwrap_or("buy"),
                                    "orderType": "limit",
                                    "amount": body_json["amount"],
                                    "filled": "0",
                                    "price": body_json["price"],
                                    "status": "new",
                                    "cancellable": true,
                                    "createdAt": "2027-01-02T00:00:00Z",
                                    "testnet": true
                                });
                                orders.lock().unwrap().push(row.clone());
                                ("200 OK", json!({ "order": row, "testnet": true }))
                            }
                        } else if method == "POST" && target.ends_with("/testnet/orders/list") {
                            if !has_bridge_hdr {
                                ("403 Forbidden", json!({ "error": "Missing X-TradingDesk-Bridge: 1" }))
                            } else {
                                let rows = orders.lock().unwrap().clone();
                                ("200 OK", json!({ "orders": rows, "testnet": true }))
                            }
                        } else if method == "POST" && target.ends_with("/testnet/orders/cancel") {
                            if !has_bridge_hdr {
                                ("403 Forbidden", json!({ "error": "Missing X-TradingDesk-Bridge: 1" }))
                            } else {
                                let oid = body_json["orderId"].as_str().unwrap_or("");
                                let mut g = orders.lock().unwrap();
                                g.retain(|o| o["orderId"].as_str() != Some(oid));
                                ("200 OK", json!({ "ok": true, "orderId": oid, "status": "cancelled", "testnet": true }))
                            }
                        } else {
                            ("404 Not Found", json!({ "error": "not found" }))
                        };
                        let payload = body.to_string();
                        let resp = format!(
                            "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{payload}",
                            payload.len()
                        );
                        let _ = stream.write_all(resp.as_bytes()).await;
                    });
                }
            }
        }
    });
    (format!("http://127.0.0.1:{port}"), tx)
}

#[tokio::test]
async fn ccxt_connection_serves_read_only_market_data_and_blocks_live_and_moex_merge() {
    let (mock_url, _shutdown) = start_simple_mock_ccxt().await;
    let backend = DeskBackend::in_memory(false);

    // MOEX as ccxt exchange id is rejected.
    let bad = backend.manager.add(NewConnection {
        connection_id: "ccxt-bad".into(),
        broker_id: Some("ccxt".into()),
        mode: Some("sandbox".into()),
        label: Some("Bad".into()),
        token: None,
        client_id: Some("MOEX".into()),
        endpoint: Some(mock_url.clone()),
        auth_endpoint: None,
        dll_path: None,
    });
    assert_eq!(bad.unwrap_err().code, ErrorCode::InvalidArgument);

    // Add valid ccxt Binance connection without token.
    let added = backend
        .manager
        .add(NewConnection {
            connection_id: "ccxt-bin".into(),
            broker_id: Some("ccxt".into()),
            mode: Some("sandbox".into()),
            label: Some("Binance".into()),
            token: None,
            client_id: Some("binance".into()),
            endpoint: Some(mock_url),
            auth_endpoint: None,
            dll_path: None,
        })
        .unwrap();
    assert_eq!(added.broker_id.as_str(), "ccxt");

    // Accounts list includes ccxt-bin:ccxt:BINANCE as testnet with live OFF by default.
    let accounts_resp = backend.accounts().await.unwrap();
    let items = accounts_resp["items"].as_array().unwrap();
    let ccxt_acc = items
        .iter()
        .find(|a| a["accountKey"] == "ccxt-bin:ccxt:BINANCE")
        .expect("ccxt account must be listed");
    assert_eq!(ccxt_acc["brokerId"], "ccxt");
    assert_eq!(ccxt_acc["testnet"], true);
    assert_eq!(ccxt_acc["liveTrading"], false);

    // Mainnet (mode=live) connection is refused for ccxt.
    let mainnet_err = backend
        .manager
        .add(NewConnection {
            connection_id: "ccxt-mainnet".into(),
            broker_id: Some("ccxt".into()),
            mode: Some("live".into()),
            label: Some("Mainnet".into()),
            token: None,
            client_id: Some("binance".into()),
            endpoint: None,
            auth_endpoint: None,
            dll_path: None,
        })
        .unwrap_err();
    assert_eq!(mainnet_err.code, ErrorCode::PermissionDenied);

    // Market-data routing through backend.
    let adapter = backend
        .ccxt_market_route(Some("ccxt-bin:ccxt:BINANCE"))
        .await
        .unwrap()
        .expect("ccxt_market_route must resolve ccxt accountKey");

    let search = backend
        .ccxt_search(&adapter, "BTC", Some(10))
        .await
        .unwrap();
    assert_eq!(search["items"][0]["ticker"], "BTC/USDT");
    assert_eq!(search["items"][0]["venue"], "BINANCE");
    assert_eq!(search["items"][0]["canonicalKey"], "tv:BTC/USDT@BINANCE");

    let inst = backend
        .ccxt_instrument(&adapter, "BTC/USDT", Some("BINANCE"))
        .await
        .unwrap();
    assert_eq!(inst["canonicalKey"], "tv:BTC/USDT@BINANCE");

    // MOEX venue must never merge with ccxt.
    let moex_err = backend
        .ccxt_instrument(&adapter, "BTC/USDT", Some("MOEX"))
        .await
        .unwrap_err();
    assert_eq!(moex_err.code, ErrorCode::NotFound);

    let quote = backend
        .ccxt_quote(&adapter, "BTC/USDT", Some("BINANCE"))
        .await
        .unwrap();
    assert_eq!(quote["bid"], "10000.00");
    assert_eq!(quote["ask"], "10005.00");

    let ob = backend
        .ccxt_orderbook(&adapter, "BTC/USDT", Some("BINANCE"), 5)
        .await
        .unwrap();
    assert_eq!(ob["venue"], "BINANCE");
    assert_eq!(ob["bids"].as_array().unwrap().len(), 1);

    let candles = backend
        .ccxt_candles(&adapter, "BTC/USDT", Some("BINANCE"), "1h")
        .await
        .unwrap();
    assert_eq!(candles["items"].as_array().unwrap().len(), 1);

    // Portfolio and orders are P6-2 -> AdapterUnavailable.
    let key = AccountKey::parse("ccxt-bin:ccxt:BINANCE").unwrap();
    assert_eq!(
        backend.portfolio(Some(&key), None).await.unwrap_err().code,
        ErrorCode::AdapterUnavailable
    );
}

#[tokio::test]
async fn ccxt_preview_modify_and_modify_are_refused_without_reaching_tinvest() {
    let (mock_url, _shutdown) = start_simple_mock_ccxt().await;
    let backend = DeskBackend::in_memory(false);
    backend
        .manager
        .add(NewConnection {
            connection_id: "ccxt-bin".into(),
            broker_id: Some("ccxt".into()),
            mode: Some("sandbox".into()),
            label: Some("Binance".into()),
            token: None,
            client_id: Some("binance".into()),
            endpoint: Some(mock_url),
            auth_endpoint: None,
            dll_path: None,
        })
        .unwrap();
    let body = json!({
        "accountKey": "ccxt-bin:ccxt:BINANCE",
        "orderId": "ord-1",
        "ticker": "BTC/USDT",
        "venue": "BINANCE",
        "side": "buy",
        "qtyLots": 1,
        "price": "10000.00"
    });

    // P6-2: preview is a crypto dry-run and no longer refused.
    let preview = backend.preview(&body).await.unwrap();
    assert_eq!(preview["dryRun"], true);
    assert_eq!(preview["brokerId"], "ccxt");

    // Same honest read-only refusal as preview_order (previously fell through to T-Invest).
    let preview_modify = backend.preview_modify(&body).await.unwrap_err();
    assert_eq!(preview_modify.code, ErrorCode::AdapterUnavailable);
    assert_eq!(
        preview_modify
            .details
            .as_ref()
            .unwrap()
            .get("brokerId")
            .map(String::as_str),
        Some("ccxt")
    );
    assert_eq!(
        preview_modify
            .details
            .as_ref()
            .unwrap()
            .get("operation")
            .map(String::as_str),
        Some("preview_modify")
    );

    // modify refuses with the read-only live gate error and never routes to T-Invest.
    let modify = backend.modify(&body).await.unwrap_err();
    assert_eq!(modify.code, ErrorCode::LiveDisabled);
    assert_eq!(
        modify
            .details
            .as_ref()
            .unwrap()
            .get("brokerId")
            .map(String::as_str),
        Some("ccxt")
    );
    assert_eq!(
        modify
            .details
            .as_ref()
            .unwrap()
            .get("operation")
            .map(String::as_str),
        Some("modify_order")
    );
}

async fn ccxt_backend_with_mock() -> (DeskBackend, oneshot::Sender<()>) {
    let (mock_url, shutdown) = start_simple_mock_ccxt().await;
    let backend = DeskBackend::in_memory(false);
    backend
        .manager
        .add(NewConnection {
            connection_id: "ccxt-bin".into(),
            broker_id: Some("ccxt".into()),
            mode: Some("sandbox".into()),
            label: Some("Binance".into()),
            token: None,
            client_id: Some("binance".into()),
            endpoint: Some(mock_url),
            auth_endpoint: None,
            dll_path: None,
        })
        .unwrap();
    (backend, shutdown)
}

#[tokio::test]
async fn ccxt_limit_dry_run_validates_rounds_and_estimates_fee() {
    let (backend, _shutdown) = ccxt_backend_with_mock().await;
    // Fictional prices only.
    let ok = backend
        .preview(&json!({
            "accountKey": "ccxt-bin:ccxt:BINANCE",
            "ticker": "BTC/USDT",
            "venue": "BINANCE",
            "side": "buy",
            "qty": "0.00155",
            "price": "10000.005"
        }))
        .await
        .unwrap();
    assert_eq!(ok["ok"], true, "{ok}");
    assert_eq!(ok["dryRun"], true);
    assert_eq!(ok["orderType"], "limit");
    assert_eq!(ok["qtyRounded"], "0.0015");
    assert_eq!(ok["priceRounded"], "10000");
    assert_eq!(ok["notional"], "15");
    assert_eq!(ok["estimatedFee"], "0.012");
    assert_eq!(ok["feeRole"], "maker");
    assert_eq!(ok["liveTrading"], false);
    assert_eq!(ok["testnet"], true);
    assert!(ok["placementNote"]
        .as_str()
        .unwrap()
        .contains("ccxt sandbox"));
    assert!(ok["checks"]
        .as_array()
        .unwrap()
        .iter()
        .all(|c| c["ok"] == true));

    let small = backend
        .preview(&json!({
            "accountKey": "ccxt-bin:ccxt:BINANCE",
            "ticker": "BTC/USDT",
            "side": "buy",
            "qtyLots": "0.0002",
            "price": "10000"
        }))
        .await
        .unwrap();
    assert_eq!(small["ok"], false, "{small}");
    let issues = small["issues"].as_array().unwrap();
    assert!(issues.iter().any(|c| c["code"] == "MinCost"), "{small}");
    assert!(issues
        .iter()
        .any(|c| c["message"].as_str().unwrap().contains("минимальной")));

    let market = backend
        .preview(&json!({
            "accountKey": "ccxt-bin:ccxt:BINANCE",
            "ticker": "BTC/USDT",
            "side": "buy",
            "qty": "0.0015",
            "price": "10000",
            "orderType": "market"
        }))
        .await
        .unwrap_err();
    assert_eq!(market.code, ErrorCode::Unsupported);
    assert!(market.message.contains("лимит"), "{}", market.message);
}

#[tokio::test]
async fn ccxt_place_and_cancel_stay_live_disabled() {
    let (backend, _shutdown) = ccxt_backend_with_mock().await;
    let body = json!({
        "accountKey": "ccxt-bin:ccxt:BINANCE",
        "ticker": "BTC/USDT",
        "venue": "BINANCE",
        "side": "buy",
        "qtyLots": 1,
        "price": "10000.00",
        "orderId": "ord-1",
        "dryRun": false
    });
    // With live gate OFF, place and cancel return LiveDisabled.
    let place = backend.place(&body).await.unwrap_err();
    assert_eq!(place.code, ErrorCode::LiveDisabled);
    let cancel = backend.cancel(&body, &|_| {}, &|_| None).await.unwrap_err();
    assert_eq!(cancel.code, ErrorCode::LiveDisabled);
    let market = backend
        .place(&json!({
            "accountKey": "ccxt-bin:ccxt:BINANCE",
            "ticker": "BTC/USDT",
            "side": "buy",
            "qtyLots": 1,
            "price": "10000.00",
            "orderType": "market"
        }))
        .await
        .unwrap_err();
    assert_eq!(market.code, ErrorCode::Unsupported);
}

#[tokio::test]
async fn ccxt_testnet_place_list_cancel_with_live_opt_in() {
    let (backend, _shutdown) = ccxt_backend_with_mock().await;
    let key = AccountKey::parse("ccxt-bin:ccxt:BINANCE").unwrap();

    // Enable per-connection live opt-in for sandbox ccxt connection.
    backend.manager.set_live("ccxt-bin", true, None).unwrap();

    // Dry-run validation runs before placing: below minCost returns ok=false without placing.
    let too_small = backend
        .place(&json!({
            "accountKey": "ccxt-bin:ccxt:BINANCE",
            "ticker": "BTC/USDT",
            "venue": "BINANCE",
            "side": "buy",
            "qty": "0.0002",
            "price": "10000"
        }))
        .await
        .unwrap();
    assert_eq!(too_small["ok"], false);
    assert_eq!(too_small["dryRun"], true);

    // Valid fractional limit order: rounded to amountStep=0.0001 and priceStep=0.01.
    let placed = backend
        .place(&json!({
            "accountKey": "ccxt-bin:ccxt:BINANCE",
            "ticker": "BTC/USDT",
            "venue": "BINANCE",
            "side": "buy",
            "qty": "0.00155",
            "price": "10000.005"
        }))
        .await
        .unwrap();
    assert_eq!(placed["dryRun"], false);
    assert_eq!(placed["testnet"], true);
    assert_eq!(placed["qty"], "0.0015");
    assert_eq!(placed["price"], "10000");
    let order_id = placed["orderId"].as_str().unwrap().to_string();

    // Order appears in backend.orders() for that account.
    let listed = backend
        .orders(Some(&key), None, &|rows, _| rows)
        .await
        .unwrap();
    assert_eq!(listed["testnet"], true);
    let items = listed["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["orderId"], order_id);
    assert_eq!(items[0]["qty"], "0.0015");

    // Market order stays Unsupported even with live gate ON.
    let market_err = backend
        .place(&json!({
            "accountKey": "ccxt-bin:ccxt:BINANCE",
            "ticker": "BTC/USDT",
            "side": "buy",
            "qty": "0.0015",
            "price": "10000",
            "orderType": "market"
        }))
        .await
        .unwrap_err();
    assert_eq!(market_err.code, ErrorCode::Unsupported);

    // Cancel removes it from open orders.
    let cancelled = backend
        .cancel(
            &json!({
                "accountKey": "ccxt-bin:ccxt:BINANCE",
                "orderId": order_id,
                "ticker": "BTC/USDT"
            }),
            &|_| {},
            &|_| None,
        )
        .await
        .unwrap();
    assert_eq!(cancelled["ok"], true);
    assert_eq!(cancelled["testnet"], true);

    let after = backend
        .orders(Some(&key), None, &|rows, _| rows)
        .await
        .unwrap();
    assert!(after["items"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn ccxt_accounts_report_sandbox_capability_and_kraken_keeps_dry_run() {
    let (mock_url, _shutdown) = start_simple_mock_ccxt().await;
    let backend = DeskBackend::in_memory(false);
    for exchange in ["binance", "bybit", "okx", "kraken"] {
        backend
            .manager
            .add(NewConnection {
                connection_id: format!("ccxt-{exchange}"),
                broker_id: Some("ccxt".into()),
                mode: Some("sandbox".into()),
                label: Some(exchange.into()),
                token: None,
                client_id: Some(exchange.into()),
                endpoint: Some(mock_url.clone()),
                auth_endpoint: None,
                dll_path: None,
            })
            .unwrap();
    }
    let accounts = backend.accounts().await.unwrap();
    let rows = accounts["items"].as_array().unwrap();
    for (exchange, expected) in [
        ("binance", true),
        ("bybit", true),
        ("okx", true),
        ("kraken", false),
    ] {
        let row = rows
            .iter()
            .find(|a| a["connectionId"] == format!("ccxt-{exchange}"))
            .unwrap_or_else(|| panic!("missing {exchange}: {accounts}"));
        assert_eq!(row["sandboxTrading"], expected, "{row}");
    }

    // Fictional prices only.
    let order = json!({
        "accountKey": "ccxt-kraken:ccxt:KRAKEN",
        "ticker": "BTC/USDT",
        "venue": "KRAKEN",
        "side": "buy",
        "qty": "0.00155",
        "price": "10000.005"
    });
    let preview = backend.preview(&order).await.unwrap();
    assert_eq!(preview["ok"], true, "{preview}");
    assert_eq!(preview["dryRun"], true);
    assert_eq!(preview["sandboxTrading"], false);
    assert_eq!(preview["qtyRounded"], "0.0015");
    assert_eq!(
        preview["placementNote"],
        "Тестовая сеть у этой биржи недоступна — только рыночные данные и dry-run"
    );

    let disabled = backend.place(&order).await.unwrap_err();
    assert_eq!(disabled.code, ErrorCode::LiveDisabled);
    backend.manager.set_live("ccxt-kraken", true, None).unwrap();
    let refused = backend.place(&order).await.unwrap_err();
    assert_eq!(refused.code, ErrorCode::Unsupported);
    assert!(refused
        .message
        .contains("Тестовая сеть у этой биржи недоступна"));

    let unsupported = desk_adapter_ccxt::CcxtAdapter::new(
        desk_core::ConnectionId::parse("ccxt-kraken").unwrap(),
        "kraken",
        Some(&mock_url),
    )
    .unwrap();
    unsupported.set_live_opt_in(true);
    let key = AccountKey::parse("ccxt-kraken:ccxt:KRAKEN").unwrap();
    let err = unsupported
        .place_testnet_limit(
            &key,
            "BTC/USDT",
            Some("KRAKEN"),
            desk_core::Side::Buy,
            "0.0015",
            "10000",
            None,
        )
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::Unsupported);

    let unreachable = desk_adapter_ccxt::CcxtAdapter::new(
        desk_core::ConnectionId::parse("ccxt-down").unwrap(),
        "binance",
        Some("http://127.0.0.1:1"),
    )
    .unwrap();
    assert_eq!(unreachable.sandbox_trading().await, None);
}
