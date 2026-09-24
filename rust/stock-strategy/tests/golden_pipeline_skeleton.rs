//! W0 pass-interface tests. The TOML is the lead code map §4-a draft, not a
//! claim that its provisional policy ids or capability specs are registered.

use std::collections::BTreeSet;

use sha2::{Digest, Sha256};
use stock_data::feature_registry::FeatureRegistry;
use stock_strategy::ir::RawPackage;
use stock_strategy::parse::parse;
use stock_strategy::registry::policy::{PolicyKind, PolicyRef};
use stock_strategy::registry::{capability, policy};
use stock_strategy::{CompileContext, CompileError, Stage, compile};

/// The declared-only S04 that also pins its discovery rule.
const S04_DISCOVERY: &str =
    include_str!("fixtures/accept/S04_SWING_BREAKOUT_declared_only_discovery.toml");

const SAMPLE: &str = r#"
# 정본: STRATEGY.md §3-2b(S04 행)·§3-5(TF 역할·eligible_families)·§4(좌표 6축)·§5-1/5-2·§6·§7-1
[identity]
strategy_id = "S04_SWING_BREAKOUT"   # 미확인: 표기 3종 병존(§6-S1)
version = "1.0.0"

[data_contract]
forbidden = ["BROKER_ORDER_WRITE"]              # STRATEGY.md:136

[[data_contract.required]]
capability = "OHLCV.D1"                          # STRATEGY.md:136 예시
timeframe = "D1"
warmup_bars = 200                                # §3-4 SMA200 라벨러
max_staleness_ms = 86400000                      # 미확인(1일 = prior)
authority = "REQUIRED"
trigger = "SCHEDULED"

[[data_contract.required]]
capability = "OHLCV.H1"                          # §3-5 "스윙 = 60분 Primary"
timeframe = "H1"
warmup_bars = 60                                 # 미확인
max_staleness_ms = 5400000                       # IMP-30-STRATEGY.md:29
authority = "REQUIRED"
trigger = "SCHEDULED"

[[data_contract.required]]
capability = "STRUCTURE.ZONES"                   # STRATEGY.md:136
timeframe = "H1"
warmup_bars = 60                                 # 미확인
max_staleness_ms = 5400000                       # 미확인
authority = "REQUIRED"
trigger = "EVENT"

[[data_contract.required]]
capability = "RVOL.TICK"                         # 미확인(§5-1 "발화 틱 RVOL ≥ 2.0" 은 정본, capability id 는 아님)
timeframe = "M15"
warmup_bars = 20                                 # 미확인
max_staleness_ms = 60000                         # 미확인
authority = "REQUIRED"
trigger = "EVENT"

[[data_contract.optional]]
capability = "SECTOR_RS"                         # STRATEGY.md:136
timeframe = "D1"
authority = "CONFIRMATORY"
trigger = "SCHEDULED"

[data_contract.unknown_policy]
on_required_missing = "HOLD_NEW_ENTRY"           # 미확인: 어휘 enum 없음(§5-1 "NA = 절대 PASS 아님"이 근거)
on_optional_missing = "DEGRADE_GRADE"            # 미확인

[discovery]
discovery_axis = "STRUCTURAL"                    # STRATEGY.md:139
primary_tf = "H1"                                # §3-5 60분 Primary
context_tf = ["D1", "W1"]                        # §3-5 1D/1W Context
trigger_tf = ["M15", "M30"]                      # §3-5 15/30분 Trigger

[scenario]
horizon = "DAYS"                                 # §4 큐 TTL 5 거래일 → Horizon 어휘 DAYS
entry_opportunities = ["breakout_immediate", "retest_queue"]   # 미확인(§5-1 IMMEDIATE/QUEUE 분기에서 유도)
policy_version = "1.0.0"
policy_refs = ["SWING_SCENARIO_FACTORY_V1"]      # 미확인

[scenario.coordinates]
entry = "trigger_level"                          # §4 "돌파 = 트리거", EntryZone = 트리거~트리거×1.03
stop = "base_low"                                # §4 "돌파=base_low(멀티TF 최근접 지지존 하단)" + strategy_spec.py:381
target = "r_multiple_ladder"                     # §3-2b S04 = 1.0R/3.0R (좌표는 규칙 선언, 값은 runtime)
wait_label = "await_break_accept"                # 미확인(§3-5 transition 어휘 BREAK→ACCEPT)
expiry = "queue_ttl_5_trading_days"              # §4 TTL = 5 거래일

[[scenario.invalidation]]
kind = "PRICE_STOP"
spec = "trigger_level_break_intraday"            # strategy_spec.py:383

[[scenario.invalidation]]
kind = "PRICE_STOP"
spec = "structure_break_intraday"                # strategy_spec.py:383

[[scenario.invalidation]]
kind = "THESIS"
spec = "rvol_collapse"                           # strategy_spec.py:384

[entry]
can_arm = "level_respect AND rvol_confirm"       # strategy_spec.py:385 activation_required
can_trigger = "break_of(resistance) AND tick_rvol >= 2.0 AND turnover >= floor"  # §5-1 확인 게이트
invalidate = "trigger_level_break_intraday"
trigger_tf = "M15"
eligible_families = ["F02_BREAKOUT_CONTINUATION"]   # §3-5 플레이북↔Family 표(S04 = BREAKOUT_CONTINUATION)

[capital_policy]
kind = "RISK_BASED"
risk_budget_policy_ref = "NAV_RISK_0P5PCT_V1"    # §6 "종목당 리스크(1R) 0.5% NAV" · id 는 미확인
tranche_policy_ref = "SWING_3_TRANCHE_V1"        # §5-2 MAX_TRANCHES=3 · id = IMP-30-STRATEGY.md:40
loss_definition_ref = "STRUCTURAL_INVALIDATION_V1"  # §6 "구조 stop − 0.4 ATR" · id 는 미확인

# ---- 아래 4절 = open_policy_section(문법 미확정, x-open-until "S8 C") ----
[position_policy]
version = "1.0.0"
policy_ref = "SWING_PM_V1"                       # id = IMP-30-STRATEGY.md:43(미확인)
tp1_r = 1.0                                      # §3-2b S04 행
tp1_fraction = 0.25
tp2_r = 3.0
tp2_fraction = 0.33
trail_r = 2.0
chandelier_atr = 3.0
stop_rule = "RAISE_ONLY"                         # §7-1 "올릴 수만 있다"
breakeven_fallback_mfe_r = 0.75                  # §7-1 "MFE ≥ 0.75R"(0.35R 고정 무장은 폐지 확정)
time_stop_stall_bars = 5                         # §7-1
holding_limit_trading_days = 60                  # §7-1

[exit_policy]
version = "1.0.0"
policy_ref = "STRUCTURE_FIRST_V1"                # id = IMP-30-STRATEGY.md:46(미확인)
priority_order = ["EXITED", "DATA_BAD_HOLD", "STOP_HIT", "GIVEBACK", "REVERSE_SIGNAL",
                  "STRUCT_TRAIL", "BREAKEVEN_ARM", "TP1", "TP2", "TRAIL", "PYRAMID",
                  "RESCENARIO", "HOLDING_LIMIT", "TIME_STOP"]   # §7-1 분기 우선순위 ①~⑧

[execution_requirements]
version = "1.0.0"
order_types = ["MARKET_AFTER_CONFIRM", "RESTING_LIMIT"]   # §5-2 leg0 즉시 / leg2·3 resting LIMIT
chase_cap_pct = 3.0                              # §4 "BREAKOUT 3.0%"
partial_fill = "FILLED_ONLY_DEPLOYED"            # 미확인
cancel_on_kill = "CANCEL_ALL_RESTING_BUYS"       # ARCHITECTURE.md:228

[validation_contract]
version = "1.0.0"
golden_cases = ["BREAK_ACCEPT_TP2", "BREAK_FAIL_STOP", "GAP_THROUGH_LEG2",
                "CHASE_DEMOTE_TO_QUEUE", "PARTIAL_FILL_RESTART"]   # 미확인(§3-5 5사례에서 유도)
metric = "NET_R"                                 # §11 net 기준
"#;

#[test]
fn parse_happy_path_preserves_raw_hash_and_canonical_semantics() {
    let first_three = SAMPLE.split("[scenario]").next().unwrap();
    let parsed = parse(first_three).unwrap();
    assert_eq!(parsed.raw, first_three);
    assert_eq!(parsed.table.len(), 3);
    assert_eq!(
        parsed.source_hash,
        hex::encode(Sha256::digest(first_three.as_bytes()))
    );
    assert_eq!(parsed.source_hash, parse(first_three).unwrap().source_hash);
    assert_eq!(parsed.source_hash.len(), 64);

    // Reorder every table, including tables nested inside arrays.
    fn reverse_tables(table: &toml::Table) -> String {
        let entries: Vec<_> = table
            .iter()
            .rev()
            .map(|(key, value)| {
                let key = toml::Value::String(key.clone()).to_string();
                format!("{key} = {}", inline_value(value))
            })
            .collect();
        format!("{{ {} }}", entries.join(", "))
    }
    fn inline_value(value: &toml::Value) -> String {
        match value {
            toml::Value::Table(table) => reverse_tables(table),
            toml::Value::Array(values) => format!(
                "[{}]",
                values
                    .iter()
                    .map(inline_value)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            other => other.to_string(),
        }
    }
    let reordered = parsed
        .table
        .iter()
        .rev()
        .map(|(key, value)| format!("{key} = {}\n", inline_value(value)))
        .collect::<String>();
    let changed = parse(&format!("# comment added\n{reordered}")).unwrap();
    assert_eq!(parsed.canonical, changed.canonical);
    assert_ne!(parsed.source_hash, changed.source_hash);
    assert_eq!(
        parsed.canonical,
        parse(&first_three.replace('\n', "\r\n")).unwrap().canonical
    );
}

#[test]
fn canonicalization_preserves_array_order() {
    let changed = SAMPLE.replace(
        r#"context_tf = ["D1", "W1"]"#,
        r#"context_tf = ["W1", "D1"]"#,
    );
    assert_ne!(
        parse(SAMPLE).unwrap().canonical,
        parse(&changed).unwrap().canonical
    );
}

#[test]
fn parse_error_has_one_based_line_column_and_parse_stage() {
    for (source, expected) in [
        ("[identity]\nversion = @\n", (2, 11)),
        ("# comment\r\n[identity]\r\nversion = @\r\n", (3, 11)),
        ("\"한글\" = @\n", (1, 8)),
    ] {
        let error = parse(source).unwrap_err();
        assert_eq!(error.stage(), Stage::Parse);
        match error {
            CompileError::Parse { line, col, msg } => {
                assert_eq!((line, col), expected);
                assert!(!msg.is_empty());
            }
            other => panic!("unexpected diagnostic: {other:?}"),
        }
    }
}

#[test]
fn compile_refuses_downstream_of_parse_never_at_parse() {
    // Builtin registries are filled by W2/W3; this test only proves stage
    // order, so it must not depend on their contents.
    let policies = policy::builtin();
    let capabilities = capability::builtin();
    let features = FeatureRegistry::new();
    let ctx = CompileContext {
        policies: &policies,
        capabilities: &capabilities,
        features: &features,
        compiler_version: "0.1.0",
        engine_version: "0.1.0",
        created_at_ns: 0,
    };
    // All ten sections deserialize before testing pipeline order. Schema
    // equivalence and semantic validity are explicitly W1/W2-W5 work.
    let raw: RawPackage = toml::from_str(SAMPLE).unwrap();
    assert_eq!(raw.identity.strategy_id, "S04_SWING_BREAKOUT");
    assert_eq!(
        raw.position_policy.body["policy_ref"].as_str(),
        Some("SWING_PM_V1")
    );
    // Stage order: a syntactically valid source never fails at Parse; whatever
    // later stage refuses it (registries are filled by W2/W3, so the sample's
    // ad-hoc capability is now rejected at CapabilityCheck), the refusal is
    // downstream of Parse and is a real diagnostic of the stage that made it.
    let downstream = compile(SAMPLE, &ctx).unwrap_err();
    assert_ne!(downstream.stage(), Stage::Parse);
    assert_ne!(downstream.code(), "PARSE");
    assert_eq!(
        compile("broken = @", &ctx).unwrap_err().stage(),
        Stage::Parse
    );
}

#[test]
fn every_error_variant_has_one_stage_and_a_distinct_code() {
    // Exhaustive match: adding a variant forces the shared stage contract to be
    // reviewed here. No wildcard can silently absorb a new diagnostic.
    fn expected_stage(error: &CompileError) -> Stage {
        match error {
            CompileError::Parse { .. } => Stage::Parse,
            CompileError::SourceNotUtf8 => Stage::Parse,
            CompileError::MissingSection(_) => Stage::SchemaValidate,
            CompileError::UnknownKey { .. } => Stage::SchemaValidate,
            CompileError::InvalidEnum { .. } => Stage::SchemaValidate,
            CompileError::InvalidValue { .. } => Stage::SchemaValidate,
            CompileError::OpenSectionEmptyBody(_) => Stage::SchemaValidate,
            CompileError::CardinalityViolation { .. } => Stage::SchemaValidate,
            CompileError::MissingRequiredField { .. } => Stage::SchemaValidate,
            CompileError::OpenSectionMissingVersion(_) => Stage::SchemaValidate,
            CompileError::UnresolvedRef { .. } => Stage::ResolveRefs,
            CompileError::CyclicPolicyRef { .. } => Stage::ResolveRefs,
            CompileError::PolicyVersionMissing { .. } => Stage::ResolveRefs,
            CompileError::PolicyKindMismatch { .. } => Stage::ResolveRefs,
            CompileError::UnknownCapability(_) => Stage::CapabilityCheck,
            CompileError::CapabilityMissingRequired { .. } => Stage::CapabilityCheck,
            CompileError::ForbiddenCapabilityRequested { .. } => Stage::CapabilityCheck,
            CompileError::UndeclaredInput { .. } => Stage::CapabilityCheck,
            CompileError::InvalidCapabilityBound { .. } => Stage::CapabilityCheck,
            CompileError::AuthorityAboveCeiling { .. } => Stage::CapabilityCheck,
            CompileError::UnknownTimeframe(_) => Stage::CapabilityCheck,
            CompileError::UnknownFeature { .. } => Stage::TypeCheck,
            CompileError::FeatureKindMismatch { .. } => Stage::TypeCheck,
            CompileError::FeatureTimeframeMismatch { .. } => Stage::TypeCheck,
            CompileError::FeatureUnitMismatch { .. } => Stage::TypeCheck,
            CompileError::WarmupUnsatisfiable { .. } => Stage::TypeCheck,
            CompileError::EmptyInvalidation => Stage::SemanticInvariants,
            CompileError::RiskBasedWithoutLossDefinition => Stage::SemanticInvariants,
            CompileError::RiskBasedWithoutTranchePolicy => Stage::SemanticInvariants,
            CompileError::TargetWeightWithRUnitField(_) => Stage::SemanticInvariants,
            CompileError::StopNoneWithoutNonPriceInvalidation => Stage::SemanticInvariants,
            CompileError::NegativeTranche => Stage::SemanticInvariants,
            CompileError::MissingHorizon => Stage::SemanticInvariants,
            CompileError::MissingPmOwner => Stage::SemanticInvariants,
            CompileError::UnsupportedExecutionSemantic(_) => Stage::SemanticInvariants,
            CompileError::PolicyParamUnknown { .. } => Stage::SemanticInvariants,
            CompileError::PolicyParamInvalid { .. } => Stage::SemanticInvariants,
            CompileError::ExitPriorityMismatch { .. } => Stage::SemanticInvariants,
            CompileError::PolicyIncompatible { .. } => Stage::SemanticInvariants,
            CompileError::DefaultExpansionAmbiguous(_) => Stage::ExpandDefaults,
            CompileError::UnitMismatch { .. } => Stage::NormalizeUnits,
            CompileError::RescaleFailed { .. } => Stage::NormalizeUnits,
            CompileError::AmbiguousVersionSpec { .. } => Stage::FreezeVersions,
            CompileError::EngineIncompatible { .. } => Stage::FreezeVersions,
            CompileError::DuplicateIdDifferentHash { .. } => Stage::FreezeVersions,
            CompileError::AbiFieldMissing(_) => Stage::Fingerprint,
            CompileError::Domain(_) => Stage::SemanticInvariants,
            CompileError::Kernel(_) => Stage::TypeCheck,
            CompileError::ProtoEncode(_) => Stage::Lower,
            CompileError::ArtifactSerialize { .. } => Stage::Lower,
            CompileError::ArtifactHashMismatch { .. } => Stage::Lower,
            CompileError::SourceProjectionMismatch { .. } => Stage::Lower,
        }
    }
    let samples = vec![
        CompileError::Parse {
            line: 1,
            col: 1,
            msg: "fixture".into(),
        },
        CompileError::SourceNotUtf8,
        CompileError::MissingSection("fixture".into()),
        CompileError::UnknownKey {
            section: "fixture".into(),
            key: "fixture".into(),
        },
        CompileError::InvalidEnum {
            field: "fixture".into(),
            value: "fixture".into(),
        },
        CompileError::InvalidValue {
            section: "fixture".into(),
            field: "fixture".into(),
            value: "fixture".into(),
            constraint: "fixture".into(),
        },
        CompileError::OpenSectionEmptyBody("fixture".into()),
        CompileError::CardinalityViolation {
            section: "fixture".into(),
            field: "fixture".into(),
            min: 1,
            actual: 0,
        },
        CompileError::MissingRequiredField {
            section: "fixture".into(),
            field: "fixture".into(),
        },
        CompileError::OpenSectionMissingVersion("fixture".into()),
        CompileError::UnresolvedRef {
            kind: "fixture".into(),
            reference: "fixture".into(),
        },
        CompileError::CyclicPolicyRef {
            chain: vec!["fixture".into()],
        },
        CompileError::PolicyVersionMissing {
            reference: "fixture".into(),
        },
        CompileError::PolicyKindMismatch {
            reference: "fixture".into(),
            expected: "fixture".into(),
            actual: "fixture".into(),
        },
        CompileError::UnknownCapability("fixture".into()),
        CompileError::CapabilityMissingRequired {
            capability: "fixture".into(),
        },
        CompileError::ForbiddenCapabilityRequested {
            capability: "fixture".into(),
        },
        CompileError::UndeclaredInput {
            field: "fixture".into(),
            identifier: "fixture".into(),
        },
        CompileError::InvalidCapabilityBound {
            capability: "fixture".into(),
            field: "fixture".into(),
            reason: "fixture".into(),
        },
        CompileError::AuthorityAboveCeiling {
            capability: "fixture".into(),
            requested: "fixture".into(),
            ceiling: "fixture".into(),
        },
        CompileError::UnknownTimeframe("fixture".into()),
        CompileError::UnknownFeature {
            id: "fixture".into(),
            version: "fixture".into(),
        },
        CompileError::FeatureKindMismatch {
            feature: "fixture".into(),
            expected: "fixture".into(),
            actual: "fixture".into(),
        },
        CompileError::FeatureTimeframeMismatch {
            feature: "fixture".into(),
            expected: "fixture".into(),
            actual: "fixture".into(),
        },
        CompileError::FeatureUnitMismatch {
            feature: "fixture".into(),
            expected: "fixture".into(),
            actual: "fixture".into(),
        },
        CompileError::WarmupUnsatisfiable {
            feature: "fixture".into(),
            needed: 1,
            available: 1,
        },
        CompileError::EmptyInvalidation,
        CompileError::RiskBasedWithoutLossDefinition,
        CompileError::RiskBasedWithoutTranchePolicy,
        CompileError::TargetWeightWithRUnitField("fixture".into()),
        CompileError::StopNoneWithoutNonPriceInvalidation,
        CompileError::NegativeTranche,
        CompileError::MissingHorizon,
        CompileError::MissingPmOwner,
        CompileError::UnsupportedExecutionSemantic("fixture".into()),
        CompileError::PolicyParamUnknown {
            section: "fixture".into(),
            policy: "fixture".into(),
            key: "fixture".into(),
        },
        CompileError::PolicyParamInvalid {
            section: "fixture".into(),
            key: "fixture".into(),
            value: "fixture".into(),
            constraint: "fixture".into(),
        },
        CompileError::ExitPriorityMismatch {
            policy: "fixture".into(),
            expected: vec!["fixture".into()],
            actual: Vec::new(),
        },
        CompileError::PolicyIncompatible {
            position: "fixture".into(),
            axis: "fixture".into(),
            expected: "fixture".into(),
            actual: "fixture".into(),
        },
        CompileError::DefaultExpansionAmbiguous("fixture".into()),
        CompileError::UnitMismatch {
            field: "fixture".into(),
            from: "fixture".into(),
            to: "fixture".into(),
        },
        CompileError::RescaleFailed {
            field: "fixture".into(),
            reason: stock_domain::error::DomainError::InvalidScale,
        },
        CompileError::AmbiguousVersionSpec {
            field: "fixture".into(),
            spec: "fixture".into(),
        },
        CompileError::EngineIncompatible {
            required: "fixture".into(),
            available: "fixture".into(),
        },
        CompileError::DuplicateIdDifferentHash {
            strategy_id: "fixture".into(),
            version: "fixture".into(),
        },
        CompileError::AbiFieldMissing("fixture".into()),
        CompileError::Domain(stock_domain::error::DomainError::EmptyInvalidation),
        CompileError::Kernel(stock_data::error::KernelError::InvalidWindow),
        CompileError::ProtoEncode("fixture".into()),
        CompileError::ArtifactSerialize {
            artifact: "fixture".into(),
            reason: "fixture".into(),
        },
        CompileError::ArtifactHashMismatch {
            field: "fixture".into(),
        },
        CompileError::SourceProjectionMismatch {
            field: "fixture".into(),
        },
    ];
    let codes: BTreeSet<&'static str> = samples
        .iter()
        .inspect(|error| assert_eq!(error.stage(), expected_stage(error), "{error:?}"))
        .map(CompileError::code)
        .collect();
    assert_eq!(codes.len(), samples.len(), "duplicate diagnostic code");
    assert_eq!(codes.len(), 52);
    // Every stage owns at least one diagnostic: a stage with none would be a
    // pass that cannot report why it refused.
    let owners: BTreeSet<&'static str> = samples.iter().map(|error| error.stage().code()).collect();
    assert_eq!(owners.len(), Stage::ALL.len());
}

/// The production context: the builtin registries.
fn builtin_context() -> CompileContext<'static> {
    CompileContext::builtin("0.1.0", "0.1.0", 0).expect("the builtin registries build")
}

/// `S04_DISCOVERY` with one fragment rewritten; the fragment must occur once,
/// so a rewrite that silently misses cannot pass as a refusal of the original.
fn discovery_variant(from: &str, to: &str) -> String {
    let source = S04_DISCOVERY.replace("\r\n", "\n");
    assert_eq!(source.matches(from).count(), 1, "{from}");
    source.replacen(from, to, 1)
}

/// Each discovery-policy fault is refused by the stage that owns it — the
/// reference at `RESOLVE_REFS`, the detection bars at `CAPABILITY_CHECK`, the
/// rule's fit at `SEMANTIC_INVARIANTS` — while the declared-only variant that
/// pins the rule compiles, its pin in the IR.
#[test]
fn each_discovery_policy_fault_is_refused_by_its_owning_stage() {
    let ctx = builtin_context();
    let compiled = compile(S04_DISCOVERY, &ctx).expect("the discovery variant compiles");
    let pin = PolicyRef::new("D1_BREAKOUT_DETECTORS_V1", "1.0.0", PolicyKind::Discovery);
    assert_eq!(compiled.frozen.ir.discovery.policy_ref, Some(pin.clone()));

    let reference = r#"policy_ref = "D1_BREAKOUT_DETECTORS_V1""#;
    let incompatible =
        |axis: &str, expected: &str, actual: &str| CompileError::PolicyIncompatible {
            position: pin.pin(),
            axis: axis.to_owned(),
            expected: expected.to_owned(),
            actual: actual.to_owned(),
        };
    let cases = [
        (
            discovery_variant(reference, r#"policy_ref = "VCP_DETECTORS_V1""#),
            Stage::ResolveRefs,
            CompileError::UnresolvedRef {
                kind: "DISCOVERY".to_owned(),
                reference: "VCP_DETECTORS_V1".to_owned(),
            },
        ),
        (
            discovery_variant(reference, r#"policy_ref = "SWING_PM_V1""#),
            Stage::ResolveRefs,
            CompileError::PolicyKindMismatch {
                reference: "SWING_PM_V1".to_owned(),
                expected: "DISCOVERY".to_owned(),
                actual: "POSITION".to_owned(),
            },
        ),
        // The detection bars declared, but only as optional data.
        (
            discovery_variant(
                "[[data_contract.required]]\ncapability = \"OHLCV.D1\"",
                "[[data_contract.optional]]\ncapability = \"OHLCV.D1\"",
            ),
            Stage::CapabilityCheck,
            CompileError::CapabilityMissingRequired {
                capability: "OHLCV.D1 (policy D1_BREAKOUT_DETECTORS_V1)".to_owned(),
            },
        ),
        (
            discovery_variant(
                r#"discovery_axis = "STRUCTURAL""#,
                r#"discovery_axis = "ANOMALY""#,
            ),
            Stage::SemanticInvariants,
            incompatible("discovery.discovery_axis", "STRUCTURAL", "ANOMALY"),
        ),
        (
            discovery_variant(r#"context_tf = ["D1", "W1"]"#, r#"context_tf = ["W1"]"#),
            Stage::SemanticInvariants,
            incompatible(
                "discovery.primary_tf / discovery.context_tf",
                "D1",
                "H1 / [W1]",
            ),
        ),
        (
            discovery_variant(r#"horizon = "DAYS""#, r#"horizon = "WEEKS""#),
            Stage::SemanticInvariants,
            incompatible("scenario.horizon", "DAYS", "WEEKS"),
        ),
    ];
    for (source, stage, expected) in cases {
        let error = compile(&source, &ctx).expect_err(expected.code());
        assert_eq!(error, expected);
        assert_eq!(error.stage(), stage, "{error:?}");
    }

    // The detection timeframe may be the primary one instead of a context one.
    let primary = discovery_variant(r#"primary_tf = "H1""#, r#"primary_tf = "D1""#).replacen(
        r#"context_tf = ["D1", "W1"]"#,
        r#"context_tf = ["W1"]"#,
        1,
    );
    let compiled = compile(&primary, &ctx).expect("a D1 primary timeframe detects on D1");
    assert!(
        compiled
            .frozen
            .ir
            .discovery
            .context_tf
            .iter()
            .all(|tf| tf.code() != "D1")
    );
}

/// Within `SEMANTIC_INVARIANTS` the rule's fit is checked right after the
/// scenario, ahead of the capital policy, so a package with both faults always
/// reports the fit.
#[test]
fn the_discovery_fit_is_checked_before_the_capital_policy() {
    let ctx = builtin_context();
    let tranche = "tranche_policy_ref = \"SWING_3_TRANCHE_V1\"";
    let without_tranche = discovery_variant(tranche, "");
    assert_eq!(
        compile(&without_tranche, &ctx).unwrap_err(),
        CompileError::RiskBasedWithoutTranchePolicy
    );
    let both = without_tranche.replacen(r#"horizon = "DAYS""#, r#"horizon = "WEEKS""#, 1);
    let error = compile(&both, &ctx).unwrap_err();
    assert_eq!(error.code(), "POLICY_INCOMPATIBLE");
    assert_eq!(error.stage(), Stage::SemanticInvariants);
}

/// A discovery policy the registry holds but no rule of this build implements
/// resolves — it is registered — and is refused at `SEMANTIC_INVARIANTS`, like
/// a position or exit policy without a grammar. The implemented version,
/// pinned exactly, still compiles against the same registry.
#[test]
fn a_registered_discovery_policy_without_a_rule_never_compiles() {
    let mut policies = policy::builtin();
    let mut newer = policies
        .get("D1_BREAKOUT_DETECTORS_V1", policy::BUILTIN_VERSION)
        .expect("the builtin rule is registered")
        .clone();
    newer.reference.version = "1.1.0".to_owned();
    policies
        .register(newer)
        .expect("a newer revision registers");
    let ctx = CompileContext {
        policies: &policies,
        ..builtin_context()
    };

    let error = compile(S04_DISCOVERY, &ctx).expect_err("1.1.0 has no rule");
    assert_eq!(error.stage(), Stage::SemanticInvariants);
    assert_eq!(
        error,
        CompileError::PolicyParamInvalid {
            section: "discovery".to_owned(),
            key: "policy_ref".to_owned(),
            value: "D1_BREAKOUT_DETECTORS_V1".to_owned(),
            constraint: "resolves to D1_BREAKOUT_DETECTORS_V1@1.1.0, which no discovery rule \
                         of this build implements"
                .to_owned(),
        }
    );

    let pinned = discovery_variant(
        r#"policy_ref = "D1_BREAKOUT_DETECTORS_V1""#,
        r#"policy_ref = "D1_BREAKOUT_DETECTORS_V1@1.0.0""#,
    );
    assert!(compile(&pinned, &ctx).is_ok());
}

#[test]
fn stage_codes_round_trip_without_aliases() {
    let expected = [
        (Stage::Parse, "PARSE"),
        (Stage::SchemaValidate, "SCHEMA_VALIDATE"),
        (Stage::ResolveRefs, "RESOLVE_REFS"),
        (Stage::CapabilityCheck, "CAPABILITY_CHECK"),
        (Stage::TypeCheck, "TYPE_CHECK"),
        (Stage::SemanticInvariants, "SEMANTIC_INVARIANTS"),
        (Stage::ExpandDefaults, "EXPAND_DEFAULTS"),
        (Stage::NormalizeUnits, "NORMALIZE_UNITS"),
        (Stage::FreezeVersions, "FREEZE_VERSIONS"),
        (Stage::Fingerprint, "FINGERPRINT"),
        (Stage::Lower, "LOWER"),
    ];
    assert_eq!(Stage::ALL.len(), expected.len());
    let mut seen = BTreeSet::new();
    for ((stage, code), declared) in expected.into_iter().zip(Stage::ALL) {
        assert_eq!(stage, declared);
        assert_eq!(stage.code(), code);
        assert_eq!(Stage::from_code(code).unwrap(), stage);
        assert_eq!(stage.to_string(), code);
        assert!(seen.insert(code));
    }
    assert!(Stage::from_code("parse").is_err());
    assert!(Stage::from_code("").is_err());
}
