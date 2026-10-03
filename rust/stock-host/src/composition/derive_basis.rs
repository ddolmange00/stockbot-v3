//! The price basis the S04 grade reads its daily series on
//! (`derive_grade.rs`, "The series") — the DAT-13 consumer switch: the
//! back-adjusted view of each lane as of the decision instant, cut only where
//! the view still cuts (`stock_analysis::price_basis`, module doc).
//!
//! The bar store holds the lake's `D1` lanes under raw tickers, with no
//! `source_id`; a corporate action is a `corporate_actions.v1` row of a
//! canonical id. [`PriceBasisBook`] holds what joins the two, per market:
//!
//! | what | read from the canonical lake |
//! |---|---|
//! | the layer-1 rows, reachable by ticker | `corporate_actions` (every committed year) + the symbol master (`stock_analysis::price_basis::load_ledger`) |
//! | each bar's `source_id`, for the tickers the rows reach | the `D1` partitions of the factor window |
//! | which sources are migrated history | those partitions' migration lineage (`stock_lake::price_basis`) |
//!
//! None of it is read while the ledger has no row: a lane no action touches is
//! its stored series bit for bit (the policy keeps the bars' own scale), cut
//! exactly at the MEA-16 price breaks and calendar gaps — so the grade does not
//! move until a row arrives. A lane the rows reach whose bar the book has no
//! source for (a bar newer than the last read) is on an unknown basis there —
//! a cut, never a factor applied twice; the next read fills it.
//!
//! A cache over the lake: [`PriceBasisBook::refresh`] reads a market again when
//! a partition it depends on moved, and [`PriceBasisBook::stamp`] changes with
//! every read that changed something and whenever a row becomes knowable, so
//! the grade's caches recompute and a replay of earlier instants reads what was
//! knowable then.
//!
//! The runner wiring (boot: `GradeBook::with_price_basis(PriceBasisBook::
//! from_lake(<lake root>))` and a first `refresh`; probe: `grades.
//! price_basis_mut().refresh(..)` beside the reference refresh) is
//! `runner.rs`'s; until then the book is empty — the stored lanes, as before.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use chrono::{Datelike, Duration, NaiveDate};
use stock_analysis::price_basis::{self, BasisLineage, Ledger};
use stock_data::adjust::BarBasis;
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
        }
    }
}

/// What one market's basis was read from, and what it says.
#[derive(Clone, Debug, Default)]
struct MarketBasis {
    /// `corporate_actions` partitions read, with their generations.
    actions_read: Vec<(String, u64)>,
    /// `bars` `D1` partitions read for the sources, with their generations
    /// (empty while the ledger is).
    bars_read: Vec<(String, u64)>,
    ledger: Ledger,
    lineage: BasisLineage,
    /// Ticker → `Date32` → the `source_id` of its bar (the tickers a row reaches).
    sources: HashMap<String, BTreeMap<i32, String>>,
    /// Ticker → `Date32` → the market date its bar row was received on (read
    /// from the lake; a book stated by parts has none and falls back to the
    /// bar date) — a migrated provider history is adjusted through the day it
    /// was fetched (`stock_data::adjust::assign_basis_received`).
    received: HashMap<String, BTreeMap<i32, i32>>,
    /// The instants the rows become knowable (`price_basis::knowable_from`),
    /// ascending.
    instants: Vec<i64>,
}

impl MarketBasis {
    fn new(
        market: MarketId,
        ledger: Ledger,
        lineage: BasisLineage,
        sources: HashMap<String, BTreeMap<i32, String>>,
    ) -> MarketBasis {
        let mut instants: Vec<i64> = ledger
            .rows()
            .map(|row| price_basis::knowable_from(row, market))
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

    /// Reads again every market whose ledger partitions moved — and, while
    /// its ledger has rows, whose factor-window `D1` partitions moved.
    /// Whether anything changed; `Err` names what could not be read — the
    /// basis already held stays.
    pub fn refresh(&mut self, markets: &[MarketId], now_ns: i64) -> Result<bool, String> {
        let Some(root) = self.root.clone() else {
            return Ok(false);
        };
        let mut changed = false;
        for &market in markets {
            let periods = stock_lake::price_basis::committed_periods(
                &root,
                CORPORATE_ACTIONS_DATASET,
                market.code(),
            )
            .map_err(|error| format!("{CORPORATE_ACTIONS_DATASET} {}: {error}", market.code()))?;
            let actions_read = generations(&root, CORPORATE_ACTIONS_DATASET, &periods)?;
            let held = self.markets.get(market.code());
            let ledger = match held {
                Some(basis) if basis.actions_read == actions_read => basis.ledger.clone(),
                _ => price_basis::load_ledger(&root, market)
                    .map_err(|error| format!("ledger {}: {error}", market.code()))?,
            };
            let bars_read = if ledger.is_empty() {
                Vec::new()
            } else {
                generations(
                    &root,
                    BARS_DATASET,
                    &window_partitions(market, local_date(market, now_ns)),
                )?
            };
            if held.is_some_and(|basis| {
                basis.actions_read == actions_read && basis.bars_read == bars_read
            }) {
                continue;
            }
            let (sources, received, lineage) = if ledger.is_empty() {
                (HashMap::new(), HashMap::new(), BasisLineage::default())
            } else {
                read_sources(&root, market, &ledger, &bars_read)?
            };
            let mut basis = MarketBasis::new(market, ledger, lineage, sources);
            basis.received = received;
            basis.actions_read = actions_read;
            basis.bars_read = bars_read;
            self.markets.insert(market.code(), basis);
            self.generation += 1;
            changed = true;
        }
        Ok(changed)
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
        let reached = lane
            .last()
            .is_some_and(|last| basis.ledger.for_ticker(ticker, last.ts_ns()).is_some());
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
            Ok(view) => BasisSeries {
                bars: view.kernel_bars(),
                segments: view.segments(DEFAULT_GAP_DAYS),
                adjusted: !view.applied.is_empty(),
            },
            Err(_) => BasisSeries::cut_everywhere(lane),
        }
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

type Sources = HashMap<String, BTreeMap<i32, String>>;
type Received = HashMap<String, BTreeMap<i32, i32>>;

/// The bar sources of the tickers `ledger` reaches over the partitions
/// `bars_read`, the market date each bar row was received on, and those
/// partitions' migration lineage.
fn read_sources(
    root: &Path,
    market: MarketId,
    ledger: &Ledger,
    bars_read: &[(String, u64)],
) -> Result<(Sources, Received, BasisLineage), String> {
    let tickers = ledger.tickers();
    let mut sources: Sources = HashMap::new();
    let mut received: Received = HashMap::new();
    let partitions: Vec<String> = bars_read.iter().map(|(p, _)| p.clone()).collect();
    for partition in &partitions {
        let Some(committed) = read_committed_bars(root, partition)
            .map_err(|error| format!("{BARS_DATASET}/{partition}: {error}"))?
        else {
            continue;
        };
        if !committed.quarantined.is_empty() {
            return Err(format!(
                "{BARS_DATASET}/{partition} generation {} has files that did not verify",
                committed.generation
            ));
        }
        for row in &committed.rows {
            if !tickers.contains(row.instrument_id.as_str()) {
                continue;
            }
            let day = price_basis::bar_date(market, row.ts_ns);
            sources
                .entry(row.instrument_id.clone())
                .or_default()
                .insert(day, row.source_id.clone());
            received
                .entry(row.instrument_id.clone())
                .or_default()
                .insert(day, price_basis::bar_date(market, row.pit_available_at_ns));
        }
    }
    let lineage = BasisLineage::read(root, &partitions)
        .map_err(|error| format!("migration lineage {}: {error}", market.code()))?;
    Ok((sources, received, lineage))
}
