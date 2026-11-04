//! Stage 11 — lowering a compiled package to its four artifacts.
//!
//! [`lower`] is pure: it returns bytes and strings and writes nothing. Where the
//! artifacts live, how they are named on disk and when they are published belong
//! to the CLI / registry slice, so this crate never opens a file.
//!
//! # What each artifact is for
//!
//! | artifact | role |
//! |---|---|
//! | `normalized_ir.json` | the fully expanded IR (`STRATEGY.md` §3-5 layer ②: "완전 전개본 — `spkg.json` 감사 투영과 별개로 존재해야 한다") |
//! | `strategy.spkg.pb` | layer ③, the canonical runtime artifact |
//! | `strategy.spkg.json` | the human-audit projection of exactly that message |
//! | `manifest.json` | what a loader reads *before* the package, including the IN-0075 compatibility matrix |
//!
//! `strategy.spkg.json` is serialized from the generated Protobuf types rather
//! than re-derived from the IR. Deriving it twice would let the two projections
//! disagree while both look correct; deriving it once makes "same content" a
//! property of the code instead of a claim in a comment.
//!
//! # Determinism
//!
//! Every artifact is a pure function of [`CompiledPackage`], byte for byte:
//!
//! * JSON goes through [`serde_json::Value`], whose object map is a `BTreeMap`,
//!   so keys are emitted in sorted order regardless of struct declaration order.
//! * Protobuf maps are generated as `BTreeMap` (`build.rs`), so map entries
//!   encode in key order rather than in `HashMap` iteration order.
//! * The open sections' bodies are re-canonicalized through
//!   [`stock_domain::package::normalize_source`] — the same normalizer the
//!   package hash is defined over — so their key order cannot depend on how the
//!   `toml` crate happened to store the parsed table.
//!
//! # The three digests an artifact carries
//!
//! | digest | input | what it pins |
//! |---|---|---|
//! | `fingerprint` | the fifteen [`SemanticAbiV1`] axes | what a decision *means* |
//! | `package_hash` | `canonical_source` + frozen dependency versions + compiler | which source produced it |
//! | `ir_hash` | the encoded wire body, all three digests cleared | what the runtime actually executes |
//!
//! The first two are computed from *declarations*, so neither reads the wire
//! fields a runtime consumes: `capital_policy`, `data_contract`, `scenario`,
//! `entry`, `features`, `policy_refs` and the four open sections are all
//! downstream projections of the source. A forged `capital_policy` or an
//! emptied `data_contract.required[]` therefore kept the accepted identity
//! (`GPT-AUTO-CHECK-0007`). [`ir_hash`] digests the body itself, so *editing a
//! field and leaving the stored digest behind* moves it.
//!
//! # Why three self-carried digests are not a verification
//!
//! All three are computed from fields the artifact itself carries, so all three
//! are **self-certifying**: a writer who edits the body and recomputes
//! `ir_hash` satisfies every one of them (`GPT-AUTO-CHECK-0008` reproduced
//! exactly that, resealing a forged `capital_policy` and an emptied
//! `required[]`). That is why the two entry points are named apart:
//!
//! | entry point | proves | does not prove |
//! |---|---|---|
//! | [`decode_spkg`] | the bytes decode and the stored digests are the ones this content produces — transport integrity | that the body is the projection of the source it carries |
//! | [`load_spkg`] | the body **is** what recompiling the embedded `canonical_source` produces, under the caller's registries | nothing about files it was not given (the manifest, the on-disk bytes) |
//!
//! Only [`load_spkg`] returns a [`VerifiedPackage`], and only that value is
//! eligible for Registry/ActiveSet activation.
//!
//! # Why the raw-byte `source_hash` is not in any artifact
//!
//! [`NormalizedStrategyIr::source_hash`](crate::ir::NormalizedStrategyIr::source_hash)
//! records *which authoring bytes arrived*, so a comment-only edit moves it.
//! The artifacts are addressed by `package_hash`, which is comment- and
//! key-order-invariant by contract, so keeping that field would let two
//! byte-different artifacts share one content address — a registry storing
//! `PackageRecord { package_id, artifact_path }` could then hold two different
//! files under one id. [`crate::fingerprint`]'s `config_hash` already removes
//! the same field for the same reason. The value is not lost: it stays on the
//! in-memory [`CompiledPackage`] for the registry to record as provenance
//! alongside the artifact.
//!
//! # Why the enum fields are strings
//!
//! `stock_domain`'s contract strings (`code()`) are the shared vocabulary of the
//! JSON schema, the Parquet columns, the Protobuf payloads and the Python
//! `stockcore` wheel. A parallel proto enum would be a second vocabulary that can
//! drift, and its unknown value would decode to `_UNSPECIFIED` — a silent
//! downgrade of exactly the kind `.claude/rules/principles.md` §D forbids.

use prost::Message;
use sha2::{Digest, Sha256};
use stock_domain::abi::{ABI_VERSION, SemanticAbiV1};
use stock_domain::capital::CapitalPolicy;
use stock_domain::package::{normalize_source, package_hash};

use crate::error::CompileError;
use crate::fingerprint::COMPILE_TIME_DATA_REVISION;
use crate::freeze::DEP_COMPILER;
use crate::ir::{
    CompileContext, CompiledPackage, FamilyGate, FeatureRequirement, InvalidationGuard,
    NormalizedCapabilityRequirement, NormalizedDataContract, NormalizedDiscovery, NormalizedEntry,
    NormalizedScenario, NormalizedStrategyIr, OpenSection,
};
use crate::registry::policy::PolicyRef;
use crate::units::unit_code;
use crate::wire;

/// Canonical runtime artifact file name.
pub const SPKG_PB: &str = "strategy.spkg.pb";
/// Human-audit projection file name.
pub const SPKG_JSON: &str = "strategy.spkg.json";
/// Compatibility record file name.
pub const MANIFEST_JSON: &str = "manifest.json";
/// Fully expanded IR file name.
pub const NORMALIZED_IR_JSON: &str = "normalized_ir.json";

/// The four artifacts, as bytes and text. Nothing here has been written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Artifacts {
    /// `strategy.spkg.pb` — encoded [`wire::StrategyPackage`].
    pub spkg_pb: Vec<u8>,
    /// `strategy.spkg.json` — the same message, projected to canonical JSON.
    pub spkg_json: String,
    /// `manifest.json` — canonical JSON of [`wire::PackageManifest`].
    pub manifest_json: String,
    /// `normalized_ir.json` — canonical JSON of the normalized IR.
    pub normalized_ir_json: String,
}

/// Lowers a compiled package to its four artifacts.
pub fn lower(compiled: &CompiledPackage) -> Result<Artifacts, CompileError> {
    // The IR digest is an input to the manifest, so it is produced first.
    let normalized_ir_json = normalized_ir_json(&compiled.frozen.ir)?;
    let normalized_hash = hex::encode(Sha256::digest(normalized_ir_json.as_bytes()));

    // Sealed before anything is projected from it, so `spkg.pb`, `spkg.json`
    // and `manifest.json` all carry one value.
    let package = sealed_package(compiled)?;
    let spkg_json = canonical_json(SPKG_JSON, &package)?;
    let mut spkg_pb = Vec::with_capacity(package.encoded_len());
    // `Vec` grows, so this cannot fail today; it is still handled, because the
    // compiler does not unwrap on a fallible call (`IMP-CODE-RULES` §10).
    package
        .encode(&mut spkg_pb)
        .map_err(|err| CompileError::ProtoEncode(err.to_string()))?;

    let manifest_json = canonical_json(
        MANIFEST_JSON,
        &manifest(compiled, &normalized_hash, &package.ir_hash),
    )?;

    Ok(Artifacts {
        spkg_pb,
        spkg_json,
        manifest_json,
        normalized_ir_json,
    })
}

/// Decodes `strategy.spkg.pb` and checks its **transport integrity**: that the
/// bytes are a package, and that each digest it stores is the one its own
/// content produces.
///
/// Every input read here is carried by the artifact being checked, so this is a
/// self-consistency check and nothing more. It catches a corrupted byte, a
/// half-updated field and a stale digest:
///
/// * the fingerprint, from the embedded [`wire::SemanticAbi`];
/// * the package hash, from `canonical_source` + `dependency_versions` + the
///   `compiler` dependency entry — the exact inputs
///   [`stock_domain::package::package_hash`] is defined over;
/// * `identity`, against the two ABI axes that name it, so an artifact cannot
///   claim a strategy id its fingerprint was not computed for;
/// * `ir_hash`, from the encoded body, so an executable wire field
///   (`capital_policy`, `data_contract`, `scenario`, `entry`, `features`,
///   `policy_refs`, the open sections) cannot be rewritten while the stored
///   body digest is left behind (`GPT-AUTO-CHECK-0007`).
///
/// It does **not** verify that the body is the projection of the
/// `canonical_source` the artifact carries: a writer who edits the body and
/// recomputes `ir_hash` passes every check above (`GPT-AUTO-CHECK-0008`). Use
/// [`load_spkg`] for that, and do not treat this function's `Ok` as a
/// verification.
///
/// The returned value is a **transport** shape (`IMP-CODE-RULES` §1): proto3 has
/// no required fields, so execution code must convert it before use rather than
/// consume it directly.
pub fn decode_spkg(bytes: &[u8]) -> Result<wire::StrategyPackage, CompileError> {
    let package =
        wire::StrategyPackage::decode(bytes).map_err(|err| CompileError::ArtifactSerialize {
            artifact: SPKG_PB.to_owned(),
            reason: format!("not a stock.strategy.v1.StrategyPackage: {err}"),
        })?;
    verify(&package)?;
    Ok(package)
}

/// An artifact whose executable body was **proved** to be the projection of the
/// source it carries, together with the compilation that proved it.
///
/// The two values belong to one another by construction, and both are kept
/// because they answer different questions: `wire` is the artifact as it
/// arrived — the bytes a registry stores and addresses — while `compiled` is
/// the typed IR an activation consumer reads instead of interpreting the
/// transport shape (`IMP-CODE-RULES` §1).
#[derive(Clone, Debug, PartialEq)]
pub struct VerifiedPackage {
    /// The decoded artifact, transport-checked and source-bound.
    pub wire: wire::StrategyPackage,
    /// The recompilation of `wire.canonical_source` that reproduced it.
    pub compiled: CompiledPackage,
}

/// Decodes `strategy.spkg.pb` and proves its executable body is the
/// deterministic projection of the `canonical_source` it carries.
///
/// # How the proof works
///
/// [`crate::compile`] is pure: no clock, no filesystem, no environment, every
/// input borrowed from `ctx`. So recompiling the embedded source with the
/// caller's registries and versions and re-lowering it reproduces the artifact
/// **byte for byte** if and only if the artifact really is that source's
/// projection. Comparing the recompiled values against the stored ones is
/// therefore a source→wire correspondence proof, not another self-certification:
/// the compiler, not the artifact, supplies the expected body.
///
/// Four values are compared, in the order that gives the most specific
/// diagnostic first:
///
/// | field | what a mismatch means |
/// |---|---|
/// | `dependency_versions` | the caller's registries/engine are not the ones the artifact was frozen against — a different `policy:<id>` pin, `feature_contract` revision, `engine`, `normalizer` or `stock_domain_abi` (IN-0075 compatibility matrix) |
/// | `fingerprint` | the fifteen declared ABI axes do not come out the same |
/// | `package_hash` | the source/dependency identity does not come out the same |
/// | `ir_hash` | the bodies differ — everything the runtime executes is inside this one |
///
/// `ir_hash` is last because it covers the whole body and therefore also moves
/// whenever one of the narrower three moves. Reaching it means the identity and
/// the frozen dependency set already agree, so a mismatch there is precisely
/// "this body is not the one that source compiles to" — the resealed forgery.
///
/// Together with the digest equality [`decode_spkg`] already established for
/// each side, equal `ir_hash` means equal wire bodies, so the returned `wire`
/// and the recompiled package are the same message.
///
/// # Why no clock value is needed
///
/// [`CompileContext::created_at_ns`] reaches only
/// [`CompiledPackage::manifest`]`.created_at_ns`, which lowering writes into
/// `manifest.json` alone; no field of [`wire::StrategyPackage`] is derived from
/// it. Verification is therefore time-independent and the caller's `ctx` is used
/// unchanged — two callers checking one artifact at different moments cannot
/// disagree. The artifact's own creation time lives in `manifest.json`, which
/// this function is not given; `VerifiedPackage::compiled.manifest.created_at_ns`
/// is consequently the caller's value, not the artifact's provenance.
///
/// # Refusals
///
/// * the embedded source no longer compiles under `ctx` — the stage that
///   refused it reports it, exactly as it would for authoring input. A package
///   that declares `execution_requirements.engine_compatibility` and meets a
///   different `ctx.engine_version` is refused there as
///   [`CompileError::EngineIncompatible`], before any comparison.
/// * the artifact fails transport integrity — [`CompileError::ArtifactHashMismatch`].
/// * a compared value disagrees — [`CompileError::SourceProjectionMismatch`].
pub fn load_spkg(bytes: &[u8], ctx: &CompileContext<'_>) -> Result<VerifiedPackage, CompileError> {
    let artifact = decode_spkg(bytes)?;
    let compiled = crate::compile(&artifact.canonical_source, ctx)?;
    let recompiled = sealed_package(&compiled)?;

    let mismatch = |field: &str| CompileError::SourceProjectionMismatch {
        field: field.to_owned(),
    };
    if recompiled.dependency_versions != artifact.dependency_versions {
        return Err(mismatch("dependency_versions"));
    }
    if recompiled.fingerprint != artifact.fingerprint {
        return Err(mismatch("fingerprint"));
    }
    if recompiled.package_hash != artifact.package_hash {
        return Err(mismatch("package_hash"));
    }
    if recompiled.ir_hash != artifact.ir_hash {
        return Err(mismatch("ir_hash"));
    }
    Ok(VerifiedPackage {
        wire: artifact,
        compiled,
    })
}

/// The wire package with its body digest sealed — the single definition of
/// "what this compilation lowers to", shared by [`lower`] (which emits it) and
/// [`load_spkg`] (which compares against it). One definition, so the verifier
/// cannot drift from the writer.
fn sealed_package(compiled: &CompiledPackage) -> Result<wire::StrategyPackage, CompileError> {
    let mut package = strategy_package(compiled)?;
    package.ir_hash = ir_hash(&package)?;
    Ok(package)
}

fn verify(package: &wire::StrategyPackage) -> Result<(), CompileError> {
    let absent = |what: &str| CompileError::ArtifactSerialize {
        artifact: SPKG_PB.to_owned(),
        reason: format!("{what} is absent, so the artifact cannot be verified"),
    };

    let wire_abi = package.abi.as_ref().ok_or_else(|| absent("abi"))?;
    if stock_domain::fingerprint::compute(&abi_from_wire(wire_abi), COMPILE_TIME_DATA_REVISION)
        != package.fingerprint
    {
        return Err(CompileError::ArtifactHashMismatch {
            field: "fingerprint".to_owned(),
        });
    }

    let compiler_version = package
        .dependency_versions
        .get(DEP_COMPILER)
        .ok_or_else(|| absent(&format!("dependency_versions[{DEP_COMPILER}]")))?;
    let dependencies: Vec<(String, String)> = package
        .dependency_versions
        .iter()
        .map(|(name, version)| (name.clone(), version.clone()))
        .collect();
    if package_hash(&package.canonical_source, &dependencies, compiler_version)
        != package.package_hash
    {
        return Err(CompileError::ArtifactHashMismatch {
            field: "package_hash".to_owned(),
        });
    }

    let identity = package
        .identity
        .as_ref()
        .ok_or_else(|| absent("identity"))?;
    if identity.strategy_id != wire_abi.strategy_id {
        return Err(CompileError::ArtifactHashMismatch {
            field: "identity.strategy_id".to_owned(),
        });
    }
    if identity.version != wire_abi.strategy_version {
        return Err(CompileError::ArtifactHashMismatch {
            field: "identity.version".to_owned(),
        });
    }

    // Last on purpose. `ir_hash` covers the whole body, so it also moves when
    // `canonical_source` or the ABI moves; running it after the two narrow
    // digests keeps the diagnostic pointing at the field that actually changed
    // instead of collapsing every tamper into one code. Reaching this line
    // means the declared identity is self-consistent, so a mismatch here is
    // precisely "the body is not the one this identity was issued for".
    if ir_hash(package)? != package.ir_hash {
        return Err(CompileError::ArtifactHashMismatch {
            field: "ir_hash".to_owned(),
        });
    }
    Ok(())
}

/// Domain label of the body digest, framed ahead of the payload so that this
/// hash input cannot coincide with any other sha256 input in the project.
const IR_HASH_LABEL: &str = "strategy_ir_hash.v1";

/// Lower-case sha256 hex over:
///
/// ```text
/// "strategy_ir_hash.v1\n"
/// "<len>:<prost encoding of StrategyPackage, the three digest fields cleared>"
/// ```
///
/// # Why the encoding is deterministic
///
/// The input is the artifact's own canonical encoding, not a second rendering
/// that could disagree with it:
///
/// * `prost` generates `encode_raw` as a straight-line sequence in **field
///   number order** — `prost-derive` sorts the fields by their minimum tag
///   before emitting it (`prost-derive-0.14.4/src/lib.rs:91`,
///   `fields.sort_by_key(|(_, field)| field.tags().into_iter().min())`) — so the
///   order is fixed by the `.proto`, not by struct declaration order or by any
///   runtime state.
/// * Map fields are generated as `BTreeMap` (`build.rs` `btree_map(["."])`), so
///   `policy_refs` and `dependency_versions` encode in key order rather than in
///   `HashMap` iteration order.
/// * Cleared fields are proto3 scalar strings at their default value, which
///   `prost` omits entirely — so "cleared" is byte-identical on every run
///   rather than "an empty string somewhere in the middle".
/// * Every other field is already byte-deterministic, which
///   `lowering_is_byte_deterministic_across_runs` asserts on the whole artifact.
///
/// # Why the three digest fields are cleared
///
/// `ir_hash` is a field of the message it digests, so it cannot digest itself.
/// `fingerprint` and `package_hash` are cleared with it for one reason: the
/// alternative is a fixed sealing order (body → `ir_hash`, then identity), and
/// then re-verifying the artifact would require reproducing that order exactly.
/// Clearing all three makes the digest a function of the *body only*, which is
/// the property the check needs and the one a reader can restate in a sentence.
/// The other two digests are not left unchecked — [`verify`] recomputes each of
/// them from its own inputs before it reaches this one.
///
/// # Why the framing
///
/// `stock_domain::package::framed` — the `<len>:<value>` convention shared by
/// the fingerprint and the package hash — is `pub(crate)` to `stock_domain`, so
/// it is restated here over bytes rather than imported. The length prefix is
/// redundant for a single trailing payload, and it is kept anyway so that this
/// digest reads as the same construction as the other two; the label in front
/// of it is what actually does the work, separating this input from the
/// `config.v1` and `semantic_abi.v1` inputs.
fn ir_hash(package: &wire::StrategyPackage) -> Result<String, CompileError> {
    let mut body = package.clone();
    body.ir_hash = String::new();
    body.fingerprint = String::new();
    body.package_hash = String::new();

    let mut encoded = Vec::with_capacity(body.encoded_len());
    // As in `lower`: encoding into a `Vec` cannot fail today, and is still
    // handled rather than unwrapped (`IMP-CODE-RULES` §10).
    body.encode(&mut encoded)
        .map_err(|err| CompileError::ProtoEncode(err.to_string()))?;

    let mut hasher = Sha256::new();
    hasher.update(IR_HASH_LABEL.as_bytes());
    hasher.update(b"\n");
    hasher.update(encoded.len().to_string().as_bytes());
    hasher.update(b":");
    hasher.update(&encoded);
    Ok(hex::encode(hasher.finalize()))
}

/// `normalized_ir.json` — the fully expanded IR minus the raw-byte
/// `source_hash` (see the module docs).
fn normalized_ir_json(ir: &NormalizedStrategyIr) -> Result<String, CompileError> {
    let fail = |err: serde_json::Error| CompileError::ArtifactSerialize {
        artifact: NORMALIZED_IR_JSON.to_owned(),
        reason: err.to_string(),
    };
    let mut tree = serde_json::to_value(ir).map_err(fail)?;
    if let Some(object) = tree.as_object_mut() {
        object.remove("source_hash");
    }
    serde_json::to_string(&tree).map_err(fail)
}

/// Sorted-key JSON, through [`serde_json::Value`] so the key order is the map's
/// and not the struct's declaration order.
fn canonical_json<T: serde::Serialize>(artifact: &str, value: &T) -> Result<String, CompileError> {
    let fail = |err: serde_json::Error| CompileError::ArtifactSerialize {
        artifact: artifact.to_owned(),
        reason: err.to_string(),
    };
    let tree = serde_json::to_value(value).map_err(fail)?;
    serde_json::to_string(&tree).map_err(fail)
}

fn strategy_package(compiled: &CompiledPackage) -> Result<wire::StrategyPackage, CompileError> {
    let ir = &compiled.frozen.ir;
    Ok(wire::StrategyPackage {
        identity: Some(wire::Identity {
            strategy_id: ir.identity.strategy_id.clone(),
            version: ir.identity.version.clone(),
        }),
        data_contract: Some(data_contract(&ir.data_contract)),
        discovery: Some(discovery(&ir.discovery)),
        scenario: Some(scenario(&ir.scenario)),
        entry: Some(entry(&ir.entry)),
        capital_policy: Some(capital_policy(&ir.capital_policy)),
        position_policy: Some(open_section("position_policy", &ir.position_policy)?),
        exit_policy: Some(open_section("exit_policy", &ir.exit_policy)?),
        execution_requirements: Some(open_section(
            "execution_requirements",
            &ir.execution_requirements,
        )?),
        validation_contract: Some(open_section(
            "validation_contract",
            &ir.validation_contract,
        )?),
        policy_refs: ir
            .policy_refs
            .iter()
            .map(|(authored, pin)| (authored.clone(), policy_ref(pin)))
            .collect(),
        features: ir.features.iter().map(feature).collect(),
        canonical_source: ir.canonical_source.clone(),
        dependency_versions: compiled.frozen.dependency_versions.clone(),
        feature_revision: compiled.frozen.feature_revision.clone(),
        abi: Some(abi_to_wire(&compiled.abi)),
        fingerprint: compiled.fingerprint.clone(),
        package_hash: compiled.package_hash.clone(),
        // Sealed by [`lower`] once the body above is complete; a body digest
        // cannot be filled by the function that is still building the body.
        ir_hash: String::new(),
    })
}

fn manifest(
    compiled: &CompiledPackage,
    normalized_hash: &str,
    ir_hash: &str,
) -> wire::PackageManifest {
    let source = &compiled.manifest;
    wire::PackageManifest {
        package_id: source.package_id.clone(),
        strategy_id: source.strategy_id.clone(),
        version: source.version.clone(),
        compiler_version: source.compiler_version.clone(),
        source_hash: source.source_hash.clone(),
        config_hash: source.config_hash.clone(),
        feature_revision: source.feature_revision.clone(),
        engine_compatibility: source.engine_compatibility.clone(),
        created_at_ns: Some(source.created_at_ns),
        normalized_hash: normalized_hash.to_owned(),
        dependency_versions: compiled.frozen.dependency_versions.clone(),
        runtime_compatibility: Some(runtime_compatibility(compiled)),
        ir_hash: ir_hash.to_owned(),
    }
}

/// The IN-0075 compatibility matrix, filled only from values the artifact
/// actually has.
///
/// `min_runtime_abi` and `max_runtime_abi` are both
/// [`stock_domain::abi::ABI_VERSION`]: exactly one semantic ABI schema exists,
/// so a wider window would be a compatibility claim nothing has verified.
/// Widening it is a decision for the slice that introduces a second ABI version,
/// which is also when a loader first has two values to choose between.
fn runtime_compatibility(compiled: &CompiledPackage) -> wire::RuntimeCompatibility {
    wire::RuntimeCompatibility {
        min_runtime_abi: ABI_VERSION.to_owned(),
        max_runtime_abi: ABI_VERSION.to_owned(),
        required_feature_contract: compiled.frozen.feature_revision.clone(),
        execution_semantics: compiled.frozen.ir.execution_requirements.version.clone(),
    }
}

fn data_contract(contract: &NormalizedDataContract) -> wire::DataContract {
    wire::DataContract {
        required: contract.required.iter().map(requirement).collect(),
        optional_requirements: contract.optional.iter().map(requirement).collect(),
        forbidden: contract
            .forbidden
            .iter()
            .map(|id| id.as_str().to_owned())
            .collect(),
        unknown_policy: Some(wire::UnknownPolicy {
            on_required_missing: contract.unknown_policy.on_required_missing.clone(),
            on_optional_missing: contract.unknown_policy.on_optional_missing.clone(),
        }),
    }
}

fn requirement(item: &NormalizedCapabilityRequirement) -> wire::CapabilityRequirement {
    wire::CapabilityRequirement {
        capability: item.capability.as_str().to_owned(),
        timeframe: item.timeframe.map(|tf| tf.code().to_owned()),
        warmup_bars: Some(item.warmup_bars),
        max_staleness_ms: Some(item.max_staleness_ms),
        authority: item.authority.code().to_owned(),
        trigger: item.trigger.code().to_owned(),
    }
}

/// The discovery section. Its policy pin rides here, where a runtime selects
/// the rule, and in `policy_refs` under its authored spelling like every pin;
/// [`ir_hash`] covers both, and [`load_spkg`] proves both against the source.
fn discovery(section: &NormalizedDiscovery) -> wire::Discovery {
    wire::Discovery {
        discovery_axis: section.discovery_axis.code().to_owned(),
        primary_tf: section.primary_tf.code().to_owned(),
        context_tf: section
            .context_tf
            .iter()
            .map(|tf| tf.code().to_owned())
            .collect(),
        trigger_tf: section
            .trigger_tf
            .iter()
            .map(|tf| tf.code().to_owned())
            .collect(),
        policy_ref: section.policy_ref.as_ref().map(policy_ref),
    }
}

fn scenario(section: &NormalizedScenario) -> wire::Scenario {
    wire::Scenario {
        horizon: section.horizon.code().to_owned(),
        coordinates: Some(wire::Coordinates {
            entry: section.coordinates.entry.clone(),
            stop: section.coordinates.stop.clone(),
            target: section.coordinates.target.clone(),
            wait_label: section.coordinates.wait_label.clone(),
            expiry: section.coordinates.expiry.clone(),
        }),
        entry_opportunities: section.entry_opportunities.clone(),
        invalidation: section
            .invalidation
            .iter()
            .map(|item| wire::Invalidation {
                kind: item.kind.code().to_owned(),
                spec: item.spec.clone(),
                // OVERHAUL-1103 O-27: absent on the wire when absent in the IR.
                markets: item
                    .markets
                    .as_ref()
                    .map(|markets| wire::InvalidationMarkets {
                        markets: markets.clone(),
                    }),
                markets_setups: item.markets_setups.as_ref().map(|setups| {
                    wire::InvalidationSetups {
                        setups: setups.clone(),
                    }
                }),
            })
            .collect(),
        policy_refs: section.policy_refs.iter().map(policy_ref).collect(),
        policy_version: section.policy_version.clone(),
    }
}

fn entry(section: &NormalizedEntry) -> wire::Entry {
    wire::Entry {
        can_arm: section.can_arm.clone(),
        can_trigger: section.can_trigger.clone(),
        invalidate: match &section.invalidate {
            InvalidationGuard::Absent => None,
            InvalidationGuard::Expression(guard) => Some(guard.clone()),
        },
        trigger_tf: section.trigger_tf.code().to_owned(),
        eligible_families: match &section.eligible_families {
            FamilyGate::NotDeclared => None,
            FamilyGate::Allow(families) => Some(wire::FamilyGate {
                families: families.iter().map(|f| f.code().to_owned()).collect(),
            }),
        },
        // Absent on the wire when absent in the IR: a package without them
        // lowers to the same bytes as before (STR-32 WP2).
        price_tf: section.price_tf.map(|tf| tf.code().to_owned()),
        confirm_tf: section.confirm_tf.map(|tf| tf.code().to_owned()),
        // FLOW-1018 §1-9: absent on the wire when absent in the IR, as above.
        t4_hold: section.t4_hold.map(|hold| hold.code().to_owned()),
        t4_hold_zone_atr_ppm: section.t4_hold_zone_atr_ppm,
        // FIX-1021 §2-3: absent on the wire when absent in the IR, as above.
        accel: section.accel.map(|accel| wire::EntryAccel {
            drop_atr_ppm: accel.drop_atr_ppm,
            window_s: accel.window_s,
            turnover_x_ppm: accel.turnover_x_ppm,
        }),
        // 2026-10-28 (the stock grade gate): absent on the wire when absent in the IR, as above.
        stock_grades: section
            .stock_grades
            .as_ref()
            .map(|grades| wire::StockGradeGate {
                grades: grades.clone(),
            }),
        // OVERHAUL-1103 O-18 (the D3 filter): absent on the wire when absent in the IR, as above.
        d3_filter_markets: section
            .d3_filter_markets
            .as_ref()
            .map(|markets| wire::D3FilterGate {
                markets: markets.clone(),
            }),
    }
}

fn capital_policy(policy: &CapitalPolicy) -> wire::CapitalPolicy {
    let selected = match policy {
        CapitalPolicy::RiskBased {
            risk_budget_policy_ref,
            tranche_policy_ref,
            loss_definition_ref,
        } => wire::capital_policy::Policy::RiskBased(wire::RiskBased {
            risk_budget_policy_ref: risk_budget_policy_ref.clone(),
            tranche_policy_ref: tranche_policy_ref.clone(),
            loss_definition_ref: loss_definition_ref.clone(),
        }),
        CapitalPolicy::TargetWeight {
            target_weight_bps,
            accumulation_plan_ref,
        } => wire::capital_policy::Policy::TargetWeight(wire::TargetWeight {
            target_weight_bps: Some(*target_weight_bps),
            accumulation_plan_ref: accumulation_plan_ref.clone(),
        }),
        CapitalPolicy::FixedNotional {
            notional_policy_ref,
        } => wire::capital_policy::Policy::FixedNotional(wire::FixedNotional {
            notional_policy_ref: notional_policy_ref.clone(),
        }),
    };
    wire::CapitalPolicy {
        policy: Some(selected),
    }
}

/// Re-canonicalizes an open section's body to sorted-key TOML text.
///
/// The body stays text on the wire for all four sections. Two of them —
/// `execution_requirements` and `validation_contract` — have no grammar the
/// compiler checks, so typed fields would publish an unchecked contract. The
/// other two are closed ([`crate::policy_params`]): their text is the expanded
/// body (every key of the grammar), and their typed reading is taken from the
/// verified IR rather than from the wire.
fn open_section(name: &str, section: &OpenSection) -> Result<wire::OpenSection, CompileError> {
    let fail = |reason: String| CompileError::ArtifactSerialize {
        artifact: SPKG_PB.to_owned(),
        reason: format!("{name}.body: {reason}"),
    };
    let text = toml::to_string(&section.body).map_err(|err| fail(err.to_string()))?;
    let body_toml = normalize_source(&text).map_err(|err| fail(err.to_string()))?;
    Ok(wire::OpenSection {
        version: section.version.clone(),
        body_toml,
    })
}

fn policy_ref(pin: &PolicyRef) -> wire::PolicyRef {
    wire::PolicyRef {
        id: pin.id.clone(),
        version: pin.version.clone(),
        kind: pin.kind.code().to_owned(),
    }
}

fn feature(item: &FeatureRequirement) -> wire::FeatureRequirement {
    wire::FeatureRequirement {
        id: item.id.as_str().to_owned(),
        version: item.version.to_string(),
        kind: item.kind.code().to_owned(),
        unit: unit_code(item.unit).to_owned(),
        timeframe: item.timeframe.code().to_owned(),
        available_bars: Some(item.available_bars),
    }
}

fn abi_to_wire(abi: &SemanticAbiV1) -> wire::SemanticAbi {
    wire::SemanticAbi {
        schema_version: abi.schema_version.clone(),
        strategy_id: abi.strategy_id.clone(),
        strategy_version: abi.strategy_version.clone(),
        grammar_version: abi.grammar_version.clone(),
        feature_contract_version: abi.feature_contract_version.clone(),
        scenario_factory_version: abi.scenario_factory_version.clone(),
        pm_policy_version: abi.pm_policy_version.clone(),
        capital_policy_compatibility: abi.capital_policy_compatibility.clone(),
        execution_semantics_version: abi.execution_semantics_version.clone(),
        unknown_policy: abi.unknown_policy.clone(),
        numeric_semantics: abi.numeric_semantics.clone(),
        time_semantics: abi.time_semantics.clone(),
        ordering_key_spec: abi.ordering_key_spec.clone(),
        family_classifier_version: abi.family_classifier_version.clone(),
        transition_commit_policy_version: abi.transition_commit_policy_version.clone(),
    }
}

fn abi_from_wire(abi: &wire::SemanticAbi) -> SemanticAbiV1 {
    SemanticAbiV1 {
        schema_version: abi.schema_version.clone(),
        strategy_id: abi.strategy_id.clone(),
        strategy_version: abi.strategy_version.clone(),
        grammar_version: abi.grammar_version.clone(),
        feature_contract_version: abi.feature_contract_version.clone(),
        scenario_factory_version: abi.scenario_factory_version.clone(),
        pm_policy_version: abi.pm_policy_version.clone(),
        capital_policy_compatibility: abi.capital_policy_compatibility.clone(),
        execution_semantics_version: abi.execution_semantics_version.clone(),
        unknown_policy: abi.unknown_policy.clone(),
        numeric_semantics: abi.numeric_semantics.clone(),
        time_semantics: abi.time_semantics.clone(),
        ordering_key_spec: abi.ordering_key_spec.clone(),
        family_classifier_version: abi.family_classifier_version.clone(),
        transition_commit_policy_version: abi.transition_commit_policy_version.clone(),
    }
}
