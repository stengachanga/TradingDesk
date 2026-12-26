//! SQLite WAL store for analytics history (V2-6, C4).
//!
//! The store lives in the same `desk.sqlite` file as the V2-3 order journal but
//! owns its own tables and its own migration ledger (`analytics_migrations`),
//! so the journal schema is untouched. Settings: `journal_mode=WAL`,
//! `busy_timeout=5000`, `foreign_keys=ON`. Migrations are numbered and applied
//! in a transaction; a database written by a newer schema version is refused.

use std::path::Path;
use std::sync::Mutex;

use rusqlite::{params, Connection, OptionalExtension};
use rust_decimal::Decimal;

use crate::model::*;

pub const ANALYTICS_SCHEMA_VERSION: i64 = 1;

#[derive(Debug)]
pub enum StoreError {
    Sqlite(rusqlite::Error),
    /// Database schema is newer than this build supports.
    NewerSchema {
        found: i64,
        supported: i64,
    },
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Sqlite(err) => write!(f, "SQLite: {err}"),
            Self::NewerSchema { found, supported } => write!(
                f,
                "База аналитики имеет версию схемы {found}, эта версия программы поддерживает до {supported}. Обновите Desk Terminal."
            ),
        }
    }
}

impl std::error::Error for StoreError {}

impl From<rusqlite::Error> for StoreError {
    fn from(err: rusqlite::Error) -> Self {
        Self::Sqlite(err)
    }
}

const MIGRATION_1: &str = "
CREATE TABLE IF NOT EXISTS operations_ledger (
    account_key TEXT NOT NULL,
    operation_id TEXT NOT NULL,
    kind TEXT NOT NULL,
    time TEXT NOT NULL,
    date TEXT NOT NULL,
    broker_type TEXT NOT NULL DEFAULT '',
    currency TEXT NOT NULL,
    amount TEXT NOT NULL,
    quantity TEXT NOT NULL DEFAULT '0',
    price TEXT,
    fee TEXT NOT NULL DEFAULT '0',
    ticker TEXT NOT NULL DEFAULT '',
    venue TEXT NOT NULL DEFAULT '',
    instrument_type TEXT NOT NULL DEFAULT '',
    figi TEXT NOT NULL DEFAULT '',
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ','now')),
    PRIMARY KEY (account_key, operation_id)
);
CREATE INDEX IF NOT EXISTS idx_operations_account_time ON operations_ledger (account_key, time);
CREATE INDEX IF NOT EXISTS idx_operations_kind ON operations_ledger (kind);

CREATE TABLE IF NOT EXISTS daily_nav_snapshots (
    account_key TEXT NOT NULL,
    date TEXT NOT NULL,
    captured_at TEXT NOT NULL,
    nav TEXT NOT NULL,
    currency TEXT NOT NULL,
    PRIMARY KEY (account_key, date)
);

CREATE TABLE IF NOT EXISTS position_snapshots (
    account_key TEXT NOT NULL,
    date TEXT NOT NULL,
    ticker TEXT NOT NULL,
    venue TEXT NOT NULL,
    instrument_type TEXT NOT NULL DEFAULT '',
    sector TEXT NOT NULL DEFAULT '',
    quantity TEXT NOT NULL,
    price TEXT,
    avg_price TEXT,
    currency TEXT NOT NULL,
    market_value TEXT,
    PRIMARY KEY (account_key, date, ticker, venue)
);

CREATE TABLE IF NOT EXISTS cash_snapshots (
    account_key TEXT NOT NULL,
    date TEXT NOT NULL,
    currency TEXT NOT NULL,
    amount TEXT NOT NULL,
    PRIMARY KEY (account_key, date, currency)
);

CREATE TABLE IF NOT EXISTS fx_rates (
    date TEXT NOT NULL,
    base TEXT NOT NULL,
    quote TEXT NOT NULL,
    rate TEXT NOT NULL,
    source TEXT NOT NULL DEFAULT '',
    PRIMARY KEY (date, base, quote)
);

CREATE TABLE IF NOT EXISTS benchmark_series (
    series_id TEXT NOT NULL,
    date TEXT NOT NULL,
    value TEXT NOT NULL,
    PRIMARY KEY (series_id, date)
);

CREATE TABLE IF NOT EXISTS sync_state (
    account_key TEXT PRIMARY KEY,
    cursor TEXT,
    last_operation_time TEXT,
    last_sync_at TEXT,
    operations_status TEXT
);
";

const MIGRATIONS: &[(i64, &str)] = &[(1, MIGRATION_1)];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpsertStats {
    pub inserted: usize,
    pub updated: usize,
    pub unchanged: usize,
}

pub struct AnalyticsStore {
    conn: Mutex<Connection>,
    backend: &'static str,
}

fn dec(text: String) -> Decimal {
    parse_decimal(&text).unwrap_or(Decimal::ZERO)
}

fn opt_dec(text: Option<String>) -> Option<Decimal> {
    text.and_then(|t| parse_decimal(&t))
}

fn configure(conn: &Connection) -> Result<(), StoreError> {
    conn.busy_timeout(std::time::Duration::from_millis(5000))?;
    let _: String = conn.query_row("PRAGMA journal_mode=WAL", [], |row| row.get(0))?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    migrate(conn)
}

pub fn migrate(conn: &Connection) -> Result<(), StoreError> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS analytics_migrations (
            version INTEGER PRIMARY KEY,
            applied_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ','now'))
        );",
    )?;
    let current: i64 = conn.query_row(
        "SELECT COALESCE(MAX(version), 0) FROM analytics_migrations",
        [],
        |row| row.get(0),
    )?;
    if current > ANALYTICS_SCHEMA_VERSION {
        return Err(StoreError::NewerSchema {
            found: current,
            supported: ANALYTICS_SCHEMA_VERSION,
        });
    }
    for (version, sql) in MIGRATIONS {
        if *version <= current {
            continue;
        }
        conn.execute_batch("BEGIN IMMEDIATE;")?;
        let result = conn.execute_batch(sql).and_then(|_| {
            conn.execute(
                "INSERT OR IGNORE INTO analytics_migrations (version) VALUES (?1)",
                params![version],
            )
            .map(|_| ())
        });
        match result {
            Ok(()) => conn.execute_batch("COMMIT;")?,
            Err(err) => {
                let _ = conn.execute_batch("ROLLBACK;");
                return Err(err.into());
            }
        }
    }
    Ok(())
}

impl AnalyticsStore {
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let conn = Connection::open(path)?;
        configure(&conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
            backend: "sqlite",
        })
    }

    pub fn memory() -> Result<Self, StoreError> {
        let conn = Connection::open_in_memory()?;
        configure(&conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
            backend: "memory",
        })
    }

    pub fn backend(&self) -> &'static str {
        self.backend
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn schema_version(&self) -> i64 {
        let conn = self.lock();
        conn.query_row(
            "SELECT COALESCE(MAX(version), 0) FROM analytics_migrations",
            [],
            |row| row.get(0),
        )
        .unwrap_or(0)
    }

    pub fn journal_mode(&self) -> String {
        let conn = self.lock();
        conn.query_row("PRAGMA journal_mode", [], |row| row.get(0))
            .unwrap_or_default()
    }

    /// Idempotent upsert by (account_key, operation_id).
    pub fn upsert_operations(&self, ops: &[OperationRecord]) -> Result<UpsertStats, StoreError> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        let mut stats = UpsertStats::default();
        for op in ops {
            let existing: Option<(String, String, String, String)> = tx
                .query_row(
                    "SELECT kind, time, amount, quantity FROM operations_ledger WHERE account_key = ?1 AND operation_id = ?2",
                    params![op.account_key, op.operation_id],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
                )
                .optional()?;
            let same = existing.as_ref().is_some_and(|(k, t, a, q)| {
                k == op.kind.as_str()
                    && t == &op.time
                    && dec(a.clone()) == op.amount
                    && dec(q.clone()) == op.quantity
            });
            tx.execute(
                "INSERT INTO operations_ledger
                  (account_key, operation_id, kind, time, date, broker_type, currency, amount, quantity, price, fee, ticker, venue, instrument_type, figi)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
                 ON CONFLICT(account_key, operation_id) DO UPDATE SET
                   kind = excluded.kind, time = excluded.time, date = excluded.date,
                   broker_type = excluded.broker_type, currency = excluded.currency,
                   amount = excluded.amount, quantity = excluded.quantity, price = excluded.price,
                   fee = excluded.fee, ticker = excluded.ticker, venue = excluded.venue,
                   instrument_type = excluded.instrument_type, figi = excluded.figi,
                   updated_at = strftime('%Y-%m-%dT%H:%M:%SZ','now')",
                params![
                    op.account_key,
                    op.operation_id,
                    op.kind.as_str(),
                    op.time,
                    op.date(),
                    op.broker_type,
                    op.currency.to_ascii_uppercase(),
                    dec_str(op.amount),
                    dec_str(op.quantity),
                    op.price.map(dec_str),
                    dec_str(op.fee),
                    op.ticker,
                    op.venue,
                    op.instrument_type,
                    op.figi,
                ],
            )?;
            match (existing.is_some(), same) {
                (false, _) => stats.inserted += 1,
                (true, true) => stats.unchanged += 1,
                (true, false) => stats.updated += 1,
            }
        }
        tx.commit()?;
        Ok(stats)
    }

    pub fn operations(
        &self,
        account_keys: Option<&[String]>,
    ) -> Result<Vec<OperationRecord>, StoreError> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT account_key, operation_id, kind, time, broker_type, currency, amount, quantity, price, fee, ticker, venue, instrument_type, figi
             FROM operations_ledger ORDER BY time, account_key, operation_id",
        )?;
        let rows = stmt.query_map([], |row| {
            let kind: String = row.get(2)?;
            Ok(OperationRecord {
                account_key: row.get(0)?,
                operation_id: row.get(1)?,
                kind: OpKind::parse(&kind).unwrap_or(OpKind::Other),
                time: row.get(3)?,
                broker_type: row.get(4)?,
                currency: row.get(5)?,
                amount: dec(row.get(6)?),
                quantity: dec(row.get(7)?),
                price: opt_dec(row.get(8)?),
                fee: dec(row.get(9)?),
                ticker: row.get(10)?,
                venue: row.get(11)?,
                instrument_type: row.get(12)?,
                figi: row.get(13)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            let op = row?;
            if account_keys.is_none_or(|keys| keys.contains(&op.account_key)) {
                out.push(op);
            }
        }
        Ok(out)
    }

    pub fn count_operations(&self, account_key: Option<&str>) -> Result<i64, StoreError> {
        let conn = self.lock();
        Ok(match account_key {
            Some(key) => conn.query_row(
                "SELECT COUNT(*) FROM operations_ledger WHERE account_key = ?1",
                params![key],
                |r| r.get(0),
            )?,
            None => conn.query_row("SELECT COUNT(*) FROM operations_ledger", [], |r| r.get(0))?,
        })
    }

    /// Record (or replace) the NAV snapshot of an account for a day, with its positions and cash.
    pub fn record_snapshot(
        &self,
        nav: &NavSnapshot,
        positions: &[PositionSnapshot],
        cash: &[CashSnapshot],
    ) -> Result<(), StoreError> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO daily_nav_snapshots (account_key, date, captured_at, nav, currency) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(account_key, date) DO UPDATE SET captured_at = excluded.captured_at, nav = excluded.nav, currency = excluded.currency",
            params![nav.account_key, nav.date, nav.captured_at, dec_str(nav.nav), nav.currency.to_ascii_uppercase()],
        )?;
        tx.execute(
            "DELETE FROM position_snapshots WHERE account_key = ?1 AND date = ?2",
            params![nav.account_key, nav.date],
        )?;
        tx.execute(
            "DELETE FROM cash_snapshots WHERE account_key = ?1 AND date = ?2",
            params![nav.account_key, nav.date],
        )?;
        for p in positions {
            tx.execute(
                "INSERT OR REPLACE INTO position_snapshots
                 (account_key, date, ticker, venue, instrument_type, sector, quantity, price, avg_price, currency, market_value)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                params![
                    nav.account_key,
                    nav.date,
                    p.ticker,
                    p.venue,
                    p.instrument_type,
                    p.sector,
                    dec_str(p.quantity),
                    p.price.map(dec_str),
                    p.avg_price.map(dec_str),
                    p.currency.to_ascii_uppercase(),
                    p.market_value.map(dec_str),
                ],
            )?;
        }
        for c in cash {
            tx.execute(
                "INSERT OR REPLACE INTO cash_snapshots (account_key, date, currency, amount) VALUES (?1, ?2, ?3, ?4)",
                params![nav.account_key, nav.date, c.currency.to_ascii_uppercase(), dec_str(c.amount)],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn nav_snapshots(
        &self,
        account_keys: Option<&[String]>,
    ) -> Result<Vec<NavSnapshot>, StoreError> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT account_key, date, captured_at, nav, currency FROM daily_nav_snapshots ORDER BY date, account_key",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(NavSnapshot {
                account_key: row.get(0)?,
                date: row.get(1)?,
                captured_at: row.get(2)?,
                nav: dec(row.get(3)?),
                currency: row.get(4)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            let s = row?;
            if account_keys.is_none_or(|keys| keys.contains(&s.account_key)) {
                out.push(s);
            }
        }
        Ok(out)
    }

    /// Positions of the latest snapshot date ≤ `on_or_before` (or latest overall) for each account.
    pub fn latest_positions(
        &self,
        account_keys: Option<&[String]>,
        on_or_before: Option<&str>,
    ) -> Result<Vec<PositionSnapshot>, StoreError> {
        let navs = self.nav_snapshots(account_keys)?;
        let mut latest: std::collections::BTreeMap<String, String> = Default::default();
        for n in &navs {
            if on_or_before.is_some_and(|d| n.date.as_str() > d) {
                continue;
            }
            let e = latest.entry(n.account_key.clone()).or_default();
            if n.date > *e {
                *e = n.date.clone();
            }
        }
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT account_key, date, ticker, venue, instrument_type, sector, quantity, price, avg_price, currency, market_value
             FROM position_snapshots WHERE account_key = ?1 AND date = ?2 ORDER BY ticker, venue",
        )?;
        let mut out = Vec::new();
        for (account, date) in latest {
            let rows = stmt.query_map(params![account, date], |row| {
                Ok(PositionSnapshot {
                    account_key: row.get(0)?,
                    date: row.get(1)?,
                    ticker: row.get(2)?,
                    venue: row.get(3)?,
                    instrument_type: row.get(4)?,
                    sector: row.get(5)?,
                    quantity: dec(row.get(6)?),
                    price: opt_dec(row.get(7)?),
                    avg_price: opt_dec(row.get(8)?),
                    currency: row.get(9)?,
                    market_value: opt_dec(row.get(10)?),
                })
            })?;
            for row in rows {
                out.push(row?);
            }
        }
        Ok(out)
    }

    pub fn latest_cash(
        &self,
        account_keys: Option<&[String]>,
        on_or_before: Option<&str>,
    ) -> Result<Vec<CashSnapshot>, StoreError> {
        let navs = self.nav_snapshots(account_keys)?;
        let mut latest: std::collections::BTreeMap<String, String> = Default::default();
        for n in &navs {
            if on_or_before.is_some_and(|d| n.date.as_str() > d) {
                continue;
            }
            let e = latest.entry(n.account_key.clone()).or_default();
            if n.date > *e {
                *e = n.date.clone();
            }
        }
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT account_key, date, currency, amount FROM cash_snapshots WHERE account_key = ?1 AND date = ?2 ORDER BY currency",
        )?;
        let mut out = Vec::new();
        for (account, date) in latest {
            let rows = stmt.query_map(params![account, date], |row| {
                Ok(CashSnapshot {
                    account_key: row.get(0)?,
                    date: row.get(1)?,
                    currency: row.get(2)?,
                    amount: dec(row.get(3)?),
                })
            })?;
            for row in rows {
                out.push(row?);
            }
        }
        Ok(out)
    }

    pub fn upsert_fx_rates(&self, rates: &[FxRate]) -> Result<usize, StoreError> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        for r in rates {
            tx.execute(
                "INSERT INTO fx_rates (date, base, quote, rate, source) VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(date, base, quote) DO UPDATE SET rate = excluded.rate, source = excluded.source",
                params![r.date, r.base.to_ascii_uppercase(), r.quote.to_ascii_uppercase(), dec_str(r.rate), r.source],
            )?;
        }
        tx.commit()?;
        Ok(rates.len())
    }

    pub fn fx_rates(&self) -> Result<Vec<FxRate>, StoreError> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT date, base, quote, rate, source FROM fx_rates ORDER BY date, base, quote",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(FxRate {
                date: row.get(0)?,
                base: row.get(1)?,
                quote: row.get(2)?,
                rate: dec(row.get(3)?),
                source: row.get(4)?,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn upsert_benchmark(&self, points: &[BenchmarkPoint]) -> Result<usize, StoreError> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        for p in points {
            tx.execute(
                "INSERT INTO benchmark_series (series_id, date, value) VALUES (?1, ?2, ?3)
                 ON CONFLICT(series_id, date) DO UPDATE SET value = excluded.value",
                params![p.series_id.to_ascii_uppercase(), p.date, dec_str(p.value)],
            )?;
        }
        tx.commit()?;
        Ok(points.len())
    }

    pub fn benchmark(&self, series_id: &str) -> Result<Vec<BenchmarkPoint>, StoreError> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT series_id, date, value FROM benchmark_series WHERE series_id = ?1 ORDER BY date",
        )?;
        let rows = stmt.query_map(params![series_id.to_ascii_uppercase()], |row| {
            Ok(BenchmarkPoint {
                series_id: row.get(0)?,
                date: row.get(1)?,
                value: dec(row.get(2)?),
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    pub fn set_sync_state(&self, state: &SyncState) -> Result<(), StoreError> {
        let conn = self.lock();
        conn.execute(
            "INSERT INTO sync_state (account_key, cursor, last_operation_time, last_sync_at, operations_status)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(account_key) DO UPDATE SET cursor = excluded.cursor,
               last_operation_time = excluded.last_operation_time, last_sync_at = excluded.last_sync_at,
               operations_status = excluded.operations_status",
            params![
                state.account_key,
                state.cursor,
                state.last_operation_time,
                state.last_sync_at,
                state.operations_status
            ],
        )?;
        Ok(())
    }

    pub fn sync_state(&self, account_key: &str) -> Result<Option<SyncState>, StoreError> {
        let conn = self.lock();
        Ok(conn
            .query_row(
                "SELECT account_key, cursor, last_operation_time, last_sync_at, operations_status FROM sync_state WHERE account_key = ?1",
                params![account_key],
                |row| {
                    Ok(SyncState {
                        account_key: row.get(0)?,
                        cursor: row.get(1)?,
                        last_operation_time: row.get(2)?,
                        last_sync_at: row.get(3)?,
                        operations_status: row.get(4)?,
                    })
                },
            )
            .optional()?)
    }

    /// Account keys that have any stored history (operations or snapshots).
    pub fn known_account_keys(&self) -> Result<Vec<String>, StoreError> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT account_key FROM operations_ledger UNION SELECT account_key FROM daily_nav_snapshots UNION SELECT account_key FROM sync_state ORDER BY 1",
        )?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }
}
