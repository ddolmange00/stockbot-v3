//! The cross-process refresh leases of the desk's market-data axes
//! (`stockbot/analysis/desk_source_health_store.py` `DeskSourceHealthStore`): one row per source
//! in `<state>/desk_source_health.sqlite3`, shared with the Python desk job — each process claims
//! only its own axes ([`super::market_data::MARKET_DATA_AXES`] here), so the two write disjoint
//! rows of one table, each statement its own transaction as in Python.
//!
//! The same semantics, statement for statement: [`SourceHealth::claim`] takes a due source
//! (`next_retry_at` passed, no live lease) and returns the lease's fencing token;
//! [`SourceHealth::succeed`] / [`SourceHealth::fail`] write only when the token is still theirs.
//! `last_success_at` moves only for a data-bearing status ([`is_data_bearing_status`]). Times are
//! ISO-8601 UTC text compared as text, as the Python store compares them.

use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{DateTime, Utc};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};

use super::DeskError;
use super::clock::iso_utc;

/// The store's file name below the state directory.
pub const STORE_FILENAME: &str = "desk_source_health.sqlite3";
/// A claim's lease when the caller names none (`claim(lease_seconds=300)`).
pub const LEASE_SECS: i64 = 300;
/// A failed attempt's retry delay (`fail(retry_seconds=60)`).
pub const RETRY_SECS: i64 = 60;
/// `error_code` of a failed attempt (`fail(error_code=...)`).
pub const REFRESH_ERROR: &str = "SOURCE_REFRESH_ERROR";

const BLANK_STATUS_PREFIXES: [&str; 6] = [
    "UNAVAILABLE",
    "UNSUPPORTED",
    "NOT_",
    "MISSING",
    "SKIPPED",
    "DISABLED",
];
const BLANK_STATUSES: [&str; 5] = ["EMPTY", "PENDING", "NO_DATA", "NONE", "BLANK"];

/// Whether a result carried real data (`is_data_bearing_status`): a designed blank
/// (`UNAVAILABLE_*`, `EMPTY` …) finishes normally but must not move `last_success_at`.
pub fn is_data_bearing_status(status: &str) -> bool {
    let normalized = status.trim().to_uppercase();
    if normalized.is_empty() || BLANK_STATUSES.contains(&normalized.as_str()) {
        return false;
    }
    !BLANK_STATUS_PREFIXES
        .iter()
        .any(|prefix| normalized.starts_with(prefix))
}

fn sql(error: rusqlite::Error) -> DeskError {
    DeskError::Store(format!("desk source health: {error}"))
}

fn plus(now: DateTime<Utc>, secs: i64) -> String {
    iso_utc(now + chrono::Duration::seconds(secs.max(1)))
}

/// The lease table (module doc).
#[derive(Clone, Debug)]
pub struct SourceHealth {
    path: PathBuf,
}

impl SourceHealth {
    /// The store in `state_dir` (created on first use, the table and the `lease_token` column
    /// as the Python store creates them).
    ///
    /// # Errors
    ///
    /// The file cannot be opened or its table created.
    pub fn in_state_dir(state_dir: &Path) -> Result<SourceHealth, DeskError> {
        std::fs::create_dir_all(state_dir)
            .map_err(|error| DeskError::Store(format!("desk source health: {error}")))?;
        let health = SourceHealth {
            path: state_dir.join(STORE_FILENAME),
        };
        let connection = health.connect()?;
        connection
            .execute_batch(
                "CREATE TABLE IF NOT EXISTS desk_source_health ( source TEXT PRIMARY KEY, \
                 status TEXT NOT NULL, last_attempt_at TEXT, last_success_at TEXT, \
                 row_count INTEGER, error_code TEXT, error TEXT, next_retry_at TEXT, \
                 lease_until TEXT, updated_at_utc TEXT NOT NULL );",
            )
            .map_err(sql)?;
        let has_token = connection
            .prepare(
                "SELECT 1 FROM pragma_table_info('desk_source_health') WHERE name='lease_token'",
            )
            .and_then(|mut statement| statement.exists([]))
            .map_err(sql)?;
        if !has_token {
            connection
                .execute(
                    "ALTER TABLE desk_source_health ADD COLUMN lease_token INTEGER NOT NULL DEFAULT 0",
                    [],
                )
                .map_err(sql)?;
        }
        Ok(health)
    }

    /// The file.
    pub fn path(&self) -> &Path {
        &self.path
    }

    fn connect(&self) -> Result<Connection, DeskError> {
        let connection = Connection::open(&self.path).map_err(sql)?;
        connection
            .busy_timeout(Duration::from_secs(10))
            .map_err(sql)?;
        // WAL, as the Python store sets it on every connection.
        connection
            .query_row("PRAGMA journal_mode=WAL", [], |_| Ok(()))
            .map_err(sql)?;
        Ok(connection)
    }

    /// Claims `source` when it is due and nobody holds it: the lease's fencing token, or `None`
    /// (a live lease, or `next_retry_at` still ahead).
    ///
    /// # Errors
    ///
    /// The store failed.
    pub fn claim(&self, source: &str, now: DateTime<Utc>) -> Result<Option<i64>, DeskError> {
        let now_iso = iso_utc(now);
        let lease_until = plus(now, LEASE_SECS);
        let mut connection = self.connect()?;
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql)?;
        let row: Option<(Option<String>, Option<String>, i64)> = transaction
            .query_row(
                "SELECT next_retry_at, lease_until, lease_token FROM desk_source_health WHERE source=?1",
                params![source],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()
            .map_err(sql)?;
        if let Some((next_retry, held_until, _)) = &row {
            let held = held_until
                .as_deref()
                .is_some_and(|at| !at.is_empty() && at > now_iso.as_str());
            let waiting = next_retry
                .as_deref()
                .is_some_and(|at| !at.is_empty() && at > now_iso.as_str());
            if held || waiting {
                transaction.commit().map_err(sql)?;
                return Ok(None);
            }
        }
        let token = row.map_or(1, |(_, _, token)| token + 1);
        transaction
            .execute(
                "INSERT INTO desk_source_health ( source, status, last_attempt_at, lease_until, \
                 lease_token, updated_at_utc ) VALUES (?1, 'RUNNING', ?2, ?3, ?4, ?5) \
                 ON CONFLICT(source) DO UPDATE SET status='RUNNING', \
                 last_attempt_at=excluded.last_attempt_at, lease_until=excluded.lease_until, \
                 lease_token=excluded.lease_token, updated_at_utc=excluded.updated_at_utc",
                params![source, now_iso, lease_until, token, now_iso],
            )
            .map_err(sql)?;
        transaction.commit().map_err(sql)?;
        Ok(Some(token))
    }

    /// Records a completed attempt; `false` = the lease is no longer this one's (nothing
    /// written).
    ///
    /// # Errors
    ///
    /// The store failed.
    pub fn succeed(
        &self,
        source: &str,
        now: DateTime<Utc>,
        cadence_secs: i64,
        token: i64,
        row_count: Option<i64>,
        status: &str,
    ) -> Result<bool, DeskError> {
        let now_iso = iso_utc(now);
        let changed = self
            .connect()?
            .execute(
                "UPDATE desk_source_health SET status=?1, \
                 last_success_at=CASE WHEN ?2 THEN ?3 ELSE last_success_at END, row_count=?4, \
                 error_code=NULL, error=NULL, next_retry_at=?5, lease_until=NULL, \
                 updated_at_utc=?6 WHERE source=?7 AND lease_token=?8",
                params![
                    status,
                    i64::from(is_data_bearing_status(status)),
                    now_iso,
                    row_count,
                    plus(now, cadence_secs),
                    now_iso,
                    source,
                    token
                ],
            )
            .map_err(sql)?;
        Ok(changed == 1)
    }

    /// Records a failed attempt (retried after [`RETRY_SECS`]); `false` = the lease is lost.
    ///
    /// # Errors
    ///
    /// The store failed.
    pub fn fail(
        &self,
        source: &str,
        now: DateTime<Utc>,
        error: &str,
        token: i64,
    ) -> Result<bool, DeskError> {
        let now_iso = iso_utc(now);
        let changed = self
            .connect()?
            .execute(
                "UPDATE desk_source_health SET status='ERROR', error_code=?1, error=?2, \
                 next_retry_at=?3, lease_until=NULL, updated_at_utc=?4 \
                 WHERE source=?5 AND lease_token=?6",
                params![
                    REFRESH_ERROR,
                    error,
                    plus(now, RETRY_SECS),
                    now_iso,
                    source,
                    token
                ],
            )
            .map_err(sql)?;
        Ok(changed == 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(text)
            .expect("an instant")
            .with_timezone(&Utc)
    }

    /// The Python store's lease cycle: a claim is refused while its lease lives or its cadence
    /// is ahead; a stale token's write is refused; a designed blank keeps `last_success_at`.
    #[test]
    fn the_lease_cycle_as_the_python_store_runs_it() {
        let dir = std::env::temp_dir().join(format!(
            "stock-host-desk-health-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        let health = SourceHealth::in_state_dir(&dir).expect("store");
        let t0 = at("2026-10-14T01:00:00Z");
        let first = health
            .claim("kr_market_news", t0)
            .expect("claim")
            .expect("due");
        assert_eq!(first, 1);
        assert_eq!(
            health.claim("kr_market_news", t0).expect("claim"),
            None,
            "leased"
        );
        assert!(
            health
                .succeed("kr_market_news", t0, 300, first, Some(12), "OK")
                .expect("succeed")
        );
        assert_eq!(
            health
                .claim("kr_market_news", at("2026-10-14T01:04:59Z"))
                .expect("claim"),
            None,
            "the cadence is ahead"
        );
        let second = health
            .claim("kr_market_news", at("2026-10-14T01:05:00Z"))
            .expect("claim")
            .expect("due");
        assert_eq!(second, 2);
        assert!(
            !health
                .succeed("kr_market_news", t0, 300, first, Some(1), "OK")
                .expect("stale token")
        );
        assert!(
            health
                .succeed(
                    "kr_market_news",
                    at("2026-10-14T01:05:00Z"),
                    300,
                    second,
                    Some(0),
                    "UNAVAILABLE_NO_CREDENTIALS"
                )
                .expect("blank")
        );
        let connection = Connection::open(health.path()).expect("open");
        let (status, last_success): (String, String) = connection
            .query_row(
                "SELECT status, last_success_at FROM desk_source_health WHERE source='kr_market_news'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .expect("row");
        assert_eq!(status, "UNAVAILABLE_NO_CREDENTIALS");
        assert_eq!(
            last_success, "2026-10-14T01:00:00+00:00",
            "a blank keeps the last success"
        );
        assert!(is_data_bearing_status("PARTIAL") && !is_data_bearing_status("EMPTY"));
        let _ = std::fs::remove_dir_all(dir);
    }
}
