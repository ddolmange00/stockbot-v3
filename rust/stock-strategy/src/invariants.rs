//! Stage 6 — semantic invariants.
//!
//! Every invariant that already exists in `stock-domain` is checked by *calling
//! that crate's constructor*, never by restating its rule here: a second copy
//! would drift from the first the day the domain rule changes. Two constructors
//! carry the package-level rules:
//!
//! * [`ScenarioEnvelope::new`] — at least one invalidation clause, no blank
//!   clause specification, and "no price stop ⇒ at least one non-`PRICE_STOP`
//!   clause" (`STRATEGY.md` §3-5: `price_stop: NONE` is legal, no invalidation
//!   at all is not);
//! * [`CapitalPolicy::risk_based`] / [`CapitalPolicy::target_weight`] /
//!   [`CapitalPolicy::fixed_notional`] — every sizing reference resolves to a
//!   non-blank id, so `RISK_BASED` cannot compile without a loss definition.
//!
//! A package is a *definition*, not an instance, so the scenario probe supplies
//! placeholder identity and prices: the envelope invariants this pass reuses
//! depend only on the **presence** of a stop coordinate and on the invalidation
//! list, both of which the package declares. The probe is discarded; nothing it
//! fabricates reaches the IR. Its one deliberate side effect is that a
//! `strategy_id`/`version` which cannot form a [`CandidateId`] (`:` or `@`
//! inside it) fails here rather than at the first persisted candidate.
//!
//! # Discovery rule
//!
//! A pinned `discovery.policy_ref` must name a rule this build implements, and
//! the package's discovery axis, primary/context timeframes and scenario
//! horizon must be the rule's
//! ([`crate::registry::policy::check_discovery_fit`]:
//! [`CompileError::PolicyParamInvalid`], [`CompileError::PolicyIncompatible`]).
//!
//! # Open sections
//!
//! `strategies/schema/strategy_package.v1.json` leaves the bodies of
//! `position_policy`, `exit_policy`, `execution_requirements` and
//! `validation_contract` open, so stage 2 does not type them. This pass closes
//! the first two and reads two keys of the rest:
//!
//! | key | invariant |
//! |---|---|
//! | `position_policy.policy_ref` + `position_policy.version` | [`CompileError::MissingPmOwner`] — `STRATEGY.md` §3-5 "PM owner 미정" static reject |
//! | every `position_policy` / `exit_policy` body key | the closed grammar the pinned policy definition carries, read over its defaults ([`crate::policy_params`]): [`CompileError::PolicyParamUnknown`], [`CompileError::PolicyParamInvalid`], [`CompileError::ExitPriorityMismatch`], and the compatibility of position grammar, exit grammar, capital kind and stop coordinate, [`CompileError::PolicyIncompatible`] |
//! | `execution_requirements.order_types` | [`CompileError::UnsupportedExecutionSemantic`] — "미지원 execution semantic" static reject |
//! | any numeric body value | must be finite (`IMP-CODE-RULES` §3) |
//!
//! `execution_requirements` and `validation_contract` are interpreted no
//! further.
//!
//! # Not constructed here
//!
//! [`CompileError::MissingHorizon`] has no construction site in this pass:
//! [`crate::ir::RawScenario::horizon`] is a required typed field, so an absent
//! horizon is already refused by schema validation as
//! [`CompileError::MissingRequiredField`]. Restating it would be unreachable
//! code. The variant stays reserved for an authoring path where the horizon
//! becomes optional.

use stock_domain::candidate::CandidateId;
use stock_domain::capital::CapitalPolicy;
use stock_domain::error::DomainError;
use stock_domain::numeric::Price;
use stock_domain::scenario::{Invalidation, ScenarioCoordinates, ScenarioEnvelope};

use crate::error::CompileError;
use crate::expand::NONE_SENTINEL;
use crate::ir::{OpenSection, RawCapitalPolicy, RawIdentity, RawScenario, ResolvedPackage};

/// Execution semantics the compiler accepts today.
///
/// `STRATEGY.md` §5-2 declares two: the confirmed-breakout market order (leg 0)
/// and the resting limit order (legs 2 and 3). There is no order-type enum in
/// `stock-domain` yet — order state lives there, order *type* arrives with
/// `stock-execution` in S8 D — so this list is the compile-time vocabulary and
/// anything outside it is refused rather than passed through to a runtime that
/// could not honour it.
pub const SUPPORTED_EXECUTION_SEMANTICS: [&str; 2] = ["MARKET_AFTER_CONFIRM", "RESTING_LIMIT"];

/// Placeholder identity for the scenario probe; never persisted.
const PROBE_INSTRUMENT: &str = "COMPILE_PROBE";
const PROBE_SCOPE: &str = "PACKAGE_DEFINITION";
const PROBE_SCENARIO_ID: &str = "COMPILE_PROBE";

/// Checks every package-level semantic invariant.
///
/// The order is fixed so a package with several defects always reports the same
/// first one: scenario, the discovery rule's fit, capital, sizing-field
/// consistency, then the open-section declarations the compiler requires — the
/// position owner, the position and exit grammars, the execution semantics.
pub fn semantic_invariants(package: &ResolvedPackage) -> Result<(), CompileError> {
    let raw = &package.raw;
    scenario_invariants(&raw.identity, &raw.scenario)?;
    crate::registry::policy::check_discovery_fit(package)?;
    capital_invariants(&raw.capital_policy)?;
    finite_numbers(package)?;
    if matches!(raw.capital_policy, RawCapitalPolicy::TargetWeight { .. }) {
        reject_r_unit_fields(package)?;
    }
    tranche_counts(package)?;
    pm_owner(&raw.position_policy)?;
    crate::policy_params::check_bodies(package)?;
    execution_semantics(&raw.execution_requirements)
}

/// Reuses [`ScenarioEnvelope::new`] for the invalidation invariants.
fn scenario_invariants(identity: &RawIdentity, scenario: &RawScenario) -> Result<(), CompileError> {
    // Scale 0 is inside the contract, so this cannot fail; it is still checked
    // rather than unwrapped because the compiler never panics on input.
    let unit = Price::new(1, 0)?;
    let coordinates = ScenarioCoordinates::new(
        unit,
        declared(&scenario.coordinates.stop).then_some(unit),
        declared(&scenario.coordinates.target).then_some(unit),
        scenario.coordinates.wait_label.clone(),
        1,
    )
    .map_err(map_scenario_error)?;
    let candidate = CandidateId::new(
        PROBE_INSTRUMENT,
        &identity.strategy_id,
        &identity.version,
        PROBE_SCOPE,
        scenario.horizon,
        0,
    )?;
    ScenarioEnvelope::new(
        PROBE_SCENARIO_ID.to_string(),
        0,
        candidate,
        scenario.horizon,
        String::new(),
        scenario.entry_opportunities.clone().unwrap_or_default(),
        coordinates,
        scenario
            .invalidation
            .iter()
            .map(|clause| Invalidation {
                kind: clause.kind,
                spec: clause.spec.clone(),
            })
            .collect(),
        scenario.policy_version.clone(),
        scenario.policy_refs.clone().unwrap_or_default(),
    )
    .map(|_| ())
    .map_err(map_scenario_error)
}

/// A coordinate is declared unless it is the explicit `NONE` sentinel. TOML has
/// no null literal, so absence is spelled, not omitted (`lib.rs` slice decision).
fn declared(coordinate: &str) -> bool {
    coordinate.trim() != NONE_SENTINEL
}

/// Gives the domain's scenario refusals their dedicated compiler codes.
fn map_scenario_error(error: DomainError) -> CompileError {
    match error {
        DomainError::EmptyInvalidation => CompileError::EmptyInvalidation,
        DomainError::InvalidField { ref field, .. } if field == "scenario.invalidation" => {
            CompileError::StopNoneWithoutNonPriceInvalidation
        }
        other => CompileError::Domain(other),
    }
}

/// Reuses the domain capital constructors; they own "no blank reference".
fn capital_invariants(policy: &RawCapitalPolicy) -> Result<(), CompileError> {
    let built = match policy {
        RawCapitalPolicy::RiskBased {
            risk_budget_policy_ref,
            tranche_policy_ref,
            loss_definition_ref,
        } => CapitalPolicy::risk_based(
            risk_budget_policy_ref,
            // Lead decision (e): the schema makes `tranche_policy_ref` optional
            // but `CapitalPolicy::risk_based` requires it, so the stricter of
            // the two wins and the gap is reported as a spec conflict rather
            // than silently bridged with a default ladder.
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
    built.map(|_| ()).map_err(map_capital_error)
}

/// Gives the missing loss definition its dedicated compiler code.
fn map_capital_error(error: DomainError) -> CompileError {
    match error {
        DomainError::MissingField(ref field) if field == "capital_policy.loss_definition_ref" => {
            CompileError::RiskBasedWithoutLossDefinition
        }
        DomainError::MissingField(ref field) if field == "capital_policy.tranche_policy_ref" => {
            CompileError::RiskBasedWithoutTranchePolicy
        }
        other => CompileError::Domain(other),
    }
}

/// `TARGET_WEIGHT` sizes toward a portfolio weight and has no 1R denominator,
/// so an R-unit field in its policy sections is a declaration error rather than
/// an unused value (`STRATEGY.md` §3-5: "TargetWeight 에 R 필드 강제 금지").
///
/// `Price`, `Qty` and `Money` are type aliases of `Fixed` in `stock-domain`, so
/// a unit cannot be detected from the type. Detection is therefore by field
/// name, which is also how stage 8 normalizes units.
fn reject_r_unit_fields(package: &ResolvedPackage) -> Result<(), CompileError> {
    for_each_open_value(package, &mut |path, _value| {
        let key = leaf_key(path);
        if is_r_unit_key(key) {
            return Err(CompileError::TargetWeightWithRUnitField(path.to_string()));
        }
        Ok(())
    })
}

/// `r`, `tp1_r`, `trail_r`, `r_multiple`, `stop_r_distance` are R-unit names;
/// `chandelier_atr`, `policy_ref` and `review_days` are not.
fn is_r_unit_key(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    key == "r" || key.ends_with("_r") || key.starts_with("r_") || key.contains("_r_")
}

/// A tranche count below one declares a ladder that can never place a tranche.
///
/// Negative counts get the compiler's own code; zero is the domain's
/// [`DomainError::InvalidTranches`], the same refusal
/// `CapitalRequestBody::validate` applies at runtime.
///
/// A count is a key named `tranches` or ending in `_tranches`. A key that
/// merely mentions a tranche (`deferred_tranche_catchup`) is not one: its
/// grammar owns it, and reading it as a count would refuse it for the wrong
/// reason.
fn tranche_counts(package: &ResolvedPackage) -> Result<(), CompileError> {
    let mut check = |path: &str, value: &toml::Value| -> Result<(), CompileError> {
        let key = leaf_key(path).to_ascii_lowercase();
        if key != "tranches" && !key.ends_with("_tranches") {
            return Ok(());
        }
        match value.as_integer() {
            Some(count) if count < 0 => Err(CompileError::NegativeTranche),
            Some(0) => Err(CompileError::Domain(DomainError::InvalidTranches)),
            _ => Ok(()),
        }
    };
    for_each_open_value(package, &mut check)?;
    for (key, spec) in &package.policies {
        walk_table(key, &spec.defaults, &mut check)?;
    }
    Ok(())
}

/// A NaN or infinite value in a package would survive into the artifact and
/// into every hash computed from it (`IMP-CODE-RULES` §3).
fn finite_numbers(package: &ResolvedPackage) -> Result<(), CompileError> {
    let mut check = |path: &str, value: &toml::Value| -> Result<(), CompileError> {
        match value.as_float() {
            Some(number) if !number.is_finite() => {
                Err(CompileError::Domain(DomainError::InvalidField {
                    field: path.to_string(),
                    reason: "must be finite".to_string(),
                }))
            }
            _ => Ok(()),
        }
    };
    for_each_open_value(package, &mut check)?;
    for (key, spec) in &package.policies {
        walk_table(key, &spec.defaults, &mut check)?;
    }
    Ok(())
}

/// One lot has exactly one managing policy (`STRATEGY.md` §3-5, LIVE-7), so the
/// position section must name the policy and pin its version before anything
/// downstream can record a [`stock_domain::package::PositionPin`].
fn pm_owner(section: &OpenSection) -> Result<(), CompileError> {
    if section.version.trim().is_empty() {
        return Err(CompileError::MissingPmOwner);
    }
    match section.body.get("policy_ref").and_then(toml::Value::as_str) {
        Some(reference) if !reference.trim().is_empty() => Ok(()),
        _ => Err(CompileError::MissingPmOwner),
    }
}

/// Refuses order semantics the compiler cannot lower.
fn execution_semantics(section: &OpenSection) -> Result<(), CompileError> {
    let Some(value) = section.body.get("order_types") else {
        return Err(CompileError::UnsupportedExecutionSemantic(
            "execution_requirements.order_types is not declared".to_string(),
        ));
    };
    let Some(items) = value.as_array() else {
        return Err(CompileError::UnsupportedExecutionSemantic(
            "execution_requirements.order_types must be an array".to_string(),
        ));
    };
    if items.is_empty() {
        return Err(CompileError::UnsupportedExecutionSemantic(
            "execution_requirements.order_types is empty".to_string(),
        ));
    }
    for item in items {
        let Some(code) = item.as_str() else {
            return Err(CompileError::UnsupportedExecutionSemantic(format!(
                "execution_requirements.order_types holds a non-string entry: {item}"
            )));
        };
        if !SUPPORTED_EXECUTION_SEMANTICS.contains(&code) {
            return Err(CompileError::UnsupportedExecutionSemantic(code.to_string()));
        }
    }
    Ok(())
}

/// Last path segment, with any array index removed.
pub(crate) fn leaf_key(path: &str) -> &str {
    let tail = path.rsplit('.').next().unwrap_or(path);
    tail.split('[').next().unwrap_or(tail)
}

/// Visits every value of the four open sections, arrays and nested tables
/// included. One walker serves this pass and expansion, so the two can never
/// disagree about which keys exist.
pub(crate) fn for_each_open_value<F>(
    package: &ResolvedPackage,
    visit: &mut F,
) -> Result<(), CompileError>
where
    F: FnMut(&str, &toml::Value) -> Result<(), CompileError>,
{
    let raw = &package.raw;
    for (name, section) in [
        ("position_policy", &raw.position_policy),
        ("exit_policy", &raw.exit_policy),
        ("execution_requirements", &raw.execution_requirements),
        ("validation_contract", &raw.validation_contract),
    ] {
        walk_table(name, &section.body, visit)?;
    }
    Ok(())
}

/// Visits every value of `table`, prefixing paths with `prefix`.
pub(crate) fn walk_table<F>(
    prefix: &str,
    table: &toml::Table,
    visit: &mut F,
) -> Result<(), CompileError>
where
    F: FnMut(&str, &toml::Value) -> Result<(), CompileError>,
{
    for (key, value) in table {
        walk_value(&format!("{prefix}.{key}"), value, visit)?;
    }
    Ok(())
}

fn walk_value<F>(path: &str, value: &toml::Value, visit: &mut F) -> Result<(), CompileError>
where
    F: FnMut(&str, &toml::Value) -> Result<(), CompileError>,
{
    visit(path, value)?;
    match value {
        toml::Value::Table(table) => walk_table(path, table, visit),
        toml::Value::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                walk_value(&format!("{path}[{index}]"), item, visit)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}
