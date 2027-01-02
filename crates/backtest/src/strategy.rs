//! Built-in deterministic strategies and Phase 4 robot IPC strategy runner (P6-3).

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Command, Stdio};

use desk_core::{ApiError, ErrorCode, Side};
use desk_robots::protocol::{
    decode_line, encode_line, hello, result_err, result_ok, shutdown, IpcMessage,
};
use serde_json::{json, Value};

use crate::model::{BacktestConfig, Bar, OrderIntent, OrderType, WorkingOrder};

/// Read-only view passed to a strategy on bar `bar_index`.
/// Strictly enforces zero look-ahead: `history` is `&bars[..=bar_index]`.
pub struct StrategyContext<'a> {
    pub bar_index: usize,
    pub bar: &'a Bar,
    pub history: &'a [Bar],
    pub position_qty: f64,
    pub avg_entry_price: f64,
    pub cash: f64,
    pub equity: f64,
    pub open_orders: &'a [WorkingOrder],
    pub config: &'a BacktestConfig,
}

#[derive(Clone, Debug, PartialEq)]
pub enum StrategyAction {
    Place(OrderIntent),
    Cancel(String),
    CancelAll,
}

/// Core strategy trait (sync, deterministic, zero look-ahead).
pub trait BacktestStrategy: Send {
    fn on_bar(&mut self, ctx: &StrategyContext<'_>) -> Vec<StrategyAction>;
}

/// Catalog metadata returned by `GET /api/backtest/strategies` for `W-backtest`.
pub fn strategy_catalog() -> Value {
    json!({
        "strategies": [
            {
                "id": "sma_cross",
                "name": "Пересечение SMA",
                "description": "Покупка при пересечении быстрой SMA выше медленной, закрытие при обратном пересечении.",
                "params": [
                    { "key": "fastPeriod", "label": "Быстрая SMA", "type": "number", "default": 10, "min": 2, "max": 500 },
                    { "key": "slowPeriod", "label": "Медленная SMA", "type": "number", "default": 30, "min": 3, "max": 1000 },
                    { "key": "qty", "label": "Кол-во", "type": "number", "default": 1, "min": 0.0001 },
                    { "key": "orderType", "label": "Тип заявки", "type": "enum", "values": ["market", "limit"], "default": "market" },
                    { "key": "limitOffsetBps", "label": "Отступ лимита (bps)", "type": "number", "default": 0 }
                ]
            },
            {
                "id": "rsi_reversion",
                "name": "Возврат к среднему (RSI)",
                "description": "Покупка при RSI ниже порога перепроданности, закрытие при RSI выше порога перекупленности.",
                "params": [
                    { "key": "period", "label": "Период RSI", "type": "number", "default": 14, "min": 2, "max": 200 },
                    { "key": "oversold", "label": "Перепроданность", "type": "number", "default": 30, "min": 1, "max": 49 },
                    { "key": "overbought", "label": "Перекупленность", "type": "number", "default": 70, "min": 51, "max": 99 },
                    { "key": "qty", "label": "Кол-во", "type": "number", "default": 1, "min": 0.0001 },
                    { "key": "orderType", "label": "Тип заявки", "type": "enum", "values": ["limit", "market"], "default": "limit" }
                ]
            },
            {
                "id": "buy_and_hold",
                "name": "Купи и держи",
                "description": "Разовая покупка на первой свече и удержание до конца периода.",
                "params": [
                    { "key": "qty", "label": "Кол-во", "type": "number", "default": 1, "min": 0.0001 },
                    { "key": "orderType", "label": "Тип заявки", "type": "enum", "values": ["market", "limit"], "default": "market" }
                ]
            },
            {
                "id": "limit_grid",
                "name": "Лимитная сетка (отступ)",
                "description": "Выставляет лимитную покупку ниже закрытия и лимитную продажу выше средней цены входа.",
                "params": [
                    { "key": "buyOffsetBps", "label": "Отступ покупки (bps)", "type": "number", "default": 50, "min": 1, "max": 5000 },
                    { "key": "takeProfitBps", "label": "Тейк-профит (bps)", "type": "number", "default": 100, "min": 1, "max": 10000 },
                    { "key": "qty", "label": "Кол-во", "type": "number", "default": 1, "min": 0.0001 }
                ]
            },
            {
                "id": "robot_ipc",
                "name": "Робот Phase 4 (IPC v1)",
                "description": "Запускает существующую стратегию-сайдкар по robot IPC v1 без сокета к брокеру и без токенов.",
                "params": [
                    { "key": "robotBin", "label": "Путь к бинарю/скрипту робота", "type": "string", "default": "" },
                    { "key": "qty", "label": "Макс. кол-во", "type": "number", "default": 1, "min": 0.0001 }
                ]
            }
        ]
    })
}

fn param_usize(params: &Value, key: &str, default: usize, min: usize, max: usize) -> usize {
    params
        .get(key)
        .and_then(|v| {
            v.as_u64()
                .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
        })
        .map(|v| (v as usize).clamp(min, max))
        .unwrap_or(default)
}

fn param_f64(params: &Value, key: &str, default: f64) -> f64 {
    params
        .get(key)
        .and_then(|v| {
            v.as_f64()
                .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
        })
        .filter(|v| v.is_finite())
        .unwrap_or(default)
}

fn param_order_type(params: &Value, default: OrderType) -> OrderType {
    match params
        .get("orderType")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("limit") => OrderType::Limit,
        Some("market") => OrderType::Market,
        _ => default,
    }
}

/// Builds a strategy instance from `BacktestConfig`.
pub fn build_strategy(config: &BacktestConfig) -> Result<Box<dyn BacktestStrategy>, ApiError> {
    let id = config.strategy.trim().to_ascii_lowercase();
    let p = &config.params;
    match id.as_str() {
        "sma_cross" => {
            let fast = param_usize(p, "fastPeriod", 10, 2, 500);
            let slow = param_usize(p, "slowPeriod", 30, 3, 2000);
            if fast >= slow {
                return Err(ApiError::new(
                    ErrorCode::InvalidArgument,
                    format!("fastPeriod ({fast}) должен быть меньше slowPeriod ({slow})."),
                ));
            }
            Ok(Box::new(SmaCrossStrategy::new(
                fast,
                slow,
                param_f64(p, "qty", 1.0).max(1e-9),
                param_order_type(p, OrderType::Market),
                param_f64(p, "limitOffsetBps", 0.0),
            )))
        }
        "rsi_reversion" => {
            let period = param_usize(p, "period", 14, 2, 200);
            let oversold = param_f64(p, "oversold", 30.0).clamp(1.0, 49.0);
            let overbought = param_f64(p, "overbought", 70.0).clamp(51.0, 99.0);
            Ok(Box::new(RsiReversionStrategy::new(
                period,
                oversold,
                overbought,
                param_f64(p, "qty", 1.0).max(1e-9),
                param_order_type(p, OrderType::Limit),
            )))
        }
        "buy_and_hold" => Ok(Box::new(BuyAndHoldStrategy {
            qty: param_f64(p, "qty", 1.0).max(1e-9),
            order_type: param_order_type(p, OrderType::Market),
            entered: false,
        })),
        "limit_grid" => Ok(Box::new(LimitGridStrategy {
            buy_offset_bps: param_f64(p, "buyOffsetBps", 50.0).clamp(1.0, 5000.0),
            take_profit_bps: param_f64(p, "takeProfitBps", 100.0).clamp(1.0, 10000.0),
            qty: param_f64(p, "qty", 1.0).max(1e-9),
        })),
        "robot_ipc" => {
            let bin = p
                .get("robotBin")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    ApiError::new(
                        ErrorCode::InvalidArgument,
                        "Для стратегии robot_ipc укажите params.robotBin (путь к роботу/скрипту).",
                    )
                })?;
            Ok(Box::new(RobotIpcStrategy::new(
                bin.to_string(),
                param_f64(p, "qty", 1.0).max(1e-9),
            )))
        }
        other => Err(ApiError::new(
            ErrorCode::InvalidArgument,
            format!(
                "Неизвестная стратегия бэктеста '{other}'. Доступны: sma_cross, rsi_reversion, buy_and_hold, limit_grid, robot_ipc."
            ),
        )),
    }
}

/// O(1)-per-bar SMA crossover strategy (fast enough for 525,600+ 1m bars).
struct SmaCrossStrategy {
    fast_period: usize,
    slow_period: usize,
    qty: f64,
    order_type: OrderType,
    limit_offset_bps: f64,
    fast_win: VecDeque<f64>,
    slow_win: VecDeque<f64>,
    fast_sum: f64,
    slow_sum: f64,
    prev_above: Option<bool>,
}

impl SmaCrossStrategy {
    fn new(
        fast_period: usize,
        slow_period: usize,
        qty: f64,
        order_type: OrderType,
        limit_offset_bps: f64,
    ) -> Self {
        Self {
            fast_period,
            slow_period,
            qty,
            order_type,
            limit_offset_bps,
            fast_win: VecDeque::with_capacity(fast_period + 1),
            slow_win: VecDeque::with_capacity(slow_period + 1),
            fast_sum: 0.0,
            slow_sum: 0.0,
            prev_above: None,
        }
    }
}

impl BacktestStrategy for SmaCrossStrategy {
    fn on_bar(&mut self, ctx: &StrategyContext<'_>) -> Vec<StrategyAction> {
        let c = ctx.bar.close;
        self.fast_win.push_back(c);
        self.fast_sum += c;
        if self.fast_win.len() > self.fast_period {
            self.fast_sum -= self.fast_win.pop_front().unwrap_or(0.0);
        }
        self.slow_win.push_back(c);
        self.slow_sum += c;
        if self.slow_win.len() > self.slow_period {
            self.slow_sum -= self.slow_win.pop_front().unwrap_or(0.0);
        }
        if self.slow_win.len() < self.slow_period {
            return Vec::new();
        }
        let fast_sma = self.fast_sum / self.fast_period as f64;
        let slow_sma = self.slow_sum / self.slow_period as f64;
        let above = fast_sma > slow_sma;
        let prev = self.prev_above.replace(above);
        let mut actions = Vec::new();
        if let Some(was_above) = prev {
            if !was_above && above && ctx.position_qty <= 0.0 {
                let limit_price = match self.order_type {
                    OrderType::Limit => Some(c * (1.0 - self.limit_offset_bps / 10_000.0)),
                    OrderType::Market => None,
                };
                if !ctx.open_orders.is_empty() {
                    actions.push(StrategyAction::CancelAll);
                }
                actions.push(StrategyAction::Place(OrderIntent {
                    side: Side::Buy,
                    order_type: self.order_type,
                    qty: self.qty,
                    limit_price,
                    client_order_id: None,
                }));
            } else if was_above && !above && ctx.position_qty > 0.0 {
                let limit_price = match self.order_type {
                    OrderType::Limit => Some(c * (1.0 + self.limit_offset_bps / 10_000.0)),
                    OrderType::Market => None,
                };
                if !ctx.open_orders.is_empty() {
                    actions.push(StrategyAction::CancelAll);
                }
                actions.push(StrategyAction::Place(OrderIntent {
                    side: Side::Sell,
                    order_type: self.order_type,
                    qty: ctx.position_qty,
                    limit_price,
                    client_order_id: None,
                }));
            }
        }
        actions
    }
}

/// O(1)-per-bar Wilder RSI mean-reversion strategy.
struct RsiReversionStrategy {
    period: usize,
    oversold: f64,
    overbought: f64,
    qty: f64,
    order_type: OrderType,
    prev_close: Option<f64>,
    count: usize,
    avg_gain: f64,
    avg_loss: f64,
}

impl RsiReversionStrategy {
    fn new(period: usize, oversold: f64, overbought: f64, qty: f64, order_type: OrderType) -> Self {
        Self {
            period,
            oversold,
            overbought,
            qty,
            order_type,
            prev_close: None,
            count: 0,
            avg_gain: 0.0,
            avg_loss: 0.0,
        }
    }
}

impl BacktestStrategy for RsiReversionStrategy {
    fn on_bar(&mut self, ctx: &StrategyContext<'_>) -> Vec<StrategyAction> {
        let close = ctx.bar.close;
        let Some(prev) = self.prev_close.replace(close) else {
            return Vec::new();
        };
        let delta = close - prev;
        let gain = delta.max(0.0);
        let loss = (-delta).max(0.0);
        self.count += 1;
        if self.count <= self.period {
            self.avg_gain += gain / self.period as f64;
            self.avg_loss += loss / self.period as f64;
            if self.count < self.period {
                return Vec::new();
            }
        } else {
            let p = self.period as f64;
            self.avg_gain = (self.avg_gain * (p - 1.0) + gain) / p;
            self.avg_loss = (self.avg_loss * (p - 1.0) + loss) / p;
        }
        let rsi = if self.avg_loss == 0.0 {
            100.0
        } else {
            100.0 - (100.0 / (1.0 + self.avg_gain / self.avg_loss))
        };
        let mut actions = Vec::new();
        if rsi <= self.oversold && ctx.position_qty <= 0.0 && ctx.open_orders.is_empty() {
            actions.push(StrategyAction::Place(OrderIntent {
                side: Side::Buy,
                order_type: self.order_type,
                qty: self.qty,
                limit_price: (self.order_type == OrderType::Limit).then_some(close),
                client_order_id: None,
            }));
        } else if rsi >= self.overbought && ctx.position_qty > 0.0 {
            if !ctx.open_orders.is_empty() {
                actions.push(StrategyAction::CancelAll);
            }
            actions.push(StrategyAction::Place(OrderIntent {
                side: Side::Sell,
                order_type: self.order_type,
                qty: ctx.position_qty,
                limit_price: (self.order_type == OrderType::Limit).then_some(close),
                client_order_id: None,
            }));
        }
        actions
    }
}

struct BuyAndHoldStrategy {
    qty: f64,
    order_type: OrderType,
    entered: bool,
}

impl BacktestStrategy for BuyAndHoldStrategy {
    fn on_bar(&mut self, ctx: &StrategyContext<'_>) -> Vec<StrategyAction> {
        if self.entered {
            return Vec::new();
        }
        self.entered = true;
        vec![StrategyAction::Place(OrderIntent {
            side: Side::Buy,
            order_type: self.order_type,
            qty: self.qty,
            limit_price: (self.order_type == OrderType::Limit).then_some(ctx.bar.close),
            client_order_id: Some("bh-entry".into()),
        })]
    }
}

struct LimitGridStrategy {
    buy_offset_bps: f64,
    take_profit_bps: f64,
    qty: f64,
}

impl BacktestStrategy for LimitGridStrategy {
    fn on_bar(&mut self, ctx: &StrategyContext<'_>) -> Vec<StrategyAction> {
        let mut actions = Vec::new();
        if ctx.position_qty <= 0.0 {
            // Keep one resting buy limit below close.
            if !ctx.open_orders.is_empty() {
                actions.push(StrategyAction::CancelAll);
            }
            let bid = ctx.bar.close * (1.0 - self.buy_offset_bps / 10_000.0);
            actions.push(StrategyAction::Place(OrderIntent {
                side: Side::Buy,
                order_type: OrderType::Limit,
                qty: self.qty,
                limit_price: Some(bid),
                client_order_id: None,
            }));
        } else if ctx.open_orders.is_empty() {
            let target = ctx.avg_entry_price * (1.0 + self.take_profit_bps / 10_000.0);
            actions.push(StrategyAction::Place(OrderIntent {
                side: Side::Sell,
                order_type: OrderType::Limit,
                qty: ctx.position_qty,
                limit_price: Some(target),
                client_order_id: None,
            }));
        }
        actions
    }
}

/// Runs an existing Phase 4 robot sidecar (IPC v1 on stdio) once against the
/// historical bar context. Strips all broker tokens from the child environment.
struct RobotIpcStrategy {
    robot_bin: String,
    max_qty: f64,
    ran: bool,
}

impl RobotIpcStrategy {
    fn new(robot_bin: String, max_qty: f64) -> Self {
        Self {
            robot_bin,
            max_qty,
            ran: false,
        }
    }

    fn spawn_and_collect(&self, ctx: &StrategyContext<'_>) -> Vec<StrategyAction> {
        let path = Path::new(&self.robot_bin);
        let mut cmd = if path.extension().and_then(|e| e.to_str()) == Some("py") {
            let mut c = Command::new(if cfg!(windows) { "python" } else { "python3" });
            c.arg(path);
            c
        } else {
            Command::new(path)
        };
        // Isolate sidecar: never leak broker or bridge secrets.
        for (k, _) in std::env::vars() {
            let u = k.to_ascii_uppercase();
            if u.contains("TOKEN")
                || u.contains("SECRET")
                || u.contains("API_KEY")
                || u.contains("PASSWORD")
            {
                cmd.env_remove(&k);
            }
        }
        cmd.env("DESK_STRATEGY_PRICE", format!("{:.6}", ctx.bar.close));
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let Ok(mut child) = cmd.spawn() else {
            return Vec::new();
        };
        let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.kill();
            return Vec::new();
        };
        let mut reader = BufReader::new(stdout);
        let mut actions = Vec::new();
        let hello_msg = hello("backtest", "backtest:sim:SIM");
        if let Ok(line) = encode_line(&hello_msg) {
            let _ = stdin.write_all(line.as_bytes());
            let _ = stdin.flush();
        }

        let mut line = String::new();
        let mut calls = 0usize;
        while calls < 64 {
            line.clear();
            match reader.read_line(&mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) => {}
            }
            let Ok(msg) = decode_line(&line) else {
                break;
            };
            match msg {
                IpcMessage::Ready { .. } => {}
                IpcMessage::Call {
                    id, method, params, ..
                } => {
                    calls += 1;
                    let reply = match method.as_str() {
                        "get_status" => result_ok(
                            id,
                            json!({
                                "backtest": true,
                                "robotId": "backtest",
                                "accountKey": "backtest:sim:SIM",
                                "allowedTickers": [{ "ticker": ctx.config.ticker, "venue": ctx.config.venue }],
                                "maxQtyLots": self.max_qty,
                                "bar": ctx.bar,
                            }),
                        ),
                        "preview" => result_ok(id, json!({ "ok": true, "dryRun": true })),
                        "place" => {
                            let side = match params.get("side").and_then(Value::as_str) {
                                Some("sell") => Side::Sell,
                                _ => Side::Buy,
                            };
                            let qty = params
                                .get("qty")
                                .or_else(|| params.get("qtyLots"))
                                .and_then(|v| {
                                    v.as_f64()
                                        .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
                                })
                                .unwrap_or(self.max_qty)
                                .min(self.max_qty);
                            let limit_price = params.get("price").and_then(|v| {
                                v.as_f64()
                                    .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
                            });
                            let order_type = if limit_price.is_some() {
                                OrderType::Limit
                            } else {
                                OrderType::Market
                            };
                            actions.push(StrategyAction::Place(OrderIntent {
                                side,
                                order_type,
                                qty,
                                limit_price,
                                client_order_id: None,
                            }));
                            result_ok(id, json!({ "ok": true, "dryRun": true, "simulated": true }))
                        }
                        "cancel" => {
                            if let Some(oid) = params.get("orderId").and_then(Value::as_str) {
                                actions.push(StrategyAction::Cancel(oid.to_string()));
                            }
                            result_ok(id, json!({ "ok": true }))
                        }
                        other => result_err(
                            id,
                            &ApiError::new(
                                ErrorCode::Unsupported,
                                format!("Метод {other} не поддерживается в бэктесте."),
                            ),
                        ),
                    };
                    if let Ok(encoded) = encode_line(&reply) {
                        let _ = stdin.write_all(encoded.as_bytes());
                        let _ = stdin.flush();
                    }
                    // After a place call, cleanly shut down single-pass strategies like preview_once.py.
                    if method == "place" {
                        if let Ok(shut) = encode_line(&shutdown()) {
                            let _ = stdin.write_all(shut.as_bytes());
                            let _ = stdin.flush();
                        }
                        break;
                    }
                }
                IpcMessage::Shutdown { .. } => break,
                _ => {}
            }
        }
        let _ = child.kill();
        let _ = child.wait();
        actions
    }
}

impl BacktestStrategy for RobotIpcStrategy {
    fn on_bar(&mut self, ctx: &StrategyContext<'_>) -> Vec<StrategyAction> {
        if self.ran {
            return Vec::new();
        }
        self.ran = true;
        self.spawn_and_collect(ctx)
    }
}
