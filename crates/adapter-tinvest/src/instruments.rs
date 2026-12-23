//! Instrument search (M2) and full instrument card (M3) for T-Invest sandbox.

use desk_core::{
    decimal_from_units_nano, venue_from_class_code, ApiError, ErrorCode, Instrument,
    InstrumentKind, TradingStatus,
};
use tonic::Request;

use crate::api::instruments_service_client::InstrumentsServiceClient;
use crate::api::{
    FindInstrumentRequest, Instrument as ProtoInstrument, InstrumentIdType, InstrumentRequest,
    InstrumentShort, InstrumentType, SecurityTradingStatus,
};
use crate::errors::{classify_adapter_error, map_tonic_status};
use crate::{sandbox_channel, InvestHeaders};

const DEFAULT_SEARCH_LIMIT: usize = 50;
const MAX_SEARCH_LIMIT: usize = 200;

/// Filter parameters for `findInstruments` (§7.1).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InstrumentSearchFilter {
    pub query: Option<String>,
    pub ticker: Option<String>,
    pub isin: Option<String>,
    pub venue: Option<String>,
    pub kind: Option<InstrumentKind>,
    pub limit: Option<usize>,
}

/// Parse an instrument kind string (`share`, `bond`, `etf`, `future`, `option`, `currency`, `metal`, `index`, `other`).
pub fn parse_instrument_kind(value: &str) -> Option<InstrumentKind> {
    match value.trim().to_ascii_lowercase().as_str() {
        "share" | "shares" | "stock" => Some(InstrumentKind::Share),
        "bond" | "bonds" => Some(InstrumentKind::Bond),
        "etf" => Some(InstrumentKind::Etf),
        "future" | "futures" => Some(InstrumentKind::Future),
        "option" | "options" => Some(InstrumentKind::Option),
        "currency" | "currencies" => Some(InstrumentKind::Currency),
        "metal" | "commodity" => Some(InstrumentKind::Metal),
        "index" => Some(InstrumentKind::Index),
        "other" | "sp" | "dfa" => Some(InstrumentKind::Other),
        _ => None,
    }
}

/// Map proto `InstrumentType` + raw `instrument_type` string to `InstrumentKind`.
pub fn map_instrument_kind(kind_code: i32, raw_type: &str) -> InstrumentKind {
    match InstrumentType::try_from(kind_code).ok() {
        Some(InstrumentType::Share) => InstrumentKind::Share,
        Some(InstrumentType::Bond) => InstrumentKind::Bond,
        Some(InstrumentType::Etf) => InstrumentKind::Etf,
        Some(InstrumentType::Futures) => InstrumentKind::Future,
        Some(InstrumentType::Option) => InstrumentKind::Option,
        Some(InstrumentType::Currency) => InstrumentKind::Currency,
        Some(InstrumentType::Commodity) => InstrumentKind::Metal,
        Some(InstrumentType::Index) => InstrumentKind::Index,
        _ => parse_instrument_kind(raw_type).unwrap_or(InstrumentKind::Other),
    }
}

fn proto_instrument_type(kind: InstrumentKind) -> Option<i32> {
    let code = match kind {
        InstrumentKind::Share => InstrumentType::Share as i32,
        InstrumentKind::Bond => InstrumentType::Bond as i32,
        InstrumentKind::Etf => InstrumentType::Etf as i32,
        InstrumentKind::Future => InstrumentType::Futures as i32,
        InstrumentKind::Option => InstrumentType::Option as i32,
        InstrumentKind::Currency => InstrumentType::Currency as i32,
        InstrumentKind::Metal => InstrumentType::Commodity as i32,
        InstrumentKind::Index => InstrumentType::Index as i32,
        InstrumentKind::Other => return None,
    };
    Some(code)
}

/// Map proto `SecurityTradingStatus` to domain `TradingStatus` (§7).
pub fn map_trading_status(code: i32) -> TradingStatus {
    match SecurityTradingStatus::try_from(code).ok() {
        Some(
            SecurityTradingStatus::NormalTrading
            | SecurityTradingStatus::DealerNormalTrading
            | SecurityTradingStatus::SessionOpen
            | SecurityTradingStatus::TradingAtClosingAuctionPrice,
        ) => TradingStatus::Trading,
        Some(
            SecurityTradingStatus::OpeningPeriod | SecurityTradingStatus::OpeningAuctionPeriod,
        ) => TradingStatus::OpeningAuction,
        Some(
            SecurityTradingStatus::ClosingPeriod
            | SecurityTradingStatus::ClosingAuction
            | SecurityTradingStatus::DarkPoolAuction
            | SecurityTradingStatus::DiscreteAuction
            | SecurityTradingStatus::StabilizationAuction,
        ) => TradingStatus::ClosingAuction,
        Some(
            SecurityTradingStatus::BreakInTrading | SecurityTradingStatus::DealerBreakInTrading,
        ) => TradingStatus::Break,
        Some(
            SecurityTradingStatus::NotAvailableForTrading
            | SecurityTradingStatus::DealerNotAvailableForTrading,
        ) => TradingStatus::Halted,
        Some(SecurityTradingStatus::SessionClose | SecurityTradingStatus::SessionAssigned) => {
            TradingStatus::Closed
        }
        _ => TradingStatus::Unknown,
    }
}

/// Map public `venue` back to T-Invest `class_code`.
/// `MOEX` (or omitted) maps to `TQBR`; other venues pass through unchanged.
pub fn class_code_for_venue(venue: Option<&str>) -> String {
    match venue.map(str::trim).filter(|v| !v.is_empty()) {
        None => "TQBR".to_string(),
        Some(v) if v.eq_ignore_ascii_case("MOEX") => "TQBR".to_string(),
        Some(v) => v.to_string(),
    }
}

fn non_empty(value: &str) -> Option<String> {
    let trimmed = value.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

/// Map a `FindInstrument` short entry into domain `Instrument`.
pub fn map_instrument_short(short: &InstrumentShort) -> Instrument {
    let class_code = non_empty(&short.class_code);
    let venue = class_code
        .as_deref()
        .map(venue_from_class_code)
        .unwrap_or_else(|| "UNKNOWN".to_string());
    Instrument {
        ticker: short.ticker.clone(),
        venue,
        name: short.name.clone(),
        isin: non_empty(&short.isin),
        figi: non_empty(&short.figi),
        broker_instrument_id: non_empty(&short.uid),
        class_code,
        kind: map_instrument_kind(short.instrument_kind, &short.instrument_type),
        currency: String::new(),
        lot: short.lot,
        price_step: None,
        trading_status: TradingStatus::Unknown,
        api_trade_available: short.api_trade_available_flag,
        for_qual_investor: short.for_qual_investor_flag,
        exchange: None,
    }
}

/// Map a full `GetInstrumentBy` response into domain `Instrument` (§7).
pub fn map_full_instrument(instr: &ProtoInstrument) -> Instrument {
    let class_code = non_empty(&instr.class_code);
    let venue = class_code
        .as_deref()
        .map(venue_from_class_code)
        .unwrap_or_else(|| "UNKNOWN".to_string());
    let price_step = instr
        .min_price_increment
        .as_ref()
        .and_then(|q| decimal_from_units_nano(q.units, q.nano).ok());
    Instrument {
        ticker: instr.ticker.clone(),
        venue,
        name: instr.name.clone(),
        isin: non_empty(&instr.isin),
        figi: non_empty(&instr.figi),
        broker_instrument_id: non_empty(&instr.uid),
        class_code,
        kind: map_instrument_kind(instr.instrument_kind, &instr.instrument_type),
        currency: instr.currency.to_ascii_uppercase(),
        lot: instr.lot,
        price_step,
        trading_status: map_trading_status(instr.trading_status),
        api_trade_available: instr.api_trade_available_flag,
        for_qual_investor: instr.for_qual_investor_flag,
        exchange: non_empty(&instr.exchange),
    }
}

/// Apply §7.1 filter rules and limit cap without merging distinct listings of the same ISIN.
pub fn filter_instruments(
    items: Vec<Instrument>,
    filter: &InstrumentSearchFilter,
) -> Vec<Instrument> {
    let limit = filter
        .limit
        .unwrap_or(DEFAULT_SEARCH_LIMIT)
        .clamp(1, MAX_SEARCH_LIMIT);
    let query_lc = filter
        .query
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_lowercase());
    let ticker_filter = filter
        .ticker
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let isin_filter = filter
        .isin
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let venue_filter = filter
        .venue
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    items
        .into_iter()
        .filter(|item| {
            if item.ticker.trim().is_empty() {
                return false;
            }
            if let Some(t) = ticker_filter {
                if !item.ticker.eq_ignore_ascii_case(t) {
                    return false;
                }
            }
            if let Some(isin) = isin_filter {
                match item.isin.as_deref() {
                    Some(v) if v.eq_ignore_ascii_case(isin) => {}
                    _ => return false,
                }
            }
            if let Some(venue) = venue_filter {
                if !item.venue.eq_ignore_ascii_case(venue) {
                    return false;
                }
            }
            if let Some(kind) = filter.kind {
                if item.kind != kind {
                    return false;
                }
            }
            if let Some(ref q) = query_lc {
                let ticker_hit = item.ticker.to_lowercase().contains(q);
                let name_hit = item.name.to_lowercase().contains(q);
                let isin_hit = item
                    .isin
                    .as_deref()
                    .map(|v| v.to_lowercase().contains(q))
                    .unwrap_or(false);
                if !(ticker_hit || name_hit || isin_hit) {
                    return false;
                }
            }
            true
        })
        .take(limit)
        .collect()
}

/// Search instruments in T-Invest sandbox (§7.1 / M2).
pub async fn search_instruments(
    filter: &InstrumentSearchFilter,
) -> Result<Vec<Instrument>, ApiError> {
    let raw_query = filter
        .query
        .as_deref()
        .or(filter.ticker.as_deref())
        .or(filter.isin.as_deref())
        .map(str::trim)
        .unwrap_or("");
    if raw_query.is_empty() {
        return Err(ApiError::new(
            ErrorCode::InvalidArgument,
            "Укажите параметр поиска q, ticker или isin.",
        )
        .with_detail("operation", "find_instruments"));
    }

    let token = crate::load_sandbox_token()
        .map_err(|err| classify_adapter_error(&err, "find_instruments"))?;
    let channel = sandbox_channel().await.map_err(|_| {
        ApiError::new(
            ErrorCode::Unavailable,
            "Не удалось установить соединение с песочницей T-Invest.",
        )
        .with_detail("operation", "find_instruments")
    })?;
    let mut client =
        InstrumentsServiceClient::with_interceptor(channel, InvestHeaders::sandbox(token));
    let response = client
        .find_instrument(Request::new(FindInstrumentRequest {
            query: raw_query.to_string(),
            instrument_kind: filter.kind.and_then(proto_instrument_type),
            api_trade_available_flag: None,
        }))
        .await
        .map_err(|status| map_tonic_status(&status, "find_instruments"))?
        .into_inner();

    let mapped: Vec<Instrument> = response
        .instruments
        .iter()
        .map(map_instrument_short)
        .collect();
    Ok(filter_instruments(mapped, filter))
}

/// Load full instrument card by `ticker` + optional `venue` (§7 / M3).
pub async fn load_instrument_card(
    ticker: &str,
    venue: Option<&str>,
) -> Result<Instrument, ApiError> {
    let ticker = ticker.trim();
    if ticker.is_empty() {
        return Err(
            ApiError::new(ErrorCode::InvalidArgument, "Не указан тикер инструмента.")
                .with_detail("operation", "get_instrument"),
        );
    }
    let class_code = class_code_for_venue(venue);
    let token = crate::load_sandbox_token()
        .map_err(|err| classify_adapter_error(&err, "get_instrument"))?;
    let channel = sandbox_channel().await.map_err(|_| {
        ApiError::new(
            ErrorCode::Unavailable,
            "Не удалось установить соединение с песочницей T-Invest.",
        )
        .with_detail("operation", "get_instrument")
    })?;
    let mut client =
        InstrumentsServiceClient::with_interceptor(channel, InvestHeaders::sandbox(token));
    let response = client
        .get_instrument_by(Request::new(InstrumentRequest {
            id_type: InstrumentIdType::Ticker as i32,
            class_code: Some(class_code),
            id: ticker.to_string(),
        }))
        .await
        .map_err(|status| {
            map_tonic_status(&status, "get_instrument").with_detail("ticker", ticker)
        })?
        .into_inner();

    let instrument = response.instrument.ok_or_else(|| {
        ApiError::new(ErrorCode::NotFound, "Инструмент не найден у брокера.")
            .with_detail("ticker", ticker)
    })?;
    Ok(map_full_instrument(&instrument))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::Quotation;

    fn short_entry(ticker: &str, class_code: &str, isin: &str, name: &str) -> InstrumentShort {
        InstrumentShort {
            isin: isin.into(),
            figi: format!("FIGI-{ticker}-{class_code}"),
            ticker: ticker.into(),
            class_code: class_code.into(),
            instrument_type: "share".into(),
            name: name.into(),
            uid: format!("uid-{ticker}-{class_code}"),
            instrument_kind: InstrumentType::Share as i32,
            api_trade_available_flag: true,
            for_qual_investor_flag: false,
            lot: 10,
            ..Default::default()
        }
    }

    #[test]
    fn multiple_listings_of_same_isin_stay_separate_rows() {
        let moex = map_instrument_short(&short_entry("SBER", "TQBR", "RU0009029540", "Сбер Банк"));
        let spb = map_instrument_short(&short_entry("SBER", "SPBXM", "RU0009029540", "Сбер Банк"));
        let filtered = filter_instruments(
            vec![moex, spb],
            &InstrumentSearchFilter {
                isin: Some("RU0009029540".into()),
                ..Default::default()
            },
        );
        assert_eq!(filtered.len(), 2);
        assert_eq!(filtered[0].venue, "MOEX");
        assert_eq!(filtered[1].venue, "SPBXM");
    }

    #[test]
    fn empty_isin_match_returns_empty_vec_not_error() {
        let moex = map_instrument_short(&short_entry("SBER", "TQBR", "RU0009029540", "Сбер Банк"));
        let filtered = filter_instruments(
            vec![moex],
            &InstrumentSearchFilter {
                isin: Some("RU0000000000".into()),
                ..Default::default()
            },
        );
        assert!(filtered.is_empty());
    }

    #[test]
    fn filter_by_venue_and_kind_narrows_results_and_caps_limit() {
        let share = map_instrument_short(&short_entry("SBER", "TQBR", "RU0009029540", "Сбер Банк"));
        let mut bond =
            map_instrument_short(&short_entry("SU26238", "TQOB", "RU000A1038V6", "ОФЗ 26238"));
        bond.kind = InstrumentKind::Bond;

        let only_bonds = filter_instruments(
            vec![share, bond],
            &InstrumentSearchFilter {
                kind: Some(InstrumentKind::Bond),
                venue: Some("TQOB".into()),
                limit: Some(500),
                ..Default::default()
            },
        );
        assert_eq!(only_bonds.len(), 1);
        assert_eq!(only_bonds[0].ticker, "SU26238");
        assert_eq!(only_bonds[0].kind, InstrumentKind::Bond);
    }

    #[test]
    fn full_instrument_card_maps_all_spec_fields() {
        let raw = ProtoInstrument {
            figi: "BBG004730N88".into(),
            ticker: "SBER".into(),
            class_code: "TQBR".into(),
            isin: "RU0009029540".into(),
            lot: 10,
            currency: "rub".into(),
            name: "Сбер Банк".into(),
            exchange: "MOEX_EVENING_WEEKEND".into(),
            instrument_type: "share".into(),
            trading_status: SecurityTradingStatus::NormalTrading as i32,
            min_price_increment: Some(Quotation {
                units: 0,
                nano: 10_000_000,
            }),
            api_trade_available_flag: true,
            uid: "e6123145-9665-43e0-8413-cd61b8aa9b13".into(),
            for_qual_investor_flag: false,
            instrument_kind: InstrumentType::Share as i32,
            ..Default::default()
        };
        let card = map_full_instrument(&raw);
        assert_eq!(card.ticker, "SBER");
        assert_eq!(card.venue, "MOEX");
        assert_eq!(card.name, "Сбер Банк");
        assert_eq!(card.isin.as_deref(), Some("RU0009029540"));
        assert_eq!(card.figi.as_deref(), Some("BBG004730N88"));
        assert_eq!(card.class_code.as_deref(), Some("TQBR"));
        assert_eq!(card.currency, "RUB");
        assert_eq!(card.lot, 10);
        assert_eq!(card.price_step.as_ref().map(|d| d.as_str()), Some("0.01"));
        assert_eq!(card.trading_status, TradingStatus::Trading);
        assert!(card.api_trade_available);
        assert!(!card.for_qual_investor);
        assert_eq!(card.exchange.as_deref(), Some("MOEX_EVENING_WEEKEND"));
    }

    #[test]
    fn venue_maps_to_class_code_for_lookup() {
        assert_eq!(class_code_for_venue(None), "TQBR");
        assert_eq!(class_code_for_venue(Some("MOEX")), "TQBR");
        assert_eq!(class_code_for_venue(Some("moex")), "TQBR");
        assert_eq!(class_code_for_venue(Some("SPBFUT")), "SPBFUT");
    }

    #[test]
    fn trading_status_maps_known_proto_values() {
        assert_eq!(
            map_trading_status(SecurityTradingStatus::NormalTrading as i32),
            TradingStatus::Trading
        );
        assert_eq!(
            map_trading_status(SecurityTradingStatus::OpeningAuctionPeriod as i32),
            TradingStatus::OpeningAuction
        );
        assert_eq!(
            map_trading_status(SecurityTradingStatus::ClosingAuction as i32),
            TradingStatus::ClosingAuction
        );
        assert_eq!(
            map_trading_status(SecurityTradingStatus::BreakInTrading as i32),
            TradingStatus::Break
        );
        assert_eq!(
            map_trading_status(SecurityTradingStatus::NotAvailableForTrading as i32),
            TradingStatus::Halted
        );
        assert_eq!(
            map_trading_status(SecurityTradingStatus::SessionClose as i32),
            TradingStatus::Closed
        );
        assert_eq!(map_trading_status(0), TradingStatus::Unknown);
    }
}
