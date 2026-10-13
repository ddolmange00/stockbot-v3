//! The market regime and breadth facts the host derives (STR-32 §0-2
//! "국면·시장 폭", the score indicators' market axis; lead 46 2026-10-13),
//! one engine for every market — the benchmark the deployment names for it
//! (`derive_acc.rs`) and the deployment's universe.
//!
//! Every gap carries its cause (owner 2026-10-13 04:1x): a label a kernel
//! cannot decide is a code saying why, never a blank "unknown".
//!
//! # `REGIME.COMPOSITE` — the market's regime
//!
//! Over the benchmark's completed `D1` lane (the one `BENCHMARK.MA50_MA200`
//! reads): `stock_data::regime::compute_trend_state` (code `regime_trend`:
//! `bull` | `sideways` | `bear`), `compute_market_posture` (`regime_posture`,
//! with `regime_short`), `compute_volatility_state` (`regime_volatility`; KR
//! on the KOSPI board, US on percentiles only — `Board::Kosdaq`'s rule, the
//! absolute cuts being KOSPI's) and `compute_composite_regime`
//! (`regime_composite`). A label the kernel leaves undecided is the cause
//! instead (`벤치마크 일봉 180/264` …). Every metric the kernels return is a
//! value (`ma200_dist_pct`, `adx_14`, `rv20_percentile` …); code
//! `regime_benchmark` names the benchmark. The fact takes the worst quality
//! of the lane read.
//!
//! # `BREADTH.INTERNALS` — the market's participation
//!
//! `stock_data::breadth::BreadthInternalsAccumulator` — MA 20/50/200,
//! 252-session new highs and lows, 10-session A/D smoothing, at least
//! [`BREADTH_MIN_MEMBERS`] members, 0.9 window coverage (the kernel's
//! defaults) — over the deployment universe's completed `D1` lanes
//! ([`MarketRegime::set_universe`]: the daily feeds' instruments but the
//! benchmark), on the benchmark's session axis, judged on its latest session.
//! A corporate-action jump drops a symbol from the windows it touches: KR
//! outside the daily price limit (`kr_limit_jump`), US `|ln r| ≥ 0.4` (the US
//! screen's `CORPORATE_ACTION_LOG_RETURN_LIMIT`, [`US_JUMP_LOG_LIMIT`]). Every
//! number of the kernel's flat record is a value (`member_count`,
//! `above_ma50_pct`, `new_highs` …); codes `breadth_session`,
//! `breadth_coverage` (universe instruments holding the judged session's bar),
//! `breadth_guard`, `breadth_blank_reasons` (the kernel's, when any) and
//! `breadth_refused` (instruments whose lane the kernel refused, with why).
//! Fewer members than the minimum is a `MISSING` fact whose `breadth_cause`
//! says how many. The fact takes the worst quality of the judged session's
//! bars.
//!
//! # When
//!
//! A new latest benchmark bar (a day, or its correction) re-reads both and
//! publishes them to every instrument of the market seen so far. The
//! universe's bars of the judged session can come after the benchmark's, so
//! the breadth is read again whenever the coverage of the judged session first
//! crosses a step of [`COVERAGE_STEPS`], and published again to every
//! instrument. Any other view publishes the current readings to its own
//! instrument when it does not hold them yet. A bar ingested after the view's
//! instant is not read. Clocks: occurred = the benchmark bar's session
//! completion, available = the latest availability read, ingested = the view.
//! The benchmark is context: its own views publish nothing here.
//!
//! News, revisions and refusals follow `derive.rs`: the same datum again is
//! not published, a view that fails changes nothing ([`MarketRegime::commit`]).

use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;
use stock_data::bar::Bar;
use stock_data::breadth::{
    BreadthField, BreadthInternalsAccumulator, BreadthInternalsParams, CaJump, kr_limit_jump,
    log_return_jump,
};
use stock_data::calendar::{local_datetime, market_tz};
use stock_data::regime::{
    Board, MIN_HISTORY_PCTILE, MIN_POSTURE_BARS, MIN_TREND_BARS, MIN_VOL_BARS,
    compute_composite_regime, compute_market_posture, compute_trend_state,
    compute_volatility_state,
};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;
use stock_domain::quality::Quality;
use stock_provider::orchestrator::health::worse_of;
use stock_provider::orchestrator::registry::ProviderId;
use stock_stream::facts::NormalizedFact;

use super::bars::BarStore;
use super::derive::{fixed_from_stat, held_bars, stamp, with_bar_inputs};
use super::{CompositionError, Result, TruthView};

/// The market's regime.
pub const REGIME: &str = "REGIME.COMPOSITE";
/// The market's breadth.
pub const BREADTH: &str = "BREADTH.INTERNALS";
/// What this module derives.
pub const DERIVED_CAPABILITIES: [&str; 2] = [REGIME, BREADTH];

/// Coverage of the judged session at which the breadth is read again.
pub const COVERAGE_STEPS: [f64; 4] = [0.5, 0.9, 0.99, 1.0];
/// Members the breadth needs (the kernel's default).
pub const BREADTH_MIN_MEMBERS: usize = 20;
/// The US corporate-action jump limit (`stockbot/strategies/us_core_screen.py`
/// `CORPORATE_ACTION_LOG_RETURN_LIMIT`).
pub const US_JUMP_LOG_LIMIT: f64 = 0.4;

/// `REGIME.COMPOSITE`: the benchmark instrument.
pub const REGIME_BENCHMARK: &str = "regime_benchmark";
/// `REGIME.COMPOSITE`: the long trend label, or why none.
pub const REGIME_TREND: &str = "regime_trend";
/// `REGIME.COMPOSITE`: the posture label, or why none.
pub const REGIME_POSTURE: &str = "regime_posture";
/// `REGIME.COMPOSITE`: the short direction the posture was built from.
pub const REGIME_SHORT: &str = "regime_short";
/// `REGIME.COMPOSITE`: the volatility label, or why none.
pub const REGIME_VOLATILITY: &str = "regime_volatility";
/// `REGIME.COMPOSITE`: `<trend>_<volatility>`, or why none.
pub const REGIME_COMPOSITE: &str = "regime_composite";
/// `BREADTH.INTERNALS`: the judged session.
pub const BREADTH_SESSION: &str = "breadth_session";
/// `BREADTH.INTERNALS`: universe instruments holding the judged session's bar.
pub const BREADTH_COVERAGE: &str = "breadth_coverage";
/// `BREADTH.INTERNALS`: the corporate-action guard applied.
pub const BREADTH_GUARD: &str = "breadth_guard";
/// `BREADTH.INTERNALS`: the kernel's blank reasons.
pub const BREADTH_BLANK_REASONS: &str = "breadth_blank_reasons";
/// `BREADTH.INTERNALS`: lanes the kernel refused, with why.
pub const BREADTH_REFUSED: &str = "breadth_refused";
/// `BREADTH.INTERNALS`: why there is no reading (a `MISSING` fact).
pub const BREADTH_CAUSE: &str = "breadth_cause";

// ── state ────────────────────────────────────────────────────────────────────

/// One capability's fact for every consumer, but its instrument.
#[derive(Clone, Debug, PartialEq)]
struct Payload {
    occurred_at_ns: i64,
    available_at_ns: i64,
    quality: Quality,
    values: BTreeMap<String, Fixed>,
    codes: BTreeMap<String, String>,
    read_set: [u8; 32],
}

#[derive(Clone, Debug)]
struct MarketReading {
    /// Latest event clock and dependency version of the benchmark lane.
    key: (i64, u64),
    /// The judged session: the benchmark's latest, market-local.
    session: NaiveDate,
    regime: Payload,
    breadth: Payload,
    /// Universe instruments holding the judged session's bar, as last counted.
    covered: usize,
    /// The first step of [`COVERAGE_STEPS`] not crossed yet.
    next_step: usize,
    /// Bumped at every re-read: what a consumer last received.
    version: u64,
}

#[derive(Clone, Debug)]
struct Consumer {
    market: MarketId,
    version: u64,
    published: BTreeMap<&'static str, NormalizedFact>,
}

/// The regime and breadth of each market, and what has been published.
#[derive(Clone, Debug, Default)]
pub struct MarketRegime {
    /// Market code → benchmark instrument id.
    benchmarks: BTreeMap<&'static str, String>,
    /// Market code → the universe the breadth reads.
    universe: BTreeMap<&'static str, BTreeSet<String>>,
    /// Instrument → its latest knowable daily session.
    latest: BTreeMap<String, NaiveDate>,
    readings: BTreeMap<&'static str, MarketReading>,
    consumers: BTreeMap<String, Consumer>,
    versions: u64,
}

/// What one view changes, applied by [`MarketRegime::commit`] only once the
/// whole view succeeded.
#[derive(Debug, Default)]
pub(super) struct RegimeStep {
    latest: Option<(String, NaiveDate)>,
    reading: Option<(&'static str, MarketReading)>,
    versions: Option<u64>,
    consumers: Vec<RegimeConsumer>,
}

/// One entry of [`RegimeStep`]'s `consumers`.
type RegimeConsumer = (String, MarketId, u64, Vec<(&'static str, NormalizedFact)>);

/// The routes of `market`'s two capabilities, when bound.
pub(super) type RegimeRoutes<'r> = (
    Option<&'r (String, ProviderId)>,
    Option<&'r (String, ProviderId)>,
);

impl MarketRegime {
    /// The engine over `benchmarks` for the markets `routed` names (a route of
    /// either capability). A routed market without a benchmark is refused:
    /// its regime would stay unread for a reason no fact shows.
    pub fn new(routed: &BTreeSet<&'static str>, benchmarks: &[(MarketId, String)]) -> Result<Self> {
        let named: BTreeMap<&'static str, String> = benchmarks
            .iter()
            .map(|(market, id)| (market.code(), id.clone()))
            .collect();
        if let Some(missing) = routed.iter().find(|code| !named.contains_key(*code)) {
            return Err(contract(format!(
                "{REGIME}/{BREADTH} is derived in {missing} and no {missing} benchmark is named"
            )));
        }
        Ok(MarketRegime {
            benchmarks: named,
            ..MarketRegime::default()
        })
    }

    /// The universe each market's breadth reads (module doc). A market without
    /// one publishes a `MISSING` breadth saying so.
    pub fn set_universe(&mut self, universe: &[(MarketId, BTreeSet<String>)]) {
        for (market, instruments) in universe {
            let benchmark = self.benchmarks.get(market.code());
            let members: BTreeSet<String> = instruments
                .iter()
                .filter(|id| Some(*id) != benchmark)
                .cloned()
                .collect();
            self.universe
                .entry(market.code())
                .or_default()
                .extend(members);
        }
    }

    /// The facts one view derives (module doc), and the step that records
    /// them. Changes nothing.
    pub(super) fn on_view(
        &self,
        view: &TruthView,
        bars: &BarStore,
        routes: RegimeRoutes<'_>,
    ) -> Result<(Vec<NormalizedFact>, RegimeStep)> {
        let mut step = RegimeStep::default();
        let market = view.market;
        let code = market.code();
        if routes.0.is_none() && routes.1.is_none() {
            return Ok((Vec::new(), step));
        }
        let Some(benchmark) = self.benchmarks.get(code) else {
            return Ok((Vec::new(), step));
        };
        let consumer = view.instrument != *benchmark;
        let universe = self.universe.get(code);
        let now = view.decision_at_ns;

        // The view's own latest session, for the coverage count.
        if consumer
            && universe.is_some_and(|members| members.contains(&view.instrument))
            && let Some(session) = latest_session(bars, &view.instrument, market, now)
            && self.latest.get(&view.instrument) != Some(&session)
        {
            step.latest = Some((view.instrument.clone(), session));
        }

        let held = self.readings.get(code);
        let key = bars
            .latest_completed(benchmark, Timeframe::D1)
            .filter(|latest| latest.provenance.ingested_at_ns <= now)
            .map(|latest| {
                (
                    latest.provenance.occurred_at_ns,
                    bars.generation(benchmark, Timeframe::D1),
                )
            });
        let mut reading = held.cloned();
        let mut broadcast = false;
        if let Some(key) = key
            && held.is_none_or(|held| held.key != key)
        {
            let version = self.versions + 1;
            reading = Some(read(market, benchmark, universe, bars, now, key, version)?);
            step.versions = Some(version);
            broadcast = true;
        } else if let (Some(held), Some((_, session))) = (reading.as_mut(), &step.latest)
            && *session == held.session
        {
            // One more universe instrument reached the judged session.
            held.covered += 1;
            let total = universe.map_or(0, BTreeSet::len);
            let due = held.next_step < COVERAGE_STEPS.len()
                && crossed(held.covered, total, COVERAGE_STEPS[held.next_step]);
            if due {
                // The running count can hold an instrument the last read
                // already counted before its first view: count exactly.
                let session = held.session;
                held.covered = universe.map_or(0, |members| {
                    members
                        .iter()
                        .filter(|id| latest_session(bars, id, market, now) == Some(session))
                        .count()
                });
            }
            if due && crossed(held.covered, total, COVERAGE_STEPS[held.next_step]) {
                let version = self.versions + 1;
                let lane = held_bars(bars, benchmark, Timeframe::D1)?;
                let (breadth, covered) = breadth_payload(
                    market,
                    universe,
                    bars,
                    lane,
                    now,
                    (held.key.0, held.regime.available_at_ns),
                )?;
                held.breadth = breadth;
                held.covered = covered;
                held.next_step = steps_crossed(covered, total);
                held.version = version;
                step.versions = Some(version);
                broadcast = true;
            }
        }
        if (broadcast || step.latest.is_some())
            && let Some(changed) = &reading
        {
            step.reading = Some((code, changed.clone()));
        }

        let Some(reading) = reading else {
            if consumer {
                step.consumers
                    .push((view.instrument.clone(), market, 0, Vec::new()));
            }
            return Ok((Vec::new(), step));
        };
        let mut targets: BTreeSet<&str> = BTreeSet::new();
        if broadcast {
            targets.extend(
                self.consumers
                    .iter()
                    .filter(|(_, held)| held.market == market)
                    .map(|(id, _)| id.as_str()),
            );
        }
        if consumer
            && self
                .consumers
                .get(&view.instrument)
                .is_none_or(|held| held.version != reading.version)
        {
            targets.insert(view.instrument.as_str());
        }
        let mut out = Vec::new();
        for instrument in targets {
            let published = self
                .consumers
                .get(instrument)
                .map(|held| held.published.clone())
                .unwrap_or_default();
            let mut news = Vec::new();
            for (capability, route, payload) in [
                (REGIME, routes.0, &reading.regime),
                (BREADTH, routes.1, &reading.breadth),
            ] {
                let Some((route, provider)) = route else {
                    continue;
                };
                let fact = NormalizedFact {
                    provider: provider.clone(),
                    route: route.clone(),
                    instrument: instrument.to_string(),
                    market,
                    occurred_at_ns: payload.occurred_at_ns,
                    available_at_ns: payload.available_at_ns,
                    ingested_at_ns: now,
                    revision: 0,
                    quality: payload.quality,
                    values: payload.values.clone(),
                    codes: payload.codes.clone(),
                    flags: BTreeMap::new(),
                };
                if let Some(fact) = stamp(
                    &published,
                    capability,
                    with_bar_inputs(fact, payload.read_set),
                )? {
                    out.push(fact.clone());
                    news.push((capability, fact));
                }
            }
            step.consumers
                .push((instrument.to_string(), market, reading.version, news));
        }
        Ok((out, step))
    }

    /// Records a step [`MarketRegime::on_view`] returned.
    pub(super) fn commit(&mut self, step: RegimeStep) {
        if let Some((instrument, session)) = step.latest {
            self.latest.insert(instrument, session);
        }
        if let Some((code, reading)) = step.reading {
            self.readings.insert(code, reading);
        }
        if let Some(versions) = step.versions {
            self.versions = versions;
        }
        for (instrument, market, version, news) in step.consumers {
            let held = self.consumers.entry(instrument).or_insert(Consumer {
                market,
                version: 0,
                published: BTreeMap::new(),
            });
            if version != 0 {
                held.version = version;
            }
            for (capability, fact) in news {
                held.published.insert(capability, fact);
            }
        }
    }
}

// ── reading ──────────────────────────────────────────────────────────────────

/// Both payloads at the benchmark's `key`.
fn read(
    market: MarketId,
    benchmark: &str,
    universe: Option<&BTreeSet<String>>,
    bars: &BarStore,
    now: i64,
    key: (i64, u64),
    version: u64,
) -> Result<MarketReading> {
    let lane = held_bars(bars, benchmark, Timeframe::D1)?;
    let last = lane
        .last()
        .ok_or_else(|| contract(format!("the {market} benchmark lane is empty")))?;
    let session = local_date(market, last.ts_ns());
    let inputs = bars
        .input_window(benchmark, Timeframe::D1, 0..lane.len())
        .ok_or_else(|| contract(format!("the {market} benchmark lane has no inputs")))?;
    let digest = bars
        .input_digest(benchmark, Timeframe::D1, 0..lane.len())
        .ok_or_else(|| contract(format!("the {market} benchmark lane has no inputs")))?;
    let regime = regime_payload(
        market,
        benchmark,
        lane,
        (key.0, inputs.available_at_ns),
        inputs.quality,
        digest,
    )?;
    let (breadth, covered) = breadth_payload(
        market,
        universe,
        bars,
        lane,
        now,
        (key.0, inputs.available_at_ns),
    )?;
    let total = universe.map_or(0, BTreeSet::len);
    Ok(MarketReading {
        key,
        session,
        regime,
        breadth,
        covered,
        next_step: steps_crossed(covered, total),
        version,
    })
}

/// `REGIME.COMPOSITE` over the benchmark `lane` (module doc).
fn regime_payload(
    market: MarketId,
    benchmark: &str,
    lane: &[Bar],
    clocks: (i64, i64),
    quality: Quality,
    read_set: [u8; 32],
) -> Result<Payload> {
    let n = lane.len();
    let mut values = BTreeMap::new();
    let mut put = |key: &str, value: Option<f64>| -> Result<()> {
        if let Some(value) = value {
            values.insert(key.to_string(), fixed_from_stat(value)?);
        }
        Ok(())
    };
    let trend = compute_trend_state(lane)?;
    let posture = compute_market_posture(lane, trend.map(|(state, _)| state))?;
    let board = match market {
        MarketId::Kr => Board::Kospi,
        MarketId::Us => Board::Kosdaq,
    };
    let volatility = compute_volatility_state(lane, board)?;
    if let Some((_, metrics)) = &trend {
        put("ma200_dist_pct", metrics.ma200_dist_pct)?;
        put("ma50_200_spread_pct", metrics.ma50_200_spread_pct)?;
        put("ma200_slope_20d_pct", metrics.ma200_slope_20d_pct)?;
        put("ret_63d_pct", metrics.ret_63d_pct)?;
        put("donchian_60_pos", metrics.donchian_60_pos)?;
        put("adx_14", metrics.adx_14)?;
        put("trend_vote", Some(f64::from(metrics.vote)))?;
    }
    if let Some((_, metrics)) = &posture {
        put("ret_20d_pct", metrics.ret_20d_pct)?;
        put("dd_from_high_60d_pct", metrics.dd_from_high_60d_pct)?;
        put("ma20_dist_pct", metrics.ma20_dist_pct)?;
        put("ma50_dist_pct", metrics.ma50_dist_pct)?;
    }
    if let Some((_, metrics)) = &volatility {
        put("rv20_annual_pct", metrics.rv20_annual_pct)?;
        put("rv60_annual_pct", metrics.rv60_annual_pct)?;
        put("atr_pct", metrics.atr_pct)?;
        put("rv20_percentile", metrics.rv20_percentile)?;
        put("atr_percentile", metrics.atr_percentile)?;
        put("vol_of_vol_z", metrics.vol_of_vol_z)?;
    }
    let short_of = |need: usize| format!("벤치마크 일봉 {n}/{need}");
    let corrupt = "벤치마크 일봉에 0 이하 가격 — 판정 거부".to_string();
    let mut codes = BTreeMap::from([(REGIME_BENCHMARK.to_string(), benchmark.to_string())]);
    codes.insert(
        REGIME_TREND.to_string(),
        match &trend {
            Some((state, _)) => state.code().to_string(),
            None if n < MIN_TREND_BARS => short_of(MIN_TREND_BARS),
            None => corrupt.clone(),
        },
    );
    codes.insert(
        REGIME_POSTURE.to_string(),
        match (&posture, &trend) {
            (Some((state, _)), _) => state.code().to_string(),
            (None, None) => "추세 미판정 — 자세는 추세 위에서만 판정".to_string(),
            (None, Some(_)) if n < MIN_POSTURE_BARS => short_of(MIN_POSTURE_BARS),
            (None, Some(_)) => corrupt.clone(),
        },
    );
    if let Some((_, metrics)) = &posture {
        codes.insert(
            REGIME_SHORT.to_string(),
            metrics.short_state.code().to_string(),
        );
    }
    codes.insert(
        REGIME_VOLATILITY.to_string(),
        match &volatility {
            Some((state, _)) => state.code().to_string(),
            None if n < MIN_VOL_BARS => short_of(MIN_VOL_BARS),
            None => format!(
                "판정 불가: 일봉 {n} — rv20 백분위 이력 {MIN_HISTORY_PCTILE}개 미만{}",
                match market {
                    MarketId::Us => " · US 는 절대 기준 없음",
                    MarketId::Kr => "",
                }
            ),
        },
    );
    codes.insert(
        REGIME_COMPOSITE.to_string(),
        compute_composite_regime(
            trend.map(|(state, _)| state),
            volatility.map(|(state, _)| state),
        )
        .unwrap_or_else(|| "추세·변동성 중 미판정 있음 — 위 사유".to_string()),
    );
    Ok(Payload {
        occurred_at_ns: clocks.0,
        available_at_ns: clocks.1,
        quality,
        values,
        codes,
        read_set,
    })
}

/// `BREADTH.INTERNALS` judged on the benchmark `lane`'s last session (module
/// doc), and how many universe instruments hold that session's bar.
fn breadth_payload(
    market: MarketId,
    universe: Option<&BTreeSet<String>>,
    bars: &BarStore,
    lane: &[Bar],
    now: i64,
    clocks: (i64, i64),
) -> Result<(Payload, usize)> {
    let sessions: Vec<NaiveDate> = lane
        .iter()
        .map(|bar| local_date(market, bar.ts_ns()))
        .collect();
    let session = *sessions
        .last()
        .ok_or_else(|| contract(format!("the {market} benchmark lane is empty")))?;
    let mut codes = BTreeMap::from([(BREADTH_SESSION.to_string(), session.to_string())]);
    let missing = |codes: BTreeMap<String, String>, read_set: [u8; 32]| Payload {
        occurred_at_ns: clocks.0,
        available_at_ns: clocks.1,
        quality: Quality::Missing,
        values: BTreeMap::new(),
        codes,
        read_set,
    };
    let Some(universe) = universe.filter(|members| !members.is_empty()) else {
        codes.insert(
            BREADTH_CAUSE.to_string(),
            format!("{market} 유니버스 미지정 — 데일리 피드 종목 없음"),
        );
        return Ok((
            missing(codes, super::identity::input_digest("BREADTH", [])),
            0,
        ));
    };
    let params = BreadthInternalsParams::new(&[20, 50, 200], 252, 10, BREADTH_MIN_MEMBERS, 0.9)?;
    let us_guard = |series: &[(NaiveDate, f64)]| log_return_jump(series, US_JUMP_LOG_LIMIT);
    let guard: CaJump<'_> = match market {
        MarketId::Kr => &kr_limit_jump,
        MarketId::Us => &us_guard,
    };
    let guard_code = match market {
        MarketId::Kr => "KR 가격제한폭 밖 점프 제외(kr_limit_jump)",
        MarketId::Us => "US |ln r| ≥ 0.4 점프 제외",
    };
    codes.insert(BREADTH_GUARD.to_string(), guard_code.to_string());
    let mut accumulator = BreadthInternalsAccumulator::new(&sessions, params, Some(guard))?;
    let mut lane_bars: Vec<(NaiveDate, Bar)> = Vec::new();
    let mut covered = 0_usize;
    let mut quality = Quality::Healthy;
    let mut available = clocks.1;
    let mut digests = Vec::new();
    let mut refused: BTreeMap<String, usize> = BTreeMap::new();
    for instrument in universe {
        lane_bars.clear();
        let mut judged = None;
        for (index, done) in bars.completed(instrument, Timeframe::D1).enumerate() {
            if done.provenance.ingested_at_ns > now {
                continue;
            }
            let day = local_date(market, done.bar.ts_ns());
            if day > session {
                break;
            }
            if day == session {
                judged = Some((index, done.provenance));
            }
            lane_bars.push((day, *done.bar));
        }
        if lane_bars.is_empty() {
            continue;
        }
        if let Some((index, provenance)) = judged {
            covered += 1;
            quality = worse_of(quality, provenance.quality);
            available = available.max(provenance.available_at_ns);
            digests.extend(bars.input_digest(instrument, Timeframe::D1, index..index + 1));
        }
        if let Err(error) = accumulator.add(instrument, &lane_bars) {
            *refused.entry(error.to_string()).or_default() += 1;
        }
    }
    codes.insert(
        BREADTH_COVERAGE.to_string(),
        format!("{covered}/{} 종목 {session} 봉 보유", universe.len()),
    );
    if !refused.is_empty() {
        let lines: Vec<String> = refused
            .iter()
            .map(|(why, count)| format!("{count}종목 {why}"))
            .collect();
        codes.insert(BREADTH_REFUSED.to_string(), lines.join("; "));
    }
    let read_set = super::identity::input_digest("BREADTH.D1", digests);
    let Some(snapshot) = accumulator.snapshot() else {
        codes.insert(
            BREADTH_CAUSE.to_string(),
            format!(
                "표본 부족: {session} 등락 집계 종목 {BREADTH_MIN_MEMBERS}개 미만 (봉 보유 {covered})"
            ),
        );
        return Ok((missing(codes, read_set), covered));
    };
    let mut values = BTreeMap::new();
    for (key, field) in snapshot.to_flat_dict() {
        match field {
            BreadthField::Session(_) => {}
            BreadthField::Count(count) => {
                let raw = i64::try_from(count)
                    .map_err(|_| contract(format!("breadth {key} {count} overflows")))?;
                values.insert(
                    key,
                    Fixed::new(raw, 0).map_err(|e| contract(e.to_string()))?,
                );
            }
            BreadthField::Stat(Some(stat)) => {
                values.insert(key, fixed_from_stat(stat)?);
            }
            BreadthField::Stat(None) => {}
            BreadthField::Reasons(reasons) => {
                if !reasons.is_empty() {
                    codes.insert(BREADTH_BLANK_REASONS.to_string(), reasons.join(", "));
                }
            }
        }
    }
    Ok((
        Payload {
            occurred_at_ns: clocks.0,
            available_at_ns: available,
            quality,
            values,
            codes,
            read_set,
        },
        covered,
    ))
}

/// The market-local session of `instrument`'s latest daily bar knowable at
/// `now`.
fn latest_session(
    bars: &BarStore,
    instrument: &str,
    market: MarketId,
    now: i64,
) -> Option<NaiveDate> {
    bars.latest_completed(instrument, Timeframe::D1)
        .filter(|latest| latest.provenance.ingested_at_ns <= now)
        .map(|latest| local_date(market, latest.bar.ts_ns()))
}

/// Whether `covered` of `total` reaches `step`.
fn crossed(covered: usize, total: usize, step: f64) -> bool {
    total > 0 && covered as f64 >= step * total as f64
}

/// How many steps of [`COVERAGE_STEPS`] `covered` of `total` has crossed.
fn steps_crossed(covered: usize, total: usize) -> usize {
    COVERAGE_STEPS
        .iter()
        .take_while(|step| crossed(covered, total, **step))
        .count()
}

fn local_date(market: MarketId, at_ns: i64) -> NaiveDate {
    local_datetime(at_ns, market_tz(market)).date_naive()
}

fn contract(reason: impl Into<String>) -> CompositionError {
    CompositionError::Contract(reason.into())
}
