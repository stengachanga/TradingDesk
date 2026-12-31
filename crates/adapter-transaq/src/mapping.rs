//! Map TRANSAQ `seccode` + `board` onto the public `ticker` + `venue` key.

use desk_core::{venue_from_class_code, ApiError, ErrorCode, InstrumentKind};

pub fn ticker_venue(seccode: &str, board: &str) -> (String, String) {
    (
        seccode.trim().to_ascii_uppercase(),
        venue_from_class_code(board.trim()),
    )
}

pub fn board_for_venue(venue: Option<&str>) -> Option<String> {
    match venue.map(str::trim).filter(|v| !v.is_empty()) {
        None => None,
        Some(v) if v.eq_ignore_ascii_case("MOEX") => Some("TQBR".into()),
        Some(v) => Some(v.to_string()),
    }
}

pub fn kind_from_sectype(sectype: &str) -> InstrumentKind {
    match sectype.trim().to_ascii_uppercase().as_str() {
        "SHARE" | "SHARES" | "1" => InstrumentKind::Share,
        "BOND" | "CORP" | "OFZ" | "3" => InstrumentKind::Bond,
        "ETF" => InstrumentKind::Etf,
        "FUT" | "FUTURE" | "4" => InstrumentKind::Future,
        "OPT" | "OPTION" => InstrumentKind::Option,
        "CURRENCY" | "CETS" => InstrumentKind::Currency,
        _ => InstrumentKind::Other,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tqbr_board_is_moex_and_other_boards_keep_their_code() {
        assert_eq!(ticker_venue("sber", "TQBR"), ("SBER".into(), "MOEX".into()));
        assert_eq!(
            ticker_venue("SiH6", "SPBFUT"),
            ("SIH6".into(), "SPBFUT".into())
        );
        assert_eq!(board_for_venue(Some("MOEX")).as_deref(), Some("TQBR"));
        assert_eq!(board_for_venue(Some("SPBFUT")).as_deref(), Some("SPBFUT"));
    }
}
