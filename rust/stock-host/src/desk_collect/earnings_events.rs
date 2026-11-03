//! `earnings_events` → `earnings_events/{US,KR}.json` (`earnings_events.v1`,
//! `stock_strategy::playbook::earnings`; OVERHAUL-1103 O-17): each instrument's next earnings
//! events from what is already stored, for the runner's entry gate, the AI bundle, the held lots
//! and the desk calendar — one producer, one file a market.
//!
//! * **US** — the Finnhub `/calendar/earnings` reads `finnhub-pass` stores in the analysis lake's
//!   provider cache (`source=finnhub/kind=calendar`, one row a ticker and read day): the latest
//!   read's events from its day on (date · `bmo`/`amc`/`dmh` · the EPS and revenue consensus),
//!   every stored read's consensus of that next event (the revision, oldest first), and the latest
//!   `/stock/earnings` read (`kind=earnings`, `finnhub-earnings`): the last four quarters reported
//!   against their consensus.
//! * **KR** — the DART IR notices (`events.v1` `market=KR/source=dart_ir`, `IR_SCHEDULED`) whose
//!   purpose names the results (`earnings`) with a stated day and time (KST: before 09:00 = before
//!   the open, before 15:30 = during, else after), a corrected notice replacing the one it
//!   corrects; then the periodic-report calendar (`kr_earnings_calendar.v2`): its pattern or
//!   deadline day, **estimated** — a filing deadline is not the reaction day, so it never gates.
//!   The preliminary-results disclosures (잠정실적) are not patterned here (not done: O-17).
//! * **Honest states** — a source with nothing committed, or unreadable, is named in `sources`
//!   (`MISSING` · `UNREADABLE`, why); the file is still written, so a reader sees why a name has
//!   no event rather than "no earnings". The axis' outcome is `PARTIAL` then.
//! * **When** — made again only when an input moved: the provider-cache buckets' and the IR
//!   partitions' committed generations, the periodic calendar's run, the KST date (the file's
//!   `inputs`). The cadence is the desk collector's (5 min); a day's Finnhub pass commits once.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use chrono::{DateTime, NaiveDate, Utc};
use serde_json::Value;
use stock_analysis::docstore;
use stock_analysis::provider_cache::{CACHE_SPEC, CacheRow, buckets_of};
use stock_strategy::playbook::earnings::{
    EarningsEvent, EarningsFile, EarningsHour, EarningsSource, EstimateRead, InstrumentEarnings,
    ReportedQuarter, SCHEMA, SourceState, file_path,
};

use super::DeskContext;
use super::market_data::AxisOutcome;
use crate::legacy_import::py::kst_date;

/// A US calendar read older than this many days is stale (`finnhub-pass` reads a name weekly, and
/// daily within 14 days of its event).
pub const US_STALE_AFTER_DAYS: i64 = 10;
/// The KR file's reads are its production's (the notices are read whole each time).
pub const KR_STALE_AFTER_DAYS: i64 = 3;
/// Consensus reads kept per name (the revision).
pub const REVISIONS_KEPT: usize = 8;
/// Reported quarters kept per name.
pub const REPORTED_KEPT: usize = 4;
/// A KR IR notice's day kept this many days back (a passed event stays visible a little).
pub const KR_PAST_DAYS: i64 = 7;

/// The provider-cache partition of `kind`'s `bucket`.
fn cache_partition(kind: &str, bucket: u32) -> String {
    format!("source=finnhub/kind={kind}/bucket={bucket:04}")
}

/// The committed generation of a docstore partition (its `CURRENT`, the data not read).
fn generation(root: &Path, dataset: &str, partition: &str) -> Result<Option<u64>, String> {
    let dir = stock_lake::layout::partition_dir(root, dataset, partition)
        .map_err(|error| format!("{partition}: {error}"))?;
    stock_lake::layout::read_current(&dir).map_err(|error| format!("{partition} CURRENT: {error}"))
}

/// The ticker and read day of a cache key `<kind>_<ticker>_<YYYYMMDD>`.
fn key_parts<'k>(kind: &str, key: &'k str) -> Option<(&'k str, NaiveDate)> {
    let (ticker, day) = key
        .strip_prefix(kind)?
        .strip_prefix('_')?
        .rsplit_once('_')?;
    Some((ticker, NaiveDate::parse_from_str(day, "%Y%m%d").ok()?))
}

/// Every stored row of `kind` (`None` = nothing committed in any bucket).
fn cache_rows(analysis: &Path, kind: &str) -> Result<Option<Vec<CacheRow>>, String> {
    let mut rows = Vec::new();
    let mut any = false;
    for bucket in 0..buckets_of(kind) {
        let partition = cache_partition(kind, bucket);
        let (held, mut read) = docstore::read::<CacheRow>(analysis, &CACHE_SPEC, &partition)
            .map_err(|error| format!("provider_cache {partition}: {error}"))?;
        any |= held.is_some();
        rows.append(&mut read);
    }
    Ok(any.then_some(rows))
}

fn number(value: &Value) -> Option<f64> {
    value.as_f64().filter(|value| value.is_finite())
}

/// One Finnhub calendar event as an [`EarningsEvent`].
fn finnhub_event(event: &Value) -> Option<EarningsEvent> {
    let date = NaiveDate::parse_from_str(event["date"].as_str()?, "%Y-%m-%d").ok()?;
    let fiscal = match (event["year"].as_i64(), event["quarter"].as_i64()) {
        (Some(year), Some(quarter)) => Some(format!("{year}Q{quarter}")),
        _ => None,
    };
    Some(EarningsEvent {
        date,
        hour: EarningsHour::of_finnhub(event["hour"].as_str().unwrap_or("")),
        source: EarningsSource::FinnhubCalendar,
        estimated: false,
        fiscal,
        eps_estimate: number(&event["epsEstimate"]),
        revenue_estimate: number(&event["revenueEstimate"]),
        detail: None,
    })
}

/// The US instruments (module doc) from the calendar and earnings rows.
#[must_use]
pub fn us_instruments(
    calendar: &[CacheRow],
    earnings: &[CacheRow],
) -> BTreeMap<String, InstrumentEarnings> {
    // ticker → (read day → (written, events)).
    let mut reads: BTreeMap<&str, BTreeMap<NaiveDate, (i64, Vec<EarningsEvent>)>> = BTreeMap::new();
    for row in calendar {
        let Some((ticker, day)) = key_parts("calendar", &row.cache_key) else {
            continue;
        };
        let Ok(record) = serde_json::from_str::<Value>(&row.record) else {
            continue;
        };
        let mut events: Vec<EarningsEvent> = record["payload"]["earningsCalendar"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(finnhub_event)
            .collect();
        events.sort_by_key(|event| event.date);
        events.dedup_by(|a, b| a.date == b.date);
        reads
            .entry(ticker)
            .or_default()
            .insert(day, (row.written_at_ns, events));
    }
    let mut reported: BTreeMap<&str, (NaiveDate, i64, Vec<ReportedQuarter>)> = BTreeMap::new();
    for row in earnings {
        let Some((ticker, day)) = key_parts("earnings", &row.cache_key) else {
            continue;
        };
        if reported
            .get(ticker)
            .is_some_and(|(held, _, _)| *held >= day)
        {
            continue;
        }
        let Ok(record) = serde_json::from_str::<Value>(&row.record) else {
            continue;
        };
        let mut quarters: Vec<ReportedQuarter> = record["payload"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|quarter| {
                Some(ReportedQuarter {
                    period: quarter["period"].as_str()?.to_owned(),
                    actual: number(&quarter["actual"]),
                    estimate: number(&quarter["estimate"]),
                    surprise_pct: number(&quarter["surprisePercent"]),
                })
            })
            .collect();
        quarters.sort_by(|a, b| b.period.cmp(&a.period));
        quarters.truncate(REPORTED_KEPT);
        reported.insert(ticker, (day, row.written_at_ns, quarters));
    }
    let mut out = BTreeMap::new();
    for (ticker, by_day) in &reads {
        let Some((&read_day, (read_at_ns, events))) = by_day.iter().next_back() else {
            continue;
        };
        let upcoming: Vec<EarningsEvent> = events
            .iter()
            .filter(|event| event.date >= read_day)
            .cloned()
            .collect();
        // The next event's consensus as every stored read stated it (matched by its day).
        let revisions: Vec<EstimateRead> = upcoming.first().map_or_else(Vec::new, |next| {
            let mut kept: Vec<EstimateRead> = by_day
                .iter()
                .filter_map(|(day, (_, events))| {
                    let same = events.iter().find(|event| {
                        event.date == next.date
                            || (next.fiscal.is_some() && event.fiscal == next.fiscal)
                    })?;
                    Some(EstimateRead {
                        read_day: *day,
                        eps_estimate: same.eps_estimate,
                        revenue_estimate: same.revenue_estimate,
                    })
                })
                .collect();
            let skip = kept.len().saturating_sub(REVISIONS_KEPT);
            kept.drain(..skip);
            kept
        });
        let (quarters, reported_at_ns) = reported
            .get(ticker)
            .map_or((Vec::new(), None), |(_, at, quarters)| {
                (quarters.clone(), Some(*at))
            });
        out.insert(
            (*ticker).to_owned(),
            InstrumentEarnings {
                symbol: (*ticker).to_owned(),
                read_day,
                read_at_ns: *read_at_ns,
                events: upcoming,
                revisions,
                reported: quarters,
                reported_at_ns,
            },
        );
    }
    out
}

/// One KR IR notice of the results, as read from `events.v1` `dart_ir`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IrRow {
    /// The ticker (`stock_code`).
    pub symbol: String,
    /// The filing's receipt number.
    pub rcept_no: String,
    /// The filing's day.
    pub filed: NaiveDate,
    /// The IR's day.
    pub day: NaiveDate,
    /// The IR's KST time (`HH:MM`), when stated.
    pub time: Option<String>,
    /// The purpose's words.
    pub purpose: Option<String>,
    /// The filing a correction corrects (its day), when it is one.
    pub corrects: Option<NaiveDate>,
    /// When the row became known (UTC ns).
    pub available_at_ns: i64,
}

/// The KR instruments (module doc) from the results' IR notices and the periodic calendar's
/// `by_symbol` (`kr_earnings_calendar.v2`), as of `today` (KST) and the production `now_ns`.
#[must_use]
pub fn kr_instruments(
    notices: &[IrRow],
    periodic: Option<&serde_json::Map<String, Value>>,
    today: NaiveDate,
    now_ns: i64,
) -> BTreeMap<String, InstrumentEarnings> {
    let mut by_symbol: BTreeMap<&str, Vec<&IrRow>> = BTreeMap::new();
    for notice in notices {
        by_symbol
            .entry(notice.symbol.as_str())
            .or_default()
            .push(notice);
    }
    let mut events: BTreeMap<String, Vec<EarningsEvent>> = BTreeMap::new();
    for (symbol, rows) in &by_symbol {
        // A correction replaces the notice filed on the day it corrects.
        let corrected: BTreeSet<NaiveDate> = rows.iter().filter_map(|row| row.corrects).collect();
        let mut kept: BTreeMap<NaiveDate, &IrRow> = BTreeMap::new();
        for row in rows {
            if row.corrects.is_none() && corrected.contains(&row.filed) {
                continue;
            }
            if (today - row.day).num_days() > KR_PAST_DAYS {
                continue;
            }
            let newer = kept
                .get(&row.day)
                .is_none_or(|held| held.rcept_no < row.rcept_no);
            if newer {
                kept.insert(row.day, row);
            }
        }
        let list = events.entry((*symbol).to_owned()).or_default();
        for row in kept.values() {
            list.push(EarningsEvent {
                date: row.day,
                hour: EarningsHour::of_kst_time(row.time.as_deref()),
                source: EarningsSource::DartIr,
                estimated: false,
                fiscal: None,
                eps_estimate: None,
                revenue_estimate: None,
                detail: row.purpose.clone(),
            });
        }
    }
    for (symbol, row) in periodic.into_iter().flatten() {
        if row["overdue"].as_bool().unwrap_or(false) {
            continue;
        }
        let Some(date) = row["date"]
            .as_str()
            .and_then(|text| NaiveDate::parse_from_str(text, "%Y-%m-%d").ok())
            .filter(|date| *date >= today)
        else {
            continue;
        };
        let source = if row["basis"].as_str() == Some("pattern") {
            EarningsSource::KrPeriodicPattern
        } else {
            EarningsSource::KrPeriodicDeadline
        };
        events
            .entry(symbol.clone())
            .or_default()
            .push(EarningsEvent {
                date,
                hour: EarningsHour::Unknown,
                source,
                estimated: true,
                fiscal: row["period_end"].as_str().map(str::to_owned),
                eps_estimate: None,
                revenue_estimate: None,
                detail: row["report"].as_str().map(|report| {
                    format!(
                        "{report} 제출 {} (기한 {}) — 추정, 실적 반응일 아님",
                        if source == EarningsSource::KrPeriodicPattern {
                            "예상일"
                        } else {
                            "법정 기한"
                        },
                        row["deadline"].as_str().unwrap_or("?")
                    )
                }),
            });
    }
    events
        .into_iter()
        .filter(|(_, list)| !list.is_empty())
        .map(|(symbol, mut list)| {
            list.sort_by(|a, b| a.date.cmp(&b.date).then(a.estimated.cmp(&b.estimated)));
            (
                symbol.clone(),
                InstrumentEarnings {
                    symbol,
                    read_day: today,
                    read_at_ns: now_ns,
                    events: list,
                    revisions: Vec::new(),
                    reported: Vec::new(),
                    reported_at_ns: None,
                },
            )
        })
        .collect()
}

/// The KR IR notices of the results committed for `years` below the canonical lake (`None` = no
/// partition committed).
fn ir_rows(canonical: &Path, years: &[i32]) -> Result<Option<Vec<IrRow>>, String> {
    use arrow::array::{Array, Int64Array, StringArray};
    let day = |text: &str, format: &str| NaiveDate::parse_from_str(text.trim(), format).ok();
    let mut out = Vec::new();
    let mut any = false;
    for year in years {
        let partition = format!("market=KR/source=dart_ir/period={year:04}");
        let batches = match stock_analysis::ingest::read_committed(canonical, "events", &partition)
        {
            Ok(Some((_, batches))) => batches,
            Ok(None) => continue,
            Err(error) => return Err(format!("{partition}: {error}")),
        };
        any = true;
        for batch in &batches {
            let text = |name: &str| {
                batch
                    .column_by_name(name)
                    .and_then(|column| column.as_any().downcast_ref::<StringArray>())
                    .ok_or_else(|| format!("{partition}: no text column {name}"))
            };
            let payloads = text("payload_json")?;
            let quality = text("quality")?;
            let available = batch
                .column_by_name("available_at_ns")
                .and_then(|column| column.as_any().downcast_ref::<Int64Array>())
                .ok_or_else(|| format!("{partition}: no available_at_ns"))?;
            for i in 0..batch.num_rows() {
                if quality.value(i) != "HEALTHY" || available.is_null(i) {
                    continue;
                }
                let Ok(payload) = serde_json::from_str::<Value>(payloads.value(i)) else {
                    continue;
                };
                if !payload["earnings"].as_bool().unwrap_or(false) {
                    continue;
                }
                let field = |name: &str| payload[name].as_str().unwrap_or("").trim().to_owned();
                let (Some(filed), Some(ir_day)) = (
                    day(&field("rcept_dt"), "%Y%m%d"),
                    day(&field("ir_day"), "%Y-%m-%d"),
                ) else {
                    continue;
                };
                let symbol = field("stock_code");
                if symbol.is_empty() {
                    continue;
                }
                out.push(IrRow {
                    symbol,
                    rcept_no: field("rcept_no"),
                    filed,
                    day: ir_day,
                    time: payload["ir_time"].as_str().map(str::to_owned),
                    purpose: payload["purpose"].as_str().map(str::to_owned),
                    corrects: payload["corrects"]
                        .as_str()
                        .and_then(|text| day(text, "%Y-%m-%d")),
                    available_at_ns: available.value(i),
                });
            }
        }
    }
    Ok(any.then_some(out))
}

/// A source's state.
fn state(source: &str, read: &Result<Option<i64>, String>, missing: &str) -> SourceState {
    match read {
        Ok(Some(as_of_ns)) => SourceState {
            source: source.to_owned(),
            status: "OK".to_owned(),
            as_of_ns: Some(*as_of_ns),
            detail: None,
        },
        Ok(None) => SourceState {
            source: source.to_owned(),
            status: "MISSING".to_owned(),
            as_of_ns: None,
            detail: Some(missing.to_owned()),
        },
        Err(error) => SourceState {
            source: source.to_owned(),
            status: "UNREADABLE".to_owned(),
            as_of_ns: None,
            detail: Some(error.chars().take(300).collect()),
        },
    }
}

/// The stored file of `market`, when it is this schema's.
fn stored(path: &Path) -> Option<EarningsFile> {
    let text = std::fs::read_to_string(path).ok()?;
    EarningsFile::parse(&text).ok()
}

/// Writes `file` whole (a temporary file beside it, then a rename).
fn write(path: &Path, file: &EarningsFile) -> Result<(), String> {
    let text = serde_json::to_string(file).map_err(|error| error.to_string())?;
    stock_broker_view::ledger::write_atomic(path, text.as_bytes())
        .map_err(|error| error.to_string())
}

/// The US inputs: every calendar and earnings bucket's generation.
fn us_inputs(analysis: &Path) -> Result<BTreeMap<String, String>, String> {
    let mut inputs = BTreeMap::new();
    for kind in ["calendar", "earnings"] {
        let mut generations = Vec::new();
        for bucket in 0..buckets_of(kind) {
            let held = generation(analysis, CACHE_SPEC.dataset, &cache_partition(kind, bucket))?;
            generations.push(held.map_or_else(|| "-".to_owned(), |g| g.to_string()));
        }
        inputs.insert(kind.to_owned(), generations.join(","));
    }
    Ok(inputs)
}

/// The US file at `now` (module doc).
fn us_file(analysis: &Path, now_ns: i64, inputs: BTreeMap<String, String>) -> EarningsFile {
    let calendar = cache_rows(analysis, "calendar");
    let earnings = cache_rows(analysis, "earnings");
    let newest = |rows: &Result<Option<Vec<CacheRow>>, String>| -> Result<Option<i64>, String> {
        match rows {
            Ok(Some(rows)) => Ok(Some(
                rows.iter().map(|row| row.written_at_ns).max().unwrap_or(0),
            )),
            Ok(None) => Ok(None),
            Err(error) => Err(error.clone()),
        }
    };
    let sources = vec![
        state(
            EarningsSource::FinnhubCalendar.code(),
            &newest(&calendar),
            "provider_cache source=finnhub/kind=calendar 에 커밋된 읽기 없음 (finnhub-pass)",
        ),
        state(
            "FINNHUB_EARNINGS",
            &newest(&earnings),
            "provider_cache source=finnhub/kind=earnings 에 커밋된 읽기 없음 (finnhub-earnings)",
        ),
    ];
    let empty = Vec::new();
    let calendar_rows = calendar
        .as_ref()
        .ok()
        .and_then(Option::as_ref)
        .unwrap_or(&empty);
    let earnings_rows = earnings
        .as_ref()
        .ok()
        .and_then(Option::as_ref)
        .unwrap_or(&empty);
    EarningsFile {
        schema: SCHEMA.to_owned(),
        market: "US".to_owned(),
        produced_at_ns: now_ns,
        stale_after_days: US_STALE_AFTER_DAYS,
        sources,
        instruments: us_instruments(calendar_rows, earnings_rows),
        inputs,
    }
}

/// The KR inputs: the IR partitions' generations, the periodic calendar's run, the KST day.
fn kr_inputs(
    canonical: &Path,
    state_dir: &Path,
    years: &[i32],
    kst: &str,
) -> Result<BTreeMap<String, String>, String> {
    let mut inputs = BTreeMap::new();
    for year in years {
        let partition = format!("market=KR/source=dart_ir/period={year:04}");
        let dir = stock_lake::layout::partition_dir(canonical, "events", &partition)
            .map_err(|error| format!("{partition}: {error}"))?;
        let generation = stock_lake::layout::read_current(&dir)
            .map_err(|error| format!("{partition} CURRENT: {error}"))?;
        inputs.insert(
            format!("dart_ir_{year}"),
            generation.map_or_else(|| "-".to_owned(), |g| g.to_string()),
        );
    }
    let periodic = std::fs::read(state_dir.join(super::kr_earnings::KR_EARNINGS_CALENDAR_FILE))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .and_then(|value| value["generated_at_utc"].as_str().map(str::to_owned))
        .unwrap_or_else(|| "-".to_owned());
    inputs.insert("kr_earnings_calendar".to_owned(), periodic);
    inputs.insert("kst_date".to_owned(), kst.to_owned());
    Ok(inputs)
}

/// The KR file at `now` (module doc).
fn kr_file(
    canonical: &Path,
    state_dir: &Path,
    years: &[i32],
    (today, now_ns): (NaiveDate, i64),
    inputs: BTreeMap<String, String>,
) -> EarningsFile {
    let notices = ir_rows(canonical, years);
    let periodic_path = state_dir.join(super::kr_earnings::KR_EARNINGS_CALENDAR_FILE);
    let periodic: Result<Option<Value>, String> = match std::fs::read(&periodic_path) {
        Ok(bytes) => serde_json::from_slice::<Value>(&bytes)
            .map(Some)
            .map_err(|error| format!("{}: {error}", periodic_path.display())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("{}: {error}", periodic_path.display())),
    };
    let notices_state = match &notices {
        Ok(Some(rows)) => Ok(Some(
            rows.iter()
                .map(|row| row.available_at_ns)
                .max()
                .unwrap_or(now_ns),
        )),
        Ok(None) => Ok(None),
        Err(error) => Err(error.clone()),
    };
    let periodic_state = match &periodic {
        Ok(Some(_)) => Ok(Some(now_ns)),
        Ok(None) => Ok(None),
        Err(error) => Err(error.clone()),
    };
    let sources = vec![
        state(
            EarningsSource::DartIr.code(),
            &notices_state,
            "events.v1 market=KR/source=dart_ir 에 커밋된 IR 공시 없음 (ir-notices)",
        ),
        state(
            "KR_PERIODIC_CALENDAR",
            &periodic_state,
            "kr_earnings_calendar.json 없음 (desk-collect kr_earnings)",
        ),
    ];
    let empty = Vec::new();
    let rows = notices
        .as_ref()
        .ok()
        .and_then(Option::as_ref)
        .unwrap_or(&empty);
    let by_symbol = periodic
        .as_ref()
        .ok()
        .and_then(Option::as_ref)
        .and_then(|value| value["by_symbol"].as_object());
    EarningsFile {
        schema: SCHEMA.to_owned(),
        market: "KR".to_owned(),
        produced_at_ns: now_ns,
        stale_after_days: KR_STALE_AFTER_DAYS,
        sources,
        instruments: kr_instruments(rows, by_symbol, today, now_ns),
        inputs,
    }
}

/// The canonical lake beside the analysis lake (`data/lake/analysis` → `data/lake/canonical`).
fn canonical_of(analysis: &Path) -> PathBuf {
    analysis
        .parent()
        .map_or_else(|| PathBuf::from("canonical"), |lake| lake.join("canonical"))
}

/// The `earnings_events` axis (module doc).
///
/// # Errors
///
/// `--analysis-root` not given, an input's generation unreadable, or a file not written.
pub fn earnings_events<H, A>(
    ctx: &DeskContext<H, A>,
    now: DateTime<Utc>,
) -> Result<AxisOutcome, String> {
    if ctx.analysis_root.as_os_str().is_empty() {
        return Err(
            "NotConfigured: --analysis-root not given (the provider cache the earnings read)"
                .into(),
        );
    }
    let analysis = ctx.analysis_root.as_path();
    let canonical = canonical_of(analysis);
    let now_ns = now
        .timestamp_nanos_opt()
        .ok_or_else(|| "ValueError: the run instant is out of range".to_owned())?;
    let kst = kst_date(now.timestamp_micros()).unwrap_or_default();
    let today = NaiveDate::parse_from_str(&kst, "%Y-%m-%d").unwrap_or_else(|_| now.date_naive());
    let years = {
        use chrono::Datelike;
        vec![today.year() - 1, today.year()]
    };
    let mut written = 0_i64;
    let mut partial = false;
    // US.
    let mut us_in = us_inputs(analysis)?;
    us_in.insert("utc_date".to_owned(), now.date_naive().to_string());
    let us_path = file_path(&ctx.state_dir, "US");
    let us = match stored(&us_path) {
        Some(held) if held.inputs == us_in => held,
        _ => {
            let made = us_file(analysis, now_ns, us_in);
            write(&us_path, &made)?;
            made
        }
    };
    partial |= us.source_problem().is_some();
    written += i64::try_from(us.instruments.len()).unwrap_or(i64::MAX);
    // KR.
    let kr_in = kr_inputs(&canonical, &ctx.state_dir, &years, &kst)?;
    let kr_path = file_path(&ctx.state_dir, "KR");
    let kr = match stored(&kr_path) {
        Some(held) if held.inputs == kr_in => held,
        _ => {
            let made = kr_file(&canonical, &ctx.state_dir, &years, (today, now_ns), kr_in);
            write(&kr_path, &made)?;
            made
        }
    };
    partial |= kr.source_problem().is_some();
    written += i64::try_from(kr.instruments.len()).unwrap_or(i64::MAX);
    Ok(AxisOutcome::new(
        if partial { "PARTIAL" } else { "OK" },
        Some(written),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cache(key: &str, record: &str, at: i64) -> CacheRow {
        CacheRow {
            source: "finnhub".into(),
            kind: key.split('_').next().unwrap_or("").into(),
            cache_key: key.into(),
            record: record.into(),
            record_sha256: String::new(),
            record_bytes: 0,
            source_path: "producer:test".into(),
            source_mtime_ns: None,
            written_at_ns: at,
        }
    }

    fn d(text: &str) -> NaiveDate {
        NaiveDate::parse_from_str(text, "%Y-%m-%d").expect("date")
    }

    /// SHOP as stored on 10-26 … 11-02: the next event 11-03 before the open with its consensus
    /// each read, and four reported quarters.
    #[test]
    fn us_reads_the_latest_calendar_its_revision_and_four_quarters() {
        let read = |eps: f64| {
            format!(
                r#"{{"request":{{"symbol":"SHOP"}},"payload":{{"earningsCalendar":[{{"date":"2027-02-09","epsEstimate":0.66,"hour":"amc","quarter":4,"year":2026,"revenueEstimate":4853101197}},{{"date":"2026-11-03","epsEstimate":{eps},"hour":"bmo","quarter":3,"year":2026,"revenueEstimate":3821663845}}]}}}}"#
            )
        };
        let calendar = vec![
            cache("calendar_SHOP_20261026", &read(0.47), 1),
            cache("calendar_SHOP_20261102", &read(0.4684), 2),
        ];
        let earnings = vec![cache(
            "earnings_SHOP_20261102",
            r#"{"payload":[{"actual":0.34,"estimate":0.3423,"period":"2025-09-30","surprisePercent":-0.6719},{"actual":0.42,"estimate":0.4099,"period":"2026-06-30","surprisePercent":2.464},{"actual":0.36,"estimate":0.3372,"period":"2026-03-31","surprisePercent":6.7616},{"actual":0.48,"estimate":0.5165,"period":"2025-12-31","surprisePercent":-7.0668},{"actual":0.1,"estimate":0.1,"period":"2025-06-30","surprisePercent":0.0}],"request":{"symbol":"SHOP"}}"#,
            3,
        )];
        let rows = us_instruments(&calendar, &earnings);
        let shop = &rows["SHOP"];
        assert_eq!(shop.read_day, d("2026-11-02"));
        assert_eq!(shop.events.len(), 2);
        assert_eq!(shop.events[0].date, d("2026-11-03"));
        assert_eq!(shop.events[0].hour, EarningsHour::Bmo);
        assert_eq!(shop.events[0].eps_estimate, Some(0.4684));
        assert_eq!(shop.events[0].fiscal.as_deref(), Some("2026Q3"));
        let revisions: Vec<Option<f64>> = shop.revisions.iter().map(|r| r.eps_estimate).collect();
        assert_eq!(revisions, vec![Some(0.47), Some(0.4684)]);
        assert_eq!(shop.reported.len(), 4);
        assert_eq!(shop.reported[0].period, "2026-06-30");
        assert_eq!(shop.reported_at_ns, Some(3));
    }

    /// KR: an IR notice of the results with a stated day and time is the event (not estimated); a
    /// corrected notice's old day goes; the periodic deadline stays, estimated.
    #[test]
    fn kr_reads_the_ir_notice_day_first_and_marks_the_periodic_day_estimated() {
        let notice =
            |no: &str, filed: &str, day: &str, time: Option<&str>, corrects: Option<&str>| IrRow {
                symbol: "005930".into(),
                rcept_no: no.into(),
                filed: d(filed),
                day: d(day),
                time: time.map(str::to_owned),
                purpose: Some("2026년 3분기 경영실적 발표".into()),
                corrects: corrects.map(d),
                available_at_ns: 1,
            };
        let notices = vec![
            notice(
                "20261020000001",
                "2026-10-20",
                "2026-11-05",
                Some("16:00"),
                None,
            ),
            notice(
                "20261027000002",
                "2026-10-27",
                "2026-11-04",
                Some("10:00"),
                Some("2026-10-20"),
            ),
        ];
        let periodic: serde_json::Map<String, Value> = serde_json::from_str(
            r#"{"005930":{"basis":"statutory","date":"2026-11-14","deadline":"2026-11-14","estimated":true,"overdue":false,"period_end":"2026-09-30","report":"분기보고서 (3분기)","symbol":"005930"}}"#,
        )
        .expect("json");
        let rows = kr_instruments(&notices, Some(&periodic), d("2026-11-03"), 9);
        let events = &rows["005930"].events;
        assert_eq!(events.len(), 2, "{events:?}");
        assert_eq!(events[0].date, d("2026-11-04"));
        assert_eq!(events[0].hour, EarningsHour::During);
        assert_eq!(events[0].source, EarningsSource::DartIr);
        assert!(!events[0].estimated);
        assert_eq!(events[1].source, EarningsSource::KrPeriodicDeadline);
        assert!(events[1].estimated);
    }

    /// The axis itself (the production path): without `--analysis-root` it fails by name; with
    /// empty lakes it writes both files under `state/earnings_events/` (the directory made) with
    /// their sources `MISSING` — the outcome `PARTIAL`, never an empty OK — and a second run on the
    /// same inputs does not rewrite them.
    #[test]
    fn the_axis_writes_both_files_once_per_inputs() {
        use super::super::testing::{FakeHttp, ScriptedKis, context_in};
        let root = super::super::testing::scratch_dir("earnings-events-axis");
        let analysis = root.join("lake").join("analysis");
        std::fs::create_dir_all(&analysis).expect("analysis");
        let state = root.join("state");
        std::fs::create_dir_all(&state).expect("state");
        let mut ctx = context_in(
            FakeHttp::default(),
            Err::<ScriptedKis, _>("no KIS".into()),
            (state.clone(), root.join("observe")),
            "2026-11-03T12:00:00Z",
        );
        let now = ctx.now();
        assert!(
            earnings_events(&ctx, now)
                .expect_err("not configured")
                .starts_with("NotConfigured: ")
        );
        ctx.analysis_root = analysis;
        let first = earnings_events(&ctx, now).expect("written");
        assert_eq!(first.status, "PARTIAL");
        let us_path = file_path(&state, "US");
        let kr_path = file_path(&state, "KR");
        let us = EarningsFile::parse(&std::fs::read_to_string(&us_path).expect("US file"))
            .expect("parses");
        let kr = EarningsFile::parse(&std::fs::read_to_string(&kr_path).expect("KR file"))
            .expect("parses");
        assert_eq!((us.market.as_str(), kr.market.as_str()), ("US", "KR"));
        assert!(us.source_problem().is_some() && kr.source_problem().is_some());
        let before = (
            std::fs::read(&us_path).expect("US"),
            std::fs::read(&kr_path).expect("KR"),
        );
        let second = earnings_events(&ctx, now).expect("kept");
        assert_eq!(second, first);
        assert_eq!(
            (
                std::fs::read(&us_path).expect("US"),
                std::fs::read(&kr_path).expect("KR")
            ),
            before,
            "same inputs: not rewritten"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// No source committed: the file is written with the sources' states — a reader says why a
    /// name has no event, never "no earnings".
    #[test]
    fn a_missing_source_is_written_as_missing_not_as_empty_ok() {
        let dir = super::super::testing::scratch_dir("earnings-events");
        let analysis = dir.join("lake").join("analysis");
        std::fs::create_dir_all(&analysis).expect("dir");
        let file = us_file(&analysis, 5, BTreeMap::new());
        assert!(file.instruments.is_empty());
        let problem = file.source_problem().expect("a source problem");
        assert!(
            problem.contains("MISSING") || problem.contains("UNREADABLE"),
            "{problem}"
        );
        let read = stock_strategy::playbook::earnings::ahead(
            Some(&file),
            "SHOP",
            d("2026-11-02"),
            d("2026-11-02"),
            2,
            &|_| true,
        );
        assert!(
            matches!(&read, stock_strategy::playbook::earnings::EarningsAhead::Unknown { cause, .. } if cause.starts_with("EARNINGS_SOURCE_NOT_READ")),
            "{read:?}"
        );
        let kr = kr_file(
            &dir.join("lake").join("canonical"),
            &dir,
            &[2026],
            (d("2026-11-03"), 5),
            BTreeMap::new(),
        );
        assert!(kr.source_problem().is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
