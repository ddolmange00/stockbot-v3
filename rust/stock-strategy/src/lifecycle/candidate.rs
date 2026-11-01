//! Candidate registry (`plan/impl/IMP-30-STRATEGY.md` §8, `IMP-40` §1).
//!
//! # Identity and epochs
//!
//! A candidate is instrument, `strategy@version`, structural scope, horizon
//! and discovery epoch ([`CandidateId`]). The first four are the candidate's
//! *identity*; the epoch counts discoveries of one identity:
//!
//! * [`CandidateRegistry::discover`] refuses (`ALREADY_OPEN`) while the
//!   identity has an open candidate — the same setup seen again on a later bar
//!   is the candidate already being watched, not a second one;
//! * once every candidate of the identity is `CLOSED`, the next discovery is a
//!   **new** candidate with epoch = highest epoch used + 1 ([`FIRST_EPOCH`] for
//!   an identity never seen). A `CLOSED` record is never mutated again, so a
//!   closed candidate cannot be revived (`STRATEGY.md` §3-5, `IMP-30` §7);
//! * a signal knowable no later than the identity's last close
//!   (`signal.at.decision_at_ns ≤ last close`) is the old hit delivered again,
//!   not a new cycle, and is refused (`SIGNAL_PREDATES_CLOSE`).
//!
//! # Lifecycle
//!
//! `DISCOVERED → OBSERVING → SCENARIO_READY`, one step at a time, and `CLOSED`
//! from any live state — exactly `CandidateState::transition`, which every
//! move goes through. Two moves carry data and have their own methods:
//! `SCENARIO_READY` needs a scenario ([`CandidateRegistry::attach_scenario`])
//! and `CLOSED` needs a reason ([`CandidateRegistry::close`]). A scenario is
//! refused at or after its own expiry (`ALREADY_EXPIRED`), and two open
//! candidates never share a scenario id (`DUPLICATE_SCENARIO_ID`).
//!
//! A record carries the instants it moved at (observing, ready), the Entry FSM
//! state from `SCENARIO_READY` on (starting at `WATCH`), and three pieces of
//! host bookkeeping the kernel stores without interpreting: the instant of the
//! last entry step, the host's last decision ([`DecisionMark`]: its instant
//! and the digest of what it read) and the last why_not code the host wrote.
//! They live on the record because restart continuity is the registry's wire
//! snapshot and nothing else ([`CandidateRegistry::records`] /
//! [`CandidateRegistry::restore`]). The candidate state and the entry state
//! stay two fields (`STRATEGY.md` §3-5 "한 필드에 섞지 않는다").
//!
//! # Entry moves after the trigger
//!
//! The scan moves `WATCH` and `ARMED` only — the entry machine's decision, recorded by
//! [`CandidateRegistry::apply_entry_move`]. From
//! `TRIGGERED` on the entry belongs to capital and execution, which move it
//! with four methods — each a domain edge through `EntryState::transition`:
//!
//! | method | move | caller |
//! |---|---|---|
//! | [`CandidateRegistry::mark_ordered`] | `TRIGGERED → ORDER_PENDING` | capital, once the entry is granted and its order intent persisted |
//! | [`CandidateRegistry::release_trigger`] | `TRIGGERED → WATCH` | capital, after a refusal |
//! | [`CandidateRegistry::mark_active`] | `ORDER_PENDING → ACTIVE` | execution, on the first fill |
//! | [`CandidateRegistry::release_order`] | `ORDER_PENDING → WATCH` | execution, when the order ended with no fill |
//!
//! Each starts from exactly one entry state (`ENTRY_STATE_MISMATCH` from any
//! other). `ORDER_PENDING` and `ACTIVE` records carry the order intent they
//! were ordered under ([`OrderMark`]), and no other record does. One intent
//! belongs to one candidate: the registry indexes the intents its records
//! hold, closed records included (`DUPLICATE_INTENT`); an intent a release
//! took off its record leaves the index with it. Both releases end at `WATCH`
//! without an intent and store their reason as the why_not marker. A released
//! trigger is never retried on the data that fired it: `WATCH` has to arm and
//! trigger again, one step per evaluation, and the release instant is the
//! floor of that evaluation. The domain's `ACTIVE → WATCH` edge has no method
//! here.
//!
//! A candidate closed while its order is working keeps its intent, and a fill
//! that arrives afterwards is not recorded on it (`CANDIDATE_CLOSED`): the
//! lot is managed by its order intent and its `PositionPin`, never by the
//! candidate record.
//!
//! # The why_not marker
//!
//! The marker is the last why_not code the host wrote, so a host that writes
//! a no-trade row only on a new code writes one per change. A trigger
//! (`ARMED → TRIGGERED`) and an order clear it: from there the entry is
//! capital's and execution's, and their first refusal is a new row even when
//! it repeats the code of an earlier cycle (a re-trigger refused `CAPITAL_DENY`
//! twice leaves two rows). An arm does not clear it: the host plans a wait
//! row against the marker before an arm-then-wait evaluation is applied.
//!
//! # Revision
//!
//! `revision` counts lifecycle mutations — a candidate move, an entry step
//! that changes the entry state, an entry move, the close. Bookkeeping (the
//! step instant, the decision mark, the why_not marker) does not count, and
//! neither does a replayed [`CandidateRegistry::mark_ordered`]. The entry
//! table is one step at a time with resets only to `WATCH`, so an entry state
//! implies a least number of moves — `ARMED` 1, `TRIGGERED` 2, `ORDER_PENDING`
//! 3, `ACTIVE` 4 — and a restored revision below it is refused.
//!
//! # Instants
//!
//! Every mutation takes the instant it happens at, and none may precede the
//! record's floor ([`CandidateRecord::floor_ns`], `INSTANT_REGRESSION`): the
//! latest of creation, observation, readiness, the last entry step and the
//! last decision. Equal instants are allowed, which is how two steps of one
//! evaluation instant are recorded. A scenario therefore never decides an
//! instant before it existed.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use stock_domain::candidate::{CandidateId, CandidateState, CandidateTerminalReason};
use stock_domain::discovery::DiscoveryAxis;
use stock_domain::entry::EntryState;
use stock_domain::instrument::InstrumentId;
use stock_domain::scenario::{Horizon, ScenarioEnvelope};
use stock_domain::time::Pit4;

use super::LifecycleError;
use crate::ir::RawIdentity;

/// Discovery epoch of an identity's first candidate.
pub const FIRST_EPOCH: u32 = 1;

/// One discovery hit: the instrument, the structural scope it was found in,
/// the horizon, and the instant it became knowable.
///
/// Built only through [`DiscoverySignal::new`]. What produces a signal (the
/// discovery predicate) is outside this kernel; the signal is its output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiscoverySignal {
    instrument_id: InstrumentId,
    structural_scope: String,
    horizon: Horizon,
    at: Pit4,
}

impl DiscoverySignal {
    /// Validates the one field `InstrumentId` and `Pit4` do not already
    /// validate. `structural_scope` becomes a part of a [`CandidateId`], so it
    /// takes that part's rule — non-blank, neither `:` nor `@`. The rule is
    /// `stock-domain`'s (`candidate.rs` part check), restated here so a bad
    /// signal is refused when it is built; [`CandidateRegistry::discover`]
    /// still goes through `CandidateId::new`, so the two cannot disagree in
    /// effect.
    pub fn new(
        instrument_id: InstrumentId,
        structural_scope: impl Into<String>,
        horizon: Horizon,
        at: Pit4,
    ) -> Result<DiscoverySignal, LifecycleError> {
        let structural_scope = structural_scope.into();
        if structural_scope.trim().is_empty() {
            return Err(LifecycleError::InvalidSignal {
                field: "structural_scope",
                reason: "must not be blank",
            });
        }
        if structural_scope.contains(':') || structural_scope.contains('@') {
            return Err(LifecycleError::InvalidSignal {
                field: "structural_scope",
                reason: "must contain neither ':' nor '@', the CandidateId separators",
            });
        }
        Ok(DiscoverySignal {
            instrument_id,
            structural_scope,
            horizon,
            at,
        })
    }

    /// The instrument the hit is about.
    pub fn instrument_id(&self) -> &InstrumentId {
        &self.instrument_id
    }

    /// The structural scope the hit was found in.
    pub fn structural_scope(&self) -> &str {
        &self.structural_scope
    }

    /// The intended horizon.
    pub const fn horizon(&self) -> Horizon {
        self.horizon
    }

    /// The four PIT clocks of the hit; `decision_at_ns` is the creation instant.
    pub const fn at(&self) -> Pit4 {
        self.at
    }
}

/// The scenario revision a candidate carries (`IMP-30` §8 `scenario_ref`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ScenarioRef {
    /// Logical opportunity id.
    pub scenario_id: String,
    /// Immutable revision of the judgement.
    pub revision: u32,
}

/// One candidate move, as the registry recorded it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CandidateTransition {
    /// The candidate that moved.
    pub candidate_id: CandidateId,
    /// `None` for the discovery that created it.
    pub from: Option<CandidateState>,
    /// The state it is in now.
    pub to: CandidateState,
    /// The instant of the move.
    pub at_ns: i64,
    /// The record revision after the move.
    pub revision: u32,
}

/// Terminal reason and instant, on the wire.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CandidateTerminalWire {
    /// Why the candidate ended.
    pub reason: CandidateTerminalReason,
    /// When it ended.
    pub at_ns: i64,
}

/// The host's last decision on a candidate: its instant, and the host's
/// digest of what the decision read. The kernel orders the instants and never
/// reads the digest.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecisionMark {
    /// The decision instant.
    pub at_ns: i64,
    /// What the decision read, as the host spells it; non-blank.
    pub read: String,
}

/// The order intent an entry was ordered under, and the instant it was.
///
/// Carried from `ORDER_PENDING` on ([`CandidateRegistry::mark_ordered`]); the
/// id is capital's persisted intent id, stored without interpretation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrderMark {
    /// The persisted order intent; non-blank.
    pub intent_id: String,
    /// The instant of `TRIGGERED → ORDER_PENDING`.
    pub at_ns: i64,
}

/// One entry move after the trigger (module doc, "Entry moves after the
/// trigger"), as the registry recorded it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EntryMove {
    /// The candidate whose entry moved.
    pub candidate_id: CandidateId,
    /// The entry state before the move.
    pub from: EntryState,
    /// The entry state after it.
    pub to: EntryState,
    /// The instant of the move.
    pub at_ns: i64,
    /// The record revision after the move.
    pub revision: u32,
}

/// Untrusted snapshot shape of one [`CandidateRecord`].
///
/// Fields are public so a snapshot can be stored and read back as JSON; a
/// record exists only once [`CandidateRegistry::restore`] has validated it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CandidateRecordWire {
    pub id: CandidateId,
    pub state: CandidateState,
    pub discovery_axis: DiscoveryAxis,
    pub created: Pit4,
    pub revision: u32,
    pub observing_at_ns: Option<i64>,
    pub scenario: Option<ScenarioEnvelope>,
    pub ready_at_ns: Option<i64>,
    pub entry: Option<EntryState>,
    pub last_step_at_ns: Option<i64>,
    pub decision: Option<DecisionMark>,
    pub last_why_not: Option<String>,
    /// Present exactly at `ORDER_PENDING` and `ACTIVE`. Omitted from the JSON
    /// when absent, so a snapshot without an order reads and writes as it did
    /// before the field existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<OrderMark>,
    pub terminal: Option<CandidateTerminalWire>,
}

/// One candidate (`IMP-30` §8 `Candidate`).
///
/// Fields are private: a record comes from [`CandidateRegistry::discover`]
/// and changes only through the registry's methods, or is rebuilt by
/// [`CandidateRegistry::restore`], which validates it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CandidateRecord {
    id: CandidateId,
    state: CandidateState,
    discovery_axis: DiscoveryAxis,
    created: Pit4,
    revision: u32,
    observing_at_ns: Option<i64>,
    scenario: Option<ScenarioEnvelope>,
    ready_at_ns: Option<i64>,
    entry: Option<EntryState>,
    last_step_at_ns: Option<i64>,
    decision: Option<DecisionMark>,
    last_why_not: Option<String>,
    order: Option<OrderMark>,
    terminal: Option<(CandidateTerminalReason, i64)>,
}

impl CandidateRecord {
    /// The candidate identity.
    pub fn id(&self) -> &CandidateId {
        &self.id
    }

    /// Candidate lifecycle state.
    pub const fn state(&self) -> CandidateState {
        self.state
    }

    /// Whether the candidate is still live.
    pub const fn is_open(&self) -> bool {
        !self.state.is_terminal()
    }

    /// The discovery axis of the package that found it.
    pub const fn discovery_axis(&self) -> DiscoveryAxis {
        self.discovery_axis
    }

    /// The discovery signal's clocks.
    pub const fn created(&self) -> Pit4 {
        self.created
    }

    /// Count of lifecycle mutations (module doc, "Revision").
    pub const fn revision(&self) -> u32 {
        self.revision
    }

    /// The instant the candidate became `OBSERVING`.
    pub const fn observing_at_ns(&self) -> Option<i64> {
        self.observing_at_ns
    }

    /// The scenario, from `SCENARIO_READY` on.
    pub const fn scenario(&self) -> Option<&ScenarioEnvelope> {
        self.scenario.as_ref()
    }

    /// `(scenario_id, revision)` of the scenario, from `SCENARIO_READY` on.
    pub fn scenario_ref(&self) -> Option<ScenarioRef> {
        self.scenario.as_ref().map(|scenario| ScenarioRef {
            scenario_id: scenario.scenario_id().to_string(),
            revision: scenario.revision(),
        })
    }

    /// The instant the candidate became `SCENARIO_READY`.
    pub const fn ready_at_ns(&self) -> Option<i64> {
        self.ready_at_ns
    }

    /// Entry FSM state, from `SCENARIO_READY` on.
    pub const fn entry(&self) -> Option<EntryState> {
        self.entry
    }

    /// The instant of its last entry step.
    pub const fn last_step_at_ns(&self) -> Option<i64> {
        self.last_step_at_ns
    }

    /// The host's last decision on it.
    pub const fn decision(&self) -> Option<&DecisionMark> {
        self.decision.as_ref()
    }

    /// The last why_not code the host recorded for it.
    pub fn last_why_not(&self) -> Option<&str> {
        self.last_why_not.as_deref()
    }

    /// The order intent it was ordered under, at `ORDER_PENDING` and `ACTIVE`.
    pub const fn order(&self) -> Option<&OrderMark> {
        self.order.as_ref()
    }

    /// Why and when it closed, on a `CLOSED` record.
    pub const fn terminal(&self) -> Option<(CandidateTerminalReason, i64)> {
        self.terminal
    }

    /// The earliest instant a later move may carry: the latest of creation,
    /// observation, readiness, the last entry step and the last decision.
    pub fn floor_ns(&self) -> i64 {
        [
            self.observing_at_ns,
            self.ready_at_ns,
            self.last_step_at_ns,
            self.decision.as_ref().map(|mark| mark.at_ns),
        ]
        .into_iter()
        .flatten()
        .fold(self.created.decision_at_ns(), i64::max)
    }

    fn check_instant(&self, at_ns: i64, floor_ns: i64) -> Result<(), LifecycleError> {
        if at_ns < floor_ns {
            return Err(LifecycleError::InstantRegression {
                candidate_id: self.id.as_str().to_string(),
                at_ns,
                floor_ns,
            });
        }
        Ok(())
    }

    fn next_revision(&self) -> Result<u32, LifecycleError> {
        self.revision
            .checked_add(1)
            .ok_or_else(|| LifecycleError::RevisionExhausted {
                candidate_id: self.id.as_str().to_string(),
            })
    }

    /// Checks one entry move after the trigger without making it: the entry is
    /// at `from`, `at_ns` is not before the floor, and the domain has the edge.
    /// Returns the revision the move will carry.
    fn check_entry_move(
        &self,
        from: EntryState,
        to: EntryState,
        at_ns: i64,
    ) -> Result<u32, LifecycleError> {
        let current = self.entry.ok_or_else(|| LifecycleError::NoEntry {
            candidate_id: self.id.as_str().to_string(),
        })?;
        if current != from {
            return Err(LifecycleError::EntryStateMismatch {
                candidate_id: self.id.as_str().to_string(),
                current,
                move_from: from,
            });
        }
        self.check_instant(at_ns, self.floor_ns())?;
        from.transition(to)
            .map_err(|_| LifecycleError::IllegalEntryTransition { from, to })?;
        self.next_revision()
    }

    /// Makes an entry move [`CandidateRecord::check_entry_move`] accepted.
    fn make_entry_move(
        &mut self,
        from: EntryState,
        to: EntryState,
        at_ns: i64,
        revision: u32,
    ) -> EntryMove {
        self.entry = Some(to);
        self.revision = revision;
        self.last_step_at_ns = Some(at_ns);
        EntryMove {
            candidate_id: self.id.clone(),
            from,
            to,
            at_ns,
            revision,
        }
    }

    /// Refuses a blank release reason; it becomes the why_not marker.
    fn check_reason(&self, reason: &str) -> Result<(), LifecycleError> {
        if self.entry.is_none() {
            return Err(LifecycleError::NoEntry {
                candidate_id: self.id.as_str().to_string(),
            });
        }
        if reason.trim().is_empty() {
            return Err(LifecycleError::BlankWhyNot {
                candidate_id: self.id.as_str().to_string(),
            });
        }
        Ok(())
    }

    /// The record's wire form: what [`CandidateRegistry::records`] snapshots of it, one record
    /// at a time (a reader that compares a few records with their committed rows).
    pub fn to_wire(&self) -> CandidateRecordWire {
        CandidateRecordWire {
            id: self.id.clone(),
            state: self.state,
            discovery_axis: self.discovery_axis,
            created: self.created,
            revision: self.revision,
            observing_at_ns: self.observing_at_ns,
            scenario: self.scenario.clone(),
            ready_at_ns: self.ready_at_ns,
            entry: self.entry,
            last_step_at_ns: self.last_step_at_ns,
            decision: self.decision.clone(),
            last_why_not: self.last_why_not.clone(),
            order: self.order.clone(),
            terminal: self
                .terminal
                .map(|(reason, at_ns)| CandidateTerminalWire { reason, at_ns }),
        }
    }

    /// The validating constructor behind [`CandidateRegistry::restore`]: a
    /// record the registry's own methods could not have produced is
    /// `INVALID_RECORD`, with the rule it breaks.
    fn from_wire(wire: CandidateRecordWire) -> Result<CandidateRecord, LifecycleError> {
        let CandidateRecordWire {
            id,
            state,
            discovery_axis,
            created,
            revision,
            observing_at_ns,
            scenario,
            ready_at_ns,
            entry,
            last_step_at_ns,
            decision,
            last_why_not,
            order,
            terminal,
        } = wire;
        let invalid = |reason: &'static str| LifecycleError::InvalidRecord {
            candidate_id: id.as_str().to_string(),
            reason,
        };
        if id.discovery_epoch() < FIRST_EPOCH {
            return Err(invalid("discovery epochs start at FIRST_EPOCH"));
        }

        // What each state carries.
        let carried = match state {
            CandidateState::Discovered => {
                observing_at_ns.is_none()
                    && scenario.is_none()
                    && entry.is_none()
                    && terminal.is_none()
            }
            CandidateState::Observing => {
                observing_at_ns.is_some()
                    && scenario.is_none()
                    && entry.is_none()
                    && terminal.is_none()
            }
            CandidateState::ScenarioReady => scenario.is_some() && terminal.is_none(),
            CandidateState::Closed => terminal.is_some(),
        };
        if !carried {
            return Err(invalid(
                "the fields do not match the state (observing instant, scenario, terminal reason)",
            ));
        }
        if scenario.is_some() != ready_at_ns.is_some() || scenario.is_some() != entry.is_some() {
            return Err(invalid(
                "a scenario, its ready instant and an entry state come together",
            ));
        }
        if scenario.is_some() && observing_at_ns.is_none() {
            return Err(invalid("a scenario follows observation"));
        }
        if entry.is_none()
            && (last_step_at_ns.is_some() || decision.is_some() || last_why_not.is_some())
        {
            return Err(invalid(
                "entry steps, decisions and why_not markers exist only with an entry state",
            ));
        }
        if entry.is_some_and(|state| state != EntryState::Watch) && last_step_at_ns.is_none() {
            return Err(invalid("an entry that left WATCH was stepped"));
        }
        if last_why_not
            .as_deref()
            .is_some_and(|code| code.trim().is_empty())
        {
            return Err(invalid("a why_not code must not be blank"));
        }
        if decision
            .as_ref()
            .is_some_and(|mark| mark.read.trim().is_empty())
        {
            return Err(invalid("a decision read must not be blank"));
        }
        let ordered = matches!(entry, Some(EntryState::OrderPending | EntryState::Active));
        if ordered != order.is_some() {
            return Err(invalid(
                "an order intent is carried exactly at ORDER_PENDING and ACTIVE",
            ));
        }
        if order
            .as_ref()
            .is_some_and(|mark| mark.intent_id.trim().is_empty())
        {
            return Err(invalid("an order intent id must not be blank"));
        }

        let created_ns = created.decision_at_ns();
        if let Some(envelope) = &scenario {
            if envelope.candidate_id() != &id {
                return Err(invalid("the scenario names another candidate"));
            }
            if envelope.horizon() != id.horizon() {
                return Err(invalid("the scenario horizon differs from the candidate's"));
            }
            if envelope.coordinates().expiry_at_ns() <= created_ns {
                return Err(invalid(
                    "the scenario expires no later than the candidate was created",
                ));
            }
            // `attach_scenario` and `mark_ordered` refuse at or after the
            // expiry, so no record the registry wrote carries either there.
            let expiry_at_ns = envelope.coordinates().expiry_at_ns();
            if ready_at_ns.is_some_and(|at| at >= expiry_at_ns) {
                return Err(invalid("the scenario was attached at or after its expiry"));
            }
            if order
                .as_ref()
                .is_some_and(|mark| mark.at_ns >= expiry_at_ns)
            {
                return Err(invalid(
                    "the order was placed at or after the scenario's expiry",
                ));
            }
        }

        // Creation <= observation <= readiness <= {last step, last decision}
        // <= close.
        if observing_at_ns.is_some_and(|at| at < created_ns) {
            return Err(invalid("observation precedes the candidate's creation"));
        }
        let observed_floor = observing_at_ns.map_or(created_ns, |at| at.max(created_ns));
        if ready_at_ns.is_some_and(|at| at < observed_floor) {
            return Err(invalid("the scenario precedes the candidate's observation"));
        }
        let ready_floor = ready_at_ns.map_or(observed_floor, |at| at.max(observed_floor));
        if last_step_at_ns.is_some_and(|at| at < ready_floor) {
            return Err(invalid("an entry step precedes the candidate's scenario"));
        }
        if decision
            .as_ref()
            .is_some_and(|mark| mark.at_ns < ready_floor)
        {
            return Err(invalid("a decision precedes the candidate's scenario"));
        }
        // The order was an entry move, so the last step is at or after it.
        if let Some(mark) = &order {
            if mark.at_ns < ready_floor {
                return Err(invalid("the order precedes the candidate's scenario"));
            }
            if last_step_at_ns.is_some_and(|at| at < mark.at_ns) {
                return Err(invalid("the last entry step precedes the order"));
            }
        }
        let last_ns = [last_step_at_ns, decision.as_ref().map(|mark| mark.at_ns)]
            .into_iter()
            .flatten()
            .fold(ready_floor, i64::max);
        if terminal.is_some_and(|end| end.at_ns < last_ns) {
            return Err(invalid("the close precedes the candidate's last instant"));
        }

        // The revision counts at least the moves the fields show, and exactly
        // them before a scenario exists (nothing else can have happened).
        let implied = u32::from(observing_at_ns.is_some())
            + u32::from(scenario.is_some())
            + entry.map_or(0, least_entry_moves)
            + u32::from(terminal.is_some());
        let revision_fits = match state {
            CandidateState::Discovered | CandidateState::Observing => revision == implied,
            CandidateState::ScenarioReady | CandidateState::Closed => revision >= implied,
        };
        if !revision_fits {
            return Err(invalid(
                "the revision does not count the moves the record shows",
            ));
        }

        Ok(CandidateRecord {
            id,
            state,
            discovery_axis,
            created,
            revision,
            observing_at_ns,
            scenario,
            ready_at_ns,
            entry,
            last_step_at_ns,
            decision,
            last_why_not,
            order,
            terminal: terminal.map(|end| (end.reason, end.at_ns)),
        })
    }
}

/// The fewest entry moves that reach `state`: the table goes one step at a time
/// and resets only to `WATCH`.
const fn least_entry_moves(state: EntryState) -> u32 {
    match state {
        EntryState::Watch => 0,
        EntryState::Armed => 1,
        EntryState::Triggered => 2,
        EntryState::OrderPending => 3,
        EntryState::Active => 4,
    }
}

/// `instrument:strategy@version:scope:horizon` — a candidate id without its
/// epoch, the key epochs are counted under.
fn identity_key(id: &CandidateId) -> String {
    format!(
        "{}:{}@{}:{}:{}",
        id.instrument_id(),
        id.strategy_id(),
        id.strategy_version(),
        id.structural_scope(),
        id.horizon().code()
    )
}

/// Per identity: the highest epoch used, the open candidate, the last close.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct IdentitySlot {
    max_epoch: u32,
    open: Option<String>,
    last_closed_at_ns: Option<i64>,
}

/// The live record of a candidate, or why there is none to change.
fn open_record<'a>(
    records: &'a mut BTreeMap<String, CandidateRecord>,
    id: &CandidateId,
) -> Result<&'a mut CandidateRecord, LifecycleError> {
    let record = records
        .get_mut(id.as_str())
        .ok_or_else(|| LifecycleError::UnknownCandidate {
            candidate_id: id.as_str().to_string(),
        })?;
    if !record.is_open() {
        return Err(LifecycleError::CandidateClosed {
            candidate_id: id.as_str().to_string(),
        });
    }
    Ok(record)
}

/// Every candidate, keyed by the canonical id text (`IMP-30` §8).
///
/// The indexes are derived from the records and rebuilt by
/// [`CandidateRegistry::restore`]: identity → highest epoch, open candidate
/// and last close; instrument → open candidates; scenario id → the open
/// candidate holding it; order intent → the candidate, open or closed, holding
/// it. Iteration is id-text order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CandidateRegistry {
    records: BTreeMap<String, CandidateRecord>,
    identities: BTreeMap<String, IdentitySlot>,
    open_by_instrument: BTreeMap<String, BTreeSet<String>>,
    open_scenarios: BTreeMap<String, String>,
    intents: BTreeMap<String, String>,
}

impl CandidateRegistry {
    /// An empty registry.
    pub fn new() -> CandidateRegistry {
        CandidateRegistry::default()
    }

    /// Records a discovery as a `DISCOVERED` candidate of `identity`.
    ///
    /// `ALREADY_OPEN` while the identity has an open candidate;
    /// `SIGNAL_PREDATES_CLOSE` when the signal was knowable no later than the
    /// identity's last close; otherwise the epoch is the identity's highest + 1,
    /// or [`FIRST_EPOCH`].
    pub fn discover(
        &mut self,
        signal: &DiscoverySignal,
        identity: &RawIdentity,
        axis: DiscoveryAxis,
    ) -> Result<CandidateTransition, LifecycleError> {
        let build = |epoch: u32| {
            CandidateId::new(
                signal.instrument_id().as_str(),
                &identity.strategy_id,
                &identity.version,
                signal.structural_scope(),
                signal.horizon(),
                epoch,
            )
        };
        let first = build(FIRST_EPOCH)?;
        let key = identity_key(&first);
        let at_ns = signal.at().decision_at_ns();
        let id = match self.identities.get(&key) {
            None => first,
            Some(slot) => {
                if let Some(open) = &slot.open {
                    return Err(LifecycleError::AlreadyOpen {
                        candidate_id: open.clone(),
                    });
                }
                if let Some(closed_at_ns) = slot.last_closed_at_ns
                    && at_ns <= closed_at_ns
                {
                    return Err(LifecycleError::SignalPredatesClose {
                        identity: key,
                        signal_at_ns: at_ns,
                        closed_at_ns,
                    });
                }
                let epoch = slot.max_epoch.checked_add(1).ok_or_else(|| {
                    LifecycleError::EpochExhausted {
                        identity: key.clone(),
                    }
                })?;
                build(epoch)?
            }
        };
        let text = id.as_str().to_string();
        let slot = self.identities.entry(key).or_default();
        slot.max_epoch = slot.max_epoch.max(id.discovery_epoch());
        slot.open = Some(text.clone());
        self.open_by_instrument
            .entry(id.instrument_id().to_string())
            .or_default()
            .insert(text.clone());
        self.records.insert(
            text,
            CandidateRecord {
                id: id.clone(),
                state: CandidateState::Discovered,
                discovery_axis: axis,
                created: signal.at(),
                revision: 0,
                observing_at_ns: None,
                scenario: None,
                ready_at_ns: None,
                entry: None,
                last_step_at_ns: None,
                decision: None,
                last_why_not: None,
                order: None,
                terminal: None,
            },
        );
        Ok(CandidateTransition {
            candidate_id: id,
            from: None,
            to: CandidateState::Discovered,
            at_ns,
            revision: 0,
        })
    }

    /// One candidate move that carries no data — in practice
    /// `DISCOVERED → OBSERVING`, which records the observing instant.
    ///
    /// `SCENARIO_READY` and `CLOSED` are `TRANSITION_NEEDS_INPUT`: use
    /// [`CandidateRegistry::attach_scenario`] and [`CandidateRegistry::close`].
    pub fn advance(
        &mut self,
        id: &CandidateId,
        to: CandidateState,
        at_ns: i64,
    ) -> Result<CandidateTransition, LifecycleError> {
        let record = open_record(&mut self.records, id)?;
        let needs = match to {
            CandidateState::ScenarioReady => Some("a scenario (attach_scenario)"),
            CandidateState::Closed => Some("a terminal reason (close)"),
            CandidateState::Discovered | CandidateState::Observing => None,
        };
        if let Some(needs) = needs {
            return Err(LifecycleError::TransitionNeedsInput {
                candidate_id: id.as_str().to_string(),
                to,
                needs,
            });
        }
        record.check_instant(at_ns, record.floor_ns())?;
        let from = record.state;
        let next = from
            .transition(to)
            .map_err(|_| LifecycleError::IllegalTransition {
                candidate_id: id.as_str().to_string(),
                from,
                to,
            })?;
        let revision = record.next_revision()?;
        record.state = next;
        record.revision = revision;
        if next == CandidateState::Observing {
            record.observing_at_ns = Some(at_ns);
        }
        Ok(CandidateTransition {
            candidate_id: id.clone(),
            from: Some(from),
            to: next,
            at_ns,
            revision,
        })
    }

    /// `OBSERVING → SCENARIO_READY` with the candidate's scenario; the entry
    /// state starts at `WATCH` and the ready instant is `at_ns`.
    ///
    /// Refused: another candidate's or another horizon's envelope
    /// (`SCENARIO_MISMATCH`), an instant before the observation
    /// (`INSTANT_REGRESSION`), an instant at or after the scenario's expiry
    /// (`ALREADY_EXPIRED`), and a scenario id another open candidate holds
    /// (`DUPLICATE_SCENARIO_ID`).
    pub fn attach_scenario(
        &mut self,
        id: &CandidateId,
        scenario: ScenarioEnvelope,
        at_ns: i64,
    ) -> Result<CandidateTransition, LifecycleError> {
        let holder = self
            .open_scenarios
            .get(scenario.scenario_id())
            .filter(|holder| holder.as_str() != id.as_str())
            .cloned();
        let record = open_record(&mut self.records, id)?;
        let mismatch = |reason: &'static str| LifecycleError::ScenarioMismatch {
            candidate_id: id.as_str().to_string(),
            reason,
        };
        if scenario.candidate_id() != id {
            return Err(mismatch("the scenario names another candidate"));
        }
        if scenario.horizon() != id.horizon() {
            return Err(mismatch(
                "the scenario horizon differs from the candidate's",
            ));
        }
        if let Some(holder) = holder {
            return Err(LifecycleError::DuplicateScenarioId {
                scenario_id: scenario.scenario_id().to_string(),
                holder,
            });
        }
        record.check_instant(at_ns, record.floor_ns())?;
        let expiry_at_ns = scenario.coordinates().expiry_at_ns();
        if at_ns >= expiry_at_ns {
            return Err(LifecycleError::AlreadyExpired {
                candidate_id: id.as_str().to_string(),
                expiry_at_ns,
                at_ns,
            });
        }
        let from = record.state;
        let next = from
            .transition(CandidateState::ScenarioReady)
            .map_err(|_| LifecycleError::IllegalTransition {
                candidate_id: id.as_str().to_string(),
                from,
                to: CandidateState::ScenarioReady,
            })?;
        let revision = record.next_revision()?;
        let scenario_id = scenario.scenario_id().to_string();
        record.state = next;
        record.scenario = Some(scenario);
        record.ready_at_ns = Some(at_ns);
        record.entry = Some(EntryState::Watch);
        record.revision = revision;
        self.open_scenarios
            .insert(scenario_id, id.as_str().to_string());
        Ok(CandidateTransition {
            candidate_id: id.clone(),
            from: Some(from),
            to: next,
            at_ns,
            revision,
        })
    }

    /// Replaces the candidate's scenario with its next revision (TRADING-PIPELINE §7-3:
    /// appended, never an overwrite of the decision — the tape keeps the earlier one, and a
    /// draft or a lot pins the revision it was made on). The candidate stays
    /// `SCENARIO_READY`, its entry state and `ready_at_ns` unchanged.
    ///
    /// Refused: an entry in flight or done — only a `WATCH` or `ARMED` candidate is revised
    /// (`SCENARIO_REVISION_REFUSED`: a trigger, an order or an open lot was made on the
    /// current revision); another candidate's, scenario's or horizon's envelope, or a
    /// revision that is not the current one + 1 (`SCENARIO_MISMATCH`); an instant before
    /// the record's floor (`INSTANT_REGRESSION`); an instant at or after the new expiry
    /// (`ALREADY_EXPIRED`).
    pub fn revise_scenario(
        &mut self,
        id: &CandidateId,
        scenario: ScenarioEnvelope,
        at_ns: i64,
    ) -> Result<CandidateTransition, LifecycleError> {
        let record = open_record(&mut self.records, id)?;
        let refused = |reason: &'static str| LifecycleError::ScenarioRevisionRefused {
            candidate_id: id.as_str().to_string(),
            reason,
        };
        if record.state != CandidateState::ScenarioReady {
            return Err(refused("the candidate is not SCENARIO_READY"));
        }
        if !matches!(record.entry, Some(EntryState::Watch | EntryState::Armed)) {
            return Err(refused(
                "the entry is in flight or done: only WATCH or ARMED is revised",
            ));
        }
        let mismatch = |reason: &'static str| LifecycleError::ScenarioMismatch {
            candidate_id: id.as_str().to_string(),
            reason,
        };
        let Some(current) = record.scenario.as_ref() else {
            return Err(refused("the candidate holds no scenario"));
        };
        if scenario.candidate_id() != id {
            return Err(mismatch("the revision names another candidate"));
        }
        if scenario.horizon() != id.horizon() {
            return Err(mismatch(
                "the revision horizon differs from the candidate's",
            ));
        }
        if scenario.scenario_id() != current.scenario_id() {
            return Err(mismatch("the revision is another scenario's"));
        }
        if Some(scenario.revision()) != current.revision().checked_add(1) {
            return Err(mismatch("the revision is not the current one + 1"));
        }
        record.check_instant(at_ns, record.floor_ns())?;
        let expiry_at_ns = scenario.coordinates().expiry_at_ns();
        if at_ns >= expiry_at_ns {
            return Err(LifecycleError::AlreadyExpired {
                candidate_id: id.as_str().to_string(),
                expiry_at_ns,
                at_ns,
            });
        }
        let revision = record.next_revision()?;
        record.scenario = Some(scenario);
        record.revision = revision;
        Ok(CandidateTransition {
            candidate_id: id.clone(),
            from: Some(CandidateState::ScenarioReady),
            to: CandidateState::ScenarioReady,
            at_ns,
            revision,
        })
    }

    /// Records one entry move the scan decided — `from → to`, the same state
    /// when it waits — and its instant (the entry machine, `stock-judge`
    /// `entry.toml`).
    ///
    /// The scan moves `WATCH` and `ARMED` only (`NOT_STEPPABLE` from the later
    /// states, which capital's and execution's methods move); `from` must be the
    /// record's entry state, and a move goes through `EntryState::transition`
    /// again, so no decision can carry the record where the domain table does
    /// not go (`WATCH → TRIGGERED` crosses two states: refused). A wait that
    /// stays is bookkeeping (the instant only), a move is a revision; a move to
    /// `TRIGGERED` clears the why_not marker.
    pub fn apply_entry_move(
        &mut self,
        id: &CandidateId,
        from: EntryState,
        to: EntryState,
        at_ns: i64,
    ) -> Result<EntryState, LifecycleError> {
        let record = open_record(&mut self.records, id)?;
        let current = record.entry.ok_or_else(|| LifecycleError::NoEntry {
            candidate_id: id.as_str().to_string(),
        })?;
        if !matches!(from, EntryState::Watch | EntryState::Armed) {
            return Err(LifecycleError::NotSteppable(from));
        }
        if from != current {
            return Err(LifecycleError::EntryStateMismatch {
                candidate_id: id.as_str().to_string(),
                current,
                move_from: from,
            });
        }
        record.check_instant(at_ns, record.floor_ns())?;
        let revision = if to == current {
            record.revision
        } else {
            current
                .transition(to)
                .map_err(|_| LifecycleError::IllegalEntryTransition { from: current, to })?;
            record.next_revision()?
        };
        if to == EntryState::Triggered && current != to {
            record.last_why_not = None;
        }
        record.entry = Some(to);
        record.revision = revision;
        record.last_step_at_ns = Some(at_ns);
        Ok(to)
    }

    /// `TRIGGERED → ORDER_PENDING` under `intent_id` at `at_ns`: capital's
    /// call once it granted the entry and persisted the order intent.
    ///
    /// Refused: a blank id (`BLANK_INTENT`), an intent another candidate holds
    /// (`DUPLICATE_INTENT`), a record not at `TRIGGERED`
    /// (`ENTRY_STATE_MISMATCH`), an instant before the record's floor
    /// (`INSTANT_REGRESSION`), and an instant at or after the scenario's expiry
    /// (`ALREADY_EXPIRED`) — no order is placed on an expired scenario. The
    /// move clears the why_not marker (module doc).
    ///
    /// The one idempotent move, because the intent id is a stable key
    /// (`IMP-CODE-RULES` §7): on a record already `ORDER_PENDING` under the
    /// same intent it returns the move as recorded and changes nothing,
    /// whatever `at_ns` says. Under another intent it is `INTENT_CONFLICT`.
    pub fn mark_ordered(
        &mut self,
        id: &CandidateId,
        at_ns: i64,
        intent_id: &str,
    ) -> Result<EntryMove, LifecycleError> {
        let holder = self
            .intents
            .get(intent_id)
            .filter(|holder| holder.as_str() != id.as_str())
            .cloned();
        let record = open_record(&mut self.records, id)?;
        let Some(expiry_at_ns) = record
            .scenario
            .as_ref()
            .map(|scenario| scenario.coordinates().expiry_at_ns())
        else {
            return Err(LifecycleError::NoEntry {
                candidate_id: id.as_str().to_string(),
            });
        };
        if intent_id.trim().is_empty() {
            return Err(LifecycleError::BlankIntent {
                candidate_id: id.as_str().to_string(),
            });
        }
        if record.entry == Some(EntryState::OrderPending)
            && let Some(order) = &record.order
        {
            if order.intent_id != intent_id {
                return Err(LifecycleError::IntentConflict {
                    candidate_id: id.as_str().to_string(),
                    held: order.intent_id.clone(),
                    offered: intent_id.to_string(),
                });
            }
            return Ok(EntryMove {
                candidate_id: id.clone(),
                from: EntryState::Triggered,
                to: EntryState::OrderPending,
                at_ns: order.at_ns,
                revision: record.revision,
            });
        }
        if let Some(holder) = holder {
            return Err(LifecycleError::DuplicateIntent {
                intent_id: intent_id.to_string(),
                holder,
            });
        }
        let revision =
            record.check_entry_move(EntryState::Triggered, EntryState::OrderPending, at_ns)?;
        if at_ns >= expiry_at_ns {
            return Err(LifecycleError::AlreadyExpired {
                candidate_id: id.as_str().to_string(),
                expiry_at_ns,
                at_ns,
            });
        }
        record.order = Some(OrderMark {
            intent_id: intent_id.to_string(),
            at_ns,
        });
        record.last_why_not = None;
        let moved = record.make_entry_move(
            EntryState::Triggered,
            EntryState::OrderPending,
            at_ns,
            revision,
        );
        self.intents
            .insert(intent_id.to_string(), id.as_str().to_string());
        Ok(moved)
    }

    /// `TRIGGERED → WATCH` at `at_ns`: capital's call after it refused the
    /// entry. `reason` is stored as the why_not marker, as
    /// [`CandidateRegistry::note_why_not`] would store it; a caller that
    /// writes a no-trade row only on a new code reads
    /// [`CandidateRecord::last_why_not`] before the call.
    ///
    /// The trigger is not kept for a retry: the entry has to arm and trigger
    /// again on later data. Refused: a blank reason (`BLANK_WHY_NOT`), a
    /// record not at `TRIGGERED` (`ENTRY_STATE_MISMATCH`), an instant before
    /// the record's floor (`INSTANT_REGRESSION`).
    pub fn release_trigger(
        &mut self,
        id: &CandidateId,
        at_ns: i64,
        reason: &str,
    ) -> Result<EntryMove, LifecycleError> {
        let record = open_record(&mut self.records, id)?;
        record.check_reason(reason)?;
        let revision = record.check_entry_move(EntryState::Triggered, EntryState::Watch, at_ns)?;
        record.last_why_not = Some(reason.to_string());
        Ok(record.make_entry_move(EntryState::Triggered, EntryState::Watch, at_ns, revision))
    }

    /// `ORDER_PENDING → ACTIVE` at `at_ns`: execution's call on the entry
    /// order's first fill. The order intent stays on the record.
    ///
    /// Refused: a record not at `ORDER_PENDING` (`ENTRY_STATE_MISMATCH`, which
    /// is what a second call gets), a `CLOSED` record (`CANDIDATE_CLOSED` — the
    /// lot is managed by its intent and pin, module doc) and an instant before
    /// the record's floor (`INSTANT_REGRESSION`). The scenario's expiry does
    /// not apply: an order placed before it may fill after it.
    pub fn mark_active(
        &mut self,
        id: &CandidateId,
        at_ns: i64,
    ) -> Result<EntryMove, LifecycleError> {
        let record = open_record(&mut self.records, id)?;
        let revision =
            record.check_entry_move(EntryState::OrderPending, EntryState::Active, at_ns)?;
        Ok(record.make_entry_move(
            EntryState::OrderPending,
            EntryState::Active,
            at_ns,
            revision,
        ))
    }

    /// `ORDER_PENDING → WATCH` at `at_ns`: execution's call when the entry
    /// order ended with no fill (rejected, cancelled, expired). The order
    /// intent leaves the record and `reason` becomes the why_not marker, as
    /// in [`CandidateRegistry::release_trigger`].
    ///
    /// Refused: a blank reason (`BLANK_WHY_NOT`), a record not at
    /// `ORDER_PENDING` (`ENTRY_STATE_MISMATCH`), an instant before the
    /// record's floor (`INSTANT_REGRESSION`).
    pub fn release_order(
        &mut self,
        id: &CandidateId,
        at_ns: i64,
        reason: &str,
    ) -> Result<EntryMove, LifecycleError> {
        let record = open_record(&mut self.records, id)?;
        record.check_reason(reason)?;
        let revision =
            record.check_entry_move(EntryState::OrderPending, EntryState::Watch, at_ns)?;
        let released = record.order.take();
        record.last_why_not = Some(reason.to_string());
        let moved =
            record.make_entry_move(EntryState::OrderPending, EntryState::Watch, at_ns, revision);
        if let Some(mark) = released {
            self.intents.remove(&mark.intent_id);
        }
        Ok(moved)
    }

    /// Records the host's decision on the candidate at `at_ns` and the digest
    /// of what it read.
    ///
    /// Only a record with an entry state is decided on (`NO_ENTRY`); the read
    /// must name something (`BLANK_DECISION_READ`); one instant has one
    /// decision (`DECISION_CONFLICT` for another read at the recorded instant).
    pub fn note_decision(
        &mut self,
        id: &CandidateId,
        at_ns: i64,
        read: &str,
    ) -> Result<(), LifecycleError> {
        let record = open_record(&mut self.records, id)?;
        if record.entry.is_none() {
            return Err(LifecycleError::NoEntry {
                candidate_id: id.as_str().to_string(),
            });
        }
        if read.trim().is_empty() {
            return Err(LifecycleError::BlankDecisionRead {
                candidate_id: id.as_str().to_string(),
            });
        }
        record.check_instant(at_ns, record.floor_ns())?;
        if let Some(mark) = &record.decision
            && mark.at_ns == at_ns
            && mark.read != read
        {
            return Err(LifecycleError::DecisionConflict {
                candidate_id: id.as_str().to_string(),
                at_ns,
            });
        }
        record.decision = Some(DecisionMark {
            at_ns,
            read: read.to_string(),
        });
        Ok(())
    }

    /// Stores `code` as the record's last why_not and says whether it changed.
    ///
    /// The code is the host's and is not interpreted here; `false` means the
    /// record already carried it.
    pub fn note_why_not(&mut self, id: &CandidateId, code: &str) -> Result<bool, LifecycleError> {
        let record = open_record(&mut self.records, id)?;
        if record.entry.is_none() {
            return Err(LifecycleError::NoEntry {
                candidate_id: id.as_str().to_string(),
            });
        }
        if code.trim().is_empty() {
            return Err(LifecycleError::BlankWhyNot {
                candidate_id: id.as_str().to_string(),
            });
        }
        if record.last_why_not.as_deref() == Some(code) {
            return Ok(false);
        }
        record.last_why_not = Some(code.to_string());
        Ok(true)
    }

    /// Closes a live candidate for `why`. The record is immutable afterwards,
    /// and its identity remembers the close instant.
    pub fn close(
        &mut self,
        id: &CandidateId,
        why: CandidateTerminalReason,
        at_ns: i64,
    ) -> Result<CandidateTransition, LifecycleError> {
        let (transition, scenario_id) = {
            let record = open_record(&mut self.records, id)?;
            record.check_instant(at_ns, record.floor_ns())?;
            let from = record.state;
            let next = from.transition(CandidateState::Closed).map_err(|_| {
                LifecycleError::IllegalTransition {
                    candidate_id: id.as_str().to_string(),
                    from,
                    to: CandidateState::Closed,
                }
            })?;
            let revision = record.next_revision()?;
            record.state = next;
            record.terminal = Some((why, at_ns));
            record.revision = revision;
            (
                CandidateTransition {
                    candidate_id: id.clone(),
                    from: Some(from),
                    to: next,
                    at_ns,
                    revision,
                },
                record
                    .scenario
                    .as_ref()
                    .map(|scenario| scenario.scenario_id().to_string()),
            )
        };
        if let Some(slot) = self.identities.get_mut(&identity_key(id)) {
            slot.open = None;
            slot.last_closed_at_ns = Some(slot.last_closed_at_ns.map_or(at_ns, |at| at.max(at_ns)));
        }
        let instrument = id.instrument_id();
        if let Some(open) = self.open_by_instrument.get_mut(instrument) {
            open.remove(id.as_str());
            if open.is_empty() {
                self.open_by_instrument.remove(instrument);
            }
        }
        if let Some(scenario_id) = scenario_id {
            self.open_scenarios.remove(&scenario_id);
        }
        Ok(transition)
    }

    /// The record of `id`, open or closed.
    pub fn get(&self, id: &CandidateId) -> Option<&CandidateRecord> {
        self.records.get(id.as_str())
    }

    /// Every record, in id-text order.
    pub fn iter(&self) -> impl Iterator<Item = &CandidateRecord> {
        self.records.values()
    }

    /// The open candidates of one instrument, in id-text order.
    pub fn open_for_instrument(&self, instrument_id: &str) -> Vec<&CandidateRecord> {
        match self.open_by_instrument.get(instrument_id) {
            Some(ids) => ids.iter().filter_map(|id| self.records.get(id)).collect(),
            None => Vec::new(),
        }
    }

    /// How many records the registry holds.
    pub fn len(&self) -> usize {
        self.records.len()
    }

    /// Whether the registry holds no record.
    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// The snapshot: every record, in id-text order.
    pub fn records(&self) -> Vec<CandidateRecordWire> {
        self.records
            .values()
            .map(CandidateRecord::to_wire)
            .collect()
    }

    /// Rebuilds a registry from a snapshot.
    ///
    /// Each record goes through the validating constructor (`INVALID_RECORD`);
    /// then the snapshot as a whole must be one the registry could have
    /// produced: no id twice (`DUPLICATE_RECORD`); at most one open candidate
    /// per identity, that one the identity's newest epoch and discovered after
    /// the identity's last close; no scenario id held by two open candidates;
    /// no order intent held by two candidates. The order of `records` does not
    /// matter.
    pub fn restore(records: Vec<CandidateRecordWire>) -> Result<CandidateRegistry, LifecycleError> {
        let mut registry = CandidateRegistry::new();
        for wire in records {
            let record = CandidateRecord::from_wire(wire)?;
            let text = record.id.as_str().to_string();
            if registry.records.contains_key(&text) {
                return Err(LifecycleError::DuplicateRecord { candidate_id: text });
            }
            let slot = registry
                .identities
                .entry(identity_key(&record.id))
                .or_default();
            slot.max_epoch = slot.max_epoch.max(record.id.discovery_epoch());
            if let Some((_, closed_at_ns)) = record.terminal {
                slot.last_closed_at_ns = Some(
                    slot.last_closed_at_ns
                        .map_or(closed_at_ns, |at| at.max(closed_at_ns)),
                );
            }
            if let Some(mark) = &record.order
                && registry
                    .intents
                    .insert(mark.intent_id.clone(), text.clone())
                    .is_some()
            {
                return Err(LifecycleError::InvalidRecord {
                    candidate_id: text,
                    reason: "two candidates share one order intent",
                });
            }
            if record.is_open() {
                if slot.open.is_some() {
                    return Err(LifecycleError::InvalidRecord {
                        candidate_id: text,
                        reason: "two open candidates share one identity",
                    });
                }
                slot.open = Some(text.clone());
                if let Some(scenario) = &record.scenario
                    && registry
                        .open_scenarios
                        .insert(scenario.scenario_id().to_string(), text.clone())
                        .is_some()
                {
                    return Err(LifecycleError::InvalidRecord {
                        candidate_id: text,
                        reason: "two open candidates share one scenario id",
                    });
                }
                registry
                    .open_by_instrument
                    .entry(record.id.instrument_id().to_string())
                    .or_default()
                    .insert(text.clone());
            }
            registry.records.insert(text, record);
        }
        for slot in registry.identities.values() {
            let Some(open) = &slot.open else { continue };
            let Some(record) = registry.records.get(open) else {
                continue;
            };
            if record.id.discovery_epoch() != slot.max_epoch {
                return Err(LifecycleError::InvalidRecord {
                    candidate_id: open.clone(),
                    reason: "an open candidate is older than a closed epoch of its identity",
                });
            }
            if slot
                .last_closed_at_ns
                .is_some_and(|closed_at_ns| record.created.decision_at_ns() <= closed_at_ns)
            {
                return Err(LifecycleError::InvalidRecord {
                    candidate_id: open.clone(),
                    reason: "an open candidate was discovered no later than its identity last closed",
                });
            }
        }
        Ok(registry)
    }
}
