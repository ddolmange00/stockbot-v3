//! The engine clock for one held lot (preservation map A.4 `clock_step`): its protection
//! deadline passed — the exit machine on the clock (x2, the reducer's own fallback) — or, before
//! it, a protective sell the venue refused `STALE_POSITION_REVISION` issued again
//! (`reissue_step`: the refused sell's cause, the protective gates; a lot leaving or gone has
//! nothing left to re-issue). Both go through the gate as a protective request; no print is read
//! or fed.

use stock_data::calendar::{MarketCalendar, SessionState};
use stock_domain::numeric::Price;
use stock_judge::machines::Exit;
use stock_judge::{
    Machine, MachineDecisions, Outcome, RaiseContext, Subject, Verb, decide_batch, settle,
};
use stock_position::{ExitReason, PositionPhase};
use stock_runtime::event::EventId;

use super::super::{
    Cause, InstrumentGates, Judge, ManageError, ManageGates, ManagedLot, Work, deadline_passed,
    gates_of, tape_error,
};
use super::effect::{self, Feed, Issuer, Sell, Under};
use super::lot::LotCtx;
use super::memory::{exit_state, set_exit_state};
use super::request::{SellClass, SellOrigin, SellRequest};
use super::{LotLanes, lot_sources, matrix};

/// The clock for `lot` at `now` (module doc).
pub(in crate::composition::manage) fn clock_tick(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    gates: &ManageGates,
    session: Option<SessionState>,
    now: i64,
    calendar: &dyn MarketCalendar,
) -> Result<(), ManageError> {
    let judgment = work.judgment;
    let package = work.package(lot)?;
    let account = gates_of(gates, lot)?;
    let judge = Judge::new(gates, account, lot, session, now, calendar);
    let instrument = account
        .instruments
        .get(lot.instrument())
        .copied()
        .unwrap_or(InstrumentGates::UNKNOWN);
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
    let protective = |cause: Cause, origin: SellOrigin, facts: Vec<EventId>| Sell {
        request: SellRequest {
            cause,
            class: SellClass::Protective,
            human: false,
            qty: None,
            origin,
        },
        reason: ExitReason::Protective,
        feed: Feed::None,
        early: false,
        price: None,
        structure_low: None,
        facts,
        source_seq: 0,
        details: Vec::new(),
        issuer: Issuer::Machine,
    };

    if !deadline_passed(lot, now) {
        let Some(reissue) = lot.memory.reissue.clone() else {
            return Ok(());
        };
        if matches!(
            lot.state.phase(),
            PositionPhase::Closed | PositionPhase::Exiting
        ) || lot.state.qty().raw() <= 0
        {
            lot.memory.reissue = None;
            return Ok(());
        }
        let fact = EventId::new(format!("refused:{}", reissue.refused)).map_err(tape_error)?;
        let sell = protective(reissue.cause, SellOrigin::Reissue, vec![fact]);
        if effect::sell(work, lot, judgment, &sell, &under)? {
            lot.memory.reissue = None;
        }
        return Ok(());
    }

    // The deadline passed: the exit machine on the clock.
    let before = exit_state(lot);
    let decided = {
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
            invalidated: None,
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
        let sources = lot_sources(judgment, Exit::ID, "clock", &lanes, calendar, now)?;
        let judged = matrix(
            judgment,
            Exit::ID,
            "clock",
            std::slice::from_ref(&ctx),
            sources,
            now,
        )?;
        decide_batch(
            &judgment.set().exit,
            &[Subject {
                state: before,
                event: Some("clock".to_owned()),
            }],
            &judged.atoms,
        )?
        .into_iter()
        .next()
        .ok_or(ManageError::Internal("an exit decision for no lot"))?
    };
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
            mark: None,
            stop: lot.state.stop(),
            level: &no_level,
            align: &as_is,
            filter_each: true,
        },
    )?;
    let Some(planned) = settled.sell else {
        return Ok(());
    };
    if planned.action.verb != Verb::SellProtective {
        return Err(ManageError::Judgment(format!(
            "{}: `{}` is not a sell of the clock",
            planned.row,
            planned.action.verb.spelling()
        )));
    }
    let code = planned
        .code
        .as_deref()
        .ok_or(ManageError::Internal("a sell row without its code"))?;
    let sell = protective(
        Cause::from_code(code)?,
        SellOrigin::Fallback,
        lot.memory.breach_facts.clone(),
    );
    effect::sell(work, lot, judgment, &sell, &under).map(|_| ())
}
