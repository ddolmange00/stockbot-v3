//! Prepared answers (FIX-1025 E12, 정민님 2026-10-20 "후보·점수·시나리오 장전 1회, 장중 진입선만"): the
//! instrument page's plan (`ui.symbol_plan.v1`), outlook (`ui.instrument_outlook.v1`) and scenario
//! (`ui.scenario_request.v1`) of an instrument **the runner holds no open candidate of** are
//! computed once before the session by one batch job — the same functions the routes ran per
//! request (`symbol_plan::read`, `outlook::outlook`, `scenario::read`: the same kernels, the same
//! lake, the same active packages) — and the routes read the stored answer. Nothing is computed
//! for such an instrument at request time, and there is no compute fallback: an instrument the
//! batch did not answer is `NOT_READY` with which batch and why.
//!
//! # Who reads what
//!
//! | the runner, now | route answer |
//! |---|---|
//! | holds an open candidate on the instrument (`ui.runtime_instrument.v1` `open`, any package) | computed at request time on the runner's candidate scenario (`basis.coordinates = RUNNER_CANDIDATE`) — the runner's own scenario, which moves within the session |
//! | holds none | the batch's stored answer (`prepared.basis = PREMARKET_BATCH`, `prepared.computed_at`, `prepared.run_started_at`) with the identity block read now (names, runner universe) |
//! | holds none, the batch answer was computed on a runner candidate since closed | `NOT_READY` `PREPARED_RUNNER_CLOSED` — the stored coordinates were the runner's, not the instrument's own pattern; the next batch draws them |
//! | holds none, no stored answer | `NOT_READY` `PREPARED_NOT_READY` — the batch never ran for the market, did not reach the instrument (no daily lane at the batch), or the file is unreadable, said in words |
//!
//! The chart's and the quick drawer's `setups` (kind `SETUPS`, `chart::setups::KeptSetups`) are the
//! batch's for **every** instrument, held or not — the runner's candidate carries no geometry —
//! and drawn only while their inputs' digest is the bars' now (`PREPARED_STALE` otherwise).
//!
//! # The file
//!
//! `data/state/desk_prepared.sqlite` (WAL; the desk's own file, read `?mode=ro` per request):
//! `prepared(market, symbol, kind, computed_at_us, body)` — `body` = deflate of
//! `{"data": …, "files": […]}` (the answer as its route built it); `runs(market, started_at_us,
//! finished_at_us, names, answered, failed, rule)`. The batch upserts row by row (a reader sees
//! a whole row, old or new), records the run, drops the market's rows it did not answer this
//! time, and truncates the WAL.
//!
//! # The batch
//!
//! `stock-surface desk-prepare --repo-root R --runtime-state S --shadow-config C --market KR|US
//! [--symbols A,B]`: every instrument with a daily lane in the lake's newest two `D1` months (the
//! names the desk can open), after warming the lake's daily index whole (a request-time read
//! that found months still loading would answer on partial history — the batch never does).
//! Run through `scripts/ops/data_jobs/data-job.cmd` so its run shows on the status board (E14).

use std::collections::{BTreeSet, HashSet};
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{Mutex, OnceLock};

use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde_json::{Map, Value, json};

use super::analysis::{self, Instrument, InstrumentReads};
use super::briefing::NameIndex;
use super::envelope::SourceFile;
use super::runtime::{Answer, RuntimeConfig};
use crate::legacy_import::SourceStatus;

/// Rule version of the prepared answers (bump on any change of what is stored or served).
pub const PREPARED_RULE: &str = "desk-prepared.2026-10-25.2";
/// The file, below the repository root.
pub const DB_FILE: &str = "data/state/desk_prepared.sqlite";
/// The file's schema (`meta.schema`).
pub const SCHEMA: &str = "desk_prepared.v2";
/// The basis of a stored answer.
pub const PREMARKET_BATCH: &str = "PREMARKET_BATCH";
/// The basis of an answer computed at request time on the runner's candidate.
pub const RUNNER_LIVE: &str = "RUNNER_LIVE";

const BUSY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

const DDL: &str = "
CREATE TABLE IF NOT EXISTS meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
INSERT OR IGNORE INTO meta(key, value) VALUES ('schema', 'desk_prepared.v2');
CREATE TABLE IF NOT EXISTS prepared(
    market TEXT NOT NULL CHECK (market IN ('KR', 'US')),
    symbol TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('PLAN', 'OUTLOOK', 'SCENARIO', 'SETUPS')),
    computed_at_us INTEGER NOT NULL,
    run_started_at_us INTEGER NOT NULL,
    body BLOB NOT NULL,
    PRIMARY KEY (market, symbol, kind)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS runs(
    market TEXT PRIMARY KEY CHECK (market IN ('KR', 'US')),
    started_at_us INTEGER NOT NULL,
    finished_at_us INTEGER,
    names INTEGER NOT NULL,
    answered INTEGER NOT NULL,
    failed INTEGER NOT NULL,
    rule TEXT NOT NULL,
    -- Each kind's summed wall time over the run, ms (a JSON object by kind code) — the batch's
    -- cost by answer, measured on every run (the scale test reads it).
    kind_ms TEXT NOT NULL DEFAULT '{}'
);
";

/// A prepared answer's route.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// `ui.symbol_plan.v1` (`symbol_plan::read`).
    Plan,
    /// `ui.instrument_outlook.v1` facts (`outlook::outlook`, before its summary and token).
    Outlook,
    /// `ui.scenario_request.v1` (`scenario::read`).
    Scenario,
    /// The chart's and the quick drawer's `setups` judgement (`chart::setups::KeptSetups`) — of
    /// **every** instrument, the runner's candidates too: the runner's candidate carries E / X / H
    /// but no geometry, and the chart joins it per request (`join_runner`).
    Setups,
}

impl Kind {
    /// Every kind, in the batch's order.
    pub const ALL: [Kind; 4] = [Kind::Plan, Kind::Outlook, Kind::Scenario, Kind::Setups];

    /// The stored code.
    pub const fn code(self) -> &'static str {
        match self {
            Kind::Plan => "PLAN",
            Kind::Outlook => "OUTLOOK",
            Kind::Scenario => "SCENARIO",
            Kind::Setups => "SETUPS",
        }
    }

    /// The answer in words (a reason's subject).
    const fn word(self) -> &'static str {
        match self {
            Kind::Plan => "종목 계획",
            Kind::Outlook => "종목 전망",
            Kind::Scenario => "시나리오",
            Kind::Setups => "차트 셋업",
        }
    }
}

/// One stored answer.
#[derive(Clone, Debug, PartialEq)]
pub struct Prepared {
    pub data: Value,
    pub files: Vec<SourceFile>,
    pub computed_at_us: i64,
    pub run_started_at_us: i64,
}

/// The last run of a market.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    pub started_at_us: i64,
    pub finished_at_us: Option<i64>,
    pub names: i64,
    pub answered: i64,
    pub failed: i64,
}

fn open(root: &Path, write: bool) -> Result<Option<Connection>, String> {
    let path = root.join(DB_FILE);
    let fail = |error: rusqlite::Error| format!("장전 계산 파일({DB_FILE})을 열지 못함 — {error}");
    let flags = if write {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)
                .map_err(|error| format!("장전 계산 폴더를 만들지 못함 — {error}"))?;
        }
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE
    } else {
        if !path.is_file() {
            return Ok(None);
        }
        OpenFlags::SQLITE_OPEN_READ_ONLY
    };
    let conn = Connection::open_with_flags(&path, flags | OpenFlags::SQLITE_OPEN_NO_MUTEX)
        .map_err(fail)?;
    conn.busy_timeout(BUSY_TIMEOUT).map_err(fail)?;
    if write {
        let mode: String = conn
            .query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))
            .map_err(fail)?;
        if !mode.eq_ignore_ascii_case("wal") {
            return Err(format!(
                "장전 계산 파일이 WAL 로 열리지 않음(journal_mode = {mode})"
            ));
        }
        // A file of an older schema holds the batch's own derived answers only: they go, and
        // this run answers again (the readers refuse the old schema until then).
        let held: Option<String> = conn
            .query_row(
                "SELECT value FROM meta WHERE key = 'schema'
                 AND EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'meta')",
                [],
                |row| row.get(0),
            )
            .optional()
            .or_else(|error| match error {
                rusqlite::Error::SqliteFailure(..) => Ok(None),
                other => Err(other),
            })
            .map_err(fail)?;
        if held.as_deref().is_some_and(|held| held != SCHEMA) {
            conn.execute_batch(
                "DROP TABLE IF EXISTS prepared; DROP TABLE IF EXISTS runs; DELETE FROM meta WHERE key = 'schema';",
            )
            .map_err(fail)?;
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
            "장전 계산 파일의 형식이 {} — {SCHEMA} 만 읽음",
            schema.as_deref().unwrap_or("없음")
        ));
    }
    Ok(Some(conn))
}

/// A source name kept for the process (stored answers name their files by text; a
/// `SourceFile` names them `&'static`) — the set of names is the routes' few.
fn interned(name: &str) -> &'static str {
    static NAMES: OnceLock<Mutex<HashSet<&'static str>>> = OnceLock::new();
    let mut held = NAMES
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(kept) = held.get(name) {
        return kept;
    }
    let kept: &'static str = Box::leak(name.to_owned().into_boxed_str());
    held.insert(kept);
    kept
}

fn status_of(code: &str) -> SourceStatus {
    match code {
        "OK" => SourceStatus::Ok,
        "MISSING" => SourceStatus::Missing,
        "STALE" => SourceStatus::Stale,
        _ => SourceStatus::Unreadable,
    }
}

fn file_value(file: &SourceFile) -> Value {
    json!({
        "name": file.name,
        "path": file.path,
        "mtime": file.mtime,
        "status": file.status.code(),
        "blank_reason": file.blank_reason,
    })
}

fn file_of(value: &Value) -> Option<SourceFile> {
    Some(SourceFile {
        name: interned(value.get("name")?.as_str()?),
        path: value.get("path")?.as_str()?.to_owned(),
        mtime: value
            .get("mtime")
            .and_then(Value::as_str)
            .map(str::to_owned),
        status: status_of(value.get("status")?.as_str()?),
        blank_reason: value
            .get("blank_reason")
            .and_then(Value::as_str)
            .map(str::to_owned),
    })
}

fn pack(data: &Value, files: &[SourceFile]) -> Result<Vec<u8>, String> {
    let body = json!({"data": data, "files": files.iter().map(file_value).collect::<Vec<_>>()});
    let bytes = serde_json::to_vec(&body).map_err(|error| error.to_string())?;
    let mut encoder =
        flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
    encoder
        .write_all(&bytes)
        .and_then(|()| encoder.finish())
        .map_err(|error| error.to_string())
}

fn unpack(body: &[u8]) -> Result<(Value, Vec<SourceFile>), String> {
    let mut bytes = Vec::new();
    flate2::read::DeflateDecoder::new(body)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("저장된 답을 풀지 못함 — {error}"))?;
    let mut body: Value =
        serde_json::from_slice(&bytes).map_err(|error| format!("저장된 답 형식 — {error}"))?;
    let files = body
        .get("files")
        .and_then(Value::as_array)
        .map(|files| files.iter().filter_map(file_of).collect())
        .unwrap_or_default();
    Ok((body["data"].take(), files))
}

/// The stored `kind` answer of `market:symbol`, `Ok(None)` = none stored (or no file).
pub fn read(
    root: &Path,
    market: &str,
    symbol: &str,
    kind: Kind,
) -> Result<Option<Prepared>, String> {
    let Some(conn) = open(root, false)? else {
        return Ok(None);
    };
    let row: Option<(i64, i64, Vec<u8>)> = conn
        .query_row(
            "SELECT computed_at_us, run_started_at_us, body FROM prepared
             WHERE market = ?1 AND symbol = ?2 AND kind = ?3",
            params![market, symbol, kind.code()],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()
        .map_err(|error| format!("장전 계산 파일을 읽지 못함 — {error}"))?;
    let Some((computed_at_us, run_started_at_us, body)) = row else {
        return Ok(None);
    };
    let (data, files) = unpack(&body)?;
    Ok(Some(Prepared {
        data,
        files,
        computed_at_us,
        run_started_at_us,
    }))
}

/// The last run of `market`, `Ok(None)` = never ran (or no file).
pub fn last_run(root: &Path, market: &str) -> Result<Option<Run>, String> {
    let Some(conn) = open(root, false)? else {
        return Ok(None);
    };
    conn.query_row(
        "SELECT started_at_us, finished_at_us, names, answered, failed FROM runs WHERE market = ?1",
        params![market],
        |row| {
            Ok(Run {
                started_at_us: row.get(0)?,
                finished_at_us: row.get(1)?,
                names: row.get(2)?,
                answered: row.get(3)?,
                failed: row.get(4)?,
            })
        },
    )
    .optional()
    .map_err(|error| format!("장전 계산 파일을 읽지 못함 — {error}"))
}

fn rfc3339(at_us: i64) -> Value {
    chrono::DateTime::<chrono::Utc>::from_timestamp_micros(at_us).map_or(Value::Null, |at| {
        json!(at.to_rfc3339_opts(chrono::SecondsFormat::Micros, true))
    })
}

/// Whether the runner holds an open candidate on `inst` now (any package —
/// `ui.runtime_instrument.v1` `open`). A runner that cannot be read holds none here: the stored
/// answer is the instrument's own, and the route says the runner was not read.
pub fn runner_holds(
    config: &RuntimeConfig,
    names: &NameIndex,
    inst: &Instrument,
    now_us: i64,
) -> bool {
    analysis::bot::read_detailed(config, names, inst, now_us, false)
        .ok()
        .and_then(|read| {
            read.data
                .get("open")
                .and_then(Value::as_array)
                .map(|open| !open.is_empty())
        })
        .unwrap_or(false)
}

/// The file entry of the prepared file for an answer.
fn prepared_file(status: SourceStatus, reason: Option<String>) -> SourceFile {
    SourceFile {
        name: "desk_prepared",
        path: DB_FILE.to_owned(),
        mtime: None,
        status,
        blank_reason: reason,
    }
}

/// Why `market:symbol` has no stored `kind` answer, in words (`PREPARED_NOT_READY`).
pub(crate) fn missing_reason(
    root: &Path,
    market: &str,
    symbol: &str,
    kind: Kind,
    read: Result<(), String>,
) -> String {
    if let Err(why) = read {
        return format!("{} 장전 계산을 읽지 못함 — {why}", kind.word());
    }
    let word = if market == "KR" { "국장" } else { "미장" };
    match last_run(root, market) {
        Err(why) => format!("{} 장전 계산을 읽지 못함 — {why}", kind.word()),
        Ok(None) => format!(
            "{word} 장전 계산이 아직 한 번도 돌지 않음 — {} 은 장전 배치(데스크 장전 계산 예약 작업)가 미리 계산함",
            kind.word()
        ),
        Ok(Some(run)) if run.finished_at_us.is_none() => format!(
            "{word} 장전 계산이 지금 도는 중({} 시작) — {symbol} 은 아직 계산 전",
            rfc3339(run.started_at_us).as_str().unwrap_or("시각 없음")
        ),
        Ok(Some(run)) => format!(
            "{word} 장전 계산({} 시작, {}종목 중 {}종목 계산)에 {symbol} 이 없음 — 그때 레이크 일봉에 이 종목이 없었거나 계산이 실패함",
            rfc3339(run.started_at_us).as_str().unwrap_or("시각 없음"),
            run.names,
            run.answered
        ),
    }
}

/// The route's answer of `inst`: computed now by `live` when the runner holds a candidate on it,
/// else the stored answer with the identity read now (`identity`), else `not_ready(code,
/// reason)` — the route's own NOT_READY shape (module doc, "Who reads what").
pub fn serve(
    root: &Path,
    inst: &Instrument,
    kind: Kind,
    runner_holds: bool,
    identity: impl FnOnce() -> Map<String, Value>,
    live: impl FnOnce() -> Answer,
    not_ready: impl FnOnce(&str, String) -> Value,
) -> Answer {
    if runner_holds {
        let (mut data, files) = live()?;
        if let Value::Object(map) = &mut data {
            map.insert(
                "prepared".into(),
                json!({"basis": RUNNER_LIVE, "rule": PREPARED_RULE}),
            );
        }
        return Ok((data, files));
    }
    match read(root, inst.market, &inst.symbol, kind) {
        Ok(Some(stored)) => {
            let coordinates = stored
                .data
                .get("basis")
                .and_then(|basis| basis.get("coordinates"))
                .and_then(Value::as_str);
            if coordinates == Some("RUNNER_CANDIDATE") {
                let reason = format!(
                    "장전 계산({}) 때는 러너 후보였고 지금은 후보가 닫힘 — 저장된 좌표는 러너 후보의 것이라 보이지 않음, 다음 장전 계산이 종목 자체 패턴으로 그림",
                    rfc3339(stored.computed_at_us)
                        .as_str()
                        .unwrap_or("시각 없음")
                );
                return Ok((
                    not_ready("PREPARED_RUNNER_CLOSED", reason.clone()),
                    vec![prepared_file(SourceStatus::Ok, None)],
                ));
            }
            let mut data = stored.data;
            if let Value::Object(map) = &mut data {
                for (key, value) in identity() {
                    map.insert(key, value);
                }
                map.insert(
                    "prepared".into(),
                    json!({
                        "basis": PREMARKET_BATCH,
                        "rule": PREPARED_RULE,
                        "computed_at": rfc3339(stored.computed_at_us),
                        "run_started_at": rfc3339(stored.run_started_at_us),
                    }),
                );
            }
            let mut files = stored.files;
            files.push(prepared_file(SourceStatus::Ok, None));
            Ok((data, files))
        }
        other => {
            let read = other.map(|_| ());
            let status = if read.is_err() {
                SourceStatus::Unreadable
            } else {
                SourceStatus::Missing
            };
            let reason = missing_reason(root, inst.market, &inst.symbol, kind, read);
            Ok((
                not_ready("PREPARED_NOT_READY", reason.clone()),
                vec![prepared_file(status, Some(reason))],
            ))
        }
    }
}

// ── the batch ───────────────────────────────────────────────────────────────

const USAGE: &str = "stock-surface desk-prepare --repo-root <dir> --market KR|US [--runtime-state <dir>]... [--shadow-config <file>]... [--symbols A,B]";

struct Args {
    root: PathBuf,
    market: &'static str,
    runtime: RuntimeConfig,
    symbols: Option<Vec<String>>,
}

fn parse_args(args: impl IntoIterator<Item = String>) -> Result<Args, String> {
    let mut root = None;
    let mut market = None;
    let mut runtime = RuntimeConfig::default();
    let mut symbols = None;
    let mut args = args.into_iter();
    while let Some(flag) = args.next() {
        let mut value = || args.next().ok_or(format!("{flag} 값 없음; {USAGE}"));
        match flag.as_str() {
            "--repo-root" => root = Some(PathBuf::from(value()?)),
            "--market" => {
                market = Some(match value()?.as_str() {
                    "KR" => "KR",
                    "US" => "US",
                    other => return Err(format!("--market 은 KR 또는 US (받은 {other}); {USAGE}")),
                });
            }
            "--runtime-state" => runtime.state_dirs.push(PathBuf::from(value()?)),
            "--shadow-config" => runtime.shadow_configs.push(PathBuf::from(value()?)),
            "--symbols" => {
                symbols = Some(
                    value()?
                        .split(',')
                        .map(|s| s.trim().to_uppercase())
                        .filter(|s| !s.is_empty())
                        .collect(),
                );
            }
            other => return Err(format!("알 수 없는 인자 {other}; {USAGE}")),
        }
    }
    Ok(Args {
        root: root.ok_or(format!("--repo-root 필요; {USAGE}"))?,
        market: market.ok_or(format!("--market 필요; {USAGE}"))?,
        runtime,
        symbols,
    })
}

fn log(line: Value) {
    println!("{line}");
}

fn now_us() -> i64 {
    chrono::Utc::now().timestamp_micros()
}

/// One answer as its route built it, or why it could not be built.
type Built = Result<(Value, Vec<SourceFile>), String>;

/// The three answers of one instrument, as their routes compute them.
fn answers(
    runtime: &RuntimeConfig,
    root: &Path,
    names: &NameIndex,
    reads: &InstrumentReads,
    inst: &Instrument,
) -> Vec<(Kind, Built, std::time::Duration)> {
    let inputs = super::outlook::Inputs {
        config: runtime,
        root,
        names,
    };
    let market = if inst.market == "US" {
        stock_domain::market::MarketId::Us
    } else {
        stock_domain::market::MarketId::Kr
    };
    Kind::ALL
        .into_iter()
        .map(|kind| {
            let clock = std::time::Instant::now();
            let now = now_us();
            let answer = match kind {
                Kind::Plan => super::symbol_plan::read(&inputs, reads, inst, now)
                    .map_err(|_| "계획을 읽지 못함".to_owned()),
                Kind::Outlook => Ok(super::outlook::outlook(
                    &inputs,
                    inst,
                    now.saturating_mul(1_000),
                )),
                Kind::Scenario => super::scenario::read(
                    runtime,
                    names,
                    market,
                    &inst.symbol,
                    now.saturating_mul(1_000),
                )
                .map_err(|_| "시나리오를 읽지 못함".to_owned()),
                // Nothing to judge (no lane bars after the cut, none judged) = nothing kept: the
                // chart states that blank from the bars alone.
                Kind::Setups => {
                    super::analysis::chart::setups::kept_for(reads, inst, now.saturating_mul(1_000))
                        .and_then(|kept| {
                            kept.map_or(Ok(Value::Null), |kept| {
                                serde_json::to_value(kept).map_err(|error| error.to_string())
                            })
                        })
                        .map(|data| (data, Vec::new()))
                }
            };
            (kind, answer, clock.elapsed())
        })
        .collect()
}

/// `stock-surface desk-prepare` (module doc, "The batch").
pub fn main(args: impl IntoIterator<Item = String>) -> ExitCode {
    let args = match parse_args(args) {
        Ok(args) => args,
        Err(why) => {
            eprintln!("{why}");
            return ExitCode::from(2);
        }
    };
    let conn = match open(&args.root, true) {
        Ok(Some(conn)) => conn,
        Ok(None) => unreachable!("open for writing creates the file"),
        Err(why) => {
            log(json!({"desk_prepare": "refused", "cause": why}));
            return ExitCode::from(2);
        }
    };
    let started = now_us();
    let reads = InstrumentReads::new(&args.root);
    let names = NameIndex::default();
    // The daily index warmed whole first, `--symbols` or not: a lane read from months still
    // loading would be judged on partial history (and never match the desk's digest).
    let universe = analysis::chart::d1_symbols(&reads, args.market);
    let symbols = match &args.symbols {
        Some(list) => list.clone(),
        None => match universe {
            Ok(list) => list,
            Err(why) => {
                log(json!({"desk_prepare": "no_universe", "market": args.market, "cause": why}));
                return ExitCode::from(1);
            }
        },
    };
    let record = |finished: Option<i64>, answered: i64, failed: i64, kind_ms: &Value| {
        conn.execute(
            "INSERT INTO runs(market, started_at_us, finished_at_us, names, answered, failed, rule, kind_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(market) DO UPDATE SET started_at_us = excluded.started_at_us,
               finished_at_us = excluded.finished_at_us, names = excluded.names,
               answered = excluded.answered, failed = excluded.failed, rule = excluded.rule,
               kind_ms = excluded.kind_ms",
            params![
                args.market,
                started,
                finished,
                i64::try_from(symbols.len()).unwrap_or(i64::MAX),
                answered,
                failed,
                PREPARED_RULE,
                kind_ms.to_string()
            ],
        )
    };
    // Summed in µs (a name's answer often takes under 1 ms), stated in ms.
    let mut kind_us: std::collections::BTreeMap<&'static str, u128> =
        Kind::ALL.iter().map(|kind| (kind.code(), 0)).collect();
    let in_ms = |kind_us: &std::collections::BTreeMap<&'static str, u128>| -> Value {
        json!(
            kind_us
                .iter()
                .map(|(k, us)| (*k, us / 1_000))
                .collect::<std::collections::BTreeMap<_, _>>()
        )
    };
    if let Err(why) = record(None, 0, 0, &json!({})) {
        log(json!({"desk_prepare": "refused", "cause": why.to_string()}));
        return ExitCode::from(2);
    }
    log(
        json!({"desk_prepare": "start", "market": args.market, "names": symbols.len(), "pid": std::process::id()}),
    );
    let mut answered = 0_i64;
    let mut failed = 0_i64;
    let mut kept: BTreeSet<String> = BTreeSet::new();
    for (i, symbol) in symbols.iter().enumerate() {
        let Ok(inst) = analysis::instrument(Some(args.market), Some(symbol)) else {
            failed += 1;
            continue;
        };
        let mut whole = true;
        for (kind, answer, took) in answers(&args.runtime, &args.root, &names, &reads, &inst) {
            *kind_us.entry(kind.code()).or_default() += took.as_micros();
            if matches!(&answer, Ok((Value::Null, _))) {
                continue;
            }
            let stored = answer.and_then(|(data, files)| pack(&data, &files)).and_then(|body| {
                conn.execute(
                    "INSERT INTO prepared(market, symbol, kind, computed_at_us, run_started_at_us, body)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                     ON CONFLICT(market, symbol, kind) DO UPDATE SET
                       computed_at_us = excluded.computed_at_us,
                       run_started_at_us = excluded.run_started_at_us, body = excluded.body",
                    params![args.market, inst.symbol, kind.code(), now_us(), started, body],
                )
                .map(|_| ())
                .map_err(|error| error.to_string())
            });
            if let Err(why) = stored {
                whole = false;
                log(
                    json!({"desk_prepare": "failed", "market": args.market, "symbol": inst.symbol, "kind": kind.code(), "cause": why}),
                );
            }
        }
        if whole {
            answered += 1;
            kept.insert(inst.symbol.clone());
        } else {
            failed += 1;
        }
        if (i + 1) % 250 == 0 {
            log(
                json!({"desk_prepare": "progress", "market": args.market, "done": i + 1, "of": symbols.len(), "elapsed_s": (now_us() - started) / 1_000_000, "kind_ms": in_ms(&kind_us)}),
            );
        }
    }
    // The market's rows this run did not answer go (a name delisted, a lane gone) — a partial
    // run (`--symbols`) keeps the others.
    if args.symbols.is_none() {
        let stale: Vec<String> = conn
            .prepare("SELECT DISTINCT symbol FROM prepared WHERE market = ?1")
            .and_then(|mut stmt| {
                stmt.query_map(params![args.market], |row| row.get::<_, String>(0))?
                    .collect()
            })
            .unwrap_or_default();
        for symbol in stale.into_iter().filter(|s| !kept.contains(s)) {
            let _ = conn.execute(
                "DELETE FROM prepared WHERE market = ?1 AND symbol = ?2",
                params![args.market, symbol],
            );
        }
    }
    let finished = now_us();
    let kind_ms = in_ms(&kind_us);
    let _ = record(Some(finished), answered, failed, &kind_ms);
    let _ = conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
    log(
        json!({"desk_prepare": "done", "market": args.market, "names": symbols.len(), "answered": answered, "failed": failed, "elapsed_s": (finished - started) / 1_000_000, "kind_ms": kind_ms}),
    );
    if answered == 0 && !symbols.is_empty() {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "desk-prepared-{tag}-{}-{}",
            std::process::id(),
            now_us()
        ))
    }

    fn inst(symbol: &str) -> Instrument {
        analysis::instrument(Some("KR"), Some(symbol)).unwrap()
    }

    fn not_ready(code: &str, reason: String) -> Value {
        json!({"status": "NOT_READY", "status_reason": {"code": code, "reason": reason}})
    }

    #[test]
    fn a_stored_answer_round_trips_and_carries_its_basis() {
        let dir = root("round");
        let conn = open(&dir, true).unwrap().unwrap();
        let data = json!({"status": "READY", "basis": {"coordinates": "REQUEST_EVALUATION"}, "name": null});
        let files = vec![SourceFile {
            name: "lake_d1",
            path: "data/lake".into(),
            mtime: None,
            status: SourceStatus::Ok,
            blank_reason: None,
        }];
        conn.execute(
            "INSERT INTO prepared VALUES ('KR', '005930', 'PLAN', 2, 1, ?1)",
            params![pack(&data, &files).unwrap()],
        )
        .unwrap();
        let (data, files) = serve(
            &dir,
            &inst("005930"),
            Kind::Plan,
            false,
            || {
                let Value::Object(map) = json!({"name": "삼성전자"}) else {
                    unreachable!()
                };
                map
            },
            || panic!("no compute for a stored answer"),
            not_ready,
        )
        .unwrap();
        assert_eq!(data["status"], "READY");
        assert_eq!(data["name"], "삼성전자", "identity read now");
        assert_eq!(data["prepared"]["basis"], PREMARKET_BATCH);
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].name, "lake_d1");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn no_stored_answer_is_not_ready_in_words_and_never_computed() {
        let dir = root("missing");
        let (data, files) = serve(
            &dir,
            &inst("000660"),
            Kind::Outlook,
            false,
            Map::new,
            || panic!("no compute fallback"),
            not_ready,
        )
        .unwrap();
        assert_eq!(data["status_reason"]["code"], "PREPARED_NOT_READY");
        assert!(
            data["status_reason"]["reason"]
                .as_str()
                .unwrap()
                .contains("한 번도 돌지 않음")
        );
        assert_eq!(files[0].status, SourceStatus::Missing);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_runner_candidate_is_computed_now_and_a_closed_one_is_not_shown_stale() {
        let dir = root("runner");
        let (data, _) = serve(
            &dir,
            &inst("005930"),
            Kind::Plan,
            true,
            Map::new,
            || Ok((json!({"status": "READY"}), Vec::new())),
            not_ready,
        )
        .unwrap();
        assert_eq!(data["prepared"]["basis"], RUNNER_LIVE);
        let conn = open(&dir, true).unwrap().unwrap();
        let stale = json!({"basis": {"coordinates": "RUNNER_CANDIDATE"}});
        conn.execute(
            "INSERT INTO prepared VALUES ('KR', '005930', 'PLAN', 2, 1, ?1)",
            params![pack(&stale, &[]).unwrap()],
        )
        .unwrap();
        let (data, _) = serve(
            &dir,
            &inst("005930"),
            Kind::Plan,
            false,
            Map::new,
            || panic!("no compute fallback"),
            not_ready,
        )
        .unwrap();
        assert_eq!(data["status_reason"]["code"], "PREPARED_RUNNER_CLOSED");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
