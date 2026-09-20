//! SQLite WAL mutable runtime state (`ARCHITECTURE.md` §6, `IN-0011.md` §12,
//! IN-0012 P0-5).
//!
//! Three files, one writer each: `runtime.sqlite` = `stock-runtime`,
//! `execution.sqlite` = `stock-execd`, `human.sqlite` = `stock-surface`.
//! [`open_with_wal`] is the only sanctioned way in.
//!
//! Open sequence, in this order for a reason:
//!
//! 1. open the file and check `PRAGMA user_version` — a database from a different
//!    schema generation is refused before anything touches it;
//! 2. apply [`LEASE_DDL`] (the lease table only);
//! 3. claim the lease;
//! 4. only then apply the caller's DDL.
//!
//! A process that loses the lease race therefore never migrates tables it does
//! not own.
//!
//! **Fencing is enforced, not advised.** The connection is private: every write
//! goes through [`WriterConnection::write_transaction`], which re-reads the lease
//! token inside `BEGIN IMMEDIATE` and aborts with [`DomainError::LeaseLost`] if
//! another process has taken over. A stale writer therefore cannot write at all,
//! rather than depending on it to remember to call
//! [`WriterConnection::renew_lease`] first.

use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

use crate::error::DomainError;

code_enum! {
    /// The single authoritative writer of one SQLite file.
    pub enum WriterId {
        /// `data/state/runtime.sqlite`.
        StockRuntime => "STOCK_RUNTIME",
        /// `data/state/execution.sqlite`.
        StockExecd => "STOCK_EXECD",
        /// `data/state/human.sqlite`.
        StockSurface => "STOCK_SURFACE",
    }
}

code_enum! {
    /// How hard a commit is pushed to stable storage.
    pub enum Durability {
        /// `synchronous = NORMAL`. In WAL mode a commit can be lost to a power
        /// cut, but not to a process crash.
        Normal => "NORMAL",
        /// `synchronous = FULL`. Every commit is fsynced.
        Full => "FULL",
    }
}

/// Durability for one writer.
///
/// The cost of a lost commit is not symmetric. A lost `runtime_heartbeat` or
/// surface command is recomputed on the next tick; a lost `orders`/`fills` commit
/// means the ledger disagrees with the broker and the next start has to
/// reconcile a submission it has no record of. Execution therefore pays the fsync
/// and the other two do not. Throughput numbers are S8 D.
pub const fn durability_for(writer: WriterId) -> Durability {
    match writer {
        WriterId::StockExecd => Durability::Full,
        WriterId::StockRuntime | WriterId::StockSurface => Durability::Normal,
    }
}

/// `writer_lease`, applied to every state database before its own DDL.
pub const LEASE_DDL: &str = include_str!("../migrations/lease.sql");

/// Columns of `writer_lease`, in declaration order.
///
/// Exported so the schema document and the DDL cannot drift apart unnoticed —
/// `lease_token` was present in one and missing from the other (IN-0012 P0-5).
pub const WRITER_LEASE_COLUMNS: [&str; 6] = [
    "lease_id",
    "writer",
    "pid",
    "lease_token",
    "acquired_at_unix_s",
    "heartbeat_unix_s",
];

/// DDL for `runtime.sqlite`.
pub const RUNTIME_DDL: &str = include_str!("../migrations/runtime.sql");
/// Schema generation of [`RUNTIME_DDL`]; bump it with any incompatible change.
pub const RUNTIME_SCHEMA_VERSION: i64 = 1;

/// DDL for `execution.sqlite`.
pub const EXECUTION_DDL: &str = include_str!("../migrations/execution.sql");
/// Schema generation of [`EXECUTION_DDL`].
pub const EXECUTION_SCHEMA_VERSION: i64 = 1;

/// DDL for `human.sqlite`.
pub const HUMAN_DDL: &str = include_str!("../migrations/human.sql");
/// Schema generation of [`HUMAN_DDL`].
pub const HUMAN_SCHEMA_VERSION: i64 = 1;

/// How long a lease stays valid without a heartbeat refresh.
///
/// A crashed writer must not lock the file forever, but the window has to be
/// wider than a normal heartbeat interval or a live writer would be evicted.
pub const LEASE_TTL_SECS: i64 = 30;

/// How long to wait on a locked database before giving up.
pub const BUSY_TIMEOUT_MS: u64 = 5_000;

const LEASE_ID: &str = "singleton";

/// An open state database whose writes are fenced by a lease token.
///
/// The connection is deliberately not reachable: [`WriterConnection::read`] and
/// [`WriterConnection::write_transaction`] are the whole API, and only the second
/// one can mutate. Both keep the caller from holding a raw `Connection` past a
/// lease takeover.
#[derive(Debug)]
pub struct WriterConnection {
    conn: Connection,
    token: u64,
    writer: WriterId,
}

impl WriterConnection {
    /// Role this connection claimed.
    pub const fn writer(&self) -> WriterId {
        self.writer
    }

    /// Fencing token of the lease this connection acquired.
    pub const fn token(&self) -> u64 {
        self.token
    }

    /// Runs a read-only closure. No lease check: reading with a stale lease is
    /// harmless, and blocking it would stop a demoted process from diagnosing
    /// why it was demoted.
    pub fn read<T>(
        &self,
        f: impl FnOnce(&Connection) -> Result<T, DomainError>,
    ) -> Result<T, DomainError> {
        f(&self.conn)
    }

    /// Runs a write inside `BEGIN IMMEDIATE`, but only if we still hold the lease.
    ///
    /// The token is re-read *inside* the transaction, so a takeover cannot slip
    /// between the check and the write. If the closure returns `Err`, or the
    /// token has moved, the transaction is rolled back and nothing is persisted.
    pub fn write_transaction<T>(
        &mut self,
        f: impl FnOnce(&Transaction<'_>) -> Result<T, DomainError>,
    ) -> Result<T, DomainError> {
        let writer = self.writer;
        let token = self.token;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;

        if !lease_is_ours(&tx, writer, token)? {
            tx.rollback()?;
            return Err(DomainError::LeaseLost);
        }

        let value = match f(&tx) {
            Ok(value) => value,
            Err(err) => {
                tx.rollback()?;
                return Err(err);
            }
        };
        tx.commit()?;
        Ok(value)
    }

    /// Refreshes the heartbeat if we still hold the lease with our token.
    ///
    /// Returns [`DomainError::LeaseLost`] if the row is gone, held by another
    /// role or pid, or carries a newer token.
    pub fn renew_lease(&self) -> Result<(), DomainError> {
        let now = unix_now_secs()?;

        self.conn.execute_batch("BEGIN IMMEDIATE")?;
        if !lease_is_ours(&self.conn, self.writer, self.token)? {
            self.conn.execute_batch("ROLLBACK")?;
            return Err(DomainError::LeaseLost);
        }
        self.conn.execute(
            "UPDATE writer_lease SET heartbeat_unix_s = ?2 WHERE lease_id = ?1",
            params![LEASE_ID, now],
        )?;
        self.conn.execute_batch("COMMIT")?;
        Ok(())
    }
}

/// Whether the lease row still names this role, this process and this token.
fn lease_is_ours(conn: &Connection, writer: WriterId, token: u64) -> Result<bool, DomainError> {
    let held: Option<(String, i64, i64)> = conn
        .query_row(
            "SELECT writer, pid, lease_token FROM writer_lease WHERE lease_id = ?1",
            params![LEASE_ID],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;

    Ok(match held {
        Some((holder, pid, held_token)) => {
            holder == writer.code()
                && pid == i64::from(std::process::id())
                && u64::try_from(held_token).is_ok_and(|held_token| held_token == token)
        }
        None => false,
    })
}

/// Opens a state database in WAL mode, claims the writer lease, and applies `ddl`.
///
/// * `journal_mode = WAL` — readers never block the writer.
/// * `synchronous` follows `durability`; use [`durability_for`] unless you have a
///   measured reason not to.
/// * `schema_version` must be the constant that belongs to `ddl`
///   ([`RUNTIME_SCHEMA_VERSION`] with [`RUNTIME_DDL`], and so on).
/// * a live lease held by **any other process** — including another instance of
///   the same role — is [`DomainError::LeaseHeld`];
/// * the same role in the same process re-acquires (a reconnect), which bumps the
///   fencing token and makes the older [`WriterConnection`] unable to write.
pub fn open_with_wal(
    path: &Path,
    writer: WriterId,
    ddl: &str,
    schema_version: i64,
    durability: Durability,
) -> Result<WriterConnection, DomainError> {
    let conn = Connection::open(path)?;
    conn.busy_timeout(Duration::from_millis(BUSY_TIMEOUT_MS))?;

    // PRAGMA journal_mode returns the resulting mode; a refusal must be loud.
    let mode: String = conn.query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))?;
    if !mode.eq_ignore_ascii_case("wal") {
        return Err(DomainError::Sqlite(format!(
            "journal_mode is '{mode}', expected 'wal' for {path:?}"
        )));
    }
    conn.pragma_update(None, "synchronous", durability.code())?;
    conn.pragma_update(None, "foreign_keys", "ON")?;

    // Before any DDL: an unexpected generation is refused, never migrated blind.
    let found: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    if found != 0 && found != schema_version {
        return Err(DomainError::SchemaVersionMismatch {
            found,
            expected: schema_version,
        });
    }

    conn.execute_batch(LEASE_DDL)?;
    let token = claim_lease(&conn, writer)?;

    conn.execute_batch(ddl)?;
    if found == 0 {
        // `user_version` takes no bound parameter; schema_version is an i64.
        conn.execute_batch(&format!("PRAGMA user_version = {schema_version}"))?;
    }

    Ok(WriterConnection {
        conn,
        token,
        writer,
    })
}

/// Takes the lease and returns the new fencing token.
fn claim_lease(conn: &Connection, writer: WriterId) -> Result<u64, DomainError> {
    let now = unix_now_secs()?;
    let my_pid = i64::from(std::process::id());

    conn.execute_batch("BEGIN IMMEDIATE")?;
    let held: Option<(i64, i64, i64)> = conn
        .query_row(
            "SELECT pid, heartbeat_unix_s, lease_token FROM writer_lease WHERE lease_id = ?1",
            params![LEASE_ID],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;

    let previous_token = match held {
        // A live lease owned by a different process is refused regardless of
        // role: two `stock-execd` instances are exactly as dangerous as one
        // `stock-execd` plus one `stock-runtime`.
        Some((pid, heartbeat_unix_s, _))
            if pid != my_pid && heartbeat_unix_s + LEASE_TTL_SECS > now =>
        {
            conn.execute_batch("ROLLBACK")?;
            return Err(DomainError::LeaseHeld);
        }
        Some((_, _, token)) => token,
        None => 0,
    };

    let token = previous_token
        .checked_add(1)
        .ok_or(DomainError::NumericOverflow)?;

    conn.execute(
        "INSERT INTO writer_lease
           (lease_id, writer, pid, lease_token, acquired_at_unix_s, heartbeat_unix_s)
         VALUES (?1, ?2, ?3, ?4, ?5, ?5)
         ON CONFLICT (lease_id) DO UPDATE SET
           writer = excluded.writer,
           pid = excluded.pid,
           lease_token = excluded.lease_token,
           acquired_at_unix_s = excluded.acquired_at_unix_s,
           heartbeat_unix_s = excluded.heartbeat_unix_s",
        params![LEASE_ID, writer.code(), my_pid, token, now],
    )?;
    conn.execute_batch("COMMIT")?;

    u64::try_from(token).map_err(|_| DomainError::NumericOverflow)
}

fn unix_now_secs() -> Result<i64, DomainError> {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|err| DomainError::SystemClock(err.to_string()))?
        .as_secs();
    i64::try_from(secs).map_err(|err| DomainError::SystemClock(err.to_string()))
}
