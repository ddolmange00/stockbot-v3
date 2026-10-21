//! The ACCUMULATE facts the host derives for the canonical
//! `ACC_HIDDEN_GEM` package (`STRATEGY.md` §7-2), one engine for every market
//! (`MarketId` plus the benchmark the deployment names for it — no KR/US
//! branch).
//!
//! # `BENCHMARK.MA50_MA200` — the market-direction gate
//!
//! `STRATEGY.md` §7-2: "시장 방향 게이트(기준지수 50일선 위 ∧ 50 > 200) 먼저
//! 평가: 통과 → … / 미통과 → 신규 편입 보류 / 지수 데이터 unknown → 보류".
//!
//! Over the benchmark's latest [`SLOW_WINDOW`] completed `D1` bars in the
//! [`BarStore`] — backfilled history included — with `close` the latest
//! completed close, `SMA50` the mean of the latest [`FAST_WINDOW`] closes and
//! `SMA200` the mean of the latest [`SLOW_WINDOW`]:
//!
//! * `market_direction_gate` = `PASS` exactly when `close > SMA50` **and**
//!   `SMA50 > SMA200`, both strict ("위", ">"), else `FAIL`. The comparison is
//!   exact integer arithmetic on the closes at one scale (`50·close > Σ50` and
//!   `4·Σ50 > Σ200`), so no rounding decides a boundary;
//! * values `benchmark_close` (the close, as stored), `benchmark_sma50`
//!   (`Σ50 / 50`, exact at the close scale + 2) and `benchmark_sma200`
//!   (`Σ200 / 200`, exact at + 3) — the evidence, never an input the gate
//!   rounds; code `benchmark_instrument`, the benchmark's instrument id.
//!
//! Unknown is never a value: before the benchmark lane holds
//! [`SLOW_WINDOW`] bars, for a market without a named benchmark, or while the
//! benchmark's latest bar is not yet knowable at the view's instant (a store
//! warmed past it), no new fact is published — the consumer's requirement has
//! no state or an ageing one, and the scan's capability gate holds the package
//! (`HOLD_NEW_ENTRY`). A fact takes the worst quality of the 200 input bars;
//! a healthy tail cannot conceal a degraded earlier input. The bar store
//! refuses corrupt bars instead of admitting them into the calculation.
//!
//! The fact is published **per consuming instrument** — the scan reads a
//! view's own facts — on the market's `BENCHMARK.MA50_MA200` route, clocked at
//! the benchmark bar (`occurred_at_ns` its session completion,
//! `available_at_ns` its availability) and ingested at the view's instant:
//!
//! * on a view of any other instrument of the market, for that instrument when
//!   it does not carry the current reading yet;
//! * on the view that first shows a new latest benchmark bar (a new day, or a
//!   correction of the latest day), for every instrument of the market seen
//!   so far — like the
//!   `M15` re-measurement of `derive.rs`, so a quiet instrument does not keep
//!   yesterday's gate.
//!
//! The benchmark itself is context, not universe: its own views derive
//! nothing here and nothing in `derive.rs` (no breakout, zones or session
//! activity), so no discovery rule can make it a candidate.
//!
//! News, revisions and refusals follow `derive.rs` ("Clocks and revisions",
//! "Refusals"): the same datum again is not published, a view that fails
//! changes nothing.
//!
//! # `HIDDEN_GEM.GRADE` — the §3-2 grade ([`HiddenGemGrade`])
//!
//! Conditions ①–③ are read from the `acc_inputs.v1` snapshots the Python
//! producers write (`acc_inputs.rs`); ④ 차트 (대표님 확정 2026-09-27) is judged
//! by `stock_strategy::accumulate::chart::chart_condition` from the
//! instrument's completed `D1` bars in the [`BarStore`] — none while the latest
//! bar is not yet knowable at the view's instant or is of a quality no
//! decision reads (`④ UNKNOWN`). Graded by `stock_strategy::accumulate::evaluate`
//! on the view's market-local date. A snapshot is read only once admissible at
//! the view's instant (`AccInputBook::admissible`). Per consuming instrument,
//! on the market's `HIDDEN_GEM.GRADE` route:
//!
//! * `occurred_at_ns` = the snapshot's `as_of_ns` (the as-of session's close),
//!   `available_at_ns` = its `produced_at_ns`, ingested at the view;
//! * codes `cond_quality`, `cond_neglect`, `cond_catalyst`, `cond_chart`
//!   (`MET` | `NOT_MET` | `UNKNOWN`), `conditions_at_least_three`
//!   (`TRUE` | `FALSE` | `UNKNOWN`), `input_snapshot` (the snapshot id) and
//!   `decision_date`; values `conditions_met`, `conditions_unknown`;
//! * `hidden_gem_grade` (`A` | `B` | `C`) **only when every open condition
//!   cannot change it**, the fact then `HEALTHY` or `DEGRADED` (the worst input
//!   quality, the 252-bar chart window's included when ④ was decided). Otherwise the
//!   fact carries no grade and is `MISSING` — the capability gate blocks on
//!   it, so yesterday's grade is never left standing while today's inputs
//!   cannot decide one.
//!
//! A new admissible snapshot or a new decision date re-grades every instrument
//! of the market seen so far; any other view grades its own instrument when it
//! does not carry the current reading (the snapshot, the date and its latest
//! daily bar). Before any snapshot is admissible nothing is published.
//!
//! # `THESIS.INVALIDATION` — §7-2 청산 사유 ①
//!
//! 대표님 확정 2026-09-27: a §7-1 ⑤ block disclosure within 90 days, or ① or
//! ③ not met on the current data (`stock_strategy::accumulate::thesis`).
//! Published beside the grade, from the same evaluation, with the same clocks
//! and codes `thesis_reason`, `input_snapshot`, `decision_date`; flag
//! `thesis_invalidation` only when decided. Undecided (a disclosure feed short
//! of the 90 days, ① or ③ unknown) is a `MISSING` fact without the flag —
//! stale or partial data never reads as an intact thesis.
//!
//! # `ACCUMULATION.TRANCHE_DUE` — the weekly schedule ([`TrancheSchedule`])
//!
//! 대표님 확정 2026-09-27: one tranche per trading week, twelve in all
//! (`stock_strategy::accumulate::tranche::tranche_due`), over the running
//! plans `Derivation::set_acc_plans` hands in (none: the first tranche is due
//! on every open day — its gates are the package's guard and the planner's).
//! Per consuming instrument, on the first view of each market-local date and on
//! every view of an instrument whose reading changed: flag `next_tranche_due`,
//! value `tranche_index`, codes `plan_state` and `tranche_week`; clocked at
//! the date's local midnight, ingested at the view. A day the calendar does
//! not know is a `MISSING` fact without the flag.
//!
//! # `CALENDAR.TRADING_DAYS` — the trading-day axis ([`TradingDayAxis`])
//!
//! From the boot calendar, per consuming instrument, on the first view of each
//! market-local date: codes `session_date` (the date when it is a trading day,
//! else the latest trading day before it), `previous_session_date`,
//! `next_session_date` and `calendar_revision`; flag `trading_day`. Clocked at
//! the date's local midnight (occurred = available), ingested at the view. A
//! date the calendar does not know publishes nothing.
//!
//! # Registered, never published here
//!
//! [`UNPRODUCED`]: `PROMOTION.SWING_TO_ACCUMULATE` (§7-3) needs condition ②
//! sources and a promotion moment the canon does not give — see
//! `stock_strategy::registry::capability`. No derivation produces it, so a
//! deployment cannot declare it derived (`Derivation::new` refuses), and a
//! package that requires it stays `DATA_NOT_READY`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;

use chrono::{Days, NaiveDate};
use stock_data::bar::Bar;
use stock_data::calendar::{MarketCalendar, local_datetime, market_tz};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;
use stock_domain::quality::Quality;
use stock_provider::orchestrator::health::worse_of;
use stock_provider::orchestrator::registry::ProviderId;
use stock_strategy::accumulate::tranche::AccPlan;
use stock_strategy::accumulate::{self, DecisionDay, Evaluation};
use stock_stream::facts::NormalizedFact;

use super::acc_inputs::{AccInputBook, AccSnapshot};
use super::bars::BarStore;
use super::derive::{held_bars, stamp, with_bar_inputs};
use super::{CompositionError, Result, TruthView};

/// The §7-2 market-direction gate.
pub const BENCHMARK_GATE: &str = "BENCHMARK.MA50_MA200";

/// The §3-2 grade.
pub const HIDDEN_GEM_GRADE: &str = "HIDDEN_GEM.GRADE";
/// The trading-day axis.
pub const TRADING_DAYS: &str = "CALENDAR.TRADING_DAYS";
/// The §7-2 ① thesis invalidation.
pub const THESIS_INVALIDATION: &str = "THESIS.INVALIDATION";
/// The §7-2 weekly tranche schedule.
pub const TRANCHE_DUE: &str = "ACCUMULATION.TRANCHE_DUE";

/// Every capability this module derives (a deployment declares it with the
/// others, `RuntimeComposition::with_derived_facts`).
pub const DERIVED_CAPABILITIES: [&str; 5] = [
    BENCHMARK_GATE,
    HIDDEN_GEM_GRADE,
    TRADING_DAYS,
    THESIS_INVALIDATION,
    TRANCHE_DUE,
];

/// The capabilities read from the `acc_inputs.v1` snapshots: a deployment
/// deriving any of them names the snapshot directory.
pub const ACC_INPUT_CAPABILITIES: [&str; 2] = [HIDDEN_GEM_GRADE, THESIS_INVALIDATION];

/// The ACCUMULATE capabilities registered ahead of any producer (module doc).
pub const UNPRODUCED: [&str; 1] = ["PROMOTION.SWING_TO_ACCUMULATE"];

/// `THESIS.INVALIDATION` flag: the thesis is invalidated (only when decided).
pub const THESIS_INVALIDATION_FLAG: &str = "thesis_invalidation";
/// `THESIS.INVALIDATION` code: `BLOCK_EVENT` | `FINANCIALS_NOT_MET` |
/// `CATALYST_NOT_MET` | `INTACT` | `UNDECIDED`.
pub const THESIS_REASON: &str = "thesis_reason";

/// `ACCUMULATION.TRANCHE_DUE` flag: a tranche is due today.
pub const NEXT_TRANCHE_DUE: &str = "next_tranche_due";
/// `ACCUMULATION.TRANCHE_DUE` value: the current trading week's tranche (1–12).
pub const TRANCHE_INDEX: &str = "tranche_index";
/// `ACCUMULATION.TRANCHE_DUE` code: `NO_PLAN` | `ACTIVE` | `COMPLETE`.
pub const PLAN_STATE: &str = "plan_state";
/// `ACCUMULATION.TRANCHE_DUE` code: Monday of the date's week.
pub const TRANCHE_WEEK: &str = "tranche_week";

/// `HIDDEN_GEM.GRADE` code: `A` | `B` | `C`, only when decided.
pub const HIDDEN_GEM_GRADE_CODE: &str = "hidden_gem_grade";
/// `HIDDEN_GEM.GRADE` code: condition ① verdict.
pub const COND_QUALITY: &str = "cond_quality";
/// `HIDDEN_GEM.GRADE` code: condition ② verdict.
pub const COND_NEGLECT: &str = "cond_neglect";
/// `HIDDEN_GEM.GRADE` code: condition ③ verdict.
pub const COND_CATALYST: &str = "cond_catalyst";
/// `HIDDEN_GEM.GRADE` code: condition ④ verdict.
pub const COND_CHART: &str = "cond_chart";
/// `HIDDEN_GEM.GRADE` code: §7-3 "조건 ≥ 3", `TRUE` | `FALSE` | `UNKNOWN`.
pub const AT_LEAST_THREE: &str = "conditions_at_least_three";
/// `HIDDEN_GEM.GRADE` code: the snapshot read.
pub const INPUT_SNAPSHOT: &str = "input_snapshot";
/// `HIDDEN_GEM.GRADE` code: the market-local date graded on.
pub const DECISION_DATE: &str = "decision_date";
/// `HIDDEN_GEM.GRADE` value: conditions met.
pub const CONDITIONS_MET: &str = "conditions_met";
/// `HIDDEN_GEM.GRADE` value: conditions unknown.
pub const CONDITIONS_UNKNOWN: &str = "conditions_unknown";

/// `CALENDAR.TRADING_DAYS` code: the session the date belongs to.
pub const SESSION_DATE: &str = "session_date";
/// `CALENDAR.TRADING_DAYS` code: the trading day before the date.
pub const PREVIOUS_SESSION_DATE: &str = "previous_session_date";
/// `CALENDAR.TRADING_DAYS` code: the trading day after the date.
pub const NEXT_SESSION_DATE: &str = "next_session_date";
/// `CALENDAR.TRADING_DAYS` code: the boot calendar's revision.
pub const CALENDAR_REVISION: &str = "calendar_revision";
/// `CALENDAR.TRADING_DAYS` flag: the date is a trading day.
pub const TRADING_DAY_FLAG: &str = "trading_day";
/// Calendar days a trading-day walk looks before giving up (unknown).
const AXIS_SCAN_DAYS: u64 = 31;

/// `BENCHMARK.MA50_MA200` code: `PASS` | `FAIL`.
pub const MARKET_DIRECTION_GATE: &str = "market_direction_gate";
/// `BENCHMARK.MA50_MA200` code: the benchmark's instrument id.
pub const BENCHMARK_INSTRUMENT: &str = "benchmark_instrument";
/// `BENCHMARK.MA50_MA200` value: the benchmark's latest completed close.
pub const BENCHMARK_CLOSE: &str = "benchmark_close";
/// `BENCHMARK.MA50_MA200` value: the exact 50-day mean.
pub const BENCHMARK_SMA50: &str = "benchmark_sma50";
/// `BENCHMARK.MA50_MA200` value: the exact 200-day mean.
pub const BENCHMARK_SMA200: &str = "benchmark_sma200";
/// The gate passed.
pub const PASS: &str = "PASS";
/// The gate did not pass.
pub const FAIL: &str = "FAIL";

/// The fast moving average's window ("50일선").
pub const FAST_WINDOW: usize = 50;
/// The slow moving average's window ("200"), and the gate's warmup.
pub const SLOW_WINDOW: usize = 200;

/// The §7-2 predicate over one market's benchmark (module doc).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MarketDirection {
    /// The latest completed close, as stored.
    pub close: Fixed,
    /// `Σ50 / 50`, exact.
    pub sma50: Fixed,
    /// `Σ200 / 200`, exact.
    pub sma200: Fixed,
    /// `close > SMA50 ∧ SMA50 > SMA200`.
    pub pass: bool,
}

/// The gate over `lane` (completed daily bars, oldest first), or `None` while
/// it holds fewer than [`SLOW_WINDOW`] bars. Refused: closes that cannot share
/// one scale, and sums or means outside the fixed-point range.
pub fn market_direction(lane: &[Bar]) -> Result<Option<MarketDirection>> {
    if lane.len() < SLOW_WINDOW {
        return Ok(None);
    }
    let window = &lane[lane.len() - SLOW_WINDOW..];
    let scale = window
        .iter()
        .map(|bar| bar.close().scale())
        .max()
        .unwrap_or(0);
    let mut raws = Vec::with_capacity(SLOW_WINDOW);
    for bar in window {
        let close = bar
            .close()
            .normalize_to(scale)
            .map_err(|error| contract(format!("a benchmark close leaves the scale: {error}")))?;
        raws.push(i128::from(close.raw()));
    }
    let slow: i128 = raws.iter().sum();
    let fast: i128 = raws[SLOW_WINDOW - FAST_WINDOW..].iter().sum();
    let last = raws[SLOW_WINDOW - 1];
    // close > Σ50/50 ⟺ 50·close > Σ50; Σ50/50 > Σ200/200 ⟺ 4·Σ50 > Σ200.
    let pass = last * FAST_WINDOW as i128 > fast && fast * 4 > slow;
    let mean = |sum: i128, factor: i128, extra: u8| -> Result<Fixed> {
        let raw = i64::try_from(sum * factor)
            .map_err(|_| contract("a benchmark mean leaves the fixed-point range"))?;
        Fixed::new(raw, scale + extra).map_err(|error| contract(error.to_string()))
    };
    let latest = window[SLOW_WINDOW - 1].close();
    Ok(Some(MarketDirection {
        close: latest,
        // Σ/50 = Σ·2/100 and Σ/200 = Σ·5/1000: exact two and three decimals on.
        sma50: mean(fast, 2, 2)?,
        sma200: mean(slow, 5, 3)?,
        pass,
    }))
}

// ── state ────────────────────────────────────────────────────────────────────

/// The benchmark each market's gate is read from, and what has been published.
#[derive(Clone, Debug, Default)]
pub struct BenchmarkGate {
    /// Market code → benchmark instrument id.
    benchmarks: BTreeMap<&'static str, String>,
    /// Market code → the reading last computed.
    readings: BTreeMap<&'static str, Reading>,
    /// Instrument → its market and the gate fact last published for it.
    consumers: BTreeMap<String, Consumer>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Reading {
    /// Latest event clock and dependency version of the benchmark lane.
    key: (i64, u64),
    available_at_ns: i64,
    quality: Quality,
    read_set: [u8; 32],
    /// `None` while the lane is short of [`SLOW_WINDOW`].
    direction: Option<MarketDirection>,
}

#[derive(Clone, Debug)]
struct Consumer {
    market: MarketId,
    published: BTreeMap<&'static str, NormalizedFact>,
}

/// What one view changes, applied by [`BenchmarkGate::commit`] only once the
/// whole view succeeded.
#[derive(Debug, Default)]
pub(super) struct GateStep {
    reading: Option<(&'static str, Reading)>,
    consumers: Vec<(String, MarketId, Option<NormalizedFact>)>,
}

impl BenchmarkGate {
    /// The gate over `benchmarks` (market, instrument id), for the markets
    /// `routed` names — the markets with a `BENCHMARK.MA50_MA200` route.
    ///
    /// A benchmark is the market's context whether or not the gate is
    /// derived: the §5-3 regime and vol axes, the KR exit regime
    /// (`forecast_inputs.rs`) and the S04 grade's residual momentum
    /// (`derive_grade.rs`) read it, and [`BenchmarkGate::is_benchmark`] keeps
    /// it out of the universe. A market without a route publishes no gate
    /// fact ([`BenchmarkGate::on_view`]).
    ///
    /// Refused: a blank id, a market named twice and a routed market without
    /// a benchmark (its gate would stay unknown for a reason no fact shows).
    pub fn new(routed: &BTreeSet<&'static str>, benchmarks: &[(MarketId, String)]) -> Result<Self> {
        let mut named = BTreeMap::new();
        for (market, instrument) in benchmarks {
            if instrument.trim().is_empty() {
                return Err(contract(format!("the {market} benchmark has a blank id")));
            }
            if named.insert(market.code(), instrument.clone()).is_some() {
                return Err(contract(format!("{market} names two benchmarks")));
            }
        }
        if let Some(missing) = routed.iter().find(|code| !named.contains_key(*code)) {
            return Err(contract(format!(
                "{BENCHMARK_GATE} is derived in {missing} and no {missing} benchmark is named"
            )));
        }
        Ok(BenchmarkGate {
            benchmarks: named,
            readings: BTreeMap::new(),
            consumers: BTreeMap::new(),
        })
    }

    /// Whether `instrument` is a market's benchmark (module doc: context, not
    /// universe).
    pub fn is_benchmark(&self, instrument: &str) -> bool {
        self.benchmarks.values().any(|id| id == instrument)
    }

    /// The benchmark instrument named for `market`, when one is.
    pub fn benchmark_of(&self, market: MarketId) -> Option<&str> {
        self.benchmarks.get(market.code()).map(String::as_str)
    }

    /// The facts one view derives (module doc), in instrument order, and the
    /// step that records them. `route` is the market's gate route, when it
    /// has one. Changes nothing.
    pub(super) fn on_view(
        &self,
        view: &TruthView,
        bars: &BarStore,
        route: Option<&(String, ProviderId)>,
    ) -> Result<(Vec<NormalizedFact>, GateStep)> {
        let mut step = GateStep::default();
        let market = view.market;
        let (Some((route, provider)), Some(benchmark)) =
            (route, self.benchmarks.get(market.code()))
        else {
            return Ok((Vec::new(), step));
        };
        let held = self.readings.get(market.code());
        let changed = bars
            .latest_completed(benchmark, Timeframe::D1)
            .filter(|latest| {
                latest.provenance.ingested_at_ns <= view.decision_at_ns
                    && held.is_none_or(|held| {
                        held.key
                            != (
                                latest.provenance.occurred_at_ns,
                                bars.generation(benchmark, Timeframe::D1),
                            )
                    })
            })
            .and_then(|latest| {
                // Scan the 200 metadata rows only when benchmark history
                // changed, never for every unchanged consumer/tape view.
                let len = bars.completed_len(benchmark, Timeframe::D1);
                bars.input_window(
                    benchmark,
                    Timeframe::D1,
                    len.saturating_sub(SLOW_WINDOW)..len,
                )
                .filter(|inputs| inputs.ingested_at_ns <= view.decision_at_ns)
                .map(|inputs| (latest, inputs))
            });
        let reading = match changed {
            Some((latest, inputs)) => {
                let lane = held_bars(bars, benchmark, Timeframe::D1)?;
                let fresh = Reading {
                    key: (
                        latest.provenance.occurred_at_ns,
                        bars.generation(benchmark, Timeframe::D1),
                    ),
                    available_at_ns: inputs.available_at_ns,
                    quality: inputs.quality,
                    read_set: bars
                        .input_digest(
                            benchmark,
                            Timeframe::D1,
                            lane.len().saturating_sub(SLOW_WINDOW)..lane.len(),
                        )
                        .expect("a benchmark reading has a non-empty window"),
                    direction: market_direction(lane)?,
                };
                step.reading = Some((market.code(), fresh.clone()));
                Some(fresh)
            }
            // Not knowable yet, or the reading already held.
            _ => held.cloned(),
        };
        // Every other instrument of the market is a consumer from its first
        // view on, whether or not the gate is known yet.
        let consumer = !self.is_benchmark(&view.instrument);
        let known =
            reading.and_then(|reading| reading.direction.map(|direction| (reading, direction)));
        let Some((reading, direction)) = known else {
            if consumer {
                step.consumers.push((view.instrument.clone(), market, None));
            }
            return Ok((Vec::new(), step));
        };
        // The held reading already stamped on this consumer: the fact would be the same datum,
        // which `stamp` does not publish again — say so without building it (RUNNER-LOOP-1020
        // B5: every view of every instrument built and stamped it).
        if step.reading.is_none()
            && consumer
            && self
                .consumers
                .get(view.instrument.as_str())
                .and_then(|held| held.published.get(BENCHMARK_GATE))
                .is_some_and(|fact| {
                    fact.occurred_at_ns == reading.key.0
                        && fact.available_at_ns == reading.available_at_ns
                        && fact.quality == reading.quality
                })
        {
            step.consumers.push((view.instrument.clone(), market, None));
            return Ok((Vec::new(), step));
        }
        // A new bar reaches every instrument of the market seen so far; any
        // other view, its own instrument.
        let mut targets: BTreeSet<&str> = BTreeSet::new();
        if step.reading.is_some() {
            targets.extend(
                self.consumers
                    .iter()
                    .filter(|(_, consumer)| consumer.market == market)
                    .map(|(id, _)| id.as_str()),
            );
        }
        if consumer {
            targets.insert(view.instrument.as_str());
        }
        let mut out = Vec::new();
        for instrument in targets {
            let fact = NormalizedFact {
                provider: provider.clone(),
                route: route.clone(),
                instrument: instrument.to_string(),
                market,
                occurred_at_ns: reading.key.0,
                available_at_ns: reading.available_at_ns,
                ingested_at_ns: view.decision_at_ns,
                revision: 0,
                quality: reading.quality,
                values: BTreeMap::from([
                    (BENCHMARK_CLOSE.to_string(), direction.close),
                    (BENCHMARK_SMA50.to_string(), direction.sma50),
                    (BENCHMARK_SMA200.to_string(), direction.sma200),
                ]),
                codes: BTreeMap::from([
                    (
                        MARKET_DIRECTION_GATE.to_string(),
                        if direction.pass { PASS } else { FAIL }.to_string(),
                    ),
                    (BENCHMARK_INSTRUMENT.to_string(), benchmark.clone()),
                ]),
                flags: BTreeMap::new(),
            };
            let published = self
                .consumers
                .get(instrument)
                .map(|consumer| consumer.published.clone())
                .unwrap_or_default();
            let news = stamp(
                &published,
                BENCHMARK_GATE,
                with_bar_inputs(fact, reading.read_set),
            )?;
            if let Some(news) = &news {
                out.push(news.clone());
            }
            step.consumers.push((instrument.to_string(), market, news));
        }
        Ok((out, step))
    }

    /// Records a step [`BenchmarkGate::on_view`] returned.
    pub(super) fn commit(&mut self, step: GateStep) {
        if let Some((code, reading)) = step.reading {
            self.readings.insert(code, reading);
        }
        for (instrument, market, news) in step.consumers {
            let consumer = self.consumers.entry(instrument).or_insert(Consumer {
                market,
                published: BTreeMap::new(),
            });
            if let Some(fact) = news {
                consumer.published.insert(BENCHMARK_GATE, fact);
            }
        }
    }
}

// ── HIDDEN_GEM.GRADE · THESIS.INVALIDATION ─────────────────────────────────

/// The §3-2 grade and the §7-2 thesis over the admissible snapshot and the
/// instrument's completed daily bars (module doc).
#[derive(Debug, Default)]
pub struct HiddenGemGrade {
    book: AccInputBook,
    /// Whether a directory was named (a derivation of the grade needs one).
    named: bool,
    /// Market code → the reading last broadcast.
    broadcast: BTreeMap<&'static str, GradeKey>,
    /// Instrument → its market, its reading and the facts last published.
    consumers: BTreeMap<String, GradeConsumer>,
}

/// `(snapshot id, decision date)`.
type GradeKey = (String, NaiveDate);
/// A consumer's reading: the market's key and the chart lane's dependency version.
type ConsumerKey = (GradeKey, Option<u64>);

#[derive(Clone, Debug)]
struct GradeConsumer {
    market: MarketId,
    key: Option<ConsumerKey>,
    published: BTreeMap<&'static str, NormalizedFact>,
}

/// One consumer's change in a [`GradeStep`].
type GradeChange = (
    String,
    MarketId,
    Option<ConsumerKey>,
    Vec<(&'static str, NormalizedFact)>,
);

/// What one view changes, applied by [`HiddenGemGrade::commit`] once the whole
/// view succeeded.
#[derive(Debug, Default)]
pub(super) struct GradeStep {
    broadcast: Option<(&'static str, GradeKey)>,
    consumers: Vec<GradeChange>,
}

/// The routes the grade's facts go out on, per market.
#[derive(Clone, Copy, Default)]
pub(super) struct GradeRoutes<'a> {
    pub grade: Option<&'a (String, ProviderId)>,
    pub thesis: Option<&'a (String, ProviderId)>,
}

impl HiddenGemGrade {
    /// A grade over the snapshots below `dir` (`acc_inputs.rs`); `None` reads
    /// none.
    pub fn new(dir: Option<PathBuf>) -> HiddenGemGrade {
        HiddenGemGrade {
            named: dir.is_some(),
            book: AccInputBook::new(dir),
            ..HiddenGemGrade::default()
        }
    }

    /// Whether a snapshot directory was named.
    pub fn named(&self) -> bool {
        self.named
    }

    /// The snapshots held.
    pub fn book(&self) -> &AccInputBook {
        &self.book
    }

    /// Reads the snapshot files not read yet, found at `now_ns`
    /// (`AccInputBook::refresh`).
    pub fn refresh(&mut self, now_ns: i64) -> std::result::Result<(), String> {
        self.book.refresh(now_ns)
    }

    /// Adds a parsed snapshot (tests).
    pub fn insert(&mut self, snapshot: AccSnapshot) {
        self.book.insert(snapshot);
    }

    /// The facts one view derives (module doc) and the step recording them.
    /// `consumer` = the view's instrument takes the grade (not a benchmark).
    /// A date whose previous trading day the calendar does not know grades
    /// nothing.
    pub(super) fn on_view(
        &self,
        view: &TruthView,
        bars: &BarStore,
        routes: GradeRoutes<'_>,
        calendar: Option<&dyn MarketCalendar>,
        consumer: bool,
    ) -> Result<(Vec<NormalizedFact>, GradeStep)> {
        let mut step = GradeStep::default();
        let Some(calendar) = calendar else {
            return Ok((Vec::new(), step));
        };
        if routes.grade.is_none() && routes.thesis.is_none() {
            return Ok((Vec::new(), step));
        }
        let market = view.market;
        let Some(snapshot) = self.book.admissible(market, view.decision_at_ns) else {
            if consumer && !self.consumers.contains_key(&view.instrument) {
                step.consumers
                    .push((view.instrument.clone(), market, None, Vec::new()));
            }
            return Ok((Vec::new(), step));
        };
        let date = local_date(market, view.decision_at_ns);
        let Some(previous_session) = walk(calendar, date, false) else {
            return Ok((Vec::new(), step));
        };
        let day = DecisionDay {
            date,
            previous_session,
        };
        let key: GradeKey = (snapshot.id.clone(), date);
        let mut targets: BTreeSet<&str> = BTreeSet::new();
        if self.broadcast.get(market.code()) != Some(&key) {
            step.broadcast = Some((market.code(), key.clone()));
            targets.extend(
                self.consumers
                    .iter()
                    .filter(|(_, held)| held.market == market)
                    .map(|(id, _)| id.as_str()),
            );
        }
        if consumer {
            let bar_key = latest_bar_key(bars, &view.instrument, view.decision_at_ns);
            if self
                .consumers
                .get(&view.instrument)
                .is_none_or(|held| held.key.as_ref() != Some(&(key.clone(), bar_key)))
            {
                targets.insert(view.instrument.as_str());
            }
        }
        let mut out = Vec::new();
        for instrument in targets {
            let bar_key = latest_bar_key(bars, instrument, view.decision_at_ns);
            let (chart, bar_quality) = chart_of(bars, instrument, view.decision_at_ns)?;
            let inputs = snapshot.inputs(instrument);
            let evaluation = accumulate::evaluate(&inputs, &chart, day);
            let thesis = accumulate::thesis::thesis(&inputs, &evaluation, day);
            let published = self
                .consumers
                .get(instrument)
                .map(|held| held.published.clone())
                .unwrap_or_default();
            let mut news = Vec::new();
            let clocks = (snapshot, view.decision_at_ns, date);
            if let Some(route) = routes.grade {
                let chart_available = bars
                    .input_clocks(instrument, Timeframe::D1, accumulate::chart::LOOKBACK)
                    .filter(|(_, ingested)| *ingested <= view.decision_at_ns)
                    .map_or(snapshot.produced_at_ns, |(available, _)| available);
                let fact = grade_fact(
                    (snapshot, view.decision_at_ns, date, chart_available),
                    &evaluation,
                    bar_quality,
                    instrument,
                    market,
                    route,
                )?;
                let fact = if evaluation.chart.verdict != accumulate::Verdict::Unknown {
                    let len = bars.completed_len(instrument, Timeframe::D1);
                    let digest = bars
                        .input_digest(
                            instrument,
                            Timeframe::D1,
                            len.saturating_sub(accumulate::chart::LOOKBACK)..len,
                        )
                        .ok_or_else(|| contract("a decided chart has no input window"))?;
                    with_bar_inputs(fact, digest)
                } else {
                    fact
                };
                if let Some(fact) = stamp(&published, HIDDEN_GEM_GRADE, fact)? {
                    out.push(fact.clone());
                    news.push((HIDDEN_GEM_GRADE, fact));
                }
            }
            if let Some(route) = routes.thesis {
                let fact = thesis_fact(clocks, &thesis, instrument, market, route);
                if let Some(fact) = stamp(&published, THESIS_INVALIDATION, fact)? {
                    out.push(fact.clone());
                    news.push((THESIS_INVALIDATION, fact));
                }
            }
            step.consumers.push((
                instrument.to_string(),
                market,
                Some((key.clone(), bar_key)),
                news,
            ));
        }
        Ok((out, step))
    }

    /// Records a step [`HiddenGemGrade::on_view`] returned.
    pub(super) fn commit(&mut self, step: GradeStep) {
        if let Some((code, key)) = step.broadcast {
            self.broadcast.insert(code, key);
        }
        for (instrument, market, key, news) in step.consumers {
            let held = self.consumers.entry(instrument).or_insert(GradeConsumer {
                market,
                key: None,
                published: BTreeMap::new(),
            });
            if key.is_some() {
                held.key = key;
            }
            for (capability, fact) in news {
                held.published.insert(capability, fact);
            }
        }
    }
}

/// Dependency version of the chart window knowable at `now`.
fn latest_bar_key(bars: &BarStore, instrument: &str, now: i64) -> Option<u64> {
    bars.input_clocks(instrument, Timeframe::D1, accumulate::chart::LOOKBACK)
        .filter(|(_, ingested)| *ingested <= now)
        .map(|_| bars.generation(instrument, Timeframe::D1))
}

/// ④ over the instrument's completed daily bars knowable at `now`, and the
/// chart window's quality. A store warmed past `now` (its latest bar not yet
/// knowable) or a bar of a quality no decision reads judges nothing.
pub(crate) fn chart_of(
    bars: &BarStore,
    instrument: &str,
    now: i64,
) -> Result<(accumulate::Reading, Quality)> {
    let unknown = |why: String| {
        accumulate::Reading::new(accumulate::Verdict::Unknown).note(
            accumulate::Verdict::Unknown,
            "차트",
            why,
        )
    };
    let Some(latest) = bars.latest_completed(instrument, Timeframe::D1) else {
        return Ok((unknown("완료 일봉 없음".to_string()), Quality::Missing));
    };
    let len = bars.completed_len(instrument, Timeframe::D1);
    let inputs = bars
        .input_window(
            instrument,
            Timeframe::D1,
            len.saturating_sub(accumulate::chart::LOOKBACK)..len,
        )
        .expect("a chart lane with a latest bar is non-empty");
    if latest.provenance.ingested_at_ns > now || inputs.ingested_at_ns > now {
        return Ok((
            unknown("차트 입력 일봉이 이 시각엔 아직 알려지지 않음".to_string()),
            Quality::Missing,
        ));
    }
    let quality = inputs.quality;
    if !matches!(quality, Quality::Healthy | Quality::Degraded) {
        return Ok((
            unknown(format!("최신 일봉 품질 {}", quality.code())),
            quality,
        ));
    }
    let lane = held_bars(bars, instrument, Timeframe::D1)?;
    Ok((accumulate::chart::chart_condition(lane), quality))
}

/// ④ of each of `instruments` from the same completed daily bars and the same
/// [`chart_of`] the runner grades with, every part dated by the instrument's
/// latest completed bar in `market`'s local date — the screen's one batch per
/// daily-bar generation (`surface_http::hidden_gem::ChartBook`), so a screen
/// never re-judges per request and never judges differently from the runner.
pub fn chart_batch<'a>(
    bars: &BarStore,
    market: MarketId,
    instruments: impl IntoIterator<Item = &'a str>,
    now: i64,
) -> Result<BTreeMap<String, (accumulate::Reading, Quality)>> {
    let mut out = BTreeMap::new();
    for instrument in instruments {
        let (mut reading, quality) = chart_of(bars, instrument, now)?;
        if let Some(latest) = bars.latest_completed(instrument, Timeframe::D1) {
            let date = local_date(market, latest.bar.ts_ns());
            for part in &mut reading.parts {
                part.as_of = part.as_of.or(Some(date));
            }
        }
        // A part `chart_of` named only in words (no bars, not yet knowable)
        // still names the input it lacks.
        for part in reading.parts.iter_mut().filter(|p| p.inputs.is_empty()) {
            part.inputs = vec!["bars.d1".to_string()];
            part.source = "완료 일봉".to_string();
        }
        out.insert(instrument.to_string(), (reading, quality));
    }
    Ok(out)
}

/// One instrument's grade fact (module doc).
fn grade_fact(
    (snapshot, now_ns, date, chart_available): (&Arc<AccSnapshot>, i64, NaiveDate, i64),
    evaluation: &Evaluation,
    bar_quality: Quality,
    instrument: &str,
    market: MarketId,
    (route, provider): &(String, ProviderId),
) -> Result<NormalizedFact> {
    let mut codes = BTreeMap::from([
        (
            COND_QUALITY.to_string(),
            evaluation.quality_condition.verdict.code().to_string(),
        ),
        (
            COND_NEGLECT.to_string(),
            evaluation.neglect.verdict.code().to_string(),
        ),
        (
            COND_CATALYST.to_string(),
            evaluation.catalyst.verdict.code().to_string(),
        ),
        (
            COND_CHART.to_string(),
            evaluation.chart.verdict.code().to_string(),
        ),
        (
            AT_LEAST_THREE.to_string(),
            match evaluation.at_least_three {
                Some(true) => "TRUE",
                Some(false) => "FALSE",
                None => "UNKNOWN",
            }
            .to_string(),
        ),
        (INPUT_SNAPSHOT.to_string(), snapshot.id.clone()),
        (DECISION_DATE.to_string(), date.to_string()),
    ]);
    let quality = match evaluation.grade {
        Some(grade) => {
            codes.insert(HIDDEN_GEM_GRADE_CODE.to_string(), grade.code().to_string());
            // The chart read the bars only when ④ is decided.
            if evaluation.chart.verdict == accumulate::Verdict::Unknown {
                evaluation.input_quality
            } else {
                worse_of(evaluation.input_quality, bar_quality)
            }
        }
        None => Quality::Missing,
    };
    Ok(NormalizedFact {
        provider: provider.clone(),
        route: route.clone(),
        instrument: instrument.to_string(),
        market,
        occurred_at_ns: snapshot.as_of_ns,
        available_at_ns: snapshot.produced_at_ns.max(chart_available),
        ingested_at_ns: now_ns,
        revision: 0,
        quality,
        values: BTreeMap::from([
            (CONDITIONS_MET.to_string(), count(evaluation.met)?),
            (CONDITIONS_UNKNOWN.to_string(), count(evaluation.unknown)?),
        ]),
        codes,
        flags: BTreeMap::new(),
    })
}

/// One instrument's thesis fact (module doc): the flag only when decided,
/// `MISSING` otherwise.
fn thesis_fact(
    (snapshot, now_ns, date): (&Arc<AccSnapshot>, i64, NaiveDate),
    thesis: &accumulate::thesis::Thesis,
    instrument: &str,
    market: MarketId,
    (route, provider): &(String, ProviderId),
) -> NormalizedFact {
    let codes = BTreeMap::from([
        (THESIS_REASON.to_string(), thesis.reason.to_string()),
        (INPUT_SNAPSHOT.to_string(), snapshot.id.clone()),
        (DECISION_DATE.to_string(), date.to_string()),
    ]);
    let (flags, quality) = match thesis.invalidated {
        Some(invalidated) => (
            BTreeMap::from([(THESIS_INVALIDATION_FLAG.to_string(), invalidated)]),
            thesis.quality,
        ),
        None => (BTreeMap::new(), Quality::Missing),
    };
    NormalizedFact {
        provider: provider.clone(),
        route: route.clone(),
        instrument: instrument.to_string(),
        market,
        occurred_at_ns: snapshot.as_of_ns,
        available_at_ns: snapshot.produced_at_ns,
        ingested_at_ns: now_ns,
        revision: 0,
        quality,
        values: BTreeMap::new(),
        codes,
        flags,
    }
}

/// A count of at most four conditions as a scale-0 value.
fn count(n: u8) -> Result<Fixed> {
    Fixed::new(i64::from(n), 0).map_err(|error| contract(error.to_string()))
}

// ── ACCUMULATION.TRANCHE_DUE ────────────────────────────────────────────────

/// The weekly tranche schedule of every consuming instrument (module doc).
#[derive(Debug, Default)]
pub struct TrancheSchedule {
    /// Instrument → its running ACCUMULATE plan (`Derivation::set_acc_plans`).
    plans: BTreeMap<String, AccPlan>,
    /// Market code → the date last broadcast.
    dates: BTreeMap<&'static str, NaiveDate>,
    consumers: BTreeMap<String, ScheduleConsumer>,
}

#[derive(Clone, Debug)]
struct ScheduleConsumer {
    market: MarketId,
    published: Option<NormalizedFact>,
}

/// What one view changes ([`TrancheSchedule::commit`]).
#[derive(Debug, Default)]
pub(super) struct ScheduleStep {
    date: Option<(&'static str, NaiveDate)>,
    consumers: Vec<(String, MarketId, Option<NormalizedFact>)>,
}

impl TrancheSchedule {
    /// Replaces the running plans; the next view of each instrument whose
    /// plan changed publishes it.
    pub fn set_plans(&mut self, plans: BTreeMap<String, AccPlan>) {
        self.plans = plans;
    }

    /// The running plans.
    pub fn plans(&self) -> &BTreeMap<String, AccPlan> {
        &self.plans
    }

    /// The facts one view derives and the step recording them.
    pub(super) fn on_view(
        &self,
        view: &TruthView,
        route: Option<&(String, ProviderId)>,
        calendar: Option<&dyn MarketCalendar>,
        consumer: bool,
    ) -> Result<(Vec<NormalizedFact>, ScheduleStep)> {
        let mut step = ScheduleStep::default();
        let (Some((route, provider)), Some(calendar)) = (route, calendar) else {
            return Ok((Vec::new(), step));
        };
        let market = view.market;
        let date = local_date(market, view.decision_at_ns);
        let mut targets: BTreeSet<&str> = BTreeSet::new();
        if self.dates.get(market.code()) != Some(&date) {
            step.date = Some((market.code(), date));
            targets.extend(
                self.consumers
                    .iter()
                    .filter(|(_, held)| held.market == market)
                    .map(|(id, _)| id.as_str()),
            );
        }
        if consumer {
            targets.insert(view.instrument.as_str());
        }
        let midnight = date
            .and_hms_opt(0, 0, 0)
            .and_then(|naive| naive.and_local_timezone(market_tz(market)).earliest())
            .and_then(|local| local.timestamp_nanos_opt())
            .ok_or_else(|| contract(format!("{date} has no {market} midnight")))?;
        let mut out = Vec::new();
        for instrument in targets {
            let empty = AccPlan::default();
            let plan = self.plans.get(instrument).unwrap_or(&empty);
            let due = accumulate::tranche::tranche_due(plan, calendar, date);
            // Not decided: a value-less MISSING fact retracts yesterday's.
            let (flags, quality) = match due.due {
                Some(flag) => (
                    BTreeMap::from([(NEXT_TRANCHE_DUE.to_string(), flag)]),
                    Quality::Healthy,
                ),
                None => (BTreeMap::new(), Quality::Missing),
            };
            let mut values = BTreeMap::new();
            if let Some(index) = due.index {
                values.insert(
                    TRANCHE_INDEX.to_string(),
                    Fixed::new(i64::from(index), 0).map_err(|e| contract(e.to_string()))?,
                );
            }
            let fact = NormalizedFact {
                provider: provider.clone(),
                route: route.clone(),
                instrument: instrument.to_string(),
                market,
                occurred_at_ns: midnight,
                available_at_ns: midnight,
                ingested_at_ns: view.decision_at_ns,
                revision: 0,
                quality,
                values,
                codes: BTreeMap::from([
                    (PLAN_STATE.to_string(), due.state.code().to_string()),
                    (TRANCHE_WEEK.to_string(), due.week.to_string()),
                ]),
                flags,
            };
            let published = self
                .consumers
                .get(instrument)
                .and_then(|held| held.published.clone())
                .map(|fact| BTreeMap::from([(TRANCHE_DUE, fact)]))
                .unwrap_or_default();
            let news = stamp(&published, TRANCHE_DUE, fact)?;
            if let Some(news) = &news {
                out.push(news.clone());
            }
            step.consumers.push((instrument.to_string(), market, news));
        }
        Ok((out, step))
    }

    /// Records a step [`TrancheSchedule::on_view`] returned.
    pub(super) fn commit(&mut self, step: ScheduleStep) {
        if let Some((code, date)) = step.date {
            self.dates.insert(code, date);
        }
        for (instrument, market, news) in step.consumers {
            let held = self
                .consumers
                .entry(instrument)
                .or_insert(ScheduleConsumer {
                    market,
                    published: None,
                });
            if let Some(fact) = news {
                held.published = Some(fact);
            }
        }
    }
}

// ── CALENDAR.TRADING_DAYS ───────────────────────────────────────────────────

/// The trading-day axis of each market (module doc).
#[derive(Debug, Default)]
pub struct TradingDayAxis {
    /// Market code → the date last read and its datum (`None` = unknown).
    readings: BTreeMap<&'static str, (NaiveDate, Option<AxisDatum>)>,
    consumers: BTreeMap<String, AxisConsumer>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct AxisDatum {
    midnight_ns: i64,
    codes: BTreeMap<String, String>,
    trading_day: bool,
}

#[derive(Clone, Debug)]
struct AxisConsumer {
    market: MarketId,
    published: BTreeMap<&'static str, NormalizedFact>,
}

/// One market's reading in an [`AxisStep`].
type AxisReading = (&'static str, (NaiveDate, Option<AxisDatum>));

/// What one view changes ([`TradingDayAxis::commit`]).
#[derive(Debug, Default)]
pub(super) struct AxisStep {
    reading: Option<AxisReading>,
    consumers: Vec<(String, MarketId, Option<NormalizedFact>)>,
}

impl TradingDayAxis {
    /// The facts one view derives and the step recording them.
    pub(super) fn on_view(
        &self,
        view: &TruthView,
        route: Option<&(String, ProviderId)>,
        calendar: Option<&dyn MarketCalendar>,
        consumer: bool,
    ) -> Result<(Vec<NormalizedFact>, AxisStep)> {
        let mut step = AxisStep::default();
        let (Some((route, provider)), Some(calendar)) = (route, calendar) else {
            return Ok((Vec::new(), step));
        };
        let market = view.market;
        let date = local_date(market, view.decision_at_ns);
        let held = self.readings.get(market.code());
        let fresh = held.is_none_or(|(day, _)| *day != date);
        let datum = if fresh {
            let datum = axis_datum(calendar, market, date)?;
            step.reading = Some((market.code(), (date, datum.clone())));
            datum
        } else {
            held.and_then(|(_, datum)| datum.clone())
        };
        let Some(datum) = datum else {
            if consumer {
                step.consumers.push((view.instrument.clone(), market, None));
            }
            return Ok((Vec::new(), step));
        };
        let mut targets: BTreeSet<&str> = BTreeSet::new();
        if fresh {
            targets.extend(
                self.consumers
                    .iter()
                    .filter(|(_, held)| held.market == market)
                    .map(|(id, _)| id.as_str()),
            );
        }
        if consumer {
            targets.insert(view.instrument.as_str());
        }
        let mut out = Vec::new();
        for instrument in targets {
            let fact = NormalizedFact {
                provider: provider.clone(),
                route: route.clone(),
                instrument: instrument.to_string(),
                market,
                occurred_at_ns: datum.midnight_ns,
                available_at_ns: datum.midnight_ns,
                ingested_at_ns: view.decision_at_ns,
                revision: 0,
                quality: Quality::Healthy,
                values: BTreeMap::new(),
                codes: datum.codes.clone(),
                flags: BTreeMap::from([(TRADING_DAY_FLAG.to_string(), datum.trading_day)]),
            };
            let published = self
                .consumers
                .get(instrument)
                .map(|held| held.published.clone())
                .unwrap_or_default();
            let news = stamp(&published, TRADING_DAYS, fact)?;
            if let Some(news) = &news {
                out.push(news.clone());
            }
            step.consumers.push((instrument.to_string(), market, news));
        }
        Ok((out, step))
    }

    /// Records a step [`TradingDayAxis::on_view`] returned.
    pub(super) fn commit(&mut self, step: AxisStep) {
        if let Some((code, reading)) = step.reading {
            self.readings.insert(code, reading);
        }
        for (instrument, market, news) in step.consumers {
            let held = self.consumers.entry(instrument).or_insert(AxisConsumer {
                market,
                published: BTreeMap::new(),
            });
            if let Some(fact) = news {
                held.published.insert(TRADING_DAYS, fact);
            }
        }
    }
}

/// The axis on `date`, or `None` when the calendar does not know a day it
/// needs.
fn axis_datum(
    calendar: &dyn MarketCalendar,
    market: MarketId,
    date: NaiveDate,
) -> Result<Option<AxisDatum>> {
    let Some(open) = calendar.is_open_day(date) else {
        return Ok(None);
    };
    let (Some(previous), Some(next)) = (walk(calendar, date, false), walk(calendar, date, true))
    else {
        return Ok(None);
    };
    let session = if open { date } else { previous };
    let midnight = date
        .and_hms_opt(0, 0, 0)
        .and_then(|naive| naive.and_local_timezone(market_tz(market)).earliest())
        .and_then(|local| local.timestamp_nanos_opt())
        .ok_or_else(|| contract(format!("{date} has no {market} midnight")))?;
    Ok(Some(AxisDatum {
        midnight_ns: midnight,
        codes: BTreeMap::from([
            (SESSION_DATE.to_string(), session.to_string()),
            (PREVIOUS_SESSION_DATE.to_string(), previous.to_string()),
            (NEXT_SESSION_DATE.to_string(), next.to_string()),
            (
                CALENDAR_REVISION.to_string(),
                calendar.revision().as_str().to_string(),
            ),
        ]),
        trading_day: open,
    }))
}

/// The nearest open day strictly after (`forward`) or before `date`; `None`
/// when a day on the way is unknown or none lies within [`AXIS_SCAN_DAYS`].
pub(crate) fn walk(
    calendar: &dyn MarketCalendar,
    date: NaiveDate,
    forward: bool,
) -> Option<NaiveDate> {
    let mut cursor = date;
    for _ in 0..AXIS_SCAN_DAYS {
        cursor = if forward {
            cursor.checked_add_days(Days::new(1))?
        } else {
            cursor.checked_sub_days(Days::new(1))?
        };
        if calendar.is_open_day(cursor)? {
            return Some(cursor);
        }
    }
    None
}

fn local_date(market: MarketId, at_ns: i64) -> NaiveDate {
    local_datetime(at_ns, market_tz(market)).date_naive()
}

fn contract(reason: impl Into<String>) -> CompositionError {
    CompositionError::Contract(reason.into())
}
