//! 종목분석 생성 요청 (`plan/UI.md` §19.1) — the desk asks for an analysis of
//! an instrument that has none (or only an old one), and follows it.
//!
//! | route | answer |
//! |---|---|
//! | `GET /api/v1/analysis/request?market=&symbol=` | `ui.analysis_request.v1`: the stored analysis' age, the instrument's latest request (queued / running / done / failed / expired, its place in line, start and end), the processing job's last check, the anti-CSRF token |
//! | `POST /api/v1/analysis/request` `{market, symbol}` | the same model after the request: `202` a new request (`answer = CREATED`), `200` the one already waiting or running (`MERGED`) |
//!
//! # Not a command
//!
//! A request is a row for the analysis job, nothing else: it names no
//! account, no order, no position and no mode, never reaches the runtime's
//! human pipe and is not a §22 operator command.
//!
//! # The queue — one SQLite file
//!
//! [`DB_FILE`] (WAL), schema [`DDL`] (`analysis_requests.v1`), shared with the
//! job `scripts/ops/data_jobs/analysis_requests.py` (its `DDL` is the same
//! text — `tests/unit/test_data_jobs.py` compares it with this one's golden).
//! This server inserts `QUEUED` rows and expires stale ones; the job moves a
//! row to `RUNNING` and `DONE`/`FAILED` and keeps its one `worker` row (last
//! check, the request in progress). Times are UTC microseconds.
//!
//! # One request per instrument at a time
//!
//! A partial unique index allows one `QUEUED`/`RUNNING` row per instrument,
//! and a POST decides inside one `BEGIN IMMEDIATE` transaction: an instrument
//! whose latest request is still active answers it (`MERGED`); a new row is
//! written only when there is none, or the latest ended — `DONE`, `FAILED`,
//! or `EXPIRED` (not finished within [`WINDOW_HOURS`]: the job no longer
//! takes it, the next POST marks it and queues a new one).
//!
//! # Browser and process safety — the command route's own checks
//!
//! Loopback `Host` (every route), then for the POST: `Origin` equal to this
//! server, `application/json`, the per-process `X-Desk-Token` (the same token
//! `GET /api/v1/commands` hands out — also in this model's GET), at most
//! [`BODY_MAX`] bytes, [`RATE_MAX`] POSTs per [`RATE_WINDOW`] and at most
//! [`QUEUE_MAX`] requests waiting. The body is `{market, symbol}` only; the
//! symbol must be the analysis producer's grammar (KR six digits, US 1–6
//! capitals with `.`/`-`), otherwise `422`.
//!
//! Unlike an operator command there is no connection-owner check: a request
//! asks a data job to fetch public data for one instrument (no order, no
//! account, no runtime state), and the owner's phone reaches the desk through
//! the tailnet proxy, whose connection belongs to the proxy's service account
//! (lead decision 2026-09-27). The token, `Origin`, the rate and the queue
//! bound are what limit it.
//!
//! # Where the analysis itself is read
//!
//! Whether an instrument needs a request is read from the stored analysis
//! ([`stored_value`] — the instrument's current analysis in the analysis lake,
//! `analysis_deep.v1`, through the instrument page's own reader `overview::load`).

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::Router;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::Response;
use axum::routing::get;
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior, params};
use serde::Deserialize;
use serde_json::{Value, json};

use super::analysis::{self, overview};
use super::blank;
use super::command::{Refused, check_headers};
use super::envelope::{Effort, Published, SOURCE_KIND, SourceFile};
use super::materializer::now_us;
use super::server::{AppState, json_error, respond};
use crate::legacy_import::SourceStatus;
use crate::legacy_import::py::{fromisoformat_utc, kst_text_or_raw, rfc3339_micros};

/// `ui.analysis_request.v1`.
pub const MODEL: &str = "ui.analysis_request.v1";
/// The queue (below `--repo-root`).
pub const DB_FILE: &str = "data/state/analysis_requests.sqlite";
/// `meta.schema` of [`DB_FILE`].
pub const SCHEMA: &str = "analysis_requests.v1";
/// The schema, applied by whichever side opens the file first (this server
/// on its first POST, the job on its first run). The job holds the same text.
pub const DDL: &str = "\
CREATE TABLE IF NOT EXISTS meta (
  key TEXT PRIMARY KEY,
  value TEXT NOT NULL
) STRICT;
CREATE TABLE IF NOT EXISTS requests (
  request_id TEXT PRIMARY KEY,
  market TEXT NOT NULL CHECK (market IN ('KR', 'US')),
  symbol TEXT NOT NULL,
  state TEXT NOT NULL CHECK (state IN ('QUEUED', 'RUNNING', 'DONE', 'FAILED', 'EXPIRED')),
  requested_at_us INTEGER NOT NULL,
  started_at_us INTEGER,
  completed_at_us INTEGER,
  detail TEXT,
  analysis_id TEXT
) STRICT;
CREATE INDEX IF NOT EXISTS requests_by_instrument ON requests (market, symbol, requested_at_us);
CREATE INDEX IF NOT EXISTS requests_waiting ON requests (requested_at_us) WHERE state = 'QUEUED';
CREATE UNIQUE INDEX IF NOT EXISTS requests_one_active ON requests (market, symbol) WHERE state IN ('QUEUED', 'RUNNING');
CREATE TABLE IF NOT EXISTS worker (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  checked_at_us INTEGER NOT NULL,
  pid INTEGER NOT NULL,
  watch_until_us INTEGER,
  current_request_id TEXT,
  current_started_at_us INTEGER
) STRICT;
INSERT OR IGNORE INTO meta (key, value) VALUES ('schema', 'analysis_requests.v1');
";
/// Every request id starts with this.
pub const ID_PREFIX: &str = "desk-analyze-";
/// Largest POST body.
pub const BODY_MAX: usize = 512;
/// POSTs (past the origin, token and user checks) per [`RATE_WINDOW`].
pub const RATE_MAX: usize = 12;
/// The rate window.
pub const RATE_WINDOW: Duration = Duration::from_secs(60);
/// Requests waiting at most (a new one past this is `429`).
pub const QUEUE_MAX: usize = 30;
/// A request not finished within this many hours is expired (the job skips it).
pub const WINDOW_HOURS: i64 = 72;
/// A stored analysis older than this (its `pit_cutoff`) is stale — the batch
/// producer's own default (`company_analysis.py --max-age-hours 20`).
pub const STALE_AFTER_HOURS: i64 = 20;
/// The job counts as not checking when its last check is older than this and
/// it is not in the middle of an analysis.
pub const WORKER_SILENT_AFTER_S: i64 = 180;
/// An analysis in progress longer than this no longer vouches for the job.
const RUNNING_VOUCH_S: i64 = 1_800;
/// How long a statement waits for the other side's write lock.
const BUSY_TIMEOUT: Duration = Duration::from_secs(2);

const HOUR_US: i64 = 3_600_000_000;
const SECOND_US: i64 = 1_000_000;

// ── the instrument a request may name ───────────────────────────────────────

/// `market` + `symbol` in the analysis producer's grammar
/// (`analyze_symbol_jobs.validate_analysis_symbol`), or why not.
pub fn requestable(market: &str, symbol: &str) -> Result<(&'static str, String), String> {
    let market = match market {
        "KR" => "KR",
        "US" => "US",
        _ => return Err("분석 요청은 국장(KR)·미장(US) 종목만".to_string()),
    };
    let trimmed = symbol.trim();
    let symbol = if market == "US" {
        trimmed.to_ascii_uppercase()
    } else {
        trimmed.to_string()
    };
    let valid = match market {
        // `_KR_SYMBOL_RE` `[0-9A-Z]{6}`: KRX short codes mix in letters since 2024 (`0009K0`).
        "KR" => {
            symbol.len() == 6
                && symbol
                    .bytes()
                    .all(|b| b.is_ascii_digit() || b.is_ascii_uppercase())
        }
        _ => {
            let bytes = symbol.as_bytes();
            (1..=6).contains(&bytes.len())
                && bytes[0].is_ascii_uppercase()
                && bytes[1..]
                    .iter()
                    .all(|b| b.is_ascii_uppercase() || matches!(b, b'.' | b'-'))
        }
    };
    if !valid {
        return Err(match market {
            "KR" => {
                "이 종목 코드는 분석을 요청할 수 없는 형식(국장은 숫자·영문 대문자 6자)".to_string()
            }
            _ => "이 종목 코드는 분석을 요청할 수 없는 형식(미장은 영문 대문자 1–6자)".to_string(),
        });
    }
    Ok((market, symbol))
}

/// `desk-analyze-<kr|us>-<symbol>-<UTC stamp>` (`.` of a class share → `_`).
fn request_id(market: &str, symbol: &str, at_us: i64) -> Option<String> {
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

// ── the queue ───────────────────────────────────────────────────────────────

/// Opens [`DB_FILE`] below `root`. `create` = make it (and its schema) when
/// absent — a POST; a read of an absent file is `None`. WAL, a busy timeout,
/// and the schema checked.
fn open(root: &Path, create: bool) -> Result<Option<Connection>, String> {
    let path = root.join(DB_FILE);
    if !create && !path.is_file() {
        return Ok(None);
    }
    let fail =
        |error: rusqlite::Error| format!("분석 요청 대기열({DB_FILE})을 열지 못함 — {error}");
    let flags = if create {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)
                .map_err(|error| format!("분석 요청 대기열 폴더를 만들지 못함 — {error}"))?;
        }
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE
    } else {
        OpenFlags::SQLITE_OPEN_READ_WRITE
    };
    let conn = Connection::open_with_flags(&path, flags | OpenFlags::SQLITE_OPEN_NO_MUTEX)
        .map_err(fail)?;
    conn.busy_timeout(BUSY_TIMEOUT).map_err(fail)?;
    if create {
        // PRAGMA journal_mode returns the resulting mode; a refusal must be loud.
        let mode: String = conn
            .query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))
            .map_err(fail)?;
        if !mode.eq_ignore_ascii_case("wal") {
            return Err(format!(
                "분석 요청 대기열이 WAL 로 열리지 않음(journal_mode = {mode})"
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
            "분석 요청 대기열의 형식이 {} — 이 표면은 {SCHEMA} 만 읽음",
            schema.as_deref().unwrap_or("없음")
        ));
    }
    Ok(Some(conn))
}

/// Where a request is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Waiting for the job.
    Queued,
    /// The job is analysing it.
    Running,
    /// The analysis was produced.
    Done,
    /// The job gave up on it (its reason).
    Failed,
    /// Not finished within [`WINDOW_HOURS`] — the job no longer takes it.
    Expired,
}

impl Phase {
    /// The wire name.
    pub const fn code(self) -> &'static str {
        match self {
            Phase::Queued => "QUEUED",
            Phase::Running => "RUNNING",
            Phase::Done => "DONE",
            Phase::Failed => "FAILED",
            Phase::Expired => "EXPIRED",
        }
    }
}

/// One request row as read.
#[derive(Clone, Debug)]
struct Row {
    request_id: String,
    phase: Phase,
    requested_at_us: i64,
    started_at_us: Option<i64>,
    completed_at_us: Option<i64>,
    detail: Option<String>,
    analysis_id: Option<String>,
}

/// The instrument's latest request, its place in line, the queue counts and
/// the job's row — one read snapshot.
struct Snapshot {
    latest: Option<Row>,
    position: Option<i64>,
    queued: i64,
    running: i64,
    worker: Option<Worker>,
}

struct Worker {
    checked_at_us: i64,
    current_started_at_us: Option<i64>,
}

fn phase_of(state: &str, requested_at_us: i64, now: i64) -> Option<Phase> {
    let expired = now - requested_at_us > WINDOW_HOURS * HOUR_US;
    Some(match state {
        "QUEUED" | "RUNNING" if expired => Phase::Expired,
        "QUEUED" => Phase::Queued,
        "RUNNING" => Phase::Running,
        "DONE" => Phase::Done,
        "FAILED" => Phase::Failed,
        "EXPIRED" => Phase::Expired,
        _ => return None,
    })
}

fn read_snapshot(
    conn: &Connection,
    market: &str,
    symbol: &str,
    now: i64,
) -> rusqlite::Result<Snapshot> {
    let tx = conn.unchecked_transaction()?;
    let since = now - WINDOW_HOURS * HOUR_US;
    let latest = tx
        .query_row(
            "SELECT request_id, state, requested_at_us, started_at_us, completed_at_us, detail, analysis_id
             FROM requests WHERE market = ?1 AND symbol = ?2
             ORDER BY requested_at_us DESC, request_id DESC LIMIT 1",
            params![market, symbol],
            |row| {
                let state: String = row.get(1)?;
                let requested_at_us: i64 = row.get(2)?;
                let Some(phase) = phase_of(&state, requested_at_us, now) else {
                    return Ok(None);
                };
                Ok(Some(Row {
                    request_id: row.get(0)?,
                    phase,
                    requested_at_us,
                    started_at_us: row.get(3)?,
                    completed_at_us: row.get(4)?,
                    detail: row.get(5)?,
                    analysis_id: row.get(6)?,
                }))
            },
        )
        .optional()?
        .flatten();
    let position = match &latest {
        Some(row) if row.phase == Phase::Queued => Some(tx.query_row(
            "SELECT COUNT(*) + 1 FROM requests WHERE state = 'QUEUED' AND requested_at_us >= ?1
             AND (requested_at_us < ?2 OR (requested_at_us = ?2 AND request_id < ?3))",
            params![since, row.requested_at_us, row.request_id],
            |r| r.get(0),
        )?),
        _ => None,
    };
    let (queued, running) = tx.query_row(
        "SELECT COALESCE(SUM(state = 'QUEUED'), 0), COALESCE(SUM(state = 'RUNNING'), 0)
         FROM requests WHERE state IN ('QUEUED', 'RUNNING') AND requested_at_us >= ?1",
        params![since],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let worker = tx
        .query_row(
            "SELECT checked_at_us, current_started_at_us FROM worker WHERE id = 1",
            [],
            |r| {
                Ok(Worker {
                    checked_at_us: r.get(0)?,
                    current_started_at_us: r.get(1)?,
                })
            },
        )
        .optional()?;
    tx.finish()?;
    Ok(Snapshot {
        latest,
        position,
        queued,
        running,
        worker,
    })
}

fn us_text(us: Option<i64>) -> Option<String> {
    us.and_then(rfc3339_micros)
}

fn request_value(row: &Row, position: Option<i64>) -> Value {
    let mut value = json!({
        "request_id": row.request_id,
        "state": row.phase.code(),
        "requested_at": rfc3339_micros(row.requested_at_us),
        "started_at": us_text(row.started_at_us),
        "completed_at": us_text(row.completed_at_us),
        "queue_position": position,
        "failure_reason": (row.phase == Phase::Failed).then(|| {
            row.detail
                .as_deref()
                .map(str::trim)
                .filter(|d| !d.is_empty())
                .unwrap_or("사유가 기록되지 않음")
                .to_string()
        }),
        "expired_blank_reason": (row.phase == Phase::Expired).then(|| format!(
            "요청 뒤 {WINDOW_HOURS}시간 안에 끝나지 않아 만료됨 — 다시 요청할 수 있음"
        )),
        "analysis_id": row.analysis_id,
    });
    reason_request(&mut value, row.phase);
    value
}

/// SB-52: why a request row's cells are blank in its phase ([`Phase`]) — a queued request has
/// not started, an unfinished one has no end and no analysis, only a queued one has a
/// position, an expired one was never taken.
fn reason_request(value: &mut Value, phase: Phase) {
    let code = phase.code();
    blank::reason_nulls(value, |key| match (key, phase) {
        ("started_at", Phase::Queued) => blank::not_ready(
            "대기 중(QUEUED) — 처리 작업이 아직 시작하지 않음",
            None,
            None,
            "",
        ),
        ("completed_at" | "analysis_id", Phase::Queued | Phase::Running) => {
            blank::not_ready(format!("{code} — 분석이 아직 끝나지 않음"), None, None, "")
        }
        ("queue_position", Phase::Queued) => blank::unjudgeable(
            "대기 중인데 대기열에서 이 요청의 순번을 찾지 못함",
            "분석 요청 대기열 analysis_requests",
            "순번 없음",
        ),
        ("queue_position", _) => {
            blank::not_applicable(format!("대기 중이 아님({code}) — 대기 순번 없음"))
        }
        ("analysis_id", _) => {
            blank::not_applicable(format!("{code} — 분석이 만들어지지 않아 분석 id 없음"))
        }
        ("started_at" | "completed_at", Phase::Expired) => blank::not_applicable(format!(
            "만료(EXPIRED) — {WINDOW_HOURS}시간 안에 처리되지 않음"
        )),
        _ => blank::unjudgeable(
            format!("분석 요청 행({code})에 {key} 값이 없음"),
            "분석 요청 대기열 analysis_requests",
            "값 없음",
        ),
    });
}

/// The processing job's last check: `{checked_at, silent, blank_reason}`.
fn worker_value(worker: Option<&Worker>, now: i64) -> Value {
    let Some(worker) = worker else {
        return json!({
            "checked_at": null,
            "silent": true,
            "blank_reason": "분석 처리 작업이 아직 한 번도 확인되지 않음 — 요청은 작업이 돌 때 처리됨",
        });
    };
    let busy = worker
        .current_started_at_us
        .is_some_and(|at| now - at <= RUNNING_VOUCH_S * SECOND_US);
    let fresh = now - worker.checked_at_us <= WORKER_SILENT_AFTER_S * SECOND_US;
    let silent = !(busy || fresh);
    json!({
        "checked_at": rfc3339_micros(worker.checked_at_us),
        "silent": silent,
        "blank_reason": silent.then(|| format!(
            "분석 처리 작업이 {} 뒤로 확인되지 않음 — 요청은 대기열에 남아 있음",
            kst_text_or_raw(worker.checked_at_us)
        )),
    })
}

// ── the stored analysis ─────────────────────────────────────────────────────

/// `text` (Python `isoformat`, or RFC 3339, with an offset) as RFC 3339
/// micros UTC and its instant.
fn instant(value: Option<&Value>) -> Option<(String, i64)> {
    let (us, aware) = fromisoformat_utc(value?.as_str()?)?;
    if !aware {
        return None;
    }
    Some((rfc3339_micros(us)?, us))
}

/// Whether the instrument needs an analysis: missing, unreadable, or older
/// than [`STALE_AFTER_HOURS`]. The one place that knows where the analysis is
/// stored (today the instrument page's own file).
fn stored_value(root: &Path, market: &'static str, symbol: &str, now: i64) -> (Value, SourceFile) {
    let inst = analysis::Instrument {
        market,
        symbol: symbol.to_string(),
    };
    let needs = |status: &str, cutoff: Option<String>, reason: Option<String>| {
        json!({
            "status": status,
            "pit_cutoff": cutoff,
            "stale_after_hours": STALE_AFTER_HOURS,
            "needs_request": status != "FRESH",
            "blank_reason": reason,
        })
    };
    match overview::load(root, &inst) {
        Ok((overview::Stored::Missing, file)) => (
            needs(
                "MISSING",
                None,
                Some("아직 만들어진 종목분석 없음".to_string()),
            ),
            file,
        ),
        Ok((overview::Stored::Unreadable(reason), file)) => (
            needs(
                "UNREADABLE",
                None,
                Some(format!("저장된 종목분석을 읽을 수 없음 — {reason}")),
            ),
            file,
        ),
        Ok((overview::Stored::Loaded(doc), file)) => match instant(doc.get("pit_cutoff")) {
            None => (
                needs(
                    "UNREADABLE",
                    None,
                    Some("저장된 종목분석에 기준 시각(pit_cutoff)이 없음".to_string()),
                ),
                file,
            ),
            Some((cutoff, at)) if now - at > STALE_AFTER_HOURS * HOUR_US => (
                needs(
                    "STALE",
                    Some(cutoff),
                    Some(format!(
                        "분석 기준 시각이 {STALE_AFTER_HOURS}시간보다 오래됨"
                    )),
                ),
                file,
            ),
            Some((cutoff, _)) => (needs("FRESH", Some(cutoff), None), file),
        },
        Err(_) => (
            needs(
                "UNREADABLE",
                None,
                Some("저장된 종목분석을 지금 읽지 못함(잠시 뒤 다시)".to_string()),
            ),
            SourceFile {
                name: "company_analysis",
                path: overview::relative_path(&inst),
                mtime: None,
                status: SourceStatus::Unreadable,
                blank_reason: Some("읽기 실패 — 잠시 뒤 다시".to_string()),
            },
        ),
    }
}

// ── the model ───────────────────────────────────────────────────────────────

fn limits() -> Value {
    json!({
        "rate_max": RATE_MAX,
        "rate_window_ms": RATE_WINDOW.as_millis() as u64,
        "queue_max": QUEUE_MAX,
        "body_max_bytes": BODY_MAX,
        "window_hours": WINDOW_HOURS,
    })
}

/// `ui.analysis_request.v1` `data` and files for one instrument.
fn model(
    state: &AppState,
    root: &Path,
    market: &'static str,
    symbol: &str,
    grammar: Result<(), String>,
    answer: Option<&str>,
    now: i64,
) -> Result<(Value, Vec<SourceFile>), String> {
    let snapshot = match open(root, false)? {
        Some(conn) => Some(
            read_snapshot(&conn, market, symbol, now)
                .map_err(|error| format!("분석 요청 대기열을 읽지 못함 — {error}"))?,
        ),
        None => None,
    };
    let (stored, stored_file) = stored_value(root, market, symbol, now);
    let blank = grammar.err();
    let data = json!({
        "market": market,
        "symbol": symbol,
        "requestable": blank.is_none(),
        "blank_reason": blank,
        "csrf_token": blank.is_none().then(|| state.commands.token().to_string()),
        "stored": stored,
        "request": snapshot.as_ref().and_then(|s| s.latest.as_ref().map(|row| request_value(row, s.position))),
        "request_blank_reason": match &snapshot {
            None => Some(blank::not_applicable("분석 요청 대기열 없음 — 아직 아무 요청도 없음")),
            Some(s) if s.latest.is_none() => Some(blank::not_applicable(format!(
                "이 종목({market} {symbol})으로 들어온 분석 요청이 대기열에 없음"
            ))),
            Some(_) => None,
        },
        "queue": {
            "queued": snapshot.as_ref().map_or(0, |s| s.queued),
            "running": snapshot.as_ref().map_or(0, |s| s.running),
            "window_hours": WINDOW_HOURS,
        },
        "worker": worker_value(snapshot.as_ref().and_then(|s| s.worker.as_ref()), now),
        "answer": answer,
        "answer_blank_reason": answer.is_none().then(|| {
            blank::not_applicable("조회 응답 — 요청을 보낸 응답에만 접수 답(answer)이 있음")
        }),
        "limits": limits(),
    });
    let queue_file = SourceFile {
        name: "analysis_requests",
        path: DB_FILE.to_string(),
        mtime: None,
        status: if snapshot.is_some() {
            SourceStatus::Ok
        } else {
            SourceStatus::Missing
        },
        blank_reason: snapshot
            .is_none()
            .then(|| "분석 요청 대기열 없음 — 아직 요청이 없음".to_string()),
    };
    Ok((data, vec![stored_file, queue_file]))
}

// ── writing a request ──────────────────────────────────────────────────────

/// The POST's rate window, below `root`.
#[derive(Debug)]
pub struct Requests {
    root: PathBuf,
    posts: Mutex<VecDeque<Instant>>,
}

impl Requests {
    /// Requests below `root` (the `--repo-root`).
    pub fn new(root: &Path) -> Requests {
        Requests {
            root: root.to_path_buf(),
            posts: Mutex::new(VecDeque::new()),
        }
    }

    fn rate(&self) -> Result<(), Refused> {
        let mut posts = self.posts.lock().unwrap_or_else(PoisonError::into_inner);
        let now = Instant::now();
        while posts
            .front()
            .is_some_and(|at| now.duration_since(*at) >= RATE_WINDOW)
        {
            posts.pop_front();
        }
        if posts.len() >= RATE_MAX {
            return Err(Refused(
                StatusCode::TOO_MANY_REQUESTS,
                "RATE_LIMITED",
                format!(
                    "분석 요청은 {}초에 {RATE_MAX}번까지 — 잠시 뒤 다시",
                    RATE_WINDOW.as_secs()
                ),
            ));
        }
        posts.push_back(now);
        Ok(())
    }

    /// Merges into the instrument's active request or queues a new one, in
    /// one write transaction. Blocking.
    fn submit(&self, market: &'static str, symbol: &str) -> Result<&'static str, Refused> {
        let unavailable = |message: String| {
            Refused(
                StatusCode::SERVICE_UNAVAILABLE,
                "QUEUE_UNAVAILABLE",
                message,
            )
        };
        let sql =
            |error: rusqlite::Error| unavailable(format!("분석 요청 대기열에 쓰지 못함 — {error}"));
        let mut conn = open(&self.root, true)?
            .ok_or_else(|| unavailable("분석 요청 대기열을 만들지 못함".to_string()))?;
        let now = now_us();
        let since = now - WINDOW_HOURS * HOUR_US;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(sql)?;
        // A request the job never finished within the window no longer holds
        // the instrument's one active slot.
        tx.execute(
            "UPDATE requests SET state = 'EXPIRED', completed_at_us = ?1
             WHERE market = ?2 AND symbol = ?3 AND state IN ('QUEUED', 'RUNNING') AND requested_at_us < ?4",
            params![now, market, symbol, since],
        )
        .map_err(sql)?;
        let active: Option<String> = tx
            .query_row(
                "SELECT request_id FROM requests
                 WHERE market = ?1 AND symbol = ?2 AND state IN ('QUEUED', 'RUNNING')",
                params![market, symbol],
                |row| row.get(0),
            )
            .optional()
            .map_err(sql)?;
        if active.is_some() {
            tx.commit().map_err(sql)?;
            return Ok("MERGED");
        }
        let waiting: i64 = tx
            .query_row(
                "SELECT COUNT(*) FROM requests WHERE state = 'QUEUED' AND requested_at_us >= ?1",
                params![since],
                |row| row.get(0),
            )
            .map_err(sql)?;
        if waiting >= QUEUE_MAX as i64 {
            tx.commit().map_err(sql)?;
            return Err(Refused(
                StatusCode::TOO_MANY_REQUESTS,
                "QUEUE_FULL",
                format!("기다리는 분석 요청이 {QUEUE_MAX}건 — 앞의 요청이 끝난 뒤 다시"),
            ));
        }
        // Never the instant of the instrument's latest request (ids stay unique).
        let latest: Option<i64> = tx
            .query_row(
                "SELECT MAX(requested_at_us) FROM requests WHERE market = ?1 AND symbol = ?2",
                params![market, symbol],
                |row| row.get(0),
            )
            .map_err(sql)?;
        let at = latest.map_or(now, |latest| now.max(latest + 1));
        let id = request_id(market, symbol, at).ok_or_else(|| {
            Refused(
                StatusCode::INTERNAL_SERVER_ERROR,
                "CLOCK",
                "시각을 적지 못함".to_string(),
            )
        })?;
        tx.execute(
            "INSERT INTO requests (request_id, market, symbol, state, requested_at_us)
             VALUES (?1, ?2, ?3, 'QUEUED', ?4)",
            params![id, market, symbol, at],
        )
        .map_err(sql)?;
        tx.commit().map_err(sql)?;
        Ok("CREATED")
    }
}

impl From<String> for Refused {
    fn from(message: String) -> Refused {
        Refused(
            StatusCode::SERVICE_UNAVAILABLE,
            "QUEUE_UNAVAILABLE",
            message,
        )
    }
}

// ── routes ───────────────────────────────────────────────────────────────────

/// The two routes, merged into the server's router.
pub fn routes() -> Router<AppState> {
    Router::new().route(
        "/api/v1/analysis/request",
        get(status_route).post(post_route),
    )
}

fn no_store(mut response: Response) -> Response {
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

async fn reply(
    state: AppState,
    market: &'static str,
    symbol: String,
    grammar: Result<(), String>,
    answer: Option<&'static str>,
    status: StatusCode,
    headers: &HeaderMap,
) -> Response {
    let reading = state.clone();
    let built = tokio::task::spawn_blocking(move || {
        let now = now_us();
        let root = reading.analysis_requests.root.clone();
        model(&reading, &root, market, &symbol, grammar, answer, now).map(|(data, files)| {
            Published::build_kind(
                SOURCE_KIND,
                MODEL,
                &data,
                &files,
                now,
                String::new(),
                Effort::Dynamic,
            )
        })
    })
    .await;
    match built {
        Ok(Ok(published)) => {
            let mut response = no_store(respond(&published, headers));
            if response.status() == StatusCode::OK {
                *response.status_mut() = status;
            }
            response
        }
        Ok(Err(message)) => {
            let mut response = json_error(
                StatusCode::SERVICE_UNAVAILABLE,
                "ANALYSIS_REQUEST_RETRY",
                &message,
            );
            response
                .headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from_static("1"));
            response
        }
        Err(_) => json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "ANALYSIS_REQUEST_TASK_FAILED",
            "analysis request task failed",
        ),
    }
}

type QueryPairs = Result<Query<Vec<(String, String)>>, QueryRejection>;

async fn status_route(
    State(state): State<AppState>,
    headers: HeaderMap,
    query: QueryPairs,
) -> Response {
    let Ok(Query(pairs)) = query else {
        return json_error(
            StatusCode::BAD_REQUEST,
            "INVALID_QUERY",
            "query string is not form-encoded",
        );
    };
    let inst = match analysis::instrument(
        analysis::last(&pairs, "market"),
        analysis::last(&pairs, "symbol"),
    ) {
        Ok(inst) => inst,
        Err(super::runtime::Refused::Invalid(code, message)) => {
            return json_error(StatusCode::UNPROCESSABLE_ENTITY, code, &message);
        }
        Err(_) => {
            return json_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "INVALID_SYMBOL",
                "market·symbol 이 맞지 않음",
            );
        }
    };
    // An instrument outside the producer's grammar is still answered (its
    // stored analysis, if any) with why it cannot be requested.
    let (symbol, grammar) = match requestable(inst.market, &inst.symbol) {
        Ok((_, symbol)) => (symbol, Ok(())),
        Err(why) => (inst.symbol.clone(), Err(why)),
    };
    reply(
        state,
        inst.market,
        symbol,
        grammar,
        None,
        StatusCode::OK,
        &headers,
    )
    .await
}

/// A POST body.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Body {
    market: String,
    symbol: String,
}

async fn post_route(State(state): State<AppState>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let headers = parts.headers;
    if let Err(refused) = check_headers(&state.commands, &headers) {
        return refused.response();
    }
    if let Err(refused) = state.analysis_requests.rate() {
        let mut response = refused.response();
        response
            .headers_mut()
            .insert(header::RETRY_AFTER, HeaderValue::from_static("60"));
        return response;
    }
    let Ok(bytes) = axum::body::to_bytes(body, BODY_MAX).await else {
        return Refused(
            StatusCode::PAYLOAD_TOO_LARGE,
            "BODY_TOO_LARGE",
            format!("본문은 {BODY_MAX}바이트까지"),
        )
        .response();
    };
    let body: Body = match serde_json::from_slice(&bytes) {
        Ok(body) => body,
        Err(error) => {
            return json_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "INVALID_BODY",
                &format!("본문은 {{market, symbol}} 만 — {error}"),
            );
        }
    };
    let (market, symbol) = match requestable(&body.market, &body.symbol) {
        Ok(found) => found,
        Err(why) => {
            return json_error(StatusCode::UNPROCESSABLE_ENTITY, "INVALID_SYMBOL", &why);
        }
    };
    let requests = Arc::clone(&state.analysis_requests);
    let asked = symbol.clone();
    let decided = tokio::task::spawn_blocking(move || requests.submit(market, &asked)).await;
    let (outcome, status) = match decided {
        Ok(Ok("CREATED")) => ("CREATED", StatusCode::ACCEPTED),
        Ok(Ok(_)) => ("MERGED", StatusCode::OK),
        Ok(Err(refused)) => {
            let mut response = refused.response();
            if response.status() == StatusCode::TOO_MANY_REQUESTS {
                response
                    .headers_mut()
                    .insert(header::RETRY_AFTER, HeaderValue::from_static("60"));
            }
            return response;
        }
        Err(_) => {
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "ANALYSIS_REQUEST_TASK_FAILED",
                "analysis request task failed",
            );
        }
    };
    reply(
        state,
        market,
        symbol,
        Ok(()),
        Some(outcome),
        status,
        &headers,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_producer_grammar_is_the_request_grammar() {
        assert_eq!(requestable("US", " intc ").unwrap(), ("US", "INTC".into()));
        assert_eq!(requestable("US", "BRK.B").unwrap().1, "BRK.B");
        assert_eq!(requestable("KR", "005930").unwrap().1, "005930");
        assert_eq!(requestable("KR", "0009K0").unwrap().1, "0009K0");
        for (market, bad) in [
            ("KR", "0059a0"),
            ("KR", "5930"),
            ("US", "ABCDEFG"),
            ("US", "1ABC"),
            ("US", "A/B"),
            ("JP", "7203"),
        ] {
            assert!(requestable(market, bad).is_err(), "{market}:{bad}");
        }
    }

    #[test]
    fn a_request_id_names_its_instrument_and_instant() {
        assert_eq!(
            request_id("US", "BRK.B", 1_790_380_800_123_456).as_deref(),
            Some("desk-analyze-us-BRK_B-20260926T000000123456Z")
        );
    }

    /// Two POSTs of one instrument that race past the server's own checks
    /// still leave one active row: the partial unique index refuses the
    /// second.
    #[test]
    fn the_schema_holds_one_active_request_per_instrument() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(DDL).unwrap();
        let insert = |id: &str, state: &str| {
            conn.execute(
                "INSERT INTO requests (request_id, market, symbol, state, requested_at_us)
                 VALUES (?1, 'US', 'INTC', ?2, 1)",
                params![id, state],
            )
        };
        insert("a", "QUEUED").unwrap();
        assert!(insert("b", "QUEUED").is_err());
        assert!(insert("c", "RUNNING").is_err());
        insert("d", "DONE").unwrap();
        insert("e", "FAILED").unwrap();
        assert!(
            insert("f", "PENDING").is_err(),
            "the state vocabulary is closed"
        );
    }
}
