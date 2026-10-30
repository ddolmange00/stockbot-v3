//! The price basis a daily series is read on by the MEA-16 edge statistics
//! ([`crate::edge`]) and the S04 grade (`stock-host` `composition/derive_grade.rs`)
//! — the DAT-13 consumer switch (`stock_data::adjust`).
//!
//! Before DAT-13 a consumer cut a series wherever its close ratio was one no
//! session can produce (`stock_data::edge::segments::series_segments`: a split
//! is a break) and read the stretches between. Now it reads the series'
//! **back-adjusted view as of its own instant** ([`view`]) and cuts only where
//! that view still cuts (`AdjustedSeries::segments`): a break a factor knowable
//! at the instant explains joins its two sides into one continuous series; one
//! nothing explains (an action without a factor, a basis nobody can tell, a
//! close ratio no session can produce after adjustment) is still a cut.
//!
//! # Inputs
//!
//! | input | from |
//! |---|---|
//! | layer-1 rows | `corporate_actions.v1` `RAW_EVENT` rows of the market, every committed year partition ([`read_corporate_actions`]), keyed by the symbol master's canonical id |
//! | break verdicts | `break_verdicts.v1` rows of the market, every committed year partition ([`read_break_verdicts`]), keyed by the canonical id: what a fact-check found at a US break no factor explains (owner 2026-10-10, `stock_data::adjust::view` "Remaining breaks") |
//! | ticker ↔ id | the symbol master (`symbol_master.v1`): the venue tickers each id printed under, with their windows — the lake's `D1` lanes are raw tickers (`id-scheme:raw`), so a lane takes the rows of the id whose window covers its last bar ([`Ledger::for_ticker`]) |
//! | bar basis | per bar, its row's `source_id` against the migration lineage of the `D1` partitions ([`BasisLineage`], `stock_lake::price_basis`) — needed only for a lane with rows |
//! | sessions | the market's session dates, from the caller's calendar (or the board's own dates, [`observed_sessions`]) |
//! | the instant | the consumer's, on the `DELIVERY` clock ([`as_of`]): a factor counts once this system had received it, never from its ex-date |
//!
//! A lane the ledger has no row for is read on the raw basis: with no action
//! there is nothing to apply and nothing to undo, so its basis cannot matter.
//! Its verdicts still reach it (by the same ticker windows): a US lane is never
//! cut at a break nothing explains — it is flagged pending — unless a knowable
//! `DATA_ERROR` verdict says the bar is wrong. A [`Ledger`] carries both, so
//! every consumer that reads a view reads the verdicts with it.
//! A lane **with** rows whose bars' basis the caller cannot state is read on an
//! unknown basis — every bar a cut, never a factor applied twice.
//!
//! # The policy
//!
//! [`POLICY`] = back-adjusted, **no extra decimals**: the view stays on the
//! bars' own tick scale. With no knowable factor every multiplier is one, so
//! the view *is* the stored series bit for bit and its cuts are exactly the
//! MEA-16 price breaks — a consumer's output does not move while the ledger is
//! empty. A factor rounds a back-adjusted price half-even to the tick (as a
//! provider's adjusted series is). (Extra decimals would no longer misread a
//! bar's traded value: the view moves `turnover` to its own scale with the
//! prices — `stock_data::adjust::view`, rule `.3`.)

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use sha2::{Digest, Sha256};
use stock_data::adjust::{
    AdjustedSeries, AsOf, BarBasis, BreakVerdict, BreakVerdictKind, PRICE_POLICY_RULE, PriceBasis,
    PricePolicy, RawAction, ReplayMode, ResolveConfig, SeriesBar, adjust_series, assign_basis,
    assign_basis_received,
};
use stock_data::bar::Bar;
use stock_data::error::KernelError;
use stock_domain::canonical::{
    BREAK_VERDICTS_DATASET, CORPORATE_ACTIONS_DATASET, visit_break_verdict_rows,
    visit_corporate_action_rows,
};
use stock_domain::market::MarketId;
use stock_lake::price_basis::{
    LineageWalk, MigrationLineage, committed_periods, migration_lineage,
};
use stock_lake::reader::{Verify, read_partition};
use stock_symbol::{CanonicalId, SymbolMaster};

use crate::error::{Result, invalid};

/// The view every consumer reads (module doc, "The policy").
pub const POLICY: PricePolicy = PricePolicy {
    basis: PriceBasis::BackAdjusted,
    extra_scale: 0,
};

/// The `bars` dataset whose `D1` partitions carry the migration lineage.
const BARS_DATASET: &str = "bars";

/// The instant a consumer reads at: `now_ns` on the `DELIVERY` clock, with the
/// market date of `now_ns` in `market`.
pub fn as_of(market: MarketId, now_ns: i64) -> AsOf {
    AsOf {
        at_ns: now_ns,
        market_date: bar_date(market, now_ns),
        mode: ReplayMode::Delivery,
    }
}

/// The first instant a view of `market` on the `DELIVERY` clock ([`as_of`])
/// reads `row`: its receipt, and its public instant — exact, or the market's
/// local midnight after its availability date (`AsOf::knows`).
pub fn knowable_from(row: &RawAction, market: MarketId) -> i64 {
    use chrono::TimeZone;
    let public = match row.knowable {
        stock_data::adjust::Knowable::At(ns) => ns,
        stock_data::adjust::Knowable::NextSessionAfter(day) => {
            let tz = crate::time::market_tz(market.code()).unwrap_or(chrono_tz::UTC);
            crate::time::date_of(day.saturating_add(1))
                .and_then(|next| next.and_hms_opt(0, 0, 0))
                .and_then(|midnight| tz.from_local_datetime(&midnight).earliest())
                .and_then(|at| at.timestamp_nanos_opt())
                .unwrap_or(i64::MAX)
        }
    };
    public.max(row.ingested_at_ns)
}

/// `Date32` of the market-local calendar date of `ts_ns` (a bar label, or an
/// instant).
pub fn bar_date(market: MarketId, ts_ns: i64) -> i32 {
    let tz = crate::time::market_tz(market.code()).unwrap_or(chrono_tz::UTC);
    crate::time::session_date(tz, ts_ns).map_or(i32::MIN, crate::time::date32)
}

/// Every `RAW_EVENT` row of `market` in the canonical lake `root`
/// (`corporate_actions/market=<M>/period=<YYYY>`, each committed partition,
/// files verified; none committed = none). A layer-2 row is not read (factors
/// are resolved per view); a partition with a file that did not verify, or a
/// row that does not convert, is an error — a short ledger would read as "no
/// action".
pub fn read_corporate_actions(root: &Path, market: MarketId) -> Result<Vec<RawAction>> {
    let mut rows = Vec::new();
    for partition in committed_periods(root, CORPORATE_ACTIONS_DATASET, market.code())? {
        let outcome = read_partition(root, CORPORATE_ACTIONS_DATASET, &partition, Verify::Sha256)?;
        if !outcome.quarantined.is_empty() {
            return Err(invalid(format!(
                "{CORPORATE_ACTIONS_DATASET}/{partition} generation {} has files that did not \
                 verify — the ledger would be short",
                outcome.generation
            )));
        }
        for batch in &outcome.batches {
            let mut failed: Option<String> = None;
            visit_corporate_action_rows(batch, |row| {
                match RawAction::from_row(row) {
                    Ok(Some(action)) => rows.push(action),
                    Ok(None) => {}
                    Err(error) => {
                        failed.get_or_insert_with(|| format!("{}: {error}", row.action_row_id));
                    }
                }
                Ok(())
            })
            .map_err(|error| {
                invalid(format!("{CORPORATE_ACTIONS_DATASET}/{partition}: {error}"))
            })?;
            if let Some(why) = failed {
                return Err(invalid(format!(
                    "{CORPORATE_ACTIONS_DATASET}/{partition}: {why}"
                )));
            }
        }
    }
    Ok(rows)
}

/// Every `break_verdicts.v1` row of `market` in the canonical lake `root`
/// (`break_verdicts/market=<M>/period=<YYYY>`, each committed partition, files
/// verified; none committed = none). A partition with a file that did not
/// verify, or a row that does not convert, is an error — a short list would
/// read as "pending" where a check says otherwise.
pub fn read_break_verdicts(root: &Path, market: MarketId) -> Result<Vec<BreakVerdict>> {
    Ok(read_break_verdict_rows(root, market)?
        .into_iter()
        .map(|(verdict, _)| verdict)
        .collect())
}

/// What a verdict rests on — the evidence a surface shows beside it (`break_verdicts.v1`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerdictEvidence {
    /// The ticker as checked.
    pub ticker: String,
    /// `SESSION` · `CHECK`: the instant the ticker resolved to the id at.
    pub id_resolved_at: String,
    /// Where the evidence is.
    pub evidence_url: String,
    /// What it is (`SEC_filing`, `exchange_notice`, `news`, …).
    pub evidence_kind: String,
    /// What it says.
    pub evidence_summary: String,
    /// `HIGH` · `MEDIUM` · `LOW`.
    pub confidence: String,
    /// Who checked.
    pub checker: String,
    /// When the evidence was read.
    pub checked_at_ns: i64,
}

/// [`read_break_verdicts`] with each verdict's evidence.
pub fn read_break_verdict_rows(
    root: &Path,
    market: MarketId,
) -> Result<Vec<(BreakVerdict, VerdictEvidence)>> {
    let mut out = Vec::new();
    for partition in committed_periods(root, BREAK_VERDICTS_DATASET, market.code())? {
        let outcome = read_partition(root, BREAK_VERDICTS_DATASET, &partition, Verify::Sha256)?;
        if !outcome.quarantined.is_empty() {
            return Err(invalid(format!(
                "{BREAK_VERDICTS_DATASET}/{partition} generation {} has files that did not \
                 verify — the verdicts would be short",
                outcome.generation
            )));
        }
        for batch in &outcome.batches {
            let mut failed: Option<String> = None;
            visit_break_verdict_rows(batch, |row| {
                match BreakVerdict::from_row(row) {
                    Ok(verdict) => out.push((
                        verdict,
                        VerdictEvidence {
                            ticker: row.ticker.to_string(),
                            id_resolved_at: row.id_resolved_at.to_string(),
                            evidence_url: row.evidence_url.to_string(),
                            evidence_kind: row.evidence_kind.to_string(),
                            evidence_summary: row.evidence_summary.to_string(),
                            confidence: row.confidence.to_string(),
                            checker: row.checker.to_string(),
                            checked_at_ns: row.checked_at_ns,
                        },
                    )),
                    Err(error) => {
                        failed.get_or_insert_with(|| format!("{}: {error}", row.verdict_id));
                    }
                }
                Ok(())
            })
            .map_err(|error| invalid(format!("{BREAK_VERDICTS_DATASET}/{partition}: {error}")))?;
            if let Some(why) = failed {
                return Err(invalid(format!(
                    "{BREAK_VERDICTS_DATASET}/{partition}: {why}"
                )));
            }
        }
    }
    Ok(out)
}

/// One market's layer-1 rows and break verdicts, reachable from the lake's raw
/// tickers.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ledger {
    /// Ticker → the canonical ids it printed as, `(id, valid_from_ns,
    /// valid_to_ns)`, by `valid_from_ns`.
    windows: HashMap<String, Vec<(String, i64, Option<i64>)>>,
    /// Canonical id → its rows.
    rows: HashMap<String, Vec<RawAction>>,
    /// Canonical id → its break verdicts (`break_verdicts.v1`).
    verdicts: HashMap<String, Vec<BreakVerdict>>,
    /// Verdict id → what it rests on (what [`load_ledger`] read; none for a stated ledger).
    evidence: HashMap<String, VerdictEvidence>,
    /// Ids with rows or verdicts no ticker window names: they reach no lane.
    pub unmapped: Vec<String>,
}

impl Ledger {
    /// No action row: every lane is read raw (verdicts move no price, so a
    /// lane's bar basis is needed only where a row reaches it).
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Verdicts held.
    pub fn verdict_count(&self) -> usize {
        self.verdicts.values().map(Vec::len).sum()
    }

    /// Every verdict held.
    pub fn verdicts(&self) -> impl Iterator<Item = &BreakVerdict> {
        self.verdicts.values().flatten()
    }

    /// `self` with `verdicts` (keyed by their canonical id) — what
    /// [`load_ledger`] reads, or what a test states. The ticker windows must
    /// name their ids ([`Ledger::from_parts`]).
    pub fn with_verdicts(mut self, verdicts: Vec<BreakVerdict>) -> Ledger {
        for verdict in verdicts {
            self.verdicts
                .entry(verdict.instrument_id.clone())
                .or_default()
                .push(verdict);
        }
        let named: BTreeSet<&str> = self
            .windows
            .values()
            .flatten()
            .map(|(id, _, _)| id.as_str())
            .collect();
        let mut unmapped: Vec<String> = self
            .rows
            .keys()
            .chain(self.verdicts.keys())
            .filter(|id| !named.contains(id.as_str()))
            .cloned()
            .collect();
        unmapped.sort();
        unmapped.dedup();
        self.unmapped = unmapped;
        self
    }

    /// `self` with the evidence of its verdicts, by verdict id.
    pub fn with_evidence(
        mut self,
        evidence: impl IntoIterator<Item = (String, VerdictEvidence)>,
    ) -> Ledger {
        self.evidence.extend(evidence);
        self
    }

    /// What the verdict `verdict_id` rests on, when the ledger was read with it.
    pub fn evidence(&self, verdict_id: &str) -> Option<&VerdictEvidence> {
        self.evidence.get(verdict_id)
    }

    /// The canonical id `ticker` printed as at `last_ns` (a lane's last bar),
    /// whatever the ledger holds for it.
    fn id_at(&self, ticker: &str, last_ns: i64) -> Option<&str> {
        self.windows
            .get(ticker)?
            .iter()
            .rev()
            .find(|(_, from, to)| *from <= last_ns && to.is_none_or(|to| last_ns < to))
            .map(|(id, _, _)| id.as_str())
    }

    /// The canonical id `ticker` printed as at `last_ns` and the break verdicts
    /// that reach its lane — `None` when the id has none. An `IDENTITY_CHANGE`
    /// reaches only the lane it was checked on (its `ticker`): the same security's
    /// verdict under an earlier ticker names another lane's boundary (Barrick's
    /// GOLD-era lane never cuts the B lane; 5a reader_cut.md §3).
    pub fn verdicts_for_ticker(
        &self,
        ticker: &str,
        last_ns: i64,
    ) -> Option<(&str, Vec<BreakVerdict>)> {
        let id = self.id_at(ticker, last_ns)?;
        let verdicts = self.verdicts.get(id)?;
        let reach = verdicts
            .iter()
            .filter(|verdict| {
                verdict.kind != BreakVerdictKind::IdentityChange || verdict.ticker == ticker
            })
            .cloned()
            .collect();
        Some((id, reach))
    }

    /// Whether a row or a verdict reaches `ticker`'s lane ending at `last_ns` —
    /// a lane neither reaches is its stored series (no factor, no verdict).
    pub fn reaches(&self, ticker: &str, last_ns: i64) -> bool {
        self.id_at(ticker, last_ns)
            .is_some_and(|id| self.rows.contains_key(id) || self.verdicts.contains_key(id))
    }

    /// Rows held.
    pub fn row_count(&self) -> usize {
        self.rows.values().map(Vec::len).sum()
    }

    /// A ledger of `rows` and the ticker windows `(ticker, canonical id,
    /// valid_from_ns, valid_to_ns)` — what [`load_ledger`] reads, or what a
    /// test states.
    pub fn from_parts(
        rows: Vec<RawAction>,
        windows: Vec<(String, String, i64, Option<i64>)>,
    ) -> Ledger {
        let mut ledger = Ledger::default();
        for row in rows {
            ledger
                .rows
                .entry(row.instrument_id.clone())
                .or_default()
                .push(row);
        }
        let named: BTreeSet<&str> = windows.iter().map(|(_, id, _, _)| id.as_str()).collect();
        let mut unmapped: Vec<String> = ledger
            .rows
            .keys()
            .filter(|id| !named.contains(id.as_str()))
            .cloned()
            .collect();
        unmapped.sort();
        ledger.unmapped = unmapped;
        for (ticker, id, from, to) in windows {
            ledger
                .windows
                .entry(ticker)
                .or_default()
                .push((id, from, to));
        }
        for list in ledger.windows.values_mut() {
            list.sort_by(|a, b| (a.1, &a.0).cmp(&(b.1, &b.0)));
            list.dedup();
        }
        ledger
    }

    /// The canonical id `ticker` printed as at `last_ns` (a lane's last bar)
    /// and that id's rows — `None` when the id has none.
    pub fn for_ticker(&self, ticker: &str, last_ns: i64) -> Option<(&str, &[RawAction])> {
        let id = self.id_at(ticker, last_ns)?;
        let rows = self.rows.get(id)?;
        Some((id, rows.as_slice()))
    }

    /// Every row held.
    pub fn rows(&self) -> impl Iterator<Item = &RawAction> {
        self.rows.values().flatten()
    }

    /// The tickers some row reaches.
    pub fn tickers(&self) -> BTreeSet<&str> {
        self.windows
            .iter()
            .filter(|(_, ids)| ids.iter().any(|(id, _, _)| self.rows.contains_key(id)))
            .map(|(ticker, _)| ticker.as_str())
            .collect()
    }
}

/// The ledger of `market` from the canonical lake `root`: its rows
/// ([`read_corporate_actions`]), its break verdicts ([`read_break_verdicts`])
/// and, when there are any of either, the symbol master's venue-ticker windows
/// of the ids they name. Neither = no master read.
pub fn load_ledger(root: &Path, market: MarketId) -> Result<Ledger> {
    load_ledger_with(root, market, |root, market| {
        stock_symbol::arrow_io::load_committed(root, market).map(Arc::new)
    })
}

/// [`load_ledger`] with the symbol master `master` gives (the committed one either way: the
/// process's held copy, `stock_symbol::arrow_io::load_committed_cached`, for [`BasisCache`]).
fn load_ledger_with(
    root: &Path,
    market: MarketId,
    master: impl FnOnce(
        &Path,
        MarketId,
    ) -> std::result::Result<Arc<SymbolMaster>, stock_symbol::SymbolError>,
) -> Result<Ledger> {
    let rows = read_corporate_actions(root, market)?;
    let checked = read_break_verdict_rows(root, market)?;
    if rows.is_empty() && checked.is_empty() {
        return Ok(Ledger::default());
    }
    let master = master(root, market)
        .map_err(|error| invalid(format!("symbol master {}: {error}", market.code())))?;
    let ids: BTreeSet<&str> = rows
        .iter()
        .map(|row| row.instrument_id.as_str())
        .chain(
            checked
                .iter()
                .map(|(verdict, _)| verdict.instrument_id.as_str()),
        )
        .collect();
    let windows = ticker_windows(&master, &ids);
    let evidence: Vec<(String, VerdictEvidence)> = checked
        .iter()
        .map(|(verdict, evidence)| (verdict.verdict_id.clone(), evidence.clone()))
        .collect();
    let verdicts = checked.into_iter().map(|(verdict, _)| verdict).collect();
    Ok(Ledger::from_parts(rows, windows)
        .with_verdicts(verdicts)
        .with_evidence(evidence))
}

fn ticker_windows(
    master: &SymbolMaster,
    ids: &BTreeSet<&str>,
) -> Vec<(String, String, i64, Option<i64>)> {
    let mut out = Vec::new();
    for id in ids {
        let Ok(canonical) = CanonicalId::parse(*id) else {
            continue;
        };
        for listing in master.listings_of(&canonical) {
            if listing.venue().is_none() {
                continue;
            }
            out.push((
                listing.symbol().to_string(),
                (*id).to_string(),
                listing.valid_from_ns(),
                listing.valid_to_ns(),
            ));
        }
    }
    out
}

/// What the `D1` partitions' lineage says about migrated history, for the bar
/// basis of a lane with rows: the union of the partitions' migrated
/// `source_id`s (`stock_lake::price_basis::MigrationLineage`) — the migrated
/// sources are the ones a migration generation introduced, the legacy chart
/// series' own ids, never an ingest's it carried — and "cannot tell" when part
/// of a partition's lineage could not be read. The lineage of a partition at a
/// committed generation never changes (gc keeps the generations it reads), so
/// a read cached by that generation stays valid.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BasisLineage {
    migrated: BTreeSet<String>,
    unreadable: Vec<String>,
}

impl BasisLineage {
    /// The lineage of the `bars` partitions named
    /// (`market=<M>/tf=D1/period=YYYY-MM`).
    pub fn read(root: &Path, partitions: &[String]) -> Result<BasisLineage> {
        let mut out = BasisLineage::default();
        for partition in partitions {
            out.add(
                partition,
                &migration_lineage(root, BARS_DATASET, partition)?,
            );
        }
        Ok(out)
    }

    /// `partition`'s migration lineage added — what [`BasisLineage::read`] takes of it.
    fn add(&mut self, partition: &str, lineage: &MigrationLineage) {
        self.migrated
            .extend(lineage.migrated_sources.iter().cloned());
        self.unreadable.extend(
            lineage
                .unreadable
                .iter()
                .map(|(generation, why)| format!("{partition} gen {generation}: {why}")),
        );
    }

    /// The lineage of several partitions read apart (each its own
    /// [`BasisLineage::read`]): what one read of them all says.
    pub fn union<'a>(parts: impl IntoIterator<Item = &'a BasisLineage>) -> BasisLineage {
        let mut out = BasisLineage::default();
        for part in parts {
            out.migrated.extend(part.migrated.iter().cloned());
            out.unreadable.extend(part.unreadable.iter().cloned());
        }
        out
    }

    /// A lineage stating `migrated` sources (a test, a replay).
    pub fn of(migrated: impl IntoIterator<Item = String>) -> BasisLineage {
        BasisLineage {
            migrated: migrated.into_iter().collect(),
            unreadable: Vec::new(),
        }
    }

    /// `Some(true)` migrated, `Some(false)` a raw print, `None` cannot tell.
    pub fn is_migrated(&self, source: &str) -> Option<bool> {
        if self.migrated.contains(source) {
            Some(true)
        } else if self.unreadable.is_empty() {
            Some(false)
        } else {
            None
        }
    }

    /// Every bar's basis from its row's `source_id`
    /// (`stock_data::adjust::assign_basis`); a bar of no known source (`""`)
    /// is unknown.
    pub fn basis(&self, dates: &[i32], sources: &[&str]) -> Vec<BarBasis> {
        assign_basis(dates, sources, &|source| {
            if source.is_empty() {
                None
            } else {
                self.is_migrated(source)
            }
        })
    }

    /// [`BasisLineage::basis`] with each row's receipt day: a migrated source is
    /// adjusted through the later of its last bar and the day it was received
    /// (`stock_data::adjust::assign_basis_received`).
    pub fn basis_received(
        &self,
        dates: &[i32],
        sources: &[&str],
        received: &[i32],
    ) -> Vec<BarBasis> {
        assign_basis_received(dates, sources, received, &|source| {
            if source.is_empty() {
                None
            } else {
                self.is_migrated(source)
            }
        })
    }
}

/// The view of one lane ([`POLICY`], module doc): `ticker`'s completed daily
/// `bars` (oldest first, one scale) with their session dates `dates`, read as
/// of `as_of`, with the ledger's rows and break verdicts of the id the ticker
/// printed as at its last bar. `basis` = each bar's basis when the caller knows it (read only
/// when the ledger has rows for the lane); `sessions` = the market's session
/// dates from the bars' first through past their last (read only then too).
#[allow(clippy::too_many_arguments)]
pub fn view(
    ticker: &str,
    market: MarketId,
    bars: &[Bar],
    dates: &[i32],
    basis: Option<&[BarBasis]>,
    ledger: &Ledger,
    sessions: &[i32],
    as_of: &AsOf,
) -> std::result::Result<AdjustedSeries, KernelError> {
    if bars.len() != dates.len() || basis.is_some_and(|b| b.len() != bars.len()) {
        return Err(KernelError::InvalidParameter {
            name: "bars",
            reason: format!(
                "{ticker}: {} bars, {} dates, {:?} bases",
                bars.len(),
                dates.len(),
                basis.map(<[BarBasis]>::len)
            ),
        });
    }
    let last_ns = bars.last().map(Bar::ts_ns);
    let found = last_ns.and_then(|last| ledger.for_ticker(ticker, last));
    let checked = last_ns.and_then(|last| ledger.verdicts_for_ticker(ticker, last));
    let (instrument, rows): (&str, &[RawAction]) = found.unwrap_or((ticker, &[]));
    let (instrument, verdicts): (&str, Vec<BreakVerdict>) = match checked {
        Some((id, verdicts)) => (id, verdicts),
        None => (instrument, Vec::new()),
    };
    let series: Vec<SeriesBar> = bars
        .iter()
        .zip(dates)
        .enumerate()
        .map(|(i, (bar, date))| SeriesBar {
            date: *date,
            bar: *bar,
            basis: if rows.is_empty() {
                BarBasis::Raw
            } else {
                basis.map_or(BarBasis::Unknown, |b| b[i])
            },
        })
        .collect();
    adjust_series(
        instrument,
        market,
        &series,
        rows,
        &verdicts,
        as_of,
        sessions,
        &POLICY,
        &ResolveConfig::default(),
    )
}

/// The session dates the lanes `days` hold (every lane's bar dates, sorted,
/// distinct) — the sessions a batch over the whole board knows without a
/// calendar. A record date after the last of them cannot be placed: the KR
/// ex-day of such an action has no factor yet and the view cuts there, never a
/// guessed ex-day.
pub fn observed_sessions<'a>(days: impl IntoIterator<Item = &'a [i32]>) -> Vec<i32> {
    let mut all: BTreeSet<i32> = BTreeSet::new();
    for lane in days {
        all.extend(lane.iter().copied());
    }
    all.into_iter().collect()
}

/// One line of lineage for a run whose views applied factors: the policy, its
/// rule and the factor revisions of every view that moved a bar
/// (instrument → `AdjustedSeries::factor_revision`) — `None` when no view
/// applied one, so a run on an empty ledger keeps the lineage it always had.
pub fn lineage_line(revisions: &BTreeMap<String, String>) -> Option<String> {
    if revisions.is_empty() {
        return None;
    }
    let mut hasher = Sha256::new();
    for (instrument, revision) in revisions {
        hasher.update(instrument.as_bytes());
        hasher.update(b"=");
        hasher.update(revision.as_bytes());
        hasher.update(b"\n");
    }
    Some(format!(
        "price-basis:{PRICE_POLICY_RULE}:{}:{}:{}",
        POLICY.basis.code(),
        revisions.len(),
        &hex::encode(hasher.finalize())[..16]
    ))
}

// ── a reader's cache ────────────────────────────────────────────────────────

/// `(partition, generation)` of every committed `period=…` partition of
/// `dataset` for `market`.
fn committed_generations(
    root: &Path,
    dataset: &str,
    market: MarketId,
) -> Result<Vec<(String, u64)>> {
    let mut out = Vec::new();
    for partition in committed_periods(root, dataset, market.code())? {
        let dir = stock_lake::layout::partition_dir(root, dataset, &partition)?;
        if let Some(generation) = stock_lake::layout::read_current(&dir)? {
            out.push((partition, generation));
        }
    }
    Ok(out)
}

/// What a market's ledger is read at: the committed `corporate_actions`
/// generations, the committed `break_verdicts` generations and — while there
/// are any of either (none is no master read) — the `symbol_master`
/// generations its ticker windows come from.
pub type LedgerKey = (Vec<(String, u64)>, Vec<(String, u64)>, Vec<(String, u64)>);

/// The [`LedgerKey`] of `market` in the canonical lake `root` now: a ledger
/// read at another key is to be read again ([`load_ledger`]).
pub fn ledger_key(root: &Path, market: MarketId) -> Result<LedgerKey> {
    let actions = committed_generations(root, CORPORATE_ACTIONS_DATASET, market)?;
    let verdicts = committed_generations(root, BREAK_VERDICTS_DATASET, market)?;
    let master = if actions.is_empty() && verdicts.is_empty() {
        Vec::new()
    } else {
        committed_generations(root, stock_symbol::arrow_io::DATASET, market)?
    };
    Ok((actions, verdicts, master))
}

/// A ledger, by lake root and market.
type Ledgers = HashMap<(PathBuf, &'static str), (LedgerKey, Arc<Ledger>)>;

/// A partition's migration lineage, by lake root and partition.
type Lineages = HashMap<(PathBuf, String), (u64, Arc<BasisLineage>)>;

/// A partition's lineage walk kept to be continued, by lake root and partition.
type Walks = HashMap<(PathBuf, String), LineageWalk>;

/// A partition's lineage walk is kept ([`BasisCache::lineage`]) once it read this many generations:
/// a shorter one is read again whole for little (2026-10-30: the `D1` months with 16 or more
/// generations were the newest 16 KR and 14 US months — the current KR month at 508, the US one
/// at 746 — every older month at 2–15).
pub const KEEP_WALK_FROM: u64 = 16;

/// The lock of a slot being read, by lake root and slot name.
type Reading = HashMap<(PathBuf, String), Arc<Mutex<()>>>;

/// The ledgers and `D1` migration lineages of canonical lakes, each read once
/// per committed generation — for a reader that asks per request (the chart
/// route, `stock-host` `surface_http/analysis/chart`). A request reads only
/// the `CURRENT` of the partitions involved; a generation that moved is read
/// again, never served from the older one. One read of a ledger or a lineage
/// at a time: a request that finds its slot being read waits for that read and
/// takes it when it is of its generation (2026-10-29: concurrent cold requests
/// each read the same ledger and lineages — the chart's `chart_basis` 16–20 s
/// under load). A partition's lineage walk is kept ([`KEEP_WALK_FROM`]) and
/// continued from the generation it reached when the partition moves
/// (`stock_lake::price_basis::LineageWalk`, which reads what a walk from
/// generation 1 reads): a commit costs the generations it added, not the
/// partition's whole history (2026-10-30: the first KR page after a `D1`
/// commit, `chart_basis` 12.6 s — a walk of 508 manifests, 71.8 MB).
#[derive(Debug, Default)]
pub struct BasisCache {
    ledgers: Mutex<Ledgers>,
    lineages: Mutex<Lineages>,
    walks: Mutex<Walks>,
    /// The slot being read, by lake root and slot name (`ledger:<M>`,
    /// `lineage:<partition>`).
    reading: Mutex<Reading>,
}

impl BasisCache {
    /// The process-wide cache.
    pub fn global() -> &'static BasisCache {
        static CACHE: OnceLock<BasisCache> = OnceLock::new();
        CACHE.get_or_init(BasisCache::default)
    }

    /// `read()` while no other read of `slot` runs: a request that waited for
    /// one looks again (`read` checks what is held first).
    fn one_read<T>(
        &self,
        root: &Path,
        slot: String,
        read: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        let reading = Arc::clone(
            self.reading
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .entry((root.to_path_buf(), slot))
                .or_default(),
        );
        let _one = reading.lock().unwrap_or_else(PoisonError::into_inner);
        read()
    }

    /// The ledger of `market` in the canonical lake `root` ([`load_ledger`])
    /// as committed now.
    pub fn ledger(&self, root: &Path, market: MarketId) -> Result<Arc<Ledger>> {
        self.ledger_keyed(root, market).map(|(_, ledger)| ledger)
    }

    /// [`BasisCache::ledger`] with the [`LedgerKey`] it was read at — what a reader that keeps the
    /// ledger records it read (the desk's price-basis book, `stock-host`
    /// `composition/derive_basis.rs`). The symbol master is the process's held copy
    /// (`stock_symbol::arrow_io::load_committed_cached`, read once per committed generation —
    /// 2026-10-30: the US master took 2.3 s on each ledger read).
    pub fn ledger_keyed(&self, root: &Path, market: MarketId) -> Result<(LedgerKey, Arc<Ledger>)> {
        let slot = (root.to_path_buf(), market.code());
        let held = |key: &LedgerKey| {
            self.ledgers
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get(&slot)
                .filter(|(held, _)| held == key)
                .map(|(_, ledger)| Arc::clone(ledger))
        };
        let key = ledger_key(root, market)?;
        if let Some(ledger) = held(&key) {
            return Ok((key, ledger));
        }
        self.one_read(root, format!("ledger:{}", market.code()), || {
            // The key again: a read this one waited for may have read it.
            let key = ledger_key(root, market)?;
            if let Some(ledger) = held(&key) {
                return Ok((key, ledger));
            }
            let ledger = Arc::new(if key.0.is_empty() && key.1.is_empty() {
                Ledger::default()
            } else {
                load_ledger_with(root, market, stock_symbol::arrow_io::load_committed_cached)?
            });
            self.ledgers
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(slot.clone(), (key.clone(), Arc::clone(&ledger)));
            Ok((key, ledger))
        })
    }

    /// The migration lineage of the `bars` partitions `partitions`
    /// (`market=<M>/tf=D1/period=YYYY-MM`, each at the generation the caller
    /// read): [`BasisLineage::read`] of each, once per generation.
    pub fn lineage(&self, root: &Path, partitions: &[(String, u64)]) -> Result<BasisLineage> {
        let mut parts = Vec::with_capacity(partitions.len());
        for (partition, generation) in partitions {
            let slot = (root.to_path_buf(), partition.clone());
            let held = || {
                self.lineages
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .get(&slot)
                    .filter(|(at, _)| at == generation)
                    .map(|(_, lineage)| Arc::clone(lineage))
            };
            let lineage = match held() {
                Some(lineage) => lineage,
                None => self.one_read(root, format!("lineage:{partition}"), || {
                    if let Some(lineage) = held() {
                        return Ok(lineage);
                    }
                    // `BasisLineage::read` of the partition, the kept walk continued.
                    let kept = self
                        .walks
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .remove(&slot);
                    let walk = kept
                        .unwrap_or_default()
                        .resume(root, BARS_DATASET, partition)?;
                    let mut read = BasisLineage::default();
                    read.add(partition, walk.lineage());
                    let read = Arc::new(read);
                    if walk.walked() >= KEEP_WALK_FROM {
                        self.walks
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner)
                            .insert(slot.clone(), walk);
                    }
                    self.lineages
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .insert(slot.clone(), (*generation, Arc::clone(&read)));
                    Ok(read)
                })?,
            };
            parts.push(lineage);
        }
        Ok(BasisLineage::union(parts.iter().map(Arc::as_ref)))
    }

    /// The ledger held for `market` under `root`, as read (diagnostics and tests: a
    /// reader that warmed it is served this one).
    pub fn held_ledger(&self, root: &Path, market: MarketId) -> Option<Arc<Ledger>> {
        self.ledgers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&(root.to_path_buf(), market.code()))
            .map(|(_, ledger)| Arc::clone(ledger))
    }

    /// The lineage held for `partition` under `root` and the generation it was read at
    /// (diagnostics and tests).
    pub fn held_lineage(&self, root: &Path, partition: &str) -> Option<(u64, Arc<BasisLineage>)> {
        self.lineages
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&(root.to_path_buf(), partition.to_string()))
            .map(|(generation, lineage)| (*generation, Arc::clone(lineage)))
    }

    /// The generation the kept lineage walk of `partition` under `root` reached, when one is
    /// kept ([`KEEP_WALK_FROM`]; diagnostics and tests).
    pub fn held_walk(&self, root: &Path, partition: &str) -> Option<u64> {
        self.walks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&(root.to_path_buf(), partition.to_string()))
            .map(LineageWalk::walked)
    }
}
