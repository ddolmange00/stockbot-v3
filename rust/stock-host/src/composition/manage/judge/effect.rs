//! The effector of a held lot's tick (design §12-1 A, gate.toml header): a sell compose chose
//! goes through the `gate` table, and what the gate answers becomes reducer events, plans, tape
//! links and holds — through the same ledger code as always (`feed_price`, `reduce`, `absorb`,
//! `emit_exit`, `hold`, `escalate`, `cancel_first`).
//!
//! # The price a held sell still feeds (gate.toml rule 11)
//!
//! A sell decided on a print feeds that print to the reducer — whose breach arms the protection
//! deadline — where an order could have gone: in the matching window, and for a print no
//! decision may read only when its quality arms (`STALE`). How depends on the sell's origin:
//!
//! | origin | held or waiting | passed |
//! |---|---|---|
//! | the stop breach (`PROTECTIVE_STOP`) | fed when the deadline is not armed yet | fed, then the exit |
//! | an early exit (`EXIT_BY_AVG_*` …) | fed | fed, then the exit |
//! | the deadline, a command, a filing, a scenario's end | — | the exit (the deadline's through the clock) |
//!
//! An early exit of a lot holding nothing yet only withdraws its working buys: a cancel adds no
//! risk, so the session is the only gate it passes (`early_exit`).

use stock_data::calendar::{MarketCalendar, SessionState};
use stock_domain::human::ActionActor;
use stock_domain::quality::Quality;
use stock_features::DecisionPrice;
use stock_judge::machines::{Gate, GateState};
use stock_judge::{Machine, Outcome};
use stock_judge::{Subject, decide_batch};
use stock_position::{ExitReason, HoldPolicy, PositionEvent};
use stock_runtime::event::EventId;
use stock_runtime::queue::PriorityClass;

use super::super::{
    AccountGates, Cause, Decision, HoldReason, InstrumentGates, IssueContext, ManageError,
    ManageGates, ManageOutput, ManagedLot, Work, absorb, arms, backoff_holds, cancel_first,
    escalate, feed_price, hold, hold_with, matching_window, reduce, withdrawable,
};
use super::request::{Request, RequestCtx, SellClass, SellRequest};
use super::{Judgment, LotLanes, lot_sources, matrix};

/// How a sell's print reaches the reducer (module doc).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Feed {
    /// No print: a deadline, a command, a filing, a scenario's end.
    None,
    /// The stop breach.
    Breach,
    /// An early exit.
    EarlyExit,
}

/// A sell compose chose, with what it read.
pub(super) struct Sell {
    /// The request.
    pub(super) request: SellRequest,
    /// The reducer's reason for a full exit.
    pub(super) reason: ExitReason,
    /// How its print reaches the reducer.
    pub(super) feed: Feed,
    /// The print it read.
    pub(super) price: Option<DecisionPrice>,
    /// The facts it read (its links name them).
    pub(super) facts: Vec<EventId>,
    /// The source sequence of what caused it.
    pub(super) source_seq: u64,
}

/// The instant and the gates one sell is judged under.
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
    /// What a sell issued now goes out under.
    pub(super) context: IssueContext,
}

/// What the gate answered.
enum Gated {
    /// Passed.
    Pass,
    /// Waits for the ledger, or for R (rows g20p, g20d, g20r, g20i): nothing recorded.
    Wait,
    /// Held, recorded.
    Held {
        reason: HoldReason,
        detail: Option<String>,
        cancel_first: bool,
    },
}

/// The hold reason a gate row's `hold(CODE)` names.
fn hold_reason(code: &str) -> Result<HoldReason, ManageError> {
    HoldReason::ALL
        .into_iter()
        .find(|reason| reason.code() == code)
        .ok_or_else(|| ManageError::Judgment(format!("the gate holds `{code}`, no hold reason")))
}

/// Judges `sell` through the gate table and acts on the answer (module doc).
pub(super) fn sell(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    judgment: &Judgment,
    sell: &Sell,
    under: &Under<'_>,
) -> Result<(), ManageError> {
    let cause = sell.request.cause;
    let holding = lot.state.qty().raw() > 0;
    let matching = matching_window(lot.market(), under.session, under.now, under.calendar);
    // An early exit of a lot holding nothing withdraws its buys under the session alone.
    if sell.feed == Feed::EarlyExit && !holding {
        if !withdrawable(lot) {
            return Ok(());
        }
        if !matching {
            hold(work, lot, cause, HoldReason::SessionClosed);
            return Ok(());
        }
        return exit(work, lot, sell, under);
    }
    let armed = lot.state.protection_due_ns().is_some();
    let (gated, unknowns) = gate(work, lot, judgment, sell, under)?;
    let fed_when_held = |reason: Option<HoldReason>| -> bool {
        let quality = sell.price.map(|price| price.quality);
        let arms_now = match reason {
            Some(HoldReason::DataNotActionable) => quality.is_some_and(arms),
            _ => true,
        };
        match sell.feed {
            Feed::None => false,
            Feed::Breach => matching && arms_now && !armed,
            Feed::EarlyExit => matching && arms_now,
        }
    };
    match gated {
        Gated::Held {
            reason,
            detail,
            cancel_first: first,
        } => {
            if first {
                cancel_first(work, lot)?;
            }
            hold_with(work, lot, cause, reason, detail);
            if fed_when_held(Some(reason)) {
                feed(work, lot, sell, under.now)?;
            }
            Ok(())
        }
        Gated::Wait => {
            if fed_when_held(None) {
                feed(work, lot, sell, under.now)?;
            }
            Ok(())
        }
        Gated::Pass => {
            // An unknown the sell went through is recorded beside it (property 12).
            if !unknowns.is_empty() {
                work.output(ManageOutput::Recorded {
                    position_id: lot.position_id.clone(),
                    cause,
                    code: UNKNOWN_PASSED.to_owned(),
                    detail: Some(format!("gate: {}", unknowns.join(","))),
                });
            }
            if sell.feed != Feed::None {
                feed(work, lot, sell, under.now)?;
            }
            exit(work, lot, sell, under)
        }
    }
}

/// The record of a sell that went through an unknown its gate read as false (`skip+note`).
const UNKNOWN_PASSED: &str = "UNKNOWN_PASSED";

/// The gate's answer for `sell`, its escalation recorded (g20x: once an episode while the lot is
/// ahead of the durable ledger, cleared when it is not), and the unknown atoms it read as false
/// (`atom=cause`).
fn gate(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    judgment: &Judgment,
    sell: &Sell,
    under: &Under<'_>,
) -> Result<(Gated, Vec<String>), ManageError> {
    let backoff = if sell.request.class == SellClass::Protective {
        backoff_holds(lot, &under.context, under.now)
    } else {
        None
    };
    let sell_working = work.sell_working(lot);
    let (decisions, unknowns) = {
        let ctx = RequestCtx {
            lot,
            account: under.account,
            instrument: under.instrument,
            draining: under.gates.draining,
            session: under.session,
            calendar: under.calendar,
            now: under.now,
            price: sell.price,
            sell_working,
            backoff: backoff.clone(),
            request: Request::Sell(sell.request),
        };
        let lanes = LotLanes {
            lot,
            view: None,
            bars: None,
            trigger_tf: work.package(lot)?.trigger_tf,
            market_event_ns: under.instrument.market_event_ns,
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
        let unknowns: Vec<String> = judged
            .atoms
            .noted()
            .filter(|(_, subject)| *subject == 0)
            .map(|(name, _)| format!("{name}={}", judged.atoms.causes(name, 0).join("+")))
            .collect();
        let decisions = decide_batch(
            &judgment.set().gate,
            &[Subject {
                state: GateState::Requested,
                event: Some("request".to_owned()),
            }],
            &judged.atoms,
        )?;
        (decisions, unknowns)
    };
    let decided = decisions
        .into_iter()
        .next()
        .ok_or(ManageError::Internal("a gate decision for no request"))?;
    let cause = sell.request.cause;
    let ahead = decided.independent.iter().any(|row| row.row == "g20x");
    if ahead {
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
    } else {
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
            return Ok((
                Gated::Held {
                    reason: HoldReason::Unjudged,
                    detail: Some(format!("gate.{row}: {detail}")),
                    cancel_first: false,
                },
                unknowns,
            ));
        }
    };
    if decision.row == "default" {
        return Ok((Gated::Pass, unknowns));
    }
    let mut held = None;
    let mut first = false;
    for action in &decision.actions {
        match action.verb {
            stock_judge::Verb::Hold => {
                let code = action.args.first().map_or("", String::as_str);
                held = Some(hold_reason(code)?);
            }
            stock_judge::Verb::Cancel => first = true,
            other => {
                return Err(ManageError::Judgment(format!(
                    "gate row `{}` asks `{}` of a sell",
                    decision.row,
                    other.spelling()
                )));
            }
        }
    }
    let gated = match held {
        Some(reason) => Gated::Held {
            reason,
            detail: (reason == HoldReason::ReissueBackoff)
                .then_some(backoff)
                .flatten(),
            cancel_first: first,
        },
        None => Gated::Wait,
    };
    Ok((gated, unknowns))
}

/// Feeds the sell's print to the reducer (its breach arms the deadline).
fn feed(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    sell: &Sell,
    now: i64,
) -> Result<(), ManageError> {
    let Some(price) = sell.price else {
        return Ok(());
    };
    feed_price(
        work,
        lot,
        now,
        sell.source_seq,
        price.price,
        None,
        price.quality,
        &sell.facts,
        &HoldPolicy,
    )?;
    Ok(())
}

/// The sell goes: the deadline's through the clock (the reducer's own fallback), a reduce for
/// its quantity, every other a full exit with its reason.
fn exit(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    sell: &Sell,
    under: &Under<'_>,
) -> Result<(), ManageError> {
    let cause = sell.request.cause;
    lot.memory.last_hold = None;
    let decision = Decision {
        cause,
        actor: if sell.request.human {
            ActionActor::Human
        } else {
            ActionActor::Auto
        },
        facts: sell.facts.clone(),
        class: if sell.request.human {
            PriorityClass::Safety
        } else {
            PriorityClass::Position
        },
        source_seq: sell.source_seq,
        at_ns: under.now,
        account: under.account,
        context: under.context,
    };
    let now = under.now;
    let event = if cause == Cause::ProtectionDeadline {
        PositionEvent::Clock {
            ordering: work.key(PriorityClass::Position, 0, format!("clock:{now}"))?,
            now_ns: now,
        }
    } else {
        PositionEvent::ExitRequested {
            ordering: work.key(
                decision.class,
                sell.source_seq,
                format!("{}:{}:{now}", cause.code(), lot.lot_id.as_str()),
            )?,
            reason: sell.reason,
        }
    };
    let transition = reduce(lot, &event, Quality::Healthy, &HoldPolicy)?;
    absorb(work, lot, &decision, &transition)
}
