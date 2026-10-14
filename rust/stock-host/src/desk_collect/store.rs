//! The writer side of the desk section store (`desk_sections.v2`,
//! `stockbot/surface/desk_sections/store.py`): the observation rows this collector owns.
//!
//! The same file the Python desk job writes and the Rust desk reads
//! ([`crate::legacy_import::desk_sections`]). This writer only upserts the observation rows it
//! is given — the network axes ([`super::NETWORK_AXES`]) — and never touches the rows the
//! Python job still owns (`job_facts`, `kr_calendar`) or the frozen `section` rows: the two
//! writers own disjoint rows of one file, each in its own `BEGIN IMMEDIATE` transaction.
//!
//! As the Python writer: rollback journal (`journal_mode=DELETE`, the read-only Rust reader
//! creates no `-shm`), a row is rewritten only when its text's sha256 (`content_hash`) changed
//! and then carries the store's next `revision`; an unchanged row still moves its
//! `fetched_at_utc` (the axis' TTL clock); every publish moves `meta.generated_at_utc` (the
//! export-age heartbeat the desk's STALE status reads) and this writer's own
//! [`RUST_HEARTBEAT_KEY`] (the Python writer moves `generated_at_utc.python`), so a stopped
//! writer stays visible. A store of another schema is refused, a `desk_sections.v1` store too
//! (its in-place upgrade is the Python writer's).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::DeskError;

/// `meta.schema` of the store.
pub const STORE_SCHEMA: &str = "desk_sections.v2";
/// The store's file name below the observe directory.
pub const STORE_FILENAME: &str = "desk_sections.sqlite";
/// `meta.surface_schema`: the section contract the rows carry.
pub const SURFACE_SNAPSHOT_SCHEMA: &str = "surface_snapshot.v1";
/// `meta` key of this writer's own heartbeat (module doc).
pub const RUST_HEARTBEAT_KEY: &str = "generated_at_utc.rust";
/// How long a publish waits on the other writer's lock.
pub const BUSY_TIMEOUT: Duration = Duration::from_secs(10);

const DDL: [&str; 3] = [
    "CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL)",
    "CREATE TABLE IF NOT EXISTS section ( name TEXT PRIMARY KEY, payload TEXT NOT NULL, \
     content_hash TEXT NOT NULL, revision INTEGER NOT NULL, written_at_utc TEXT NOT NULL, \
     origin TEXT NOT NULL)",
    "CREATE TABLE IF NOT EXISTS observation ( name TEXT PRIMARY KEY, payload TEXT NOT NULL, \
     content_hash TEXT NOT NULL, revision INTEGER NOT NULL, fetched_at_utc TEXT NOT NULL)",
];

/// The stored text of one row: compact JSON, non-ASCII kept, non-finite numbers impossible
/// (`serde_json::Value` holds none).
pub fn encode(payload: &Value) -> String {
    payload.to_string()
}

/// The lowercase hex sha256 of `text` (the desk_collect writers' one digest).
pub(crate) fn sha256_hex(text: &str) -> String {
    hex::encode(Sha256::digest(text.as_bytes()))
}

fn refuse(reason: impl Into<String>) -> DeskError {
    DeskError::Store(reason.into())
}

fn sql(error: rusqlite::Error) -> DeskError {
    refuse(error.to_string())
}

/// What [`DeskStore::publish`] did.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct PublishReceipt {
    /// The store's revision after the publish.
    pub revision: i64,
    /// The rows rewritten (their content changed), in the order given.
    pub changed: Vec<String>,
}

/// One collected value and when it was fetched (`store.py` `Observation`).
#[derive(Clone, Debug, PartialEq)]
pub struct Observation {
    /// The axis' own collected value.
    pub payload: Value,
    /// When it was fetched (ISO-8601 UTC): the axis' TTL clock.
    pub fetched_at_utc: String,
}

/// The desk section store at one path.
#[derive(Clone, Debug)]
pub struct DeskStore {
    path: PathBuf,
}

impl DeskStore {
    /// The store `desk_sections.sqlite` of `observe_dir`.
    pub fn in_observe_dir(observe_dir: &Path) -> DeskStore {
        DeskStore {
            path: observe_dir.join(STORE_FILENAME),
        }
    }

    /// The store at `path`.
    pub fn at(path: impl Into<PathBuf>) -> DeskStore {
        DeskStore { path: path.into() }
    }

    /// The store's path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    fn connect(&self) -> Result<Connection, DeskError> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| refuse(format!("{}: {error}", parent.display())))?;
        }
        let conn = Connection::open(&self.path).map_err(sql)?;
        conn.busy_timeout(BUSY_TIMEOUT).map_err(sql)?;
        conn.pragma_update(None, "journal_mode", "DELETE")
            .map_err(sql)?;
        for statement in DDL {
            conn.execute(statement, []).map_err(sql)?;
        }
        Ok(conn)
    }

    /// The stored observations, parsed; a missing store is none. A row whose text is not JSON is
    /// left out (the reader's rule: it is not a value to build on).
    ///
    /// # Errors
    ///
    /// The store cannot be read.
    pub fn read_observations(&self) -> Result<BTreeMap<String, (Value, String)>, DeskError> {
        if !self.path.exists() {
            return Ok(BTreeMap::new());
        }
        let conn = self.connect()?;
        let mut statement = conn
            .prepare("SELECT name, payload, fetched_at_utc FROM observation")
            .map_err(sql)?;
        let rows = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })
            .map_err(sql)?;
        let mut out = BTreeMap::new();
        for row in rows {
            let (name, payload, fetched_at) = row.map_err(sql)?;
            if let Ok(value) = serde_json::from_str::<Value>(&payload) {
                out.insert(name, (value, fetched_at));
            }
        }
        Ok(out)
    }

    /// The stored observation `name`'s payload, parsed; `None` when absent or not JSON — one row,
    /// for a reader that needs one (`owner_requests` reads `kr_calendar`).
    ///
    /// # Errors
    ///
    /// The store cannot be read.
    pub fn read_observation(&self, name: &str) -> Result<Option<Value>, DeskError> {
        if !self.path.exists() {
            return Ok(None);
        }
        let conn = self.connect()?;
        let payload: Option<String> = conn
            .query_row(
                "SELECT payload FROM observation WHERE name = ?1",
                params![name],
                |row| row.get(0),
            )
            .optional()
            .map_err(sql)?;
        Ok(payload.and_then(|text| serde_json::from_str(&text).ok()))
    }

    /// The stored frozen section `name`, parsed; `None` when absent or not JSON.
    ///
    /// # Errors
    ///
    /// The store cannot be read.
    pub fn read_section(&self, name: &str) -> Result<Option<Value>, DeskError> {
        if !self.path.exists() {
            return Ok(None);
        }
        let conn = self.connect()?;
        let payload: Option<String> = conn
            .query_row(
                "SELECT payload FROM section WHERE name = ?1",
                params![name],
                |row| row.get(0),
            )
            .optional()
            .map_err(sql)?;
        Ok(payload.and_then(|text| serde_json::from_str(&text).ok()))
    }

    /// Upserts `observations` whose text changed and moves every given row's TTL clock and the
    /// heartbeat to `generated_at_utc`, in one transaction (module doc).
    ///
    /// # Errors
    ///
    /// A store of another schema, a lock held past [`BUSY_TIMEOUT`], an SQLite failure.
    pub fn publish(
        &self,
        generated_at_utc: &str,
        observations: &[(String, Observation)],
    ) -> Result<PublishReceipt, DeskError> {
        let mut conn = self.connect()?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql)?;
        let meta: BTreeMap<String, String> = {
            let mut statement = tx.prepare("SELECT key, value FROM meta").map_err(sql)?;
            let rows = statement
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
                .map_err(sql)?;
            rows.collect::<Result<_, _>>().map_err(sql)?
        };
        match meta.get("schema").map(String::as_str) {
            None | Some(STORE_SCHEMA) => {}
            Some(other) => {
                return Err(refuse(format!(
                    "{}: schema {other:?} is not {STORE_SCHEMA} (a v1 store is upgraded by the \
                     Python writer)",
                    self.path.display()
                )));
            }
        }
        let put = |key: &str, value: &str| {
            tx.execute(
                "INSERT INTO meta(key, value) VALUES (?1, ?2) \
                 ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                params![key, value],
            )
            .map(|_| ())
            .map_err(sql)
        };
        if !meta.contains_key("store_id") {
            put("store_id", &store_id(&self.path, generated_at_utc))?;
        }
        put("schema", STORE_SCHEMA)?;
        let mut revision: i64 = meta
            .get("revision")
            .and_then(|text| text.parse().ok())
            .unwrap_or(0);
        let stored: BTreeMap<String, String> = {
            let mut statement = tx
                .prepare("SELECT name, content_hash FROM observation")
                .map_err(sql)?;
            let rows = statement
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
                .map_err(sql)?;
            rows.collect::<Result<_, _>>().map_err(sql)?
        };
        let mut pending = Vec::new();
        let mut changed = Vec::new();
        for (name, observation) in observations {
            let text = encode(&observation.payload);
            let hash = sha256_hex(&text);
            if stored.get(name) != Some(&hash) {
                changed.push(name.clone());
                pending.push((name, text, hash, &observation.fetched_at_utc));
            }
        }
        if !pending.is_empty() {
            revision += 1;
            for (name, text, hash, fetched_at) in &pending {
                tx.execute(
                    "INSERT INTO observation(name, payload, content_hash, revision, fetched_at_utc) \
                     VALUES (?1, ?2, ?3, ?4, ?5) ON CONFLICT(name) DO UPDATE SET \
                     payload=excluded.payload, content_hash=excluded.content_hash, \
                     revision=excluded.revision, fetched_at_utc=excluded.fetched_at_utc",
                    params![name, text, hash, revision, fetched_at],
                )
                .map_err(sql)?;
            }
            put("revision", &revision.to_string())?;
        }
        // An unchanged observation still moves its TTL clock (no revision: nothing to re-read).
        for (name, observation) in observations {
            tx.execute(
                "UPDATE observation SET fetched_at_utc = ?1 WHERE name = ?2",
                params![observation.fetched_at_utc, name],
            )
            .map_err(sql)?;
        }
        put("surface_schema", SURFACE_SNAPSHOT_SCHEMA)?;
        put("generated_at_utc", generated_at_utc)?;
        put(RUST_HEARTBEAT_KEY, generated_at_utc)?;
        tx.commit().map_err(sql)?;
        Ok(PublishReceipt { revision, changed })
    }
}

/// A store id for a store this writer creates (the Python writer's is a uuid4 hex; any fixed
/// 32-hex id serves, it only names the store).
fn store_id(path: &Path, at: &str) -> String {
    let seed = format!("{}|{at}|{}", path.display(), std::process::id());
    sha256_hex(&seed)[..32].to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_store(tag: &str) -> (PathBuf, DeskStore) {
        let dir = std::env::temp_dir().join(format!(
            "stock-stream-desk-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        let store = DeskStore::in_observe_dir(&dir);
        (dir, store)
    }

    fn observation(payload: Value, at: &str) -> Observation {
        Observation {
            payload,
            fetched_at_utc: at.to_owned(),
        }
    }

    /// Module doc: a changed row takes the next revision, an unchanged one only its TTL clock;
    /// rows another writer owns are untouched; the heartbeat moves every publish.
    #[test]
    fn a_publish_rewrites_only_what_changed_and_keeps_the_other_writers_rows() {
        let (dir, store) = temp_store("publish");
        let first = store
            .publish(
                "2026-10-14T00:00:00+00:00",
                &[(
                    "us_futures".to_owned(),
                    observation(
                        serde_json::json!({"rows": [1]}),
                        "2026-10-14T00:00:00+00:00",
                    ),
                )],
            )
            .expect("published");
        assert_eq!((first.revision, first.changed.len()), (1, 1));
        // The Python writer's row, written beside.
        let conn = Connection::open(store.path()).expect("open");
        conn.execute(
            "INSERT INTO observation(name, payload, content_hash, revision, fetched_at_utc) \
             VALUES ('job_facts', '{}', 'x', 1, 't')",
            [],
        )
        .expect("row");
        drop(conn);
        let again = store
            .publish(
                "2026-10-14T00:01:00+00:00",
                &[(
                    "us_futures".to_owned(),
                    observation(
                        serde_json::json!({"rows": [1]}),
                        "2026-10-14T00:01:00+00:00",
                    ),
                )],
            )
            .expect("published");
        assert_eq!((again.revision, again.changed.len()), (1, 0));
        let held = store.read_observations().expect("read");
        assert_eq!(held["us_futures"].1, "2026-10-14T00:01:00+00:00");
        assert!(held.contains_key("job_facts"));
        let changed = store
            .publish(
                "2026-10-14T00:02:00+00:00",
                &[(
                    "us_futures".to_owned(),
                    observation(
                        serde_json::json!({"rows": [2]}),
                        "2026-10-14T00:02:00+00:00",
                    ),
                )],
            )
            .expect("published");
        assert_eq!(changed.revision, 2);
        assert_eq!(changed.changed, ["us_futures"]);
        let conn = Connection::open(store.path()).expect("open");
        let heartbeat: String = conn
            .query_row(
                "SELECT value FROM meta WHERE key = 'generated_at_utc'",
                [],
                |row| row.get(0),
            )
            .expect("heartbeat");
        assert_eq!(heartbeat, "2026-10-14T00:02:00+00:00");
        let own: String = conn
            .query_row(
                "SELECT value FROM meta WHERE key = ?1",
                [RUST_HEARTBEAT_KEY],
                |row| row.get(0),
            )
            .expect("own heartbeat");
        assert_eq!(own, "2026-10-14T00:02:00+00:00");
        drop(conn);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A v1 store is the Python writer's to upgrade: refused here.
    #[test]
    fn a_v1_store_is_refused() {
        let (dir, store) = temp_store("v1");
        std::fs::create_dir_all(&dir).expect("dir");
        let conn = Connection::open(store.path()).expect("open");
        for statement in DDL {
            conn.execute(statement, []).expect("ddl");
        }
        conn.execute(
            "INSERT INTO meta(key, value) VALUES ('schema', 'desk_sections.v1')",
            [],
        )
        .expect("meta");
        drop(conn);
        assert!(store.publish("t", &[]).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }
}
