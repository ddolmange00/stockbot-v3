//! Golden tests for the scenario-factory label interpreter
//! (`src/lifecycle/factory.rs`, `SWING_SCENARIO_FACTORY_V1@1.0.0`).
//!
//! The four axes of `plan/impl/IMP-CODE-RULES.md` §11:
//!
//! * **happy path** — the declared-only S04 package (target `NONE`) turns one
//!   breakout into facts `on_candidate_ready` accepts, with the provenance; a
//!   52-week detection that stamps no base low as well;
//! * **boundary** — the floor each base-low verdict of the key-level kernel
//!   gives (the verdict's 3.0 ATR depth is the kernel's own golden), the 1.0
//!   ATR widening at and one unit past its edge, tick rounding up at an exact
//!   half and down for the stop, the 10 % stale gate on the rounded entry and
//!   one unit past it, the TTL across a holiday, across a weekend at the
//!   creation's local date, and a calendar ending on or one day before the
//!   target;
//! * **malformed / missing** — every refusal, in the documented order, and a
//!   base-low verdict the kernel cannot give;
//! * **restart / duplicate** — the same inputs give the same facts, and the
//!   scenario id is a function of the candidate id alone.
//!
//! `SETUP_SCENARIO_FACTORY_V1@1.0.0` (`plan/impl/STR-31-setups.md` §3) on a
//! setup package built from `S04_SWING_BREAKOUT@1.4.0` as 1.5.0 is
//! (`setup_package`): the tick rounding of `E` by timing and of `X`, in KR and
//! US, onto the lane's scale (`setup_factory_rounds_kr_us_ticks`), and every
//! refusal in its order (`setup_factory_refusals`); every number is computed
//! by hand beside it.

use std::collections::BTreeSet;
use std::sync::LazyLock;

use stock_data::bar::to_f64;
use stock_data::calendar::{TradingDaySet, UsRuleCalendar, local_datetime, market_tz};
use stock_data::error::KernelError;
use stock_data::indicators::AtrValue;
use stock_data::screen::setups::Timing;
use stock_data::structure::key_levels::{BaseLowProvenance, BaseLowResolution};
use stock_data::structure::level_map::{
    LevelSource, LevelZone, Timeframe as LevelTimeframe, ZoneRole, ZoneSide,
};
use stock_domain::candidate::{CandidateId, CandidateState};
use stock_domain::discovery::DiscoveryAxis;
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;
use stock_domain::scenario::Horizon;
use stock_domain::time::Pit4;
use stock_strategy::compile;
use stock_strategy::ir::{CompileContext, NormalizedStrategyIr};
use stock_strategy::lifecycle::{
    BASE_LOW, BASE_MAX_ATR, BreakoutDetection, CandidateRegistry, DiscoverySignal, FactoryRefusal,
    FloorSource, MIN_STOP_ATR, QUEUE_TTL_5_TRADING_DAYS, QUEUE_TTL_TRADING_DAYS,
    REACH_ATR_PER_SESSION, REACH_MAX_PERCENT_OF_PRICE, SETUP_ENTRY_LINE, STALE_BREAKOUT_PERCENT,
    STOP_BUFFER_ATR, ScenarioFactory, SetupInputs, SupportZone, SwingInputs, SwingScenario,
    TRIGGER_LEVEL, entry_unreachable, on_candidate_ready, scenario_id, setup_scenario,
    setup_scenario_at, swing_scenario_at, swing_v1, trigger_level,
};
use stock_strategy::registry::policy::{self, PolicyKind, Tier};

// ----------------------------------------------------------------- fixtures

/// `include_str!` embeds the checkout's bytes, which may be CRLF.
fn lf(source: &str) -> String {
    source.replace("\r\n", "\n")
}

fn compile_ir(source: &str) -> NormalizedStrategyIr {
    let ctx = CompileContext::builtin("0.1.0", "0.1.0", 1_758_400_000_000_000_000)
        .expect("the builtin registries build");
    match compile(source, &ctx) {
        Ok(compiled) => compiled.frozen.ir,
        Err(error) => panic!("fixture must compile: {} {error}", error.code()),
    }
}

static S04_SOURCE: LazyLock<String> = LazyLock::new(|| {
    lf(include_str!(
        "fixtures/accept/S04_SWING_BREAKOUT_declared_only.toml"
    ))
});

/// The declared-only S04 package as authored: its target label
/// `r_multiple_ladder` has no swing-factory rule.
static S04_LADDER: LazyLock<NormalizedStrategyIr> = LazyLock::new(|| compile_ir(&S04_SOURCE));

/// The same package with `target = "NONE"` — the labels the factory reads.
static S04: LazyLock<NormalizedStrategyIr> = LazyLock::new(|| {
    let source = S04_SOURCE.replace(r#"target = "r_multiple_ladder""#, r#"target = "NONE""#);
    assert_ne!(source, *S04_SOURCE, "the target must really be replaced");
    compile_ir(&source)
});

static ACC: LazyLock<NormalizedStrategyIr> = LazyLock::new(|| {
    compile_ir(&lf(include_str!(
        "fixtures/accept/ACC_HIDDEN_GEM_declared_only.toml"
    )))
});

const SAMSUNG: &str = "KRX:005930";
const SCOPE: &str = "D1_BREAKOUT";

const DAY_NS: i64 = 86_400_000_000_000;
const SECOND_NS: i64 = 1_000_000_000;
/// 03:00 UTC = 12:00 KST: a day number names one KST civil date.
const NOON_KST_NS: i64 = 3 * 3_600 * SECOND_NS;

/// Days since the Unix epoch.
const SEP_01: i64 = 20_697; // 2026-09-01, Tuesday
const SEP_24: i64 = 20_720; // Thursday — the golden holiday
const SEP_28: i64 = 20_724; // Monday
const SEP_29: i64 = 20_725; // Tuesday
const OCT_30: i64 = 20_756; // Friday

/// 2026-09-21 (Monday) 15:40 KST.
const CREATED_NS: i64 = 1_789_972_800 * SECOND_NS;
/// 2026-09-28 (Monday) 15:40 KST: five trading days, no holiday.
const MON_28_1540_NS: i64 = 1_790_577_600 * SECOND_NS;
/// 2026-09-29 (Tuesday) 15:40 KST: five trading days over the Thursday holiday.
const TUE_29_1540_NS: i64 = 1_790_664_000 * SECOND_NS;
/// 2026-09-28 (Monday) 08:30 KST = 2026-09-27 (Sunday) 23:30 UTC.
const MON_28_0830_NS: i64 = 1_790_551_800 * SECOND_NS;
/// 2026-10-05 (Monday) 08:30 KST.
const OCT_05_0830_NS: i64 = 1_791_156_600 * SECOND_NS;

/// A KR session table from 2026-09-01 through `last_day`: every weekday open
/// except `holidays`.
fn kr_calendar(last_day: i64, holidays: &[i64]) -> TradingDaySet {
    let date =
        |day: i64| local_datetime(day * DAY_NS + NOON_KST_NS, market_tz(MarketId::Kr)).date_naive();
    // 1970-01-01 was a Thursday, so `(day + 4) mod 7` is 0 on a Sunday.
    let open: BTreeSet<_> = (SEP_01..=last_day)
        .filter(|day| (1..=5).contains(&(day + 4).rem_euclid(7)) && !holidays.contains(day))
        .map(date)
        .collect();
    TradingDaySet::kr(open, (date(SEP_01), date(last_day)), "golden-kr").expect("KR calendar")
}

static CALENDAR: LazyLock<TradingDaySet> = LazyLock::new(|| kr_calendar(OCT_30, &[SEP_24]));

fn pit(decision_ns: i64) -> Pit4 {
    Pit4::new(
        decision_ns - 3,
        decision_ns - 2,
        decision_ns - 1,
        decision_ns,
    )
    .expect("pit4")
}

/// A registry holding one S04 candidate created and observed at `created_ns`.
fn observing(created_ns: i64) -> (CandidateRegistry, CandidateId) {
    let mut registry = CandidateRegistry::new();
    let signal = DiscoverySignal::new(
        InstrumentId::new(SAMSUNG).expect("instrument"),
        SCOPE,
        Horizon::Days,
        pit(created_ns),
    )
    .expect("signal");
    let id = registry
        .discover(&signal, &S04.identity, DiscoveryAxis::Structural)
        .expect("discover")
        .candidate_id;
    registry
        .advance(&id, CandidateState::Observing, created_ns)
        .expect("observe");
    (registry, id)
}

fn px(raw: i64) -> Fixed {
    Fixed::new(raw, 0).expect("scale 0")
}

fn atr(stat: f64) -> AtrValue {
    AtrValue::new(stat, 0).expect("atr")
}

/// A zone the key-level kernel measured, with its low at `lo`: a one-price
/// zone of a weekly swing low and a moving average.
fn zone_at(lo: Fixed) -> LevelZone {
    let stat = to_f64(lo);
    LevelZone {
        lo,
        hi: lo,
        lo_stat: stat,
        hi_stat: stat,
        center: lo,
        center_stat: stat,
        strength: 1.0,
        sources: vec![LevelSource::WeeklySupport, LevelSource::MaSupport],
        side: ZoneSide::Below,
        tf: LevelTimeframe::Weekly,
        role: ZoneRole::Auto,
        zone_id: None,
        raw_lo: lo,
        raw_hi: lo,
        touch_count: None,
        age_bars: None,
        is_first_touch: None,
    }
}

/// A base-low verdict of `provenance` over the zone whose low is `lo`.
fn verdict(provenance: BaseLowProvenance, lo: Option<Fixed>) -> BaseLowResolution {
    BaseLowResolution {
        provenance,
        zone: lo.map(zone_at),
    }
}

/// The kernel's verdicts: the zone at `lo` is the base, is too deep, or no
/// zone lies below the entry.
fn found(lo: i64) -> BaseLowResolution {
    verdict(BaseLowProvenance::Found, Some(px(lo)))
}

fn too_deep(lo: i64) -> BaseLowResolution {
    verdict(BaseLowProvenance::TooDeep, Some(px(lo)))
}

fn absent() -> BaseLowResolution {
    verdict(BaseLowProvenance::Absent, None)
}

/// A KR rectangle breakout at `breakout` (its box bottom 90 % of it), the last
/// close `last`, the kernel's base-low `resolution` made at the entry, ATR
/// `atr_stat`.
fn inputs(breakout: i64, last: i64, resolution: BaseLowResolution, atr_stat: f64) -> SwingInputs {
    let level = px(breakout);
    SwingInputs {
        market: MarketId::Kr,
        last_price: px(last),
        breakout: BreakoutDetection {
            breakout_level: level,
            base_low: Some(px(breakout / 10 * 9)),
            detector: "RECTANGLE".to_owned(),
        },
        support_zone: SupportZone {
            anchor: trigger_level(MarketId::Kr, level).expect("KR entry"),
            resolution,
        },
        atr_14: atr(atr_stat),
    }
}

/// The standard case: breakout 50,000, last 51,000, the base at 48,000, ATR
/// 1,000.
fn standard() -> SwingInputs {
    inputs(50_000, 51_000, found(48_000), 1_000.0)
}

fn run(inputs: &SwingInputs) -> Result<SwingScenario, FactoryRefusal> {
    let (registry, id) = observing(CREATED_NS);
    let record = registry.get(&id).expect("record");
    swing_v1(&S04, record, inputs, &*CALENDAR)
}

fn produced(inputs: &SwingInputs) -> SwingScenario {
    run(inputs).unwrap_or_else(|refusal| panic!("must produce facts: {} {refusal}", refusal.code()))
}

fn refused(inputs: &SwingInputs) -> FactoryRefusal {
    match run(inputs) {
        Ok(scenario) => panic!("must be refused, produced {:?}", scenario.facts),
        Err(refusal) => refusal,
    }
}

/// `(stop, floor, floor_source, atr_floor_widened)` of a produced scenario.
fn stop_of(inputs: &SwingInputs) -> (i64, i64, FloorSource, bool) {
    let scenario = produced(inputs);
    let stop = scenario
        .facts
        .stop_price
        .expect("the swing factory always sets a stop");
    // Whatever the verdict, the scenario's structure level is the floor.
    assert_eq!(
        scenario.facts.structure_floor,
        Some(scenario.provenance.floor)
    );
    (
        stop.raw(),
        scenario.provenance.floor.raw(),
        scenario.provenance.floor_source,
        scenario.provenance.atr_floor_widened,
    )
}

// ------------------------------------------------- selection by policy pin

#[test]
fn the_factory_is_selected_by_its_exact_pin_never_by_strategy_id() {
    assert_eq!(ScenarioFactory::of(&S04), Ok(ScenarioFactory::SwingV1));
    let swing = ScenarioFactory::SwingV1;
    assert_eq!(swing.pin(), "SWING_SCENARIO_FACTORY_V1@1.0.0");
    // STR-27 (intended): the §4-1 X/H factory joins V1; V1 is unchanged.
    // STR-31: the setup factory joins them; V1 and V2 are unchanged.
    // STR-32: V2 joins (the playbook factory, SETUP_SCENARIO_FACTORY_V2); the others unchanged.
    assert_eq!(
        ScenarioFactory::ALL,
        [
            ScenarioFactory::SwingV1,
            ScenarioFactory::SwingV2,
            ScenarioFactory::SetupV1,
            ScenarioFactory::SetupV2,
        ]
    );

    // The pin is the registry's own Scenario policy, not a second vocabulary.
    let registered = policy::builtin();
    let spec = registered
        .get(swing.id(), swing.version())
        .expect("the swing factory is registered at its producer's version");
    assert_eq!(spec.kind(), PolicyKind::Scenario);
    assert_eq!(spec.tier, Tier::A);
    assert_eq!(S04.scenario.policy_refs[0].pin(), swing.pin());

    // Another strategy id with the same pin is the same factory.
    let mut renamed = S04.clone();
    renamed.identity.strategy_id = "S99_ANY_BREAKOUT".to_owned();
    assert_eq!(ScenarioFactory::of(&renamed), Ok(ScenarioFactory::SwingV1));

    // ACCUMULATE pins a factory without a producer.
    assert_eq!(
        ScenarioFactory::of(&ACC),
        Err(FactoryRefusal::UnsupportedFactory {
            pin: "ACC_SCENARIO_FACTORY_V1@1.0.0".to_owned(),
        })
    );
    // Another version of the swing factory is not the one implemented.
    let mut bumped = S04.clone();
    bumped.scenario.policy_refs[0].version = "2.0.0".to_owned();
    assert_eq!(
        ScenarioFactory::of(&bumped),
        Err(FactoryRefusal::UnsupportedFactory {
            pin: "SWING_SCENARIO_FACTORY_V1@2.0.0".to_owned(),
        })
    );
    // A reference that is not a scenario policy is not a factory.
    let mut mistyped = S04.clone();
    mistyped.scenario.policy_refs[0].kind = PolicyKind::Position;
    assert_eq!(
        ScenarioFactory::of(&mistyped).map_err(|refusal| refusal.code()),
        Err("UNSUPPORTED_SCENARIO_FACTORY")
    );
    // None, and two.
    let mut none = S04.clone();
    none.scenario.policy_refs.clear();
    assert_eq!(ScenarioFactory::of(&none), Err(FactoryRefusal::NoFactory));
    let mut two = S04.clone();
    two.scenario
        .policy_refs
        .push(S04.scenario.policy_refs[0].clone());
    assert_eq!(
        ScenarioFactory::of(&two),
        Err(FactoryRefusal::AmbiguousFactory { count: 2 })
    );
    // `swing_v1` refuses by the same selection.
    let (registry, id) = observing(CREATED_NS);
    let record = registry.get(&id).expect("record");
    assert_eq!(
        swing_v1(&none, record, &standard(), &*CALENDAR),
        Err(FactoryRefusal::NoFactory)
    );
    // The pin picks the factory, the factory reads the labels: an ACC
    // package that pinned the swing factory is refused on its labels.
    let mut acc_swing = ACC.clone();
    acc_swing.scenario.policy_refs = S04.scenario.policy_refs.clone();
    assert_eq!(
        swing_v1(&acc_swing, record, &standard(), &*CALENDAR),
        Err(FactoryRefusal::UnsupportedLabel {
            coordinate: "entry",
            label: Some("plan_tranche_price".to_owned()),
        })
    );
}

// ------------------------------------------------- happy path

#[test]
fn a_breakout_becomes_facts_that_on_candidate_ready_accepts() {
    let (registry, id) = observing(CREATED_NS);
    let record = registry.get(&id).expect("record");
    let scenario = swing_v1(&S04, record, &standard(), &*CALENDAR).expect("facts");

    let facts = &scenario.facts;
    assert_eq!(facts.scenario_id, format!("SCN:{id}"));
    assert_eq!(facts.entry_price, px(50_000));
    // floor 48,000 − 0.4 × 1,000 = 47,600: deeper than 1.0 ATR, on the grid.
    assert_eq!(facts.stop_price, Some(px(47_600)));
    assert_eq!(facts.target_price, None);
    assert_eq!(facts.expiry_at_ns, TUE_29_1540_NS);
    // The stop's structural floor is the scenario's structure level (the
    // legacy `structure_lo = _structure_stop`, §7-1 ③.42 / ①).
    assert_eq!(facts.structure_floor, Some(px(48_000)));

    let provenance = &scenario.provenance;
    assert_eq!(provenance.factory, ScenarioFactory::SwingV1);
    assert_eq!(provenance.breakout_level, px(50_000));
    assert_eq!(provenance.breakout_detector, "RECTANGLE");
    assert_eq!(provenance.detector_base_low, Some(px(45_000)));
    assert_eq!(provenance.floor, px(48_000));
    assert_eq!(provenance.floor_source, FloorSource::BaseLow);
    assert_eq!(provenance.floor_source.code(), "base_low");
    assert_eq!(provenance.support_zone, "weekly_support+ma_support");
    assert!(!provenance.atr_floor_widened);

    // The kernel builds revision 1 from exactly these facts.
    let envelope = on_candidate_ready(record, facts, &S04).expect("scenario");
    assert_eq!(envelope.scenario_id(), facts.scenario_id);
    let coordinates = envelope.coordinates();
    assert_eq!(coordinates.entry(), px(50_000));
    assert_eq!(coordinates.stop(), Some(px(47_600)));
    assert_eq!(coordinates.target(), None);
    assert_eq!(coordinates.expiry_at_ns(), TUE_29_1540_NS);
    assert_eq!(coordinates.structure_floor(), Some(px(48_000)));

    // Same inputs, same facts; the id is the candidate's alone.
    assert_eq!(
        swing_v1(&S04, record, &standard(), &*CALENDAR),
        Ok(scenario.clone())
    );
    assert_eq!(scenario_id(&id), facts.scenario_id);

    // A 52-week breakout stamps no base low of its own: the same facts, and
    // the provenance says so.
    let mut momentum = standard();
    momentum.breakout.base_low = None;
    momentum.breakout.detector = "MOMENTUM_52W".to_owned();
    let from_momentum = swing_v1(&S04, record, &momentum, &*CALENDAR).expect("facts");
    assert_eq!(from_momentum.facts, scenario.facts);
    assert_eq!(from_momentum.provenance.detector_base_low, None);
    assert_eq!(from_momentum.provenance.breakout_detector, "MOMENTUM_52W");
    assert_eq!(from_momentum.provenance.floor, px(48_000));
}

#[test]
fn the_constants_are_the_legacy_values() {
    assert_eq!(TRIGGER_LEVEL, "trigger_level");
    assert_eq!(BASE_LOW, "base_low");
    assert_eq!(QUEUE_TTL_5_TRADING_DAYS, "queue_ttl_5_trading_days");
    assert_eq!(STOP_BUFFER_ATR, 0.4);
    assert_eq!(MIN_STOP_ATR, 1.0);
    assert_eq!(BASE_MAX_ATR, 3.0);
    assert_eq!(STALE_BREAKOUT_PERCENT, 10);
    assert_eq!(QUEUE_TTL_TRADING_DAYS, 5);
    assert_eq!(REACH_ATR_PER_SESSION, 1.5);
    assert_eq!(REACH_MAX_PERCENT_OF_PRICE, 30);
}

// ------------------------------------------------- labels

#[test]
fn every_label_without_a_rule_is_refused_in_coordinate_order() {
    let (registry, id) = observing(CREATED_NS);
    let record = registry.get(&id).expect("record");
    let refusal = |ir: &NormalizedStrategyIr| {
        swing_v1(ir, record, &standard(), &*CALENDAR).expect_err("label refused")
    };
    let label = |coordinate: &'static str, label: Option<&str>| FactoryRefusal::UnsupportedLabel {
        coordinate,
        label: label.map(str::to_owned),
    };

    // The authored declared-only package: a 1.0R / 3.0R ladder target.
    assert_eq!(
        refusal(&S04_LADDER),
        label("target", Some("r_multiple_ladder"))
    );
    assert_eq!(
        refusal(&S04_LADDER).to_string(),
        "the scenario factory has no rule for coordinate target = r_multiple_ladder"
    );
    // Entry before target.
    let mut entry = S04_LADDER.clone();
    entry.scenario.coordinates.entry = "prior_high".to_owned();
    assert_eq!(refusal(&entry), label("entry", Some("prior_high")));
    // A stop the package declares absent is not `base_low`.
    let mut no_stop = S04.clone();
    no_stop.scenario.coordinates.stop = None;
    assert_eq!(refusal(&no_stop), label("stop", None));
    assert_eq!(
        refusal(&no_stop).to_string(),
        "the scenario factory has no rule for coordinate stop = NONE"
    );
    let mut stop = S04.clone();
    stop.scenario.coordinates.stop = Some("swing_low".to_owned());
    assert_eq!(refusal(&stop), label("stop", Some("swing_low")));
    let mut expiry = S04.clone();
    expiry.scenario.coordinates.expiry = "queue_ttl_3_trading_days".to_owned();
    assert_eq!(
        refusal(&expiry),
        label("expiry", Some("queue_ttl_3_trading_days"))
    );
    // Labels are judged before the market: a US instrument on the ladder
    // package reports the label.
    let mut us = standard();
    us.market = MarketId::Us;
    assert_eq!(
        swing_v1(&S04_LADDER, record, &us, &*CALENDAR),
        Err(label("target", Some("r_multiple_ladder")))
    );
}

// ------------------------------------------------- market and calendar

/// 2026-10-28 (Wednesday) 10:00 EDT (UTC−4).
const US_CREATED_NS: i64 = 1_793_196_000 * SECOND_NS;
/// 2026-11-04 (Wednesday) 10:00 EST (UTC−5): the 5th NYSE trading day after
/// the creation (Oct 29, 30, Nov 2, 3, 4), across the 2026-11-01 fall-back.
const US_EXPIRY_NS: i64 = 1_793_804_400 * SECOND_NS;

/// A US price in dollars at scale 4 — the SEC Rule 612 band scale, the one
/// a sub-dollar tick needs.
fn usd(raw: i64) -> Fixed {
    Fixed::new(raw, 4).expect("scale 4")
}

/// The canonical S04 on a US instrument: the same package, the same
/// factory, the market adapter is the instrument's tick grid and calendar.
/// A rectangle breakout at $150.037 (off the cent grid), last $151.20, the
/// kernel's base at $146.00, ATR $3.00.
#[test]
fn a_us_breakout_becomes_facts_on_the_us_grid_and_the_new_york_clock() {
    let mut registry = CandidateRegistry::new();
    let signal = DiscoverySignal::new(
        InstrumentId::new("US:AAPL").expect("instrument"),
        SCOPE,
        Horizon::Days,
        pit(US_CREATED_NS),
    )
    .expect("signal");
    let id = registry
        .discover(&signal, &S04.identity, DiscoveryAxis::Structural)
        .expect("discover")
        .candidate_id;
    registry
        .advance(&id, CandidateState::Observing, US_CREATED_NS)
        .expect("observe");
    let record = registry.get(&id).expect("record");
    let nyse = UsRuleCalendar::nyse("golden-us").expect("NYSE calendar");

    let level = usd(1_500_370);
    // SEC Rule 612: $0.01 at and above $1, nearest.
    let entry = trigger_level(MarketId::Us, level).expect("US entry");
    assert_eq!(entry, usd(1_500_400));
    let inputs = SwingInputs {
        market: MarketId::Us,
        last_price: usd(1_512_000),
        breakout: BreakoutDetection {
            breakout_level: level,
            base_low: Some(usd(1_400_000)),
            detector: "RECTANGLE".to_owned(),
        },
        support_zone: SupportZone {
            anchor: entry,
            resolution: verdict(BaseLowProvenance::Found, Some(usd(1_460_000))),
        },
        atr_14: AtrValue::new(3.0, 4).expect("atr"),
    };
    let scenario = swing_v1(&S04, record, &inputs, &nyse).expect("US facts");
    let facts = &scenario.facts;
    assert_eq!(facts.entry_price, usd(1_500_400));
    // floor $146.00 − 0.4 × $3.00: the buffer is legacy's float
    // 1.2000000000000002, a $1.2001 delta rounded up, so $144.7999 — deeper
    // than 1.0 ATR — and down to the cent, $144.79 (legacy's float pipeline
    // lands on the same tick).
    assert_eq!(facts.stop_price, Some(usd(1_447_900)));
    assert_eq!(facts.target_price, None);
    assert_eq!(scenario.provenance.floor_source, FloorSource::BaseLow);
    assert!(!scenario.provenance.atr_floor_widened);
    // The same 10:00 New York wall clock five trading days on: 7 days and one
    // hour of UTC, since the clocks fell back on the Sunday between.
    assert_eq!(facts.expiry_at_ns, US_EXPIRY_NS);
    assert_eq!(US_EXPIRY_NS - US_CREATED_NS, 7 * DAY_NS + 3_600 * SECOND_NS);
    on_candidate_ready(record, facts, &S04).expect("the kernel takes the US facts");
    assert_eq!(
        swing_v1(&S04, record, &inputs, &nyse),
        Ok(scenario.clone()),
        "same inputs, same facts"
    );

    // A US price that cannot hold its own tick is the kernel's refusal, never
    // a rounded guess; a KR calendar cannot count a US instrument's days.
    assert_eq!(
        trigger_level(MarketId::Us, px(150)).map_err(|refusal| refusal.code()),
        Err("KERNEL_REFUSED")
    );
    assert_eq!(
        swing_v1(&S04, record, &inputs, &*CALENDAR),
        Err(FactoryRefusal::CalendarMarketMismatch {
            instrument: MarketId::Us,
            calendar: MarketId::Kr,
        })
    );
}

#[test]
fn the_calendar_must_be_the_instruments() {
    let nyse = UsRuleCalendar::nyse("golden-us").expect("NYSE calendar");
    let (registry, id) = observing(CREATED_NS);
    let record = registry.get(&id).expect("record");
    assert_eq!(
        swing_v1(&S04, record, &standard(), &nyse),
        Err(FactoryRefusal::CalendarMarketMismatch {
            instrument: MarketId::Kr,
            calendar: MarketId::Us,
        })
    );
}

// ------------------------------------------------- malformed inputs

#[test]
fn an_input_off_the_breakout_levels_grid_is_refused() {
    let fine = Fixed::new(5_100_000, 2).expect("scale 2");
    let mixed = |field: &'static str, found: u8| FactoryRefusal::MixedScale {
        field,
        expected: 0,
        found,
    };

    let mut last = standard();
    last.last_price = fine;
    assert_eq!(refused(&last), mixed("last_price", 2));
    let mut base = standard();
    base.breakout.base_low = Some(fine);
    assert_eq!(refused(&base), mixed("base_low", 2));
    let mut anchor = standard();
    anchor.support_zone.anchor = Fixed::new(5_000_000, 2).expect("scale 2");
    assert_eq!(refused(&anchor), mixed("support_zone.anchor", 2));
    let mut low = standard();
    low.support_zone.resolution = verdict(
        BaseLowProvenance::Found,
        Some(Fixed::new(4_800_000, 2).expect("scale 2")),
    );
    assert_eq!(refused(&low), mixed("support_zone.low", 2));
    let mut atr_scale = standard();
    atr_scale.atr_14 = AtrValue::new(1_000.0, 1).expect("atr");
    assert_eq!(refused(&atr_scale), mixed("atr_14", 1));
    // An absent zone and an absent detector base have no scale to disagree
    // with.
    let mut no_zone = standard();
    no_zone.support_zone.resolution = absent();
    assert!(run(&no_zone).is_ok());
    let mut no_base = standard();
    no_base.breakout.base_low = None;
    assert!(run(&no_base).is_ok());
}

#[test]
fn non_positive_prices_and_a_breakout_below_one_tick_are_refused() {
    for last in [0, -1] {
        let mut zero = standard();
        zero.last_price = px(last);
        assert_eq!(
            refused(&zero),
            FactoryRefusal::NotPositive {
                field: "last_price"
            }
        );
    }
    let mut level = standard();
    level.breakout.breakout_level = px(0);
    assert_eq!(
        refused(&level),
        FactoryRefusal::NotPositive {
            field: "breakout_level"
        }
    );

    // 0.4 KRW rounds to the nearest 1 KRW tick: zero.
    let tenth = |raw: i64| Fixed::new(raw, 1).expect("scale 1");
    let sub_tick = SwingInputs {
        market: MarketId::Kr,
        last_price: tenth(4),
        breakout: BreakoutDetection {
            breakout_level: tenth(4),
            base_low: Some(tenth(3)),
            detector: "RECTANGLE".to_owned(),
        },
        support_zone: SupportZone {
            anchor: tenth(4),
            resolution: absent(),
        },
        atr_14: AtrValue::new(0.1, 1).expect("atr"),
    };
    assert_eq!(
        refused(&sub_tick),
        FactoryRefusal::DegenerateEntry {
            breakout_level: tenth(4)
        }
    );
    // One more tenth rounds half up to 1 KRW, a positive entry.
    assert_eq!(trigger_level(MarketId::Kr, tenth(5)), Ok(tenth(10)));
}

// ------------------------------------------------- entry and stale gate

#[test]
fn the_entry_is_the_breakout_level_on_the_tick_grid_nearest() {
    let entry = |raw: i64| trigger_level(MarketId::Kr, px(raw)).map(|price| price.raw());
    // 20,000 – 50,000 KRW: 50 KRW ticks. Below half down, an exact half up.
    assert_eq!(entry(48_024), Ok(48_000));
    assert_eq!(entry(48_025), Ok(48_050));
    assert_eq!(entry(48_026), Ok(48_050));
    // Across the 50,000 band edge the input's band decides.
    assert_eq!(entry(49_990), Ok(50_000));
    // 50,000 – 200,000 KRW: 100 KRW ticks.
    assert_eq!(entry(50_049), Ok(50_000));
    assert_eq!(entry(50_050), Ok(50_100));
    // Already on the grid: unchanged.
    assert_eq!(entry(50_000), Ok(50_000));

    // The facts carry the rounded entry.
    let scenario = produced(&inputs(48_024, 48_100, found(46_000), 1_000.0));
    assert_eq!(scenario.facts.entry_price, px(48_000));
    assert_eq!(scenario.provenance.breakout_level, px(48_024));
}

#[test]
fn the_stale_gate_is_strict_at_ten_percent_and_reads_the_rounded_entry() {
    // Entry 45,000: a last price of 50,000 is exactly 10 % above — allowed.
    assert!(run(&inputs(45_000, 50_000, found(44_000), 1_000.0)).is_ok());
    // One won more is past the gate.
    assert_eq!(
        refused(&inputs(45_000, 50_001, found(44_000), 1_000.0)),
        FactoryRefusal::StaleBreakout {
            last: px(50_001),
            entry: px(45_000),
        }
    );
    // 45,024 rounds to 45,000: against the raw level 50,001 would be 9.95 %,
    // against the entry it is stale.
    assert_eq!(
        refused(&inputs(45_024, 50_001, found(44_000), 1_000.0)).code(),
        "STALE_BREAKOUT"
    );
    // A last price at or below the entry never is.
    assert!(run(&inputs(45_000, 45_000, found(44_000), 1_000.0)).is_ok());
    assert!(run(&inputs(45_000, 30_000, found(44_000), 1_000.0)).is_ok());
}

/// The reach gate after the stale gate: with an ATR under 10 / 7.5 ≈ 1.33 %
/// of the price, a gap between 7.5 ATR and 10 % passes the stale gate and is
/// refused as out of reach.
#[test]
fn the_reach_gate_refuses_what_the_stale_gate_lets_through() {
    // ATR 600 at ~54,500 is 1.1 %; 1.5 × 600 × 5 = 4,500.
    assert!(run(&inputs(50_000, 54_500, found(48_500), 600.0)).is_ok());
    // One won further: 4,501 = 8.3 % of the last price, inside the stale gate.
    assert_eq!(
        refused(&inputs(50_000, 54_501, found(48_500), 600.0)),
        FactoryRefusal::EntryUnreachable {
            last: px(54_501),
            entry: px(50_000),
        }
    );
    // A fractional horizon (1.5 × 600.1 × 5 = 4,500.75) keeps the real
    // comparison: 4,500 is within reach, 4,501 is not.
    assert!(run(&inputs(50_000, 54_500, found(48_500), 600.1)).is_ok());
    assert_eq!(
        refused(&inputs(50_000, 54_501, found(48_500), 600.1)).code(),
        "ENTRY_UNREACHABLE"
    );
    // Legacy order: the stale gate first, the reach gate before the zone
    // anchor and the stop.
    assert_eq!(
        refused(&inputs(50_000, 56_000, found(48_500), 600.0)).code(),
        "STALE_BREAKOUT"
    );
    let mut elsewhere = inputs(50_000, 54_501, found(48_500), 600.0);
    elsewhere.support_zone.anchor = px(50_100);
    assert_eq!(refused(&elsewhere).code(), "ENTRY_UNREACHABLE");
}

#[test]
fn the_reach_horizon_is_the_smaller_of_the_atr_span_and_thirty_percent() {
    let reach = |last: i64, entry: i64, atr_stat: f64| {
        entry_unreachable(px(last), px(entry), atr(atr_stat))
    };
    // 7.5 ATR = 75,000 > 30 % of 100,000: the price cap binds, exactly.
    assert_eq!(reach(100_000, 70_000, 10_000.0), Ok(false));
    assert_eq!(reach(100_000, 69_999, 10_000.0), Ok(true));
    // 7.5 ATR = 4,500 < 30,000: the ATR span binds.
    assert_eq!(reach(100_000, 95_500, 600.0), Ok(false));
    assert_eq!(reach(100_000, 95_499, 600.0), Ok(true));
    // At or above the last price nothing is out of reach.
    assert_eq!(reach(100_000, 100_000, 1e-9), Ok(false));
    assert_eq!(reach(100_000, 100_100, 1e-9), Ok(false));
    // The horizon is floored onto a finer grid too: 1,000.00 − 955.00 = 45.00
    // is within 1.5 × 6.0 × 5 = 45.00; one hundredth more is not.
    let hundredths = |raw: i64| Fixed::new(raw, 2).expect("scale 2");
    let six = AtrValue::new(6.0, 2).expect("atr");
    assert_eq!(
        entry_unreachable(hundredths(100_000), hundredths(95_500), six),
        Ok(false)
    );
    assert_eq!(
        entry_unreachable(hundredths(100_000), hundredths(95_499), six),
        Ok(true)
    );

    // Legacy skips the gate on a missing price; here it is refused.
    assert!(matches!(
        reach(0, 95_500, 600.0),
        Err(KernelError::InvalidParameter { name: "last", .. })
    ));
    assert!(matches!(
        reach(100_000, 0, 600.0),
        Err(KernelError::InvalidParameter { name: "entry", .. })
    ));
    assert_eq!(
        entry_unreachable(hundredths(100_000), px(95_500), atr(600.0)),
        Err(KernelError::MixedScale { left: 0, right: 2 })
    );
    assert_eq!(
        entry_unreachable(px(100_000), px(95_500), six),
        Err(KernelError::MixedScale { left: 0, right: 2 })
    );
}

#[test]
fn the_support_zone_must_be_selected_at_the_entry() {
    let mut elsewhere = standard();
    elsewhere.support_zone.anchor = px(50_100);
    assert_eq!(
        refused(&elsewhere),
        FactoryRefusal::ZoneAnchorMismatch {
            anchor: px(50_100),
            entry: px(50_000),
        }
    );
    // Selected at the raw breakout level instead of the rounded entry.
    let mut raw = inputs(48_024, 48_100, found(46_000), 1_000.0);
    raw.support_zone.anchor = px(48_024);
    assert_eq!(
        refused(&raw),
        FactoryRefusal::ZoneAnchorMismatch {
            anchor: px(48_024),
            entry: px(48_000),
        }
    );
}

// ------------------------------------------------- the base_low stop

/// The floor is the kernel's verdict at the entry, mapped as legacy maps it:
/// a found zone's low, and the breakout level when the zone is too deep or
/// absent. The stop arithmetic runs on top of it unchanged.
#[test]
fn the_floor_is_the_kernels_base_low_verdict() {
    // The base: 47,000 − 400 = 46,600.
    assert_eq!(
        stop_of(&inputs(50_000, 51_000, found(47_000), 1_000.0)),
        (46_600, 47_000, FloorSource::BaseLow, false)
    );
    // Too deep: back to the breakout level, whose buffered stop 49,600 is
    // widened to 1.0 ATR below the entry.
    assert_eq!(
        stop_of(&inputs(50_000, 51_000, too_deep(46_999), 1_000.0)),
        (49_000, 50_000, FloorSource::BaseLowTooDeep, true)
    );
    // No zone below the entry.
    assert_eq!(
        stop_of(&inputs(50_000, 51_000, absent(), 1_000.0)),
        (49_000, 50_000, FloorSource::BaseLowAbsent, true)
    );
    // One won below the entry is a base, and the ATR floor still widens.
    assert_eq!(
        stop_of(&inputs(50_000, 51_000, found(49_999), 1_000.0)),
        (49_000, 49_999, FloorSource::BaseLow, true)
    );
    assert_eq!(FloorSource::BaseLowAbsent.code(), "base_low_absent");
    assert_eq!(FloorSource::BaseLowTooDeep.code(), "base_low_too_deep");
}

/// A verdict the kernel cannot give at the entry is refused, never mapped: a
/// found verdict without its zone, a zone low that is not below the entry, an
/// absent verdict with a zone, and a verdict that measured nothing.
#[test]
fn a_base_low_verdict_the_kernel_cannot_give_is_refused() {
    for resolution in [
        verdict(BaseLowProvenance::Found, None),
        found(50_000),
        verdict(BaseLowProvenance::Absent, Some(px(48_000))),
        verdict(BaseLowProvenance::NoInput, None),
    ] {
        let case = format!("{resolution:?}");
        let refusal = refused(&inputs(50_000, 51_000, resolution, 1_000.0));
        assert_eq!(refusal.code(), "SUPPORT_ZONE_INCONSISTENT", "{case}");
    }
}

#[test]
fn the_one_atr_floor_only_widens_and_the_stop_rounds_down_to_the_tick() {
    // 49,400 − 400 = 49,000 = entry − 1.0 ATR: at the floor, not moved.
    assert_eq!(
        stop_of(&inputs(50_000, 51_000, found(49_400), 1_000.0)),
        (49_000, 49_400, FloorSource::BaseLow, false)
    );
    // One won shallower: 49,001 is inside 1.0 ATR and is widened to 49,000.
    assert_eq!(
        stop_of(&inputs(50_000, 51_000, found(49_401), 1_000.0)),
        (49_000, 49_401, FloorSource::BaseLow, true)
    );
    // An unmoved stop off the 50 KRW grid rounds down: 47,630 → 47,600.
    assert_eq!(
        stop_of(&inputs(50_000, 51_000, found(48_030), 1_000.0)),
        (47_600, 48_030, FloorSource::BaseLow, false)
    );
    // A widened stop too: 50,000 − 1,000.5 = 48,999.5 → 48,999 → 48,950.
    assert_eq!(
        stop_of(&inputs(50_000, 51_000, absent(), 1_000.5)),
        (48_950, 50_000, FloorSource::BaseLowAbsent, true)
    );
    // The buffer rounds away from the entry: 0.4 × 1,000.5 = 400.2 → 401, so
    // 47,000 − 401 = 46,599 → 46,550 — legacy's 46,599.8 floored to the tick.
    assert_eq!(
        stop_of(&inputs(50_000, 51_000, found(47_000), 1_000.5)),
        (46_550, 47_000, FloorSource::BaseLow, false)
    );
    // With the widening, every stop keeps at least 1.0 ATR below the entry.
    for low in [47_000, 48_000, 49_000, 49_500, 49_999] {
        let (stop, ..) = stop_of(&inputs(50_000, 51_000, found(low), 1_000.0));
        assert!(50_000 - stop >= 1_000, "{low}: {stop}");
    }
}

#[test]
fn a_stop_not_strictly_between_zero_and_the_entry_is_refused() {
    let not_above_zero = FactoryRefusal::DegenerateStop {
        reason: "the stop is not above zero",
    };
    // 1,000 KRW with an ATR of 1,500: the widened stop is −500.
    assert_eq!(
        refused(&inputs(1_000, 1_000, absent(), 1_500.0)),
        not_above_zero
    );
    // 2.0 KRW at scale 1 with an ATR of 1.2: 0.8 KRW rounds down to the 1 KRW
    // tick below it, zero.
    let tenth = |raw: i64| Fixed::new(raw, 1).expect("scale 1");
    let pennies = SwingInputs {
        market: MarketId::Kr,
        last_price: tenth(20),
        breakout: BreakoutDetection {
            breakout_level: tenth(20),
            base_low: None,
            detector: "MOMENTUM_52W".to_owned(),
        },
        support_zone: SupportZone {
            anchor: tenth(20),
            resolution: absent(),
        },
        atr_14: AtrValue::new(1.2, 1).expect("atr"),
    };
    assert_eq!(refused(&pennies), not_above_zero);
    // A vanishing ATR under a breakout level half a tick above the entry: the
    // widened stop is the entry itself.
    assert_eq!(
        refused(&inputs(50_040, 50_000, absent(), 1e-12)),
        FactoryRefusal::DegenerateStop {
            reason: "the stop is not below the entry",
        }
    );
}

#[test]
fn a_kernel_refusal_is_surfaced_not_repaired() {
    // Above the entry, the reach horizon 7.5e20 KRW leaves i64 first ...
    assert_eq!(
        refused(&inputs(50_000, 51_000, found(48_000), 1e20)),
        FactoryRefusal::Kernel(KernelError::Overflow)
    );
    // ... at the entry the reach gate computes none, and the 0.4 ATR stop
    // buffer of 4e19 KRW does.
    assert_eq!(
        refused(&inputs(50_000, 50_000, found(48_000), 1e20)),
        FactoryRefusal::Kernel(KernelError::Overflow)
    );
}

// ------------------------------------------------- the queue expiry

#[test]
fn the_expiry_is_the_fifth_trading_day_at_the_creation_local_time() {
    let expiry = |created_ns: i64, calendar: &TradingDaySet| {
        let (registry, id) = observing(created_ns);
        let record = registry.get(&id).expect("record");
        swing_v1(&S04, record, &standard(), calendar).map(|scenario| scenario.facts.expiry_at_ns)
    };
    // Monday 15:40 → the next Monday 15:40 on a plain week ...
    assert_eq!(
        expiry(CREATED_NS, &kr_calendar(OCT_30, &[])),
        Ok(MON_28_1540_NS)
    );
    // ... and Tuesday 15:40 when Thursday is a holiday.
    assert_eq!(expiry(CREATED_NS, &CALENDAR), Ok(TUE_29_1540_NS));
    // Monday 08:30 KST is Sunday in UTC; the count starts on the local Monday
    // and ends the next Monday (the UTC date would end on a Saturday).
    assert_eq!(expiry(MON_28_0830_NS, &CALENDAR), Ok(OCT_05_0830_NS));
    // A calendar that ends on the target day knows it; one day short does not.
    assert_eq!(
        expiry(CREATED_NS, &kr_calendar(SEP_29, &[SEP_24])),
        Ok(TUE_29_1540_NS)
    );
    assert_eq!(
        expiry(CREATED_NS, &kr_calendar(SEP_28, &[SEP_24])),
        Err(FactoryRefusal::CalendarUnknown {
            created_at_ns: CREATED_NS
        })
    );
}

// ------------------------------------------------- identity and codes

#[test]
fn the_scenario_id_is_the_candidates_own() {
    let first = CandidateId::new(
        SAMSUNG,
        "S04_SWING_BREAKOUT",
        "1.0.0",
        SCOPE,
        Horizon::Days,
        1,
    )
    .expect("id");
    let second = CandidateId::new(
        SAMSUNG,
        "S04_SWING_BREAKOUT",
        "1.0.0",
        SCOPE,
        Horizon::Days,
        2,
    )
    .expect("id");
    assert_eq!(
        scenario_id(&first),
        "SCN:KRX:005930:S04_SWING_BREAKOUT@1.0.0:D1_BREAKOUT:DAYS:1"
    );
    assert_ne!(scenario_id(&first), scenario_id(&second));
}

#[test]
fn every_refusal_has_a_distinct_stable_code() {
    let samples = [
        FactoryRefusal::NoFactory,
        FactoryRefusal::AmbiguousFactory { count: 2 },
        FactoryRefusal::UnsupportedFactory {
            pin: "X@1.0.0".to_owned(),
        },
        FactoryRefusal::UnsupportedLabel {
            coordinate: "target",
            label: None,
        },
        FactoryRefusal::CalendarMarketMismatch {
            instrument: MarketId::Kr,
            calendar: MarketId::Us,
        },
        FactoryRefusal::MixedScale {
            field: "atr_14",
            expected: 0,
            found: 1,
        },
        FactoryRefusal::NotPositive {
            field: "last_price",
        },
        FactoryRefusal::DegenerateEntry {
            breakout_level: px(0),
        },
        FactoryRefusal::StaleBreakout {
            last: px(2),
            entry: px(1),
        },
        FactoryRefusal::EntryUnreachable {
            last: px(2),
            entry: px(1),
        },
        FactoryRefusal::ZoneAnchorMismatch {
            anchor: px(2),
            entry: px(1),
        },
        FactoryRefusal::SupportZoneInconsistent { reason: "x" },
        FactoryRefusal::NoInvalidationStructure { reason: "x" },
        FactoryRefusal::NoHardStopCushion,
        FactoryRefusal::DegenerateStop { reason: "x" },
        FactoryRefusal::SetupNotLive { reason: "x" },
        FactoryRefusal::CalendarUnknown { created_at_ns: 0 },
        FactoryRefusal::Kernel(KernelError::Overflow),
    ];
    let codes: BTreeSet<&str> = samples.iter().map(FactoryRefusal::code).collect();
    assert_eq!(codes.len(), samples.len());
    assert_eq!(
        codes,
        BTreeSet::from([
            "AMBIGUOUS_SCENARIO_FACTORY",
            "CALENDAR_MARKET_MISMATCH",
            "CALENDAR_UNKNOWN",
            "DEGENERATE_ENTRY",
            "DEGENERATE_STOP",
            "ENTRY_UNREACHABLE",
            "KERNEL_REFUSED",
            "MIXED_SCALE",
            "NOT_POSITIVE",
            "NO_HARD_STOP_CUSHION",
            "NO_INVALIDATION_STRUCTURE",
            "NO_SCENARIO_FACTORY",
            "SETUP_NOT_LIVE",
            "STALE_BREAKOUT",
            "SUPPORT_ZONE_INCONSISTENT",
            "UNSUPPORTED_LABEL",
            "UNSUPPORTED_SCENARIO_FACTORY",
            "ZONE_ANCHOR_MISMATCH",
        ])
    );
}

// ------------------------------------------------- SETUP_SCENARIO_FACTORY_V1

static S04_1_4_0: LazyLock<String> = LazyLock::new(|| {
    lf(include_str!(
        "../../../strategies/packages/S04_SWING_BREAKOUT/1.4.0/strategy.toml"
    ))
});

/// `S04_SWING_BREAKOUT@1.5.0`'s guards (`plan/impl/STR-31-setups.md` §4).
const SETUP_CAN_ARM: &str =
    "setup_arm AND (NOT setup_needs_rvol OR rvol_band == 'CONFIRMED' OR rvol_band == 'SOFT_ZONE')";
const SETUP_CAN_TRIGGER: &str = "setup_fire AND (NOT setup_needs_rvol OR (tick_rvol >= 2.0 AND session_turnover >= turnover_floor))";

/// The requirement a setup rule's policy makes its package declare.
const SETUPS_REQUIRED: &str = r#"[[data_contract.required]]
capability = "STRUCTURE.SETUPS"
max_staleness_ms = 35100000
authority = "REQUIRED"
trigger = "SCHEDULED"
"#;

/// `source` with the one line that starts with `prefix` replaced by `line` —
/// dropped when `line` is empty.
fn replace_line(source: &str, prefix: &str, line: &str) -> String {
    let mut found = 0;
    let mut lines: Vec<&str> = Vec::new();
    for current in source.lines() {
        if current.starts_with(prefix) {
            found += 1;
            if !line.is_empty() {
                lines.push(line);
            }
        } else {
            lines.push(current);
        }
    }
    assert_eq!(found, 1, "one line starts with {prefix}");
    lines.join("\n") + "\n"
}

/// `S04_SWING_BREAKOUT@1.4.0` moved onto the setup model as 1.5.0 is
/// (`plan/impl/STR-31-setups.md` §2, §4) and pinned to the discovery rule
/// `rule`: the setup factory and its entry label, the §4 guards, no Family
/// gate, `STRUCTURE.SETUPS` required, `entry_opportunities` = `opportunities`
/// (a TOML array). Everything else — `SWING_PM_V4` and its values, trigger TF
/// M15, the §4-1 tranche and loss policies — is 1.4.0's.
fn setup_package(rule: &str, opportunities: &str) -> String {
    let mut source = S04_1_4_0.clone();
    for (prefix, line) in [
        ("version = \"1.4.0\"", "version = \"1.5.0\"".to_owned()),
        (
            "policy_ref = \"D1_BREAKOUT_DETECTORS_V1\"",
            format!("policy_ref = \"{rule}\""),
        ),
        (
            "policy_refs = ",
            "policy_refs = [\"SETUP_SCENARIO_FACTORY_V1\"]".to_owned(),
        ),
        (
            "entry_opportunities = ",
            format!("entry_opportunities = {opportunities}"),
        ),
        ("entry = ", format!("entry = \"{SETUP_ENTRY_LINE}\"")),
        ("can_arm = ", format!("can_arm = \"{SETUP_CAN_ARM}\"")),
        (
            "can_trigger = ",
            format!("can_trigger = \"{SETUP_CAN_TRIGGER}\"\ninvalidate = \"setup_x_broken\""),
        ),
        ("eligible_families = ", String::new()),
    ] {
        source = replace_line(&source, prefix, &line);
    }
    let optional = "\n[[data_contract.optional]]";
    assert!(source.contains(optional), "1.4.0 declares optional data");
    source.replacen(optional, &format!("\n{SETUPS_REQUIRED}{optional}"), 1)
}

/// The setup package on the base breakouts (A1–A9 on T2, A5 and A8 on T3).
static SETUP_BREAKOUT: LazyLock<NormalizedStrategyIr> = LazyLock::new(|| {
    compile_ir(&setup_package(
        "D1_SETUPS_BREAKOUT_V1",
        r#"["T2_LINE_CROSS", "T3_CLOSE_CONFIRM"]"#,
    ))
});

/// The setup package on the retests (B1, B2 on T4).
static SETUP_RETEST: LazyLock<NormalizedStrategyIr> = LazyLock::new(|| {
    compile_ir(&setup_package(
        "D1_SETUPS_RETEST_V1",
        r#"["T4_LIMIT_AT_LINE"]"#,
    ))
});

const A2_T2: &str = "D1_SETUP_A2_BOX_BREAKOUT_T2";
const B1_T4: &str = "D1_SETUP_B1_PIVOT_RETEST_T4";

fn fixed(raw: i64, scale: u8) -> Fixed {
    Fixed::new(raw, scale).expect("scale")
}

/// A registry holding one setup candidate of `ir` on `scope`, created and
/// observed at `created_ns` — its detection at `created_ns − 3` (`pit`).
fn setup_candidate(
    ir: &NormalizedStrategyIr,
    instrument: &str,
    scope: &str,
    created_ns: i64,
) -> (CandidateRegistry, CandidateId) {
    let mut registry = CandidateRegistry::new();
    let signal = DiscoverySignal::new(
        InstrumentId::new(instrument).expect("instrument"),
        scope,
        Horizon::Days,
        pit(created_ns),
    )
    .expect("signal");
    let id = registry
        .discover(&signal, &ir.identity, DiscoveryAxis::Structural)
        .expect("discover")
        .candidate_id;
    registry
        .advance(&id, CandidateState::Observing, created_ns)
        .expect("observe");
    (registry, id)
}

/// KR inputs of a candidate created at [`CREATED_NS`]: the published lines
/// `entry` and `invalidation`, the last M15 close 50,500 and ATR 1,000 on the
/// lane's scale 0.
fn kr_setup(entry: Fixed, invalidation: Fixed, timing: Timing) -> SetupInputs {
    SetupInputs {
        market: MarketId::Kr,
        last_price: px(50_500),
        entry,
        invalidation,
        detected_at_ns: CREATED_NS - 3,
        timing,
        atr_14: atr(1_000.0),
    }
}

/// `E` meets the tick grid by its timing — up for a line the price has to
/// reach, down for T4's resting limit — and `X` always down, both onto the
/// lane's scale whatever scale the fact was published at (KRX bands and Rule
/// 612, `plan/impl/STR-31-setups.md` §3 step 2).
#[test]
fn setup_factory_rounds_kr_us_ticks() {
    // KR, T2: E 50,012.345678 (the fact's six decimals) up onto the 100-won
    // tick of 50,000–200,000 = 50,100; X 47,980.5 down onto the 50-won tick of
    // 20,000–50,000 = 47,950; H = 47,950 − ⌈0.5 × 1,000⌉ = 47,450, X − H =
    // 500; E − H = 2,650 is 5.3 % of E, under the 8 % cap; the last close
    // 50,500 is 0.8 % above E.
    let published_e = fixed(50_012_345_678, 6);
    let published_x = fixed(479_805, 1);
    let (registry, id) = setup_candidate(&SETUP_BREAKOUT, SAMSUNG, A2_T2, CREATED_NS);
    let record = registry.get(&id).expect("record");
    let t2 = kr_setup(published_e, published_x, Timing::LineCross);
    let scenario = setup_scenario(&SETUP_BREAKOUT, record, &t2, &*CALENDAR).expect("facts");
    let facts = &scenario.facts;
    assert_eq!(facts.scenario_id, format!("SCN:{id}"));
    assert_eq!(
        (
            facts.entry_price,
            facts.stop_price,
            facts.structure_floor,
            facts.target_price
        ),
        (px(50_100), Some(px(47_450)), Some(px(47_950)), None)
    );
    // The 5th trading day at the creation's local time, over the Thursday
    // holiday — V1's queue expiry.
    assert_eq!(facts.expiry_at_ns, TUE_29_1540_NS);
    let provenance = &scenario.provenance;
    assert_eq!(provenance.factory, ScenarioFactory::SetupV1);
    assert!(provenance.factory.is_invalidation_model());
    assert_eq!(provenance.breakout_level, published_e, "E as published");
    assert_eq!(provenance.breakout_detector, "a2_box_breakout_t2");
    assert_eq!(
        provenance.detector_base_low,
        Some(published_x),
        "X as published"
    );
    assert_eq!(provenance.floor, px(47_950));
    assert_eq!(provenance.floor_source, FloorSource::SetupInvalidation);
    assert_eq!(provenance.floor_source.code(), "setup_invalidation");
    assert_eq!(provenance.support_zone, "", "no zone is resolved");
    assert!(!provenance.atr_floor_widened);
    assert_eq!(provenance.hard_stop_cushion, Some(px(500)));
    // The kernel builds revision 1 from exactly these facts.
    let envelope = on_candidate_ready(record, facts, &SETUP_BREAKOUT).expect("scenario");
    let coordinates = envelope.coordinates();
    assert_eq!(coordinates.entry(), px(50_100));
    assert_eq!(coordinates.stop(), Some(px(47_450)));
    assert_eq!(coordinates.structure_floor(), Some(px(47_950)));
    // Same inputs, same facts; the record-free form gives them too.
    assert_eq!(
        setup_scenario(&SETUP_BREAKOUT, record, &t2, &*CALENDAR),
        Ok(scenario.clone())
    );
    assert_eq!(
        setup_scenario_at(
            &SETUP_BREAKOUT,
            A2_T2,
            scenario_id(&id),
            CREATED_NS,
            &t2,
            &*CALENDAR
        ),
        Ok(scenario.clone())
    );

    // KR, T4: the same published lines; a resting limit never pays above its
    // line, so E goes down onto the tick: 50,000. X and H as on T2.
    let (registry, id) = setup_candidate(&SETUP_RETEST, SAMSUNG, B1_T4, CREATED_NS);
    let record = registry.get(&id).expect("record");
    let t4 = kr_setup(published_e, published_x, Timing::LimitAtLine);
    let facts = setup_scenario(&SETUP_RETEST, record, &t4, &*CALENDAR)
        .expect("T4 facts")
        .facts;
    assert_eq!(
        (facts.entry_price, facts.stop_price, facts.structure_floor),
        (px(50_000), Some(px(47_450)), Some(px(47_950)))
    );
    assert_eq!(
        setup_scenario(&SETUP_RETEST, record, &t4, &*CALENDAR)
            .expect("T4 facts")
            .provenance
            .breakout_detector,
        "b1_pivot_retest_t4"
    );

    // US, T2, the lane at the Rule 612 scale 4: E $150.037 up onto the cent =
    // $150.04; X published as $146 — the fact drops the zeros, scale 0 —
    // raised to the lane's scale, on the grid already; H = $146.00 −
    // ⌈0.5 × $3.00⌉ = $144.50. The expiry is 10:00 New York five NYSE days on,
    // across the fall-back.
    let nyse = UsRuleCalendar::nyse("golden-us").expect("NYSE calendar");
    let us = |entry: Fixed, invalidation: Fixed, timing: Timing| SetupInputs {
        market: MarketId::Us,
        last_price: usd(1_512_000),
        entry,
        invalidation,
        detected_at_ns: US_CREATED_NS - 3,
        timing,
        atr_14: AtrValue::new(3.0, 4).expect("atr"),
    };
    let (registry, id) = setup_candidate(&SETUP_BREAKOUT, "US:AAPL", A2_T2, US_CREATED_NS);
    let record = registry.get(&id).expect("record");
    let us_t2 = us(fixed(150_037, 3), fixed(146, 0), Timing::LineCross);
    let facts = setup_scenario(&SETUP_BREAKOUT, record, &us_t2, &nyse)
        .expect("US facts")
        .facts;
    assert_eq!(
        (facts.entry_price, facts.stop_price, facts.structure_floor),
        (usd(1_500_400), Some(usd(1_445_000)), Some(usd(1_460_000)))
    );
    assert_eq!(facts.expiry_at_ns, US_EXPIRY_NS);
    on_candidate_ready(record, &facts, &SETUP_BREAKOUT).expect("the kernel takes the US facts");

    // US, T4: E down onto the cent, $150.03.
    let (retest_registry, retest_id) =
        setup_candidate(&SETUP_RETEST, "US:AAPL", B1_T4, US_CREATED_NS);
    let retest = retest_registry.get(&retest_id).expect("record");
    let us_t4 = us(fixed(150_037, 3), fixed(146, 0), Timing::LimitAtLine);
    assert_eq!(
        setup_scenario(&SETUP_RETEST, retest, &us_t4, &nyse)
            .expect("US T4 facts")
            .facts
            .entry_price,
        usd(1_500_300)
    );

    // Under $1 the grid is $0.0001: E $0.51237 (scale 5) up = $0.5124, written
    // at the lane's scale 4; X $0.50; ATR $0.04: H = $0.5000 − ⌈0.5 × $0.04⌉ =
    // $0.4800; E − H = 6.3 % of E.
    let penny = SetupInputs {
        last_price: usd(5_200),
        atr_14: AtrValue::new(0.04, 4).expect("atr"),
        ..us(fixed(51_237, 5), fixed(5, 1), Timing::LineCross)
    };
    let facts = setup_scenario(&SETUP_BREAKOUT, record, &penny, &nyse)
        .expect("sub-dollar facts")
        .facts;
    assert_eq!(
        (facts.entry_price, facts.stop_price, facts.structure_floor),
        (usd(5_124), Some(usd(4_800)), Some(usd(5_000)))
    );
    // A lane too coarse for the tick is refused, never rounded twice: a cent
    // lane cannot write $0.5124.
    let cent_lane = SetupInputs {
        last_price: fixed(52, 2),
        atr_14: AtrValue::new(0.04, 2).expect("atr"),
        ..penny.clone()
    };
    assert_eq!(
        setup_scenario(&SETUP_BREAKOUT, record, &cent_lane, &nyse),
        Err(FactoryRefusal::MixedScale {
            field: "entry",
            expected: 2,
            found: 5,
        })
    );
}

/// Every refusal of the setup factory, in its order (`factory.rs` module doc,
/// `SETUP_SCENARIO_FACTORY_V1`): the KR A2 box breakout on T2 — E 50,000,
/// X 48,000, last 50,500, ATR 1,000, so H = 47,500 — moved one fact at a time.
#[test]
fn setup_factory_refusals() {
    let (registry, id) = setup_candidate(&SETUP_BREAKOUT, SAMSUNG, A2_T2, CREATED_NS);
    let record = registry.get(&id).expect("record");
    let base = kr_setup(px(50_000), px(48_000), Timing::LineCross);
    let run = |ir: &NormalizedStrategyIr, inputs: &SetupInputs| {
        setup_scenario(ir, record, inputs, &*CALENDAR)
    };
    let refused = |inputs: &SetupInputs| run(&SETUP_BREAKOUT, inputs).expect_err("refused");
    let at = |scope: &str, inputs: &SetupInputs| {
        setup_scenario_at(
            &SETUP_BREAKOUT,
            scope,
            "SCN:golden".to_owned(),
            CREATED_NS,
            inputs,
            &*CALENDAR,
        )
    };
    let facts = run(&SETUP_BREAKOUT, &base).expect("facts").facts;
    assert_eq!(
        (facts.entry_price, facts.stop_price, facts.structure_floor),
        (px(50_000), Some(px(47_500)), Some(px(48_000)))
    );

    // Pin: the setup producer on a breakout pin, a breakout producer on the
    // setup pin.
    let breakout = compile_ir(&S04_1_4_0);
    assert_eq!(
        run(&breakout, &base),
        Err(FactoryRefusal::UnsupportedFactory {
            pin: "SWING_SCENARIO_FACTORY_V2@1.0.0".to_owned(),
        })
    );
    assert_eq!(
        swing_scenario_at(
            &SETUP_BREAKOUT,
            "SCN:golden".to_owned(),
            CREATED_NS,
            &standard(),
            &*CALENDAR
        ),
        Err(FactoryRefusal::UnsupportedFactory {
            pin: "SETUP_SCENARIO_FACTORY_V1@1.0.0".to_owned(),
        })
    );
    // Labels: the breakout's entry label on the setup pin.
    let mut trigger_label = SETUP_BREAKOUT.clone();
    trigger_label.scenario.coordinates.entry = TRIGGER_LEVEL.to_owned();
    assert_eq!(
        run(&trigger_label, &base),
        Err(FactoryRefusal::UnsupportedLabel {
            coordinate: "entry",
            label: Some(TRIGGER_LEVEL.to_owned()),
        })
    );
    // Cushion: a position body without the §4-1 keys has no X·H model.
    let mut no_cushion = SETUP_BREAKOUT.clone();
    let removed = no_cushion
        .position_policy
        .body
        .remove("hard_stop_cushion_atr");
    assert!(removed.is_some(), "the IR states the cushion");
    assert_eq!(
        run(&no_cushion, &base),
        Err(FactoryRefusal::NoHardStopCushion)
    );
    // Calendar: another market's.
    let nyse = UsRuleCalendar::nyse("golden-us").expect("NYSE calendar");
    assert_eq!(
        setup_scenario(&SETUP_BREAKOUT, record, &base, &nyse),
        Err(FactoryRefusal::CalendarMarketMismatch {
            instrument: MarketId::Kr,
            calendar: MarketId::Us,
        })
    );

    // Pair (SETUP_NOT_LIVE).
    let not_live = |reason: &'static str| -> Result<SwingScenario, FactoryRefusal> {
        Err(FactoryRefusal::SetupNotLive { reason })
    };
    let mut no_rule = SETUP_BREAKOUT.clone();
    no_rule.discovery.policy_ref = None;
    assert_eq!(
        run(&no_rule, &base),
        not_live("the package pins no setup discovery rule")
    );
    // B1 is the retest rule's pair, not the breakout rule's.
    assert_eq!(
        at(B1_T4, &base),
        not_live("the candidate's scope is no pair of the package's discovery rule")
    );
    // A5 on T3 is the rule's pair, and T2 inputs are not its.
    assert_eq!(
        at("D1_SETUP_A5_HIGH_TIGHT_FLAG_T3", &base),
        not_live("the inputs carry another timing than the candidate's pair")
    );
    // Another detection than the candidate's — the record-free form has none
    // to hold the inputs to.
    let later = SetupInputs {
        detected_at_ns: CREATED_NS - 2,
        ..base.clone()
    };
    assert_eq!(
        run(&SETUP_BREAKOUT, &later),
        not_live("the inputs carry another detection than the candidate's")
    );
    assert!(at(A2_T2, &later).is_ok());
    let no_entry = SetupInputs {
        entry: px(0),
        ..base.clone()
    };
    assert_eq!(
        run(&SETUP_BREAKOUT, &no_entry),
        not_live("the pair's entry line is not a positive price")
    );

    // Scale: the last close off the lane's scale, or not positive.
    let fine_last = SetupInputs {
        last_price: fixed(5_050_000, 2),
        ..base.clone()
    };
    assert_eq!(
        refused(&fine_last),
        FactoryRefusal::MixedScale {
            field: "last_price",
            expected: 0,
            found: 2,
        }
    );
    let zero_last = SetupInputs {
        last_price: px(0),
        ..base.clone()
    };
    assert_eq!(
        refused(&zero_last),
        FactoryRefusal::NotPositive {
            field: "last_price"
        }
    );

    // E: 0.4 won on T4 goes down onto the 1-won tick: no positive tick.
    let (retest_registry, retest_id) = setup_candidate(&SETUP_RETEST, SAMSUNG, B1_T4, CREATED_NS);
    let retest = retest_registry.get(&retest_id).expect("record");
    let sub_tick = SetupInputs {
        entry: fixed(4, 1),
        timing: Timing::LimitAtLine,
        ..base.clone()
    };
    assert_eq!(
        setup_scenario(&SETUP_RETEST, retest, &sub_tick, &*CALENDAR),
        Err(FactoryRefusal::DegenerateEntry {
            breakout_level: fixed(4, 1),
        })
    );

    // X: not below E on the tick grid — 50,040 goes down onto the 100-won
    // tick, 50,000 = E — or not above zero, as published or once on the grid.
    let x_at_entry = SetupInputs {
        invalidation: px(50_040),
        ..base.clone()
    };
    assert_eq!(
        refused(&x_at_entry),
        FactoryRefusal::NoInvalidationStructure {
            reason: "the invalidation line is not below the entry",
        }
    );
    for invalidation in [px(0), px(-1), fixed(4, 1)] {
        let no_x = SetupInputs {
            invalidation,
            ..base.clone()
        };
        assert_eq!(
            refused(&no_x),
            FactoryRefusal::NoInvalidationStructure {
                reason: "the invalidation line is not above zero",
            },
            "{invalidation:?}"
        );
    }

    // H: X 400 less a 500 cushion is not above zero.
    let low_x = SetupInputs {
        invalidation: px(400),
        ..base.clone()
    };
    assert_eq!(
        refused(&low_x),
        FactoryRefusal::DegenerateStop {
            reason: "the hard stop is not above zero",
        }
    );

    // Width (정민님 2026-11-03: recorded, not refused): X 46,500 → H 46,000, E − H = 4,000 =
    // exactly 8 % of 50,000: within the cap; X 46,450 → H 45,950, 4,050 is over it — the scenario
    // stands on that H, flagged `stop_over_cap`.
    let at_cap = SetupInputs {
        invalidation: px(46_500),
        ..base.clone()
    };
    let within = run(&SETUP_BREAKOUT, &at_cap).expect("within the cap");
    assert_eq!(within.facts.stop_price, Some(px(46_000)));
    assert!(!within.provenance.stop_over_cap);
    let over_cap = SetupInputs {
        invalidation: px(46_450),
        ..base.clone()
    };
    let wide = run(&SETUP_BREAKOUT, &over_cap).expect("a wide stop is drawn");
    assert_eq!(wide.facts.entry_price, px(50_000));
    assert_eq!(wide.facts.stop_price, Some(px(45_950)));
    assert_eq!(wide.facts.structure_floor, Some(px(46_450)));
    assert!(wide.provenance.stop_over_cap);
    assert!(!wide.provenance.stop_beyond_weekly);

    // Stale (decision h, lead 46 pre-install review 10): a record, not a refusal — a
    // last close 55,556, over 10 % above E, still gets its scenario; the host's note says so.
    let stale = SetupInputs {
        last_price: px(55_556),
        ..base.clone()
    };
    assert!(run(&SETUP_BREAKOUT, &stale).is_ok());

    // Reach: with ATR 600 the horizon is 1.5 × 600 × 5 = 4,500 (H = 48,000 −
    // 300); a last close 54,500 is within it, 54,501 is not (8.3 %, inside
    // the stale gate).
    let in_reach = SetupInputs {
        last_price: px(54_500),
        atr_14: atr(600.0),
        ..base.clone()
    };
    assert!(run(&SETUP_BREAKOUT, &in_reach).is_ok());
    // Out of reach: recorded as the stale gate is, never refused.
    let out_of_reach = SetupInputs {
        last_price: px(54_501),
        atr_14: atr(600.0),
        ..base.clone()
    };
    assert!(run(&SETUP_BREAKOUT, &out_of_reach).is_ok());

    // Expiry: a calendar that ends a day before the 5th trading day.
    assert_eq!(
        setup_scenario(
            &SETUP_BREAKOUT,
            record,
            &base,
            &kr_calendar(SEP_28, &[SEP_24])
        ),
        Err(FactoryRefusal::CalendarUnknown {
            created_at_ns: CREATED_NS
        })
    );

    // Order: the pair before a scale it would also break. A wide and stale pair is no refusal:
    // both are records.
    let both = SetupInputs {
        last_price: fixed(5_050_000, 2),
        timing: Timing::CloseConfirm,
        ..base.clone()
    };
    assert_eq!(refused(&both).code(), "SETUP_NOT_LIVE");
    let wide_and_stale = SetupInputs {
        invalidation: px(46_450),
        last_price: px(55_556),
        ..base.clone()
    };
    assert!(
        run(&SETUP_BREAKOUT, &wide_and_stale)
            .expect("records, not refusals")
            .provenance
            .stop_over_cap
    );
}

// ------------------------------------------- SETUP_SCENARIO_FACTORY_V2 (STR-32)

use stock_domain::scenario::SupportRevision;
use stock_strategy::lifecycle::{
    BandState, FallbackReason, LegPlan, LevelBand, LevelInput, MomEntry, MomStop, MomentumAnchor,
    PlaybookScenario, SetupStage, V2Inputs, V2Source, XSource, next_support_v2, pick_legs,
    setup_scenario_v2,
};
use stock_strategy::playbook::{Playbook, Variant};

/// [`setup_package`] pinned to `SETUP_SCENARIO_FACTORY_V2` instead of V1.
fn setup_package_v2(rule: &str, opportunities: &str) -> String {
    let source = setup_package(rule, opportunities);
    let v2 = source.replace(
        r#"policy_refs = ["SETUP_SCENARIO_FACTORY_V1"]"#,
        r#"policy_refs = ["SETUP_SCENARIO_FACTORY_V2"]"#,
    );
    assert_ne!(v2, source, "the factory pin must really be replaced");
    v2
}

static V2_BREAKOUT: LazyLock<NormalizedStrategyIr> = LazyLock::new(|| {
    compile_ir(&setup_package_v2(
        "D1_SETUPS_BREAKOUT_V1",
        r#"["T2_LINE_CROSS", "T3_CLOSE_CONFIRM"]"#,
    ))
});

static V2_RETEST: LazyLock<NormalizedStrategyIr> = LazyLock::new(|| {
    compile_ir(&setup_package_v2(
        "D1_SETUPS_RETEST_V1",
        r#"["T4_LIMIT_AT_LINE"]"#,
    ))
});

fn band(k: u8, lo: i64, hi: i64, strength: i64, state: BandState) -> LevelBand {
    LevelBand {
        k,
        lo: px(lo),
        hi: px(hi),
        strength,
        evidence_n: 2,
        state,
        tfs: "D1+H1".to_owned(),
    }
}

/// KR V2 inputs as [`kr_setup`]: last M15 close 50,500, ATR 1,000.
fn kr_v2(entry: Fixed, invalidation: Fixed, timing: Timing, levels: LevelInput) -> V2Inputs {
    V2Inputs {
        market: MarketId::Kr,
        last_price: px(50_500),
        atr_14: atr(1_000.0),
        atr_w1: None,
        source: V2Source::Setup {
            entry,
            invalidation,
            detected_at_ns: CREATED_NS - 3,
            timing,
            stage: SetupStage::First,
        },
        levels,
    }
}

/// [`V2_BREAKOUT`] on `SWING_INVALIDATION_LADDER_V2` — the weekly stop rule (FIX-1025 H1).
static V2_BREAKOUT_WEEKLY: LazyLock<NormalizedStrategyIr> = LazyLock::new(|| {
    let source = setup_package_v2(
        "D1_SETUPS_BREAKOUT_V1",
        r#"["T2_LINE_CROSS", "T3_CLOSE_CONFIRM"]"#,
    );
    let weekly = source.replace(
        r#"tranche_policy_ref = "SWING_INVALIDATION_LADDER_V1""#,
        r#"tranche_policy_ref = "SWING_INVALIDATION_LADDER_V2""#,
    );
    assert_ne!(weekly, source, "the tranche pin must really be replaced");
    compile_ir(&weekly)
});

/// FIX-1025 H1 (정민님 2026-10-25, APA 10-23): on the weekly stop rule `H` sits under the nearest
/// strong D1/W1 support at least one D1 ATR under `E`. A2 T2 — its `E` the pre-breakout line
/// (2026-10-28): the pivot 50,100 (50,012 up) less 1 D1 ATR = 49,100 — the pair's X 40,000, ATR
/// 1,000, cushion 0.5 ATR, buffer 50 bp:
///
/// ```text
/// sup1 49,000–49,050 (5.000 D1)   X ⌊48,755⌋₅₀ = 48,750  H 48,250  E − H =   850 < 1 ATR: passed
/// sup2 47,600–47,900 (5.000 D1)   X ⌊47,362⌋₅₀ = 47,350  H 46,850  E − H = 2,250: taken
/// sup3 46,000–46,400 (6.000 W1)   X ⌊45,770⌋₅₀ = 45,750  H 45,250  E − H = 3,850 (V1's: the deepest within 8 %)
/// ```
///
/// Then `E − H` 2,250 against 1.5 W1 ATR: W1 ATR 3,000 → 4,500, the scenario stands; W1 ATR 1,000
/// → 1,500, it stands on the same lines, recorded `stop_beyond_weekly` (정민님 2026-11-03: no
/// refusal); no W1 ATR → it stands, recorded (`weekly_atr_unknown`). A weak band (strength under 4.159) or an H1-only band is never `H`'s.
#[test]
fn v2_weekly_rule_puts_h_under_the_nearest_strong_support_a_d1_atr_away() {
    let bands = || {
        let mut weekly = band(3, 46_000, 46_400, 6_000, BandState::Tested);
        weekly.tfs = "W1+D1".to_owned();
        LevelInput::Bands(vec![
            band(1, 49_000, 49_050, 5_000, BandState::Tested),
            band(2, 47_600, 47_900, 5_000, BandState::Untested),
            weekly,
        ])
    };
    let lines = |v2: &PlaybookScenario| {
        let facts = &v2.scenario.facts;
        (facts.entry_price, facts.structure_floor, facts.stop_price)
    };
    let mut inputs = kr_v2(px(50_012), px(40_000), Timing::LineCross, bands());

    // V1's band rule (the pin off the weekly rule): the deepest band within the cap.
    let v1 = v2_run(&V2_BREAKOUT, A2_T2, &inputs).expect("a scenario");
    assert_eq!(v1.x_source, XSource::Band { k: 3 });
    assert_eq!(lines(&v1), (px(49_100), Some(px(45_750)), Some(px(45_250))));
    assert!(!v1.weekly_atr_unknown, "off the rule: nothing to record");

    let unknown = v2_run(&V2_BREAKOUT_WEEKLY, A2_T2, &inputs).expect("a scenario");
    assert_eq!(unknown.x_source, XSource::Band { k: 2 });
    assert_eq!(
        lines(&unknown),
        (px(49_100), Some(px(47_350)), Some(px(46_850)))
    );
    assert!(
        unknown.weekly_atr_unknown,
        "no W1 ATR: recorded, not refused"
    );

    assert!(!unknown.scenario.provenance.stop_beyond_weekly);

    inputs.atr_w1 = Some(atr(3_000.0));
    let within = v2_run(&V2_BREAKOUT_WEEKLY, A2_T2, &inputs).expect("within 1.5 W1 ATR");
    assert_eq!(lines(&within), lines(&unknown));
    assert!(!within.weekly_atr_unknown);
    assert!(!within.scenario.provenance.stop_beyond_weekly);

    // 2,250 over 1.5 × 1,000: the same scenario, its weekly flag recorded (no refusal).
    inputs.atr_w1 = Some(atr(1_000.0));
    let beyond = v2_run(&V2_BREAKOUT_WEEKLY, A2_T2, &inputs).expect("recorded, not refused");
    assert_eq!(lines(&beyond), lines(&unknown));
    assert_eq!(beyond.x_source, XSource::Band { k: 2 });
    assert!(beyond.scenario.provenance.stop_beyond_weekly);
    assert!(
        !beyond.scenario.provenance.stop_over_cap,
        "2,250 is within 8 %"
    );
    assert!(!beyond.weekly_atr_unknown);

    // sup2 weak, sup3 H1-only: no strong D1/W1 band — the variant's own X (V1's band rule).
    let mut thin = band(3, 46_000, 46_400, 6_000, BandState::Tested);
    thin.tfs = "H1".to_owned();
    inputs.atr_w1 = None;
    inputs.levels = LevelInput::Bands(vec![
        band(1, 49_000, 49_050, 5_000, BandState::Tested),
        band(2, 47_600, 47_900, 900, BandState::Untested),
        thin,
    ]);
    let fallback = v2_run(&V2_BREAKOUT_WEEKLY, A2_T2, &inputs).expect("a scenario");
    assert_eq!(fallback.x_source, XSource::Band { k: 3 }, "the band rule's");
    assert_eq!(
        lines(&fallback),
        (px(49_100), Some(px(45_750)), Some(px(45_250)))
    );
}

fn v2_run(
    ir: &NormalizedStrategyIr,
    scope: &str,
    inputs: &V2Inputs,
) -> Result<PlaybookScenario, FactoryRefusal> {
    let (registry, id) = setup_candidate(ir, SAMSUNG, scope, CREATED_NS);
    setup_scenario_v2(ir, registry.get(&id).expect("record"), inputs, &*CALENDAR)
}

/// 정민님 2026-10-13 03:2x (SB-44): `X` is the deepest band above the pair's
/// `X` whose `lo × (1 − 50 bp)` keeps `H` within the 8 % cap. A2 T2, E 49,100 — the pre-breakout
/// line (2026-10-28): the pivot 50,100 (50,012 up) less 1 D1 ATR — the pair's X 40,000; V1 flags
/// it over the cap (H 39,500, 19.6 % wide):
///
/// ```text
/// sup3 43,000–43,500  X = ⌊43,000 × 0.995⌋₅₀ = 42,750  H = 42,250  E − H = 6,850 = 14.0 % > 8 %
/// sup2 45,000–45,400  X = ⌊44,775⌋₅₀ = 44,750          H = 44,250  E − H = 4,850 =  9.9 % > 8 %
/// sup1 47,000–47,500  X = ⌊46,765⌋₅₀ = 46,750          H = 46,250  E − H = 2,850 =  5.8 % ok
/// ```
///
/// The scenario is the pre-breakout one: `SCENARIO_PRE_BREAKOUT`, PB_BRK on T4, its `from_entry`
/// the pivot.
#[test]
fn v2_x_is_the_deepest_band_above_the_setup_x_within_the_cap() {
    let levels = LevelInput::Bands(vec![
        band(1, 47_000, 47_500, 900, BandState::Tested),
        band(2, 45_000, 45_400, 2_000, BandState::Untested),
        band(3, 43_000, 43_500, 1_500, BandState::Tested),
    ]);
    let inputs = kr_v2(px(50_012), px(40_000), Timing::LineCross, levels);
    let v2 = v2_run(&V2_BREAKOUT, A2_T2, &inputs).expect("a scenario");
    assert_eq!(v2.playbook, Playbook::Brk);
    assert_eq!(v2.variant, Variant::Brk);
    assert_eq!(v2.x_source, XSource::Band { k: 1 });
    assert_eq!(v2.x_source.code(), "BAND_SUP1");
    let facts = &v2.scenario.facts;
    assert_eq!(
        (facts.entry_price, facts.structure_floor, facts.stop_price),
        (px(49_100), Some(px(46_750)), Some(px(46_250)))
    );
    assert_eq!(
        facts.support,
        Some(SupportRevision {
            cause: SupportRevision::PRE_BREAKOUT.to_owned(),
            playbook: "PB_BRK".to_owned(),
            timing: "T4_LIMIT_AT_LINE".to_owned(),
            from_entry: px(50_100),
            depth: 1,
        })
    );
    assert_eq!(v2.scenario.provenance.factory, ScenarioFactory::SetupV2);
    assert_eq!(v2.scenario.provenance.detector_base_low, Some(px(40_000)));
    assert_eq!(v2.scenario.provenance.support_zone, "sup1:D1+H1");
    assert!(!v2.stale_breakout && !v2.entry_unreachable);
    assert_eq!(v2.legs, None, "legs are a T4 pullback's");

    // A BROKEN band is never X: with sup1 broken, no band keeps the breakout within its cap
    // (sup2's X 44,750: H 44,250, 9.9 %; sup3's 42,750: 14.0 %). OVERHAUL-1103 O-5 (정민님
    // 2026-11-03): the breakout keeps its own scenario on the pair's X — H 39,500, 19.6 % of E,
    // recorded `stop_over_cap` and sized by the 1R — never the pullback to a support band under
    // its structure (SCENARIO_BREAKOUT_TO_SUPPORT before: E 45,400 on sup2, PB-PULL on T4).
    let broken = LevelInput::Bands(vec![
        band(1, 47_000, 47_500, 900, BandState::Broken),
        band(2, 45_000, 45_400, 2_000, BandState::Untested),
        band(3, 43_000, 43_500, 1_500, BandState::Tested),
    ]);
    let inputs = kr_v2(px(50_012), px(40_000), Timing::LineCross, broken);
    let kept = v2_run(&V2_BREAKOUT, A2_T2, &inputs).expect("the breakout, not a refusal");
    assert_eq!(
        (kept.playbook, kept.variant, kept.x_source),
        (Playbook::Brk, Variant::Brk, XSource::Setup)
    );
    let facts = &kept.scenario.facts;
    assert_eq!(
        (facts.entry_price, facts.structure_floor, facts.stop_price),
        (px(49_100), Some(px(40_000)), Some(px(39_500)))
    );
    assert_eq!(
        facts.support.as_ref().map(|support| support.cause.as_str()),
        Some(SupportRevision::PRE_BREAKOUT),
        "the pair's own pre-breakout line, no support band"
    );
    assert!(kept.scenario.provenance.stop_over_cap);
    assert_eq!(kept.scenario.provenance.support_zone, "");

    // No band under the structure at all: the same breakout on the setup X, over the cap — drawn
    // and flagged as V1 flags it (정민님 2026-11-03: no refusal).
    let only_broken = LevelInput::Bands(vec![band(1, 47_000, 47_500, 900, BandState::Broken)]);
    let inputs = kr_v2(px(50_012), px(40_000), Timing::LineCross, only_broken);
    let wide = v2_run(&V2_BREAKOUT, A2_T2, &inputs).expect("a wide scenario, not a refusal");
    assert_eq!(
        (wide.playbook, wide.x_source),
        (Playbook::Brk, XSource::Setup)
    );
    let facts = &wide.scenario.facts;
    assert_eq!(
        (facts.entry_price, facts.structure_floor, facts.stop_price),
        (px(49_100), Some(px(40_000)), Some(px(39_500)))
    );
    assert!(wide.scenario.provenance.stop_over_cap);
    assert!(!wide.scenario.provenance.stop_beyond_weekly);
}

/// OVERHAUL-1103 O-5 (정민님 2026-11-03: a wide stop is recorded and sized by the 1R, never
/// reshaped): a breakout whose `X` lies under its structure and over the cap stays a breakout, on
/// and off the weekly stop rule — no pullback to a support band (`SCENARIO_BREAKOUT_TO_SUPPORT`
/// before). A2 T2, E 49,100 (the pre-breakout line, 2026-10-28: the pivot 50,100 less 1 D1 ATR),
/// the pair's X 40,000, ATR 1,000, cushion 0.5 ATR, buffer 50 bp, the 8 % cap; sup1 broken:
///
/// ```text
/// sup2 45,300–45,400 (7.000 D1+H1)  X ⌊45,073⌋₅₀ = 45,050  H 44,550  E − H 4,550 = 9.3 % > 8 %
/// sup3 43,000–43,500 (6.000 W1+D1)  X ⌊42,785⌋₅₀ = 42,750  H 42,250  E − H 6,850 = 14.0 %
/// ```
///
/// Off the rule the band rule finds no band within the cap: the pair's X 40,000, H 39,500. On it
/// `H` sits under the nearest strong support a D1 ATR away, sup2: X 45,050, H 44,550 — over the
/// cap, recorded. Then 4,550 against 1.5 W1 ATR: no W1 ATR → recorded unknown; W1 ATR 4,000
/// (bound 6,000) → within; W1 ATR 3,000 (bound 4,500) → the same lines, `stop_beyond_weekly`.
#[test]
fn v2_a_breakout_over_its_cap_keeps_its_own_scenario() {
    let mut sup3 = band(3, 43_000, 43_500, 6_000, BandState::Tested);
    sup3.tfs = "W1+D1".to_owned();
    let levels = LevelInput::Bands(vec![
        band(1, 47_000, 47_500, 900, BandState::Broken),
        band(2, 45_300, 45_400, 7_000, BandState::Untested),
        sup3,
    ]);
    let lines = |v2: &PlaybookScenario| {
        let facts = &v2.scenario.facts;
        (facts.entry_price, facts.structure_floor, facts.stop_price)
    };
    let cause = |v2: &PlaybookScenario| {
        v2.scenario
            .facts
            .support
            .as_ref()
            .map(|support| support.cause.clone())
    };
    let pre_breakout = Some(SupportRevision::PRE_BREAKOUT.to_owned());
    let mut inputs = kr_v2(px(50_012), px(40_000), Timing::LineCross, levels);

    let off = v2_run(&V2_BREAKOUT, A2_T2, &inputs).expect("the breakout");
    assert_eq!(
        (off.playbook, off.variant, off.x_source),
        (Playbook::Brk, Variant::Brk, XSource::Setup)
    );
    assert_eq!(
        lines(&off),
        (px(49_100), Some(px(40_000)), Some(px(39_500)))
    );
    assert_eq!(cause(&off), pre_breakout);
    assert!(off.scenario.provenance.stop_over_cap);
    assert!(!off.weekly_atr_unknown);

    let unknown = v2_run(&V2_BREAKOUT_WEEKLY, A2_T2, &inputs).expect("the breakout");
    assert_eq!(
        (unknown.playbook, unknown.x_source),
        (Playbook::Brk, XSource::Band { k: 2 })
    );
    assert_eq!(
        lines(&unknown),
        (px(49_100), Some(px(45_050)), Some(px(44_550)))
    );
    assert_eq!(cause(&unknown), pre_breakout);
    assert_eq!(unknown.scenario.provenance.support_zone, "sup2:D1+H1");
    assert!(unknown.scenario.provenance.stop_over_cap, "9.3 % over 8 %");
    assert!(!unknown.scenario.provenance.stop_beyond_weekly);
    assert!(unknown.weekly_atr_unknown, "no W1 ATR: recorded");

    inputs.atr_w1 = Some(atr(4_000.0));
    let within = v2_run(&V2_BREAKOUT_WEEKLY, A2_T2, &inputs).expect("within 6,000");
    assert_eq!(lines(&within), lines(&unknown));
    assert!(within.scenario.provenance.stop_over_cap);
    assert!(!within.scenario.provenance.stop_beyond_weekly);
    assert!(!within.weekly_atr_unknown);

    inputs.atr_w1 = Some(atr(3_000.0));
    let beyond = v2_run(&V2_BREAKOUT_WEEKLY, A2_T2, &inputs).expect("recorded, not refused");
    assert_eq!(lines(&beyond), lines(&unknown));
    assert_eq!(beyond.playbook, Playbook::Brk);
    assert_eq!(cause(&beyond), pre_breakout);
    assert!(
        beyond.scenario.provenance.stop_beyond_weekly,
        "4,550 over 4,500"
    );
    assert!(beyond.scenario.provenance.stop_over_cap);
}

/// OVERHAUL-1103 O-5: after its breakout (`SetupStage::AfterBreakout`) a pair is PB-BRK-PB
/// whatever its stop's width — the BRK → BRK-PB stage move is never turned into a support
/// pullback (and so never dropped). A2 T2 on the weekly stop rule, E the pivot 50,100, ATR 1,000,
/// cushion 0.5, buffer 50 bp, the 8 % cap: the breakout band's X ⌊49,600 × 0.995⌋₅₀ = 49,350,
/// then `H` under the nearest strong support a D1 ATR away — sup1 47,000–47,500 is weak (0.900),
/// sup2 38,000–38,500 (6.000 D1) is it: X ⌊37,810⌋₅₀ = 37,800, H 37,300, E − H 12,800 = 25.5 % of
/// E — drawn, `stop_over_cap` recorded (before: the pullback to a support band under the
/// structure, PB-PULL — which the host's stage move dropped).
#[test]
fn v2_brk_pb_over_its_cap_stays_brk_pb() {
    let levels = LevelInput::Bands(vec![
        band(1, 47_000, 47_500, 900, BandState::Tested),
        band(2, 38_000, 38_500, 6_000, BandState::Tested),
    ]);
    let mut inputs = kr_v2(px(50_012), px(40_000), Timing::LineCross, levels);
    if let V2Source::Setup { stage, .. } = &mut inputs.source {
        *stage = SetupStage::AfterBreakout;
    }
    let v2 = v2_run(&V2_BREAKOUT_WEEKLY, A2_T2, &inputs).expect("PB-BRK-PB, not a refusal");
    assert_eq!(
        (v2.playbook, v2.variant, v2.x_source),
        (Playbook::BrkPb, Variant::BrkPb, XSource::Band { k: 2 })
    );
    let facts = &v2.scenario.facts;
    assert_eq!(
        (facts.entry_price, facts.structure_floor, facts.stop_price),
        (px(50_100), Some(px(37_800)), Some(px(37_300)))
    );
    assert_eq!(facts.support, None, "PB-BRK-PB is the pair's own");
    assert!(v2.scenario.provenance.stop_over_cap);
    assert!(v2.weekly_atr_unknown);
}

/// Lead 46 L2 (decision d): a pair whose `X` broke on a D1 close before any entry is revised to
/// the next support band strictly under the ceiling (the old `X` and the latest close, 47,000):
/// sup1's top 48,500 is over it; sup2 is the scenario — PB-PULL on T4, `SCENARIO_NEXT_SUPPORT`,
/// the chain's definition `E` and depth carried, its queue expiry counted from the revision; its X
/// 1 D1 ATR under its E (45,750 → 45,400, H 44,900 — 2026-10-28 item 2). No band under the
/// ceiling: no revision.
#[test]
fn v2_next_support_revises_under_the_broken_x() {
    let levels = LevelInput::Bands(vec![
        band(1, 48_000, 48_500, 3_000, BandState::Tested),
        band(2, 46_000, 46_400, 2_000, BandState::Untested),
    ]);
    let inputs = kr_v2(px(50_012), px(47_750), Timing::LineCross, levels);
    let (registry, id) = setup_candidate(&V2_BREAKOUT, SAMSUNG, A2_T2, CREATED_NS);
    let record = registry.get(&id).expect("record");
    let revised_at = CREATED_NS + 3 * 86_400_000_000_000;
    let revision = next_support_v2(
        &V2_BREAKOUT,
        record,
        &inputs,
        px(47_000),
        px(50_100),
        2,
        revised_at,
        &*CALENDAR,
    )
    .expect("the factory reads")
    .expect("a support band");
    assert_eq!(revision.playbook, Playbook::Pull);
    let facts = &revision.scenario.facts;
    assert_eq!(
        (facts.entry_price, facts.structure_floor, facts.stop_price),
        (px(46_400), Some(px(45_400)), Some(px(44_900)))
    );
    let support = facts.support.as_ref().expect("a support scenario");
    assert_eq!(support.cause, SupportRevision::NEXT_SUPPORT);
    assert_eq!((support.from_entry, support.depth), (px(50_100), 2));
    let attached = v2_run(
        &V2_BREAKOUT,
        A2_T2,
        &kr_v2(
            px(50_012),
            px(47_750),
            Timing::LineCross,
            LevelInput::Absent,
        ),
    )
    .expect("the attach");
    assert!(
        facts.expiry_at_ns > attached.scenario.facts.expiry_at_ns,
        "the queue expiry counts from the revision"
    );

    let above = LevelInput::Bands(vec![band(1, 48_000, 48_500, 3_000, BandState::Tested)]);
    let inputs = kr_v2(px(50_012), px(47_750), Timing::LineCross, above);
    assert_eq!(
        next_support_v2(
            &V2_BREAKOUT,
            record,
            &inputs,
            px(47_000),
            px(50_100),
            1,
            revised_at,
            &*CALENDAR,
        )
        .expect("the factory reads"),
        None
    );
}

/// OVERHAUL-1103 O-5 (research `support_patterns` §1-1 — Osler 2000: support strength grades are
/// useless and bounces small and short; Bulkowski: throwbacks start about 8 % over the breakout): a
/// support band is an entry only within 3 D1 ATR under the lower of the latest price and the
/// ceiling — the last close 50,500, the ceiling 47,000, ATR 1,000: tops at or over 44,000 — and of
/// those the nearest wins, before the fit and the strength.
///
/// ```text
/// alone 42,500–43,000                     top 43,000 < 44,000: no entry — no revision
/// alone 43,500–44,000                     top 44,000 = the reach: E 44,000
/// sup1 45,500–46,000 (2.000)  E 46,000  X ⌊45,272⌋₅₀ = 45,250 → 1 ATR room 45,000  H 44,500
/// sup2 44,000–44,500 (9.000)  E 44,500  X ⌊43,780⌋₅₀ = 43,750 → 43,500             H 43,000
/// ```
///
/// Both of the last two fit the 8 % cap; sup2 is stronger and deeper (the strongest-first key put
/// 017890's entry 32 % under its price) — sup1, the nearer, is the revision.
#[test]
fn v2_next_support_enters_only_a_band_within_reach_the_nearest_first() {
    let (registry, id) = setup_candidate(&V2_BREAKOUT, SAMSUNG, A2_T2, CREATED_NS);
    let record = registry.get(&id).expect("record");
    let revised_at = CREATED_NS + 3 * 86_400_000_000_000;
    let revise = |bands: Vec<LevelBand>| {
        let inputs = kr_v2(
            px(50_012),
            px(47_750),
            Timing::LineCross,
            LevelInput::Bands(bands),
        );
        next_support_v2(
            &V2_BREAKOUT,
            record,
            &inputs,
            px(47_000),
            px(50_100),
            1,
            revised_at,
            &*CALENDAR,
        )
        .expect("the factory reads")
    };
    let lines = |v2: &PlaybookScenario| {
        let facts = &v2.scenario.facts;
        (facts.entry_price, facts.structure_floor, facts.stop_price)
    };

    assert_eq!(
        revise(vec![band(1, 42_500, 43_000, 9_000, BandState::Tested)]),
        None,
        "a band beyond 3 D1 ATR is a stop reference, never an entry"
    );
    let edge = revise(vec![band(1, 43_500, 44_000, 5_000, BandState::Tested)])
        .expect("a band at the reach");
    assert_eq!(edge.scenario.facts.entry_price, px(44_000));

    let nearest = revise(vec![
        band(1, 45_500, 46_000, 2_000, BandState::Tested),
        band(2, 44_000, 44_500, 9_000, BandState::Tested),
    ])
    .expect("a support band");
    assert_eq!(
        (nearest.playbook, nearest.x_source),
        (Playbook::Pull, XSource::AtrRoom { from: "BAND" })
    );
    assert_eq!(
        lines(&nearest),
        (px(46_000), Some(px(45_000)), Some(px(44_500)))
    );
    assert_eq!(nearest.scenario.provenance.support_zone, "sup1:D1+H1");
    assert!(!nearest.scenario.provenance.stop_over_cap);
    let support = nearest.scenario.facts.support.as_ref().expect("a support");
    assert_eq!(support.cause, SupportRevision::NEXT_SUPPORT);
}

/// No `STRUCTURE.CONFLUENCE` fact: the setup geometry, as V1 — the same X,
/// H and width record.
#[test]
fn v2_without_a_fact_keeps_the_setup_x() {
    let inputs = kr_v2(
        px(50_012),
        fixed(479_805, 1),
        Timing::LineCross,
        LevelInput::Absent,
    );
    let v2 = v2_run(&V2_BREAKOUT, A2_T2, &inputs).expect("a scenario");
    assert_eq!(v2.x_source, XSource::Setup);
    assert_eq!(
        (
            v2.scenario.facts.structure_floor,
            v2.scenario.facts.stop_price
        ),
        (Some(px(47_950)), Some(px(47_450)))
    );
    let deep = kr_v2(
        px(50_012),
        px(40_000),
        Timing::LineCross,
        LevelInput::Absent,
    );
    let wide = v2_run(&V2_BREAKOUT, A2_T2, &deep).expect("a wide scenario, not a refusal");
    assert_eq!(wide.x_source, XSource::Setup);
    assert_eq!(wide.scenario.facts.stop_price, Some(px(39_500)));
    assert!(wide.scenario.provenance.stop_over_cap);
    assert!(!v2.scenario.provenance.stop_over_cap);
}

/// 정민님 2026-11-03 ("다 권장대로"): a pair whose final `E − H` is over its cap is drawn on that
/// `H`, flagged `stop_over_cap` — in both markets. KR A2 T2: E 49,100 (the pre-breakout line), X
/// 30,000, H 29,500 — 39.9 % of E. US A2 T2 on the NYSE calendar: the pivot $150.04 less 1 D1 ATR
/// ($3.00) = $147.04, X $60.00, H = $60.00 − ⌈0.5 × $3.00⌉ = $58.50 — 60.2 % of E, over any cap
/// a package may declare. Each stays its own breakout (OVERHAUL-1103 O-5); `H` stays the
/// protective stop.
#[test]
fn v2_a_stop_over_the_cap_is_drawn_and_flagged_kr_and_us() {
    let kr = kr_v2(
        px(50_012),
        px(30_000),
        Timing::LineCross,
        LevelInput::Absent,
    );
    let wide = v2_run(&V2_BREAKOUT, A2_T2, &kr).expect("KR: drawn, not refused");
    assert_eq!(
        (wide.playbook, wide.x_source),
        (Playbook::Brk, XSource::Setup)
    );
    assert_eq!(
        (
            wide.scenario.facts.entry_price,
            wide.scenario.facts.structure_floor,
            wide.scenario.facts.stop_price
        ),
        (px(49_100), Some(px(30_000)), Some(px(29_500)))
    );
    assert!(wide.scenario.provenance.stop_over_cap);
    assert!(!wide.scenario.provenance.stop_beyond_weekly);

    let nyse = UsRuleCalendar::nyse("golden-us").expect("NYSE calendar");
    let us = V2Inputs {
        market: MarketId::Us,
        last_price: usd(1_512_000),
        atr_14: AtrValue::new(3.0, 4).expect("atr"),
        atr_w1: None,
        source: V2Source::Setup {
            entry: fixed(150_037, 3),
            invalidation: fixed(60, 0),
            detected_at_ns: US_CREATED_NS - 3,
            timing: Timing::LineCross,
            stage: SetupStage::First,
        },
        levels: LevelInput::Absent,
    };
    let (registry, id) = setup_candidate(&V2_BREAKOUT, "US:AAPL", A2_T2, US_CREATED_NS);
    let wide = setup_scenario_v2(&V2_BREAKOUT, registry.get(&id).expect("record"), &us, &nyse)
        .expect("US: drawn, not refused");
    assert_eq!(
        (wide.playbook, wide.x_source),
        (Playbook::Brk, XSource::Setup)
    );
    assert_eq!(
        (
            wide.scenario.facts.entry_price,
            wide.scenario.facts.structure_floor,
            wide.scenario.facts.stop_price
        ),
        (usd(1_470_400), Some(usd(600_000)), Some(usd(585_000)))
    );
    assert!(wide.scenario.provenance.stop_over_cap);
    assert!(!wide.scenario.provenance.stop_beyond_weekly);
    on_candidate_ready(
        registry.get(&id).expect("record"),
        &wide.scenario.facts,
        &V2_BREAKOUT,
    )
    .expect("the kernel takes the wide US facts");

    // A degenerate stop still refuses: X 400 less a 500 cushion is not above zero.
    let degenerate = kr_v2(px(50_012), px(400), Timing::LineCross, LevelInput::Absent);
    assert_eq!(
        v2_run(&V2_BREAKOUT, A2_T2, &degenerate)
            .map(|v2| v2.x_source)
            .unwrap_err()
            .code(),
        "DEGENERATE_STOP"
    );
}

/// 정민님 2026-10-13 03:0x: the stale and reach gates are records. Last
/// 56,000 is 11.8 % over E 50,100 — the breakout V1 factory refuses `STALE_BREAKOUT`;
/// V2 (and the setup V1 factory, lead 46 pre-install review 10) plans it and says so. E far under the last price is recorded unreachable.
#[test]
fn v2_records_stale_and_unreachable_instead_of_refusing() {
    let mut inputs = kr_v2(
        px(50_012),
        fixed(479_805, 1),
        Timing::LineCross,
        LevelInput::Absent,
    );
    inputs.last_price = px(56_000);
    let v2 = v2_run(&V2_BREAKOUT, A2_T2, &inputs).expect("planned, not refused");
    assert!(v2.stale_breakout);
    assert!(!v2.entry_unreachable);

    // E 50,100 under a last price of 80,000: beyond 5 × 1.5 ATR and 30 %.
    inputs.last_price = px(80_000);
    let v2 = v2_run(&V2_BREAKOUT, A2_T2, &inputs).expect("planned, not refused");
    assert!(v2.entry_unreachable);
}

/// `RET` (B1 T4) with no band and the pair's X too deep for the cap (45,000: H 44,500, 11 % >
/// 8 %): OVERHAUL-1103 (정민님 2026-11-03: a wide stop is recorded, not reshaped) — X stays the
/// pair's, already more than 1 D1 ATR under E 50,000, and `stop_over_cap` is recorded; before, X
/// was narrowed to the level under the buffer, a line the structure does not draw. No confluence
/// fact: the legs fall back to the setup geometry.
///
/// Only a pair's X that is not under E — E 50,040 and X 50,020 both meet the 100-won grid at
/// 50,000 — takes the level under the buffer: X = ⌊50,000 × 0.995⌋₅₀ = 49,750, then 1 D1 ATR under
/// E (2026-10-28 item 2): 49,000, H = 48,500.
#[test]
fn v2_ret_over_the_cap_keeps_its_setup_x() {
    let inputs = kr_v2(
        px(50_000),
        px(45_000),
        Timing::LimitAtLine,
        LevelInput::Absent,
    );
    let v2 = v2_run(&V2_RETEST, B1_T4, &inputs).expect("a scenario, not a refusal");
    assert_eq!((v2.playbook, v2.x_source), (Playbook::Ret, XSource::Setup));
    assert_eq!(
        (
            v2.scenario.facts.entry_price,
            v2.scenario.facts.structure_floor,
            v2.scenario.facts.stop_price
        ),
        (px(50_000), Some(px(45_000)), Some(px(44_500)))
    );
    assert!(v2.scenario.provenance.stop_over_cap, "11 % over 8 %");
    assert_eq!(
        v2.legs,
        Some(LegPlan::Fallback(FallbackReason::NoConfluenceFact))
    );
    assert!(v2.scenario.facts.ladder_legs.is_empty());

    let collapsed = kr_v2(
        px(50_040),
        px(50_020),
        Timing::LimitAtLine,
        LevelInput::Absent,
    );
    let level = v2_run(&V2_RETEST, B1_T4, &collapsed).expect("a scenario");
    assert_eq!(level.x_source, XSource::AtrRoom { from: "LEVEL" });
    assert_eq!(
        (
            level.scenario.facts.entry_price,
            level.scenario.facts.structure_floor,
            level.scenario.facts.stop_price
        ),
        (px(50_000), Some(px(49_000)), Some(px(48_500)))
    );
    assert!(!level.scenario.provenance.stop_over_cap);
}

/// 정민님 2026-10-22 ("하락중인데 밑에 지지선 구간에다가 진입대기"): a retest ladders into the
/// support bands under its level. B1 T4, E 50,000, the pair's X 45,000, ATR 1,000, the 8 % cap:
///
/// ```text
/// sup3 45,500–46,000 (5.000)  X = ⌊45,272⌋₅₀ = 45,250  H = 44,750  5,250 = 10.5 % > 8 %
/// sup2 47,200–47,600 (6.000)  X = ⌊46,964⌋₅₀ = 46,950  H = 46,450  3,550 =  7.1 % ok → X
/// sup1 48,800–49,200 (4.500)
/// ```
///
/// Legs between X and E under E − 0.5 ATR = 49,500, strong bands only: leg 3 the strongest,
/// sup2's top 47,600; leg 2 the strongest at least 500 over it, sup1's top 49,200 — E 50,000,
/// 49,200, 47,600. Then X 1 D1 ATR under the deepest leg (2026-10-28 item 3): 46,600, H 46,100
/// (7.8 %, within the cap) — no band is X any more, so no zone is named.
#[test]
fn v2_ret_ladders_into_the_support_bands_under_its_level() {
    let levels = LevelInput::Bands(vec![
        band(1, 48_800, 49_200, 4_500, BandState::Tested),
        band(2, 47_200, 47_600, 6_000, BandState::Tested),
        band(3, 45_500, 46_000, 5_000, BandState::Untested),
    ]);
    let inputs = kr_v2(px(50_000), px(45_000), Timing::LimitAtLine, levels);
    let v2 = v2_run(&V2_RETEST, B1_T4, &inputs).expect("a scenario");
    assert_eq!(
        (v2.playbook, v2.variant, v2.x_source),
        (
            Playbook::Ret,
            Variant::Ret,
            XSource::AtrRoom { from: "LEG" }
        )
    );
    let facts = &v2.scenario.facts;
    assert_eq!(
        (facts.entry_price, facts.structure_floor, facts.stop_price),
        (px(50_000), Some(px(46_600)), Some(px(46_100)))
    );
    assert_eq!(
        v2.legs,
        Some(LegPlan::Bands(vec![(px(49_200), 1), (px(47_600), 2)]))
    );
    assert_eq!(facts.ladder_legs, vec![px(49_200), px(47_600)]);
    assert_eq!(v2.scenario.provenance.support_zone, "");
}

/// A momentum anchor on a setup package, and a non-breakout pair after a
/// breakout, are `V2_SOURCE_MISMATCH`.
#[test]
fn v2_refuses_a_source_its_playbook_does_not_read() {
    let mut inputs = kr_v2(
        px(50_012),
        fixed(479_805, 1),
        Timing::LineCross,
        LevelInput::Absent,
    );
    inputs.source = V2Source::Momentum(MomentumAnchor {
        entry_kind: MomEntry::OrbHigh,
        entry: px(50_100),
        stop_kind: MomStop::M3SwingLow,
        invalidation: px(49_500),
        stop_atr: atr(150.0),
        atr_source: stock_strategy::lifecycle::MomAtrSource::M3,
        observed_at_ns: CREATED_NS - 60 * SECOND_NS,
        session_close_ns: CREATED_NS + 3_600 * SECOND_NS,
    });
    assert_eq!(
        v2_run(&V2_BREAKOUT, A2_T2, &inputs).unwrap_err().code(),
        "V2_SOURCE_MISMATCH"
    );
    let mut after = kr_v2(
        px(50_000),
        px(45_000),
        Timing::LimitAtLine,
        LevelInput::Absent,
    );
    if let V2Source::Setup { stage, .. } = &mut after.source {
        *stage = SetupStage::AfterBreakout;
    }
    assert_eq!(
        v2_run(&V2_RETEST, B1_T4, &after).unwrap_err().code(),
        "V2_SOURCE_MISMATCH"
    );
}

/// `PB-BRK-PB`: the same A2 pair after its breakout — X = ⌊(E − 0.5 ATR) ×
/// 0.995⌋₅₀ = ⌊49,600 × 0.995⌋₅₀ = ⌊49,352⌋₅₀ = 49,350, then 1 D1 ATR under E (2026-10-28 item 2):
/// 49,100, H = 48,600.
#[test]
fn v2_brk_pb_x_is_the_breakout_band_low_under_the_buffer() {
    let mut inputs = kr_v2(
        px(50_012),
        px(40_000),
        Timing::LineCross,
        LevelInput::Absent,
    );
    if let V2Source::Setup { stage, .. } = &mut inputs.source {
        *stage = SetupStage::AfterBreakout;
    }
    let v2 = v2_run(&V2_BREAKOUT, A2_T2, &inputs).expect("a scenario");
    assert_eq!((v2.playbook, v2.variant), (Playbook::BrkPb, Variant::BrkPb));
    assert_eq!(
        v2.x_source,
        XSource::AtrRoom {
            from: "BREAKOUT_BAND"
        }
    );
    assert_eq!(
        (
            v2.scenario.facts.structure_floor,
            v2.scenario.facts.stop_price
        ),
        (Some(px(49_100)), Some(px(48_600)))
    );
}

/// 2026-10-28 (lead design item 2, 정민님 "손절을 한 칸으로 놔서"): the close-break line `X` — what the
/// lot freezes as `entry_structure_lo` — sits at least 1 D1 ATR under `E`. A2 T2, E 49,100 (the
/// pre-breakout line, 2026-10-28: the pivot 50,100 — 50,012 up — less 1 D1 ATR), ATR 1,000, cushion
/// 0.5, buffer 50 bp: sup1 48,600–48,800 is the band rule's `X` ⌊48,357⌋₅₀ = 48,350, only 750 under
/// `E` — it goes to `E − 1 ATR` = 48,100 (`ATR_ROOM_FROM_BAND`), H 47,600. A band already a full
/// ATR under `E` stays where it is. A band between `E` and the pivot (49,600–49,800) is over the
/// entry: no `X` of the pre-breakout line — the setup's `X`, too wide: drawn on it, flagged
/// `stop_over_cap` (2026-11-03).
#[test]
fn v2_x_sits_at_least_one_d1_atr_under_e() {
    let tight = LevelInput::Bands(vec![band(1, 48_600, 48_800, 5_000, BandState::Tested)]);
    let inputs = kr_v2(px(50_012), px(40_000), Timing::LineCross, tight);
    let v2 = v2_run(&V2_BREAKOUT, A2_T2, &inputs).expect("a scenario");
    assert_eq!((v2.playbook, v2.variant), (Playbook::Brk, Variant::Brk));
    assert_eq!(v2.x_source, XSource::AtrRoom { from: "BAND" });
    assert_eq!(v2.x_source.code(), "ATR_ROOM_FROM_BAND");
    let facts = &v2.scenario.facts;
    assert_eq!(
        (facts.entry_price, facts.structure_floor, facts.stop_price),
        (px(49_100), Some(px(48_100)), Some(px(47_600)))
    );
    // A band 1,550 under E keeps its own X.
    let room = LevelInput::Bands(vec![band(1, 47_800, 48_000, 5_000, BandState::Tested)]);
    let inputs = kr_v2(px(50_012), px(40_000), Timing::LineCross, room);
    let v2 = v2_run(&V2_BREAKOUT, A2_T2, &inputs).expect("a scenario");
    assert_eq!(v2.x_source, XSource::Band { k: 1 });
    assert_eq!(v2.scenario.facts.structure_floor, Some(px(47_550)));
    // A band over the pre-breakout line sets no X.
    let over = LevelInput::Bands(vec![band(1, 49_600, 49_800, 5_000, BandState::Tested)]);
    let inputs = kr_v2(px(50_012), px(40_000), Timing::LineCross, over);
    let wide = v2_run(&V2_BREAKOUT, A2_T2, &inputs).expect("a wide scenario, not a refusal");
    assert_eq!(wide.x_source, XSource::Setup);
    assert_eq!(
        (
            wide.scenario.facts.entry_price,
            wide.scenario.facts.stop_price
        ),
        (px(49_100), Some(px(39_500)))
    );
    assert!(wide.scenario.provenance.stop_over_cap);
}

/// [`pick_legs`] (STR-32 §2 `PB-PULL`): E 50,000, X 44,000, ATR 1,000 — the
/// gap 500, so a band whose top is over 49,500 is no leg; a broken band never
/// is; and (2026-10-28 item 3) a band under the strong-support strength (4.159, H1's) never is —
/// sup4 (2.000) is passed. Leg 3 = the strongest (sup3, 6.000), leg 2 = the strongest at least the
/// gap over it (sup2 48,400, 5.000). Only weak bands in range: no leg (the setup geometry).
#[test]
fn legs_sit_on_the_strongest_bands_between_x_and_e() {
    let pick = |levels: &LevelInput| {
        pick_legs(
            MarketId::Kr,
            px(50_000),
            px(44_000),
            levels,
            atr(1_000.0),
            0,
        )
        .expect("legs")
    };
    assert_eq!(
        pick(&LevelInput::Absent),
        LegPlan::Fallback(FallbackReason::NoConfluenceFact)
    );
    assert_eq!(
        pick(&LevelInput::Bands(Vec::new())),
        LegPlan::Fallback(FallbackReason::NoBandInRange)
    );
    let bands = LevelInput::Bands(vec![
        band(1, 49_700, 49_800, 9_000, BandState::Untested),
        band(2, 48_000, 48_400, 5_000, BandState::Tested),
        band(3, 46_500, 47_000, 6_000, BandState::Tested),
        band(4, 45_000, 45_300, 2_000, BandState::Flipped),
        band(5, 44_500, 44_800, 9_000, BandState::Broken),
    ]);
    assert_eq!(
        pick(&bands),
        LegPlan::Bands(vec![(px(48_400), 2), (px(47_000), 3)])
    );
    // The same bands under the strong strength: no leg on them.
    let weak = LevelInput::Bands(vec![
        band(2, 48_000, 48_400, 1_500, BandState::Tested),
        band(3, 46_500, 47_000, 3_000, BandState::Tested),
        band(4, 45_000, 45_300, 2_000, BandState::Flipped),
    ]);
    assert_eq!(
        pick(&weak),
        LegPlan::Fallback(FallbackReason::NoBandInRange)
    );
    // Only bands too close to E or under X: no leg.
    let none = LevelInput::Bands(vec![
        band(1, 49_700, 49_800, 9_000, BandState::Untested),
        band(2, 43_000, 43_500, 9_000, BandState::Tested),
    ]);
    assert_eq!(
        pick(&none),
        LegPlan::Fallback(FallbackReason::NoBandInRange)
    );
}

static V2_PULLBACK: LazyLock<NormalizedStrategyIr> = LazyLock::new(|| {
    compile_ir(&setup_package_v2(
        "D1_SETUPS_PULLBACK_V1",
        r#"["T4_LIMIT_AT_LINE", "T5_SIGNAL_BAR"]"#,
    ))
});

/// 정민님 2026-10-22 (MPC): a D1 pullback's X is a support zone of its own timeframe or higher —
/// an H1-only band is never its X. sup3 (47,000, H1 only) would be the deepest band within the
/// 8 % cap (X ⌊46,765⌋₅₀ = 46,750); it is passed over for sup2 (D1+H1): X 47,750, H 47,250. The
/// provenance names the band and its timeframes.
#[test]
fn v2_pullback_x_is_a_band_of_its_own_timeframe() {
    let h1_only = LevelBand {
        tfs: "H1".to_owned(),
        ..band(3, 47_000, 47_400, 3_000, BandState::Tested)
    };
    let levels = LevelInput::Bands(vec![
        band(2, 48_000, 48_400, 1_500, BandState::Tested),
        h1_only,
        band(4, 45_000, 45_300, 2_000, BandState::Flipped),
    ]);
    let inputs = kr_v2(px(50_000), px(44_000), Timing::LimitAtLine, levels);
    let v2 = v2_run(&V2_PULLBACK, "D1_SETUP_C4_SUPPORT_ZONE_T4", &inputs).expect("a scenario");
    assert_eq!(v2.x_source, XSource::Band { k: 2 });
    assert_eq!(v2.scenario.provenance.support_zone, "sup2:D1+H1");
    let facts = &v2.scenario.facts;
    assert_eq!(
        (facts.structure_floor, facts.stop_price),
        (Some(px(47_750)), Some(px(47_250)))
    );
}

/// A C4 T4 pullback (8 % cap): X walks up the bands to sup2 (sup4 11.5 %,
/// sup3 8.5 % wide), X = 47,750; the legs are the strong usable bands between X and E = 50,000
/// less the 500 gap — sup2's top 48,400 alone, frozen on the facts; then (2026-10-28 item 3) X goes
/// 1 D1 ATR under that deepest leg: 47,400 (`ATR_ROOM_FROM_LEG`), H = 46,900.
#[test]
fn v2_pullback_freezes_its_band_legs_on_the_facts() {
    let levels = LevelInput::Bands(vec![
        band(2, 48_000, 48_400, 5_000, BandState::Tested),
        band(3, 46_500, 47_000, 3_000, BandState::Tested),
        band(4, 45_000, 45_300, 2_000, BandState::Flipped),
    ]);
    let inputs = kr_v2(px(50_000), px(44_000), Timing::LimitAtLine, levels);
    let v2 = v2_run(&V2_PULLBACK, "D1_SETUP_C4_SUPPORT_ZONE_T4", &inputs).expect("a scenario");
    assert_eq!(
        (v2.playbook, v2.x_source),
        (Playbook::Pull, XSource::AtrRoom { from: "LEG" })
    );
    assert_eq!(v2.x_source.code(), "ATR_ROOM_FROM_LEG");
    let facts = &v2.scenario.facts;
    assert_eq!(
        (facts.entry_price, facts.structure_floor, facts.stop_price),
        (px(50_000), Some(px(47_400)), Some(px(46_900)))
    );
    assert_eq!(v2.legs, Some(LegPlan::Bands(vec![(px(48_400), 2)])));
    assert_eq!(facts.ladder_legs, vec![px(48_400)]);

    // No fact: the setup geometry, no frozen legs, the fallback said.
    let inputs = kr_v2(
        px(50_000),
        px(47_000),
        Timing::LimitAtLine,
        LevelInput::Absent,
    );
    let v2 = v2_run(&V2_PULLBACK, "D1_SETUP_C4_SUPPORT_ZONE_T4", &inputs).expect("a scenario");
    assert_eq!(
        v2.legs,
        Some(LegPlan::Fallback(FallbackReason::NoConfluenceFact))
    );
    assert!(v2.scenario.facts.ladder_legs.is_empty());
}
