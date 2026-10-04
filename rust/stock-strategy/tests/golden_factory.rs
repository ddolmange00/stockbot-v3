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

use std::collections::BTreeSet;
use std::sync::LazyLock;

use stock_data::bar::to_f64;
use stock_data::calendar::{TradingDaySet, UsRuleCalendar, local_datetime, market_tz};
use stock_data::error::KernelError;
use stock_data::indicators::AtrValue;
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
    REACH_ATR_PER_SESSION, REACH_MAX_PERCENT_OF_PRICE, STALE_BREAKOUT_PERCENT, STOP_BUFFER_ATR,
    ScenarioFactory, SupportZone, SwingInputs, SwingScenario, TRIGGER_LEVEL, entry_unreachable,
    on_candidate_ready, scenario_id, swing_v1, trigger_level,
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
    assert_eq!(
        ScenarioFactory::ALL,
        [ScenarioFactory::SwingV1, ScenarioFactory::SwingV2]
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
        FactoryRefusal::DegenerateStop { reason: "x" },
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
            "NO_SCENARIO_FACTORY",
            "STALE_BREAKOUT",
            "SUPPORT_ZONE_INCONSISTENT",
            "UNSUPPORTED_LABEL",
            "UNSUPPORTED_SCENARIO_FACTORY",
            "ZONE_ANCHOR_MISMATCH",
        ])
    );
}
