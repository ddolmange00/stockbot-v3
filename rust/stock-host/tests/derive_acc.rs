//! Golden: the ACCUMULATE market-direction gate the host derives
//! (`composition/derive_acc.rs`) — `BENCHMARK.MA50_MA200`, `STRATEGY.md` §7-2
//! "기준지수 50일선 위 ∧ 50 > 200, 지수 데이터 unknown → 보류" — for one KR and
//! one US consumer, through one engine (`MarketId` and the named benchmark
//! are the only differences).
//!
//! The bar store holds each market's benchmark and consumer daily bars the
//! way the runtime admits them (`lake_daily::daily_fact` rows admitted as
//! `OHLCV.D1`), and the derivation is fed views. Every expected number is
//! computed here from the closes, never read back from the producer.
//!
//! What this file proves:
//!
//! * the gate is the exact strict predicate on the benchmark's latest 200
//!   closes, in both markets, with the means as exact evidence;
//! * unknown is never a value: 199 bars, a bar not knowable at the view, and
//!   a missing benchmark publish nothing, and the 200th bar reaches every
//!   consumer seen before it;
//! * a fact is clocked at the benchmark bar and carries window quality; the same
//!   datum is not repeated, a correction is the next revision;
//! * the benchmark derives nothing for itself, a deployment must name the
//!   benchmarks its gate routes need — and may name one for a market that
//!   derives no gate, which publishes nothing there — and the ACCUMULATE
//!   capability with no producer cannot be declared derived.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use chrono::{Datelike, NaiveDate};
use serde_json::json;
use stock_data::calendar::MarketCalendar;
use stock_data::resample::{SessionInterval, session_interval};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;
use stock_domain::quality::Quality;
use stock_domain::time::Clock;
use stock_host::composition::derive::Derivation;
use stock_host::composition::derive_acc::{
    self, BENCHMARK_CLOSE, BENCHMARK_GATE, BENCHMARK_INSTRUMENT, BENCHMARK_SMA50, BENCHMARK_SMA200,
    FAIL, MARKET_DIRECTION_GATE, PASS, SLOW_WINDOW, UNPRODUCED,
};
use stock_host::composition::lake_daily::daily_fact;
use stock_host::composition::{
    BarStore, BootDocument, BootInputs, CalendarInput, KrCalendarInput, RuntimeComposition,
    TruthView, session_revision,
};
use stock_host::service::Time;
use stock_provider::orchestrator::registry::{ProviderId, ProviderRegistry};
use stock_runtime::config::{CONFIG_SCHEMA, CapabilityBinding, RuntimeConfigSnapshot, digest};
use stock_strategy::registry::capability::{CapabilityId, builtin};
use stock_stream::facts::NormalizedFact;
use stock_stream::pipeline::BarRow;

const NS: i64 = 1_000_000_000;
const MINUTE: i64 = 60 * NS;
const DAY: i64 = 24 * 60 * MINUTE;
const KRX: &str = "KRX_DAILY";
const NYSE: &str = "US_DAILY";

/// The benchmarks and consumers, one pair per market.
const KOSPI: &str = "IDX:KOSPI";
const SAMSUNG: &str = "KRX:005930";
const SPY: &str = "ARCA:SPY";
const APPLE: &str = "XNAS:AAPL";

/// Every binding: each market's daily bars and its gate route.
const ROUTES: [(&str, &str, &str); 4] = [
    ("kr-d1", "OHLCV.D1", KRX),
    ("us-d1", "OHLCV.D1", NYSE),
    ("kr-gate", BENCHMARK_GATE, KRX),
    ("us-gate", BENCHMARK_GATE, NYSE),
];

const KR_FIRST: &str = "2024-01-02";
const KR_LAST: &str = "2026-06-30";
/// The fixture's last trading day in both markets (a Friday).
const LAST_DAY: &str = "2025-09-26";

fn date(text: &str) -> NaiveDate {
    text.parse().expect("fixture date")
}

fn fixed(raw: i64, scale: u8) -> Fixed {
    Fixed::new(raw, scale).expect("in contract")
}

fn provider(id: &str) -> ProviderId {
    ProviderId::new(id).expect("provider")
}

fn market_of(route: &str) -> MarketId {
    if route.starts_with("us-") {
        MarketId::Us
    } else {
        MarketId::Kr
    }
}

/// Weekdays: the KR fixture calendar has no holiday.
fn kr_open_days() -> BTreeSet<NaiveDate> {
    let mut open = BTreeSet::new();
    let mut day = date(KR_FIRST);
    while day <= date(KR_LAST) {
        if day.weekday().num_days_from_monday() < 5 {
            open.insert(day);
        }
        day = day.succ_opt().expect("next day");
    }
    open
}

fn document(routes: &[(&str, &str, &str)]) -> BootDocument {
    let registry_routes: Vec<serde_json::Value> = routes
        .iter()
        .map(|(id, _, provider)| {
            let unit = match market_of(id) {
                MarketId::Kr => "KRW",
                MarketId::Us => "USD",
            };
            json!({
                "capability": id, "primary": provider, "fallback": [],
                "semantic_equivalence": "EXACT", "timestamp_semantics": "exchange_event_time",
                "revision_policy": "append_revision", "unit": unit,
                "class": "NEW_ENTRY", "budget_priority": "REQUIRED_LIVE_TRUTH"
            })
        })
        .collect();
    let budget = json!({"req_per_sec": 100, "concurrent": 10, "daily_quota": 100000,
        "monthly_quota": 1000000, "monthly_cost_cap": {"raw": 0, "scale": 0},
        "cost_per_request": {"raw": 0, "scale": 0}});
    let row = json!({"auth": "KEYED", "hysteresis_n": 2, "requires_resync": true});
    let mut budgets = serde_json::Map::new();
    let mut rows = serde_json::Map::new();
    for (_, _, provider) in routes {
        budgets.insert((*provider).to_string(), budget.clone());
        rows.insert((*provider).to_string(), row.clone());
    }
    let registry = json!({"route": registry_routes, "budget": budgets});
    let profile = json!({"provider": rows});
    let calendar = CalendarInput {
        kr: KrCalendarInput {
            session_hours: Default::default(),
            provisional_days: Default::default(),
            revision: "kr-acc-fixture-v1".into(),
            start: date(KR_FIRST),
            end: date(KR_LAST),
            open_days: kr_open_days(),
        },
        us_revision: "nyse-acc-fixture-v1".into(),
        us: None,
    };
    let bindings = routes
        .iter()
        .map(|(route, capability, _)| CapabilityBinding {
            route: (*route).into(),
            capability: (*capability).into(),
            market: market_of(route),
            freshness_ns: 30 * DAY,
            freshness_clock: Clock::Event,
            conflict_tolerance: fixed(0, 0),
        })
        .collect();
    BootDocument {
        runtime: RuntimeConfigSnapshot {
            schema: CONFIG_SCHEMA.into(),
            mode: ExecutionMode::Replay,
            provider_registry_hash: ProviderRegistry::from_json(&registry.to_string())
                .expect("registry")
                .config_hash()
                .expect("hash"),
            fault_profile_hash: digest(&serde_json::to_vec(&profile).expect("profile")),
            calendar_hash: digest(&serde_json::to_vec(&calendar).expect("calendar")),
            session_revision: session_revision(),
            bindings,
            common_required: Vec::new(),
            queue_capacity: 64,
            clock_tolerance_ns: NS,
        },
        provider_registry: registry,
        fault_profile: profile,
        calendar,
    }
}

fn truth(routes: &[(&str, &str, &str)], derived: &[&str]) -> RuntimeComposition {
    let bytes = serde_json::to_vec(&document(routes)).expect("boot bytes");
    let boot = BootInputs::load(&bytes, &digest(&bytes)).expect("boot inputs");
    let start = date(KR_FIRST)
        .and_hms_opt(0, 0, 0)
        .expect("midnight")
        .and_utc()
        .timestamp_nanos_opt()
        .expect("in range");
    RuntimeComposition::new(
        boot,
        Time {
            unix_ns: start,
            monotonic_ns: 0,
        },
    )
    .and_then(|truth| truth.with_derived_facts(derived))
    .expect("declared")
}

/// One market of the fixture.
struct Side {
    market: MarketId,
    d1_route: &'static str,
    gate_route: &'static str,
    provider: &'static str,
    benchmark: &'static str,
    consumer: &'static str,
    /// The benchmark's price scale (KRW index points at 2, USD at 2).
    scale: u8,
}

const KR: Side = Side {
    market: MarketId::Kr,
    d1_route: "kr-d1",
    gate_route: "kr-gate",
    provider: KRX,
    benchmark: KOSPI,
    consumer: SAMSUNG,
    scale: 2,
};

const US: Side = Side {
    market: MarketId::Us,
    d1_route: "us-d1",
    gate_route: "us-gate",
    provider: NYSE,
    benchmark: SPY,
    consumer: APPLE,
    scale: 2,
};

/// The last `n` sessions of `market` ending at [`LAST_DAY`], oldest first.
fn sessions(calendar: &dyn MarketCalendar, n: usize) -> Vec<SessionInterval> {
    let mut found = Vec::new();
    let mut day = date(LAST_DAY);
    while found.len() < n {
        if let Some(session) = session_interval(Timeframe::D1, calendar, day).expect("known day") {
            found.push(session);
        }
        day = day.pred_opt().expect("previous day");
    }
    found.reverse();
    found
}

/// A daily row received five minutes after its session completed.
fn row(
    side: &Side,
    instrument: &str,
    session: &SessionInterval,
    close: i64,
    quality: &str,
) -> BarRow {
    let received = session.end_ns + 5 * MINUTE;
    BarRow {
        instrument_id: instrument.to_string(),
        market: side.market.code().to_string(),
        ts_ns: session.start_ns,
        open: close,
        high: close,
        low: close,
        close,
        price_scale: side.scale,
        volume: 1_000,
        turnover: None,
        pit_available_at_ns: received,
        quality: quality.to_string(),
        source_id: "fixture".to_string(),
        revision: 0,
        ingested_at_ns: Some(received + NS),
    }
}

/// The world: common truth declaring the gate, and a store with both
/// calendars.
struct World {
    truth: RuntimeComposition,
    bars: BarStore,
}

impl World {
    fn new() -> World {
        let truth = truth(&ROUTES, &[BENCHMARK_GATE]);
        let bars = BarStore::from_capabilities(&builtin())
            .with_calendar(truth.calendar_handle(MarketId::Kr))
            .and_then(|store| store.with_calendar(truth.calendar_handle(MarketId::Us)))
            .expect("the store");
        World { truth, bars }
    }

    fn calendar(&self, market: MarketId) -> Arc<dyn MarketCalendar + Send + Sync> {
        self.truth.calendar_handle(market)
    }

    /// Admits one daily row; returns the fact it became.
    fn admit(&mut self, side: &Side, row: &BarRow) -> NormalizedFact {
        let calendar = self.calendar(side.market);
        let fact = daily_fact(
            row,
            calendar.as_ref(),
            side.d1_route,
            provider(side.provider),
            row.ingested_at_ns.expect("row clock"),
        )
        .expect("a daily fact");
        self.bars
            .admit(
                &CapabilityId("OHLCV.D1".to_string()),
                &fact,
                fact.ingested_at_ns,
            )
            .expect("admitted");
        fact
    }

    /// Admits `closes` for the benchmark on the market's last sessions, and
    /// the same number of flat bars for the consumer.
    fn fill(&mut self, side: &Side, closes: &[i64]) -> Vec<NormalizedFact> {
        let days = sessions(self.calendar(side.market).as_ref(), closes.len());
        let mut facts = Vec::new();
        for (session, close) in days.iter().zip(closes) {
            facts.push(self.admit(side, &row(side, side.benchmark, session, *close, "HEALTHY")));
            self.admit(side, &row(side, side.consumer, session, 10_000, "HEALTHY"));
        }
        facts
    }

    fn derivation(&self) -> Derivation {
        Derivation::new(&self.truth, &self.bars, 0)
            .and_then(|derivation| {
                derivation.with_benchmarks(&[
                    (MarketId::Kr, KOSPI.to_string()),
                    (MarketId::Us, SPY.to_string()),
                ])
            })
            .expect("a derivation")
    }
}

fn view(market: MarketId, instrument: &str, at_ns: i64) -> TruthView {
    TruthView {
        market,
        instrument: instrument.to_string(),
        delivery_seq: 0,
        decision_at_ns: at_ns,
        session: None,
        calendar_revision: String::new(),
        session_revision: String::new(),
        semantic_config_hash: String::new(),
        clock_healthy: true,
        tape: None,
        capabilities: BTreeMap::new(),
        facts: BTreeMap::new(),
    }
}

/// `1000.00 + i` for `n` days: a steady rise.
fn rising(n: usize) -> Vec<i64> {
    (0..n as i64).map(|i| 100_000 + i * 100).collect()
}

/// The expected fact datum, computed from the closes here.
fn expected(
    benchmark: &str,
    closes: &[i64],
    scale: u8,
) -> (BTreeMap<String, Fixed>, BTreeMap<String, String>) {
    let window = &closes[closes.len() - SLOW_WINDOW..];
    let slow: i64 = window.iter().sum();
    let fast: i64 = window[SLOW_WINDOW - 50..].iter().sum();
    let close = *window.last().expect("a close");
    // Real-number comparison on exact fractions: close > fast/50, fast/50 > slow/200.
    let pass = close * 50 > fast && fast * 200 > slow * 50;
    (
        BTreeMap::from([
            (BENCHMARK_CLOSE.to_string(), fixed(close, scale)),
            (BENCHMARK_SMA50.to_string(), fixed(fast * 2, scale + 2)),
            (BENCHMARK_SMA200.to_string(), fixed(slow * 5, scale + 3)),
        ]),
        BTreeMap::from([
            (
                MARKET_DIRECTION_GATE.to_string(),
                if pass { PASS } else { FAIL }.to_string(),
            ),
            (BENCHMARK_INSTRUMENT.to_string(), benchmark.to_string()),
        ]),
    )
}

/// [`expected`] at the scale the lake reader hands the benchmark's bars on:
/// brought up to the market's price scale when coarser (US 2 → 4), its own
/// when finer (a KR index in points at 2) — `composition/source.rs`, "One
/// price scale per market".
fn expected_read(
    side: &Side,
    closes: &[i64],
) -> (BTreeMap<String, Fixed>, BTreeMap<String, String>) {
    let scale = side.scale.max(side.market.price_scale());
    let factor = 10_i64.pow(u32::from(scale - side.scale));
    let closes: Vec<i64> = closes.iter().map(|close| close * factor).collect();
    expected(side.benchmark, &closes, scale)
}

// ── the predicate ────────────────────────────────────────────────────────────

/// A rising benchmark passes and a falling one fails, in both markets, each
/// fact on its market's gate route, for the consumer, clocked at the
/// benchmark's latest bar and ingested at the view.
#[test]
fn the_gate_is_the_benchmark_predicate_in_both_markets() {
    for (closes, gate) in [
        (rising(210), PASS),
        (rising(210).into_iter().rev().collect::<Vec<_>>(), FAIL),
    ] {
        let mut world = World::new();
        let mut last = BTreeMap::new();
        for side in [&KR, &US] {
            let facts = world.fill(side, &closes);
            last.insert(side.market.code(), facts.last().expect("a bar").clone());
        }
        let mut derivation = world.derivation();
        for side in [&KR, &US] {
            let bar = &last[side.market.code()];
            let at = bar.ingested_at_ns + MINUTE;
            let out = derivation
                .on_view(&view(side.market, side.consumer, at), &world.bars)
                .expect("derived");
            assert_eq!(out.len(), 1, "{}", side.market);
            let fact = &out[0];
            let (values, codes) = expected_read(side, &closes);
            assert_eq!(fact.instrument, side.consumer);
            assert_eq!(fact.market, side.market);
            assert_eq!(fact.route, side.gate_route);
            assert_eq!(fact.provider, provider(side.provider));
            assert_eq!(fact.values, values, "{}", side.market);
            let mut semantic_codes = fact.codes.clone();
            let input_digest = semantic_codes
                .remove(stock_host::composition::derive::BAR_INPUT_DIGEST)
                .expect("input lineage");
            assert_eq!(input_digest.len(), 64);
            assert!(
                input_digest
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            );
            assert_eq!(
                semantic_codes
                    .remove(stock_host::composition::derive::BAR_INPUT_VERSION)
                    .as_deref(),
                Some(stock_host::composition::derive::BAR_READ_SET_V1)
            );
            assert_eq!(semantic_codes, codes, "{}", side.market);
            assert_eq!(fact.codes[MARKET_DIRECTION_GATE], gate);
            assert!(fact.flags.is_empty());
            assert_eq!(
                (
                    fact.occurred_at_ns,
                    fact.available_at_ns,
                    fact.ingested_at_ns
                ),
                (bar.occurred_at_ns, bar.available_at_ns, at)
            );
            assert_eq!((fact.revision, fact.quality), (0, Quality::Healthy));
            fact.validate(at).expect("PIT-4 order");
        }
    }
}

/// "50일선 위" and "50 > 200" are strict: a close on its mean, or two equal
/// means, fail; one tick above passes. The exact means are the evidence.
#[test]
fn the_gate_is_strict_at_its_boundaries() {
    // 150 days at 900.00, 50 at 1000.00: SMA50 = close = 1000.00 > SMA200.
    let mut on_mean: Vec<i64> = vec![90_000; 150];
    on_mean.extend(vec![100_000; 50]);
    let mut above = on_mean.clone();
    *above.last_mut().expect("a close") = 100_001;
    // Flat: close = SMA50 = SMA200.
    let flat = vec![100_000; 200];
    for (closes, gate) in [(on_mean, FAIL), (above, PASS), (flat, FAIL)] {
        for side in [&KR, &US] {
            let mut world = World::new();
            let bar = world.fill(side, &closes).pop().expect("a bar");
            let out = world
                .derivation()
                .on_view(
                    &view(side.market, side.consumer, bar.ingested_at_ns),
                    &world.bars,
                )
                .expect("derived");
            assert_eq!(out.len(), 1);
            assert_eq!(out[0].codes[MARKET_DIRECTION_GATE], gate, "{}", side.market);
            assert_eq!(out[0].values, expected_read(side, &closes).0);
        }
    }
}

// ── unknown is never a value ─────────────────────────────────────────────────

/// 199 benchmark bars publish nothing; the 200th, seen on the benchmark's own
/// view, reaches the consumer seen before it — and nothing for the benchmark.
#[test]
fn the_gate_waits_for_two_hundred_bars_then_reaches_every_consumer() {
    for side in [&KR, &US] {
        let mut world = World::new();
        let closes = rising(200);
        let days = sessions(world.calendar(side.market).as_ref(), 200);
        for (session, close) in days.iter().zip(&closes).take(199) {
            world.admit(side, &row(side, side.benchmark, session, *close, "HEALTHY"));
        }
        let mut derivation = world.derivation();
        let before = days[199].start_ns;
        assert!(
            derivation
                .on_view(&view(side.market, side.consumer, before), &world.bars)
                .expect("derived")
                .is_empty(),
            "{}: 199 bars are unknown",
            side.market
        );
        let bar = world.admit(
            side,
            &row(side, side.benchmark, &days[199], closes[199], "HEALTHY"),
        );
        let out = derivation
            .on_view(
                &view(side.market, side.benchmark, bar.ingested_at_ns),
                &world.bars,
            )
            .expect("derived");
        assert_eq!(
            out.iter()
                .map(|fact| fact.instrument.as_str())
                .collect::<Vec<_>>(),
            [side.consumer],
            "{}",
            side.market
        );
        // The consumer's next view carries it already: nothing again.
        assert!(
            derivation
                .on_view(
                    &view(side.market, side.consumer, bar.ingested_at_ns + MINUTE),
                    &world.bars,
                )
                .expect("derived")
                .is_empty()
        );
    }
}

/// A benchmark bar received after the view's instant is not knowable there:
/// the view keeps the previous day's gate, never the future one.
#[test]
fn a_benchmark_bar_not_yet_received_is_not_read() {
    for side in [&KR, &US] {
        let mut world = World::new();
        let closes = rising(201);
        let facts = world.fill(side, &closes);
        let mut derivation = world.derivation();
        let (previous, latest) = (&facts[199], &facts[200]);
        let at = latest.ingested_at_ns - 1;
        let out = derivation
            .on_view(&view(side.market, side.consumer, at), &world.bars)
            .expect("derived");
        // Nothing was read yet at all: the latest bar is the only one the
        // store shows, and it is not knowable.
        assert!(out.is_empty(), "{}", side.market);
        let out = derivation
            .on_view(
                &view(side.market, side.consumer, latest.ingested_at_ns),
                &world.bars,
            )
            .expect("derived");
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].occurred_at_ns, latest.occurred_at_ns);
        assert!(out[0].occurred_at_ns > previous.occurred_at_ns);
    }
}

// ── clocks, quality, revisions ───────────────────────────────────────────────

/// The fact takes the benchmark bar's quality; a correction of the latest
/// benchmark day is the next revision for every consumer.
#[test]
fn quality_is_the_benchmark_bars_and_a_correction_is_the_next_revision() {
    for side in [&KR, &US] {
        let mut world = World::new();
        let closes = rising(200);
        let days = sessions(world.calendar(side.market).as_ref(), 200);
        for (session, close) in days.iter().zip(&closes).take(199) {
            world.admit(side, &row(side, side.benchmark, session, *close, "HEALTHY"));
        }
        world.admit(
            side,
            &row(side, side.consumer, &days[199], 10_000, "HEALTHY"),
        );
        let degraded = world.admit(
            side,
            &row(side, side.benchmark, &days[199], closes[199], "DEGRADED"),
        );
        let mut derivation = world.derivation();
        let first = derivation
            .on_view(
                &view(side.market, side.consumer, degraded.ingested_at_ns),
                &world.bars,
            )
            .expect("derived");
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].quality, Quality::Degraded);
        assert_eq!(first[0].revision, 0);

        // The provider corrects the day to a lower close: FAIL, revision 1.
        let mut corrected = row(side, side.benchmark, &days[199], 1, "HEALTHY");
        corrected.revision = 1;
        corrected.ingested_at_ns = corrected.ingested_at_ns.map(|at| at + MINUTE);
        let correction = world.admit(side, &corrected);
        let out = derivation
            .on_view(
                &view(side.market, side.benchmark, correction.ingested_at_ns),
                &world.bars,
            )
            .expect("derived");
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].instrument, side.consumer);
        assert_eq!(out[0].revision, 1);
        assert_eq!(out[0].quality, Quality::Healthy);
        assert_eq!(out[0].codes[MARKET_DIRECTION_GATE], FAIL);
    }
}

// ── configuration ────────────────────────────────────────────────────────────

/// A healthy benchmark tail cannot erase a degraded close in SMA200.
/// A bar outside the 200-day window does not taint this predicate, and a
/// verified quality correction restores it without changing the numbers.
#[test]
fn benchmark_quality_follows_the_two_hundred_day_input_window() {
    for side in [&KR, &US] {
        for (bad, expected_quality) in [(9, Quality::Healthy), (10, Quality::Degraded)] {
            let mut world = World::new();
            let closes = rising(210);
            let days = sessions(world.calendar(side.market).as_ref(), closes.len());
            let mut last = None;
            for (i, (session, close)) in days.iter().zip(&closes).enumerate() {
                last = Some(world.admit(
                    side,
                    &row(
                        side,
                        side.benchmark,
                        session,
                        *close,
                        if i == bad { "DEGRADED" } else { "HEALTHY" },
                    ),
                ));
            }
            let tail = last.expect("benchmark");
            let mut derivation = world.derivation();
            let first = derivation
                .on_view(
                    &view(side.market, side.consumer, tail.ingested_at_ns),
                    &world.bars,
                )
                .expect("derived");
            assert_eq!(first.len(), 1);
            assert_eq!(
                first[0].quality, expected_quality,
                "{} bad {bad}",
                side.market
            );
            assert_eq!(first[0].codes[MARKET_DIRECTION_GATE], PASS);
            if bad == 10 {
                let known = tail.ingested_at_ns + MINUTE;
                let mut corrected = row(side, side.benchmark, &days[bad], closes[bad], "HEALTHY");
                corrected.revision = 1;
                corrected.pit_available_at_ns = known;
                corrected.ingested_at_ns = Some(known);
                world.admit(side, &corrected);
                let restored = derivation
                    .on_view(&view(side.market, side.benchmark, known), &world.bars)
                    .expect("corrected inputs");
                assert_eq!(restored.len(), 1);
                assert_eq!(restored[0].quality, Quality::Healthy);
                assert_eq!(restored[0].values, first[0].values);
                assert_eq!(restored[0].revision, 1);
                assert_eq!(restored[0].available_at_ns, known);
            }
        }
    }
}

#[test]
fn an_older_benchmark_correction_updates_the_two_hundred_day_mean() {
    for side in [&KR, &US] {
        let mut world = World::new();
        let closes = rising(200);
        let facts = world.fill(side, &closes);
        let tail = facts.last().expect("tail");
        let mut derivation = world.derivation();
        let first = derivation
            .on_view(
                &view(side.market, side.consumer, tail.ingested_at_ns),
                &world.bars,
            )
            .expect("first reading");
        let mut correction = facts[100].clone();
        correction.revision = 1;
        correction.available_at_ns = tail.ingested_at_ns + MINUTE;
        correction.ingested_at_ns = correction.available_at_ns + NS;
        let old_close = correction.values["close"];
        let new_close = Fixed::new(old_close.raw() + 20_000, old_close.scale()).expect("price");
        for field in ["open", "high", "low", "close"] {
            correction.values.insert(field.into(), new_close);
        }
        world
            .bars
            .admit(
                &CapabilityId("OHLCV.D1".into()),
                &correction,
                correction.ingested_at_ns,
            )
            .expect("older correction");
        // A primed store cannot leak a correction into an earlier decision.
        let before = derivation
            .on_view(
                &view(side.market, side.consumer, tail.ingested_at_ns + NS),
                &world.bars,
            )
            .expect("before receipt");
        assert!(before.is_empty());
        let updated = derivation
            .on_view(
                &view(side.market, side.benchmark, correction.ingested_at_ns),
                &world.bars,
            )
            .expect("corrected reading");
        assert_eq!(updated.len(), 1);
        assert_eq!(updated[0].revision, 1);
        assert_eq!(updated[0].available_at_ns, correction.available_at_ns);
        assert_ne!(
            updated[0].values[BENCHMARK_SMA200],
            first[0].values[BENCHMARK_SMA200]
        );
        assert_eq!(
            updated[0].values[BENCHMARK_SMA50],
            first[0].values[BENCHMARK_SMA50]
        );
    }
}

/// Both markets retain a corrected benchmark observation when the direction
/// and all three numbers remain the same. Only the actual 200-day window
/// contributes; a duplicate cannot cause a new decision-evidence revision.
#[test]
fn an_unchanged_benchmark_gate_retains_its_input_revision() {
    use stock_host::composition::derive::{BAR_INPUT_DIGEST, BAR_INPUT_VERSION, BAR_READ_SET_V1};
    for side in [&KR, &US] {
        let mut world = World::new();
        let closes = rising(210);
        let facts = world.fill(side, &closes);
        let tail = facts.last().unwrap();
        let mut derivation = world.derivation();
        let first = derivation
            .on_view(
                &view(side.market, side.consumer, tail.ingested_at_ns),
                &world.bars,
            )
            .unwrap();
        let known = tail.ingested_at_ns + MINUTE;
        let mut corrected = facts[100].clone();
        corrected.revision = 1;
        corrected.available_at_ns = known;
        corrected.ingested_at_ns = known;
        world
            .bars
            .admit(&CapabilityId("OHLCV.D1".into()), &corrected, known)
            .unwrap();
        let out = derivation
            .on_view(&view(side.market, side.benchmark, known), &world.bars)
            .unwrap();
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].values, first[0].values);
        assert_eq!(out[0].quality, first[0].quality);
        assert_eq!(
            out[0].codes[MARKET_DIRECTION_GATE],
            first[0].codes[MARKET_DIRECTION_GATE]
        );
        assert_eq!(out[0].available_at_ns, known);
        assert_eq!(out[0].revision, 1);
        assert_ne!(
            out[0].codes[BAR_INPUT_DIGEST],
            first[0].codes[BAR_INPUT_DIGEST]
        );
        assert_eq!(out[0].codes[BAR_INPUT_VERSION], BAR_READ_SET_V1);
        corrected.ingested_at_ns += MINUTE;
        world
            .bars
            .admit(
                &CapabilityId("OHLCV.D1".into()),
                &corrected,
                corrected.ingested_at_ns,
            )
            .unwrap();
        assert!(
            derivation
                .on_view(
                    &view(side.market, side.benchmark, corrected.ingested_at_ns),
                    &world.bars
                )
                .unwrap()
                .is_empty()
        );
        let mut outside = facts[0].clone();
        outside.revision = 1;
        outside.available_at_ns = known + 2 * MINUTE;
        outside.ingested_at_ns = outside.available_at_ns;
        world
            .bars
            .admit(
                &CapabilityId("OHLCV.D1".into()),
                &outside,
                outside.ingested_at_ns,
            )
            .unwrap();
        assert!(
            derivation
                .on_view(
                    &view(side.market, side.benchmark, outside.ingested_at_ns),
                    &world.bars
                )
                .unwrap()
                .is_empty(),
            "outside the benchmark's window"
        );
    }
}

/// Every market deriving the gate names exactly one benchmark, and an id is
/// never blank. A market that derives no gate may name one: the KR regime and
/// vol axes, the KR exit regime and the S04 grade read it — and it is still
/// context, never a consumer.
#[test]
fn a_deployment_names_exactly_the_benchmarks_its_gate_routes_need() {
    let world = World::new();
    let derivation = || Derivation::new(&world.truth, &world.bars, 0).expect("a derivation");
    let kr = (MarketId::Kr, KOSPI.to_string());
    let us = (MarketId::Us, SPY.to_string());
    for (benchmarks, reason) in [
        (vec![], "no KR benchmark"),
        (vec![kr.clone()], "no US benchmark"),
        (
            vec![
                kr.clone(),
                us.clone(),
                (MarketId::Kr, "IDX:KOSDAQ".to_string()),
            ],
            "two benchmarks",
        ),
        (
            vec![kr.clone(), (MarketId::Us, " ".to_string())],
            "a blank id",
        ),
    ] {
        assert!(
            derivation().with_benchmarks(&benchmarks).is_err(),
            "{reason} is refused"
        );
    }
    assert!(derivation().with_benchmarks(&[kr.clone(), us]).is_ok());

    // A benchmark for a market that derives no gate is held all the same.
    let kr_only = truth(&[ROUTES[0], ROUTES[1], ROUTES[2]], &[BENCHMARK_GATE]);
    let bars = BarStore::from_capabilities(&builtin())
        .with_calendar(kr_only.calendar_handle(MarketId::Kr))
        .expect("the store");
    let derivation = || Derivation::new(&kr_only, &bars, 0).expect("a derivation");
    let both = derivation()
        .with_benchmarks(&[kr.clone(), (MarketId::Us, SPY.to_string())])
        .expect("a benchmark without a gate route is context");
    assert_eq!(both.benchmark_of(MarketId::Us), Some(SPY));
    assert!(both.is_benchmark(SPY) && both.is_benchmark(KOSPI));
    assert!(derivation().with_benchmarks(&[kr]).is_ok());
}

/// The ACCUMULATE capability with no producer (the grade, the thesis, the
/// tranche schedule and the trading-day axis are derived,
/// `tests/derive_acc_inputs.rs`): a deployment that declares it derived is
/// refused rather than left waiting for a fact that can never come.
#[test]
fn the_capabilities_without_a_producer_cannot_be_declared_derived() {
    assert_eq!(
        derive_acc::DERIVED_CAPABILITIES,
        [
            BENCHMARK_GATE,
            derive_acc::HIDDEN_GEM_GRADE,
            derive_acc::TRADING_DAYS,
            derive_acc::THESIS_INVALIDATION,
            derive_acc::TRANCHE_DUE
        ]
    );
    assert_eq!(UNPRODUCED, ["PROMOTION.SWING_TO_ACCUMULATE"]);
    for capability in UNPRODUCED {
        let routes = [("kr-d1", "OHLCV.D1", KRX), ("kr-acc", capability, KRX)];
        let truth = truth(&routes, &[capability]);
        let bars = BarStore::from_capabilities(&builtin())
            .with_calendar(truth.calendar_handle(MarketId::Kr))
            .expect("the store");
        let refusal = Derivation::new(&truth, &bars, 0).expect_err(capability);
        assert!(
            refusal.to_string().contains("nothing here derives it"),
            "{capability}: {refusal}"
        );
    }
}
