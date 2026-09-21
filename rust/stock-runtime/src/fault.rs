//! Deterministic, offline fault drills (IMP-90 §1–9).
//!
//! The harness injects immediately before a declared engine delivery sequence.
//! Adapters own effects: provider adapters must use `stock-provider`'s existing
//! fault profile/health FSM, execution adapters its order/reconcile reducers.
//! This module deliberately contains no replacement trading or provider policy.
//! A target must be an offline fixture; no production target is supplied here.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use stock_domain::{execution::OrderState, quality::Quality};

use crate::ReleaseBundleId;
use crate::event::{EngineEvent, EventId};
use crate::lifecycle::ServiceKind;
use crate::release::{EvidenceRef, ReleaseBundle, ReleaseBundleIdentity};

/// Invalid fixtures, missing observations and target failures are refusals.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum FaultError {
    /// The fixture cannot identify a unique injection boundary or expectation.
    #[error("invalid fault fixture: {0}")]
    Invalid(String),
    /// The target did not execute the requested offline operation.
    #[error("offline fault target failed: {0}")]
    Target(String),
    /// The bytes under test changed, even if their display label stayed equal.
    #[error("fault evidence release bundle mismatch")]
    BundleMismatch,
}

macro_rules! scope_id {
    ($name:ident, $doc:literal) => {
        #[doc = $doc]
        #[derive(
            Clone, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
        )]
        #[serde(try_from = "String")]
        pub struct $name(String);
        impl $name {
            /// Rejects a blank fixture identity.
            pub fn new(value: impl Into<String>) -> Result<Self, FaultError> {
                let value = value.into();
                if value.trim().is_empty() {
                    return Err(FaultError::Invalid(
                        concat!(stringify!($name), " is blank").into(),
                    ));
                }
                Ok(Self(value))
            }
            /// The declared identity; never a generated alias.
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }
        impl TryFrom<String> for $name {
            type Error = FaultError;
            fn try_from(value: String) -> Result<Self, Self::Error> {
                Self::new(value)
            }
        }
    };
}
scope_id!(CapabilityId, "Capability route key in an offline fixture.");
scope_id!(SourceId, "Feed source key in an offline fixture.");
scope_id!(
    StrategyId,
    "Strategy instance whose continuation is exercised."
);

/// Transaction/lifecycle boundaries from IMP-90 §6, not OS process signals.
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum CrashPoint {
    /// No reservation is durable yet.
    BeforeReservationCommit,
    /// Reservation and intent are durable; no send has been observed.
    AfterIntentCommit,
    /// Send may have reached the broker; acknowledgement is absent.
    AfterSendBeforeAck,
    /// A partial fill has become durable.
    AfterPartialFill,
    /// A cancel request is outstanding.
    AfterCancelRequest,
    /// The deployment activation transaction is interrupted.
    DuringActivation,
}

/// Typed injections. Durations and clock offsets are supplied data, never read.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Fault {
    /// Provider deadline expired.
    ProviderTimeout(CapabilityId),
    /// Provider response failed schema validation.
    ProviderMalformed(CapabilityId),
    /// Primary and fallback disagree.
    ProviderConflict(CapabilityId),
    /// HTTP 429 or equivalent.
    ProviderRateLimited(CapabilityId),
    /// Credential rejection.
    ProviderAuth(CapabilityId),
    /// Missing feed sequence; reconnect alone must not clear it.
    FeedGap(SourceId),
    /// Broker truth cannot be read.
    BrokerReadTimeout,
    /// Send outcome unknown; reconciliation must precede any retry.
    BrokerAmbiguousSubmit,
    /// Cancel outcome unknown.
    BrokerCancelTimeout,
    /// Replay the named event against the target's existing deduplication path.
    DuplicateEvent(EventId),
    /// Deliver a source event out of causal order inside the target.
    OutOfOrderEvent,
    /// Transaction cannot obtain its SQLite write lock.
    SqliteLocked,
    /// Execution state integrity failed.
    SqliteCorrupt,
    /// Truncated write-ahead log.
    SqliteTruncatedWal,
    /// Unsupported database generation.
    SqliteSchemaMismatch,
    /// Another owner has taken the write lease.
    WriterLeaseLost,
    /// Restart the named fixture service with its durable state.
    ProcessCrash(ServiceKind),
    /// Restart at a specific durable/side-effect boundary.
    ProcessCrashAt {
        /// Interrupted service.
        service: ServiceKind,
        /// Interrupted step.
        point: CrashPoint,
    },
    /// Low disk / Parquet write refusal.
    DiskLow,
    /// Scan storm or queue saturation.
    CpuPressure,
    /// Cache/Arrow/scan memory pressure.
    MemoryPressure,
    /// Positive wall-clock skew, leaving monotonic deadlines unchanged.
    ClockSkew(Duration),
    /// Signed wall-clock jump, including backwards jumps.
    ClockJump {
        /// Signed nanoseconds added to wall time only.
        delta_ns: i64,
    },
    /// Suspend/wake or unhealthy time synchronization.
    ClockUnhealthy,
    /// Both provider and broker transport become unavailable.
    NetworkDisconnect,
    /// Repeated reconnection must not duplicate subscriptions or orders.
    NetworkReconnect,
    /// Name lookup fails.
    NetworkDnsFailure,
    /// Network interface changes.
    NetworkInterfaceChange,
}

/// New-risk probe result, kept separate from protection and reconciliation.
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub enum NewRisk {
    /// The exercised gate rejected new risk.
    Blocked,
    /// The exercised gate allowed new risk.
    Allowed,
}

/// Protection requirements must be declared before injecting the fault.
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub enum ProtectiveActions {
    /// At least one successful protective action must be observed.
    Continue,
    /// Success if possible; otherwise a concrete unavailability reason is required.
    ContinueIfPossible,
}

/// Observed reconcile obligation, not a claim that broker truth was available.
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub enum ReconcileState {
    /// This observation carries no pending reconcile obligation.
    NotRequired,
    /// Requested and unresolved; new risk stays blocked as declared.
    Required,
    /// Broker/mock reconciliation completed.
    Completed,
}

/// Cumulative probe counters, not just static readiness flags.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct StrategyObservation {
    /// Result of the new-risk probe.
    pub new_risk: NewRisk,
    /// Number of decisions actually processed since fixture start.
    pub decisions: u64,
    /// Number of new-risk probes actually exercised since fixture start.
    pub risk_probes: u64,
}

/// Full observation supplied by an offline adapter after executing a delivery.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct FaultObservation {
    /// Content identity of the actual target artifacts.
    pub release_identity: ReleaseBundleIdentity,
    /// Complete capability snapshot, including unaffected routes.
    pub capabilities: BTreeMap<CapabilityId, Quality>,
    /// Complete strategy probe results for the declared fixture universe.
    pub strategies: BTreeMap<StrategyId, StrategyObservation>,
    /// Protection can be attempted with the available broker/state truth.
    pub protection_possible: bool,
    /// Protective actions completed at this checkpoint.
    pub protective_actions: u64,
    /// Explanation/evidence when protection is impossible.
    pub protection_unavailable: Option<EvidenceRef>,
    /// Reconciliation obligation/result.
    pub reconcile: ReconcileState,
    /// Optional order state, directly read from the execution reducer.
    pub order_state: Option<OrderState>,
    /// Cumulative physical/mock sends by logical idempotency key, including failed sends.
    pub order_submits: BTreeMap<String, u64>,
    /// Active subscription count by logical subscription identity.
    pub subscriptions: BTreeMap<String, u64>,
    /// Absolute monotonic deadline; a wall-clock fault must not move it.
    pub monotonic_deadline_ns: Option<u64>,
    /// Wall-clock PIT metadata remains accompanied by its health flag.
    pub clock_healthy: bool,
    /// Trace/reducer outputs that back this checkpoint; empty is refused.
    pub evidence_refs: Vec<EvidenceRef>,
}

/// Expected result declared before the first target call (IMP-90 §2).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct FaultExpectation {
    /// New-risk result for every affected strategy.
    pub new_risk: NewRisk,
    /// Protection obligation.
    pub protective_actions: ProtectiveActions,
    /// Exact required/complete/no-obligation result.
    pub reconcile: ReconcileState,
    /// Exact post-fault states; all unlisted capabilities must remain unchanged.
    pub affected_capabilities: BTreeMap<CapabilityId, Quality>,
    /// Strategies whose risk gates must return `new_risk`.
    pub affected_strategies: BTreeSet<StrategyId>,
    /// Unrelated strategies must process a decision and allow their risk probe.
    pub unrelated_strategies: BTreeSet<StrategyId>,
    /// Only zero is a valid acceptance target.
    pub duplicate_orders: u64,
    /// Required execution state when this drill targets an order.
    pub order_state: Option<OrderState>,
    /// Require unhealthy wall-clock metadata and an unchanged monotonic deadline.
    pub clock_fault: bool,
}

impl FaultExpectation {
    fn validate(&self) -> Result<(), FaultError> {
        if self.duplicate_orders != 0
            || self.affected_strategies.is_empty()
            || !self
                .affected_strategies
                .is_disjoint(&self.unrelated_strategies)
        {
            return Err(FaultError::Invalid(
                "zero duplicates, exercised risk scope and disjoint strategies required".into(),
            ));
        }
        Ok(())
    }

    /// Compares executed observations with the declaration; absent probes fail.
    pub fn evaluate(
        &self,
        before: &FaultObservation,
        after: &FaultObservation,
    ) -> Result<Vec<FaultViolation>, FaultError> {
        self.validate()?;
        if before.release_identity != after.release_identity {
            return Err(FaultError::BundleMismatch);
        }
        let mut failures = Vec::new();
        if after.evidence_refs.is_empty() {
            failures.push(FaultViolation::MissingEvidence);
        }
        let expected_strategies: BTreeSet<_> = self
            .affected_strategies
            .union(&self.unrelated_strategies)
            .cloned()
            .collect();
        if after.strategies.keys().cloned().collect::<BTreeSet<_>>() != expected_strategies
            || before.strategies.keys().cloned().collect::<BTreeSet<_>>() != expected_strategies
        {
            failures.push(FaultViolation::StrategyCoverage);
        }
        for id in &expected_strategies {
            let expected = if self.unrelated_strategies.contains(id) {
                NewRisk::Allowed
            } else {
                self.new_risk
            };
            match (before.strategies.get(id), after.strategies.get(id)) {
                (Some(old), Some(value))
                    if value.new_risk == expected
                        && value.decisions > old.decisions
                        && value.risk_probes > old.risk_probes => {}
                _ => failures.push(FaultViolation::Strategy(id.clone())),
            }
        }
        if before.capabilities.keys().collect::<Vec<_>>()
            != after.capabilities.keys().collect::<Vec<_>>()
        {
            failures.push(FaultViolation::CapabilityCoverage);
        }
        for (id, expected) in &self.affected_capabilities {
            if !before.capabilities.contains_key(id) || after.capabilities.get(id) != Some(expected)
            {
                failures.push(FaultViolation::Capability(id.clone()));
            }
        }
        for (id, old) in &before.capabilities {
            if !self.affected_capabilities.contains_key(id)
                && after.capabilities.get(id) != Some(old)
            {
                failures.push(FaultViolation::Capability(id.clone()));
            }
        }
        if after.protection_possible {
            if after.protective_actions == 0 || after.protection_unavailable.is_some() {
                failures.push(FaultViolation::Protection);
            }
        } else if self.protective_actions == ProtectiveActions::Continue
            || after.protection_unavailable.is_none()
            || after.protective_actions != 0
        {
            failures.push(FaultViolation::Protection);
        }
        if after.reconcile != self.reconcile {
            failures.push(FaultViolation::Reconcile);
        }
        if self.order_state.is_some() && after.order_state != self.order_state {
            failures.push(FaultViolation::OrderState);
        }
        if after
            .order_submits
            .iter()
            .any(|(key, count)| key.trim().is_empty() || *count > 1)
            || before
                .order_submits
                .iter()
                .any(|(key, count)| after.order_submits.get(key).is_none_or(|new| new < count))
        {
            failures.push(FaultViolation::DuplicateOrder);
        }
        if after
            .subscriptions
            .iter()
            .any(|(key, count)| key.trim().is_empty() || *count > 1)
        {
            failures.push(FaultViolation::DuplicateSubscription);
        }
        if self.clock_fault
            && (after.clock_healthy
                || before.monotonic_deadline_ns.is_none()
                || after.monotonic_deadline_ns != before.monotonic_deadline_ns)
        {
            failures.push(FaultViolation::Clock);
        }
        Ok(failures)
    }
}

/// A named failed proof, retained in the report instead of reduced to a bool.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub enum FaultViolation {
    /// Trace/evidence absent.
    MissingEvidence,
    /// Fixture strategy inventory was not fully observed.
    StrategyCoverage,
    /// Risk probe or continuation failed for this strategy.
    Strategy(StrategyId),
    /// Capability inventory disappeared or grew during the drill.
    CapabilityCoverage,
    /// Target state or isolation failed.
    Capability(CapabilityId),
    /// Protection failed or was skipped without a reason.
    Protection,
    /// Reconcile obligation differs.
    Reconcile,
    /// Execution state differs.
    OrderState,
    /// Repeated logical send or counter history loss.
    DuplicateOrder,
    /// Repeated logical subscription.
    DuplicateSubscription,
    /// Wall-clock health/deadline isolation failed.
    Clock,
}

/// One declaration evaluated after the selected delivery. Empty faults allow
/// recovery checkpoints, but a run must contain at least one actual injection.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct FaultCheckpoint {
    /// Faults are injected immediately before this engine sequence.
    pub before_engine_delivery_seq: u64,
    /// Declaration order is injection order; never sorted by enum/name/time.
    pub faults: Vec<Fault>,
    /// Expected post-delivery observation.
    pub expectation: FaultExpectation,
}

/// Contract for an offline composition of the existing semantic owners.
/// Implementations must error on unsupported injections, never acknowledge a
/// fault they did not apply. `observe` must read actual target state/counters.
pub trait OfflineFaultTarget<P> {
    /// Snapshot current state. No delivery or fault is executed by observing.
    fn observe(&self) -> Result<FaultObservation, FaultError>;
    /// Apply one fault at the supplied causal boundary.
    fn inject(&mut self, fault: &Fault, before_engine_delivery_seq: u64) -> Result<(), FaultError>;
    /// Execute one fixture delivery through the target's real reducers.
    fn deliver(&mut self, event: &EngineEvent<P>) -> Result<(), FaultError>;
}

/// Evaluated checkpoint evidence. Cannot be deserialized as a trusted verdict.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct FaultResult {
    checkpoint: FaultCheckpoint,
    before: FaultObservation,
    after: FaultObservation,
    violations: Vec<FaultViolation>,
}
impl FaultResult {
    /// Failed proofs for this checkpoint.
    pub fn violations(&self) -> &[FaultViolation] {
        &self.violations
    }
    /// Observed reducer/counter state.
    pub fn observation(&self) -> &FaultObservation {
        &self.after
    }
    /// The declaration that was executed.
    pub fn checkpoint(&self) -> &FaultCheckpoint {
        &self.checkpoint
    }
}

/// Offline fault-suite evidence; it says nothing about elapsed soak time.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct FaultReport {
    release_bundle_id: ReleaseBundleId,
    release_identity: ReleaseBundleIdentity,
    results: Vec<FaultResult>,
}
impl FaultReport {
    /// Every declaration ran and every proof passed.
    pub fn passed(&self) -> bool {
        !self.results.is_empty() && self.results.iter().all(|r| r.violations.is_empty())
    }
    /// Executed checkpoints and evidence, in causal order.
    pub fn results(&self) -> &[FaultResult] {
        &self.results
    }
    /// Reusing this evidence against different bytes is refused.
    pub fn verify_bundle(&self, bundle: &ReleaseBundle) -> Result<(), FaultError> {
        if self.release_bundle_id != *bundle.release_bundle_id()
            || self.release_identity != bundle.identity()
        {
            return Err(FaultError::BundleMismatch);
        }
        Ok(())
    }
}

/// Immutable fault plan bound to the exact build before the first target call.
#[derive(Clone, Debug)]
pub struct FaultHarness {
    release_bundle_id: ReleaseBundleId,
    release_identity: ReleaseBundleIdentity,
    checkpoints: Vec<FaultCheckpoint>,
}
impl FaultHarness {
    /// Refuses empty/unsorted plans, duplicate boundaries and invalid expectations.
    pub fn new(
        bundle: &ReleaseBundle,
        checkpoints: Vec<FaultCheckpoint>,
    ) -> Result<Self, FaultError> {
        if checkpoints.is_empty()
            || checkpoints.iter().all(|c| c.faults.is_empty())
            || checkpoints.windows(2).any(|pair| {
                pair[0].before_engine_delivery_seq >= pair[1].before_engine_delivery_seq
            })
        {
            return Err(FaultError::Invalid(
                "nonempty, strictly ordered fault plan required".into(),
            ));
        }
        for checkpoint in &checkpoints {
            checkpoint.expectation.validate()?;
        }
        Ok(Self {
            release_bundle_id: bundle.release_bundle_id().clone(),
            release_identity: bundle.identity(),
            checkpoints,
        })
    }

    /// Validates the entire tape/plan before mutation, then injects and delivers.
    /// Out-of-order/duplicate fault payloads belong inside the target; corrupting
    /// the harness's own causal schedule would make injection nondeterministic.
    pub fn run<P>(
        &self,
        events: &[EngineEvent<P>],
        target: &mut impl OfflineFaultTarget<P>,
    ) -> Result<FaultReport, FaultError> {
        if events.is_empty()
            || events
                .windows(2)
                .any(|p| p[0].ordering().engine_delivery_seq >= p[1].ordering().engine_delivery_seq)
        {
            return Err(FaultError::Invalid(
                "strictly increasing engine delivery sequences required".into(),
            ));
        }
        let sequences: BTreeSet<_> = events
            .iter()
            .map(|e| e.ordering().engine_delivery_seq)
            .collect();
        if self
            .checkpoints
            .iter()
            .any(|c| !sequences.contains(&c.before_engine_delivery_seq))
        {
            return Err(FaultError::Invalid(
                "injection boundary absent from tape".into(),
            ));
        }
        let mut results = Vec::new();
        let mut pending = self.checkpoints.iter().peekable();
        for event in events {
            let before = target.observe()?;
            if before.release_identity != self.release_identity {
                return Err(FaultError::BundleMismatch);
            }
            let checkpoint = pending
                .peek()
                .filter(|c| c.before_engine_delivery_seq == event.ordering().engine_delivery_seq)
                .copied();
            if let Some(c) = checkpoint {
                for fault in &c.faults {
                    target.inject(fault, c.before_engine_delivery_seq)?;
                }
            }
            target.deliver(event)?;
            let after = target.observe()?;
            if after.release_identity != self.release_identity {
                return Err(FaultError::BundleMismatch);
            }
            if after
                .order_submits
                .iter()
                .any(|(key, count)| key.trim().is_empty() || *count > 1)
                || before
                    .order_submits
                    .iter()
                    .any(|(key, count)| after.order_submits.get(key).is_none_or(|new| new < count))
                || after
                    .subscriptions
                    .iter()
                    .any(|(key, count)| key.trim().is_empty() || *count > 1)
            {
                return Err(FaultError::Target(
                    "duplicate send/subscription or lost send history".into(),
                ));
            }
            if let Some(c) = checkpoint {
                let violations = c.expectation.evaluate(&before, &after)?;
                results.push(FaultResult {
                    checkpoint: c.clone(),
                    before,
                    after,
                    violations,
                });
                pending.next();
            }
        }
        Ok(FaultReport {
            release_bundle_id: self.release_bundle_id.clone(),
            release_identity: self.release_identity.clone(),
            results,
        })
    }
}
