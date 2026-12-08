//! Engine: OMS, market-data bus, positions, reconnect reconciliation.
//!
//! Bootstrap stub: compiles, performs no broker I/O, and never enables live
//! routing. Order state and adapters land in later workstreams.

pub use desk_core::{InstrumentId, LIVE_TRADING_DEFAULT};

/// Whether this process will route live orders. Always `false` in bootstrap.
pub fn live_trading_enabled() -> bool {
    LIVE_TRADING_DEFAULT
}

/// Human-readable engine build label for the status bar.
pub fn build_label() -> &'static str {
    "engine stub"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_path_is_hard_off() {
        assert!(!live_trading_enabled());
    }
}
