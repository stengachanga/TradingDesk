//! Local limit-order check. This module cannot submit an order.

use serde::{Deserialize, Serialize};

use crate::{price_matches_step, DecimalString, Side};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewIssue {
    pub code: String,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewOutcome {
    pub ok: bool,
    /// True for a check. A sandbox place sets this to false only after the live gate allows it.
    pub dry_run: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side: Option<Side>,
    pub notional: Option<DecimalString>,
    pub issues: Vec<PreviewIssue>,
}

/// Check a limit order against lot size and price step.
///
/// `qty_lots` is the number of lots. `lot` is the share count of one lot.
/// Notional is price × lot × qty_lots. Nothing is sent to a broker.
pub fn preview_limit_order(
    qty_lots: u32,
    price: &str,
    price_step: &str,
    lot: u32,
) -> PreviewOutcome {
    let mut issues = Vec::new();
    if qty_lots == 0 || lot == 0 {
        issues.push(PreviewIssue {
            code: "LotSize".into(),
            message: "Количество лотов должно быть не меньше 1, а лот инструмента больше нуля."
                .into(),
        });
    }
    let parsed_price = DecimalString::parse(price);
    let parsed_step = DecimalString::parse(price_step);
    match (&parsed_price, &parsed_step) {
        (Ok(price), Ok(step)) => match price_matches_step(price, step) {
            Ok(true) => {}
            Ok(false) => issues.push(PreviewIssue {
                code: "PriceStep".into(),
                message: format!(
                    "Цена {price_text} не кратна шагу {step_text}.",
                    price_text = price.as_str(),
                    step_text = step.as_str()
                ),
            }),
            Err(_) => issues.push(invalid_price()),
        },
        _ => issues.push(invalid_price()),
    }

    let notional = if issues.is_empty() {
        parsed_price
            .ok()
            .and_then(|price| multiply_lots(&price, lot.saturating_mul(qty_lots)))
    } else {
        None
    };

    PreviewOutcome {
        ok: issues.is_empty(),
        dry_run: true,
        side: None,
        notional,
        issues,
    }
}

/// Same local limit-order check as [`preview_limit_order`], recording the order direction.
pub fn preview_limit_order_with_side(
    side: Side,
    qty_lots: u32,
    price: &str,
    price_step: &str,
    lot: u32,
) -> PreviewOutcome {
    let mut outcome = preview_limit_order(qty_lots, price, price_step, lot);
    outcome.side = Some(side);
    outcome
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaceBlock {
    LiveDisabled,
    ProductionDisabled,
}

/// Sandbox placement needs an explicit live opt-in. Production is refused.
pub fn allow_sandbox_place(live_opt_in: bool, production: bool) -> Result<(), PlaceBlock> {
    if production {
        return Err(PlaceBlock::ProductionDisabled);
    }
    if !live_opt_in {
        return Err(PlaceBlock::LiveDisabled);
    }
    Ok(())
}

fn invalid_price() -> PreviewIssue {
    PreviewIssue {
        code: "InvalidArgument".into(),
        message: "Цена и шаг цены должны быть десятичными строками.".into(),
    }
}

fn multiply_lots(price: &DecimalString, factor: u32) -> Option<DecimalString> {
    let scaled = parse_for_mul(price.as_str())?;
    let value = scaled.value.checked_mul(i128::from(factor))?;
    format_scaled(value, scaled.scale).map(|text| format_money_min_2(&text))
}

struct ScaledMul {
    value: i128,
    scale: u32,
}

fn parse_for_mul(text: &str) -> Option<ScaledMul> {
    let negative = text.starts_with('-');
    let body = text.strip_prefix('-').unwrap_or(text);
    let (whole, frac) = body.split_once('.').unwrap_or((body, ""));
    if whole.is_empty() || !whole.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    if !frac.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let digits = format!("{whole}{frac}");
    let mut value: i128 = digits.parse().ok()?;
    if negative {
        value = -value;
    }
    Some(ScaledMul {
        value,
        scale: u32::try_from(frac.len()).ok()?,
    })
}

/// Format a decimal money string with at least two fractional digits (kopecks),
/// preserving any finer precision: `255` -> `255.00`, `10.5` -> `10.50`,
/// `1.2345` stays `1.2345`.
pub fn format_money_min_2(text: &str) -> DecimalString {
    let trimmed = text.trim();
    let formatted = match trimmed.split_once('.') {
        None => format!("{trimmed}.00"),
        Some((_, frac)) if frac.is_empty() => format!("{trimmed}00"),
        Some((_, frac)) if frac.len() == 1 => format!("{trimmed}0"),
        Some(_) => trimmed.to_string(),
    };
    DecimalString::parse(&formatted)
        .or_else(|_| DecimalString::parse(trimmed))
        .unwrap_or_else(|_| DecimalString::parse("0.00").expect("zero"))
}

/// Russian note shown when the broker pre-check does not return a commission.
pub const COMMISSION_UNAVAILABLE_NOTE: &str = "Комиссия песочницы: не возвращается pre-check API";

fn format_scaled(value: i128, scale: u32) -> Option<String> {
    let negative = value < 0;
    let digits = value.unsigned_abs().to_string();
    let scale = scale as usize;
    let mut owned = if scale == 0 || digits.len() > scale {
        digits
    } else {
        format!("{:0>width$}", digits, width = scale + 1)
    };
    if scale > 0 {
        owned.insert(owned.len() - scale, '.');
        while owned.ends_with('0') {
            owned.pop();
        }
        if owned.ends_with('.') {
            owned.pop();
        }
    }
    if negative && owned != "0" {
        owned.insert(0, '-');
    }
    Some(owned)
}

/// Validate a proposed modification (new total qty in lots and new limit price)
/// of a working limit order. Enforces `qty_lots >= filled_qty_lots` in addition
/// to the standard lot, positive price, and price-step checks.
pub fn preview_modify_limit_order(
    side: Side,
    qty_lots: u32,
    filled_qty_lots: u32,
    price: &str,
    price_step: &str,
    lot: u32,
) -> PreviewOutcome {
    let mut outcome = preview_limit_order_with_side(side, qty_lots, price, price_step, lot);
    if qty_lots > 0 && qty_lots < filled_qty_lots {
        outcome.ok = false;
        outcome.notional = None;
        outcome.issues.push(PreviewIssue {
            code: "InvalidArgument".into(),
            message: format!(
                "Новое количество лотов ({qty_lots}) меньше уже исполненного объёма ({filled_qty_lots})."
            ),
        });
    }
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preview_submits_order;

    #[test]
    fn off_step_price_is_rejected_and_stays_dry_run() {
        let outcome = preview_limit_order(1, "273.971", "0.01", 1);
        assert!(!outcome.ok);
        assert!(outcome.dry_run);
        assert!(outcome.issues.iter().any(|issue| issue.code == "PriceStep"));
        assert!(!preview_submits_order());
    }

    #[test]
    fn money_formatting_keeps_at_least_two_decimals() {
        assert_eq!(format_money_min_2("255").as_str(), "255.00");
        assert_eq!(format_money_min_2("240").as_str(), "240.00");
        assert_eq!(format_money_min_2("278.05").as_str(), "278.05");
        assert_eq!(format_money_min_2("10.5").as_str(), "10.50");
        assert_eq!(format_money_min_2("0").as_str(), "0.00");
        assert_eq!(format_money_min_2("1.2345").as_str(), "1.2345");
    }

    #[test]
    fn preview_notional_is_formatted_with_kopecks() {
        // 1 lot x 10 shares x 25.50 = 255
        let whole = preview_limit_order(1, "25.50", "0.01", 10);
        assert_eq!(whole.notional.unwrap().as_str(), "255.00");
        // 1 lot x 1 x 10.5 = 10.50
        let half = preview_limit_order(1, "10.5", "0.1", 1);
        assert_eq!(half.notional.unwrap().as_str(), "10.50");
        // 1 lot x 1 x 278.05 = 278.05
        let kopecks = preview_limit_order(1, "278.05", "0.01", 1);
        assert_eq!(kopecks.notional.unwrap().as_str(), "278.05");
        // finer precision is preserved: 3 x 0.12345 = 0.37035
        let fine = preview_limit_order(3, "0.12345", "0.00001", 1);
        assert_eq!(fine.notional.unwrap().as_str(), "0.37035");
    }

    #[test]
    fn zero_lots_are_rejected() {
        let outcome = preview_limit_order(0, "273.97", "0.01", 10);
        assert!(outcome.issues.iter().any(|issue| issue.code == "LotSize"));
    }

    #[test]
    fn aligned_price_reports_notional() {
        let outcome = preview_limit_order(2, "10.50", "0.01", 10);
        assert!(outcome.ok, "{outcome:?}");
        assert_eq!(outcome.notional.unwrap().as_str(), "210.00");
    }

    #[test]
    fn buy_and_sell_preview_preserve_side_and_stay_dry_run() {
        let buy = preview_limit_order_with_side(Side::Buy, 1, "270.50", "0.01", 10);
        assert!(buy.ok);
        assert!(buy.dry_run);
        assert_eq!(buy.side, Some(Side::Buy));
        assert_eq!(buy.notional.as_ref().unwrap().as_str(), "2705.00");

        let sell = preview_limit_order_with_side(Side::Sell, 3, "270.50", "0.01", 10);
        assert!(sell.ok);
        assert!(sell.dry_run);
        assert_eq!(sell.side, Some(Side::Sell));
        assert_eq!(sell.notional.as_ref().unwrap().as_str(), "8115.00");

        let json = serde_json::to_string(&sell).unwrap();
        assert!(json.contains(r#""side":"sell""#), "{json}");
    }

    #[test]
    fn live_gate_blocks_production_and_default_off() {
        assert_eq!(
            allow_sandbox_place(false, false),
            Err(PlaceBlock::LiveDisabled)
        );
        assert_eq!(
            allow_sandbox_place(true, true),
            Err(PlaceBlock::ProductionDisabled)
        );
        assert_eq!(allow_sandbox_place(true, false), Ok(()));
    }

    #[test]
    fn bad_price_text_is_invalid() {
        let outcome = preview_limit_order(1, "10,5", "0.01", 1);
        assert!(outcome
            .issues
            .iter()
            .any(|issue| issue.code == "InvalidArgument"));
    }
}
