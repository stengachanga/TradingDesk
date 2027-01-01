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
