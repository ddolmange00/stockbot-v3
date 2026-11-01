//! `us_market_brief` → `us_market_brief.json` (`us_market_brief.refresh_us_market_brief` as the
//! coordinator calls it in a process that never runs `official_macro`): the previous US session
//! for the desk's morning brief — three index ETFs and the eleven SPDR sectors (Finnhub `/quote`),
//! the general market news (8), the next 14 days' US earnings with the prior-year EPS of the same
//! fiscal quarter (`/calendar/earnings`, `/stock/earnings` for at most 12 displayed rows), and the
//! US economic calendar.
//!
//! # The economic calendar
//!
//! `_brief_macro_rows(None, state_dir)` = `_macro_rows`: the official macro ledger
//! `macro_releases.sqlite3` (read-only here) folded as `MacroReleaseStore.latest(None, None)` —
//! every capture oldest first per event, a new measurement replacing its whole basis, no window,
//! then the release scope (`macro_release::scope`, the Rust half of
//! `stockbot/shared/contracts/macro_release_scope.py`: a US row of the retired FairEconomy export
//! and a BLS row of another release than its kind are no calendar rows) —
//! without the FOMC schedule rows (`schedule_source = FED_FOMC_CALENDAR`), US rows only
//! (`country` US / USD, a missing country = US), projected to the brief's calendar rows; no
//! ledger or no row = not supplied. Each ledger row the scope left out is named with its reason
//! beside the calendar (`econ_calendar_excluded`, `{policy_version, counts, event_ids}`, present
//! when one was) — the desk calendar is seeded from this file, so it is where they stop showing.
//! The fold is a second copy of
//! `legacy_import::desk_projection::macro_release`'s (that one is windowed and private): only the
//! fields the projection reads are kept (no arrival stamps or receipts).
//!
//! No FRED read (2026-10-18): Python filled a calendar the ledger did not supply from FRED's
//! release dates (`/fred/releases/dates`), but the FRED API terms forbid using the API "in
//! connection with storing, caching, or archiving" its content (prohibition (l),
//! <https://fred.stlouisfed.org/legal/>), and this axis stores the brief. The official schedules
//! that replace it reach the brief through the ledger.
//!
//! # One run (the Python control flow)
//!
//! A brief of today's KST date and the current schema is kept, its calendar replaced when the
//! ledger's differs. Without `FINNHUB_API_KEY` the stored brief gets the ledger's calendar, or a
//! brief of the calendar alone is written when none is stored. Otherwise every call is made
//! (a failed quote, news or calendar call is a missing part); nothing at all (no quote, no news,
//! no calendar) keeps the stored brief; an empty calendar not supplied by the ledger inherits the
//! stored one. The coordinator records `OK` without a count (the brief has neither key).
//!
//! Deliberate differences: the ledger is opened read-only (Python's store constructor took its
//! writer lock and ran its DDL), and a ledger that cannot be read or folded fails this axis —
//! Python raised outside the axis' isolation and stopped every later axis of the run; an
//! unwritable brief fails the axis (Python returned `None`, recorded `OK`). A non-finite value
//! is written as `null`, as Python's writer wrote it.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use chrono::{DateTime, NaiveDate, TimeDelta, Utc};
use rusqlite::{Connection, OpenFlags};
use serde_json::{Map, Value, json};
use stock_stream::public_http::PublicHttpError;

use super::clock::iso_utc;
use super::market_data::{AxisOutcome, write_json};
use super::{DeskContext, PublicJson};
use crate::legacy_import::desk_projection::macro_release::scope;
use crate::legacy_import::desk_projection::pyv::{
    aware_instant, finite, float_value, is_int, number, py_eq, str_or_empty, text_or_none,
};
use crate::legacy_import::py::{kst_date, py_str, py_strip, truthy};

/// The brief below the state directory.
pub const US_MARKET_BRIEF_FILE: &str = "us_market_brief.json";
/// `US_MARKET_BRIEF_SCHEMA_VERSION`.
pub const US_MARKET_BRIEF_SCHEMA_VERSION: &str = "us_market_brief.v2";
/// The official macro ledger below the state directory.
pub const MACRO_RELEASE_STORE: &str =
    crate::legacy_import::desk_projection::macro_release::STORE_FILENAME;
/// `_FOMC_SCHEDULE_SOURCE`: the FOMC schedule rows the brief's calendar leaves out.
pub const FOMC_SCHEDULE_SOURCE: &str = "FED_FOMC_CALENDAR";
/// The brief's record of the ledger rows the release scope left out of its calendar
/// ([`scope::Exclusions::to_value`]); present only when one was.
pub const ECON_CALENDAR_EXCLUDED: &str = "econ_calendar_excluded";
/// `finnhub_client._BASE_URL`.
pub const FINNHUB_BASE_URL: &str = "https://finnhub.io/api/v1";
/// `finnhub_client._TIMEOUT_SEC`.
pub const FINNHUB_TIMEOUT: Duration = Duration::from_secs(10);
/// `finnhub_client.US_INDEX_PROXIES`.
pub const US_INDEX_PROXIES: [(&str, &str); 3] = [
    ("SPY", "S&P500(SPY)"),
    ("DIA", "다우(DIA)"),
    ("QQQ", "나스닥100(QQQ)"),
];
/// `finnhub_client.US_SECTOR_ETFS`.
pub const US_SECTOR_ETFS: [(&str, &str); 11] = [
    ("XLK", "기술"),
    ("XLF", "금융"),
    ("XLE", "에너지"),
    ("XLV", "헬스케어"),
    ("XLY", "경기소비"),
    ("XLP", "필수소비"),
    ("XLI", "산업재"),
    ("XLU", "유틸리티"),
    ("XLB", "소재"),
    ("XLRE", "리츠"),
    ("XLC", "커뮤니케이션"),
];
/// `_NEWS_LIMIT`.
const NEWS_LIMIT: usize = 8;
/// `_EARNINGS_YOY_LIMIT`.
const EARNINGS_YOY_LIMIT: usize = 12;
/// `fetch_earnings_calendar`'s `limit`.
const EARNINGS_CALENDAR_LIMIT: usize = 40;
/// `fetch_company_earnings`' `limit`.
const COMPANY_EARNINGS_LIMIT: usize = 12;

// ── the ledger ──────────────────────────────────────────────────────────────────────────

/// `macro_release_store._ACTUAL_CAPTURE_FIELDS`.
const ACTUAL_CAPTURE_FIELDS: [&str; 11] = [
    "actual",
    "unit",
    "data_period",
    "released_at_utc",
    "actual_source",
    "actual_series_id",
    "actual_calculation",
    "actual_basis",
    "actual_previous_current_series",
    "actual_previous_period",
    "actual_labor_components",
];
/// `macro_release_store._EXPECTATION_CAPTURE_BUNDLES`.
const EXPECTATION_BUNDLES: [(&str, &[&str]); 2] = [
    (
        "survey_consensus",
        &[
            "survey_consensus",
            "survey_consensus_raw",
            "consensus_captured_at_utc",
            "consensus_source",
        ],
    ),
    (
        "model_nowcast",
        &[
            "model_nowcast",
            "model_nowcast_as_of",
            "model_nowcast_source",
            "model_nowcast_captured_at_utc",
            "model_nowcast_raw_sha256",
        ],
    ),
];

fn expectation_field(key: &str) -> bool {
    EXPECTATION_BUNDLES
        .iter()
        .any(|(_, fields)| fields.contains(&key))
}

/// One stored snapshot: event, capture instant (µs), capture text, source type, payload.
type Snapshot = (String, i64, String, String, Map<String, Value>);

/// Every snapshot of the ledger, parsed; `None` without a ledger file.
fn read_snapshots(path: &Path) -> Result<Option<Vec<Snapshot>>, String> {
    if !path.exists() {
        return Ok(None);
    }
    let operational = |error: rusqlite::Error| format!("OperationalError: {error}");
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(operational)?;
    conn.busy_timeout(Duration::from_secs(10))
        .map_err(operational)?;
    let mut statement = match conn.prepare(
        "SELECT event_id, captured_at_utc, payload_json, source_type \
         FROM macro_release_snapshots ORDER BY event_id, captured_at_utc, source_type",
    ) {
        Ok(statement) => statement,
        // Python's store creates the table before reading: a ledger without it is empty.
        Err(error) if error.to_string().contains("no such table") => return Ok(Some(Vec::new())),
        Err(error) => return Err(operational(error)),
    };
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
            ))
        })
        .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
        .map_err(operational)?;
    let mut snapshots = Vec::with_capacity(rows.len());
    for (event_id, captured, payload, source) in rows {
        let instant = aware_instant(Some(&Value::String(captured.clone()))).ok_or_else(|| {
            format!("ValueError: macro timestamp must include a timezone: {captured}")
        })?;
        let Value::Object(payload) = serde_json::from_str::<Value>(&payload)
            .map_err(|error| format!("JSONDecodeError: macro snapshot payload: {error}"))?
        else {
            return Err("ValueError: macro snapshot payload is not an object".to_owned());
        };
        snapshots.push((event_id, instant, captured, source, payload));
    }
    Ok(Some(snapshots))
}

/// `MacroReleaseStore.latest(None, None)` (module doc: the fields the projection reads).
fn fold(mut snapshots: Vec<Snapshot>) -> Vec<Map<String, Value>> {
    snapshots.sort_by(|a, b| (&a.0, a.1, &a.2, &a.3).cmp(&(&b.0, b.1, &b.2, &b.3)));
    let mut order: Vec<String> = Vec::new();
    let mut accumulated: BTreeMap<String, Map<String, Value>> = BTreeMap::new();
    for (event_id, _, _, _, decoded) in &snapshots {
        let target = accumulated.entry(event_id.clone()).or_insert_with(|| {
            order.push(event_id.clone());
            Map::new()
        });
        for (key, value) in decoded {
            if expectation_field(key) {
                continue;
            }
            if !value.is_null() || !target.contains_key(key) {
                target.insert(key.clone(), value.clone());
            }
        }
        let replace = |target: &mut Map<String, Value>, fields: &[&str]| {
            for key in fields {
                match decoded.get(*key) {
                    Some(value) => {
                        target.insert((*key).to_owned(), value.clone());
                    }
                    None => {
                        target.remove(*key);
                    }
                }
            }
        };
        if decoded.get("actual").is_some_and(|value| !value.is_null()) {
            replace(target, &ACTUAL_CAPTURE_FIELDS);
        }
        for (anchor, fields) in EXPECTATION_BUNDLES {
            if decoded.get(anchor).is_some_and(|value| !value.is_null())
                || (fields.iter().any(|key| decoded.contains_key(*key))
                    && target.get(anchor).is_none_or(Value::is_null))
            {
                replace(target, fields);
            }
        }
    }
    let mut rows: Vec<Map<String, Value>> = order
        .iter()
        .filter_map(|event_id| accumulated.remove(event_id))
        .collect();
    rows.sort_by(|a, b| {
        (
            str_or_empty(a.get("scheduled_at_utc")),
            str_or_empty(a.get("event_id")),
        )
            .cmp(&(
                str_or_empty(b.get("scheduled_at_utc")),
                str_or_empty(b.get("event_id")),
            ))
    });
    rows
}

/// The ledger's US calendar rows (`None` = not supplied) and the rows the release scope left out.
pub type OfficialMacroRows = (Option<Vec<Map<String, Value>>>, scope::Exclusions);

/// `_macro_rows(state_dir) or None`: the ledger's US release events without the FOMC schedule
/// (module doc), and the folded rows the release scope left out ([`scope`]; none without a
/// ledger).
///
/// # Errors
///
/// The ledger cannot be read or folded.
pub fn official_macro_rows(state_dir: &Path) -> Result<OfficialMacroRows, String> {
    let Some(snapshots) = read_snapshots(&state_dir.join(MACRO_RELEASE_STORE))? else {
        return Ok((None, scope::Exclusions::default()));
    };
    let (events, excluded) = scope::split(fold(snapshots));
    let rows: Vec<Map<String, Value>> = events
        .into_iter()
        .filter(|row| {
            row.get("schedule_source").and_then(Value::as_str) != Some(FOMC_SCHEDULE_SOURCE)
        })
        .filter(|row| {
            let country = match row.get("country") {
                Some(value) if truthy(value) => py_str(value),
                _ => "US".to_owned(),
            };
            matches!(country.to_uppercase().as_str(), "US" | "USD")
        })
        .collect();
    Ok(((!rows.is_empty()).then_some(rows), excluded))
}

/// The brief's `econ_calendar` from the ledger, with [`ECON_CALENDAR_EXCLUDED`] beside it when the
/// release scope left a ledger row out (removed when none was).
fn put_ledger_calendar(
    brief: &mut Map<String, Value>,
    econ: &[Value],
    excluded: &scope::Exclusions,
) {
    brief.insert("econ_calendar".into(), Value::Array(econ.to_vec()));
    if excluded.is_empty() {
        brief.remove(ECON_CALENDAR_EXCLUDED);
    } else {
        brief.insert(ECON_CALENDAR_EXCLUDED.into(), excluded.to_value());
    }
}

/// `_project_official_macro_rows`: the brief's calendar rows, by date then event.
pub fn project_official_rows(rows: &[Map<String, Value>]) -> Vec<Value> {
    let mut projected: Vec<(String, String, Value)> = Vec::new();
    for row in rows {
        let scheduled = str_or_empty(row.get("scheduled_at_utc"));
        let date: String = if scheduled.chars().count() >= 10 {
            scheduled.chars().take(10).collect()
        } else {
            str_or_empty(row.get("date"))
        };
        let kind = py_strip(&str_or_empty(row.get("kind"))).to_owned();
        if date.is_empty() || kind.is_empty() {
            continue;
        }
        let get = |key: &str| row.get(key).cloned().unwrap_or(Value::Null);
        let previous = match row.get("previous_revised") {
            Some(value) => value.clone(),
            None => get("previous_initial"),
        };
        let event_key = str_or_empty(row.get("event_id"));
        projected.push((
            date.clone(),
            event_key,
            json!({
                "event_id": get("event_id"),
                "date": date,
                "name": kind,
                "actual": get("actual"),
                "estimate": get("survey_consensus"),
                "survey_consensus": get("survey_consensus"),
                "model_nowcast": get("model_nowcast"),
                "previous": previous,
                "previous_initial": get("previous_initial"),
                "previous_revised": get("previous_revised"),
                "unit": get("unit"),
                "importance": get("importance"),
                "scheduled_at_utc": get("scheduled_at_utc"),
                "released_at_utc": get("released_at_utc"),
                "source_url": get("source_url"),
                "quality": get("quality"),
                "source_status": get("source_status"),
            }),
        ));
    }
    projected.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
    projected.into_iter().map(|(_, _, row)| row).collect()
}

// ── Finnhub ─────────────────────────────────────────────────────────────────────────────

/// One `/quote` (`UsQuote`).
#[derive(Clone, Debug, PartialEq)]
struct Quote {
    symbol: &'static str,
    label: &'static str,
    current: f64,
    prev_close: f64,
    change_pct: f64,
    ts_epoch: Option<i64>,
}

/// `FinnhubClient._fetch(path, params)`: the keyed GET (`token` last).
async fn finnhub<H: PublicJson>(
    http: &H,
    key: &str,
    path: &str,
    params: &[(&str, &str)],
) -> Result<Value, PublicHttpError> {
    let url = format!("{FINNHUB_BASE_URL}{path}");
    let mut all: Vec<(&str, &str)> = params.to_vec();
    all.push(("token", key));
    http.get_json_keyed(&url, &all, &[], FINNHUB_TIMEOUT).await
}

/// `int(ts) if isinstance(ts, (int, float)) and ts > 0 else None` (a `bool` is an int).
fn positive_epoch(value: Option<&Value>) -> Option<i64> {
    match value? {
        Value::Bool(true) => Some(1),
        Value::Number(number) => {
            if let Some(int) = number.as_i64() {
                (int > 0).then_some(int)
            } else {
                // `int(float)` truncates toward zero (a float beyond `i64` saturates here).
                number
                    .as_f64()
                    .filter(|f| *f > 0.0)
                    .map(|f| f.trunc() as i64)
            }
        }
        _ => None,
    }
}

/// `finnhub_client.parse_quote`: `c` and `pc` finite and positive, `dp` finite.
fn parse_quote(symbol: &'static str, label: &'static str, payload: &Value) -> Option<Quote> {
    let payload = payload.as_object()?;
    let positive = |key: &str| finite(payload.get(key)).filter(|f| *f > 0.0);
    Some(Quote {
        symbol,
        label,
        current: positive("c")?,
        prev_close: positive("pc")?,
        change_pct: finite(payload.get("dp"))?,
        ts_epoch: positive_epoch(payload.get("t")),
    })
}

/// `fetch_quote` over a list (`fetch_us_market_snapshot` / `fetch_us_sector_snapshot`).
async fn quotes<H: PublicJson>(
    http: &H,
    key: &str,
    list: &[(&'static str, &'static str)],
) -> Vec<Quote> {
    let mut out = Vec::new();
    for &(symbol, label) in list {
        if let Ok(payload) = finnhub(http, key, "/quote", &[("symbol", symbol)]).await
            && let Some(quote) = parse_quote(symbol, label, &payload)
        {
            out.push(quote);
        }
    }
    out
}

/// `fetch_market_news(limit=8)` → the brief's news rows (`parse_news`).
async fn market_news<H: PublicJson>(http: &H, key: &str) -> Vec<Value> {
    let Ok(Value::Array(rows)) = finnhub(http, key, "/news", &[("category", "general")]).await
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for row in rows.iter().filter_map(Value::as_object) {
        let text = |key: &str| py_strip(&str_or_empty(row.get(key))).to_owned();
        let headline = text("headline");
        let Some(epoch) = positive_epoch(row.get("datetime")) else {
            continue;
        };
        if headline.is_empty() {
            continue;
        }
        out.push(json!({
            "headline": headline,
            "source": text("source"),
            "ts_epoch": epoch,
            "url": text("url"),
            "summary": text("summary"),
        }));
        if out.len() >= NEWS_LIMIT {
            break;
        }
    }
    out
}

/// `isinstance(v, int) and not isinstance(v, bool)` (a JSON integer) within `range`.
fn int_in(value: Option<&Value>, range: Option<std::ops::RangeInclusive<i64>>) -> bool {
    is_int(value)
        && range.is_none_or(|range| {
            value
                .and_then(Value::as_i64)
                .is_some_and(|int| range.contains(&int))
        })
}

/// `fetch_earnings_calendar(from_date, to_date)` (fail-soft): the whitelisted rows.
async fn earnings_calendar<H: PublicJson>(
    http: &H,
    key: &str,
    (from, to): (&str, &str),
) -> Vec<Map<String, Value>> {
    let Ok(payload) = finnhub(
        http,
        key,
        "/calendar/earnings",
        &[("from", from), ("to", to)],
    )
    .await
    else {
        return Vec::new();
    };
    let Some(Value::Array(rows)) = payload.get("earningsCalendar") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for row in rows.iter().filter_map(Value::as_object) {
        let date = py_strip(&str_or_empty(row.get("date"))).to_owned();
        let symbol = py_strip(&str_or_empty(row.get("symbol"))).to_owned();
        if date.is_empty() || symbol.is_empty() {
            continue;
        }
        let hour = py_strip(&str_or_empty(row.get("hour"))).to_owned();
        let quarter = row.get("quarter");
        let year = row.get("year");
        let mut entry = Map::new();
        entry.insert("date".into(), json!(date));
        entry.insert("symbol".into(), json!(symbol));
        entry.insert(
            "hour".into(),
            if hour.is_empty() {
                Value::Null
            } else {
                json!(hour)
            },
        );
        entry.insert(
            "quarter".into(),
            if int_in(quarter, Some(1..=4)) {
                quarter.cloned().unwrap_or(Value::Null)
            } else {
                Value::Null
            },
        );
        entry.insert(
            "year".into(),
            if int_in(year, None) {
                year.cloned().unwrap_or(Value::Null)
            } else {
                Value::Null
            },
        );
        entry.insert(
            "eps_estimate".into(),
            float_value(finite(row.get("epsEstimate"))),
        );
        entry.insert(
            "revenue_estimate".into(),
            float_value(finite(row.get("revenueEstimate"))),
        );
        out.push(entry);
        if out.len() >= EARNINGS_CALENDAR_LIMIT {
            break;
        }
    }
    out
}

/// `fetch_company_earnings(symbol=…, limit=12, raise_on_error=True)`; `None` where it raised.
async fn company_earnings<H: PublicJson>(
    http: &H,
    key: &str,
    symbol: &str,
) -> Option<Vec<Map<String, Value>>> {
    let normalized = py_strip(symbol).to_uppercase();
    let limit = COMPANY_EARNINGS_LIMIT.to_string();
    let payload = finnhub(
        http,
        key,
        "/stock/earnings",
        &[("symbol", normalized.as_str()), ("limit", limit.as_str())],
    )
    .await
    .ok()?;
    let Value::Array(rows) = payload else {
        return None;
    };
    let mut out = Vec::new();
    for row in &rows {
        let row = row.as_object()?;
        let event_symbol = py_strip(&str_or_empty(row.get("symbol"))).to_uppercase();
        let period = py_strip(&str_or_empty(row.get("period"))).to_owned();
        if event_symbol != normalized
            || period.is_empty()
            || !int_in(row.get("quarter"), Some(1..=4))
            || !int_in(row.get("year"), None)
        {
            // `raise_on_error`: one malformed row fails the call.
            return None;
        }
        let mut entry = Map::new();
        entry.insert("symbol".into(), json!(event_symbol));
        entry.insert("period".into(), json!(period));
        entry.insert(
            "quarter".into(),
            row.get("quarter").cloned().unwrap_or(Value::Null),
        );
        entry.insert(
            "year".into(),
            row.get("year").cloned().unwrap_or(Value::Null),
        );
        entry.insert("eps_actual".into(), float_value(finite(row.get("actual"))));
        out.push(entry);
    }
    out.truncate(COMPANY_EARNINGS_LIMIT);
    Some(out)
}

/// `_eps_yoy_comparison(estimate, prior_actual)` for two finite values.
fn eps_yoy(current: f64, prior: f64) -> [(&'static str, Value); 3] {
    let delta = current - prior;
    let pct = (prior > 0.0).then(|| delta / prior.abs() * 100.0);
    let status = if current == prior {
        "UNCHANGED"
    } else if prior < 0.0 && 0.0 <= current {
        "TURN_TO_PROFIT"
    } else if prior >= 0.0 && 0.0 > current {
        "TURN_TO_LOSS"
    } else if prior < 0.0 && current < 0.0 {
        if delta > 0.0 {
            "LOSS_NARROWING"
        } else {
            "LOSS_WIDENING"
        }
    } else if delta > 0.0 {
        "PROFIT_GROWTH"
    } else {
        "PROFIT_DECLINE"
    };
    [
        ("eps_yoy_status", json!(status)),
        ("eps_yoy_delta", float_value(Some(delta))),
        ("eps_yoy_pct", float_value(pct)),
    ]
}

/// `_enrich_upcoming_earnings(client, rows, limit=limit)`: each row with the prior year's EPS of
/// the same fiscal quarter, or the reason it has none.
async fn enrich_upcoming_earnings<H: PublicJson>(
    http: &H,
    key: &str,
    rows: Vec<Map<String, Value>>,
    limit: usize,
) -> Vec<Value> {
    let mut enriched = Vec::new();
    let mut displayed = 0_usize;
    let mut history: BTreeMap<String, Option<Vec<Map<String, Value>>>> = BTreeMap::new();
    for raw in rows {
        let mut row = raw;
        for field in [
            "eps_prior_year_actual",
            "eps_prior_year_period",
            "eps_yoy_delta",
            "eps_yoy_pct",
            "eps_yoy_reason",
        ] {
            row.insert(field.into(), Value::Null);
        }
        row.insert("eps_yoy_status".into(), json!("UNAVAILABLE"));
        let estimate = number(row.get("eps_estimate"));
        if estimate.is_some() || number(row.get("revenue_estimate")).is_some() {
            displayed += 1;
        }
        let symbol = py_strip(&str_or_empty(row.get("symbol"))).to_uppercase();
        let quarter = row.get("quarter").cloned();
        let fiscal_year = row.get("year").cloned();
        let identified = !symbol.is_empty()
            && int_in(quarter.as_ref(), Some(1..=4))
            && int_in(fiscal_year.as_ref(), None);
        let reason = if estimate.is_none() {
            Some("EPS_ESTIMATE_MISSING")
        } else if !identified {
            Some("FISCAL_IDENTITY_MISSING")
        } else if displayed > limit {
            Some("DISPLAY_ENRICHMENT_LIMIT")
        } else {
            if let std::collections::btree_map::Entry::Vacant(slot) = history.entry(symbol.clone())
            {
                slot.insert(company_earnings(http, key, &symbol).await);
            }
            match history.get(&symbol).and_then(Option::as_ref) {
                None => Some("HISTORY_SOURCE_UNAVAILABLE"),
                Some(events) => {
                    let quarter = quarter.as_ref().and_then(Value::as_i64);
                    let prior_year = fiscal_year.as_ref().and_then(Value::as_i64).map(|y| y - 1);
                    let prior = events.iter().find(|event| {
                        py_strip(&str_or_empty(event.get("symbol"))).to_uppercase() == symbol
                            && event.get("quarter").and_then(Value::as_i64) == quarter
                            && event.get("year").and_then(Value::as_i64) == prior_year
                            && number(event.get("eps_actual")).is_some()
                    });
                    match (prior, estimate) {
                        (Some(prior), Some(current)) => {
                            let prior_actual = number(prior.get("eps_actual")).unwrap_or(0.0);
                            for (field, value) in eps_yoy(current, prior_actual) {
                                row.insert(field.into(), value);
                            }
                            row.insert(
                                "eps_prior_year_actual".into(),
                                float_value(Some(prior_actual)),
                            );
                            row.insert(
                                "eps_prior_year_period".into(),
                                text_or_none(prior.get("period")),
                            );
                            None
                        }
                        _ => Some("PRIOR_YEAR_ACTUAL_NOT_RETURNED"),
                    }
                }
            }
        };
        if let Some(reason) = reason {
            row.insert("eps_yoy_reason".into(), json!(reason));
        }
        enriched.push(Value::Object(row));
    }
    enriched
}

// ── the axis ────────────────────────────────────────────────────────────────────────────

/// `_read_cache`: the stored brief when it is a JSON object (anything else = none).
fn read_cache(path: &Path) -> Option<Map<String, Value>> {
    let bytes = std::fs::read(path).ok()?;
    match serde_json::from_slice::<Value>(&bytes).ok()? {
        Value::Object(map) => Some(map),
        _ => None,
    }
}

fn quote_row(quote: &Quote) -> Value {
    json!({
        "symbol": quote.symbol,
        "label": quote.label,
        "current": quote.current,
        "prev_close": quote.prev_close,
        "change_pct": quote.change_pct,
        "ts_epoch": quote.ts_epoch,
    })
}

/// `refresh_us_market_brief(FINNHUB_API_KEY, state_dir, now=now,
/// official_macro_rows=_brief_macro_rows(None, state_dir))` (module doc; without its FRED fill).
///
/// # Errors
///
/// The ledger cannot be read or folded; the brief cannot be written.
pub async fn us_market_brief<H: PublicJson, A>(
    ctx: &DeskContext<H, A>,
    now: DateTime<Utc>,
) -> Result<AxisOutcome, String> {
    let path = ctx.state_dir.join(US_MARKET_BRIEF_FILE);
    let today_kst = kst_date(now.timestamp_micros()).unwrap_or_default();
    let cached = read_cache(&path);
    let (official_rows, excluded) = official_macro_rows(&ctx.state_dir)?;
    let official_econ: Option<Vec<Value>> = official_rows.as_ref().and_then(|rows| {
        let projected = project_official_rows(rows);
        // Rows that all fail the projection are not a verified empty calendar.
        (!projected.is_empty() || rows.is_empty()).then_some(projected)
    });
    let write = |brief: &Map<String, Value>| write_json(&path, &Value::Object(brief.clone()));
    if let Some(stored) = &cached
        && stored.get("kst_date").and_then(Value::as_str) == Some(today_kst.as_str())
        && stored.get("schema_version").and_then(Value::as_str)
            == Some(US_MARKET_BRIEF_SCHEMA_VERSION)
        && ["sectors", "earnings", "econ_calendar"]
            .iter()
            .all(|key| stored.contains_key(*key))
    {
        if let Some(econ) = &official_econ {
            let mut updated = stored.clone();
            put_ledger_calendar(&mut updated, econ, &excluded);
            let unchanged = ["econ_calendar", ECON_CALENDAR_EXCLUDED].iter().all(|key| {
                match (stored.get(*key), updated.get(*key)) {
                    (Some(before), Some(after)) => py_eq(before, after),
                    (before, after) => before.is_none() && after.is_none(),
                }
            });
            if !unchanged {
                write(&updated)?;
            }
        }
        return Ok(AxisOutcome::of_result(Some(&Value::Object(stored.clone()))));
    }
    let Some(api_key) = ctx.producer.get("FINNHUB_API_KEY") else {
        if let (Some(stored), Some(econ)) = (&cached, &official_econ) {
            let mut updated = stored.clone();
            put_ledger_calendar(&mut updated, econ, &excluded);
            write(&updated)?;
            return Ok(AxisOutcome::of_result(Some(&Value::Object(updated))));
        }
        if cached.is_none()
            && let Some(econ) = official_econ.as_ref().filter(|econ| !econ.is_empty())
        {
            let mut brief = match json!({
                "schema_version": US_MARKET_BRIEF_SCHEMA_VERSION,
                "kst_date": today_kst,
                "fetched_at_utc": iso_utc(ctx.now()),
                "quotes": [], "sectors": [], "earnings": [], "news": [],
            }) {
                Value::Object(brief) => brief,
                _ => Map::new(),
            };
            put_ledger_calendar(&mut brief, econ, &excluded);
            let brief = Value::Object(brief);
            write_json(&path, &brief)?;
            return Ok(AxisOutcome::of_result(Some(&brief)));
        }
        return Ok(AxisOutcome::of_result(cached.map(Value::Object).as_ref()));
    };
    let http = &ctx.http;
    let index = quotes(http, api_key, &US_INDEX_PROXIES).await;
    let mut sectors = quotes(http, api_key, &US_SECTOR_ETFS).await;
    let news = market_news(http, api_key).await;
    let d0 = NaiveDate::parse_from_str(&today_kst, "%Y-%m-%d")
        .map_err(|error| format!("ValueError: {error}"))?;
    let to = d0
        .checked_add_signed(TimeDelta::days(14))
        .ok_or_else(|| "OverflowError: date value out of range".to_owned())?;
    let (from, to) = (
        d0.format("%Y-%m-%d").to_string(),
        to.format("%Y-%m-%d").to_string(),
    );
    let mut calendar = earnings_calendar(http, api_key, (from.as_str(), to.as_str())).await;
    calendar.sort_by(|a, b| {
        let key = |row: &Map<String, Value>| {
            (
                str_or_empty(row.get("date")),
                str_or_empty(row.get("symbol")),
            )
        };
        key(a).cmp(&key(b))
    });
    let earnings = enrich_upcoming_earnings(http, api_key, calendar, EARNINGS_YOY_LIMIT).await;
    let mut econ: Value = Value::Array(official_econ.clone().unwrap_or_default());
    if index.is_empty() && news.is_empty() && !truthy(&econ) {
        return Ok(AxisOutcome::of_result(cached.map(Value::Object).as_ref()));
    }
    // An empty calendar the ledger did not supply inherits the stored one (`cached` truthy).
    if !truthy(&econ)
        && official_econ.is_none()
        && let Some(stored) = cached
            .as_ref()
            .filter(|stored| !stored.is_empty())
            .and_then(|stored| stored.get("econ_calendar"))
            .filter(|stored| truthy(stored))
    {
        econ = stored.clone();
    }
    // Sector rotation: change descending, ties in the list's order (a stable sort).
    sectors.sort_by(|a, b| {
        b.change_pct
            .partial_cmp(&a.change_pct)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let quote_rows: Vec<Value> = index.iter().map(quote_row).collect();
    let sector_rows: Vec<Value> = sectors
        .iter()
        .map(|q| json!({"symbol": q.symbol, "label": q.label, "change_pct": q.change_pct}))
        .collect();
    let mut brief = json!({
        "schema_version": US_MARKET_BRIEF_SCHEMA_VERSION,
        "kst_date": today_kst,
        "fetched_at_utc": iso_utc(ctx.now()),
        "quotes": quote_rows,
        "sectors": sector_rows,
        "earnings": earnings,
        "econ_calendar": econ,
        "news": news,
    });
    // The rows left out of a calendar the ledger supplied (an inherited one has none of its own).
    if official_econ.is_some() && !excluded.is_empty() {
        brief[ECON_CALENDAR_EXCLUDED] = excluded.to_value();
    }
    write_json(&path, &brief)?;
    Ok(AxisOutcome::of_result(Some(&brief)))
}

#[cfg(test)]
mod tests {
    use super::super::testing::{
        FakeHttp, ScriptedKis, assert_json_eq, context, producer_keys, scratch_dir,
    };
    use super::*;

    /// `test_us_market_brief._NOW` (KST 10:00 on 2026-07-19) and a later run the same KST day.
    const NOW: &str = "2026-07-19T01:00:00+00:00";
    const NOW_LATER: &str = "2026-07-19T06:00:30.500000+00:00";

    /// `test_refresh_fetches_once_per_kst_day`'s brief (one quote for every symbol).
    const STUB: &str = r#"
        {
         "schema_version": "us_market_brief.v2",
         "kst_date": "2026-07-19",
         "fetched_at_utc": "2026-07-19T01:00:00+00:00",
         "quotes": [
          {"symbol": "SPY", "label": "S&P500(SPY)", "current": 560.0, "prev_close": 550.0, "change_pct": 1.82, "ts_epoch": 1789000000},
          {"symbol": "DIA", "label": "다우(DIA)", "current": 560.0, "prev_close": 550.0, "change_pct": 1.82, "ts_epoch": 1789000000},
          {"symbol": "QQQ", "label": "나스닥100(QQQ)", "current": 560.0, "prev_close": 550.0, "change_pct": 1.82, "ts_epoch": 1789000000}
         ],
         "sectors": [
          {"symbol": "XLK", "label": "기술", "change_pct": 1.82},
          {"symbol": "XLF", "label": "금융", "change_pct": 1.82},
          {"symbol": "XLE", "label": "에너지", "change_pct": 1.82},
          {"symbol": "XLV", "label": "헬스케어", "change_pct": 1.82},
          {"symbol": "XLY", "label": "경기소비", "change_pct": 1.82},
          {"symbol": "XLP", "label": "필수소비", "change_pct": 1.82},
          {"symbol": "XLI", "label": "산업재", "change_pct": 1.82},
          {"symbol": "XLU", "label": "유틸리티", "change_pct": 1.82},
          {"symbol": "XLB", "label": "소재", "change_pct": 1.82},
          {"symbol": "XLRE", "label": "리츠", "change_pct": 1.82},
          {"symbol": "XLC", "label": "커뮤니케이션", "change_pct": 1.82}
         ],
         "earnings": [],
         "econ_calendar": [],
         "news": [
          {"headline": "Fed holds rates", "source": "Reuters", "ts_epoch": 1789000000, "url": "https://reuters.com/x", "summary": "FOMC kept rates unchanged."}
         ]
        }"#;

    /// Per-symbol answers, failures and the earnings join; no ledger, so no calendar.
    const RICH: &str = r#"
        {
         "schema_version": "us_market_brief.v2",
         "kst_date": "2026-07-19",
         "fetched_at_utc": "2026-07-19T01:00:00+00:00",
         "quotes": [
          {"symbol": "SPY", "label": "S&P500(SPY)", "current": 560.0, "prev_close": 550.0, "change_pct": 1.82, "ts_epoch": 1789000000}
         ],
         "sectors": [
          {"symbol": "XLK", "label": "기술", "change_pct": 2.5},
          {"symbol": "XLY", "label": "경기소비", "change_pct": 1.2},
          {"symbol": "XLB", "label": "소재", "change_pct": 1.0},
          {"symbol": "XLC", "label": "커뮤니케이션", "change_pct": 0.8},
          {"symbol": "XLI", "label": "산업재", "change_pct": 0.3},
          {"symbol": "XLU", "label": "유틸리티", "change_pct": 0.3},
          {"symbol": "XLV", "label": "헬스케어", "change_pct": 0.0},
          {"symbol": "XLF", "label": "금융", "change_pct": -0.4},
          {"symbol": "XLP", "label": "필수소비", "change_pct": -1.1},
          {"symbol": "XLRE", "label": "리츠", "change_pct": -2.0}
         ],
         "earnings": [
          {"date": "2026-07-20", "symbol": "NOID", "hour": null, "quarter": null, "year": null, "eps_estimate": 1.0, "revenue_estimate": null, "eps_prior_year_actual": null, "eps_prior_year_period": null, "eps_yoy_status": "UNAVAILABLE", "eps_yoy_delta": null, "eps_yoy_pct": null, "eps_yoy_reason": "FISCAL_IDENTITY_MISSING"},
          {"date": "2026-07-21", "symbol": "BRZE", "hour": "dmh", "quarter": 2, "year": 2027, "eps_estimate": 0.2, "revenue_estimate": 150000000.5, "eps_prior_year_actual": null, "eps_prior_year_period": null, "eps_yoy_status": "UNAVAILABLE", "eps_yoy_delta": null, "eps_yoy_pct": null, "eps_yoy_reason": "HISTORY_SOURCE_UNAVAILABLE"},
          {"date": "2026-07-21", "symbol": "FIRST", "hour": "bmo", "quarter": 3, "year": 2026, "eps_estimate": -0.5, "revenue_estimate": null, "eps_prior_year_actual": -1.0, "eps_prior_year_period": "2025-06-30", "eps_yoy_status": "LOSS_NARROWING", "eps_yoy_delta": 0.5, "eps_yoy_pct": null, "eps_yoy_reason": null},
          {"date": "2026-07-28", "symbol": "AAPL", "hour": "amc", "quarter": 3, "year": 2026, "eps_estimate": 1.1, "revenue_estimate": 89000000000.0, "eps_prior_year_actual": -0.2, "eps_prior_year_period": "2025-06-30", "eps_yoy_status": "TURN_TO_PROFIT", "eps_yoy_delta": 1.3, "eps_yoy_pct": null, "eps_yoy_reason": null}
         ],
         "econ_calendar": [],
         "news": [
          {"headline": "Fed holds rates", "source": "Reuters", "ts_epoch": 1789000000, "url": "https://reuters.com/x", "summary": "FOMC kept rates unchanged."},
          {"headline": "Oil jumps", "source": "AP", "ts_epoch": 1789000100, "url": "https://ap.example/y", "summary": "Crude rose."}
         ]
        }"#;

    /// The ledger's calendar over yesterday's brief.
    const LEDGER: &str = r#"
        {
         "schema_version": "us_market_brief.v2",
         "kst_date": "2026-07-19",
         "fetched_at_utc": "2026-07-19T01:00:00+00:00",
         "quotes": [
          {"symbol": "SPY", "label": "S&P500(SPY)", "current": 560.0, "prev_close": 550.0, "change_pct": 1.82, "ts_epoch": 1789000000},
          {"symbol": "DIA", "label": "다우(DIA)", "current": 560.0, "prev_close": 550.0, "change_pct": 1.82, "ts_epoch": 1789000000},
          {"symbol": "QQQ", "label": "나스닥100(QQQ)", "current": 560.0, "prev_close": 550.0, "change_pct": 1.82, "ts_epoch": 1789000000}
         ],
         "sectors": [
          {"symbol": "XLK", "label": "기술", "change_pct": 1.82},
          {"symbol": "XLF", "label": "금융", "change_pct": 1.82},
          {"symbol": "XLE", "label": "에너지", "change_pct": 1.82},
          {"symbol": "XLV", "label": "헬스케어", "change_pct": 1.82},
          {"symbol": "XLY", "label": "경기소비", "change_pct": 1.82},
          {"symbol": "XLP", "label": "필수소비", "change_pct": 1.82},
          {"symbol": "XLI", "label": "산업재", "change_pct": 1.82},
          {"symbol": "XLU", "label": "유틸리티", "change_pct": 1.82},
          {"symbol": "XLB", "label": "소재", "change_pct": 1.82},
          {"symbol": "XLRE", "label": "리츠", "change_pct": 1.82},
          {"symbol": "XLC", "label": "커뮤니케이션", "change_pct": 1.82}
         ],
         "earnings": [],
         "econ_calendar_excluded": {"policy_version": "macro-release-scope.v1", "counts": {"RETIRED_SUPPLEMENTAL_SCHEDULE": 1}, "event_ids": {"RETIRED_SUPPLEMENTAL_SCHEDULE": ["USD:FAIRECONOMY_WEEKLY_EXPORT:PPI:2026-07-23"]}},
         "econ_calendar": [
          {"event_id": "US:BLS:CPI:2026-06", "date": "2026-07-14", "name": "CPI", "actual": 2.7, "estimate": null, "survey_consensus": null, "model_nowcast": null, "previous": null, "previous_initial": null, "previous_revised": null, "unit": null, "importance": null, "scheduled_at_utc": "2026-07-14T12:30:00Z", "released_at_utc": null, "source_url": null, "quality": null, "source_status": null},
          {"event_id": "US:BEA:GDP:2026-07-20", "date": "2026-07-20", "name": "GDP", "actual": null, "estimate": null, "survey_consensus": null, "model_nowcast": null, "previous": null, "previous_initial": null, "previous_revised": null, "unit": null, "importance": null, "scheduled_at_utc": "2026-07-20T12:30:00Z", "released_at_utc": null, "source_url": null, "quality": "OFFICIAL_SCHEDULE", "source_status": null},
          {"event_id": "US:BLS:CPI:2026-07-21", "date": "2026-07-21", "name": "CPI", "actual": null, "estimate": 2.8, "survey_consensus": 2.8, "model_nowcast": null, "previous": 2.5, "previous_initial": 2.4, "previous_revised": 2.5, "unit": "%", "importance": null, "scheduled_at_utc": "2026-07-21T12:30:00Z", "released_at_utc": null, "source_url": null, "quality": null, "source_status": null},
          {"event_id": "US:LEGACY:NFP:2026-07-24", "date": "2026-07-24", "name": "EMPLOYMENT", "actual": null, "estimate": null, "survey_consensus": null, "model_nowcast": null, "previous": null, "previous_initial": null, "previous_revised": null, "unit": null, "importance": null, "scheduled_at_utc": "2026-07-24T12:30:00Z", "released_at_utc": null, "source_url": null, "quality": null, "source_status": null}
         ],
         "news": [
          {"headline": "Fed holds rates", "source": "Reuters", "ts_epoch": 1789000000, "url": "https://reuters.com/x", "summary": "FOMC kept rates unchanged."}
         ]
        }"#;

    /// The same KST day after one more capture: only the calendar replaced.
    const LEDGER_SAME_DAY: &str = r#"
        {
         "schema_version": "us_market_brief.v2",
         "kst_date": "2026-07-19",
         "fetched_at_utc": "2026-07-19T01:00:00+00:00",
         "quotes": [
          {"symbol": "SPY", "label": "S&P500(SPY)", "current": 560.0, "prev_close": 550.0, "change_pct": 1.82, "ts_epoch": 1789000000},
          {"symbol": "DIA", "label": "다우(DIA)", "current": 560.0, "prev_close": 550.0, "change_pct": 1.82, "ts_epoch": 1789000000},
          {"symbol": "QQQ", "label": "나스닥100(QQQ)", "current": 560.0, "prev_close": 550.0, "change_pct": 1.82, "ts_epoch": 1789000000}
         ],
         "sectors": [
          {"symbol": "XLK", "label": "기술", "change_pct": 1.82},
          {"symbol": "XLF", "label": "금융", "change_pct": 1.82},
          {"symbol": "XLE", "label": "에너지", "change_pct": 1.82},
          {"symbol": "XLV", "label": "헬스케어", "change_pct": 1.82},
          {"symbol": "XLY", "label": "경기소비", "change_pct": 1.82},
          {"symbol": "XLP", "label": "필수소비", "change_pct": 1.82},
          {"symbol": "XLI", "label": "산업재", "change_pct": 1.82},
          {"symbol": "XLU", "label": "유틸리티", "change_pct": 1.82},
          {"symbol": "XLB", "label": "소재", "change_pct": 1.82},
          {"symbol": "XLRE", "label": "리츠", "change_pct": 1.82},
          {"symbol": "XLC", "label": "커뮤니케이션", "change_pct": 1.82}
         ],
         "earnings": [],
         "econ_calendar_excluded": {"policy_version": "macro-release-scope.v1", "counts": {"RETIRED_SUPPLEMENTAL_SCHEDULE": 1}, "event_ids": {"RETIRED_SUPPLEMENTAL_SCHEDULE": ["USD:FAIRECONOMY_WEEKLY_EXPORT:PPI:2026-07-23"]}},
         "econ_calendar": [
          {"event_id": "US:BLS:CPI:2026-06", "date": "2026-07-14", "name": "CPI", "actual": 2.7, "estimate": null, "survey_consensus": null, "model_nowcast": null, "previous": null, "previous_initial": null, "previous_revised": null, "unit": null, "importance": null, "scheduled_at_utc": "2026-07-14T12:30:00Z", "released_at_utc": null, "source_url": null, "quality": null, "source_status": null},
          {"event_id": "US:BEA:GDP:2026-07-20", "date": "2026-07-20", "name": "GDP", "actual": null, "estimate": null, "survey_consensus": null, "model_nowcast": null, "previous": null, "previous_initial": null, "previous_revised": null, "unit": null, "importance": null, "scheduled_at_utc": "2026-07-20T12:30:00Z", "released_at_utc": null, "source_url": null, "quality": "OFFICIAL_SCHEDULE", "source_status": null},
          {"event_id": "US:BLS:CPI:2026-07-21", "date": "2026-07-21", "name": "CPI", "actual": null, "estimate": 2.8, "survey_consensus": 2.8, "model_nowcast": null, "previous": 2.5, "previous_initial": 2.4, "previous_revised": 2.5, "unit": "%", "importance": null, "scheduled_at_utc": "2026-07-21T12:30:00Z", "released_at_utc": null, "source_url": null, "quality": null, "source_status": null},
          {"event_id": "US:BLS:PPI:2026-07-22", "date": "2026-07-22", "name": "PPI", "actual": null, "estimate": null, "survey_consensus": null, "model_nowcast": null, "previous": null, "previous_initial": null, "previous_revised": null, "unit": null, "importance": null, "scheduled_at_utc": "2026-07-22T12:30:00Z", "released_at_utc": null, "source_url": null, "quality": null, "source_status": null},
          {"event_id": "US:LEGACY:NFP:2026-07-24", "date": "2026-07-24", "name": "EMPLOYMENT", "actual": null, "estimate": null, "survey_consensus": null, "model_nowcast": null, "previous": null, "previous_initial": null, "previous_revised": null, "unit": null, "importance": null, "scheduled_at_utc": "2026-07-24T12:30:00Z", "released_at_utc": null, "source_url": null, "quality": null, "source_status": null}
         ],
         "news": [
          {"headline": "Fed holds rates", "source": "Reuters", "ts_epoch": 1789000000, "url": "https://reuters.com/x", "summary": "FOMC kept rates unchanged."}
         ]
        }"#;

    /// No Finnhub key, no stored brief: the calendar alone.
    const NO_KEY_LEDGER: &str = r#"
        {
         "schema_version": "us_market_brief.v2",
         "kst_date": "2026-07-19",
         "fetched_at_utc": "2026-07-19T01:00:00+00:00",
         "quotes": [],
         "sectors": [],
         "earnings": [],
         "news": [],
         "econ_calendar_excluded": {"policy_version": "macro-release-scope.v1", "counts": {"RETIRED_SUPPLEMENTAL_SCHEDULE": 1}, "event_ids": {"RETIRED_SUPPLEMENTAL_SCHEDULE": ["USD:FAIRECONOMY_WEEKLY_EXPORT:PPI:2026-07-23"]}},
         "econ_calendar": [
          {"event_id": "US:BLS:CPI:2026-06", "date": "2026-07-14", "name": "CPI", "actual": 2.7, "estimate": null, "survey_consensus": null, "model_nowcast": null, "previous": null, "previous_initial": null, "previous_revised": null, "unit": null, "importance": null, "scheduled_at_utc": "2026-07-14T12:30:00Z", "released_at_utc": null, "source_url": null, "quality": null, "source_status": null},
          {"event_id": "US:BEA:GDP:2026-07-20", "date": "2026-07-20", "name": "GDP", "actual": null, "estimate": null, "survey_consensus": null, "model_nowcast": null, "previous": null, "previous_initial": null, "previous_revised": null, "unit": null, "importance": null, "scheduled_at_utc": "2026-07-20T12:30:00Z", "released_at_utc": null, "source_url": null, "quality": "OFFICIAL_SCHEDULE", "source_status": null},
          {"event_id": "US:BLS:CPI:2026-07-21", "date": "2026-07-21", "name": "CPI", "actual": null, "estimate": 2.8, "survey_consensus": 2.8, "model_nowcast": null, "previous": 2.5, "previous_initial": 2.4, "previous_revised": 2.5, "unit": "%", "importance": null, "scheduled_at_utc": "2026-07-21T12:30:00Z", "released_at_utc": null, "source_url": null, "quality": null, "source_status": null},
          {"event_id": "US:LEGACY:NFP:2026-07-24", "date": "2026-07-24", "name": "EMPLOYMENT", "actual": null, "estimate": null, "survey_consensus": null, "model_nowcast": null, "previous": null, "previous_initial": null, "previous_revised": null, "unit": null, "importance": null, "scheduled_at_utc": "2026-07-24T12:30:00Z", "released_at_utc": null, "source_url": null, "quality": null, "source_status": null}
         ]
        }"#;

    /// No calendar supplied: yesterday's calendar inherited.
    const INHERIT_ECON: &str = r#"
        {
         "schema_version": "us_market_brief.v2",
         "kst_date": "2026-07-19",
         "fetched_at_utc": "2026-07-19T01:00:00+00:00",
         "quotes": [
          {"symbol": "SPY", "label": "S&P500(SPY)", "current": 560.0, "prev_close": 550.0, "change_pct": 1.82, "ts_epoch": 1789000000},
          {"symbol": "DIA", "label": "다우(DIA)", "current": 560.0, "prev_close": 550.0, "change_pct": 1.82, "ts_epoch": 1789000000},
          {"symbol": "QQQ", "label": "나스닥100(QQQ)", "current": 560.0, "prev_close": 550.0, "change_pct": 1.82, "ts_epoch": 1789000000}
         ],
         "sectors": [
          {"symbol": "XLK", "label": "기술", "change_pct": 1.82},
          {"symbol": "XLF", "label": "금융", "change_pct": 1.82},
          {"symbol": "XLE", "label": "에너지", "change_pct": 1.82},
          {"symbol": "XLV", "label": "헬스케어", "change_pct": 1.82},
          {"symbol": "XLY", "label": "경기소비", "change_pct": 1.82},
          {"symbol": "XLP", "label": "필수소비", "change_pct": 1.82},
          {"symbol": "XLI", "label": "산업재", "change_pct": 1.82},
          {"symbol": "XLU", "label": "유틸리티", "change_pct": 1.82},
          {"symbol": "XLB", "label": "소재", "change_pct": 1.82},
          {"symbol": "XLRE", "label": "리츠", "change_pct": 1.82},
          {"symbol": "XLC", "label": "커뮤니케이션", "change_pct": 1.82}
         ],
         "earnings": [],
         "econ_calendar": [
          {"date": "2026-07-20", "name": "Consumer Price Index"}
         ],
         "news": [
          {"headline": "Fed holds rates", "source": "Reuters", "ts_epoch": 1789000000, "url": "https://reuters.com/x", "summary": "FOMC kept rates unchanged."}
         ]
        }"#;

    /// The ledger's snapshots as `MacroReleaseStore.capture` stored them (event, captured,
    /// source type, payload, raw sha256).
    const SNAPSHOTS: [(&str, &str, &str, &str, &str); 10] = [
        (
            "US:BLS:CPI:2026-07-21",
            "2026-07-18T00:00:00Z",
            "FACT",
            "{\"actual\":null,\"country\":\"US\",\"event_id\":\"US:BLS:CPI:2026-07-21\",\"kind\":\"CPI\",\"scheduled_at_utc\":\"2026-07-21T12:30:00Z\"}",
            "0000000000000000000000000000000000000000000000000000000000000000",
        ),
        (
            "KR:MODS:CPI:2026-07-22",
            "2026-07-18T00:00:00Z",
            "FACT",
            "{\"actual\":null,\"country\":\"KR\",\"event_id\":\"KR:MODS:CPI:2026-07-22\",\"kind\":\"CPI\",\"scheduled_at_utc\":\"2026-07-21T23:00:00Z\"}",
            "0000000000000000000000000000000000000000000000000000000000000001",
        ),
        (
            "US:LEGACY:NFP:2026-07-24",
            "2026-07-18T00:00:00Z",
            "FACT",
            "{\"actual\":null,\"event_id\":\"US:LEGACY:NFP:2026-07-24\",\"kind\":\"EMPLOYMENT\",\"scheduled_at_utc\":\"2026-07-24T12:30:00Z\"}",
            "0000000000000000000000000000000000000000000000000000000000000002",
        ),
        (
            "US:BEA:GDP:2026-07-20",
            "2026-07-18T00:00:00Z",
            "FACT",
            "{\"country\":\"US\",\"event_id\":\"US:BEA:GDP:2026-07-20\",\"kind\":\"GDP\",\"quality\":\"OFFICIAL_SCHEDULE\",\"schedule_source\":\"BEA\",\"scheduled_at_utc\":\"2026-07-20T12:30:00Z\"}",
            "0000000000000000000000000000000000000000000000000000000000000003",
        ),
        (
            "EUR:FAIRECONOMY_WEEKLY_EXPORT:GERMAN_PRELIM_CPI_M_M:2026-07-20",
            "2026-07-18T00:00:00Z",
            "FACT",
            "{\"country\":\"EUR\",\"event_id\":\"EUR:FAIRECONOMY_WEEKLY_EXPORT:GERMAN_PRELIM_CPI_M_M:2026-07-20\",\"kind\":\"GERMAN_PRELIM_CPI_M_M\",\"quality\":\"SUPPLEMENTAL_CONSENSUS_ONLY\",\"schedule_source\":\"FAIRECONOMY_WEEKLY_EXPORT\",\"scheduled_at_utc\":\"2026-07-20T06:00:00Z\"}",
            "0000000000000000000000000000000000000000000000000000000000000004",
        ),
        (
            "USD:FAIRECONOMY_WEEKLY_EXPORT:PPI:2026-07-23",
            "2026-07-18T00:00:00Z",
            "FACT",
            "{\"country\":\"USD\",\"event_id\":\"USD:FAIRECONOMY_WEEKLY_EXPORT:PPI:2026-07-23\",\"kind\":\"PPI\",\"scheduled_at_utc\":\"2026-07-23T12:30:00Z\"}",
            "0000000000000000000000000000000000000000000000000000000000000005",
        ),
        (
            "US:FED:FOMC:2026-07-29",
            "2026-07-18T00:00:00Z",
            "FACT",
            "{\"country\":\"US\",\"event_id\":\"US:FED:FOMC:2026-07-29\",\"kind\":\"FOMC\",\"schedule_source\":\"FED_FOMC_CALENDAR\",\"scheduled_at_utc\":\"2026-07-29T18:00:00Z\",\"summary_of_economic_projections\":false}",
            "0000000000000000000000000000000000000000000000000000000000000006",
        ),
        (
            "US:BLS:CPI:2026-06",
            "2026-07-14T12:30:21Z",
            "FACT",
            "{\"actual\":2.7,\"country\":\"US\",\"event_id\":\"US:BLS:CPI:2026-06\",\"kind\":\"CPI\",\"received_at_utc\":\"2026-07-14T12:30:21Z\",\"scheduled_at_utc\":\"2026-07-14T12:30:00Z\",\"schema\":\"macro_release.v1\"}",
            "0000000000000000000000000000000000000000000000000000000000000007",
        ),
        (
            "US:BLS:CPI:2026-06",
            "2026-07-15T00:00:00Z",
            "FACT",
            "{\"actual\":null,\"country\":\"US\",\"event_id\":\"US:BLS:CPI:2026-06\",\"kind\":\"CPI\",\"received_at_utc\":\"2026-07-15T00:00:00Z\",\"scheduled_at_utc\":\"2026-07-14T12:30:00Z\",\"schema\":\"macro_release.v1\"}",
            "0000000000000000000000000000000000000000000000000000000000000008",
        ),
        (
            "US:BLS:CPI:2026-07-21",
            "2026-07-18T11:55:00Z",
            "FACT",
            "{\"consensus_captured_at_utc\":\"2026-07-18T11:55:00Z\",\"event_id\":\"US:BLS:CPI:2026-07-21\",\"previous_initial\":2.4,\"previous_revised\":2.5,\"survey_consensus\":2.8,\"unit\":\"%\"}",
            "0000000000000000000000000000000000000000000000000000000000000009",
        ),
    ];

    /// The capture added before the same-day run.
    const LATE_SNAPSHOT: (&str, &str, &str, &str, &str) = (
        "US:BLS:PPI:2026-07-22",
        "2026-07-19T05:00:00Z",
        "FACT",
        "{\"actual\":null,\"country\":\"US\",\"event_id\":\"US:BLS:PPI:2026-07-22\",\"kind\":\"PPI\",\"scheduled_at_utc\":\"2026-07-22T12:30:00Z\"}",
        "0000000000000000000000000000000000000000000000000000000000000000",
    );

    /// Yesterday's stored brief (`test_us_market_brief`'s calendar row).
    const YESTERDAY: &str = r#"{"schema_version": "us_market_brief.v2", "kst_date": "2026-07-18",
        "fetched_at_utc": "2026-07-18T01:00:00+00:00", "quotes": [], "sectors": [],
        "earnings": [], "news": [],
        "econ_calendar": [{"date": "2026-07-20", "name": "Consumer Price Index"}]}"#;

    fn url(path: &str) -> String {
        format!("{FINNHUB_BASE_URL}{path}")
    }

    fn body(text: &str) -> Result<Value, &'static str> {
        Ok(serde_json::from_str(text).expect("a recorded body"))
    }

    /// `test_us_market_brief._fetch_stub`: one quote for every symbol, the news list for every
    /// other path (so `/calendar/earnings` has no row array).
    fn stub() -> FakeHttp {
        let mut http = FakeHttp::default();
        let news = r#"[{"headline": "Fed holds rates", "source": "Reuters", "datetime": 1789000000,
            "id": 1, "url": "https://reuters.com/x", "summary": "FOMC kept rates unchanged."}]"#;
        http.answers.insert(
            url("/quote"),
            body(r#"{"c": 560.0, "pc": 550.0, "dp": 1.82, "o": 552.0, "h": 561.0, "l": 551.0, "t": 1789000000}"#),
        );
        http.answers.insert(url("/news"), body(news));
        http.answers.insert(url("/calendar/earnings"), body(news));
        http
    }

    fn quote(dp: &str) -> Result<Value, &'static str> {
        body(&format!(
            r#"{{"c": 560.0, "pc": 550.0, "dp": {dp}, "o": 552.0, "h": 561.0, "l": 551.0, "t": 1789000000}}"#
        ))
    }

    /// Per-symbol answers of `gen_us_market_brief.py` (`test_finnhub_client.py` shapes): a failed
    /// and an unknown (all-zero) index quote, a failed sector, the calendar with malformed rows,
    /// the company earnings of two symbols and a failed third.
    fn rich() -> FakeHttp {
        let mut http = FakeHttp::default();
        let by_symbol = |path: &str, symbol: &str| format!("{}?symbol={symbol}", url(path));
        for (symbol, dp) in [
            ("SPY", "1.82"),
            ("XLK", "2.5"),
            ("XLF", "-0.4"),
            ("XLV", "0.0"),
            ("XLY", "1.2"),
            ("XLP", "-1.1"),
            ("XLI", "0.3"),
            ("XLU", "0.3"),
            ("XLB", "1.0"),
            ("XLRE", "-2.0"),
            ("XLC", "0.8"),
        ] {
            http.by_query.insert(by_symbol("/quote", symbol), quote(dp));
        }
        http.by_query
            .insert(by_symbol("/quote", "DIA"), Err("HTTPStatusError"));
        http.by_query
            .insert(by_symbol("/quote", "XLE"), Err("HTTPStatusError"));
        http.by_query.insert(
            by_symbol("/quote", "QQQ"),
            body(r#"{"c": 0, "pc": 0, "dp": 0, "o": 0, "h": 0, "l": 0, "t": 0}"#),
        );
        http.answers.insert(url("/news"), body(r#"[
            {"headline": "Fed holds rates", "source": "Reuters", "datetime": 1789000000, "id": 1,
             "url": "https://reuters.com/x", "summary": "FOMC kept rates unchanged."},
            {"headline": "", "source": "X", "datetime": 1789000050, "id": 2, "url": "", "summary": ""},
            {"headline": " Oil jumps ", "source": " AP ", "datetime": 1789000100, "id": 3,
             "url": "https://ap.example/y", "summary": " Crude rose. "}]"#));
        http.answers.insert(
            url("/calendar/earnings"),
            body(
                r#"{"earningsCalendar": [
            {"date": "2026-07-28", "symbol": "AAPL", "hour": "amc", "quarter": 3, "year": 2026,
             "epsEstimate": 1.1, "revenueEstimate": 89000000000, "epsActual": 999},
            {"date": "2026-07-21", "symbol": "FIRST", "hour": "bmo", "quarter": 3, "year": 2026,
             "epsEstimate": -0.5},
            {"date": "2026-07-20", "symbol": "NOID", "hour": "", "epsEstimate": 1.0},
            {"date": "2026-07-21", "symbol": "BRZE", "hour": "dmh", "quarter": 2, "year": 2027,
             "epsEstimate": 0.2, "revenueEstimate": 150000000.5},
            {"date": "", "symbol": "BAD"},
            "oops"]}"#,
            ),
        );
        http.by_query.insert(by_symbol("/stock/earnings", "AAPL"), body(r#"[
            {"symbol": "AAPL", "period": "2025-06-30", "quarter": 3, "year": 2025, "actual": -0.2,
             "estimate": -0.3, "surprise": 0.1, "surprisePercent": 33.3},
            {"symbol": "AAPL", "period": "2025-09-30", "quarter": 4, "year": 2025, "actual": 9.9}]"#));
        http.by_query.insert(by_symbol("/stock/earnings", "FIRST"), body(r#"[
            {"symbol": "FIRST", "period": "2025-06-30", "quarter": 3, "year": 2025, "actual": -1.0}]"#));
        http.by_query
            .insert(by_symbol("/stock/earnings", "BRZE"), Err("HTTPStatusError"));
        http
    }

    fn brief_context(
        state: &Path,
        http: FakeHttp,
        keys: &[(&str, &str)],
        now: &str,
    ) -> DeskContext<FakeHttp, ScriptedKis> {
        let mut ctx = context(http, Err("none".into()), state.to_path_buf(), now);
        ctx.producer = producer_keys(keys);
        ctx
    }

    fn insert_snapshots(state: &Path, rows: &[(&str, &str, &str, &str, &str)]) {
        std::fs::create_dir_all(state).expect("state");
        let conn = Connection::open(state.join(MACRO_RELEASE_STORE)).expect("ledger");
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS macro_release_snapshots (
               event_id TEXT NOT NULL, captured_at_utc TEXT NOT NULL, source_type TEXT NOT NULL,
               payload_json TEXT NOT NULL, raw_sha256 TEXT NOT NULL,
               PRIMARY KEY (event_id, captured_at_utc, source_type));",
        )
        .expect("table");
        for row in rows {
            conn.execute(
                "INSERT INTO macro_release_snapshots VALUES (?1, ?2, ?3, ?4, ?5)",
                [row.0, row.1, row.2, row.3, row.4],
            )
            .expect("snapshot");
        }
    }

    fn written(state: &Path) -> Value {
        serde_json::from_slice(&std::fs::read(state.join(US_MARKET_BRIEF_FILE)).expect("written"))
            .expect("json")
    }

    fn expected(text: &str) -> Value {
        serde_json::from_str(text).expect("expected")
    }

    async fn run(ctx: &DeskContext<FakeHttp, ScriptedKis>) -> Result<AxisOutcome, String> {
        let now = ctx.now();
        us_market_brief(ctx, now).await
    }

    /// `test_refresh_fetches_once_per_kst_day` at the HTTP level: 16 keyed calls (3 index + 11
    /// sector quotes, news, the earnings calendar), the Python brief, and none the same KST day.
    #[tokio::test]
    async fn the_python_brief_on_the_test_stub() {
        let state = scratch_dir("us-brief-stub");
        let http = stub();
        let calls = http.calls.clone();
        let ctx = brief_context(&state, http, &[("FINNHUB_API_KEY", "k")], NOW);
        assert_eq!(run(&ctx).await, Ok(AxisOutcome::new("OK", None)));
        assert_json_eq(&written(&state), &expected(STUB));
        let recorded = calls.lock().expect("calls").clone();
        assert_eq!(recorded.len(), 16);
        assert!(
            recorded[..14]
                .iter()
                .all(|call| call == &format!("KEYED {}?symbol&token []", url("/quote")))
        );
        assert_eq!(
            recorded[14..],
            [
                format!("KEYED {}?category&token []", url("/news")),
                format!("KEYED {}?from&to&token []", url("/calendar/earnings")),
            ]
        );
        let later = brief_context(&state, stub(), &[("FINNHUB_API_KEY", "k")], NOW_LATER);
        let later_calls = later.http.calls.clone();
        assert_eq!(run(&later).await, Ok(AxisOutcome::new("OK", None)));
        assert!(later_calls.lock().expect("calls").is_empty());
        assert_json_eq(&written(&state), &expected(STUB));
        let _ = std::fs::remove_dir_all(state);
    }

    /// The Python brief on per-symbol answers: failed and unknown quotes missing, the sectors by
    /// change (ties in list order), the earnings sorted by date then symbol with the prior-year
    /// join (TURN_TO_PROFIT, LOSS_NARROWING, a failed history, a row without fiscal identity),
    /// news cleaned; no ledger = no calendar, and nothing else is asked for one (no FRED call).
    #[tokio::test]
    async fn the_python_brief_on_rich_answers() {
        let state = scratch_dir("us-brief-rich");
        let http = rich();
        let calls = http.calls.clone();
        let ctx = brief_context(&state, http, &[("FINNHUB_API_KEY", "k")], NOW);
        assert_eq!(run(&ctx).await, Ok(AxisOutcome::new("OK", None)));
        assert_json_eq(&written(&state), &expected(RICH));
        let recorded = calls.lock().expect("calls").clone();
        assert_eq!(recorded.len(), 19);
        assert_eq!(
            recorded[16..],
            [
                format!("KEYED {}?symbol&limit&token []", url("/stock/earnings")),
                format!("KEYED {}?symbol&limit&token []", url("/stock/earnings")),
                format!("KEYED {}?symbol&limit&token []", url("/stock/earnings")),
            ]
        );
        assert!(!recorded.concat().contains("=k"));
        assert!(!recorded.concat().contains("stlouisfed"));
        let _ = std::fs::remove_dir_all(state);
    }

    /// The ledger's US calendar (FOMC schedule, KR and EUR rows out, a missing country = US,
    /// the consensus capture folded, the released actual kept over a later schedule-only
    /// capture) replaces yesterday's; the same KST day, one more capture replaces only the
    /// calendar, with no call (the Python file of both runs). Since the release scope
    /// (DESK-1101, `macro_release::scope`) the retired export's USD row is no calendar row and is
    /// named in `econ_calendar_excluded`.
    #[tokio::test]
    async fn the_ledger_calendar_and_its_same_day_update() {
        let state = scratch_dir("us-brief-ledger");
        insert_snapshots(&state, &SNAPSHOTS);
        std::fs::write(state.join(US_MARKET_BRIEF_FILE), YESTERDAY).expect("yesterday");
        let keys = [("FINNHUB_API_KEY", "k")];
        let ctx = brief_context(&state, stub(), &keys, NOW);
        let calls = ctx.http.calls.clone();
        assert_eq!(run(&ctx).await, Ok(AxisOutcome::new("OK", None)));
        assert_json_eq(&written(&state), &expected(LEDGER));
        assert_eq!(calls.lock().expect("calls").len(), 16);
        insert_snapshots(&state, &[LATE_SNAPSHOT]);
        let later = brief_context(&state, stub(), &keys, NOW_LATER);
        let later_calls = later.http.calls.clone();
        assert_eq!(run(&later).await, Ok(AxisOutcome::new("OK", None)));
        assert_json_eq(&written(&state), &expected(LEDGER_SAME_DAY));
        assert!(later_calls.lock().expect("calls").is_empty());
        let _ = std::fs::remove_dir_all(state);
    }

    /// DESK-1101 (2026-11-01, the desk's NFP history): the untitled 10:00 ET "NFP" rows (the
    /// Employment Situation of Veterans, misfiled by the old substring rule) and the retired
    /// export's 08:15 ET ADP row are no calendar rows; each is named with its reason beside the
    /// calendar, and the export's consensus joined to the official NFP stays. The same KST day, a
    /// ledger with nothing left out drops the record.
    #[tokio::test]
    async fn the_release_scope_keeps_the_nfp_history_to_the_employment_situation() {
        const OFFICIAL: (&str, &str, &str, &str, &str) = (
            "US:BLS:NFP:2026-09-04",
            "2026-09-04T21:46:05Z",
            "FACT",
            r#"{"actual":133.0,"consensus_captured_at_utc":"2026-09-04T04:55:02Z","consensus_source":"FAIRECONOMY_WEEKLY_EXPORT","country":"US","event_id":"US:BLS:NFP:2026-09-04","kind":"NFP","schedule_source":"BLS","scheduled_at_utc":"2026-09-04T12:30:00Z","survey_consensus":55.0}"#,
            "0000000000000000000000000000000000000000000000000000000000000011",
        );
        let state = scratch_dir("us-brief-scope");
        insert_snapshots(
            &state,
            &[
                OFFICIAL,
                (
                    "US:BLS:NFP:2025-03-20",
                    "2026-08-23T06:42:38Z",
                    "FACT",
                    r#"{"actual":42.0,"country":"US","event_id":"US:BLS:NFP:2025-03-20","kind":"NFP","schedule_source":"BLS","scheduled_at_utc":"2025-03-20T14:00:00Z"}"#,
                    "0000000000000000000000000000000000000000000000000000000000000012",
                ),
                (
                    "US:BLS:NFP:2026-04-28",
                    "2026-08-23T06:42:38Z",
                    "FACT",
                    r#"{"actual":214.0,"country":"US","event_id":"US:BLS:NFP:2026-04-28","kind":"NFP","schedule_source":"BLS","scheduled_at_utc":"2026-04-28T14:00:00Z"}"#,
                    "0000000000000000000000000000000000000000000000000000000000000013",
                ),
                (
                    "US:FAIRECONOMY_WEEKLY_EXPORT:NFP:2026-09-02",
                    "2026-09-02T09:22:53Z",
                    "SURVEY_CONSENSUS",
                    r#"{"actual":162.0,"country":"US","event_id":"US:FAIRECONOMY_WEEKLY_EXPORT:NFP:2026-09-02","kind":"NFP","quality":"SUPPLEMENTAL_ONLY","schedule_source":"FAIRECONOMY_WEEKLY_EXPORT","scheduled_at_utc":"2026-09-02T12:15:00Z","survey_consensus":47.0}"#,
                    "0000000000000000000000000000000000000000000000000000000000000014",
                ),
                (
                    "US:BLS:NFP:2026-11-06",
                    "2026-10-31T19:30:01Z",
                    "FACT",
                    r#"{"country":"US","event_id":"US:BLS:NFP:2026-11-06","kind":"NFP","schedule_source":"BLS","scheduled_at_utc":"2026-11-06T13:30:00Z","source_title":"Employment Situation"}"#,
                    "0000000000000000000000000000000000000000000000000000000000000015",
                ),
            ],
        );
        let ctx = brief_context(&state, stub(), &[], NOW);
        assert_eq!(run(&ctx).await, Ok(AxisOutcome::new("OK", None)));
        let brief = written(&state);
        let ids = |brief: &Value| -> Vec<String> {
            brief["econ_calendar"]
                .as_array()
                .expect("a calendar")
                .iter()
                .map(|row| row["event_id"].as_str().expect("an id").to_owned())
                .collect()
        };
        assert_eq!(
            ids(&brief),
            ["US:BLS:NFP:2026-09-04", "US:BLS:NFP:2026-11-06"]
        );
        assert_eq!(brief["econ_calendar"][0]["survey_consensus"], json!(55.0));
        assert_eq!(
            brief[ECON_CALENDAR_EXCLUDED],
            json!({
                "policy_version": "macro-release-scope.v1",
                "counts": {
                    "BLS_UNTITLED_OFF_RELEASE_CLOCK": 2,
                    "RETIRED_SUPPLEMENTAL_SCHEDULE": 1,
                },
                "event_ids": {
                    "BLS_UNTITLED_OFF_RELEASE_CLOCK": [
                        "US:BLS:NFP:2025-03-20", "US:BLS:NFP:2026-04-28",
                    ],
                    "RETIRED_SUPPLEMENTAL_SCHEDULE": ["US:FAIRECONOMY_WEEKLY_EXPORT:NFP:2026-09-02"],
                },
            })
        );

        let clean = scratch_dir("us-brief-scope-clean");
        insert_snapshots(&clean, &[OFFICIAL]);
        std::fs::write(
            clean.join(US_MARKET_BRIEF_FILE),
            serde_json::to_vec(&brief).expect("the brief"),
        )
        .expect("today's brief");
        let later = brief_context(&clean, stub(), &[], NOW_LATER);
        assert_eq!(run(&later).await, Ok(AxisOutcome::new("OK", None)));
        let after = written(&clean);
        assert_eq!(ids(&after), ["US:BLS:NFP:2026-09-04"]);
        assert!(after.get(ECON_CALENDAR_EXCLUDED).is_none());
        for path in [state, clean] {
            let _ = std::fs::remove_dir_all(path);
        }
    }

    /// Without the Finnhub key: the calendar alone (or no file at all without a ledger); every
    /// call failing keeps yesterday's brief; no calendar supplied inherits yesterday's — the
    /// Python file of each case.
    #[tokio::test]
    async fn no_key_failures_and_the_inherited_calendar() {
        let ledger_only = scratch_dir("us-brief-no-key");
        insert_snapshots(&ledger_only, &SNAPSHOTS);
        let ctx = brief_context(&ledger_only, stub(), &[], NOW);
        assert_eq!(run(&ctx).await, Ok(AxisOutcome::new("OK", None)));
        assert_json_eq(&written(&ledger_only), &expected(NO_KEY_LEDGER));
        assert!(ctx.http.calls.lock().expect("calls").is_empty());

        let nothing = scratch_dir("us-brief-nothing");
        let ctx = brief_context(&nothing, stub(), &[], NOW);
        assert_eq!(run(&ctx).await, Ok(AxisOutcome::new("OK", None)));
        assert!(!nothing.join(US_MARKET_BRIEF_FILE).exists());

        let failing = scratch_dir("us-brief-failing");
        std::fs::create_dir_all(&failing).expect("state");
        std::fs::write(failing.join(US_MARKET_BRIEF_FILE), YESTERDAY).expect("yesterday");
        let ctx = brief_context(
            &failing,
            FakeHttp::default(),
            &[("FINNHUB_API_KEY", "k")],
            NOW,
        );
        assert_eq!(run(&ctx).await, Ok(AxisOutcome::new("OK", None)));
        assert_eq!(ctx.http.calls.lock().expect("calls").len(), 16);
        assert_eq!(
            std::fs::read_to_string(failing.join(US_MARKET_BRIEF_FILE)).expect("kept"),
            YESTERDAY
        );

        let inherit = scratch_dir("us-brief-inherit");
        std::fs::create_dir_all(&inherit).expect("state");
        std::fs::write(inherit.join(US_MARKET_BRIEF_FILE), YESTERDAY).expect("yesterday");
        let ctx = brief_context(&inherit, stub(), &[("FINNHUB_API_KEY", "k")], NOW);
        assert_eq!(run(&ctx).await, Ok(AxisOutcome::new("OK", None)));
        assert_json_eq(&written(&inherit), &expected(INHERIT_ECON));
        for path in [ledger_only, nothing, failing, inherit] {
            let _ = std::fs::remove_dir_all(path);
        }
    }

    /// `test_upcoming_earnings_missing_identity_and_daily_limit_stay_honest` (limit 2): a row
    /// without a fiscal identity, a join, a row past the display limit — one history call.
    #[tokio::test]
    async fn the_display_limit_and_the_missing_identity() {
        let mut http = FakeHttp::default();
        http.by_query.insert(
            format!("{}?symbol=FIRST", url("/stock/earnings")),
            body(r#"[{"period": "2025-06-30", "symbol": "FIRST", "quarter": 3, "year": 2025, "actual": -1.0}]"#),
        );
        let calls = http.calls.clone();
        let row = |text: &str| match body(text) {
            Ok(Value::Object(row)) => row,
            _ => Map::new(),
        };
        let rows = vec![
            row(r#"{"date": "2026-07-20", "symbol": "NOID", "eps_estimate": 1.0}"#),
            row(
                r#"{"date": "2026-07-21", "symbol": "FIRST", "quarter": 3, "year": 2026, "eps_estimate": -0.5}"#,
            ),
            row(
                r#"{"date": "2026-07-22", "symbol": "CAPPED", "quarter": 3, "year": 2026, "eps_estimate": 2.0}"#,
            ),
        ];
        let enriched = enrich_upcoming_earnings(&http, "k", rows, 2).await;
        assert_eq!(enriched[0]["eps_yoy_reason"], "FISCAL_IDENTITY_MISSING");
        assert_eq!(enriched[1]["eps_yoy_status"], "LOSS_NARROWING");
        assert_eq!(enriched[1]["eps_yoy_delta"], json!(0.5));
        assert_eq!(enriched[2]["eps_yoy_reason"], "DISPLAY_ENRICHMENT_LIMIT");
        assert_eq!(calls.lock().expect("calls").len(), 1);
    }
}
