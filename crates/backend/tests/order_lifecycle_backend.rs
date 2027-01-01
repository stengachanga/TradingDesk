#[allow(dead_code)]
mod mock_alor {
    include!("common/mock_alor.rs");
}

use desk_backend::DeskBackend;
use desk_core::AccountKey;
use mock_alor::start_mock;
use serde_json::{json, Value};

fn no_session(
    snapshot: Vec<desk_adapter_tinvest::SandboxOrder>,
    _: Option<&str>,
) -> Vec<desk_adapter_tinvest::SandboxOrder> {
    snapshot
}

#[tokio::test]
async fn partial_fill_cancel_remainder_and_close_position_through_backend() {
    let mock = start_mock().await;
    let b = DeskBackend::in_memory(false);
    b.add_connection(
        &json!({
            "connectionId": "alor-r8",
            "brokerId": "alor",
            "mode": "sandbox",
            "label": "Алор R-8",
            "token": "alor-refresh-XYZ",
            "endpoint": mock.base_url,
            "authEndpoint": mock.base_url,
        })
        .to_string(),
    )
    .unwrap();
    b.accounts().await.unwrap();
    b.set_connection_live(&json!({"connectionId": "alor-r8", "liveEnabled": true}).to_string())
        .unwrap();

    let key = AccountKey::parse("alor-r8:alor:MOEX.D12345").unwrap();

    // 1. Place a 3-lot buy limit order (fictitious price 100.00).
    let placed = b
        .place(&json!({
            "ticker": "SBER",
            "side": "buy",
            "qtyLots": 3,
            "price": "100.00",
            "accountKey": "alor-r8:alor:MOEX.D12345",
            "clientOrderId": "r8-buy-1",
        }))
        .await
        .unwrap();
    let order_id = placed["orderId"].as_str().unwrap().to_string();

    // 2. Simulate partial fill (1 of 3 lots filled) on the broker side.
    {
        let mut st = mock.state();
        let rows = st.orders.get_mut("MOEX.D12345").unwrap();
        let row = rows
            .iter_mut()
            .find(|o| o["id"].as_str() == Some(order_id.as_str()))
            .unwrap();
        row["filledQtyBatch"] = json!(1);
        row["filled"] = json!(10);
        row["status"] = json!("working");
        st.positions_override = Some(vec![
            json!({ "symbol": "SBER", "exchange": "MOEX", "qty": 3, "qtyUnits": 30, "lotSize": 10,
                    "avgPrice": 100.00, "currentPrice": 100.50, "unrealisedPl": 15.0, "isCurrency": false }),
            json!({ "symbol": "RUB", "exchange": "MOEX", "qtyUnits": 100000.00, "isCurrency": true }),
        ]);
    }

    let orders = b.orders(Some(&key), None, &no_session).await.unwrap();
    let row = orders["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["orderId"] == order_id)
        .unwrap();
    assert_eq!(row["status"], "partiallyFilled");
    assert_eq!(row["filledQtyLots"], 1);
    assert_eq!(row["qtyLots"], 3);
    assert_eq!(row["cancellable"], true);

    // 3. Cancel the remaining unfilled portion.
    let cancelled = b
        .cancel(
            &json!({ "orderId": order_id, "accountKey": "alor-r8:alor:MOEX.D12345" }),
            &|_| {},
            &|_| None,
        )
        .await
        .unwrap();
    assert_eq!(cancelled["ok"], true);

    let orders = b.orders(Some(&key), None, &no_session).await.unwrap();
    let row = orders["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["orderId"] == order_id)
        .unwrap();
    assert_eq!(row["status"], "cancelled");
    assert_eq!(row["filledQtyLots"], 1);

    // 4. Close the 3-lot position with an opposite sell order -> filled -> position disappears.
    let close = b
        .place(&json!({
            "ticker": "SBER",
            "side": "sell",
            "qtyLots": 3,
            "price": "100.50",
            "accountKey": "alor-r8:alor:MOEX.D12345",
            "clientOrderId": "r8-close-1",
        }))
        .await
        .unwrap();
    let close_id = close["orderId"].as_str().unwrap().to_string();
    {
        let mut st = mock.state();
        let rows = st.orders.get_mut("MOEX.D12345").unwrap();
        let row = rows
            .iter_mut()
            .find(|o| o["id"].as_str() == Some(close_id.as_str()))
            .unwrap();
        row["filledQtyBatch"] = json!(3);
        row["filled"] = json!(30);
        row["status"] = json!("filled");
        st.positions_override = Some(vec![
            json!({ "symbol": "SBER", "exchange": "MOEX", "qty": 0, "qtyUnits": 0, "lotSize": 10, "isCurrency": false }),
            json!({ "symbol": "RUB", "exchange": "MOEX", "qtyUnits": 103015.00, "isCurrency": true }),
        ]);
    }

    let orders = b.orders(Some(&key), None, &no_session).await.unwrap();
    let closed_row = orders["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["orderId"] == close_id)
        .unwrap();
    assert_eq!(closed_row["status"], "filled");
    assert_eq!(closed_row["filledQtyLots"], 3);
    assert_eq!(closed_row["cancellable"], false);

    let portfolio = b.portfolio(Some(&key), None).await.unwrap();
    let positions: Vec<&Value> = portfolio["positions"].as_array().unwrap().iter().collect();
    assert!(
        positions.iter().all(|p| p["ticker"] != "SBER"),
        "closed SBER position should not remain in portfolio: {portfolio}"
    );
}

#[tokio::test]
async fn modify_order_safety_partial_fill_race_and_broker_support() {
    let mock = start_mock().await;
    let b = DeskBackend::in_memory(false);
    b.add_connection(
        &json!({
            "connectionId": "alor-mod",
            "brokerId": "alor",
            "mode": "sandbox",
            "label": "Алор Modify",
            "token": "alor-refresh-XYZ",
            "endpoint": mock.base_url,
            "authEndpoint": mock.base_url,
        })
        .to_string(),
    )
    .unwrap();
    b.accounts().await.unwrap();

    // Live OFF -> modify must fail with LiveDisabled
    let err = b
        .modify(&json!({
            "accountKey": "alor-mod:alor:MOEX.D12345",
            "orderId": "1001",
            "ticker": "SBER",
            "side": "buy",
            "qtyLots": 2,
            "price": "101.00",
        }))
        .await
        .unwrap_err();
    assert_eq!(err.code, desk_core::ErrorCode::LiveDisabled);

    // Preview modify works while live is OFF
    let prev = b
        .preview_modify(&json!({
            "accountKey": "alor-mod:alor:MOEX.D12345",
            "orderId": "1001",
            "ticker": "SBER",
            "side": "buy",
            "qtyLots": 2,
            "filledQtyLots": 1,
            "price": "101.00",
        }))
        .await
        .unwrap();
    assert_eq!(prev["ok"], true);
    assert_eq!(prev["modifySupported"], true);

    // Preview modify rejects qty < filledQtyLots
    let prev_bad = b
        .preview_modify(&json!({
            "accountKey": "alor-mod:alor:MOEX.D12345",
            "orderId": "1001",
            "ticker": "SBER",
            "side": "buy",
            "qtyLots": 1,
            "filledQtyLots": 2,
            "price": "101.00",
        }))
        .await
        .unwrap();
    assert_eq!(prev_bad["ok"], false);

    // Enable live, place 4 lots, partially fill 2 lots
    b.set_connection_live(&json!({"connectionId": "alor-mod", "liveEnabled": true}).to_string())
        .unwrap();
    let placed = b
        .place(&json!({
            "ticker": "SBER",
            "side": "buy",
            "qtyLots": 4,
            "price": "100.00",
            "accountKey": "alor-mod:alor:MOEX.D12345",
        }))
        .await
        .unwrap();
    let order_id = placed["orderId"].as_str().unwrap().to_string();
    {
        let mut st = mock.state();
        let row = st
            .orders
            .get_mut("MOEX.D12345")
            .unwrap()
            .iter_mut()
            .find(|o| o["id"].as_str() == Some(order_id.as_str()))
            .unwrap();
        row["filledQtyBatch"] = json!(2);
    }

    // Modifying to qty=1 (< live filled 2) returns preview ok=false without calling broker
    let rejected_qty = b
        .modify(&json!({
            "accountKey": "alor-mod:alor:MOEX.D12345",
            "orderId": order_id,
            "ticker": "SBER",
            "side": "buy",
            "qtyLots": 1,
            "price": "101.00",
        }))
        .await
        .unwrap();
    assert_eq!(rejected_qty["ok"], false);

    // Preview binding mismatch is rejected with AccountMismatch
    let mismatch = b
        .modify(&json!({
            "accountKey": "alor-mod:alor:MOEX.D12345",
            "previewAccountKey": "other:tinvest:acc-1",
            "previewBrokerId": "tinvest",
            "orderId": order_id,
            "ticker": "SBER",
            "side": "buy",
            "qtyLots": 3,
            "price": "101.00",
        }))
        .await
        .unwrap_err();
    assert_eq!(mismatch.code, desk_core::ErrorCode::AccountMismatch);

    // Valid modify (qty 3 >= 2 filled, price 101.00) succeeds
    let modified = b
        .modify(&json!({
            "accountKey": "alor-mod:alor:MOEX.D12345",
            "previewAccountKey": "alor-mod:alor:MOEX.D12345",
            "previewBrokerId": "alor",
            "previewMode": "sandbox",
            "orderId": order_id,
            "ticker": "SBER",
            "side": "buy",
            "qtyLots": 3,
            "filledQtyLots": 2,
            "price": "101.00",
            "clientOrderId": "mod-alor-1",
        }))
        .await
        .unwrap();
    assert_eq!(modified["ok"], true);
    assert_eq!(modified["previousOrderId"], order_id);
    let new_id = modified["orderId"].as_str().unwrap().to_string();
    assert_ne!(new_id, order_id);

    // Race: mark new_id filled on broker side -> modify returns AlreadyFilled
    {
        let mut st = mock.state();
        let row = st
            .orders
            .get_mut("MOEX.D12345")
            .unwrap()
            .iter_mut()
            .find(|o| o["id"].as_str() == Some(new_id.as_str()))
            .unwrap();
        row["status"] = json!("filled");
    }
    let race_err = b
        .modify(&json!({
            "accountKey": "alor-mod:alor:MOEX.D12345",
            "orderId": new_id,
            "ticker": "SBER",
            "side": "buy",
            "qtyLots": 3,
            "price": "102.00",
        }))
        .await
        .unwrap_err();
    assert_eq!(race_err.code, desk_core::ErrorCode::AlreadyFilled);
}
