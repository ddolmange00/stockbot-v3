//! Golden tests for stage 4 (Capability Check) and the builtin capability
//! registry.
//!
//! The fixture is the lead code map §4-a S04 draft with one deliberate change:
//! the draft's `RVOL.TICK` is dropped. No producer for a tick RVOL exists in
//! `rust/stock-data` (grep: only `quality.rs:163` consumes an `rvol` supplied by
//! its caller), so registering it would be an invented capability. The draft is
//! a proposal, not canon.

use std::collections::BTreeMap;

use stock_data::feature_registry::{FeatureId, builtin_registry};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::data_role::{DataAuthority, DataTrigger};
use stock_strategy::capability::{CapabilityRole, capability_check};
use stock_strategy::error::{CompileError, Stage};
use stock_strategy::ir::{RawPackage, ResolvedPackage};
use stock_strategy::registry::capability::{
    self, CapabilityId, CapabilityRegistry, CapabilitySpec, FORBIDDEN_CAPABILITIES,
};
use stock_strategy::registry::inputs;
use stock_strategy::registry::policy::{PolicyKind, PolicyRef, PolicySpec, Tier};

const SOURCE: &str = r#"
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
capability = "OHLCV.D1"
timeframe = "D1"
warmup_bars = 200
max_staleness_ms = 86400000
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

fn resolved(source: &str) -> ResolvedPackage {
    ResolvedPackage {
        raw: toml::from_str::<RawPackage>(source).expect("fixture must deserialize"),
        policies: BTreeMap::new(),
    }
}

fn check_source(source: &str) -> Result<(), CompileError> {
    capability_check(&resolved(source), &capability::builtin()).map(|_| ())
}

fn error_for(source: &str) -> CompileError {
    check_source(source).expect_err("fixture must be refused")
}

#[test]
fn happy_path_manifest_keeps_source_order_and_declared_options() {
    let package = resolved(SOURCE);
    let manifest = capability_check(&package, &capability::builtin()).expect("must compile");

    let ids: Vec<&str> = manifest
        .entries
        .iter()
        .map(|entry| entry.id.as_str())
        .collect();
    assert_eq!(
        ids,
        [
            "OHLCV.H1",
            "OHLCV.D1",
            "STRUCTURE.ZONES",
            "OHLCV.W1",
            "OHLCV.M15",
            "OHLCV.M30",
            "SECTOR_RS.MAP"
        ]
    );
    assert_eq!(manifest.with_role(CapabilityRole::Required).count(), 6);
    assert_eq!(manifest.with_role(CapabilityRole::Optional).count(), 1);
    assert_eq!(
        manifest.forbidden,
        [CapabilityId("BROKER_ORDER_WRITE".into())]
    );

    let bars = &manifest.entries[0];
    assert_eq!(bars.timeframe, Some(Timeframe::H1));
    assert_eq!(bars.warmup_bars, Some(60));
    assert_eq!(bars.max_staleness_ms, Some(5_400_000));
    assert_eq!(bars.authority, Some(DataAuthority::Required));
    assert_eq!(bars.trigger, Some(DataTrigger::Scheduled));
    assert_eq!(bars.spec.timeframe, Some(Timeframe::H1));

    // The package pins the timeframe of a capability the registry leaves open.
    let zones = &manifest.entries[2];
    assert_eq!(zones.spec.timeframe, None);
    assert_eq!(zones.timeframe, Some(Timeframe::H1));

    // Nothing is filled in on the package's behalf: the optional entry declared
    // no warmup or staleness, and the manifest still says so.
    let sector = &manifest.entries[6];
    assert_eq!(sector.role, CapabilityRole::Optional);
    assert_eq!(sector.warmup_bars, None);
    assert_eq!(sector.max_staleness_ms, None);

    // Pure function: same input, same output.
    assert_eq!(
        manifest,
        capability_check(&package, &capability::builtin()).expect("must compile")
    );
}

#[test]
fn unknown_capability_id_is_refused_by_name() {
    let source = SOURCE.replace(
        r#"capability = "STRUCTURE.ZONES""#,
        r#"capability = "EVENT_NEWS""#,
    );
    let error = error_for(&source);
    assert_eq!(error.stage(), Stage::CapabilityCheck);
    assert_eq!(error.code(), "UNKNOWN_CAPABILITY");
    assert_eq!(error, CompileError::UnknownCapability("EVENT_NEWS".into()));
}

#[test]
fn ohlcv_m60_is_a_timeframe_error_not_an_unknown_capability() {
    // Research notes write `OHLCV.M60`; `arrow_schema.rs:21` has H1 and no M60.
    let source = SOURCE.replace(r#"capability = "OHLCV.H1""#, r#"capability = "OHLCV.M60""#);
    let error = error_for(&source);
    assert_eq!(error.stage(), Stage::CapabilityCheck);
    assert_eq!(error, CompileError::UnknownTimeframe("M60".into()));

    // The family alone is bars without a timeframe, which is also refused.
    let bare = SOURCE.replace(r#"capability = "OHLCV.D1""#, r#"capability = "OHLCV""#);
    match error_for(&bare) {
        CompileError::UnknownTimeframe(message) => {
            assert!(message.contains("OHLCV"), "{message}");
        }
        other => panic!("unexpected diagnostic: {other:?}"),
    }
}

#[test]
fn declared_timeframe_must_match_the_id_pin() {
    let source = SOURCE.replace(
        r#"capability = "OHLCV.D1"
timeframe = "D1""#,
        r#"capability = "OHLCV.D1"
timeframe = "W1""#,
    );
    match error_for(&source) {
        CompileError::UnknownTimeframe(message) => {
            assert!(
                message.contains("D1") && message.contains("W1"),
                "{message}"
            );
        }
        other => panic!("unexpected diagnostic: {other:?}"),
    }
}

#[test]
fn warmup_bars_without_a_timeframe_is_refused() {
    // `STRATEGY.md:155` first static reject: "TF 없는 5 bars".
    let source = SOURCE.replace(
        r#"capability = "STRUCTURE.ZONES"
timeframe = "H1""#,
        r#"capability = "CALENDAR.SESSION""#,
    );
    match error_for(&source) {
        CompileError::UnknownTimeframe(message) => {
            assert!(message.contains("warmup_bars"), "{message}");
        }
        other => panic!("unexpected diagnostic: {other:?}"),
    }
}

#[test]
fn broker_write_is_forbidden_to_request_but_legal_to_forbid() {
    assert!(
        capability::builtin()
            .get(&CapabilityId("BROKER_ORDER_WRITE".into()))
            .is_none()
    );
    // The unmodified fixture lists it in `forbidden[]` and compiles.
    assert!(check_source(SOURCE).is_ok());

    let source = SOURCE.replace(
        r#"capability = "STRUCTURE.ZONES""#,
        r#"capability = "BROKER_ORDER_WRITE""#,
    );
    let error = error_for(&source);
    assert_eq!(error.stage(), Stage::CapabilityCheck);
    assert_eq!(error.code(), "FORBIDDEN_CAPABILITY_REQUESTED");
    match error {
        CompileError::ForbiddenCapabilityRequested { capability } => {
            assert_eq!(capability, "BROKER_ORDER_WRITE");
        }
        other => panic!("unexpected diagnostic: {other:?}"),
    }

    // Requesting what the package itself forbids is the same refusal.
    let contradiction = SOURCE.replace(
        r#"forbidden = ["BROKER_ORDER_WRITE"]"#,
        r#"forbidden = ["BROKER_ORDER_WRITE", "STRUCTURE.ZONES"]"#,
    );
    assert_eq!(
        error_for(&contradiction).code(),
        "FORBIDDEN_CAPABILITY_REQUESTED"
    );

    // A typo in `forbidden[]` would silently disarm the guard.
    let typo = SOURCE.replace(
        r#"forbidden = ["BROKER_ORDER_WRITE"]"#,
        r#"forbidden = ["BROKER_ORDER_WRTIE"]"#,
    );
    assert_eq!(
        error_for(&typo),
        CompileError::UnknownCapability("BROKER_ORDER_WRTIE".into())
    );
}

#[test]
fn authority_above_the_registry_ceiling_is_refused() {
    // `breadth.rs:8` / `STRATEGY.md:67`: these axes may confirm, never originate.
    let source = SOURCE.replace(
        r#"capability = "SECTOR_RS.MAP"
timeframe = "D1"
authority = "CONFIRMATORY""#,
        r#"capability = "SECTOR_RS.MAP"
timeframe = "D1"
authority = "REQUIRED""#,
    );
    let error = error_for(&source);
    assert_eq!(error.stage(), Stage::CapabilityCheck);
    assert_eq!(
        error,
        CompileError::AuthorityAboveCeiling {
            capability: "SECTOR_RS.MAP".to_owned(),
            requested: "REQUIRED".to_owned(),
            ceiling: "CONFIRMATORY".to_owned(),
        }
    );

    // Declaring less than the ceiling is always allowed.
    let lowered = SOURCE.replace(
        r#"capability = "STRUCTURE.ZONES"
timeframe = "H1"
warmup_bars = 60
max_staleness_ms = 5400000
authority = "REQUIRED""#,
        r#"capability = "STRUCTURE.ZONES"
timeframe = "H1"
warmup_bars = 60
max_staleness_ms = 5400000
authority = "CONTEXT_ONLY""#,
    );
    assert!(check_source(&lowered).is_ok());
}

#[test]
fn primary_timeframe_bars_must_be_declared_required() {
    // primary_tf = H1 while only D1 bars are declared.
    let source = SOURCE.replace(
        r#"capability = "OHLCV.H1"
timeframe = "H1""#,
        r#"capability = "OHLCV.M15"
timeframe = "M15""#,
    );
    let error = error_for(&source);
    assert_eq!(error.stage(), Stage::CapabilityCheck);
    assert_eq!(
        error,
        CompileError::CapabilityMissingRequired {
            capability: "OHLCV.H1".into(),
        }
    );

    // An optional declaration does not satisfy it either.
    let optional_only = source.replace(
        r#"capability = "SECTOR_RS.MAP"
timeframe = "D1"
authority = "CONFIRMATORY""#,
        r#"capability = "OHLCV.H1"
timeframe = "H1"
authority = "CONFIRMATORY""#,
    );
    assert_eq!(
        error_for(&optional_only).code(),
        "CAPABILITY_MISSING_REQUIRED"
    );
}

#[test]
fn a_policys_required_capability_must_be_declared_by_the_package() {
    let mut package = resolved(SOURCE);
    package.policies.insert(
        "entry.policy_ref".to_owned(),
        PolicySpec {
            reference: PolicyRef::new("BREAKOUT_CONFIRM_V1", "1.0.0", PolicyKind::Entry),
            dependencies: Vec::new(),
            defaults: toml::Table::new(),
            required_capabilities: vec![CapabilityId("FEATURE.atr_14".into())],
            features: Vec::new(),
            tier: Tier::A,
            grammar: None,
        },
    );
    match capability_check(&package, &capability::builtin()).expect_err("must be refused") {
        CompileError::CapabilityMissingRequired { capability } => {
            assert!(
                capability.contains("FEATURE.atr_14") && capability.contains("BREAKOUT_CONFIRM_V1"),
                "{capability}"
            );
        }
        other => panic!("unexpected diagnostic: {other:?}"),
    }

    // Declaring it satisfies the policy.
    let declared = SOURCE.replace(
        "[[data_contract.optional]]",
        r#"[[data_contract.required]]
capability = "FEATURE.atr_14"
max_staleness_ms = 86400000
authority = "CONFIRMATORY"
trigger = "SCHEDULED"

[[data_contract.optional]]"#,
    );
    let mut package = resolved(&declared);
    package.policies.insert(
        "entry.policy_ref".to_owned(),
        PolicySpec {
            reference: PolicyRef::new("BREAKOUT_CONFIRM_V1", "1.0.0", PolicyKind::Entry),
            dependencies: Vec::new(),
            defaults: toml::Table::new(),
            required_capabilities: vec![CapabilityId("FEATURE.atr_14".into())],
            features: Vec::new(),
            tier: Tier::A,
            grammar: None,
        },
    );
    assert!(capability_check(&package, &capability::builtin()).is_ok());
}

#[test]
fn the_staleness_budget_follows_the_schema_and_the_compiler_adds_no_second_bound() {
    // `strategies/schema/strategy_package.v1.json` types `max_staleness_ms`
    // with `minimum: 0`, and the schema is the frozen contract, so `0` compiles
    // (`GPT-AUTO-CHECK-0005` P1 — an earlier revision refused it here).
    let zero = SOURCE.replace("max_staleness_ms = 5400000", "max_staleness_ms = 0");
    assert!(check_source(&zero).is_ok());

    // A negative budget cannot reach stage 4 at all: `max_staleness_ms` is u64,
    // so deserialization refuses it before the compiler pipeline runs.
    let negative = SOURCE.replace("max_staleness_ms = 5400000", "max_staleness_ms = -1");
    assert!(toml::from_str::<RawPackage>(&negative).is_err());
}

/// Coverage rule 2: a timeframe the package names is a timeframe it reads, so
/// its bars must be declared (`STRATEGY.md:155` 미선언 capability 사용).
#[test]
fn every_declared_timeframe_must_declare_its_bars() {
    for (capability, field) in [
        ("OHLCV.W1", "discovery.context_tf[1]"),
        ("OHLCV.M30", "discovery.trigger_tf[1]"),
    ] {
        let source = SOURCE.replace(
            &format!("capability = \"{capability}\""),
            "capability = \"STRUCTURE.SWINGS\"",
        );
        let error = error_for(&source);
        assert_eq!(error.stage(), Stage::CapabilityCheck);
        match error {
            CompileError::CapabilityMissingRequired { capability: named } => {
                assert!(named.starts_with(capability), "{named}");
                assert!(named.contains(field), "{named}");
            }
            other => panic!("unexpected diagnostic: {other:?}"),
        }
    }

    // `optional[]` satisfies rule 2 — a context timeframe may legitimately be
    // data whose absence `unknown_policy.on_optional_missing` covers — while
    // rule 1 (the primary timeframe) still demands `required[]`.
    let optional_w1 = SOURCE.replace(
        r#"[[data_contract.required]]
capability = "OHLCV.W1""#,
        r#"[[data_contract.optional]]
capability = "OHLCV.W1""#,
    );
    assert!(check_source(&optional_w1).is_ok());
}

/// Coverage rule 3: a guard reads names, and every name must be data the
/// platform produces and the package declares.
#[test]
fn a_guard_identifier_with_no_producer_is_undeclared_input() {
    for (guard, field) in [
        ("can_arm", "entry.can_arm"),
        ("can_trigger", "entry.can_trigger"),
        ("invalidate", "entry.invalidate"),
    ] {
        let source = replace_guard(guard, "tick_rvol >= 2.0");
        assert_eq!(
            error_for(&source),
            CompileError::UndeclaredInput {
                field: field.to_owned(),
                identifier: "tick_rvol".to_owned(),
            }
        );
        assert_eq!(error_for(&source).stage(), Stage::CapabilityCheck);
    }

    // A function-style call is not a grammar the compiler knows: the callee is
    // just another name, and it has no producer either.
    assert_eq!(
        error_for(&replace_guard("can_trigger", "break_of(zone_hi)")),
        CompileError::UndeclaredInput {
            field: "entry.can_trigger".to_owned(),
            identifier: "break_of".to_owned(),
        }
    );
}

#[test]
fn a_bound_guard_identifier_must_still_be_declared_by_the_package() {
    // `atr_14` is a registered feature, so it binds — to `FEATURE.atr_14`,
    // which this package does not declare.
    match error_for(&replace_guard("can_trigger", "close > atr_14")) {
        CompileError::CapabilityMissingRequired { capability } => {
            assert!(capability.starts_with("FEATURE.atr_14"), "{capability}");
            assert!(capability.contains("entry.can_trigger"), "{capability}");
        }
        other => panic!("unexpected diagnostic: {other:?}"),
    }

    // Declaring it satisfies the guard.
    let declared = replace_guard("can_trigger", "close > atr_14").replace(
        "[[data_contract.optional]]",
        r#"[[data_contract.required]]
capability = "FEATURE.atr_14"
timeframe = "D1"
warmup_bars = 60
max_staleness_ms = 86400000
authority = "CONFIRMATORY"
trigger = "SCHEDULED"

[[data_contract.optional]]"#,
    );
    assert!(check_source(&declared).is_ok());

    // A capability declared only as `optional[]` also satisfies a guard: the
    // package has declared it and stated what happens when it is missing.
    let optional_only = replace_guard("can_trigger", "close > sector_rs");
    assert!(check_source(&optional_only).is_ok());

    // Removing that declaration makes the same guard a refusal.
    let undeclared = optional_only.replace(
        r#"capability = "SECTOR_RS.MAP""#,
        r#"capability = "BREADTH.INTERNALS""#,
    );
    match error_for(&undeclared) {
        CompileError::CapabilityMissingRequired { capability } => {
            assert!(capability.starts_with("SECTOR_RS.MAP"), "{capability}");
        }
        other => panic!("unexpected diagnostic: {other:?}"),
    }
}

/// A bar field needs a timeframe to name a capability. Without
/// `entry.trigger_tf` stage 4 binds nothing rather than picking one, and the
/// package still cannot compile because `EXPAND_DEFAULTS` refuses the missing
/// key — proved end-to-end in `golden_freeze_fingerprint.rs`.
#[test]
fn a_bar_field_without_a_trigger_timeframe_binds_nothing_here() {
    let source = SOURCE.replace("trigger_tf = \"M15\"\n", "");
    assert!(check_source(&source).is_ok());
    assert_eq!(
        inputs::bind("close", None, &capability::builtin()),
        inputs::Binding::BarWithoutTimeframe
    );
}

/// The binding table is a claim about producers, so every entry must name a
/// capability the registry actually holds. A typo or an invented id fails here
/// instead of silently making a guard compile.
#[test]
fn every_input_binding_names_a_registered_capability() {
    let registry = capability::builtin();
    let mut names: Vec<&str> = Vec::new();
    for (identifier, source) in inputs::BINDINGS {
        names.push(identifier);
        assert!(!inputs::is_reserved(identifier), "{identifier}");
        match source {
            inputs::InputSource::Bar => {
                for tf in Timeframe::ALL {
                    assert_eq!(
                        inputs::bind(identifier, Some(tf), &registry),
                        inputs::Binding::Capability(CapabilityId(format!("OHLCV.{}", tf.code()))),
                    );
                }
            }
            inputs::InputSource::Capability(id) => {
                assert!(
                    registry.get(&CapabilityId(id.to_owned())).is_some(),
                    "{identifier} -> {id} is not registered"
                );
            }
        }
    }
    let mut sorted = names.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(names, sorted, "the table must be sorted and duplicate-free");

    // Feature ids are not listed: they bind through the feature registry.
    assert!(inputs::source("atr_14").is_none());
    assert_eq!(
        inputs::bind("atr_14", None, &registry),
        inputs::Binding::Capability(CapabilityId("FEATURE.atr_14".to_owned()))
    );
    assert_eq!(
        inputs::bind("no_such_producer", None, &registry),
        inputs::Binding::Unbound
    );
}

#[test]
fn identifier_lexing_skips_grammar_numbers_and_string_literals() {
    assert_eq!(
        inputs::identifiers("close > zone_hi AND volume > 0"),
        ["close", "zone_hi", "volume"]
    );
    // Reserved words are grammar in either case.
    assert!(inputs::identifiers("true and not false OR TRUE").is_empty());
    // A number owns its whole run, so an exponent or a suffix is not a name.
    assert!(inputs::identifiers("2.0 1e5 5m 0x1f").is_empty());
    // String literals are values, not names.
    assert_eq!(
        inputs::identifiers("zone_role == 'resistance'"),
        ["zone_role"]
    );
    assert_eq!(
        inputs::identifiers("zone_role == \"support\""),
        ["zone_role"]
    );
    // Duplicates are kept: the scan reports what the expression reads.
    assert_eq!(inputs::identifiers("close > close"), ["close", "close"]);
    assert!(inputs::identifiers("").is_empty());
}

/// Rewrites one `entry.<guard>` line, keeping every other line as authored.
fn replace_guard(guard: &str, expression: &str) -> String {
    let mut out = String::with_capacity(SOURCE.len());
    let prefix = format!("{guard} = ");
    for line in SOURCE.lines() {
        if line.starts_with(&prefix) {
            out.push_str(&format!("{prefix}\"{expression}\""));
        } else {
            out.push_str(line);
        }
        out.push('\n');
    }
    out
}

#[test]
fn registration_order_does_not_change_the_registry_or_the_verdict() {
    // `STRATEGY.md:157` hidden-coupling check 1: plugin registration order is a
    // permutation invariant.
    let builtin = capability::builtin();
    let mut specs: Vec<CapabilitySpec> = builtin.specs.values().cloned().collect();
    assert!(specs.len() > 2);

    let expected = capability_check(&resolved(SOURCE), &builtin).expect("must compile");
    for rotation in [1, specs.len() / 2, specs.len() - 1] {
        specs.rotate_left(rotation);
        specs.reverse();
        let mut shuffled = CapabilityRegistry::default();
        for spec in &specs {
            shuffled.specs.insert(spec.id.clone(), spec.clone());
        }
        assert_eq!(shuffled, builtin);
        assert_eq!(
            capability_check(&resolved(SOURCE), &shuffled).expect("must compile"),
            expected
        );
    }
}

#[test]
fn builtin_bar_capabilities_are_exactly_the_supported_timeframes() {
    let builtin = capability::builtin();
    let bars: Vec<&str> = builtin
        .specs
        .keys()
        .map(CapabilityId::as_str)
        .filter(|id| id.starts_with("OHLCV."))
        .collect();
    assert_eq!(bars.len(), Timeframe::ALL.len());
    for tf in Timeframe::ALL {
        let id = CapabilityId(format!("OHLCV.{}", tf.code()));
        let spec = builtin.get(&id).expect("every timeframe has a bar id");
        assert_eq!(spec.timeframe, Some(tf));
        assert_eq!(spec.authority, DataAuthority::Required);
        assert_eq!(spec.min_warmup_bars, None);
    }
    assert!(!bars.contains(&"OHLCV.M60"));
    assert!(!bars.contains(&"OHLCV.H4"));

    // Registering the same id twice would overwrite silently, so the total is
    // pinned: 8 bars + 3 structure + 13 features + 2 calendar + 5 regime
    // + 1 breadth + 1 sector RS + 3 factor + 1 event + 1 quality + 1 integrity.
    assert_eq!(builtin.specs.len(), 39);
}

#[test]
fn builtin_feature_capabilities_mirror_the_feature_registry() {
    let builtin = capability::builtin();
    let features = builtin_registry().expect("feature registry must build");
    let feature_ids: Vec<String> = builtin
        .specs
        .keys()
        .map(|id| id.as_str().to_owned())
        .filter(|id| id.starts_with("FEATURE."))
        .collect();
    assert_eq!(feature_ids.len(), features.len());

    for id in &feature_ids {
        let spec = builtin
            .get(&CapabilityId(id.clone()))
            .expect("registered above");
        let feature_id =
            FeatureId::new(id.trim_start_matches("FEATURE.")).expect("mirrors a feature id");
        let feature = features
            .latest(&feature_id)
            .expect("every FEATURE.* capability names a registered feature");
        assert_eq!(spec.timeframe, Some(feature.timeframe));
        assert_eq!(spec.min_warmup_bars, Some(feature.min_observations));
    }
}

#[test]
fn no_registered_capability_grants_broker_write() {
    // IN-0034: provider and plugin capabilities can never carry broker write.
    for spec in capability::builtin().specs.values() {
        assert!(!spec.grants_broker_write, "{}", spec.id);
        assert!(
            !FORBIDDEN_CAPABILITIES.contains(&spec.id.as_str()),
            "{}",
            spec.id
        );
    }
    assert_eq!(FORBIDDEN_CAPABILITIES, ["BROKER_ORDER_WRITE"]);
}
