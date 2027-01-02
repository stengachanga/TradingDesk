//! Deterministic historical backtest engine for TradingDesk (P6-3).
//!
//! Runs existing robot strategies (Phase 4 IPC v1) and built-in strategies on
//! historical candles from any connected adapter or CSV import. Never places
//! real broker orders.

pub mod csv;
pub mod engine;
pub mod model;
pub mod strategy;

pub use csv::{export_equity_csv, export_trades_csv, parse_candles_csv};
pub use engine::{
    floor_qty_to_lot, periods_per_year, round_price_to_step, run_backtest,
    run_backtest_with_strategy, BacktestControl,
};
pub use model::{
    BacktestConfig, BacktestMetrics, BacktestResult, BacktestTrade, Bar, EquityPoint, OrderIntent,
    OrderType, WorkingOrder, BACKTEST_DISCLAIMER_RU, FILL_MODEL_RU,
};
pub use strategy::{
    build_strategy, strategy_catalog, BacktestStrategy, StrategyAction, StrategyContext,
};

#[cfg(test)]
mod tests {
    use super::*;
    use desk_core::Side;
    use serde_json::json;
    use std::sync::atomic::Ordering;

    // Strictly fictional synthetic wave bars.
    fn synthetic_bars(n: usize, start_ts: i64, step_sec: i64) -> Vec<Bar> {
        let mut bars = Vec::with_capacity(n);
        let mut price = 100.0_f64;
        for i in 0..n {
            let phase = (i as f64 * 0.15).sin();
            let open = price;
            let delta = phase * 1.5;
            let close = (open + delta).max(10.0);
            let high = open.max(close) + 0.8;
            let low = (open.min(close) - 0.8).max(1.0);
            bars.push(Bar {
                time: start_ts + (i as i64) * step_sec,
                open,
                high,
                low,
                close,
                volume: 1000.0 + (i % 50) as f64 * 10.0,
            });
            price = close;
        }
        bars
    }

    #[test]
    fn deterministic_repeatability() {
        let bars = synthetic_bars(200, 1_700_000_000, 86_400);
        let cfg = BacktestConfig {
            strategy: "sma_cross".into(),
            params: json!({ "fastPeriod": 5, "slowPeriod": 15, "qty": 10 }),
            ..Default::default()
        };
        let r1 = run_backtest(&cfg, &bars, None).unwrap();
        let r2 = run_backtest(&cfg, &bars, None).unwrap();
        assert_eq!(r1.metrics, r2.metrics);
        assert_eq!(r1.trades, r2.trades);
        assert_eq!(r1.equity_curve, r2.equity_curve);
        assert!(r1.metrics.trades_count > 0);
    }

    #[test]
    fn strictly_no_look_ahead_bias() {
        // Modifying future bars after cutoff k must NOT alter any decision or fill at <= k.
        let bars_a = synthetic_bars(120, 1_700_000_000, 86_400);
        let mut bars_b = bars_a.clone();
        let cutoff = 60;
        for b in &mut bars_b[cutoff + 1..] {
            b.open *= 5.0;
            b.high *= 5.0;
            b.low *= 5.0;
            b.close *= 5.0;
        }
        let cfg = BacktestConfig {
            strategy: "sma_cross".into(),
            params: json!({ "fastPeriod": 5, "slowPeriod": 15, "qty": 5 }),
            max_equity_points: 500,
            ..Default::default()
        };
        let ra = run_backtest(&cfg, &bars_a, None).unwrap();
        let rb = run_backtest(&cfg, &bars_b, None).unwrap();

        let trades_a: Vec<_> = ra.trades.iter().filter(|t| t.bar_index <= cutoff).collect();
        let trades_b: Vec<_> = rb.trades.iter().filter(|t| t.bar_index <= cutoff).collect();
        assert_eq!(
            trades_a, trades_b,
            "future bars must not influence past fills"
        );

        let eq_a: Vec<_> = ra.equity_curve.iter().take(cutoff + 1).collect();
        let eq_b: Vec<_> = rb.equity_curve.iter().take(cutoff + 1).collect();
        assert_eq!(eq_a, eq_b, "future bars must not influence past equity");
    }

    #[test]
    fn limit_order_fills_only_when_crossed_on_subsequent_bar() {
        struct OneLimitBuy;
        impl BacktestStrategy for OneLimitBuy {
            fn on_bar(&mut self, ctx: &StrategyContext<'_>) -> Vec<StrategyAction> {
                if ctx.bar_index == 0 {
                    vec![StrategyAction::Place(OrderIntent {
                        side: Side::Buy,
                        order_type: OrderType::Limit,
                        qty: 2.0,
                        limit_price: Some(95.0),
                        client_order_id: Some("lim-1".into()),
                    })]
                } else {
                    Vec::new()
                }
            }
        }

        let bars = vec![
            // Bar 0: even though low <= 95, order submitted on bar 0 MUST NOT fill on bar 0.
            Bar {
                time: 1000,
                open: 100.0,
                high: 101.0,
                low: 90.0,
                close: 100.0,
                volume: 10.0,
            },
            // Bar 1: low is 96 -> does not cross 95.
            Bar {
                time: 2000,
                open: 100.0,
                high: 102.0,
                low: 96.0,
                close: 99.0,
                volume: 10.0,
            },
            // Bar 2: open 98, low 94 -> crosses 95 -> fills at min(98, 95) = 95.
            Bar {
                time: 3000,
                open: 98.0,
                high: 99.0,
                low: 94.0,
                close: 97.0,
                volume: 10.0,
            },
        ];
        let cfg = BacktestConfig {
            commission_bps: 10.0,
            slippage_bps: 0.0,
            ..Default::default()
        };
        let mut strat = OneLimitBuy;
        let res = run_backtest_with_strategy(&cfg, &bars, &mut strat, None).unwrap();
        assert_eq!(res.trades.len(), 1);
        assert_eq!(res.trades[0].bar_index, 2);
        assert!((res.trades[0].price - 95.0).abs() < 1e-9);
        assert!((res.trades[0].commission - 0.19).abs() < 1e-9);
    }

    #[test]
    fn fractional_crypto_qty_and_price_step_rounding() {
        let bars = vec![
            Bar {
                time: 1000,
                open: 10_000.0,
                high: 10_050.0,
                low: 9_950.0,
                close: 10_000.0,
                volume: 5.0,
            },
            Bar {
                time: 2000,
                open: 10_000.0,
                high: 10_100.0,
                low: 9_900.0,
                close: 10_050.0,
                volume: 5.0,
            },
        ];
        let cfg = BacktestConfig {
            ticker: "BTC/USDT".into(),
            venue: "BINANCE".into(),
            strategy: "buy_and_hold".into(),
            params: json!({ "qty": 0.00157, "orderType": "market" }),
            lot_size: 0.0001,
            price_step: 0.01,
            fractional: true,
            commission_bps: 8.0,
            slippage_bps: 0.0,
            ..Default::default()
        };
        let res = run_backtest(&cfg, &bars, None).unwrap();
        assert_eq!(res.trades.len(), 1);
        assert!((res.trades[0].qty - 0.0015).abs() < 1e-9);
    }

    #[test]
    fn csv_import_and_export_roundtrip() {
        let csv_in = "time,open,high,low,close,volume
2026-01-01,100,105,98,102,500
2026-01-02,102,108,101,106,600
2026-01-03,106,110,104,109,700
";
        let bars = parse_candles_csv(csv_in).unwrap();
        assert_eq!(bars.len(), 3);
        let cfg = BacktestConfig {
            strategy: "buy_and_hold".into(),
            params: json!({ "qty": 2 }),
            ..Default::default()
        };
        let res = run_backtest(&cfg, &bars, None).unwrap();
        let trades_csv = export_trades_csv(&res.trades);
        assert!(trades_csv.starts_with("tradeId,orderId,"));
        assert!(trades_csv.lines().count() == 2);
        let eq_csv = export_equity_csv(&res.equity_curve);
        assert!(eq_csv.starts_with("time,equity,cash,positionQty,drawdownPct"));
    }

    #[test]
    fn cooperative_cancellation_stops_early() {
        let bars = synthetic_bars(20_000, 1_700_000_000, 60);
        let ctrl = BacktestControl::default();
        ctrl.cancel.store(true, Ordering::Relaxed);
        let cfg = BacktestConfig {
            interval: "1m".into(),
            ..Default::default()
        };
        let res = run_backtest(&cfg, &bars, Some(&ctrl)).unwrap();
        assert!(res.cancelled);
        assert_eq!(res.metrics.bars_processed, 0);
    }

    #[test]
    fn robot_ipc_strategy_runs_preview_once_without_broker_tokens() {
        let script = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../strategies/preview_once.py");
        if !script.is_file() {
            return;
        }
        let bars = synthetic_bars(10, 1_700_000_000, 86_400);
        let cfg = BacktestConfig {
            ticker: "DEMO".into(),
            venue: "MOEX".into(),
            strategy: "robot_ipc".into(),
            params: json!({ "robotBin": script.to_string_lossy(), "qty": 2 }),
            ..Default::default()
        };
        let res = run_backtest(&cfg, &bars, None).unwrap();
        // preview_once.py places one limit order on bar 0 at bar[0].close, filled on a subsequent bar.
        assert!(!res.cancelled);
        assert!(res.metrics.bars_processed == 10);
    }

    #[test]
    fn benchmark_one_year_1m_candles_bounded_memory() {
        // 1 year of 1m bars = 525,600 candles (fictional wave).
        let n = 525_600;
        let bars = synthetic_bars(n, 1_700_000_000, 60);
        let cfg = BacktestConfig {
            ticker: "BENCH/USDT".into(),
            venue: "BINANCE".into(),
            interval: "1m".into(),
            strategy: "sma_cross".into(),
            params: json!({ "fastPeriod": 20, "slowPeriod": 60, "qty": 0.1 }),
            lot_size: 0.001,
            price_step: 0.01,
            fractional: true,
            max_equity_points: 1000,
            max_trades: 2000,
            ..Default::default()
        };
        let res = run_backtest(&cfg, &bars, None).unwrap();
        assert_eq!(res.metrics.bars_processed, n);
        assert!(res.equity_curve.len() <= 1005);
        assert!(res.trades.len() <= 2000);
        assert!(res.metrics.trades_count > 100);
        eprintln!(
            "BENCHMARK 525600x1m bars: elapsed={}ms, trades_total={}, eq_pts={}",
            res.elapsed_ms,
            res.metrics.trades_count,
            res.equity_curve.len()
        );
    }
}
