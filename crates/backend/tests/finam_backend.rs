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
            &json!({"connectionId": "bcs-1", "brokerId": "bcs", "token": "x"}).to_string(),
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

    let enable = json!({"connectionId": "finam-demo", "liveEnabled": true});
    let err = b.set_connection_live(&enable.to_string()).unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument);
    let enable =
        json!({"connectionId": "finam-demo", "liveEnabled": true, "demoAccountId": "A12345"});
    b.set_connection_live(&enable.to_string()).unwrap();

    // The token also covers A777: live must not reach it.
    let other = json!({"ticker": "SBER", "qtyLots": 1, "price": "273.97", "accountKey": "finam-demo:finam:A777"});
    assert_eq!(
        b.place(&other).await.unwrap_err().code,
        ErrorCode::LiveDisabled
    );
    let cancel = json!({"orderId": "F1", "accountKey": "finam-demo:finam:A777"});
    let err = b.cancel(&cancel, &|_| {}, &|_| None).await.unwrap_err();
    assert_eq!(err.code, ErrorCode::LiveDisabled);
    assert!(mock.state().placed.is_empty());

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

#[tokio::test]
async fn colon_finam_account_id_routes_through_backend() {
    // v2.0.1: Finam account ids such as TRQD05:123456 must load end-to-end.
    let mock = start_mock().await;
    mock.state().colon_account = true;
    let b = DeskBackend::in_memory(false);
    add_finam(&b, "finam-demo", &mock.base_url);
    let accounts = b.accounts().await.unwrap();
    assert!(
        accounts["errors"]
            .as_array()
            .map(|e| e.iter().all(|x| x["brokerId"] != "finam"))
            .unwrap_or(true),
        "{accounts}"
    );
    let finam: Vec<&Value> = accounts["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|a| a["brokerId"] == "finam")
        .collect();
    assert_eq!(finam.len(), 3);
    assert!(finam
        .iter()
        .any(|a| a["accountKey"] == "finam-demo:finam:TRQD05:123456"));

    let key = desk_core::AccountKey::parse("finam-demo:finam:TRQD05:123456").unwrap();
    assert_eq!(key.account_id(), "TRQD05:123456");
    let portfolio = b.portfolio(Some(&key), None).await.unwrap();
    assert_eq!(portfolio["brokerId"], "finam");
    assert_eq!(portfolio["accountKey"], "finam-demo:finam:TRQD05:123456");
    let orders = b.orders(Some(&key), None, &no_session).await.unwrap();
    assert_eq!(orders["accountKey"], "finam-demo:finam:TRQD05:123456");

    let all = b.portfolio_all().await.unwrap();
    assert!(
        all["errors"]
            .as_array()
            .map(|e| e.iter().all(|x| x["brokerId"] != "finam"))
            .unwrap_or(true),
        "{all}"
    );

    let sync = b
        .analytics_sync(r#"{"accountKey":"finam-demo:finam:TRQD05:123456"}"#)
        .await
        .unwrap();
    assert!(
        sync["errors"]
            .as_array()
            .map(|e| e.iter().all(|x| x["brokerId"] != "finam"))
            .unwrap_or(true),
        "{sync}"
    );
    let synced = sync["accounts"].as_array().cloned().unwrap_or_default();
    assert!(
        synced
            .iter()
            .any(|a| a["accountKey"] == "finam-demo:finam:TRQD05:123456"),
        "{sync}"
    );
}

#[test]
fn finam_env_token_is_reported_as_env_source() {
    // v2.0.1: a Finam connection without a stored token but with FINAM_API_TOKEN
    // in the environment must report tokenConfigured/tokenSource like token_for.
    let b = DeskBackend::in_memory(false);
    b.add_connection(
        &json!({"connectionId": "finam-env", "brokerId": "finam", "mode": "sandbox", "label": "Финам"})
            .to_string(),
    )
    .unwrap();
    let list = b.connections_json();
    let item = list["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["connectionId"] == "finam-env")
        .unwrap()
        .clone();
    let env_present = std::env::var("FINAM_API_TOKEN")
        .map(|v| !v.trim().is_empty())
        .unwrap_or(false);
    if env_present {
        assert_eq!(item["tokenConfigured"], true, "{item}");
        assert_eq!(item["tokenSource"], "env", "{item}");
        assert_eq!(item["status"], "ok", "{item}");
    } else {
        assert_eq!(item["tokenConfigured"], false, "{item}");
        assert_eq!(item["status"], "noToken", "{item}");
    }
}

#[tokio::test]
async fn finam_preview_accepts_decimal_price_when_finam_omits_price_step() {
    let mock = start_mock().await;
    mock.state().missing_price_step = true;
    let b = DeskBackend::in_memory(false);
    add_finam(&b, "finam-demo", &mock.base_url);
    b.accounts().await.unwrap();

    let preview = b
        .preview(&json!({"ticker": "SBER", "qtyLots": 1, "price": "250.66", "accountKey": "finam-demo:finam:A12345"}))
        .await
        .unwrap();
    assert_eq!(preview["ok"], true, "{preview}");
    assert_eq!(preview["priceStep"], "");
    assert_eq!(preview["dryRun"], true);

    let bad = b
        .preview(&json!({"ticker": "SBER", "qtyLots": 1, "price": "abc", "accountKey": "finam-demo:finam:A12345"}))
        .await
        .unwrap();
    assert_eq!(bad["ok"], false);
    assert!(mock.state().placed.is_empty());
}
