//! One sandbox market-data stream for the sample board.
//!
//! Last trade and a depth-1 exchange book share the connection. The book is
//! reduced to bid and ask. Levels are not kept for a ladder.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use desk_core::{decimal_from_units_nano, venue_from_class_code};
use serde::Serialize;
use tokio::sync::{broadcast, RwLock};
use tonic::Request;

use crate::api::instruments_service_client::InstrumentsServiceClient;
use crate::api::market_data_response::Payload;
use crate::api::market_data_stream_service_client::MarketDataStreamServiceClient;
use crate::api::{
    FindInstrumentRequest, LastPriceInstrument, MarketDataServerSideStreamRequest,
    OrderBookInstrument, OrderBookType, SubscribeLastPriceRequest, SubscribeOrderBookRequest,
    SubscribeTradesRequest, SubscriptionAction, TradeInstrument, TradeSourceType,
};
use crate::bbo::best_bbo;
use crate::market::{map_stream_orderbook, map_stream_trade, OrderBookSnapshot, TapePrint};
use crate::{sandbox_channel, InvestHeaders};

/// Depth for the exchange book on the shared stream (BBO still uses top of book only).
pub const STREAM_ORDERBOOK_DEPTH: i32 = 10;

#[derive(Clone, Debug)]
pub enum MarketStreamEvent {
    Orderbook(OrderBookSnapshot),
    Trade(TapePrint),
}

/// Tickers on the MOEX main share board that the preview watches.
pub const WATCH: &[(&str, &str)] = &[
    ("SBER", "Sberbank"),
    ("GAZP", "Gazprom"),
    ("LKOH", "Lukoil"),
    ("GMKN", "Nornickel"),
    ("YDEX", "Yandex"),
    ("T", "T-Technologies"),
];

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveQuote {
    pub ticker: String,
    pub venue: String,
    pub name: String,
    pub bid: Option<String>,
    pub ask: Option<String>,
    pub last: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuoteBoard {
    pub connected: bool,
    pub error: Option<String>,
    pub items: Vec<LiveQuote>,
}

pub type BoardHandle = Arc<RwLock<BTreeMap<String, LiveQuote>>>;

pub fn snapshot(
    board: &BTreeMap<String, LiveQuote>,
    connected: bool,
    error: Option<String>,
) -> QuoteBoard {
    QuoteBoard {
        connected,
        error,
        items: board.values().cloned().collect(),
    }
}

/// Resolve `TQBR` listings and keep one stream open until it ends.
pub async fn run_quote_stream(
    board: BoardHandle,
    notify: broadcast::Sender<()>,
    market: Option<broadcast::Sender<MarketStreamEvent>>,
) {
    loop {
        if let Err(err) = connect_once(&board, &notify, market.as_ref()).await {
            eprintln!("quote stream: {err}");
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    }
}

#[allow(deprecated)]
async fn connect_once(
    board: &BoardHandle,
    notify: &broadcast::Sender<()>,
    market_tx: Option<&broadcast::Sender<MarketStreamEvent>>,
) -> Result<(), String> {
    let token = crate::load_sandbox_token()?;
    let channel = sandbox_channel()
        .await
        .map_err(|err| format!("channel: {err:?}"))?;
    let headers = InvestHeaders::sandbox(token);
    let mut instruments =
        InstrumentsServiceClient::with_interceptor(channel.clone(), headers.clone());

    let mut books = Vec::new();
    let mut prices = Vec::new();
    let mut trades = Vec::new();
    for (ticker, fallback_name) in WATCH {
        let mut name = (*fallback_name).to_string();
        if ticker.len() > 1 {
            if let Ok(found) = instruments
                .find_instrument(Request::new(FindInstrumentRequest {
                    query: (*ticker).to_string(),
                    ..FindInstrumentRequest::default()
                }))
                .await
            {
                if let Some(hit) = found
                    .into_inner()
                    .instruments
                    .into_iter()
                    .find(|item| item.ticker == *ticker && item.class_code == "TQBR")
                {
                    if !hit.name.is_empty() {
                        name = hit.name;
                    }
                }
            }
        }
        let key = format!("{ticker}_TQBR");
        {
            let mut guard = board.write().await;
            guard.entry((*ticker).to_string()).or_insert(LiveQuote {
                ticker: (*ticker).to_string(),
                venue: venue_from_class_code("TQBR"),
                name,
                bid: None,
                ask: None,
                last: None,
            });
        }
        books.push(OrderBookInstrument {
            figi: String::new(),
            depth: STREAM_ORDERBOOK_DEPTH,
            instrument_id: key.clone(),
            order_book_type: OrderBookType::OrderbookTypeExchange as i32,
        });
        prices.push(LastPriceInstrument {
            figi: String::new(),
            instrument_id: key.clone(),
        });
        trades.push(TradeInstrument {
            figi: String::new(),
            instrument_id: key,
        });
    }
    if books.is_empty() {
        return Err("no TQBR instruments found".into());
    }

    let request = MarketDataServerSideStreamRequest {
        subscribe_order_book_request: Some(SubscribeOrderBookRequest {
            subscription_action: SubscriptionAction::Subscribe as i32,
            instruments: books,
        }),
        subscribe_last_price_request: Some(SubscribeLastPriceRequest {
            subscription_action: SubscriptionAction::Subscribe as i32,
            instruments: prices,
        }),
        subscribe_trades_request: Some(SubscribeTradesRequest {
            subscription_action: SubscriptionAction::Subscribe as i32,
            instruments: trades,
            trade_source: TradeSourceType::TradeSourceExchange as i32,
            with_open_interest: false,
        }),
        ..MarketDataServerSideStreamRequest::default()
    };
    let mut market = MarketDataStreamServiceClient::with_interceptor(channel, headers);
    let mut inbound = market
        .market_data_server_side_stream(Request::new(request))
        .await
        .map_err(|status| format!("stream open: {}", status.code()))?
        .into_inner();

    while let Some(message) = inbound
        .message()
        .await
        .map_err(|status| format!("stream read: {}", status.code()))?
    {
        let Some(payload) = message.payload else {
            continue;
        };
        let mut changed = false;
        match payload {
            Payload::LastPrice(price) => {
                if let Some(quotation) = price.price {
                    if let Ok(decimal) = decimal_from_units_nano(quotation.units, quotation.nano) {
                        let mut guard = board.write().await;
                        if let Some(row) = guard.get_mut(&price.ticker) {
                            row.last = Some(decimal.as_str().to_string());
                            changed = true;
                        }
                    }
                }
            }
            Payload::Orderbook(book) => {
                let bids: Vec<(i64, i32)> = book
                    .bids
                    .iter()
                    .filter_map(|level| level.price.as_ref().map(|p| (p.units, p.nano)))
                    .collect();
                let asks: Vec<(i64, i32)> = book
                    .asks
                    .iter()
                    .filter_map(|level| level.price.as_ref().map(|p| (p.units, p.nano)))
                    .collect();
                let (bid, ask) = best_bbo(&bids, &asks);
                let mut guard = board.write().await;
                if let Some(row) = guard.get_mut(&book.ticker) {
                    if let Some(bid) = bid {
                        row.bid = Some(bid.as_str().to_string());
                    }
                    if let Some(ask) = ask {
                        row.ask = Some(ask.as_str().to_string());
                    }
                    changed = true;
                }
                if let Some(tx) = market_tx {
                    let snapshot = map_stream_orderbook(&book);
                    let _ = tx.send(MarketStreamEvent::Orderbook(snapshot));
                }
            }
            Payload::Trade(trade) => {
                if let (Some(tx), Some(print)) = (market_tx, map_stream_trade(&trade)) {
                    let _ = tx.send(MarketStreamEvent::Trade(print));
                }
            }
            Payload::SubscribeLastPriceResponse(status) => {
                for row in status.last_price_subscriptions {
                    if row.subscription_status != 1 {
                        eprintln!(
                            "last-price subscribe {} status {}",
                            row.ticker, row.subscription_status
                        );
                    }
                }
            }
            Payload::SubscribeOrderBookResponse(status) => {
                for row in status.order_book_subscriptions {
                    if row.subscription_status != 1 {
                        eprintln!(
                            "book subscribe {} depth {} status {}",
                            row.ticker, row.depth, row.subscription_status
                        );
                    }
                }
            }
            Payload::SubscribeTradesResponse(status) => {
                for row in status.trade_subscriptions {
                    if row.subscription_status != 1 {
                        eprintln!(
                            "trades subscribe {} status {}",
                            row.ticker, row.subscription_status
                        );
                    }
                }
            }
            _ => {}
        }
        if changed {
            let _ = notify.send(());
        }
    }
    Err("stream closed".into())
}
