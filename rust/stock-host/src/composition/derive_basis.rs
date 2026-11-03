//! The price basis the S04 grade reads its daily series on
//! (`derive_grade.rs`, "The series") and the runner's daily facts read their
//! lanes on (`derive.rs`, "The price basis"; the scenario inputs of
//! `discovery.rs` with them) — the DAT-13 consumer switch: the back-adjusted
//! view of each lane as of the decision instant, cut only where the view
//! still cuts (`stock_analysis::price_basis`, module doc).
//!
//! The bar store holds the lake's `D1` lanes under raw tickers, with no
//! `source_id`; a corporate action is a `corporate_actions.v1` row of a
//! canonical id. [`PriceBasisBook`] holds what joins the two, per market:
//!
//! | what | read from the canonical lake |
//! |---|---|
//! | the layer-1 rows, reachable by ticker | `corporate_actions` (every committed year) + the symbol master (`stock_analysis::price_basis::load_ledger`) |
//! | the fact-checked break verdicts, reachable by ticker | `break_verdicts` (every committed year) + the same symbol master — a US break no factor explains is flagged pending (no cut, the facts read across it), cut only by a knowable `DATA_ERROR` verdict (owner 2026-10-10, `stock_data::adjust::view` "Remaining breaks") |
//! | each bar's `source_id`, for the tickers the rows reach | the `D1` partitions of the factor window |
//! | the market date each of those bar rows was received on (a migrated history is adjusted through it, DAT-13c) | the same partitions' `pit_available_at_ns` |
//! | which sources are migrated history | those partitions' migration lineage (`stock_lake::price_basis`) |
//!
//! None of the bar reads happen while the ledger has no action row: a lane no
//! action touches is its stored series bit for bit (the policy keeps the bars'
//! own scale), cut exactly at the KR MEA-16 price breaks and calendar gaps — a
//! US price break nothing explains is flagged, not cut (`price-policy.2026-10-10.6`). A lane the rows reach whose bar the book has no
//! source for (a bar newer than the last read) is on an unknown basis there —
//! a cut, never a factor applied twice; the next read fills it.
//!
//! A cache over the lake, incremental: [`PriceBasisBook::refresh`] compares
//! the committed generations of what a market depends on with those it read —
//! the ledger again only when a `corporate_actions` or `break_verdicts`
//! partition (or, with either, the symbol master its ticker windows come from)
//! moved, and of the
//! factor window's `D1` partitions only the ones whose generation moved (or
//! that entered the window; one that left it is dropped), a partition that
//! stood only for the tickers the ledger reaches that it was not read for —
//! and a market where nothing moved is not read at all. Each partition is kept
//! as read, never merged with the others. [`PriceBasisBook::stamp`] changes with
//! every read that changed something and whenever a row or a verdict becomes
//! knowable, so
//! the grade's caches recompute and a replay of earlier instants reads what was
//! knowable then.
//!
//! The runner (`runner.rs`) holds one over its lake root: read at boot, before
//! the journal replay re-grades, and again at every daily probe, after the
//! daily feeds reopened — so the bar sources it holds are at least as new as
//! the bars the tick admits (`PRICE_BASIS_NOT_READ` when it cannot be read —
//! the basis already held stays).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::{Datelike, Duration, NaiveDate};
use stock_analysis::price_basis::{self, BasisLineage, Ledger, LedgerKey};
use stock_data::adjust::{BarBasis, FactorStatus, Ratio};
use stock_data::bar::Bar;
use stock_data::calendar::{MarketCalendar, local_datetime, market_tz};
use stock_data::edge::events::CensorReason;
use stock_data::edge::segments::{DEFAULT_GAP_DAYS, Segment};
use stock_domain::canonical::CORPORATE_ACTIONS_DATASET;
use stock_domain::market::MarketId;
use stock_lake::layout;
use stock_stream::pipeline::{BARS_DATASET, BarRow, CommittedBars, read_committed_bars_of};

use super::derive_grade::factor_history_days;
use super::lake_daily::CommittedMonths;

/// Calendar days past a lane's last bar the sessions reach (a KR record date
/// can trail its ex-date; `ResolveConfig::match_window_days` is 20).
const SESSIONS_PAST_DAYS: i64 = 40;

/// One lane on its price basis.
#[derive(Clone, Debug, PartialEq)]
pub struct BasisSeries {
    /// The view's bars (the stored bars when no factor applies).
    pub bars: Vec<Bar>,
    /// Its continuous stretches, oldest first.
    pub segments: Vec<Segment>,
    /// A knowable factor moved at least one bar.
    pub adjusted: bool,
    /// The first bar after the view's last cut (`AdjustedSeries::cuts`), 0
    /// when it cuts nowhere — a calendar gap is not a cut here (`segments`
    /// adds those).
    pub after_last_cut: usize,
    /// `AdjustedSeries::factor_revision`: the policy, the rules and every
    /// factor the view used — empty when no view could be built.
    pub factor_revision: String,
    /// The latest instant a factor that moved a bar became knowable
    /// (`price_basis::knowable_from`); `None` when none moved one.
    pub factors_known_at: Option<i64>,
    /// The first ex-date (else record date: a KR split or consolidation the
    /// sources state no ex-date for re-lists after it) after the lane's last
    /// bar of an action of the lane that changes its basis (a factor, or one
    /// the view could not resolve), as knowable at the instant — the session
    /// from which a price of the instrument may no longer be on the view's
    /// basis. `None` when none is placed.
    pub next_rebase: Option<NaiveDate>,
}

impl BasisSeries {
    /// The last continuous stretch.
    pub fn last_segment(&self) -> &[Bar] {
        match self.segments.last() {
            Some(segment) => &self.bars[segment.start..segment.end],
            None => &self.bars,
        }
    }

    /// Whether `bars[start..]` lies in one stretch.
    pub fn continuous_from(&self, start: usize) -> bool {
        self.segments
            .last()
            .is_some_and(|segment| segment.start <= start && start < segment.end)
    }

    /// Every bar its own stretch: a view that could not be built is read as
    /// cut everywhere, never as continuous.
    fn cut_everywhere(lane: &[Bar]) -> BasisSeries {
        let mut segments: Vec<Segment> = (0..lane.len())
            .map(|i| Segment {
                start: i,
                end: i + 1,
                tail: CensorReason::PriceBreak,
            })
            .collect();
        if let Some(last) = segments.last_mut() {
            last.tail = CensorReason::SeriesEnd;
        }
        BasisSeries {
            bars: lane.to_vec(),
            segments,
            adjusted: false,
            after_last_cut: lane.len().saturating_sub(1),
            factor_revision: String::new(),
            factors_known_at: None,
            next_rebase: None,
        }
    }
}

/// One ticker's bars in one `D1` partition as read for the basis, by `Date32`: the `source_id`
/// of its bar, and the market date its bar row was received on (read from the lake; a book
/// stated by parts has none and falls back to the bar date) — a migrated provider history is
/// adjusted through the day it was fetched (`stock_data::adjust::assign_basis_received`).
#[derive(Debug, Default)]
struct TickerDays {
    sources: BTreeMap<i32, String>,
    received: BTreeMap<i32, i32>,
}

/// Ticker → its [`TickerDays`], each shared by every read that keeps it.
type Days = HashMap<String, Arc<TickerDays>>;

/// One `bars` `D1` partition as read for a market's basis: its generation, the days of the
/// tickers it was read for ([`MarketBasis::read_for`]) and its migration lineage.
#[derive(Clone, Debug, Default)]
struct PartitionRead {
    generation: u64,
    days: Days,
    lineage: BasisLineage,
}

/// What one market's basis was read from, and what it says.
///
/// The partitions are kept as read, never merged into one map (2026-10-30: the desk's plan
/// spent `on_basis` 1.6 s on each US `D1` commit, most of it merging every partition's sources
/// again, and the first KR plan after the 20:40 corporate-actions commit 4.3 s — five new
/// tickers made every factor-window month read again whole): a lane's bar looks its date up in
/// the partitions, newest first ([`MarketBasis::days_of`]), and a refresh replaces only the
/// partitions that moved and tops the kept ones up with the tickers the ledger reaches since.
#[derive(Clone, Debug, Default)]
struct MarketBasis {
    /// The `corporate_actions` (and, with rows, `symbol_master`) generations
    /// the ledger was read at (`price_basis::ledger_key`).
    actions_read: LedgerKey,
    /// `bars` `D1` partitions read for the sources, by partition (empty while
    /// the ledger is).
    bars_read: BTreeMap<String, Arc<PartitionRead>>,
    /// The tickers every partition of `bars_read` was read for: the ledger's when it was read,
    /// and every ticker the ledger has reached since while the partition stood. A ticker the
    /// ledger no longer reaches is never looked up ([`PriceBasisBook::series`] reads sources
    /// only for a lane a row reaches), so a partition read for more answers what a partition
    /// read for the ledger's tickers alone answers.
    read_for: Arc<BTreeSet<String>>,
    ledger: Arc<Ledger>,
    lineage: BasisLineage,
    /// The sources a book stated by parts was given ([`PriceBasisBook::from_parts`]); empty for
    /// a book read from the lake.
    stated: Days,
    /// The instants the rows (`price_basis::knowable_from`) and the break
    /// verdicts (`BreakVerdict::knowable_from`) become knowable, ascending.
    instants: Arc<Vec<i64>>,
}

/// The instants `ledger`'s rows and verdicts become knowable in `market`, ascending.
fn knowable_instants(market: MarketId, ledger: &Ledger) -> Arc<Vec<i64>> {
    let mut instants: Vec<i64> = ledger
        .rows()
        .map(|row| price_basis::knowable_from(row, market))
        .chain(ledger.verdicts().map(|verdict| verdict.knowable_from()))
        .collect();
    instants.sort_unstable();
    Arc::new(instants)
}

impl MarketBasis {
    /// `(partition, generation)` of every `D1` partition read.
    fn bars_generations(&self) -> Vec<(String, u64)> {
        self.bars_read
            .iter()
            .map(|(partition, part)| (partition.clone(), part.generation))
            .collect()
    }

    /// `ticker`'s days in each partition that holds it, the last partition (by name) first,
    /// then the stated ones: the first that holds a date says it — what one map of every
    /// partition merged in name order would say (a bar date lies in one partition only).
    fn days_of(&self, ticker: &str) -> Vec<&TickerDays> {
        self.bars_read
            .values()
            .rev()
            .filter_map(|part| part.days.get(ticker))
            .chain(self.stated.get(ticker))
            .map(Arc::as_ref)
            .collect()
    }
}

/// The grade's price basis per market (module doc). Empty = no ledger: every
/// lane is its stored series.
#[derive(Clone, Debug, Default)]
pub struct PriceBasisBook {
    /// The canonical lake root (`data/lake/canonical`); `None` = what was
    /// stated in memory ([`PriceBasisBook::from_parts`]) or nothing.
    root: Option<PathBuf>,
    markets: BTreeMap<&'static str, MarketBasis>,
    /// Bumped whenever a market's basis changes.
    generation: u64,
    /// `D1` partitions read since the book was built.
    partition_reads: u64,
    /// Read each `D1` partition's migration lineage through the process's
    /// `price_basis::BasisCache` ([`PriceBasisBook::sharing_lineage`]).
    shared_lineage: bool,
    /// Where a `D1` partition's rows are taken from first
    /// ([`PriceBasisBook::reading_months_from`]); `None` = the lake.
    months: Option<Months>,
}

/// One corporate action moving a ticker's price basis ([`PriceBasisBook::basis_moves`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BasisMove {
    /// The ex-date, `Date32`: the first session on the new basis.
    pub ex_day: i32,
    /// The kind's code (`SPLIT`, `BONUS_ISSUE`, …).
    pub kind: &'static str,
    /// The multiplier for prices before the ex-date, as resolved; `None` when not.
    pub price_factor: Option<String>,
}

/// The desk's month index as a source of a partition's rows ([`CommittedMonths`]).
#[derive(Clone)]
struct Months(Arc<dyn CommittedMonths>);

impl std::fmt::Debug for Months {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Months")
    }
}

/// The local date of `at_ns` in `market`.
fn local_date(market: MarketId, at_ns: i64) -> NaiveDate {
    local_datetime(at_ns, market_tz(market)).date_naive()
}

/// `market=<M>/tf=D1/period=YYYY-MM` of every month the factor window ending
/// at `today` reaches.
fn window_partitions(market: MarketId, today: NaiveDate) -> Vec<String> {
    let first = today - Duration::days(factor_history_days(market) + 31);
    let mut out = Vec::new();
    let (mut year, mut month) = (first.year(), first.month());
    while (year, month) <= (today.year(), today.month()) {
        out.push(format!(
            "market={}/tf=D1/period={year:04}-{month:02}",
            market.code()
        ));
        if month == 12 {
            year += 1;
            month = 1;
        } else {
            month += 1;
        }
    }
    out
}

/// The committed generation of every partition of `partitions` under
/// `dataset` that has one.
fn generations(
    root: &Path,
    dataset: &str,
    partitions: &[String],
) -> Result<Vec<(String, u64)>, String> {
    let mut out = Vec::new();
    for partition in partitions {
        let dir = layout::partition_dir(root, dataset, partition)
            .map_err(|error| format!("{dataset}/{partition}: {error}"))?;
        if let Some(generation) =
            layout::read_current(&dir).map_err(|error| format!("{dataset}/{partition}: {error}"))?
        {
            out.push((partition.clone(), generation));
        }
    }
    Ok(out)
}

impl PriceBasisBook {
    /// A book over the canonical lake at `root`, read by
    /// [`PriceBasisBook::refresh`].
    pub fn from_lake(root: PathBuf) -> PriceBasisBook {
        PriceBasisBook {
            root: Some(root),
            ..PriceBasisBook::default()
        }
    }

    /// This book reading each `D1` partition's migration lineage through the
    /// process's shared `stock_analysis::price_basis::BasisCache` — a walk kept
    /// per partition and continued from the generation it reached when the
    /// partition moves (`stock_lake::price_basis::LineageWalk`, which reads what
    /// a walk from generation 1 reads) — instead of walking every generation
    /// again ([`BasisLineage::read`]). The desk's book (2026-10-30: `on_basis`
    /// 9.1 s on the first KR page after a `D1` commit — the current month's 508
    /// manifests walked again). The same lineage either way.
    /// Its ledger is the shared cache's too (`BasisCache::ledger_keyed`, the chart's — read once
    /// per committed key, on the process's held symbol master).
    #[must_use]
    pub fn sharing_lineage(mut self) -> PriceBasisBook {
        self.shared_lineage = true;
        self
    }

    /// This book taking a `D1` partition's rows from `months` where it answers — the desk's
    /// month index, which holds every month decoded once per committed generation and answers
    /// only with exactly what `stock_stream::pipeline::read_committed_bars_of` gives
    /// ([`CommittedMonths`]) — and from the lake for the tickers it does not answer for
    /// (`rows_of`). The desk's book (2026-10-30: each US `D1` commit cost the plan's
    /// `on_basis` 1.6 s, the month read again whole). The same sources either way.
    #[must_use]
    pub fn reading_months_from(mut self, months: Arc<dyn CommittedMonths>) -> PriceBasisBook {
        self.months = Some(Months(months));
        self
    }

    /// A book stating `market`'s ledger, the lineage of its bars' sources and
    /// each reached ticker's bar sources by `Date32` — what a test or a replay
    /// states directly.
    pub fn from_parts(
        market: MarketId,
        ledger: Ledger,
        lineage: BasisLineage,
        sources: HashMap<String, BTreeMap<i32, String>>,
    ) -> PriceBasisBook {
        let stated = sources
            .into_iter()
            .map(|(ticker, sources)| {
                let days = TickerDays {
                    sources,
                    received: BTreeMap::new(),
                };
                (ticker, Arc::new(days))
            })
            .collect();
        PriceBasisBook {
            root: None,
            markets: BTreeMap::from([(
                market.code(),
                MarketBasis {
                    instants: knowable_instants(market, &ledger),
                    ledger: Arc::new(ledger),
                    lineage,
                    stated,
                    ..MarketBasis::default()
                },
            )]),
            generation: 1,
            partition_reads: 0,
            shared_lineage: false,
            months: None,
        }
    }

    /// What the book says of `market` at `now_ns` — changes only when a row
    /// becomes knowable or the basis is read again.
    pub fn stamp(&self, market: MarketId, now_ns: i64) -> u64 {
        let known = self.markets.get(market.code()).map_or(0, |basis| {
            basis.instants.partition_point(|at| *at <= now_ns)
        });
        self.generation.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ known as u64
    }

    /// Rows held for `market`.
    pub fn rows(&self, market: MarketId) -> usize {
        self.markets
            .get(market.code())
            .map_or(0, |basis| basis.ledger.row_count())
    }

    /// Reads again what moved of every market (module doc): the ledger when
    /// a `corporate_actions` partition's generation moved, and — while the
    /// ledger has rows — each factor-window `D1` partition whose generation
    /// moved or that entered the window; a partition that stood is read again
    /// only for the tickers the ledger reaches that it was not read for.
    /// Whether anything changed; `Err` names what
    /// could not be read — the basis already held stays.
    pub fn refresh(&mut self, markets: &[MarketId], now_ns: i64) -> Result<bool, String> {
        let Some(root) = self.root.clone() else {
            return Ok(false);
        };
        let mut changed = false;
        for &market in markets {
            let held = self.markets.get(market.code());
            let (actions_read, ledger) = ledger_of(&root, market, held, self.shared_lineage)?;
            let window = if ledger.is_empty() {
                Vec::new()
            } else {
                generations(
                    &root,
                    BARS_DATASET,
                    &window_partitions(market, local_date(market, now_ns)),
                )?
            };
            let wanted: BTreeSet<String> =
                ledger.tickers().into_iter().map(str::to_owned).collect();
            if held.is_some_and(|basis| {
                basis.actions_read == actions_read
                    && basis.bars_generations() == window
                    && basis.read_for.is_superset(&wanted)
            }) {
                continue;
            }
            // The partitions that stood are kept, read for the tickers they were and topped
            // up with the ones the ledger reaches since; the ones that moved are read again.
            let (read_for, added) = match held.filter(|basis| !basis.bars_read.is_empty()) {
                Some(basis) => {
                    let added: BTreeSet<String> =
                        wanted.difference(&basis.read_for).cloned().collect();
                    let mut read_for = (*basis.read_for).clone();
                    read_for.extend(added.iter().cloned());
                    (read_for, added)
                }
                None => (wanted, BTreeSet::new()),
            };
            let reading = Reading {
                root: &root,
                market,
                months: self.months.as_ref().map(|months| months.0.as_ref()),
                shared_lineage: self.shared_lineage,
            };
            // Each partition read apart (DESK-1101 P3-4: a boot reads ~47 of them, one after
            // another before), on up to `BASIS_READ_THREADS` threads when more than one is read,
            // then taken in the window's order: the reads counted and the first refusal
            // returned are the ones the reads in order count and return.
            let kept_of = |partition: &String, generation: u64| {
                held.and_then(|basis| basis.bars_read.get(partition))
                    .filter(|part| part.generation == generation)
            };
            let to_read = window
                .iter()
                .filter(|(partition, generation)| {
                    !added.is_empty() || kept_of(partition, *generation).is_none()
                })
                .count();
            let threads = if to_read > 1 { BASIS_READ_THREADS } else { 1 };
            let read =
                newest_first_map(&window, threads, |(partition, generation)| {
                    match kept_of(partition, *generation) {
                        Some(part) if added.is_empty() => PartRead::Kept(Arc::clone(part)),
                        Some(part) => {
                            PartRead::Read(reading.topped_up(part, &added, &read_for, partition))
                        }
                        None => PartRead::Read(
                            reading
                                .read(&read_for, partition, *generation)
                                .map(Arc::new),
                        ),
                    }
                });
            let mut parts: BTreeMap<String, Arc<PartitionRead>> = BTreeMap::new();
            for ((partition, _), part) in window.iter().zip(read) {
                let part = match part {
                    PartRead::Kept(part) => part,
                    PartRead::Read(read) => {
                        self.partition_reads += 1;
                        read?
                    }
                };
                parts.insert(partition.clone(), part);
            }
            let instants = match held {
                Some(basis) if Arc::ptr_eq(&basis.ledger, &ledger) => Arc::clone(&basis.instants),
                _ => knowable_instants(market, &ledger),
            };
            let basis = MarketBasis {
                actions_read,
                lineage: BasisLineage::union(parts.values().map(|part| &part.lineage)),
                bars_read: parts,
                read_for: Arc::new(read_for),
                ledger,
                stated: Days::new(),
                instants,
            };
            self.markets.insert(market.code(), basis);
            self.generation += 1;
            changed = true;
        }
        Ok(changed)
    }

    /// Whether [`PriceBasisBook::refresh`] of `market` at `now_ns` would read
    /// nothing — its own comparison (the ledger key, the factor window's
    /// committed generations, the tickers the ledger reaches all read) made on the
    /// committed generations alone: no ledger, no partition and no copy of
    /// the ledger is read, and `self` is not changed, so a reader sharing a
    /// book checks it with no lock held. `Ok(false)`: a refresh would read
    /// again (or `market` was never read); `Err`: the read a refresh would
    /// fail on first, in its words. A book stated by parts is always current
    /// (its refresh reads nothing).
    pub fn is_current(&self, market: MarketId, now_ns: i64) -> Result<bool, String> {
        let Some(root) = self.root.as_deref() else {
            return Ok(true);
        };
        let actions_read = price_basis::ledger_key(root, market)
            .map_err(|error| format!("{CORPORATE_ACTIONS_DATASET} {}: {error}", market.code()))?;
        let Some(held) = self.markets.get(market.code()) else {
            return Ok(false);
        };
        if held.actions_read != actions_read {
            return Ok(false);
        }
        let window = if held.ledger.is_empty() {
            Vec::new()
        } else {
            generations(
                root,
                BARS_DATASET,
                &window_partitions(market, local_date(market, now_ns)),
            )?
        };
        Ok(held.bars_generations() == window
            && held
                .ledger
                .tickers()
                .into_iter()
                .all(|ticker| held.read_for.contains(ticker)))
    }

    /// `D1` partitions of `market` read for the bar sources, with their
    /// generations (diagnostics and tests).
    pub fn bars_read(&self, market: MarketId) -> Vec<(String, u64)> {
        self.markets
            .get(market.code())
            .map_or_else(Vec::new, MarketBasis::bars_generations)
    }

    /// Bumped whenever a market's basis changes: a cache of views keys on it.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Partition reads of `D1` bars this book has made since it was built
    /// (diagnostics and tests: an unchanged lake reads none).
    pub fn partition_reads(&self) -> u64 {
        self.partition_reads
    }

    /// `ticker`'s lane (`market`'s completed daily bars, oldest first) on its
    /// price basis as of `now_ns` (module doc). `calendar` places a KR action
    /// by its record date — read only when a row reaches the lane.
    pub fn series(
        &self,
        market: MarketId,
        ticker: &str,
        lane: &[Bar],
        calendar: Option<&dyn MarketCalendar>,
        now_ns: i64,
    ) -> BasisSeries {
        static EMPTY: std::sync::OnceLock<MarketBasis> = std::sync::OnceLock::new();
        let basis = self
            .markets
            .get(market.code())
            .unwrap_or_else(|| EMPTY.get_or_init(MarketBasis::default));
        let dates: Vec<i32> = lane
            .iter()
            .map(|bar| price_basis::bar_date(market, bar.ts_ns()))
            .collect();
        let rows = lane
            .last()
            .and_then(|last| basis.ledger.for_ticker(ticker, last.ts_ns()))
            .map(|(_, rows)| rows);
        let reached = rows.is_some();
        let (bar_basis, sessions): (Option<Vec<BarBasis>>, Vec<i32>) = if reached {
            let (names, received) = bar_sources(basis, ticker, &dates);
            (
                Some(basis.lineage.basis_received(&dates, &names, &received)),
                sessions_of(calendar, lane, market),
            )
        } else {
            (None, Vec::new())
        };
        match price_basis::view(
            ticker,
            market,
            lane,
            &dates,
            bar_basis.as_deref(),
            &basis.ledger,
            &sessions,
            &price_basis::as_of(market, now_ns),
        ) {
            Ok(view) => {
                // The receipt of every row behind a factor that moved a bar.
                let factors_known_at = view
                    .applied
                    .iter()
                    .flat_map(|at| &view.actions[*at].rows)
                    .filter_map(|(id, revision)| {
                        rows?
                            .iter()
                            .find(|row| row.action_row_id == *id && row.revision == *revision)
                    })
                    .map(|row| price_basis::knowable_from(row, market))
                    .max();
                let last_date = dates.last().copied().unwrap_or(i32::MIN);
                let next_rebase = view
                    .actions
                    .iter()
                    .filter(|action| {
                        !matches!(action.status, FactorStatus::NotApplicable { .. })
                            && action.price_factor != Some(Ratio::ONE)
                    })
                    .filter_map(|action| action.anchor())
                    .filter(|ex| *ex > last_date)
                    .min()
                    .and_then(stock_analysis::time::date_of);
                BasisSeries {
                    bars: view.kernel_bars(),
                    segments: view.segments(DEFAULT_GAP_DAYS),
                    adjusted: !view.applied.is_empty(),
                    after_last_cut: view.cuts.last().map_or(0, |cut| cut.index),
                    factor_revision: view.factor_revision,
                    factors_known_at,
                    next_rebase,
                }
            }
            Err(_) => BasisSeries::cut_everywhere(lane),
        }
    }

    /// The `source_id` of `ticker`'s bar on each of `dates` (`""` = none read) and the market
    /// date each bar row was received on (the bar's own date where none was read) — what
    /// [`PriceBasisBook::series`] reads a reached lane's bar basis from (diagnostics and tests:
    /// two books over one lake answer the same).
    pub fn bar_sources(
        &self,
        market: MarketId,
        ticker: &str,
        dates: &[i32],
    ) -> (Vec<String>, Vec<i32>) {
        let Some(basis) = self.markets.get(market.code()) else {
            return (vec![String::new(); dates.len()], dates.to_vec());
        };
        let (names, received) = bar_sources(basis, ticker, dates);
        (names.into_iter().map(str::to_owned).collect(), received)
    }

    /// Whether a ledger row or a break verdict of `market` reaches `ticker`'s
    /// lane ending at `last_ns` — at any instant, as [`PriceBasisBook::series`]
    /// reads it: a lane neither reaches is its stored series and needs no view.
    pub fn reaches(&self, market: MarketId, ticker: &str, last_ns: i64) -> bool {
        self.markets
            .get(market.code())
            .is_some_and(|basis| basis.ledger.reaches(ticker, last_ns))
    }

    /// The capital actions moving `ticker`'s share count as knowable at `now_ns`
    /// (`plan/LIVE.md` LIVE-12): the ledger this book read, by the rule execd reconciles
    /// broker holdings with (`execution::share_actions`). `None` = no ledger read for
    /// `market` — nothing is known, which is not "no action".
    pub(crate) fn share_actions(
        &self,
        market: MarketId,
        ticker: &str,
        now_ns: i64,
    ) -> Option<Result<crate::execution::share_actions::ShareActions, String>> {
        let basis = self.markets.get(market.code())?;
        Some(crate::execution::share_actions::share_actions(
            &basis.ledger,
            market,
            ticker,
            now_ns,
        ))
    }

    /// The corporate actions of `ticker` that move its price basis — a split or reverse split, a
    /// bonus issue, a capital reduction, a rights issue, a spin-off; never a cash dividend, a
    /// merger, a rename or a delisting — as knowable at `now_ns`, each with its ex-date (`Date32`,
    /// the first session on the new basis) and the price factor when one is resolved, oldest
    /// first (OVERHAUL-1103 O-21: an unfilled candidate's scenario stated on the old basis). An
    /// action no ex-date places is left out — the lane cannot be put on its basis either. `None` =
    /// no ledger read for `market` (nothing is known, which is not "no action").
    pub(crate) fn basis_moves(
        &self,
        market: MarketId,
        ticker: &str,
        now_ns: i64,
    ) -> Option<Result<Vec<BasisMove>, String>> {
        use stock_domain::canonical::CorporateActionKind as Kind;
        let basis = self.markets.get(market.code())?;
        let Some((_, rows)) = basis.ledger.for_ticker(ticker, now_ns) else {
            return Some(Ok(Vec::new()));
        };
        Some(
            stock_data::adjust::resolve_actions(
                rows,
                &price_basis::as_of(market, now_ns),
                &[],
                &|_, _| None,
                &stock_data::adjust::ResolveConfig::default(),
            )
            .map(|resolved| {
                let mut moves: Vec<BasisMove> = resolved
                    .into_iter()
                    .filter(|action| {
                        matches!(
                            action.kind,
                            Kind::Split
                                | Kind::ReverseSplit
                                | Kind::BonusIssue
                                | Kind::CapitalReduction
                                | Kind::Rights
                                | Kind::Spinoff
                        )
                    })
                    .filter_map(|action| {
                        Some(BasisMove {
                            ex_day: action.ex_date?,
                            kind: action.kind.code(),
                            price_factor: action.price_factor.map(|factor| factor.to_string()),
                        })
                    })
                    .collect();
                moves.sort_by_key(|moved| moved.ex_day);
                moves
            })
            .map_err(|error| error.to_string()),
        )
    }

    /// The corporate actions of `ticker` whose ex-date is `ex_day` (`Date32`), as
    /// knowable at `now_ns` — the input of the KRX reference price
    /// (`stock_data::order_price::kr_reference_price`, 2a). `None` = no ledger read
    /// for `market` (the reference is then not known); `Some(Ok(empty))` = the ledger
    /// holds none on that day.
    pub(crate) fn ex_day_actions(
        &self,
        market: MarketId,
        ticker: &str,
        ex_day: i32,
        now_ns: i64,
    ) -> Option<Result<Vec<stock_data::adjust::ResolvedAction>, String>> {
        let basis = self.markets.get(market.code())?;
        let Some((_, rows)) = basis.ledger.for_ticker(ticker, now_ns) else {
            return Some(Ok(Vec::new()));
        };
        Some(
            stock_data::adjust::resolve_actions(
                rows,
                &price_basis::as_of(market, now_ns),
                &[],
                &|_, _| None,
                &stock_data::adjust::ResolveConfig::default(),
            )
            .map(|resolved| {
                resolved
                    .into_iter()
                    .filter(|action| action.ex_date == Some(ex_day))
                    .collect()
            })
            .map_err(|error| error.to_string()),
        )
    }

    /// The price multiplier that carries `ticker`'s daily lane, ending on the session
    /// `last_date` (`Date32`), onto the basis of the session `now_ns` is in
    /// (`plan/LIVE.md` LIVE-12 4/4): the product of the price factors of the share
    /// actions knowable at `now_ns` whose ex-date is past `last_date` and has begun.
    /// `None` = none, or one of that stretch states no factor (nothing to carry the
    /// lane by), or no ledger read.
    pub(crate) fn forward_factor(
        &self,
        market: MarketId,
        ticker: &str,
        last_date: i32,
        now_ns: i64,
    ) -> Option<stock_data::adjust::Ratio> {
        let actions = self.share_actions(market, ticker, now_ns)?.ok()?;
        let past = |date: &str| {
            stock_domain::canonical::date32_from_iso(date).is_ok_and(|day| day > last_date)
        };
        if actions.unresolved.iter().any(|action| past(&action.date)) {
            return None;
        }
        let mut multiplier = stock_data::adjust::Ratio::ONE;
        let mut any = false;
        for action in actions.known.iter().filter(|action| past(&action.ex_date)) {
            // Shares move by `num/den`, prices by its reciprocal.
            let price = stock_data::adjust::Ratio::new(
                i128::from(action.share.factor.den()),
                i128::from(action.share.factor.num()),
            )
            .ok()?;
            multiplier = multiplier.checked_mul(price).ok()?;
            any = true;
        }
        any.then_some(multiplier)
    }
}

/// The session dates `calendar` opens from `lane`'s first bar through
/// [`SESSIONS_PAST_DAYS`] past its last (days it does not know are left out).
fn sessions_of(calendar: Option<&dyn MarketCalendar>, lane: &[Bar], market: MarketId) -> Vec<i32> {
    let (Some(calendar), Some(first), Some(last)) = (calendar, lane.first(), lane.last()) else {
        return Vec::new();
    };
    let mut day = local_date(market, first.ts_ns());
    let end = local_date(market, last.ts_ns()) + Duration::days(SESSIONS_PAST_DAYS);
    let mut out = Vec::new();
    while day <= end {
        if calendar.is_open_day(day) == Some(true) {
            out.push(stock_analysis::time::date32(day));
        }
        let Some(next) = day.succ_opt() else { break };
        day = next;
    }
    out
}

/// `ticker`'s bar sources on `dates` in `basis` and the market date each bar row was received
/// on ([`PriceBasisBook::bar_sources`]).
fn bar_sources<'a>(
    basis: &'a MarketBasis,
    ticker: &str,
    dates: &[i32],
) -> (Vec<&'a str>, Vec<i32>) {
    let known = basis.days_of(ticker);
    let names = dates
        .iter()
        .map(|date| {
            known
                .iter()
                .find_map(|days| days.sources.get(date))
                .map_or("", String::as_str)
        })
        .collect();
    let received = dates
        .iter()
        .map(|date| {
            known
                .iter()
                .find_map(|days| days.received.get(date))
                .copied()
                .unwrap_or(*date)
        })
        .collect();
    (names, received)
}

/// The ledger of `market` under `root` and the key it was read at: the one `held` holds while
/// the key has not moved, else read — through the process's `BasisCache` when `shared`
/// ([`PriceBasisBook::sharing_lineage`]: the chart's, read once per key), else from the lake.
fn ledger_of(
    root: &Path,
    market: MarketId,
    held: Option<&MarketBasis>,
    shared: bool,
) -> Result<(LedgerKey, Arc<Ledger>), String> {
    let key = price_basis::ledger_key(root, market)
        .map_err(|error| format!("{CORPORATE_ACTIONS_DATASET} {}: {error}", market.code()))?;
    if let Some(basis) = held.filter(|basis| basis.actions_read == key) {
        return Ok((key, Arc::clone(&basis.ledger)));
    }
    let read = if shared {
        price_basis::BasisCache::global().ledger_keyed(root, market)
    } else {
        price_basis::load_ledger(root, market).map(|ledger| (key, Arc::new(ledger)))
    };
    read.map_err(|error| format!("ledger {}: {error}", market.code()))
}

/// How many sets a refresh asks the month index for in one partition ([`rows_of`]) before it
/// reads the partition from the lake instead: the halving that isolates the tickers the index
/// does not answer for asks about twice their number times the halvings, so this many isolates
/// a few dozen of thousands; more (or a partition that moved while it was asked) is one lake
/// read.
const MONTHS_ASK_LIMIT: usize = 512;

/// Threads a refresh reads a market's `D1` partitions on, at most, when it reads more than one
/// ([`PriceBasisBook::refresh`]): each holds one partition's batches at a time.
const BASIS_READ_THREADS: usize = 4;

/// One factor-window partition of a refresh: the one the book holds, or what reading it gave.
enum PartRead {
    Kept(Arc<PartitionRead>),
    Read(Result<Arc<PartitionRead>, String>),
}

/// `f` of every item, in the items' order, computed on the calling thread and up to
/// `threads - 1` more, each taking the next item not taken yet from the last one back — a
/// window's newest months, the ones whose lineage walks the most generations (2026-11-02: the US
/// current month 805 manifests, 269 MB), are started first and the older ones fill in beside
/// them. A thread that could not be started takes nothing; a panic of one is the caller's.
fn newest_first_map<T: Sync, R: Send>(
    items: &[T],
    threads: usize,
    f: impl Fn(&T) -> R + Sync,
) -> Vec<R> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let threads = threads.min(items.len());
    if threads <= 1 {
        return items.iter().map(&f).collect();
    }
    let taken = AtomicUsize::new(0);
    let take = || {
        let mut done = Vec::new();
        loop {
            let nth = taken.fetch_add(1, Ordering::Relaxed);
            let Some(index) = items.len().checked_sub(nth + 1) else {
                break;
            };
            done.push((index, f(&items[index])));
        }
        done
    };
    let take = &take;
    let mut done: Vec<(usize, R)> = std::thread::scope(|scope| {
        let others: Vec<_> = (1..threads)
            .filter_map(|_| {
                std::thread::Builder::new()
                    .name("basis-read".into())
                    .spawn_scoped(scope, take)
                    .ok()
            })
            .collect();
        let mut done = take();
        for other in others {
            done.extend(
                other
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
            );
        }
        done
    });
    done.sort_unstable_by_key(|(index, _)| *index);
    done.into_iter().map(|(_, read)| read).collect()
}

/// How a refresh reads the `D1` partitions of one market ([`Reading::read`],
/// [`Reading::topped_up`]).
struct Reading<'a> {
    root: &'a Path,
    market: MarketId,
    /// [`PriceBasisBook::reading_months_from`].
    months: Option<&'a dyn CommittedMonths>,
    /// [`PriceBasisBook::sharing_lineage`].
    shared_lineage: bool,
}

impl Reading<'_> {
    /// One `D1` partition (committed at `generation` when its `CURRENT` was read) read for
    /// `tickers`: their days and its migration lineage. A generation committed since is read
    /// as it is, under its own number — the next refresh sees the partition as current.
    fn read(
        &self,
        tickers: &BTreeSet<String>,
        partition: &str,
        generation: u64,
    ) -> Result<PartitionRead, String> {
        let mut part = PartitionRead {
            generation,
            ..PartitionRead::default()
        };
        // Only `tickers`' rows decoded (DESK-1101 P3-4: every row of the factor window's ~47
        // months was decoded at each boot to keep the ledger's tickers): the `D1` rule is per
        // instrument and session, so their rows are the ones the whole read gives, and the
        // generation and its files' verdicts are the whole read's (`read_committed_bars_of`).
        let committed = match self.months {
            Some(months) => rows_of(self.root, partition, tickers, months)?,
            None => read_committed_bars_of(self.root, partition, tickers)
                .map_err(|error| format!("{BARS_DATASET}/{partition}: {error}"))?,
        };
        if let Some(committed) = committed {
            verified(&committed, partition)?;
            part.generation = committed.generation;
            part.days = days_of_rows(self.market, tickers, &committed.rows);
        }
        part.lineage = if self.shared_lineage {
            price_basis::BasisCache::global()
                .lineage(self.root, &[(partition.to_owned(), part.generation)])
        } else {
            BasisLineage::read(self.root, &[partition.to_owned()])
        }
        .map_err(|error| format!("migration lineage {partition}: {error}"))?;
        Ok(part)
    }

    /// `part` — a partition that stood, read for `read_for` less `added` — with the days of
    /// the tickers `added` read at its generation; read again for all of `read_for` when its
    /// `CURRENT` moved since it was listed.
    fn topped_up(
        &self,
        part: &Arc<PartitionRead>,
        added: &BTreeSet<String>,
        read_for: &BTreeSet<String>,
        partition: &str,
    ) -> Result<Arc<PartitionRead>, String> {
        let committed = match self.months {
            Some(months) => rows_of(self.root, partition, added, months)?,
            None => read_committed_bars_of(self.root, partition, added)
                .map_err(|error| format!("{BARS_DATASET}/{partition}: {error}"))?,
        };
        match committed {
            Some(committed) if committed.generation == part.generation => {
                verified(&committed, partition)?;
                let mut days = part.days.clone();
                days.extend(days_of_rows(self.market, added, &committed.rows));
                Ok(Arc::new(PartitionRead {
                    generation: part.generation,
                    days,
                    lineage: part.lineage.clone(),
                }))
            }
            _ => Ok(Arc::new(self.read(read_for, partition, part.generation)?)),
        }
    }
}

/// `committed` when every file of it verified.
fn verified(committed: &CommittedBars, partition: &str) -> Result<(), String> {
    if committed.quarantined.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "{BARS_DATASET}/{partition} generation {} has files that did not verify",
            committed.generation
        ))
    }
}

/// The days of `tickers` in `rows`, in the read's order (a later row of a date stands — a
/// label's revisions come in ascending order).
fn days_of_rows(market: MarketId, tickers: &BTreeSet<String>, rows: &[BarRow]) -> Days {
    let mut out: HashMap<String, TickerDays> = HashMap::new();
    for row in rows {
        if !tickers.contains(row.instrument_id.as_str()) {
            continue;
        }
        let day = price_basis::bar_date(market, row.ts_ns);
        if !out.contains_key(row.instrument_id.as_str()) {
            out.insert(row.instrument_id.clone(), TickerDays::default());
        }
        let Some(days) = out.get_mut(row.instrument_id.as_str()) else {
            continue;
        };
        days.sources.insert(day, row.source_id.clone());
        days.received
            .insert(day, price_basis::bar_date(market, row.pit_available_at_ns));
    }
    out.into_iter()
        .map(|(ticker, days)| (ticker, Arc::new(days)))
        .collect()
}

/// What `read_committed_bars_of(root, partition, tickers)` gives now (the rows of `tickers`,
/// each ticker's in the read's order), taken from `months` for the tickers it answers for and
/// from the lake for the rest. The month index answers a set only when it answers for every
/// ticker of it ([`CommittedMonths`]: a ticker with a no-trade or gap session in the month, or
/// a row the index cannot give back exactly, is read), so a set it refuses is halved until
/// those tickers stand alone, and they are read from the lake in one read. Every answer is of
/// the one generation the index holds; when the index holds none of the partition now, a
/// commit lands while it is asked, or the halving asks more than [`MONTHS_ASK_LIMIT`] sets, the
/// partition is read from the lake for all of `tickers`. `None` = no committed generation.
fn rows_of(
    root: &Path,
    partition: &str,
    tickers: &BTreeSet<String>,
    months: &dyn CommittedMonths,
) -> Result<Option<CommittedBars>, String> {
    let from_lake = |tickers: &BTreeSet<String>| {
        read_committed_bars_of(root, partition, tickers)
            .map_err(|error| format!("{BARS_DATASET}/{partition}: {error}"))
    };
    // The generation the index holds the month at, if it answers for it at all now.
    let Some(mut answered) = months.committed_of(root, partition, &BTreeSet::new()) else {
        return from_lake(tickers);
    };
    let mut unanswered: BTreeSet<String> = BTreeSet::new();
    let mut pending: Vec<Vec<&String>> = vec![tickers.iter().collect()];
    let mut asked = 0usize;
    while let Some(set) = pending.pop() {
        if set.is_empty() {
            continue;
        }
        asked += 1;
        if asked > MONTHS_ASK_LIMIT {
            return from_lake(tickers);
        }
        let ask: BTreeSet<String> = set.iter().map(|ticker| (*ticker).clone()).collect();
        match months.committed_of(root, partition, &ask) {
            Some(bars) if bars.generation == answered.generation => answered.rows.extend(bars.rows),
            Some(_) => return from_lake(tickers),
            None if set.len() == 1 => unanswered.extend(ask),
            None => {
                let (first, second) = set.split_at(set.len() / 2);
                pending.push(second.to_vec());
                pending.push(first.to_vec());
            }
        }
    }
    if unanswered.is_empty() {
        return Ok(Some(answered));
    }
    match from_lake(&unanswered)? {
        Some(read) if read.generation == answered.generation => {
            answered.rows.extend(read.rows);
            answered.quarantined.extend(read.quarantined);
            Ok(Some(answered))
        }
        _ => from_lake(tickers),
    }
}

#[cfg(test)]
mod tests {
    use super::newest_first_map;

    /// Every item's result in the items' order, whatever the threads and however the items fall
    /// to them: fewer items than threads, one thread, none.
    #[test]
    fn newest_first_map_keeps_the_items_order() {
        for len in [0_usize, 1, 2, 5, 17, 64] {
            let items: Vec<usize> = (0..len).collect();
            let expected: Vec<usize> = items.iter().map(|n| n * n + 1).collect();
            for threads in [0, 1, 2, 3, 4, 8, 100] {
                assert_eq!(
                    newest_first_map(&items, threads, |n| n * n + 1),
                    expected,
                    "{len} items on {threads} threads"
                );
            }
        }
    }
}
