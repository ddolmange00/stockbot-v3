//! Golden: `SWING_PM_V2` — the `STRATEGY.md` §4-1 J (pyramiding) and K
//! (focus, ①) keys as package-declared position-policy values, and the
//! `S04_SWING_BREAKOUT@1.2.0` package that declares them.
//!
//! * **happy path** — 1.2.0 compiles; its eight new values are §7-1's /
//!   §4-1's literals; everything else it means is 1.1.0's;
//! * **boundary** — each new range at its last accepted and first refused
//!   value; the ① unit pinned to `entry.trigger_tf`;
//! * **malformed** — a `SWING_PM_V1` body carrying a V2 key, a code outside the
//!   timeframe vocabulary;
//! * **restart / version pin** — 1.0.0 and 1.1.0 keep their content addresses
//!   and fingerprints (an old lot's pin still verifies), the IR reading equals
//!   the stage-6 reading, a value change is a new meaning (fingerprint) and
//!   an omitted key takes the pinned definition's §4-1 value.

use std::sync::LazyLock;

use stock_domain::arrow_schema::Timeframe;
use stock_strategy::compile;
use stock_strategy::error::{CompileError, Stage};
use stock_strategy::ir::{CompileContext, CompiledPackage};
use stock_strategy::parse::parse;
use stock_strategy::policy_params::{
    PositionGrammar, PositionPolicyParams, SwingPmParams, resolved_policy_reading,
};
use stock_strategy::position_policy_params;
use stock_strategy::registry::policy;
use stock_strategy::resolve::resolve_refs;
use stock_strategy::schema::schema_validate;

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

/// Content addresses and fingerprints under [`context`]. 1.0.0's and 1.1.0's
/// package hashes are the ones `golden_acceptance_s04_acc.rs` pins, and
/// 1.0.0's fingerprint is the one `golden_policy_params.rs`
/// `the_artifacts_are_pinned_by_digest` pins for its declared-only fixture
/// (the same meaning axes) — both pinned before `SWING_PM_V2` existed. The
/// position grammar 1.0.0 and 1.1.0 pin (`SWING_PM_V1`) is unchanged, so a lot
/// pinned to either still verifies (`load_spkg` recompiles to these bytes) and
/// is managed as before.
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

/// `source` without the line starting `key = `.
fn without_key(source: &str, key: &str) -> String {
    let prefix = format!("{key} = ");
    let kept: Vec<&str> = source
        .lines()
        .filter(|line| !line.starts_with(&prefix))
        .collect();
    assert_eq!(kept.len() + 1, source.lines().count(), "{key} once");
    kept.join("\n") + "\n"
}

/// `(key, constraint)` of a stage-6 `POLICY_PARAM_INVALID`.
fn invalid(source: &str) -> (String, String) {
    let error = compile(source, &context()).expect_err("must be refused");
    assert_eq!(error.stage(), Stage::SemanticInvariants, "{error:?}");
    match error {
        CompileError::PolicyParamInvalid {
            key, constraint, ..
        } => (key, constraint),
        other => panic!("expected POLICY_PARAM_INVALID, got {other:?}"),
    }
}

const V2_KEYS: [&str; 8] = [
    "pyramid_arm_mfe_r",
    "pyramid_max_adds",
    "pyramid_size_ratio",
    "pyramid_conviction_min",
    "focus_band_atr",
    "anticipatory_observation_tf",
    "anticipatory_confirm_bars",
    "anticipatory_rvol_min",
];

#[test]
fn the_old_versions_keep_their_pins_and_the_new_one_is_pinned() {
    for (source, (hash, fingerprint), version) in [
        (&*S04_1_0_0, PIN_1_0_0, "1.0.0"),
        (&*S04_1_1_0, PIN_1_1_0, "1.1.0"),
        (&*S04_1_2_0, PIN_1_2_0, "1.2.0"),
    ] {
        let package = compiled(source);
        assert_eq!(package.frozen.ir.identity.version, version);
        assert_eq!(
            (package.package_hash.as_str(), package.fingerprint.as_str()),
            (hash, fingerprint),
            "{version}"
        );
    }
}

/// 1.2.0 is 1.1.0 with one section changed: `position_policy` pins
/// `SWING_PM_V2` under section version 2.0.0 and declares the eight §4-1 keys.
/// Every other part of the IR and every other ABI axis is 1.1.0's.
#[test]
fn s04_1_2_0_is_1_1_0_with_the_pm_v2_position_policy() {
    let old = compiled(&S04_1_1_0);
    let new = compiled(&S04_1_2_0);
    assert_eq!(
        old.frozen.ir.policy_refs["SWING_PM_V1"].version, "1.0.0",
        "1.1.0 still pins SWING_PM_V1"
    );
    assert_eq!(new.frozen.ir.policy_refs["SWING_PM_V2"].version, "1.0.0");
    assert!(!new.frozen.ir.policy_refs.contains_key("SWING_PM_V1"));
    assert_eq!(new.frozen.ir.position_policy.version, "2.0.0");

    let mut same = new.frozen.ir.clone();
    same.identity.version = old.frozen.ir.identity.version.clone();
    same.position_policy = old.frozen.ir.position_policy.clone();
    same.policy_refs = old.frozen.ir.policy_refs.clone();
    same.canonical_source = old.frozen.ir.canonical_source.clone();
    same.source_hash = old.frozen.ir.source_hash.clone();
    assert_eq!(
        serde_json::to_value(&same).expect("ir"),
        serde_json::to_value(&old.frozen.ir).expect("ir")
    );

    let axes = |package: &CompiledPackage| {
        package
            .abi
            .fields()
            .into_iter()
            .map(|(field, value)| (field.to_owned(), value.to_owned()))
            .collect::<Vec<_>>()
    };
    let changed: Vec<String> = axes(&old)
        .into_iter()
        .zip(axes(&new))
        .filter(|(a, b)| a != b)
        .map(|(a, _)| a.0)
        .collect();
    assert_eq!(changed, ["strategy_version", "pm_policy_version"]);
    assert!(
        new.abi
            .pm_policy_version
            .starts_with("2.0.0+SWING_PM_V2@1.0.0#"),
        "{}",
        new.abi.pm_policy_version
    );
}

/// The eight values are `STRATEGY.md`'s: §7-1 불타기 for J, §4-1's initial
/// values for K — and the 21 `SWING_PM_V1` values are 1.1.0's, so the
/// canonical text is 1.1.0's plus the eight pairs.
#[test]
fn the_v2_values_are_the_section_7_1_and_4_1_literals() {
    let old = swing(&compiled(&S04_1_1_0));
    let new = swing(&compiled(&S04_1_2_0));
    assert_eq!(old.grammar(), PositionGrammar::Swing);
    assert_eq!(new.grammar(), PositionGrammar::SwingV2);
    assert!(old.v2().is_none());
    let v2 = new.v2().expect("V2 keys");
    assert_eq!(
        (
            v2.pyramid_arm_mfe_r_ppm(),
            v2.pyramid_max_adds(),
            v2.pyramid_size_ratio_ppm(),
            v2.pyramid_conviction_min_ppm(),
        ),
        (1_000_000, 3, 500_000, 1_200_000)
    );
    assert_eq!(
        (
            v2.focus_band_atr_ppm(),
            v2.anticipatory_observation_tf(),
            v2.anticipatory_confirm_bars(),
            v2.anticipatory_rvol_min_ppm(),
        ),
        (300_000, Timeframe::M15, 3, 1_500_000)
    );
    let old_text = PositionPolicyParams::Swing(old).canonical_text();
    let new_text = PositionPolicyParams::Swing(new).canonical_text();
    assert_eq!(
        new_text,
        format!(
            "SWING_PM_V2{};pyramid_arm_mfe_r=1000000;pyramid_max_adds=3;\
             pyramid_size_ratio=500000;pyramid_conviction_min=1200000;\
             focus_band_atr=300000;anticipatory_observation_tf=M15;\
             anticipatory_confirm_bars=3;anticipatory_rvol_min=1500000",
            old_text.strip_prefix("SWING_PM").expect("the V1 code")
        )
    );
}

/// The IR alone reads to what stage 6 read; a package that omits every new key
/// takes the pinned definition's values — one meaning, one fingerprint, two
/// content addresses.
#[test]
fn the_ir_reading_is_the_stage_6_reading_and_omitted_keys_take_the_definition() {
    let new = compiled(&S04_1_2_0);
    let parsed = parse(&S04_1_2_0).expect("parses");
    let raw = schema_validate(&parsed).expect("schema");
    let resolved = resolve_refs(raw, &policy::builtin()).expect("resolves");
    let reading = resolved_policy_reading(&resolved).expect("stage 6 reads");
    assert_eq!(
        reading.position,
        position_policy_params(&new.frozen.ir).expect("IR reads")
    );

    let mut omitted = S04_1_2_0.clone();
    for key in V2_KEYS {
        omitted = without_key(&omitted, key);
    }
    let omitted = compiled(&omitted);
    assert_eq!(swing(&omitted), swing(&new));
    assert_eq!(omitted.fingerprint, new.fingerprint);
    assert_ne!(omitted.package_hash, new.package_hash);
    for key in V2_KEYS {
        assert!(
            omitted.frozen.ir.position_policy.body.contains_key(key),
            "{key} expanded into the IR"
        );
    }
}

/// Another value is another experiment (`STRATEGY.md` §3-5 "PM 하나만 바꿔도
/// 새 실험"), and it reaches the reading exactly.
#[test]
fn a_changed_value_is_a_new_meaning() {
    let new = compiled(&S04_1_2_0);
    for (key, value) in [
        ("pyramid_arm_mfe_r", "1.5"),
        ("pyramid_max_adds", "2"),
        ("pyramid_size_ratio", "0.4"),
        ("pyramid_conviction_min", "1.3"),
        ("focus_band_atr", "0.5"),
        ("anticipatory_confirm_bars", "4"),
        ("anticipatory_rvol_min", "2.0"),
    ] {
        let variant = compiled(&with_key(&S04_1_2_0, key, value));
        assert_ne!(variant.fingerprint, new.fingerprint, "{key}");
    }
    let variant = swing(&compiled(&with_key(&S04_1_2_0, "pyramid_max_adds", "2")));
    assert_eq!(variant.v2().expect("V2").pyramid_max_adds(), 2);
}

#[test]
fn each_new_range_at_its_edges() {
    let accepted = [
        ("pyramid_arm_mfe_r", "10.0"),
        ("pyramid_arm_mfe_r", "0.000001"),
        ("pyramid_max_adds", "1"),
        ("pyramid_max_adds", "3"),
        ("pyramid_size_ratio", "0.999999"),
        ("pyramid_conviction_min", "3.0"),
        ("focus_band_atr", "10.0"),
        ("anticipatory_confirm_bars", "1"),
        ("anticipatory_confirm_bars", "100"),
        ("anticipatory_rvol_min", "10.0"),
    ];
    for (key, value) in accepted {
        compiled(&with_key(&S04_1_2_0, key, value));
    }
    let refused = [
        ("pyramid_arm_mfe_r", "0.0", "0 < value <= 10"),
        ("pyramid_arm_mfe_r", "10.000001", "0 < value <= 10"),
        ("pyramid_max_adds", "0", "1 <= value <= 3"),
        ("pyramid_max_adds", "4", "1 <= value <= 3"),
        ("pyramid_size_ratio", "1.0", "0 < value < 1"),
        ("pyramid_size_ratio", "0.0", "0 < value < 1"),
        ("pyramid_conviction_min", "3.000001", "0 < value <= 3"),
        ("pyramid_conviction_min", "0.0", "0 < value <= 3"),
        ("focus_band_atr", "0.0", "0 < value <= 10"),
        ("anticipatory_confirm_bars", "0", "1 <= value <= 100"),
        ("anticipatory_confirm_bars", "101", "1 <= value <= 100"),
        ("anticipatory_rvol_min", "0.0", "0 < value <= 10"),
        (
            "anticipatory_observation_tf",
            "\"D1\"",
            "one of M1, M5, M15, M30, H1",
        ),
    ];
    for (key, value, constraint) in refused {
        assert_eq!(
            invalid(&with_key(&S04_1_2_0, key, value)),
            (key.to_owned(), constraint.to_owned()),
            "{key} = {value}"
        );
    }
}

/// ① runs on the lattice's closed bars: another unit than `entry.trigger_tf`
/// is a semantic this build cannot execute and is refused, never run on the
/// wrong bars.
#[test]
fn the_anticipatory_unit_must_be_the_trigger_timeframe() {
    assert_eq!(
        invalid(&with_key(
            &S04_1_2_0,
            "anticipatory_observation_tf",
            "\"M30\""
        )),
        (
            "anticipatory_observation_tf".to_owned(),
            "= entry.trigger_tf (M15): ① runs on the lattice's closed bars only".to_owned()
        )
    );
    // With the trigger moved to M30 the same unit compiles.
    let both = with_key(&S04_1_2_0, "anticipatory_observation_tf", "\"M30\"").replacen(
        "trigger_tf = \"M15\"",
        "trigger_tf = \"M30\"",
        1,
    );
    let package = compiled(&both);
    assert_eq!(
        swing(&package)
            .v2()
            .expect("V2")
            .anticipatory_observation_tf(),
        Timeframe::M30
    );
}

/// A `SWING_PM_V1` body never carries a V2 key: the old grammar is closed.
#[test]
fn a_v1_body_with_a_v2_key_is_refused() {
    let source = S04_1_1_0.replacen(
        "holding_limit_trading_days = 60",
        "holding_limit_trading_days = 60\npyramid_max_adds = 2",
        1,
    );
    let error = compile(&source, &context()).expect_err("V1 is closed");
    assert_eq!(error.code(), "POLICY_PARAM_UNKNOWN", "{error}");
}
