//! Stage 7 — default expansion.
//!
//! The normalized IR carries a value for every field it declares. Nothing is
//! left for a runtime to fill in later, which is the whole point of
//! `IMP-30-STRATEGY` §3: if the engine could still apply "3% when absent", the
//! printed package would not be the package that traded.
//!
//! Two kinds of absence exist and they are not interchangeable:
//!
//! * **Representable absence** — the IR has a variant for it, so expansion
//!   records it explicitly: [`NormalizedCoordinates::stop`] `None`,
//!   [`InvalidationGuard::Absent`], [`FamilyGate::NotDeclared`],
//!   [`NormalizedDiscovery::policy_ref`] `None` (no discovery rule), an empty
//!   `optional`/`forbidden`/`context_tf` list. These are facts, not defaults.
//! * **Unrepresentable absence** — the IR field has no "absent" value, so a
//!   compiler-invented one would be a hidden default. Expansion refuses with
//!   [`CompileError::DefaultExpansionAmbiguous`] and names the field. This
//!   covers `max_staleness_ms`, `authority`, `trigger`,
//!   `unknown_policy.on_optional_missing`, `entry.trigger_tf`, a bar warmup for
//!   a declared timeframe, and any reference site stage 3 did not resolve.
//!
//! The only value expansion supplies on its own is `warmup_bars = 0` for a
//! requirement that declares **no** timeframe: a capability that is not tied to
//! bars has no bar warmup, and the alternative — inventing a bar count — is the
//! `TF 없는 5 bars` static reject of `STRATEGY.md` §3-5. Declaring bars without a
//! timeframe is that reject; stage 4 owns it and this pass keeps the same
//! refusal so a direct call cannot invent a bar count either.
//!
//! Defaults a **policy definition** declares are a different thing: the
//! `position_policy` and `exit_policy` bodies are written with every key of
//! the grammar their `policy_ref` pins — the declared value, else the pinned
//! definition's default ([`crate::policy_params`]). The pin is in the IR and in
//! the package hash, and every expanded value is in the IR, so the package that
//! traded is the package printed.
//!
//! # What this pass consumes from the earlier stages
//!
//! Nothing is re-derived that an earlier stage already decided:
//!
//! * **stage 4** hands over a [`CapabilityManifest`]. Its entries carry the
//!   *resolved* timeframe — the registry pin when the capability id fixes one,
//!   the declared value otherwise — so the IR's data contract cannot disagree
//!   with what Capability Check verified. `forbidden[]` comes from the manifest
//!   too, already verified to name something real.
//! * **stage 5** hands over the bound [`FeatureRequirement`] list. It is already
//!   deduplicated, ordered by `(id, version)` and bounded by what
//!   `data_contract.required[]` secures, so `ir.features` is that list verbatim.
//!   Rebuilding it from the policies here would produce a second, unbounded
//!   answer to the same question.
//! * **stage 3** hands over its resolutions, keyed by source field path. Pinning
//!   walks [`crate::resolve::reference_sites`] — the same site list stage 3
//!   resolved — and looks each site up **by its path**, never by re-parsing the
//!   authored string. That is what lets an explicit `ID@VERSION` pin survive:
//!   the authored spelling is a stage-3 input, not an expansion lookup key
//!   (`GPT-AUTO-CHECK-0004`). An id resolved to two different versions is
//!   ambiguous, not a pick.

use std::collections::BTreeMap;

use stock_domain::arrow_schema::Timeframe;
use stock_domain::capital::CapitalPolicy;

use crate::capability::{CapabilityManifest, CapabilityRole, CheckedCapability};
use crate::error::CompileError;
use crate::ir::{
    FamilyGate, FeatureRequirement, InvalidationGuard, NormalizedCapabilityRequirement,
    NormalizedCoordinates, NormalizedDataContract, NormalizedDiscovery, NormalizedEntry,
    NormalizedScenario, NormalizedStrategyIr, NormalizedUnknownPolicy, ParsedSource,
    RawCapitalPolicy, ResolvedPackage,
};
use crate::registry::policy::{PolicyRef, PolicySpec};

/// Explicit "this coordinate does not exist" spelling.
///
/// TOML has no null literal while `strategy_package.v1.json` makes `stop` and
/// `target` required-but-nullable, so absence is written, never omitted. An
/// omitted key is a missing field, which is stage 2's refusal — not a silent
/// `None` here.
pub const NONE_SENTINEL: &str = "NONE";

/// Expands one resolved package into the fully-determined IR.
///
/// `manifest` is stage 4's output and `features` stage 5's; see the module doc
/// for what each contributes.
pub fn expand_defaults(
    package: ResolvedPackage,
    source: &ParsedSource,
    manifest: &CapabilityManifest,
    features: &[FeatureRequirement],
) -> Result<NormalizedStrategyIr, CompileError> {
    let raw = &package.raw;
    let index = PinIndex::build(&package.policies)?;
    let mut policy_refs: BTreeMap<String, PolicyRef> = BTreeMap::new();

    let capital_policy = expand_capital(&raw.capital_policy)?;
    // One site list for stage 3 and stage 7: every reference the resolver
    // pinned is pinned here, and nothing else is.
    let mut scenario_pins = Vec::new();
    let mut discovery_pin = None;
    let mut score_pin = None;
    for site in crate::resolve::reference_sites(raw) {
        let pin = index.pin(&site.path, &site.reference, &mut policy_refs)?;
        if site.path.starts_with(SCENARIO_REF_PREFIX) {
            scenario_pins.push(pin);
        } else if site.path == crate::resolve::DISCOVERY_REF_PATH {
            discovery_pin = Some(pin);
        } else if site.path == crate::resolve::SCORE_REF_PATH {
            score_pin = Some(pin);
        }
    }

    Ok(NormalizedStrategyIr {
        identity: raw.identity.clone(),
        data_contract: expand_data_contract(&package, manifest)?,
        discovery: NormalizedDiscovery {
            discovery_axis: raw.discovery.discovery_axis,
            primary_tf: raw.discovery.primary_tf,
            context_tf: raw.discovery.context_tf.clone().unwrap_or_default(),
            trigger_tf: raw.discovery.trigger_tf.clone().unwrap_or_default(),
            policy_ref: discovery_pin,
        },
        scenario: NormalizedScenario {
            horizon: raw.scenario.horizon,
            coordinates: NormalizedCoordinates {
                entry: required_text(
                    "scenario.coordinates.entry",
                    &raw.scenario.coordinates.entry,
                )?,
                stop: optional_coordinate(
                    "scenario.coordinates.stop",
                    &raw.scenario.coordinates.stop,
                )?,
                target: optional_coordinate(
                    "scenario.coordinates.target",
                    &raw.scenario.coordinates.target,
                )?,
                wait_label: required_text(
                    "scenario.coordinates.wait_label",
                    &raw.scenario.coordinates.wait_label,
                )?,
                expiry: required_text(
                    "scenario.coordinates.expiry",
                    &raw.scenario.coordinates.expiry,
                )?,
            },
            entry_opportunities: raw.scenario.entry_opportunities.clone().unwrap_or_default(),
            invalidation: raw.scenario.invalidation.clone(),
            policy_refs: scenario_pins,
            policy_version: required_text("scenario.policy_version", &raw.scenario.policy_version)?,
            score_policy: score_pin,
        },
        entry: expand_entry(&package)?,
        capital_policy,
        position_policy: crate::policy_params::expanded_section(
            "position_policy",
            &raw.position_policy,
            &package,
        )?,
        exit_policy: crate::policy_params::expanded_section(
            "exit_policy",
            &raw.exit_policy,
            &package,
        )?,
        execution_requirements: raw.execution_requirements.clone(),
        validation_contract: raw.validation_contract.clone(),
        policy_refs,
        features: features.to_vec(),
        canonical_source: source.canonical.clone(),
        source_hash: source.source_hash.clone(),
    })
}

/// Path prefix of a `scenario.policy_refs[]` site, as stage 3 spells it.
const SCENARIO_REF_PREFIX: &str = "scenario.policy_refs[";

/// Stage 3's resolutions, keyed by the source field path they were resolved at.
struct PinIndex<'a> {
    by_path: &'a BTreeMap<String, PolicySpec>,
}

impl<'a> PinIndex<'a> {
    fn build(policies: &'a BTreeMap<String, PolicySpec>) -> Result<PinIndex<'a>, CompileError> {
        // One package binds one policy id to one version: `dependency_versions`
        // has a single `policy:<id>` slot (`freeze.rs`), so two sites resolving
        // the same id to different versions is ambiguous, not a pick.
        let mut by_id: BTreeMap<&str, &PolicyRef> = BTreeMap::new();
        for spec in policies.values() {
            let reference = &spec.reference;
            if let Some(previous) = by_id.insert(reference.id.as_str(), reference)
                && previous != reference
            {
                return Err(CompileError::DefaultExpansionAmbiguous(format!(
                    "policy {} resolved to {} and {}; expansion cannot choose",
                    reference.id, previous.version, reference.version
                )));
            }
        }
        Ok(PinIndex { by_path: policies })
    }

    /// Records the pin stage 3 made at `field` under its authored spelling.
    ///
    /// The authored spelling is the key because that is what the domain capital
    /// policy and the open bodies' `policy_ref` values still hold (and what
    /// [`crate::policy_params`] looks a body's pin up by); the *pin* comes from
    /// the resolved site, so `ID` and `ID@VERSION` both reach their exact
    /// version.
    fn pin(
        &self,
        field: &str,
        reference: &str,
        into: &mut BTreeMap<String, PolicyRef>,
    ) -> Result<PolicyRef, CompileError> {
        let Some(spec) = self.by_path.get(field) else {
            return Err(CompileError::DefaultExpansionAmbiguous(format!(
                "{field} = {reference:?} was not resolved by RESOLVE_REFS"
            )));
        };
        let pinned = spec.reference.clone();
        if let Some(previous) = into.insert(reference.to_string(), pinned.clone())
            && previous != pinned
        {
            return Err(CompileError::DefaultExpansionAmbiguous(format!(
                "{field} = {reference:?} is pinned to {} and {}; expansion cannot choose",
                previous.pin(),
                pinned.pin()
            )));
        }
        Ok(pinned)
    }
}

/// Builds the domain capital policy; its constructors own the blank-reference
/// refusals, so this pass only supplies the authored strings.
fn expand_capital(policy: &RawCapitalPolicy) -> Result<CapitalPolicy, CompileError> {
    let built = match policy {
        RawCapitalPolicy::RiskBased {
            risk_budget_policy_ref,
            tranche_policy_ref,
            loss_definition_ref,
        } => CapitalPolicy::risk_based(
            risk_budget_policy_ref,
            tranche_policy_ref.as_deref().unwrap_or_default(),
            loss_definition_ref,
        ),
        RawCapitalPolicy::TargetWeight {
            target_weight_bps,
            accumulation_plan_ref,
        } => CapitalPolicy::target_weight(
            *target_weight_bps,
            accumulation_plan_ref.as_deref().unwrap_or_default(),
        ),
        RawCapitalPolicy::FixedNotional {
            notional_policy_ref,
        } => CapitalPolicy::fixed_notional(notional_policy_ref),
    };
    built.map_err(CompileError::from)
}

fn expand_data_contract(
    package: &ResolvedPackage,
    manifest: &CapabilityManifest,
) -> Result<NormalizedDataContract, CompileError> {
    let raw = &package.raw.data_contract;
    let mut required = Vec::new();
    for (position, item) in manifest.with_role(CapabilityRole::Required).enumerate() {
        required.push(expand_requirement(
            &format!("data_contract.required[{position}]"),
            item,
        )?);
    }
    let mut optional = Vec::new();
    for (position, item) in manifest.with_role(CapabilityRole::Optional).enumerate() {
        optional.push(expand_requirement(
            &format!("data_contract.optional[{position}]"),
            item,
        )?);
    }
    let on_optional_missing = raw
        .unknown_policy
        .on_optional_missing
        .as_deref()
        .ok_or_else(|| {
            CompileError::DefaultExpansionAmbiguous(
                "data_contract.unknown_policy.on_optional_missing is not declared; \
                 the manifest must state the behaviour instead of leaving it to the runtime"
                    .to_string(),
            )
        })?;
    Ok(NormalizedDataContract {
        required,
        optional,
        // Stage 4 already verified every name here, so the IR carries its list
        // rather than a second reading of the same keys.
        forbidden: manifest.forbidden.clone(),
        unknown_policy: NormalizedUnknownPolicy {
            on_required_missing: required_text(
                "data_contract.unknown_policy.on_required_missing",
                &raw.unknown_policy.on_required_missing,
            )?,
            on_optional_missing: required_text(
                "data_contract.unknown_policy.on_optional_missing",
                on_optional_missing,
            )?,
        },
    })
}

/// Expands one checked declaration. The timeframe is the one stage 4 resolved,
/// so a capability whose id fixes a timeframe keeps that pin even when the
/// author omitted the key.
fn expand_requirement(
    path: &str,
    checked: &CheckedCapability,
) -> Result<NormalizedCapabilityRequirement, CompileError> {
    let warmup_bars = match (checked.timeframe, checked.warmup_bars) {
        (Some(_), Some(bars)) => bars,
        (Some(_), None) => {
            return Err(CompileError::DefaultExpansionAmbiguous(format!(
                "{path}.warmup_bars is not declared for timeframe data"
            )));
        }
        // `STRATEGY.md:155` first static reject. Stage 4 refuses this before
        // expansion runs; kept so that a direct call cannot invent a bar count.
        (None, Some(_)) => {
            return Err(CompileError::DefaultExpansionAmbiguous(format!(
                "{path}.warmup_bars counts bars but {path}.timeframe is not declared"
            )));
        }
        // Not tied to bars, so there is no bar warmup to invent.
        (None, None) => 0,
    };
    Ok(NormalizedCapabilityRequirement {
        capability: checked.id.clone(),
        timeframe: checked.timeframe,
        warmup_bars,
        max_staleness_ms: checked.max_staleness_ms.ok_or_else(|| {
            CompileError::DefaultExpansionAmbiguous(format!(
                "{path}.max_staleness_ms is not declared"
            ))
        })?,
        authority: checked.authority.ok_or_else(|| {
            CompileError::DefaultExpansionAmbiguous(format!("{path}.authority is not declared"))
        })?,
        trigger: checked.trigger.ok_or_else(|| {
            CompileError::DefaultExpansionAmbiguous(format!("{path}.trigger is not declared"))
        })?,
    })
}

fn expand_entry(package: &ResolvedPackage) -> Result<NormalizedEntry, CompileError> {
    let raw = &package.raw.entry;
    let invalidate = match raw.invalidate.as_deref() {
        None => InvalidationGuard::Absent,
        Some(expression) => {
            InvalidationGuard::Expression(required_text("entry.invalidate", expression)?)
        }
    };
    let eligible_families = match raw.eligible_families.as_deref() {
        None => FamilyGate::NotDeclared,
        Some([]) => {
            return Err(CompileError::DefaultExpansionAmbiguous(
                "entry.eligible_families is declared empty; declare at least one family \
                 or omit the key to leave the gate undeclared"
                    .to_string(),
            ));
        }
        Some(families) => FamilyGate::Allow(families.to_vec()),
    };
    let trigger_tf = raw.trigger_tf.ok_or_else(|| {
        CompileError::DefaultExpansionAmbiguous(
            "entry.trigger_tf is not declared; the trigger timeframe cannot be \
             borrowed from discovery without changing what the package means"
                .to_string(),
        )
    })?;
    check_entry_timeframes(trigger_tf, raw.price_tf, raw.confirm_tf)?;
    // FLOW-1018 §1-9: the T4 entry hold and its approach zone are one declaration — the zone is
    // a `[U]` package key, never a default filled in here.
    if raw.t4_hold.is_some() != raw.t4_hold_zone_atr_ppm.is_some() {
        return Err(CompileError::DefaultExpansionAmbiguous(
            "entry.t4_hold and entry.t4_hold_zone_atr are declared together or not at all"
                .to_string(),
        ));
    }
    Ok(NormalizedEntry {
        can_arm: required_text("entry.can_arm", &raw.can_arm)?,
        can_trigger: required_text("entry.can_trigger", &raw.can_trigger)?,
        invalidate,
        trigger_tf,
        eligible_families,
        price_tf: raw.price_tf,
        confirm_tf: raw.confirm_tf,
        t4_hold: raw.t4_hold,
        t4_hold_zone_atr_ppm: raw.t4_hold_zone_atr_ppm,
        accel: raw.accel,
        stock_grades: raw.stock_grades.clone(),
        d3_filter_markets: raw.d3_filter_markets.clone(),
    })
}

/// A fixed intraday timeframe's width in minutes; `None` for `S1` (the tape,
/// never a lane a guard reads) and the calendar-bounded `D1` / `W1`.
fn intraday_minutes(timeframe: Timeframe) -> Option<u32> {
    match timeframe {
        Timeframe::M1 => Some(1),
        Timeframe::M5 => Some(5),
        Timeframe::M15 => Some(15),
        Timeframe::M30 => Some(30),
        Timeframe::H1 => Some(60),
        _ => None,
    }
}

/// STR-32 WP2 (lead 46, 2026-10-12): the price and confirmation timeframes
/// are fixed intraday widths no coarser than the management lattice
/// (`trigger_tf`): `price_tf ≤ confirm_tf ≤ trigger_tf`, each a whole multiple
/// of the finer (a coarser bar rolls the finer ones up — `M5` from `M1`), so a
/// confirmation never reads bars the price condition could not have closed.
fn check_entry_timeframes(
    trigger_tf: Timeframe,
    price_tf: Option<Timeframe>,
    confirm_tf: Option<Timeframe>,
) -> Result<(), CompileError> {
    let invalid = |field: &str, value: Timeframe, constraint: String| CompileError::InvalidValue {
        section: "entry".to_owned(),
        field: field.to_owned(),
        value: value.code().to_owned(),
        constraint,
    };
    let fixed = |field: &str, value: Timeframe| {
        intraday_minutes(value).ok_or_else(|| {
            invalid(
                field,
                value,
                "a fixed intraday timeframe (M1, M5, M15, M30, H1)".to_owned(),
            )
        })
    };
    let lattice = intraday_minutes(trigger_tf);
    let finer = |field: &str, value: Timeframe, minutes: u32, than: (&str, u32)| {
        if minutes > than.1 || !than.1.is_multiple_of(minutes) {
            Err(invalid(
                field,
                value,
                format!("no coarser than {} and dividing it", than.0),
            ))
        } else {
            Ok(())
        }
    };
    let price = match price_tf {
        Some(tf) => {
            let minutes = fixed("price_tf", tf)?;
            if let Some(trigger) = lattice {
                finer("price_tf", tf, minutes, ("entry.trigger_tf", trigger))?;
            }
            Some((tf, minutes))
        }
        None => None,
    };
    if let Some(tf) = confirm_tf {
        let minutes = fixed("confirm_tf", tf)?;
        if let Some(trigger) = lattice {
            finer("confirm_tf", tf, minutes, ("entry.trigger_tf", trigger))?;
        }
        let (price_code, price_minutes) = match price {
            Some((price_tf, price_minutes)) => (price_tf.code(), price_minutes),
            None => match lattice {
                Some(trigger) => (trigger_tf.code(), trigger),
                None => return Ok(()),
            },
        };
        if price_minutes > minutes || !minutes.is_multiple_of(price_minutes) {
            return Err(invalid(
                "confirm_tf",
                tf,
                format!("no finer than the price timeframe {price_code} and a multiple of it"),
            ));
        }
    }
    Ok(())
}

/// A blank required string is not an absent one: the IR has no way to say
/// "empty on purpose", so expansion refuses instead of storing `""`.
fn required_text(field: &str, value: &str) -> Result<String, CompileError> {
    if value.trim().is_empty() {
        return Err(CompileError::DefaultExpansionAmbiguous(format!(
            "{field} is blank"
        )));
    }
    Ok(value.to_string())
}

/// `NONE` means the coordinate does not exist; anything else must be a real
/// expression.
fn optional_coordinate(field: &str, value: &str) -> Result<Option<String>, CompileError> {
    if value.trim() == NONE_SENTINEL {
        return Ok(None);
    }
    required_text(field, value).map(Some)
}
