//! Stage 10 — semantic fingerprint, package hash and manifest.
//!
//! The fingerprint identifies what a decision *means*, not which bytes produced
//! it: reformatting the source, reordering keys or rewriting a comment leaves it
//! unchanged, while moving any declared version axis moves it. Both properties
//! come from reusing the domain rules rather than restating them —
//! [`stock_domain::fingerprint::compute`] over the fifteen
//! [`SemanticAbiV1`] axes, and [`stock_domain::package::package_hash`] over the
//! canonical source plus the frozen dependency versions.
//!
//! # Where each ABI axis comes from
//!
//! | axis | source |
//! |---|---|
//! | `schema_version` | [`ABI_VERSION`] |
//! | `strategy_id`, `strategy_version` | `[identity]` |
//! | `feature_contract_version` | [`crate::freeze::feature_revision`] |
//! | `scenario_factory_version` | `scenario.policy_version` + every pinned scenario policy (+ the playbook, trigger-table, score and story rule versions for a package pinning `SETUP_SCENARIO_FACTORY_V2` — the score and story rules of the table set it pins, `playbook::score::ScoreTables`, its pin beside them) |
//! | `pm_policy_version` | `position_policy.version` + the pinned management policy + a digest of its expanded parameters (+ `playbook::pm::PM_RULE` for a playbook package) |
//! | `capital_policy_compatibility` | capital kind + every pinned sizing policy |
//! | `execution_semantics_version` | `execution_requirements.version` |
//! | `unknown_policy` | both `data_contract.unknown_policy` branches |
//! | `grammar_version`, `numeric_semantics`, `time_semantics`, `ordering_key_spec`, `family_classifier_version`, `transition_commit_policy_version` | [`CompileContext::engine_version`] |
//!
//! The last six are **not** package-owned: `STRATEGY.md` §3-5 puts them in the
//! Runtime Profile, "IR 옆에 결합되는 실행환경 계약 … Weapon 이 override 할 수
//! 없다", and the ABI table references the profile for them. That profile object
//! is still `LOCKED_TARGET` in `strategies/schema/semantic_abi.v1.json`, so the
//! only engine-supplied token this pass can honestly quote is the engine
//! version. They therefore move together today, which costs the surgical
//! ablation the ABI is meant to allow — recorded as a spec conflict rather than
//! papered over with invented axis strings.
//!
//! # Axis token grammar
//!
//! An axis whose meaning depends on more than one pinned version is written as
//! `<section version>+<policy id>@<policy version>` (repeated for each pin), and
//! the capital axis as `<KIND>:<id>@<version>...`. Both spellings exist for one
//! reason: `STRATEGY.md` §3-5 requires that swapping a single policy module
//! makes a new experiment which inherits no earlier verification, so a pinned
//! version that can change a decision has to be inside the fingerprint, not
//! only inside the package hash.
//!
//! The PM axis goes one step further, `<section version>+<id>@<version>#<digest>`:
//! the digest is over the expanded parameters as
//! [`PositionPolicyParams::canonical_text`] spells them (exact integers, so
//! `1` and `1.0` are one value). Two packages that pin the same policy but
//! declare another TP1 fraction manage positions differently, so they are two
//! meanings. `SemanticAbiV1` has no exit-policy axis; the exit grammar is bound
//! to the PM grammar by the stage-6 compatibility table and its order is fixed,
//! so an exit policy version moves the package hash alone.
//!
//! # Data revision
//!
//! `decision_semantic_fingerprint.v1` also frames a data revision. A package is
//! compiled before any market data is bound to it, so the compile-time
//! fingerprint frames an empty one ([`COMPILE_TIME_DATA_REVISION`]); the runtime
//! recomputes with the revision actually read at decision time. The framing is
//! length-prefixed, so "empty" is unambiguous rather than absent.

use sha2::{Digest, Sha256};
use stock_domain::abi::{ABI_VERSION, SemanticAbiV1};
use stock_domain::package::{PackageManifest, package_hash};

use crate::error::CompileError;
use crate::freeze::{capital_reference_slots, framed};
use crate::ir::{CompileContext, CompiledPackage, FrozenPackage, NormalizedStrategyIr};
use crate::policy_params::{PositionPolicyParams, position_policy_params};

/// Data revision framed into a package's compile-time fingerprint.
///
/// Empty on purpose: no market data is bound to a package at compile time, and
/// naming a revision that was never read would make the artifact claim
/// provenance it does not have.
pub const COMPILE_TIME_DATA_REVISION: &str = "";

/// Computes the ABI, the fingerprint, the package hash and the manifest.
pub fn fingerprint(
    frozen: FrozenPackage,
    ctx: &CompileContext<'_>,
) -> Result<CompiledPackage, CompileError> {
    let abi = build_abi(&frozen, ctx)?;
    let fingerprint = stock_domain::fingerprint::compute(&abi, COMPILE_TIME_DATA_REVISION);
    let dependency_versions: Vec<(String, String)> = frozen
        .dependency_versions
        .iter()
        .map(|(name, version)| (name.clone(), version.clone()))
        .collect();
    let package_hash = package_hash(
        &frozen.ir.canonical_source,
        &dependency_versions,
        ctx.compiler_version,
    );
    let manifest = PackageManifest {
        package_id: package_hash.clone(),
        strategy_id: frozen.ir.identity.strategy_id.clone(),
        version: frozen.ir.identity.version.clone(),
        compiler_version: ctx.compiler_version.to_string(),
        // The manifest's source hash is of the *normalized* source, so it is
        // comment- and key-order-invariant like the package hash. The raw-byte
        // hash stays in the IR as authoring provenance.
        source_hash: hex::encode(Sha256::digest(frozen.ir.canonical_source.as_bytes())),
        config_hash: config_hash(&frozen.ir)?,
        feature_revision: frozen.feature_revision.clone(),
        engine_compatibility: ctx.engine_version.to_string(),
        created_at_ns: ctx.created_at_ns,
    };
    Ok(CompiledPackage {
        frozen,
        fingerprint,
        abi,
        package_hash,
        manifest,
    })
}

/// Fills the fifteen ABI axes and refuses any that resolved to nothing.
fn build_abi(
    frozen: &FrozenPackage,
    ctx: &CompileContext<'_>,
) -> Result<SemanticAbiV1, CompileError> {
    let ir = &frozen.ir;
    let profile = ctx.engine_version.to_string();
    let abi = SemanticAbiV1 {
        schema_version: ABI_VERSION.to_string(),
        strategy_id: ir.identity.strategy_id.clone(),
        strategy_version: ir.identity.version.clone(),
        grammar_version: profile.clone(),
        feature_contract_version: frozen.feature_revision.clone(),
        scenario_factory_version: scenario_factory_version(ir),
        pm_policy_version: pm_policy_version(ir)?,
        capital_policy_compatibility: capital_compatibility(ir)?,
        execution_semantics_version: ir.execution_requirements.version.clone(),
        unknown_policy: format!(
            "required={}/optional={}",
            ir.data_contract.unknown_policy.on_required_missing,
            ir.data_contract.unknown_policy.on_optional_missing
        ),
        numeric_semantics: profile.clone(),
        time_semantics: profile.clone(),
        ordering_key_spec: profile.clone(),
        family_classifier_version: profile.clone(),
        transition_commit_policy_version: profile,
    };
    for (field, value) in abi.fields() {
        if value.trim().is_empty() {
            return Err(CompileError::AbiFieldMissing(field.to_string()));
        }
    }
    Ok(abi)
}

/// The scenario section's own version plus every scenario policy it pins.
///
/// A new scenario factory version produces different coordinates from the same
/// source, so it is part of what a decision means.
fn scenario_factory_version(ir: &NormalizedStrategyIr) -> String {
    let mut token = ir.scenario.policy_version.clone();
    for pin in &ir.scenario.policy_refs {
        token.push('+');
        token.push_str(&pin.id);
        token.push('@');
        token.push_str(&pin.version);
    }
    // STR-32: a playbook package's decisions also follow the code rules its
    // factory pin selects — the pair table, the trigger table and the score —
    // so each rule version is part of what a decision means (a new trial when
    // one moves; AGENTS §3).
    if pins_playbooks(ir) {
        // FIX-1025 C6(b): the score and story rules are the ones of the table set the package
        // pins (`scenario.score_policy_ref`), not a global constant — a package that pins none
        // reads the frozen V1 set and spells V1's rules, so its fingerprint is the one it was
        // stored with; a V2 package names its pin beside them.
        let tables = crate::playbook::score::ScoreTables::of(ir);
        for rule in [
            crate::playbook::PLAYBOOK_RULE,
            stock_data::structure::playbook_entry::PLAYBOOK_ENTRY_RULE,
            tables.rule(),
            // FLOW-1018 §1-3: the score a playbook decision reads is C = w·S + (1 − w)·P — the
            // story's items, anchors and weights are part of it (10-18: the news item's change).
            tables.story_rule(),
        ] {
            token.push('+');
            token.push_str(rule);
        }
        if let Some(pin) = &ir.scenario.score_policy {
            token.push('+');
            token.push_str(&pin.id);
            token.push('@');
            token.push_str(&pin.version);
        }
    }
    token
}

/// Whether `ir` pins `SETUP_SCENARIO_FACTORY_V2` — a STR-32 playbook package.
fn pins_playbooks(ir: &NormalizedStrategyIr) -> bool {
    ir.scenario
        .policy_refs
        .iter()
        .any(|pin| pin.id == crate::registry::policy::SETUP_SCENARIO_FACTORY_V2)
}

/// The position section's version, the management policy it pins, and the
/// digest of the parameters it expanded to.
///
/// All three are required: the section version alone would hide a policy
/// library bump, the pin alone an edit to the section, and neither a changed
/// parameter.
fn pm_policy_version(ir: &NormalizedStrategyIr) -> Result<String, CompileError> {
    let missing = || CompileError::AbiFieldMissing("pm_policy_version".to_string());
    let section = ir.position_policy.version.trim();
    if section.is_empty() {
        return Err(missing());
    }
    let reference = ir
        .position_policy
        .body
        .get("policy_ref")
        .and_then(toml::Value::as_str)
        .ok_or_else(missing)?;
    let pin = ir.policy_refs.get(reference).ok_or_else(missing)?;
    let params = position_policy_params(ir).map_err(|_| missing())?;
    let mut token = format!(
        "{section}+{}@{}#{}",
        pin.id,
        pin.version,
        pm_params_digest(&params)
    );
    // STR-32 WP6: a playbook package's lots are managed by the playbook PM
    // variants (`playbook::pm`), whose numbers are that rule's — a new rule
    // version is a new trial (lead 46); PB-EVT's managed versions too
    // (`playbook::playbook_pm`, lead 46 C3 review 3).
    if crate::playbook::playbook_pm(ir) {
        token.push('+');
        token.push_str(crate::playbook::pm::PM_RULE);
    }
    Ok(token)
}

/// Lower-case sha256 hex over the rule id and the length-framed
/// [`PositionPolicyParams::canonical_text`].
fn pm_params_digest(params: &PositionPolicyParams) -> String {
    let mut buf = String::from("pm_policy_params.v1\n");
    framed(&mut buf, &params.canonical_text());
    hex::encode(Sha256::digest(buf.as_bytes()))
}

/// `<KIND>:<id>@<version>` for every sizing policy the capital mode pins.
///
/// Changing any referenced policy version changes this token and therefore the
/// fingerprint, which is what makes "PM 하나만 바꿔도 새 실험" true by
/// construction instead of by discipline.
fn capital_compatibility(ir: &NormalizedStrategyIr) -> Result<String, CompileError> {
    let mut token = ir.capital_policy.kind_code().to_string();
    for (field, reference) in capital_reference_slots(&ir.capital_policy) {
        let pin = ir
            .policy_refs
            .get(reference)
            .ok_or_else(|| CompileError::AbiFieldMissing(field.to_string()))?;
        token.push(':');
        token.push_str(&pin.id);
        token.push('@');
        token.push_str(&pin.version);
    }
    Ok(token)
}

/// Hash of the resolved configuration.
///
/// The IR is projected to canonical JSON (serde_json orders object keys) with
/// the raw-byte `source_hash` removed: that field records which authoring bytes
/// arrived, not what was resolved, and keeping it would make a comment-only edit
/// look like a configuration change.
fn config_hash(ir: &NormalizedStrategyIr) -> Result<String, CompileError> {
    let mut value = serde_json::to_value(ir).map_err(|err| {
        // Unreachable for a package that passed semantic invariants, which
        // refuse non-finite numbers; still handled, because the compiler does
        // not panic on input.
        CompileError::AbiFieldMissing(format!("manifest.config_hash is not serializable: {err}"))
    })?;
    if let Some(object) = value.as_object_mut() {
        object.remove("source_hash");
    }
    let mut buf = String::from("config.v1\n");
    framed(&mut buf, &value.to_string());
    Ok(hex::encode(Sha256::digest(buf.as_bytes())))
}
