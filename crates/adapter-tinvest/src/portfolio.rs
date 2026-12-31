//! Sandbox accounts, cash balances, and portfolio positions (M6–M7).
//! Read-only against the T-Invest sandbox host; production stays closed.

use std::collections::BTreeMap;

use desk_core::{
    decimal_from_units_nano, venue_from_class_code, Account, AccountAccess, AccountKind,
    AccountStatus, BrokerEnv,
};
use serde::Serialize;
use tonic::Request;

use crate::api::sandbox_service_client::SandboxServiceClient;
use crate::api::{
    Account as ProtoAccount, GetAccountsRequest, MoneyValue, PortfolioPosition, PortfolioRequest,
    PortfolioResponse, PositionsRequest, PositionsResponse, Quotation,
};
use crate::{sandbox_channel, InvestHeaders};

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CashBalance {
    pub currency: String,
    pub available: String,
    pub blocked: String,
    pub total: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PortfolioPositionView {
    pub account_id: String,
    pub ticker: String,
    pub venue: String,
    pub kind: String,
    pub qty: String,
    pub avg_price: Option<String>,
    pub avg_price_fifo: Option<String>,
    pub current_price: Option<String>,
    pub currency: String,
    pub expected_yield: Option<String>,
    pub expected_yield_fifo: Option<String>,
    pub daily_yield: Option<String>,
    pub blocked: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PortfolioSnapshot {
    pub account_id: String,
    pub valuation: String,
    pub valuation_currency: String,
    pub total_shares: Option<String>,
    pub total_bonds: Option<String>,
    pub total_etf: Option<String>,
    pub total_currencies: Option<String>,
    pub total_futures: Option<String>,
    pub expected_yield_pct: Option<String>,
    pub daily_yield: Option<String>,
    pub daily_yield_pct: Option<String>,
    pub balances: Vec<CashBalance>,
    pub positions: Vec<PortfolioPositionView>,
}

pub fn map_account(raw: &ProtoAccount) -> Account {
    let kind = match raw.r#type {
        1 => AccountKind::Brokerage,
        2 => AccountKind::Iia,
        _ => AccountKind::Other,
    };
    let status = match raw.status {
        2 => AccountStatus::Active,
        3 => AccountStatus::Closed,
        _ => AccountStatus::Unknown,
    };
    let access = match raw.access_level {
        1 => AccountAccess::Full,
        2 => AccountAccess::ReadOnly,
        _ => AccountAccess::Unknown,
    };
    let name = if raw.name.trim().is_empty() {
        "Песочница".to_string()
    } else {
        raw.name.clone()
    };
    Account {
        account_id: raw.id.clone(),
        name,
        kind,
        broker_env: BrokerEnv::Sandbox,
        status,
        access,
    }
}

pub fn map_balances(positions: &PositionsResponse) -> Vec<CashBalance> {
    let mut by_ccy: BTreeMap<String, (i128, i128)> = BTreeMap::new();
    for m in &positions.money {
        let ccy = normalize_currency(&m.currency);
        let entry = by_ccy.entry(ccy).or_insert((0, 0));
        entry.0 += to_nanos(m.units, m.nano);
    }
    for m in &positions.blocked {
        let ccy = normalize_currency(&m.currency);
        let entry = by_ccy.entry(ccy).or_insert((0, 0));
        entry.1 += to_nanos(m.units, m.nano);
    }
    let mut out: Vec<CashBalance> = by_ccy
        .into_iter()
        .map(|(currency, (avail, blk))| CashBalance {
            currency,
            available: nanos_to_decimal(avail),
            blocked: nanos_to_decimal(blk),
            total: nanos_to_decimal(avail + blk),
        })
        .collect();
    out.sort_by(|a, b| {
        let a_rub = a.currency != "RUB";
        let b_rub = b.currency != "RUB";
        a_rub.cmp(&b_rub).then_with(|| a.currency.cmp(&b.currency))
    });
    out
}

pub fn map_position(raw: &PortfolioPosition, account_id: &str) -> PortfolioPositionView {
    let ticker = if raw.ticker.is_empty() {
        raw.figi.clone()
    } else {
        raw.ticker.clone()
    };
    let venue = if raw.class_code.is_empty() {
        "MOEX".to_string()
    } else {
        venue_from_class_code(&raw.class_code)
    };
    let currency = raw
        .current_price
        .as_ref()
        .or(raw.average_position_price.as_ref())
        .map(|m| normalize_currency(&m.currency))
        .unwrap_or_else(|| "RUB".to_string());
    PortfolioPositionView {
        account_id: account_id.to_string(),
        ticker,
        venue,
        kind: if raw.instrument_type.is_empty() {
            "other".to_string()
        } else {
            raw.instrument_type.clone()
        },
        qty: raw
            .quantity
            .as_ref()
            .and_then(quotation_to_decimal)
            .unwrap_or_else(|| "0".to_string()),
        avg_price: raw
            .average_position_price
            .as_ref()
            .and_then(money_to_decimal),
        avg_price_fifo: raw
            .average_position_price_fifo
            .as_ref()
            .and_then(money_to_decimal),
        current_price: raw.current_price.as_ref().and_then(money_to_decimal),
        currency,
        expected_yield: raw.expected_yield.as_ref().and_then(quotation_to_decimal),
        expected_yield_fifo: raw
            .expected_yield_fifo
            .as_ref()
            .and_then(quotation_to_decimal),
        daily_yield: raw.daily_yield.as_ref().and_then(money_to_decimal),
        blocked: raw.blocked,
    }
}

pub fn map_portfolio(
    portfolio: &PortfolioResponse,
    positions: Option<&PositionsResponse>,
    fallback_account_id: &str,
) -> PortfolioSnapshot {
    let account_id = if portfolio.account_id.is_empty() {
        fallback_account_id.to_string()
    } else {
        portfolio.account_id.clone()
    };
    let valuation = portfolio
        .total_amount_portfolio
        .as_ref()
        .and_then(money_to_decimal)
        .unwrap_or_else(|| "0".to_string());
    let valuation_currency = portfolio
        .total_amount_portfolio
        .as_ref()
        .map(|m| normalize_currency(&m.currency))
        .filter(|c| !c.is_empty())
        .unwrap_or_else(|| "RUB".to_string());
    let balances = positions.map(map_balances).unwrap_or_default();
    let mapped_positions = portfolio
        .positions
        .iter()
        .map(|p| map_position(p, &account_id))
        .collect();
    PortfolioSnapshot {
        account_id,
        valuation,
        valuation_currency,
        total_shares: portfolio
            .total_amount_shares
            .as_ref()
            .and_then(money_to_decimal),
        total_bonds: portfolio
            .total_amount_bonds
            .as_ref()
            .and_then(money_to_decimal),
        total_etf: portfolio
            .total_amount_etf
            .as_ref()
            .and_then(money_to_decimal),
        total_currencies: portfolio
            .total_amount_currencies
            .as_ref()
            .and_then(money_to_decimal),
        total_futures: portfolio
            .total_amount_futures
            .as_ref()
            .and_then(money_to_decimal),
        expected_yield_pct: portfolio
            .expected_yield
            .as_ref()
            .and_then(quotation_to_decimal),
        daily_yield: portfolio.daily_yield.as_ref().and_then(money_to_decimal),
        daily_yield_pct: portfolio
            .daily_yield_relative
            .as_ref()
            .and_then(quotation_to_decimal),
        balances,
        positions: mapped_positions,
    }
}

pub async fn list_sandbox_accounts() -> Result<Vec<Account>, String> {
    let token = crate::load_sandbox_token()?;
    let channel = sandbox_channel()
        .await
        .map_err(|err| format!("channel: {err}"))?;
    let mut sandbox =
        SandboxServiceClient::with_interceptor(channel, InvestHeaders::sandbox(token));
    let response = sandbox
        .get_sandbox_accounts(Request::new(GetAccountsRequest::default()))
        .await
        .map_err(|status| format!("accounts {}", status.code()))?
        .into_inner();
    Ok(response.accounts.iter().map(map_account).collect())
}

pub async fn load_sandbox_portfolio(
    requested_account_id: Option<&str>,
) -> Result<Option<PortfolioSnapshot>, String> {
    let token = crate::load_sandbox_token()?;
    let channel = sandbox_channel()
        .await
        .map_err(|err| format!("channel: {err}"))?;
    let mut sandbox =
        SandboxServiceClient::with_interceptor(channel, InvestHeaders::sandbox(token));

    let account_id = match requested_account_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(id) => id.to_string(),
        None => {
            let accounts = sandbox
                .get_sandbox_accounts(Request::new(GetAccountsRequest::default()))
                .await
                .map_err(|status| format!("accounts {}", status.code()))?
                .into_inner();
            match accounts.accounts.first() {
                Some(first) => first.id.clone(),
                None => return Ok(None),
            }
        }
    };

    let portfolio = sandbox
        .get_sandbox_portfolio(Request::new(PortfolioRequest {
            account_id: account_id.clone(),
            currency: Some(0), // RUB
        }))
        .await
        .map_err(|status| format!("portfolio {}", status.code()))?
        .into_inner();

    let positions = sandbox
        .get_sandbox_positions(Request::new(PositionsRequest {
            account_id: account_id.clone(),
        }))
        .await
        .ok()
        .map(|resp| resp.into_inner());

    Ok(Some(map_portfolio(
        &portfolio,
        positions.as_ref(),
        &account_id,
    )))
}

fn normalize_currency(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        "RUB".to_string()
    } else {
        trimmed.to_ascii_uppercase()
    }
}

fn money_to_decimal(m: &MoneyValue) -> Option<String> {
    decimal_from_units_nano(m.units, m.nano)
        .ok()
        .map(|d| d.as_str().to_string())
}

fn quotation_to_decimal(q: &Quotation) -> Option<String> {
    decimal_from_units_nano(q.units, q.nano)
        .ok()
        .map(|d| d.as_str().to_string())
}

fn to_nanos(units: i64, nano: i32) -> i128 {
    i128::from(units) * 1_000_000_000 + i128::from(nano)
}

fn nanos_to_decimal(total_nanos: i128) -> String {
    let units = (total_nanos / 1_000_000_000) as i64;
    let nano = (total_nanos % 1_000_000_000) as i32;
    decimal_from_units_nano(units, nano)
        .map(|d| d.as_str().to_string())
        .unwrap_or_else(|_| "0".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn map_account_maps_brokerage_iia_status_and_access() {
        let brokerage = ProtoAccount {
            id: "acc-1".into(),
            r#type: 1,
            name: "Основной".into(),
            status: 2,
            access_level: 1,
            ..Default::default()
        };
        let mapped = map_account(&brokerage);
        assert_eq!(mapped.account_id, "acc-1");
        assert_eq!(mapped.name, "Основной");
        assert_eq!(mapped.kind, AccountKind::Brokerage);
        assert_eq!(mapped.broker_env, BrokerEnv::Sandbox);
        assert_eq!(mapped.status, AccountStatus::Active);
        assert_eq!(mapped.access, AccountAccess::Full);

        let unnamed_iia = ProtoAccount {
            id: "acc-2".into(),
            r#type: 2,
            name: "  ".into(),
            status: 3,
            access_level: 2,
            ..Default::default()
        };
        let mapped2 = map_account(&unnamed_iia);
        assert_eq!(mapped2.name, "Песочница");
        assert_eq!(mapped2.kind, AccountKind::Iia);
        assert_eq!(mapped2.status, AccountStatus::Closed);
        assert_eq!(mapped2.access, AccountAccess::ReadOnly);
    }

    #[test]
    fn map_balances_merges_available_and_blocked_per_currency() {
        let pos = PositionsResponse {
            money: vec![
                MoneyValue {
                    currency: "usd".into(),
                    units: 100,
                    nano: 0,
                },
                MoneyValue {
                    currency: "rub".into(),
                    units: 50_000,
                    nano: 700_000_000,
                },
            ],
            blocked: vec![MoneyValue {
                currency: "RUB".into(),
                units: 2_500,
                nano: 500_000_000,
            }],
            ..Default::default()
        };
        let balances = map_balances(&pos);
        assert_eq!(balances.len(), 2);
        // RUB sorted first
        assert_eq!(balances[0].currency, "RUB");
        assert_eq!(balances[0].available, "50000.7");
        assert_eq!(balances[0].blocked, "2500.5");
        assert_eq!(balances[0].total, "52501.2");
        assert_eq!(balances[1].currency, "USD");
        assert_eq!(balances[1].available, "100");
        assert_eq!(balances[1].blocked, "0");
        assert_eq!(balances[1].total, "100");
    }

    #[test]
    fn map_portfolio_converts_valuation_positions_and_negative_yield() {
        let resp = PortfolioResponse {
            account_id: "acc-42".into(),
            total_amount_portfolio: Some(MoneyValue {
                currency: "rub".into(),
                units: 125_430,
                nano: 500_000_000,
            }),
            total_amount_shares: Some(MoneyValue {
                currency: "rub".into(),
                units: 27_397,
                nano: 0,
            }),
            expected_yield: Some(Quotation {
                units: -1,
                nano: -250_000_000,
            }),
            daily_yield: Some(MoneyValue {
                currency: "rub".into(),
                units: -340,
                nano: -100_000_000,
            }),
            positions: vec![PortfolioPosition {
                figi: "BBG004730N88".into(),
                instrument_type: "share".into(),
                quantity: Some(Quotation {
                    units: 100,
                    nano: 0,
                }),
                average_position_price: Some(MoneyValue {
                    currency: "rub".into(),
                    units: 275,
                    nano: 0,
                }),
                current_price: Some(MoneyValue {
                    currency: "rub".into(),
                    units: 273,
                    nano: 970_000_000,
                }),
                expected_yield: Some(Quotation {
                    units: -103,
                    nano: 0,
                }),
                daily_yield: Some(MoneyValue {
                    currency: "rub".into(),
                    units: -50,
                    nano: -500_000_000,
                }),
                blocked: false,
                ticker: "SBER".into(),
                class_code: "TQBR".into(),
                ..Default::default()
            }],
            ..Default::default()
        };

        let snap = map_portfolio(&resp, None, "fallback");
        assert_eq!(snap.account_id, "acc-42");
        assert_eq!(snap.valuation, "125430.5");
        assert_eq!(snap.valuation_currency, "RUB");
        assert_eq!(snap.total_shares.as_deref(), Some("27397"));
        assert_eq!(snap.expected_yield_pct.as_deref(), Some("-1.25"));
        assert_eq!(snap.daily_yield.as_deref(), Some("-340.1"));
        assert_eq!(snap.positions.len(), 1);
        let p = &snap.positions[0];
        assert_eq!(p.ticker, "SBER");
        assert_eq!(p.venue, "MOEX");
        assert_eq!(p.kind, "share");
        assert_eq!(p.qty, "100");
        assert_eq!(p.avg_price.as_deref(), Some("275"));
        assert_eq!(p.avg_price_fifo, None);
        assert_eq!(p.current_price.as_deref(), Some("273.97"));
        assert_eq!(p.expected_yield.as_deref(), Some("-103"));
        assert_eq!(p.expected_yield_fifo, None);
        assert_eq!(p.daily_yield.as_deref(), Some("-50.5"));
    }

    #[test]
    fn map_portfolio_handles_empty_portfolio_cleanly() {
        let empty = PortfolioResponse::default();
        let snap = map_portfolio(&empty, Some(&PositionsResponse::default()), "acc-empty");
        assert_eq!(snap.account_id, "acc-empty");
        assert_eq!(snap.valuation, "0");
        assert_eq!(snap.valuation_currency, "RUB");
        assert!(snap.balances.is_empty());
        assert!(snap.positions.is_empty());
    }
}
