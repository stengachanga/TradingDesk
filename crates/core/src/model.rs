//! Domain values the sandbox adapter and the UI share.
//!
//! Prices are decimal strings. A broker quotation (`units` + `nano`) is
//! converted here so IEEE-754 never becomes the wire format.

use serde::{Deserialize, Serialize};

/// Decimal money or price. The string is the canonical form.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct DecimalString(String);

impl DecimalString {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn parse(text: &str) -> Result<Self, DecimalError> {
        let scaled = parse_scaled(text)?;
        if scaled.scale > 18 {
            return Err(DecimalError::NotADecimal);
        }
        Ok(DecimalString(text.to_string()))
    }
}

/// Basic ISO 6166 ISIN validation shared by the HTTP feed and MCP:
/// 12 ASCII characters — 2 letters, 9 alphanumeric, 1 check digit.
pub fn is_valid_isin(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 12 {
        return false;
    }
    bytes[0].is_ascii_alphabetic()
        && bytes[1].is_ascii_alphabetic()
        && bytes[2..11].iter().all(|b| b.is_ascii_alphanumeric())
        && bytes[11].is_ascii_digit()
}

/// Split a decimal string into a T-Invest quotation (`units` + `nano`).
pub fn decimal_to_units_nano(text: &str) -> Result<(i64, i32), DecimalError> {
    let parsed = DecimalString::parse(text)?;
    let negative = parsed.as_str().starts_with('-');
    let body = parsed.as_str().strip_prefix('-').unwrap_or(parsed.as_str());
    let (whole, frac) = body.split_once('.').unwrap_or((body, ""));
    if frac.len() > 9 {
        return Err(DecimalError::NotADecimal);
    }
    let units: i64 = whole.parse().map_err(|_| DecimalError::NotADecimal)?;
    let nano_abs: i32 = if frac.is_empty() {
        0
    } else {
        format!("{frac:0<9}")
            .parse()
            .map_err(|_| DecimalError::NotADecimal)?
    };
    if negative {
        Ok((-units, -nano_abs))
    } else {
        Ok((units, nano_abs))
    }
}

/// Build a decimal from a T-Invest quotation.
///
/// `nano` is the fractional part times 1e9 and must share the sign of `units`
/// when both are non-zero. The absolute value of `nano` is below 1e9.
pub fn decimal_from_units_nano(units: i64, nano: i32) -> Result<DecimalString, DecimalError> {
    if nano.unsigned_abs() >= 1_000_000_000 {
        return Err(DecimalError::NanoOutOfRange);
    }
    if units != 0 && nano != 0 && ((units < 0) != (nano < 0)) {
        return Err(DecimalError::SignMismatch);
    }
    let negative = units < 0 || nano < 0;
    let whole = units.unsigned_abs();
    let frac_raw = format!("{:09}", nano.unsigned_abs());
    let frac = frac_raw.trim_end_matches('0');
    let body = if frac.is_empty() {
        whole.to_string()
    } else {
        format!("{whole}.{frac}")
    };
    let text = if negative && body != "0" {
        format!("-{body}")
    } else {
        body
    };
    Ok(DecimalString(text))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DecimalError {
    NanoOutOfRange,
    SignMismatch,
    NotADecimal,
}

/// `TQBR` is the MOEX main share board. Any other class code stays its own venue.
pub fn venue_from_class_code(class_code: &str) -> String {
    if class_code == "TQBR" {
        "MOEX".to_string()
    } else {
        class_code.to_string()
    }
}

/// Preview never creates a broker order. Placement is a separate call.
pub fn preview_submits_order() -> bool {
    false
}

/// True when `price` is an integer multiple of `step`.
pub fn price_matches_step(
    price: &DecimalString,
    step: &DecimalString,
) -> Result<bool, DecimalError> {
    let price = parse_scaled(price.as_str())?;
    let step = parse_scaled(step.as_str())?;
    if step.value == 0 {
        return Ok(false);
    }
    let scale = price.scale.max(step.scale);
    let price_u = rescale(price.value, price.scale, scale);
    let step_u = rescale(step.value, step.scale, scale);
    Ok(step_u != 0 && price_u % step_u == 0)
}

struct Scaled {
    value: i128,
    scale: u32,
}

fn parse_scaled(text: &str) -> Result<Scaled, DecimalError> {
    let negative = text.starts_with('-');
    let body = text.strip_prefix('-').unwrap_or(text);
    if body.is_empty() || body.starts_with('+') || body.contains(['e', 'E', ',']) {
        return Err(DecimalError::NotADecimal);
    }
    let (whole, frac) = match body.split_once('.') {
        Some((whole, frac)) => {
            if frac.is_empty() || !frac.chars().all(|c| c.is_ascii_digit()) {
                return Err(DecimalError::NotADecimal);
            }
            (whole, frac)
        }
        None => (body, ""),
    };
    if whole.is_empty() || !whole.chars().all(|c| c.is_ascii_digit()) {
        return Err(DecimalError::NotADecimal);
    }
    let digits = format!("{whole}{frac}");
    let mut value: i128 = digits.parse().map_err(|_| DecimalError::NotADecimal)?;
    if negative {
        value = -value;
    }
    Ok(Scaled {
        value,
        scale: u32::try_from(frac.len()).map_err(|_| DecimalError::NotADecimal)?,
    })
}

fn rescale(value: i128, from: u32, to: u32) -> i128 {
    let mut value = value;
    for _ in from..to {
        value *= 10;
    }
    value
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BrokerEnv {
    Sandbox,
    Prod,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum InstrumentKind {
    Share,
    Bond,
    Etf,
    Future,
    Option,
    Currency,
    Crypto,
    Metal,
    Index,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Instrument {
    pub ticker: String,
    pub venue: String,
    pub name: String,
    pub isin: Option<String>,
    pub figi: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub broker_instrument_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub class_code: Option<String>,
    pub kind: InstrumentKind,
    pub currency: String,
    pub lot: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub price_step: Option<DecimalString>,
    pub trading_status: TradingStatus,
    pub api_trade_available: bool,
    pub for_qual_investor: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exchange: Option<String>,
    /// First available daily candle (RFC3339). Limits chart scroll «to the start».
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_candle_at: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TradingStatus {
    Trading,
    OpeningAuction,
    ClosingAuction,
    Break,
    Halted,
    Closed,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Quote {
    pub ticker: String,
    pub venue: String,
    pub last: Option<DecimalString>,
    pub bid: Option<DecimalString>,
    pub ask: Option<DecimalString>,
    pub trading_status: TradingStatus,
    pub qty_unit: QtyUnit,
    pub as_of: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum QtyUnit {
    Lot,
    Unit,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Candle {
    pub ticker: String,
    pub venue: String,
    pub interval: CandleInterval,
    pub open: DecimalString,
    pub high: DecimalString,
    pub low: DecimalString,
    pub close: DecimalString,
    pub volume: DecimalString,
    pub time: String,
    pub is_complete: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CandleInterval {
    #[serde(rename = "1m")]
    M1,
    #[serde(rename = "5m")]
    M5,
    #[serde(rename = "15m")]
    M15,
    #[serde(rename = "1h")]
    H1,
    #[serde(rename = "1d")]
    D1,
    #[serde(rename = "1w")]
    W1,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AccountKind {
    Brokerage,
    Iia,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AccountStatus {
    Active,
    Closed,
    Blocked,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AccountAccess {
    Full,
    ReadOnly,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub account_id: String,
    pub name: String,
    pub kind: AccountKind,
    pub broker_env: BrokerEnv,
    pub status: AccountStatus,
    pub access: AccountAccess,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Side {
    Buy,
    Sell,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OrderType {
    Limit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OrderStatus {
    PendingNew,
    New,
    PartiallyFilled,
    Filled,
    PendingCancel,
    Cancelled,
    Rejected,
    Expired,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Order {
    pub client_order_id: String,
    pub account_id: String,
    pub ticker: String,
    pub venue: String,
    pub side: Side,
    pub order_type: OrderType,
    pub qty_lots: u32,
    pub price: Option<DecimalString>,
    pub status: OrderStatus,
    pub filled_qty_lots: u32,
    pub dry_run: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotation_becomes_a_decimal_string() {
        let price = decimal_from_units_nano(273, 970_000_000).unwrap();
        assert_eq!(price.as_str(), "273.97");
    }

    #[test]
    fn negative_nano_only_keeps_the_sign() {
        let price = decimal_from_units_nano(0, -120_000_000).unwrap();
        assert_eq!(price.as_str(), "-0.12");
    }

    #[test]
    fn mismatched_sign_is_rejected() {
        assert_eq!(
            decimal_from_units_nano(1, -1),
            Err(DecimalError::SignMismatch)
        );
    }

    #[test]
    fn tqbr_is_moex_and_other_boards_stay_themselves() {
        assert_eq!(venue_from_class_code("TQBR"), "MOEX");
        assert_eq!(venue_from_class_code("SPBFUT"), "SPBFUT");
    }

    #[test]
    fn preview_does_not_submit() {
        assert!(!preview_submits_order());
    }

    #[test]
    fn decimal_round_trips_through_quotation() {
        let (units, nano) = decimal_to_units_nano("279.90").unwrap();
        assert_eq!((units, nano), (279, 900_000_000));
        assert_eq!(
            decimal_from_units_nano(units, nano).unwrap().as_str(),
            "279.9"
        );
    }

    #[test]
    fn price_step_rejects_a_non_multiple() {
        let price = DecimalString("273.971".into());
        let step = DecimalString("0.01".into());
        assert_eq!(price_matches_step(&price, &step), Ok(false));
        let aligned = DecimalString("273.97".into());
        assert_eq!(price_matches_step(&aligned, &step), Ok(true));
    }

    #[test]
    fn quote_fixture_has_no_order_book() {
        let raw = include_str!("../fixtures/sber-quote.json");
        assert!(!raw.contains("bids"));
        assert!(!raw.contains("asks"));
        let quote: Quote = serde_json::from_str(raw).unwrap();
        assert_eq!(quote.ticker, "SBER");
        assert_eq!(quote.venue, "MOEX");
        assert_eq!(quote.bid.unwrap().as_str(), "273.97");
        assert_eq!(quote.ask.unwrap().as_str(), "273.98");
    }
}
