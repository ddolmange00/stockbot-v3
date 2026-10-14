//! The Toss account store: one SQLite file (WAL) instead of the Python
//! producer's JSON files.
//!
//! | table | replaces | rows |
//! |---|---|---|
//! | `snapshot_latest` | `data/state/external_broker_snapshot.json` | the latest redacted snapshot, one row |
//! | `snapshot_history` | — (the Python poller overwrote it) | every distinct `snapshot_id`, first and last seen |
//! | `sync_receipts` + `position_events` | `data/ledger/external_broker_sync_receipts/events/*.json` | one receipt per sync; each event once (its id is the key the de-duplication reads) |
//! | `sync_attempts` | `data/ledger/external_broker_sync_receipts/attempts/*.json` | one attempt per cycle, failures included |
//! | `orders` | `data/state/toss_orders/*.json` | `toss_order.v1`, one per order id |
//! | `entry_reviews` | `data/state/toss_entry_reviews/*.json` | `toss_entry_review.v1`, one per position id |
//! | `pnl_samples` | `data/learning/toss_pnl_samples/<day>.json` | `toss_pnl_sample.v1`, one per KST day |
//! | `capital_samples` | `data/learning/capital_samples/<day>.json` | `capital_snapshot.v2` (v1 before 2026-10-11, restated by `recompute-capital` where its snapshot is kept), one per KST day |
//! | `capital_flows` | `data/learning/capital_flows[-<day>].jsonl` | `capital_flow.v1`, append-only, in the legacy read order |
//!
//! Each row keeps its document as compact JSON (`doc`) — the same object the
//! Python producer wrote, so a reader projects it exactly as it projected the
//! file — beside the key columns a query needs. `written_at_us` is when this
//! store last wrote the row (a reader's "modified" time).
//!
//! One writer: `stock-broker-view` (or its `migrate`, into a new file). The
//! desk opens the file read-only and re-reads it when `PRAGMA data_version`
//! moves.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{Connection, OpenFlags, OptionalExtension, Transaction, params};
use serde_json::Value;

use crate::snapshot::{PositionEvent, Receipt};

/// The store, below the repository root.
pub const DB_REL: &str = "data/state/toss_account.sqlite";
/// `meta.schema`.
pub const SCHEMA: &str = "toss_account.v1";
/// `meta` key: when the order history was last read whole from Toss (UTC
/// microseconds). An unchanged order row keeps its old `written_at_us`, so the
/// rows alone cannot tell a fresh history from one the service stopped reading.
pub const ORDERS_PULLED_KEY: &str = "orders_pulled_at_us";
/// `meta` key: the fingerprint of the Toss account the latest snapshot was read from
/// (`stock_broker_toss::model::account_fingerprint` of its `accountSeq`), written in the same
/// transaction as the snapshot. The live execd states the same fingerprint per live account, so
/// the desk compares the two before it compares any holding (lead 2026-10-15).
pub const ACCOUNT_FINGERPRINT_KEY: &str = "account_fingerprint";
/// The schema of the `order_limits` row's document (written by
/// `service::Service`'s limits read, read by the desk's order preview): what
/// Toss itself states an order would meet — the commission rates, and per
/// held symbol its sellable quantity and its price limits.
pub const ORDER_LIMITS_SCHEMA: &str = "toss_order_limits.v1";
/// How long a statement waits for the other side's lock.
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// The schema, applied when the writer opens the file.
pub const DDL: &str = "\
CREATE TABLE IF NOT EXISTS meta (
  key TEXT PRIMARY KEY,
  value TEXT NOT NULL
) STRICT;
CREATE TABLE IF NOT EXISTS snapshot_latest (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  sync_id TEXT,
  snapshot_id TEXT NOT NULL,
  observed_at TEXT NOT NULL,
  doc TEXT NOT NULL,
  written_at_us INTEGER NOT NULL
) STRICT;
CREATE TABLE IF NOT EXISTS snapshot_history (
  snapshot_id TEXT PRIMARY KEY,
  first_observed_at TEXT NOT NULL,
  last_observed_at TEXT NOT NULL,
  doc TEXT NOT NULL
) STRICT;
CREATE TABLE IF NOT EXISTS sync_receipts (
  sync_id TEXT PRIMARY KEY,
  observed_at TEXT NOT NULL,
  previous_snapshot_id TEXT,
  snapshot_id TEXT NOT NULL,
  doc TEXT NOT NULL,
  written_at_us INTEGER NOT NULL
) STRICT;
CREATE INDEX IF NOT EXISTS sync_receipts_by_time ON sync_receipts (observed_at);
CREATE TABLE IF NOT EXISTS position_events (
  event_id TEXT PRIMARY KEY,
  sync_id TEXT NOT NULL,
  seq INTEGER NOT NULL,
  event_type TEXT NOT NULL,
  position_id TEXT NOT NULL,
  symbol TEXT NOT NULL,
  doc TEXT NOT NULL
) STRICT;
CREATE INDEX IF NOT EXISTS position_events_by_sync ON position_events (sync_id, seq);
CREATE TABLE IF NOT EXISTS sync_attempts (
  attempt_id TEXT PRIMARY KEY,
  started_at TEXT NOT NULL,
  status TEXT NOT NULL,
  doc TEXT NOT NULL,
  written_at_us INTEGER NOT NULL
) STRICT;
CREATE INDEX IF NOT EXISTS sync_attempts_by_time ON sync_attempts (started_at);
CREATE TABLE IF NOT EXISTS orders (
  order_id TEXT PRIMARY KEY,
  sort_stamp TEXT NOT NULL,
  doc TEXT NOT NULL,
  written_at_us INTEGER NOT NULL
) STRICT;
CREATE TABLE IF NOT EXISTS entry_reviews (
  position_id TEXT PRIMARY KEY,
  doc TEXT NOT NULL,
  written_at_us INTEGER NOT NULL
) STRICT;
CREATE TABLE IF NOT EXISTS pnl_samples (
  kst_date TEXT PRIMARY KEY,
  doc TEXT NOT NULL,
  written_at_us INTEGER NOT NULL
) STRICT;
CREATE TABLE IF NOT EXISTS capital_samples (
  kst_date TEXT PRIMARY KEY,
  doc TEXT NOT NULL,
  written_at_us INTEGER NOT NULL
) STRICT;
CREATE TABLE IF NOT EXISTS capital_flows (
  seq INTEGER PRIMARY KEY,
  flow_key TEXT NOT NULL,
  partition TEXT NOT NULL,
  doc TEXT NOT NULL,
  written_at_us INTEGER NOT NULL
) STRICT;
CREATE TABLE IF NOT EXISTS order_limits (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  doc TEXT NOT NULL,
  written_at_us INTEGER NOT NULL
) STRICT;
INSERT OR IGNORE INTO meta (key, value) VALUES ('schema', 'toss_account.v1');
";

/// A store failure, safe to show (no value of a row).
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// SQLite refused.
    #[error("{DB_REL}: {0}")]
    Sql(#[from] rusqlite::Error),
    /// The file is not this schema.
    #[error("{DB_REL}: schema is {0}, this build reads {SCHEMA}")]
    Schema(String),
    /// A stored document did not parse.
    #[error("{DB_REL}: a stored document is not JSON ({0})")]
    Doc(String),
    /// Filesystem.
    #[error("{0}")]
    Io(String),
}

/// Result of a store operation.
pub type Result<T> = std::result::Result<T, StoreError>;

fn doc_text(value: &Value) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "null".to_string())
}

fn parse_doc(text: &str) -> Result<Value> {
    serde_json::from_str(text).map_err(|error| StoreError::Doc(error.to_string()))
}

/// `str(row.get("filled_at") or row.get("ordered_at") or "")` — the key
/// `load_toss_orders` sorts by (latest first).
pub fn order_sort_stamp(row: &Value) -> String {
    for key in ["filled_at", "ordered_at"] {
        let value = row.get(key);
        if crate::py::truthy(value) {
            return value.and_then(crate::py::py_str).unwrap_or_default();
        }
    }
    String::new()
}

/// The writer's handle.
pub struct Store {
    conn: Connection,
    path: PathBuf,
}

impl std::fmt::Debug for Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Store").field("path", &self.path).finish()
    }
}

impl Store {
    /// Opens (creating when absent) the store at `path`: WAL, busy timeout,
    /// schema applied and checked.
    ///
    /// # Errors
    ///
    /// [`StoreError`] when the file cannot be opened, is not WAL, or holds
    /// another schema.
    pub fn open(path: &Path) -> Result<Store> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)
                .map_err(|error| StoreError::Io(format!("{}: {error}", dir.display())))?;
        }
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_CREATE
                | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.busy_timeout(BUSY_TIMEOUT)?;
        let mode: String = conn.query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))?;
        if !mode.eq_ignore_ascii_case("wal") {
            return Err(StoreError::Schema(format!("journal_mode {mode}")));
        }
        conn.execute_batch("PRAGMA synchronous = NORMAL;")?;
        conn.execute_batch(DDL)?;
        check_schema(&conn)?;
        Ok(Store {
            conn,
            path: path.to_path_buf(),
        })
    }

    /// The file.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The connection (the migration's bulk inserts).
    pub fn connection(&mut self) -> &mut Connection {
        &mut self.conn
    }

    /// The latest snapshot document.
    ///
    /// # Errors
    ///
    /// SQLite, or a stored document that is not JSON.
    pub fn latest_snapshot(&self) -> Result<Option<Value>> {
        let text: Option<String> = self
            .conn
            .query_row("SELECT doc FROM snapshot_latest WHERE id = 1", [], |row| {
                row.get(0)
            })
            .optional()?;
        text.as_deref().map(parse_doc).transpose()
    }

    /// Event ids a receipt other than `sync_id` recorded
    /// (`_recorded_event_ids(receipts_dir, exclude_path=…)`).
    ///
    /// # Errors
    ///
    /// SQLite.
    pub fn recorded_event_ids(&self, ids: &[&str], sync_id: &str) -> Result<HashSet<String>> {
        let mut seen = HashSet::new();
        let mut statement = self.conn.prepare_cached(
            "SELECT 1 FROM position_events WHERE event_id = ?1 AND sync_id <> ?2",
        )?;
        for id in ids {
            if statement.exists(params![id, sync_id])? {
                seen.insert((*id).to_string());
            }
        }
        Ok(seen)
    }

    /// Commits one sync atomically: the receipt and its events, the snapshot
    /// history row, the latest snapshot and the fingerprint of the account it was
    /// read from ([`ACCOUNT_FINGERPRINT_KEY`]). (The Python producer wrote the
    /// receipt before the snapshot so a crash between the two could not lose an
    /// event; one transaction makes the pair all-or-nothing.)
    ///
    /// # Errors
    ///
    /// SQLite; nothing is written then.
    pub fn commit_sync(
        &mut self,
        receipt: &Receipt,
        snapshot: &Value,
        account_fingerprint: &str,
        now_us: i64,
    ) -> Result<()> {
        let tx = self.conn.transaction()?;
        insert_receipt(&tx, &receipt.to_value(), now_us)?;
        put_snapshot(&tx, Some(&receipt.sync_id), snapshot, now_us)?;
        tx.execute(
            "INSERT INTO meta (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![ACCOUNT_FINGERPRINT_KEY, account_fingerprint],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Replaces the attempt row.
    ///
    /// # Errors
    ///
    /// SQLite.
    pub fn put_attempt(&mut self, doc: &Value, now_us: i64) -> Result<()> {
        insert_attempt(&self.conn, doc, now_us)
    }

    /// Replaces the order limits row ([`ORDER_LIMITS_SCHEMA`]) — the latest
    /// read only; the snapshot and its events never hold these values.
    ///
    /// # Errors
    ///
    /// SQLite.
    pub fn put_order_limits(&mut self, doc: &Value, now_us: i64) -> Result<()> {
        self.conn.execute(
            "INSERT INTO order_limits (id, doc, written_at_us) VALUES (1, ?1, ?2)
             ON CONFLICT(id) DO UPDATE SET doc = excluded.doc, written_at_us = excluded.written_at_us",
            params![doc_text(doc), now_us],
        )?;
        Ok(())
    }

    /// `upsert_toss_orders`: every row with an `order_id`, replaced whole, and
    /// [`ORDERS_PULLED_KEY`] stamped — the caller passes the whole history it
    /// just read, so this is the record that the read succeeded.
    ///
    /// # Errors
    ///
    /// SQLite.
    pub fn upsert_orders(&mut self, rows: &[Value], now_us: i64) -> Result<usize> {
        let tx = self.conn.transaction()?;
        let mut written = 0;
        for row in rows {
            if put_order(&tx, row, now_us)? {
                written += 1;
            }
        }
        tx.execute(
            "INSERT OR REPLACE INTO meta (key, value) VALUES (?1, ?2)",
            params![ORDERS_PULLED_KEY, now_us.to_string()],
        )?;
        tx.commit()?;
        Ok(written)
    }

    /// Orders, latest first by `order_sort_stamp` (`load_toss_orders(limit)`).
    ///
    /// # Errors
    ///
    /// SQLite, or a stored document that is not JSON.
    pub fn orders_latest_first(&self, limit: usize) -> Result<Vec<Value>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT doc FROM orders ORDER BY sort_stamp DESC, order_id ASC LIMIT ?1",
        )?;
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let rows = statement.query_map(params![limit], |row| row.get::<_, String>(0))?;
        rows.map(|text| parse_doc(&text?)).collect()
    }

    /// One entry review.
    ///
    /// # Errors
    ///
    /// SQLite, or a stored document that is not JSON.
    pub fn entry_review(&self, position_id: &str) -> Result<Option<Value>> {
        let text: Option<String> = self
            .conn
            .query_row(
                "SELECT doc FROM entry_reviews WHERE position_id = ?1",
                params![position_id],
                |row| row.get(0),
            )
            .optional()?;
        text.as_deref().map(parse_doc).transpose()
    }

    /// Every entry review, by position id.
    ///
    /// # Errors
    ///
    /// SQLite, or a stored document that is not JSON.
    pub fn entry_reviews(&self) -> Result<Vec<Value>> {
        self.docs("SELECT doc FROM entry_reviews ORDER BY position_id")
    }

    /// Replaces an entry review (only when its document changed).
    ///
    /// # Errors
    ///
    /// SQLite.
    pub fn put_entry_review(&mut self, position_id: &str, doc: &Value, now_us: i64) -> Result<()> {
        put_keyed(
            &self.conn,
            "entry_reviews",
            "position_id",
            position_id,
            doc,
            now_us,
        )
    }

    /// Replaces a KST day's `toss_pnl_sample.v1`.
    ///
    /// # Errors
    ///
    /// SQLite.
    pub fn put_pnl_sample(&mut self, day: &str, doc: &Value, now_us: i64) -> Result<()> {
        put_keyed(&self.conn, "pnl_samples", "kst_date", day, doc, now_us)
    }

    /// Replaces a KST day's capital snapshot.
    ///
    /// # Errors
    ///
    /// SQLite.
    pub fn put_capital_sample(&mut self, day: &str, doc: &Value, now_us: i64) -> Result<()> {
        put_keyed(&self.conn, "capital_samples", "kst_date", day, doc, now_us)
    }

    /// Every capital snapshot, by KST day (`load_capital_snapshots`).
    ///
    /// # Errors
    ///
    /// SQLite, or a stored document that is not JSON.
    pub fn capital_samples(&self) -> Result<Vec<Value>> {
        self.docs("SELECT doc FROM capital_samples ORDER BY kst_date")
    }

    /// Every capital-flow row, in the legacy read order.
    ///
    /// # Errors
    ///
    /// SQLite, or a stored document that is not JSON.
    pub fn capital_flow_rows(&self) -> Result<Vec<Value>> {
        self.docs("SELECT doc FROM capital_flows ORDER BY seq")
    }

    /// Appends a capital-flow row (`append_dated_jsonl`); `partition` is the
    /// KST date its `at_utc` falls on (the legacy file it would have gone to).
    ///
    /// # Errors
    ///
    /// SQLite.
    pub fn append_capital_flow(
        &mut self,
        flow_key: &str,
        partition: &str,
        doc: &Value,
        now_us: i64,
    ) -> Result<()> {
        insert_flow(&self.conn, flow_key, partition, doc, now_us)
    }

    fn docs(&self, sql: &str) -> Result<Vec<Value>> {
        let mut statement = self.conn.prepare_cached(sql)?;
        let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
        rows.map(|text| parse_doc(&text?)).collect()
    }
}

fn check_schema(conn: &Connection) -> Result<()> {
    let schema: Option<String> = conn
        .query_row("SELECT value FROM meta WHERE key = 'schema'", [], |row| {
            row.get(0)
        })
        .optional()?;
    match schema {
        Some(schema) if schema == SCHEMA => Ok(()),
        other => Err(StoreError::Schema(other.unwrap_or_else(|| "absent".into()))),
    }
}

/// Inserts a receipt and its events (events a receipt already recorded are
/// kept once: the first receipt owns them).
pub(crate) fn insert_receipt(tx: &Connection, receipt: &Value, now_us: i64) -> Result<usize> {
    let text = |key: &str| receipt.get(key).and_then(Value::as_str).map(str::to_string);
    let sync_id = text("sync_id").unwrap_or_default();
    tx.execute(
        "INSERT OR REPLACE INTO sync_receipts
           (sync_id, observed_at, previous_snapshot_id, snapshot_id, doc, written_at_us)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            sync_id,
            text("observed_at").unwrap_or_default(),
            text("previous_snapshot_id"),
            text("snapshot_id").unwrap_or_default(),
            doc_text(receipt),
            now_us
        ],
    )?;
    let mut inserted = 0;
    if let Some(events) = receipt.get("events").and_then(Value::as_array) {
        let mut statement = tx.prepare_cached(
            "INSERT OR IGNORE INTO position_events
               (event_id, sync_id, seq, event_type, position_id, symbol, doc)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        )?;
        for (seq, event) in events.iter().enumerate() {
            let Some(parsed) = PositionEvent::from_value(event) else {
                continue;
            };
            inserted += statement.execute(params![
                parsed.event_id,
                sync_id,
                i64::try_from(seq).unwrap_or(i64::MAX),
                parsed.event_type,
                parsed.position_id,
                parsed.symbol,
                doc_text(event)
            ])?;
        }
    }
    Ok(inserted)
}

/// Replaces the latest snapshot and records it in the history.
pub(crate) fn put_snapshot(
    tx: &Transaction<'_>,
    sync_id: Option<&str>,
    doc: &Value,
    now_us: i64,
) -> Result<()> {
    let snapshot_id = doc
        .get("snapshot_id")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let observed_at = doc
        .get("observed_at")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let text = doc_text(doc);
    tx.execute(
        "INSERT INTO snapshot_history (snapshot_id, first_observed_at, last_observed_at, doc)
         VALUES (?1, ?2, ?2, ?3)
         ON CONFLICT (snapshot_id) DO UPDATE SET last_observed_at = excluded.last_observed_at
           WHERE excluded.last_observed_at > snapshot_history.last_observed_at",
        params![snapshot_id, observed_at, text],
    )?;
    tx.execute(
        "INSERT OR REPLACE INTO snapshot_latest
           (id, sync_id, snapshot_id, observed_at, doc, written_at_us)
         VALUES (1, ?1, ?2, ?3, ?4, ?5)",
        params![sync_id, snapshot_id, observed_at, text, now_us],
    )?;
    Ok(())
}

pub(crate) fn insert_attempt(conn: &Connection, doc: &Value, now_us: i64) -> Result<()> {
    let text = |key: &str| {
        doc.get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    conn.execute(
        "INSERT OR REPLACE INTO sync_attempts (attempt_id, started_at, status, doc, written_at_us)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            text("attempt_id"),
            text("started_at"),
            text("status"),
            doc_text(doc),
            now_us
        ],
    )?;
    Ok(())
}

/// `upsert_toss_orders` for one row: `false` for a row without an order id.
pub(crate) fn put_order(conn: &Connection, row: &Value, now_us: i64) -> Result<bool> {
    let Some(order_id) = row.get("order_id").and_then(Value::as_str) else {
        return Ok(false);
    };
    let text = doc_text(row);
    let unchanged: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM orders WHERE order_id = ?1 AND doc = ?2",
            params![order_id, text],
            |r| r.get(0),
        )
        .optional()?;
    if unchanged.is_none() {
        conn.execute(
            "INSERT OR REPLACE INTO orders (order_id, sort_stamp, doc, written_at_us)
             VALUES (?1, ?2, ?3, ?4)",
            params![order_id, order_sort_stamp(row), text, now_us],
        )?;
    }
    Ok(true)
}

/// Replaces one keyed document, leaving an identical one (and its write time)
/// alone.
pub(crate) fn put_keyed(
    conn: &Connection,
    table: &str,
    key_column: &str,
    key: &str,
    doc: &Value,
    now_us: i64,
) -> Result<()> {
    let text = doc_text(doc);
    let unchanged: Option<i64> = conn
        .query_row(
            &format!("SELECT 1 FROM {table} WHERE {key_column} = ?1 AND doc = ?2"),
            params![key, text],
            |r| r.get(0),
        )
        .optional()?;
    if unchanged.is_none() {
        conn.execute(
            &format!(
                "INSERT OR REPLACE INTO {table} ({key_column}, doc, written_at_us) VALUES (?1, ?2, ?3)"
            ),
            params![key, text, now_us],
        )?;
    }
    Ok(())
}

/// `capital_samples` as `(kst_date, document)`, by day.
///
/// # Errors
///
/// SQLite, or a stored document that is not JSON.
pub fn capital_rows(conn: &Connection) -> Result<Vec<(String, Value)>> {
    let mut statement =
        conn.prepare_cached("SELECT kst_date, doc FROM capital_samples ORDER BY kst_date")?;
    let rows = statement.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    rows.map(|row| -> Result<(String, Value)> {
        let (day, text) = row?;
        Ok((day, parse_doc(&text)?))
    })
    .collect()
}

/// The `snapshot_history` document of `snapshot_id` (the snapshot as first
/// stored: its content is its id, its `observed_at` the first sighting).
///
/// # Errors
///
/// SQLite, or a stored document that is not JSON.
pub fn history_doc(conn: &Connection, snapshot_id: &str) -> Result<Option<Value>> {
    let text: Option<String> = conn
        .query_row(
            "SELECT doc FROM snapshot_history WHERE snapshot_id = ?1",
            params![snapshot_id],
            |row| row.get(0),
        )
        .optional()?;
    text.as_deref().map(parse_doc).transpose()
}

pub(crate) fn insert_flow(
    conn: &Connection,
    flow_key: &str,
    partition: &str,
    doc: &Value,
    now_us: i64,
) -> Result<()> {
    conn.execute(
        "INSERT INTO capital_flows (flow_key, partition, doc, written_at_us) VALUES (?1, ?2, ?3, ?4)",
        params![flow_key, partition, doc_text(doc), now_us],
    )?;
    Ok(())
}

// ── the reader (the desk) ───────────────────────────────────────────────────

/// One table as a reader sees it: its rows (key, document) in key order and
/// when it was last written.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Table {
    /// `(key, document)`, in the table's reading order.
    pub rows: Vec<(String, Value)>,
    /// `MAX(written_at_us)`; `None` for an empty table.
    pub written_us: Option<i64>,
}

/// Everything the account page reads, from one read transaction.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AccountRead {
    /// The latest snapshot (`None` = never written).
    pub snapshot: Option<(Value, i64)>,
    /// [`ORDERS_PULLED_KEY`]: the last whole order-history read (`None` = never
    /// recorded, e.g. a store from before the key or one only migrated).
    pub orders_pulled_us: Option<i64>,
    /// [`ACCOUNT_FINGERPRINT_KEY`]: the account the latest snapshot was read from
    /// (`None` = no sync committed since the key existed).
    pub account_fingerprint: Option<String>,
    /// `orders` by order id.
    pub orders: Table,
    /// `entry_reviews` by position id.
    pub reviews: Table,
    /// `capital_samples` by KST day.
    pub capital: Table,
    /// `pnl_samples` by KST day.
    pub pnl: Table,
    /// `capital_flows` in append order (key = `flow_key`).
    pub flows: Table,
}

/// A read-only handle for the desk.
pub struct Reader {
    conn: Connection,
}

impl std::fmt::Debug for Reader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Reader")
    }
}

impl Reader {
    /// Opens `path` read-only. `Ok(None)` when the file does not exist.
    ///
    /// # Errors
    ///
    /// SQLite, or a file of another schema.
    pub fn open(path: &Path) -> Result<Option<Reader>> {
        if !path.is_file() {
            return Ok(None);
        }
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.busy_timeout(BUSY_TIMEOUT)?;
        check_schema(&conn)?;
        Ok(Some(Reader { conn }))
    }

    /// `PRAGMA data_version`: moves when another connection commits.
    ///
    /// # Errors
    ///
    /// SQLite.
    pub fn data_version(&self) -> Result<i64> {
        Ok(self
            .conn
            .query_row("PRAGMA data_version", [], |row| row.get(0))?)
    }

    fn table(&self, sql: &str) -> Result<Table> {
        let mut statement = self.conn.prepare_cached(sql)?;
        let mut rows = Vec::new();
        let mut written: Option<i64> = None;
        let mapped = statement.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
            ))
        })?;
        for row in mapped {
            let (key, text, at) = row?;
            written = Some(written.map_or(at, |w| w.max(at)));
            rows.push((key, parse_doc(&text)?));
        }
        Ok(Table {
            rows,
            written_us: written,
        })
    }

    /// Runs `read` inside one read transaction (one consistent state even
    /// while the writer commits) — `recompute-capital`'s dry run.
    ///
    /// # Errors
    ///
    /// SQLite, or whatever `read` returns.
    pub fn within<T>(&mut self, read: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        self.conn.execute_batch("BEGIN DEFERRED")?;
        let out = read(&self.conn);
        // A read transaction: ending it releases the snapshot either way.
        let _ = self.conn.execute_batch("COMMIT");
        out
    }

    /// The order limits row and when it was written; `None` when none was
    /// written — or the store predates the table (a reader never creates it).
    ///
    /// # Errors
    ///
    /// SQLite, or a stored document that is not JSON.
    pub fn order_limits(&self) -> Result<Option<(Value, i64)>> {
        let exists: Option<i64> = self
            .conn
            .query_row(
                "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'order_limits'",
                [],
                |row| row.get(0),
            )
            .optional()?;
        if exists.is_none() {
            return Ok(None);
        }
        let row: Option<(String, i64)> = self
            .conn
            .query_row(
                "SELECT doc, written_at_us FROM order_limits WHERE id = 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        match row {
            Some((text, at)) => Ok(Some((parse_doc(&text)?, at))),
            None => Ok(None),
        }
    }

    /// Everything the account page reads, in one read transaction (one
    /// consistent state even while the writer commits).
    ///
    /// # Errors
    ///
    /// SQLite, or a stored document that is not JSON.
    pub fn read(&mut self) -> Result<AccountRead> {
        self.conn.execute_batch("BEGIN DEFERRED")?;
        let read = self.read_inside();
        // A read transaction: ending it releases the snapshot either way.
        let _ = self.conn.execute_batch("COMMIT");
        read
    }

    fn read_inside(&self) -> Result<AccountRead> {
        let snapshot: Option<(String, i64)> = self
            .conn
            .query_row(
                "SELECT doc, written_at_us FROM snapshot_latest WHERE id = 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let snapshot = match snapshot {
            Some((text, at)) => Some((parse_doc(&text)?, at)),
            None => None,
        };
        let orders_pulled_us = self
            .conn
            .query_row(
                "SELECT value FROM meta WHERE key = ?1",
                params![ORDERS_PULLED_KEY],
                |row| row.get::<_, String>(0),
            )
            .optional()?
            .and_then(|text| text.parse::<i64>().ok());
        let account_fingerprint = self
            .conn
            .query_row(
                "SELECT value FROM meta WHERE key = ?1",
                params![ACCOUNT_FINGERPRINT_KEY],
                |row| row.get::<_, String>(0),
            )
            .optional()?;
        Ok(AccountRead {
            snapshot,
            orders_pulled_us,
            account_fingerprint,
            orders: self
                .table("SELECT order_id, doc, written_at_us FROM orders ORDER BY order_id")?,
            reviews: self.table(
                "SELECT position_id, doc, written_at_us FROM entry_reviews ORDER BY position_id",
            )?,
            capital: self.table(
                "SELECT kst_date, doc, written_at_us FROM capital_samples ORDER BY kst_date",
            )?,
            pnl: self
                .table("SELECT kst_date, doc, written_at_us FROM pnl_samples ORDER BY kst_date")?,
            flows: self
                .table("SELECT flow_key, doc, written_at_us FROM capital_flows ORDER BY seq")?,
        })
    }
}
