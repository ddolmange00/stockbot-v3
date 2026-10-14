//! `stock-surface owner-requests`: one settlement of the owner-request ledger
//! (`<observe>/owner_requests.json`, schema `owner_requests.v1`) in Rust — #15 of the Python memory
//! inventory (정민님 2026-10-13 "파이썬 섞여서 메모리 잡아먹는 거 안 나오게 러스트로"). The Python job
//! (`scripts/ops/data_jobs/owner_requests.py`: the retired worker's `_refresh_owner_requests`, its
//! three producers in `_worker_slots.py`, `stockbot/surface/owner_requests.py`
//! `record_owner_requests`) imported the whole stack every five minutes (31 MB measured) to read
//! three files. The reader is unchanged: `legacy_import::rules::owner_requests` (`/api/v1/safety`
//! `owner_requests`), which takes a row's id, title, severity and `since_utc` only.
//!
//! ```text
//! stock-surface owner-requests --observe-dir <data/observe> --state-dir <data/state>
//!     [--gate-env-file <producer env file>] [--notify-env-file <digest env file>]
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
//! * [`AAII_TERMS`] ([`aaii_terms`]) and [`SPDR_TERMS`] ([`spdr_terms`]): the collection gate
//!   (`AAII_SENTIMENT_ENABLED`, `SPDR_SECTOR_HOLDINGS_ENABLED` of the producer env file,
//!   `--gate-env-file`: exactly those two names are read, every other line dropped before its
//!   value is parsed — [`EnvFile::read_only`]) and the refresh stamp the collector leaves in the
//!   observe directory. Without the file the gates read closed, as Python's producer view of a
//!   missing file; a value that is not a boolean fails that producer (`Settings.get_bool`).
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
/// Confirm the AAII survey's terms (a bot wall).
pub const AAII_TERMS: &str = "AAII_SENTIMENT_TERMS";
/// Confirm the SPDR sector holdings' publisher terms.
pub const SPDR_TERMS: &str = "SPDR_SECTOR_HOLDINGS_TERMS";
/// The AAII collection gate (the producer env file).
pub const AAII_ENABLED_KEY: &str = "AAII_SENTIMENT_ENABLED";
/// The SPDR collection gate (the producer env file).
pub const SPDR_ENABLED_KEY: &str = "SPDR_SECTOR_HOLDINGS_ENABLED";
/// The only names read from `--gate-env-file`.
pub const GATE_KEYS: [&str; 2] = [AAII_ENABLED_KEY, SPDR_ENABLED_KEY];
/// The only names read from `--notify-env-file`.
pub const TELEGRAM_KEYS: [&str; 2] = ["TELEGRAM_BOT_TOKEN", "TELEGRAM_CHAT_ID"];

/// Where the gates live, as the steps name it (the value is never read for a step).
const TRADER_ENV_LABEL: &str = "env/trade.env";
/// `stockbot.markets.us.sources.aaii_sentiment.LICENSE_STATUS`.
const AAII_LICENSE_STATUS: &str = "TOS_UNVERIFIED_BOT_WALL";
/// `stockbot.markets.us.sources.spdr_sector_holdings.LICENSE_STATUS`.
const SPDR_LICENSE_STATUS: &str = "PUBLISHER_TERMS_UNVERIFIED";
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
const CALENDAR_NOTE: &str = "XKRX 캘린더 미상 구간 — 캘린더일 폴백";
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

/// The collection gates (`--gate-env-file`, [`GATE_KEYS`] only).
#[derive(Debug, Default)]
pub struct Gates {
    env: Option<EnvFile>,
    refused: Option<String>,
}

impl Gates {
    /// No file: every gate closed (Python's producer view of a missing env file).
    pub fn closed() -> Gates {
        Gates::default()
    }

    /// The gates of `path`; a missing file is [`Gates::closed`], an unreadable one fails both
    /// gate producers with the error's code.
    pub fn read(path: &Path) -> Gates {
        if !path.is_file() {
            return Gates::closed();
        }
        match EnvFile::read_only(path, &GATE_KEYS) {
            Ok(env) => Gates {
                env: Some(env),
                refused: None,
            },
            Err(error) => Gates {
                env: None,
                refused: Some(format!("gate env file unreadable ({})", error.code())),
            },
        }
    }

    /// `Settings.get_bool(name, False)`: absent or blank = false; a value that is no boolean is
    /// refused (fail closed, the value not shown).
    fn enabled(&self, name: &str) -> Result<bool, String> {
        if let Some(why) = &self.refused {
            return Err(why.clone());
        }
        let Some(raw) = self.env.as_ref().and_then(|env| env.get(name)) else {
            return Ok(false);
        };
        match raw.trim().to_uppercase().as_str() {
            "" | "0" | "FALSE" | "NO" | "OFF" => Ok(false),
            "1" | "TRUE" | "YES" | "ON" => Ok(true),
            _ => Err(format!("{name} must be a boolean (true/false)")),
        }
    }
}

/// `read_json_or_none(path) or {}`: absence is empty; a damaged file or one that is not an
/// object fails the producer (a broken stamp is not an empty one).
fn read_stamp(path: &Path) -> Result<Map<String, Value>, String> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Map::new()),
        Err(error) => return Err(format!("{} unreadable ({})", path.display(), error.kind())),
    };
    match serde_json::from_slice::<Value>(&bytes) {
        Ok(Value::Object(map)) => Ok(map),
        Ok(Value::Null) => Ok(Map::new()),
        Ok(_) => Err(format!("{} is not a JSON object", path.display())),
        Err(error) => Err(format!("{} is not JSON ({error})", path.display())),
    }
}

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

/// `_owner_request_aaii_terms`: the AAII terms request, `None` while collection is on and its last
/// run was OK (or there was none yet).
///
/// # Errors
///
/// The gate is not a boolean or its file unreadable; the stamp is damaged.
pub fn aaii_terms(observe_dir: &Path, gates: &Gates) -> Result<Option<OwnerRequest>, String> {
    let enabled = gates.enabled(AAII_ENABLED_KEY)?;
    let stamp = read_stamp(&observe_dir.join("aaii_sentiment_refresh.json"))?;
    let status = stamp
        .get("status")
        .filter(|value| truthy(value))
        .map(py_str);
    if enabled && status.as_deref().is_none_or(|status| status == "OK") {
        return Ok(None);
    }
    let reason = if enabled {
        format!(
            "수집이 켜져 있는데 마지막 회차가 {} 입니다 — {}.",
            status.as_deref().unwrap_or("None"),
            stamp
                .get("blank_reason")
                .filter(|value| truthy(value))
                .map_or_else(|| "봇 벽(Imperva 403)으로 보이는 실패".to_owned(), py_str)
        )
    } else {
        format!(
            "발행처 약관을 확인하지 못해(fail-closed · {AAII_LICENSE_STATUS}) 수집이 꺼져 있습니다 — 개인투자자 심리 설문 축이 비어 있습니다."
        )
    };
    let mut evidence = Map::new();
    evidence.insert("enabled".to_owned(), json!(enabled));
    evidence.insert("license_status".to_owned(), json!(AAII_LICENSE_STATUS));
    evidence.insert("last_status".to_owned(), json!(status));
    evidence.insert(
        "last_refresh_date".to_owned(),
        stamp.get("refresh_date").cloned().unwrap_or(Value::Null),
    );
    evidence.insert(
        "last_blank_reason".to_owned(),
        stamp.get("blank_reason").cloned().unwrap_or(Value::Null),
    );
    Ok(Some(OwnerRequest {
        kind: AAII_TERMS.to_owned(),
        key: String::new(),
        title: "AAII 심리 설문 — 이용약관 확인(봇 벽)".to_owned(),
        reason,
        how_to: vec![
            "사람 브라우저로 www.aaii.com 이용약관을 연다(봇 조회는 Imperva 인터스티셜 403 이라 우리 코드가 원문을 읽지 못한다).".to_owned(),
            format!(
                "개인 열람·비재배포가 허용되면 {TRADER_ENV_LABEL} 의 {AAII_ENABLED_KEY} 를 true 로 두고, 아니면 false 로 두어 이 축을 비운 채 둔다."
            ),
            "켜 두었는데도 계속 실패하면 그것이 곧 봇 벽이다 — 이 축에는 수동 임포터가 없으므로(현재 사실) 끄고 비워 두는 것이 정직한 상태다.".to_owned(),
        ],
        severity: SEVERITY_ACTION,
        source: "stockbot.markets.us.sources.aaii_sentiment".to_owned(),
        evidence,
    }))
}

/// `_owner_request_spdr_terms`: the SPDR terms note (INFO — an observation-only axis, weight 0),
/// `None` while the gate is open.
///
/// # Errors
///
/// The gate is not a boolean or its file unreadable; the stamp is damaged.
pub fn spdr_terms(observe_dir: &Path, gates: &Gates) -> Result<Option<OwnerRequest>, String> {
    if gates.enabled(SPDR_ENABLED_KEY)? {
        return Ok(None);
    }
    let stamp = read_stamp(&observe_dir.join("us_sector_etf_holdings_refresh.json"))?;
    let mut evidence = Map::new();
    evidence.insert("enabled".to_owned(), json!(false));
    evidence.insert("license_status".to_owned(), json!(SPDR_LICENSE_STATUS));
    evidence.insert(
        "last_status".to_owned(),
        stamp.get("status").cloned().unwrap_or(Value::Null),
    );
    evidence.insert(
        "last_refresh_date".to_owned(),
        stamp.get("refresh_date").cloned().unwrap_or(Value::Null),
    );
    Ok(Some(OwnerRequest {
        kind: SPDR_TERMS.to_owned(),
        key: String::new(),
        title: "SPDR 섹터 ETF 보유종목 — 발행처 약관 확인".to_owned(),
        reason: format!(
            "발행처 이용약관 원문을 확인하지 못해(fail-closed · {SPDR_LICENSE_STATUS}) 관측이 꺼져 있습니다 — 섹터 소속 2차 대조가 비어 있습니다(매매 판단에는 쓰지 않는 축입니다)."
        ),
        how_to: vec![
            "사람 브라우저로 ssga.com 의 이용약관을 확인한다(법무 문서 경로가 robots 금지라 자동 조회 대상이 아니다).".to_owned(),
            format!(
                "개인 열람·비재배포가 허용되면 {TRADER_ENV_LABEL} 의 {SPDR_ENABLED_KEY} 를 true 로 둔다."
            ),
            "켜지 않아도 매매 판단은 그대로다 — 이 축은 관측·불일치 계량 전용(가중 0)이고 섹터 소속 정본은 계속 NASDAQ 스크리너다.".to_owned(),
        ],
        severity: SEVERITY_INFO,
        source: "stockbot.markets.us.sources.spdr_sector_holdings".to_owned(),
        evidence,
    }))
}

// ── one run ─────────────────────────────────────────────────────────────────────────────────────

/// The inputs of one settlement.
pub struct Settle<'a, N: Notify> {
    /// The ledger's directory (and the stamps', and the desk store's).
    pub observe_dir: &'a Path,
    /// The short-balance ledger's root.
    pub state_dir: &'a Path,
    /// The collection gates.
    pub gates: &'a Gates,
    /// The notice channel; `None` = none (nothing is marked).
    pub notifier: Option<&'a N>,
    /// The run's instant.
    pub now: DateTime<Utc>,
}

/// The XKRX table of the desk store's `kr_calendar` row, and how it was found.
fn stored_calendar(observe_dir: &Path) -> (Option<KrHolidayTable>, String) {
    match DeskStore::in_observe_dir(observe_dir).read_observations() {
        Ok(rows) => match rows
            .get("kr_calendar")
            .and_then(|(row, _)| KrHolidayTable::from_observation(row))
        {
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
        (AAII_TERMS, aaii_terms(input.observe_dir, input.gates)),
        (SPDR_TERMS, spdr_terms(input.observe_dir, input.gates)),
    ];
    let mut active = Vec::new();
    let mut evaluated = BTreeSet::new();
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
    /// `--observe-dir`: the ledger, the stamps, the desk store.
    pub observe_dir: PathBuf,
    /// `--state-dir`: the short-balance ledger and the job lock.
    pub state_dir: PathBuf,
    /// `--gate-env-file`: the producer env file (the two gates); `None` = gates closed.
    pub gate_env_file: Option<PathBuf>,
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
        let (mut observe, mut state, mut gate, mut notify) = (None, None, None, None);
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
                "--gate-env-file" => gate = Some(value("--gate-env-file")?),
                "--notify-env-file" => notify = Some(value("--notify-env-file")?),
                other => return Err(format!("unknown flag {other:?}")),
            }
        }
        Ok(OwnerRequestsArgs {
            observe_dir: observe.ok_or("--observe-dir is required")?,
            state_dir: state.ok_or("--state-dir is required")?,
            gate_env_file: gate,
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
    let gates = args
        .gate_env_file
        .as_deref()
        .map_or_else(Gates::closed, Gates::read);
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
        gates: &gates,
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

    /// The gates read only their two names; a value that is no boolean fails the producer; an open
    /// AAII gate with an OK stamp raises nothing, a failed stamp raises its reason.
    #[test]
    fn gates_and_stamps() {
        let dir = scratch_dir("owner-gates");
        std::fs::create_dir_all(&dir).expect("dir");
        let env = dir.join("producer.env");
        std::fs::write(
            &env,
            "KIS_APP_KEY=trading-key-value\nAAII_SENTIMENT_ENABLED=yes\nSPDR_SECTOR_HOLDINGS_ENABLED=maybe\nTELEGRAM_BOT_TOKEN=bot-token-value\n",
        )
        .expect("env");
        let gates = Gates::read(&env);
        assert!(!format!("{gates:?}").contains("trading-key-value"));
        assert!(!format!("{gates:?}").contains("bot-token-value"));
        assert_eq!(
            aaii_terms(&dir, &gates).expect("judged"),
            None,
            "on, no run yet"
        );
        assert!(spdr_terms(&dir, &gates).is_err(), "maybe is no boolean");
        std::fs::write(
            dir.join("aaii_sentiment_refresh.json"),
            r#"{"status": "FAILED", "refresh_date": "2026-10-13", "blank_reason": "HTTP 403"}"#,
        )
        .expect("stamp");
        let failed = aaii_terms(&dir, &gates).expect("judged").expect("raised");
        assert_eq!(
            failed.reason,
            "수집이 켜져 있는데 마지막 회차가 FAILED 입니다 — HTTP 403."
        );
        assert_eq!(failed.evidence["last_refresh_date"], json!("2026-10-13"));
        let closed = Gates::read(&dir.join("absent.env"));
        let spdr = spdr_terms(&dir, &closed).expect("judged").expect("raised");
        assert_eq!(spdr.severity, SEVERITY_INFO);
        std::fs::write(dir.join("aaii_sentiment_refresh.json"), "{broken").expect("stamp");
        assert!(
            aaii_terms(&dir, &gates).is_err(),
            "a damaged stamp is not an empty one"
        );
        let _ = std::fs::remove_dir_all(dir);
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
                    .find(|row| row.get("kind") == Some(&json!(AAII_TERMS)))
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

    async fn run_at(
        observe: &Path,
        state: &Path,
        gates: &Gates,
        notifier: Option<&Recorder>,
        now: &str,
    ) -> Value {
        settle_once(Settle {
            observe_dir: observe,
            state_dir: state,
            gates,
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
        let gates = Gates::closed(); // AAII ACTION + SPDR INFO raised
        let ledger = observe.join(LEDGER_FILE);
        let recorder = Recorder {
            ledger: ledger.clone(),
            // popped from the end: the first answer last
            answers: Mutex::new(vec![
                Err("ConnectError".to_owned()),
                Err("HTTPStatusError status 502".to_owned()),
            ]),
            seen: Mutex::new(Vec::new()),
        };
        let quiet = run_at(&observe, &state, &gates, None, "2026-10-14T00:00:00Z").await;
        assert_eq!(quiet["notified"], json!([]));
        let LedgerRead::Rows(rows) = read_ledger(&ledger) else {
            panic!("rows")
        };
        assert!(
            rows.iter().all(|row| row.get("notify_attempts").is_none()),
            "no channel, no mark"
        );

        let first = run_at(
            &observe,
            &state,
            &gates,
            Some(&recorder),
            "2026-10-14T00:05:00Z",
        )
        .await;
        assert_eq!(
            first["notify_failed"].as_array().map(Vec::len),
            Some(2),
            "short balance + AAII"
        );
        let second = run_at(
            &observe,
            &state,
            &gates,
            Some(&recorder),
            "2026-10-14T00:10:00Z",
        )
        .await;
        assert_eq!(
            second["notified"].as_array().map(Vec::len),
            Some(2),
            "one retry each"
        );
        let third = run_at(
            &observe,
            &state,
            &gates,
            Some(&recorder),
            "2026-10-14T00:15:00Z",
        )
        .await;
        assert_eq!(third["notified"], json!([]), "notified once — never again");
        let seen = recorder.seen.lock().expect("seen").clone();
        assert_eq!(seen.len(), 4);
        let aaii: Vec<Option<u64>> = seen
            .iter()
            .filter(|(text, _)| text.contains("AAII"))
            .map(|(_, marked)| *marked)
            .collect();
        assert_eq!(
            aaii,
            [Some(1), Some(2)],
            "each attempt was in the ledger before its send"
        );
        assert!(
            seen.iter().all(|(text, _)| !text.contains("SPDR")),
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
        let after_crash = run_at(
            &observe,
            &state,
            &gates,
            Some(&recorder),
            "2026-10-14T00:20:00Z",
        )
        .await;
        assert_eq!(after_crash["notified"], json!([]));
        assert_eq!(recorder.seen.lock().expect("seen").len(), 4);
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
        assert_eq!(ok.gate_env_file, None);
        assert!(parse(&["--state-dir", "s"]).is_err());
        assert!(parse(&["--observe-dir", "o", "--state-dir", "s", "--no-notify"]).is_err());
    }
}
