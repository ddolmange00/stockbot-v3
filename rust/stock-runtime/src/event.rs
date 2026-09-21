//! The runtime event envelope (`plan/impl/IMP-40-LIFECYCLE.md` §2).
//!
//! One envelope carries every event the engine schedules, whatever produced it.
//! §2 fixes six fields — `event_id`, `kind`, `ordering`, `pit`,
//! `source_revision`, `payload` — and one rule that shapes the whole crate:
//!
//! > event 처리 후 side effect 를 직접 실행하지 않고 intent 를 낸다.
//!
//! This crate keeps that rule true by construction rather than by review: there
//! is no I/O, no clock and no broker client anywhere in `stock-runtime`, so the
//! only thing a handler *can* return is a value.
//!
//! # Why the payload is generic
//!
//! §2 writes the payload as an `EventPayload` enum over seven domain types.
//! Importing those types here would put `stock-runtime` *above*
//! `stock-position` and `stock-execution` in the dependency order, and the
//! scheduler would then have to be recompiled every time a position field
//! moves. Instead the envelope is generic over `P` and carries the seven-way
//! discriminant as [`EventPayloadKind`]. The owner of `P` — the executable that
//! composes these types in a later slice — picks the concrete payload enum; the
//! scheduler only ever needs the discriminant, because that is all the priority
//! table reads.
//!
//! # Ordering
//!
//! Determinism comes from [`SequenceKey`] = `(OrderingKey, EventId)`, a total
//! order (`aibrain/intake/IN-0021.md`: "같은 priority 내부 ordering 은
//! OrderingKey 로만 결정하고 OS thread wake-up 순서에 맡기지 않는다").
//! [`stock_domain::time::OrderingKey`] is already a total order on
//! `engine_delivery_seq → priority_class → source_seq → stable_id`; the event id
//! is appended as the final tie-break so that two producers that somehow emit
//! the same ordering key still sort in one fixed way instead of by insertion
//! order. Timestamps are metadata and take no part in the order.

use stock_domain::time::{OrderingKey, Pit4};

use crate::error::RuntimeError;
use crate::queue::PriorityClass;

/// Identity of one engine event.
///
/// A blank id is refused: the id is the last tie-break of [`SequenceKey`], so an
/// empty one would make two distinct events collide and the drain order would
/// depend on which arrived first.
#[derive(
    Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(try_from = "String")]
pub struct EventId(String);

impl EventId {
    /// Rejects empty/blank ids.
    pub fn new(id: impl Into<String>) -> Result<EventId, RuntimeError> {
        let id = id.into();
        if id.trim().is_empty() {
            return Err(RuntimeError::invalid("EngineEvent.event_id", "blank"));
        }
        Ok(EventId(id))
    }

    /// The validated id.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for EventId {
    type Error = RuntimeError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        EventId::new(value)
    }
}

impl core::fmt::Display for EventId {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Revision of the thing this event was derived from — the scenario revision,
/// the capital-account revision, the market-snapshot revision.
///
/// `IMP-40` §2 names the field `source_revision: RevisionId`. `stock-domain`
/// has no `RevisionId` type; every revision it models
/// (`CapitalAccount::revision`, `expected_position_revision`) is a plain
/// monotonic `u64`, so this newtype wraps that rather than inventing a second
/// spelling of revision for the runtime.
///
/// `0` is accepted: it is the legitimate revision of a freshly created entity,
/// not a missing value.
#[derive(
    Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub struct SourceRevision(u64);

impl SourceRevision {
    /// Wraps a revision counter.
    pub const fn new(revision: u64) -> SourceRevision {
        SourceRevision(revision)
    }

    /// The revision counter.
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// The seven payload arms of `IMP-40` §2 `EventPayload`, as a discriminant.
///
/// # Payload kind → priority class
///
/// `IN-0021` fixes the six classes (`P0 SAFETY > P1 EXECUTION > P2 POSITION >
/// P3 MARKET_DELTA > P4 FULL_SCAN > P5 RESEARCH`) but does not say which of the
/// seven payload kinds lands in which class. `IMP-40` §3 names three of them
/// directly — market updates are the P3 hot-market traffic, scan output is P4,
/// research is P5 and out of process. The remaining four are assigned here,
/// with the reason each one is what it is:
///
/// | payload kind | class | why |
/// |---|---|---|
/// | [`Market`](EventPayloadKind::Market) | P3 hot-market | `IMP-40` §3 "P3 market update". |
/// | [`Candidate`](EventPayloadKind::Candidate) | P4 scan | candidate output *is* the full-scan product (`IMP-40` §4 `on_candidate_ready`); `OPS-15` lists scanner work as the coalesce/defer tier. |
/// | [`Scenario`](EventPayloadKind::Scenario) | P2 position | a scenario revision is the authority an open position and its entry are evaluated against (`IMP-40` §5), so it must not queue behind scan work. |
/// | [`Human`](EventPayloadKind::Human) | P0 safety | `OPS-17` (IN-0093) break-glass: kill activate, new-risk pause, controlled shutdown and reconcile requests all arrive as `HumanCommand`. The whole class is put at P0 rather than split, because a command that turns out to be routine costs nothing (human traffic is a handful of events) while one that is a kill must never wait behind a fill. |
/// | [`Execution`](EventPayloadKind::Execution) | P1 execution | `IMP-40` §3 "P1 execution". |
/// | [`Capability`](EventPayloadKind::Capability) | P0 safety | a capability event is a degradation report — provider outage, broker auth failure, clock health, stale data. `IMP-40` §17 makes stale data stop new entries and `IN-0042` makes CRITICAL stop new risk; both are decided from this event, so it ranks with safety rather than behind execution. |
/// | [`Timer`](EventPayloadKind::Timer) | P2 position | timers drive the management tick and the §17 stale escalation ladder, i.e. protecting what is already open. |
///
/// Nothing maps to P5: research is a separate process (`IMP-40` §3), so no
/// research payload crosses this envelope at all.
#[derive(
    Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum EventPayloadKind {
    /// Market data update — quote, trade, bar, book state.
    #[serde(rename = "MARKET")]
    Market,
    /// Candidate produced by discovery/scan.
    #[serde(rename = "CANDIDATE")]
    Candidate,
    /// Scenario created, revised or invalidated.
    #[serde(rename = "SCENARIO")]
    Scenario,
    /// Operator command (`HumanCommand`).
    #[serde(rename = "HUMAN")]
    Human,
    /// Broker/execution report — ack, partial, fill, cancel, reject.
    #[serde(rename = "EXECUTION")]
    Execution,
    /// Capability degradation or recovery.
    #[serde(rename = "CAPABILITY")]
    Capability,
    /// Scheduled tick or deadline expiry.
    #[serde(rename = "TIMER")]
    Timer,
}

/// `IMP-40` §2 names the envelope field `kind: EngineEventKind` next to a
/// seven-arm `EventPayload`. With the payload opaque here (see the module
/// docs), the envelope tag *is* the payload discriminant, so the two names
/// denote one type and no second vocabulary is invented.
pub type EngineEventKind = EventPayloadKind;

impl EventPayloadKind {
    /// Every variant, in declaration order.
    pub const ALL: [EventPayloadKind; 7] = [
        EventPayloadKind::Market,
        EventPayloadKind::Candidate,
        EventPayloadKind::Scenario,
        EventPayloadKind::Human,
        EventPayloadKind::Execution,
        EventPayloadKind::Capability,
        EventPayloadKind::Timer,
    ];

    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            EventPayloadKind::Market => "MARKET",
            EventPayloadKind::Candidate => "CANDIDATE",
            EventPayloadKind::Scenario => "SCENARIO",
            EventPayloadKind::Human => "HUMAN",
            EventPayloadKind::Execution => "EXECUTION",
            EventPayloadKind::Capability => "CAPABILITY",
            EventPayloadKind::Timer => "TIMER",
        }
    }

    /// Parses a contract string. Unknown input is an error, never a default.
    pub fn from_code(code: &str) -> Result<EventPayloadKind, RuntimeError> {
        EventPayloadKind::ALL
            .into_iter()
            .find(|kind| kind.code() == code)
            .ok_or_else(|| RuntimeError::UnknownCode(code.to_string()))
    }

    /// The scheduling class this payload kind belongs to — the table in the
    /// type documentation, as code.
    pub const fn priority_class(self) -> PriorityClass {
        match self {
            EventPayloadKind::Human | EventPayloadKind::Capability => PriorityClass::Safety,
            EventPayloadKind::Execution => PriorityClass::Execution,
            EventPayloadKind::Scenario | EventPayloadKind::Timer => PriorityClass::Position,
            EventPayloadKind::Market => PriorityClass::HotMarket,
            EventPayloadKind::Candidate => PriorityClass::Scan,
        }
    }
}

impl core::fmt::Display for EventPayloadKind {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.code())
    }
}

/// The total order every queue and the scheduler sort by.
///
/// It is a separate type rather than an `Ord` impl on [`EngineEvent`] on
/// purpose: an `Ord`/`Eq` on the envelope would have to ignore the payload
/// (which is not `Ord`), and an equality that ignores the payload would make
/// `assert_eq!` on two events with different payloads pass.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SequenceKey {
    /// Causal order (`stock_domain::time::OrderingKey`).
    pub ordering: OrderingKey,
    /// Final tie-break.
    pub event_id: EventId,
}

/// The runtime event envelope of `IMP-40` §2.
///
/// Fields are private and reachable only through [`EngineEvent::new`], so an
/// envelope cannot exist with a blank id or with an ordering key whose
/// `priority_class` disagrees with its payload kind.
///
/// There is deliberately no serde here: this envelope is in-process only.
/// Anything that crosses a process boundary uses the validated transport shapes
/// in `stock_domain::ipc_domain`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EngineEvent<P> {
    event_id: EventId,
    kind: EventPayloadKind,
    ordering: OrderingKey,
    pit: Pit4,
    source_revision: SourceRevision,
    payload: P,
}

impl<P> EngineEvent<P> {
    /// Builds an envelope.
    ///
    /// Enforces the one cross-field invariant the envelope owns: the ordering
    /// key's `priority_class` must equal the class `kind` resolves to. Without
    /// it a `HUMAN` event could carry a P4 ordering key and sort behind the scan
    /// backlog it was sent to interrupt.
    pub fn new(
        event_id: EventId,
        kind: EventPayloadKind,
        ordering: OrderingKey,
        pit: Pit4,
        source_revision: SourceRevision,
        payload: P,
    ) -> Result<EngineEvent<P>, RuntimeError> {
        let expected = kind.priority_class().as_u8();
        if ordering.priority_class != expected {
            return Err(RuntimeError::PriorityClassMismatch {
                kind: kind.code(),
                expected,
                found: ordering.priority_class,
            });
        }
        Ok(EngineEvent {
            event_id,
            kind,
            ordering,
            pit,
            source_revision,
            payload,
        })
    }

    /// Identity of this event.
    pub fn event_id(&self) -> &EventId {
        &self.event_id
    }

    /// Which of the seven payload arms this envelope carries.
    pub const fn kind(&self) -> EventPayloadKind {
        self.kind
    }

    /// Causal ordering key.
    pub fn ordering(&self) -> &OrderingKey {
        &self.ordering
    }

    /// The four PIT clocks of the datum this event was derived from.
    pub const fn pit(&self) -> &Pit4 {
        &self.pit
    }

    /// Revision of the source entity.
    pub const fn source_revision(&self) -> SourceRevision {
        self.source_revision
    }

    /// The opaque payload.
    pub const fn payload(&self) -> &P {
        &self.payload
    }

    /// Consumes the envelope and yields the payload.
    pub fn into_payload(self) -> P {
        self.payload
    }

    /// The scheduling class, derived from the payload kind.
    pub const fn priority_class(&self) -> PriorityClass {
        self.kind.priority_class()
    }

    /// The total-order key this event sorts by.
    pub fn sequence_key(&self) -> SequenceKey {
        SequenceKey {
            ordering: self.ordering.clone(),
            event_id: self.event_id.clone(),
        }
    }
}
