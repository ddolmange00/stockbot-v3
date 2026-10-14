//! A candidate's scenario ended — expired, invalidated, superseded — for one of its open starter
//! lots (preservation map C.9 `candidate_closed_step`): the re-arm latch of an X-model lot goes
//! off for good (ladder.rearm c1), every planned main and ladder rung is written off under one
//! decision (ladder l14 — not while the lot's books are frozen), and, when the scenario was
//! invalidated, the exit machine wants the lot out (x6c → StarterExitWanted) and asks its
//! discretionary sell through the gate; held, it stays wanted and the lot's next print asks again
//! (exit x6 on a print). A decided EXIT_BY_AVG already owns the way out.

use stock_data::calendar::{MarketCalendar, SessionState};
use stock_domain::human::ActionActor;
use stock_domain::numeric::Price;
use stock_domain::time::Pit4;
use stock_judge::machines::{Exit, Ladder, LadderRearm};
use stock_judge::{
    Machine, MachineDecisions, Outcome, RaiseContext, Subject, Verb, decide_batch, settle,
};
use stock_position::ExitReason;
use stock_runtime::event::EventId;
use stock_runtime::queue::PriorityClass;

use super::super::{
    Cause, Decision, InstrumentGates, Judge, ManageError, ManageGates, ManagedLot, Work,
    discard_rungs, gates_of,
};
use super::effect::{self, Feed, Issuer, Sell, Under};
use super::lot::LotCtx;
use super::memory::{exit_state, rearm_state, set_exit_state, set_rearm_state};
use super::request::{SellClass, SellOrigin, SellRequest};
use super::rung::{RungCtx, RungRef, rungs};
use super::{LotLanes, hold_unjudged, lot_sources, matrix};

const EVENT: &str = "candidate_closed";

/// The close of `lot`'s candidate (module doc): `invalidated` says how it ended, `evidence` the
/// facts that closed it.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub(in crate::composition::manage) fn closed_tick(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    invalidated: bool,
    evidence: &[EventId],
    session: Option<SessionState>,
    gates: &ManageGates,
    at: Pit4,
    calendar: &dyn MarketCalendar,
) -> Result<(), ManageError> {
    let judgment = work.judgment;
    let package = work.package(lot)?;
    let now = at.decision_at_ns();
    let account = gates_of(gates, lot)?;
    let judge = Judge::new(gates, account, lot, session, now, calendar);
    let instrument = account
        .instruments
        .get(lot.instrument())
        .copied()
        .unwrap_or(InstrumentGates::UNKNOWN);
    let event = || Some(EVENT.to_owned());

    // ── the machines ──
    let exit_before = exit_state(lot);
    let rearm_before = rearm_state(lot);
    let (exit_decided, rearm_decided, discards) = {
        let ctx = LotCtx {
            lot,
            package,
            instrument: &instrument,
            price: None,
            suspected: false,
            bar: None,
            close: None,
            ext: None,
            command: None,
            invalidated: Some(invalidated),
            kill: None,
            now,
        };
        let lanes = LotLanes {
            lot,
            view: None,
            bars: None,
            trigger_tf: package.trigger_tf,
            market_event_ns: instrument.market_event_ns,
            extended: None,
            disclosures: None,
        };
        let lot_matrix = |machine: &'static str| {
            let sources = lot_sources(judgment, machine, EVENT, &lanes, calendar, now)?;
            matrix(
                judgment,
                machine,
                EVENT,
                std::slice::from_ref(&ctx),
                sources,
                now,
            )
        };
        let exit_decided = decide_batch(
            &judgment.set().exit,
            &[Subject {
                state: exit_before,
                event: event(),
            }],
            &lot_matrix(Exit::ID)?.atoms,
        )?
        .into_iter()
        .next()
        .ok_or(ManageError::Internal("an exit decision for no lot"))?;
        let rearm_decided = match rearm_before {
            Some(state) => decide_batch(
                &judgment.set().ladder_rearm,
                &[Subject {
                    state,
                    event: event(),
                }],
                &lot_matrix(LadderRearm::ID)?.atoms,
            )?
            .into_iter()
            .next(),
            None => None,
        };
        // The ladder: one subject per rung, its write-offs its own.
        let (contexts, states): (Vec<RungCtx<'_>>, Vec<_>) = rungs(lot).into_iter().unzip();
        let mut discards = Vec::new();
        if !contexts.is_empty() {
            let states: Vec<Subject<Ladder>> = states
                .into_iter()
                .map(|state| Subject {
                    state,
                    event: event(),
                })
                .collect();
            let sources = lot_sources(judgment, Ladder::ID, EVENT, &lanes, calendar, now)?;
            let judged = matrix(judgment, Ladder::ID, EVENT, &contexts, sources, now)?;
            for (ctx, decided) in contexts.iter().zip(decide_batch(
                &judgment.set().ladder,
                &states,
                &judged.atoms,
            )?) {
                let Outcome::Decided(decision) = &decided.chain else {
                    continue;
                };
                for action in &decision.actions {
                    match (action.verb, ctx.rung) {
                        (Verb::DiscardRung, RungRef::Plan(index)) => discards.push(index),
                        (other, _) => {
                            return Err(ManageError::Judgment(format!(
                                "ladder.{}: `{}` is not acted on a closed scenario",
                                decision.row,
                                other.spelling()
                            )));
                        }
                    }
                }
            }
        }
        (exit_decided, rearm_decided, discards)
    };

    // The re-arm latch first, then the write-offs, then the exit (candidate_closed_step's order).
    if let (Some(before), Some(decided)) = (rearm_before, &rearm_decided)
        && let Outcome::Decided(decision) = &decided.chain
        && decision.next != before
    {
        set_rearm_state(lot, decision.next);
    }
    if !discards.is_empty() {
        let decision = Decision {
            cause: Cause::LadderDiscard,
            actor: ActionActor::Auto,
            facts: evidence.to_vec(),
            class: PriorityClass::Position,
            source_seq: 0,
            at_ns: now,
            account,
            context: judge.context(),
        };
        discard_rungs(work, lot, &decision, &discards)?;
    }
    hold_unjudged(work, lot, Cause::ThesisInvalidated, &exit_decided);
    if let Outcome::Decided(decision) = &exit_decided.chain
        && decision.next != exit_before
    {
        set_exit_state(lot, decision.next);
    }
    let machines = [MachineDecisions::of(&exit_decided, exit_before)];
    let no_level = |_: &str| -> Option<Price> { None };
    let as_is = |level: Price| -> Option<Price> { Some(level) };
    let settled = settle(
        &judgment.set().compose,
        &machines,
        &RaiseContext {
            mark: None,
            stop: lot.state.stop(),
            level: &no_level,
            align: &as_is,
            filter_each: true,
        },
    )?;
    if let Some((row, action)) = settled.effects.first() {
        return Err(ManageError::Judgment(format!(
            "{row}: `{}` is not acted on a closed scenario",
            action.verb.spelling()
        )));
    }
    let Some(planned) = settled.sell else {
        return Ok(());
    };
    if planned.action.verb != Verb::SellDiscretionary {
        return Err(ManageError::Judgment(format!(
            "{}: `{}` is not a sell of a closed scenario",
            planned.row,
            planned.action.verb.spelling()
        )));
    }
    let code = planned
        .code
        .as_deref()
        .ok_or(ManageError::Internal("a sell row without its code"))?;
    let sell = Sell {
        request: SellRequest {
            cause: Cause::from_code(code)?,
            class: SellClass::Discretionary,
            human: false,
            qty: None,
            origin: SellOrigin::Decided,
        },
        reason: ExitReason::ThesisInvalidated,
        feed: Feed::None,
        early: false,
        price: None,
        structure_low: None,
        facts: evidence.to_vec(),
        source_seq: 0,
        details: Vec::new(),
        issuer: Issuer::Machine,
    };
    let under = Under {
        gates,
        account,
        instrument: &instrument,
        session,
        calendar,
        now,
        manage_ok: judge.session_ok,
        matching_ok: judge.matching_ok,
        context: judge.context(),
    };
    effect::sell(work, lot, judgment, &sell, &under).map(|_| ())
}
