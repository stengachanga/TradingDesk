//! Best bid and ask from a depth-1 book. The ladder itself is not shown.

use desk_core::{decimal_from_units_nano, DecimalString};

/// Pick the highest bid and the lowest ask. Empty sides stay empty.
pub fn best_bbo(
    bids: &[(i64, i32)],
    asks: &[(i64, i32)],
) -> (Option<DecimalString>, Option<DecimalString>) {
    let bid = extreme(bids, true);
    let ask = extreme(asks, false);
    (bid, ask)
}

fn extreme(levels: &[(i64, i32)], highest: bool) -> Option<DecimalString> {
    let mut winner: Option<(i128, DecimalString)> = None;
    for (units, nano) in levels {
        let Ok(text) = decimal_from_units_nano(*units, *nano) else {
            continue;
        };
        let scaled = scale_key(text.as_str());
        let replace = match winner {
            None => true,
            Some((prev, _)) if highest => scaled > prev,
            Some((prev, _)) => scaled < prev,
        };
        if replace {
            winner = Some((scaled, text));
        }
    }
    winner.map(|(_, text)| text)
}

fn scale_key(text: &str) -> i128 {
    let negative = text.starts_with('-');
    let body = text.strip_prefix('-').unwrap_or(text);
    let (whole, frac) = body.split_once('.').unwrap_or((body, ""));
    let digits = format!("{whole}{frac:0<9}");
    let mut value: i128 = digits.parse().unwrap_or(0);
    if negative {
        value = -value;
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highest_bid_and_lowest_ask() {
        let (bid, ask) = best_bbo(
            &[(279, 800_000_000), (279, 900_000_000)],
            &[(280, 100_000_000), (280, 0)],
        );
        assert_eq!(bid.unwrap().as_str(), "279.9");
        assert_eq!(ask.unwrap().as_str(), "280");
    }

    #[test]
    fn empty_side_stays_empty() {
        let (bid, ask) = best_bbo(&[], &[(10, 0)]);
        assert!(bid.is_none());
        assert_eq!(ask.unwrap().as_str(), "10");
    }
}
