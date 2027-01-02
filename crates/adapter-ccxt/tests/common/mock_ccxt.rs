//! Deterministic local HTTP mock of the ccxt bridge (fictitious prices only).

use std::convert::Infallible;
use std::net::SocketAddr;

use bytes::Bytes;
use http::{Response, StatusCode};
use http_body_util::Full;
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::Request;
use hyper_util::rt::TokioIo;
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tokio::sync::oneshot;

pub struct MockCcxtServer {
    pub base_url: String,
    shutdown: Option<oneshot::Sender<()>>,
}

impl Drop for MockCcxtServer {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
    }
}

fn decode_query_param(query: &str, key: &str) -> Option<String> {
    for part in query.split('&') {
        let mut it = part.splitn(2, '=');
        let k = it.next()?;
        let v = it.next().unwrap_or("");
        if k == key {
            return Some(percent_decode(v));
        }
    }
    None
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(if bytes[i] == b'+' { b' ' } else { bytes[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn json_response(status: StatusCode, value: Value) -> Response<Full<Bytes>> {
    Response::builder()
        .status(status)
        .header("content-type", "application/json")
        .body(Full::new(Bytes::from(value.to_string())))
        .unwrap()
}

async fn handle(req: Request<Incoming>) -> Result<Response<Full<Bytes>>, Infallible> {
    let path = req.uri().path();
    let query = req.uri().query().unwrap_or("");

    if path == "/health" {
        return Ok(json_response(
            StatusCode::OK,
            json!({ "ok": true, "mode": "mock" }),
        ));
    }

    let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
    if parts.len() != 4 || parts[0] != "v1" || parts[1] != "exchanges" {
        return Ok(json_response(
            StatusCode::NOT_FOUND,
            json!({ "error": "not found" }),
        ));
    }
    let exchange = parts[2].to_ascii_lowercase();
    let venue = exchange.to_ascii_uppercase();
    let resource = parts[3];

    // Strictly fictitious prices for tests.
    let markets = vec![
        json!({
            "symbol": "BTC/USDT",
            "venue": venue,
            "name": format!("Bitcoin / Tether ({venue})"),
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
        }),
        json!({
            "symbol": "ETH/USDT",
            "venue": venue,
            "name": format!("Ether / Tether ({venue})"),
            "quote": "USDT",
            "priceStep": "0.01",
            "active": true
        }),
        // A misbehaving bridge row that claims a foreign venue (must be dropped).
        json!({
            "symbol": "SOL/USDT",
            "venue": "MOEX",
            "name": "Solana / Tether (MOEX)",
            "quote": "USDT",
            "priceStep": "0.01",
            "active": true
        }),
        // Kraken-like ordering: many pairs quoted in BTC come before BTC/USDT.
        json!({ "symbol": "AAVE/BTC", "venue": venue, "name": format!("Aave / Bitcoin ({venue})"), "quote": "BTC", "priceStep": "0.000001", "active": true }),
        json!({ "symbol": "ADA/BTC", "venue": venue, "name": format!("Cardano / Bitcoin ({venue})"), "quote": "BTC", "priceStep": "0.00000001", "active": true }),
    ];

    match resource {
        "market" => {
            let sym = decode_query_param(query, "symbol")
                .unwrap_or_default()
                .to_ascii_uppercase();
            match markets.iter().find(|m| {
                m["symbol"]
                    .as_str()
                    .unwrap_or("")
                    .eq_ignore_ascii_case(&sym)
            }) {
                Some(m) => Ok(json_response(StatusCode::OK, json!({ "market": m }))),
                None => Ok(json_response(
                    StatusCode::NOT_FOUND,
                    json!({ "error": format!("symbol {sym} not found") }),
                )),
            }
        }
        "markets" => {
            let q = decode_query_param(query, "query")
                .unwrap_or_default()
                .to_ascii_uppercase();
            let filtered: Vec<Value> = markets
                .into_iter()
                .filter(|m| {
                    if q.is_empty() {
                        return true;
                    }
                    let sym = m["symbol"].as_str().unwrap_or("").to_ascii_uppercase();
                    let name = m["name"].as_str().unwrap_or("").to_ascii_uppercase();
                    sym.contains(&q) || name.contains(&q)
                })
                .collect();
            Ok(json_response(
                StatusCode::OK,
                json!({ "markets": filtered }),
            ))
        }
        "ticker" => {
            let sym = decode_query_param(query, "symbol")
                .unwrap_or_default()
                .to_ascii_uppercase();
            match sym.as_str() {
                "BTC/USDT" => Ok(json_response(
                    StatusCode::OK,
                    json!({
                        "symbol": "BTC/USDT",
                        "venue": venue,
                        "bid": "10000.00",
                        "ask": "10005.00",
                        "last": "10002.50",
                        "asOf": "2027-01-02T00:00:00Z"
                    }),
                )),
                "ETH/USDT" => Ok(json_response(
                    StatusCode::OK,
                    json!({
                        "symbol": "ETH/USDT",
                        "venue": venue,
                        "bid": "500.00",
                        "ask": "501.00",
                        "last": "500.50",
                        "asOf": "2027-01-02T00:00:00Z"
                    }),
                )),
                _ => Ok(json_response(
                    StatusCode::NOT_FOUND,
                    json!({ "error": format!("symbol {sym} not found") }),
                )),
            }
        }
        "orderbook" => {
            let sym = decode_query_param(query, "symbol")
                .unwrap_or_default()
                .to_ascii_uppercase();
            if sym != "BTC/USDT" && sym != "ETH/USDT" {
                return Ok(json_response(
                    StatusCode::NOT_FOUND,
                    json!({ "error": format!("symbol {sym} not found") }),
                ));
            }
            Ok(json_response(
                StatusCode::OK,
                json!({
                    "symbol": sym,
                    "venue": venue,
                    "bids": [["10000.00", "1.50"], ["9995.00", "2.00"]],
                    "asks": [["10005.00", "1.25"], ["10010.00", "3.00"]],
                    "asOf": "2027-01-02T00:00:00Z"
                }),
            ))
        }
        "ohlcv" => {
            let sym = decode_query_param(query, "symbol")
                .unwrap_or_default()
                .to_ascii_uppercase();
            if sym != "BTC/USDT" && sym != "ETH/USDT" {
                return Ok(json_response(
                    StatusCode::NOT_FOUND,
                    json!({ "error": format!("symbol {sym} not found") }),
                ));
            }
            Ok(json_response(
                StatusCode::OK,
                json!({
                    "candles": [
                        {
                            "time": "2027-01-02T00:00:00Z",
                            "open": "9990.00",
                            "high": "10020.00",
                            "low": "9980.00",
                            "close": "10002.50",
                            "volume": "12.5"
                        },
                        {
                            "time": "2027-01-02T01:00:00Z",
                            "open": "10002.50",
                            "high": "10015.00",
                            "low": "9995.00",
                            "close": "10010.00",
                            "volume": "8.0"
                        }
                    ]
                }),
            ))
        }
        _ => Ok(json_response(
            StatusCode::NOT_FOUND,
            json!({ "error": "unknown resource" }),
        )),
    }
}

pub async fn start_mock_ccxt() -> MockCcxtServer {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind mock ccxt");
    let addr: SocketAddr = listener.local_addr().unwrap();
    let (tx, mut rx) = oneshot::channel();
    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = &mut rx => break,
                accepted = listener.accept() => {
                    let Ok((stream, _)) = accepted else { break; };
                    let io = TokioIo::new(stream);
                    tokio::spawn(async move {
                        let _ = http1::Builder::new()
                            .serve_connection(io, service_fn(handle))
                            .await;
                    });
                }
            }
        }
    });
    MockCcxtServer {
        base_url: format!("http://127.0.0.1:{}", addr.port()),
        shutdown: Some(tx),
    }
}
