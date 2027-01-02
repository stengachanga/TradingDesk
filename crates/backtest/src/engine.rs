//! Deterministic historical backtest simulation engine (P6-3).
//!
//! Guarantees:
//! - Strictly zero look-ahead: `strategy.on_bar(i)` only sees `&bars[..=i]`,
//!   and any order placed on bar `i` is only eligible to fill from bar `i + 1`.
//! - Streaming O(1)-memory metrics (peak, max drawdown, Welford Sharpe, exposure, FIFO PnL).
//! - Bounded equity curve (min/max preserving downsampling) and bounded trades list.
//! - Cooperative cancellation via `AtomicBool` and progress reporting via `AtomicU64`.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

use desk_core::{ApiError, ErrorCode, Side};

use crate::model::{
    BacktestConfig, BacktestMetrics, BacktestResult, BacktestTrade, Bar, EquityPoint, OrderIntent,
    OrderType, WorkingOrder, BACKTEST_DISCLAIMER_RU, FILL_MODEL_RU,
};
use crate::strategy::{build_strategy, BacktestStrategy, StrategyAction, StrategyContext};

#[derive(Clone)]
pub struct BacktestControl {
    pub cancel: Arc<AtomicBool>,
    pub processed: Arc<AtomicU64>,
    pub total: Arc<AtomicU64>,
}

impl Default for BacktestControl {
    fn default() -> Self {
        Self {
            cancel: Arc::new(AtomicBool::new(false)),
            processed: Arc::new(AtomicU64::new(0)),
            total: Arc::new(AtomicU64::new(0)),
        }
    }
}

pub fn round_price_to_step(price: f64, step: f64) -> f64 {
    if !step.is_finite() || step <= 0.0 {
        return price;
    }
    (price / step).round() * step
}

pub fn floor_qty_to_lot(qty: f64, lot_size: f64, fractional: bool) -> f64 {
    if !qty.is_finite() || qty <= 0.0 {
        return 0.0;
    }
    let step = if fractional {
        if lot_size.is_finite() && lot_size > 0.0 {
            lot_size
        } else {
            1e-8
        }
    } else {
        lot_size.max(1.0).round()
    };
    let units = ((qty / step) + 1e-12).floor();
    if units <= 0.0 {
        0.0
    } else {
        units * step
    }
}

/// Annualization factor for bar-to-bar Sharpe ratio based on interval and venue.
pub fn periods_per_year(interval: &str, fractional: bool) -> f64 {
    let trading_days = if fractional { 365.0 } else { 252.0 };
    let hours_per_day = if fractional { 24.0 } else { 6.5 };
    match interval.trim().to_ascii_lowercase().as_str() {
        "1m" => trading_days * hours_per_day * 60.0,
        "5m" => trading_days * hours_per_day * 12.0,
        "15m" => trading_days * hours_per_day * 4.0,
        "1h" | "60m" => trading_days * hours_per_day,
        "w" | "1w" => 52.0,
        _ => trading_days,
    }
}

/// Validates config and runs a built-in (or robot_ipc) strategy on `bars`.
pub fn run_backtest(
    config: &BacktestConfig,
    bars: &[Bar],
    control: Option<&BacktestControl>,
) -> Result<BacktestResult, ApiError> {
    let mut strategy = build_strategy(config)?;
    run_backtest_with_strategy(config, bars, strategy.as_mut(), control)
}

/// Runs any custom `BacktestStrategy` implementation on `bars`.
pub fn run_backtest_with_strategy(
    config: &BacktestConfig,
    bars: &[Bar],
    strategy: &mut dyn BacktestStrategy,
    control: Option<&BacktestControl>,
) -> Result<BacktestResult, ApiError> {
    if !config.initial_cash.is_finite() || config.initial_cash <= 0.0 {
        return Err(ApiError::new(
            ErrorCode::InvalidArgument,
            "initialCash должен быть положительным числом.",
        ));
    }
    if !config.commission_bps.is_finite() || config.commission_bps < 0.0 {
        return Err(ApiError::new(
            ErrorCode::InvalidArgument,
            "commissionBps не может быть отрицательным.",
        ));
    }
    if !config.slippage_bps.is_finite() || config.slippage_bps < 0.0 {
        return Err(ApiError::new(
            ErrorCode::InvalidArgument,
            "slippageBps не может быть отрицательным.",
        ));
    }

    // Filter by optional [from, to] period without copying if unfiltered.
    let start_idx = config
        .from
        .map(|f| bars.partition_point(|b| b.time < f))
        .unwrap_or(0);
    let end_idx = config
        .to
        .map(|t| bars.partition_point(|b| b.time <= t))
        .unwrap_or(bars.len());
    let slice = if start_idx < end_idx {
        &bars[start_idx..end_idx]
    } else {
        &[]
    };
    if slice.is_empty() {
        return Err(ApiError::new(
            ErrorCode::InvalidArgument,
            "Нет свечей в выбранном диапазоне для запуска бэктеста.",
        ));
    }

    let started = Instant::now();
    let total_bars = slice.len();
    if let Some(ctrl) = control {
        ctrl.total.store(total_bars as u64, Ordering::Relaxed);
        ctrl.processed.store(0, Ordering::Relaxed);
    }

    let max_eq = config.max_equity_points.max(2);
    let eq_stride = (total_bars / max_eq).max(1);
    let max_trades = config.max_trades.max(1);

    let mut cash = config.initial_cash;
    let mut position_qty = 0.0_f64;
    let mut fifo_lots: VecDeque<(f64, f64)> = VecDeque::new(); // (qty, net_entry_price)
    let mut open_orders: Vec<WorkingOrder> = Vec::new();
    let mut next_order_id = 1_u64;
    let mut next_trade_id = 1_u64;

    let mut trades: Vec<BacktestTrade> = Vec::new();
    let mut trades_truncated = false;
    let mut equity_curve: Vec<EquityPoint> = Vec::with_capacity(max_eq.min(total_bars) + 2);

    // Streaming metrics (O(1) memory).
    let mut peak_equity = config.initial_cash;
    let mut max_drawdown_pct = 0.0_f64;
    let mut prev_equity = config.initial_cash;
    let mut ret_count = 0_u64;
    let mut ret_mean = 0.0_f64;
    let mut ret_m2 = 0.0_f64;
    let mut exposed_bars = 0_usize;
    let mut total_commission = 0.0_f64;
    let mut closed_trades_count = 0_u64;
    let mut winning_trades = 0_u64;
    let mut losing_trades = 0_u64;
    let mut gross_profit = 0.0_f64;
    let mut gross_loss = 0.0_f64;

    let mut cancelled = false;
    let mut bars_processed = 0_usize;

    for i in 0..total_bars {
        if i % 1024 == 0 {
            if let Some(ctrl) = control {
                ctrl.processed.store(i as u64, Ordering::Relaxed);
                if ctrl.cancel.load(Ordering::Relaxed) {
                    cancelled = true;
                    break;
                }
            }
        }

        let bar = &slice[i];

        // 1. Try to fill orders submitted on strictly earlier bars (submitted_bar < i).
        if !open_orders.is_empty() {
            let mut remaining = Vec::with_capacity(open_orders.len());
            for order in open_orders.drain(..) {
                if order.submitted_bar >= i {
                    remaining.push(order);
                    continue;
                }
                let fill_price_opt = match order.order_type {
                    OrderType::Market => {
                        let mult = match order.side {
                            Side::Buy => 1.0 + config.slippage_bps / 10_000.0,
                            Side::Sell => 1.0 - config.slippage_bps / 10_000.0,
                        };
                        Some(round_price_to_step(
                            (bar.open * mult).max(config.price_step),
                            config.price_step,
                        ))
                    }
                    OrderType::Limit => {
                        let limit = order.limit_price.unwrap_or(bar.open);
                        match order.side {
                            Side::Buy if bar.low <= limit => {
                                Some(round_price_to_step(bar.open.min(limit), config.price_step))
                            }
                            Side::Sell if bar.high >= limit => {
                                Some(round_price_to_step(bar.open.max(limit), config.price_step))
                            }
                            _ => None,
                        }
                    }
                };

                let Some(fill_price) = fill_price_opt else {
                    remaining.push(order);
                    continue;
                };

                // Execute fill with cash/position checks.
                let qty = match order.side {
                    Side::Buy => {
                        let max_affordable =
                            cash / (fill_price * (1.0 + config.commission_bps / 10_000.0));
                        let capped = order.qty.min(max_affordable);
                        floor_qty_to_lot(capped, config.lot_size, config.fractional)
                    }
                    Side::Sell => {
                        let capped = order.qty.min(position_qty.max(0.0));
                        floor_qty_to_lot(capped, config.lot_size, config.fractional)
                    }
                };
                if qty <= 0.0 {
                    continue;
                }

                let notional = qty * fill_price;
                let commission = notional * (config.commission_bps / 10_000.0);
                total_commission += commission;

                let mut realized_pnl = 0.0;
                match order.side {
                    Side::Buy => {
                        cash -= notional + commission;
                        position_qty += qty;
                        let effective_cost = (notional + commission) / qty;
                        fifo_lots.push_back((qty, effective_cost));
                    }
                    Side::Sell => {
                        cash += notional - commission;
                        position_qty = (position_qty - qty).max(0.0);
                        let mut to_close = qty;
                        let mut cost_basis = 0.0;
                        while to_close > 1e-12 {
                            let Some((lot_qty, lot_price)) = fifo_lots.front_mut() else {
                                break;
                            };
                            let take = to_close.min(*lot_qty);
                            cost_basis += take * *lot_price;
                            *lot_qty -= take;
                            to_close -= take;
                            if *lot_qty <= 1e-12 {
                                fifo_lots.pop_front();
                            }
                        }
                        realized_pnl = (notional - commission) - cost_basis;
                        closed_trades_count += 1;
                        if realized_pnl > 0.0 {
                            winning_trades += 1;
                            gross_profit += realized_pnl;
                        } else if realized_pnl < 0.0 {
                            losing_trades += 1;
                            gross_loss += -realized_pnl;
                        }
                    }
                }

                let trade = BacktestTrade {
                    trade_id: next_trade_id,
                    order_id: order.order_id,
                    bar_index: i,
                    time: bar.time,
                    side: order.side,
                    order_type: order.order_type,
                    qty,
                    price: fill_price,
                    notional,
                    commission,
                    realized_pnl,
                    position_after: position_qty,
                };
                next_trade_id += 1;
                if trades.len() < max_trades {
                    trades.push(trade);
                } else {
                    trades_truncated = true;
                }
            }
            open_orders = remaining;
        }

        // 2. Mark-to-market equity at bar close.
        let equity = cash + position_qty * bar.close;
        if position_qty > 1e-12 {
            exposed_bars += 1;
        }
        if equity > peak_equity {
            peak_equity = equity;
        }
        let dd_pct = if peak_equity > 0.0 {
            ((peak_equity - equity) / peak_equity).max(0.0) * 100.0
        } else {
            0.0
        };
        if dd_pct > max_drawdown_pct {
            max_drawdown_pct = dd_pct;
        }

        if i > 0 && prev_equity > 0.0 {
            let r = (equity - prev_equity) / prev_equity;
            ret_count += 1;
            let delta = r - ret_mean;
            ret_mean += delta / ret_count as f64;
            let delta2 = r - ret_mean;
            ret_m2 += delta * delta2;
        }
        prev_equity = equity;

        if i == 0 || i + 1 == total_bars || i % eq_stride == 0 {
            equity_curve.push(EquityPoint {
                time: bar.time,
                equity,
                cash,
                position_qty,
                drawdown_pct: dd_pct,
            });
        }

        // 3. Call strategy with strictly non-future history &bars[..=i].
        let avg_entry_price = if position_qty > 1e-12 {
            let total_cost: f64 = fifo_lots.iter().map(|(q, p)| q * p).sum();
            let total_q: f64 = fifo_lots.iter().map(|(q, _)| *q).sum();
            if total_q > 1e-12 {
                total_cost / total_q
            } else {
                0.0
            }
        } else {
            0.0
        };

        let ctx = StrategyContext {
            bar_index: i,
            bar,
            history: &slice[..=i],
            position_qty,
            avg_entry_price,
            cash,
            equity,
            open_orders: &open_orders,
            config,
        };
        let actions = strategy.on_bar(&ctx);
        for action in actions {
            match action {
                StrategyAction::CancelAll => open_orders.clear(),
                StrategyAction::Cancel(oid) => open_orders.retain(|o| o.order_id != oid),
                StrategyAction::Place(intent) => {
                    if let Some(order) =
                        validate_intent(&intent, config, i, bar.time, next_order_id)
                    {
                        next_order_id += 1;
                        open_orders.push(order);
                    }
                }
            }
        }
        bars_processed = i + 1;
    }

    if let Some(ctrl) = control {
        ctrl.processed
            .store(bars_processed as u64, Ordering::Relaxed);
    }

    let final_equity = prev_equity;
    let net_profit = final_equity - config.initial_cash;
    let total_return_pct = (net_profit / config.initial_cash) * 100.0;
    let win_rate_pct = if closed_trades_count > 0 {
        Some((winning_trades as f64 / closed_trades_count as f64) * 100.0)
    } else {
        None
    };
    let profit_factor = if gross_loss > 0.0 {
        Some(gross_profit / gross_loss)
    } else {
        None
    };
    let ann = periods_per_year(&config.interval, config.fractional);
    let sharpe_ratio = if ret_count >= 2 {
        let var = ret_m2 / (ret_count - 1) as f64;
        let std = var.sqrt();
        if std > 1e-12 {
            Some((ret_mean / std) * ann.sqrt())
        } else {
            None
        }
    } else {
        None
    };
    let exposure_pct = if bars_processed > 0 {
        (exposed_bars as f64 / bars_processed as f64) * 100.0
    } else {
        0.0
    };

    Ok(BacktestResult {
        ticker: config.ticker.clone(),
        venue: config.venue.clone(),
        interval: config.interval.clone(),
        strategy: config.strategy.clone(),
        params: config.params.clone(),
        fill_model: FILL_MODEL_RU.to_string(),
        cancelled,
        elapsed_ms: started.elapsed().as_millis() as u64,
        metrics: BacktestMetrics {
            initial_cash: config.initial_cash,
            final_equity,
            net_profit,
            total_return_pct,
            max_drawdown_pct,
            trades_count: next_trade_id - 1,
            closed_trades_count,
            winning_trades,
            losing_trades,
            win_rate_pct,
            profit_factor,
            sharpe_ratio,
            sharpe_periods_per_year: ann,
            sharpe_formula: "Sharpe = (mean(r_i) / std_sample(r_i)) * sqrt(periodsPerYear), r_i = (E_i - E_{i-1}) / E_{i-1}, Rf = 0".to_string(),
            exposure_pct,
            total_commission,
            bars_processed,
        },
        equity_curve,
        trades,
        trades_truncated,
        disclaimer: BACKTEST_DISCLAIMER_RU.to_string(),
    })
}

fn validate_intent(
    intent: &OrderIntent,
    config: &BacktestConfig,
    bar_index: usize,
    bar_time: i64,
    next_id: u64,
) -> Option<WorkingOrder> {
    let qty = floor_qty_to_lot(intent.qty, config.lot_size, config.fractional);
    if qty <= 0.0 {
        return None;
    }
    let limit_price = match intent.order_type {
        OrderType::Market => None,
        OrderType::Limit => {
            let p = intent.limit_price?;
            if !p.is_finite() || p <= 0.0 {
                return None;
            }
            Some(round_price_to_step(p, config.price_step))
        }
    };
    Some(WorkingOrder {
        order_id: intent
            .client_order_id
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| format!("bt-{next_id}")),
        side: intent.side,
        order_type: intent.order_type,
        qty,
        limit_price,
        submitted_bar: bar_index,
        submitted_time: bar_time,
    })
}
