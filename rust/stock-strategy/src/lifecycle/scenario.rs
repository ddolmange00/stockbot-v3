//! Scenario factory (`IMP-40` §4 `on_candidate_ready`, `IMP-30` §7).
//!
//! [`on_candidate_ready`] writes a candidate's first judgement: revision
//! [`FIRST_SCENARIO_REVISION`] of one [`ScenarioEnvelope`]. Every field comes
//! from the package IR or from an injected fact; nothing is defaulted here:
//!
//! | envelope field | source |
//! |---|---|
//! | `scenario_id` | [`ScenarioFacts::scenario_id`], non-blank |
//! | `revision` | [`FIRST_SCENARIO_REVISION`] ([`on_candidate_ready`]); the current one + 1 for a revision of a `SCENARIO_READY` candidate ([`on_candidate_revised`], TRADING-PIPELINE §7-3: a revision is appended, the earlier one stays on the tape) |
//! | `candidate_id` | the candidate |
//! | `horizon` | `ir.scenario.horizon`, which must be the candidate's |
//! | `market_sentence` | empty: no market-sentence producer exists yet |
//! | `entry_opportunities` | `ir.scenario.entry_opportunities`, verbatim |
//! | `coordinates.entry` | `facts.entry_price` |
//! | `coordinates.stop` | `facts.stop_price` exactly when the IR declares a stop |
//! | `coordinates.target` | `facts.target_price` exactly when the IR declares a target |
//! | `coordinates.wait_label` | `ir.scenario.coordinates.wait_label`, verbatim — except a support band's scenario (`facts.support`), which waits as the pullback it is traded as ([`crate::playbook::support_wait_label`], OVERHAUL-1103 O-5) |
//! | `coordinates.expiry_at_ns` | `facts.expiry_at_ns`, after the candidate's creation |
//! | `coordinates.structure_floor` | `facts.structure_floor`, only beside a stop (`FACT_UNDECLARED` otherwise), strictly above it (`DOMAIN_REFUSED`) |
//! | `invalidation` | `ir.scenario.invalidation`, verbatim |
//! | `policy_version` | `ir.scenario.policy_version` |
//! | `policy_refs` | `ir.scenario.policy_refs`, each as its exact pin `ID@VERSION` |
//!
//! The IR's coordinate *labels* (`trigger_level`, `base_low`,
//! `queue_ttl_5_trading_days`, …) are interpreted by the scenario factory the
//! IR's scenario policy pin selects (`lifecycle::factory`,
//! [`super::ScenarioFactory::of`]). This builder still reads no label: a
//! label's price or instant arrives as a [`ScenarioFacts`] fact. A declared
//! coordinate without its fact is `FACT_MISSING` naming the label; a fact for a
//! coordinate the IR declares absent (`NONE`) is `FACT_UNDECLARED` — a stop the
//! package did not declare is not added by a caller. The envelope has no field
//! for the expiry label; it stays readable in the IR.
//!
//! The invalidation rules (at least one clause; without a stop, at least one
//! clause that is not `PRICE_STOP`), positive prices, a non-blank wait label
//! and a positive expiry are `stock-domain`'s constructors' and surface as
//! `DOMAIN_REFUSED`.
//!
//! Geometry is long-only: the IR carries no side axis, so the factory assumes
//! the long side every package this compiler accepts trades — a stop, when
//! there is one, strictly below the entry, and a target, when there is one,
//! strictly above it (`DEGENERATE_GEOMETRY`). Prices are compared as integers
//! at the larger of their scales.

use stock_domain::candidate::CandidateState;
use stock_domain::error::DomainError;
use stock_domain::numeric::Fixed;
use stock_domain::scenario::{Horizon, Invalidation, ScenarioCoordinates, ScenarioEnvelope};
use thiserror::Error;

use super::CandidateRecord;
use crate::ir::NormalizedStrategyIr;
use crate::registry::policy::PolicyRef;

/// Revision number of a candidate's first scenario (`STRATEGY.md` §3-5: a
/// position entered on it keeps `originating_scenario_revision = 1`).
pub const FIRST_SCENARIO_REVISION: u32 = 1;

/// The values a scenario needs that the package can only name.
///
/// An input bag: [`on_candidate_ready`] validates it against the IR.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScenarioFacts {
    /// Logical opportunity id; non-blank.
    pub scenario_id: String,
    /// The price of the IR's `coordinates.entry` label.
    pub entry_price: Fixed,
    /// The price of the IR's `coordinates.stop` label, if it declares one.
    pub stop_price: Option<Fixed>,
    /// The price of the IR's `coordinates.target` label, if it declares one.
    pub target_price: Option<Fixed>,
    /// The instant of the IR's `coordinates.expiry` label.
    pub expiry_at_ns: i64,
    /// The structural level the stop label's price hangs from — the swing
    /// factory's floor (`SwingProvenance::floor`): the support zone's low or,
    /// absent one, the breakout level. Only with a stop: the level is the
    /// stop's own structure.
    pub structure_floor: Option<Fixed>,
    /// STR-32 `PB-PULL`: the legs below the entry the V2 factory chose on
    /// evidence bands (`LegPlan::Bands`); empty otherwise.
    pub ladder_legs: Vec<Fixed>,
    /// STR-32 `PB-MOM`: the anchor's trigger-bar completion (02's
    /// `MomentumAnchor::observed_at_ns`); `None` otherwise.
    pub anchor_observed_at_ns: Option<i64>,
    /// TRADING-PIPELINE §7-3: the support scenario that replaced the pair's own playbook
    /// (`stock_domain::scenario::SupportRevision`); `None` for the pair's own.
    pub support: Option<stock_domain::scenario::SupportRevision>,
}

/// Why no scenario was built.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum ScenarioRefusal {
    /// A scenario is built for an `OBSERVING` candidate only.
    #[error("a scenario is built for an OBSERVING candidate, not a {state} one")]
    NotObserving { state: CandidateState },
    /// A revision is built for a `SCENARIO_READY` candidate with a scenario only.
    #[error("a scenario revision is built for a SCENARIO_READY candidate, not a {state} one")]
    NotRevisable { state: CandidateState },
    /// No further scenario revision fits `u32`.
    #[error("the scenario's revisions are exhausted")]
    ScenarioRevisionExhausted,
    /// The IR is not the package the candidate was discovered by.
    #[error("candidate package {candidate} is not {package}")]
    PackageMismatch { candidate: String, package: String },
    /// The candidate's horizon is not the package's scenario horizon.
    #[error("candidate horizon {candidate} is not the package's scenario horizon {package}")]
    HorizonMismatch {
        candidate: Horizon,
        package: Horizon,
    },
    /// The scenario id is blank.
    #[error("scenario_id must not be blank")]
    BlankScenarioId,
    /// The IR declares this coordinate label and no fact supplies it.
    #[error("the package declares coordinate {label} and no fact supplies it")]
    FactMissing { label: String },
    /// A fact supplies a coordinate the IR declares absent.
    #[error("a fact supplies {coordinate}, which the package declares absent")]
    FactUndeclared { coordinate: &'static str },
    /// The scenario would expire no later than the candidate was created.
    #[error("expiry {expiry_at_ns} is not after the candidate's creation {created_at_ns}")]
    ExpiryNotAfterCreation {
        expiry_at_ns: i64,
        created_at_ns: i64,
    },
    /// The long geometry `stop < entry < target` does not hold.
    #[error("degenerate geometry: {reason}")]
    DegenerateGeometry { reason: &'static str },
    /// A `stock-domain` constructor refused.
    #[error(transparent)]
    Domain(#[from] DomainError),
}

impl ScenarioRefusal {
    /// Stable diagnostic code, one per variant.
    pub const fn code(&self) -> &'static str {
        match self {
            Self::NotObserving { .. } => "NOT_OBSERVING",
            Self::NotRevisable { .. } => "NOT_REVISABLE",
            Self::ScenarioRevisionExhausted => "SCENARIO_REVISION_EXHAUSTED",
            Self::PackageMismatch { .. } => "PACKAGE_MISMATCH",
            Self::HorizonMismatch { .. } => "HORIZON_MISMATCH",
            Self::BlankScenarioId => "BLANK_SCENARIO_ID",
            Self::FactMissing { .. } => "FACT_MISSING",
            Self::FactUndeclared { .. } => "FACT_UNDECLARED",
            Self::ExpiryNotAfterCreation { .. } => "EXPIRY_NOT_AFTER_CREATION",
            Self::DegenerateGeometry { .. } => "DEGENERATE_GEOMETRY",
            Self::Domain(_) => "DOMAIN_REFUSED",
        }
    }
}

/// Builds revision [`FIRST_SCENARIO_REVISION`] of `candidate`'s scenario
/// (table in the module doc).
///
/// Refusal order: candidate state, package, horizon, scenario id, stop,
/// target, the domain coordinate rules, expiry against creation, the long
/// geometry, then the domain envelope rules.
pub fn on_candidate_ready(
    candidate: &CandidateRecord,
    facts: &ScenarioFacts,
    ir: &NormalizedStrategyIr,
) -> Result<ScenarioEnvelope, ScenarioRefusal> {
    if candidate.state() != CandidateState::Observing {
        return Err(ScenarioRefusal::NotObserving {
            state: candidate.state(),
        });
    }
    envelope(candidate, facts, ir, FIRST_SCENARIO_REVISION)
}

/// Builds the next revision of `candidate`'s scenario (TRADING-PIPELINE §7-3, lead 46
/// 2026-10-13): the candidate's current revision + 1, every field by the same rules as
/// [`on_candidate_ready`] (module doc table) — the scenario id stays the factory's, so the
/// registry checks it is the same scenario ([`super::CandidateRegistry::revise_scenario`]).
///
/// Refused: a candidate that is not `SCENARIO_READY` with a scenario (`NOT_REVISABLE`), a
/// revision past `u32::MAX`, then every refusal of [`on_candidate_ready`] after its state.
pub fn on_candidate_revised(
    candidate: &CandidateRecord,
    facts: &ScenarioFacts,
    ir: &NormalizedStrategyIr,
) -> Result<ScenarioEnvelope, ScenarioRefusal> {
    let current = candidate
        .scenario()
        .filter(|_| candidate.state() == CandidateState::ScenarioReady)
        .ok_or(ScenarioRefusal::NotRevisable {
            state: candidate.state(),
        })?;
    let revision = current
        .revision()
        .checked_add(1)
        .ok_or(ScenarioRefusal::ScenarioRevisionExhausted)?;
    envelope(candidate, facts, ir, revision)
}

/// The envelope of `candidate` at `revision` (module doc table); the state was checked.
fn envelope(
    candidate: &CandidateRecord,
    facts: &ScenarioFacts,
    ir: &NormalizedStrategyIr,
    revision: u32,
) -> Result<ScenarioEnvelope, ScenarioRefusal> {
    let id = candidate.id();
    if id.strategy_id() != ir.identity.strategy_id || id.strategy_version() != ir.identity.version {
        return Err(ScenarioRefusal::PackageMismatch {
            candidate: format!("{}@{}", id.strategy_id(), id.strategy_version()),
            package: format!("{}@{}", ir.identity.strategy_id, ir.identity.version),
        });
    }
    let scenario = &ir.scenario;
    if id.horizon() != scenario.horizon {
        return Err(ScenarioRefusal::HorizonMismatch {
            candidate: id.horizon(),
            package: scenario.horizon,
        });
    }
    if facts.scenario_id.trim().is_empty() {
        return Err(ScenarioRefusal::BlankScenarioId);
    }
    let stop = coordinate(
        "stop",
        scenario.coordinates.stop.as_deref(),
        facts.stop_price,
    )?;
    let target = coordinate(
        "target",
        scenario.coordinates.target.as_deref(),
        facts.target_price,
    )?;
    if facts.structure_floor.is_some() && stop.is_none() {
        return Err(ScenarioRefusal::FactUndeclared {
            coordinate: "structure_floor",
        });
    }
    // OVERHAUL-1103 O-5: a support band's scenario waits as the pullback it is traded as.
    let wait_label = facts
        .support
        .as_ref()
        .and_then(crate::playbook::support_wait_label)
        .map_or_else(|| scenario.coordinates.wait_label.clone(), str::to_owned);
    let mut coordinates = ScenarioCoordinates::new(
        facts.entry_price,
        stop,
        target,
        wait_label,
        facts.expiry_at_ns,
    )?;
    if let Some(floor) = facts.structure_floor {
        coordinates = coordinates.with_structure_floor(floor)?;
    }
    if !facts.ladder_legs.is_empty() {
        coordinates = coordinates.with_ladder_legs(facts.ladder_legs.clone())?;
    }
    if let Some(at) = facts.anchor_observed_at_ns {
        coordinates = coordinates.with_anchor_observed_at_ns(at)?;
    }
    if let Some(support) = &facts.support {
        coordinates = coordinates.with_support(support.clone())?;
    }
    let created_at_ns = candidate.created().decision_at_ns();
    if facts.expiry_at_ns <= created_at_ns {
        return Err(ScenarioRefusal::ExpiryNotAfterCreation {
            expiry_at_ns: facts.expiry_at_ns,
            created_at_ns,
        });
    }
    if let Some(stop) = stop
        && !below(stop, facts.entry_price)?
    {
        return Err(ScenarioRefusal::DegenerateGeometry {
            reason: "the stop is not below the entry",
        });
    }
    if let Some(target) = target
        && !below(facts.entry_price, target)?
    {
        return Err(ScenarioRefusal::DegenerateGeometry {
            reason: "the target is not above the entry",
        });
    }
    let invalidation = scenario
        .invalidation
        .iter()
        .map(|clause| Invalidation {
            kind: clause.kind,
            spec: clause.spec.clone(),
        })
        .collect();
    Ok(ScenarioEnvelope::new(
        facts.scenario_id.clone(),
        revision,
        id.clone(),
        scenario.horizon,
        String::new(),
        scenario.entry_opportunities.clone(),
        coordinates,
        invalidation,
        scenario.policy_version.clone(),
        scenario.policy_refs.iter().map(PolicyRef::pin).collect(),
    )?)
}

/// `low < high`, compared as integers at the larger of the two scales
/// (`Fixed::normalize_to`, never `f64`); a rescale that leaves `i64` is a
/// domain refusal.
fn below(low: Fixed, high: Fixed) -> Result<bool, DomainError> {
    let scale = low.scale().max(high.scale());
    Ok(low.normalize_to(scale)?.raw() < high.normalize_to(scale)?.raw())
}

/// A declared coordinate needs its fact; an absent one takes none.
fn coordinate(
    coordinate: &'static str,
    declared: Option<&str>,
    supplied: Option<Fixed>,
) -> Result<Option<Fixed>, ScenarioRefusal> {
    match (declared, supplied) {
        (Some(_), Some(price)) => Ok(Some(price)),
        (Some(label), None) => Err(ScenarioRefusal::FactMissing {
            label: label.to_string(),
        }),
        (None, None) => Ok(None),
        (None, Some(_)) => Err(ScenarioRefusal::FactUndeclared { coordinate }),
    }
}
