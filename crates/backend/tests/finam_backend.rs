mod mock_finam {
    include!("common/mock_finam.rs");
}

use desk_backend::DeskBackend;
use desk_core::ErrorCode;
use mock_finam::start_mock;
use serde_json::{json, Value};

fn no_session(
    snapshot: Vec<desk_adapter_tinvest::SandboxOrder>,
    _: Option<&str>,
) -> Vec<desk_adapter_tinvest::SandboxOrder> {
    snapshot
}

fn add_finam(b: &DeskBackend, id: &str, base: &str) -> Value {
    b.add_connection(
        &json!({
            "connectionId": id,
            "brokerId": "finam",
            "mode": "sandbox",
            "label": "Финам демо",
            "token": "finam-secret-XYZ",
            "endpoint": base,
        })
        .to_string(),
    )
    .unwrap()
}

#[test]
fn finam_connection_is_accepted_without_token_in_response_or_metadata() {
    let b = DeskBackend::in_memory(false);
    let view = add_finam(&b, "finam-demo", "http://127.0.0.1:9");
    assert_eq!(view["connection"]["brokerId"], "finam");
    assert_eq!(view["connection"]["liveEnabled"], false);
    assert_eq!(view["connection"]["tokenConfigured"], true);
    let text = b.connections_json().to_string();
    assert!(!text.contains("finam-secret-XYZ"));
    let err = b
        .add_connection(
            &json!({"connectionId": "alor-1", "brokerId": "alor", "token": "x"}).to_string(),
        )
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument);
    let err = b
        .add_connection(
            &json!({"connectionId": "f2", "brokerId": "finam", "endpoint": "http://evil.example"})
                .to_string(),
        )
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument);
}

#[tokio::test]
async fn accounts_include_finam_accounts_with_account_keys() {
    let mock = start_mock().await;
    let b = DeskBackend::in_memory(false);
    add_finam(&b, "finam-demo", &mock.base_url);
    let accounts = b.accounts().await.unwrap();
    let items = accounts["items"].as_array().unwrap();
    let finam: Vec<&Value> = items.iter().filter(|a| a["brokerId"] == "finam").collect();
    assert_eq!(finam.len(), 2);
    assert_eq!(finam[0]["accountKey"], "finam-demo:finam:A12345");
    assert_eq!(finam[0]["liveTrading"], false);
}

#[tokio::test]
async fn finam_outage_does_not_hide_other_connections() {
    let b = DeskBackend::in_memory(false);
    add_finam(&b, "finam-down", "http://127.0.0.1:9");
    let accounts = b.accounts().await.unwrap();
    let errors = accounts["errors"].as_array().unwrap();
    assert!(errors.iter().any(|e| e["connectionId"] == "finam-down"));
    // Default T-Invest connection is still reported (its own token error is isolated too).
    assert!(accounts["items"].is_array());
    let all = b.portfolio_all().await.unwrap();
    assert_eq!(all["scope"], "all");
    assert!(all["errors"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["connectionId"] == "finam-down"));
}

#[tokio::test]
async fn portfolio_preview_and_rules_come_from_finam() {
    let mock = start_mock().await;
    let b = DeskBackend::in_memory(false);
    add_finam(&b, "finam-demo", &mock.base_url);
    b.accounts().await.unwrap();
    let key = desk_core::AccountKey::parse("finam-demo:finam:A12345").unwrap();
    let portfolio = b.portfolio(Some(&key), None).await.unwrap();
    assert_eq!(portfolio["brokerId"], "finam");
    assert_eq!(portfolio["valuation"], "150000.50");
    assert_eq!(portfolio["positions"][0]["venue"], "MOEX");

    let preview = b
        .preview(&json!({"ticker": "GAZP", "qtyLots": 1, "price": "150.05", "accountKey": "finam-demo:finam:A12345"}))
        .await
        .unwrap();
    assert_eq!(preview["brokerId"], "finam");
    assert_eq!(preview["lot"], 1, "Finam lot, not T-Invest lot");
    assert_eq!(preview["priceStep"], "0.05");
    assert_eq!(preview["canonicalKey"], "isin:RU0007661625@MOEX");
    assert_eq!(preview["brokerSymbol"], "GAZP@MISX");
    assert_eq!(preview["dryRun"], true);

    let bad_step = b
        .preview(&json!({"ticker": "GAZP", "qtyLots": 1, "price": "150.03", "accountKey": "finam-demo:finam:A12345"}))
        .await
        .unwrap();
    assert_eq!(bad_step["ok"], false);
}

#[tokio::test]
async fn c1_guards_apply_to_finam_place_and_cancel() {
    let mock = start_mock().await;
    let b = DeskBackend::in_memory(false);
    add_finam(&b, "finam-demo", &mock.base_url);
    b.accounts().await.unwrap();

    let err = b
        .place(&json!({"ticker": "SBER", "qtyLots": 1, "price": "273.97"}))
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument);

    // Live opt-in is off by default for the new Finam connection.
    let err = b
        .place(&json!({"ticker": "SBER", "qtyLots": 1, "price": "273.97", "accountKey": "finam-demo:finam:A12345"}))
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::LiveDisabled);
    assert!(mock.state().placed.is_empty());

    b.set_connection_live(&json!({"connectionId": "finam-demo", "liveEnabled": true}).to_string())
        .unwrap();
    let err = b
        .place(&json!({
            "ticker": "SBER", "qtyLots": 1, "price": "273.97",
            "accountKey": "finam-demo:finam:A12345",
            "previewAccountKey": "tinvest-sandbox-default:tinvest:A12345"
        }))
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::AccountMismatch);

    let placed = b
        .place(&json!({
            "ticker": "SBER", "qtyLots": 2, "price": "273.97",
            "accountKey": "finam-demo:finam:A12345",
            "previewAccountKey": "finam-demo:finam:A12345",
            "previewBrokerId": "finam",
            "previewMode": "sandbox"
        }))
        .await
        .unwrap();
    assert_eq!(placed["orderId"], "F1");
    assert_eq!(placed["brokerId"], "finam");
    assert_eq!(mock.state().placed[0]["quantity"]["value"], "20");

    let orders = b
        .orders(
            Some(&desk_core::AccountKey::parse("finam-demo:finam:A12345").unwrap()),
            None,
            &no_session,
        )
        .await
        .unwrap();
    assert_eq!(orders["items"][0]["brokerId"], "finam");
    assert_eq!(orders["items"][0]["status"], "new");

    let err = b
        .cancel(&json!({"orderId": "F1"}), &|_| {}, &|_| None)
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument);

    let cancelled = b
        .cancel(
            &json!({"orderId": "F1", "accountKey": "finam-demo:finam:A12345"}),
            &|_| {},
            &|_| None,
        )
        .await
        .unwrap();
    assert_eq!(cancelled["ok"], true);

    let orders = b
        .orders(
            Some(&desk_core::AccountKey::parse("finam-demo:finam:A12345").unwrap()),
            None,
            &no_session,
        )
        .await
        .unwrap();
    let row = orders["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["orderId"] == "F1")
        .unwrap();
    assert_eq!(row["status"], "cancelled");

    let all = b.orders_all(&no_session).await.unwrap();
    assert!(all["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|o| o["brokerId"] == "finam"));
}
