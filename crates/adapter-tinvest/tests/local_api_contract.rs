//! R-2: Local HTTP API contract tests against the real `quote_feed` handler.

#[allow(dead_code)]
mod feed_handler {
    include!("../examples/common/quote_feed_handler.rs");
}

use std::sync::Arc;

use desk_adapter_tinvest::{new_session_blotter, BoardHandle};
use desk_backend::DeskBackend;
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{broadcast, RwLock};

async fn spawn_feed() -> (String, Arc<DeskBackend>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let board: BoardHandle = Arc::new(RwLock::new(Default::default()));
    let (notify, _) = broadcast::channel(16);
    let blotter = new_session_blotter();
    let backend = Arc::new(DeskBackend::in_memory(false));
    let serve_backend = backend.clone();
    tokio::spawn(async move {
        loop {
            let Ok((socket, _)) = listener.accept().await else {
                break;
            };
            let b = board.clone();
            let n = notify.clone();
            let bl = blotter.clone();
            let bk = serve_backend.clone();
            tokio::spawn(async move {
                let _ = feed_handler::handle(socket, b, n, bl, bk).await;
            });
        }
    });
    (addr, backend)
}

async fn http_req(
    addr: &str,
    method: &str,
    path: &str,
    extra_headers: &[(&str, &str)],
    body: Option<&str>,
) -> (u16, Value) {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    let payload = body.unwrap_or("");
    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n",
        payload.len()
    );
    for (k, v) in extra_headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("\r\n");
    req.push_str(payload);
    stream.write_all(req.as_bytes()).await.unwrap();

    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.unwrap();
    let text = String::from_utf8_lossy(&raw);
    let (head, body_part) = text.split_once("\r\n\r\n").expect("valid HTTP response");
    let status: u16 = head
        .lines()
        .next()
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    let json_body: Value =
        serde_json::from_str(body_part).unwrap_or_else(|_| json!({ "raw": body_part }));
    (status, json_body)
}

#[tokio::test]
async fn local_api_status_brokers_cross_site_and_not_found() {
    let (addr, _backend) = spawn_feed().await;

    let (status, body) = http_req(&addr, "GET", "/api/status", &[], None).await;
    assert_eq!(status, 200);
    assert_eq!(body["liveTrading"], false);
    let notice = body["adapterNotice"].as_str().unwrap_or("");
    assert!(
        notice.contains("AdapterUnavailable"),
        "status must show the adapter refusal: {body}"
    );

    let (status, brokers) = http_req(&addr, "GET", "/api/brokers", &[], None).await;
    assert_eq!(status, 200);
    let ids: Vec<&str> = brokers["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|b| b["brokerId"].as_str())
        .collect();
    for expected in ["tinvest", "finam", "alor", "transaq", "quik"] {
        assert!(ids.contains(&expected), "missing {expected} in {ids:?}");
    }

    let (status, err) = http_req(
        &addr,
        "GET",
        "/api/status",
        &[("Sec-Fetch-Site", "cross-site")],
        None,
    )
    .await;
    assert_eq!(status, 403);
    assert_eq!(err["code"], "PermissionDenied");

    let (status, err) = http_req(&addr, "POST", "/api/order", &[], Some("{}")).await;
    assert_eq!(status, 404);
    assert_eq!(err["code"], "NotFound");
}

#[tokio::test]
async fn local_api_connections_crud_live_isolation_and_error_envelopes() {
    let (addr, _backend) = spawn_feed().await;

    // Default connection exists, live is off, no tokens leaked.
    let (status, list) = http_req(&addr, "GET", "/api/connections", &[], None).await;
    assert_eq!(status, 200);
    let items = list["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["isDefault"], true);
    assert_eq!(items[0]["liveEnabled"], false);

    // Create Alor & Finam connections; secrets never appear in responses.
    let secret = "contract-secret-never-echo-999";
    let (status, created) = http_req(
        &addr,
        "POST",
        "/api/connections",
        &[],
        Some(
            &json!({
                "connectionId": "alor-c",
                "brokerId": "alor",
                "mode": "sandbox",
                "label": "Алор тест",
                "token": secret,
            })
            .to_string(),
        ),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(created["connection"]["brokerId"], "alor");
    assert_eq!(created["connection"]["liveEnabled"], false);
    assert!(!created.to_string().contains(secret));

    let (status, _) = http_req(
        &addr,
        "POST",
        "/api/connections",
        &[],
        Some(
            &json!({
                "connectionId": "finam-c",
                "brokerId": "finam",
                "mode": "sandbox",
                "token": secret,
            })
            .to_string(),
        ),
    )
    .await;
    assert_eq!(status, 200);

    // mode: live for Finam is refused with 403 PermissionDenied.
    let (status, err) = http_req(
        &addr,
        "POST",
        "/api/connections",
        &[],
        Some(
            &json!({
                "connectionId": "finam-live-bad",
                "brokerId": "finam",
                "mode": "live",
            })
            .to_string(),
        ),
    )
    .await;
    assert_eq!(status, 403);
    assert_eq!(err["code"], "PermissionDenied");

    // Toggle live on Alor; Finam stays locked.
    let (status, live_res) = http_req(
        &addr,
        "POST",
        "/api/connections/live",
        &[],
        Some(&json!({ "connectionId": "alor-c", "liveEnabled": true }).to_string()),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(live_res["connection"]["liveEnabled"], true);

    // Finam live without demoAccountId is rejected with 400 InvalidArgument.
    let (status, err) = http_req(
        &addr,
        "POST",
        "/api/connections/live",
        &[],
        Some(&json!({ "connectionId": "finam-c", "liveEnabled": true }).to_string()),
    )
    .await;
    assert_eq!(status, 400);
    assert_eq!(err["code"], "InvalidArgument");

    // GET /api/connections never contains the secret.
    let (status, list) = http_req(&addr, "GET", "/api/connections", &[], None).await;
    assert_eq!(status, 200);
    assert!(!list.to_string().contains(secret));

    // Delete added connection succeeds; deleting default connection is rejected.
    let (status, del) = http_req(
        &addr,
        "POST",
        "/api/connections/delete",
        &[],
        Some(&json!({ "connectionId": "alor-c" }).to_string()),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(del["ok"], true);

    let (status, err) = http_req(
        &addr,
        "POST",
        "/api/connections/delete",
        &[],
        Some(&json!({ "connectionId": "tinvest-sandbox-default" }).to_string()),
    )
    .await;
    assert!(status >= 400);
    assert_eq!(err["isError"], true);

    // R-11: trade journal HTTP endpoints (GET /api/trades, POST /api/trades/sync)
    let (status, trades_body) = http_req(&addr, "GET", "/api/trades", &[], None).await;
    assert_eq!(status, 200);
    assert!(trades_body["items"].is_array());
    assert!(trades_body["summary"]["totalTrades"].is_number());
    let (status, sync_body) = http_req(&addr, "POST", "/api/trades/sync", &[], Some("{}")).await;
    assert_eq!(status, 200);
    assert!(sync_body["syncedAccounts"].is_number());

    // Modify preview without orderId -> 400 InvalidArgument
    let (status, err) = http_req(
        &addr,
        "POST",
        "/api/orders/modify/preview",
        &[],
        Some(
            &json!({ "ticker": "SBER", "side": "buy", "qtyLots": 1, "price": "100.00" })
                .to_string(),
        ),
    )
    .await;
    assert_eq!(status, 400);
    assert_eq!(err["code"], "InvalidArgument");

    // Modify without accountKey -> 400 InvalidArgument
    let (status, err) = http_req(
        &addr,
        "POST",
        "/api/orders/modify",
        &[],
        Some(&json!({ "orderId": "ORD-1", "ticker": "SBER", "side": "buy", "qtyLots": 1, "price": "100.00" }).to_string()),
    )
    .await;
    assert_eq!(status, 400);
    assert_eq!(err["code"], "InvalidArgument");
}
