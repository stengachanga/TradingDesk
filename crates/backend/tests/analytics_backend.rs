//! V2-6 analytics HTTP contract on desk-backend (routes call these methods).

use desk_analytics::model::*;
use desk_backend::analytics::AnalyticsParams;
use desk_backend::DeskBackend;
use desk_core::ErrorCode;
use rust_decimal::Decimal;
use serde_json::json;
use std::str::FromStr;

const A: &str = "tinvest-sandbox-default:tinvest:acc-a";

fn d(s: &str) -> Decimal {
    Decimal::from_str(s).unwrap()
}

fn seed(b: &DeskBackend) {
    let store = b.analytics_store().unwrap();
    for (date, nav) in [
        ("2026-01-01", "100"),
        ("2026-01-02", "160"),
        ("2026-01-03", "156"),
    ] {
        store
            .record_snapshot(
                &NavSnapshot {
                    account_key: A.into(),
                    date: date.into(),
                    captured_at: format!("{date}T18:00:00Z"),
                    nav: d(nav),
                    currency: "RUB".into(),
                },
                &[PositionSnapshot {
                    account_key: A.into(),
                    date: date.into(),
                    ticker: "SBER".into(),
                    venue: "MOEX".into(),
                    instrument_type: "share".into(),
                    sector: String::new(),
                    quantity: d("1"),
                    price: Some(d("100")),
                    avg_price: Some(d("90")),
                    currency: "RUB".into(),
                    market_value: None,
                }],
                &[CashSnapshot {
                    account_key: A.into(),
                    date: date.into(),
                    currency: "RUB".into(),
                    amount: d("56"),
                }],
            )
            .unwrap();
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

fn params(query: &str) -> AnalyticsParams {
    AnalyticsParams::from_query(query, |v| v.replace("%3A", ":").replace("%2C", ","))
}

#[tokio::test]
async fn summary_reports_twr_mwr_and_scope() {
    let b = DeskBackend::in_memory(false);
    seed(&b);
    let v = b
        .analytics_summary(&params(
            "accountKey=tinvest-sandbox-default%3Atinvest%3Aacc-a",
        ))
        .await
        .unwrap();
    assert_eq!(v["scope"], "account");
    assert_eq!(v["twrPct"]["value"], "21");
    assert!(v["mwrPct"]["value"].is_string(), "{}", v["mwrPct"]);
    assert!(v.get("equityCurve").is_none());
    assert_eq!(v["storage"], "memory");
    assert!(v["asOf"].as_str().unwrap().ends_with('Z'));

    let all = b.analytics_summary(&params("")).await.unwrap();
    assert_eq!(all["scope"], "all");
    assert_eq!(all["twrPct"]["value"], "21");
    let all2 = b
        .analytics_summary(&params("accountKey=all"))
        .await
        .unwrap();
    assert_eq!(all2["scope"], "all");
}

#[tokio::test]
async fn equity_allocation_and_pnl_views() {
    let b = DeskBackend::in_memory(false);
    seed(&b);
    let curve = b.analytics_equity_curve(&params("")).await.unwrap();
    assert_eq!(curve["points"].as_array().unwrap().len(), 3);
    assert_eq!(curve["drawdown"]["maxDrawdownPct"], "0");

    let alloc = b.analytics_allocation(&params("topN=1")).await.unwrap();
    assert_eq!(alloc["byAssetClass"]["weightSumPct"], "100");
    assert_eq!(alloc["topN"], 1);
    assert_eq!(alloc["bySector"]["items"][0]["key"], "Прочее");

    let pnl = b.analytics_pnl(&params("")).await.unwrap();
    assert_eq!(pnl["method"], "fifo");
    assert_eq!(pnl["byCurrency"][0]["dividends"], "3.00");
    assert_eq!(pnl["byCurrency"][0]["unrealizedPnl"], "10.00");
}

#[tokio::test]
async fn invalid_filters_and_unknown_accounts_return_api_errors() {
    let b = DeskBackend::in_memory(false);
    seed(&b);
    let err = b
        .analytics_summary(&params("from=2026-13-01"))
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument);
    let err = b
        .analytics_summary(&params("from=2026-03-01&to=2026-01-01"))
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument);
    let err = b.analytics_summary(&params("period=2w")).await.unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument);
    let err = b
        .analytics_summary(&params("baseCurrency=rubles"))
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument);
    let err = b
        .analytics_summary(&params("accountKey=garbage"))
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument);
    let err = b
        .analytics_summary(&params("accountKey=nope%3Atinvest%3A1"))
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::NotFound);
    let err = b.analytics_allocation(&params("topN=0")).await.unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument);

    // Known connection without history → empty report, not an error.
    let empty = b
        .analytics_summary(&params(
            "accountKey=tinvest-sandbox-default%3Atinvest%3Aother",
        ))
        .await
        .unwrap();
    assert!(empty["twrPct"]["value"].is_null());
}

#[tokio::test]
async fn period_filter_and_fx_rates_endpoint() {
    let b = DeskBackend::in_memory(false);
    seed(&b);
    let v = b.analytics_summary(&params("period=1m")).await.unwrap();
    assert_eq!(v["period"]["from"], "2025-12-03");

    let ok = b
        .analytics_put_fx(
            &json!({"rates":[{"date":"2026-01-01","base":"USD","quote":"RUB","rate":"90.5"}]})
                .to_string(),
        )
        .unwrap();
    assert_eq!(ok["stored"], 1);
    let err = b
        .analytics_put_fx(
            &json!({"rates":[{"date":"2026-01-01","base":"USD","quote":"RUB","rate":"-1"}]})
                .to_string(),
        )
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument);
}

#[tokio::test]
async fn sync_without_tokens_reports_errors_and_does_not_touch_orders() {
    let b = DeskBackend::in_memory(false);
    let before = b.journal.cancelled(None).len();
    let result = b.analytics_sync("").await;
    // No token configured: accounts listing fails or reports errors; either way no panic and journal untouched.
    if let Ok(v) = result {
        assert!(v["errors"].is_array());
    }
    assert_eq!(b.journal.cancelled(None).len(), before);
    let err = b.analytics_sync("{bad").await.unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument);
    let err = b
        .analytics_sync(&json!({"accountKey": "zz:tinvest:1"}).to_string())
        .await;
    if let Err(e) = err {
        assert!(matches!(
            e.code,
            ErrorCode::NotFound | ErrorCode::Unauthenticated
        ));
    }
}

#[test]
fn analytics_routes_are_classified() {
    use desk_adapter_tinvest::{classify_request, FeedRoute};
    assert!(matches!(
        classify_request("GET", "/api/analytics/summary?accountKey=all"),
        FeedRoute::Analytics { .. }
    ));
    assert!(matches!(
        classify_request("GET", "/api/analytics/equity-curve"),
        FeedRoute::Analytics { .. }
    ));
    assert!(matches!(
        classify_request("GET", "/api/analytics/allocation"),
        FeedRoute::Analytics { .. }
    ));
    assert!(matches!(
        classify_request("GET", "/api/analytics/pnl"),
        FeedRoute::Analytics { .. }
    ));
    assert_eq!(
        classify_request("POST", "/api/analytics/sync"),
        FeedRoute::AnalyticsSync
    );
    assert_eq!(
        classify_request("GET", "/api/analytics/sync"),
        FeedRoute::NotFound
    );
    assert_eq!(
        classify_request("POST", "/api/analytics/fx-rates"),
        FeedRoute::AnalyticsFxRates
    );
}
