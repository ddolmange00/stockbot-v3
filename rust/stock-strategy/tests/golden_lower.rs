//! S8 C stage 11 golden — `CompiledPackage` to the four artifacts.
//!
//! What this file has to prove, and why each property matters:
//!
//! 1. **The pb is the artifact.** Decoding `strategy.spkg.pb` returns exactly the
//!    message that was encoded, and `strategy.spkg.json` is that same message —
//!    not a second projection of the IR that could drift from it.
//! 2. **Lowering is a pure function.** Two runs over one source produce
//!    byte-identical artifacts; nothing in them comes from a clock, a map
//!    iteration order or an allocator address.
//! 3. **Identity is comment- and key-order-invariant.** `package_hash` is defined
//!    that way, and the artifacts it addresses must be too — otherwise a registry
//!    keyed by `package_id` can hold two different files under one id.
//! 4. **The manifest answers the activation question.** All thirteen fields are
//!    present, `package_id` is the content address, and the IN-0075 compatibility
//!    matrix is filled from values the artifact actually has.
//! 5. **A tampered artifact is refused, not executed.** One flipped byte inside
//!    the canonical source, or a rewritten ABI axis, moves a recomputed digest
//!    and [`decode_spkg`] returns `ARTIFACT_HASH_MISMATCH`.
//! 6. **The executable body is digested too.** `fingerprint` reads the declared
//!    ABI and `package_hash` reads the authoring source, so neither sees the
//!    wire fields a runtime consumes: `GPT-AUTO-CHECK-0007` forged a
//!    `capital_policy` and emptied `data_contract.required[]` while both
//!    digests stayed valid. Section (g) is that audit's reproduction, now
//!    refused by a stale `ir_hash`.
//! 7. **A resealed body is refused too.** Every digest an artifact carries is
//!    computed from that artifact, so recomputing `ir_hash` after the edit
//!    satisfies all of them (`GPT-AUTO-CHECK-0008`). Section (h) reseals each
//!    forgery with the audit's own algorithm, shows [`decode_spkg`] accepting
//!    it, and requires [`load_spkg`] — which recompiles the embedded source —
//!    to refuse it with `SOURCE_PROJECTION_MISMATCH`.
//! 8. **Lowering is downstream of refusal.** The canonical packages are still
//!    deterministic compile-stage refusals (`GPT-AUTO-CHECK-0005` P0), so
//!    `compile_and_lower` never reaches `LOWER` for them.
//! 9. **A discovery pin is part of the proved body, and its absence costs
//!    nothing.** Section (i): the pin reaches `Discovery.policy_ref`,
//!    `policy_refs` and `dependency_versions`, every tamper of it is refused,
//!    and a package without it lowers exactly as before the field existed.
//!
//! The declared-only variants are used for the same reason
//! `golden_acceptance_s04_acc.rs` uses them: the canonical packages read inputs
//! whose producers do not exist yet, so they cannot compile, and blessing them
//! here would restore exactly the acceptance leak that audit found.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use prost::Message;
use sha2::{Digest, Sha256};
use stock_strategy::error::{CompileError, Stage};
use stock_strategy::ir::CompileContext;
use stock_strategy::lower::{Artifacts, MANIFEST_JSON, SPKG_PB};
use stock_strategy::registry::policy::{
    self, PolicyKind, PolicyRef, PolicyRegistry, PolicySpec, Tier,
};
use stock_strategy::{StrategyPackageWire, compile_and_lower, decode_spkg, load_spkg, wire};

/// Normalizes line endings, so a CRLF checkout cannot change an artifact.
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
/// `S04` plus its discovery rule (`discovery.policy_ref`), nothing else.
static S04_DISCOVERY: LazyLock<String> = LazyLock::new(|| {
    lf(include_str!(
        "fixtures/accept/S04_SWING_BREAKOUT_declared_only_discovery.toml"
    ))
});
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
/// The frozen machine-readable contract, compiled in so the crate keeps its
/// no-I/O contract in tests too (`golden_schema.rs` reads the same file).
const PACKAGE_SCHEMA: &str = include_str!("../../../strategies/schema/strategy_package.v1.json");
/// The emitted `manifest.json` for `S04`, stored so the Python `jsonschema`
/// check validates the real artifact. Regeneration procedure:
/// [`the_manifest_fixture_is_the_current_artifact`].
const MANIFEST_FIXTURE: &str =
    include_str!("fixtures/accept/S04_SWING_BREAKOUT_declared_only.manifest.json");

/// The builtin compile context, with the version axes and the clock every
/// artifact in this file is compiled under.
fn context() -> CompileContext<'static> {
    CompileContext::builtin("0.1.0", "0.1.0", 1_758_400_000_000_000_000)
        .expect("the builtin registries build")
}

fn artifacts(source: &str) -> Artifacts {
    compile_and_lower(source, &context())
        .unwrap_or_else(|error| panic!("fixture must compile and lower: {} {error}", error.code()))
        .1
}

fn decoded(source: &str) -> StrategyPackageWire {
    let bytes = artifacts(source).spkg_pb;
    StrategyPackageWire::decode(bytes.as_slice()).expect("the artifact must decode")
}

fn json(text: &str) -> serde_json::Value {
    serde_json::from_str(text).expect("artifact must be valid JSON")
}

// ------------------------------------------------------------------ (a) pb

/// The pb round-trips, and the JSON projection is the *same message* rather than
/// a parallel rendering of the IR.
#[test]
fn the_pb_round_trips_and_the_json_is_the_same_message() {
    for source in [&*S04, &*ACC] {
        let artifacts = artifacts(source);
        let package = StrategyPackageWire::decode(artifacts.spkg_pb.as_slice())
            .expect("the artifact must decode");
        // Re-encoding the decoded message reproduces the bytes exactly: nothing
        // in the artifact depends on encode-time state.
        assert_eq!(package.encode_to_vec(), artifacts.spkg_pb);

        let projected = serde_json::to_string(
            &serde_json::to_value(&package).expect("wire message must serialize"),
        )
        .expect("canonical JSON must serialize");
        assert_eq!(projected, artifacts.spkg_json);

        // Both loaders accept their own output, and the verified one returns
        // the same message the transport one decoded.
        assert_eq!(
            decode_spkg(&artifacts.spkg_pb).expect("valid artifact"),
            package
        );
        assert_eq!(
            load_spkg(&artifacts.spkg_pb, &context())
                .expect("valid artifact")
                .wire,
            package
        );
    }
}

/// Every field of the normalized IR reached the wire, as the values the
/// compiler resolved — not as an authoring default a runtime would re-apply.
#[test]
fn the_wire_package_carries_the_resolved_ir() {
    let s04 = decoded(&S04);
    let identity = s04.identity.as_ref().expect("identity");
    assert_eq!(identity.strategy_id, "S04_SWING_BREAKOUT");
    assert_eq!(identity.version, "1.0.0");

    // A risk-based package lands in the RISK_BASED arm of the oneof, so
    // "RISK_BASED without a loss definition" is unrepresentable on the wire.
    match s04.capital_policy.as_ref().and_then(|c| c.policy.as_ref()) {
        Some(wire::capital_policy::Policy::RiskBased(risk)) => {
            assert_eq!(risk.risk_budget_policy_ref, "NAV_RISK_0P5PCT_V1");
            assert_eq!(risk.tranche_policy_ref, "SWING_3_TRANCHE_V1");
            assert_eq!(risk.loss_definition_ref, "STRUCTURAL_INVALIDATION_V1");
        }
        other => panic!("unexpected capital policy: {other:?}"),
    }

    let contract = s04.data_contract.as_ref().expect("data_contract");
    assert!(!contract.required.is_empty());
    for item in &contract.required {
        // Expansion filled both bounds; nothing is left for a runtime default.
        assert!(item.warmup_bars.is_some(), "{}", item.capability);
        assert!(item.max_staleness_ms.is_some(), "{}", item.capability);
        assert!(!item.authority.is_empty());
        assert!(!item.trigger.is_empty());
    }
    assert_eq!(contract.forbidden, ["BROKER_ORDER_WRITE"]);
    let unknown = contract.unknown_policy.as_ref().expect("unknown_policy");
    assert!(!unknown.on_required_missing.is_empty());
    assert!(!unknown.on_optional_missing.is_empty());

    // Policy pins carry an exact version, never a range or a bare id.
    assert!(!s04.policy_refs.is_empty());
    for (authored, pin) in &s04.policy_refs {
        assert!(!pin.id.is_empty(), "{authored}");
        assert!(!pin.version.is_empty(), "{authored}");
        assert!(!pin.kind.is_empty(), "{authored}");
    }

    // The open sections stay opaque canonical TOML with an explicit version.
    for (name, section) in [
        ("position_policy", &s04.position_policy),
        ("exit_policy", &s04.exit_policy),
        ("execution_requirements", &s04.execution_requirements),
        ("validation_contract", &s04.validation_contract),
    ] {
        let section = section.as_ref().unwrap_or_else(|| panic!("{name}"));
        assert_eq!(section.version, "1.0.0", "{name}");
        assert!(!section.body_toml.trim().is_empty(), "{name}");
        // `version` is its own field and is not repeated inside the body.
        assert!(
            !section.body_toml.contains("version ="),
            "{name} body repeats the version"
        );
        // The body is re-canonicalized: keys are sorted.
        let keys: Vec<&str> = section
            .body_toml
            .lines()
            .filter_map(|line| line.split_once(" = "))
            .map(|(key, _)| key)
            .collect();
        let mut sorted = keys.clone();
        sorted.sort_unstable();
        assert_eq!(keys, sorted, "{name} body keys are not sorted");
    }

    // The absent-value contract survives lowering in both directions.
    let acc = decoded(&ACC);
    let acc_coordinates = acc
        .scenario
        .as_ref()
        .and_then(|s| s.coordinates.as_ref())
        .expect("coordinates");
    assert_eq!(acc_coordinates.stop, None, "ACCUMULATE has no price stop");
    assert!(acc_coordinates.target.is_some());
    let s04_coordinates = s04
        .scenario
        .as_ref()
        .and_then(|s| s.coordinates.as_ref())
        .expect("coordinates");
    assert_eq!(s04_coordinates.stop.as_deref(), Some("base_low"));

    // A declared family gate and an undeclared one are distinguishable.
    let acc_entry = acc.entry.as_ref().expect("entry");
    let gate = acc_entry.eligible_families.as_ref().expect("declared gate");
    assert_eq!(
        gate.families,
        [
            "F01_TREND_CONTINUATION",
            "F04_PULLBACK_CONTINUATION",
            "F07_RANGE_STATE",
            "F08_RECLAIM_RECOVERY",
        ]
    );

    // A non-bar requirement keeps no timeframe rather than inventing one.
    let calendar = acc
        .data_contract
        .as_ref()
        .expect("data_contract")
        .required
        .iter()
        .find(|item| item.capability == "CALENDAR.TRADING_DAYS")
        .expect("trading-day axis");
    assert_eq!(calendar.timeframe, None);
    assert_eq!(calendar.warmup_bars, Some(0));

    // The ABI is carried so a loader can recompute the fingerprint itself.
    let abi = s04.abi.as_ref().expect("abi");
    assert_eq!(abi.schema_version, stock_domain::abi::ABI_VERSION);
    assert!(abi.capital_policy_compatibility.starts_with("RISK_BASED:"));
    assert_eq!(s04.fingerprint.len(), 64);
    assert_eq!(s04.package_hash.len(), 64);

    // Two packages, two artifacts.
    assert_ne!(s04.package_hash, acc.package_hash);
    assert_ne!(s04.fingerprint, acc.fingerprint);
}

/// The raw-byte `source_hash` is deliberately absent from every artifact, and
/// the canonical source the package hash is defined over is present.
#[test]
fn artifacts_carry_the_canonical_source_and_not_the_raw_byte_hash() {
    let artifacts = artifacts(&S04);
    let package = StrategyPackageWire::decode(artifacts.spkg_pb.as_slice()).expect("decode");
    assert!(package.canonical_source.contains("[identity]"));

    let ir = json(&artifacts.normalized_ir_json);
    let object = ir.as_object().expect("the IR projects to an object");
    assert!(
        !object.contains_key("source_hash"),
        "the raw-byte provenance hash must not address the artifact"
    );
    assert!(object.contains_key("canonical_source"));
    for section in [
        "identity",
        "data_contract",
        "discovery",
        "scenario",
        "entry",
        "capital_policy",
        "position_policy",
        "exit_policy",
        "execution_requirements",
        "validation_contract",
        "policy_refs",
        "features",
    ] {
        assert!(
            object.contains_key(section),
            "{section} missing from the IR"
        );
    }
    assert!(!artifacts.spkg_json.contains("\"source_hash\""));
}

// ------------------------------------------------------------ (b) determinism

/// Lowering is a pure function: the same source yields the same bytes.
#[test]
fn lowering_is_byte_deterministic_across_runs() {
    for source in [&*S04, &*ACC] {
        assert_eq!(artifacts(source), artifacts(source));
    }
}

/// Canonical JSON means sorted keys, at every depth, in every artifact.
#[test]
fn every_json_artifact_has_sorted_keys() {
    let artifacts = artifacts(&ACC);
    for (name, text) in [
        ("normalized_ir.json", &artifacts.normalized_ir_json),
        ("strategy.spkg.json", &artifacts.spkg_json),
        (MANIFEST_JSON, &artifacts.manifest_json),
    ] {
        assert_sorted_keys(name, &json(text));
    }
}

/// Walks a JSON tree and asserts every object's keys are emitted in order.
fn assert_sorted_keys(path: &str, value: &serde_json::Value) {
    match value {
        serde_json::Value::Object(map) => {
            let keys: Vec<&String> = map.keys().collect();
            let mut sorted = keys.clone();
            sorted.sort();
            assert_eq!(keys, sorted, "{path} keys are not sorted");
            for (key, child) in map {
                assert_sorted_keys(&format!("{path}.{key}"), child);
            }
        }
        serde_json::Value::Array(items) => {
            for (index, child) in items.iter().enumerate() {
                assert_sorted_keys(&format!("{path}[{index}]"), child);
            }
        }
        _ => {}
    }
}

// ------------------------------------------------------- (c) reformat invariance

/// Comments and key order are authoring conveniences. The artifact a registry
/// stores under `package_id` must not move when they change, or one content
/// address would name two different files.
#[test]
fn comments_and_key_order_do_not_move_any_artifact() {
    let original = artifacts(&S04);

    let restyled = S04
        .replace(
            "[identity]\nstrategy_id = \"S04_SWING_BREAKOUT\"",
            "[identity]\n# authored in the other order\nversion = \"1.0.0\"\nstrategy_id = \"S04_SWING_BREAKOUT\"",
        )
        .replacen("version = \"1.0.0\"\n\n[data_contract]", "\n[data_contract]", 1);
    assert_ne!(restyled, *S04, "the rewrite must really be a rewrite");
    let rewritten = artifacts(&restyled);

    assert_eq!(original.spkg_pb, rewritten.spkg_pb);
    assert_eq!(original.spkg_json, rewritten.spkg_json);
    assert_eq!(original.manifest_json, rewritten.manifest_json);
    assert_eq!(original.normalized_ir_json, rewritten.normalized_ir_json);

    // A change of meaning still moves the artifact.
    let bumped = artifacts(&S04.replacen("version = \"1.0.0\"", "version = \"1.1.0\"", 1));
    assert_ne!(original.spkg_pb, bumped.spkg_pb);
    assert_ne!(original.manifest_json, bumped.manifest_json);
}

// -------------------------------------------------------------- (d) manifest

/// The manifest is what a loader reads before the package, so every field it
/// decides on has to be there — named, not inferred.
#[test]
fn the_manifest_is_complete_and_carries_the_compatibility_matrix() {
    let artifacts = artifacts(&S04);
    let manifest = json(&artifacts.manifest_json);
    let object = manifest.as_object().expect("manifest is an object");

    let expected: BTreeSet<&str> = [
        // stock_domain::package::PackageManifest, 1:1.
        "package_id",
        "strategy_id",
        "version",
        "compiler_version",
        "source_hash",
        "config_hash",
        "feature_revision",
        "engine_compatibility",
        "created_at_ns",
        // Lowering-owned additions.
        "normalized_hash",
        "dependency_versions",
        "runtime_compatibility",
        "ir_hash",
    ]
    .into_iter()
    .collect();
    let actual: BTreeSet<&str> = object.keys().map(String::as_str).collect();
    assert_eq!(actual, expected);

    let package = StrategyPackageWire::decode(artifacts.spkg_pb.as_slice()).expect("decode");
    assert_eq!(object["package_id"], package.package_hash.as_str());
    assert_eq!(object["strategy_id"], "S04_SWING_BREAKOUT");
    assert_eq!(object["version"], "1.0.0");
    assert_eq!(object["compiler_version"], "0.1.0");
    assert_eq!(object["engine_compatibility"], "0.1.0");
    assert_eq!(object["created_at_ns"], 1_758_400_000_000_000_000_i64);
    assert_eq!(
        object["feature_revision"],
        package.feature_revision.as_str()
    );

    // `normalized_hash` really is the digest of the fourth artifact.
    assert_eq!(
        object["normalized_hash"],
        hex::encode(Sha256::digest(artifacts.normalized_ir_json.as_bytes())).as_str()
    );
    // A loader reads the manifest before the package, so the body digest it
    // names has to be the package's own — otherwise the manifest could vouch
    // for an artifact it was not emitted with.
    assert_eq!(object["ir_hash"], package.ir_hash.as_str());

    for field in ["source_hash", "config_hash", "normalized_hash", "ir_hash"] {
        let value = object[field].as_str().unwrap_or_else(|| panic!("{field}"));
        assert_eq!(value.len(), 64, "{field}");
        assert!(value.chars().all(|c| c.is_ascii_hexdigit()), "{field}");
    }

    // The frozen dependency set is the one the package hash was computed over.
    let dependencies: BTreeMap<String, String> =
        serde_json::from_value(object["dependency_versions"].clone()).expect("dependency map");
    assert_eq!(dependencies, package.dependency_versions);
    for key in [
        "compiler",
        "engine",
        "feature_contract",
        "normalizer",
        "stock_domain_abi",
    ] {
        assert!(dependencies.contains_key(key), "{key}");
    }

    // IN-0075 compatibility matrix.
    let matrix = object["runtime_compatibility"]
        .as_object()
        .expect("runtime_compatibility");
    let matrix_keys: BTreeSet<&str> = matrix.keys().map(String::as_str).collect();
    assert_eq!(
        matrix_keys,
        [
            "min_runtime_abi",
            "max_runtime_abi",
            "required_feature_contract",
            "execution_semantics",
        ]
        .into_iter()
        .collect::<BTreeSet<&str>>()
    );
    assert_eq!(matrix["min_runtime_abi"], stock_domain::abi::ABI_VERSION);
    assert_eq!(matrix["max_runtime_abi"], stock_domain::abi::ABI_VERSION);
    assert_eq!(
        matrix["required_feature_contract"],
        package.feature_revision.as_str()
    );
    assert_eq!(matrix["execution_semantics"], "1.0.0");
}

/// The frozen machine-readable contract must accept the artifact the compiler
/// itself emits. `GPT-AUTO-CHECK-0009` found the opposite: lowering emitted
/// thirteen fields while `$defs/manifest` declared nine and closed the object,
/// so every freshly lowered manifest was invalid under the very schema that is
/// supposed to govern activation. The expectation below is read out of the
/// schema file rather than typed here, so the next field added on either side
/// fails this test instead of drifting in silence.
#[test]
fn the_schema_accepts_exactly_the_manifest_lowering_emits() {
    let emitted = json(&artifacts(&S04).manifest_json);
    let emitted_keys: BTreeSet<&str> = emitted
        .as_object()
        .expect("manifest is an object")
        .keys()
        .map(String::as_str)
        .collect();

    let schema: serde_json::Value =
        serde_json::from_str(PACKAGE_SCHEMA).expect("package schema is JSON");
    let manifest_def = &schema["$defs"]["manifest"];

    assert_eq!(
        keys(&manifest_def["properties"]),
        emitted_keys,
        "$defs/manifest.properties != the emitted manifest's keys"
    );
    assert_eq!(
        names(&manifest_def["required"]),
        emitted_keys,
        "$defs/manifest.required != the emitted manifest's keys"
    );
    // An open object would let the drift this test exists for return as an
    // unchecked extra field (`GPT-AUTO-CHECK-0009` P0 item 4).
    assert_eq!(
        manifest_def["additionalProperties"],
        serde_json::Value::Bool(false)
    );

    // The IN-0075 matrix is a closed object of its own, for the same reason.
    let matrix_keys: BTreeSet<&str> = emitted["runtime_compatibility"]
        .as_object()
        .expect("runtime_compatibility is an object")
        .keys()
        .map(String::as_str)
        .collect();
    let matrix_def = &manifest_def["properties"]["runtime_compatibility"];
    assert_eq!(keys(&matrix_def["properties"]), matrix_keys);
    assert_eq!(names(&matrix_def["required"]), matrix_keys);
    assert_eq!(
        matrix_def["additionalProperties"],
        serde_json::Value::Bool(false)
    );

    // `dependency_versions` is a map, so its values are typed by a subschema;
    // `true` there would accept a dependency pinned to an object or a number.
    let dependencies = &manifest_def["properties"]["dependency_versions"];
    assert_eq!(dependencies["additionalProperties"]["type"], "string");
    assert_eq!(dependencies["additionalProperties"]["minLength"], 1);
    assert_eq!(dependencies["minProperties"], 1);
}

/// The fixture the Python `jsonschema` check validates is this artifact and not
/// a hand-written lookalike, so a manifest change cannot pass here and keep the
/// Python side testing a stale document
/// (`tests/unit/test_strategy_package_schema_equivalence.py`).
///
/// Regenerating it — only when the emitted manifest is *meant* to move: print
/// `artifacts(&S04).manifest_json` from a scratch test with `-- --nocapture`
/// and write that one line into the fixture with no trailing newline. The
/// procedure lives here because a JSON fixture cannot carry a comment and stay
/// byte-equal to the artifact.
#[test]
fn the_manifest_fixture_is_the_current_artifact() {
    // Only a trailing newline added by an editor or a checkout is tolerated;
    // the canonical JSON itself is a single line with no interior break.
    let fixture = MANIFEST_FIXTURE.trim_end_matches(['\r', '\n']);
    assert!(!fixture.contains('\n'), "the fixture must stay one line");
    assert_eq!(fixture, artifacts(&S04).manifest_json);
}

/// Sorted key set of a JSON object node.
fn keys(node: &serde_json::Value) -> BTreeSet<&str> {
    node.as_object()
        .expect("object node")
        .keys()
        .map(String::as_str)
        .collect()
}

/// Sorted set of the strings in a JSON array node.
fn names(node: &serde_json::Value) -> BTreeSet<&str> {
    node.as_array()
        .expect("array node")
        .iter()
        .map(|value| value.as_str().expect("string entry"))
        .collect()
}

// ------------------------------------------- (e) transport tamper, stale digest

/// One flipped byte inside the canonical source moves the recomputed package
/// hash, and the artifact is refused instead of loaded.
#[test]
fn a_single_tampered_byte_is_refused() {
    let mut bytes = artifacts(&S04).spkg_pb;
    assert!(
        decode_spkg(&bytes).is_ok(),
        "the untouched artifact must load"
    );

    // A same-length edit inside the embedded TOML keeps the wire framing valid,
    // so the refusal comes from the hash check and not from the decoder. The
    // needle is a TOML *key*, which exists only inside `canonical_source`:
    // every other field on the wire is addressed by number, so exactly one byte
    // in the whole artifact is touched.
    let needle = b"wait_label = ";
    let occurrences: Vec<usize> = bytes
        .windows(needle.len())
        .enumerate()
        .filter(|(_, window)| *window == needle)
        .map(|(at, _)| at)
        .collect();
    assert_eq!(
        occurrences.len(),
        1,
        "the tampered byte must be unambiguous"
    );
    bytes[occurrences[0]] = b'W';

    match decode_spkg(&bytes) {
        Err(CompileError::ArtifactHashMismatch { field }) => assert_eq!(field, "package_hash"),
        other => panic!("a tampered artifact must be refused: {other:?}"),
    }
}

/// Rewriting a declared meaning axis is refused by the fingerprint check — this
/// is how a stale artifact from an older ABI is kept out of a runtime.
#[test]
fn a_rewritten_abi_axis_is_refused() {
    let mut package = decoded(&S04);
    package
        .abi
        .as_mut()
        .expect("abi")
        .pm_policy_version
        .push_str("+tampered");
    match decode_spkg(&package.encode_to_vec()) {
        Err(CompileError::ArtifactHashMismatch { field }) => assert_eq!(field, "fingerprint"),
        other => panic!("a rewritten ABI axis must be refused: {other:?}"),
    }

    // An identity that disagrees with the ABI axis naming it is refused too.
    let mut relabelled = decoded(&S04);
    relabelled
        .identity
        .as_mut()
        .expect("identity")
        .strategy_id
        .push_str("_FORGED");
    match decode_spkg(&relabelled.encode_to_vec()) {
        Err(CompileError::ArtifactHashMismatch { field }) => {
            assert_eq!(field, "identity.strategy_id");
        }
        other => panic!("a forged identity must be refused: {other:?}"),
    }
}

/// An artifact that is not a package, or one missing the message the
/// verification needs, is a stage-11 refusal with a named artifact — never a
/// panic and never a silent empty package.
#[test]
fn a_malformed_artifact_is_refused_at_lower() {
    // Field 1 declared as a varint where a length-delimited message is expected.
    match decode_spkg(&[0x08, 0x01]) {
        Err(CompileError::ArtifactSerialize { artifact, reason }) => {
            assert_eq!(artifact, SPKG_PB);
            assert!(!reason.is_empty());
        }
        other => panic!("malformed bytes must be refused: {other:?}"),
    }

    let mut stripped = decoded(&S04);
    stripped.abi = None;
    let error = decode_spkg(&stripped.encode_to_vec()).expect_err("an artifact without an ABI");
    assert_eq!(error.code(), "ARTIFACT_SERIALIZE");
    assert_eq!(error.stage(), Stage::Lower);

    // Empty input decodes as a default message, which cannot be verified.
    assert_eq!(
        decode_spkg(&[]).expect_err("an empty artifact").stage(),
        Stage::Lower
    );
}

// ------------------------------------------------- (g) wire-body tamper (0007)

/// Rewrites a decoded package and asserts `load_spkg` refuses it on `ir_hash`.
///
/// Every case here leaves `abi`, `identity`, `canonical_source` and
/// `dependency_versions` untouched, so the fingerprint, the package hash and
/// the identity cross-check all still pass. That is the point: before `ir_hash`
/// existed these artifacts were *accepted*, which is what `GPT-AUTO-CHECK-0007`
/// reproduced.
fn wire_tamper_is_refused(what: &str, tamper: impl FnOnce(&mut StrategyPackageWire)) {
    wire_tamper_of_is_refused(&S04, what, tamper);
}

/// [`wire_tamper_is_refused`] over the artifact of `source`.
fn wire_tamper_of_is_refused(
    source: &str,
    what: &str,
    tamper: impl FnOnce(&mut StrategyPackageWire),
) {
    let mut package = decoded(source);
    let before = package.clone();
    tamper(&mut package);
    assert_ne!(package, before, "{what}: the tamper must really change it");

    // The three digests the artifact already carried are untouched, so the
    // refusal cannot be attributed to any of the pre-existing checks.
    assert_eq!(package.fingerprint, before.fingerprint, "{what}");
    assert_eq!(package.package_hash, before.package_hash, "{what}");
    assert_eq!(package.abi, before.abi, "{what}");
    assert_eq!(package.identity, before.identity, "{what}");
    assert_eq!(package.canonical_source, before.canonical_source, "{what}");

    match decode_spkg(&package.encode_to_vec()) {
        Err(CompileError::ArtifactHashMismatch { field }) => {
            assert_eq!(field, "ir_hash", "{what}");
        }
        other => panic!("{what} must be refused: {other:?}"),
    }
}

/// `GPT-AUTO-CHECK-0007` probe 1: sizing mode forged from `RISK_BASED` to
/// `TARGET_WEIGHT{9999bps, FORGED_PLAN}` while the ABI still reports
/// `RISK_BASED:...`. The package was accepted; it must now be refused.
#[test]
fn a_forged_capital_policy_is_refused() {
    wire_tamper_is_refused("forged capital_policy", |package| {
        package.capital_policy = Some(wire::CapitalPolicy {
            policy: Some(wire::capital_policy::Policy::TargetWeight(
                wire::TargetWeight {
                    target_weight_bps: Some(9_999),
                    accumulation_plan_ref: "FORGED_PLAN".to_owned(),
                },
            )),
        });
    });
}

/// `GPT-AUTO-CHECK-0007` probe 2: `data_contract.required[]` emptied, which
/// removes every capability the runtime is supposed to demand before it acts.
#[test]
fn a_cleared_required_capability_list_is_refused() {
    wire_tamper_is_refused("cleared data_contract.required", |package| {
        let contract = package.data_contract.as_mut().expect("data_contract");
        assert!(
            !contract.required.is_empty(),
            "the fixture must declare some"
        );
        contract.required.clear();
    });
}

/// One character inside an open section's opaque body. The open sections carry
/// position, exit, execution and validation policy, so "opaque to the compiler"
/// must not mean "unaddressed by the artifact's identity".
#[test]
fn a_single_edited_open_section_byte_is_refused() {
    wire_tamper_is_refused("edited position_policy body", |package| {
        let section = package.position_policy.as_mut().expect("position_policy");
        let body = section.body_toml.clone();
        // Same length, so only the content changed, not the framing: the first
        // ASCII letter of the body becomes its case-flipped twin.
        let at = body
            .char_indices()
            .find(|(_, c)| c.is_ascii_alphabetic())
            .map(|(at, _)| at)
            .expect("the body has a letter");
        let flipped: String = body
            .chars()
            .enumerate()
            .map(|(index, c)| {
                if index == at {
                    if c.is_ascii_uppercase() {
                        c.to_ascii_lowercase()
                    } else {
                        c.to_ascii_uppercase()
                    }
                } else {
                    c
                }
            })
            .collect();
        assert_eq!(flipped.len(), body.len());
        section.body_toml = flipped;
    });
}

/// A policy pin repointed at another version. `policy_refs` is how a package
/// names the exact policy modules it was verified against, so downgrading one
/// on the wire is a change of trading semantics under an unchanged identity.
#[test]
fn a_repointed_policy_ref_is_refused() {
    wire_tamper_is_refused("repointed policy_refs version", |package| {
        let key = package
            .policy_refs
            .keys()
            .next()
            .cloned()
            .expect("the fixture pins at least one policy");
        let pin = package
            .policy_refs
            .get_mut(&key)
            .expect("the pin just read");
        assert_ne!(pin.version, "9.9.9");
        pin.version = "9.9.9".to_owned();
    });
}

/// The digest only refuses *changed* bodies: an untouched artifact loads, the
/// value is stable across runs, and it does not move when the source is
/// restyled — a body digest that drifted on a comment edit would make one
/// `package_id` name two different artifacts, exactly what section (c) forbids.
#[test]
fn the_body_digest_is_stable_for_an_unchanged_package() {
    for source in [&*S04, &*ACC] {
        let emitted = artifacts(source);
        let loaded = decode_spkg(&emitted.spkg_pb).expect("the untouched artifact must load");
        assert_eq!(loaded.ir_hash.len(), 64);
        assert!(loaded.ir_hash.chars().all(|c| c.is_ascii_hexdigit()));

        // Same source, second compilation: same digest.
        let again = StrategyPackageWire::decode(artifacts(source).spkg_pb.as_slice())
            .expect("the artifact must decode");
        assert_eq!(again.ir_hash, loaded.ir_hash);

        // The JSON projection names the same digest as the pb it was made from.
        assert_eq!(json(&emitted.spkg_json)["ir_hash"], loaded.ir_hash.as_str());
    }
    assert_ne!(decoded(&S04).ir_hash, decoded(&ACC).ir_hash);

    // Comments and key order are authoring conveniences (section (c)); the
    // restyled source is the same package and keeps the same body digest.
    let restyled = S04
        .replace(
            "[identity]\nstrategy_id = \"S04_SWING_BREAKOUT\"",
            "[identity]\n# authored in the other order\nversion = \"1.0.0\"\nstrategy_id = \"S04_SWING_BREAKOUT\"",
        )
        .replacen("version = \"1.0.0\"\n\n[data_contract]", "\n[data_contract]", 1);
    assert_ne!(restyled, *S04, "the rewrite must really be a rewrite");
    assert_eq!(
        StrategyPackageWire::decode(artifacts(&restyled).spkg_pb.as_slice())
            .expect("decode")
            .ir_hash,
        decoded(&S04).ir_hash
    );
}

/// An artifact produced before `ir_hash` existed carries an empty one, and an
/// empty digest is not a pass: verification recomputes a real value and refuses
/// the mismatch. Fail-closed, not "absent means fine".
#[test]
fn a_package_without_a_body_digest_is_refused() {
    wire_tamper_is_refused("absent ir_hash", |package| {
        assert!(!package.ir_hash.is_empty());
        package.ir_hash = String::new();
    });
}

// ------------------------------------------------- (h) resealed tamper (0008)

/// The `ir_hash` algorithm, restated here exactly as `GPT-AUTO-CHECK-0008`
/// restated it in a crate outside the repository: sha256 over the domain label,
/// then `<len>:<prost encoding>` of the message with its three digest fields
/// cleared.
///
/// Reimplementing it is the point. A forger does not call the compiler's
/// private sealing function; it reproduces the public, documented construction —
/// so this helper *is* the attacker. `reseal_reproduces_the_emitted_digest`
/// keeps the restatement honest.
fn reseal(package: &StrategyPackageWire) -> String {
    let mut body = package.clone();
    body.ir_hash = String::new();
    body.fingerprint = String::new();
    body.package_hash = String::new();

    let encoded = body.encode_to_vec();
    let mut hasher = Sha256::new();
    hasher.update(b"strategy_ir_hash.v1\n");
    hasher.update(encoded.len().to_string().as_bytes());
    hasher.update(b":");
    hasher.update(&encoded);
    hex::encode(hasher.finalize())
}

/// The restatement above must be the same construction the compiler seals with,
/// or every test in this section would be refusing a digest that was simply
/// computed wrong rather than a body that was forged.
#[test]
fn reseal_reproduces_the_emitted_digest() {
    for source in [&*S04, &*ACC] {
        let package = decoded(source);
        assert_eq!(reseal(&package), package.ir_hash);
    }
}

/// The builtin policy library plus one extra policy revision.
///
/// `SWING_SCENARIO_FACTORY_V1` gains a `1.1.0`, and the fixture references it
/// by bare id, so resolution pins the newer version: the same source now
/// compiles to a different frozen dependency set. That is an incompatible
/// registry in the IN-0075 sense, and an artifact frozen against the old one
/// must not verify against it.
fn policies_with_a_newer_scenario_policy() -> PolicyRegistry {
    let mut policies = policy::builtin();
    policies
        .register(PolicySpec {
            reference: PolicyRef::new("SWING_SCENARIO_FACTORY_V1", "1.1.0", PolicyKind::Scenario),
            dependencies: Vec::new(),
            defaults: toml::Table::new(),
            required_capabilities: Vec::new(),
            features: Vec::new(),
            tier: Tier::A,
            grammar: None,
        })
        .expect("a second revision of a registered policy must register");
    policies
}

/// Rewrites a decoded package, **reseals `ir_hash` over the new body**, and
/// asserts the split the audit asked for: transport integrity still passes,
/// and the source-bound loader refuses.
///
/// Every case leaves `abi`, `identity`, `canonical_source`, `fingerprint` and
/// `package_hash` untouched, so nothing but the body moved — and the body's own
/// digest was recomputed to match it. This is the artifact
/// `GPT-AUTO-CHECK-0008` produced and `load_spkg` accepted.
fn resealed_tamper_is_refused(what: &str, tamper: impl FnOnce(&mut StrategyPackageWire)) {
    resealed_tamper_of_is_refused(&S04, what, tamper);
}

/// [`resealed_tamper_is_refused`] over the artifact of `source`.
fn resealed_tamper_of_is_refused(
    source: &str,
    what: &str,
    tamper: impl FnOnce(&mut StrategyPackageWire),
) {
    let mut package = decoded(source);
    let before = package.clone();
    tamper(&mut package);
    assert_ne!(package, before, "{what}: the tamper must really change it");

    package.ir_hash = reseal(&package);
    assert_ne!(
        package.ir_hash, before.ir_hash,
        "{what}: a resealed body must move the digest"
    );
    for (field, now, was) in [
        ("fingerprint", &package.fingerprint, &before.fingerprint),
        ("package_hash", &package.package_hash, &before.package_hash),
        (
            "canonical_source",
            &package.canonical_source,
            &before.canonical_source,
        ),
    ] {
        assert_eq!(now, was, "{what}: {field} must be untouched");
    }
    assert_eq!(package.abi, before.abi, "{what}");
    assert_eq!(package.identity, before.identity, "{what}");

    let bytes = package.encode_to_vec();
    // The self-certifying checks are all satisfied: this is exactly why a
    // digest the artifact carries cannot stand in for verification.
    assert_eq!(
        decode_spkg(&bytes).unwrap_or_else(|error| panic!("{what}: {error}")),
        package,
        "{what}: transport integrity must still accept the resealed artifact"
    );

    match load_spkg(&bytes, &context()) {
        Err(CompileError::SourceProjectionMismatch { field }) => {
            assert_eq!(field, "ir_hash", "{what}");
        }
        other => panic!("{what} must be refused by the source-bound loader: {other:?}"),
    }
}

/// `GPT-AUTO-CHECK-0008` case 1: `capital_policy` forged to
/// `TARGET_WEIGHT{9999bps, FORGED_PLAN}` and the body digest recomputed.
/// Sizing mode is the field that decides how much capital an entry consumes.
#[test]
fn a_resealed_forged_capital_policy_is_refused() {
    resealed_tamper_is_refused("resealed capital_policy", |package| {
        package.capital_policy = Some(wire::CapitalPolicy {
            policy: Some(wire::capital_policy::Policy::TargetWeight(
                wire::TargetWeight {
                    target_weight_bps: Some(9_999),
                    accumulation_plan_ref: "FORGED_PLAN".to_owned(),
                },
            )),
        });
    });
}

/// `GPT-AUTO-CHECK-0008` case 2: `data_contract.required[]` emptied and
/// resealed, which removes every capability the runtime must have before it
/// acts.
#[test]
fn a_resealed_cleared_required_capability_list_is_refused() {
    resealed_tamper_is_refused("resealed data_contract.required", |package| {
        let contract = package.data_contract.as_mut().expect("data_contract");
        assert!(
            !contract.required.is_empty(),
            "the fixture must declare some"
        );
        contract.required.clear();
    });
}

/// `GPT-AUTO-CHECK-0008` case 3: one entry/scenario semantic field. The trigger
/// guard is the expression that decides whether an armed scenario fires, so a
/// resealed rewrite of it changes when the package trades.
#[test]
fn a_resealed_entry_guard_is_refused() {
    resealed_tamper_is_refused("resealed entry.can_trigger", |package| {
        let entry = package.entry.as_mut().expect("entry");
        assert_eq!(entry.can_trigger, "close > zone_hi AND volume > 0");
        // Always true where the original demanded a breakout with volume.
        entry.can_trigger = "close > zone_hi OR volume >= 0".to_owned();
    });

    resealed_tamper_is_refused("resealed scenario.coordinates.stop", |package| {
        let coordinates = package
            .scenario
            .as_mut()
            .expect("scenario")
            .coordinates
            .as_mut()
            .expect("coordinates");
        assert_eq!(coordinates.stop.as_deref(), Some("base_low"));
        // A stop coordinate the package was never compiled with.
        coordinates.stop = Some("forged_level".to_owned());
    });
}

/// `GPT-AUTO-CHECK-0008` case 4: an open section's opaque body, resealed. The
/// open sections carry position, exit, execution and validation policy, so
/// "opaque to the compiler" must not mean "outside the proof".
#[test]
fn a_resealed_open_section_body_is_refused() {
    resealed_tamper_is_refused("resealed position_policy body", |package| {
        let section = package.position_policy.as_mut().expect("position_policy");
        let body = section.body_toml.clone();
        assert!(body.contains("stop_rule = \"RAISE_ONLY\""));
        // The stop invariant of `STRATEGY.md` §7-1, rewritten to its opposite.
        section.body_toml =
            body.replace("stop_rule = \"RAISE_ONLY\"", "stop_rule = \"WIDEN_FREELY\"");
    });
}

/// The untouched artifact passes the source-bound check, and the compilation
/// that proved it is returned for the activation consumer to read — the same
/// package, not a second one.
#[test]
fn an_untouched_artifact_verifies_and_carries_its_compilation() {
    for source in [&*S04, &*ACC] {
        let emitted = artifacts(source);
        let verified =
            load_spkg(&emitted.spkg_pb, &context()).expect("the untouched artifact must verify");

        // The recompilation reproduced the artifact's identity, so the IR the
        // consumer reads is the one the stored bytes were addressed by.
        assert_eq!(verified.compiled.package_hash, verified.wire.package_hash);
        assert_eq!(verified.compiled.fingerprint, verified.wire.fingerprint);
        assert_eq!(
            verified.compiled.frozen.dependency_versions,
            verified.wire.dependency_versions
        );
        assert_eq!(
            verified.compiled.frozen.ir.identity.strategy_id,
            verified
                .wire
                .identity
                .as_ref()
                .expect("identity")
                .strategy_id
        );
        assert_eq!(
            verified.wire,
            decode_spkg(&emitted.spkg_pb).expect("decode")
        );
    }
}

/// Verification does not read a clock, so two callers checking one artifact at
/// different moments cannot disagree. `created_at_ns` reaches the manifest and
/// nothing on the wire, which is why the artifact's own creation time is not
/// needed to reproduce its body.
#[test]
fn verification_does_not_depend_on_the_compile_time() {
    let emitted = artifacts(&S04);
    let mut later = context();
    later.created_at_ns += 86_400_000_000_000;
    assert_ne!(later.created_at_ns, context().created_at_ns);

    let verified = load_spkg(&emitted.spkg_pb, &later).expect("a later clock must not refuse");
    assert_eq!(
        verified.wire,
        load_spkg(&emitted.spkg_pb, &context())
            .expect("verified")
            .wire
    );
}

/// An artifact frozen against one registry must not verify against another.
/// `IN-0075`: an incompatible package/runtime combination is refused before
/// activation, and a repointed policy revision is exactly such a combination —
/// the source is untouched, but it no longer compiles to this body.
#[test]
fn an_artifact_from_another_registry_is_refused() {
    let emitted = artifacts(&S04);
    let policies = policies_with_a_newer_scenario_policy();
    let other = CompileContext {
        policies: &policies,
        ..context()
    };

    // The artifact itself is intact; only the caller's registry differs.
    assert!(decode_spkg(&emitted.spkg_pb).is_ok());

    match load_spkg(&emitted.spkg_pb, &other) {
        Err(CompileError::SourceProjectionMismatch { field }) => {
            assert_eq!(field, "dependency_versions");
        }
        other => panic!("an incompatible registry must be refused: {other:?}"),
    }

    // The refusal is about the mismatch, not about the extra policy being
    // unusable: the same registry compiles the same source into its own,
    // differently pinned artifact.
    let rebuilt = compile_and_lower(&S04, &other)
        .expect("the newer policy revision must still compile")
        .1;
    assert_ne!(rebuilt.spkg_pb, emitted.spkg_pb);
    assert!(load_spkg(&rebuilt.spkg_pb, &other).is_ok());
}

/// A source that no longer compiles under the caller's context is refused by
/// the stage that refused it, not laundered into a generic artifact error: the
/// diagnostic still names where the source is unacceptable.
#[test]
fn an_artifact_whose_source_no_longer_compiles_reports_the_compile_stage() {
    let emitted = artifacts(&S04);
    let no_policies = PolicyRegistry::default();
    let empty = CompileContext {
        policies: &no_policies,
        ..context()
    };

    let error = load_spkg(&emitted.spkg_pb, &empty)
        .expect_err("an unresolvable policy library must refuse");
    assert_eq!(error.stage(), Stage::ResolveRefs);
    assert_eq!(error.code(), "UNRESOLVED_REF");
}

// -------------------------------------------------------- (f) refusal ordering

/// Both canonical packages lower to their artifacts, and the source-bound
/// loader proves each one. S04's discovery pin is frozen in
/// `dependency_versions`; the canonical ACC — compilable now that its §7-2
/// gate has a producer (`GPT-AUTO-CHECK-0005` P0 closed by production, not by
/// a laundered input) — pins no discovery rule and freezes its own scenario,
/// accumulation, position and exit policies.
#[test]
fn both_canonical_packages_lower_and_load() {
    let (s04, s04_artifacts) =
        compile_and_lower(&S04_CANONICAL, &context()).expect("the canonical S04 lowers");
    assert!(
        s04.frozen
            .dependency_versions
            .contains_key("policy:D1_BREAKOUT_DETECTORS_V1")
    );
    let (acc, acc_artifacts) =
        compile_and_lower(&ACC_CANONICAL, &context()).expect("the canonical ACC lowers");
    for pin in [
        "policy:ACC_SCENARIO_FACTORY_V1",
        "policy:EQUAL_12_TRANCHE_V1",
        "policy:ACC_PM_V1",
        "policy:ACC_EXIT_V1",
    ] {
        assert!(acc.frozen.dependency_versions.contains_key(pin), "{pin}");
    }
    assert!(
        !acc.frozen
            .dependency_versions
            .contains_key("policy:D1_BREAKOUT_DETECTORS_V1")
    );
    for (compiled, artifacts) in [(&s04, &s04_artifacts), (&acc, &acc_artifacts)] {
        let verified = load_spkg(&artifacts.spkg_pb, &context()).expect("the artifact verifies");
        assert_eq!(verified.compiled.package_hash, compiled.package_hash);
    }
    assert_ne!(s04.package_hash, acc.package_hash);
}

// ---------------------------------------------------- (i) discovery policy pin

/// The discovery-pinning fixture is the declared-only package plus the one
/// reference, so every difference between their artifacts is that reference.
#[test]
fn the_discovery_fixture_is_the_declared_only_package_plus_its_policy_ref() {
    let mut with: toml::Table = toml::from_str(&S04_DISCOVERY).expect("TOML");
    let without: toml::Table = toml::from_str(&S04).expect("TOML");
    let discovery = with
        .get_mut("discovery")
        .and_then(toml::Value::as_table_mut)
        .expect("[discovery]");
    assert_eq!(
        discovery.remove("policy_ref"),
        Some(toml::Value::String("D1_BREAKOUT_DETECTORS_V1".to_owned()))
    );
    assert_eq!(with, without);
}

/// The pin reaches every place a loader reads a policy pin: the discovery
/// section (where the runtime selects the rule), `policy_refs` under its
/// authored spelling, and the frozen `dependency_versions` of the package and
/// its manifest. The JSON projection is still the same message, and the
/// source-bound loader proves the pinned body.
#[test]
fn a_discovery_pin_is_lowered_where_the_runtime_selects_the_rule() {
    let artifacts = artifacts(&S04_DISCOVERY);
    let package = StrategyPackageWire::decode(artifacts.spkg_pb.as_slice()).expect("decode");
    assert_eq!(package.encode_to_vec(), artifacts.spkg_pb);
    let projected = serde_json::to_string(
        &serde_json::to_value(&package).expect("wire message must serialize"),
    )
    .expect("canonical JSON must serialize");
    assert_eq!(projected, artifacts.spkg_json);

    let pin = wire::PolicyRef {
        id: "D1_BREAKOUT_DETECTORS_V1".to_owned(),
        version: "1.0.0".to_owned(),
        kind: "DISCOVERY".to_owned(),
    };
    let discovery = package.discovery.as_ref().expect("discovery");
    assert_eq!(discovery.policy_ref.as_ref(), Some(&pin));
    assert_eq!(
        package.policy_refs.get("D1_BREAKOUT_DETECTORS_V1"),
        Some(&pin)
    );
    assert_eq!(
        package
            .dependency_versions
            .get("policy:D1_BREAKOUT_DETECTORS_V1")
            .map(String::as_str),
        Some("1.0.0")
    );

    let spkg = json(&artifacts.spkg_json);
    assert_eq!(spkg["discovery"]["policy_ref"]["kind"], "DISCOVERY");
    let ir = json(&artifacts.normalized_ir_json);
    assert_eq!(
        ir["discovery"]["policy_ref"]["id"],
        "D1_BREAKOUT_DETECTORS_V1"
    );
    let manifest = json(&artifacts.manifest_json);
    assert_eq!(
        manifest["dependency_versions"]["policy:D1_BREAKOUT_DETECTORS_V1"],
        "1.0.0"
    );
    assert_eq!(manifest["ir_hash"], package.ir_hash.as_str());

    let verified = load_spkg(&artifacts.spkg_pb, &context()).expect("the pinned body verifies");
    assert_eq!(verified.wire, package);
    assert_eq!(
        verified.compiled.frozen.ir.discovery.policy_ref,
        Some(PolicyRef::new(
            "D1_BREAKOUT_DETECTORS_V1",
            "1.0.0",
            PolicyKind::Discovery
        ))
    );
}

/// A package that pins no discovery rule carries no trace of the field: none
/// on the wire, no key in either JSON projection, no dependency. (Its bytes are
/// pinned by `the_manifest_fixture_is_the_current_artifact` here and by
/// `golden_policy_params.rs` `the_artifacts_are_pinned_by_digest`.) Adding the
/// pin keeps the declared meaning axes and moves the identity and the body.
#[test]
fn a_package_without_a_discovery_pin_lowers_as_before() {
    let discovery_keys: BTreeSet<&str> =
        ["context_tf", "discovery_axis", "primary_tf", "trigger_tf"]
            .into_iter()
            .collect();
    for source in [&*S04, &*ACC] {
        let artifacts = artifacts(source);
        let package = StrategyPackageWire::decode(artifacts.spkg_pb.as_slice()).expect("decode");
        assert_eq!(
            package.discovery.as_ref().expect("discovery").policy_ref,
            None
        );
        assert_eq!(
            keys(&json(&artifacts.spkg_json)["discovery"]),
            discovery_keys
        );
        assert_eq!(
            keys(&json(&artifacts.normalized_ir_json)["discovery"]),
            discovery_keys
        );
        assert!(
            package
                .policy_refs
                .values()
                .all(|pin| pin.kind != "DISCOVERY")
        );
    }

    let with = decoded(&S04_DISCOVERY);
    let without = decoded(&S04);
    assert_eq!(with.fingerprint, without.fingerprint);
    assert_eq!(with.abi, without.abi);
    assert_ne!(with.canonical_source, without.canonical_source);
    assert_ne!(with.package_hash, without.package_hash);
    assert_ne!(with.ir_hash, without.ir_hash);
    assert_eq!(
        with.dependency_versions.len(),
        without.dependency_versions.len() + 1
    );
}

/// The discovery pin is inside the body digest and inside the source-bound
/// proof. Stripping it, repointing its version, or giving a package one its
/// source never declared is refused — by transport integrity while the stored
/// digest is stale, by `load_spkg` once the digest is resealed.
#[test]
fn a_tampered_discovery_pin_is_refused() {
    let strip = |package: &mut StrategyPackageWire| {
        let discovery = package.discovery.as_mut().expect("discovery");
        assert!(discovery.policy_ref.is_some());
        discovery.policy_ref = None;
    };
    wire_tamper_of_is_refused(&S04_DISCOVERY, "stripped discovery pin", strip);
    resealed_tamper_of_is_refused(&S04_DISCOVERY, "resealed stripped discovery pin", strip);

    let repoint = |package: &mut StrategyPackageWire| {
        let discovery = package.discovery.as_mut().expect("discovery");
        let pin = discovery.policy_ref.as_mut().expect("pinned");
        pin.version = "9.9.9".to_owned();
    };
    wire_tamper_of_is_refused(&S04_DISCOVERY, "repointed discovery pin", repoint);
    resealed_tamper_of_is_refused(&S04_DISCOVERY, "resealed repointed discovery pin", repoint);

    let forge = |package: &mut StrategyPackageWire| {
        let discovery = package.discovery.as_mut().expect("discovery");
        assert!(discovery.policy_ref.is_none());
        discovery.policy_ref = Some(wire::PolicyRef {
            id: "D1_BREAKOUT_DETECTORS_V1".to_owned(),
            version: "1.0.0".to_owned(),
            kind: "DISCOVERY".to_owned(),
        });
    };
    wire_tamper_of_is_refused(&S04, "forged discovery pin", forge);
    resealed_tamper_of_is_refused(&S04, "resealed forged discovery pin", forge);
}

/// A discovery rule is a plug-in: a verifier whose registry lacks it refuses
/// the artifact that pins it — at the stage that cannot resolve the source,
/// not as a generic artifact error — and still verifies every artifact that
/// does not pin it.
#[test]
fn a_registry_without_the_rule_refuses_only_the_packages_that_pin_it() {
    let mut policies = policy::builtin();
    let removed = policies.specs.remove(&(
        "D1_BREAKOUT_DETECTORS_V1".to_owned(),
        policy::BUILTIN_VERSION.to_owned(),
    ));
    assert!(removed.is_some());
    let without_rule = CompileContext {
        policies: &policies,
        ..context()
    };

    let error = load_spkg(&artifacts(&S04_DISCOVERY).spkg_pb, &without_rule)
        .expect_err("the pinned rule is not in this registry");
    assert_eq!(error.stage(), Stage::ResolveRefs);
    assert_eq!(
        error,
        CompileError::UnresolvedRef {
            kind: "DISCOVERY".to_owned(),
            reference: "D1_BREAKOUT_DETECTORS_V1".to_owned(),
        }
    );
    for source in [&*S04, &*ACC] {
        assert!(load_spkg(&artifacts(source).spkg_pb, &without_rule).is_ok());
    }
}
