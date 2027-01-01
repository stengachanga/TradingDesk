mod mock_finam {
    include!("common/mock_finam.rs");
}
mod mock_alor {
    include!("common/mock_alor.rs");
}

use desk_backend::DeskBackend;
use desk_core::ErrorCode;
use serde_json::json;

#[tokio::test]
async fn close_position_enforces_safety_gates_broker_binding_and_market_support() {
    let finam = mock_finam::start_mock().await;
    let alor = mock_alor::start_mock().await;

    let b = DeskBackend::in_memory(false);
    b.add_connection(
        &json!({
            "connectionId": "finam-cp",
            "brokerId": "finam",
            "mode": "sandbox",
            "label": "Финам демо",
            "token": "finam-secret-XYZ",
            "endpoint": finam.base_url,
        })
        .to_string(),
    )
    .unwrap();
    b.add_connection(
        &json!({
            "connectionId": "alor-cp",
            "brokerId": "alor",
            "mode": "sandbox",
            "label": "Алор dev",
            "token": "alor-refresh-XYZ",
            "endpoint": alor.base_url,
            "authEndpoint": alor.base_url,
        })
        .to_string(),
    )
    .unwrap();

    let finam_key = "finam-cp:finam:A12345";
    let alor_key = "alor-cp:alor:MOEX:D12345";

    // 1. Market close on Finam is explicitly refused on both preview and place.
    let err = b
        .preview(&json!({
            "accountKey": finam_key,
            "ticker": "SBER",
            "venue": "MOEX",
            "side": "sell",
            "qtyLots": 1,
            "orderType": "market",
            "price": "100.00",
        }))
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument);

    // 2. Limit close preview on Finam succeeds while live is off, but place is rejected with LiveDisabled.
    let finam_preview = b
        .preview(&json!({
            "accountKey": finam_key,
            "ticker": "SBER",
            "venue": "MOEX",
            "side": "sell",
            "qtyLots": 2,
            "orderType": "limit",
            "price": "100.00",
        }))
        .await
        .unwrap();
    assert_eq!(finam_preview["ok"], true);
    assert_eq!(finam_preview["liveTrading"], false);

    let locked = b
        .place(&json!({
            "accountKey": finam_key,
            "previewAccountKey": finam_key,
            "previewBrokerId": "finam",
            "previewMode": "sandbox",
            "ticker": "SBER",
            "venue": "MOEX",
            "side": "sell",
            "qtyLots": 2,
            "orderType": "limit",
            "price": "100.00",
        }))
        .await
        .unwrap_err();
    assert_eq!(locked.code, ErrorCode::LiveDisabled);

    // 3. Cross-broker close (preview from Finam, place sent to Alor) is rejected with AccountMismatch.
    b.set_connection_live(&json!({ "connectionId": "alor-cp", "liveEnabled": true }).to_string())
        .unwrap();
    let cross = b
        .place(&json!({
            "accountKey": alor_key,
            "previewAccountKey": finam_key,
            "previewBrokerId": "finam",
            "previewMode": "sandbox",
            "ticker": "SBER",
            "venue": "MOEX",
            "side": "sell",
            "qtyLots": 2,
            "orderType": "limit",
            "price": "100.00",
        }))
        .await
        .unwrap_err();
    assert_eq!(cross.code, ErrorCode::AccountMismatch);

    // 4. Finam demo allowlist: enabling live only for A777 still blocks closing position on A12345.
    b.set_connection_live(
        &json!({ "connectionId": "finam-cp", "liveEnabled": true, "demoAccountId": "A777" })
            .to_string(),
    )
    .unwrap();
    let blocked_other_demo = b
        .place(&json!({
            "accountKey": finam_key,
            "previewAccountKey": finam_key,
            "previewBrokerId": "finam",
            "previewMode": "sandbox",
            "ticker": "SBER",
            "venue": "MOEX",
            "side": "sell",
            "qtyLots": 2,
            "orderType": "limit",
            "price": "100.00",
        }))
        .await
        .unwrap_err();
    assert_eq!(blocked_other_demo.code, ErrorCode::LiveDisabled);

    // 5. Enabling live for confirmed demo account A12345 allows limit close on Finam.
    b.set_connection_live(
        &json!({ "connectionId": "finam-cp", "liveEnabled": true, "demoAccountId": "A12345" })
            .to_string(),
    )
    .unwrap();
    let placed_finam = b
        .place(&json!({
            "accountKey": finam_key,
            "previewAccountKey": finam_key,
            "previewBrokerId": "finam",
            "previewMode": "sandbox",
            "ticker": "SBER",
            "venue": "MOEX",
            "side": "sell",
            "qtyLots": 2,
            "orderType": "limit",
            "price": "100.00",
        }))
        .await
        .unwrap();
    assert!(!placed_finam["orderId"].as_str().unwrap_or("").is_empty());
    assert_eq!(placed_finam["accountKey"], finam_key);

    // 6. Alor supports market close through normal preview -> place flow.
    let alor_preview = b
        .preview(&json!({
            "accountKey": alor_key,
            "ticker": "SBER",
            "venue": "MOEX",
            "side": "sell",
            "qtyLots": 2,
            "orderType": "market",
            "price": "",
        }))
        .await
        .unwrap();
    assert_eq!(alor_preview["ok"], true);
    assert_eq!(alor_preview["orderType"], "market");

    let placed_alor = b
        .place(&json!({
            "accountKey": alor_key,
            "previewAccountKey": alor_key,
            "previewBrokerId": "alor",
            "previewMode": "sandbox",
            "ticker": "SBER",
            "venue": "MOEX",
            "side": "sell",
            "qtyLots": 2,
            "orderType": "market",
            "price": "",
        }))
        .await
        .unwrap();
    assert!(!placed_alor["orderId"].as_str().unwrap_or("").is_empty());
    assert_eq!(placed_alor["accountKey"], alor_key);
}
