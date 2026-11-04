//! A print for one lot's rungs (preservation map C.6–C.7 `ladder_mark_step`, `ladder_step`,
//! `rearm_legs`, `note_partial_legs`, `withdraw_losing_add`): the ladder
//! machine twice on the print, each rung a subject.
//!
//! * `mark_rearm` — an X-model leg whose `DAY` order expired unfilled (it rests through the close
//!   since FIX-1025 H3; one an older binary withdrew before the closing call, `LEG_WINDOW_CLOSED`,
//!   likewise), is planned again at its price and size (l7,
//!   one `LADDER_REARM` link naming them) while the scenario is valid and the lot's re-arm latch
//!   is on; a ladder profile's leg that ended part-filled is noted once in the lot's short legs
//!   instead (l6p, `ladder_leg_partial`).
//! * `mark` — over the rungs as the re-arm left them: a working pyramid add of the system's at or
//!   under the lot's average is asked to cancel (l2, `ADD_OUT_OF_PROFIT`; a person's add is theirs
//!   below the average, lead 6e 10-15); a leg the stop rose to is folded (l8, `LADDER_UNDER_STOP`, its link
//!   noting the stop and the average); a leg the price traded through at or under the floor is
//!   written off, no fill invented (l10); the first leg left asks its add — traded through over
//!   the floor (l9: it goes out at its own price, marketable) or resting at its
//!   own price at any distance over it (l11, 2026-10-22: no arming band) — through the gate's A chain and the reducer's dry run (`effect::add`). Sent, an
//!   X-model leg's day is kept for its re-arm; held, the hold is recorded; with no share of the
//!   1R left, the leg is written off.
//!
//! Nothing moves for a print of the old basis, a decided EXIT_BY_AVG or a capital action
//! suspected (l0, l1); past the losing add, for a lot with no plan, a lot not holding or frozen
//! or still entering, a print that cannot be acted on, or one at or under the stop (l2n–l5) — protection is the exit machine's. A print at or under the person's highest
//! stop line folds their legs it came to (l5r · l5f · l5c, `LADDER_LEG_WITHDRAWN_BELOW_STOP`,
//! lead int78). A lot gone is not judged.

use stock_data::calendar::MarketCalendar;
use stock_domain::human::ActionActor;
use stock_domain::numeric::Price;
use stock_domain::time::Pit4;
use stock_features::DecisionPrice;
use stock_judge::machines::Ladder;
use stock_judge::{Machine, Verb};
use stock_runtime::queue::PriorityClass;

use super::super::{
    AddPrefix, Added, Cause, Decision, HoldReason, InstrumentGates, Judge, ManageError,
    ManageGates, ManagedLot, Mark, TicketLines, Work, discard_rungs, discard_rungs_noted,
    fact_event_id, gates_of, hold_evidenced, recaused, tape_error, want_cancel,
};
use super::effect::{self, Add, Under, add_details};
use super::request::{AddKind, AddRequest};
use super::rung::{RungActions, RungRef, RungScope, cancel_reason, ladder_on};
use super::{LotLanes, lot_sources};

/// The ladder on `mark` for `lot` (module doc).
#[allow(clippy::too_many_lines)]
pub(in crate::composition::manage) fn ladder_mark_tick(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    mark: &Mark<'_>,
    calendar: &dyn MarketCalendar,
    gates: &ManageGates,
    at: Pit4,
) -> Result<(), ManageError> {
    if lot.state.phase().is_terminal() {
        return Ok(());
    }
    let judgment = work.judgment;
    let package = work.package(lot)?;
    let now = at.decision_at_ns();
    let account = gates_of(gates, lot)?;
    let judge = Judge::new(account, lot, mark.session, now, calendar);
    let instrument = account
        .instruments
        .get(lot.instrument())
        .copied()
        .unwrap_or(InstrumentGates::UNKNOWN);
    let scope = RungScope {
        package: Some(package),
        instrument: Some(&instrument),
        add_window: None,
        price: Some(DecisionPrice {
            price: mark.price,
            quality: mark.fact.quality,
            observed_ns: mark.fact.occurred_at_ns,
        }),
        calendar: Some(calendar),
        now,
        freeze_filings: None,
        open_estimate: None,
    };
    let leg = Decision {
        cause: Cause::LadderLeg,
        actor: ActionActor::Auto,
        facts: vec![fact_event_id(mark.fact).map_err(tape_error)?],
        class: PriorityClass::Position,
        source_seq: mark.delivery_seq,
        at_ns: now,
        account,
        context: judge.context(),
    };

    // ── mark_rearm: the part-filled legs noted (l6p), the expired legs planned again (l7) ──
    let decided = {
        let lanes = LotLanes {
            lot,
            view: None,
            bars: None,
            trigger_tf: package.trigger_tf,
            sources: &account.sources,
            extended: None,
        };
        let sources = lot_sources(judgment, Ladder::ID, "mark_rearm", &lanes, calendar, now)?;
        ladder_on(judgment, &work.traces, lot, scope, "mark_rearm", sources)?
    };
    let mut partial = Vec::new();
    let mut rearm = Vec::new();
    let mut folded = Vec::new();
    for acted in &decided {
        for action in &acted.actions {
            match (action.verb, acted.rung, code(&action.args)) {
                (Verb::Record, RungRef::Plan(index), "LADDER_LEG_PARTIAL") => partial.push(index),
                (Verb::Record, RungRef::Plan(index), "LADDER_LEG_WITHDRAWN_BELOW_STOP") => {
                    folded.push(index);
                }
                (Verb::RearmRung, RungRef::Plan(index), _) => rearm.push(index),
                (other, ..) => return Err(not_acted(acted, other)),
            }
        }
    }
    effect::note_partial(lot, &partial)?;
    note_folded(lot, &folded);
    effect::rearm(work, lot, &recaused(&leg, Cause::LadderRearm), &rearm)?;

    // ── mark: over the rungs the re-arm left ──
    let decided = {
        let lanes = LotLanes {
            lot,
            view: None,
            bars: None,
            trigger_tf: package.trigger_tf,
            sources: &account.sources,
            extended: None,
        };
        let sources = lot_sources(judgment, Ladder::ID, "mark", &lanes, calendar, now)?;
        ladder_on(judgment, &work.traces, lot, scope, "mark", sources)?
    };
    let mut cancels = Vec::new();
    let mut under_stop = Vec::new();
    let mut notes: Vec<(&str, Price)> = Vec::new();
    let mut discards = Vec::new();
    let mut withdrawn = Vec::new();
    let mut asked = None;
    for acted in &decided {
        for action in &acted.actions {
            match (action.verb, acted.rung, code(&action.args)) {
                (Verb::Cancel, _, reason) => {
                    let intent = acted
                        .intent
                        .clone()
                        .ok_or(ManageError::Internal("a working rung without its order"))?;
                    cancels.push((intent, cancel_reason(reason)?));
                }
                (Verb::DiscardRung, RungRef::Plan(index), "LADDER_UNDER_STOP") => {
                    under_stop.push(index);
                }
                (Verb::DiscardRung, RungRef::Plan(index), "LADDER_DISCARD") => {
                    discards.push(index);
                }
                // Lead int78: a person's leg the print came to at or under their highest line.
                (Verb::DiscardRung, RungRef::Plan(index), "LADDER_LEG_WITHDRAWN_BELOW_STOP") => {
                    withdrawn.push(index);
                }
                // l8's link states the prices the write-off was judged against.
                (Verb::Emit, _, name) => {
                    let note = match name {
                        "stop" => (
                            "stop",
                            lot.state
                                .stop()
                                .ok_or_else(|| lot.contract("a SWING lot without a stop"))?,
                        ),
                        "average" => ("average", lot.state.avg_price()),
                        _ => return Err(not_acted(acted, Verb::Emit)),
                    };
                    if !notes.contains(&note) {
                        notes.push(note);
                    }
                }
                (Verb::AskAdd, RungRef::Plan(index), "LEG") if asked.is_none() => {
                    asked = Some(index);
                }
                (other, ..) => return Err(not_acted(acted, other)),
            }
        }
    }
    for (intent, reason) in &cancels {
        want_cancel(work, lot, intent, *reason)?;
    }
    discard_rungs_noted(
        work,
        lot,
        &recaused(&leg, Cause::LadderUnderStop),
        &under_stop,
        &notes,
    )?;
    discard_rungs(work, lot, &recaused(&leg, Cause::LadderDiscard), &discards)?;
    discard_rungs(
        work,
        lot,
        &recaused(&leg, Cause::LegWithdrawnBelowStop),
        &withdrawn,
    )?;
    let Some(index) = asked else {
        return Ok(());
    };
    // O-24c (AGENTS §2): no leg's buy beside a stop or an exit the lot asked that has not sold —
    // the leg waits (`EXIT_WORKING`), planned, until the lot is no longer leaving.
    if super::super::exit_pending(lot) {
        super::super::hold(work, lot, Cause::LadderLeg, HoldReason::ExitWorking);
        return Ok(());
    }

    // ── the leg's add: the gate, then the reducer's dry run ──
    let under = Under {
        gates,
        account,
        instrument: &instrument,
        session: mark.session,
        calendar,
        now,
        manage_ok: judge.session_ok,
        matching_ok: judge.matching_ok,
        context: judge.context(),
    };
    let details = add_details(lot, account, &under);
    // Owner ticket design 2026-10-19: a person's leg goes as theirs, with its command's amount
    // confirmation.
    let person = lot.state.ladder().rung(index).and_then(|rung| {
        lot.memory
            .ticket()
            .and_then(|ticket| ticket.legs.get(rung.id().as_str()).copied())
    });
    let added = effect::add(
        work,
        lot,
        judgment,
        Add {
            request: AddRequest {
                cause: Cause::LadderLeg,
                kind: AddKind::Leg,
                human: person.is_some(),
            },
            index,
            prefix: AddPrefix::Lot,
            intent_id: leg.id(lot),
            evidence: Vec::new(),
            facts: leg.facts.clone(),
            source_seq: leg.source_seq,
            details,
            person,
        },
        &under,
    )?;
    match added {
        Added::Sent(intent) => {
            lot.memory.last_hold = None;
            // §4-1 재무장: an X-model leg's day, read by its re-arm (l7).
            if package.invalidation.is_some()
                && let Some(ladder) = lot.memory.ladder.as_mut()
            {
                ladder.leg_sent_on.insert(intent, leg.context.date);
            }
            Ok(())
        }
        Added::Held(reason, detail, evidence) => {
            hold_evidenced(work, lot, Cause::LadderLeg, reason, detail, evidence);
            Ok(())
        }
        Added::NoBudget => {
            discard_rungs(work, lot, &recaused(&leg, Cause::LadderDiscard), &[index])
        }
    }
}

/// The person's carried-over legs a print at or under their highest stop line came to (ladder
/// l5r, lead int78): each marked withdrawn in the lot's ticket (`TicketLines::ended`), so its
/// re-arm never lays it again (`leg_rearms`) and the desk shows it withdrawn below the stop.
fn note_folded(lot: &mut ManagedLot, indexes: &[usize]) {
    for &index in indexes {
        let Some(id) = lot
            .state
            .ladder()
            .rung(index)
            .map(|rung| rung.id().to_string())
        else {
            continue;
        };
        lot.memory
            .ticket
            .get_or_insert_with(TicketLines::default)
            .ended
            .entry(id)
            .or_insert_with(|| Cause::LegWithdrawnBelowStop.code().to_owned());
    }
}

/// An action's first argument (its code, or the name it emits).
fn code(args: &[String]) -> &str {
    args.first().map_or("", String::as_str)
}

/// A row's action the print does not act on.
fn not_acted(acted: &RungActions, verb: Verb) -> ManageError {
    ManageError::Judgment(format!(
        "{}.{}: `{}` is not acted on a print",
        Ladder::ID,
        acted.row,
        verb.spelling()
    ))
}
