//! Time semantics: PIT four clocks, the three clock domains, the causal ordering
//! key and capability deadlines (`STRATEGY.md` §3-5 `time_semantics` / `ordering_key`
//! / `deadline`).

use core::cmp::Ordering;

use crate::error::DomainError;

/// The four point-in-time clocks that every datum and decision carries.
///
/// `occurred` = it happened, `available` = it became knowable, `ingested` = we
/// received it, `decision` = we acted. Research replay keys on `available`,
/// operational replay keys on approval/ingest — never on `occurred` alone.
///
/// Fields are private and serde routes through [`Pit4::new`]: neither a struct
/// literal nor a JSON payload may introduce look-ahead.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "Pit4Wire")]
pub struct Pit4 {
    occurred_at_ns: i64,
    available_at_ns: i64,
    ingested_at_ns: i64,
    decision_at_ns: i64,
}

/// Untrusted on-the-wire shape of [`Pit4`]; only reachable through `TryFrom`.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Pit4Wire {
    occurred_at_ns: i64,
    available_at_ns: i64,
    ingested_at_ns: i64,
    decision_at_ns: i64,
}

impl TryFrom<Pit4Wire> for Pit4 {
    type Error = DomainError;

    fn try_from(wire: Pit4Wire) -> Result<Self, Self::Error> {
        Pit4::new(
            wire.occurred_at_ns,
            wire.available_at_ns,
            wire.ingested_at_ns,
            wire.decision_at_ns,
        )
    }
}

impl Pit4 {
    /// Enforces `occurred <= available <= ingested <= decision`.
    ///
    /// A violation means look-ahead: the only honest response is to refuse the
    /// datum, not to clamp it.
    pub fn new(
        occurred_at_ns: i64,
        available_at_ns: i64,
        ingested_at_ns: i64,
        decision_at_ns: i64,
    ) -> Result<Pit4, DomainError> {
        if occurred_at_ns > available_at_ns
            || available_at_ns > ingested_at_ns
            || ingested_at_ns > decision_at_ns
        {
            return Err(DomainError::PitOrderViolation);
        }
        Ok(Pit4 {
            occurred_at_ns,
            available_at_ns,
            ingested_at_ns,
            decision_at_ns,
        })
    }

    /// Market event time (ns since unix epoch).
    pub const fn occurred_at_ns(&self) -> i64 {
        self.occurred_at_ns
    }

    /// Time the fact became publicly knowable.
    pub const fn available_at_ns(&self) -> i64 {
        self.available_at_ns
    }

    /// Time we actually received it.
    pub const fn ingested_at_ns(&self) -> i64 {
        self.ingested_at_ns
    }

    /// Time the decision was taken against it.
    pub const fn decision_at_ns(&self) -> i64 {
        self.decision_at_ns
    }
}

impl TryFrom<crate::ipc::Pit4> for Pit4 {
    type Error = DomainError;

    /// Wire -> domain through [`Pit4::new`]. An omitted clock is an error, not a
    /// zero: `0` would read as "1970", which orders before everything.
    fn try_from(wire: crate::ipc::Pit4) -> Result<Self, Self::Error> {
        fn required(value: Option<i64>, field: &str) -> Result<i64, DomainError> {
            value.ok_or_else(|| DomainError::MissingField(format!("stock.ipc.v1.Pit4.{field}")))
        }
        Pit4::new(
            required(wire.occurred_at_ns, "occurred_at_ns")?,
            required(wire.available_at_ns, "available_at_ns")?,
            required(wire.ingested_at_ns, "ingested_at_ns")?,
            required(wire.decision_at_ns, "decision_at_ns")?,
        )
    }
}

code_enum! {
    /// The three clock domains a timestamp can belong to.
    pub enum Clock {
        /// When the market event happened.
        Event => "EVENT",
        /// When the engine could have known it.
        Knowledge => "KNOWLEDGE",
        /// Engine processing order.
        Engine => "ENGINE",
    }
}

/// Causal ordering key.
///
/// Sorting is `engine_delivery_seq -> priority_class -> source_seq -> stable_id`.
/// Timestamps are metadata and are deliberately **not** part of the order:
/// lexicographic timestamp sorting can invert causality when delivery is delayed.
/// Same event tape + same ABI + same seed must produce the same intent order.
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct OrderingKey {
    /// Canonical engine delivery sequence — the primary causal order.
    pub engine_delivery_seq: u64,
    /// Tie-break 1: scheduling priority class.
    pub priority_class: u8,
    /// Tie-break 2: per-source sequence.
    pub source_seq: u64,
    /// Tie-break 3: stable identifier, final determinism guarantee.
    pub stable_id: String,
}

impl Ord for OrderingKey {
    fn cmp(&self, other: &Self) -> Ordering {
        self.engine_delivery_seq
            .cmp(&other.engine_delivery_seq)
            .then_with(|| self.priority_class.cmp(&other.priority_class))
            .then_with(|| self.source_seq.cmp(&other.source_seq))
            .then_with(|| self.stable_id.cmp(&other.stable_id))
    }
}

impl PartialOrd for OrderingKey {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

code_enum! {
    /// Which capability a deadline guards.
    pub enum DeadlineClass {
        /// Universe-wide discovery pass.
        Discovery => "DISCOVERY",
        /// Candidate evaluation.
        Candidate => "CANDIDATE",
        /// Entry evaluation.
        Entry => "ENTRY",
        /// Position-management protection (stops, kill, VI). Must never abstain.
        PmProtection => "PM_PROTECTION",
        /// Broker reconciliation.
        Reconciliation => "RECONCILIATION",
    }
}

code_enum! {
    /// What happens when a deadline is missed.
    pub enum MissPolicy {
        /// Drop this pass.
        Skip => "SKIP",
        /// Retry on the next cycle.
        Defer => "DEFER",
        /// Serve the previous value marked STALE.
        Stale => "STALE",
        /// Produce no judgement.
        Abstain => "ABSTAIN",
        /// Produce no entry, keep managing what is open.
        AbstainEntry => "ABSTAIN_ENTRY",
        /// Fall back to the protective action.
        FallbackProtection => "FALLBACK_PROTECTION",
        /// Block new risk and escalate to a human.
        NewRiskBlockEscalate => "NEW_RISK_BLOCK_ESCALATE",
    }
}

/// A capability deadline and what to do when it is missed.
///
/// Fields stay public (S8 A §2 declares them so), but serde routes through
/// [`Deadline::new`]: a stored or transmitted deadline cannot carry a policy its
/// class does not allow. An in-process struct literal still can — call
/// [`Deadline::policy_allowed`] if you build one by hand.
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "DeadlineWire")]
pub struct Deadline {
    /// Budget in milliseconds.
    pub deadline_ms: u32,
    /// Capability class the budget belongs to.
    pub class: DeadlineClass,
    /// Action on miss.
    pub miss_policy: MissPolicy,
}

/// Untrusted on-the-wire shape of [`Deadline`]; only reachable through `TryFrom`.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct DeadlineWire {
    deadline_ms: u32,
    class: DeadlineClass,
    miss_policy: MissPolicy,
}

impl TryFrom<DeadlineWire> for Deadline {
    type Error = DomainError;

    fn try_from(wire: DeadlineWire) -> Result<Self, Self::Error> {
        Deadline::new(wire.deadline_ms, wire.class, wire.miss_policy)
    }
}

impl Deadline {
    /// Builds a deadline, enforcing the capability policy matrix of
    /// `STRATEGY.md` §3-5.
    ///
    /// The matrix is a whitelist, not a blacklist: a class may only use the
    /// miss behaviour declared for it. In particular protecting an open position
    /// may be late or degraded but never absent, so `PM_PROTECTION` accepts
    /// `FALLBACK_PROTECTION` alone.
    ///
    /// | class | allowed miss policy |
    /// |---|---|
    /// | `DISCOVERY` | `SKIP`, `DEFER` |
    /// | `CANDIDATE` | `STALE`, `ABSTAIN` |
    /// | `ENTRY` | `ABSTAIN_ENTRY` |
    /// | `PM_PROTECTION` | `FALLBACK_PROTECTION` |
    /// | `RECONCILIATION` | `NEW_RISK_BLOCK_ESCALATE` |
    pub fn new(
        deadline_ms: u32,
        class: DeadlineClass,
        miss_policy: MissPolicy,
    ) -> Result<Deadline, DomainError> {
        if !Self::policy_allowed(class, miss_policy) {
            return Err(DomainError::DeadlinePolicyViolation);
        }
        Ok(Deadline {
            deadline_ms,
            class,
            miss_policy,
        })
    }

    /// Whether `miss_policy` is declared for `class`.
    pub const fn policy_allowed(class: DeadlineClass, miss_policy: MissPolicy) -> bool {
        matches!(
            (class, miss_policy),
            (DeadlineClass::Discovery, MissPolicy::Skip)
                | (DeadlineClass::Discovery, MissPolicy::Defer)
                | (DeadlineClass::Candidate, MissPolicy::Stale)
                | (DeadlineClass::Candidate, MissPolicy::Abstain)
                | (DeadlineClass::Entry, MissPolicy::AbstainEntry)
                | (DeadlineClass::PmProtection, MissPolicy::FallbackProtection)
                | (
                    DeadlineClass::Reconciliation,
                    MissPolicy::NewRiskBlockEscalate
                )
        )
    }
}
