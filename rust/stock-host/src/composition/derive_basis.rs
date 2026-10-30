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
//! that entered the window; one that left it is dropped) — and a market where
//! nothing moved is not read at all. [`PriceBasisBook::stamp`] changes with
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
use stock_stream::pipeline::{BARS_DATASET, read_committed_bars};

use super::derive_grade::factor_history_days;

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

/// One `bars` `D1` partition as read for a market's basis: its generation,
/// the bar sources of the tickers the ledger reached then, the market date
/// each of those bar rows was received on, and its migration lineage.
#[derive(Clone, Debug, Default)]
struct PartitionRead {
    generation: u64,
    sources: Sources,
    received: Received,
    lineage: BasisLineage,
}

/// What one market's basis was read from, and what it says.
#[derive(Clone, Debug, Default)]
struct MarketBasis {
    /// The `corporate_actions` (and, with rows, `symbol_master`) generations
    /// the ledger was read at (`price_basis::ledger_key`).
    actions_read: LedgerKey,
    /// `bars` `D1` partitions read for the sources, by partition (empty while
    /// the ledger is).
    bars_read: BTreeMap<String, PartitionRead>,
    /// The tickers `bars_read` was read for (the ledger's, then).
    read_for: BTreeSet<String>,
    ledger: Ledger,
    lineage: BasisLineage,
    /// Ticker → `Date32` → the `source_id` of its bar (the tickers a row reaches).
    sources: Sources,
    /// Ticker → `Date32` → the market date its bar row was received on (read
    /// from the lake; a book stated by parts has none and falls back to the
    /// bar date) — a migrated provider history is adjusted through the day it
    /// was fetched (`stock_data::adjust::assign_basis_received`).
    received: Received,
    /// The instants the rows (`price_basis::knowable_from`) and the break
    /// verdicts (`BreakVerdict::knowable_from`) become knowable, ascending.
    instants: Vec<i64>,
}

impl MarketBasis {
    fn new(
        market: MarketId,
        ledger: Ledger,
        lineage: BasisLineage,
        sources: Sources,
    ) -> MarketBasis {
        let mut instants: Vec<i64> = ledger
            .rows()
            .map(|row| price_basis::knowable_from(row, market))
            .chain(ledger.verdicts().map(|verdict| verdict.knowable_from()))
            .collect();
        instants.sort_unstable();
        MarketBasis {
            ledger,
            lineage,
            sources,
            instants,
            ..MarketBasis::default()
        }
    }

    /// The basis of `parts` (by partition): their sources, receipt days and
    /// lineage merged (a bar date lies in one partition only).
    fn of_parts(
        market: MarketId,
        ledger: Ledger,
        actions_read: LedgerKey,
        read_for: BTreeSet<String>,
        parts: BTreeMap<String, PartitionRead>,
    ) -> MarketBasis {
        let mut sources: Sources = HashMap::new();
        let mut received: Received = HashMap::new();
        for part in parts.values() {
            for (ticker, days) in &part.sources {
                sources
                    .entry(ticker.clone())
                    .or_default()
                    .extend(days.iter().map(|(day, source)| (*day, source.clone())));
            }
            for (ticker, days) in &part.received {
                received
                    .entry(ticker.clone())
                    .or_default()
                    .extend(days.iter().map(|(day, on)| (*day, *on)));
            }
        }
        let lineage = BasisLineage::union(parts.values().map(|part| &part.lineage));
        let mut basis = MarketBasis::new(market, ledger, lineage, sources);
        basis.received = received;
        basis.actions_read = actions_read;
        basis.bars_read = parts;
        basis.read_for = read_for;
        basis
    }

    /// `(partition, generation)` of every `D1` partition read.
    fn bars_generations(&self) -> Vec<(String, u64)> {
        self.bars_read
            .iter()
            .map(|(partition, part)| (partition.clone(), part.generation))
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
    #[must_use]
    pub fn sharing_lineage(mut self) -> PriceBasisBook {
        self.shared_lineage = true;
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
        PriceBasisBook {
            root: None,
            markets: BTreeMap::from([(
                market.code(),
                MarketBasis::new(market, ledger, lineage, sources),
            )]),
            generation: 1,
            partition_reads: 0,
            shared_lineage: false,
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
    /// moved or that entered the window (all of them when the tickers the
    /// ledger reaches changed). Whether anything changed; `Err` names what
    /// could not be read — the basis already held stays.
    pub fn refresh(&mut self, markets: &[MarketId], now_ns: i64) -> Result<bool, String> {
        let Some(root) = self.root.clone() else {
            return Ok(false);
        };
        let mut changed = false;
        for &market in markets {
            let actions_read = price_basis::ledger_key(&root, market).map_err(|error| {
                format!("{CORPORATE_ACTIONS_DATASET} {}: {error}", market.code())
            })?;
            let held = self.markets.get(market.code());
            let ledger = match held {
                Some(basis) if basis.actions_read == actions_read => basis.ledger.clone(),
                _ => price_basis::load_ledger(&root, market)
                    .map_err(|error| format!("ledger {}: {error}", market.code()))?,
            };
            let window = if ledger.is_empty() {
                Vec::new()
            } else {
                generations(
                    &root,
                    BARS_DATASET,
                    &window_partitions(market, local_date(market, now_ns)),
                )?
            };
            let read_for: BTreeSet<String> =
                ledger.tickers().into_iter().map(str::to_owned).collect();
            if held.is_some_and(|basis| {
                basis.actions_read == actions_read
                    && basis.bars_generations() == window
                    && basis.read_for == read_for
            }) {
                continue;
            }
            // Only the partitions that moved are read again.
            let reusable = held.filter(|basis| basis.read_for == read_for);
            let mut parts: BTreeMap<String, PartitionRead> = BTreeMap::new();
            for (partition, generation) in &window {
                let kept = reusable
                    .and_then(|basis| basis.bars_read.get(partition))
                    .filter(|part| part.generation == *generation);
                let part = match kept {
                    Some(part) => part.clone(),
                    None => {
                        self.partition_reads += 1;
                        read_partition(
                            &root,
                            market,
                            &read_for,
                            partition,
                            *generation,
                            self.shared_lineage,
                        )?
                    }
                };
                parts.insert(partition.clone(), part);
            }
            let basis = MarketBasis::of_parts(market, ledger, actions_read, read_for, parts);
            self.markets.insert(market.code(), basis);
            self.generation += 1;
            changed = true;
        }
        Ok(changed)
    }

    /// Whether [`PriceBasisBook::refresh`] of `market` at `now_ns` would read
    /// nothing — its own comparison (the ledger key, the factor window's
    /// committed generations, the tickers the ledger reaches) made on the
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
                .read_for
                .iter()
                .map(String::as_str)
                .eq(held.ledger.tickers()))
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
            let known = basis.sources.get(ticker);
            let names: Vec<&str> = dates
                .iter()
                .map(|date| {
                    known
                        .and_then(|by_date| by_date.get(date))
                        .map_or("", String::as_str)
                })
                .collect();
            let receipts = basis.received.get(ticker);
            let received: Vec<i32> = dates
                .iter()
                .map(|date| {
                    receipts
                        .and_then(|by_date| by_date.get(date))
                        .copied()
                        .unwrap_or(*date)
                })
                .collect();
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

/// Ticker → `Date32` → the `source_id` of its bar.
type Sources = HashMap<String, BTreeMap<i32, String>>;
/// Ticker → `Date32` → the market date its bar row was received on.
type Received = HashMap<String, BTreeMap<i32, i32>>;

/// One `D1` partition (committed at `generation` when its `CURRENT` was
/// read): the bar sources of `tickers`, the market date each of their rows
/// was received on, and its migration lineage. A generation committed since
/// is read as it is, under its own number — the next refresh sees the
/// partition as current. `shared` = the lineage through the shared cache
/// ([`PriceBasisBook::sharing_lineage`]).
fn read_partition(
    root: &Path,
    market: MarketId,
    tickers: &BTreeSet<String>,
    partition: &str,
    generation: u64,
    shared: bool,
) -> Result<PartitionRead, String> {
    let mut part = PartitionRead {
        generation,
        ..PartitionRead::default()
    };
    if let Some(committed) = read_committed_bars(root, partition)
        .map_err(|error| format!("{BARS_DATASET}/{partition}: {error}"))?
    {
        if !committed.quarantined.is_empty() {
            return Err(format!(
                "{BARS_DATASET}/{partition} generation {} has files that did not verify",
                committed.generation
            ));
        }
        part.generation = committed.generation;
        for row in &committed.rows {
            if !tickers.contains(row.instrument_id.as_str()) {
                continue;
            }
            let day = price_basis::bar_date(market, row.ts_ns);
            part.sources
                .entry(row.instrument_id.clone())
                .or_default()
                .insert(day, row.source_id.clone());
            part.received
                .entry(row.instrument_id.clone())
                .or_default()
                .insert(day, price_basis::bar_date(market, row.pit_available_at_ns));
        }
    }
    part.lineage = if shared {
        price_basis::BasisCache::global().lineage(root, &[(partition.to_owned(), part.generation)])
    } else {
        BasisLineage::read(root, &[partition.to_owned()])
    }
    .map_err(|error| format!("migration lineage {partition}: {error}"))?;
    Ok(part)
}
