//! Stage 3, Resolve Policy Refs.
//!
//! Turns every authoring policy reference into an exact `(id, version)` pin
//! taken from the registry, so no string policy lookup survives into the IR or
//! the runtime (`plan/impl/IMP-30-STRATEGY.md:274`). A reference is `ID` or
//! `ID@VERSION`; the bare form pins the highest registered version here, at
//! compile time.
//!
//! Which keys are references:
//! - `discovery.policy_ref` (the discovery rule), when declared.
//! - `scenario.policy_refs[]` (scenario factories).
//! - `scenario.score_policy_ref` (the playbook score tables, FIX-1025 C6), when declared.
//! - `capital_policy.*_policy_ref` / `loss_definition_ref` /
//!   `accumulation_plan_ref`, per the declared `kind` branch.
//! - `position_policy` and `exit_policy`: top-level keys named `policy_ref` or
//!   ending in `_policy_ref`.
//!
//! What is deliberately not resolved:
//! - The rest of an open section's body. For `position_policy` and
//!   `exit_policy` the pin made here selects a closed grammar that
//!   `SEMANTIC_INVARIANTS` checks the body against ([`crate::policy_params`]):
//!   a `*_policy_ref` key other than `policy_ref` is resolved here and then
//!   refused there as a key the grammar does not declare.
//! - `execution_requirements` and `validation_contract` are left whole: the
//!   shared `PolicyKind` has no variant for either, so a reference there could
//!   not be typed without inventing one.
//! - `[entry]` declares no policy reference at all. The closed schema
//!   (`strategy_package.v1.json:209-227`) allows only guard expressions, so the
//!   `[entry] policy = "..."` form in the abbreviated IMP-30 example has no
//!   reachable site.
//! - `capital_policy.target_weight_bps` is an integer, not a reference
//!   (`strategy_package.v1.json:243-252`).
//!
//! Nested tables inside an open body are not scanned: only the section's own
//! top-level keys are candidates, so a reference cannot hide one level down and
//! silently escape pinning.

use std::collections::BTreeMap;

use crate::error::CompileError;
use crate::ir::{OpenSection, RawCapitalPolicy, RawPackage, ResolvedPackage};
use crate::registry::policy::{
    CapitalPolicyKind, PolicyKind, PolicyRef, PolicyRegistry, PolicySpec,
};

/// Source field path of the discovery rule reference. Stage 6
/// ([`crate::registry::policy::check_discovery_fit`]) and expansion find its
/// resolution under this key.
pub(crate) const DISCOVERY_REF_PATH: &str = "discovery.policy_ref";

/// Source field path of the score table reference (FIX-1025 C6): expansion pins it into
/// `scenario.score_policy`, stage 6 holds it to the playbook factory.
pub(crate) const SCORE_REF_PATH: &str = "scenario.score_policy_ref";

/// One authoring reference site: where it is written, what it says, and the
/// kind the site requires.
///
/// Expansion walks the same list (`reference_sites`), so the two passes cannot
/// disagree about which keys are references or about how a path is spelled.
pub(crate) struct RefSite {
    pub(crate) path: String,
    pub(crate) reference: String,
    expected: PolicyKind,
}

/// Pins every policy reference in `raw` against `policies`.
///
/// The returned map is keyed by the source field path (`scenario.policy_refs[0]`,
/// `capital_policy.loss_definition_ref`, `position_policy.policy_ref`, ...), so a
/// later pass can pin each field without re-parsing the reference strings.
pub fn resolve_refs(
    raw: RawPackage,
    policies: &PolicyRegistry,
) -> Result<ResolvedPackage, CompileError> {
    let sites = reference_sites(&raw);

    let mut resolved: BTreeMap<String, PolicySpec> = BTreeMap::new();
    let mut roots: Vec<PolicyRef> = Vec::new();
    for site in &sites {
        let spec = resolve_site(site, policies)?;
        roots.push(spec.reference.clone());
        resolved.insert(site.path.clone(), spec.clone());
    }

    check_no_cycles(&roots, policies)?;

    Ok(ResolvedPackage {
        raw,
        policies: resolved,
    })
}

/// Deterministic site order: discovery, scenario, capital, position, exit —
/// the section order of the schema. The order fixes which diagnostic a package
/// with several faults reports first, the order in which cycle roots are
/// walked, and the order expansion pins them in.
pub(crate) fn reference_sites(raw: &RawPackage) -> Vec<RefSite> {
    let mut sites = Vec::new();

    if let Some(reference) = raw.discovery.policy_ref.as_ref() {
        sites.push(RefSite {
            path: DISCOVERY_REF_PATH.to_owned(),
            reference: reference.clone(),
            expected: PolicyKind::Discovery,
        });
    }

    if let Some(refs) = raw.scenario.policy_refs.as_ref() {
        for (index, reference) in refs.iter().enumerate() {
            sites.push(RefSite {
                path: format!("scenario.policy_refs[{index}]"),
                reference: reference.clone(),
                expected: PolicyKind::Scenario,
            });
        }
    }

    if let Some(reference) = raw.scenario.score_policy_ref.as_ref() {
        sites.push(RefSite {
            path: SCORE_REF_PATH.to_owned(),
            reference: reference.clone(),
            expected: PolicyKind::Score,
        });
    }

    match &raw.capital_policy {
        RawCapitalPolicy::RiskBased {
            risk_budget_policy_ref,
            tranche_policy_ref,
            loss_definition_ref,
        } => {
            sites.push(RefSite {
                path: "capital_policy.risk_budget_policy_ref".to_owned(),
                reference: risk_budget_policy_ref.clone(),
                expected: PolicyKind::RiskBudget,
            });
            sites.push(RefSite {
                path: "capital_policy.loss_definition_ref".to_owned(),
                reference: loss_definition_ref.clone(),
                expected: PolicyKind::LossDefinition,
            });
            // Optional in the authoring schema. Whether the domain constructor
            // additionally requires it is a semantic invariant, not stage 3.
            if let Some(reference) = tranche_policy_ref.as_ref() {
                sites.push(RefSite {
                    path: "capital_policy.tranche_policy_ref".to_owned(),
                    reference: reference.clone(),
                    expected: PolicyKind::Tranche,
                });
            }
        }
        RawCapitalPolicy::TargetWeight {
            target_weight_bps: _,
            accumulation_plan_ref,
        } => {
            if let Some(reference) = accumulation_plan_ref.as_ref() {
                sites.push(RefSite {
                    path: "capital_policy.accumulation_plan_ref".to_owned(),
                    reference: reference.clone(),
                    expected: PolicyKind::AccumulationPlan,
                });
            }
        }
        RawCapitalPolicy::FixedNotional {
            notional_policy_ref,
        } => {
            sites.push(RefSite {
                path: "capital_policy.notional_policy_ref".to_owned(),
                reference: notional_policy_ref.clone(),
                expected: PolicyKind::Capital(CapitalPolicyKind::FixedNotional),
            });
        }
    }

    collect_open_sites(
        &mut sites,
        "position_policy",
        &raw.position_policy,
        PolicyKind::Position,
    );
    collect_open_sites(
        &mut sites,
        "exit_policy",
        &raw.exit_policy,
        PolicyKind::Exit,
    );

    sites
}

/// Scans one open section's own keys for `policy_ref` / `*_policy_ref`.
fn collect_open_sites(
    sites: &mut Vec<RefSite>,
    section: &str,
    open: &OpenSection,
    expected: PolicyKind,
) {
    for (key, value) in &open.body {
        if key != "policy_ref" && !key.ends_with("_policy_ref") {
            continue;
        }
        // A non-string value cannot name a policy. Reporting it here keeps the
        // key from being carried along as an opaque, never-pinned reference.
        let reference = match value.as_str() {
            Some(text) => text.to_owned(),
            None => value.to_string(),
        };
        sites.push(RefSite {
            path: format!("{section}.{key}"),
            reference,
            expected,
        });
    }
}

/// Splits `ID@VERSION`; a bare id has no pin yet.
fn split_reference(reference: &str) -> (&str, Option<&str>) {
    match reference.split_once('@') {
        Some((id, version)) => (id, Some(version)),
        None => (reference, None),
    }
}

fn resolve_site<'a>(
    site: &RefSite,
    policies: &'a PolicyRegistry,
) -> Result<&'a PolicySpec, CompileError> {
    let (id, pinned) = split_reference(&site.reference);

    let spec = match pinned {
        Some(version) => match policies.get(id, version) {
            Some(spec) => spec,
            // A known id at an unknown version is a different fault from an
            // unknown policy, and the two have separate diagnostics.
            None if policies.contains_id(id) => {
                return Err(CompileError::PolicyVersionMissing {
                    reference: site.reference.clone(),
                });
            }
            None => {
                return Err(CompileError::UnresolvedRef {
                    kind: site.expected.code().to_owned(),
                    reference: site.reference.clone(),
                });
            }
        },
        None => match policies.latest(id) {
            Some(spec) => spec,
            None => {
                return Err(CompileError::UnresolvedRef {
                    kind: site.expected.code().to_owned(),
                    reference: site.reference.clone(),
                });
            }
        },
    };

    if spec.kind() != site.expected {
        return Err(CompileError::PolicyKindMismatch {
            reference: site.reference.clone(),
            expected: site.expected.code().to_owned(),
            actual: spec.kind().code().to_owned(),
        });
    }

    Ok(spec)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mark {
    InProgress,
    Done,
}

/// Depth-first walk of the `depends_on` graph from every resolved reference.
///
/// Roots are visited in site order and each policy's dependencies in
/// declaration order, so the reported chain is the same on every run. A
/// dependency that is not registered at its exact version is an unresolved
/// reference too: the graph must be closed before any later pass can trust it.
fn check_no_cycles(roots: &[PolicyRef], policies: &PolicyRegistry) -> Result<(), CompileError> {
    let mut marks: BTreeMap<(String, String), Mark> = BTreeMap::new();
    let mut stack: Vec<String> = Vec::new();
    for root in roots {
        visit(root, policies, &mut marks, &mut stack)?;
    }
    Ok(())
}

fn visit(
    node: &PolicyRef,
    policies: &PolicyRegistry,
    marks: &mut BTreeMap<(String, String), Mark>,
    stack: &mut Vec<String>,
) -> Result<(), CompileError> {
    let key = (node.id.clone(), node.version.clone());
    let pin = node.pin();
    match marks.get(&key) {
        Some(Mark::Done) => return Ok(()),
        Some(Mark::InProgress) => {
            let start = stack.iter().position(|entry| *entry == pin).unwrap_or(0);
            let mut chain: Vec<String> = stack[start..].to_vec();
            chain.push(pin);
            return Err(CompileError::CyclicPolicyRef { chain });
        }
        None => {}
    }

    let Some(spec) = policies.get(&node.id, &node.version) else {
        return Err(CompileError::UnresolvedRef {
            kind: node.kind.code().to_owned(),
            reference: pin,
        });
    };

    marks.insert(key.clone(), Mark::InProgress);
    stack.push(pin);
    for dependency in spec.depends_on() {
        visit(dependency, policies, marks, stack)?;
    }
    stack.pop();
    marks.insert(key, Mark::Done);
    Ok(())
}
