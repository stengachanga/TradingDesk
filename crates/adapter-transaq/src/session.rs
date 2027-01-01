//! One TRANSAQ session: connect, cache catalog/quotes/orders, issue commands.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use desk_core::{
    ApiError, Candle, CandleInterval, DecimalString, ErrorCode, Instrument, OrderBookLevel,
    OrderBookSnapshot, OrderStatus, QtyUnit, Quote, Side, TradingStatus,
};

use crate::mapping::{board_for_venue, kind_from_sectype, require_ticker, ticker_venue};
use crate::transport::TransaqTransport;
use crate::xml::{attr, command_result_ok, element, elements, escape, tag_text};

const WAIT: Duration = Duration::from_millis(800);

/// Cash valuation and positions `(ticker, venue, qty)` of one TRANSAQ client.
pub type TransaqPortfolio = (String, Vec<(String, String, String)>);

#[derive(Clone, Debug)]
pub struct ConnectParams {
    pub login: String,
    pub password: String,
    pub host: String,
    pub port: u16,
}

#[derive(Clone, Debug)]
struct CachedSecurity {
    instrument: Instrument,
    board: String,
}

#[derive(Clone, Debug)]
pub struct CachedOrder {
    pub order_id: String,
    pub client: String,
    pub ticker: String,
    pub venue: String,
    pub side: Side,
    pub qty_lots: i64,
    pub filled_qty_lots: i64,
    pub price: Option<String>,
    pub status: OrderStatus,
}

#[derive(Default)]
struct Cache {
    securities: Vec<CachedSecurity>,
    clients: Vec<String>,
    quotations: BTreeMap<(String, String), QuoteBits>,
    books: BTreeMap<(String, String), OrderBookSnapshot>,
    candles: BTreeMap<(String, String, i32), Vec<Candle>>,
    orders: BTreeMap<String, CachedOrder>,
    /// Exchange `orderno` → connector `transactionid` used by `cancelorder`.
    orderno_to_transaction: BTreeMap<String, String>,
    money: BTreeMap<String, String>,
    positions: Vec<(String, String, String, String)>,
}

#[derive(Clone, Debug, Default)]
struct QuoteBits {
    last: Option<String>,
    bid: Option<String>,
    ask: Option<String>,
}

pub struct TransaqSession {
    transport: Box<dyn TransaqTransport>,
    cache: Cache,
    connected: bool,
}

impl TransaqSession {
    pub fn new(transport: Box<dyn TransaqTransport>) -> Self {
        Self {
            transport,
            cache: Cache::default(),
            connected: false,
        }
    }

    pub fn connect(&mut self, params: &ConnectParams) -> Result<(), ApiError> {
        let xml = format!(
            "<command id=\"connect\"><login>{}</login><password>{}</password><host>{}</host><port>{}</port><rqdelay>100</rqdelay><session_timeout>60</session_timeout><request_timeout>20</request_timeout></command>",
            escape(&params.login),
            escape(&params.password),
            escape(&params.host),
            params.port
        );
        let reply = self.transport.send_command(&xml)?;
        command_result_ok(&reply).map_err(|message| {
            ApiError::new(ErrorCode::Unauthenticated, message).with_detail("operation", "connect")
        })?;
        self.drain();
        self.wait_until(
            "connect",
            "TRANSAQ не прислал каталог инструментов и счетов.",
            |cache| !cache.securities.is_empty() && !cache.clients.is_empty(),
        )?;
        self.connected = true;
        Ok(())
    }

    fn drain(&mut self) {
        for event in self.transport.poll_events() {
            ingest(&mut self.cache, &event);
        }
    }

    fn wait_until(
        &mut self,
        operation: &str,
        message: &str,
        ready: impl Fn(&Cache) -> bool,
    ) -> Result<(), ApiError> {
        let start = Instant::now();
        loop {
            self.drain();
            if ready(&self.cache) {
                return Ok(());
            }
            if start.elapsed() > WAIT {
                return Err(ApiError::new(ErrorCode::Unavailable, message)
                    .with_detail("operation", operation)
                    .with_detail("brokerId", "transaq"));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn ensure(&mut self) -> Result<(), ApiError> {
        if self.connected {
            self.drain();
            Ok(())
        } else {
            Err(ApiError::new(
                ErrorCode::Unavailable,
                "Сессия TRANSAQ не открыта.",
            ))
        }
    }

    pub fn clients(&mut self) -> Result<Vec<String>, ApiError> {
        self.ensure()?;
        Ok(self.cache.clients.clone())
    }

    pub fn find(&mut self, query: &str, limit: usize) -> Result<Vec<Instrument>, ApiError> {
        self.ensure()?;
        let q = query.trim().to_ascii_lowercase();
        let mut items: Vec<Instrument> = self
            .cache
            .securities
            .iter()
            .filter(|row| {
                q.is_empty()
                    || row.instrument.ticker.to_ascii_lowercase().contains(&q)
                    || row.instrument.name.to_ascii_lowercase().contains(&q)
            })
            .map(|row| row.instrument.clone())
            .collect();
        items.truncate(limit.max(1));
        Ok(items)
    }

    pub fn resolve(
        &mut self,
        ticker: &str,
        venue: Option<&str>,
    ) -> Result<(Instrument, String), ApiError> {
        self.ensure()?;
        let ticker = require_ticker(ticker)?;
        let board = board_for_venue(venue);
        let matches: Vec<&CachedSecurity> = self
            .cache
            .securities
            .iter()
            .filter(|row| row.instrument.ticker == ticker)
            .filter(|row| match (&board, venue) {
                (Some(board), _) => {
                    row.board.eq_ignore_ascii_case(board)
                        || row
                            .instrument
                            .venue
                            .eq_ignore_ascii_case(venue.unwrap_or(""))
                }
                (None, Some(v)) if !v.trim().is_empty() => {
                    row.instrument.venue.eq_ignore_ascii_case(v.trim())
                }
                _ => true,
            })
            .collect();
        match matches.as_slice() {
            [] => Err(
                ApiError::new(ErrorCode::NotFound, "Инструмент TRANSAQ не найден.")
                    .with_detail("ticker", ticker)
                    .with_detail("venue", venue.unwrap_or("")),
            ),
            [one] => Ok((one.instrument.clone(), one.board.clone())),
            many => {
                if venue.map(str::trim).filter(|v| !v.is_empty()).is_none() {
                    if let Some(moex) = many.iter().find(|row| row.instrument.venue == "MOEX") {
                        return Ok((moex.instrument.clone(), moex.board.clone()));
                    }
                }
                Err(ApiError::new(
                    ErrorCode::InvalidArgument,
                    "Тикер есть на нескольких площадках TRANSAQ. Укажите venue.",
                )
                .with_detail("ticker", ticker))
            }
        }
    }

    pub fn quote(&mut self, ticker: &str, venue: Option<&str>) -> Result<Quote, ApiError> {
        let (instrument, board) = self.resolve(ticker, venue)?;
        self.transport.send_command(&format!(
            "<command id=\"subscribe\"><quotations><security><board>{}</board><seccode>{}</seccode></security></quotations></command>",
            escape(&board),
            escape(&instrument.ticker)
        ))?;
        self.wait_until(
            "get_quote",
            "TRANSAQ не прислал котировку.",
            |cache| {
                cache
                    .quotations
                    .contains_key(&(instrument.ticker.clone(), instrument.venue.clone()))
            },
        )?;
        let bits = self
            .cache
            .quotations
            .get(&(instrument.ticker.clone(), instrument.venue.clone()))
            .cloned()
            .ok_or_else(|| {
                ApiError::new(ErrorCode::Unavailable, "TRANSAQ не прислал котировку.")
                    .with_detail("operation", "get_quote")
            })?;
        Ok(Quote {
            ticker: instrument.ticker,
            venue: instrument.venue,
            last: parse_dec(bits.last.as_deref()),
            bid: parse_dec(bits.bid.as_deref()),
            ask: parse_dec(bits.ask.as_deref()),
            trading_status: TradingStatus::Unknown,
            qty_unit: QtyUnit::Lot,
            as_of: now_iso(),
        })
    }

    pub fn orderbook(
        &mut self,
        ticker: &str,
        venue: Option<&str>,
        depth: i32,
    ) -> Result<OrderBookSnapshot, ApiError> {
        let (instrument, board) = self.resolve(ticker, venue)?;
        self.transport.send_command(&format!(
            "<command id=\"subscribe\"><quotes><security><board>{}</board><seccode>{}</seccode></security></quotes></command>",
            escape(&board),
            escape(&instrument.ticker)
        ))?;
        self.wait_until(
            "get_orderbook",
            "TRANSAQ не прислал стакан.",
            |cache| {
                cache
                    .books
                    .contains_key(&(instrument.ticker.clone(), instrument.venue.clone()))
            },
        )?;
        let mut book = self
            .cache
            .books
            .get(&(instrument.ticker.clone(), instrument.venue.clone()))
            .cloned()
            .ok_or_else(|| {
                ApiError::new(ErrorCode::Unavailable, "TRANSAQ не прислал стакан.")
                    .with_detail("operation", "get_orderbook")
            })?;
        let depth = depth.clamp(1, 50) as usize;
        book.depth = depth as i32;
        book.bids.truncate(depth);
        book.asks.truncate(depth);
        Ok(book)
    }

    pub fn candles(
        &mut self,
        ticker: &str,
        venue: Option<&str>,
        interval: CandleInterval,
    ) -> Result<Vec<Candle>, ApiError> {
        let (instrument, board) = self.resolve(ticker, venue)?;
        let period = period_id(interval);
        let key = (instrument.ticker.clone(), instrument.venue.clone(), period);
        self.cache.candles.remove(&key);
        self.transport.send_command(&format!(
            "<command id=\"gethistorydata\"><security><board>{}</board><seccode>{}</seccode></security><period>{period}</period><count>100</count><reset>true</reset></command>",
            escape(&board),
            escape(&instrument.ticker)
        ))?;
        self.wait_until(
            "get_candles",
            "TRANSAQ не прислал свечи.",
            |cache| cache.candles.get(&key).is_some_and(|rows| !rows.is_empty()),
        )?;
        Ok(self
            .cache
            .candles
            .get(&key)
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .map(|mut candle| {
                candle.interval = interval;
                candle
            })
            .collect())
    }

    pub fn portfolio(&mut self, client: &str) -> Result<TransaqPortfolio, ApiError> {
        self.ensure()?;
        if !self.cache.clients.iter().any(|c| c == client) {
            return Err(
                ApiError::new(ErrorCode::NotFound, "Счёт TRANSAQ не найден.")
                    .with_detail("accountId", client),
            );
        }
        let valuation = self
            .cache
            .money
            .get(client)
            .cloned()
            .unwrap_or_else(|| "0".into());
        let positions = self
            .cache
            .positions
            .iter()
            .filter(|(c, _, _, _)| c == client)
            .map(|(_, ticker, venue, qty)| (ticker.clone(), venue.clone(), qty.clone()))
            .collect();
        Ok((valuation, positions))
    }

    pub fn orders(&mut self, client: &str) -> Result<Vec<CachedOrder>, ApiError> {
        self.ensure()?;
        Ok(self
            .cache
            .orders
            .values()
            .filter(|order| order.client == client)
            .cloned()
            .collect())
    }

    pub fn place(
        &mut self,
        client: &str,
        ticker: &str,
        venue: Option<&str>,
        side: Side,
        qty_lots: u32,
        price: &str,
    ) -> Result<String, ApiError> {
        let (instrument, board) = self.resolve(ticker, venue)?;
        let buysell = match side {
            Side::Buy => "B",
            Side::Sell => "S",
        };
        let reply = self.transport.send_command(&format!(
            "<command id=\"neworder\"><security><board>{}</board><seccode>{}</seccode></security><client>{}</client><price>{}</price><quantity>{}</quantity><buysell>{}</buysell><bymarket>false</bymarket></command>",
            escape(&board),
            escape(&instrument.ticker),
            escape(client),
            escape(price),
            qty_lots,
            buysell
        ))?;
        command_result_ok(&reply).map_err(|message| {
            ApiError::new(ErrorCode::Rejected, message).with_detail("operation", "place_order")
        })?;
        let id = attr(&reply, "transactionid").unwrap_or_default();
        if id.is_empty() {
            return Err(ApiError::new(
                ErrorCode::Rejected,
                "TRANSAQ не вернул номер заявки.",
            ));
        }
        let _ = self.wait_until(
            "place_order",
            "TRANSAQ не прислал состояние заявки.",
            |cache| cache.orders.contains_key(&id),
        );
        Ok(id)
    }

    pub fn cancel(&mut self, order_id: &str) -> Result<(), ApiError> {
        self.ensure()?;
        let transaction_id = self
            .cache
            .orders
            .get(order_id)
            .map(|order| order.order_id.clone())
            .or_else(|| self.cache.orderno_to_transaction.get(order_id).cloned())
            .unwrap_or_else(|| order_id.to_string());
        let reply = self.transport.send_command(&format!(
            "<command id=\"cancelorder\"><transactionid>{}</transactionid></command>",
            escape(&transaction_id)
        ))?;
        command_result_ok(&reply).map_err(|message| {
            ApiError::new(ErrorCode::Rejected, message).with_detail("operation", "cancel_order")
        })?;
        self.drain();
        Ok(())
    }

    /// Modify price and/or quantity via native TRANSAQ `moveorder` XML command.
    pub fn modify(
        &mut self,
        order_id: &str,
        qty_lots: u32,
        filled_qty_lots: u32,
        price: &str,
    ) -> Result<String, ApiError> {
        self.ensure()?;
        let order_id = order_id.trim();
        if order_id.is_empty() {
            return Err(
                ApiError::new(ErrorCode::InvalidArgument, "Не указан orderId.")
                    .with_detail("operation", "modify_order"),
            );
        }
        if qty_lots == 0 {
            return Err(ApiError::new(
                ErrorCode::LotSize,
                "Количество лотов должно быть больше нуля.",
            )
            .with_detail("operation", "modify_order"));
        }
        if qty_lots < filled_qty_lots {
            return Err(ApiError::new(
                ErrorCode::InvalidArgument,
                "Новое количество лотов меньше уже исполненного объёма.",
            )
            .with_detail("operation", "modify_order"));
        }
        let transaction_id = self
            .cache
            .orders
            .get(order_id)
            .map(|order| order.order_id.clone())
            .or_else(|| self.cache.orderno_to_transaction.get(order_id).cloned())
            .unwrap_or_else(|| order_id.to_string());
        let mut moveflag = 1_u8;
        if let Some(existing) = self.cache.orders.get(&transaction_id) {
            match existing.status {
                OrderStatus::Filled => {
                    return Err(ApiError::new(
                        ErrorCode::AlreadyFilled,
                        "Заявка уже исполнена и не может быть изменена.",
                    )
                    .with_detail("operation", "modify_order"));
                }
                OrderStatus::Cancelled | OrderStatus::Rejected | OrderStatus::Expired => {
                    return Err(ApiError::new(
                        ErrorCode::Rejected,
                        "Заявка уже закрыта и не может быть изменена.",
                    )
                    .with_detail("operation", "modify_order"));
                }
                _ => {}
            }
            if i64::from(qty_lots) < existing.filled_qty_lots {
                return Err(ApiError::new(
                    ErrorCode::InvalidArgument,
                    "Новое количество лотов меньше уже исполненного объёма.",
                )
                .with_detail("operation", "modify_order"));
            }
            if i64::from(qty_lots) == existing.qty_lots {
                moveflag = 0;
            }
        }
        let reply = self.transport.send_command(&format!(
            "<command id=\"moveorder\"><transactionid>{}</transactionid><price>{}</price><moveflag>{}</moveflag><quantity>{}</quantity></command>",
            escape(&transaction_id),
            escape(price),
            moveflag,
            qty_lots
        ))?;
        command_result_ok(&reply).map_err(|message| {
            ApiError::new(ErrorCode::Rejected, message).with_detail("operation", "modify_order")
        })?;
        self.drain();
        let new_id = attr(&reply, "transactionid")
            .filter(|s| !s.is_empty())
            .unwrap_or(transaction_id);
        Ok(new_id)
    }
}

fn ingest(cache: &mut Cache, xml: &str) {
    if xml.contains("<securities") {
        for row in elements(xml, "security") {
            let seccode = tag_text(row, "seccode").unwrap_or_default();
            let board = tag_text(row, "board").unwrap_or_default();
            if seccode.is_empty() || board.is_empty() {
                continue;
            }
            let (ticker, venue) = ticker_venue(&seccode, &board);
            let lot = tag_text(row, "lotsize")
                .and_then(|s| s.parse().ok())
                .unwrap_or(1);
            let step = tag_text(row, "minstep").and_then(|s| DecimalString::parse(&s).ok());
            let instrument = Instrument {
                ticker: ticker.clone(),
                venue: venue.clone(),
                name: tag_text(row, "shortname").unwrap_or_else(|| ticker.clone()),
                isin: tag_text(row, "isin").filter(|s| !s.is_empty()),
                figi: None,
                broker_instrument_id: Some(format!("{ticker}@{board}")),
                class_code: Some(board.clone()),
                kind: kind_from_sectype(&tag_text(row, "sectype").unwrap_or_default()),
                currency: tag_text(row, "currency").unwrap_or_else(|| "RUB".into()),
                lot,
                price_step: step,
                trading_status: TradingStatus::Unknown,
                api_trade_available: true,
                for_qual_investor: false,
                exchange: Some(venue),
                first_candle_at: None,
            };
            if !cache
                .securities
                .iter()
                .any(|s| s.instrument.ticker == instrument.ticker && s.board == board)
            {
                cache.securities.push(CachedSecurity { instrument, board });
            }
        }
    }
    if let Some(client) = element(xml, "client") {
        let id = attr(client, "id")
            .or_else(|| tag_text(client, "id"))
            .unwrap_or_default();
        if !id.is_empty() && !cache.clients.iter().any(|c| c == &id) {
            cache.clients.push(id);
        }
    }
    for row in elements(xml, "quotation") {
        let seccode = tag_text(row, "seccode").unwrap_or_default();
        let board = tag_text(row, "board").unwrap_or_default();
        if seccode.is_empty() {
            continue;
        }
        let (ticker, venue) = ticker_venue(&seccode, &board);
        cache.quotations.insert(
            (ticker, venue),
            QuoteBits {
                last: tag_text(row, "last").filter(|s| !s.is_empty()),
                bid: tag_text(row, "bid").filter(|s| !s.is_empty()),
                ask: tag_text(row, "offer")
                    .or_else(|| tag_text(row, "ask"))
                    .filter(|s| !s.is_empty()),
            },
        );
    }
    if xml.contains("<quote") {
        let mut grouped: BTreeMap<(String, String), OrderBookSnapshot> = BTreeMap::new();
        for row in elements(xml, "quote") {
            let seccode = tag_text(row, "seccode").unwrap_or_default();
            let board = tag_text(row, "board").unwrap_or_default();
            let price = tag_text(row, "price").unwrap_or_default();
            if seccode.is_empty() || price.is_empty() {
                continue;
            }
            let (ticker, venue) = ticker_venue(&seccode, &board);
            let book =
                grouped
                    .entry((ticker.clone(), venue.clone()))
                    .or_insert(OrderBookSnapshot {
                        ticker,
                        venue,
                        depth: 50,
                        bids: Vec::new(),
                        asks: Vec::new(),
                    });
            let buy = tag_text(row, "buy").unwrap_or_else(|| "0".into());
            let sell = tag_text(row, "sell").unwrap_or_else(|| "0".into());
            if buy != "0" && !buy.is_empty() {
                book.bids.push(OrderBookLevel {
                    price: price.clone(),
                    qty: buy,
                });
            }
            if sell != "0" && !sell.is_empty() {
                book.asks.push(OrderBookLevel { price, qty: sell });
            }
        }
        cache.books.extend(grouped);
    }
    if let Some(block) = element(xml, "candles") {
        let seccode = attr(block, "seccode")
            .or_else(|| tag_text(block, "seccode"))
            .unwrap_or_default();
        let board = attr(block, "board")
            .or_else(|| tag_text(block, "board"))
            .unwrap_or_default();
        let period = attr(block, "period")
            .or_else(|| tag_text(block, "period"))
            .and_then(|value| value.parse::<i32>().ok())
            .unwrap_or(0);
        let (ticker, venue) = ticker_venue(&seccode, &board);
        let mut rows = Vec::new();
        for candle in elements(block, "candle") {
            let date = attr(candle, "date").unwrap_or_default();
            rows.push(Candle {
                ticker: ticker.clone(),
                venue: venue.clone(),
                interval: CandleInterval::D1,
                open: parse_dec(attr(candle, "open").as_deref()).unwrap_or_else(zero),
                high: parse_dec(attr(candle, "high").as_deref()).unwrap_or_else(zero),
                low: parse_dec(attr(candle, "low").as_deref()).unwrap_or_else(zero),
                close: parse_dec(attr(candle, "close").as_deref()).unwrap_or_else(zero),
                volume: parse_dec(attr(candle, "volume").as_deref()).unwrap_or_else(zero),
                time: transaq_time_to_iso(&date),
                is_complete: true,
            });
        }
        cache.candles.insert((ticker, venue, period), rows);
    }
    for row in elements(xml, "order") {
        let transaction_id = attr(row, "transactionid")
            .or_else(|| tag_text(row, "transactionid"))
            .unwrap_or_default();
        let orderno = tag_text(row, "orderno").unwrap_or_default();
        let order_id = if !transaction_id.is_empty() {
            transaction_id
        } else {
            orderno.clone()
        };
        if order_id.is_empty() {
            continue;
        }
        if !orderno.is_empty() {
            cache
                .orderno_to_transaction
                .insert(orderno, order_id.clone());
        }
        let seccode = tag_text(row, "seccode").unwrap_or_default();
        let board = tag_text(row, "board").unwrap_or_default();
        let (ticker, venue) = ticker_venue(&seccode, &board);
        let qty = tag_text(row, "quantity")
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        let balance = tag_text(row, "balance")
            .and_then(|s| s.parse().ok())
            .unwrap_or(qty);
        cache.orders.insert(
            order_id.clone(),
            CachedOrder {
                order_id,
                client: tag_text(row, "client").unwrap_or_default(),
                ticker,
                venue,
                side: if tag_text(row, "buysell").as_deref() == Some("S") {
                    Side::Sell
                } else {
                    Side::Buy
                },
                qty_lots: qty,
                filled_qty_lots: (qty - balance).max(0),
                price: tag_text(row, "price"),
                status: map_status(&tag_text(row, "status").unwrap_or_default()),
            },
        );
    }
    for row in elements(xml, "money_position") {
        let client = tag_text(row, "client").unwrap_or_default();
        if let Some(saldo) = tag_text(row, "saldoin") {
            cache.money.insert(client, saldo);
        }
    }
    for row in elements(xml, "sec_position") {
        let client = tag_text(row, "client").unwrap_or_default();
        let seccode = tag_text(row, "seccode").unwrap_or_default();
        let board = tag_text(row, "board").unwrap_or_else(|| "TQBR".into());
        let (ticker, venue) = ticker_venue(&seccode, &board);
        let qty = tag_text(row, "saldoin").unwrap_or_else(|| "0".into());
        cache.positions.push((client, ticker, venue, qty));
    }
}

fn map_status(raw: &str) -> OrderStatus {
    match raw.trim().to_ascii_lowercase().as_str() {
        "matched" | "filled" => OrderStatus::Filled,
        "cancelled" | "canceled" | "withdrawn" => OrderStatus::Cancelled,
        "rejected" | "denied" => OrderStatus::Rejected,
        "part_filled" | "partial" => OrderStatus::PartiallyFilled,
        _ => OrderStatus::New,
    }
}

fn parse_dec(value: Option<&str>) -> Option<DecimalString> {
    value.and_then(|s| DecimalString::parse(s.trim()).ok())
}

fn zero() -> DecimalString {
    DecimalString::parse("0").expect("zero")
}

fn period_id(interval: CandleInterval) -> i32 {
    match interval {
        CandleInterval::M1 => 1,
        CandleInterval::M5 => 2,
        CandleInterval::M15 => 3,
        CandleInterval::H1 => 4,
        CandleInterval::D1 => 5,
        CandleInterval::W1 => 6,
    }
}

pub fn parse_interval(raw: &str) -> Result<CandleInterval, ApiError> {
    match raw.trim() {
        "1m" => Ok(CandleInterval::M1),
        "5m" => Ok(CandleInterval::M5),
        "15m" => Ok(CandleInterval::M15),
        "1h" => Ok(CandleInterval::H1),
        "D" | "1d" | "1D" => Ok(CandleInterval::D1),
        "1w" | "W" => Ok(CandleInterval::W1),
        other => Err(ApiError::new(
            ErrorCode::InvalidArgument,
            format!("Неизвестный интервал свечей: {other}."),
        )
        .with_detail("field", "interval")),
    }
}

fn transaq_time_to_iso(raw: &str) -> String {
    // `DD.MM.YYYY hh:mm:ss` → `YYYY-MM-DDTHH:MM:SSZ`
    let raw = raw.trim();
    if let Some((date, time)) = raw.split_once(' ') {
        let parts: Vec<&str> = date.split('.').collect();
        if parts.len() == 3 {
            return format!("{}-{}-{}T{}Z", parts[2], parts[1], parts[0], time);
        }
    }
    raw.to_string()
}

fn now_iso() -> String {
    "1970-01-01T00:00:00Z".into()
}
