//! An extended session's observation for one held lot (preservation map A.5 `ext_step`, 정민님
//! 결정 ⑦, D6, D7): the extended machine on the session's low — the ATR it needs (e1), a session
//! no order session spells (e2), a breach the account cannot order in (e4: held, the deadline not
//! armed, judged again on the first regular print — `mark`), a breach it can (e3: the protective
//! sell, the gate holding it while the session's window is closed) — and the exit machine's
//! deadline sell on a breach of the session (x2e, `fallback_in`: the reducer's own fallback in
//! that session). Both through compose, the one sell through the gate.
//!
//! The low is the feature layer's (`ext_low_session`, `ext_low_ns` over the session's minutes the
//! runner hands — `stock_features::ExtendedTape`); the breach line is the lot's stop less
//! ⌈0.3 · its entry ATR⌉ (`ext_breach_line`). A session that printed nothing decides and records
//! nothing.
//!
//! # Before the machines (the scheduler, in `ext_step`'s order)
//!
//! 1. A lot gone, leaving or holding nothing is not judged.
//! 2. A lot frozen on a contradiction or in unknown recovery records the hold once an episode.
//! 3. Only a SWING lot is judged; a low with no stop, or off the stop's grid, is the lot's
//!    contract error.

use stock_data::calendar::MarketCalendar;
use stock_domain::numeric::Price;
use stock_domain::quality::Quality;
use stock_domain::time::Pit4;
use stock_features::DecisionPrice;
use stock_judge::machines::{Exit, Extended};
use stock_judge::{
    Machine, MachineDecisions, Outcome, RaiseContext, Subject, Verb, decide_batch, settle,
};
use stock_position::{ExitReason, PositionPhase};
use stock_runtime::event::EventId;

use super::super::{
    Cause, EXT_BREACH_ATR_PPM, ExtendedMark, Grid, HoldReason, InstrumentGates, Judge, ManageError,
    ManageGates, ManagedLot, Work, ext_session_of, gates_of, hold, hold_with, tape_error,
};
use super::effect::{self, Feed, Sell, Under, hold_reason};
use super::lot::{ExtFacts, LotCtx};
use super::memory::{exit_state, extended_state, set_exit_state, set_extended_state};
use super::request::{SellClass, SellOrigin, SellRequest};
use super::{LotLanes, lot_sources, matrix};

/// The extended session of `mark` for `lot` (module doc).
pub(in crate::composition::manage) fn ext_tick(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    mark: &ExtendedMark<'_>,
    calendar: &dyn MarketCalendar,
    gates: &ManageGates,
    at: Pit4,
) -> Result<(), ManageError> {
    if matches!(
        lot.state.phase(),
        PositionPhase::Closed | PositionPhase::Exiting
    ) || lot.state.qty().raw() <= 0
    {
        return Ok(());
    }
    let judgment = work.judgment;
    let now = at.decision_at_ns();
    let account = gates_of(gates, lot)?;
    if lot.memory.contradicted {
        hold(work, lot, Cause::Lattice, HoldReason::LotContradiction);
        return Ok(());
    }
    if lot.state.phase() == PositionPhase::UnknownRecovery {
        hold(work, lot, Cause::Lattice, HoldReason::UnknownRecovery);
        return Ok(());
    }
    let package = work.package(lot)?;
    if !matches!(package.grid, Grid::Swing(_)) {
        return Ok(());
    }
    let instrument = account
        .instruments
        .get(lot.instrument())
        .copied()
        .unwrap_or(InstrumentGates::UNKNOWN);
    let session = ext_session_of(mark.session_kind);
    let facts = ExtFacts {
        kind: mark.session_kind,
        session,
        orders: account.extended_orders,
    };
    // D-7: the extended session's matching is its broker window, for an account that orders in
    // it; each session its own (KRX's and NXT's after-markets overlap from 16:00).
    let window_open = account.extended_orders
        && session.is_some_and(|session| {
            mark.window
                .is_some_and(|window| window.session == session && window.contains(now))
        });
    let judge = Judge::new(gates, account, lot, None, now, calendar);
    let mut context = judge.context();
    if let Some(session) = session {
        context.session = session;
    }
    context.matching = window_open;

    // ── the machines ──
    let exit_before = exit_state(lot);
    let extended_before = extended_state(lot);
    let (exit_decided, extended_decided, low) = {
        let ctx = LotCtx {
            lot,
            package,
            instrument: &instrument,
            price: None,
            suspected: false,
            bar: None,
            close: None,
            ext: Some(&facts),
            now,
        };
        let lanes = LotLanes {
            lot,
            view: None,
            bars: None,
            trigger_tf: package.trigger_tf,
            market_event_ns: instrument.market_event_ns,
            extended: Some((mark.session_kind, mark.tape)),
        };
        let judged = |machine: &'static str| {
            let sources = lot_sources(judgment, machine, "ext", &lanes, calendar, now)?;
            matrix(
                judgment,
                machine,
                "ext",
                std::slice::from_ref(&ctx),
                sources,
                now,
            )
        };
        let exit_judged = judged(Exit::ID)?;
        let extended_judged = judged(Extended::ID)?;
        let row = extended_judged.row(0);
        let low = row
            .number("ext_low_session")
            .zip(row.number("ext_low_ns"))
            .map(|(price, at_ns)| (price, at_ns.raw()));
        let event = Some("ext".to_owned());
        let exit_decided = decide_batch(
            &judgment.set().exit,
            &[Subject {
                state: exit_before,
                event: event.clone(),
            }],
            &exit_judged.atoms,
        )?
        .into_iter()
        .next()
        .ok_or(ManageError::Internal("an exit decision for no lot"))?;
        let extended_decided = decide_batch(
            &judgment.set().extended,
            &[Subject {
                state: extended_before,
                event,
            }],
            &extended_judged.atoms,
        )?
        .into_iter()
        .next()
        .ok_or(ManageError::Internal("an extended decision for no lot"))?;
        (exit_decided, extended_decided, low)
    };
    let stop = lot.state.stop();
    if let Some((price, _)) = low {
        let stop = stop.ok_or_else(|| lot.contract("a SWING lot without a stop"))?;
        if price.scale() != stop.scale() {
            return Err(lot.off_grid(format!(
                "an extended low at scale {} is not on its price grid (scale {})",
                price.scale(),
                stop.scale()
            )));
        }
    }
    for (machine, chain, independent) in [
        (
            Exit::ID,
            &exit_decided.chain,
            &exit_decided.independent_unjudged,
        ),
        (
            Extended::ID,
            &extended_decided.chain,
            &extended_decided.independent_unjudged,
        ),
    ] {
        let mut unjudged = Vec::new();
        if let Outcome::Unjudged { row, atoms } = chain {
            unjudged.push((row.clone(), atoms.clone()));
        }
        unjudged.extend(independent.iter().cloned());
        for (row, atoms) in &unjudged {
            let detail = atoms
                .iter()
                .map(|atom| format!("{}={}", atom.atom, atom.causes.join("+")))
                .collect::<Vec<_>>()
                .join(",");
            hold_with(
                work,
                lot,
                Cause::AfterHoursBreach,
                HoldReason::Unjudged,
                Some(format!("{machine}.{row}: {detail}")),
            );
        }
    }
    if let Outcome::Decided(decision) = &exit_decided.chain
        && decision.next != exit_before
    {
        set_exit_state(lot, decision.next);
    }
    if let Outcome::Decided(decision) = &extended_decided.chain
        && decision.next != extended_before
    {
        set_extended_state(lot, decision.next);
    }
    let machines = [
        MachineDecisions::of(&exit_decided, exit_before),
        MachineDecisions::of(&extended_decided, extended_before),
    ];
    let no_level = |_: &str| -> Option<Price> { None };
    let as_is = |level: Price| -> Option<Price> { Some(level) };
    let settled = settle(
        &judgment.set().compose,
        &machines,
        &RaiseContext {
            mark: None,
            stop,
            level: &no_level,
            align: &as_is,
            filter_each: true,
        },
    )?;

    // What a hold or a sale of this session names (`ext_step`'s texts).
    let date = mark.session_date;
    let kind = mark.session_kind;
    let evidence = low.map(|(price, at_ns)| {
        format!(
            "{kind} {date}: low {} at {at_ns} under stop {} - {} ppm of ATR {}",
            price.raw(),
            stop.map_or(0, |stop| stop.raw()),
            EXT_BREACH_ATR_PPM,
            lot.memory.atr_at_entry.map_or(0, |atr| atr.raw()),
        )
    });
    let evidence = evidence.unwrap_or_else(|| format!("{kind} {date}"));
    let session_code = session.map_or(kind, |session| session.code());
    let closed = if account.extended_orders {
        format!("{evidence}; no broker window for {session_code} now")
    } else {
        format!(
            "{evidence}; the account's venue takes no {session_code} order (KIS 모의투자: \
             시간외매매 불가) — the next regular session answers"
        )
    };
    for (row, action) in &settled.effects {
        let code = action.args.first().map_or("", String::as_str);
        let reason = match action.verb {
            Verb::Hold => hold_reason(code)?,
            other => {
                return Err(ManageError::Judgment(format!(
                    "{row}: `{}` is not acted on an extended observation",
                    other.spelling()
                )));
            }
        };
        let detail = match reason {
            HoldReason::ExtAtrUnknown => format!("{kind} {date}"),
            HoldReason::NxtNotSupported => format!(
                "{kind} {date}: low {} under the extended threshold — no order session of that \
                 kind",
                low.map_or(0, |(price, _)| price.raw())
            ),
            HoldReason::ExtSessionOrderUnsupported => closed.clone(),
            _ => {
                return Err(ManageError::Judgment(format!(
                    "{row}: `{code}` is no hold of an extended observation"
                )));
            }
        };
        hold_with(work, lot, Cause::AfterHoursBreach, reason, Some(detail));
    }

    let Some(planned) = settled.sell else {
        return Ok(());
    };
    if planned.action.verb != Verb::SellProtective {
        return Err(ManageError::Judgment(format!(
            "{}: `{}` is not a sell of an extended observation",
            planned.row,
            planned.action.verb.spelling()
        )));
    }
    let code = planned
        .code
        .as_deref()
        .ok_or(ManageError::Internal("a sell row without its code"))?;
    let Some((price, at_ns)) = low else {
        return Err(ManageError::Internal("an extended sell without its low"));
    };
    let fact = EventId::new(format!(
        "ext:{kind}:{}:{date}:{at_ns}:{}",
        mark.instrument,
        mark.generation.unwrap_or_default()
    ))
    .map_err(tape_error)?;
    // The deadline's sell names the breach that armed it, then this one (`fallback_in`).
    let fallback = planned.row.machine == Exit::ID;
    let read = if fallback {
        let mut facts = lot.memory.breach_facts.clone();
        if !facts.contains(&fact) {
            facts.push(fact);
        }
        facts
    } else {
        vec![fact]
    };
    let sell = Sell {
        request: SellRequest {
            cause: Cause::from_code(code)?,
            class: SellClass::Protective,
            human: false,
            qty: None,
            origin: if fallback {
                SellOrigin::Fallback
            } else {
                SellOrigin::Decided
            },
        },
        reason: ExitReason::Protective,
        feed: if fallback { Feed::None } else { Feed::Extended },
        early: false,
        price: Some(DecisionPrice {
            price,
            quality: Quality::Healthy,
            observed_ns: at_ns,
        }),
        structure_low: None,
        facts: read,
        source_seq: 0,
        details: vec![(HoldReason::ExtSessionOrderUnsupported, closed)],
    };
    let under = Under {
        gates,
        account,
        instrument: &instrument,
        session: None,
        calendar,
        now,
        manage_ok: judge.session_ok,
        matching_ok: window_open,
        context,
    };
    effect::sell(work, lot, judgment, &sell, &under).map(|_| ())
}
