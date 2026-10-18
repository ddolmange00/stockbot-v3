//! `stock-surface owner-requests`: one settlement of the owner-request ledger
//! (`<observe>/owner_requests.json`, schema `owner_requests.v1`) in Rust — #15 of the Python memory
//! inventory (정민님 2026-10-13 "파이썬 섞여서 메모리 잡아먹는 거 안 나오게 러스트로"). The Python job
//! (`scripts/ops/data_jobs/owner_requests.py`: the retired worker's `_refresh_owner_requests`, its
//! producers in `_worker_slots.py`, `stockbot/surface/owner_requests.py`
//! `record_owner_requests`) imported the whole stack every five minutes (31 MB measured) to read
//! three files. The reader is unchanged: `legacy_import::rules::owner_requests` (`/api/v1/safety`
//! `owner_requests`), which takes a row's id, title, severity and `since_utc` only.
//!
//! ```text
//! stock-surface owner-requests --observe-dir <data/observe> --state-dir <data/state>
//!     [--notify-env-file <digest env file>]
//! ```
//!
//! # The ledger (as `record_owner_requests`)
//!
//! * A request's id is its `kind` (`kind:key` with a key): the same cause raised every run is one
//!   row — a raise moves `last_seen_utc` and overwrites the changeable fields (title, reason,
//!   steps, severity, source, evidence); `since_utc` stays.
//! * A kind evaluated this run that raised nothing resolves its open rows (`resolved_utc`); a kind
//!   whose producer failed was not evaluated and its open rows stay — an unjudged axis is not a
//!   solved one.
//! * A resolved row raised again is reopened: a new event under the same id (`since_utc` and the
//!   notice state start over).
//! * Every open row is kept; resolved rows newest first, up to [`MAX_RETAINED`] rows in all.
//! * A request without a title, a reason or steps is refused: its producer fails.
//! * A damaged ledger is reported (stderr) and replaced by this run's rows, as Python did.
//!
//! # Producers — persisted verdicts only, no network, no order
//!
//! * [`MDC_SHORT_BALANCE`] ([`short_balance`]): the newest publication date of the KRX short
//!   balance ledger (`<state>/krx_supply_short/short_balance/KR_short_balance_<date>.json` — a
//!   directory listing, no file opened) against `KrxShortBalanceProvider.freshness`: LIVE up to 3
//!   KRX sessions. The sessions are counted on the XKRX holiday table the Python desk job publishes
//!   as the desk store's `kr_calendar` observation — the table Python's `kr_is_open_day` reads;
//!   without that table, or for a day it does not know, the fallback is 5 calendar days, as in
//!   Python.
//! * [`SYMBOL_MASTER_GATE_HOLD`] ([`symbol_master_hold`], lead 2026-10-18): the US symbol master's
//!   daily standing run (`stock-migrate symbols us-daily --standing`) held a day at a gate — its
//!   hold marker `<state>/us_identity/archive/nasdaqtrader.hold.json` (`nasdaqtrader_hold.v1`,
//!   written before the day's `GATE_HOLD` report, removed when the day is taken in) is there. While
//!   it is, `archive_us_identity` keeps the held day's directory copy and every new day is skipped
//!   unjudged, so the owner resolves the day with a one-shot `--evidence --apply` before the next
//!   archive (21:40 KST). One row per held date (`kind:<date>`), ACTION; it resolves when the
//!   marker goes. A marker that does not read as that schema raises `kind:unreadable` (the archive
//!   keeps the copy on that side too).
//! * [`RETIRED_KINDS`]: the AAII survey's and the SPDR sector holdings' terms requests went with
//!   their collectors and the two collection gates (`AAII_SENTIMENT_ENABLED`,
//!   `SPDR_SECTOR_HOLDINGS_ENABLED`; `--gate-env-file` with them) — lead 2026-10-18: a commercial
//!   source whose terms do not explicitly permit our automated use is removed
//!   (`docs/research/2026-10-18-source-terms-addendum.md` C9: AAII's terms have no automation or
//!   storage clause and its Disclaimer could not be read; C10: ssga.com). A retired kind counts as
//!   evaluated every run with nothing raised, so an open row of it resolves (`resolved_utc`) instead
//!   of staying open as an unjudged axis; the row is kept, and the files those collectors stored
//!   stay (owner decision).
//!
//! # Notice (lead 2026-10-14)
//!
//! An open ACTION/URGENT row not yet notified is sent to Telegram when `--notify-env-file` gives
//! the digest credentials (exactly `TELEGRAM_BOT_TOKEN` and `TELEGRAM_CHAT_ID` are read; a blank
//! or `your-…` value is no channel). The attempt is written to the ledger — synced and renamed —
//! **before** the send, so a restart never sends twice. A failure is recorded (`notify_error`: the
//! failure kind and the HTTP status, never the URL — the token is in its path — nor the answer
//! body) and retried once on the next run. After [`NOTIFY_ATTEMPTS`] attempts, or after an attempt
//! whose outcome was never recorded (the process ended mid-send), the row is not sent again; the
//! ledger and the desk still carry the request. Without a channel nothing is marked, so a later
//! run with one sends. Python marked nothing before the send and retried a failure every run.
//!
//! Exit: 0 = settled, or another run holds `<state>/data_jobs/owner_requests.lock` (the Python
//! job's lock) · 2 = the ledger could not be written · 64 = a usage error. One JSON line on stdout
//! (ids and counts — no reason text, no value of an env file); producer and notice failures,
//! and a damaged ledger, also on stderr.

use std::collections::BTreeSet;
use std::fmt;
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use chrono::{DateTime, NaiveDate, TimeDelta, Utc};
use serde_json::{Map, Value, json};
use stock_data::calendar::TradingDayVerdict;
use stock_stream::config::EnvFile;
use stock_stream::public_http::{PublicHttp, PublicHttpError};

use super::clock::iso_utc;
use super::kr_index::KrHolidayTable;
use super::market_data::write_json;
use super::store::DeskStore;

/// The ledger's schema.
pub const OWNER_REQUESTS_SCHEMA: &str = "owner_requests.v1";
/// The ledger's file in the observe directory (`owner_requests_path`).
pub const LEDGER_FILE: &str = "owner_requests.json";
/// Rows kept in all: every open row, then resolved rows newest first.
pub const MAX_RETAINED: usize = 50;
/// Sends one opening of a request may take: the first, and one retry after a recorded failure.
pub const NOTIFY_ATTEMPTS: u64 = 2;

/// The current state may make a trading judgement wrong.
pub const SEVERITY_URGENT: &str = "URGENT";
/// The owner's hand is needed (a data axis is stopped).
pub const SEVERITY_ACTION: &str = "ACTION";
/// A fact to know; not counted on the desk's badge, never sent.
pub const SEVERITY_INFO: &str = "INFO";
const SEVERITIES: [&str; 3] = [SEVERITY_URGENT, SEVERITY_ACTION, SEVERITY_INFO];
const ATTENTION: [&str; 2] = [SEVERITY_ACTION, SEVERITY_URGENT];
/// The notice state a reopened row starts over without.
const NOTICE_FIELDS: [&str; 3] = ["notify_attempts", "notify_attempted_utc", "notify_error"];

/// Re-collect the KRX MDC short-balance CSV (a login session only a person has).
pub const MDC_SHORT_BALANCE: &str = "KRX_MDC_SHORT_BALANCE_RECOLLECT";
/// A US symbol-master day held at a gate whose directory copy is protected (module doc, "Producers").
pub const SYMBOL_MASTER_GATE_HOLD: &str = "SYMBOL_MASTER_GATE_HOLD";
/// The standing run's hold marker below the state directory: `archive_us_identity --out` =
/// `<state>/us_identity/archive`, `stock_migrate::us_daily::HOLD_MARKER` there.
const HOLD_MARKER: [&str; 3] = ["us_identity", "archive", "nasdaqtrader.hold.json"];
/// `stock_migrate::us_daily::HOLD_SCHEMA`.
const HOLD_SCHEMA: &str = "nasdaqtrader_hold.v1";
/// Kinds whose producer was retired (module doc, "Producers"): evaluated every run, nothing raised
/// — the AAII and SPDR terms requests (lead 2026-10-18).
pub const RETIRED_KINDS: [&str; 2] = ["AAII_SENTIMENT_TERMS", "SPDR_SECTOR_HOLDINGS_TERMS"];
/// The only names read from `--notify-env-file`.
pub const TELEGRAM_KEYS: [&str; 2] = ["TELEGRAM_BOT_TOKEN", "TELEGRAM_CHAT_ID"];

/// `krx_short_balance_ledger_dir` below the state directory.
const SHORT_BALANCE_DIR: [&str; 2] = ["krx_supply_short", "short_balance"];
const SHORT_BALANCE_PREFIX: &str = "KR_short_balance_";
/// `_MAX_FRESH_SESSIONS`: publication is T+2, a person a day late makes 3.
const MAX_FRESH_SESSIONS: i64 = 3;
/// `_MAX_FRESH_CALENDAR_DAYS`: 3 sessions over a weekend, when the calendar does not know a day.
const MAX_FRESH_CALENDAR_DAYS: i64 = 5;
/// `UNSUPPORTED_REASON`.
const UNSUPPORTED_REASON: &str = "공매도 순보유잔고 원장 없음 — KRX MDC 세션 수동 수집(CSV → data/inbox/krx_mdc/short_balance/) 필요";
/// `_session_gap`'s note when the calendar does not know a day.
const CALENDAR_NOTE: &str = "XKRX 캘린더가 덮지 않는 구간 — 캘린더일 폴백";
/// `TelegramNotifier.from_settings(..., timeout=4.0)` of the worker's notifier.
const TELEGRAM_TIMEOUT: Duration = Duration::from_secs(4);
const TELEGRAM_PLACEHOLDER: &str = "your-";

// ── values as Python reads them ─────────────────────────────────────────────────────────────────

/// Python truthiness of a JSON value.
fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::Number(number) => number.as_f64().is_some_and(|n| n != 0.0),
        Value::String(text) => !text.is_empty(),
        Value::Array(items) => !items.is_empty(),
        Value::Object(map) => !map.is_empty(),
    }
}

/// `str(value)` of a JSON value as Python would print it.
fn py_str(value: &Value) -> String {
    match value {
        Value::Null => "None".to_owned(),
        Value::Bool(true) => "True".to_owned(),
        Value::Bool(false) => "False".to_owned(),
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// `str(row.get(key) or "")`.
fn text_or_empty(value: Option<&Value>) -> String {
    value
        .filter(|value| truthy(value))
        .map_or_else(String::new, py_str)
}

/// `row.get(key) is not None`.
fn is_set(value: Option<&Value>) -> bool {
    value.is_some_and(|value| !value.is_null())
}

// ── requests ────────────────────────────────────────────────────────────────────────────────────

/// One request a producer raises; its id comes from its value ([`OwnerRequest::request_id`]).
#[derive(Clone, Debug, PartialEq)]
pub struct OwnerRequest {
    /// The axis (one of the producer kinds).
    pub kind: String,
    /// The instance within the kind (`""` = the kind is the id).
    pub key: String,
    /// What to do, one line.
    pub title: String,
    /// Why now.
    pub reason: String,
    /// The steps, in order (never empty).
    pub how_to: Vec<String>,
    /// One of [`SEVERITY_URGENT`], [`SEVERITY_ACTION`], [`SEVERITY_INFO`].
    pub severity: &'static str,
    /// The provider the verdict belongs to.
    pub source: String,
    /// The verdict's inputs.
    pub evidence: Map<String, Value>,
}

impl OwnerRequest {
    /// `kind`, or `kind:key`.
    pub fn request_id(&self) -> String {
        if self.key.is_empty() {
            self.kind.clone()
        } else {
            format!("{}:{}", self.kind, self.key)
        }
    }

    /// `OwnerRequest.__post_init__`: a request without a title, a reason or steps is noise, not
    /// work for the owner.
    fn check(&self) -> Result<(), String> {
        if self.kind.trim().is_empty() {
            return Err("owner request kind must not be empty".to_owned());
        }
        if self.title.trim().is_empty() || self.reason.trim().is_empty() {
            return Err(format!(
                "owner request {} needs a title and a reason",
                self.kind
            ));
        }
        if self.how_to.is_empty() {
            return Err(format!("owner request {} needs how_to steps", self.kind));
        }
        if !SEVERITIES.contains(&self.severity) {
            return Err(format!("unknown owner request severity {}", self.severity));
        }
        Ok(())
    }

    /// `_row`: a new row (or a reopened one's fields).
    fn row(&self, stamp: &str) -> Map<String, Value> {
        let mut row = Map::new();
        row.insert("request_id".to_owned(), json!(self.request_id()));
        row.insert("kind".to_owned(), json!(self.kind));
        row.insert("key".to_owned(), json!(self.key));
        row.insert("title".to_owned(), json!(self.title));
        row.insert("reason".to_owned(), json!(self.reason));
        row.insert("how_to".to_owned(), json!(self.how_to));
        row.insert("severity".to_owned(), json!(self.severity));
        row.insert("source".to_owned(), json!(self.source));
        row.insert("evidence".to_owned(), Value::Object(self.evidence.clone()));
        row.insert("since_utc".to_owned(), json!(stamp));
        row.insert("last_seen_utc".to_owned(), json!(stamp));
        row.insert("resolved_utc".to_owned(), Value::Null);
        row.insert("notified_utc".to_owned(), Value::Null);
        row
    }
}

fn steps(lines: &[&str]) -> Vec<String> {
    lines.iter().map(|line| (*line).to_owned()).collect()
}

// ── the ledger ──────────────────────────────────────────────────────────────────────────────────

/// What a read of the ledger found (`read_json_state`: absence and damage are different facts).
#[derive(Clone, Debug, PartialEq)]
pub enum LedgerRead {
    /// No ledger yet.
    Missing,
    /// The file could not be read or is not a JSON object.
    Unreadable(String),
    /// The rows with a request id (`_load_rows`).
    Rows(Vec<Map<String, Value>>),
}

/// Reads the ledger at `path`.
pub fn read_ledger(path: &Path) -> LedgerRead {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return LedgerRead::Missing,
        Err(error) => return LedgerRead::Unreadable(error.kind().to_string()),
    };
    let Ok(Value::Object(document)) = serde_json::from_slice::<Value>(&bytes) else {
        return LedgerRead::Unreadable("not a JSON object".to_owned());
    };
    let rows = match document.get("requests") {
        Some(Value::Array(rows)) => rows
            .iter()
            .filter_map(Value::as_object)
            .filter(|row| row.get("request_id").is_some_and(truthy))
            .cloned()
            .collect(),
        _ => Vec::new(),
    };
    LedgerRead::Rows(rows)
}

/// What one settlement changed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Settlement {
    /// Ids opened for the first time.
    pub opened: Vec<String>,
    /// Resolved ids raised again.
    pub reopened: Vec<String>,
    /// Open ids of an evaluated kind that nothing raised.
    pub resolved: Vec<String>,
}

/// `record_owner_requests`' settlement (module doc, "The ledger") of `rows` by this run's `active`
/// requests; `evaluated` = the kinds whose producer finished. `rows` keeps the ledger's order (a
/// later row of a repeated id replaces the earlier one in its place, as Python's dict); a new id
/// is appended.
pub fn settle(
    rows: &mut Vec<Map<String, Value>>,
    active: &[OwnerRequest],
    evaluated: &BTreeSet<String>,
    stamp: &str,
) -> Settlement {
    let mut by_id: Vec<(String, Map<String, Value>)> = Vec::new();
    for row in rows.drain(..) {
        let id = text_or_empty(row.get("request_id"));
        match by_id.iter_mut().find(|(known, _)| *known == id) {
            Some(slot) => slot.1 = row,
            None => by_id.push((id, row)),
        }
    }
    let mut kinds = evaluated.clone();
    let mut active_ids = BTreeSet::new();
    let mut out = Settlement::default();
    for request in active {
        kinds.insert(request.kind.clone());
        let id = request.request_id();
        active_ids.insert(id.clone());
        let Some(at) = by_id.iter().position(|(known, _)| *known == id) else {
            by_id.push((id.clone(), request.row(stamp)));
            out.opened.push(id);
            continue;
        };
        let existing = &mut by_id[at].1;
        if is_set(existing.get("resolved_utc")) {
            // A resolved cause raised again is a new event: the same id (the history reads as one
            // line), a new start and a new notice.
            for (key, value) in request.row(stamp) {
                existing.insert(key, value);
            }
            for key in NOTICE_FIELDS {
                existing.remove(key);
            }
            out.reopened.push(id);
            continue;
        }
        for (key, value) in [
            ("title", json!(request.title)),
            ("reason", json!(request.reason)),
            ("how_to", json!(request.how_to)),
            ("severity", json!(request.severity)),
            ("source", json!(request.source)),
            ("evidence", Value::Object(request.evidence.clone())),
            ("last_seen_utc", json!(stamp)),
        ] {
            existing.insert(key.to_owned(), value);
        }
    }
    for (id, row) in &mut by_id {
        if active_ids.contains(id.as_str()) || is_set(row.get("resolved_utc")) {
            continue;
        }
        if !kinds.contains(&text_or_empty(row.get("kind"))) {
            continue; // not judged this run — never resolved silently
        }
        row.insert("resolved_utc".to_owned(), json!(stamp));
        out.resolved.push(id.clone());
    }
    *rows = by_id.into_iter().map(|(_, row)| row).collect();
    out
}

/// `_sort_key`: severity rank (an unknown one last), then `since_utc`.
fn sort_key(row: &Map<String, Value>) -> (usize, String) {
    let severity = row
        .get("severity")
        .filter(|value| truthy(value))
        .map_or_else(|| SEVERITY_INFO.to_owned(), py_str);
    let rank = SEVERITIES
        .iter()
        .position(|name| *name == severity)
        .unwrap_or(SEVERITIES.len());
    (rank, text_or_empty(row.get("since_utc")))
}

/// `_retain`: every open row (severity, then since), then resolved rows newest first up to
/// [`MAX_RETAINED`] in all.
pub fn retain(rows: Vec<Map<String, Value>>) -> Vec<Map<String, Value>> {
    let (mut open, mut resolved): (Vec<_>, Vec<_>) = rows
        .into_iter()
        .partition(|row| !is_set(row.get("resolved_utc")));
    open.sort_by_key(sort_key);
    resolved.sort_by(|a, b| {
        text_or_empty(b.get("resolved_utc")).cmp(&text_or_empty(a.get("resolved_utc")))
    });
    resolved.truncate(MAX_RETAINED.saturating_sub(open.len()));
    open.extend(resolved);
    open
}

/// Writes the ledger (synced, renamed over the old file).
fn write_ledger(path: &Path, rows: &[Map<String, Value>], stamp: &str) -> Result<(), String> {
    write_json(
        path,
        &json!({
            "schema": OWNER_REQUESTS_SCHEMA,
            "generated_at_utc": stamp,
            "requests": rows,
        }),
    )
}

// ── the notice ──────────────────────────────────────────────────────────────────────────────────

/// Whether `row` is sent this run (module doc, "Notice").
fn notice_due(row: &Map<String, Value>) -> bool {
    if is_set(row.get("resolved_utc")) || row.get("notified_utc").is_some_and(truthy) {
        return false;
    }
    if !ATTENTION.contains(&text_or_empty(row.get("severity")).as_str()) {
        return false;
    }
    let attempts = row
        .get("notify_attempts")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    attempts == 0 || (attempts < NOTIFY_ATTEMPTS && is_set(row.get("notify_error")))
}

/// `_notify_message`: one line, the first step only (the desk shows the rest).
pub fn notice_text(row: &Map<String, Value>) -> String {
    let first = row
        .get("how_to")
        .filter(|value| truthy(value))
        .and_then(Value::as_array)
        .and_then(|steps| steps.first())
        .map_or_else(|| "—".to_owned(), py_str);
    let field = |key: &str| row.get(key).map_or_else(|| "None".to_owned(), py_str);
    format!(
        "[owner 요청 · {}] {} — {} (첫 단계: {first})",
        field("severity"),
        field("title"),
        field("reason")
    )
}

/// A notice channel.
pub trait Notify {
    /// Sends `text`; the error names the failure kind (and status), nothing of the channel's
    /// credentials.
    fn send(&self, text: &str) -> impl std::future::Future<Output = Result<(), String>> + Send;
}

/// Telegram `sendMessage` with the digest credentials (module doc, "Notice").
pub struct Telegram {
    http: PublicHttp,
    token: String,
    chat_id: String,
}

impl fmt::Debug for Telegram {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Telegram { .. }")
    }
}

impl Telegram {
    /// The channel of the digest env file at `path` ([`TELEGRAM_KEYS`] only), or why there is
    /// none — the error's code or the names' absence, never a line of the file.
    pub fn from_env_file(path: &Path, http: PublicHttp) -> Result<Telegram, String> {
        let env = EnvFile::read_only(path, &TELEGRAM_KEYS)
            .map_err(|error| format!("digest env file unreadable ({})", error.code()))?;
        let value = |name: &str| {
            env.get(name)
                .map(str::trim)
                .filter(|value| !value.is_empty() && !value.starts_with(TELEGRAM_PLACEHOLDER))
                .map(str::to_owned)
        };
        match (value("TELEGRAM_BOT_TOKEN"), value("TELEGRAM_CHAT_ID")) {
            (Some(token), Some(chat_id)) => Ok(Telegram {
                http,
                token,
                chat_id,
            }),
            _ => Err("텔레그램 자격증명 부재/placeholder".to_owned()),
        }
    }
}

/// A send's failure as recorded: the kind, and the status of a refused answer.
fn failure_word(error: &PublicHttpError) -> String {
    if error.kind == "HTTPStatusError" {
        format!("{} {}", error.kind, error.detail)
    } else {
        error.kind.to_owned()
    }
}

impl Notify for Telegram {
    fn send(&self, text: &str) -> impl std::future::Future<Output = Result<(), String>> + Send {
        let url = format!("https://api.telegram.org/bot{}/sendMessage", self.token);
        let body = json!({"chat_id": self.chat_id, "text": text, "disable_web_page_preview": true});
        async move {
            self.http
                .post_keyed(&url, &body, TELEGRAM_TIMEOUT)
                .await
                .map_err(|error| failure_word(&error))
        }
    }
}

// ── producers ───────────────────────────────────────────────────────────────────────────────────

/// Today in Korea (KST, no daylight saving).
fn kst_date(now: DateTime<Utc>) -> NaiveDate {
    now.checked_add_signed(TimeDelta::hours(9))
        .unwrap_or(now)
        .date_naive()
}

/// `_ledger_dates` up to `today`: the newest publication date (`YYYYMMDD`) of the ledger files.
fn latest_publication(dir: &Path, today: &str) -> Result<Option<String>, String> {
    if !dir.is_dir() {
        return Ok(None);
    }
    let entries = std::fs::read_dir(dir)
        .map_err(|error| format!("{} unreadable ({})", dir.display(), error.kind()))?;
    let mut latest: Option<String> = None;
    for entry in entries {
        let entry =
            entry.map_err(|error| format!("{} unreadable ({})", dir.display(), error.kind()))?;
        if !entry.path().is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(stem) = name
            .strip_prefix(SHORT_BALANCE_PREFIX)
            .and_then(|rest| rest.strip_suffix(".json"))
        else {
            continue;
        };
        if stem.len() != 8 || !stem.bytes().all(|b| b.is_ascii_digit()) || stem > today {
            continue;
        }
        if latest.as_deref().is_none_or(|known| stem > known) {
            latest = Some(stem.to_owned());
        }
    }
    Ok(latest)
}

/// `_session_gap`: the KRX sessions from `latest` to `today`, not counting `latest` itself; `None`
/// when the calendar does not know a day (or there is none).
fn session_gap(
    latest: NaiveDate,
    today: NaiveDate,
    calendar: Option<&dyn TradingDayVerdict>,
) -> Option<i64> {
    let calendar = calendar?;
    let mut sessions = 0_i64;
    let mut day = latest;
    while day <= today {
        if calendar.is_open_day(day)? {
            sessions += 1;
        }
        day = day.succ_opt()?;
    }
    Some((sessions - 1).max(0))
}

/// `KrxShortBalanceProvider.freshness`.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Freshness {
    state: &'static str,
    last: Option<String>,
    gap: Option<i64>,
    reason: Option<String>,
}

fn freshness(
    latest: Option<&str>,
    today: NaiveDate,
    calendar: Option<&dyn TradingDayVerdict>,
) -> Result<Freshness, String> {
    let Some(latest) = latest else {
        return Ok(Freshness {
            state: "UNSUPPORTED",
            last: None,
            gap: None,
            reason: Some(UNSUPPORTED_REASON.to_owned()),
        });
    };
    let published = NaiveDate::parse_from_str(latest, "%Y%m%d")
        .map_err(|_| format!("short balance ledger date {latest} is not a date"))?;
    let last = Some(latest.to_owned());
    Ok(match session_gap(published, today, calendar) {
        Some(gap) if gap <= MAX_FRESH_SESSIONS => Freshness {
            state: "LIVE",
            last,
            gap: Some(gap),
            reason: None,
        },
        Some(gap) => Freshness {
            state: "STALE",
            last,
            gap: Some(gap),
            reason: Some(format!(
                "MDC 세션 수동 수집 필요 — 마지막 공표일 {latest}({gap} 거래일 전)"
            )),
        },
        None => {
            let days = (today - published).num_days();
            if days <= MAX_FRESH_CALENDAR_DAYS {
                Freshness {
                    state: "LIVE",
                    last,
                    gap: None,
                    reason: Some(CALENDAR_NOTE.to_owned()),
                }
            } else {
                Freshness {
                    state: "STALE",
                    last,
                    gap: None,
                    reason: Some(format!(
                        "MDC 세션 수동 수집 필요 — 마지막 공표일 {latest}({days}일 전, {CALENDAR_NOTE})"
                    )),
                }
            }
        }
    })
}

/// `_owner_request_short_balance`: the KRX MDC short-balance re-collection, `None` while the
/// ledger is LIVE (module doc, "Producers").
///
/// # Errors
///
/// The ledger directory cannot be listed; a ledger date is no date.
pub fn short_balance(
    now: DateTime<Utc>,
    state_dir: &Path,
    calendar: Option<&dyn TradingDayVerdict>,
) -> Result<Option<OwnerRequest>, String> {
    let today = kst_date(now);
    let trading_date = today.format("%Y%m%d").to_string();
    let dir = state_dir
        .join(SHORT_BALANCE_DIR[0])
        .join(SHORT_BALANCE_DIR[1]);
    let latest = latest_publication(&dir, &trading_date)?;
    let fresh = freshness(latest.as_deref(), today, calendar)?;
    if fresh.state == "LIVE" {
        return Ok(None);
    }
    let reason = if fresh.state == "UNSUPPORTED" {
        "공매도 순보유잔고 원장이 비어 있습니다 — 이 축은 수집 전까지 무신호입니다.".to_owned()
    } else {
        format!(
            "마지막 공표일 {}{} — 신선도 계약(3 거래일)을 넘겨 판단 소비가 멈췄습니다.",
            fresh.last.as_deref().unwrap_or("None"),
            fresh
                .gap
                .map_or_else(String::new, |gap| format!("({gap} 거래일 전)"))
        )
    };
    let mut evidence = Map::new();
    evidence.insert("state".to_owned(), json!(fresh.state));
    evidence.insert("last_published_for".to_owned(), json!(fresh.last));
    evidence.insert("session_gap".to_owned(), json!(fresh.gap));
    evidence.insert("checked_for_trading_date".to_owned(), json!(trading_date));
    evidence.insert("freshness_reason".to_owned(), json!(fresh.reason));
    Ok(Some(OwnerRequest {
        kind: MDC_SHORT_BALANCE.to_owned(),
        key: String::new(),
        title: "공매도 순보유잔고 CSV 재수집(KRX MDC 로그인 세션)".to_owned(),
        reason,
        how_to: steps(&[
            "크롬에서 KRX 정보데이터시스템 로그인 세션을 연 채 [33001] 개별종목 공매도 순보유잔고 화면을 연다(공표는 T+2 지연이 정상이다).",
            "KOSPI·KOSDAQ 을 각각 CSV 로 내려받는다(무세션 조회는 HTTP 400 LOGOUT 이라 로그인이 필수다).",
            "받은 파일을 data/inbox/krx_mdc/short_balance/<KOSPI|KOSDAQ>_<공표일 YYYYMMDD>.csv 이름으로 둔다(날짜 = 파일 안의 조회일자).",
            "다음 워커 틱이 자동으로 임포트한다 — 별도 명령은 없고, 이 요청이 사라지는 것이 완료 신호다.",
            "여러 날짜를 한 번에 되받을 때는 lead 가 같은 MDC 페이지에서 window.__ingest([날짜…]) 로 루프백 수신기에 밀어 넣는다(2026-09-06 482파일 실적).",
        ]),
        severity: SEVERITY_ACTION,
        source: "stockbot.markets.kr.sources.krx_short_balance_inbox".to_owned(),
        evidence,
    }))
}

/// The request of a held US symbol-master day, `None` without a hold marker (module doc,
/// "Producers").
///
/// # Errors
///
/// None so far — an unreadable marker is a request of its own, never a producer failure.
pub fn symbol_master_hold(state_dir: &Path) -> Result<Option<OwnerRequest>, String> {
    let path = HOLD_MARKER
        .iter()
        .fold(state_dir.to_path_buf(), |path, part| path.join(part));
    let shown = path.display().to_string();
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Ok(Some(unreadable_hold(&shown, &error.kind().to_string()))),
    };
    let doc = serde_json::from_slice::<Value>(&bytes)
        .ok()
        .filter(|doc| doc.get("schema") == Some(&json!(HOLD_SCHEMA)));
    let text = |key: &str| {
        doc.as_ref()
            .and_then(|doc| doc.get(key))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned()
    };
    let day = text("date_et");
    if NaiveDate::parse_from_str(&day, "%Y-%m-%d").is_err() {
        return Ok(Some(unreadable_hold(
            &shown,
            "not nasdaqtrader_hold.v1 with a date_et",
        )));
    }
    let failed = text("failed_gates");
    let report = text("report");
    let resolve = text("resolve");
    let mut evidence = Map::new();
    evidence.insert("held_day".to_owned(), json!(day));
    evidence.insert("failed_gates".to_owned(), json!(failed));
    evidence.insert("report".to_owned(), json!(report));
    evidence.insert("written_at_utc".to_owned(), json!(text("written_at_utc")));
    evidence.insert("marker".to_owned(), json!(shown));
    Ok(Some(OwnerRequest {
        kind: SYMBOL_MASTER_GATE_HOLD.to_owned(),
        key: day.clone(),
        title: format!(
            "미장 종목 마스터 {day} 일일 갱신 보류 — 근거 확인 후 일회 반영(다음 보관 21:40 KST 전)"
        ),
        reason: format!(
            "{day} 이(가) 관문에서 보류됐습니다({failed}). 그날 거래소 목록 사본은 보관이 지키고 있고, 풀릴 때까지 새 날은 판정 없이 건너뜁니다(DIRECTORY_COPY_HELD) — 보관 한 번마다 하루씩 늘어납니다."
        ),
        how_to: vec![
            format!(
                "{day} 보류를 확인한다: 데스크 시스템 > 데이터 > 종목 마스터 일일 갱신, 보고서 {report} 의 보류 관문·변경 목록."
            ),
            "보류된 닫힘·개명마다 공시 근거(SEC Form 25 / 15-12 · 8-K)를 CSV 한 줄씩 적는다: kind,ticker,new_ticker,venue,date,accession(첫 줄 = 머리글).".to_owned(),
            format!(
                "오늘 날짜의 APPROVED-BY-OWNER 승인 파일을 두고 일회 반영을 실행한다: {resolve}"
            ),
            "기한: 다음 보관(예약 21:40 KST) 전 — 지나도 사본은 지켜지지만 그날도 판정 없이 건너뛴다.".to_owned(),
            "반영되면 보류 표지가 지워지고 보관이 다시 사본을 바꾼다 — 이 요청이 사라지는 것이 완료 신호다.".to_owned(),
        ],
        severity: SEVERITY_ACTION,
        source: "stock-migrate symbols us-daily --standing".to_owned(),
        evidence,
    }))
}

/// The request of a hold marker that does not read as [`HOLD_SCHEMA`].
fn unreadable_hold(path: &str, why: &str) -> OwnerRequest {
    let mut evidence = Map::new();
    evidence.insert("marker".to_owned(), json!(path));
    evidence.insert("error".to_owned(), json!(why));
    OwnerRequest {
        kind: SYMBOL_MASTER_GATE_HOLD.to_owned(),
        key: "unreadable".to_owned(),
        title: "미장 종목 마스터 보류 표지를 읽지 못함 — 보관이 사본을 계속 지키는 중".to_owned(),
        reason: format!(
            "{path}: {why} — 보관은 안전하게 사본을 지키고 새 날은 판정 없이 건너뜁니다. 다음 상시 실행(21:55 KST)이 보류 없이 끝나면 표지를 지웁니다."
        ),
        how_to: steps(&[
            "표지 파일을 확인한다(nasdaqtrader_hold.v1 — schema · date_et).",
            "보류된 날이 없다면 다음 상시 실행(21:55 KST)이 지운다 — 그 뒤에도 남으면 lead 에게 알린다.",
        ]),
        severity: SEVERITY_ACTION,
        source: "stock-migrate symbols us-daily --standing".to_owned(),
        evidence,
    }
}

// ── one run ─────────────────────────────────────────────────────────────────────────────────────

/// The inputs of one settlement.
pub struct Settle<'a, N: Notify> {
    /// The ledger's directory (and the desk store's).
    pub observe_dir: &'a Path,
    /// The short-balance ledger's root.
    pub state_dir: &'a Path,
    /// The notice channel; `None` = none (nothing is marked).
    pub notifier: Option<&'a N>,
    /// The run's instant.
    pub now: DateTime<Utc>,
}

/// The XKRX table of the desk store's `kr_calendar` row, and how it was found.
fn stored_calendar(observe_dir: &Path) -> (Option<KrHolidayTable>, String) {
    match DeskStore::in_observe_dir(observe_dir).read_observation("kr_calendar") {
        Ok(row) => match row.as_ref().and_then(KrHolidayTable::from_observation) {
            Some(table) => (Some(table), "stored".to_owned()),
            None => (None, "absent".to_owned()),
        },
        Err(error) => (None, format!("unreadable ({error})")),
    }
}

/// One settlement (module doc): the producers, the ledger, the notice. The summary line.
///
/// # Errors
///
/// The ledger could not be written.
pub async fn settle_once<N: Notify>(input: Settle<'_, N>) -> Result<Value, String> {
    let stamp = iso_utc(input.now);
    let path = input.observe_dir.join(LEDGER_FILE);
    let (mut rows, ledger_read) = match read_ledger(&path) {
        LedgerRead::Missing => (Vec::new(), "missing".to_owned()),
        LedgerRead::Unreadable(why) => {
            eprintln!("owner requests: ledger unreadable ({why}) — this run's rows replace it");
            (Vec::new(), format!("unreadable ({why})"))
        }
        LedgerRead::Rows(rows) => (rows, "read".to_owned()),
    };
    let (calendar, calendar_read) = stored_calendar(input.observe_dir);
    let produced = [
        (
            MDC_SHORT_BALANCE,
            short_balance(
                input.now,
                input.state_dir,
                calendar
                    .as_ref()
                    .map(|table| table as &dyn TradingDayVerdict),
            ),
        ),
        (SYMBOL_MASTER_GATE_HOLD, symbol_master_hold(input.state_dir)),
    ];
    let mut active = Vec::new();
    // A retired kind is judged with nothing raised: its open rows resolve (module doc).
    let mut evaluated: BTreeSet<String> = RETIRED_KINDS
        .iter()
        .map(|kind| (*kind).to_owned())
        .collect();
    let mut failures = Vec::new();
    for (kind, result) in produced {
        let checked = result.and_then(|request| {
            if let Some(raised) = &request {
                raised.check()?;
            }
            Ok(request)
        });
        match checked {
            Ok(request) => {
                evaluated.insert(kind.to_owned());
                active.extend(request);
            }
            Err(why) => {
                // One axis' failure does not stop the others; its open rows stay.
                eprintln!("owner requests: producer {kind} failed: {why}");
                failures.push(json!({"kind": kind, "error": why}));
            }
        }
    }
    let settled = settle(&mut rows, &active, &evaluated, &stamp);

    let mut notified = Vec::new();
    let mut notify_failed = Vec::new();
    if let Some(notifier) = input.notifier {
        let due: Vec<usize> = (0..rows.len())
            .filter(|at| notice_due(&rows[*at]))
            .collect();
        if !due.is_empty() {
            for at in &due {
                let row = &mut rows[*at];
                let attempts = row
                    .get("notify_attempts")
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                row.insert("notify_attempts".to_owned(), json!(attempts + 1));
                row.insert("notify_attempted_utc".to_owned(), json!(stamp));
                row.insert("notify_error".to_owned(), Value::Null);
            }
            // The attempts are durable before any send: a restart never sends twice.
            write_ledger(&path, &retain(rows.clone()), &stamp)?;
            for at in due {
                let text = notice_text(&rows[at]);
                let id = text_or_empty(rows[at].get("request_id"));
                match notifier.send(&text).await {
                    Ok(()) => {
                        rows[at].insert("notified_utc".to_owned(), json!(stamp));
                        notified.push(id);
                    }
                    Err(why) => {
                        eprintln!("owner requests: notice of {id} failed: {why}");
                        rows[at].insert("notify_error".to_owned(), json!(why));
                        notify_failed.push(id);
                    }
                }
            }
        }
    }

    let kept = retain(rows);
    write_ledger(&path, &kept, &stamp)?;
    let open: Vec<&Map<String, Value>> = kept
        .iter()
        .filter(|row| !is_set(row.get("resolved_utc")))
        .collect();
    let attention = open
        .iter()
        .filter(|row| ATTENTION.contains(&text_or_empty(row.get("severity")).as_str()))
        .count();
    Ok(json!({
        "service": "stock-surface",
        "mode": "owner-requests",
        "ledger": path,
        "ledger_read": ledger_read,
        "calendar": calendar_read,
        "opened": settled.opened,
        "reopened": settled.reopened,
        "resolved": settled.resolved,
        "notified": notified,
        "notify_failed": notify_failed,
        "open_count": open.len(),
        "attention_count": attention,
        "producer_failures": failures,
    }))
}

// ── the command ─────────────────────────────────────────────────────────────────────────────────

/// The arguments of one run.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OwnerRequestsArgs {
    /// `--observe-dir`: the ledger, the desk store.
    pub observe_dir: PathBuf,
    /// `--state-dir`: the short-balance ledger and the job lock.
    pub state_dir: PathBuf,
    /// `--notify-env-file`: the digest env file (Telegram); `None` = no notice.
    pub notify_env_file: Option<PathBuf>,
}

impl OwnerRequestsArgs {
    /// Parses the arguments after `owner-requests`.
    ///
    /// # Errors
    ///
    /// An unknown flag, a missing value, a missing directory.
    pub fn parse(args: impl IntoIterator<Item = String>) -> Result<OwnerRequestsArgs, String> {
        let (mut observe, mut state, mut notify) = (None, None, None);
        let mut iter = args.into_iter();
        while let Some(flag) = iter.next() {
            let mut value = |name: &str| {
                iter.next()
                    .map(PathBuf::from)
                    .ok_or_else(|| format!("{name} expects a value"))
            };
            match flag.as_str() {
                "--observe-dir" => observe = Some(value("--observe-dir")?),
                "--state-dir" => state = Some(value("--state-dir")?),
                "--notify-env-file" => notify = Some(value("--notify-env-file")?),
                other => return Err(format!("unknown flag {other:?}")),
            }
        }
        Ok(OwnerRequestsArgs {
            observe_dir: observe.ok_or("--observe-dir is required")?,
            state_dir: state.ok_or("--state-dir is required")?,
            notify_env_file: notify,
        })
    }
}

/// `single_run`: the job lock `<state>/data_jobs/owner_requests.lock` (an OS lock, released when
/// the process ends); `None` = another run holds it.
fn job_lock(state_dir: &Path) -> Result<Option<File>, String> {
    let dir = state_dir.join("data_jobs");
    std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    let file = OpenOptions::new()
        .read(true)
        .append(true)
        .create(true)
        .open(dir.join("owner_requests.lock"))
        .map_err(|error| error.to_string())?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(std::fs::TryLockError::Error(error)) => Err(error.to_string()),
    }
}

/// Entry point of `stock-surface owner-requests <args…>`.
pub fn main(args: impl IntoIterator<Item = String>) -> ExitCode {
    let args = match OwnerRequestsArgs::parse(args) {
        Ok(args) => args,
        Err(error) => {
            eprintln!("stock-surface owner-requests refused: {error}");
            return ExitCode::from(64);
        }
    };
    let _lock = match job_lock(&args.state_dir) {
        Ok(Some(lock)) => lock,
        Ok(None) => {
            println!(
                "{}",
                json!({"service": "stock-surface", "mode": "owner-requests", "skipped": "another run holds the lock"})
            );
            return ExitCode::SUCCESS;
        }
        Err(error) => {
            eprintln!("stock-surface owner-requests: job lock: {error}");
            return ExitCode::from(2);
        }
    };
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("stock-surface owner-requests: no runtime: {error}");
            return ExitCode::from(2);
        }
    };
    let notifier = match &args.notify_env_file {
        None => Err("텔레그램 채널 미설정".to_owned()),
        Some(path) => PublicHttp::new("stock-surface owner-requests")
            .map_err(|error| error.code().to_owned())
            .and_then(|http| Telegram::from_env_file(path, http)),
    };
    if let Err(why) = &notifier {
        eprintln!("owner request notify: {why} — 요청은 원장·데스크 카드로만 전달합니다");
    }
    let result = runtime.block_on(settle_once(Settle {
        observe_dir: &args.observe_dir,
        state_dir: &args.state_dir,
        notifier: notifier.as_ref().ok(),
        now: Utc::now(),
    }));
    match result {
        Ok(line) => {
            println!("{line}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("stock-surface owner-requests: ledger not written: {error}");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::super::testing::scratch_dir;
    use super::*;

    fn at(text: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(text)
            .expect("an instant")
            .with_timezone(&Utc)
    }

    fn request(kind: &str, severity: &'static str, reason: &str) -> OwnerRequest {
        OwnerRequest {
            kind: kind.to_owned(),
            key: String::new(),
            title: format!("{kind} title"),
            reason: reason.to_owned(),
            how_to: vec!["first step".to_owned(), "second".to_owned()],
            severity,
            source: "test".to_owned(),
            evidence: Map::new(),
        }
    }

    fn kinds(list: &[&str]) -> BTreeSet<String> {
        list.iter().map(|kind| (*kind).to_owned()).collect()
    }

    fn row_of<'a>(rows: &'a [Map<String, Value>], id: &str) -> &'a Map<String, Value> {
        rows.iter()
            .find(|row| row.get("request_id") == Some(&json!(id)))
            .expect("the row")
    }

    /// `record_owner_requests`: one row per id, `since_utc` kept on a raise, a quiet evaluated kind
    /// resolved, an unevaluated kind left open, a resolved row reopened as a new event.
    #[test]
    fn the_ledger_settles_as_record_owner_requests() {
        let mut rows = Vec::new();
        let first = settle(
            &mut rows,
            &[
                request("A", SEVERITY_ACTION, "r1"),
                request("B", SEVERITY_INFO, "r1"),
            ],
            &kinds(&["A", "B"]),
            "t1",
        );
        assert_eq!(first.opened, ["A", "B"]);
        let second = settle(
            &mut rows,
            &[request("A", SEVERITY_URGENT, "r2")],
            &kinds(&["A"]),
            "t2",
        );
        assert_eq!(
            second,
            Settlement::default(),
            "B was not evaluated: it stays open"
        );
        let a = row_of(&rows, "A");
        assert_eq!(
            (
                a["since_utc"].clone(),
                a["last_seen_utc"].clone(),
                a["reason"].clone(),
                a["severity"].clone()
            ),
            (json!("t1"), json!("t2"), json!("r2"), json!("URGENT"))
        );
        assert!(row_of(&rows, "B")["resolved_utc"].is_null());
        let third = settle(&mut rows, &[], &kinds(&["A", "B"]), "t3");
        assert_eq!(third.resolved, ["A", "B"]);
        rows[0].insert("notify_attempts".to_owned(), json!(2));
        rows[0].insert("notified_utc".to_owned(), json!("t1"));
        let fourth = settle(
            &mut rows,
            &[request("A", SEVERITY_ACTION, "r4")],
            &kinds(&["A"]),
            "t4",
        );
        assert_eq!(fourth.reopened, ["A"]);
        let a = row_of(&rows, "A");
        assert_eq!(
            (
                a["since_utc"].clone(),
                a["resolved_utc"].clone(),
                a["notified_utc"].clone()
            ),
            (json!("t4"), Value::Null, Value::Null)
        );
        assert!(
            a.get("notify_attempts").is_none(),
            "a new event starts its notice over"
        );
    }

    /// Every open row is kept past the cap; resolved rows newest first fill the rest.
    #[test]
    fn retain_keeps_every_open_row() {
        let mut rows: Vec<Map<String, Value>> = (0..55)
            .map(|i| request(&format!("R{i:02}"), SEVERITY_INFO, "r").row("t0"))
            .collect();
        for (i, row) in rows.iter_mut().enumerate().take(3) {
            row.insert("resolved_utc".to_owned(), json!(format!("t{i:02}")));
        }
        let kept = retain(rows.clone());
        assert_eq!(
            kept.len(),
            52,
            "52 open rows past the cap, no room for a resolved one"
        );
        let mut few = rows[..12].to_vec();
        few[11].insert("severity".to_owned(), json!("URGENT"));
        let kept = retain(few);
        assert_eq!(kept[0]["request_id"], json!("R11"), "URGENT first");
        assert_eq!(
            kept[9]["resolved_utc"],
            json!("t02"),
            "then resolved, newest first"
        );
        assert_eq!(kept.len(), 12);
    }

    /// The short-balance freshness contract: no ledger = UNSUPPORTED; up to 3 sessions LIVE on the
    /// stored XKRX table; 4 STALE; without a table, 5 calendar days.
    #[test]
    fn short_balance_freshness() {
        let state = scratch_dir("owner-short");
        let now = at("2026-10-14T03:00:00Z"); // Wed 12:00 KST
        let raised = short_balance(now, &state, None)
            .expect("judged")
            .expect("raised");
        assert_eq!(raised.evidence["state"], json!("UNSUPPORTED"));
        assert_eq!(
            raised.evidence["freshness_reason"],
            json!(UNSUPPORTED_REASON)
        );
        let dir = state.join("krx_supply_short").join("short_balance");
        std::fs::create_dir_all(&dir).expect("dir");
        for name in [
            "KR_short_balance_20261008.json",
            "KR_short_balance_20261020.json",
            "other.json",
        ] {
            std::fs::write(dir.join(name), "{}").expect("file");
        }
        // Weekdays open, 10-09 (한글날) closed: 10-08 → 10-14 = 10-12, 10-13, 10-14 = 3 sessions.
        let table = KrHolidayTable::from_observation(&json!({
            "schema": "xkrx_holidays.v1", "status": "OBSERVED",
            "first_session": "2026-01-02", "last_session": "2026-12-30",
            "closed_weekdays": ["2026-10-09"], "open_weekend_days": [], "ad_hoc_closures": []
        }))
        .expect("table");
        let calendar = Some(&table as &dyn TradingDayVerdict);
        assert_eq!(
            short_balance(now, &state, calendar).expect("judged"),
            None,
            "LIVE"
        );
        let later = at("2026-10-15T03:00:00Z");
        let stale = short_balance(later, &state, calendar)
            .expect("judged")
            .expect("raised");
        assert_eq!(stale.evidence["session_gap"], json!(4));
        assert_eq!(stale.evidence["last_published_for"], json!("20261008"));
        assert!(
            stale
                .reason
                .starts_with("마지막 공표일 20261008(4 거래일 전)")
        );
        // No table: 10-08 → 10-13 = 5 calendar days LIVE, 10-14 = 6 STALE.
        assert_eq!(
            short_balance(at("2026-10-13T03:00:00Z"), &state, None).expect("judged"),
            None
        );
        let fallback = short_balance(now, &state, None)
            .expect("judged")
            .expect("raised");
        assert_eq!(fallback.evidence["session_gap"], Value::Null);
        assert!(
            fallback.evidence["freshness_reason"]
                .as_str()
                .unwrap_or("")
                .contains("6일 전")
        );
        let _ = std::fs::remove_dir_all(state);
    }

    /// Lead 2026-10-18: an open row of a retired kind (the AAII / SPDR terms requests, their
    /// producers gone with the collectors) resolves on the next run and is kept.
    #[tokio::test]
    async fn an_open_row_of_a_retired_kind_resolves() {
        let observe = scratch_dir("owner-retired-o");
        let state = scratch_dir("owner-retired-s");
        std::fs::create_dir_all(&observe).expect("dir");
        let ledger = observe.join(LEDGER_FILE);
        let mut rows = Vec::new();
        settle(
            &mut rows,
            &[
                request(RETIRED_KINDS[0], SEVERITY_ACTION, "r"),
                request(RETIRED_KINDS[1], SEVERITY_INFO, "r"),
            ],
            &kinds(&RETIRED_KINDS),
            "2026-10-01T00:00:00Z",
        );
        write_ledger(&ledger, &rows, "t").expect("written");
        let run = run_at(&observe, &state, None, "2026-10-18T00:00:00Z").await;
        assert_eq!(run["resolved"].as_array().map(Vec::len), Some(2));
        let LedgerRead::Rows(rows) = read_ledger(&ledger) else {
            panic!("rows")
        };
        for kind in RETIRED_KINDS {
            let row = row_of(&rows, kind);
            assert!(is_set(row.get("resolved_utc")), "{kind} resolved");
            assert_eq!(row["since_utc"], json!("2026-10-01T00:00:00Z"));
        }
        let _ = std::fs::remove_dir_all(observe);
        let _ = std::fs::remove_dir_all(state);
    }

    /// Lead 2026-10-18: a held US symbol-master day's marker raises one ACTION row per date with the
    /// one-shot command; the row resolves when the marker goes; an unreadable marker raises too.
    #[tokio::test]
    async fn a_held_symbol_master_day_raises_until_its_marker_goes() {
        let observe = scratch_dir("owner-hold-o");
        let state = scratch_dir("owner-hold-s");
        std::fs::create_dir_all(&observe).expect("dir");
        let archive = state.join("us_identity").join("archive");
        std::fs::create_dir_all(&archive).expect("dir");
        let marker = archive.join("nasdaqtrader.hold.json");
        std::fs::write(
            &marker,
            json!({
                "schema": "nasdaqtrader_hold.v1", "date_et": "2026-10-07",
                "failed_gates": "gate 5 runner universe: IBM RENAMED (CikPair)",
                "written_at_utc": "2026-10-08T01:55:00Z", "report": "daily/2026-10-07.json",
                "resolve": "stock-migrate symbols us-daily --day 2026-10-07 --evidence <filings.csv> --apply"
            })
            .to_string(),
        )
        .expect("marker");
        let raised = symbol_master_hold(&state).expect("judged").expect("raised");
        assert_eq!(
            (raised.request_id(), raised.severity),
            (
                "SYMBOL_MASTER_GATE_HOLD:2026-10-07".to_owned(),
                SEVERITY_ACTION
            )
        );
        assert!(raised.reason.contains("gate 5"), "{}", raised.reason);
        assert!(
            raised
                .how_to
                .iter()
                .any(|step| step.contains("--evidence <filings.csv>")),
            "{:?}",
            raised.how_to
        );
        let first = run_at(&observe, &state, None, "2026-10-08T02:00:00Z").await;
        assert!(
            first["opened"]
                .as_array()
                .is_some_and(|ids| ids.contains(&json!("SYMBOL_MASTER_GATE_HOLD:2026-10-07"))),
            "{first}"
        );
        std::fs::remove_file(&marker).expect("released");
        assert_eq!(symbol_master_hold(&state).expect("judged"), None);
        let second = run_at(&observe, &state, None, "2026-10-08T15:00:00Z").await;
        assert!(
            second["resolved"]
                .as_array()
                .is_some_and(|ids| ids.contains(&json!("SYMBOL_MASTER_GATE_HOLD:2026-10-07"))),
            "{second}"
        );
        std::fs::write(&marker, "{").expect("damaged");
        let unreadable = symbol_master_hold(&state).expect("judged").expect("raised");
        assert_eq!(
            unreadable.request_id(),
            "SYMBOL_MASTER_GATE_HOLD:unreadable"
        );
        let _ = std::fs::remove_dir_all(observe);
        let _ = std::fs::remove_dir_all(state);
    }

    /// A channel that records what the ledger said at each send and answers from a script.
    struct Recorder {
        ledger: PathBuf,
        answers: Mutex<Vec<Result<(), String>>>,
        seen: Mutex<Vec<(String, Option<u64>)>>,
    }

    impl Notify for Recorder {
        fn send(&self, text: &str) -> impl std::future::Future<Output = Result<(), String>> + Send {
            let marked = match read_ledger(&self.ledger) {
                LedgerRead::Rows(rows) => rows
                    .iter()
                    .find(|row| row.get("kind") == Some(&json!(MDC_SHORT_BALANCE)))
                    .and_then(|row| row.get("notify_attempts").and_then(Value::as_u64)),
                _ => None,
            };
            self.seen
                .lock()
                .expect("seen")
                .push((text.to_owned(), marked));
            let answer = self
                .answers
                .lock()
                .expect("answers")
                .pop()
                .unwrap_or(Ok(()));
            async move { answer }
        }
    }

    async fn run_at(observe: &Path, state: &Path, notifier: Option<&Recorder>, now: &str) -> Value {
        settle_once(Settle {
            observe_dir: observe,
            state_dir: state,
            notifier,
            now: at(now),
        })
        .await
        .expect("settled")
    }

    /// Lead 2026-10-14: the attempt is in the ledger before the send; a recorded failure is retried
    /// once on the next run and never again; INFO is never sent; without a channel nothing is
    /// marked.
    #[tokio::test]
    async fn the_notice_is_marked_before_the_send_and_retried_once() {
        let observe = scratch_dir("owner-notice-o");
        let state = scratch_dir("owner-notice-s");
        std::fs::create_dir_all(&observe).expect("dir");
        let ledger = observe.join(LEDGER_FILE);
        // An open INFO row of a kind nobody evaluates: kept open, never sent.
        write_ledger(
            &ledger,
            &[request("INFO_NOTE", SEVERITY_INFO, "r").row("t0")],
            "t0",
        )
        .expect("written");
        let recorder = Recorder {
            ledger: ledger.clone(),
            // the first send fails, its one retry succeeds
            answers: Mutex::new(vec![Err("HTTPStatusError status 502".to_owned())]),
            seen: Mutex::new(Vec::new()),
        };
        let quiet = run_at(&observe, &state, None, "2026-10-14T00:00:00Z").await;
        assert_eq!(quiet["notified"], json!([]));
        let LedgerRead::Rows(rows) = read_ledger(&ledger) else {
            panic!("rows")
        };
        assert!(
            rows.iter().all(|row| row.get("notify_attempts").is_none()),
            "no channel, no mark"
        );

        let first = run_at(&observe, &state, Some(&recorder), "2026-10-14T00:05:00Z").await;
        assert_eq!(
            first["notify_failed"].as_array().map(Vec::len),
            Some(1),
            "short balance"
        );
        let second = run_at(&observe, &state, Some(&recorder), "2026-10-14T00:10:00Z").await;
        assert_eq!(
            second["notified"].as_array().map(Vec::len),
            Some(1),
            "one retry"
        );
        let third = run_at(&observe, &state, Some(&recorder), "2026-10-14T00:15:00Z").await;
        assert_eq!(third["notified"], json!([]), "notified once — never again");
        let seen = recorder.seen.lock().expect("seen").clone();
        assert_eq!(seen.len(), 2);
        let marks: Vec<Option<u64>> = seen.iter().map(|(_, marked)| *marked).collect();
        assert_eq!(
            marks,
            [Some(1), Some(2)],
            "each attempt was in the ledger before its send"
        );
        assert!(
            seen.iter().all(|(text, _)| !text.contains("INFO_NOTE")),
            "INFO is never sent"
        );
        assert!(seen[0].0.starts_with("[owner 요청 · ACTION] "));

        // An attempt whose outcome was never written (the process ended mid-send) is not resent.
        let LedgerRead::Rows(mut rows) = read_ledger(&ledger) else {
            panic!("rows")
        };
        for row in &mut rows {
            row.insert("notified_utc".to_owned(), Value::Null);
            row.insert("notify_attempts".to_owned(), json!(1));
            row.insert("notify_error".to_owned(), Value::Null);
        }
        write_ledger(&ledger, &rows, "t").expect("written");
        let after_crash = run_at(&observe, &state, Some(&recorder), "2026-10-14T00:20:00Z").await;
        assert_eq!(after_crash["notified"], json!([]));
        assert_eq!(recorder.seen.lock().expect("seen").len(), 2);
        let _ = std::fs::remove_dir_all(observe);
        let _ = std::fs::remove_dir_all(state);
    }

    /// The digest env file yields its two names only; a placeholder is no channel; the channel's
    /// `Debug` shows nothing of it.
    #[test]
    fn the_telegram_channel_reads_two_names() {
        let dir = scratch_dir("owner-telegram");
        std::fs::create_dir_all(&dir).expect("dir");
        let env = dir.join("digest.env");
        std::fs::write(
            &env,
            "KIS_APP_SECRET=trading-secret-value\nTELEGRAM_BOT_TOKEN=12345:bot-token-value\nTELEGRAM_CHAT_ID=987\n",
        )
        .expect("env");
        let http = PublicHttp::new("test").expect("client");
        let channel = Telegram::from_env_file(&env, http.clone()).expect("channel");
        assert_eq!(format!("{channel:?}"), "Telegram { .. }");
        std::fs::write(
            &env,
            "TELEGRAM_BOT_TOKEN=your-token\nTELEGRAM_CHAT_ID=987\n",
        )
        .expect("env");
        assert!(Telegram::from_env_file(&env, http.clone()).is_err());
        assert!(Telegram::from_env_file(&dir.join("absent.env"), http).is_err());
        let refused = PublicHttpError {
            kind: "HTTPStatusError",
            detail: "status 401".to_owned(),
        };
        assert_eq!(failure_word(&refused), "HTTPStatusError status 401");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_arguments_of_a_run() {
        let parse =
            |list: &[&str]| OwnerRequestsArgs::parse(list.iter().map(|arg| (*arg).to_owned()));
        let ok = parse(&[
            "--observe-dir",
            "o",
            "--state-dir",
            "s",
            "--notify-env-file",
            "d",
        ])
        .expect("parsed");
        assert_eq!(ok.notify_env_file, Some(PathBuf::from("d")));
        assert!(parse(&["--state-dir", "s"]).is_err());
        assert!(parse(&["--observe-dir", "o", "--state-dir", "s", "--no-notify"]).is_err());
    }
}
