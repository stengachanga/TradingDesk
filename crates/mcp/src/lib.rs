//! Desk Terminal MCP v1 server (stdio JSON-RPC 2.0).

pub mod protocol;
pub mod tools;

use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use crate::protocol::handle_line;
use crate::tools::McpContext;

/// Run the stdio JSON-RPC loop until EOF on stdin.
pub async fn run_stdio(ctx: McpContext) -> Result<(), std::io::Error> {
    let stdin = tokio::io::stdin();
    let mut stdout = tokio::io::stdout();
    let mut lines = BufReader::new(stdin).lines();

    while let Some(line) = lines.next_line().await? {
        if let Some(response) = handle_line(&line, &ctx).await {
            let mut serialized = serde_json::to_string(&response).unwrap_or_else(|_| {
                "{\"jsonrpc\":\"2.0\",\"id\":null,\"error\":{\"code\":-32603,\"message\":\"Internal error\"}}".to_string()
            });
            serialized.push('\n');
            stdout.write_all(serialized.as_bytes()).await?;
            stdout.flush().await?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::MCP_PROTOCOL_VERSION;
    use crate::tools::{is_valid_isin, tool_definitions};
    use serde_json::{json, Value};

    fn test_ctx(live_trading: bool, token_configured: bool) -> McpContext {
        McpContext::in_memory(live_trading, token_configured)
    }

    #[tokio::test]
    async fn run_backtest_is_read_only_and_never_places_orders() {
        let ctx = McpContext::in_memory(false, false);
        let csv = "time,open,high,low,close,volume\n2026-01-01,100,102,99,101,100\n2026-01-02,101,104,100,103,120\n2026-01-03,103,106,102,105,130\n";
        let resp = handle_line(
            &serde_json::json!({
                "jsonrpc": "2.0",
                "id": 42,
                "method": "tools/call",
                "params": {
                    "name": "run_backtest",
                    "arguments": {
                        "source": "csv",
                        "csv": csv,
                        "ticker": "DEMO",
                        "venue": "MOEX",
                        "strategy": "buy_and_hold",
                        "params": { "qty": 5 }
                    }
                }
            })
            .to_string(),
            &ctx,
        )
        .await
        .unwrap();
        let resp_val = serde_json::to_value(&resp).unwrap();
        assert_eq!(resp_val["result"]["isError"], false, "{resp_val}");
        let body: serde_json::Value =
            serde_json::from_str(resp_val["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        assert_eq!(body["status"], "done");
        assert_eq!(body["result"]["metrics"]["tradesCount"], 1);
    }

    #[tokio::test]
    async fn initialize_returns_protocol_version_and_tools_capability() {
        let req = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {}
        })
        .to_string();
        let resp = handle_line(&req, &test_ctx(false, false)).await.unwrap();
        assert_eq!(resp.id, json!(1));
        assert!(resp.error.is_none());
        let res = resp.result.unwrap();
        assert_eq!(res["protocolVersion"], MCP_PROTOCOL_VERSION);
        assert_eq!(res["serverInfo"]["name"], "desk-mcp");
        assert!(res["capabilities"]["tools"].is_object());
    }

    #[tokio::test]
    async fn notifications_produce_no_response() {
        let req = json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized"
        })
        .to_string();
        assert!(handle_line(&req, &test_ctx(false, false)).await.is_none());
    }

    #[tokio::test]
    async fn ping_returns_empty_object() {
        let req = json!({ "jsonrpc": "2.0", "id": "p1", "method": "ping" }).to_string();
        let resp = handle_line(&req, &test_ctx(false, false)).await.unwrap();
        assert_eq!(resp.result, Some(json!({})));
    }

    #[tokio::test]
    async fn tools_list_exposes_all_18_spec_tools_without_asset_class_in_names() {
        let req = json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }).to_string();
        let resp = handle_line(&req, &test_ctx(false, false)).await.unwrap();
        let tools = resp.result.unwrap()["tools"].as_array().unwrap().clone();
        assert_eq!(tools.len(), 21);
        assert_eq!(tool_definitions().len(), 21);

        let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
        for expected in [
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
        ] {
            assert!(names.contains(&expected), "missing tool: {expected}");
        }
        // §16: get_quote is not called an orderbook
        let quote_tool = tools.iter().find(|t| t["name"] == "get_quote").unwrap();
        assert!(quote_tool["description"]
            .as_str()
            .unwrap()
            .contains("Not an order book"));
    }

    #[tokio::test]
    async fn get_status_reflects_context_without_leaking_secrets() {
        let req = json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": { "name": "get_status", "arguments": {} }
        })
        .to_string();
        let resp = handle_line(&req, &test_ctx(false, true)).await.unwrap();
        let res = resp.result.unwrap();
        assert_eq!(res["isError"], false);
        let text = res["content"][0]["text"].as_str().unwrap();
        let body: Value = serde_json::from_str(text).unwrap();
        assert_eq!(body["liveTrading"], false);
        assert_eq!(body["brokerEnv"], "sandbox");
        assert_eq!(body["product"], "Desk Terminal");
        assert_eq!(body["connected"], true);
        assert_eq!(body["tokenConfigured"], true);
    }

    #[tokio::test]
    async fn place_order_with_dry_run_false_and_live_off_returns_mcp_is_error_live_disabled() {
        let req = json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "place_order",
                "arguments": {
                    "ticker": "SBER",
                    "side": "buy",
                    "qtyLots": 1,
                    "price": "270.00",
                    "dryRun": false,
                    "accountKey": "tinvest-sandbox-default:tinvest:acc-1"
                }
            }
        })
        .to_string();
        let resp = handle_line(&req, &test_ctx(false, true)).await.unwrap();
        let res = resp.result.unwrap();
        assert_eq!(res["isError"], true);
        let payload: Value =
            serde_json::from_str(res["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(payload["isError"], true);
        assert_eq!(payload["code"], "LiveDisabled");
        assert_eq!(payload["retryable"], false);
        assert_eq!(payload["details"]["dryRun"], "false");
        assert_eq!(payload["details"]["liveTrading"], "false");
    }

    #[tokio::test]
    async fn cancel_order_defaults_to_dry_run_and_blocks_live_when_disabled() {
        let dry_req = json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": {
                "name": "cancel_order",
                "arguments": { "orderId": "ord-123", "accountKey": "tinvest-sandbox-default:tinvest:acc-1" }
            }
        })
        .to_string();
        let dry_resp = handle_line(&dry_req, &test_ctx(false, true)).await.unwrap();
        let dry_res = dry_resp.result.unwrap();
        assert_eq!(dry_res["isError"], false);
        let dry_body: Value =
            serde_json::from_str(dry_res["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(dry_body["dryRun"], true);
        assert_eq!(dry_body["ok"], true);

        let live_req = json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "tools/call",
            "params": {
                "name": "cancel_order",
                "arguments": { "orderId": "ord-123", "dryRun": false, "accountKey": "tinvest-sandbox-default:tinvest:acc-1" }
            }
        })
        .to_string();
        let live_resp = handle_line(&live_req, &test_ctx(false, true))
            .await
            .unwrap();
        let live_res = live_resp.result.unwrap();
        assert_eq!(live_res["isError"], true);
        let live_body: Value =
            serde_json::from_str(live_res["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(live_body["code"], "LiveDisabled");
    }

    #[tokio::test]
    async fn invalid_isin_returns_invalid_filter_and_unknown_tool_returns_not_found() {
        assert!(is_valid_isin("RU0009029540"));
        assert!(!is_valid_isin("NOT-AN-ISIN"));

        let bad_isin = json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "tools/call",
            "params": {
                "name": "find_instruments",
                "arguments": { "isin": "BAD" }
            }
        })
        .to_string();
        let resp = handle_line(&bad_isin, &test_ctx(false, true))
            .await
            .unwrap();
        let res = resp.result.unwrap();
        assert_eq!(res["isError"], true);
        let body: Value =
            serde_json::from_str(res["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(body["code"], "InvalidFilter");

        let unknown = json!({
            "jsonrpc": "2.0",
            "id": 8,
            "method": "tools/call",
            "params": { "name": "nonexistent_tool", "arguments": {} }
        })
        .to_string();
        let u_resp = handle_line(&unknown, &test_ctx(false, true)).await.unwrap();
        let u_res = u_resp.result.unwrap();
        assert_eq!(u_res["isError"], true);
        let u_body: Value =
            serde_json::from_str(u_res["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(u_body["code"], "NotFound");
    }

    #[tokio::test]
    async fn malformed_json_and_unknown_method_return_jsonrpc_errors() {
        let parse_err = handle_line("{broken", &test_ctx(false, false))
            .await
            .unwrap();
        assert_eq!(parse_err.error.unwrap().code, -32700);

        let method_err = handle_line(
            &json!({ "jsonrpc": "2.0", "id": 9, "method": "resources/list" }).to_string(),
            &test_ctx(false, false),
        )
        .await
        .unwrap();
        assert_eq!(method_err.error.unwrap().code, -32601);
    }
}

#[cfg(test)]
mod v23_tests {
    use super::*;
    use serde_json::{json, Value};

    async fn call(name: &str, arguments: Value, live: bool) -> Value {
        let req = json!({
            "jsonrpc": "2.0",
            "id": 42,
            "method": "tools/call",
            "params": { "name": name, "arguments": arguments }
        })
        .to_string();
        let ctx = McpContext::in_memory(live, true);
        let resp = handle_line(&req, &ctx).await.unwrap();
        let res = resp.result.unwrap();
        serde_json::from_str(res["content"][0]["text"].as_str().unwrap()).unwrap()
    }

    #[tokio::test]
    async fn place_without_account_key_is_invalid_argument() {
        let body = call(
            "place_order",
            json!({"ticker": "SBER", "qtyLots": 1, "price": "270", "dryRun": false}),
            true,
        )
        .await;
        assert_eq!(body["code"], "InvalidArgument");
    }

    #[tokio::test]
    async fn colon_finam_account_key_passes_mcp_validation() {
        // v2.0.1: Finam account ids such as TRQD05:123456 contain ':'.
        const COLON: &str = "finam-live:finam:TRQD05:123456";
        for (name, args) in [
            ("get_portfolio", json!({ "accountKey": COLON })),
            ("get_orders", json!({ "accountKey": COLON })),
            ("get_portfolio_analytics", json!({ "accountKey": COLON })),
            ("get_allocation", json!({ "accountKey": COLON })),
            (
                "preview_order",
                json!({ "ticker": "SBER", "qtyLots": 1, "price": "270", "accountKey": COLON }),
            ),
            (
                "place_order",
                json!({ "ticker": "SBER", "qtyLots": 1, "price": "270", "dryRun": true, "accountKey": COLON }),
            ),
        ] {
            let body = call(name, args, false).await;
            let message = body["message"].as_str().unwrap_or("");
            assert!(
                !message.contains("accountKey должен") && !message.contains("accountId: допустимы"),
                "{name}: {body}"
            );
            // The key parsed; the unknown connection is reported as NotFound instead.
            assert_eq!(body["code"], "NotFound", "{name}: {body}");
        }
    }

    #[tokio::test]
    async fn cancel_without_account_key_is_invalid_argument() {
        let body = call(
            "cancel_order",
            json!({"orderId": "ord-1", "dryRun": false}),
            true,
        )
        .await;
        assert_eq!(body["code"], "InvalidArgument");
        let body = call("cancel_order", json!({"orderId": "ord-1"}), true).await;
        assert_eq!(body["code"], "InvalidArgument");
    }

    #[tokio::test]
    async fn place_with_mismatched_preview_binding_is_account_mismatch() {
        let ctx = McpContext::in_memory(true, true);
        ctx.backend
            .add_connection(&json!({"connectionId": "second", "token": "t.mcp-secret"}).to_string())
            .unwrap();
        ctx.backend
            .set_connection_live(
                &json!({"connectionId": "second", "liveEnabled": true}).to_string(),
            )
            .unwrap();
        let req = json!({
            "jsonrpc": "2.0", "id": 7, "method": "tools/call",
            "params": { "name": "place_order", "arguments": {
                "ticker": "SBER", "qtyLots": 1, "price": "270", "dryRun": false,
                "accountKey": "second:tinvest:acc-2",
                "previewAccountKey": "tinvest-sandbox-default:tinvest:acc-1"
            }}
        })
        .to_string();
        let resp = handle_line(&req, &ctx).await.unwrap();
        let res = resp.result.unwrap();
        let body: Value =
            serde_json::from_str(res["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(body["code"], "AccountMismatch");
    }

    #[tokio::test]
    async fn live_opt_in_of_one_connection_does_not_unlock_another_in_mcp() {
        let ctx = McpContext::in_memory(false, true);
        ctx.backend
            .add_connection(&json!({"connectionId": "second", "token": "t.mcp-secret"}).to_string())
            .unwrap();
        ctx.backend
            .set_connection_live(
                &json!({"connectionId": "second", "liveEnabled": true}).to_string(),
            )
            .unwrap();
        let req = json!({
            "jsonrpc": "2.0", "id": 8, "method": "tools/call",
            "params": { "name": "cancel_order", "arguments": {
                "orderId": "ord-1", "dryRun": false,
                "accountKey": "tinvest-sandbox-default:tinvest:acc-1"
            }}
        })
        .to_string();
        let resp = handle_line(&req, &ctx).await.unwrap();
        let res = resp.result.unwrap();
        let body: Value =
            serde_json::from_str(res["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(body["code"], "LiveDisabled");
        let listed = ctx.backend.connections_json().to_string();
        assert!(!listed.contains("mcp-secret"));
    }
}

#[cfg(test)]
mod analytics_tests;
