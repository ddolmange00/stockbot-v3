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
//! (`HOLD_NEW_ENTRY`). A fact takes the benchmark bar's quality, so a degraded
//! or corrupt benchmark day is judged by the same gate.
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
//! # Registered, never published here
//!
//! [`UNPRODUCED`]: `HIDDEN_GEM.GRADE` (§3-2), `PROMOTION.SWING_TO_ACCUMULATE`
//! (§7-3), `ACCUMULATION.TRANCHE_DUE` (§7-2) and `THESIS.INVALIDATION` (§7-2
//! ①) need data the platform does not collect — see
//! `stock_strategy::registry::capability`. No derivation produces them, so a
//! deployment cannot declare them derived (`Derivation::new` refuses), and a
//! package that requires one stays `DATA_NOT_READY`.

use std::collections::{BTreeMap, BTreeSet};

use stock_data::bar::Bar;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;
use stock_domain::quality::Quality;
use stock_provider::orchestrator::registry::ProviderId;
use stock_stream::facts::NormalizedFact;

use super::bars::BarStore;
use super::derive::{held_bars, stamp};
use super::{CompositionError, Result, TruthView};

/// The §7-2 market-direction gate.
pub const BENCHMARK_GATE: &str = "BENCHMARK.MA50_MA200";

/// Every capability this module derives (a deployment declares it with the
/// others, `RuntimeComposition::with_derived_facts`).
pub const DERIVED_CAPABILITIES: [&str; 1] = [BENCHMARK_GATE];

/// The ACCUMULATE capabilities registered ahead of any producer (module doc).
pub const UNPRODUCED: [&str; 4] = [
    "HIDDEN_GEM.GRADE",
    "PROMOTION.SWING_TO_ACCUMULATE",
    "ACCUMULATION.TRANCHE_DUE",
    "THESIS.INVALIDATION",
];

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
    /// `(occurred, revision)` of the benchmark bar read.
    key: (i64, u32),
    available_at_ns: i64,
    quality: Quality,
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
    /// Refused: a blank id, a market named twice, a benchmark for a market
    /// without a route (it would never be read) and a routed market without a
    /// benchmark (its gate would stay unknown for a reason no fact shows).
    pub fn new(routed: &BTreeSet<&'static str>, benchmarks: &[(MarketId, String)]) -> Result<Self> {
        let mut named = BTreeMap::new();
        for (market, instrument) in benchmarks {
            if instrument.trim().is_empty() {
                return Err(contract(format!("the {market} benchmark has a blank id")));
            }
            if named.insert(market.code(), instrument.clone()).is_some() {
                return Err(contract(format!("{market} names two benchmarks")));
            }
            if !routed.contains(market.code()) {
                return Err(contract(format!(
                    "{market} names a benchmark and derives no {BENCHMARK_GATE}"
                )));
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
        let reading = match bars.latest_completed(benchmark, Timeframe::D1) {
            Some(latest)
                if latest.provenance.ingested_at_ns <= view.decision_at_ns
                    && held.is_none_or(|held| {
                        held.key != (latest.provenance.occurred_at_ns, latest.provenance.revision)
                    }) =>
            {
                let lane = held_bars(bars, benchmark, Timeframe::D1)?;
                let fresh = Reading {
                    key: (latest.provenance.occurred_at_ns, latest.provenance.revision),
                    available_at_ns: latest.provenance.available_at_ns,
                    quality: latest.provenance.quality,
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
            let news = stamp(&published, BENCHMARK_GATE, fact)?;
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

fn contract(reason: impl Into<String>) -> CompositionError {
    CompositionError::Contract(reason.into())
}
