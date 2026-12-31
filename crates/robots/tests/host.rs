use std::sync::{Arc, Mutex};
use std::time::Duration;

use desk_core::{ApiError, ErrorCode};
use desk_robots::{EngineBridge, EngineFuture, RobotHost, RobotSession, BUILTIN_ROBOT_ID};
use serde_json::{json, Value};

struct FakeEngine {
    calls: Mutex<Vec<String>>,
}

impl EngineBridge for FakeEngine {
    fn call(&self, session: RobotSession, method: String, params: Value) -> EngineFuture {
        self.calls.lock().unwrap().push(method.clone());
        Box::pin(async move {
            if method == "get_status" {
                Ok(json!({
                    "accountKey": session.account_key,
                    "robotEnabled": session.robot_enabled,
                    "liveTrading": false,
                    "allowedTickers": [{ "ticker": "SBER", "venue": "MOEX" }],
                    "maxQtyLots": 1,
                }))
            } else if method == "preview" {
                Ok(json!({
                    "ticker": params.get("ticker"),
                    "dryRun": true,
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
    host.bind_engine(Arc::new(FakeEngine {
        calls: Mutex::new(Vec::new()),
    }));
    host.set_bin(robot_bin());
    host
}

fn robot_bin() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_BIN_EXE_desk-robot"))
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
    let host = Arc::new(RobotHost::new());
    let engine = Arc::new(FakeEngine {
        calls: Mutex::new(Vec::new()),
    });
    host.bind_engine(engine.clone());
    host.set_bin(strategy_script());
    host.set_child_env("DESK_STRATEGY_PRICE", "270.00");
    let started = host
        .start(BUILTIN_ROBOT_ID, "tinvest-sandbox-default:tinvest:acc-1")
        .await
        .unwrap();
    assert_eq!(started["status"], "running");
    tokio::time::sleep(Duration::from_millis(800)).await;
    let calls = engine.calls.lock().unwrap().clone();
    assert!(calls.iter().any(|method| method == "get_status"));
    assert!(calls.iter().any(|method| method == "preview"));
    assert!(calls.iter().any(|method| method == "place"));
    assert!(!calls.iter().any(|method| method == "broker_socket"));
    let stopped = host.stop(BUILTIN_ROBOT_ID).await.unwrap();
    assert_eq!(stopped["status"], "stopped");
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
