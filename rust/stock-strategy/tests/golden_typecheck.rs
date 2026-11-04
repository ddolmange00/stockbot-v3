//! Golden tests for stage 5 (Type Check) and stage 8 (Normalize Units).
//!
//! The fixtures are built against the *real* feature registry
//! (`stock_data::feature_registry::builtin_registry`), not a hand-written table,
//! so a change to a feature's kind, unit, timeframe or warmup breaks these tests
//! instead of drifting past them.

use std::collections::{BTreeMap, BTreeSet};

use stock_data::error::KernelError;
use stock_data::feature_registry::{FeatureId, FeatureRegistry, FeatureSpec, SemVer, Unit};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::capital::CapitalPolicy;
use stock_domain::data_role::{DataAuthority, DataTrigger};
use stock_domain::discovery::DiscoveryAxis;
use stock_domain::error::DomainError;
use stock_domain::feature::FeatureValueKind;
use stock_domain::scenario::{Horizon, InvalidationKind};
use stock_strategy::error::{CompileError, Stage};
use stock_strategy::ir::{
    FamilyGate, FeatureRequirement, InvalidationGuard, NormalizedCoordinates,
    NormalizedDataContract, NormalizedDiscovery, NormalizedEntry, NormalizedScenario,
    NormalizedStrategyIr, NormalizedUnknownPolicy, OpenSection, RawIdentity, RawInvalidation,
    RawPackage, ResolvedPackage,
};
use stock_strategy::parse::parse;
use stock_strategy::registry::policy::{PolicyKind, PolicyRef, PolicySpec, Tier};
use stock_strategy::schema::schema_validate;
use stock_strategy::typecheck::type_check;
use stock_strategy::units::normalize_units;

// ----------------------------------------------------------------- fixtures

/// Minimal package that satisfies the closed sections. Every type-check case is
/// this document with one field replaced, so a diagnostic is attributable to the
/// edit and not to fixture drift.
const PACKAGE: &str = r#"
[identity]
strategy_id = "S04_SWING_BREAKOUT"
version = "1.0.0"

[[data_contract.required]]
capability = "OHLCV.D1"
timeframe = "D1"
warmup_bars = 200
max_staleness_ms = 86400000
authority = "REQUIRED"
trigger = "SCHEDULED"

[[data_contract.required]]
capability = "FEATURE.atr_14"
timeframe = "D1"
warmup_bars = 20
max_staleness_ms = 86400000
authority = "REQUIRED"
trigger = "SCHEDULED"

[data_contract.unknown_policy]
on_required_missing = "HOLD_NEW_ENTRY"

[discovery]
discovery_axis = "STRUCTURAL"
primary_tf = "D1"

[scenario]
horizon = "DAYS"
policy_version = "1.0.0"

[scenario.coordinates]
entry = "trigger_level"
stop = "base_low"
target = "r_multiple_ladder"
wait_label = "await_break_accept"
expiry = "queue_ttl_5_trading_days"

[[scenario.invalidation]]
kind = "PRICE_STOP"
spec = "structure_break_intraday"

[entry]
can_arm = "level_respect"
can_trigger = "break_of(resistance)"

[capital_policy]
kind = "RISK_BASED"
risk_budget_policy_ref = "NAV_RISK_0P5PCT_V1"
tranche_policy_ref = "SWING_3_TRANCHE_V1"
loss_definition_ref = "STRUCTURAL_INVALIDATION_V1"

[position_policy]
version = "1.0.0"
policy_ref = "SWING_PM_V1"

[exit_policy]
version = "1.0.0"
policy_ref = "STRUCTURE_FIRST_V1"

[execution_requirements]
version = "1.0.0"
order_types = ["MARKET_AFTER_CONFIRM"]

[validation_contract]
version = "1.0.0"
metric = "NET_R"
"#;

fn raw(source: &str) -> RawPackage {
    toml::from_str(source).expect("fixture must deserialize")
}

fn version() -> SemVer {
    SemVer::parse("1.0.0").expect("1.0.0 is a semver")
}

fn feature_id(id: &str) -> FeatureId {
    FeatureId::new(id).expect("fixture feature id")
}

fn requirement(
    id: &str,
    kind: FeatureValueKind,
    unit: Unit,
    timeframe: Timeframe,
    available_bars: u32,
) -> FeatureRequirement {
    FeatureRequirement {
        id: feature_id(id),
        version: version(),
        kind,
        unit,
        timeframe,
        available_bars,
    }
}

/// `atr_14` exactly as `builtin_registry` declares it: `STAT` / `ratio` / `D1`.
fn atr_14(available_bars: u32) -> FeatureRequirement {
    requirement(
        "atr_14",
        FeatureValueKind::Stat,
        Unit::Ratio,
        Timeframe::D1,
        available_bars,
    )
}

fn policy(id: &str, features: Vec<FeatureRequirement>) -> PolicySpec {
    PolicySpec {
        reference: PolicyRef::new(id, "1.0.0", PolicyKind::Position),
        dependencies: Vec::new(),
        defaults: toml::Table::new(),
        required_capabilities: Vec::new(),
        features,
        tier: Tier::A,
        grammar: None,
    }
}

fn resolved(source: &str, policies: Vec<(&str, PolicySpec)>) -> ResolvedPackage {
    ResolvedPackage {
        raw: raw(source),
        policies: policies
            .into_iter()
            .map(|(field, spec)| (field.to_owned(), spec))
            .collect(),
    }
}

fn registry() -> FeatureRegistry {
    stock_data::feature_registry::builtin_registry().expect("builtin registry must build")
}

// -------------------------------------------------------------- stage 5

#[test]
fn happy_path_binds_every_reference_once_and_in_registry_order() {
    let package = resolved(
        PACKAGE,
        vec![(
            "position_policy.policy_ref",
            policy(
                "SWING_PM_V1",
                vec![
                    requirement(
                        "sma_20",
                        FeatureValueKind::Stat,
                        Unit::Ratio,
                        Timeframe::D1,
                        400,
                    ),
                    // Same feature the data contract already names, at a deeper
                    // claim: the binding must keep the smaller availability.
                    atr_14(999),
                ],
            ),
        )],
    );
    let bound = type_check(&package, &registry()).expect("fixture must type check");

    assert_eq!(bound.len(), 2);
    assert_eq!(bound[0].id.as_str(), "atr_14");
    assert_eq!(bound[1].id.as_str(), "sma_20");
    // `FEATURE.atr_14` declares 20 bars; the policy claimed 999.
    assert_eq!(bound[0].available_bars, 20);
    assert_eq!(bound[0].kind, FeatureValueKind::Stat);
    assert_eq!(bound[0].unit, Unit::Ratio);
    assert_eq!(bound[0].timeframe, Timeframe::D1);
    // `sma_20` is capped by the D1 pool (200), not by the policy's 400.
    assert_eq!(bound[1].available_bars, 200);
}

#[test]
fn binding_order_is_independent_of_declaration_order() {
    let forward = vec![
        requirement(
            "sma_20",
            FeatureValueKind::Stat,
            Unit::Ratio,
            Timeframe::D1,
            400,
        ),
        requirement(
            "rsi_14",
            FeatureValueKind::Stat,
            Unit::Ratio,
            Timeframe::D1,
            400,
        ),
    ];
    let mut backward = forward.clone();
    backward.reverse();

    let one = type_check(
        &resolved(PACKAGE, vec![("a", policy("A_V1", forward.clone()))]),
        &registry(),
    )
    .expect("forward order must type check");
    // Two policies instead of one, declared the other way round.
    let other = type_check(
        &resolved(
            PACKAGE,
            vec![
                ("z", policy("Z_V1", vec![backward[0].clone()])),
                ("a", policy("A_V1", vec![backward[1].clone()])),
            ],
        ),
        &registry(),
    )
    .expect("reversed order must type check");

    assert_eq!(one, other);
}

#[test]
fn unknown_feature_is_reported_from_both_reference_sites() {
    let from_policy = type_check(
        &resolved(
            PACKAGE,
            vec![(
                "position_policy.policy_ref",
                policy(
                    "SWING_PM_V1",
                    vec![requirement(
                        "atr_99",
                        FeatureValueKind::Stat,
                        Unit::Ratio,
                        Timeframe::D1,
                        400,
                    )],
                ),
            )],
        ),
        &registry(),
    )
    .expect_err("atr_99 is not registered");
    assert_eq!(
        from_policy,
        CompileError::UnknownFeature {
            id: "atr_99".to_owned(),
            version: "1.0.0".to_owned(),
        }
    );
    assert_eq!(from_policy.stage(), Stage::TypeCheck);

    let from_contract = type_check(
        &resolved(
            &PACKAGE.replace("FEATURE.atr_14", "FEATURE.atr_99"),
            Vec::new(),
        ),
        &registry(),
    )
    .expect_err("FEATURE.atr_99 is not registered");
    // The capability id has no version to report, so the diagnostic says so
    // rather than inventing one.
    assert_eq!(
        from_contract,
        CompileError::UnknownFeature {
            id: "atr_99".to_owned(),
            version: "*".to_owned(),
        }
    );
}

#[test]
fn kind_mismatch_names_the_declared_kind_and_the_registered_one() {
    let error = type_check(
        &resolved(
            PACKAGE,
            vec![(
                "position_policy.policy_ref",
                policy(
                    "SWING_PM_V1",
                    vec![requirement(
                        "atr_14",
                        FeatureValueKind::Price,
                        Unit::Price,
                        Timeframe::D1,
                        400,
                    )],
                ),
            )],
        ),
        &registry(),
    )
    .expect_err("atr_14 is a STAT, not a PRICE");
    assert_eq!(
        error,
        CompileError::FeatureKindMismatch {
            feature: "atr_14@1.0.0".to_owned(),
            expected: "PRICE".to_owned(),
            actual: "STAT".to_owned(),
        }
    );
    assert_eq!(error.stage(), Stage::TypeCheck);
}

#[test]
fn warmup_below_min_observations_is_unsatisfiable() {
    let error = type_check(
        &resolved(
            // The `FEATURE.atr_14` entry keeps its own 20-bar claim in the
            // fixture; 10 is below the registered `min_observations` of 15.
            &PACKAGE.replace("warmup_bars = 20", "warmup_bars = 10"),
            Vec::new(),
        ),
        &registry(),
    )
    .expect_err("10 bars cannot warm a 15-bar feature");
    assert_eq!(
        error,
        CompileError::WarmupUnsatisfiable {
            feature: "atr_14@1.0.0".to_owned(),
            needed: 15,
            available: 10,
        }
    );
    assert_eq!(error.stage(), Stage::TypeCheck);
}

#[test]
fn warmup_counts_only_required_capabilities() {
    // No required capability provides D1 bars any more, so the pool a policy
    // feature draws on is empty: an optional stream may be absent at runtime and
    // secures nothing.
    let source = PACKAGE
        .replace(
            "capability = \"OHLCV.D1\"\ntimeframe = \"D1\"",
            "capability = \"OHLCV.H1\"\ntimeframe = \"H1\"",
        )
        .replace(
            "[[data_contract.required]]\ncapability = \"FEATURE.atr_14\"",
            "[[data_contract.optional]]\ncapability = \"FEATURE.atr_14\"",
        );
    let error = type_check(
        &resolved(
            &source,
            vec![(
                "position_policy.policy_ref",
                policy(
                    "SWING_PM_V1",
                    vec![requirement(
                        "sma_20",
                        FeatureValueKind::Stat,
                        Unit::Ratio,
                        Timeframe::D1,
                        400,
                    )],
                ),
            )],
        ),
        &registry(),
    )
    .expect_err("an optional stream secures no warmup");
    assert_eq!(
        error,
        CompileError::WarmupUnsatisfiable {
            feature: "sma_20@1.0.0".to_owned(),
            needed: 20,
            available: 0,
        }
    );
}

#[test]
fn timeframe_and_unit_disagreements_have_their_own_type_check_diagnostics() {
    let timeframe = type_check(
        &resolved(
            PACKAGE,
            vec![(
                "position_policy.policy_ref",
                policy(
                    "SWING_PM_V1",
                    vec![requirement(
                        "atr_14",
                        FeatureValueKind::Stat,
                        Unit::Ratio,
                        Timeframe::H1,
                        400,
                    )],
                ),
            )],
        ),
        &registry(),
    )
    .expect_err("atr_14 is computed on D1");
    assert_eq!(
        timeframe,
        CompileError::FeatureTimeframeMismatch {
            feature: "atr_14@1.0.0".to_owned(),
            expected: "D1".to_owned(),
            actual: "H1".to_owned(),
        }
    );
    assert_eq!(timeframe.stage(), Stage::TypeCheck);

    let unit = type_check(
        &resolved(
            PACKAGE,
            vec![(
                "position_policy.policy_ref",
                policy(
                    "SWING_PM_V1",
                    vec![requirement(
                        "atr_14",
                        FeatureValueKind::Stat,
                        Unit::Percent,
                        Timeframe::D1,
                        400,
                    )],
                ),
            )],
        ),
        &registry(),
    )
    .expect_err("atr_14 is a ratio, not a percent");
    assert_eq!(
        unit,
        CompileError::FeatureUnitMismatch {
            feature: "atr_14@1.0.0".to_owned(),
            expected: "ratio".to_owned(),
            actual: "percent".to_owned(),
        }
    );
    assert_eq!(unit.stage(), Stage::TypeCheck);
}

#[test]
fn version_less_capability_refuses_to_guess_between_two_registered_versions() {
    let mut features = registry();
    let mut second = features
        .get(&feature_id("atr_14"), version())
        .expect("atr_14 is registered")
        .clone();
    second.version = SemVer::parse("2.0.0").expect("2.0.0 is a semver");
    features.register(second).expect("a new version registers");

    let error = type_check(&resolved(PACKAGE, Vec::new()), &features)
        .expect_err("FEATURE.atr_14 cannot pin one of two versions");
    match &error {
        CompileError::Kernel(KernelError::InvalidParameter { name, reason }) => {
            assert_eq!(*name, "capability");
            assert!(
                reason.contains("1.0.0") && reason.contains("2.0.0"),
                "{reason}"
            );
        }
        other => panic!("unexpected diagnostic: {other:?}"),
    }
    assert_eq!(error.stage(), Stage::TypeCheck);
}

#[test]
fn malformed_feature_capability_id_is_refused() {
    let error = type_check(
        &resolved(
            &PACKAGE.replace("FEATURE.atr_14", "FEATURE.ATR_14"),
            Vec::new(),
        ),
        &registry(),
    )
    .expect_err("a feature id is lower snake case");
    match &error {
        CompileError::Kernel(KernelError::InvalidParameter { name, .. }) => {
            assert_eq!(*name, "feature_id");
        }
        other => panic!("unexpected diagnostic: {other:?}"),
    }
    assert_eq!(error.stage(), Stage::TypeCheck);
}

// -------------------------------------------------------------- stage 8

fn open(version: &str, body: Vec<(&str, toml::Value)>) -> OpenSection {
    OpenSection {
        version: version.to_owned(),
        body: body
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect(),
    }
}

fn fixed(raw: i64, scale: i64) -> toml::Value {
    let mut table = toml::Table::new();
    table.insert("raw".to_owned(), toml::Value::Integer(raw));
    table.insert("scale".to_owned(), toml::Value::Integer(scale));
    toml::Value::Table(table)
}

/// An IR with no unit-bearing value; each test adds exactly what it exercises.
fn bare_ir() -> NormalizedStrategyIr {
    NormalizedStrategyIr {
        identity: RawIdentity {
            strategy_id: "S04_SWING_BREAKOUT".to_owned(),
            version: "1.0.0".to_owned(),
        },
        data_contract: NormalizedDataContract {
            required: Vec::new(),
            optional: Vec::new(),
            forbidden: Vec::new(),
            unknown_policy: NormalizedUnknownPolicy {
                on_required_missing: "HOLD_NEW_ENTRY".to_owned(),
                on_optional_missing: "DEGRADE_GRADE".to_owned(),
            },
        },
        discovery: NormalizedDiscovery {
            discovery_axis: DiscoveryAxis::Structural,
            primary_tf: Timeframe::D1,
            context_tf: Vec::new(),
            trigger_tf: Vec::new(),
            policy_ref: None,
        },
        scenario: NormalizedScenario {
            horizon: Horizon::Days,
            coordinates: NormalizedCoordinates {
                entry: "trigger_level".to_owned(),
                stop: Some("base_low".to_owned()),
                target: None,
                wait_label: "await_break_accept".to_owned(),
                expiry: "queue_ttl_5_trading_days".to_owned(),
            },
            entry_opportunities: Vec::new(),
            invalidation: vec![RawInvalidation {
                kind: InvalidationKind::PriceStop,
                spec: "structure_break_intraday".to_owned(),
                markets: None,
                markets_setups: None,
            }],
            policy_refs: Vec::new(),
            policy_version: "1.0.0".to_owned(),
            score_policy: None,
        },
        entry: NormalizedEntry {
            can_arm: "level_respect".to_owned(),
            can_trigger: "break_of(resistance)".to_owned(),
            invalidate: InvalidationGuard::Absent,
            trigger_tf: Timeframe::M15,
            eligible_families: FamilyGate::NotDeclared,
            price_tf: None,
            confirm_tf: None,
            t4_hold: None,
            t4_hold_zone_atr_ppm: None,
            accel: None,
            stock_grades: None,
            d3_filter_markets: None,
        },
        capital_policy: CapitalPolicy::risk_based(
            "NAV_RISK_0P5PCT_V1",
            "SWING_3_TRANCHE_V1",
            "STRUCTURAL_INVALIDATION_V1",
        )
        .expect("fixture capital policy"),
        position_policy: open("1.0.0", Vec::new()),
        exit_policy: open("1.0.0", Vec::new()),
        execution_requirements: open("1.0.0", Vec::new()),
        validation_contract: open("1.0.0", Vec::new()),
        policy_refs: BTreeMap::new(),
        features: Vec::new(),
        canonical_source: String::new(),
        source_hash: "0".repeat(64),
    }
}

fn value(ir: &NormalizedStrategyIr, key: &str) -> toml::Value {
    ir.position_policy
        .body
        .get(key)
        .unwrap_or_else(|| panic!("{key} must survive normalization"))
        .clone()
}

#[test]
fn basis_points_unify_to_integers() {
    let mut ir = bare_ir();
    ir.position_policy = open(
        "1.0.0",
        vec![
            // An integral float is a spelling, not a different unit.
            ("ladder_step_bps", toml::Value::Float(250.0)),
            // A fixed-point basis point rescales to scale 0.
            ("entry_offset_bps", fixed(25_000, 2)),
            ("already_integer_bps", toml::Value::Integer(75)),
        ],
    );
    let ir = normalize_units(ir).expect("bps normalization");
    assert_eq!(value(&ir, "ladder_step_bps"), toml::Value::Integer(250));
    assert_eq!(value(&ir, "entry_offset_bps"), toml::Value::Integer(250));
    assert_eq!(value(&ir, "already_integer_bps"), toml::Value::Integer(75));
}

#[test]
fn fractional_basis_points_are_a_percent_value_in_a_bps_field() {
    let mut ir = bare_ir();
    ir.position_policy = open("1.0.0", vec![("cap_bps", toml::Value::Float(250.5))]);
    let error = normalize_units(ir).expect_err("250.5 bps is not an integer");
    assert_eq!(
        error,
        CompileError::UnitMismatch {
            field: "position_policy.cap_bps".to_owned(),
            from: "percent".to_owned(),
            to: "bps".to_owned(),
        }
    );
    assert_eq!(error.stage(), Stage::NormalizeUnits);
}

#[test]
fn lossy_rescale_is_surfaced_unchanged() {
    let mut ir = bare_ir();
    // 250.5 bps written as a fixed-point pair: moving it to integer basis points
    // would drop a digit, which `semantic_abi.v1.json:384` calls an error.
    ir.position_policy = open("1.0.0", vec![("cap_bps", fixed(2_505, 1))]);
    let error = normalize_units(ir).expect_err("a fractional bps cannot be an integer");
    // The domain reason is carried verbatim inside the stage-8 variant, so the
    // refusal keeps both its cause and its owning stage.
    assert_eq!(
        error,
        CompileError::RescaleFailed {
            field: "position_policy.cap_bps".to_owned(),
            reason: DomainError::LossyRescale,
        }
    );
    assert_eq!(error.stage(), Stage::NormalizeUnits);
}

#[test]
fn dimensionless_values_unify_to_floats() {
    let mut ir = bare_ir();
    ir.position_policy = open(
        "1.0.0",
        vec![
            ("tp1_r", toml::Value::Integer(1)),
            ("chase_cap_pct", toml::Value::Float(3.0)),
            ("chandelier_atr", toml::Value::Integer(3)),
            ("size_ratio", toml::Value::Float(0.25)),
        ],
    );
    let ir = normalize_units(ir).expect("dimensionless normalization");
    assert_eq!(value(&ir, "tp1_r"), toml::Value::Float(1.0));
    assert_eq!(value(&ir, "chase_cap_pct"), toml::Value::Float(3.0));
    assert_eq!(value(&ir, "chandelier_atr"), toml::Value::Float(3.0));
    assert_eq!(value(&ir, "size_ratio"), toml::Value::Float(0.25));
}

#[test]
fn price_class_unifies_on_one_scale_across_sections() {
    let mut ir = bare_ir();
    ir.position_policy = open("1.0.0", vec![("entry_price", fixed(1_234, 1))]);
    ir.exit_policy = open("1.0.0", vec![("stop_price", fixed(12_345, 2))]);
    // A different class keeps its own canonical scale.
    ir.execution_requirements = open("1.0.0", vec![("min_qty", fixed(1, 0))]);
    let ir = normalize_units(ir).expect("scale unification");
    assert_eq!(value(&ir, "entry_price"), fixed(12_340, 2));
    assert_eq!(
        ir.exit_policy.body["stop_price"].clone(),
        fixed(12_345, 2),
        "the deepest scale in the class is the target"
    );
    assert_eq!(
        ir.execution_requirements.body["min_qty"].clone(),
        fixed(1, 0)
    );
}

#[test]
fn overflow_during_upscaling_is_surfaced_unchanged() {
    let mut ir = bare_ir();
    ir.position_policy = open(
        "1.0.0",
        vec![
            ("entry_price", fixed(i64::MAX, 0)),
            ("stop_price", fixed(1, 2)),
        ],
    );
    let error = normalize_units(ir).expect_err("i64::MAX cannot gain two digits");
    assert_eq!(
        error,
        CompileError::RescaleFailed {
            field: "position_policy.entry_price".to_owned(),
            reason: DomainError::NumericOverflow,
        }
    );
    assert_eq!(error.stage(), Stage::NormalizeUnits);
}

#[test]
fn a_float_under_a_price_key_is_refused() {
    let mut ir = bare_ir();
    ir.position_policy = open("1.0.0", vec![("entry_price", toml::Value::Float(71_500.0))]);
    let error = normalize_units(ir).expect_err("a float price is the forbidden representation");
    assert_eq!(
        error,
        CompileError::UnitMismatch {
            field: "position_policy.entry_price".to_owned(),
            from: "float".to_owned(),
            to: "price".to_owned(),
        }
    );
    assert_eq!(error.stage(), Stage::NormalizeUnits);
}

#[test]
fn nested_and_array_values_are_reached() {
    let mut ir = bare_ir();
    let mut ladder = toml::Table::new();
    ladder.insert(
        "leg_price".to_owned(),
        toml::Value::Array(vec![fixed(100, 0), fixed(2_050, 2)]),
    );
    ir.position_policy = open(
        "1.0.0",
        vec![
            ("tranche", toml::Value::Table(ladder)),
            (
                "weights_bps",
                toml::Value::Array(vec![
                    toml::Value::Float(2_500.0),
                    toml::Value::Integer(7_500),
                ]),
            ),
        ],
    );
    let ir = normalize_units(ir).expect("nested normalization");
    let legs = ir.position_policy.body["tranche"]["leg_price"].clone();
    assert_eq!(
        legs,
        toml::Value::Array(vec![fixed(10_000, 2), fixed(2_050, 2)])
    );
    assert_eq!(
        value(&ir, "weights_bps"),
        toml::Value::Array(vec![
            toml::Value::Integer(2_500),
            toml::Value::Integer(7_500)
        ])
    );
}

#[test]
fn feature_unit_must_agree_with_its_value_kind() {
    let mut ir = bare_ir();
    // `Unit::Ratio` is stored as a float kind, so a PRICE feature contradicts it.
    ir.features = vec![requirement(
        "atr_14",
        FeatureValueKind::Price,
        Unit::Ratio,
        Timeframe::D1,
        200,
    )];
    let error = normalize_units(ir).expect_err("ratio is not a price");
    assert_eq!(
        error,
        CompileError::UnitMismatch {
            field: "features[atr_14@1.0.0].unit".to_owned(),
            from: "ratio".to_owned(),
            to: "PRICE".to_owned(),
        }
    );

    // STAT and PROB stay legal storage for the dimensionless units.
    let mut ok = bare_ir();
    ok.features = vec![atr_14(200)];
    normalize_units(ok).expect("STAT over ratio is the registered shape");
}

/// `target_weight_bps <= 10000` has exactly one owner: stage 2, where the
/// schema's `maximum` lives (`strategy_package.v1.json`). Stage 8 does not
/// re-check it — a second copy of a bound is a second thing to drift.
#[test]
fn a_nav_weight_above_one_hundred_percent_is_refused_by_schema_validation_only() {
    let source = PACKAGE.replace(
        r#"kind = "RISK_BASED"
risk_budget_policy_ref = "NAV_RISK_0P5PCT_V1"
tranche_policy_ref = "SWING_3_TRANCHE_V1"
loss_definition_ref = "STRUCTURAL_INVALIDATION_V1""#,
        r#"kind = "TARGET_WEIGHT"
target_weight_bps = 10001
accumulation_plan_ref = "EQUAL_12_TRANCHE_V1""#,
    );
    let error = schema_validate(&parse(&source).expect("fixture is valid TOML"))
        .expect_err("10001 bps is more than the whole account");
    assert_eq!(error.stage(), Stage::SchemaValidate);
    assert_eq!(
        error,
        CompileError::InvalidValue {
            section: "capital_policy".to_owned(),
            field: "target_weight_bps".to_owned(),
            value: "10001".to_owned(),
            constraint: "maximum = 10000".to_owned(),
        }
    );
    let full_account = source.replace("target_weight_bps = 10001", "target_weight_bps = 10000");
    schema_validate(&parse(&full_account).expect("fixture is valid TOML"))
        .expect("a full-account weight is legal");

    // Stage 8 carries no capital bound at all: an out-of-range weight that
    // never passed stage 2 normalizes without a second opinion.
    let mut ir = bare_ir();
    ir.capital_policy =
        CapitalPolicy::target_weight(10_001, "ACC_PLAN_V1").expect("fixture capital policy");
    normalize_units(ir).expect("stage 8 does not re-check the stage 2 bound");
}

#[test]
fn normalization_is_idempotent() {
    let mut ir = bare_ir();
    ir.position_policy = open(
        "1.0.0",
        vec![
            ("tp1_r", toml::Value::Integer(1)),
            ("ladder_step_bps", toml::Value::Float(250.0)),
            ("entry_price", fixed(1_234, 1)),
        ],
    );
    ir.exit_policy = open("1.0.0", vec![("stop_price", fixed(12_345, 2))]);
    let once = normalize_units(ir).expect("first pass");
    let twice = normalize_units(once.clone()).expect("second pass");
    assert_eq!(once, twice);
}

// ------------------------------------------- static reject corpus ↔ stage

/// `STRATEGY.md:155` "컴파일 시 거부(정적 검사 = Architecture Firewall)", in
/// canonical order, with the stage that refuses each item.
///
/// Item 14 is split in practice: a feature whose declared unit disagrees with
/// the registry is refused at TYPE_CHECK (`FEATURE_UNIT_MISMATCH`), while a
/// field-name unit disagreement is refused at NORMALIZE_UNITS. The table
/// records the stage that owns the `UnitMismatch` variant.
///
/// Item 6 is covered only in its decimal-scale half: the package schema has no
/// price-adjustment-basis field, so "split/dividend adjusted vs raw" is not
/// expressible and therefore not checkable. Recorded as a gap, not as coverage.
const STATIC_REJECTS: [(&str, Stage); 17] = [
    ("TF 없는 5 bars", Stage::CapabilityCheck),
    (
        "미확정 스윙 저점을 확정처럼 사용",
        Stage::SemanticInvariants,
    ),
    (
        "stop 없는 ACCUMULATE 에 손절폭 수량식",
        Stage::SemanticInvariants,
    ),
    ("상위 TF 미완성 봉을 확정 봉처럼", Stage::SemanticInvariants),
    ("REQUIRED unknown 을 숫자로 계산", Stage::SemanticInvariants),
    (
        "서로 다른 가격 조정 기준의 entry/stop 비교",
        Stage::NormalizeUnits,
    ),
    ("미래 timestamp 참조", Stage::SemanticInvariants),
    ("미선언 capability 사용", Stage::CapabilityCheck),
    ("broker write 호출", Stage::CapabilityCheck),
    ("unknown_policy 미선언 REQUIRED 입력", Stage::SchemaValidate),
    ("PM owner 미정", Stage::SemanticInvariants),
    ("invalidation 없음", Stage::SemanticInvariants),
    ("horizon 없음", Stage::SchemaValidate),
    ("수치 단위 불일치", Stage::NormalizeUnits),
    ("미지원 execution semantic", Stage::SemanticInvariants),
    ("순환 의존", Stage::ResolveRefs),
    ("버전 없는 패키지", Stage::SchemaValidate),
];

/// `IMP-30-STRATEGY.md` §10 items that the canonical 17 does not name and that
/// this worker's two stages own.
const TYPE_CHECK_REJECTS: [&str; 3] = [
    "unknown feature",
    "feature kind mismatch",
    "warmup unsatisfiable",
];

#[test]
fn static_reject_corpus_maps_to_real_stages() {
    assert_eq!(STATIC_REJECTS.len(), 17);
    let mut seen = BTreeSet::new();
    for (item, stage) in STATIC_REJECTS {
        assert!(seen.insert(item), "duplicate static reject: {item}");
        assert!(Stage::ALL.contains(&stage), "{item} names no real stage");
    }
    assert_eq!(
        STATIC_REJECTS
            .iter()
            .filter(|(_, stage)| *stage == Stage::NormalizeUnits)
            .count(),
        2
    );
    assert_eq!(TYPE_CHECK_REJECTS.len(), 3);
}

#[test]
fn every_reject_this_worker_owns_has_a_live_diagnostic() {
    // NORMALIZE_UNITS rows.
    let mut mismatch = bare_ir();
    mismatch.position_policy = open("1.0.0", vec![("cap_bps", toml::Value::Float(0.5))]);
    let unit_mismatch = normalize_units(mismatch).expect_err("수치 단위 불일치");
    assert_eq!(unit_mismatch.stage(), Stage::NormalizeUnits);
    assert_eq!(unit_mismatch.code(), "UNIT_MISMATCH");

    let mut scale = bare_ir();
    scale.position_policy = open("1.0.0", vec![("entry_price", toml::Value::Float(71_500.0))]);
    let scale_mismatch = normalize_units(scale).expect_err("가격 기준 불일치");
    assert_eq!(scale_mismatch.stage(), Stage::NormalizeUnits);

    // TYPE_CHECK rows.
    let unknown = type_check(
        &resolved(
            &PACKAGE.replace("FEATURE.atr_14", "FEATURE.atr_99"),
            Vec::new(),
        ),
        &registry(),
    )
    .expect_err("unknown feature");
    assert_eq!(unknown.code(), "UNKNOWN_FEATURE");

    let kind = type_check(
        &resolved(
            PACKAGE,
            vec![(
                "p",
                policy(
                    "P_V1",
                    vec![requirement(
                        "atr_14",
                        FeatureValueKind::Money,
                        Unit::Money,
                        Timeframe::D1,
                        400,
                    )],
                ),
            )],
        ),
        &registry(),
    )
    .expect_err("feature kind mismatch");
    assert_eq!(kind.code(), "FEATURE_KIND_MISMATCH");

    let warmup = type_check(
        &resolved(
            &PACKAGE.replace("warmup_bars = 20", "warmup_bars = 1"),
            Vec::new(),
        ),
        &registry(),
    )
    .expect_err("warmup unsatisfiable");
    assert_eq!(warmup.code(), "WARMUP_UNSATISFIABLE");

    for error in [&unknown, &kind, &warmup] {
        assert_eq!(error.stage(), Stage::TypeCheck);
    }
}

/// Guards the one place this worker mirrors a registry number: the fixture's
/// warmup expectations are only meaningful while `atr_14` really needs 15 bars.
#[test]
fn fixture_expectations_match_the_registry() {
    let features = registry();
    let spec: &FeatureSpec = features
        .get(&feature_id("atr_14"), version())
        .expect("atr_14 is registered");
    assert_eq!(spec.min_observations, 15);
    assert_eq!(spec.min_sessions, 15);
    assert_eq!(spec.kind, FeatureValueKind::Stat);
    assert_eq!(spec.unit, Unit::Ratio);
    assert_eq!(spec.timeframe, Timeframe::D1);

    let sma: &FeatureSpec = features
        .get(&feature_id("sma_20"), version())
        .expect("sma_20 is registered");
    assert_eq!(sma.min_observations, 20);
    assert_eq!(
        DataAuthority::from_code("REQUIRED").expect("fixture authority"),
        DataAuthority::Required
    );
    assert_eq!(
        DataTrigger::from_code("SCHEDULED").expect("fixture trigger"),
        DataTrigger::Scheduled
    );
}
