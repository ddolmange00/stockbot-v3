//! Golden: the candidate / scenario / entry scan (`composition::scan`, Shadow
//! runner S-4a, S-4b readiness and candidate-scoped inputs) over the real
//! common-truth path.
//!
//! Facts enter `RuntimeComposition` exactly as an adapter's would, the drained
//! views feed the `BarStore`, and the scan reads both. The package is the
//! declared-only S04 fixture (`stock-strategy/tests/fixtures/accept`): its
//! guards read `close` / `volume` (`OHLCV.M15`) and `zone_hi` / `zone_lo`
//! (`STRUCTURE.ZONES`); its data contract requires `OHLCV.D1` `H1` `W1` `M15`
//! `M30` and `STRUCTURE.ZONES`, 200 bars each, and its entry is eligible for
//! `F02_BREAKOUT_CONTINUATION`. Discovery signals, scenario coordinates and
//! the Family are injected — their producer is `composition::discovery`
//! (`tests/discovery.rs`).
//!
//! A bar lane is warm when the bar store holds `warmup_bars` completed bars of
//! it, backfilled history included (`WAVE4_CONTRACT` C11): the store takes the
//! boot calendar, and every `World` backfills 200 `D1` and 200 `W1` bars at
//! the calendar's session and week closes before its first truth fact. The
//! `M15` bars arrive through common truth, and so do bursts of 201 `H1` / `M30`
//! facts one microsecond apart (the first of each is not served: the fault
//! profile wants two clean facts), the zones, and the two latest `D1` / `W1`
//! closes. Ages are session time on that calendar (C12): the fixture's
//! decisions fall inside Wednesday 2026-09-23's session; `C12` below decides
//! on crafted views across nights, weekends, holidays and an early close.
//!
//! The four axes of `plan/impl/IMP-CODE-RULES.md` §11:
//!
//! * **happy path** — `WATCH → ARMED → TRIGGERED` on one bar, as two steps,
//!   with an arm link and a decision prefix `ExecutionPlan` accepts whose tape
//!   links assemble into it, once every required capability is warm; an
//!   invalidation's `THESIS_INVALIDATED` row and close; the entry moves after
//!   the trigger (`ORDER_PENDING`, `ACTIVE`, both releases); the
//!   candidate-scoped inputs arming, triggering and invalidating against the
//!   candidate's own trigger;
//! * **boundary** — 199 / 200 stored trigger bars and 199 / 200 backfilled
//!   daily bars, `close == zone_hi`, `level_respect` at `T × 1.001` and one
//!   won under, the invalidation at `T × 0.995`, the TTL at expiry − 1 ns /
//!   expiry / expiry + 1 ns in `WATCH`, `ARMED` and `TRIGGERED`, an order one
//!   ns before / at the expiry, a view before the candidate's floor, the last
//!   sequence value, a session-time age at its budget and one ns past it;
//! * **malformed / missing** — required capabilities never observed, a stale
//!   trigger bar, zone facts without the guard keys, an undecidable
//!   invalidation, no Family / another Family, packages that cannot decide
//!   (canonical guards, capacity-less trigger bars, guards refusing to
//!   evaluate), a store without a calendar, an unknown calendar day, a
//!   session activity of another session or without its session, an
//!   exhausted sequence, a view at the wrong instant, a superseded view, entry
//!   moves the kernel refuses;
//! * **restart / duplicate** — a re-delivered fact, a repeated view, the same
//!   datum at another ingest instant, a scan restored in a new process (links
//!   included), signal and delivery order, a signal re-delivered after the
//!   close, `NO_NEW` and `RETIRED`, restore isolation, arm → disarm → arm and
//!   a trigger released and fired again (every link id once), an
//!   `ORDER_PENDING` candidate across a restore, a touch before the candidate
//!   was ready not counted.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, LazyLock};

use chrono::{DateTime, Datelike, Days, NaiveDate, Weekday};
use serde_json::json;
use stock_data::calendar::{MarketCalendar, TradingDaySet};
use stock_data::resample::session_interval;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::candidate::{CandidateId, CandidateState, CandidateTerminalReason};
use stock_domain::data_role::{DataAuthority, DataTrigger};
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
    CapabilityReadiness, EntryIntentDraft, PackageReadiness, ReadinessAge, ScanError, ScanOutput,
    ScanRuntime, ScanSnapshot, ScenarioAttach,
};
use stock_host::composition::{
    Admission, Admitted, BarRejected, BarStore, BootDocument, BootInputs, CalendarInput,
    KrCalendarInput, RuntimeComposition, TruthView, session_revision,
};
use stock_host::service::Time;
use stock_position::Side;
use stock_provider::orchestrator::registry::{ProviderId, ProviderRegistry};
use stock_runtime::config::{CONFIG_SCHEMA, CapabilityBinding, RuntimeConfigSnapshot, digest};
use stock_runtime::no_trade::{Counterfactual, NoTradeMemory, NoTradeReason, NoTradeRecord};
use stock_runtime::tape::{
    DecisionStep, DecisionTape, StepItem, StepKind, TapeLink, assemble_paths,
};
use stock_strategy::ir::{
    CompileContext, FamilyGate, InvalidationGuard, NormalizedCapabilityRequirement, RuntimeState,
};
use stock_strategy::lifecycle::{
    CandidateRegistry, DiscoverySignal, EntryMove, OrderMark, ScenarioFacts,
};
use stock_strategy::registry::capability::{
    self, CapabilityId, CapabilityRegistry, RuntimeCapability,
};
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
/// The declared-only S04 source under another strategy id whose entry
/// triggers on `D1`: its guard bars are `OHLCV.D1`, calendar-bounded.
const D1_TWIN: &str = "S04_D1";

/// Compiles, lowers and re-verifies a package the way activation does.
fn verified(source: &str) -> VerifiedPackage {
    let ctx = CompileContext::builtin("0.1.0", "0.1.0", 1_758_400_000_000_000_000)
        .expect("the builtin registries must build");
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
static D1_PACKAGE: LazyLock<VerifiedPackage> = LazyLock::new(|| variant(D1_TWIN, "D1"));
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
        held: Default::default(),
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

/// S04 under its own identity with the canonical guards grafted on: loaded,
/// and not ready (`IN_GUARD`).
fn canonical_s04_member() -> ActiveMember {
    let (can_arm, can_trigger, invalidate) = canonical_s04_guards();
    let mut canonical = member(&S04_PACKAGE, RuntimeState::Active);
    let entry = &mut canonical.verified.compiled.frozen.ir.entry;
    entry.can_arm = can_arm;
    entry.can_trigger = can_trigger;
    entry.invalidate = InvalidationGuard::Expression(invalidate);
    canonical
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
/// capability S04 requires. The binding's freshness is the wall-clock health
/// of the route, not the package's session-time staleness: the daily and
/// weekly routes take their two latest closes, days old, as fresh.
const ROUTES: [(&str, &str, &str, i64); 6] = [
    ("kr-m15", "OHLCV.M15", "KIS_WS", 30 * MINUTE),
    ("kr-m30", "OHLCV.M30", "KIS_WS", HOUR),
    ("kr-h1", "OHLCV.H1", "KIS_WS", 2 * HOUR),
    ("kr-d1", "OHLCV.D1", "KIS_WS", 5 * 24 * HOUR),
    ("kr-w1", "OHLCV.W1", "KIS_WS", 21 * 24 * HOUR),
    ("kr-zones", "STRUCTURE.ZONES", "LEVEL_MAP", 3 * HOUR),
];

/// The KR calendar of the fixture: every weekday of 2022–2026 open (the
/// published ad-hoc closures still closed) — deep enough for 200 weeks of
/// history before September 2026.
fn open_weekdays() -> BTreeSet<NaiveDate> {
    let mut open = BTreeSet::new();
    let mut day = NaiveDate::from_ymd_opt(2022, 1, 1).expect("date");
    let last = NaiveDate::from_ymd_opt(2026, 12, 31).expect("date");
    while day <= last {
        if !matches!(day.weekday(), Weekday::Sat | Weekday::Sun) {
            open.insert(day);
        }
        day = day.checked_add_days(Days::new(1)).expect("date");
    }
    open
}

/// The closes of the two `D1` bars and the two `W1` bars common truth
/// delivers before the fixture's decisions (Wednesday 2026-09-23): Monday's
/// and Tuesday's sessions, and the weeks ending on the 11th and the 18th. The
/// backfilled history ends before the first of each.
const D1_DELIVERED: [&str; 2] = ["2026-09-21", "2026-09-22"];
const W1_DELIVERED: [&str; 2] = ["2026-09-11", "2026-09-18"];

/// Backfilled bars per calendar-bounded lane: exactly the requirement.
const HISTORY: usize = 200;

/// The end — the session completion — of the `timeframe` bar holding local
/// date `date`.
fn close_of(calendar: &dyn MarketCalendar, timeframe: Timeframe, date: &str) -> i64 {
    let date: NaiveDate = date.parse().expect("date");
    session_interval(timeframe, calendar, date)
        .expect("a date the calendar knows")
        .expect("a trading day")
        .end_ns
}

/// The ends of the `count` `timeframe` bars before the one holding `before`,
/// oldest first.
fn history_ends(
    calendar: &dyn MarketCalendar,
    timeframe: Timeframe,
    before: &str,
    count: usize,
) -> Vec<i64> {
    let step = match timeframe {
        Timeframe::W1 => 7,
        _ => 1,
    };
    let mut date: NaiveDate = before.parse().expect("date");
    let mut ends = Vec::with_capacity(count);
    while ends.len() < count {
        date = date.checked_sub_days(Days::new(step)).expect("date");
        if let Some(interval) = session_interval(timeframe, calendar, date).expect("known") {
            ends.push(interval.end_ns);
        }
    }
    ends.reverse();
    ends
}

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
            session_hours: Default::default(),
            provisional_days: Default::default(),
            revision: "kr-scan-fixture-v2".into(),
            start: "2022-01-01".parse().expect("date"),
            end: "2026-12-31".parse().expect("date"),
            open_days: open_weekdays(),
        },
        us_revision: "nyse-scan-fixture-v1".into(),
        us: None,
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
        codes: BTreeMap::new(),
        flags: BTreeMap::new(),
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
        codes: BTreeMap::new(),
        flags: BTreeMap::new(),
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

/// A context lane of the warm-up.
#[derive(Clone, Copy)]
enum Lane {
    D1,
    W1,
    H1,
    M30,
    Zones,
}

const CONTEXT: [Lane; 5] = [Lane::D1, Lane::W1, Lane::H1, Lane::M30, Lane::Zones];

/// One burst bar of an intraday lane (`H1`, `M30`) ending at `at`:
/// published, and received, at `at`.
fn lane_fact(lane: Lane, at: i64) -> NormalizedFact {
    let route = match lane {
        Lane::H1 => "kr-h1",
        Lane::M30 => "kr-m30",
        Lane::D1 | Lane::W1 | Lane::Zones => panic!("not a burst lane"),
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
        codes: BTreeMap::new(),
        flags: BTreeMap::new(),
    }
}

/// A calendar-bounded bar on `route` ending at the session close `end`:
/// published at the close, received at `at`.
fn closed_bar(route: &str, end: i64, at: i64) -> NormalizedFact {
    NormalizedFact {
        provider: provider("KIS_WS"),
        route: route.into(),
        instrument: INSTRUMENT.into(),
        market: MarketId::Kr,
        occurred_at_ns: end,
        available_at_ns: end,
        ingested_at_ns: at,
        revision: 0,
        quality: Quality::Healthy,
        values: ohlcv(100, 101, 99, 100, 1_000),
        codes: BTreeMap::new(),
        flags: BTreeMap::new(),
    }
}

fn pit(at: i64) -> Pit4 {
    Pit4::new(at, at, at, at).expect("pit4")
}

/// Every view's bars go into the store; only a store built without `M30`
/// capacity ([`Store::m30`]) refuses some — its `M30` bars. Any other refusal
/// fails the test.
fn observe_bars(bars: &mut BarStore, view: &TruthView) {
    for (capability, outcome) in bars.observe(view) {
        match outcome {
            Ok(_) | Err(BarRejected::CapacityUnset(Timeframe::M30)) => {}
            Err(error) => panic!("{capability}: {error}"),
        }
    }
}

type Journal = Vec<(Vec<NormalizedFact>, i64)>;

/// How a world's bar store is built.
#[derive(Clone, Copy)]
struct Store {
    /// `D1` bars backfilled before the first delivered close.
    d1_history: usize,
    /// Whether the store holds `M30` bars at all.
    m30: bool,
}

/// The standard store: every lane, 200 bars of `D1` and `W1` history.
const STORE: Store = Store {
    d1_history: HISTORY,
    m30: true,
};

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
        World::with(active, STORE)
    }

    /// A world whose bar store takes the boot calendar and capacity for every
    /// lane S04 reads, and holds the `D1` / `W1` history a boot backfills.
    fn with(active: &ActiveSet, store: Store) -> World {
        let bytes = serde_json::to_vec(&document()).expect("boot bytes");
        let boot = BootInputs::load(&bytes, &digest(&bytes)).expect("boot inputs");
        let truth = RuntimeComposition::new(boot, time(base())).expect("composition");
        let mut bars = BarStore::from_capabilities(&capability::builtin())
            .with_calendar(truth.calendar_handle(MarketId::Kr))
            .expect("one calendar for the market");
        for timeframe in [Timeframe::M15, Timeframe::H1, Timeframe::W1] {
            bars = bars.with_capacity(timeframe, 256).expect("capacity");
        }
        if store.m30 {
            bars = bars
                .with_capacity(Timeframe::M30, 256)
                .expect("M30 capacity");
        }
        let mut world = World {
            truth,
            bars,
            scan: ScanRuntime::new(active, &capability::builtin()).expect("scan"),
            seq: 0,
            journal: Vec::new(),
        };
        world.backfill(Timeframe::D1, store.d1_history, D1_DELIVERED[0]);
        world.backfill(Timeframe::W1, HISTORY, W1_DELIVERED[0]);
        world
    }

    /// Admits the `count` bars of `timeframe` before the one holding `before`
    /// straight into the bar store, oldest first: the history a boot backfills,
    /// which common truth never sees.
    fn backfill(&mut self, timeframe: Timeframe, count: usize, before: &str) {
        let calendar = self.truth.calendar_handle(MarketId::Kr);
        let (route, capability) = match timeframe {
            Timeframe::D1 => ("kr-d1", "OHLCV.D1"),
            Timeframe::W1 => ("kr-w1", "OHLCV.W1"),
            other => panic!("{other} is not backfilled"),
        };
        for end in history_ends(calendar.as_ref(), timeframe, before, count) {
            assert_eq!(
                self.bars.admit(
                    &CapabilityId(capability.into()),
                    &closed_bar(route, end, end),
                    end
                ),
                Ok(Admitted::Appended)
            );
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

    /// Warms `lanes` from `from`, one fact a microsecond, the lanes
    /// interleaved round by round: `H1` and `M30` a burst of `WARMUP + 1` bars
    /// (the store keeps `WARMUP`: the first is not served), the zones two
    /// facts, and `D1` / `W1` their two delivered closes — their history is
    /// the backfill. Returns what the scan said and the last fact's instant.
    fn warm_lanes(&mut self, lanes: &[Lane], from: i64) -> (Vec<ScanOutput>, i64) {
        let calendar = self.truth.calendar_handle(MarketId::Kr);
        let close = |timeframe, dates: [&str; 2], round: usize| {
            close_of(calendar.as_ref(), timeframe, dates[round])
        };
        let mut outputs = Vec::new();
        let (mut at, mut last) = (from, from);
        for round in 0..=WARMUP as usize {
            for lane in lanes {
                let fact = match (*lane, round) {
                    (Lane::H1 | Lane::M30, _) => lane_fact(*lane, at),
                    (Lane::Zones, 0 | 1) => zones(at),
                    (Lane::D1, 0 | 1) => {
                        closed_bar("kr-d1", close(Timeframe::D1, D1_DELIVERED, round), at)
                    }
                    (Lane::W1, 0 | 1) => {
                        closed_bar("kr-w1", close(Timeframe::W1, W1_DELIVERED, round), at)
                    }
                    _ => continue,
                };
                outputs.extend(self.deliver(fact));
                last = at;
                at += MICRO;
            }
        }
        (outputs, last)
    }

    /// Fresh `H1`, `M30` and zones facts from `at`, a microsecond apart: the
    /// context a long golden's later decisions read. Their views change no
    /// decision.
    fn refresh(&mut self, at: i64) {
        for fact in [
            lane_fact(Lane::H1, at),
            lane_fact(Lane::M30, at + MICRO),
            zones(at + 2 * MICRO),
        ] {
            let outputs = self.deliver(fact);
            assert!(outputs.is_empty(), "{outputs:?}");
        }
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
        structure_floor: None,
        ladder_legs: Vec::new(),
        anchor_observed_at_ns: None,
        support: None,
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
    ready_world_in(World::new(active_set), stored, expiry, family, s04_facts)
}

/// [`ready_world_with`] on a world already built, the scenario facts
/// `facts(expiry)`.
fn ready_world_in(
    mut world: World,
    stored: i64,
    expiry: impl FnOnce(i64) -> i64,
    family: Option<Family>,
    facts: impl FnOnce(i64) -> ScenarioFacts,
) -> (World, CandidateId, i64) {
    world.warm(stored);
    let last = bar_end(stored);
    assert!(world.warm_lanes(&CONTEXT, last + MINUTE).0.is_empty());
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
        .on_scenario_facts(&id, facts(expiry(ready_at)), pit(ready_at))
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

/// The tape link of `id`'s arm.
fn armed<'a>(output: &'a ScanOutput, id: &CandidateId) -> &'a TapeLink {
    match output {
        ScanOutput::Armed { candidate_id, link } if candidate_id == id => link,
        other => panic!("expected {id} to arm, got {other:?}"),
    }
}

/// `[Armed, EntryIntent]` of one candidate: an arm and a trigger on one view.
fn arm_and_trigger<'a>(
    outputs: &'a [ScanOutput],
    id: &CandidateId,
) -> (&'a TapeLink, &'a EntryIntentDraft) {
    assert_eq!(outputs.len(), 2, "{outputs:?}");
    let draft = entry_intent(&outputs[1]);
    assert_eq!(&draft.candidate_id, id);
    (armed(&outputs[0], id), draft)
}

/// Every tape link the outputs carry, in output order — what a runner hands
/// to `commit_tick`.
fn tape_links(outputs: &[ScanOutput]) -> Vec<TapeLink> {
    let mut links = Vec::new();
    for output in outputs {
        match output {
            ScanOutput::Armed { link, .. } | ScanOutput::Weakened { link, .. } => {
                links.push((**link).clone());
            }
            ScanOutput::EntryIntent(draft) => links.extend(draft.links.iter().cloned()),
            ScanOutput::NoTrade(_)
            | ScanOutput::CandidateClosed { .. }
            | ScanOutput::PackageNotReady { .. } => {}
        }
    }
    links
}

/// The paths of `links` recorded as a link log in the order given — the order
/// the scan returned them in, which a runner commits them in — and the same
/// paths as the links assembled as a set.
fn logged_paths(links: Vec<TapeLink>) -> Vec<DecisionStep> {
    let assembled = assemble_paths(&links).expect("the links assemble as a set");
    let tape = DecisionTape::from_links(links).expect("the links, as returned, are a link log");
    let paths = tape.paths().expect("the log's paths");
    assert_eq!(paths, assembled);
    paths
}

/// The item ids of a path, root first.
fn path_ids(step: &DecisionStep) -> Vec<&str> {
    step.slots()
        .into_iter()
        .filter_map(|(_, item)| item.map(StepItem::id))
        .collect()
}

/// The `engine_delivery_seq` of each path's tail, in tape order.
fn tails(paths: &[DecisionStep]) -> Vec<u64> {
    paths
        .iter()
        .map(|path| path.tail_ordering().expect("tail").engine_delivery_seq)
        .collect()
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
/// `TRIGGER`, with a prefix capital and execution accept. The arm is a tape
/// root of its own keyed first; the draft's links assemble into exactly its
/// prefix.
#[test]
fn a_breakout_arms_and_triggers_on_one_bar_with_a_decision_prefix_execution_accepts() {
    let (mut world, id, ready_at) = ready_world(&s04_only(RuntimeState::Active), WARMUP - 1, far);
    let mut memory = NoTradeMemory::new();

    // 200 bars delivered, 199 stored: the trigger lane is one bar short of
    // the requirement's window, so the gate holds it cold (C11).
    let short = world.deliver(zones(ready_at + MINUTE));
    assert_eq!(short.len(), 1);
    let row = no_trade(&short[0]);
    assert_eq!(row.reasons(), [NoTradeReason::DataNotReady]);
    assert_eq!(row.counterfactual(), Counterfactual::Policy);
    assert_eq!(row.data_quality(), Quality::Missing);
    assert_eq!(
        row.missing_condition(),
        Some("blocked required capabilities: OHLCV.M15=MISSING")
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
    let (arm, draft) = arm_and_trigger(&outputs, &id);
    assert_eq!(world.entry(&id), Some(EntryState::Triggered));
    assert_eq!(world.seq, seq_before + 4);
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
    // Every item id carries the decision instant; the arm is keyed first.
    let decided_at = at.decision_at_ns();
    let entry_decision_id = format!("entry:{id}@{decided_at}");
    let keyed = [
        (
            &arm.item,
            StepKind::CandidateTransition,
            format!("entry-arm:{id}@{decided_at}"),
            4,
        ),
        (
            decision.item(StepKind::CandidateTransition).expect("link"),
            StepKind::CandidateTransition,
            format!("{id}@{decided_at}"),
            4,
        ),
        (
            decision.item(StepKind::ScenarioRevision).expect("link"),
            StepKind::ScenarioRevision,
            format!("SCN-1@1@{decided_at}"),
            2,
        ),
        (
            decision.item(StepKind::EntryPmIntent).expect("link"),
            StepKind::EntryPmIntent,
            entry_decision_id.clone(),
            2,
        ),
    ];
    let mut previous: Option<OrderingKey> = None;
    let mut fingerprints = BTreeSet::new();
    for (offset, (item, kind, item_id, class)) in keyed.into_iter().enumerate() {
        assert_eq!(item.kind(), kind);
        assert_eq!(item.id(), item_id);
        let ordering = item.ordering();
        assert_eq!(ordering.engine_delivery_seq, seq_before + 1 + offset as u64);
        assert_eq!(ordering.priority_class, class);
        assert_eq!(ordering.source_seq, view.delivery_seq);
        assert_eq!(ordering.stable_id, item_id);
        if let Some(previous) = &previous {
            assert!(
                ordering > previous,
                "{item_id} sorts after the link before it"
            );
        }
        previous = Some(ordering.clone());
        assert_eq!(item.semantic_fingerprint().len(), 64);
        fingerprints.insert(item.semantic_fingerprint().to_string());
    }
    assert_eq!(fingerprints.len(), 1, "one decision, one fingerprint");

    // The tape: the arm a root naming the read set; the draft's links the
    // same three items, root first, each the parent of the next, and they
    // assemble into exactly the draft's prefix.
    assert_eq!(
        arm.link_id,
        format!("CANDIDATE_TRANSITION:entry-arm:{id}@{decided_at}")
    );
    assert_eq!(arm.parent, None);
    assert_eq!(arm.market_fact_ids, decision.market_fact_ids());
    let link_ids: Vec<&str> = draft
        .links
        .iter()
        .map(|link| link.link_id.as_str())
        .collect();
    assert_eq!(
        link_ids,
        [
            format!("CANDIDATE_TRANSITION:{id}@{decided_at}"),
            format!("SCENARIO_REVISION:SCN-1@1@{decided_at}"),
            format!("ENTRY_PM_INTENT:{entry_decision_id}"),
        ]
    );
    let parents: Vec<Option<&str>> = draft
        .links
        .iter()
        .map(|link| link.parent.as_deref())
        .collect();
    assert_eq!(parents, [None, Some(link_ids[0]), Some(link_ids[1])]);
    assert!(
        tape_links(&outputs).iter().all(|link| link.after.is_none()),
        "a scan link follows nothing but its parent"
    );
    assert_eq!(draft.links[0].market_fact_ids, decision.market_fact_ids());
    assert!(
        draft.links[1..]
            .iter()
            .all(|link| link.market_fact_ids.is_empty())
    );
    for (link, kind) in draft.links.iter().zip([
        StepKind::CandidateTransition,
        StepKind::ScenarioRevision,
        StepKind::EntryPmIntent,
    ]) {
        assert_eq!(Some(&link.item), decision.item(kind), "{kind}");
    }
    assert_eq!(
        assemble_paths(&draft.links).expect("assemble"),
        std::slice::from_ref(decision)
    );
    // With the arm, two paths in tail order: the arm's, then the entry's.
    let paths = logged_paths(tape_links(&outputs));
    assert_eq!(paths.len(), 2);
    assert_eq!(path_ids(&paths[0]), [arm.item.id()]);
    assert_eq!(paths[0].market_fact_ids(), decision.market_fact_ids());
    assert_eq!(&paths[1], decision);
    assert_eq!(tails(&paths), [seq_before + 1, seq_before + 4]);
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
/// and `M30` never observed — the daily and weekly history is in the store,
/// but no fact of either lane has reached common truth — a breakout decides
/// nothing: `DATA_NOT_READY` naming what blocked, no step taken. Warming the
/// four lanes makes the same breakout trigger on the view that completes the
/// last one, and not before.
#[test]
fn every_required_capability_gates_the_decision() {
    let mut world = World::new(&s04_only(RuntimeState::Active));
    world.warm(WARMUP);
    let last = bar_end(WARMUP);
    assert!(world.warm_lanes(&[Lane::Zones], last + MINUTE).0.is_empty());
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

    // The same breakout bar stays the latest while the four lanes warm: the
    // last `M30` bar is the one that completes them.
    let from = bar_end(WARMUP + 1) + MINUTE;
    let (outputs, completing) = world.warm_lanes(&[Lane::D1, Lane::W1, Lane::H1, Lane::M30], from);
    let (_, draft) = arm_and_trigger(&outputs, &id);
    assert_eq!(completing, from + (2 + 2 + 2 * (WARMUP + 1) - 1) * MICRO);
    assert_eq!(
        draft.pin.entry_decision_id(),
        format!("entry:{id}@{completing}")
    );
    assert_eq!(world.entry(&id), Some(EntryState::Triggered));
}

/// A bar lane is warm when the store holds `warmup_bars` completed bars of
/// it, backfilled history included (C11): 198 daily bars backfilled and one
/// served by common truth hold the gate cold — `OHLCV.D1=MISSING` while the
/// view calls the lane `HEALTHY` — and one more bar of history, backfilled
/// with nothing else changed, makes the next view decide.
#[test]
fn a_bar_lane_is_warm_from_its_backfilled_history() {
    let short = Store {
        d1_history: HISTORY - 2,
        ..STORE
    };
    let (mut world, id, _) = ready_world_in(
        World::with(&s04_only(RuntimeState::Active), short),
        WARMUP,
        far,
        Some(Family::F02BreakoutContinuation),
        s04_facts,
    );
    let d1 = CapabilityId("OHLCV.D1".into());
    assert_eq!(
        world.bars.completed_len(INSTRUMENT, Timeframe::D1),
        HISTORY - 1
    );

    let ingested = world.ingest(breakout_bar(WARMUP + 1));
    let (view, at) = &ingested[0];
    assert_eq!(view.capabilities[&d1].quality, Quality::Healthy);
    let outputs = world
        .scan
        .on_view(view, &world.bars, &mut world.seq, *at)
        .expect("scanned");
    assert_eq!(outputs.len(), 1);
    let row = no_trade(&outputs[0]);
    assert_eq!(row.reasons(), [NoTradeReason::DataNotReady]);
    assert_eq!(row.data_quality(), Quality::Missing);
    assert_eq!(
        row.missing_condition(),
        Some("blocked required capabilities: OHLCV.D1=MISSING")
    );
    assert_eq!(world.entry(&id), Some(EntryState::Watch));

    // The 200th daily bar: one session older than the oldest held.
    let calendar = world.truth.calendar_handle(MarketId::Kr);
    let older = history_ends(
        calendar.as_ref(),
        Timeframe::D1,
        D1_DELIVERED[0],
        HISTORY - 1,
    )[0];
    assert_eq!(
        world
            .bars
            .admit(&d1, &closed_bar("kr-d1", older, older), older),
        Ok(Admitted::Appended)
    );
    assert_eq!(world.bars.completed_len(INSTRUMENT, Timeframe::D1), HISTORY);
    let later = world.deliver(zones(bar_end(WARMUP + 1) + MINUTE));
    let (_, draft) = arm_and_trigger(&later, &id);
    assert_eq!(draft.candidate_id, id);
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
        [ScanOutput::Armed { .. }, ScanOutput::EntryIntent(_)]
    ));
    assert_eq!(world.seq, 4);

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
    assert_eq!(world.seq, 4, "the timer issues no ordering key");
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

/// An arm that did not trigger is stamped alone — `[Armed, NoTrade]`, the arm
/// first — and arm, disarm, arm again at one scenario revision gives two arm
/// links with ids of their own, each carrying its decision instant: the run's
/// links assemble, one path per arm and the entry's last.
#[test]
fn an_arm_after_a_disarm_is_a_link_of_its_own() {
    let (mut world, id, _) = ready_world(&s04_only(RuntimeState::Active), WARMUP, far);
    let first = world.deliver(arming_bar(WARMUP + 1));
    assert_eq!(first.len(), 2, "{first:?}");
    let first_arm = armed(&first[0], &id).clone();
    let first_at = bar_end(WARMUP + 1) + NS;
    assert_eq!(first_arm.item.id(), format!("entry-arm:{id}@{first_at}"));
    assert_eq!(first_arm.item.ordering().engine_delivery_seq, 1);
    let row = no_trade(&first[1]);
    assert_eq!(row.reasons(), [NoTradeReason::EntryNotTriggered]);
    assert_eq!(
        row.missing_condition(),
        Some("entry.can_trigger: close > zone_hi AND volume > 0")
    );
    assert_eq!(world.entry(&id), Some(EntryState::Armed));

    // The arm condition stops holding: back to WATCH, on the reason already
    // written, stamping nothing.
    assert!(world.deliver(flat_bar(WARMUP + 2, 100)).is_empty());
    assert_eq!(world.entry(&id), Some(EntryState::Watch));
    assert_eq!(world.seq, 1);

    let second = world.deliver(breakout_bar(WARMUP + 3));
    let (second_arm, draft) = arm_and_trigger(&second, &id);
    let second_at = bar_end(WARMUP + 3) + NS;
    assert_eq!(second_arm.item.id(), format!("entry-arm:{id}@{second_at}"));
    assert_ne!(second_arm.link_id, first_arm.link_id);
    let mut links = vec![first_arm.clone()];
    links.extend(tape_links(&second));
    let paths = logged_paths(links);
    assert_eq!(paths.len(), 3);
    assert_eq!(path_ids(&paths[0]), [first_arm.item.id()]);
    assert_eq!(path_ids(&paths[1]), [second_arm.item.id()]);
    assert_eq!(&paths[2], &draft.decision);
    assert_eq!(tails(&paths), [1, 2, 5]);
}

// ── after the trigger ───────────────────────────────────────────────────────

/// From `TRIGGERED` on, capital and execution move the entry through the
/// scan, each move the kernel's and each refusal by the kernel's code:
/// `TRIGGERED → ORDER_PENDING` under the persisted intent (idempotent under
/// it, `INTENT_CONFLICT` under another), then `ORDER_PENDING → ACTIVE` on the
/// first fill, after the scenario's expiry as well. The scan neither steps nor
/// expires an ordered or active candidate: views and the timer past the
/// expiry leave it where it is.
#[test]
fn an_ordered_entry_becomes_active_and_the_scan_leaves_it_alone() {
    let expiry_of = |ready_at: i64| ready_at + 2 * HOUR;
    let (mut world, id, ready_at) = ready_world(&s04_only(RuntimeState::Active), WARMUP, expiry_of);
    let expiry = expiry_of(ready_at);
    arm_and_trigger(&world.deliver(breakout_bar(WARMUP + 1)), &id);
    let triggered_at = bar_end(WARMUP + 1) + NS;
    let revision = world.scan.candidates().get(&id).expect("record").revision();

    // Refused by the kernel, by its codes, changing nothing.
    let snapshot = world.scan.snapshot();
    let at = pit(triggered_at);
    let refusals = [
        (world.scan.mark_active(&id, at), "ENTRY_STATE_MISMATCH"),
        (
            world.scan.release_order(&id, "ORDER_UNFILLED", at),
            "ENTRY_STATE_MISMATCH",
        ),
        (world.scan.mark_ordered(&id, " ", at), "BLANK_INTENT"),
        (world.scan.release_trigger(&id, " ", at), "BLANK_WHY_NOT"),
        (
            world.scan.mark_ordered(&id, "int-1", pit(triggered_at - 1)),
            "INSTANT_REGRESSION",
        ),
    ];
    for (result, code) in refusals {
        assert_eq!(result.map_err(|error| error.code()).err(), Some(code));
    }
    assert_eq!(world.scan.snapshot(), snapshot);

    let ordered = world.scan.mark_ordered(&id, "int-1", at).expect("ordered");
    assert_eq!(
        (ordered.from, ordered.to, ordered.at_ns, ordered.revision),
        (
            EntryState::Triggered,
            EntryState::OrderPending,
            triggered_at,
            revision + 1
        )
    );
    let mark = OrderMark {
        intent_id: "int-1".to_string(),
        at_ns: triggered_at,
    };
    assert_eq!(
        world.scan.candidates().get(&id).expect("record").order(),
        Some(&mark)
    );
    // The same intent again is the move as recorded; another intent is not.
    let snapshot = world.scan.snapshot();
    assert_eq!(
        world
            .scan
            .mark_ordered(&id, "int-1", pit(triggered_at + MINUTE))
            .expect("idempotent"),
        ordered
    );
    assert_eq!(
        world
            .scan
            .mark_ordered(&id, "int-2", pit(triggered_at + MINUTE))
            .unwrap_err()
            .code(),
        "INTENT_CONFLICT"
    );
    assert_eq!(world.scan.snapshot(), snapshot);

    // No view steps it; past the expiry, neither a view nor the timer
    // expires it.
    assert!(world.deliver(breakout_bar(WARMUP + 2)).is_empty());
    assert!(world.deliver(zones(expiry)).is_empty());
    assert!(
        world
            .scan
            .on_timer(pit(expiry + MINUTE), world.seq)
            .expect("timer")
            .is_empty()
    );
    assert_eq!(world.entry(&id), Some(EntryState::OrderPending));

    // The fill arrives after the expiry: an order placed before it may fill.
    let filled_at = expiry + 2 * MINUTE;
    let active_move = world.scan.mark_active(&id, pit(filled_at)).expect("filled");
    assert_eq!(
        (active_move.from, active_move.to, active_move.at_ns),
        (EntryState::OrderPending, EntryState::Active, filled_at)
    );
    let record = world.scan.candidates().get(&id).expect("record");
    assert_eq!(record.entry(), Some(EntryState::Active));
    assert_eq!(record.order(), Some(&mark));
    assert!(record.is_open());
    assert_eq!(
        world
            .scan
            .mark_active(&id, pit(filled_at))
            .unwrap_err()
            .code(),
        "ENTRY_STATE_MISMATCH"
    );
    assert!(world.deliver(zones(filled_at + MINUTE)).is_empty());
    assert!(
        world
            .scan
            .on_timer(pit(filled_at + 2 * MINUTE), world.seq)
            .expect("timer")
            .is_empty()
    );
    assert_eq!(world.entry(&id), Some(EntryState::Active));
}

/// An order is placed on a live scenario only: one ns before the expiry the
/// entry is ordered, at the expiry the kernel refuses (`ALREADY_EXPIRED`),
/// and once the TTL has closed the candidate the move finds it closed.
#[test]
fn an_order_at_or_after_the_expiry_is_refused() {
    let expiry_of = |ready_at: i64| ready_at + 2 * HOUR;
    for (offset, expected) in [
        (-1, Ok(EntryState::OrderPending)),
        (0, Err("ALREADY_EXPIRED")),
    ] {
        let (mut world, id, ready_at) =
            ready_world(&s04_only(RuntimeState::Active), WARMUP, expiry_of);
        arm_and_trigger(&world.deliver(breakout_bar(WARMUP + 1)), &id);
        let result = world
            .scan
            .mark_ordered(&id, "int-1", pit(expiry_of(ready_at) + offset));
        assert_eq!(
            result.map(|moved| moved.to).map_err(|error| error.code()),
            expected,
            "offset {offset}"
        );
    }

    let (mut world, id, ready_at) = ready_world(&s04_only(RuntimeState::Active), WARMUP, expiry_of);
    arm_and_trigger(&world.deliver(breakout_bar(WARMUP + 1)), &id);
    let expiry = expiry_of(ready_at);
    let closed = world.scan.on_timer(pit(expiry), world.seq).expect("timer");
    assert_eq!(no_trade(&closed[0]).reasons(), [NoTradeReason::Expired]);
    assert_eq!(
        world
            .scan
            .mark_ordered(&id, "int-1", pit(expiry))
            .unwrap_err()
            .code(),
        "CANDIDATE_CLOSED"
    );
}

/// Capital refuses the entry: `release_trigger` takes it back to `WATCH`
/// with the refusal as its why_not marker, and a later view on which the
/// guards still hold arms and triggers again — a new decision whose links
/// share no id with the first one's. An order that ended unfilled
/// (`release_order`) is the same: back to `WATCH` without its intent, and the
/// next decision is a third one. The run's twelve links assemble into six
/// paths.
#[test]
fn a_released_entry_fires_again_on_a_later_view_with_links_of_its_own() {
    let (mut world, id, _) = ready_world(&s04_only(RuntimeState::Active), WARMUP, far);
    let ingested = world.ingest(breakout_bar(WARMUP + 1));
    let (view, at) = &ingested[0];
    let first = world
        .scan
        .on_view(view, &world.bars, &mut world.seq, *at)
        .expect("scanned");
    let first_at = at.decision_at_ns();
    arm_and_trigger(&first, &id);
    let released = world
        .scan
        .release_trigger(&id, "CAPITAL_DENY", *at)
        .expect("released");
    assert_eq!(
        (released.from, released.to),
        (EntryState::Triggered, EntryState::Watch)
    );
    assert_eq!(world.why_not(&id).as_deref(), Some("CAPITAL_DENY"));

    // The view that fired it, scanned again: the decision already taken, not
    // a retry of the released trigger.
    let snapshot = world.scan.snapshot();
    assert!(
        world
            .scan
            .on_view(view, &world.bars, &mut world.seq, *at)
            .expect("scanned")
            .is_empty()
    );
    assert_eq!(world.scan.snapshot(), snapshot);
    assert_eq!(world.entry(&id), Some(EntryState::Watch));

    // A later view, the breakout bar still the latest: a second decision.
    let second_at = first_at + MINUTE;
    let second = world.deliver(zones(second_at));
    let (_, second_draft) = arm_and_trigger(&second, &id);
    assert_eq!(
        second_draft.pin.entry_decision_id(),
        format!("entry:{id}@{second_at}")
    );
    world
        .scan
        .mark_ordered(&id, "int-2", pit(second_at))
        .expect("ordered");
    let unfilled_at = second_at + MINUTE;
    let released = world
        .scan
        .release_order(&id, "ORDER_UNFILLED", pit(unfilled_at))
        .expect("released");
    assert_eq!(
        (released.from, released.to),
        (EntryState::OrderPending, EntryState::Watch)
    );
    let record = world.scan.candidates().get(&id).expect("record");
    assert_eq!(record.order(), None);
    assert_eq!(record.last_why_not(), Some("ORDER_UNFILLED"));

    let third = world.deliver(zones(unfilled_at + MINUTE));
    arm_and_trigger(&third, &id);

    let mut links = tape_links(&first);
    links.extend(tape_links(&second));
    links.extend(tape_links(&third));
    assert_eq!(links.len(), 12);
    let ids: BTreeSet<&str> = links.iter().map(|link| link.link_id.as_str()).collect();
    assert_eq!(ids.len(), 12, "every link id once");
    let paths = logged_paths(links);
    assert_eq!(paths.len(), 6);
    assert_eq!(tails(&paths), [1, 4, 5, 8, 9, 12]);
}

/// 정민님 §19 ④ (2026-10-13): a trigger released under `WATCH_BELOW_THRESHOLD` (the card scored
/// under the threshold) waits on the watch list — the next fire's draft notes
/// `watch_promoted_on_rescore`, read before the trigger clears the marker (the planner states it
/// on the capital link of a card that clears) — and a watched candidate that expires says
/// `watch:DROPPED`. A first fire notes nothing. A wait between keeps it on the list (A4: the
/// marker keeps the watch as its prefix, `WATCH_BELOW_THRESHOLD:<wait>`).
#[test]
fn a_watched_candidate_is_noted_on_its_rescore_and_dropped_on_expiry() {
    let (mut world, id, _) = ready_world(&s04_only(RuntimeState::Active), WARMUP, far);
    let ingested = world.ingest(breakout_bar(WARMUP + 1));
    let (view, at) = &ingested[0];
    let first = world
        .scan
        .on_view(view, &world.bars, &mut world.seq, *at)
        .expect("scanned");
    let (_, first_draft) = arm_and_trigger(&first, &id);
    assert!(first_draft.notes.is_empty(), "{:?}", first_draft.notes);
    world
        .scan
        .release_trigger(&id, "WATCH_BELOW_THRESHOLD", *at)
        .expect("released");
    let again_at = at.decision_at_ns() + MINUTE;
    let again = world.deliver(zones(again_at));
    let (_, again_draft) = arm_and_trigger(&again, &id);
    assert!(
        again_draft
            .notes
            .contains(&("watch_promoted_on_rescore", 1)),
        "{:?}",
        again_draft.notes
    );

    let expiry_of = |ready_at: i64| ready_at + 2 * HOUR;
    let (mut world, id, ready_at) = ready_world(&s04_only(RuntimeState::Active), WARMUP, expiry_of);
    let ingested = world.ingest(breakout_bar(WARMUP + 1));
    let (view, at) = &ingested[0];
    let fired = world
        .scan
        .on_view(view, &world.bars, &mut world.seq, *at)
        .expect("scanned");
    arm_and_trigger(&fired, &id);
    world
        .scan
        .release_trigger(&id, "WATCH_BELOW_THRESHOLD", *at)
        .expect("released");
    let closed = world
        .scan
        .on_timer(pit(expiry_of(ready_at)), world.seq)
        .expect("timer");
    assert!(
        format!("{closed:?}").contains("watch:DROPPED"),
        "{closed:?}"
    );

    // A wait between (an arming bar on no volume) keeps the candidate on the list: the marker
    // carries the watch as its prefix, and the fire after it is still the watched card's.
    let (mut world, id, _) = ready_world(&s04_only(RuntimeState::Active), WARMUP, far);
    let ingested = world.ingest(breakout_bar(WARMUP + 1));
    let (view, at) = &ingested[0];
    let fired = world
        .scan
        .on_view(view, &world.bars, &mut world.seq, *at)
        .expect("scanned");
    arm_and_trigger(&fired, &id);
    world
        .scan
        .release_trigger(&id, "WATCH_BELOW_THRESHOLD", *at)
        .expect("released");
    let quiet = world.deliver(arming_bar(WARMUP + 2));
    assert!(
        quiet
            .iter()
            .all(|output| !matches!(output, ScanOutput::EntryIntent(_))),
        "{quiet:?}"
    );
    let marker = world
        .scan
        .candidates()
        .get(&id)
        .and_then(|record| record.last_why_not().map(str::to_owned));
    assert!(
        marker
            .as_deref()
            .is_some_and(|marker| marker.starts_with("WATCH_BELOW_THRESHOLD:")),
        "{marker:?}"
    );
    let again = world.deliver(breakout_bar(WARMUP + 3));
    let draft = again
        .iter()
        .find(|output| matches!(output, ScanOutput::EntryIntent(_)))
        .map(entry_intent)
        .unwrap_or_else(|| panic!("the watched candidate fires again: {again:?}"));
    assert!(
        draft.notes.contains(&("watch_promoted_on_rescore", 1)),
        "{:?}",
        draft.notes
    );
}

/// G2 strategy audit L6: a weak story's accumulation pair (`g19c3`) is released under its own mark,
/// `WATCH_STORY_WEAK` — on the watch list as a score refusal is, the mark kept through a wait
/// (`WATCH_STORY_WEAK:<wait>`, never the score threshold's), the next fire noted as a rescore.
#[test]
fn a_weak_storys_watch_keeps_its_own_mark() {
    let (mut world, id, _) = ready_world(&s04_only(RuntimeState::Active), WARMUP, far);
    let ingested = world.ingest(breakout_bar(WARMUP + 1));
    let (view, at) = &ingested[0];
    let fired = world
        .scan
        .on_view(view, &world.bars, &mut world.seq, *at)
        .expect("scanned");
    arm_and_trigger(&fired, &id);
    world
        .scan
        .release_trigger(&id, "WATCH_STORY_WEAK", *at)
        .expect("released");
    let quiet = world.deliver(arming_bar(WARMUP + 2));
    assert!(
        quiet
            .iter()
            .all(|output| !matches!(output, ScanOutput::EntryIntent(_))),
        "{quiet:?}"
    );
    let marker = world
        .scan
        .candidates()
        .get(&id)
        .and_then(|record| record.last_why_not().map(str::to_owned));
    assert!(
        marker
            .as_deref()
            .is_some_and(|marker| marker.starts_with("WATCH_STORY_WEAK:")),
        "{marker:?}"
    );
    let again = world.deliver(breakout_bar(WARMUP + 3));
    let draft = again
        .iter()
        .find(|output| matches!(output, ScanOutput::EntryIntent(_)))
        .map(entry_intent)
        .unwrap_or_else(|| panic!("the watched candidate fires again: {again:?}"));
    assert!(
        draft.notes.contains(&("watch_promoted_on_rescore", 1)),
        "{:?}",
        draft.notes
    );
}

/// An `ORDER_PENDING` candidate survives a restore with its order intent: the
/// restored scan leaves it alone past the expiry exactly as the running one
/// does, and execution's `mark_active` finds it where it was.
#[test]
fn an_ordered_candidate_survives_a_restore() {
    let set = s04_only(RuntimeState::Active);
    let expiry_of = |ready_at: i64| ready_at + 2 * HOUR;
    let (mut world, id, ready_at) = ready_world(&set, WARMUP, expiry_of);
    arm_and_trigger(&world.deliver(breakout_bar(WARMUP + 1)), &id);
    let ordered_at = bar_end(WARMUP + 1) + NS;
    world
        .scan
        .mark_ordered(&id, "int-1", pit(ordered_at))
        .expect("ordered");

    let json = serde_json::to_string(&world.scan.snapshot()).expect("serialize");
    let mut resumed = World::new(&set);
    resumed.replay(&world.journal.clone());
    let snapshot: ScanSnapshot = serde_json::from_str(&json).expect("parse");
    resumed.seq = snapshot.issued_seq;
    resumed.scan = ScanRuntime::restore(&set, &capability::builtin(), snapshot).expect("restore");
    let record = resumed.scan.candidates().get(&id).expect("kept");
    assert_eq!(record.entry(), Some(EntryState::OrderPending));
    assert_eq!(
        record.order(),
        Some(&OrderMark {
            intent_id: "int-1".to_string(),
            at_ns: ordered_at,
        })
    );

    let expiry = expiry_of(ready_at);
    for fact in [breakout_bar(WARMUP + 2), zones(expiry)] {
        let continuous = world.deliver(fact.clone());
        assert!(continuous.is_empty());
        assert_eq!(resumed.deliver(fact), continuous);
    }
    for scan in [&mut world.scan, &mut resumed.scan] {
        assert!(
            scan.on_timer(pit(expiry + MINUTE), 4)
                .expect("timer")
                .is_empty()
        );
    }
    let filled_at = expiry + 2 * MINUTE;
    let moved: EntryMove = resumed
        .scan
        .mark_active(&id, pit(filled_at))
        .expect("filled");
    assert_eq!(
        world.scan.mark_active(&id, pit(filled_at)).expect("filled"),
        moved
    );
    assert_eq!(resumed.scan.snapshot(), world.scan.snapshot());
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

/// An invalidation writes a `THESIS_INVALIDATED` row — a policy
/// counterfactual naming the invalidation guard, with what the decision read
/// and the worst slot quality — and then closes the candidate with the same
/// evidence, from `WATCH` and from `ARMED` alike, stamping no tape link. The
/// close is the candidate's last row: later bars write nothing for it, and the
/// row is one fact in the no-trade memory however often it is replayed.
#[test]
fn an_invalidation_writes_its_row_then_closes_the_candidate() {
    for (state, arming) in [(EntryState::Watch, false), (EntryState::Armed, true)] {
        let (mut world, id, _) = ready_world(&s04_only(RuntimeState::Active), WARMUP, far);
        let mut bar = WARMUP + 1;
        if arming {
            let outputs = world.deliver(arming_bar(bar));
            armed(&outputs[0], &id);
            bar += 1;
        }
        assert_eq!(world.entry(&id), Some(state));
        let seq = world.seq;
        let outputs = world.deliver(flat_bar(bar, 90));
        assert_eq!(outputs.len(), 2, "{state}: {outputs:?}");
        let row = no_trade(&outputs[0]);
        assert_eq!(row.reasons(), [NoTradeReason::ThesisInvalidated], "{state}");
        assert_eq!(row.counterfactual(), Counterfactual::Policy, "{state}");
        assert_eq!(
            row.missing_condition(),
            Some("entry.invalidate: close < zone_lo"),
            "{state}"
        );
        assert_eq!(row.data_quality(), Quality::Healthy, "{state}");
        assert_eq!(row.candidate_id(), &id, "{state}");
        let decided_at = bar_end(bar) + NS;
        assert_eq!(row.decided_at_ns(), decided_at, "{state}");
        assert_eq!(row.strategy_package().strategy_package_id(), S04);
        assert_eq!(
            row.strategy_package().package_hash(),
            S04_PACKAGE.compiled.package_hash
        );
        assert!(row.evidence_refs()[0].starts_with("read_set:"), "{state}");
        assert_eq!(read_routes(row.evidence_refs()), READ_ROUTES, "{state}");
        assert!(
            row.evidence_refs()[3]
                .starts_with(&format!("fact:kr-m15:{INSTRUMENT}:{}:0:", bar_end(bar))),
            "{state}"
        );
        assert_eq!(
            outputs[1],
            ScanOutput::CandidateClosed {
                id: id.clone(),
                why: CandidateTerminalReason::ThesisInvalidated,
                evidence_refs: row.evidence_refs().to_vec(),
            },
            "{state}"
        );
        assert_eq!(world.seq, seq, "{state}: an invalidation stamps no link");
        let record = world.scan.candidates().get(&id).expect("record");
        assert_eq!(
            record.terminal(),
            Some((CandidateTerminalReason::ThesisInvalidated, decided_at)),
            "{state}"
        );
        assert_eq!(record.last_why_not(), Some("THESIS_INVALIDATED"), "{state}");

        // Closed: neither another invalidating bar nor a breakout writes a
        // second row.
        assert!(world.deliver(flat_bar(bar + 1, 90)).is_empty(), "{state}");
        assert!(world.deliver(breakout_bar(bar + 2)).is_empty(), "{state}");
        let mut memory = NoTradeMemory::new();
        memory.record(row.clone()).expect("recorded");
        memory.record(row.clone()).expect("idempotent");
        assert_eq!(memory.len(), 1, "{state}");
    }
}

/// A scan restored in a new process invalidates exactly as the one that
/// never stopped: the same row, the same close.
#[test]
fn a_restored_scan_invalidates_like_the_continuous_one() {
    let set = s04_only(RuntimeState::Active);
    let (mut world, id, ready_at) = ready_world(&set, WARMUP, far);
    assert_eq!(world.deliver(zones(ready_at + MINUTE)).len(), 1);
    let json = serde_json::to_string(&world.scan.snapshot()).expect("serialize");
    let mut resumed = World::new(&set);
    resumed.replay(&world.journal.clone());
    let snapshot: ScanSnapshot = serde_json::from_str(&json).expect("parse");
    resumed.seq = snapshot.issued_seq;
    resumed.scan = ScanRuntime::restore(&set, &capability::builtin(), snapshot).expect("restore");

    let invalidating = flat_bar(WARMUP + 1, 90);
    let continuous = world.deliver(invalidating.clone());
    assert_eq!(
        no_trade(&continuous[0]).reasons(),
        [NoTradeReason::ThesisInvalidated]
    );
    assert_eq!(resumed.deliver(invalidating), continuous);
    assert_eq!(resumed.scan.snapshot(), world.scan.snapshot());
    assert!(
        !resumed
            .scan
            .candidates()
            .get(&id)
            .expect("record")
            .is_open()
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
        [ScanOutput::Armed { .. }, ScanOutput::EntryIntent(_)]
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
        [ScanOutput::Armed { .. }, ScanOutput::EntryIntent(_)]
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
        [ScanOutput::Armed { .. }, ScanOutput::EntryIntent(_)]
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
/// canonical S04 guards read inputs no producer serves; the packages beside
/// them run — ACC too, although its guard bars are `D1`: whether a bar store
/// can hold them is the store's answer, per view
/// (`a_calendar_bounded_trigger_is_the_bar_stores_to_answer`). A capability
/// registry that has drifted isolates only the package that reads what it
/// lost.
#[test]
fn packages_that_cannot_decide_are_isolated_when_the_scan_loads() {
    let set = active(vec![
        (S04, canonical_s04_member()),
        (ACC, member(&ACC_PACKAGE, RuntimeState::Active)),
        (TWIN, member(&TWIN_PACKAGE, RuntimeState::Active)),
    ]);
    let mut world = World::new(&set);
    let not_ready = world.scan.not_ready().clone();
    assert_eq!(not_ready.keys().collect::<Vec<_>>(), [S04]);
    assert!(
        not_ready[S04].starts_with("IN_GUARD: "),
        "{}",
        not_ready[S04]
    );
    assert_eq!(
        world.signal(S04, Horizon::Days, base()),
        [ScanOutput::PackageNotReady {
            strategy_id: S04.to_string(),
            error: not_ready[S04].clone(),
        }]
    );
    assert!(world.signal(ACC, Horizon::Months, base()).is_empty());
    assert!(world.signal(TWIN, Horizon::Days, base()).is_empty());
    let open = world.open_candidates();
    let mut owners: Vec<&str> = open.iter().map(CandidateId::strategy_id).collect();
    owners.sort_unstable();
    assert_eq!(owners, [ACC, TWIN]);

    let both = active(vec![
        (S04, member(&S04_PACKAGE, RuntimeState::Active)),
        (ACC, member(&ACC_PACKAGE, RuntimeState::Active)),
    ]);
    let drifted = ScanRuntime::new(&both, &CapabilityRegistry::default())
        .expect("isolation never fails the runtime");
    assert_eq!(drifted.not_ready().keys().collect::<Vec<_>>(), [ACC]);
    assert!(drifted.not_ready()[ACC].starts_with("IN_GUARD: "));
}

/// The canonical ACC loads and steps: its guards compile against the
/// ACCUMULATE bindings, its candidate is kept, and with its bars warm its
/// decision waits `DATA_NOT_READY` on exactly what nothing publishes here —
/// the benchmark gate this world does not derive, the four ACCUMULATE
/// capabilities no producer publishes (`composition/derive_acc.rs`) and the
/// trading-day axis — never arming on a default value.
#[test]
fn the_canonical_acc_steps_and_waits_on_what_nothing_publishes() {
    let canonical = verified(&lf(include_str!(
        "../../../strategies/packages/ACC_HIDDEN_GEM/1.0.0/strategy.toml"
    )));
    let mut world = World::new(&active(vec![(
        ACC,
        member(&canonical, RuntimeState::Active),
    )]));
    assert!(
        world.scan.not_ready().is_empty(),
        "{:?}",
        world.scan.not_ready()
    );
    world.warm(WARMUP);
    let last = bar_end(WARMUP);
    assert!(
        world
            .warm_lanes(&[Lane::D1, Lane::W1], last + MINUTE)
            .0
            .is_empty()
    );
    assert!(
        world
            .signal(ACC, Horizon::Months, last + 2 * MINUTE)
            .is_empty()
    );
    let id = world.open_candidates()[0].clone();
    let ready_at = last + 3 * MINUTE;
    assert!(world.deliver(zones(ready_at)).is_empty());
    world
        .scan
        .on_scenario_facts(
            &id,
            ScenarioFacts {
                scenario_id: "SCN-ACC".to_string(),
                entry_price: price(100),
                stop_price: None,
                target_price: Some(price(150)),
                expiry_at_ns: far(ready_at),
                structure_floor: None,
                ladder_legs: Vec::new(),
                anchor_observed_at_ns: None,
                support: None,
            },
            pit(ready_at),
        )
        .expect("scenario ready");

    let outputs = world.deliver(zones(ready_at + MINUTE));
    assert_eq!(outputs.len(), 1);
    let row = no_trade(&outputs[0]);
    assert_eq!(row.reasons(), [NoTradeReason::DataNotReady]);
    assert_eq!(
        row.missing_condition(),
        Some(
            "blocked required capabilities: BENCHMARK.MA50_MA200=MISSING, \
             HIDDEN_GEM.GRADE=MISSING, PROMOTION.SWING_TO_ACCUMULATE=MISSING, \
             ACCUMULATION.TRANCHE_DUE=MISSING, THESIS.INVALIDATION=MISSING, \
             CALENDAR.TRADING_DAYS=MISSING"
        )
    );
    let record = world.scan.candidates().get(&id).expect("record");
    assert_eq!(record.entry(), Some(EntryState::Watch));
    assert_eq!(record.last_step_at_ns(), None, "no step was taken");
}

/// A package whose guard bars the bar store cannot serve — `M30`, for which
/// no capacity is stated — is not ready for the view: its decisions are
/// discarded and its candidates marked, while its expiries still apply and
/// the package beside it decides. Both packages' `M30` requirements take no
/// warmup here, so the gate passes the lane on the view's own quality and the
/// question reaches the store (with one the lane would stay cold, C11).
#[test]
fn a_package_the_bar_store_cannot_serve_is_isolated_and_its_expiries_still_apply() {
    let no_m30_warmup = |mut grafted: ActiveMember| {
        for requirement in &mut grafted.verified.compiled.frozen.ir.data_contract.required {
            if requirement.capability.as_str() == "OHLCV.M30" {
                requirement.warmup_bars = 0;
            }
        }
        grafted
    };
    let set = active(vec![
        (
            S04,
            no_m30_warmup(member(&S04_PACKAGE, RuntimeState::Active)),
        ),
        (
            M30_TWIN,
            no_m30_warmup(member(&M30_PACKAGE, RuntimeState::Active)),
        ),
    ]);
    let mut world = World::with(
        &set,
        Store {
            m30: false,
            ..STORE
        },
    );
    world.warm(WARMUP);
    let last = bar_end(WARMUP);
    assert!(world.warm_lanes(&CONTEXT, last + MINUTE).0.is_empty());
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

/// A package whose guard bars are calendar-bounded (`D1`) loads like any
/// other and decides on the store's daily bars: the view's latest daily fact
/// is the store's latest daily bar — Tuesday's close, on 200 bars of
/// backfill — and its guards read that bar's close. A store given no calendar
/// measures no age (C12): every capability of the view is of unknown age and
/// the gate holds them all `MISSING`.
#[test]
fn a_calendar_bounded_trigger_is_the_bar_stores_to_answer() {
    let set = active(vec![(D1_TWIN, member(&D1_PACKAGE, RuntimeState::Active))]);
    let mut world = World::new(&set);
    assert!(
        world.scan.not_ready().is_empty(),
        "{:?}",
        world.scan.not_ready()
    );
    world.warm(WARMUP);
    let last = bar_end(WARMUP);
    assert!(world.warm_lanes(&CONTEXT, last + MINUTE).0.is_empty());
    world.family(Family::F02BreakoutContinuation, last + MINUTE);
    assert!(
        world
            .signal(D1_TWIN, Horizon::Days, last + 2 * MINUTE)
            .is_empty()
    );
    let id = world.open_candidates()[0].clone();
    let ready_at = last + 3 * MINUTE;
    assert!(world.deliver(zones(ready_at)).is_empty());
    world
        .scan
        .on_scenario_facts(&id, s04_facts(far(ready_at)), pit(ready_at))
        .expect("scenario ready");

    // The store holds the backfill and Tuesday's close, the view's own.
    let calendar = world.truth.calendar_handle(MarketId::Kr);
    let latest = world
        .bars
        .latest_completed(INSTRUMENT, Timeframe::D1)
        .expect("a daily bar");
    assert_eq!(
        latest.provenance.occurred_at_ns,
        close_of(calendar.as_ref(), Timeframe::D1, D1_DELIVERED[1])
    );
    let outputs = world.deliver(zones(ready_at + MINUTE));
    assert_eq!(outputs.len(), 1, "{outputs:?}");
    let row = no_trade(&outputs[0]);
    assert_eq!(row.reasons(), [NoTradeReason::EntryNotTriggered]);
    assert_eq!(row.data_quality(), Quality::Healthy);
    assert_eq!(
        row.missing_condition(),
        Some("entry.can_arm: close > zone_hi")
    );

    // A store given no calendar ages nothing.
    let bare = BarStore::from_capabilities(&capability::builtin())
        .with_capacity(Timeframe::M15, 256)
        .expect("M15 capacity");
    let ingested = world.ingest(zones(ready_at + 2 * MINUTE));
    let (view, at) = &ingested[0];
    let outputs = world
        .scan
        .on_view(view, &bare, &mut world.seq, *at)
        .expect("scanned");
    assert_eq!(outputs.len(), 1, "{outputs:?}");
    let row = no_trade(&outputs[0]);
    assert_eq!(row.reasons(), [NoTradeReason::DataNotReady]);
    assert_eq!(row.data_quality(), Quality::Missing);
    assert_eq!(
        row.missing_condition(),
        Some(
            "blocked required capabilities: OHLCV.D1=MISSING, OHLCV.H1=MISSING, \
             OHLCV.W1=MISSING, OHLCV.M15=MISSING, OHLCV.M30=MISSING, \
             STRUCTURE.ZONES=MISSING"
        )
    );
    assert_eq!(world.entry(&id), Some(EntryState::Watch));
}

/// Guards that refuse to evaluate — a zone price at scale 18 overflows the
/// comparison with a scale-0 close — are the candidate's data wait on that
/// view, never a verdict, and never its package's (§7 F-7, lead 6e 10-14: one
/// candidate's error never blinds the others — the package-wide refusal the tag
/// answered is gone): `DATA_NOT_READY`, the refusal its condition, `UNSUPPORTED`
/// its quality; the marker moves, so the first row after the recovery is
/// written again.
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
    let [ScanOutput::NoTrade(row)] = outputs.as_slice() else {
        panic!("the candidate's data wait, got {outputs:?}");
    };
    assert_eq!(row.reasons(), [NoTradeReason::DataNotReady]);
    assert_eq!(row.data_quality(), Quality::Unsupported);
    let condition = row.missing_condition().expect("the refusal");
    assert!(condition.starts_with("EVAL_REFUSED: "), "{condition}");
    assert!(
        condition.contains("cannot raise its operands to scale 18"),
        "{condition}"
    );
    assert_eq!(world.why_not(&id).as_deref(), Some("DATA_NOT_READY"));
    let record = world.scan.candidates().get(&id).expect("record");
    assert_ne!(
        record.decision().cloned(),
        decided,
        "the view was decided: a wait"
    );
    assert_eq!(record.entry(), Some(EntryState::Watch));

    let again = world.deliver(zones(ready_at + 3 * MINUTE));
    assert_eq!(again.len(), 1, "the reason is written again after recovery");
    assert_eq!(
        no_trade(&again[0]).reasons(),
        [NoTradeReason::EntryNotTriggered]
    );
}

/// W2-8 (84 10-14, lead 6e 10-14 ⑤): a setup input on a candidate whose scope is no pair of
/// its package's discovery rule refuses the package for the view (`SETUP_PAIR_UNKNOWN`) — a
/// package set up wrong does not trade, and no other pair's kernel, nor the primary playbook's,
/// stands in for the missing one. The candidate stays at `WATCH`, marked, nothing decided.
#[test]
fn a_setup_input_on_a_scope_no_pair_names_refuses_the_package() {
    let mut grafted = member(&S04_PACKAGE, RuntimeState::Active);
    grafted.verified.compiled.frozen.ir.entry.can_arm = "setup_arm".to_string();
    let (mut world, id, ready_at) = ready_world(&active(vec![(S04, grafted)]), WARMUP, far);
    let outputs = world.deliver(zones(ready_at + MINUTE));
    let [ScanOutput::PackageNotReady { strategy_id, error }] = outputs.as_slice() else {
        panic!("the package is not ready, got {outputs:?}");
    };
    assert_eq!(strategy_id, S04);
    assert!(
        error.starts_with("SETUP_PAIR_UNKNOWN: setup_arm on "),
        "{error}"
    );
    assert_eq!(world.why_not(&id).as_deref(), Some("PACKAGE_NOT_READY"));
    let record = world.scan.candidates().get(&id).expect("record");
    assert!(record.decision().is_none(), "nothing was decided");
    assert_eq!(record.entry(), Some(EntryState::Watch));
}

/// The producer never emits a key that does not sort after the one before.
/// An arm and a trigger on one view take four sequence values: three left is
/// refused with nothing applied — not even the arm — and four is enough, the
/// last link on `u64::MAX` itself; an arm alone takes one. The same view then
/// scans normally, a sequence below the one issued is refused before anything
/// is decided, and the high-water mark survives a restore.
#[test]
fn a_sequence_that_would_wrap_or_regress_is_refused_with_nothing_applied() {
    let set = s04_only(RuntimeState::Active);
    let (mut world, id, _) = ready_world(&set, WARMUP, far);
    let before = world.scan.snapshot();
    let breakout = world.ingest(breakout_bar(WARMUP + 1));
    let (view, at) = &breakout[0];
    let mut seq = u64::MAX - 3;
    let refused = world
        .scan
        .on_view(view, &world.bars, &mut seq, *at)
        .unwrap_err();
    assert!(matches!(refused, ScanError::SeqExhausted), "{refused}");
    assert_eq!(refused.code(), "SEQ_EXHAUSTED");
    assert_eq!(seq, u64::MAX - 3);
    assert_eq!(world.scan.snapshot(), before);
    assert_eq!(world.entry(&id), Some(EntryState::Watch));

    // Success boundary, in another process: four values left.
    let (mut edge, edge_id, _) = ready_world(&set, WARMUP, far);
    let edge_breakout = edge.ingest(breakout_bar(WARMUP + 1));
    let (edge_view, edge_at) = &edge_breakout[0];
    let mut last = u64::MAX - 4;
    let outputs = edge
        .scan
        .on_view(edge_view, &edge.bars, &mut last, *edge_at)
        .expect("exactly enough");
    let (arm, draft) = arm_and_trigger(&outputs, &edge_id);
    assert_eq!(arm.item.ordering().engine_delivery_seq, u64::MAX - 3);
    assert_eq!(
        draft
            .decision
            .tail_ordering()
            .expect("tail")
            .engine_delivery_seq,
        u64::MAX
    );
    assert_eq!((last, edge.scan.issued_seq()), (u64::MAX, u64::MAX));

    // An arm alone: none left is refused, one is enough.
    for (start, fits) in [(u64::MAX, false), (u64::MAX - 1, true)] {
        let (mut alone, alone_id, _) = ready_world(&set, WARMUP, far);
        let arming = alone.ingest(arming_bar(WARMUP + 1));
        let (view, at) = &arming[0];
        let mut cursor = start;
        let result = alone.scan.on_view(view, &alone.bars, &mut cursor, *at);
        if fits {
            let outputs = result.expect("one value left");
            let link = armed(&outputs[0], &alone_id);
            assert_eq!(link.item.ordering().engine_delivery_seq, u64::MAX);
            assert_eq!(alone.entry(&alone_id), Some(EntryState::Armed));
        } else {
            assert_eq!(result.unwrap_err().code(), "SEQ_EXHAUSTED");
            assert_eq!(cursor, start);
            assert_eq!(alone.entry(&alone_id), Some(EntryState::Watch));
        }
    }

    let outputs = world
        .scan
        .on_view(view, &world.bars, &mut world.seq, *at)
        .expect("scanned");
    arm_and_trigger(&outputs, &id);
    assert_eq!(world.seq, 4);

    // One below what the runtime has issued.
    let later = world.ingest(zones(bar_end(WARMUP + 1) + MINUTE));
    let (view, at) = &later[0];
    let snapshot = world.scan.snapshot();
    assert_eq!(snapshot.issued_seq, 4);
    let mut behind = world.seq - 1;
    let refused = world
        .scan
        .on_view(view, &world.bars, &mut behind, *at)
        .unwrap_err();
    assert_eq!(refused.code(), "SEQ_REGRESSION");
    assert_eq!(behind, 3);
    assert_eq!(world.scan.snapshot(), snapshot);

    // A restored scan keeps the high-water mark.
    let json = serde_json::to_string(&snapshot).expect("serialize");
    let parsed: ScanSnapshot = serde_json::from_str(&json).expect("parse");
    let mut restored = ScanRuntime::restore(&set, &capability::builtin(), parsed).expect("restore");
    assert_eq!(restored.issued_seq(), 4);
    let mut behind = 3;
    assert_eq!(
        restored
            .on_view(view, &world.bars, &mut behind, *at)
            .unwrap_err()
            .code(),
        "SEQ_REGRESSION"
    );
    assert_eq!(
        restored.on_timer(*at, 3).unwrap_err().code(),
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
        [ScanOutput::Armed { .. }, ScanOutput::EntryIntent(_)]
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
    assert!(matches!(
        prompt[1].as_slice(),
        [ScanOutput::Armed { .. }, ScanOutput::EntryIntent(_)]
    ));
    assert_eq!(
        prompt[1], late[1],
        "the same arm and entry intent, link for link"
    );
}

/// A scan restored from its snapshot (through JSON) in a new process — new
/// common truth and a new bar store, rebuilt by replaying the input journal —
/// answers every later view exactly as the process that never stopped: the
/// same rows, the same arm and entry, link for link.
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
    let mut produced = Vec::new();
    for fact in later {
        let continuous = world.deliver(fact.clone());
        assert_eq!(resumed.deliver(fact), continuous);
        produced.extend(continuous);
    }
    assert!(produced.len() >= 2, "the tail decides something");
    assert_eq!(resumed.scan.snapshot(), world.scan.snapshot());
    assert_eq!(resumed.seq, world.seq);
    assert_eq!(resumed.entry(&id), Some(EntryState::Triggered));
    // The tail's links, the same in both processes, assemble: the arm, then
    // the entry.
    let links = tape_links(&produced);
    assert_eq!(links.len(), 4);
    let paths = logged_paths(links);
    assert_eq!(tails(&paths), [1, 4]);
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
        assert!(world.warm_lanes(&CONTEXT, last + MINUTE).0.is_empty());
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
            ScanOutput::Armed { candidate_id, .. } => (candidate_id.strategy_id(), "arm"),
            ScanOutput::EntryIntent(draft) => (draft.candidate_id.strategy_id(), "intent"),
            other => panic!("unexpected {other:?}"),
        })
        .collect();
    assert_eq!(
        owners,
        [
            (S04, "row"),
            (TWIN, "row"),
            (S04, "arm"),
            (S04, "intent"),
            (TWIN, "arm"),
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
    assert_eq!((first_links(&forward[3]), first_links(&forward[5])), (2, 6));

    // One view, two candidates: four paths on one tape, each candidate's arm
    // before its entry and the first candidate's links before the second's,
    // in the order the outputs carry them.
    let paths = logged_paths(tape_links(&forward));
    let roots: Vec<&str> = paths.iter().map(|path| path_ids(path)[0]).collect();
    let decided_at = bar_end(WARMUP + 1) + NS;
    let candidates: Vec<String> = [&forward[2], &forward[4]]
        .into_iter()
        .map(|output| match output {
            ScanOutput::Armed { candidate_id, .. } => candidate_id.as_str().to_string(),
            other => panic!("expected an arm, got {other:?}"),
        })
        .collect();
    assert_eq!(
        roots,
        [
            format!("entry-arm:{}@{decided_at}", candidates[0]),
            format!("{}@{decided_at}", candidates[0]),
            format!("entry-arm:{}@{decided_at}", candidates[1]),
            format!("{}@{decided_at}", candidates[1]),
        ]
    );
    assert_eq!(tails(&paths), [1, 4, 5, 8]);
    assert_eq!(&paths[1], &entry_intent(&forward[3]).decision);
    assert_eq!(&paths[3], &entry_intent(&forward[5]).decision);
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

/// A restore keeps the candidates of every loaded package — an S04 candidate
/// waits under guards that cannot decide, an ACC candidate beside it — and
/// refuses an open candidate whose strategy is absent, loaded at another
/// version, or filed under a broken identity. Families travel in the
/// snapshot, once per instrument.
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
        (S04, canonical_s04_member()),
        (ACC, member(&ACC_PACKAGE, RuntimeState::Active)),
    ]);
    let restored = ScanRuntime::restore(&both, &capability::builtin(), snapshot.clone())
        .expect("S04 is loaded, only not ready");
    assert_eq!(restored.not_ready().keys().collect::<Vec<_>>(), [S04]);
    assert!(restored.not_ready()[S04].starts_with("IN_GUARD: "));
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
        &active(vec![(S04, newer.clone())]),
        &capability::builtin(),
        s04_alone.clone(),
    )
    .err()
    .expect("refused");
    assert_eq!(refused.code(), "ORPHAN_CANDIDATE");
    // FIX-1025 C6(c): the same newer member with the candidate's own version held NO_NEW beside
    // it keeps the candidate, on its own package, idle; the member is the one that steps.
    let mut pair = active(vec![(S04, newer)]);
    pair.held.insert(
        S04_PACKAGE.compiled.package_hash.clone(),
        member(&S04_PACKAGE, RuntimeState::NoNew),
    );
    let kept = ScanRuntime::restore(&pair, &capability::builtin(), s04_alone.clone())
        .expect("the held version owns the candidate");
    assert!(kept.candidates().get(&s04).expect("kept").is_open());
    assert!(kept.not_ready().is_empty(), "{:?}", kept.not_ready());
    let stepping: Vec<(&str, &str)> = kept
        .stepping_packages()
        .map(|(strategy, ir)| (strategy, ir.identity.version.as_str()))
        .collect();
    assert_eq!(stepping, [(S04, "1.1.0")], "only the member discovers");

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

// ── candidate-scoped inputs ─────────────────────────────────────────────────

/// The trigger the candidate-scoped goldens freeze: `level_respect` wants a
/// close at or above `T × 1.001` = 10 010, the invalidation a close under
/// `T × 0.995` = 9 950 once `T` was touched.
const TRIGGER: i64 = 10_000;

/// S04 whose guards read the candidate-scoped inputs — the canonical
/// package's shape — arming on `can_arm`, with no Family gate.
fn scenario_guarded(can_arm: &str) -> ActiveSet {
    let mut grafted = member(&S04_PACKAGE, RuntimeState::Active);
    let entry = &mut grafted.verified.compiled.frozen.ir.entry;
    entry.can_arm = can_arm.to_string();
    entry.can_trigger = "resistance_break AND volume > 0".to_string();
    entry.invalidate = InvalidationGuard::Expression("trigger_level_break_intraday".to_string());
    entry.eligible_families = FamilyGate::NotDeclared;
    active(vec![(S04, grafted)])
}

/// Scenario facts frozen at [`TRIGGER`].
fn trigger_facts(expiry_at_ns: i64) -> ScenarioFacts {
    ScenarioFacts {
        scenario_id: "SCN-T".to_string(),
        entry_price: price(TRIGGER),
        stop_price: Some(price(9_500)),
        target_price: Some(price(12_000)),
        expiry_at_ns,
        structure_floor: None,
        ladder_legs: Vec::new(),
        anchor_observed_at_ns: None,
        support: None,
    }
}

/// A ready world on [`scenario_guarded`]: the candidate is ready three
/// minutes after bar `WARMUP` ended, so bar `WARMUP + 1` began before it.
fn trigger_world(can_arm: &str) -> (World, CandidateId, i64) {
    ready_world_in(
        World::new(&scenario_guarded(can_arm)),
        WARMUP,
        far,
        None,
        trigger_facts,
    )
}

/// The candidate-scoped inputs read the latest trigger bar against the
/// candidate's own trigger: before the trigger is touched the invalidation is
/// `FALSE`, never missing — a close far under it waits `ENTRY_NOT_TRIGGERED`
/// with a healthy quality — and a bar that began before the candidate was
/// ready is not a touch, whatever its high; `level_respect` holds at
/// `T × 1.001` and not one won under; once touched, a close at `T × 0.995`
/// holds and one won under invalidates.
#[test]
fn the_candidate_scoped_inputs_read_the_candidates_own_trigger() {
    let (mut world, id, ready_at) = trigger_world("level_respect");
    assert!(bar_end(WARMUP) < ready_at && ready_at < bar_end(WARMUP + 1));

    // Bar 201 began before the candidate was ready: its high at the trigger
    // is no touch, so its close under T × 0.995 invalidates nothing.
    let first = world.deliver(bar_fact(WARMUP + 1, 9_900, 10_050, 9_800, 9_900, 1_000));
    assert_eq!(first.len(), 1, "{first:?}");
    let row = no_trade(&first[0]);
    assert_eq!(row.reasons(), [NoTradeReason::EntryNotTriggered]);
    assert_eq!(row.data_quality(), Quality::Healthy);
    assert_eq!(
        row.missing_condition(),
        Some("entry.can_arm: level_respect")
    );
    // Under the trigger, untouched, far under T × 0.995: still waiting, on
    // the reason already written.
    assert!(
        world
            .deliver(bar_fact(WARMUP + 2, 9_900, 9_990, 9_800, 9_800, 1_000))
            .is_empty()
    );
    // The context the later bars decide on, fresh again (the `M30` budget is
    // 45 minutes of session time).
    world.refresh(bar_end(WARMUP + 2) + MINUTE);
    // The touch, closing one won under T × 1.001: no arm.
    assert!(
        world
            .deliver(bar_fact(WARMUP + 3, 9_950, 10_020, 9_940, 10_009, 1_000))
            .is_empty()
    );
    assert_eq!(world.entry(&id), Some(EntryState::Watch));
    // At T × 1.001 exactly, on no volume: armed, not triggered — the wait on
    // the reason already written.
    let armed_outputs = world.deliver(bar_fact(WARMUP + 4, 10_000, 10_020, 9_990, 10_010, 0));
    assert_eq!(armed_outputs.len(), 1, "{armed_outputs:?}");
    armed(&armed_outputs[0], &id);
    assert_eq!(world.entry(&id), Some(EntryState::Armed));
    world.refresh(bar_end(WARMUP + 4) + MINUTE);
    // Touched: a close at T × 0.995 holds (and disarms) ...
    assert!(
        world
            .deliver(bar_fact(WARMUP + 5, 10_000, 10_000, 9_950, 9_950, 1_000))
            .is_empty()
    );
    assert_eq!(world.entry(&id), Some(EntryState::Watch));
    // ... and one won under invalidates.
    let closed = world.deliver(bar_fact(WARMUP + 6, 9_960, 9_960, 9_940, 9_949, 1_000));
    assert_eq!(closed.len(), 2, "{closed:?}");
    let row = no_trade(&closed[0]);
    assert_eq!(row.reasons(), [NoTradeReason::ThesisInvalidated]);
    assert_eq!(row.data_quality(), Quality::Healthy);
    assert_eq!(
        row.missing_condition(),
        Some("entry.invalidate: trigger_level_break_intraday")
    );
    assert!(matches!(
        &closed[1],
        ScanOutput::CandidateClosed { id: closed_id, why: CandidateTerminalReason::ThesisInvalidated, .. }
            if closed_id == &id
    ));
}

/// `resistance_break` is the plain break: a close one won under the trigger
/// does not arm on it, a close at the trigger on volume arms and triggers on
/// one bar.
#[test]
fn resistance_break_holds_at_the_trigger_itself() {
    let (mut world, id, _) = trigger_world("resistance_break");
    let under = world.deliver(bar_fact(WARMUP + 1, 9_990, 9_999, 9_980, 9_999, 1_000));
    assert_eq!(
        no_trade(&under[0]).missing_condition(),
        Some("entry.can_arm: resistance_break")
    );
    let at = world.deliver(bar_fact(WARMUP + 2, 9_990, 10_000, 9_980, 10_000, 1_000));
    let (_, draft) = arm_and_trigger(&at, &id);
    assert_eq!(draft.scenario.coordinates().entry(), price(TRIGGER));
    assert_eq!(world.entry(&id), Some(EntryState::Triggered));
}

// ── C12: session-time ages, on crafted views ────────────────────────────────

/// `date` at `hh:mm` Korea time, as UTC nanoseconds.
fn kst(date: &str, hh: u32, mm: u32) -> i64 {
    DateTime::parse_from_rfc3339(&format!("{date}T{hh:02}:{mm:02}:00+09:00"))
        .expect("instant")
        .timestamp_nanos_opt()
        .expect("in range")
}

type SharedCalendar = Arc<dyn MarketCalendar + Send + Sync>;

/// A KR session table for the crafted goldens: every weekday of 2026-08-01
/// through 10-31 open; nothing known outside it.
fn kr_crafted() -> SharedCalendar {
    let first = NaiveDate::from_ymd_opt(2026, 8, 1).expect("date");
    let last = NaiveDate::from_ymd_opt(2026, 10, 31).expect("date");
    let mut open = BTreeSet::new();
    let mut day = first;
    while day <= last {
        if !matches!(day.weekday(), Weekday::Sat | Weekday::Sun) {
            open.insert(day);
        }
        day = day.checked_add_days(Days::new(1)).expect("date");
    }
    Arc::new(TradingDaySet::kr(open, (first, last), "kr-crafted").expect("calendar"))
}

/// S04 on crafted views: every required bar lane warm on one bar, the daily
/// budget the session-time one of C12 (1.5 × 390 minutes), no Family gate;
/// `graft` then shapes the IR further.
fn crafted(graft: impl FnOnce(&mut stock_strategy::ir::NormalizedStrategyIr)) -> ActiveSet {
    let mut grafted = member(&S04_PACKAGE, RuntimeState::Active);
    let ir = &mut grafted.verified.compiled.frozen.ir;
    ir.entry.eligible_families = FamilyGate::NotDeclared;
    for requirement in &mut ir.data_contract.required {
        if requirement.capability.as_str().starts_with("OHLCV.") {
            requirement.warmup_bars = 1;
        }
        if requirement.capability.as_str() == "OHLCV.D1" {
            requirement.max_staleness_ms = 35_100_000;
        }
    }
    graft(ir);
    active(vec![(S04, grafted)])
}

/// [`crafted`] with `SESSION.ACTIVITY` required on the `M15` budget, after
/// the zones in contract order.
fn with_activity(ir: &mut stock_strategy::ir::NormalizedStrategyIr) {
    ir.data_contract
        .required
        .push(NormalizedCapabilityRequirement {
            capability: CapabilityId("SESSION.ACTIVITY".into()),
            timeframe: None,
            warmup_bars: 0,
            max_staleness_ms: 1_350_000,
            authority: DataAuthority::Required,
            trigger: DataTrigger::Event,
        });
}

/// One scan and its bar store, deciding on crafted views: one candidate,
/// scenario-ready; each view carries the facts recorded so far, every
/// capability `HEALTHY` and observed at its fact's own instant.
struct Desk {
    scan: ScanRuntime,
    bars: BarStore,
    seq: u64,
    facts: BTreeMap<CapabilityId, NormalizedFact>,
    delivery: u64,
    id: CandidateId,
}

impl Desk {
    fn new(set: &ActiveSet, calendar: SharedCalendar, ready_at: i64) -> Desk {
        let mut bars = BarStore::from_capabilities(&capability::builtin())
            .with_calendar(calendar)
            .expect("calendar");
        for timeframe in [Timeframe::M15, Timeframe::M30, Timeframe::H1, Timeframe::W1] {
            bars = bars.with_capacity(timeframe, 16).expect("capacity");
        }
        let mut scan = ScanRuntime::new(set, &capability::builtin()).expect("scan");
        let signal = DiscoverySignal::new(
            InstrumentId::new(INSTRUMENT).expect("instrument"),
            SCOPE,
            Horizon::Days,
            pit(ready_at - 2 * MINUTE),
        )
        .expect("signal");
        assert!(scan.on_signal(signal, S04).expect("signal").is_empty());
        let id = scan.candidates().open_for_instrument(INSTRUMENT)[0]
            .id()
            .clone();
        let mut desk = Desk {
            scan,
            bars,
            seq: 0,
            facts: BTreeMap::new(),
            delivery: 0,
            id,
        };
        // The first view, carrying nothing, observes the candidate.
        assert!(desk.decide(ready_at - MINUTE).is_empty());
        let id = desk.id.clone();
        desk.scan
            .on_scenario_facts(&id, s04_facts(ready_at + 60 * 24 * HOUR), pit(ready_at))
            .expect("scenario ready");
        desk
    }

    fn fact(
        &self,
        capability: &str,
        at: i64,
        values: BTreeMap<String, Fixed>,
    ) -> (CapabilityId, NormalizedFact) {
        (
            CapabilityId(capability.to_string()),
            NormalizedFact {
                provider: provider("KIS_WS"),
                route: format!("crafted-{capability}"),
                instrument: INSTRUMENT.into(),
                market: MarketId::Kr,
                occurred_at_ns: at,
                available_at_ns: at,
                ingested_at_ns: at,
                revision: 0,
                quality: Quality::Healthy,
                values,
                codes: BTreeMap::new(),
                flags: BTreeMap::new(),
            },
        )
    }

    /// A bar of `timeframe` ending at `end`, closing at 100 with a high of
    /// `high`: stored, and carried by the views that follow.
    fn bar_with_high(&mut self, timeframe: Timeframe, end: i64, high: i64) {
        let (capability, fact) = self.fact(
            &format!("OHLCV.{}", timeframe.code()),
            end,
            ohlcv(100, high, 99, 100, 1_000),
        );
        assert_eq!(
            self.bars.admit(&capability, &fact, end),
            Ok(Admitted::Appended)
        );
        self.facts.insert(capability, fact);
    }

    fn bar(&mut self, timeframe: Timeframe, end: i64) {
        self.bar_with_high(timeframe, end, 101);
    }

    /// Zones computed at `at` (`close > zone_hi` stays false on the bars).
    fn zones(&mut self, at: i64) {
        let values = BTreeMap::from([
            ("zone_hi".to_string(), price(ZONE_HI)),
            ("zone_lo".to_string(), price(ZONE_LO)),
        ]);
        let (capability, fact) = self.fact("STRUCTURE.ZONES", at, values);
        self.facts.insert(capability, fact);
    }

    /// Session activity measured at `at`, of the session opening at
    /// `session_start` when one is named.
    fn activity(&mut self, at: i64, session_start: Option<i64>) {
        let mut values = BTreeMap::from([(
            "tick_rvol".to_string(),
            Fixed::new(25_000, 4).expect("fixed"),
        )]);
        if let Some(start) = session_start {
            values.insert("session_start_ns".to_string(), price(start));
        }
        let (capability, fact) = self.fact("SESSION.ACTIVITY", at, values);
        self.facts.insert(capability, fact);
    }

    fn decide(&mut self, now: i64) -> Vec<ScanOutput> {
        let view = self.view(now);
        self.scan
            .on_view(&view, &self.bars, &mut self.seq, pit(now))
            .expect("scanned")
    }

    /// The next view at `now`: the facts recorded so far, every capability
    /// `HEALTHY` and observed at its fact's own instant.
    fn view(&mut self, now: i64) -> TruthView {
        self.delivery += 1;
        TruthView {
            market: MarketId::Kr,
            instrument: INSTRUMENT.to_string(),
            delivery_seq: self.delivery,
            decision_at_ns: now,
            session: None,
            calendar_revision: String::new(),
            session_revision: String::new(),
            semantic_config_hash: String::new(),
            clock_healthy: true,
            tape: None,
            capabilities: self
                .facts
                .iter()
                .map(|(capability, fact)| {
                    (
                        capability.clone(),
                        RuntimeCapability {
                            id: capability.clone(),
                            quality: Quality::Healthy,
                            observed_at_ns: fact.occurred_at_ns,
                            revision: "r".to_string(),
                            observations: 0,
                        },
                    )
                })
                .collect(),
            facts: self
                .facts
                .iter()
                .map(|(capability, fact)| (capability.clone(), std::sync::Arc::new(fact.clone())))
                .collect(),
        }
    }

    /// The S04 package's readiness on the next view at `now`, and the row a
    /// decision on that same view writes (`None` = it wrote none).
    fn readiness_and_row(&mut self, now: i64) -> (PackageReadiness, Option<NoTradeRecord>) {
        let view = self.view(now);
        let mut packages = self.scan.readiness(&view, &self.bars, pit(now));
        assert_eq!(packages.len(), 1, "{packages:?}");
        let package = packages.remove(0);
        let outputs = self
            .scan
            .on_view(&view, &self.bars, &mut self.seq, pit(now))
            .expect("scanned");
        let row = outputs.iter().find_map(|output| match output {
            ScanOutput::NoTrade(record) => Some(record.as_ref().clone()),
            _ => None,
        });
        (package, row)
    }

    /// The one row a decision at `now` writes.
    fn row(&mut self, now: i64) -> NoTradeRecord {
        let outputs = self.decide(now);
        assert_eq!(outputs.len(), 1, "{outputs:?}");
        no_trade(&outputs[0]).clone()
    }

    fn why_not(&self) -> Option<String> {
        self.scan
            .candidates()
            .get(&self.id)
            .expect("record")
            .last_why_not()
            .map(str::to_string)
    }
}

/// The row a decision on fresh data writes: the guards read, `close >
/// zone_hi` false.
fn assert_decided(row: &NoTradeRecord) {
    assert_eq!(row.reasons(), [NoTradeReason::EntryNotTriggered]);
    assert_eq!(row.data_quality(), Quality::Healthy);
    assert_eq!(
        row.missing_condition(),
        Some("entry.can_arm: close > zone_hi")
    );
}

/// The row of a decision the gate held, and what held it.
fn assert_held(row: &NoTradeRecord, quality: Quality, blocked: &str) {
    assert_eq!(row.reasons(), [NoTradeReason::DataNotReady]);
    assert_eq!(row.data_quality(), quality);
    assert_eq!(
        row.missing_condition(),
        Some(format!("blocked required capabilities: {blocked}").as_str())
    );
}

/// Daily facts age in session time (C12): Friday's close is 65 minutes old at
/// Monday 10:05 — the wall clock says 66.5 hours, past the 36 hours a
/// calendar-blind daily budget allowed — and so are the zones republished at
/// Friday's close. With Monday's daily bar missing, Friday's close stays
/// fresh through Tuesday 12:15 (390 + 195 = 585 minutes, the budget) and is
/// `STALE` one nanosecond later.
#[test]
fn daily_facts_age_in_session_time_across_a_weekend() {
    let calendar = kr_crafted();
    let friday_close = close_of(calendar.as_ref(), Timeframe::D1, "2026-09-25");
    let mut desk = Desk::new(
        &crafted(|_| {}),
        calendar.clone(),
        kst("2026-09-25", 15, 40),
    );
    desk.bar(
        Timeframe::W1,
        close_of(calendar.as_ref(), Timeframe::W1, "2026-09-25"),
    );
    desk.bar(Timeframe::D1, friday_close);
    desk.zones(friday_close);
    for timeframe in [Timeframe::H1, Timeframe::M30, Timeframe::M15] {
        desk.bar(timeframe, kst("2026-09-28", 10, 0));
    }
    let monday = kst("2026-09-28", 10, 5);
    assert!(monday - friday_close > 36 * HOUR);
    assert_decided(&desk.row(monday));

    // Tuesday; Monday's daily bar never came.
    desk.zones(kst("2026-09-29", 12, 15));
    desk.bar(Timeframe::H1, kst("2026-09-29", 12, 0));
    desk.bar(Timeframe::M30, kst("2026-09-29", 12, 0));
    desk.bar(Timeframe::M15, kst("2026-09-29", 12, 15));
    let at_budget = kst("2026-09-29", 12, 15);
    assert!(
        desk.decide(at_budget).is_empty(),
        "decided, on the same reason"
    );
    assert_eq!(desk.why_not().as_deref(), Some("ENTRY_NOT_TRIGGERED"));
    assert_held(&desk.row(at_budget + 1), Quality::Stale, "OHLCV.D1=STALE");
}

/// Only the trigger lane — `M15`, the lane S04's guards read — never carries
/// across a session open (C12 amendment, narrowed): Monday's last bars
/// (15:30) have aged nothing at Tuesday 08:59; from Tuesday's 09:00 open the
/// `M15` lane is `STALE` until it has a bar of the new session, while the
/// `H1` and `M30` lanes and the zones keep their plain session-time age — 15
/// minutes at 09:15, within budget — so the first `M15` bar decides.
#[test]
fn only_the_trigger_lane_does_not_carry_across_a_session_open() {
    let calendar = kr_crafted();
    let mut desk = Desk::new(&crafted(|_| {}), calendar.clone(), kst("2026-09-28", 15, 0));
    desk.bar(
        Timeframe::W1,
        close_of(calendar.as_ref(), Timeframe::W1, "2026-09-25"),
    );
    desk.bar(
        Timeframe::D1,
        close_of(calendar.as_ref(), Timeframe::D1, "2026-09-28"),
    );
    desk.zones(kst("2026-09-28", 15, 30));
    for timeframe in [Timeframe::H1, Timeframe::M30, Timeframe::M15] {
        desk.bar(timeframe, kst("2026-09-28", 15, 30));
    }
    assert_decided(&desk.row(kst("2026-09-29", 8, 59)));
    assert_held(
        &desk.row(kst("2026-09-29", 9, 0)),
        Quality::Stale,
        "OHLCV.M15=STALE",
    );
    desk.bar(Timeframe::M15, kst("2026-09-29", 9, 15));
    assert_decided(&desk.row(kst("2026-09-29", 9, 15)));
}

/// `SESSION.ACTIVITY` counts only for the decision day's session: Monday's
/// activity is fresh after Monday's close and `STALE` at Tuesday 08:52,
/// before any session opened — Tuesday is another session; Tuesday's
/// pre-open reading counts until Tuesday's open, after which only a reading
/// of the open session does; an activity that names no session is `MISSING`.
#[test]
fn session_activity_counts_for_the_decision_days_session_only() {
    let calendar = kr_crafted();
    let mut desk = Desk::new(
        &crafted(with_activity),
        calendar.clone(),
        kst("2026-09-28", 15, 0),
    );
    desk.bar(
        Timeframe::W1,
        close_of(calendar.as_ref(), Timeframe::W1, "2026-09-25"),
    );
    desk.bar(
        Timeframe::D1,
        close_of(calendar.as_ref(), Timeframe::D1, "2026-09-28"),
    );
    desk.zones(kst("2026-09-28", 15, 30));
    for timeframe in [Timeframe::H1, Timeframe::M30, Timeframe::M15] {
        desk.bar(timeframe, kst("2026-09-28", 15, 30));
    }
    let monday_open = kst("2026-09-28", 9, 0);
    let tuesday_open = kst("2026-09-29", 9, 0);
    desk.activity(kst("2026-09-28", 15, 30), Some(monday_open));
    assert_decided(&desk.row(kst("2026-09-28", 15, 40)));
    assert_held(
        &desk.row(kst("2026-09-29", 8, 52)),
        Quality::Stale,
        "SESSION.ACTIVITY=STALE",
    );
    desk.activity(kst("2026-09-29", 8, 54), Some(tuesday_open));
    assert_decided(&desk.row(kst("2026-09-29", 8, 55)));
    desk.activity(kst("2026-09-29", 8, 56), None);
    assert_held(
        &desk.row(kst("2026-09-29", 8, 57)),
        Quality::Missing,
        "SESSION.ACTIVITY=MISSING",
    );
    desk.activity(kst("2026-09-29", 8, 58), Some(tuesday_open));
    assert_decided(&desk.row(kst("2026-09-29", 8, 58)));
    assert_held(
        &desk.row(kst("2026-09-29", 9, 5)),
        Quality::Stale,
        "OHLCV.M15=STALE, SESSION.ACTIVITY=STALE",
    );
}

/// A slot and the gate read one age: zones exactly at their 90-minute budget
/// decide with a healthy slot, one nanosecond later the gate holds them
/// `STALE`; zones computed on a day the calendar does not know have no age
/// and are `MISSING`, and so are zones observed after the decision instant —
/// a datum from the future is never fresh (look-ahead).
#[test]
fn a_slot_and_the_gate_read_one_age() {
    let calendar = kr_crafted();
    let mut desk = Desk::new(
        &crafted(|_| {}),
        calendar.clone(),
        kst("2026-09-25", 15, 40),
    );
    desk.bar(
        Timeframe::W1,
        close_of(calendar.as_ref(), Timeframe::W1, "2026-09-25"),
    );
    desk.bar(
        Timeframe::D1,
        close_of(calendar.as_ref(), Timeframe::D1, "2026-09-25"),
    );
    desk.zones(kst("2026-09-28", 10, 0));
    desk.bar(Timeframe::H1, kst("2026-09-28", 11, 0));
    desk.bar(Timeframe::M30, kst("2026-09-28", 11, 30));
    desk.bar(Timeframe::M15, kst("2026-09-28", 11, 30));
    let at_budget = kst("2026-09-28", 11, 30);
    assert_decided(&desk.row(at_budget));
    assert_held(
        &desk.row(at_budget + 1),
        Quality::Stale,
        "STRUCTURE.ZONES=STALE",
    );

    // Fresh zones decide again; zones of a day before the calendar's range
    // have no age.
    desk.zones(at_budget);
    assert_decided(&desk.row(at_budget + 2));
    desk.zones(kst("2026-07-31", 15, 0));
    assert_held(
        &desk.row(at_budget + 3),
        Quality::Missing,
        "STRUCTURE.ZONES=MISSING",
    );
    desk.zones(at_budget + 4);
    assert_decided(&desk.row(at_budget + 4));
    desk.zones(at_budget + 6);
    assert_held(
        &desk.row(at_budget + 5),
        Quality::Missing,
        "STRUCTURE.ZONES=MISSING",
    );
}

/// The invalidation is missing only when whether the trigger was touched is
/// unknown: once the trigger lane no longer holds every bar since the
/// candidate became ready and none it holds touched, the input is undecidable;
/// a touch among the held bars decides it again.
#[test]
fn the_invalidation_is_missing_when_the_window_since_readiness_is_gone() {
    let calendar = kr_crafted();
    let set = crafted(|ir| {
        ir.entry.can_arm = "level_respect".to_string();
        ir.entry.can_trigger = "resistance_break AND volume > 0".to_string();
        ir.entry.invalidate =
            InvalidationGuard::Expression("trigger_level_break_intraday".to_string());
    });
    let mut desk = Desk::new(&set, calendar.clone(), kst("2026-09-28", 9, 5));
    desk.bar(
        Timeframe::W1,
        close_of(calendar.as_ref(), Timeframe::W1, "2026-09-25"),
    );
    desk.bar(
        Timeframe::D1,
        close_of(calendar.as_ref(), Timeframe::D1, "2026-09-25"),
    );
    // M15 bars from 09:00 on: the first began before the candidate was ready.
    let quarter = |n: i64| kst("2026-09-28", 9, 0) + n * BAR;
    for n in 1..=4 {
        desk.bar(Timeframe::M15, quarter(n));
    }
    desk.bar(Timeframe::M30, quarter(4));
    desk.bar(Timeframe::H1, quarter(4));
    desk.zones(quarter(4));
    let row = desk.row(quarter(4));
    assert_eq!(row.reasons(), [NoTradeReason::EntryNotTriggered]);
    assert_eq!(row.data_quality(), Quality::Healthy);

    // Sixteen bars are held; after nineteen the oldest began after 09:05.
    for n in 5..=19 {
        desk.bar(Timeframe::M15, quarter(n));
    }
    desk.bar(Timeframe::M30, quarter(19));
    desk.bar(Timeframe::H1, quarter(18));
    desk.zones(quarter(19));
    let row = desk.row(quarter(19));
    assert_eq!(row.reasons(), [NoTradeReason::DataNotReady]);
    assert_eq!(row.data_quality(), Quality::Missing);
    assert_eq!(
        row.missing_condition(),
        Some("undecidable inputs: trigger_level_break_intraday=MISSING")
    );

    // A held bar reaching the trigger (106) is a touch: the close at 100 is
    // under 106 × 0.995.
    desk.bar_with_high(Timeframe::M15, quarter(20), 106);
    let closed = desk.decide(quarter(20));
    assert_eq!(closed.len(), 2, "{closed:?}");
    assert_eq!(
        no_trade(&closed[0]).reasons(),
        [NoTradeReason::ThesisInvalidated]
    );
}

// ── C12: common truth's binding freshness ───────────────────────────────────

/// Common truth ages a binding in session time (C12): a Friday-close daily
/// bar is `HEALTHY` at Monday 09:05 — five minutes of session time, 65.5 hours
/// of wall time — and, with Monday's bar missing, stays `HEALTHY` through
/// Tuesday 12:15 and turns `STALE` one nanosecond later, when the C12 daily
/// budget of 585 session minutes (1.5 × 390) has run out.
#[test]
fn common_truth_ages_a_daily_binding_in_session_time() {
    let mut boot = document();
    for binding in &mut boot.runtime.bindings {
        if binding.route == "kr-d1" {
            binding.freshness_ns = 585 * MINUTE;
        }
    }
    let bytes = serde_json::to_vec(&boot).expect("boot bytes");
    let inputs = BootInputs::load(&bytes, &digest(&bytes)).expect("boot inputs");
    let mut truth = RuntimeComposition::new(inputs, time(base())).expect("composition");
    let calendar = truth.calendar_handle(MarketId::Kr);
    // Thursday's and Friday's daily bars: the provider is proven on the
    // second (fault-profile hysteresis 2).
    for date in ["2026-09-24", "2026-09-25"] {
        let end = close_of(calendar.as_ref(), Timeframe::D1, date);
        let at = end + 10 * MINUTE;
        assert!(matches!(
            truth
                .enqueue(closed_bar("kr-d1", end, at), time(at))
                .expect("admitted"),
            Admission::Queued
        ));
        truth.drain(time(at)).expect("drained");
    }
    let friday_close = close_of(calendar.as_ref(), Timeframe::D1, "2026-09-25");
    let d1 = CapabilityId("OHLCV.D1".into());
    let mut quality_at = |now: i64| {
        truth.drain(time(now)).expect("ticked");
        truth
            .view(MarketId::Kr, INSTRUMENT, 0, now)
            .expect("view")
            .capabilities[&d1]
            .quality
    };
    let monday = kst("2026-09-28", 9, 5);
    assert!(
        monday - friday_close > 585 * MINUTE,
        "stale on the wall clock"
    );
    assert_eq!(quality_at(monday), Quality::Healthy);
    let budget_spent = kst("2026-09-29", 12, 15);
    assert_eq!(quality_at(budget_spent), Quality::Healthy);
    assert_eq!(quality_at(budget_spent + 1), Quality::Stale);
}

// ── STRATEGY.md §4-1: a fall back under the trigger weakens (PLAN STR-27) ─────

/// The declared-only S04 with its scenario pinned to the §4-1 X/H factory and
/// no entry invalidation guard — what `S04_SWING_BREAKOUT@1.3.0` declares.
fn x_model_member() -> ActiveMember {
    let mut grafted = member(&S04_PACKAGE, RuntimeState::Active);
    let ir = &mut grafted.verified.compiled.frozen.ir;
    ir.scenario.policy_refs = vec![stock_strategy::registry::policy::PolicyRef::new(
        "SWING_SCENARIO_FACTORY_V2",
        "1.0.0",
        stock_strategy::registry::policy::PolicyKind::Scenario,
    )];
    ir.entry.invalidate = InvalidationGuard::Absent;
    grafted
}

/// The same package with the guard 1.0.0–1.2.0 declare: the old rule.
fn trigger_break_member() -> ActiveMember {
    let mut grafted = member(&S04_PACKAGE, RuntimeState::Active);
    grafted.verified.compiled.frozen.ir.entry.invalidate =
        InvalidationGuard::Expression("trigger_level_break_intraday".to_owned());
    grafted
}

/// The candidate's trigger `T` = 106: a bar that touches it (high 107) and
/// closes at 105 — under `T × 0.995 = 105.47` — is the old guard's
/// invalidation. Under §4-1 it is `SCENARIO_WEAKENED`: one root
/// `CANDIDATE_TRANSITION` link `scenario-weakened:…`, the candidate open and
/// its entry state unchanged; the next close still under the line records
/// nothing new (the transition is the event). No row is ever
/// `THESIS_INVALIDATED`.
#[test]
fn a_breakout_back_under_its_trigger_weakens_and_never_invalidates() {
    // The old rule: the same bar closes the candidate.
    let old = active(vec![(S04, trigger_break_member())]);
    let (mut world, id, _) = ready_world(&old, WARMUP, far);
    // A bar that began after the candidate became ready, under the trigger.
    world.deliver(flat_bar(WARMUP + 1, 100));
    let outputs = world.deliver(bar_fact(WARMUP + 2, 104, 107, 103, 105, 0));
    assert!(
        outputs.iter().any(|output| matches!(
            output,
            ScanOutput::CandidateClosed {
                why: CandidateTerminalReason::ThesisInvalidated,
                ..
            }
        )),
        "{outputs:?}"
    );

    // §4-1.
    let set = active(vec![(S04, x_model_member())]);
    let (mut world, id_x, _) = ready_world(&set, WARMUP, far);
    assert_eq!(id_x, id);
    world.deliver(flat_bar(WARMUP + 1, 100));
    let weakened = |outputs: &[ScanOutput]| -> Vec<TapeLink> {
        outputs
            .iter()
            .filter_map(|output| match output {
                ScanOutput::Weakened { candidate_id, link } => {
                    assert_eq!(candidate_id, &id);
                    Some((**link).clone())
                }
                ScanOutput::CandidateClosed { .. } => panic!("closed: {output:?}"),
                ScanOutput::NoTrade(row) => {
                    assert_ne!(row.reasons(), [NoTradeReason::ThesisInvalidated]);
                    None
                }
                _ => None,
            })
            .collect()
    };
    let first = world.deliver(bar_fact(WARMUP + 2, 104, 107, 103, 105, 0));
    let links = weakened(&first);
    assert_eq!(links.len(), 1, "{first:?}");
    let decided_at = bar_end(WARMUP + 2) + NS;
    assert_eq!(
        links[0].item.id(),
        format!("scenario-weakened:{id}@{decided_at}")
    );
    assert_eq!(links[0].item.kind(), StepKind::CandidateTransition);
    assert!(links[0].parent.is_none() && !links[0].market_fact_ids.is_empty());
    assert!(world.scan.candidates().get(&id).expect("record").is_open());
    assert_eq!(world.entry(&id), Some(EntryState::Watch));
    // The tape takes it as a root path of its own.
    assert_eq!(logged_paths(tape_links(&first)).len(), 1);

    // Still under the line: nothing new.
    let second = world.deliver(flat_bar(WARMUP + 3, 104));
    assert!(weakened(&second).is_empty(), "{second:?}");
    assert!(world.scan.candidates().get(&id).expect("record").is_open());
    assert_eq!(world.entry(&id), Some(EntryState::Watch));
}

// ── readiness: the report reads the decision's own judgement ────────────────

fn capability_line<'a>(package: &'a PackageReadiness, id: &str) -> &'a CapabilityReadiness {
    package
        .capabilities
        .iter()
        .find(|line| line.capability == id)
        .unwrap_or_else(|| panic!("{id} is declared: {package:?}"))
}

/// The `blocked required capabilities:` list a held row names, as
/// `(capability, quality)` pairs.
fn held_pairs(row: &NoTradeRecord) -> Vec<(String, String)> {
    row.missing_condition()
        .and_then(|text| text.strip_prefix("blocked required capabilities: "))
        .unwrap_or_else(|| panic!("not a held row: {row:?}"))
        .split(", ")
        .map(|pair| {
            let (id, quality) = pair.split_once('=').expect("capability=QUALITY");
            (id.to_string(), quality.to_string())
        })
        .collect()
}

/// A missing required capability: the readiness report blocks new entries on
/// it with its quality, exactly the list the decision on the same view holds
/// `DATA_NOT_READY` on; once it arrives, the report is clear and the same
/// decision reads the guards.
#[test]
fn readiness_blocks_on_a_missing_required_capability_as_the_decision_does() {
    let calendar = kr_crafted();
    let close = kst("2026-09-29", 15, 30);
    let mut desk = Desk::new(
        &crafted(with_activity),
        calendar.clone(),
        kst("2026-09-29", 9, 0),
    );
    desk.bar(
        Timeframe::W1,
        close_of(calendar.as_ref(), Timeframe::W1, "2026-09-25"),
    );
    desk.bar(
        Timeframe::D1,
        close_of(calendar.as_ref(), Timeframe::D1, "2026-09-28"),
    );
    desk.zones(kst("2026-09-29", 10, 0));
    for timeframe in [Timeframe::H1, Timeframe::M30, Timeframe::M15] {
        desk.bar(timeframe, kst("2026-09-29", 10, 0));
    }
    let now = kst("2026-09-29", 10, 5);
    assert!(now < close);

    let (package, row) = desk.readiness_and_row(now);
    assert_eq!(package.blocked, ["SESSION.ACTIVITY"]);
    assert!(package.steps);
    assert_eq!(package.on_required_missing, "HOLD_NEW_ENTRY");
    let activity = capability_line(&package, "SESSION.ACTIVITY");
    assert!(activity.required && !activity.available);
    assert_eq!(activity.quality, "MISSING");
    assert_eq!(activity.age, ReadinessAge::NoState);
    assert_eq!(activity.view_quality, None);
    let row = row.expect("a held row");
    assert_eq!(row.reasons(), [NoTradeReason::DataNotReady]);
    let reported: Vec<(String, String)> = package
        .capabilities
        .iter()
        .filter(|line| line.required && !line.available)
        .map(|line| (line.capability.clone(), line.quality.clone()))
        .collect();
    assert_eq!(held_pairs(&row), reported);

    desk.activity(kst("2026-09-29", 10, 5), Some(kst("2026-09-29", 9, 0)));
    let (package, row) = desk.readiness_and_row(kst("2026-09-29", 10, 6));
    assert!(package.blocked.is_empty(), "{package:?}");
    let activity = capability_line(&package, "SESSION.ACTIVITY");
    assert!(activity.available);
    assert_eq!(activity.age, ReadinessAge::Session { ns: MINUTE });
    assert_decided(&row.expect("a decided row"));
}

/// A missing optional capability (`SECTOR_RS.MAP`, which no route binds here)
/// degrades and never blocks: the report lists it under `degraded_optional`
/// with the package's `on_optional_missing`, and the decision on the same
/// view reads the guards.
#[test]
fn readiness_degrades_but_never_blocks_on_a_missing_optional_capability() {
    let calendar = kr_crafted();
    let mut desk = Desk::new(&crafted(|_| {}), calendar.clone(), kst("2026-09-29", 9, 0));
    desk.bar(
        Timeframe::W1,
        close_of(calendar.as_ref(), Timeframe::W1, "2026-09-25"),
    );
    desk.bar(
        Timeframe::D1,
        close_of(calendar.as_ref(), Timeframe::D1, "2026-09-28"),
    );
    desk.zones(kst("2026-09-29", 10, 0));
    for timeframe in [Timeframe::H1, Timeframe::M30, Timeframe::M15] {
        desk.bar(timeframe, kst("2026-09-29", 10, 0));
    }

    let (package, row) = desk.readiness_and_row(kst("2026-09-29", 10, 5));
    assert!(package.blocked.is_empty(), "{package:?}");
    assert_eq!(package.degraded_optional, ["SECTOR_RS.MAP"]);
    assert_eq!(package.on_optional_missing, "DEGRADE_GRADE");
    let sector = capability_line(&package, "SECTOR_RS.MAP");
    assert!(!sector.required && !sector.available);
    assert_eq!(sector.quality, "MISSING");
    assert!(
        package
            .capabilities
            .iter()
            .filter(|line| line.required)
            .all(|line| line.available && line.quality == "HEALTHY"),
        "{package:?}"
    );
    assert_decided(&row.expect("a decided row"));
}

/// Stale is not ready: Friday's daily close ages in session time only — 65
/// minutes at Monday 10:05 over the weekend, available — and with Monday's
/// bar missing it is available at Tuesday 12:15 (585 minutes, the budget)
/// and `STALE`, blocked, one nanosecond later, as the decision holds.
#[test]
fn readiness_reports_a_stale_daily_bar_as_blocked_and_a_weekend_as_no_age() {
    let calendar = kr_crafted();
    let friday_close = close_of(calendar.as_ref(), Timeframe::D1, "2026-09-25");
    let mut desk = Desk::new(
        &crafted(|_| {}),
        calendar.clone(),
        kst("2026-09-25", 15, 40),
    );
    desk.bar(
        Timeframe::W1,
        close_of(calendar.as_ref(), Timeframe::W1, "2026-09-25"),
    );
    desk.bar(Timeframe::D1, friday_close);
    desk.zones(friday_close);
    for timeframe in [Timeframe::H1, Timeframe::M30, Timeframe::M15] {
        desk.bar(timeframe, kst("2026-09-28", 10, 0));
    }
    let (package, _) = desk.readiness_and_row(kst("2026-09-28", 10, 5));
    let daily = capability_line(&package, "OHLCV.D1");
    assert!(daily.available);
    assert_eq!(daily.age, ReadinessAge::Session { ns: 65 * MINUTE });

    desk.zones(kst("2026-09-29", 12, 15));
    desk.bar(Timeframe::H1, kst("2026-09-29", 12, 0));
    desk.bar(Timeframe::M30, kst("2026-09-29", 12, 0));
    desk.bar(Timeframe::M15, kst("2026-09-29", 12, 15));
    let at_budget = kst("2026-09-29", 12, 15);
    let (package, _) = desk.readiness_and_row(at_budget);
    assert!(package.blocked.is_empty(), "{package:?}");
    assert_eq!(
        capability_line(&package, "OHLCV.D1").age,
        ReadinessAge::Session { ns: 585 * MINUTE }
    );

    let (package, row) = desk.readiness_and_row(at_budget + 1);
    assert_eq!(package.blocked, ["OHLCV.D1"]);
    let daily = capability_line(&package, "OHLCV.D1");
    assert!(!daily.available);
    assert_eq!(daily.quality, "STALE");
    assert_eq!(daily.view_quality.as_deref(), Some("HEALTHY"));
    assert_held(&row.expect("a held row"), Quality::Stale, "OHLCV.D1=STALE");
}

/// Before the open the trigger lane of the last session has aged nothing, and
/// a session activity of that session is `PRIOR_SESSION` — `STALE`, blocked —
/// never ready before the session's own tape; on a day the calendar does not
/// know nothing is available.
#[test]
fn readiness_before_the_open_and_on_an_unknown_day_is_never_filled() {
    let calendar = kr_crafted();
    let mut desk = Desk::new(
        &crafted(with_activity),
        calendar.clone(),
        kst("2026-09-28", 15, 0),
    );
    desk.bar(
        Timeframe::W1,
        close_of(calendar.as_ref(), Timeframe::W1, "2026-09-25"),
    );
    desk.bar(
        Timeframe::D1,
        close_of(calendar.as_ref(), Timeframe::D1, "2026-09-25"),
    );
    desk.zones(kst("2026-09-28", 15, 30));
    for timeframe in [Timeframe::H1, Timeframe::M30, Timeframe::M15] {
        desk.bar(timeframe, kst("2026-09-28", 15, 30));
    }
    desk.activity(kst("2026-09-28", 15, 30), Some(kst("2026-09-28", 9, 0)));

    let (package, _) = desk.readiness_and_row(kst("2026-09-29", 8, 55));
    assert_eq!(package.blocked, ["SESSION.ACTIVITY"]);
    let activity = capability_line(&package, "SESSION.ACTIVITY");
    assert_eq!(activity.age, ReadinessAge::PriorSession);
    assert_eq!(activity.quality, "STALE");
    let trigger = capability_line(&package, "OHLCV.M15");
    assert!(trigger.available);
    assert_eq!(trigger.age, ReadinessAge::Session { ns: 0 });

    // A day the calendar does not know: no session-time age reaches it — the
    // daily bar is `MISSING` of unknown age, the trigger lane `STALE` (a
    // session it knows opened since), and nothing is available.
    let unknown = kst("2026-11-02", 10, 0);
    let (package, _) = desk.readiness_and_row(unknown);
    let daily = capability_line(&package, "OHLCV.D1");
    assert_eq!(daily.age, ReadinessAge::Unknown);
    assert_eq!(daily.quality, "MISSING");
    for line in package.capabilities.iter().filter(|line| line.required) {
        assert!(!line.available, "{line:?}");
        assert!(
            matches!(line.quality.as_str(), "MISSING" | "STALE"),
            "{line:?}"
        );
    }
    assert_eq!(
        package.blocked.len(),
        package
            .capabilities
            .iter()
            .filter(|line| line.required)
            .count()
    );
}
