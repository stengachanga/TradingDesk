//! Sandbox limit orders: placement, listing for the blotter, and cancellation.
//! Production placement and cancellation are refused before any socket.

use desk_core::{
    allow_sandbox_place, decimal_from_units_nano, decimal_to_units_nano,
    preview_limit_order_with_side, preview_modify_limit_order, venue_from_class_code, PlaceBlock,
    PreviewOutcome, Side,
};
use serde::{Deserialize, Serialize};
use tonic::Request;

use crate::api::sandbox_service_client::SandboxServiceClient;
use crate::api::{
    CancelOrderRequest, GetAccountsRequest, GetOrdersRequest, OrderDirection, OrderState,
    OrderType, PostOrderRequest, PriceType, Quotation, ReplaceOrderRequest, TimeInForceType,
};
use crate::history::load_share;
use crate::{sandbox_channel, InvestHeaders};

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlacedOrder {
    pub dry_run: bool,
    pub order_id: String,
    pub side: Side,
    pub status: String,
    pub lots_requested: i64,
    pub lots_executed: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SandboxOrder {
    pub order_id: String,
    pub client_order_id: Option<String>,
    pub account_id: String,
    pub ticker: String,
    pub venue: String,
    pub side: String,
    pub order_type: String,
    pub qty_lots: i64,
    pub filled_qty_lots: i64,
    pub price: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub avg_fill_price: Option<String>,
    pub currency: String,
    pub status: String,
    pub cancellable: bool,
    pub created_at: Option<String>,
}

pub fn order_direction(side: Side) -> i32 {
    match side {
        Side::Buy => OrderDirection::Buy as i32,
        Side::Sell => OrderDirection::Sell as i32,
    }
}

pub fn new_client_order_id() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let mut h1 = RandomState::new().build_hasher();
    h1.write_u64(seq);
    let mut h2 = RandomState::new().build_hasher();
    h2.write_u64(seq.wrapping_add(1));

    let mut bytes = [0_u8; 16];
    bytes[..8].copy_from_slice(&h1.finish().to_le_bytes());
    bytes[8..].copy_from_slice(&h2.finish().to_le_bytes());
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7], bytes[8],
        bytes[9], bytes[10], bytes[11], bytes[12], bytes[13], bytes[14], bytes[15]
    )
}

pub fn map_order_state(order: &OrderState, account_id: &str) -> SandboxOrder {
    let status = execution_status_name(order.execution_report_status);
    let price = order
        .initial_security_price
        .as_ref()
        .and_then(|money| decimal_from_units_nano(money.units, money.nano).ok())
        .map(|dec| dec.as_str().to_string());
    let avg_fill_price = order
        .average_position_price
        .as_ref()
        .filter(|money| money.units != 0 || money.nano != 0)
        .and_then(|money| decimal_from_units_nano(money.units, money.nano).ok())
        .map(|dec| dec.as_str().to_string());
    let created_at = order
        .order_date
        .as_ref()
        .and_then(|ts| format_utc_timestamp(ts.seconds));
    let venue = if order.class_code.is_empty() {
        "MOEX".to_string()
    } else {
        venue_from_class_code(&order.class_code)
    };
    let ticker = if order.ticker.is_empty() {
        order.figi.clone()
    } else {
        order.ticker.clone()
    };
    let client_order_id =
        (!order.order_request_id.is_empty()).then(|| order.order_request_id.clone());
    SandboxOrder {
        order_id: order.order_id.clone(),
        client_order_id,
        account_id: account_id.to_string(),
        ticker,
        venue,
        side: order_direction_name(order.direction).to_string(),
        order_type: order_type_name(order.order_type).to_string(),
        qty_lots: order.lots_requested,
        filled_qty_lots: order.lots_executed,
        price,
        avg_fill_price,
        currency: order.currency.clone(),
        status: status.to_string(),
        cancellable: matches!(status, "new" | "partiallyFilled"),
        created_at,
    }
}

#[allow(deprecated)]
pub async fn place_sandbox_limit(
    ticker: &str,
    side: Side,
    qty_lots: u32,
    price: &str,
    live_opt_in: bool,
) -> Result<Result<PlacedOrder, PreviewOutcome>, String> {
    if let Err(block) = allow_sandbox_place(live_opt_in, false) {
        return Ok(Err(blocked(block)));
    }
    let share = load_share(ticker).await?;
    let lot = u32::try_from(share.lot).unwrap_or(0);
    let preview = preview_limit_order_with_side(side, qty_lots, price, &share.price_step, lot);
    if !preview.ok {
        return Ok(Err(preview));
    }
    let (units, nano) = decimal_to_units_nano(price).map_err(|_| "InvalidArgument".to_string())?;
    if units < 0 || nano < 0 {
        return Ok(Err(blocked_message(
            "InvalidArgument",
            "Цена лимитной заявки должна быть положительной.",
        )));
    }
    let token = crate::load_sandbox_token()?;
    let channel = sandbox_channel()
        .await
        .map_err(|err| format!("channel: {err}"))?;
    let mut sandbox =
        SandboxServiceClient::with_interceptor(channel, InvestHeaders::sandbox(token));
    let accounts = sandbox
        .get_sandbox_accounts(Request::new(GetAccountsRequest::default()))
        .await
        .map_err(|status| format!("accounts {}", status.code()))?
        .into_inner();
    let account_id = accounts
        .accounts
        .first()
        .map(|account| account.id.clone())
        .ok_or_else(|| "no sandbox account".to_string())?;
    let posted = sandbox
        .post_sandbox_order(Request::new(PostOrderRequest {
            figi: None,
            quantity: i64::from(qty_lots),
            price: Some(Quotation { units, nano }),
            direction: order_direction(side),
            account_id: account_id.clone(),
            order_type: OrderType::Limit as i32,
            order_id: new_client_order_id(),
            instrument_id: format!("{ticker}_TQBR"),
            time_in_force: TimeInForceType::TimeInForceDay as i32,
            price_type: 0,
            confirm_margin_trade: false,
        }))
        .await;
    let response = match posted {
        Ok(response) => response.into_inner(),
        Err(status) => {
            let message = brief(status.message());
            if message.contains("30099") {
                return Ok(Err(blocked_message(
                    "Rejected",
                    "Цена вне допустимого диапазона инструмента. Заявка не стоит в книге.",
                )));
            }
            return Err(format!("place {message}"));
        }
    };
    Ok(Ok(PlacedOrder {
        dry_run: false,
        order_id: response.order_id,
        side,
        status: execution_status_name(response.execution_report_status).to_string(),
        lots_requested: response.lots_requested,
        lots_executed: response.lots_executed,
    }))
}

pub async fn list_sandbox_orders(account_id: Option<&str>) -> Result<Vec<SandboxOrder>, String> {
    let token = crate::load_sandbox_token()?;
    let channel = sandbox_channel()
        .await
        .map_err(|err| format!("channel: {err}"))?;
    let mut sandbox =
        SandboxServiceClient::with_interceptor(channel, InvestHeaders::sandbox(token));
    let account_id = match account_id.map(str::trim).filter(|id| !id.is_empty()) {
        Some(explicit) => explicit.to_string(),
        None => {
            let accounts = sandbox
                .get_sandbox_accounts(Request::new(GetAccountsRequest::default()))
                .await
                .map_err(|status| format!("accounts {}", status.code()))?
                .into_inner();
            let Some(first) = accounts.accounts.first().map(|account| account.id.clone()) else {
                return Ok(Vec::new());
            };
            first
        }
    };
    let response = sandbox
        .get_sandbox_orders(Request::new(GetOrdersRequest {
            account_id: account_id.clone(),
            advanced_filters: None,
        }))
        .await
        .map_err(|status| format!("orders {}", status.code()))?
        .into_inner();
    let mut items: Vec<SandboxOrder> = response
        .orders
        .iter()
        .map(|order| map_order_state(order, &account_id))
        .collect();
    items.sort_by(|a, b| {
        b.created_at
            .cmp(&a.created_at)
            .then_with(|| b.order_id.cmp(&a.order_id))
    });
    Ok(items)
}

pub async fn cancel_sandbox_order(order_id: &str, live_opt_in: bool) -> Result<(), String> {
    allow_sandbox_place(live_opt_in, false).map_err(|block| match block {
        PlaceBlock::LiveDisabled => "LiveDisabled".to_string(),
        PlaceBlock::ProductionDisabled => "ProductionDisabled".to_string(),
    })?;
    if order_id.trim().is_empty() {
        return Err("InvalidArgument".to_string());
    }
    let token = crate::load_sandbox_token()?;
    let channel = sandbox_channel()
        .await
        .map_err(|err| format!("channel: {err}"))?;
    let mut sandbox =
        SandboxServiceClient::with_interceptor(channel, InvestHeaders::sandbox(token));
    let accounts = sandbox
        .get_sandbox_accounts(Request::new(GetAccountsRequest::default()))
        .await
        .map_err(|status| format!("accounts {}", status.code()))?
        .into_inner();
    let account_id = accounts
        .accounts
        .first()
        .map(|account| account.id.clone())
        .ok_or_else(|| "no sandbox account".to_string())?;
    sandbox
        .cancel_sandbox_order(Request::new(CancelOrderRequest {
            account_id,
            order_id: order_id.trim().to_string(),
            order_id_type: None,
        }))
        .await
        .map_err(|status| format!("cancel {}", status.code()))?;
    Ok(())
}

fn execution_status_name(code: i32) -> &'static str {
    match code {
        1 => "filled",
        2 => "rejected",
        3 => "cancelled",
        4 => "new",
        5 => "partiallyFilled",
        _ => "unknown",
    }
}

fn order_direction_name(code: i32) -> &'static str {
    match code {
        1 => "buy",
        2 => "sell",
        _ => "unknown",
    }
}

fn order_type_name(code: i32) -> &'static str {
    match code {
        1 => "limit",
        2 => "market",
        3 => "bestPrice",
        _ => "unknown",
    }
}

fn format_utc_timestamp(seconds: i64) -> Option<String> {
    if seconds < 0 {
        return None;
    }
    let days = seconds.div_euclid(86_400);
    let secs_of_day = seconds.rem_euclid(86_400);
    let hour = secs_of_day / 3600;
    let minute = (secs_of_day % 3600) / 60;
    let second = secs_of_day % 60;

    // Howard Hinnant's civil-from-days algorithm (UTC, proleptic Gregorian calendar).
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { y + 1 } else { y };

    Some(format!(
        "{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z"
    ))
}

fn brief(message: &str) -> String {
    message
        .split_whitespace()
        .map(|word| if word.len() > 24 { "[redacted]" } else { word })
        .collect::<Vec<_>>()
        .join(" ")
}

fn blocked(block: PlaceBlock) -> PreviewOutcome {
    let (code, message) = match block {
        PlaceBlock::LiveDisabled => (
            "LiveDisabled",
            "Live песочницы выключен. Заявка не отправлена.",
        ),
        PlaceBlock::ProductionDisabled => (
            "ProductionDisabled",
            "Боевой контур закрыт. Заявка не отправлена.",
        ),
    };
    blocked_message(code, message)
}

fn blocked_message(code: &str, message: &str) -> PreviewOutcome {
    PreviewOutcome {
        ok: false,
        dry_run: true,
        side: None,
        notional: None,
        issues: vec![desk_core::PreviewIssue {
            code: code.into(),
            message: message.into(),
        }],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::MoneyValue;
    use prost_types::Timestamp;

    #[test]
    fn client_order_id_is_a_uuid() {
        let a = new_client_order_id();
        let b = new_client_order_id();
        assert_eq!(a.len(), 36);
        assert_eq!(a.chars().filter(|ch| *ch == '-').count(), 4);
        assert_ne!(a, b);
    }

    #[test]
    fn side_maps_to_proto_direction() {
        assert_eq!(order_direction(Side::Buy), OrderDirection::Buy as i32);
        assert_eq!(order_direction(Side::Sell), OrderDirection::Sell as i32);
    }

    #[tokio::test]
    async fn place_is_refused_before_network_when_live_off() {
        let result = place_sandbox_limit("SBER", Side::Sell, 1, "270.00", false)
            .await
            .expect("live gate should return Ok(Err(PreviewOutcome))");
        let outcome = result.expect_err("live off must not place");
        assert!(!outcome.ok);
        assert!(outcome.dry_run);
        assert!(outcome
            .issues
            .iter()
            .any(|issue| issue.code == "LiveDisabled"));
    }

    #[tokio::test]
    async fn cancel_is_refused_before_network_when_live_off() {
        let err = cancel_sandbox_order("order-123", false)
            .await
            .expect_err("live off must refuse cancel");
        assert_eq!(err, "LiveDisabled");
    }

    #[tokio::test]
    async fn cancel_rejects_empty_order_id() {
        let err = cancel_sandbox_order("   ", true)
            .await
            .expect_err("empty order_id must fail");
        assert_eq!(err, "InvalidArgument");
    }

    #[test]
    fn map_order_state_preserves_fields_and_cancellable_flag() {
        let raw = OrderState {
            order_id: "ord-42".into(),
            execution_report_status: 4, // NEW
            lots_requested: 3,
            lots_executed: 1,
            direction: OrderDirection::Sell as i32,
            initial_security_price: Some(MoneyValue {
                currency: "rub".into(),
                units: 273,
                nano: 970_000_000,
            }),
            currency: "rub".into(),
            order_type: OrderType::Limit as i32,
            order_date: Some(Timestamp {
                seconds: 1_798_058_400, // 2026-12-23T20:40:00Z
                nanos: 0,
            }),
            order_request_id: "req-1".into(),
            ticker: "SBER".into(),
            class_code: "TQBR".into(),
            ..Default::default()
        };

        let mapped = map_order_state(&raw, "acc-1");
        assert_eq!(mapped.order_id, "ord-42");
        assert_eq!(mapped.client_order_id.as_deref(), Some("req-1"));
        assert_eq!(mapped.account_id, "acc-1");
        assert_eq!(mapped.ticker, "SBER");
        assert_eq!(mapped.venue, "MOEX");
        assert_eq!(mapped.side, "sell");
        assert_eq!(mapped.order_type, "limit");
        assert_eq!(mapped.qty_lots, 3);
        assert_eq!(mapped.filled_qty_lots, 1);
        assert_eq!(mapped.price.as_deref(), Some("273.97"));
        assert_eq!(mapped.status, "new");
        assert!(mapped.cancellable);
        assert_eq!(mapped.created_at.as_deref(), Some("2026-12-23T20:40:00Z"));

        let mut filled = raw.clone();
        filled.execution_report_status = 1; // FILL
        assert!(!map_order_state(&filled, "acc-1").cancellable);

        let mut cancelled = raw;
        cancelled.execution_report_status = 3; // CANCELLED
        assert!(!map_order_state(&cancelled, "acc-1").cancellable);
    }

    #[test]
    fn utc_timestamp_formats_epoch_and_known_date() {
        assert_eq!(
            format_utc_timestamp(0).as_deref(),
            Some("1970-01-01T00:00:00Z")
        );
        assert_eq!(
            format_utc_timestamp(1_798_058_400).as_deref(),
            Some("2026-12-23T20:40:00Z")
        );
        assert_eq!(format_utc_timestamp(-1), None);
    }
}

/// Place a sandbox limit order on an explicit account (V2-3).
///
/// Unlike [`place_sandbox_limit`], this never picks the first account of the
/// token: the caller passes the account resolved from `accountKey`.
#[allow(deprecated)]
pub async fn place_sandbox_limit_on_account(
    account_id: &str,
    ticker: &str,
    side: Side,
    qty_lots: u32,
    price: &str,
    live_opt_in: bool,
) -> Result<Result<PlacedOrder, PreviewOutcome>, String> {
    if let Err(block) = allow_sandbox_place(live_opt_in, false) {
        return Ok(Err(blocked(block)));
    }
    let account_id = account_id.trim();
    if account_id.is_empty() {
        return Err("InvalidArgument".to_string());
    }
    let share = load_share(ticker).await?;
    let lot = u32::try_from(share.lot).unwrap_or(0);
    let preview = preview_limit_order_with_side(side, qty_lots, price, &share.price_step, lot);
    if !preview.ok {
        return Ok(Err(preview));
    }
    let (units, nano) = decimal_to_units_nano(price).map_err(|_| "InvalidArgument".to_string())?;
    if units < 0 || nano < 0 {
        return Ok(Err(blocked_message(
            "InvalidArgument",
            "Цена лимитной заявки должна быть положительной.",
        )));
    }
    let token = crate::load_sandbox_token()?;
    let channel = sandbox_channel()
        .await
        .map_err(|err| format!("channel: {err}"))?;
    let mut sandbox =
        SandboxServiceClient::with_interceptor(channel, InvestHeaders::sandbox(token));
    let posted = sandbox
        .post_sandbox_order(Request::new(PostOrderRequest {
            figi: None,
            quantity: i64::from(qty_lots),
            price: Some(Quotation { units, nano }),
            direction: order_direction(side),
            account_id: account_id.to_string(),
            order_type: OrderType::Limit as i32,
            order_id: new_client_order_id(),
            instrument_id: format!("{ticker}_TQBR"),
            time_in_force: TimeInForceType::TimeInForceDay as i32,
            price_type: 0,
            confirm_margin_trade: false,
        }))
        .await;
    let response = match posted {
        Ok(response) => response.into_inner(),
        Err(status) => {
            let message = brief(status.message());
            if message.contains("30099") {
                return Ok(Err(blocked_message(
                    "Rejected",
                    "Цена вне допустимого диапазона инструмента. Заявка не стоит в книге.",
                )));
            }
            return Err(format!("place {message}"));
        }
    };
    Ok(Ok(PlacedOrder {
        dry_run: false,
        order_id: response.order_id,
        side,
        status: execution_status_name(response.execution_report_status).to_string(),
        lots_requested: response.lots_requested,
        lots_executed: response.lots_executed,
    }))
}

/// Replace (modify price and/or total qty in lots) a working sandbox limit order on an explicit
/// account via native `SandboxService/ReplaceSandboxOrder`.
#[allow(clippy::too_many_arguments)]
pub async fn replace_sandbox_order_on_account(
    account_id: &str,
    order_id: &str,
    ticker: &str,
    side: Side,
    qty_lots: u32,
    filled_qty_lots: u32,
    price: &str,
    idempotency_key: Option<&str>,
    live_opt_in: bool,
) -> Result<Result<PlacedOrder, PreviewOutcome>, String> {
    if let Err(block) = allow_sandbox_place(live_opt_in, false) {
        return Ok(Err(blocked(block)));
    }
    let account_id = account_id.trim();
    let order_id = order_id.trim();
    if account_id.is_empty() || order_id.is_empty() {
        return Err("InvalidArgument".to_string());
    }
    let share = load_share(ticker).await?;
    let lot = u32::try_from(share.lot).unwrap_or(0);
    let preview = preview_modify_limit_order(
        side,
        qty_lots,
        filled_qty_lots,
        price,
        &share.price_step,
        lot,
    );
    if !preview.ok {
        return Ok(Err(preview));
    }
    let (units, nano) = decimal_to_units_nano(price).map_err(|_| "InvalidArgument".to_string())?;
    if units < 0 || nano < 0 {
        return Ok(Err(blocked_message(
            "InvalidArgument",
            "Цена лимитной заявки должна быть положительной.",
        )));
    }
    let key = idempotency_key
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.chars().take(36).collect::<String>())
        .unwrap_or_else(new_client_order_id);
    let token = crate::load_sandbox_token()?;
    let channel = sandbox_channel()
        .await
        .map_err(|err| format!("channel: {err}"))?;
    let mut sandbox =
        SandboxServiceClient::with_interceptor(channel, InvestHeaders::sandbox(token));
    let replaced = sandbox
        .replace_sandbox_order(Request::new(ReplaceOrderRequest {
            account_id: account_id.to_string(),
            order_id: order_id.to_string(),
            idempotency_key: key,
            quantity: i64::from(qty_lots),
            price: Some(Quotation { units, nano }),
            price_type: Some(PriceType::Currency as i32),
            confirm_margin_trade: false,
            order_id_type: None,
        }))
        .await;
    let response = match replaced {
        Ok(response) => response.into_inner(),
        Err(status) => {
            let message = brief(status.message());
            if message.contains("30099") {
                return Ok(Err(blocked_message(
                    "Rejected",
                    "Цена вне допустимого диапазона инструмента. Заявка не изменена.",
                )));
            }
            return Err(format!("modify {message}"));
        }
    };
    Ok(Ok(PlacedOrder {
        dry_run: false,
        order_id: response.order_id,
        side,
        status: execution_status_name(response.execution_report_status).to_string(),
        lots_requested: response.lots_requested,
        lots_executed: response.lots_executed,
    }))
}

/// Cancel a sandbox order on an explicit account (V2-3). Never picks the first account.
pub async fn cancel_sandbox_order_on_account(
    account_id: &str,
    order_id: &str,
    live_opt_in: bool,
) -> Result<(), String> {
    allow_sandbox_place(live_opt_in, false).map_err(|block| match block {
        PlaceBlock::LiveDisabled => "LiveDisabled".to_string(),
        PlaceBlock::ProductionDisabled => "ProductionDisabled".to_string(),
    })?;
    if order_id.trim().is_empty() || account_id.trim().is_empty() {
        return Err("InvalidArgument".to_string());
    }
    let token = crate::load_sandbox_token()?;
    let channel = sandbox_channel()
        .await
        .map_err(|err| format!("channel: {err}"))?;
    let mut sandbox =
        SandboxServiceClient::with_interceptor(channel, InvestHeaders::sandbox(token));
    sandbox
        .cancel_sandbox_order(Request::new(CancelOrderRequest {
            account_id: account_id.trim().to_string(),
            order_id: order_id.trim().to_string(),
            order_id_type: None,
        }))
        .await
        .map_err(|status| format!("cancel {}", status.code()))?;
    Ok(())
}
