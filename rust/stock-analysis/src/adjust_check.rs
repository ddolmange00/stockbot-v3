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
//!   without a factor and its resolution status, `UNKNOWN_BASIS`);
//! * **introduced** = a cut the stored series did not have — a factor that
//!   does not belong to that series (a wrong ticker mapping, a wrong ratio)
//!   shows up here first.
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

use serde::Serialize;
use stock_data::adjust::{
    AsOf, BarBasis, CutReason, FactorStatus, PRICE_POLICY_RULE, PricePolicy, RESOLVE_RULE,
    RawAction, ResolveConfig, SeriesBar, adjust_series, assign_basis_received, explain_breaks,
};
use stock_data::bar::Bar;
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
pub const ADJUST_CHECK_RULE: &str = "adjust-breaks.2026-10-03.2";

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
            (BarBasis::AdjustedThrough(_), BarBasis::AdjustedThrough(_)) => BreakPlace::Migrated,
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
    /// First breaks of each kind, by symbol then date.
    pub samples: BTreeMap<String, Vec<BreakSample>>,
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
    }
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

    let mut out = BreakMeasure {
        rule: ADJUST_CHECK_RULE.to_string(),
        price_policy_rule: PRICE_POLICY_RULE.to_string(),
        resolve_rule: RESOLVE_RULE.to_string(),
        market: inputs.market.code().to_string(),
        as_of_date: date_label(inputs.as_of.market_date),
        sessions: sessions.len(),
        ledger_rows: inputs.actions.len(),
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
        let view = adjust_series(
            &key,
            inputs.market,
            &bars,
            rows,
            &inputs.as_of,
            &sessions,
            &policy,
            &inputs.config,
        )
        .map_err(|e| invalid(format!("{symbol}: {e}")))?;
        let report = explain_breaks(&bars, &view);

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
                | FactorStatus::NotApplicable { reason } => Some(reason.clone()),
                FactorStatus::Agreed { .. } | FactorStatus::SingleSource => None,
            };
            if let Some(reason) = reason {
                *out.actions_without_factor_by_reason
                    .entry(format!(
                        "{}/{}: {reason}",
                        action.kind.code(),
                        action.status.code()
                    ))
                    .or_default() += 1;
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
            let code = cut_code(reason);
            *out.remaining_by_reason.entry(code.clone()).or_default() += 1;
            let place = BreakPlace::of(bars[i - 1].basis, bars[*i].basis);
            sample(&format!("remaining_{}", place.code()), *i, code, &mut out);
        }
        for (i, reason) in &report.introduced {
            let code = cut_code(reason);
            *out.introduced_by_reason.entry(code.clone()).or_default() += 1;
            sample("introduced", *i, code, &mut out);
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
