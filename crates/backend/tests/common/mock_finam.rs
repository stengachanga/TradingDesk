// Local mock of the Finam Trade API REST gateway for tests (no network).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

#[derive(Default)]
pub struct MockState {
    pub requests: Vec<(String, String, String, String)>,
    pub sessions: usize,
    pub fail_status: Option<u16>,
    pub orders: HashMap<String, Vec<Value>>,
    pub placed: Vec<Value>,
    pub next_order: usize,
    pub jwt_expired_once: bool,
    /// v2.0.1: also expose a Finam account id containing ':' (TRQD05:123456).
    pub colon_account: bool,
    /// GetAsset answers with the unpopulated step Finam returned for SBER@MISX:
    /// empty board, decimals 0, min_step "0", no price_step.
    pub missing_price_step: bool,
    /// Position unrealized PnL is a loss, for the robot maxLoss check.
    pub losing: bool,
    /// Account has cash and no open positions.
    pub empty_positions: bool,
    /// Broker omitted unrealized PnL; average and current prices stay.
    pub missing_pnl: bool,
}

#[derive(Clone)]
pub struct MockFinam {
    pub base_url: String,
    pub state: Arc<Mutex<MockState>>,
}

impl MockFinam {
    pub fn state(&self) -> std::sync::MutexGuard<'_, MockState> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(b) = u8::from_str_radix(&value[i + 1..i + 3], 16) {
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn route(state: &mut MockState, method: &str, path: &str, auth: &str, body: &str) -> (u16, Value) {
    state
        .requests
        .push((method.into(), path.into(), auth.into(), body.into()));
    let pure = path.split('?').next().unwrap_or(path);
    if pure == "/v1/sessions" && method == "POST" {
        state.sessions += 1;
        let parsed: Value = serde_json::from_str(body).unwrap_or(Value::Null);
        if parsed.get("secret").and_then(|s| s.as_str()) != Some("finam-secret-XYZ") {
            return (401, json!({"code": 16, "message": "invalid secret"}));
        }
        return (200, json!({ "token": format!("jwt-{}", state.sessions) }));
    }
    if let Some(status) = state.fail_status {
        return (status, json!({"code": 14, "message": "mock failure"}));
    }
    if auth.is_empty() && pure != "/v1/sessions/details" {
        return (401, json!({"message": "no auth"}));
    }
    if state.jwt_expired_once {
        state.jwt_expired_once = false;
        return (401, json!({"message": "jwt expired"}));
    }
    if pure == "/v1/sessions/details" {
        let ids = if state.colon_account {
            json!(["A12345", "A777", "TRQD05:123456"])
        } else {
            json!(["A12345", "A777"])
        };
        return (200, json!({ "account_ids": ids, "readonly": false }));
    }
    if let Some(rest) = pure.strip_prefix("/v1/accounts/") {
        let decoded = percent_decode(rest);
        let parts: Vec<&str> = decoded.split('/').collect();
        let account = parts[0];
        let known = ["A12345", "A777"].contains(&account)
            || (state.colon_account && account == "TRQD05:123456");
        if !known {
            return (404, json!({"message": "account not found"}));
        }
        match (method, parts.as_slice()) {
            ("GET", [_]) => {
                return (
                    200,
                    json!({
                        "account_id": account,
                        "type": "brokerage",
                        "status": "active",
                        "equity": { "value": "150000.50" },
                        "unrealized_profit": { "value": "120.5" },
                        "positions": if state.empty_positions {
                            json!([])
                        } else if state.missing_pnl {
                            json!([
                                { "symbol": "SBER@MISX", "quantity": { "value": "20" },
                                  "average_price": { "value": "270.10" },
                                  "current_price": { "value": if state.losing { "260.00" } else { "273.97" } },
                                  "current_price_currency": "RUB", "daily_pnl": { "value": "1.2" } }
                            ])
                        } else {
                            json!([
                                { "symbol": "SBER@MISX", "quantity": { "value": "20" },
                                  "average_price": { "value": "270.10" }, "current_price": { "value": "273.97" },
                                  "current_price_currency": "RUB", "unrealized_pnl": { "value": if state.losing { "-150.00" } else { "77.4" } }, "daily_pnl": { "value": "1.2" } },
                                { "symbol": "GAZP@MISX", "quantity": { "value": "0" } }
                            ])
                        },
                        "cash": [ { "currency_code": "RUB", "units": "100000", "nanos": 250000000 } ]
                    }),
                );
            }
            ("GET", [_, "orders"]) => {
                let orders = state.orders.get(account).cloned().unwrap_or_default();
                return (200, json!({ "orders": orders }));
            }
            ("GET", [_, "trades"]) => {
                return (
                    200,
                    json!({
                        "trades": [
                            {
                                "trade_id": "FT-1001",
                                "order_id": "FO-1001",
                                "symbol": "DEMO@MISX",
                                "side": "SIDE_BUY",
                                "size": { "value": "10" },
                                "price": { "value": "100.00" },
                                "currency": "RUB",
                                "commission": { "value": "0.30" },
                                "timestamp": "2027-01-01T10:00:00Z"
                            },
                            {
                                "trade_id": "FT-1002",
                                "order_id": "FO-1002",
                                "symbol": "DEMO@MISX",
                                "side": "SIDE_SELL",
                                "size": { "value": "10" },
                                "price": { "value": "105.00" },
                                "currency": "RUB",
                                "commission": { "value": "0.30" },
                                "timestamp": "2027-01-01T11:00:00Z"
                            }
                        ]
                    }),
                );
            }
            ("POST", [_, "orders"]) => {
                let parsed: Value = serde_json::from_str(body).unwrap_or(Value::Null);
                state.placed.push(parsed.clone());
                state.next_order += 1;
                let id = format!("F{}", state.next_order);
                let row = json!({
                    "order_id": id,
                    "status": "ORDER_STATUS_NEW",
                    "order": parsed,
                    "transact_at": "2026-12-27T00:00:00Z",
                    "initial_quantity": parsed.get("quantity").cloned().unwrap_or(Value::Null),
                    "executed_quantity": { "value": "0" }
                });
                state
                    .orders
                    .entry(account.to_string())
                    .or_default()
                    .push(row.clone());
                return (200, row);
            }
            ("DELETE", [_, "orders", order_id]) => {
                let list = state.orders.entry(account.to_string()).or_default();
                if let Some(row) = list.iter_mut().find(|o| o["order_id"] == *order_id) {
                    row["status"] = json!("ORDER_STATUS_CANCELED");
                    return (200, row.clone());
                }
                return (404, json!({"message": "order not found"}));
            }
            _ => {}
        }
    }
    if pure == "/v1/assets" {
        return (
            200,
            json!({ "assets": [
                { "symbol": "SBER@MISX", "id": "3", "ticker": "SBER", "mic": "MISX", "isin": "RU0009029540", "type": "EQUITIES", "name": "Сбербанк", "is_archived": false },
                { "symbol": "SBERP@MISX", "id": "4", "ticker": "SBERP", "mic": "MISX", "isin": "RU0009029557", "type": "EQUITIES", "name": "Сбербанк-п", "is_archived": false },
                { "symbol": "GAZP@MISX", "id": "5", "ticker": "GAZP", "mic": "MISX", "isin": "RU0007661625", "type": "EQUITIES", "name": "Газпром", "is_archived": false },
                { "symbol": "AAPL@XNGS", "id": "6", "ticker": "AAPL", "mic": "XNGS", "isin": "US0378331005", "type": "EQUITIES", "name": "Apple", "is_archived": false }
            ]}),
        );
    }
    if let Some(rest) = pure.strip_prefix("/v1/assets/") {
        let symbol = rest.trim_end_matches("/params");
        if rest.ends_with("/params") {
            return (
                200,
                json!({ "symbol": symbol, "tradeable": true, "is_tradable": true }),
            );
        }
        if symbol == "SBER@MISX" {
            if state.missing_price_step {
                return (
                    200,
                    json!({ "board": "", "id": "3", "ticker": "SBER", "mic": "MISX", "isin": "RU0009029540",
                            "type": "EQUITIES", "name": "Сбербанк", "decimals": 0, "min_step": "0",
                            "lot_size": { "value": "1.0" }, "quote_currency": "RUB", "price_cost": 0 }),
                );
            }
            return (
                200,
                json!({ "board": "TQBR", "id": "3", "ticker": "SBER", "mic": "MISX", "isin": "RU0009029540",
                        "type": "EQUITIES", "name": "Сбербанк", "decimals": 2, "min_step": "1",
                        "lot_size": { "value": "10" }, "quote_currency": "rub" }),
            );
        }
        if symbol == "GAZP@MISX" {
            // Different lot and step than T-Invest to prove broker-specific rules.
            return (
                200,
                json!({ "board": "TQBR", "id": "5", "ticker": "GAZP", "mic": "MISX", "isin": "RU0007661625",
                        "type": "EQUITIES", "name": "Газпром", "decimals": 2, "min_step": "5",
                        "lot_size": { "value": "1" }, "quote_currency": "RUB" }),
            );
        }
        return (404, json!({"message": "asset not found"}));
    }
    if let Some(rest) = pure.strip_prefix("/v1/instruments/") {
        if rest.ends_with("/quotes/latest") {
            return (
                200,
                json!({ "symbol": "SBER@MISX", "quote": { "timestamp": "2026-12-27T00:00:00Z",
                    "ask": { "value": "274.00" }, "bid": { "value": "273.95" }, "last": { "value": "273.97" } } }),
            );
        }
        if rest.ends_with("/orderbook") {
            return (
                200,
                json!({ "orderbook": { "rows": [
                    { "price": { "value": "273.95" }, "buy_size": { "value": "100" } },
                    { "price": { "value": "274.00" }, "sell_size": { "value": "50" } }
                ] } }),
            );
        }
        if rest.ends_with("/bars") {
            return (
                200,
                json!({ "bars": [ { "timestamp": "2026-12-26T07:00:00Z", "open": { "value": "270" }, "high": { "value": "275" },
                    "low": { "value": "269" }, "close": { "value": "273.97" }, "volume": { "value": "1000" } } ] }),
            );
        }
    }
    (404, json!({"message": "no route"}))
}

pub async fn start_mock() -> MockFinam {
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
                for line in lines {
                    let lower = line.to_ascii_lowercase();
                    if let Some(v) = lower.strip_prefix("content-length:") {
                        len = v.trim().parse().unwrap_or(0);
                    }
                    if lower.starts_with("authorization:") {
                        auth = line["authorization:".len()..].trim().to_string();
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
                    route(&mut st, &method, &path, &auth, &body)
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
    MockFinam {
        base_url: format!("http://{addr}"),
        state,
    }
}
