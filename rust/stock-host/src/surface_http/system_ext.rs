//! System page read models beyond the runner's own health (`plan/UI.md` §5.6
//! · §20): "플랫폼·데이터·런타임을 믿어도 되나".
//!
//! | model | route | built |
//! |---|---|---|
//! | `ui.data_health.v1` | `/api/v1/system/data` | every importer tick, published on change |
//! | `ui.log_tail.v1` | `/api/v1/system/logs` | every importer tick, published on change |
//!
//! Both replace the legacy dashboard's slow paths for this page (`/api/progress`
//! `data_health`, measured 36 s; `/api/dev/logs`): nothing is assembled on a
//! request. Everything is read only — a lake generation's manifest and rows
//! through the committed-bars reader, small state files whole, logs by their
//! tail — and a SQLite file is never opened (its presence is a directory fact).
//!
//! What the page reads, and from where:
//!
//! * **lake D1 per market** — the committed generation of this or last month's
//!   `bars` `D1` partition: its commit instant, rows, the latest sessions with
//!   rows, and the ingest's lineage statements (`coverage:` · `bar-status:`,
//!   `composition/lake_daily.rs` "Coverage"). The D1 freshness verdict is the
//!   runner's (a budget in trading-session minutes on the market calendar);
//!   this module has no calendar and does not judge it.
//! * **daily ingest** — `data/state/logs/ingest_daily/<M>-<date>.log`
//!   (`scripts/ops/ingest_daily.py`): the last run's start, `done … exit=N
//!   results=…` line verbatim, and whether a start has no `done` after it.
//! * **collector** — each deployment's `health/stock-stream.json` snapshot
//!   (`stock_stream::collector::CollectorSnapshot`), fields verbatim.
//! * **authority** — the Python fence's own rule (`legacy_retirement
//!   ._artifact_present`): a Rust artifact (`rust-authority.v1`,
//!   `runtime.sqlite`, `execution.sqlite`) in the state root means the legacy
//!   trading path is fenced; plus each supervisor's legacy scan (`stockctl.json`).
//!   The retired legacy runner's own record (`active_runtime.json`) and log
//!   (`logs/trade_runner.log`) are read no more (2026-10-26: the runner is retired).
//! * **export sections** — `section_health` and each section's head fields
//!   from the export digest the importer already holds.
//! * **data completeness** — the latest `<M>_<date>.json` per market from that
//!   market's folder (KR `data/learning/data_completeness`, US
//!   `data/us/learning/data_completeness` — `run_data_completeness.py` writes the US
//!   report under `US_DATA_LEARNING_DIR`), axes trimmed to their verdict fields.
//! * **US symbol master daily** — `data/state/symbol_master/us_daily/<ET date>.json`
//!   (`stock-migrate symbols us-daily`, `symbols_us_daily_report.v2` / `.v3`, DAT-30 ④):
//!   the newest day's result, gates and change list as the job wrote them, and the last
//!   seven days' results. Nothing is judged here — the job's gates are the verdict. v3
//!   adds the result `SKIPPED_UNJUDGEABLE` (a day passed over because its directory copy
//!   was replaced) with its `cause` / `cause_detail`, and `skipped_days` on later reports.
//! * **batch jobs** — `<state-dir>/health/jobs/<task>.json` (FIX-1025 E14), one file per job
//!   run kind, replaced whole (temp file + rename) by `scripts/ops/data_jobs/_job_run.py`, which
//!   `data-job.cmd` calls at the job's start and end:
//!
//!   ```json
//!   {"schema_version": "job_run.v1", "task": "open_data.us_av_est",
//!    "label": "공개 자료 수집 · 미장 애널리스트 추정치", "started_at": "2026-10-25T07:00:00+09:00",
//!    "finished_at": "2026-10-25T07:03:12+09:00", "exit_code": 0}
//!   ```
//!
//!   `task` (= the file name) is the job and the variant its arguments pick
//!   (`<job>[.<phase|mode|part>][.<market>]` — the wrapper is not told the scheduler's task name,
//!   and one task may run several jobs), `label` the Korean name the page shows; instants carry
//!   an offset; at start `finished_at` and `exit_code` are both `null`, at end both set. The row's
//!   `state` is `RUNNING` (no end yet) / `SUCCEEDED` (exit 0) / `FAILED`; a record that breaks
//!   the shape is an `UNREADABLE` row with a Korean `blank_reason` and the producer's words in
//!   `error`, and a missing directory, an unlistable one and an empty one each say so. The
//!   records are kept between builds ([`JobsCache`]): a directory whose modified time did not
//!   move is not listed again, and a record whose size and modified time did not move is not
//!   read again (every [`JOBS_RESCAN_US`] everything is checked anyway).
//! * **break verification** — `data/state/break_verification/<M>.pending.count.json`
//!   (`stock-analysis pending-breaks`, the daily 22:30 task; owner 2026-10-10: a US
//!   one-day move the ledger does not explain is flagged pending and checked per symbol,
//!   never cut by rule): how many breaks wait for a fact-check — in the runner universe
//!   the job was given (`--allow-file`) and across every lane —, the flags by reason and
//!   the verdicts applied, as the job counted them, with its as-of and rules. The queue
//!   rows stay in the job's parquet; whether the count is current is the job's as-of
//!   against the calendar, which this module does not hold.

use std::collections::BTreeMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use chrono::{Datelike, Months, NaiveDate, TimeZone, Utc};
use serde_json::{Map, Value, json};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::lake::{LAKE_CANONICAL, bars_partition};
use stock_domain::market::MarketId;
use stock_lake::layout;
use stock_stream::pipeline::{BARS_DATASET, CommittedBars, read_committed_bars_within};

use crate::legacy_import::py::{fromisoformat_utc, parse_iso_text, rfc3339_micros};
use crate::legacy_import::{FileMeta, Importer, Outcome, SourceStatus, is_contention};
use crate::supervisor::stack::attestation_detail;

use super::blank;
use super::envelope::SourceFile;
use super::filecache::{CachedDir, CachedFile};
use super::models::ModelOutput;
use super::runtime::read::Doc;
use super::runtime::{RuntimeRead, local_date};

/// `ui.data_health.v1`.
pub const DATA_HEALTH: &str = "ui.data_health.v1";
/// `ui.log_tail.v1`.
pub const LOG_TAIL: &str = "ui.log_tail.v1";
/// The daily ingest's log directory (`<state-dir>/logs/ingest_daily`).
pub const INGEST_LOG_REL: &str = "data/state/logs/ingest_daily";
/// KR data completeness reports (`data_completeness_dir`).
pub const COMPLETENESS_REL: &str = "data/learning/data_completeness";
/// US data completeness reports (the producer's `US_DATA_LEARNING_DIR`).
pub const COMPLETENESS_US_REL: &str = "data/us/learning/data_completeness";
/// The US symbol master's daily reports (`symbols us-daily --daily-dir`).
pub const SYMBOL_MASTER_DAILY_REL: &str = "data/state/symbol_master/us_daily";
/// Days of results the block lists besides the newest report.
const SYMBOL_MASTER_DAILY_RECENT: usize = 7;
/// The break verification queue's counts (`stock-analysis pending-breaks --out
/// <dir>/<M>.pending.parquet` writes `<M>.pending.count.json` beside it).
pub const BREAK_VERIFICATION_REL: &str = "data/state/break_verification";
/// The Python fence's state root (`legacy_retirement.authority_root`).
pub const AUTHORITY_ROOT_REL: &str = "data/state";
/// `job_run.v1` — one scheduled task's last run (`<state-dir>/health/jobs/<task>.json`).
pub const JOB_RUN: &str = "job_run.v1";
/// Job records listed per state directory (147 scheduled tasks on 10-25).
const JOBS_MAX: usize = 400;
/// Largest job record read; one record is a few hundred bytes.
const JOB_FILE_MAX_BYTES: u64 = 64 * 1024;
/// The kept job records are all checked again at least this often, whatever the directory says.
pub const JOBS_RESCAN_US: u64 = 30_000_000;
/// Lines of a log tail.
pub const TAIL_LINES: usize = 200;
/// Bytes read from a log's end for its tail.
pub const TAIL_BYTES: u64 = 64 * 1024;
/// Bytes read from the end of the stack log (and an adopted execd's own log) for its tail: the
/// runner writes one ~43 KB `SHADOW_RUNNER_TICK` line a tick (2026-10-26), so [`TAIL_BYTES`]
/// would hold one or two lines.
pub const STACK_TAIL_BYTES: u64 = 1024 * 1024;
/// Characters kept of one stack-log line; the rest is cut with a marker that says so.
pub const STACK_LINE_CHARS: usize = 2_000;
/// The stack log grows every second; its tail is read again at most this often.
const STACK_REREAD: Duration = Duration::from_secs(10);
/// Largest D1 generation held while summarising it.
const LAKE_MAX_ROWS: u64 = 2_000_000;
/// Sessions listed per market (dates with rows, lineage statements).
const LAKE_DATES: usize = 5;
/// Ingest log files listed per market.
const INGEST_FILES: usize = 7;
/// The Rust authority marker (`safety::RUST_MARKER`).
const RUST_MARKER: &str = "rust-authority.v1";
/// Its first two lines (`safety::MARKER_PREAMBLE`).
const MARKER_PREAMBLE: &str = "stockbot.rust-authority.v1\nNO_PYTHON_FALLBACK\n";

const MARKETS: [(&str, MarketId); 2] = [("KR", MarketId::Kr), ("US", MarketId::Us)];

fn at_ns(ns: i64) -> Value {
    rfc3339_micros(ns.div_euclid(1_000)).map_or(Value::Null, Value::String)
}

fn at_us(us: Option<i64>) -> Value {
    us.and_then(rfc3339_micros)
        .map_or(Value::Null, Value::String)
}

// ── secret masking (dev_reader._redact) ─────────────────────────────────────

const SECRET_KEYS: [&str; 9] = [
    "appkey",
    "appsecret",
    "app_key",
    "app_secret",
    "secret",
    "token",
    "authorization",
    "password",
    "api_key",
];

fn word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Whether the Rust authority marker under `root` (`data/state/rust-authority.v1`)
/// exists and carries its preamble — the cutover's record. Unreadable or foreign
/// is `false` (the legacy files stay listed as sources).
pub fn rust_authority_marked(root: &Path) -> bool {
    std::fs::read(root.join(AUTHORITY_ROOT_REL).join(RUST_MARKER))
        .is_ok_and(|bytes| bytes.starts_with(MARKER_PREAMBLE.as_bytes()))
}

/// `dev_reader._redact`: `key[=:]value` pairs whose key is a secret name get
/// the value (six characters or more) replaced by `***` — the display layer's
/// second defence (logs are secret-safe by design).
pub fn redact(line: &str) -> String {
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::with_capacity(line.len());
    let mut i = 0;
    'scan: while i < chars.len() {
        let boundary_before = i == 0 || !word(chars[i - 1]);
        if boundary_before {
            for key in SECRET_KEYS {
                let len = key.chars().count();
                if i + len > chars.len() {
                    continue;
                }
                let candidate: String = chars[i..i + len].iter().collect();
                if !candidate.eq_ignore_ascii_case(key) {
                    continue;
                }
                let after = i + len;
                if after < chars.len() && word(chars[after]) {
                    continue;
                }
                // (['"]?\s*[:=]\s*)(['"]?)([^\s'",}]{6,})
                let mut j = after;
                if j < chars.len() && (chars[j] == '\'' || chars[j] == '"') {
                    j += 1;
                }
                while j < chars.len() && chars[j].is_whitespace() {
                    j += 1;
                }
                if j >= chars.len() || (chars[j] != ':' && chars[j] != '=') {
                    continue;
                }
                j += 1;
                while j < chars.len() && chars[j].is_whitespace() {
                    j += 1;
                }
                let value_start = |k: usize| -> usize {
                    let mut end = k;
                    while end < chars.len()
                        && !chars[end].is_whitespace()
                        && !matches!(chars[end], '\'' | '"' | ',' | '}')
                    {
                        end += 1;
                    }
                    end
                };
                let mut quote_end = j;
                if j < chars.len() && (chars[j] == '\'' || chars[j] == '"') {
                    quote_end = j + 1;
                }
                let end = value_start(quote_end);
                if end - quote_end < 6 {
                    continue;
                }
                out.extend(chars[i..quote_end].iter());
                out.push_str("***");
                i = end;
                continue 'scan;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

// ── log tails ───────────────────────────────────────────────────────────────

/// The end of one log file.
#[derive(Clone, Debug, PartialEq)]
pub struct Tail {
    /// Its last lines, masked.
    pub lines: Vec<String>,
    /// Byte offset the read started at (0 = the whole file).
    pub from_offset: u64,
}

/// Reads the last `window` bytes of `path` (the handle held only for the
/// copy) and keeps its last [`TAIL_LINES`] complete lines, masked, each cut at
/// `line_chars` characters when given ([`cut_line`]).
fn read_tail(
    path: &Path,
    len: u64,
    window: u64,
    line_chars: Option<usize>,
) -> std::io::Result<Tail> {
    let mut file = std::fs::File::open(path)?;
    let from = len.saturating_sub(window);
    file.seek(SeekFrom::Start(from))?;
    let mut bytes = Vec::new();
    file.by_ref().take(window).read_to_end(&mut bytes)?;
    drop(file);
    let text = String::from_utf8_lossy(&bytes);
    let mut lines: Vec<&str> = text.lines().collect();
    if from > 0 && !lines.is_empty() {
        lines.remove(0); // a partial first line
    }
    let start = lines.len().saturating_sub(TAIL_LINES);
    Ok(Tail {
        lines: lines[start..]
            .iter()
            .map(|line| cut_line(&redact(line), line_chars))
            .collect(),
        from_offset: from,
    })
}

/// `line` whole, or (over `cap` characters) its first `cap` and what was cut — masked before it
/// is cut, so a secret's value is never half kept.
fn cut_line(line: &str, cap: Option<usize>) -> String {
    let Some(cap) = cap else {
        return line.to_string();
    };
    let total = line.chars().count();
    if total <= cap {
        return line.to_string();
    }
    let head: String = line.chars().take(cap).collect();
    format!("{head} … (한 줄 {total}자 중 앞 {cap}자)")
}

/// One tailed log, re-read when its length or mtime changed.
#[derive(Debug)]
struct TailFile {
    id: &'static str,
    rel: String,
    path: PathBuf,
    meta: Option<FileMeta>,
    tail: Outcome<Tail>,
    polled: bool,
    /// Bytes read from the end ([`TAIL_BYTES`], a busy log [`STACK_TAIL_BYTES`]).
    window: u64,
    /// Characters kept of one line (`None` = whole lines).
    line_chars: Option<usize>,
    /// The least time between two reads of a changed file (`None` = every poll).
    every: Option<Duration>,
    /// When the tail was last read.
    read_at: Option<Instant>,
}

impl TailFile {
    fn new(id: &'static str, root: &Path, rel: &str) -> TailFile {
        TailFile {
            id,
            rel: rel.to_string(),
            path: root.join(rel),
            meta: None,
            tail: Outcome::Missing,
            polled: false,
            window: TAIL_BYTES,
            line_chars: None,
            every: None,
            read_at: None,
        }
    }

    /// A long-lined log written every second (the stack log, an adopted execd's own log): a
    /// [`STACK_TAIL_BYTES`] window, each line cut at [`STACK_LINE_CHARS`], read again at most
    /// every [`STACK_REREAD`].
    fn busy(mut self) -> TailFile {
        self.window = STACK_TAIL_BYTES;
        self.line_chars = Some(STACK_LINE_CHARS);
        self.every = Some(STACK_REREAD);
        self
    }

    fn retarget(&mut self, root: &Path, rel: &str) {
        if self.rel != rel {
            self.rel = rel.to_string();
            self.path = root.join(rel);
            self.meta = None;
            self.polled = false;
            self.read_at = None;
        }
    }

    fn poll(&mut self) {
        if self.polled
            && let (Some(every), Some(at)) = (self.every, self.read_at)
            && at.elapsed() < every
        {
            return;
        }
        match std::fs::metadata(&self.path) {
            Ok(metadata) if metadata.is_file() => {
                let meta = FileMeta::of(&metadata);
                if self.polled && self.meta == Some(meta) {
                    return;
                }
                match read_tail(&self.path, meta.len, self.window, self.line_chars) {
                    Ok(tail) => {
                        self.tail = Outcome::Loaded(tail);
                        self.meta = Some(meta);
                        self.read_at = Some(Instant::now());
                    }
                    Err(error) if is_contention(&error) => return,
                    Err(error) => {
                        self.tail = Outcome::Unreadable(format!("{}: {error}", self.rel));
                        self.meta = None;
                    }
                }
            }
            Ok(_) => {
                self.tail = Outcome::Unreadable(format!("{} 은 파일이 아님", self.rel));
                self.meta = None;
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                self.tail = Outcome::Missing;
                self.meta = None;
            }
            Err(error) if is_contention(&error) => return,
            Err(error) => {
                self.tail = Outcome::Unreadable(format!("{}: {error}", self.rel));
                self.meta = None;
            }
        }
        self.polled = true;
    }

    fn to_value(&self, label: &str, missing: &str) -> Value {
        let (lines, from_offset, reason) = match &self.tail {
            Outcome::Loaded(tail) => (json!(tail.lines), json!(tail.from_offset), Value::Null),
            Outcome::Missing => (Value::Null, Value::Null, json!(missing)),
            Outcome::Unreadable(reason) => (Value::Null, Value::Null, json!(reason)),
        };
        json!({
            "id": self.id,
            "label": label,
            "path": self.rel,
            "status": self.tail.status().code(),
            "bytes": self.meta.map(|m| m.len),
            "modified_at": at_us(self.meta.and_then(|m| m.modified_us)),
            "from_offset": from_offset,
            "lines": lines,
            "blank_reason": reason,
        })
    }

    fn source_file(&self, name: &'static str, missing: &str) -> SourceFile {
        let (status, reason) = match &self.tail {
            Outcome::Loaded(_) => (SourceStatus::Ok, None),
            Outcome::Missing => (SourceStatus::Missing, Some(missing.to_string())),
            Outcome::Unreadable(reason) => (SourceStatus::Unreadable, Some(reason.clone())),
        };
        SourceFile {
            name,
            path: self.rel.clone(),
            mtime: self
                .meta
                .and_then(|m| m.modified_us)
                .and_then(rfc3339_micros),
            status,
            blank_reason: reason,
        }
    }
}

// ── lake D1 ─────────────────────────────────────────────────────────────────

/// What one committed D1 generation says, summarised once per generation.
#[derive(Clone, Debug, PartialEq)]
struct LakeSummary {
    generation: u64,
    committed_at_ns: i64,
    schema_version: String,
    rows: usize,
    quarantined: Vec<String>,
    /// Session → (rows, distinct instruments).
    dates: BTreeMap<String, (usize, usize)>,
    /// Session → what the lineage states about it.
    coverage: BTreeMap<String, SessionCoverage>,
    malformed: usize,
}

/// One session's lineage statements: the sources `(id, scope)` that
/// collected it, and the `NO_TRADE` and `MISSING` counts.
type SessionCoverage = (Vec<(String, String)>, usize, usize);

fn summarise(market: &str, bars: &CommittedBars) -> LakeSummary {
    let mut per_date: BTreeMap<String, (usize, std::collections::BTreeSet<&str>)> = BTreeMap::new();
    for row in &bars.rows {
        if let Some(date) = local_date(market, row.ts_ns) {
            let slot = per_date.entry(date).or_default();
            slot.0 += 1;
            slot.1.insert(row.instrument_id.as_str());
        }
    }
    let mut coverage: BTreeMap<String, SessionCoverage> = BTreeMap::new();
    let mut malformed = 0usize;
    for entry in &bars.source_revisions {
        let (body, is_coverage) = if let Some(body) = entry.strip_prefix("coverage:") {
            (body, true)
        } else if let Some(body) = entry.strip_prefix("bar-status:") {
            (body, false)
        } else {
            continue;
        };
        let parts: Vec<&str> = body.splitn(4, ':').collect();
        let [tf, day, third, fourth] = parts.as_slice() else {
            malformed += 1;
            continue;
        };
        if *tf != "D1" || NaiveDate::parse_from_str(day, "%Y-%m-%d").is_err() {
            malformed += 1;
            continue;
        }
        let slot = coverage.entry((*day).to_string()).or_default();
        if is_coverage {
            slot.0.push(((*third).to_string(), (*fourth).to_string()));
        } else {
            match *third {
                "NO_TRADE" => slot.1 += 1,
                "MISSING" => slot.2 += 1,
                _ => malformed += 1,
            }
        }
    }
    LakeSummary {
        generation: bars.generation,
        committed_at_ns: bars.committed_at_ns,
        schema_version: bars.schema_version.clone(),
        rows: bars.rows.len(),
        quarantined: bars.quarantined.clone(),
        dates: per_date
            .into_iter()
            .map(|(date, (rows, instruments))| (date, (rows, instruments.len())))
            .collect(),
        coverage,
        malformed,
    }
}

/// The D1 partition of `market` for the month of `month` below `bars`.
fn d1_partition(market: MarketId, month: NaiveDate) -> Option<String> {
    let path = bars_partition(market, Timeframe::D1, &month.to_string()).ok()?;
    path.strip_prefix(&format!("{LAKE_CANONICAL}/{BARS_DATASET}/"))
        .map(str::to_string)
}

#[derive(Debug, Default)]
struct LakeMarket {
    partition: Option<String>,
    summary: Option<LakeSummary>,
    problem: Option<String>,
}

// ── ingest logs ─────────────────────────────────────────────────────────────

/// One `ingest_daily` log, parsed.
#[derive(Clone, Debug, PartialEq)]
pub struct IngestLog {
    lines: usize,
    last_start_at: Option<i64>,
    last_done: Option<(Option<i64>, Option<i64>, Value)>,
    last_line: Option<(Option<i64>, String)>,
    unfinished: bool,
}

fn line_time(line: &str) -> (Option<i64>, &str) {
    match line.split_once(' ') {
        Some((stamp, rest)) if stamp.ends_with('Z') && stamp.len() == 20 => {
            (parse_iso_text(stamp), rest)
        }
        _ => (None, line),
    }
}

fn parse_ingest_log(bytes: &[u8]) -> Result<IngestLog, String> {
    let text = String::from_utf8_lossy(bytes);
    let mut log = IngestLog {
        lines: 0,
        last_start_at: None,
        last_done: None,
        last_line: None,
        unfinished: false,
    };
    let mut start_seen_after_done = false;
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        log.lines += 1;
        let (at, message) = line_time(line);
        if message.starts_with("[ingest_daily] start ") {
            log.last_start_at = at;
            start_seen_after_done = true;
        } else if let Some(rest) = message.strip_prefix("[ingest_daily] done ") {
            let exit = rest
                .split_whitespace()
                .find_map(|token| token.strip_prefix("exit="))
                .and_then(|code| code.parse::<i64>().ok());
            let results = rest
                .split_once("results=")
                .and_then(|(_, json)| serde_json::from_str::<Value>(json).ok())
                .unwrap_or(Value::Null);
            log.last_done = Some((at, exit, results));
            start_seen_after_done = false;
        }
        log.last_line = Some((at, redact(message)));
    }
    log.unfinished = start_seen_after_done;
    Ok(log)
}

fn is_ingest_log(name: &str) -> bool {
    ingest_log_key(name).is_some()
}

/// `KR-2026-09-25.log` → `("KR", "2026-09-25")`.
fn ingest_log_key(name: &str) -> Option<(&str, &str)> {
    let stem = name.strip_suffix(".log")?;
    let (market, date) = stem.split_once('-')?;
    (matches!(market, "KR" | "US") && NaiveDate::parse_from_str(date, "%Y-%m-%d").is_ok())
        .then_some((market, date))
}

// ── data completeness ───────────────────────────────────────────────────────

const AXIS_FIELDS: [&str; 10] = [
    "id",
    "stage",
    "source",
    "status",
    "reason",
    "fill_rate",
    "attempted",
    "filled",
    "freshness_status",
    "last_seen_at",
];

/// A completeness report, trimmed at parse time to what the page reads.
fn parse_completeness(bytes: &[u8]) -> Result<Value, String> {
    let body: Value = serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
    if body.get("schema_version").and_then(Value::as_str) != Some("data_completeness.v1") {
        return Err("schema_version ≠ data_completeness.v1".to_string());
    }
    let axes: Vec<Value> = body
        .get("axes")
        .and_then(Value::as_array)
        .map(|axes| {
            axes.iter()
                .map(|axis| {
                    let mut row = Map::new();
                    for key in AXIS_FIELDS {
                        row.insert(
                            key.to_string(),
                            axis.get(key).cloned().unwrap_or(Value::Null),
                        );
                    }
                    Value::Object(row)
                })
                .collect()
        })
        .unwrap_or_default();
    let window = body.get("window").cloned().unwrap_or(Value::Null);
    Ok(json!({
        "generated_at": body.get("generated_at_utc").and_then(Value::as_str).and_then(parse_iso_text).and_then(rfc3339_micros),
        "market": body.get("market"),
        "window": {
            "sessions_requested": window.get("sessions_requested"),
            "sessions_observed": window.get("sessions_observed"),
            "calendar_latest_session": window.get("calendar_latest_session"),
            "baseline_session": window.get("baseline_session"),
        },
        "summary": body.get("summary").cloned().unwrap_or(Value::Null),
        "axes_without_producer": body.pointer("/requirements/axes_without_producer").cloned().unwrap_or(Value::Null),
        "axes": axes,
        "errors": body.get("errors").and_then(Value::as_array).map_or(0, Vec::len),
    }))
}

fn is_completeness(name: &str) -> bool {
    completeness_key(name).is_some()
}

/// `KR_2026-09-25.json` → `("KR", "2026-09-25")`.
fn completeness_key(name: &str) -> Option<(&str, &str)> {
    let stem = name.strip_suffix(".json")?;
    let (market, date) = stem.split_once('_')?;
    (matches!(market, "KR" | "US") && NaiveDate::parse_from_str(date, "%Y-%m-%d").is_ok())
        .then_some((market, date))
}

// ── US symbol master daily ──────────────────────────────────────────────────

/// A `symbols_us_daily_report.v2` or `.v3`, trimmed at parse time to what the page reads
/// (the `still_listed` names become their count — 900+ rows the page does not list). The v3
/// skip fields (`cause`, `cause_detail`, `skipped_days`) are passed on only when the report
/// has them (a v2 report reads as before).
fn parse_symbol_master_daily(bytes: &[u8]) -> Result<Value, String> {
    let body: Value = serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
    if !matches!(
        body.get("schema_version").and_then(Value::as_str),
        Some("symbols_us_daily_report.v2" | "symbols_us_daily_report.v3")
    ) {
        return Err("schema_version ≠ symbols_us_daily_report.v2 | .v3".to_string());
    }
    let pick = |key: &str| body.get(key).cloned().unwrap_or(Value::Null);
    let mut out = json!({
        "date": pick("date"),
        "result": pick("result"),
        "generation_before": pick("generation_before"),
        "generation": pick("generation"),
        "counts": pick("counts"),
        "items": pick("items"),
        "gates": pick("gates"),
        "pending_absence": pick("pending_absence"),
        "still_listed": body.get("still_listed").and_then(Value::as_array).map(Vec::len),
        "still_listed_delta": pick("still_listed_delta"),
        "disagreements": pick("disagreements"),
        "unresolved": pick("unresolved"),
        "inactive_source": pick("inactive_source"),
        "approval": pick("approval"),
        "closes_definition": pick("closes_definition"),
    });
    for key in ["cause", "cause_detail", "skipped_days"] {
        if let Some(value) = body.get(key) {
            out[key] = value.clone();
        }
    }
    Ok(out)
}

// ── break verification ──────────────────────────────────────────────────────

/// `US.pending.count.json` → `US`.
fn break_count_market(name: &str) -> Option<&str> {
    name.strip_suffix(".pending.count.json")
        .filter(|market| matches!(*market, "KR" | "US"))
}

fn is_break_count(name: &str) -> bool {
    break_count_market(name).is_some()
}

/// A `pending-breaks` count, as the job wrote it, under names that say what each number
/// counts: `pending` is the queue the job wrote (the `--allow-file` universe, from
/// `--since`), `pending_all_sessions` every pending break of every lane. A file without
/// its market, as-of or either count is unreadable, never read as zero.
fn parse_break_count(bytes: &[u8]) -> Result<Value, String> {
    let body: Value = serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
    let text = |key: &str| {
        body.get(key)
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| format!("{key} 없음"))
    };
    let count = |key: &str| {
        body.get(key)
            .and_then(Value::as_u64)
            .ok_or_else(|| format!("{key} 없음"))
    };
    // The file name only (the job writes the full path; either separator).
    let universe_file = body
        .get("allow_file")
        .and_then(Value::as_str)
        .and_then(|path| path.rsplit(['/', '\\']).next());
    let pick = |key: &str| body.get(key).cloned().unwrap_or(Value::Null);
    Ok(json!({
        "market": text("market")?,
        "as_of": text("as_of")?,
        "rule": pick("rule"),
        "price_policy_rule": pick("price_policy_rule"),
        "queue_pending": count("pending")?,
        "queue_universe": universe_file,
        "queue_since": pick("since"),
        "all_pending": count("pending_all_sessions")?,
        "lanes": pick("series"),
        "flagged_by_reason": pick("flagged_by_reason"),
        "verdict_rows": pick("verdict_rows"),
        "verdicts_applied": pick("verdicts_applied"),
    }))
}

/// `2026-10-07.json`.
fn is_symbol_master_daily(name: &str) -> bool {
    name.strip_suffix(".json")
        .is_some_and(|stem| NaiveDate::parse_from_str(stem, "%Y-%m-%d").is_ok())
}

// ── the stack's logs ────────────────────────────────────────────────────────

/// Where the stack's own logs are, from the deployment's `stockctl.toml` (`stock-surface serve
/// --stockctl-config`): the supervisor's live stack log `[log] dir`/`<stem>.log` (the runner's,
/// execd's and every supervised child's stderr; rotated files are older by construction —
/// `supervisor::log_capture`), the Shadow / paper execd's own log when its scheduled task
/// starts it (`[execd_task]`: `<execd_state_dir>/logs/paper-execd.log`), and the AI
/// selection's `ai-select-<M>.log`, which `ai-select.cmd` writes into the same log folder.
/// Read once at the start; the logs themselves are read-only tails.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StackLogs {
    /// The desk was started without `--stockctl-config`.
    NotConfigured,
    /// The config did not read (`path: error`).
    Unreadable(String),
    /// The config read.
    Read {
        /// `[log]` dir and stem; `None` = the config has no `[log]` table.
        log: Option<(PathBuf, String)>,
        /// The adopted execd's own log file; `None` = stockctl spawns execd, whose stderr is
        /// in the stack log.
        execd: Option<PathBuf>,
    },
}

impl StackLogs {
    /// The log locations the `stockctl.toml` at `path` names.
    pub fn from_stockctl(path: &Path) -> StackLogs {
        let config = std::fs::read_to_string(path)
            .map_err(|error| error.to_string())
            .and_then(|text| crate::supervisor::config::Config::parse(&text));
        match config {
            Ok(config) => {
                let role = crate::supervisor::adopt::AdoptedRole::Primary;
                StackLogs::Read {
                    log: config
                        .log
                        .as_ref()
                        .map(|log| (log.dir.clone(), log.stem.clone())),
                    execd: config.adopted(role).map(|execd| {
                        execd
                            .state_dir
                            .join("logs")
                            .join(format!("{}.log", role.log_stem()))
                    }),
                }
            }
            Err(error) => StackLogs::Unreadable(format!("{}: {error}", path.display())),
        }
    }

    /// Why a log of the log folder has nothing to read: no folder known — or, known, `absent`
    /// (its file not written yet).
    fn missing(&self, absent: &str) -> String {
        match self {
            StackLogs::NotConfigured => {
                "러너 로그 위치를 모름 — 데스크가 배포 설정 없이 기동됨".to_string()
            }
            StackLogs::Unreadable(why) => {
                format!("배포 설정을 읽지 못해 러너 로그 위치를 모름 — {why}")
            }
            StackLogs::Read { log: None, .. } => {
                "배포 설정에 로그 폴더가 없음 — 러너 기록이 파일로 남지 않음".to_string()
            }
            StackLogs::Read { log: Some(_), .. } => absent.to_string(),
        }
    }

    /// Why execd's own log has nothing to read.
    fn execd_missing(&self) -> String {
        match self {
            StackLogs::Read { execd: Some(_), .. } => {
                "집행기 로그 파일 없음 — 집행기가 아직 기동하지 않음".to_string()
            }
            StackLogs::Read {
                execd: None,
                log: Some(_),
            } => "집행기를 감독기가 직접 띄움 — 집행기 기록은 러너(스택) 로그에 함께 실림(따로 쓰는 파일 없음)"
                .to_string(),
            StackLogs::Read {
                execd: None,
                log: None,
            } => "집행기를 감독기가 직접 띄움 — 집행기 기록은 러너 기록과 함께 가고, 배포 설정에 로그 폴더가 없음"
                .to_string(),
            other => other.missing(""),
        }
    }
}

// ── the reader ──────────────────────────────────────────────────────────────

fn parse_text(bytes: &[u8]) -> Result<String, String> {
    String::from_utf8(bytes.to_vec()).map_err(|error| error.to_string())
}

/// Every file the two models read, each re-read only when it changed.
#[derive(Debug)]
pub struct SystemReader {
    root: PathBuf,
    lake_root: PathBuf,
    lake_cache: BTreeMap<String, LakeSummary>,
    lake: BTreeMap<&'static str, LakeMarket>,
    ingest: CachedDir<IngestLog>,
    completeness: CachedDir<Value>,
    completeness_us: CachedDir<Value>,
    symbol_master_daily: CachedDir<Value>,
    break_verification: CachedDir<Value>,
    marker: CachedFile<String>,
    discord_log: TailFile,
    ingest_tails: BTreeMap<&'static str, TailFile>,
    jobs: JobsCache,
    /// Where the stack's logs are ([`SystemReader::set_stack_logs`]).
    logs: StackLogs,
    /// The live stack log (`[log]`).
    stack_log: TailFile,
    /// The adopted execd's own log (`[execd_task]`).
    execd_log: TailFile,
    /// `ai-select-<M>.log` by market.
    ai_select_logs: BTreeMap<&'static str, TailFile>,
}

impl SystemReader {
    /// A reader over the repository at `root`. Nothing is read until [`SystemReader::poll`].
    pub fn new(root: &Path) -> SystemReader {
        SystemReader {
            root: root.to_path_buf(),
            lake_root: root.join("data").join(LAKE_CANONICAL),
            lake_cache: BTreeMap::new(),
            lake: BTreeMap::new(),
            ingest: CachedDir::new(root, INGEST_LOG_REL),
            completeness: CachedDir::new(root, COMPLETENESS_REL),
            completeness_us: CachedDir::new(root, COMPLETENESS_US_REL),
            symbol_master_daily: CachedDir::new(root, SYMBOL_MASTER_DAILY_REL),
            break_verification: CachedDir::new(root, BREAK_VERIFICATION_REL),
            marker: CachedFile::new(root, &format!("{AUTHORITY_ROOT_REL}/{RUST_MARKER}")),
            discord_log: TailFile::new("discord_bot", root, "logs/discord_bot.log"),
            ingest_tails: [
                ("KR", TailFile::new("ingest_daily_kr", root, INGEST_LOG_REL)),
                ("US", TailFile::new("ingest_daily_us", root, INGEST_LOG_REL)),
            ]
            .into_iter()
            .collect(),
            jobs: JobsCache::default(),
            logs: StackLogs::NotConfigured,
            stack_log: TailFile::new("runner_stack", root, "").busy(),
            execd_log: TailFile::new("execd", root, "").busy(),
            ai_select_logs: [
                ("KR", TailFile::new("ai_select_kr", root, "")),
                ("US", TailFile::new("ai_select_us", root, "")),
            ]
            .into_iter()
            .collect(),
        }
    }

    /// Names the stack's logs ([`StackLogs`]); until then (and without a config) the logs page
    /// says their locations are not known.
    pub fn set_stack_logs(&mut self, logs: StackLogs) {
        if let StackLogs::Read { log, execd } = &logs {
            if let Some((dir, stem)) = log {
                let live = dir.join(format!("{stem}.log"));
                self.stack_log
                    .retarget(&self.root, &live.display().to_string());
                // Spawned by stockctl, execd writes into the stack log: its entry names that file
                // (never read as execd's own — the reason says its lines are there).
                if execd.is_none() {
                    self.execd_log
                        .retarget(&self.root, &live.display().to_string());
                }
                for (market, tail) in &mut self.ai_select_logs {
                    let file = dir.join(format!("ai-select-{market}.log"));
                    tail.retarget(&self.root, &file.display().to_string());
                }
            }
            if let Some(file) = execd {
                self.execd_log
                    .retarget(&self.root, &file.display().to_string());
            }
        }
        self.logs = logs;
    }

    /// Re-reads what changed; `now_us` picks the months of the D1 partitions.
    pub fn poll(&mut self, now_us: i64) {
        self.poll_lake(now_us);
        self.ingest.poll(is_ingest_log, parse_ingest_log);
        self.completeness.poll(is_completeness, parse_completeness);
        self.completeness_us
            .poll(is_completeness, parse_completeness);
        self.symbol_master_daily
            .poll(is_symbol_master_daily, parse_symbol_master_daily);
        self.break_verification
            .poll(is_break_count, parse_break_count);
        self.marker.poll(parse_text);
        self.discord_log.poll();
        if let StackLogs::Read { log, execd } = &self.logs {
            if log.is_some() {
                self.stack_log.poll();
                for tail in self.ai_select_logs.values_mut() {
                    tail.poll();
                }
            }
            if execd.is_some() {
                self.execd_log.poll();
            }
        }
        let latest = self.latest_ingest_names();
        for (market, tail) in &mut self.ingest_tails {
            match latest.get(market) {
                Some(name) => {
                    tail.retarget(&self.root, &format!("{INGEST_LOG_REL}/{name}"));
                    tail.poll();
                }
                None => {
                    tail.retarget(&self.root, INGEST_LOG_REL);
                    tail.tail = Outcome::Missing;
                    tail.meta = None;
                    tail.polled = true;
                }
            }
        }
    }

    fn latest_ingest_names(&self) -> BTreeMap<&'static str, String> {
        let mut latest = BTreeMap::new();
        for name in self.ingest.files.keys() {
            if let Some((market, _)) = ingest_log_key(name) {
                let market: &'static str = if market == "KR" { "KR" } else { "US" };
                // Names sort by date within a market.
                latest.insert(market, name.clone());
            }
        }
        latest
    }

    fn poll_lake(&mut self, now_us: i64) {
        let now = Utc
            .timestamp_micros(now_us)
            .single()
            .unwrap_or_else(|| Utc.timestamp_micros(0).single().expect("epoch"));
        let this_month =
            NaiveDate::from_ymd_opt(now.year(), now.month(), 1).expect("first of month");
        let months = [
            this_month,
            this_month
                .checked_sub_months(Months::new(1))
                .unwrap_or(this_month),
        ];
        let mut seen = Vec::new();
        for (market, id) in MARKETS {
            let mut state = LakeMarket::default();
            for month in months {
                let Some(partition) = d1_partition(id, month) else {
                    continue;
                };
                let dir = match layout::partition_dir(&self.lake_root, BARS_DATASET, &partition) {
                    Ok(dir) => dir,
                    Err(error) => {
                        state.problem = Some(format!("{partition}: {error}"));
                        break;
                    }
                };
                let generation = match layout::read_current(&dir) {
                    Ok(None) => continue,
                    Ok(Some(generation)) => generation,
                    Err(error) => {
                        state.problem = Some(format!("{partition}: CURRENT {error}"));
                        state.partition = Some(partition);
                        break;
                    }
                };
                seen.push(partition.clone());
                let cached = self
                    .lake_cache
                    .get(&partition)
                    .is_some_and(|summary| summary.generation == generation);
                if !cached {
                    match read_committed_bars_within(&self.lake_root, &partition, LAKE_MAX_ROWS) {
                        Ok(Some(bars)) => {
                            self.lake_cache
                                .insert(partition.clone(), summarise(market, &bars));
                        }
                        Ok(None) => {
                            self.lake_cache.remove(&partition);
                            continue;
                        }
                        Err(error) => {
                            self.lake_cache.remove(&partition);
                            state.problem = Some(format!("{partition}: {error}"));
                            state.partition = Some(partition);
                            break;
                        }
                    }
                }
                state.summary = self.lake_cache.get(&partition).cloned();
                state.partition = Some(partition);
                break;
            }
            self.lake.insert(market, state);
        }
        self.lake_cache
            .retain(|partition, _| seen.contains(partition));
    }
}

// ── models ──────────────────────────────────────────────────────────────────

fn lake_block(reader: &SystemReader) -> Value {
    let mut markets = Map::new();
    for (market, _) in MARKETS {
        let state = reader.lake.get(market);
        let value = match state {
            Some(LakeMarket {
                partition,
                summary: Some(summary),
                problem: None,
            }) => {
                let dates: Vec<Value> = summary
                    .dates
                    .iter()
                    .rev()
                    .take(LAKE_DATES)
                    .map(|(date, (rows, instruments))| json!({"date": date, "rows": rows, "instruments": instruments}))
                    .collect();
                let coverage: Vec<Value> = summary
                    .coverage
                    .iter()
                    .rev()
                    .take(LAKE_DATES)
                    .map(|(date, (sources, no_trade, missing))| {
                        json!({
                            "date": date,
                            "sources": sources.iter().map(|(id, scope)| json!({"source_id": id, "scope": scope})).collect::<Vec<_>>(),
                            "no_trade": no_trade,
                            "missing": missing,
                        })
                    })
                    .collect();
                let latest = summary.dates.iter().next_back();
                let mut block = json!({
                    "partition": partition,
                    "status": "OK",
                    "generation": summary.generation,
                    "schema_version": summary.schema_version,
                    "committed_at": at_ns(summary.committed_at_ns),
                    "rows": summary.rows,
                    "quarantined": summary.quarantined,
                    "latest_date": latest.map(|(date, _)| date.clone()),
                    "latest_rows": latest.map(|(_, (rows, _))| *rows),
                    "latest_instruments": latest.map(|(_, (_, instruments))| *instruments),
                    "dates": dates,
                    "coverage": coverage,
                    "coverage_blank_reason": if summary.coverage.is_empty() {
                        Some("이 세대에 수집 표지가 없음 — 이관 세대는 거래 없음과 결손을 구분하지 않음")
                    } else { None },
                    "malformed_lineage": summary.malformed,
                    "blank_reason": if summary.quarantined.is_empty() { None } else {
                        Some(format!("검증을 통과하지 못한 파일 {}개 — 그 행은 빠짐", summary.quarantined.len()))
                    },
                });
                blank::reason_nulls(&mut block, |key| match key {
                    "committed_at" => blank::unjudgeable(
                        "세대 커밋 시각(ns)이 RFC 3339 로 쓸 수 있는 범위 밖",
                        "lake 세대 매니페스트",
                        "범위 밖",
                    ),
                    "latest_date" | "latest_rows" | "latest_instruments" => {
                        blank::not_applicable("이 세대에 날짜별 행이 없음 — 최신 날짜 없음")
                    }
                    _ => blank::unjudgeable(
                        format!("D1 파티션 요약에 {key} 값이 없음"),
                        "lake D1 파티션",
                        "값 없음",
                    ),
                });
                block
            }
            Some(LakeMarket {
                partition,
                problem: Some(problem),
                ..
            }) => json!({"partition": partition, "status": "UNREADABLE", "blank_reason": problem}),
            _ => json!({
                "partition": null, "status": "MISSING",
                "blank_reason": "이번 달·지난달 일봉 저장 기록이 없음",
            }),
        };
        markets.insert(market.to_string(), value);
    }
    json!({
        "root": format!("data/{LAKE_CANONICAL}"),
        "markets": markets,
        "freshness": null,
        "freshness_blank_reason": "D1 신선도는 러너가 거래 세션 시간 예산으로 판정 — 표면은 거래 달력이 없어 판정하지 않음(러너 서비스의 준비 조건을 볼 것)",
    })
}

/// A read ingest log's market block with a reason beside each blank cell the log itself
/// leaves out (`parse_ingest_log`); a log without its done line keeps the row's reason.
fn reason_ingest(mut block: Value) -> Value {
    if !block["blank_reason"].is_null() {
        return block;
    }
    blank::reason_nulls(&mut block, |key| match key {
        "started_at" => blank::unjudgeable(
            "이 로그에 시작 줄(시각)이 없음",
            "일봉 적재 로그",
            "줄 없음",
        ),
        "finished_at" => blank::unjudgeable("끝남 줄에 시각이 없음", "일봉 적재 로그", "시각 없음"),
        "exit" => blank::unjudgeable("끝남 줄에 종료 코드가 없음", "일봉 적재 로그", "코드 없음"),
        "last_line" => blank::not_applicable("로그가 비어 있음 — 마지막 줄 없음"),
        "last_line_at" => {
            blank::unjudgeable("마지막 줄에 시각이 없음", "일봉 적재 로그", "시각 없음")
        }
        "modified_at" => blank::unjudgeable(
            "로그 파일 수정 시각을 읽지 못함",
            "일봉 적재 로그 파일 메타데이터",
            "시각 없음",
        ),
        _ => blank::unjudgeable(
            format!("적재 로그 요약에 {key} 값이 없음"),
            "일봉 적재 로그",
            "값 없음",
        ),
    });
    block
}

fn ingest_block(reader: &SystemReader) -> Value {
    let mut markets = Map::new();
    for (market, _) in MARKETS {
        let mut files: Vec<(&String, &CachedFile<IngestLog>)> = reader
            .ingest
            .files
            .iter()
            .filter(|(name, _)| ingest_log_key(name).is_some_and(|(m, _)| m == market))
            .collect();
        files.sort_by(|a, b| b.0.cmp(a.0));
        let listed: Vec<Value> = files
            .iter()
            .take(INGEST_FILES)
            .map(|(name, file)| {
                json!({
                    "file": name,
                    "date": ingest_log_key(name).map(|(_, date)| date),
                    "bytes": file.meta.map(|m| m.len),
                    "modified_at": at_us(file.modified_us()),
                    "status": file.outcome.status().code(),
                })
            })
            .collect();
        let value = match files.first() {
            None => json!({
                "latest_file": null, "file_date": null, "modified_at": null, "started_at": null,
                "finished_at": null, "exit": null, "results": null, "unfinished": null,
                "last_line": null, "last_line_at": null, "lines": null, "files": listed,
                "blank_reason": if reader.ingest.present {
                    format!("{} 일봉 적재 로그가 아직 없음", if market == "KR" { "국장" } else { "미장" })
                } else {
                    "일봉 적재 로그 폴더가 없음 — 적재가 한 번도 돌지 않았음".to_string()
                },
            }),
            Some((name, file)) => {
                let date = ingest_log_key(name).map(|(_, date)| date);
                match &file.outcome {
                    Outcome::Loaded(log) => reason_ingest(json!({
                        "latest_file": name,
                        "file_date": date,
                        "modified_at": at_us(file.modified_us()),
                        "started_at": at_us(log.last_start_at),
                        "finished_at": at_us(log.last_done.as_ref().and_then(|(at, _, _)| *at)),
                        "exit": log.last_done.as_ref().and_then(|(_, exit, _)| *exit),
                        "results": log.last_done.as_ref().map_or(Value::Null, |(_, _, results)| results.clone()),
                        "unfinished": log.unfinished,
                        "last_line": log.last_line.as_ref().map(|(_, line)| line.clone()),
                        "last_line_at": at_us(log.last_line.as_ref().and_then(|(at, _)| *at)),
                        "lines": log.lines,
                        "files": listed,
                        "blank_reason": if log.last_done.is_none() {
                            Some("이 로그에 끝남 줄이 없음 — 도는 중이거나 중간에 끊김")
                        } else { None },
                    })),
                    other => json!({
                        "latest_file": name, "file_date": date, "modified_at": at_us(file.modified_us()),
                        "started_at": null, "finished_at": null, "exit": null, "results": null,
                        "unfinished": null, "last_line": null, "last_line_at": null, "lines": null,
                        "files": listed,
                        "blank_reason": match other { Outcome::Unreadable(r) => r.clone(), _ => "읽지 못함".to_string() },
                    }),
                }
            }
        };
        markets.insert(market.to_string(), value);
    }
    json!({"dir": INGEST_LOG_REL, "markets": markets})
}

/// Why each blank cell of a collector row ([`collector_block`]) is blank: what the collector's
/// snapshot (`stock_stream::collector`) leaves out outside a session window, and what the
/// supervisor has not seen yet. Without a snapshot the row's own reason covers its cells.
fn reason_collector(row: &mut Value, has_snapshot: bool) {
    if let Some(supervisor) = row.get_mut("supervisor") {
        blank::reason_nulls(supervisor, |key| match key {
            "pid" => blank::not_applicable("감독기가 아직 수집기 프로세스를 띄우지 않음"),
            _ => blank::not_ready("수집기가 아직 스냅샷을 내지 않음", None, None, ""),
        });
    }
    if !has_snapshot {
        return;
    }
    let in_session = !row["session"].is_null();
    blank::reason_nulls(row, |key| match key {
        "session" => blank::not_applicable(
            "지금 서비스하는 세션 창 없음 — 장 시간 밖(다음 창 = next_session)",
        ),
        "next_session" => blank::unjudgeable(
            "세션 계획에 다음 창이 없음 — 달력 판정이 없는 날은 calendar_unknown",
            "수집기 세션 계획(거래일 달력)",
            "다음 창 없음",
        ),
        "overlapping_session" => blank::not_applicable("겹치는 두 번째 세션 창 없음 — 설정 정상"),
        "hot" if in_session => {
            blank::not_ready("이 세션의 HOT 집합이 아직 정해지지 않음", None, None, "")
        }
        "hot" => blank::not_applicable("서비스하는 세션 없음 — HOT 집합 없음"),
        "fault" => blank::not_applicable("수집기 실패 기록 없음"),
        _ => blank::unjudgeable(
            format!("수집기 스냅샷에 {key} 칸 없음 — 이 칸을 싣기 전 빌드"),
            "health/stock-stream.json snapshot",
            "키 없음",
        ),
    });
}

fn collector_block(read: &RuntimeRead) -> Value {
    let mut rows = Vec::new();
    for deployment in &read.deployments {
        let dir = deployment.state_dir.display().to_string();
        for (stem, doc) in &deployment.health.children {
            if stem != "stock-stream" {
                continue;
            }
            rows.push(match doc {
                Doc::Loaded(child, _) => {
                    let snapshot = child.snapshot.as_ref();
                    let get = |key: &str| snapshot.and_then(|s| s.get(key)).cloned().unwrap_or(Value::Null);
                    let meta = &child.supervisor;
                    let mut row = json!({
                        "state_dir": dir,
                        "status": "OK",
                        "supervisor": {
                            "running": meta.running,
                            "pid": meta.pid,
                            "restarts": meta.restarts,
                            "last_snapshot_at": meta.last_snapshot_ns.map_or(Value::Null, at_ns),
                            "health_stale": meta.health_stale,
                        },
                        "lifecycle_state": get("lifecycle_state"),
                        "collector_state": get("collector_state"),
                        "markets": get("markets"),
                        "session": get("session"),
                        "next_session": get("next_session"),
                        "overlapping_session": get("overlapping_session"),
                        "calendar_unknown": get("calendar_unknown"),
                        "demand": get("demand"),
                        "hot": get("hot"),
                        "wire": get("wire"),
                        "rows_committed": get("rows_committed"),
                        "quote_rows_committed": get("quote_rows_committed"),
                        "fault": get("fault"),
                        "blank_reason": if snapshot.is_none() { Some("수집기가 아직 스냅샷을 내지 않음") } else { None },
                    });
                    reason_collector(&mut row, snapshot.is_some());
                    row
                }
                Doc::Missing => json!({"state_dir": dir, "status": "MISSING", "blank_reason": "수집기 상태 문서 없음"}),
                Doc::Unreadable(reason) => json!({"state_dir": dir, "status": "UNREADABLE", "blank_reason": reason}),
            });
        }
    }
    let reason = if !read.config.configured() {
        Some("러너 상태 폴더가 지정되지 않음 — 수집기 문서를 찾을 곳이 없음".to_string())
    } else if rows.is_empty() {
        Some("감독기가 수집기 상태를 게시하지 않음(수집기 미구성 또는 미기동)".to_string())
    } else {
        None
    };
    json!({"rows": rows, "blank_reason": reason})
}

fn authority_block(reader: &SystemReader, read: &RuntimeRead) -> Value {
    let state_root = reader.root.join(AUTHORITY_ROOT_REL);
    let marker = match &reader.marker.outcome {
        Outcome::Loaded(text) => {
            let valid = text.starts_with(MARKER_PREAMBLE);
            let state_directory = text
                .lines()
                .find_map(|line| line.strip_prefix("state_directory="))
                .map(str::to_string);
            let mut marker = json!({"present": true, "valid": valid, "state_directory": state_directory,
                   "blank_reason": if valid { None } else { Some("표지 머리가 형식과 다름 — 러너가 거부함") }});
            blank::reason_nulls(&mut marker, |_| {
                blank::unjudgeable(
                    "표지에 state_directory= 줄이 없음",
                    "Rust 권한 표지 파일",
                    "줄 없음",
                )
            });
            marker
        }
        Outcome::Missing => {
            let absent = blank::not_applicable("Rust 권한 표지 파일 없음 — 판정할 표지 없음");
            json!({"present": false, "valid": null, "valid_blank_reason": absent,
                   "state_directory": null, "state_directory_blank_reason": absent,
                   "blank_reason": null})
        }
        Outcome::Unreadable(reason) => {
            json!({"present": null, "valid": null, "state_directory": null, "blank_reason": reason})
        }
    };
    let mut artifacts = Vec::new();
    let mut unknown = false;
    let mut any = matches!(
        reader.marker.outcome,
        Outcome::Loaded(_) | Outcome::Unreadable(_)
    );
    if matches!(reader.marker.outcome, Outcome::Unreadable(_)) {
        unknown = true;
    }
    for name in ["runtime.sqlite", "execution.sqlite"] {
        let present = match std::fs::symlink_metadata(state_root.join(name)) {
            Ok(_) => Some(true),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Some(false),
            Err(_) => None,
        };
        any |= present == Some(true);
        unknown |= present.is_none();
        artifacts.push(json!({"name": name, "present": present}));
    }
    let fence = if any {
        Value::from("RUST")
    } else if unknown {
        Value::Null
    } else {
        Value::from("PYTHON_LEGACY")
    };
    let supervisors: Vec<Value> = read
        .deployments
        .iter()
        .map(|deployment| {
            let dir = deployment.state_dir.display().to_string();
            match &deployment.health.stockctl {
                Doc::Loaded(doc, raw) => {
                    let mut row = json!({
                        "state_dir": dir,
                        "status": "OK",
                        "legacy_daemon_detected": doc.legacy_daemon_detected,
                        "legacy_autostart_detected": doc.legacy_autostart_detected,
                        "legacy_scan_incomplete": doc.legacy_scan_incomplete,
                        "attestation": attestation_detail(raw),
                        "daemons": raw.pointer("/legacy/daemons").and_then(Value::as_array).map(Vec::len),
                        "candidates": raw.pointer("/legacy/candidates").and_then(Value::as_array).map(Vec::len),
                        "autostart": raw.pointer("/legacy/autostart").and_then(Value::as_array).map(Vec::len),
                        "errors": raw.pointer("/legacy/errors").and_then(Value::as_array).map(Vec::len),
                        "blank_reason": null,
                    });
                    blank::reason_nulls(&mut row, |key| {
                        blank::unjudgeable(
                            format!("감독기 문서에 legacy.{key} 목록이 없음 — 이 칸을 싣기 전 감독기"),
                            "health/stockctl.json legacy",
                            "키 없음",
                        )
                    });
                    row
                }
                Doc::Missing => json!({"state_dir": dir, "status": "MISSING", "blank_reason": "감독기 상태 문서 없음"}),
                Doc::Unreadable(reason) => json!({"state_dir": dir, "status": "UNREADABLE", "blank_reason": reason}),
            }
        })
        .collect();
    json!({
        "root": AUTHORITY_ROOT_REL,
        "rust_marker": marker,
        "sqlite_artifacts": artifacts,
        "fence": fence,
        "fence_basis": "ARTIFACT_PRESENT",
        "fence_blank_reason": if unknown && !any {
            Some(
                "runtime.sqlite·execution.sqlite 존재 확인 실패(메타데이터 읽기 오류) — 전환 여부를 판정하지 못함",
            )
        } else {
            Some("환경 변수로 고른 권한은 다른 프로세스의 것이라 보이지 않음 — 파일 표지만 판정")
        },
        "supervisors": supervisors,
        "supervisors_blank_reason": if read.config.configured() { None } else { Some("러너 상태 폴더가 지정되지 않음") },
    })
}

fn sections_block(importer: &Importer) -> Value {
    let slot = &importer.sources.surface;
    let Some(digest) = slot.outcome.loaded() else {
        let reason = match &slot.outcome {
            Outcome::Unreadable(reason) => reason.clone(),
            _ => "표면 export 가 아직 없음".to_string(),
        };
        return json!({"export_generated_at": null, "rows": null, "counts": null, "blank_reason": reason});
    };
    let index: BTreeMap<String, Value> = digest
        .section("section_health")
        .map(|section| section.fields.clone().into_iter().collect())
        .unwrap_or_default();
    let mut rows: Vec<Value> = Vec::new();
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for (name, health) in &index {
        // A retired section (the KR display scan, the retired Python producers' seeds —
        // `desk_projection::RETIRED`) is no section any more: no row, not counted — whatever
        // health the export still stamps on it.
        if crate::legacy_import::desk_projection::is_retired(name) {
            continue;
        }
        let health_code = health.as_str().map(str::to_string);
        *counts
            .entry(health_code.clone().unwrap_or_else(|| "UNKNOWN".to_string()))
            .or_default() += 1;
        let section = digest.section(name);
        let as_of_raw = section
            .and_then(|s| s.as_of.as_ref())
            .and_then(Value::as_str);
        let as_of = as_of_raw.and_then(parse_iso_text).and_then(rfc3339_micros);
        let mut row = json!({
            "name": name,
            "health": health_code,
            "as_of": as_of,
            "as_of_blank_reason": match (as_of_raw, &as_of) {
                (Some(raw), None) => Some(json!(format!("구획 시각을 읽지 못함 — 원문 「{raw}」"))),
                // A section dated by its own time only says why it has none (`system`:
                // `desk_projection::OWN_TIME_ONLY`).
                (None, _) => Some(
                    section
                        .and_then(|s| s.get("fetched_at_utc_blank_reason"))
                        .filter(|reason| !reason.is_null())
                        .cloned()
                        .unwrap_or_else(|| json!("구획 시각 없음")),
                ),
                _ => None,
            },
            "error_code": section.and_then(|s| s.error_code.clone()),
            "blank_reason": section.and_then(|s| s.blank_reason.clone()),
        });
        let live = health_code.as_deref() == Some("LIVE");
        blank::reason_nulls(&mut row, |key| match key {
            "health" => blank::unjudgeable(
                "export 구획 건강 색인의 값이 문자열이 아님",
                "표면 export section_health",
                "형식 오류",
            ),
            "error_code" if live => blank::not_applicable("구획 정상(LIVE) — 오류 코드 없음"),
            _ => blank::not_applicable(
                "export 가 이 구획에 오류 코드를 싣지 않음 — 상태는 health·blank_reason",
            ),
        });
        rows.push(row);
    }
    // Problems first (anything but LIVE), then LIVE, each by name — the order the page shows.
    rows.sort_by(|a, b| {
        let rank = |row: &Value| match row["health"].as_str() {
            Some("LIVE") => 1,
            _ => 0,
        };
        (rank(a), a["name"].as_str()).cmp(&(rank(b), b["name"].as_str()))
    });
    json!({
        "export_generated_at": digest.generated_at_utc.as_ref().and_then(Value::as_str).and_then(parse_iso_text).and_then(rfc3339_micros),
        "rows": rows,
        "counts": counts,
        "blank_reason": if index.is_empty() { Some("export 에 구획 건강 색인이 없음") } else { None },
    })
}

/// A completeness report with a reason beside each blank cell of its axes
/// (`stockbot/learning/measurement/data_completeness.py` `_section_row`): `reason` is
/// `None` exactly when the axis is `ok`, `fill_rate` when nothing was attempted,
/// `last_seen_at` when nothing was ever filled.
fn reason_completeness(report: &Value) -> Value {
    let mut report = report.clone();
    if let Some(Value::Array(axes)) = report.get_mut("axes") {
        for axis in axes.iter_mut() {
            let status = axis
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("상태 없음")
                .to_string();
            blank::reason_nulls(axis, |key| match key {
                "reason" if status == "ok" => {
                    blank::not_applicable("이 축은 정상(ok) — 결손 사유 없음")
                }
                "fill_rate" => blank::not_applicable("시도 0건 — 채움률 없음"),
                "last_seen_at" => blank::not_ready(
                    "이 축의 값을 아직 한 번도 채우지 못함 — 마지막 관측 없음",
                    None,
                    None,
                    "",
                ),
                _ => blank::unjudgeable(
                    format!("완결성 리포트가 이 축({status})의 {key} 칸을 비워 씀"),
                    "완결성 리포트 axes[]",
                    "값 없음",
                ),
            });
        }
    }
    report
}

fn completeness_block(reader: &SystemReader) -> Value {
    let mut markets = Map::new();
    for (market, _) in MARKETS {
        // Each market from its own folder (module doc), only its own `<M>_` files.
        let (dir, cached) = if market == "US" {
            (COMPLETENESS_US_REL, &reader.completeness_us)
        } else {
            (COMPLETENESS_REL, &reader.completeness)
        };
        let latest = cached
            .files
            .iter()
            .rfind(|(name, _)| completeness_key(name).is_some_and(|(m, _)| m == market));
        let value = match latest {
            None => json!({
                "file": null, "report_date": null, "report": null,
                "status": null,
                "blank_reason": format!("{} 완결성 리포트 산출이 아직 없음", if market == "KR" { "국장" } else { "미장" }),
            }),
            Some((name, file)) => match &file.outcome {
                Outcome::Loaded(report) => json!({
                    "file": name,
                    "report_date": completeness_key(name).map(|(_, date)| date),
                    "report": reason_completeness(report),
                    "status": null,
                    "status_blank_reason": "리포트의 최신 관측 세션과 달력 최신 완료 세션의 대조는 표면에 거래 달력이 없어 하지 않음 — 산출 시각으로 판단",
                    "blank_reason": null,
                }),
                other => json!({
                    "file": name, "report_date": completeness_key(name).map(|(_, date)| date), "report": null,
                    "status": null,
                    "blank_reason": match other { Outcome::Unreadable(r) => r.clone(), _ => "읽지 못함".to_string() },
                }),
            },
        };
        let mut value = value;
        value["dir"] = json!(dir);
        markets.insert(market.to_string(), value);
    }
    json!({"dir": COMPLETENESS_REL, "markets": markets})
}

/// A US symbol-master daily report with a reason beside each blank cell of its events
/// (`stock_migrate::us_daily::Item`): `new_ticker` belongs to `RENAMED` only, `new_venue` to
/// `RENAMED` and `VENUE_MOVED`.
fn reason_master_items(report: &Value) -> Value {
    let mut report = report.clone();
    if let Some(Value::Array(items)) = report.get_mut("items") {
        for item in items.iter_mut() {
            let kind = item
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or("종류 없음")
                .to_string();
            blank::reason_nulls(item, |key| match (key, kind.as_str()) {
                ("new_ticker", "RENAMED") | ("new_venue", "RENAMED" | "VENUE_MOVED") => {
                    blank::unjudgeable(
                        format!("{kind} 사건인데 보고서에 {key} 값이 없음"),
                        "미장 종목 마스터 일일 갱신 보고서 items[]",
                        "값 없음",
                    )
                }
                ("new_ticker", _) => blank::not_applicable(format!(
                    "{kind} 사건 — 새 기호는 기호 변경(RENAMED)에만 있음"
                )),
                ("new_venue", _) => blank::not_applicable(format!(
                    "{kind} 사건 — 새 거래소는 기호 변경(RENAMED)·거래소 이동(VENUE_MOVED)에만 있음"
                )),
                _ => blank::unjudgeable(
                    format!("일일 갱신 보고서 사건({kind})의 {key} 칸이 비어 있음"),
                    "미장 종목 마스터 일일 갱신 보고서 items[]",
                    "값 없음",
                ),
            });
        }
    }
    report
}

/// The newest daily report whole, and the last days' results (newest first).
fn symbol_master_daily_block(reader: &SystemReader) -> Value {
    let files = &reader.symbol_master_daily.files;
    let latest = files
        .iter()
        .next_back()
        .map(|(name, file)| match &file.outcome {
            Outcome::Loaded(report) => {
                json!({"file": name, "report": reason_master_items(report), "blank_reason": null})
            }
            Outcome::Unreadable(reason) => {
                json!({"file": name, "report": null, "blank_reason": reason})
            }
            _ => json!({"file": name, "report": null, "blank_reason": "읽지 못함"}),
        });
    let recent: Vec<Value> = files
        .iter()
        .rev()
        .take(SYMBOL_MASTER_DAILY_RECENT)
        .map(|(name, file)| match &file.outcome {
            Outcome::Loaded(report) => {
                let result = report
                    .get("result")
                    .and_then(Value::as_str)
                    .unwrap_or("결과 없음")
                    .to_string();
                let mut row = json!({
                    "date": report.get("date"),
                    "result": report.get("result"),
                    "events": report.pointer("/counts/events"),
                    "generation": report.get("generation"),
                });
                let cause = report
                    .get("cause")
                    .and_then(Value::as_str)
                    .unwrap_or("사유 칸 없음")
                    .to_string();
                blank::reason_nulls(&mut row, |key| match key {
                    "generation" if result != "APPLIED" => blank::not_applicable(format!(
                        "{result} — 마스터에 적용하지 않아 판본(generation) 없음"
                    )),
                    "events" if result == "SKIPPED_UNJUDGEABLE" => blank::not_applicable(format!(
                        "{result}({cause}) — 판정하지 못하고 건너뛴 날이라 사건 수 없음"
                    )),
                    _ => blank::unjudgeable(
                        format!("일일 갱신 보고서에 {key} 칸이 없음"),
                        "미장 종목 마스터 일일 갱신 보고서",
                        "값 없음",
                    ),
                });
                row
            }
            other => {
                let mut row = json!({"date": name.strip_suffix(".json"), "result": null, "events": null, "generation": null});
                let why = match other {
                    Outcome::Unreadable(reason) => blank::error(
                        "일일 갱신 보고서를 읽지 못함",
                        "미장 종목 마스터 일일 갱신 보고서",
                        reason,
                        None,
                    ),
                    _ => blank::unjudgeable(
                        "일일 갱신 보고서가 목록에는 있으나 읽을 때 없음",
                        "미장 종목 마스터 일일 갱신 보고서",
                        "파일 없음",
                    ),
                };
                blank::reason_nulls(&mut row, |_| why.clone());
                row
            }
        })
        .collect();
    json!({
        "dir": SYMBOL_MASTER_DAILY_REL,
        "latest": latest,
        "recent": recent,
        "blank_reason": if files.is_empty() { Some("미장 종목 마스터 일일 갱신 보고서가 아직 없음") } else { None },
    })
}

/// Each market's latest verification-queue count (module doc, "break verification") —
/// `ui.data_health.v1` `break_verification`.
pub fn break_verification(reader: &SystemReader) -> Value {
    let mut markets = Map::new();
    for (name, file) in &reader.break_verification.files {
        let Some(market) = break_count_market(name) else {
            continue;
        };
        let value = match &file.outcome {
            Outcome::Loaded(count) => {
                let mut value = count.clone();
                value["file"] = json!(name);
                value["blank_reason"] = Value::Null;
                // `stock-analysis pending-breaks` writes `since` / `allow_file` as given.
                blank::reason_nulls(&mut value, |key| match key {
                    "queue_since" => blank::not_applicable(
                        "검증 대기 작업이 --since 없이 실행 — 대기열 시작 세션 제한 없음(전 세션)",
                    ),
                    "queue_universe" => blank::not_applicable(
                        "검증 대기 작업이 --allow-file 없이 실행 — 대기열 종목 제한 없음",
                    ),
                    _ => blank::unjudgeable(
                        format!("검증 대기 집계 파일에 {key} 값이 없음 — 이 칸을 쓰기 전 작업 판"),
                        "break_verification <시장>.pending.count.json",
                        "값 없음",
                    ),
                });
                value
            }
            Outcome::Unreadable(reason) => {
                json!({"file": name, "market": market, "blank_reason": reason})
            }
            _ => json!({"file": name, "market": market, "blank_reason": "읽지 못함"}),
        };
        markets.insert(market.to_string(), value);
    }
    json!({
        "dir": BREAK_VERIFICATION_REL,
        "blank_reason": if markets.is_empty() {
            Some("검증 대기 집계가 아직 없음 — 매일 22:30 미장 검증 대기 작업이 쓴다")
        } else {
            None
        },
        "markets": markets,
    })
}

/// The same counts, per market, as the briefing's data-state line carries them
/// (`ui.briefing.v1` `header.break_verification`): the queue (`queue_pending` in
/// `queue_universe`), every lane (`all_pending`) and the job's `as_of` — the flags and
/// verdicts stay on the system page.
pub fn break_verification_brief(reader: &SystemReader) -> Value {
    let full = break_verification(reader);
    let mut markets = Map::new();
    if let Some(all) = full["markets"].as_object() {
        for (market, count) in all {
            let pick = |key: &str| count.get(key).cloned().unwrap_or(Value::Null);
            markets.insert(
                market.clone(),
                json!({
                    "as_of": pick("as_of"),
                    "queue_pending": pick("queue_pending"),
                    "queue_universe": pick("queue_universe"),
                    "all_pending": pick("all_pending"),
                    "blank_reason": pick("blank_reason"),
                }),
            );
        }
    }
    json!({"markets": markets, "blank_reason": full["blank_reason"]})
}

// ── batch jobs' last runs (FIX-1025 E14) ────────────────────────────────────

/// What a `job_run.v1` record is missing or gets wrong: the Korean sentence the page shows and
/// the producer's own words (the parse error, the value it read) for the record's `error`.
type JobFault = (&'static str, String);

fn job_instant(o: &Map<String, Value>, key: &str) -> Result<Option<i64>, ()> {
    match o.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => match fromisoformat_utc(text) {
            Some((us, true)) => Ok(Some(us)),
            _ => Err(()),
        },
        Some(_) => Err(()),
    }
}

fn job_text<'a>(o: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    o.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
}

/// One `job_run.v1` record, checked whole; the served row's fields beside `file` / `state_dir`.
fn parse_job_run(bytes: &[u8]) -> Result<Map<String, Value>, JobFault> {
    let body: Value = serde_json::from_slice(bytes)
        .map_err(|error| ("작업 기록을 읽지 못함 — 글 형식이 깨짐", error.to_string()))?;
    let Some(o) = body.as_object() else {
        return Err((
            "작업 기록을 읽지 못함 — 기록 한 건의 모양이 아님",
            body.to_string(),
        ));
    };
    let schema = o.get("schema_version").cloned().unwrap_or(Value::Null);
    if schema.as_str() != Some(JOB_RUN) {
        return Err((
            "작업 기록의 판이 데스크가 읽는 판과 다름",
            format!("schema_version={schema}"),
        ));
    }
    let task = job_text(o, "task").ok_or(("작업 기록에 작업 이름이 없음", String::new()))?;
    let label = job_text(o, "label").ok_or(("작업 기록에 화면 이름이 없음", String::new()))?;
    let started = job_instant(o, "started_at").ok().flatten().ok_or((
        "작업 기록의 시작 시각이 없거나 시간대가 없음",
        format!("started_at={}", o.get("started_at").unwrap_or(&Value::Null)),
    ))?;
    let finished = job_instant(o, "finished_at").map_err(|()| {
        (
            "작업 기록의 끝난 시각을 읽지 못함 — 시간대가 없거나 시각이 아님",
            format!(
                "finished_at={}",
                o.get("finished_at").unwrap_or(&Value::Null)
            ),
        )
    })?;
    let exit_code = match o.get("exit_code") {
        None | Some(Value::Null) => None,
        Some(value) => Some(value.as_i64().ok_or((
            "작업 기록의 종료 코드가 정수가 아님",
            format!("exit_code={value}"),
        ))?),
    };
    if finished.is_some() != exit_code.is_some() {
        return Err((
            "작업 기록의 끝난 시각과 종료 코드 중 하나만 있음",
            format!("finished_at={finished:?} exit_code={exit_code:?}"),
        ));
    }
    if finished.is_some_and(|end| end < started) {
        return Err(("작업 기록의 끝난 시각이 시작 시각보다 앞섬", String::new()));
    }
    let state = match exit_code {
        None => "RUNNING",
        Some(0) => "SUCCEEDED",
        Some(_) => "FAILED",
    };
    let mut row = Map::new();
    row.insert("status".into(), json!("OK"));
    row.insert("task".into(), json!(task));
    row.insert("label".into(), json!(label));
    row.insert("state".into(), json!(state));
    row.insert("started_at".into(), at_us(Some(started)));
    row.insert("finished_at".into(), at_us(finished));
    row.insert("exit_code".into(), json!(exit_code));
    if finished.is_none() {
        let why =
            "아직 끝난 기록 없음 — 시작 뒤 작업 래퍼가 끝을 쓰지 않음(실행 중이거나 도중에 죽음)";
        row.insert("finished_at_blank_reason".into(), json!(why));
        row.insert("exit_code_blank_reason".into(), json!(why));
    }
    row.insert("blank_reason".into(), Value::Null);
    Ok(row)
}

fn is_job_run(name: &str) -> bool {
    name.ends_with(".json") && !name.starts_with('.')
}

/// One record's row, as [`parse_job_run`] reads it or as its fault says.
fn job_row(file: &Path, len: u64) -> Map<String, Value> {
    let read = if len > JOB_FILE_MAX_BYTES {
        Err((
            "작업 기록이 너무 큼 — 기록 한 건이 아님",
            format!("{len} bytes"),
        ))
    } else {
        std::fs::read(file).map_err(|error| {
            if is_contention(&error) {
                (
                    "작업 기록이 쓰는 중이라 이번에 읽지 못함 — 다음 갱신에 다시 읽음",
                    error.to_string(),
                )
            } else {
                ("작업 기록 파일을 열지 못함", error.to_string())
            }
        })
    };
    match read.and_then(|bytes| parse_job_run(&bytes)) {
        Ok(row) => row,
        Err((text, error)) => {
            let mut row = Map::new();
            row.insert("status".into(), json!("UNREADABLE"));
            for key in [
                "task",
                "label",
                "state",
                "started_at",
                "finished_at",
                "exit_code",
            ] {
                row.insert(key.into(), Value::Null);
            }
            row.insert("blank_reason".into(), json!(text));
            row.insert("error".into(), json!(error));
            row
        }
    }
}

/// One kept record: its size and modified time when read, and its row.
#[derive(Debug)]
struct KeptJob {
    len: u64,
    modified: Option<SystemTime>,
    row: Value,
}

/// One state directory's kept `health/jobs`.
#[derive(Debug, Default)]
struct KeptDir {
    /// The directory's modified time at the last listing (`None` = never listed or unreadable).
    modified: Option<SystemTime>,
    /// When it was last listed.
    listed: Option<Instant>,
    source: Option<SourceFile>,
    files: BTreeMap<String, KeptJob>,
}

/// The batch jobs' records kept between builds (`ui.data_health.v1` is built every importer
/// tick): a directory whose modified time did not move since its last listing is not listed
/// again — the wrapper replaces a record by a rename, which moves it — and a record whose size
/// and modified time did not move is not read again. Everything is checked again every
/// [`JOBS_RESCAN_US`].
#[derive(Debug, Default)]
pub struct JobsCache {
    dirs: Mutex<BTreeMap<PathBuf, KeptDir>>,
}

impl JobsCache {
    /// The block over `state_dirs`, re-reading only what moved.
    pub fn block(&self, state_dirs: &[PathBuf]) -> (Value, Vec<SourceFile>) {
        let mut kept = self.dirs.lock().unwrap_or_else(PoisonError::into_inner);
        kept.retain(|dir, _| state_dirs.contains(dir));
        let mut dirs = Vec::new();
        let mut rows = Vec::new();
        let mut files = Vec::new();
        for state_dir in state_dirs {
            let entry = kept.entry(state_dir.clone()).or_default();
            job_dir(state_dir, entry);
            let file = entry.source.clone().expect("job_dir sets the source");
            dirs.push(json!({
                "state_dir": state_dir.display().to_string(),
                "status": file.status.code(),
                "blank_reason": file.blank_reason,
            }));
            rows.extend(entry.files.values().map(|job| job.row.clone()));
            files.push(file);
        }
        let blank_reason = if state_dirs.is_empty() {
            Some("러너 상태 폴더가 지정되지 않음 — 배치 작업 기록을 찾을 곳이 없음".to_string())
        } else if rows.is_empty() {
            files
                .iter()
                .filter_map(|file| file.blank_reason.clone())
                .reduce(|a, b| if a == b { a } else { format!("{a} · {b}") })
        } else {
            None
        };
        (
            json!({"dirs": dirs, "rows": rows, "blank_reason": blank_reason}),
            files,
        )
    }
}

/// Refreshes one state directory's kept `health/jobs`: the directory's own state and its
/// records' rows.
fn job_dir(state_dir: &Path, kept: &mut KeptDir) {
    let dir = crate::supervisor::health::directory(state_dir).join("jobs");
    let path = dir.display().to_string();
    let source = |status: SourceStatus, reason: Option<&str>| SourceFile {
        name: "job_runs",
        path: path.clone(),
        mtime: None,
        status,
        blank_reason: reason.map(str::to_string),
    };
    let modified = std::fs::metadata(&dir)
        .and_then(|meta| meta.modified())
        .ok();
    let fresh = kept
        .listed
        .is_some_and(|at| at.elapsed().as_micros() < u128::from(JOBS_RESCAN_US));
    if fresh && modified.is_some() && modified == kept.modified && kept.source.is_some() {
        return;
    }
    let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(error) => {
            let (status, why) = if error.kind() == std::io::ErrorKind::NotFound {
                (
                    SourceStatus::Missing,
                    "배치 작업 기록 폴더 없음 — 작업 래퍼가 아직 실행 기록을 쓰지 않음",
                )
            } else if is_contention(&error) {
                (
                    SourceStatus::Unreadable,
                    "배치 작업 기록 폴더가 잠겨 이번에 읽지 못함 — 다음 갱신에 다시 읽음",
                )
            } else {
                (
                    SourceStatus::Unreadable,
                    "배치 작업 기록 폴더를 열지 못함 — 권한 또는 경로 문제",
                )
            };
            kept.modified = None;
            kept.listed = None;
            kept.files.clear();
            kept.source = Some(source(status, Some(why)));
            return;
        }
    };
    let mut names: Vec<String> = entries
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| is_job_run(name))
        .collect();
    names.sort();
    names.truncate(JOBS_MAX);
    kept.files.retain(|name, _| names.contains(name));
    let mut contended = false;
    for name in names {
        let file = dir.join(&name);
        let meta = std::fs::metadata(&file).ok();
        let len = meta.as_ref().map_or(0, std::fs::Metadata::len);
        let file_modified = meta.as_ref().and_then(|meta| meta.modified().ok());
        if kept.files.get(&name).is_some_and(|job| {
            job.len == len && job.modified == file_modified && file_modified.is_some()
        }) {
            continue;
        }
        // No metadata = the read below fails too and says the file could not be opened.
        let mut row = job_row(&file, len);
        let unreadable = row.get("status").and_then(Value::as_str) == Some("UNREADABLE");
        contended |= unreadable;
        row.insert("file".into(), json!(name));
        row.insert("state_dir".into(), json!(state_dir.display().to_string()));
        kept.files.insert(
            name,
            KeptJob {
                len,
                // A record that could not be read is read again at the next build.
                modified: if unreadable { None } else { file_modified },
                row: Value::Object(row),
            },
        );
    }
    // A listing that met a record mid-write is listed again at the next build.
    kept.modified = if contended { None } else { modified };
    kept.listed = Some(Instant::now());
    let reason = kept
        .files
        .is_empty()
        .then_some("배치 작업 기록 폴더는 있으나 실행 기록 파일이 없음");
    kept.source = Some(source(SourceStatus::Ok, reason));
}

/// The batch jobs' last runs across the deployments (`<state-dir>/health/jobs/<task>.json`,
/// `job_run.v1`): each record as the task wrapper wrote it, plus whether each directory was
/// found — read whole, nothing kept (the desk builds through [`JobsCache`]).
pub fn jobs_block(state_dirs: &[PathBuf]) -> (Value, Vec<SourceFile>) {
    JobsCache::default().block(state_dirs)
}

/// `ui.data_health.v1`.
pub fn data_health(reader: &SystemReader, importer: &Importer, read: &RuntimeRead) -> ModelOutput {
    let junk = super::runtime::alert_feed::junk_health_block(
        &read.config,
        read.now_us.saturating_mul(1_000),
    );
    data_health_with(reader, importer, read, junk)
}

/// [`data_health`] with the runner's junk-filter census (`junk_filter`) already computed — the
/// importer tick keeps it while the runner's stores did not move (`materializer` "# Change
/// gate").
pub fn data_health_with(
    reader: &SystemReader,
    importer: &Importer,
    read: &RuntimeRead,
    junk: Value,
) -> ModelOutput {
    let mut files = vec![
        SourceFile {
            name: "lake_d1",
            path: format!("data/{LAKE_CANONICAL}/{BARS_DATASET}"),
            mtime: None,
            status: if reader.lake.values().any(|m| m.problem.is_some()) {
                SourceStatus::Unreadable
            } else if reader.lake.values().all(|m| m.summary.is_none()) {
                SourceStatus::Missing
            } else {
                SourceStatus::Ok
            },
            blank_reason: reader
                .lake
                .values()
                .filter_map(|m| m.problem.clone())
                .reduce(|a, b| format!("{a} · {b}")),
        },
        reader
            .ingest
            .source_file("ingest_daily_logs", "일봉 적재 로그 폴더 없음"),
        reader
            .completeness
            .source_file("data_completeness", "국장 완결성 리포트 폴더 없음"),
        reader
            .completeness_us
            .source_file("data_completeness_us", "미장 완결성 리포트 폴더 없음"),
        reader.symbol_master_daily.source_file(
            "symbol_master_us_daily",
            "미장 종목 마스터 일일 보고서 폴더 없음",
        ),
        reader
            .break_verification
            .source_file("break_verification", "검증 대기 집계 폴더 없음"),
        reader
            .marker
            .source_file("rust_authority_marker", "Rust 권한 표지 없음 — 전환 전"),
    ];
    files.extend(
        read.files().into_iter().filter(|file| {
            file.name == "health_stockctl" || file.path.ends_with("stock-stream.json")
        }),
    );
    let (jobs, job_files) = reader.jobs.block(&read.config.state_dirs);
    files.extend(job_files);
    // FIX-1025 gaps sweep: notes about what the board does not judge are not gaps.
    let gaps: Vec<Value> = Vec::new();
    let data = json!({
        "lake": lake_block(reader),
        "ingest": ingest_block(reader),
        "collector": collector_block(read),
        "authority": authority_block(reader, read),
        "sections": sections_block(importer),
        "completeness": completeness_block(reader),
        "symbol_master_daily": symbol_master_daily_block(reader),
        "break_verification": break_verification(reader),
        "jobs": jobs,
        // The runner's junk-filter census (G2 strategy audit M11, `JUNK_HEALTH`): a warning when
        // half the verdicts judged no rule — the alert centre's `junk_filter` line reads the same.
        "junk_filter": junk,
        "gaps": gaps,
    });
    ModelOutput {
        data,
        files,
        volatile: &[],
    }
}

/// `ui.log_tail.v1`.
pub fn log_tail(reader: &SystemReader) -> ModelOutput {
    let mut logs = vec![
        reader
            .discord_log
            .to_value("디스코드 표면", "디스코드 로그 없음"),
    ];
    let mut files = vec![
        reader
            .discord_log
            .source_file("discord_bot_log", "디스코드 로그 없음"),
    ];
    for (market, tail) in &reader.ingest_tails {
        let word = if *market == "KR" { "국장" } else { "미장" };
        logs.push(tail.to_value(
            &format!("{word} 일봉 적재(최근 실행일)"),
            &format!("{word} 일봉 적재 로그 없음"),
        ));
        files.push(tail.source_file(
            if *market == "KR" {
                "ingest_daily_kr_log"
            } else {
                "ingest_daily_us_log"
            },
            "일봉 적재 로그 없음",
        ));
    }
    // The stack's own logs (`StackLogs`, from the deployment's stockctl.toml).
    let stack_missing = reader
        .logs
        .missing("러너 로그 파일 없음 — 러너가 이 설정으로 아직 기동하지 않음");
    logs.push(reader.stack_log.to_value("러너(스택)", &stack_missing));
    files.push(
        reader
            .stack_log
            .source_file("runner_stack_log", &stack_missing),
    );
    let execd_missing = reader.logs.execd_missing();
    logs.push(reader.execd_log.to_value("집행기", &execd_missing));
    files.push(reader.execd_log.source_file("execd_log", &execd_missing));
    for (market, tail) in &reader.ai_select_logs {
        let word = if *market == "KR" { "국장" } else { "미장" };
        let missing = reader.logs.missing(&format!(
            "{word} AI 선정 로그 없음 — AI 선정이 아직 돌지 않음"
        ));
        logs.push(tail.to_value(&format!("{word} AI 선정"), &missing));
        files.push(tail.source_file(
            if *market == "KR" {
                "ai_select_kr_log"
            } else {
                "ai_select_us_log"
            },
            &missing,
        ));
    }
    let data = json!({
        "logs": logs,
        "line_cap": TAIL_LINES,
        // A busy log's (the stack's, execd's own) lines are cut at this many characters.
        "long_line_cap": STACK_LINE_CHARS,
        "masking": "비밀 이름 뒤의 값(6자 이상)은 *** 로 가림",
        "gaps": [],
    });
    ModelOutput {
        data,
        files,
        volatile: &[],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_are_masked_like_the_legacy_reader() {
        assert_eq!(redact("appkey=ABCDEFG123 next"), "appkey=*** next");
        assert_eq!(redact("\"token\": \"abcdefgh\""), "\"token\": \"***\"");
        assert_eq!(redact("Authorization : Bearer"), "Authorization : ***");
        assert_eq!(redact("token=abc"), "token=abc", "shorter than six stays");
        assert_eq!(
            redact("tokens=abcdefgh"),
            "tokens=abcdefgh",
            "not the word token"
        );
        assert_eq!(
            redact("my_secret=abcdefgh"),
            "my_secret=abcdefgh",
            "no word boundary"
        );
        assert_eq!(redact("price=123456 qty=10"), "price=123456 qty=10");
        assert_eq!(
            redact("가격 password=hunter22,다음"),
            "가격 password=***,다음"
        );
    }

    /// The logs page's stack logs (11-02): located by the deployment's stockctl.toml, the stack
    /// log's long lines cut with what was cut (masked first), execd stated as part of the stack
    /// log when stockctl spawns it, an AI selection that has not run said so — and without a
    /// config every one says its location is not known.
    #[test]
    fn the_stack_logs_come_from_the_deployment_config() {
        let root = std::env::temp_dir().join(format!("p2-stack-logs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join("logs");
        std::fs::create_dir_all(&dir).unwrap();
        let total = STACK_LINE_CHARS + 500;
        let long = "x".repeat(total);
        std::fs::write(
            dir.join("stack.log"),
            format!("{long}\n2026-11-02 INFO execd appkey=ABCDEFGH ready\n"),
        )
        .unwrap();
        std::fs::write(dir.join("ai-select-KR.log"), "{\"event\":\"DONE\"}\n").unwrap();
        let find = |data: &Value, id: &str| -> Value {
            data["logs"]
                .as_array()
                .unwrap()
                .iter()
                .find(|log| log["id"] == id)
                .cloned()
                .unwrap()
        };
        let mut reader = SystemReader::new(&root);
        let unset = log_tail(&reader);
        for id in ["runner_stack", "execd", "ai_select_kr", "ai_select_us"] {
            let log = find(&unset.data, id);
            assert_eq!(log["status"], "MISSING", "{log}");
            assert!(
                log["blank_reason"]
                    .as_str()
                    .unwrap()
                    .contains("배포 설정 없이"),
                "{log}"
            );
        }
        reader.set_stack_logs(StackLogs::Read {
            log: Some((dir.clone(), "stack".to_string())),
            execd: None,
        });
        reader.poll(0);
        let out = log_tail(&reader);
        let stack = find(&out.data, "runner_stack");
        assert_eq!(stack["status"], "OK", "{stack}");
        let lines = stack["lines"].as_array().unwrap();
        assert_eq!(lines.len(), 2);
        assert!(
            lines[0]
                .as_str()
                .unwrap()
                .ends_with(&format!("(한 줄 {total}자 중 앞 {STACK_LINE_CHARS}자)")),
            "{}",
            lines[0]
        );
        assert_eq!(lines[1], "2026-11-02 INFO execd appkey=*** ready");
        assert_eq!(find(&out.data, "ai_select_kr")["status"], "OK");
        let us = find(&out.data, "ai_select_us");
        assert_eq!(us["status"], "MISSING");
        assert!(
            us["blank_reason"]
                .as_str()
                .unwrap()
                .contains("AI 선정이 아직 돌지 않음")
        );
        let execd = find(&out.data, "execd");
        assert_eq!(execd["status"], "MISSING");
        assert_eq!(execd["path"], stack["path"]);
        assert!(
            execd["blank_reason"]
                .as_str()
                .unwrap()
                .contains("러너(스택) 로그에 함께 실림"),
            "{execd}"
        );
        assert_eq!(out.data["long_line_cap"], STACK_LINE_CHARS);
        assert!(blank::reasonless_nulls(&out.data).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_ingest_log_names_its_last_run() {
        let text = "2026-09-25T07:00:00Z [ingest_daily] start market=KR lake=x catch_up=False\n\
                    2026-09-25T07:00:05Z [ingest_daily] 2026-09-24 bars exit=0\n\
                    2026-09-25T07:00:09Z [ingest_daily] done market=KR exit=0 results={\"2026-09-24\": 0}\n\
                    2026-09-25T08:00:00Z [ingest_daily] start market=KR lake=x catch_up=False\n";
        let log = parse_ingest_log(text.as_bytes()).unwrap();
        assert_eq!(log.lines, 4);
        assert!(log.unfinished, "a start with no done after it");
        let (_, exit, results) = log.last_done.unwrap();
        assert_eq!(exit, Some(0));
        assert_eq!(results, json!({"2026-09-24": 0}));
        assert_eq!(
            ingest_log_key("US-2026-09-25.log"),
            Some(("US", "2026-09-25"))
        );
        assert_eq!(ingest_log_key("XX-2026-09-25.log"), None);
    }

    fn job(extra: Value) -> Result<Map<String, Value>, JobFault> {
        let mut body = json!({
            "schema_version": JOB_RUN, "task": "STOCK Data desk_collect", "label": "데스크 자료 수집",
            "started_at": "2026-10-25T07:00:00+09:00",
            "finished_at": "2026-10-25T07:03:12+09:00", "exit_code": 0,
        });
        for (key, value) in extra.as_object().unwrap() {
            body[key] = value.clone();
        }
        parse_job_run(body.to_string().as_bytes())
    }

    #[test]
    fn a_job_record_is_read_as_the_wrapper_wrote_it() {
        let done = job(json!({})).unwrap();
        assert_eq!(done["state"], "SUCCEEDED");
        assert_eq!(done["started_at"], "2026-10-24T22:00:00.000000Z");
        assert_eq!(done["exit_code"], 0);
        assert_eq!(job(json!({"exit_code": 2})).unwrap()["state"], "FAILED");
        let running = job(json!({"finished_at": null, "exit_code": null})).unwrap();
        assert_eq!(running["state"], "RUNNING");
        assert!(running["finished_at"].is_null());
        assert!(running["finished_at_blank_reason"].is_string());
        assert!(blank::reasonless_nulls(&Value::Object(running)).is_empty());
    }

    #[test]
    fn a_broken_job_record_says_what_is_wrong_in_korean() {
        for (extra, words) in [
            (json!({"schema_version": "job_run.v0"}), "판이"),
            (json!({"label": ""}), "화면 이름"),
            (json!({"task": null}), "작업 이름"),
            (json!({"started_at": "2026-10-25T07:00:00"}), "시간대"),
            (json!({"exit_code": null}), "하나만"),
            (json!({"exit_code": "0"}), "정수"),
            (json!({"finished_at": "2026-10-25T06:00:00+09:00"}), "앞섬"),
        ] {
            let (text, _) = job(extra.clone()).unwrap_err();
            assert!(text.contains(words), "{extra}: {text}");
            assert!(
                !text.contains("job_run") && !text.contains("exit_code"),
                "{text}"
            );
        }
        assert!(parse_job_run(b"{not json").unwrap_err().0.contains("깨짐"));
    }

    #[test]
    fn job_directories_tell_absent_empty_and_broken_apart() {
        let root = std::env::temp_dir().join(format!("f25-jobs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (absent, rows) = jobs_block(std::slice::from_ref(&root));
        assert_eq!(absent["dirs"][0]["status"], "MISSING");
        assert!(
            absent["blank_reason"]
                .as_str()
                .unwrap()
                .contains("폴더 없음")
        );
        assert!(rows[0].blank_reason.is_some());
        let jobs = root.join("health").join("jobs");
        std::fs::create_dir_all(&jobs).unwrap();
        let (empty, _) = jobs_block(std::slice::from_ref(&root));
        assert_eq!(empty["dirs"][0]["status"], "OK");
        assert!(
            empty["blank_reason"]
                .as_str()
                .unwrap()
                .contains("파일이 없음")
        );
        std::fs::write(jobs.join("a.json"), b"{").unwrap();
        std::fs::write(jobs.join(".b.json.tmp"), b"{").unwrap();
        let (broken, _) = jobs_block(std::slice::from_ref(&root));
        let rows = broken["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 1, "temp files are not records");
        assert_eq!(rows[0]["status"], "UNREADABLE");
        assert!(rows[0]["error"].is_string());
        assert!(broken["blank_reason"].is_null());
        assert!(blank::reasonless_nulls(&broken).is_empty(), "{broken}");
        let (none, files) = jobs_block(&[]);
        assert!(none["blank_reason"].as_str().unwrap().contains("상태 폴더"));
        assert!(files.is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn kept_job_records_follow_the_wrappers_renames() {
        let root = std::env::temp_dir().join(format!("f25-jobs-kept-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let jobs = root.join("health").join("jobs");
        std::fs::create_dir_all(&jobs).unwrap();
        let record = |exit: Value| {
            json!({"schema_version": JOB_RUN, "task": "open_data.us_av_est",
                "label": "공개 자료 수집 · 미장 애널리스트 추정치",
                "started_at": "2026-10-25T07:00:00+09:00",
                "finished_at": if exit.is_null() { Value::Null } else { json!("2026-10-25T07:01:00+09:00") },
                "exit_code": exit})
            .to_string()
        };
        let replace = |body: String| {
            let tmp = jobs.join(".open_data.us_av_est.json.1.tmp");
            std::fs::write(&tmp, body).unwrap();
            std::fs::rename(&tmp, jobs.join("open_data.us_av_est.json")).unwrap();
        };
        let cache = JobsCache::default();
        replace(record(Value::Null));
        let (started, _) = cache.block(std::slice::from_ref(&root));
        assert_eq!(started["rows"][0]["state"], "RUNNING");
        let (again, _) = cache.block(std::slice::from_ref(&root));
        assert_eq!(again, started, "nothing moved: the kept rows");
        // The end record (the file's modified time may land on the same instant as the start's on
        // a coarse clock: the size differs, so it is read again either way).
        replace(record(json!(3)));
        let (ended, _) = cache.block(std::slice::from_ref(&root));
        assert_eq!(ended["rows"][0]["state"], "FAILED");
        assert_eq!(ended["rows"][0]["exit_code"], 3);
        std::fs::remove_file(jobs.join("open_data.us_av_est.json")).unwrap();
        let (gone, _) = cache.block(std::slice::from_ref(&root));
        assert!(gone["rows"].as_array().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }
}
