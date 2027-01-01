//! Domain types for Desk Terminal.
//!
//! Instrument identity is `ticker` + `venue` (ISIN/FIGI are attributes).
//! Broker numeric ids stay inside adapters and never leak to UI or MCP.
//!
//! Money, quotes, candles, accounts, instruments, orders, and unified errors live next to that key.

use serde::{Deserialize, Serialize};

mod broker;
pub mod conformance;
mod error;
mod model;
mod preview;

pub use broker::*;

pub use error::{ApiError, ErrorCode};

pub use preview::{
    allow_sandbox_place, format_money_min_2, preview_limit_order, preview_limit_order_with_side,
    preview_modify_limit_order, PlaceBlock, PreviewIssue, PreviewOutcome,
    COMMISSION_UNAVAILABLE_NOTE,
};

pub use model::{
    decimal_from_units_nano, decimal_to_units_nano, is_valid_isin, preview_submits_order,
    price_matches_step, venue_from_class_code, Account, AccountAccess, AccountKind, AccountStatus,
    BrokerEnv, Candle, CandleInterval, DecimalError, DecimalString, Instrument, InstrumentKind,
    Order, OrderStatus, OrderType, QtyUnit, Quote, Side, TradingStatus,
};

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
