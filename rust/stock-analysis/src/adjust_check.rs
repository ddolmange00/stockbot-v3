//! DAT-13 measurement — of the stored D1 breaks of one market, how many the
//! corporate-action ledger explains (`stock-analysis adjust-breaks`).
//!
//! **Read only.** The canonical lake's D1 bars, the generation lineage that
//! tells migrated provider history from raw prints
//! (`stock_lake::price_basis::migration_lineage`), the committed
//! `corporate_actions.v1` layer-1 rows and the symbol master are read; nothing
//! is written to any lake. The kernel is the one every consumer will use
//! (`stock_data::adjust`): each instrument's series is put on the
//! back-adjusted basis as of one instant ([`stock_data::adjust::AsOf`], IDEAL
//! PIT by default) and compared with the stored series
//! ([`stock_data::adjust::explain_breaks`]):
//!
//! * a **stored break** = a close ratio no session can produce (the MEA-16
//!   rule, `edge::segments::is_series_break`), located as raw↔raw, migrated↔
//!   migrated, the migrated/raw **seam**, or next to a bar of unknown basis;
//! * **explained** = the adjusted view no longer cuts there (a factor accounts
//!   for it);
//! * **remaining** = still cut, by reason (`UNEXPLAINED_BREAK`, an action
//!   without a factor and its resolution status, `UNKNOWN_BASIS`,
//!   `VERIFIED_DATA_ERROR`);
//! * **flagged** = US breaks the view does not cut but flags (owner 2026-10-10,
//!   `stock_data::adjust::view` "Remaining breaks"): `PENDING_VERIFICATION` (no
//!   knowable fact-checked verdict) or `ACTION_NOT_IN_LEDGER` — each pending one
//!   is listed in [`BreakMeasure::pending`], the daily verification queue
//!   (`stock-analysis pending-breaks`, [`write_pending_parquet`]);
//! * **introduced** = a cut the stored series did not have — a factor that
//!   does not belong to that series (a wrong ticker mapping, a wrong ratio)
//!   shows up here first.
//!
//! One series never stops the market: a series whose view cannot be built (a
//! price past `i64` at the view's scale even on its own basis) is named in
//! [`BreakMeasure::failed_series`] and its stored breaks stay in the count as
//! remaining `VIEW_FAILED`. A chain of factors past the fixed-point range is not
//! a failure — the view cuts it (`FACTOR_OUT_OF_RANGE:<kind>`). Remaining
//! unexplained breaks are also placed by context ([`BreakContext`]) so a reader
//! can tell a missing ledger row from a session no factor can explain
//! (정리매매 at a delisting, a re-opening after a long halt).
//!
//! The D1 lake is keyed by the provider symbol (`id-scheme:raw`), the ledger by
//! the symbol-master id; a series is mapped by resolving its symbol at its last
//! bar. A series the master cannot place keeps its stored breaks in the count
//! and simply has no action to explain them (counted in
//! [`BreakMeasure::unmapped_series`]).
//!
//! The session calendar the KR ex-rights rule needs (the session before a
//! record date) is the market's realized session list in the loaded D1 data —
//! the union of every instrument's bar dates. That is a published schedule,
//! not a lookahead; past the last loaded session an action anchored only by a
//! record date stays `MISSING` (honestly).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::sync::Arc;

use arrow::array::{ArrayRef, Date32Array, Float64Array, StringArray, UInt32Array};
use arrow::datatypes::{DataType, Field, Schema};
use arrow::record_batch::RecordBatch;
use parquet::arrow::ArrowWriter;
use parquet::basic::{Compression, ZstdLevel};
use parquet::file::properties::WriterProperties;
use serde::Serialize;
use stock_data::adjust::{
    AsOf, BarBasis, BreakVerdict, CutReason, FactorStatus, FlagReason, PRICE_POLICY_RULE,
    PricePolicy, RESOLVE_RULE, RawAction, ResolveConfig, SeriesBar, adjust_series,
    assign_basis_received, explain_breaks,
};
use stock_data::bar::Bar;
use stock_data::edge::segments::{close_units, is_series_break};
use stock_domain::canonical::{CORPORATE_ACTIONS_DATASET, visit_corporate_action_rows};
use stock_domain::market::MarketId;
use stock_domain::numeric::Price;
use stock_lake::price_basis::{committed_periods, migration_lineage};
use stock_lake::reader::{Verify, read_partition};
use stock_symbol::resolver::{ResolveQuery, Resolver};

use crate::bars::{BARS_DATASET, BarsLoad, RawBar};
use crate::error::{AnalysisError, Result, invalid};
use crate::time::{date_label, date32, market_tz, session_date};

/// Version of this measurement (bump when a count changes meaning).
///
/// `2026-10-04.1`: `VIEW_FAILED` / `FACTOR_OUT_OF_RANGE:<kind>` reasons, per-series failure
/// instead of a failed run, the unexplained-break context (DAT-13d).
///
/// `2026-10-10.2`: the break verdicts are read with the ledger; a US break the view flags
/// instead of cutting is counted as `flagged` (no longer `remaining`), a knowable `REAL_MOVE`
/// verdict as `explained`, and each pending one is listed ([`BreakMeasure::pending`]).
pub const ADJUST_CHECK_RULE: &str = "adjust-breaks.2026-10-10.2";

/// Bars before a pending break the volume and traded-value multiples are taken over.
pub const PENDING_LOOKBACK_BARS: usize = 20;

/// One US break waiting for a fact-check: the view flags it
/// ([`FlagReason::PendingVerification`]) — no factor explains it and no verdict is knowable.
/// The multiples order the queue (**priority only** — a verdict comes from the evidence,
/// never from these numbers, owner 2026-10-10).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PendingBreak {
    /// Symbol of the D1 series.
    pub symbol: String,
    /// Symbol-master id, when the series was mapped.
    pub instrument_id: Option<String>,
    /// Session of the bar after the break (`Date32`).
    pub session: i32,
    /// Its `YYYY-MM-DD`.
    pub session_date: String,
    /// Stored close ratio to the previous bar.
    pub close_ratio: f64,
    /// The previous bar's stored close.
    pub prev_close: f64,
    /// The bar's stored close.
    pub close: f64,
    /// The previous bar's `source_id`.
    pub prev_source: String,
    /// The bar's `source_id`.
    pub source: String,
    /// The bar's volume over the mean of the [`PENDING_LOOKBACK_BARS`] bars before it.
    pub vol_x20: Option<f64>,
    /// The bar's close × volume over the same mean.
    pub tv_x20: Option<f64>,
    /// Where it sits ([`BreakContext`]).
    pub context: String,
    /// raw / migrated / seam / unknown.
    pub place: String,
}

/// Where a stored break sits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub enum BreakPlace {
    /// Both bars are exchange prints.
    Raw,
    /// Both bars are migrated provider history.
    Migrated,
    /// One migrated bar, one raw bar.
    Seam,
    /// A bar of unknown basis on either side.
    Unknown,
}

impl BreakPlace {
    fn of(left: BarBasis, right: BarBasis) -> BreakPlace {
        match (left, right) {
            (BarBasis::Unknown, _) | (_, BarBasis::Unknown) => BreakPlace::Unknown,
            (BarBasis::Raw, BarBasis::Raw) => BreakPlace::Raw,
            (a, b) if a.adjusted_through().is_some() && b.adjusted_through().is_some() => {
                BreakPlace::Migrated
            }
            _ => BreakPlace::Seam,
        }
    }

    const fn code(self) -> &'static str {
        match self {
            BreakPlace::Raw => "raw",
            BreakPlace::Migrated => "migrated",
            BreakPlace::Seam => "seam",
            BreakPlace::Unknown => "unknown",
        }
    }
}

/// Counts by [`BreakPlace`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct PlaceCounts {
    /// Every place.
    pub total: usize,
    /// raw↔raw.
    pub raw: usize,
    /// migrated↔migrated.
    pub migrated: usize,
    /// migrated↔raw.
    pub seam: usize,
    /// Next to a bar of unknown basis.
    pub unknown: usize,
}

impl PlaceCounts {
    fn add(&mut self, place: BreakPlace) {
        self.total += 1;
        match place {
            BreakPlace::Raw => self.raw += 1,
            BreakPlace::Migrated => self.migrated += 1,
            BreakPlace::Seam => self.seam += 1,
            BreakPlace::Unknown => self.unknown += 1,
        }
    }
}

/// One break named for a reader to look up.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct BreakSample {
    /// Symbol of the D1 series.
    pub symbol: String,
    /// Symbol-master id, when the series was mapped.
    pub instrument_id: Option<String>,
    /// Session date of the bar after the break.
    pub date: String,
    /// Stored close ratio to the previous bar.
    pub close_ratio: f64,
    /// Where it sits.
    pub place: BreakPlace,
    /// Cut reason (remaining / introduced) or `EXPLAINED`.
    pub reason: String,
}

/// The measurement of one market.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct BreakMeasure {
    /// [`ADJUST_CHECK_RULE`].
    pub rule: String,
    /// `stock_data::adjust` price-policy rule.
    pub price_policy_rule: String,
    /// `stock_data::adjust` resolution rule.
    pub resolve_rule: String,
    /// `KR` / `US`.
    pub market: String,
    /// The view's market date.
    pub as_of_date: String,
    /// D1 series read.
    pub series: usize,
    /// Series mapped to a symbol-master id.
    pub mapped_series: usize,
    /// Series the master could not place (their breaks stay in the count).
    pub unmapped_series: usize,
    /// Bars read (after the as-of filter).
    pub bars: usize,
    /// Stored bars not yet available at the view instant (left out).
    pub bars_not_yet_available: usize,
    /// Stored bars whose label falls on a session date another bar of the series already has
    /// (the later label is kept — two labels for one session is a lake defect worth a look).
    pub bars_same_session: usize,
    /// Sessions in the calendar used.
    pub sessions: usize,
    /// Stored breaks.
    pub stored_breaks: PlaceCounts,
    /// Stored breaks a factor explains.
    pub explained: PlaceCounts,
    /// `explained.total / stored_breaks.total` (0 when there is none).
    pub explained_ratio: f64,
    /// Stored breaks by the year of the bar after them (`YYYY` → count) — what a source with a
    /// bounded history (Massive Basic = 2 years) can reach at most.
    pub stored_by_year: BTreeMap<String, usize>,
    /// Explained breaks by year.
    pub explained_by_year: BTreeMap<String, usize>,
    /// Remaining stored breaks by cut reason.
    pub remaining_by_reason: BTreeMap<String, usize>,
    /// Cuts the stored series did not have, by reason.
    pub introduced_by_reason: BTreeMap<String, usize>,
    /// Layer-1 rows of the market's ledger.
    pub ledger_rows: usize,
    /// Ledger rows whose instrument is one of the mapped series.
    pub ledger_rows_on_series: usize,
    /// Resolved actions on the series, `<kind>/<status>` → count.
    pub actions_by_kind_status: BTreeMap<String, usize>,
    /// Actions without a factor, `<kind>/<status>: <reason>` → count (what is
    /// missing, conflicting or unsupported, by cause).
    pub actions_without_factor_by_reason: BTreeMap<String, usize>,
    /// Actions whose factor moved at least one bar.
    pub applied_actions: usize,
    /// Actions with no effective date the view could place.
    pub unplaced_actions: usize,
    /// Series with migrated bars adjusted past the view's last date.
    pub lookahead_risk_series: usize,
    /// Series whose view could not be built (their stored breaks are counted, as remaining
    /// `VIEW_FAILED`): symbol → error. One series never aborts the market.
    pub failed_series: BTreeMap<String, String>,
    /// Remaining `UNEXPLAINED_BREAK`s by where they sit ([`BreakContext`]) — what the ledger
    /// can and cannot be expected to explain.
    pub unexplained_by_context: BTreeMap<String, usize>,
    /// Break verdicts read with the ledger.
    pub verdict_rows: usize,
    /// Knowable verdicts the views applied at a remaining break, by verdict.
    pub verdicts_applied: BTreeMap<String, usize>,
    /// Stored breaks the view flags instead of cutting, by flag (US).
    pub flagged_by_reason: BTreeMap<String, usize>,
    /// Every `PENDING_VERIFICATION` break, by symbol then session — the verification queue
    /// (written by `pending-breaks`, not into this JSON).
    #[serde(skip)]
    pub pending: Vec<PendingBreak>,
    /// First breaks of each kind, by symbol then date.
    pub samples: BTreeMap<String, Vec<BreakSample>>,
    /// First actions without a factor per `<kind>/<status>: <reason>`, by symbol.
    pub action_samples: BTreeMap<String, Vec<ActionSample>>,
}

/// One action without a factor, named for a reader to look up.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ActionSample {
    /// Symbol of the D1 series.
    pub symbol: String,
    /// Symbol-master id.
    pub instrument_id: String,
    /// Ex-date, if placed.
    pub ex_date: Option<String>,
    /// Record date, if stated.
    pub record_date: Option<String>,
    /// Contributing sources.
    pub sources: Vec<String>,
    /// Contributing rows.
    pub rows: Vec<String>,
    /// For an action placed in the series: the bar on the session before its ex-date
    /// (`<date> <RAW|MIGRATED|UNKNOWN>`), or `NO_BAR (last bar <date> <basis>)` when the series
    /// has none there.
    pub cum_bar: Option<String>,
}

/// Where a remaining unexplained break sits — a diagnostic of the measurement, first match
/// wins (the window sizes are this rule's, `ADJUST_CHECK_RULE`):
///
/// * `SERIES_END` — within the last [`END_WINDOW_BARS`] bars of a series that ends before the
///   market's last session (a delisting: KRX 정리매매 trades without a price limit);
/// * `AFTER_GAP` — the bar before is more than [`GAP_CALENDAR_DAYS`] calendar days earlier (a
///   resumption after a long halt: the reference price can be reset);
/// * `NEAR_ACTION` — an as-of action of the instrument (any status) is anchored within
///   [`NEAR_ACTION_DAYS`] calendar days;
/// * `SERIES_START` — within the first [`START_WINDOW_BARS`] bars of the series;
/// * `OTHER`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum BreakContext {
    /// Last bars of an ended series.
    SeriesEnd,
    /// After a long gap.
    AfterGap,
    /// An action nearby.
    NearAction,
    /// First bars of a series.
    SeriesStart,
    /// None of the above.
    Other,
}

impl BreakContext {
    /// Stable code.
    pub const fn code(self) -> &'static str {
        match self {
            BreakContext::SeriesEnd => "SERIES_END",
            BreakContext::AfterGap => "AFTER_GAP",
            BreakContext::NearAction => "NEAR_ACTION",
            BreakContext::SeriesStart => "SERIES_START",
            BreakContext::Other => "OTHER",
        }
    }
}

/// [`BreakContext::SeriesEnd`] window.
pub const END_WINDOW_BARS: usize = 10;
/// [`BreakContext::AfterGap`] threshold.
pub const GAP_CALENDAR_DAYS: i32 = 14;
/// [`BreakContext::NearAction`] window.
pub const NEAR_ACTION_DAYS: i32 = 30;
/// [`BreakContext::SeriesStart`] window.
pub const START_WINDOW_BARS: usize = 5;

fn basis_code(basis: BarBasis) -> &'static str {
    match basis {
        BarBasis::Raw => "RAW",
        BarBasis::AdjustedThrough(_) | BarBasis::AdjustedTotalReturnThrough(_) => "MIGRATED",
        BarBasis::Unknown => "UNKNOWN",
    }
}

/// [`ActionSample::cum_bar`].
fn cum_bar_note(bars: &[SeriesBar], sessions: &[i32], ex: i32) -> String {
    let index = bars.partition_point(|bar| bar.date < ex);
    let Some(last) = index.checked_sub(1).map(|i| bars[i]) else {
        return "NO_BAR (none before)".to_string();
    };
    match stock_data::adjust::previous_session(sessions, ex) {
        Some(session) if session == last.date => {
            format!("{} {}", date_label(last.date), basis_code(last.basis))
        }
        _ => format!(
            "NO_BAR (last bar {} {})",
            date_label(last.date),
            basis_code(last.basis)
        ),
    }
}

fn break_context(
    bars: &[SeriesBar],
    i: usize,
    anchors: &[i32],
    last_session: Option<i32>,
) -> BreakContext {
    let day = bars[i].date;
    let ended = bars
        .last()
        .zip(last_session)
        .is_some_and(|(last, session)| last.date < session);
    if ended && bars.len() - i <= END_WINDOW_BARS {
        BreakContext::SeriesEnd
    } else if day - bars[i - 1].date > GAP_CALENDAR_DAYS {
        BreakContext::AfterGap
    } else if anchors
        .iter()
        .any(|anchor| (anchor - day).abs() <= NEAR_ACTION_DAYS)
    {
        BreakContext::NearAction
    } else if i <= START_WINDOW_BARS {
        BreakContext::SeriesStart
    } else {
        BreakContext::Other
    }
}

/// Inputs of [`measure`] other than the bars.
pub struct MeasureInputs<'a> {
    /// Market.
    pub market: MarketId,
    /// Source id → migrated provider history (`Some(true)`), raw print
    /// (`Some(false)`), cannot tell (`None`).
    pub migrated: &'a dyn Fn(&str) -> Option<bool>,
    /// `(symbol, last bar ts_ns)` → symbol-master id.
    pub instrument_of: &'a dyn Fn(&str, i64) -> Option<String>,
    /// The market's layer-1 rows.
    pub actions: &'a [RawAction],
    /// The market's break verdicts (`break_verdicts.v1`).
    pub verdicts: &'a [BreakVerdict],
    /// The view instant.
    pub as_of: AsOf,
    /// Resolution priors.
    pub config: ResolveConfig,
    /// Samples kept per kind.
    pub sample_limit: usize,
}

fn kernel_bar(raw: &RawBar) -> Result<Bar> {
    let price = |value: i64| Price::new(value, raw.scale).map_err(|e| invalid(e.to_string()));
    Bar::new(
        raw.ts_ns,
        price(raw.open)?,
        price(raw.high)?,
        price(raw.low)?,
        price(raw.close)?,
        raw.volume,
    )
    .map_err(|e| invalid(format!("bar {}: {e}", raw.ts_ns)))
}

fn cut_code(reason: &CutReason) -> String {
    match reason {
        CutReason::UnknownBasis => "UNKNOWN_BASIS".to_string(),
        CutReason::ActionWithoutFactor { kind, status, .. } => {
            format!("ACTION_WITHOUT_FACTOR:{}:{status}", kind.code())
        }
        CutReason::UnexplainedBreak => "UNEXPLAINED_BREAK".to_string(),
        CutReason::VerifiedDataError { .. } => "VERIFIED_DATA_ERROR".to_string(),
        CutReason::VerifiedIdentityChange { .. } => "VERIFIED_IDENTITY_CHANGE".to_string(),
        CutReason::FactorOutOfRange { kind, .. } => {
            format!("FACTOR_OUT_OF_RANGE:{}", kind.code())
        }
    }
}

/// `values[i]` over the mean of the up to `PENDING_LOOKBACK_BARS` values before it (`None`
/// when there is none, or their mean is not positive).
fn multiple(values: &[f64], i: usize) -> Option<f64> {
    let before = &values[i.saturating_sub(PENDING_LOOKBACK_BARS)..i];
    if before.is_empty() {
        return None;
    }
    let mean = before.iter().sum::<f64>() / before.len() as f64;
    (mean > 0.0 && values[i].is_finite())
        .then(|| values[i] / mean)
        .filter(|x| x.is_finite())
}

/// The stored breaks of `bars` (the stored series has no factor between its bars: the
/// reference price is the previous stored close) — what [`explain_breaks`] counts, for a
/// series whose view could not be built.
fn stored_breaks(bars: &[SeriesBar], market: MarketId) -> Vec<usize> {
    let kr = market == MarketId::Kr;
    (1..bars.len())
        .filter(|&i| {
            is_series_break(
                kr,
                bars[i].bar.ts_ns(),
                close_units(&bars[i - 1].bar),
                close_units(&bars[i].bar),
                false,
            )
        })
        .collect()
}

/// Measures every series of `load` against the ledger.
pub fn measure(load: &BarsLoad, inputs: &MeasureInputs<'_>) -> Result<BreakMeasure> {
    let tz = market_tz(inputs.market.code())?;
    let day_of = |raw: &RawBar| -> Result<i32> {
        session_date(tz, raw.ts_ns)
            .map(date32)
            .ok_or_else(|| invalid(format!("bar label {} has no session date", raw.ts_ns)))
    };
    let mut symbols: Vec<&String> = load.series.keys().collect();
    symbols.sort();

    // The realized session calendar of the loaded market.
    let mut sessions: BTreeSet<i32> = BTreeSet::new();
    for series in load.series.values() {
        for raw in series {
            if raw.available_ns <= inputs.as_of.at_ns {
                sessions.insert(day_of(raw)?);
            }
        }
    }
    let sessions: Vec<i32> = sessions.into_iter().collect();

    let mut by_instrument: HashMap<&str, Vec<RawAction>> = HashMap::new();
    for action in inputs.actions {
        by_instrument
            .entry(action.instrument_id.as_str())
            .or_default()
            .push(action.clone());
    }
    let mut verdicts_of: HashMap<&str, Vec<BreakVerdict>> = HashMap::new();
    for verdict in inputs.verdicts {
        verdicts_of
            .entry(verdict.instrument_id.as_str())
            .or_default()
            .push(verdict.clone());
    }
    let no_verdict: Vec<BreakVerdict> = Vec::new();

    let mut out = BreakMeasure {
        rule: ADJUST_CHECK_RULE.to_string(),
        price_policy_rule: PRICE_POLICY_RULE.to_string(),
        resolve_rule: RESOLVE_RULE.to_string(),
        market: inputs.market.code().to_string(),
        as_of_date: date_label(inputs.as_of.market_date),
        sessions: sessions.len(),
        ledger_rows: inputs.actions.len(),
        verdict_rows: inputs.verdicts.len(),
        ..BreakMeasure::default()
    };
    let mut matched_instruments: BTreeSet<String> = BTreeSet::new();
    let policy = PricePolicy::back_adjusted();
    let empty: Vec<RawAction> = Vec::new();
    for symbol in symbols {
        // One bar per session date, readable at the view instant.
        let mut kept: Vec<(i32, &RawBar)> = Vec::new();
        for raw in &load.series[symbol] {
            if raw.available_ns > inputs.as_of.at_ns {
                out.bars_not_yet_available += 1;
                continue;
            }
            let day = day_of(raw)?;
            match kept.last_mut() {
                Some(last) if last.0 == day => {
                    out.bars_same_session += 1;
                    *last = (day, raw);
                }
                _ => kept.push((day, raw)),
            }
        }
        if kept.is_empty() {
            continue;
        }
        out.series += 1;
        out.bars += kept.len();
        let dates: Vec<i32> = kept.iter().map(|(day, _)| *day).collect();
        let sources: Vec<&str> = kept
            .iter()
            .map(|(_, raw)| {
                load.sources
                    .get(usize::from(raw.source))
                    .map_or("", String::as_str)
            })
            .collect();
        // A migrated source is adjusted through the later of its last bar and the day it
        // was received (`assign_basis_received`).
        let received: Vec<i32> = kept
            .iter()
            .map(|(day, raw)| session_date(tz, raw.available_ns).map_or(*day, date32))
            .collect();
        let basis = assign_basis_received(&dates, &sources, &received, inputs.migrated);
        let mut bars = Vec::with_capacity(kept.len());
        for ((day, raw), basis) in kept.iter().zip(&basis) {
            bars.push(SeriesBar {
                date: *day,
                bar: kernel_bar(raw)?,
                basis: *basis,
            });
        }
        let last_ts = kept.last().map_or(0, |(_, raw)| raw.ts_ns);
        let instrument = (inputs.instrument_of)(symbol, last_ts);
        match &instrument {
            Some(id) => {
                out.mapped_series += 1;
                matched_instruments.insert(id.clone());
            }
            None => out.unmapped_series += 1,
        }
        let key = instrument.clone().unwrap_or_else(|| symbol.clone());
        let rows = instrument
            .as_deref()
            .and_then(|id| by_instrument.get(id))
            .unwrap_or(&empty);
        let verdicts = instrument
            .as_deref()
            .and_then(|id| verdicts_of.get(id))
            .unwrap_or(&no_verdict);
        let view = match adjust_series(
            &key,
            inputs.market,
            &bars,
            rows,
            verdicts,
            &inputs.as_of,
            &sessions,
            &policy,
            &inputs.config,
        ) {
            Ok(view) => view,
            Err(error) => {
                // One series never aborts the market: its stored breaks stay in the count.
                out.failed_series.insert(symbol.clone(), error.to_string());
                for i in stored_breaks(&bars, inputs.market) {
                    out.stored_breaks
                        .add(BreakPlace::of(bars[i - 1].basis, bars[i].basis));
                    *out.stored_by_year
                        .entry(date_label(bars[i].date).chars().take(4).collect())
                        .or_default() += 1;
                    *out.remaining_by_reason
                        .entry("VIEW_FAILED".to_string())
                        .or_default() += 1;
                }
                continue;
            }
        };
        let report = explain_breaks(&bars, &view);
        let anchors: Vec<i32> = view.actions.iter().filter_map(|a| a.anchor()).collect();

        if view.lookahead_risk {
            out.lookahead_risk_series += 1;
        }
        out.applied_actions += view.applied.len();
        out.unplaced_actions += view.unplaced.len();
        for action in &view.actions {
            *out.actions_by_kind_status
                .entry(format!("{}/{}", action.kind.code(), action.status.code()))
                .or_default() += 1;
            let reason = match &action.status {
                FactorStatus::Conflicted { fields } => Some(fields.join(",")),
                FactorStatus::Missing { reason }
                | FactorStatus::Unsupported { reason }
                | FactorStatus::NotApplicable { reason }
                | FactorStatus::OutOfRange { reason } => Some(reason.clone()),
                FactorStatus::Agreed { .. } | FactorStatus::SingleSource => None,
            };
            if let Some(reason) = reason {
                let key = format!("{}/{}: {reason}", action.kind.code(), action.status.code());
                *out.actions_without_factor_by_reason
                    .entry(key.clone())
                    .or_default() += 1;
                if action.status.breaks_basis() {
                    let list = out.action_samples.entry(key).or_default();
                    if list.len() < inputs.sample_limit {
                        list.push(ActionSample {
                            symbol: symbol.clone(),
                            instrument_id: action.instrument_id.clone(),
                            ex_date: action.ex_date.map(date_label),
                            record_date: action.record_date.map(date_label),
                            sources: action.sources.clone(),
                            rows: action.rows.iter().map(|(id, _)| id.clone()).collect(),
                            cum_bar: action.ex_date.map(|ex| cum_bar_note(&bars, &sessions, ex)),
                        });
                    }
                }
            }
        }

        let ratio_at = |i: usize| -> f64 {
            let prev = bars[i - 1].bar.close().raw() as f64
                * 10f64.powi(i32::from(bars[i].bar.price_scale()));
            let next = bars[i].bar.close().raw() as f64
                * 10f64.powi(i32::from(bars[i - 1].bar.price_scale()));
            if prev > 0.0 { next / prev } else { f64::NAN }
        };
        let sample = |kind: &str, i: usize, reason: String, out: &mut BreakMeasure| {
            let list = out.samples.entry(kind.to_string()).or_default();
            if list.len() < inputs.sample_limit {
                list.push(BreakSample {
                    symbol: symbol.clone(),
                    instrument_id: instrument.clone(),
                    date: date_label(bars[i].date),
                    close_ratio: ratio_at(i),
                    place: BreakPlace::of(bars[i - 1].basis, bars[i].basis),
                    reason,
                });
            }
        };
        let year = |i: usize| date_label(bars[i].date).chars().take(4).collect::<String>();
        for &i in &report.stored_breaks {
            out.stored_breaks
                .add(BreakPlace::of(bars[i - 1].basis, bars[i].basis));
            *out.stored_by_year.entry(year(i)).or_default() += 1;
        }
        for &i in &report.explained {
            out.explained
                .add(BreakPlace::of(bars[i - 1].basis, bars[i].basis));
            *out.explained_by_year.entry(year(i)).or_default() += 1;
            sample("explained", i, "EXPLAINED".to_string(), &mut out);
        }
        for (i, reason) in &report.remaining {
            let mut code = cut_code(reason);
            *out.remaining_by_reason.entry(code.clone()).or_default() += 1;
            if *reason == CutReason::UnexplainedBreak {
                let context = break_context(&bars, *i, &anchors, sessions.last().copied());
                *out.unexplained_by_context
                    .entry(context.code().to_string())
                    .or_default() += 1;
                code = format!("{code}:{}", context.code());
            }
            let place = BreakPlace::of(bars[i - 1].basis, bars[*i].basis);
            sample(&format!("remaining_{}", place.code()), *i, code, &mut out);
        }
        for (i, reason) in &report.introduced {
            let code = cut_code(reason);
            *out.introduced_by_reason.entry(code.clone()).or_default() += 1;
            sample("introduced", *i, code, &mut out);
        }
        for verdict in &view.verdicts {
            *out.verdicts_applied
                .entry(verdict.kind.code().to_string())
                .or_default() += 1;
        }
        let volumes: Vec<f64> = bars.iter().map(|b| b.bar.volume() as f64).collect();
        let values: Vec<f64> = bars
            .iter()
            .map(|b| close_units(&b.bar) * b.bar.volume() as f64)
            .collect();
        for (i, reason) in &report.flagged {
            let code = reason.code().to_string();
            *out.flagged_by_reason.entry(code.clone()).or_default() += 1;
            sample("flagged", *i, code, &mut out);
            if *reason != FlagReason::PendingVerification {
                continue;
            }
            let context = break_context(&bars, *i, &anchors, sessions.last().copied());
            out.pending.push(PendingBreak {
                symbol: symbol.clone(),
                instrument_id: instrument.clone(),
                session: bars[*i].date,
                session_date: date_label(bars[*i].date),
                close_ratio: ratio_at(*i),
                prev_close: close_units(&bars[i - 1].bar),
                close: close_units(&bars[*i].bar),
                prev_source: sources[i - 1].to_string(),
                source: sources[*i].to_string(),
                vol_x20: multiple(&volumes, *i),
                tv_x20: multiple(&values, *i),
                context: context.code().to_string(),
                place: BreakPlace::of(bars[i - 1].basis, bars[*i].basis)
                    .code()
                    .to_string(),
            });
        }
    }
    out.ledger_rows_on_series = inputs
        .actions
        .iter()
        .filter(|row| matched_instruments.contains(&row.instrument_id))
        .count();
    out.explained_ratio = if out.stored_breaks.total == 0 {
        0.0
    } else {
        out.explained.total as f64 / out.stored_breaks.total as f64
    };
    Ok(out)
}

/// Writes `pending` (one market's verification queue, [`PendingBreak`]) as one Parquet file at
/// `path`, highest traded-value multiple first (`priority` = 1, 2, … — an order for the
/// checker, never a verdict). Written to `<path>.tmp` and renamed, so a reader never sees a
/// half-written queue.
pub fn write_pending_parquet(
    pending: &[PendingBreak],
    market: &str,
    as_of_date: &str,
    path: &Path,
) -> Result<()> {
    let mut order: Vec<&PendingBreak> = pending.iter().collect();
    order.sort_by(|a, b| {
        let key = |p: &PendingBreak| p.tv_x20.unwrap_or(f64::NEG_INFINITY);
        key(b)
            .total_cmp(&key(a))
            .then_with(|| (a.session, &a.symbol).cmp(&(b.session, &b.symbol)))
    });
    let schema = Arc::new(Schema::new(vec![
        Field::new("market", DataType::Utf8, false),
        Field::new("priority", DataType::UInt32, false),
        Field::new("symbol", DataType::Utf8, false),
        Field::new("instrument_id", DataType::Utf8, true),
        Field::new("session_date", DataType::Date32, false),
        Field::new("close_ratio", DataType::Float64, false),
        Field::new("prev_close", DataType::Float64, false),
        Field::new("close", DataType::Float64, false),
        Field::new("prev_source", DataType::Utf8, false),
        Field::new("source", DataType::Utf8, false),
        Field::new("vol_x20", DataType::Float64, true),
        Field::new("tv_x20", DataType::Float64, true),
        Field::new("context", DataType::Utf8, false),
        Field::new("place", DataType::Utf8, false),
    ]));
    let n = order.len();
    let columns: Vec<ArrayRef> = vec![
        Arc::new(StringArray::from(vec![market; n])),
        Arc::new(UInt32Array::from_iter_values(
            (1..=n).map(|p| u32::try_from(p).unwrap_or(u32::MAX)),
        )),
        Arc::new(StringArray::from_iter_values(
            order.iter().map(|p| p.symbol.as_str()),
        )),
        Arc::new(
            order
                .iter()
                .map(|p| p.instrument_id.as_deref())
                .collect::<StringArray>(),
        ),
        Arc::new(Date32Array::from_iter_values(
            order.iter().map(|p| p.session),
        )),
        Arc::new(Float64Array::from_iter_values(
            order.iter().map(|p| p.close_ratio),
        )),
        Arc::new(Float64Array::from_iter_values(
            order.iter().map(|p| p.prev_close),
        )),
        Arc::new(Float64Array::from_iter_values(
            order.iter().map(|p| p.close),
        )),
        Arc::new(StringArray::from_iter_values(
            order.iter().map(|p| p.prev_source.as_str()),
        )),
        Arc::new(StringArray::from_iter_values(
            order.iter().map(|p| p.source.as_str()),
        )),
        Arc::new(Float64Array::from(
            order.iter().map(|p| p.vol_x20).collect::<Vec<_>>(),
        )),
        Arc::new(Float64Array::from(
            order.iter().map(|p| p.tv_x20).collect::<Vec<_>>(),
        )),
        Arc::new(StringArray::from_iter_values(
            order.iter().map(|p| p.context.as_str()),
        )),
        Arc::new(StringArray::from_iter_values(
            order.iter().map(|p| p.place.as_str()),
        )),
    ];
    let batch =
        RecordBatch::try_new(schema.clone(), columns).map_err(|e| invalid(e.to_string()))?;
    let props = WriterProperties::builder()
        .set_compression(Compression::ZSTD(ZstdLevel::default()))
        .set_key_value_metadata(Some(vec![
            parquet::file::metadata::KeyValue::new(
                "adjust_check_rule".to_string(),
                ADJUST_CHECK_RULE.to_string(),
            ),
            parquet::file::metadata::KeyValue::new(
                "price_policy_rule".to_string(),
                PRICE_POLICY_RULE.to_string(),
            ),
            parquet::file::metadata::KeyValue::new("as_of".to_string(), as_of_date.to_string()),
        ]))
        .build();
    let tmp = path.with_extension("parquet.tmp");
    let file =
        std::fs::File::create(&tmp).map_err(|e| invalid(format!("{}: {e}", tmp.display())))?;
    let mut writer =
        ArrowWriter::try_new(file, schema, Some(props)).map_err(|e| invalid(e.to_string()))?;
    writer.write(&batch).map_err(|e| invalid(e.to_string()))?;
    writer.close().map_err(|e| invalid(e.to_string()))?;
    std::fs::rename(&tmp, path).map_err(|e| invalid(format!("{}: {e}", path.display())))?;
    Ok(())
}

/// Every layer-1 row of `corporate_actions/market=<M>/period=*`, read through
/// the verified reader and the dataset's own row rules. A quarantined file is
/// an error: a short ledger would read as "no action".
pub fn load_actions(root: &Path, market: MarketId) -> Result<Vec<RawAction>> {
    let mut out = Vec::new();
    for partition in committed_periods(root, CORPORATE_ACTIONS_DATASET, market.code())? {
        let outcome = read_partition(root, CORPORATE_ACTIONS_DATASET, &partition, Verify::Sha256)?;
        if !outcome.quarantined.is_empty() {
            return Err(AnalysisError::Corrupt(format!(
                "{CORPORATE_ACTIONS_DATASET}/{partition} generation {} has {} unverified file(s)",
                outcome.generation,
                outcome.quarantined.len()
            )));
        }
        for batch in &outcome.batches {
            let mut failure: Option<String> = None;
            visit_corporate_action_rows(batch, |row| {
                match RawAction::from_row(row) {
                    Ok(Some(action)) => out.push(action),
                    Ok(None) => {}
                    Err(err) => {
                        failure.get_or_insert_with(|| format!("{}: {err}", row.action_row_id));
                    }
                }
                Ok(())
            })
            .map_err(|e| invalid(format!("{partition}: {e}")))?;
            if let Some(reason) = failure {
                return Err(invalid(format!("{partition}: {reason}")));
            }
        }
    }
    Ok(out)
}

/// Migrated-history sources of the loaded D1 months: the union of every
/// month's migration lineage (the sources its migration generations
/// introduced — raw rows a migration generation carried stay raw). `unreadable`
/// lists months whose lineage could not be read — a migration generation, the
/// generation before one, or a legacy entry no readable migration generation
/// introduced (their non-migrated sources become unknown).
pub fn migrated_sources(
    root: &Path,
    market: MarketId,
    months: &[String],
) -> Result<(BTreeSet<String>, Vec<String>)> {
    let mut sources = BTreeSet::new();
    let mut unreadable = Vec::new();
    for month in months {
        let partition = format!("market={}/tf=D1/{month}", market.code());
        let lineage = migration_lineage(root, BARS_DATASET, &partition)?;
        sources.extend(lineage.migrated_sources.iter().cloned());
        for (generation, reason) in &lineage.unreadable {
            unreadable.push(format!("{partition} generation {generation}: {reason}"));
        }
    }
    Ok((sources, unreadable))
}

/// A symbol → id function over the market's committed symbol master
/// (`provider` naming, any venue, at the series' last bar).
pub fn master_lookup(
    root: &Path,
    market: MarketId,
    provider: &str,
) -> Result<impl Fn(&str, i64) -> Option<String>> {
    let master = stock_symbol::arrow_io::load_committed(root, market)
        .map_err(|e| invalid(format!("symbol master {}: {e}", market.code())))?;
    let provider = provider.to_string();
    Ok(move |symbol: &str, at_ns: i64| {
        master
            .resolve(&ResolveQuery::any_venue(&provider, symbol, at_ns))
            .instrument()
            .map(|id| id.as_str().to_string())
    })
}
