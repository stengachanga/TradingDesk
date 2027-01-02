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
        "crypto" => Some(InstrumentKind::Crypto),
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
        InstrumentKind::Crypto | InstrumentKind::Other => return None,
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
        first_candle_at: None,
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
        first_candle_at: first_candle_at_iso(instr.first_1day_candle_date.as_ref()),
    }
}

/// Daily first candle as RFC3339. Zero timestamps from proto default to None.
pub fn first_candle_at_iso(ts: Option<&prost_types::Timestamp>) -> Option<String> {
    let ts = ts?;
    if ts.seconds <= 0 {
        return None;
    }
    Some(iso_from_unix(ts.seconds))
}

fn iso_from_unix(secs: i64) -> String {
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

    let mut matched: Vec<Instrument> = items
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
                let figi_hit = item
                    .figi
                    .as_deref()
                    .map(|v| v.to_lowercase() == *q)
                    .unwrap_or(false);
                if !(ticker_hit || name_hit || isin_hit || figi_hit) {
                    return false;
                }
            }
            true
        })
        .collect();

    // Rank by relevance BEFORE truncating to `limit`, so the main listing
    // (e.g. `SBER` share on MOEX) is never pushed out by bonds/futures.
    let rank_term = query_lc
        .clone()
        .or_else(|| ticker_filter.map(|t| t.to_lowercase()))
        .or_else(|| isin_filter.map(|i| i.to_lowercase()));
    if let Some(term) = rank_term {
        matched.sort_by_cached_key(|item| relevance_key(item, &term));
    }
    matched.truncate(limit);
    matched
}

/// Share/ETF listings rank above bonds, futures, options and other kinds.
fn kind_rank(kind: InstrumentKind) -> u8 {
    match kind {
        InstrumentKind::Share | InstrumentKind::Etf => 0,
        InstrumentKind::Currency | InstrumentKind::Metal => 1,
        InstrumentKind::Bond => 2,
        InstrumentKind::Future | InstrumentKind::Option => 3,
        InstrumentKind::Crypto | InstrumentKind::Index | InstrumentKind::Other => 4,
    }
}

/// Match tier of an instrument against a lowercase search term.
fn match_tier(item: &Instrument, term: &str) -> u8 {
    let ticker = item.ticker.to_lowercase();
    if ticker == term {
        return 0;
    }
    if ticker.starts_with(term) {
        return 1;
    }
    let isin_exact = item
        .isin
        .as_deref()
        .map(|v| v.to_lowercase() == term)
        .unwrap_or(false);
    let figi_exact = item
        .figi
        .as_deref()
        .map(|v| v.to_lowercase() == term)
        .unwrap_or(false);
    if isin_exact || figi_exact {
        return 2;
    }
    3
}

/// Deterministic relevance key: match tier, then kind preference, then
/// API-tradable first, then ticker / venue / FIGI for a stable order.
fn relevance_key(item: &Instrument, term: &str) -> (u8, u8, u8, String, String, String) {
    (
        match_tier(item, term),
        kind_rank(item.kind),
        u8::from(!item.api_trade_available),
        item.ticker.to_lowercase(),
        item.venue.clone(),
        item.figi.clone().unwrap_or_default(),
    )
}

/// Validate an optional `isin` search filter (shared by HTTP and MCP).
///
/// An absent or blank value is allowed. A non-blank value that is not a valid
/// ISO 6166 ISIN yields `InvalidFilter` (HTTP `400`).
pub fn validate_isin_filter(isin: Option<&str>) -> Result<(), ApiError> {
    match isin.map(str::trim).filter(|v| !v.is_empty()) {
        Some(value) if !desk_core::is_valid_isin(value) => Err(ApiError::new(
            ErrorCode::InvalidFilter,
            "isin is not a valid ISO 6166 value",
        )
        .with_detail("field", "isin")),
        _ => Ok(()),
    }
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
    validate_isin_filter(filter.isin.as_deref())?;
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
            first_1day_candle_date: Some(prost_types::Timestamp {
                seconds: 1_184_889_600,
                nanos: 0,
            }),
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
        assert_eq!(
            card.first_candle_at.as_deref(),
            Some("2007-07-20T00:00:00Z")
        );
    }

    #[test]
    fn missing_or_zero_first_candle_stays_none() {
        assert_eq!(first_candle_at_iso(None), None);
        assert_eq!(
            first_candle_at_iso(Some(&prost_types::Timestamp {
                seconds: 0,
                nanos: 0
            })),
            None
        );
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

    fn ranked_entry(
        ticker: &str,
        class_code: &str,
        kind: InstrumentKind,
        name: &str,
        tradable: bool,
    ) -> Instrument {
        let mut short = short_entry(ticker, class_code, "RU0000000001", name);
        short.instrument_kind = match kind {
            InstrumentKind::Bond => InstrumentType::Bond as i32,
            InstrumentKind::Future => InstrumentType::Futures as i32,
            InstrumentKind::Etf => InstrumentType::Etf as i32,
            _ => InstrumentType::Share as i32,
        };
        short.instrument_type = String::new();
        short.api_trade_available_flag = tradable;
        let mut item = map_instrument_short(&short);
        item.kind = kind;
        item
    }

    fn sber_mixed_universe() -> Vec<Instrument> {
        let mut items = Vec::new();
        // Broker order: many bonds / futures / preferred shares first.
        for i in 0..120 {
            items.push(ranked_entry(
                &format!("SBER{i:03}B"),
                "TQCB",
                InstrumentKind::Bond,
                "Сбербанк БО",
                true,
            ));
        }
        items.push(ranked_entry(
            "SBERF",
            "SPBFUT",
            InstrumentKind::Future,
            "Фьючерс на Сбер",
            true,
        ));
        items.push(ranked_entry(
            "SBERP",
            "TQBR",
            InstrumentKind::Share,
            "Сбер Банк - привилегированные акции",
            true,
        ));
        let mut by_name = ranked_entry("RU000A1", "TQCB", InstrumentKind::Bond, "SBER bond", true);
        by_name.isin = Some("RU000A100001".into());
        items.push(by_name);
        items.push(ranked_entry(
            "SBER",
            "TQBR",
            InstrumentKind::Bond,
            "Сбер облигация с тем же тикером",
            true,
        ));
        items.push(ranked_entry(
            "SBER",
            "TQBR",
            InstrumentKind::Share,
            "Сбер Банк",
            true,
        ));
        items
    }

    #[test]
    fn search_sber_ranks_main_share_first_before_limit_truncation() {
        let filtered = filter_instruments(
            sber_mixed_universe(),
            &InstrumentSearchFilter {
                query: Some("SBER".into()),
                limit: Some(20),
                ..Default::default()
            },
        );
        assert_eq!(filtered.len(), 20);
        assert_eq!(filtered[0].ticker, "SBER");
        assert_eq!(filtered[0].kind, InstrumentKind::Share);
        assert_eq!(filtered[0].venue, "MOEX");
        // Exact ticker matches precede prefix matches such as SBERP.
        let sberp = filtered.iter().position(|i| i.ticker == "SBERP").unwrap();
        assert!(sberp >= 2, "SBERP at {sberp}");
        assert_eq!(filtered[1].ticker, "SBER");
        assert_eq!(filtered[1].kind, InstrumentKind::Bond);
    }

    #[test]
    fn ranking_is_case_insensitive_and_prefers_tradable_exact_matches() {
        let mut items = vec![
            ranked_entry(
                "sber",
                "TQBR",
                InstrumentKind::Share,
                "Сбер (недоступна)",
                false,
            ),
            ranked_entry("SBERP", "TQBR", InstrumentKind::Share, "Сбер прив", true),
            ranked_entry("SBER", "TQBR", InstrumentKind::Share, "Сбер Банк", true),
        ];
        items.reverse();
        let filtered = filter_instruments(
            items,
            &InstrumentSearchFilter {
                query: Some("sBeR".into()),
                ..Default::default()
            },
        );
        let order: Vec<(&str, bool)> = filtered
            .iter()
            .map(|i| (i.ticker.as_str(), i.api_trade_available))
            .collect();
        assert_eq!(
            order,
            vec![("SBER", true), ("sber", false), ("SBERP", true)]
        );
    }

    #[test]
    fn ranking_orders_prefix_then_exact_isin_or_figi_then_substring() {
        let mut isin_hit = ranked_entry("OFZ1", "TQOB", InstrumentKind::Bond, "ОФЗ", true);
        isin_hit.isin = Some("SBER00000001".into());
        let mut figi_hit = ranked_entry("OFZ2", "TQOB", InstrumentKind::Bond, "ОФЗ 2", true);
        figi_hit.figi = Some("SBER".into());
        let substring = ranked_entry("XSBER", "TQBR", InstrumentKind::Share, "Что-то", true);
        let name_hit = ranked_entry(
            "GAZP",
            "TQBR",
            InstrumentKind::Share,
            "Фонд SBER индекс",
            true,
        );
        let prefix_bond = ranked_entry("SBERX", "TQCB", InstrumentKind::Bond, "Бонд", true);
        let prefix_share = ranked_entry("SBERP", "TQBR", InstrumentKind::Share, "Прив", true);
        let exact = ranked_entry("SBER", "TQBR", InstrumentKind::Share, "Сбер Банк", true);
        let filtered = filter_instruments(
            vec![
                name_hit,
                substring,
                figi_hit,
                isin_hit,
                prefix_bond,
                prefix_share,
                exact,
            ],
            &InstrumentSearchFilter {
                query: Some("SBER".into()),
                ..Default::default()
            },
        );
        let tickers: Vec<&str> = filtered.iter().map(|i| i.ticker.as_str()).collect();
        assert_eq!(
            tickers,
            vec!["SBER", "SBERP", "SBERX", "OFZ2", "GAZP", "XSBER", "OFZ1"]
        );
    }

    #[test]
    fn ranking_is_deterministic_regardless_of_broker_order() {
        let a = sber_mixed_universe();
        let mut b = sber_mixed_universe();
        b.reverse();
        let filter = InstrumentSearchFilter {
            query: Some("SBER".into()),
            limit: Some(20),
            ..Default::default()
        };
        assert_eq!(
            filter_instruments(a, &filter),
            filter_instruments(b, &filter)
        );
    }

    #[tokio::test]
    async fn invalid_isin_filter_is_rejected_before_any_broker_call() {
        for bad in ["BAD", "NOT-AN-ISIN", "RU000902954", "1U0009029540"] {
            let err = search_instruments(&InstrumentSearchFilter {
                isin: Some(bad.into()),
                ..Default::default()
            })
            .await
            .expect_err("invalid isin must fail");
            assert_eq!(err.code, ErrorCode::InvalidFilter, "{bad}");
            assert_eq!(err.http_status(), 400);
        }
        assert!(validate_isin_filter(Some("RU0009029540")).is_ok());
        assert!(validate_isin_filter(Some(" us0378331005 ")).is_ok());
        assert!(validate_isin_filter(None).is_ok());
        assert!(validate_isin_filter(Some("  ")).is_ok());
        let err = validate_isin_filter(Some("BAD")).unwrap_err();
        let json = serde_json::to_value(&err).unwrap();
        assert_eq!(json["isError"], true);
        assert_eq!(json["code"], "InvalidFilter");
    }
}
