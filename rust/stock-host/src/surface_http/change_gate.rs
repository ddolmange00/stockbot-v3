//! The change markers the importer tick gates its reads on (`materializer` "# Change gate"):
//! a file's length and modification time ([`Stamp`]), a JSON document's values without its
//! instants ([`values_digest`]), and what a SQLite database committed since the last look, read
//! off its write-ahead log ([`WalWatch`]).
//!
//! Nothing here opens a database for writing, creates a file or holds a handle between looks:
//! a look opens the log, reads frame headers and closes it.
//!
//! # Why the log and not `PRAGMA data_version`
//!
//! The runner restates its heartbeat row once a second and renews its writer lease, and execd
//! renews its own lease, so `data_version` (and the files' modification times) move every second
//! whether or not anything the desk shows changed (measured 2026-11-01, markets closed:
//! `runtime.sqlite-wal` and `execution.sqlite-wal` rewritten every second). A WAL frame header
//! names the page it writes; [`WalWatch::look`] collects the pages of the commits since its last
//! look and says [`Commits::Liveness`] when every one is a page of the liveness tables
//! ([`LIVENESS_TABLES`] — single-page tables, so their root page is the only page a restatement
//! writes). Any other page, a log that was reset or truncated, a main file that changed (a
//! checkpoint) or a log that cannot be read is [`Commits::Moved`]: the caller reads again. A
//! look never says less than what committed — when it cannot tell, it says moved.
//!
//! The log is read as the SQLite file format states it (<https://www.sqlite.org/fileformat2.html>
//! §4): a 32-byte header (magic, version, page size, checkpoint sequence, the two salts, a
//! checksum), then frames of a 24-byte header (page number, the database size after a commit —
//! non-zero only on a commit frame —, the two salts, a checksum) and one page. A frame belongs to
//! the log's current generation when its salts are the header's; a reset log starts again at the
//! first frame under new salts. Checksums are not verified: a frame of the current salts names a
//! page its writer wrote or is writing, which is all a look classifies, and frames after the last
//! commit frame are read again on the next look (a transaction still being written).

use std::collections::BTreeSet;
use std::hash::{Hash, Hasher};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use serde_json::Value;

/// The tables a writer restates on a clock whose rows the desk re-reads every tick
/// (`RuntimeRead::restate`): the runtime's heartbeat (`runtime_heartbeat`, once a second) and
/// every store's writer lease (`writer_lease`).
pub const LIVENESS_TABLES: [&str; 2] = ["runtime_heartbeat", "writer_lease"];

const WAL_HEADER: u64 = 32;
const FRAME_HEADER: u64 = 24;
const WAL_MAGIC: [u32; 2] = [0x377f_0682, 0x377f_0683];

/// A file's length and modification time (ns since the epoch).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Stamp {
    /// Bytes.
    pub len: u64,
    /// Modification time, ns since the epoch (0 when the OS states none).
    pub modified_ns: i128,
}

/// The stamp of the file at `path`; `None` when it is not there (or its metadata cannot be
/// read — a file that appears or goes moves the stamp either way).
pub fn stamp(path: &Path) -> Option<Stamp> {
    let metadata = std::fs::metadata(path).ok()?;
    let modified_ns = metadata
        .modified()
        .ok()
        .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |since| {
            i128::try_from(since.as_nanos()).unwrap_or(i128::MAX)
        });
    Some(Stamp {
        len: metadata.len(),
        modified_ns,
    })
}

/// Whether the JSON key `key` names an instant (`*_at_ns`, `*_until_ns`, `as_of_ns`): the keys a
/// writer that restates its observations moves at every read.
fn is_instant_key(key: &str) -> bool {
    key.ends_with("_at_ns") || key.ends_with("_until_ns") || key == "as_of_ns"
}

fn hash_value<H: Hasher>(value: &Value, state: &mut H) {
    match value {
        Value::Null => 0_u8.hash(state),
        Value::Bool(b) => (1_u8, b).hash(state),
        Value::Number(n) => (2_u8, n.to_string()).hash(state),
        Value::String(s) => (3_u8, s).hash(state),
        Value::Array(items) => {
            (4_u8, items.len()).hash(state);
            for item in items {
                hash_value(item, state);
            }
        }
        Value::Object(map) => {
            5_u8.hash(state);
            for (key, item) in map.iter().filter(|(key, _)| !is_instant_key(key)) {
                key.hash(state);
                hash_value(item, state);
            }
        }
    }
}

/// The digest of the JSON document at `path` with every instant key ([`is_instant_key`]) left
/// out — what a writer that rewrites the file at every observation changed besides when it
/// observed. `None` when the file is not there; a file that does not parse digests its bytes
/// (any change moves it).
pub fn values_digest(path: &Path) -> Option<u64> {
    let bytes = std::fs::read(path).ok()?;
    let mut state = std::collections::hash_map::DefaultHasher::new();
    match serde_json::from_slice::<Value>(&bytes) {
        Ok(value) => hash_value(&value, &mut state),
        Err(_) => bytes.hash(&mut state),
    }
    Some(state.finish())
}

/// What a database committed since the previous look.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Commits {
    /// No commit since the last look, and the main file did not change.
    Nothing,
    /// Commits that wrote only pages of the liveness tables ([`LIVENESS_TABLES`]).
    Liveness,
    /// Anything else — or a look that cannot tell — and why.
    Moved(&'static str),
}

impl Commits {
    /// Whether the database's other rows must be read again.
    pub fn moved(self) -> bool {
        matches!(self, Commits::Moved(_))
    }
}

/// The log generation a watch is reading.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Generation {
    salts: (u32, u32),
    page_size: u32,
}

/// One database's write-ahead log, looked at once a tick (module doc).
#[derive(Debug)]
pub struct WalWatch {
    db: PathBuf,
    wal: PathBuf,
    /// The main file's stamp at the last look (`None` before the first).
    db_stamp: Option<Option<Stamp>>,
    /// The log generation read and the first frame after its last commit frame read.
    log: Option<(Generation, u64)>,
    /// The pages of the liveness tables ([`WalWatch::learn`]); empty = unknown (every committed
    /// page moves).
    liveness: BTreeSet<u32>,
}

impl WalWatch {
    /// A watch of the database at `db` (its log is `<db>-wal`). Nothing is read until
    /// [`WalWatch::look`].
    pub fn new(db: &Path) -> WalWatch {
        let mut wal = db.as_os_str().to_owned();
        wal.push("-wal");
        WalWatch {
            db: db.to_path_buf(),
            wal: PathBuf::from(wal),
            db_stamp: None,
            log: None,
            liveness: BTreeSet::new(),
        }
    }

    /// The database watched.
    pub fn db(&self) -> &Path {
        &self.db
    }

    /// The root pages of the liveness tables, read from the schema through a read-only
    /// connection (each table and index of [`LIVENESS_TABLES`]). A read that fails, or a
    /// database without them, leaves the set empty: every committed page then moves.
    pub fn learn(&mut self) {
        self.liveness = liveness_pages(&self.db).unwrap_or_default();
    }

    /// The liveness pages learned ([`WalWatch::learn`]).
    pub fn liveness(&self) -> &BTreeSet<u32> {
        &self.liveness
    }

    /// What committed since the previous look (the first look says moved: there is nothing to
    /// compare with). The log is read up to its last commit frame, and the next look starts
    /// there.
    pub fn look(&mut self) -> Commits {
        let db_now = stamp(&self.db);
        let first = self.db_stamp.is_none();
        let db_moved = self.db_stamp.is_some_and(|before| before != db_now);
        self.db_stamp = Some(db_now);
        let scanned = self.scan();
        if first {
            return Commits::Moved("first look");
        }
        if db_moved {
            return Commits::Moved("main file");
        }
        match scanned {
            Err(why) => Commits::Moved(why),
            Ok(pages) if pages.is_empty() => Commits::Nothing,
            Ok(pages) => {
                if !self.liveness.is_empty() && pages.is_subset(&self.liveness) {
                    Commits::Liveness
                } else {
                    Commits::Moved("pages")
                }
            }
        }
    }

    /// The pages committed since the last look, or why the log cannot say. Moves the watch to
    /// the log's last commit frame either way (a reset log is read from its first frame).
    fn scan(&mut self) -> Result<BTreeSet<u32>, &'static str> {
        let mut file = match std::fs::File::open(&self.wal) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                // No log: a database not in WAL mode (its main file's stamp is the marker) or
                // one whose log was removed.
                return match self.log.take() {
                    Some(_) => Err("log removed"),
                    None => Ok(BTreeSet::new()),
                };
            }
            Err(_) => return Err("log unreadable"),
        };
        let mut header = [0_u8; WAL_HEADER as usize];
        if let Err(error) = file.read_exact(&mut header) {
            // An empty (truncated) log, or one whose header is being written.
            return match (error.kind(), self.log.take()) {
                (std::io::ErrorKind::UnexpectedEof, None) => Ok(BTreeSet::new()),
                (std::io::ErrorKind::UnexpectedEof, Some(_)) => Err("log truncated"),
                _ => Err("log unreadable"),
            };
        }
        let word = |at: usize| {
            u32::from_be_bytes([header[at], header[at + 1], header[at + 2], header[at + 3]])
        };
        if !WAL_MAGIC.contains(&word(0)) {
            self.log = None;
            return Err("log header");
        }
        let generation = Generation {
            salts: (word(16), word(20)),
            page_size: word(8),
        };
        if generation.page_size < 512 {
            self.log = None;
            return Err("log header");
        }
        let (start, reset) = match self.log {
            Some((known, next)) if known == generation => (next, false),
            Some(_) => (0, true),
            None => (0, false),
        };
        let frame_len = FRAME_HEADER + u64::from(generation.page_size);
        let mut committed = BTreeSet::new();
        let mut pending = Vec::new();
        let mut next = start;
        let mut index = start;
        let mut frame = [0_u8; FRAME_HEADER as usize];
        loop {
            let Some(offset) = index
                .checked_mul(frame_len)
                .and_then(|at| at.checked_add(WAL_HEADER))
            else {
                break;
            };
            if file.seek(SeekFrom::Start(offset)).is_err() || file.read_exact(&mut frame).is_err() {
                break;
            }
            let field = |at: usize| {
                u32::from_be_bytes([frame[at], frame[at + 1], frame[at + 2], frame[at + 3]])
            };
            if (field(8), field(12)) != generation.salts {
                break;
            }
            pending.push(field(0));
            index += 1;
            if field(4) != 0 {
                committed.extend(pending.drain(..));
                next = index;
            }
        }
        self.log = Some((generation, next));
        if reset {
            return Err("log reset");
        }
        Ok(committed)
    }
}

/// The root pages of every table and index of [`LIVENESS_TABLES`] in the database at `path`.
fn liveness_pages(path: &Path) -> rusqlite::Result<BTreeSet<u32>> {
    use rusqlite::{Connection, OpenFlags};
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.busy_timeout(std::time::Duration::from_millis(500))?;
    let mut stmt = conn.prepare(
        "SELECT rootpage FROM sqlite_master WHERE tbl_name IN (?1, ?2) AND rootpage > 0",
    )?;
    let pages = stmt
        .query_map(LIVENESS_TABLES, |row| row.get::<_, i64>(0))?
        .filter_map(|page| page.ok().and_then(|page| u32::try_from(page).ok()))
        .collect();
    Ok(pages)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("change-gate-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A writer as the runner opens its stores: WAL, no automatic checkpoint (the test says when).
    fn writer(path: &Path) -> Connection {
        let conn = Connection::open(path).unwrap();
        let mode: String = conn
            .query_row("PRAGMA journal_mode = WAL", [], |r| r.get(0))
            .unwrap();
        assert_eq!(mode, "wal");
        conn.pragma_update(None, "wal_autocheckpoint", 0).unwrap();
        conn.execute_batch(
            "CREATE TABLE runtime_heartbeat (writer TEXT PRIMARY KEY, sequence INTEGER, sent_at_ns INTEGER);
             CREATE TABLE writer_lease (lease_id TEXT PRIMARY KEY, heartbeat_ns INTEGER);
             CREATE TABLE candidate_record (candidate_id TEXT PRIMARY KEY, state TEXT, record_json TEXT);
             INSERT INTO runtime_heartbeat VALUES ('STOCK_RUNTIME', 0, 0);
             INSERT INTO writer_lease VALUES ('runtime', 0);",
        )
        .unwrap();
        conn
    }

    fn beat(conn: &Connection, n: i64) {
        conn.execute(
            "INSERT INTO runtime_heartbeat (writer, sequence, sent_at_ns) VALUES ('STOCK_RUNTIME', ?1, ?1)
             ON CONFLICT (writer) DO UPDATE SET sequence = excluded.sequence, sent_at_ns = excluded.sent_at_ns",
            [n],
        )
        .unwrap();
        conn.execute("UPDATE writer_lease SET heartbeat_ns = ?1", [n])
            .unwrap();
    }

    /// A heartbeat and a lease renewal are liveness; nothing between two looks is nothing; a row
    /// of any other table moves, and so does a checkpoint that rewrote the main file and the reset
    /// log after it — each once, the next look of an idle log saying nothing again.
    #[test]
    fn a_look_tells_liveness_commits_from_every_other_write() {
        let dir = scratch("classify");
        let db = dir.join("runtime.sqlite");
        let conn = writer(&db);
        let mut watch = WalWatch::new(&db);
        assert_eq!(watch.look(), Commits::Moved("first look"));
        watch.learn();
        assert!(!watch.liveness().is_empty());
        assert_eq!(watch.look(), Commits::Nothing);
        for n in 1..=5 {
            beat(&conn, n);
            assert_eq!(watch.look(), Commits::Liveness, "beat {n}");
        }
        assert_eq!(watch.look(), Commits::Nothing);
        conn.execute(
            "INSERT INTO candidate_record VALUES ('c1', 'OBSERVING', '{}')",
            [],
        )
        .unwrap();
        assert_eq!(watch.look(), Commits::Moved("pages"));
        assert_eq!(watch.look(), Commits::Nothing);
        // A heartbeat and a candidate in one look: the candidate moves it.
        beat(&conn, 6);
        conn.execute(
            "UPDATE candidate_record SET state = 'CLOSED' WHERE candidate_id = 'c1'",
            [],
        )
        .unwrap();
        assert_eq!(watch.look(), Commits::Moved("pages"));
        // A checkpoint copies the log into the main file (moved); the next commit restarts the
        // log under new salts (moved: the watch cannot vouch for what the old generation held),
        // and the restarted log's beats are liveness again.
        conn.query_row("PRAGMA wal_checkpoint(RESTART)", [], |_| Ok(()))
            .unwrap();
        assert_eq!(watch.look(), Commits::Moved("main file"));
        beat(&conn, 7);
        assert_eq!(watch.look(), Commits::Moved("log reset"));
        beat(&conn, 8);
        assert_eq!(watch.look(), Commits::Liveness);
        // A truncating checkpoint empties the log: the main file moved; the log's first frames
        // after it are read from the start.
        conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
            .unwrap();
        assert_eq!(watch.look(), Commits::Moved("main file"));
        beat(&conn, 9);
        assert_eq!(watch.look(), Commits::Liveness);
        assert_eq!(watch.look(), Commits::Nothing);
        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Before the liveness pages are learned every commit moves (unknown = moved), and a watch
    /// of a database with no log says nothing until its main file changes.
    #[test]
    fn an_unlearned_watch_and_a_missing_log_never_say_less_than_what_changed() {
        let dir = scratch("unlearned");
        let db = dir.join("runtime.sqlite");
        let conn = writer(&db);
        let mut watch = WalWatch::new(&db);
        let _ = watch.look();
        beat(&conn, 1);
        assert_eq!(watch.look(), Commits::Moved("pages"));
        drop(conn);
        let plain = dir.join("plain.sqlite");
        {
            let conn = Connection::open(&plain).unwrap();
            conn.execute_batch("CREATE TABLE t (x INTEGER); INSERT INTO t VALUES (1);")
                .unwrap();
        }
        let mut watch = WalWatch::new(&plain);
        assert!(watch.look().moved());
        assert_eq!(watch.look(), Commits::Nothing);
        std::thread::sleep(std::time::Duration::from_millis(20));
        {
            let conn = Connection::open(&plain).unwrap();
            conn.execute("INSERT INTO t VALUES (2)", []).unwrap();
        }
        assert_eq!(watch.look(), Commits::Moved("main file"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A rewrite that moves only instants (`*_at_ns`, `*_until_ns`, `as_of_ns`) keeps the
    /// digest; a value that changed moves it; no file is `None`.
    #[test]
    fn the_values_digest_leaves_out_the_instants_only() {
        let dir = scratch("digest");
        let path = dir.join("paper_venue_status.json");
        assert_eq!(values_digest(&path), None);
        let write = |cash: i64, at: i64| {
            std::fs::write(
                &path,
                serde_json::json!({
                    "schema": "paper_venue_status.v1",
                    "produced_at_ns": at,
                    "venues": [{"broker_cash": {"orderable_cash": cash, "observed_at_ns": at,
                                 "as_of_ns": at, "valid_until_ns": at + 60}}],
                })
                .to_string(),
            )
            .unwrap();
        };
        write(100, 1);
        let first = values_digest(&path);
        write(100, 2);
        assert_eq!(values_digest(&path), first, "instants alone");
        write(101, 2);
        assert_ne!(values_digest(&path), first, "a value");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
