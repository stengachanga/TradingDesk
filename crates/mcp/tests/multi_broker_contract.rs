//! R-3: MCP contract tests — all 18 tool schemas + HTTP/backend parity across Finam, Alor and TRANSAQ.

#[allow(dead_code)]
mod mock_alor {
    include!("../../backend/tests/common/mock_alor.rs");
}
#[allow(dead_code)]
mod mock_finam {
    include!("../../backend/tests/common/mock_finam.rs");
}

use std::collections::BTreeSet;
use std::sync::Arc;

use desk_adapter_transaq::{MockConnector, TransaqAdapter};
use desk_core::{AccountMode, ConnectionId};
use desk_mcp::protocol::handle_line;
use desk_mcp::tools::{tool_definitions, McpContext};
use mock_alor::start_mock as start_alor;
use mock_finam::start_mock as start_finam;
use serde_json::{json, Value};

async fn mcp_call(ctx: &McpContext, name: &str, arguments: Value) -> (bool, Value) {
    let req = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": { "name": name, "arguments": arguments }
    })
    .to_string();
    let resp = handle_line(&req, ctx).await.unwrap();
    let res = resp.result.unwrap();
    let is_error = res["isError"].as_bool().unwrap_or(false);
    let body: Value = serde_json::from_str(res["content"][0]["text"].as_str().unwrap()).unwrap();
    (is_error, body)
}

#[test]
fn all_18_mcp_tools_have_valid_object_schemas_and_safe_defaults() {
    let defs = tool_definitions();
    assert_eq!(defs.len(), 21);

    let expected = [
        "get_status",
        "get_accounts",
        "find_instruments",
        "get_instrument",
        "get_quote",
        "get_orderbook",
        "get_candles",
        "get_balances",
        "get_positions",
        "get_portfolio",
        "get_orders",
        "preview_order",
        "place_order",
        "cancel_order",
        "get_portfolio_analytics",
        "get_allocation",
        "get_equity_curve",
        "get_operations_summary",
    ];
    let actual: BTreeSet<&str> = defs.iter().map(|d| d["name"].as_str().unwrap()).collect();
    for name in expected {
        assert!(actual.contains(name), "missing MCP tool {name}");
    }

    for def in &defs {
        let name = def["name"].as_str().unwrap();
        assert!(
            !def["description"].as_str().unwrap_or("").is_empty(),
            "tool {name} must have a description"
        );
        assert_eq!(
            def["inputSchema"]["type"], "object",
            "tool {name} inputSchema must be an object"
        );
    }

    let place = defs.iter().find(|d| d["name"] == "place_order").unwrap();
    assert_eq!(
        place["inputSchema"]["properties"]["dryRun"]["default"],
        true
    );
    let cancel = defs.iter().find(|d| d["name"] == "cancel_order").unwrap();
    assert_eq!(
        cancel["inputSchema"]["properties"]["dryRun"]["default"],
        true
    );
}

#[tokio::test]
async fn mcp_matches_backend_http_for_finam_alor_and_transaq() {
    let alor = start_alor().await;
    let finam = start_finam().await;
    let ctx = McpContext::in_memory(false, false);

    ctx.backend
        .add_connection(
            &json!({
                "connectionId": "alor-m",
                "brokerId": "alor",
                "mode": "sandbox",
                "token": "alor-refresh-XYZ",
                "endpoint": alor.base_url,
                "authEndpoint": alor.base_url,
            })
            .to_string(),
        )
        .unwrap();
    ctx.backend
        .add_connection(
            &json!({
                "connectionId": "finam-m",
                "brokerId": "finam",
                "mode": "sandbox",
                "token": "finam-secret-XYZ",
                "endpoint": finam.base_url,
            })
            .to_string(),
        )
        .unwrap();
    let tx_adapter = Arc::new(
        TransaqAdapter::new(
            ConnectionId::parse("tx-m").unwrap(),
            AccountMode::Sandbox,
            "tx-login",
            "tx-secret-999",
            "127.0.0.1",
            3900,
            None,
        )
        .with_transport(Box::new(MockConnector::new())),
    );
    ctx.backend
        .attach_mock_transaq(
            "tx-m",
            "tx-login",
            "tx-secret-999",
            "127.0.0.1",
            3900,
            tx_adapter,
        )
        .unwrap();

    // 1. get_accounts parity with backend HTTP + no secrets leaked
    let (is_err, mcp_accounts) = mcp_call(&ctx, "get_accounts", json!({})).await;
    assert!(!is_err, "{mcp_accounts}");
    let http_accounts = ctx.backend.accounts().await.unwrap();
    let mcp_text = mcp_accounts.to_string();
    assert!(!mcp_text.contains("alor-refresh-XYZ"));
    assert!(!mcp_text.contains("finam-secret-XYZ"));
    assert!(!mcp_text.contains("tx-secret-999"));

    let mcp_brokers: BTreeSet<String> = mcp_accounts["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|a| a["brokerId"].as_str().map(str::to_string))
        .collect();
    let http_brokers: BTreeSet<String> = http_accounts["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|a| a["brokerId"].as_str().map(str::to_string))
        .collect();
    assert_eq!(mcp_brokers, http_brokers);
    assert!(mcp_brokers.contains("alor"));
    assert!(mcp_brokers.contains("finam"));
    assert!(mcp_brokers.contains("transaq"));

    // 2. Portfolio, preview, LiveDisabled, live place -> get_orders -> cancel per broker
    for (conn_id, account_key, broker_id, demo_id) in [
        ("alor-m", "alor-m:alor:MOEX.D12345", "alor", None),
        ("finam-m", "finam-m:finam:A12345", "finam", Some("A12345")),
        ("tx-m", "tx-m:transaq:CL01", "transaq", None),
    ] {
        let (is_err, portfolio) =
            mcp_call(&ctx, "get_portfolio", json!({ "accountKey": account_key })).await;
        assert!(!is_err, "{broker_id} portfolio: {portfolio}");
        assert_eq!(portfolio["brokerId"], broker_id);

        let (is_err, preview) = mcp_call(
            &ctx,
            "preview_order",
            json!({
                "accountKey": account_key,
                "ticker": "SBER",
                "venue": "MOEX",
                "side": "buy",
                "qtyLots": 1,
                "price": "100.00",
            }),
        )
        .await;
        assert!(!is_err, "{broker_id} preview: {preview}");
        assert_eq!(preview["ok"], true);
        assert_eq!(preview["dryRun"], true);

        // Live off -> place_order(dryRun: false) returns LiveDisabled
        let (is_err, locked) = mcp_call(
            &ctx,
            "place_order",
            json!({
                "accountKey": account_key,
                "ticker": "SBER",
                "venue": "MOEX",
                "side": "buy",
                "qtyLots": 1,
                "price": "100.00",
                "dryRun": false,
            }),
        )
        .await;
        assert!(is_err, "{broker_id} should reject when live is off");
        assert_eq!(locked["code"], "LiveDisabled");

        // Enable live on this connection -> place -> list -> cancel
        let mut live_req = json!({ "connectionId": conn_id, "liveEnabled": true });
        if let Some(demo) = demo_id {
            live_req["demoAccountId"] = json!(demo);
        }
        ctx.backend
            .set_connection_live(&live_req.to_string())
            .unwrap();

        let (is_err, placed) = mcp_call(
            &ctx,
            "place_order",
            json!({
                "accountKey": account_key,
                "ticker": "SBER",
                "venue": "MOEX",
                "side": "buy",
                "qtyLots": 1,
                "price": "100.00",
                "dryRun": false,
            }),
        )
        .await;
        assert!(!is_err, "{broker_id} place: {placed}");
        let order_id = placed["orderId"].as_str().unwrap().to_string();
        assert!(!order_id.is_empty());

        let (is_err, orders) =
            mcp_call(&ctx, "get_orders", json!({ "accountKey": account_key })).await;
        assert!(!is_err, "{broker_id} orders: {orders}");
        assert!(orders["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|o| o["orderId"] == order_id));

        // Dry-run modify_order preview (never mutates)
        let (is_err, mod_preview) = mcp_call(
            &ctx,
            "modify_order",
            json!({
                "accountKey": account_key,
                "orderId": order_id,
                "ticker": "SBER",
                "venue": "MOEX",
                "side": "buy",
                "qtyLots": 2,
                "price": "101.00",
                "dryRun": true,
            }),
        )
        .await;
        assert!(!is_err, "{broker_id} modify preview: {mod_preview}");
        if broker_id == "finam" {
            assert_eq!(mod_preview["ok"], false);
            assert_eq!(mod_preview["modifySupported"], false);
        } else {
            assert_eq!(mod_preview["ok"], true);
            assert_eq!(mod_preview["modifySupported"], true);
        }

        // Live modify_order: Finam returns Unsupported; Alor & TRANSAQ succeed
        let (is_err, mod_res) = mcp_call(
            &ctx,
            "modify_order",
            json!({
                "accountKey": account_key,
                "orderId": order_id,
                "ticker": "SBER",
                "venue": "MOEX",
                "side": "buy",
                "qtyLots": 2,
                "price": "101.00",
                "dryRun": false,
            }),
        )
        .await;
        let active_id = if broker_id == "finam" {
            assert!(is_err, "finam modify must return Unsupported: {mod_res}");
            assert_eq!(mod_res["code"], "Unsupported");
            order_id.clone()
        } else {
            assert!(!is_err, "{broker_id} modify: {mod_res}");
            assert_eq!(mod_res["ok"], true);
            mod_res["orderId"].as_str().unwrap().to_string()
        };

        let (is_err, cancelled) = mcp_call(
            &ctx,
            "cancel_order",
            json!({
                "accountKey": account_key,
                "orderId": active_id,
                "dryRun": false,
            }),
        )
        .await;
        assert!(!is_err, "{broker_id} cancel: {cancelled}");
        assert_eq!(cancelled["ok"], true);
    }

    // R-11: get_trade_journal via MCP syncs Finam mock fills and matches backend
    let (is_err, tj) = mcp_call(
        &ctx,
        "get_trade_journal",
        json!({ "accountKey": "finam-m:finam:A12345", "sync": true }),
    )
    .await;
    assert!(!is_err, "get_trade_journal failed: {tj}");
    assert_eq!(tj["items"].as_array().unwrap().len(), 2);
    assert_eq!(tj["summary"]["closedRoundTrips"], 1);
    assert_eq!(tj["summary"]["realizedPnlByCurrency"]["RUB"], "49.40");
}
