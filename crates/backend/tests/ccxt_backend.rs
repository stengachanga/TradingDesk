//! Backend routing tests for the P6-1 ccxt read-only market-data adapter.

use desk_backend::DeskBackend;
use desk_core::{AccountKey, ErrorCode};
use desk_engine::NewConnection;
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::oneshot;

async fn start_simple_mock_ccxt() -> (String, oneshot::Sender<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, mut rx) = oneshot::channel::<()>();
    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = &mut rx => break,
                accepted = listener.accept() => {
                    let Ok((mut stream, _)) = accepted else { break; };
                    tokio::spawn(async move {
                        let mut buf = [0u8; 4096];
                        let n = stream.read(&mut buf).await.unwrap_or(0);
                        let req = String::from_utf8_lossy(&buf[..n]);
                        let target = req
                            .lines()
                            .next()
                            .and_then(|l| l.split_whitespace().nth(1))
                            .unwrap_or("/");
                        let (status, body) = if target.contains("/markets") {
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

    // Live toggle must stay blocked in P6-1.
    let live_err = backend
        .manager
        .set_live("ccxt-bin", true, None)
        .unwrap_err();
    assert_eq!(live_err.code, ErrorCode::LiveDisabled);

    // Accounts list includes ccxt-bin:ccxt:BINANCE as readOnly.
    let accounts_resp = backend.accounts().await.unwrap();
    let items = accounts_resp["items"].as_array().unwrap();
    let ccxt_acc = items
        .iter()
        .find(|a| a["accountKey"] == "ccxt-bin:ccxt:BINANCE")
        .expect("ccxt account must be listed");
    assert_eq!(ccxt_acc["brokerId"], "ccxt");
    assert_eq!(ccxt_acc["readOnly"], true);
    assert_eq!(ccxt_acc["liveTrading"], false);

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
    assert!(ok["placementNote"]
        .as_str()
        .unwrap()
        .contains("LiveDisabled"));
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
    let place = backend.place(&body).await.unwrap_err();
    assert_eq!(place.code, ErrorCode::LiveDisabled);
    assert!(place.message.contains("dry-run"), "{}", place.message);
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
