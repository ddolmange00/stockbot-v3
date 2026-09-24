//! Stage 7 / 9 / 10 golden tests (W5).
//!
//! The fixtures are the acceptance pair of `plan/S8.md` §C, byte-identical to
//! the ones in `golden_invariants.rs`: S04 (RISK_BASED, structural stop) and
//! ACCUMULATE (TARGET_WEIGHT, `stop = "NONE"`). What is proved here is the
//! identity contract of `STRATEGY.md` §3-5:
//!
//! * comments, key order and CRLF do not change a package's identity;
//! * a changed value, a bumped strategy version or a bumped pinned policy does,
//!   and so does a changed position-management parameter (the PM axis);
//! * nothing in the IR is left for a runtime to default — the position and
//!   exit bodies hold every key of their grammar.

use std::collections::BTreeMap;

use sha2::{Digest, Sha256};
use stock_data::feature_registry::{FeatureId, FeatureRegistry, FeatureSpec, SemVer, Unit};
use stock_domain::abi::ABI_VERSION;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::capital::CapitalPolicy;
use stock_domain::family::Family;
use stock_domain::feature::FeatureValueKind;
use stock_domain::package::NORMALIZER_VERSION;
use stock_strategy::capability::capability_check;
use stock_strategy::error::{CompileError, Stage};
use stock_strategy::expand::expand_defaults;
use stock_strategy::fingerprint::{COMPILE_TIME_DATA_REVISION, fingerprint};
use stock_strategy::freeze::{
    DEP_COMPILER, DEP_ENGINE, DEP_FEATURE_CONTRACT, DEP_NORMALIZER, DEP_POLICY_PREFIX,
    DEP_STOCK_DOMAIN_ABI, freeze_versions,
};
use stock_strategy::ir::{
    CompileContext, CompiledPackage, FamilyGate, FeatureRequirement, InvalidationGuard,
    NormalizedDiscovery, NormalizedStrategyIr, RawPackage, ResolvedPackage,
};
use stock_strategy::parse::parse;
use stock_strategy::registry::capability::{self, CapabilityRegistry};
use stock_strategy::registry::policy::{PolicyKind, PolicyRef, PolicyRegistry, PolicySpec, Tier};
use stock_strategy::typecheck::type_check;

const S04: &str = r#"
[identity]
strategy_id = "S04_SWING_BREAKOUT"
version = "1.0.0"

[data_contract]
forbidden = ["BROKER_ORDER_WRITE"]

[[data_contract.required]]
capability = "OHLCV.H1"
timeframe = "H1"
warmup_bars = 60
max_staleness_ms = 5400000
authority = "REQUIRED"
trigger = "SCHEDULED"

[[data_contract.required]]
capability = "STRUCTURE.ZONES"
timeframe = "H1"
warmup_bars = 60
max_staleness_ms = 5400000
authority = "REQUIRED"
trigger = "EVENT"

[[data_contract.required]]
capability = "OHLCV.D1"
timeframe = "D1"
warmup_bars = 60
max_staleness_ms = 86400000
authority = "REQUIRED"
trigger = "SCHEDULED"

[[data_contract.required]]
capability = "OHLCV.W1"
timeframe = "W1"
warmup_bars = 60
max_staleness_ms = 907200000
authority = "REQUIRED"
trigger = "SCHEDULED"

[[data_contract.required]]
capability = "OHLCV.M15"
timeframe = "M15"
warmup_bars = 60
max_staleness_ms = 1350000
authority = "REQUIRED"
trigger = "EVENT"

[[data_contract.required]]
capability = "OHLCV.M30"
timeframe = "M30"
warmup_bars = 60
max_staleness_ms = 2700000
authority = "REQUIRED"
trigger = "EVENT"

[[data_contract.optional]]
capability = "SECTOR_RS.MAP"
timeframe = "D1"
warmup_bars = 20
max_staleness_ms = 86400000
authority = "CONFIRMATORY"
trigger = "SCHEDULED"

[data_contract.unknown_policy]
on_required_missing = "HOLD_NEW_ENTRY"
on_optional_missing = "DEGRADE_GRADE"

[discovery]
discovery_axis = "STRUCTURAL"
primary_tf = "H1"
context_tf = ["D1", "W1"]
trigger_tf = ["M15", "M30"]

[scenario]
horizon = "DAYS"
entry_opportunities = ["breakout_immediate", "retest_queue"]
policy_version = "1.0.0"
policy_refs = ["SWING_SCENARIO_FACTORY_V1"]

[scenario.coordinates]
entry = "trigger_level"
stop = "base_low"
target = "r_multiple_ladder"
wait_label = "await_break_accept"
expiry = "queue_ttl_5_trading_days"

[[scenario.invalidation]]
kind = "PRICE_STOP"
spec = "trigger_level_break_intraday"

[[scenario.invalidation]]
kind = "THESIS"
spec = "rvol_collapse"

[entry]
can_arm = "close > zone_hi"
can_trigger = "close > zone_hi AND volume > 0"
invalidate = "close < zone_lo"
trigger_tf = "M15"
eligible_families = ["F02_BREAKOUT_CONTINUATION"]

[capital_policy]
kind = "RISK_BASED"
risk_budget_policy_ref = "NAV_RISK_0P5PCT_V1"
tranche_policy_ref = "SWING_3_TRANCHE_V1"
loss_definition_ref = "STRUCTURAL_INVALIDATION_V1"

[position_policy]
version = "1.0.0"
policy_ref = "SWING_PM_V1"
tp1_r = 1.0
tp1_fraction = 0.25
tp2_r = 3.0
tp2_fraction = 0.33
trail_r = 2.0
chandelier_atr = 3.0
stop_rule = "RAISE_ONLY"
breakeven_fallback_mfe_r = 0.75
time_stop_stall_bars = 5
holding_limit_trading_days = 60

[exit_policy]
version = "1.0.0"
policy_ref = "STRUCTURE_FIRST_V1"
priority_order = ["EXITED", "DATA_BAD_HOLD", "STOP_HIT", "GIVEBACK", "REVERSE_SIGNAL", "STRUCT_TRAIL", "BREAKEVEN_ARM", "TP1", "TP2", "TRAIL", "PYRAMID", "RESCENARIO", "HOLDING_LIMIT", "TIME_STOP"]

[execution_requirements]
version = "1.0.0"
order_types = ["MARKET_AFTER_CONFIRM", "RESTING_LIMIT"]
chase_cap_pct = 3.0

[validation_contract]
version = "1.0.0"
golden_cases = ["BREAK_ACCEPT_TP2", "BREAK_FAIL_STOP"]
metric = "NET_R"
"#;

const ACC: &str = r#"
[identity]
strategy_id = "ACC_HIDDEN_GEM"
version = "1.0.0"

[data_contract]
forbidden = ["BROKER_ORDER_WRITE"]

[[data_contract.required]]
capability = "OHLCV.D1"
timeframe = "D1"
warmup_bars = 200
max_staleness_ms = 86400000
authority = "REQUIRED"
trigger = "SCHEDULED"

[[data_contract.required]]
capability = "CALENDAR.TRADING_DAYS"
max_staleness_ms = 604800000
authority = "REQUIRED"
trigger = "EVENT"

[[data_contract.required]]
capability = "OHLCV.W1"
timeframe = "W1"
warmup_bars = 60
max_staleness_ms = 907200000
authority = "REQUIRED"
trigger = "SCHEDULED"

[data_contract.unknown_policy]
on_required_missing = "HOLD_NEW_ENTRY"
on_optional_missing = "CONTINUE_WITHOUT"

[discovery]
discovery_axis = "QUALITY"
primary_tf = "D1"
context_tf = ["W1"]

[scenario]
horizon = "MONTHS"
entry_opportunities = ["planned_tranche"]
policy_version = "1.0.0"
policy_refs = ["ACC_SCENARIO_FACTORY_V1"]

[scenario.coordinates]
entry = "plan_tranche_price"
stop = "NONE"
target = "exit_thesis_target"
wait_label = "await_market_direction_gate"
expiry = "review_90_days"

[[scenario.invalidation]]
kind = "THESIS"
spec = "thesis_invalidation"

[[scenario.invalidation]]
kind = "CAPITAL_PLAN"
spec = "capital_plan_invalidation"

[[scenario.invalidation]]
kind = "DATA_VALIDITY"
spec = "listing_or_data_validity"

[entry]
can_arm = "close > low"
can_trigger = "close > high AND trading_days"
invalidate = "close < low"
trigger_tf = "D1"
eligible_families = ["F01_TREND_CONTINUATION", "F04_PULLBACK_CONTINUATION", "F07_RANGE_STATE", "F08_RECLAIM_RECOVERY"]

[capital_policy]
kind = "TARGET_WEIGHT"
target_weight_bps = 1000
accumulation_plan_ref = "EQUAL_12_TRANCHE_V1"

[position_policy]
version = "1.0.0"
policy_ref = "ACC_PM_V1"
stop_rule = "NONE"
review_days = 90
hard_review_months = 12
trim_growth_threshold_pct = 15
trim_to_pct = 10
forbidden_sell_inputs = ["PORTFOLIO_RANK", "AVG_PRICE"]
deferred_tranche_catchup = "NONE_REPLAN"

[exit_policy]
version = "1.0.0"
policy_ref = "ACC_EXIT_V1"
priority_order = ["THESIS_BREAK", "EXIT_THESIS_TARGET", "REVIEW_EXPIRED_AND_RANK_EXIT", "HARD_REVIEW_12M"]

[execution_requirements]
version = "1.0.0"
order_types = ["RESTING_LIMIT"]
include_open_buy_orders_in_weight = true
participation_adv_pct = 1.0
position_cap_pct = 10

[validation_contract]
version = "1.0.0"
golden_cases = ["TWELVE_EQUAL_TRANCHES_FULL_FILL", "MARKET_GATE_UNKNOWN_HOLD"]
metric = "CAPITAL_RETURN"
"#;

/// One registry entry. Stage 3 owns the key layout, so the key here is only a
/// plausible field path; expansion pins by the policy's own id.
///
/// A position or exit entry carries the grammar and defaults of its builtin
/// `1.0.0` definition, whatever version it is registered at here: stage 7
/// expands the body under them, and a republished version of the same
/// definition is exactly what the version tests need.
fn policy(
    field: &str,
    id: &str,
    version: &str,
    kind: PolicyKind,
    features: Vec<FeatureRequirement>,
) -> (String, PolicySpec) {
    let builtin = PolicyRegistry::builtin();
    let definition = builtin.get(id, "1.0.0");
    (
        field.to_string(),
        PolicySpec {
            reference: PolicyRef {
                id: id.to_string(),
                version: version.to_string(),
                kind,
            },
            dependencies: Vec::new(),
            defaults: definition
                .map(|spec| spec.defaults.clone())
                .unwrap_or_default(),
            required_capabilities: Vec::new(),
            features,
            tier: Tier::A,
            grammar: definition.and_then(|spec| spec.grammar),
        },
    )
}

fn feature(id: &str, version: &str) -> FeatureRequirement {
    FeatureRequirement {
        id: FeatureId::new(id).expect("feature id"),
        version: SemVer::parse(version).expect("feature version"),
        kind: FeatureValueKind::Ratio,
        unit: Unit::Ratio,
        timeframe: Timeframe::H1,
        available_bars: 200,
    }
}

/// Kind checking belongs to stage 3; these entries only have to be resolvable.
fn s04_policies(pm_version: &str) -> BTreeMap<String, PolicySpec> {
    BTreeMap::from([
        policy(
            "capital_policy.risk_budget_policy_ref",
            "NAV_RISK_0P5PCT_V1",
            "1.0.0",
            PolicyKind::RiskBudget,
            Vec::new(),
        ),
        policy(
            "capital_policy.tranche_policy_ref",
            "SWING_3_TRANCHE_V1",
            "1.0.0",
            PolicyKind::Tranche,
            Vec::new(),
        ),
        policy(
            "capital_policy.loss_definition_ref",
            "STRUCTURAL_INVALIDATION_V1",
            "1.0.0",
            PolicyKind::LossDefinition,
            Vec::new(),
        ),
        policy(
            "scenario.policy_refs[0]",
            "SWING_SCENARIO_FACTORY_V1",
            "1.0.0",
            PolicyKind::Scenario,
            vec![feature("rvol_20", "1.0.0")],
        ),
        policy(
            "position_policy.policy_ref",
            "SWING_PM_V1",
            pm_version,
            PolicyKind::Position,
            vec![feature("atr_14", "1.0.0"), feature("rvol_20", "1.0.0")],
        ),
        policy(
            "exit_policy.policy_ref",
            "STRUCTURE_FIRST_V1",
            "1.0.0",
            PolicyKind::Exit,
            Vec::new(),
        ),
    ])
}

fn acc_policies() -> BTreeMap<String, PolicySpec> {
    BTreeMap::from([
        policy(
            "capital_policy.accumulation_plan_ref",
            "EQUAL_12_TRANCHE_V1",
            "1.0.0",
            PolicyKind::AccumulationPlan,
            Vec::new(),
        ),
        policy(
            "scenario.policy_refs[0]",
            "ACC_SCENARIO_FACTORY_V1",
            "1.0.0",
            PolicyKind::Scenario,
            Vec::new(),
        ),
        policy(
            "position_policy.policy_ref",
            "ACC_PM_V1",
            "1.0.0",
            PolicyKind::Position,
            Vec::new(),
        ),
        policy(
            "exit_policy.policy_ref",
            "ACC_EXIT_V1",
            "1.0.0",
            PolicyKind::Exit,
            Vec::new(),
        ),
    ])
}

fn feature_registry(with_extra: bool) -> FeatureRegistry {
    let mut registry = FeatureRegistry::new();
    let mut add = |id: &str| {
        registry
            .register(FeatureSpec {
                id: FeatureId::new(id).expect("feature id"),
                version: SemVer::parse("1.0.0").expect("feature version"),
                kind: FeatureValueKind::Ratio,
                unit: Unit::Ratio,
                timeframe: Timeframe::H1,
                min_observations: 20,
                min_sessions: 1,
                producer_version: SemVer::parse("1.0.0").expect("producer version"),
                max_staleness_ms: 5_400_000,
            })
            .expect("spec must register");
    };
    add("rvol_20");
    add("atr_14");
    if with_extra {
        add("sector_rs_60");
    }
    registry
}

fn resolved(source: &str, policies: BTreeMap<String, PolicySpec>) -> ResolvedPackage {
    ResolvedPackage {
        raw: toml::from_str::<RawPackage>(source).expect("fixture must deserialize"),
        policies,
    }
}

struct Fixture {
    policies: PolicyRegistry,
    capabilities: CapabilityRegistry,
    features: FeatureRegistry,
    compiler_version: String,
    engine_version: String,
    created_at_ns: i64,
}

impl Fixture {
    fn new() -> Fixture {
        Fixture {
            policies: PolicyRegistry::default(),
            capabilities: capability::builtin(),
            features: feature_registry(false),
            compiler_version: "0.1.0".to_string(),
            engine_version: "0.1.0".to_string(),
            created_at_ns: 1_758_300_000_000_000_000,
        }
    }

    fn context(&self) -> CompileContext<'_> {
        CompileContext {
            policies: &self.policies,
            capabilities: &self.capabilities,
            features: &self.features,
            compiler_version: &self.compiler_version,
            engine_version: &self.engine_version,
            created_at_ns: self.created_at_ns,
        }
    }
}

/// Runs stages 7, 9 and 10 — the three this worker owns — on one source.
fn compile_tail(
    source: &str,
    policies: BTreeMap<String, PolicySpec>,
    fixture: &Fixture,
) -> Result<CompiledPackage, CompileError> {
    let ir = expand_only_with(source, policies, &fixture.features)?;
    let frozen = freeze_versions(ir, &fixture.context())?;
    fingerprint(frozen, &fixture.context())
}

fn expand_only(
    source: &str,
    policies: BTreeMap<String, PolicySpec>,
) -> Result<NormalizedStrategyIr, CompileError> {
    expand_only_with(source, policies, &feature_registry(false))
}

/// Expansion consumes stage 4's manifest and stage 5's bound feature list
/// (`lib.rs` data flow), so both really run here instead of being simulated. A
/// refusal from either propagates instead of being swallowed; the expansion
/// tests assert the stage they expect.
fn expand_only_with(
    source: &str,
    policies: BTreeMap<String, PolicySpec>,
    features: &FeatureRegistry,
) -> Result<NormalizedStrategyIr, CompileError> {
    let parsed = parse(source)?;
    let package = resolved(source, policies);
    let manifest = capability_check(&package, &capability::builtin())?;
    let bound = type_check(&package, features)?;
    expand_defaults(package, &parsed, &manifest, &bound)
}

fn refuse_expansion(source: &str) -> CompileError {
    let error = expand_only(source, s04_policies("1.0.0")).expect_err("must refuse");
    assert_eq!(error.stage(), Stage::ExpandDefaults, "{error:?}");
    error
}

#[test]
fn s04_expands_with_no_field_left_for_the_runtime() {
    let ir = expand_only(S04, s04_policies("1.0.0")).expect("S04 must expand");

    assert_eq!(ir.identity.strategy_id, "S04_SWING_BREAKOUT");
    assert_eq!(ir.data_contract.required.len(), 6);
    assert_eq!(ir.data_contract.required[0].warmup_bars, 60);
    assert_eq!(ir.data_contract.required[0].max_staleness_ms, 5_400_000);
    assert_eq!(ir.data_contract.required[0].timeframe, Some(Timeframe::H1));
    assert_eq!(ir.data_contract.optional.len(), 1);
    assert_eq!(ir.data_contract.forbidden[0].0, "BROKER_ORDER_WRITE");
    assert_eq!(
        ir.data_contract.unknown_policy.on_optional_missing,
        "DEGRADE_GRADE"
    );
    assert_eq!(ir.discovery.context_tf, vec![Timeframe::D1, Timeframe::W1]);
    assert_eq!(ir.scenario.coordinates.stop.as_deref(), Some("base_low"));
    assert_eq!(ir.scenario.invalidation.len(), 2);
    assert_eq!(ir.scenario.policy_refs.len(), 1);
    assert_eq!(ir.entry.trigger_tf, Timeframe::M15);
    assert_eq!(
        ir.entry.invalidate,
        InvalidationGuard::Expression("close < zone_lo".to_string())
    );
    assert_eq!(
        ir.entry.eligible_families,
        FamilyGate::Allow(vec![Family::F02BreakoutContinuation])
    );
    assert!(matches!(ir.capital_policy, CapitalPolicy::RiskBased { .. }));

    // Every authored reference is pinned to an exact version, and the union of
    // the policies' feature contracts is deduplicated and ordered.
    assert_eq!(ir.policy_refs.len(), 6);
    for (reference, pin) in &ir.policy_refs {
        assert_eq!(&pin.id, reference);
        assert_eq!(pin.version, "1.0.0");
    }
    let features: Vec<&str> = ir.features.iter().map(|f| f.id.as_str()).collect();
    assert_eq!(features, vec!["atr_14", "rvol_20"]);

    assert_eq!(ir.canonical_source, parse(S04).expect("parse").canonical);

    // The position body holds all 21 keys of the swing grammar: the ten S04
    // declares, the eleven the pinned definition supplies, and nothing else.
    let keys: Vec<&str> = ir
        .position_policy
        .body
        .keys()
        .map(String::as_str)
        .filter(|key| *key != "policy_ref")
        .collect();
    assert_eq!(keys.len(), 21, "{keys:?}");
    assert_eq!(
        ir.position_policy.body["tp1_fraction"],
        toml::Value::Float(0.25)
    );
    assert_eq!(
        ir.position_policy.body["giveback_frac"],
        toml::Value::Float(0.4)
    );
    assert_eq!(
        ir.exit_policy.body["priority_order"]
            .as_array()
            .map(Vec::len),
        Some(14)
    );
}

#[test]
fn accumulate_expands_through_the_same_contract() {
    let ir = expand_only(ACC, acc_policies()).expect("ACC must expand");

    // The differences are values, not exceptions: no price stop, no trigger
    // timeframe list, a target weight instead of a risk budget.
    assert_eq!(ir.scenario.coordinates.stop, None);
    assert_eq!(
        ir.scenario.coordinates.target.as_deref(),
        Some("exit_thesis_target")
    );
    assert!(ir.discovery.trigger_tf.is_empty());
    assert_eq!(ir.data_contract.optional, Vec::new());
    assert_eq!(ir.data_contract.required[1].timeframe, None);
    assert_eq!(ir.data_contract.required[1].warmup_bars, 0);
    assert_eq!(
        ir.capital_policy,
        CapitalPolicy::target_weight(1000, "EQUAL_12_TRANCHE_V1").expect("capital policy")
    );
    assert_eq!(ir.policy_refs.len(), 4);
    assert!(ir.features.is_empty());

    let compiled = compile_tail(ACC, acc_policies(), &Fixture::new()).expect("ACC must compile");
    assert_eq!(
        compiled.abi.capital_policy_compatibility,
        "TARGET_WEIGHT:EQUAL_12_TRANCHE_V1@1.0.0"
    );
    assert_eq!(compiled.manifest.strategy_id, "ACC_HIDDEN_GEM");
}

#[test]
fn absent_values_the_ir_cannot_represent_are_refused_instead_of_defaulted() {
    let drop_staleness = S04.replacen("max_staleness_ms = 5400000\n", "", 1);
    for (source, needle) in [
        (drop_staleness, "max_staleness_ms"),
        (
            S04.replace("trigger_tf = \"M15\"\n", ""),
            "entry.trigger_tf",
        ),
        (
            S04.replace(
                "eligible_families = [\"F02_BREAKOUT_CONTINUATION\"]",
                "eligible_families = []",
            ),
            "eligible_families",
        ),
        (
            S04.replace("on_optional_missing = \"DEGRADE_GRADE\"\n", ""),
            "on_optional_missing",
        ),
        (S04.replacen("warmup_bars = 60\n", "", 1), "warmup_bars"),
        (
            S04.replace("wait_label = \"await_break_accept\"", "wait_label = \"  \""),
            "wait_label",
        ),
    ] {
        let error = refuse_expansion(&source);
        let CompileError::DefaultExpansionAmbiguous(message) = &error else {
            panic!("unexpected diagnostic: {error:?}");
        };
        assert!(message.contains(needle), "{message} must name {needle}");
    }

    // A reference site stage 3 did not resolve is named, never guessed. The
    // full pipeline cannot reach this — `resolve_refs` resolves every site or
    // refuses the package — so it is proved by handing expansion an incomplete
    // resolution map, which is also what keeps the guard from rotting.
    let mut incomplete = s04_policies("1.0.0");
    incomplete.remove("position_policy.policy_ref");
    let error = expand_only(S04, incomplete).expect_err("must refuse");
    assert_eq!(error.stage(), Stage::ExpandDefaults);
    let CompileError::DefaultExpansionAmbiguous(message) = &error else {
        panic!("unexpected diagnostic: {error:?}");
    };
    assert!(
        message.contains("position_policy.policy_ref") && message.contains("SWING_PM_V1"),
        "{message}"
    );
}

#[test]
fn bars_declared_without_a_timeframe_are_refused() {
    let acc_bars = ACC.replace(
        "capability = \"CALENDAR.TRADING_DAYS\"",
        "capability = \"CALENDAR.TRADING_DAYS\"\nwarmup_bars = 5",
    );
    // `STRATEGY.md:155` first static reject, "TF 없는 5 bars": stage 4 owns it
    // and refuses before expansion is reached, so the declaration never becomes
    // an invented bar count anywhere in the pipeline.
    let error = expand_only(&acc_bars, acc_policies()).expect_err("must refuse");
    assert_eq!(error.stage(), Stage::CapabilityCheck);
    let CompileError::UnknownTimeframe(message) = &error else {
        panic!("unexpected diagnostic: {error:?}");
    };
    assert!(
        message.contains("warmup_bars without a timeframe"),
        "{message}"
    );
}

#[test]
fn comments_key_order_and_line_endings_do_not_change_identity() {
    let fixture = Fixture::new();
    let original = compile_tail(S04, s04_policies("1.0.0"), &fixture).expect("must compile");

    let reordered = S04
        .replace(
            "strategy_id = \"S04_SWING_BREAKOUT\"\nversion = \"1.0.0\"",
            "# authored in the other order\nversion = \"1.0.0\"\nstrategy_id = \"S04_SWING_BREAKOUT\"",
        )
        .replace(
            "tp1_r = 1.0\ntp1_fraction = 0.25",
            "tp1_fraction = 0.25   # reordered\ntp1_r = 1.0",
        )
        .replace('\n', "\r\n");
    let restyled = compile_tail(&reordered, s04_policies("1.0.0"), &fixture).expect("must compile");

    assert_eq!(original.package_hash, restyled.package_hash);
    assert_eq!(original.fingerprint, restyled.fingerprint);
    assert_eq!(original.manifest, restyled.manifest);
    assert_eq!(original.abi, restyled.abi);
    // Authoring provenance still records that different bytes arrived.
    assert_ne!(
        original.frozen.ir.source_hash,
        restyled.frozen.ir.source_hash
    );

    // Same input twice is the same artifact: no clock, no registry iteration
    // order and no filesystem reaches these stages.
    let again = compile_tail(S04, s04_policies("1.0.0"), &fixture).expect("must compile");
    assert_eq!(original, again);
}

#[test]
fn semantic_changes_move_the_hashes_that_own_them() {
    let fixture = Fixture::new();
    let original = compile_tail(S04, s04_policies("1.0.0"), &fixture).expect("must compile");

    // A coordinate edit is a different package but the same declared meaning
    // axes, so the content address moves and the ABI fingerprint does not. The
    // strategy version is the meaning axis; bumping it moves both.
    let coordinate = S04.replace("target = \"r_multiple_ladder\"", "target = \"atr_ladder\"");
    let edited = compile_tail(&coordinate, s04_policies("1.0.0"), &fixture).expect("must compile");
    assert_ne!(original.package_hash, edited.package_hash);
    assert_eq!(original.fingerprint, edited.fingerprint);

    let bumped_strategy = S04.replacen("version = \"1.0.0\"", "version = \"1.1.0\"", 1);
    let bumped =
        compile_tail(&bumped_strategy, s04_policies("1.0.0"), &fixture).expect("must compile");
    assert_ne!(original.package_hash, bumped.package_hash);
    assert_ne!(original.fingerprint, bumped.fingerprint);

    // Swapping one position-management policy version is a new experiment even
    // though the authoring source is byte-identical.
    let new_pm = compile_tail(S04, s04_policies("2.0.0"), &fixture).expect("must compile");
    assert_ne!(original.package_hash, new_pm.package_hash);
    assert_ne!(original.fingerprint, new_pm.fingerprint);
    assert_eq!(
        original.frozen.ir.canonical_source,
        new_pm.frozen.ir.canonical_source
    );

    // A position-management parameter is a meaning axis too: the same pin
    // with another TP1 fraction manages positions differently.
    let fraction = S04.replace("tp1_fraction = 0.25", "tp1_fraction = 0.4");
    let refractioned =
        compile_tail(&fraction, s04_policies("1.0.0"), &fixture).expect("must compile");
    assert_ne!(original.fingerprint, refractioned.fingerprint);
    assert_ne!(
        original.abi.pm_policy_version,
        refractioned.abi.pm_policy_version
    );

    // The unknown-input behaviour is a declared ABI axis.
    let unknown = S04.replace(
        "on_required_missing = \"HOLD_NEW_ENTRY\"",
        "on_required_missing = \"DEGRADE_GRADE\"",
    );
    let degraded = compile_tail(&unknown, s04_policies("1.0.0"), &fixture).expect("must compile");
    assert_ne!(original.fingerprint, degraded.fingerprint);

    // A feature contract revision is a dependency of every package compiled
    // against it.
    let mut wider = Fixture::new();
    wider.features = feature_registry(true);
    let widened = compile_tail(S04, s04_policies("1.0.0"), &wider).expect("must compile");
    assert_ne!(
        original.frozen.feature_revision,
        widened.frozen.feature_revision
    );
    assert_ne!(original.package_hash, widened.package_hash);
    assert_ne!(original.fingerprint, widened.fingerprint);
}

#[test]
fn freeze_pins_every_dependency_and_refuses_a_range() {
    let fixture = Fixture::new();
    let compiled = compile_tail(S04, s04_policies("1.0.0"), &fixture).expect("must compile");
    let deps = &compiled.frozen.dependency_versions;

    assert_eq!(deps[DEP_COMPILER], "0.1.0");
    assert_eq!(deps[DEP_ENGINE], "0.1.0");
    assert_eq!(deps[DEP_NORMALIZER], NORMALIZER_VERSION);
    assert_eq!(deps[DEP_STOCK_DOMAIN_ABI], ABI_VERSION);
    assert_eq!(deps[DEP_FEATURE_CONTRACT], compiled.frozen.feature_revision);
    assert_eq!(deps[&format!("{DEP_POLICY_PREFIX}SWING_PM_V1")], "1.0.0");
    assert_eq!(deps.len(), 11);

    for range in ["^1", "~1.2", "1.x", ">=1.0.0", "*", "", "1.0.0 || 2.0.0"] {
        let error = compile_tail(S04, s04_policies(range), &fixture).expect_err("must refuse");
        assert_eq!(error.stage(), Stage::FreezeVersions, "{range:?}: {error:?}");
        let CompileError::AmbiguousVersionSpec { field, spec } = &error else {
            panic!("unexpected diagnostic for {range:?}: {error:?}");
        };
        assert_eq!(spec, range);
        assert!(field.contains("SWING_PM_V1"), "{field}");
    }

    // A build token that names exactly one artifact still freezes.
    assert!(compile_tail(S04, s04_policies("0.1.0-rc1"), &fixture).is_ok());
}

/// A discovery pin is expanded into `discovery.policy_ref` and into
/// `policy_refs`, and frozen as a `policy:<id>` dependency, so the same source
/// with and without it are two packages. The decision fingerprint does not
/// move — `SemanticAbiV1` has no discovery axis — so the pin is identified by
/// the package hash (and the artifact body), as an exit policy version is.
#[test]
fn a_discovery_pin_is_expanded_frozen_and_moves_the_package_hash() {
    let anchor = "trigger_tf = [\"M15\", \"M30\"]\n";
    assert_eq!(S04.matches(anchor).count(), 1);
    let source = S04.replace(
        anchor,
        &format!("{anchor}policy_ref = \"D1_BREAKOUT_DETECTORS_V1\"\n"),
    );
    let discovery = |version: &str| {
        let mut policies = s04_policies("1.0.0");
        policies.extend([policy(
            "discovery.policy_ref",
            "D1_BREAKOUT_DETECTORS_V1",
            version,
            PolicyKind::Discovery,
            Vec::new(),
        )]);
        policies
    };
    let fixture = Fixture::new();
    let with = compile_tail(&source, discovery("1.0.0"), &fixture).expect("must compile");
    let without = compile_tail(S04, s04_policies("1.0.0"), &fixture).expect("must compile");

    let pin = PolicyRef::new("D1_BREAKOUT_DETECTORS_V1", "1.0.0", PolicyKind::Discovery);
    assert_eq!(with.frozen.ir.discovery.policy_ref, Some(pin.clone()));
    assert_eq!(without.frozen.ir.discovery.policy_ref, None);
    assert_eq!(with.frozen.ir.policy_refs.len(), 7);
    assert_eq!(with.frozen.ir.policy_refs["D1_BREAKOUT_DETECTORS_V1"], pin);
    assert_eq!(
        with.frozen.ir.scenario.policy_refs,
        without.frozen.ir.scenario.policy_refs
    );

    let deps = &with.frozen.dependency_versions;
    assert_eq!(
        deps[&format!("{DEP_POLICY_PREFIX}D1_BREAKOUT_DETECTORS_V1")],
        "1.0.0"
    );
    assert_eq!(deps.len(), without.frozen.dependency_versions.len() + 1);

    assert_ne!(with.package_hash, without.package_hash);
    assert_ne!(with.manifest.config_hash, without.manifest.config_hash);
    assert_eq!(with.fingerprint, without.fingerprint);
    assert_eq!(with.abi, without.abi);

    // The IR's JSON names the pin only when there is one. An absent pin is
    // omitted rather than written as null, so the IR of a package without it
    // is the one it had before the slot existed; both shapes read back.
    let with_json = serde_json::to_value(&with.frozen.ir.discovery).expect("serializes");
    let without_json = serde_json::to_value(&without.frozen.ir.discovery).expect("serializes");
    assert_eq!(
        with_json["policy_ref"],
        serde_json::json!({
            "id": "D1_BREAKOUT_DETECTORS_V1",
            "version": "1.0.0",
            "kind": "Discovery",
        })
    );
    let keys: Vec<&str> = without_json
        .as_object()
        .expect("an object")
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        keys,
        ["context_tf", "discovery_axis", "primary_tf", "trigger_tf"]
    );
    for (json, ir) in [
        (with_json, &with.frozen.ir.discovery),
        (without_json, &without.frozen.ir.discovery),
    ] {
        let back: NormalizedDiscovery = serde_json::from_value(json).expect("deserializes");
        assert_eq!(&back, ir);
    }

    // A range is not a pin, here as for every policy.
    let error = compile_tail(&source, discovery("^1"), &fixture).expect_err("must refuse");
    assert_eq!(error.stage(), Stage::FreezeVersions);
    let CompileError::AmbiguousVersionSpec { field, spec } = &error else {
        panic!("unexpected diagnostic: {error:?}");
    };
    assert!(field.contains("D1_BREAKOUT_DETECTORS_V1"), "{field}");
    assert_eq!(spec, "^1");
}

#[test]
fn a_package_written_for_another_engine_is_refused() {
    let fixture = Fixture::new();
    let declared = S04.replace(
        "chase_cap_pct = 3.0",
        "chase_cap_pct = 3.0\nengine_compatibility = \"9.9.9\"",
    );
    let error = compile_tail(&declared, s04_policies("1.0.0"), &fixture).expect_err("must refuse");
    assert_eq!(error.stage(), Stage::FreezeVersions);
    assert_eq!(
        error,
        CompileError::EngineIncompatible {
            required: "9.9.9".to_string(),
            available: "0.1.0".to_string(),
        }
    );

    let matching = S04.replace(
        "chase_cap_pct = 3.0",
        "chase_cap_pct = 3.0\nengine_compatibility = \"0.1.0\"",
    );
    assert!(compile_tail(&matching, s04_policies("1.0.0"), &fixture).is_ok());
}

#[test]
fn the_fingerprint_is_the_domain_rule_over_fifteen_filled_axes() {
    let fixture = Fixture::new();
    let compiled = compile_tail(S04, s04_policies("1.0.0"), &fixture).expect("must compile");

    assert_eq!(compiled.abi.schema_version, ABI_VERSION);
    assert_eq!(compiled.abi.strategy_id, "S04_SWING_BREAKOUT");
    assert_eq!(
        compiled.abi.scenario_factory_version,
        "1.0.0+SWING_SCENARIO_FACTORY_V1@1.0.0"
    );
    // `<section version>+<pin>#<digest of the expanded parameters>`.
    let (pinned, digest) = compiled
        .abi
        .pm_policy_version
        .split_once('#')
        .expect("the PM axis carries a parameter digest");
    assert_eq!(pinned, "1.0.0+SWING_PM_V1@1.0.0");
    assert_eq!(digest.len(), 64);
    assert!(digest.chars().all(|c| c.is_ascii_hexdigit()));
    assert_eq!(
        compiled.abi.capital_policy_compatibility,
        "RISK_BASED:NAV_RISK_0P5PCT_V1@1.0.0:SWING_3_TRANCHE_V1@1.0.0:STRUCTURAL_INVALIDATION_V1@1.0.0"
    );
    assert_eq!(
        compiled.abi.unknown_policy,
        "required=HOLD_NEW_ENTRY/optional=DEGRADE_GRADE"
    );
    for (field, value) in compiled.abi.fields() {
        assert!(!value.trim().is_empty(), "{field} must be filled");
    }
    assert_eq!(
        compiled.fingerprint,
        stock_domain::fingerprint::compute(&compiled.abi, COMPILE_TIME_DATA_REVISION)
    );
    assert_eq!(compiled.fingerprint.len(), 64);

    // The manifest addresses the package by content and records the normalized
    // source, not the authored bytes.
    assert_eq!(compiled.manifest.package_id, compiled.package_hash);
    assert_eq!(
        compiled.manifest.source_hash,
        hex::encode(Sha256::digest(
            compiled.frozen.ir.canonical_source.as_bytes()
        ))
    );
    assert_ne!(
        compiled.manifest.source_hash,
        compiled.frozen.ir.source_hash
    );
    assert_eq!(compiled.manifest.created_at_ns, fixture.created_at_ns);
    assert_eq!(compiled.manifest.engine_compatibility, "0.1.0");
    assert_eq!(
        compiled.manifest.feature_revision,
        compiled.frozen.feature_revision
    );
    assert_eq!(compiled.package_hash.len(), 64);
}

#[test]
fn an_axis_that_resolves_to_nothing_is_refused_not_hashed() {
    let fixture = Fixture::new();
    let ir = expand_only(S04, s04_policies("1.0.0")).expect("expand");
    let frozen = freeze_versions(ir, &fixture.context()).expect("freeze");

    let mut blank_pm = frozen.clone();
    blank_pm.ir.position_policy.version = "  ".to_string();
    let error = fingerprint(blank_pm, &fixture.context()).expect_err("must refuse");
    assert_eq!(error.stage(), Stage::Fingerprint);
    assert_eq!(
        error,
        CompileError::AbiFieldMissing("pm_policy_version".to_string())
    );

    let mut nameless_engine = Fixture::new();
    nameless_engine.engine_version = String::new();
    let error = fingerprint(frozen, &nameless_engine.context()).expect_err("must refuse");
    assert_eq!(
        error,
        CompileError::AbiFieldMissing("grammar_version".to_string())
    );
}
