//! Portfolio analytics over the local SQLite WAL history (V2-6).
//!
//! Read-only for trading state: analytics never places, cancels or changes
//! orders. `POST /api/analytics/sync` only reads broker operations and portfolio
//! snapshots and writes them to the local analytics tables of `desk.sqlite`.
//! Computation runs on the blocking pool (`spawn_blocking`), outside the quote
//! stream task (C7, NFR-PERF-4).

use chrono::NaiveDate;
use desk_analytics::dates::{fmt_date, now_utc, parse_date, sub_months, year_start};
use desk_analytics::model::*;
use desk_analytics::store::AnalyticsStore;
use desk_analytics::{compute_report, AnalyticsData, AnalyticsQuery};
use desk_core::{AccountKey, ApiError, BrokerId, BrokerOperation, ErrorCode, OperationsProvider};
use desk_engine::journal_path;
use rust_decimal::Decimal;
use serde_json::{json, Value};

use crate::DeskBackend;

pub struct AnalyticsService {
    store: Option<AnalyticsStore>,
    error: Option<String>,
}

impl AnalyticsService {
    pub fn open_default() -> Self {
        Self::from_result(AnalyticsStore::open(&journal_path()))
    }

    pub fn memory() -> Self {
        Self::from_result(AnalyticsStore::memory())
    }

    fn from_result(result: Result<AnalyticsStore, desk_analytics::StoreError>) -> Self {
        match result {
            Ok(store) => Self {
                store: Some(store),
                error: None,
            },
            Err(err) => Self {
                store: None,
                error: Some(err.to_string()),
            },
        }
    }

    pub fn backend(&self) -> &'static str {
        self.store
            .as_ref()
            .map(|s| s.backend())
            .unwrap_or("unavailable")
    }

    pub fn store(&self) -> Result<&AnalyticsStore, ApiError> {
        self.store.as_ref().ok_or_else(|| {
            ApiError::new(
                ErrorCode::Unavailable,
                format!(
                    "Локальное хранилище аналитики недоступно: {}",
                    self.error.clone().unwrap_or_default()
                ),
            )
            .with_detail("operation", "analytics")
        })
    }
}

fn invalid(message: impl Into<String>, field: &str) -> ApiError {
    ApiError::new(ErrorCode::InvalidArgument, message).with_detail("field", field)
}

fn storage_error(err: desk_analytics::StoreError) -> ApiError {
    ApiError::new(
        ErrorCode::Internal,
        format!("Ошибка хранилища аналитики: {err}"),
    )
    .with_detail("operation", "analytics")
}

/// Query parameters of analytics endpoints (already percent-decoded).
#[derive(Clone, Debug, Default)]
pub struct AnalyticsParams {
    pub account_key: Option<String>,
    pub account_keys: Option<String>,
    pub from: Option<String>,
    pub to: Option<String>,
    pub period: Option<String>,
    pub base_currency: Option<String>,
    pub benchmark: Option<String>,
    pub top_n: Option<String>,
}

struct Resolved {
    scope: String,
    keys: Vec<String>,
    from: Option<NaiveDate>,
    to: Option<NaiveDate>,
    base: String,
    benchmark: Option<String>,
    top_n: usize,
}

fn parse_day(value: &str, field: &str) -> Result<NaiveDate, ApiError> {
    let v = value.trim();
    if v.len() != 10 {
        return Err(invalid(
            format!("{field} должен быть датой YYYY-MM-DD."),
            field,
        ));
    }
    parse_date(v).ok_or_else(|| invalid(format!("{field} должен быть датой YYYY-MM-DD."), field))
}

impl DeskBackend {
    fn resolve_scope(
        &self,
        store: &AnalyticsStore,
        p: &AnalyticsParams,
    ) -> Result<(String, Vec<String>), ApiError> {
        let stored = store.known_account_keys().map_err(storage_error)?;
        let connections = self.manager.connections();
        let connection_known = |key: &AccountKey| {
            connections.iter().any(|c| {
                c.connection_id.as_str() == key.connection_id().as_str()
                    && c.broker_id == key.broker_id()
            })
        };
        let raw_list: Option<String> = match (&p.account_keys, &p.account_key) {
            (Some(list), _) => Some(list.clone()),
            (None, Some(k)) => Some(k.clone()),
            _ => None,
        };
        let Some(raw) = raw_list else {
            return Ok(("all".into(), stored));
        };
        let raw = raw.trim();
        if raw.eq_ignore_ascii_case("all") || raw.is_empty() {
            return Ok(("all".into(), stored));
        }
        let mut keys = Vec::new();
        for part in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            let key = AccountKey::parse(part).map_err(|_| {
                invalid(
                    "accountKey должен иметь вид connectionId:brokerId:accountId, список через запятую или all.",
                    "accountKey",
                )
            })?;
            let canonical = key.to_canonical_string();
            if !stored.contains(&canonical) && !connection_known(&key) {
                return Err(ApiError::new(
                    ErrorCode::NotFound,
                    "Счёт accountKey не найден среди подключений и локальной истории.",
                )
                .with_detail("accountKey", canonical));
            }
            if !keys.contains(&canonical) {
                keys.push(canonical);
            }
        }
        let scope = if keys.len() == 1 { "account" } else { "subset" };
        Ok((scope.into(), keys))
    }

    fn resolve(&self, store: &AnalyticsStore, p: &AnalyticsParams) -> Result<Resolved, ApiError> {
        let (scope, keys) = self.resolve_scope(store, p)?;
        let to = match p.to.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(v) => Some(parse_day(v, "to")?),
            None => None,
        };
        let mut from = match p.from.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(v) => Some(parse_day(v, "from")?),
            None => None,
        };
        if from.is_none() {
            if let Some(period) = p.period.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                let anchor = match to {
                    Some(t) => t,
                    None => {
                        let navs = store.nav_snapshots(Some(&keys)).map_err(storage_error)?;
                        navs.iter()
                            .filter_map(|n| parse_date(&n.date))
                            .max()
                            .unwrap_or_else(|| parse_date(&now_utc().0).unwrap())
                    }
                };
                from = match period.to_ascii_lowercase().as_str() {
                    "1m" => Some(sub_months(anchor, 1)),
                    "3m" => Some(sub_months(anchor, 3)),
                    "6m" => Some(sub_months(anchor, 6)),
                    "1y" => Some(sub_months(anchor, 12)),
                    "ytd" => Some(year_start(anchor)),
                    "all" => None,
                    _ => {
                        return Err(invalid(
                            "period должен быть одним из: 1m, 3m, 6m, ytd, 1y, all.",
                            "period",
                        ))
                    }
                };
            }
        }
        if let (Some(f), Some(t)) = (from, to) {
            if f > t {
                return Err(invalid("from позже to.", "from"));
            }
        }
        let base = match p
            .base_currency
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(v) => {
                let up = v.to_ascii_uppercase();
                if up.len() != 3 || !up.chars().all(|c| c.is_ascii_alphabetic()) {
                    return Err(invalid(
                        "baseCurrency должен быть кодом валюты из трёх букв.",
                        "baseCurrency",
                    ));
                }
                up
            }
            None => "RUB".into(),
        };
        let top_n = match p.top_n.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(v) => v
                .parse::<usize>()
                .ok()
                .filter(|n| (1..=100).contains(n))
                .ok_or_else(|| invalid("topN должен быть целым числом от 1 до 100.", "topN"))?,
            None => 5,
        };
        Ok(Resolved {
            scope,
            keys,
            from,
            to,
            base,
            benchmark: p
                .benchmark
                .clone()
                .map(|b| b.trim().to_ascii_uppercase())
                .filter(|b| !b.is_empty()),
            top_n,
        })
    }

    async fn report(
        &self,
        p: &AnalyticsParams,
    ) -> Result<(String, desk_analytics::AnalyticsReport, &'static str), ApiError> {
        let store = self.analytics.store()?;
        let r = self.resolve(store, p)?;
        let keys = Some(r.keys.as_slice());
        let benchmark_id = r.benchmark.clone();
        let data = AnalyticsData {
            operations: store.operations(keys).map_err(storage_error)?,
            nav: store.nav_snapshots(keys).map_err(storage_error)?,
            positions: store
                .latest_positions(keys, r.to.map(fmt_date).as_deref())
                .map_err(storage_error)?,
            cash: store
                .latest_cash(keys, r.to.map(fmt_date).as_deref())
                .map_err(storage_error)?,
            fx: store.fx_rates().map_err(storage_error)?,
            benchmarks: match &benchmark_id {
                Some(id) => store.benchmark(id).map_err(storage_error)?,
                None => Vec::new(),
            },
        };
        let query = AnalyticsQuery {
            account_keys: r.keys.clone(),
            from: r.from,
            to: r.to,
            base_currency: r.base.clone(),
            benchmark: benchmark_id,
            top_n: r.top_n,
        };
        // C7: heavy computation on the blocking pool, not on the quote stream task.
        let report = tokio::task::spawn_blocking(move || compute_report(&data, &query))
            .await
            .map_err(|_| ApiError::new(ErrorCode::Internal, "Расчёт аналитики прерван."))?;
        Ok((r.scope, report, self.analytics.backend()))
    }

    pub async fn analytics_summary(&self, p: &AnalyticsParams) -> Result<Value, ApiError> {
        let (scope, report, backend) = self.report(p).await?;
        let mut v = serde_json::to_value(&report).unwrap_or_else(|_| json!({}));
        if let Some(obj) = v.as_object_mut() {
            obj.remove("equityCurve");
            obj.insert("scope".into(), json!(scope));
            obj.insert("storage".into(), json!(backend));
            obj.insert("asOf".into(), json!(now_utc().1));
        }
        Ok(v)
    }

    pub async fn analytics_equity_curve(&self, p: &AnalyticsParams) -> Result<Value, ApiError> {
        let (scope, report, backend) = self.report(p).await?;
        Ok(json!({
            "scope": scope,
            "accountKeys": report.account_keys,
            "baseCurrency": report.base_currency,
            "period": report.period,
            "points": report.equity_curve,
            "drawdown": report.drawdown,
            "twrPct": report.twr_pct,
            "benchmark": report.benchmark,
            "fxComplete": report.fx_complete,
            "missingFx": report.missing_fx,
            "storage": backend,
            "asOf": now_utc().1,
        }))
    }

    pub async fn analytics_allocation(&self, p: &AnalyticsParams) -> Result<Value, ApiError> {
        let (scope, report, backend) = self.report(p).await?;
        let mut v = serde_json::to_value(&report.allocation).unwrap_or_else(|_| json!({}));
        if let Some(obj) = v.as_object_mut() {
            obj.insert("scope".into(), json!(scope));
            obj.insert("accountKeys".into(), json!(report.account_keys));
            obj.insert("missingFx".into(), json!(report.missing_fx));
            obj.insert("storage".into(), json!(backend));
            obj.insert("asOf".into(), json!(now_utc().1));
        }
        Ok(v)
    }

    pub async fn analytics_pnl(&self, p: &AnalyticsParams) -> Result<Value, ApiError> {
        let (scope, report, backend) = self.report(p).await?;
        let mut v = serde_json::to_value(&report.pnl).unwrap_or_else(|_| json!({}));
        if let Some(obj) = v.as_object_mut() {
            obj.insert("scope".into(), json!(scope));
            obj.insert("accountKeys".into(), json!(report.account_keys));
            obj.insert("period".into(), json!(report.period));
            obj.insert("storage".into(), json!(backend));
            obj.insert("asOf".into(), json!(now_utc().1));
        }
        Ok(v)
    }

    /// Store or update FX rates: `{ rates: [{ date, base, quote, rate, source? }] }`.
    pub fn analytics_put_fx(&self, body: &str) -> Result<Value, ApiError> {
        #[derive(serde::Deserialize)]
        struct Body {
            rates: Vec<FxInput>,
        }
        #[derive(serde::Deserialize)]
        struct FxInput {
            date: String,
            base: String,
            quote: String,
            rate: Value,
            #[serde(default)]
            source: String,
        }
        let parsed: Body = serde_json::from_str(body).map_err(|_| {
            invalid(
                "Ожидается { rates: [{ date, base, quote, rate }] }.",
                "rates",
            )
        })?;
        let mut rates = Vec::new();
        for r in parsed.rates {
            let date = fmt_date(parse_day(&r.date, "date")?);
            let rate_text = match &r.rate {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            let rate = parse_decimal(&rate_text)
                .filter(|d| *d > Decimal::ZERO)
                .ok_or_else(|| {
                    invalid("rate должен быть положительным десятичным числом.", "rate")
                })?;
            let base = r.base.trim().to_ascii_uppercase();
            let quote = r.quote.trim().to_ascii_uppercase();
            if base.len() != 3 || quote.len() != 3 || base == quote {
                return Err(invalid(
                    "base и quote должны быть разными кодами валют.",
                    "base",
                ));
            }
            rates.push(FxRate {
                date,
                base,
                quote,
                rate,
                source: r.source,
            });
        }
        let store = self.analytics.store()?;
        let n = store.upsert_fx_rates(&rates).map_err(storage_error)?;
        Ok(json!({ "ok": true, "stored": n }))
    }

    /// Pull operations and record the current portfolio snapshot for the selected accounts.
    /// Body (optional JSON): `{ accountKey?: string | "all" }`.
    pub async fn analytics_sync(&self, body: &str) -> Result<Value, ApiError> {
        let store = self.analytics.store()?;
        let requested: Option<String> = if body.trim().is_empty() {
            None
        } else {
            let v: Value = serde_json::from_str(body)
                .map_err(|_| invalid("Некорректное тело запроса.", "body"))?;
            match v.get("accountKey") {
                None | Some(Value::Null) => None,
                Some(Value::String(s)) => Some(s.clone()),
                Some(_) => return Err(invalid("accountKey должен быть строкой.", "accountKey")),
            }
        };
        let accounts = self.accounts().await?;
        let mut errors: Vec<Value> = accounts
            .get("errors")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let mut available: Vec<String> = accounts
            .get("items")
            .and_then(|v| v.as_array())
            .map(|items| {
                items
                    .iter()
                    .filter_map(|a| {
                        a.get("accountKey")
                            .and_then(|k| k.as_str())
                            .map(str::to_string)
                    })
                    .collect()
            })
            .unwrap_or_default();
        available.sort();
        available.dedup();

        let selected: Vec<String> = match requested.as_deref().map(str::trim) {
            None | Some("") | Some("all") => available.clone(),
            Some(raw) => {
                let mut out = Vec::new();
                for part in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                    let key = AccountKey::parse(part).map_err(|_| {
                        invalid(
                            "accountKey должен иметь вид connectionId:brokerId:accountId.",
                            "accountKey",
                        )
                    })?;
                    let canonical = key.to_canonical_string();
                    if !available.contains(&canonical) {
                        // Connection exists but account not listed → still NotFound for unknown connection.
                        let conn_known = self.manager.connections().iter().any(|c| {
                            c.connection_id.as_str() == key.connection_id().as_str()
                                && c.broker_id == key.broker_id()
                        });
                        if !conn_known {
                            return Err(ApiError::new(
                                ErrorCode::NotFound,
                                "Счёт accountKey не найден среди подключений.",
                            )
                            .with_detail("accountKey", canonical));
                        }
                    }
                    out.push(canonical);
                }
                out
            }
        };

        let (today, now_iso, now_unix) = now_utc();
        let mut results = Vec::new();
        for key_str in selected {
            let Ok(key) = AccountKey::parse(&key_str) else {
                continue;
            };
            let mut row = json!({ "accountKey": key_str });
            // 1. Portfolio snapshot.
            match self.portfolio(Some(&key), None).await {
                Ok(snapshot) => match self
                    .record_portfolio_snapshot(store, &key_str, &today, &now_iso, &snapshot)
                {
                    Ok(nav) => {
                        row["snapshot"] = json!({ "date": today, "nav": nav.0, "currency": nav.1, "positions": nav.2 });
                    }
                    Err(err) => {
                        row["snapshot"] = json!({ "error": err.message });
                    }
                },
                Err(err) => {
                    row["snapshot"] = json!({ "error": err.message, "code": err.code });
                    errors.push(
                        json!({ "accountKey": key_str, "code": err.code, "message": err.message }),
                    );
                }
            }
            // 2. Operations (incremental, idempotent).
            let state = store
                .sync_state(&key_str)
                .map_err(storage_error)?
                .unwrap_or_default();
            let from_unix = state
                .last_operation_time
                .as_deref()
                .and_then(parse_iso_unix)
                .map(|t| t - desk_adapter_tinvest::INCREMENTAL_OVERLAP_SECS);
            let ops_result: Result<Vec<BrokerOperation>, ApiError> =
                if key.broker_id() == BrokerId::TInvest {
                    match self.token_for(key.connection_id().as_str()) {
                        Ok(token) => {
                            desk_adapter_tinvest::with_sandbox_token(
                                token,
                                desk_adapter_tinvest::load_sandbox_operations(&key, from_unix),
                            )
                            .await
                        }
                        Err(err) => Err(err),
                    }
                } else {
                    if key.broker_id() == BrokerId::Alor {
                        match self.alor_adapter(key.connection_id().as_str()) {
                            Ok(adapter) => adapter.list_operations(&key).await,
                            Err(err) => Err(err),
                        }
                    } else {
                        match self.finam_adapter(key.connection_id().as_str()) {
                            Ok(adapter) => adapter.list_operations(&key).await,
                            Err(err) => Err(err),
                        }
                    }
                };
            let mut status = "ok".to_string();
            match ops_result {
                Ok(ops) => {
                    let records: Vec<OperationRecord> =
                        ops.iter().map(record_from_broker).collect();
                    let stats = store.upsert_operations(&records).map_err(storage_error)?;
                    let last_time = records
                        .iter()
                        .map(|r| r.time.clone())
                        .max()
                        .or(state.last_operation_time.clone());
                    row["operations"] = json!({
                        "status": "ok",
                        "received": records.len(),
                        "inserted": stats.inserted,
                        "updated": stats.updated,
                        "unchanged": stats.unchanged,
                        "incremental": from_unix.is_some(),
                    });
                    store
                        .set_sync_state(&SyncState {
                            account_key: key_str.clone(),
                            cursor: None,
                            last_operation_time: last_time,
                            last_sync_at: Some(now_iso.clone()),
                            operations_status: Some(status.clone()),
                        })
                        .map_err(storage_error)?;
                }
                Err(err) => {
                    status = if err.code == ErrorCode::AdapterUnavailable {
                        "unsupported"
                    } else {
                        "error"
                    }
                    .to_string();
                    row["operations"] =
                        json!({ "status": status, "code": err.code, "message": err.message });
                    if status == "error" {
                        errors.push(json!({ "accountKey": key_str, "code": err.code, "message": err.message }));
                    }
                    store
                        .set_sync_state(&SyncState {
                            account_key: key_str.clone(),
                            cursor: state.cursor.clone(),
                            last_operation_time: state.last_operation_time.clone(),
                            last_sync_at: Some(now_iso.clone()),
                            operations_status: Some(status),
                        })
                        .map_err(storage_error)?;
                }
            }
            let _ = now_unix;
            results.push(row);
        }
        Ok(json!({
            "ok": true,
            "syncedAt": now_iso,
            "accounts": results,
            "errors": errors,
            "storage": self.analytics.backend(),
        }))
    }

    fn record_portfolio_snapshot(
        &self,
        store: &AnalyticsStore,
        key: &str,
        today: &str,
        now_iso: &str,
        snapshot: &Value,
    ) -> Result<(String, String, usize), ApiError> {
        let text = |v: Option<&Value>| -> Option<String> {
            match v {
                Some(Value::String(s)) => Some(s.clone()),
                Some(Value::Number(n)) => Some(n.to_string()),
                _ => None,
            }
        };
        let nav = text(snapshot.get("valuation"))
            .and_then(|s| parse_decimal(&s))
            .unwrap_or(Decimal::ZERO);
        let currency = text(snapshot.get("valuationCurrency")).unwrap_or_else(|| "RUB".into());
        let mut positions = Vec::new();
        if let Some(items) = snapshot.get("positions").and_then(|v| v.as_array()) {
            let has_balances = snapshot
                .get("balances")
                .and_then(|v| v.as_array())
                .is_some_and(|b| !b.is_empty());
            for p in items {
                // Cash is stored from balances; currency positions would double count it.
                if has_balances
                    && text(p.get("kind")).is_some_and(|k| k.eq_ignore_ascii_case("currency"))
                {
                    continue;
                }
                let qty = text(p.get("qty"))
                    .and_then(|s| parse_decimal(&s))
                    .unwrap_or(Decimal::ZERO);
                let price = text(p.get("currentPrice")).and_then(|s| parse_decimal(&s));
                positions.push(PositionSnapshot {
                    account_key: key.to_string(),
                    date: today.to_string(),
                    ticker: text(p.get("ticker")).unwrap_or_default(),
                    venue: text(p.get("venue")).unwrap_or_default(),
                    instrument_type: text(p.get("kind")).unwrap_or_else(|| "other".into()),
                    sector: text(p.get("sector")).unwrap_or_default(),
                    quantity: qty,
                    price,
                    avg_price: text(p.get("avgPrice")).and_then(|s| parse_decimal(&s)),
                    currency: text(p.get("currency")).unwrap_or_else(|| currency.clone()),
                    market_value: price.map(|px| px * qty),
                });
            }
        }
        let mut cash = Vec::new();
        if let Some(items) = snapshot.get("balances").and_then(|v| v.as_array()) {
            for c in items {
                cash.push(CashSnapshot {
                    account_key: key.to_string(),
                    date: today.to_string(),
                    currency: text(c.get("currency")).unwrap_or_default(),
                    amount: text(c.get("total"))
                        .and_then(|s| parse_decimal(&s))
                        .unwrap_or(Decimal::ZERO),
                });
            }
        }
        let count = positions.len();
        store
            .record_snapshot(
                &NavSnapshot {
                    account_key: key.to_string(),
                    date: today.to_string(),
                    captured_at: now_iso.to_string(),
                    nav,
                    currency: currency.clone(),
                },
                &positions,
                &cash,
            )
            .map_err(storage_error)?;
        Ok((money_str(nav), currency, count))
    }

    /// Direct import of normalized operations (tests, fixtures, future brokers).
    pub fn analytics_import_operations(
        &self,
        ops: &[OperationRecord],
    ) -> Result<desk_analytics::UpsertStats, ApiError> {
        self.analytics
            .store()?
            .upsert_operations(ops)
            .map_err(storage_error)
    }

    pub fn analytics_store(&self) -> Result<&AnalyticsStore, ApiError> {
        self.analytics.store()
    }
}

fn record_from_broker(op: &BrokerOperation) -> OperationRecord {
    let kind = OpKind::parse(&op.kind).unwrap_or(OpKind::Other);
    OperationRecord {
        account_key: op.account_key.to_canonical_string(),
        operation_id: op.operation_id.clone(),
        kind,
        time: op.time.clone(),
        broker_type: op.broker_type.clone(),
        currency: if op.currency.is_empty() {
            "RUB".into()
        } else {
            op.currency.clone()
        },
        amount: parse_decimal(&op.payment).unwrap_or(Decimal::ZERO),
        quantity: parse_decimal(&op.quantity).unwrap_or(Decimal::ZERO),
        price: op.price.as_deref().and_then(parse_decimal),
        fee: op
            .commission
            .as_deref()
            .and_then(parse_decimal)
            .map(|d| d.abs())
            .unwrap_or(Decimal::ZERO),
        ticker: op.ticker.clone(),
        venue: op.venue.clone(),
        instrument_type: op.instrument_type.clone(),
        figi: op.figi.clone(),
    }
}

/// Parse `YYYY-MM-DDTHH:MM:SSZ` to unix seconds.
pub fn parse_iso_unix(value: &str) -> Option<i64> {
    let date = parse_date(value)?;
    let epoch = NaiveDate::from_ymd_opt(1970, 1, 1)?;
    let mut secs = desk_analytics::dates::days_between(epoch, date) * 86_400;
    if value.len() >= 19 {
        let h: i64 = value[11..13].parse().ok()?;
        let m: i64 = value[14..16].parse().ok()?;
        let s: i64 = value[17..19].parse().ok()?;
        secs += h * 3600 + m * 60 + s;
    }
    Some(secs)
}

impl AnalyticsParams {
    /// Build from a raw URL query string; `decode` percent-decodes values.
    pub fn from_query(query: &str, decode: impl Fn(&str) -> String) -> Self {
        let get = |name: &str| {
            query.split('&').find_map(|pair| {
                let (k, v) = pair.split_once('=')?;
                (k == name).then(|| decode(v))
            })
        };
        Self {
            account_key: get("accountKey"),
            account_keys: get("accountKeys"),
            from: get("from"),
            to: get("to"),
            period: get("period"),
            base_currency: get("baseCurrency"),
            benchmark: get("benchmark"),
            top_n: get("topN"),
        }
    }
}

impl DeskBackend {
    /// Read-only summary of stored operations for the selected scope and period (V2-7, MCP
    /// `get_operations_summary`). Uses the same filter validation as the HTTP analytics API.
    pub async fn analytics_operations_summary(
        &self,
        p: &AnalyticsParams,
    ) -> Result<Value, ApiError> {
        use std::collections::BTreeMap;
        let store = self.analytics.store()?;
        let r = self.resolve(store, p)?;
        let (scope, report, backend) = self.report(p).await?;
        let from = r.from.map(fmt_date);
        let to = r.to.map(fmt_date);
        let ops = store.operations(Some(&r.keys)).map_err(storage_error)?;

        #[derive(Default)]
        struct Agg {
            count: usize,
            amount: Decimal,
            inflow: Decimal,
            outflow: Decimal,
            fees: Decimal,
        }
        let mut by_kind: BTreeMap<&'static str, Agg> = BTreeMap::new();
        let mut by_currency: BTreeMap<String, Agg> = BTreeMap::new();
        let mut by_account: BTreeMap<String, usize> = BTreeMap::new();
        let mut total = 0usize;
        let mut first: Option<String> = None;
        let mut last: Option<String> = None;
        for op in &ops {
            let date = op.date();
            if from.as_deref().is_some_and(|f| date < f) || to.as_deref().is_some_and(|t| date > t)
            {
                continue;
            }
            total += 1;
            if first.as_deref().is_none_or(|f| date < f) {
                first = Some(date.to_string());
            }
            if last.as_deref().is_none_or(|l| date > l) {
                last = Some(date.to_string());
            }
            *by_account.entry(op.account_key.clone()).or_default() += 1;
            for agg in [
                by_kind.entry(op.kind.as_str()).or_default(),
                by_currency
                    .entry(op.currency.to_ascii_uppercase())
                    .or_default(),
            ] {
                agg.count += 1;
                agg.amount += op.amount;
                if op.amount.is_sign_negative() {
                    agg.outflow += op.amount;
                } else {
                    agg.inflow += op.amount;
                }
                agg.fees += op.fee.abs();
            }
        }
        let agg_json = |a: &Agg| {
            json!({
                "count": a.count,
                "amount": money_str(a.amount),
                "inflow": money_str(a.inflow),
                "outflow": money_str(a.outflow),
                "fees": money_str(a.fees),
            })
        };
        let kinds: Vec<Value> = by_kind
            .iter()
            .map(|(kind, a)| {
                let mut v = agg_json(a);
                v["kind"] = json!(kind);
                v
            })
            .collect();
        let currencies: Vec<Value> = by_currency
            .iter()
            .map(|(cur, a)| {
                let mut v = agg_json(a);
                v["currency"] = json!(cur);
                v
            })
            .collect();
        let accounts: Vec<Value> = r
            .keys
            .iter()
            .map(|k| json!({ "accountKey": k, "count": by_account.get(k).copied().unwrap_or(0) }))
            .collect();
        let sync: Vec<Value> = r
            .keys
            .iter()
            .map(|k| {
                let s = store.sync_state(k).ok().flatten();
                json!({
                    "accountKey": k,
                    "lastSyncAt": s.as_ref().and_then(|s| s.last_sync_at.clone()),
                    "lastOperationTime": s.as_ref().and_then(|s| s.last_operation_time.clone()),
                    "operationsStatus": s.as_ref().and_then(|s| s.operations_status.clone()),
                })
            })
            .collect();
        Ok(json!({
            "scope": scope,
            "accountKeys": r.keys,
            "baseCurrency": r.base,
            "period": report.period,
            "operationsCount": total,
            "firstOperationDate": first,
            "lastOperationDate": last,
            "byKind": kinds,
            "byCurrency": currencies,
            "byAccount": accounts,
            "sync": sync,
            "fxComplete": report.fx_complete,
            "missingFx": report.missing_fx,
            "notes": report.notes,
            "storage": backend,
            "asOf": now_utc().1,
            "readOnly": true,
        }))
    }
}
