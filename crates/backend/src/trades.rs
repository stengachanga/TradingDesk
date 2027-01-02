//! Trade journal service (R-11): ingest executed fills from broker adapters,
//! persist them in SQLite with deduplication, and compute FIFO realized P&L
//! per closed round-trip.

use std::collections::{BTreeMap, VecDeque};

use desk_core::{
    AccountKey, ApiError, BrokerId, BrokerTrade, CanonicalInstrumentKey, ErrorCode, Side,
};
use desk_engine::{TradeJournalFilter, TradeJournalRow};
use rust_decimal::Decimal;
use serde_json::{json, Value};

use crate::DeskBackend;

/// Query parameters shared by `GET /api/trades` and MCP `get_trade_journal`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TradeJournalQuery {
    pub account_key: Option<String>,
    pub instrument: Option<String>,
    pub from: Option<String>,
    pub to: Option<String>,
    pub side: Option<String>,
    pub sync: bool,
}

impl TradeJournalQuery {
    pub fn from_query(query: &str, decode: impl Fn(&str) -> String) -> Self {
        let mut out = Self::default();
        for pair in query.split('&').filter(|p| !p.is_empty()) {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            let val = decode(v);
            let trimmed = val.trim();
            if trimmed.is_empty() {
                continue;
            }
            match k {
                "accountKey" => {
                    if !trimmed.eq_ignore_ascii_case("all") {
                        out.account_key = Some(trimmed.to_string());
                    }
                }
                "ticker" | "instrument" => out.instrument = Some(trimmed.to_string()),
                "from" => out.from = Some(trimmed.to_string()),
                "to" => out.to = Some(trimmed.to_string()),
                "side" => out.side = Some(trimmed.to_ascii_lowercase()),
                "sync" => {
                    out.sync =
                        matches!(trimmed.to_ascii_lowercase().as_str(), "1" | "true" | "yes");
                }
                _ => {}
            }
        }
        out
    }
}

fn parse_dec(s: &str) -> Decimal {
    let clean = s.trim().replace(',', ".");
    Decimal::from_str_exact(&clean)
        .or_else(|_| clean.parse::<Decimal>())
        .unwrap_or(Decimal::ZERO)
}

fn money_2dp(d: Decimal) -> String {
    format!("{:.2}", d.round_dp(2))
}

fn broker_trade_to_row(t: BrokerTrade) -> TradeJournalRow {
    TradeJournalRow {
        account_key: t.account_key.to_canonical_string(),
        trade_id: t.trade_id,
        broker_id: t.account_key.broker_id().as_str().to_string(),
        connection_id: t.account_key.connection_id().as_str().to_string(),
        account_id: t.account_key.account_id().to_string(),
        order_id: t.order_id,
        canonical_instrument: t.canonical_instrument,
        ticker: t.ticker,
        venue: t.venue,
        side: match t.side {
            Side::Buy => "buy".to_string(),
            Side::Sell => "sell".to_string(),
        },
        qty: t.qty,
        price: t.price,
        currency: t.currency,
        fee: t.fee,
        executed_at: t.executed_at,
        source: t.source,
    }
}

fn orders_snapshot_to_trades(account: &AccountKey, orders_json: &Value) -> Vec<TradeJournalRow> {
    let Some(items) = orders_json.get("items").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in items {
        let filled = item
            .get("filledQtyLots")
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        if filled <= 0 {
            continue;
        }
        let order_id = item
            .get("orderId")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        let ticker = item
            .get("ticker")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_ascii_uppercase();
        if order_id.is_empty() || ticker.is_empty() {
            continue;
        }
        let venue = item
            .get("venue")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("MOEX")
            .to_ascii_uppercase();
        let price = item
            .get("price")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("0")
            .to_string();
        let side = item
            .get("side")
            .and_then(|v| v.as_str())
            .unwrap_or("buy")
            .to_ascii_lowercase();
        let currency = item
            .get("currency")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("RUB")
            .to_ascii_uppercase();
        let executed_at = item
            .get("createdAt")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("1970-01-01T00:00:00Z")
            .to_string();
        let canonical = CanonicalInstrumentKey::ticker_venue(&ticker, &venue)
            .map(|k| k.to_canonical_string())
            .unwrap_or_else(|_| format!("tv:{ticker}@{venue}"));
        out.push(TradeJournalRow {
            account_key: account.to_canonical_string(),
            trade_id: format!("order-fill:{order_id}"),
            broker_id: account.broker_id().as_str().to_string(),
            connection_id: account.connection_id().as_str().to_string(),
            account_id: account.account_id().to_string(),
            order_id: Some(order_id.to_string()),
            canonical_instrument: canonical,
            ticker,
            venue,
            side,
            qty: filled.to_string(),
            price,
            currency,
            fee: None,
            executed_at,
            source: "orders:snapshot".to_string(),
        });
    }
    out
}

#[derive(Clone, Debug)]
struct OpenLot {
    side: &'static str, // "buy" or "sell"
    qty: Decimal,
    price: Decimal,
    fee_per_unit: Decimal,
}

/// Annotated trade row with optional FIFO realized P&L for closing fills.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnnotatedTrade {
    pub row: TradeJournalRow,
    pub realized_pnl: Option<String>,
}

/// Compute FIFO realized P&L per closed round-trip over chronologically ordered rows.
///
/// Lots are tracked independently per `(account_key, canonical_instrument)`.
/// Closing fills receive `realized_pnl = Some(amount)`; pure opening fills receive `None`.
pub fn annotate_fifo_pnl(rows: Vec<TradeJournalRow>) -> Vec<AnnotatedTrade> {
    let mut books: BTreeMap<(String, String), VecDeque<OpenLot>> = BTreeMap::new();
    let mut out = Vec::with_capacity(rows.len());

    for row in rows {
        let side = if row.side.eq_ignore_ascii_case("sell") {
            "sell"
        } else {
            "buy"
        };
        let qty = parse_dec(&row.qty).abs();
        let price = parse_dec(&row.price);
        let fee = row
            .fee
            .as_deref()
            .map(parse_dec)
            .unwrap_or(Decimal::ZERO)
            .abs();

        if qty.is_zero() {
            out.push(AnnotatedTrade {
                row,
                realized_pnl: None,
            });
            continue;
        }
        let fee_per_unit = fee / qty;
        let key = (row.account_key.clone(), row.canonical_instrument.clone());
        let book = books.entry(key).or_default();

        let mut remaining = qty;
        let mut closed_qty = Decimal::ZERO;
        let mut realized = Decimal::ZERO;

        while !remaining.is_zero() {
            let opposite = book
                .front()
                .map(|front| front.side != side)
                .unwrap_or(false);
            if !opposite {
                break;
            }
            let front = book.front_mut().unwrap();
            let take = remaining.min(front.qty);
            let gross = if front.side == "buy" {
                // Closing a long position with a sell
                take * (price - front.price)
            } else {
                // Closing a short position with a buy
                take * (front.price - price)
            };
            let fees_alloc = take * (front.fee_per_unit + fee_per_unit);
            realized += gross - fees_alloc;
            closed_qty += take;
            front.qty -= take;
            remaining -= take;
            if front.qty.is_zero() {
                book.pop_front();
            }
        }

        if !remaining.is_zero() {
            book.push_back(OpenLot {
                side,
                qty: remaining,
                price,
                fee_per_unit,
            });
        }

        let realized_pnl = if closed_qty.is_zero() {
            None
        } else {
            Some(money_2dp(realized))
        };
        out.push(AnnotatedTrade { row, realized_pnl });
    }

    out
}

fn matches_filters(row: &TradeJournalRow, q: &TradeJournalQuery) -> bool {
    if let Some(ref inst) = q.instrument {
        let needle = inst.trim().to_ascii_uppercase();
        if !needle.is_empty()
            && !row.ticker.to_ascii_uppercase().contains(&needle)
            && !row
                .canonical_instrument
                .to_ascii_uppercase()
                .contains(&needle)
        {
            return false;
        }
    }
    if let Some(ref s) = q.side {
        let needle = s.trim().to_ascii_lowercase();
        if !needle.is_empty() && row.side != needle {
            return false;
        }
    }
    if let Some(ref from) = q.from {
        let f = from.trim();
        if !f.is_empty() {
            let cmp = if f.len() == 10 {
                format!("{f}T00:00:00Z")
            } else {
                f.to_string()
            };
            if row.executed_at < cmp {
                return false;
            }
        }
    }
    if let Some(ref to) = q.to {
        let t = to.trim();
        if !t.is_empty() {
            let cmp = if t.len() == 10 {
                format!("{t}T23:59:59.999Z")
            } else {
                t.to_string()
            };
            if row.executed_at > cmp {
                return false;
            }
        }
    }
    true
}

impl DeskBackend {
    /// Persist trade rows directly into the local SQLite trade journal (idempotent).
    pub fn record_trades(&self, rows: &[TradeJournalRow]) -> usize {
        self.journal.record_trades(rows)
    }

    /// Pull fills from connected broker adapters into the SQLite trade journal.
    pub async fn sync_trades(&self, account_key: Option<&str>) -> Result<Value, ApiError> {
        let requested = account_key
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("all"));
        let requested_key = match requested {
            Some(raw) => Some(AccountKey::parse(raw)?),
            None => None,
        };

        let accounts = self.accounts().await?;
        let mut errors: Vec<Value> = accounts
            .get("errors")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();

        let mut selected: Vec<AccountKey> = accounts
            .get("items")
            .and_then(|v| v.as_array())
            .map(|items| {
                items
                    .iter()
                    .filter_map(|a| a.get("accountKey").and_then(|k| k.as_str()))
                    .filter_map(|s| AccountKey::parse(s).ok())
                    .collect()
            })
            .unwrap_or_default();

        if let Some(ref target) = requested_key {
            let conn_known = self.manager.connections().iter().any(|c| {
                c.connection_id.as_str() == target.connection_id().as_str()
                    && c.broker_id == target.broker_id()
            });
            if !conn_known {
                return Err(ApiError::new(
                    ErrorCode::NotFound,
                    "Счёт accountKey не найден среди подключений.",
                )
                .with_detail("accountKey", target.to_canonical_string()));
            }
            selected = vec![target.clone()];
        }

        let mut sources = Vec::new();
        let mut written_total = 0usize;

        for key in &selected {
            let mut batch: Vec<TradeJournalRow> = Vec::new();
            let key_str = key.to_canonical_string();
            let conn_id = key.connection_id().as_str();

            match key.broker_id() {
                BrokerId::TInvest => match self.token_for(conn_id) {
                    Ok(token) => {
                        match desk_adapter_tinvest::with_sandbox_token(
                            token,
                            desk_adapter_tinvest::load_sandbox_operations(key, None),
                        )
                        .await
                        {
                            Ok(ops) => {
                                let trades = desk_adapter_tinvest::operations_to_trades(&ops);
                                let count = trades.len();
                                batch.extend(trades.into_iter().map(broker_trade_to_row));
                                sources.push(json!({
                                    "accountKey": key_str,
                                    "brokerId": "tinvest",
                                    "source": "tinvest:operations",
                                    "status": "ok",
                                    "fetched": count,
                                }));
                            }
                            Err(err) => {
                                sources.push(json!({
                                    "accountKey": key_str,
                                    "brokerId": "tinvest",
                                    "source": "tinvest:operations",
                                    "status": "error",
                                    "code": err.code,
                                    "message": err.message,
                                }));
                                errors.push(json!({
                                    "accountKey": key_str,
                                    "brokerId": "tinvest",
                                    "code": err.code,
                                    "message": err.message,
                                }));
                            }
                        }
                    }
                    Err(err) => {
                        errors.push(json!({
                            "accountKey": key_str,
                            "brokerId": "tinvest",
                            "code": err.code,
                            "message": err.message,
                        }));
                    }
                },
                BrokerId::Finam => match self.finam_adapter(conn_id) {
                    Ok(adapter) => match adapter.trade_rows(key).await {
                        Ok(trades) => {
                            let count = trades.len();
                            batch.extend(trades.into_iter().map(broker_trade_to_row));
                            sources.push(json!({
                                "accountKey": key_str,
                                "brokerId": "finam",
                                "source": "finam:trades",
                                "status": "ok",
                                "fetched": count,
                            }));
                        }
                        Err(err) => {
                            sources.push(json!({
                                "accountKey": key_str,
                                "brokerId": "finam",
                                "source": "finam:trades",
                                "status": "error",
                                "code": err.code,
                                "message": err.message,
                            }));
                            errors.push(json!({
                                "accountKey": key_str,
                                "brokerId": "finam",
                                "code": err.code,
                                "message": err.message,
                            }));
                        }
                    },
                    Err(err) => {
                        errors.push(json!({
                            "accountKey": key_str,
                            "brokerId": "finam",
                            "code": err.code,
                            "message": err.message,
                        }));
                    }
                },
                BrokerId::Alor => match self.alor_adapter(conn_id) {
                    Ok(adapter) => match adapter.trade_rows(key).await {
                        Ok(trades) => {
                            let count = trades.len();
                            batch.extend(trades.into_iter().map(broker_trade_to_row));
                            sources.push(json!({
                                "accountKey": key_str,
                                "brokerId": "alor",
                                "source": "alor:trades",
                                "status": "ok",
                                "fetched": count,
                            }));
                        }
                        Err(err) => {
                            sources.push(json!({
                                "accountKey": key_str,
                                "brokerId": "alor",
                                "source": "alor:trades",
                                "status": "error",
                                "code": err.code,
                                "message": err.message,
                            }));
                            errors.push(json!({
                                "accountKey": key_str,
                                "brokerId": "alor",
                                "code": err.code,
                                "message": err.message,
                            }));
                        }
                    },
                    Err(err) => {
                        errors.push(json!({
                            "accountKey": key_str,
                            "brokerId": "alor",
                            "code": err.code,
                            "message": err.message,
                        }));
                    }
                },
                BrokerId::Transaq => {
                    sources.push(json!({
                        "accountKey": key_str,
                        "brokerId": "transaq",
                        "source": "orders:snapshot",
                        "status": "unsupported",
                        "message": "TRANSAQ не отдаёт отдельную историю сделок; учитываются исполненные заявки.",
                    }));
                }
                BrokerId::Quik => {
                    sources.push(json!({
                        "accountKey": key_str,
                        "brokerId": "quik",
                        "source": "quik",
                        "status": "unsupported",
                        "message": "QUIK пока не подключён.",
                    }));
                }
                BrokerId::Ccxt => {
                    sources.push(json!({
                        "accountKey": key_str,
                        "brokerId": "ccxt",
                        "source": "ccxt",
                        "status": "unsupported",
                        "message": "ccxt в P6-1 работает только на чтение рыночных данных (ордера и сделки запланированы в P6-2).",
                    }));
                }
            }

            // Fallback/supplement: capture any filled orders from the current orders snapshot.
            let passthrough =
                |snapshot: Vec<desk_adapter_tinvest::SandboxOrder>, _scope: Option<&str>| snapshot;
            if let Ok(orders_json) = self.orders(Some(key), None, &passthrough).await {
                batch.extend(orders_snapshot_to_trades(key, &orders_json));
            }

            written_total += self.journal.record_trades(&batch);
        }

        Ok(json!({
            "syncedAccounts": selected.len(),
            "written": written_total,
            "sources": sources,
            "errors": errors,
            "journalBackend": self.journal.backend(),
        }))
    }

    /// Read trade journal entries with FIFO realized P&L per closed round-trip.
    pub async fn trade_journal(&self, query: &TradeJournalQuery) -> Result<Value, ApiError> {
        let mut sources: Vec<Value> = Vec::new();
        let mut errors: Vec<Value> = Vec::new();

        let scoped_account = match query.account_key.as_deref().map(str::trim) {
            None | Some("") => None,
            Some(s) if s.eq_ignore_ascii_case("all") => None,
            Some(raw) => Some(AccountKey::parse(raw)?.to_canonical_string()),
        };

        if query.sync {
            match self.sync_trades(scoped_account.as_deref()).await {
                Ok(sync_res) => {
                    if let Some(arr) = sync_res.get("sources").and_then(|v| v.as_array()) {
                        sources = arr.clone();
                    }
                    if let Some(arr) = sync_res.get("errors").and_then(|v| v.as_array()) {
                        errors = arr.clone();
                    }
                }
                Err(err) => {
                    if scoped_account.is_some() && err.code == ErrorCode::NotFound {
                        return Err(err);
                    }
                    errors.push(json!({ "code": err.code, "message": err.message }));
                }
            }
        }

        // Load full chronological history for the account scope so FIFO entry cost
        // is accurate even when the user narrows by date range.
        let all_for_scope = self.journal.trades(&TradeJournalFilter {
            account_key: scoped_account.clone(),
            ..Default::default()
        });
        let annotated = annotate_fifo_pnl(all_for_scope);

        let mut filtered: Vec<AnnotatedTrade> = annotated
            .into_iter()
            .filter(|a| matches_filters(&a.row, query))
            .collect();

        let mut closed_round_trips = 0usize;
        let mut realized_by_ccy: BTreeMap<String, Decimal> = BTreeMap::new();
        let mut fees_by_ccy: BTreeMap<String, Decimal> = BTreeMap::new();

        for item in &filtered {
            if let Some(ref rpnl) = item.realized_pnl {
                closed_round_trips += 1;
                *realized_by_ccy
                    .entry(item.row.currency.clone())
                    .or_insert(Decimal::ZERO) += parse_dec(rpnl);
            }
            if let Some(ref fee) = item.row.fee {
                let f = parse_dec(fee).abs();
                if !f.is_zero() {
                    *fees_by_ccy
                        .entry(item.row.currency.clone())
                        .or_insert(Decimal::ZERO) += f;
                }
            }
        }

        // Display newest first.
        filtered.reverse();

        let items: Vec<Value> = filtered
            .iter()
            .map(|a| {
                json!({
                    "tradeId": a.row.trade_id,
                    "accountKey": a.row.account_key,
                    "connectionId": a.row.connection_id,
                    "brokerId": a.row.broker_id,
                    "accountId": a.row.account_id,
                    "orderId": a.row.order_id,
                    "canonicalInstrument": a.row.canonical_instrument,
                    "ticker": a.row.ticker,
                    "venue": a.row.venue,
                    "side": a.row.side,
                    "qty": a.row.qty,
                    "price": a.row.price,
                    "currency": a.row.currency,
                    "fee": a.row.fee,
                    "executedAt": a.row.executed_at,
                    "source": a.row.source,
                    "realizedPnl": a.realized_pnl,
                })
            })
            .collect();

        let realized_map: BTreeMap<String, String> = realized_by_ccy
            .into_iter()
            .map(|(k, v)| (k, money_2dp(v)))
            .collect();
        let fees_map: BTreeMap<String, String> = fees_by_ccy
            .into_iter()
            .map(|(k, v)| (k, money_2dp(v)))
            .collect();

        Ok(json!({
            "items": items,
            "summary": {
                "totalTrades": items.len(),
                "closedRoundTrips": closed_round_trips,
                "realizedPnlByCurrency": realized_map,
                "totalFeesByCurrency": fees_map,
            },
            "sources": sources,
            "errors": errors,
            "journalBackend": self.journal.backend(),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(
        account_key: &str,
        trade_id: &str,
        ticker: &str,
        side: &str,
        qty: &str,
        price: &str,
        fee: Option<&str>,
        executed_at: &str,
    ) -> TradeJournalRow {
        TradeJournalRow {
            account_key: account_key.into(),
            trade_id: trade_id.into(),
            broker_id: "finam".into(),
            connection_id: "c1".into(),
            account_id: "A1".into(),
            order_id: Some(format!("O-{trade_id}")),
            canonical_instrument: format!("tv:{ticker}@MOEX"),
            ticker: ticker.into(),
            venue: "MOEX".into(),
            side: side.into(),
            qty: qty.into(),
            price: price.into(),
            currency: "RUB".into(),
            fee: fee.map(str::to_string),
            executed_at: executed_at.into(),
            source: "mock:trades".into(),
        }
    }

    #[test]
    fn fifo_realized_pnl_handles_long_partial_and_short_round_trips() {
        let rows = vec![
            row(
                "c1:finam:A1",
                "T1",
                "DEMO",
                "buy",
                "10",
                "100.00",
                Some("1.00"),
                "2027-01-01T10:00:00Z",
            ),
            row(
                "c1:finam:A1",
                "T2",
                "DEMO",
                "sell",
                "4",
                "110.00",
                Some("0.40"),
                "2027-01-01T11:00:00Z",
            ),
            row(
                "c1:finam:A1",
                "T3",
                "DEMO",
                "sell",
                "6",
                "95.00",
                Some("0.60"),
                "2027-01-01T12:00:00Z",
            ),
            // Short round-trip on another instrument
            row(
                "c1:finam:A1",
                "T4",
                "TEST",
                "sell",
                "5",
                "200.00",
                Some("0.50"),
                "2027-01-01T13:00:00Z",
            ),
            row(
                "c1:finam:A1",
                "T5",
                "TEST",
                "buy",
                "5",
                "190.00",
                Some("0.50"),
                "2027-01-01T14:00:00Z",
            ),
        ];
        let ann = annotate_fifo_pnl(rows);
        // T1: opening buy -> None
        assert_eq!(ann[0].realized_pnl, None);
        // T2: 4 * (110 - 100) - (0.40 + 0.40) = 40 - 0.80 = 39.20
        assert_eq!(ann[1].realized_pnl.as_deref(), Some("39.20"));
        // T3: 6 * (95 - 100) - (0.60 + 0.60) = -30 - 1.20 = -31.20
        assert_eq!(ann[2].realized_pnl.as_deref(), Some("-31.20"));
        // T4: opening short -> None
        assert_eq!(ann[3].realized_pnl, None);
        // T5: 5 * (200 - 190) - (0.50 + 0.50) = 50 - 1.00 = 49.00
        assert_eq!(ann[4].realized_pnl.as_deref(), Some("49.00"));
    }

    #[test]
    fn fifo_keeps_entry_cost_when_filtered_by_date() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let backend = DeskBackend::in_memory(false);
        backend.record_trades(&[
            row(
                "c1:finam:A1",
                "T1",
                "DEMO",
                "buy",
                "10",
                "100.00",
                Some("0.50"),
                "2027-01-01T10:00:00Z",
            ),
            row(
                "c1:finam:A1",
                "T2",
                "DEMO",
                "sell",
                "10",
                "108.00",
                Some("0.50"),
                "2027-01-02T10:00:00Z",
            ),
        ]);
        let res = rt
            .block_on(backend.trade_journal(&TradeJournalQuery {
                from: Some("2027-01-02".into()),
                to: Some("2027-01-02".into()),
                ..Default::default()
            }))
            .unwrap();
        let items = res["items"].as_array().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["tradeId"], "T2");
        assert_eq!(items[0]["realizedPnl"], "79.00");
        assert_eq!(res["summary"]["closedRoundTrips"], 1);
        assert_eq!(res["summary"]["realizedPnlByCurrency"]["RUB"], "79.00");
    }
}
