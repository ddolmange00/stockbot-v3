//! The report queue (`report_requests.v2`, `plan/impl/COMPANY-REPORT.md` §5, FIX-1025 E15): one
//! SQLite file (WAL) between the keyless desk and the report worker.
//!
//! Two kinds of request ([`Kind`]): a company report (`COMPANY_REPORT`) and an entry opinion
//! (`ENTRY_OPINION` — "지금 들어갈지·왜·조심할 점", pressed on the desk only). The desk inserts
//! `QUEUED` rows ([`enqueue`]) and reads ([`latest`]); the worker moves a row through
//! `BUNDLING → WRITING → CHECKING → REWRITING → DONE | FAILED` ([`next`], [`advance`],
//! [`finish`]), records every engine call ([`record_usage`] — the budget is their sum per request,
//! [`spent_by_request`], and per KST month, [`spent_in_month`]), keeps the opinions it wrote
//! ([`put_opinion`], [`latest_opinion`]) and its one `worker` row ([`heartbeat`]: last check,
//! engine status, the request in progress, its RSS, the caps and price revision it runs with). One
//! active request per instrument and kind (a partial unique index); a request not finished within
//! [`WINDOW_HOURS`] is `EXPIRED`. Times are UTC microseconds.
//!
//! A `report_requests.v1` file (no kind, a daily cap) is moved to v2 in place the first time it
//! is opened ([`open_path`]): its rows are company reports.

use std::path::Path;
use std::time::Duration;

use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior, params};

/// The queue file below the repository root.
pub const DB_FILE: &str = "data/state/report_requests.sqlite";
/// The queue's schema.
pub const SCHEMA: &str = "report_requests.v2";
/// The schema before the entry opinion (moved to [`SCHEMA`] on open).
pub const SCHEMA_V1: &str = "report_requests.v1";
/// The schema text (the desk and the worker open the same file with it).
pub const DDL: &str = "\
CREATE TABLE IF NOT EXISTS meta (
  key TEXT PRIMARY KEY,
  value TEXT NOT NULL
) STRICT;
CREATE TABLE IF NOT EXISTS requests (
  request_id TEXT PRIMARY KEY,
  kind TEXT NOT NULL DEFAULT 'COMPANY_REPORT' CHECK (kind IN ('COMPANY_REPORT', 'ENTRY_OPINION')),
  market TEXT NOT NULL CHECK (market IN ('KR', 'US')),
  symbol TEXT NOT NULL,
  state TEXT NOT NULL CHECK (state IN ('QUEUED', 'BUNDLING', 'WRITING', 'CHECKING', 'REWRITING', 'DONE', 'FAILED', 'EXPIRED')),
  requested_at_us INTEGER NOT NULL,
  started_at_us INTEGER,
  stage_at_us INTEGER,
  completed_at_us INTEGER,
  report_id TEXT,
  reused INTEGER NOT NULL DEFAULT 0 CHECK (reused IN (0, 1)),
  failure_code TEXT,
  failure_detail TEXT
) STRICT;
CREATE INDEX IF NOT EXISTS requests_by_instrument ON requests (market, symbol, requested_at_us);
CREATE INDEX IF NOT EXISTS requests_waiting ON requests (requested_at_us) WHERE state = 'QUEUED';
CREATE UNIQUE INDEX IF NOT EXISTS requests_one_active_kind ON requests (market, symbol, kind) WHERE state IN ('QUEUED', 'BUNDLING', 'WRITING', 'CHECKING', 'REWRITING');
CREATE TABLE IF NOT EXISTS usage (
  call_id TEXT PRIMARY KEY,
  request_id TEXT NOT NULL,
  day_kst TEXT NOT NULL,
  at_us INTEGER NOT NULL,
  model TEXT NOT NULL,
  purpose TEXT NOT NULL CHECK (purpose IN ('WRITE', 'REWRITE')),
  http_status INTEGER,
  outcome TEXT NOT NULL,
  input_tokens INTEGER NOT NULL DEFAULT 0,
  output_tokens INTEGER NOT NULL DEFAULT 0,
  cache_creation_input_tokens INTEGER NOT NULL DEFAULT 0,
  cache_read_input_tokens INTEGER NOT NULL DEFAULT 0,
  cost_usd REAL NOT NULL DEFAULT 0,
  fallback_from TEXT,
  cost_note TEXT,
  price_revision TEXT NOT NULL
) STRICT;
CREATE INDEX IF NOT EXISTS usage_by_day ON usage (day_kst);
CREATE INDEX IF NOT EXISTS usage_by_request ON usage (request_id);
CREATE TABLE IF NOT EXISTS worker (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  checked_at_us INTEGER NOT NULL,
  pid INTEGER NOT NULL,
  engine_status TEXT NOT NULL,
  engine_cause TEXT,
  model TEXT,
  current_request_id TEXT,
  rss_mb REAL,
  request_cap_usd REAL,
  price_revision TEXT,
  monthly_cap_usd REAL
) STRICT;
CREATE TABLE IF NOT EXISTS entry_opinions (
  request_id TEXT PRIMARY KEY,
  market TEXT NOT NULL CHECK (market IN ('KR', 'US')),
  symbol TEXT NOT NULL,
  facts_digest TEXT NOT NULL,
  facts_as_of TEXT,
  model TEXT NOT NULL,
  prompt_revision TEXT NOT NULL,
  created_at_us INTEGER NOT NULL,
  answer TEXT NOT NULL,
  cost_usd REAL NOT NULL DEFAULT 0
) STRICT;
CREATE INDEX IF NOT EXISTS entry_opinions_by_instrument ON entry_opinions (market, symbol, created_at_us);
INSERT OR IGNORE INTO meta (key, value) VALUES ('schema', 'report_requests.v2');
";

/// `report_requests.v1` → v2: the kind column (every old row a company report), the one-active
/// index per kind, the usage index per request, the worker's caps (the daily cap's column is the
/// request cap's now, re-written at the next beat), the opinions table.
const V1_TO_V2: &str = "\
ALTER TABLE requests ADD COLUMN kind TEXT NOT NULL DEFAULT 'COMPANY_REPORT' CHECK (kind IN ('COMPANY_REPORT', 'ENTRY_OPINION'));
DROP INDEX IF EXISTS requests_one_active;
ALTER TABLE worker RENAME COLUMN daily_cap_usd TO request_cap_usd;
ALTER TABLE worker ADD COLUMN monthly_cap_usd REAL;
";

/// How long a request may wait or run before it is `EXPIRED`.
pub const WINDOW_HOURS: i64 = 72;
/// Requests waiting at most (the desk refuses more).
pub const QUEUE_MAX: i64 = 30;
const HOUR_US: i64 = 3_600_000_000;
const BUSY_TIMEOUT: Duration = Duration::from_secs(2);
/// A company report's request id prefix.
pub const ID_PREFIX: &str = "desk-report-";
/// An entry opinion's request id prefix.
pub const OPINION_ID_PREFIX: &str = "desk-opinion-";

/// What a request asks the worker for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// The company report (`company_report.v1`, stored in the analysis lake).
    CompanyReport,
    /// The entry opinion ("지금 들어갈지·왜·조심할 점", stored in [`DB_FILE`]'s `entry_opinions`).
    EntryOpinion,
}

impl Kind {
    /// The wire name.
    pub const fn code(self) -> &'static str {
        match self {
            Kind::CompanyReport => "COMPANY_REPORT",
            Kind::EntryOpinion => "ENTRY_OPINION",
        }
    }

    /// The kind of a wire name.
    pub fn of(code: &str) -> Option<Kind> {
        match code {
            "COMPANY_REPORT" => Some(Kind::CompanyReport),
            "ENTRY_OPINION" => Some(Kind::EntryOpinion),
            _ => None,
        }
    }

    const fn prefix(self) -> &'static str {
        match self {
            Kind::CompanyReport => ID_PREFIX,
            Kind::EntryOpinion => OPINION_ID_PREFIX,
        }
    }
}

/// A request's state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum State {
    /// Waiting for the worker.
    Queued,
    /// The bundle is being built.
    Bundling,
    /// The engine is writing.
    Writing,
    /// The sentences are being checked.
    Checking,
    /// The failed sentences are being rewritten.
    Rewriting,
    /// Stored (or an existing report reused).
    Done,
    /// Given up, with its cause.
    Failed,
    /// Not finished within [`WINDOW_HOURS`].
    Expired,
}

impl State {
    /// The wire name.
    pub const fn code(self) -> &'static str {
        match self {
            State::Queued => "QUEUED",
            State::Bundling => "BUNDLING",
            State::Writing => "WRITING",
            State::Checking => "CHECKING",
            State::Rewriting => "REWRITING",
            State::Done => "DONE",
            State::Failed => "FAILED",
            State::Expired => "EXPIRED",
        }
    }

    /// The state of a wire name.
    pub fn of(code: &str) -> Option<State> {
        Some(match code {
            "QUEUED" => State::Queued,
            "BUNDLING" => State::Bundling,
            "WRITING" => State::Writing,
            "CHECKING" => State::Checking,
            "REWRITING" => State::Rewriting,
            "DONE" => State::Done,
            "FAILED" => State::Failed,
            "EXPIRED" => State::Expired,
            _ => return None,
        })
    }

    /// Still in the queue or in progress.
    pub const fn active(self) -> bool {
        matches!(
            self,
            State::Queued | State::Bundling | State::Writing | State::Checking | State::Rewriting
        )
    }
}

const ACTIVE_SQL: &str = "('QUEUED', 'BUNDLING', 'WRITING', 'CHECKING', 'REWRITING')";

/// Opens [`DB_FILE`] below `root`; `create` makes it (and its schema) when absent, a read of an
/// absent file is `None`. WAL, a busy timeout, the schema checked.
pub fn open(root: &Path, create: bool) -> Result<Option<Connection>, String> {
    open_path(&root.join(DB_FILE), create)
}

/// [`open`] at an explicit path.
pub fn open_path(path: &Path, create: bool) -> Result<Option<Connection>, String> {
    if !create && !path.is_file() {
        return Ok(None);
    }
    let fail = |error: rusqlite::Error| format!("리포트 대기열({DB_FILE})을 열지 못함 — {error}");
    let flags = if create {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)
                .map_err(|error| format!("리포트 대기열 폴더를 만들지 못함 — {error}"))?;
        }
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE
    } else {
        OpenFlags::SQLITE_OPEN_READ_WRITE
    };
    let conn =
        Connection::open_with_flags(path, flags | OpenFlags::SQLITE_OPEN_NO_MUTEX).map_err(fail)?;
    conn.busy_timeout(BUSY_TIMEOUT).map_err(fail)?;
    let read_schema = |conn: &Connection| -> Result<Option<String>, String> {
        conn.query_row("SELECT value FROM meta WHERE key = 'schema'", [], |row| {
            row.get(0)
        })
        .optional()
        .map_err(fail)
    };
    // A new file has no `meta` yet: nothing to move.
    let has_meta: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'meta')",
            [],
            |row| row.get(0),
        )
        .map_err(fail)?;
    if has_meta && read_schema(&conn)?.as_deref() == Some(SCHEMA_V1) {
        migrate_v1(&conn).map_err(fail)?;
    }
    if create {
        let mode: String = conn
            .query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))
            .map_err(fail)?;
        if !mode.eq_ignore_ascii_case("wal") {
            return Err(format!(
                "리포트 대기열이 WAL 로 열리지 않음(journal_mode = {mode})"
            ));
        }
        conn.execute_batch(DDL).map_err(fail)?;
    }
    let schema = read_schema(&conn)?;
    if schema.as_deref() != Some(SCHEMA) {
        return Err(format!(
            "리포트 대기열의 형식이 {} — {SCHEMA} 만 읽음",
            schema.as_deref().unwrap_or("없음")
        ));
    }
    Ok(Some(conn))
}

/// Moves a v1 file to v2 in one `BEGIN IMMEDIATE` (a second opener that lost the race finds v2).
fn migrate_v1(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch("BEGIN IMMEDIATE")?;
    let moved = (|| {
        let schema: Option<String> = conn
            .query_row("SELECT value FROM meta WHERE key = 'schema'", [], |row| {
                row.get(0)
            })
            .optional()?;
        if schema.as_deref() != Some(SCHEMA_V1) {
            return Ok(());
        }
        conn.execute_batch(V1_TO_V2)?;
        conn.execute_batch(DDL)?;
        conn.execute(
            "UPDATE meta SET value = ?1 WHERE key = 'schema'",
            params![SCHEMA],
        )?;
        Ok(())
    })();
    match moved {
        Ok(()) => conn.execute_batch("COMMIT"),
        Err(error) => {
            let _ = conn.execute_batch("ROLLBACK");
            Err(error)
        }
    }
}

/// `desk-report-<kr|us>-<symbol>-<UTC stamp>` (an opinion's `desk-opinion-…`).
pub fn request_id(kind: Kind, market: &str, symbol: &str, at_us: i64) -> Option<String> {
    let moment = chrono::DateTime::<chrono::Utc>::from_timestamp_micros(at_us)?;
    let safe: String = symbol
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    Some(format!(
        "{}{}-{safe}-{}",
        kind.prefix(),
        market.to_ascii_lowercase(),
        moment.format("%Y%m%dT%H%M%S%6fZ")
    ))
}

/// What a POST did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Enqueued {
    /// A new request.
    Created(String),
    /// The instrument's active request answered.
    Merged(String),
    /// The queue is full.
    Full,
}

/// Queues a `kind` request for `market:symbol` unless one of that kind is active (one
/// `BEGIN IMMEDIATE`).
pub fn enqueue(
    conn: &mut Connection,
    kind: Kind,
    market: &str,
    symbol: &str,
    now_us: i64,
) -> Result<Enqueued, String> {
    let fail = |error: rusqlite::Error| format!("리포트 요청을 쓰지 못함 — {error}");
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(fail)?;
    expire_in(&tx, now_us).map_err(fail)?;
    let active: Option<String> = tx
        .query_row(
            &format!(
                "SELECT request_id FROM requests WHERE market = ?1 AND symbol = ?2 \
                 AND kind = ?3 AND state IN {ACTIVE_SQL}"
            ),
            params![market, symbol, kind.code()],
            |row| row.get(0),
        )
        .optional()
        .map_err(fail)?;
    if let Some(id) = active {
        tx.commit().map_err(fail)?;
        return Ok(Enqueued::Merged(id));
    }
    let waiting: i64 = tx
        .query_row(
            "SELECT COUNT(*) FROM requests WHERE state = 'QUEUED'",
            [],
            |row| row.get(0),
        )
        .map_err(fail)?;
    if waiting >= QUEUE_MAX {
        tx.commit().map_err(fail)?;
        return Ok(Enqueued::Full);
    }
    // Never the instant of the instrument's latest request (ids stay unique).
    let latest: Option<i64> = tx
        .query_row(
            "SELECT MAX(requested_at_us) FROM requests WHERE market = ?1 AND symbol = ?2",
            params![market, symbol],
            |row| row.get(0),
        )
        .map_err(fail)?;
    let at = latest.map_or(now_us, |latest| now_us.max(latest + 1));
    let id = request_id(kind, market, symbol, at).ok_or("요청 시각을 읽지 못함")?;
    tx.execute(
        "INSERT INTO requests (request_id, kind, market, symbol, state, requested_at_us) \
         VALUES (?1, ?2, ?3, ?4, 'QUEUED', ?5)",
        params![id, kind.code(), market, symbol, at],
    )
    .map_err(fail)?;
    tx.commit().map_err(fail)?;
    Ok(Enqueued::Created(id))
}

fn expire_in(conn: &Connection, now_us: i64) -> rusqlite::Result<usize> {
    conn.execute(
        &format!(
            "UPDATE requests SET state = 'EXPIRED', completed_at_us = ?1, \
             failure_code = 'REPORT_EXPIRED', failure_detail = ?3 \
             WHERE state IN {ACTIVE_SQL} AND requested_at_us < ?2"
        ),
        params![
            now_us,
            now_us - WINDOW_HOURS * HOUR_US,
            format!("{WINDOW_HOURS}시간 안에 끝나지 않음 (대기 또는 작성 중)")
        ],
    )
}

/// Marks requests not finished within [`WINDOW_HOURS`] `EXPIRED`.
pub fn expire(conn: &Connection, now_us: i64) -> Result<usize, String> {
    expire_in(conn, now_us).map_err(|e| format!("만료 처리 실패 — {e}"))
}

/// One request row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    /// Its id.
    pub request_id: String,
    /// What it asks for.
    pub kind: Kind,
    /// `KR` | `US`.
    pub market: String,
    /// The ticker.
    pub symbol: String,
    /// Its state.
    pub state: State,
    /// When the desk queued it.
    pub requested_at_us: i64,
    /// When the worker took it.
    pub started_at_us: Option<i64>,
    /// When it entered its current state.
    pub stage_at_us: Option<i64>,
    /// When it ended.
    pub completed_at_us: Option<i64>,
    /// The stored report.
    pub report_id: Option<String>,
    /// An existing report was reused (no engine call).
    pub reused: bool,
    /// Why it failed.
    pub failure_code: Option<String>,
    /// The failure's detail.
    pub failure_detail: Option<String>,
}

const REQUEST_COLUMNS: &str = "request_id, market, symbol, state, requested_at_us, \
    started_at_us, stage_at_us, completed_at_us, report_id, reused, failure_code, failure_detail, \
    kind";

fn request_of(row: &rusqlite::Row<'_>) -> rusqlite::Result<Request> {
    let state: String = row.get(3)?;
    Ok(Request {
        request_id: row.get(0)?,
        market: row.get(1)?,
        symbol: row.get(2)?,
        state: State::of(&state).unwrap_or(State::Failed),
        requested_at_us: row.get(4)?,
        started_at_us: row.get(5)?,
        stage_at_us: row.get(6)?,
        completed_at_us: row.get(7)?,
        report_id: row.get(8)?,
        reused: row.get::<_, i64>(9)? == 1,
        failure_code: row.get(10)?,
        failure_detail: row.get(11)?,
        kind: Kind::of(&row.get::<_, String>(12)?).unwrap_or(Kind::CompanyReport),
    })
}

/// The next request for the worker: one already in progress (a crashed run's) first, then the
/// oldest `QUEUED`.
pub fn next(conn: &Connection) -> Result<Option<Request>, String> {
    conn.query_row(
        &format!(
            "SELECT {REQUEST_COLUMNS} FROM requests WHERE state IN {ACTIVE_SQL} \
             ORDER BY state = 'QUEUED', requested_at_us, request_id LIMIT 1"
        ),
        [],
        request_of,
    )
    .optional()
    .map_err(|e| format!("대기열을 읽지 못함 — {e}"))
}

/// Moves an active request to `state` (stamping its start on the first move). False when it is
/// no longer active (expired meanwhile).
pub fn advance(
    conn: &Connection,
    request_id: &str,
    state: State,
    now_us: i64,
) -> Result<bool, String> {
    conn.execute(
        &format!(
            "UPDATE requests SET state = ?1, stage_at_us = ?2, \
             started_at_us = COALESCE(started_at_us, ?2) \
             WHERE request_id = ?3 AND state IN {ACTIVE_SQL}"
        ),
        params![state.code(), now_us, request_id],
    )
    .map(|changed| changed == 1)
    .map_err(|e| format!("요청 상태를 쓰지 못함 — {e}"))
}

/// How a request ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Stored (`reused` = an existing report of the same bundle).
    Done {
        /// The report.
        report_id: String,
        /// No engine call.
        reused: bool,
    },
    /// Failed with a cause.
    Failed {
        /// The code (`REPORT_BUDGET_EXHAUSTED`).
        code: String,
        /// The detail in the desk's words.
        detail: String,
    },
}

/// Ends an active request.
pub fn finish(
    conn: &Connection,
    request_id: &str,
    outcome: &Outcome,
    now_us: i64,
) -> Result<(), String> {
    let result = match outcome {
        Outcome::Done { report_id, reused } => conn.execute(
            &format!(
                "UPDATE requests SET state = 'DONE', completed_at_us = ?1, stage_at_us = ?1, \
                 report_id = ?2, reused = ?3 WHERE request_id = ?4 AND state IN {ACTIVE_SQL}"
            ),
            params![now_us, report_id, i64::from(*reused), request_id],
        ),
        Outcome::Failed { code, detail } => conn.execute(
            &format!(
                "UPDATE requests SET state = 'FAILED', completed_at_us = ?1, stage_at_us = ?1, \
                 failure_code = ?2, failure_detail = ?3 \
                 WHERE request_id = ?4 AND state IN {ACTIVE_SQL}"
            ),
            params![now_us, code, truncate(detail, 300), request_id],
        ),
    };
    result
        .map(|_| ())
        .map_err(|e| format!("요청 결과를 쓰지 못함 — {e}"))
}

fn truncate(text: &str, chars: usize) -> String {
    text.chars().take(chars).collect()
}

/// One engine call's ledger row.
#[derive(Clone, Debug, PartialEq)]
pub struct UsageRow {
    /// `<request_id>#<n>`.
    pub call_id: String,
    /// The request.
    pub request_id: String,
    /// The KST date the call counts on.
    pub day_kst: String,
    /// When.
    pub at_us: i64,
    /// The model.
    pub model: String,
    /// `WRITE` | `REWRITE`.
    pub purpose: String,
    /// The HTTP status, when an answer came.
    pub http_status: Option<u16>,
    /// `OK` or the failure code.
    pub outcome: String,
    /// Uncached input tokens.
    pub input_tokens: u64,
    /// Output tokens.
    pub output_tokens: u64,
    /// Input tokens written to the cache.
    pub cache_creation_input_tokens: u64,
    /// Input tokens read from the cache.
    pub cache_read_input_tokens: u64,
    /// Its cost, USD.
    pub cost_usd: f64,
    /// The model asked for, when a server-side fallback served the call (`model` served it).
    pub fallback_from: Option<String>,
    /// Why the cost is an upper bound (`UNPRICED_MODEL …`), if it is.
    pub cost_note: Option<String>,
    /// The price table's revision.
    pub price_revision: String,
}

fn int(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

/// Records one engine call.
pub fn record_usage(conn: &Connection, row: &UsageRow) -> Result<(), String> {
    conn.execute(
        "INSERT OR REPLACE INTO usage (call_id, request_id, day_kst, at_us, model, purpose, \
         http_status, outcome, input_tokens, output_tokens, cache_creation_input_tokens, \
         cache_read_input_tokens, cost_usd, fallback_from, cost_note, price_revision) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
        params![
            row.call_id,
            row.request_id,
            row.day_kst,
            row.at_us,
            row.model,
            row.purpose,
            row.http_status.map(i64::from),
            row.outcome,
            int(row.input_tokens),
            int(row.output_tokens),
            int(row.cache_creation_input_tokens),
            int(row.cache_read_input_tokens),
            row.cost_usd,
            row.fallback_from,
            row.cost_note,
            row.price_revision,
        ],
    )
    .map(|_| ())
    .map_err(|e| format!("사용량을 쓰지 못함 — {e}"))
}

/// The KST month's (`YYYY-MM`) spend and call count.
pub fn spent_in_month(conn: &Connection, month_kst: &str) -> Result<(f64, i64), String> {
    conn.query_row(
        "SELECT COALESCE(SUM(cost_usd), 0), COUNT(*) FROM usage \
         WHERE day_kst >= ?1 AND day_kst < ?2",
        params![format!("{month_kst}-01"), format!("{month_kst}-99")],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )
    .map_err(|e| format!("사용량을 읽지 못함 — {e}"))
}

/// The request id prefix of the AI final selection's calls (`report::select`, `aisel-…`).
pub const SELECTION_REQUEST_PREFIX: &str = "aisel-";

/// The KST day's (`YYYY-MM-DD`) spend and call count of the AI final selection's calls — the day's
/// cap the batch holds (`budget.daily_usd`) and the desk shows, one reading.
pub fn spent_selection_on_day(conn: &Connection, day_kst: &str) -> Result<(f64, i64), String> {
    conn.query_row(
        "SELECT COALESCE(SUM(cost_usd), 0), COUNT(*) FROM usage \
         WHERE day_kst = ?1 AND request_id LIKE ?2 || '%'",
        params![day_kst, SELECTION_REQUEST_PREFIX],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )
    .map_err(|e| format!("사용량을 읽지 못함 — {e}"))
}

/// One request's spend so far (every call it made).
pub fn spent_by_request(conn: &Connection, request_id: &str) -> Result<f64, String> {
    conn.query_row(
        "SELECT COALESCE(SUM(cost_usd), 0) FROM usage WHERE request_id = ?1",
        params![request_id],
        |row| row.get(0),
    )
    .map_err(|e| format!("사용량을 읽지 못함 — {e}"))
}

/// The worker's row.
#[derive(Clone, Debug, PartialEq)]
pub struct WorkerRow {
    /// Its last check.
    pub checked_at_us: i64,
    /// Its process id.
    pub pid: i64,
    /// `CONFIGURED` | `NOT_CONFIGURED` | `AUTH_FAILED`.
    pub engine_status: String,
    /// Why not configured (code: detail).
    pub engine_cause: Option<String>,
    /// The model it writes with.
    pub model: Option<String>,
    /// The request in progress.
    pub current_request_id: Option<String>,
    /// Its resident set, MB.
    pub rss_mb: Option<f64>,
    /// The per-request cap it enforces.
    pub request_cap_usd: Option<f64>,
    /// The monthly cap it enforces.
    pub monthly_cap_usd: Option<f64>,
    /// The price table's revision.
    pub price_revision: Option<String>,
}

/// Writes the worker's row.
pub fn heartbeat(conn: &Connection, row: &WorkerRow) -> Result<(), String> {
    conn.execute(
        "INSERT INTO worker (id, checked_at_us, pid, engine_status, engine_cause, model, \
         current_request_id, rss_mb, request_cap_usd, price_revision, monthly_cap_usd) \
         VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10) ON CONFLICT (id) DO UPDATE SET \
         checked_at_us = excluded.checked_at_us, pid = excluded.pid, \
         engine_status = excluded.engine_status, engine_cause = excluded.engine_cause, \
         model = excluded.model, current_request_id = excluded.current_request_id, \
         rss_mb = excluded.rss_mb, request_cap_usd = excluded.request_cap_usd, \
         price_revision = excluded.price_revision, monthly_cap_usd = excluded.monthly_cap_usd",
        params![
            row.checked_at_us,
            row.pid,
            row.engine_status,
            row.engine_cause,
            row.model,
            row.current_request_id,
            row.rss_mb,
            row.request_cap_usd,
            row.price_revision,
            row.monthly_cap_usd,
        ],
    )
    .map(|_| ())
    .map_err(|e| format!("워커 상태를 쓰지 못함 — {e}"))
}

/// The worker's row, if it ever wrote one.
pub fn worker(conn: &Connection) -> Result<Option<WorkerRow>, String> {
    conn.query_row(
        "SELECT checked_at_us, pid, engine_status, engine_cause, model, current_request_id, \
         rss_mb, request_cap_usd, price_revision, monthly_cap_usd FROM worker WHERE id = 1",
        [],
        |row| {
            Ok(WorkerRow {
                checked_at_us: row.get(0)?,
                pid: row.get(1)?,
                engine_status: row.get(2)?,
                engine_cause: row.get(3)?,
                model: row.get(4)?,
                current_request_id: row.get(5)?,
                rss_mb: row.get(6)?,
                request_cap_usd: row.get(7)?,
                price_revision: row.get(8)?,
                monthly_cap_usd: row.get(9)?,
            })
        },
    )
    .optional()
    .map_err(|e| format!("워커 상태를 읽지 못함 — {e}"))
}

/// The instrument's latest `kind` request and its place in line (1 = next, every kind counted),
/// as the desk reads it.
pub fn latest(
    conn: &Connection,
    kind: Kind,
    market: &str,
    symbol: &str,
) -> Result<(Option<Request>, Option<i64>), String> {
    let fail = |e: rusqlite::Error| format!("대기열을 읽지 못함 — {e}");
    let latest = conn
        .query_row(
            &format!(
                "SELECT {REQUEST_COLUMNS} FROM requests WHERE market = ?1 AND symbol = ?2 \
                 AND kind = ?3 ORDER BY requested_at_us DESC, request_id DESC LIMIT 1"
            ),
            params![market, symbol, kind.code()],
            request_of,
        )
        .optional()
        .map_err(fail)?;
    let position = match &latest {
        Some(request) if request.state == State::Queued => Some(
            conn.query_row(
                "SELECT COUNT(*) FROM requests WHERE state = 'QUEUED' AND \
                 (requested_at_us < ?1 OR (requested_at_us = ?1 AND request_id <= ?2))",
                params![request.requested_at_us, request.request_id],
                |row| row.get(0),
            )
            .map_err(fail)?,
        ),
        _ => None,
    };
    Ok((latest, position))
}

/// One stored entry opinion.
#[derive(Clone, Debug, PartialEq)]
pub struct Opinion {
    /// The request that wrote it.
    pub request_id: String,
    /// `KR` | `US`.
    pub market: String,
    /// The ticker.
    pub symbol: String,
    /// sha256 of the facts it read.
    pub facts_digest: String,
    /// The facts' as-of (RFC 3339), when they state one.
    pub facts_as_of: Option<String>,
    /// The model that wrote it.
    pub model: String,
    /// The prompt's revision.
    pub prompt_revision: String,
    /// When it was stored.
    pub created_at_us: i64,
    /// The answer (the opinion schema's JSON, checked).
    pub answer: String,
    /// What it cost, USD.
    pub cost_usd: f64,
}

/// Stores an opinion (one per request).
pub fn put_opinion(conn: &Connection, opinion: &Opinion) -> Result<(), String> {
    conn.execute(
        "INSERT OR REPLACE INTO entry_opinions (request_id, market, symbol, facts_digest, \
         facts_as_of, model, prompt_revision, created_at_us, answer, cost_usd) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            opinion.request_id,
            opinion.market,
            opinion.symbol,
            opinion.facts_digest,
            opinion.facts_as_of,
            opinion.model,
            opinion.prompt_revision,
            opinion.created_at_us,
            opinion.answer,
            opinion.cost_usd,
        ],
    )
    .map(|_| ())
    .map_err(|e| format!("진입 조언을 쓰지 못함 — {e}"))
}

const OPINION_COLUMNS: &str = "request_id, market, symbol, facts_digest, facts_as_of, model, \
    prompt_revision, created_at_us, answer, cost_usd";

fn opinion_of(row: &rusqlite::Row<'_>) -> rusqlite::Result<Opinion> {
    Ok(Opinion {
        request_id: row.get(0)?,
        market: row.get(1)?,
        symbol: row.get(2)?,
        facts_digest: row.get(3)?,
        facts_as_of: row.get(4)?,
        model: row.get(5)?,
        prompt_revision: row.get(6)?,
        created_at_us: row.get(7)?,
        answer: row.get(8)?,
        cost_usd: row.get(9)?,
    })
}

/// The instrument's newest opinion.
pub fn latest_opinion(
    conn: &Connection,
    market: &str,
    symbol: &str,
) -> Result<Option<Opinion>, String> {
    conn.query_row(
        &format!(
            "SELECT {OPINION_COLUMNS} FROM entry_opinions WHERE market = ?1 AND symbol = ?2 \
             ORDER BY created_at_us DESC, request_id DESC LIMIT 1"
        ),
        params![market, symbol],
        opinion_of,
    )
    .optional()
    .map_err(|e| format!("진입 조언을 읽지 못함 — {e}"))
}

/// An opinion already written on the same facts by the same model and prompt (asked again, it is
/// answered without a call).
pub fn opinion_of_facts(
    conn: &Connection,
    market: &str,
    symbol: &str,
    facts_digest: &str,
    model: &str,
    prompt_revision: &str,
) -> Result<Option<Opinion>, String> {
    conn.query_row(
        &format!(
            "SELECT {OPINION_COLUMNS} FROM entry_opinions WHERE market = ?1 AND symbol = ?2 \
             AND facts_digest = ?3 AND model = ?4 AND prompt_revision = ?5 \
             ORDER BY created_at_us DESC LIMIT 1"
        ),
        params![market, symbol, facts_digest, model, prompt_revision],
        opinion_of,
    )
    .optional()
    .map_err(|e| format!("진입 조언을 읽지 못함 — {e}"))
}

/// The KST calendar month (`YYYY-MM`) of `at_us`.
pub fn month_kst(at_us: i64) -> String {
    day_kst(at_us).get(..7).unwrap_or_default().to_owned()
}

/// The KST calendar date of `at_us`.
pub fn day_kst(at_us: i64) -> String {
    let kst = chrono::FixedOffset::east_opt(9 * 3_600).expect("KST offset");
    chrono::DateTime::<chrono::Utc>::from_timestamp_micros(at_us)
        .map(|t| t.with_timezone(&kst).format("%Y-%m-%d").to_string())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_db(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "report-queue-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        dir.join("report_requests.sqlite")
    }

    const T0: i64 = 1_760_000_000_000_000;

    #[test]
    fn one_active_request_per_instrument_through_its_states() {
        let path = temp_db("flow");
        let mut conn = open_path(&path, true).unwrap().unwrap();
        let report = Kind::CompanyReport;
        let Enqueued::Created(id) = enqueue(&mut conn, report, "KR", "005930", T0).unwrap() else {
            panic!("created");
        };
        assert_eq!(
            enqueue(&mut conn, report, "KR", "005930", T0 + 1).unwrap(),
            Enqueued::Merged(id.clone())
        );
        // An opinion on the same instrument is its own request beside the active report.
        let Enqueued::Created(opinion) =
            enqueue(&mut conn, Kind::EntryOpinion, "KR", "005930", T0 + 1).unwrap()
        else {
            panic!("an opinion beside the report");
        };
        assert!(opinion.starts_with(OPINION_ID_PREFIX));
        let other = enqueue(&mut conn, report, "US", "NVDA", T0 + 2).unwrap();
        assert!(matches!(other, Enqueued::Created(_)));
        assert_eq!(latest(&conn, report, "US", "NVDA").unwrap().1, Some(3));
        assert_eq!(
            latest(&conn, Kind::EntryOpinion, "KR", "005930")
                .unwrap()
                .0
                .unwrap()
                .kind,
            Kind::EntryOpinion
        );

        let next_one = next(&conn).unwrap().unwrap();
        assert_eq!(next_one.request_id, id);
        assert!(advance(&conn, &id, State::Bundling, T0 + 10).unwrap());
        // In progress comes before waiting.
        assert_eq!(next(&conn).unwrap().unwrap().request_id, id);
        finish(
            &conn,
            &id,
            &Outcome::Failed {
                code: "REPORT_BUDGET_EXHAUSTED".into(),
                detail: "오늘 예산 소진".into(),
            },
            T0 + 20,
        )
        .unwrap();
        let (row, position) = latest(&conn, report, "KR", "005930").unwrap();
        let row = row.unwrap();
        assert_eq!(row.state, State::Failed);
        assert_eq!(row.started_at_us, Some(T0 + 10));
        assert_eq!(row.failure_code.as_deref(), Some("REPORT_BUDGET_EXHAUSTED"));
        assert_eq!(position, None);
        // Ended: a new request may be queued.
        assert!(matches!(
            enqueue(&mut conn, report, "KR", "005930", T0 + 30).unwrap(),
            Enqueued::Created(_)
        ));
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn usage_sums_by_kst_day_and_old_requests_expire() {
        let path = temp_db("usage");
        let mut conn = open_path(&path, true).unwrap().unwrap();
        let day = day_kst(T0);
        for n in 0..2 {
            record_usage(
                &conn,
                &UsageRow {
                    call_id: format!("r#{n}"),
                    request_id: "r".into(),
                    day_kst: day.clone(),
                    at_us: T0,
                    model: "m".into(),
                    purpose: "WRITE".into(),
                    http_status: Some(200),
                    outcome: "OK".into(),
                    input_tokens: 10,
                    output_tokens: 20,
                    cache_creation_input_tokens: 0,
                    cache_read_input_tokens: 0,
                    cost_usd: 0.25,
                    fallback_from: None,
                    cost_note: None,
                    price_revision: "p".into(),
                },
            )
            .unwrap();
        }
        assert_eq!(spent_in_month(&conn, &month_kst(T0)).unwrap(), (0.5, 2));
        assert_eq!(spent_in_month(&conn, "2000-01").unwrap(), (0.0, 0));
        assert_eq!(spent_by_request(&conn, "r").unwrap(), 0.5);
        assert_eq!(spent_by_request(&conn, "other").unwrap(), 0.0);
        enqueue(&mut conn, Kind::CompanyReport, "KR", "000660", T0).unwrap();
        assert_eq!(expire(&conn, T0 + WINDOW_HOURS * HOUR_US + 1).unwrap(), 1);
        let expired = conn
            .query_row(
                "SELECT failure_code FROM requests WHERE state = 'EXPIRED'",
                [],
                |row| row.get::<_, Option<String>>(0),
            )
            .unwrap();
        assert_eq!(expired.as_deref(), Some("REPORT_EXPIRED"));
        assert_eq!(next(&conn).unwrap(), None);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn a_v1_file_is_moved_to_v2_in_place() {
        let path = temp_db("v1");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        {
            let conn = Connection::open(&path).unwrap();
            // The v1 DDL as it shipped (no kind, a daily cap).
            conn.execute_batch(
                "CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL) STRICT;
                 CREATE TABLE requests (request_id TEXT PRIMARY KEY, market TEXT NOT NULL,
                   symbol TEXT NOT NULL, state TEXT NOT NULL, requested_at_us INTEGER NOT NULL,
                   started_at_us INTEGER, stage_at_us INTEGER, completed_at_us INTEGER,
                   report_id TEXT, reused INTEGER NOT NULL DEFAULT 0, failure_code TEXT,
                   failure_detail TEXT) STRICT;
                 CREATE UNIQUE INDEX requests_one_active ON requests (market, symbol)
                   WHERE state IN ('QUEUED', 'BUNDLING', 'WRITING', 'CHECKING', 'REWRITING');
                 CREATE TABLE usage (call_id TEXT PRIMARY KEY, request_id TEXT NOT NULL,
                   day_kst TEXT NOT NULL, at_us INTEGER NOT NULL, model TEXT NOT NULL,
                   purpose TEXT NOT NULL, http_status INTEGER, outcome TEXT NOT NULL,
                   input_tokens INTEGER NOT NULL DEFAULT 0, output_tokens INTEGER NOT NULL DEFAULT 0,
                   cache_creation_input_tokens INTEGER NOT NULL DEFAULT 0,
                   cache_read_input_tokens INTEGER NOT NULL DEFAULT 0,
                   cost_usd REAL NOT NULL DEFAULT 0, fallback_from TEXT, cost_note TEXT,
                   price_revision TEXT NOT NULL) STRICT;
                 CREATE TABLE worker (id INTEGER PRIMARY KEY CHECK (id = 1),
                   checked_at_us INTEGER NOT NULL, pid INTEGER NOT NULL, engine_status TEXT NOT NULL,
                   engine_cause TEXT, model TEXT, current_request_id TEXT, rss_mb REAL,
                   daily_cap_usd REAL, price_revision TEXT) STRICT;
                 INSERT INTO meta VALUES ('schema', 'report_requests.v1');
                 INSERT INTO requests (request_id, market, symbol, state, requested_at_us)
                   VALUES ('desk-report-kr-005930-x', 'KR', '005930', 'QUEUED', 1);
                 INSERT INTO worker VALUES (1, 1, 1, 'CONFIGURED', NULL, 'm', NULL, 1.0, 10.0, 'p');",
            )
            .unwrap();
        }
        // The desk's read-only-shaped open (no create) moves it too.
        let mut conn = open_path(&path, false).unwrap().unwrap();
        let (old, _) = latest(&conn, Kind::CompanyReport, "KR", "005930").unwrap();
        assert_eq!(old.unwrap().kind, Kind::CompanyReport);
        assert_eq!(worker(&conn).unwrap().unwrap().request_cap_usd, Some(10.0));
        assert!(matches!(
            enqueue(&mut conn, Kind::EntryOpinion, "KR", "005930", T0).unwrap(),
            Enqueued::Created(_)
        ));
        drop(conn);
        // Opened again: already v2.
        assert!(open_path(&path, true).unwrap().is_some());
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn opinions_are_kept_by_instrument_and_facts() {
        let path = temp_db("opinion");
        let conn = open_path(&path, true).unwrap().unwrap();
        let opinion = |id: &str, digest: &str, at: i64| Opinion {
            request_id: id.into(),
            market: "US".into(),
            symbol: "NVDA".into(),
            facts_digest: digest.into(),
            facts_as_of: None,
            model: "m".into(),
            prompt_revision: "p".into(),
            created_at_us: at,
            answer: "{}".into(),
            cost_usd: 0.1,
        };
        put_opinion(&conn, &opinion("a", "d1", T0)).unwrap();
        put_opinion(&conn, &opinion("b", "d2", T0 + 1)).unwrap();
        assert_eq!(
            latest_opinion(&conn, "US", "NVDA")
                .unwrap()
                .unwrap()
                .request_id,
            "b"
        );
        assert_eq!(
            opinion_of_facts(&conn, "US", "NVDA", "d1", "m", "p")
                .unwrap()
                .unwrap()
                .request_id,
            "a"
        );
        assert!(
            opinion_of_facts(&conn, "US", "NVDA", "d1", "other", "p")
                .unwrap()
                .is_none()
        );
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn kst_day_boundary() {
        // 2026-10-13 15:00:00 UTC = 2026-10-14 00:00 KST.
        let at = chrono::DateTime::parse_from_rfc3339("2026-10-13T15:00:00Z")
            .unwrap()
            .timestamp_micros();
        assert_eq!(day_kst(at), "2026-10-14");
        assert_eq!(day_kst(at - 1), "2026-10-13");
        assert_eq!(month_kst(at), "2026-10");
    }
}
