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
//! stay two fields (`STRATEGY.md` §3-5 "한 필드에 섞지 않는다"); a record at
//! `ORDER_PENDING` or `ACTIVE` is stored as it is — capital, execution and
//! position management own those states.
//!
//! # Revision
//!
//! `revision` counts lifecycle mutations — a candidate move, an entry step
//! that changes the entry state, the close. Bookkeeping (the step instant, the
//! decision mark, the why_not marker) does not count.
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
use super::entry::EntryStep;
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

    fn to_wire(&self) -> CandidateRecordWire {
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
            + u32::from(entry.is_some_and(|state| state != EntryState::Watch))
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
            terminal: terminal.map(|end| (end.reason, end.at_ns)),
        })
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
/// candidate holding it. Iteration is id-text order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CandidateRegistry {
    records: BTreeMap<String, CandidateRecord>,
    identities: BTreeMap<String, IdentitySlot>,
    open_by_instrument: BTreeMap<String, BTreeSet<String>>,
    open_scenarios: BTreeMap<String, String>,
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

    /// Records one [`EntryStep`] and its instant.
    ///
    /// The step must start at the record's entry state; a move goes through
    /// `EntryState::transition` again, so no step can carry the record where
    /// the domain table does not go.
    pub fn apply_entry_step(
        &mut self,
        id: &CandidateId,
        step: &EntryStep,
        at_ns: i64,
    ) -> Result<EntryState, LifecycleError> {
        let record = open_record(&mut self.records, id)?;
        let current = record.entry.ok_or_else(|| LifecycleError::NoEntry {
            candidate_id: id.as_str().to_string(),
        })?;
        if step.from() != current {
            return Err(LifecycleError::EntryStateMismatch {
                candidate_id: id.as_str().to_string(),
                current,
                step_from: step.from(),
            });
        }
        record.check_instant(at_ns, record.floor_ns())?;
        let to = step.to();
        let revision = if to == current {
            record.revision
        } else {
            current
                .transition(to)
                .map_err(|_| LifecycleError::IllegalEntryTransition { from: current, to })?;
            record.next_revision()?
        };
        record.entry = Some(to);
        record.revision = revision;
        record.last_step_at_ns = Some(at_ns);
        Ok(to)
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
    /// the identity's last close; no scenario id held by two open candidates.
    /// The order of `records` does not matter.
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
