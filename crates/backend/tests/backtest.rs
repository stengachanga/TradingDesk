//! Integration tests for P6-3 backtest backend (CSV, adapter candles, async job + cancel).
//! All prices are strictly fictional.

use desk_backend::DeskBackend;
use desk_engine::NewConnection;
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::oneshot;

async fn start_mock_ccxt_candles() -> (String, oneshot::Sender<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, mut rx) = oneshot::channel::<()>();

    // 40 fictional candles with a clear up/down wave so SMA cross triggers trades.
    let mut candles = Vec::new();
    let mut price = 100.0_f64;
    for i in 0..40 {
        let open = price;
        let close = (open + (i as f64 * 0.35).sin() * 2.5).max(10.0);
        let high = open.max(close) + 0.5;
        let low = (open.min(close) - 0.5).max(1.0);
        candles.push(json!({
            "time": format!("2026-01-{:02}T00:00:00Z", (i % 28) + 1),
            "open": format!("{open:.2}"),
            "high": format!("{high:.2}"),
            "low": format!("{low:.2}"),
            "close": format!("{close:.2}"),
            "volume": "100"
        }));
        price = close;
    }
    // Use monotonically increasing timestamps via unix-like ISO dates across Jan/Feb 2026.
    for (i, c) in candles.iter_mut().enumerate() {
        let ts = chrono::DateTime::from_timestamp(1_767_225_600 + (i as i64) * 86_400, 0)
            .unwrap()
            .to_rfc3339();
        c["time"] = json!(ts);
    }
    let body_str = json!({ "candles": candles }).to_string();

    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = &mut rx => break,
                accepted = listener.accept() => {
                    let Ok((mut stream, _)) = accepted else { break; };
                    let payload = body_str.clone();
                    tokio::spawn(async move {
                        let mut buf = [0u8; 4096];
                        let _ = stream.read(&mut buf).await;
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                            payload.len(),
                            payload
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
async fn backtest_from_csv_and_async_job_polling() {
    let backend = DeskBackend::in_memory(false);
    let csv = "time,open,high,low,close,volume\n2026-01-01,100,102,99,101,100\n2026-01-02,101,104,100,103,120\n2026-01-03,103,106,102,105,130\n2026-01-04,105,107,103,104,110\n2026-01-05,104,105,98,99,140\n2026-01-06,99,100,95,96,150\n";

    let started = backend
        .start_backtest_job(
            &json!({
                "source": "csv",
                "csv": csv,
                "ticker": "DEMO",
                "venue": "MOEX",
                "interval": "D",
                "strategy": "buy_and_hold",
                "params": { "qty": 10 },
                "initialCash": 10000,
                "commissionBps": 5,
                "slippageBps": 0
            })
            .to_string(),
        )
        .await
        .unwrap();
    let job_id = started["jobId"].as_str().unwrap().to_string();

    let mut final_status: Value = json!({});
    for _ in 0..50 {
        final_status = backend.backtest.status_json(&job_id).unwrap();
        if final_status["status"] == "done" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!(final_status["status"], "done", "{final_status}");
    assert_eq!(final_status["result"]["metrics"]["barsProcessed"], 6);
    assert_eq!(final_status["result"]["metrics"]["tradesCount"], 1);
    assert!(final_status["exports"]["tradesCsv"]
        .as_str()
        .unwrap()
        .contains("tradeId,orderId"));
    assert!(final_status["result"]["disclaimer"]
        .as_str()
        .unwrap()
        .contains("не гарантируют"));
}

#[tokio::test]
async fn backtest_from_connected_ccxt_adapter_candles_fractional() {
    let (mock_url, _shutdown) = start_mock_ccxt_candles().await;
    let backend = DeskBackend::in_memory(false);
    backend
        .manager
        .add(NewConnection {
            connection_id: "ccxt-bt".into(),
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

    let res = backend
        .run_backtest_sync(&json!({
            "source": "adapter",
            "accountKey": "ccxt-bt:ccxt:BINANCE",
            "ticker": "BTC/USDT",
            "venue": "BINANCE",
            "interval": "D",
            "strategy": "sma_cross",
            "params": { "fastPeriod": 3, "slowPeriod": 8, "qty": 0.05 },
            "initialCash": 10000,
            "lotSize": 0.001,
            "priceStep": 0.01,
            "fractional": true
        }))
        .await
        .unwrap();

    assert_eq!(res["status"], "done", "{res}");
    assert_eq!(res["result"]["metrics"]["barsProcessed"], 40);
    assert!(res["result"]["metrics"]["tradesCount"].as_u64().unwrap() >= 1);
}
