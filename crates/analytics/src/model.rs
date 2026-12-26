//! Stored records and normalized operation kinds.

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

/// Parse a decimal string; empty or invalid → None.
pub fn parse_decimal(value: &str) -> Option<Decimal> {
    let v = value.trim().replace(',', ".");
    if v.is_empty() {
        return None;
    }
    Decimal::from_str_exact(&v)
        .or_else(|_| v.parse::<Decimal>())
        .ok()
}

/// Canonical decimal text without exponent and without trailing zeros.
pub fn dec_str(value: Decimal) -> String {
    let n = value.normalize();
    if n.is_zero() {
        "0".to_string()
    } else {
        n.to_string()
    }
}

/// Money rounded to 2 decimals (half away from zero), always with 2 decimals.
pub fn money_str(value: Decimal) -> String {
    format!("{:.2}", value.round_dp(2))
}

/// Ratio rounded to 6 decimals.
pub fn ratio_str(value: Decimal) -> String {
    dec_str(value.round_dp(6))
}

/// Percent rounded to 4 decimals.
pub fn pct_str(value: Decimal) -> String {
    dec_str(value.round_dp(4))
}

pub fn round_f64(value: f64, dp: u32) -> Option<Decimal> {
    if !value.is_finite() {
        return None;
    }
    Decimal::from_f64_retain(value).map(|d| d.round_dp(dp))
}

/// Normalized operation kind stored in `operations_ledger.kind`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OpKind {
    Deposit,
    Withdrawal,
    Buy,
    Sell,
    Dividend,
    Coupon,
    /// Bond redemption / amortization (treated as sale proceeds for FIFO).
    Redemption,
    Fee,
    Tax,
    /// Securities transferred in from another depository (external flow, FIFO lot at amount).
    SecuritiesIn,
    /// Securities transferred out (external flow, FIFO lots removed without P&L).
    SecuritiesOut,
    /// Variation margin, overnight income and other cash income/expense inside the portfolio.
    Other,
}

impl OpKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Deposit => "deposit",
            Self::Withdrawal => "withdrawal",
            Self::Buy => "buy",
            Self::Sell => "sell",
            Self::Dividend => "dividend",
            Self::Coupon => "coupon",
            Self::Redemption => "redemption",
            Self::Fee => "fee",
            Self::Tax => "tax",
            Self::SecuritiesIn => "securitiesIn",
            Self::SecuritiesOut => "securitiesOut",
            Self::Other => "other",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "deposit" => Self::Deposit,
            "withdrawal" => Self::Withdrawal,
            "buy" => Self::Buy,
            "sell" => Self::Sell,
            "dividend" => Self::Dividend,
            "coupon" => Self::Coupon,
            "redemption" => Self::Redemption,
            "fee" => Self::Fee,
            "tax" => Self::Tax,
            "securitiesIn" => Self::SecuritiesIn,
            "securitiesOut" => Self::SecuritiesOut,
            "other" => Self::Other,
            _ => return None,
        })
    }

    /// External cash flow for TWR/MWR: money or securities entering or leaving the account.
    pub fn is_external(self) -> bool {
        matches!(
            self,
            Self::Deposit | Self::Withdrawal | Self::SecuritiesIn | Self::SecuritiesOut
        )
    }
}

/// One normalized broker operation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OperationRecord {
    pub account_key: String,
    pub operation_id: String,
    pub kind: OpKind,
    /// ISO-8601 UTC timestamp.
    pub time: String,
    /// Broker operation type as received (for audit), optional.
    #[serde(default)]
    pub broker_type: String,
    pub currency: String,
    /// Signed cash effect in `currency` as reported by the broker
    /// (negative = money leaves the account). For securities transfers the
    /// market value of the transferred securities (positive).
    pub amount: Decimal,
    #[serde(default)]
    pub quantity: Decimal,
    #[serde(default)]
    pub price: Option<Decimal>,
    /// Commission reported inside the operation (positive cost), if the broker embeds it.
    #[serde(default)]
    pub fee: Decimal,
    #[serde(default)]
    pub ticker: String,
    #[serde(default)]
    pub venue: String,
    #[serde(default)]
    pub instrument_type: String,
    #[serde(default)]
    pub figi: String,
}

impl OperationRecord {
    pub fn date(&self) -> &str {
        if self.time.len() >= 10 {
            &self.time[..10]
        } else {
            &self.time
        }
    }

    pub fn instrument_key(&self) -> String {
        let id = if !self.ticker.is_empty() {
            self.ticker.clone()
        } else {
            self.figi.clone()
        };
        format!("{}@{}", id, self.venue)
    }
}

/// Daily portfolio NAV snapshot of one account.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NavSnapshot {
    pub account_key: String,
    /// `YYYY-MM-DD` (UTC).
    pub date: String,
    pub captured_at: String,
    pub nav: Decimal,
    pub currency: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PositionSnapshot {
    pub account_key: String,
    pub date: String,
    pub ticker: String,
    pub venue: String,
    pub instrument_type: String,
    #[serde(default)]
    pub sector: String,
    pub quantity: Decimal,
    pub price: Option<Decimal>,
    pub avg_price: Option<Decimal>,
    pub currency: String,
    /// Market value in `currency`; if absent, quantity × price.
    pub market_value: Option<Decimal>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CashSnapshot {
    pub account_key: String,
    pub date: String,
    pub currency: String,
    pub amount: Decimal,
}

/// `rate` units of `quote` per one unit of `base`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FxRate {
    pub date: String,
    pub base: String,
    pub quote: String,
    pub rate: Decimal,
    #[serde(default)]
    pub source: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BenchmarkPoint {
    pub series_id: String,
    pub date: String,
    pub value: Decimal,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncState {
    pub account_key: String,
    pub cursor: Option<String>,
    pub last_operation_time: Option<String>,
    pub last_sync_at: Option<String>,
    pub operations_status: Option<String>,
}
