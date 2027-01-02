//! Domain types for the P6-3 deterministic backtest engine.

use desk_core::Side;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// Single OHLCV candle (unix seconds, strictly ordered).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Bar {
    pub time: i64,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    #[serde(default)]
    pub volume: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OrderType {
    Market,
    Limit,
}

impl Default for OrderType {
    fn default() -> Self {
        Self::Market
    }
}

/// Strategy order intent, mirroring engine order semantics.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrderIntent {
    pub side: Side,
    #[serde(default)]
    pub order_type: OrderType,
    pub qty: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit_price: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_order_id: Option<String>,
}

/// Resting order in the simulated order book (active from submitted_bar + 1).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkingOrder {
    pub order_id: String,
    pub side: Side,
    pub order_type: OrderType,
    pub qty: f64,
    pub limit_price: Option<f64>,
    pub submitted_bar: usize,
    pub submitted_time: i64,
}

/// Executed fill in the backtest.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BacktestTrade {
    pub trade_id: u64,
    pub order_id: String,
    pub bar_index: usize,
    pub time: i64,
    pub side: Side,
    pub order_type: OrderType,
    pub qty: f64,
    pub price: f64,
    pub notional: f64,
    pub commission: f64,
    pub realized_pnl: f64,
    pub position_after: f64,
}

/// Equity curve sample (downsampled for bounded memory when bar count is large).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EquityPoint {
    pub time: i64,
    pub equity: f64,
    pub cash: f64,
    pub position_qty: f64,
    pub drawdown_pct: f64,
}

/// Summary performance metrics with explicit Sharpe documentation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BacktestMetrics {
    pub initial_cash: f64,
    pub final_equity: f64,
    pub net_profit: f64,
    pub total_return_pct: f64,
    pub max_drawdown_pct: f64,
    pub trades_count: u64,
    pub closed_trades_count: u64,
    pub winning_trades: u64,
    pub losing_trades: u64,
    pub win_rate_pct: Option<f64>,
    pub profit_factor: Option<f64>,
    pub sharpe_ratio: Option<f64>,
    pub sharpe_periods_per_year: f64,
    pub sharpe_formula: String,
    pub exposure_pct: f64,
    pub total_commission: f64,
    pub bars_processed: usize,
}

/// Full configuration for one backtest run.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BacktestConfig {
    #[serde(default = "default_ticker")]
    pub ticker: String,
    #[serde(default = "default_venue")]
    pub venue: String,
    #[serde(default = "default_interval")]
    pub interval: String,
    #[serde(default = "default_strategy")]
    pub strategy: String,
    #[serde(default = "default_params")]
    pub params: Value,
    #[serde(default = "default_initial_cash")]
    pub initial_cash: f64,
    #[serde(default = "default_commission_bps")]
    pub commission_bps: f64,
    #[serde(default = "default_slippage_bps")]
    pub slippage_bps: f64,
    #[serde(default = "default_lot_size")]
    pub lot_size: f64,
    #[serde(default = "default_price_step")]
    pub price_step: f64,
    #[serde(default)]
    pub fractional: bool,
    #[serde(default)]
    pub from: Option<i64>,
    #[serde(default)]
    pub to: Option<i64>,
    #[serde(default = "default_max_equity_points")]
    pub max_equity_points: usize,
    #[serde(default = "default_max_trades")]
    pub max_trades: usize,
}

fn default_ticker() -> String {
    "DEMO".into()
}
fn default_venue() -> String {
    "MOEX".into()
}
fn default_interval() -> String {
    "D".into()
}
fn default_strategy() -> String {
    "sma_cross".into()
}
fn default_params() -> Value {
    json!({})
}
fn default_initial_cash() -> f64 {
    100_000.0
}
fn default_commission_bps() -> f64 {
    5.0
}
fn default_slippage_bps() -> f64 {
    2.0
}
fn default_lot_size() -> f64 {
    1.0
}
fn default_price_step() -> f64 {
    0.01
}
fn default_max_equity_points() -> usize {
    2000
}
fn default_max_trades() -> usize {
    5000
}

impl Default for BacktestConfig {
    fn default() -> Self {
        Self {
            ticker: default_ticker(),
            venue: default_venue(),
            interval: default_interval(),
            strategy: default_strategy(),
            params: default_params(),
            initial_cash: default_initial_cash(),
            commission_bps: default_commission_bps(),
            slippage_bps: default_slippage_bps(),
            lot_size: default_lot_size(),
            price_step: default_price_step(),
            fractional: false,
            from: None,
            to: None,
            max_equity_points: default_max_equity_points(),
            max_trades: default_max_trades(),
        }
    }
}

/// Complete backtest output returned by engine, HTTP API, and MCP tool.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BacktestResult {
    pub ticker: String,
    pub venue: String,
    pub interval: String,
    pub strategy: String,
    pub params: Value,
    pub fill_model: String,
    pub cancelled: bool,
    pub elapsed_ms: u64,
    pub metrics: BacktestMetrics,
    pub equity_curve: Vec<EquityPoint>,
    pub trades: Vec<BacktestTrade>,
    pub trades_truncated: bool,
    pub disclaimer: String,
}

/// Standard Russian disclaimer required on all backtest outputs.
pub const BACKTEST_DISCLAIMER_RU: &str = "Результаты тестирования на исторических данных не гарантируют будущей доходности. Бэктест не выставляет реальных заявок. Использование рыночных данных должно соответствовать условиям провайдера данных и биржи.";

/// Documented fill model description.
pub const FILL_MODEL_RU: &str = "Заявка, поданная на закрытии свечи i, активируется со свечи i+1 (без заглядывания в будущее). Рыночная заявка исполняется по open[i+1] с проскальзыванием slippageBps; лимитная покупка по цене L исполняется при low[j] <= L по min(open[j], L), лимитная продажа — при high[j] >= L по max(open[j], L). Комиссия commissionBps удерживается с оборота каждой сделки.";
