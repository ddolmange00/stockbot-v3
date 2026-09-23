//! Golden: the candidate / scenario / entry scan (`composition::scan`, Shadow
//! runner S-4a) over the real common-truth path.
//!
//! Facts enter `RuntimeComposition` exactly as an adapter's would, the drained
//! views feed the `BarStore`, and the scan reads both. The package is the
//! declared-only S04 fixture (`stock-strategy/tests/fixtures/accept`): its
//! guards read `close` / `volume` (`OHLCV.M15`) and `zone_hi` / `zone_lo`
//! (`STRUCTURE.ZONES`); its data contract requires `OHLCV.D1` `H1` `W1` `M15`
//! `M30` and `STRUCTURE.ZONES`, 200 observations each, and its entry is
//! eligible for `F02_BREAKOUT_CONTINUATION`. Discovery signals, scenario
//! coordinates and the Family are injected — their producers are not part of
//! this slice.
//!
//! The context lanes (`D1`, `W1`, `H1`, `M30`, zones) are warmed by a burst of
//! 200 facts one microsecond apart: the gate counts the observations common
//! truth accepted as fresh, and a real history's early facts would arrive
//! stale. The bar store holds `M15` bars only.
//!
//! The four axes of `plan/impl/IMP-CODE-RULES.md` §11:
//!
//! * **happy path** — `WATCH → ARMED → TRIGGERED` on one bar, as two steps,
//!   with a decision prefix `ExecutionPlan` accepts, once every required
//!   capability is warm;
//! * **boundary** — 199 / 200 stored trigger bars, `close == zone_hi`, the TTL
//!   at expiry − 1 ns / expiry / expiry + 1 ns in `WATCH`, `ARMED` and
//!   `TRIGGERED`, a view before the candidate's floor;
//! * **malformed / missing** — required capabilities never observed, a stale
//!   trigger bar, zone facts without the guard keys, an undecidable
//!   invalidation, no Family / another Family, packages that cannot decide
//!   (canonical guards, calendar-bounded or capacity-less trigger bars, guards
//!   refusing to evaluate), an exhausted sequence, a view at the wrong
//!   instant, a superseded view;
//! * **restart / duplicate** — a re-delivered fact, a repeated view, the same
//!   datum at another ingest instant, a scan restored in a new process, signal
//!   and delivery order, a signal re-delivered after the close, `NO_NEW` and
//!   `RETIRED`, restore isolation.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use chrono::DateTime;
use serde_json::json;
use stock_data::feature_registry::builtin_registry;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::candidate::{CandidateId, CandidateState, CandidateTerminalReason};
use stock_domain::discovery::DiscoveryAxis;
use stock_domain::entry::EntryState;
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::family::Family;
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, Qty};
use stock_domain::quality::Quality;
use stock_domain::scenario::Horizon;
use stock_domain::time::{Clock, OrderingKey, Pit4};
use stock_execution::{AccountKey, IntentId, LotId, StrategyId, StrategyIntent};
use stock_host::composition::scan::{
    EntryIntentDraft, ScanError, ScanOutput, ScanRuntime, ScanSnapshot, ScenarioAttach,
};
use stock_host::composition::{
    Admission, BarRejected, BarStore, BootDocument, BootInputs, CalendarInput, KrCalendarInput,
    RuntimeComposition, TruthView, session_revision,
};
use stock_host::service::Time;
use stock_position::Side;
use stock_provider::orchestrator::registry::{ProviderId, ProviderRegistry};
use stock_runtime::config::{CONFIG_SCHEMA, CapabilityBinding, RuntimeConfigSnapshot, digest};
use stock_runtime::no_trade::{Counterfactual, NoTradeMemory, NoTradeReason, NoTradeRecord};
use stock_runtime::tape::StepKind;
use stock_strategy::ir::{CompileContext, FamilyGate, InvalidationGuard, RuntimeState};
use stock_strategy::lifecycle::{CandidateRegistry, DiscoverySignal, ScenarioFacts};
use stock_strategy::registry::capability::{self, CapabilityId, CapabilityRegistry};
use stock_strategy::registry::policy;
use stock_strategy::registry::store::{ActiveMember, ActiveSet};
use stock_strategy::{VerifiedPackage, compile_and_lower, load_spkg};
use stock_stream::facts::NormalizedFact;

// ── packages ────────────────────────────────────────────────────────────────

/// `include_str!` embeds the checkout's bytes, which may be CRLF.
fn lf(source: &str) -> String {
    source.replace("\r\n", "\n")
}

const S04: &str = "S04_SWING_BREAKOUT";
const ACC: &str = "ACC_HIDDEN_GEM";
/// The declared-only S04 source under another strategy id.
const TWIN: &str = "S04_TWIN";
/// The declared-only S04 source under another strategy id whose entry
/// triggers on `M30`: its guard bars are `OHLCV.M30`.
const M30_TWIN: &str = "S04_M30";

/// Compiles, lowers and re-verifies a package the way activation does.
fn verified(source: &str) -> VerifiedPackage {
    let policies = policy::builtin();
    let capabilities = capability::builtin();
    let features = builtin_registry().expect("the builtin feature registry must build");
    let ctx = CompileContext {
        policies: &policies,
        capabilities: &capabilities,
        features: &features,
        compiler_version: "0.1.0",
        engine_version: "0.1.0",
        created_at_ns: 1_758_400_000_000_000_000,
    };
    let (_, artifacts) = compile_and_lower(source, &ctx)
        .unwrap_or_else(|error| panic!("fixture must compile: {} {error}", error.code()));
    load_spkg(&artifacts.spkg_pb, &ctx).expect("the artifact proves its source")
}

fn s04_source() -> String {
    lf(include_str!(
        "../../stock-strategy/tests/fixtures/accept/S04_SWING_BREAKOUT_declared_only.toml"
    ))
}

/// The declared-only S04 source under `strategy_id`, its entry triggering on
/// `trigger_tf`.
fn variant(strategy_id: &str, trigger_tf: &str) -> VerifiedPackage {
    let source = s04_source();
    let renamed = source.replacen(
        &format!("strategy_id = \"{S04}\""),
        &format!("strategy_id = \"{strategy_id}\""),
        1,
    );
    assert_ne!(renamed, source, "the identity line is in the fixture");
    verified(&renamed.replacen(
        "trigger_tf = \"M15\"",
        &format!("trigger_tf = \"{trigger_tf}\""),
        1,
    ))
}

static S04_PACKAGE: LazyLock<VerifiedPackage> = LazyLock::new(|| verified(&s04_source()));
static TWIN_PACKAGE: LazyLock<VerifiedPackage> = LazyLock::new(|| variant(TWIN, "M15"));
static M30_PACKAGE: LazyLock<VerifiedPackage> = LazyLock::new(|| variant(M30_TWIN, "M30"));
static ACC_PACKAGE: LazyLock<VerifiedPackage> = LazyLock::new(|| {
    verified(&lf(include_str!(
        "../../stock-strategy/tests/fixtures/accept/ACC_HIDDEN_GEM_declared_only.toml"
    )))
});

fn member(package: &VerifiedPackage, runtime_state: RuntimeState) -> ActiveMember {
    ActiveMember {
        package_id: package.compiled.package_hash.clone(),
        runtime_state,
        verified: package.clone(),
    }
}

fn active(members: Vec<(&str, ActiveMember)>) -> ActiveSet {
    let mut map = BTreeMap::new();
    for (strategy_id, member) in members {
        map.insert(strategy_id.to_string(), member);
    }
    ActiveSet {
        revision: 1,
        members: map,
    }
}

fn s04_only(state: RuntimeState) -> ActiveSet {
    active(vec![(S04, member(&S04_PACKAGE, state))])
}

/// S04 with its `entry.eligible_families` replaced.
fn s04_with_families(gate: FamilyGate) -> ActiveSet {
    let mut grafted = member(&S04_PACKAGE, RuntimeState::Active);
    grafted.verified.compiled.frozen.ir.entry.eligible_families = gate;
    active(vec![(S04, grafted)])
}

/// The canonical S04 package's `[entry]` guards. The canonical package itself
/// cannot be verified — its compile refuses at stage 4 — so its guards are
/// grafted onto the declared-only package to reach the scan's isolation path.
fn canonical_s04_guards() -> (String, String, String) {
    let text = lf(include_str!(
        "../../../strategies/packages/S04_SWING_BREAKOUT/1.0.0/strategy.toml"
    ));
    let table: toml::Table = toml::from_str(&text).expect("canonical S04 parses");
    let entry = table["entry"].as_table().expect("[entry]");
    let guard = |name: &str| entry[name].as_str().expect("guard text").to_string();
    (guard("can_arm"), guard("can_trigger"), guard("invalidate"))
}

// ── common truth ────────────────────────────────────────────────────────────

const NS: i64 = 1_000_000_000;
const MICRO: i64 = 1_000;
const MINUTE: i64 = 60 * NS;
const HOUR: i64 = 60 * MINUTE;
const BAR: i64 = 15 * MINUTE;
const INSTRUMENT: &str = "KRX:005930";
const OTHER: &str = "KRX:000660";
const SCOPE: &str = "BREAKOUT_BASE";
/// The IR's `warmup_bars` for every required capability.
const WARMUP: i64 = 200;
const ZONE_HI: i64 = 105;
const ZONE_LO: i64 = 95;

/// Route, capability, provider and freshness (event clock) of every
/// capability S04 requires.
const ROUTES: [(&str, &str, &str, i64); 6] = [
    ("kr-m15", "OHLCV.M15", "KIS_WS", 30 * MINUTE),
    ("kr-m30", "OHLCV.M30", "KIS_WS", HOUR),
    ("kr-h1", "OHLCV.H1", "KIS_WS", 2 * HOUR),
    ("kr-d1", "OHLCV.D1", "KIS_WS", 36 * HOUR),
    ("kr-w1", "OHLCV.W1", "KIS_WS", 11 * 24 * HOUR),
    ("kr-zones", "STRUCTURE.ZONES", "LEVEL_MAP", 3 * HOUR),
];

fn base() -> i64 {
    DateTime::parse_from_rfc3339("2026-09-21T00:00:00Z")
        .expect("fixture instant")
        .timestamp_nanos_opt()
        .expect("in range")
}

fn time(unix_ns: i64) -> Time {
    Time {
        unix_ns,
        monotonic_ns: unix_ns - base(),
    }
}

fn provider(id: &str) -> ProviderId {
    ProviderId::new(id).expect("provider id")
}

fn document() -> BootDocument {
    let route = |id: &str, primary: &str| {
        json!({
            "capability": id, "primary": primary, "fallback": [],
            "semantic_equivalence": "EXACT", "timestamp_semantics": "exchange_event_time",
            "revision_policy": "append_revision", "unit": "KRW",
            "class": "NEW_ENTRY", "budget_priority": "REQUIRED_LIVE_TRUTH"
        })
    };
    let budget = json!({"req_per_sec": 100, "concurrent": 10, "daily_quota": 100000,
        "monthly_quota": 1000000, "monthly_cost_cap": {"raw": 0, "scale": 0},
        "cost_per_request": {"raw": 0, "scale": 0}});
    let row = json!({"auth": "KEYED", "hysteresis_n": 2, "requires_resync": true});
    let routes: Vec<serde_json::Value> = ROUTES
        .iter()
        .map(|(id, _, primary, _)| route(id, primary))
        .collect();
    let mut budgets = serde_json::Map::new();
    let mut rows = serde_json::Map::new();
    for provider in ["KIS_WS", "LEVEL_MAP"] {
        budgets.insert(provider.to_string(), budget.clone());
        rows.insert(provider.to_string(), row.clone());
    }
    let registry = json!({"route": routes, "budget": budgets});
    let profile = json!({"provider": rows});
    let calendar = CalendarInput {
        kr: KrCalendarInput {
            revision: "kr-scan-fixture-v1".into(),
            start: "2026-01-01".parse().expect("date"),
            end: "2026-12-31".parse().expect("date"),
            open_days: BTreeSet::from([
                "2026-09-21".parse().expect("date"),
                "2026-09-22".parse().expect("date"),
                "2026-09-23".parse().expect("date"),
                "2026-09-24".parse().expect("date"),
                "2026-09-25".parse().expect("date"),
            ]),
        },
        us_revision: "nyse-scan-fixture-v1".into(),
    };
    let bindings = ROUTES
        .iter()
        .map(|(route, capability, _, freshness_ns)| CapabilityBinding {
            route: (*route).into(),
            capability: (*capability).into(),
            market: MarketId::Kr,
            freshness_ns: *freshness_ns,
            freshness_clock: Clock::Event,
            conflict_tolerance: Fixed::new(0, 0).expect("scale 0"),
        })
        .collect();
    BootDocument {
        runtime: RuntimeConfigSnapshot {
            schema: CONFIG_SCHEMA.into(),
            mode: ExecutionMode::Shadow,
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

fn price(raw: i64) -> Fixed {
    Fixed::new(raw, 0).expect("scale 0")
}

fn ohlcv(open: i64, high: i64, low: i64, close: i64, volume: i64) -> BTreeMap<String, Fixed> {
    BTreeMap::from([
        ("open".into(), price(open)),
        ("high".into(), price(high)),
        ("low".into(), price(low)),
        ("close".into(), price(close)),
        ("volume".into(), price(volume)),
    ])
}

/// The end instant of M15 bar `index`.
fn bar_end(index: i64) -> i64 {
    base() + (index + 1) * BAR
}

/// M15 bar `index` as a fact: published at its close, received a second later.
fn bar_fact(index: i64, open: i64, high: i64, low: i64, close: i64, volume: i64) -> NormalizedFact {
    let end = bar_end(index);
    NormalizedFact {
        provider: provider("KIS_WS"),
        route: "kr-m15".into(),
        instrument: INSTRUMENT.into(),
        market: MarketId::Kr,
        occurred_at_ns: end,
        available_at_ns: end,
        ingested_at_ns: end + NS,
        revision: 0,
        quality: Quality::Healthy,
        values: ohlcv(open, high, low, close, volume),
    }
}

/// A quiet bar that closes at `close`.
fn flat_bar(index: i64, close: i64) -> NormalizedFact {
    bar_fact(index, close, close + 1, close - 1, close, 1_000)
}

/// A bar that closes at 106, above `ZONE_HI`, on volume.
fn breakout_bar(index: i64) -> NormalizedFact {
    bar_fact(index, 104, 107, 103, 106, 5_000)
}

/// A bar that closes at 106 on no volume: it arms and does not trigger.
fn arming_bar(index: i64) -> NormalizedFact {
    bar_fact(index, 104, 107, 103, 106, 0)
}

/// A fact of `instrument` on the zones route at `at`, carrying `values`.
fn zone_values(instrument: &str, at: i64, values: BTreeMap<String, Fixed>) -> NormalizedFact {
    NormalizedFact {
        provider: provider("LEVEL_MAP"),
        route: "kr-zones".into(),
        instrument: instrument.into(),
        market: MarketId::Kr,
        occurred_at_ns: at,
        available_at_ns: at,
        ingested_at_ns: at,
        revision: 0,
        quality: Quality::Healthy,
        values,
    }
}

/// A zone fact computed at `at`, carrying the given keys.
fn zone_fact(at: i64, zone_hi: Option<i64>, zone_lo: Option<i64>) -> NormalizedFact {
    let mut values = BTreeMap::new();
    if let Some(hi) = zone_hi {
        values.insert("zone_hi".to_string(), price(hi));
    }
    if let Some(lo) = zone_lo {
        values.insert("zone_lo".to_string(), price(lo));
    }
    zone_values(INSTRUMENT, at, values)
}

fn zones(at: i64) -> NormalizedFact {
    zone_fact(at, Some(ZONE_HI), Some(ZONE_LO))
}

/// A context lane of the burst.
#[derive(Clone, Copy)]
enum Lane {
    D1,
    W1,
    H1,
    M30,
    Zones,
}

const CONTEXT: [Lane; 5] = [Lane::D1, Lane::W1, Lane::H1, Lane::M30, Lane::Zones];

/// One burst fact of `lane` at `at`: published, and received, at `at`.
fn lane_fact(lane: Lane, at: i64) -> NormalizedFact {
    let route = match lane {
        Lane::Zones => return zones(at),
        Lane::D1 => "kr-d1",
        Lane::W1 => "kr-w1",
        Lane::H1 => "kr-h1",
        Lane::M30 => "kr-m30",
    };
    NormalizedFact {
        provider: provider("KIS_WS"),
        route: route.into(),
        instrument: INSTRUMENT.into(),
        market: MarketId::Kr,
        occurred_at_ns: at,
        available_at_ns: at,
        ingested_at_ns: at,
        revision: 0,
        quality: Quality::Healthy,
        values: ohlcv(100, 101, 99, 100, 1_000),
    }
}

fn pit(at: i64) -> Pit4 {
    Pit4::new(at, at, at, at).expect("pit4")
}

/// This store holds `M15` bars only: `D1` / `W1` bars have calendar
/// boundaries and `H1` / `M30` no stated capacity. Any other refusal fails
/// the test.
fn observe_bars(bars: &mut BarStore, view: &TruthView) {
    for (capability, outcome) in bars.observe(view) {
        match outcome {
            Ok(_)
            | Err(BarRejected::CalendarBoundedTimeframe(Timeframe::D1 | Timeframe::W1))
            | Err(BarRejected::CapacityUnset(Timeframe::H1 | Timeframe::M30)) => {}
            Err(error) => panic!("{capability}: {error}"),
        }
    }
}

type Journal = Vec<(Vec<NormalizedFact>, i64)>;

/// One process: common truth, the bar store and the scan, the scan's engine
/// delivery sequence, and the input journal a restarted process replays.
struct World {
    truth: RuntimeComposition,
    bars: BarStore,
    scan: ScanRuntime,
    seq: u64,
    journal: Journal,
}

impl World {
    fn new(active: &ActiveSet) -> World {
        let bytes = serde_json::to_vec(&document()).expect("boot bytes");
        let boot = BootInputs::load(&bytes, &digest(&bytes)).expect("boot inputs");
        World {
            truth: RuntimeComposition::new(boot, time(base())).expect("composition"),
            bars: BarStore::from_capabilities(&capability::builtin())
                .with_capacity(Timeframe::M15, 256)
                .expect("M15 capacity"),
            scan: ScanRuntime::new(active, &capability::builtin()).expect("scan"),
            seq: 0,
            journal: Vec::new(),
        }
    }

    /// Admits `facts` at `now` and returns the drained views, each with the
    /// decision clocks the scan is called with — the last fact's, decided at
    /// `now`; the bar store has observed every view by then.
    fn ingest_at(&mut self, facts: Vec<NormalizedFact>, now: i64) -> Vec<(TruthView, Pit4)> {
        let last = facts.last().expect("a fact");
        let at = Pit4::new(
            last.occurred_at_ns,
            last.available_at_ns,
            last.ingested_at_ns,
            now,
        )
        .expect("decision clocks");
        self.journal.push((facts.clone(), now));
        for fact in facts {
            assert!(matches!(
                self.truth.enqueue(fact, time(now)).expect("admitted"),
                Admission::Queued
            ));
        }
        let views = self.truth.drain(time(now)).expect("drained");
        for view in &views {
            observe_bars(&mut self.bars, view);
        }
        views.into_iter().map(|view| (view, at)).collect()
    }

    /// Admits one fact at its ingest instant.
    fn ingest(&mut self, fact: NormalizedFact) -> Vec<(TruthView, Pit4)> {
        let now = fact.ingested_at_ns;
        self.ingest_at(vec![fact], now)
    }

    fn scan_all(&mut self, views: Vec<(TruthView, Pit4)>) -> Vec<ScanOutput> {
        let mut outputs = Vec::new();
        for (view, at) in views {
            outputs.extend(
                self.scan
                    .on_view(&view, &self.bars, &mut self.seq, at)
                    .expect("scanned"),
            );
        }
        outputs
    }

    /// Ingests one fact and scans every view it produced.
    fn deliver(&mut self, fact: NormalizedFact) -> Vec<ScanOutput> {
        let views = self.ingest(fact);
        self.scan_all(views)
    }

    /// Rebuilds common truth and the bar store from another process's journal,
    /// deciding nothing.
    fn replay(&mut self, journal: &Journal) {
        for (facts, now) in journal {
            self.ingest_at(facts.clone(), *now);
        }
    }

    /// Delivers bars `0..=stored`, all closing at 100, and leaves exactly
    /// `stored` of them in the bar store: bar 0 arrives while its provider is
    /// not yet proven (fault-profile hysteresis 2), so no view serves it —
    /// common truth still counts it as an observation.
    fn warm(&mut self, stored: i64) {
        for index in 0..=stored {
            assert!(self.deliver(flat_bar(index, 100)).is_empty());
        }
        let depth = |count: i64| usize::try_from(count).expect("small");
        assert!(
            self.bars
                .bars(INSTRUMENT, Timeframe::M15, depth(stored))
                .is_ok()
        );
        assert!(
            self.bars
                .bars(INSTRUMENT, Timeframe::M15, depth(stored + 1))
                .is_err()
        );
    }

    /// Delivers `WARMUP` facts of each lane in `lanes`, interleaved, one
    /// microsecond apart from `from`, and returns what the scan said.
    fn warm_lanes(&mut self, lanes: &[Lane], from: i64) -> Vec<ScanOutput> {
        let mut outputs = Vec::new();
        let mut at = from;
        for _ in 0..WARMUP {
            for lane in lanes {
                outputs.extend(self.deliver(lane_fact(*lane, at)));
                at += MICRO;
            }
        }
        outputs
    }

    fn family(&mut self, family: Family, at: i64) {
        self.scan
            .on_family(
                &InstrumentId::new(INSTRUMENT).expect("instrument"),
                family,
                pit(at),
            )
            .expect("family");
    }

    fn open_candidates(&self) -> Vec<CandidateId> {
        self.scan
            .candidates()
            .open_for_instrument(INSTRUMENT)
            .into_iter()
            .map(|record| record.id().clone())
            .collect()
    }

    fn signal_on(
        &mut self,
        strategy_id: &str,
        instrument: &str,
        scope: &str,
        horizon: Horizon,
        at: i64,
    ) -> Vec<ScanOutput> {
        let signal = DiscoverySignal::new(
            InstrumentId::new(instrument).expect("instrument"),
            scope,
            horizon,
            pit(at),
        )
        .expect("signal");
        self.scan.on_signal(signal, strategy_id).expect("signal")
    }

    fn signal(&mut self, strategy_id: &str, horizon: Horizon, at: i64) -> Vec<ScanOutput> {
        self.signal_on(strategy_id, INSTRUMENT, SCOPE, horizon, at)
    }

    fn entry(&self, id: &CandidateId) -> Option<EntryState> {
        self.scan.candidates().get(id).expect("record").entry()
    }

    fn why_not(&self, id: &CandidateId) -> Option<String> {
        self.scan
            .candidates()
            .get(id)
            .expect("record")
            .last_why_not()
            .map(str::to_string)
    }
}

fn s04_facts(expiry_at_ns: i64) -> ScenarioFacts {
    ScenarioFacts {
        scenario_id: "SCN-1".to_string(),
        entry_price: price(106),
        stop_price: Some(price(95)),
        target_price: Some(price(120)),
        expiry_at_ns,
    }
}

/// A world with `stored` M15 bars in its store (the last delivered bar is
/// index `stored`), every context lane warm from `last bar end + 1 min`, the
/// Family (if any) known from then, and one S04 candidate discovered at
/// `+ 2 min`, observed and made scenario-ready at `+ 3 min` with scenario
/// expiry `expiry(that instant)`. Returns the world, the candidate and that
/// instant.
fn ready_world_with(
    active_set: &ActiveSet,
    stored: i64,
    expiry: impl FnOnce(i64) -> i64,
    family: Option<Family>,
) -> (World, CandidateId, i64) {
    let mut world = World::new(active_set);
    world.warm(stored);
    let last = bar_end(stored);
    assert!(world.warm_lanes(&CONTEXT, last + MINUTE).is_empty());
    if let Some(family) = family {
        world.family(family, last + MINUTE);
    }
    assert!(
        world
            .signal(S04, Horizon::Days, last + 2 * MINUTE)
            .is_empty()
    );
    let candidates = world.open_candidates();
    assert_eq!(candidates.len(), 1);
    let id = candidates[0].clone();
    // The first view after discovery observes the candidate.
    let ready_at = last + 3 * MINUTE;
    assert!(world.deliver(zones(ready_at)).is_empty());
    assert_eq!(
        world.scan.candidates().get(&id).expect("record").state(),
        CandidateState::Observing
    );
    let attached = world
        .scan
        .on_scenario_facts(&id, s04_facts(expiry(ready_at)), pit(ready_at))
        .expect("scenario ready");
    assert!(matches!(
        attached,
        ScenarioAttach::Attached(ref transition) if transition.to == CandidateState::ScenarioReady
    ));
    (world, id, ready_at)
}

/// [`ready_world_with`] with the S04 Family, `F02_BREAKOUT_CONTINUATION`.
fn ready_world(
    active_set: &ActiveSet,
    stored: i64,
    expiry: impl FnOnce(i64) -> i64,
) -> (World, CandidateId, i64) {
    ready_world_with(
        active_set,
        stored,
        expiry,
        Some(Family::F02BreakoutContinuation),
    )
}

fn far(ready_at: i64) -> i64 {
    ready_at + 5 * 24 * HOUR
}

fn no_trade(output: &ScanOutput) -> &NoTradeRecord {
    match output {
        ScanOutput::NoTrade(row) => row,
        other => panic!("expected a no-trade row, got {other:?}"),
    }
}

fn entry_intent(output: &ScanOutput) -> &EntryIntentDraft {
    match output {
        ScanOutput::EntryIntent(draft) => draft,
        other => panic!("expected an entry intent, got {other:?}"),
    }
}

/// The routes of a read set's fact ids, in order.
fn read_routes(evidence_refs: &[String]) -> Vec<&str> {
    evidence_refs[1..]
        .iter()
        .map(|reference| reference.split(':').nth(1).expect("route"))
        .collect()
}

const READ_ROUTES: [&str; 6] = ["kr-d1", "kr-h1", "kr-m15", "kr-m30", "kr-w1", "kr-zones"];

fn ordering_key(seq: u64) -> OrderingKey {
    OrderingKey {
        engine_delivery_seq: seq,
        priority_class: 0,
        source_seq: seq,
        stable_id: format!("int-{seq}"),
    }
}

// ── happy path and boundaries ───────────────────────────────────────────────

/// 199 stored bars → `DATA_NOT_READY`; the 200th closing at `zone_hi` →
/// `ENTRY_NOT_TRIGGERED`; a breakout bar → `ARM` and, stepped again,
/// `TRIGGER`, with a prefix capital and execution accept.
#[test]
fn a_breakout_arms_and_triggers_on_one_bar_with_a_decision_prefix_execution_accepts() {
    let (mut world, id, ready_at) = ready_world(&s04_only(RuntimeState::Active), WARMUP - 1, far);
    let mut memory = NoTradeMemory::new();

    // 200 bars delivered, 199 stored: the gate counts 200 observations, the
    // trigger lane is one bar short of the requirement's window.
    let short = world.deliver(zones(ready_at + MINUTE));
    assert_eq!(short.len(), 1);
    let row = no_trade(&short[0]);
    assert_eq!(row.reasons(), [NoTradeReason::DataNotReady]);
    assert_eq!(row.counterfactual(), Counterfactual::Policy);
    assert_eq!(row.data_quality(), Quality::Missing);
    assert_eq!(
        row.missing_condition(),
        Some("undecidable inputs: close=MISSING, volume=MISSING")
    );
    assert_eq!(row.candidate_id(), &id);
    assert_eq!(row.decided_at_ns(), ready_at + MINUTE);
    // The read set: one fact per declared capability the view carries (the
    // optional `SECTOR_RS.MAP` is unbound), in capability order.
    assert!(row.evidence_refs()[0].starts_with("read_set:"));
    assert_eq!(read_routes(row.evidence_refs()), READ_ROUTES);
    memory.record(row.clone()).expect("recorded");
    // The same reason on the next view writes nothing.
    assert!(world.deliver(zones(ready_at + 2 * MINUTE)).is_empty());

    // The 200th bar closes exactly at zone_hi: `close > zone_hi` is false.
    let at_zone = world.deliver(flat_bar(WARMUP, ZONE_HI));
    assert_eq!(at_zone.len(), 1);
    let row = no_trade(&at_zone[0]);
    assert_eq!(row.reasons(), [NoTradeReason::EntryNotTriggered]);
    assert_eq!(row.data_quality(), Quality::Healthy);
    assert_eq!(
        row.missing_condition(),
        Some("entry.can_arm: close > zone_hi")
    );
    assert_eq!(world.entry(&id), Some(EntryState::Watch));
    memory.record(row.clone()).expect("recorded");

    // The breakout: armed and triggered on the same bar, two steps.
    let seq_before = world.seq;
    let revision_before = world.scan.candidates().get(&id).expect("record").revision();
    let breakout = world.ingest(breakout_bar(WARMUP + 1));
    assert_eq!(breakout.len(), 1);
    let (view, at) = &breakout[0];
    assert!(
        !view
            .capabilities
            .contains_key(&CapabilityId("SECTOR_RS.MAP".into())),
        "the optional capability is absent and blocks nothing"
    );
    let outputs = world
        .scan
        .on_view(view, &world.bars, &mut world.seq, *at)
        .expect("scanned");
    assert_eq!(outputs.len(), 1);
    let draft = entry_intent(&outputs[0]);
    assert_eq!(world.entry(&id), Some(EntryState::Triggered));
    assert_eq!(world.seq, seq_before + 3);
    assert_eq!(world.scan.issued_seq(), world.seq);
    // Two recorded entry moves, WATCH → ARMED and ARMED → TRIGGERED: one
    // revision each, both at the bar's instant.
    let record = world.scan.candidates().get(&id).expect("record");
    assert_eq!(record.revision(), revision_before + 2);
    assert_eq!(record.last_step_at_ns(), Some(at.decision_at_ns()));

    // The decision prefix: facts → candidate → scenario → entry, nothing else.
    let decision = &draft.decision;
    let routes: Vec<&str> = decision
        .market_fact_ids()
        .iter()
        .map(|fact| fact.as_str().split(':').nth(1).expect("route"))
        .collect();
    assert_eq!(routes, READ_ROUTES);
    assert!(decision.market_fact_ids()[2].as_str().starts_with(&format!(
        "fact:kr-m15:{INSTRUMENT}:{}:0:",
        bar_end(WARMUP + 1)
    )));
    let entry_decision_id = format!("entry:{}@{}", id, at.decision_at_ns());
    let links = [
        (StepKind::CandidateTransition, id.as_str().to_string(), 4),
        (StepKind::ScenarioRevision, "SCN-1@1".to_string(), 2),
        (StepKind::EntryPmIntent, entry_decision_id.clone(), 2),
    ];
    let mut previous: Option<OrderingKey> = None;
    let mut fingerprints = BTreeSet::new();
    for (offset, (kind, link_id, class)) in links.into_iter().enumerate() {
        let item = decision.item(kind).expect("present link");
        assert_eq!(item.id(), link_id);
        let ordering = item.ordering();
        assert_eq!(ordering.engine_delivery_seq, seq_before + 1 + offset as u64);
        assert_eq!(ordering.priority_class, class);
        assert_eq!(ordering.source_seq, view.delivery_seq);
        assert_eq!(ordering.stable_id, link_id);
        if let Some(previous) = &previous {
            assert!(ordering > previous, "{kind} sorts after the link before it");
        }
        previous = Some(ordering.clone());
        assert_eq!(item.semantic_fingerprint().len(), 64);
        fingerprints.insert(item.semantic_fingerprint().to_string());
    }
    assert_eq!(fingerprints.len(), 1, "one decision, one fingerprint");
    // `ExecutionPlan`'s prefix precondition (`execution.rs`): an entry link,
    // no capital link, no order link. Its own `order()` runs on this shape in
    // `composition::scan`'s unit test.
    for later in [
        StepKind::CapitalDecision,
        StepKind::OrderIntent,
        StepKind::Fill,
        StepKind::PositionMutation,
        StepKind::Outcome,
    ] {
        assert!(decision.item(later).is_none(), "{later}");
    }

    // The pin: the no-trade rule and the netting owner rule both hold.
    let pin = &draft.pin;
    assert_eq!(pin.strategy_package_id(), S04);
    assert_eq!(pin.package_hash(), S04_PACKAGE.compiled.package_hash);
    assert_eq!(pin.package_version(), "1.0.0");
    assert_eq!(pin.scenario_id(), "SCN-1");
    assert_eq!(pin.originating_scenario_revision(), 1);
    assert_eq!(pin.position_policy_version(), "1.0.0");
    assert_eq!(pin.entry_decision_id(), entry_decision_id);
    assert_eq!(pin.management_owner_strategy(), S04);
    assert_eq!(draft.candidate_id, id);
    assert_eq!(draft.scenario.scenario_id(), "SCN-1");
    StrategyIntent::new(
        IntentId::new("int-1").expect("intent id"),
        StrategyId::new(S04).expect("strategy id"),
        pin.clone(),
        Some(LotId::new("lot-1").expect("lot id")),
        AccountKey::new("KR-ACCT-1", MarketId::Kr).expect("account"),
        InstrumentId::new(INSTRUMENT).expect("instrument"),
        Side::Buy,
        Qty::new(10, 0).expect("qty"),
        None,
        ordering_key(1),
    )
    .expect("the pin's owner is the strategy");

    // TRIGGERED belongs to capital and execution: later bars change nothing.
    assert!(world.deliver(breakout_bar(WARMUP + 2)).is_empty());
    assert_eq!(world.entry(&id), Some(EntryState::Triggered));

    // No-trade memory: a replayed record is the same fact.
    let before = memory.len();
    for output in short.iter().chain(&at_zone) {
        memory.record(no_trade(output).clone()).expect("idempotent");
    }
    assert_eq!(memory.len(), before);
}

/// Every required capability gates the decision, not only the ones the
/// guards read: with the trigger bars and the zones warm but `D1`, `H1`, `W1`
/// and `M30` never observed, a breakout decides nothing — `DATA_NOT_READY`
/// naming what blocked, no step taken. Warming the four lanes makes the same
/// breakout trigger on the view that completes the last one, and not before.
#[test]
fn every_required_capability_gates_the_decision() {
    let mut world = World::new(&s04_only(RuntimeState::Active));
    world.warm(WARMUP);
    let last = bar_end(WARMUP);
    assert!(world.warm_lanes(&[Lane::Zones], last + MINUTE).is_empty());
    world.family(Family::F02BreakoutContinuation, last + MINUTE);
    assert!(
        world
            .signal(S04, Horizon::Days, last + 2 * MINUTE)
            .is_empty()
    );
    let id = world.open_candidates()[0].clone();
    let ready_at = last + 3 * MINUTE;
    assert!(world.deliver(zones(ready_at)).is_empty());
    world
        .scan
        .on_scenario_facts(&id, s04_facts(far(ready_at)), pit(ready_at))
        .expect("scenario ready");

    let outputs = world.deliver(breakout_bar(WARMUP + 1));
    assert_eq!(outputs.len(), 1);
    let row = no_trade(&outputs[0]);
    assert_eq!(row.reasons(), [NoTradeReason::DataNotReady]);
    assert_eq!(row.data_quality(), Quality::Missing);
    assert_eq!(
        row.missing_condition(),
        Some(
            "blocked required capabilities: OHLCV.D1=MISSING, OHLCV.H1=MISSING, \
             OHLCV.W1=MISSING, OHLCV.M30=MISSING"
        )
    );
    // Only what the view carries is read.
    assert_eq!(read_routes(row.evidence_refs()), ["kr-m15", "kr-zones"]);
    let record = world.scan.candidates().get(&id).expect("record");
    assert_eq!(record.entry(), Some(EntryState::Watch));
    assert_eq!(record.last_step_at_ns(), None, "no step was taken");

    // The same breakout bar stays the latest while the four lanes warm.
    let from = bar_end(WARMUP + 1) + MINUTE;
    let outputs = world.warm_lanes(&[Lane::D1, Lane::W1, Lane::H1, Lane::M30], from);
    assert_eq!(outputs.len(), 1, "{outputs:?}");
    let draft = entry_intent(&outputs[0]);
    let completing = from + (4 * WARMUP - 1) * MICRO;
    assert_eq!(
        draft.pin.entry_decision_id(),
        format!("entry:{id}@{completing}")
    );
    assert_eq!(world.entry(&id), Some(EntryState::Triggered));
}

/// The TTL closes an open candidate at its expiry in every entry state the
/// scan holds — `WATCH`, `ARMED` and an unfilled `TRIGGERED`: one ns before
/// nothing closes; at it and one ns after, one `EXPIRED` row and the close,
/// both carrying what the view gave.
#[test]
fn the_ttl_closes_the_candidate_at_its_expiry_in_every_open_entry_state() {
    let bar = WARMUP + 1;
    let decide_at = bar_end(bar) + MINUTE;
    let cases = [
        (EntryState::Watch, flat_bar(bar, 100)),
        (EntryState::Armed, arming_bar(bar)),
        (EntryState::Triggered, breakout_bar(bar)),
    ];
    for (state, fact) in cases {
        for (offset, expired) in [(1, false), (0, true), (-1, true)] {
            let case = format!("{state} offset {offset}");
            let (mut world, id, _) = ready_world(&s04_only(RuntimeState::Active), WARMUP, |_| {
                decide_at + offset
            });
            assert!(!world.deliver(fact.clone()).is_empty(), "{case}");
            assert_eq!(world.entry(&id), Some(state), "{case}");
            let outputs = world.deliver(zones(decide_at));
            if !expired {
                // WATCH and ARMED wait on the reason already written;
                // TRIGGERED is not the scan's to step.
                assert!(outputs.is_empty(), "{case}: {outputs:?}");
                assert!(
                    world.scan.candidates().get(&id).expect("record").is_open(),
                    "{case}"
                );
                continue;
            }
            assert_eq!(outputs.len(), 2, "{case}");
            let row = no_trade(&outputs[0]);
            assert_eq!(row.reasons(), [NoTradeReason::Expired], "{case}");
            assert_eq!(
                row.missing_condition(),
                Some(
                    format!(
                        "scenario.coordinates.expiry: queue_ttl_5_trading_days at {}",
                        decide_at + offset
                    )
                    .as_str()
                ),
                "{case}"
            );
            assert_eq!(row.data_quality(), Quality::Healthy, "{case}");
            assert!(row.evidence_refs()[0].starts_with("read_set:"), "{case}");
            assert_eq!(
                outputs[1],
                ScanOutput::CandidateClosed {
                    id: id.clone(),
                    why: CandidateTerminalReason::HorizonExpired,
                    evidence_refs: row.evidence_refs().to_vec(),
                },
                "{case}"
            );
            let record = world.scan.candidates().get(&id).expect("record");
            assert_eq!(
                record.terminal(),
                Some((CandidateTerminalReason::HorizonExpired, decide_at)),
                "{case}"
            );
            // Closed: nothing more for it.
            assert!(world.deliver(breakout_bar(bar + 1)).is_empty(), "{case}");
        }
    }
}

/// Without a view, the timer expires every open candidate whose TTL has
/// passed — across instruments, in candidate-id order, `TRIGGERED` included —
/// with the scenario as its evidence; it refuses a sequence below the one
/// issued and issues none itself.
#[test]
fn the_timer_expires_candidates_without_a_view() {
    let expiry_of = |ready_at: i64| ready_at + 20 * MINUTE;
    let (mut world, id, ready_at) = ready_world(&s04_only(RuntimeState::Active), WARMUP, expiry_of);
    let expiry = expiry_of(ready_at);
    // A second instrument's candidate, observed on its own view.
    assert!(
        world
            .signal_on(S04, OTHER, SCOPE, Horizon::Days, ready_at)
            .is_empty()
    );
    let other_zones = |at| {
        zone_values(
            OTHER,
            at,
            BTreeMap::from([("zone_hi".to_string(), price(ZONE_HI))]),
        )
    };
    assert!(world.deliver(other_zones(ready_at + MINUTE)).is_empty());
    let other = world
        .scan
        .candidates()
        .open_for_instrument(OTHER)
        .first()
        .map(|record| record.id().clone())
        .expect("the other candidate");
    world
        .scan
        .on_scenario_facts(
            &other,
            ScenarioFacts {
                scenario_id: "SCN-2".to_string(),
                ..s04_facts(expiry)
            },
            pit(ready_at + MINUTE),
        )
        .expect("scenario ready");
    // The first one triggers: capital has not taken it by the expiry.
    assert!(matches!(
        world.deliver(breakout_bar(WARMUP + 1)).as_slice(),
        [ScanOutput::EntryIntent(_)]
    ));
    assert_eq!(world.seq, 3);

    assert!(
        world
            .scan
            .on_timer(pit(expiry - 1), world.seq)
            .expect("timer")
            .is_empty()
    );
    assert_eq!(
        world
            .scan
            .on_timer(pit(expiry), world.seq - 1)
            .unwrap_err()
            .code(),
        "SEQ_REGRESSION"
    );
    let outputs = world.scan.on_timer(pit(expiry), world.seq).expect("timer");
    assert_eq!(outputs.len(), 4);
    // `KRX:000660` sorts before `KRX:005930`.
    for (pair, (candidate, scenario)) in outputs.chunks(2).zip([(&other, "SCN-2"), (&id, "SCN-1")])
    {
        let row = no_trade(&pair[0]);
        assert_eq!(row.candidate_id(), candidate);
        assert_eq!(row.reasons(), [NoTradeReason::Expired]);
        assert_eq!(row.data_quality(), Quality::Missing);
        assert_eq!(
            row.evidence_refs(),
            [format!("timer:{expiry}"), format!("scenario:{scenario}@1")]
        );
        assert_eq!(
            pair[1],
            ScanOutput::CandidateClosed {
                id: candidate.clone(),
                why: CandidateTerminalReason::HorizonExpired,
                evidence_refs: row.evidence_refs().to_vec(),
            }
        );
    }
    assert_eq!(world.seq, 3, "the timer issues no ordering key");
    assert!(world.open_candidates().is_empty());
    assert!(
        world
            .scan
            .on_timer(pit(expiry + 1), world.seq)
            .expect("timer")
            .is_empty(),
        "nothing is left to expire"
    );
}

/// A caller closes a candidate for a reason it owns; the close carries no
/// scan evidence. The same signal delivered again is the old hit
/// (`SIGNAL_PREDATES_CLOSE`); a later one is a new epoch.
#[test]
fn a_caller_closes_a_candidate_and_the_old_signal_does_not_reopen_it() {
    let (mut world, id, ready_at) = ready_world(&s04_only(RuntimeState::Active), WARMUP, far);
    let closed_at = ready_at + MINUTE;
    assert_eq!(
        world
            .scan
            .close_candidate(&id, CandidateTerminalReason::Superseded, pit(closed_at))
            .expect("closed"),
        ScanOutput::CandidateClosed {
            id: id.clone(),
            why: CandidateTerminalReason::Superseded,
            evidence_refs: Vec::new(),
        }
    );
    assert_eq!(
        world
            .scan
            .close_candidate(&id, CandidateTerminalReason::Superseded, pit(closed_at))
            .unwrap_err()
            .code(),
        "CANDIDATE_CLOSED"
    );
    assert!(world.deliver(breakout_bar(WARMUP + 1)).is_empty());

    // The discovery hit delivered again, and one at the close instant.
    for at in [bar_end(WARMUP) + 2 * MINUTE, closed_at] {
        let signal = DiscoverySignal::new(
            InstrumentId::new(INSTRUMENT).expect("instrument"),
            SCOPE,
            Horizon::Days,
            pit(at),
        )
        .expect("signal");
        assert_eq!(
            world.scan.on_signal(signal, S04).unwrap_err().code(),
            "SIGNAL_PREDATES_CLOSE"
        );
    }
    assert!(world.signal(S04, Horizon::Days, closed_at + 1).is_empty());
    let open = world.open_candidates();
    assert_eq!(open.len(), 1);
    assert_eq!(open[0].discovery_epoch(), 2);
}

// ── malformed and missing ───────────────────────────────────────────────────

/// A trigger bar older than the package's `max_staleness_ms` (22.5 min for
/// `OHLCV.M15`) blocks the decision although the binding's own 30-minute
/// freshness still calls it `HEALTHY`.
#[test]
fn a_stale_trigger_bar_blocks_the_decision() {
    let (mut world, id, _) = ready_world(&s04_only(RuntimeState::Active), WARMUP, far);
    let stale_at = bar_end(WARMUP) + 25 * MINUTE;
    let ingested = world.ingest(zones(stale_at));
    let (view, at) = &ingested[0];
    assert_eq!(
        view.capabilities[&CapabilityId("OHLCV.M15".into())].quality,
        Quality::Healthy,
        "the binding still calls the lane fresh"
    );
    let outputs = world
        .scan
        .on_view(view, &world.bars, &mut world.seq, *at)
        .expect("scanned");
    assert_eq!(outputs.len(), 1);
    let row = no_trade(&outputs[0]);
    assert_eq!(row.reasons(), [NoTradeReason::DataNotReady]);
    assert_eq!(row.data_quality(), Quality::Stale);
    assert_eq!(
        row.missing_condition(),
        Some("blocked required capabilities: OHLCV.M15=STALE")
    );
    assert_eq!(world.entry(&id), Some(EntryState::Watch));
}

/// A zone fact that carries neither guard key leaves both zone slots without
/// a value: `MISSING`, never `HEALTHY`, although the capability is healthy;
/// the breakout after it decides nothing.
#[test]
fn zone_facts_without_the_guard_keys_are_data_not_ready_and_never_healthy() {
    let (mut world, id, ready_at) = ready_world(&s04_only(RuntimeState::Active), WARMUP, far);
    let level = zone_values(
        INSTRUMENT,
        ready_at + MINUTE,
        BTreeMap::from([("level".to_string(), price(ZONE_HI))]),
    );
    let outputs = world.deliver(level);
    assert_eq!(outputs.len(), 1);
    let row = no_trade(&outputs[0]);
    assert_eq!(row.reasons(), [NoTradeReason::DataNotReady]);
    assert_eq!(row.data_quality(), Quality::Missing);
    assert_eq!(
        row.missing_condition(),
        Some("undecidable inputs: zone_hi=MISSING, zone_lo=MISSING")
    );
    assert!(world.deliver(breakout_bar(WARMUP + 1)).is_empty());
    assert_eq!(world.entry(&id), Some(EntryState::Watch));
}

/// A zone fact without `zone_lo` leaves the invalidation guard undecidable:
/// a breakout bar that would trigger decides nothing.
#[test]
fn an_undecidable_invalidation_holds_a_triggering_bar() {
    let (mut world, id, ready_at) = ready_world(&s04_only(RuntimeState::Active), WARMUP, far);
    let outputs = world.deliver(zone_fact(ready_at + MINUTE, Some(ZONE_HI), None));
    assert_eq!(outputs.len(), 1);
    let row = no_trade(&outputs[0]);
    assert_eq!(row.reasons(), [NoTradeReason::DataNotReady]);
    assert_eq!(row.data_quality(), Quality::Missing);
    assert_eq!(
        row.missing_condition(),
        Some("undecidable inputs: zone_lo=MISSING")
    );
    assert!(
        world.deliver(breakout_bar(WARMUP + 1)).is_empty(),
        "no entry intent"
    );
    assert_eq!(world.entry(&id), Some(EntryState::Watch));
}

/// An invalidation closes the candidate with no row — §15 has no code for
/// it — and the close names what the decision read.
#[test]
fn an_invalidation_closes_the_candidate_with_what_it_read() {
    let (mut world, id, _) = ready_world(&s04_only(RuntimeState::Active), WARMUP, far);
    let outputs = world.deliver(flat_bar(WARMUP + 1, 90));
    let [
        ScanOutput::CandidateClosed {
            id: closed,
            why,
            evidence_refs,
        },
    ] = outputs.as_slice()
    else {
        panic!("one close, got {outputs:?}");
    };
    assert_eq!(closed, &id);
    assert_eq!(*why, CandidateTerminalReason::ThesisInvalidated);
    assert!(evidence_refs[0].starts_with("read_set:"));
    assert_eq!(read_routes(evidence_refs), READ_ROUTES);
    assert!(evidence_refs[3].starts_with(&format!(
        "fact:kr-m15:{INSTRUMENT}:{}:0:",
        bar_end(WARMUP + 1)
    )));
    assert_eq!(
        world.scan.candidates().get(&id).expect("record").terminal(),
        Some((
            CandidateTerminalReason::ThesisInvalidated,
            bar_end(WARMUP + 1) + NS
        ))
    );
}

/// `entry.eligible_families` gates arming and triggering only: undeclared,
/// nothing is checked; declared, no Family is `UNRESOLVED` — a data wait
/// unless the list names it — and another Family is `FAMILY_MISMATCH`. A
/// Family injected for a later instant is not yet known.
#[test]
fn the_family_gate_holds_arming_and_triggering() {
    let f02 = || FamilyGate::Allow(vec![Family::F02BreakoutContinuation]);

    // Undeclared: no Family needed.
    let (mut world, id, _) = ready_world_with(
        &s04_with_families(FamilyGate::NotDeclared),
        WARMUP,
        far,
        None,
    );
    assert!(matches!(
        world.deliver(breakout_bar(WARMUP + 1)).as_slice(),
        [ScanOutput::EntryIntent(_)]
    ));
    assert_eq!(world.entry(&id), Some(EntryState::Triggered));

    // Declared, no Family: a quiet bar is decided as usual, a breakout waits.
    let (mut world, id, _) = ready_world_with(&s04_with_families(f02()), WARMUP, far, None);
    let quiet = world.deliver(flat_bar(WARMUP + 1, 100));
    assert_eq!(
        no_trade(&quiet[0]).reasons(),
        [NoTradeReason::EntryNotTriggered]
    );
    let outputs = world.deliver(breakout_bar(WARMUP + 2));
    assert_eq!(outputs.len(), 1);
    let row = no_trade(&outputs[0]);
    assert_eq!(row.reasons(), [NoTradeReason::DataNotReady]);
    assert_eq!(row.data_quality(), Quality::Missing);
    assert_eq!(row.missing_condition(), Some("family=UNRESOLVED"));
    let record = world.scan.candidates().get(&id).expect("record");
    assert_eq!(record.entry(), Some(EntryState::Watch));
    assert_eq!(record.last_step_at_ns(), Some(bar_end(WARMUP + 1) + NS));
    // A Family for a later instant is not known yet.
    let known_from = bar_end(WARMUP + 3);
    world.family(Family::F02BreakoutContinuation, known_from);
    assert!(world.deliver(zones(known_from - MINUTE)).is_empty());
    assert_eq!(world.entry(&id), Some(EntryState::Watch));
    // Known from its instant on.
    assert!(matches!(
        world.deliver(breakout_bar(WARMUP + 3)).as_slice(),
        [ScanOutput::EntryIntent(_)]
    ));

    // Declared with UNRESOLVED: no Family passes.
    let (mut world, _, _) = ready_world_with(
        &s04_with_families(FamilyGate::Allow(vec![
            Family::F02BreakoutContinuation,
            Family::Unresolved,
        ])),
        WARMUP,
        far,
        None,
    );
    assert!(matches!(
        world.deliver(breakout_bar(WARMUP + 1)).as_slice(),
        [ScanOutput::EntryIntent(_)]
    ));

    // Declared, another Family.
    let (mut world, id, _) = ready_world_with(
        &s04_with_families(f02()),
        WARMUP,
        far,
        Some(Family::F05StructuralBreakdown),
    );
    let outputs = world.deliver(breakout_bar(WARMUP + 1));
    assert_eq!(outputs.len(), 1);
    let row = no_trade(&outputs[0]);
    assert_eq!(row.reasons(), [NoTradeReason::FamilyMismatch]);
    assert_eq!(row.data_quality(), Quality::Healthy);
    assert_eq!(
        row.missing_condition(),
        Some(
            "family=F05_STRUCTURAL_BREAKDOWN not in eligible_families [F02_BREAKOUT_CONTINUATION]"
        )
    );
    assert_eq!(world.entry(&id), Some(EntryState::Watch));

    // The classifier's hook keeps the latest Family per instrument.
    let instrument = InstrumentId::new(INSTRUMENT).expect("instrument");
    let set_at = bar_end(WARMUP) + MINUTE;
    for (family, at, expected) in [
        (Family::F05StructuralBreakdown, set_at, None),
        (
            Family::F02BreakoutContinuation,
            set_at,
            Some("FAMILY_REGRESSION"),
        ),
        (
            Family::F02BreakoutContinuation,
            set_at - 1,
            Some("FAMILY_REGRESSION"),
        ),
        (Family::F02BreakoutContinuation, set_at + 1, None),
    ] {
        let result = world.scan.on_family(&instrument, family, pit(at));
        assert_eq!(result.map_err(|error| error.code()).err(), expected);
    }
}

/// Members that cannot decide are isolated when the scan loads: the
/// canonical S04 guards read inputs no producer serves, ACC's trigger bars
/// are `D1`, which the bar store cannot hold; the package beside them runs. A
/// capability registry that has drifted isolates only the package that reads
/// what it lost.
#[test]
fn packages_that_cannot_decide_are_isolated_when_the_scan_loads() {
    let (can_arm, can_trigger, invalidate) = canonical_s04_guards();
    let mut canonical = member(&S04_PACKAGE, RuntimeState::Active);
    let entry = &mut canonical.verified.compiled.frozen.ir.entry;
    entry.can_arm = can_arm;
    entry.can_trigger = can_trigger;
    entry.invalidate = InvalidationGuard::Expression(invalidate);
    let set = active(vec![
        (S04, canonical),
        (ACC, member(&ACC_PACKAGE, RuntimeState::Active)),
        (TWIN, member(&TWIN_PACKAGE, RuntimeState::Active)),
    ]);
    let mut world = World::new(&set);
    let not_ready = world.scan.not_ready().clone();
    assert_eq!(not_ready.keys().collect::<Vec<_>>(), [ACC, S04]);
    assert!(
        not_ready[S04].starts_with("IN_GUARD: "),
        "{}",
        not_ready[S04]
    );
    assert_eq!(
        not_ready[ACC],
        "TRIGGER_TF_NOT_STORABLE: OHLCV.D1 bars have calendar boundaries; \
         the bar store holds fixed-width timeframes"
    );
    for (strategy_id, horizon) in [(S04, Horizon::Days), (ACC, Horizon::Months)] {
        assert_eq!(
            world.signal(strategy_id, horizon, base()),
            [ScanOutput::PackageNotReady {
                strategy_id: strategy_id.to_string(),
                error: not_ready[strategy_id].clone(),
            }]
        );
    }
    assert!(world.signal(TWIN, Horizon::Days, base()).is_empty());
    let open = world.open_candidates();
    assert_eq!(open.len(), 1);
    assert_eq!(open[0].strategy_id(), TWIN);

    let both = active(vec![
        (S04, member(&S04_PACKAGE, RuntimeState::Active)),
        (ACC, member(&ACC_PACKAGE, RuntimeState::Active)),
    ]);
    let drifted = ScanRuntime::new(&both, &CapabilityRegistry::default())
        .expect("isolation never fails the runtime");
    assert_eq!(drifted.not_ready().keys().collect::<Vec<_>>(), [ACC]);
    assert!(drifted.not_ready()[ACC].starts_with("IN_GUARD: "));
}

/// A package whose guard bars the bar store cannot serve — `M30`, for which
/// no capacity is stated — is not ready for the view: its decisions are
/// discarded and its candidates marked, while its expiries still apply and
/// the package beside it decides.
#[test]
fn a_package_the_bar_store_cannot_serve_is_isolated_and_its_expiries_still_apply() {
    let set = active(vec![
        (S04, member(&S04_PACKAGE, RuntimeState::Active)),
        (M30_TWIN, member(&M30_PACKAGE, RuntimeState::Active)),
    ]);
    let mut world = World::new(&set);
    world.warm(WARMUP);
    let last = bar_end(WARMUP);
    assert!(world.warm_lanes(&CONTEXT, last + MINUTE).is_empty());
    world.family(Family::F02BreakoutContinuation, last + MINUTE);
    for (strategy_id, scope) in [(S04, SCOPE), (M30_TWIN, SCOPE), (M30_TWIN, "RANGE_TOP")] {
        assert!(
            world
                .signal_on(
                    strategy_id,
                    INSTRUMENT,
                    scope,
                    Horizon::Days,
                    last + 2 * MINUTE
                )
                .is_empty()
        );
    }
    let ready_at = last + 3 * MINUTE;
    assert!(world.deliver(zones(ready_at)).is_empty(), "all observed");
    let early = last + 5 * MINUTE;
    let open = world.open_candidates();
    // Id order: the M30 twin's `BREAKOUT_BASE`, its `RANGE_TOP`, then S04.
    assert_eq!(
        open.iter().map(|id| id.strategy_id()).collect::<Vec<_>>(),
        [M30_TWIN, M30_TWIN, S04]
    );
    for (index, id) in open.iter().enumerate() {
        let expiry = if index == 0 { early } else { far(ready_at) };
        world
            .scan
            .on_scenario_facts(
                id,
                ScenarioFacts {
                    scenario_id: format!("SCN-{index}"),
                    ..s04_facts(expiry)
                },
                pit(ready_at),
            )
            .expect("scenario ready");
    }
    let refusal = ScanOutput::PackageNotReady {
        strategy_id: M30_TWIN.to_string(),
        error: "BAR_STORE_UNFIT: no capacity is declared for M30".to_string(),
    };

    let first = world.deliver(zones(last + 4 * MINUTE));
    assert_eq!(first.len(), 2, "{first:?}");
    assert_eq!(first[0], refusal);
    assert_eq!(no_trade(&first[1]).candidate_id(), &open[2]);
    assert_eq!(
        no_trade(&first[1]).reasons(),
        [NoTradeReason::EntryNotTriggered]
    );
    for id in &open[..2] {
        assert_eq!(world.why_not(id).as_deref(), Some("PACKAGE_NOT_READY"));
        let record = world.scan.candidates().get(id).expect("record");
        assert_eq!(record.decision(), None, "nothing was decided");
        assert_eq!(record.entry(), Some(EntryState::Watch));
    }

    // At the early expiry the package still cannot decide, and the expiry
    // applies anyway.
    let second = world.deliver(zones(early));
    assert_eq!(second.len(), 3, "{second:?}");
    assert_eq!(second[0], refusal);
    let row = no_trade(&second[1]);
    assert_eq!(row.candidate_id(), &open[0]);
    assert_eq!(row.reasons(), [NoTradeReason::Expired]);
    assert!(matches!(
        &second[2],
        ScanOutput::CandidateClosed { id, why: CandidateTerminalReason::HorizonExpired, .. }
            if id == &open[0]
    ));
    assert!(
        world
            .scan
            .candidates()
            .get(&open[1])
            .expect("record")
            .is_open()
    );
}

/// Guards that refuse to evaluate — a zone price at scale 18 overflows the
/// comparison with a scale-0 close — make the package not ready for that
/// view, never a verdict; the candidate is marked, so the first row after the
/// recovery is written again.
#[test]
fn a_refused_evaluation_is_never_a_verdict_and_the_first_row_after_it_is_written() {
    let (mut world, id, ready_at) = ready_world(&s04_only(RuntimeState::Active), WARMUP, far);
    let first = world.deliver(zones(ready_at + MINUTE));
    assert_eq!(
        no_trade(&first[0]).reasons(),
        [NoTradeReason::EntryNotTriggered]
    );
    let decided = world
        .scan
        .candidates()
        .get(&id)
        .expect("record")
        .decision()
        .cloned();

    let tiny = Fixed::new(1, 18).expect("scale 18");
    let overflow = zone_values(
        INSTRUMENT,
        ready_at + 2 * MINUTE,
        BTreeMap::from([("zone_hi".to_string(), tiny), ("zone_lo".to_string(), tiny)]),
    );
    let outputs = world.deliver(overflow);
    let [ScanOutput::PackageNotReady { strategy_id, error }] = outputs.as_slice() else {
        panic!("the package is not ready, got {outputs:?}");
    };
    assert_eq!(strategy_id, S04);
    assert!(error.starts_with("EVAL_REFUSED: "), "{error}");
    assert!(
        error.contains("cannot raise its operands to scale 18"),
        "{error}"
    );
    assert_eq!(world.why_not(&id).as_deref(), Some("PACKAGE_NOT_READY"));
    let record = world.scan.candidates().get(&id).expect("record");
    assert_eq!(record.decision().cloned(), decided, "nothing was decided");
    assert_eq!(record.entry(), Some(EntryState::Watch));

    let again = world.deliver(zones(ready_at + 3 * MINUTE));
    assert_eq!(again.len(), 1, "the reason is written again after recovery");
    assert_eq!(
        no_trade(&again[0]).reasons(),
        [NoTradeReason::EntryNotTriggered]
    );
}

/// The producer never emits a key that does not sort after the one before:
/// a sequence that would wrap is refused with nothing applied, the same view
/// then scans normally, a sequence below the one issued is refused before
/// anything is decided, and the high-water mark survives a restore.
#[test]
fn a_sequence_that_would_wrap_or_regress_is_refused_with_nothing_applied() {
    let set = s04_only(RuntimeState::Active);
    let (mut world, id, _) = ready_world(&set, WARMUP, far);
    let before = world.scan.snapshot();
    let breakout = world.ingest(breakout_bar(WARMUP + 1));
    let (view, at) = &breakout[0];
    let mut seq = u64::MAX - 2;
    let refused = world
        .scan
        .on_view(view, &world.bars, &mut seq, *at)
        .unwrap_err();
    assert!(matches!(refused, ScanError::SeqExhausted), "{refused}");
    assert_eq!(refused.code(), "SEQ_EXHAUSTED");
    assert_eq!(seq, u64::MAX - 2);
    assert_eq!(world.scan.snapshot(), before);
    assert_eq!(world.entry(&id), Some(EntryState::Watch));

    let outputs = world
        .scan
        .on_view(view, &world.bars, &mut world.seq, *at)
        .expect("scanned");
    assert!(matches!(outputs.as_slice(), [ScanOutput::EntryIntent(_)]));
    assert_eq!(world.seq, 3);

    // One below what the runtime has issued.
    let later = world.ingest(zones(bar_end(WARMUP + 1) + MINUTE));
    let (view, at) = &later[0];
    let snapshot = world.scan.snapshot();
    assert_eq!(snapshot.issued_seq, 3);
    let mut behind = world.seq - 1;
    let refused = world
        .scan
        .on_view(view, &world.bars, &mut behind, *at)
        .unwrap_err();
    assert_eq!(refused.code(), "SEQ_REGRESSION");
    assert_eq!(behind, 2);
    assert_eq!(world.scan.snapshot(), snapshot);

    // A restored scan keeps the high-water mark.
    let json = serde_json::to_string(&snapshot).expect("serialize");
    let parsed: ScanSnapshot = serde_json::from_str(&json).expect("parse");
    let mut restored = ScanRuntime::restore(&set, &capability::builtin(), parsed).expect("restore");
    assert_eq!(restored.issued_seq(), 3);
    let mut behind = 2;
    assert_eq!(
        restored
            .on_view(view, &world.bars, &mut behind, *at)
            .unwrap_err()
            .code(),
        "SEQ_REGRESSION"
    );
    assert_eq!(
        restored.on_timer(*at, 2).unwrap_err().code(),
        "SEQ_REGRESSION"
    );

    // Equal to it is the next position, not a regression.
    let mut level = world.seq;
    assert!(
        world
            .scan
            .on_view(view, &world.bars, &mut level, *at)
            .expect("scanned")
            .is_empty()
    );
}

/// `at` must be the view's instant; a view from before a candidate's floor
/// decides nothing for it and changes nothing.
#[test]
fn a_view_at_another_instant_is_refused_and_one_before_the_floor_is_skipped() {
    let (mut world, _, ready_at) = ready_world(&s04_only(RuntimeState::Active), WARMUP, far);
    let ingested = world.ingest(zones(ready_at + MINUTE));
    let (view, at) = &ingested[0];
    let shifted = Pit4::new(
        at.occurred_at_ns(),
        at.available_at_ns(),
        at.ingested_at_ns(),
        at.decision_at_ns() + 1,
    )
    .expect("pit4");
    let refused = world
        .scan
        .on_view(view, &world.bars, &mut world.seq, shifted)
        .unwrap_err();
    assert_eq!(refused.code(), "VIEW_INSTANT_MISMATCH");
    assert_eq!(
        world
            .scan
            .on_views(
                std::slice::from_ref(view),
                &world.bars,
                &mut world.seq,
                shifted
            )
            .unwrap_err()
            .code(),
        "VIEW_INSTANT_MISMATCH"
    );

    // A view from before the scenario existed: nothing is decidable there.
    let snapshot = world.scan.snapshot();
    let mut early = view.clone();
    early.decision_at_ns = ready_at - 1;
    assert!(
        world
            .scan
            .on_view(&early, &world.bars, &mut world.seq, pit(ready_at - 1))
            .expect("skipped")
            .is_empty()
    );
    assert_eq!(world.scan.snapshot(), snapshot);
}

/// Two views of one instant — the zones and the breakout bar, drained
/// together — are one decision: `on_views` decides on the last view, which
/// carries both facts, whichever of the two was delivered first. Deciding the
/// first view and then the second is refused (`VIEW_SUPERSEDED`), not a
/// second decision and not a silent skip; the first view again is a no-op.
#[test]
fn views_of_one_instant_are_one_decision() {
    let now = bar_end(WARMUP + 1) + NS;
    let batch = |bar_first: bool| {
        let (zone, bar) = (zones(bar_end(WARMUP + 1)), breakout_bar(WARMUP + 1));
        if bar_first {
            vec![bar, zone]
        } else {
            vec![zone, bar]
        }
    };
    let run = |bar_first: bool| {
        let (mut world, _, _) = ready_world(&s04_only(RuntimeState::Active), WARMUP, far);
        let views: Vec<TruthView> = world
            .ingest_at(batch(bar_first), now)
            .into_iter()
            .map(|(view, _)| view)
            .collect();
        assert_eq!(views.len(), 2);
        let outputs = world
            .scan
            .on_views(&views, &world.bars, &mut world.seq, pit(now))
            .expect("scanned");
        (outputs, world.scan.snapshot())
    };
    let (zones_first, zones_first_snapshot) = run(false);
    let (bar_first, bar_first_snapshot) = run(true);
    assert!(matches!(
        zones_first.as_slice(),
        [ScanOutput::EntryIntent(_)]
    ));
    assert_eq!(zones_first, bar_first);
    assert_eq!(zones_first_snapshot, bar_first_snapshot);

    let (mut world, id, _) = ready_world(&s04_only(RuntimeState::Active), WARMUP, far);
    let views = world.ingest_at(batch(false), now);
    // The first view still carries the bar before the breakout, which is no
    // longer the latest the store holds: the trigger slots are missing.
    let first = world
        .scan
        .on_view(&views[0].0, &world.bars, &mut world.seq, pit(now))
        .expect("first view");
    assert_eq!(
        no_trade(&first[0]).missing_condition(),
        Some("undecidable inputs: close=MISSING, volume=MISSING")
    );
    let snapshot = world.scan.snapshot();
    let refused = world
        .scan
        .on_view(&views[1].0, &world.bars, &mut world.seq, pit(now))
        .unwrap_err();
    assert_eq!(refused.code(), "VIEW_SUPERSEDED");
    assert_eq!(world.scan.snapshot(), snapshot);
    assert!(
        world
            .scan
            .on_view(&views[0].0, &world.bars, &mut world.seq, pit(now))
            .expect("the same view")
            .is_empty()
    );
    assert_eq!(world.entry(&id), Some(EntryState::Watch));
}

// ── restart and duplicate ───────────────────────────────────────────────────

/// A re-delivered fact produces no view, and a view scanned twice decides
/// nothing the second time.
#[test]
fn a_redelivered_fact_decides_nothing_again() {
    let (mut world, _, ready_at) = ready_world(&s04_only(RuntimeState::Active), WARMUP, far);
    let fact = zones(ready_at + MINUTE);
    let ingested = world.ingest(fact.clone());
    let (view, at) = &ingested[0];
    let first = world
        .scan
        .on_view(view, &world.bars, &mut world.seq, *at)
        .expect("scanned");
    assert_eq!(first.len(), 1);
    let snapshot = world.scan.snapshot();
    let seq = world.seq;

    assert!(
        world.ingest(fact).is_empty(),
        "the same datum is not a new view"
    );
    let again = world
        .scan
        .on_view(view, &world.bars, &mut world.seq, *at)
        .expect("scanned");
    assert!(again.is_empty());
    assert_eq!(world.scan.snapshot(), snapshot);
    assert_eq!(world.seq, seq);

    let mut memory = NoTradeMemory::new();
    let row = no_trade(&first[0]).clone();
    memory.record(row.clone()).expect("recorded");
    memory.record(row).expect("idempotent");
    assert_eq!(memory.len(), 1);
}

/// Evidence and fingerprints name the datum, not its receipt: the same bars
/// received half a second later read the same — the same read set, the same
/// entry intent — although the views' own fingerprints differ.
#[test]
fn the_same_datum_received_later_reads_the_same() {
    let run = |delay: i64| {
        let (mut world, _, _) = ready_world(&s04_only(RuntimeState::Active), WARMUP, far);
        let mut outputs = Vec::new();
        let mut fingerprints = Vec::new();
        for mut fact in [flat_bar(WARMUP + 1, ZONE_HI), breakout_bar(WARMUP + 2)] {
            fact.ingested_at_ns += delay;
            let now = fact.occurred_at_ns + 2 * NS;
            let views = world.ingest_at(vec![fact], now);
            fingerprints.push(views[0].0.semantic_fingerprint().expect("fingerprint"));
            outputs.push(world.scan_all(views));
        }
        (outputs, fingerprints)
    };
    let (prompt, prompt_fingerprints) = run(0);
    let (late, late_fingerprints) = run(NS / 2);
    for (left, right) in prompt_fingerprints.iter().zip(&late_fingerprints) {
        assert_ne!(left, right, "the view's own fingerprint moves with ingest");
    }
    let (prompt_row, late_row) = (no_trade(&prompt[0][0]), no_trade(&late[0][0]));
    assert_eq!(prompt_row.reasons(), [NoTradeReason::EntryNotTriggered]);
    assert_eq!(prompt_row.evidence_refs(), late_row.evidence_refs());
    assert!(matches!(prompt[1].as_slice(), [ScanOutput::EntryIntent(_)]));
    assert_eq!(prompt[1], late[1], "the same entry intent, link for link");
}

/// A scan restored from its snapshot (through JSON) in a new process — new
/// common truth and a new bar store, rebuilt by replaying the input journal —
/// answers every later view exactly as the process that never stopped.
#[test]
fn a_scan_restored_in_a_new_process_answers_like_the_continuous_one() {
    let set = s04_only(RuntimeState::Active);
    let (mut world, id, ready_at) = ready_world(&set, WARMUP - 1, far);
    assert_eq!(world.deliver(zones(ready_at + MINUTE)).len(), 1);
    let json = serde_json::to_string(&world.scan.snapshot()).expect("serialize");

    let mut resumed = World::new(&set);
    let journal = world.journal.clone();
    resumed.replay(&journal);
    let snapshot: ScanSnapshot = serde_json::from_str(&json).expect("parse");
    resumed.seq = snapshot.issued_seq;
    resumed.scan = ScanRuntime::restore(&set, &capability::builtin(), snapshot).expect("restore");

    let later = [
        zones(ready_at + 2 * MINUTE),
        flat_bar(WARMUP, 100),
        breakout_bar(WARMUP + 1),
        breakout_bar(WARMUP + 2),
    ];
    let mut produced = 0;
    for fact in later {
        let continuous = world.deliver(fact.clone());
        assert_eq!(resumed.deliver(fact), continuous);
        produced += continuous.len();
    }
    assert!(produced >= 2, "the tail decides something");
    assert_eq!(resumed.scan.snapshot(), world.scan.snapshot());
    assert_eq!(resumed.seq, world.seq);
    assert_eq!(resumed.entry(&id), Some(EntryState::Triggered));
}

/// Discovery signals of two packages in either order give the same outputs
/// and the same registry: packages decide in strategy-id order.
#[test]
fn signal_order_does_not_change_the_outputs() {
    let set = active(vec![
        (S04, member(&S04_PACKAGE, RuntimeState::Active)),
        (TWIN, member(&TWIN_PACKAGE, RuntimeState::Active)),
    ]);
    let run = |order: [&str; 2]| {
        let mut world = World::new(&set);
        world.warm(WARMUP);
        let last = bar_end(WARMUP);
        assert!(world.warm_lanes(&CONTEXT, last + MINUTE).is_empty());
        world.family(Family::F02BreakoutContinuation, last + MINUTE);
        for strategy_id in order {
            assert!(
                world
                    .signal(strategy_id, Horizon::Days, last + 2 * MINUTE)
                    .is_empty()
            );
        }
        let ready_at = last + 3 * MINUTE;
        let mut outputs = world.deliver(zones(ready_at));
        for id in world.open_candidates() {
            let facts = ScenarioFacts {
                scenario_id: format!("SCN-{}", id.strategy_id()),
                ..s04_facts(far(ready_at))
            };
            world
                .scan
                .on_scenario_facts(&id, facts, pit(ready_at))
                .expect("scenario ready");
        }
        outputs.extend(world.deliver(zones(ready_at + MINUTE)));
        outputs.extend(world.deliver(breakout_bar(WARMUP + 1)));
        (outputs, world.scan.snapshot())
    };
    let (forward, forward_snapshot) = run([S04, TWIN]);
    let (backward, backward_snapshot) = run([TWIN, S04]);
    assert_eq!(forward, backward);
    assert_eq!(forward_snapshot, backward_snapshot);
    // `S04_SWING_BREAKOUT` sorts before `S04_TWIN`.
    let owners: Vec<(&str, &str)> = forward
        .iter()
        .map(|output| match output {
            ScanOutput::NoTrade(row) => (row.candidate_id().strategy_id(), "row"),
            ScanOutput::EntryIntent(draft) => (draft.candidate_id.strategy_id(), "intent"),
            other => panic!("unexpected {other:?}"),
        })
        .collect();
    assert_eq!(
        owners,
        [
            (S04, "row"),
            (TWIN, "row"),
            (S04, "intent"),
            (TWIN, "intent")
        ]
    );
    let first_links = |output: &ScanOutput| {
        entry_intent(output)
            .decision
            .item(StepKind::CandidateTransition)
            .expect("link")
            .ordering()
            .engine_delivery_seq
    };
    assert_eq!((first_links(&forward[2]), first_links(&forward[3])), (1, 4));
}

/// `NO_NEW` and `RETIRED` are loaded and idle: no new candidate, and an open
/// one restored under them is neither observed nor stepped nor given a
/// scenario — only its TTL applies.
#[test]
fn no_new_and_retired_are_loaded_but_idle_with_ttl_only() {
    for state in [RuntimeState::NoNew, RuntimeState::Retired] {
        let mut world = World::new(&s04_only(state));
        assert!(world.signal(S04, Horizon::Days, base()).is_empty());
        assert!(world.scan.candidates().is_empty());
        assert!(world.scan.not_ready().is_empty());
    }
    let expiry_of = |ready_at: i64| ready_at + 30 * MINUTE;
    for state in [RuntimeState::NoNew, RuntimeState::Retired] {
        let (mut world, id, ready_at) =
            ready_world(&s04_only(RuntimeState::Active), WARMUP, expiry_of);
        // A second candidate, discovered and not yet observed.
        assert!(
            world
                .signal_on(S04, INSTRUMENT, "RANGE_TOP", Horizon::Days, ready_at)
                .is_empty()
        );
        let discovered = world
            .open_candidates()
            .into_iter()
            .find(|candidate| candidate != &id)
            .expect("discovered");
        let snapshot = world.scan.snapshot();
        world.scan =
            ScanRuntime::restore(&s04_only(state), &capability::builtin(), snapshot.clone())
                .expect("an idle package keeps its candidates");

        assert!(
            world.deliver(breakout_bar(WARMUP + 1)).is_empty(),
            "{state:?}"
        );
        assert_eq!(world.scan.snapshot(), snapshot, "{state:?}: nothing moved");
        assert!(
            world
                .signal(S04, Horizon::Days, ready_at + MINUTE)
                .is_empty()
        );
        assert_eq!(
            world
                .scan
                .on_scenario_facts(
                    &discovered,
                    ScenarioFacts {
                        scenario_id: "SCN-2".to_string(),
                        ..s04_facts(far(ready_at))
                    },
                    pit(ready_at + MINUTE),
                )
                .unwrap_err()
                .code(),
            "PACKAGE_IDLE"
        );

        let outputs = world.deliver(zones(expiry_of(ready_at)));
        assert_eq!(outputs.len(), 2, "{state:?}: {outputs:?}");
        assert_eq!(no_trade(&outputs[0]).reasons(), [NoTradeReason::Expired]);
        assert!(!world.scan.candidates().get(&id).expect("record").is_open());
        assert_eq!(
            world
                .scan
                .candidates()
                .get(&discovered)
                .expect("record")
                .state(),
            CandidateState::Discovered
        );
    }
}

/// A restore keeps the candidates of every loaded package — an ACC candidate
/// waits although ACC cannot decide — and refuses an open candidate whose
/// strategy is absent, loaded at another version, or filed under a broken
/// identity. Families travel in the snapshot, once per instrument.
#[test]
fn a_restore_keeps_loaded_packages_candidates_and_refuses_orphans() {
    let (world, s04, _) = ready_world(&s04_only(RuntimeState::Active), WARMUP, far);
    let mut snapshot = world.scan.snapshot();
    assert_eq!(snapshot.families.len(), 1);
    let mut kernel = CandidateRegistry::new();
    let acc = kernel
        .discover(
            &DiscoverySignal::new(
                InstrumentId::new(INSTRUMENT).expect("instrument"),
                "QUALITY_BASE",
                Horizon::Months,
                pit(base()),
            )
            .expect("signal"),
            &ACC_PACKAGE.compiled.frozen.ir.identity,
            DiscoveryAxis::Quality,
        )
        .expect("discovered")
        .candidate_id;
    snapshot.records.extend(kernel.records());

    let both = active(vec![
        (S04, member(&S04_PACKAGE, RuntimeState::Active)),
        (ACC, member(&ACC_PACKAGE, RuntimeState::Active)),
    ]);
    let restored = ScanRuntime::restore(&both, &capability::builtin(), snapshot.clone())
        .expect("ACC is loaded, only not ready");
    assert!(restored.not_ready()[ACC].starts_with("TRIGGER_TF_NOT_STORABLE: "));
    assert!(restored.candidates().get(&acc).expect("kept").is_open());
    assert!(restored.candidates().get(&s04).expect("kept").is_open());
    assert_eq!(restored.snapshot().families, snapshot.families);

    // ACC absent from the active set: its open candidate is an orphan.
    let refused = ScanRuntime::restore(
        &s04_only(RuntimeState::Active),
        &capability::builtin(),
        snapshot.clone(),
    )
    .err()
    .expect("refused");
    assert_eq!(refused.code(), "ORPHAN_CANDIDATE");

    let s04_alone = world.scan.snapshot();
    // S04 loaded at another version.
    let mut newer = member(&S04_PACKAGE, RuntimeState::Active);
    newer.verified.compiled.frozen.ir.identity.version = "1.1.0".to_string();
    let refused = ScanRuntime::restore(
        &active(vec![(S04, newer)]),
        &capability::builtin(),
        s04_alone.clone(),
    )
    .err()
    .expect("refused");
    assert_eq!(refused.code(), "ORPHAN_CANDIDATE");

    // A member filed under S04 whose package is another strategy.
    let broken = active(vec![(S04, member(&TWIN_PACKAGE, RuntimeState::Active))]);
    let runtime = ScanRuntime::new(&broken, &capability::builtin()).expect("isolated");
    assert!(runtime.not_ready()[S04].starts_with("ACTIVE_SET_MISMATCH: "));
    let refused = ScanRuntime::restore(&broken, &capability::builtin(), s04_alone.clone())
        .err()
        .expect("refused");
    assert_eq!(refused.code(), "ORPHAN_CANDIDATE");

    // One Family per instrument.
    let mut twice = s04_alone;
    twice.families.push(twice.families[0].clone());
    let refused = ScanRuntime::restore(
        &s04_only(RuntimeState::Active),
        &capability::builtin(),
        twice,
    )
    .err()
    .expect("refused");
    assert_eq!(refused.code(), "DUPLICATE_FAMILY");
}

/// Scenario facts: the same facts again change nothing, other facts are
/// refused, as are an instant at or after the expiry, an instant before the
/// observation, and a scenario id another open candidate holds.
#[test]
fn a_scenario_is_attached_once() {
    let (mut world, id, ready_at) = ready_world(&s04_only(RuntimeState::Active), WARMUP, far);
    let snapshot = world.scan.snapshot();
    assert_eq!(
        world
            .scan
            .on_scenario_facts(&id, s04_facts(far(ready_at)), pit(ready_at + MINUTE))
            .expect("the same facts"),
        ScenarioAttach::Unchanged
    );
    assert_eq!(world.scan.snapshot(), snapshot);
    let other_expiry = world
        .scan
        .on_scenario_facts(&id, s04_facts(far(ready_at) + 1), pit(ready_at + MINUTE))
        .unwrap_err();
    assert_eq!(other_expiry.code(), "SCENARIO_ALREADY_ATTACHED");

    // A second candidate of another scope, observed at `ready_at + 1 min`.
    assert!(
        world
            .signal_on(S04, INSTRUMENT, "RANGE_TOP", Horizon::Days, ready_at)
            .is_empty()
    );
    let observed_at = ready_at + MINUTE;
    let outputs = world.deliver(zones(observed_at));
    assert_eq!(
        outputs.len(),
        1,
        "the first candidate is decided: {outputs:?}"
    );
    assert_eq!(no_trade(&outputs[0]).candidate_id(), &id);
    let second = world
        .open_candidates()
        .into_iter()
        .find(|candidate| candidate != &id)
        .expect("second");
    let facts = |scenario_id: &str, expiry: i64| ScenarioFacts {
        scenario_id: scenario_id.to_string(),
        ..s04_facts(expiry)
    };
    for (case, facts, at, code) in [
        (
            "held id",
            facts("SCN-1", far(ready_at)),
            observed_at,
            "DUPLICATE_SCENARIO_ID",
        ),
        (
            "at the expiry",
            facts("SCN-2", observed_at + MINUTE),
            observed_at + MINUTE,
            "ALREADY_EXPIRED",
        ),
        (
            "before the observation",
            facts("SCN-2", far(ready_at)),
            observed_at - 1,
            "INSTANT_REGRESSION",
        ),
        (
            "degenerate",
            ScenarioFacts {
                stop_price: Some(price(106)),
                ..facts("SCN-2", far(ready_at))
            },
            observed_at,
            "DEGENERATE_GEOMETRY",
        ),
    ] {
        let refused = world
            .scan
            .on_scenario_facts(&second, facts, pit(at))
            .unwrap_err();
        assert_eq!(refused.code(), code, "{case}");
    }
    assert!(matches!(
        world
            .scan
            .on_scenario_facts(&second, facts("SCN-2", far(ready_at)), pit(observed_at))
            .expect("attached"),
        ScenarioAttach::Attached(_)
    ));
}

/// A signal is refused for another horizon than the package's scenarios, and
/// for a strategy that is not deployed; a repeated signal is the open
/// candidate.
#[test]
fn a_signal_must_fit_a_deployed_package() {
    let mut world = World::new(&s04_only(RuntimeState::Active));
    let signal = |horizon| {
        DiscoverySignal::new(
            InstrumentId::new(INSTRUMENT).expect("instrument"),
            SCOPE,
            horizon,
            pit(base()),
        )
        .expect("signal")
    };
    let refused = world
        .scan
        .on_signal(signal(Horizon::Weeks), S04)
        .unwrap_err();
    assert_eq!(refused.code(), "HORIZON_MISMATCH");
    let refused = world
        .scan
        .on_signal(signal(Horizon::Days), "S99")
        .unwrap_err();
    assert_eq!(refused.code(), "UNKNOWN_STRATEGY");
    assert!(world.scan.candidates().is_empty());

    for _ in 0..2 {
        assert!(
            world
                .scan
                .on_signal(signal(Horizon::Days), S04)
                .expect("signal")
                .is_empty()
        );
    }
    assert_eq!(world.scan.candidates().len(), 1);
    let record = world.scan.candidates().iter().next().expect("record");
    assert_eq!(record.discovery_axis(), DiscoveryAxis::Structural);
}
