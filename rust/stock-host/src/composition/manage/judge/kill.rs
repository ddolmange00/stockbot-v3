//! The kill switch for one lot (preservation map C10.1 `kill_step`): the re-arm latch of an
//! X-model lot goes off for good when a kill engages (ladder.rearm k1 — a resumption is a new
//! decision, never the release; the first latch kept), then the effector: the reducer's own latch
//! (`Kill`) and the cancels it asks for, escalated `GATE_DECISION_FAULT` when its books refuse the
//! event (G3 8th audit A-1 F-A: not frozen); a frozen lot's working buys, and those of a lot whose
//! books refused the latch, still stop — their cancel needs no book, only the venue's record of
//! each order. Exits are untouched, and no block of new risk may stop one (property 13).

use stock_domain::quality::Quality;
use stock_judge::machines::LadderRearm;
use stock_judge::{Machine, Outcome, Subject};
use stock_position::{HoldPolicy, PositionEvent};
use stock_runtime::queue::PriorityClass;

use super::super::{
    CancelReason, Cause, InstrumentGates, ManageError, ManagedLot, Work, contained, reap, reduce,
    want_cancel,
};
use super::lot::LotCtx;
use super::memory::{rearm_state, set_rearm_state};
use super::{decide_lot, lanes_unread, matrix};

/// The kill switch `engaged` (or released) for `lot` at `now` (module doc); `what` names the call,
/// `reason` the cancels.
pub(in crate::composition::manage) fn kill_tick(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    engaged: bool,
    now: i64,
    what: &str,
    reason: CancelReason,
) -> Result<(), ManageError> {
    // The latch (a package lookup never fails a kill: without one the latch is not judged, and
    // the cancels below still go out).
    if let Ok(package) = work.package(lot)
        && let Some(before) = rearm_state(lot)
    {
        let judgment = work.judgment;
        let decided = {
            let ctx = LotCtx {
                lot,
                package,
                instrument: &InstrumentGates::UNKNOWN,
                price: None,
                suspected: false,
                bar: None,
                close: None,
                ext: None,
                command: None,
                invalidated: None,
                kill: Some(engaged),
                now,
            };
            let sources = lanes_unread(judgment, LadderRearm::ID, "kill")?;
            let judged = matrix(
                judgment,
                LadderRearm::ID,
                "kill",
                std::slice::from_ref(&ctx),
                sources,
                now,
            )?;
            Some(decide_lot(
                &work.traces,
                lot,
                &judgment.set().ladder_rearm,
                Subject {
                    state: before,
                    event: Some("kill".to_owned()),
                },
                &judged.atoms,
                now,
            )?)
        };
        if let Some(decided) = decided
            && let Outcome::Decided(decision) = &decided.chain
            && decision.next != before
        {
            set_rearm_state(lot, decision.next);
        }
    }
    // The effector: the reducer's latch and its cancels. A latch the books refused (an internal
    // fault, G3 8th audit A-1 F-A: escalated, the lot not frozen) leaves the working buys to the
    // cancels below, as a frozen lot's.
    let mut latched = false;
    if !lot.memory.contradicted {
        contained(work, lot, Cause::Kill, what, |work, lot| {
            let ordering = work.key(PriorityClass::Safety, 0, format!("kill:{engaged}@{now}"))?;
            let transition = reduce(
                lot,
                &PositionEvent::Kill { ordering, engaged },
                Quality::Healthy,
                &HoldPolicy,
            )?;
            reap(work, lot, &transition, reason)?;
            latched = true;
            Ok(())
        })?;
    }
    // No new legs under a kill: a holding revision's waiting ones are dropped (D3).
    if engaged {
        super::zone::drop_revise(work, lot, "KILL");
    }
    if engaged && (lot.memory.contradicted || !latched) {
        let working: Vec<String> = lot
            .memory
            .buys
            .iter()
            .filter(|(_, track)| track.working())
            .map(|(intent_id, _)| intent_id.clone())
            .collect();
        for intent_id in working {
            want_cancel(work, lot, &intent_id, reason)?;
        }
    }
    Ok(())
}
