//! `options_chain.v1` — one option series' observation by one source
//! (`plan/impl/DESK-1018.md` §5.6, f1 2026-10-18): the KOSPI200 option chain the
//! desk's macro panel and index popover read. One row per (source, series,
//! session, observation).
//!
//! # Series
//!
//! `underlying` (one of [`OPTIONS_UNDERLYINGS`] — only the KOSPI200 monthly
//! options in this version; the weekly series, the mini and KOSDAQ150 options
//! are not stored), `expiry_month` (`YYYYMM`, the contract month as the source
//! names it — the exchange's last trading day of that month is **not** a column:
//! no source row states it, and the calendar rule that would derive it is not
//! this dataset's), `right` (`CALL` · `PUT`) and `strike_milli` (the strike × 1000,
//! exact — K200 strikes step 2.5 points). `instrument_id` is the series id
//! [`option_series_id`] built from those four, `exchange_code` the exchange's own
//! code as the source states it.
//!
//! # Two sources, two observations
//!
//! * [`OPTIONS_SOURCE_KRX_DAILY`] — KRX Open API `drv/opt_bydd_trd`, one call a
//!   session: the session's end-of-day values. `observed_at_ns` is NULL (the
//!   source names a date, not an instant), and the columns this answer does not
//!   carry ([`KRX_DAILY_NOT_IN_SOURCE`]: quotes, the theoretical price, the
//!   greeks, the open-interest change) are NULL with `NOT_IN_SOURCE`.
//! * [`OPTIONS_SOURCE_KIS_BOARD`] — KIS `FHPIF05030100` (국내옵션전광판 콜풋), an
//!   intraday snapshot: `observed_at_ns` = the answer's receipt (the board states
//!   no instant of its own), on the session's KST day; the session's open, high
//!   and low ([`KIS_BOARD_NOT_IN_SOURCE`]) are NULL with `NOT_IN_SOURCE`.
//!
//! # Values
//!
//! Every value is the source's own number, never derived here. The decimal
//! columns (`*_raw`) share the row's one `decimal_scale` (value = raw ×
//! 10^-scale; the writer picks the smallest scale that states every decimal of
//! the row exactly, ≤ [`OPTIONS_MAX_SCALE`]). Prices, the theoretical price, the
//! implied volatility (in percent as the source states it) and the underlying
//! index are > 0 — a source `0` there is no price and is stored as NULL with
//! `SOURCE_ZERO`; gamma and vega ≥ 0; |delta| ≤ 1; theta, rho and the open-interest
//! change carry their sign. `volume` and `open_interest` are contract counts ≥ 0.
//! The greeks' units are the source's (KIS documents none — the desk does not
//! show them as money).
//!
//! # Every blank has its reason
//!
//! `null_reasons` = `column=CODE` pairs joined by `;`, sorted by column: every
//! NULL value column ([`OPTIONS_VALUE_COLUMNS`]) appears exactly once and no
//! column holding a value does. Codes ([`OPTIONS_NULL_CODES`]):
//! `NOT_IN_SOURCE` (this source has no such field — only the columns listed for
//! it, and those always), `FIELD_ABSENT` (the answer lacks a field its source
//! documents), `SOURCE_BLANK` (the field is `""` or `-`), `SOURCE_ZERO` (a `0`
//! where 0 is no value), `UNDERLYING_ABSENT` (the underlying index row was not
//! in its answer — `underlying_raw` only).
//!
//! # Clocks
//!
//! `available_at_ns` = the answer's receipt, never before the session's KST day
//! (and never before the snapshot); `ingested_at_ns` = our commit. A backfilled
//! session is available at the backfill, never at the session.
//!
//! # Partitioned by underlying, source and period
//!
//! `market=KR/underlying=<U>/source=<source_id>/period=<P>`
//! (`crate::lake::options_chain_partition`): the month for the daily rows, the
//! day for the board snapshots — each writer rewrites only its own partitions.

use arrow::array::{Date32Array, Int64Array, RecordBatch, StringArray, UInt8Array, UInt32Array};
use std::sync::Arc;

use super::{
    Lineage, at_row, batch, codes, column, date32, date32_to_iso, i64, invalid,
    local_day_of_instant, logical_key, number, opt_i64, opt_number, opt_text, opt_utf8,
    require_quality, require_rows, require_text, text, u32, utf8, validate_revision,
};
use crate::arrow_schema::options_chain_schema;
use crate::error::DomainError;
use crate::market::MarketId;
use crate::quality::Quality;

/// Dataset name of `options_chain.v1`.
pub const OPTIONS_CHAIN_DATASET: &str = "options_chain";
/// The underlyings this version stores (the KOSPI200 monthly options).
pub const OPTIONS_UNDERLYINGS: [&str; 1] = ["K200"];
/// `source_id` of the exchange's daily rows (KRX Open API `drv/opt_bydd_trd`).
pub const OPTIONS_SOURCE_KRX_DAILY: &str = "krx_open_api";
/// `source_id` of the intraday board snapshots (KIS `FHPIF05030100`).
pub const OPTIONS_SOURCE_KIS_BOARD: &str = "kis_option_board";
/// Every `source_id`.
pub const OPTIONS_SOURCES: [&str; 2] = [OPTIONS_SOURCE_KRX_DAILY, OPTIONS_SOURCE_KIS_BOARD];
/// Every `right`.
pub const OPTION_RIGHTS: [&str; 2] = ["CALL", "PUT"];
/// The largest `decimal_scale` (a raw value then still holds ±9.2 × 10^9 of the unit).
pub const OPTIONS_MAX_SCALE: u8 = 9;
/// The value columns, the ones `null_reasons` speaks for (module doc, "Every blank has its
/// reason"), sorted by name — the order `null_reasons` lists them in.
pub const OPTIONS_VALUE_COLUMNS: [&str; 18] = [
    "ask_raw",
    "bid_raw",
    "close_raw",
    "delta_raw",
    "exchange_code",
    "gamma_raw",
    "high_raw",
    "iv_raw",
    "low_raw",
    "open_interest",
    "open_interest_change",
    "open_raw",
    "rho_raw",
    "theoretical_raw",
    "theta_raw",
    "underlying_raw",
    "vega_raw",
    "volume",
];
/// The `null_reasons` codes.
pub const OPTIONS_NULL_CODES: [&str; 5] = [
    "NOT_IN_SOURCE",
    "FIELD_ABSENT",
    "SOURCE_BLANK",
    "SOURCE_ZERO",
    "UNDERLYING_ABSENT",
];
/// The columns the KRX daily answer does not carry.
pub const KRX_DAILY_NOT_IN_SOURCE: [&str; 9] = [
    "ask_raw",
    "bid_raw",
    "delta_raw",
    "gamma_raw",
    "open_interest_change",
    "rho_raw",
    "theoretical_raw",
    "theta_raw",
    "vega_raw",
];
/// The columns the KIS board answer does not carry.
pub const KIS_BOARD_NOT_IN_SOURCE: [&str; 3] = ["high_raw", "low_raw", "open_raw"];

/// One option series' observation (`options_chain.v1`, [`OPTIONS_CHAIN_DATASET`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptionsChainRow<'a> {
    /// Immutable row identity ([`options_chain_row_id`]).
    pub row_id: &'a str,
    /// Always `KR`.
    pub market: &'a str,
    /// One of [`OPTIONS_UNDERLYINGS`].
    pub underlying: &'a str,
    /// The series id ([`option_series_id`]).
    pub instrument_id: &'a str,
    /// `YYYYMM`.
    pub expiry_month: &'a str,
    /// `CALL` · `PUT`.
    pub right: &'a str,
    /// Strike × 1000 (> 0).
    pub strike_milli: i64,
    /// The exchange's own code, as the source states it.
    pub exchange_code: Option<&'a str>,
    /// The session (KST trading day).
    pub session_date: i32,
    /// One of [`OPTIONS_SOURCES`].
    pub source_id: &'a str,
    /// The snapshot's instant (board rows), NULL for a daily row.
    pub observed_at_ns: Option<i64>,
    /// Scale of every `*_raw` column of the row.
    pub decimal_scale: u8,
    /// Daily: the session's close · board: the current price.
    pub close_raw: Option<i64>,
    /// The session's open (daily).
    pub open_raw: Option<i64>,
    /// The session's high (daily).
    pub high_raw: Option<i64>,
    /// The session's low (daily).
    pub low_raw: Option<i64>,
    /// Best bid (board).
    pub bid_raw: Option<i64>,
    /// Best ask (board).
    pub ask_raw: Option<i64>,
    /// The source's theoretical price (board).
    pub theoretical_raw: Option<i64>,
    /// Implied volatility, percent as the source states it.
    pub iv_raw: Option<i64>,
    /// Delta (board).
    pub delta_raw: Option<i64>,
    /// Gamma (board).
    pub gamma_raw: Option<i64>,
    /// Vega (board).
    pub vega_raw: Option<i64>,
    /// Theta (board).
    pub theta_raw: Option<i64>,
    /// Rho (board).
    pub rho_raw: Option<i64>,
    /// The underlying index the source paired with the row.
    pub underlying_raw: Option<i64>,
    /// Contracts traded in the session (so far, for a snapshot).
    pub volume: Option<i64>,
    /// Open interest, contracts.
    pub open_interest: Option<i64>,
    /// The source's open-interest change, contracts (board).
    pub open_interest_change: Option<i64>,
    /// `column=CODE;…` (module doc).
    pub null_reasons: &'a str,
    /// The answers the row came from.
    pub source_revision: &'a str,
    /// The answer's receipt.
    pub available_at_ns: i64,
    /// Our commit.
    pub ingested_at_ns: i64,
    /// `HEALTHY` or `DEGRADED`.
    pub quality: &'a str,
    /// Revision, starting at 0.
    pub revision: u32,
    /// Prior `row_id` this row restates.
    pub supersedes: Option<&'a str>,
}

impl OptionsChainRow<'_> {
    /// The integer value columns and their values, in [`OPTIONS_VALUE_COLUMNS`] order without
    /// `exchange_code`.
    pub fn numbers(&self) -> [(&'static str, Option<i64>); 17] {
        [
            ("ask_raw", self.ask_raw),
            ("bid_raw", self.bid_raw),
            ("close_raw", self.close_raw),
            ("delta_raw", self.delta_raw),
            ("gamma_raw", self.gamma_raw),
            ("high_raw", self.high_raw),
            ("iv_raw", self.iv_raw),
            ("low_raw", self.low_raw),
            ("open_interest", self.open_interest),
            ("open_interest_change", self.open_interest_change),
            ("open_raw", self.open_raw),
            ("rho_raw", self.rho_raw),
            ("theoretical_raw", self.theoretical_raw),
            ("theta_raw", self.theta_raw),
            ("underlying_raw", self.underlying_raw),
            ("vega_raw", self.vega_raw),
            ("volume", self.volume),
        ]
    }

    /// Whether the value column `name` is NULL in this row.
    fn is_null(&self, name: &str) -> bool {
        if name == "exchange_code" {
            return self.exchange_code.is_none();
        }
        self.numbers()
            .iter()
            .find(|(column, _)| *column == name)
            .is_some_and(|(_, value)| value.is_none())
    }
}

/// The strike text of a series id: `strike_milli / 1000` with no trailing zero (`745000` →
/// `745`, `747500` → `747.5`, `1250` → `1.25`).
pub fn option_strike_text(strike_milli: i64) -> String {
    let whole = strike_milli / 1000;
    let part = strike_milli % 1000;
    if part == 0 {
        return whole.to_string();
    }
    let digits = format!("{part:03}");
    format!("{whole}.{}", digits.trim_end_matches('0'))
}

/// The series id `<underlying>-<YYYYMM>-<C|P>-<strike>` ([`option_strike_text`]).
pub fn option_series_id(
    underlying: &str,
    expiry_month: &str,
    right: &str,
    strike_milli: i64,
) -> String {
    let letter = if right == "PUT" { "P" } else { "C" };
    format!(
        "{underlying}-{expiry_month}-{letter}-{}",
        option_strike_text(strike_milli)
    )
}

/// The `row_id` of a row: source, series, session, observation (`D` = the daily row, else the
/// snapshot's ns) and revision.
pub fn options_chain_row_id(
    source_id: &str,
    instrument_id: &str,
    session_iso: &str,
    observed_at_ns: Option<i64>,
    revision: u32,
) -> String {
    let slot = observed_at_ns.map_or_else(|| "D".to_string(), |ns| ns.to_string());
    format!("{source_id}:{instrument_id}:{session_iso}:{slot}:r{revision}")
}

fn is_expiry_month(value: &str) -> bool {
    value.len() == 6
        && value.bytes().all(|b| b.is_ascii_digit())
        && value[..4].parse::<i32>().is_ok_and(|year| year >= 1990)
        && value[4..]
            .parse::<u32>()
            .is_ok_and(|month| (1..=12).contains(&month))
}

/// The `null_reasons` pairs, checked for shape: known columns, known codes, sorted, unique.
fn parse_null_reasons(text: &str) -> Result<Vec<(&str, &str)>, DomainError> {
    if text.is_empty() {
        return Ok(Vec::new());
    }
    let mut out: Vec<(&str, &str)> = Vec::new();
    for pair in text.split(';') {
        let Some((name, code)) = pair.split_once('=') else {
            return Err(invalid(
                "null_reasons",
                format!("{pair:?} is not column=CODE"),
            ));
        };
        if !OPTIONS_VALUE_COLUMNS.contains(&name) {
            return Err(invalid(
                "null_reasons",
                format!("{name:?} is not a value column"),
            ));
        }
        if !OPTIONS_NULL_CODES.contains(&code) {
            return Err(invalid(
                "null_reasons",
                format!(
                    "{code:?} for {name} is not one of {}",
                    codes(&OPTIONS_NULL_CODES)
                ),
            ));
        }
        if out.last().is_some_and(|(before, _)| *before >= name) {
            return Err(invalid(
                "null_reasons",
                format!("{name} is out of order or listed twice — the pairs are sorted by column"),
            ));
        }
        out.push((name, code));
    }
    Ok(out)
}

/// Validates one `options_chain.v1` row.
pub fn validate_options_chain_row(row: &OptionsChainRow<'_>) -> Result<(), DomainError> {
    if row.market != MarketId::Kr.code() {
        return Err(invalid(
            "market",
            format!("{:?} — the chain is KR's", row.market),
        ));
    }
    if !OPTIONS_UNDERLYINGS.contains(&row.underlying) {
        return Err(invalid(
            "underlying",
            format!(
                "{:?} is not one of {}",
                row.underlying,
                codes(&OPTIONS_UNDERLYINGS)
            ),
        ));
    }
    if !is_expiry_month(row.expiry_month) {
        return Err(invalid(
            "expiry_month",
            format!("{:?} is not YYYYMM", row.expiry_month),
        ));
    }
    if !OPTION_RIGHTS.contains(&row.right) {
        return Err(invalid(
            "right",
            format!("{:?} is not one of {}", row.right, codes(&OPTION_RIGHTS)),
        ));
    }
    if row.strike_milli <= 0 {
        return Err(invalid(
            "strike_milli",
            format!("{} — a strike is > 0", row.strike_milli),
        ));
    }
    let series = option_series_id(
        row.underlying,
        row.expiry_month,
        row.right,
        row.strike_milli,
    );
    if row.instrument_id != series {
        return Err(invalid(
            "instrument_id",
            format!(
                "{:?} — the row's series fields make {series:?}",
                row.instrument_id
            ),
        ));
    }
    if let Some(code) = row.exchange_code {
        require_text("exchange_code", code)?;
    }
    let session_iso = date32_to_iso(row.session_date)
        .map_err(|_| invalid("session_date", "not a calendar date"))?;
    let not_in_source: &[&str] = match row.source_id {
        OPTIONS_SOURCE_KRX_DAILY => {
            if row.observed_at_ns.is_some() {
                return Err(invalid(
                    "observed_at_ns",
                    "a daily row states the session's values — the source names a date, no instant",
                ));
            }
            &KRX_DAILY_NOT_IN_SOURCE
        }
        OPTIONS_SOURCE_KIS_BOARD => {
            let Some(observed) = row.observed_at_ns else {
                return Err(invalid(
                    "observed_at_ns",
                    "a board snapshot is an instant — its receipt",
                ));
            };
            if local_day_of_instant(MarketId::Kr, observed) != i64::from(row.session_date) {
                return Err(invalid(
                    "observed_at_ns",
                    format!("is not on the session {session_iso} (KST)"),
                ));
            }
            if row.available_at_ns < observed {
                return Err(invalid("available_at_ns", "before the snapshot"));
            }
            &KIS_BOARD_NOT_IN_SOURCE
        }
        other => {
            return Err(invalid(
                "source_id",
                format!("{other:?} is not one of {}", codes(&OPTIONS_SOURCES)),
            ));
        }
    };
    if row.decimal_scale > OPTIONS_MAX_SCALE {
        return Err(invalid(
            "decimal_scale",
            format!("{} is outside 0..={OPTIONS_MAX_SCALE}", row.decimal_scale),
        ));
    }
    validate_values(row)?;
    // Every blank has exactly one reason, nothing with a value has one.
    let reasons = parse_null_reasons(row.null_reasons)?;
    for name in OPTIONS_VALUE_COLUMNS {
        let stated = reasons.iter().find(|(column, _)| *column == name);
        match (row.is_null(name), stated) {
            (true, None) => {
                return Err(invalid(
                    "null_reasons",
                    format!("{name} is NULL without a reason"),
                ));
            }
            (false, Some((_, code))) => {
                return Err(invalid(
                    "null_reasons",
                    format!("{name} holds a value but is listed as {code}"),
                ));
            }
            (true, Some((_, code))) => {
                let absent_here = not_in_source.contains(&name);
                if absent_here != (*code == "NOT_IN_SOURCE") {
                    return Err(invalid(
                        "null_reasons",
                        format!(
                            "{name}={code} — {} has {} this column",
                            row.source_id,
                            if absent_here {
                                "never (NOT_IN_SOURCE only)"
                            } else {
                                "a field for"
                            }
                        ),
                    ));
                }
                if *code == "UNDERLYING_ABSENT" && name != "underlying_raw" {
                    return Err(invalid(
                        "null_reasons",
                        format!("{name}=UNDERLYING_ABSENT — only underlying_raw takes it"),
                    ));
                }
            }
            (false, None) => {}
        }
    }
    require_text("source_revision", row.source_revision)?;
    let session_start_day = i64::from(row.session_date);
    if local_day_of_instant(MarketId::Kr, row.available_at_ns) < session_start_day {
        return Err(invalid(
            "available_at_ns",
            format!("before the session {session_iso} (KST)"),
        ));
    }
    if row.ingested_at_ns < row.available_at_ns {
        return Err(invalid("ingested_at_ns", "ingested before it was knowable"));
    }
    let quality = require_quality("quality", row.quality)?;
    if !matches!(quality, Quality::Healthy | Quality::Degraded) {
        return Err(invalid(
            "quality",
            format!(
                "{:?} — a stored observation is HEALTHY or DEGRADED",
                row.quality
            ),
        ));
    }
    validate_revision(row.row_id, row.revision, row.supersedes)?;
    let expected = options_chain_row_id(
        row.source_id,
        row.instrument_id,
        &session_iso,
        row.observed_at_ns,
        row.revision,
    );
    if row.row_id != expected {
        return Err(invalid(
            "row_id",
            format!("{:?} — the row's own fields make {expected:?}", row.row_id),
        ));
    }
    Ok(())
}

/// The value columns' signs and ranges (module doc, "Values").
fn validate_values(row: &OptionsChainRow<'_>) -> Result<(), DomainError> {
    let one = 10_i64.pow(u32::from(row.decimal_scale));
    for (name, value) in row.numbers() {
        let Some(value) = value else { continue };
        let ok = match name {
            "close_raw" | "open_raw" | "high_raw" | "low_raw" | "bid_raw" | "ask_raw"
            | "theoretical_raw" | "iv_raw" | "underlying_raw" => value > 0,
            "gamma_raw" | "vega_raw" | "volume" | "open_interest" => value >= 0,
            "delta_raw" => value.checked_abs().is_some_and(|abs| abs <= one),
            _ => true,
        };
        if !ok {
            let rule = match name {
                "delta_raw" => "|delta| ≤ 1",
                "gamma_raw" | "vega_raw" | "volume" | "open_interest" => "≥ 0",
                _ => "> 0 (a source 0 is NULL with SOURCE_ZERO)",
            };
            return Err(invalid(
                name,
                format!("{value} at scale {} breaks {rule}", row.decimal_scale),
            ));
        }
    }
    Ok(())
}

/// One observation of one series by one source, without the revision.
pub(super) fn options_chain_logical_key(row: &OptionsChainRow<'_>) -> String {
    let slot = row
        .observed_at_ns
        .map_or_else(|| "D".to_string(), |ns| ns.to_string());
    logical_key(&[
        row.source_id,
        row.instrument_id,
        &row.session_date.to_string(),
        &slot,
    ])
}

/// The partition segment a row belongs in (`crate::lake::options_chain_partition_segment`),
/// rebuilt from the row alone; `None` when the row's source or session has no period.
pub(super) fn options_chain_row_partition(row: &OptionsChainRow<'_>) -> Option<String> {
    let session_iso = date32_to_iso(row.session_date).ok()?;
    let period = crate::lake::options_chain_period_label(row.source_id, &session_iso)?;
    Some(crate::lake::options_chain_partition_segment(
        row.market,
        row.underlying,
        row.source_id,
        &period,
    ))
}

const NUMBER_COLUMNS: [&str; 17] = [
    "ask_raw",
    "bid_raw",
    "close_raw",
    "delta_raw",
    "gamma_raw",
    "high_raw",
    "iv_raw",
    "low_raw",
    "open_interest",
    "open_interest_change",
    "open_raw",
    "rho_raw",
    "theoretical_raw",
    "theta_raw",
    "underlying_raw",
    "vega_raw",
    "volume",
];

pub(super) struct OptionsChainColumns<'a> {
    row_id: &'a StringArray,
    market: &'a StringArray,
    underlying: &'a StringArray,
    instrument_id: &'a StringArray,
    expiry_month: &'a StringArray,
    right: &'a StringArray,
    strike_milli: &'a Int64Array,
    exchange_code: &'a StringArray,
    session_date: &'a Date32Array,
    source_id: &'a StringArray,
    observed_at_ns: &'a Int64Array,
    decimal_scale: &'a UInt8Array,
    /// [`NUMBER_COLUMNS`] in order.
    numbers: [&'a Int64Array; 17],
    null_reasons: &'a StringArray,
    source_revision: &'a StringArray,
    available_at_ns: &'a Int64Array,
    ingested_at_ns: &'a Int64Array,
    quality: &'a StringArray,
    revision: &'a UInt32Array,
    supersedes: &'a StringArray,
}

impl<'a> OptionsChainColumns<'a> {
    pub(super) fn new(batch: &'a RecordBatch) -> Result<Self, DomainError> {
        let mut numbers: Vec<&'a Int64Array> = Vec::with_capacity(NUMBER_COLUMNS.len());
        for name in NUMBER_COLUMNS {
            numbers.push(column(batch, name)?);
        }
        let numbers: [&'a Int64Array; 17] = numbers
            .try_into()
            .map_err(|_| invalid("rows", "the value columns did not resolve"))?;
        Ok(OptionsChainColumns {
            row_id: column(batch, "row_id")?,
            market: column(batch, "market")?,
            underlying: column(batch, "underlying")?,
            instrument_id: column(batch, "instrument_id")?,
            expiry_month: column(batch, "expiry_month")?,
            right: column(batch, "right")?,
            strike_milli: column(batch, "strike_milli")?,
            exchange_code: column(batch, "exchange_code")?,
            session_date: column(batch, "session_date")?,
            source_id: column(batch, "source_id")?,
            observed_at_ns: column(batch, "observed_at_ns")?,
            decimal_scale: column(batch, "decimal_scale")?,
            numbers,
            null_reasons: column(batch, "null_reasons")?,
            source_revision: column(batch, "source_revision")?,
            available_at_ns: column(batch, "available_at_ns")?,
            ingested_at_ns: column(batch, "ingested_at_ns")?,
            quality: column(batch, "quality")?,
            revision: column(batch, "revision")?,
            supersedes: column(batch, "supersedes")?,
        })
    }

    pub(super) fn row(&self, index: usize) -> Result<OptionsChainRow<'a>, DomainError> {
        let n = |at: usize| opt_number(self.numbers[at], index);
        Ok(OptionsChainRow {
            row_id: text(self.row_id, index, "row_id")?,
            market: text(self.market, index, "market")?,
            underlying: text(self.underlying, index, "underlying")?,
            instrument_id: text(self.instrument_id, index, "instrument_id")?,
            expiry_month: text(self.expiry_month, index, "expiry_month")?,
            right: text(self.right, index, "right")?,
            strike_milli: number(self.strike_milli, index, "strike_milli")?,
            exchange_code: opt_text(self.exchange_code, index),
            session_date: number(self.session_date, index, "session_date")?,
            source_id: text(self.source_id, index, "source_id")?,
            observed_at_ns: opt_number(self.observed_at_ns, index),
            decimal_scale: number(self.decimal_scale, index, "decimal_scale")?,
            ask_raw: n(0),
            bid_raw: n(1),
            close_raw: n(2),
            delta_raw: n(3),
            gamma_raw: n(4),
            high_raw: n(5),
            iv_raw: n(6),
            low_raw: n(7),
            open_interest: n(8),
            open_interest_change: n(9),
            open_raw: n(10),
            rho_raw: n(11),
            theoretical_raw: n(12),
            theta_raw: n(13),
            underlying_raw: n(14),
            vega_raw: n(15),
            volume: n(16),
            null_reasons: text(self.null_reasons, index, "null_reasons")?,
            source_revision: text(self.source_revision, index, "source_revision")?,
            available_at_ns: number(self.available_at_ns, index, "available_at_ns")?,
            ingested_at_ns: number(self.ingested_at_ns, index, "ingested_at_ns")?,
            quality: text(self.quality, index, "quality")?,
            revision: number(self.revision, index, "revision")?,
            supersedes: opt_text(self.supersedes, index),
        })
    }
}

/// Hands every row of a committed `options_chain.v1` batch to `visit`, in batch order, after the
/// same per-row validation a commit runs — the reader's side (a row that no longer validates is
/// an error, never skipped).
pub fn visit_options_chain_rows(
    batch: &RecordBatch,
    mut visit: impl FnMut(&OptionsChainRow<'_>) -> Result<(), DomainError>,
) -> Result<(), DomainError> {
    let columns = OptionsChainColumns::new(batch)?;
    for position in 0..batch.num_rows() {
        let row = columns.row(position).map_err(|err| at_row(position, err))?;
        validate_options_chain_row(&row).map_err(|err| at_row(position, err))?;
        visit(&row)?;
    }
    Ok(())
}

/// Validates every row of an `options_chain.v1` batch.
pub fn validate_options_chain_batch(batch: &RecordBatch) -> Result<(), DomainError> {
    validate_options_chain_batches(std::slice::from_ref(batch))
}

/// Validates every row of every `options_chain.v1` batch of one commit request, plus one row
/// per (logical observation, revision) and in-request lineage.
pub fn validate_options_chain_batches(batches: &[RecordBatch]) -> Result<(), DomainError> {
    let mut lineage = Lineage::new();
    let mut index = 0;
    for batch in batches {
        let columns = OptionsChainColumns::new(batch)?;
        for position in 0..batch.num_rows() {
            let row = columns.row(position).map_err(|err| at_row(index, err))?;
            validate_options_chain_row(&row).map_err(|err| at_row(index, err))?;
            lineage.observe(
                index,
                row.row_id,
                options_chain_logical_key(&row),
                row.revision,
                row.supersedes,
                true,
            )?;
            index += 1;
        }
    }
    lineage.resolve("row_id")
}

/// Encodes `options_chain.v1` rows (validated first, then as a batch).
pub fn options_chain_batch(rows: &[OptionsChainRow<'_>]) -> Result<RecordBatch, DomainError> {
    require_rows(rows.len())?;
    for (index, row) in rows.iter().enumerate() {
        validate_options_chain_row(row).map_err(|err| at_row(index, err))?;
    }
    let number = |at: usize| opt_i64(rows.iter().map(move |row| row.numbers()[at].1));
    let schema = options_chain_schema();
    let mut columns = Vec::with_capacity(schema.fields().len());
    for field in schema.fields() {
        let name = field.name().as_str();
        let array = match name {
            "row_id" => utf8(rows.iter().map(|row| row.row_id)),
            "market" => utf8(rows.iter().map(|row| row.market)),
            "underlying" => utf8(rows.iter().map(|row| row.underlying)),
            "instrument_id" => utf8(rows.iter().map(|row| row.instrument_id)),
            "expiry_month" => utf8(rows.iter().map(|row| row.expiry_month)),
            "right" => utf8(rows.iter().map(|row| row.right)),
            "strike_milli" => i64(rows.iter().map(|row| row.strike_milli)),
            "exchange_code" => opt_utf8(rows.iter().map(|row| row.exchange_code)),
            "session_date" => date32(rows.iter().map(|row| row.session_date)),
            "source_id" => utf8(rows.iter().map(|row| row.source_id)),
            "observed_at_ns" => opt_i64(rows.iter().map(|row| row.observed_at_ns)),
            "decimal_scale" => Arc::new(UInt8Array::from_iter_values(
                rows.iter().map(|row| row.decimal_scale),
            )),
            "null_reasons" => utf8(rows.iter().map(|row| row.null_reasons)),
            "source_revision" => utf8(rows.iter().map(|row| row.source_revision)),
            "available_at_ns" => i64(rows.iter().map(|row| row.available_at_ns)),
            "ingested_at_ns" => i64(rows.iter().map(|row| row.ingested_at_ns)),
            "quality" => utf8(rows.iter().map(|row| row.quality)),
            "revision" => u32(rows.iter().map(|row| row.revision)),
            "supersedes" => opt_utf8(rows.iter().map(|row| row.supersedes)),
            other => {
                let at = NUMBER_COLUMNS
                    .iter()
                    .position(|column| *column == other)
                    .ok_or_else(|| invalid(other, "a schema column this encoder does not know"))?;
                number(at)
            }
        };
        columns.push(array);
    }
    let encoded = batch(schema, columns)?;
    validate_options_chain_batch(&encoded)?;
    Ok(encoded)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-10-16 as days since the epoch.
    const DAY: i32 = 20_742;
    /// 2026-10-17 08:20 KST (the next morning's backfill receipt).
    const RECEIPT: i64 = 1_792_192_800_000_000_000;

    fn daily(right: &'static str, strike: i64) -> (String, String) {
        let series = option_series_id("K200", "202611", right, strike);
        let id = options_chain_row_id(OPTIONS_SOURCE_KRX_DAILY, &series, "2026-10-16", None, 0);
        (series, id)
    }

    fn row<'a>(series: &'a str, id: &'a str, reasons: &'a str) -> OptionsChainRow<'a> {
        OptionsChainRow {
            row_id: id,
            market: "KR",
            underlying: "K200",
            instrument_id: series,
            expiry_month: "202611",
            right: if series.contains("-P-") {
                "PUT"
            } else {
                "CALL"
            },
            strike_milli: 747_500,
            exchange_code: Some("201WB747"),
            session_date: DAY,
            source_id: OPTIONS_SOURCE_KRX_DAILY,
            observed_at_ns: None,
            decimal_scale: 2,
            close_raw: Some(1_235),
            open_raw: Some(1_100),
            high_raw: Some(1_300),
            low_raw: Some(1_050),
            bid_raw: None,
            ask_raw: None,
            theoretical_raw: None,
            iv_raw: Some(2_150),
            delta_raw: None,
            gamma_raw: None,
            vega_raw: None,
            theta_raw: None,
            rho_raw: None,
            underlying_raw: Some(74_521),
            volume: Some(1_520),
            open_interest: Some(8_800),
            open_interest_change: None,
            null_reasons: reasons,
            source_revision: "krx_openapi:20261016:drv/opt_bydd_trd:ab12",
            available_at_ns: RECEIPT,
            ingested_at_ns: RECEIPT,
            quality: "HEALTHY",
            revision: 0,
            supersedes: None,
        }
    }

    const KRX_REASONS: &str = "ask_raw=NOT_IN_SOURCE;bid_raw=NOT_IN_SOURCE;delta_raw=NOT_IN_SOURCE;\
        gamma_raw=NOT_IN_SOURCE;open_interest_change=NOT_IN_SOURCE;rho_raw=NOT_IN_SOURCE;\
        theoretical_raw=NOT_IN_SOURCE;theta_raw=NOT_IN_SOURCE;vega_raw=NOT_IN_SOURCE";

    #[test]
    fn the_series_id_and_the_strike_text() {
        assert_eq!(option_strike_text(745_000), "745");
        assert_eq!(option_strike_text(747_500), "747.5");
        assert_eq!(option_strike_text(1_250), "1.25");
        assert_eq!(
            option_series_id("K200", "202611", "PUT", 747_500),
            "K200-202611-P-747.5"
        );
        assert_eq!(
            options_chain_row_id(
                "kis_option_board",
                "K200-202611-C-750",
                "2026-10-16",
                Some(7),
                1
            ),
            "kis_option_board:K200-202611-C-750:2026-10-16:7:r1"
        );
    }

    #[test]
    fn a_daily_row_with_every_blank_reasoned_encodes() {
        let (series, id) = daily("CALL", 747_500);
        let good = row(&series, &id, KRX_REASONS);
        validate_options_chain_row(&good).expect("valid");
        let batch = options_chain_batch(&[good]).expect("batch");
        assert_eq!(batch.num_rows(), 1);
        assert_eq!(
            batch.schema().fields().len(),
            options_chain_schema().fields().len()
        );
    }

    #[test]
    fn what_an_observation_cannot_be_is_refused() {
        let (series, id) = daily("CALL", 747_500);
        let base = row(&series, &id, KRX_REASONS);
        let reasons_with_close = format!("close_raw=SOURCE_BLANK;{KRX_REASONS}");
        let reasons_with_volume = format!("{KRX_REASONS};volume=SOURCE_BLANK");
        let missing_bid = KRX_REASONS.replace("bid_raw=NOT_IN_SOURCE;", "");
        let blank_bid = KRX_REASONS.replace("bid_raw=NOT_IN_SOURCE", "bid_raw=SOURCE_BLANK");
        let cases: Vec<(&str, OptionsChainRow<'_>)> = vec![
            (
                "a NULL without its reason",
                OptionsChainRow {
                    close_raw: None,
                    ..base.clone()
                },
            ),
            (
                "a value listed as blank",
                OptionsChainRow {
                    null_reasons: &reasons_with_close,
                    ..base.clone()
                },
            ),
            (
                "a bid with no reason",
                OptionsChainRow {
                    null_reasons: &missing_bid,
                    ..base.clone()
                },
            ),
            (
                "a KRX column absent for another reason than NOT_IN_SOURCE",
                OptionsChainRow {
                    null_reasons: &blank_bid,
                    ..base.clone()
                },
            ),
            (
                "a zero price",
                OptionsChainRow {
                    close_raw: Some(0),
                    ..base.clone()
                },
            ),
            (
                "a negative volume",
                OptionsChainRow {
                    volume: Some(-1),
                    ..base.clone()
                },
            ),
            (
                "a reason for a column with a value",
                OptionsChainRow {
                    null_reasons: &reasons_with_volume,
                    ..base.clone()
                },
            ),
            (
                "a daily row with an instant",
                OptionsChainRow {
                    observed_at_ns: Some(RECEIPT),
                    ..base.clone()
                },
            ),
            (
                "a strike the id does not name",
                OptionsChainRow {
                    strike_milli: 750_000,
                    ..base.clone()
                },
            ),
            (
                "a month that is not one",
                OptionsChainRow {
                    expiry_month: "202613",
                    ..base.clone()
                },
            ),
            (
                "another underlying",
                OptionsChainRow {
                    underlying: "KQ150",
                    ..base.clone()
                },
            ),
            (
                "an unknown source",
                OptionsChainRow {
                    source_id: "guess",
                    ..base.clone()
                },
            ),
            (
                "a scale past the bound",
                OptionsChainRow {
                    decimal_scale: 10,
                    ..base.clone()
                },
            ),
            (
                "knowable before its session",
                OptionsChainRow {
                    available_at_ns: RECEIPT - 3 * 86_400_000_000_000,
                    ingested_at_ns: RECEIPT - 3 * 86_400_000_000_000,
                    ..base.clone()
                },
            ),
            (
                "an id its fields do not make",
                OptionsChainRow {
                    row_id: "krx_open_api:x:r0",
                    ..base.clone()
                },
            ),
        ];
        for (what, bad) in cases {
            assert!(
                validate_options_chain_row(&bad).is_err(),
                "{what} was accepted"
            );
        }
    }

    #[test]
    fn a_board_snapshot_carries_its_instant_and_the_greeks() {
        let series = option_series_id("K200", "202611", "CALL", 747_500);
        // 2026-10-16 10:00 KST.
        let at = 1_792_112_400_000_000_000;
        let id = options_chain_row_id(OPTIONS_SOURCE_KIS_BOARD, &series, "2026-10-16", Some(at), 0);
        let reasons = "high_raw=NOT_IN_SOURCE;low_raw=NOT_IN_SOURCE;open_raw=NOT_IN_SOURCE;\
            underlying_raw=FIELD_ABSENT";
        let snap = OptionsChainRow {
            source_id: OPTIONS_SOURCE_KIS_BOARD,
            observed_at_ns: Some(at),
            available_at_ns: at,
            ingested_at_ns: at,
            decimal_scale: 4,
            close_raw: Some(123_500),
            open_raw: None,
            high_raw: None,
            low_raw: None,
            bid_raw: Some(123_000),
            ask_raw: Some(124_000),
            theoretical_raw: Some(122_800),
            iv_raw: Some(215_000),
            delta_raw: Some(-4_812),
            gamma_raw: Some(91),
            vega_raw: Some(9_100),
            theta_raw: Some(-3_300),
            rho_raw: Some(1_200),
            underlying_raw: None,
            open_interest_change: Some(-120),
            ..row(&series, &id, reasons)
        };
        validate_options_chain_row(&snap).expect("snapshot");
        let off_day = OptionsChainRow {
            observed_at_ns: Some(at + 86_400_000_000_000),
            ..snap.clone()
        };
        assert!(validate_options_chain_row(&off_day).is_err());
        let wide_delta = OptionsChainRow {
            delta_raw: Some(10_001),
            ..snap.clone()
        };
        assert!(validate_options_chain_row(&wide_delta).is_err());
        let no_instant = OptionsChainRow {
            observed_at_ns: None,
            ..snap
        };
        assert!(validate_options_chain_row(&no_instant).is_err());
    }
}
