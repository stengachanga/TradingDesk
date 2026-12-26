//! Read path for the sandbox: accounts, instrument search, last price, candles.
//!
//! The token is read from the environment or a gitignored `.env`. It is never
//! written to logs.

use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use desk_core::{decimal_from_units_nano, venue_from_class_code, DecimalString};
use prost_types::Timestamp;
use tonic::Request;

use crate::api::instruments_service_client::InstrumentsServiceClient;
use crate::api::market_data_service_client::MarketDataServiceClient;
use crate::api::sandbox_service_client::SandboxServiceClient;
use crate::api::{
    CandleInterval, FindInstrumentRequest, GetAccountsRequest, GetCandlesRequest,
    GetLastPricesRequest, MoneyValue, OpenSandboxAccountRequest, SandboxPayInRequest,
};
use crate::{sandbox_channel, InvestHeaders};

const TOKEN_KEY: &str = "TINVEST_SANDBOX_TOKEN";
const LIVE_KEY: &str = "TINVEST_SANDBOX_LIVE";

tokio::task_local! {
    static SANDBOX_TOKEN_OVERRIDE: String;
}

/// Run `fut` with the sandbox token of one connection (V2-3 multi-connection routing).
/// Calls to [`load_sandbox_token`] inside `fut` (same task) use this token.
pub async fn with_sandbox_token<F>(token: String, fut: F) -> F::Output
where
    F: std::future::Future,
{
    SANDBOX_TOKEN_OVERRIDE.scope(token, fut).await
}

/// Load the sandbox token from the process environment or a `.env` file walked
/// up from this crate. Returns only whether it was found when logging.
pub fn load_sandbox_token() -> Result<String, String> {
    if let Ok(value) = SANDBOX_TOKEN_OVERRIDE.try_with(|token| token.clone()) {
        let value = value.trim().to_string();
        if !value.is_empty() {
            return Ok(value);
        }
        return Err("token of this connection is empty".to_string());
    }
    if let Ok(value) = std::env::var(TOKEN_KEY) {
        let value = value.trim().to_string();
        if !value.is_empty() {
            return Ok(value);
        }
    }
    let mut dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    for _ in 0..5 {
        let path = dir.join(".env");
        if let Ok(text) = std::fs::read_to_string(&path) {
            for line in text.lines() {
                let line = line.trim();
                if line.starts_with('#') || line.is_empty() {
                    continue;
                }
                if let Some(value) = line.strip_prefix(&format!("{TOKEN_KEY}=")) {
                    let value = value
                        .trim()
                        .trim_matches('"')
                        .trim_matches('\'')
                        .to_string();
                    if !value.is_empty() {
                        return Ok(value);
                    }
                }
            }
        }
        if !dir.pop() {
            break;
        }
    }
    Err(format!(
        "{TOKEN_KEY} is empty. Put it in a gitignored .env file."
    ))
}

/// Explicit sandbox opt-in. Absent or any value other than `1` stays off.
/// Production is never enabled by this flag.
pub fn sandbox_live_opt_in() -> bool {
    if std::env::var(LIVE_KEY).ok().as_deref() == Some("1") {
        return true;
    }
    let mut dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    for _ in 0..5 {
        let path = dir.join(".env");
        if let Ok(text) = std::fs::read_to_string(&path) {
            for line in text.lines() {
                let line = line.trim();
                if line.starts_with('#') || line.is_empty() {
                    continue;
                }
                if let Some(value) = line.strip_prefix(&format!("{LIVE_KEY}=")) {
                    return value.trim().trim_matches('"') == "1";
                }
            }
        }
        if !dir.pop() {
            break;
        }
    }
    false
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundInstrument {
    pub ticker: String,
    pub venue: String,
    pub class_code: String,
    pub name: String,
    pub lot: i32,
    pub instrument_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LastTrade {
    pub ticker: String,
    pub venue: String,
    pub price: DecimalString,
}

#[derive(Clone, Debug)]
pub struct SandboxSnapshot {
    pub account_count: usize,
    pub opened_account: bool,
    pub sber: Option<FoundInstrument>,
    pub last: Option<LastTrade>,
    pub daily_candles: usize,
}

pub async fn sandbox_snapshot() -> Result<SandboxSnapshot, String> {
    let token = load_sandbox_token()?;
    let channel = sandbox_channel()
        .await
        .map_err(|err| format!("sandbox channel: {err}"))?;
    let headers = InvestHeaders::sandbox(token);

    let mut sandbox = SandboxServiceClient::with_interceptor(channel.clone(), headers.clone());
    let accounts = sandbox
        .get_sandbox_accounts(Request::new(GetAccountsRequest::default()))
        .await
        .map_err(status_line)?
        .into_inner();
    let mut account_count = accounts.accounts.len();
    let mut opened_account = false;
    if account_count == 0 {
        let opened = sandbox
            .open_sandbox_account(Request::new(OpenSandboxAccountRequest {
                name: Some("Desk Terminal".into()),
            }))
            .await
            .map_err(status_line)?
            .into_inner();
        sandbox
            .sandbox_pay_in(Request::new(SandboxPayInRequest {
                account_id: opened.account_id,
                amount: Some(MoneyValue {
                    currency: "rub".into(),
                    units: 100_000,
                    nano: 0,
                }),
            }))
            .await
            .map_err(status_line)?;
        account_count = 1;
        opened_account = true;
    }

    let mut instruments =
        InstrumentsServiceClient::with_interceptor(channel.clone(), headers.clone());
    let found = instruments
        .find_instrument(Request::new(FindInstrumentRequest {
            query: "SBER".into(),
            ..FindInstrumentRequest::default()
        }))
        .await
        .map_err(status_line)?
        .into_inner();
    let sber = found
        .instruments
        .into_iter()
        .find(|item| item.ticker == "SBER" && item.class_code == "TQBR");
    let sber = sber.map(|item| FoundInstrument {
        ticker: item.ticker,
        venue: venue_from_class_code(&item.class_code),
        class_code: item.class_code,
        name: item.name,
        lot: item.lot,
        instrument_id: item.uid,
    });

    let mut last = None;
    let mut daily_candles = 0;
    if let Some(share) = &sber {
        let instrument_key = format!("{}_{}", share.ticker, share.class_code);
        let mut market = MarketDataServiceClient::with_interceptor(channel, headers);
        let prices = market
            .get_last_prices(Request::new(GetLastPricesRequest {
                instrument_id: vec![instrument_key.clone()],
                ..GetLastPricesRequest::default()
            }))
            .await
            .map_err(status_line)?
            .into_inner();
        if let Some(price) = prices.last_prices.first().and_then(|row| row.price.clone()) {
            if let Ok(decimal) = decimal_from_units_nano(price.units, price.nano) {
                last = Some(LastTrade {
                    ticker: share.ticker.clone(),
                    venue: share.venue.clone(),
                    price: decimal,
                });
            }
        }
        let now = SystemTime::now();
        let from = now
            .checked_sub(Duration::from_secs(14 * 24 * 60 * 60))
            .unwrap_or(now);
        let candles = market
            .get_candles(Request::new(GetCandlesRequest {
                from: Some(Timestamp::from(from)),
                to: Some(Timestamp::from(now)),
                interval: CandleInterval::Day as i32,
                instrument_id: Some(instrument_key),
                limit: Some(10),
                ..GetCandlesRequest::default()
            }))
            .await
            .map_err(status_line)?
            .into_inner();
        daily_candles = candles.candles.len();
    }

    Ok(SandboxSnapshot {
        account_count,
        opened_account,
        sber,
        last,
        daily_candles,
    })
}

fn status_line(status: tonic::Status) -> String {
    format!(
        "broker {}: {}",
        status.code(),
        scrub(status.message().to_string())
    )
}

fn scrub(message: String) -> String {
    let mut out = String::new();
    for word in message.split_whitespace() {
        if word.len() > 40 {
            out.push_str("[redacted] ");
        } else {
            out.push_str(word);
            out.push(' ');
        }
    }
    out.trim().to_string()
}
