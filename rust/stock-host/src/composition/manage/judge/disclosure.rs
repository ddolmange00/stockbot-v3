//! An instrument's filings for one held lot (preservation map C10.5 `disclosure_step`,
//! `STRATEGY.md` §7-1 ⑤ 악재공시 즉시 전량청산): the exit machine on the filings (x1: the feature
//! layer's `adverse_disclosure` — `stock_strategy::disclosure::exit_trigger_polled` since the
//! lot's entry over the instrument's disclosure input, an unknown never fires) and its one sell
//! through the gate's protective chain (no data gate): a whole-lot protective `MARKET` exit, `AUTO`
//! under the safety class, naming the filing the verdict fired on
//! (`disclosure:<source>:<filing>`), which no block of new risk stops (property 13). Presented on
//! every tick while the lot holds shares and is not leaving, so a sell that ends unfilled is
//! issued again (a refused one after its backoff).
//!
//! FLOW-1018 §1-5: a reduce filing (x1r, the layer's `adverse_reduce_filing` over the filings
//! the lot has not trimmed on) sells a third of the lot — ⌊q/3⌋, a `MARKET` reduce through the
//! gate's reduce class, never the protective chain. The filing is named trimmed
//! (`ManageMemory::adverse_reduced`) once its sale registers, or at once when a third is no
//! share (`ADVERSE_REDUCE_QTY_ZERO`): a reduce a gate holds is asked again on the next tick, and
//! a filing is trimmed on once. An exit filing on the same tick is x1's, ranked first.

use chrono::Datelike;
use stock_data::calendar::{MarketCalendar, SessionState};
use stock_domain::numeric::{Price, Qty};
use stock_domain::time::Pit4;
use stock_judge::machines::Exit;
use stock_judge::{Machine, MachineDecisions, Outcome, RaiseContext, Subject, Verb, settle};
use stock_position::ExitReason;
use stock_runtime::event::EventId;

use super::super::{
    Cause, InstrumentGates, Judge, ManageError, ManageGates, ManageOutput, ManagedLot, Work,
    gates_of, tape_error,
};
use super::effect::{self, Feed, Issuer, Sell, Under};
use super::lot::LotCtx;
use super::memory::{exit_state, set_exit_state};
use super::request::{SellClass, SellOrigin, SellRequest};
use super::{Judgment, LotLanes, decide_lot, hold_unjudged, lot_sources, matrix};

const EVENT: &str = "disclosure";

/// The filings of `lot`'s instrument, as its account's sources hold them (module doc).
pub(in crate::composition::manage) fn disclosure_tick(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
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

    // ── the exit machine ──
    let before = exit_state(lot);
    let (decided, fired) = {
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
            sources: &account.sources,
            extended: None,
        };
        let sources = lot_sources(judgment, Exit::ID, EVENT, &lanes, calendar, now)?;
        let judged = matrix(
            judgment,
            Exit::ID,
            EVENT,
            std::slice::from_ref(&ctx),
            sources,
            now,
        )?;
        // The filings the verdicts fired on, as the layer read them (its source: the poll, the
        // snapshot, the SEC events): the exit's and the reduce's.
        let fired = judged
            .explanation(0)
            .and_then(|explanation| explanation.disclosure.clone());
        let decided = decide_lot(
            &work.traces,
            lot,
            &judgment.set().exit,
            Subject {
                state: before,
                event: Some(EVENT.to_owned()),
            },
            &judged.atoms,
            now,
        )?;
        (decided, fired)
    };
    hold_unjudged(work, lot, Cause::AdverseDisclosure, &decided);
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
            "{row}: `{}` is not acted on a filing",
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
    match planned.action.verb {
        Verb::SellProtective => {}
        // A filing's part is the reduce filing's third (`sell.part(THIRD, ADVERSE)`); the
        // profiles' take-profit parts are a bar's (`bar_sell`).
        Verb::SellPart
            if planned
                .action
                .args
                .iter()
                .map(String::as_str)
                .eq(["THIRD", "ADVERSE"]) =>
        {
            let (read_from, hit) =
                fired
                    .and_then(|fired| fired.reduce)
                    .ok_or(ManageError::Internal(
                        "a reduce filing's sell without the filing it fired on",
                    ))?;
            return reduce_third(work, lot, judgment, code, (&read_from, hit.filing), &under);
        }
        other => {
            return Err(ManageError::Judgment(format!(
                "{}: `{}` is not a sell of a filing",
                planned.row,
                other.spelling()
            )));
        }
    }
    let (read_from, hit) = fired
        .and_then(|fired| fired.exit)
        .ok_or(ManageError::Internal(
            "an adverse filing's sell without the filing it fired on",
        ))?;
    let fact =
        EventId::new(format!("disclosure:{read_from}:{}", hit.filing)).map_err(tape_error)?;
    let sell = Sell {
        request: SellRequest {
            cause: Cause::from_code(code)?,
            class: SellClass::Protective,
            human: false,
            qty: None,
            origin: SellOrigin::Decided,
        },
        reason: ExitReason::Protective,
        feed: Feed::None,
        early: false,
        price: None,
        structure_low: None,
        facts: vec![fact],
        source_seq: 0,
        details: Vec::new(),
        issuer: Issuer::Filing(hit.filing),
    };
    effect::sell(work, lot, judgment, &sell, &under).map(|_| ())
}

/// FLOW-1018 §1-5 (module doc): `sell.part(THIRD, ADVERSE)` on `filing` (read from `read_from`)
/// — ⌊q/3⌋ as a `MARKET` reduce of the reduce class, the system's (`AUTO`, the position class);
/// the filing named trimmed once the sale registers, or when a third is no share.
fn reduce_third(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    judgment: &Judgment,
    code: &str,
    (read_from, filing): (&str, String),
    under: &Under<'_>,
) -> Result<(), ManageError> {
    let held = lot.state.qty();
    let third = held.raw() / 3;
    if third <= 0 {
        lot.memory.adverse_reduced.push(filing.clone());
        work.output(ManageOutput::Recorded {
            position_id: lot.position_id.clone(),
            cause: Cause::AdverseReduce,
            code: "ADVERSE_REDUCE_QTY_ZERO".to_owned(),
            detail: Some(format!(
                "disclosure:{read_from}:{filing}: a third of {} shares is none",
                held.raw()
            )),
            intent_id: None,
        });
        return Ok(());
    }
    let fact = EventId::new(format!("disclosure:{read_from}:{filing}")).map_err(tape_error)?;
    let sell = Sell {
        request: SellRequest {
            cause: Cause::from_code(code)?,
            class: SellClass::Reduce,
            human: false,
            qty: Some(Qty::new(third, held.scale())?),
            origin: SellOrigin::Decided,
        },
        // A partial sale registers `REDUCE` (`effect::exit`); the reason reads on a full exit
        // only.
        reason: ExitReason::ThesisInvalidated,
        feed: Feed::None,
        early: false,
        price: None,
        structure_low: None,
        facts: vec![fact],
        source_seq: 0,
        details: Vec::new(),
        issuer: Issuer::Machine,
    };
    let before: Vec<String> = lot.memory.exits.keys().cloned().collect();
    effect::sell(work, lot, judgment, &sell, under)?;
    let registered = lot
        .memory
        .exits
        .iter()
        .find(|(intent, ticket)| ticket.cause == Cause::AdverseReduce && !before.contains(intent))
        .map(|(intent, _)| intent.clone());
    if let Some(intent) = registered {
        lot.memory.adverse_reduced.push(filing.clone());
        // The shares it sold cap the absorption add, and its day bounds the reclaim that answers
        // it (FLOW-1018 §1-5 rule 4).
        let date = stock_data::calendar::local_datetime(
            under.now,
            stock_data::calendar::market_tz(lot.market()),
        )
        .date_naive();
        let day =
            i64::from(date.year()) * 10_000 + i64::from(date.month()) * 100 + i64::from(date.day());
        lot.memory
            .adverse_trims
            .insert(filing, super::super::AbsorbTrim { intent, day });
    }
    Ok(())
}
