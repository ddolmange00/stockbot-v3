//! Stage 2 golden tests (W1). Fixtures are compiled in with `include_str!`, so
//! the compiler crate keeps its no-I/O contract in tests as well.
//!
//! The authoring fixtures are the canonical packages under `strategies/packages/`;
//! the reject corpus lives in `tests/fixtures/reject/`, one document per case,
//! each declaring its expected diagnostic on the first line.

use serde_json::Value as Json;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::data_role::{DataAuthority, DataTrigger};
use stock_domain::discovery::DiscoveryAxis;
use stock_domain::family::Family;
use stock_domain::scenario::{Horizon, InvalidationKind};
use stock_strategy::error::{CompileError, Stage};
use stock_strategy::ir::{RawCapitalPolicy, RawPackage};
use stock_strategy::parse::parse;
use stock_strategy::schema::{
    CAPABILITY_REQUIREMENT_KEYS, CAPITAL_FIXED_NOTIONAL_KEYS, CAPITAL_RISK_BASED_KEYS,
    CAPITAL_TARGET_WEIGHT_KEYS, CLOSED_SECTIONS, COORDINATES_KEYS, DATA_CONTRACT_KEYS,
    DISCOVERY_KEYS, ENTRY_KEYS, IDENTITY_KEYS, INVALIDATION_KEYS, OPEN_SECTIONS, SCENARIO_KEYS,
    SECTIONS, UNKNOWN_POLICY_KEYS, schema_validate,
};

const S04: &str =
    include_str!("../../../strategies/packages/S04_SWING_BREAKOUT/1.0.0/strategy.toml");
const ACC: &str = include_str!("../../../strategies/packages/ACC_HIDDEN_GEM/1.0.0/strategy.toml");
const PACKAGE_SCHEMA: &str = include_str!("../../../strategies/schema/strategy_package.v1.json");
/// The declared-only S04 plus `discovery.policy_ref`.
const S04_DISCOVERY: &str =
    include_str!("fixtures/accept/S04_SWING_BREAKOUT_declared_only_discovery.toml");
/// The fixture's one discovery reference line.
const DISCOVERY_REF: &str = r#"policy_ref = "D1_BREAKOUT_DETECTORS_V1""#;

#[path = "common/reject_corpus.rs"]
mod reject_corpus;

use reject_corpus::{CAPABILITY_STAGE_REJECTS, REJECTS, expected_code};

fn validate(source: &str) -> Result<RawPackage, CompileError> {
    schema_validate(&parse(source).expect("fixture must be valid TOML"))
}

#[test]
fn s04_authoring_fixture_passes_every_closed_section() {
    let package = validate(S04).expect("S04 fixture must validate");
    assert_eq!(package.identity.strategy_id, "S04_SWING_BREAKOUT");
    assert_eq!(package.identity.version, "1.0.0");

    assert_eq!(package.discovery.discovery_axis, DiscoveryAxis::Structural);
    assert_eq!(package.discovery.primary_tf, Timeframe::H1);
    assert_eq!(
        package.discovery.context_tf.as_deref(),
        Some([Timeframe::D1, Timeframe::W1].as_slice())
    );

    // Every declared requirement keeps the numbers the fixture states; the pass
    // reads them, it does not fill or bound them.
    let required = &package.data_contract.required;
    // Eight declarations: one per timeframe the package names (primary H1,
    // context D1/W1, trigger M15/M30), the structure zones, the session
    // activity its trigger guard reads and the breakout its discovery reads.
    // Staleness budgets are regular-session time (D1 = 1.5 x 390 minutes).
    assert_eq!(required.len(), 8);
    assert_eq!(required[0].capability, "OHLCV.D1");
    assert_eq!(required[0].warmup_bars, Some(252));
    assert_eq!(required[0].max_staleness_ms, Some(35_100_000));
    assert_eq!(required[0].authority, Some(DataAuthority::Required));
    assert_eq!(required[1].capability, "OHLCV.H1");
    assert_eq!(required[1].max_staleness_ms, Some(5_400_000));
    assert_eq!(required[1].warmup_bars, Some(1));
    assert_eq!(required[2].capability, "OHLCV.W1");
    assert_eq!(required[2].max_staleness_ms, Some(175_500_000));
    assert_eq!(required[3].capability, "OHLCV.M15");
    assert_eq!(required[3].max_staleness_ms, Some(1_350_000));
    assert_eq!(required[4].capability, "OHLCV.M30");
    assert_eq!(required[4].max_staleness_ms, Some(2_700_000));
    assert_eq!(required[5].capability, "STRUCTURE.ZONES");
    assert_eq!(required[5].trigger, Some(DataTrigger::Event));
    assert_eq!(required[5].timeframe, None);
    assert_eq!(required[6].capability, "SESSION.ACTIVITY");
    assert_eq!(required[6].max_staleness_ms, Some(1_350_000));
    assert_eq!(required[7].capability, "STRUCTURE.BREAKOUT");
    assert_eq!(required[7].trigger, Some(DataTrigger::Scheduled));
    assert_eq!(
        package.data_contract.forbidden.as_deref(),
        Some(["BROKER_ORDER_WRITE".to_owned()].as_slice())
    );
    assert_eq!(
        package.data_contract.unknown_policy.on_required_missing,
        "HOLD_NEW_ENTRY"
    );

    assert_eq!(package.scenario.horizon, Horizon::Days);
    assert_eq!(package.scenario.coordinates.stop, "base_low");
    assert_eq!(package.scenario.invalidation.len(), 3);
    assert_eq!(
        package.scenario.invalidation[0].kind,
        InvalidationKind::PriceStop
    );
    assert_eq!(
        package.scenario.invalidation[2].kind,
        InvalidationKind::Thesis
    );

    assert_eq!(package.entry.trigger_tf, Some(Timeframe::M15));
    assert_eq!(
        package.entry.eligible_families.as_deref(),
        Some([Family::F02BreakoutContinuation].as_slice())
    );

    match &package.capital_policy {
        RawCapitalPolicy::RiskBased {
            risk_budget_policy_ref,
            tranche_policy_ref,
            loss_definition_ref,
        } => {
            assert_eq!(risk_budget_policy_ref, "NAV_RISK_0P5PCT_V1");
            assert_eq!(tranche_policy_ref.as_deref(), Some("SWING_3_TRANCHE_V1"));
            assert_eq!(loss_definition_ref, "STRUCTURAL_INVALIDATION_V1");
        }
        other => panic!("unexpected capital policy: {other:?}"),
    }

    // Open bodies keep their keys verbatim and never keep a duplicate version.
    assert_eq!(package.position_policy.version, "1.0.0");
    assert!(!package.position_policy.body.contains_key("version"));
    assert_eq!(
        package.position_policy.body["stop_rule"].as_str(),
        Some("RAISE_ONLY")
    );
    assert_eq!(
        package.exit_policy.body["priority_order"]
            .as_array()
            .map(Vec::len),
        Some(14)
    );
    assert_eq!(
        package.validation_contract.body["metric"].as_str(),
        Some("NET_R")
    );
}

#[test]
fn acc_authoring_fixture_uses_the_same_contract_with_different_values() {
    let package = validate(ACC).expect("ACCUMULATE fixture must validate");
    assert_eq!(package.identity.strategy_id, "ACC_HIDDEN_GEM");
    assert_eq!(package.discovery.discovery_axis, DiscoveryAxis::Quality);
    assert_eq!(package.scenario.horizon, Horizon::Months);

    // No price stop, so the sentinel survives stage 2 unchanged and the three
    // non-price invalidation axes carry the contract instead.
    assert_eq!(package.scenario.coordinates.stop, "NONE");
    assert_eq!(package.scenario.coordinates.target, "exit_thesis_target");
    let kinds: Vec<_> = package
        .scenario
        .invalidation
        .iter()
        .map(|item| item.kind)
        .collect();
    assert_eq!(
        kinds,
        vec![
            InvalidationKind::Thesis,
            InvalidationKind::CapitalPlan,
            InvalidationKind::DataValidity
        ]
    );

    // Non-bar data declares no timeframe rather than borrowing the primary one,
    // and the absent bar warmup stays absent here instead of being invented.
    let calendar = package
        .data_contract
        .required
        .iter()
        .find(|item| item.capability == "CALENDAR.TRADING_DAYS")
        .expect("trading-day axis requirement");
    assert_eq!(calendar.timeframe, None);
    assert_eq!(calendar.warmup_bars, None);

    match &package.capital_policy {
        RawCapitalPolicy::TargetWeight {
            target_weight_bps,
            accumulation_plan_ref,
        } => {
            assert_eq!(*target_weight_bps, 1000);
            assert_eq!(
                accumulation_plan_ref.as_deref(),
                Some("EQUAL_12_TRANCHE_V1")
            );
        }
        other => panic!("unexpected capital policy: {other:?}"),
    }
    assert_eq!(
        package.entry.eligible_families.as_deref(),
        Some(
            [
                Family::F01TrendContinuation,
                Family::F04PullbackContinuation,
                Family::F07RangeState,
                Family::F08ReclaimRecovery
            ]
            .as_slice()
        )
    );
    assert_eq!(package.entry.trigger_tf, Some(Timeframe::D1));
    // ACCUMULATE declares no trigger-timeframe list; the optional key stays
    // absent rather than being expanded here.
    assert_eq!(package.discovery.trigger_tf, None);
}

/// The manual walk exists for diagnostics, not for a second wire format: on a
/// valid document it must produce exactly what the derived shapes produce.
#[test]
fn accepted_documents_equal_the_derived_deny_unknown_fields_shape() {
    for source in [S04, ACC, S04_DISCOVERY] {
        let manual = validate(source).expect("fixture validates");
        let derived: RawPackage = toml::from_str(source).expect("fixture deserializes");
        assert_eq!(manual, derived);
    }
}

#[test]
fn reject_corpus_maps_each_document_to_its_declared_diagnostic() {
    for (name, source) in REJECTS {
        if CAPABILITY_STAGE_REJECTS.contains(&name) {
            // Valid documents by the schema's rules; a later stage owns them.
            // Asserting that here is what keeps the split honest: if one ever
            // started failing at stage 2, this test would say so.
            validate(source).unwrap_or_else(|error| {
                panic!("{name} must be schema-valid, got {}", error.code())
            });
            continue;
        }
        let error = validate(source).expect_err(name);
        assert_eq!(error.code(), expected_code(source), "{name}");
        assert_eq!(error.stage(), Stage::SchemaValidate, "{name}");
    }
}

#[test]
fn each_of_the_ten_sections_is_reported_missing_by_name() {
    for section in SECTIONS {
        let (name, source) = REJECTS
            .into_iter()
            .find(|(name, _)| *name == format!("missing_section_{section}"))
            .expect("one missing-section fixture per section");
        assert_eq!(
            validate(source).unwrap_err(),
            CompileError::MissingSection(section.to_owned()),
            "{name}"
        );
    }
    assert_eq!(SECTIONS.len(), CLOSED_SECTIONS.len() + OPEN_SECTIONS.len());
}

#[test]
fn closed_sections_reject_unknown_keys_and_open_sections_carry_them() {
    // Git may check fixtures out with CRLF on Windows. The mutation must still
    // inject its unknown key; otherwise this test validates the untouched input.
    let normalized = S04.replace("\r\n", "\n");
    for section in CLOSED_SECTIONS {
        let source = normalized.replacen(
            &format!("[{section}]\n"),
            &format!("[{section}]\nzz_unknown = \"x\"\n"),
            1,
        );
        assert_eq!(
            validate(&source).unwrap_err(),
            CompileError::UnknownKey {
                section: section.to_owned(),
                key: "zz_unknown".to_owned(),
            }
        );
    }
    for section in OPEN_SECTIONS {
        let source = normalized.replacen(
            &format!("[{section}]\n"),
            &format!("[{section}]\nzz_unknown = \"x\"\n"),
            1,
        );
        let package = validate(&source).expect("open sections accept undeclared keys");
        let body = match section {
            "position_policy" => &package.position_policy.body,
            "exit_policy" => &package.exit_policy.body,
            "execution_requirements" => &package.execution_requirements.body,
            _ => &package.validation_contract.body,
        };
        assert_eq!(body["zz_unknown"].as_str(), Some("x"));
    }
}

/// `discovery.policy_ref` is optional and typed exactly like every other policy
/// reference: the schema points it at `$defs/policy_ref` (a non-empty string)
/// and does not require it. This pass keeps an authored reference verbatim —
/// bare, pinned, or naming nothing registered: whether it names a discovery
/// policy is `RESOLVE_REFS`' question.
#[test]
fn discovery_policy_ref_is_an_optional_policy_reference() {
    let schema: Json = serde_json::from_str(PACKAGE_SCHEMA).expect("schema is JSON");
    let discovery = &schema["$defs"]["discovery"];
    assert_eq!(
        discovery["properties"]["policy_ref"],
        serde_json::json!({ "$ref": "#/$defs/policy_ref" })
    );
    let required: Vec<&str> = discovery["required"]
        .as_array()
        .expect("required list")
        .iter()
        .map(|value| value.as_str().expect("field name"))
        .collect();
    assert_eq!(required, ["discovery_axis", "primary_tf"]);
    assert_eq!(schema["$defs"]["policy_ref"]["type"], "string");
    assert_eq!(schema["$defs"]["policy_ref"]["minLength"], 1);

    // The canonical S04 pins its discovery rule; the canonical ACC has none.
    assert_eq!(
        validate(S04)
            .expect("validates")
            .discovery
            .policy_ref
            .as_deref(),
        Some("D1_BREAKOUT_DETECTORS_V1")
    );
    assert_eq!(validate(ACC).expect("validates").discovery.policy_ref, None);
    for (reference, kept) in [
        (DISCOVERY_REF, "D1_BREAKOUT_DETECTORS_V1"),
        (
            r#"policy_ref = "D1_BREAKOUT_DETECTORS_V1@1.0.0""#,
            "D1_BREAKOUT_DETECTORS_V1@1.0.0",
        ),
        (r#"policy_ref = "NO_SUCH_RULE_V1""#, "NO_SUCH_RULE_V1"),
    ] {
        let source = S04_DISCOVERY.replace(DISCOVERY_REF, reference);
        let package = validate(&source).unwrap_or_else(|error| panic!("{reference}: {error}"));
        assert_eq!(package.discovery.policy_ref.as_deref(), Some(kept));
    }
}

/// The next value out of the schema's `$defs/policy_ref` is refused here with
/// the constraint the schema states: an empty string, a number, an array.
#[test]
fn a_malformed_discovery_policy_ref_is_an_invalid_value() {
    assert_eq!(S04_DISCOVERY.matches(DISCOVERY_REF).count(), 1);
    for (value, constraint) in [
        ("\"\"", "minLength = 1"),
        ("7", "type = string"),
        ("[\"D1_BREAKOUT_DETECTORS_V1\"]", "type = string"),
    ] {
        let source = S04_DISCOVERY.replace(DISCOVERY_REF, &format!("policy_ref = {value}"));
        let error = validate(&source).expect_err(value);
        assert_eq!(error.stage(), Stage::SchemaValidate, "{value}");
        match error {
            CompileError::InvalidValue {
                section,
                field,
                constraint: stated,
                ..
            } => {
                assert_eq!(section, "discovery", "{value}");
                assert_eq!(field, "policy_ref", "{value}");
                assert_eq!(stated, constraint, "{value}");
            }
            other => panic!("{value}: unexpected diagnostic {other:?}"),
        }
    }
}

/// `strategy_package.v1.json` owns the section list and the open/closed split.
/// If the schema moves, this pass must move with it in the same commit.
#[test]
fn schema_file_declares_the_same_sections_and_the_same_openness() {
    let schema: Json = serde_json::from_str(PACKAGE_SCHEMA).expect("schema is JSON");
    let required: Vec<&str> = schema["required"]
        .as_array()
        .expect("required list")
        .iter()
        .map(|value| value.as_str().expect("section name"))
        .collect();
    assert_eq!(required, SECTIONS);

    for section in SECTIONS {
        let reference = schema["properties"][section]["$ref"]
            .as_str()
            .expect("each section is a $ref")
            .strip_prefix("#/$defs/")
            .expect("local $ref");
        let definition = &schema["$defs"][reference];
        if OPEN_SECTIONS.contains(&section) {
            // Every open section has the same JSON shape. The position and exit
            // bodies are closed one layer up, by the grammar their pinned policy
            // definition carries (`src/policy_params.rs`), and their definition
            // says so instead of naming a date to close by.
            let compiler_closed = matches!(section, "position_policy" | "exit_policy");
            let expected = if compiler_closed {
                "compiler_closed_policy_section"
            } else {
                "open_policy_section"
            };
            assert_eq!(reference, expected, "{section}");
            assert_eq!(definition["additionalProperties"], Json::Bool(true));
            assert_eq!(definition["minProperties"], Json::from(2));
            assert_eq!(definition["required"], Json::from(vec!["version"]));
            if compiler_closed {
                assert!(definition.get("x-open-until").is_none(), "{section}");
                assert_eq!(
                    definition["x-closed-by"],
                    Json::from("stock-strategy SEMANTIC_INVARIANTS + EXPAND_DEFAULTS (S8 D)")
                );
            } else {
                assert_eq!(definition["x-open-until"], Json::from("S8 C"));
            }
        } else {
            assert!(CLOSED_SECTIONS.contains(&section), "{section}");
            let branches = definition["oneOf"].as_array();
            let closed = branches.map_or_else(
                || definition["additionalProperties"] == Json::Bool(false),
                |branches| {
                    branches
                        .iter()
                        .all(|branch| branch["additionalProperties"] == Json::Bool(false))
                },
            );
            assert!(closed, "{section} must be closed in the schema");
        }
    }
}

/// Key-level drift guard: a property added to a closed definition must appear in
/// this pass's declared list, or documents using it would be refused as unknown.
#[test]
fn closed_definitions_declare_exactly_the_keys_this_pass_accepts() {
    let schema: Json = serde_json::from_str(PACKAGE_SCHEMA).expect("schema is JSON");
    let defs = &schema["$defs"];

    fn properties(node: &Json) -> Vec<String> {
        let mut keys: Vec<String> = node["properties"]
            .as_object()
            .expect("definition has properties")
            .keys()
            .cloned()
            .collect();
        keys.sort();
        keys
    }
    fn declared(keys: &[&str]) -> Vec<String> {
        let mut keys: Vec<String> = keys.iter().map(|key| (*key).to_owned()).collect();
        keys.sort();
        keys
    }

    for (label, node, keys) in [
        ("identity", &defs["identity"], IDENTITY_KEYS),
        ("data_contract", &defs["data_contract"], DATA_CONTRACT_KEYS),
        (
            "data_contract.unknown_policy",
            &defs["data_contract"]["properties"]["unknown_policy"],
            UNKNOWN_POLICY_KEYS,
        ),
        (
            "capability_requirement",
            &defs["capability_requirement"],
            CAPABILITY_REQUIREMENT_KEYS,
        ),
        ("discovery", &defs["discovery"], DISCOVERY_KEYS),
        ("scenario", &defs["scenario"], SCENARIO_KEYS),
        (
            "scenario_coordinates",
            &defs["scenario_coordinates"],
            COORDINATES_KEYS,
        ),
        ("invalidation", &defs["invalidation"], INVALIDATION_KEYS),
        ("entry", &defs["entry"], ENTRY_KEYS),
    ] {
        assert_eq!(properties(node), declared(keys), "{label}");
    }

    let branches = defs["capital_policy"]["oneOf"]
        .as_array()
        .expect("capital_policy is a tagged oneOf");
    for (title, keys) in [
        ("RISK_BASED", CAPITAL_RISK_BASED_KEYS),
        ("TARGET_WEIGHT", CAPITAL_TARGET_WEIGHT_KEYS),
        ("FIXED_NOTIONAL", CAPITAL_FIXED_NOTIONAL_KEYS),
    ] {
        let branch = branches
            .iter()
            .find(|branch| branch["title"] == *title)
            .unwrap_or_else(|| panic!("schema declares a {title} branch"));
        assert_eq!(properties(branch), declared(keys), "capital_policy {title}");
        assert_eq!(
            branch["properties"]["kind"]["const"],
            Json::from(title),
            "capital_policy {title}"
        );
    }
}
