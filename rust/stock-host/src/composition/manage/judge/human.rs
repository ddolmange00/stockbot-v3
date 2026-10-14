//! A human protective command for one held lot (preservation map C10.4 `protect_step`): the exit
//! machine on the command — the lot's whole quantity or more protects it (x9f `HUMAN_PROTECT`, a
//! full protective exit), less reduces it (x9p `HUMAN_REDUCE`, a protective sell registered
//! `REDUCE`) — and its one sell through the gate's protective chain (no data gate: a person
//! asked). A lot already leaving under a full exit answers the command with that sell once the
//! lot's books and the session pass (`request_binds_exit`, the effector's bind).
//!
//! # Before the machine (the scheduler, in `protect_step`'s order)
//!
//! An expired command, one already answered (a sell it issued, the exit it was bound to, or for
//! a lot with no share the withdrawal) and a lot gone are not judged.

use stock_data::calendar::{MarketCalendar, SessionState};
use stock_domain::numeric::Price;
use stock_domain::time::Pit4;
use stock_judge::machines::Exit;
use stock_judge::{
    Machine, MachineDecisions, Outcome, RaiseContext, Subject, Verb, decide_batch, settle,
};
use stock_position::ExitReason;

use super::super::{
    Cause, InstrumentGates, Judge, ManageError, ManageGates, ManagedLot, ProtectRequest, Work,
    gates_of, protect_cause,
};
use super::effect::{self, Feed, Issuer, Sell, Under};
use super::lot::LotCtx;
use super::memory::{exit_state, set_exit_state};
use super::request::{SellClass, SellOrigin, SellRequest};
use super::{LotLanes, hold_unjudged, lot_sources, matrix};

/// The command `request` for `lot` (module doc).
pub(in crate::composition::manage) fn human_tick(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    request: &ProtectRequest,
    session: Option<SessionState>,
    gates: &ManageGates,
    at: Pit4,
    calendar: &dyn MarketCalendar,
) -> Result<(), ManageError> {
    let now = at.decision_at_ns();
    if now > request.expires_at_ns
        || lot
            .memory
            .protect_commands
            .contains_key(&request.command_id)
        || lot.state.phase().is_terminal()
    {
        return Ok(());
    }
    let judgment = work.judgment;
    let package = work.package(lot)?;
    let account = gates_of(gates, lot)?;
    let judge = Judge::new(gates, account, lot, session, now, calendar);
    let instrument = account
        .instruments
        .get(lot.instrument())
        .copied()
        .unwrap_or(InstrumentGates::UNKNOWN);

    // ── the exit machine ──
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
            command: Some(request),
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
        let sources = lot_sources(judgment, Exit::ID, "human", &lanes, calendar, now)?;
        let judged = matrix(
            judgment,
            Exit::ID,
            "human",
            std::slice::from_ref(&ctx),
            sources,
            now,
        )?;
        decide_batch(
            &judgment.set().exit,
            &[Subject {
                state: before,
                event: Some("human".to_owned()),
            }],
            &judged.atoms,
        )?
        .into_iter()
        .next()
        .ok_or(ManageError::Internal("an exit decision for no lot"))?
    };
    hold_unjudged(work, lot, protect_cause(request, lot), &decided);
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
    if let Some((row, action)) = settled.effects.first() {
        return Err(ManageError::Judgment(format!(
            "{row}: `{}` is not acted on a human command",
            action.verb.spelling()
        )));
    }
    let Some(planned) = settled.sell else {
        return Ok(());
    };
    // Full or partial, a person's sell takes the protective chain (map C10.4, M2).
    let qty = match planned.action.verb {
        Verb::SellProtective => None,
        Verb::SellReduce => Some(request.quantity),
        other => {
            return Err(ManageError::Judgment(format!(
                "{}: `{}` is not a sell of a human command",
                planned.row,
                other.spelling()
            )));
        }
    };
    let code = planned
        .code
        .as_deref()
        .ok_or(ManageError::Internal("a sell row without its code"))?;
    let sell = Sell {
        request: SellRequest {
            cause: Cause::from_code(code)?,
            class: SellClass::Protective,
            human: true,
            qty,
            origin: SellOrigin::Decided,
        },
        reason: ExitReason::Protective,
        feed: Feed::None,
        early: false,
        price: None,
        structure_low: None,
        facts: Vec::new(),
        source_seq: 0,
        details: Vec::new(),
        issuer: Issuer::Human(request.command_id.clone()),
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
