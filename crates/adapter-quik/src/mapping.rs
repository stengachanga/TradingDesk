//! QUIK `SECCODE` + `CLASSCODE` → public `ticker` + `venue`.

use desk_core::{venue_from_class_code, ApiError, ErrorCode};

pub fn ticker_venue(seccode: &str, class_code: &str) -> (String, String) {
    (
        seccode.trim().to_ascii_uppercase(),
        venue_from_class_code(class_code.trim()),
    )
}

pub fn class_for_venue(venue: Option<&str>) -> Option<String> {
    match venue.map(str::trim).filter(|v| !v.is_empty()) {
        None => None,
        Some(v) if v.eq_ignore_ascii_case("MOEX") => Some("TQBR".into()),
        Some(v) => Some(v.to_string()),
    }
}

pub fn require_ticker(ticker: &str) -> Result<String, ApiError> {
    let ticker = ticker.trim();
    if ticker.is_empty() {
        return Err(
            ApiError::new(ErrorCode::InvalidArgument, "Не указан тикер инструмента.")
                .with_detail("field", "ticker"),
        );
    }
    Ok(ticker.to_ascii_uppercase())
}

pub fn new_order_transaction(
    trans_id: u32,
    account: &str,
    class_code: &str,
    seccode: &str,
    buy: bool,
    price: &str,
    qty: u32,
) -> String {
    format!(
        "ACTION=NEW_ORDER; TRANS_ID={trans_id}; ACCOUNT={account}; CLASSCODE={class_code}; SECCODE={seccode}; OPERATION={}; PRICE={price}; QUANTITY={qty}; TYPE=L;",
        if buy { "B" } else { "S" }
    )
}

pub fn kill_order_transaction(
    trans_id: u32,
    class_code: &str,
    seccode: &str,
    order_key: &str,
) -> String {
    format!(
        "ACTION=KILL_ORDER; TRANS_ID={trans_id}; CLASSCODE={class_code}; SECCODE={seccode}; ORDER_KEY={order_key};"
    )
}
