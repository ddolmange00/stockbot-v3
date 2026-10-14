//! A print for one held lot (preservation map A.3 `mark_step`, and `ladder_mark_step`'s exit
//! retries `retry_x_exit` · `retry_invalidation_exit`): the exit machine on the print — the
//! deadline's fallback (x2), the stop breach (x3), a starter's invalidation exit (x6, x6r), a
//! decided EXIT_BY_AVG tried again (x8) — and its one sell through the gate.
//!
//! # Before the machine (the scheduler and the observe step, in `mark_step`'s order)
//!
//! 1. A lot gone is not judged.
//! 2. A lot that holds shares and is not leaving: frozen on a contradiction or in unknown
//!    recovery, it records the hold once an episode and nothing is judged (map M2); a SWING lot
//!    with no stop, or a print off its grid, is the lot's contract error.
//! 3. A print of the old basis (LIVE-12) is read by no machine of the lot (map M5).
//! 4. Observe (a SWING lot holding shares): the LIVE-12 3b suspicion — a suspected print holds
//!    `CORPORATE_ACTION_SUSPECTED` and the stop-breach rows read it (`price_suspected`) — then
//!    the focus watch on an actionable print in the manage window, then the session count of a
//!    breach in the matching window that the deadline has not overtaken.

use stock_data::calendar::MarketCalendar;
use stock_domain::numeric::Price;
use stock_domain::time::Pit4;
use stock_features::DecisionPrice;
use stock_judge::machines::Exit;
use stock_judge::{
    Machine, MachineDecisions, Outcome, RaiseContext, Subject, Verb, decide_batch, settle,
};
use stock_position::policies::focus::Observation;
use stock_position::{ExitReason, PositionPhase, Rule};

use super::super::{
    Cause, Grid, HoldReason, InstrumentGates, Judge, ManageError, ManageGates, ManagedLot, Mark,
    Work, actionable, before_rebase, deadline_passed, fact_event_id, gates_of, hold, hold_with,
    note_session, observe_focus, suspect_unrebased, tape_error,
};
use super::effect::{self, Feed, Sell, Under};
use super::lot::LotCtx;
use super::memory::{exit_state, set_exit_state};
use super::request::{SellClass, SellRequest};
use super::{LotLanes, lot_sources, matrix};

/// The exit machine on `mark` for `lot`, and its sell (module doc).
pub(in crate::composition::manage) fn mark_tick(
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
    let holding = lot.state.qty().raw() > 0 && lot.state.phase() != PositionPhase::Exiting;
    let swing = match &package.grid {
        Grid::Swing(params) => Some(&**params),
        Grid::Accumulate => None,
    };
    if holding {
        if lot.memory.contradicted {
            hold(work, lot, Cause::Lattice, HoldReason::LotContradiction);
            return Ok(());
        }
        if lot.state.phase() == PositionPhase::UnknownRecovery {
            hold(work, lot, Cause::Lattice, HoldReason::UnknownRecovery);
            return Ok(());
        }
        if swing.is_some() {
            if lot.state.stop().is_none() {
                return Err(lot.contract("a SWING lot without a stop"));
            }
            if mark.price.scale() != lot.state.avg_price().scale() {
                return Err(lot.off_grid(format!(
                    "a mark at scale {} is not on its price grid (scale {})",
                    mark.price.scale(),
                    lot.state.avg_price().scale()
                )));
            }
        }
    }
    if before_rebase(lot, mark.fact.occurred_at_ns) {
        return Ok(());
    }
    let judge = Judge::new(gates, account, lot, mark.session, now, calendar).at_price(mark.price);
    let mut suspected = false;
    if holding && let Some(params) = swing {
        suspected = suspect_unrebased(work, lot, account, mark.price, now);
        if !suspected {
            if let Some(focus) = &package.focus
                && judge.session_ok
                && actionable(mark.fact.quality)
            {
                observe_focus(work, lot, focus, params, mark.price, Observation::Mark, now)?;
            }
            if !deadline_passed(lot, now)
                && lot
                    .state
                    .stop()
                    .is_some_and(|stop| mark.price.raw() <= stop.raw())
                && judge.matching_ok
            {
                note_session(lot, calendar, now, package.invalidation.is_some());
            }
        }
    }

    // ── the exit machine ──
    let instrument = account
        .instruments
        .get(lot.instrument())
        .copied()
        .unwrap_or(InstrumentGates::UNKNOWN);
    let price = DecisionPrice {
        price: mark.price,
        quality: mark.fact.quality,
        observed_ns: mark.fact.occurred_at_ns,
    };
    let before = exit_state(lot);
    let decisions = {
        let ctx = LotCtx {
            lot,
            package,
            instrument: &instrument,
            price: Some(price),
            suspected,
            bar: None,
            close: None,
            now,
        };
        let lanes = LotLanes {
            lot,
            view: None,
            bars: None,
            trigger_tf: package.trigger_tf,
            market_event_ns: instrument.market_event_ns,
        };
        let sources = lot_sources(judgment, Exit::ID, "mark", &lanes, calendar, now)?;
        let judged = matrix(
            judgment,
            Exit::ID,
            "mark",
            std::slice::from_ref(&ctx),
            sources,
            now,
        )?;
        decide_batch(
            &judgment.set().exit,
            &[Subject {
                state: before,
                event: Some("mark".to_owned()),
            }],
            &judged.atoms,
        )?
    };
    let decided = decisions
        .into_iter()
        .next()
        .ok_or(ManageError::Internal("an exit decision for no lot"))?;
    let mut unjudged = Vec::new();
    if let Outcome::Unjudged { row, atoms } = &decided.chain {
        unjudged.push((row.clone(), atoms.clone()));
    }
    unjudged.extend(decided.independent_unjudged.iter().cloned());
    for (row, atoms) in &unjudged {
        let detail = atoms
            .iter()
            .map(|atom| format!("{}={}", atom.atom, atom.causes.join("+")))
            .collect::<Vec<_>>()
            .join(",");
        hold_with(
            work,
            lot,
            Cause::Lattice,
            HoldReason::Unjudged,
            Some(format!("{}.{row}: {detail}", Exit::ID)),
        );
    }
    if let Outcome::Decided(decision) = &decided.chain
        && decision.next != before
    {
        set_exit_state(lot, decision.next);
    }
    let machines = [MachineDecisions::of(&decided, before)];
    let no_level = |_: &str| -> Option<Price> { None };
    let as_is = |level: Price| -> Option<Price> { Some(level) };
    let settled = settle(
        &judgment.set().compose,
        &machines,
        &RaiseContext {
            mark: Some(mark.price),
            stop: lot.state.stop(),
            level: &no_level,
            align: &as_is,
            filter_each: true,
        },
    )?;
    if let Some((row, action)) = settled.effects.first() {
        return Err(ManageError::Judgment(format!(
            "{row}: `{}` is not acted on a print",
            action.verb.spelling()
        )));
    }
    let Some(planned) = settled.sell else {
        return Ok(());
    };
    let code = planned
        .code
        .as_deref()
        .ok_or(ManageError::Internal("a sell row without its code"))?;
    let cause = Cause::from_code(code)?;
    let reason_word = planned.action.args.first().map(String::as_str);
    let (class, reason) = match planned.action.verb {
        Verb::SellProtective => (SellClass::Protective, ExitReason::Protective),
        Verb::SellDiscretionary => (
            SellClass::Discretionary,
            match reason_word {
                Some("TAKE_PROFIT") => ExitReason::TakeProfit,
                Some("BY_AVG") if cause == Cause::ExitByAvgTakeProfit => ExitReason::TakeProfit,
                _ => ExitReason::ThesisInvalidated,
            },
        ),
        other => {
            return Err(ManageError::Judgment(format!(
                "{}: `{}` is not a sell of a print",
                planned.row,
                other.spelling()
            )));
        }
    };
    let (feed, early) = match cause {
        Cause::Rule(Rule::ProtectiveStop) => (Feed::Once, false),
        Cause::ExitByAvgStopLoss | Cause::ExitByAvgTakeProfit => (Feed::Always, true),
        _ => (Feed::None, false),
    };
    let (facts, source_seq) = match cause {
        Cause::ProtectionDeadline => (lot.memory.breach_facts.clone(), 0),
        Cause::ThesisInvalidated => (vec![fact_event_id(mark.fact).map_err(tape_error)?], 0),
        _ => (
            vec![fact_event_id(mark.fact).map_err(tape_error)?],
            mark.delivery_seq,
        ),
    };
    let sell = Sell {
        request: SellRequest {
            cause,
            class,
            human: false,
            qty: None,
        },
        reason,
        feed,
        early,
        clock: cause == Cause::ProtectionDeadline,
        price: Some(price),
        structure_low: None,
        facts,
        source_seq,
    };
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
    effect::sell(work, lot, judgment, &sell, &under).map(|_| ())
}
