//! Operations history for analytics (V2-6): `GetSandboxOperationsByCursor`
//! with cursor pagination, mapped to broker-neutral `BrokerOperation` rows.
//! Read-only: the sandbox host only, production stays closed.

use desk_core::{
    decimal_from_units_nano, venue_from_class_code, AccountKey, ApiError, BrokerOperation,
    ErrorCode,
};
use tonic::Request;

use crate::api::sandbox_service_client::SandboxServiceClient;
use crate::api::{
    GetOperationsByCursorRequest, MoneyValue, OperationItem, OperationState, OperationType,
};
use crate::{map_tonic_status, sandbox_channel, InvestHeaders};

const PAGE_LIMIT: i32 = 1000;
const MAX_PAGES: usize = 200;
/// Overlap re-read before the last stored operation so late corrections are picked up.
pub const INCREMENTAL_OVERLAP_SECS: i64 = 7 * 86_400;

fn money(m: Option<&MoneyValue>) -> Option<String> {
    m.and_then(|m| decimal_from_units_nano(m.units, m.nano).ok())
        .map(|d| d.as_str().to_string())
}

/// Normalized analytics kind for a T-Invest `OperationType`.
pub fn kind_for_operation_type(t: i32) -> &'static str {
    use OperationType as T;
    let Ok(t) = T::try_from(t) else {
        return "other";
    };
    match t {
        T::Input | T::InputSwift | T::InputAcquiring | T::InpMulti => "deposit",
        T::Output | T::OutputSwift | T::OutputAcquiring | T::OutMulti => "withdrawal",
        T::Buy | T::BuyCard | T::BuyMargin | T::DeliveryBuy => "buy",
        T::Sell | T::SellCard | T::SellMargin | T::DeliverySell => "sell",
        T::Dividend | T::DivExt | T::DividendTransfer => "dividend",
        T::Coupon => "coupon",
        T::BondRepayment | T::BondRepaymentFull | T::DfaRedemption => "redemption",
        T::BrokerFee
        | T::ServiceFee
        | T::MarginFee
        | T::SuccessFee
        | T::TrackMfee
        | T::TrackPfee
        | T::CashFee
        | T::OutFee
        | T::OutputPenalty
        | T::AdviceFee
        | T::OverCom
        | T::OtherFee
        | T::OutStampDuty => "fee",
        T::InputSecurities | T::TransIisBs | T::TransBsBs => "securitiesIn",
        T::OutputSecurities => "securitiesOut",
        other => {
            let name = other.as_str_name();
            if name.contains("TAX") {
                "tax"
            } else {
                "other"
            }
        }
    }
}

fn iso_from_ts(ts: &prost_types::Timestamp) -> String {
    let secs = ts.seconds;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

/// Map one cursor item. Cancelled and in-progress operations are skipped.
pub fn map_operation_item(item: &OperationItem, account: &AccountKey) -> Option<BrokerOperation> {
    if item.state != OperationState::Executed as i32 {
        return None;
    }
    if item.id.trim().is_empty() {
        return None;
    }
    let payment = item.payment.as_ref();
    let currency = payment
        .map(|m| m.currency.trim().to_ascii_uppercase())
        .filter(|c| !c.is_empty())
        .unwrap_or_else(|| "RUB".to_string());
    let quantity = if item.quantity_done != 0 {
        item.quantity_done
    } else {
        item.quantity
    };
    let venue = if item.class_code.is_empty() {
        String::new()
    } else {
        venue_from_class_code(&item.class_code)
    };
    Some(BrokerOperation {
        operation_id: item.id.clone(),
        account_key: account.clone(),
        kind: kind_for_operation_type(item.r#type).to_string(),
        time: item
            .date
            .as_ref()
            .map(iso_from_ts)
            .unwrap_or_else(|| "1970-01-01T00:00:00Z".to_string()),
        broker_type: OperationType::try_from(item.r#type)
            .map(|t| t.as_str_name().to_string())
            .unwrap_or_else(|_| item.r#type.to_string()),
        currency,
        payment: money(payment).unwrap_or_else(|| "0".to_string()),
        price: money(item.price.as_ref()),
        commission: money(item.commission.as_ref()),
        quantity: quantity.to_string(),
        ticker: item.ticker.clone(),
        venue,
        instrument_type: item.instrument_type.clone(),
        figi: item.figi.clone(),
    })
}

/// Full or incremental operations history of one sandbox account.
/// `from_unix` limits the period start (incremental sync passes the last stored
/// operation time minus [`INCREMENTAL_OVERLAP_SECS`]).
pub async fn load_sandbox_operations(
    account: &AccountKey,
    from_unix: Option<i64>,
) -> Result<Vec<BrokerOperation>, ApiError> {
    let channel = sandbox_channel().await.map_err(|err| {
        map_tonic_status(
            &tonic::Status::unavailable(err.to_string()),
            "get_operations",
        )
    })?;
    let token = crate::load_sandbox_token().map_err(|_| {
        ApiError::new(
            ErrorCode::Unauthenticated,
            "Для этого подключения не задан токен.",
        )
    })?;
    let headers = InvestHeaders::sandbox(token);
    let mut client = SandboxServiceClient::with_interceptor(channel, headers);
    let mut cursor: Option<String> = None;
    let mut out = Vec::new();
    for _ in 0..MAX_PAGES {
        let request = GetOperationsByCursorRequest {
            account_id: account.account_id().to_string(),
            instrument_id: None,
            from: from_unix.map(|s| prost_types::Timestamp {
                seconds: s,
                nanos: 0,
            }),
            to: None,
            cursor: cursor.clone(),
            limit: Some(PAGE_LIMIT),
            operation_types: Vec::new(),
            state: Some(OperationState::Executed as i32),
            without_commissions: Some(false),
            without_trades: Some(true),
            without_overnights: Some(false),
        };
        let response = client
            .get_sandbox_operations_by_cursor(Request::new(request))
            .await
            .map_err(|status| map_tonic_status(&status, "get_operations"))?
            .into_inner();
        for item in &response.items {
            if let Some(op) = map_operation_item(item, account) {
                out.push(op);
            }
        }
        if !response.has_next
            || response.next_cursor.is_empty()
            || Some(&response.next_cursor) == cursor.as_ref()
        {
            break;
        }
        cursor = Some(response.next_cursor);
    }
    Ok(out)
}
