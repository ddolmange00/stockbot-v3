//! The static reject corpus, shared by the stage-2 golden and the end-to-end
//! acceptance golden so that one list of fixtures cannot drift into two.
//!
//! Each fixture is a minimal valid document with exactly one defect and
//! declares the diagnostic it expects on its first line. The Python
//! equivalence test (`tests/unit/test_strategy_package_schema_equivalence.py`)
//! asserts that this list and the directory hold the same names, so a fixture
//! cannot be added without being exercised.
//!
//! Most fixtures are refused at `SCHEMA_VALIDATE`, so the JSON Schema refuses
//! them too. The three `*_guard_*` / `*_trigger_timeframe` fixtures are
//! deliberately **schema-valid**: they are refused at `CAPABILITY_CHECK`, which
//! is a compiler layer the schema does not express
//! (`aibrain/intake/gpt auto check/GPT-AUTO-CHECK-0005.md` P0). The Python test
//! keeps that split explicit instead of asserting one rule for all of them.

macro_rules! rejects {
    ($($name:literal),+ $(,)?) => {
        [$(($name, include_str!(concat!("../fixtures/reject/", $name, ".toml")))),+]
    };
}

/// Every file in `tests/fixtures/reject/`, as `(name, source)`.
pub const REJECTS: [(&str, &str); 42] = rejects![
    "capability_missing_required_guard_feature",
    "capability_missing_required_trigger_timeframe",
    "cardinality_violation_empty_invalidation",
    "invalid_enum_capital_kind",
    "invalid_enum_data_authority",
    "invalid_enum_discovery_axis",
    "invalid_enum_family_quality",
    "invalid_enum_horizon",
    "invalid_enum_invalidation_kind",
    "invalid_enum_timeframe",
    "invalid_enum_timeframe_array",
    "invalid_value_empty_string",
    "invalid_value_negative_integer",
    "invalid_value_open_section_empty_version",
    "invalid_value_open_section_version_wrong_type",
    "invalid_value_target_weight_out_of_range",
    "invalid_value_wrong_type",
    "missing_required_field_capital_loss_definition",
    "missing_required_field_coordinates_stop",
    "missing_required_field_identity_version",
    "missing_required_field_unknown_policy",
    "missing_section_capital_policy",
    "missing_section_data_contract",
    "missing_section_discovery",
    "missing_section_entry",
    "missing_section_execution_requirements",
    "missing_section_exit_policy",
    "missing_section_identity",
    "missing_section_position_policy",
    "missing_section_scenario",
    "missing_section_validation_contract",
    "open_section_empty_body",
    "open_section_missing_version_position_policy",
    "unknown_key_capability_requirement_version",
    "unknown_key_capital_policy_cross_branch",
    "unknown_key_capital_policy_mode",
    "unknown_key_discovery",
    "unknown_key_entry",
    "unknown_key_identity_family",
    "unknown_key_root",
    "unknown_key_scenario_coordinates",
    "undeclared_input_guard_identifier",
];

/// The corpus members that the JSON Schema **accepts**.
///
/// They are well-formed packages that read data they never declared, so their
/// refusal belongs to `CAPABILITY_CHECK`, not to the schema. Listed once here
/// and read by the stage-2 golden, the end-to-end golden and the Python schema
/// equivalence test, so the split cannot drift into three opinions.
pub const CAPABILITY_STAGE_REJECTS: [&str; 3] = [
    "capability_missing_required_guard_feature",
    "capability_missing_required_trigger_timeframe",
    "undeclared_input_guard_identifier",
];

/// The diagnostic code a fixture declares on its first line.
pub fn expected_code(source: &str) -> &str {
    source
        .lines()
        .next()
        .expect("fixture is not empty")
        .strip_prefix("# expect: ")
        .expect("first line declares the expected diagnostic")
}
