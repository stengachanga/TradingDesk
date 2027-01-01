//! Local SQLite journal (V2-3, C4; extended in R-11 with trade_journal):
//! terminal order states and executed trades/fills shared by the local HTTP
//! backend and the separate desk-mcp process.
//!
//! The broker snapshot stays the source of truth for active orders (NFR-REL-1).
//! The journal keeps orders cancelled through Desk Terminal and executed trades
//! so they survive a restart and are visible to desk-mcp. Rows are keyed by
//! (accountKey, orderId) / (accountKey, tradeId), so connections never mix.
//!
//! journal_mode=WAL, busy_timeout=5s. If the database cannot be opened the
//! journal degrades to memory and reports backend "memory".

use std::path::Path;
use std::sync::Mutex;

use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

const SCHEMA_VERSION: i64 = 2;

pub struct OrderJournal {
    conn: Mutex<Option<Connection>>,
    backend: &'static str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JournalOrder {
    pub account_key: String,
    pub order_id: String,
    /// Serialized blotter row (SandboxOrder JSON). Never contains secrets.
    pub payload: String,
}

/// One persisted trade/fill row in `trade_journal` (R-11).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TradeJournalRow {
    pub account_key: String,
    pub trade_id: String,
    pub broker_id: String,
    pub connection_id: String,
    pub account_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order_id: Option<String>,
    pub canonical_instrument: String,
    pub ticker: String,
    pub venue: String,
    /// `"buy"` or `"sell"`.
    pub side: String,
    pub qty: String,
    pub price: String,
    pub currency: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fee: Option<String>,
    /// ISO-8601 UTC timestamp.
    pub executed_at: String,
    /// Source tag (e.g. `tinvest:operations`, `finam:trades`, `alor:trades`, `orders:snapshot`, `mock:trades`).
    pub source: String,
}

/// Optional query filter for reading `trade_journal`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TradeJournalFilter {
    pub account_key: Option<String>,
    pub instrument: Option<String>,
    pub from: Option<String>,
    pub to: Option<String>,
    pub side: Option<String>,
}

fn configure(conn: &Connection) -> rusqlite::Result<()> {
    conn.busy_timeout(std::time::Duration::from_millis(5000))?;
    let _: String = conn.query_row("PRAGMA journal_mode=WAL", [], |row| row.get(0))?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS journal_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS cancelled_orders (
            account_key TEXT NOT NULL,
            order_id TEXT NOT NULL,
            payload TEXT NOT NULL,
            cancelled_at INTEGER NOT NULL DEFAULT (strftime('%s','now')),
            PRIMARY KEY (account_key, order_id)
         );
         CREATE TABLE IF NOT EXISTS trade_journal (
            account_key TEXT NOT NULL,
            trade_id TEXT NOT NULL,
            broker_id TEXT NOT NULL,
            connection_id TEXT NOT NULL,
            account_id TEXT NOT NULL,
            order_id TEXT NOT NULL DEFAULT '',
            canonical_instrument TEXT NOT NULL,
            ticker TEXT NOT NULL,
            venue TEXT NOT NULL,
            side TEXT NOT NULL,
            qty TEXT NOT NULL,
            price TEXT NOT NULL,
            currency TEXT NOT NULL,
            fee TEXT,
            executed_at TEXT NOT NULL,
            source TEXT NOT NULL,
            ingested_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ','now')),
            PRIMARY KEY (account_key, trade_id)
         );
         CREATE INDEX IF NOT EXISTS idx_trade_journal_account_time
            ON trade_journal (account_key, executed_at DESC);
         CREATE INDEX IF NOT EXISTS idx_trade_journal_ticker
            ON trade_journal (ticker, venue);
         CREATE INDEX IF NOT EXISTS idx_trade_journal_executed_at
            ON trade_journal (executed_at DESC);",
    )?;
    conn.execute(
        "INSERT INTO journal_meta (key, value) VALUES ('schema_version', ?1)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![SCHEMA_VERSION.to_string()],
    )?;
    Ok(())
}

impl OrderJournal {
    pub fn open(path: &Path) -> Self {
        let opened = (|| -> rusqlite::Result<Connection> {
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let conn = Connection::open(path)?;
            configure(&conn)?;
            Ok(conn)
        })();
        match opened {
            Ok(conn) => Self {
                conn: Mutex::new(Some(conn)),
                backend: "sqlite",
            },
            Err(_) => Self::memory(),
        }
    }

    pub fn memory() -> Self {
        let conn = Connection::open_in_memory().ok().and_then(|conn| {
            configure(&conn).ok()?;
            Some(conn)
        });
        Self {
            conn: Mutex::new(conn),
            backend: "memory",
        }
    }

    pub fn backend(&self) -> &'static str {
        self.backend
    }

    /// Remember a cancelled order for its accountKey (idempotent).
    pub fn record_cancelled(&self, account_key: &str, order_id: &str, payload: &str) {
        let guard = self.conn.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(conn) = guard.as_ref() {
            let _ = conn.execute(
                "INSERT INTO cancelled_orders (account_key, order_id, payload) VALUES (?1, ?2, ?3)
                 ON CONFLICT(account_key, order_id) DO UPDATE SET payload = excluded.payload",
                params![account_key, order_id.trim(), payload],
            );
        }
    }

    /// Cancelled orders of one accountKey, or of every account when None.
    pub fn cancelled(&self, account_key: Option<&str>) -> Vec<JournalOrder> {
        let guard = self.conn.lock().unwrap_or_else(|p| p.into_inner());
        let Some(conn) = guard.as_ref() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let sql_all = "SELECT account_key, order_id, payload FROM cancelled_orders ORDER BY cancelled_at DESC, order_id DESC";
        let sql_one = "SELECT account_key, order_id, payload FROM cancelled_orders WHERE account_key = ?1 ORDER BY cancelled_at DESC, order_id DESC";
        let result = (|| -> rusqlite::Result<Vec<JournalOrder>> {
            let mut rows_out = Vec::new();
            let mut stmt = conn.prepare(if account_key.is_some() {
                sql_one
            } else {
                sql_all
            })?;
            let map = |row: &rusqlite::Row<'_>| {
                Ok(JournalOrder {
                    account_key: row.get(0)?,
                    order_id: row.get(1)?,
                    payload: row.get(2)?,
                })
            };
            let rows = match account_key {
                Some(key) => stmt.query_map(params![key], map)?,
                None => stmt.query_map([], map)?,
            };
            for row in rows {
                rows_out.push(row?);
            }
            Ok(rows_out)
        })();
        if let Ok(rows) = result {
            out = rows;
        }
        out
    }

    /// Idempotently upsert executed trades into `trade_journal`.
    ///
    /// Deduplicates by `(account_key, trade_id)`. When a broker-native fill
    /// (`source != "orders:snapshot"`) arrives with an `order_id`, any fallback
    /// synthetic `order-fill:{order_id}` row for the same account/order is removed
    /// so the journal never double-counts the fill. Conversely, a fallback
    /// `orders:snapshot` row is skipped if a native fill for the same
    /// `(account_key, order_id)` already exists.
    pub fn record_trades(&self, rows: &[TradeJournalRow]) -> usize {
        if rows.is_empty() {
            return 0;
        }
        let mut guard = self.conn.lock().unwrap_or_else(|p| p.into_inner());
        let Some(conn) = guard.as_mut() else {
            return 0;
        };
        let result = (|| -> rusqlite::Result<usize> {
            let tx = conn.transaction()?;
            let mut written = 0usize;
            for r in rows {
                let trade_id = r.trade_id.trim();
                if r.account_key.trim().is_empty() || trade_id.is_empty() {
                    continue;
                }
                let order_id = r.order_id.as_deref().unwrap_or("").trim();
                let is_snapshot = r.source == "orders:snapshot";
                if is_snapshot && !order_id.is_empty() {
                    let has_native: i64 = tx.query_row(
                        "SELECT COUNT(1) FROM trade_journal
                         WHERE account_key = ?1 AND order_id = ?2 AND source != 'orders:snapshot'",
                        params![r.account_key, order_id],
                        |row| row.get(0),
                    )?;
                    if has_native > 0 {
                        continue;
                    }
                } else if !is_snapshot && !order_id.is_empty() {
                    let _ = tx.execute(
                        "DELETE FROM trade_journal
                         WHERE account_key = ?1 AND order_id = ?2 AND source = 'orders:snapshot'",
                        params![r.account_key, order_id],
                    );
                }
                tx.execute(
                    "INSERT INTO trade_journal (
                        account_key, trade_id, broker_id, connection_id, account_id,
                        order_id, canonical_instrument, ticker, venue, side,
                        qty, price, currency, fee, executed_at, source
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
                     ON CONFLICT(account_key, trade_id) DO UPDATE SET
                        order_id = CASE WHEN excluded.order_id != '' THEN excluded.order_id ELSE trade_journal.order_id END,
                        canonical_instrument = excluded.canonical_instrument,
                        ticker = excluded.ticker,
                        venue = excluded.venue,
                        side = excluded.side,
                        qty = excluded.qty,
                        price = excluded.price,
                        currency = excluded.currency,
                        fee = COALESCE(excluded.fee, trade_journal.fee),
                        executed_at = excluded.executed_at,
                        source = excluded.source",
                    params![
                        r.account_key,
                        trade_id,
                        r.broker_id,
                        r.connection_id,
                        r.account_id,
                        order_id,
                        r.canonical_instrument,
                        r.ticker.to_ascii_uppercase(),
                        r.venue.to_ascii_uppercase(),
                        r.side.to_ascii_lowercase(),
                        r.qty,
                        r.price,
                        r.currency.to_ascii_uppercase(),
                        r.fee,
                        r.executed_at,
                        r.source,
                    ],
                )?;
                written += 1;
            }
            tx.commit()?;
            Ok(written)
        })();
        result.unwrap_or(0)
    }

    /// Query persisted trades in chronological order (`executed_at ASC, trade_id ASC`).
    /// Callers compute FIFO realized P&L in chronological order and reverse for display.
    pub fn trades(&self, filter: &TradeJournalFilter) -> Vec<TradeJournalRow> {
        let guard = self.conn.lock().unwrap_or_else(|p| p.into_inner());
        let Some(conn) = guard.as_ref() else {
            return Vec::new();
        };
        let result = (|| -> rusqlite::Result<Vec<TradeJournalRow>> {
            let mut stmt = conn.prepare(
                "SELECT account_key, trade_id, broker_id, connection_id, account_id,
                        order_id, canonical_instrument, ticker, venue, side,
                        qty, price, currency, fee, executed_at, source
                 FROM trade_journal
                 WHERE (?1 IS NULL OR account_key = ?1)
                 ORDER BY executed_at ASC, trade_id ASC",
            )?;
            let rows = stmt.query_map(params![filter.account_key.as_deref()], |row| {
                let order_id: String = row.get(5)?;
                Ok(TradeJournalRow {
                    account_key: row.get(0)?,
                    trade_id: row.get(1)?,
                    broker_id: row.get(2)?,
                    connection_id: row.get(3)?,
                    account_id: row.get(4)?,
                    order_id: if order_id.is_empty() {
                        None
                    } else {
                        Some(order_id)
                    },
                    canonical_instrument: row.get(6)?,
                    ticker: row.get(7)?,
                    venue: row.get(8)?,
                    side: row.get(9)?,
                    qty: row.get(10)?,
                    price: row.get(11)?,
                    currency: row.get(12)?,
                    fee: row.get(13)?,
                    executed_at: row.get(14)?,
                    source: row.get(15)?,
                })
            })?;
            let inst_filter = filter
                .instrument
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| s.to_ascii_uppercase());
            let side_filter = filter
                .side
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| s.to_ascii_lowercase());
            let from_filter = filter
                .from
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let to_filter = filter
                .to
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());

            let mut out = Vec::new();
            for row in rows {
                let row = row?;
                if let Some(ref inst) = inst_filter {
                    let t_match = row.ticker.to_ascii_uppercase().contains(inst.as_str());
                    let c_match = row
                        .canonical_instrument
                        .to_ascii_uppercase()
                        .contains(inst.as_str());
                    if !t_match && !c_match {
                        continue;
                    }
                }
                if let Some(ref s) = side_filter {
                    if row.side != *s {
                        continue;
                    }
                }
                if let Some(from) = from_filter {
                    let cmp_from = if from.len() == 10 {
                        format!("{from}T00:00:00Z")
                    } else {
                        from.to_string()
                    };
                    if row.executed_at < cmp_from {
                        continue;
                    }
                }
                if let Some(to) = to_filter {
                    let cmp_to = if to.len() == 10 {
                        format!("{to}T23:59:59.999Z")
                    } else {
                        to.to_string()
                    };
                    if row.executed_at > cmp_to {
                        continue;
                    }
                }
                out.push(row);
            }
            Ok(out)
        })();
        result.unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_trade(
        account_key: &str,
        trade_id: &str,
        order_id: Option<&str>,
        source: &str,
    ) -> TradeJournalRow {
        TradeJournalRow {
            account_key: account_key.into(),
            trade_id: trade_id.into(),
            broker_id: "tinvest".into(),
            connection_id: "c1".into(),
            account_id: "acc1".into(),
            order_id: order_id.map(str::to_string),
            canonical_instrument: "tv:DEMO@MOEX".into(),
            ticker: "DEMO".into(),
            venue: "MOEX".into(),
            side: "buy".into(),
            qty: "10".into(),
            price: "100.00".into(),
            currency: "RUB".into(),
            fee: Some("0.50".into()),
            executed_at: "2027-01-01T10:00:00Z".into(),
            source: source.into(),
        }
    }

    #[test]
    fn cancelled_orders_survive_reopen_and_are_scoped_by_account_key() {
        let dir = std::env::temp_dir().join(format!("desk-journal-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("desk.sqlite");
        let _ = std::fs::remove_file(&path);
        {
            let journal = OrderJournal::open(&path);
            assert_eq!(journal.backend(), "sqlite");
            journal.record_cancelled("a:tinvest:1", "o1", "{\"orderId\":\"o1\"}");
            journal.record_cancelled("b:tinvest:1", "o2", "{\"orderId\":\"o2\"}");
            journal.record_cancelled("a:tinvest:1", "o1", "{\"orderId\":\"o1\"}");
        }
        let journal = OrderJournal::open(&path);
        let a = journal.cancelled(Some("a:tinvest:1"));
        assert_eq!(a.len(), 1);
        assert_eq!(a[0].order_id, "o1");
        assert_eq!(journal.cancelled(Some("b:tinvest:1")).len(), 1);
        assert_eq!(journal.cancelled(None).len(), 2);
        assert!(journal.cancelled(Some("c:tinvest:1")).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn trade_journal_persists_dedupes_and_replaces_snapshot_fills() {
        let dir = std::env::temp_dir().join(format!("desk-trade-journal-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("desk.sqlite");
        let _ = std::fs::remove_file(&path);
        {
            let journal = OrderJournal::open(&path);
            // Synthetic snapshot fill arrives first
            let snap = sample_trade(
                "c1:tinvest:acc1",
                "order-fill:ORD-1",
                Some("ORD-1"),
                "orders:snapshot",
            );
            assert_eq!(journal.record_trades(&[snap]), 1);
            // Native broker fill arrives later for the same order -> replaces synthetic row
            let native = sample_trade(
                "c1:tinvest:acc1",
                "TRD-1",
                Some("ORD-1"),
                "tinvest:operations",
            );
            assert_eq!(journal.record_trades(&[native.clone(), native]), 2);
            // Another snapshot for same order is skipped
            let snap2 = sample_trade(
                "c1:tinvest:acc1",
                "order-fill:ORD-1",
                Some("ORD-1"),
                "orders:snapshot",
            );
            assert_eq!(journal.record_trades(&[snap2]), 0);
            // Second account isolated
            let mut other = sample_trade("c2:finam:acc2", "TRD-2", Some("ORD-2"), "finam:trades");
            other.broker_id = "finam".into();
            other.connection_id = "c2".into();
            other.account_id = "acc2".into();
            other.ticker = "TEST".into();
            other.canonical_instrument = "tv:TEST@MOEX".into();
            other.executed_at = "2027-01-02T12:00:00Z".into();
            assert_eq!(journal.record_trades(&[other]), 1);
        }
        let journal = OrderJournal::open(&path);
        let all = journal.trades(&TradeJournalFilter::default());
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].trade_id, "TRD-1");
        assert_eq!(all[0].source, "tinvest:operations");
        assert_eq!(all[1].trade_id, "TRD-2");

        let by_acc = journal.trades(&TradeJournalFilter {
            account_key: Some("c1:tinvest:acc1".into()),
            ..Default::default()
        });
        assert_eq!(by_acc.len(), 1);

        let by_inst = journal.trades(&TradeJournalFilter {
            instrument: Some("test".into()),
            ..Default::default()
        });
        assert_eq!(by_inst.len(), 1);
        assert_eq!(by_inst[0].ticker, "TEST");

        let by_date = journal.trades(&TradeJournalFilter {
            from: Some("2027-01-02".into()),
            to: Some("2027-01-02".into()),
            ..Default::default()
        });
        assert_eq!(by_date.len(), 1);
        assert_eq!(by_date[0].trade_id, "TRD-2");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn memory_journal_works() {
        let journal = OrderJournal::memory();
        journal.record_cancelled("k", "o", "{}");
        assert_eq!(journal.cancelled(None).len(), 1);
        journal.record_trades(&[sample_trade("k", "t1", None, "mock:trades")]);
        assert_eq!(journal.trades(&TradeJournalFilter::default()).len(), 1);
    }
}
