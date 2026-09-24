//! Stage 6 golden tests (W5).
//!
//! The two fixtures are the lead code map §4-a / §4-b drafts: S04 sizes from a
//! risk budget with a structural stop, ACCUMULATE sizes toward a target weight
//! with `stop = "NONE"`. They are the acceptance pair of `plan/S8.md` §C — the
//! same ten sections and the same keys, differing only in values — so a rule
//! that needs one of them to be a special case shows up here as a failure.
//!
//! Every case asserts the diagnostic *and* its stage: a semantic refusal that
//! reports another stage would send the next reader to the wrong pass.

use std::collections::BTreeMap;

use stock_domain::error::DomainError;
use stock_strategy::error::{CompileError, Stage};
use stock_strategy::invariants::semantic_invariants;
use stock_strategy::ir::{RawPackage, ResolvedPackage};
use stock_strategy::registry::policy;
use stock_strategy::resolve::resolve_refs;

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

[[data_contract.optional]]
capability = "SECTOR_RS"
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
capability = "FUNDAMENTALS.TTM"
max_staleness_ms = 604800000
authority = "REQUIRED"
trigger = "EVENT"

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
can_arm = "hidden_gem_grade in [A]"
can_trigger = "market_direction_gate == PASS AND next_tranche_due"
invalidate = "thesis_invalidation"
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

/// Stage 6 reads the raw package and the resolved policies. The resolutions
/// are stage 3's own over the builtin library — the position and exit grammars
/// are chosen by them — and a fixture stage 3 refuses (a blank `policy_ref`)
/// reaches stage 6 with none, as a direct call may.
fn resolved(source: &str) -> ResolvedPackage {
    let raw = toml::from_str::<RawPackage>(source).expect("fixture must deserialize");
    let policies = resolve_refs(raw.clone(), &policy::builtin())
        .map(|resolved| resolved.policies)
        .unwrap_or_else(|_| BTreeMap::new());
    ResolvedPackage { raw, policies }
}

fn refuse(source: &str) -> CompileError {
    let error = semantic_invariants(&resolved(source)).expect_err("must refuse");
    assert_eq!(
        error.stage(),
        Stage::SemanticInvariants,
        "semantic refusals must report their own stage: {error:?}"
    );
    error
}

#[test]
fn both_acceptance_fixtures_pass_without_special_cases() {
    assert_eq!(semantic_invariants(&resolved(S04)), Ok(()));
    assert_eq!(semantic_invariants(&resolved(ACC)), Ok(()));
    // Same input twice, same verdict: the pass reads no clock and no registry
    // state, so a restart cannot change the answer.
    assert_eq!(semantic_invariants(&resolved(ACC)), Ok(()));
}

#[test]
fn accumulate_without_price_stop_needs_a_non_price_clause() {
    let only_price_stop = ACC.replace(
        r#"[[scenario.invalidation]]
kind = "THESIS"
spec = "thesis_invalidation"

[[scenario.invalidation]]
kind = "CAPITAL_PLAN"
spec = "capital_plan_invalidation"

[[scenario.invalidation]]
kind = "DATA_VALIDITY"
spec = "listing_or_data_validity""#,
        r#"[[scenario.invalidation]]
kind = "PRICE_STOP"
spec = "never_reachable_without_a_stop""#,
    );
    assert_eq!(
        refuse(&only_price_stop),
        CompileError::StopNoneWithoutNonPriceInvalidation
    );
    // The same clause set passes the scenario invariant once a stop coordinate
    // exists; what refuses it then is the ACCUMULATE grammar, which manages
    // without a price stop (the stage-6 compatibility table).
    let with_stop = only_price_stop.replace(r#"stop = "NONE""#, r#"stop = "plan_floor""#);
    match refuse(&with_stop) {
        CompileError::PolicyIncompatible { axis, .. } => {
            assert_eq!(axis, "scenario.coordinates.stop");
        }
        other => panic!("expected POLICY_INCOMPATIBLE, got {other:?}"),
    }
}

#[test]
fn scenario_needs_at_least_one_evaluable_invalidation() {
    // An omitted key is stage 2's missing field; the empty list is this pass's.
    let empty = S04
        .replace(
            r#"[[scenario.invalidation]]
kind = "PRICE_STOP"
spec = "trigger_level_break_intraday"

[[scenario.invalidation]]
kind = "THESIS"
spec = "rvol_collapse""#,
            "",
        )
        .replace(
            r#"policy_refs = ["SWING_SCENARIO_FACTORY_V1"]"#,
            r#"policy_refs = ["SWING_SCENARIO_FACTORY_V1"]
invalidation = []"#,
        );
    assert_eq!(refuse(&empty), CompileError::EmptyInvalidation);

    // A clause with no specification would satisfy ">= 1" while invalidating
    // nothing, which is the domain's own refusal.
    let blank = S04.replace(r#"spec = "rvol_collapse""#, r#"spec = "  ""#);
    assert_eq!(
        refuse(&blank),
        CompileError::Domain(DomainError::MissingField(
            "scenario.invalidation.spec".to_string()
        ))
    );
}

#[test]
fn risk_based_cannot_compile_without_a_loss_definition() {
    let blank = S04.replace(
        r#"loss_definition_ref = "STRUCTURAL_INVALIDATION_V1""#,
        r#"loss_definition_ref = """#,
    );
    assert_eq!(refuse(&blank), CompileError::RiskBasedWithoutLossDefinition);
}

#[test]
fn risk_based_requires_the_tranche_ladder_the_domain_constructor_demands() {
    let no_tranche = S04.replace(
        r#"tranche_policy_ref = "SWING_3_TRANCHE_V1"
"#,
        "",
    );
    // The schema makes `tranche_policy_ref` optional and the domain constructor
    // requires it; the stricter of the two wins and says so in its own words
    // instead of surfacing a bare domain `MissingField` (lead decision D).
    let error = refuse(&no_tranche);
    assert_eq!(error, CompileError::RiskBasedWithoutTranchePolicy);
    assert_eq!(error.stage(), Stage::SemanticInvariants);
    assert_eq!(error.code(), "RISK_BASED_WITHOUT_TRANCHE_POLICY");
}

#[test]
fn target_weight_refuses_r_unit_fields_but_risk_based_keeps_them() {
    let acc_with_r = ACC.replace(
        r#"review_days = 90"#,
        r#"review_days = 90
tp1_r = 1.0"#,
    );
    assert_eq!(
        refuse(&acc_with_r),
        CompileError::TargetWeightWithRUnitField("position_policy.tp1_r".to_string())
    );
    // S04 declares the same field under RISK_BASED, where 1R is defined.
    assert_eq!(semantic_invariants(&resolved(S04)), Ok(()));

    // Names that merely end in the letter r are not R units. The key sits in an
    // open section: `ACC_PM_V1` would refuse it as outside its grammar.
    let acc_atr = ACC.replace(
        r#"position_cap_pct = 10"#,
        r#"position_cap_pct = 10
chandelier_atr = 3.0"#,
    );
    assert_eq!(semantic_invariants(&resolved(&acc_atr)), Ok(()));
}

/// The count lives in an open section the compiler does not close
/// (`execution_requirements`): `SWING_PM_V1` would refuse the key itself.
#[test]
fn tranche_counts_below_one_are_refused() {
    let negative = S04.replace(
        r#"chase_cap_pct = 3.0"#,
        r#"chase_cap_pct = 3.0
planned_tranches = -1"#,
    );
    assert_eq!(refuse(&negative), CompileError::NegativeTranche);

    let zero = S04.replace(
        r#"chase_cap_pct = 3.0"#,
        r#"chase_cap_pct = 3.0
planned_tranches = 0"#,
    );
    assert_eq!(
        refuse(&zero),
        CompileError::Domain(DomainError::InvalidTranches)
    );

    let three = S04.replace(
        r#"chase_cap_pct = 3.0"#,
        r#"chase_cap_pct = 3.0
planned_tranches = 3"#,
    );
    assert_eq!(semantic_invariants(&resolved(&three)), Ok(()));
}

#[test]
fn a_position_section_without_a_named_owner_and_version_is_refused() {
    let no_owner = S04.replace(
        r#"policy_ref = "SWING_PM_V1"
"#,
        "",
    );
    assert_eq!(refuse(&no_owner), CompileError::MissingPmOwner);

    let blank_owner = S04.replace(r#"policy_ref = "SWING_PM_V1""#, r#"policy_ref = " ""#);
    assert_eq!(refuse(&blank_owner), CompileError::MissingPmOwner);

    let blank_version = S04.replace(
        r#"[position_policy]
version = "1.0.0""#,
        r#"[position_policy]
version = """#,
    );
    assert_eq!(refuse(&blank_version), CompileError::MissingPmOwner);
}

#[test]
fn execution_semantics_outside_the_supported_vocabulary_are_refused() {
    let unknown = S04.replace(r#""MARKET_AFTER_CONFIRM""#, r#""ICEBERG_TWAP""#);
    assert_eq!(
        refuse(&unknown),
        CompileError::UnsupportedExecutionSemantic("ICEBERG_TWAP".to_string())
    );

    let empty = S04.replace(
        r#"order_types = ["MARKET_AFTER_CONFIRM", "RESTING_LIMIT"]"#,
        r#"order_types = []"#,
    );
    assert!(matches!(
        refuse(&empty),
        CompileError::UnsupportedExecutionSemantic(_)
    ));

    let undeclared = S04.replace(
        r#"order_types = ["MARKET_AFTER_CONFIRM", "RESTING_LIMIT"]
"#,
        "",
    );
    assert!(matches!(
        refuse(&undeclared),
        CompileError::UnsupportedExecutionSemantic(_)
    ));

    let wrong_shape = S04.replace(
        r#"order_types = ["MARKET_AFTER_CONFIRM", "RESTING_LIMIT"]"#,
        r#"order_types = ["RESTING_LIMIT", 7]"#,
    );
    assert!(matches!(
        refuse(&wrong_shape),
        CompileError::UnsupportedExecutionSemantic(_)
    ));
}

#[test]
fn non_finite_numbers_never_reach_the_artifact() {
    let nan = S04.replace(r#"chandelier_atr = 3.0"#, r#"chandelier_atr = nan"#);
    assert_eq!(
        refuse(&nan),
        CompileError::Domain(DomainError::InvalidField {
            field: "position_policy.chandelier_atr".to_string(),
            reason: "must be finite".to_string(),
        })
    );

    let infinite = S04.replace(r#"chase_cap_pct = 3.0"#, r#"chase_cap_pct = inf"#);
    assert_eq!(
        refuse(&infinite),
        CompileError::Domain(DomainError::InvalidField {
            field: "execution_requirements.chase_cap_pct".to_string(),
            reason: "must be finite".to_string(),
        })
    );
}

#[test]
fn a_strategy_id_that_cannot_form_a_candidate_id_fails_at_compile_time() {
    // `CandidateId` forbids `:` and `@` inside the strategy id, and a candidate
    // that cannot be spelled cannot be persisted or replayed.
    let colon = S04.replace(
        r#"strategy_id = "S04_SWING_BREAKOUT""#,
        r#"strategy_id = "S04:SWING_BREAKOUT""#,
    );
    assert_eq!(
        refuse(&colon),
        CompileError::Domain(DomainError::InvalidCandidateId)
    );
}

/// Only a count of tranches is read as one: `deferred_tranche_catchup` merely
/// mentions a tranche, its grammar owns it, and a number there is refused for
/// its type — not as a zero-tranche ladder.
#[test]
fn a_key_that_mentions_a_tranche_is_not_a_tranche_count() {
    let numeric = ACC.replace(
        r#"deferred_tranche_catchup = "NONE_REPLAN""#,
        "deferred_tranche_catchup = 0",
    );
    match refuse(&numeric) {
        CompileError::PolicyParamInvalid {
            key, constraint, ..
        } => {
            assert_eq!(key, "deferred_tranche_catchup");
            assert_eq!(constraint, "type = string");
        }
        other => panic!("expected POLICY_PARAM_INVALID, got {other:?}"),
    }
}
