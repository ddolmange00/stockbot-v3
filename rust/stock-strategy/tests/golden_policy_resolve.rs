//! Stage 3 golden tests: the builtin policy library and reference resolution.
//!
//! The two package fixtures are minimal, hand-built `RawPackage` sources rather
//! than the authored `strategies/packages/*/1.0.0/strategy.toml` files, so this
//! test does not depend on W1's schema pass or on the authoring drafts landing
//! first. They carry only what stage 3 reads plus the sections `RawPackage`
//! requires to deserialize.

use std::collections::BTreeSet;

use stock_strategy::error::{CompileError, Stage};
use stock_strategy::ir::RawPackage;
use stock_strategy::registry::policy::{
    self, CapitalPolicyKind, PolicyKind, PolicyRef, PolicyRegistry, PolicyRegistryError,
    PolicySpec, Tier,
};
use stock_strategy::resolve::resolve_refs;

/// S04 SWING_BREAKOUT: RISK_BASED capital, three capital refs, a scenario
/// factory, and a policy reference in each of the two typed open sections.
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

[entry]
can_arm = "level_respect AND rvol_confirm"
can_trigger = "break_of(resistance) AND tick_rvol >= 2.0"
invalidate = "trigger_level_break_intraday"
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
stop_rule = "RAISE_ONLY"

[exit_policy]
version = "1.0.0"
policy_ref = "STRUCTURE_FIRST_V1"
priority_order = ["STOP_HIT", "TP1", "TP2"]

[execution_requirements]
version = "1.0.0"
chase_cap_pct = 3.0

[validation_contract]
version = "1.0.0"
metric = "NET_R"
"#;

/// ACC HIDDEN_GEM: TARGET_WEIGHT capital (bps, not a reference) with an
/// accumulation plan reference, an absent price stop, and non-price
/// invalidation.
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

[data_contract.unknown_policy]
on_required_missing = "HOLD_NEW_ENTRY"

[discovery]
discovery_axis = "QUALITY"
primary_tf = "D1"
context_tf = ["W1"]

[scenario]
horizon = "MONTHS"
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
can_arm = "hidden_gem_grade in [A]"
can_trigger = "market_direction_gate == PASS AND next_tranche_due"
eligible_families = ["F01_TREND_CONTINUATION", "F04_PULLBACK_CONTINUATION",
                     "F07_RANGE_STATE", "F08_RECLAIM_RECOVERY"]

[capital_policy]
kind = "TARGET_WEIGHT"
target_weight_bps = 1000
accumulation_plan_ref = "EQUAL_12_TRANCHE_V1"

[position_policy]
version = "1.0.0"
policy_ref = "ACC_PM_V1"
stop_rule = "NONE"

[exit_policy]
version = "1.0.0"
policy_ref = "ACC_EXIT_V1"
priority_order = ["THESIS_BREAK", "EXIT_THESIS_TARGET"]

[execution_requirements]
version = "1.0.0"
participation_adv_pct = 1.0

[validation_contract]
version = "1.0.0"
metric = "CAPITAL_RETURN"
"#;

fn package(source: &str) -> RawPackage {
    toml::from_str(source).expect("fixture must deserialize into RawPackage")
}

fn synthetic(id: &str, kind: PolicyKind, dependencies: Vec<PolicyRef>) -> PolicySpec {
    PolicySpec {
        reference: PolicyRef::new(id, "1.0.0", kind),
        dependencies,
        defaults: toml::Table::new(),
        required_capabilities: Vec::new(),
        features: Vec::new(),
        tier: Tier::B,
        grammar: None,
    }
}

fn resolved_pins(source: &str) -> Vec<(String, String, PolicyKind, Tier)> {
    let resolved = resolve_refs(package(source), &PolicyRegistry::builtin())
        .expect("fixture must resolve against the builtin registry");
    resolved
        .policies
        .iter()
        .map(|(path, spec)| (path.clone(), spec.reference.pin(), spec.kind(), spec.tier))
        .collect()
}

#[test]
fn s04_resolves_every_reference_to_an_exact_pin() {
    assert_eq!(
        resolved_pins(S04),
        vec![
            (
                "capital_policy.loss_definition_ref".to_owned(),
                "STRUCTURAL_INVALIDATION_V1@1.0.0".to_owned(),
                PolicyKind::LossDefinition,
                Tier::A,
            ),
            (
                "capital_policy.risk_budget_policy_ref".to_owned(),
                "NAV_RISK_0P5PCT_V1@1.0.0".to_owned(),
                PolicyKind::RiskBudget,
                Tier::A,
            ),
            (
                "capital_policy.tranche_policy_ref".to_owned(),
                "SWING_3_TRANCHE_V1@1.0.0".to_owned(),
                PolicyKind::Tranche,
                Tier::A,
            ),
            (
                "exit_policy.policy_ref".to_owned(),
                "STRUCTURE_FIRST_V1@1.0.0".to_owned(),
                PolicyKind::Exit,
                Tier::A,
            ),
            (
                "position_policy.policy_ref".to_owned(),
                "SWING_PM_V1@1.0.0".to_owned(),
                PolicyKind::Position,
                Tier::A,
            ),
            (
                "scenario.policy_refs[0]".to_owned(),
                "SWING_SCENARIO_FACTORY_V1@1.0.0".to_owned(),
                PolicyKind::Scenario,
                Tier::A,
            ),
        ]
    );
}

#[test]
fn acc_resolves_and_target_weight_bps_is_not_a_reference() {
    // Tier B appears here, and only here: the ACCUMULATE policies still need a
    // producer. A package may compile against them; the tier records the debt.
    assert_eq!(
        resolved_pins(ACC),
        vec![
            (
                "capital_policy.accumulation_plan_ref".to_owned(),
                "EQUAL_12_TRANCHE_V1@1.0.0".to_owned(),
                PolicyKind::AccumulationPlan,
                Tier::B,
            ),
            (
                "exit_policy.policy_ref".to_owned(),
                "ACC_EXIT_V1@1.0.0".to_owned(),
                PolicyKind::Exit,
                Tier::B,
            ),
            (
                "position_policy.policy_ref".to_owned(),
                "ACC_PM_V1@1.0.0".to_owned(),
                PolicyKind::Position,
                Tier::B,
            ),
            (
                "scenario.policy_refs[0]".to_owned(),
                "ACC_SCENARIO_FACTORY_V1@1.0.0".to_owned(),
                PolicyKind::Scenario,
                Tier::B,
            ),
        ]
    );
}

#[test]
fn open_section_body_keys_are_not_treated_as_references() {
    let resolved = resolve_refs(package(S04), &PolicyRegistry::builtin()).expect("resolves");
    let paths: BTreeSet<&str> = resolved.policies.keys().map(String::as_str).collect();
    // `stop_rule`, `priority_order`, `chase_cap_pct` and `metric` are body keys,
    // not references: stage 3 pins `policy_ref` alone. The position and exit
    // keys are read by their grammar at stage 6 (`golden_policy_params.rs`);
    // the execution and validation keys stay opaque.
    assert!(!paths.contains("position_policy.stop_rule"));
    assert!(!paths.contains("exit_policy.priority_order"));
    assert!(
        paths
            .iter()
            .all(|path| !path.starts_with("execution_requirements"))
    );
    assert!(
        paths
            .iter()
            .all(|path| !path.starts_with("validation_contract"))
    );
    // The raw package survives untouched for the later passes.
    assert_eq!(
        resolved.raw.position_policy.body["stop_rule"].as_str(),
        Some("RAISE_ONLY")
    );
}

#[test]
fn an_explicit_pin_resolves_and_an_unregistered_version_is_version_missing() {
    let pinned = S04.replace(
        r#"policy_ref = "SWING_PM_V1""#,
        r#"policy_ref = "SWING_PM_V1@1.0.0""#,
    );
    let resolved = resolve_refs(package(&pinned), &PolicyRegistry::builtin()).expect("resolves");
    assert_eq!(
        resolved.policies["position_policy.policy_ref"]
            .reference
            .pin(),
        "SWING_PM_V1@1.0.0"
    );

    let wrong_version = S04.replace(
        r#"policy_ref = "SWING_PM_V1""#,
        r#"policy_ref = "SWING_PM_V1@2.0.0""#,
    );
    let error = resolve_refs(package(&wrong_version), &PolicyRegistry::builtin()).unwrap_err();
    assert_eq!(error.stage(), Stage::ResolveRefs);
    assert_eq!(
        error,
        CompileError::PolicyVersionMissing {
            reference: "SWING_PM_V1@2.0.0".to_owned(),
        }
    );
}

#[test]
fn an_unregistered_id_is_unresolved_with_the_site_kind() {
    let source = S04.replace(
        r#"policy_ref = "SWING_PM_V1""#,
        r#"policy_ref = "BREAKOUT_CONFIRM_V1""#,
    );
    let error = resolve_refs(package(&source), &PolicyRegistry::builtin()).unwrap_err();
    assert_eq!(error.stage(), Stage::ResolveRefs);
    assert_eq!(
        error,
        CompileError::UnresolvedRef {
            kind: "POSITION".to_owned(),
            reference: "BREAKOUT_CONFIRM_V1".to_owned(),
        }
    );

    // An unknown id pinned to a version is still "unknown policy", not
    // "unknown version".
    let pinned = S04.replace(
        r#"policy_ref = "SWING_PM_V1""#,
        r#"policy_ref = "BREAKOUT_CONFIRM_V1@1.0.0""#,
    );
    assert!(matches!(
        resolve_refs(package(&pinned), &PolicyRegistry::builtin()).unwrap_err(),
        CompileError::UnresolvedRef { .. }
    ));
}

#[test]
fn a_registered_policy_of_the_wrong_kind_is_a_kind_mismatch() {
    let source = S04.replace(
        r#"policy_ref = "SWING_PM_V1""#,
        r#"policy_ref = "STRUCTURE_FIRST_V1""#,
    );
    let error = resolve_refs(package(&source), &PolicyRegistry::builtin()).unwrap_err();
    assert_eq!(error.stage(), Stage::ResolveRefs);
    assert_eq!(
        error,
        CompileError::PolicyKindMismatch {
            reference: "STRUCTURE_FIRST_V1".to_owned(),
            expected: "POSITION".to_owned(),
            actual: "EXIT".to_owned(),
        }
    );

    // A capital sub-reference is typed per slot, not per section.
    let swapped = S04.replace(
        r#"loss_definition_ref = "STRUCTURAL_INVALIDATION_V1""#,
        r#"loss_definition_ref = "SWING_3_TRANCHE_V1""#,
    );
    assert_eq!(
        resolve_refs(package(&swapped), &PolicyRegistry::builtin()).unwrap_err(),
        CompileError::PolicyKindMismatch {
            reference: "SWING_3_TRANCHE_V1".to_owned(),
            expected: "LOSS_DEFINITION".to_owned(),
            actual: "TRANCHE".to_owned(),
        }
    );
}

#[test]
fn a_reference_cycle_reports_a_deterministic_chain() {
    let mut registry = PolicyRegistry::builtin();
    registry
        .register(synthetic(
            "CYC_A",
            PolicyKind::Position,
            vec![PolicyRef::new("CYC_B", "1.0.0", PolicyKind::Position)],
        ))
        .expect("registers");
    registry
        .register(synthetic(
            "CYC_B",
            PolicyKind::Position,
            vec![PolicyRef::new("CYC_A", "1.0.0", PolicyKind::Position)],
        ))
        .expect("registers");

    let source = S04.replace(r#"policy_ref = "SWING_PM_V1""#, r#"policy_ref = "CYC_A""#);
    let expected = CompileError::CyclicPolicyRef {
        chain: vec![
            "CYC_A@1.0.0".to_owned(),
            "CYC_B@1.0.0".to_owned(),
            "CYC_A@1.0.0".to_owned(),
        ],
    };
    for _ in 0..3 {
        let error = resolve_refs(package(&source), &registry).unwrap_err();
        assert_eq!(error.stage(), Stage::ResolveRefs);
        assert_eq!(error, expected);
    }

    // A self-reference is the one-node case of the same walk.
    let mut self_ref = PolicyRegistry::builtin();
    self_ref
        .register(synthetic(
            "CYC_SELF",
            PolicyKind::Position,
            vec![PolicyRef::new("CYC_SELF", "1.0.0", PolicyKind::Position)],
        ))
        .expect("registers");
    let source = S04.replace(
        r#"policy_ref = "SWING_PM_V1""#,
        r#"policy_ref = "CYC_SELF""#,
    );
    assert_eq!(
        resolve_refs(package(&source), &self_ref).unwrap_err(),
        CompileError::CyclicPolicyRef {
            chain: vec!["CYC_SELF@1.0.0".to_owned(), "CYC_SELF@1.0.0".to_owned()],
        }
    );
}

#[test]
fn an_unregistered_dependency_refuses_the_package() {
    let mut registry = PolicyRegistry::builtin();
    registry
        .register(synthetic(
            "DANGLING_PM_V1",
            PolicyKind::Position,
            vec![PolicyRef::new("ABSENT_V1", "1.0.0", PolicyKind::Tranche)],
        ))
        .expect("registers");
    let source = S04.replace(
        r#"policy_ref = "SWING_PM_V1""#,
        r#"policy_ref = "DANGLING_PM_V1""#,
    );
    assert_eq!(
        resolve_refs(package(&source), &registry).unwrap_err(),
        CompileError::UnresolvedRef {
            kind: "TRANCHE".to_owned(),
            reference: "ABSENT_V1@1.0.0".to_owned(),
        }
    );
}

#[test]
fn registering_the_same_id_and_version_twice_needs_an_identical_body() {
    let mut registry = PolicyRegistry::default();
    let spec = synthetic("DUP_V1", PolicyKind::Exit, Vec::new());
    registry.register(spec.clone()).expect("first registration");
    // Idempotent: an identical body keeps registration order irrelevant.
    registry
        .register(spec.clone())
        .expect("identical re-register");
    assert_eq!(registry.specs.len(), 1);

    let mut different = spec.clone();
    different.tier = Tier::A;
    assert_eq!(
        registry.register(different).unwrap_err(),
        PolicyRegistryError::DuplicateDefinition {
            id: "DUP_V1".to_owned(),
            version: "1.0.0".to_owned(),
        }
    );
    assert_eq!(registry.specs.len(), 1);
    assert_eq!(registry.get("DUP_V1", "1.0.0"), Some(&spec));

    // A version that is not major.minor.patch cannot be pinned, so it is
    // refused at the door instead of becoming an unorderable entry.
    let mut bad = synthetic("BAD_V1", PolicyKind::Exit, Vec::new());
    bad.reference.version = "1".to_owned();
    assert_eq!(
        registry.register(bad).unwrap_err(),
        PolicyRegistryError::InvalidVersion {
            id: "BAD_V1".to_owned(),
            version: "1".to_owned(),
        }
    );
}

#[test]
fn latest_orders_versions_numerically() {
    let mut registry = PolicyRegistry::default();
    for version in ["1.9.0", "1.10.0", "1.2.3"] {
        let mut spec = synthetic("MULTI_V1", PolicyKind::Position, Vec::new());
        spec.reference.version = version.to_owned();
        registry.register(spec).expect("registers");
    }
    assert_eq!(
        registry.latest("MULTI_V1").map(|spec| spec.version()),
        Some("1.10.0")
    );
    assert_eq!(registry.latest("ABSENT"), None);
    assert!(registry.contains_id("MULTI_V1"));
    assert!(!registry.contains_id("ABSENT"));
}

#[test]
fn the_builtin_library_declares_one_kind_and_tier_per_id() {
    let registry = PolicyRegistry::builtin();
    let declared: Vec<(&str, &str, &str, &str)> = registry
        .specs
        .values()
        .map(|spec| {
            (
                spec.id(),
                spec.kind().code(),
                spec.version(),
                spec.tier.code(),
            )
        })
        .collect();
    assert_eq!(
        declared,
        vec![
            ("ACC_EXIT_V1", "EXIT", "1.0.0", "B"),
            ("ACC_PM_V1", "POSITION", "1.0.0", "B"),
            ("ACC_SCENARIO_FACTORY_V1", "SCENARIO", "1.0.0", "B"),
            ("EQUAL_12_TRANCHE_V1", "ACCUMULATION_PLAN", "1.0.0", "B"),
            ("NAV_RISK_0P5PCT_V1", "RISK_BUDGET", "1.0.0", "A"),
            (
                "STRUCTURAL_INVALIDATION_V1",
                "LOSS_DEFINITION",
                "1.0.0",
                "A"
            ),
            ("STRUCTURE_FIRST_V1", "EXIT", "1.0.0", "A"),
            ("SWING_3_TRANCHE_V1", "TRANCHE", "1.0.0", "A"),
            ("SWING_PM_V1", "POSITION", "1.0.0", "A"),
            ("SWING_SCENARIO_FACTORY_V1", "SCENARIO", "1.0.0", "A"),
        ]
    );
    // No id is registered twice under different kinds, and the free function
    // agrees with the associated one used by the compile pipeline.
    let ids: BTreeSet<&str> = declared.iter().map(|(id, ..)| *id).collect();
    assert_eq!(ids.len(), declared.len());
    assert_eq!(policy::builtin(), registry);
}

#[test]
fn every_builtin_entry_survives_the_register_gate_and_declares_no_dependency() {
    let builtin = PolicyRegistry::builtin();
    let mut rebuilt = PolicyRegistry::default();
    // Reverse order: registration order must not change the registry.
    for spec in builtin.specs.values().rev() {
        rebuilt
            .register(spec.clone())
            .expect("builtin must register");
        assert_eq!(spec.reference.version, policy::BUILTIN_VERSION);
        // Empty by design: the canon declares no policy-to-policy dependency
        // and no policy-to-capability binding, so none is invented here.
        assert!(spec.depends_on().is_empty(), "{}", spec.id());
        assert!(spec.required_capabilities.is_empty(), "{}", spec.id());
        assert!(spec.features.is_empty(), "{}", spec.id());
        // Defaults exist only beside a grammar — the four position and exit
        // definitions, one per key (`golden_policy_params.rs`).
        match spec.grammar {
            Some(grammar) => assert_eq!(spec.defaults.len(), grammar.keys().len(), "{}", spec.id()),
            None => assert!(spec.defaults.is_empty(), "{}", spec.id()),
        }
    }
    assert_eq!(rebuilt, builtin);
}

#[test]
fn capital_kinds_with_no_canonical_policy_are_absent_rather_than_invented() {
    let registry = PolicyRegistry::builtin();
    // FIXED_NOTIONAL is a schema branch with no canonical policy name, so a
    // package using it is refused instead of silently pinned.
    let source = S04.replace(
        r#"kind = "RISK_BASED"
risk_budget_policy_ref = "NAV_RISK_0P5PCT_V1"
tranche_policy_ref = "SWING_3_TRANCHE_V1"
loss_definition_ref = "STRUCTURAL_INVALIDATION_V1""#,
        r#"kind = "FIXED_NOTIONAL"
notional_policy_ref = "FIXED_NOTIONAL_V1""#,
    );
    let error = resolve_refs(package(&source), &registry).unwrap_err();
    assert_eq!(
        error,
        CompileError::UnresolvedRef {
            kind: PolicyKind::Capital(CapitalPolicyKind::FixedNotional)
                .code()
                .to_owned(),
            reference: "FIXED_NOTIONAL_V1".to_owned(),
        }
    );
    assert!(!registry.contains_id("FIXED_NOTIONAL_V1"));
    // There is no entry-policy reference site in the closed [entry] schema, so
    // no entry policy is registered either.
    assert!(
        registry
            .specs
            .values()
            .all(|spec| spec.kind() != PolicyKind::Entry)
    );
}
