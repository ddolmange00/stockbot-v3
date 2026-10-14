//! The company-report queue (`report_requests.v1`, `plan/impl/COMPANY-REPORT.md` §5): one SQLite
//! file (WAL) between the keyless desk and the report worker.
//!
//! The desk inserts `QUEUED` rows ([`enqueue`]) and reads ([`snapshot`]); the worker moves a row
//! through `BUNDLING → WRITING → CHECKING → REWRITING → DONE | FAILED` ([`claim`], [`advance`],
//! [`finish`]), records every engine call ([`record_usage`] — the daily budget is their sum,
//! [`spent_on`]) and keeps its one `worker` row ([`heartbeat`]: last check, engine status, the
//! request in progress, its RSS, the cap and price revision it runs with). One active request per
//! instrument (a partial unique index); a request not finished within [`WINDOW_HOURS`] is
//! `EXPIRED`. Times are UTC microseconds.

use std::path::Path;
use std::time::Duration;

use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior, params};

/// The queue file below the repository root.
pub const DB_FILE: &str = "data/state/report_requests.sqlite";
/// The queue's schema.
pub const SCHEMA: &str = "report_requests.v1";
/// The schema text (the desk and the worker open the same file with it).
pub const DDL: &str = "\
CREATE TABLE IF NOT EXISTS meta (
  key TEXT PRIMARY KEY,
  value TEXT NOT NULL
) STRICT;
CREATE TABLE IF NOT EXISTS requests (
  request_id TEXT PRIMARY KEY,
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
CREATE UNIQUE INDEX IF NOT EXISTS requests_one_active ON requests (market, symbol) WHERE state IN ('QUEUED', 'BUNDLING', 'WRITING', 'CHECKING', 'REWRITING');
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
CREATE TABLE IF NOT EXISTS worker (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  checked_at_us INTEGER NOT NULL,
  pid INTEGER NOT NULL,
  engine_status TEXT NOT NULL,
  engine_cause TEXT,
  model TEXT,
  current_request_id TEXT,
  rss_mb REAL,
  daily_cap_usd REAL,
  price_revision TEXT
) STRICT;
INSERT OR IGNORE INTO meta (key, value) VALUES ('schema', 'report_requests.v1');
";

/// How long a request may wait or run before it is `EXPIRED`.
pub const WINDOW_HOURS: i64 = 72;
/// Requests waiting at most (the desk refuses more).
pub const QUEUE_MAX: i64 = 30;
const HOUR_US: i64 = 3_600_000_000;
const BUSY_TIMEOUT: Duration = Duration::from_secs(2);
/// The request id prefix.
pub const ID_PREFIX: &str = "desk-report-";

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
    let schema: Option<String> = conn
        .query_row("SELECT value FROM meta WHERE key = 'schema'", [], |row| {
            row.get(0)
        })
        .optional()
        .map_err(fail)?;
    if schema.as_deref() != Some(SCHEMA) {
        return Err(format!(
            "리포트 대기열의 형식이 {} — {SCHEMA} 만 읽음",
            schema.as_deref().unwrap_or("없음")
        ));
    }
    Ok(Some(conn))
}

/// `desk-report-<kr|us>-<symbol>-<UTC stamp>`.
pub fn request_id(market: &str, symbol: &str, at_us: i64) -> Option<String> {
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
        "{ID_PREFIX}{}-{safe}-{}",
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

/// Queues a request for `market:symbol` unless one is active (one `BEGIN IMMEDIATE`).
pub fn enqueue(
    conn: &mut Connection,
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
                 AND state IN {ACTIVE_SQL}"
            ),
            params![market, symbol],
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
    let id = request_id(market, symbol, at).ok_or("요청 시각을 읽지 못함")?;
    tx.execute(
        "INSERT INTO requests (request_id, market, symbol, state, requested_at_us) \
         VALUES (?1, ?2, ?3, 'QUEUED', ?4)",
        params![id, market, symbol, at],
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
    started_at_us, stage_at_us, completed_at_us, report_id, reused, failure_code, failure_detail";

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

/// The day's spend and call count.
pub fn spent_on(conn: &Connection, day_kst: &str) -> Result<(f64, i64), String> {
    conn.query_row(
        "SELECT COALESCE(SUM(cost_usd), 0), COUNT(*) FROM usage WHERE day_kst = ?1",
        params![day_kst],
        |row| Ok((row.get(0)?, row.get(1)?)),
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
    /// The daily cap it enforces.
    pub daily_cap_usd: Option<f64>,
    /// The price table's revision.
    pub price_revision: Option<String>,
}

/// Writes the worker's row.
pub fn heartbeat(conn: &Connection, row: &WorkerRow) -> Result<(), String> {
    conn.execute(
        "INSERT INTO worker (id, checked_at_us, pid, engine_status, engine_cause, model, \
         current_request_id, rss_mb, daily_cap_usd, price_revision) \
         VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9) ON CONFLICT (id) DO UPDATE SET \
         checked_at_us = excluded.checked_at_us, pid = excluded.pid, \
         engine_status = excluded.engine_status, engine_cause = excluded.engine_cause, \
         model = excluded.model, current_request_id = excluded.current_request_id, \
         rss_mb = excluded.rss_mb, daily_cap_usd = excluded.daily_cap_usd, \
         price_revision = excluded.price_revision",
        params![
            row.checked_at_us,
            row.pid,
            row.engine_status,
            row.engine_cause,
            row.model,
            row.current_request_id,
            row.rss_mb,
            row.daily_cap_usd,
            row.price_revision,
        ],
    )
    .map(|_| ())
    .map_err(|e| format!("워커 상태를 쓰지 못함 — {e}"))
}

/// The worker's row, if it ever wrote one.
pub fn worker(conn: &Connection) -> Result<Option<WorkerRow>, String> {
    conn.query_row(
        "SELECT checked_at_us, pid, engine_status, engine_cause, model, current_request_id, \
         rss_mb, daily_cap_usd, price_revision FROM worker WHERE id = 1",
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
                daily_cap_usd: row.get(7)?,
                price_revision: row.get(8)?,
            })
        },
    )
    .optional()
    .map_err(|e| format!("워커 상태를 읽지 못함 — {e}"))
}

/// The instrument's latest request and its place in line (1 = next), as the desk reads it.
pub fn latest(
    conn: &Connection,
    market: &str,
    symbol: &str,
) -> Result<(Option<Request>, Option<i64>), String> {
    let fail = |e: rusqlite::Error| format!("대기열을 읽지 못함 — {e}");
    let latest = conn
        .query_row(
            &format!(
                "SELECT {REQUEST_COLUMNS} FROM requests WHERE market = ?1 AND symbol = ?2 \
                 ORDER BY requested_at_us DESC, request_id DESC LIMIT 1"
            ),
            params![market, symbol],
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
        let Enqueued::Created(id) = enqueue(&mut conn, "KR", "005930", T0).unwrap() else {
            panic!("created");
        };
        assert_eq!(
            enqueue(&mut conn, "KR", "005930", T0 + 1).unwrap(),
            Enqueued::Merged(id.clone())
        );
        let other = enqueue(&mut conn, "US", "NVDA", T0 + 2).unwrap();
        assert!(matches!(other, Enqueued::Created(_)));
        assert_eq!(latest(&conn, "US", "NVDA").unwrap().1, Some(2));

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
        let (row, position) = latest(&conn, "KR", "005930").unwrap();
        let row = row.unwrap();
        assert_eq!(row.state, State::Failed);
        assert_eq!(row.started_at_us, Some(T0 + 10));
        assert_eq!(row.failure_code.as_deref(), Some("REPORT_BUDGET_EXHAUSTED"));
        assert_eq!(position, None);
        // Ended: a new request may be queued.
        assert!(matches!(
            enqueue(&mut conn, "KR", "005930", T0 + 30).unwrap(),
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
        assert_eq!(spent_on(&conn, &day).unwrap(), (0.5, 2));
        enqueue(&mut conn, "KR", "000660", T0).unwrap();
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
    fn kst_day_boundary() {
        // 2026-10-13 15:00:00 UTC = 2026-10-14 00:00 KST.
        let at = chrono::DateTime::parse_from_rfc3339("2026-10-13T15:00:00Z")
            .unwrap()
            .timestamp_micros();
        assert_eq!(day_kst(at), "2026-10-14");
        assert_eq!(day_kst(at - 1), "2026-10-13");
    }
}
