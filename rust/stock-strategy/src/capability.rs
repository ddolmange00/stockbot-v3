//! Stage 4 — Capability Check (`plan/S8.md` §C, `STRATEGY.md:147`).
//!
//! The question this stage answers is narrow: **does the platform produce the
//! data this package declares, under the name, timeframe and authority it
//! declares?** It refuses the `STRATEGY.md:155` static-reject cases it owns —
//! 미선언 capability 사용, broker write 호출, TF 없는 `5 bars`, 미지원 TF.
//!
//! What this stage deliberately does **not** do:
//!
//! * no provider binding, no degradation or fallback policy, no `DEGRADED` /
//!   `NOT_READY` semantics — those are the S8 E Capability Registry
//!   (`plan/S8.md` §E, ladder 50) and the runtime, not the compiler;
//! * no default filling. `authority`, `trigger`, `warmup_bars` and
//!   `max_staleness_ms` stay `Option` in the manifest, because expanding a
//!   hidden default here would be the very thing `IMP-30-STRATEGY.md:72-83`
//!   forbids. `EXPAND_DEFAULTS` owns expansion and owes an explicit value or
//!   `DefaultExpansionAmbiguous`;
//! * no warmup satisfiability check: `WarmupUnsatisfiable` belongs to
//!   `TYPE_CHECK` (`error.rs:210`). The registry minimum is carried in the
//!   manifest for that stage;
//! * no duplicate-id or bounds checking inside `data_contract`: uniqueness and
//!   the schema's own numeric bounds are `SCHEMA_VALIDATE`'s (`ir.rs:31`).
//!
//! **The schema wins.** `strategy_package.v1.json` is the frozen wire contract
//! (`STRATEGY.md` §3-5 schema-first), so this stage adds no bound of its own to
//! a field the schema already types. An earlier revision refused
//! `max_staleness_ms == 0` although the schema types it `minimum: 0`; that
//! implementation-only tightening was removed (`GPT-AUTO-CHECK-0005` P1) and
//! [`CompileError::InvalidCapabilityBound`] is now unreachable, which its own
//! doc records.
//!
//! # What "미선언 capability 사용" covers here
//!
//! A declaration list that is merely well-formed is not the reject; the reject
//! is a package *reading* something it never declared. Three coverage rules make
//! it true, in this order:
//!
//! 1. **primary bars** — `OHLCV.<discovery.primary_tf>` must be a `required[]`
//!    declaration. The package cannot run without it, so `optional[]` will not do.
//! 2. **every other declared timeframe** — each of `discovery.context_tf[]`,
//!    `discovery.trigger_tf[]` and `entry.trigger_tf` names bars the package
//!    reads, so each needs an `OHLCV.<TF>` declaration
//!    (`required[]` or `optional[]`; a context timeframe may legitimately be
//!    optional data whose absence `unknown_policy.on_optional_missing` covers).
//! 3. **guard-expression inputs** — every identifier in `entry.can_arm`,
//!    `entry.can_trigger` and `entry.invalidate` is bound through
//!    [`crate::registry::inputs`] and the capability it binds to must be
//!    declared. An identifier with no producer is
//!    [`CompileError::UndeclaredInput`].
//!
//! Rule 3 is **lexing, not parsing**: the guard grammar is closed by
//! [`crate::eval`], but this stage interprets no operator. Only the names are
//! bound. Two
//! deliberate limits, stated rather than hidden:
//!
//! * `scenario.coordinates.*` and `scenario.invalidation[].spec` are *not*
//!   scanned. Their strings are coordinate and invalidation **labels**
//!   (`trigger_level`, `base_low`, `queue_ttl_5_trading_days`) resolved by the
//!   scenario-factory policy, not data names; binding them would require
//!   inventing a label vocabulary, which is the invention this stage exists to
//!   refuse. Reported as a gap for S8 D, not silently skipped.
//! * a bar field in a guard binds to `OHLCV.<entry.trigger_tf>`. When
//!   `entry.trigger_tf` is absent the stage binds nothing rather than picking a
//!   timeframe — and such a package still cannot compile, because
//!   `EXPAND_DEFAULTS` refuses the undeclared `entry.trigger_tf`
//!   (`expand.rs`, [`CompileError::DefaultExpansionAmbiguous`]).

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::data_role::{DataAuthority, DataTrigger};

use crate::error::CompileError;
use crate::ir::{RawCapabilityRequirement, ResolvedPackage};
use crate::registry::capability::{CapabilityId, CapabilityRegistry, CapabilitySpec, OHLCV_FAMILY};
use crate::registry::inputs::{self, Binding};

/// Whether the package can act without the capability. Not an authority level:
/// `data_contract.required[]` vs `optional[]` (`strategy_package.v1.json:97`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CapabilityRole {
    Required,
    Optional,
}

/// One verified declaration: what the package asked for, plus the registry spec
/// that satisfies it. Declared fields keep their `Option` — see the module doc.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckedCapability {
    pub id: CapabilityId,
    pub role: CapabilityRole,
    /// The registry pin when the id fixes one, otherwise the declared value.
    /// `None` = non-bar data, never "infer a timeframe later".
    pub timeframe: Option<Timeframe>,
    pub warmup_bars: Option<u32>,
    pub max_staleness_ms: Option<u64>,
    pub authority: Option<DataAuthority>,
    pub trigger: Option<DataTrigger>,
    pub spec: CapabilitySpec,
}

/// Output of stage 4: the `capability_manifest` contract item
/// (`semantic_abi.v1.json:768`) in its checked-but-unexpanded form.
///
/// Entries keep source order, `required[]` before `optional[]`, so a diagnostic
/// or an audit projection reads in the order the author wrote.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilityManifest {
    pub entries: Vec<CheckedCapability>,
    /// `data_contract.forbidden[]`, verified to name something real.
    pub forbidden: Vec<CapabilityId>,
}

impl CapabilityManifest {
    /// Declarations with the given role, in source order.
    pub fn with_role(&self, role: CapabilityRole) -> impl Iterator<Item = &CheckedCapability> {
        self.entries.iter().filter(move |entry| entry.role == role)
    }
}

/// Decision-authority ladder of `STRATEGY.md:330`, low to high: display only,
/// blocking only, scoring, originating. Used to compare a declaration against
/// the registry ceiling, never to pick a value.
const fn authority_rank(authority: DataAuthority) -> u8 {
    match authority {
        DataAuthority::Off => 0,
        DataAuthority::ContextOnly => 1,
        DataAuthority::RiskOnly => 2,
        DataAuthority::Confirmatory => 3,
        DataAuthority::Required => 4,
    }
}

/// Verifies `data_contract` against the capability registry.
///
/// Order of refusal per declaration: platform-forbidden → self-forbidden →
/// timeframe-family parse → registry lookup → broker-write guard → timeframe
/// pin → `warmup_bars` without a timeframe → authority ceiling.
/// Platform-forbidden comes first so that requesting `BROKER_ORDER_WRITE` is
/// reported as forbidden rather than as unknown.
///
/// After every declaration passes, the coverage rules of the module doc run in
/// a fixed order — primary bars, the other declared timeframes, the resolved
/// policies' capabilities, then the guard-expression identifiers — so the
/// refusal a package gets is a function of the package, not of iteration order.
pub fn capability_check(
    package: &ResolvedPackage,
    registry: &CapabilityRegistry,
) -> Result<CapabilityManifest, CompileError> {
    let contract = &package.raw.data_contract;

    let mut forbidden = Vec::new();
    let mut forbidden_ids = BTreeSet::new();
    for id in contract.forbidden.iter().flatten() {
        let id = CapabilityId(id.clone());
        // A typo in `forbidden[]` would silently disarm the guard it was
        // written to arm, so an unknown name is refused here too.
        if registry.get(&id).is_none() && !CapabilityRegistry::is_platform_forbidden(&id) {
            return Err(CompileError::UnknownCapability(id.0));
        }
        forbidden_ids.insert(id.clone());
        forbidden.push(id);
    }

    let mut entries = Vec::new();
    let mut declared_required = BTreeSet::new();
    let mut declared_any = BTreeSet::new();
    for requirement in &contract.required {
        let checked = check_one(
            requirement,
            CapabilityRole::Required,
            registry,
            &forbidden_ids,
        )?;
        declared_required.insert(checked.id.clone());
        declared_any.insert(checked.id.clone());
        entries.push(checked);
    }
    for requirement in contract.optional.iter().flatten() {
        let checked = check_one(
            requirement,
            CapabilityRole::Optional,
            registry,
            &forbidden_ids,
        )?;
        declared_any.insert(checked.id.clone());
        entries.push(checked);
    }

    // Rule 1: the discovery timeframe is the one the package cannot run
    // without, so its bars must be a declared *requirement* rather than an
    // assumed ambient input (`STRATEGY.md:155` 미선언 capability 사용).
    let discovery = &package.raw.discovery;
    let primary = bars_id(discovery.primary_tf);
    if !declared_required.contains(&primary) {
        return Err(CompileError::CapabilityMissingRequired {
            capability: primary.0,
        });
    }

    // Rule 2: every other timeframe the package names is a timeframe it reads.
    for (field, timeframe) in declared_timeframes(package) {
        let id = bars_id(timeframe);
        if !declared_any.contains(&id) {
            return Err(CompileError::CapabilityMissingRequired {
                capability: format!("{id} ({field})"),
            });
        }
    }

    // A resolved policy that reads data the package never declared would reach
    // the runtime as an undeclared dependency (`registry/policy.rs:46`).
    for spec in package.policies.values() {
        for capability in &spec.required_capabilities {
            if !declared_required.contains(capability) {
                return Err(CompileError::CapabilityMissingRequired {
                    capability: format!("{} (policy {})", capability, spec.reference.id),
                });
            }
        }
    }

    // Rule 3: guard-expression inputs.
    check_guards(package, registry, &declared_any)?;

    Ok(CapabilityManifest { entries, forbidden })
}

/// The bar capability id for a timeframe. One spelling, one place.
fn bars_id(timeframe: Timeframe) -> CapabilityId {
    CapabilityId(format!("{OHLCV_FAMILY}.{}", timeframe.code()))
}

/// Every timeframe the package names besides `discovery.primary_tf`, paired
/// with the authoring path that names it, in a fixed order.
fn declared_timeframes(package: &ResolvedPackage) -> Vec<(String, Timeframe)> {
    let discovery = &package.raw.discovery;
    let mut named = Vec::new();
    for (index, timeframe) in discovery.context_tf.iter().flatten().enumerate() {
        named.push((format!("discovery.context_tf[{index}]"), *timeframe));
    }
    for (index, timeframe) in discovery.trigger_tf.iter().flatten().enumerate() {
        named.push((format!("discovery.trigger_tf[{index}]"), *timeframe));
    }
    if let Some(timeframe) = package.raw.entry.trigger_tf {
        named.push(("entry.trigger_tf".to_owned(), timeframe));
    }
    if let Some(timeframe) = package.raw.entry.price_tf {
        named.push(("entry.price_tf".to_owned(), timeframe));
    }
    if let Some(timeframe) = package.raw.entry.confirm_tf {
        named.push(("entry.confirm_tf".to_owned(), timeframe));
    }
    named
}

/// Binds every identifier in the three entry guards and refuses an input the
/// package does not declare.
///
/// Field order is fixed (`can_arm`, `can_trigger`, `invalidate`) and each
/// expression is scanned left to right, so a package with several undeclared
/// inputs always reports the same one.
fn check_guards(
    package: &ResolvedPackage,
    registry: &CapabilityRegistry,
    declared: &BTreeSet<CapabilityId>,
) -> Result<(), CompileError> {
    let entry = &package.raw.entry;
    let guards: [(&str, &str); 3] = [
        ("entry.can_arm", entry.can_arm.as_str()),
        ("entry.can_trigger", entry.can_trigger.as_str()),
        (
            "entry.invalidate",
            entry.invalidate.as_deref().unwrap_or_default(),
        ),
    ];
    for (field, expression) in guards {
        for identifier in inputs::identifiers(expression) {
            match inputs::bind_entry(identifier, entry.trigger_tf, entry.price_tf, registry) {
                Binding::Capability(id) => {
                    if !declared.contains(&id) {
                        return Err(CompileError::CapabilityMissingRequired {
                            capability: format!("{id} ({field} {identifier})"),
                        });
                    }
                }
                // No timeframe to bind against; EXPAND_DEFAULTS refuses the
                // undeclared `entry.trigger_tf`, so nothing is let through.
                Binding::BarWithoutTimeframe => {}
                Binding::Unbound => {
                    return Err(CompileError::UndeclaredInput {
                        field: field.to_owned(),
                        identifier: identifier.to_owned(),
                    });
                }
            }
        }
    }
    Ok(())
}

fn check_one(
    requirement: &RawCapabilityRequirement,
    role: CapabilityRole,
    registry: &CapabilityRegistry,
    forbidden_ids: &BTreeSet<CapabilityId>,
) -> Result<CheckedCapability, CompileError> {
    let id = CapabilityId(requirement.capability.clone());

    if CapabilityRegistry::is_platform_forbidden(&id) {
        return Err(CompileError::ForbiddenCapabilityRequested { capability: id.0 });
    }
    if forbidden_ids.contains(&id) {
        return Err(CompileError::ForbiddenCapabilityRequested {
            capability: format!("{id} is also listed in data_contract.forbidden"),
        });
    }

    // For the bar family the member *is* a timeframe, so an unsupported
    // interval is a timeframe error, not an unknown capability.
    let (family, member) = id.split();
    if family == OHLCV_FAMILY {
        match member {
            None => {
                return Err(CompileError::UnknownTimeframe(format!(
                    "{id} names no timeframe; use {OHLCV_FAMILY}.<TF>"
                )));
            }
            Some(code) => {
                Timeframe::from_code(code)
                    .map_err(|_| CompileError::UnknownTimeframe(code.to_owned()))?;
            }
        }
    }

    let spec = registry
        .get(&id)
        .ok_or_else(|| CompileError::UnknownCapability(id.0.clone()))?;

    // Defense in depth for IN-0034: no registry entry may carry broker write.
    if spec.grants_broker_write {
        return Err(CompileError::ForbiddenCapabilityRequested {
            capability: format!("{id} claims broker write"),
        });
    }

    let timeframe = match (spec.timeframe, requirement.timeframe) {
        (Some(pinned), Some(declared)) if pinned != declared => {
            return Err(CompileError::UnknownTimeframe(format!(
                "{id} is {}, package declared {}",
                pinned.code(),
                declared.code()
            )));
        }
        (Some(pinned), _) => Some(pinned),
        (None, declared) => declared,
    };

    // `STRATEGY.md:155` first static reject: "TF 없는 5 bars".
    if requirement.warmup_bars.is_some() && timeframe.is_none() {
        return Err(CompileError::UnknownTimeframe(format!(
            "{id} declares warmup_bars without a timeframe"
        )));
    }

    // `max_staleness_ms` is bounded by the schema (`minimum: 0`) and by nothing
    // else here; see the module doc on why the compiler adds no second bound.
    if let Some(declared) = requirement.authority
        && authority_rank(declared) > authority_rank(spec.authority)
    {
        return Err(CompileError::AuthorityAboveCeiling {
            capability: id.0,
            requested: declared.code().to_owned(),
            ceiling: spec.authority.code().to_owned(),
        });
    }

    Ok(CheckedCapability {
        id,
        role,
        timeframe,
        warmup_bars: requirement.warmup_bars,
        max_staleness_ms: requirement.max_staleness_ms,
        authority: requirement.authority,
        trigger: requirement.trigger,
        spec: spec.clone(),
    })
}
