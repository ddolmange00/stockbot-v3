//! An instrument's filings for one held lot (preservation map C10.5 `disclosure_step`,
//! `STRATEGY.md` §7-1 ⑤ 악재공시 즉시 전량청산): the exit machine on the filings (x1: the feature
//! layer's `adverse_disclosure` — `stock_strategy::disclosure::exit_trigger_polled` since the
//! lot's entry over the instrument's disclosure input, an unknown never fires) and its one sell
//! through the gate's protective chain (no data gate): a whole-lot protective `MARKET` exit, `AUTO`
//! under the safety class, naming the filing the verdict fired on
//! (`disclosure:<source>:<filing>`), which no block of new risk stops (property 13). Presented on
//! every tick while the lot holds shares and is not leaving, so a sell that ends unfilled is
//! issued again (a refused one after its backoff).

use stock_data::calendar::{MarketCalendar, SessionState};
use stock_domain::numeric::Price;
use stock_domain::time::Pit4;
use stock_features::DisclosureSource;
use stock_judge::machines::Exit;
use stock_judge::{
    Machine, MachineDecisions, Outcome, RaiseContext, Subject, Verb, decide_batch, settle,
};
use stock_position::ExitReason;
use stock_runtime::event::EventId;

use super::super::{
    Cause, InstrumentGates, Judge, ManageError, ManageGates, ManagedLot, Work, gates_of, tape_error,
};
use super::effect::{self, Feed, Issuer, Sell, Under};
use super::lot::LotCtx;
use super::memory::{exit_state, set_exit_state};
use super::request::{SellClass, SellOrigin, SellRequest};
use super::{LotLanes, hold_unjudged, lot_sources, matrix};

const EVENT: &str = "disclosure";

/// The filings `source` of `lot`'s instrument (module doc).
#[allow(clippy::too_many_arguments)]
pub(in crate::composition::manage) fn disclosure_tick(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    source: &DisclosureSource,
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
            market_event_ns: instrument.market_event_ns,
            extended: None,
            disclosures: Some(source),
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
        // The filing the verdict fired on, as the layer read it (its source: the poll, the
        // snapshot, the SEC events).
        let fired = judged
            .explanation(0)
            .and_then(|explanation| explanation.disclosure.as_ref())
            .and_then(|disclosure| disclosure.exit.clone());
        let decided = decide_batch(
            &judgment.set().exit,
            &[Subject {
                state: before,
                event: Some(EVENT.to_owned()),
            }],
            &judged.atoms,
        )?
        .into_iter()
        .next()
        .ok_or(ManageError::Internal("an exit decision for no lot"))?;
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
    if planned.action.verb != Verb::SellProtective {
        return Err(ManageError::Judgment(format!(
            "{}: `{}` is not a sell of a filing",
            planned.row,
            planned.action.verb.spelling()
        )));
    }
    let code = planned
        .code
        .as_deref()
        .ok_or(ManageError::Internal("a sell row without its code"))?;
    let (read_from, hit) = fired.ok_or(ManageError::Internal(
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
