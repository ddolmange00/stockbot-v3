//! Golden: `SWING_PM_V4` and `STRUCTURE_LADDER_V1` in the compiler, and the
//! package `S04_SWING_BREAKOUT@1.4.0` that declares them (`STRATEGY.md` §7,
//! owner 2026-10-06, PLAN STR-28).
//!
//! * **happy path** — 1.4.0 compiles to the ladder grammar with its declared
//!   values and the exit order without holding-time or take-profit rungs;
//! * **boundary** — the new ranges at their edges (pivot bars, size ratio ≤ ½,
//!   the intraday series);
//! * **malformed** — a take-profit or holding key under `SWING_PM_V4`, the
//!   earlier exit order with the ladder, the ladder without the §4-1 model;
//! * **version pin** — 1.0.0–1.2.0 keep the content addresses
//!   `golden_pm_v2.rs` pins (the new builtins move no old package).

use std::sync::LazyLock;

use stock_domain::arrow_schema::Timeframe;
use stock_strategy::compile;
use stock_strategy::error::{CompileError, Stage};
use stock_strategy::ir::{CompileContext, CompiledPackage};
use stock_strategy::policy_params::{
    ExitPriority, PositionGrammar, PositionPolicyParams, SwingLadderParams,
};
use stock_strategy::{exit_policy_priority, position_policy_params};

fn lf(source: &str) -> String {
    source.replace("\r\n", "\n")
}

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

/// `golden_pm_v2.rs`'s pin of 1.2.0.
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

fn ladder(package: &CompiledPackage) -> SwingLadderParams {
    match position_policy_params(&package.frozen.ir) {
        Ok(PositionPolicyParams::Ladder(params)) => params,
        other => panic!("expected ladder parameters, got {other:?}"),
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

/// `source` with `line` inserted after the line starting `after`.
fn with_line_after(source: &str, after: &str, line: &str) -> String {
    let mut out = Vec::new();
    let mut found = false;
    for current in source.lines() {
        out.push(current.to_owned());
        if !found && current.starts_with(after) {
            out.push(line.to_owned());
            found = true;
        }
    }
    assert!(found, "{after} is declared");
    out.join("\n") + "\n"
}

fn refusal(source: &str) -> CompileError {
    compile(source, &context()).expect_err("must be refused")
}

#[test]
fn s04_1_4_0_declares_the_structural_ladder() {
    let package = compiled(&S04_1_4_0);
    let ir = &package.frozen.ir;
    assert_eq!(ir.identity.version, "1.4.0");
    assert_eq!(ir.position_policy.version, "4.0.0");
    assert_eq!(ir.policy_refs["SWING_PM_V4"].version, "1.0.0");
    assert_eq!(ir.policy_refs["STRUCTURE_LADDER_V1"].version, "1.0.0");
    assert_eq!(
        exit_policy_priority(ir).expect("exit order"),
        ExitPriority::StructureLadder
    );
    let params = ladder(&package);
    assert_eq!(
        PositionPolicyParams::Ladder(params).grammar(),
        PositionGrammar::SwingLadder
    );
    assert_eq!(params.pivot_bars(), 2);
    assert_eq!(params.cushion_atr_ppm(), 300_000);
    assert_eq!(params.intraday_tf(), Timeframe::H1);
    assert_eq!(params.breakeven_fallback_mfe_r_ppm(), 1_500_000);
    assert_eq!(params.breakeven_cost_bps(), 30);
    assert_eq!(params.pyramid_overheat_atr_ppm(), 3_000_000);
    assert_eq!(params.pyramid_max_adds(), 3);
    assert_eq!(params.pyramid_size_ratio_ppm(), 500_000);
    // The §4-1 model is 1.3.0's, value for value.
    let v3_old = match position_policy_params(&compiled(&S04_1_3_0).frozen.ir) {
        Ok(PositionPolicyParams::Swing(params)) => *params.v3().expect("1.3.0 is V3"),
        other => panic!("{other:?}"),
    };
    assert_eq!(*params.v3(), v3_old);
    assert_eq!(
        PositionPolicyParams::Ladder(params).invalidation_model(),
        Some(&v3_old)
    );
    assert!(
        PositionPolicyParams::Ladder(params)
            .canonical_text()
            .starts_with("SWING_PM_V4;stop_rule=RAISE_ONLY;"),
        "the fingerprint text names the grammar"
    );
}

#[test]
fn the_ladder_order_has_no_holding_time_or_take_profit_rung() {
    let codes: Vec<&str> = ExitPriority::StructureLadder
        .order()
        .iter()
        .map(|rung| rung.code())
        .collect();
    assert_eq!(
        codes,
        [
            "EXITED",
            "DATA_BAD_HOLD",
            "STOP_HIT",
            "REVERSE_SIGNAL",
            "STRUCT_TRAIL",
            "BREAKEVEN_ARM",
            "PYRAMID",
            "RESCENARIO"
        ]
    );
}

#[test]
fn the_old_package_keeps_its_pin() {
    let package = compiled(&S04_1_2_0);
    assert_eq!(
        (package.package_hash.as_str(), package.fingerprint.as_str()),
        PIN_1_2_0
    );
}

#[test]
fn the_new_ranges_hold_at_their_edges() {
    for (key, ok, bad) in [
        ("ladder_pivot_bars", "1", "6"),
        ("ladder_pivot_bars", "5", "0"),
        ("pyramid_size_ratio", "0.25", "0.6"),
        ("ladder_breakeven_cost_bps", "0", "501"),
        ("ladder_intraday_tf", "\"M30\"", "\"M15\""),
        ("ladder_cushion_atr", "10.0", "0.0"),
    ] {
        compiled(&with_key(&S04_1_4_0, key, ok));
        let error = refusal(&with_key(&S04_1_4_0, key, bad));
        assert_eq!(
            error.stage(),
            Stage::SemanticInvariants,
            "{key}={bad}: {error:?}"
        );
    }
}

#[test]
fn a_take_profit_or_holding_key_is_not_in_the_ladder_grammar() {
    for line in [
        "tp1_r = 1.0",
        "time_stop_stall_bars = 5",
        "holding_limit_trading_days = 60",
        "giveback_arm_r = 1.0",
        "pyramid_arm_mfe_r = 1.0",
    ] {
        let source = with_line_after(&S04_1_4_0, "stop_rule = ", line);
        let error = refusal(&source);
        assert!(
            matches!(
                error.stage(),
                Stage::SemanticInvariants | Stage::SchemaValidate
            ),
            "{line}: {error:?}"
        );
    }
}

#[test]
fn the_ladder_with_the_earlier_exit_order_is_refused() {
    let source = S04_1_4_0.replace(
        "policy_ref = \"STRUCTURE_LADDER_V1\"",
        "policy_ref = \"STRUCTURE_FIRST_V1\"",
    );
    refusal(&source);
}
