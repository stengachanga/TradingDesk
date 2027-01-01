//! V2-7 protocol tests for the read-only MCP analytics tools.

use super::*;
use crate::tools::tool_definitions;
use desk_analytics::model::*;
use rust_decimal::Decimal;
use serde_json::{json, Value};
use std::str::FromStr;

const A: &str = "tinvest-sandbox-default:tinvest:acc-a";
const U: &str = "tinvest-sandbox-default:tinvest:acc-usd";

const ANALYTICS_TOOLS: [&str; 4] = [
    "get_portfolio_analytics",
    "get_allocation",
    "get_equity_curve",
    "get_operations_summary",
];

fn d(s: &str) -> Decimal {
    Decimal::from_str(s).unwrap()
}

async fn rpc(ctx: &McpContext, method: &str, params: Value) -> Value {
    let req = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params }).to_string();
    let resp = handle_line(&req, ctx).await.unwrap();
    resp.result.unwrap()
}

async fn call(ctx: &McpContext, name: &str, arguments: Value) -> (bool, Value) {
    let res = rpc(
        ctx,
        "tools/call",
        json!({ "name": name, "arguments": arguments }),
    )
    .await;
    let body = serde_json::from_str(res["content"][0]["text"].as_str().unwrap()).unwrap();
    (res["isError"].as_bool().unwrap(), body)
}

fn snapshot(b: &desk_backend::DeskBackend, key: &str, date: &str, nav: &str, currency: &str) {
    b.analytics_store()
        .unwrap()
        .record_snapshot(
            &NavSnapshot {
                account_key: key.into(),
                date: date.into(),
                captured_at: format!("{date}T18:00:00Z"),
                nav: d(nav),
                currency: currency.into(),
            },
            &[PositionSnapshot {
                account_key: key.into(),
                date: date.into(),
                ticker: "SBER".into(),
                venue: "MOEX".into(),
                instrument_type: "share".into(),
                sector: String::new(),
                quantity: d("1"),
                price: Some(d("100")),
                avg_price: Some(d("90")),
                currency: currency.into(),
                market_value: None,
            }],
            &[CashSnapshot {
                account_key: key.into(),
                date: date.into(),
                currency: currency.into(),
                amount: d("56"),
            }],
        )
        .unwrap();
}

fn seed(ctx: &McpContext) {
    let b = &ctx.backend;
    for (date, nav) in [
        ("2026-01-01", "100"),
        ("2026-01-02", "160"),
        ("2026-01-03", "156"),
    ] {
        snapshot(b, A, date, nav, "RUB");
    }
    let mk = |id: &str, kind: OpKind, time: &str, amount: &str, qty: &str, ticker: &str| {
        OperationRecord {
            account_key: A.into(),
            operation_id: id.into(),
            kind,
            time: time.into(),
            broker_type: String::new(),
            currency: "RUB".into(),
            amount: d(amount),
            quantity: d(qty),
            price: None,
            fee: Decimal::ZERO,
            ticker: ticker.into(),
            venue: if ticker.is_empty() {
                "".into()
            } else {
                "MOEX".into()
            },
            instrument_type: "share".into(),
            figi: String::new(),
        }
    };
    b.analytics_import_operations(&[
        mk(
            "dep",
            OpKind::Deposit,
            "2026-01-02T12:00:00Z",
            "50",
            "0",
            "",
        ),
        mk(
            "wd",
            OpKind::Withdrawal,
            "2026-01-03T12:00:00Z",
            "-20",
            "0",
            "",
        ),
        mk(
            "buy",
            OpKind::Buy,
            "2026-01-01T12:00:00Z",
            "-90",
            "1",
            "SBER",
        ),
        mk(
            "div",
            OpKind::Dividend,
            "2026-01-02T13:00:00Z",
            "3",
            "0",
            "SBER",
        ),
    ])
    .unwrap();
}

#[tokio::test]
async fn tools_list_includes_four_read_only_analytics_tools() {
    let ctx = McpContext::in_memory(false, false);
    let tools = rpc(&ctx, "tools/list", json!({})).await["tools"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(tools.len(), 19);
    for name in ANALYTICS_TOOLS {
        let tool = tools
            .iter()
            .find(|t| t["name"] == name)
            .unwrap_or_else(|| panic!("missing {name}"));
        assert_eq!(tool["annotations"]["readOnlyHint"], true);
        assert_eq!(tool["inputSchema"]["additionalProperties"], false);
        let props = tool["inputSchema"]["properties"].as_object().unwrap();
        for field in ["accountKey", "from", "to", "period", "baseCurrency"] {
            assert!(props.contains_key(field), "{name} lacks {field}");
        }
        assert!(tool["description"].as_str().unwrap().contains("Read-only"));
    }
    assert_eq!(tool_definitions().len(), 19);
}

#[tokio::test]
async fn empty_storage_returns_null_metrics_without_fabrication() {
    let ctx = McpContext::in_memory(false, false);
    for name in ANALYTICS_TOOLS {
        let (is_error, body) = call(&ctx, name, json!({})).await;
        assert!(!is_error, "{name}: {body}");
        assert_eq!(body["scope"], "all");
    }
    let (_, summary) = call(&ctx, "get_portfolio_analytics", json!({})).await;
    assert!(summary["twrPct"]["value"].is_null());
    assert!(summary["twrPct"]["reason"].is_string());
    assert!(summary.get("equityCurve").is_none());
    let (_, curve) = call(&ctx, "get_equity_curve", json!({})).await;
    assert_eq!(curve["points"].as_array().unwrap().len(), 0);
    let (_, ops) = call(&ctx, "get_operations_summary", json!({})).await;
    assert_eq!(ops["operationsCount"], 0);
    assert_eq!(ops["byKind"].as_array().unwrap().len(), 0);
    assert_eq!(ops["readOnly"], true);
}

#[tokio::test]
async fn populated_storage_matches_http_analytics() {
    let ctx = McpContext::in_memory(false, false);
    seed(&ctx);
    let (is_error, summary) =
        call(&ctx, "get_portfolio_analytics", json!({ "accountKey": A })).await;
    assert!(!is_error, "{summary}");
    assert_eq!(summary["scope"], "account");
    assert_eq!(summary["twrPct"]["value"], "21");
    let http = ctx
        .backend
        .analytics_summary(&desk_backend::analytics::AnalyticsParams {
            account_key: Some(A.into()),
            ..Default::default()
        })
        .await
        .unwrap();
    for field in [
        "twrPct", "mwrPct", "navStart", "navEnd", "drawdown", "risk", "pnl",
    ] {
        assert_eq!(summary[field], http[field], "field {field}");
    }

    let (_, all) = call(
        &ctx,
        "get_portfolio_analytics",
        json!({ "accountKey": "all" }),
    )
    .await;
    assert_eq!(all["scope"], "all");
    assert_eq!(all["twrPct"]["value"], "21");

    let (_, curve) = call(&ctx, "get_equity_curve", json!({ "accountKey": A })).await;
    assert_eq!(curve["points"].as_array().unwrap().len(), 3);
    assert_eq!(curve["twrPct"]["value"], "21");
    assert!(curve["drawdown"]["maxDrawdownPct"].is_string());

    let (_, alloc) = call(&ctx, "get_allocation", json!({ "topN": 1 })).await;
    assert_eq!(alloc["topN"], 1);
    assert!(alloc["byAssetClass"]["items"].as_array().unwrap().len() >= 2);
    assert!(alloc["hhi"].is_string());

    let (_, ops) = call(&ctx, "get_operations_summary", json!({})).await;
    assert_eq!(ops["operationsCount"], 4);
    let kinds = ops["byKind"].as_array().unwrap();
    let deposit = kinds.iter().find(|k| k["kind"] == "deposit").unwrap();
    assert_eq!(deposit["count"], 1);
    assert_eq!(deposit["amount"], "50.00");
    let withdrawal = kinds.iter().find(|k| k["kind"] == "withdrawal").unwrap();
    assert_eq!(withdrawal["amount"], "-20.00");
    assert_eq!(ops["byCurrency"][0]["currency"], "RUB");
    assert_eq!(ops["byAccount"][0]["count"], 4);

    // Period filter narrows the operations window.
    let (_, ops) = call(
        &ctx,
        "get_operations_summary",
        json!({ "from": "2026-01-03", "to": "2026-01-03" }),
    )
    .await;
    assert_eq!(ops["operationsCount"], 1);
}

#[tokio::test]
async fn insufficient_data_and_missing_fx_are_reported() {
    let ctx = McpContext::in_memory(false, false);
    seed(&ctx);
    let (_, summary) = call(&ctx, "get_portfolio_analytics", json!({})).await;
    assert!(summary["risk"]["sharpe"].is_null());
    assert_eq!(summary["risk"]["reason"], "insufficientData");

    snapshot(&ctx.backend, U, "2026-01-01", "10", "USD");
    snapshot(&ctx.backend, U, "2026-01-03", "12", "USD");
    let (_, summary) = call(
        &ctx,
        "get_portfolio_analytics",
        json!({ "accountKey": "all" }),
    )
    .await;
    assert_eq!(summary["fxComplete"], false);
    assert!(summary["missingFx"]
        .as_array()
        .unwrap()
        .iter()
        .any(|m| m["currency"] == "USD"));
    assert!(summary["twrPct"]["value"].is_null());
    let (_, curve) = call(&ctx, "get_equity_curve", json!({})).await;
    assert_eq!(curve["fxComplete"], false);
    let (_, alloc) = call(&ctx, "get_allocation", json!({})).await;
    assert!(!alloc["missingFx"].as_array().unwrap().is_empty());

    ctx.backend
        .analytics_put_fx(
            &json!({"rates":[{"date":"2026-01-01","base":"USD","quote":"RUB","rate":"90"}]})
                .to_string(),
        )
        .unwrap();
    let (_, summary) = call(&ctx, "get_portfolio_analytics", json!({})).await;
    assert_eq!(summary["fxComplete"], true);
}

#[tokio::test]
async fn invalid_filters_return_structured_errors() {
    let ctx = McpContext::in_memory(false, false);
    seed(&ctx);
    let cases = [
        json!({ "from": "2026-13-01" }),
        json!({ "from": "2026-03-01", "to": "2026-01-01" }),
        json!({ "period": "2w" }),
        json!({ "baseCurrency": "rubles" }),
        json!({ "accountKey": "garbage" }),
        json!({ "accountKey": 5 }),
        json!({ "unknown": true }),
        json!({ "topN": 3 }),
        json!({ "benchmark": "IMOEX" }),
    ];
    for name in ANALYTICS_TOOLS {
        for args in &cases {
            if name == "get_allocation" && args.get("topN").is_some() {
                continue;
            }
            if name == "get_equity_curve" && args.get("benchmark").is_some() {
                continue;
            }
            let (is_error, body) = call(&ctx, name, args.clone()).await;
            assert!(is_error, "{name} {args}: {body}");
            assert_eq!(body["code"], "InvalidArgument", "{name} {args}: {body}");
        }
        let (is_error, body) = call(&ctx, name, json!({ "accountKey": "nope:tinvest:1" })).await;
        assert!(is_error);
        assert_eq!(body["code"], "NotFound", "{name}: {body}");
    }
    let (is_error, body) = call(&ctx, "get_allocation", json!({ "topN": 0 })).await;
    assert!(is_error);
    assert_eq!(body["code"], "InvalidArgument");
}

#[tokio::test]
async fn analytics_tools_never_change_trading_state() {
    let ctx = McpContext::in_memory(true, true);
    seed(&ctx);
    let before = ctx.backend.connections_json();
    for name in ANALYTICS_TOOLS {
        let (is_error, _) = call(&ctx, name, json!({ "period": "all" })).await;
        assert!(!is_error);
    }
    assert_eq!(before, ctx.backend.connections_json());
    let orders = ctx
        .backend
        .orders(None, None, &|snapshot: Vec<
            desk_adapter_tinvest::SandboxOrder,
        >,
                              _| snapshot)
        .await;
    if let Ok(v) = orders {
        assert_eq!(v["items"].as_array().map(|a| a.len()).unwrap_or(0), 0);
    }
}
