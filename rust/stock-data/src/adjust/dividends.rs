//! Cash-dividend events as a reader can know them (`plan/DAT.md` DAT-13): the layer-1 `DIVIDEND`
//! rows of the ledger, deduplicated within a source, compared across sources, with the KR ex-date
//! placed by the exchange calendar.
//!
//! A cash dividend does not re-base the price series (the policy is capital-adjusted only —
//! [`super::resolve`] gives it `NotApplicable`), so it has no factor; what a reader needs is the
//! **event**: on which session the price opens without the dividend, how much, and whether the
//! sources agree. [`super::resolve::resolve_actions`] is not used for it: it merges any two
//! actions within 20 days into one, places no KR dividend ex-date, and its `NotApplicable` arm
//! hides a disagreement.
//!
//! # Rules (`dividend-events.2026-10-07.1`)
//!
//! 1. **Readable** rows only: kind `DIVIDEND` and `as_of.knows(knowable, ingested_at_ns)`.
//! 2. **Key**: the instrument and its key date — KR the record date (every KR source states it;
//!    the ex-date is derived), US the ex-date (every US source states it). A row without its key
//!    date is left out and counted.
//! 3. **Within a source** the latest row wins (receipt, then revision, then row id): the
//!    depository re-publishes a schedule row when an amount is filled in, DART files a correction
//!    under a new receipt, a provider revises.
//! 4. **Across sources** each stated field must agree — cash exactly (same currency, same value
//!    after scale), ex-date and record date equal. A field one source does not state is not a
//!    disagreement. Disagreement = `Conflicted` with the field names and **no** cash or ex-date
//!    chosen (no automatic winner).
//! 5. **KR ex-date** when no source states it: settlement is T+2, so the ex-date is the session
//!    before the last session on or before the record date (a record date on a holiday — the
//!    year-end close — moves to the session before it first). A day the calendar cannot answer
//!    leaves the ex-date unknown with the reason; it is never guessed.
//!
//! Pure: the caller reads the ledger and passes the calendar's open-day verdict.

use std::collections::BTreeMap;

use chrono::{Datelike, Duration, NaiveDate};
use serde::{Deserialize, Serialize};
use stock_domain::canonical::CorporateActionKind;
use stock_domain::market::MarketId;

use crate::adjust::action::{AsOf, Cash, RawAction};

/// Identity of the rules above.
pub const DIVIDEND_RULE: &str = "dividend-events.2026-10-07.1";

/// How far back a session is looked for before the answer is "unknown" (the longest KR closure
/// run is under a week).
const MAX_CLOSED_RUN_DAYS: i64 = 14;

/// Days since 1970-01-01 of 0001-01-01 (proleptic Gregorian).
const EPOCH_FROM_CE: i32 = 719_163;

/// `Date32` → date.
pub fn date_of(day: i32) -> Option<NaiveDate> {
    NaiveDate::from_num_days_from_ce_opt(day.checked_add(EPOCH_FROM_CE)?)
}

/// Date → `Date32`.
pub fn day_of(date: NaiveDate) -> i32 {
    date.num_days_from_ce() - EPOCH_FROM_CE
}

/// Where an event's ex-date came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ExDateBasis {
    /// A source stated it.
    Stated,
    /// KR: derived from the record date on the exchange calendar (rule 5).
    RecordDateSettlement,
}

/// Whether the sources agree (rule 4).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Agreement {
    /// One source.
    SingleSource,
    /// Two or more sources, every stated field equal.
    Agreed,
    /// Sources disagree on these fields — nothing is chosen for them.
    Conflicted { fields: Vec<String> },
}

/// One dividend of one instrument.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DividendEvent {
    /// Canonical instrument id.
    pub instrument_id: String,
    /// First session the price trades without the dividend (`None` = unknown, see `blank_reason`).
    pub ex_date: Option<i32>,
    /// Where `ex_date` came from.
    pub ex_date_basis: Option<ExDateBasis>,
    /// Record date, if stated and agreed.
    pub record_date: Option<i32>,
    /// Per-share cash, if stated and agreed (`None` = not yet announced, or conflicted).
    pub cash: Option<Cash>,
    /// Source agreement.
    pub agreement: Agreement,
    /// The sources that contributed (sorted).
    pub sources: Vec<String>,
    /// The winning row of each source (sorted).
    pub rows: Vec<String>,
    /// Why `ex_date` (or `cash`) is missing.
    pub blank_reason: Option<String>,
}

/// What [`dividend_events`] read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DividendRead {
    /// The events, by instrument then key date.
    pub events: Vec<DividendEvent>,
    /// Readable `DIVIDEND` rows without their key date (rule 2).
    pub without_key_date: usize,
    /// Readable `DIVIDEND` rows superseded within their source (rule 3).
    pub superseded: usize,
}

fn cash_value(cash: &Cash) -> (String, i128, u8) {
    (cash.currency.clone(), i128::from(cash.raw), cash.scale)
}

/// Same currency and the same value whatever the scale.
fn same_cash(a: &Cash, b: &Cash) -> bool {
    let (ca, ra, sa) = cash_value(a);
    let (cb, rb, sb) = cash_value(b);
    if ca != cb {
        return false;
    }
    let scale = sa.max(sb);
    let lift = |raw: i128, from: u8| {
        10_i128
            .checked_pow(u32::from(scale - from))
            .and_then(|p| raw.checked_mul(p))
    };
    matches!((lift(ra, sa), lift(rb, sb)), (Some(x), Some(y)) if x == y)
}

/// The last open day on or before `date`, looking back at most [`MAX_CLOSED_RUN_DAYS`]; `Err`
/// names the day the calendar could not answer.
fn last_open_on_or_before(
    open: &dyn Fn(NaiveDate) -> Option<bool>,
    date: NaiveDate,
) -> Result<NaiveDate, NaiveDate> {
    for back in 0..=MAX_CLOSED_RUN_DAYS {
        let day = date - Duration::days(back);
        match open(day) {
            Some(true) => return Ok(day),
            Some(false) => {}
            None => return Err(day),
        }
    }
    Err(date - Duration::days(MAX_CLOSED_RUN_DAYS))
}

/// KR ex-date of a record date (rule 5), or why not.
pub fn kr_ex_date(
    open: &dyn Fn(NaiveDate) -> Option<bool>,
    record_date: i32,
) -> Result<i32, String> {
    let record =
        date_of(record_date).ok_or_else(|| format!("record date {record_date} out of range"))?;
    let settle = last_open_on_or_before(open, record)
        .map_err(|day| format!("the exchange calendar does not reach {day}"))?;
    let ex = last_open_on_or_before(open, settle - Duration::days(1))
        .map_err(|day| format!("the exchange calendar does not reach {day}"))?;
    Ok(day_of(ex))
}

/// The dividend events of `rows` that `as_of` can read (module doc). `open` = the market's
/// open-day verdict (`None` = the calendar does not know the date).
pub fn dividend_events(
    rows: &[RawAction],
    market: MarketId,
    as_of: &AsOf,
    open: &dyn Fn(NaiveDate) -> Option<bool>,
) -> DividendRead {
    let mut read = DividendRead::default();
    // (instrument, key date) → source → winning row.
    let mut groups: BTreeMap<(&str, i32), BTreeMap<&str, &RawAction>> = BTreeMap::new();
    for row in rows {
        if row.kind != CorporateActionKind::Dividend
            || !as_of.knows(row.knowable, row.ingested_at_ns)
        {
            continue;
        }
        let key = match market {
            MarketId::Kr => row.record_date,
            MarketId::Us => row.ex_date,
        };
        let Some(key) = key else {
            read.without_key_date += 1;
            continue;
        };
        let by_source = groups.entry((row.instrument_id.as_str(), key)).or_default();
        let order = |r: &RawAction| (r.ingested_at_ns, r.revision, r.action_row_id.clone());
        match by_source.get(row.source_id.as_str()) {
            Some(held) if order(held) >= order(row) => read.superseded += 1,
            Some(_) => {
                read.superseded += 1;
                by_source.insert(row.source_id.as_str(), row);
            }
            None => {
                by_source.insert(row.source_id.as_str(), row);
            }
        }
    }
    for ((instrument, _key), by_source) in groups {
        let winners: Vec<&RawAction> = by_source.values().copied().collect();
        let mut fields: Vec<String> = Vec::new();
        let mut agree = |name: &str, values: Vec<i32>| -> Option<i32> {
            let first = *values.first()?;
            if values.iter().all(|v| *v == first) {
                Some(first)
            } else {
                fields.push(name.to_string());
                None
            }
        };
        let stated_ex = agree(
            "ex_date",
            winners.iter().filter_map(|r| r.ex_date).collect(),
        );
        let record_date = agree(
            "record_date",
            winners.iter().filter_map(|r| r.record_date).collect(),
        );
        let cashes: Vec<&Cash> = winners.iter().filter_map(|r| r.cash.as_ref()).collect();
        let cash = match cashes.first() {
            Some(first) if cashes.iter().all(|c| same_cash(first, c)) => Some((*first).clone()),
            Some(_) => {
                fields.push("cash".to_string());
                None
            }
            None => None,
        };
        let mut blank_reason = None;
        let (ex_date, ex_date_basis) = if fields.iter().any(|f| f == "ex_date") {
            (None, None)
        } else if let Some(day) = stated_ex {
            (Some(day), Some(ExDateBasis::Stated))
        } else if market == MarketId::Kr {
            match record_date.map(|record| kr_ex_date(open, record)) {
                Some(Ok(day)) => (Some(day), Some(ExDateBasis::RecordDateSettlement)),
                Some(Err(reason)) => {
                    blank_reason = Some(format!("ex-date not placed: {reason}"));
                    (None, None)
                }
                None => {
                    blank_reason = Some("ex-date not placed: no agreed record date".to_string());
                    (None, None)
                }
            }
        } else {
            blank_reason = Some("no source states the ex-date".to_string());
            (None, None)
        };
        if !fields.is_empty() {
            blank_reason = Some(format!("sources disagree on {}", fields.join(", ")));
        } else if cash.is_none() && blank_reason.is_none() {
            blank_reason = Some("the per-share amount is not stated yet".to_string());
        }
        let mut sources: Vec<String> = winners.iter().map(|r| r.source_id.clone()).collect();
        sources.sort();
        let mut row_ids: Vec<String> = winners.iter().map(|r| r.action_row_id.clone()).collect();
        row_ids.sort();
        let agreement = if !fields.is_empty() {
            Agreement::Conflicted { fields }
        } else if sources.len() > 1 {
            Agreement::Agreed
        } else {
            Agreement::SingleSource
        };
        read.events.push(DividendEvent {
            instrument_id: instrument.to_string(),
            ex_date,
            ex_date_basis,
            record_date,
            cash,
            agreement,
            sources,
            rows: row_ids,
            blank_reason,
        });
    }
    read
}
