//! Reference tests for the V2-6 analytics store and engine.

use desk_analytics::engine::{xirr, AnalyticsData};
use desk_analytics::store::AnalyticsStore;
use desk_analytics::*;
use rust_decimal::Decimal;
use std::str::FromStr;

fn d(s: &str) -> Decimal {
    Decimal::from_str(s).unwrap()
}

const A: &str = "c1:tinvest:acc-a";
const B: &str = "c2:finam:acc-b";

fn op(
    account: &str,
    id: &str,
    kind: OpKind,
    time: &str,
    amount: &str,
    qty: &str,
    ticker: &str,
) -> OperationRecord {
    OperationRecord {
        account_key: account.into(),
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
            String::new()
        } else {
            "MOEX".into()
        },
        instrument_type: if ticker.is_empty() {
            String::new()
        } else {
            "share".into()
        },
        figi: String::new(),
    }
}

fn nav(account: &str, date: &str, value: &str, currency: &str) -> NavSnapshot {
    NavSnapshot {
        account_key: account.into(),
        date: date.into(),
        captured_at: format!("{date}T18:00:00Z"),
        nav: d(value),
        currency: currency.into(),
    }
}

fn query(keys: &[&str]) -> engine::AnalyticsQuery {
    engine::AnalyticsQuery {
        account_keys: keys.iter().map(|k| k.to_string()).collect(),
        from: None,
        to: None,
        base_currency: "RUB".into(),
        benchmark: None,
        top_n: 5,
    }
}

fn temp_db(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("desk-analytics-{}-{}", name, std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("desk.sqlite")
}

// ---------------------------------------------------------------- store

#[test]
fn migrations_are_idempotent_and_wal_is_enabled() {
    let path = temp_db("migrate");
    {
        let s = AnalyticsStore::open(&path).unwrap();
        assert_eq!(s.schema_version(), ANALYTICS_SCHEMA_VERSION);
        assert_eq!(s.journal_mode().to_lowercase(), "wal");
    }
    let s = AnalyticsStore::open(&path).unwrap();
    assert_eq!(s.schema_version(), ANALYTICS_SCHEMA_VERSION);
    let conn = rusqlite::Connection::open(&path).unwrap();
    let applied: i64 = conn
        .query_row("SELECT COUNT(*) FROM analytics_migrations", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(applied, 1);
    let timeout: i64 = conn
        .query_row("PRAGMA busy_timeout", [], |r| r.get(0))
        .unwrap();
    let _ = timeout;
}

#[test]
fn newer_schema_is_refused_with_clear_error() {
    let path = temp_db("newer");
    {
        let _ = AnalyticsStore::open(&path).unwrap();
    }
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute("INSERT INTO analytics_migrations (version) VALUES (99)", [])
        .unwrap();
    drop(conn);
    let err = AnalyticsStore::open(&path).err().expect("must refuse");
    assert!(matches!(err, StoreError::NewerSchema { found: 99, .. }));
    assert!(err.to_string().contains("99"));
}

#[test]
fn repeated_sync_does_not_duplicate_operations() {
    let s = AnalyticsStore::memory().unwrap();
    let ops = vec![
        op(
            A,
            "dep-1",
            OpKind::Deposit,
            "2026-01-05T10:00:00Z",
            "1000",
            "0",
            "",
        ),
        op(
            A,
            "div-1",
            OpKind::Dividend,
            "2026-02-05T10:00:00Z",
            "50",
            "0",
            "SBER",
        ),
        op(
            A,
            "cpn-1",
            OpKind::Coupon,
            "2026-03-05T10:00:00Z",
            "30",
            "0",
            "SU26238",
        ),
        op(
            A,
            "out-1",
            OpKind::Withdrawal,
            "2026-04-05T10:00:00Z",
            "-100",
            "0",
            "",
        ),
    ];
    let first = s.upsert_operations(&ops).unwrap();
    assert_eq!(first.inserted, 4);
    let second = s.upsert_operations(&ops).unwrap();
    assert_eq!(second.inserted, 0);
    assert_eq!(second.unchanged, 4);
    assert_eq!(s.count_operations(None).unwrap(), 4);
    // Same id on another account is a different row.
    let mut other = ops[0].clone();
    other.account_key = B.into();
    s.upsert_operations(&[other]).unwrap();
    assert_eq!(s.count_operations(None).unwrap(), 5);
    assert_eq!(s.count_operations(Some(A)).unwrap(), 4);
    assert_eq!(s.count_operations(Some(B)).unwrap(), 1);
}

#[test]
fn changed_operation_is_updated_not_duplicated() {
    let s = AnalyticsStore::memory().unwrap();
    let mut o = op(
        A,
        "x",
        OpKind::Dividend,
        "2026-02-05T10:00:00Z",
        "50",
        "0",
        "SBER",
    );
    s.upsert_operations(&[o.clone()]).unwrap();
    o.amount = d("55");
    let st = s.upsert_operations(&[o]).unwrap();
    assert_eq!(st.updated, 1);
    let rows = s.operations(None).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].amount, d("55"));
}

#[test]
fn snapshots_fx_and_sync_state_roundtrip_and_accounts_are_isolated() {
    let s = AnalyticsStore::memory().unwrap();
    s.record_snapshot(&nav(A, "2026-01-01", "100", "RUB"), &[], &[])
        .unwrap();
    s.record_snapshot(&nav(A, "2026-01-01", "110", "RUB"), &[], &[])
        .unwrap();
    s.record_snapshot(&nav(B, "2026-01-02", "5", "USD"), &[], &[])
        .unwrap();
    let a = s.nav_snapshots(Some(&[A.to_string()])).unwrap();
    assert_eq!(a.len(), 1);
    assert_eq!(a[0].nav, d("110"));
    assert_eq!(s.nav_snapshots(None).unwrap().len(), 2);
    s.upsert_fx_rates(&[FxRate {
        date: "2026-01-01".into(),
        base: "usd".into(),
        quote: "rub".into(),
        rate: d("90"),
        source: "test".into(),
    }])
    .unwrap();
    assert_eq!(s.fx_rates().unwrap()[0].base, "USD");
    s.set_sync_state(&SyncState {
        account_key: A.into(),
        last_operation_time: Some("2026-01-01T00:00:00Z".into()),
        ..Default::default()
    })
    .unwrap();
    assert_eq!(
        s.sync_state(A)
            .unwrap()
            .unwrap()
            .last_operation_time
            .as_deref(),
        Some("2026-01-01T00:00:00Z")
    );
    assert!(s.sync_state(B).unwrap().is_none());
    let keys = s.known_account_keys().unwrap();
    assert_eq!(keys, vec![A.to_string(), B.to_string()]);
}

#[test]
fn store_coexists_with_order_journal_in_same_file() {
    let path = temp_db("shared");
    let journal = desk_engine::OrderJournal::open(&path);
    journal.record_cancelled(A, "o1", "{}");
    let s = AnalyticsStore::open(&path).unwrap();
    s.upsert_operations(&[op(
        A,
        "dep",
        OpKind::Deposit,
        "2026-01-01T00:00:00Z",
        "1",
        "0",
        "",
    )])
    .unwrap();
    let journal2 = desk_engine::OrderJournal::open(&path);
    assert_eq!(journal2.cancelled(Some(A)).len(), 1);
    assert_eq!(s.count_operations(None).unwrap(), 1);
}

// ---------------------------------------------------------------- TWR

#[test]
fn twr_adjusts_for_mid_period_deposit_and_withdrawal() {
    // d0: 100. d1: +10 market then deposit 50 → 160. d2: +16 market (10%) then withdrawal 20 → 156.
    let data = AnalyticsData {
        nav: vec![
            nav(A, "2026-01-01", "100", "RUB"),
            nav(A, "2026-01-02", "160", "RUB"),
            nav(A, "2026-01-03", "156", "RUB"),
        ],
        operations: vec![
            op(
                A,
                "dep",
                OpKind::Deposit,
                "2026-01-02T12:00:00Z",
                "50",
                "0",
                "",
            ),
            op(
                A,
                "wd",
                OpKind::Withdrawal,
                "2026-01-03T12:00:00Z",
                "-20",
                "0",
                "",
            ),
        ],
        ..Default::default()
    };
    let r = compute_report(&data, &query(&[A]));
    assert_eq!(r.twr_pct.value.as_deref(), Some("21"));
    assert_eq!(r.equity_curve[1].period_return.as_deref(), Some("10"));
    assert_eq!(r.equity_curve[2].period_return.as_deref(), Some("10"));
    assert_eq!(r.net_external_flow, "30.00");
    // absolute = 156 − 100 − 30 = 26
    assert_eq!(r.absolute_pnl.as_deref(), Some("26.00"));
}

#[test]
fn twr_without_flows_is_simple_growth_and_negative_returns_work() {
    let data = AnalyticsData {
        nav: vec![
            nav(A, "2026-01-01", "200", "RUB"),
            nav(A, "2026-01-02", "150", "RUB"),
        ],
        ..Default::default()
    };
    let r = compute_report(&data, &query(&[A]));
    assert_eq!(r.twr_pct.value.as_deref(), Some("-25"));
}

#[test]
fn single_snapshot_and_empty_history_return_null_with_reason() {
    let empty = compute_report(&AnalyticsData::default(), &query(&[A]));
    assert!(empty.twr_pct.value.is_none());
    assert_eq!(empty.twr_pct.reason.as_deref(), Some("noSnapshots"));
    assert!(empty.mwr_pct.value.is_none());
    assert!(empty.equity_curve.is_empty());
    assert!(empty.allocation.by_asset_class.items.is_empty());

    let one = AnalyticsData {
        nav: vec![nav(A, "2026-01-01", "100", "RUB")],
        ..Default::default()
    };
    let r = compute_report(&one, &query(&[A]));
    assert_eq!(r.twr_pct.reason.as_deref(), Some("insufficientHistory"));
    assert_eq!(r.mwr_pct.reason.as_deref(), Some("insufficientHistory"));
    assert_eq!(r.equity_curve.len(), 1);
}

// ---------------------------------------------------------------- XIRR

#[test]
fn xirr_reference_one_year_ten_percent() {
    let r = xirr(&[(0.0, -1000.0), (365.0, 1100.0)]).unwrap();
    assert!((r - 0.10).abs() < 1e-7, "{r}");
}

#[test]
fn xirr_reference_with_intermediate_deposit() {
    // Excel XIRR example: -10000 (2008-01-01), 2750 (2008-03-01), 4250 (2008-10-30),
    // 3250 (2009-02-15), 2750 (2009-04-01) → 0.373362535
    let flows = [
        (0.0, -10000.0),
        (60.0, 2750.0),
        (303.0, 4250.0),
        (411.0, 3250.0),
        (456.0, 2750.0),
    ];
    let r = xirr(&flows).unwrap();
    assert!((r - 0.373362535).abs() < 1e-6, "{r}");
}

#[test]
fn mwr_of_portfolio_with_deposit() {
    // Start 1000 on 2025-01-01, deposit 500 on 2025-07-02 (182 days), end 1700 on 2026-01-01 (365 days).
    let data = AnalyticsData {
        nav: vec![
            nav(A, "2025-01-01", "1000", "RUB"),
            nav(A, "2026-01-01", "1700", "RUB"),
        ],
        operations: vec![op(
            A,
            "dep",
            OpKind::Deposit,
            "2025-07-02T10:00:00Z",
            "500",
            "0",
            "",
        )],
        ..Default::default()
    };
    let r = compute_report(&data, &query(&[A]));
    let expected = xirr(&[(0.0, -1000.0), (182.0, -500.0), (365.0, 1700.0)]).unwrap() * 100.0;
    let got: f64 = r.mwr_pct.value.clone().unwrap().parse().unwrap();
    assert!((got - expected).abs() < 1e-3, "{got} vs {expected}");
    assert!(got > 10.0 && got < 20.0, "{got}");
}

#[test]
fn mwr_is_null_when_period_too_short_or_no_sign_change() {
    let same_day = AnalyticsData {
        nav: vec![nav(A, "2026-01-01", "100", "RUB")],
        ..Default::default()
    };
    let r = compute_report(&same_day, &query(&[A]));
    assert!(r.mwr_pct.value.is_none());

    // Zero start NAV and no flows and zero end: no sign change.
    let zero = AnalyticsData {
        nav: vec![
            nav(A, "2026-01-01", "0", "RUB"),
            nav(A, "2026-02-01", "0", "RUB"),
        ],
        ..Default::default()
    };
    let r = compute_report(&zero, &query(&[A]));
    assert!(r.mwr_pct.value.is_none());
    assert_eq!(r.mwr_pct.reason.as_deref(), Some("noSignChange"));
}

// ---------------------------------------------------------------- FIFO P&L

#[test]
fn fifo_realized_pnl_consumes_oldest_lots_first() {
    // Buy 10 @ 100, buy 10 @ 120, sell 15 → proceeds 15×130 = 1950; cost = 10×100 + 5×120 = 1600 → realized 350.
    // Remaining 5 @ 120 = 600; snapshot price 140 → MV 700 → unrealized 100.
    let mut sell = op(
        A,
        "s1",
        OpKind::Sell,
        "2026-03-01T10:00:00Z",
        "1950",
        "15",
        "SBER",
    );
    sell.price = Some(d("130"));
    let data = AnalyticsData {
        operations: vec![
            op(
                A,
                "b1",
                OpKind::Buy,
                "2026-01-01T10:00:00Z",
                "-1000",
                "10",
                "SBER",
            ),
            op(
                A,
                "b2",
                OpKind::Buy,
                "2026-02-01T10:00:00Z",
                "-1200",
                "10",
                "SBER",
            ),
            sell,
            op(A, "fee", OpKind::Fee, "2026-03-01T10:00:01Z", "-5", "0", ""),
            op(
                A,
                "tax",
                OpKind::Tax,
                "2026-03-02T10:00:00Z",
                "-13",
                "0",
                "",
            ),
            op(
                A,
                "div",
                OpKind::Dividend,
                "2026-03-03T10:00:00Z",
                "40",
                "0",
                "SBER",
            ),
            op(
                A,
                "cpn",
                OpKind::Coupon,
                "2026-03-04T10:00:00Z",
                "25",
                "0",
                "SU26",
            ),
        ],
        positions: vec![PositionSnapshot {
            account_key: A.into(),
            date: "2026-03-05".into(),
            ticker: "SBER".into(),
            venue: "MOEX".into(),
            instrument_type: "share".into(),
            sector: String::new(),
            quantity: d("5"),
            price: Some(d("140")),
            avg_price: Some(d("120")),
            currency: "RUB".into(),
            market_value: None,
        }],
        ..Default::default()
    };
    let r = compute_report(&data, &query(&[A]));
    assert_eq!(r.pnl.method, "fifo");
    let rub = r
        .pnl
        .by_currency
        .iter()
        .find(|c| c.currency == "RUB")
        .unwrap();
    assert_eq!(rub.realized_pnl, "350.00");
    assert_eq!(rub.unrealized_pnl, "100.00");
    assert_eq!(rub.dividends, "40.00");
    assert_eq!(rub.coupons, "25.00");
    assert_eq!(rub.fees, "5.00");
    assert_eq!(rub.taxes, "13.00");
    // net = 350 + 100 + 40 + 25 − 5 − 13 = 497
    assert_eq!(rub.net_income, "497.00");
    let sber = r
        .pnl
        .instruments
        .iter()
        .find(|i| i.ticker == "SBER")
        .unwrap();
    assert_eq!(sber.unrealized_method.as_deref(), Some("fifo"));
    assert_eq!(sber.cost_basis_open, "600.00");
    assert!(!r.pnl.top_winners.is_empty());
}

#[test]
fn sell_without_history_is_reported_as_unmatched() {
    let data = AnalyticsData {
        operations: vec![op(
            A,
            "s1",
            OpKind::Sell,
            "2026-03-01T10:00:00Z",
            "500",
            "5",
            "GAZP",
        )],
        ..Default::default()
    };
    let r = compute_report(&data, &query(&[A]));
    assert_eq!(r.pnl.unmatched_sell_quantity, "5");
    assert!(!r.pnl.notes.is_empty());
}

// ---------------------------------------------------------------- drawdown

#[test]
fn max_drawdown_peak_trough_and_recovery() {
    let values = ["100", "120", "90", "110", "130", "125"];
    let data = AnalyticsData {
        nav: values
            .iter()
            .enumerate()
            .map(|(i, v)| nav(A, &format!("2026-01-{:02}", i + 1), v, "RUB"))
            .collect(),
        ..Default::default()
    };
    let r = compute_report(&data, &query(&[A]));
    let dd = &r.drawdown;
    assert_eq!(dd.max_drawdown_pct.as_deref(), Some("-25"));
    assert_eq!(dd.peak_date.as_deref(), Some("2026-01-02"));
    assert_eq!(dd.trough_date.as_deref(), Some("2026-01-03"));
    assert_eq!(dd.recovery_date.as_deref(), Some("2026-01-05"));
    assert!(dd.recovered);
    assert_eq!(dd.duration_days, Some(3));
}

#[test]
fn unrecovered_drawdown_reports_status_and_ignores_deposits() {
    // Deposit of 100 on day 3 lifts NAV but the index keeps falling.
    let data = AnalyticsData {
        nav: vec![
            nav(A, "2026-01-01", "100", "RUB"),
            nav(A, "2026-01-02", "80", "RUB"),
            nav(A, "2026-01-03", "170", "RUB"),
        ],
        operations: vec![op(
            A,
            "dep",
            OpKind::Deposit,
            "2026-01-03T10:00:00Z",
            "100",
            "0",
            "",
        )],
        ..Default::default()
    };
    let r = compute_report(&data, &query(&[A]));
    // index: 1, 0.8, (170-100)/80 = 0.875 → dd −20% at trough day 2, −12.5% at end.
    assert_eq!(r.drawdown.max_drawdown_pct.as_deref(), Some("-30"));
    assert!(!r.drawdown.recovered);
    assert!(r.drawdown.recovery_date.is_none());
    assert_eq!(r.drawdown.current_drawdown_pct.as_deref(), Some("-30"));
    assert_eq!(r.drawdown.duration_days, Some(2));
}

// ---------------------------------------------------------------- risk

#[test]
fn risk_metrics_need_enough_daily_points() {
    let short = AnalyticsData {
        nav: (1..=10)
            .map(|i| nav(A, &format!("2026-01-{i:02}"), "100", "RUB"))
            .collect(),
        ..Default::default()
    };
    let r = compute_report(&short, &query(&[A]));
    assert!(r.risk.annualized_volatility_pct.is_none());
    assert_eq!(r.risk.reason.as_deref(), Some("insufficientData"));

    // 31 points → 30 returns alternating +1% / −1%.
    let mut v = 1000.0_f64;
    let mut navs = vec![nav(A, "2026-01-01", "1000", "RUB")];
    let mut rets = Vec::new();
    for i in 1..=30 {
        let ret = if i % 2 == 1 { 0.01 } else { -0.01 };
        v *= 1.0 + ret;
        rets.push(ret);
        let day = desk_analytics::dates::add_days(
            desk_analytics::dates::parse_date("2026-01-01").unwrap(),
            i,
        );
        navs.push(nav(
            A,
            &desk_analytics::dates::fmt_date(day),
            &format!("{v:.10}"),
            "RUB",
        ));
    }
    let r = compute_report(
        &AnalyticsData {
            nav: navs,
            ..Default::default()
        },
        &query(&[A]),
    );
    let n = rets.len() as f64;
    let mean = rets.iter().sum::<f64>() / n;
    let sd = (rets.iter().map(|x| (x - mean) * (x - mean)).sum::<f64>() / (n - 1.0)).sqrt();
    let vol: f64 = r
        .risk
        .annualized_volatility_pct
        .clone()
        .unwrap()
        .parse()
        .unwrap();
    assert!((vol - sd * 252f64.sqrt() * 100.0).abs() < 0.01, "{vol}");
    let sharpe: f64 = r.risk.sharpe.clone().unwrap().parse().unwrap();
    assert!(
        (sharpe - mean / sd * 252f64.sqrt()).abs() < 0.001,
        "{sharpe}"
    );
    let downside = (rets.iter().map(|x| x.min(0.0) * x.min(0.0)).sum::<f64>() / n).sqrt();
    let sortino: f64 = r.risk.sortino.clone().unwrap().parse().unwrap();
    assert!(
        (sortino - mean / downside * 252f64.sqrt()).abs() < 0.001,
        "{sortino}"
    );
}

// ---------------------------------------------------------------- allocation

fn pos(
    account: &str,
    ticker: &str,
    kind: &str,
    sector: &str,
    qty: &str,
    price: &str,
    cur: &str,
) -> PositionSnapshot {
    PositionSnapshot {
        account_key: account.into(),
        date: "2026-03-01".into(),
        ticker: ticker.into(),
        venue: "MOEX".into(),
        instrument_type: kind.into(),
        sector: sector.into(),
        quantity: d(qty),
        price: Some(d(price)),
        avg_price: None,
        currency: cur.into(),
        market_value: None,
    }
}

#[test]
fn allocation_weights_sum_to_100_and_missing_sector_is_other() {
    let data = AnalyticsData {
        nav: vec![
            nav(A, "2026-03-01", "1000", "RUB"),
            nav(B, "2026-03-01", "500", "RUB"),
        ],
        positions: vec![
            pos(A, "SBER", "share", "Финансы", "10", "30", "RUB"),
            pos(A, "SU26", "bond", "", "1", "600", "RUB"),
            pos(B, "GAZP", "share", "Энергетика", "2", "100", "RUB"),
        ],
        cash: vec![
            CashSnapshot {
                account_key: A.into(),
                date: "2026-03-01".into(),
                currency: "RUB".into(),
                amount: d("100"),
            },
            CashSnapshot {
                account_key: B.into(),
                date: "2026-03-01".into(),
                currency: "RUB".into(),
                amount: d("300"),
            },
        ],
        ..Default::default()
    };
    let mut q = query(&[A, B]);
    q.top_n = 2;
    let r = compute_report(&data, &q);
    let a = &r.allocation;
    for g in [
        &a.by_asset_class,
        &a.by_sector,
        &a.by_currency,
        &a.by_account,
        &a.by_broker,
        &a.by_ticker,
    ] {
        assert!(g.complete, "{}", g.dimension);
        let sum: Decimal = g
            .items
            .iter()
            .map(|i| d(i.weight_pct.as_deref().unwrap()))
            .sum();
        assert_eq!(sum, d("100"), "{}", g.dimension);
        assert_eq!(g.total.as_deref(), Some("1500.00"), "{}", g.dimension);
    }
    let sector_other = a
        .by_sector
        .items
        .iter()
        .find(|i| i.key == "Прочее")
        .unwrap();
    assert_eq!(sector_other.value.as_deref(), Some("600.00"));
    let brokers: Vec<&str> = a.by_broker.items.iter().map(|i| i.key.as_str()).collect();
    assert!(brokers.contains(&"tinvest") && brokers.contains(&"finam"));
    // HHI over instruments: 300, 600, 200 of 1100 → (3/11)^2 + (6/11)^2 + (2/11)^2 = 49/121 ≈ 0.404959
    let hhi: f64 = a.hhi.clone().unwrap().parse().unwrap();
    assert!((hhi - 49.0 / 121.0).abs() < 1e-5, "{hhi}");
    // top-2 = 900/1100
    assert_eq!(a.top_n_weight_pct.as_deref(), Some("81.8182"));
}

#[test]
fn multi_currency_without_fx_is_reported_not_fabricated() {
    let data = AnalyticsData {
        nav: vec![
            nav(A, "2026-03-01", "1000", "RUB"),
            nav(B, "2026-03-01", "100", "USD"),
            nav(A, "2026-03-02", "1010", "RUB"),
            nav(B, "2026-03-02", "100", "USD"),
        ],
        positions: vec![pos(B, "AAPL", "share", "", "1", "100", "USD")],
        ..Default::default()
    };
    let r = compute_report(&data, &query(&[A, B]));
    assert!(!r.fx_complete);
    assert!(r
        .missing_fx
        .iter()
        .any(|m| m.currency == "USD" && m.base_currency == "RUB"));
    assert!(r.twr_pct.value.is_none());
    assert_eq!(r.twr_pct.reason.as_deref(), Some("incompleteData"));
    assert!(!r.allocation.by_asset_class.complete);
    assert!(r.allocation.by_asset_class.total.is_none());
    // Currency grouping still shows native values.
    assert!(r
        .allocation
        .by_currency
        .items
        .iter()
        .any(|i| i.key == "USD"));

    // With an FX rate the conversion is applied.
    let mut with_fx = data;
    with_fx.fx = vec![FxRate {
        date: "2026-02-01".into(),
        base: "USD".into(),
        quote: "RUB".into(),
        rate: d("90"),
        source: "test".into(),
    }];
    let r = compute_report(&with_fx, &query(&[A, B]));
    assert!(r.fx_complete, "{:?}", r.missing_fx);
    assert_eq!(r.nav_end.as_deref(), Some("10010.00"));
    assert_eq!(
        r.allocation.by_asset_class.total.as_deref(),
        Some("9000.00")
    );
}

#[test]
fn accounts_are_isolated_in_reports() {
    let data = AnalyticsData {
        nav: vec![
            nav(A, "2026-01-01", "100", "RUB"),
            nav(A, "2026-01-02", "110", "RUB"),
            nav(B, "2026-01-01", "100", "RUB"),
            nav(B, "2026-01-02", "50", "RUB"),
        ],
        ..Default::default()
    };
    assert_eq!(
        compute_report(&data, &query(&[A])).twr_pct.value.as_deref(),
        Some("10")
    );
    assert_eq!(
        compute_report(&data, &query(&[B])).twr_pct.value.as_deref(),
        Some("-50")
    );
    // Aggregate: 200 → 160 = −20%
    assert_eq!(
        compute_report(&data, &query(&[A, B]))
            .twr_pct
            .value
            .as_deref(),
        Some("-20")
    );
}

#[test]
fn period_filter_uses_snapshot_before_from_as_baseline() {
    let data = AnalyticsData {
        nav: vec![
            nav(A, "2026-01-01", "100", "RUB"),
            nav(A, "2026-02-01", "110", "RUB"),
            nav(A, "2026-03-01", "121", "RUB"),
        ],
        ..Default::default()
    };
    let mut q = query(&[A]);
    q.from = desk_analytics::dates::parse_date("2026-02-15");
    let r = compute_report(&data, &q);
    assert_eq!(r.period.start_snapshot.as_deref(), Some("2026-02-01"));
    assert_eq!(r.twr_pct.value.as_deref(), Some("10"));
}

#[test]
fn benchmark_comparison_when_series_present() {
    let data = AnalyticsData {
        nav: vec![
            nav(A, "2026-01-01", "100", "RUB"),
            nav(A, "2026-02-01", "110", "RUB"),
        ],
        benchmarks: vec![
            BenchmarkPoint {
                series_id: "IMOEX".into(),
                date: "2026-01-01".into(),
                value: d("3000"),
            },
            BenchmarkPoint {
                series_id: "IMOEX".into(),
                date: "2026-02-01".into(),
                value: d("3150"),
            },
        ],
        ..Default::default()
    };
    let mut q = query(&[A]);
    q.benchmark = Some("imoex".into());
    let r = compute_report(&data, &q);
    let b = r.benchmark.unwrap();
    assert_eq!(b.benchmark_return_pct.as_deref(), Some("5"));
    assert_eq!(b.excess_return_pct.as_deref(), Some("5"));
}

#[test]
fn colon_finam_account_id_is_stored_and_attributed_to_finam() {
    // v2.0.1: accountKey "finam-live:finam:TRQD05:123456" keeps the broker segment.
    const C: &str = "finam-live:finam:TRQD05:123456";
    let s = AnalyticsStore::memory().unwrap();
    s.record_snapshot(&nav(C, "2026-03-01", "500", "RUB"), &[], &[])
        .unwrap();
    s.record_snapshot(&nav(A, "2026-03-01", "1000", "RUB"), &[], &[])
        .unwrap();
    let only = s.nav_snapshots(Some(&[C.to_string()])).unwrap();
    assert_eq!(only.len(), 1);
    assert_eq!(only[0].account_key, C);
    assert!(s.known_account_keys().unwrap().contains(&C.to_string()));

    let data = AnalyticsData {
        nav: vec![
            nav(A, "2026-03-01", "1000", "RUB"),
            nav(C, "2026-03-01", "500", "RUB"),
        ],
        positions: vec![
            pos(A, "SBER", "share", "Финансы", "10", "100", "RUB"),
            pos(C, "GAZP", "share", "Энергетика", "5", "100", "RUB"),
        ],
        ..Default::default()
    };
    let report = compute_report(&data, &query(&[A, C]));
    let brokers: Vec<&str> = report
        .allocation
        .by_broker
        .items
        .iter()
        .map(|i| i.key.as_str())
        .collect();
    assert!(brokers.contains(&"finam"), "{brokers:?}");
    assert!(brokers.contains(&"tinvest"), "{brokers:?}");
    let accounts: Vec<&str> = report
        .allocation
        .by_account
        .items
        .iter()
        .map(|i| i.key.as_str())
        .collect();
    assert!(accounts.contains(&C), "{accounts:?}");
}
