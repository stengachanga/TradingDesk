#[allow(dead_code)]
mod mock_alor {
    include!("common/mock_alor.rs");
}
#[allow(dead_code)]
mod mock_finam {
    include!("common/mock_finam.rs");
}

use std::collections::BTreeSet;
use std::sync::Arc;

use desk_adapter_transaq::{MockConnector, TransaqAdapter};
use desk_backend::DeskBackend;
use desk_core::{AccountKey, AccountMode, ConnectionId, ErrorCode};
use mock_alor::start_mock as start_alor;
use mock_finam::start_mock as start_finam;
use serde_json::{json, Value};

fn no_session(
    snapshot: Vec<desk_adapter_tinvest::SandboxOrder>,
    _: Option<&str>,
) -> Vec<desk_adapter_tinvest::SandboxOrder> {
    snapshot
}

fn attach_transaq(b: &DeskBackend, id: &str) -> Value {
    let adapter = Arc::new(
        TransaqAdapter::new(
            ConnectionId::parse(id).unwrap(),
            AccountMode::Sandbox,
            "tx-login",
            "tx-secret-password",
            "127.0.0.1",
            3900,
            None,
        )
        .with_transport(Box::new(MockConnector::new())),
    );
    b.attach_mock_transaq(
        id,
        "tx-login",
        "tx-secret-password",
        "127.0.0.1",
        3900,
        adapter,
    )
    .unwrap()
}

#[test]
fn transaq_connection_respects_os_availability_and_never_leaks_password() {
    let b = DeskBackend::in_memory(false);
    let payload = json!({
        "connectionId": "tx-real",
        "brokerId": "transaq",
        "mode": "sandbox",
        "label": "TRANSAQ",
        "clientId": "tx-login",
        "token": "tx-secret-password",
        "endpoint": "127.0.0.1:3900",
    })
    .to_string();

    if cfg!(windows) {
        let err = b.add_connection(&payload).unwrap_err();
        assert_eq!(err.code, ErrorCode::AdapterUnavailable);
        assert!(err.message.contains("нет DLL"), "{}", err.message);
        let dll = std::env::temp_dir().join("desk-p54-txmlconnector.dll");
        std::fs::write(&dll, b"not-a-real-dll").unwrap();
        let with_dll = json!({
            "connectionId": "tx-real",
            "brokerId": "transaq",
            "mode": "sandbox",
            "label": "TRANSAQ",
            "clientId": "tx-login",
            "token": "tx-secret-password",
            "endpoint": "127.0.0.1:3900",
            "dllPath": dll.to_string_lossy(),
        })
        .to_string();
        let view = b.add_connection(&with_dll).unwrap();
        assert_eq!(view["connection"]["brokerId"], "transaq");
        assert_eq!(view["connection"]["liveEnabled"], false);
        assert_eq!(view["connection"]["tokenConfigured"], true);
        assert!(!b
            .connections_json()
            .to_string()
            .contains("tx-secret-password"));
        let _ = std::fs::remove_file(&dll);
    } else {
        let err = b.add_connection(&payload).unwrap_err();
        assert_eq!(err.code, ErrorCode::AdapterUnavailable);
    }

    let b_mock = DeskBackend::in_memory(false);
    let view = attach_transaq(&b_mock, "tx-mock");
    assert_eq!(view["connection"]["brokerId"], "transaq");
    assert_eq!(view["connection"]["liveEnabled"], false);
    assert!(!b_mock
        .connections_json()
        .to_string()
        .contains("tx-secret-password"));
}

#[tokio::test]
async fn transaq_accounts_portfolio_preview_place_and_cancel_route_through_backend() {
    let b = DeskBackend::in_memory(false);
    attach_transaq(&b, "tx-mock");

    let accounts = b.accounts().await.unwrap();
    let tx_accounts: Vec<&Value> = accounts["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|a| a["brokerId"] == "transaq")
        .collect();
    assert_eq!(tx_accounts.len(), 1);
    assert_eq!(tx_accounts[0]["accountKey"], "tx-mock:transaq:CL01");
    assert_eq!(tx_accounts[0]["liveTrading"], false);

    let key = AccountKey::parse("tx-mock:transaq:CL01").unwrap();
    let portfolio = b.portfolio(Some(&key), None).await.unwrap();
    assert_eq!(portfolio["brokerId"], "transaq");
    assert_eq!(portfolio["accountKey"], "tx-mock:transaq:CL01");

    let preview = b
        .preview(&json!({
            "accountKey": "tx-mock:transaq:CL01",
            "ticker": "SBER",
            "venue": "MOEX",
            "side": "buy",
            "qtyLots": 1,
            "price": "100.00",
        }))
        .await
        .unwrap();
    assert_eq!(preview["ok"], true);
    assert_eq!(preview["dryRun"], true);

    // Live is off by default -> LiveDisabled
    let err = b
        .place(&json!({
            "accountKey": "tx-mock:transaq:CL01",
            "ticker": "SBER",
            "venue": "MOEX",
            "side": "buy",
            "qtyLots": 1,
            "price": "100.00",
        }))
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::LiveDisabled);

    // Enable live on this connection -> place -> list -> cancel
    b.set_connection_live(&json!({ "connectionId": "tx-mock", "liveEnabled": true }).to_string())
        .unwrap();

    let placed = b
        .place(&json!({
            "accountKey": "tx-mock:transaq:CL01",
            "ticker": "SBER",
            "venue": "MOEX",
            "side": "buy",
            "qtyLots": 1,
            "price": "100.00",
        }))
        .await
        .unwrap();
    let order_id = placed["orderId"].as_str().unwrap().to_string();
    assert!(!order_id.is_empty());
    assert_eq!(placed["brokerId"], "transaq");

    let orders = b.orders(Some(&key), None, &no_session).await.unwrap();
    assert!(orders["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|o| o["orderId"] == order_id && o["brokerId"] == "transaq"));

    let cancelled = b
        .cancel(
            &json!({
                "accountKey": "tx-mock:transaq:CL01",
                "orderId": order_id,
            }),
            &|_| {},
            &|_| None,
        )
        .await
        .unwrap();
    assert_eq!(cancelled["ok"], true);
    assert_eq!(cancelled["brokerId"], "transaq");
}

#[tokio::test]
async fn all_accounts_merge_includes_transaq_alongside_finam_and_alor() {
    let alor = start_alor().await;
    let finam = start_finam().await;
    let b = DeskBackend::in_memory(false);

    b.add_connection(
        &json!({
            "connectionId": "alor-dev",
            "brokerId": "alor",
            "mode": "sandbox",
            "token": "alor-refresh-XYZ",
            "endpoint": alor.base_url,
            "authEndpoint": alor.base_url,
        })
        .to_string(),
    )
    .unwrap();
    b.add_connection(
        &json!({
            "connectionId": "finam-demo",
            "brokerId": "finam",
            "mode": "sandbox",
            "token": "finam-secret-XYZ",
            "endpoint": finam.base_url,
        })
        .to_string(),
    )
    .unwrap();
    attach_transaq(&b, "tx-mock");

    let accounts = b.accounts().await.unwrap();
    let brokers: BTreeSet<String> = accounts["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|a| a["brokerId"].as_str().map(str::to_string))
        .collect();
    assert!(brokers.contains("alor"), "{accounts}");
    assert!(brokers.contains("finam"), "{accounts}");
    assert!(brokers.contains("transaq"), "{accounts}");

    let all_portfolio = b.portfolio_all().await.unwrap();
    let p_brokers: BTreeSet<String> = all_portfolio["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|a| a["brokerId"].as_str().map(str::to_string))
        .collect();
    assert!(p_brokers.contains("alor"), "{all_portfolio}");
    assert!(p_brokers.contains("finam"), "{all_portfolio}");
    assert!(p_brokers.contains("transaq"), "{all_portfolio}");

    b.set_connection_live(&json!({"connectionId": "alor-dev", "liveEnabled": true}).to_string())
        .unwrap();
    b.set_connection_live(
        &json!({"connectionId": "finam-demo", "liveEnabled": true, "demoAccountId": "A12345"})
            .to_string(),
    )
    .unwrap();
    b.set_connection_live(&json!({"connectionId": "tx-mock", "liveEnabled": true}).to_string())
        .unwrap();

    b.place(&json!({"ticker": "SBER", "qtyLots": 1, "price": "100.00", "accountKey": "alor-dev:alor:MOEX.D12345"}))
        .await
        .unwrap();
    b.place(&json!({"ticker": "SBER", "qtyLots": 1, "price": "100.00", "accountKey": "finam-demo:finam:A12345"}))
        .await
        .unwrap();
    b.place(&json!({"ticker": "SBER", "qtyLots": 1, "price": "100.00", "accountKey": "tx-mock:transaq:CL01"}))
        .await
        .unwrap();

    let all_orders = b.orders_all(&no_session).await.unwrap();
    let o_brokers: BTreeSet<String> = all_orders["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|a| a["brokerId"].as_str().map(str::to_string))
        .collect();
    assert!(o_brokers.contains("alor"), "{all_orders}");
    assert!(o_brokers.contains("finam"), "{all_orders}");
    assert!(o_brokers.contains("transaq"), "{all_orders}");
}
