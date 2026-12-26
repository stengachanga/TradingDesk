//! Local SQLite WAL history and portfolio analytics engine (V2-6, C4, C7).
//!
//! - [`store`]: versioned SQLite schema (`operations_ledger`, `daily_nav_snapshots`,
//!   `position_snapshots`, `fx_rates`, `benchmark_series`, `sync_state`) in WAL mode
//!   with `busy_timeout` ≥ 5 s, idempotent upserts keyed by `(account_key, operation_id)`.
//! - [`engine`]: deterministic analytics over the stored history — TWR, MWR/XIRR,
//!   FIFO realized and unrealized P&L, income breakdown, equity curve and maximum
//!   drawdown, volatility / Sharpe / Sortino, allocation with HHI and top-N weight.
//!
//! Money is exact `rust_decimal::Decimal` everywhere; `f64` is used only inside the
//! XIRR root solver and statistical ratios, and results are rounded back to decimals.

pub mod dates;
pub mod engine;
pub mod model;
pub mod store;

pub use engine::{compute_report, AnalyticsData, AnalyticsQuery, AnalyticsReport};
pub use model::*;
pub use store::{AnalyticsStore, StoreError, UpsertStats, ANALYTICS_SCHEMA_VERSION};
