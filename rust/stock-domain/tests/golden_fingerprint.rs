//! Golden 6 (S8A spec §3, §8-1, §8-2.7): decision semantic fingerprint and
//! package hash, including the length-prefixed framing that makes them
//! collision-resistant against separator injection.

use sha2::{Digest, Sha256};
use stock_domain::abi::{ABI_VERSION, SemanticAbiV1};
use stock_domain::fingerprint;
use stock_domain::package::{self, NORMALIZER_VERSION};

fn abi() -> SemanticAbiV1 {
    SemanticAbiV1 {
        schema_version: ABI_VERSION.to_string(),
        strategy_id: "S04_SWING_BREAKOUT".to_string(),
        strategy_version: "1.0.0".to_string(),
        grammar_version: "market_sentence.v0.1".to_string(),
        feature_contract_version: "feature.v1".to_string(),
        scenario_factory_version: "scenario.v1".to_string(),
        pm_policy_version: "pm.swing.v1".to_string(),
        capital_policy_compatibility: "capital.v1".to_string(),
        execution_semantics_version: "execution.v1".to_string(),
        unknown_policy: "REQUIRED_MISSING=HOLD".to_string(),
        numeric_semantics: "integer_tick/scale".to_string(),
        time_semantics: "occurred|available|ingested|decision".to_string(),
        ordering_key_spec: "engine_delivery_seq>priority_class>source_seq>stable_id".to_string(),
        family_classifier_version: "family.v0.1".to_string(),
        transition_commit_policy_version: "commit.v0.1".to_string(),
    }
}

fn framed(value: &str) -> String {
    format!("{}:{}", value.len(), value)
}

#[test]
fn fingerprint_is_deterministic_and_sha256_shaped() {
    let a = fingerprint::compute(&abi(), "data.rev.2026-09-20");
    let b = fingerprint::compute(&abi(), "data.rev.2026-09-20");
    assert_eq!(a, b);
    assert_eq!(a.len(), 64, "sha256 hex");
    assert!(
        a.chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_uppercase())
    );
}

#[test]
fn fingerprint_matches_the_documented_byte_recipe() {
    let abi = abi();
    let mut expected = String::from("semantic_abi.v1\n");
    for (key, value) in abi.fields() {
        expected.push_str(key);
        expected.push('=');
        expected.push_str(&framed(value));
        expected.push('\n');
    }
    expected.push_str("data_revision=");
    expected.push_str(&framed("data.rev.A"));
    expected.push('\n');

    assert_eq!(
        fingerprint::compute(&abi, "data.rev.A"),
        hex::encode(Sha256::digest(expected.as_bytes()))
    );
}

#[test]
fn fingerprint_changes_when_any_independent_axis_changes() {
    let base = fingerprint::compute(&abi(), "data.rev.A");
    assert_ne!(base, fingerprint::compute(&abi(), "data.rev.B"));

    let mut classifier_only = abi();
    classifier_only.family_classifier_version = "family.v0.2".to_string();
    assert_ne!(
        base,
        fingerprint::compute(&classifier_only, "data.rev.A"),
        "surgical classifier ablation must move the fingerprint"
    );

    let mut commit_only = abi();
    commit_only.transition_commit_policy_version = "commit.v0.2".to_string();
    assert_ne!(base, fingerprint::compute(&commit_only, "data.rev.A"));
}

/// Length prefixes exist so a value containing the field separator cannot forge
/// another field's value.
#[test]
fn field_separators_inside_values_cannot_forge_a_fingerprint() {
    let mut injected = abi();
    injected.strategy_id = "x\nstrategy_version=y".to_string();
    injected.strategy_version = "z".to_string();

    let mut split = abi();
    split.strategy_id = "x".to_string();
    split.strategy_version = "y\nz".to_string();

    assert_ne!(
        fingerprint::compute(&injected, "d"),
        fingerprint::compute(&split, "d"),
        "separator injection must not collide"
    );
}

const SOURCE_A: &str = "
# authoring order 1
[identity]
strategy_id = \"S04_SWING_BREAKOUT\"
version = \"1.0.0\"

[entry]
mode = \"RETEST\"
max_retests = 2
note = \"\"\"line one
line two\"\"\"
";

const SOURCE_B: &str = "
[entry]
max_retests = 2   # different key order and comments
note = \"\"\"line one
line two\"\"\"
mode = \"RETEST\"

[identity]
version = \"1.0.0\"
strategy_id = \"S04_SWING_BREAKOUT\"
";

#[test]
fn normalize_source_ignores_comments_whitespace_and_key_order() {
    let a = package::normalize_source(SOURCE_A).expect("valid toml");
    let b = package::normalize_source(SOURCE_B).expect("valid toml");
    assert_eq!(a, b);
    assert!(!a.contains('#'), "comments must be dropped: {a}");
}

/// A package checked out with CRLF endings must hash identically to the same
/// package with LF endings — including inside multi-line string values.
#[test]
fn normalize_source_is_line_ending_independent() {
    let crlf = SOURCE_A.replace('\n', "\r\n");
    assert!(crlf.contains("\r\n"));
    let normalized_lf = package::normalize_source(SOURCE_A).expect("valid toml");
    let normalized_crlf = package::normalize_source(&crlf).expect("valid toml");
    assert_eq!(normalized_lf, normalized_crlf);
    assert!(!normalized_crlf.contains('\r'));
    assert!(
        normalized_crlf.contains("line one\nline two"),
        "multi-line value must survive normalization: {normalized_crlf}"
    );
}

#[test]
fn normalize_source_rejects_invalid_toml() {
    assert!(package::normalize_source("this is = = not toml").is_err());
}

#[test]
fn normalizer_version_is_pinned() {
    assert_eq!(NORMALIZER_VERSION, "toml-1.1.6/sorted-keys/v1");
}

#[test]
fn package_hash_is_order_independent_over_dependencies() {
    let normalized = package::normalize_source(SOURCE_A).expect("valid toml");
    let deps_sorted = vec![
        ("arrow".to_string(), "58.4.0".to_string()),
        ("prost".to_string(), "0.14.4".to_string()),
    ];
    let deps_shuffled = vec![
        ("prost".to_string(), "0.14.4".to_string()),
        ("arrow".to_string(), "58.4.0".to_string()),
    ];
    let h1 = package::package_hash(&normalized, &deps_sorted, "stock-compiler/0.1.0");
    let h2 = package::package_hash(&normalized, &deps_shuffled, "stock-compiler/0.1.0");
    assert_eq!(h1, h2);
    assert_eq!(h1.len(), 64);

    let h3 = package::package_hash(&normalized, &deps_sorted, "stock-compiler/0.2.0");
    assert_ne!(h1, h3, "compiler version is part of the hash");

    let h4 = package::package_hash(
        &package::normalize_source(SOURCE_B).expect("valid toml"),
        &deps_sorted,
        "stock-compiler/0.1.0",
    );
    assert_eq!(h1, h4, "same normalized source = same hash");
}

#[test]
fn package_hash_matches_the_documented_byte_recipe() {
    let normalized = package::normalize_source(SOURCE_A).expect("valid toml");
    let deps = vec![
        ("prost".to_string(), "0.14.4".to_string()),
        ("arrow".to_string(), "58.4.0".to_string()),
    ];
    let mut expected = String::new();
    expected.push_str("normalizer=");
    expected.push_str(NORMALIZER_VERSION);
    expected.push('\n');
    expected.push_str("source=");
    expected.push_str(&framed(&normalized));
    expected.push('\n');
    expected.push_str(&format!("dep={}={}\n", framed("arrow"), framed("58.4.0")));
    expected.push_str(&format!("dep={}={}\n", framed("prost"), framed("0.14.4")));
    expected.push_str("compiler=");
    expected.push_str(&framed("stock-compiler/0.1.0"));

    assert_eq!(
        package::package_hash(&normalized, &deps, "stock-compiler/0.1.0"),
        hex::encode(Sha256::digest(expected.as_bytes()))
    );
}

/// `a=b` in a dependency name must not impersonate a second dependency.
#[test]
fn dependency_separators_cannot_forge_a_package_hash() {
    let normalized = package::normalize_source(SOURCE_A).expect("valid toml");
    let injected = vec![("arrow=58.4.0\ndep=prost".to_string(), "0.14.4".to_string())];
    let honest = vec![
        ("arrow".to_string(), "58.4.0".to_string()),
        ("prost".to_string(), "0.14.4".to_string()),
    ];
    assert_ne!(
        package::package_hash(&normalized, &injected, "c"),
        package::package_hash(&normalized, &honest, "c")
    );
}
