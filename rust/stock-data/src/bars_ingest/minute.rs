//! KIS 1-minute history → `bars` rows (`M1`): the per-bar checks and the KR turnover chain.
//!
//! The pager and the source-text parse stay with the provider (`providers/kis_minute.py`); this
//! is what it does with the parsed values, record by record in label order:
//!
//! * a zero-volume record is not a bar (no trade that minute) — no reason is kept;
//! * a non-positive price or a negative volume, and a bar whose low/high do not bound its
//!   open/close, are dropped with a reason;
//! * the turnover is kept only when its average price `turnover / volume` (decimal division in
//!   Python's default context) lies within the bar's low..high and is not negative — otherwise the
//!   row has no turnover and is `DEGRADED`;
//! * **KR**: KIS gives the day's *cumulative* turnover (`acml_tr_pbmn`), so a minute's turnover is
//!   the difference from the previous record's cumulative value. A record that fails (parse or
//!   row) breaks the chain — the next record has no turnover; a zero-volume record still carries
//!   its cumulative value forward;
//! * **US**: the minute turnover is given (`eamt`), in whole dollars (2026-10-08), so its check
//!   tolerates one dollar of turnover either way — the average within
//!   `low − 1/volume ..= high + 1/volume` (`crate::volume_basis::turnover_tolerance`, the
//!   reader's rule for `kis_overseas_minute`); KR's cumulative chain stays exact. The row's
//!   quality is that turnover check and nothing else — `HEALTHY` with a trusted turnover, `DEGRADED` without
//!   (`crate::volume_basis`: one quality rule for the websocket, the REST tape and this history).
//!   That the volume counts exchange prints only, no off-exchange TRF volume, is the source's
//!   stated volume basis (`crate::volume_basis::volume_basis`), not a quality: until 2026-10-05
//!   every US row was `DEGRADED` for it, and readers re-derive those rows' quality from their
//!   values (`crate::volume_basis::effective_bar_quality`).

use super::IngestError;
use super::decimal::{Dec, DecimalError};
use super::rows::{Ticks, TurnoverIn, bar_ticks};

/// The parsed numbers of one record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MinuteFields {
    /// open, high, low, close.
    pub prices: [Dec; 4],
    /// Shares.
    pub volume: i64,
}

/// One record as the provider parsed it; a parse failure carries its `NormalizeError` text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MinuteRecord {
    /// `"<symbol> <ymd> <hms>"` (KR) or `"<excd>:<symbol> <ymd> <hms>"` (US) — message prefix.
    pub location: String,
    /// The bar's start (UTC ns).
    pub ts_ns: i64,
    /// When the page holding this record was received.
    pub fetched_at_ns: i64,
    /// KR: the cumulative turnover (`None` = the field was empty). US: the minute turnover.
    pub amount: Result<Option<Dec>, String>,
    /// The prices and the volume.
    pub fields: Result<MinuteFields, String>,
}

/// A built minute bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MinuteBar {
    /// Index of the record it came from.
    pub record: usize,
    /// `ts_ns`.
    pub ts_ns: i64,
    /// Ticks, scale and turnover.
    pub ticks: Ticks,
    /// `volume`.
    pub volume: i64,
    /// `pit_available_at_ns`.
    pub pit_available_at_ns: i64,
    /// `DEGRADED` (else `HEALTHY`).
    pub degraded: bool,
}

/// One day's outcome.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MinuteDay {
    /// The bars, in record order.
    pub bars: Vec<MinuteBar>,
    /// Dropped records and why.
    pub dropped: Vec<String>,
    /// `DEGRADED` bars.
    pub degraded: usize,
}

/// How the turnover is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnoverMode {
    /// KR: the record's amount is the day's cumulative turnover.
    Cumulative,
    /// US: the record's amount is the minute's turnover.
    PerMinute,
}

enum Outcome {
    NotABar,
    Reason(String),
    Bar(MinuteBar),
}

fn invalid(err: DecimalError) -> IngestError {
    match err {
        DecimalError::InvalidOperation => IngestError::InvalidOperation,
        other => IngestError::Runtime(other.to_string()),
    }
}

fn le(a: &Dec, b: &Dec) -> Result<bool, IngestError> {
    Ok(a.cmp_value(b).map_err(invalid)?.is_le())
}

/// `min(a, b)` / `max(a, b)` as Python picks them (the first unless the second is strictly
/// smaller / larger).
fn py_min<'a>(a: &'a Dec, b: &'a Dec) -> Result<&'a Dec, IngestError> {
    Ok(if b.cmp_value(a).map_err(invalid)?.is_lt() {
        b
    } else {
        a
    })
}

fn py_max<'a>(a: &'a Dec, b: &'a Dec) -> Result<&'a Dec, IngestError> {
    Ok(if b.cmp_value(a).map_err(invalid)?.is_gt() {
        b
    } else {
        a
    })
}

fn bar(
    index: usize,
    record: &MinuteRecord,
    fields: &MinuteFields,
    turnover: Option<Dec>,
    mode: TurnoverMode,
) -> Result<Outcome, IngestError> {
    let [open, high, low, close] = &fields.prices;
    let volume = fields.volume;
    if volume == 0 {
        return Ok(Outcome::NotABar);
    }
    let mut bad = volume < 0;
    if !bad {
        for price in &fields.prices {
            if price.cmp_zero().map_err(invalid)?.is_le() {
                bad = true;
                break;
            }
        }
    }
    if bad {
        return Ok(Outcome::Reason(format!(
            "{}: 0 이하 가격·음수 거래량",
            record.location
        )));
    }
    let geometry = le(low, py_min(open, close)?)? && le(py_max(open, close)?, high)?;
    if !geometry {
        return Ok(Outcome::Reason(format!(
            "{}: 봉 기하(low {} · high {})",
            record.location,
            low.to_py_string(),
            high.to_py_string()
        )));
    }
    let mut turnover = turnover;
    if let Some(t) = turnover {
        let divisor = u64::try_from(volume).expect("volume > 0 here");
        let average = t.div_int(divisor).map_err(invalid)?;
        let negative = t.cmp_zero().map_err(invalid)?.is_lt();
        let exact = !negative && le(low, &average)? && le(&average, high)?;
        // US: `eamt` is whole dollars (module doc) — one dollar of turnover either way, judged
        // on the bar's integer ticks as the reader judges a stored row
        // (`crate::volume_basis::turnover_within_bar_tolerating`); KR stays exact.
        let tolerated = !exact
            && !negative
            && mode == TurnoverMode::PerMinute
            && bar_ticks("", &fields.prices, &TurnoverIn::Decimal(t))
                .ok()
                .is_some_and(|ticks| within_a_dollar(&ticks, volume));
        if !(exact || tolerated) {
            turnover = None;
        }
    }
    let degraded = turnover.is_none();
    let ticks = bar_ticks(
        "",
        &fields.prices,
        &turnover.map_or(TurnoverIn::None, TurnoverIn::Decimal),
    )?;
    Ok(Outcome::Bar(MinuteBar {
        record: index,
        ts_ns: record.ts_ns,
        ticks,
        volume,
        pit_available_at_ns: record.fetched_at_ns,
        degraded,
    }))
}

/// Whether `ticks`' turnover lies within one dollar (`10^price_scale` raw) of the bar's
/// `low × volume ..= high × volume` (module doc, US).
fn within_a_dollar(ticks: &Ticks, volume: i64) -> bool {
    let (Some(turnover), Ok(scale)) = (ticks.turnover, u32::try_from(ticks.price_scale)) else {
        return false;
    };
    let Some(dollar) = 10_i128.checked_pow(scale) else {
        return false;
    };
    let volume = i128::from(volume);
    let [_, high, low, _] = ticks.prices;
    match (low.checked_mul(volume), high.checked_mul(volume)) {
        (Some(floor), Some(ceiling)) => floor - dollar <= turnover && turnover <= ceiling + dollar,
        _ => false,
    }
}

/// Build one symbol-day's bars from its records (sorted by label).
///
/// # Errors
///
/// [`IngestError::InvalidOperation`] where Python raises `decimal.InvalidOperation` (a NaN
/// compared, `inf - inf`) — the whole day fails, as it does there; [`IngestError::Runtime`] for a
/// turnover difference wider than 28 digits.
pub fn minute_day(records: &[MinuteRecord], mode: TurnoverMode) -> Result<MinuteDay, IngestError> {
    let mut out = MinuteDay::default();
    let mut previous: Option<Dec> = Some(Dec::from_i128(0));
    for (index, record) in records.iter().enumerate() {
        let amount = match &record.amount {
            Ok(amount) => *amount,
            Err(message) => {
                out.dropped.push(message.clone());
                previous = None;
                continue;
            }
        };
        let turnover = match mode {
            TurnoverMode::Cumulative => match (amount, previous) {
                (Some(now), Some(before)) => Some(now.sub(&before).map_err(invalid)?),
                _ => None,
            },
            TurnoverMode::PerMinute => amount,
        };
        let fields = match &record.fields {
            Ok(fields) => fields,
            Err(message) => {
                out.dropped.push(message.clone());
                previous = None;
                continue;
            }
        };
        let outcome = match bar(index, record, fields, turnover, mode) {
            Ok(outcome) => outcome,
            Err(IngestError::Normalize(message)) => {
                out.dropped.push(message);
                previous = None;
                continue;
            }
            Err(other) => return Err(other),
        };
        previous = amount;
        match outcome {
            Outcome::NotABar => {}
            Outcome::Reason(reason) => out.dropped.push(reason),
            Outcome::Bar(bar) => {
                out.degraded += usize::from(bar.degraded);
                out.bars.push(bar);
            }
        }
    }
    Ok(out)
}
