//! P6-2: dry-run validation of crypto limit orders against ccxt market rules.
//!
//! Pure decimal arithmetic (rust_decimal, already in the workspace lockfile).
//! Prices in tests are fictional.

use desk_core::Side;
use rust_decimal::Decimal;
use serde_json::Value;

/// Trading rules of one spot market, as reported by the local bridge.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CcxtMarketRules {
    pub symbol: String,
    pub base: String,
    pub quote: String,
    pub active: bool,
    pub amount_step: Option<Decimal>,
    pub price_step: Option<Decimal>,
    pub min_amount: Option<Decimal>,
    pub max_amount: Option<Decimal>,
    pub min_price: Option<Decimal>,
    pub max_price: Option<Decimal>,
    pub min_cost: Option<Decimal>,
    pub max_cost: Option<Decimal>,
    pub taker: Option<Decimal>,
    pub maker: Option<Decimal>,
    /// Whether the exchange declares a ccxt sandbox. None for an older bridge.
    pub sandbox_trading: Option<bool>,
}

/// One check of the dry-run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CryptoCheck {
    pub code: &'static str,
    pub ok: bool,
    pub message: String,
}

/// Result of a crypto limit-order dry-run.
#[derive(Clone, Debug)]
pub struct CryptoOrderPreview {
    pub ok: bool,
    pub side: Side,
    /// Quantity as entered.
    pub qty: String,
    /// Quantity rounded down to the amount step.
    pub qty_rounded: String,
    /// Price as entered.
    pub price: String,
    /// Price rounded to the price step (down for buy, up for sell).
    pub price_rounded: String,
    pub rounded: bool,
    pub notional: Option<String>,
    pub fee_rate: Option<String>,
    pub fee_role: &'static str,
    pub estimated_fee: Option<String>,
    pub fee_currency: String,
    pub checks: Vec<CryptoCheck>,
}

fn dec(v: Option<&Value>) -> Option<Decimal> {
    let v = v?;
    let text = match v {
        Value::String(s) => s.trim().to_string(),
        Value::Number(n) => n.to_string(),
        _ => return None,
    };
    if text.is_empty() {
        return None;
    }
    Decimal::from_str_exact(&text)
        .or_else(|_| Decimal::from_scientific(&text))
        .ok()
}

impl CcxtMarketRules {
    /// Reads rules from the bridge market response (fields under market.rules).
    pub fn from_market_json(market: &Value) -> Self {
        let rules = market.get("rules").unwrap_or(market);
        let s = |k: &str| {
            rules
                .get(k)
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_default()
        };
        let symbol = market
            .get("symbol")
            .and_then(Value::as_str)
            .map(|v| v.trim().to_ascii_uppercase())
            .unwrap_or_default();
        let quote_fallback = market
            .get("quote")
            .and_then(Value::as_str)
            .map(|v| v.to_ascii_uppercase())
            .unwrap_or_else(|| symbol.split('/').nth(1).unwrap_or("USDT").to_string());
        let base_fallback = symbol.split('/').next().unwrap_or("").to_string();
        Self {
            base: {
                let b = s("base");
                if b.is_empty() {
                    base_fallback
                } else {
                    b
                }
            },
            quote: {
                let q = s("quote");
                if q.is_empty() {
                    quote_fallback
                } else {
                    q
                }
            },
            symbol,
            active: rules
                .get("active")
                .or_else(|| market.get("active"))
                .and_then(Value::as_bool)
                .unwrap_or(true),
            amount_step: dec(rules.get("amountStep")),
            price_step: dec(rules.get("priceStep")).or_else(|| dec(market.get("priceStep"))),
            min_amount: dec(rules.get("minAmount")),
            max_amount: dec(rules.get("maxAmount")),
            min_price: dec(rules.get("minPrice")),
            max_price: dec(rules.get("maxPrice")),
            min_cost: dec(rules.get("minCost")),
            max_cost: dec(rules.get("maxCost")),
            taker: dec(rules.get("taker")),
            maker: dec(rules.get("maker")),
            sandbox_trading: market
                .get("sandboxTrading")
                .or_else(|| rules.get("sandboxTrading"))
                .and_then(Value::as_bool),
        }
    }
}

fn fmt(d: Decimal) -> String {
    d.normalize().to_string()
}

fn floor_to_step(value: Decimal, step: Decimal) -> Decimal {
    if step <= Decimal::ZERO {
        return value;
    }
    (value / step).floor() * step
}

fn ceil_to_step(value: Decimal, step: Decimal) -> Decimal {
    if step <= Decimal::ZERO {
        return value;
    }
    (value / step).ceil() * step
}

fn parse_positive(raw: &str) -> Option<Decimal> {
    let t = raw.trim().replace(',', ".");
    if t.is_empty() {
        return None;
    }
    let d = Decimal::from_str_exact(&t).ok()?;
    Some(d)
}

fn check(code: &'static str, ok: bool, message: impl Into<String>) -> CryptoCheck {
    CryptoCheck {
        code,
        ok,
        message: message.into(),
    }
}

/// Validates and rounds a crypto limit order. Never sends anything to an exchange.
pub fn preview_crypto_limit(
    rules: &CcxtMarketRules,
    side: Side,
    qty_raw: &str,
    price_raw: &str,
) -> CryptoOrderPreview {
    let mut checks = Vec::new();
    let qty = parse_positive(qty_raw);
    let price = parse_positive(price_raw);

    checks.push(check(
        "QtyFormat",
        qty.is_some_and(|q| q > Decimal::ZERO),
        if qty.is_some_and(|q| q > Decimal::ZERO) {
            format!(
                "Количество {} — корректное положительное число.",
                qty_raw.trim()
            )
        } else {
            format!(
                "Количество «{}» должно быть положительным десятичным числом (например 0.0015).",
                qty_raw.trim()
            )
        },
    ));
    checks.push(check(
        "PriceFormat",
        price.is_some_and(|p| p > Decimal::ZERO),
        if price.is_some_and(|p| p > Decimal::ZERO) {
            format!(
                "Цена {} — корректное положительное число.",
                price_raw.trim()
            )
        } else {
            format!(
                "Цена «{}» должна быть положительным десятичным числом.",
                price_raw.trim()
            )
        },
    ));
    checks.push(check(
        "MarketActive",
        rules.active,
        if rules.active {
            format!("Пара {} доступна для торгов.", rules.symbol)
        } else {
            format!("Торги парой {} на бирже сейчас остановлены.", rules.symbol)
        },
    ));

    let qty_ok = qty.filter(|q| *q > Decimal::ZERO);
    let price_ok = price.filter(|p| *p > Decimal::ZERO);

    let qty_rounded = match (qty_ok, rules.amount_step) {
        (Some(q), Some(step)) if step > Decimal::ZERO => floor_to_step(q, step),
        (Some(q), _) => q,
        _ => Decimal::ZERO,
    };
    let price_rounded = match (price_ok, rules.price_step) {
        (Some(p), Some(step)) if step > Decimal::ZERO => {
            if side == Side::Buy {
                floor_to_step(p, step)
            } else {
                ceil_to_step(p, step)
            }
        }
        (Some(p), _) => p,
        _ => Decimal::ZERO,
    };

    if let Some(q) = qty_ok {
        match rules.amount_step {
            Some(step) if step > Decimal::ZERO => {
                let exact = qty_rounded == q;
                checks.push(check(
                    "AmountStep",
                    qty_rounded > Decimal::ZERO,
                    if exact {
                        format!("Количество кратно шагу {}.", fmt(step))
                    } else if qty_rounded > Decimal::ZERO {
                        format!(
                            "Количество {} округлено вниз до шага {}: {}.",
                            fmt(q),
                            fmt(step),
                            fmt(qty_rounded)
                        )
                    } else {
                        format!(
                            "Количество {} меньше шага количества {}.",
                            fmt(q),
                            fmt(step)
                        )
                    },
                ));
            }
            _ => checks.push(check(
                "AmountStep",
                true,
                "Биржа не сообщила шаг количества; количество не округляется.",
            )),
        }
    }
    if let Some(p) = price_ok {
        match rules.price_step {
            Some(step) if step > Decimal::ZERO => {
                let exact = price_rounded == p;
                checks.push(check(
                    "PriceStep",
                    price_rounded > Decimal::ZERO,
                    if exact {
                        format!("Цена кратна шагу {}.", fmt(step))
                    } else {
                        format!(
                            "Цена {} округлена {} до шага {}: {}.",
                            fmt(p),
                            if side == Side::Buy {
                                "вниз"
                            } else {
                                "вверх"
                            },
                            fmt(step),
                            fmt(price_rounded)
                        )
                    },
                ));
            }
            _ => checks.push(check(
                "PriceStep",
                true,
                "Биржа не сообщила шаг цены; цена не округляется.",
            )),
        }
    }

    let have_values = qty_ok.is_some() && price_ok.is_some() && qty_rounded > Decimal::ZERO;
    if have_values {
        if let Some(min) = rules.min_amount {
            checks.push(check(
                "MinAmount",
                qty_rounded >= min,
                if qty_rounded >= min {
                    format!(
                        "Количество не меньше минимального {} {}.",
                        fmt(min),
                        rules.base
                    )
                } else {
                    format!(
                        "Количество {} меньше минимального {} {} для {}.",
                        fmt(qty_rounded),
                        fmt(min),
                        rules.base,
                        rules.symbol
                    )
                },
            ));
        }
        if let Some(max) = rules.max_amount {
            checks.push(check(
                "MaxAmount",
                qty_rounded <= max,
                if qty_rounded <= max {
                    format!(
                        "Количество не больше максимального {} {}.",
                        fmt(max),
                        rules.base
                    )
                } else {
                    format!(
                        "Количество {} больше максимального {} {}.",
                        fmt(qty_rounded),
                        fmt(max),
                        rules.base
                    )
                },
            ));
        }
        if let Some(min) = rules.min_price {
            checks.push(check(
                "MinPrice",
                price_rounded >= min,
                if price_rounded >= min {
                    format!("Цена не меньше минимальной {}.", fmt(min))
                } else {
                    format!(
                        "Цена {} меньше минимальной {}.",
                        fmt(price_rounded),
                        fmt(min)
                    )
                },
            ));
        }
        if let Some(max) = rules.max_price {
            checks.push(check(
                "MaxPrice",
                price_rounded <= max,
                if price_rounded <= max {
                    format!("Цена не больше максимальной {}.", fmt(max))
                } else {
                    format!(
                        "Цена {} больше максимальной {}.",
                        fmt(price_rounded),
                        fmt(max)
                    )
                },
            ));
        }
    }

    let notional = if have_values && price_rounded > Decimal::ZERO {
        Some(qty_rounded * price_rounded)
    } else {
        None
    };
    if let Some(cost) = notional {
        if let Some(min) = rules.min_cost {
            checks.push(check(
                "MinCost",
                cost >= min,
                if cost >= min {
                    format!("Сумма не меньше минимальной {} {}.", fmt(min), rules.quote)
                } else {
                    format!(
                        "Сумма {} {} меньше минимальной {} {} для {}.",
                        fmt(cost),
                        rules.quote,
                        fmt(min),
                        rules.quote,
                        rules.symbol
                    )
                },
            ));
        }
        if let Some(max) = rules.max_cost {
            checks.push(check(
                "MaxCost",
                cost <= max,
                if cost <= max {
                    format!("Сумма не больше максимальной {} {}.", fmt(max), rules.quote)
                } else {
                    format!(
                        "Сумма {} {} больше максимальной {} {}.",
                        fmt(cost),
                        rules.quote,
                        fmt(max),
                        rules.quote
                    )
                },
            ));
        }
    }

    // Limit orders rest on the book, so the maker rate is the estimate; fall back to taker.
    let (fee_rate, fee_role) = match (rules.maker, rules.taker) {
        (Some(m), _) => (Some(m), "maker"),
        (None, Some(t)) => (Some(t), "taker"),
        _ => (None, "unknown"),
    };
    let estimated_fee = match (notional, fee_rate) {
        (Some(n), Some(r)) => Some(n * r),
        _ => None,
    };

    let rounded =
        qty_ok.is_some_and(|q| q != qty_rounded) || price_ok.is_some_and(|p| p != price_rounded);
    let ok = checks.iter().all(|c| c.ok);
    CryptoOrderPreview {
        ok,
        side,
        qty: qty_raw.trim().to_string(),
        qty_rounded: if qty_ok.is_some() {
            fmt(qty_rounded)
        } else {
            String::new()
        },
        price: price_raw.trim().to_string(),
        price_rounded: if price_ok.is_some() {
            fmt(price_rounded)
        } else {
            String::new()
        },
        rounded,
        notional: notional.map(fmt),
        fee_rate: fee_rate.map(fmt),
        fee_role,
        estimated_fee: estimated_fee.map(fmt),
        fee_currency: rules.quote.clone(),
        checks,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> Option<Decimal> {
        Some(Decimal::from_str_exact(s).unwrap())
    }

    // Fictional market rules.
    fn rules() -> CcxtMarketRules {
        CcxtMarketRules {
            symbol: "BTC/USDT".into(),
            base: "BTC".into(),
            quote: "USDT".into(),
            active: true,
            amount_step: d("0.0001"),
            price_step: d("0.01"),
            min_amount: d("0.0001"),
            max_amount: d("100"),
            min_price: None,
            max_price: None,
            min_cost: d("5"),
            max_cost: None,
            taker: d("0.001"),
            maker: d("0.0008"),
            sandbox_trading: None,
        }
    }

    #[test]
    fn valid_fractional_limit_order_passes_with_maker_fee() {
        let p = preview_crypto_limit(&rules(), Side::Buy, "0.0015", "10000.00");
        assert!(p.ok, "{:?}", p.checks);
        assert_eq!(p.qty_rounded, "0.0015");
        assert_eq!(p.notional.as_deref(), Some("15"));
        assert_eq!(p.fee_role, "maker");
        assert_eq!(p.estimated_fee.as_deref(), Some("0.012"));
        assert!(!p.rounded);
    }

    #[test]
    fn rounds_qty_down_and_price_by_side() {
        let buy = preview_crypto_limit(&rules(), Side::Buy, "0.00159", "10000.005");
        assert!(buy.ok);
        assert_eq!(buy.qty_rounded, "0.0015");
        assert_eq!(buy.price_rounded, "10000");
        assert!(buy.rounded);
        let sell = preview_crypto_limit(&rules(), Side::Sell, "0.00159", "10000.005");
        assert_eq!(sell.price_rounded, "10000.01");
    }

    #[test]
    fn rejects_below_min_cost_and_bad_numbers() {
        let p = preview_crypto_limit(&rules(), Side::Buy, "0.0001", "10000");
        assert!(!p.ok);
        assert!(p.checks.iter().any(|c| c.code == "MinCost" && !c.ok));
        let bad = preview_crypto_limit(&rules(), Side::Buy, "abc", "-1");
        assert!(!bad.ok);
        assert!(bad.checks.iter().any(|c| c.code == "QtyFormat" && !c.ok));
        assert!(bad.checks.iter().any(|c| c.code == "PriceFormat" && !c.ok));
    }

    #[test]
    fn reads_rules_from_bridge_json() {
        let v: Value = serde_json::json!({
            "symbol": "BTC/USDT",
            "priceStep": "0.01",
            "rules": {"base": "BTC", "quote": "USDT", "amountStep": "0.00001", "priceStep": "0.01", "minCost": "5", "maker": "0.0008"}
        });
        let r = CcxtMarketRules::from_market_json(&v);
        assert_eq!(r.amount_step, d("0.00001"));
        assert_eq!(r.min_cost, d("5"));
        assert_eq!(r.maker, d("0.0008"));
    }
}
