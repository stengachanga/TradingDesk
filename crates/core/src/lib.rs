//! Domain types for Desk Terminal.
//!
//! Instrument identity is `ticker` + `venue` (ISIN/FIGI are attributes).
//! Broker numeric ids stay inside adapters and never leak to UI or MCP.
//!
//! This crate is a compile stub in bootstrap. Full types land in domain-core.

use serde::{Deserialize, Serialize};

/// Live routing stays off until a later, explicit opt-in.
pub const LIVE_TRADING_DEFAULT: bool = false;

/// Public identity of an instrument. Not a broker-assigned numeric id.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct InstrumentId {
    pub ticker: String,
    pub venue: String,
}

impl InstrumentId {
    pub fn new(ticker: impl Into<String>, venue: impl Into<String>) -> Self {
        Self {
            ticker: ticker.into(),
            venue: venue.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_trading_is_off_by_default() {
        assert!(
            !LIVE_TRADING_DEFAULT,
            "live trading must stay off until an explicit opt-in"
        );
    }

    #[test]
    fn instrument_id_is_ticker_plus_venue() {
        let sber = InstrumentId::new("SBER", "MOEX");
        assert_eq!(sber.ticker, "SBER");
        assert_eq!(sber.venue, "MOEX");
    }
}
