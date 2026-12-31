mod mock_finam {
    include!("common/mock_finam.rs");
}

use std::sync::Arc;
use std::time::Duration;

use desk_backend::DeskBackend;
use desk_core::ErrorCode;
use mock_finam::start_mock;
use serde_json::json;

const ACCOUNT: &str = "tinvest-sandbox-default:tinvest:acc-1";

fn ready_backend() -> Arc<DeskBackend> {
    ensure_robot_bin();
    let backend = Arc::new(DeskBackend::in_memory(false));
    backend.bind_robot_engine();
    backend
}

fn ensure_robot_bin() {
    if desk_robots::resolve_robot_bin().is_ok() {
        return;
    }
    let status = std::process::Command::new("cargo")
        .args([
            "build",
            "-p",
            "desk-robots",
            "--bin",
            "desk-robot",
            "--locked",
        ])
        .status()
        .expect("cargo");
    assert!(status.success(), "desk-robot must build");
}

#[tokio::test]
async fn robot_list_starts_stopped_without_a_token() {
    let backend = ready_backend();
    let list = backend.robots_json();
    assert_eq!(list["items"][0]["id"], "sidecar");
    assert_eq!(list["items"][0]["name"], "Сайдкар");
    assert_eq!(list["items"][0]["status"], "stopped");
    assert_eq!(list["items"][0]["robotEnabled"], false);
    assert_eq!(list["items"][0]["maxQtyLots"], 1);
    assert_eq!(list["items"][0]["allowedTickers"], json!([]));
    assert!(list["items"][0]["accountKey"].is_null());
    let text = list.to_string();
    assert!(!text.to_ascii_lowercase().contains("token"));
}

#[tokio::test]
async fn robot_live_place_and_cancel_are_dry_run_required() {
    let backend = ready_backend();
    let session = desk_robots::RobotSession {
        robot_id: "sidecar".into(),
        account_key: ACCOUNT.into(),
        robot_enabled: false,
    };
    let place = backend
        .robot_engine_call(
            &session,
            "place",
            json!({
                "ticker": "SBER",
                "qtyLots": 1,
                "price": "270.00",
                "dryRun": false,
                "accountKey": ACCOUNT,
            }),
        )
        .await
        .unwrap_err();
    assert_eq!(place.code, ErrorCode::DryRunRequired);

    let cancel = backend
        .robot_engine_call(
            &session,
            "cancel",
            json!({ "orderId": "1", "dryRun": false }),
        )
        .await
        .unwrap_err();
    assert_eq!(cancel.code, ErrorCode::DryRunRequired);

    let foreign = backend
        .robot_engine_call(
            &session,
            "preview",
            json!({
                "ticker": "SBER",
                "qtyLots": 1,
                "price": "270.00",
                "accountKey": "tinvest-sandbox-default:tinvest:other",
            }),
        )
        .await
        .unwrap_err();
    assert_eq!(foreign.code, ErrorCode::AccountMismatch);

    let unknown = backend
        .robot_engine_call(&session, "broker_socket", json!({}))
        .await
        .unwrap_err();
    assert_eq!(unknown.code, ErrorCode::InvalidArgument);
}

#[tokio::test]
async fn sidecar_start_stop_and_crash_do_not_need_live() {
    let backend = ready_backend();
    let started = backend
        .start_robot(&json!({ "robotId": "sidecar", "accountKey": ACCOUNT }).to_string())
        .await
        .expect("sidecar binary must be built with the workspace");
    assert_eq!(started["status"], "running");
    assert_eq!(started["accountKey"], ACCOUNT);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(backend.robots_json()["items"][0]["status"], "running");

    let stopped = backend
        .stop_robot(&json!({ "robotId": "sidecar" }).to_string())
        .await
        .unwrap();
    assert_eq!(stopped["status"], "stopped");

    backend.robots.set_child_env("DESK_ROBOT_MODE", "crash");
    let crash = backend
        .start_robot(&json!({ "accountKey": ACCOUNT }).to_string())
        .await
        .unwrap_err();
    assert_eq!(crash.code, ErrorCode::Unavailable);
    assert_eq!(backend.robots_json()["items"][0]["status"], "stopped");
    // The backend is still usable after the sidecar exits.
    assert_eq!(backend.robots_json()["items"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn robot_order_outside_whitelist_or_over_max_qty_is_rejected() {
    let backend = ready_backend();
    let session = desk_robots::RobotSession {
        robot_id: "sidecar".into(),
        account_key: ACCOUNT.into(),
        robot_enabled: false,
    };
    let outside = backend
        .robot_engine_call(
            &session,
            "preview",
            json!({
                "ticker": "SBER",
                "venue": "MOEX",
                "qtyLots": 1,
                "price": "270.00",
                "accountKey": ACCOUNT,
            }),
        )
        .await
        .unwrap_err();
    assert_eq!(outside.code, ErrorCode::Rejected);

    backend
        .configure_robot(
            &json!({
                "robotId": "sidecar",
                "allowedTickers": [{ "ticker": "sber", "venue": "moex" }],
                "maxQtyLots": 1,
                "robotEnabled": false,
            })
            .to_string(),
        )
        .unwrap();

    let too_big = backend
        .robot_engine_call(
            &session,
            "place",
            json!({
                "ticker": "SBER",
                "venue": "MOEX",
                "qtyLots": 2,
                "price": "270.00",
                "dryRun": true,
                "accountKey": ACCOUNT,
            }),
        )
        .await
        .unwrap_err();
    assert_eq!(too_big.code, ErrorCode::Rejected);

    let other = backend
        .robot_engine_call(
            &session,
            "preview",
            json!({
                "ticker": "GAZP",
                "venue": "MOEX",
                "qtyLots": 1,
                "price": "150.00",
                "accountKey": ACCOUNT,
            }),
        )
        .await
        .unwrap_err();
    assert_eq!(other.code, ErrorCode::Rejected);

    let dry_outside = backend
        .robot_engine_call(
            &session,
            "place",
            json!({
                "ticker": "GAZP",
                "venue": "MOEX",
                "qtyLots": 1,
                "price": "150.00",
                "dryRun": true,
                "accountKey": ACCOUNT,
            }),
        )
        .await
        .unwrap_err();
    assert_eq!(dry_outside.code, ErrorCode::Rejected);

    let missing_venue = backend
        .robot_engine_call(
            &session,
            "preview",
            json!({
                "ticker": "SBER",
                "qtyLots": 1,
                "price": "270.00",
                "accountKey": ACCOUNT,
            }),
        )
        .await
        .unwrap_err();
    assert_eq!(missing_venue.code, ErrorCode::InvalidArgument);

    let string_qty = backend
        .robot_engine_call(
            &session,
            "preview",
            json!({
                "ticker": "SBER",
                "venue": "TQBR",
                "qtyLots": "1",
                "price": "270.00",
                "accountKey": ACCOUNT,
            }),
        )
        .await;
    match string_qty {
        Ok(value) => assert_eq!(value["dryRun"], true),
        Err(err) => assert_eq!(err.code, ErrorCode::Unauthenticated),
    }

    let listed = backend.robots_json();
    assert_eq!(listed["items"][0]["allowedTickers"][0]["ticker"], "SBER");
    assert_eq!(listed["items"][0]["allowedTickers"][0]["venue"], "MOEX");
    assert!(!listed.to_string().to_ascii_lowercase().contains("token"));
}

#[tokio::test]
async fn robot_config_rejects_the_whole_request_and_keeps_the_previous_list() {
    let backend = ready_backend();
    backend
        .configure_robot(
            &json!({
                "robotId": "sidecar",
                "allowedTickers": [{ "ticker": "SBER", "venue": "MOEX" }],
                "maxQtyLots": 1,
                "maxLoss": "100.00",
            })
            .to_string(),
        )
        .unwrap();
    let err = backend
        .configure_robot(
            &json!({
                "robotId": "sidecar",
                "allowedTickers": [{ "ticker": "GAZP", "venue": "MOEX" }],
                "maxQtyLots": "oops",
            })
            .to_string(),
        )
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument);
    let listed = backend.robots_json();
    assert_eq!(listed["items"][0]["allowedTickers"][0]["ticker"], "SBER");
    assert_eq!(listed["items"][0]["maxLoss"], "100.00");

    let bad_loss = backend
        .configure_robot(&json!({ "robotId": "sidecar", "maxLoss": -5 }).to_string())
        .unwrap_err();
    assert_eq!(bad_loss.code, ErrorCode::InvalidArgument);
    assert_eq!(backend.robots_json()["items"][0]["maxLoss"], "100.00");

    let zero = backend
        .configure_robot(&json!({ "robotId": "sidecar", "maxQtyLots": 0 }).to_string())
        .unwrap_err();
    assert_eq!(zero.code, ErrorCode::InvalidArgument);
    assert_eq!(backend.robots_json()["items"][0]["maxQtyLots"], 1);
}

#[tokio::test]
async fn enabled_robot_live_place_still_needs_account_live() {
    let backend = ready_backend();
    backend
        .configure_robot(
            &json!({
                "robotId": "sidecar",
                "allowedTickers": [{ "ticker": "SBER", "venue": "MISX" }],
                "maxQtyLots": 1,
                "robotEnabled": true,
            })
            .to_string(),
        )
        .unwrap();
    assert_eq!(
        backend.robots_json()["items"][0]["allowedTickers"][0]["venue"],
        "MOEX"
    );
    let session = desk_robots::RobotSession {
        robot_id: "sidecar".into(),
        account_key: ACCOUNT.into(),
        robot_enabled: true,
    };
    let err = backend
        .robot_engine_call(
            &session,
            "place",
            json!({
                "ticker": "SBER",
                "venue": "MOEX",
                "qtyLots": 1,
                "price": "270.00",
                "dryRun": false,
                "accountKey": ACCOUNT,
            }),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::LiveDisabled);
}

#[tokio::test]
async fn max_loss_stops_robot_and_cancels_orders_dry_run_when_live_is_off() {
    let backend = ready_backend();
    backend
        .configure_robot(
            &json!({
                "robotId": "sidecar",
                "maxLoss": "100.00",
                "robotEnabled": true,
            })
            .to_string(),
        )
        .unwrap();
    backend
        .start_robot(&json!({ "accountKey": ACCOUNT }).to_string())
        .await
        .unwrap();
    backend.robots.remember_order("sidecar", "ord-1");
    let unavailable = backend.robots_snapshot().await;
    assert_eq!(unavailable["items"][0]["status"], "running");
    assert_eq!(unavailable["items"][0]["lossCheck"], "unavailable");

    let killed = backend.kill_robots().await.unwrap();
    assert_eq!(killed["items"][0]["status"], "stopped");
    assert_eq!(killed["items"][0]["dryRun"], true);
    assert_eq!(killed["items"][0]["cancelDryRun"][0], "ord-1");
    assert_eq!(killed["items"][0]["cancelled"], json!([]));
    assert_eq!(
        backend.robots.pending_orders("sidecar"),
        vec!["ord-1".to_string()]
    );
    assert!(!killed.to_string().to_ascii_lowercase().contains("token"));
}

#[tokio::test]
async fn max_loss_trips_from_position_expected_yield() {
    let mock = start_mock().await;
    mock.state().losing = true;
    let backend = ready_backend();
    backend
        .add_connection(
            &json!({
                "connectionId": "finam-demo",
                "brokerId": "finam",
                "mode": "sandbox",
                "label": "Финам демо",
                "token": "finam-secret-XYZ",
                "endpoint": mock.base_url,
            })
            .to_string(),
        )
        .unwrap();
    backend.accounts().await.unwrap();
    backend
        .configure_robot(
            &json!({
                "robotId": "sidecar",
                "maxLoss": "100.00",
                "robotEnabled": true,
            })
            .to_string(),
        )
        .unwrap();
    backend
        .start_robot(&json!({ "accountKey": "finam-demo:finam:A12345" }).to_string())
        .await
        .unwrap();
    let listed = backend.robots_snapshot().await;
    assert_eq!(listed["items"][0]["status"], "stopped");
    assert_eq!(listed["items"][0]["robotEnabled"], false);
    assert_eq!(listed["items"][0]["lossCheck"], "ok");
    assert!(!listed.to_string().contains("finam-secret-XYZ"));
}

#[tokio::test]
async fn max_loss_empty_account_is_zero_not_unavailable() {
    let mock = start_mock().await;
    mock.state().empty_positions = true;
    let backend = ready_backend();
    backend
        .add_connection(
            &json!({
                "connectionId": "finam-demo",
                "brokerId": "finam",
                "mode": "sandbox",
                "label": "Финам демо",
                "token": "finam-secret-XYZ",
                "endpoint": mock.base_url,
            })
            .to_string(),
        )
        .unwrap();
    backend.accounts().await.unwrap();
    backend
        .configure_robot(
            &json!({
                "robotId": "sidecar",
                "maxLoss": "0.01",
                "robotEnabled": true,
            })
            .to_string(),
        )
        .unwrap();
    backend
        .start_robot(&json!({ "accountKey": "finam-demo:finam:A12345" }).to_string())
        .await
        .unwrap();
    let listed = backend.robots_snapshot().await;
    assert_eq!(listed["items"][0]["status"], "running");
    assert_eq!(listed["items"][0]["lossCheck"], "ok");
}

#[tokio::test]
async fn max_loss_trips_from_prices_when_expected_yield_is_missing() {
    let mock = start_mock().await;
    mock.state().missing_pnl = true;
    mock.state().losing = true;
    let backend = ready_backend();
    backend
        .add_connection(
            &json!({
                "connectionId": "finam-demo",
                "brokerId": "finam",
                "mode": "sandbox",
                "label": "Финам демо",
                "token": "finam-secret-XYZ",
                "endpoint": mock.base_url,
            })
            .to_string(),
        )
        .unwrap();
    backend.accounts().await.unwrap();
    backend
        .configure_robot(
            &json!({
                "robotId": "sidecar",
                "maxLoss": "100.00",
                "robotEnabled": true,
            })
            .to_string(),
        )
        .unwrap();
    backend
        .start_robot(&json!({ "accountKey": "finam-demo:finam:A12345" }).to_string())
        .await
        .unwrap();
    let listed = backend.robots_snapshot().await;
    assert_eq!(listed["items"][0]["status"], "stopped");
    assert_eq!(listed["items"][0]["robotEnabled"], false);
    assert_eq!(listed["items"][0]["lossCheck"], "ok");
    assert!(!listed.to_string().contains("finam-secret-XYZ"));
}

#[tokio::test]
async fn robot_log_is_empty_until_start_and_hides_secrets() {
    let backend = ready_backend();
    assert_eq!(backend.robot_log_json()["items"], json!([]));
    backend
        .start_robot(&json!({ "accountKey": ACCOUNT }).to_string())
        .await
        .unwrap();
    let session = desk_robots::RobotSession {
        robot_id: "sidecar".into(),
        account_key: ACCOUNT.into(),
        robot_enabled: false,
    };
    let _ = backend
        .robot_engine_call(
            &session,
            "preview",
            json!({
                "ticker": "GAZP",
                "venue": "MOEX",
                "qtyLots": 1,
                "price": "150.00",
                "accountKey": ACCOUNT,
            }),
        )
        .await;
    let _ = backend
        .robot_engine_call(
            &session,
            "preview",
            json!({
                "ticker": "GAZP@MISX",
                "venue": "MOEX",
                "qtyLots": 1,
                "price": "150.00",
                "accountKey": ACCOUNT,
            }),
        )
        .await;
    backend
        .stop_robot(&json!({ "robotId": "sidecar" }).to_string())
        .await
        .unwrap();
    backend
        .robots
        .log_event("sidecar", "reject", "token leaked");
    let log = backend.robot_log_json();
    let text = log.to_string();
    assert!(text.contains("\"kind\":\"start\""));
    assert!(text.contains("\"kind\":\"reject\""));
    assert!(text.contains("\"kind\":\"stop\""));
    assert!(!text.to_ascii_lowercase().contains("token"));
    assert!(!text.contains("finam-secret"));
    let reject = log["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["kind"] == "reject" && item["ticker"] == "GAZP")
        .expect("whitelist reject");
    assert_eq!(reject["method"], "preview");
    assert_eq!(reject["code"], "Rejected");
    assert_eq!(reject["qtyLots"], 1);
    let finam_reject = log["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["ticker"] == "GAZP@MISX")
        .expect("finam ticker in log");
    assert_eq!(finam_reject["kind"], "reject");
    assert_eq!(finam_reject["code"], "Rejected");
    assert!(reject["at"].as_str().unwrap().ends_with('Z'));
    let stop = log["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["kind"] == "stop")
        .expect("stop");
    assert_eq!(stop["reason"], "manual");
}

#[tokio::test]
async fn robot_log_skips_repeat_stop_and_records_cancel_and_crash() {
    let backend = ready_backend();
    backend
        .configure_robot(
            &json!({
                "robotId": "sidecar",
                "allowedTickers": [{ "ticker": "SBER", "venue": "MOEX" }],
                "maxQtyLots": 1,
            })
            .to_string(),
        )
        .unwrap();
    backend
        .start_robot(&json!({ "accountKey": ACCOUNT }).to_string())
        .await
        .unwrap();
    let again = backend
        .start_robot(&json!({ "accountKey": ACCOUNT }).to_string())
        .await
        .unwrap_err();
    assert_eq!(again.code, ErrorCode::Rejected);

    let session = desk_robots::RobotSession {
        robot_id: "sidecar".into(),
        account_key: ACCOUNT.into(),
        robot_enabled: false,
    };
    let over = backend
        .robot_engine_call(
            &session,
            "place",
            json!({
                "ticker": "SBER",
                "venue": "MOEX",
                "qtyLots": 5,
                "price": "270.00",
                "accountKey": ACCOUNT,
            }),
        )
        .await
        .unwrap_err();
    assert_eq!(over.code, ErrorCode::Rejected);
    let live = backend
        .robot_engine_call(
            &session,
            "place",
            json!({
                "ticker": "SBER",
                "venue": "MOEX",
                "qtyLots": 1,
                "price": "270.00",
                "dryRun": false,
                "accountKey": ACCOUNT,
            }),
        )
        .await
        .unwrap_err();
    assert_eq!(live.code, ErrorCode::DryRunRequired);
    backend
        .robot_engine_call(
            &session,
            "cancel",
            json!({ "orderId": "dry-1", "accountKey": ACCOUNT }),
        )
        .await
        .unwrap();

    backend
        .stop_robot(&json!({ "robotId": "sidecar" }).to_string())
        .await
        .unwrap();
    backend
        .stop_robot(&json!({ "robotId": "sidecar" }).to_string())
        .await
        .unwrap();
    backend.kill_robots().await.unwrap();

    let log = backend.robot_log_json();
    let items = log["items"].as_array().unwrap();
    let stops: Vec<_> = items.iter().filter(|item| item["kind"] == "stop").collect();
    assert_eq!(stops.len(), 1);
    assert_eq!(stops[0]["reason"], "manual");
    let start_reject = items
        .iter()
        .find(|item| item["kind"] == "reject" && item["method"] == "start")
        .expect("repeat start");
    assert_eq!(start_reject["code"], "Rejected");
    assert_eq!(start_reject["reason"], "alreadyRunning");
    let qty_reject = items
        .iter()
        .find(|item| item["code"] == "Rejected" && item["method"] == "place")
        .expect("qty reject");
    assert_eq!(qty_reject["qtyLots"], 5);
    let dry = items
        .iter()
        .find(|item| item["code"] == "DryRunRequired")
        .expect("dry run");
    assert_eq!(dry["method"], "place");
    assert_eq!(dry["dryRun"], false);
    let cancel = items
        .iter()
        .find(|item| item["kind"] == "cancel")
        .expect("cancel");
    assert_eq!(cancel["method"], "cancel");
    assert_eq!(cancel["dryRun"], true);
    assert!(!log.to_string().to_ascii_lowercase().contains("token"));

    backend
        .robots
        .set_child_env("DESK_ROBOT_MODE", "crash-after-ready");
    backend
        .start_robot(&json!({ "accountKey": ACCOUNT }).to_string())
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert_eq!(backend.robots_json()["items"][0]["status"], "stopped");
    let after = backend.robot_log_json();
    let crash = after["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["reason"] == "crash")
        .expect("crash");
    assert_eq!(crash["kind"], "stop");
}

#[tokio::test]
async fn start_without_account_key_is_rejected() {
    let backend = ready_backend();
    let err = backend.start_robot("{}").await.unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument);
}
