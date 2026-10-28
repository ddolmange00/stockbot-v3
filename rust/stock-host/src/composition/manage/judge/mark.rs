//! A print for one held lot (preservation map A.3 `mark_step`, and `ladder_mark_step`'s exit
//! retries `retry_x_exit` · `retry_invalidation_exit`): the exit machine on the print — the
//! deadline's fallback (x2), the stop breach (x3), a starter's invalidation exit (x6), a
//! decided EXIT_BY_AVG tried again (x8) — and its one sell through the gate. A lot whose extended
//! session's breach its account could not order in (D6, `BreachedUnorderable`) is judged again on
//! the first regular print that can match, not suspected: at or under the stop x3 sells on it
//! (e5), above it the breach is recorded recovered (e6).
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
use stock_judge::machines::{Exit, Extended, ExtendedState, Tp1, Tp1State};
use stock_judge::{Machine, MachineDecisions, Outcome, RaiseContext, Subject, Verb, settle};
use stock_position::policies::focus::Observation;
use stock_position::{ExitReason, PositionPhase, Rule};

use super::super::{
    Cause, Decision, Grid, HoldReason, InstrumentGates, Judge, ManageError, ManageGates,
    ManageOutput, ManagedLot, Mark, Work, actionable, before_rebase, deadline_passed,
    fact_event_id, gates_of, hold, note_guard_covers, note_session, observation, observe_focus,
    reduce, suspect_unrebased, tape_error, withdraw_invalidated_entry, withdraw_zone_legs,
};
use super::effect::{self, Feed, Issuer, Raise, Sell, Under};
use super::lot::LotCtx;
use super::memory::{
    exit_state, extended_state, set_exit_state, set_extended_state, set_tp1_state, tp1_state,
};
use super::request::{SellClass, SellOrigin, SellRequest};
use super::{LotLanes, decide_lot, hold_unjudged, lot_sources, matrix};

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
    // G3 8th audit A-1 F-A (lead 10-19): a frozen lot's print decides its protective sell alone —
    // the exit table runs, and anything but a protective sell is held as before.
    let frozen = holding && lot.memory.contradicted;
    if holding {
        if frozen {
            defer_tp1_touch(work, lot, mark, "LOT_CONTRADICTED")?;
        }
        if lot.state.phase() == PositionPhase::UnknownRecovery {
            if !frozen {
                defer_tp1_touch(work, lot, mark, "UNKNOWN_RECOVERY")?;
            }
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
    // FIX-1021 A3: a resting entry that bought nothing yet is withdrawn at its hard stop.
    if !holding && withdraw_invalidated_entry(work, lot, mark.price)? {
        return Ok(());
    }
    if holding {
        note_guard_covers(work, lot);
    }
    let judge = Judge::new(account, lot, mark.session, now, calendar).at_price(mark.price);
    let mut suspected = false;
    if holding && let Some(params) = swing {
        suspected = suspect_unrebased(work, lot, account, mark.price, now);
        if !suspected {
            if let Some(focus) = &package.focus
                && !frozen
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
    let extended_before = extended_state(lot);
    let reopen = holding
        && !suspected
        && judge.matching_ok
        && extended_before == ExtendedState::BreachedUnorderable;
    let (decided, reopened) = {
        let ctx = LotCtx {
            lot,
            package,
            instrument: &instrument,
            price: Some(price),
            suspected,
            bar: None,
            close: None,
            ext: None,
            command: None,
            invalidated: None,
            kill: None,
            now,
        };
        let lanes = LotLanes {
            lot,
            view: None,
            bars: None,
            trigger_tf: package.trigger_tf,
            sources: &account.sources,
            extended: None,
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
        let decided = decide_lot(
            &work.traces,
            lot,
            &judgment.set().exit,
            Subject {
                state: before,
                event: Some("mark".to_owned()),
            },
            &judged.atoms,
            now,
        )?;
        let reopened = if reopen {
            const EVENT: &str = "first_regular_mark";
            let sources = lot_sources(judgment, Extended::ID, EVENT, &lanes, calendar, now)?;
            let judged = matrix(
                judgment,
                Extended::ID,
                EVENT,
                std::slice::from_ref(&ctx),
                sources,
                now,
            )?;
            Some(decide_lot(
                &work.traces,
                lot,
                &judgment.set().extended,
                Subject {
                    state: extended_before,
                    event: Some(EVENT.to_owned()),
                },
                &judged.atoms,
                now,
            )?)
        } else {
            None
        };
        (decided, reopened)
    };
    hold_unjudged(work, lot, Cause::Lattice, &decided);
    if let Some(reopened) = &reopened {
        hold_unjudged(work, lot, Cause::Lattice, reopened);
    }
    if let Outcome::Decided(decision) = &decided.chain
        && decision.next != before
    {
        set_exit_state(lot, decision.next);
    }
    let mut machines = vec![MachineDecisions::of(&decided, before)];
    if let Some(reopened) = &reopened {
        if let Outcome::Decided(decision) = &reopened.chain
            && decision.next != extended_before
        {
            set_extended_state(lot, decision.next);
        }
        machines.push(MachineDecisions::of(reopened, extended_before));
    }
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
        },
    )?;
    if frozen
        && !settled.sell.as_ref().is_some_and(|planned| {
            matches!(planned.action.verb, Verb::SellProtective | Verb::SellGuard)
        })
    {
        // Nothing but protection moves a frozen lot: its machines stay where they were.
        set_exit_state(lot, before);
        set_extended_state(lot, extended_before);
        hold(work, lot, Cause::Lattice, HoldReason::LotContradiction);
        return Ok(());
    }
    for (row, action) in &settled.effects {
        match action.verb {
            // e6: the breach the account could not order in, recovered at the open (D6).
            Verb::Record => work.output(ManageOutput::Recorded {
                position_id: lot.position_id.clone(),
                cause: Cause::AfterHoursBreach,
                code: action.args.first().cloned().unwrap_or_default(),
                detail: Some(format!(
                    "the first regular print {} at {} over the stop {}",
                    mark.price.raw(),
                    mark.fact.occurred_at_ns,
                    lot.state.stop().map_or(0, |stop| stop.raw())
                )),
                intent_id: None,
            }),
            other => {
                return Err(ManageError::Judgment(format!(
                    "{row}: `{}` is not acted on a print",
                    other.spelling()
                )));
            }
        }
    }
    let Some(planned) = settled.sell else {
        // FLOW-1018 §1-7: no exit on the print — the TP1 machine's turn.
        if holding && !suspected {
            tp1_tick(
                work,
                lot,
                (package, &instrument, account, gates),
                (mark, price),
                calendar,
                now,
            )?;
        }
        return Ok(());
    };
    // FLOW-1018 §1-7 (G2 audit MED-2): an exit chose this print — a touch of TP1 on it is not
    // lost: deferred, recorded, its guard set on the first print nothing blocks it (a frozen lot's
    // was deferred above).
    if holding && !suspected && !frozen {
        defer_tp1_touch(work, lot, mark, "EXIT_DECIDED")?;
    }
    let code = planned
        .code
        .as_deref()
        .ok_or(ManageError::Internal("a sell row without its code"))?;
    let cause = Cause::from_code(code)?;
    let reason_word = planned.action.args.first().map(String::as_str);
    let (class, reason) = match planned.action.verb {
        Verb::SellProtective | Verb::SellGuard => (SellClass::Protective, ExitReason::Protective),
        Verb::SellDiscretionary => (
            SellClass::Discretionary,
            match reason_word {
                // G2 M12: a day lot's band rejection leaves under its average too — no profit.
                Some("TAKE_PROFIT")
                    if cause == Cause::BandRejectTakeProfit
                        && price.price.raw() < lot.state.avg_price().raw() =>
                {
                    ExitReason::ThesisInvalidated
                }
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
        Cause::Rule(Rule::ProtectiveStop) | Cause::Tp1GuardStop | Cause::HumanStopLine => {
            (Feed::Once, false)
        }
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
    // FLOW-1018 §1-7: the guard's stop sells the guarded shares, a protective partial sell; a
    // person's higher stop line (x3h, owner ticket design 2026-10-19) the shares of the lines the
    // print reached.
    let qty = match (planned.action.verb, cause) {
        (Verb::SellGuard, Cause::HumanStopLine) => Some(stock_domain::numeric::Qty::new(
            super::super::stop_line_sale_qty(&lot.memory, &lot.state, price.price),
            lot.state.qty().scale(),
        )?),
        (Verb::SellGuard, _) => Some(
            lot.state
                .tp1_guard()
                .ok_or(ManageError::Internal("a guard's sale without its guard"))?
                .qty(),
        ),
        _ => None,
    };
    let sell = Sell {
        request: SellRequest {
            cause,
            class,
            human: false,
            qty,
            origin: if cause == Cause::ProtectionDeadline {
                SellOrigin::Fallback
            } else {
                SellOrigin::Decided
            },
        },
        reason,
        feed,
        early,
        price: Some(price),
        structure_low: None,
        facts,
        source_seq,
        details: Vec::new(),
        issuer: Issuer::Machine,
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

/// FLOW-1018 §1-7: the `pm.tp1` machine on a print of a held playbook lot whose TP lines are
/// drawn and whose guard is not set yet (`Set`, `Deferred`): the touch sets the guard — half the
/// shares, at `TP1 − ⌈0.3·D⌉` (the reducer's `Tp1GuardSet`) — and withdraws the legs; a touch
/// while a sale or a buy works is recorded with what blocks it and retried on each print; fewer
/// than two shares waives it. A refusal of the reducer is recorded as a deferral, never dropped.
#[allow(clippy::too_many_lines)]
fn tp1_tick(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    (package, instrument, account, gates): (
        &super::super::PmPackage,
        &InstrumentGates,
        &super::super::AccountGates,
        &ManageGates,
    ),
    (mark, price): (&Mark<'_>, DecisionPrice),
    calendar: &dyn MarketCalendar,
    now: i64,
) -> Result<(), ManageError> {
    use stock_strategy::playbook::tp1::Tp1Mark;
    let mut before = tp1_state(lot)?;
    // G2 safety audit 2 LOW ⑥: the TP1 line's sale ended and the lot still holds shares (no
    // line sale working, not leaving): asked again — Deferred, so this print raises the line
    // or sells again.
    // A person's cancel of that sale holds it for the session (lead decision 10-18).
    if before == Tp1State::Lined
        && line_sale_ended(lot)
        && !super::super::profile::person_hold_today(lot, now)
    {
        if let Some(tp) = lot.memory.tp.as_mut() {
            tp.line_sale = false;
        }
        set_tp1_state(lot, Tp1State::Deferred);
        work.output(ManageOutput::Recorded {
            position_id: lot.position_id.clone(),
            cause: Cause::Tp1(Tp1Mark::LineSellRetry),
            code: Tp1Mark::LineSellRetry.code().to_owned(),
            detail: Some(format!(
                "the TP1 line's sale ended with {} shares held: asked again",
                lot.state.qty().raw()
            )),
            intent_id: None,
        });
        before = Tp1State::Deferred;
    }
    if !matches!(before, Tp1State::Set | Tp1State::Deferred) {
        return Ok(());
    }
    // G2 audit LOW-1: the reducer holds a guard the machine's state has not caught up with (the
    // sidecar and the position are two writes): the machine follows the guard.
    if lot.state.tp1_guard().is_some() {
        set_tp1_state(lot, Tp1State::Guarded);
        return Ok(());
    }
    let judgment = work.judgment;
    let judge = Judge::new(account, lot, mark.session, now, calendar).at_price(mark.price);
    let decided = {
        let ctx = LotCtx {
            lot,
            package,
            instrument,
            price: Some(price),
            suspected: false,
            bar: None,
            close: None,
            ext: None,
            command: None,
            invalidated: None,
            kill: None,
            now,
        };
        let lanes = LotLanes {
            lot,
            view: None,
            bars: None,
            trigger_tf: package.trigger_tf,
            sources: &account.sources,
            extended: None,
        };
        let sources = lot_sources(judgment, Tp1::ID, "mark", &lanes, calendar, now)?;
        let judged = matrix(
            judgment,
            Tp1::ID,
            "mark",
            std::slice::from_ref(&ctx),
            sources,
            now,
        )?;
        decide_lot(
            &work.traces,
            lot,
            &judgment.set().tp1,
            Subject {
                state: before,
                event: Some("mark".to_owned()),
            },
            &judged.atoms,
            now,
        )?
    };
    hold_unjudged(work, lot, Cause::Lattice, &decided);
    let Outcome::Decided(decision) = &decided.chain else {
        return Ok(());
    };
    fn record(work: &mut Work<'_>, lot: &ManagedLot, mark: Tp1Mark, detail: String) {
        work.output(ManageOutput::Recorded {
            position_id: lot.position_id.clone(),
            cause: Cause::Tp1(mark),
            code: mark.code().to_owned(),
            detail: Some(detail),
            intent_id: None,
        });
    }
    let mut next = decision.next;
    for action in &decision.actions {
        match action.verb {
            Verb::GuardSet => {
                // G2 audit MED-1(b): a line that cannot be priced waives the guard — recorded,
                // never an error that would freeze the lot's protection.
                let Some(line) = super::levels::tp1_guard_line(lot) else {
                    record(
                        work,
                        lot,
                        Tp1Mark::LineUnknown,
                        "the TP1 guard's line cannot be priced (TP1 less 0.3 D at or under zero)"
                            .to_owned(),
                    );
                    next = Tp1State::Waived;
                    break;
                };
                let qty = stock_domain::numeric::Qty::new(lot.state.qty().raw() / 2, 0)?;
                let link = format!(
                    "pm:{}:{}:{now}",
                    lot.lot_id.as_str(),
                    Tp1Mark::GuardSet.code()
                );
                let ordering = work.key(
                    stock_runtime::queue::PriorityClass::Position,
                    mark.delivery_seq,
                    format!("tp1_guard_set:{}:{now}", lot.lot_id.as_str()),
                )?;
                let event = stock_position::PositionEvent::Tp1GuardSet {
                    ordering,
                    qty,
                    line,
                    link,
                };
                match reduce(
                    lot,
                    &event,
                    stock_domain::quality::Quality::Healthy,
                    &stock_position::HoldPolicy,
                ) {
                    Ok(_) => record(
                        work,
                        lot,
                        Tp1Mark::GuardSet,
                        format!(
                            "{} of {} shares guarded at {} (TP1 {})",
                            qty.raw(),
                            lot.state.qty().raw(),
                            line.raw(),
                            lot.memory
                                .tp
                                .as_ref()
                                .and_then(|tp| tp.tp1)
                                .map_or(0, |tp1| tp1.raw())
                        ),
                    ),
                    Err(refused) => {
                        // Lead requirement 2: never a silent skip — the touch waits, recorded.
                        record(
                            work,
                            lot,
                            Tp1Mark::Deferred,
                            format!("the reducer refused the guard: {refused}"),
                        );
                        next = Tp1State::Deferred;
                    }
                }
            }
            Verb::RaiseStop => {
                // FLOW-1018 §1-7 '구현 10-18 — 프로필' (day): every share's stop to the TP1 line,
                // raise-only, through the gate's raise rows; a line that cannot be priced waives,
                // a raise the gate holds is deferred and asked again on the next print (d1line).
                let line = super::levels::tp1_guard_line(lot)
                    .and_then(|line| stock_position::policies::align_stop(lot.market(), line).ok())
                    .filter(|line| line.scale() == lot.state.avg_price().scale() && line.raw() > 0);
                let Some(to) = line else {
                    record(
                        work,
                        lot,
                        Tp1Mark::LineUnknown,
                        "the TP1 line cannot be priced (TP1 less 0.3 D at or under zero, or off \
                         the lot's grid)"
                            .to_owned(),
                    );
                    next = Tp1State::Waived;
                    break;
                };
                let tp1 = lot
                    .memory
                    .tp
                    .as_ref()
                    .and_then(|tp| tp.tp1)
                    .map_or(0, |tp1| tp1.raw());
                // With the line on the lot's scale and over zero, a held lot (never closed here)
                // and the stop under the line, the reducer's stop update (`on_stop_update`:
                // closed · scale · positive · raise-only, no phase refusal) cannot refuse — a
                // working sale or buy does not hold it.
                if lot.state.stop().is_some_and(|stop| stop.raw() >= to.raw()) {
                    record(
                        work,
                        lot,
                        Tp1Mark::LineSet,
                        format!(
                            "TP1 {tp1} touched at {}: the stop is at or over the line {} already",
                            mark.price.raw(),
                            to.raw()
                        ),
                    );
                    continue;
                }
                let under = Under {
                    gates,
                    account,
                    instrument,
                    session: mark.session,
                    calendar,
                    now,
                    manage_ok: judge.session_ok,
                    matching_ok: judge.matching_ok,
                    context: judge.context(),
                };
                // G2 audits 10-18 (safety LOW 5 · strategy H2): the price is at or under the line
                // already (a deferred raise asked again after the gate let it go, a gap): a stop is
                // never raised at or over the price — the touch's earned profit is taken instead,
                // the whole lot sold as its own take-profit (`PM_TP1_LINE_SELL`); a sale the gate
                // holds is asked again on the next print (Deferred → d1line).
                if price.price.scale() == to.scale() && price.price.raw() <= to.raw() {
                    // Lead decision 10-18: a person cancelled the system's take-profit sale this
                    // session — none is sent again before the next (the stop stands).
                    if super::super::profile::person_hold_today(lot, now) {
                        continue;
                    }
                    // LOW ⑥: under the average the sale is no profit (as M12's rejection).
                    let reason = if price.price.scale() == lot.state.avg_price().scale()
                        && price.price.raw() < lot.state.avg_price().raw()
                    {
                        ExitReason::ThesisInvalidated
                    } else {
                        ExitReason::TakeProfit
                    };
                    let sell = Sell {
                        request: SellRequest {
                            cause: Cause::Tp1(Tp1Mark::LineSell),
                            class: SellClass::Discretionary,
                            human: false,
                            qty: None,
                            origin: SellOrigin::Decided,
                        },
                        reason,
                        feed: Feed::Always,
                        early: false,
                        price: Some(price),
                        structure_low: None,
                        facts: vec![fact_event_id(mark.fact).map_err(tape_error)?],
                        source_seq: mark.delivery_seq,
                        details: Vec::new(),
                        issuer: Issuer::Machine,
                    };
                    let sent = effect::sell(work, lot, judgment, &sell, &under)?;
                    // LOW (safety recheck): recorded when the state moves — the sale sent, or
                    // the first hold — never on every print a gate keeps holding it.
                    if sent || before != Tp1State::Deferred {
                        record(
                            work,
                            lot,
                            Tp1Mark::LineSell,
                            format!(
                                "TP1 {tp1}: the price {} is at or under the line {} — the whole lot sold \
                                 as the take-profit{}",
                                price.price.raw(),
                                to.raw(),
                                if sent {
                                    ""
                                } else {
                                    " (held: asked again on the next print)"
                                }
                            ),
                        );
                    }
                    if sent && let Some(tp) = lot.memory.tp.as_mut() {
                        tp.line_sale = true;
                    }
                    next = if sent {
                        Tp1State::Lined
                    } else {
                        Tp1State::Deferred
                    };
                    continue;
                }
                let raise = Raise {
                    cause: Cause::Tp1(Tp1Mark::LineSet),
                    to,
                    price,
                    structure_low: None,
                    facts: vec![fact_event_id(mark.fact).map_err(tape_error)?],
                    source_seq: mark.delivery_seq,
                    notes: vec![
                        stock_runtime::tape::NumericObservation::new(
                            format!("pm_reason_{}", Tp1Mark::LineSet.code().to_ascii_lowercase()),
                            1,
                            0,
                        )
                        .map_err(tape_error)?,
                        observation("pm_level", to)?,
                    ],
                };
                if effect::raise(work, lot, judgment, &raise, &under)? {
                    record(
                        work,
                        lot,
                        Tp1Mark::LineSet,
                        format!(
                            "TP1 {tp1} touched at {}: every share's stop to the line {}",
                            mark.price.raw(),
                            to.raw()
                        ),
                    );
                } else {
                    // 2026-10-28 (with the raise's room floor, `PM_RAISE_HELD_NO_ROOM`, a day
                    // lot's line raise is held on many prints): recorded when the state moves,
                    // never on every print it stays held — as the line sale above.
                    if before != Tp1State::Deferred {
                        record(
                            work,
                            lot,
                            Tp1Mark::Deferred,
                            format!("the gate held the TP1 line's raise to {}", to.raw()),
                        );
                    }
                    next = Tp1State::Deferred;
                }
            }
            Verb::WithdrawLegs => {
                let decision = Decision {
                    cause: Cause::Tp1(Tp1Mark::LegsWithdrawn),
                    actor: stock_domain::human::ActionActor::Auto,
                    facts: vec![fact_event_id(mark.fact).map_err(tape_error)?],
                    class: stock_runtime::queue::PriorityClass::Position,
                    source_seq: mark.delivery_seq,
                    at_ns: now,
                    account,
                    context: judge.context(),
                };
                withdraw_zone_legs(work, lot, &decision)?;
            }
            Verb::Record => {
                let code = action.args.first().map(String::as_str).unwrap_or_default();
                let mark_of = Tp1Mark::from_code(code).ok_or_else(|| {
                    ManageError::Judgment(format!("pm.tp1: `{code}` is no TP1 record"))
                })?;
                let detail = match mark_of {
                    Tp1Mark::Deferred => format!(
                        "TP1 touched at {} while {}",
                        mark.price.raw(),
                        super::lot::tp1_guard_blocker(lot).unwrap_or("NOTHING")
                    ),
                    _ => format!("TP1 touched at {}", mark.price.raw()),
                };
                record(work, lot, mark_of, detail);
            }
            other => {
                return Err(ManageError::Judgment(format!(
                    "pm.tp1.{}: `{}` is not acted on a print",
                    decision.row,
                    other.spelling()
                )));
            }
        }
    }
    if next != before {
        set_tp1_state(lot, next);
        // FLOW-1018 §1-7 pyramid guard 2: a lot guarded, lined (G2 M8) or waived counts its
        // first add's pullback from here.
        if matches!(next, Tp1State::Guarded | Tp1State::Lined | Tp1State::Waived)
            && let Some(tp) = lot.memory.tp.as_mut()
        {
            tp.pyramid_since_ns = Some(now);
        }
    }
    Ok(())
}

/// G2 safety audit 2 LOW ⑥: a day lot's TP1 line sale went out (the TP memory's `line_sale`)
/// and ended with the lot still holding shares — no line sale working, the lot open.
fn line_sale_ended(lot: &ManagedLot) -> bool {
    use stock_strategy::playbook::tp1::Tp1Mark;
    lot.memory.tp.as_ref().is_some_and(|tp| tp.line_sale)
        && lot.state.qty().raw() > 0
        && !lot.state.phase().is_terminal()
        && !lot
            .memory
            .exits
            .values()
            .any(|ticket| ticket.cause == Cause::Tp1(Tp1Mark::LineSell) && ticket.order.working())
}

/// FLOW-1018 §1-7 (G2 audit MED-2, lead requirement 2): a print at or over TP1 the `pm.tp1`
/// machine does not judge — the lot frozen, in unknown recovery, or an exit chose the print —
/// still counts as the touch: a lot whose lines are drawn and whose guard is not set yet (`Set`)
/// is deferred with why (`PM_TP1_GUARD_DEFERRED`), its guard set on the first print nothing blocks
/// it, wherever the price is then. An unactionable print touches nothing.
fn defer_tp1_touch(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    mark: &Mark<'_>,
    why: &str,
) -> Result<(), ManageError> {
    use stock_strategy::playbook::tp1::Tp1Mark;
    if tp1_state(lot)? != Tp1State::Set || !actionable(mark.fact.quality) {
        return Ok(());
    }
    let Some(tp1) = lot.memory.tp.as_ref().and_then(|tp| tp.tp1) else {
        return Ok(());
    };
    if tp1.scale() != mark.price.scale() || mark.price.raw() < tp1.raw() {
        return Ok(());
    }
    set_tp1_state(lot, Tp1State::Deferred);
    work.output(ManageOutput::Recorded {
        position_id: lot.position_id.clone(),
        cause: Cause::Tp1(Tp1Mark::Deferred),
        code: Tp1Mark::Deferred.code().to_owned(),
        detail: Some(format!(
            "TP1 {} touched at {} while {why}",
            tp1.raw(),
            mark.price.raw()
        )),
        intent_id: None,
    });
    Ok(())
}
