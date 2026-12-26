//! Local SQLite journal (V2-3, C4): terminal order states shared by the local
//! HTTP backend and the separate desk-mcp process.
//!
//! The broker snapshot stays the source of truth for active orders (NFR-REL-1).
//! The journal keeps orders cancelled through Desk Terminal so they survive a
//! restart and are visible to desk-mcp. Rows are keyed by (accountKey, orderId),
//! so two connections never mix their orders.
//!
//! journal_mode=WAL, busy_timeout=5s. If the database cannot be opened the
//! journal degrades to memory and reports backend "memory".

use std::path::Path;
use std::sync::Mutex;

use rusqlite::{params, Connection};

const SCHEMA_VERSION: i64 = 1;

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
         );",
    )?;
    conn.execute(
        "INSERT OR IGNORE INTO journal_meta (key, value) VALUES ('schema_version', ?1)",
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
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn memory_journal_works() {
        let journal = OrderJournal::memory();
        journal.record_cancelled("k", "o", "{}");
        assert_eq!(journal.cancelled(None).len(), 1);
    }
}
