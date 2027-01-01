mod mock_alor {
    include!("common/mock_alor.rs");
}
mod mock_finam {
    include!("common/mock_finam.rs");
}

use desk_backend::DeskBackend;
use desk_core::{AccountKey, ErrorCode};
use mock_alor::start_mock;
use mock_finam::start_mock as start_finam;
use serde_json::{json, Value};

fn no_session(
    snapshot: Vec<desk_adapter_tinvest::SandboxOrder>,
    _: Option<&str>,
) -> Vec<desk_adapter_tinvest::SandboxOrder> {
    snapshot
}

fn add_alor(b: &DeskBackend, id: &str, base: &str) -> Value {
    b.add_connection(
        &json!({
            "connectionId": id,
            "brokerId": "alor",
            "mode": "sandbox",
            "label": "Алор dev",
            "token": "alor-refresh-XYZ",
            "endpoint": base,
            "authEndpoint": base,
        })
        .to_string(),
    )
    .unwrap()
}

#[test]
fn alor_connection_is_accepted_without_token_in_response_or_metadata() {
    let b = DeskBackend::in_memory(false);
    let view = add_alor(&b, "alor-dev", "http://127.0.0.1:9");
    assert_eq!(view["connection"]["brokerId"], "alor");
    assert_eq!(view["connection"]["mode"], "sandbox");
    assert_eq!(view["connection"]["liveEnabled"], false);
    assert_eq!(view["connection"]["tokenConfigured"], true);
    assert_eq!(view["connection"]["authEndpoint"], "http://127.0.0.1:9");
    let text = b.connections_json().to_string();
    assert!(!text.contains("alor-refresh-XYZ"));

    // Alor "live" selects the production contour; trading opt-in stays off.
    let live = b
        .add_connection(
            &json!({"connectionId": "alor-prod", "brokerId": "alor", "mode": "live", "token": "t"})
                .to_string(),
        )
        .unwrap();
    assert_eq!(live["connection"]["mode"], "live");
    assert_eq!(live["connection"]["liveEnabled"], false);
    assert_eq!(live["connection"]["liveTrading"], false);

    let err = b
        .add_connection(
            &json!({"connectionId": "f-live", "brokerId": "finam", "mode": "live"}).to_string(),
        )
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::PermissionDenied);
    let err = b
        .add_connection(
            &json!({"connectionId": "a2", "brokerId": "alor", "authEndpoint": "http://evil.example"})
                .to_string(),
        )
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument);
    let with_portfolio = b
        .add_connection(
            &json!({"connectionId": "a3", "brokerId": "alor", "portfolio": "D12345"}).to_string(),
        )
        .unwrap();
    assert_eq!(with_portfolio["connection"]["clientId"], "D12345");
}

#[tokio::test]
async fn accounts_include_alor_portfolios_with_account_keys() {
    let mock = start_mock().await;
    let b = DeskBackend::in_memory(false);
    add_alor(&b, "alor-dev", &mock.base_url);
    let accounts = b.accounts().await.unwrap();
    let items = accounts["items"].as_array().unwrap();
    let alor: Vec<&Value> = items.iter().filter(|a| a["brokerId"] == "alor").collect();
    assert_eq!(alor.len(), 3);
    assert_eq!(alor[0]["accountKey"], "alor-dev:alor:MOEX.D12345");
    assert_eq!(alor[0]["liveTrading"], false);
}

#[tokio::test]
async fn alor_outage_does_not_hide_other_connections() {
    let b = DeskBackend::in_memory(false);
    add_alor(&b, "alor-down", "http://127.0.0.1:9");
    let accounts = b.accounts().await.unwrap();
    assert!(accounts["errors"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["connectionId"] == "alor-down" && e["brokerId"] == "alor"));
    let all = b.portfolio_all().await.unwrap();
    assert_eq!(all["scope"], "all");
}

#[tokio::test]
async fn portfolio_preview_and_rules_come_from_alor() {
    let mock = start_mock().await;
    let b = DeskBackend::in_memory(false);
    add_alor(&b, "alor-dev", &mock.base_url);
    b.accounts().await.unwrap();
    let key = AccountKey::parse("alor-dev:alor:MOEX.D12345").unwrap();
    let portfolio = b.portfolio(Some(&key), None).await.unwrap();
    assert_eq!(portfolio["brokerId"], "alor");
    assert_eq!(portfolio["valuation"], "149000.25");
    assert_eq!(portfolio["positions"][0]["venue"], "MOEX");

    let preview = b
        .preview(&json!({"ticker": "GAZP", "qtyLots": 1, "price": "150.05", "accountKey": "alor-dev:alor:MOEX.D12345"}))
        .await
        .unwrap();
    assert_eq!(preview["brokerId"], "alor");
    assert_eq!(preview["lot"], 1, "Alor lot, not T-Invest lot");
    assert_eq!(preview["priceStep"], "0.05");
    assert_eq!(preview["canonicalKey"], "isin:RU0007661625@MOEX");
    assert_eq!(preview["brokerSymbol"], "MOEX:GAZP");
    assert_eq!(preview["dryRun"], true);

    let bad_step = b
        .preview(&json!({"ticker": "GAZP", "qtyLots": 1, "price": "150.03", "accountKey": "alor-dev:alor:MOEX.D12345"}))
        .await
        .unwrap();
    assert_eq!(bad_step["ok"], false);

    let resolved = b
        .resolve_instrument(Some(&key), "SBER", None)
        .await
        .unwrap();
    assert_eq!(resolved["brokerId"], "alor");
    assert_eq!(resolved["canonicalKey"], "isin:RU0009029540@MOEX");
}

#[tokio::test]
async fn c1_guards_apply_to_alor_place_and_cancel() {
    let mock = start_mock().await;
    let b = DeskBackend::in_memory(false);
    add_alor(&b, "alor-dev", &mock.base_url);
    b.accounts().await.unwrap();
    let key = AccountKey::parse("alor-dev:alor:MOEX.D12345").unwrap();

    let err = b
        .place(&json!({"ticker": "SBER", "qtyLots": 1, "price": "273.97"}))
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument);

    let err = b
        .place(&json!({"ticker": "SBER", "qtyLots": 1, "price": "273.97", "accountKey": "alor-dev:alor:MOEX.D12345"}))
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::LiveDisabled);
    assert!(mock.state().placed.is_empty());

    b.set_connection_live(&json!({"connectionId": "alor-dev", "liveEnabled": true}).to_string())
        .unwrap();
    let err = b
        .place(&json!({
            "ticker": "SBER", "qtyLots": 1, "price": "273.97",
            "accountKey": "alor-dev:alor:MOEX.D12345",
            "previewAccountKey": "tinvest-sandbox-default:tinvest:MOEX.D12345"
        }))
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::AccountMismatch);

    let placed = b
        .place(&json!({
            "ticker": "SBER", "qtyLots": 2, "price": "273.97",
            "accountKey": "alor-dev:alor:MOEX.D12345",
            "previewAccountKey": "alor-dev:alor:MOEX.D12345",
            "previewBrokerId": "alor",
            "previewMode": "sandbox",
            "clientOrderId": "cid-42"
        }))
        .await
        .unwrap();
    assert_eq!(placed["orderId"], "1001");
    assert_eq!(placed["brokerId"], "alor");
    assert_eq!(mock.state().placed[0]["quantity"], 2);

    let orders = b.orders(Some(&key), None, &no_session).await.unwrap();
    assert_eq!(orders["items"][0]["brokerId"], "alor");
    assert_eq!(orders["items"][0]["status"], "new");
    assert_eq!(orders["accountKey"], "alor-dev:alor:MOEX.D12345");

    let err = b
        .cancel(&json!({"orderId": "1001"}), &|_| {}, &|_| None)
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument);

    let cancelled = b
        .cancel(
            &json!({"orderId": "1001", "accountKey": "alor-dev:alor:MOEX.D12345"}),
            &|_| {},
            &|_| None,
        )
        .await
        .unwrap();
    assert_eq!(cancelled["ok"], true);
    assert_eq!(cancelled["brokerId"], "alor");

    let orders = b.orders(Some(&key), None, &no_session).await.unwrap();
    let row = orders["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["orderId"] == "1001")
        .unwrap();
    assert_eq!(row["status"], "cancelled");
}

#[tokio::test]
async fn all_accounts_merge_covers_three_brokers() {
    let alor = start_mock().await;
    let finam = start_finam().await;
    let b = DeskBackend::in_memory(false);
    add_alor(&b, "alor-dev", &alor.base_url);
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
    let accounts = b.accounts().await.unwrap();
    let brokers: std::collections::BTreeSet<String> = accounts["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|a| a["brokerId"].as_str().map(str::to_string))
        .collect();
    assert!(brokers.contains("alor"), "{accounts}");
    assert!(brokers.contains("finam"), "{accounts}");

    let all = b.portfolio_all().await.unwrap();
    let pb: std::collections::BTreeSet<String> = all["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|a| a["brokerId"].as_str().map(str::to_string))
        .collect();
    assert!(pb.contains("alor") && pb.contains("finam"), "{all}");

    for id in ["alor-dev", "finam-demo"] {
        let enable = json!({"connectionId": id, "liveEnabled": true, "demoAccountId": "A12345"});
        b.set_connection_live(&enable.to_string())
            .unwrap();
    }
    b.place(&json!({"ticker": "SBER", "qtyLots": 1, "price": "273.97", "accountKey": "alor-dev:alor:MOEX.D12345"}))
        .await
        .unwrap();
    b.place(&json!({"ticker": "SBER", "qtyLots": 1, "price": "273.97", "accountKey": "finam-demo:finam:A12345"}))
        .await
        .unwrap();
    let orders = b.orders_all(&no_session).await.unwrap();
    let ob: std::collections::BTreeSet<String> = orders["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|a| a["brokerId"].as_str().map(str::to_string))
        .collect();
    assert!(ob.contains("alor") && ob.contains("finam"), "{orders}");

    let sync = b.analytics_sync("{}").await.unwrap();
    let synced: Vec<&Value> = sync["accounts"].as_array().unwrap().iter().collect();
    let alor_row = synced
        .iter()
        .find(|r| r["accountKey"] == "alor-dev:alor:MOEX.D12345")
        .expect("alor snapshot");
    assert_eq!(alor_row["snapshot"]["nav"], "149000.25");
    assert_eq!(alor_row["operations"]["status"], "unsupported");
}

#[tokio::test]
async fn alor_market_order_succeeds_and_other_brokers_refuse_market_order() {
    let alor = start_mock().await;
    let finam = start_finam().await;
    let b = DeskBackend::in_memory(false);
    add_alor(&b, "alor-dev", &alor.base_url);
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
    b.accounts().await.unwrap();

    // Alor market order still requires live opt-in.
    let err = b
        .place(&json!({
            "ticker": "SBER",
            "qtyLots": 1,
            "orderType": "market",
            "accountKey": "alor-dev:alor:MOEX.D12345",
        }))
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::LiveDisabled);

    b.set_connection_live(&json!({"connectionId": "alor-dev", "liveEnabled": true}).to_string())
        .unwrap();
    b.set_connection_live(
        &json!({"connectionId": "finam-demo", "liveEnabled": true, "demoAccountId": "A12345"})
            .to_string(),
    )
    .unwrap();

    // Alor market order succeeds.
    let placed = b
        .place(&json!({
            "ticker": "SBER",
            "side": "sell",
            "qtyLots": 1,
            "orderType": "market",
            "accountKey": "alor-dev:alor:MOEX.D12345",
            "clientOrderId": "mkt-1",
        }))
        .await
        .unwrap();
    assert_eq!(placed["brokerId"], "alor");
    assert!(!placed["orderId"].as_str().unwrap_or("").is_empty());
    assert!(alor
        .state()
        .requests
        .iter()
        .any(|r| r.1.ends_with("/orders/actions/market")));

    // Finam explicitly refuses market orders.
    let err = b
        .place(&json!({
            "ticker": "SBER",
            "qtyLots": 1,
            "price": "100.00",
            "orderType": "market",
            "accountKey": "finam-demo:finam:A12345",
        }))
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument);
    assert!(finam.state().placed.is_empty());

    // Unknown orderType is refused.
    let err = b
        .place(&json!({
            "ticker": "SBER",
            "qtyLots": 1,
            "price": "100.00",
            "orderType": "stop",
            "accountKey": "alor-dev:alor:MOEX.D12345",
        }))
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument);
}
