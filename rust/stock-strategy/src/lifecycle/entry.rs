//! One Entry FSM step (`IMP-40` §5; `STRATEGY.md` §3-5 "공통 Entry FSM 은
//! Runtime 소유").
//!
//! [`step_entry`] evaluates the three guards once
//! ([`crate::eval::evaluate_entry`]) and maps the [`EntryOutcome`] onto one
//! move of the domain Entry FSM (`stock_domain::entry::EntryState`: one step at
//! a time, the only backward edge a reset to `WATCH`). Every move goes through
//! `EntryState::transition`.
//!
//! | state | `Invalidated` | `Undecidable` | `Inert` | `Armed` | `Triggered` |
//! |---|---|---|---|---|---|
//! | `WATCH` | `Invalidate` → `WATCH` | `Wait(DataNotReady)` → `WATCH` | `Wait(NotTriggered)` → `WATCH` | `Arm` → `ARMED` | `Arm` → `ARMED` |
//! | `ARMED` | `Invalidate` → `WATCH` | `Wait(DataNotReady)` → `ARMED` | `Wait(Disarmed)` → `WATCH` | `Wait(NotTriggered)` → `ARMED` | `Trigger` → `TRIGGERED` |
//! | `TRIGGERED` | `NOT_STEPPABLE` | `NOT_STEPPABLE` | `NOT_STEPPABLE` | `NOT_STEPPABLE` | `NOT_STEPPABLE` |
//! | `ORDER_PENDING` | `NOT_STEPPABLE` | `NOT_STEPPABLE` | `NOT_STEPPABLE` | `NOT_STEPPABLE` | `NOT_STEPPABLE` |
//! | `ACTIVE` | `NOT_STEPPABLE` | `NOT_STEPPABLE` | `NOT_STEPPABLE` | `NOT_STEPPABLE` | `NOT_STEPPABLE` |
//!
//! `NOT_STEPPABLE` is returned before anything is evaluated: from `TRIGGERED`
//! on, the entry belongs to capital, execution and position management, which
//! move it through the registry's entry moves
//! ([`super::CandidateRegistry::mark_ordered`] and the three beside it).
//!
//! Four cells are decisions rather than lookups:
//!
//! * `WATCH` × `Triggered` arms and stops. One step never crosses two states;
//!   a caller that wants the trigger on the same bar evaluates again from
//!   `ARMED` — a second, separate step.
//! * `Undecidable` moves nothing and is never `Arm` or `Trigger`: the data
//!   that would decide it is not usable, so neither arming nor disarming is
//!   knowable (`STRATEGY.md` §5-1 NA ≠ PASS, `IMP-40` 금지 "market state
//!   unknown인데 entry 허용").
//! * `ARMED` × `Inert` resets to `WATCH`: an armed state that outlived its arm
//!   condition would let a later trigger fire on an arm that no longer holds.
//! * `Invalidated` resets to `WATCH` from either state. Closing the candidate
//!   is the caller's — the Entry FSM does not own the candidate.

use stock_domain::entry::EntryState;

use super::LifecycleError;
use crate::eval::{
    EntryDecision, EntryOutcome, EntryPrograms, EvalInput, UndecidableReason, Verdict,
    evaluate_entry,
};
use crate::ir::NormalizedEntry;

/// Why a step waits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WaitReason {
    /// The inputs that left the decision undecidable, one per input, sorted by
    /// identifier (from every guard whose verdict was `Undecidable`).
    DataNotReady(Vec<UndecidableReason>),
    /// The next condition is false: the arm condition from `WATCH`, the
    /// trigger condition from `ARMED`.
    NotTriggered,
    /// The arm condition stopped holding while armed.
    Disarmed,
}

/// What one step decided.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EntryAction {
    /// No entry now.
    Wait(WaitReason),
    /// `WATCH → ARMED`.
    Arm,
    /// `ARMED → TRIGGERED`: the entry intent point.
    Trigger,
    /// The invalidation guard held; the entry resets to `WATCH`.
    Invalidate,
}

/// One step: the state it started at, the state it leads to, the three
/// verdicts it was decided on and what it decided.
///
/// Built only by [`step_entry`], so `to` and `action` always agree with the
/// table in the module doc.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EntryStep {
    from: EntryState,
    to: EntryState,
    decision: EntryDecision,
    action: EntryAction,
}

impl EntryStep {
    /// The state the step started at.
    pub const fn from(&self) -> EntryState {
        self.from
    }

    /// The state the step leads to.
    pub const fn to(&self) -> EntryState {
        self.to
    }

    /// The three verdicts and their outcome.
    pub const fn decision(&self) -> &EntryDecision {
        &self.decision
    }

    /// What the step decided.
    pub const fn action(&self) -> &EntryAction {
        &self.action
    }
}

/// One Entry FSM step from `state` on `input` (table in the module doc).
///
/// `programs` must be the ones compiled from `entry`; a guard refusal is
/// `EVAL_REFUSED` and is never read as a verdict.
pub fn step_entry(
    state: EntryState,
    entry: &NormalizedEntry,
    programs: &EntryPrograms,
    input: &EvalInput,
) -> Result<EntryStep, LifecycleError> {
    if !matches!(state, EntryState::Watch | EntryState::Armed) {
        return Err(LifecycleError::NotSteppable(state));
    }
    let decision = evaluate_entry(entry, programs, input)?;
    let (action, to) = table(state, &decision)?;
    if to != state {
        state
            .transition(to)
            .map_err(|_| LifecycleError::IllegalEntryTransition { from: state, to })?;
    }
    Ok(EntryStep {
        from: state,
        to,
        decision,
        action,
    })
}

/// The module-doc table, in closed form.
fn table(
    state: EntryState,
    decision: &EntryDecision,
) -> Result<(EntryAction, EntryState), LifecycleError> {
    let wait = EntryAction::Wait;
    Ok(match (state, decision.outcome()) {
        (EntryState::Watch | EntryState::Armed, EntryOutcome::Invalidated) => {
            (EntryAction::Invalidate, EntryState::Watch)
        }
        (EntryState::Watch | EntryState::Armed, EntryOutcome::Undecidable) => (
            wait(WaitReason::DataNotReady(undecidable_inputs(decision))),
            state,
        ),
        (EntryState::Watch, EntryOutcome::Inert) => {
            (wait(WaitReason::NotTriggered), EntryState::Watch)
        }
        (EntryState::Watch, EntryOutcome::Armed | EntryOutcome::Triggered) => {
            (EntryAction::Arm, EntryState::Armed)
        }
        (EntryState::Armed, EntryOutcome::Inert) => (wait(WaitReason::Disarmed), EntryState::Watch),
        (EntryState::Armed, EntryOutcome::Armed) => {
            (wait(WaitReason::NotTriggered), EntryState::Armed)
        }
        (EntryState::Armed, EntryOutcome::Triggered) => {
            (EntryAction::Trigger, EntryState::Triggered)
        }
        (EntryState::Triggered | EntryState::OrderPending | EntryState::Active, _) => {
            return Err(LifecycleError::NotSteppable(state));
        }
    })
}

/// Every reason of every undecidable verdict, sorted by input and deduplicated
/// (one input read by two guards is one slot, so its reason is identical).
fn undecidable_inputs(decision: &EntryDecision) -> Vec<UndecidableReason> {
    let mut reasons: Vec<UndecidableReason> = [
        decision.invalidate(),
        decision.can_arm(),
        decision.can_trigger(),
    ]
    .into_iter()
    .filter_map(|verdict| match verdict {
        Verdict::Undecidable(reasons) => Some(reasons.iter().cloned()),
        Verdict::True | Verdict::False => None,
    })
    .flatten()
    .collect();
    reasons.sort_by(|left, right| left.input.cmp(&right.input));
    reasons.dedup();
    reasons
}
