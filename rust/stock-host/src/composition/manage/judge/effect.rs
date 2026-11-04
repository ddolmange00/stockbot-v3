//! The effector of a held lot's tick (design §12-1 A, gate.toml header): a sell or a raise compose
//! chose goes through the `gate` table, and what the gate answers becomes reducer events, plans,
//! tape links and holds — through the same ledger code as always (`feed_price`, `reduce`,
//! `absorb`, `emit_exit`, `emit_raise`, `hold`, `escalate`, `cancel_first`).
//!
//! # The price a held request still feeds (gate.toml rule 11)
//!
//! A request decided on a price feeds that price to the reducer — whose breach arms the protection
//! deadline — where an order could have gone: in the matching window, and for a price no decision
//! may read only when its quality arms (`STALE`). How depends on the request's origin:
//!
//! | origin | held or waiting | passed |
//! |---|---|---|
//! | the stop breach on a print | fed when the deadline is not armed yet (`mark_step`) | fed, then the exit |
//! | an extended session's breach | fed when the deadline is not armed yet, whatever the window (`ext_step`: the next window or the regular open answers it) | fed, then the exit |
//! | a bar's sell or raise, an early exit | fed (`bar_step`, `early_exit`) | fed, then the exit or the stop |
//! | the deadline, a command, a filing, a scenario's end | — | the exit (the deadline's through the clock) |
//!
//! An early exit of a lot holding nothing yet only withdraws its working buys: a cancel adds no
//! risk, so the session is the only gate it passes (`early_exit`).
//!
//! # Who asked
//!
//! A machine's sell is the lot's position decision (`AUTO`, the position class). A human command
//! (`HUMAN`, the safety class, its reducer event `protect:<command>`) is answered once: by the
//! sell it issues — a partial one registered `REDUCE` — or, for a lot already leaving under a
//! full exit, by that sell (bound once the lot's books and the session pass: `protect_step`); a
//! sell that ends unfilled opens it again (`exit_cancelled`). An adverse filing's sell (`AUTO`,
//! the safety class, `disclosure:<lot>:<filing>`) names the filing.
//!
//! # An unknown a sell went through (property 12)
//!
//! A gate atom a sell reads as false for want of its input (`skip+note`) does not hold the sell;
//! the sell goes, and each such atom is recorded beside it, one record per cause:
//! `UNKNOWN_PASSED{row=<gate row>,atom=<predicate>,cause=<cause code>,<the cause's own
//! arguments>}` (the registry's text form nests no braces: the cause's code alone, its arguments
//! beside it - `input=bars_m1`, `have=…`).

use stock_data::calendar::{MarketCalendar, SessionState};
use stock_domain::human::ActionActor;
use stock_domain::numeric::Price;
use stock_domain::quality::Quality;
use stock_execution::TimeInForce;
use stock_features::DecisionPrice;
use stock_judge::machines::{Gate, GateState};
use stock_judge::{Machine, Outcome, Subject, Verb, decide_batch};
use stock_position::{
    ExitReason, HoldPolicy, PositionEvent, PositionPhase, Purpose, RungKind, RungStatus,
};
use stock_runtime::event::EventId;
use stock_runtime::queue::PriorityClass;
use stock_runtime::tape::NumericObservation;
use stock_strategy::playbook::profile::{
    Graded, STOCK_GRADE_RULE, TradeProfile, admits_stock_grade,
};

use crate::composition::plan::missing_words;

use super::super::{
    AccountGates, AddPrefix, Added, CancelReason, Cause, Decision, EXIT_QUOTE_FALLBACK,
    EXIT_QUOTE_FALLBACK_CAUSES, EXIT_QUOTE_WAIT_NS, HoldEvidence, HoldReason, HumanSell,
    InstrumentGates, IssueContext, LADDER_LEG_PARTIAL, LAST_MINUTE, ManageError, ManageGates,
    ManageOutput, ManagedLot, ShortLeg, WaitBlock, Work, absorb, absorb_noting, arm_quote_wait,
    arms, backoff_holds, cancel_first, cancel_first_frames, clear_quote_block, emit_add, emit_exit,
    escalate, exit_backed_off, feed_price, hold, hold_with, human_backed_off, live_outbox_full,
    observation, pm_link, protection_overdue, quote_fallback_since, reduce, withdraw_system_buys,
    withdrawable,
};
use super::request::{
    AddRequest, RaiseRequest, Request, RequestCtx, SellClass, SellOrigin, SellRequest,
};
use super::{Judged, Judgment, LotLanes, lot_sources, matrix};

/// How a request's price reaches the reducer (module doc).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Feed {
    /// No price: a deadline, a command, a filing, a scenario's end.
    None,
    /// The stop breach on a print: held, fed while the deadline is not armed.
    Once,
    /// An extended session's breach: held, fed while the deadline is not armed, the session's
    /// window open or not.
    Extended,
    /// A bar's request, an early exit: fed where an order could have gone.
    Always,
}

/// Who asked for a sell (module doc).
pub(super) enum Issuer {
    /// The lot's machines.
    Machine,
    /// A human protective command, by its id, and how the person priced and timed the sell
    /// (`None` = the marketable protective sell).
    Human(String, Option<HumanSell>),
    /// An adverse filing, by its id (DART `rcept_no`).
    Filing(String),
    /// A person's take-profit line, touched (§9-3, audit #5 HIGH-2, `take_profit`): the lot's
    /// whole quantity as one `LIMIT` `DAY` reduce at the line, actor `HUMAN`. (TP2's touch order is
    /// retired — FLOW-1018 §1-7 '구현 10-18 — 프로필': the strong-band judgment takes TP2's profit.)
    HumanTp(Price),
}

/// A sell compose chose, with what it read.
pub(super) struct Sell {
    /// The request.
    pub(super) request: SellRequest,
    /// The reducer's reason for a full exit.
    pub(super) reason: ExitReason,
    /// How its price reaches the reducer.
    pub(super) feed: Feed,
    /// An early exit: a lot holding nothing withdraws its buys under the session alone.
    pub(super) early: bool,
    /// The price it read.
    pub(super) price: Option<DecisionPrice>,
    /// The confirmed structural low fed with the price (a bar's `STRUCTURE.SWINGS`).
    pub(super) structure_low: Option<Price>,
    /// The facts it read (its links name them).
    pub(super) facts: Vec<EventId>,
    /// The source sequence of what caused it.
    pub(super) source_seq: u64,
    /// The detail a hold of the gate records, by the gate row that held it (an extended session's
    /// window or venue: `ext_step`'s text); a hold not named has none (a backoff's is its
    /// refusal).
    pub(super) details: Vec<(&'static str, String)>,
    /// Who asked.
    pub(super) issuer: Issuer,
}

/// An add compose chose: a planned rung of the lot's plan (the main entry, a ladder leg).
pub(super) struct Add<'d> {
    /// The request.
    pub(super) request: AddRequest,
    /// The rung's index in the plan.
    pub(super) index: usize,
    /// Where its decision prefix comes from (the lot's PM link, the scan's trigger).
    pub(super) prefix: AddPrefix<'d>,
    /// Its intent id.
    pub(super) intent_id: String,
    /// Recorded on its link.
    pub(super) evidence: Vec<NumericObservation>,
    /// The facts it read.
    pub(super) facts: Vec<EventId>,
    /// The source sequence of what caused it.
    pub(super) source_seq: u64,
    /// The detail a hold of the gate records, by the gate row that held it (the block an add
    /// block names: `add_gate`'s text).
    pub(super) details: Vec<(&'static str, String)>,
    /// A person's leg (owner ticket design 2026-10-19, `TicketLines::legs`): `Some` with the
    /// amount confirmation its command carried — its order goes as the person's (actor `HUMAN`)
    /// carrying it; `None` for the system's.
    pub(super) person: Option<bool>,
}

/// A raise compose chose.
pub(super) struct Raise {
    /// What decided it (the row's rule).
    pub(super) cause: Cause,
    /// The stop it moves to, on the lot's tick grid and price scale.
    pub(super) to: Price,
    /// The bar it read.
    pub(super) price: DecisionPrice,
    /// The confirmed structural low fed with the price.
    pub(super) structure_low: Option<Price>,
    /// The facts it read.
    pub(super) facts: Vec<EventId>,
    /// The source sequence of what caused it.
    pub(super) source_seq: u64,
    /// Recorded on the raise's link beside its stop (a playbook raise's reason).
    pub(super) notes: Vec<NumericObservation>,
}

/// The instant and the gates one request is judged under.
pub(super) struct Under<'a> {
    /// The call's gates.
    pub(super) gates: &'a ManageGates,
    /// The lot's account's.
    pub(super) account: &'a AccountGates,
    /// Its instrument's.
    pub(super) instrument: &'a InstrumentGates,
    /// The session at the instant.
    pub(super) session: Option<SessionState>,
    /// The market's calendar.
    pub(super) calendar: &'a dyn MarketCalendar,
    /// The decision instant.
    pub(super) now: i64,
    /// The manage window is open (`Judge::session_ok`: a raise may be decided).
    pub(super) manage_ok: bool,
    /// An order may match now (`Judge::matching_ok`; a closing judgement's VI extension and an
    /// extended session's broker window included).
    pub(super) matching_ok: bool,
    /// What a sell issued now goes out under.
    pub(super) context: IssueContext,
}

/// What the gate answered.
enum Gated {
    /// Passed.
    Pass,
    /// Waits for the ledger, or for R (rows g20p, g20d, g20r, g20i): nothing recorded.
    Wait,
    /// Held at `row`, recorded; the working reduce limits asked to cancel first under the row's
    /// reason, when it names one.
    Held {
        row: String,
        reason: HoldReason,
        detail: Option<String>,
        cancel_first: Option<CancelReason>,
    },
}

/// What the gate answered an add.
pub(super) enum AddGated {
    /// Passed (the unknowns it went through recorded).
    Pass,
    /// Held at `row`: the caller records it.
    Held {
        row: String,
        reason: HoldReason,
        detail: Option<String>,
    },
}

/// A gate atom read as false for want of its input: the row that read it, and one of its causes
/// as its code and its own arguments (`input`, `have`, `need` …).
struct Unknown {
    row: String,
    atom: String,
    cause: String,
    args: Vec<(String, String)>,
}

/// The record of a request that went through an unknown its gate read as false.
const UNKNOWN_PASSED: &str = "UNKNOWN_PASSED";

/// The hold reason a row's `hold(CODE)` names.
pub(super) fn hold_reason(code: &str) -> Result<HoldReason, ManageError> {
    HoldReason::ALL
        .into_iter()
        .find(|reason| reason.code() == code)
        .ok_or_else(|| ManageError::Judgment(format!("the gate holds `{code}`, no hold reason")))
}

/// Whether a held request's price is fed (module doc): `reason` is the hold's, `None` a wait.
fn fed_when_held(
    feed: Feed,
    price: Option<DecisionPrice>,
    matching: bool,
    armed: bool,
    reason: Option<HoldReason>,
) -> bool {
    let arms_now = match reason {
        Some(HoldReason::DataNotActionable) => price.is_some_and(|price| arms(price.quality)),
        _ => true,
    };
    match feed {
        Feed::None => false,
        Feed::Once => matching && arms_now && !armed,
        Feed::Extended => arms_now && !armed,
        Feed::Always => matching && arms_now,
    }
}

/// Judges `sell` through the gate table and acts on the answer (module doc).
pub(super) fn sell(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    judgment: &Judgment,
    sell: &Sell,
    under: &Under<'_>,
) -> Result<bool, ManageError> {
    // FIX-1028: a loss-cutting exit that waited out the market's data goes as the protective sell.
    let promoted = quote_fallback(work, lot, sell, under);
    let sell = promoted.as_ref().unwrap_or(sell);
    let waits = loss_cutting(sell);
    let cause = sell.request.cause;
    // 2026-10-28 (item 6): a non-structural exit waits a tick on a live entry of the instrument.
    if let Some(detail) = entry_live_hold(lot, sell, under) {
        hold_with(work, lot, cause, HoldReason::EntryLive, Some(detail));
        return Ok(false);
    }
    let matching = under.matching_ok;
    if sell.early && lot.state.qty().raw() <= 0 {
        if !withdrawable(lot) {
            return Ok(false);
        }
        if !matching {
            hold(work, lot, cause, HoldReason::SessionClosed);
            return Ok(false);
        }
        return exit(work, lot, sell, under).map(|()| true);
    }
    let armed = lot.state.protection_due_ns().is_some();
    // A person's command its own refused sell holds — that command only, and inside its wait it
    // lifts no park of the lot's (lead 6e 10-15, L1 · L2: `human_back_off`); the system's
    // discretionary exit and its partial sale (G3 8th audit A-2 N-1), its cause's refused sell
    // (`exit_back_off`; a quote refusal's wait ends on a book newer than it, FIX-1025 D2).
    let own = match &sell.issuer {
        Issuer::Human(command, _) => human_backed_off(lot, command, under.now),
        Issuer::Machine | Issuer::Filing(_)
            if matches!(
                sell.request.class,
                SellClass::Discretionary | SellClass::Reduce
            ) =>
        {
            exit_backed_off(lot, sell.request.cause, under.instrument.book, under.now)
        }
        Issuer::Machine | Issuer::Filing(_) | Issuer::HumanTp(_) => None,
    };
    let backoff = if own.is_none() && sell.request.class == SellClass::Protective {
        backoff_holds(lot, &under.context, under.now, sell.request.human)
    } else {
        own
    };
    let (gated, unknowns) = gate(
        work,
        lot,
        judgment,
        Request::Sell(sell.request),
        sell.price,
        (backoff, &sell.details),
        under,
    )?;
    match gated {
        Gated::Held {
            reason,
            detail,
            cancel_first: first,
            ..
        } => {
            if let Some(first) = first {
                // G3 8th audit A-2 이월 1: past the deadline (g17d) the system's MARKET partial
                // sale is asked to cancel too.
                cancel_first(work, lot, first, reason == HoldReason::ProtectionOverdue)?;
            }
            // A protective sell waiting on a working one keeps the pair's take-profit touch
            // order from going back in front of it (safety audit #6 LOW-1, `take_profit`); so
            // does a decided exit the take-profit yields to (g17c, lead int75 A).
            if (sell.request.class == SellClass::Protective
                && matches!(
                    reason,
                    HoldReason::ExitWorking | HoldReason::ProtectionOverdue
                ))
                || first == Some(CancelReason::TpYieldsToExit)
            {
                lot.memory.protect_waiting_ns = Some(under.now);
            }
            // FIX-1028: a loss-cutting exit held for the quote or the market's lane starts its wait.
            let block = match reason {
                HoldReason::QuoteUnusable => Some(WaitBlock::Quote),
                HoldReason::StaleEscalation => Some(WaitBlock::Market),
                _ => None,
            };
            if waits && let Some(block) = block {
                arm_quote_wait(lot, cause, under.context.date, under.now, block);
            }
            hold_with(work, lot, cause, reason, detail);
            if fed_when_held(sell.feed, sell.price, matching, armed, Some(reason)) {
                feed(work, lot, sell.price, sell.structure_low, sell, under.now)?;
            }
            Ok(false)
        }
        Gated::Wait => {
            if fed_when_held(sell.feed, sell.price, matching, armed, None) {
                feed(work, lot, sell.price, sell.structure_low, sell, under.now)?;
            }
            Ok(false)
        }
        Gated::Pass => {
            record_unknowns(work, lot, cause, &unknowns);
            if waits {
                clear_quote_block(lot, cause);
            }
            if let Issuer::Human(command, _) = &sell.issuer
                && lot.state.phase() == PositionPhase::Exiting
            {
                bind(lot, command);
                return Ok(true);
            }
            if sell.feed != Feed::None {
                feed(work, lot, sell.price, sell.structure_low, sell, under.now)?;
            }
            exit(work, lot, sell, under).map(|()| true)
        }
    }
}

/// 2026-10-28 (정민님 21:5x "익절 전에 판단 한 번 하는 거 아닌가? 그럴 거면 불타기를 해야지", item 6 —
/// 000080 10-23: a protective stop lifted to about break-even sold, and another scenario of the
/// same strategy bought back higher minutes later): a machine's non-structural exit is held while
/// an entry of the instrument is armed or triggered — recorded `PM_EXIT_HELD_ENTRY_LIVE`, the stops
/// named. Non-structural: a protective stop, the TP1 guard's stop or a giveback whose stop in force
/// sits over the lot's hard stop (the stop it opened with), the decision price still over that hard
/// stop — at or under it nothing is held, so the structural stop still protects. The loss-cutting
/// exits (`EXIT_QUOTE_FALLBACK_CAUSES`, the FIX-1028 fallback), the X and H judgments, a
/// disclosure's, a person's and every other cause go as before. The coordinator's F (the
/// position-management audit §5-2: held every tick the raised stop was off): only while the live
/// signal's `X` (`InstrumentGates::entry_live_x`) is under the price — a broken signal is no
/// support — and at most one M15 bar a session from the first hold (`ManageMemory::
/// entry_live_hold`); after it the exit goes. `None` = not held.
fn entry_live_hold(lot: &mut ManagedLot, sell: &Sell, under: &Under<'_>) -> Option<String> {
    let live_x = under.instrument.entry_live_x?;
    if !matches!(sell.issuer, Issuer::Machine) {
        return None;
    }
    if !matches!(
        sell.request.cause,
        Cause::Rule(stock_position::Rule::ProtectiveStop | stock_position::Rule::Giveback)
            | Cause::Tp1GuardStop
    ) {
        return None;
    }
    let stop = lot.state.stop()?;
    let hard = lot.state.initial_stop()?;
    let price = sell.price?.price;
    let scale = hard.scale();
    if !(stop.scale() == scale
        && price.scale() == scale
        && live_x.scale() == scale
        && stop.raw() > hard.raw()
        && price.raw() > hard.raw()
        && live_x.raw() < price.raw())
    {
        return None;
    }
    let date = super::super::trading_date(under.calendar, under.now)?;
    let since = match lot.memory.entry_live_hold {
        Some(held) if held.date == date => held.since_ns,
        _ => {
            lot.memory.entry_live_hold = Some(super::super::EntryLiveHold {
                date,
                since_ns: under.now,
            });
            under.now
        }
    };
    (under.now.saturating_sub(since) < super::super::ENTRY_LIVE_HOLD_NS).then(|| {
        format!(
            "an entry of {} is armed or triggered, its X {} under the price {}: the stop {} sits over \
             the hard stop {} (held since {since}, one M15 bar a session)",
            lot.state.instrument_id().as_str(),
            live_x.raw(),
            price.raw(),
            stop.raw(),
            hard.raw()
        )
    })
}

/// Whether `sell` is the system's loss-cutting discretionary exit that waits on the market's data
/// at most the bound (FIX-1028, [`EXIT_QUOTE_FALLBACK_CAUSES`]): a machine's full discretionary
/// sell of one of those causes.
fn loss_cutting(sell: &Sell) -> bool {
    EXIT_QUOTE_FALLBACK_CAUSES.contains(&sell.request.cause)
        && sell.request.class == SellClass::Discretionary
        && sell.request.qty.is_none()
        && matches!(sell.issuer, Issuer::Machine)
}

/// FIX-1028 ([`EXIT_QUOTE_WAIT_NS`]; KR-PAPER-1 006280 10-26/27): the system's loss-cutting exit
/// ([`loss_cutting`]: the `X` stop-loss, a starter's invalidation, the anticipatory stop — a
/// discretionary `MARKET` sell) whose wait on the market's data that trading day reached the bound
/// and still holds it goes as the protective sell of the same cause — the gate's protective
/// column, `ExitRequested{PROTECTIVE}`, so preflight passes it on a stale or unhealthy quote and
/// market and the venue sends its protective `MARKET` sell; recorded once a day and cause
/// (`PM_EXIT_QUOTE_FALLBACK`). Only while an order may match in the regular session (the KR
/// closing call included): the wait is the regular session's, and it sends nothing into an
/// extended one. `None` = `sell` goes as it is: any other sell, outside that window, no wait that
/// day, the bound not reached, or the latest word on it no hold of the data (a fresh quote keeps
/// the discretionary sell).
fn quote_fallback(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    sell: &Sell,
    under: &Under<'_>,
) -> Option<Sell> {
    let cause = sell.request.cause;
    if !loss_cutting(sell)
        || lot.state.qty().raw() <= 0
        || !under.matching_ok
        || !under.context.session.is_regular()
    {
        return None;
    }
    let since = quote_fallback_since(lot, cause, under.instrument, under.context.date, under.now)?;
    if let Some(wait) = lot.memory.quote_waits.get_mut(cause.code())
        && !wait.noted
    {
        wait.noted = true;
        work.output(ManageOutput::Recorded {
            position_id: lot.position_id.clone(),
            cause,
            code: EXIT_QUOTE_FALLBACK.to_owned(),
            detail: Some(format!(
                "the {} sell has waited on the market's data since {since} ({} s, bound {} s): it \
                 goes as the protective MARKET sell, which needs no fresh quote",
                cause.code(),
                under.now.saturating_sub(since) / 1_000_000_000,
                EXIT_QUOTE_WAIT_NS / 1_000_000_000
            )),
            intent_id: None,
        });
    }
    Some(Sell {
        request: SellRequest {
            class: SellClass::Protective,
            ..sell.request
        },
        reason: ExitReason::Protective,
        feed: sell.feed,
        early: sell.early,
        price: sell.price,
        structure_low: sell.structure_low,
        facts: sell.facts.clone(),
        source_seq: sell.source_seq,
        details: sell.details.clone(),
        issuer: Issuer::Machine,
    })
}

/// A raise refused because its stop is at or over the price (`raise`): the record's code.
pub(super) const RAISE_AT_OR_OVER_PRICE: &str = "PM_RAISE_AT_OR_OVER_PRICE";

/// The episode mark of [`RAISE_AT_OR_OVER_PRICE`] in the lot's `unjudged` map: recorded once
/// until a raise goes through.
pub(in crate::composition::manage) const RAISE_OVER_PRICE_KEY: &str = "RAISE:AT_OR_OVER_PRICE";

/// A raise refused because it would reach an armed ladder leg before profit (`raise`): the
/// record's code.
pub(super) const RAISE_THROUGH_LADDER_LEG: &str = "PM_RAISE_THROUGH_LADDER_LEG";

/// The episode mark of [`RAISE_THROUGH_LADDER_LEG`] in the lot's `unjudged` map.
pub(in crate::composition::manage) const RAISE_THROUGH_LEG_KEY: &str = "RAISE:THROUGH_LADDER_LEG";

/// A raise held because its stop leaves the price too little room (`raise`): the record's code.
pub(super) const RAISE_HELD_NO_ROOM: &str = "PM_RAISE_HELD_NO_ROOM";

/// The episode mark of [`RAISE_HELD_NO_ROOM`] in the lot's `unjudged` map: recorded once until a
/// raise goes through.
pub(in crate::composition::manage) const RAISE_NO_ROOM_KEY: &str = "RAISE:NO_ROOM";

/// The room a raised stop leaves under the decision price, in the lot's D1 ATR frozen at entry
/// (2026-10-28, the position-management audit's #1 — 9 of 26 exits 10-21–10-28 were stops raised
/// within ±0.5 ATR of the average): a swing lot's, and a lot without a profile's, 1.0; a day lot's
/// 0.5 (ppm).
const fn raise_room_ppm(profile: Option<TradeProfile>) -> i128 {
    match profile {
        Some(TradeProfile::Day) => 500_000,
        _ => 1_000_000,
    }
}

/// Why `raise` breaks the room floor — its stop over the decision price less
/// [`raise_room_ppm`] × the lot's D1 ATR at entry, rounded up — or cannot be held to it (no ATR
/// at entry, a level off the price's scale); `None` = it keeps the room. The stop an add brings
/// (`PYRAMID`: b5_pb's pullback stop, b7_absorb's floor — the add is decided on it and its own rows
/// hold it to the average cap and the frozen 1R) is not a trail and keeps no floor (the audit's
/// list of the rows the floor covers names neither).
pub(super) fn raise_without_room(lot: &ManagedLot, raise: &Raise) -> Option<String> {
    if raise.cause == Cause::Rule(stock_position::Rule::Pyramid) {
        return None;
    }
    let price = raise.price.price;
    let profile = super::super::profile::lot_profile(lot);
    let Some(atr) = lot
        .memory
        .atr_at_entry
        .filter(|atr| atr.scale() == price.scale() && atr.raw() > 0)
    else {
        return Some(format!(
            "the stop {} cannot be held to its room under the price {}: the lot has no D1 ATR at \
             entry on the price's scale",
            raise.to.raw(),
            price.raw()
        ));
    };
    if raise.to.scale() != price.scale() {
        return Some(format!(
            "the stop {} is off the price {}'s scale",
            raise.to.raw(),
            price.raw()
        ));
    }
    let ppm = raise_room_ppm(profile);
    let room = (i128::from(atr.raw()) * ppm + 999_999).div_euclid(1_000_000);
    let floor = i128::from(price.raw()) - room;
    (i128::from(raise.to.raw()) > floor).then(|| {
        format!(
            "the stop {} is over {floor} = the price {} less {} x the D1 ATR at entry {} ({} lot): \
             not raised",
            raise.to.raw(),
            price.raw(),
            if ppm == 1_000_000 { "1.0" } else { "0.5" },
            atr.raw(),
            if matches!(profile, Some(TradeProfile::Day)) {
                "a day"
            } else {
                "a swing"
            }
        )
    })
}

/// The lowest armed, unfilled LADDER leg (planned, working or cancel-pending) a stop at `to` would
/// reach (`to ≥` the leg) while `to` is still under the lot's average; `None` = the raise may go
/// (no such leg, or `to` is at or over the average: the lot can no longer lose).
pub(super) fn ladder_leg_reached(lot: &ManagedLot, to: Price) -> Option<Price> {
    let lowest = lot
        .state
        .ladder()
        .rungs()
        .iter()
        .filter(|rung| {
            rung.kind() == RungKind::Ladder
                && matches!(
                    rung.status(),
                    RungStatus::Planned | RungStatus::Working | RungStatus::CancelPending
                )
                && rung.trigger_price().scale() == to.scale()
        })
        .map(|rung| rung.trigger_price())
        .min_by_key(|price| price.raw())?;
    if to.raw() < lowest.raw() {
        return None;
    }
    let avg = lot.state.avg_price();
    if avg.scale() != to.scale() || avg.raw() <= 0 {
        return Some(lowest);
    }
    (to.raw() < avg.raw()).then_some(lowest)
}

/// Judges `raise` through the gate table and moves the stop when it passes; `true` = moved.
pub(super) fn raise(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    judgment: &Judgment,
    raise: &Raise,
    under: &Under<'_>,
) -> Result<bool, ManageError> {
    // G2 audits 10-18 (strategy H2 · safety LOW 5), every raise path: a stop is never raised at
    // or over the price the decision read (the latest print, or the judged bar's close) — the
    // protective sell would be due at once, under its own line. Not raised; recorded once per
    // episode (`PM_RAISE_AT_OR_OVER_PRICE`, the episode's mark kept in the lot's `unjudged`
    // map), asked again on the next decision.
    let over =
        raise.to.scale() == raise.price.price.scale() && raise.to.raw() >= raise.price.price.raw();
    if over {
        let fresh = lot
            .memory
            .unjudged
            .insert(RAISE_OVER_PRICE_KEY.to_owned(), under.now)
            .is_none();
        if fresh {
            work.output(ManageOutput::Recorded {
                position_id: lot.position_id.clone(),
                cause: raise.cause,
                code: RAISE_AT_OR_OVER_PRICE.to_owned(),
                detail: Some(format!(
                    "the stop {} is at or over the price {} the decision read: not raised",
                    raise.to.raw(),
                    raise.price.price.raw()
                )),
                intent_id: None,
            });
        }
        return Ok(false);
    }
    lot.memory.unjudged.remove(RAISE_OVER_PRICE_KEY);
    // 정민님 2026-10-22 (APA US-PAPER-1 10-21: a day-profile climax raise put the stop at 49.81,
    // 4 cents under the lot's armed 49.85 ladder leg, on day one): before the lot is in profit — the
    // stop under its average (§7-1b's line: at or over it the lot cannot lose, and the legs under
    // it are written off by design) — no automatic raise reaches an armed, unfilled LADDER leg. The leg is the plan's pullback buy; a stop at or over it
    // voids the leg and turns the pullback the plan buys into a stop-out. Not raised; recorded once
    // per episode (`PM_RAISE_THROUGH_LADDER_LEG`), asked again on the next decision.
    if let Some(leg) = ladder_leg_reached(lot, raise.to) {
        let fresh = lot
            .memory
            .unjudged
            .insert(RAISE_THROUGH_LEG_KEY.to_owned(), under.now)
            .is_none();
        if fresh {
            work.output(ManageOutput::Recorded {
                position_id: lot.position_id.clone(),
                cause: raise.cause,
                code: RAISE_THROUGH_LADDER_LEG.to_owned(),
                detail: Some(format!(
                    "the stop {} would reach the armed ladder leg at {} under the average: not raised",
                    raise.to.raw(),
                    leg.raw()
                )),
                intent_id: None,
            });
        }
        return Ok(false);
    }
    lot.memory.unjudged.remove(RAISE_THROUGH_LEG_KEY);
    // 2026-10-28 (the position-management audit's #1, the coordinator's A): every raise_stop keeps
    // the price room over the stop — a stop over the decision price less 1.0 D1 ATR (a swing lot)
    // or 0.5 (a day lot) is not raised. The stop in force stays (never lowered). Recorded once per
    // episode
    // (`PM_RAISE_HELD_NO_ROOM`), asked again on the next decision.
    if let Some(detail) = raise_without_room(lot, raise) {
        let fresh = lot
            .memory
            .unjudged
            .insert(RAISE_NO_ROOM_KEY.to_owned(), under.now)
            .is_none();
        if fresh {
            work.output(ManageOutput::Recorded {
                position_id: lot.position_id.clone(),
                cause: raise.cause,
                code: RAISE_HELD_NO_ROOM.to_owned(),
                detail: Some(detail),
                intent_id: None,
            });
        }
        return Ok(false);
    }
    lot.memory.unjudged.remove(RAISE_NO_ROOM_KEY);
    let matching = under.matching_ok;
    let armed = lot.state.protection_due_ns().is_some();
    let price = Some(raise.price);
    let (gated, unknowns) = gate(
        work,
        lot,
        judgment,
        Request::Raise(RaiseRequest { cause: raise.cause }),
        price,
        (None, &[]),
        under,
    )?;
    let held = match gated {
        Gated::Pass => None,
        Gated::Wait => Some(None),
        Gated::Held { reason, detail, .. } => {
            hold_with(work, lot, raise.cause, reason, detail);
            Some(Some(reason))
        }
    };
    if let Some(reason) = held {
        if fed_when_held(Feed::Always, price, matching, armed, reason) {
            feed(work, lot, price, raise.structure_low, raise, under.now)?;
        }
        return Ok(false);
    }
    record_unknowns(work, lot, raise.cause, &unknowns);
    lot.memory.last_hold = None;
    feed(work, lot, price, raise.structure_low, raise, under.now)?;
    let now = under.now;
    let ordering = work.key(
        PriorityClass::Position,
        raise.source_seq,
        format!("stop:{}:{now}", lot.lot_id.as_str()),
    )?;
    let transition = reduce(
        lot,
        &PositionEvent::StopUpdateRequested {
            ordering,
            new_stop: raise.to,
        },
        Quality::Healthy,
        &HoldPolicy,
    )?;
    let decision = Decision {
        cause: raise.cause,
        actor: ActionActor::Auto,
        facts: raise.facts.clone(),
        class: PriorityClass::Position,
        source_seq: raise.source_seq,
        at_ns: now,
        account: under.account,
        context: under.context,
    };
    absorb_noting(work, lot, &decision, &transition, raise.notes.clone())?;
    Ok(true)
}

/// Judges an add `request` (decided on `price`, when it read one) through the gate table: held
/// at its row, the hold the caller's to record, or passed — the unknowns it went through
/// recorded. No row an add reaches asks a working sell to cancel first (that is a protective
/// request's, g17p).
pub(super) fn gate_add(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    judgment: &Judgment,
    request: AddRequest,
    price: Option<DecisionPrice>,
    details: &[(&'static str, String)],
    under: &Under<'_>,
) -> Result<AddGated, ManageError> {
    // OVERHAUL-1103 O-24c (AGENTS §2 "충동적 물타기 금지"): no add of a held lot — a ladder leg, the
    // main entry, a pyramid or absorption add — beside a stop or an exit the lot asked that has
    // not sold (`exit_pending`: protection due, a protective re-issue waiting, an EXIT_BY_AVG
    // decided, a full exit working or refused unsold). The one door every add goes through.
    if super::super::exit_pending(lot) {
        return Ok(AddGated::Held {
            row: "exit_pending".to_owned(),
            reason: HoldReason::ExitWorking,
            detail: Some(
                "the lot's stop or exit has not sold — no add beside it (O-24c)".to_owned(),
            ),
        });
    }
    let (gated, unknowns) = gate(
        work,
        lot,
        judgment,
        Request::Add(request),
        price,
        (None, details),
        under,
    )?;
    match gated {
        Gated::Held {
            row,
            reason,
            detail,
            ..
        } => Ok(AddGated::Held {
            row,
            reason,
            detail,
        }),
        Gated::Wait => Err(ManageError::Judgment(
            "the gate waits an add on a sell's row".to_owned(),
        )),
        Gated::Pass => {
            record_unknowns(work, lot, request.cause, &unknowns);
            Ok(AddGated::Pass)
        }
    }
}

/// Judges a planned rung's `add` through the gate table ([`gate_add`]) and, passed, sends it
/// (`emit_add`: the reducer's dry run against what the frozen 1R has left, the account's free
/// cash) — what became of it. A hold is the caller's to record (the main entry releases its
/// trigger under it).
pub(super) fn add(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    judgment: &Judgment,
    add: Add<'_>,
    under: &Under<'_>,
) -> Result<Added, ManageError> {
    if let AddGated::Held { reason, detail, .. } =
        gate_add(work, lot, judgment, add.request, None, &add.details, under)?
    {
        return Ok(Added::Held(reason, detail, HoldEvidence::default()));
    }
    let decision = Decision {
        cause: add.request.cause,
        actor: if add.person.is_some() {
            ActionActor::Human
        } else {
            ActionActor::Auto
        },
        facts: add.facts,
        class: PriorityClass::Position,
        source_seq: add.source_seq,
        at_ns: under.now,
        account: under.account,
        context: under.context,
    };
    let terms = match add.person {
        Some(high_value) => super::super::OrderTerms {
            tif: super::super::OrderTerms::MACHINE.tif,
            high_value,
        },
        None => super::super::OrderTerms::MACHINE,
    };
    emit_add(
        work,
        lot,
        &decision,
        super::super::AddRequest::Planned(add.index),
        add.prefix,
        add.intent_id,
        add.evidence,
        terms,
    )
}

/// The legs a print's rows planned again (ladder l7, §4-1 재무장): each back to `PLANNED` at its
/// price and size (`RungRearmed`), under `decision` (`LADDER_REARM`), one PM link naming them
/// (`rearm_<id>`).
pub(super) fn rearm(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    decision: &Decision<'_>,
    indexes: &[usize],
) -> Result<(), ManageError> {
    if indexes.is_empty() {
        return Ok(());
    }
    let mut numeric = Vec::with_capacity(indexes.len());
    for &index in indexes {
        let rung = lot
            .state
            .ladder()
            .rung(index)
            .ok_or(ManageError::Internal("a re-armed rung is not in the plan"))?
            .clone();
        numeric.push(observation(
            &format!("rearm_{}", rung.id()),
            rung.trigger_price(),
        )?);
        let ordering = work.key(
            PriorityClass::Position,
            decision.source_seq,
            format!(
                "rearm:{}:{}:{}",
                lot.lot_id.as_str(),
                rung.id(),
                decision.at_ns
            ),
        )?;
        reduce(
            lot,
            &PositionEvent::RungRearmed {
                ordering,
                tranche_idx: index,
            },
            Quality::Healthy,
            &HoldPolicy,
        )?;
    }
    let (link, _) = pm_link(work, lot, decision, numeric)?;
    work.link(&lot.account, link);
    Ok(())
}

/// The legs a print's rows found part-filled (ladder l6p, STR-31 v1.15-b rule 5): each noted once
/// in the lot's short legs (`ladder_leg_partial`) — done, never re-armed.
pub(super) fn note_partial(lot: &mut ManagedLot, indexes: &[usize]) -> Result<(), ManageError> {
    for &index in indexes {
        let rung = lot
            .state
            .ladder()
            .rung(index)
            .ok_or(ManageError::Internal("a noted rung is not in the plan"))?;
        let id = rung.id().to_string();
        let attempt = ShortLeg {
            cause: LADDER_LEG_PARTIAL.to_owned(),
            planned: rung.planned_qty().raw(),
            shares: rung.filled_qty(),
        };
        lot.memory
            .ladder
            .as_mut()
            .ok_or(ManageError::Internal("a noted leg of a lot with no plan"))?
            .short_legs
            .entry(id)
            .or_default()
            .push(attempt);
    }
    Ok(())
}

/// The details the gate's add rows hold with, by row (`add_gate`'s texts): the unknown buys
/// (g4), the add window's last minute while the session matches (g5a), the account's new-risk
/// block (g8b), the lot's kill latch (g9l), the instrument's host blocks (g13w the warn freeze,
/// g13p the paper list, g13k a capital action: the block named, the account the runner wrote of
/// it). A11, A16 and VI (g13a–g13d, g16a, g16u) are worded by the matrix that decided them
/// (`layer_details`).
pub(super) fn add_details(
    lot: &ManagedLot,
    account: &AccountGates,
    under: &Under<'_>,
) -> Vec<(&'static str, String)> {
    let mut details = Vec::new();
    if lot.state.has_unknown_buy() {
        let ids: Vec<&str> = lot
            .state
            .unknown_buys()
            .iter()
            .map(|id| id.as_str())
            .collect();
        details.push(("g4", format!("unknown buy order(s): {}", ids.join(", "))));
    }
    if under.manage_ok && under.matching_ok {
        details.push(("g5a", LAST_MINUTE.to_owned()));
    }
    if let Some(why) = &account.new_risk_block {
        details.push(("g8b", why.clone()));
    }
    details.push(("g9l", "the lot's kill latch is engaged".to_owned()));
    if let Some(why) = account.add_blocks.get(lot.instrument()) {
        for row in ["g13w", "g13p", "g13k"] {
            details.push((row, why.clone()));
        }
    }
    if let Some(rule) = account.junk_blocks.get(lot.instrument()) {
        details.push(("g12ja", format!("JUNK_ENTRY_BLOCKED: {rule}")));
    }
    details
}

/// 정민님 2026-11-01 (DESK-1101 P0-4b, "아직도 S,A등급만 매수를 하는게 아님"; gate `g19c6a`): a
/// machine's buy of a held lot — its main entry, a ladder leg, a pyramid or absorption add — on a
/// stock graded outside the grades its strategy admits ([`Work::admitted_stock_grades`]): B, C or
/// no grade at all, as a new entry on it is refused (`plan.rs` `g19c6`). The grade is read in the
/// entry's order (`stock_features::score_supply::stock_grade_on`: the grade fill's record, else
/// the story run, else ungraded) on the market's calendar; the hold's detail states it with its
/// basis. `None` = admitted, or no stock grade gate covers the lot. Only an add reads it (`gate`):
/// the lot's stop, its exits and its cancels never do.
fn stock_grade_hold(
    work: &Work<'_>,
    lot: &ManagedLot,
    under: &Under<'_>,
) -> Result<Option<String>, ManageError> {
    let Some((declared, declaring)) = work.admitted_stock_grades(lot)? else {
        return Ok(None);
    };
    // 정민님 2026-11-01: KR admits B beside the package's S·A (`admitted_in_market`), as a new
    // entry does.
    let admitted = &stock_strategy::playbook::profile::admitted_in_market(lot.market(), declared);
    let graded = stock_features::score_supply::stock_grade_on(
        &under.account.sources,
        Some(under.calendar),
        lot.market(),
        lot.instrument(),
        under.now,
    );
    if admits_stock_grade(&graded, admitted) {
        return Ok(None);
    }
    let stated = match &graded {
        Graded::Grade {
            grade,
            story_ppm,
            basis,
        } => {
            let (used, all) = basis.items();
            format!(
                "grade {} (story_ppm {story_ppm}, {used}/{all} items, weight_used_ppm {}, missing {})",
                grade.code(),
                basis.weight_used_ppm,
                missing_words(basis),
            )
        }
        Graded::Ungraded { cause } => format!("ungraded ({cause})"),
    };
    let admitted = admitted
        .iter()
        .map(|grade| grade.code())
        .collect::<Vec<_>>()
        .join("·");
    Ok(Some(format!(
        "GATE_STOCK_GRADE_NOT_ADMITTED: {} stock {stated} is not an admitted stock grade ({admitted}, \
         {}@{}, rule {}) - no buy of the held lot; its stop and exits stand",
        lot.instrument(),
        declaring.strategy_id,
        declaring.version,
        STOCK_GRADE_RULE,
    )))
}

/// The details of the gate's add rows the feature layer's state columns decide (lead 6e 10-15,
/// the plan gate's rule on the held lot's gate), in the words of `judged` — the matrix that
/// decided them: A11 (`g13a`, `g13b`) the blocking filing and where it was read, or why the
/// window cannot be read; A16 (`g13c`, `g13d`) the blocking designation fields, or why they
/// cannot be read; X-3 (`g16a`, `g16u`) a VI in force, its resume hold from the clear run's start,
/// or why the state cannot show the instrument clear (`vi.rs` `ViHold::condition`).
fn layer_details(judged: &Judged, now: i64) -> Vec<(&'static str, String)> {
    use crate::composition::vi::{ViHold, ViUnknown};
    let explained = judged.explanation(0);
    let mut details = Vec::new();
    if let Some(disclosure) = explained.and_then(|explained| explained.disclosure.as_ref()) {
        if let Some((source, hit)) = &disclosure.blocked {
            details.push((
                "g13a",
                format!("DISCLOSURE_BLOCK: {} in {source} (A11)", hit.describe()),
            ));
        }
        if let Some(why) = &disclosure.unknown {
            details.push(("g13b", format!("DISCLOSURE_UNKNOWN: {why} (A11)")));
        }
    }
    if let Some(designation) = explained.and_then(|explained| explained.designation.as_ref()) {
        if !designation.blocks.is_empty() {
            details.push((
                "g13c",
                format!("DESIGNATION_BLOCK: {} (A16)", designation.blocks.join(",")),
            ));
        }
        if let Some(why) = &designation.unknown {
            details.push(("g13d", format!("DESIGNATION_UNKNOWN: {why} (A16)")));
        }
    }
    let vi = match judged.row(0).code("vi_state") {
        Some("ACTIVE") => Some(("g16a", ViHold::Active)),
        Some("RESUMING") => explained.and_then(|explained| explained.vi).map(|run| {
            (
                "g16a",
                ViHold::Resuming {
                    ended_ns: run.clear_since_ns,
                },
            )
        }),
        Some(state) => ViUnknown::of_state(state).map(|why| ("g16u", ViHold::Unknown(why))),
        None => None,
    };
    if let Some((row, hold)) = vi {
        details.push((row, hold.condition(now)));
    }
    details
}

/// One record per unknown cause a passed request went through (module doc).
fn record_unknowns(work: &mut Work<'_>, lot: &ManagedLot, cause: Cause, unknowns: &[Unknown]) {
    for unknown in unknowns {
        let mut code = format!(
            "{UNKNOWN_PASSED}{{row={},atom={},cause={}",
            unknown.row, unknown.atom, unknown.cause
        );
        for (name, value) in &unknown.args {
            code.push_str(&format!(",{name}={value}"));
        }
        code.push('}');
        work.output(ManageOutput::Recorded {
            position_id: lot.position_id.clone(),
            cause,
            code,
            detail: None,
            intent_id: None,
        });
    }
}

/// A cause in the registry's text form (`CODE` or `CODE{name=value,…}`) as its code and its
/// arguments, in their order (`INPUT_MISSING{input=quote}` → `INPUT_MISSING`, `[input=quote]`).
fn cause_parts(text: &str) -> (String, Vec<(String, String)>) {
    let Some((code, body)) = text.split_once('{') else {
        return (text.to_owned(), Vec::new());
    };
    let args = body
        .trim_end_matches('}')
        .split(',')
        .filter_map(|pair| pair.split_once('='))
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect();
    (code.to_owned(), args)
}

/// The gate's answer for `request`, its escalation recorded (g20x: once an episode while the lot
/// is ahead of the durable ledger, cleared when it is not), and the unknown atoms it read as
/// false. `backoff` is the protective backoff's refusal, read before (it drops a changed one);
/// `details` the request's hold details by reason.
fn gate(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    judgment: &Judgment,
    request: Request,
    price: Option<DecisionPrice>,
    (backoff, details): (Option<String>, &[(&'static str, String)]),
    under: &Under<'_>,
) -> Result<(Gated, Vec<Unknown>), ManageError> {
    let sell_working = work.sell_working(lot);
    let take_profit_resting = work.take_profit_resting(lot);
    let human_sell_resting = work.human_sell_resting(lot);
    let human_buy_working = work.human_buy_working(lot);
    // 정민님 2026-11-01 (g19c6a): a machine's buy is judged on the stock's grade; a sell or a raise
    // never reads it — the grade is not even read for one.
    let stock_graded_out = match &request {
        Request::Add(add) if !add.human => stock_grade_hold(work, lot, under)?,
        Request::Add(_) | Request::Sell(_) | Request::Raise(_) => None,
    };
    // §9-5 (8th audit I1-A, gate g4l): a live account's request is held when the live link's room
    // left this call cannot take the frames it sends if it passes. A sell sends its order — none
    // when it binds to the exit already working (a person's command on a lot leaving: the
    // effector's bind, `sell`), nor beside a working sell, where every other sell waits (g17p,
    // g17d, g17). A protective sell behind a working one asks the resting reduces to cancel
    // first (g17p, g17d) and its order follows once they are answered: the cancels are counted
    // with that order, so they go only when the room takes the pair — never half of it. An add
    // sends its buy, a raise nothing.
    let live_room = work.live_room(&lot.account);
    let frames = match &request {
        _ if live_room.is_none() => 0,
        Request::Sell(sell) => {
            let binds = sell.human && lot.state.phase() == PositionPhase::Exiting;
            if binds {
                0
            } else if !sell_working {
                1
            } else if sell.class == SellClass::Protective {
                let overdue = protection_overdue(lot, under.now);
                match cancel_first_frames(work, lot, CancelReason::ProtectCancelFirst, overdue) {
                    0 => 0,
                    cancels => cancels.saturating_add(1),
                }
            } else if take_profit_resting
                && !matches!(sell.cause, Cause::HumanTp | Cause::Tp2TakeProfit)
            {
                // g17c (lead int75 A): a decided exit behind a resting take-profit asks it to
                // cancel first, its own order following once answered — counted with it.
                match cancel_first_frames(work, lot, CancelReason::TpYieldsToExit, false) {
                    0 => 0,
                    cancels => cancels.saturating_add(1),
                }
            } else {
                0
            }
        }
        Request::Add(_) => 1,
        Request::Raise(_) => 0,
    };
    let subject = Subject {
        state: GateState::Requested,
        event: Some("request".to_owned()),
    };
    let (decisions, unknowns, layer) = {
        let ctx = RequestCtx {
            lot,
            account: under.account,
            instrument: under.instrument,
            draining: under.gates.draining,
            session: under.session,
            manage_ok: under.manage_ok,
            matching_ok: under.matching_ok,
            extended: !under.context.session.is_regular(),
            calendar: under.calendar,
            now: under.now,
            price,
            sell_working,
            human_sell_resting: human_sell_resting.is_some(),
            take_profit_resting,
            human_buy_working: human_buy_working.is_some(),
            backoff: backoff.clone(),
            live_room,
            frames,
            stock_graded_out: stock_graded_out.is_some(),
            request,
        };
        let lanes = LotLanes {
            lot,
            view: None,
            bars: None,
            trigger_tf: work.package(lot)?.trigger_tf,
            sources: &under.account.sources,
            extended: None,
        };
        let sources = lot_sources(
            judgment,
            Gate::ID,
            "request",
            &lanes,
            under.calendar,
            under.now,
        )?;
        let judged = matrix(
            judgment,
            Gate::ID,
            "request",
            std::slice::from_ref(&ctx),
            sources,
            under.now,
        )?;
        let gate = &judgment.set().gate;
        let mut unknowns = Vec::new();
        for (atom, _) in judged.atoms.noted().filter(|(_, at)| *at == 0) {
            let row = gate
                .rows()
                .iter()
                .find(|row| {
                    row.applies(subject.state, subject.event.as_deref())
                        && row.condition.inputs().contains(atom)
                })
                .map_or_else(String::new, |row| row.id.clone());
            for cause in judged.atoms.causes(atom, 0) {
                let (cause, args) = cause_parts(cause);
                unknowns.push(Unknown {
                    row: row.clone(),
                    atom: atom.clone(),
                    cause,
                    args,
                });
            }
        }
        let decisions = decide_batch(gate, std::slice::from_ref(&subject), &judged.atoms)?;
        let mut layer = layer_details(&judged, under.now);
        layer.extend(stock_graded_out.map(|detail| ("g19c6a", detail)));
        (decisions, unknowns, layer)
    };
    let decided = decisions
        .into_iter()
        .next()
        .ok_or(ManageError::Internal("a gate decision for no request"))?;
    let cause = match request {
        Request::Sell(sell) => sell.cause,
        Request::Raise(raise) => raise.cause,
        Request::Add(add) => add.cause,
    };
    if decided.independent.iter().any(|row| row.row == "g20x") {
        let ledger = under
            .account
            .ledger_qty
            .get(lot.lot_id.as_str())
            .map_or(0, |ledger| ledger.raw());
        let detail = format!(
            "the lot holds {} shares, the durable lot ledger {ledger}",
            lot.state.qty().raw()
        );
        escalate(
            work,
            &lot.position_id,
            &mut lot.memory.ledger_behind,
            cause,
            HoldReason::LedgerBehind,
            detail,
        );
    } else if matches!(request, Request::Sell(_)) {
        lot.memory.ledger_behind = false;
    }
    let decision = match decided.chain {
        Outcome::Decided(decision) => decision,
        Outcome::Unjudged { row, atoms } => {
            let detail = atoms
                .iter()
                .map(|atom| format!("{}={}", atom.atom, atom.causes.join("+")))
                .collect::<Vec<_>>()
                .join(",");
            let held = Gated::Held {
                row: row.clone(),
                reason: HoldReason::Unjudged,
                detail: Some(format!("gate.{row}: {detail}")),
                cancel_first: None,
            };
            return Ok((held, unknowns));
        }
    };
    if decision.row == "default" {
        return Ok((Gated::Pass, unknowns));
    }
    let mut held = None;
    let mut first = None;
    for action in &decision.actions {
        match action.verb {
            Verb::Hold => {
                let code = action.args.first().map_or("", String::as_str);
                held = Some(hold_reason(code)?);
            }
            Verb::Cancel => {
                let code = action.args.first().map_or("", String::as_str);
                first = Some(super::rung::cancel_reason(code)?);
            }
            other => {
                return Err(ManageError::Judgment(format!(
                    "gate row `{}` asks `{}` of a held lot's request",
                    decision.row,
                    other.spelling()
                )));
            }
        }
    }
    let gated = match held {
        Some(reason) => Gated::Held {
            row: decision.row.clone(),
            reason,
            detail: if reason == HoldReason::ReissueBackoff {
                backoff
            } else if reason == HoldReason::LiveOutboxFull {
                live_outbox_detail(&request, live_room.unwrap_or(0), frames)
            } else if reason == HoldReason::HumanSellResting {
                human_sell_resting.map(|resting| {
                    format!(
                        "a person's sell {resting} of {} rests: the buy waits until it ends",
                        lot.instrument()
                    )
                })
            } else if reason == HoldReason::HumanBuyWorking {
                human_buy_working.map(|buy| {
                    format!(
                        "a person's buy {buy} of {} works: the discretionary exit waits until it \
                         ends (only a protective exit cancels it)",
                        lot.instrument()
                    )
                })
            } else if reason == HoldReason::ProtectionOverdue {
                Some(format!(
                    "the protective sell is held behind {} 10 s past the protection deadline",
                    work.working_sells(lot).join(", ")
                ))
            } else {
                details
                    .iter()
                    .chain(&layer)
                    .find(|(row, _)| *row == decision.row)
                    .map(|(_, detail)| detail.clone())
            },
            cancel_first: first,
        },
        None => Gated::Wait,
    };
    Ok((gated, unknowns))
}

/// The escalation of a protective sell the live outbox still holds at its deadline (§9-5,
/// lead 6e 10-14): the deadline's own sell held says why — the room the live link had left,
/// `room`, and the `frames` the sell needed — once (its cause's episode, `hold`), so the desk is
/// told rather than the sell waiting silently; a breach held before the deadline is a plain hold
/// — its price arms the deadline.
fn live_outbox_detail(request: &Request, room: u64, frames: u64) -> Option<String> {
    match request {
        Request::Sell(SellRequest {
            origin: SellOrigin::Fallback,
            class: SellClass::Protective,
            ..
        }) => Some(format!(
            "the protection deadline passed with the protective sell held: {} - it goes on the \
             first tick the live outbox has room; the broker-side backup stop stands, less the \
             shares a person's resting sell holds",
            live_outbox_full(room, frames)
        )),
        _ => None,
    }
}

/// What a request read: its facts and the source sequence its feed carries.
trait Read {
    fn facts(&self) -> &[EventId];
    fn source_seq(&self) -> u64;
}

impl Read for Sell {
    fn facts(&self) -> &[EventId] {
        &self.facts
    }
    fn source_seq(&self) -> u64 {
        self.source_seq
    }
}

impl Read for Raise {
    fn facts(&self) -> &[EventId] {
        &self.facts
    }
    fn source_seq(&self) -> u64 {
        self.source_seq
    }
}

/// Feeds the request's price to the reducer (its breach arms the deadline).
fn feed(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    price: Option<DecisionPrice>,
    structure_low: Option<Price>,
    read: &dyn Read,
    now: i64,
) -> Result<(), ManageError> {
    let Some(price) = price else {
        return Ok(());
    };
    feed_price(
        work,
        lot,
        now,
        read.source_seq(),
        price.price,
        structure_low,
        price.quality,
        read.facts(),
        &HoldPolicy,
    )?;
    Ok(())
}

/// A human command for a lot already leaving is answered by the full exit working for it, as
/// long as it works (`protect_step`).
fn bind(lot: &mut ManagedLot, command: &str) {
    let leaving = lot
        .memory
        .exits
        .iter()
        .find(|(_, ticket)| {
            ticket.order.working()
                && matches!(ticket.registered, Purpose::Exit | Purpose::ProtectiveExit)
        })
        .map(|(intent_id, _)| intent_id.clone());
    if let Some(intent_id) = leaving {
        lot.memory
            .protect_commands
            .insert(command.to_owned(), intent_id);
    }
}

/// The sell goes: the deadline's through the clock (the reducer's own fallback, `fallback_in`),
/// a human command's partial one as a protective sell registered `REDUCE`, a reduce filing's
/// third (FLOW-1018 §1-5, the reduce class) as a `MARKET` reduce, every other a full exit with
/// its reason. A human command is answered by the sell it issued — or, for a lot with
/// no share, by the withdrawal alone (module doc).
fn exit(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    sell: &Sell,
    under: &Under<'_>,
) -> Result<(), ManageError> {
    let cause = sell.request.cause;
    lot.memory.last_hold = None;
    // The sell waiting on a working one goes: the take-profit may rest again behind it (a
    // protective sell's, and a decided exit's the take-profit yielded to — g17c); a take-profit's
    // own touch order leaves the mark as it is.
    if sell.request.class == SellClass::Protective
        || !matches!(cause, Cause::HumanTp | Cause::Tp2TakeProfit)
    {
        lot.memory.protect_waiting_ns = None;
    }
    let (actor, class) = match sell.issuer {
        Issuer::Machine => (ActionActor::Auto, PriorityClass::Position),
        Issuer::HumanTp(_) => (ActionActor::Human, PriorityClass::Position),
        Issuer::Human(..) => (ActionActor::Human, PriorityClass::Safety),
        Issuer::Filing(_) => (ActionActor::Auto, PriorityClass::Safety),
    };
    let decision = Decision {
        cause,
        actor,
        facts: sell.facts.clone(),
        class,
        source_seq: sell.source_seq,
        at_ns: under.now,
        account: under.account,
        context: under.context,
    };
    let answered_by = decision.id(lot);
    let now = under.now;
    let stable_id = match &sell.issuer {
        Issuer::Machine | Issuer::HumanTp(_) => {
            format!("{}:{}:{now}", cause.code(), lot.lot_id.as_str())
        }
        Issuer::Human(command, _) => format!("protect:{command}"),
        Issuer::Filing(filing) => format!("disclosure:{}:{filing}", lot.lot_id.as_str()),
    };
    let priced = match &sell.issuer {
        Issuer::Human(_, priced) => priced.filter(HumanSell::rests),
        Issuer::Machine | Issuer::Filing(_) | Issuer::HumanTp(_) => None,
    };
    if let Issuer::HumanTp(line) = &sell.issuer {
        // A person's take-profit line touched (§9-3, audit #5 HIGH-2): the shares its watch asked
        // — the nearest ticket line's own (owner ticket design 2026-10-19: a farther line's are
        // never sold at the nearer price, int75), the lot's whole quantity with the single line —
        // at the line for the day; withdrawn when the bid leaves the line (`take_profit`), and a
        // protective decision cancels it first (`cancel_first`).
        emit_exit(
            work,
            lot,
            &decision,
            &super::super::Sell {
                qty: sell.request.qty.unwrap_or(lot.state.qty()),
                limit: Some(*line),
                purpose: Purpose::Reduce,
                registered: Purpose::Reduce,
                stop_to: None,
                tif: TimeInForce::Day,
            },
        )?;
    } else if let Some(priced) = priced {
        // A person's priced or timed sell (§9-3) rests as a reduce of the shares it names — the
        // whole lot for an EXIT — at its limit for its session or auction: a protective decision
        // cancels it first (`cancel_first`), and it never stops one. It goes out as the person's
        // protective sell whatever its price (lead T2 decision 2026-10-18: since T2.6 every
        // person's sell is a `LIMIT`) — registered a reduce, so it still rests and is cancelled
        // first, but preflight passes it as protection (a stale quote, an unhealthy account
        // truth, the daily band), as it passed the person's market sell before.
        emit_exit(
            work,
            lot,
            &decision,
            &super::super::Sell {
                qty: sell.request.qty.unwrap_or(lot.state.qty()),
                limit: priced.limit,
                purpose: Purpose::ProtectiveExit,
                registered: Purpose::Reduce,
                stop_to: None,
                tif: priced.tif,
            },
        )?;
    } else if let Some(qty) = sell.request.qty {
        // G3 8th audit A-2 N-3 (lead 10-19): a venue that cancels the pair's system buys under a
        // partial sale (Toss) — the lot withdraws them first, named.
        if under.account.opposite_buy_refused && qty.raw() < lot.state.qty().raw() {
            withdraw_system_buys(work, lot, CancelReason::PartSaleWithdrawsBuy)?;
        }
        emit_exit(
            work,
            lot,
            &decision,
            &super::super::Sell {
                qty,
                limit: None,
                // A person's partial command is protective; the system's reduce class (a reduce
                // filing's third) is a trim, never a protective order.
                purpose: if sell.request.class == SellClass::Reduce {
                    Purpose::Reduce
                } else {
                    Purpose::ProtectiveExit
                },
                registered: Purpose::Reduce,
                stop_to: None,
                tif: TimeInForce::Day,
            },
        )?;
    } else {
        let event = if sell.request.origin == SellOrigin::Fallback {
            PositionEvent::Clock {
                ordering: work.key(PriorityClass::Position, 0, format!("clock:{now}"))?,
                now_ns: now,
            }
        } else {
            PositionEvent::ExitRequested {
                ordering: work.key(class, sell.source_seq, stable_id)?,
                reason: sell.reason,
            }
        };
        let transition = reduce(lot, &event, Quality::Healthy, &HoldPolicy)?;
        absorb(work, lot, &decision, &transition)?;
        // The lot leaves: a holding revision's legs waiting to be laid never come (D3).
        super::zone::drop_revise(work, lot, "EXIT");
    }
    if let Issuer::Human(command, _) = &sell.issuer {
        let answer = if lot.memory.exits.contains_key(&answered_by) {
            answered_by
        } else {
            String::new()
        };
        lot.memory.protect_commands.insert(command.clone(), answer);
    }
    Ok(())
}
