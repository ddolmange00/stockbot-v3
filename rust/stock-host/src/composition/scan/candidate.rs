//! A candidate's own machine on the scan's events (S6 E2, judgment-layer design appendix E,
//! `strategies/judge/candidate.toml`): one subject per open candidate — the scan's view (`o1` a
//! `DISCOVERED` candidate of a stepping package observed, `e1` an expired scenario closed —
//! decided before the entry, the tag's order), the clock (`e1`) and the runner's boot (`r1` a
//! trigger no registered intent carries released, `WAVE2_CONTRACT` §6). Discovery's rows (`d1`,
//! `i1`, `i2`, `c1`–`c4`) are `super::super::discovery`'s.
//!
//! The rows read the host's arms alone ([`RecordCtx`]); the floor and a second view of an instant
//! already decided (`VIEW_SUPERSEDED`) stay the scan's own checks, before the machine.

use stock_domain::candidate::CandidateState;
use stock_domain::entry::EntryState;

use stock_judge::machines::{Candidate, CandidateState as Phase};
use stock_judge::{Decisions, Machine, Outcome, Verb};
use stock_strategy::lifecycle::CandidateRecord;

use super::super::manage::judge::{self, Judgment, Number, StateArm, Truth};
use super::ScanError;

/// The scan's view.
pub(super) const SCAN: &str = "scan";
/// The timer.
pub(super) const CLOCK: &str = "clock";
/// The runner's boot.
pub(super) const RESTART: &str = "restart";
/// The events the scan judges candidates on (the boot resolves each).
pub(in crate::composition) const EVENTS: [&str; 3] = [SCAN, CLOCK, RESTART];

/// The rows the scan acts on.
pub(super) const OBSERVE: &str = "o1";
pub(super) const EXPIRE: &str = "e1";

/// One open candidate as the candidate table's host arms read it.
pub(in crate::composition) struct RecordCtx {
    /// Its package steps entries (`Package::steps`).
    stepping: bool,
    /// Its entry state; `None` before a scenario.
    entry: Option<EntryState>,
    /// The instant is at or after its scenario's expiry; `false` without a scenario.
    expired: bool,
    /// At a restart: no registered intent carries its trigger's draft.
    unregistered: bool,
}

impl RecordCtx {
    /// `record` at `now`, its package `stepping`, its trigger `unregistered` (a restart's).
    pub(super) fn of(
        record: &CandidateRecord,
        stepping: bool,
        now: i64,
        unregistered: bool,
    ) -> RecordCtx {
        RecordCtx {
            stepping,
            entry: record.entry(),
            expired: record
                .scenario()
                .is_some_and(|scenario| now >= scenario.coordinates().expiry_at_ns()),
            unregistered,
        }
    }
}

impl judge::Family for RecordCtx {
    fn features(_machine: &str, _event: &str) -> &'static [&'static str] {
        &[]
    }

    fn supplied(name: &str) -> Option<Truth<Self>> {
        match name {
            "package_stepping" => judge::truth(|c, _| Ok(c.stepping)),
            // An intent that is not yet an order is unfilled: TRIGGERED expires too.
            "entry_open_for_expiry" => judge::truth(|c, _| {
                Ok(matches!(
                    c.entry,
                    Some(EntryState::Watch | EntryState::Armed | EntryState::Triggered)
                ))
            }),
            "scenario_expired" => judge::truth(|c, _| Ok(c.expired)),
            "entry_triggered" => judge::truth(|c, _| Ok(c.entry == Some(EntryState::Triggered))),
            "trigger_unregistered" => judge::truth(|c, _| Ok(c.unregistered)),
            _ => None,
        }
    }

    fn state(_name: &str) -> Option<StateArm<Self>> {
        None
    }

    fn param(_name: &str) -> Option<Number<Self>> {
        None
    }
}

/// The candidate machine on `event` over `records` (`ctxs` theirs, in order): each one's
/// decisions.
pub(super) fn decide(
    judgment: &Judgment,
    event: &'static str,
    records: &[&CandidateRecord],
    ctxs: &[RecordCtx],
    now: i64,
) -> Result<Vec<Decisions<Candidate>>, ScanError> {
    let judged = judge::matrix_hosted(judgment, Candidate::ID, event, ctxs, now)
        .map_err(|error| ScanError::Judgment(error.to_string()))?;
    let subjects: Vec<stock_judge::Subject<Candidate>> = records
        .iter()
        .map(|record| stock_judge::Subject {
            state: phase(record.state()),
            event: Some(event.to_owned()),
        })
        .collect();
    stock_judge::decide_batch(&judgment.set().candidate, &subjects, &judged.atoms)
        .map_err(|error| ScanError::Judgment(error.to_string()))
}

/// The row that decided `decided` (the default one included). Every arm here is known, so a
/// row always decides: an undecided one is a defect.
pub(super) fn row(decided: &Decisions<Candidate>) -> Result<&str, ScanError> {
    match &decided.chain {
        Outcome::Decided(decision) => Ok(decision.row.as_str()),
        Outcome::Unjudged { .. } => Err(ScanError::Internal(
            "a candidate row undecided on the host's arms",
        )),
    }
}

/// The marker a decided row releases the trigger under (`r1`), if it does.
pub(super) fn released(decided: &Decisions<Candidate>) -> Option<&str> {
    let Outcome::Decided(decision) = &decided.chain else {
        return None;
    };
    decision
        .actions
        .iter()
        .find(|action| matches!(action.verb, Verb::ReleaseTrigger))
        .and_then(|action| action.args.first())
        .map(String::as_str)
}

/// The table's state of a candidate.
const fn phase(state: CandidateState) -> Phase {
    match state {
        CandidateState::Discovered => Phase::Discovered,
        CandidateState::Observing => Phase::Observing,
        CandidateState::ScenarioReady => Phase::ScenarioReady,
        CandidateState::Closed => Phase::Closed,
    }
}
