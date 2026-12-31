use desk_core::{
    ApiError, Candle, CandleInterval, Instrument, OrderBookSnapshot, OrderStatus, Quote, Side,
};

#[cfg(windows)]
use crate::status::map_order_status;

#[derive(Clone, Debug)]
pub struct QuikOrder {
    pub order_id: String,
    pub account: String,
    pub ticker: String,
    pub venue: String,
    pub class_code: String,
    pub side: Side,
    pub qty_lots: i64,
    pub balance: i64,
    pub price: Option<String>,
    pub status: OrderStatus,
    pub trans_id: u32,
}

impl QuikOrder {
    pub fn filled_qty_lots(&self) -> i64 {
        (self.qty_lots - self.balance).max(0)
    }
}

#[cfg(windows)]
pub fn order_from_callback(
    number: u64,
    class_code: &str,
    sec_code: &str,
    price: f64,
    balance: i64,
    qty: i64,
    is_sell: bool,
    n_status: i32,
    account: &str,
    trans_id: u32,
) -> QuikOrder {
    let (ticker, venue) = crate::mapping::ticker_venue(sec_code, class_code);
    QuikOrder {
        order_id: number.to_string(),
        account: account.to_string(),
        ticker,
        venue,
        class_code: class_code.to_string(),
        side: if is_sell { Side::Sell } else { Side::Buy },
        qty_lots: qty,
        balance,
        price: Some(trim_float(price)),
        status: map_order_status(n_status, qty, balance),
        trans_id,
    }
}

#[cfg(windows)]
fn trim_float(value: f64) -> String {
    let text = format!("{value:.8}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// Cash valuation and positions `(ticker, venue, qty)`.
pub type QuikPortfolio = (String, Vec<(String, String, String)>);

pub trait QuikTransport: Send {
    fn instruments(&mut self) -> Result<Vec<Instrument>, ApiError>;
    fn quote(&mut self, ticker: &str, class_code: &str) -> Result<Quote, ApiError>;
    fn orderbook(
        &mut self,
        ticker: &str,
        class_code: &str,
        depth: i32,
    ) -> Result<OrderBookSnapshot, ApiError>;
    fn candles(
        &mut self,
        ticker: &str,
        class_code: &str,
        interval: CandleInterval,
    ) -> Result<Vec<Candle>, ApiError>;
    fn accounts(&mut self) -> Result<Vec<String>, ApiError>;
    fn portfolio(&mut self, account: &str) -> Result<QuikPortfolio, ApiError>;
    fn orders(&mut self, account: &str) -> Result<Vec<QuikOrder>, ApiError>;
    fn place(
        &mut self,
        account: &str,
        class_code: &str,
        ticker: &str,
        side: Side,
        qty_lots: u32,
        price: &str,
    ) -> Result<String, ApiError>;
    fn cancel(&mut self, order_id: &str) -> Result<(), ApiError>;
}
