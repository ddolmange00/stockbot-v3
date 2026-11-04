//! The closing judgement of a held X-model lot (preservation map C.3 `x_confirm_step`,
//! `x_not_ready`, `retry_x_exit`; C.2's judgement of a lot without the model is gone with K3):
//! the exit machine on the close window's print — or, at a US judgement instant, on none — and
//! the record of the judged print beside the day's actual close (exit x10, on a bar).
//!
//! # Before the machine (the scheduler and the observe step, in `close_confirm_step`'s order)
//!
//! 1. A lot gone or leaving, no SWING grid, no frozen `X`, no invalidation model, or a package that
//!    does not judge the close break in the lot's market (OVERHAUL-1103 O-27 — US lots of the T4
//!    pullback and retest versions: nothing is observed, no `X_CONFIRM_NOT_READY`): not judged; a
//!    print off `X`'s grid is the lot's contract error.
//! 2. Outside the closing judgement (`closing_judgement`: the dated window, or the X model's VI
//!    extension while a VI is on — whose call still decides and matches): not judged.
//! 3. Observe (no EXIT_BY_AVG decided yet, an actionable print, and in the US a day not judged
//!    yet): the close confirmation's run (`XConfirm`) — the print under `X` by the buffer, the
//!    closes before it.
//!
//! The machine then confirms the break (x7l / x7t: EXIT_BY_AVG decided, the candidate
//! invalidated, the unsent rungs written off, the lot's sell), holds a print it cannot read (x7k)
//! or, in the US, records the day NOT_READY (x7u: the day counts as judged), and tries a decided
//! EXIT_BY_AVG again (x8).

use chrono::NaiveDate;
use stock_data::calendar::{MarketCalendar, SessionState};
use stock_data::resample::session_interval;
use stock_domain::human::ActionActor;
use stock_domain::market::MarketId;
use stock_domain::numeric::Price;
use stock_domain::time::Pit4;
use stock_features::DecisionPrice;
use stock_judge::machines::Exit;
use stock_judge::{Machine, MachineDecisions, Outcome, RaiseContext, Subject, Verb, settle};
use stock_position::{ExitReason, PositionPhase, RungKind};
use stock_runtime::queue::PriorityClass;
use stock_runtime::tape::NumericObservation;
use stock_stream::facts::NormalizedFact;

use super::super::{
    BP, CandidateMove, Cause, Decision, Grid, HoldEvidence, HoldMark, HoldReason, InstrumentGates,
    Judge, ManageError, ManageGates, ManageOutput, ManagedLot, Mark, TruthView, Work, XConfirm,
    actionable, bar_timeframe, closing_judgement, discard_rungs, fact_event_id, gates_of, hold,
    moves_candidate, observation, planned, pm_link, tape_error, trading_date, us_judgement_minute,
    x_broken, x_judged_on,
};
use super::effect::{self, Feed, Issuer, Sell, Under};
use super::lot::LotCtx;
use super::memory::{exit_state, set_exit_state};
use super::request::{SellClass, SellOrigin, SellRequest};
use super::{LotLanes, decide_lot, lot_sources, matrix};

/// What a closing judgement's arms read beyond the lot (module doc).
pub(in crate::composition::manage) struct CloseFacts {
    /// In the closing judgement (`closing_judgement`).
    pub(super) in_span: bool,
    /// The market's trading date of the instant.
    pub(super) date: Option<NaiveDate>,
    /// The day's judged print has its actual D1 close now and it is not recorded yet (x10).
    pub(super) x_close_to_record: bool,
    /// That settled D1 close, on `d1_settled` (x10u: a latched X break it does not confirm is
    /// dropped).
    pub(super) settled_close: Option<Price>,
}

/// The judged print of the latest closing judgement and the actual D1 close of its day, once
/// that bar completed and is actionable, with the fact it came in — `None` before, or once
/// recorded.
pub(super) fn judged_close<'v>(
    lot: &ManagedLot,
    view: &'v TruthView,
    calendar: &dyn MarketCalendar,
) -> Option<(Price, Price, &'v NormalizedFact)> {
    let confirm = lot.memory.x_confirm?;
    let (Some(judged), None) = (confirm.price, confirm.actual_close) else {
        return None;
    };
    let session = session_interval(
        stock_domain::arrow_schema::Timeframe::D1,
        calendar,
        confirm.date,
    )
    .ok()
    .flatten()?;
    let (_, fact) = view.facts.iter().find(|(capability, fact)| {
        bar_timeframe(capability) == Some(stock_domain::arrow_schema::Timeframe::D1)
            && fact.occurred_at_ns == session.end_ns
            && actionable(fact.quality)
    })?;
    let close = fact.values.get("close")?;
    let close = Price::new(close.raw(), close.scale()).ok()?;
    (close.scale() == judged.scale() && close.raw() > 0).then_some((judged, close, fact))
}

/// x10's effect: the judged print set beside the day's actual close, on a PM link of the
/// closing judgement (`x_judged_print`, `x_actual_close`, `x_close_gap_bp`).
pub(super) fn record_judged_close(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    judged: Price,
    close: Price,
    fact: &NormalizedFact,
    under: &Under<'_>,
) -> Result<(), ManageError> {
    let confirm = lot
        .memory
        .x_confirm
        .ok_or(ManageError::Internal("x10 without a closing judgement"))?;
    lot.memory.x_confirm = Some(XConfirm {
        actual_close: Some(close),
        ..confirm
    });
    let gap_bp = (i128::from(judged.raw()) - i128::from(close.raw())) * i128::from(BP)
        / i128::from(close.raw());
    let decision = Decision {
        cause: Cause::InvalidationJudgement,
        actor: ActionActor::Auto,
        facts: vec![fact_event_id(fact).map_err(tape_error)?],
        class: PriorityClass::Position,
        source_seq: 0,
        at_ns: under.now,
        account: under.account,
        context: under.context,
    };
    let numeric = vec![
        observation("x_judged_print", judged)?,
        observation("x_actual_close", close)?,
        NumericObservation::new("x_close_gap_bp", gap_bp, 0).map_err(tape_error)?,
    ];
    let (link, _) = pm_link(work, lot, &decision, numeric)?;
    work.link(&lot.account, link);
    Ok(())
}

/// The closing judgement for `lot`: on `print` (a usable print of the day) or, at a US judgement
/// instant with none, on nothing — `why` says why (module doc).
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub(in crate::composition::manage) fn close_tick(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    print: Option<&Mark<'_>>,
    session: Option<SessionState>,
    calendar: &dyn MarketCalendar,
    gates: &ManageGates,
    at: Pit4,
    why: &str,
) -> Result<(), ManageError> {
    if lot.state.phase().is_terminal() || lot.state.phase() == PositionPhase::Exiting {
        return Ok(());
    }
    let judgment = work.judgment;
    let package = work.package(lot)?;
    if !matches!(package.grid, Grid::Swing(_)) {
        return Ok(());
    }
    // A person's invalidation line, else the frozen level under the package's model (owner
    // ticket design 2026-10-19, `x_line`).
    let Some((level, policy)) = super::super::x_line(lot, package) else {
        return Ok(());
    };
    if let Some(print) = print
        && print.price.scale() != level.scale()
    {
        return Err(lot.off_grid("a print is not on its price grid".to_owned()));
    }
    let now = at.decision_at_ns();
    let account = gates_of(gates, lot)?;
    let Some(extended) = closing_judgement(lot, account, session, now, calendar, true) else {
        return Ok(());
    };
    let mut judge = Judge::new(account, lot, session, now, calendar);
    if extended {
        // The VI-extended close is still the session's call: it decides and matches like the
        // dated window.
        judge.session_ok = true;
        judge.matching_ok = true;
    }
    let date = trading_date(calendar, now);
    // ── observe: the close confirmation's run ──
    if lot.memory.x_exit.is_none()
        && let (Some(print), Some(date)) = (print, date)
        && actionable(print.fact.quality)
        && !(lot.market() == MarketId::Us && x_judged_on(&lot.memory, date))
    {
        let broken = x_broken(print.price, level, policy.buffer_bps);
        let closes_before = match lot.memory.x_confirm {
            None => 0,
            Some(prior) if prior.date == date => prior.closes_before,
            Some(prior) if prior.broken => prior.closes_before.saturating_add(1),
            Some(_) => 0,
        };
        lot.memory.x_confirm = Some(XConfirm {
            date,
            closes_before,
            broken,
            price: Some(print.price),
            actual_close: None,
        });
    }

    // ── the exit machine ──
    let instrument = account
        .instruments
        .get(lot.instrument())
        .copied()
        .unwrap_or(InstrumentGates::UNKNOWN);
    let price = print.map(|print| DecisionPrice {
        price: print.price,
        quality: print.fact.quality,
        observed_ns: print.fact.occurred_at_ns,
    });
    let facts = CloseFacts {
        in_span: true,
        date,
        x_close_to_record: false,
        settled_close: None,
    };
    let before = exit_state(lot);
    let decided = {
        let ctx = LotCtx {
            lot,
            package,
            instrument: &instrument,
            price,
            suspected: false,
            bar: None,
            close: Some(&facts),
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
        let sources = lot_sources(judgment, Exit::ID, "close_window", &lanes, calendar, now)?;
        let judged = matrix(
            judgment,
            Exit::ID,
            "close_window",
            std::slice::from_ref(&ctx),
            sources,
            now,
        )?;
        decide_lot(
            &work.traces,
            lot,
            &judgment.set().exit,
            Subject {
                state: before,
                event: Some("close_window".to_owned()),
            },
            &judged.atoms,
            now,
        )?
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
            mark: price.map(|price| price.price),
            stop: lot.state.stop(),
            level: &no_level,
            align: &as_is,
        },
    )?;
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
    let read = match print {
        Some(print) => vec![fact_event_id(print.fact).map_err(tape_error)?],
        None => Vec::new(),
    };
    let source_seq = print.map_or(0, |print| print.delivery_seq);
    let decided_cause = settled
        .sell
        .as_ref()
        .and_then(|sell| sell.code.as_deref())
        .map(Cause::from_code)
        .transpose()?;
    for (row, action) in &settled.effects {
        let code = action.args.first().map_or("", String::as_str);
        match action.verb {
            Verb::Hold if code == "X_CONFIRM_NOT_READY" => {
                // The day counts as judged: no later print of it judges (x_not_ready).
                let Some(date) = date else {
                    continue;
                };
                lot.memory.x_not_ready = Some(date);
                let (cause, reason) = (Cause::InvalidationJudgement, HoldReason::DataNotActionable);
                lot.memory.last_hold = Some(HoldMark { cause, reason });
                work.held.insert(lot.position_id.clone());
                let instant = us_judgement_minute(date, calendar).map_or_else(
                    || "the judgement instant".to_owned(),
                    |minute| format!("{:02}:{:02}", minute / 60, minute % 60),
                );
                let why = match print {
                    Some(print) => format!("the print is {}", print.fact.quality.code()),
                    None => why.to_owned(),
                };
                work.output(ManageOutput::Held {
                    position_id: lot.position_id.clone(),
                    cause,
                    reason,
                    detail: Some(format!(
                        "X_CONFIRM_NOT_READY {date} {instant} {}: no print to judge X on — {why}",
                        lot.market().code()
                    )),
                    evidence: HoldEvidence::default(),
                });
            }
            Verb::Hold if code == "DATA_NOT_ACTIONABLE" => {
                hold(
                    work,
                    lot,
                    Cause::InvalidationJudgement,
                    HoldReason::DataNotActionable,
                );
            }
            Verb::CandidateInvalidate => {
                // A paper account's lot exits on its own and leaves the candidate to the
                // Shadow account's.
                if let Some(cause) = decided_cause
                    && moves_candidate(work, lot)
                {
                    work.output(ManageOutput::Candidate(CandidateMove::Invalidated {
                        candidate: lot.memory.candidate_id.clone(),
                        cause: cause.code(),
                    }));
                }
            }
            Verb::LadderDiscardUnsent => {
                // retry_x_exit's order: a frozen or recovering lot discards nothing.
                if lot.memory.contradicted || lot.state.phase() == PositionPhase::UnknownRecovery {
                    continue;
                }
                let unsent = planned(lot, &[RungKind::Main, RungKind::Ladder]);
                if unsent.is_empty() {
                    continue;
                }
                let decision = Decision {
                    cause: Cause::LadderDiscard,
                    actor: ActionActor::Auto,
                    facts: read.clone(),
                    class: PriorityClass::Position,
                    source_seq,
                    at_ns: now,
                    account,
                    context: judge.context(),
                };
                discard_rungs(work, lot, &decision, &unsent)?;
            }
            other => {
                return Err(ManageError::Judgment(format!(
                    "{row}: `{}` is not acted on a closing judgement",
                    other.spelling()
                )));
            }
        }
    }
    let Some(planned_sell) = settled.sell else {
        return Ok(());
    };
    let cause = decided_cause.ok_or(ManageError::Internal("a sell row without its code"))?;
    let reason = match cause {
        Cause::ExitByAvgTakeProfit => ExitReason::TakeProfit,
        _ => ExitReason::ThesisInvalidated,
    };
    if planned_sell.action.verb != Verb::SellDiscretionary {
        return Err(ManageError::Judgment(format!(
            "{}: `{}` is not a sell of a closing judgement",
            planned_sell.row,
            planned_sell.action.verb.spelling()
        )));
    }
    let sell = Sell {
        request: SellRequest {
            cause,
            class: SellClass::Discretionary,
            human: false,
            qty: None,
            origin: SellOrigin::Decided,
        },
        reason,
        feed: Feed::Always,
        early: true,
        price,
        structure_low: None,
        facts: read,
        source_seq,
        details: Vec::new(),
        issuer: Issuer::Machine,
    };
    effect::sell(work, lot, judgment, &sell, &under).map(|_| ())
}
