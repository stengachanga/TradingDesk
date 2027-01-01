use std::path::Path;

use desk_backend::DeskBackend;
use desk_core::{BrokerId, ErrorCode};
use serde_json::json;

fn env_dll_present(name: &str) -> bool {
    std::env::var(name)
        .ok()
        .map(|path| path.trim().to_string())
        .filter(|path| !path.is_empty())
        .is_some_and(|path| Path::new(&path).is_file())
}

#[test]
fn missing_windows_dll_is_adapter_unavailable_and_other_brokers_stay_available() {
    let b = DeskBackend::in_memory(false);

    let linux = b.broker_catalog_for("linux");
    for broker in [BrokerId::Transaq, BrokerId::Quik] {
        let row = linux.iter().find(|item| item.broker_id == broker).unwrap();
        assert!(!row.available);
        assert_eq!(row.reason, Some("недоступен на этой ОС"));
    }
    for broker in [BrokerId::TInvest, BrokerId::Finam, BrokerId::Alor] {
        let row = linux.iter().find(|item| item.broker_id == broker).unwrap();
        assert!(row.available, "{broker:?}");
        assert_eq!(row.reason, None);
    }

    let windows = b.broker_catalog_for("windows");
    let transaq = windows
        .iter()
        .find(|item| item.broker_id == BrokerId::Transaq)
        .unwrap();
    let quik = windows
        .iter()
        .find(|item| item.broker_id == BrokerId::Quik)
        .unwrap();
    if env_dll_present(desk_adapter_transaq::DLL_ENV) {
        assert!(transaq.available);
    } else {
        assert!(!transaq.available);
        assert_eq!(transaq.reason, Some("нет DLL"));
    }
    if env_dll_present(desk_adapter_quik::DLL_ENV) {
        assert!(quik.available);
    } else {
        assert!(!quik.available);
        assert_eq!(quik.reason, Some("нет DLL"));
    }
    for broker in [BrokerId::TInvest, BrokerId::Finam, BrokerId::Alor] {
        let row = windows
            .iter()
            .find(|item| item.broker_id == broker)
            .unwrap();
        assert!(row.available, "{broker:?}");
    }

    let notice = b.adapter_notice();
    if cfg!(windows) {
        if !env_dll_present(desk_adapter_transaq::DLL_ENV)
            || !env_dll_present(desk_adapter_quik::DLL_ENV)
        {
            let text = notice.expect("Windows без DLL показывает отказ в статусе");
            assert!(text.contains("AdapterUnavailable"), "{text}");
            assert!(text.contains("нет DLL"), "{text}");
        }
    } else {
        let text = notice.expect("сборка без Windows DLL показывает отказ в статусе");
        assert!(text.contains("AdapterUnavailable"), "{text}");
        assert!(text.contains("недоступен на этой ОС"), "{text}");
    }

    let before = b.connections_json();
    for broker in ["transaq", "quik"] {
        let err = b
            .add_connection(
                &json!({
                    "connectionId": format!("{broker}-missing"),
                    "brokerId": broker,
                    "mode": "sandbox",
                    "clientId": "login",
                    "token": "secret",
                    "endpoint": if broker == "transaq" { "127.0.0.1:3900" } else { "C:\\QUIK" },
                })
                .to_string(),
            )
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::AdapterUnavailable, "{broker}");
    }
    assert_eq!(
        b.connections_json()["items"].as_array().unwrap().len(),
        before["items"].as_array().unwrap().len()
    );

    b.add_connection(
        &json!({
            "connectionId": "tinvest-other",
            "brokerId": "tinvest",
            "mode": "sandbox",
            "token": "t.secret-token-p54",
        })
        .to_string(),
    )
    .unwrap();
    let catalog = b.brokers_json();
    let tinvest = catalog["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["brokerId"] == "tinvest")
        .unwrap();
    assert_eq!(tinvest["available"], true);
}
