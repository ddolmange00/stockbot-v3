//! The owner's interest list (관심종목, contract C10 — lead decision with b0 2026-10-18): a
//! desk-owned ledger, built like the C11 mute ledger ([`super::alert_mute`]).
//!
//! | route | answer |
//! |---|---|
//! | `GET /api/v1/interest` | `ui.interest_list.v1`: both markets' active lists in the owner's order, the ledger's state, the rows that did not read, the limits, the anti-CSRF token |
//! | `POST /api/v1/interest` `{command, market, symbol?, symbols?, note?}` | the same model after the write (`answer = ADDED · REMOVED · REORDERED · NOTED`), or a refusal |
//!
//! Commands: `INTEREST_ADD {market, symbol, note?}` (to the end of the market's list) ·
//! `INTEREST_REMOVE {market, symbol}` · `INTEREST_REORDER {market, symbols}` (the market's whole
//! active list in its new order) · `INTEREST_NOTE {market, symbol, note?}` (no note = clear it).
//!
//! # No trading effect
//!
//! Interest is a collection target and the first list layer (display, alerts) — nothing else. It
//! creates no candidate, names no account, order, position or mode, never reaches `human.sqlite`,
//! the command kernel, `stock-human` or the runtime's pipe, and the runner never reads it. Its
//! readers: this route, the alert feed's ④ symbols ([`super::runtime::alert_feed`]), the
//! collection scope `stock-surface interest-symbols` ([`super::interest`]) and the collector's
//! intraday investor poll, through the copy this server writes into the runtime state directory
//! ([`publish_copy`] — `stock_stream::live::interest`, lead decision 2026-10-18 (가)) after every
//! command and when `serve` starts.
//!
//! # The ledger — one SQLite file, one writer
//!
//! [`DB_FILE`] below `--repo-root` (beside `desk_alert_mutes.sqlite`), WAL, schema [`DDL`]
//! (`desk_interest.v1`). The only writer is this server ([`record`], one `BEGIN IMMEDIATE`
//! transaction per command). Rows are appended — `UPDATE` is refused by a trigger — and each
//! carries the actor, the instant (UTC ns and its RFC 3339 text), market, symbol, the action and
//! the state after it: `ADD` (rank + note) · `SET` (a reorder or a note edit: the full rank + note
//! again) · `REMOVE` (no rank, no note).
//!
//! `rank` is the owner's order as a stored sort key (`1..=`[`RANK_MAX`]): an add takes the
//! market's largest + 1, a reorder writes `SET` rows numbered 1..n for the symbols whose key
//! changed. The model serves the dense position 1..n per market (sorted by the key, then by the
//! row that set it).
//!
//! The active set is, per (market, symbol), the state its readable rows fold to ([`fold`]): in
//! after an `ADD` or a `SET`, out after a `REMOVE`. A row that does not read (a value outside the
//! contract) is skipped and counted — globally in `row_defects`, and on its symbol's entry — and
//! never takes a symbol out: a defect must not hide an interest symbol. A ledger that cannot be
//! read at all lists nothing and says why (`ledger.status = UNREADABLE` + the cause; the feed's
//! `interest_list` source line).
//!
//! # Retention ([`compact`], in the same transaction as every write)
//!
//! * An active symbol's newest row and its latest `ADD` (its `added_at`) are never removed,
//!   however old.
//! * Every other row older than [`RETAIN_DAYS`] goes: superseded `SET` rows, earlier lives of a
//!   symbol, and every row of a symbol whose newest row is `REMOVE` (absence means the same).
//! * Past [`ROW_CAP`] rows the oldest rows go first until the cap holds, never the newest row of a
//!   symbol nor an active symbol's latest `ADD` (so the cap holds as far as those allow).
//! * An add past [`ACTIVE_MAX`] symbols in that market is refused ([`TOO_MANY`]).
//!
//! # Browser and actor checks — the command door's own
//!
//! Exactly the mute route's: loopback `Host`; for the POST `Origin` equal to this server,
//! `application/json`, the per-process `X-Desk-Token` ([`super::command::check_headers`]), the
//! connection's owner process must be the deployment's operator (`Gate::check_peer`) or the tailnet
//! operator's device through the Tailscale daemon, the actor recorded is the operator principal
//! (`Gate::operator`), with ` via tailscale:<login>` for the tailnet. Its own rate ([`RATE_MAX`] per
//! [`RATE_WINDOW`]) so a list edit never spends the trading commands' budget.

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
use super::briefing::NameIndex;
use super::command::{Refused, check_headers};
use super::envelope::{Effort, Published, SOURCE_KIND, SourceFile};
use super::materializer::now_us;
use super::server::{AppState, json_error, respond};
use crate::legacy_import::SourceStatus;
use crate::legacy_import::py::rfc3339_micros;

/// `ui.interest_list.v1`.
pub const MODEL: &str = "ui.interest_list.v1";
/// The ledger (below `--repo-root`).
pub const DB_FILE: &str = "data/state/desk_interest.sqlite";
/// `meta.schema` of [`DB_FILE`].
pub const SCHEMA: &str = "desk_interest.v1";
/// The schema, applied by this server on its first write.
pub const DDL: &str = "\
CREATE TABLE IF NOT EXISTS meta (
  key TEXT PRIMARY KEY,
  value TEXT NOT NULL
) STRICT;
CREATE TABLE IF NOT EXISTS interest_rows (
  seq INTEGER PRIMARY KEY AUTOINCREMENT,
  actor TEXT NOT NULL CHECK (length(actor) BETWEEN 1 AND 256),
  at_ns INTEGER NOT NULL CHECK (at_ns > 0),
  at TEXT NOT NULL,
  market TEXT NOT NULL CHECK (market IN ('KR', 'US')),
  symbol TEXT NOT NULL CHECK (length(symbol) BETWEEN 1 AND 32),
  action TEXT NOT NULL CHECK (action IN ('ADD', 'REMOVE', 'SET')),
  rank INTEGER,
  note TEXT CHECK (note IS NULL OR length(note) BETWEEN 1 AND 200),
  CHECK ((action = 'REMOVE' AND rank IS NULL AND note IS NULL)
      OR (action <> 'REMOVE' AND rank IS NOT NULL AND rank BETWEEN 1 AND 1000000000))
) STRICT;
CREATE INDEX IF NOT EXISTS interest_rows_by_key ON interest_rows (market, symbol, seq);
CREATE INDEX IF NOT EXISTS interest_rows_by_age ON interest_rows (at_ns);
CREATE TRIGGER IF NOT EXISTS interest_rows_no_update BEFORE UPDATE ON interest_rows
  BEGIN SELECT RAISE(ABORT, 'interest_rows is append-only'); END;
INSERT OR IGNORE INTO meta (key, value) VALUES ('schema', 'desk_interest.v1');
";

/// Active symbols a market's list holds at most; an add past it is refused.
pub const ACTIVE_MAX: usize = 200;
/// The largest stored sort key (the `rank` column's `CHECK`).
pub const RANK_MAX: i64 = 1_000_000_000;
/// History kept besides the active symbols' rows, in days.
pub const RETAIN_DAYS: i64 = 90;
/// Rows the ledger holds at most (each symbol's newest row and an active symbol's latest `ADD`
/// excepted).
pub const ROW_CAP: i64 = 20_000;
/// Longest note, in characters.
pub const NOTE_MAX_CHARS: usize = 200;
/// Largest POST body (a reorder carries the whole list: [`ACTIVE_MAX`] symbols of ≤ 32 bytes).
pub const BODY_MAX: usize = 16_384;
/// POSTs (past the origin, token and operator checks) per [`RATE_WINDOW`].
pub const RATE_MAX: usize = 30;
/// The rate window.
pub const RATE_WINDOW: Duration = Duration::from_secs(60);
/// How long a statement waits for a lock.
const BUSY_TIMEOUT: Duration = Duration::from_secs(2);
const DAY_NS: i64 = 86_400 * 1_000_000_000;

/// The symbol is not in that market's dictionary (an add only).
pub const SYMBOL_UNKNOWN: &str = "INTEREST_SYMBOL_UNKNOWN";
/// Adding what is already in the list.
pub const ALREADY: &str = "INTEREST_ALREADY";
/// Removing or annotating what is not in the list.
pub const NOT_IN_LIST: &str = "INTEREST_NOT_IN_LIST";
/// More than [`ACTIVE_MAX`] symbols in the market's list.
pub const TOO_MANY: &str = "INTEREST_TOO_MANY";
/// The ledger could not be opened, read or written.
pub const LEDGER_UNAVAILABLE: &str = "INTEREST_LEDGER_UNAVAILABLE";
/// No operator principal: the command door is not configured.
pub const NO_OPERATOR: &str = "INTEREST_NO_OPERATOR";
/// A reorder that is not the market's active list in a new order, or a sort key past
/// [`RANK_MAX`].
pub const RANK_INVALID: &str = "INTEREST_RANK_INVALID";

/// A stored action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// `ADD`: into the list, with its rank and note.
    Add,
    /// `REMOVE`: out of the list.
    Remove,
    /// `SET`: a reorder or a note edit — the full rank and note again.
    Set,
}

impl Action {
    /// The stored code.
    pub const fn code(self) -> &'static str {
        match self {
            Action::Add => "ADD",
            Action::Remove => "REMOVE",
            Action::Set => "SET",
        }
    }

    fn from_code(code: &str) -> Option<Action> {
        match code {
            "ADD" => Some(Action::Add),
            "REMOVE" => Some(Action::Remove),
            "SET" => Some(Action::Set),
            _ => None,
        }
    }
}

/// One active interest symbol.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// `KR` · `US`.
    pub market: String,
    /// Venue symbol.
    pub symbol: String,
    /// The owner's order in the market's list, 1..n (dense).
    pub rank: usize,
    /// The stored sort key the order comes from.
    pub sort_key: i64,
    /// The operator's note.
    pub note: Option<String>,
    /// Who added it (the latest `ADD`'s actor; the first readable row's when no `ADD` read).
    pub actor: String,
    /// When it was added (the latest `ADD`, UTC ns); `None` when no `ADD` row of this life read.
    pub added_at_ns: Option<i64>,
    /// Its newest row's instant (UTC ns).
    pub changed_at_ns: i64,
    /// Rows of this symbol that did not read (skipped — the entry is what the readable rows say).
    pub row_defects: usize,
}

/// A ledger row that does not read: skipped and counted.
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
    /// No ledger file: nothing was ever added.
    Missing,
    /// Read: the active symbols (market, then rank order) and the rows that did not read.
    Read {
        /// The active symbols.
        active: Vec<Entry>,
        /// The skipped rows.
        defects: Vec<RowDefect>,
    },
    /// It could not be read: nothing is listed, and this says why.
    Unreadable(String),
}

impl Ledger {
    /// `market`'s active symbols in the owner's order — none unless the ledger read.
    pub fn symbols(&self, market: &str) -> Vec<String> {
        match self {
            Ledger::Read { active, .. } => active
                .iter()
                .filter(|e| e.market == market)
                .map(|e| e.symbol.clone())
                .collect(),
            Ledger::Missing | Ledger::Unreadable(_) => Vec::new(),
        }
    }
}

/// A stored row's state after its action: `(action, actor, at_ns, rank, note)`.
pub type RowState = (Action, String, i64, Option<i64>, Option<String>);

/// One stored row as read, every column checked by the reader (never trusting the schema alone).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredRow {
    /// `seq`.
    pub seq: i64,
    /// The key `(market, symbol)`, when it reads.
    pub key: Option<(String, String)>,
    /// The row, or why it does not read.
    pub row: Result<RowState, String>,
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
fn key_of(market: Option<String>, symbol: Option<String>) -> Option<(String, String)> {
    let market = market.filter(|m| m == "KR" || m == "US")?;
    let symbol = symbol.filter(|s| !s.trim().is_empty() && s.chars().count() <= 32)?;
    Some((market, symbol))
}

/// The rank and note columns of a row with `action`, checked.
fn rank_and_note(
    action: Action,
    rank: ValueRef<'_>,
    note: ValueRef<'_>,
) -> Result<(Option<i64>, Option<String>), String> {
    let note = match note {
        ValueRef::Null => None,
        ValueRef::Text(bytes) => {
            let note =
                std::str::from_utf8(bytes).map_err(|_| "note 이 UTF-8 이 아님".to_string())?;
            if note.trim().is_empty() || note.chars().count() > NOTE_MAX_CHARS {
                return Err(format!("note 이 비었거나 {NOTE_MAX_CHARS}자 넘음"));
            }
            Some(note.to_string())
        }
        _ => return Err("note 이 글이 아님".to_string()),
    };
    match (action, rank) {
        (Action::Remove, ValueRef::Null) if note.is_none() => Ok((None, None)),
        (Action::Remove, _) => Err("REMOVE 줄에 rank · note 가 있음".to_string()),
        (_, ValueRef::Integer(n)) if (1..=RANK_MAX).contains(&n) => Ok((Some(n), note)),
        _ => Err(format!("rank 가 1–{RANK_MAX} 정수가 아님")),
    }
}

/// Every row, oldest first.
fn stored_rows(conn: &Connection) -> rusqlite::Result<Vec<StoredRow>> {
    let mut stmt = conn.prepare(
        "SELECT seq, actor, at_ns, market, symbol, action, rank, note FROM interest_rows ORDER BY seq",
    )?;
    let rows = stmt.query_map([], |r| {
        let seq = r.get::<_, i64>(0)?;
        let key = key_of(text(r.get_ref(3)?), text(r.get_ref(4)?));
        let actor = text(r.get_ref(1)?).filter(|a| !a.trim().is_empty());
        let at_ns = integer(r.get_ref(2)?).filter(|at| *at > 0);
        let action = text(r.get_ref(5)?).as_deref().and_then(Action::from_code);
        let row = match (&key, actor, at_ns, action) {
            (None, ..) => Err("시장 · 종목 중 계약 밖의 값".to_string()),
            (_, None, ..) => Err("actor 가 비었거나 글이 아님".to_string()),
            (_, _, None, _) => Err("at_ns 가 양의 정수가 아님".to_string()),
            (_, _, _, None) => Err("action 이 ADD · REMOVE · SET 이 아님".to_string()),
            (_, Some(actor), Some(at), Some(action)) => {
                rank_and_note(action, r.get_ref(6)?, r.get_ref(7)?)
                    .map(|(rank, note)| (action, actor, at, rank, note))
            }
        };
        Ok(StoredRow { seq, key, row })
    })?;
    rows.collect()
}

/// An interest key: `(market, symbol)`.
type InterestKey = (String, String);

/// A key's fold so far: `Some` while it is in the list.
#[derive(Clone, Debug)]
struct Live {
    sort_key: i64,
    seq: i64,
    note: Option<String>,
    actor: String,
    added_at_ns: Option<i64>,
    changed_at_ns: i64,
}

/// The active set of `rows` (oldest first): per key, in after a readable `ADD` / `SET`, out after
/// a readable `REMOVE`. A row that does not read is a defect, skipped — it never takes a symbol
/// out (a `SET` after an unread `ADD` keeps the symbol in, its `added_at` unknown).
pub fn fold(rows: &[StoredRow]) -> (Vec<Entry>, Vec<RowDefect>) {
    let mut state: BTreeMap<InterestKey, Option<Live>> = BTreeMap::new();
    let mut doubts: BTreeMap<InterestKey, usize> = BTreeMap::new();
    let mut defects = Vec::new();
    for stored in rows {
        match (&stored.key, &stored.row) {
            (Some(key), Ok((action, actor, at, rank, note))) => {
                let slot = state.entry(key.clone()).or_insert(None);
                match (action, rank) {
                    (Action::Remove, _) => *slot = None,
                    (Action::Add, Some(rank)) => {
                        *slot = Some(Live {
                            sort_key: *rank,
                            seq: stored.seq,
                            note: note.clone(),
                            actor: actor.clone(),
                            added_at_ns: Some(*at),
                            changed_at_ns: *at,
                        });
                    }
                    (Action::Set, Some(rank)) => {
                        // A `SET` keeps who added it and when; one with no readable `ADD` before
                        // it keeps the symbol in, its add instant unknown.
                        let (added_by, added_at_ns) = match slot.take() {
                            Some(live) => (live.actor, live.added_at_ns),
                            None => (actor.clone(), None),
                        };
                        *slot = Some(Live {
                            sort_key: *rank,
                            seq: stored.seq,
                            note: note.clone(),
                            actor: added_by,
                            added_at_ns,
                            changed_at_ns: *at,
                        });
                    }
                    // `rank_and_note` gives every `ADD` / `SET` a rank.
                    (Action::Add | Action::Set, None) => {}
                }
            }
            (key, Err(reason)) => {
                defects.push(RowDefect {
                    seq: stored.seq,
                    reason: reason.clone(),
                });
                if let Some(key) = key {
                    *doubts.entry(key.clone()).or_insert(0) += 1;
                }
            }
            (None, Ok(_)) => defects.push(RowDefect {
                seq: stored.seq,
                reason: "시장 · 종목 중 계약 밖의 값".to_string(),
            }),
        }
    }
    let mut by_market: BTreeMap<String, Vec<(String, Live)>> = BTreeMap::new();
    for ((market, symbol), live) in state {
        if let Some(live) = live {
            by_market.entry(market).or_default().push((symbol, live));
        }
    }
    let mut active = Vec::new();
    for (market, mut list) in by_market {
        list.sort_by_key(|(_, live)| (live.sort_key, live.seq));
        for (i, (symbol, live)) in list.into_iter().enumerate() {
            let row_defects = doubts
                .get(&(market.clone(), symbol.clone()))
                .copied()
                .unwrap_or(0);
            active.push(Entry {
                market: market.clone(),
                symbol,
                rank: i + 1,
                sort_key: live.sort_key,
                note: live.note,
                actor: live.actor,
                added_at_ns: live.added_at_ns,
                changed_at_ns: live.changed_at_ns,
                row_defects,
            });
        }
    }
    (active, defects)
}

/// Opens [`DB_FILE`] below `root`: `create` = make it (WAL, schema) — a write; a read of an
/// absent file is `None`.
fn open(root: &Path, create: bool) -> Result<Option<Connection>, String> {
    let path = root.join(DB_FILE);
    if !create && !path.is_file() {
        return Ok(None);
    }
    let fail = |error: rusqlite::Error| format!("관심 목록 기록({DB_FILE})을 열지 못함 — {error}");
    let flags = if create {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)
                .map_err(|error| format!("관심 목록 기록 폴더를 만들지 못함 — {error}"))?;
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
                "관심 목록 기록이 WAL 로 열리지 않음(journal_mode = {mode})"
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
            "관심 목록 기록의 형식이 {} — 이 표면은 {SCHEMA} 만 읽음",
            schema.as_deref().unwrap_or("기록 없음")
        ));
    }
    Ok(Some(conn))
}

/// The ledger below `root`, read-only (the route's, the alert feed's and `interest-symbols`' one
/// reader).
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
        Err(error) => Ledger::Unreadable(format!("관심 목록 기록을 읽지 못함 — {error}")),
    }
}

/// One list command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    /// `INTEREST_ADD`: to the end of the market's list.
    Add {
        /// `KR` · `US`.
        market: String,
        /// Venue symbol.
        symbol: String,
        /// One line, ≤ [`NOTE_MAX_CHARS`].
        note: Option<String>,
    },
    /// `INTEREST_REMOVE`.
    Remove {
        /// `KR` · `US`.
        market: String,
        /// Venue symbol.
        symbol: String,
    },
    /// `INTEREST_REORDER`: the market's whole active list in its new order.
    Reorder {
        /// `KR` · `US`.
        market: String,
        /// Every active symbol of the market once, first = rank 1.
        symbols: Vec<String>,
    },
    /// `INTEREST_NOTE`: the note replaced (`None` = cleared).
    Note {
        /// `KR` · `US`.
        market: String,
        /// Venue symbol.
        symbol: String,
        /// One line, ≤ [`NOTE_MAX_CHARS`].
        note: Option<String>,
    },
}

impl Command {
    /// The market the command names.
    pub fn market(&self) -> &str {
        match self {
            Command::Add { market, .. }
            | Command::Remove { market, .. }
            | Command::Reorder { market, .. }
            | Command::Note { market, .. } => market,
        }
    }

    /// The answer of a written command.
    pub const fn answer(&self) -> &'static str {
        match self {
            Command::Add { .. } => "ADDED",
            Command::Remove { .. } => "REMOVED",
            Command::Reorder { .. } => "REORDERED",
            Command::Note { .. } => "NOTED",
        }
    }
}

/// Drops what retention lets go (module doc "Retention") — inside the caller's transaction.
fn compact(tx: &Connection, now_ns: i64) -> rusqlite::Result<usize> {
    // `newest`: each key's newest row; `live`: those that are not REMOVE (the key is in the
    // list); `added`: an in-list key's latest ADD.
    const KEPT: &str = "\
WITH newest AS (
  SELECT market, symbol, max(seq) AS seq FROM interest_rows GROUP BY market, symbol
), live AS (
  SELECT n.market, n.symbol, n.seq FROM newest n JOIN interest_rows r ON r.seq = n.seq
   WHERE r.action <> 'REMOVE'
), added AS (
  SELECT a.market, a.symbol, max(a.seq) AS seq FROM interest_rows a
    JOIN live l ON l.market = a.market AND l.symbol = a.symbol
   WHERE a.action = 'ADD' GROUP BY a.market, a.symbol
)";
    let before = now_ns.saturating_sub(RETAIN_DAYS.saturating_mul(DAY_NS));
    let aged = tx.execute(
        &format!(
            "{KEPT}
DELETE FROM interest_rows WHERE at_ns < ?1
   AND seq NOT IN (SELECT seq FROM live UNION SELECT seq FROM added)"
        ),
        [before],
    )?;
    let capped = tx.execute(
        &format!(
            "{KEPT}
DELETE FROM interest_rows WHERE seq IN (
  SELECT seq FROM interest_rows
   WHERE seq NOT IN (SELECT seq FROM newest UNION SELECT seq FROM added)
   ORDER BY seq
   LIMIT max(0, (SELECT count(*) FROM interest_rows) - ?1))"
        ),
        [ROW_CAP],
    )?;
    Ok(aged + capped)
}

/// A row to append: `(symbol, action, rank, note)`.
type Append = (String, Action, Option<i64>, Option<String>);

fn unavailable(error: rusqlite::Error) -> Refused {
    Refused(
        StatusCode::SERVICE_UNAVAILABLE,
        LEDGER_UNAVAILABLE,
        format!("관심 목록 기록에 쓰지 못함 — {error}"),
    )
}

/// One command, decided and written in one `BEGIN IMMEDIATE` transaction on `conn` (the writer
/// [`open`]ed with `create`): the market's active list as this reader folds it decides the
/// refusals, then the rows, then [`compact`].
fn apply(
    conn: &mut Connection,
    command: &Command,
    actor: &str,
    now_ns: i64,
) -> Result<(), Refused> {
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(unavailable)?;
    let rows = stored_rows(&tx).map_err(unavailable)?;
    let (active, _) = fold(&rows);
    let market = command.market();
    let listed: Vec<&Entry> = active.iter().filter(|e| e.market == market).collect();
    let find = |symbol: &str| listed.iter().find(|e| e.symbol == symbol).copied();
    let not_in = |symbol: &str| {
        Refused(
            StatusCode::CONFLICT,
            NOT_IN_LIST,
            format!("{market} {symbol} 은 관심 목록에 없음"),
        )
    };
    let mut writes: Vec<Append> = Vec::new();
    match command {
        Command::Add { symbol, note, .. } => {
            if find(symbol).is_some() {
                return Err(Refused(
                    StatusCode::CONFLICT,
                    ALREADY,
                    format!("{market} {symbol} 은 이미 관심 목록에 있음"),
                ));
            }
            if listed.len() >= ACTIVE_MAX {
                return Err(Refused(
                    StatusCode::CONFLICT,
                    TOO_MANY,
                    format!("{market} 관심 목록이 {ACTIVE_MAX}종목 — 먼저 몇 종목을 뺀다"),
                ));
            }
            let rank = listed.iter().map(|e| e.sort_key).max().unwrap_or(0) + 1;
            if rank > RANK_MAX {
                return Err(Refused(
                    StatusCode::CONFLICT,
                    RANK_INVALID,
                    format!(
                        "순서 값이 {RANK_MAX} 를 넘음 — 순서를 한 번 다시 정하면 1부터 다시 매김"
                    ),
                ));
            }
            writes.push((symbol.clone(), Action::Add, Some(rank), note.clone()));
        }
        Command::Remove { symbol, .. } => {
            if find(symbol).is_none() {
                return Err(not_in(symbol));
            }
            writes.push((symbol.clone(), Action::Remove, None, None));
        }
        Command::Note { symbol, note, .. } => {
            let Some(entry) = find(symbol) else {
                return Err(not_in(symbol));
            };
            writes.push((
                symbol.clone(),
                Action::Set,
                Some(entry.sort_key),
                note.clone(),
            ));
        }
        Command::Reorder { symbols, .. } => {
            let unique: BTreeSet<&str> = symbols.iter().map(String::as_str).collect();
            let current: BTreeSet<&str> = listed.iter().map(|e| e.symbol.as_str()).collect();
            if unique.len() != symbols.len() || unique != current {
                return Err(Refused(
                    StatusCode::CONFLICT,
                    RANK_INVALID,
                    format!(
                        "새 순서가 지금 {market} 관심 목록 {}종목을 한 번씩 담지 않음(받은 {}개, 겹침 {}개) — 목록을 다시 읽고 정한다",
                        current.len(),
                        symbols.len(),
                        symbols.len() - unique.len()
                    ),
                ));
            }
            for (i, symbol) in symbols.iter().enumerate() {
                let rank = i64::try_from(i + 1).unwrap_or(RANK_MAX);
                if let Some(entry) = find(symbol)
                    && entry.sort_key != rank
                {
                    writes.push((symbol.clone(), Action::Set, Some(rank), entry.note.clone()));
                }
            }
        }
    }
    let at = rfc3339_micros(now_ns.div_euclid(1_000)).unwrap_or_default();
    for (symbol, action, rank, note) in &writes {
        tx.execute(
            "INSERT INTO interest_rows (actor, at_ns, at, market, symbol, action, rank, note)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![actor, now_ns, at, market, symbol, action.code(), rank, note],
        )
        .map_err(unavailable)?;
    }
    compact(&tx, now_ns).map_err(unavailable)?;
    tx.commit().map_err(unavailable)
}

/// [`write`] for a caller outside this module (an integration test's world): the refusal as
/// `<CODE>: <message>`.
///
/// # Errors
///
/// The refusal: already / not in the list, too many, the rank, the ledger unavailable.
pub fn record(root: &Path, command: &Command, actor: &str, now_ns: i64) -> Result<(), String> {
    write(root, command, actor, now_ns)
        .map_err(|Refused(_, code, message)| format!("{code}: {message}"))
}

/// [`apply`] on the ledger below `root` (created on the first write) — the POST's write.
fn write(root: &Path, command: &Command, actor: &str, now_ns: i64) -> Result<(), Refused> {
    let mut conn = open(root, true)
        .map_err(|why| Refused(StatusCode::SERVICE_UNAVAILABLE, LEDGER_UNAVAILABLE, why))?
        .ok_or_else(|| {
            Refused(
                StatusCode::SERVICE_UNAVAILABLE,
                LEDGER_UNAVAILABLE,
                "관심 목록 기록을 만들지 못함".to_string(),
            )
        })?;
    apply(&mut conn, command, actor, now_ns)
}

// ── the collector's copy ────────────────────────────────────────────────────

/// The last attempt at the collector's copy in this process (G2-T3 M4 (c)): when, what happened
/// (`WRITTEN` · `KEPT_LEDGER_UNREADABLE` · `KEPT_LEDGER_MISSING` · `FAILED`) and why.
#[derive(Clone, Debug, PartialEq, Eq)]
struct CopyState {
    at_ns: i64,
    status: &'static str,
    reason: Option<String>,
}

fn copy_state() -> &'static std::sync::Mutex<Option<CopyState>> {
    static STATE: std::sync::OnceLock<std::sync::Mutex<Option<CopyState>>> =
        std::sync::OnceLock::new();
    STATE.get_or_init(|| std::sync::Mutex::new(None))
}

/// Writes the ledger's active lists, in the owner's order, to the collector's copy below
/// `state_dir` (`stock_stream::live::interest::DeskInterestCopy`), one write at a time in this
/// process (G2-T3 M4). A ledger that does not read writes nothing — the collector keeps the last
/// readable list (an unreadable ledger must never empty the collection targets) — and is
/// `Ok(false)`; no ledger file is an empty list only when no copy exists yet (a copy already there
/// is kept: a missing ledger file is not a list emptied by the owner). Every outcome is kept for
/// the model's `collector_copy` cell.
pub fn publish_copy(root: &Path, state_dir: &Path, now_ns: i64) -> Result<bool, String> {
    static WRITING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = WRITING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let out = publish_copy_once(root, state_dir, now_ns);
    let (status, reason) = match &out {
        Ok(Ok(())) => ("WRITTEN", None),
        Ok(Err(kept)) => (*kept, None),
        Err(why) => ("FAILED", Some(why.clone())),
    };
    *copy_state()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(CopyState {
        at_ns: now_ns,
        status,
        reason,
    });
    out.map(|written| written.is_ok())
}

/// [`publish_copy`]'s write: `Ok(Ok(()))` written, `Ok(Err(status))` kept as it was.
fn publish_copy_once(
    root: &Path,
    state_dir: &Path,
    now_ns: i64,
) -> Result<Result<(), &'static str>, String> {
    use stock_stream::live::interest::{
        DESK_INTEREST_SCHEMA, DeskInterestCopy, desk_interest_path,
    };
    let active = match read(root) {
        Ledger::Missing if desk_interest_path(state_dir).exists() => {
            return Ok(Err("KEPT_LEDGER_MISSING"));
        }
        Ledger::Missing => Vec::new(),
        Ledger::Read { active, .. } => active,
        Ledger::Unreadable(_) => return Ok(Err("KEPT_LEDGER_UNREADABLE")),
    };
    let list = |market: &str| -> Vec<String> {
        let mut of: Vec<&Entry> = active.iter().filter(|e| e.market == market).collect();
        of.sort_by_key(|e| e.rank);
        of.into_iter().map(|e| e.symbol.clone()).collect()
    };
    DeskInterestCopy {
        schema: DESK_INTEREST_SCHEMA.to_string(),
        produced_at_ns: now_ns,
        producer: "stock-surface serve".to_string(),
        kr: list("KR"),
        us: list("US"),
    }
    .write(state_dir)
    .map(Ok)
    .map_err(|error| format!("{}: {error}", state_dir.display()))
}

/// `ui.interest_list.v1` `collector_copy`: the last attempt at the collector's copy in this
/// process — `null` with its reason before the first.
fn collector_copy_cell() -> (Value, Option<Value>) {
    let state = copy_state()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    match state {
        None => (
            Value::Null,
            Some(blank::not_ready(
                "이 서버가 아직 수집기 사본을 쓰지 않음 — 시작 때와 관심 목록 명령 뒤에 씀",
                None,
                None,
                "",
            )),
        ),
        Some(state) => {
            let text = match state.status {
                "WRITTEN" => "수집기 사본을 씀",
                "KEPT_LEDGER_UNREADABLE" => {
                    "관심 목록 기록을 읽지 못해 수집기 사본을 그대로 둠 — 수집기는 마지막으로 읽은 목록을 씀"
                }
                "KEPT_LEDGER_MISSING" => {
                    "관심 목록 기록 파일이 없어 이미 있는 수집기 사본을 그대로 둠"
                }
                _ => "수집기 사본을 쓰지 못함 — 수집기는 마지막으로 읽은 목록을 씀",
            };
            let mut cell = json!({
                "status": state.status,
                "at": rfc3339_micros(state.at_ns.div_euclid(1_000)),
                "text": text,
                "reason": state.reason,
            });
            blank::reason_nulls(&mut cell, |key| match key {
                "reason" => blank::not_applicable("실패가 아님"),
                _ => blank::unjudgeable("기록 시각이 범위 밖", "copy state", "범위 밖"),
            });
            (cell, None)
        }
    }
}

// ── the model ───────────────────────────────────────────────────────────────

/// `ui.interest_list.v1`'s `data` and its source file over the ledger below `root` (`token` = the
/// command door's anti-CSRF token, `answer` = a written command's answer).
pub fn model(
    root: &Path,
    names: &NameIndex,
    token: &str,
    answer: Option<&str>,
) -> (Value, Vec<SourceFile>) {
    let ledger = read(root);
    let (status, reason, active, defects) = match &ledger {
        Ledger::Missing => ("MISSING", None, Vec::new(), Vec::new()),
        Ledger::Read { active, defects } => ("OK", None, active.clone(), defects.clone()),
        Ledger::Unreadable(why) => ("UNREADABLE", Some(why.clone()), Vec::new(), Vec::new()),
    };
    let items: Vec<Value> = active
        .iter()
        .map(|e| {
            let (name, name_reason) = match names.resolve(Some(e.market.as_str()), &e.symbol) {
                Ok((name, _)) => (Some(name), None),
                Err(why) => (None, Some(why)),
            };
            let mut row = json!({
                "market": e.market, "symbol": e.symbol, "name": name, "rank": e.rank,
                "note": e.note, "actor": e.actor,
                "added_at": e.added_at_ns.and_then(|at| rfc3339_micros(at.div_euclid(1_000))),
                "changed_at": rfc3339_micros(e.changed_at_ns.div_euclid(1_000)),
                "row_defects": e.row_defects,
            });
            if let (Some(why), Value::Object(map)) = (name_reason, &mut row) {
                map.insert("name_blank_reason".into(), Value::String(why));
            }
            let added_unread = e.added_at_ns.is_none();
            blank::reason_nulls(&mut row, |key| match key {
                "note" => blank::not_applicable("메모 없음"),
                "added_at" if added_unread => blank::unjudgeable(
                    "넣은 줄(ADD)을 읽지 못함 — 읽은 고치기 줄로 목록에 둠",
                    "interest_rows",
                    "줄 결함",
                ),
                _ => blank::unjudgeable(
                    "기록 시각(ns)이 RFC 3339 로 쓸 수 있는 범위 밖",
                    "at_ns",
                    "범위 밖",
                ),
            });
            row
        })
        .collect();
    let count = |market: &str| active.iter().filter(|e| e.market == market).count();
    let collector_copy = collector_copy_cell();
    let mut data = json!({
        "csrf_token": token,
        "ledger": {
            "status": status,
            "blank_reason": reason.clone().or_else(|| (status == "MISSING").then(|| "아직 넣은 관심 종목 없음 — 관심 편집에서 넣은 종목이 여기 쌓임".to_string())),
        },
        "items": items,
        "counts": {"KR": count("KR"), "US": count("US")},
        "row_defects": defects.iter().map(|d| json!({"table": "interest_rows", "key": d.seq.to_string(), "reason": d.reason})).collect::<Vec<_>>(),
        "answer": answer,
        "collector_copy": collector_copy.0,
        "limits": {
            "active_max": ACTIVE_MAX, "retain_days": RETAIN_DAYS, "row_cap": ROW_CAP,
            "note_max_chars": NOTE_MAX_CHARS, "rate_max": RATE_MAX,
            "rate_window_ms": u64::try_from(RATE_WINDOW.as_millis()).unwrap_or(u64::MAX),
        },
    });
    if let (Some(why), Value::Object(map)) = (collector_copy.1, &mut data) {
        map.insert("collector_copy_blank_reason".into(), why);
    }
    blank::reason_nulls(&mut data, |_| {
        blank::not_applicable("요청 결과가 아닌 조회")
    });
    let file = SourceFile {
        name: "desk_interest",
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
    let names = state.store.names();
    let (data, files) = model(
        state.store.repo_root(),
        &names,
        state.commands.token(),
        answer,
    );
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
    Router::new().route("/api/v1/interest", get(get_route).post(post_route))
}

async fn get_route(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let reading = state.clone();
    match super::blocking::reads()
        .run("interest_list", move || reply(&reading, None, &headers))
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
    command: String,
    market: String,
    #[serde(default)]
    symbol: Option<String>,
    #[serde(default)]
    symbols: Option<Vec<String>>,
    #[serde(default)]
    note: Option<String>,
}

/// The command a body names, or why it does not read (`INVALID_BODY` · `INVALID_MARKET`).
fn command_of(body: Body) -> Result<Command, (&'static str, String)> {
    let market = match body.market.as_str() {
        "KR" | "US" => body.market.clone(),
        _ => return Err(("INVALID_MARKET", "market 은 KR 또는 US".to_string())),
    };
    let invalid = |why: String| ("INVALID_BODY", why);
    let symbol = || {
        body.symbol
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && s.chars().count() <= 32)
            .map(str::to_string)
            .ok_or_else(|| invalid(format!("{} 에는 symbol(1–32자)이 필요", body.command)))
    };
    let note = || -> Result<Option<String>, (&'static str, String)> {
        let note = body
            .note
            .as_deref()
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .map(str::to_string);
        if note
            .as_ref()
            .is_some_and(|n| n.chars().count() > NOTE_MAX_CHARS || n.contains(['\n', '\r']))
        {
            return Err(invalid(format!("메모는 한 줄 {NOTE_MAX_CHARS}자까지")));
        }
        Ok(note)
    };
    match body.command.as_str() {
        "INTEREST_ADD" => Ok(Command::Add {
            market,
            symbol: symbol()?,
            note: note()?,
        }),
        "INTEREST_REMOVE" => Ok(Command::Remove {
            market,
            symbol: symbol()?,
        }),
        "INTEREST_NOTE" => Ok(Command::Note {
            market,
            symbol: symbol()?,
            note: note()?,
        }),
        "INTEREST_REORDER" => {
            let symbols: Vec<String> = body
                .symbols
                .clone()
                .ok_or_else(|| {
                    invalid("INTEREST_REORDER 에는 symbols(새 순서 전체)가 필요".to_string())
                })?
                .into_iter()
                .map(|s| s.trim().to_string())
                .collect();
            if symbols.len() > ACTIVE_MAX {
                return Err(invalid(format!("symbols 는 {ACTIVE_MAX}개까지")));
            }
            Ok(Command::Reorder { market, symbols })
        }
        other => Err(invalid(format!(
            "command 는 INTEREST_ADD · INTEREST_REMOVE · INTEREST_REORDER · INTEREST_NOTE — {other} 아님"
        ))),
    }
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
        .run("interest_peer", move || {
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
                &format!("본문은 {{command, market, symbol?, symbols?, note?}} 만 — {error}"),
            );
        }
    };
    let command = match command_of(body) {
        Ok(command) => command,
        Err((code, why)) => return json_error(StatusCode::UNPROCESSABLE_ENTITY, code, &why),
    };
    if let Command::Add { market, symbol, .. } = &command
        && let Err(why) = state.store.names().resolve(Some(market.as_str()), symbol)
    {
        return Refused(
            StatusCode::UNPROCESSABLE_ENTITY,
            SYMBOL_UNKNOWN,
            format!("{market} 종목 사전에 없는 종목 — {why}"),
        )
        .response();
    }
    let answer = command.answer();
    let root = state.store.repo_root().to_path_buf();
    let state_dir = state.store.instrument().live_state().map(Path::to_path_buf);
    let written = super::blocking::writes()
        .run("interest_write", move || {
            let now_ns = now_us().saturating_mul(1_000);
            let done = write(&root, &command, &actor, now_ns);
            // The collector's copy follows the ledger; a failed copy leaves the command written
            // (the next command or `serve` start writes it again).
            if done.is_ok()
                && let Some(dir) = &state_dir
                && let Err(why) = publish_copy(&root, dir, now_ns)
            {
                eprintln!("interest list: collector copy not written — {why}");
            }
            done
        })
        .await;
    match written {
        Ok(Ok(())) => {}
        Ok(Err(refused)) => return refused.response(),
        Err(denied) => return denied.response(),
    }
    let reading = state.clone();
    match super::blocking::reads()
        .run("interest_list", move || {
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

    fn listed(conn: &Connection, market: &str) -> Vec<String> {
        let (active, _) = fold(&stored_rows(conn).unwrap());
        active
            .into_iter()
            .filter(|e| e.market == market)
            .map(|e| e.symbol)
            .collect()
    }

    fn code(result: Result<(), Refused>) -> &'static str {
        match result {
            Ok(()) => "OK",
            Err(Refused(_, code, _)) => code,
        }
    }

    fn add(symbol: &str) -> Command {
        Command::Add {
            market: "KR".into(),
            symbol: symbol.into(),
            note: None,
        }
    }

    fn remove(symbol: &str) -> Command {
        Command::Remove {
            market: "KR".into(),
            symbol: symbol.into(),
        }
    }

    fn reorder(symbols: &[&str]) -> Command {
        Command::Reorder {
            market: "KR".into(),
            symbols: symbols.iter().map(|s| (*s).to_string()).collect(),
        }
    }

    #[test]
    fn add_remove_reorder_and_note_append_rows_and_refuse_what_does_not_apply() {
        let mut conn = ledger();
        let mut put =
            |command: Command, at: i64| code(apply(&mut conn, &command, "S-1-5-21-1", at));
        assert_eq!(put(remove("005930"), NOW), NOT_IN_LIST);
        assert_eq!(put(add("005930"), NOW), "OK");
        assert_eq!(put(add("005930"), NOW + 1), ALREADY);
        assert_eq!(put(add("000660"), NOW + 2), "OK");
        assert_eq!(put(add("035720"), NOW + 3), "OK");
        // A reorder must be the whole list once: missing, extra and doubled are RANK_INVALID.
        assert_eq!(put(reorder(&["035720", "005930"]), NOW + 4), RANK_INVALID);
        assert_eq!(
            put(reorder(&["035720", "005930", "000660", "051910"]), NOW + 4),
            RANK_INVALID
        );
        assert_eq!(
            put(reorder(&["035720", "035720", "005930"]), NOW + 4),
            RANK_INVALID
        );
        assert_eq!(put(reorder(&["035720", "005930", "000660"]), NOW + 5), "OK");
        assert_eq!(put(remove("005930"), NOW + 6), "OK");
        let note = Command::Note {
            market: "KR".into(),
            symbol: "000660".into(),
            note: Some("HBM".into()),
        };
        assert_eq!(put(note, NOW + 7), "OK");
        let gone = Command::Note {
            market: "KR".into(),
            symbol: "005930".into(),
            note: None,
        };
        assert_eq!(put(gone, NOW + 8), NOT_IN_LIST);
        let (active, defects) = fold(&stored_rows(&conn).unwrap());
        assert!(defects.is_empty());
        let view: Vec<(&str, usize, Option<&str>)> = active
            .iter()
            .map(|e| (e.symbol.as_str(), e.rank, e.note.as_deref()))
            .collect();
        // Dense ranks after the remove; the note kept its rank; the add's instant is kept.
        assert_eq!(view, vec![("035720", 1, None), ("000660", 2, Some("HBM"))]);
        assert_eq!(active[1].added_at_ns, Some(NOW + 2));
        assert_eq!(active[1].changed_at_ns, NOW + 7);
        // Append-only: an update is refused by the schema.
        assert!(
            conn.execute("UPDATE interest_rows SET action = 'ADD'", [])
                .is_err()
        );
        // The other market is its own list.
        assert!(listed(&conn, "US").is_empty());
    }

    #[test]
    fn a_full_market_refuses_an_add_and_the_other_market_still_takes_one() {
        let mut conn = ledger();
        for i in 0..ACTIVE_MAX {
            let at = NOW + i64::try_from(i).unwrap();
            assert_eq!(
                code(apply(&mut conn, &add(&format!("{i:06}")), "op", at)),
                "OK"
            );
        }
        assert_eq!(
            code(apply(&mut conn, &add("999999"), "op", NOW + 1_000)),
            TOO_MANY
        );
        let us = Command::Add {
            market: "US".into(),
            symbol: "MSFT".into(),
            note: None,
        };
        assert_eq!(code(apply(&mut conn, &us, "op", NOW + 1_001)), "OK");
    }

    #[test]
    fn a_row_that_does_not_read_is_counted_and_never_takes_a_symbol_out() {
        let conn = ledger();
        conn.execute_batch("PRAGMA ignore_check_constraints = ON;")
            .unwrap();
        let insert = |market: &str, symbol: &str, action: &str, rank: Option<i64>| {
            conn.execute(
                "INSERT INTO interest_rows (actor, at_ns, at, market, symbol, action, rank, note)
                 VALUES ('op', 1, 'x', ?1, ?2, ?3, ?4, NULL)",
                params![market, symbol, action, rank],
            )
            .unwrap();
        };
        insert("KR", "005930", "ADD", Some(1));
        // An unreadable "remove" does not take 005930 out.
        insert("KR", "005930", "DROP", None);
        // An ADD whose rank is out of contract, then a readable SET: in, its add instant unknown.
        insert("KR", "000660", "ADD", Some(0));
        insert("KR", "000660", "SET", Some(2));
        insert("JP", "7203", "ADD", Some(1));
        let (active, defects) = fold(&stored_rows(&conn).unwrap());
        let view: Vec<(&str, usize, Option<i64>)> = active
            .iter()
            .map(|e| (e.symbol.as_str(), e.row_defects, e.added_at_ns))
            .collect();
        assert_eq!(view, vec![("005930", 1, Some(1)), ("000660", 1, None)]);
        assert_eq!(defects.len(), 3);
    }

    #[test]
    fn retention_keeps_active_symbols_and_recent_history_and_holds_the_cap() {
        let mut conn = ledger();
        let mut put = |command: Command, at: i64| {
            assert_eq!(
                code(apply(&mut conn, &command, "op", at)),
                "OK",
                "{command:?} {at}"
            );
        };
        let old = NOW - 200 * DAY;
        // An old active symbol keeps its ADD and its newest SET; the SET between them goes.
        put(add("000660"), old);
        put(add("051910"), old + 1);
        put(reorder(&["051910", "000660"]), old + 2);
        put(reorder(&["000660", "051910"]), old + 3);
        // An old symbol removed long ago goes entirely.
        put(add("035720"), old + 4);
        put(remove("035720"), old + 5);
        // Recent history stays.
        put(add("005380"), NOW - DAY);
        put(remove("005380"), NOW - DAY + 1);
        put(add("005930"), NOW);
        let rows: Vec<String> = {
            let mut stmt = conn
                .prepare("SELECT symbol || ':' || action || ':' || ifnull(rank, 0) FROM interest_rows ORDER BY seq")
                .unwrap();
            stmt.query_map([], |r| r.get(0))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap()
        };
        // Gone: the first reorder's two SETs (superseded, old) and 035720's whole old life.
        assert_eq!(
            rows,
            vec![
                "000660:ADD:1",
                "051910:ADD:2",
                "000660:SET:1",
                "051910:SET:2",
                "005380:ADD:3",
                "005380:REMOVE:0",
                "005930:ADD:3",
            ]
        );
        assert_eq!(listed(&conn, "KR"), vec!["000660", "051910", "005930"]);
    }

    #[test]
    fn the_cap_drops_the_oldest_rows_and_never_a_symbol_s_newest_or_an_active_add() {
        let conn = ledger();
        let tx = conn.unchecked_transaction().unwrap();
        // One active symbol: its ADD, then ROW_CAP + 10 SETs (note edits), all recent.
        tx.execute(
            "INSERT INTO interest_rows (actor, at_ns, at, market, symbol, action, rank, note)
             VALUES ('op', ?1, 'x', 'US', 'MSFT', 'ADD', 1, NULL)",
            [NOW - 2_000_000],
        )
        .unwrap();
        for i in 0..(ROW_CAP + 10) {
            tx.execute(
                "INSERT INTO interest_rows (actor, at_ns, at, market, symbol, action, rank, note)
                 VALUES ('op', ?1, 'x', 'US', 'MSFT', 'SET', 1, ?2)",
                params![NOW - 1_000_000 + i, format!("n{i}")],
            )
            .unwrap();
        }
        compact(&tx, NOW).unwrap();
        tx.commit().unwrap();
        let count: i64 = conn
            .query_row("SELECT count(*) FROM interest_rows", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, ROW_CAP);
        let (active, _) = fold(&stored_rows(&conn).unwrap());
        assert_eq!(active.len(), 1);
        assert_eq!(active[0].added_at_ns, Some(NOW - 2_000_000));
        assert_eq!(
            active[0].note.as_deref(),
            Some(format!("n{}", ROW_CAP + 9).as_str())
        );
    }

    #[test]
    fn the_collector_copy_follows_the_ledger_in_order_and_an_unreadable_ledger_leaves_it() {
        use stock_stream::live::interest::DeskInterestCopy;
        let dir = std::env::temp_dir().join(format!("interest-copy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let state = dir.join("runtime");
        std::fs::create_dir_all(dir.join("data/state")).unwrap();
        std::fs::create_dir_all(&state).unwrap();
        // No ledger yet: an empty list, written.
        assert_eq!(publish_copy(&dir, &state, NOW), Ok(true));
        let empty = DeskInterestCopy::read(&state).unwrap().unwrap();
        assert!(empty.kr.is_empty() && empty.us.is_empty());
        for (at, symbol) in ["005930", "000660", "035720"].into_iter().enumerate() {
            write(&dir, &add(symbol), "S-1-5-21-1", NOW + at as i64).unwrap();
        }
        write(
            &dir,
            &reorder(&["035720", "005930", "000660"]),
            "S-1-5-21-1",
            NOW + 9,
        )
        .unwrap();
        assert_eq!(publish_copy(&dir, &state, NOW + 10), Ok(true));
        let copy = DeskInterestCopy::read(&state).unwrap().unwrap();
        assert_eq!(copy.kr, ["035720", "005930", "000660"]);
        assert_eq!(copy.produced_at_ns, NOW + 10);
        // A ledger that does not read writes nothing: the collector keeps the last list.
        std::fs::write(dir.join(DB_FILE), b"not a database").unwrap();
        assert_eq!(publish_copy(&dir, &state, NOW + 20), Ok(false));
        assert_eq!(DeskInterestCopy::read(&state).unwrap().unwrap(), copy);
        // G2-T3 M4: no ledger file with a copy already there keeps the copy (never emptied).
        std::fs::remove_file(dir.join(DB_FILE)).unwrap();
        let _ = std::fs::remove_file(dir.join(format!("{DB_FILE}-wal")));
        assert_eq!(publish_copy(&dir, &state, NOW + 30), Ok(false));
        assert_eq!(DeskInterestCopy::read(&state).unwrap().unwrap(), copy);
        let (cell, why) = collector_copy_cell();
        assert!(why.is_none());
        assert_eq!(cell["status"], "KEPT_LEDGER_MISSING");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_unreadable_ledger_lists_nothing_and_says_why() {
        let dir = std::env::temp_dir().join(format!("interest-list-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("data/state")).unwrap();
        assert_eq!(read(&dir), Ledger::Missing);
        std::fs::write(dir.join(DB_FILE), b"not a database").unwrap();
        let ledger = read(&dir);
        assert!(
            matches!(&ledger, Ledger::Unreadable(why) if !why.is_empty()),
            "{ledger:?}"
        );
        assert!(ledger.symbols("KR").is_empty());
        let (data, files) = model(&dir, &NameIndex::default(), "t", None);
        assert_eq!(data["ledger"]["status"], "UNREADABLE");
        assert!(
            data["ledger"]["blank_reason"]
                .as_str()
                .is_some_and(|w| !w.is_empty())
        );
        assert_eq!(files[0].status, SourceStatus::Unreadable);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_body_names_one_command() {
        let body = |raw: Value| command_of(serde_json::from_value::<Body>(raw).unwrap());
        assert_eq!(
            body(
                json!({"command": "INTEREST_ADD", "market": "KR", "symbol": " 005930 ", "note": " 메모 "})
            ),
            Ok(Command::Add {
                market: "KR".into(),
                symbol: "005930".into(),
                note: Some("메모".into())
            })
        );
        assert_eq!(
            body(json!({"command": "INTEREST_ADD", "market": "JP", "symbol": "7203"}))
                .unwrap_err()
                .0,
            "INVALID_MARKET"
        );
        assert_eq!(
            body(json!({"command": "INTEREST_REMOVE", "market": "KR"}))
                .unwrap_err()
                .0,
            "INVALID_BODY"
        );
        assert_eq!(
            body(json!({"command": "INTEREST_NOTE", "market": "KR", "symbol": "005930", "note": "두\n줄"}))
                .unwrap_err()
                .0,
            "INVALID_BODY"
        );
        assert_eq!(
            body(
                json!({"command": "INTEREST_REORDER", "market": "US", "symbols": ["MSFT", "AAPL"]})
            ),
            Ok(Command::Reorder {
                market: "US".into(),
                symbols: vec!["MSFT".into(), "AAPL".into()]
            })
        );
        assert_eq!(
            body(json!({"command": "MUTE", "market": "KR", "symbol": "005930"}))
                .unwrap_err()
                .0,
            "INVALID_BODY"
        );
    }
}
