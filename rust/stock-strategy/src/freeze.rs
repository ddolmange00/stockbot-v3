//! Stage 9 — version freezing.
//!
//! A frozen package names every version its meaning depends on, so the same
//! source compiled against a different engine, feature contract or normalizer is
//! a different artifact rather than the same one behaving differently
//! (`STRATEGY.md` §3-5: "모듈 버전을 고정한 완성 패키지 … PM 하나만 바꿔도 새 실험").
//!
//! [`dependency_versions`](FrozenPackage::dependency_versions) holds five fixed
//! keys plus one per pinned policy, all of which feed
//! [`stock_domain::package::package_hash`]:
//!
//! | key | value |
//! |---|---|
//! | `compiler` | [`CompileContext::compiler_version`] |
//! | `engine` | [`CompileContext::engine_version`] |
//! | `feature_contract` | [`feature_revision`] of the registry it compiled against |
//! | `normalizer` | [`stock_domain::package::NORMALIZER_VERSION`] |
//! | `stock_domain_abi` | [`stock_domain::abi::ABI_VERSION`] |
//! | `policy:<id>` | the exact version each pinned policy resolved to |
//!
//! The policy pins are listed as dependencies for the same reason the engine is:
//! swapping one position-management policy for another version makes a new
//! experiment that inherits nothing from the old one, so the artifact it
//! produces must not share the old one's content address even though the
//! authoring source is unchanged.
//!
//! # What is not checked here
//!
//! [`CompileError::DuplicateIdDifferentHash`] compares a package against the
//! ones already stored. [`CompileContext`] carries no package registry — by
//! design, since compilation is pure — so the comparison belongs to the registry
//! slice that owns `PackageRecord`/`DeploymentSet` (`IMP-30-STRATEGY` §5), not
//! to this pass. Inventing a registry lookup here would put an I/O boundary
//! inside a pure stage.

use std::collections::BTreeMap;

use sha2::{Digest, Sha256};
use stock_data::feature_registry::FeatureRegistry;
use stock_domain::abi::ABI_VERSION;
use stock_domain::capital::CapitalPolicy;
use stock_domain::package::NORMALIZER_VERSION;

use crate::error::CompileError;
use crate::ir::{CompileContext, FrozenPackage, NormalizedStrategyIr, OpenSection};

/// Dependency key for the compiler that produced the artifact.
pub const DEP_COMPILER: &str = "compiler";
/// Dependency key for the runtime engine the artifact targets.
pub const DEP_ENGINE: &str = "engine";
/// Dependency key for the feature-contract revision.
pub const DEP_FEATURE_CONTRACT: &str = "feature_contract";
/// Dependency key for the source normalizer.
pub const DEP_NORMALIZER: &str = "normalizer";
/// Dependency key for the semantic ABI schema version.
pub const DEP_STOCK_DOMAIN_ABI: &str = "stock_domain_abi";
/// Dependency key prefix for one pinned policy (`policy:SWING_PM_V1`).
pub const DEP_POLICY_PREFIX: &str = "policy:";

/// Optional compatibility declaration read out of `execution_requirements`.
///
/// A package that names the engine it was written for must not be frozen
/// against a different one; a package that names none is frozen against the
/// compiling engine, which the manifest then records.
pub const ENGINE_COMPATIBILITY_KEY: &str = "engine_compatibility";

/// Pins every version the package depends on.
pub fn freeze_versions(
    ir: NormalizedStrategyIr,
    ctx: &CompileContext<'_>,
) -> Result<FrozenPackage, CompileError> {
    exact_version("identity.version", &ir.identity.version)?;
    exact_version("scenario.policy_version", &ir.scenario.policy_version)?;
    for (name, section) in open_sections(&ir) {
        exact_version(&format!("{name}.version"), &section.version)?;
    }
    for (reference, pin) in &ir.policy_refs {
        exact_version(&format!("policy_refs[{reference}].version"), &pin.version)?;
    }
    // Every reference slot of the domain capital policy must have survived
    // expansion with an exact pin; otherwise sizing would resolve a bare string
    // at runtime, which `IMP-30-STRATEGY` §금지 forbids.
    for (field, reference) in capital_reference_slots(&ir.capital_policy) {
        if !ir.policy_refs.contains_key(reference) {
            return Err(CompileError::AmbiguousVersionSpec {
                field: field.to_string(),
                spec: reference.to_string(),
            });
        }
    }
    exact_version("context.compiler_version", ctx.compiler_version)?;
    exact_version("context.engine_version", ctx.engine_version)?;
    check_engine_compatibility(&ir, ctx)?;

    let feature_revision = feature_revision(ctx.features);
    let mut dependency_versions = BTreeMap::from([
        (DEP_COMPILER.to_string(), ctx.compiler_version.to_string()),
        (DEP_ENGINE.to_string(), ctx.engine_version.to_string()),
        (DEP_FEATURE_CONTRACT.to_string(), feature_revision.clone()),
        (DEP_NORMALIZER.to_string(), NORMALIZER_VERSION.to_string()),
        (DEP_STOCK_DOMAIN_ABI.to_string(), ABI_VERSION.to_string()),
    ]);
    for pin in ir.policy_refs.values() {
        dependency_versions.insert(
            format!("{DEP_POLICY_PREFIX}{}", pin.id),
            pin.version.clone(),
        );
    }
    Ok(FrozenPackage {
        ir,
        dependency_versions,
        feature_revision,
    })
}

/// The four open sections with their names, in declaration order.
pub(crate) fn open_sections(ir: &NormalizedStrategyIr) -> [(&'static str, &OpenSection); 4] {
    [
        ("position_policy", &ir.position_policy),
        ("exit_policy", &ir.exit_policy),
        ("execution_requirements", &ir.execution_requirements),
        ("validation_contract", &ir.validation_contract),
    ]
}

/// The capital policy's reference slots, as `(field path, reference)`.
pub(crate) fn capital_reference_slots(policy: &CapitalPolicy) -> Vec<(&'static str, &str)> {
    match policy {
        CapitalPolicy::RiskBased {
            risk_budget_policy_ref,
            tranche_policy_ref,
            loss_definition_ref,
        } => vec![
            (
                "capital_policy.risk_budget_policy_ref",
                risk_budget_policy_ref.as_str(),
            ),
            (
                "capital_policy.tranche_policy_ref",
                tranche_policy_ref.as_str(),
            ),
            (
                "capital_policy.loss_definition_ref",
                loss_definition_ref.as_str(),
            ),
        ],
        CapitalPolicy::TargetWeight {
            accumulation_plan_ref,
            ..
        } => vec![(
            "capital_policy.accumulation_plan_ref",
            accumulation_plan_ref.as_str(),
        )],
        CapitalPolicy::FixedNotional {
            notional_policy_ref,
        } => vec![(
            "capital_policy.notional_policy_ref",
            notional_policy_ref.as_str(),
        )],
    }
}

/// Refuses a version that selects a *set* of versions instead of one.
///
/// `^1`, `~1.2`, `1.x`, `>=1.0.0` and `*` all mean "whatever resolves at load
/// time", which is the opposite of freezing. The check is on range syntax
/// rather than on strict `major.minor.patch` parsing so that a build token such
/// as `0.1.0-rc1` still freezes: it names exactly one artifact.
fn exact_version(field: &str, spec: &str) -> Result<(), CompileError> {
    let ambiguous = |spec: &str| CompileError::AmbiguousVersionSpec {
        field: field.to_string(),
        spec: spec.to_string(),
    };
    if spec.trim().is_empty() {
        return Err(ambiguous(spec));
    }
    const RANGE_MARKERS: [char; 8] = ['^', '~', '*', '>', '<', '=', ',', '|'];
    if spec.contains(RANGE_MARKERS) || spec.chars().any(char::is_whitespace) {
        return Err(ambiguous(spec));
    }
    if spec
        .split('.')
        .any(|part| part.is_empty() || part.eq_ignore_ascii_case("x"))
    {
        return Err(ambiguous(spec));
    }
    Ok(())
}

/// Compares the package's declared engine compatibility with the compiling one.
fn check_engine_compatibility(
    ir: &NormalizedStrategyIr,
    ctx: &CompileContext<'_>,
) -> Result<(), CompileError> {
    let Some(declared) = ir.execution_requirements.body.get(ENGINE_COMPATIBILITY_KEY) else {
        return Ok(());
    };
    let required = declared
        .as_str()
        .map_or_else(|| declared.to_string(), std::string::ToString::to_string);
    if required != ctx.engine_version {
        return Err(CompileError::EngineIncompatible {
            required,
            available: ctx.engine_version.to_string(),
        });
    }
    Ok(())
}

/// Revision of the feature contract a package was compiled against.
///
/// Lower-case sha256 hex over `feature=<len>:<id>=<len>:<version>` lines, sorted
/// by `(id, version)`, under a leading rule id. Each value is length-prefixed so
/// an id containing `=` or a newline cannot forge another entry — the same
/// framing `stock_domain::package::package_hash` uses, restated locally because
/// the domain helper is crate-private.
pub fn feature_revision(features: &FeatureRegistry) -> String {
    let mut entries: Vec<(String, String)> = features
        .iter()
        .map(|spec| (spec.id.as_str().to_string(), spec.version.to_string()))
        .collect();
    entries.sort();
    let mut buf = String::from("feature_contract.v1\n");
    for (id, version) in entries {
        buf.push_str("feature=");
        framed(&mut buf, &id);
        buf.push('=');
        framed(&mut buf, &version);
        buf.push('\n');
    }
    hex::encode(Sha256::digest(buf.as_bytes()))
}

/// Appends `<byte length>:<value>`.
pub(crate) fn framed(buf: &mut String, value: &str) {
    buf.push_str(&value.len().to_string());
    buf.push(':');
    buf.push_str(value);
}
