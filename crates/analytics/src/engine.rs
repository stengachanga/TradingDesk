//! Deterministic portfolio analytics (V2-6).
//!
//! Conventions (documented in docs/spec-ru.md, V2-6):
//! - **TWR**: sub-periods are delimited by consecutive NAV snapshots. External
//!   flows (deposit, withdrawal, securities in/out) dated in `(d_prev, d_cur]`
//!   are assumed to happen at the end of the sub-period:
//!   `r = (NAV_cur − CF) / NAV_prev − 1`. `TWR = Π(1 + r) − 1`.
//! - **MWR / XIRR**: investor cash flows — `−NAV_start` at the first snapshot,
//!   `−CF` for each external flow, `+NAV_end` at the last snapshot. Annual rate
//!   with actual/365 day count, solved by Newton–Raphson with a bisection fallback.
//! - **Realized P&L**: FIFO lots per `(accountKey, instrument)`. Lot cost is the
//!   cash paid (`|amount|` + embedded fee). Sale proceeds are `amount` − embedded fee.
//! - **Unrealized P&L**: latest position market value − FIFO cost of the remaining
//!   lots; if the FIFO quantity does not match the snapshot quantity (history
//!   incomplete), broker average price from the snapshot is used.
//! - **Drawdown** is measured on the TWR index (cash-flow neutral), not raw NAV.
//! - **Risk**: daily returns of the TWR index, sample standard deviation,
//!   annualized with √252, risk-free rate 0. Needs ≥ 20 daily returns.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

use chrono::NaiveDate;
use rust_decimal::prelude::ToPrimitive;
use rust_decimal::Decimal;
use serde::Serialize;

use crate::dates::*;
use crate::model::*;

pub const MIN_RISK_RETURNS: usize = 20;
pub const OTHER_SECTOR: &str = "Прочее";

#[derive(Clone, Debug, Default)]
pub struct AnalyticsQuery {
    /// Selected accounts. Empty = no accounts.
    pub account_keys: Vec<String>,
    pub from: Option<NaiveDate>,
    pub to: Option<NaiveDate>,
    pub base_currency: String,
    pub benchmark: Option<String>,
    pub top_n: usize,
}

#[derive(Clone, Debug, Default)]
pub struct AnalyticsData {
    pub operations: Vec<OperationRecord>,
    pub nav: Vec<NavSnapshot>,
    pub positions: Vec<PositionSnapshot>,
    pub cash: Vec<CashSnapshot>,
    pub fx: Vec<FxRate>,
    pub benchmarks: Vec<BenchmarkPoint>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Metric {
    pub value: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

impl Metric {
    fn some(v: String) -> Self {
        Self {
            value: Some(v),
            reason: None,
        }
    }
    fn none(reason: &str) -> Self {
        Self {
            value: None,
            reason: Some(reason.to_string()),
        }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FxMissing {
    pub currency: String,
    pub base_currency: String,
    pub date: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EquityPoint {
    pub date: String,
    pub nav: Option<String>,
    pub external_flow: String,
    pub period_return: Option<String>,
    pub twr_index: Option<String>,
    pub drawdown_pct: Option<String>,
    pub complete: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Drawdown {
    pub max_drawdown_pct: Option<String>,
    pub peak_date: Option<String>,
    pub trough_date: Option<String>,
    pub recovery_date: Option<String>,
    pub recovered: bool,
    /// Days from peak to recovery, or from peak to the last point if not recovered.
    pub duration_days: Option<i64>,
    pub current_drawdown_pct: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RiskMetrics {
    pub observations: usize,
    pub annualized_volatility_pct: Option<String>,
    pub sharpe: Option<String>,
    pub sortino: Option<String>,
    pub risk_free_rate_pct: String,
    pub annualization_days: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PnlInstrument {
    pub account_key: String,
    pub instrument: String,
    pub ticker: String,
    pub venue: String,
    pub currency: String,
    pub realized_pnl: String,
    pub unrealized_pnl: Option<String>,
    pub unrealized_method: Option<String>,
    pub quantity_open: String,
    pub cost_basis_open: String,
    pub market_value: Option<String>,
    pub dividends: String,
    pub coupons: String,
    pub fees: String,
    pub taxes: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CurrencyBreakdown {
    pub currency: String,
    pub realized_pnl: String,
    pub unrealized_pnl: String,
    pub dividends: String,
    pub coupons: String,
    pub fees: String,
    pub taxes: String,
    pub other_income: String,
    pub net_income: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PnlReport {
    pub method: &'static str,
    pub by_currency: Vec<CurrencyBreakdown>,
    pub instruments: Vec<PnlInstrument>,
    pub top_winners: Vec<PnlInstrument>,
    pub top_losers: Vec<PnlInstrument>,
    pub unmatched_sell_quantity: String,
    pub notes: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AllocationSlice {
    pub key: String,
    pub label: String,
    pub value: Option<String>,
    pub weight_pct: Option<String>,
    pub currency: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AllocationGroup {
    pub dimension: String,
    pub items: Vec<AllocationSlice>,
    pub total: Option<String>,
    pub weight_sum_pct: Option<String>,
    pub complete: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AllocationReport {
    pub as_of: Option<String>,
    pub base_currency: String,
    pub by_asset_class: AllocationGroup,
    pub by_sector: AllocationGroup,
    pub by_currency: AllocationGroup,
    pub by_account: AllocationGroup,
    pub by_broker: AllocationGroup,
    pub by_ticker: AllocationGroup,
    /// Herfindahl–Hirschman index over instruments (cash excluded), 0..1.
    pub hhi: Option<String>,
    pub top_n: usize,
    pub top_n_weight_pct: Option<String>,
    pub positions_count: usize,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BenchmarkComparison {
    pub series_id: String,
    pub benchmark_return_pct: Option<String>,
    pub excess_return_pct: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PeriodInfo {
    pub from: Option<String>,
    pub to: Option<String>,
    pub start_snapshot: Option<String>,
    pub end_snapshot: Option<String>,
    pub days: Option<i64>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AnalyticsReport {
    pub account_keys: Vec<String>,
    pub base_currency: String,
    pub period: PeriodInfo,
    pub nav_start: Option<String>,
    pub nav_end: Option<String>,
    pub net_external_flow: String,
    pub absolute_pnl: Option<String>,
    pub twr_pct: Metric,
    pub twr_annualized_pct: Metric,
    pub mwr_pct: Metric,
    pub equity_curve: Vec<EquityPoint>,
    pub drawdown: Drawdown,
    pub risk: RiskMetrics,
    pub pnl: PnlReport,
    pub allocation: AllocationReport,
    pub benchmark: Option<BenchmarkComparison>,
    pub fx_complete: bool,
    pub missing_fx: Vec<FxMissing>,
    pub notes: Vec<String>,
}

// ---------------------------------------------------------------- FX

struct FxTable<'a> {
    rates: &'a [FxRate],
}

impl<'a> FxTable<'a> {
    fn direct(&self, base: &str, quote: &str, date: &str) -> Option<Decimal> {
        self.rates
            .iter()
            .filter(|r| {
                r.base == base && r.quote == quote && r.date.as_str() <= date && !r.rate.is_zero()
            })
            .max_by(|a, b| a.date.cmp(&b.date))
            .map(|r| r.rate)
    }

    /// Units of `to` per one unit of `from` on or before `date`.
    fn rate(&self, from: &str, to: &str, date: &str) -> Option<Decimal> {
        if from.eq_ignore_ascii_case(to) {
            return Some(Decimal::ONE);
        }
        let from = from.to_ascii_uppercase();
        let to = to.to_ascii_uppercase();
        if let Some(r) = self.direct(&from, &to, date) {
            return Some(r);
        }
        if let Some(r) = self.direct(&to, &from, date) {
            return Decimal::ONE.checked_div(r);
        }
        // Cross via RUB.
        for pivot in ["RUB", "USD"] {
            if pivot == from || pivot == to {
                continue;
            }
            if let (Some(a), Some(b)) = (
                self.rate_no_cross(&from, pivot, date),
                self.rate_no_cross(pivot, &to, date),
            ) {
                return Some(a * b);
            }
        }
        None
    }

    fn rate_no_cross(&self, from: &str, to: &str, date: &str) -> Option<Decimal> {
        if let Some(r) = self.direct(from, to, date) {
            return Some(r);
        }
        self.direct(to, from, date)
            .and_then(|r| Decimal::ONE.checked_div(r))
    }
}

// ---------------------------------------------------------------- helpers

fn broker_of(account_key: &str) -> String {
    account_key.split(':').nth(1).unwrap_or("").to_string()
}

fn in_scope(keys: &[String], key: &str) -> bool {
    keys.iter().any(|k| k == key)
}

fn asset_class_label(kind: &str) -> (&'static str, &'static str) {
    match kind.to_ascii_lowercase().as_str() {
        "share" | "stock" | "equity" => ("share", "Акции"),
        "bond" => ("bond", "Облигации"),
        "etf" | "fund" => ("etf", "Фонды"),
        "currency" => ("currency", "Валюта"),
        "futures" | "future" => ("futures", "Фьючерсы"),
        "option" => ("option", "Опционы"),
        "cash" => ("cash", "Денежные средства"),
        _ => ("other", "Прочее"),
    }
}

struct Converter<'a, 'b> {
    fx: &'a FxTable<'b>,
    base: String,
    missing: BTreeSet<(String, String)>,
}

impl Converter<'_, '_> {
    fn convert(&mut self, amount: Decimal, currency: &str, date: &str) -> Option<Decimal> {
        let cur = if currency.trim().is_empty() {
            self.base.clone()
        } else {
            currency.to_ascii_uppercase()
        };
        match self.fx.rate(&cur, &self.base, date) {
            Some(r) => Some(amount * r),
            None => {
                if !amount.is_zero() {
                    self.missing.insert((cur, date.to_string()));
                }
                None
            }
        }
    }
}

// ---------------------------------------------------------------- main

pub fn compute_report(data: &AnalyticsData, query: &AnalyticsQuery) -> AnalyticsReport {
    let base = if query.base_currency.trim().is_empty() {
        "RUB".to_string()
    } else {
        query.base_currency.trim().to_ascii_uppercase()
    };
    let keys = query.account_keys.clone();
    let fx = FxTable { rates: &data.fx };
    let mut conv = Converter {
        fx: &fx,
        base: base.clone(),
        missing: BTreeSet::new(),
    };
    let mut notes = Vec::new();

    let ops: Vec<&OperationRecord> = data
        .operations
        .iter()
        .filter(|o| in_scope(&keys, &o.account_key))
        .collect();
    let navs: Vec<&NavSnapshot> = data
        .nav
        .iter()
        .filter(|n| in_scope(&keys, &n.account_key))
        .collect();

    // Date range.
    let to = query.to;
    let from = query.from;

    // Snapshot dates per account.
    let mut by_account: BTreeMap<String, Vec<&NavSnapshot>> = BTreeMap::new();
    for n in &navs {
        by_account.entry(n.account_key.clone()).or_default().push(n);
    }
    for v in by_account.values_mut() {
        v.sort_by(|a, b| a.date.cmp(&b.date));
    }

    // All snapshot dates within [from, to]; plus the last snapshot before `from` as the start point.
    let mut dates: BTreeSet<String> = BTreeSet::new();
    let mut baseline: Option<String> = None;
    for n in &navs {
        let Some(d) = parse_date(&n.date) else {
            continue;
        };
        if to.is_some_and(|t| d > t) {
            continue;
        }
        if from.is_some_and(|f| d < f) {
            if baseline.as_ref().is_none_or(|b| n.date > *b) {
                baseline = Some(n.date.clone());
            }
            continue;
        }
        dates.insert(n.date.clone());
    }
    if let Some(b) = &baseline {
        dates.insert(b.clone());
    }
    let dates: Vec<String> = dates.into_iter().collect();

    // Aggregate NAV per date with forward fill per account.
    let mut curve: Vec<(String, Option<Decimal>, Decimal, bool)> = Vec::new(); // date, nav, flow, complete
    let mut prev_date: Option<String> = None;
    for date in &dates {
        let mut total = Decimal::ZERO;
        let mut complete = true;
        for (account, snaps) in &by_account {
            let latest = snaps.iter().rfind(|s| s.date.as_str() <= date.as_str());
            let Some(s) = latest else {
                // Account has no snapshot yet: before its first snapshot it contributes nothing,
                // unless it already had operations (then history is incomplete).
                let had_ops = ops
                    .iter()
                    .any(|o| &o.account_key == account && o.date() <= date.as_str());
                if had_ops {
                    complete = false;
                }
                continue;
            };
            match conv.convert(s.nav, &s.currency, date) {
                Some(v) => total += v,
                None => complete = false,
            }
        }
        // External flows in (prev_date, date].
        let mut flow = Decimal::ZERO;
        if let Some(prev) = &prev_date {
            for o in &ops {
                if !o.kind.is_external() {
                    continue;
                }
                let d = o.date();
                if d > prev.as_str() && d <= date.as_str() {
                    let signed = external_signed(o);
                    match conv.convert(signed, &o.currency, d) {
                        Some(v) => flow += v,
                        None => complete = false,
                    }
                }
            }
        }
        curve.push((
            date.clone(),
            if complete { Some(total) } else { None },
            flow,
            complete,
        ));
        prev_date = Some(date.clone());
    }

    // TWR and index.
    let mut points: Vec<EquityPoint> = Vec::new();
    let mut growth = Decimal::ONE;
    let mut index_ok = true;
    let mut returns: Vec<(String, f64)> = Vec::new();
    for (i, (date, nav, flow, complete)) in curve.iter().enumerate() {
        let mut period_return = None;
        if i > 0 {
            let prev_nav = curve[i - 1].1;
            match (prev_nav, nav) {
                (Some(p), Some(c)) if !p.is_zero() => {
                    let r = (c - flow) / p - Decimal::ONE;
                    period_return = Some(r);
                    growth *= Decimal::ONE + r;
                }
                (Some(p), Some(c)) if p.is_zero() && !flow.is_zero() && flow.is_sign_positive() => {
                    // Capital entered an empty account: return relative to the inflow.
                    let r = (c - flow) / *flow;
                    period_return = Some(r);
                    growth *= Decimal::ONE + r;
                }
                (Some(p), Some(_)) if p.is_zero() => {}
                _ => index_ok = false,
            }
            if period_return.is_none() && !complete {
                index_ok = false;
            }
            if let Some(r) = period_return.and_then(|r| r.to_f64()) {
                returns.push((date.clone(), r));
            }
        }
        let index = if index_ok { Some(growth) } else { None };
        points.push(EquityPoint {
            date: date.clone(),
            nav: nav.map(money_str),
            external_flow: money_str(*flow),
            period_return: period_return.map(|r| pct_str(r * Decimal::ONE_HUNDRED)),
            twr_index: index.map(ratio_str),
            drawdown_pct: None,
            complete: *complete,
        });
    }

    let periods = points.iter().skip(1).count();
    let twr = if periods == 0 {
        Metric::none(if points.is_empty() {
            "noSnapshots"
        } else {
            "insufficientHistory"
        })
    } else if !index_ok {
        Metric::none("incompleteData")
    } else {
        Metric::some(pct_str((growth - Decimal::ONE) * Decimal::ONE_HUNDRED))
    };

    let start_date = dates.first().cloned();
    let end_date = dates.last().cloned();
    let days = match (&start_date, &end_date) {
        (Some(a), Some(b)) => Some(days_between(parse_date(a).unwrap(), parse_date(b).unwrap())),
        _ => None,
    };

    let twr_annualized = match (twr.value.as_ref(), days) {
        (Some(_), Some(d)) if d >= 365 => {
            let g = growth.to_f64().unwrap_or(0.0);
            if g <= 0.0 {
                Metric::none("nonPositiveGrowth")
            } else {
                match round_f64((g.powf(365.0 / d as f64) - 1.0) * 100.0, 4) {
                    Some(v) => Metric::some(dec_str(v)),
                    None => Metric::none("overflow"),
                }
            }
        }
        (Some(_), _) => Metric::none("periodShorterThanYear"),
        _ => Metric::none(twr.reason.as_deref().unwrap_or("insufficientHistory")),
    };

    // Net external flows within the period (after the start snapshot).
    let mut net_flow = Decimal::ZERO;
    for (_, _, f, _) in curve.iter().skip(1) {
        net_flow += f;
    }
    let nav_start = curve.first().and_then(|c| c.1);
    let nav_end = curve.last().and_then(|c| c.1);
    let absolute = match (nav_start, nav_end) {
        (Some(s), Some(e)) if curve.len() >= 2 && index_ok => Some(e - s - net_flow),
        _ => None,
    };

    // MWR / XIRR.
    let mwr = compute_mwr(
        &curve,
        &ops,
        &mut conv,
        start_date.as_deref(),
        end_date.as_deref(),
        days,
    );

    // Drawdown on TWR index.
    let drawdown = compute_drawdown(&mut points);

    // Risk.
    let risk = compute_risk(&returns, index_ok);

    // P&L.
    let pnl = compute_pnl(data, &keys, &ops, to.map(fmt_date).as_deref(), &mut notes);

    // Allocation.
    let allocation = compute_allocation(
        data,
        &keys,
        &base,
        &fx,
        to.map(fmt_date).as_deref(),
        query.top_n.max(1),
        &mut conv,
    );

    // Benchmark.
    let benchmark = query.benchmark.as_ref().map(|id| {
        let series: Vec<&BenchmarkPoint> = data
            .benchmarks
            .iter()
            .filter(|b| b.series_id.eq_ignore_ascii_case(id))
            .collect();
        let value_at = |d: &str| {
            series
                .iter()
                .rfind(|b| b.date.as_str() <= d)
                .map(|b| b.value)
        };
        match (&start_date, &end_date) {
            (Some(s), Some(e)) if s != e => match (value_at(s), value_at(e)) {
                (Some(a), Some(b)) if !a.is_zero() => {
                    let br = (b / a - Decimal::ONE) * Decimal::ONE_HUNDRED;
                    let excess = twr
                        .value
                        .as_ref()
                        .and_then(|t| parse_decimal(t))
                        .map(|t| t - br);
                    BenchmarkComparison {
                        series_id: id.to_ascii_uppercase(),
                        benchmark_return_pct: Some(pct_str(br)),
                        excess_return_pct: excess.map(pct_str),
                        reason: None,
                    }
                }
                _ => BenchmarkComparison {
                    series_id: id.to_ascii_uppercase(),
                    benchmark_return_pct: None,
                    excess_return_pct: None,
                    reason: Some("noBenchmarkData".into()),
                },
            },
            _ => BenchmarkComparison {
                series_id: id.to_ascii_uppercase(),
                benchmark_return_pct: None,
                excess_return_pct: None,
                reason: Some("insufficientHistory".into()),
            },
        }
    });

    if curve.iter().any(|c| !c.3) {
        notes.push("Часть снимков или потоков не пересчитана в базовую валюту или отсутствует; TWR и кривая помечены как неполные.".into());
    }
    if points.len() == 1 {
        notes.push("Есть только один снимок NAV: для доходности нужно минимум два.".into());
    }
    if points.is_empty() {
        notes.push("Нет снимков NAV: выполните синхронизацию аналитики.".into());
    }

    let missing_fx: Vec<FxMissing> = conv
        .missing
        .iter()
        .map(|(c, d)| FxMissing {
            currency: c.clone(),
            base_currency: base.clone(),
            date: d.clone(),
        })
        .collect();

    AnalyticsReport {
        account_keys: keys,
        base_currency: base,
        period: PeriodInfo {
            from: from.map(fmt_date),
            to: to.map(fmt_date),
            start_snapshot: start_date,
            end_snapshot: end_date,
            days,
        },
        nav_start: nav_start.map(money_str),
        nav_end: nav_end.map(money_str),
        net_external_flow: money_str(net_flow),
        absolute_pnl: absolute.map(money_str),
        twr_pct: twr,
        twr_annualized_pct: twr_annualized,
        mwr_pct: mwr,
        equity_curve: points,
        drawdown,
        risk,
        pnl,
        allocation,
        benchmark,
        fx_complete: missing_fx.is_empty(),
        missing_fx,
        notes,
    }
}

/// External flow from the portfolio perspective: positive = capital added.
fn external_signed(o: &OperationRecord) -> Decimal {
    match o.kind {
        OpKind::Deposit => o.amount.abs(),
        OpKind::Withdrawal => -o.amount.abs(),
        OpKind::SecuritiesIn => o.amount.abs(),
        OpKind::SecuritiesOut => -o.amount.abs(),
        _ => Decimal::ZERO,
    }
}

fn compute_mwr(
    curve: &[(String, Option<Decimal>, Decimal, bool)],
    ops: &[&OperationRecord],
    conv: &mut Converter,
    start: Option<&str>,
    end: Option<&str>,
    days: Option<i64>,
) -> Metric {
    if curve.len() < 2 {
        return Metric::none(if curve.is_empty() {
            "noSnapshots"
        } else {
            "insufficientHistory"
        });
    }
    let (Some(start), Some(end)) = (start, end) else {
        return Metric::none("insufficientHistory");
    };
    if days.unwrap_or(0) < 1 {
        return Metric::none("periodTooShort");
    }
    if curve.iter().any(|c| !c.3) {
        return Metric::none("incompleteData");
    }
    let (Some(nav_start), Some(nav_end)) = (
        curve.first().and_then(|c| c.1),
        curve.last().and_then(|c| c.1),
    ) else {
        return Metric::none("incompleteData");
    };
    let s_date = parse_date(start).unwrap();
    let mut flows: Vec<(f64, f64)> = Vec::new();
    if !nav_start.is_zero() {
        flows.push((0.0, -nav_start.to_f64().unwrap_or(0.0)));
    }
    for o in ops {
        if !o.kind.is_external() {
            continue;
        }
        let d = o.date();
        if d > start && d <= end {
            let Some(v) = conv.convert(external_signed(o), &o.currency, d) else {
                return Metric::none("missingFxRate");
            };
            let t = days_between(s_date, parse_date(d).unwrap()) as f64;
            flows.push((t, -v.to_f64().unwrap_or(0.0)));
        }
    }
    let total_days = days.unwrap_or(0) as f64;
    flows.push((total_days, nav_end.to_f64().unwrap_or(0.0)));
    let has_pos = flows.iter().any(|f| f.1 > 0.0);
    let has_neg = flows.iter().any(|f| f.1 < 0.0);
    if !(has_pos && has_neg) {
        return Metric::none("noSignChange");
    }
    match xirr(&flows) {
        Some(r) => match round_f64(r * 100.0, 4) {
            Some(v) => Metric::some(dec_str(v)),
            None => Metric::none("didNotConverge"),
        },
        None => Metric::none("didNotConverge"),
    }
}

/// Annual XIRR for flows (days from start, amount), actual/365.
/// Solved in the continuously compounded rate `x = ln(1 + r)`, which keeps the
/// equation well scaled for short periods with large annualized rates:
/// Newton–Raphson, then bisection over a wide bracket.
pub fn xirr(flows: &[(f64, f64)]) -> Option<f64> {
    let f = |x: f64| -> f64 { flows.iter().map(|(t, a)| a * (-x * t / 365.0).exp()).sum() };
    let df = |x: f64| -> f64 {
        flows
            .iter()
            .map(|(t, a)| -a * (t / 365.0) * (-x * t / 365.0).exp())
            .sum()
    };
    let scale = 1.0 + flows.iter().map(|v| v.1.abs()).sum::<f64>();
    let to_rate = |x: f64| -> Option<f64> {
        let r = x.exp() - 1.0;
        if r.is_finite() {
            Some(r)
        } else {
            None
        }
    };
    let mut x = 0.0953_f64;
    for _ in 0..100 {
        let fx = f(x);
        let d = df(x);
        if !fx.is_finite() || !d.is_finite() || d.abs() < 1e-14 {
            break;
        }
        let mut next = x - fx / d;
        // Damp very large steps.
        if (next - x).abs() > 50.0 {
            next = x + 50.0 * (next - x).signum();
        }
        if (next - x).abs() < 1e-12 {
            if f(next).abs() < 1e-9 * scale {
                return to_rate(next);
            }
            break;
        }
        x = next;
    }
    let mut lo = -100.0_f64;
    let mut hi = 100.0_f64;
    let f_lo = f(lo);
    let f_hi = f(hi);
    if !f_lo.is_finite() || !f_hi.is_finite() || f_lo.signum() == f_hi.signum() {
        return None;
    }
    for _ in 0..400 {
        let mid = (lo + hi) / 2.0;
        let f_mid = f(mid);
        if (hi - lo) < 1e-13 {
            return to_rate(mid);
        }
        if f_mid.signum() == f(lo).signum() {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    to_rate((lo + hi) / 2.0)
}

fn compute_drawdown(points: &mut [EquityPoint]) -> Drawdown {
    let series: Vec<(String, Decimal)> = points
        .iter()
        .filter_map(|p| {
            p.twr_index
                .as_ref()
                .and_then(|v| parse_decimal(v))
                .map(|v| (p.date.clone(), v))
        })
        .collect();
    if series.len() < 2 {
        return Drawdown {
            max_drawdown_pct: None,
            peak_date: None,
            trough_date: None,
            recovery_date: None,
            recovered: false,
            duration_days: None,
            current_drawdown_pct: None,
            reason: Some(if series.is_empty() {
                "noSnapshots".into()
            } else {
                "insufficientHistory".into()
            }),
        };
    }
    let mut peak = series[0].1;
    let mut peak_date = series[0].0.clone();
    let mut max_dd = Decimal::ZERO;
    let mut best: Option<(String, String, Decimal)> = None; // peak date, trough date, peak value
    for (date, v) in &series {
        if *v >= peak {
            peak = *v;
            peak_date = date.clone();
        }
        let dd = if peak.is_zero() {
            Decimal::ZERO
        } else {
            v / peak - Decimal::ONE
        };
        if dd < max_dd {
            max_dd = dd;
            best = Some((peak_date.clone(), date.clone(), peak));
        }
        if let Some(p) = points.iter_mut().find(|p| &p.date == date) {
            p.drawdown_pct = Some(pct_str(dd * Decimal::ONE_HUNDRED));
        }
    }
    let last = series.last().unwrap();
    let current = if peak.is_zero() {
        Decimal::ZERO
    } else {
        (last.1 / peak - Decimal::ONE) * Decimal::ONE_HUNDRED
    };
    let Some((pd, td, pv)) = best else {
        return Drawdown {
            max_drawdown_pct: Some("0".into()),
            peak_date: None,
            trough_date: None,
            recovery_date: None,
            recovered: true,
            duration_days: Some(0),
            current_drawdown_pct: Some(pct_str(current)),
            reason: None,
        };
    };
    let recovery = series
        .iter()
        .find(|(d, v)| d.as_str() > td.as_str() && *v >= pv)
        .map(|(d, _)| d.clone());
    let end = recovery.clone().unwrap_or_else(|| last.0.clone());
    let duration = days_between(parse_date(&pd).unwrap(), parse_date(&end).unwrap());
    Drawdown {
        max_drawdown_pct: Some(pct_str(max_dd * Decimal::ONE_HUNDRED)),
        peak_date: Some(pd),
        trough_date: Some(td),
        recovered: recovery.is_some(),
        recovery_date: recovery,
        duration_days: Some(duration),
        current_drawdown_pct: Some(pct_str(current)),
        reason: None,
    }
}

fn compute_risk(returns: &[(String, f64)], index_ok: bool) -> RiskMetrics {
    let n = returns.len();
    let base = RiskMetrics {
        observations: n,
        annualized_volatility_pct: None,
        sharpe: None,
        sortino: None,
        risk_free_rate_pct: "0".into(),
        annualization_days: 252,
        reason: None,
    };
    if !index_ok {
        return RiskMetrics {
            reason: Some("incompleteData".into()),
            ..base
        };
    }
    if n < MIN_RISK_RETURNS {
        return RiskMetrics {
            reason: Some("insufficientData".into()),
            ..base
        };
    }
    let xs: Vec<f64> = returns.iter().map(|r| r.1).collect();
    let mean = xs.iter().sum::<f64>() / n as f64;
    let var = xs.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (n as f64 - 1.0);
    let sd = var.sqrt();
    let ann = (252.0_f64).sqrt();
    let downside = (xs.iter().map(|x| x.min(0.0).powi(2)).sum::<f64>() / n as f64).sqrt();
    let vol = round_f64(sd * ann * 100.0, 4).map(dec_str);
    let sharpe = if sd > 0.0 {
        round_f64(mean / sd * ann, 4).map(dec_str)
    } else {
        None
    };
    let sortino = if downside > 0.0 {
        round_f64(mean / downside * ann, 4).map(dec_str)
    } else {
        None
    };
    let reason = if sd == 0.0 {
        Some("zeroVolatility".to_string())
    } else {
        None
    };
    RiskMetrics {
        annualized_volatility_pct: vol,
        sharpe,
        sortino,
        reason,
        ..base
    }
}

// ---------------------------------------------------------------- P&L (FIFO)

#[derive(Default)]
struct Lot {
    qty: Decimal,
    cost_per_unit: Decimal,
}

#[derive(Default)]
struct Book {
    lots: VecDeque<Lot>,
    realized: Decimal,
    dividends: Decimal,
    coupons: Decimal,
    fees: Decimal,
    taxes: Decimal,
    unmatched_sell: Decimal,
    currency: String,
    ticker: String,
    venue: String,
}

fn compute_pnl(
    data: &AnalyticsData,
    keys: &[String],
    ops: &[&OperationRecord],
    to: Option<&str>,
    notes: &mut Vec<String>,
) -> PnlReport {
    let mut books: BTreeMap<(String, String), Book> = BTreeMap::new();
    let mut income: BTreeMap<String, CurrencyBreakdown> = BTreeMap::new();
    let mut sorted: Vec<&&OperationRecord> = ops.iter().collect();
    sorted.sort_by(|a, b| {
        a.time
            .cmp(&b.time)
            .then(a.operation_id.cmp(&b.operation_id))
    });
    let mut other_income: HashMap<String, Decimal> = HashMap::new();

    let bucket = |income: &mut BTreeMap<String, CurrencyBreakdown>, cur: &str| -> () {
        income
            .entry(cur.to_string())
            .or_insert_with(|| CurrencyBreakdown {
                currency: cur.to_string(),
                realized_pnl: "0".into(),
                unrealized_pnl: "0".into(),
                dividends: "0".into(),
                coupons: "0".into(),
                fees: "0".into(),
                taxes: "0".into(),
                other_income: "0".into(),
                net_income: "0".into(),
            });
    };

    for o in sorted {
        if to.is_some_and(|t| o.date() > t) {
            continue;
        }
        let cur = o.currency.to_ascii_uppercase();
        bucket(&mut income, &cur);
        let key = (o.account_key.clone(), o.instrument_key());
        let fee = o.fee.abs();
        match o.kind {
            OpKind::Buy => {
                let qty = o.quantity.abs();
                let b = books.entry(key).or_default();
                b.currency = cur.clone();
                b.ticker = o.ticker.clone();
                b.venue = o.venue.clone();
                if !qty.is_zero() {
                    let cost = o.amount.abs() + fee;
                    b.lots.push_back(Lot {
                        qty,
                        cost_per_unit: cost / qty,
                    });
                }
                b.fees += fee;
            }
            OpKind::Sell | OpKind::Redemption => {
                let mut qty = o.quantity.abs();
                let proceeds_total = o.amount.abs() - fee;
                let sold = qty;
                let b = books.entry(key).or_default();
                b.currency = cur.clone();
                b.ticker = o.ticker.clone();
                b.venue = o.venue.clone();
                b.fees += fee;
                if qty.is_zero() {
                    // Redemption without quantity: treat payment as realized income.
                    b.realized += proceeds_total;
                    continue;
                }
                let per_unit = proceeds_total / sold;
                while qty > Decimal::ZERO {
                    let Some(front) = b.lots.front_mut() else {
                        break;
                    };
                    let take = qty.min(front.qty);
                    b.realized += take * (per_unit - front.cost_per_unit);
                    front.qty -= take;
                    qty -= take;
                    if front.qty.is_zero() {
                        b.lots.pop_front();
                    }
                }
                if qty > Decimal::ZERO {
                    b.unmatched_sell += qty;
                }
            }
            OpKind::SecuritiesIn => {
                let qty = o.quantity.abs();
                let b = books.entry(key).or_default();
                b.currency = cur.clone();
                b.ticker = o.ticker.clone();
                b.venue = o.venue.clone();
                if !qty.is_zero() {
                    b.lots.push_back(Lot {
                        qty,
                        cost_per_unit: o.amount.abs() / qty,
                    });
                }
            }
            OpKind::SecuritiesOut => {
                let mut qty = o.quantity.abs();
                let b = books.entry(key).or_default();
                while qty > Decimal::ZERO {
                    let Some(front) = b.lots.front_mut() else {
                        break;
                    };
                    let take = qty.min(front.qty);
                    front.qty -= take;
                    qty -= take;
                    if front.qty.is_zero() {
                        b.lots.pop_front();
                    }
                }
            }
            OpKind::Dividend => {
                let b = books.entry(key).or_default();
                b.currency = cur.clone();
                b.ticker = o.ticker.clone();
                b.venue = o.venue.clone();
                b.dividends += o.amount;
            }
            OpKind::Coupon => {
                let b = books.entry(key).or_default();
                b.currency = cur.clone();
                b.ticker = o.ticker.clone();
                b.venue = o.venue.clone();
                b.coupons += o.amount;
            }
            OpKind::Fee => {
                let b = books.entry(key).or_default();
                if b.currency.is_empty() {
                    b.currency = cur.clone();
                }
                b.fees += o.amount.abs();
            }
            OpKind::Tax => {
                let b = books.entry(key).or_default();
                if b.currency.is_empty() {
                    b.currency = cur.clone();
                }
                b.taxes += -o.amount; // refunds are positive payments → negative tax
            }
            OpKind::Other => {
                *other_income.entry(cur.clone()).or_default() += o.amount;
            }
            OpKind::Deposit | OpKind::Withdrawal => {}
        }
    }

    // Unrealized from latest positions.
    let mut unrealized_by_key: BTreeMap<
        (String, String),
        (Decimal, &'static str, Decimal, Decimal),
    > = BTreeMap::new();
    let positions: Vec<&PositionSnapshot> = data
        .positions
        .iter()
        .filter(|p| in_scope(keys, &p.account_key))
        .filter(|p| to.is_none_or(|t| p.date.as_str() <= t))
        .collect();
    for p in positions {
        if asset_class_label(&p.instrument_type).0 == "currency" {
            continue;
        }
        let instrument = format!("{}@{}", p.ticker, p.venue);
        let key = (p.account_key.clone(), instrument);
        let mv = p
            .market_value
            .or_else(|| p.price.map(|px| px * p.quantity))
            .unwrap_or(Decimal::ZERO);
        let book = books.get(&key);
        let fifo_qty: Decimal = book
            .map(|b| b.lots.iter().map(|l| l.qty).sum())
            .unwrap_or(Decimal::ZERO);
        let fifo_cost: Decimal = book
            .map(|b| b.lots.iter().map(|l| l.qty * l.cost_per_unit).sum())
            .unwrap_or(Decimal::ZERO);
        let (unreal, method, cost) =
            if book.is_some() && fifo_qty == p.quantity && !p.quantity.is_zero() {
                (mv - fifo_cost, "fifo", fifo_cost)
            } else if let Some(avg) = p.avg_price {
                (mv - avg * p.quantity, "brokerAverage", avg * p.quantity)
            } else if book.is_some() && !fifo_qty.is_zero() {
                let scaled = fifo_cost / fifo_qty * p.quantity;
                (mv - scaled, "fifoScaled", scaled)
            } else {
                (Decimal::ZERO, "unavailable", Decimal::ZERO)
            };
        books.entry(key.clone()).or_insert_with(|| Book {
            currency: p.currency.to_ascii_uppercase(),
            ticker: p.ticker.clone(),
            venue: p.venue.clone(),
            ..Default::default()
        });
        unrealized_by_key.insert(key, (unreal, method, p.quantity, cost));
    }

    let mut instruments = Vec::new();
    let mut unmatched = Decimal::ZERO;
    let mut totals: BTreeMap<String, [Decimal; 6]> = BTreeMap::new(); // realized, unreal, div, coup, fees, taxes
    for ((account, instrument), b) in &books {
        let cur = if b.currency.is_empty() {
            "RUB".to_string()
        } else {
            b.currency.clone()
        };
        let u = unrealized_by_key.get(&(account.clone(), instrument.clone()));
        let open_qty: Decimal = b.lots.iter().map(|l| l.qty).sum();
        let open_cost: Decimal = b.lots.iter().map(|l| l.qty * l.cost_per_unit).sum();
        unmatched += b.unmatched_sell;
        let t = totals.entry(cur.clone()).or_insert([Decimal::ZERO; 6]);
        t[0] += b.realized;
        t[1] += u.map(|x| x.0).unwrap_or(Decimal::ZERO);
        t[2] += b.dividends;
        t[3] += b.coupons;
        t[4] += b.fees;
        t[5] += b.taxes;
        let mv = data
            .positions
            .iter()
            .filter(|p| {
                &p.account_key == account && format!("{}@{}", p.ticker, p.venue) == *instrument
            })
            .max_by(|a, c| a.date.cmp(&c.date))
            .and_then(|p| p.market_value.or_else(|| p.price.map(|px| px * p.quantity)));
        instruments.push(PnlInstrument {
            account_key: account.clone(),
            instrument: instrument.clone(),
            ticker: b.ticker.clone(),
            venue: b.venue.clone(),
            currency: cur,
            realized_pnl: money_str(b.realized),
            unrealized_pnl: u.map(|x| money_str(x.0)),
            unrealized_method: u.map(|x| x.1.to_string()),
            quantity_open: dec_str(u.map(|x| x.2).unwrap_or(open_qty)),
            cost_basis_open: money_str(u.map(|x| x.3).unwrap_or(open_cost)),
            market_value: mv.map(money_str),
            dividends: money_str(b.dividends),
            coupons: money_str(b.coupons),
            fees: money_str(b.fees),
            taxes: money_str(b.taxes),
        });
    }

    let mut by_currency = Vec::new();
    let mut currencies: BTreeSet<String> = totals.keys().cloned().collect();
    currencies.extend(income.keys().cloned());
    currencies.extend(other_income.keys().cloned());
    for cur in currencies {
        let t = totals.get(&cur).copied().unwrap_or([Decimal::ZERO; 6]);
        let other = other_income.get(&cur).copied().unwrap_or(Decimal::ZERO);
        let net = t[0] + t[1] + t[2] + t[3] - t[4] - t[5] + other;
        by_currency.push(CurrencyBreakdown {
            currency: cur,
            realized_pnl: money_str(t[0]),
            unrealized_pnl: money_str(t[1]),
            dividends: money_str(t[2]),
            coupons: money_str(t[3]),
            fees: money_str(t[4]),
            taxes: money_str(t[5]),
            other_income: money_str(other),
            net_income: money_str(net),
        });
    }

    let total_of = |i: &PnlInstrument| -> Decimal {
        parse_decimal(&i.realized_pnl).unwrap_or_default()
            + i.unrealized_pnl
                .as_deref()
                .and_then(parse_decimal)
                .unwrap_or_default()
    };
    let mut ranked = instruments.clone();
    ranked.sort_by(|a, b| {
        total_of(b)
            .cmp(&total_of(a))
            .then(a.instrument.cmp(&b.instrument))
    });
    let top_winners: Vec<PnlInstrument> = ranked
        .iter()
        .filter(|i| total_of(i) > Decimal::ZERO)
        .take(5)
        .cloned()
        .collect();
    let mut losers: Vec<PnlInstrument> = ranked
        .iter()
        .filter(|i| total_of(i) < Decimal::ZERO)
        .cloned()
        .collect();
    losers.reverse();
    losers.truncate(5);

    let mut pnl_notes = Vec::new();
    if unmatched > Decimal::ZERO {
        pnl_notes.push(
            "Часть продаж не покрыта покупками в локальной истории (FIFO): их результат не учтён."
                .into(),
        );
    }
    let _ = notes;
    PnlReport {
        method: "fifo",
        by_currency,
        instruments,
        top_winners,
        top_losers: losers,
        unmatched_sell_quantity: dec_str(unmatched),
        notes: pnl_notes,
    }
}

// ---------------------------------------------------------------- allocation

struct Holding {
    account_key: String,
    key: String,
    label: String,
    class: String,
    sector: String,
    currency: String,
    value: Decimal,
    date: String,
    is_cash: bool,
}

fn compute_allocation(
    data: &AnalyticsData,
    keys: &[String],
    base: &str,
    fx: &FxTable,
    to: Option<&str>,
    top_n: usize,
    conv: &mut Converter,
) -> AllocationReport {
    let mut holdings: Vec<Holding> = Vec::new();
    let mut as_of: Option<String> = None;
    // Use only the latest snapshot date per account (positions passed in are already latest ≤ to).
    let mut latest: BTreeMap<String, String> = BTreeMap::new();
    for p in data
        .positions
        .iter()
        .filter(|p| in_scope(keys, &p.account_key))
    {
        if to.is_some_and(|t| p.date.as_str() > t) {
            continue;
        }
        let e = latest.entry(p.account_key.clone()).or_default();
        if p.date > *e {
            *e = p.date.clone();
        }
    }
    for c in data.cash.iter().filter(|c| in_scope(keys, &c.account_key)) {
        if to.is_some_and(|t| c.date.as_str() > t) {
            continue;
        }
        let e = latest.entry(c.account_key.clone()).or_default();
        if c.date > *e {
            *e = c.date.clone();
        }
    }
    for p in &data.positions {
        if latest.get(&p.account_key) != Some(&p.date) {
            continue;
        }
        if p.quantity.is_zero() {
            continue;
        }
        let (class, _) = asset_class_label(&p.instrument_type);
        if class == "currency" {
            // Currency positions are cash balances.
            let value = p
                .market_value
                .or_else(|| p.price.map(|px| px * p.quantity))
                .unwrap_or(p.quantity);
            holdings.push(Holding {
                account_key: p.account_key.clone(),
                key: format!("cash:{}", p.currency.to_ascii_uppercase()),
                label: format!("Денежные средства {}", p.currency.to_ascii_uppercase()),
                class: "cash".into(),
                sector: "cash".into(),
                currency: p.currency.to_ascii_uppercase(),
                value,
                date: p.date.clone(),
                is_cash: true,
            });
        } else {
            let value = p
                .market_value
                .or_else(|| p.price.map(|px| px * p.quantity))
                .unwrap_or(Decimal::ZERO);
            holdings.push(Holding {
                account_key: p.account_key.clone(),
                key: format!("{}@{}", p.ticker, p.venue),
                label: p.ticker.clone(),
                class: class.into(),
                sector: if p.sector.trim().is_empty() {
                    OTHER_SECTOR.into()
                } else {
                    p.sector.clone()
                },
                currency: p.currency.to_ascii_uppercase(),
                value,
                date: p.date.clone(),
                is_cash: false,
            });
        }
        if as_of.as_ref().is_none_or(|d| p.date > *d) {
            as_of = Some(p.date.clone());
        }
    }
    for c in &data.cash {
        if latest.get(&c.account_key) != Some(&c.date) || c.amount.is_zero() {
            continue;
        }
        let cur = c.currency.to_ascii_uppercase();
        // Skip cash if a currency position already represents it.
        if holdings.iter().any(|h| {
            h.is_cash
                && h.account_key == c.account_key
                && h.currency == cur
                && h.date == c.date
                && h.label.starts_with("Денежные средства")
                && h.key == format!("cash:{cur}")
                && data.positions.iter().any(|p| {
                    p.account_key == c.account_key
                        && p.date == c.date
                        && asset_class_label(&p.instrument_type).0 == "currency"
                        && p.currency.eq_ignore_ascii_case(&cur)
                })
        }) {
            continue;
        }
        holdings.push(Holding {
            account_key: c.account_key.clone(),
            key: format!("cash:{cur}"),
            label: format!("Денежные средства {cur}"),
            class: "cash".into(),
            sector: "cash".into(),
            currency: cur,
            value: c.amount,
            date: c.date.clone(),
            is_cash: true,
        });
        if as_of.as_ref().is_none_or(|d| c.date > *d) {
            as_of = Some(c.date.clone());
        }
    }

    // Convert to base.
    let mut converted: Vec<(&Holding, Option<Decimal>)> = Vec::new();
    for h in &holdings {
        let v = conv.convert(h.value, &h.currency, &h.date);
        converted.push((h, v));
    }
    let complete = converted.iter().all(|(_, v)| v.is_some());
    let total: Decimal = converted.iter().filter_map(|(_, v)| *v).sum();

    let group = |dimension: &str,
                 keyf: &dyn Fn(&Holding) -> (String, String),
                 with_currency: bool|
     -> AllocationGroup {
        let mut sums: BTreeMap<String, (String, Decimal, Option<String>)> = BTreeMap::new();
        let mut ok = complete;
        for (h, v) in &converted {
            let (k, label) = keyf(h);
            let e = sums.entry(k).or_insert((
                label,
                Decimal::ZERO,
                if with_currency {
                    Some(h.currency.clone())
                } else {
                    None
                },
            ));
            match v {
                Some(x) => e.1 += x,
                None => ok = false,
            }
        }
        let group_total: Decimal = sums.values().map(|s| s.1).sum();
        let mut items: Vec<AllocationSlice> = sums
            .into_iter()
            .map(|(k, (label, value, currency))| AllocationSlice {
                key: k,
                label,
                value: if ok { Some(money_str(value)) } else { None },
                weight_pct: if ok && !group_total.is_zero() {
                    Some(pct_str(value / group_total * Decimal::ONE_HUNDRED))
                } else {
                    None
                },
                currency,
            })
            .collect();
        items.sort_by(|a, b| {
            let av = a
                .value
                .as_deref()
                .and_then(parse_decimal)
                .unwrap_or_default();
            let bv = b
                .value
                .as_deref()
                .and_then(parse_decimal)
                .unwrap_or_default();
            bv.cmp(&av).then(a.key.cmp(&b.key))
        });
        // Make rounded weights sum to exactly 100 by adjusting the largest slice.
        let mut weight_sum = None;
        if ok && !group_total.is_zero() && !items.is_empty() {
            let sum: Decimal = items
                .iter()
                .filter_map(|i| i.weight_pct.as_deref().and_then(parse_decimal))
                .sum();
            let diff = Decimal::ONE_HUNDRED - sum;
            if !diff.is_zero() {
                if let Some(first) = items.first_mut() {
                    let w = first
                        .weight_pct
                        .as_deref()
                        .and_then(parse_decimal)
                        .unwrap_or_default()
                        + diff;
                    first.weight_pct = Some(pct_str(w));
                }
            }
            weight_sum = Some("100".to_string());
        }
        AllocationGroup {
            dimension: dimension.into(),
            items,
            total: if ok {
                Some(money_str(group_total))
            } else {
                None
            },
            weight_sum_pct: weight_sum,
            complete: ok,
        }
    };

    let by_asset_class = group(
        "assetClass",
        &|h| {
            let (_, label) = asset_class_label(&h.class);
            (h.class.clone(), label.to_string())
        },
        false,
    );
    let by_sector = group(
        "sector",
        &|h| {
            if h.is_cash {
                ("cash".into(), "Денежные средства".into())
            } else {
                (h.sector.clone(), h.sector.clone())
            }
        },
        false,
    );
    let by_currency = group(
        "currency",
        &|h| (h.currency.clone(), h.currency.clone()),
        true,
    );
    let by_account = group(
        "account",
        &|h| (h.account_key.clone(), h.account_key.clone()),
        false,
    );
    let by_broker = group(
        "broker",
        &|h| {
            let b = broker_of(&h.account_key);
            (b.clone(), b)
        },
        false,
    );
    let by_ticker = group("ticker", &|h| (h.key.clone(), h.label.clone()), false);

    // HHI and top-N over instruments, cash excluded.
    let mut inst: BTreeMap<String, Decimal> = BTreeMap::new();
    let mut inst_ok = true;
    for (h, v) in &converted {
        if h.is_cash {
            continue;
        }
        match v {
            Some(x) => *inst.entry(h.key.clone()).or_default() += x,
            None => inst_ok = false,
        }
    }
    let inst_total: Decimal = inst.values().copied().sum();
    let (hhi, top_weight) = if inst_ok && inst_total > Decimal::ZERO {
        let mut weights: Vec<Decimal> = inst.values().map(|v| *v / inst_total).collect();
        let hhi: Decimal = weights.iter().map(|w| *w * *w).sum();
        weights.sort_by(|a, b| b.cmp(a));
        let top: Decimal = weights.iter().take(top_n).sum();
        (
            Some(ratio_str(hhi)),
            Some(pct_str(top * Decimal::ONE_HUNDRED)),
        )
    } else {
        (None, None)
    };
    let _ = (fx, base, total);

    AllocationReport {
        as_of,
        base_currency: base.to_string(),
        by_asset_class,
        by_sector,
        by_currency,
        by_account,
        by_broker,
        by_ticker,
        hhi,
        top_n,
        top_n_weight_pct: top_weight,
        positions_count: inst.len(),
    }
}
