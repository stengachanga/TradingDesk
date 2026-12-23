//! Sandbox limit orders. Production placement is refused before any socket.

use desk_core::{
    allow_sandbox_place, decimal_to_units_nano, preview_limit_order, PlaceBlock, PreviewOutcome,
};
use serde::Serialize;
use tonic::Request;

use crate::api::sandbox_service_client::SandboxServiceClient;
use crate::api::{
    CancelOrderRequest, GetAccountsRequest, OrderDirection, OrderType, PostOrderRequest, Quotation,
    TimeInForceType,
};
use crate::history::load_share;
use crate::{sandbox_channel, InvestHeaders};

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlacedOrder {
    pub dry_run: bool,
    pub order_id: String,
    pub status: String,
    pub lots_requested: i64,
    pub lots_executed: i64,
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

#[allow(deprecated)]
pub async fn place_sandbox_limit(
    ticker: &str,
    qty_lots: u32,
    price: &str,
    live_opt_in: bool,
) -> Result<Result<PlacedOrder, PreviewOutcome>, String> {
    if let Err(block) = allow_sandbox_place(live_opt_in, false) {
        return Ok(Err(blocked(block)));
    }
    let share = load_share(ticker).await?;
    let lot = u32::try_from(share.lot).unwrap_or(0);
    let preview = preview_limit_order(qty_lots, price, &share.price_step, lot);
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
            direction: OrderDirection::Buy as i32,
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
        status: execution_status_name(response.execution_report_status).to_string(),
        lots_requested: response.lots_requested,
        lots_executed: response.lots_executed,
    }))
}

pub async fn cancel_sandbox_order(order_id: &str, live_opt_in: bool) -> Result<(), String> {
    allow_sandbox_place(live_opt_in, false).map_err(|block| match block {
        PlaceBlock::LiveDisabled => "LiveDisabled".to_string(),
        PlaceBlock::ProductionDisabled => "ProductionDisabled".to_string(),
    })?;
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
            order_id: order_id.to_string(),
            order_id_type: None,
        }))
        .await
        .map_err(|status| format!("cancel {}", status.code()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_order_id_is_a_uuid() {
        let id = new_client_order_id();
        assert_eq!(id.len(), 36);
        assert_eq!(id.chars().filter(|ch| *ch == '-').count(), 4);
    }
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
        notional: None,
        issues: vec![desk_core::PreviewIssue {
            code: code.into(),
            message: message.into(),
        }],
    }
}
