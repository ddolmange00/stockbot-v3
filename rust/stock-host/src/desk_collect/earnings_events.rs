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
//! * **KR 잠정실적** (OVERHAUL-1103 O-17b) — the `영업(잠정)실적(공정공시)` and
//!   `연결재무제표기준영업(잠정)실적(공정공시)` originals in the analysis lake's `dart_filings`
//!   ([`preliminary_receipts`]; corrections and subsidiaries' rows left out, the lead's 11-03
//!   rule): a receipt of the last [`KR_PAST_DAYS`] is the event itself (`DART_PRELIMINARY`, the
//!   day only — the hour `UNKNOWN`, two sessions); otherwise the issuer's own pattern
//!   ([`preliminary_pattern`]): the past quarters' receipt days after the quarter's end (a fourth
//!   quarter against the fourth quarters when there are any) → the median day this quarter, the
//!   span of the past ones beside it, **estimated** and a reaction proxy (the window reads it)
//!   while at least two quarters back it and the span has not passed. An IR notice of the results
//!   in that span wins (the pattern day is then left out).
//! * **Past reactions** (O-17b, [`stock_strategy::playbook::earnings::PastReaction`]) — the US
//!   8-K Item 2.02 filings of the last [`REACTION_DAYS`] (`sec_filings`, the filer's tickers by its
//!   latest `sec_filers` read, `-` spelt `.` as the bars do; the acceptance's New York time places
//!   the hour), the KR 잠정실적 receipts; each on the back-adjusted daily view of the canonical
//!   lake (`daily_view::read_daily_lanes` + `view_series`, the names of the file only), the
//!   reaction in ATR14 ([`stock_strategy::playbook::earnings::reaction_gap`]); the 20-session move
//!   to the last bar beside it. Their sources' states are `reaction_sources` (a name's date never
//!   reads as unknown because its bars did not read).
//! * **Honest states** — a source with nothing committed, or unreadable, is named in `sources`
//!   (`MISSING` · `UNREADABLE`, why); the file is still written, so a reader sees why a name has
//!   no event rather than "no earnings". The axis' outcome is `PARTIAL` then.
//! * **When** — made again only when an input moved: the provider-cache buckets' and the IR
//!   partitions' committed generations, the periodic calendar's run, the KST date (the file's
//!   `inputs`). The cadence is the desk collector's (5 min); a day's Finnhub pass commits once.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use chrono::{DateTime, Datelike, NaiveDate, Timelike, Utc};
use serde_json::Value;
use stock_analysis::docstore;
use stock_analysis::provider_cache::{CACHE_SPEC, CacheRow, buckets_of};
use stock_domain::market::MarketId;
use stock_strategy::playbook::earnings::{
    EarningsEvent, EarningsFile, EarningsHour, EarningsSource, EstimateRead, InstrumentEarnings,
    PastReaction, REACTION_LOOKBACK, ReportedQuarter, SCHEMA, SeasonPeer, SectorSeasons,
    SourceState, file_path, reaction_gap, reaction_guard, us_filing_hour,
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
/// The past reactions' span back from today, calendar days (four quarters and the ATR's sessions).
pub const REACTION_DAYS: i64 = 430;
/// A 잠정실적 receipt more than this many days after a quarter's end is not that quarter's.
pub const PRELIMINARY_MAX_OFFSET: i64 = 75;
/// The past quarters a 잠정실적 pattern needs to stand for the reaction day.
pub const PRELIMINARY_MIN_SAMPLES: usize = 2;
/// Past reactions kept per name (the measured ones and the unmeasured among them).
const REACTIONS_KEPT: usize = 8;

/// Each listed symbol's 잠정실적 receipt days and the newest listing instant (`None` = no month
/// committed).
type Receipts = Option<(BTreeMap<String, Vec<NaiveDate>>, i64)>;

/// Each ticker's past earnings filings and the newest instant (`None` = nothing committed).
type PastEvents = Option<(BTreeMap<String, Vec<PastEvent>>, i64)>;

/// Whether a DART title is a 잠정실적 original (the lead's 11-03 rule: blanks removed, exactly
/// `영업(잠정)실적(공정공시)` or its `연결재무제표기준` form — a correction or a subsidiary's row is not).
#[must_use]
pub fn is_preliminary_original(title: &str) -> bool {
    let key: String = title.chars().filter(|c| !c.is_whitespace()).collect();
    key == "영업(잠정)실적(공정공시)" || key == "연결재무제표기준영업(잠정)실적(공정공시)"
}

/// Every listed symbol's 잠정실적 receipt days in `months` of the analysis lake's `dart_filings`,
/// ascending and once a day, with the newest listing instant (`None` = no month committed).
fn preliminary_receipts(analysis: &Path, months: &[String]) -> Result<Receipts, String> {
    let mut out: BTreeMap<String, BTreeSet<NaiveDate>> = BTreeMap::new();
    let mut any = false;
    let mut newest = 0_i64;
    for month in months {
        let (held, rows) = stock_analysis::dart_filings::read_month_held(analysis, month)
            .map_err(|error| format!("dart_filings {month}: {error}"))?;
        any |= held.is_some();
        for row in rows {
            if row.is_read() {
                continue;
            }
            let (Some(symbol), Some(title), Some(day)) = (
                row.stock_code.as_deref(),
                row.report_nm.as_deref(),
                stock_analysis::time::date_of(row.rcept_dt),
            ) else {
                continue;
            };
            if !is_preliminary_original(title) {
                continue;
            }
            newest = newest.max(row.available_at_ns);
            out.entry(symbol.to_owned()).or_default().insert(day);
        }
    }
    Ok(any.then(|| {
        (
            out.into_iter()
                .map(|(symbol, days)| (symbol, days.into_iter().collect()))
                .collect(),
            newest,
        )
    }))
}

/// The last calendar quarter's end strictly before `day`.
#[must_use]
pub fn quarter_end_before(day: NaiveDate) -> NaiveDate {
    let start_month = (day.month0() / 3) * 3 + 1;
    NaiveDate::from_ymd_opt(day.year(), start_month, 1)
        .and_then(|start| start.pred_opt())
        .unwrap_or(day)
}

/// The quarter's end three months after the quarter's end `end`.
fn next_quarter_end(end: NaiveDate) -> NaiveDate {
    quarter_end_before(
        end.checked_add_months(chrono::Months::new(4))
            .unwrap_or(end)
            .with_day(1)
            .unwrap_or(end),
    )
}

/// The issuer's 잠정실적 pattern (module doc): from its `receipts` (ascending) as of `today`, the
/// estimated event of the quarter not reported yet — `None` without a past quarter to pattern on.
#[must_use]
pub fn preliminary_pattern(receipts: &[NaiveDate], today: NaiveDate) -> Option<EarningsEvent> {
    // Each past quarter's first receipt, as days after its end.
    let mut offsets: BTreeMap<NaiveDate, i64> = BTreeMap::new();
    for day in receipts.iter().filter(|day| **day <= today) {
        let end = quarter_end_before(*day);
        let offset = (*day - end).num_days();
        if (1..=PRELIMINARY_MAX_OFFSET).contains(&offset) {
            offsets.entry(end).or_insert(offset);
        }
    }
    let latest = quarter_end_before(today.succ_opt()?);
    let target = if offsets.contains_key(&latest) {
        next_quarter_end(latest)
    } else {
        latest
    };
    let fourth = |end: &NaiveDate| end.month() == 12;
    let same: Vec<i64> = offsets
        .iter()
        .filter(|(end, _)| **end != target && fourth(end) == fourth(&target))
        .map(|(_, offset)| *offset)
        .collect();
    let mut samples = if same.is_empty() {
        offsets
            .iter()
            .filter(|(end, _)| **end != target)
            .map(|(_, offset)| *offset)
            .collect()
    } else {
        same
    };
    if samples.is_empty() {
        return None;
    }
    samples.sort_unstable();
    let median = samples[(samples.len() - 1) / 2];
    let (low, high) = (samples[0], samples[samples.len() - 1]);
    let at = |days: i64| target.checked_add_signed(chrono::Duration::days(days));
    let (mut date, from, to) = (at(median)?, at(low)?, at(high)?);
    let proxy = samples.len() >= PRELIMINARY_MIN_SAMPLES && today <= to;
    if proxy && date < today {
        // Still inside the issuer's span and not filed: it can come any session now.
        date = today;
    }
    let quarter = target.month() / 3;
    Some(EarningsEvent {
        date,
        hour: EarningsHour::Unknown,
        source: EarningsSource::KrPreliminaryPattern,
        estimated: true,
        reaction_proxy: proxy,
        window_from: Some(from),
        window_to: Some(to),
        fiscal: Some(format!("{}Q{quarter}", target.year())),
        eps_estimate: None,
        revenue_estimate: None,
        detail: Some(format!(
            "잠정실적 패턴 추정 — 지난 {}분기 분기말 뒤 {low}~{high}일(중앙 {median}일) 접수 → {from}~{to}{}",
            samples.len(),
            if proxy {
                " (반응일 추정, 접수 당일·다음 세션)"
            } else if today > to {
                " (패턴 기간 지남 · 아직 접수 없음 — 반응일로 읽지 않음)"
            } else {
                " (지난 분기 하나뿐 — 반응일로 읽지 않음)"
            }
        )),
    })
}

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
        reaction_proxy: false,
        window_from: None,
        window_to: None,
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
                reactions: Vec::new(),
                reactions_blank: None,
                change_20d: None,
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

/// The KR instruments (module doc) from the results' IR notices, the 잠정실적 `receipts` (each
/// symbol's days, ascending) and the periodic calendar's `by_symbol` (`kr_earnings_calendar.v2`),
/// as of `today` (KST) and the production `now_ns`.
#[must_use]
pub fn kr_instruments(
    notices: &[IrRow],
    receipts: &BTreeMap<String, Vec<NaiveDate>>,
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
                reaction_proxy: false,
                window_from: None,
                window_to: None,
                fiscal: None,
                eps_estimate: None,
                revenue_estimate: None,
                detail: row.purpose.clone(),
            });
        }
    }
    // OVERHAUL-1103 O-17b: the 잠정실적 receipts of the last days are the events themselves; else
    // the issuer's pattern, unless an IR notice of the results falls in its span.
    for (symbol, days) in receipts {
        let list = events.entry(symbol.clone()).or_default();
        for day in days
            .iter()
            .filter(|day| **day <= today && (today - **day).num_days() <= KR_PAST_DAYS)
        {
            list.push(EarningsEvent {
                date: *day,
                hour: EarningsHour::Unknown,
                source: EarningsSource::DartPreliminary,
                estimated: false,
                reaction_proxy: false,
                window_from: None,
                window_to: None,
                fiscal: None,
                eps_estimate: None,
                revenue_estimate: None,
                detail: Some(
                    "영업(잠정)실적(공정공시) 접수 — 접수일만 있음(공시에 발표 시각 없음)"
                        .to_owned(),
                ),
            });
        }
        if let Some(pattern) = preliminary_pattern(days, today) {
            let span_end = pattern
                .window_to
                .unwrap_or(pattern.date)
                .checked_add_signed(chrono::Duration::days(14))
                .unwrap_or(pattern.date);
            let quarter_end = pattern.window_from.map_or(pattern.date, quarter_end_before);
            let announced = list.iter().any(|event| {
                event.source == EarningsSource::DartIr
                    && event.date > quarter_end
                    && event.date <= span_end
            });
            if !announced {
                list.push(pattern);
            }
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
                reaction_proxy: false,
                window_from: None,
                window_to: None,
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
                    reactions: Vec::new(),
                    reactions_blank: None,
                    change_20d: None,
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

/// A past event to measure: its filing day and hour.
pub type PastEvent = (NaiveDate, EarningsHour);

/// The US 8-K Item 2.02 filings since `start` by ticker (module doc, "Past reactions"): each
/// ticker's filing days ascending, one a day (its first acceptance), the hour by the acceptance's
/// New York time; with the newest acceptance (`None` = no bucket committed).
fn us_past_events(analysis: &Path, start: NaiveDate) -> Result<PastEvents, String> {
    use stock_analysis::sec_filings::{BUCKETS, latest_reads, read_filings_held_where};
    let filers = latest_reads(analysis).map_err(|error| format!("sec_filers: {error}"))?;
    let start_ns = start
        .and_hms_opt(0, 0, 0)
        .and_then(|at| at.and_utc().timestamp_nanos_opt())
        .unwrap_or(0);
    let tz = stock_data::calendar::market_tz(MarketId::Us);
    let mut by: BTreeMap<String, BTreeMap<NaiveDate, (i64, EarningsHour)>> = BTreeMap::new();
    let (mut any, mut newest) = (false, 0_i64);
    for bucket in 0..BUCKETS {
        let (held, rows) = read_filings_held_where(analysis, bucket, |at| at >= start_ns)
            .map_err(|error| format!("sec_filings bucket {bucket}: {error}"))?;
        any |= held.is_some();
        for row in rows {
            if !matches!(row.form.as_str(), "8-K" | "8-K/A") {
                continue;
            }
            let earnings = row
                .items
                .as_deref()
                .is_some_and(|items| items.split([',', ';']).any(|item| item.trim() == "2.02"));
            let Some(accepted) = row.accepted_at_ns.filter(|_| earnings) else {
                continue;
            };
            let local = DateTime::<Utc>::from_timestamp_nanos(accepted).with_timezone(&tz);
            let day = local.date_naive();
            let hour = us_filing_hour(local.hour() * 60 + local.minute());
            newest = newest.max(accepted);
            let Some(filer) = filers.get(&row.cik) else {
                continue;
            };
            for ticker in &filer.tickers {
                let symbol = ticker.trim().to_ascii_uppercase().replace('-', ".");
                if symbol.is_empty() {
                    continue;
                }
                let slot = by.entry(symbol).or_default();
                let earlier = slot.get(&day).is_none_or(|(held, _)| accepted < *held);
                if earlier {
                    slot.insert(day, (accepted, hour));
                }
            }
        }
    }
    Ok(any.then(|| {
        (
            by.into_iter()
                .map(|(symbol, days)| {
                    (
                        symbol,
                        days.into_iter()
                            .map(|(day, (_, hour))| (day, hour))
                            .collect(),
                    )
                })
                .collect(),
            newest,
        )
    }))
}

/// One instrument's past reactions on its view `series` (newest first, the newest
/// [`REACTION_LOOKBACK`] measured with the unmeasured among them, at most [`REACTIONS_KEPT`]) and its
/// 20-session move to the last bar (module doc, "Past reactions").
#[must_use]
pub fn reactions_on(
    series: &stock_analysis::daily_view::ViewSeries,
    events: &[PastEvent],
    market: &str,
) -> (Vec<PastReaction>, Option<(NaiveDate, f64)>) {
    let ohlc = (
        &series.open[..],
        &series.high[..],
        &series.low[..],
        &series.close[..],
    );
    let two_day = market == "KR";
    let guard = reaction_guard(market);
    let mut out = Vec::new();
    let mut measured = 0;
    for (filed, hour) in events.iter().rev() {
        if measured >= REACTION_LOOKBACK || out.len() >= REACTIONS_KEPT {
            break;
        }
        let read = reaction_gap(
            &series.days,
            ohlc,
            &series.cuts,
            *filed,
            *hour,
            two_day,
            guard,
        );
        match read {
            Ok((session, gap)) => {
                measured += 1;
                out.push(PastReaction {
                    filed: *filed,
                    hour: *hour,
                    session: Some(session),
                    gap_atr: Some((gap * 1000.0).round() / 1000.0),
                    unmeasured: None,
                });
            }
            // A filing whose reaction has not traded yet is not a past reaction.
            Err(why) if why.starts_with("REACTION_NOT_TRADED") => {}
            Err(why) => out.push(PastReaction {
                filed: *filed,
                hour: *hour,
                session: None,
                gap_atr: None,
                unmeasured: Some(why),
            }),
        }
    }
    let n = series.close.len();
    let change = (n >= 21)
        .then(|| {
            let (last, base) = (series.close[n - 1], series.close[n - 21]);
            let cut = series.days[n - 20..]
                .iter()
                .any(|day| series.cuts.contains(day));
            (!cut && base > 0.0 && last.is_finite()).then(|| {
                (
                    series.days[n - 1],
                    ((last / base - 1.0) * 1000.0).round() / 10.0,
                )
            })
        })
        .flatten();
    (out, change)
}

/// Lays the past reactions of `events` (`Err` = why they did not read; `None` = nothing committed)
/// on `file`'s instruments from the back-adjusted view of the canonical lake (`market`, the
/// names of the file only), and states both sources in `file.reaction_sources`.
fn attach_reactions(
    file: &mut EarningsFile,
    canonical: &Path,
    events: Result<PastEvents, String>,
    events_source: &str,
    (start, today, now_ns): (NaiveDate, NaiveDate, i64),
) {
    let market = if file.market == "US" {
        MarketId::Us
    } else {
        MarketId::Kr
    };
    let events_state = match &events {
        Ok(Some((_, newest))) => Ok(Some(*newest)),
        Ok(None) => Ok(None),
        Err(error) => Err(error.clone()),
    };
    file.reaction_sources.push(state(
        events_source,
        &events_state,
        "지난 실적 공시가 lake 에 커밋되지 않음",
    ));
    let Ok(Some((events, _))) = events else {
        let why = file
            .reaction_sources
            .last()
            .and_then(|state| state.detail.clone())
            .unwrap_or_default();
        for row in file.instruments.values_mut() {
            row.reactions_blank = Some(format!("{events_source} 를 읽지 못함 — {why}"));
        }
        return;
    };
    let wanted: HashSet<String> = file.instruments.keys().cloned().collect();
    let read = stock_analysis::daily_view::read_daily_lanes(
        canonical,
        market,
        start,
        today,
        &wanted,
        Some(now_ns),
    )
    .and_then(|read| stock_analysis::daily_view::view_series(canonical, market, &read, now_ns));
    let (series, refused) = match read {
        Ok(read) => {
            file.reaction_sources.push(SourceState {
                source: "D1_VIEW".to_owned(),
                status: "OK".to_owned(),
                as_of_ns: Some(now_ns),
                detail: None,
            });
            read
        }
        Err(error) => {
            let why: String = error.to_string().chars().take(300).collect();
            file.reaction_sources.push(SourceState {
                source: "D1_VIEW".to_owned(),
                status: "UNREADABLE".to_owned(),
                as_of_ns: None,
                detail: Some(why.clone()),
            });
            for row in file.instruments.values_mut() {
                row.reactions_blank = Some(format!("일봉(수정주가 보기)을 읽지 못함 — {why}"));
            }
            return;
        }
    };
    for (symbol, row) in &mut file.instruments {
        let Some(lane) = series.get(symbol) else {
            row.reactions_blank = Some(refused.get(symbol).map_or_else(
                || "일봉 없음 (canonical lake D1)".to_owned(),
                |why| format!("수정주가 보기가 이 종목을 거부 — {why}"),
            ));
            continue;
        };
        let past = events.get(symbol).map_or(&[][..], Vec::as_slice);
        let (reactions, change) = reactions_on(lane, past, &file.market);
        row.change_20d = change;
        if reactions.is_empty() {
            row.reactions_blank = Some(if past.is_empty() {
                format!("{events_source}: 지난 {REACTION_DAYS}일 안에 실적 공시 없음")
            } else {
                "지난 실적 공시의 반응 세션이 아직 없음".to_owned()
            });
        }
        row.reactions = reactions;
    }
}

/// The US industry basis of the season table.
pub const US_SECTOR_BASIS: &str = "SEC SIC 주요 그룹(앞 두 자리) — 공시 회사의 최신 sec_filers 읽기";
/// The KR industry basis of the season table (the runner's own sector).
pub const KR_SECTOR_BASIS: &str = "KIS 업종 중분류(없으면 대분류) — 러너의 업종(instrument_reference)";

/// Each US ticker's industry (O-17b): the SEC SIC major group (the code's first two digits) of
/// its filer's latest `sec_filers` read, `-` spelt `.` as the bars do.
fn us_sectors(analysis: &Path) -> Result<BTreeMap<String, String>, String> {
    let filers = stock_analysis::sec_filings::latest_reads(analysis)
        .map_err(|error| format!("sec_filers: {error}"))?;
    let mut out = BTreeMap::new();
    for filer in filers.values() {
        let Some(sic) = filer
            .sic
            .as_deref()
            .map(str::trim)
            .filter(|sic| sic.len() >= 2 && sic.chars().all(|c| c.is_ascii_digit()))
        else {
            continue;
        };
        let label = format!("SIC {}", &sic[..2]);
        for ticker in &filer.tickers {
            let symbol = ticker.trim().to_ascii_uppercase().replace('-', ".");
            if !symbol.is_empty() {
                out.insert(symbol, label.clone());
            }
        }
    }
    Ok(out)
}

/// Each KR instrument of `symbols`' industry (O-17b): the runner's own sector at `now_ns`
/// (`derive_grade::sector_of` over the analysis lake's `instrument_reference` — the KIS 업종
/// middle class, else large).
fn kr_sectors<'s>(
    analysis: &Path,
    symbols: impl Iterator<Item = &'s String>,
    now_ns: i64,
) -> Result<BTreeMap<String, String>, String> {
    let mut refs =
        crate::composition::derive_reference::ReferenceBook::from_lake(analysis.to_path_buf());
    refs.refresh(&[MarketId::Kr], now_ns)?;
    Ok(symbols
        .filter_map(|symbol| {
            crate::composition::derive_grade::sector_of(&refs, MarketId::Kr, symbol, now_ns)
                .map(|sector| (symbol.clone(), sector))
        })
        .collect())
}

/// The surprise of the report filed on `filed` (US): the newest stored quarter, when the
/// `/stock/earnings` read came after the filing and the quarter ended within 120 days before it.
fn season_surprise(row: &InstrumentEarnings, filed: NaiveDate) -> Option<f64> {
    let read_day = DateTime::<Utc>::from_timestamp_nanos(row.reported_at_ns?).date_naive();
    if read_day < filed {
        return None;
    }
    let quarter = row.reported.first()?;
    let period = NaiveDate::parse_from_str(&quarter.period, "%Y-%m-%d").ok()?;
    (period <= filed && (filed - period).num_days() <= 120)
        .then_some(quarter.surprise_pct)
        .flatten()
}

/// This season's industry table of `file` (module doc; O-17b, 정민님 11-04 "같은 업종 이번 시즌
/// 결과"): each instrument's industry from `sectors` and, by industry, the instruments whose
/// newest measured reaction was filed since the day after the last quarter's end (`today`), with
/// that reaction and (US) its surprise. A fact for the bundle and the desk — no gate reads it.
fn attach_seasons(
    file: &mut EarningsFile,
    sectors: Result<BTreeMap<String, String>, String>,
    basis: &str,
    today: NaiveDate,
) {
    let season_from = quarter_end_before(today).succ_opt().unwrap_or(today);
    let sectors = match sectors {
        Ok(sectors) => sectors,
        Err(why) => {
            file.sector_seasons = SectorSeasons {
                blank: Some(format!("업종 분류를 읽지 못함 — {}", why.chars().take(300).collect::<String>())),
                ..SectorSeasons::default()
            };
            return;
        }
    };
    let mut sector_of = BTreeMap::new();
    let mut peers: BTreeMap<String, Vec<SeasonPeer>> = BTreeMap::new();
    for (symbol, row) in &file.instruments {
        let Some(sector) = sectors.get(symbol) else {
            continue;
        };
        sector_of.insert(symbol.clone(), sector.clone());
        let Some((filed, gap)) = row
            .reactions
            .iter()
            .find_map(|reaction| Some((reaction.filed, reaction.gap_atr?)))
        else {
            continue;
        };
        if filed < season_from {
            continue;
        }
        peers.entry(sector.clone()).or_default().push(SeasonPeer {
            symbol: symbol.clone(),
            filed,
            gap_atr: gap,
            surprise_pct: season_surprise(row, filed),
        });
    }
    file.sector_seasons = SectorSeasons {
        season_from: Some(season_from),
        basis: Some(basis.to_owned()),
        sector_of,
        peers,
        blank: None,
    };
}

/// The US inputs the past reactions are made from: a file made again for its calendar keeps the
/// reactions it held while these did not move (the bars are read once a day — the `D1` months
/// are rewritten many times a session, a reaction is a quarter's).
pub const US_REACTION_INPUTS: [&str; 3] = ["sec_filings", "sec_filers", "reactions_day"];
/// The KR inputs the past reactions are made from (as [`US_REACTION_INPUTS`]).
pub const KR_REACTION_INPUTS: [&str; 2] = ["dart_filings", "reactions_day"];

/// Lays `held`'s past reactions on `file` when `keys` of both files' inputs are the same and
/// `held` read them (each instrument's own; one `held` did not have is stated so, until the next
/// day's read). Whether it did.
fn reuse_reactions(file: &mut EarningsFile, held: Option<&EarningsFile>, keys: &[&str]) -> bool {
    // A file whose reactions did not read (a source not OK) is not kept: they are read again.
    let Some(held) = held.filter(|held| {
        !held.reaction_sources.is_empty()
            && !held.sector_seasons.is_empty()
            && held
                .reaction_sources
                .iter()
                .all(|state| state.status == "OK")
            && keys
                .iter()
                .all(|key| held.inputs.get(*key) == file.inputs.get(*key))
    }) else {
        return false;
    };
    file.reaction_sources = held.reaction_sources.clone();
    file.sector_seasons = held.sector_seasons.clone();
    for (symbol, row) in &mut file.instruments {
        match held.instruments.get(symbol) {
            Some(old) => {
                row.reactions = old.reactions.clone();
                row.reactions_blank = old.reactions_blank.clone();
                row.change_20d = old.change_20d;
            }
            None => {
                row.reactions_blank = Some(
                    "지난 실적 반응은 다음 일봉 읽기(하루 한 번) 때 잼 — 직전 판에 없던 종목"
                        .to_owned(),
                );
            }
        }
    }
    true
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
    // OVERHAUL-1103 O-17b: the past reactions' filings (the 8-K list and the filers' tickers).
    for name in ["sec_filings", "sec_filers"] {
        let generations: Vec<String> = (0..stock_analysis::sec_filings::BUCKETS)
            .map(|bucket| {
                if name == "sec_filings" {
                    stock_analysis::sec_filings::filings_generation(analysis, bucket)
                } else {
                    stock_analysis::sec_filings::filers_generation(analysis, bucket)
                }
                .map_err(|error| format!("{name} {bucket}: {error}"))
                .map(|held| held.map_or_else(|| "-".to_owned(), |g| g.to_string()))
            })
            .collect::<Result<_, _>>()?;
        inputs.insert(name.to_owned(), generations.join(","));
    }
    Ok(inputs)
}

/// The start of the past reactions' span before `today`.
fn reaction_start(today: NaiveDate) -> NaiveDate {
    today
        .checked_sub_signed(chrono::Duration::days(REACTION_DAYS))
        .unwrap_or(today)
}

/// The US file at `now` (module doc).
fn us_file(
    analysis: &Path,
    canonical: &Path,
    (today, now_ns): (NaiveDate, i64),
    inputs: BTreeMap<String, String>,
    held: Option<&EarningsFile>,
) -> EarningsFile {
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
    let mut file = EarningsFile {
        schema: SCHEMA.to_owned(),
        market: "US".to_owned(),
        produced_at_ns: now_ns,
        stale_after_days: US_STALE_AFTER_DAYS,
        sources,
        instruments: us_instruments(calendar_rows, earnings_rows),
        reaction_sources: Vec::new(),
        sector_seasons: stock_strategy::playbook::earnings::SectorSeasons::default(),
        inputs,
    };
    if !reuse_reactions(&mut file, held, &US_REACTION_INPUTS) {
        let start = reaction_start(today);
        attach_reactions(
            &mut file,
            canonical,
            us_past_events(analysis, start),
            "SEC_8K_202",
            (start, today, now_ns),
        );
        attach_seasons(&mut file, us_sectors(analysis), US_SECTOR_BASIS, today);
    }
    file
}

/// The KR inputs: the IR partitions' generations, the periodic calendar's run, the KST day, the
/// 잠정실적 months' generations and the `D1` months' (O-17b).
fn kr_inputs(
    (analysis, canonical): (&Path, &Path),
    state_dir: &Path,
    years: &[i32],
    (kst, today): (&str, NaiveDate),
) -> Result<BTreeMap<String, String>, String> {
    let mut inputs = BTreeMap::new();
    let months = stock_analysis::dart_filings::months(reaction_start(today), today);
    let dart: Vec<String> = months
        .iter()
        .map(|month| {
            stock_analysis::dart_filings::month_generation(analysis, month)
                .map_err(|error| format!("dart_filings {month}: {error}"))
                .map(|held| held.map_or_else(|| "-".to_owned(), |g| g.to_string()))
        })
        .collect::<Result<_, _>>()?;
    inputs.insert("dart_filings".to_owned(), dart.join(","));
    inputs.insert("reactions_day".to_owned(), today.to_string());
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
    (analysis, canonical): (&Path, &Path),
    state_dir: &Path,
    years: &[i32],
    (today, now_ns): (NaiveDate, i64),
    (inputs, held): (BTreeMap<String, String>, Option<&EarningsFile>),
) -> EarningsFile {
    let notices = ir_rows(canonical, years);
    let start = reaction_start(today);
    let receipts = preliminary_receipts(
        analysis,
        &stock_analysis::dart_filings::months(start, today),
    );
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
        state(
            EarningsSource::DartPreliminary.code(),
            &match &receipts {
                Ok(Some((_, newest))) => Ok(Some(*newest)),
                Ok(None) => Ok(None),
                Err(error) => Err(error.clone()),
            },
            "분석 lake dart_filings 에 커밋된 달 없음 (stock-filings dart-filings) — 잠정실적 일자 · 패턴 없음",
        ),
    ];
    let no_receipts = BTreeMap::new();
    let receipt_days = receipts
        .as_ref()
        .ok()
        .and_then(Option::as_ref)
        .map_or(&no_receipts, |(days, _)| days);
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
    let mut file = EarningsFile {
        schema: SCHEMA.to_owned(),
        market: "KR".to_owned(),
        produced_at_ns: now_ns,
        stale_after_days: KR_STALE_AFTER_DAYS,
        sources,
        instruments: kr_instruments(rows, receipt_days, by_symbol, today, now_ns),
        reaction_sources: Vec::new(),
        sector_seasons: stock_strategy::playbook::earnings::SectorSeasons::default(),
        inputs,
    };
    let events: Result<PastEvents, String> = receipts.map(|held| {
        held.map(|(days, newest)| {
            (
                days.into_iter()
                    .map(|(symbol, days)| {
                        (
                            symbol,
                            days.into_iter()
                                .map(|day| (day, EarningsHour::Unknown))
                                .collect(),
                        )
                    })
                    .collect(),
                newest,
            )
        })
    });
    if !reuse_reactions(&mut file, held, &KR_REACTION_INPUTS) {
        attach_reactions(
            &mut file,
            canonical,
            events,
            EarningsSource::DartPreliminary.code(),
            (start, today, now_ns),
        );
        let sectors = kr_sectors(analysis, file.instruments.keys(), now_ns);
        attach_seasons(&mut file, sectors, KR_SECTOR_BASIS, today);
    }
    file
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
    let years = vec![today.year() - 1, today.year()];
    let mut written = 0_i64;
    let mut partial = false;
    // US.
    let mut us_in = us_inputs(analysis)?;
    us_in.insert("utc_date".to_owned(), now.date_naive().to_string());
    us_in.insert("reactions_day".to_owned(), today.to_string());
    let us_path = file_path(&ctx.state_dir, "US");
    let us = match stored(&us_path) {
        Some(held) if held.inputs == us_in => held,
        held => {
            let made = us_file(analysis, &canonical, (today, now_ns), us_in, held.as_ref());
            write(&us_path, &made)?;
            made
        }
    };
    partial |= us.source_problem().is_some();
    written += i64::try_from(us.instruments.len()).unwrap_or(i64::MAX);
    // KR.
    let kr_in = kr_inputs(
        (analysis, &canonical),
        &ctx.state_dir,
        &years,
        (&kst, today),
    )?;
    let kr_path = file_path(&ctx.state_dir, "KR");
    let kr = match stored(&kr_path) {
        Some(held) if held.inputs == kr_in => held,
        held => {
            let made = kr_file(
                (analysis, &canonical),
                &ctx.state_dir,
                &years,
                (today, now_ns),
                (kr_in, held.as_ref()),
            );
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
        let rows = kr_instruments(
            &notices,
            &BTreeMap::new(),
            Some(&periodic),
            d("2026-11-03"),
            9,
        );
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
        let canonical = dir.join("lake").join("canonical");
        let file = us_file(
            &analysis,
            &canonical,
            (d("2026-11-03"), 5),
            BTreeMap::new(),
            None,
        );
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
            (&analysis, &canonical),
            &dir,
            &[2026],
            (d("2026-11-03"), 5),
            (BTreeMap::new(), None),
        );
        // A file made again with the reaction inputs unmoved keeps its reactions.
        let mut again = kr.clone();
        let row = InstrumentEarnings {
            symbol: "005930".into(),
            read_day: d("2026-11-03"),
            read_at_ns: 5,
            events: vec![],
            revisions: vec![],
            reported: vec![],
            reported_at_ns: None,
            reactions: vec![],
            reactions_blank: None,
            change_20d: None,
        };
        let mut held = kr.clone();
        held.inputs
            .insert("reactions_day".into(), "2026-11-03".into());
        let mut kept = row.clone();
        kept.change_20d = Some((d("2026-10-31"), -2.5));
        held.instruments.insert("005930".into(), kept);
        again
            .inputs
            .insert("reactions_day".into(), "2026-11-03".into());
        again.instruments.insert("005930".into(), row.clone());
        // The empty lakes' reactions did not read: not kept.
        assert!(!reuse_reactions(
            &mut again.clone(),
            Some(&held),
            &KR_REACTION_INPUTS
        ));
        held.reaction_sources = vec![SourceState {
            source: "D1_VIEW".into(),
            status: "OK".into(),
            as_of_ns: Some(5),
            detail: None,
        }];
        held.sector_seasons.season_from = Some(d("2026-10-01"));
        again.instruments.insert(
            "000660".into(),
            InstrumentEarnings {
                symbol: "000660".into(),
                ..row.clone()
            },
        );
        assert!(reuse_reactions(
            &mut again,
            Some(&held),
            &KR_REACTION_INPUTS
        ));
        assert_eq!(
            again.instruments["005930"].change_20d,
            Some((d("2026-10-31"), -2.5))
        );
        assert!(again.instruments["000660"].reactions_blank.is_some());
        again
            .inputs
            .insert("reactions_day".into(), "2026-11-04".into());
        assert!(!reuse_reactions(
            &mut again,
            Some(&held),
            &KR_REACTION_INPUTS
        ));
        assert!(kr.source_problem().is_some());
        // The past reactions' sources are stated apart: none read is MISSING there.
        assert!(
            kr.reaction_sources
                .iter()
                .any(|state| state.source == "DART_PRELIMINARY" && state.status == "MISSING"),
            "{:?}",
            kr.reaction_sources
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The 잠정실적 originals only (the lead's rule): blanks removed; a correction and a
    /// subsidiary's row are not.
    #[test]
    fn preliminary_titles_are_the_originals_only() {
        assert!(is_preliminary_original("영업(잠정)실적(공정공시)"));
        assert!(is_preliminary_original(
            "연결재무제표기준 영업(잠정)실적(공정공시)"
        ));
        assert!(!is_preliminary_original(
            "[기재정정]연결재무제표기준영업(잠정)실적(공정공시)"
        ));
        assert!(!is_preliminary_original(
            "영업(잠정)실적(공정공시)(자회사의 주요경영사항)"
        ));
        assert_eq!(quarter_end_before(d("2026-11-04")), d("2026-09-30"));
        assert_eq!(quarter_end_before(d("2026-10-01")), d("2026-09-30"));
        assert_eq!(quarter_end_before(d("2026-01-29")), d("2025-12-31"));
    }

    /// The pattern (module doc): an issuer filing 27–29 days after Q1–Q3 ends and 36 after Q4 —
    /// on 11-04 with 2026Q3 not filed and its span (10-27 … 10-29) passed, the estimate is not a
    /// reaction proxy; on 10-20 it is (median 10-28, span beside it); once Q3 is filed the next is
    /// Q4 on its fourth quarters' offset; one past quarter is not enough; the receipt of the last
    /// days is the event itself and an IR notice in the span wins over the pattern.
    #[test]
    fn the_preliminary_pattern_is_the_issuers_own_days_after_the_quarter() {
        let receipts = vec![
            d("2025-10-28"),
            d("2026-02-05"),
            d("2026-04-27"),
            d("2026-07-29"),
        ];
        let before = preliminary_pattern(&receipts, d("2026-10-20")).expect("a pattern");
        assert_eq!(before.date, d("2026-10-28"));
        assert_eq!(
            (before.window_from, before.window_to),
            (Some(d("2026-10-27")), Some(d("2026-10-29")))
        );
        assert!(before.estimated && before.reaction_proxy);
        assert_eq!(before.source, EarningsSource::KrPreliminaryPattern);
        assert_eq!(before.fiscal.as_deref(), Some("2026Q3"));
        // Inside the span and not filed: it can come any session now.
        let inside = preliminary_pattern(&receipts, d("2026-10-29")).expect("a pattern");
        assert_eq!(inside.date, d("2026-10-29"));
        assert!(inside.reaction_proxy);
        let late = preliminary_pattern(&receipts, d("2026-11-04")).expect("a pattern");
        assert!(!late.reaction_proxy, "{late:?}");
        let mut filed = receipts.clone();
        filed.push(d("2026-10-28"));
        let next = preliminary_pattern(&filed, d("2026-11-04")).expect("a pattern");
        assert_eq!(next.fiscal.as_deref(), Some("2026Q4"));
        assert_eq!(next.date, d("2027-02-05"));
        assert!(
            !next.reaction_proxy,
            "one fourth quarter back only: {next:?}"
        );
        assert!(preliminary_pattern(&[d("2026-07-29")], d("2026-10-20")).is_some());
        assert!(
            !preliminary_pattern(&[d("2026-07-29")], d("2026-10-20"))
                .expect("one")
                .reaction_proxy
        );
        assert!(preliminary_pattern(&[], d("2026-10-20")).is_none());
        // The file's rows: the receipt of the last days, and the IR notice winning.
        let mut by = BTreeMap::new();
        by.insert("000660".to_owned(), filed.clone());
        by.insert("005930".to_owned(), receipts.clone());
        let ir = IrRow {
            symbol: "005930".into(),
            rcept_no: "20261015000001".into(),
            filed: d("2026-10-15"),
            day: d("2026-10-28"),
            time: Some("16:00".into()),
            purpose: Some("2026년 3분기 경영실적 발표".into()),
            corrects: None,
            available_at_ns: 1,
        };
        let rows = kr_instruments(&[ir], &by, None, d("2026-10-20"), 9);
        let hynix = &rows["000660"].events;
        assert!(
            hynix
                .iter()
                .all(|event| event.source != EarningsSource::DartPreliminary),
            "a receipt 10-28 is after 10-20: {hynix:?}"
        );
        let samsung = &rows["005930"].events;
        assert!(
            samsung
                .iter()
                .all(|event| event.source != EarningsSource::KrPreliminaryPattern),
            "{samsung:?}"
        );
        let rows = kr_instruments(&[], &by, None, d("2026-10-30"), 9);
        assert!(
            rows["000660"]
                .events
                .iter()
                .any(|event| event.source == EarningsSource::DartPreliminary
                    && event.date == d("2026-10-28")
                    && !event.estimated),
            "{:?}",
            rows["000660"].events
        );
    }

    /// O-17b: this season's industry table — the newest measured reaction filed since the day after
    /// the last quarter's end, by industry, with the US surprise read after the report; an earlier
    /// reporter and an unclassified name are left out; an unreadable classification is said.
    #[test]
    fn the_season_table_groups_this_seasons_reporters_by_industry() {
        let reaction = |filed: &str, gap: f64| PastReaction {
            filed: d(filed),
            hour: EarningsHour::Amc,
            session: Some(d(filed)),
            gap_atr: Some(gap),
            unmeasured: None,
        };
        let row = |symbol: &str, reactions: Vec<PastReaction>| InstrumentEarnings {
            symbol: symbol.into(),
            read_day: d("2026-11-04"),
            read_at_ns: 1,
            events: vec![],
            revisions: vec![],
            reported: vec![ReportedQuarter {
                period: "2026-09-30".into(),
                actual: Some(1.0),
                estimate: Some(0.9),
                surprise_pct: Some(11.1),
            }],
            reported_at_ns: Some(1_793_750_400_000_000_000),
            reactions,
            reactions_blank: None,
            change_20d: None,
        };
        let mut file = EarningsFile {
            schema: SCHEMA.to_owned(),
            market: "US".to_owned(),
            produced_at_ns: 5,
            stale_after_days: US_STALE_AFTER_DAYS,
            sources: vec![],
            instruments: BTreeMap::new(),
            reaction_sources: vec![],
            sector_seasons: SectorSeasons::default(),
            inputs: BTreeMap::new(),
        };
        file.instruments.insert("AMD".into(), row("AMD", vec![reaction("2026-11-03", -1.6)]));
        file.instruments.insert("NVDA".into(), row("NVDA", vec![reaction("2026-08-27", 0.5)]));
        file.instruments.insert("TSLA".into(), row("TSLA", vec![reaction("2026-10-22", 2.0)]));
        let sectors: BTreeMap<String, String> = [("AMD", "SIC 36"), ("NVDA", "SIC 36")]
            .into_iter()
            .map(|(a, b)| (a.to_owned(), b.to_owned()))
            .collect();
        attach_seasons(&mut file, Ok(sectors), US_SECTOR_BASIS, d("2026-11-04"));
        let seasons = &file.sector_seasons;
        assert_eq!(seasons.season_from, Some(d("2026-10-01")));
        assert_eq!(seasons.peers["SIC 36"].len(), 1, "{seasons:?}");
        assert_eq!(seasons.peers["SIC 36"][0].symbol, "AMD");
        assert_eq!(seasons.peers["SIC 36"][0].surprise_pct, Some(11.1));
        assert!(!seasons.sector_of.contains_key("TSLA"));
        let read = stock_strategy::playbook::earnings::sector_season(&file, "NVDA").expect("season");
        assert_eq!((read.reported, read.down), (1, 1));
        attach_seasons(&mut file, Err("lake down".into()), US_SECTOR_BASIS, d("2026-11-04"));
        assert!(
            stock_strategy::playbook::earnings::sector_season(&file, "NVDA")
                .expect_err("unread")
                .starts_with("SECTOR_SEASON_UNREAD")
        );
    }

    /// The past reactions on a view series: newest first, the newest four measured; a filing whose
    /// reaction has not traded is not one; a cut is stated unmeasured; the 20-session move.
    #[test]
    fn past_reactions_read_the_view_newest_first() {
        let start = d("2026-01-01");
        let n = 120;
        let mut series = stock_analysis::daily_view::ViewSeries::default();
        for i in 0..n {
            series
                .days
                .push(start + chrono::Duration::days(i64::try_from(i).expect("i")));
            series.open.push(100.0);
            series.high.push(101.0);
            series.low.push(99.0);
            series.close.push(100.0);
            series.volume.push(1.0);
            series.turnover.push(None);
        }
        // Reactions: day 30 −2 ATR, day 50 +1 ATR, day 70 −1.5 ATR, day 90 +0.5, day 110 −3.
        for (day, open) in [
            (30, 96.0),
            (50, 102.0),
            (70, 97.0),
            (90, 101.0),
            (110, 94.0),
        ] {
            series.open[day] = open;
        }
        series.close[n - 1] = 92.0;
        series.cuts.insert(series.days[29]);
        let events: Vec<PastEvent> = [29, 49, 69, 89, 109, 119]
            .iter()
            .map(|i| (series.days[*i], EarningsHour::Amc))
            .collect();
        let (reactions, change) = reactions_on(&series, &events, "US");
        // 119 AMC reacts after the last bar: not a past reaction.
        assert_eq!(reactions[0].filed, series.days[109]);
        let gaps: Vec<Option<f64>> = reactions.iter().map(|r| r.gap_atr).collect();
        assert_eq!(gaps, vec![Some(-3.0), Some(0.5), Some(-1.5), Some(1.0)]);
        assert_eq!(
            reactions.len(),
            4,
            "four measured: the cut one is past them"
        );
        let (day, pct) = change.expect("the move");
        assert_eq!(day, series.days[n - 1]);
        assert!((pct + 8.0).abs() < 1e-9, "{pct}");
        // Only three before the cut: the cut is stated.
        let (fewer, _) = reactions_on(&series, &events[..2], "US");
        assert!(
            fewer[1]
                .unmeasured
                .as_deref()
                .is_some_and(|why| why.starts_with("REACTION_ADJUST_CUT"))
        );
    }
}
