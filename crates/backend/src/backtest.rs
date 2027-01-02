//! Backtest job manager and adapter/CSV data loader for DeskBackend (P6-3).
//!
//! Runs simulations off the async/UI thread via `tokio::task::spawn_blocking`,
//! supports cooperative cancellation and progress polling, and NEVER places real orders.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use desk_adapter_tinvest::{classify_adapter_error, load_candles};
use desk_backtest::{
    export_equity_csv, export_trades_csv, parse_candles_csv, run_backtest, strategy_catalog,
    BacktestConfig, BacktestControl, BacktestResult, Bar,
};
use desk_core::{ApiError, ErrorCode};
use serde_json::{json, Value};

use crate::DeskBackend;

const MAX_STORED_JOBS: usize = 16;

#[derive(Clone)]
enum JobState {
    Running { control: BacktestControl },
    Done(BacktestResult),
    Cancelled(Option<BacktestResult>),
    Error(ApiError),
}

pub struct BacktestManager {
    next_id: AtomicU64,
    jobs: Arc<Mutex<HashMap<String, JobState>>>,
    order: Arc<Mutex<VecDeque<String>>>,
}

impl Default for BacktestManager {
    fn default() -> Self {
        Self::new()
    }
}

impl BacktestManager {
    pub fn new() -> Self {
        Self {
            next_id: AtomicU64::new(1),
            jobs: Arc::new(Mutex::new(HashMap::new())),
            order: Arc::new(Mutex::new(VecDeque::new())),
        }
    }

    pub fn strategies_json(&self) -> Value {
        strategy_catalog()
    }

    fn insert_job(&self, id: String, state: JobState) {
        let mut jobs = self.jobs.lock().unwrap_or_else(|p| p.into_inner());
        let mut order = self.order.lock().unwrap_or_else(|p| p.into_inner());
        jobs.insert(id.clone(), state);
        order.push_back(id);
        while order.len() > MAX_STORED_JOBS {
            if let Some(old) = order.pop_front() {
                jobs.remove(&old);
            }
        }
    }

    pub fn status_json(&self, job_id: &str) -> Result<Value, ApiError> {
        let id = job_id.trim();
        if id.is_empty() {
            return Err(ApiError::new(
                ErrorCode::InvalidArgument,
                "Не указан jobId для проверки статуса бэктеста.",
            ));
        }
        let jobs = self.jobs.lock().unwrap_or_else(|p| p.into_inner());
        let state = jobs.get(id).ok_or_else(|| {
            ApiError::new(ErrorCode::NotFound, format!("Бэктест {id} не найден."))
        })?;
        Ok(match state {
            JobState::Running { control } => {
                let processed = control.processed.load(Ordering::Relaxed);
                let total = control.total.load(Ordering::Relaxed);
                let pct = if total > 0 {
                    ((processed as f64 / total as f64) * 100.0).min(100.0)
                } else {
                    0.0
                };
                json!({
                    "jobId": id,
                    "status": "running",
                    "barsProcessed": processed,
                    "totalBars": total,
                    "progressPct": pct,
                })
            }
            JobState::Done(res) => json!({
                "jobId": id,
                "status": "done",
                "progressPct": 100.0,
                "barsProcessed": res.metrics.bars_processed,
                "totalBars": res.metrics.bars_processed,
                "result": res,
                "exports": {
                    "tradesCsv": export_trades_csv(&res.trades),
                    "equityCsv": export_equity_csv(&res.equity_curve),
                }
            }),
            JobState::Cancelled(opt) => json!({
                "jobId": id,
                "status": "cancelled",
                "result": opt,
            }),
            JobState::Error(err) => json!({
                "jobId": id,
                "status": "error",
                "error": {
                    "isError": true,
                    "code": err.code,
                    "message": err.message,
                }
            }),
        })
    }

    pub fn cancel_job(&self, job_id: &str) -> Result<Value, ApiError> {
        let id = job_id.trim();
        if id.is_empty() {
            return Err(ApiError::new(
                ErrorCode::InvalidArgument,
                "Не указан jobId для отмены бэктеста.",
            ));
        }
        let jobs = self.jobs.lock().unwrap_or_else(|p| p.into_inner());
        let state = jobs.get(id).ok_or_else(|| {
            ApiError::new(ErrorCode::NotFound, format!("Бэктест {id} не найден."))
        })?;
        if let JobState::Running { control } = state {
            control.cancel.store(true, Ordering::Relaxed);
        }
        Ok(json!({ "ok": true, "jobId": id, "status": "cancelled" }))
    }
}

fn parse_bars_from_value(items: &[Value]) -> Vec<Bar> {
    let mut bars = Vec::with_capacity(items.len());
    for item in items {
        let time = item
            .get("time")
            .and_then(|v| {
                v.as_i64().or_else(|| {
                    v.as_str().and_then(|s| {
                        chrono::DateTime::parse_from_rfc3339(s)
                            .map(|dt| dt.timestamp())
                            .ok()
                            .or_else(|| s.parse::<i64>().ok())
                    })
                })
            })
            .unwrap_or(0);
        let f = |k: &str| {
            item.get(k).and_then(|v| {
                v.as_f64()
                    .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
            })
        };
        let (Some(open), Some(high), Some(low), Some(close)) =
            (f("open"), f("high"), f("low"), f("close"))
        else {
            continue;
        };
        if !open.is_finite() || !high.is_finite() || !low.is_finite() || !close.is_finite() {
            continue;
        }
        if open <= 0.0 || high <= 0.0 || low <= 0.0 || close <= 0.0 || high < low {
            continue;
        }
        let volume = f("volume").unwrap_or(0.0).max(0.0);
        bars.push(Bar {
            time,
            open,
            high,
            low,
            close,
            volume,
        });
    }
    bars.sort_by_key(|b| b.time);
    bars.dedup_by_key(|b| b.time);
    bars
}

fn parse_backtest_config(body: &Value) -> BacktestConfig {
    let mut cfg: BacktestConfig =
        serde_json::from_value(body.clone()).unwrap_or_else(|_| BacktestConfig::default());
    if cfg.ticker.trim().is_empty() {
        cfg.ticker = "DEMO".into();
    }
    if cfg.venue.trim().is_empty() {
        cfg.venue = "MOEX".into();
    }
    if cfg.interval.trim().is_empty() {
        cfg.interval = "D".into();
    }
    if cfg.strategy.trim().is_empty() {
        cfg.strategy = "sma_cross".into();
    }
    cfg
}

impl DeskBackend {
    async fn load_backtest_bars(
        &self,
        body: &Value,
        cfg: &BacktestConfig,
    ) -> Result<Vec<Bar>, ApiError> {
        let source = body
            .get("source")
            .and_then(Value::as_str)
            .map(|s| s.trim().to_ascii_lowercase())
            .unwrap_or_else(|| {
                if body.get("csv").and_then(Value::as_str).is_some() {
                    "csv".into()
                } else if body.get("bars").and_then(Value::as_array).is_some() {
                    "bars".into()
                } else {
                    "adapter".into()
                }
            });

        match source.as_str() {
            "csv" => {
                let csv = body.get("csv").and_then(Value::as_str).ok_or_else(|| {
                    ApiError::new(
                        ErrorCode::InvalidArgument,
                        "Для source=csv передайте текст в поле csv.",
                    )
                })?;
                parse_candles_csv(csv)
            }
            "bars" => {
                let arr = body.get("bars").and_then(Value::as_array).ok_or_else(|| {
                    ApiError::new(
                        ErrorCode::InvalidArgument,
                        "Для source=bars передайте массив свечей в поле bars.",
                    )
                })?;
                let bars = parse_bars_from_value(arr);
                if bars.is_empty() {
                    return Err(ApiError::new(
                        ErrorCode::InvalidArgument,
                        "Массив свечей bars пуст или не содержит корректных OHLCV-записей.",
                    ));
                }
                Ok(bars)
            }
            "adapter" => {
                let account_key = body
                    .get("accountKey")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let venue = body
                    .get("venue")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty());

                let payload = if let Some(adapter) = self.ccxt_market_route(account_key).await? {
                    self.ccxt_candles(&adapter, &cfg.ticker, venue, &cfg.interval)
                        .await?
                } else if let Some(adapter) = self.quik_market_route(account_key).await? {
                    self.quik_candles(&adapter, &cfg.ticker, venue, &cfg.interval)
                        .await?
                } else if let Some(adapter) = self.transaq_market_route(account_key).await? {
                    self.transaq_candles(&adapter, &cfg.ticker, venue, &cfg.interval)
                        .await?
                } else {
                    let bars = load_candles(&cfg.ticker, &cfg.interval)
                        .await
                        .map_err(|err| classify_adapter_error(&err, "run_backtest"))?;
                    json!({ "items": bars })
                };

                let items = payload
                    .get("items")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let bars = parse_bars_from_value(&items);
                if bars.is_empty() {
                    return Err(ApiError::new(
                        ErrorCode::NotFound,
                        format!(
                            "Адаптер не вернул свечи для {} ({}).",
                            cfg.ticker, cfg.interval
                        ),
                    ));
                }
                Ok(bars)
            }
            other => Err(ApiError::new(
                ErrorCode::InvalidArgument,
                format!(
                    "Неизвестный источник данных '{other}'. Используйте adapter, csv или bars."
                ),
            )),
        }
    }

    /// Runs a backtest synchronously on a blocking thread (used by MCP `run_backtest` and tests).
    /// Strictly read-only: never places real broker orders.
    pub async fn run_backtest_sync(&self, body: &Value) -> Result<Value, ApiError> {
        let cfg = parse_backtest_config(body);
        let bars = self.load_backtest_bars(body, &cfg).await?;
        let res = tokio::task::spawn_blocking(move || run_backtest(&cfg, &bars, None))
            .await
            .map_err(|e| {
                ApiError::new(ErrorCode::Internal, format!("Сбой потока бэктеста: {e}"))
            })??;
        Ok(json!({
            "status": if res.cancelled { "cancelled" } else { "done" },
            "result": res,
            "exports": {
                "tradesCsv": export_trades_csv(&res.trades),
                "equityCsv": export_equity_csv(&res.equity_curve),
            }
        }))
    }

    /// Starts a backtest job off the UI/HTTP thread and returns jobId (or full result when `sync: true`).
    pub async fn start_backtest_job(&self, raw_body: &str) -> Result<Value, ApiError> {
        let body: Value = serde_json::from_str(raw_body).map_err(|_| {
            ApiError::new(
                ErrorCode::InvalidArgument,
                "Тело запроса должно быть корректным JSON.",
            )
        })?;
        if body.get("sync").and_then(Value::as_bool) == Some(true) {
            return self.run_backtest_sync(&body).await;
        }
        let cfg = parse_backtest_config(&body);
        let bars = self.load_backtest_bars(&body, &cfg).await?;
        let total = bars.len();
        let job_id = format!(
            "bt-{}",
            self.backtest.next_id.fetch_add(1, Ordering::Relaxed)
        );
        let control = BacktestControl::default();
        control.total.store(total as u64, Ordering::Relaxed);
        self.backtest.insert_job(
            job_id.clone(),
            JobState::Running {
                control: control.clone(),
            },
        );

        let jobs = self.backtest.jobs.clone();
        let id_clone = job_id.clone();
        tokio::task::spawn_blocking(move || {
            let outcome = run_backtest(&cfg, &bars, Some(&control));
            let mut map = jobs.lock().unwrap_or_else(|p| p.into_inner());
            match outcome {
                Ok(res) if res.cancelled => {
                    map.insert(id_clone, JobState::Cancelled(Some(res)));
                }
                Ok(res) => {
                    map.insert(id_clone, JobState::Done(res));
                }
                Err(err) => {
                    map.insert(id_clone, JobState::Error(err));
                }
            }
        });

        Ok(json!({
            "jobId": job_id,
            "status": "running",
            "totalBars": total,
        }))
    }
}
