//! One-shot market data snapshots for MCP: BBO quote (depth 1, no ladder) and order book (depth <= 50).

use desk_core::{
    decimal_from_units_nano, venue_from_class_code, ApiError, ErrorCode, QtyUnit, TradingStatus,
};
use serde::Serialize;
use tonic::Request;

use crate::api::market_data_service_client::MarketDataServiceClient;
use crate::api::{
    GetOrderBookRequest, GetOrderBookResponse, Order as ProtoBookLevel,
    OrderBook as StreamOrderBook, Quotation, Trade as StreamTrade, TradeDirection,
};
use crate::errors::{classify_adapter_error, map_tonic_status};
use crate::instruments::class_code_for_venue;
use crate::{sandbox_channel, InvestHeaders};

/// Maximum allowed order book depth (NFR-RES-1).
pub const MAX_ORDERBOOK_DEPTH: i32 = 50;

/// BBO quote snapshot (§8 & §16.2). Never contains `bids` / `asks` ladders.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BboQuote {
    pub ticker: String,
    pub venue: String,
    pub last: Option<String>,
    pub bid: Option<String>,
    pub ask: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bid_qty: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ask_qty: Option<String>,
    pub trading_status: TradingStatus,
    pub qty_unit: QtyUnit,
    pub as_of: Option<String>,
}

/// Single price level in an order book (§9).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OrderBookLevel {
    pub price: String,
    pub qty: String,
}

/// Order book snapshot (§9 & §16.1), capped at `MAX_ORDERBOOK_DEPTH` levels per side.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OrderBookSnapshot {
    pub ticker: String,
    pub venue: String,
    pub depth: i32,
    pub bids: Vec<OrderBookLevel>,
    pub asks: Vec<OrderBookLevel>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit_up: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit_down: Option<String>,
    pub qty_unit: QtyUnit,
    pub as_of: Option<String>,
}

fn quotation_text(q: Option<&Quotation>) -> Option<String> {
    let q = q?;
    if q.units == 0 && q.nano == 0 {
        return None;
    }
    decimal_from_units_nano(q.units, q.nano)
        .ok()
        .map(|d| d.as_str().to_string())
}

fn map_level(level: &ProtoBookLevel) -> Option<OrderBookLevel> {
    let price = quotation_text(level.price.as_ref())?;
    Some(OrderBookLevel {
        price,
        qty: level.quantity.to_string(),
    })
}

fn format_ts(seconds: i64) -> Option<String> {
    if seconds < 0 {
        return None;
    }
    let days = seconds.div_euclid(86_400);
    let secs_of_day = seconds.rem_euclid(86_400);
    let hour = secs_of_day / 3600;
    let minute = (secs_of_day % 3600) / 60;
    let second = secs_of_day % 60;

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

/// Map a `GetOrderBookResponse` into a BBO quote (strictly top-of-book, no ladder).
pub fn map_bbo_quote(
    raw: &GetOrderBookResponse,
    fallback_ticker: &str,
    fallback_class: &str,
) -> BboQuote {
    let ticker = if raw.ticker.is_empty() {
        fallback_ticker.to_string()
    } else {
        raw.ticker.clone()
    };
    let class_code = if raw.class_code.is_empty() {
        fallback_class
    } else {
        raw.class_code.as_str()
    };
    let best_bid = raw.bids.first();
    let best_ask = raw.asks.first();
    let as_of = raw
        .last_price_ts
        .as_ref()
        .and_then(|ts| format_ts(ts.seconds));
    BboQuote {
        ticker,
        venue: venue_from_class_code(class_code),
        last: quotation_text(raw.last_price.as_ref()),
        bid: best_bid.and_then(|l| quotation_text(l.price.as_ref())),
        ask: best_ask.and_then(|l| quotation_text(l.price.as_ref())),
        bid_qty: best_bid.map(|l| l.quantity.to_string()),
        ask_qty: best_ask.map(|l| l.quantity.to_string()),
        trading_status: TradingStatus::Unknown,
        qty_unit: QtyUnit::Lot,
        as_of,
    }
}

/// Map a `GetOrderBookResponse` into an `OrderBookSnapshot`, capped at `MAX_ORDERBOOK_DEPTH`.
pub fn map_orderbook_snapshot(
    raw: &GetOrderBookResponse,
    fallback_ticker: &str,
    fallback_class: &str,
    requested_depth: i32,
) -> OrderBookSnapshot {
    let depth = requested_depth.clamp(1, MAX_ORDERBOOK_DEPTH);
    let max_levels = usize::try_from(depth).unwrap_or(10);
    let ticker = if raw.ticker.is_empty() {
        fallback_ticker.to_string()
    } else {
        raw.ticker.clone()
    };
    let class_code = if raw.class_code.is_empty() {
        fallback_class
    } else {
        raw.class_code.as_str()
    };
    let bids = map_side(&raw.bids, max_levels, BookSide::Bid);
    let asks = map_side(&raw.asks, max_levels, BookSide::Ask);
    let as_of = raw
        .last_price_ts
        .as_ref()
        .and_then(|ts| format_ts(ts.seconds));
    OrderBookSnapshot {
        ticker,
        venue: venue_from_class_code(class_code),
        depth,
        bids,
        asks,
        limit_up: quotation_text(raw.limit_up.as_ref()),
        limit_down: quotation_text(raw.limit_down.as_ref()),
        qty_unit: QtyUnit::Lot,
        as_of,
    }
}

#[derive(Clone, Copy)]
enum BookSide {
    Bid,
    Ask,
}

/// Best price first. Orders by numeric `(units, nano)`: as text, "99.99" sorts above "100.01".
/// Sorting precedes the cap so the cap always keeps the levels nearest the spread.
fn map_side(levels: &[ProtoBookLevel], max_levels: usize, side: BookSide) -> Vec<OrderBookLevel> {
    let mut sorted: Vec<&ProtoBookLevel> = levels.iter().collect();
    sorted.sort_by(|left, right| {
        let left = left.price.as_ref().map(|p| (p.units, p.nano));
        let right = right.price.as_ref().map(|p| (p.units, p.nano));
        match side {
            BookSide::Bid => right.cmp(&left),
            BookSide::Ask => left.cmp(&right),
        }
    });
    sorted
        .into_iter()
        .filter_map(map_level)
        .take(max_levels)
        .collect()
}

/// Map a streaming `OrderBook` frame into a snapshot (never used for BBO quotes).
pub fn map_stream_orderbook(raw: &StreamOrderBook) -> OrderBookSnapshot {
    let class_code = if raw.class_code.is_empty() {
        "TQBR"
    } else {
        raw.class_code.as_str()
    };
    let depth = raw.depth.clamp(1, MAX_ORDERBOOK_DEPTH);
    let max_levels = usize::try_from(depth).unwrap_or(10);
    let bids = map_side(&raw.bids, max_levels, BookSide::Bid);
    let asks = map_side(&raw.asks, max_levels, BookSide::Ask);
    let as_of = raw.time.as_ref().and_then(|ts| format_ts(ts.seconds));
    OrderBookSnapshot {
        ticker: raw.ticker.clone(),
        venue: venue_from_class_code(class_code),
        depth,
        bids,
        asks,
        limit_up: quotation_text(raw.limit_up.as_ref()),
        limit_down: quotation_text(raw.limit_down.as_ref()),
        qty_unit: QtyUnit::Lot,
        as_of,
    }
}

/// One anonymous print for the time & sales tape (§9 / P3-3).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TapePrint {
    pub ticker: String,
    pub venue: String,
    pub price: String,
    pub qty: String,
    /// `buy` or `sell` (aggressor side when known).
    pub side: String,
    pub at: Option<String>,
}

pub fn map_stream_trade(raw: &StreamTrade) -> Option<TapePrint> {
    let price = quotation_text(raw.price.as_ref())?;
    let class_code = if raw.class_code.is_empty() {
        "TQBR"
    } else {
        raw.class_code.as_str()
    };
    let side = match raw.direction {
        direction if direction == TradeDirection::Buy as i32 => "buy",
        direction if direction == TradeDirection::Sell as i32 => "sell",
        _ => return None,
    };
    Some(TapePrint {
        ticker: raw.ticker.clone(),
        venue: venue_from_class_code(class_code),
        price,
        qty: raw.quantity.to_string(),
        side: side.into(),
        at: raw.time.as_ref().and_then(|ts| format_ts(ts.seconds)),
    })
}

#[allow(deprecated)]
async fn fetch_raw_orderbook(
    ticker: &str,
    venue: Option<&str>,
    depth: i32,
    op: &str,
) -> Result<(GetOrderBookResponse, String), ApiError> {
    let ticker = ticker.trim();
    if ticker.is_empty() {
        return Err(
            ApiError::new(ErrorCode::InvalidArgument, "Не указан тикер инструмента.")
                .with_detail("operation", op),
        );
    }
    let class_code = class_code_for_venue(venue);
    let token = crate::load_sandbox_token().map_err(|err| classify_adapter_error(&err, op))?;
    let channel = sandbox_channel().await.map_err(|_| {
        ApiError::new(
            ErrorCode::Unavailable,
            "Не удалось установить соединение с песочницей T-Invest.",
        )
        .with_detail("operation", op)
    })?;
    let mut market =
        MarketDataServiceClient::with_interceptor(channel, InvestHeaders::sandbox(token));
    let response = market
        .get_order_book(Request::new(GetOrderBookRequest {
            figi: None,
            depth: depth.clamp(1, MAX_ORDERBOOK_DEPTH),
            instrument_id: Some(format!("{ticker}_{class_code}")),
        }))
        .await
        .map_err(|status| map_tonic_status(&status, op).with_detail("ticker", ticker))?
        .into_inner();
    Ok((response, class_code))
}

/// Fetch one-shot BBO quote (depth 1, no ladder) from T-Invest sandbox.
pub async fn load_quote_bbo(ticker: &str, venue: Option<&str>) -> Result<BboQuote, ApiError> {
    let (raw, class_code) = fetch_raw_orderbook(ticker, venue, 1, "get_quote").await?;
    Ok(map_bbo_quote(&raw, ticker.trim(), &class_code))
}

/// Fetch order book snapshot (depth capped at 50) from T-Invest sandbox.
pub async fn load_orderbook(
    ticker: &str,
    venue: Option<&str>,
    depth: i32,
) -> Result<OrderBookSnapshot, ApiError> {
    let capped = depth.clamp(1, MAX_ORDERBOOK_DEPTH);
    let (raw, class_code) = fetch_raw_orderbook(ticker, venue, capped, "get_orderbook").await?;
    Ok(map_orderbook_snapshot(
        &raw,
        ticker.trim(),
        &class_code,
        capped,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use prost_types::Timestamp;

    fn sample_raw() -> GetOrderBookResponse {
        GetOrderBookResponse {
            ticker: "SBER".into(),
            class_code: "TQBR".into(),
            depth: 10,
            last_price: Some(Quotation {
                units: 273,
                nano: 970_000_000,
            }),
            bids: vec![
                ProtoBookLevel {
                    price: Some(Quotation {
                        units: 273,
                        nano: 970_000_000,
                    }),
                    quantity: 120,
                },
                ProtoBookLevel {
                    price: Some(Quotation {
                        units: 273,
                        nano: 960_000_000,
                    }),
                    quantity: 50,
                },
            ],
            asks: vec![ProtoBookLevel {
                price: Some(Quotation {
                    units: 273,
                    nano: 980_000_000,
                }),
                quantity: 80,
            }],
            limit_up: Some(Quotation {
                units: 300,
                nano: 0,
            }),
            limit_down: Some(Quotation {
                units: 250,
                nano: 0,
            }),
            last_price_ts: Some(Timestamp {
                seconds: 1_798_058_400,
                nanos: 0,
            }),
            ..Default::default()
        }
    }

    #[test]
    fn bbo_quote_has_no_orderbook_ladder_and_maps_decimals() {
        let quote = map_bbo_quote(&sample_raw(), "SBER", "TQBR");
        assert_eq!(quote.ticker, "SBER");
        assert_eq!(quote.venue, "MOEX");
        assert_eq!(quote.last.as_deref(), Some("273.97"));
        assert_eq!(quote.bid.as_deref(), Some("273.97"));
        assert_eq!(quote.ask.as_deref(), Some("273.98"));
        assert_eq!(quote.bid_qty.as_deref(), Some("120"));
        assert_eq!(quote.ask_qty.as_deref(), Some("80"));
        let json = serde_json::to_string(&quote).unwrap();
        assert!(!json.contains("\"bids\""));
        assert!(!json.contains("\"asks\""));
    }

    #[test]
    fn orderbook_snapshot_maps_levels_and_caps_depth_at_50() {
        let ob = map_orderbook_snapshot(&sample_raw(), "SBER", "TQBR", 100);
        assert_eq!(ob.depth, 50);
        assert_eq!(ob.bids.len(), 2);
        assert_eq!(ob.asks.len(), 1);
        assert_eq!(ob.bids[0].price, "273.97");
        assert_eq!(ob.bids[0].qty, "120");
        assert_eq!(ob.limit_up.as_deref(), Some("300"));
        assert_eq!(ob.limit_down.as_deref(), Some("250"));
    }

    fn level(units: i64, nano: i32) -> ProtoBookLevel {
        ProtoBookLevel {
            price: Some(Quotation { units, nano }),
            quantity: 1,
        }
    }

    fn prices(levels: &[OrderBookLevel]) -> Vec<&str> {
        levels.iter().map(|level| level.price.as_str()).collect()
    }

    #[test]
    fn snapshot_sorts_numerically_across_digit_boundary_before_the_cap() {
        let raw = GetOrderBookResponse {
            bids: vec![
                level(99, 980_000_000),
                level(100, 10_000_000),
                level(99, 990_000_000),
            ],
            asks: vec![
                level(101, 0),
                level(99, 995_000_000),
                level(100, 20_000_000),
            ],
            ..Default::default()
        };
        let book = map_orderbook_snapshot(&raw, "TEST", "TQBR", 2);
        assert_eq!(prices(&book.bids), ["100.01", "99.99"]);
        assert_eq!(prices(&book.asks), ["99.995", "100.02"]);
    }

    #[test]
    fn stream_frame_sorts_numerically_across_digit_boundary() {
        let raw = StreamOrderBook {
            ticker: "TEST".into(),
            depth: 10,
            bids: vec![level(9, 990_000_000), level(10, 10_000_000)],
            asks: vec![level(10, 30_000_000), level(9, 995_000_000)],
            ..Default::default()
        };
        let book = map_stream_orderbook(&raw);
        assert_eq!(prices(&book.bids), ["10.01", "9.99"]);
        assert_eq!(prices(&book.asks), ["9.995", "10.03"]);
    }
}
