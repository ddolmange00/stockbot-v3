//! Read-only legacy importer for the `stock-surface` read models (`plan/UI.md` §14).
//!
//! Until the Rust runtime produces the read models itself, `stock-surface serve`
//! reads the files the Python dashboard already reads — and nothing else. This
//! module is that importer. It retires at S8 H (`plan/S8.md` H, "legacy
//! importer 만"), when the same read models switch to the runtime's own source.
//!
//! # Boundary
//!
//! * **Read-only.** Files are opened for reading only (`std::fs::read`,
//!   `std::fs::File::open`, `std::fs::metadata`, `std::fs::read_dir`). Nothing
//!   is created, renamed or written anywhere, `data/` included. SQLite files
//!   (the desk section store and the two stores the desk projection reads) are
//!   opened `SQLITE_OPEN_READ_ONLY` only.
//! * **No network.** The one read that is not a file is the runner liveness
//!   check (`DevStatusReader._proc_row`): two read-only OS queries through
//!   `crate::supervisor::os` ([`rules::runner_process`]) — no process is
//!   created, signalled or terminated.
//! * **Re-import on change only.** [`Importer::poll_at`] stats every source;
//!   only a source whose `(length, mtime)` changed is read and parsed again
//!   (a directory listing is re-listed, which is its stat).
//! * **Never parse while holding a file.** Every file is read whole into
//!   memory and closed before it is parsed ([`read_whole`]): a handle held
//!   through a parse makes the producer's atomic `os.replace` fail on Windows
//!   (plan/UI.md §15 D11 correction — measured: `WinError 5` while a Rust
//!   handle with the default read/write/delete sharing was open). The export's
//!   150 MB buffer is released as soon as its digest is built.
//! * **Honest absence.** Each source ends in [`Outcome::Missing`],
//!   [`Outcome::Unreadable`] (with the reason) or [`Outcome::Loaded`]. A
//!   Windows sharing violation is contention, not damage: the previous import
//!   is kept and the read retried next tick, and only a denial that outlives
//!   [`TRANSIENT_LIMIT`] ticks becomes `UNREADABLE` (the same distinction
//!   `atomic_json.retry_transient_access` draws).
//!
//! The projection rules ported from Python live in [`rules`] (dashboard
//! readers) and [`universe`] (search); [`surface`] is the typed digest of the
//! large `surface_snapshot.json`. Since 2026-10-04 the same digest is built from
//! the desk section store `data/observe/desk_sections.sqlite` when it exists
//! ([`desk_sections`]: the retired producers' frozen sections and the Python
//! collector's observations) and from the sections this crate projects itself
//! from their sources ([`desk_projection`], STR-25 S2); the legacy export file
//! is read only while the store is absent. Outside the export (plan/UI.md §15) come
//! today's trade-event partitions ([`ledger`]), the US shadow book and the
//! latest US candidate file ([`us_state`]) and the session-report store
//! ([`reports`]). The ownership filings of each market ([`ownership`]) come
//! from the Rust-era producer `stockbot_io.jobs.ingest_ownership`, read the
//! same way.

pub mod desk_projection;
pub mod desk_sections;
pub mod ledger;
pub mod ownership;
pub mod py;
pub mod reports;
pub mod rules;
pub mod surface;
pub mod universe;
pub mod us_state;

use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde_json::Value;

use self::desk_sections::DeskState;
use self::ledger::TradeEvents;
use self::surface::SurfaceDigest;
use self::universe::UniverseItem;
use self::us_state::{UsBook, UsCandidates};

/// Consecutive transient access denials tolerated before a source reads as
/// `UNREADABLE`.
pub const TRANSIENT_LIMIT: u32 = 5;

/// Reads a file whole and closes it: the handle is held only while the bytes
/// are copied, never while they are parsed (§15 D11 correction). The
/// length/mtime returned are the opened file's own (`File::metadata`), so a
/// replacement between a caller's stat and this read is attributed to the
/// content actually read.
pub fn read_whole(path: &Path) -> io::Result<(FileMeta, Vec<u8>)> {
    let mut file = File::open(path)?;
    let metadata = file.metadata()?;
    if metadata.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "is a directory",
        ));
    }
    let meta = FileMeta::of(&metadata);
    let mut bytes = Vec::with_capacity(usize::try_from(metadata.len()).unwrap_or(0));
    file.read_to_end(&mut bytes)?;
    drop(file);
    Ok((meta, bytes))
}

/// `data/ledger/counterfactual` — the KR shadow runner's dated ledger
/// (`AutoDeskReader` `ledger_dir/mode`).
pub const KR_LEDGER_DIR: &str = "data/ledger/counterfactual";
/// `data/us/ledger/counterfactual` — the US ledger (`resolved_us_ledger_dir/mode`).
pub const US_LEDGER_DIR: &str = "data/us/ledger/counterfactual";
/// `data/us/observe/candidates` (`us_observe_reader.DEFAULT_US_CANDIDATES_DIR`).
pub const US_CANDIDATES_DIR: &str = "data/us/observe/candidates";

/// Every legacy file the read models read. Paths are the Python defaults
/// (`stockbot/shared/paths.py`, `dashboard/app.py` `DEFAULT_*`, relative to the
/// repository root the dashboard runs from).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SourceId {
    /// `surface_snapshot_path()` — the runner's export (`SurfaceReader`), or the
    /// desk section store that replaced it ([`desk_sections::REL_PATH`]) when present.
    SurfaceSnapshot,
    /// `<state>/kill_switch.json` (`_control_state`).
    KillSwitch,
    /// `entry_pause_path()` (`_control_state`).
    EntryPause,
    /// `control_requests_dir()` (`_control_state` `pending_control_requests`).
    ControlRequests,
    /// `.run/trade_runner.pid` (`DevStatusReader` / `_runner_alive`).
    RunnerPid,
    /// `<observe>/runner_watchdog_refresh.json` (`OpsReader._runner_watchdog`).
    RunnerWatchdogStamp,
    /// `runner_watchdog_log_path()` (`OpsReader._watchdog_last_event`).
    RunnerWatchdogLedger,
    /// `owner_requests_path()` (`load_owner_requests`).
    OwnerRequests,
    /// `index_history_cache_path("KOSPI")` (`/api/indices`).
    KospiIndexHistory,
    /// `index_history_cache_path("KOSDAQ")` (`/api/indices`).
    KosdaqIndexHistory,
    /// `vix_term_structure_path()` (`load_term_structure`).
    VixTermStructure,
    /// `<state>/quote_poll.json` (`quotes_snapshot` — only its `session` block).
    QuotePoll,
    /// `kis_sector_master_cache_path()` (`UniverseReader._load`).
    KisSectorMaster,
    /// `us_universe_master_cache_path()` (`UniverseReader._load_us`).
    UsUniverseMaster,
    /// `<us state>/us_shadow_book.json` (`UsEntryDenyReader._book` pending ·
    /// `UsShadowPerfReader._open_rows`).
    UsShadowBook,
    /// The latest `data/us/observe/candidates/US_*.json` (`UsObserveReader.state`).
    UsCandidates,
    /// Today's (KST) `trade_events-<date>.jsonl` partition of the KR ledger.
    KrTradeEvents,
    /// Today's (KST) `trade_events-<date>.jsonl` partition of the US ledger.
    UsTradeEvents,
    /// `market_briefs_dir()` — the append-only session-report store.
    MarketBriefs,
    /// `data/state/ownership_events/KR.ownership_events.v1.json` (`ingest_ownership`).
    KrOwnershipEvents,
    /// `data/state/ownership_events/US.ownership_events.v1.json` (`ingest_ownership`).
    UsOwnershipEvents,
}

impl SourceId {
    /// Every source, in the order the health model lists them.
    pub const ALL: [SourceId; 21] = [
        SourceId::SurfaceSnapshot,
        SourceId::KillSwitch,
        SourceId::EntryPause,
        SourceId::ControlRequests,
        SourceId::RunnerPid,
        SourceId::RunnerWatchdogStamp,
        SourceId::RunnerWatchdogLedger,
        SourceId::OwnerRequests,
        SourceId::KospiIndexHistory,
        SourceId::KosdaqIndexHistory,
        SourceId::VixTermStructure,
        SourceId::QuotePoll,
        SourceId::KisSectorMaster,
        SourceId::UsUniverseMaster,
        SourceId::UsShadowBook,
        SourceId::UsCandidates,
        SourceId::KrTradeEvents,
        SourceId::UsTradeEvents,
        SourceId::MarketBriefs,
        SourceId::KrOwnershipEvents,
        SourceId::UsOwnershipEvents,
    ];

    /// Stable source name (`source.files[].name`).
    pub const fn name(self) -> &'static str {
        match self {
            SourceId::SurfaceSnapshot => "surface_snapshot",
            SourceId::KillSwitch => "kill_switch",
            SourceId::EntryPause => "entry_pause",
            SourceId::ControlRequests => "control_requests",
            SourceId::RunnerPid => "runner_pid",
            SourceId::RunnerWatchdogStamp => "runner_watchdog_stamp",
            SourceId::RunnerWatchdogLedger => "runner_watchdog_ledger",
            SourceId::OwnerRequests => "owner_requests",
            SourceId::KospiIndexHistory => "kospi_index_history",
            SourceId::KosdaqIndexHistory => "kosdaq_index_history",
            SourceId::VixTermStructure => "vix_term_structure",
            SourceId::QuotePoll => "quote_poll",
            SourceId::KisSectorMaster => "kis_sector_master",
            SourceId::UsUniverseMaster => "us_universe_master",
            SourceId::UsShadowBook => "us_shadow_book",
            SourceId::UsCandidates => "us_candidates",
            SourceId::KrTradeEvents => "kr_trade_events",
            SourceId::UsTradeEvents => "us_trade_events",
            SourceId::MarketBriefs => "market_briefs",
            SourceId::KrOwnershipEvents => "kr_ownership_events",
            SourceId::UsOwnershipEvents => "us_ownership_events",
        }
    }

    /// Repository-relative path, `/`-separated (`source.files[].path`). For
    /// the dated partitions and the latest US candidate file this is the
    /// pattern; the file actually read is [`FileState::path`].
    pub const fn rel_path(self) -> &'static str {
        match self {
            SourceId::SurfaceSnapshot => "data/observe/surface_snapshot.json",
            SourceId::KillSwitch => "data/state/kill_switch.json",
            SourceId::EntryPause => "data/state/entry_pause.json",
            SourceId::ControlRequests => "data/state/control_requests",
            SourceId::RunnerPid => ".run/trade_runner.pid",
            SourceId::RunnerWatchdogStamp => "data/observe/runner_watchdog_refresh.json",
            SourceId::RunnerWatchdogLedger => "data/observe/runner_watchdog.jsonl",
            SourceId::OwnerRequests => "data/observe/owner_requests.json",
            SourceId::KospiIndexHistory => "data/state/kospi_index_history.json",
            SourceId::KosdaqIndexHistory => "data/state/kosdaq_index_history.json",
            SourceId::VixTermStructure => "data/observe/vix_term_structure.json",
            SourceId::QuotePoll => "data/state/quote_poll.json",
            SourceId::KisSectorMaster => "data/state/kis_sector_master.json",
            SourceId::UsUniverseMaster => "data/state/us_universe_master.json",
            SourceId::UsShadowBook => "data/us/state/us_shadow_book.json",
            SourceId::UsCandidates => "data/us/observe/candidates/US_*.json",
            SourceId::KrTradeEvents => "data/ledger/counterfactual/trade_events-<KST date>.jsonl",
            SourceId::UsTradeEvents => {
                "data/us/ledger/counterfactual/trade_events-<KST date>.jsonl"
            }
            SourceId::MarketBriefs => "data/state/market_briefs",
            SourceId::KrOwnershipEvents => ownership::KR_PATH,
            SourceId::UsOwnershipEvents => ownership::US_PATH,
        }
    }

    /// The file's file name, as Python error texts name it (`path.name`).
    pub fn file_name(self) -> &'static str {
        let path = self.rel_path();
        path.rsplit('/').next().unwrap_or(path)
    }
}

/// Source status vocabulary of the §14 envelope.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceStatus {
    /// Read and parsed.
    Ok,
    /// Absent.
    Missing,
    /// Present, but not readable or not parseable.
    Unreadable,
    /// Readable, but a ported Python freshness rule says it is too old.
    Stale,
}

impl SourceStatus {
    /// `OK|MISSING|UNREADABLE|STALE`.
    pub const fn code(self) -> &'static str {
        match self {
            SourceStatus::Ok => "OK",
            SourceStatus::Missing => "MISSING",
            SourceStatus::Unreadable => "UNREADABLE",
            SourceStatus::Stale => "STALE",
        }
    }
}

/// What the last import of a source produced.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome<T> {
    /// The file (or directory) does not exist.
    Missing,
    /// It exists but could not be read or parsed; the reason.
    Unreadable(String),
    /// Parsed.
    Loaded(T),
}

impl<T> Outcome<T> {
    /// The parsed value, if any.
    pub fn loaded(&self) -> Option<&T> {
        match self {
            Outcome::Loaded(value) => Some(value),
            Outcome::Missing | Outcome::Unreadable(_) => None,
        }
    }

    /// The import status (never `STALE` — staleness is a projection rule).
    pub fn status(&self) -> SourceStatus {
        match self {
            Outcome::Missing => SourceStatus::Missing,
            Outcome::Unreadable(_) => SourceStatus::Unreadable,
            Outcome::Loaded(_) => SourceStatus::Ok,
        }
    }
}

/// Length and modification time of an imported file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FileMeta {
    /// Bytes.
    pub len: u64,
    /// Modification time, µs since the Unix epoch (`None` when the OS has none).
    pub modified_us: Option<i64>,
}

impl FileMeta {
    pub(crate) fn of(metadata: &std::fs::Metadata) -> FileMeta {
        FileMeta {
            len: metadata.len(),
            modified_us: metadata.modified().ok().and_then(system_time_us),
        }
    }
}

/// `SystemTime` → µs since the Unix epoch.
pub fn system_time_us(time: SystemTime) -> Option<i64> {
    let since = time.duration_since(UNIX_EPOCH).ok()?;
    i64::try_from(since.as_micros()).ok()
}

/// One source and the last thing its import produced.
#[derive(Debug)]
pub struct Slot<T> {
    /// Which file.
    pub source: SourceId,
    /// The file read, repository-relative (the dated partition or the latest
    /// candidate file for the dynamic sources).
    pub rel: String,
    /// The last import's result.
    pub outcome: Outcome<T>,
    /// Length/mtime of the imported file (`None` while missing).
    pub meta: Option<FileMeta>,
    /// Read + parse time of the last import, milliseconds.
    pub parse_ms: Option<f64>,
    /// Bumped whenever `outcome` is replaced.
    pub generation: u64,
    seen: Option<FileMeta>,
    transient: u32,
}

impl<T> Slot<T> {
    fn new(source: SourceId) -> Slot<T> {
        Slot {
            source,
            rel: source.rel_path().to_string(),
            outcome: Outcome::Missing,
            meta: None,
            parse_ms: None,
            generation: 0,
            seen: None,
            transient: 0,
        }
    }

    /// The file name reason texts use (`path.name` in Python).
    fn file_label(&self) -> String {
        self.rel.rsplit('/').next().unwrap_or(&self.rel).to_string()
    }

    /// Points a dynamic slot at another file (a new day's partition, a newer
    /// candidate file); the next poll reads it.
    fn retarget(&mut self, rel: String) {
        if self.rel != rel {
            self.rel = rel;
            self.seen = None;
        }
    }

    fn settle(&mut self, outcome: Outcome<T>, meta: Option<FileMeta>, parse_ms: Option<f64>) {
        self.outcome = outcome;
        self.meta = meta;
        self.parse_ms = parse_ms;
        self.generation += 1;
    }

    /// A contention denial: keep what was imported, retry next tick, give up
    /// after [`TRANSIENT_LIMIT`] ticks. The give-up reason is a fixed sentence
    /// (no attempt counter), so a denial that persists does not change the
    /// outcome — and republish every model — on every later tick.
    fn contended(&mut self, error: &io::Error) -> bool {
        self.seen = None;
        self.transient = self.transient.saturating_add(1);
        if self.transient < TRANSIENT_LIMIT {
            return false;
        }
        let reason = format!(
            "TRANSIENT_ACCESS_DENIED: {} still denied after {TRANSIENT_LIMIT} attempts ({error})",
            self.file_label()
        );
        if matches!(&self.outcome, Outcome::Unreadable(current) if *current == reason) {
            return false;
        }
        self.settle(Outcome::Unreadable(reason), None, None);
        true
    }

    /// Stats the file; `Err(changed)` when there is nothing to parse (the
    /// file is absent, contended, unreadable or unchanged).
    fn stat(&mut self, path: &Path) -> Result<FileMeta, bool> {
        let meta = match std::fs::metadata(path) {
            Ok(metadata) if metadata.is_dir() => {
                return Err(self.fail(format!("{} is a directory", self.file_label())));
            }
            Ok(metadata) => FileMeta::of(&metadata),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Err(self.missing()),
            Err(error) if is_contention(&error) => return Err(self.contended(&error)),
            Err(error) => return Err(self.fail(format!("{}: {error}", self.file_label()))),
        };
        if self.seen == Some(meta) && self.generation > 0 {
            return Err(false);
        }
        Ok(meta)
    }

    fn parsed(&mut self, parsed: Result<T, String>, meta: FileMeta, started: Instant) -> bool {
        let elapsed = started.elapsed().as_secs_f64() * 1000.0;
        self.seen = Some(meta);
        self.transient = 0;
        let outcome = match parsed {
            Ok(value) => Outcome::Loaded(value),
            Err(reason) => Outcome::Unreadable(reason),
        };
        self.settle(outcome, Some(meta), Some(elapsed));
        true
    }

    /// Stats the file and re-imports it when it changed: read whole and closed
    /// ([`read_whole`]), then parsed from memory, the buffer released as soon
    /// as the parse returns. A sharing violation while reading is contention
    /// ([`Slot::contended`]: the previous import stays). Returns whether the
    /// outcome changed.
    fn poll_file(&mut self, root: &Path, parse: fn(&[u8]) -> Result<T, String>) -> bool {
        let path = root.join(&self.rel);
        if let Err(changed) = self.stat(&path) {
            return changed;
        }
        let started = Instant::now();
        let (meta, bytes) = match read_whole(&path) {
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return self.missing(),
            Err(error) if is_contention(&error) => return self.contended(&error),
            Err(error) => return self.fail(format!("{}: {error}", self.file_label())),
        };
        if self.seen == Some(meta) && self.generation > 0 {
            return false;
        }
        let parsed = parse(&bytes);
        drop(bytes);
        self.parsed(parsed, meta, started)
    }

    fn missing(&mut self) -> bool {
        self.transient = 0;
        self.seen = None;
        if matches!(self.outcome, Outcome::Missing) && self.generation > 0 {
            return false;
        }
        self.settle(Outcome::Missing, None, None);
        true
    }

    fn fail(&mut self, reason: String) -> bool {
        self.transient = 0;
        self.seen = None;
        if matches!(&self.outcome, Outcome::Unreadable(current) if *current == reason)
            && self.generation > 0
        {
            return false;
        }
        self.settle(Outcome::Unreadable(reason), None, None);
        true
    }
}

/// Windows refuses a read of a file another process holds without sharing:
/// that is contention (`ERROR_ACCESS_DENIED` while a replace is pending,
/// `ERROR_SHARING_VIOLATION`, `ERROR_LOCK_VIOLATION`), not damage.
pub(crate) fn is_contention(error: &io::Error) -> bool {
    cfg!(windows)
        && (error.kind() == io::ErrorKind::PermissionDenied
            || matches!(error.raw_os_error(), Some(5 | 32 | 33)))
}

/// A small JSON document, parsed whole (never used for the large export).
pub fn parse_json(bytes: &[u8]) -> Result<Value, String> {
    serde_json::from_slice(bytes).map_err(|error| error.to_string())
}

/// `.run/trade_runner.pid`: `int(text.strip())`, `None` when that raises.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PidFile {
    /// The recorded PID, when the text is an integer.
    pub pid: Option<i64>,
}

/// Python `int(text.strip())` for ASCII digits (sign and single `_` between
/// digits allowed); invalid UTF-8 or anything else reads as no PID.
pub fn parse_pid(bytes: &[u8]) -> Result<PidFile, String> {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return Ok(PidFile { pid: None });
    };
    let text = py::py_strip(text);
    let (negative, digits) = match text.as_bytes().first() {
        Some(b'-') => (true, &text[1..]),
        Some(b'+') => (false, &text[1..]),
        _ => (false, text),
    };
    let valid = !digits.is_empty()
        && !digits.starts_with('_')
        && !digits.ends_with('_')
        && !digits.contains("__")
        && digits.bytes().all(|b| b.is_ascii_digit() || b == b'_');
    if !valid {
        return Ok(PidFile { pid: None });
    }
    let pid = digits
        .replace('_', "")
        .parse::<i64>()
        .ok()
        .map(|pid| if negative { -pid } else { pid });
    Ok(PidFile { pid })
}

/// The last non-blank line of `runner_watchdog.jsonl` (`_watchdog_last_event`).
#[derive(Clone, Debug, PartialEq)]
pub enum LedgerTail {
    /// No non-blank line.
    Empty,
    /// The file is not UTF-8 (Python raises out of the whole ops snapshot).
    Undecodable,
    /// The last line parsed to an object.
    Row(Value),
    /// The last line parsed, but not to an object.
    NotObject,
    /// The last line did not parse; the parser's reason.
    Invalid(String),
}

/// `path.read_text(...).splitlines()`, blank lines dropped, `json.loads(lines[-1])`.
pub fn parse_ledger_tail(bytes: &[u8]) -> Result<LedgerTail, String> {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return Ok(LedgerTail::Undecodable);
    };
    let Some(last) = py::py_splitlines(text)
        .into_iter()
        .rev()
        .find(|line| !py::py_strip(line).is_empty())
    else {
        return Ok(LedgerTail::Empty);
    };
    Ok(match serde_json::from_str::<Value>(last) {
        Ok(row @ Value::Object(_)) => LedgerTail::Row(row),
        Ok(_) => LedgerTail::NotObject,
        Err(error) => LedgerTail::Invalid(error.to_string()),
    })
}

/// `quote_poll.json`, reduced to the two top-level keys the index strip reads.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct QuoteSession {
    /// Whether the document is an object.
    pub is_object: bool,
    /// `document.get("session")` (the worker's `kr_phase`/`us_phase` block).
    pub session: Option<Value>,
    /// `document.get("generated_at_utc")`.
    pub generated_at_utc: Option<Value>,
}

/// Parses `quote_poll.json` without materialising its `quotes`/`failures`.
pub fn parse_quote_session(bytes: &[u8]) -> Result<QuoteSession, String> {
    let digest = surface::parse_picked(bytes, &["session", "generated_at_utc"])?;
    Ok(match digest {
        None => QuoteSession::default(),
        Some(mut fields) => QuoteSession {
            is_object: true,
            session: fields.remove("session"),
            generated_at_utc: fields.remove("generated_at_utc"),
        },
    })
}

/// `sorted(p.name for p in control_requests_dir.glob("*.json"))`.
///
/// Missing directory = `[]` (the Python glob yields nothing). A listing that
/// fails for any other reason is `UNREADABLE` — Python folds that into `[]`,
/// which the §14 contract forbids (unknown is not empty).
fn list_json_names(dir: &Path) -> Outcome<Vec<String>> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Outcome::Missing,
        Err(error) => return Outcome::Unreadable(format!("control_requests: {error}")),
    };
    let mut names = Vec::new();
    for entry in entries {
        match entry {
            Ok(entry) => {
                let name = entry.file_name().to_string_lossy().into_owned();
                let matches = if cfg!(windows) {
                    name.to_ascii_lowercase().ends_with(".json")
                } else {
                    name.ends_with(".json")
                };
                if matches {
                    names.push(name);
                }
            }
            Err(error) => return Outcome::Unreadable(format!("control_requests: {error}")),
        }
    }
    names.sort();
    Outcome::Loaded(names)
}

/// Every legacy source, each in its slot.
#[derive(Debug)]
pub struct Sources {
    /// `surface_snapshot.json` digest.
    pub surface: Slot<SurfaceDigest>,
    /// `kill_switch.json`.
    pub kill_switch: Slot<Value>,
    /// `entry_pause.json`.
    pub entry_pause: Slot<Value>,
    /// `control_requests/*.json` names.
    pub control_requests: Slot<Vec<String>>,
    /// `.run/trade_runner.pid`.
    pub runner_pid: Slot<PidFile>,
    /// `runner_watchdog_refresh.json`.
    pub watchdog_stamp: Slot<Value>,
    /// `runner_watchdog.jsonl` last line.
    pub watchdog_ledger: Slot<LedgerTail>,
    /// `owner_requests.json`.
    pub owner_requests: Slot<Value>,
    /// `kospi_index_history.json`.
    pub kospi_history: Slot<Value>,
    /// `kosdaq_index_history.json`.
    pub kosdaq_history: Slot<Value>,
    /// `vix_term_structure.json`.
    pub vix: Slot<Value>,
    /// `quote_poll.json` session block.
    pub quote_poll: Slot<QuoteSession>,
    /// KR universe index.
    pub kr_master: Slot<Vec<UniverseItem>>,
    /// US universe index.
    pub us_master: Slot<Vec<UniverseItem>>,
    /// `us_shadow_book.json` counts.
    pub us_book: Slot<UsBook>,
    /// The latest US candidate file.
    pub us_candidates: Slot<UsCandidates>,
    /// Today's KR trade-event partition.
    pub kr_trade_events: Slot<TradeEvents>,
    /// Today's US trade-event partition.
    pub us_trade_events: Slot<TradeEvents>,
    /// The session-report store (index of file heads).
    pub market_briefs: Slot<reports::Catalog>,
    /// KR ownership filings (`ownership_events.v1`).
    pub kr_ownership: Slot<ownership::OwnershipFile>,
    /// US ownership filings.
    pub us_ownership: Slot<ownership::OwnershipFile>,
}

/// Which sources an [`Importer::poll`] re-imported.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Changed(u32);

impl Changed {
    fn mark(&mut self, source: SourceId) {
        self.0 |= 1 << (source as u32);
    }

    /// Whether `source` changed.
    pub fn contains(self, source: SourceId) -> bool {
        self.0 & (1 << (source as u32)) != 0
    }

    /// Whether anything changed.
    pub fn any(self) -> bool {
        self.0 != 0
    }
}

/// The importer: a repository root and the last import of every source.
#[derive(Debug)]
pub struct Importer {
    root: PathBuf,
    /// Every source's slot.
    pub sources: Sources,
    /// While today's KR trade-event partition is missing: the date of the
    /// newest partition that exists (`Ok(None)` when there is none, `Err`
    /// when the ledger directory cannot be listed).
    pub kr_last_partition: Result<Option<String>, String>,
    /// The same for the US ledger.
    pub us_last_partition: Result<Option<String>, String>,
    report_heads: reports::HeadCache,
    /// What the last import of the desk section store established.
    desk: DeskState,
}

impl Importer {
    /// An importer over `root` (the repository root). Nothing is read until
    /// [`Importer::poll_at`].
    pub fn new(root: impl Into<PathBuf>) -> Importer {
        Importer {
            root: root.into(),
            sources: Sources {
                surface: Slot::new(SourceId::SurfaceSnapshot),
                kill_switch: Slot::new(SourceId::KillSwitch),
                entry_pause: Slot::new(SourceId::EntryPause),
                control_requests: Slot::new(SourceId::ControlRequests),
                runner_pid: Slot::new(SourceId::RunnerPid),
                watchdog_stamp: Slot::new(SourceId::RunnerWatchdogStamp),
                watchdog_ledger: Slot::new(SourceId::RunnerWatchdogLedger),
                owner_requests: Slot::new(SourceId::OwnerRequests),
                kospi_history: Slot::new(SourceId::KospiIndexHistory),
                kosdaq_history: Slot::new(SourceId::KosdaqIndexHistory),
                vix: Slot::new(SourceId::VixTermStructure),
                quote_poll: Slot::new(SourceId::QuotePoll),
                kr_master: Slot::new(SourceId::KisSectorMaster),
                us_master: Slot::new(SourceId::UsUniverseMaster),
                us_book: Slot::new(SourceId::UsShadowBook),
                us_candidates: Slot::new(SourceId::UsCandidates),
                kr_trade_events: Slot::new(SourceId::KrTradeEvents),
                us_trade_events: Slot::new(SourceId::UsTradeEvents),
                market_briefs: Slot::new(SourceId::MarketBriefs),
                kr_ownership: Slot::new(SourceId::KrOwnershipEvents),
                us_ownership: Slot::new(SourceId::UsOwnershipEvents),
            },
            kr_last_partition: Ok(None),
            us_last_partition: Ok(None),
            report_heads: reports::HeadCache::default(),
            desk: DeskState::default(),
        }
    }

    /// The repository root.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The state directory the kill switch, pause and control requests are
    /// read from (`<root>/data/state`), compared against the export's
    /// `producer_roots.state_dir_resolved`.
    pub fn state_dir(&self) -> PathBuf {
        self.root.join("data").join("state")
    }

    /// [`Importer::poll_at`] on the wall clock.
    pub fn poll(&mut self) -> Changed {
        self.poll_at(system_time_us(SystemTime::now()).unwrap_or(0))
    }

    /// Stats every source and re-imports the ones that changed. `now_us`
    /// picks today's (KST) trade-event partitions.
    pub fn poll_at(&mut self, now_us: i64) -> Changed {
        let root = self.root.clone();
        let today = py::kst_date(now_us);
        let sources = &mut self.sources;
        let mut changed = Changed::default();
        let mut note = |source: SourceId, flag: bool| {
            if flag {
                changed.mark(source);
            }
        };
        note(
            SourceId::KillSwitch,
            sources.kill_switch.poll_file(&root, parse_json),
        );
        note(
            SourceId::EntryPause,
            sources.entry_pause.poll_file(&root, parse_json),
        );
        note(
            SourceId::ControlRequests,
            poll_listing(&mut sources.control_requests, &root),
        );
        note(
            SourceId::RunnerPid,
            sources.runner_pid.poll_file(&root, parse_pid),
        );
        note(
            SourceId::RunnerWatchdogStamp,
            sources.watchdog_stamp.poll_file(&root, parse_json),
        );
        note(
            SourceId::RunnerWatchdogLedger,
            sources.watchdog_ledger.poll_file(&root, parse_ledger_tail),
        );
        note(
            SourceId::OwnerRequests,
            sources.owner_requests.poll_file(&root, parse_json),
        );
        note(
            SourceId::KospiIndexHistory,
            sources.kospi_history.poll_file(&root, parse_json),
        );
        note(
            SourceId::KosdaqIndexHistory,
            sources.kosdaq_history.poll_file(&root, parse_json),
        );
        note(
            SourceId::VixTermStructure,
            sources.vix.poll_file(&root, parse_json),
        );
        note(
            SourceId::QuotePoll,
            sources.quote_poll.poll_file(&root, parse_quote_session),
        );
        note(
            SourceId::KisSectorMaster,
            sources.kr_master.poll_file(&root, universe::parse_kr),
        );
        note(
            SourceId::UsUniverseMaster,
            sources.us_master.poll_file(&root, universe::parse_us),
        );
        note(
            SourceId::UsShadowBook,
            sources.us_book.poll_file(&root, us_state::parse_us_book),
        );
        let candidates = &mut sources.us_candidates;
        let flag = match us_state::latest_candidate_file(&root) {
            Ok(Some(rel)) => {
                candidates.retarget(rel);
                candidates.poll_file(&root, us_state::parse_us_candidates)
            }
            Ok(None) => {
                candidates.retarget(US_CANDIDATES_DIR.to_string());
                candidates.missing()
            }
            Err(reason) => {
                candidates.retarget(US_CANDIDATES_DIR.to_string());
                candidates.fail(reason)
            }
        };
        note(SourceId::UsCandidates, flag);
        for (slot, dir, source, last) in [
            (
                &mut sources.kr_trade_events,
                KR_LEDGER_DIR,
                SourceId::KrTradeEvents,
                &mut self.kr_last_partition,
            ),
            (
                &mut sources.us_trade_events,
                US_LEDGER_DIR,
                SourceId::UsTradeEvents,
                &mut self.us_last_partition,
            ),
        ] {
            match &today {
                Some(date) => {
                    slot.retarget(ledger::partition_rel(dir, date));
                    note(source, slot.poll_file(&root, ledger::parse_trade_events));
                }
                None => note(source, slot.fail("시계가 KST 날짜를 주지 않음".to_string())),
            }
            // Only a missing partition needs the newest one (the "0 fills" reason).
            *last = match slot.outcome {
                Outcome::Missing => ledger::latest_partition_date(&root, dir),
                Outcome::Unreadable(_) | Outcome::Loaded(_) => Ok(None),
            };
        }
        note(
            SourceId::MarketBriefs,
            reports::poll_catalog(&mut sources.market_briefs, &root, &mut self.report_heads),
        );
        note(
            SourceId::KrOwnershipEvents,
            sources.kr_ownership.poll_file(&root, ownership::parse_kr),
        );
        note(
            SourceId::UsOwnershipEvents,
            sources.us_ownership.poll_file(&root, ownership::parse_us),
        );
        // Last: the desk projection reads the control files and the brief index polled above.
        let state_dir = root.join("data").join("state");
        note(
            SourceId::SurfaceSnapshot,
            poll_surface(
                &mut sources.surface,
                &root,
                &mut self.desk,
                desk_sections::ProjectionSources {
                    state_dir: &state_dir,
                    now_us,
                    kill_switch: &sources.kill_switch.outcome,
                    entry_pause: &sources.entry_pause.outcome,
                    briefs: &sources.market_briefs.outcome,
                    briefs_generation: sources.market_briefs.generation,
                    brief_heads: &mut self.report_heads,
                },
            ),
        );
        changed
    }

    /// The sections the desk projection built on the last poll (empty while the legacy export
    /// file is read instead of the desk section store).
    pub fn desk_projection(&self) -> &std::collections::BTreeMap<String, Value> {
        self.desk.projected()
    }

    /// Status, metadata and reason of one source, for envelopes and health.
    pub fn file_state(&self, source: SourceId) -> FileState {
        let s = &self.sources;
        match source {
            SourceId::SurfaceSnapshot => FileState::of(&s.surface),
            SourceId::KillSwitch => FileState::of(&s.kill_switch),
            SourceId::EntryPause => FileState::of(&s.entry_pause),
            SourceId::ControlRequests => FileState::of(&s.control_requests),
            SourceId::RunnerPid => FileState::of(&s.runner_pid),
            SourceId::RunnerWatchdogStamp => FileState::of(&s.watchdog_stamp),
            SourceId::RunnerWatchdogLedger => FileState::of(&s.watchdog_ledger),
            SourceId::OwnerRequests => FileState::of(&s.owner_requests),
            SourceId::KospiIndexHistory => FileState::of(&s.kospi_history),
            SourceId::KosdaqIndexHistory => FileState::of(&s.kosdaq_history),
            SourceId::VixTermStructure => FileState::of(&s.vix),
            SourceId::QuotePoll => FileState::of(&s.quote_poll),
            SourceId::KisSectorMaster => FileState::of(&s.kr_master),
            SourceId::UsUniverseMaster => FileState::of(&s.us_master),
            SourceId::UsShadowBook => FileState::of(&s.us_book),
            SourceId::UsCandidates => FileState::of(&s.us_candidates),
            SourceId::KrTradeEvents => FileState::of(&s.kr_trade_events),
            SourceId::UsTradeEvents => FileState::of(&s.us_trade_events),
            SourceId::MarketBriefs => FileState::of(&s.market_briefs),
            SourceId::KrOwnershipEvents => FileState::of(&s.kr_ownership),
            SourceId::UsOwnershipEvents => FileState::of(&s.us_ownership),
        }
    }
}

/// The export digest: from the desk section store and the Rust projection when the store exists,
/// else from the legacy `surface_snapshot.json` (the store's absence is the only switch — a store
/// that exists but cannot be read is `UNREADABLE`, never the old file).
fn poll_surface(
    slot: &mut Slot<SurfaceDigest>,
    root: &Path,
    desk: &mut DeskState,
    sources: desk_sections::ProjectionSources<'_>,
) -> bool {
    let store = root.join(desk_sections::REL_PATH);
    let use_store = !matches!(
        std::fs::metadata(&store),
        Err(error) if error.kind() == io::ErrorKind::NotFound
    );
    if use_store {
        if slot.rel != desk_sections::REL_PATH {
            slot.retarget(desk_sections::REL_PATH.to_string());
            *desk = DeskState::default();
        }
        poll_desk_store(slot, &store, desk, sources)
    } else {
        let legacy = SourceId::SurfaceSnapshot.rel_path();
        if slot.rel != legacy {
            slot.retarget(legacy.to_string());
            *desk = DeskState::default();
        }
        slot.poll_file(root, surface::parse)
    }
}

/// Imports the store rows written since the last import when the store file changed
/// ([`desk_sections::import_store`]), then projects the sections from their sources
/// ([`desk_sections::project`], every poll — the sources change without the store). A writer
/// holding the lock is contention ([`Slot::contended`]: the previous digest stays).
fn poll_desk_store(
    slot: &mut Slot<SurfaceDigest>,
    path: &Path,
    desk: &mut DeskState,
    sources: desk_sections::ProjectionSources<'_>,
) -> bool {
    let meta = match std::fs::metadata(path) {
        Ok(metadata) if metadata.is_dir() => {
            return slot.fail("desk_sections.sqlite is a directory".to_string());
        }
        Ok(metadata) => FileMeta::of(&metadata),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return slot.missing(),
        Err(error) if is_contention(&error) => return slot.contended(&error),
        Err(error) => return slot.fail(format!("desk_sections.sqlite: {error}")),
    };
    let started = Instant::now();
    let previous = std::mem::replace(&mut slot.outcome, Outcome::Missing);
    let was_loaded = matches!(previous, Outcome::Loaded(_));
    let mut digest = match previous {
        Outcome::Loaded(digest) => digest,
        other => {
            slot.outcome = other;
            *desk = DeskState::default();
            SurfaceDigest::default()
        }
    };
    let mut store_changed = false;
    if !was_loaded || slot.seen != Some(meta) {
        match desk_sections::import_store(path, desk, &mut digest) {
            Ok(changed) => {
                slot.seen = Some(meta);
                slot.transient = 0;
                store_changed = changed;
            }
            Err(desk_sections::ImportError::Busy(reason)) => {
                if was_loaded {
                    slot.outcome = Outcome::Loaded(digest);
                }
                return slot.contended(&io::Error::other(reason));
            }
            Err(desk_sections::ImportError::Unreadable(reason)) => {
                *desk = DeskState::default();
                return slot.fail(reason);
            }
        }
    }
    let projected = desk_sections::project(desk, &mut digest, sources, store_changed);
    if store_changed || projected || !was_loaded {
        let elapsed = started.elapsed().as_secs_f64() * 1000.0;
        slot.settle(Outcome::Loaded(digest), Some(meta), Some(elapsed));
        true
    } else {
        slot.outcome = Outcome::Loaded(digest);
        slot.meta = Some(meta);
        false
    }
}

/// Re-lists the control-request directory; the listing is its own stat.
fn poll_listing(slot: &mut Slot<Vec<String>>, root: &Path) -> bool {
    let path = root.join(slot.source.rel_path());
    let started = Instant::now();
    let outcome = list_json_names(&path);
    let meta = std::fs::metadata(&path).ok().map(|m| FileMeta::of(&m));
    if outcome == slot.outcome && slot.generation > 0 {
        slot.meta = meta;
        return false;
    }
    slot.settle(
        outcome,
        meta,
        Some(started.elapsed().as_secs_f64() * 1000.0),
    );
    true
}

/// A source's import facts, detached from its parsed value.
#[derive(Clone, Debug, PartialEq)]
pub struct FileState {
    /// Which file.
    pub source: SourceId,
    /// The file (or directory) actually read, repository-relative.
    pub path: String,
    /// Import status.
    pub status: SourceStatus,
    /// Why it is not `OK`.
    pub reason: Option<String>,
    /// Length/mtime of the imported version.
    pub meta: Option<FileMeta>,
    /// Read + parse time of the last import, ms.
    pub parse_ms: Option<f64>,
    /// Import generation.
    pub generation: u64,
}

impl FileState {
    fn of<T>(slot: &Slot<T>) -> FileState {
        FileState {
            source: slot.source,
            path: slot.rel.clone(),
            status: slot.outcome.status(),
            reason: match &slot.outcome {
                Outcome::Unreadable(reason) => Some(reason.clone()),
                Outcome::Missing | Outcome::Loaded(_) => None,
            },
            meta: slot.meta,
            parse_ms: slot.parse_ms,
            generation: slot.generation,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pid_text_follows_python_int() {
        for (text, pid) in [
            ("28256\n", Some(28256)),
            (" +5 ", Some(5)),
            ("-3", Some(-3)),
            ("1_000", Some(1000)),
            ("1__0", None),
            ("_1", None),
            ("", None),
            ("abc", None),
            ("12.0", None),
        ] {
            assert_eq!(parse_pid(text.as_bytes()).unwrap().pid, pid, "{text:?}");
        }
        assert_eq!(parse_pid(&[0xff, 0xfe]).unwrap().pid, None);
    }

    /// S3: a sharing violation that outlives the retry budget settles once on a
    /// fixed reason; later denials neither change the outcome nor republish.
    #[test]
    fn a_persistent_contention_settles_once_on_a_stable_reason() {
        let mut slot: Slot<Value> = Slot::new(SourceId::KillSwitch);
        slot.settle(
            Outcome::Loaded(serde_json::json!({"active": false})),
            None,
            None,
        );
        let denied = io::Error::new(io::ErrorKind::PermissionDenied, "sharing violation");
        for attempt in 1..TRANSIENT_LIMIT {
            assert!(
                !slot.contended(&denied),
                "attempt {attempt} keeps the import"
            );
            assert!(matches!(slot.outcome, Outcome::Loaded(_)));
        }
        let generation = slot.generation;
        assert!(slot.contended(&denied), "the limit settles UNREADABLE once");
        let Outcome::Unreadable(reason) = slot.outcome.clone() else {
            panic!("expected UNREADABLE");
        };
        assert!(reason.starts_with("TRANSIENT_ACCESS_DENIED: kill_switch.json"));
        for _ in 0..20 {
            assert!(!slot.contended(&denied), "no change on later ticks");
        }
        assert_eq!(slot.outcome, Outcome::Unreadable(reason));
        assert_eq!(slot.generation, generation + 1);
    }

    /// §15 D11 correction: a file is read whole and closed before it is
    /// parsed, so the parse works on the bytes read, never on the file — a
    /// producer that rewrites the file while a (large) parse runs does not
    /// reach it. (The Windows side of the same rule — a handle held through
    /// the parse makes `os.replace` fail with `WinError 5` — needs a Windows
    /// run; this is the portable half.)
    #[test]
    fn a_file_is_read_whole_before_it_is_parsed() {
        use std::sync::{Mutex, PoisonError};
        static TARGET: Mutex<Option<PathBuf>> = Mutex::new(None);
        fn parse(bytes: &[u8]) -> Result<Value, String> {
            let target = TARGET
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone();
            if let Some(path) = target {
                // The producer rewrites the file in place while the parse runs.
                std::fs::write(&path, b"{\"reason\": \"rewritten\"}").unwrap();
            }
            parse_json(bytes)
        }
        let root = std::env::temp_dir().join(format!("legacy-read-whole-{}", std::process::id()));
        let path = root.join(SourceId::KillSwitch.rel_path());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        // Larger than any read buffer: a parse that streamed from the file
        // would meet the rewrite part-way.
        let original = serde_json::json!({"reason": "x".repeat(4 << 20)});
        std::fs::write(&path, original.to_string()).unwrap();
        *TARGET.lock().unwrap_or_else(PoisonError::into_inner) = Some(path.clone());
        let mut slot: Slot<Value> = Slot::new(SourceId::KillSwitch);
        let changed = slot.poll_file(&root, parse);
        *TARGET.lock().unwrap_or_else(PoisonError::into_inner) = None;
        assert!(changed);
        assert_eq!(slot.outcome, Outcome::Loaded(original));
        let (meta, bytes) = read_whole(&path).unwrap();
        assert_eq!(bytes, b"{\"reason\": \"rewritten\"}");
        assert_eq!(meta.len, bytes.len() as u64);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn ledger_tail_reads_the_last_non_blank_line() {
        assert_eq!(
            parse_ledger_tail(b"{\"a\":1}\n{\"b\":2}\n\n  \n").unwrap(),
            LedgerTail::Row(serde_json::json!({"b": 2}))
        );
        assert_eq!(parse_ledger_tail(b"\n\n").unwrap(), LedgerTail::Empty);
        assert_eq!(parse_ledger_tail(b"[1]\n").unwrap(), LedgerTail::NotObject);
        assert!(matches!(
            parse_ledger_tail(b"{\"a\":1}\n{broken\n").unwrap(),
            LedgerTail::Invalid(_)
        ));
        assert_eq!(
            parse_ledger_tail(&[0xff, b'\n']).unwrap(),
            LedgerTail::Undecodable
        );
    }
}
