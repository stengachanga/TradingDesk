//! In-process TRANSAQ connector used by tests. No DLL and no network.

use std::collections::VecDeque;

use desk_core::{ApiError, ErrorCode};

use crate::transport::TransaqTransport;
use crate::xml::{attr, tag_text};

#[derive(Default)]
pub struct MockConnector {
    connected: bool,
    events: VecDeque<String>,
    next_order: u64,
    orders: Vec<MockOrder>,
}

struct MockOrder {
    transaction_id: String,
    orderno: String,
    client: String,
    seccode: String,
    board: String,
    buysell: String,
    quantity: String,
    price: String,
    status: String,
}

impl MockConnector {
    pub fn new() -> Self {
        Self {
            next_order: 1000,
            ..Self::default()
        }
    }

    fn seed(&mut self) {
        self.events.push_back(
            r#"<securities>
              <security>
                <seccode>SBER</seccode><board>TQBR</board>
                <shortname>Сбербанк</shortname><decimals>2</decimals>
                <minstep>0.01</minstep><lotsize>1</lotsize>
                <sectype>SHARE</sectype><currency>RUB</currency>
              </security>
              <security>
                <seccode>SBER</seccode><board>SMAL</board>
                <shortname>Сбербанк SMAL</shortname><decimals>2</decimals>
                <minstep>0.01</minstep><lotsize>1</lotsize>
                <sectype>SHARE</sectype>
              </security>
            </securities>"#
                .into(),
        );
        self.events
            .push_back(r#"<client id="CL01"><currency>RUB</currency></client>"#.into());
        self.events.push_back(
            r#"<positions><money_position><client>CL01</client><currency>RUB</currency><saldoin>100000.00</saldoin></money_position>
            <sec_position><client>CL01</client><seccode>SBER</seccode><board>TQBR</board><saldoin>2</saldoin></sec_position></positions>"#
                .into(),
        );
        self.events.push_back(Self::quotation_xml());
        self.events.push_back(Self::quotes_xml());
        self.events
            .push_back(r#"<server_status connected="true"/>"#.into());
    }

    fn quotation_xml() -> String {
        r#"<quotations><quotation>
            <board>TQBR</board><seccode>SBER</seccode>
            <bid>274.50</bid><offer>274.60</offer><last>274.55</last>
        </quotation></quotations>"#
            .into()
    }

    fn quotes_xml() -> String {
        r#"<quotes>
            <quote><board>TQBR</board><seccode>SBER</seccode><price>274.50</price><buy>10</buy><sell>0</sell></quote>
            <quote><board>TQBR</board><seccode>SBER</seccode><price>274.60</price><buy>0</buy><sell>8</sell></quote>
        </quotes>"#
            .into()
    }

    fn candles_xml(period: &str) -> String {
        let close = if period == "1" { "270.10" } else { "274.55" };
        format!(
            r#"<candles board="TQBR" seccode="SBER" period="{period}">
            <candle date="31.12.2026 10:00:00" open="274.00" high="275.00" low="273.50" close="{close}" volume="1000"/>
        </candles>"#
        )
    }

    fn orders_xml(&self) -> String {
        let mut body = String::from("<orders>");
        for order in &self.orders {
            body.push_str(&format!(
                "<order transactionid=\"{}\"><orderno>{}</orderno><client>{}</client><board>{}</board><seccode>{}</seccode><buysell>{}</buysell><quantity>{}</quantity><balance>{}</balance><price>{}</price><status>{}</status></order>",
                order.transaction_id, order.orderno, order.client, order.board, order.seccode, order.buysell, order.quantity, order.quantity, order.price, order.status
            ));
        }
        body.push_str("</orders>");
        body
    }
}

impl TransaqTransport for MockConnector {
    fn send_command(&mut self, xml: &str) -> Result<String, ApiError> {
        let id = attr(xml, "id").unwrap_or_default();
        match id.as_str() {
            "connect" => {
                let login = tag_text(xml, "login").unwrap_or_default();
                let password = tag_text(xml, "password").unwrap_or_default();
                if login.is_empty() || password.is_empty() {
                    return Ok(
                        r#"<result success="false"><message>login</message></result>"#.into(),
                    );
                }
                self.connected = true;
                self.seed();
                Ok(r#"<result success="true"/>"#.into())
            }
            "disconnect" => {
                self.connected = false;
                Ok(r#"<result success="true"/>"#.into())
            }
            "get_securities" | "subscribe" => {
                self.events.push_back(Self::quotation_xml());
                self.events.push_back(Self::quotes_xml());
                Ok(r#"<result success="true"/>"#.into())
            }
            "gethistorydata" => {
                let period = tag_text(xml, "period").unwrap_or_else(|| "5".into());
                self.events.push_back(Self::candles_xml(&period));
                Ok(r#"<result success="true"/>"#.into())
            }
            "neworder" => {
                if !self.connected {
                    return Err(ApiError::new(
                        ErrorCode::Unavailable,
                        "TRANSAQ не подключён.",
                    ));
                }
                self.next_order += 1;
                let order = MockOrder {
                    transaction_id: self.next_order.to_string(),
                    orderno: (9_480_000 + self.next_order).to_string(),
                    client: tag_text(xml, "client").unwrap_or_else(|| "CL01".into()),
                    seccode: tag_text(xml, "seccode").unwrap_or_default(),
                    board: tag_text(xml, "board").unwrap_or_default(),
                    buysell: tag_text(xml, "buysell").unwrap_or_else(|| "B".into()),
                    quantity: tag_text(xml, "quantity").unwrap_or_else(|| "1".into()),
                    price: tag_text(xml, "price").unwrap_or_else(|| "0".into()),
                    status: "active".into(),
                };
                let transaction = order.transaction_id.clone();
                self.orders.push(order);
                self.events.push_back(self.orders_xml());
                Ok(format!(
                    r#"<result success="true" transactionid="{transaction}"/>"#
                ))
            }
            "cancelorder" => {
                let id = tag_text(xml, "transactionid").unwrap_or_default();
                if let Some(order) = self.orders.iter_mut().find(|o| o.transaction_id == id) {
                    order.status = "cancelled".into();
                }
                self.events.push_back(self.orders_xml());
                Ok(r#"<result success="true"/>"#.into())
            }
            "moveorder" => {
                let id = tag_text(xml, "transactionid").unwrap_or_default();
                let new_price = tag_text(xml, "price").unwrap_or_default();
                let new_qty = tag_text(xml, "quantity").unwrap_or_default();
                let moveflag = tag_text(xml, "moveflag").unwrap_or_else(|| "1".into());
                let Some(order) = self.orders.iter_mut().find(|o| o.transaction_id == id) else {
                    return Ok(
                        r#"<result success="false"><message>Заявка не найдена.</message></result>"#
                            .into(),
                    );
                };
                if order.status != "active" {
                    return Ok(
                        r#"<result success="false"><message>Заявка не активна.</message></result>"#
                            .into(),
                    );
                }
                if !new_price.is_empty() {
                    order.price = new_price;
                }
                if moveflag == "1" && !new_qty.is_empty() {
                    order.quantity = new_qty;
                }
                let tid = order.transaction_id.clone();
                self.events.push_back(self.orders_xml());
                Ok(format!(r#"<result success="true" transactionid="{tid}"/>"#))
            }
            _ => Ok(r#"<result success="true"/>"#.into()),
        }
    }

    fn poll_events(&mut self) -> Vec<String> {
        self.events.drain(..).collect()
    }
}
