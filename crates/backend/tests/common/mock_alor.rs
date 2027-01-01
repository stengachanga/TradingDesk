// Local mock of Alor OpenAPI (auth server + API on one port) for tests (no network).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

#[derive(Default)]
pub struct MockState {
    /// method, path, authorization, body, extra headers (lowercased "name: value" joined by \n)
    pub requests: Vec<(String, String, String, String, String)>,
    pub refreshes: usize,
    pub fail_status: Option<u16>,
    pub orders: HashMap<String, Vec<Value>>,
    pub placed: Vec<Value>,
    pub next_order: usize,
    pub jwt_expired_once: bool,
    pub positions_override: Option<Vec<Value>>,
}

#[derive(Clone)]
pub struct MockAlor {
    pub base_url: String,
    pub state: Arc<Mutex<MockState>>,
}

impl MockAlor {
    pub fn state(&self) -> std::sync::MutexGuard<'_, MockState> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }
}

fn b64url(data: &[u8]) -> String {
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        if chunk.len() > 1 {
            out.push(T[(n >> 6) as usize & 63] as char);
        }
        if chunk.len() > 2 {
            out.push(T[n as usize & 63] as char);
        }
    }
    out
}

pub fn fake_jwt(portfolios: &str) -> String {
    let exp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        + 1800;
    let header = b64url(br#"{"alg":"ES256","typ":"JWT"}"#);
    let payload = b64url(
        json!({ "sub": "LoginSample", "portfolios": portfolios, "exp": exp })
            .to_string()
            .as_bytes(),
    );
    format!("{header}.{payload}.sig")
}

fn query_param(path: &str, name: &str) -> Option<String> {
    let q = path.split_once('?')?.1;
    for pair in q.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k == name {
                return Some(percent_decode(v));
            }
        }
    }
    None
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn securities() -> Vec<Value> {
    vec![
        json!({ "symbol": "SBER", "shortname": "Сбербанк", "exchange": "MOEX", "market": "FOND",
                "lotsize": 10, "minstep": 0.01, "currency": "RUB", "type": "CS", "ISIN": "RU0009029540",
                "primary_board": "TQBR", "cfiCode": "ESXXXX" }),
        json!({ "symbol": "SBERP", "shortname": "Сбербанк-п", "exchange": "MOEX", "market": "FOND",
                "lotsize": 10, "minstep": 0.01, "currency": "RUB", "type": "PS", "ISIN": "RU0009029557",
                "primary_board": "TQBR" }),
        json!({ "symbol": "GAZP", "shortname": "Газпром", "exchange": "MOEX", "market": "FOND",
                "lotsize": 1, "minstep": 0.05, "currency": "RUB", "type": "CS", "ISIN": "RU0007661625",
                "primary_board": "TQBR" }),
        json!({ "symbol": "AAPL", "shortname": "Apple", "exchange": "SPBX", "market": "FOND",
                "lotsize": 1, "minstep": 0.01, "currency": "USD", "type": "CS", "ISIN": "US0378331005" }),
    ]
}

fn route(
    state: &mut MockState,
    method: &str,
    path: &str,
    auth: &str,
    body: &str,
    headers: &str,
) -> (u16, Value) {
    state.requests.push((
        method.into(),
        path.into(),
        auth.into(),
        body.into(),
        headers.into(),
    ));
    let pure = path.split('?').next().unwrap_or(path);
    if pure == "/refresh" && method == "POST" {
        state.refreshes += 1;
        if query_param(path, "token").as_deref() != Some("alor-refresh-XYZ") {
            return (401, json!({ "message": "invalid refresh token" }));
        }
        return (200, json!({ "AccessToken": fake_jwt("D12345 7500ABC") }));
    }
    if let Some(status) = state.fail_status {
        return (status, json!({ "message": "mock failure" }));
    }
    if !auth.starts_with("Bearer ") {
        return (401, json!({ "message": "no auth" }));
    }
    if state.jwt_expired_once {
        state.jwt_expired_once = false;
        return (401, json!({ "message": "jwt expired" }));
    }
    // /md/v2/clients/{exchange}/{portfolio}/summary | orders
    let lower = pure.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("/md/v2/clients/") {
        let parts: Vec<&str> = rest.split('/').collect();
        if parts.len() == 3 {
            let (exchange, portfolio, tail) = (
                parts[0].to_ascii_uppercase(),
                parts[1].to_ascii_uppercase(),
                parts[2],
            );
            let known = matches!(
                (exchange.as_str(), portfolio.as_str()),
                ("MOEX", "D12345") | ("SPBX", "D12345") | ("MOEX", "7500ABC")
            );
            if !known {
                return (404, json!({ "message": "portfolio not found" }));
            }
            let orig: Vec<&str> = pure.split('/').collect();
            let portfolio_orig = orig[5].to_string();
            match tail {
                "summary" => {
                    return (
                        200,
                        json!({ "buyingPower": 90000.0, "portfolioEvaluation": 150000.5,
                                "portfolioLiquidationValue": 149000.25, "profit": 120.5, "profitRate": 0.08 }),
                    );
                }
                "positions" => {
                    if let Some(custom) = &state.positions_override {
                        return (200, Value::Array(custom.clone()));
                    }
                    if exchange == "SPBX" {
                        return (
                            200,
                            json!([
                                { "symbol": "AAPL", "exchange": "SPBX", "qty": 3, "qtyUnits": 3, "lotSize": 1,
                                  "avgPrice": 180.5, "isCurrency": false }
                            ]),
                        );
                    }
                    return (
                        200,
                        json!([
                            { "symbol": "SBER", "exchange": "MOEX", "qty": 2, "qtyUnits": 20, "lotSize": 10,
                              "avgPrice": 270.10, "currentPrice": 273.97, "unrealisedPl": 77.4, "isCurrency": false },
                            { "symbol": "GAZP", "exchange": "MOEX", "qty": 0, "qtyUnits": 0, "isCurrency": false },
                            { "symbol": "RUB", "exchange": "MOEX", "qtyUnits": 100000.25, "isCurrency": true }
                        ]),
                    );
                }
                "orders" => {
                    let key = format!("{exchange}.{portfolio_orig}");
                    let orders = state.orders.get(&key).cloned().unwrap_or_default();
                    return (200, Value::Array(orders));
                }
                "trades" => {
                    return (
                        200,
                        json!([
                            {
                                "id": "AT-2001",
                                "orderno": "AO-2001",
                                "symbol": "DEMO",
                                "exchange": exchange,
                                "side": "buy",
                                "qty": 1,
                                "qtyUnits": 10,
                                "price": 120.00,
                                "commission": 0.40,
                                "currency": "RUB",
                                "date": "2027-01-01T09:30:00Z"
                            }
                        ]),
                    );
                }
                _ => {}
            }
        }
    }
    if pure == "/md/v2/Securities" {
        let q = query_param(path, "query").unwrap_or_default().to_ascii_uppercase();
        let rows: Vec<Value> = securities()
            .into_iter()
            .filter(|s| {
                let sym = s["symbol"].as_str().unwrap_or("");
                let name = s["shortname"].as_str().unwrap_or("").to_ascii_uppercase();
                let isin = s["ISIN"].as_str().unwrap_or("");
                q.is_empty() || sym.contains(&q) || name.contains(&q) || isin == q
            })
            .collect();
        return (200, Value::Array(rows));
    }
    if let Some(rest) = pure.strip_prefix("/md/v2/Securities/") {
        if let Some(symbols) = rest.strip_suffix("/quotes") {
            let symbols = percent_decode(symbols);
            let rows: Vec<Value> = symbols
                .split(',')
                .map(|pair| {
                    let (exchange, symbol) = pair.split_once(':').unwrap_or(("MOEX", pair));
                    json!({ "symbol": symbol, "exchange": exchange, "last_price": 273.97,
                            "bid": 273.95, "ask": 274.00, "last_price_timestamp": 1798300800u64 })
                })
                .collect();
            return (200, Value::Array(rows));
        }
        let parts: Vec<&str> = rest.split('/').collect();
        if parts.len() == 2 {
            let exchange = parts[0].to_ascii_uppercase();
            let symbol = percent_decode(parts[1]).to_ascii_uppercase();
            if let Some(found) = securities().into_iter().find(|s| {
                s["symbol"].as_str() == Some(symbol.as_str())
                    && s["exchange"].as_str() == Some(exchange.as_str())
            }) {
                return (200, found);
            }
            return (404, json!({ "message": "security not found" }));
        }
    }
    if let Some(rest) = pure.strip_prefix("/md/v2/orderbooks/") {
        let _ = rest;
        return (
            200,
            json!({ "bids": [ { "price": 273.95, "volume": 100 } ], "asks": [ { "price": 274.00, "volume": 50 } ],
                    "timestamp": 1798300800u64 }),
        );
    }
    if pure == "/md/v2/history" {
        return (
            200,
            json!({ "history": [ { "time": 1798300800u64, "open": 270, "high": 275, "low": 269,
                                   "close": 273.97, "volume": 1000 } ] }),
        );
    }
    if pure == "/commandapi/warptrans/TRADE/v2/client/orders/actions/limit" && method == "POST" {
        let parsed: Value = serde_json::from_str(body).unwrap_or(Value::Null);
        state.placed.push(parsed.clone());
        state.next_order += 1;
        let id = 1000 + state.next_order;
        let portfolio = parsed["user"]["portfolio"].as_str().unwrap_or("").to_string();
        let exchange = parsed["instrument"]["exchange"]
            .as_str()
            .unwrap_or("MOEX")
            .to_ascii_uppercase();
        state
            .orders
            .entry(format!("{exchange}.{portfolio}"))
            .or_default()
            .push(json!({
                "id": id.to_string(),
                "symbol": parsed["instrument"]["symbol"],
                "exchange": exchange,
                "side": parsed["side"],
                "type": "limit",
                "status": "working",
                "qty": parsed["quantity"],
                "filledQtyBatch": 0,
                "price": parsed["price"],
                "transTime": "2026-12-27T00:00:00.0000000Z"
            }));
        return (200, json!({ "message": "success", "orderNumber": id.to_string() }));
    }
    if let Some(old_id) = pure.strip_prefix("/commandapi/warptrans/TRADE/v2/client/orders/actions/limit/") {
        if method == "PUT" {
            let parsed: Value = serde_json::from_str(body).unwrap_or(Value::Null);
            let portfolio = parsed["user"]["portfolio"].as_str().unwrap_or("").to_string();
            let exchange = parsed["instrument"]["exchange"]
                .as_str()
                .unwrap_or("MOEX")
                .to_ascii_uppercase();
            let key = format!("{exchange}.{portfolio}");
            let mut found = false;
            if let Some(list) = state.orders.get_mut(&key) {
                if let Some(existing) = list.iter_mut().find(|o| o["id"].as_str() == Some(old_id)) {
                    let st = existing["status"].as_str().unwrap_or("");
                    if st == "filled" {
                        return (409, json!({ "message": "Order already filled" }));
                    }
                    if st != "working" {
                        return (409, json!({ "message": "Order is not working" }));
                    }
                    existing["status"] = json!("canceled");
                    found = true;
                }
            }
            if !found {
                return (404, json!({ "message": "Order not found" }));
            }
            state.next_order += 1;
            let new_id = 1000 + state.next_order;
            state.orders.entry(key).or_default().push(json!({
                "id": new_id.to_string(),
                "symbol": parsed["instrument"]["symbol"],
                "exchange": exchange,
                "side": parsed["side"],
                "type": "limit",
                "status": "working",
                "qty": parsed["quantity"],
                "filledQtyBatch": 0,
                "price": parsed["price"],
                "transTime": "2026-12-27T00:00:01.0000000Z"
            }));
            return (200, json!({ "message": "success", "orderNumber": new_id.to_string() }));
        }
    }
    if pure == "/commandapi/warptrans/TRADE/v2/client/orders/actions/market" && method == "POST" {
        let parsed: Value = serde_json::from_str(body).unwrap_or(Value::Null);
        state.placed.push(parsed.clone());
        state.next_order += 1;
        let id = 1000 + state.next_order;
        return (200, json!({ "message": "success", "orderNumber": id.to_string() }));
    }
    if let Some(order_id) = pure.strip_prefix("/commandapi/warptrans/TRADE/v2/client/orders/") {
        if method == "DELETE" {
            let portfolio = query_param(path, "portfolio").unwrap_or_default();
            let exchange = query_param(path, "exchange").unwrap_or_default().to_ascii_uppercase();
            let list = state
                .orders
                .entry(format!("{exchange}.{portfolio}"))
                .or_default();
            if let Some(row) = list.iter_mut().find(|o| o["id"] == *order_id) {
                row["status"] = json!("canceled");
                return (200, json!({ "message": "success" }));
            }
            return (404, json!({ "message": "order not found" }));
        }
    }
    (404, json!({ "message": "no route" }))
}

pub async fn start_mock() -> MockAlor {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let state = Arc::new(Mutex::new(MockState::default()));
    let shared = state.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let shared = shared.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut tmp = [0u8; 4096];
                let header_end = loop {
                    let n = match socket.read(&mut tmp).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => n,
                    };
                    buf.extend_from_slice(&tmp[..n]);
                    if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        break pos + 4;
                    }
                };
                let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
                let mut lines = head.split("\r\n");
                let request_line = lines.next().unwrap_or("");
                let mut parts = request_line.split(' ');
                let method = parts.next().unwrap_or("").to_string();
                let path = parts.next().unwrap_or("").to_string();
                let mut len = 0usize;
                let mut auth = String::new();
                let mut extra = Vec::new();
                for line in lines {
                    let lower = line.to_ascii_lowercase();
                    if let Some(v) = lower.strip_prefix("content-length:") {
                        len = v.trim().parse().unwrap_or(0);
                    }
                    if lower.starts_with("authorization:") {
                        auth = line["authorization:".len()..].trim().to_string();
                    }
                    if lower.starts_with("x-reqid:") || lower.starts_with("x-alor-reqheader:") {
                        extra.push(line.trim().to_string());
                    }
                }
                while buf.len() < header_end + len {
                    let n = match socket.read(&mut tmp).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => n,
                    };
                    buf.extend_from_slice(&tmp[..n]);
                }
                let body =
                    String::from_utf8_lossy(&buf[header_end..(header_end + len).min(buf.len())])
                        .to_string();
                let (status, value) = {
                    let mut st = shared.lock().unwrap_or_else(|p| p.into_inner());
                    route(&mut st, &method, &path, &auth, &body, &extra.join("\n"))
                };
                let payload = value.to_string();
                let response = format!(
                    "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{payload}",
                    payload.len()
                );
                let _ = socket.write_all(response.as_bytes()).await;
                let _ = socket.shutdown().await;
            });
        }
    });
    MockAlor {
        base_url: format!("http://{addr}"),
        state,
    }
}
