//! Golden: the eight STR-31 setup discovery rules (`plan/impl/STR-31-setups.md`
//! §2, §2-1, §4) — the 33 runner pairs they partition, the structural scopes
//! that round-trip to their pairs, T1 ⇒ trigger TF M1, what a setup package
//! must and must not declare to fit its rule, the entry archetypes, and the
//! `S04_SWING_BREAKOUT@1.5.0` guards in Kleene logic (a missing RVOL never
//! blocks a candidate off T2; on T2 the guards are 1.4.0's).
//!
//! The packages here are built from `S04_SWING_BREAKOUT@1.4.0` the way the
//! contract derives the setup packages from it (`setup_package`), so this file
//! does not wait for the authored ones (`golden_setup_packages.rs`).
//!
//! Every test is green on this crate alone except `d3_and_c5_are_rule_3s`,
//! which reads `stock-data`'s `SETUP_TIMINGS` and `OBSERVE_ONLY` and is red
//! until rule `scan-setups.2026-10-11.3` lands (STR-31 WP-A).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use stock_data::screen::setups::Timing::{
    AtClose as T6, CloseConfirm as T3, LimitAtLine as T4, LineCross as T2, OpenRange as T1,
    SignalBar as T5,
};
use stock_data::screen::setups::{OBSERVE_ONLY, SETUP_TIMINGS, Timing, fact_id};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::numeric::Fixed;
use stock_domain::quality::Quality;
use stock_strategy::compile;
use stock_strategy::error::{CompileError, Stage};
use stock_strategy::eval::{
    EntryOutcome, EntryPrograms, EvalContext, EvalInput, InputSlot, Value, Verdict, evaluate_entry,
};
use stock_strategy::ir::{
    CompileContext, CompiledPackage, FamilyGate, InvalidationGuard, NormalizedEntry,
};
use stock_strategy::lifecycle::ScenarioFactory;
use stock_strategy::registry::capability::{self, CapabilityId};
use stock_strategy::registry::policy::{
    D1_BREAKOUT_SCOPE, DiscoveryKind, DiscoveryRule, EntryArchetype, SETUP_SCOPE_PREFIX,
};

// ---------------------------------------------------------------- fixtures

/// The contract's table (`plan/impl/STR-31-setups.md` §2), rule by rule, in
/// its order.
const TABLE: [(&str, &[(&str, Timing)]); 11] = [
    (
        "D1_SETUPS_BREAKOUT_V1",
        &[
            ("A1_52W_HIGH", T2),
            ("A2_BOX_BREAKOUT", T2),
            ("A3_CUP_HANDLE", T2),
            ("A3_VCP", T2),
            ("A3_DOUBLE_BOTTOM", T2),
            ("A3_FLAT_BASE", T2),
            ("A4_TIGHT_AFTER_MOVE", T2),
            ("A5_HIGH_TIGHT_FLAG", T2),
            ("A6_DONCHIAN_20", T2),
            ("A7_DONCHIAN_55", T2),
            ("A9_CONVERGING_LINES", T2),
            ("A5_HIGH_TIGHT_FLAG", T3),
            ("A8_STAGE2_WEEKLY", T3),
        ],
    ),
    (
        "D1_SETUPS_RETEST_V1",
        &[("B1_PIVOT_RETEST", T4), ("B2_FLIP_RETEST", T4)],
    ),
    (
        "D1_SETUPS_PULLBACK_V1",
        &[
            ("C2_EMA10_PULLBACK", T4),
            ("C2_EMA21_PULLBACK", T4),
            ("C3_SMA50_FIRST_TOUCH", T4),
            ("C4_SUPPORT_ZONE", T4),
            ("D1_BOX_BOTTOM", T4),
            ("D2_CONFLUENCE_ZONE", T4),
            ("C5_H2_PULLBACK", T5),
        ],
    ),
    (
        "D1_SETUPS_TREND_V1",
        &[("C6_SURGE_PULLBACK", T4), ("C1_HOLY_GRAIL", T5)],
    ),
    (
        "D1_SETUPS_VALUE_V1",
        &[
            ("E3_CRR_RECLAIM", T3),
            ("E3_CRR_RECLAIM", T6),
            ("E4_RSI2_OVERSOLD", T6),
            ("D3_DOWNTREND_SUPPORT_LADDER", T4),
        ],
    ),
    (
        "D1_SETUPS_SPRING_V1",
        &[("E1_SPRING", T3), ("E2_FAILED_BREAKDOWN", T3)],
    ),
    ("D1_SETUPS_GAP_FILL_V1", &[("F3_GAPDOWN_RECLAIM", T6)]),
    (
        "D1_SETUPS_EVENT_V1",
        &[("F1_EPISODIC_PIVOT", T1), ("F2_POST_GAP_PULLBACK", T4)],
    ),
    // FLOW-1018 §1-2 (rule scan-setups.2026-10-18.8): one rule per new package.
    (
        "D1_SETUPS_STRUCTURE_PULLBACK_V1",
        &[
            ("C7_FIB_618_RETRACE", T4),
            ("C8_FVG_FILL", T4),
            ("D4_TRENDLINE_SUPPORT", T4),
        ],
    ),
    (
        "D1_SETUPS_EARLY_UPTREND_V1",
        &[("E5_EARLY_UPTREND_BOS", T2)],
    ),
    (
        "D1_SETUPS_ADVERSE_ABSORB_V1",
        &[("F4_ADVERSE_ABSORB_RECLAIM", T3)],
    ),
];

/// The pair `stock-data` adds with rule `scan-setups.2026-10-11.3` (§0).
const D3: (&str, Timing) = ("D3_DOWNTREND_SUPPORT_LADDER", T4);

/// `S04_SWING_BREAKOUT@1.5.0`'s guards (§4).
const S04_CAN_ARM: &str =
    "setup_arm AND (NOT setup_needs_rvol OR rvol_band == 'CONFIRMED' OR rvol_band == 'SOFT_ZONE')";
const S04_CAN_TRIGGER: &str = "setup_fire AND (NOT setup_needs_rvol OR (tick_rvol >= 2.0 AND session_turnover >= turnover_floor))";
/// `S04_SWING_BREAKOUT@1.4.0`'s guards.
const S04_1_4_0_CAN_ARM: &str =
    "level_respect AND (rvol_band == 'CONFIRMED' OR rvol_band == 'SOFT_ZONE')";
const S04_1_4_0_CAN_TRIGGER: &str =
    "resistance_break AND tick_rvol >= 2.0 AND session_turnover >= turnover_floor";

static S04_1_4_0: LazyLock<String> = LazyLock::new(|| {
    include_str!("../../../strategies/packages/S04_SWING_BREAKOUT/1.4.0/strategy.toml")
        .replace("\r\n", "\n")
});

/// The requirement a setup rule's policy makes its package declare.
const SETUPS_REQUIRED: &str = r#"[[data_contract.required]]
capability = "STRUCTURE.SETUPS"
max_staleness_ms = 35100000
authority = "REQUIRED"
trigger = "SCHEDULED"
"#;

/// The bars an M1 trigger reads (1.4.0's rule (S): 1 minute × 1.5).
const M1_REQUIRED: &str = r#"[[data_contract.required]]
capability = "OHLCV.M1"
timeframe = "M1"
warmup_bars = 1
max_staleness_ms = 90000
authority = "REQUIRED"
trigger = "EVENT"
"#;

fn setup_rules() -> Vec<DiscoveryRule> {
    DiscoveryRule::ALL
        .into_iter()
        .filter(|rule| rule.kind() == DiscoveryKind::Setups)
        .collect()
}

/// The contract's eight V1 rules (§2), in its order.
fn v1_rules() -> Vec<DiscoveryRule> {
    setup_rules()
        .into_iter()
        .filter(|rule| rule.id().ends_with("_V1"))
        .collect()
}

/// A rule's family: its id without the generation suffix (`D1_SETUPS_BREAKOUT`).
fn family(rule: DiscoveryRule) -> &'static str {
    rule.id()
        .rsplit_once('_')
        .map_or(rule.id(), |(head, _)| head)
}

/// Decision c (정민님 2026-10-12): each V2 rule and the one pair its V1 has and
/// it has not. D1 on T4 stays (the Shadow forward decides): no pullback V2.
const V2_DROPS: [(DiscoveryRule, DiscoveryRule, (&str, Timing)); 2] = [
    (
        DiscoveryRule::D1SetupsBreakoutV2,
        DiscoveryRule::D1SetupsBreakoutV1,
        ("A4_TIGHT_AFTER_MOVE", T2),
    ),
    (
        DiscoveryRule::D1SetupsSpringV2,
        DiscoveryRule::D1SetupsSpringV1,
        ("E2_FAILED_BREAKDOWN", T3),
    ),
];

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

/// `S04_SWING_BREAKOUT@1.4.0` moved onto the setup model (§2, §4) and pinned
/// to `rule`: the setup factory and its entry label, the §4 guards (1.5.0's
/// for the breakout rule, the kernel's alone for the others), no Family gate,
/// `STRUCTURE.SETUPS` required, the pairs' timing codes as
/// `entry_opportunities`, and the trigger TF `trigger` with ① on the same
/// series — 1.4.0's M15 × 3, or M1 × 45 (contract v1.2). The rest — the
/// `SWING_PM_V4` values, the §4-1 tranche and loss policies — is 1.4.0's.
fn setup_package(rule: DiscoveryRule, trigger: Timeframe) -> String {
    let codes: BTreeSet<&str> = rule
        .pairs()
        .iter()
        .map(|(_, timing)| timing.code())
        .collect();
    let quoted: Vec<String> = codes.iter().map(|code| format!("\"{code}\"")).collect();
    let (can_arm, can_trigger) = if matches!(
        rule,
        DiscoveryRule::D1SetupsBreakoutV1 | DiscoveryRule::D1SetupsBreakoutV2
    ) {
        (S04_CAN_ARM, S04_CAN_TRIGGER)
    } else {
        ("setup_arm", "setup_fire")
    };
    let mut source = S04_1_4_0.clone();
    for (prefix, line) in [
        ("version = \"1.4.0\"", "version = \"1.5.0\"".to_owned()),
        (
            "policy_ref = \"D1_BREAKOUT_DETECTORS_V1\"",
            format!("policy_ref = \"{}\"", rule.id()),
        ),
        (
            "policy_refs = ",
            "policy_refs = [\"SETUP_SCENARIO_FACTORY_V1\"]".to_owned(),
        ),
        (
            "entry_opportunities = ",
            format!("entry_opportunities = [{}]", quoted.join(", ")),
        ),
        ("entry = ", "entry = \"setup_entry_line\"".to_owned()),
        ("can_arm = ", format!("can_arm = \"{can_arm}\"")),
        (
            "can_trigger = ",
            format!("can_trigger = \"{can_trigger}\"\ninvalidate = \"setup_x_broken\""),
        ),
        ("eligible_families = ", String::new()),
    ] {
        source = replace_line(&source, prefix, &line);
    }
    let mut required = SETUPS_REQUIRED.to_owned();
    if trigger == Timeframe::M1 {
        for (prefix, line) in [
            ("trigger_tf = \"M15\"", "trigger_tf = \"M1\""),
            (
                "anticipatory_observation_tf = ",
                "anticipatory_observation_tf = \"M1\"",
            ),
            (
                "anticipatory_confirm_bars = ",
                "anticipatory_confirm_bars = 45",
            ),
        ] {
            source = replace_line(&source, prefix, line);
        }
        required.push_str(M1_REQUIRED);
    }
    let optional = "\n[[data_contract.optional]]";
    assert!(source.contains(optional), "1.4.0 declares optional data");
    source.replacen(optional, &format!("\n{required}{optional}"), 1)
}

fn context() -> CompileContext<'static> {
    CompileContext::builtin("0.1.0", "0.1.0", 1_758_400_000_000_000_000)
        .expect("the builtin registries build")
}

fn compiled(source: &str) -> CompiledPackage {
    compile(source, &context())
        .unwrap_or_else(|error| panic!("must compile: {} {error}", error.code()))
}

fn refusal(source: &str) -> CompileError {
    compile(source, &context()).expect_err("must be refused")
}

/// `(position, axis, expected, actual)` of a stage-6 incompatibility.
fn incompatible(source: &str) -> (String, String, String, String) {
    let error = refusal(source);
    assert_eq!(error.stage(), Stage::SemanticInvariants, "{error:?}");
    match error {
        CompileError::PolicyIncompatible {
            position,
            axis,
            expected,
            actual,
        } => (position, axis, expected, actual),
        other => panic!("expected POLICY_INCOMPATIBLE, got {other:?}"),
    }
}

// ------------------------------------------------------------ the partition

/// The eight V1 rules are the contract's table, and together they own the 33
/// runner pairs once each: every `stock-data` pair, and D3 on T4.
#[test]
fn eight_rules_partition_the_33_pairs() {
    let rules = v1_rules();
    assert_eq!(rules.len(), 11);
    for (rule, (id, pairs)) in rules.iter().zip(TABLE) {
        assert_eq!(rule.id(), id);
        assert_eq!(rule.pairs(), pairs, "{id}");
    }
    let mut owner: BTreeMap<(&str, Timing), &str> = BTreeMap::new();
    for rule in &rules {
        for &pair in rule.pairs() {
            assert!(
                owner.insert(pair, rule.id()).is_none(),
                "{pair:?} is listed twice"
            );
        }
    }
    assert_eq!(owner.len(), 38);
    for pair in SETUP_TIMINGS {
        assert!(owner.contains_key(&pair), "{pair:?} has no rule");
    }
    let listed: BTreeSet<(&str, Timing)> = SETUP_TIMINGS.into_iter().collect();
    for pair in owner.keys() {
        assert!(
            listed.contains(pair) || *pair == D3,
            "{pair:?} is no stock-data pair"
        );
    }
    assert!(DiscoveryRule::D1BreakoutDetectorsV1.pairs().is_empty());
}

/// Decision c (contract v1.14): each V2 rule is its V1 without one pair, in
/// V1's order, and the deployed set — the two V2 rules and the six other V1
/// rules — owns 31 pairs once each: the 33 but A4 on T2 and E2 on T3.
#[test]
fn the_v2_rules_drop_the_adverse_pairs_and_the_deployed_set_owns_31() {
    for (v2, v1, dropped) in V2_DROPS {
        let kept: Vec<(&str, Timing)> = v1
            .pairs()
            .iter()
            .copied()
            .filter(|pair| *pair != dropped)
            .collect();
        assert_eq!(
            kept.len() + 1,
            v1.pairs().len(),
            "{} has {dropped:?}",
            v1.id()
        );
        assert_eq!(v2.pairs(), kept.as_slice(), "{}", v2.id());
        assert_eq!(family(v2), family(v1));
        assert_eq!(v2.entry_archetype(), v1.entry_archetype(), "{}", v2.id());
        assert_eq!(
            v2.required_trigger_tf(),
            v1.required_trigger_tf(),
            "{}",
            v2.id()
        );
    }
    let replaced: BTreeSet<&str> = V2_DROPS.iter().map(|(_, v1, _)| v1.id()).collect();
    let active: Vec<DiscoveryRule> = setup_rules()
        .into_iter()
        .filter(|rule| !rule.id().ends_with("_V1") || !replaced.contains(rule.id()))
        .collect();
    assert_eq!(active.len(), 11);
    let mut owner: BTreeMap<(&str, Timing), &str> = BTreeMap::new();
    for rule in &active {
        for &pair in rule.pairs() {
            assert!(owner.insert(pair, rule.id()).is_none(), "{pair:?} twice");
        }
    }
    assert_eq!(owner.len(), 36);
    let dropped: BTreeSet<(&str, Timing)> = V2_DROPS.iter().map(|(_, _, pair)| *pair).collect();
    for pair in SETUP_TIMINGS {
        assert_eq!(
            owner.contains_key(&pair),
            !dropped.contains(&pair),
            "{pair:?}"
        );
    }
}

/// `stock-data`'s side of the 33 (§0, §7): rule `.3` lists D3 on T4, and C5
/// leaves observe-only. Red until STR-31 WP-A lands.
#[test]
fn d3_and_c5_are_rule_3s() {
    assert!(
        SETUP_TIMINGS.contains(&D3),
        "stock-data lists D3_DOWNTREND_SUPPORT_LADDER on T4"
    );
    assert_eq!(SETUP_TIMINGS.len(), 38, "rule .8 appends five pairs");
    assert!(
        !OBSERVE_ONLY.contains(&"C5_H2_PULLBACK"),
        "C5_H2_PULLBACK leaves observe-only"
    );
}

// --------------------------------------------------------------- the scopes

/// The intraday scopes (B v1, lead 46 2026-10-13): `M15_SETUP_<SETUP>_<Tn>` for a rule's `T2`
/// and `T4` pairs only, owned by the rule and read back to the pair; a `T3`/`T5`/`T6` pair has
/// none, and a daily scope is not an intraday one.
#[test]
fn intraday_scopes_are_the_t2_t4_pairs_only() {
    use stock_strategy::registry::policy::{M15_SETUP_SCOPE_PREFIX, M15_SETUP_TIMINGS};
    assert_eq!(M15_SETUP_SCOPE_PREFIX, "M15_SETUP_");
    let mut seen = 0;
    for rule in setup_rules() {
        for &(setup, timing) in rule.pairs() {
            let intraday = rule.m15_scope_of((setup, timing));
            if !M15_SETUP_TIMINGS.contains(&timing) {
                assert_eq!(intraday, None, "{setup} {timing:?}");
                continue;
            }
            seen += 1;
            let scope = intraday.expect("a T2/T4 pair has an intraday scope");
            assert_eq!(scope, format!("M15_SETUP_{setup}_{}", timing.short()));
            assert!(DiscoveryRule::is_m15_scope(&scope));
            assert!(!DiscoveryRule::is_m15_scope(
                &rule.scope_of((setup, timing)).expect("a daily scope")
            ));
            assert_eq!(rule.pair_of_scope(&scope), Some((setup, timing)));
            assert!(rule.owns_scope(&scope), "{scope}");
        }
    }
    assert!(seen > 0, "the setup rules hold T2/T4 pairs");
    // A T3 pair's would-be intraday scope reads back to nothing.
    for rule in setup_rules() {
        if let Some(&(setup, timing)) = rule.pairs().iter().find(|(_, t)| *t == T3) {
            let scope = format!("M15_SETUP_{setup}_{}", timing.short());
            assert_eq!(rule.pair_of_scope(&scope), None, "{scope}");
        }
    }
}

/// Every pair's scope is `D1_SETUP_<SETUP>_<Tn>` — its fact id upper-cased
/// behind the prefix — and maps back to that pair under its own rule only, or
/// under the other generation of its rule's family (V1 / V2, decision c) when
/// that one lists the pair too.
#[test]
fn scopes_round_trip() {
    assert_eq!(SETUP_SCOPE_PREFIX, "D1_SETUP_");
    for rule in setup_rules() {
        for &(setup, timing) in rule.pairs() {
            let scope = rule
                .scope_of((setup, timing))
                .expect("an own pair has a scope");
            assert_eq!(scope, format!("D1_SETUP_{setup}_{}", timing.short()));
            assert_eq!(
                scope
                    .strip_prefix(SETUP_SCOPE_PREFIX)
                    .map(str::to_ascii_lowercase),
                Some(fact_id(setup, timing))
            );
            assert_eq!(rule.pair_of_scope(&scope), Some((setup, timing)));
            assert!(rule.owns_scope(&scope), "{scope}");
            for other in DiscoveryRule::ALL {
                if other == rule {
                    continue;
                }
                let shares = other.kind() == DiscoveryKind::Setups
                    && family(other) == family(rule)
                    && other.pairs().contains(&(setup, timing));
                assert_eq!(
                    other.owns_scope(&scope),
                    shares,
                    "{} and {scope}",
                    other.id()
                );
                assert_eq!(
                    other.scope_of((setup, timing)).is_some(),
                    shares,
                    "{}",
                    other.id()
                );
                assert_eq!(
                    other.pair_of_scope(&scope).is_some(),
                    shares,
                    "{}",
                    other.id()
                );
            }
        }
    }
    // The contract's example (§2).
    assert_eq!(
        DiscoveryRule::D1SetupsBreakoutV1
            .scope_of(("A5_HIGH_TIGHT_FLAG", T3))
            .as_deref(),
        Some("D1_SETUP_A5_HIGH_TIGHT_FLAG_T3")
    );
    // A scope is matched whole, never split: a setup code may hold `_T`.
    let breakout = DiscoveryRule::D1SetupsBreakoutV1;
    assert_eq!(
        breakout.pair_of_scope("D1_SETUP_A4_TIGHT_AFTER_MOVE_T2"),
        Some(("A4_TIGHT_AFTER_MOVE", T2))
    );
    for scope in [
        "D1_SETUP_A4_TIGHT_AFTER_MOVE_T3",
        "D1_SETUP_A4_TIGHT_AFTER_MOVE",
        "D1_SETUP_A4_TIGHT_AFTER_MOVE_T2_",
        "D1_SETUP_A4_TIGHT_AFTER_MOVE_T2X",
        "D1_SETUP_A4_T2",
        "A4_TIGHT_AFTER_MOVE_T2",
        "d1_setup_a4_tight_after_move_t2",
        D1_BREAKOUT_SCOPE,
        "",
    ] {
        assert_eq!(breakout.pair_of_scope(scope), None, "{scope}");
        assert!(!breakout.owns_scope(scope), "{scope}");
    }
    // The breakout rule owns its one constant scope and no pair's.
    let detectors = DiscoveryRule::D1BreakoutDetectorsV1;
    assert!(detectors.owns_scope(D1_BREAKOUT_SCOPE));
    assert!(!detectors.owns_scope("D1_SETUP_A2_BOX_BREAKOUT_T2"));
    assert_eq!(detectors.scope_of(("A2_BOX_BREAKOUT", T2)), None);
    assert_eq!(detectors.pair_of_scope(D1_BREAKOUT_SCOPE), None);
}

// ------------------------------------------------- what a package declares

/// T1's opening range is read on M1 bars (§4), so a rule with a T1 pair
/// takes only a package triggering on M1; without T1 the package chooses
/// (contract v1.2: M15 for every package but S08).
#[test]
fn t1_requires_m1() {
    for rule in setup_rules() {
        let has_t1 = rule.pairs().iter().any(|&(_, timing)| timing == T1);
        assert_eq!(
            rule.required_trigger_tf(),
            has_t1.then_some(Timeframe::M1),
            "{}",
            rule.id()
        );
    }
    assert_eq!(
        DiscoveryRule::D1SetupsEventV1.required_trigger_tf(),
        Some(Timeframe::M1)
    );
    assert_eq!(
        DiscoveryRule::D1BreakoutDetectorsV1.required_trigger_tf(),
        None
    );
    compiled(&setup_package(
        DiscoveryRule::D1SetupsEventV1,
        Timeframe::M1,
    ));
    assert_eq!(
        incompatible(&setup_package(
            DiscoveryRule::D1SetupsEventV1,
            Timeframe::M15
        )),
        (
            "D1_SETUPS_EVENT_V1@1.0.0".to_owned(),
            "entry.trigger_tf".to_owned(),
            "M1".to_owned(),
            "M15".to_owned(),
        )
    );
    compiled(&setup_package(
        DiscoveryRule::D1SetupsPullbackV1,
        Timeframe::M15,
    ));
    compiled(&setup_package(
        DiscoveryRule::D1SetupsPullbackV1,
        Timeframe::M1,
    ));
}

/// Every setup rule compiles on the shared model (§2 "Shared by all 8"): the
/// setup factory, `SWING_PM_V4`, no Family gate, the setup facts required.
#[test]
fn every_setup_rule_compiles_on_the_shared_model() {
    for rule in setup_rules() {
        let trigger = rule.required_trigger_tf().unwrap_or(Timeframe::M15);
        let package = compiled(&setup_package(rule, trigger));
        let ir = &package.frozen.ir;
        assert_eq!(
            ir.discovery.policy_ref.as_ref().and_then(DiscoveryRule::of),
            Some(rule)
        );
        assert_eq!(ScenarioFactory::of(ir), Ok(ScenarioFactory::SetupV1));
        assert_eq!(ir.entry.eligible_families, FamilyGate::NotDeclared);
        assert_eq!(ir.entry.trigger_tf, trigger);
        assert_eq!(ir.policy_refs["SWING_PM_V4"].version, "1.0.0");
        let required: BTreeSet<&str> = ir
            .data_contract
            .required
            .iter()
            .map(|requirement| requirement.capability.as_str())
            .collect();
        for capability in rule.required_capabilities() {
            assert!(
                required.contains(capability.as_str()),
                "{} requires {capability}",
                rule.id()
            );
        }
    }
}

/// A setup package declares the setup facts its rule reads, no Family gate,
/// and the setup factory alone; the breakout rule does not take the setup
/// factory.
#[test]
fn a_setup_package_fits_its_rule() {
    let breakout = setup_package(DiscoveryRule::D1SetupsBreakoutV1, Timeframe::M15);
    compiled(&breakout);
    // Without STRUCTURE.SETUPS: CAPABILITY_CHECK, through the rule's policy.
    let undeclared = breakout.replacen(SETUPS_REQUIRED, "", 1);
    assert_ne!(undeclared, breakout);
    let error = refusal(&undeclared);
    assert_eq!(error.stage(), Stage::CapabilityCheck, "{error:?}");
    assert_eq!(
        error,
        CompileError::CapabilityMissingRequired {
            capability: "STRUCTURE.SETUPS (policy D1_SETUPS_BREAKOUT_V1)".to_owned(),
        }
    );
    // A Family gate could never pass: Family v0 classifies breakouts only.
    let gated = replace_line(
        &breakout,
        "trigger_tf = \"M15\"",
        "trigger_tf = \"M15\"\neligible_families = [\"F02_BREAKOUT_CONTINUATION\"]",
    );
    assert_eq!(
        incompatible(&gated),
        (
            "D1_SETUPS_BREAKOUT_V1@1.0.0".to_owned(),
            "entry.eligible_families".to_owned(),
            "NOT_DECLARED".to_owned(),
            "[F02_BREAKOUT_CONTINUATION]".to_owned(),
        )
    );
    // A swing factory reads no setup pair; two factories are one too many.
    let swing = breakout.replacen(
        "[\"SETUP_SCENARIO_FACTORY_V1\"]",
        "[\"SWING_SCENARIO_FACTORY_V2\"]",
        1,
    );
    assert_ne!(swing, breakout);
    assert_eq!(
        incompatible(&swing),
        (
            "D1_SETUPS_BREAKOUT_V1@1.0.0".to_owned(),
            "scenario.policy_refs".to_owned(),
            // STR-32 WP3: a setup rule takes either setup factory.
            "SETUP_SCENARIO_FACTORY_V1 or SETUP_SCENARIO_FACTORY_V2".to_owned(),
            "SWING_SCENARIO_FACTORY_V2@1.0.0".to_owned(),
        )
    );
    let both = breakout.replacen(
        "[\"SETUP_SCENARIO_FACTORY_V1\"]",
        "[\"SETUP_SCENARIO_FACTORY_V1\", \"SWING_SCENARIO_FACTORY_V2\"]",
        1,
    );
    assert_eq!(incompatible(&both).1, "scenario.policy_refs");
    // The breakout rule's candidates carry no setup pair.
    let setup_on_breakout = S04_1_4_0.replacen(
        "[\"SWING_SCENARIO_FACTORY_V2\"]",
        "[\"SETUP_SCENARIO_FACTORY_V1\"]",
        1,
    );
    assert_ne!(setup_on_breakout, *S04_1_4_0);
    assert_eq!(
        incompatible(&setup_on_breakout),
        (
            "D1_BREAKOUT_DETECTORS_V1@1.0.0".to_owned(),
            "scenario.policy_refs".to_owned(),
            "a factory other than SETUP_SCENARIO_FACTORY_V1".to_owned(),
            "SETUP_SCENARIO_FACTORY_V1@1.0.0".to_owned(),
        )
    );
}

/// The chase archetype of each rule (§2 "Chase (not T4)"): it replaces the
/// Family's for the setup packages. The retest rule's pairs are all T4,
/// whose resting limit never chases.
#[test]
fn entry_archetypes_follow_the_contract_table() {
    use EntryArchetype::{Breakout, Pullback, Recovery};
    for (rule, archetype, cap_bp) in [
        (DiscoveryRule::D1SetupsBreakoutV1, Breakout, 300),
        (DiscoveryRule::D1SetupsRetestV1, Pullback, 100),
        (DiscoveryRule::D1SetupsPullbackV1, Pullback, 100),
        (DiscoveryRule::D1SetupsTrendV1, Pullback, 100),
        (DiscoveryRule::D1SetupsValueV1, Pullback, 100),
        (DiscoveryRule::D1SetupsSpringV1, Recovery, 150),
        (DiscoveryRule::D1SetupsGapFillV1, Recovery, 150),
        (DiscoveryRule::D1SetupsEventV1, Breakout, 300),
        (DiscoveryRule::D1SetupsBreakoutV2, Breakout, 300),
        (DiscoveryRule::D1SetupsSpringV2, Recovery, 150),
        (DiscoveryRule::D1SetupsStructurePullbackV1, Pullback, 100),
        (DiscoveryRule::D1SetupsEarlyUptrendV1, Breakout, 300),
        (DiscoveryRule::D1SetupsAdverseAbsorbV1, Recovery, 150),
    ] {
        assert_eq!(rule.entry_archetype(), Some(archetype), "{}", rule.id());
        assert_eq!(archetype.cap_bp(), cap_bp);
    }
    assert!(
        DiscoveryRule::D1SetupsRetestV1
            .pairs()
            .iter()
            .all(|&(_, timing)| timing == T4)
    );
    assert_eq!(
        DiscoveryRule::D1BreakoutDetectorsV1.entry_archetype(),
        None,
        "the breakout package keeps its Family's cap"
    );
    assert_eq!(
        [Breakout.code(), Recovery.code(), Pullback.code()],
        ["BREAKOUT", "RECOVERY", "PULLBACK"]
    );
}

// ------------------------------------------------------- the 1.5.0 guards

fn entry(can_arm: &str, can_trigger: &str, invalidate: Option<&str>) -> NormalizedEntry {
    NormalizedEntry {
        can_arm: can_arm.to_owned(),
        can_trigger: can_trigger.to_owned(),
        invalidate: invalidate.map_or(InvalidationGuard::Absent, |expression| {
            InvalidationGuard::Expression(expression.to_owned())
        }),
        trigger_tf: Timeframe::M15,
        eligible_families: FamilyGate::NotDeclared,
        price_tf: None,
        confirm_tf: None,
        t4_hold: None,
        t4_hold_zone_atr_ppm: None,
        accel: None,
        stock_grades: None,
        d3_filter_markets: None,
    }
}

/// The guards compiled as a package declaring the D1 bars (every setup rule's, the lane the
/// setup kernels bind on — FIX-1021 §2-5), the M15 bars and the session activity would have them.
fn programs(entry: &NormalizedEntry) -> EntryPrograms {
    let registry = capability::builtin();
    let context = EvalContext {
        price_tf: None,
        trigger_tf: Timeframe::M15,
        registry: &registry,
        declared: BTreeSet::from([
            CapabilityId("OHLCV.D1".to_owned()),
            CapabilityId("OHLCV.M15".to_owned()),
            CapabilityId("SESSION.ACTIVITY".to_owned()),
        ]),
    };
    EntryPrograms::compile(entry, &context).expect("the guards compile")
}

fn flag(value: bool) -> InputSlot {
    InputSlot {
        value: Some(Value::Bool(value)),
        quality: Quality::Healthy,
    }
}

fn number(raw: i64, scale: u8) -> InputSlot {
    InputSlot {
        value: Some(Value::Number(Fixed::new(raw, scale).expect("scale"))),
        quality: Quality::Healthy,
    }
}

fn code(text: &str) -> InputSlot {
    InputSlot {
        value: Some(Value::Code(text.to_owned())),
        quality: Quality::Healthy,
    }
}

fn outcome(
    entry: &NormalizedEntry,
    programs: &EntryPrograms,
    slots: Vec<(&str, InputSlot)>,
) -> EntryOutcome {
    let input = EvalInput::new(slots).expect("input");
    evaluate_entry(entry, programs, &input)
        .expect("evaluates")
        .outcome()
}

/// The kernel's slots of one candidate; `needs_rvol` `None` = not supplied.
fn kernel(
    needs_rvol: Option<bool>,
    arm: bool,
    fire: bool,
    broken: bool,
) -> Vec<(&'static str, InputSlot)> {
    let mut slots = vec![
        ("setup_arm", flag(arm)),
        ("setup_fire", flag(fire)),
        ("setup_x_broken", flag(broken)),
    ];
    if let Some(needs) = needs_rvol {
        slots.push(("setup_needs_rvol", flag(needs)));
    }
    slots
}

/// Off T2, `NOT setup_needs_rvol` is `TRUE` and Kleene's `TRUE OR U` is
/// `TRUE`: with no RVOL fact at all the S04 1.5.0 guards read as the
/// kernel's arm and fire alone (§4). On T2 a missing RVOL holds the decision
/// open as under 1.4.0. A missing `setup_needs_rvol` holds every candidate
/// open, so the host supplies it `HEALTHY` from the pair's timing (STR-31
/// WP-D).
#[test]
fn s04_1_5_0_guards_never_wait_on_rvol_off_t2() {
    let s04 = entry(S04_CAN_ARM, S04_CAN_TRIGGER, Some("setup_x_broken"));
    let s04_programs = programs(&s04);
    let run = |slots| outcome(&s04, &s04_programs, slots);
    assert_eq!(
        run(kernel(Some(false), true, true, false)),
        EntryOutcome::Triggered
    );
    assert_eq!(
        run(kernel(Some(false), true, false, false)),
        EntryOutcome::Armed
    );
    assert_eq!(
        run(kernel(Some(false), false, true, false)),
        EntryOutcome::Inert
    );
    assert_eq!(
        run(kernel(Some(false), true, true, true)),
        EntryOutcome::Invalidated
    );
    assert_eq!(
        run(kernel(Some(true), true, true, false)),
        EntryOutcome::Undecidable
    );
    let mut confirmed = kernel(Some(true), true, true, false);
    confirmed.extend([
        ("rvol_band", code("CONFIRMED")),
        ("tick_rvol", number(20, 1)),
        ("session_turnover", number(9_000, 0)),
        ("turnover_floor", number(5_000, 0)),
    ]);
    assert_eq!(run(confirmed), EntryOutcome::Triggered);
    assert_eq!(
        run(kernel(None, true, true, false)),
        EntryOutcome::Undecidable
    );
    // The other seven packages' guards read the kernel alone.
    let plain = entry("setup_arm", "setup_fire", Some("setup_x_broken"));
    let plain_programs = programs(&plain);
    assert_eq!(
        outcome(&plain, &plain_programs, kernel(None, true, true, false)),
        EntryOutcome::Triggered
    );
    assert_eq!(
        outcome(&plain, &plain_programs, kernel(None, false, true, false)),
        EntryOutcome::Inert
    );
}

/// On T2 (`setup_needs_rvol` = `TRUE`) the S04 1.5.0 guards are 1.4.0's with
/// `setup_arm`/`setup_fire` for `level_respect`/`resistance_break`: the same
/// three-valued verdicts for every combination of the kernel's flags and the
/// RVOL facts, present or missing (`FALSE OR x` is `x` in Kleene logic).
#[test]
fn on_t2_the_s04_1_5_0_guards_are_1_4_0_s() {
    let new = entry(S04_CAN_ARM, S04_CAN_TRIGGER, None);
    let old = entry(S04_1_4_0_CAN_ARM, S04_1_4_0_CAN_TRIGGER, None);
    let (new_programs, old_programs) = (programs(&new), programs(&old));
    let kind = |verdict: &Verdict| match verdict {
        Verdict::True => 'T',
        Verdict::False => 'F',
        Verdict::Undecidable(_) => 'U',
    };
    let mut cases = Vec::new();
    for arm in [false, true] {
        for fire in [false, true] {
            for band in [None, Some("CONFIRMED"), Some("SOFT_ZONE"), Some("WEAK")] {
                // tick_rvol × 10.
                for rvol in [None, Some(19), Some(20), Some(35)] {
                    // Against a floor of 5,000.
                    for turnover in [None, Some(4_999), Some(5_000)] {
                        cases.push((arm, fire, band, rvol, turnover));
                    }
                }
            }
        }
    }
    assert_eq!(cases.len(), 2 * 2 * 4 * 4 * 3);
    for (arm, fire, band, rvol, turnover) in cases {
        let mut facts: Vec<(&str, InputSlot)> = Vec::new();
        if let Some(band) = band {
            facts.push(("rvol_band", code(band)));
        }
        if let Some(rvol) = rvol {
            facts.push(("tick_rvol", number(rvol, 1)));
        }
        if let Some(turnover) = turnover {
            facts.push(("session_turnover", number(turnover, 0)));
            facts.push(("turnover_floor", number(5_000, 0)));
        }
        let mut new_slots = vec![
            ("setup_arm", flag(arm)),
            ("setup_fire", flag(fire)),
            ("setup_needs_rvol", flag(true)),
        ];
        new_slots.extend(facts.clone());
        let mut old_slots = vec![
            ("level_respect", flag(arm)),
            ("resistance_break", flag(fire)),
        ];
        old_slots.extend(facts);
        let decide = |entry: &NormalizedEntry,
                      programs: &EntryPrograms,
                      slots: Vec<(&str, InputSlot)>| {
            let decision = evaluate_entry(entry, programs, &EvalInput::new(slots).expect("input"))
                .expect("evaluates");
            (
                kind(decision.can_arm()),
                kind(decision.can_trigger()),
                decision.outcome(),
            )
        };
        assert_eq!(
            decide(&new, &new_programs, new_slots),
            decide(&old, &old_programs, old_slots),
            "{arm} {fire} {band:?} {rvol:?} {turnover:?}"
        );
    }
}
