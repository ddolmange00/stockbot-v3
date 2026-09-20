//! Stage 5 — type check against the `stock-data` feature registry
//! (`plan/S8.md` §C IN-0032 / IN-0067, `IMP-30-STRATEGY.md` §10).
//!
//! The feature registry is the single source of truth for what a `feature_id`
//! means — value kind, unit, timeframe, warmup
//! (`stock_data::feature_registry`). This pass binds every feature the package
//! refers to against that registry and returns the bindings, so no later stage
//! resolves a feature by string.
//!
//! # Where a package refers to a feature
//!
//! Measured against [`crate::ir`] and [`crate::registry::policy`], a
//! [`ResolvedPackage`] reaches a feature through exactly two fields:
//!
//! 1. [`crate::registry::policy::PolicySpec::features`] — a typed
//!    [`FeatureRequirement`] list carried by every resolved policy. This is the
//!    only site that declares `kind`, `unit` and `timeframe`, so it is the only
//!    site where [`FeatureRegistry::check_kind`] has a declared kind to check.
//! 2. `data_contract.required[] / optional[]` entries whose `capability` starts
//!    with [`FEATURE_CAPABILITY_PREFIX`] — a capability id that names a registry
//!    feature instead of a provider stream.
//!
//! `scenario.coordinates.*` and `entry.can_arm` / `can_trigger` / `invalidate`
//! are coordinate and guard **expressions** ([`crate::ir::NormalizedEntry`]
//! records that they are not policy-library identifiers), and no grammar for
//! them is declared anywhere in the repository yet. Stage 4 lexes the three
//! entry guards and binds each identifier to the capability that produces it
//! ([`crate::registry::inputs`]), including `FEATURE.<id>` by registry lookup,
//! so an undeclared input is already refused before this pass. What stage 4
//! does not do — and this pass does not do either — is read a *declared* kind,
//! unit or version out of an expression: the expression has no syntax for one,
//! so inventing that syntax is still forbidden. A feature reached only through
//! a guard is therefore bound as a capability, not as a typed
//! [`FeatureRequirement`]; closing that gap needs the S8 D grammar.
//!
//! # Boundary with stage 4
//!
//! Capability Check ([`crate::capability`]) already refuses an unknown
//! capability id, a `warmup_bars` with no timeframe (`STRATEGY.md:155` static
//! reject 1) and a declared timeframe that disagrees with the id's registry pin.
//! Those are not repeated here. What stage 4 cannot do is compare a capability
//! against the *feature* registry: its `FEATURE.*` entries are a mirrored
//! constant table, so this pass re-resolves each one against
//! `stock_data::feature_registry` and refuses a drift between the two tables.
//!
//! # Diagnostics this stage owns
//!
//! * feature absent from the registry → [`CompileError::UnknownFeature`]
//! * declared kind disagrees with the spec → [`CompileError::FeatureKindMismatch`]
//! * fewer bars will exist than the spec needs → [`CompileError::WarmupUnsatisfiable`]
//! * timeframe or unit disagreement ? dedicated FeatureTimeframeMismatch /
//!   FeatureUnitMismatch; registry construction errors retain the Kernel channel.
//!
//! # Warmup availability (IN-0067)
//!
//! Bars are only guaranteed by `data_contract.required`: an `optional`
//! capability may be absent at runtime, so counting it would let a package claim
//! warmup it has not secured. The pool for a timeframe is the largest
//! `warmup_bars` declared for it, because the runtime backfills once per
//! timeframe and the deepest requirement wins.
//!
//! An undeclared `warmup_bars` contributes nothing — it reads as "no bars
//! secured", not as a default depth. Expansion (stage 7) runs *after* this pass,
//! so an absent value here is genuinely absent.
//!
//! `min_sessions` is only checkable statically where one completed bar is one
//! completed session, which is `D1`. On every other timeframe the session count
//! needs a market calendar, so it stays a runtime check
//! (`FeatureDatum::present` already refuses an early value) and is **not**
//! verified here.

use std::collections::{BTreeMap, HashMap};

use stock_data::error::KernelError;
use stock_data::feature_registry::{FeatureId, FeatureRegistry, FeatureSpec, SemVer};
use stock_domain::arrow_schema::Timeframe;

use crate::error::CompileError;
use crate::ir::{FeatureRequirement, RawCapabilityRequirement, RawDataContract, ResolvedPackage};

/// Capability-id prefix that names a registry feature rather than a provider
/// stream, spelled `FEATURE.<feature_id>`.
///
/// The spelling follows the capability registry, which registers one
/// `FEATURE.<feature_id>` id per feature spec
/// ([`crate::registry::capability::FEATURE_FAMILY`]). No schema declares the
/// prefix, so it is a compiler convention and a reported spec gap.
///
/// The id carries no version, so a reference resolves only while the registry
/// holds exactly one version of that feature. Two registered versions make it
/// ambiguous and it is refused — picking the newest would be exactly the hidden
/// default `IMP-30-STRATEGY.md` §3 forbids.
pub const FEATURE_CAPABILITY_PREFIX: &str = "FEATURE.";

/// Stands in for the version in [`CompileError::UnknownFeature`] when the
/// reference could not pin one, because the id names no registered feature.
const ANY_VERSION: &str = "*";

/// Binds every feature the package refers to and returns the bindings ordered by
/// `(feature_id, version)`.
///
/// The order is independent of policy insertion order and of data-contract entry
/// order, which is what the plug-and-play permutation invariant of
/// `STRATEGY.md` §3-5 requires of a compiler output.
pub fn type_check(
    package: &ResolvedPackage,
    features: &FeatureRegistry,
) -> Result<Vec<FeatureRequirement>, CompileError> {
    let contract = &package.raw.data_contract;
    let pool = bar_pool(contract);
    let mut bound: BTreeMap<(FeatureId, SemVer), FeatureRequirement> = BTreeMap::new();

    for (path, requirement) in requirement_paths(contract) {
        let Some(reference) = requirement
            .capability
            .strip_prefix(FEATURE_CAPABILITY_PREFIX)
        else {
            continue;
        };
        let spec = resolve_unpinned(features, &path, reference)?;
        // A `FEATURE.*` entry funds its own warmup: it declares the depth the
        // runtime will backfill for that feature, and an absent declaration
        // secures nothing.
        bind(&mut bound, spec, requirement.warmup_bars.unwrap_or(0));
    }

    for policy in package.policies.values() {
        for declared in &policy.features {
            let spec = lookup(features, &declared.id, declared.version)?;
            features
                .check_kind(&declared.id, declared.version, declared.kind)
                .map_err(|_| CompileError::FeatureKindMismatch {
                    feature: reference_label(&declared.id, declared.version),
                    expected: declared.kind.code().to_owned(),
                    actual: spec.kind.code().to_owned(),
                })?;
            if declared.unit != spec.unit {
                return Err(CompileError::FeatureUnitMismatch {
                    feature: reference_label(&declared.id, declared.version),
                    expected: crate::units::unit_code(spec.unit).to_owned(),
                    actual: crate::units::unit_code(declared.unit).to_owned(),
                });
            }
            if declared.timeframe != spec.timeframe {
                return Err(CompileError::FeatureTimeframeMismatch {
                    feature: reference_label(&declared.id, declared.version),
                    expected: spec.timeframe.code().to_owned(),
                    actual: declared.timeframe.code().to_owned(),
                });
            }
            // What the policy claims is capped by what the data contract secures.
            let secured = pool.get(&spec.timeframe).copied().unwrap_or(0);
            bind(&mut bound, spec, declared.available_bars.min(secured));
        }
    }

    for requirement in bound.values() {
        let spec = lookup(features, &requirement.id, requirement.version)?;
        let needed = warmup_needed(spec);
        if requirement.available_bars < needed {
            return Err(CompileError::WarmupUnsatisfiable {
                feature: reference_label(&requirement.id, requirement.version),
                needed,
                available: requirement.available_bars,
            });
        }
    }

    Ok(bound.into_values().collect())
}

/// Guaranteed bar depth per timeframe, from `required` entries only.
///
/// Keyed by hash because `Timeframe` is `Eq + Hash` but not `Ord`
/// (`stock_domain::lib.rs` `code_enum!`); the map is only ever looked up, never
/// iterated, so no ordering is observable.
fn bar_pool(contract: &RawDataContract) -> HashMap<Timeframe, u32> {
    let mut pool: HashMap<Timeframe, u32> = HashMap::new();
    for requirement in &contract.required {
        if let (Some(timeframe), Some(bars)) = (requirement.timeframe, requirement.warmup_bars) {
            let slot = pool.entry(timeframe).or_insert(0);
            *slot = (*slot).max(bars);
        }
    }
    pool
}

/// Every capability requirement with the source path used in diagnostics.
fn requirement_paths(contract: &RawDataContract) -> Vec<(String, &RawCapabilityRequirement)> {
    let required = contract
        .required
        .iter()
        .enumerate()
        .map(|(index, requirement)| (format!("data_contract.required[{index}]"), requirement));
    let optional = contract
        .optional
        .iter()
        .flatten()
        .enumerate()
        .map(|(index, requirement)| (format!("data_contract.optional[{index}]"), requirement));
    required.chain(optional).collect()
}

/// Resolves a version-less `FEATURE.<feature_id>` reference.
///
/// Exactly one registered version resolves; none is
/// [`CompileError::UnknownFeature`]; more than one is ambiguous and refused,
/// because the capability id has nowhere to write the pin.
fn resolve_unpinned<'a>(
    features: &'a FeatureRegistry,
    path: &str,
    reference: &str,
) -> Result<&'a FeatureSpec, CompileError> {
    let id = FeatureId::new(reference)?;
    let mut versions = features.iter().filter(|spec| spec.id == id);
    let first = versions
        .next()
        .ok_or_else(|| CompileError::UnknownFeature {
            id: id.as_str().to_owned(),
            version: ANY_VERSION.to_owned(),
        })?;
    if let Some(second) = versions.next() {
        return Err(CompileError::Kernel(KernelError::InvalidParameter {
            name: "capability",
            reason: format!(
                "{path}: {FEATURE_CAPABILITY_PREFIX}{reference} matches {} and {}, \
                 so the reference cannot pin a version",
                first.version, second.version
            ),
        }));
    }
    Ok(first)
}

/// Registry lookup; an absent entry is [`CompileError::UnknownFeature`] rather
/// than a fallback to the newest registered version.
fn lookup<'a>(
    features: &'a FeatureRegistry,
    id: &FeatureId,
    version: SemVer,
) -> Result<&'a FeatureSpec, CompileError> {
    features
        .get(id, version)
        .ok_or_else(|| CompileError::UnknownFeature {
            id: id.as_str().to_owned(),
            version: version.to_string(),
        })
}

/// Records a binding, keeping the smallest availability seen for the feature.
///
/// Two sites may refer to the same `(id, version)` with different depths; the
/// runtime will have whichever is smaller, so the warmup check uses that.
fn bind(
    bound: &mut BTreeMap<(FeatureId, SemVer), FeatureRequirement>,
    spec: &FeatureSpec,
    available_bars: u32,
) {
    let slot = bound
        .entry((spec.id.clone(), spec.version))
        .or_insert_with(|| FeatureRequirement {
            id: spec.id.clone(),
            version: spec.version,
            kind: spec.kind,
            unit: spec.unit,
            timeframe: spec.timeframe,
            available_bars,
        });
    slot.available_bars = slot.available_bars.min(available_bars);
}

/// Observations the spec needs before it may emit a value.
///
/// On `D1` one completed bar is one completed session, so `min_sessions` is
/// comparable with a bar count and the stricter of the two applies. On every
/// other timeframe the session count is a calendar question and is left to the
/// runtime.
fn warmup_needed(spec: &FeatureSpec) -> u32 {
    if spec.timeframe == Timeframe::D1 {
        spec.min_observations.max(spec.min_sessions)
    } else {
        spec.min_observations
    }
}

fn reference_label(id: &FeatureId, version: SemVer) -> String {
    format!("{}@{version}", id.as_str())
}
