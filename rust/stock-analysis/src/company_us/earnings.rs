//! `earnings_event` (`upcoming_earnings`) and the `us_research` component `earnings_history` — from
//! the Finnhub `/calendar/earnings` reads `stock-filings finnhub-pass` keeps in the provider cache
//! (`source=finnhub`, `calendar_<ticker>_<YYYYMMDD>` = the New York day of the read,
//! `{"request", "payload"}`, the read day − 550 … + 120 days; 84, 2026-10-15) instead of the two
//! calls of every analysis (`upcoming_earnings_loader`, `earnings_history` in `us_research_loader`).
//!
//! * The read: the newest of the [`LOOKBACK_READS`] days up to the cutoff's New York day received
//!   by the cutoff (the cache row's `written_at_ns`). The Python refused any cutoff more than five
//!   minutes from its call (a live snapshot cannot be back-dated); a dated read can, so a past
//!   cutoff reads what was known then. STALE when the read is more than [`FRESH_DAYS`] old (the
//!   pass reads daily near an event, weekly otherwise).
//! * Upcoming (`fetch_earnings_calendar` + the loader): the rows dated from the cutoff's New York
//!   day to + [`AHEAD_DAYS`], the first [`UPCOMING_LIMIT`] of them, of the ticker, still ahead
//!   (`_earnings_event_is_upcoming`: a same-day BMO before 09:30 ET, AMC before 16:00, DMH or no
//!   hour never), the earliest; its revision is the Python's (`finnhub_earnings_` + sha256 of
//!   `symbol|date|hour|eps|revenue|pit_cutoff`[:24]). A malformed row (no date or symbol) fails the
//!   section as the strict Python call did.
//! * History (`fetch_earnings_history` + `build_earnings_history_component`): the ticker's rows
//!   dated from the day before the cutoff's back [`HISTORY_DAYS`], newest first, at most
//!   [`HISTORY_LIMIT`]; each with its EPS and revenue, the EPS surprise and the 1/5/20-session
//!   reaction on the pinned completed bars (BMO from the close before the day, else from the day's
//!   close). Records and revision (`json.dumps(sort_keys, ensure_ascii)`) are the Python's, but for
//!   one departure: **one row per day** ([`one_per_day`]). Finnhub lists one announcement under two
//!   fiscal labels at times (AZZ 2026-10-13 as Q2 2027 and Q3 2026, the same figures) and the
//!   Python wrote a record for each, under one `record_id` — the `us_research` contract refuses a
//!   component with a repeated id, and the whole document failed scoring (AZZ, CMC, IDT, SCHL, WOR
//!   in the 2026-10-26..30 batches). Of 11,489 kept reads (2026-10-30) 24 held a day twice: 12 the
//!   same figures, 7 past days an actual beside an estimate-only row, 5 future days two estimate
//!   rows. A day's rows
//!   that state an actual EPS (else an actual revenue) are kept; rows that then state the same
//!   figures are one record; rows that still differ leave the day out, named in `blank_reason`.

use std::path::Path;

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::error::{Result, invalid};
use crate::provider_cache;
use crate::py_compat::{Dumps, Layout, PyDict, PyValue, ascii_escaped};
use crate::time::{date_label, parse_date};

use super::price::DayBar;
use super::research::{Component, metric, record};
use super::{Evidence, Fail, Loaded, Outcome, Request, revision};

/// The `earnings_event` evidence source.
pub const SOURCE: &str = "finnhub_earnings_calendar";
/// Days back from the cutoff's New York day a read is looked for.
pub const LOOKBACK_READS: i32 = 14;
/// A read older than this many days is STALE.
pub const FRESH_DAYS: i32 = 8;
/// The upcoming window's days.
pub const AHEAD_DAYS: i32 = 120;
/// Upcoming rows read (`fetch_earnings_calendar(limit=40)`).
pub const UPCOMING_LIMIT: usize = 40;
/// The history window's days before the day before the cutoff's.
pub const HISTORY_DAYS: i32 = 550;
/// Past events kept (`fetch_earnings_history(limit=12)`).
pub const HISTORY_LIMIT: usize = 12;
const EVENTS_PAGE: &str = "https://finnhub.io/docs/api/earnings-calendar";
const HISTORY_NOTE: &str = "BMO는 발표일 직전 종가, AMC/시각불명은 발표일 종가를 기준으로 이후 완료 일봉 반응을 계산했습니다.";
const NOT_READ: &str =
    "Finnhub 실적 캘린더 수집 기록이 컷오프 이전 14일 안에 없음(stock-filings finnhub-pass).";

/// One kept calendar read.
#[derive(Clone, Debug)]
pub struct CalendarRead {
    /// The New York day of the read (`Date32`).
    pub day: i32,
    /// The cache key.
    pub key: String,
    /// The record's sha256.
    pub sha256: String,
    /// The payload's `earningsCalendar`.
    pub rows: Vec<Value>,
}

impl CalendarRead {
    /// `provider_cache:finnhub:<key>:<sha16>` — the read, as an evidence member.
    pub fn member(&self) -> String {
        format!(
            "provider_cache:finnhub:{}:{}",
            self.key,
            &self.sha256[..self.sha256.len().min(16)]
        )
    }

    fn stale(&self, request: &Request) -> Option<String> {
        (self.day < request.et_day() - FRESH_DAYS).then(|| {
            format!(
                "실적 캘린더 수집 {} (분석일 {})",
                date_label(self.day),
                date_label(request.et_day())
            )
        })
    }
}

fn key_ok(key: &str) -> bool {
    key.bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

/// The newest calendar read of the ticker known at the cutoff (module doc); `None` when there is
/// none.
///
/// # Errors
///
/// A cache partition that cannot be read; a kept record that is not the pass's shape.
pub fn latest_read(analysis: &Path, request: &Request) -> Result<Option<CalendarRead>> {
    let today = request.et_day();
    let keys: Vec<String> = (0..=LOOKBACK_READS)
        .map(|back| {
            format!(
                "calendar_{}_{}",
                request.symbol,
                date_label(today - back).replace('-', "")
            )
        })
        .filter(|key| key_ok(key))
        .collect();
    if keys.is_empty() {
        return Ok(None);
    }
    let found = provider_cache::get(analysis, "finnhub", &keys)?;
    for (back, key) in (0..=LOOKBACK_READS).zip(&keys) {
        let Some(row) = found.get(key) else {
            continue;
        };
        if row.written_at_ns > request.cutoff_ns {
            continue;
        }
        let record: Value = serde_json::from_str(&row.record)
            .map_err(|e| invalid(format!("provider_cache finnhub/{key}: {e}")))?;
        let Some(rows) = record["payload"]["earningsCalendar"].as_array() else {
            return Err(invalid(format!(
                "provider_cache finnhub/{key}: no payload.earningsCalendar list"
            )));
        };
        return Ok(Some(CalendarRead {
            day: today - back,
            key: key.clone(),
            sha256: row.record_sha256.clone(),
            rows: rows.clone(),
        }));
    }
    Ok(None)
}

/// Python `str(x or "")` of a JSON value, stripped.
fn text_of(value: &Value) -> String {
    match value {
        Value::Null | Value::Bool(false) => String::new(),
        Value::String(s) => crate::py_compat::py_strip(s).to_string(),
        Value::Number(n) if n.as_f64() == Some(0.0) => String::new(),
        Value::Bool(true) => "True".to_string(),
        other => other.to_string(),
    }
}

/// Python `float(x)` when finite (`_finite`): a number, a numeric string, a bool.
fn finite(value: &Value) -> Option<f64> {
    let f = match value {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => crate::py_compat::py_strip(s).parse::<f64>().ok(),
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        _ => None,
    }?;
    f.is_finite().then_some(f)
}

fn float_text(value: Option<f64>) -> String {
    value.map_or_else(|| "None".to_string(), |v| PyValue::Float(v).py_str())
}

/// A calendar row as the Python normalized it.
#[derive(Clone, Debug, PartialEq)]
struct Event {
    date: String,
    symbol: String,
    hour: Option<String>,
    eps_actual: Option<f64>,
    eps_estimate: Option<f64>,
    revenue_actual: Option<f64>,
    revenue_estimate: Option<f64>,
}

/// The rows as `Event`s and the count of malformed ones (not an object, no date or symbol).
fn events(rows: &[Value]) -> (Vec<Event>, usize) {
    let mut out = Vec::new();
    let mut malformed = 0;
    for row in rows {
        if !row.is_object() {
            malformed += 1;
            continue;
        }
        let date = text_of(&row["date"]);
        let symbol = text_of(&row["symbol"]);
        if date.is_empty() || symbol.is_empty() {
            malformed += 1;
            continue;
        }
        let hour = text_of(&row["hour"]);
        out.push(Event {
            date,
            symbol,
            hour: (!hour.is_empty()).then_some(hour),
            eps_actual: finite(&row["epsActual"]),
            eps_estimate: finite(&row["epsEstimate"]),
            revenue_actual: finite(&row["revenueActual"]),
            revenue_estimate: finite(&row["revenueEstimate"]),
        });
    }
    (out, malformed)
}

/// `_earnings_event_is_upcoming` at the cutoff.
fn upcoming(event: &Event, request: &Request) -> bool {
    let Ok(day) = parse_date(&event.date) else {
        return false;
    };
    let today = request.et_day();
    if day != today {
        return day > today;
    }
    let minute = i64::from(
        stock_data::calendar::session::local_minute(
            request.cutoff_ns,
            chrono_tz::America::New_York,
        )
        .minutes_since_midnight(),
    );
    match event.hour.as_deref().map(str::to_lowercase).as_deref() {
        Some("bmo") => minute < 9 * 60 + 30,
        Some("amc") => minute < 16 * 60,
        _ => false,
    }
}

/// `earnings_event` of `request` from `read` (module doc).
pub fn upcoming_from(request: &Request, read: &CalendarRead) -> Outcome {
    let (events, malformed) = events(&read.rows);
    if malformed > 0 {
        return Err(Fail::Broken("ValueError".to_string()));
    }
    let start = date_label(request.et_day());
    let end = date_label(request.et_day() + AHEAD_DAYS);
    let window: Vec<&Event> = events
        .iter()
        .filter(|e| start <= e.date && e.date <= end)
        .take(UPCOMING_LIMIT)
        .collect();
    let mut matches: Vec<&&Event> = window
        .iter()
        .filter(|e| {
            e.symbol.to_uppercase() == request.symbol && upcoming(e, request) && e.date <= end
        })
        .collect();
    matches.sort_by(|a, b| a.date.cmp(&b.date));
    let Some(event) = matches.first() else {
        return Err(Fail::Unavailable(format!(
            "Finnhub 무료 실적 캘린더 {start}~{end}에 {} 예정 행이 없음 (수집 {}).",
            request.symbol,
            date_label(read.day)
        )));
    };
    if parse_date(&event.date).map(date_label).ok().as_deref() != Some(event.date.as_str()) {
        return Err(Fail::Broken("EventDateNotCalendar".to_string()));
    }
    let hour = event
        .hour
        .as_deref()
        .map(str::to_lowercase)
        .filter(|h| matches!(h.as_str(), "bmo" | "amc" | "dmh"));
    let eps = event.eps_estimate;
    let revenue = event.revenue_estimate.filter(|r| *r >= 0.0);
    let rev = revision(
        "finnhub_earnings_",
        &format!(
            "{}|{}|{}|{}|{}|{}",
            request.symbol,
            event.date,
            hour.as_deref().unwrap_or("None"),
            float_text(eps),
            float_text(revenue),
            request.pit_cutoff
        ),
    );
    let mut d = PyDict::new();
    d.set("event_date", event.date.as_str());
    d.set("observed_at", request.pit_cutoff.as_str());
    d.set("source_revision", rev.as_str());
    d.set("hour", hour.map_or(PyValue::Null, PyValue::Str));
    d.set("eps_estimate", eps.map_or(PyValue::Null, PyValue::Float));
    d.set(
        "revenue_estimate",
        revenue.map_or(PyValue::Null, PyValue::Float),
    );
    let stale = read.stale(request);
    Ok(Loaded {
        evidence: Evidence::usable(
            "earnings_event",
            SOURCE,
            rev.clone(),
            vec![rev, read.member()],
            &request.pit_cutoff,
            stale.is_some(),
            Some(1.0),
            stale,
        ),
        payload: PyValue::Dict(d),
    })
}

/// One row per announcement day (module doc, "History"): of a day's rows those stating an actual
/// EPS, else those stating an actual revenue, else all; one when they then state the same figures
/// (hour, EPS and revenue, actual and estimate), none when they do not — the day returned beside.
fn one_per_day(rows: Vec<Event>) -> (Vec<Event>, Vec<String>) {
    let figures = |e: &Event| {
        (
            e.hour.clone(),
            e.eps_actual,
            e.eps_estimate,
            e.revenue_actual,
            e.revenue_estimate,
        )
    };
    let mut by_day: std::collections::BTreeMap<String, Vec<Event>> =
        std::collections::BTreeMap::new();
    for row in rows {
        by_day.entry(row.date.clone()).or_default().push(row);
    }
    let mut kept = Vec::new();
    let mut ambiguous = Vec::new();
    for (day, mut same) in by_day {
        if same.iter().any(|e| e.eps_actual.is_some()) {
            same.retain(|e| e.eps_actual.is_some());
        } else if same.iter().any(|e| e.revenue_actual.is_some()) {
            same.retain(|e| e.revenue_actual.is_some());
        }
        let first = same.remove(0);
        if same.iter().all(|e| figures(e) == figures(&first)) {
            kept.push(first);
        } else {
            ambiguous.push(day);
        }
    }
    (kept, ambiguous)
}

/// `earnings_history` of `request` from `read` and the pinned completed bars `pinned` (`bar_set_id`,
/// bars; module doc).
pub fn history_from(
    request: &Request,
    read: &CalendarRead,
    pinned: Option<(&str, &[DayBar])>,
) -> Component {
    let Some((bar_set_id, bars)) = pinned.filter(|(_, bars)| !bars.is_empty()) else {
        return Component::unavailable(
            "earnings_history",
            "실적 후 반응을 계산할 pin 일봉이 없습니다.",
            false,
        );
    };
    let (events, malformed) = events(&read.rows);
    let end = date_label(request.et_day() - 1);
    let start = date_label(request.et_day() - 1 - HISTORY_DAYS);
    let rows: Vec<Event> = events
        .into_iter()
        .filter(|e| start <= e.date && e.date <= end)
        .collect();
    let foreign = rows
        .iter()
        .filter(|e| e.symbol.to_uppercase() != request.symbol)
        .count();
    if malformed + foreign > 0 {
        return Component::unavailable(
            "earnings_history",
            "earnings_history provider failed (ValueError)",
            true,
        );
    }
    let (mut rows, ambiguous) = one_per_day(rows);
    rows.sort_by(|a, b| b.date.cmp(&a.date));
    rows.truncate(HISTORY_LIMIT);
    let dated: Vec<(String, f64)> = bars.iter().map(|b| (b.date(), b.ohlcv.close)).collect();
    let mut records = Vec::new();
    let mut record_ids = Vec::new();
    for row in &rows {
        let event = row.date.as_str();
        if parse_date(event).is_err() {
            continue;
        }
        let hour = row.hour.as_deref().unwrap_or_default().to_lowercase();
        let (baseline, reactions): (Vec<_>, Vec<_>) = if hour == "bmo" {
            (
                dated.iter().filter(|(d, _)| d.as_str() < event).collect(),
                dated.iter().filter(|(d, _)| d.as_str() >= event).collect(),
            )
        } else {
            (
                dated.iter().filter(|(d, _)| d.as_str() <= event).collect(),
                dated.iter().filter(|(d, _)| d.as_str() > event).collect(),
            )
        };
        let baseline = baseline.last().map(|(_, c)| *c);
        let mut metrics = Vec::new();
        for (key, label, value) in [
            ("eps_actual", "EPS 실제", row.eps_actual),
            ("eps_estimate", "EPS 예상", row.eps_estimate),
            ("revenue_actual", "매출 실제", row.revenue_actual),
            ("revenue_estimate", "매출 예상", row.revenue_estimate),
        ] {
            if let Some(v) = value {
                metrics.push(metric(key, label, PyValue::Float(v), Some("USD")));
            }
        }
        if let (Some(actual), Some(estimate)) = (row.eps_actual, row.eps_estimate)
            && estimate != 0.0
        {
            metrics.push(metric(
                "eps_surprise_pct",
                "EPS surprise",
                PyValue::Float((actual - estimate) / estimate.abs() * 100.0),
                Some("%"),
            ));
        }
        if let Some(base) = baseline {
            for horizon in [1_usize, 5, 20] {
                if reactions.len() >= horizon {
                    let value = (reactions[horizon - 1].1 / base - 1.0) * 100.0;
                    metrics.push(metric(
                        &format!("reaction_{horizon}d_pct"),
                        &format!("발표 후 {horizon}거래일"),
                        PyValue::Float(value),
                        Some("%"),
                    ));
                }
            }
        }
        metrics.push(metric(
            "hour",
            "발표 시각",
            PyValue::from(if hour.is_empty() {
                "unknown"
            } else {
                hour.as_str()
            }),
            None,
        ));
        metrics.push(metric(
            "bar_revision",
            "가격봉 revision",
            PyValue::from(bar_set_id),
            None,
        ));
        let id = format!("earnings:{}:{event}", row.symbol.to_uppercase());
        records.push(record(
            &id,
            "EARNINGS_EVENT",
            &format!("{event} 실적 발표"),
            event,
            EVENTS_PAGE,
            metrics,
            Some(HISTORY_NOTE),
        ));
        record_ids.push(id);
    }
    // `json.dumps([...], sort_keys=True, separators=(",", ":"))` — the default `ensure_ascii`.
    let raw = ascii_escaped(
        &Dumps {
            layout: Layout::Compact,
            sort_keys: true,
            non_finite_null: false,
        }
        .text(&PyValue::List(records.clone())),
    );
    let digest = hex::encode(Sha256::digest(raw.as_bytes()));
    let stale = read.stale(request);
    let (label, _, cadence) = super::research::labels("earnings_history");
    let mut blank = Vec::new();
    if records.is_empty() {
        blank.push("과거 발표일·실제/예상치 행이 없습니다.".to_string());
    }
    if !ambiguous.is_empty() {
        blank.push(format!(
            "같은 날 서로 다른 실적 행이 있어 뺀 발표일: {}",
            ambiguous.join(", ")
        ));
    }
    blank.extend(stale.clone());
    Component {
        key: "earnings_history",
        label: label.to_string(),
        source: "Finnhub earnings calendar + pinned lake daily bars".to_string(),
        cadence: cadence.to_string(),
        health: if stale.is_some() { "STALE" } else { "LIVE" },
        as_of: Some(request.pit_cutoff.clone()),
        revision: Some(format!("earnings_history_{}", &digest[..24])),
        coverage: Some((records.len() as f64 / 4.0).min(1.0)),
        records,
        record_ids,
        blank_reason: (!blank.is_empty()).then(|| blank.join(" · ")),
        stopped_sources: Vec::new(),
    }
}

/// The calendar read of `request` from the analysis lake, a failure as a section's.
pub fn read_for(
    lakes: super::Lakes<'_>,
    request: &Request,
) -> std::result::Result<CalendarRead, Fail> {
    match latest_read(lakes.analysis, request) {
        Ok(Some(read)) => Ok(read),
        Ok(None) => Err(Fail::Unavailable(NOT_READ.to_string())),
        Err(error) => Err(error.into()),
    }
}

/// `earnings_history` when the read failed.
pub fn history_unavailable(fail: &Fail) -> Component {
    match fail {
        Fail::Broken(kind) => Component::unavailable(
            "earnings_history",
            &format!("earnings_history provider failed ({kind})"),
            true,
        ),
        Fail::Unavailable(why) | Fail::Empty(why) => {
            Component::unavailable("earnings_history", why, false)
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use stock_data::screen::pyf::Ohlcv;

    fn read(rows: Value) -> CalendarRead {
        CalendarRead {
            day: parse_date("2026-10-14").expect("day"),
            key: "calendar_AAPL_20261014".into(),
            sha256: "0".repeat(64),
            rows: rows.as_array().cloned().unwrap_or_default(),
        }
    }

    #[test]
    fn the_next_event_and_the_reactions() {
        // 2026-10-15T07:21Z = 03:21 ET.
        let request = Request::new("AAPL", 1_792_048_863_123_456_000);
        let calendar = read(json!([
            {"date": "2026-10-30", "symbol": "AAPL", "hour": "amc", "epsEstimate": 1.75, "revenueEstimate": 1.0e11},
            {"date": "2026-10-15", "symbol": "AAPL", "hour": "bmo", "epsEstimate": 1.5},
            {"date": "2026-07-30", "symbol": "AAPL", "hour": "amc", "epsActual": 1.6, "epsEstimate": 1.5},
        ]));
        let loaded = upcoming_from(&request, &calendar).expect("upcoming");
        let event = loaded.payload.as_dict().expect("dict");
        // 10-15 BMO is still ahead at 03:21 ET.
        assert_eq!(
            event.get("event_date").and_then(PyValue::as_str),
            Some("2026-10-15")
        );
        assert_eq!(event.get("hour").and_then(PyValue::as_str), Some("bmo"));
        let mut bars = Vec::new();
        for (i, day) in ["2026-07-29", "2026-07-30", "2026-07-31", "2026-08-03"]
            .iter()
            .enumerate()
        {
            bars.push(DayBar {
                day: parse_date(day).expect("day"),
                ohlcv: Ohlcv {
                    open: 10.0,
                    high: 12.0,
                    low: 9.0,
                    close: 10.0 + i as f64,
                    volume: 1.0,
                },
            });
        }
        let history = history_from(&request, &calendar, Some(("bars_x", &bars)));
        assert_eq!(history.health, "LIVE");
        assert_eq!(
            history.record_ids,
            vec!["earnings:AAPL:2026-07-30".to_string()]
        );
        // AMC: from the day's close (11) to the next session's (12).
        let metrics = history.records[0]
            .as_dict()
            .and_then(|r| r.get("metrics"))
            .and_then(PyValue::as_list)
            .expect("metrics");
        let reaction = metrics
            .iter()
            .filter_map(PyValue::as_dict)
            .find(|m| m.get("key").and_then(PyValue::as_str) == Some("reaction_1d_pct"))
            .and_then(|m| m.get("value").and_then(PyValue::as_number))
            .expect("reaction");
        assert!((reaction - (12.0 / 11.0 - 1.0) * 100.0).abs() < 1e-12);
        // A row without a date fails the section, as the strict call did.
        let broken = read(json!([{"symbol": "AAPL"}]));
        assert_eq!(
            upcoming_from(&request, &broken).err(),
            Some(Fail::Broken("ValueError".into()))
        );
    }

    /// One announcement listed twice is one record (module doc, "History"): the same figures
    /// under two fiscal labels (AZZ's 2026-10-13 pair), an actual beside an estimate-only row
    /// (CMC's 2026-10-15 pair — the actual stands); two rows still differing leave the day out,
    /// named in `blank_reason`. The ids stay unique, as the `us_research` contract requires.
    #[test]
    fn one_announcement_listed_twice_is_one_record() {
        // 2026-10-15T07:21Z = 03:21 ET: the history ends 2026-10-14.
        let request = Request::new("AAPL", 1_792_048_863_123_456_000);
        let calendar = read(json!([
            {"date": "2026-10-13", "symbol": "AAPL", "hour": "amc", "quarter": 2, "year": 2027,
             "epsActual": 2, "epsEstimate": 1.8695, "revenueActual": 486_892_000,
             "revenueEstimate": 468_116_143},
            {"date": "2026-10-13", "symbol": "AAPL", "hour": "amc", "quarter": 3, "year": 2026,
             "epsActual": 2, "epsEstimate": 1.8695, "revenueActual": 486_892_000,
             "revenueEstimate": 468_116_143},
            {"date": "2026-10-08", "symbol": "AAPL", "hour": "bmo", "quarter": 3, "year": 2026,
             "epsActual": 2.09, "epsEstimate": 1.9933, "revenueActual": 2_658_334_000_i64,
             "revenueEstimate": 2_598_088_942_i64},
            {"date": "2026-10-08", "symbol": "AAPL", "hour": "bmo", "quarter": 4, "year": 2026,
             "epsEstimate": 1.7007, "revenueEstimate": 2_575_892_718_i64},
            {"date": "2026-07-30", "symbol": "AAPL", "hour": "amc", "epsActual": 1.6,
             "epsEstimate": 1.5},
            {"date": "2026-07-15", "symbol": "AAPL", "hour": "amc", "epsActual": 0.57},
            {"date": "2026-07-15", "symbol": "AAPL", "hour": "amc", "epsActual": 0.6},
        ]));
        let bars: Vec<DayBar> = ["2026-07-14", "2026-07-15", "2026-07-30", "2026-10-13"]
            .iter()
            .map(|day| DayBar {
                day: parse_date(day).expect("day"),
                ohlcv: Ohlcv {
                    open: 10.0,
                    high: 12.0,
                    low: 9.0,
                    close: 10.0,
                    volume: 1.0,
                },
            })
            .collect();
        let history = history_from(&request, &calendar, Some(("bars_x", &bars)));
        assert_eq!(history.health, "LIVE");
        assert_eq!(
            history.record_ids,
            [
                "earnings:AAPL:2026-10-13",
                "earnings:AAPL:2026-10-08",
                "earnings:AAPL:2026-07-30",
            ]
        );
        assert_eq!(history.records.len(), 3);
        let eps_actual = history.records[1]
            .as_dict()
            .and_then(|r| r.get("metrics"))
            .and_then(PyValue::as_list)
            .and_then(|metrics| {
                metrics
                    .iter()
                    .filter_map(PyValue::as_dict)
                    .find(|m| m.get("key").and_then(PyValue::as_str) == Some("eps_actual"))
                    .and_then(|m| m.get("value").and_then(PyValue::as_number))
            });
        assert_eq!(eps_actual, Some(2.09), "the row with the actual stands");
        assert_eq!(
            history.blank_reason.as_deref(),
            Some("같은 날 서로 다른 실적 행이 있어 뺀 발표일: 2026-07-15")
        );
        // A read without a repeated day is what it was.
        let plain = read(json!([
            {"date": "2026-07-30", "symbol": "AAPL", "hour": "amc", "epsActual": 1.6,
             "epsEstimate": 1.5},
        ]));
        let history = history_from(&request, &plain, Some(("bars_x", &bars)));
        assert_eq!(history.record_ids, ["earnings:AAPL:2026-07-30"]);
        assert_eq!(history.blank_reason, None);
    }
}
