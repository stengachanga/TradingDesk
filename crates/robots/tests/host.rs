use std::sync::{Arc, Mutex};
use std::time::Duration;

use desk_core::{ApiError, ErrorCode};
use desk_robots::{EngineBridge, EngineFuture, RobotHost, RobotSession, BUILTIN_ROBOT_ID};
use serde_json::{json, Value};

struct FakeEngine {
    calls: Mutex<Vec<(String, Value)>>,
    preview_ok: bool,
    allowed: bool,
}

impl FakeEngine {
    fn new() -> Self {
        Self {
            calls: Mutex::new(Vec::new()),
            preview_ok: true,
            allowed: true,
        }
    }
}

impl EngineBridge for FakeEngine {
    fn call(&self, session: RobotSession, method: String, params: Value) -> EngineFuture {
        self.calls
            .lock()
            .unwrap()
            .push((method.clone(), params.clone()));
        let preview_ok = self.preview_ok;
        let allowed = self.allowed;
        Box::pin(async move {
            if method == "get_status" {
                let tickers = if allowed {
                    json!([{ "ticker": "SBER", "venue": "MOEX" }])
                } else {
                    json!([])
                };
                Ok(json!({
                    "accountKey": session.account_key,
                    "robotEnabled": session.robot_enabled,
                    "liveTrading": false,
                    "allowedTickers": tickers,
                    "maxQtyLots": 2,
                }))
            } else if method == "preview" {
                Ok(json!({
                    "ok": preview_ok,
                    "ticker": params.get("ticker"),
                    "dryRun": true,
                    "issues": if preview_ok { json!([]) } else { json!([{ "code": "InvalidArgument" }]) },
                }))
            } else if method == "place" {
                if params.get("dryRun").and_then(Value::as_bool) == Some(false) {
                    Err(ApiError::new(
                        ErrorCode::DryRunRequired,
                        "Робот не имеет права на live.",
                    ))
                } else {
                    Ok(json!({ "dryRun": true }))
                }
            } else {
                Err(ApiError::new(
                    ErrorCode::InvalidArgument,
                    "Метод не из engine.",
                ))
            }
        })
    }
}

fn host_with_bin() -> Arc<RobotHost> {
    let host = Arc::new(RobotHost::new());
    host.bind_engine(Arc::new(FakeEngine::new()));
    host.set_bin(robot_bin());
    host
}

fn robot_bin() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_BIN_EXE_desk-robot"))
}

fn strategy_host(engine: Arc<FakeEngine>) -> Arc<RobotHost> {
    let host = Arc::new(RobotHost::new());
    host.bind_engine(engine);
    host.set_bin(strategy_script());
    host
}

async fn wait_for_calls(engine: &FakeEngine, method: &str) {
    for _ in 0..200 {
        if engine
            .calls
            .lock()
            .unwrap()
            .iter()
            .any(|(name, _)| name == method)
        {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn sidecar_starts_over_ipc_and_stop_leaves_host_alive() {
    let host = host_with_bin();
    let started = host
        .start(BUILTIN_ROBOT_ID, "tinvest-sandbox-default:tinvest:acc-1")
        .await
        .unwrap();
    assert_eq!(started["status"], "running");
    assert_eq!(started["name"], "Сайдкар");
    assert_eq!(
        started["accountKey"],
        "tinvest-sandbox-default:tinvest:acc-1"
    );
    assert_eq!(started["robotEnabled"], false);

    tokio::time::sleep(Duration::from_millis(300)).await;
    let listed = host.list_json();
    assert_eq!(listed["items"][0]["status"], "running");
    assert_eq!(listed["items"][0]["robotEnabled"], false);

    let stopped = host.stop(BUILTIN_ROBOT_ID).await.unwrap();
    assert_eq!(stopped["status"], "stopped");
    assert_eq!(host.list_json()["items"][0]["status"], "stopped");
}

#[tokio::test]
async fn crashed_sidecar_marks_robot_stopped_and_host_keeps_listing() {
    let host = host_with_bin();
    host.set_child_env("DESK_ROBOT_MODE", "crash");
    let err = host
        .start(BUILTIN_ROBOT_ID, "tinvest-sandbox-default:tinvest:acc-1")
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::Unavailable);
    let listed = host.list_json();
    assert_eq!(listed["items"][0]["status"], "stopped");
    assert_eq!(listed["items"][0]["name"], "Сайдкар");
}

#[tokio::test]
async fn example_strategy_calls_engine_and_stays_dry_run() {
    let engine = Arc::new(FakeEngine::new());
    let host = strategy_host(engine.clone());
    host.set_child_env("DESK_STRATEGY_PRICE", "270.00");
    let started = host
        .start(BUILTIN_ROBOT_ID, "tinvest-sandbox-default:tinvest:acc-1")
        .await
        .unwrap();
    assert_eq!(started["status"], "running");
    wait_for_calls(&engine, "place").await;
    let calls = engine.calls.lock().unwrap().clone();
    let preview = calls
        .iter()
        .find(|(method, _)| method == "preview")
        .expect("preview");
    let place = calls
        .iter()
        .find(|(method, _)| method == "place")
        .expect("place");
    assert_eq!(preview.1["ticker"], "SBER");
    assert_eq!(preview.1["qtyLots"], 2);
    assert_eq!(preview.1["dryRun"], true);
    assert_eq!(place.1["ticker"], "SBER");
    assert_eq!(place.1["qtyLots"], 2);
    assert_eq!(place.1["dryRun"], true);
    assert_eq!(place.1["price"], "270.00");
    let stopped = host.stop(BUILTIN_ROBOT_ID).await.unwrap();
    assert_eq!(stopped["status"], "stopped");
}

#[tokio::test]
async fn example_strategy_skips_place_when_preview_result_is_not_ok() {
    let engine = Arc::new(FakeEngine {
        preview_ok: false,
        ..FakeEngine::new()
    });
    let host = strategy_host(engine.clone());
    host.set_child_env("DESK_STRATEGY_PRICE", "abc");
    host.start(BUILTIN_ROBOT_ID, "tinvest-sandbox-default:tinvest:acc-1")
        .await
        .unwrap();
    wait_for_calls(&engine, "preview").await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let calls = engine.calls.lock().unwrap().clone();
    assert!(calls.iter().any(|(method, _)| method == "preview"));
    assert!(!calls.iter().any(|(method, _)| method == "place"));
    host.stop(BUILTIN_ROBOT_ID).await.unwrap();
}

#[tokio::test]
async fn example_strategy_skips_orders_without_price_or_whitelist() {
    let no_price = Arc::new(FakeEngine::new());
    let host = strategy_host(no_price.clone());
    host.start(BUILTIN_ROBOT_ID, "tinvest-sandbox-default:tinvest:acc-1")
        .await
        .unwrap();
    wait_for_calls(&no_price, "get_status").await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let calls = no_price.calls.lock().unwrap().clone();
    assert!(calls.iter().any(|(method, _)| method == "get_status"));
    assert!(!calls.iter().any(|(method, _)| method == "preview"));
    assert!(!calls.iter().any(|(method, _)| method == "place"));
    host.stop(BUILTIN_ROBOT_ID).await.unwrap();

    let empty = Arc::new(FakeEngine {
        allowed: false,
        ..FakeEngine::new()
    });
    let host = strategy_host(empty.clone());
    host.set_child_env("DESK_STRATEGY_PRICE", "270.00");
    host.start(BUILTIN_ROBOT_ID, "tinvest-sandbox-default:tinvest:acc-1")
        .await
        .unwrap();
    wait_for_calls(&empty, "get_status").await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    let calls = empty.calls.lock().unwrap().clone();
    assert!(!calls.iter().any(|(method, _)| method == "preview"));
    assert!(!calls.iter().any(|(method, _)| method == "place"));
    host.stop(BUILTIN_ROBOT_ID).await.unwrap();
}

fn strategy_script() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../strategies/preview_once.py")
}

#[test]
fn example_strategy_has_no_broker_socket() {
    let script = include_str!("../../../strategies/preview_once.py");
    assert!(!script.contains("tbank.ru"));
    assert!(!script.contains("finam.ru"));
    assert!(!script.contains("TINVEST_SANDBOX_TOKEN"));
    assert!(!script.contains("import socket"));
    assert!(!script.contains("urllib"));
    assert!(script.contains("get_status"));
    assert!(script.contains("preview"));
    assert!(script.contains("dryRun"));
}

#[test]
fn robots_crate_does_not_depend_on_broker_adapters() {
    let manifest = include_str!("../Cargo.toml");
    assert!(!manifest.contains("adapter"));
    assert!(!manifest.contains("tinvest"));
    assert!(!manifest.contains("finam"));
    assert!(!manifest.contains("alor"));
    let sidecar = include_str!("../src/bin/desk-robot.rs");
    assert!(!sidecar.contains("tbank.ru"));
    assert!(!sidecar.contains("finam.ru"));
    assert!(!sidecar.contains("TcpStream"));
    assert!(!sidecar.contains("reqwest"));
}
