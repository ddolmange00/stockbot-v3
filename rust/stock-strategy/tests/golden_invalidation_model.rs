//! Golden: the `STRATEGY.md` §4-1 invalidation model in the compiler and its
//! kernels — `SWING_PM_V3`, `SWING_SCENARIO_FACTORY_V2`,
//! `SWING_INVALIDATION_LADDER_V1` and the package `S04_SWING_BREAKOUT@1.3.0`
//! that declares them as one unit (PLAN STR-27).
//!
//! New semantics, so every number below is computed by hand in the comment
//! beside it; nothing is pinned to a Python original (the legacy had no X/H
//! model).
//!
//! * **happy path** — 1.3.0 compiles to `SWING_PM_V3` with the §4-1 values;
//!   the factory places `X` on the base zone's low and `H = X − 0.5 ATR`; the
//!   ladder plan sizes every tranche at the planned average;
//! * **boundary** — every new range at its edges; the cushion rounding; a leg
//!   at `X` is not placed; the notional cap; a budget too small for a leg;
//! * **malformed** — a half-declared model at each axis; no structure; V1's
//!   producer on a V2 pin;
//! * **restart / version pin** — 1.0.0–1.2.0 keep their content addresses and
//!   fingerprints.
//!
//! STR-31 (`plan/impl/STR-31-setups.md` §3, §4): the setup scenario factory is
//! a member of the model's unit beside V2 (`x_model_unit_accepts_setup_factory`),
//! and the setup ladder — three equal tranches between `E` and `X` — is a
//! kernel of the same 1R arithmetic (`plan_setup_ladder`).

use std::collections::BTreeSet;
use std::sync::LazyLock;

use stock_data::bar::to_f64;
use stock_data::calendar::{TradingDaySet, local_datetime, market_tz};
use stock_data::indicators::AtrValue;
use stock_data::screen::setups::Timing;
use stock_data::structure::key_levels::{BaseLowProvenance, BaseLowResolution};
use stock_data::structure::level_map::{
    LevelSource, LevelZone, Timeframe as LevelTimeframe, ZoneRole, ZoneSide,
};
use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;
use stock_strategy::compile;
use stock_strategy::error::{CompileError, Stage};
use stock_strategy::ir::{CompileContext, CompiledPackage};
use stock_strategy::lifecycle::{
    BreakoutDetection, FactoryRefusal, FloorSource, INVALIDATION_HARD_STOP, ScenarioFactory,
    SupportZone, SwingInputs, swing_scenario_at, swing_v1_at, swing_v2_at, trigger_level,
};
use stock_strategy::policy_params::{
    ConfirmTf, PositionGrammar, PositionPolicyParams, SwingPmParams,
};
use stock_strategy::position_policy_params;
use stock_strategy::registry::policy::DiscoveryRule;
use stock_strategy::swing_ladder::{
    InvalidationLadderInput, LadderGeometry, LadderRefusal, LegSource, PlannedTranche,
    SETUP_LADDER_PAIRS, SetupLadder, SetupLadderInput, plan_invalidation_ladder, plan_setup_ladder,
    plan_setup_ladder_on, setup_ladder_prices,
};

fn lf(source: &str) -> String {
    source.replace("\r\n", "\n")
}

static S04_1_0_0: LazyLock<String> = LazyLock::new(|| {
    lf(include_str!(
        "../../../strategies/packages/S04_SWING_BREAKOUT/1.0.0/strategy.toml"
    ))
});
static S04_1_1_0: LazyLock<String> = LazyLock::new(|| {
    lf(include_str!(
        "../../../strategies/packages/S04_SWING_BREAKOUT/1.1.0/strategy.toml"
    ))
});
static S04_1_2_0: LazyLock<String> = LazyLock::new(|| {
    lf(include_str!(
        "../../../strategies/packages/S04_SWING_BREAKOUT/1.2.0/strategy.toml"
    ))
});
static S04_1_3_0: LazyLock<String> = LazyLock::new(|| {
    lf(include_str!(
        "../../../strategies/packages/S04_SWING_BREAKOUT/1.3.0/strategy.toml"
    ))
});
static S04_1_4_0: LazyLock<String> = LazyLock::new(|| {
    lf(include_str!(
        "../../../strategies/packages/S04_SWING_BREAKOUT/1.4.0/strategy.toml"
    ))
});

/// The pins `golden_pm_v2.rs` holds — the new policies leave them where they
/// were (an old lot's pin still verifies).
const PIN_1_0_0: (&str, &str) = (
    "fd3561994973af6557761c0d5ecbb18f4ceb1c10a13309403375235888c814c0",
    "5f8d7e9c9d0b0d6d55e360b0912047f58ccd06877e2ebf8b48e4746e89e070dc",
);
const PIN_1_1_0: (&str, &str) = (
    "27f2db3edc69f59aed9317d013e58e15b22b34b73775d1f9232b7d4c28dc5fc4",
    "3a8e2d7319beff8bf38a52efca5c650337fec3a9d40cb22238217ea2be339eab",
);
const PIN_1_2_0: (&str, &str) = (
    "3ae5d9e2424dcb3fa0e8636bc97a0e275fe343df956f22c73c1f0aaa4c491bc9",
    "98027867831922919b17a221ed3e51443bfe46b8788563c5dbde21c74cff38c3",
);

fn context() -> CompileContext<'static> {
    CompileContext::builtin("0.1.0", "0.1.0", 1_758_400_000_000_000_000)
        .expect("the builtin registries build")
}

fn compiled(source: &str) -> CompiledPackage {
    compile(source, &context())
        .unwrap_or_else(|error| panic!("must compile: {} {error}", error.code()))
}

fn swing(package: &CompiledPackage) -> SwingPmParams {
    match position_policy_params(&package.frozen.ir) {
        Ok(PositionPolicyParams::Swing(params)) => params,
        other => panic!("expected swing parameters, got {other:?}"),
    }
}

/// `source` with the one line starting `key = ` replaced by `key = value`.
fn with_key(source: &str, key: &str, value: &str) -> String {
    let prefix = format!("{key} = ");
    let mut found = false;
    let lines: Vec<String> = source
        .lines()
        .map(|line| {
            if line.starts_with(&prefix) {
                found = true;
                format!("{key} = {value}")
            } else {
                line.to_owned()
            }
        })
        .collect();
    assert!(found, "{key} is declared");
    lines.join("\n") + "\n"
}

fn refusal(source: &str) -> CompileError {
    let error = compile(source, &context()).expect_err("must be refused");
    assert_eq!(error.stage(), Stage::SemanticInvariants, "{error:?}");
    error
}

// ------------------------------------------------------------- the package

#[test]
fn the_old_versions_keep_their_pins() {
    for (source, (hash, fingerprint), version) in [
        (&*S04_1_0_0, PIN_1_0_0, "1.0.0"),
        (&*S04_1_1_0, PIN_1_1_0, "1.1.0"),
        (&*S04_1_2_0, PIN_1_2_0, "1.2.0"),
    ] {
        let package = compiled(source);
        assert_eq!(
            (package.package_hash.as_str(), package.fingerprint.as_str()),
            (hash, fingerprint),
            "{version}"
        );
    }
}

/// 1.3.0 is the whole §4-1 model: `SWING_PM_V3` over 1.2.0's V2 values, the
/// X/H factory, the §4-1 ladder and loss definition, and no entry
/// invalidation guard.
#[test]
fn s04_1_3_0_declares_the_invalidation_model() {
    let old = compiled(&S04_1_2_0);
    let new = compiled(&S04_1_3_0);
    let ir = &new.frozen.ir;
    assert_eq!(ir.identity.version, "1.3.0");
    assert_eq!(ir.position_policy.version, "3.0.0");
    for (id, version) in [
        ("SWING_PM_V3", "1.0.0"),
        ("SWING_SCENARIO_FACTORY_V2", "1.0.0"),
        ("SWING_INVALIDATION_LADDER_V1", "1.0.0"),
        ("INVALIDATION_HARD_STOP_V1", "1.0.0"),
    ] {
        assert_eq!(ir.policy_refs[id].version, version, "{id}");
    }
    assert_eq!(
        ScenarioFactory::of(ir),
        Ok(ScenarioFactory::SwingV2),
        "the X/H factory"
    );
    assert!(ScenarioFactory::SwingV2.is_invalidation_model());
    assert!(!ScenarioFactory::SwingV1.is_invalidation_model());
    assert_eq!(
        ir.scenario.coordinates.stop.as_deref(),
        Some(INVALIDATION_HARD_STOP)
    );
    assert_eq!(
        format!("{:?}", ir.entry.invalidate),
        "Absent",
        "a trigger re-entry no longer invalidates (§4-1 S04 행)"
    );
    let specs: Vec<&str> = ir
        .scenario
        .invalidation
        .iter()
        .map(|clause| clause.spec.as_str())
        .collect();
    assert_eq!(
        specs,
        [
            "invalidation_line_close_break",
            "hard_stop_intraday_touch",
            "adverse_disclosure_block"
        ]
    );

    let (old, new) = (swing(&old), swing(&new));
    assert_eq!(new.grammar(), PositionGrammar::SwingV3);
    assert_eq!(new.v2(), old.v2(), "the J/K values are 1.2.0's");
    let v3 = new.v3().expect("V3 keys");
    // 0.5 ATR = 500 000 ppm · D1 × 1 · 50 bp · 8 % = 80 000 ppm.
    assert_eq!(
        (
            v3.hard_stop_cushion_atr_ppm(),
            v3.invalidation_confirm_tf(),
            v3.invalidation_confirm_bars(),
            v3.invalidation_confirm_buffer_bps(),
            v3.stop_width_cap_ppm(),
        ),
        (500_000, ConfirmTf::D1, 1, 50, 80_000)
    );
    let old_text = PositionPolicyParams::Swing(old).canonical_text();
    let new_text = PositionPolicyParams::Swing(new).canonical_text();
    assert_eq!(
        new_text,
        format!(
            "SWING_PM_V3{};hard_stop_cushion_atr=500000;invalidation_confirm_tf=D1;\
             invalidation_confirm_bars=1;invalidation_confirm_buffer_bps=50;\
             stop_width_cap_pct=80000",
            old_text.strip_prefix("SWING_PM_V2").expect("the V2 code")
        )
    );
}

#[test]
fn each_v3_range_at_its_edges() {
    for (key, value) in [
        ("hard_stop_cushion_atr", "0.000001"),
        ("hard_stop_cushion_atr", "10.0"),
        ("invalidation_confirm_bars", "5"),
        ("invalidation_confirm_buffer_bps", "0"),
        ("invalidation_confirm_buffer_bps", "500"),
        ("stop_width_cap_pct", "20.0"),
        ("stop_width_cap_pct", "0.0001"),
    ] {
        compiled(&with_key(&S04_1_3_0, key, value));
    }
    for (key, value, constraint) in [
        ("hard_stop_cushion_atr", "0.0", "0 < value <= 10"),
        ("invalidation_confirm_tf", "\"M15\"", "one of D1"),
        ("invalidation_confirm_bars", "0", "1 <= value <= 5"),
        ("invalidation_confirm_bars", "6", "1 <= value <= 5"),
        (
            "invalidation_confirm_buffer_bps",
            "501",
            "0 <= value <= 500",
        ),
        ("stop_width_cap_pct", "20.0001", "0 < value <= 20"),
        ("stop_width_cap_pct", "0.0", "0 < value <= 20"),
    ] {
        match refusal(&with_key(&S04_1_3_0, key, value)) {
            CompileError::PolicyParamInvalid {
                key: found,
                constraint: said,
                ..
            } => assert_eq!((found.as_str(), said.as_str()), (key, constraint)),
            other => panic!("{key} = {value}: {other:?}"),
        }
    }
}

/// The model is one unit: each axis pinned alone, or left out, is refused on
/// that axis.
#[test]
fn a_half_declared_model_is_refused_on_its_axis() {
    let axis_of = |source: &str| match refusal(source) {
        CompileError::PolicyIncompatible { axis, .. } => axis,
        other => panic!("expected POLICY_INCOMPATIBLE, got {other:?}"),
    };
    // V3 with each other axis put back to 1.2.0's.
    for (from, to, axis) in [
        (
            "\"SWING_SCENARIO_FACTORY_V2\"",
            "\"SWING_SCENARIO_FACTORY_V1\"",
            "scenario.policy_refs",
        ),
        (
            "\"SWING_INVALIDATION_LADDER_V1\"",
            "\"SWING_STARTER_LADDER_V1\"",
            "capital_policy.tranche_policy_ref",
        ),
        (
            "\"INVALIDATION_HARD_STOP_V1\"",
            "\"STRUCTURAL_INVALIDATION_V1\"",
            "capital_policy.loss_definition_ref",
        ),
    ] {
        let source = S04_1_3_0.replacen(from, to, 1);
        assert_ne!(source, *S04_1_3_0);
        assert_eq!(axis_of(&source), axis, "{to}");
    }
    // 1.2.0 (SWING_PM_V2) with one X-model axis.
    for (from, to, axis) in [
        (
            "\"SWING_SCENARIO_FACTORY_V1\"",
            "\"SWING_SCENARIO_FACTORY_V2\"",
            "scenario.policy_refs",
        ),
        (
            "\"SWING_STARTER_LADDER_V1\"",
            "\"SWING_INVALIDATION_LADDER_V1\"",
            "capital_policy.tranche_policy_ref",
        ),
        (
            "\"STRUCTURAL_INVALIDATION_V1\"",
            "\"INVALIDATION_HARD_STOP_V1\"",
            "capital_policy.loss_definition_ref",
        ),
    ] {
        let source = S04_1_2_0.replacen(from, to, 1);
        assert_ne!(source, *S04_1_2_0);
        assert_eq!(axis_of(&source), axis, "{to}");
    }
    // FIX-1025 H2: the V2 ladder is the model's tranche too — 1.3.0 on it compiles, 1.2.0 on it
    // is refused on the tranche axis.
    let on_v2 = S04_1_3_0.replacen(
        "\"SWING_INVALIDATION_LADDER_V1\"",
        "\"SWING_INVALIDATION_LADDER_V2\"",
        1,
    );
    assert_ne!(on_v2, *S04_1_3_0);
    let ir = compiled(&on_v2).frozen.ir;
    assert_eq!(
        ir.policy_refs["SWING_INVALIDATION_LADDER_V2"].version,
        "1.0.0"
    );
    assert_eq!(
        LadderGeometry::of_tranche("SWING_INVALIDATION_LADDER_V2"),
        Some(LadderGeometry::V2)
    );
    let v2_alone = S04_1_2_0.replacen(
        "\"SWING_STARTER_LADDER_V1\"",
        "\"SWING_INVALIDATION_LADDER_V2\"",
        1,
    );
    assert_eq!(axis_of(&v2_alone), "capital_policy.tranche_policy_ref");
}

// ------------------------------------------------------------- the factory

const DAY_NS: i64 = 86_400_000_000_000;
const SECOND_NS: i64 = 1_000_000_000;
const NOON_KST_NS: i64 = 3 * 3_600 * SECOND_NS;
const SEP_01: i64 = 20_697;
const OCT_30: i64 = 20_756;
/// 2026-09-21 (Monday) 15:40 KST.
const CREATED_NS: i64 = 1_789_972_800 * SECOND_NS;

static CALENDAR: LazyLock<TradingDaySet> = LazyLock::new(|| {
    let date =
        |day: i64| local_datetime(day * DAY_NS + NOON_KST_NS, market_tz(MarketId::Kr)).date_naive();
    let open: BTreeSet<_> = (SEP_01..=OCT_30)
        .filter(|day| (1..=5).contains(&(day + 4).rem_euclid(7)))
        .map(date)
        .collect();
    TradingDaySet::kr(open, (date(SEP_01), date(OCT_30)), "golden-kr").expect("KR calendar")
});

fn px(raw: i64) -> Fixed {
    Fixed::new(raw, 0).expect("scale 0")
}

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
        sources: vec![LevelSource::WeeklySupport],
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

/// A KR rectangle breakout at 50,000 (last close 51,000) over `resolution`,
/// ATR `atr`.
fn inputs(resolution: BaseLowResolution, atr: f64) -> SwingInputs {
    let level = px(50_000);
    SwingInputs {
        market: MarketId::Kr,
        last_price: px(51_000),
        breakout: BreakoutDetection {
            breakout_level: level,
            base_low: Some(px(45_000)),
            detector: "RECTANGLE".to_owned(),
        },
        support_zone: SupportZone {
            anchor: trigger_level(MarketId::Kr, level).expect("entry"),
            resolution,
        },
        atr_14: AtrValue::new(atr, 0).expect("atr"),
    }
}

fn found(lo: i64) -> BaseLowResolution {
    BaseLowResolution {
        provenance: BaseLowProvenance::Found,
        zone: Some(zone_at(px(lo))),
    }
}

fn v2(inputs: &SwingInputs) -> Result<(i64, i64, i64, i64), FactoryRefusal> {
    let ir = &compiled(&S04_1_3_0).frozen.ir;
    let built = swing_v2_at(ir, "SCN:golden".to_owned(), CREATED_NS, inputs, &*CALENDAR)?;
    let facts = built.facts;
    assert_eq!(built.provenance.factory, ScenarioFactory::SwingV2);
    assert_eq!(built.provenance.floor_source, FloorSource::BaseLow);
    assert!(!built.provenance.atr_floor_widened);
    let cushion = built
        .provenance
        .hard_stop_cushion
        .expect("V2 states its cushion");
    assert_eq!(facts.structure_floor, Some(built.provenance.floor));
    assert_eq!(facts.target_price, None);
    Ok((
        facts.entry_price.raw(),
        facts.stop_price.expect("H").raw(),
        facts.structure_floor.expect("X").raw(),
        cushion.raw(),
    ))
}

#[test]
fn x_is_the_base_zone_low_and_h_is_half_an_atr_under_it() {
    // X = the base zone's low 48,000; H = 48,000 − ceil(0.5 × 1,000) = 47,500
    // (on the 50-won tick of 20,000–50,000). V1 put its stop at
    // 48,000 − ceil(0.4 × 1,000) = 47,600 (≥ 1 ATR under 50,000).
    assert_eq!(
        v2(&inputs(found(48_000), 1_000.0)),
        Ok((50_000, 47_500, 48_000, 500))
    );
    // A shallow base: X = 49,500, H = 49,000 — no 1.0 ATR floor any more
    // (V1: 49,500 − 400 = 49,100, widened to 50,000 − 1,000 = 49,000).
    assert_eq!(
        v2(&inputs(found(49_500), 1_000.0)),
        Ok((50_000, 49_000, 49_500, 500))
    );
    // Rounding puts H lower, never higher: 0.5 × 1,234.5 = 617.25 → 618;
    // 48,000 − 618 = 47,382 → down to the 50-won tick 47,350; X − H = 650.
    assert_eq!(
        v2(&inputs(found(48_000), 1_234.5)),
        Ok((50_000, 47_350, 48_000, 650))
    );
}

#[test]
fn no_structure_no_scenario() {
    let absent = BaseLowResolution {
        provenance: BaseLowProvenance::Absent,
        zone: None,
    };
    let too_deep = BaseLowResolution {
        provenance: BaseLowProvenance::TooDeep,
        zone: Some(zone_at(px(40_000))),
    };
    for (resolution, reason) in [(absent, "base_low_absent"), (too_deep, "base_low_too_deep")] {
        let refusal = v2(&inputs(resolution, 1_000.0)).expect_err("no X");
        assert_eq!(refusal.code(), "NO_INVALIDATION_STRUCTURE");
        assert_eq!(
            refusal,
            FactoryRefusal::NoInvalidationStructure { reason },
            "never the breakout level, never an ATR distance"
        );
    }
    // An X so low that H would not be above zero.
    let deep_cushion = with_key(&S04_1_3_0, "hard_stop_cushion_atr", "10.0");
    let ir = &compiled(&deep_cushion).frozen.ir;
    let refusal = swing_v2_at(
        ir,
        "SCN:golden".to_owned(),
        CREATED_NS,
        &inputs(found(48_000), 5_000.0),
        &*CALENDAR,
    )
    .expect_err("H = 48,000 − 50,000 is not above zero");
    assert_eq!(refusal.code(), "DEGENERATE_STOP");
}

#[test]
fn each_factory_refuses_the_other_pin_and_the_dispatcher_picks_by_pin() {
    let v3_ir = compiled(&S04_1_3_0).frozen.ir;
    let v2_ir = compiled(&S04_1_2_0).frozen.ir;
    let standard = inputs(found(48_000), 1_000.0);
    let v1_on_v2 = swing_v1_at(&v3_ir, "S".to_owned(), CREATED_NS, &standard, &*CALENDAR)
        .expect_err("V1's producer on a V2 pin");
    assert_eq!(v1_on_v2.code(), "UNSUPPORTED_SCENARIO_FACTORY");
    let v2_on_v1 = swing_v2_at(&v2_ir, "S".to_owned(), CREATED_NS, &standard, &*CALENDAR)
        .expect_err("V2's producer on a V1 pin");
    assert_eq!(v2_on_v1.code(), "UNSUPPORTED_SCENARIO_FACTORY");
    let by_pin = |ir| {
        swing_scenario_at(ir, "S".to_owned(), CREATED_NS, &standard, &*CALENDAR)
            .expect("produces")
            .facts
            .stop_price
            .expect("stop")
            .raw()
    };
    assert_eq!(by_pin(&v2_ir), 47_600, "V1: floor − 0.4 ATR");
    assert_eq!(by_pin(&v3_ir), 47_500, "V2: X − 0.5 ATR");
}

// -------------------------------------------------------------- the ladder

#[allow(clippy::too_many_arguments)]
fn ladder(
    starter: i64,
    main: Option<i64>,
    x: i64,
    h: i64,
    budget: i128,
    cap: i128,
    supports: &[i128],
    atr: Option<i128>,
) -> Result<stock_strategy::swing_ladder::InvalidationLadder, LadderRefusal> {
    ladder_on(
        LadderGeometry::V1,
        (starter, main, x, h),
        budget,
        cap,
        supports,
        atr,
    )
}

fn ladder_on(
    geometry: LadderGeometry,
    (starter, main, x, h): (i64, Option<i64>, i64, i64),
    budget: i128,
    cap: i128,
    supports: &[i128],
    atr: Option<i128>,
) -> Result<stock_strategy::swing_ladder::InvalidationLadder, LadderRefusal> {
    plan_invalidation_ladder(&InvalidationLadderInput {
        market: MarketId::Kr,
        starter_limit: px(starter),
        main_limit: main.map(px),
        invalidation: px(x),
        hard_stop: px(h),
        budget_1r: budget,
        notional_cap: cap,
        order_cap: None,
        supports_below: supports,
        atr,
        geometry,
    })
}

/// FIX-1025 H2 (`SWING_INVALIDATION_LADDER_V2`, APA 10-23): starter 49,800, main 51,500, X 46,000,
/// H 45,500, supports 49,500 (0.3 ATR under the starter), 49,000 and 48,000, ATR 1,000, 1R
/// 100,000, cap 4,000,000.
///
/// V1 takes the near 49,500 (`max(49,500, 49,300)`) — the leg the average already sits on. V2:
/// leg1 = the nearest support at least 750 under 49,800 = 49,000; leg2 = the nearest at least 750
/// under 49,000 = 48,000 (structure both). The main the input gives is not planned (lead 10-25:
/// the first fill at E carries the 2 of 2:1:1; an add above E is the pyramid's, H6) → weights
/// starter 2 · 1 · 1. p − H = 4,300 · 3,500 · 2,500, D = 14,600, S = 196,600, cap × D / S =
/// 297,049 > 1R → B' = 100,000; q = floor(200,000 / 14,600) = 13 · floor(100,000 / 14,600) = 6 · 6;
/// Σ qᵢ (pᵢ − H) = 55,900 + 21,000 + 15,000 = 91,900 ≤ 1R.
#[test]
fn the_v2_entry_is_the_starter_at_two_and_its_legs_stand_clear_of_the_tranche_above() {
    let lines = (49_800, Some(51_500), 46_000, 45_500);
    let supports = [49_500, 49_000, 48_000];
    let v1 = ladder_on(
        LadderGeometry::V1,
        lines,
        100_000,
        4_000_000,
        &supports,
        Some(1_000),
    )
    .expect("V1 plans");
    assert_eq!(v1.legs[0].price, px(49_500), "V1: the nearer support wins");
    let plan = ladder_on(
        LadderGeometry::V2,
        lines,
        100_000,
        4_000_000,
        &supports,
        Some(1_000),
    )
    .expect("V2 plans");
    assert_eq!(plan.starter_qty, 13);
    assert_eq!(plan.main, None, "no main above E on V2");
    assert_eq!(plan.legs, [tranche(49_000, 6), tranche(48_000, 6)]);
    assert_eq!(
        plan.leg_sources,
        [LegSource::Structure, LegSource::Structure]
    );
    assert_eq!(plan.planned_risk, 91_900);
    assert_eq!((plan.planned_qty, plan.planned_notional), (25, 1_229_400));
}

/// OVERHAUL-1103 D10 (the lead's 11-03 measurement: of a second rung's fills sitting at `X`, 51 % KR
/// / 47 % US closed under `X` the same session): no V2 leg rests under `X` + 0.5 ATR — a leg that
/// cannot fit there merges its weight into the rung above, a support under it is no leg's (the
/// 10-29 leg between `X` and `H` is gone). ATR 1,000, 1R 100,000, cap 4,000,000:
///
/// * starter 50,000, X 48,000, H 47,000 (floor 48,500): leg 1 = 49,000 (ATR); leg 2 on the ATR at
///   48,000 = X before, now held at the floor 48,500, 500 under leg 1 — not laid, its weight merged
///   into leg 1: weights 2 · 2, p − H = 3,000 · 2,000, D = 10,000, q = 20 · 20, Σ = 100,000.
/// * starter 50,000, X 49,000, H 48,000 (floor 49,500): leg 1 on the ATR at 49,000 = X before, now
///   49,500, 500 under the starter — no leg; the starter alone (weight 4): q = 50, Σ = 100,000.
///   A support at 48,250 (between X and H) or 49,200 (between X and the floor) lays nothing.
/// * starter 50,000, X 47,000, H 46,000 (floor 47,500), a support at 47,200 — leg 1 before: the
///   legs are the ATR's over the floor, 49,000 · 48,000: weights 2 · 1 · 1, D = 13,000, q = 15 · 7 ·
///   7, Σ = 95,000.
/// * A ladder already over the floor is unchanged (the test above: X 46,000, legs 49,000 · 48,000).
#[test]
fn the_v2_ladder_lays_no_leg_under_x_plus_half_an_atr() {
    let plan = |lines, supports: &[i128]| {
        ladder_on(
            LadderGeometry::V2,
            lines,
            100_000,
            4_000_000,
            supports,
            Some(1_000),
        )
        .expect("V2 plans")
    };
    let merged = plan((50_000, None, 48_000, 47_000), &[]);
    assert_eq!(merged.legs, [tranche(49_000, 20)]);
    assert_eq!(
        merged.starter_qty, 20,
        "leg 2's weight merged into leg 1: 2 · 2"
    );
    assert_eq!(merged.planned_risk, 100_000);
    for supports in [&[][..], &[48_250][..], &[49_200][..]] {
        let alone = plan((50_000, None, 49_000, 48_000), supports);
        assert!(alone.legs.is_empty(), "{supports:?}");
        assert_eq!(alone.starter_qty, 50, "{supports:?}");
        assert_eq!(alone.planned_risk, 100_000, "{supports:?}");
    }
    let moved = plan((50_000, None, 47_000, 46_000), &[47_200]);
    assert_eq!(moved.legs, [tranche(49_000, 7), tranche(48_000, 7)]);
    assert_eq!(moved.leg_sources, [LegSource::Atr, LegSource::Atr]);
    assert_eq!((moved.starter_qty, moved.planned_risk), (15, 95_000));
}

/// FIX-1025 H2: no support at all — V1 lays no leg (ATR alone never invents one); V2 lays both on
/// the ATR: leg1 = 49,800 − 1,000 = 48,800, leg2 = min(49,800 − 2,000, 48,800 − 750) = 47,800.
/// No main → weights 2 · 1 · 1: p − H = 4,300 · 3,300 · 2,300, D = 14,200, S = 196,200, B' =
/// 100,000; q = floor(200,000 / 14,200) = 14 · floor(100,000 / 14,200) = 7 · 7 (non-increasing);
/// Σ qᵢ (pᵢ − H) = 60,200 + 23,100 + 16,100 = 99,400 ≤ 1R.
#[test]
fn the_v2_ladder_without_a_support_lays_its_legs_on_the_atr() {
    let lines = (49_800, None, 46_000, 45_500);
    let v1 = ladder_on(
        LadderGeometry::V1,
        lines,
        100_000,
        4_000_000,
        &[],
        Some(1_000),
    )
    .expect("V1: the starter alone");
    assert!(v1.legs.is_empty());
    let plan = ladder_on(
        LadderGeometry::V2,
        lines,
        100_000,
        4_000_000,
        &[],
        Some(1_000),
    )
    .expect("V2 plans");
    assert_eq!(plan.starter_qty, 14);
    assert_eq!(plan.main, None);
    assert_eq!(plan.legs, [tranche(48_800, 7), tranche(47_800, 7)]);
    assert_eq!(plan.leg_sources, [LegSource::Atr, LegSource::Atr]);
    assert_eq!(plan.planned_risk, 99_400);
    assert_eq!((plan.planned_qty, plan.planned_notional), (28, 1_373_400));
}

/// FIX-1025 H2 / lead 10-25, OVERHAUL-1103 D10: the legs live in `[X + 0.5 ATR, E)` — the ATR
/// fallback is held at that floor, and a leg that then stands nearer than 0.75 ATR to the tranche
/// above is not laid, its weight merging into the rung above. Starter 49,800, no support, ATR
/// 1,000, 1R 100,000, cap 4,000,000. Over the three X below: leg 2 merged into leg 1 twice (once
/// leg 1 lifted to the floor), both legs merged into the starter once.
#[test]
fn the_v2_legs_never_rest_under_the_floor_and_a_leg_that_does_not_fit_merges_upward() {
    // X 48,000, H 47,500 (floor 48,500): leg1 48,800; leg2 = max(min(47,800, 48,050), 48,500) =
    // 48,500 — 300 under leg1, not laid (before: at X 48,000, laid). Weights 2 · 2: p − H =
    // 2,300 · 1,300, D = 7,200; q = 27 · 27; Σ = 62,100 + 35,100 = 97,200.
    let one_merged = ladder_on(
        LadderGeometry::V2,
        (49_800, None, 48_000, 47_500),
        100_000,
        4_000_000,
        &[],
        Some(1_000),
    )
    .expect("one leg");
    assert_eq!(one_merged.starter_qty, 27);
    assert_eq!(one_merged.legs, [tranche(48_800, 27)]);
    assert_eq!(one_merged.planned_risk, 97_200);
    // X 48,500, H 48,000 (floor 49,000): leg1 = max(min(48,800, 49,050), 49,000) = 49,000 — lifted
    // to the floor, 800 under the starter, laid; leg2 held at 49,000 is 0 under it — merged.
    // Weights 2 · 2: p − H = 1,800 · 1,000, D = 5,600; q = 35 · 35; Σ = 63,000 + 35,000 = 98,000.
    let lifted = ladder_on(
        LadderGeometry::V2,
        (49_800, None, 48_500, 48_000),
        100_000,
        4_000_000,
        &[],
        Some(1_000),
    )
    .expect("one leg");
    assert_eq!(lifted.starter_qty, 35);
    assert_eq!(lifted.legs, [tranche(49_000, 35)]);
    assert_eq!(lifted.leg_sources, [LegSource::Atr]);
    assert_eq!(lifted.planned_risk, 98_000);
    assert!(
        lifted
            .legs
            .iter()
            .all(|leg| leg.price.raw() >= px(48_500 + 500).raw())
    );
    // X 49,200, H 48,700 (floor 49,700): leg1 held at 49,700 is 100 under the starter — not laid,
    // and leg2 with it. The starter alone at weight 4 (the whole B'): D = 4 × 1,100 = 4,400, S =
    // 199,200, cap × D / S = 88,353 < 1R → B' = 88,353; q = floor(4 × 88,353 / 4,400) = 80;
    // Σ = 88,000.
    let both_merged = ladder_on(
        LadderGeometry::V2,
        (49_800, None, 49_200, 48_700),
        100_000,
        4_000_000,
        &[],
        Some(1_000),
    )
    .expect("the starter alone");
    assert_eq!(both_merged.starter_qty, 80);
    assert!(both_merged.legs.is_empty());
    assert_eq!(both_merged.sized_budget, 88_353);
    assert_eq!(both_merged.planned_risk, 88_000);
    // A support under the floor is never a leg: 47,000 under X 48,500 is passed over for the ATR.
    let under_x = ladder_on(
        LadderGeometry::V2,
        (49_800, None, 48_500, 48_000),
        100_000,
        4_000_000,
        &[47_000],
        Some(1_000),
    )
    .expect("one leg");
    assert_eq!(under_x.legs, lifted.legs);
}

fn tranche(price: i64, qty: i64) -> PlannedTranche {
    PlannedTranche {
        price: px(price),
        qty,
    }
}

/// Starter 49,800, main 51,500, X 48,000, H 47,500, supports 49,500 and
/// 49,000, ATR 1,000, 1R = 100,000 won, cap 4,000,000.
///
/// legs (`place_ladder` at 49,800): leg1 = max(49,500, 49,800 − 500) = 49,500
/// (structure), leg2 = max(49,000, 49,800 − 1,000) = 49,000 (structure); both
/// above X.
/// Four tranches → weights 3, 2, 2, 2.
/// p − H = 2,300 · 4,000 · 2,000 · 1,500; D = 6,900 + 8,000 + 4,000 + 3,000 =
/// 21,900; S = 149,400 + 103,000 + 99,000 + 98,000 = 449,400.
/// cap × D / S = 87,600,000,000 / 449,400 = 194,926 > 1R → B' = 100,000.
/// q = floor(3 × 100,000 / 21,900) = 13 · floor(200,000 / 21,900) = 9 (× 3).
/// Σ qᵢ (pᵢ − H) = 29,900 + 36,000 + 18,000 + 13,500 = 97,400 ≤ 100,000;
/// Σ qᵢ = 40, Σ qᵢ pᵢ = 647,400 + 463,500 + 445,500 + 441,000 = 1,997,400 →
/// planned average 49,935, (49,935 − 47,500) × 40 = 97,400 — the 1R
/// denominator is the planned average less H.
#[test]
fn every_tranche_is_sized_at_the_planned_average() {
    let plan = ladder(
        49_800,
        Some(51_500),
        48_000,
        47_500,
        100_000,
        4_000_000,
        &[49_500, 49_000],
        Some(1_000),
    )
    .expect("plans");
    assert_eq!(plan.starter_qty, 13);
    assert_eq!(plan.main, Some(tranche(51_500, 9)));
    assert_eq!(plan.legs, [tranche(49_500, 9), tranche(49_000, 9)]);
    assert_eq!(
        plan.leg_sources,
        [LegSource::Structure, LegSource::Structure]
    );
    assert_eq!(plan.sized_budget, 100_000);
    assert_eq!(plan.planned_risk, 97_400);
    assert_eq!((plan.planned_qty, plan.planned_notional), (40, 1_997_400));
    let average = plan.planned_notional / i128::from(plan.planned_qty);
    assert_eq!(average, 49_935);
    assert_eq!((average - 47_500) * 40, plan.planned_risk);
}

/// No support and no ATR → no leg. The starter is never refused and never the
/// whole 1R at once (§4-1, STR-27 ⑥): a third now, two thirds at the trigger.
/// Weights 1, 2: D = 2,300 + 2 × 4,000 = 10,300, S = 49,800 + 103,000 =
/// 152,800, cap × D / S = 269,633 > 1R → B' = 100,000; q = floor(100,000 /
/// 10,300) = 9 · floor(200,000 / 10,300) = 19; risk 20,700 + 76,000 = 96,700.
/// The old answer — one 1R starter of floor(100,000 / 2,300) = 43 shares —
/// put the whole budget in at once.
/// With no main either the starter alone is a third: floor(100,000 / 6,900) =
/// 14 shares, 32,200 at risk.
#[test]
fn no_placeable_leg_is_a_third_now_and_two_thirds_at_the_trigger() {
    let plan = ladder(
        49_800,
        Some(51_500),
        48_000,
        47_500,
        100_000,
        4_000_000,
        &[],
        None,
    )
    .expect("two tranches, not a refusal");
    assert_eq!(plan.starter_qty, 9);
    assert_eq!(plan.main, Some(tranche(51_500, 19)));
    assert!(plan.legs.is_empty());
    assert_eq!(plan.planned_risk, 96_700);
    assert_eq!((plan.planned_qty, plan.planned_notional), (28, 1_426_700));
    let alone = ladder(49_800, None, 48_000, 47_500, 100_000, 4_000_000, &[], None)
        .expect("the starter alone");
    assert_eq!((alone.starter_qty, alone.main), (14, None));
    assert_eq!(alone.planned_risk, 32_200);
}

/// X = 49,200, H = 48,700: leg1 49,500 is above X, leg2 49,000 is not —
/// H < X < every leg. Three tranches → equal weights.
/// p − H = 1,100 · 2,800 · 800; D = 4,700; q = floor(100,000 / 4,700) = 21
/// each; Σ = 21 × 4,700 = 98,700.
#[test]
fn a_leg_at_or_under_x_is_never_placed() {
    let plan = ladder(
        49_800,
        Some(51_500),
        49_200,
        48_700,
        100_000,
        4_000_000,
        &[49_500, 49_000],
        Some(1_000),
    )
    .expect("plans");
    assert_eq!(
        (plan.starter_qty, plan.main, plan.legs.clone()),
        (21, Some(tranche(51_500, 21)), vec![tranche(49_500, 21)])
    );
    assert_eq!(plan.planned_risk, 98_700);
    for leg in &plan.legs {
        assert!(leg.price.raw() > 49_200, "every leg above X");
    }
    // X exactly at a leg's price: that leg is not placed either.
    let at_x = ladder(
        49_800,
        Some(51_500),
        49_000,
        48_500,
        100_000,
        4_000_000,
        &[49_500, 49_000],
        Some(1_000),
    )
    .expect("plans");
    // p − H = 1,300 · 3,000 · 1,000; D = 5,300; q = floor(100,000 / 5,300) = 18.
    assert_eq!(at_x.legs, [tranche(49_500, 18)]);
}

/// Cap 1,000,000: B' = floor(1,000,000 × 21,900 / 449,400) = 48,731;
/// q = floor(146,193 / 21,900) = 6 · floor(97,462 / 21,900) = 4 (× 3);
/// notional 298,800 + 4 × 150,000 = 898,800 ≤ the cap; risk 13,800 + 30,000 =
/// 43,800.
#[test]
fn the_notional_cap_scales_the_whole_plan() {
    let plan = ladder(
        49_800,
        Some(51_500),
        48_000,
        47_500,
        100_000,
        1_000_000,
        &[49_500, 49_000],
        Some(1_000),
    )
    .expect("plans");
    assert_eq!(plan.sized_budget, 48_731);
    assert_eq!(plan.starter_qty, 6);
    assert_eq!(plan.main, Some(tranche(51_500, 4)));
    assert_eq!(plan.legs, [tranche(49_500, 4), tranche(49_000, 4)]);
    assert_eq!(plan.planned_notional, 898_800);
    assert_eq!(plan.planned_risk, 43_800);
}

/// 1R = 10,000: the four-tranche plan gives the legs and the main
/// floor(20,000 / 21,900) = 0 shares, so the legs go; starter and main at
/// 1 : 2 give the starter floor(10,000 / 10,300) = 0, so the main goes too and
/// the starter alone takes its third: floor(10,000 / 6,900) = 1 share, 2,300
/// at risk. A budget under one share of that third is no plan.
#[test]
fn a_budget_too_small_for_the_split_is_a_third_alone_and_none_is_no_plan() {
    let small = ladder(
        49_800,
        Some(51_500),
        48_000,
        47_500,
        10_000,
        4_000_000,
        &[49_500, 49_000],
        Some(1_000),
    )
    .expect("plans");
    assert_eq!(
        (small.starter_qty, small.main, small.legs.len()),
        (1, None, 0)
    );
    assert_eq!(small.planned_risk, 2_300);
    assert_eq!(
        ladder(49_800, None, 48_000, 47_500, 6_000, 4_000_000, &[], None),
        Err(LadderRefusal::NoShares)
    );
}

#[test]
fn the_geometry_must_be_h_under_x_under_the_starter() {
    for (starter, main, x, h) in [
        (49_800, Some(51_500), 48_000, 48_000),
        (49_800, Some(51_500), 49_800, 47_500),
        (49_800, Some(49_800), 48_000, 47_500),
        (49_800, None, 48_000, 0),
    ] {
        assert_eq!(
            ladder(starter, main, x, h, 100_000, 4_000_000, &[], None),
            Err(LadderRefusal::Geometry),
            "{starter} {main:?} {x} {h}"
        );
    }
}

// ------------------------------------------------ STR-31: the setup factory

/// `source` without its one line that starts with `prefix`.
fn without_line(source: &str, prefix: &str) -> String {
    let kept: Vec<&str> = source
        .lines()
        .filter(|line| !line.starts_with(prefix))
        .collect();
    assert_eq!(
        kept.len() + 1,
        source.lines().count(),
        "one line starts with {prefix}"
    );
    kept.join("\n") + "\n"
}

/// The setup scenario factory states the §4-1 model as V2 does
/// (`plan/impl/STR-31-setups.md` §3), so the model's unit takes either —
/// exactly one — and a package outside the model takes neither. The
/// discovery rule is dropped here so that only the unit judges; which factory
/// a discovery rule takes is `golden_setup_rules.rs`'.
#[test]
fn x_model_unit_accepts_setup_factory() {
    assert!(ScenarioFactory::SetupV1.is_invalidation_model());
    assert!(ScenarioFactory::SwingV2.is_invalidation_model());
    let ruleless = |source: &str| without_line(source, "policy_ref = \"D1_BREAKOUT_DETECTORS_V1\"");
    let to_setup = |source: &str, from: &str| {
        let swapped = source.replacen(from, "\"SETUP_SCENARIO_FACTORY_V1\"", 1);
        assert_ne!(swapped, source, "{from}");
        swapped
    };
    let axis_of = |source: &str| match refusal(source) {
        CompileError::PolicyIncompatible { axis, .. } => axis,
        other => panic!("expected POLICY_INCOMPATIBLE, got {other:?}"),
    };
    // SWING_PM_V4 (1.4.0) and SWING_PM_V3 (1.3.0) take the setup factory, as
    // they take V2.
    for (source, version) in [(S04_1_4_0.as_str(), "1.4.0"), (S04_1_3_0.as_str(), "1.3.0")] {
        let without_rule = ruleless(source);
        let setup = compiled(&to_setup(&without_rule, "\"SWING_SCENARIO_FACTORY_V2\""));
        assert_eq!(
            ScenarioFactory::of(&setup.frozen.ir),
            Ok(ScenarioFactory::SetupV1),
            "{version}"
        );
        assert_eq!(
            ScenarioFactory::of(&compiled(&without_rule).frozen.ir),
            Ok(ScenarioFactory::SwingV2),
            "{version}"
        );
    }
    // A SWING_PM_V2 package (1.2.0) takes neither.
    assert_eq!(
        axis_of(&to_setup(
            &ruleless(S04_1_2_0.as_str()),
            "\"SWING_SCENARIO_FACTORY_V1\""
        )),
        "scenario.policy_refs"
    );
    // Exactly one: V2 and the setup factory together are refused.
    let v4 = ruleless(S04_1_4_0.as_str());
    let both = v4.replacen(
        "[\"SWING_SCENARIO_FACTORY_V2\"]",
        "[\"SWING_SCENARIO_FACTORY_V2\", \"SETUP_SCENARIO_FACTORY_V1\"]",
        1,
    );
    assert_ne!(both, v4);
    assert_eq!(axis_of(&both), "scenario.policy_refs");
    // The rest of the unit still holds beside the setup factory.
    let starter = to_setup(&v4, "\"SWING_SCENARIO_FACTORY_V2\"").replacen(
        "\"SWING_INVALIDATION_LADDER_V1\"",
        "\"SWING_STARTER_LADDER_V1\"",
        1,
    );
    assert_eq!(axis_of(&starter), "capital_policy.tranche_policy_ref");
}

// ------------------------------------------------- STR-31: the setup ladder

fn usd(raw: i64) -> Fixed {
    Fixed::new(raw, 4).expect("scale 4")
}

fn setup_ladder(
    entry: i64,
    x: i64,
    h: i64,
    budget: i128,
    cap: i128,
    order_cap: Option<i128>,
) -> Result<SetupLadder, LadderRefusal> {
    plan_setup_ladder(&SetupLadderInput {
        market: MarketId::Kr,
        entry: px(entry),
        invalidation: px(x),
        hard_stop: px(h),
        budget_1r: budget,
        notional_cap: cap,
        order_cap,
        v2_atr: None,
    })
}

/// 2026-10-29 (the lead's 07:1x order): on the V2 ladder pin (`v2_atr`) a setup ladder places its
/// legs as V2 does — the next support at least 0.75 ATR under the tranche above, else the ATR
/// level (E less 1 and 2 ATR, held 0.75 ATR under the tranche above), never under X + 0.5 ATR.
/// E 50,000, X 46,000, H 45,500; the setup geometry (no ATR) is 50,000 · 48,000 · 47,000.
///
/// ```text
/// ATR 1,000   gap 750, floor 46,500     49,000 · 48,000
/// ATR 1,500   gap 1,125, floor 46,750   48,500 · 47,000
/// ATR 3,000   gap 2,250, floor 47,500   47,000 lifted to the floor 47,500 (OVERHAUL-1103 D10: X +
///                                       0.5 ATR); the next level 44,000 held at 47,500 is 0 under
///                                       it — not laid
/// supports 49,600 · 48,800 at ATR 1,000: 49,600 is 400 under E (skipped), 48,800 is the first leg;
///             none 750 under it → the ATR level min(48,000, 48,050) = 48,000
/// ```
#[test]
fn a_v2_setup_ladder_places_its_legs_three_quarters_of_an_atr_apart() {
    let input = |v2_atr: Option<i128>| SetupLadderInput {
        market: MarketId::Kr,
        entry: px(50_000),
        invalidation: px(46_000),
        hard_stop: px(45_500),
        budget_1r: 100_000,
        notional_cap: 4_000_000,
        order_cap: None,
        v2_atr,
    };
    let prices = |ladder: SetupLadder| -> Vec<i64> {
        ladder
            .tranches
            .iter()
            .map(|tranche| tranche.price.raw())
            .collect()
    };
    let plain = |v2_atr| prices(plan_setup_ladder(&input(v2_atr)).expect("a ladder"));
    assert_eq!(plain(None), [50_000, 48_000, 47_000]);
    assert_eq!(plain(Some(1_000)), [50_000, 49_000, 48_000]);
    assert_eq!(plain(Some(1_500)), [50_000, 48_500, 47_000]);
    assert_eq!(plain(Some(3_000)), [50_000, 47_500]);
    let on_supports =
        plan_setup_ladder_on(&input(Some(1_000)), &[px(49_600), px(48_800)]).expect("a ladder");
    assert_eq!(prices(on_supports), [50_000, 48_800, 48_000]);
}

/// E 50,000, X 46,000, H 45,500, 1R 100,000 won, cap 4,000,000
/// (`plan/impl/STR-31-setups.md` §4).
///
/// Legs: 50,000 · ⌊96,000 / 2⌋ = 48,000 · ⌊(50,000 + 3 × 46,000) / 4⌋ =
/// 47,000, on the 50-won tick and above X. p − H = 4,500 · 2,500 · 1,500:
/// D = 8,500, S = 145,000; cap × D / S = 234,482 > 1R → B' = 100,000;
/// q = ⌊100,000 / 8,500⌋ = 11 in every tranche. Σ q (p − H) = 93,500 ≤ 1R;
/// Σ q = 33, Σ q p = 1,595,000 — planned average 48,333.3, and
/// (average − H) × 33 = 93,500: the 1R denominator is the planned average
/// less H. The deepest tranche is no larger than the first (equal shares, not
/// 30/30/40).
#[test]
fn the_setup_ladder_is_three_equal_tranches_between_e_and_x() {
    let plan = setup_ladder(50_000, 46_000, 45_500, 100_000, 4_000_000, None).expect("plans");
    assert_eq!(
        plan.tranches,
        [
            tranche(50_000, 11),
            tranche(48_000, 11),
            tranche(47_000, 11)
        ]
    );
    assert_eq!(plan.sized_budget, 100_000);
    assert_eq!(plan.planned_risk, 93_500);
    assert_eq!((plan.planned_qty, plan.planned_notional), (33, 1_595_000));
    let at_h: i128 = plan
        .tranches
        .iter()
        .map(|tranche| i128::from(tranche.qty) * (i128::from(tranche.price.raw()) - 45_500))
        .sum();
    assert_eq!(
        at_h, plan.planned_risk,
        "every tranche filled and stopped at H"
    );
    // The legs are a function of the frozen (E, X) alone.
    assert_eq!(
        setup_ladder_prices(MarketId::Kr, px(50_000), px(46_000)),
        Ok(vec![px(50_000), px(48_000), px(47_000)])
    );
}

/// Each leg goes down onto its own band's tick and is placed only strictly
/// between X and the price above it.
#[test]
fn setup_ladder_legs_go_down_onto_the_tick_and_stay_above_x() {
    let prices = |entry: i64, x: i64| setup_ladder_prices(MarketId::Kr, px(entry), px(x));
    // E 50,100 (100-won band), X 47,850: ⌊97,950 / 2⌋ = 48,975 → 48,950;
    // ⌊(50,100 + 143,550) / 4⌋ = 48,412 → 48,400 (50-won band).
    assert_eq!(
        prices(50_100, 47_850),
        Ok(vec![px(50_100), px(48_950), px(48_400)])
    );
    // X 49,800: 49,900 and ⌊199,400 / 4⌋ = 49,850.
    assert_eq!(
        prices(50_000, 49_800),
        Ok(vec![px(50_000), px(49_900), px(49_850)])
    );
    // X 49,900: 49,950; ⌊199,700 / 4⌋ = 49,925 → 49,900 = X is not placed.
    assert_eq!(prices(50_000, 49_900), Ok(vec![px(50_000), px(49_950)]));
    // X 49,950: 49,975 → 49,950 and 49,962 → 49,950 both sit on X — one
    // tranche at E.
    assert_eq!(prices(50_000, 49_950), Ok(vec![px(50_000)]));
    // US, the cent grid: E $150.04, X $146.00 → $148.02 and
    // ⌊($150.04 + 3 × $146.00) / 4⌋ = $147.01.
    assert_eq!(
        setup_ladder_prices(MarketId::Us, usd(1_500_400), usd(1_460_000)),
        Ok(vec![usd(1_500_400), usd(1_480_200), usd(1_470_100)])
    );
}

/// The notional cap scales the whole plan; one order's cap binds at E, the
/// dearest tranche, and so every tranche alike.
#[test]
fn setup_ladder_caps_scale_every_tranche_alike() {
    // Cap 1,000,000: B' = ⌊1,000,000 × 8,500 / 145,000⌋ = 58,620;
    // q = ⌊58,620 / 8,500⌋ = 6; notional 870,000, risk 51,000.
    let capped = setup_ladder(50_000, 46_000, 45_500, 100_000, 1_000_000, None).expect("plans");
    assert_eq!(capped.sized_budget, 58_620);
    assert_eq!(
        capped.tranches,
        [tranche(50_000, 6), tranche(48_000, 6), tranche(47_000, 6)]
    );
    assert_eq!(
        (capped.planned_notional, capped.planned_risk),
        (870_000, 51_000)
    );
    // 1 % of ADV = 300,000 per order: ⌊300,000 / 50,000⌋ = 6 in every tranche.
    let per_order =
        setup_ladder(50_000, 46_000, 45_500, 100_000, 4_000_000, Some(300_000)).expect("plans");
    assert_eq!(
        per_order.tranches,
        [tranche(50_000, 6), tranche(48_000, 6), tranche(47_000, 6)]
    );
}

/// A budget too small for every tranche drops the deepest first; not one
/// share at E is no plan.
#[test]
fn setup_ladder_small_budgets_drop_the_deepest_leg_first() {
    // 1R 8,000: three tranches need 8,500 a share; two (4,500 + 2,500 =
    // 7,000) take one each.
    let two = setup_ladder(50_000, 46_000, 45_500, 8_000, 4_000_000, None).expect("plans");
    assert_eq!(two.tranches, [tranche(50_000, 1), tranche(48_000, 1)]);
    assert_eq!(two.planned_risk, 7_000);
    // 1R 4,600: one share at E (4,500).
    let one = setup_ladder(50_000, 46_000, 45_500, 4_600, 4_000_000, None).expect("plans");
    assert_eq!(one.tranches, [tranche(50_000, 1)]);
    assert_eq!(one.planned_risk, 4_500);
    // 1R 4,000: not one share at E.
    assert_eq!(
        setup_ladder(50_000, 46_000, 45_500, 4_000, 4_000_000, None),
        Err(LadderRefusal::NoShares)
    );
}

#[test]
fn setup_ladder_geometry_is_h_under_x_under_e_on_the_tick() {
    for (entry, x, h) in [
        (50_000, 46_000, 46_000),
        (50_000, 50_000, 45_500),
        (50_000, 51_000, 45_500),
        (50_000, 46_000, 0),
    ] {
        assert_eq!(
            setup_ladder(entry, x, h, 100_000, 4_000_000, None),
            Err(LadderRefusal::Geometry),
            "{entry} {x} {h}"
        );
    }
    assert_eq!(
        setup_ladder(50_000, 46_000, 45_500, 0, 4_000_000, None),
        Err(LadderRefusal::Geometry)
    );
    // E off the 100-won tick of 50,000–200,000.
    assert_eq!(
        setup_ladder(50_050, 46_000, 45_500, 100_000, 4_000_000, None),
        Err(LadderRefusal::Tick)
    );
    // Prices of two scales.
    assert_eq!(
        plan_setup_ladder(&SetupLadderInput {
            market: MarketId::Kr,
            entry: px(50_000),
            invalidation: Fixed::new(460_000, 1).expect("scale 1"),
            hard_stop: px(45_500),
            budget_1r: 100_000,
            notional_cap: 4_000_000,
            order_cap: None,
            v2_atr: None,
        }),
        Err(LadderRefusal::Geometry)
    );
}

/// The ladder pairs are C4 and D2 (the pullback rule's), D3 (the value
/// rule's) and FLOW-1018's C7, C8, D4 (the structure pullback rule's), all on T4
/// (`plan/impl/STR-31-setups.md` §4, `plan/impl/FLOW-1018.md` §1-2).
#[test]
fn the_setup_ladder_pairs_are_c4_d2_d3_on_t4() {
    assert_eq!(
        SETUP_LADDER_PAIRS,
        [
            ("C4_SUPPORT_ZONE", Timing::LimitAtLine),
            ("D2_CONFLUENCE_ZONE", Timing::LimitAtLine),
            ("D3_DOWNTREND_SUPPORT_LADDER", Timing::LimitAtLine),
            ("C7_FIB_618_RETRACE", Timing::LimitAtLine),
            ("C8_FVG_FILL", Timing::LimitAtLine),
            ("D4_TRENDLINE_SUPPORT", Timing::LimitAtLine),
        ]
    );
    let pullback = DiscoveryRule::D1SetupsPullbackV1.pairs();
    let value = DiscoveryRule::D1SetupsValueV1.pairs();
    assert!(pullback.contains(&SETUP_LADDER_PAIRS[0]));
    assert!(pullback.contains(&SETUP_LADDER_PAIRS[1]));
    assert!(value.contains(&SETUP_LADDER_PAIRS[2]));
    let structure = DiscoveryRule::D1SetupsStructurePullbackV1.pairs();
    assert_eq!(structure, &SETUP_LADDER_PAIRS[3..]);
}
