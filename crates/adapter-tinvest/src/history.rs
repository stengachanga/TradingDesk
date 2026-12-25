//! Historic candles and share metadata. No order placement.

use std::time::{Duration, SystemTime};

use desk_core::{decimal_from_units_nano, venue_from_class_code};
use prost_types::Timestamp;
use serde::Serialize;
use tonic::Request;

use crate::api::instruments_service_client::InstrumentsServiceClient;
use crate::api::market_data_service_client::MarketDataServiceClient;
use crate::api::{
    CandleInterval, GetCandlesRequest, HistoricCandle, InstrumentIdType, InstrumentRequest,
    Quotation,
};
use crate::{sandbox_channel, InvestHeaders};

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CandleBar {
    pub time: i64,
    pub open: String,
    pub high: String,
    pub low: String,
    pub close: String,
    pub volume: String,
    pub is_complete: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareFacts {
    pub ticker: String,
    pub venue: String,
    pub name: String,
    pub lot: i32,
    pub price_step: String,
    /// Settlement currency, upper-case (e.g. `RUB`).
    pub currency: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IntervalError;

/// Proto `CandleInterval` values used by GetCandles. Unknown labels stay unknown.
pub fn candle_interval_code(label: &str) -> Result<i32, IntervalError> {
    let code = match label {
        "1m" => CandleInterval::CandleInterval1Min,
        "5m" => CandleInterval::CandleInterval5Min,
        "1h" => CandleInterval::Hour,
        "D" | "1d" => CandleInterval::Day,
        _ => return Err(IntervalError),
    };
    Ok(code as i32)
}

pub fn map_historic_candle(candle: &HistoricCandle) -> Option<CandleBar> {
    let time = candle.time.as_ref()?.seconds;
    Some(CandleBar {
        time,
        open: quote_text(candle.open.as_ref()?)?,
        high: quote_text(candle.high.as_ref()?)?,
        low: quote_text(candle.low.as_ref()?)?,
        close: quote_text(candle.close.as_ref()?)?,
        volume: candle.volume.to_string(),
        is_complete: candle.is_complete,
    })
}

fn quote_text(price: &Quotation) -> Option<String> {
    decimal_from_units_nano(price.units, price.nano)
        .ok()
        .map(|value| value.as_str().to_string())
}

pub fn sort_bars(bars: &mut [CandleBar]) {
    bars.sort_by_key(|bar| bar.time);
}

pub async fn load_candles(ticker: &str, interval: &str) -> Result<Vec<CandleBar>, String> {
    let code = candle_interval_code(interval).map_err(|_| "InvalidArgument".to_string())?;
    let token = crate::load_sandbox_token()?;
    let channel = sandbox_channel()
        .await
        .map_err(|err| format!("channel: {err}"))?;
    let mut market =
        MarketDataServiceClient::with_interceptor(channel, InvestHeaders::sandbox(token));
    let now = SystemTime::now();
    let lookback = lookback(interval);
    let from = now.checked_sub(lookback).unwrap_or(now);
    let response = market
        .get_candles(Request::new(GetCandlesRequest {
            instrument_id: Some(format!("{ticker}_TQBR")),
            interval: code,
            from: Some(Timestamp::from(from)),
            to: Some(Timestamp::from(now)),
            limit: Some(300),
            ..GetCandlesRequest::default()
        }))
        .await
        .map_err(|status| format!("candles {}", status.code()))?
        .into_inner();
    let mut bars = response
        .candles
        .iter()
        .filter_map(map_historic_candle)
        .collect::<Vec<_>>();
    sort_bars(&mut bars);
    Ok(bars)
}

fn lookback(interval: &str) -> Duration {
    match interval {
        "1m" => Duration::from_secs(300 * 60),
        "5m" => Duration::from_secs(300 * 5 * 60),
        "1h" => Duration::from_secs(300 * 60 * 60),
        _ => Duration::from_secs(400 * 24 * 60 * 60),
    }
}

pub async fn load_share(ticker: &str) -> Result<ShareFacts, String> {
    let token = crate::load_sandbox_token()?;
    let channel = sandbox_channel()
        .await
        .map_err(|err| format!("channel: {err}"))?;
    let mut instruments =
        InstrumentsServiceClient::with_interceptor(channel, InvestHeaders::sandbox(token));
    let response = instruments
        .share_by(Request::new(InstrumentRequest {
            id_type: InstrumentIdType::Ticker as i32,
            class_code: Some("TQBR".into()),
            id: ticker.to_string(),
        }))
        .await
        .map_err(|status| format!("share {}", status.code()))?
        .into_inner();
    let share = response
        .instrument
        .ok_or_else(|| "share missing".to_string())?;
    let step = share
        .min_price_increment
        .as_ref()
        .and_then(|price| decimal_from_units_nano(price.units, price.nano).ok())
        .ok_or_else(|| "price step missing".to_string())?;
    Ok(ShareFacts {
        ticker: share.ticker,
        venue: venue_from_class_code(&share.class_code),
        name: share.name,
        lot: share.lot,
        price_step: step.as_str().to_string(),
        currency: share.currency.to_ascii_uppercase(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intervals_match_the_proto_enum() {
        assert_eq!(
            candle_interval_code("1m").unwrap(),
            CandleInterval::CandleInterval1Min as i32
        );
        assert_eq!(
            candle_interval_code("5m").unwrap(),
            CandleInterval::CandleInterval5Min as i32
        );
        assert_eq!(
            candle_interval_code("1h").unwrap(),
            CandleInterval::Hour as i32
        );
        assert_eq!(
            candle_interval_code("D").unwrap(),
            CandleInterval::Day as i32
        );
        assert!(candle_interval_code("2h").is_err());
    }

    #[test]
    fn historic_candle_becomes_decimal_strings() {
        let candle = HistoricCandle {
            open: Some(Quotation {
                units: 273,
                nano: 970_000_000,
            }),
            high: Some(Quotation {
                units: 274,
                nano: 0,
            }),
            low: Some(Quotation {
                units: 273,
                nano: 500_000_000,
            }),
            close: Some(Quotation {
                units: 273,
                nano: 980_000_000,
            }),
            volume: 12,
            time: Some(Timestamp {
                seconds: 1_700_000_000,
                nanos: 0,
            }),
            is_complete: true,
            ..HistoricCandle::default()
        };
        let bar = map_historic_candle(&candle).unwrap();
        assert_eq!(bar.open, "273.97");
        assert_eq!(bar.high, "274");
        assert_eq!(bar.close, "273.98");
        assert_eq!(bar.time, 1_700_000_000);
        assert!(bar.is_complete);
    }

    #[test]
    fn bars_sort_by_time() {
        let mut bars = vec![bar_at(20), bar_at(10)];
        sort_bars(&mut bars);
        assert_eq!(bars[0].time, 10);
    }

    fn bar_at(time: i64) -> CandleBar {
        CandleBar {
            time,
            open: "1".into(),
            high: "1".into(),
            low: "1".into(),
            close: "1".into(),
            volume: "1".into(),
            is_complete: true,
        }
    }
}
