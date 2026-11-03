//! The change markers the importer tick gates its reads on (`materializer` "# Change gate"):
//! a file's length and modification time ([`Stamp`]), a JSON document's values without its
//! instants ([`values_digest`]), and what a SQLite database committed since the last look, read
//! off its write-ahead log ([`WalWatch`]).
//!
//! Nothing here opens a database for writing, creates a file or holds a handle between looks:
//! a look opens the log, reads frame headers and closes it; learning a store's tables
//! ([`WalWatch::learn`]) opens a read-only connection for one read transaction.
//!
//! # Why the log and not `PRAGMA data_version`
//!
//! The runner restates its heartbeat row and renews its writer lease, execd renews its own, and
//! the two talk over their IPC session every few seconds — each side's `ipc_session_state`,
//! `ipc_outbox` and `idempotency_keys` rows committed with every exchange — so `data_version`
//! (and the files' modification times) move every few seconds whether or not anything the desk
//! shows changed (measured 2026-11-02 07:23, markets closed, runner idle: in 60 s `runtime.sqlite`
//! committed 48 times — 21 IPC exchanges, 13 heartbeats, 12 lease renewals, 2 `alerts` rows — and
//! `execution.sqlite` 30 times, 14 of them allocating `ipc_outbox` pages off the free list). A WAL
//! frame header names the page it writes; [`WalWatch::look`] collects the pages of the commits
//! since its last look and says which tables they belong to ([`Profile`]).
//!
//! # Tables
//!
//! A page belongs to one b-tree (a table, an index, or a row's overflow chain) or to the free
//! list. [`WalWatch::learn`] reads, in one read transaction, the pages of the b-trees of the
//! tables its [`Profile`] names (`dbstat`, one b-tree at a time) and the schema and user version.
//! A page changes owner only through the free list — allocating a page and freeing one both
//! rewrite page 1 (the free list count in the database header) — so a learned map stands until a
//! commit writes page 1. A look that sees page 1 learns again and then reads the log once more:
//! the map is then of a snapshot between the two reads of the log, and every commit up to the
//! second read is classified against it. That is sound because a change to a table always
//! rewrites a page that belongs to it before and after the change — the cell's leaf or overflow
//! page, or, when a page leaves the tree, its parent, up to the root, which never leaves —, so a
//! table that changed has a page in the commits that the map names as its own. A page of the free
//! list moves nothing (no reader reads it); the free list's first trunk page is read off page 1's
//! newest image in the log. Page 1 itself moves nothing when the schema and user version on it are
//! the learned ones.
//!
//! - `runtime.sqlite` ([`Profile::Runtime`]): every table moves the read except the ones the desk
//!   restates on every tick or never reads ([`RUNTIME_RESTATED`]) and `alerts` ([`RUNTIME_ALERTS`],
//!   read again alone). A page the map does not name moves.
//! - `execution.sqlite` ([`Profile::Execution`]): only the tables the runner read reads move it
//!   ([`EXECUTION_READ`]); its lease is restated. A page of any other table moves nothing.
//!
//! A log that was reset (its frames since the last look overwritten) or truncated, a log that
//! cannot be read, and a main file that changed with no log (a database not in WAL mode) are
//! [`Commits::Moved`], and the map is learned again. A main file that changed while its log was
//! read through is a checkpoint: it copies frames the watch has classified, and moves nothing.
//! A look never says less than what committed — when it cannot tell, it says moved.
//!
//! The log is read as the SQLite file format states it (<https://www.sqlite.org/fileformat2.html>
//! §4): a 32-byte header (magic, version, page size, checkpoint sequence, the two salts, a
//! checksum), then frames of a 24-byte header (page number, the database size after a commit —
//! non-zero only on a commit frame —, the two salts, a checksum) and one page. A frame belongs to
//! the log's current generation when its salts are the header's; a reset log starts again at the
//! first frame under new salts. Checksums are not verified: a frame of the current salts names a
//! page its writer wrote or is writing, which is all a look classifies, and frames after the last
//! commit frame are read again on the next look (a transaction still being written).

use std::collections::{BTreeMap, BTreeSet};
use std::hash::{Hash, Hasher};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use serde_json::Value;

/// The tables a writer restates on a clock whose rows the desk re-reads every tick
/// (`RuntimeRead::restate`): the runtime's heartbeat (`runtime_heartbeat`) and every store's
/// writer lease (`writer_lease`).
pub const LIVENESS_TABLES: [&str; 2] = ["runtime_heartbeat", "writer_lease"];

/// `runtime.sqlite` tables whose commits do not move the runner read: the liveness tables, the
/// IPC session's plumbing no desk read reads (`ipc_session_state`, `ipc_outbox`), and
/// `idempotency_keys`, of which the read reads one row — the tick mark — and restates it on every
/// tick (`read::tick_mark`).
pub const RUNTIME_RESTATED: [&str; 5] = [
    "runtime_heartbeat",
    "writer_lease",
    "ipc_session_state",
    "ipc_outbox",
    "idempotency_keys",
];

/// The `runtime.sqlite` table read again alone when it is the only other one that moved
/// (`read::alerts`).
pub const RUNTIME_ALERTS: &str = "alerts";

/// The `execution.sqlite` tables the runner read reads (`read::exec_facts`,
/// `read::fill_candidates`, `account_pnl::ledger_realized`, `portfolio::fill_instants`) — a
/// commit to any other table (the IPC session's, `idempotency_keys`, `execution_reconcile`, …)
/// does not move it. The lease (`writer_lease`) is restated.
pub const EXECUTION_READ: [&str; 2] = ["fills", "orders"];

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

/// What a database committed since the previous look, in the order a reader reads more.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Commits {
    /// No commit since the last look (a checkpoint included).
    Nothing,
    /// Commits that wrote only pages the read restates or does not read ([`Profile`]): the
    /// liveness rows, the tick mark, the IPC session, the free list.
    Liveness,
    /// Those, and `runtime.sqlite`'s `alerts` ([`RUNTIME_ALERTS`]): those rows are read again.
    Alerts,
    /// Anything else — or a look that cannot tell — and why.
    Moved(&'static str),
}

impl Commits {
    /// Whether the database's other rows must be read again.
    pub fn moved(self) -> bool {
        matches!(self, Commits::Moved(_))
    }
}

/// How a store's committed pages are read (module doc "# Tables").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Profile {
    /// `runtime.sqlite`: a page moves the read unless it is of a table of [`RUNTIME_RESTATED`]
    /// (or [`RUNTIME_ALERTS`], read again alone).
    Runtime,
    /// `execution.sqlite`: a page moves the read only when it is of a table of
    /// [`EXECUTION_READ`]; its lease is restated.
    Execution,
}

/// What a committed page of a learned table asks of the read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Class {
    /// Nothing (a table the read does not read).
    Quiet,
    /// The restated rows only.
    Liveness,
    /// `alerts` again.
    Alerts,
    /// The store again.
    Moved,
}

impl Profile {
    /// The tables learned, with what a page of each asks.
    fn tables(self) -> Vec<(&'static str, Class)> {
        match self {
            Profile::Runtime => RUNTIME_RESTATED
                .iter()
                .map(|table| (*table, Class::Liveness))
                .chain([(RUNTIME_ALERTS, Class::Alerts)])
                .collect(),
            Profile::Execution => EXECUTION_READ
                .iter()
                .map(|table| (*table, Class::Moved))
                .chain([("writer_lease", Class::Liveness)])
                .collect(),
        }
    }

    /// What a page of no learned table asks (it may be any other table's).
    fn other(self) -> Class {
        match self {
            Profile::Runtime => Class::Moved,
            Profile::Execution => Class::Quiet,
        }
    }
}

/// The learned tables' pages of one snapshot, and the header fields a page-1 commit is checked
/// against ([`WalWatch::learn`]).
#[derive(Clone, Debug, PartialEq, Eq)]
struct PageMap {
    /// `PRAGMA schema_version` (the header's schema cookie, offset 40).
    schema: i64,
    /// `PRAGMA user_version` (offset 60: the store's generation).
    user: i64,
    pages: BTreeMap<u32, Class>,
}

/// The fields of page 1's newest committed image a look reads (the database header).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Header {
    /// The free list's first trunk page (offset 32; 0 = none).
    first_trunk: u32,
    /// The schema cookie (offset 40).
    schema: u32,
    /// The user version (offset 60).
    user: u32,
}

/// What one read of the log found committed since the last.
#[derive(Clone, Debug, Default)]
struct Scan {
    pages: BTreeSet<u32>,
    /// Page 1's newest committed image's header, when a commit wrote page 1.
    header: Option<Header>,
    /// The free list's first trunk page and the free pages its newest committed image lists
    /// (empty when no commit wrote page 1).
    free: BTreeSet<u32>,
    /// Whether a log was read (a database with no log has only its main file's stamp).
    log: bool,
}

impl Scan {
    /// `self` and the read after it, as one window.
    fn extend(&mut self, later: Scan) {
        self.pages.extend(later.pages);
        if later.header.is_some() {
            self.header = later.header;
        }
        self.free.extend(later.free);
        self.log |= later.log;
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
    profile: Profile,
    /// The main file's stamp at the last look (`None` before the first).
    db_stamp: Option<Option<Stamp>>,
    /// The log generation read and the first frame after its last commit frame read.
    log: Option<(Generation, u64)>,
    /// The learned tables' pages ([`WalWatch::learn`]); `None` = not learned or no longer
    /// standing (learned again before the next commit is classified).
    map: Option<PageMap>,
    /// The schema and user version of the last learned map — what a page-1 commit is checked
    /// against: it stands when the map no longer does (`None` = never learned).
    version: Option<(i64, i64)>,
    /// How many times the tables were learned (observation only).
    learns: u64,
    /// How many pages the learns walked (`dbstat`, the profile's b-trees; observation only).
    learned_pages: u64,
}

impl WalWatch {
    /// A watch of the database at `db` (its log is `<db>-wal`), read as `profile` says. Nothing
    /// is read until [`WalWatch::look`].
    pub fn new(db: &Path, profile: Profile) -> WalWatch {
        let mut wal = db.as_os_str().to_owned();
        wal.push("-wal");
        WalWatch {
            db: db.to_path_buf(),
            wal: PathBuf::from(wal),
            profile,
            db_stamp: None,
            log: None,
            map: None,
            version: None,
            learns: 0,
            learned_pages: 0,
        }
    }

    /// The database watched.
    pub fn db(&self) -> &Path {
        &self.db
    }

    /// Reads the pages of the profile's tables (each table's b-trees: the table, its indexes,
    /// their overflow pages) and the schema and user version, in one read transaction of a
    /// read-only connection. A read that fails — or an `execution.sqlite` without a table the
    /// read reads — leaves the map unlearned: every committed page then moves.
    pub fn learn(&mut self) {
        self.learns += 1;
        self.map = learn_pages(&self.db, self.profile).ok();
        if let Some(map) = &self.map {
            self.version = Some((map.schema, map.user));
            self.learned_pages += u64::try_from(map.pages.len()).unwrap_or(u64::MAX);
        }
    }

    /// Whether the tables' pages are learned and standing.
    pub fn learned(&self) -> bool {
        self.map.is_some()
    }

    /// How many times [`WalWatch::learn`] ran (observation only).
    pub fn learns(&self) -> u64 {
        self.learns
    }

    /// How many pages [`WalWatch::learn`] walked in all (the learned tables' b-trees, read whole
    /// by `dbstat` at each learn — DESK-1101-RUN P3-1: 31–39 learns a minute on 11-03, of tables
    /// whose size the desk does not know; observation only).
    pub fn learned_pages(&self) -> u64 {
        self.learned_pages
    }

    /// What committed since the previous look (the first look says moved: there is nothing to
    /// compare with). The log is read up to its last commit frame, and the next look starts
    /// there (module doc "# Tables").
    pub fn look(&mut self) -> Commits {
        let db_now = stamp(&self.db);
        let first = self.db_stamp.is_none();
        let db_moved = self.db_stamp.is_some_and(|before| before != db_now);
        self.db_stamp = Some(db_now);
        let scanned = self.scan();
        if first {
            self.learn();
            return Commits::Moved("first look");
        }
        let mut scan = match scanned {
            Ok(scan) => scan,
            Err(why) => {
                // Frames this watch did not read may have moved pages between tables.
                self.map = None;
                return Commits::Moved(why);
            }
        };
        if db_moved && !scan.log {
            self.map = None;
            return Commits::Moved("main file");
        }
        if scan.pages.is_empty() {
            return Commits::Nothing;
        }
        // A page-1 commit is checked against the versions before this look learns again.
        let known = self.version;
        let mut stale_after = false;
        if self.map.is_none() || scan.pages.contains(&1) {
            self.learn();
            // The map is of a snapshot at or after the first read's last commit: the commits up
            // to the second read are classified with it, and a page 1 among the later ones may
            // have moved pages after that snapshot.
            match self.scan() {
                Ok(more) => {
                    stale_after = more.pages.contains(&1);
                    scan.extend(more);
                }
                Err(why) => {
                    self.map = None;
                    return Commits::Moved(why);
                }
            }
        }
        let commits = match &self.map {
            Some(map) => classify(self.profile, map, known, &scan),
            None => Commits::Moved("pages"),
        };
        if stale_after {
            self.map = None;
        }
        commits
    }

    /// The pages committed since the last look, or why the log cannot say. Moves the watch to
    /// the log's last commit frame either way (a reset log is read from its first frame).
    fn scan(&mut self) -> Result<Scan, &'static str> {
        let mut file = match std::fs::File::open(&self.wal) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                // No log: a database not in WAL mode (its main file's stamp is the marker) or
                // one whose log was removed.
                return match self.log.take() {
                    Some(_) => Err("log removed"),
                    None => Ok(Scan::default()),
                };
            }
            Err(_) => return Err("log unreadable"),
        };
        let mut header = [0_u8; WAL_HEADER as usize];
        if let Err(error) = file.read_exact(&mut header) {
            // An empty (truncated) log, or one whose header is being written.
            return match (error.kind(), self.log.take()) {
                (std::io::ErrorKind::UnexpectedEof, None) => Ok(Scan::default()),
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
        // Each committed page's newest frame (its offset in the log).
        let mut newest: BTreeMap<u32, u64> = BTreeMap::new();
        let mut pending: Vec<(u32, u64)> = Vec::new();
        let mut next = start;
        let mut index = start;
        let mut frame = [0_u8; FRAME_HEADER as usize];
        while let Some(offset) = index
            .checked_mul(frame_len)
            .and_then(|at| at.checked_add(WAL_HEADER))
        {
            if file.seek(SeekFrom::Start(offset)).is_err() || file.read_exact(&mut frame).is_err() {
                break;
            }
            let field = |at: usize| {
                u32::from_be_bytes([frame[at], frame[at + 1], frame[at + 2], frame[at + 3]])
            };
            if (field(8), field(12)) != generation.salts {
                break;
            }
            pending.push((field(0), offset));
            index += 1;
            if field(4) != 0 {
                for (page, at) in pending.drain(..) {
                    newest.insert(page, at);
                    committed.insert(page);
                }
                next = index;
            }
        }
        self.log = Some((generation, next));
        if reset {
            return Err("log reset");
        }
        let mut free = BTreeSet::new();
        let header = match newest.get(&1) {
            Some(&at) => {
                let header = read_header(&mut file, at).ok_or("log unreadable")?;
                if header.first_trunk != 0 {
                    free.insert(header.first_trunk);
                    if let Some(&trunk_at) = newest.get(&header.first_trunk) {
                        let leaves = read_trunk(&mut file, trunk_at, generation.page_size)
                            .ok_or("log unreadable")?;
                        free.extend(leaves);
                    }
                }
                Some(header)
            }
            None => None,
        };
        Ok(Scan {
            pages: committed,
            header,
            free,
            log: true,
        })
    }
}

/// The big-endian word at `offset` of `bytes`.
fn word_at(bytes: &[u8], offset: usize) -> Option<u32> {
    let word = bytes.get(offset..offset + 4)?;
    Some(u32::from_be_bytes([word[0], word[1], word[2], word[3]]))
}

/// The database header fields of the page-1 image of the frame at `frame_at`.
fn read_header(file: &mut std::fs::File, frame_at: u64) -> Option<Header> {
    let mut bytes = [0_u8; 64];
    file.seek(SeekFrom::Start(frame_at + FRAME_HEADER)).ok()?;
    file.read_exact(&mut bytes).ok()?;
    // 32 first free list trunk, 40 schema cookie, 60 user version.
    Some(Header {
        first_trunk: word_at(&bytes, 32)?,
        schema: word_at(&bytes, 40)?,
        user: word_at(&bytes, 60)?,
    })
}

/// The free pages a free list trunk page's image (the frame at `frame_at`) lists: a next-trunk
/// word, a count, then that many page numbers.
fn read_trunk(file: &mut std::fs::File, frame_at: u64, page_size: u32) -> Option<Vec<u32>> {
    let mut page = vec![0_u8; usize::try_from(page_size).ok()?];
    file.seek(SeekFrom::Start(frame_at + FRAME_HEADER)).ok()?;
    file.read_exact(&mut page).ok()?;
    let count = usize::try_from(word_at(&page, 4)?).ok()?;
    if count > page.len() / 4 - 2 {
        return None;
    }
    (0..count).map(|n| word_at(&page, 8 + 4 * n)).collect()
}

/// Whether the header word `word` is the value SQLite's pragma read as `pragma` (a 32-bit header
/// field the pragma states as a signed integer).
fn same_word(word: u32, pragma: i64) -> bool {
    let unsigned = i64::from(word);
    unsigned == pragma || unsigned - (1_i64 << 32) == pragma
}

/// What the committed pages of `scan` ask of the read, against the learned `map`; `known` = the
/// schema and user version page 1 held before this look (`None` = unknown: a page-1 commit
/// moves).
fn classify(profile: Profile, map: &PageMap, known: Option<(i64, i64)>, scan: &Scan) -> Commits {
    let mut most = Class::Quiet;
    for &page in &scan.pages {
        let class = if page == 1 {
            match (scan.header, known) {
                (Some(header), Some((schema, user))) if same_word(header.schema, schema) => {
                    if !same_word(header.user, user) {
                        return Commits::Moved("user version");
                    }
                    Class::Quiet
                }
                _ => return Commits::Moved("schema"),
            }
        } else if scan.free.contains(&page) {
            // A free list page: no reader reads it.
            Class::Quiet
        } else {
            map.pages.get(&page).copied().unwrap_or(profile.other())
        };
        if class == Class::Moved {
            return Commits::Moved("pages");
        }
        most = most.max(class);
    }
    match most {
        Class::Alerts => Commits::Alerts,
        _ => Commits::Liveness,
    }
}

/// The pages of every b-tree of `profile`'s tables in the database at `path`, and its schema and
/// user version, in one read transaction ([`WalWatch::learn`]).
fn learn_pages(path: &Path, profile: Profile) -> rusqlite::Result<PageMap> {
    use rusqlite::{Connection, OpenFlags};
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.busy_timeout(std::time::Duration::from_millis(500))?;
    let tx = conn.unchecked_transaction()?;
    let schema: i64 = tx.query_row("PRAGMA schema_version", [], |r| r.get(0))?;
    let user: i64 = tx.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    let mut pages = BTreeMap::new();
    {
        let mut trees =
            tx.prepare("SELECT name FROM sqlite_master WHERE tbl_name = ?1 AND rootpage > 0")?;
        let mut tree_pages = tx.prepare("SELECT pageno FROM dbstat WHERE name = ?1")?;
        for (table, class) in profile.tables() {
            let names = trees
                .query_map([table], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<String>>>()?;
            // A table the read reads that is not there leaves no page to move on: not learned.
            if names.is_empty() && class == Class::Moved {
                return Err(rusqlite::Error::QueryReturnedNoRows);
            }
            for name in names {
                for page in tree_pages.query_map([&name], |r| r.get::<_, i64>(0))? {
                    if let Ok(page) = u32::try_from(page?) {
                        pages.insert(page, class);
                    }
                }
            }
        }
    }
    tx.finish()?;
    Ok(PageMap {
        schema,
        user,
        pages,
    })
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
             CREATE TABLE ipc_session_state (session TEXT PRIMARY KEY, seq INTEGER);
             CREATE TABLE ipc_outbox (seq INTEGER PRIMARY KEY, frame BLOB, acked_at_ns INTEGER);
             CREATE INDEX ix_ipc_outbox_unacked ON ipc_outbox (acked_at_ns);
             CREATE TABLE idempotency_keys (idempotency_key TEXT PRIMARY KEY, scope TEXT, settled_at_ns INTEGER);
             CREATE INDEX ix_idempotency_truth_retention ON idempotency_keys (settled_at_ns);
             CREATE TABLE alerts (alert_id TEXT PRIMARY KEY, count INTEGER, evidence_json TEXT);
             CREATE TABLE orders (order_id TEXT PRIMARY KEY, state TEXT);
             CREATE TABLE fills (fill_id TEXT PRIMARY KEY, order_id TEXT);
             INSERT INTO runtime_heartbeat VALUES ('STOCK_RUNTIME', 0, 0);
             INSERT INTO writer_lease VALUES ('runtime', 0);
             INSERT INTO ipc_session_state VALUES ('EXECUTION', 0);
             INSERT INTO alerts VALUES ('a1', 1, '{}');",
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

    /// One IPC exchange as both services commit it: the session's sequence, an outbox frame
    /// (`frame_bytes` long — past a page it spills into overflow pages), an idempotency key.
    fn exchange(conn: &Connection, n: i64, frame_bytes: usize) {
        let tx = conn.unchecked_transaction().unwrap();
        tx.execute("UPDATE ipc_session_state SET seq = ?1", [n])
            .unwrap();
        tx.execute(
            "INSERT INTO ipc_outbox (seq, frame, acked_at_ns) VALUES (?1, ?2, NULL)",
            rusqlite::params![n, vec![7_u8; frame_bytes]],
        )
        .unwrap();
        tx.execute(
            "INSERT INTO idempotency_keys VALUES (?1, 'IPC', ?2)",
            rusqlite::params![format!("k{n:08}"), n],
        )
        .unwrap();
        tx.commit().unwrap();
    }

    /// A heartbeat and a lease renewal are liveness; nothing between two looks is nothing; a row
    /// of any other table moves; a checkpoint copies what the watch read (nothing), and the
    /// reset log after it moves once (its unread frames may have moved pages); a truncated log
    /// moves once — the next look of an idle log saying nothing again.
    #[test]
    fn a_look_tells_liveness_commits_from_every_other_write() {
        let dir = scratch("classify");
        let db = dir.join("runtime.sqlite");
        let conn = writer(&db);
        let mut watch = WalWatch::new(&db, Profile::Runtime);
        assert_eq!(watch.look(), Commits::Moved("first look"));
        watch.learn();
        assert!(watch.learned());
        // The pages each learn walks are counted (each table of the profile has its root page;
        // the first look learned too).
        let before = watch.learned_pages();
        watch.learn();
        let walked = watch.learned_pages() - before;
        assert!(walked >= 6, "{walked}");
        watch.learn();
        assert_eq!(watch.learned_pages() - before, 2 * walked);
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
        // A checkpoint copies the log the watch read into the main file: nothing. The next commit
        // restarts the log under new salts (moved: the watch cannot vouch for frames it did not
        // read), and the restarted log's beats are liveness again (learned again first).
        conn.query_row("PRAGMA wal_checkpoint(RESTART)", [], |_| Ok(()))
            .unwrap();
        assert_eq!(watch.look(), Commits::Nothing);
        beat(&conn, 7);
        assert_eq!(watch.look(), Commits::Moved("log reset"));
        assert!(!watch.learned());
        beat(&conn, 8);
        assert_eq!(watch.look(), Commits::Liveness);
        assert!(watch.learned());
        // A truncating checkpoint empties the log: its frames are gone (moved); the log's first
        // frames after it are read from the start.
        conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
            .unwrap();
        assert_eq!(watch.look(), Commits::Moved("log truncated"));
        beat(&conn, 9);
        assert_eq!(watch.look(), Commits::Liveness);
        assert_eq!(watch.look(), Commits::Nothing);
        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A watch learns its tables at its first look; a store whose tables cannot be learned (an
    /// `execution.sqlite` without the tables the read reads, a file that is not there) moves on
    /// every commit; a watch of a database with no log says nothing until its main file changes.
    #[test]
    fn an_unlearned_watch_and_a_missing_log_never_say_less_than_what_changed() {
        let dir = scratch("unlearned");
        let db = dir.join("runtime.sqlite");
        let conn = writer(&db);
        let mut watch = WalWatch::new(&db, Profile::Runtime);
        let _ = watch.look();
        assert!(watch.learned());
        beat(&conn, 1);
        assert_eq!(watch.look(), Commits::Liveness);
        assert_eq!(watch.learns(), 1);
        drop(conn);
        let bare = dir.join("execution.sqlite");
        let conn = Connection::open(&bare).unwrap();
        let _: String = conn
            .query_row("PRAGMA journal_mode = WAL", [], |r| r.get(0))
            .unwrap();
        conn.pragma_update(None, "wal_autocheckpoint", 0).unwrap();
        conn.execute_batch(
            "CREATE TABLE writer_lease (lease_id TEXT PRIMARY KEY, heartbeat_ns INTEGER);
             INSERT INTO writer_lease VALUES ('execd', 0);",
        )
        .unwrap();
        let mut watch = WalWatch::new(&bare, Profile::Execution);
        assert!(watch.look().moved());
        assert!(!watch.learned(), "no orders or fills table");
        conn.execute("UPDATE writer_lease SET heartbeat_ns = 1", [])
            .unwrap();
        assert_eq!(watch.look(), Commits::Moved("pages"));
        drop(conn);
        assert!(learn_pages(&dir.join("absent.sqlite"), Profile::Runtime).is_err());
        let plain = dir.join("plain.sqlite");
        {
            let conn = Connection::open(&plain).unwrap();
            conn.execute_batch("CREATE TABLE t (x INTEGER); INSERT INTO t VALUES (1);")
                .unwrap();
        }
        let mut watch = WalWatch::new(&plain, Profile::Runtime);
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

    /// `runtime.sqlite`: the IPC session's commits — growing `ipc_outbox` and `idempotency_keys`
    /// over new pages, off the end of the file and off the free list after a purge — are
    /// liveness; `alerts` alone is read again alone; a page of a table the read reads moves it,
    /// a page that went from the IPC tables to such a table through the free list included.
    #[test]
    fn runtime_ipc_commits_are_liveness_and_alerts_read_again_alone() {
        let dir = scratch("runtime-ipc");
        let db = dir.join("runtime.sqlite");
        let conn = writer(&db);
        let mut watch = WalWatch::new(&db, Profile::Runtime);
        let _ = watch.look();
        watch.learn();
        assert_eq!(watch.look(), Commits::Nothing);
        // Growth off the end of the file (page 1 rewritten: learned again).
        for n in 1..=40 {
            exchange(&conn, n, 6_000);
            beat(&conn, n);
            assert_eq!(watch.look(), Commits::Liveness, "exchange {n}");
        }
        assert!(watch.learns() >= 2, "page 1 moved: learned again");
        // A purge frees pages onto the free list; the next exchanges take them back.
        conn.execute("DELETE FROM ipc_outbox WHERE seq <= 30", [])
            .unwrap();
        assert_eq!(watch.look(), Commits::Liveness, "purge");
        for n in 41..=60 {
            exchange(&conn, n, 6_000);
            assert_eq!(
                watch.look(),
                Commits::Liveness,
                "exchange {n} off the free list"
            );
        }
        // `alerts` alone, and with liveness, read alerts again; with a candidate, moved.
        conn.execute("UPDATE alerts SET count = count + 1", [])
            .unwrap();
        assert_eq!(watch.look(), Commits::Alerts);
        beat(&conn, 61);
        conn.execute("UPDATE alerts SET count = count + 1", [])
            .unwrap();
        exchange(&conn, 61, 100);
        assert_eq!(watch.look(), Commits::Alerts);
        conn.execute("UPDATE alerts SET count = count + 1", [])
            .unwrap();
        conn.execute(
            "INSERT INTO candidate_record VALUES ('c1', 'OBSERVING', '{}')",
            [],
        )
        .unwrap();
        assert_eq!(watch.look(), Commits::Moved("pages"));
        // Pages the IPC tables free and a candidate takes: the candidate's pages move it.
        conn.execute("DELETE FROM ipc_outbox", []).unwrap();
        assert_eq!(watch.look(), Commits::Liveness, "purge");
        conn.execute(
            "INSERT INTO candidate_record VALUES ('c2', 'OBSERVING', ?1)",
            [("x".repeat(50_000))],
        )
        .unwrap();
        assert_eq!(watch.look(), Commits::Moved("pages"));
        // A schema change moves.
        conn.execute_batch("CREATE TABLE extra (x INTEGER);")
            .unwrap();
        assert!(watch.look().moved());
        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `execution.sqlite`: commits to tables the runner read does not read move nothing (the IPC
    /// session's, free list churn included); the lease is liveness; an order or a fill moves; a
    /// new generation (user version) and a schema change move.
    #[test]
    fn execution_commits_move_only_on_the_tables_the_read_reads() {
        let dir = scratch("execution");
        let db = dir.join("execution.sqlite");
        let conn = writer(&db);
        let mut watch = WalWatch::new(&db, Profile::Execution);
        let _ = watch.look();
        assert_eq!(watch.look(), Commits::Nothing);
        for n in 1..=30 {
            exchange(&conn, n, 9_000);
            assert_eq!(watch.look(), Commits::Liveness, "exchange {n}");
        }
        conn.execute("DELETE FROM ipc_outbox WHERE seq <= 20", [])
            .unwrap();
        for n in 31..=50 {
            exchange(&conn, n, 9_000);
        }
        assert_eq!(watch.look(), Commits::Liveness, "free list churn");
        conn.execute("UPDATE writer_lease SET heartbeat_ns = 1", [])
            .unwrap();
        assert_eq!(watch.look(), Commits::Liveness);
        conn.execute("INSERT INTO orders VALUES ('o1', 'SUBMITTED')", [])
            .unwrap();
        assert_eq!(watch.look(), Commits::Moved("pages"));
        exchange(&conn, 51, 9_000);
        conn.execute("INSERT INTO fills VALUES ('f1', 'o1')", [])
            .unwrap();
        assert_eq!(watch.look(), Commits::Moved("pages"));
        // Orders grown past a page, then IPC churn over the pages they took: the map stands.
        for n in 0..200 {
            conn.execute(
                "INSERT INTO orders VALUES (?1, ?2)",
                [format!("o{n:04}x"), "x".repeat(200)],
            )
            .unwrap();
        }
        assert_eq!(watch.look(), Commits::Moved("pages"));
        exchange(&conn, 52, 9_000);
        assert_eq!(watch.look(), Commits::Liveness);
        conn.execute(
            "UPDATE orders SET state = 'FILLED' WHERE order_id = 'o0150x'",
            [],
        )
        .unwrap();
        assert_eq!(watch.look(), Commits::Moved("pages"));
        conn.pragma_update(None, "user_version", 53).unwrap();
        assert_eq!(watch.look(), Commits::Moved("user version"));
        exchange(&conn, 53, 100);
        assert_eq!(watch.look(), Commits::Liveness);
        conn.execute_batch("CREATE TABLE extra (x INTEGER);")
            .unwrap();
        assert_eq!(watch.look(), Commits::Moved("schema"));
        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A header word the pragma states signed is the same word.
    #[test]
    fn a_header_word_matches_its_signed_pragma() {
        assert!(same_word(275, 275));
        assert!(same_word(u32::MAX, -1));
        assert!(!same_word(276, 275));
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
