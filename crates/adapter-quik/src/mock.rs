//! In-process QUIK used by tests. No DLL and no running terminal.

use desk_core::{
    ApiError, Candle, CandleInterval, DecimalString, ErrorCode, Instrument, InstrumentKind,
    OrderBookLevel, OrderBookSnapshot, OrderStatus, QtyUnit, Quote, Side, TradingStatus,
};

use crate::mapping::ticker_venue;
use crate::status::map_order_status;
use crate::transport::{QuikOrder, QuikTransport};

pub struct MockQuik {
    next_order: u64,
    next_trans: u32,
    orders: Vec<QuikOrder>,
}

impl MockQuik {
    pub fn new() -> Self {
        Self {
            next_order: 5_000,
            next_trans: 1,
            orders: Vec::new(),
        }
    }

    fn instrument(seccode: &str, class_code: &str, name: &str) -> Instrument {
        let (ticker, venue) = ticker_venue(seccode, class_code);
        Instrument {
            ticker: ticker.clone(),
            venue,
            name: name.into(),
            isin: None,
            figi: None,
            broker_instrument_id: Some(format!("{ticker}@{class_code}")),
            class_code: Some(class_code.into()),
            kind: InstrumentKind::Share,
            currency: "RUB".into(),
            lot: 1,
            price_step: DecimalString::parse("0.01").ok(),
            trading_status: TradingStatus::Unknown,
            api_trade_available: true,
            for_qual_investor: false,
            exchange: None,
            first_candle_at: None,
        }
    }
}

impl Default for MockQuik {
    fn default() -> Self {
        Self::new()
    }
}

impl QuikTransport for MockQuik {
    fn instruments(&mut self) -> Result<Vec<Instrument>, ApiError> {
        Ok(vec![
            Self::instrument("SBER", "TQBR", "Сбербанк"),
            Self::instrument("SBER", "SMAL", "Сбербанк SMAL"),
        ])
    }

    fn quote(&mut self, ticker: &str, class_code: &str) -> Result<Quote, ApiError> {
        let (ticker, venue) = ticker_venue(ticker, class_code);
        Ok(Quote {
            ticker,
            venue,
            last: DecimalString::parse("274.55").ok(),
            bid: DecimalString::parse("274.50").ok(),
            ask: DecimalString::parse("274.60").ok(),
            trading_status: TradingStatus::Unknown,
            qty_unit: QtyUnit::Lot,
            as_of: "1970-01-01T00:00:00Z".into(),
        })
    }

    fn orderbook(
        &mut self,
        ticker: &str,
        class_code: &str,
        depth: i32,
    ) -> Result<OrderBookSnapshot, ApiError> {
        let (ticker, venue) = ticker_venue(ticker, class_code);
        Ok(OrderBookSnapshot {
            ticker,
            venue,
            depth,
            bids: vec![OrderBookLevel {
                price: "274.50".into(),
                qty: "10".into(),
            }],
            asks: vec![OrderBookLevel {
                price: "274.60".into(),
                qty: "8".into(),
            }],
        })
    }

    fn candles(
        &mut self,
        ticker: &str,
        class_code: &str,
        interval: CandleInterval,
    ) -> Result<Vec<Candle>, ApiError> {
        let (ticker, venue) = ticker_venue(ticker, class_code);
        let close = if interval == CandleInterval::M1 {
            "270.10"
        } else {
            "274.55"
        };
        Ok(vec![Candle {
            ticker,
            venue,
            interval,
            open: DecimalString::parse("274.00").unwrap(),
            high: DecimalString::parse("275.00").unwrap(),
            low: DecimalString::parse("273.50").unwrap(),
            close: DecimalString::parse(close).unwrap(),
            volume: DecimalString::parse("1000").unwrap(),
            time: "2026-12-31T10:00:00Z".into(),
            is_complete: true,
        }])
    }

    fn accounts(&mut self) -> Result<Vec<String>, ApiError> {
        Ok(vec!["L01-00000F00".into()])
    }

    fn portfolio(
        &mut self,
        account: &str,
    ) -> Result<(String, Vec<(String, String, String)>), ApiError> {
        if account != "L01-00000F00" {
            return Err(ApiError::new(ErrorCode::NotFound, "Счёт QUIK не найден."));
        }
        Ok((
            "100000.00".into(),
            vec![("SBER".into(), "MOEX".into(), "2".into())],
        ))
    }

    fn orders(&mut self, account: &str) -> Result<Vec<QuikOrder>, ApiError> {
        Ok(self
            .orders
            .iter()
            .filter(|order| order.account == account)
            .cloned()
            .collect())
    }

    fn place(
        &mut self,
        account: &str,
        class_code: &str,
        ticker: &str,
        side: Side,
        qty_lots: u32,
        price: &str,
    ) -> Result<String, ApiError> {
        self.next_trans += 1;
        self.next_order += 1;
        let (ticker, venue) = ticker_venue(ticker, class_code);
        let order_id = self.next_order.to_string();
        self.orders.push(QuikOrder {
            order_id: order_id.clone(),
            account: account.into(),
            ticker,
            venue,
            class_code: class_code.into(),
            side,
            qty_lots: i64::from(qty_lots),
            balance: i64::from(qty_lots),
            price: Some(price.into()),
            status: map_order_status(1, i64::from(qty_lots), i64::from(qty_lots)),
            trans_id: self.next_trans,
        });
        let _ = self.next_trans;
        Ok(order_id)
    }

    fn cancel(&mut self, order_id: &str) -> Result<(), ApiError> {
        let Some(order) = self
            .orders
            .iter_mut()
            .find(|order| order.order_id == order_id)
        else {
            return Err(ApiError::new(
                ErrorCode::NotFound,
                "Заявка QUIK не найдена.",
            ));
        };
        order.status = OrderStatus::Cancelled;
        Ok(())
    }
}
