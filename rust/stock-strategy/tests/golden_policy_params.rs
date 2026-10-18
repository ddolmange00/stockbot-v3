//! Golden tests for the closed `position_policy` / `exit_policy` grammars
//! (`src/policy_params.rs`) and the policy definitions that carry them
//! (`src/registry/policy.rs`).
//!
//! The four axes of `plan/impl/IMP-CODE-RULES.md` §11:
//!
//! * **happy path** — the declared-only S04 and ACC packages read to their
//!   declared values, the rest of each grammar comes from the pinned
//!   definition, and the IR holds every key;
//! * **boundary** — every range at its last accepted value and its first
//!   refused one, the cross-key rules on both sides, precision at the sixth
//!   decimal (fourth for a percent);
//! * **malformed / missing** — unknown keys, wrong types, codes outside the
//!   vocabulary, a pin whose definition has no grammar, every pairing outside
//!   the compatibility table, registrations whose grammar does not fit — all
//!   refused; the schema-valid documents the compiler refuses are the
//!   `x-compiler-refusals` of `strategy_package.v1.json`;
//! * **restart / duplicate** — the IR reading equals the stage-6 reading, one
//!   meaning is one fingerprint whatever its spelling, and the artifacts are
//!   pinned by digest.
//!
//! Variants are edits of the declared-only fixtures through `toml::Table`, so
//! each one changes exactly the value it names.

use std::sync::LazyLock;

use sha2::{Digest, Sha256};
use stock_domain::capital::CapitalPolicy;
use stock_strategy::error::{CompileError, Stage};
use stock_strategy::ir::{CompileContext, CompiledPackage, RawPackage};
use stock_strategy::policy_params::{
    AccPmParams, ExitPriority, ExitRung, PPM, PolicyGrammar, PolicyReading, PositionGrammar,
    PositionPolicyParams, SellInput, StopRule, SwingPmParams, Tp1Anchor, TrancheCatchup,
    resolved_policy_reading,
};
use stock_strategy::registry::policy::{
    self, BUILTIN_VERSION, PolicyKind, PolicyRef, PolicyRegistry, PolicyRegistryError, PolicySpec,
    Tier,
};
use stock_strategy::resolve::resolve_refs;
use stock_strategy::schema::schema_validate;
use stock_strategy::{
    compile, compile_and_lower, exit_policy_priority, parse::parse, position_policy_params,
};
use toml::Value;

// ----------------------------------------------------------------- fixtures

/// `include_str!` embeds the checkout's bytes, which may be CRLF.
fn lf(source: &str) -> String {
    source.replace("\r\n", "\n")
}

static S04: LazyLock<String> = LazyLock::new(|| {
    lf(include_str!(
        "fixtures/accept/S04_SWING_BREAKOUT_declared_only.toml"
    ))
});
static ACC: LazyLock<String> = LazyLock::new(|| {
    lf(include_str!(
        "fixtures/accept/ACC_HIDDEN_GEM_declared_only.toml"
    ))
});
/// The canonical packages: their position and exit sections are the ones the
/// declared-only fixtures carry, and their exit orders are the reference lists.
static S04_CANONICAL: LazyLock<String> = LazyLock::new(|| {
    lf(include_str!(
        "../../../strategies/packages/S04_SWING_BREAKOUT/1.0.0/strategy.toml"
    ))
});
static ACC_CANONICAL: LazyLock<String> = LazyLock::new(|| {
    lf(include_str!(
        "../../../strategies/packages/ACC_HIDDEN_GEM/1.0.0/strategy.toml"
    ))
});

const PM: &str = "position_policy";
const EXIT: &str = "exit_policy";

fn context() -> CompileContext<'static> {
    CompileContext::builtin("0.1.0", "0.1.0", 1_758_400_000_000_000_000)
        .expect("the builtin registries build")
}

fn compiled(source: &str) -> CompiledPackage {
    compile(source, &context())
        .unwrap_or_else(|error| panic!("variant must compile: {} {error}", error.code()))
}

/// A refusal, which must be stage 6's.
fn refuse(source: &str) -> CompileError {
    let error = compile(source, &context()).expect_err("variant must be refused");
    assert_eq!(error.stage(), Stage::SemanticInvariants, "{error:?}");
    error
}

/// `(key, value, constraint)` of a `POLICY_PARAM_INVALID` refusal.
fn invalid(source: &str) -> (String, String, String) {
    match refuse(source) {
        CompileError::PolicyParamInvalid {
            key,
            value,
            constraint,
            ..
        } => (key, value, constraint),
        other => panic!("expected POLICY_PARAM_INVALID, got {other:?}"),
    }
}

fn swing(source: &str) -> SwingPmParams {
    match position_policy_params(&compiled(source).frozen.ir) {
        Ok(PositionPolicyParams::Swing(params)) => params,
        other => panic!("expected swing parameters, got {other:?}"),
    }
}

fn accumulate(source: &str) -> AccPmParams {
    match position_policy_params(&compiled(source).frozen.ir) {
        Ok(PositionPolicyParams::Accumulate(params)) => params,
        other => panic!("expected ACCUMULATE parameters, got {other:?}"),
    }
}

/// `source` with `edit` applied to its parsed document.
fn edited(source: &str, edit: impl FnOnce(&mut toml::Table)) -> String {
    let mut document: toml::Table = source.parse().expect("fixture must parse");
    edit(&mut document);
    toml::to_string(&document).expect("the edited document must serialize")
}

fn section<'a>(document: &'a mut toml::Table, name: &str) -> &'a mut toml::Table {
    document
        .get_mut(name)
        .and_then(Value::as_table_mut)
        .unwrap_or_else(|| panic!("section {name}"))
}

/// `source` with `[name].key = value`.
fn set(source: &str, name: &str, key: &str, value: Value) -> String {
    edited(source, |document| {
        section(document, name).insert(key.to_owned(), value);
    })
}

/// `source` without `[name].key`.
fn unset(source: &str, name: &str, key: &str) -> String {
    edited(source, |document| {
        assert!(
            section(document, name).remove(key).is_some(),
            "{name}.{key} is in the fixture"
        );
    })
}

/// `source` with `[name]` holding only `version` and `policy_ref`.
fn bare(source: &str, name: &str) -> String {
    edited(source, |document| {
        section(document, name).retain(|key, _| key == "version" || key == "policy_ref");
    })
}

fn codes(items: &[&str]) -> Value {
    Value::Array(
        items
            .iter()
            .map(|item| Value::String((*item).to_owned()))
            .collect(),
    )
}

fn f(number: f64) -> Value {
    Value::Float(number)
}

fn i(number: i64) -> Value {
    Value::Integer(number)
}

fn s(text: &str) -> Value {
    Value::String(text.to_owned())
}

fn order(grammar: ExitPriority) -> Vec<&'static str> {
    grammar.order().iter().map(|rung| rung.code()).collect()
}

/// Every swing value in reading order, for whole-struct comparisons.
fn swing_values(params: &SwingPmParams) -> Vec<String> {
    vec![
        params.tp1_r_ppm().to_string(),
        params.tp1_fraction_ppm().to_string(),
        params.tp2_r_ppm().to_string(),
        params.tp2_fraction_ppm().to_string(),
        params.trail_r_ppm().to_string(),
        params.chandelier_atr_ppm().to_string(),
        params.stop_rule().code().to_owned(),
        params.breakeven_fallback_mfe_r_ppm().to_string(),
        params.time_stop_stall_bars().to_string(),
        params.holding_limit_trading_days().to_string(),
        params.giveback_arm_r_ppm().to_string(),
        params.giveback_frac_ppm().to_string(),
        params.structure_arm_r_ppm().to_string(),
        params.structure_stop_below_ppm().to_string(),
        params.breakeven_lock_r_ppm().to_string(),
        params.runner_structure_buffer_atr_mult_ppm().to_string(),
        params.reverse_signal_min_mfe_r_ppm().to_string(),
        params.reverse_signal_min_axes().to_string(),
        params.time_stop_min_mfe_r_ppm().to_string(),
        params.trail_defer_danger_r_ppm().to_string(),
        params.tp1_anchor().code().to_owned(),
    ]
}

/// The eleven values `SWING_PM_V1@1.0.0` supplies for the keys a package's
/// §3-2b row does not name (`src/registry/policy.rs`, one source per value).
const SWING_POLICY_DEFAULTS: [&str; 11] = [
    "1000000",    // giveback_arm_r 1.0R
    "400000",     // giveback_frac 40 %
    "500000",     // structure_arm_r 0.5R
    "1000",       // structure_stop_below 0.1 %
    "0",          // breakeven_lock_r: the entry itself
    "300000",     // runner_structure_buffer_atr_mult 0.3 ATR
    "500000",     // reverse_signal_min_mfe_r 0.5R
    "2",          // reverse_signal_min_axes
    "500000",     // time_stop_min_mfe_r 0.5R
    "350000",     // trail_defer_danger_r 0.35R
    "r_multiple", // tp1_anchor
];

// ----------------------------------------------------------- happy path

/// S04 declares its §3-2b row and the §7-1 rules it states, ACC the §7-2
/// sentences — the canonical packages' own sections, verbatim. The rest of the
/// swing grid comes from the pinned definition, and the IR holds all of it.
#[test]
fn the_declared_packages_read_to_their_declared_values() {
    for (declared, canonical) in [(&*S04, &*S04_CANONICAL), (&*ACC, &*ACC_CANONICAL)] {
        let declared: toml::Table = declared.parse().expect("fixture parses");
        let canonical: toml::Table = canonical.parse().expect("canonical package parses");
        for name in [PM, EXIT] {
            assert_eq!(declared[name], canonical[name], "{name}");
        }
    }

    let s04 = swing(&S04);
    let mut expected: Vec<String> = [
        "1000000",    // tp1_r 1.0R
        "250000",     // tp1_fraction 25 %
        "3000000",    // tp2_r 3.0R
        "330000",     // tp2_fraction 33 %
        "2000000",    // trail_r 2.0R
        "3000000",    // chandelier_atr 3.0
        "RAISE_ONLY", // stop_rule
        "750000",     // breakeven_fallback_mfe_r 0.75R
        "5",          // time_stop_stall_bars
        "60",         // holding_limit_trading_days
    ]
    .map(str::to_owned)
    .to_vec();
    expected.extend(SWING_POLICY_DEFAULTS.map(str::to_owned));
    assert_eq!(swing_values(&s04), expected);
    assert_eq!(s04.stop_rule(), StopRule::RaiseOnly);
    assert_eq!(s04.tp1_anchor(), Tp1Anchor::RMultiple);

    let acc = accumulate(&ACC);
    assert_eq!(acc.stop_rule(), StopRule::NoStop);
    assert_eq!(acc.review_days(), 90);
    assert_eq!(acc.hard_review_months(), 12);
    assert_eq!(acc.trim_growth_threshold_ppm(), 150_000);
    assert_eq!(acc.trim_to_ppm(), 100_000);
    assert_eq!(
        acc.forbidden_sell_inputs(),
        &[SellInput::PortfolioRank, SellInput::AvgPrice]
    );
    assert_eq!(acc.deferred_tranche_catchup(), TrancheCatchup::NoneReplan);

    assert_eq!(
        exit_policy_priority(&compiled(&S04).frozen.ir),
        Ok(ExitPriority::StructureFirst)
    );
    assert_eq!(
        exit_policy_priority(&compiled(&ACC).frozen.ir),
        Ok(ExitPriority::Accumulate)
    );
}

/// Stage 7 writes every key of the grammar into the IR: the declared value, or
/// the pinned default. A package that omits a key and one that declares its
/// default are two packages with one meaning — the same expanded IR body, the
/// same parameters, the same fingerprint, two package hashes.
#[test]
fn the_ir_holds_every_key_of_the_grammar() {
    let ir = compiled(&S04).frozen.ir;
    let keys: Vec<&str> = ir
        .position_policy
        .body
        .keys()
        .map(String::as_str)
        .filter(|key| *key != "policy_ref")
        .collect();
    assert_eq!(keys.len(), 21, "{keys:?}");
    // Declared keys keep their authored value; the rest are the definition's.
    assert_eq!(ir.position_policy.body["tp1_fraction"], f(0.25));
    assert_eq!(ir.position_policy.body["giveback_frac"], f(0.4));
    assert_eq!(ir.position_policy.body["tp1_anchor"], s("r_multiple"));
    let exit_keys: Vec<&str> = ir.exit_policy.body.keys().map(String::as_str).collect();
    assert_eq!(exit_keys, ["policy_ref", "priority_order"]);

    // A bare body is the whole definition.
    let bare_s04 = compiled(&bare(&S04, PM));
    let defaults = match position_policy_params(&bare_s04.frozen.ir) {
        Ok(PositionPolicyParams::Swing(params)) => params,
        other => panic!("{other:?}"),
    };
    let mut expected: Vec<String> = [
        "1000000",    // tp1_r §7-1 +1.0R
        "400000",     // tp1_fraction §7-1 40 %
        "2000000",    // tp2_r §7-1 +2.0R
        "500000",     // tp2_fraction §7-1 잔여 50 %
        "1000000",    // trail_r §7-1 고정 1.0R
        "3000000",    // chandelier_atr §7-1 3.0 × ATR
        "RAISE_ONLY", // stop_rule
        "750000",     // breakeven_fallback_mfe_r §7-1 0.75R
        "5",          // time_stop_stall_bars §7-1
        "60",         // holding_limit_trading_days §7-1
    ]
    .map(str::to_owned)
    .to_vec();
    expected.extend(SWING_POLICY_DEFAULTS.map(str::to_owned));
    assert_eq!(swing_values(&defaults), expected);
    let bare_acc = compiled(&bare(&ACC, PM));
    assert_eq!(
        position_policy_params(&bare_acc.frozen.ir),
        position_policy_params(&compiled(&ACC).frozen.ir),
        "the ACC package declares exactly the §7-2 defaults"
    );
    let no_order = compiled(&unset(&S04, EXIT, "priority_order"));
    assert_eq!(
        no_order.frozen.ir.exit_policy.body,
        compiled(&S04).frozen.ir.exit_policy.body,
        "an omitted order expands to the canonical one"
    );

    // Omitted and declared-as-default: one meaning, two packages.
    let omitted = compiled(&unset(&S04, PM, "tp1_r"));
    let explicit = compiled(&set(&S04, PM, "tp1_r", f(1.0)));
    assert_eq!(
        omitted.frozen.ir.position_policy.body,
        explicit.frozen.ir.position_policy.body
    );
    assert_eq!(omitted.fingerprint, explicit.fingerprint);
    assert_ne!(omitted.package_hash, explicit.package_hash);
}

/// Every position and exit definition the builtin library holds carries a
/// grammar of its kind and defaults that read under it; no other definition
/// carries one.
#[test]
fn every_builtin_position_and_exit_definition_carries_its_grammar() {
    let library = policy::builtin();
    let mut governed: Vec<(&str, PolicyGrammar)> = Vec::new();
    for spec in library.specs.values() {
        match spec.kind() {
            PolicyKind::Position | PolicyKind::Exit => {
                let grammar = spec
                    .grammar
                    .expect("a position or exit definition has a grammar");
                assert_eq!(grammar.kind(), spec.kind(), "{}", spec.id());
                let mut keys: Vec<&str> = spec.defaults.keys().map(String::as_str).collect();
                keys.sort_unstable();
                let mut closed = grammar.keys().to_vec();
                closed.sort_unstable();
                assert_eq!(keys, closed, "{}: a default for every key", spec.id());
                // Re-registering runs the same check `register` applies.
                let mut fresh = PolicyRegistry::default();
                fresh
                    .register(spec.clone())
                    .expect("the builtin defaults read");
                governed.push((spec.id(), grammar));
            }
            _ => {
                assert!(spec.grammar.is_none(), "{}", spec.id());
                assert!(spec.defaults.is_empty(), "{}", spec.id());
            }
        }
    }
    governed.sort_unstable_by_key(|(id, _)| *id);
    assert_eq!(
        governed,
        [
            ("ACC_EXIT_V1", PolicyGrammar::Exit(ExitPriority::Accumulate)),
            (
                "ACC_PM_V1",
                PolicyGrammar::Position(PositionGrammar::Accumulate)
            ),
            (
                "STRUCTURE_FIRST_V1",
                PolicyGrammar::Exit(ExitPriority::StructureFirst)
            ),
            // STR-28 (owner 2026-10-06): the exit order without holding-time and
            // take-profit rungs.
            (
                "STRUCTURE_LADDER_V1",
                PolicyGrammar::Exit(ExitPriority::StructureLadder)
            ),
            (
                "SWING_PM_V1",
                PolicyGrammar::Position(PositionGrammar::Swing)
            ),
            (
                "SWING_PM_V2",
                PolicyGrammar::Position(PositionGrammar::SwingV2)
            ),
            // STR-27 (intended): the §4-1 invalidation model's policy.
            (
                "SWING_PM_V3",
                PolicyGrammar::Position(PositionGrammar::SwingV3)
            ),
            // STR-28: the structural stop ladder and structural pyramiding.
            (
                "SWING_PM_V4",
                PolicyGrammar::Position(PositionGrammar::SwingLadder)
            ),
            // STR-31 v1.15 (정민님 2026-10-12): V4 with one ladder profile.
            (
                "SWING_PM_V5",
                PolicyGrammar::Position(PositionGrammar::SwingLadderProfile)
            ),
            // FLOW-1018 §1-9 (the V6 package round): V5 with the profile's shape only.
            (
                "SWING_PM_V6",
                PolicyGrammar::Position(PositionGrammar::SwingLadderShape)
            ),
        ]
    );
}

/// The codes are the canonical packages' and `stock-position`'s spellings, and
/// each exit order is the one the canonical package lists.
#[test]
fn the_codes_and_orders_are_the_canonical_spelling() {
    assert_eq!(
        (
            StopRule::RaiseOnly.code(),
            StopRule::NoStop.code(),
            SellInput::PortfolioRank.code(),
            SellInput::AvgPrice.code(),
            TrancheCatchup::NoneReplan.code(),
            Tp1Anchor::RMultiple.code(),
            Tp1Anchor::StructureTarget.code(),
        ),
        (
            "RAISE_ONLY",
            "NONE",
            "PORTFOLIO_RANK",
            "AVG_PRICE",
            "NONE_REPLAN",
            "r_multiple",
            "structure_target"
        )
    );
    for (canonical, grammar) in [
        (&*S04_CANONICAL, ExitPriority::StructureFirst),
        (&*ACC_CANONICAL, ExitPriority::Accumulate),
    ] {
        let document: toml::Table = canonical.parse().expect("canonical package parses");
        let listed: Vec<&str> = document[EXIT]["priority_order"]
            .as_array()
            .expect("an array")
            .iter()
            .map(|item| item.as_str().expect("a code"))
            .collect();
        assert_eq!(listed, order(grammar));
    }
    assert_eq!(ExitPriority::StructureFirst.order().len(), 14);
    assert_eq!(
        ExitPriority::Accumulate.order(),
        [
            ExitRung::ThesisBreak,
            ExitRung::ExitThesisTarget,
            ExitRung::ReviewExpiredAndRankExit,
            ExitRung::HardReview12M,
        ]
    );
}

// ---------------------------------------------------------------- exactness

/// Values are integers of millionths, read from the decimal the author wrote;
/// stage 8's re-spelling of `_r` / `_pct` values reads the same.
#[test]
fn values_are_exact_integers() {
    let fraction = |value: Value| swing(&set(&S04, PM, "tp1_fraction", value));
    assert_eq!(fraction(f(0.1)).tp1_fraction_ppm(), 100_000);
    assert_eq!(fraction(f(0.33)).tp1_fraction_ppm(), 330_000);
    assert_eq!(fraction(f(0.000_001)).tp1_fraction_ppm(), 1);
    assert_eq!(fraction(f(0.123_456)).tp1_fraction_ppm(), 123_456);

    // An integer R is re-spelled as a float by stage 8 and reads the same.
    let integral = compiled(&set(&S04, PM, "tp1_r", i(2)));
    assert_eq!(integral.frozen.ir.position_policy.body["tp1_r"], f(2.0));
    match position_policy_params(&integral.frozen.ir) {
        Ok(PositionPolicyParams::Swing(params)) => assert_eq!(params.tp1_r_ppm(), 2 * PPM),
        other => panic!("{other:?}"),
    }

    // A percent reads as millionths of one; the ACC integer 15 is a float in
    // the IR and still 150 000.
    assert_eq!(
        compiled(&ACC).frozen.ir.position_policy.body["trim_growth_threshold_pct"],
        f(15.0)
    );
    let percent = |value: Value| accumulate(&set(&ACC, PM, "trim_to_pct", value));
    assert_eq!(percent(f(12.5)).trim_to_ppm(), 125_000);
    assert_eq!(percent(f(0.0001)).trim_to_ppm(), 1);
    assert_eq!(percent(i(100)).trim_to_ppm(), PPM);
}

// ----------------------------------------------------------------- boundary

/// `(key, last accepted, first refused, the refusal's constraint)` for every
/// numeric swing key, on the S04 package.
const SWING_BOUNDS: [(&str, f64, f64, &str); 18] = [
    ("tp1_r", 2.999_999, 10.000_001, "0 < value <= 10"),
    ("tp2_r", 10.0, 10.000_001, "0 < value <= 10"),
    ("tp1_fraction", 0.999_999, 1.0, "0 < value < 1"),
    ("tp2_fraction", 1.0, 1.000_001, "0 < value <= 1"),
    ("trail_r", 10.0, 10.000_001, "0 < value <= 10"),
    ("chandelier_atr", 10.0, 10.000_001, "0 < value <= 10"),
    (
        "breakeven_fallback_mfe_r",
        10.0,
        10.000_001,
        "0 < value <= 10",
    ),
    ("giveback_arm_r", 10.0, 10.000_001, "0 < value <= 10"),
    ("giveback_frac", 0.999_999, 1.0, "0 < value < 1"),
    ("structure_arm_r", 10.0, 10.000_001, "0 < value <= 10"),
    ("structure_stop_below", 0.08, 0.080_001, "0 < value <= 0.08"),
    ("breakeven_lock_r", 0.0, -0.000_001, "0 <= value <= 10"),
    (
        "runner_structure_buffer_atr_mult",
        10.0,
        10.000_001,
        "0 < value <= 10",
    ),
    (
        "reverse_signal_min_mfe_r",
        10.0,
        10.000_001,
        "0 < value <= 10",
    ),
    ("time_stop_min_mfe_r", 10.0, 10.000_001, "0 < value <= 10"),
    ("trail_defer_danger_r", 10.0, 10.000_001, "0 < value <= 10"),
    ("time_stop_min_mfe_r", 0.000_001, 0.0, "0 < value <= 10"),
    (
        "reverse_signal_min_mfe_r",
        0.000_001,
        0.0,
        "0 < value <= 10",
    ),
];

/// Every range at its last accepted value and at the first refused one. A zero
/// that would switch a rung off is refused, and so is a distance past the
/// ceiling that keeps it reachable.
#[test]
fn ranges_accept_their_last_value_and_refuse_the_next() {
    for (key, last, first, constraint) in SWING_BOUNDS {
        let accepted = compile(&set(&S04, PM, key, f(last)), &context());
        assert!(accepted.is_ok(), "{key} = {last}: {:?}", accepted.err());
        let (got, _, got_constraint) = invalid(&set(&S04, PM, key, f(first)));
        assert_eq!(
            (got.as_str(), got_constraint.as_str()),
            (key, constraint),
            "{key} = {first}"
        );
    }
    // Every other R, ATR and fraction key refuses zero.
    for key in [
        "tp1_r",
        "tp2_r",
        "tp1_fraction",
        "tp2_fraction",
        "trail_r",
        "chandelier_atr",
        "breakeven_fallback_mfe_r",
        "giveback_arm_r",
        "giveback_frac",
        "structure_arm_r",
        "structure_stop_below",
        "runner_structure_buffer_atr_mult",
        "trail_defer_danger_r",
    ] {
        let (got, _, _) = invalid(&set(&S04, PM, key, f(0.0)));
        assert_eq!(got, key);
    }
    // Counts.
    for (key, last, first, constraint) in [
        ("time_stop_stall_bars", 100, 101, "1 <= value <= 100"),
        ("time_stop_stall_bars", 1, 0, "1 <= value <= 100"),
        ("holding_limit_trading_days", 250, 251, "1 <= value <= 250"),
        ("reverse_signal_min_axes", 4, 5, "1 <= value <= 4"),
        ("reverse_signal_min_axes", 1, 0, "1 <= value <= 4"),
    ] {
        assert!(
            compile(&set(&S04, PM, key, i(last)), &context()).is_ok(),
            "{key}"
        );
        let (got, _, got_constraint) = invalid(&set(&S04, PM, key, i(first)));
        assert_eq!((got.as_str(), got_constraint.as_str()), (key, constraint));
    }
    for (key, last, first, constraint) in [
        ("review_days", 365, 366, "1 <= value <= 365"),
        ("review_days", 1, 0, "1 <= value <= 365"),
        ("hard_review_months", 12, 13, "= 12"),
        ("hard_review_months", 12, 11, "= 12"),
    ] {
        assert!(
            compile(&set(&ACC, PM, key, i(last)), &context()).is_ok(),
            "{key}"
        );
        let (got, _, got_constraint) = invalid(&set(&ACC, PM, key, i(first)));
        assert_eq!((got.as_str(), got_constraint.as_str()), (key, constraint));
    }
    // Percents, at four decimals.
    assert_eq!(
        accumulate(&set(&ACC, PM, "trim_to_pct", f(100.0))).trim_to_ppm(),
        PPM
    );
    for (value, constraint) in [
        (f(100.0001), "0 < value <= 100"),
        (f(0.0), "0 < value <= 100"),
        (f(0.000_01), "at most 4 decimal places"),
    ] {
        let (_, _, got) = invalid(&set(&ACC, PM, "trim_to_pct", value));
        assert_eq!(got, constraint);
    }
    assert_eq!(
        accumulate(&set(&ACC, PM, "trim_growth_threshold_pct", i(500))).trim_growth_threshold_ppm(),
        5 * PPM
    );
    let (_, _, got) = invalid(&set(
        &ACC,
        PM,
        "trim_growth_threshold_pct",
        f(429_496.729_6),
    ));
    assert_eq!(got, "0 < value <= 429496.7295");
    // Precision and type.
    let (_, _, got) = invalid(&set(&S04, PM, "tp1_r", f(0.123_456_7)));
    assert_eq!(got, "at most 6 decimal places");
    for wrong in [s("1.0"), Value::Boolean(true)] {
        let (_, _, got) = invalid(&set(&S04, PM, "tp1_r", wrong));
        assert_eq!(got, "type = number");
    }
    let (_, _, got) = invalid(&set(&S04, PM, "time_stop_stall_bars", f(5.0)));
    assert_eq!(got, "type = integer");
}

/// The cross-key rules on both sides: an ordered ladder, a lock below its arm.
#[test]
fn the_cross_key_rules_hold_on_both_sides() {
    // tp2_r must exceed tp1_r (S04: tp2_r = 3.0).
    assert!(compile(&set(&S04, PM, "tp1_r", f(2.999_999)), &context()).is_ok());
    let (key, value, constraint) = invalid(&set(&S04, PM, "tp1_r", f(3.0)));
    assert_eq!(
        (key.as_str(), value.as_str(), constraint.as_str()),
        ("tp2_r", "3", "> tp1_r (3)")
    );
    // An omitted tp2_r is the definition's 2.0R, and the rule reads the merge.
    let (key, _, constraint) = invalid(&set(&unset(&S04, PM, "tp2_r"), PM, "tp1_r", f(2.0)));
    assert_eq!(
        (key.as_str(), constraint.as_str()),
        ("tp2_r", "> tp1_r (2)")
    );
    // breakeven_lock_r must stay below breakeven_fallback_mfe_r (S04: 0.75).
    assert!(compile(&set(&S04, PM, "breakeven_lock_r", f(0.749_999)), &context()).is_ok());
    let (key, _, constraint) = invalid(&set(&S04, PM, "breakeven_lock_r", f(0.75)));
    assert_eq!(
        (key.as_str(), constraint.as_str()),
        ("breakeven_lock_r", "< breakeven_fallback_mfe_r (0.75)")
    );
}

/// The one-value keys admit their value and refuse every other.
#[test]
fn the_one_value_keys_admit_their_value_only() {
    for (source, key, other, constraint) in [
        (&*S04, "stop_rule", "WIDEN_FREELY", "one of RAISE_ONLY"),
        (&*S04, "stop_rule", "NONE", "one of RAISE_ONLY"),
        (&*ACC, "stop_rule", "RAISE_ONLY", "one of NONE"),
        (
            &*ACC,
            "deferred_tranche_catchup",
            "CATCH_UP",
            "one of NONE_REPLAN",
        ),
        (
            &*S04,
            "tp1_anchor",
            "R_MULTIPLE",
            "one of r_multiple, structure_target",
        ),
    ] {
        let (got, _, got_constraint) = invalid(&set(source, PM, key, s(other)));
        assert_eq!((got.as_str(), got_constraint.as_str()), (key, constraint));
    }
    assert_eq!(
        swing(&set(&S04, PM, "tp1_anchor", s("structure_target"))).tp1_anchor(),
        Tp1Anchor::StructureTarget
    );
    let (_, _, got) = invalid(&set(&S04, PM, "stop_rule", i(1)));
    assert_eq!(got, "type = string");
}

/// `forbidden_sell_inputs` is the full set, in any order, each input once.
#[test]
fn the_forbidden_sell_inputs_are_all_of_them() {
    let key = "forbidden_sell_inputs";
    let reversed = accumulate(&set(&ACC, PM, key, codes(&["AVG_PRICE", "PORTFOLIO_RANK"])));
    assert_eq!(
        reversed.forbidden_sell_inputs(),
        &[SellInput::PortfolioRank, SellInput::AvgPrice]
    );
    let every = "every forbidden input: PORTFOLIO_RANK, AVG_PRICE";
    for (value, expected_key, constraint) in [
        (codes(&["PORTFOLIO_RANK"]), key, every),
        (codes(&[]), key, every),
        (
            codes(&["PORTFOLIO_RANK", "PORTFOLIO_RANK"]),
            "forbidden_sell_inputs[1]",
            "uniqueItems = true",
        ),
        (
            codes(&["PORTFOLIO_RANK", "SECTOR_WEIGHT"]),
            "forbidden_sell_inputs[1]",
            "one of PORTFOLIO_RANK, AVG_PRICE",
        ),
        (
            Value::Array(vec![s("PORTFOLIO_RANK"), i(1)]),
            "forbidden_sell_inputs[1]",
            "type = string",
        ),
        (s("AVG_PRICE"), key, "type = array"),
    ] {
        let (got_key, _, got) = invalid(&set(&ACC, PM, key, value));
        assert_eq!((got_key.as_str(), got.as_str()), (expected_key, constraint));
    }
}

// ------------------------------------------------------------------ refusals

/// A key the pinned grammar does not declare is refused, the first in key
/// order; a `*_policy_ref` the resolver pinned is no exception.
#[test]
fn unknown_keys_are_refused_per_policy() {
    let unknown = |source: &str| match refuse(source) {
        CompileError::PolicyParamUnknown {
            section,
            policy,
            key,
        } => (section, policy, key),
        other => panic!("expected POLICY_PARAM_UNKNOWN, got {other:?}"),
    };
    let swing_pin = "SWING_PM_V1@1.0.0";
    let acc_pin = "ACC_PM_V1@1.0.0";
    let cases: Vec<(String, (&str, &str, &str))> = vec![
        (set(&S04, PM, "tp3_r", f(5.0)), (PM, swing_pin, "tp3_r")),
        (
            set(&S04, PM, "review_days", i(90)),
            (PM, swing_pin, "review_days"),
        ),
        (
            set(&ACC, PM, "chandelier_atr", f(3.0)),
            (PM, acc_pin, "chandelier_atr"),
        ),
        (
            set(&ACC, PM, "giveback_frac", f(0.4)),
            (PM, acc_pin, "giveback_frac"),
        ),
        (
            set(&S04, PM, "extra_policy_ref", s("SWING_PM_V1")),
            (PM, swing_pin, "extra_policy_ref"),
        ),
        (
            set(&S04, EXIT, "tie_break", s("FIFO")),
            (EXIT, "STRUCTURE_FIRST_V1@1.0.0", "tie_break"),
        ),
        (
            set(&set(&S04, PM, "zeta_r", f(1.0)), PM, "alpha_r", f(1.0)),
            (PM, swing_pin, "alpha_r"),
        ),
    ];
    for (source, (section, policy, key)) in cases {
        assert_eq!(
            unknown(&source),
            (section.to_owned(), policy.to_owned(), key.to_owned())
        );
    }
}

/// `priority_order` is the canonical order, entry for entry.
#[test]
fn exit_orders_must_be_canonical() {
    let canonical = order(ExitPriority::StructureFirst);
    let mismatch = |source: &str| match refuse(source) {
        CompileError::ExitPriorityMismatch {
            policy,
            expected,
            actual,
        } => (policy, expected, actual),
        other => panic!("expected EXIT_PRIORITY_MISMATCH, got {other:?}"),
    };
    let mut swapped = canonical.clone();
    swapped.swap(7, 8);
    let mut short = canonical.clone();
    short.pop();
    let mut long = canonical.clone();
    long.push("TIME_STOP");
    for actual in [swapped, short, long, order(ExitPriority::Accumulate)] {
        let (policy, expected, got) = mismatch(&set(&S04, EXIT, "priority_order", codes(&actual)));
        assert_eq!(policy, "STRUCTURE_FIRST_V1@1.0.0");
        assert_eq!(expected, canonical);
        assert_eq!(got, actual);
    }
    let (policy, expected, _) = mismatch(&set(&ACC, EXIT, "priority_order", codes(&canonical)));
    assert_eq!(policy, "ACC_EXIT_V1@1.0.0");
    assert_eq!(expected, order(ExitPriority::Accumulate));

    let (key, _, constraint) = invalid(&set(&S04, EXIT, "priority_order", s("EXITED")));
    assert_eq!(
        (key.as_str(), constraint.as_str()),
        ("priority_order", "type = array")
    );
}

/// The compatibility table: each position grammar with its capital kind, stop
/// coordinate and exit grammar, and every other pairing refused on the first
/// axis that disagrees (review reproductions (a)–(d) and their mirrors).
#[test]
fn the_compatibility_table_refuses_every_other_pairing() {
    let incompatible = |source: &str| match refuse(source) {
        CompileError::PolicyIncompatible {
            position,
            axis,
            expected,
            actual,
        } => (position, axis, expected, actual),
        other => panic!("expected POLICY_INCOMPATIBLE, got {other:?}"),
    };
    let target_weight = |source: &str| {
        edited(source, |document| {
            let mut capital = toml::Table::new();
            capital.insert("kind".to_owned(), s("TARGET_WEIGHT"));
            capital.insert("target_weight_bps".to_owned(), i(1_000));
            capital.insert("accumulation_plan_ref".to_owned(), s("EQUAL_12_TRANCHE_V1"));
            document.insert("capital_policy".to_owned(), Value::Table(capital));
        })
    };
    let risk_based = |source: &str| {
        edited(source, |document| {
            let mut capital = toml::Table::new();
            capital.insert("kind".to_owned(), s("RISK_BASED"));
            capital.insert("risk_budget_policy_ref".to_owned(), s("NAV_RISK_0P5PCT_V1"));
            capital.insert("tranche_policy_ref".to_owned(), s("SWING_3_TRANCHE_V1"));
            capital.insert(
                "loss_definition_ref".to_owned(),
                s("STRUCTURAL_INVALIDATION_V1"),
            );
            document.insert("capital_policy".to_owned(), Value::Table(capital));
        })
    };
    let stop = |source: &str, value: &str| {
        edited(source, |document| {
            section(section(document, "scenario"), "coordinates")
                .insert("stop".to_owned(), s(value));
        })
    };
    // The swing body without its R-unit keys, so the TARGET_WEIGHT case
    // reaches the table instead of the earlier R-unit refusal.
    let swing_without_r = edited(&S04, |document| {
        section(document, PM).retain(|key, _| !key.ends_with("_r"));
    });
    let swing = "SWING_PM_V1@1.0.0";
    let acc = "ACC_PM_V1@1.0.0";
    /// `(position pin, axis, expected, actual)` of the refusal.
    type Refusal<'a> = (&'a str, &'a str, &'a str, &'a str);
    let cases: Vec<(&str, String, Refusal<'_>)> = vec![
        (
            "(a) swing management with the ACCUMULATE exit",
            set(
                &unset(&S04, EXIT, "priority_order"),
                EXIT,
                "policy_ref",
                s("ACC_EXIT_V1"),
            ),
            (
                swing,
                "exit_policy.policy_ref",
                "STRUCTURE_FIRST",
                "ACC_EXIT_V1@1.0.0 (ACCUMULATE_EXIT)",
            ),
        ),
        (
            "(b) ACCUMULATE management with the swing exit",
            set(
                &unset(&ACC, EXIT, "priority_order"),
                EXIT,
                "policy_ref",
                s("STRUCTURE_FIRST_V1"),
            ),
            (
                acc,
                "exit_policy.policy_ref",
                "ACCUMULATE_EXIT",
                "STRUCTURE_FIRST_V1@1.0.0 (STRUCTURE_FIRST)",
            ),
        ),
        (
            "(c) swing management under TARGET_WEIGHT",
            target_weight(&swing_without_r),
            (swing, "capital_policy.kind", "RISK_BASED", "TARGET_WEIGHT"),
        ),
        (
            "(d) swing management without a price stop",
            stop(&S04, "NONE"),
            (swing, "scenario.coordinates.stop", "declared", "NONE"),
        ),
        (
            "ACCUMULATE management under RISK_BASED",
            risk_based(&ACC),
            (acc, "capital_policy.kind", "TARGET_WEIGHT", "RISK_BASED"),
        ),
        (
            "ACCUMULATE management with a price stop",
            stop(&ACC, "plan_floor"),
            (acc, "scenario.coordinates.stop", "NONE", "declared"),
        ),
    ];
    for (case, source, (position, axis, expected, actual)) in cases {
        assert_eq!(
            incompatible(&source),
            (
                position.to_owned(),
                axis.to_owned(),
                expected.to_owned(),
                actual.to_owned()
            ),
            "{case}"
        );
    }
    // With its R-unit keys the swing body under TARGET_WEIGHT is refused one
    // rule earlier, for the keys themselves.
    assert_eq!(
        refuse(&target_weight(&S04)).code(),
        "TARGET_WEIGHT_WITH_R_UNIT_FIELD"
    );
    assert_eq!(
        refuse(&stop(&S04, "NONE")).code(),
        "POLICY_INCOMPATIBLE",
        "the code the table raises"
    );
}

/// A pin whose definition has no grammar is refused rather than read as "no
/// parameters"; a definition registered with one is read under it — a Tier B
/// policy is a registration, and its defaults reach the IR.
#[test]
fn the_grammar_comes_from_the_registered_definition() {
    let spec = |id: &str, version: &str, kind: PolicyKind, grammar: Option<PolicyGrammar>| {
        let mut defaults = toml::Table::new();
        if let Some(PolicyGrammar::Position(PositionGrammar::Swing)) = grammar {
            defaults = policy::builtin()
                .get("SWING_PM_V1", BUILTIN_VERSION)
                .expect("builtin")
                .defaults
                .clone();
            defaults.insert("tp2_fraction".to_owned(), f(0.6));
        }
        PolicySpec {
            reference: PolicyRef::new(id, version, kind),
            dependencies: Vec::new(),
            defaults,
            required_capabilities: Vec::new(),
            features: Vec::new(),
            tier: Tier::B,
            grammar,
        }
    };
    let without_tp2_fraction = unset(&S04, PM, "tp2_fraction");

    // A newer version without a grammar: resolved, never compiled.
    let mut bare_version = policy::builtin();
    bare_version
        .register(spec("SWING_PM_V1", "1.1.0", PolicyKind::Position, None))
        .expect("registers");
    let ctx = CompileContext {
        policies: &bare_version,
        ..context()
    };
    match compile(&S04, &ctx) {
        Err(CompileError::PolicyParamInvalid {
            section,
            key,
            value,
            constraint,
        }) => {
            assert_eq!(
                (section.as_str(), key.as_str(), value.as_str()),
                (PM, "policy_ref", "SWING_PM_V1")
            );
            assert_eq!(
                constraint,
                "resolves to SWING_PM_V1@1.1.0, whose definition has no position grammar"
            );
        }
        other => panic!("expected POLICY_PARAM_INVALID, got {other:?}"),
    }
    // The exact pin of the grammar'd version still compiles there.
    let pinned = set(&S04, PM, "policy_ref", s("SWING_PM_V1@1.0.0"));
    assert!(compile(&pinned, &ctx).is_ok());
    let exitless = set(
        &unset(&pinned, EXIT, "priority_order"),
        EXIT,
        "policy_ref",
        s("MY_EXIT_V1"),
    );
    let mut with_exit = bare_version.clone();
    with_exit
        .register(spec("MY_EXIT_V1", "1.0.0", PolicyKind::Exit, None))
        .expect("registers");
    let ctx_exit = CompileContext {
        policies: &with_exit,
        ..context()
    };
    let error = compile(&exitless, &ctx_exit).expect_err("no exit grammar");
    assert_eq!(error.code(), "POLICY_PARAM_INVALID");
    assert!(
        error
            .to_string()
            .contains("resolves to MY_EXIT_V1@1.0.0, whose definition has no exit grammar"),
        "{error}"
    );

    // A newer version with the swing grammar and another default is read
    // under it: the package that omits the key gets the new default, in the IR.
    let mut republished = policy::builtin();
    republished
        .register(spec(
            "SWING_PM_V1",
            "1.1.0",
            PolicyKind::Position,
            Some(PolicyGrammar::Position(PositionGrammar::Swing)),
        ))
        .expect("a definition whose defaults read registers");
    let ctx_new = CompileContext {
        policies: &republished,
        ..context()
    };
    let compiled_new = compile(&without_tp2_fraction, &ctx_new).expect("compiles");
    assert_eq!(
        compiled_new.frozen.ir.policy_refs["SWING_PM_V1"].version,
        "1.1.0"
    );
    assert_eq!(
        compiled_new.frozen.ir.position_policy.body["tp2_fraction"],
        f(0.6)
    );
    match position_policy_params(&compiled_new.frozen.ir) {
        Ok(PositionPolicyParams::Swing(params)) => {
            assert_eq!(params.tp2_fraction_ppm(), 600_000);
        }
        other => panic!("{other:?}"),
    }
}

/// `register` refuses a grammar that does not fit the definition: the wrong
/// kind, a missing or unknown default, a default outside its range, a
/// `policy_ref` among the defaults.
#[test]
fn registration_refuses_a_grammar_that_does_not_fit() {
    let builtin = policy::builtin();
    let swing = builtin
        .get("SWING_PM_V1", BUILTIN_VERSION)
        .expect("builtin")
        .clone();
    let variant = |edit: &dyn Fn(&mut PolicySpec)| {
        let mut spec = swing.clone();
        spec.reference.version = "1.1.0".to_owned();
        edit(&mut spec);
        let mut registry = PolicyRegistry::default();
        registry.register(spec)
    };
    let refused = |result: Result<(), PolicyRegistryError>| match result {
        Err(PolicyRegistryError::InvalidGrammar {
            id,
            version,
            reason,
        }) => {
            assert_eq!((id.as_str(), version.as_str()), ("SWING_PM_V1", "1.1.0"));
            reason
        }
        other => panic!("expected InvalidGrammar, got {other:?}"),
    };
    assert!(variant(&|_| {}).is_ok(), "the builtin definition registers");
    assert_eq!(
        refused(variant(&|spec| {
            spec.grammar = Some(PolicyGrammar::Exit(ExitPriority::StructureFirst));
        })),
        "a EXIT grammar on a POSITION policy"
    );
    assert!(
        refused(variant(&|spec| {
            spec.defaults.remove("giveback_frac");
        }))
        .contains("defaults.giveback_frac = ")
    );
    assert!(
        refused(variant(&|spec| {
            spec.defaults.insert("tp3_r".to_owned(), f(5.0));
        }))
        .contains("tp3_r is not a parameter of SWING_PM_V1@1.1.0")
    );
    assert!(
        refused(variant(&|spec| {
            spec.defaults
                .insert("holding_limit_trading_days".to_owned(), i(9_999));
        }))
        .contains("1 <= value <= 250")
    );
    assert_eq!(
        refused(variant(&|spec| {
            spec.defaults
                .insert("policy_ref".to_owned(), s("SWING_PM_V1"));
        })),
        "defaults name a policy_ref"
    );
}

/// The exit body names its policy; without it there is no grammar to read.
#[test]
fn an_exit_body_needs_its_policy_ref() {
    let (key, value, constraint) = invalid(&unset(&S04, EXIT, "policy_ref"));
    assert_eq!(
        (key.as_str(), value.as_str(), constraint.as_str()),
        (
            "policy_ref",
            "",
            "required: policy_ref selects the closed grammar"
        )
    );
}

/// Stage 6 reports in a fixed order: the position owner, the grammars, the
/// execution semantics.
#[test]
fn the_grammar_is_checked_between_the_owner_and_the_execution_semantics() {
    let bad_grammar = set(&S04, PM, "tp3_r", f(5.0));
    let both = set(
        &bad_grammar,
        "execution_requirements",
        "order_types",
        codes(&["ICEBERG_TWAP"]),
    );
    assert_eq!(refuse(&both).code(), "POLICY_PARAM_UNKNOWN");
    let versionless = edited(&bad_grammar, |document| {
        section(document, PM).insert("version".to_owned(), s(" "));
    });
    assert_eq!(refuse(&versionless), CompileError::MissingPmOwner);
}

// ------------------------------------------------------------ IR reading

/// What stage 6 read from the source over the pinned defaults is what the IR
/// readers read from the expanded IR — for the declared packages, for a bare
/// body, and for a package that spells a value another way.
#[test]
fn the_stage_six_reading_is_the_ir_reading() {
    let cases = [
        S04.clone(),
        ACC.clone(),
        bare(&S04, PM),
        bare(&ACC, PM),
        set(&S04, PM, "tp1_r", i(1)),
        unset(&S04, EXIT, "priority_order"),
    ];
    for source in cases {
        let parsed = parse(&source).expect("parses");
        let raw: RawPackage = schema_validate(&parsed).expect("schema-valid");
        let resolved = resolve_refs(raw, &policy::builtin()).expect("resolves");
        let stage_six: PolicyReading = resolved_policy_reading(&resolved).expect("stage 6 reads");
        let ir = compiled(&source).frozen.ir;
        assert_eq!(position_policy_params(&ir), Ok(stage_six.position));
        assert_eq!(exit_policy_priority(&ir), Ok(stage_six.exit));
    }
}

/// An IR that did not come from `compile` gets stage 6's diagnostics, and the
/// readers fill nothing in.
#[test]
fn an_ir_that_did_not_come_from_compile_is_refused() {
    let s04 = compiled(&S04).frozen.ir;

    let mut missing = s04.clone();
    missing.position_policy.body.remove("giveback_frac");
    assert_eq!(
        position_policy_params(&missing),
        Err(CompileError::PolicyParamInvalid {
            section: PM.to_owned(),
            key: "giveback_frac".to_owned(),
            value: String::new(),
            constraint: "required".to_owned(),
        })
    );
    let mut unknown = s04.clone();
    unknown
        .position_policy
        .body
        .insert("tp3_r".to_owned(), f(5.0));
    assert_eq!(
        position_policy_params(&unknown).unwrap_err().code(),
        "POLICY_PARAM_UNKNOWN"
    );
    let mut unpinned = s04.clone();
    unpinned.policy_refs.remove("SWING_PM_V1");
    assert!(
        position_policy_params(&unpinned)
            .unwrap_err()
            .to_string()
            .contains("not pinned in policy_refs")
    );
    let mut non_finite = s04.clone();
    non_finite
        .position_policy
        .body
        .insert("tp1_fraction".to_owned(), f(f64::NAN));
    assert!(
        position_policy_params(&non_finite)
            .unwrap_err()
            .to_string()
            .ends_with("(finite)")
    );
    let mut no_order = s04.clone();
    no_order.exit_policy.body.remove("priority_order");
    assert_eq!(
        exit_policy_priority(&no_order).unwrap_err().to_string(),
        "invalid policy parameter exit_policy.priority_order =  (required)"
    );
    let mut reordered = s04.clone();
    let mut swapped = order(ExitPriority::StructureFirst);
    swapped.swap(0, 1);
    reordered
        .exit_policy
        .body
        .insert("priority_order".to_owned(), codes(&swapped));
    assert!(
        exit_policy_priority(&reordered)
            .unwrap_err()
            .to_string()
            .ends_with("(a canonical exit order)")
    );
    // The body's stop rule names the grammar it is read under.
    let mut unnamed = s04.clone();
    unnamed
        .position_policy
        .body
        .insert("stop_rule".to_owned(), s("WIDEN_FREELY"));
    assert!(
        position_policy_params(&unnamed)
            .unwrap_err()
            .to_string()
            .ends_with("(one of RAISE_ONLY, NONE)")
    );
    // A capital policy the IR carries does not change what the body reads.
    let mut target_weight = s04;
    target_weight.capital_policy =
        CapitalPolicy::target_weight(1_000, "EQUAL_12_TRANCHE_V1").expect("capital policy");
    assert!(position_policy_params(&target_weight).is_ok());
}

// ------------------------------------------------------------ fingerprint

/// The PM parameters are a meaning axis: another TP1 fraction is another
/// fingerprint; another spelling of the same value is the same one.
#[test]
fn the_fingerprint_carries_the_pm_parameters() {
    let original = compiled(&S04);
    let fraction = compiled(&set(&S04, PM, "tp1_fraction", f(0.4)));
    assert_ne!(original.fingerprint, fraction.fingerprint);
    assert_ne!(
        original.abi.pm_policy_version,
        fraction.abi.pm_policy_version
    );
    let policy_default = compiled(&set(&S04, PM, "giveback_frac", f(0.3)));
    assert_ne!(original.fingerprint, policy_default.fingerprint);

    let respelled = compiled(&set(&S04, PM, "tp1_r", i(1)));
    assert_eq!(original.fingerprint, respelled.fingerprint);
    assert_ne!(original.package_hash, respelled.package_hash);

    let (pinned, digest) = original
        .abi
        .pm_policy_version
        .split_once('#')
        .expect("a parameter digest");
    assert_eq!(pinned, "1.0.0+SWING_PM_V1@1.0.0");
    assert_eq!(digest.len(), 64);
}

// ------------------------------------------------------------ artifacts

/// The artifacts of both declared-only packages, pinned by digest.
///
/// These values moved on purpose when S8 D closed the position and exit
/// grammars (2026-09-24): stage 7 now writes every key of the pinned grammar
/// into the IR, and the fingerprint's PM axis digests the expanded parameters.
/// S04 omits eleven swing keys, so its normalized IR, `ir_hash` and every
/// artifact moved; ACC already declares all seven of its keys and the
/// canonical order, so its normalized IR did not, and its fingerprint,
/// `spkg.pb`, `spkg.json` and manifest (`ir_hash`) moved through the PM axis
/// alone. Neither package hash moved: its inputs, the canonical source and the
/// frozen dependency pins, are unchanged. No package had been deployed under
/// the earlier digests (`data/state` holds none).
#[test]
fn the_artifacts_are_pinned_by_digest() {
    let digest = |bytes: &[u8]| hex::encode(Sha256::digest(bytes));
    for (source, expected) in [
        (
            &*S04,
            [
                "2f2d1bef3643e87d12ae84f0a4752f9e142aa2e9db54507997b031ee1e5672b9",
                "5f8d7e9c9d0b0d6d55e360b0912047f58ccd06877e2ebf8b48e4746e89e070dc",
                "42c0d32dd28b172bae951634a4cba6b159cb28611d4444072608d7d0d5f752f8",
                "e2375d9c75c2b06d60b0767c56d94603e8bf287bf3a38b3e31766929d1cb27fe",
                "6055de8ad031a3d8f27ea940c95a8271f17188c8a3e95e292fa4dc4a95fa3f88",
                "f9db51ac67921fb5cb9826dc211f99310bbdf465d88d2839a351eb28e3ec6491",
            ],
        ),
        (
            &*ACC,
            [
                "e91aa983cde8a12fa2dd791783aa1776ed149a9358fd9882ceab726a26d7c065",
                "db3cea4f8142ff5512ac9c689d3fad2460353bd7d2a4ef7ecd002c363a5f5701",
                "694d1a6c15bdff83f63ae04ee6e40729592430f752f2604d3006827741ab8019",
                "ea951fe000cec4c26fb82475fd66b7105a0b2716e90a4199fd5b338943f118b9",
                "b30a73b0b1fba1df3418da1824a8dd4a25eb13f1f336c55ed332d99c7601dfd2",
                "be9f0f87ce16dd1f7e3dcea1373efe94776fc843683f34bb9b75ac858db2edc4",
            ],
        ),
    ] {
        let (compiled, artifacts) = compile_and_lower(source, &context()).expect("compiles");
        let got = [
            compiled.package_hash.clone(),
            compiled.fingerprint.clone(),
            digest(&artifacts.spkg_pb),
            digest(artifacts.spkg_json.as_bytes()),
            digest(artifacts.manifest_json.as_bytes()),
            digest(artifacts.normalized_ir_json.as_bytes()),
        ];
        assert_eq!(got, expected);
    }
}

// ------------------------------------------------------ conformance fixtures

macro_rules! grammar_rejects {
    ($($name:literal),+ $(,)?) => {
        [$(($name, include_str!(concat!("fixtures/grammar_reject/", $name, ".toml")))),+]
    };
}

/// The schema-valid documents the compiler refuses: the
/// `x-compiler-refusals` of `compiler_closed_policy_section`.
const GRAMMAR_REJECTS: [(&str, &str); 6] = grammar_rejects![
    "compat_accumulate_under_risk_based",
    "compat_swing_with_accumulate_exit",
    "exit_priority_reordered",
    "position_ladder_inverted",
    "position_stop_rule_widen",
    "position_unknown_key",
];

const PACKAGE_SCHEMA: &str = include_str!("../../../strategies/schema/strategy_package.v1.json");

/// Each listed fixture passes the schema layer (stage 2, equivalent to the
/// JSON Schema) and is refused at `SEMANTIC_INVARIANTS` with the code its
/// first line names; the schema's list is this list; the template they share
/// compiles once its one defect is removed.
#[test]
fn the_compiler_refusals_pass_the_schema_and_fail_the_grammar() {
    let schema: serde_json::Value = serde_json::from_str(PACKAGE_SCHEMA).expect("schema is JSON");
    let listed: Vec<&str> =
        schema["$defs"]["compiler_closed_policy_section"]["x-compiler-refusals"]
            .as_array()
            .expect("a list")
            .iter()
            .map(|name| name.as_str().expect("a name"))
            .collect();
    let names: Vec<&str> = GRAMMAR_REJECTS.iter().map(|(name, _)| *name).collect();
    assert_eq!(listed, names);

    for (name, source) in GRAMMAR_REJECTS {
        let source = lf(source);
        let expected = source
            .lines()
            .next()
            .and_then(|line| line.strip_prefix("# expect: "))
            .unwrap_or_else(|| panic!("{name}: first line names the code"))
            .trim()
            .to_owned();
        let parsed = parse(&source).unwrap_or_else(|error| panic!("{name}: {error}"));
        schema_validate(&parsed).unwrap_or_else(|error| panic!("{name}: schema {error}"));
        let error = compile(&source, &context()).expect_err(name);
        assert_eq!(error.code(), expected, "{name}: {error:?}");
        assert_eq!(error.stage(), Stage::SemanticInvariants, "{name}");
    }

    let template = lf(GRAMMAR_REJECTS[5].1).replace("tp3_r = 5.0\n", "");
    assert!(compile(&template, &context()).is_ok());
}
