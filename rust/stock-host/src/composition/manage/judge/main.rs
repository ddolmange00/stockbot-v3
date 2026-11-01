//! The scan triggered a candidate whose starter lot's main entry is planned (preservation map
//! C.8 `main_step`, `STRATEGY.md` §5-2 leg 1): the trigger is the plan's breakout branch. The
//! ladder asks the main rung's add (l12); the add goes through the gate's A chain (the lot's books,
//! the lot Open or Reducing, the add window, the account's and the instrument's blocks, truth,
//! the market, the quote, VI — `add_gate`'s) and the reducer's dry run sizes it against what the
//! frozen 1R has left. Sent, the candidate is ordered and the legs below are withdrawn (ladder on
//! `main_sent`, l13w / l13p — an X-model plan keeps them, sized for every tranche at once); held,
//! the trigger is released under its reason, so a later view triggers again; with no share of
//! the 1R left, the main rung is written off and the trigger released `MAIN_NO_BUDGET`. A paper
//! account's lot answers for its own account only.

use stock_data::calendar::{MarketCalendar, SessionState};
use stock_domain::human::ActionActor;
use stock_domain::time::Pit4;
use stock_judge::machines::Ladder;
use stock_judge::{Machine, Verb};
use stock_runtime::queue::PriorityClass;
use stock_runtime::tape::StepKind;

use super::super::{
    AddPrefix, Added, CandidateMove, Cause, Decision, EntryIntentDraft, InstrumentGates, Judge,
    MAIN_NO_BUDGET, ManageError, ManageGates, ManageOutput, ManagedLot, Work, discard_rungs,
    entry_intent_id, gates_of, hold_evidenced, lot_suffix, moves_candidate, want_cancel,
};
use super::effect::{self, Add, Under, add_details};
use super::request::{AddKind, AddRequest};
use super::rung::{RungRef, RungScope, cancel_reason, ladder_on};
use super::{LotLanes, lot_sources};

/// The main trigger `draft` for its starter `lot` (module doc).
#[allow(clippy::too_many_lines)]
pub(in crate::composition::manage) fn main_tick(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    draft: &EntryIntentDraft,
    session: Option<SessionState>,
    gates: &ManageGates,
    at: Pit4,
    calendar: &dyn MarketCalendar,
) -> Result<(), ManageError> {
    let judgment = work.judgment;
    let package = work.package(lot)?;
    let now = at.decision_at_ns();
    let account = gates_of(gates, lot)?;
    let judge = Judge::new(account, lot, session, now, calendar);
    let instrument = account
        .instruments
        .get(lot.instrument())
        .copied()
        .unwrap_or(InstrumentGates::UNKNOWN);
    let candidate = draft.candidate_id.clone();
    let moves = moves_candidate(work, lot);
    let scope = RungScope {
        package: Some(package),
        instrument: None,
        add_window: None,
        price: None,
        calendar: None,
        now,
        freeze_filings: None,
        open_estimate: None,
    };

    // ── the ladder: the main rung asks its add (l12) ──
    let lanes = LotLanes {
        lot,
        view: None,
        bars: None,
        trigger_tf: package.trigger_tf,
        sources: &account.sources,
        extended: None,
    };
    let sources = lot_sources(judgment, Ladder::ID, "main_trigger", &lanes, calendar, now)?;
    let mut asked = None;
    for acted in ladder_on(judgment, &work.traces, lot, scope, "main_trigger", sources)? {
        for action in &acted.actions {
            match (action.verb, acted.rung) {
                (Verb::AskAdd, RungRef::Plan(index)) if asked.is_none() => asked = Some(index),
                (other, _) => {
                    return Err(ManageError::Judgment(format!(
                        "ladder.{}: `{}` is not acted on a main trigger",
                        acted.row,
                        other.spelling()
                    )));
                }
            }
        }
    }
    let Some(index) = asked else {
        return Err(ManageError::Internal(
            "a main trigger for a lot with no planned main entry",
        ));
    };

    // ── the gate and the effector ──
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
    let source_seq = draft
        .decision
        .item(StepKind::EntryPmIntent)
        .map_or(0, |item| item.ordering().source_seq);
    let facts = draft.decision.market_fact_ids().to_vec();
    // A paper account's main entry carries its lot's account suffix: the Shadow account's main
    // entry of the same trigger is the plain id.
    let intent_id = format!(
        "{}{}",
        entry_intent_id(&candidate, now),
        lot_suffix(lot.lot_id.as_str(), lot.account.account_id())
    );
    let details = add_details(lot, account, &under);
    let added = effect::add(
        work,
        lot,
        judgment,
        Add {
            request: AddRequest {
                cause: Cause::MainEntry,
                kind: AddKind::Main,
                human: false,
            },
            index,
            prefix: AddPrefix::Draft(draft),
            intent_id,
            evidence: Vec::new(),
            facts: facts.clone(),
            source_seq,
            details,
            person: None,
        },
        &under,
    )?;
    // The write-offs and the withdrawals the main's outcome brings, under its decision.
    let decision = Decision {
        cause: Cause::LadderDiscard,
        actor: ActionActor::Auto,
        facts,
        class: PriorityClass::Position,
        source_seq,
        at_ns: now,
        account,
        context: judge.context(),
    };
    match added {
        Added::Sent(intent_id) => {
            lot.memory.last_hold = None;
            // WP8: the main entry goes out at its trigger.
            lot.memory.trigger_entries.insert(intent_id.clone(), now);
            if let Some(memory) = lot.memory.ladder.as_mut() {
                memory.main_intent = Some(intent_id.clone());
            }
            if moves {
                work.output(ManageOutput::Candidate(CandidateMove::Ordered {
                    candidate,
                    intent_id,
                }));
            }
        }
        Added::Held(reason, detail, evidence) => {
            hold_evidenced(work, lot, Cause::MainEntry, reason, detail, evidence);
            if moves {
                work.output(ManageOutput::Candidate(CandidateMove::TriggerReleased {
                    candidate,
                    reason: reason.code(),
                }));
            }
            return Ok(());
        }
        Added::NoBudget => {
            discard_rungs(work, lot, &decision, &[index])?;
            if moves {
                work.output(ManageOutput::Candidate(CandidateMove::TriggerReleased {
                    candidate,
                    reason: MAIN_NO_BUDGET,
                }));
            }
            return Ok(());
        }
    }

    // ── the main went out: the legs below are withdrawn (l13w, l13p) ──
    let lanes = LotLanes {
        lot,
        view: None,
        bars: None,
        trigger_tf: package.trigger_tf,
        sources: &account.sources,
        extended: None,
    };
    let sources = lot_sources(judgment, Ladder::ID, "main_sent", &lanes, calendar, now)?;
    let mut cancels = Vec::new();
    let mut discards = Vec::new();
    for acted in ladder_on(judgment, &work.traces, lot, scope, "main_sent", sources)? {
        for action in &acted.actions {
            match (action.verb, acted.rung) {
                (Verb::Cancel, _) => {
                    let code = action.args.first().map_or("", String::as_str);
                    let intent = acted
                        .intent
                        .clone()
                        .ok_or(ManageError::Internal("a working rung without its order"))?;
                    cancels.push((intent, cancel_reason(code)?));
                }
                (Verb::DiscardRung, RungRef::Plan(index)) => discards.push(index),
                (other, _) => {
                    return Err(ManageError::Judgment(format!(
                        "ladder.{}: `{}` is not acted on a sent main entry",
                        acted.row,
                        other.spelling()
                    )));
                }
            }
        }
    }
    for (intent, reason) in &cancels {
        want_cancel(work, lot, intent, *reason)?;
    }
    discard_rungs(work, lot, &decision, &discards)
}
