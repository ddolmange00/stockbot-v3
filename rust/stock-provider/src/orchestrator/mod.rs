//! Orchestrator: the only thing allowed to decide that a provider may be
//! called, and the only thing that publishes what a capability is worth right
//! now (`ARCHITECTURE.md` §6, `plan/DAT.md` IN-0046·IN-0091,
//! GPT-PROPOSAL-0001 §4).
//!
//! Four pieces behind one front door:
//!
//! | module | role |
//! |---|---|
//! | [`registry`] | capability -> primary/fallback, semantics, budget, priority |
//! | [`budget`] | rate / concurrency / daily quota / monthly cost / priority floor |
//! | [`fault_profile`] | `provider x fault kind -> state` data table |
//! | [`health`] | per-provider FSM with recovery hysteresis |
//!
//! [`Orchestrator::may_call`] is that front door: it resolves which provider
//! serves a capability, checks the budget for the requested priority and hands
//! back a permit, or says which gate refused and why. Nothing else should be
//! assembling those four answers by hand.
//!
//! # No global "everything is fine" flag
//!
//! The output of [`Orchestrator::capability_status`] is **per capability**.
//! There is deliberately no `protective_paths_alive` boolean: one flag invites
//! a caller to stop protecting open positions when it flips. Instead every
//! route carries a [`registry::CapabilityClass`], so the consumer (S8 D) can
//! apply the rule itself — a `PROTECTION` capability degrading must never stop
//! position management, while a `NEW_ENTRY` capability degrading blocks new
//! risk.
//!
//! # Fallback is not equivalence
//!
//! A primary outage with a verified `EXACT` fallback may keep the capability
//! healthy. A `PARTIAL` fallback serves but can never restore `HEALTHY`. A
//! `NONE` route may not list a fallback at all. Material disagreement between
//! primary and fallback is `CONFLICTED` — never "pick the primary" or "pick
//! the newest" — and a conflict is checked **before** any fallback is
//! considered, so a healthy stand-in cannot hide it.

pub mod budget;
pub mod checkpoint;
pub mod fault_profile;
pub mod health;
pub mod registry;

use std::collections::{BTreeMap, BTreeSet};

use stock_domain::numeric::Fixed;
use stock_domain::quality::Quality;

use crate::error::ProviderError;
use crate::orchestrator::budget::{Budget, BudgetLedger, BudgetPriority, Permit};
use crate::orchestrator::fault_profile::FaultProfile;
use crate::orchestrator::health::{ProviderHealthFsm, RuntimeTransient, worse_of};
use crate::orchestrator::registry::{CapabilityClass, Equivalence, ProviderId, ProviderRegistry};

/// Outcome of comparing a primary value with a fallback value
/// (`plan/impl/IMP-50-DATA.md` §15).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum ComparisonOutcome {
    /// The two agree inside the declared tolerance.
    EquivalentWithinTolerance,
    /// They disagree materially. No winner is chosen here.
    MaterialConflict,
    /// The comparison itself could not be made (unreconcilable scales,
    /// negative tolerance, arithmetic out of range). Not a disagreement, and
    /// not an agreement.
    Malformed,
}

/// Compares a primary and a fallback value under an absolute tolerance.
///
/// Values are rescaled **upward only** to a common scale, which is lossless;
/// a downward rescale would decide the comparison by rounding. Anything that
/// cannot be compared honestly returns [`ComparisonOutcome::Malformed`]
/// instead of a verdict.
pub fn compare(a: Fixed, b: Fixed, tolerance: Fixed) -> ComparisonOutcome {
    if tolerance.raw() < 0 {
        return ComparisonOutcome::Malformed;
    }
    let scale = a.scale().max(b.scale()).max(tolerance.scale());
    let (Ok(a), Ok(b), Ok(tolerance)) = (
        a.normalize_to(scale),
        b.normalize_to(scale),
        tolerance.normalize_to(scale),
    ) else {
        return ComparisonOutcome::Malformed;
    };
    let Some(diff) = i128::from(a.raw()).checked_sub(i128::from(b.raw())) else {
        return ComparisonOutcome::Malformed;
    };
    if diff.abs() <= i128::from(tolerance.raw()) {
        ComparisonOutcome::EquivalentWithinTolerance
    } else {
        ComparisonOutcome::MaterialConflict
    }
}

/// Which provider is currently answering for a capability.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Serving {
    /// The registered primary.
    Primary(ProviderId),
    /// A fallback, with the equivalence grade the registry declared.
    Fallback {
        /// The provider actually answering.
        provider: ProviderId,
        /// How equivalent the registry says it is.
        equivalence: Equivalence,
    },
    /// Nobody: neither the primary nor any usable fallback can serve.
    None,
}

impl Serving {
    /// The provider that would be called, if any.
    pub const fn provider(&self) -> Option<&ProviderId> {
        match self {
            Serving::Primary(provider) => Some(provider),
            Serving::Fallback { provider, .. } => Some(provider),
            Serving::None => None,
        }
    }
}

/// Published state of one capability.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CapabilityStatus {
    /// Canonical capability name.
    pub capability: String,
    /// What the capability is allowed to gate.
    pub class: CapabilityClass,
    /// Canonical six-term state (`STRATEGY.md` §9).
    pub state: Quality,
    /// Runtime transient of the serving provider, on its own axis.
    pub transient: Option<RuntimeTransient>,
    /// The serving provider is still proving its stream after a gap/resync.
    pub recovering: bool,
    /// Who is answering.
    pub serving: Serving,
}

/// Why [`Orchestrator::may_call`] said no.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RefusalReason {
    /// No provider can serve this capability right now.
    NoServingProvider {
        /// State the capability is in.
        state: Quality,
    },
    /// A budget ceiling or the priority floor refused the call.
    Budget {
        /// Provider that would have been called.
        provider: ProviderId,
        /// Ceiling that was hit.
        kind: budget::BudgetKind,
    },
}

/// Answer of the single call gate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CallDecision {
    /// The call may go ahead. Release the permit when it completes.
    Granted {
        /// Provider to call.
        provider: ProviderId,
        /// Capability state at the moment of the decision.
        state: Quality,
        /// Budget permit; hand it back with [`Orchestrator::release`].
        permit: Permit,
    },
    /// The call may not go ahead.
    Refused {
        /// Why.
        reason: RefusalReason,
    },
}

/// Registry + budgets + health, with the fallback rules applied.
#[derive(Clone, Debug)]
pub struct Orchestrator {
    registry: ProviderRegistry,
    profile: FaultProfile,
    ledger: BudgetLedger,
    health: BTreeMap<ProviderId, ProviderHealthFsm>,
    /// Capabilities where primary and fallback disagreed materially. Latched
    /// until explicitly cleared.
    conflicted: BTreeSet<String>,
    /// Capabilities whose last comparison could not be made. Not latched: the
    /// next comparable pair clears it.
    uncomparable: BTreeSet<String>,
}

impl Orchestrator {
    /// Builds an orchestrator, creating one health FSM per routed provider and
    /// one budget per routed provider.
    ///
    /// Every routed provider must have a row in `profile`; a provider with no
    /// declared fault behaviour cannot be given a state when it breaks.
    pub fn new(
        registry: ProviderRegistry,
        profile: FaultProfile,
        freshness_sla_ns: i64,
        started_at_ns: i64,
    ) -> Result<Orchestrator, ProviderError> {
        let mut health = BTreeMap::new();
        for route in registry.routes() {
            for provider in std::iter::once(&route.primary).chain(route.fallback.iter()) {
                if !health.contains_key(provider) {
                    health.insert(
                        provider.clone(),
                        ProviderHealthFsm::new(provider.clone(), &profile, freshness_sla_ns)?,
                    );
                }
            }
        }
        let ledger = BudgetLedger::new(registry.budgets(), started_at_ns)?;
        Ok(Orchestrator {
            registry,
            profile,
            ledger,
            health,
            conflicted: BTreeSet::new(),
            uncomparable: BTreeSet::new(),
        })
    }

    /// The validated registry.
    pub const fn registry(&self) -> &ProviderRegistry {
        &self.registry
    }

    /// The active fault profile.
    pub const fn profile(&self) -> &FaultProfile {
        &self.profile
    }

    /// The budget ledger, for period rolls and leak sweeps.
    pub const fn ledger_mut(&mut self) -> &mut BudgetLedger {
        &mut self.ledger
    }

    /// Budget declared for `provider`.
    pub fn budget(&self, provider: &ProviderId) -> Result<&Budget, ProviderError> {
        self.registry.budget(provider)
    }

    /// Health FSM for `provider`.
    pub fn health(&self, provider: &ProviderId) -> Result<&ProviderHealthFsm, ProviderError> {
        self.health
            .get(provider)
            .ok_or_else(|| ProviderError::UnknownProvider(provider.to_string()))
    }

    /// Mutable health FSM for `provider`, for feeding faults and successes.
    pub fn health_mut(
        &mut self,
        provider: &ProviderId,
    ) -> Result<&mut ProviderHealthFsm, ProviderError> {
        self.health
            .get_mut(provider)
            .ok_or_else(|| ProviderError::UnknownProvider(provider.to_string()))
    }

    /// The single call gate: resolve the serving provider, apply the budget,
    /// hand back a permit.
    ///
    /// `priority` may be no more privileged than the route's declared
    /// `budget_priority` — research must not be able to spend the live-truth
    /// reserve by asking nicely.
    pub fn may_call(
        &mut self,
        capability: &str,
        priority: BudgetPriority,
        now_ns: i64,
    ) -> Result<CallDecision, ProviderError> {
        let declared = self.registry.route(capability)?.budget_priority;
        if !priority.is_within(declared) {
            return Err(ProviderError::PriorityEscalation {
                capability: capability.to_string(),
                declared,
                requested: priority,
            });
        }
        let status = self.capability_status(capability)?;
        let Some(provider) = status.serving.provider().cloned() else {
            return Ok(CallDecision::Refused {
                reason: RefusalReason::NoServingProvider {
                    state: status.state,
                },
            });
        };
        match self.ledger.try_acquire(&provider, priority, now_ns) {
            Ok(permit) => Ok(CallDecision::Granted {
                provider,
                state: status.state,
                permit,
            }),
            Err(ProviderError::Exhausted { kind, .. }) => Ok(CallDecision::Refused {
                reason: RefusalReason::Budget { provider, kind },
            }),
            Err(other) => Err(other),
        }
    }

    /// Hands a permit back to the ledger.
    pub fn release(&mut self, permit: &Permit) -> Result<(), ProviderError> {
        self.ledger.release(permit)
    }

    /// Records the result of comparing primary and fallback for `capability`.
    ///
    /// A [`ComparisonOutcome::MaterialConflict`] latches the capability to
    /// `CONFLICTED`; it is cleared only by an explicit
    /// [`Orchestrator::clear_conflict`] once a human or a resolution revision
    /// has decided. No winner is picked automatically.
    ///
    /// A [`ComparisonOutcome::Malformed`] is **not** a disagreement and is not
    /// latched: we could not compare, so the capability is held at `DEGRADED`
    /// until the next comparison succeeds. Treating it as a conflict would
    /// need a human to clear an arithmetic problem.
    pub fn record_comparison(
        &mut self,
        capability: &str,
        outcome: ComparisonOutcome,
    ) -> Result<(), ProviderError> {
        self.registry.route(capability)?;
        match outcome {
            ComparisonOutcome::EquivalentWithinTolerance => {
                self.uncomparable.remove(capability);
            }
            ComparisonOutcome::MaterialConflict => {
                self.uncomparable.remove(capability);
                self.conflicted.insert(capability.to_string());
            }
            ComparisonOutcome::Malformed => {
                self.uncomparable.insert(capability.to_string());
            }
        }
        Ok(())
    }

    /// Clears a latched conflict after it has been resolved upstream, on the
    /// capability and on every provider FSM that is stuck on it.
    pub fn clear_conflict(&mut self, capability: &str, now_ns: i64) -> Result<(), ProviderError> {
        let route = self.registry.route(capability)?.clone();
        self.conflicted.remove(capability);
        for provider in std::iter::once(&route.primary).chain(route.fallback.iter()) {
            self.health_mut(provider)?.clear_conflict(now_ns)?;
        }
        Ok(())
    }

    /// Current state of one capability.
    pub fn capability_status(&self, capability: &str) -> Result<CapabilityStatus, ProviderError> {
        let route = self.registry.route(capability)?;
        let primary = self.health(&route.primary)?;

        // A disagreement outranks everything, and is checked before any
        // fallback: a healthy stand-in must not be able to hide it. The latch
        // and the provider FSM are one condition, not two.
        let mut conflicted = self.conflicted.contains(capability);
        for provider in std::iter::once(&route.primary).chain(route.fallback.iter()) {
            if self.health(provider)?.state() == Quality::Conflicted {
                conflicted = true;
            }
        }
        if conflicted {
            return Ok(CapabilityStatus {
                capability: capability.to_string(),
                class: route.class,
                state: Quality::Conflicted,
                transient: primary.transient(),
                recovering: primary.recovering(),
                serving: Serving::Primary(route.primary.clone()),
            });
        }

        // "We could not compare" is not "they agree": hold the capability at
        // DEGRADED for as long as it stands.
        let floor = if self.uncomparable.contains(capability) {
            Quality::Degraded
        } else {
            Quality::Healthy
        };

        if primary.state() == Quality::Healthy {
            return Ok(CapabilityStatus {
                capability: capability.to_string(),
                class: route.class,
                state: floor,
                transient: primary.transient(),
                recovering: primary.recovering(),
                serving: Serving::Primary(route.primary.clone()),
            });
        }

        // A `NONE` route carries no fallback at all (the registry refuses one),
        // so only `EXACT` and `PARTIAL` reach the loop.
        for candidate in &route.fallback {
            let fsm = self.health(candidate)?;
            if fsm.state() != Quality::Healthy {
                continue;
            }
            let state = match route.semantic_equivalence {
                // A verified exact fallback carries the capability whole.
                Equivalence::Exact => Quality::Healthy,
                // A partial fallback serves, but the capability is below
                // contract for as long as it does.
                Equivalence::Partial => Quality::Degraded,
                Equivalence::None => continue,
            };
            return Ok(CapabilityStatus {
                capability: capability.to_string(),
                class: route.class,
                state: worse_of(state, floor),
                transient: fsm.transient(),
                recovering: fsm.recovering(),
                serving: Serving::Fallback {
                    provider: candidate.clone(),
                    equivalence: route.semantic_equivalence,
                },
            });
        }

        let state = worse_of(primary.state(), floor);
        Ok(CapabilityStatus {
            capability: capability.to_string(),
            class: route.class,
            state,
            transient: primary.transient(),
            recovering: primary.recovering(),
            serving: if primary.state() == Quality::Missing
                || primary.state() == Quality::Unsupported
            {
                Serving::None
            } else {
                Serving::Primary(route.primary.clone())
            },
        })
    }

    /// State of every routed capability, in capability order.
    pub fn capability_statuses(&self) -> Result<Vec<CapabilityStatus>, ProviderError> {
        self.registry
            .routes()
            .map(|route| self.capability_status(&route.capability))
            .collect()
    }
}
