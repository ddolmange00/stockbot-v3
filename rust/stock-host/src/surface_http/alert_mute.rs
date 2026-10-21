//! The desk alert centre's per-symbol × tier mute (`plan/impl/DESK-1018.md` §3.4 "종목별 끄기",
//! contract C11 — lead decision 2026-10-18 (ii): a desk-owned ledger, not the human command
//! ledger).
//!
//! | route | answer |
//! |---|---|
//! | `GET /api/v1/alerts/mutes` | `ui.alert_mutes.v1`: the active mutes of both markets, the ledger's state, the anti-CSRF token |
//! | `POST /api/v1/alerts/mutes` `{market, symbol, tier, action, note?}` | the same model after the write (`answer = MUTED · UNMUTED`), or a refusal |
//!
//! # Not a trading command
//!
//! A mute names no account, no order, no position and no mode. It never reaches `human.sqlite`,
//! the command kernel, `stock-human` or the runtime's pipe; it only decides which ③④ alert lines
//! the desk folds under a "muted" line. ①② (holding protection, holding events) can never be muted
//! ([`TIER_PROTECTED`]). A mute hides nothing from the feed: a muted group is still served, marked
//! `muted`, and counted ([`super::runtime::alert_feed`]).
//!
//! # The ledger — one SQLite file, one writer
//!
//! [`DB_FILE`] below `--repo-root` (the desk server's own state files sit flat in `data/state`,
//! like `analysis_requests.sqlite` and `outlook_summaries.sqlite`), WAL, schema [`DDL`]
//! (`desk_alert_mutes.v1`). The only writer is this server ([`record`], one `BEGIN IMMEDIATE`
//! transaction per command). Rows are appended — `UPDATE` is refused by a trigger — and each
//! carries the actor, the instant (UTC ns and its RFC 3339 text), market, symbol, tier, the
//! action (`ON` = mute, `OFF` = unmute) and an optional note.
//!
//! The active set is the newest row (by `seq`) of each (market, symbol, tier) when that row is
//! `ON` ([`fold`]). A row that does not read (a value outside the contract) is skipped with a
//! counted defect and its key is never treated as muted — a mute failure must never swallow an
//! alert. A ledger that cannot be read at all mutes nothing; the feed says so in one line.
//!
//! # Retention ([`compact`], in the same transaction as every write)
//!
//! * An active mute (the newest row of its key is `ON`) is never removed, however old.
//! * Every other row older than [`RETAIN_DAYS`] goes: a superseded row, and a newest `OFF` row
//!   (its key is simply not muted, which is also what its absence means).
//! * Past [`ROW_CAP`] rows the oldest superseded rows go first until the cap holds; the newest row
//!   of a key is never removed by the cap.
//! * A new mute past [`ACTIVE_MAX`] active mutes is refused ([`TOO_MANY`]).
//!
//! # Browser and actor checks — the command door's own
//!
//! Loopback `Host` (every route); for the POST the command route's checks in its order:
//! `Origin` equal to this server, `application/json`, the per-process `X-Desk-Token`
//! ([`super::command::check_headers`]), then the connection's owner process must be the
//! deployment's operator (`Gate::check_peer`) — or the configured tailnet operator's device through
//! the Tailscale daemon — and the actor recorded is the operator principal the command door issues
//! commands as (`Gate::operator`), with ` via tailscale:<login>` for the tailnet. Its own rate ([`RATE_MAX`] per
//! [`RATE_WINDOW`]) so a mute never spends the trading commands' budget.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::net::SocketAddr;
use std::path::Path;
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use axum::Router;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::Response;
use axum::routing::get;
use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior, params};
use serde::Deserialize;
use serde_json::{Value, json};

use super::blank;
use super::command::{Refused, check_headers};
use super::envelope::{Effort, Published, SOURCE_KIND, SourceFile};
use super::materializer::now_us;
use super::server::{AppState, json_error, respond};
use crate::legacy_import::SourceStatus;
use crate::legacy_import::py::rfc3339_micros;

/// `ui.alert_mutes.v1`.
pub const MODEL: &str = "ui.alert_mutes.v1";
/// The ledger (below `--repo-root`).
pub const DB_FILE: &str = "data/state/desk_alert_mutes.sqlite";
/// `meta.schema` of [`DB_FILE`].
pub const SCHEMA: &str = "desk_alert_mutes.v1";
/// The schema, applied by this server on its first write.
pub const DDL: &str = "\
CREATE TABLE IF NOT EXISTS meta (
  key TEXT PRIMARY KEY,
  value TEXT NOT NULL
) STRICT;
CREATE TABLE IF NOT EXISTS alert_mutes (
  seq INTEGER PRIMARY KEY AUTOINCREMENT,
  actor TEXT NOT NULL CHECK (length(actor) BETWEEN 1 AND 256),
  at_ns INTEGER NOT NULL CHECK (at_ns > 0),
  at TEXT NOT NULL,
  market TEXT NOT NULL CHECK (market IN ('KR', 'US')),
  symbol TEXT NOT NULL CHECK (length(symbol) BETWEEN 1 AND 32),
  tier INTEGER NOT NULL CHECK (tier IN (3, 4)),
  action TEXT NOT NULL CHECK (action IN ('ON', 'OFF')),
  note TEXT CHECK (note IS NULL OR length(note) BETWEEN 1 AND 200)
) STRICT;
CREATE INDEX IF NOT EXISTS alert_mutes_by_key ON alert_mutes (market, symbol, tier, seq);
CREATE INDEX IF NOT EXISTS alert_mutes_by_age ON alert_mutes (at_ns);
CREATE TRIGGER IF NOT EXISTS alert_mutes_no_update BEFORE UPDATE ON alert_mutes
  BEGIN SELECT RAISE(ABORT, 'alert_mutes is append-only'); END;
INSERT OR IGNORE INTO meta (key, value) VALUES ('schema', 'desk_alert_mutes.v1');
";

/// The tiers a mute may name (③ candidates and watch, ④ interest symbols).
pub const MUTABLE_TIERS: [i64; 2] = [3, 4];
/// History kept besides the active mutes, in days.
pub const RETAIN_DAYS: i64 = 90;
/// Rows the ledger holds at most (the newest row of every key excepted).
pub const ROW_CAP: i64 = 5_000;
/// Active mutes at most; a new mute past it is refused.
pub const ACTIVE_MAX: usize = 1_000;
/// Longest note, in characters.
pub const NOTE_MAX_CHARS: usize = 200;
/// Largest POST body.
pub const BODY_MAX: usize = 1_024;
/// POSTs (past the origin, token and operator checks) per [`RATE_WINDOW`].
pub const RATE_MAX: usize = 30;
/// The rate window.
pub const RATE_WINDOW: Duration = Duration::from_secs(60);
/// How long a statement waits for a lock.
const BUSY_TIMEOUT: Duration = Duration::from_secs(2);
const DAY_NS: i64 = 86_400 * 1_000_000_000;

/// ①② are holding alerts: never muted.
pub const TIER_PROTECTED: &str = "ALERT_MUTE_TIER_PROTECTED";
/// A tier that is not 1–4.
pub const TIER_INVALID: &str = "ALERT_MUTE_TIER_INVALID";
/// The symbol is not in that market's dictionary.
pub const SYMBOL_UNKNOWN: &str = "ALERT_MUTE_SYMBOL_UNKNOWN";
/// Muting what is already muted.
pub const ALREADY: &str = "ALERT_MUTE_ALREADY";
/// Unmuting what is not muted.
pub const NOT_MUTED: &str = "ALERT_UNMUTE_NOT_MUTED";
/// More than [`ACTIVE_MAX`] active mutes.
pub const TOO_MANY: &str = "ALERT_MUTE_TOO_MANY";
/// The ledger could not be opened, read or written.
pub const LEDGER_UNAVAILABLE: &str = "ALERT_MUTE_LEDGER_UNAVAILABLE";
/// No operator principal: the command door is not configured.
pub const NO_OPERATOR: &str = "ALERT_MUTE_NO_OPERATOR";

/// One active mute.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mute {
    /// `KR` · `US`.
    pub market: String,
    /// Venue symbol.
    pub symbol: String,
    /// 3 or 4.
    pub tier: i64,
    /// Who muted it.
    pub actor: String,
    /// When (UTC ns).
    pub at_ns: i64,
    /// The operator's note.
    pub note: Option<String>,
}

/// A ledger row that does not read: skipped, counted, its key never muted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowDefect {
    /// The row's `seq`.
    pub seq: i64,
    /// Why it does not read.
    pub reason: String,
}

/// What the ledger says now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ledger {
    /// No ledger file: nothing was ever muted.
    Missing,
    /// Read: the active mutes (market, symbol, tier order) and the rows that did not read.
    Read {
        /// The active mutes.
        active: Vec<Mute>,
        /// The skipped rows.
        defects: Vec<RowDefect>,
    },
    /// It could not be read: nothing is muted.
    Unreadable(String),
}

impl Ledger {
    /// The muted keys `(market, symbol, tier)` — none unless the ledger read.
    pub fn keys(&self) -> BTreeSet<(String, String, i64)> {
        match self {
            Ledger::Read { active, .. } => active
                .iter()
                .map(|m| (m.market.clone(), m.symbol.clone(), m.tier))
                .collect(),
            Ledger::Missing | Ledger::Unreadable(_) => BTreeSet::new(),
        }
    }
}

/// One stored row as read, every column checked by the reader (never trusting the schema alone).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredRow {
    /// `seq`.
    pub seq: i64,
    /// The key, when it reads.
    pub key: Option<(String, String, i64)>,
    /// The row, or why it does not read.
    pub row: Result<(bool, String, i64, Option<String>), String>,
}

fn text(value: ValueRef<'_>) -> Option<String> {
    match value {
        ValueRef::Text(bytes) => std::str::from_utf8(bytes).ok().map(str::to_string),
        _ => None,
    }
}

fn integer(value: ValueRef<'_>) -> Option<i64> {
    match value {
        ValueRef::Integer(n) => Some(n),
        _ => None,
    }
}

/// The key of a row whose key columns read and are inside the contract.
fn key_of(
    market: Option<String>,
    symbol: Option<String>,
    tier: Option<i64>,
) -> Option<(String, String, i64)> {
    let market = market.filter(|m| m == "KR" || m == "US")?;
    let symbol = symbol.filter(|s| !s.trim().is_empty() && s.chars().count() <= 32)?;
    let tier = tier.filter(|t| MUTABLE_TIERS.contains(t))?;
    Some((market, symbol, tier))
}

/// Every row, oldest first.
fn stored_rows(conn: &Connection) -> rusqlite::Result<Vec<StoredRow>> {
    let mut stmt = conn.prepare(
        "SELECT seq, actor, at_ns, market, symbol, tier, action, note FROM alert_mutes ORDER BY seq",
    )?;
    let rows = stmt.query_map([], |r| {
        let seq = r.get::<_, i64>(0)?;
        let key = key_of(
            text(r.get_ref(3)?),
            text(r.get_ref(4)?),
            integer(r.get_ref(5)?),
        );
        let actor = text(r.get_ref(1)?).filter(|a| !a.trim().is_empty());
        let at_ns = integer(r.get_ref(2)?).filter(|at| *at > 0);
        let action = text(r.get_ref(6)?);
        let note = match r.get_ref(7)? {
            ValueRef::Null => Ok(None),
            ValueRef::Text(bytes) => std::str::from_utf8(bytes)
                .map(|n| Some(n.to_string()))
                .map_err(|_| "note 이 UTF-8 이 아님".to_string()),
            _ => Err("note 이 글이 아님".to_string()),
        };
        let row = match (&key, actor, at_ns, action.as_deref(), note) {
            (None, ..) => Err("시장 · 종목 · 단계 중 계약 밖의 값".to_string()),
            (_, None, ..) => Err("actor 가 비었거나 글이 아님".to_string()),
            (_, _, None, ..) => Err("at_ns 가 양의 정수가 아님".to_string()),
            (_, _, _, _, Err(why)) => Err(why),
            (_, Some(actor), Some(at), Some("ON"), Ok(note)) => Ok((true, actor, at, note)),
            (_, Some(actor), Some(at), Some("OFF"), Ok(note)) => Ok((false, actor, at, note)),
            _ => Err("action 이 ON · OFF 가 아님".to_string()),
        };
        Ok(StoredRow { seq, key, row })
    })?;
    rows.collect()
}

/// A mute key: `(market, symbol, tier)`.
type MuteKey = (String, String, i64);
/// The newest row of a key when it mutes: `(actor, at_ns, note)`; `None` when it unmutes.
type NewestRow = Option<(String, i64, Option<String>)>;

/// The active set of `rows` (oldest first): the newest row of each key when it is `ON`. A key with
/// a row that does not read is never muted; a row whose key does not read is only a defect.
pub fn fold(rows: &[StoredRow]) -> (Vec<Mute>, Vec<RowDefect>) {
    let mut newest: BTreeMap<MuteKey, NewestRow> = BTreeMap::new();
    let mut poisoned: BTreeSet<MuteKey> = BTreeSet::new();
    let mut defects = Vec::new();
    for stored in rows {
        match (&stored.key, &stored.row) {
            (Some(key), Ok((on, actor, at, note))) => {
                let state = on.then(|| (actor.clone(), *at, note.clone()));
                newest.insert(key.clone(), state);
            }
            (key, Err(reason)) => {
                defects.push(RowDefect {
                    seq: stored.seq,
                    reason: reason.clone(),
                });
                if let Some(key) = key {
                    poisoned.insert(key.clone());
                }
            }
            (None, Ok(_)) => defects.push(RowDefect {
                seq: stored.seq,
                reason: "시장 · 종목 · 단계 중 계약 밖의 값".to_string(),
            }),
        }
    }
    let active = newest
        .into_iter()
        .filter(|(key, _)| !poisoned.contains(key))
        .filter_map(|((market, symbol, tier), state)| {
            state.map(|(actor, at_ns, note)| Mute {
                market,
                symbol,
                tier,
                actor,
                at_ns,
                note,
            })
        })
        .collect();
    (active, defects)
}

/// Opens [`DB_FILE`] below `root`: `create` = make it (WAL, schema) — a write; a read of an
/// absent file is `None`.
fn open(root: &Path, create: bool) -> Result<Option<Connection>, String> {
    let path = root.join(DB_FILE);
    if !create && !path.is_file() {
        return Ok(None);
    }
    let fail = |error: rusqlite::Error| format!("알림 끄기 기록({DB_FILE})을 열지 못함 — {error}");
    let flags = if create {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)
                .map_err(|error| format!("알림 끄기 기록 폴더를 만들지 못함 — {error}"))?;
        }
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE
    } else {
        OpenFlags::SQLITE_OPEN_READ_ONLY
    };
    let conn = Connection::open_with_flags(&path, flags | OpenFlags::SQLITE_OPEN_NO_MUTEX)
        .map_err(fail)?;
    conn.busy_timeout(BUSY_TIMEOUT).map_err(fail)?;
    if create {
        let mode: String = conn
            .query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))
            .map_err(fail)?;
        if !mode.eq_ignore_ascii_case("wal") {
            return Err(format!(
                "알림 끄기 기록이 WAL 로 열리지 않음(journal_mode = {mode})"
            ));
        }
        conn.execute_batch(DDL).map_err(fail)?;
    } else {
        conn.pragma_update(None, "query_only", true).map_err(fail)?;
    }
    let schema: Option<String> = conn
        .query_row("SELECT value FROM meta WHERE key = 'schema'", [], |row| {
            row.get(0)
        })
        .optional()
        .map_err(fail)?;
    if schema.as_deref() != Some(SCHEMA) {
        return Err(format!(
            "알림 끄기 기록의 형식이 {} — 이 표면은 {SCHEMA} 만 읽음",
            schema.as_deref().unwrap_or("기록 없음")
        ));
    }
    Ok(Some(conn))
}

/// The ledger below `root`, read-only (the feed's and the GET's one reader).
pub fn read(root: &Path) -> Ledger {
    let conn = match open(root, false) {
        Ok(None) => return Ledger::Missing,
        Ok(Some(conn)) => conn,
        Err(why) => return Ledger::Unreadable(why),
    };
    match stored_rows(&conn) {
        Ok(rows) => {
            let (active, defects) = fold(&rows);
            Ledger::Read { active, defects }
        }
        Err(error) => Ledger::Unreadable(format!("알림 끄기 기록을 읽지 못함 — {error}")),
    }
}

/// `ON` (mute) or `OFF` (unmute).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Mute.
    On,
    /// Unmute.
    Off,
}

impl Action {
    /// The stored code.
    pub const fn code(self) -> &'static str {
        match self {
            Action::On => "ON",
            Action::Off => "OFF",
        }
    }
}

/// The tier a request names, or its refusal: ①② protected, anything but 1–4 invalid.
fn mutable_tier(tier: i64) -> Result<i64, Refused> {
    match tier {
        3 | 4 => Ok(tier),
        1 | 2 => Err(Refused(
            StatusCode::UNPROCESSABLE_ENTITY,
            TIER_PROTECTED,
            "보유 보호 · 보유 사건 알림은 끌 수 없음 — 끌 수 있는 것은 후보 · 관심 종목 알림"
                .to_string(),
        )),
        other => Err(Refused(
            StatusCode::UNPROCESSABLE_ENTITY,
            TIER_INVALID,
            format!("알림 단계 {other} 는 없음 — 1–4, 끌 수 있는 것은 3 · 4"),
        )),
    }
}

/// Drops what retention lets go (module doc "Retention") — inside the caller's transaction.
fn compact(tx: &Connection, now_ns: i64) -> rusqlite::Result<usize> {
    let before = now_ns.saturating_sub(RETAIN_DAYS.saturating_mul(DAY_NS));
    // Old rows that are not an active mute: superseded rows, and a newest row that is `OFF`.
    let aged = tx.execute(
        "DELETE FROM alert_mutes WHERE at_ns < ?1 AND seq IN (
           SELECT m.seq FROM alert_mutes m
            WHERE m.action = 'OFF'
               OR m.seq < (SELECT max(n.seq) FROM alert_mutes n
                            WHERE n.market = m.market AND n.symbol = m.symbol AND n.tier = m.tier))",
        [before],
    )?;
    // Past the cap: the oldest superseded rows first; the newest row of a key stays.
    let capped = tx.execute(
        "DELETE FROM alert_mutes WHERE seq IN (
           SELECT m.seq FROM alert_mutes m
            WHERE m.seq < (SELECT max(n.seq) FROM alert_mutes n
                            WHERE n.market = m.market AND n.symbol = m.symbol AND n.tier = m.tier)
            ORDER BY m.seq
            LIMIT max(0, (SELECT count(*) FROM alert_mutes) - ?1))",
        [ROW_CAP],
    )?;
    Ok(aged + capped)
}

/// One mute or unmute, decided and written in one `BEGIN IMMEDIATE` transaction on `conn` (the
/// writer [`open`]ed with `create`): the key's newest row as this reader folds it decides
/// [`ALREADY`] / [`NOT_MUTED`], then the row, then [`compact`].
#[allow(clippy::too_many_arguments)]
fn apply(
    conn: &mut Connection,
    market: &str,
    symbol: &str,
    tier: i64,
    action: Action,
    actor: &str,
    note: Option<&str>,
    now_ns: i64,
) -> Result<(), Refused> {
    let tier = mutable_tier(tier)?;
    let unavailable = |error: rusqlite::Error| {
        Refused(
            StatusCode::SERVICE_UNAVAILABLE,
            LEDGER_UNAVAILABLE,
            format!("알림 끄기 기록에 쓰지 못함 — {error}"),
        )
    };
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(unavailable)?;
    let rows = stored_rows(&tx).map_err(unavailable)?;
    let (active, _) = fold(&rows);
    let muted = active
        .iter()
        .any(|m| m.market == market && m.symbol == symbol && m.tier == tier);
    match action {
        Action::On if muted => {
            return Err(Refused(
                StatusCode::CONFLICT,
                ALREADY,
                format!("{market} {symbol} 의 {tier}단계 알림은 이미 꺼져 있음"),
            ));
        }
        Action::On if active.len() >= ACTIVE_MAX => {
            return Err(Refused(
                StatusCode::CONFLICT,
                TOO_MANY,
                format!("꺼 둔 알림이 {ACTIVE_MAX}건 — 먼저 몇 건을 다시 켠다"),
            ));
        }
        Action::Off if !muted => {
            return Err(Refused(
                StatusCode::CONFLICT,
                NOT_MUTED,
                format!("{market} {symbol} 의 {tier}단계 알림은 꺼져 있지 않음"),
            ));
        }
        Action::On | Action::Off => {}
    }
    let at = rfc3339_micros(now_ns.div_euclid(1_000)).unwrap_or_default();
    tx.execute(
        "INSERT INTO alert_mutes (actor, at_ns, at, market, symbol, tier, action, note)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![actor, now_ns, at, market, symbol, tier, action.code(), note],
    )
    .map_err(unavailable)?;
    compact(&tx, now_ns).map_err(unavailable)?;
    tx.commit().map_err(unavailable)
}

/// [`write`] for a caller outside this module (an integration test's world): the refusal as
/// `<CODE>: <message>`.
///
/// # Errors
///
/// The refusal: the tier, already / not muted, too many, the ledger unavailable.
#[allow(clippy::too_many_arguments)]
pub fn record(
    root: &Path,
    market: &str,
    symbol: &str,
    tier: i64,
    action: Action,
    actor: &str,
    note: Option<&str>,
    now_ns: i64,
) -> Result<(), String> {
    write(root, market, symbol, tier, action, actor, note, now_ns)
        .map_err(|Refused(_, code, message)| format!("{code}: {message}"))
}

/// [`apply`] on the ledger below `root` (created on the first write) — the POST's write.
#[allow(clippy::too_many_arguments)]
fn write(
    root: &Path,
    market: &str,
    symbol: &str,
    tier: i64,
    action: Action,
    actor: &str,
    note: Option<&str>,
    now_ns: i64,
) -> Result<(), Refused> {
    let tier = mutable_tier(tier)?;
    let mut conn = open(root, true)
        .map_err(|why| Refused(StatusCode::SERVICE_UNAVAILABLE, LEDGER_UNAVAILABLE, why))?
        .ok_or_else(|| {
            Refused(
                StatusCode::SERVICE_UNAVAILABLE,
                LEDGER_UNAVAILABLE,
                "알림 끄기 기록을 만들지 못함".to_string(),
            )
        })?;
    apply(&mut conn, market, symbol, tier, action, actor, note, now_ns)
}

// ── the model ───────────────────────────────────────────────────────────────

fn model(
    store: &super::materializer::Store,
    token: &str,
    answer: Option<&str>,
) -> (Value, Vec<SourceFile>) {
    let ledger = read(store.repo_root());
    let names = store.names();
    let (status, reason, active, defects) = match &ledger {
        Ledger::Missing => ("MISSING", None, Vec::new(), Vec::new()),
        Ledger::Read { active, defects } => ("OK", None, active.clone(), defects.clone()),
        Ledger::Unreadable(why) => ("UNREADABLE", Some(why.clone()), Vec::new(), Vec::new()),
    };
    let mutes: Vec<Value> = active
        .iter()
        .map(|m| {
            let (name, name_reason) = match names.resolve(Some(m.market.as_str()), &m.symbol) {
                Ok((name, _)) => (Some(name), None),
                Err(why) => (None, Some(why)),
            };
            let mut row = json!({
                "market": m.market, "symbol": m.symbol, "name": name, "tier": m.tier,
                "actor": m.actor, "at": rfc3339_micros(m.at_ns.div_euclid(1_000)), "note": m.note,
            });
            if let (Some(why), Value::Object(map)) = (name_reason, &mut row) {
                map.insert("name_blank_reason".into(), Value::String(why));
            }
            blank::reason_nulls(&mut row, |key| match key {
                "note" => blank::not_applicable("메모 없이 끔"),
                _ => blank::unjudgeable(
                    "기록 시각(ns)이 RFC 3339 로 쓸 수 있는 범위 밖",
                    "at_ns",
                    "범위 밖",
                ),
            });
            row
        })
        .collect();
    let mut data = json!({
        "csrf_token": token,
        "ledger": {
            "status": status,
            "blank_reason": reason.clone().or_else(|| (status == "MISSING").then(|| "아직 끈 알림 없음 — 기록 파일은 첫 끄기 때 생김".to_string())),
        },
        "mutes": mutes,
        "row_defects": defects.iter().map(|d| json!({"table": "alert_mutes", "key": d.seq.to_string(), "reason": d.reason})).collect::<Vec<_>>(),
        "answer": answer,
        "limits": {
            "tiers": MUTABLE_TIERS, "retain_days": RETAIN_DAYS, "row_cap": ROW_CAP,
            "active_max": ACTIVE_MAX, "note_max_chars": NOTE_MAX_CHARS,
            "rate_max": RATE_MAX, "rate_window_ms": u64::try_from(RATE_WINDOW.as_millis()).unwrap_or(u64::MAX),
        },
    });
    blank::reason_nulls(&mut data, |_| {
        blank::not_applicable("요청 결과가 아닌 조회")
    });
    let file = SourceFile {
        name: "desk_alert_mutes",
        path: DB_FILE.to_string(),
        mtime: None,
        status: match &ledger {
            Ledger::Read { .. } => SourceStatus::Ok,
            Ledger::Missing => SourceStatus::Missing,
            Ledger::Unreadable(_) => SourceStatus::Unreadable,
        },
        blank_reason: reason,
    };
    (data, vec![file])
}

fn reply(state: &AppState, answer: Option<&str>, headers: &HeaderMap) -> Response {
    let (data, files) = model(&state.store, state.commands.token(), answer);
    let published = Published::build_kind(
        SOURCE_KIND,
        MODEL,
        &data,
        &files,
        now_us(),
        String::new(),
        Effort::Dynamic,
    );
    let mut response = respond(&published, headers);
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

// ── routes ──────────────────────────────────────────────────────────────────

/// The route, merged into the router by `server::router`.
pub fn routes() -> Router<AppState> {
    Router::new().route("/api/v1/alerts/mutes", get(get_route).post(post_route))
}

async fn get_route(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let reading = state.clone();
    match super::blocking::reads()
        .run("alert_mutes", move || reply(&reading, None, &headers))
        .await
    {
        Ok(response) => response,
        Err(denied) => denied.response(),
    }
}

/// POSTs per [`RATE_WINDOW`], this route's own.
fn rate() -> Result<(), Refused> {
    static POSTS: OnceLock<Mutex<VecDeque<Instant>>> = OnceLock::new();
    let mut posts = POSTS
        .get_or_init(|| Mutex::new(VecDeque::new()))
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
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
            format!("{}초에 {RATE_MAX}번까지", RATE_WINDOW.as_secs()),
        ));
    }
    posts.push_back(now);
    Ok(())
}

/// A POST body.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Body {
    market: String,
    symbol: String,
    tier: i64,
    action: String,
    #[serde(default)]
    note: Option<String>,
}

async fn post_route(State(state): State<AppState>, request: Request) -> Response {
    let peer = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|info| info.0);
    let (parts, body) = request.into_parts();
    let headers = parts.headers;
    if let Err(refused) = check_headers(&state.commands, &headers) {
        return refused.response();
    }
    // The actor is the operator the command door issues commands as; the connection's owner
    // process must be that operator (the door's own check).
    let actor = match state.commands.operator() {
        Ok(actor) => actor,
        Err(why) => {
            return Refused(StatusCode::SERVICE_UNAVAILABLE, NO_OPERATOR, why).response();
        }
    };
    let Some(peer) = peer else {
        return Refused(
            StatusCode::FORBIDDEN,
            "PEER_REFUSED",
            "요청에 접속 주소가 실리지 않음 — 접속 프로세스를 확인할 수 없어 거절".to_string(),
        )
        .response();
    };
    let gate = std::sync::Arc::clone(&state.commands);
    let peer_headers = headers.clone();
    // A request through the tailnet (정민님 2026-10-22) records how it came beside the principal.
    let actor = match super::blocking::writes()
        .run("alert_mute_peer", move || {
            gate.check_peer(peer, &peer_headers)
        })
        .await
    {
        Ok(Ok(requester)) => requester.actor(&actor),
        Ok(Err(refused)) => return refused.response(),
        Err(denied) => return denied.response(),
    };
    if let Err(refused) = rate() {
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
                &format!("본문은 {{market, symbol, tier, action, note?}} 만 — {error}"),
            );
        }
    };
    let action = match body.action.as_str() {
        "MUTE" => Action::On,
        "UNMUTE" => Action::Off,
        other => {
            return json_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "INVALID_BODY",
                &format!("action 은 MUTE · UNMUTE — {other} 아님"),
            );
        }
    };
    let market = match body.market.as_str() {
        "KR" => "KR",
        "US" => "US",
        _ => {
            return json_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "INVALID_MARKET",
                "market 은 KR 또는 US",
            );
        }
    };
    if let Err(refused) = mutable_tier(body.tier) {
        return refused.response();
    }
    let symbol = body.symbol.trim().to_string();
    if action == Action::On
        && let Err(why) = state.store.names().resolve(Some(market), &symbol)
    {
        return Refused(
            StatusCode::UNPROCESSABLE_ENTITY,
            SYMBOL_UNKNOWN,
            format!("{market} 종목 사전에 없는 종목 — {why}"),
        )
        .response();
    }
    let note = body
        .note
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty());
    if note
        .as_ref()
        .is_some_and(|n| n.chars().count() > NOTE_MAX_CHARS)
    {
        return json_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "INVALID_BODY",
            &format!("메모는 {NOTE_MAX_CHARS}자까지"),
        );
    }
    let root = state.store.repo_root().to_path_buf();
    let tier = body.tier;
    let written = super::blocking::writes()
        .run("alert_mute_write", move || {
            let now_ns = now_us().saturating_mul(1_000);
            write(
                &root,
                market,
                &symbol,
                tier,
                action,
                &actor,
                note.as_deref(),
                now_ns,
            )
        })
        .await;
    match written {
        Ok(Ok(())) => {}
        Ok(Err(refused)) => return refused.response(),
        Err(denied) => return denied.response(),
    }
    let answer = match action {
        Action::On => "MUTED",
        Action::Off => "UNMUTED",
    };
    let reading = state.clone();
    match super::blocking::reads()
        .run("alert_mutes", move || {
            reply(&reading, Some(answer), &headers)
        })
        .await
    {
        Ok(response) => response,
        Err(denied) => denied.response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: i64 = DAY_NS;
    const NOW: i64 = 1_760_000_000_000_000_000;

    fn ledger() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(DDL).unwrap();
        conn
    }

    fn active(conn: &Connection) -> Vec<(String, String, i64)> {
        let (active, _) = fold(&stored_rows(conn).unwrap());
        active
            .into_iter()
            .map(|m| (m.market, m.symbol, m.tier))
            .collect()
    }

    fn code(result: Result<(), Refused>) -> &'static str {
        match result {
            Ok(()) => "OK",
            Err(Refused(_, code, _)) => code,
        }
    }

    #[test]
    fn holding_tiers_are_never_muted_and_the_key_decides_already_and_not_muted() {
        let mut conn = ledger();
        let mut put = |tier: i64, action: Action, at: i64| {
            code(apply(
                &mut conn,
                "KR",
                "005930",
                tier,
                action,
                "S-1-5-21-1",
                None,
                at,
            ))
        };
        assert_eq!(put(1, Action::On, NOW), TIER_PROTECTED);
        assert_eq!(put(2, Action::On, NOW), TIER_PROTECTED);
        assert_eq!(put(5, Action::On, NOW), TIER_INVALID);
        assert_eq!(put(0, Action::On, NOW), TIER_INVALID);
        assert_eq!(put(3, Action::Off, NOW), NOT_MUTED);
        assert_eq!(put(3, Action::On, NOW), "OK");
        assert_eq!(put(3, Action::On, NOW + 1), ALREADY);
        assert_eq!(put(4, Action::On, NOW + 2), "OK");
        assert_eq!(put(3, Action::Off, NOW + 3), "OK");
        assert_eq!(put(3, Action::Off, NOW + 4), NOT_MUTED);
        assert_eq!(active(&conn), vec![("KR".into(), "005930".into(), 4)]);
        // Append-only: an update is refused by the schema.
        assert!(
            conn.execute("UPDATE alert_mutes SET action = 'ON'", [])
                .is_err()
        );
    }

    #[test]
    fn a_row_that_does_not_read_is_counted_and_its_key_is_never_muted() {
        let conn = ledger();
        conn.execute_batch("PRAGMA ignore_check_constraints = ON;")
            .unwrap();
        let insert = |market: &str, symbol: &str, tier: i64, action: &str| {
            conn.execute(
                "INSERT INTO alert_mutes (actor, at_ns, at, market, symbol, tier, action, note)
                 VALUES ('op', 1, 'x', ?1, ?2, ?3, ?4, NULL)",
                params![market, symbol, tier, action],
            )
            .unwrap();
        };
        insert("KR", "005930", 3, "ON");
        insert("KR", "005930", 3, "MAYBE");
        insert("US", "MSFT", 4, "ON");
        insert("JP", "7203", 4, "ON");
        let (active, defects) = fold(&stored_rows(&conn).unwrap());
        assert_eq!(
            active
                .iter()
                .map(|m| (m.market.as_str(), m.symbol.as_str(), m.tier))
                .collect::<Vec<_>>(),
            vec![("US", "MSFT", 4)]
        );
        assert_eq!(defects.len(), 2);
    }

    #[test]
    fn retention_keeps_active_mutes_and_recent_history_and_holds_the_cap() {
        let mut conn = ledger();
        let mut put = |symbol: &str, action: Action, at: i64| {
            assert_eq!(
                code(apply(&mut conn, "KR", symbol, 4, action, "op", None, at)),
                "OK",
                "{symbol} {action:?} {at}"
            );
        };
        let old = NOW - 200 * DAY;
        // An old active mute stays; an old mute later unmuted (old) goes entirely.
        put("000660", Action::On, old);
        put("035720", Action::On, old);
        put("035720", Action::Off, old + 1);
        // Recent history stays.
        put("051910", Action::On, NOW - DAY);
        put("051910", Action::Off, NOW - DAY + 1);
        put("005930", Action::On, NOW);
        let count = |conn: &Connection| -> i64 {
            conn.query_row("SELECT count(*) FROM alert_mutes", [], |r| r.get(0))
                .unwrap()
        };
        let symbols: Vec<String> = {
            let mut stmt = conn
                .prepare("SELECT symbol || ':' || action FROM alert_mutes ORDER BY seq")
                .unwrap();
            stmt.query_map([], |r| r.get(0))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap()
        };
        assert_eq!(
            symbols,
            vec!["000660:ON", "051910:ON", "051910:OFF", "005930:ON"]
        );
        assert_eq!(count(&conn), 4);
        assert_eq!(
            active(&conn),
            vec![
                ("KR".into(), "000660".into(), 4),
                ("KR".into(), "005930".into(), 4)
            ]
        );
    }

    #[test]
    fn the_cap_drops_the_oldest_superseded_rows_and_never_a_key_s_newest() {
        let conn = ledger();
        // ROW_CAP + 10 superseded rows of one key, then its newest: one write's compaction.
        let tx = conn.unchecked_transaction().unwrap();
        for i in 0..(ROW_CAP + 10) {
            tx.execute(
                "INSERT INTO alert_mutes (actor, at_ns, at, market, symbol, tier, action, note)
                 VALUES ('op', ?1, 'x', 'US', 'MSFT', 3, ?2, NULL)",
                params![NOW - 1_000_000 + i, if i % 2 == 0 { "ON" } else { "OFF" }],
            )
            .unwrap();
        }
        tx.execute(
            "INSERT INTO alert_mutes (actor, at_ns, at, market, symbol, tier, action, note)
             VALUES ('op', ?1, 'x', 'US', 'AAPL', 4, 'ON', NULL)",
            [NOW],
        )
        .unwrap();
        compact(&tx, NOW).unwrap();
        tx.commit().unwrap();
        let count: i64 = conn
            .query_row("SELECT count(*) FROM alert_mutes", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, ROW_CAP);
        let newest: String = conn
            .query_row(
                "SELECT action FROM alert_mutes WHERE symbol = 'MSFT' ORDER BY seq DESC LIMIT 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        // The MSFT key's newest row (the last OFF) and AAPL's only row survive.
        assert_eq!(newest, "OFF");
        assert!(active(&conn).contains(&("US".into(), "AAPL".into(), 4)));
    }

    #[test]
    fn an_unreadable_ledger_mutes_nothing() {
        let dir = std::env::temp_dir().join(format!("alert-mute-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("data/state")).unwrap();
        std::fs::write(dir.join(DB_FILE), b"not a database").unwrap();
        let ledger = read(&dir);
        assert!(matches!(ledger, Ledger::Unreadable(_)), "{ledger:?}");
        assert!(ledger.keys().is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(read(&dir), Ledger::Missing);
    }
}
