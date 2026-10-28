//! A completed trigger bar for one held lot (preservation map A.2 `bar_step`): the exit machine
//! (the deadline, the stop breach, the failed breakout, the anticipatory stop) and the pm machine
//! (the V4 ladder: the reverse signal, the structure and break-even raises, the structural add;
//! the playbook variants: their raises and adds) on the bar, composed — one sell, else the
//! highest raise, then at most one add — each through the gate.
//!
//! # Before the machines (the scheduler and the observe step, in `bar_step`'s order)
//!
//! 1. The bar store fits the trigger timeframe; the bar is the view's latest completed one.
//! 2. A lot gone, leaving or flat, a bar not after the fill or already seen: not judged; the
//!    bar's end is kept.
//! 3. A bar of the old basis (LIVE-12): not judged.
//! 4. A lot frozen on a contradiction or in unknown recovery: the hold, once an episode.
//! 5. LIVE-12 3b: a bar the lot's basis cannot explain decides nothing on it.
//! 6. The closing judgement's record beside the day's actual close (exit x10, until the close
//!    window's slice).
//! 7. An ACCUMULATE lot has no stop and no lattice: held `NO_STOP_ACCUMULATE`, nothing judged.
//! 8. A SWING lot with no stop, a bar off its grid: the lot's contract error.
//! 9. The deadline passed: the exit machine alone (its fallback), as `bar_step` did.
//! 10. Observe: the session count and the high water (in the manage window, an actionable bar),
//!     the exit forecast, the focus watch and the anticipatory streak, PB-MOM's first-session
//!     low, the V4 structure.
//! 11. Stage 1, the zone machine (`zone.rs`) on a playbook ladder lot's judgeable bar: its
//!     moves, revisions, records and withdrawn legs before anything else reads the lot (lead
//!     10-14) — then the core invalidation's freeze event (`invalid.rs`) and the PB-BRK
//!     breakout bar.
//!
//! # Stage 2
//!
//! The exit, pm and invalid machines on the moved lot; compose over them and the zone's three
//! sub-machines (the zone's own effects are stage 1's); the core invalidation's records and
//! withdrawals.
//!
//! # After compose
//!
//! A sell goes through the gate and nothing else is done. Else the raise, when it moves the stop:
//! held, nothing more (`bar_step`); passed, a playbook lot's add rows are decided again on the
//! raised stop (S30). Then the add, sized by the ladder's rules (`propose_structural_add`,
//! `propose_playbook_add`) and sent by ⑥.5's step (`pyramid_step`, its own gates until the add
//! slice). Nothing at all: the bar's price reaches the reducer in the manage window when its
//! quality arms (S25).

use stock_data::calendar::{local_datetime, market_tz};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::numeric::{Price, RoundMode};
use stock_domain::quality::Quality;
use stock_features::{DecisionPrice, Sources};
use stock_judge::machines::{Exit, Invalid, Pm, PmState, ZoneAdd};
use stock_judge::{
    Action, Decided, Machine, MachineDecisions, Outcome, PlannedSell, RaiseContext, RowRef,
    Subject, Verb, compose_add, settle,
};
use stock_position::policies::align_stop;
use stock_position::policies::focus::{self as focus_kernel, Observation};
use stock_position::policies::ladder::{LadderFacts, propose_playbook_add, propose_structural_add};
use stock_position::policies::pyramid::{PyramidRefusal, PyramidVerdict};
use stock_position::{ExitReason, HoldPolicy, PositionPhase, Rule};
use stock_runtime::event::EventId;
use stock_runtime::tape::NumericObservation;
use stock_strategy::playbook::pm::{self as playbook_pm, PmParams, RaiseReason, TrailTf};
use stock_strategy::registry::capability::CapabilityId;

use super::super::{
    BarView, CancelReason, Cause, Decision, Forecast, Grid, HoldReason, InstrumentGates, Judge,
    ManageError, ManagedLot, PyramidBar, SWING_LOW, SWINGS, Work, actionable, arms, bar_timeframe,
    before_rebase, deadline_passed, exit_forecast, fact_event_id, feed_price, freeze_breakout,
    gates_of, held_setups, hold, hold_with, in_invalidation_zone, ladder_facts, lot_playbook,
    lot_rule, mom_day_low, note_guard_covers, note_session, note_unjudged, note_unjudged_cause,
    observation, observe_focus, observe_held_setups, observe_protected_zone, observe_tp_lines,
    profile, readable_bars, suspect_unrebased, tape_error, withdraw_legs, worse_of, zone_fact,
};
use super::close::{CloseFacts, judged_close, record_judged_close};
use super::effect::{self, Feed, Issuer, Raise, Sell, Under};
use super::levels::level;
use super::lot::LotCtx;
use super::memory::{exit_state, set_exit_state};
use super::request::{SellClass, SellOrigin, SellRequest};
use super::zone::{ZoneLanes, ZoneRead, lay_revised, zone_lanes, zone_stage};
use super::{LotLanes, decide_lot, lot_sources, matrix};

/// The V4 structure when none is known (`walk_ladder`'s default).
pub(super) const EMPTY_LADDER_FACTS: LadderFacts = LadderFacts {
    daily_higher_low: None,
    daily_atr: None,
    intraday_low: None,
    add: None,
    playbook: None,
};

/// The level functions a bar's raise may name.
const BAR_LEVELS: [&str; 14] = [
    "protected_zone_lo_less_cushion",
    "hl_less_cushion",
    "trail_swing_low",
    "mom_day_low",
    "brk_b2_raise",
    "rev_r2_raise",
    "entry_bar_low",
    "overheat_tighten_level",
    "absorb_x_less_cushion",
    "swing_trail_level",
    "breakeven_after_tp1",
    "band_floor_less_cushion",
    "day_climax_low",
    "pyramid_pullback_stop",
];

/// A playbook lot's variant on a bar (the pm table's `pb_*` rows, `pm::raise`).
pub(in crate::composition::manage) struct PlaybookFacts {
    /// The variant's numbers (`pm::params`).
    pub(super) params: PmParams,
    /// The round trip a true break-even keeps, in bp — the lot's market's (`pm::round_trip_cost_bps`,
    /// FLOW-1018 §1-9; §1-6 — the support-confirmed raise at or over the average plus it).
    pub(super) breakeven_cost_bps: u32,
    /// The trail's timeframe this bar (PB-MOM's after its first session).
    pub(super) trail_tf: TrailTf,
}

/// What a bar's arms read beyond the lot (module doc, observe).
pub(in crate::composition::manage) struct BarFacts {
    /// The bar is in the manage window and actionable: the early exits may read it (S22, S23).
    pub(super) judgeable: bool,
    /// The close is in the `X` focus zone, or the package watches no focus (the anticipatory
    /// stop may read it).
    pub(super) x_focus: bool,
    /// The exit forecast.
    pub(super) forecast: Forecast,
    /// The V4 structure (`ladder_facts`), on an actionable bar of a ladder package.
    pub(super) ladder: Option<LadderFacts>,
    /// ⑥.5 on: every lot in either market (정민님 2026-10-21 "미장 불타기 켜라"; SB-75 had it
    /// on for KR and a US playbook lot only) — the pm rows' `pyramid_enabled` then reads the
    /// lot's pyramid book.
    pub(super) pyramid_on: bool,
    /// The lot's playbook variant, for a playbook lot.
    pub(super) playbook: Option<PlaybookFacts>,
    /// What the zone machine reads of the bar's lanes (default where it does not run).
    pub(super) zone: ZoneLanes,
    /// The end of the trigger timeframe's bar the decision is of, UTC ns: the feature layer's
    /// `trigger_close` reads that bar only (`SubjectAnchors::event_bar_end_ns`).
    pub(super) event_bar_end_ns: i64,
    /// The latest completed D1 bar's low (FLOW-1018 §1-7 overheat tighten's level).
    pub(super) prior_d1_low: Option<Price>,
    /// The latest completed D1 bar's close and end, UTC ns (2026-10-29: the failed breakout's
    /// judgment, `breakout_failed_d1`).
    pub(super) last_d1: Option<(Price, i64)>,
    /// The highest completed D1 close of the bars ended after the lot's first fill (2026-10-29:
    /// the swing trail's chandelier, `swing_trail_level`).
    pub(super) highest_d1_close: Option<Price>,
    /// FLOW-1018 §1-5 rule 4: the fired absorption reclaim's (F4) invalidation, from the view's
    /// judged `STRUCTURE.SETUPS` — the absorption add's floor less the cushion.
    pub(super) absorb_x: Option<Price>,
    /// The judged session (`YYYYMMDD`) of the view's `STRUCTURE.SETUPS` (G2 audit MED 3: the
    /// reclaim answers a trim registered on or before it).
    pub(super) setups_as_of: Option<i64>,
}

/// A price on the lot's scale: rescaled when no digit is lost, else rounded to its nearest
/// (a level the feature layer states at the market's scale — the tag's `to_price` rounding).
fn at_scale(price: Price, scale: u8) -> Option<Price> {
    if price.scale() <= scale {
        return price.normalize_to(scale).ok();
    }
    let factor = 10_i64.checked_pow(u32::from(price.scale() - scale))?;
    price
        .round_to_tick(factor, RoundMode::Nearest)
        .ok()?
        .normalize_to(scale)
        .ok()
}

/// The sell compose chose on a bar, as the effector takes it: the deadline's names the breach's
/// facts (`fallback`), every other the bar's; the early exits withdraw a flat lot's buys.
fn bar_sell(
    lot: &ManagedLot,
    planned: &PlannedSell,
    price: DecisionPrice,
    swing_low: Option<Price>,
    read: &[EventId],
    source_seq: u64,
) -> Result<Sell, ManageError> {
    let code = planned
        .code
        .as_deref()
        .ok_or(ManageError::Internal("a sell row without its code"))?;
    let cause = Cause::from_code(code)?;
    let word = planned.action.args.first().map(String::as_str);
    let (class, reason) = match planned.action.verb {
        Verb::SellProtective | Verb::SellGuard => (SellClass::Protective, ExitReason::Protective),
        Verb::SellDiscretionary => (
            SellClass::Discretionary,
            match word {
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
        // FLOW-1018 §1-7 '구현 10-18 — 프로필': a profile's partial take-profit — the reduce
        // class, never the protective chain (a partial sale registers REDUCE; the reason reads
        // on a full exit only).
        Verb::SellPart if planned.action.args.get(1).map(String::as_str) == Some("TAKE_PROFIT") => {
            (SellClass::Reduce, ExitReason::TakeProfit)
        }
        other => {
            return Err(ManageError::Judgment(format!(
                "{}: `{}` is not a sell of a bar",
                planned.row,
                other.spelling()
            )));
        }
    };
    // FLOW-1018 §1-7: the guard's stop sells the guarded shares, a protective partial sell; a
    // profile's part its portion ([`part_qty`]).
    let qty = match planned.action.verb {
        // Owner ticket design 2026-10-19: a person's higher stop line (x3h) — the shares of the
        // lines the bar's price reached.
        Verb::SellGuard if cause == Cause::HumanStopLine => Some(stock_domain::numeric::Qty::new(
            super::super::stop_line_sale_qty(&lot.memory, &lot.state, price.price),
            lot.state.qty().scale(),
        )?),
        Verb::SellGuard => Some(
            lot.state
                .tp1_guard()
                .ok_or(ManageError::Internal("a guard's sale without its guard"))?
                .qty(),
        ),
        Verb::SellPart => Some(stock_domain::numeric::Qty::new(
            part_qty(lot, word)?,
            lot.state.qty().scale(),
        )?),
        _ => None,
    };
    let deadline = cause == Cause::ProtectionDeadline;
    Ok(Sell {
        request: SellRequest {
            cause,
            class,
            human: false,
            qty,
            origin: if deadline {
                SellOrigin::Fallback
            } else {
                SellOrigin::Decided
            },
        },
        reason,
        feed: if deadline { Feed::None } else { Feed::Always },
        // The early exits (map C.1 `early_exit`): the failed breakout, the anticipatory stop.
        early: matches!(cause, Cause::FailedBreakout | Cause::AnticipatoryStop),
        price: Some(price),
        structure_low: swing_low,
        facts: if deadline {
            lot.memory.breach_facts.clone()
        } else {
            read.to_vec()
        },
        source_seq: if deadline { 0 } else { source_seq },
        details: Vec::new(),
        issuer: Issuer::Machine,
    })
}

/// FLOW-1018 §1-7 '구현 10-18 — 프로필': the shares a profile's partial take-profit sells —
/// `HALF` (a swing lot's unclear verdict at a strong band): the TP1 guard's when the guard is set
/// (the shares it kept for TP2 — the sale is bound to the guard, `emit_exit`), else ⌊q/2⌋;
/// `THIRD` (a day lot's surge): ⌊q/3⌋.
fn part_qty(lot: &ManagedLot, portion: Option<&str>) -> Result<i64, ManageError> {
    let held = lot.state.qty().raw();
    match portion {
        Some("HALF") => Ok(lot
            .state
            .tp1_guard()
            .map_or(held / 2, |guard| guard.qty().raw())),
        Some("THIRD") => Ok(held / 3),
        _ => Err(ManageError::Internal("a partial take-profit of no portion")),
    }
}

/// FLOW-1018 §1-7 '프로필': marks a profile's partial take-profit of `cause` taken on `lot` — its
/// sale registered, or a portion that is no share: once a lot.
fn mark_part_taken(lot: &mut ManagedLot, cause: Cause) {
    match cause {
        Cause::BandUnclearHalf => {
            if let Some(band) = lot.memory.band.as_mut() {
                band.half_due = false;
                band.half_taken = true;
            }
        }
        Cause::DaySurgePart => {
            if let Some(surge) = lot.memory.day_surge.as_mut() {
                surge.part_taken = true;
            }
        }
        Cause::Tp1Part => lot.memory.first_part_taken = true,
        _ => {}
    }
}

/// FLOW-1018 §1-7 '프로필': a profile's partial take-profit on a bar (exit `x12`, `x13`): a portion
/// of no share is recorded and taken, never sent (`PM_PART_QTY_ZERO`); else the reduce goes
/// through the gate and is taken once its sale registers — a gate that holds it leaves it asked
/// on the next bar. `Ok(false)` = it was held (G3 8th audit A-2 이월 2(b): the bar's raise is
/// chosen again without it).
#[allow(clippy::too_many_arguments)]
fn part_sale(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    planned: &PlannedSell,
    price: DecisionPrice,
    swing_low: Option<Price>,
    read: &[EventId],
    source_seq: u64,
    under: &Under<'_>,
) -> Result<bool, ManageError> {
    use stock_strategy::playbook::profile::ProfileMark;
    let judgment = work.judgment;
    let code = planned
        .code
        .as_deref()
        .ok_or(ManageError::Internal("a sell row without its code"))?;
    let cause = Cause::from_code(code)?;
    let portion = planned.action.args.first().map(String::as_str);
    if part_qty(lot, portion)? <= 0 {
        mark_part_taken(lot, cause);
        work.output(super::super::ManageOutput::Recorded {
            position_id: lot.position_id.clone(),
            cause: Cause::Profile(ProfileMark::PartQtyZero),
            code: ProfileMark::PartQtyZero.code().to_owned(),
            detail: Some(format!(
                "{code}: {} of {} shares is none — taken, nothing sold",
                portion.unwrap_or("-"),
                lot.state.qty().raw()
            )),
            intent_id: None,
        });
        return Ok(true);
    }
    let sell = bar_sell(lot, planned, price, swing_low, read, source_seq)?;
    let before: Vec<String> = lot.memory.exits.keys().cloned().collect();
    effect::sell(work, lot, judgment, &sell, under)?;
    let registered = lot
        .memory
        .exits
        .iter()
        .any(|(intent, ticket)| ticket.cause == cause && !before.contains(intent));
    if registered {
        mark_part_taken(lot, cause);
    }
    Ok(registered)
}

/// `machines` with every sell action dropped (G3 8th audit A-2 이월 2(b)): what a bar whose
/// non-protective sell was held chooses its raise from again.
fn without_sells(machines: &[MachineDecisions]) -> Vec<MachineDecisions> {
    machines
        .iter()
        .map(|machine| MachineDecisions {
            machine: machine.machine.clone(),
            decided: machine
                .decided
                .iter()
                .map(|decided| Decided {
                    actions: decided
                        .actions
                        .iter()
                        .filter(|action| {
                            !matches!(
                                action.verb,
                                Verb::SellProtective
                                    | Verb::SellDiscretionary
                                    | Verb::SellReduce
                                    | Verb::SellGuard
                                    | Verb::SellPart
                            )
                        })
                        .cloned()
                        .collect(),
                    ..decided.clone()
                })
                .collect(),
            transition: machine.transition.clone(),
        })
        .collect()
}

/// The lanes the feature layer reads for `lot` on a bar.
pub(super) fn lanes<'a>(
    lot: &'a ManagedLot,
    input: &'a BarView<'_>,
    tf: Timeframe,
    sources: &'a Sources,
) -> LotLanes<'a> {
    LotLanes {
        lot,
        view: Some(input.view),
        bars: Some(input.bars),
        trigger_tf: tf,
        sources,
        extended: None,
    }
}

/// The level function a decided raise row names (its `raise_stop(<level>)`).
fn raise_level<'m>(machines: &'m [MachineDecisions], row: &RowRef) -> Option<&'m str> {
    machines
        .iter()
        .flat_map(|machine| machine.decided.iter())
        .filter(|decided| &decided.row == row)
        .flat_map(|decided| decided.actions.iter())
        .find(|action| action.verb == Verb::RaiseStop)
        .and_then(|action| action.args.first())
        .map(String::as_str)
}

/// The judged day's actual close settled (exit `d1_settled`: x10 records the judged print beside
/// it, x10u drops a latched X break the close does not confirm) — on every bar view the runner
/// hands the lot, before its own trigger bar is looked for: the D1 close comes on its provider
/// route at no bar of the lot's (2026-10-28, coordinator D: a KR lot's next M15 bar is the next
/// morning's 09:15, after the first prints that retry a latched sale; the runner hands the views
/// before the prints each tick).
fn settle_day(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    input: &BarView<'_>,
) -> Result<(), ManageError> {
    let judgment = work.judgment;
    let package = work.package(lot)?;
    if package.invalidation.is_none()
        || matches!(
            lot.state.phase(),
            PositionPhase::Closed | PositionPhase::Exiting | PositionPhase::UnknownRecovery
        )
        || lot.state.qty().raw() <= 0
        || lot.memory.contradicted
    {
        return Ok(());
    }
    let view = input.view;
    let Some((judged, settled_close, d1)) = judged_close(lot, view, input.calendar) else {
        return Ok(());
    };
    let tf = package.trigger_tf;
    let now = input.at.decision_at_ns();
    let account = gates_of(input.gates, lot)?;
    let judge = Judge::new(account, lot, view.session, now, input.calendar);
    let instrument = account
        .instruments
        .get(lot.instrument())
        .copied()
        .unwrap_or(InstrumentGates::UNKNOWN);
    let under = Under {
        gates: input.gates,
        account,
        instrument: &instrument,
        session: view.session,
        calendar: input.calendar,
        now,
        manage_ok: judge.session_ok,
        matching_ok: judge.matching_ok,
        context: judge.context(),
    };
    let close_facts = CloseFacts {
        in_span: false,
        date: None,
        x_close_to_record: true,
        settled_close: Some(settled_close),
    };
    let before = exit_state(lot);
    let decided = {
        let ctx = LotCtx {
            lot,
            package,
            instrument: &instrument,
            price: None,
            suspected: false,
            bar: None,
            close: Some(&close_facts),
            ext: None,
            command: None,
            invalidated: None,
            kill: None,
            now,
        };
        let lanes = lanes(lot, input, tf, &account.sources);
        let sources = lot_sources(
            judgment,
            Exit::ID,
            "d1_settled",
            &lanes,
            input.calendar,
            now,
        )?;
        let judged_matrix = matrix(
            judgment,
            Exit::ID,
            "d1_settled",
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
                event: Some("d1_settled".to_owned()),
            },
            &judged_matrix.atoms,
            now,
        )?
    };
    if decided
        .independent
        .iter()
        .any(|row| row.actions.iter().any(|action| action.verb == Verb::Record))
    {
        record_judged_close(work, lot, judged, settled_close, d1, &under)?;
    }
    // 2026-10-28 (coordinator D, x10u): the settled close holds X — a break the judged print
    // latched goes back to Holding, its sell no longer wanted.
    if let Outcome::Decided(decision) = &decided.chain
        && decision.next != before
    {
        set_exit_state(lot, decision.next);
        work.output(super::super::ManageOutput::Recorded {
            position_id: lot.position_id.clone(),
            cause: Cause::InvalidationJudgement,
            code: decision
                .code
                .clone()
                .ok_or(ManageError::Internal("an exit transition without its code"))?,
            detail: Some(format!(
                "the judged print {} broke X; the day's settled close {} holds it: the X sell \
                 is dropped, the lot held",
                judged.raw(),
                settled_close.raw()
            )),
            intent_id: None,
        });
    }
    Ok(())
}

/// A raise clipped under the break-even before the TP1 partial sold (the lead's PM-1a): the
/// record's code, and its episode mark in the lot's `unjudged` map.
const RAISE_CAPPED_BEFORE_TP1: &str = "PM_RAISE_CAPPED_BEFORE_TP1";
const RAISE_CAPPED_KEY: &str = "RAISE:CAPPED_BEFORE_TP1";

/// 2026-10-29 (the lead's PM-1a): the highest stop a raise may reach before the lot's first
/// partial at TP1 sold — one tick under the average plus the playbook's round trip, on the market's
/// grid; `None` once it sold, for an older lot past TP1 (guarded or lined), for a lot that is no
/// playbook lot on this bar, or off its scale.
fn pre_tp1_cap(lot: &ManagedLot, facts: &BarFacts) -> Option<Price> {
    if super::super::first_part_sold(lot)
        || matches!(
            lot.memory.tp.as_ref().map(|tp| tp.state.as_str()),
            Some("Guarded" | "Lined")
        )
    {
        return None;
    }
    let playbook = facts.playbook.as_ref()?;
    let average = lot.state.avg_price();
    let line = i128::from(average.raw())
        + i128::from(average.raw()) * i128::from(playbook.breakeven_cost_bps) / 10_000;
    let under = Price::new(i64::try_from(line - 1).ok()?, average.scale()).ok()?;
    stock_data::tick::round_to_market_tick(lot.market(), under, RoundMode::Down).ok()
}

/// The machines of one bar for `lot`, composed and acted on (module doc).
#[allow(clippy::too_many_lines)]
pub(in crate::composition::manage) fn bar_tick(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    input: &BarView<'_>,
) -> Result<(), ManageError> {
    let judgment = work.judgment;
    let package = work.package(lot)?;
    let tf = package.trigger_tf;
    if input.bars.capacity(tf).is_none() {
        return Err(ManageError::BarStoreUnfit(tf));
    }
    let view = input.view;
    settle_day(work, lot, input)?;
    let Some((capability, fact)) = view
        .facts
        .iter()
        .find(|(capability, _)| bar_timeframe(capability) == Some(tf))
    else {
        return Ok(());
    };
    let Some(bar) = input.bars.latest_completed(&view.instrument, tf) else {
        return Ok(());
    };
    if bar.provenance.occurred_at_ns != fact.occurred_at_ns
        || bar.provenance.revision != fact.revision
    {
        return Ok(());
    }
    let end = bar.provenance.occurred_at_ns;
    if matches!(
        lot.state.phase(),
        PositionPhase::Closed | PositionPhase::Exiting
    ) || lot.state.qty().raw() <= 0
        || lot.memory.first_fill_ns.is_some_and(|first| end <= first)
        || lot.memory.last_bar_end_ns.is_some_and(|last| end <= last)
    {
        return Ok(());
    }
    lot.memory.last_bar_end_ns = Some(end);
    if before_rebase(lot, end) {
        return Ok(());
    }
    let now = input.at.decision_at_ns();
    let account = gates_of(input.gates, lot)?;
    let judge = Judge::new(account, lot, view.session, now, input.calendar);
    if lot.memory.contradicted {
        hold(work, lot, Cause::Lattice, HoldReason::LotContradiction);
        return Ok(());
    }
    if lot.state.phase() == PositionPhase::UnknownRecovery {
        hold(work, lot, Cause::Lattice, HoldReason::UnknownRecovery);
        return Ok(());
    }
    let close = bar.bar.close();
    if suspect_unrebased(work, lot, account, close, now) {
        return Ok(());
    }
    let instrument = account
        .instruments
        .get(lot.instrument())
        .copied()
        .unwrap_or(InstrumentGates::UNKNOWN);
    let under = Under {
        gates: input.gates,
        account,
        instrument: &instrument,
        session: view.session,
        calendar: input.calendar,
        now,
        manage_ok: judge.session_ok,
        matching_ok: judge.matching_ok,
        context: judge.context(),
    };
    let params = match &package.grid {
        Grid::Swing(params) => params,
        Grid::Accumulate => {
            hold(work, lot, Cause::Lattice, HoldReason::NoStopAccumulate);
            return Ok(());
        }
    };
    if lot.state.stop().is_none() {
        return Err(lot.contract("a SWING lot without a stop"));
    }
    if close.scale() != lot.state.avg_price().scale() {
        return Err(lot.off_grid(format!("{tf} bars are not on its price grid")));
    }
    let quality = worse_of(
        view.capabilities
            .get(capability)
            .map_or(Quality::Missing, |state| state.quality),
        bar.provenance.quality,
    );
    let mut read = vec![fact_event_id(fact).map_err(tape_error)?];
    let swings = view
        .facts
        .get(&CapabilityId(SWINGS.to_owned()))
        .filter(|swings| actionable(swings.quality));
    let swing_low = match swings.and_then(|swings| swings.values.get(SWING_LOW).copied()) {
        Some(low) if low.scale() == close.scale() => Some(low),
        Some(_) => {
            return Err(lot.off_grid(format!("{SWINGS} is not on its price grid")));
        }
        None => None,
    };
    if let (Some(swings), Some(_)) = (swings, swing_low) {
        read.push(fact_event_id(swings).map_err(tape_error)?);
    }
    let price = DecisionPrice {
        price: close,
        quality,
        observed_ns: end,
    };
    let market = lot.market();
    let scale = lot.state.avg_price().scale();
    let align =
        |level: Price| -> Option<Price> { at_scale(align_stop(market, level).ok()?, scale) };

    // ── the deadline passed: the exit machine alone (its fallback) ──
    if deadline_passed(lot, now) {
        let before = exit_state(lot);
        let decided = {
            let ctx = LotCtx {
                lot,
                package,
                instrument: &instrument,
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
            let sources = lot_sources(
                judgment,
                Exit::ID,
                "bar",
                &lanes(lot, input, tf, &account.sources),
                input.calendar,
                now,
            )?;
            let judged = matrix(
                judgment,
                Exit::ID,
                "bar",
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
                    event: Some("bar".to_owned()),
                },
                &judged.atoms,
                now,
            )?
        };
        let machines = [MachineDecisions::of(&decided, before)];
        let no_level = |_: &str| -> Option<Price> { None };
        let settled = settle(
            &judgment.set().compose,
            &machines,
            &RaiseContext {
                mark: Some(close),
                stop: lot.state.stop(),
                level: &no_level,
                align: &align,
            },
        )?;
        if let Some(planned) = &settled.sell {
            let sell = bar_sell(lot, planned, price, swing_low, &read, view.delivery_seq)?;
            effect::sell(work, lot, judgment, &sell, &under)?;
        }
        return Ok(());
    }

    // ── observe ──
    if judge.session_ok {
        note_session(lot, input.calendar, now, package.invalidation.is_some());
        // Only data a decision may read moves the excursion.
        if actionable(quality) {
            let seen = if lot
                .memory
                .first_fill_ns
                .is_some_and(|first| bar.bar.ts_ns() >= first)
            {
                bar.bar.high()
            } else {
                close
            };
            lot.memory.high_water = Some(match lot.memory.high_water {
                Some(high) if high.raw() >= seen.raw() => high,
                _ => seen,
            });
        }
    }
    let forecast = exit_forecast(
        lot,
        view,
        input.bars,
        input.calendar,
        input.context,
        package,
        tf,
        close,
        now,
    );
    // ① this close against the frozen level: below extends the streak, at or above resets it.
    // Only a close a decision may read, in the manage window, counts; under a §4-1 focus watch
    // the close first moves the focus set, and ① counts — and is judged — only in the `X` zone.
    let mut x_focus = package.focus.is_none();
    if judge.session_ok && actionable(quality) {
        if let Some(focus) = &package.focus {
            observe_focus(work, lot, focus, params, close, Observation::Close, now)?;
            x_focus = in_invalidation_zone(lot, focus, close)?;
        }
        if let Some(level) = lot.memory.entry_structure_lo {
            lot.memory.below_streak = if package.focus.is_some() {
                focus_kernel::anticipatory_streak(lot.memory.below_streak, close, level, x_focus)
            } else if close.raw() < level.raw() {
                lot.memory.below_streak.saturating_add(1)
            } else {
                0
            };
        }
    }
    // The package's `X` buffer: the zone machine's guard and its lanes.
    let buffer_bps = package.invalidation.map(|policy| policy.buffer_bps);
    // STR-32 §2 PB-MOM: after its first session the lot is a swing whose hard stop is that
    // session's structure low — frozen at the first decision after it.
    if actionable(quality)
        && let Some(spec) = package.ladder
        && let Some(rule) = lot_rule(&spec, lot)
        && lot_playbook(lot, &rule) == Some(stock_strategy::playbook::Playbook::Mom)
        && let Some(first) = lot.memory.first_fill_ns
    {
        let tz = market_tz(market);
        let first_day = local_datetime(first, tz).date_naive();
        if local_datetime(now, tz).date_naive() > first_day {
            if lot.memory.mom_day_low.is_none() {
                lot.memory.mom_day_low =
                    mom_day_low(lot, input.bars, &rule, now, close.scale(), spec.pivot_bars);
                let unread = lot.memory.mom_day_low.is_none();
                note_unjudged(lot, "MOM_DAY_LOW", unread, now);
            }
            note_unjudged(lot, "MOM_M3_TRAIL", false, now);
        } else if now.saturating_sub(first) > 2 * 60_000_000_000 {
            let since = readable_bars(input.bars, lot.instrument(), Timeframe::M1, scale, now)
                .iter()
                .any(|(bar, _)| bar.ts_ns() >= first);
            note_unjudged(lot, "MOM_M3_TRAIL", !since, now);
        }
    }
    let ladder = match &package.ladder {
        Some(spec) if actionable(quality) => {
            Some(ladder_facts(lot, input.bars, spec, close.scale(), now)?)
        }
        _ => None,
    };
    let playbook = package.ladder.and_then(|spec| {
        let rule = lot_rule(&spec, lot)?;
        let params = playbook_pm::params(playbook_pm::variant_of(lot_playbook(lot, &rule)?));
        let tz = market_tz(market);
        let after = lot.memory.first_fill_ns.is_some_and(|first| {
            local_datetime(now, tz).date_naive() > local_datetime(first, tz).date_naive()
        });
        let trail_tf = match params.after_close {
            Some(after_close) if after => after_close.trail_tf,
            _ => params.trail_tf,
        };
        Some(PlaybookFacts {
            params,
            // FLOW-1018 §1-9 (lead 10-19): the market's round trip, not the package key.
            breakeven_cost_bps: stock_strategy::playbook::pm::round_trip_cost_bps(market),
            trail_tf,
        })
    });
    let is_playbook = playbook.is_some();
    // The zone machine's guard (the tag's zone step's): a playbook ladder lot's judgeable bar,
    // with its D1 structure, its fill and the package's X buffer.
    let first_fill = lot.memory.first_fill_ns;
    let zone_on = judge.session_ok
        && actionable(quality)
        && ladder
            .as_ref()
            .is_some_and(|(facts, _)| facts.daily_atr.is_some())
        && is_playbook
        && buffer_bps.is_some();
    let zone_lanes = match (zone_on, package.ladder, first_fill) {
        (true, Some(_), Some(_)) => ZoneLanes {
            buffer_bps,
            ..zone_lanes(input, lot, scale, now)
        },
        _ => ZoneLanes::default(),
    };
    let held = held_setups(view, scale);
    let daily = readable_bars(input.bars, lot.instrument(), Timeframe::D1, scale, now);
    let last_daily = daily.last().copied();
    let highest_d1_close = lot.memory.first_fill_ns.and_then(|first| {
        daily
            .iter()
            .filter(|(_, end)| *end > first)
            .map(|(daily, _)| daily.close())
            .max_by_key(|close| close.raw())
    });
    let facts = BarFacts {
        judgeable: judge.session_ok && actionable(quality),
        x_focus,
        forecast,
        ladder: ladder.as_ref().map(|(facts, _)| *facts),
        // 정민님 2026-10-21 "미장 불타기 켜라": both markets, by the same rules (SB-75 had turned
        // it on for a US playbook lot only).
        pyramid_on: true,
        playbook,
        zone: zone_lanes,
        event_bar_end_ns: bar.provenance.occurred_at_ns,
        prior_d1_low: last_daily.map(|(daily, _)| daily.low()),
        last_d1: last_daily.map(|(daily, end)| (daily.close(), end)),
        highest_d1_close,
        absorb_x: held.as_ref().and_then(|(_, named)| {
            named
                .iter()
                .find(|pair| pair.fired && pair.setup == "F4_ADVERSE_ABSORB_RECLAIM")
                .map(|pair| pair.invalidation)
        }),
        setups_as_of: held.as_ref().map(|(as_of, _)| *as_of),
    };

    // ── stage 1: the zone machine ──
    let mut zone = None;
    if zone_on && let Some(first) = first_fill {
        if let Some(fact) = zone_fact(view, first, now) {
            let id = fact_event_id(fact).map_err(tape_error)?;
            if !read.contains(&id) {
                read.push(id);
            }
        }
        zone = zone_stage(
            work,
            lot,
            package,
            input,
            &facts,
            price,
            (&instrument, account, &judge),
            ZoneRead {
                read: &read,
                now,
                source_seq: view.delivery_seq,
            },
        )?;
    }
    // The core invalidation (invalid.rs): a playbook package's lot whose playbook resolves to
    // none is said so (W2-8, 84 10-14 — never a silent skip); a playbook lot's freeze event.
    if judge.session_ok
        && actionable(quality)
        && let Some(rule) = package.ladder.and_then(|spec| lot_rule(&spec, lot))
    {
        let unresolved = lot_playbook(lot, &rule).is_none();
        note_unjudged_cause(lot, "INVALIDATION", "PLAYBOOK_UNRESOLVED", unresolved, now);
    }
    let invalid = if is_playbook {
        Some(super::invalid::decide(
            work,
            lot,
            package,
            input,
            &facts,
            price,
            (&instrument, account),
            now,
        )?)
    } else {
        None
    };
    let higher_low_end = ladder.and_then(|(_, end)| end);
    // The PB-BRK breakout bar is frozen at the first decision after the fill.
    if actionable(quality) {
        freeze_breakout(lot, input.bars, close.scale(), now);
    }
    // FLOW-1018 §1-6: a playbook lot's protected zone, taken or kept; §1-7: its TP lines, drawn
    // once (manage.rs).
    if actionable(quality)
        && let Some(spec) = package.ladder
        && let Some(rule) = lot_rule(&spec, lot)
        && let Some(playbook) = lot_playbook(lot, &rule)
    {
        let atr = ladder.and_then(|(facts, _)| facts.daily_atr);
        let buffer = i64::from(buffer_bps.unwrap_or(0));
        // FLOW-1018 §1-7 '구현 10-18 — 프로필': the profile first (set before the TP lines are
        // drawn: its source reads whether an earlier binary drew them), then its judgments.
        profile::observe_profile(work, lot, playbook, &account.sources, input.calendar, now);
        // G2 strategy audit M7 (lead 10-18): a lot the first grade decided day withdraws its
        // ladder legs — the planned written off, the resting cancelled (buys; the one-sale rule
        // is untouched) — under the decision's record.
        if profile::legs_withdrawal_due(lot) {
            let decision = Decision {
                cause: Cause::Profile(stock_strategy::playbook::profile::ProfileMark::Decided),
                actor: stock_domain::human::ActionActor::Auto,
                facts: read.clone(),
                class: stock_runtime::queue::PriorityClass::Position,
                source_seq: view.delivery_seq,
                at_ns: now,
                account,
                context: judge.context(),
            };
            withdraw_legs(work, lot, &decision, CancelReason::DayProfileWithdrawsLegs)?;
        }
        observe_protected_zone(lot, view, playbook, close, (atr, buffer), now);
        observe_tp_lines(
            work,
            lot,
            (view, &mut read),
            input.bars,
            (spec.pivot_bars, close.scale()),
            now,
        )?;
        profile::observe_surge(work, lot, input.bars, (close, bar.bar.ts_ns()), now);
        profile::observe_climax(work, lot, input.bars, &account.sources, now);
        profile::observe_band(
            work,
            lot,
            (view, &mut read),
            input.bars,
            &account.sources,
            (
                buffer,
                stock_strategy::playbook::pm::round_trip_cost_bps(lot.market()),
            ),
            input.calendar,
            now,
        )?;
    }
    note_guard_covers(work, lot);
    // FLOW-1018 §1-8: the held instrument's setup signals, recorded once per judged session.
    if actionable(quality) {
        observe_held_setups(work, lot, view);
    }

    // ── the machines ──
    let exit_before = exit_state(lot);
    let (machines, exit_next, levels) = {
        let ctx = LotCtx {
            lot,
            package,
            instrument: &instrument,
            price: Some(price),
            suspected: false,
            bar: Some(&facts),
            close: None,
            ext: None,
            command: None,
            invalidated: None,
            kill: None,
            now,
        };
        let sources = lot_sources(
            judgment,
            Exit::ID,
            "bar",
            &lanes(lot, input, tf, &account.sources),
            input.calendar,
            now,
        )?;
        let judged = matrix(
            judgment,
            Exit::ID,
            "bar",
            std::slice::from_ref(&ctx),
            sources,
            now,
        )?;
        let exit = decide_lot(
            &work.traces,
            lot,
            &judgment.set().exit,
            Subject {
                state: exit_before,
                event: Some("bar".to_owned()),
            },
            &judged.atoms,
            now,
        )?;
        let sources = lot_sources(
            judgment,
            Pm::ID,
            "bar",
            &lanes(lot, input, tf, &account.sources),
            input.calendar,
            now,
        )?;
        let judged = matrix(
            judgment,
            Pm::ID,
            "bar",
            std::slice::from_ref(&ctx),
            sources,
            now,
        )?;
        let pm = decide_lot(
            &work.traces,
            lot,
            &judgment.set().pm,
            Subject {
                state: PmState::Live,
                event: Some("bar".to_owned()),
            },
            &judged.atoms,
            now,
        )?;
        let levels: Vec<(&str, Price)> = BAR_LEVELS
            .into_iter()
            .filter_map(|name| {
                level(name, &ctx, &judged.row(0))
                    .and_then(|price| at_scale(price, scale))
                    .map(|price| (name, price))
            })
            .collect();
        let exit_next = match &exit.chain {
            Outcome::Decided(decision) => Some(decision.next),
            Outcome::Unjudged { .. } => None,
        };
        (
            vec![
                MachineDecisions::of(&exit, exit_before),
                MachineDecisions::of(&pm, PmState::Live),
            ],
            exit_next,
            levels,
        )
    };
    if let Some(next) = exit_next.filter(|next| *next != exit_before) {
        set_exit_state(lot, next);
    }
    let priced = |name: &str| -> Option<Price> {
        levels
            .iter()
            .find(|(held, _)| *held == name)
            .map(|(_, price)| *price)
    };
    let mut machines = machines;
    // The core invalidation, decided where invalid_step ran (invalid.rs).
    let readings = match invalid {
        Some((decided, readings)) => {
            machines.push(decided);
            readings
        }
        None => Default::default(),
    };
    if let Some(stage) = zone {
        machines.extend(stage.machines);
    }
    let settled = settle(
        &judgment.set().compose,
        &machines,
        &RaiseContext {
            mark: Some(close),
            stop: lot.state.stop(),
            level: &priced,
            align: &align,
        },
    )?;
    // The zone's effects were stage 1's; the core invalidation's are applied below.
    if let Some((row, action)) = settled
        .effects
        .iter()
        .filter(|(row, _)| !row.machine.starts_with("zone.") && row.machine != Invalid::ID)
        .find(|(_, action)| action.verb != Verb::Emit)
    {
        return Err(ManageError::Judgment(format!(
            "{row}: `{}` is not acted on a bar",
            action.verb.spelling()
        )));
    }
    // FLOW-1018 §1-6: the protected zone's reclaim invalidated (pm `b1f`, the feature's own
    // `confirm::reclaim` verdict) — retired as failed; the next zone is looked for on the next bar.
    let zone_failed = machines
        .iter()
        .filter(|machine| machine.machine == Pm::ID)
        .flat_map(|machine| machine.decided.iter())
        .any(|decided| decided.row.row == "b1f");
    if zone_failed
        && let Some(zone) = lot
            .memory
            .protected_zone
            .as_mut()
            .filter(|zone| zone.open())
    {
        zone.failed = true;
    }
    // The core invalidation's records and withdrawals, before the bar's sell as invalid_step's
    // were — none on a bar whose sell is the zone's take-profit (lead 10-14 Q4).
    let zone_sell = settled
        .sell
        .as_ref()
        .is_some_and(|planned| planned.row.machine.starts_with("zone."));
    if !zone_sell
        && let Some(invalid) = machines
            .iter()
            .find(|machine| machine.machine == Invalid::ID)
    {
        super::invalid::apply(
            work,
            lot,
            invalid,
            &readings,
            &priced,
            (&judge, account),
            ZoneRead {
                read: &read,
                now,
                source_seq: view.delivery_seq,
            },
        )?;
    }

    // FIX-1028: a bar that does not sell the anticipatory stop withdraws its wait on the market's
    // data — the decision it waited on no longer stands.
    let anticipatory = Some(Cause::AnticipatoryStop.code());
    if settled
        .sell
        .as_ref()
        .and_then(|planned| planned.code.as_deref())
        != anticipatory
    {
        super::super::drop_quote_wait(lot, Cause::AnticipatoryStop);
    }

    // ── the sell ──
    let mut settled = settled;
    let mut sell_held = false;
    if let Some(planned) = settled.sell.clone() {
        // FLOW-1018 §1-7 '구현 10-18 — 프로필': a profile's partial take-profit (x12, x13).
        let acted = if planned.action.verb == Verb::SellPart {
            part_sale(
                work,
                lot,
                &planned,
                price,
                swing_low,
                &read,
                view.delivery_seq,
                &under,
            )?
        } else {
            let sell = bar_sell(lot, &planned, price, swing_low, &read, view.delivery_seq)?;
            effect::sell(work, lot, judgment, &sell, &under)?
        };
        let protective = matches!(planned.action.verb, Verb::SellProtective | Verb::SellGuard);
        if acted || protective {
            return Ok(());
        }
        // G3 8th audit A-2 이월 2(b) (lead 10-19): a non-protective sell the gate held is not the
        // bar's decision — the raise is chosen again without it (the stop still moves up), and
        // nothing else of a sell bar (no add, no new legs) follows.
        let raises_only = without_sells(&machines);
        let again = settle(
            &judgment.set().compose,
            &raises_only,
            &RaiseContext {
                mark: Some(close),
                stop: lot.state.stop(),
                level: &priced,
                align: &align,
            },
        )?;
        settled.raise = again.raise;
        settled.raise_moves_stop = again.raise_moves_stop;
        sell_held = true;
    }

    // ── D3: a holding revision's legs, on a bar that sells nothing (zone.rs) ──
    if zone_on && !sell_held {
        lay_revised(
            work,
            lot,
            (&instrument, account, &judge),
            ZoneRead {
                read: &read,
                now,
                source_seq: view.delivery_seq,
            },
        )?;
    }

    // ── the raise ──
    let mut raised = false;
    if let Some(planned) = settled.raise.as_ref().filter(|_| settled.raise_moves_stop) {
        let mut to = align(planned.level)
            .ok_or(ManageError::Internal("a raise compose moved off its grid"))?;
        // 2026-10-29 (the lead's PM-1a, the YouTube rulebook): before the lot's first partial at
        // TP1 sold, no raise reaches the average plus the round trip — clipped one tick under that
        // line, its structural part landing (recorded once an episode); an older lot past TP1
        // (guarded or lined) is not clipped.
        let mut clipped_away = false;
        match pre_tp1_cap(lot, &facts) {
            Some(cap) if cap.scale() == to.scale() && to.raw() > cap.raw() => {
                if lot
                    .memory
                    .unjudged
                    .insert(RAISE_CAPPED_KEY.to_owned(), now)
                    .is_none()
                {
                    work.output(super::super::ManageOutput::Recorded {
                        position_id: lot.position_id.clone(),
                        cause: Cause::Lattice,
                        code: RAISE_CAPPED_BEFORE_TP1.to_owned(),
                        detail: Some(format!(
                            "{}: the stop {} clipped to {} - one tick under the average plus the \
                             round trip until the TP1 partial sells",
                            planned.row.row,
                            to.raw(),
                            cap.raw()
                        )),
                        intent_id: None,
                    });
                }
                clipped_away = lot
                    .state
                    .stop()
                    .is_some_and(|stop| stop.scale() == cap.scale() && stop.raw() >= cap.raw());
                to = cap;
            }
            _ => {
                lot.memory.unjudged.remove(RAISE_CAPPED_KEY);
            }
        }
        let code = planned
            .code
            .as_deref()
            .ok_or(ManageError::Internal("a raise row without its code"))?;
        // STR-32 WP6: a playbook raise says why the stop went there — `pm_reason_<code>` = 1
        // and the variant's level before alignment (`pm_level`). The core invalidation's raise
        // as the variant's proposal did (`StructureBreakeven`, its row's code the reason); the
        // zone raises nothing since 2026-10-28 (coordinator C).
        let proposed = planned.row.machine.as_str() == "invalid";
        let mut notes = Vec::new();
        if let Some(playbook) = &facts.playbook {
            let reason = if proposed {
                Some(code)
            } else {
                match raise_level(&machines, &planned.row) {
                    // FLOW-1018 §1-6: the support-confirmed raise — a true break-even or not.
                    Some("protected_zone_lo_less_cushion") => {
                        Some(playbook_pm::STRUCTURE_SUPPORT_CONFIRMED_CODE)
                    }
                    Some("breakeven_after_tp1") => Some(playbook_pm::BREAKEVEN_AFTER_TP1_CODE),
                    Some("trail_swing_low") => Some(playbook_pm::record_code(
                        RaiseReason::SwingLow,
                        &playbook.params,
                        playbook.trail_tf,
                    )),
                    Some("mom_day_low") => Some(playbook_pm::MOM_DAY_LOW_CODE),
                    Some("overheat_tighten_level") => Some(playbook_pm::OVERHEAT_TIGHTEN_CODE),
                    Some("absorb_x_less_cushion") => Some(playbook_pm::ABSORB_FLOOR_CODE),
                    // FLOW-1018 §1-7 '구현 10-18 — 프로필'.
                    Some("swing_trail_level") => Some(playbook_pm::SWING_LOW_D1_CODE),
                    Some("band_floor_less_cushion") => Some(playbook_pm::BAND_BREAKOUT_FLOOR_CODE),
                    // G2 strategy audit L2: the day lot's intraday climax bar's low.
                    Some("day_climax_low") => Some(playbook_pm::DAY_CLIMAX_CODE),
                    // FIX-1025 H6: the pullback-low pyramid's stop, raised with its add.
                    Some("pyramid_pullback_stop") => Some(playbook_pm::PYRAMID_PULLBACK_STOP_CODE),
                    _ => None,
                }
            };
            if let Some(reason) = reason {
                notes.push(
                    NumericObservation::new(
                        format!("pm_reason_{}", reason.to_ascii_lowercase()),
                        1,
                        0,
                    )
                    .map_err(tape_error)?,
                );
                notes.push(observation("pm_level", planned.level)?);
            }
        }
        let raise = Raise {
            cause: if proposed {
                Cause::Rule(Rule::StructureBreakeven)
            } else {
                Cause::from_code(code)?
            },
            to,
            price,
            structure_low: swing_low,
            facts: read.clone(),
            source_seq: view.delivery_seq,
            notes,
        };
        // 2026-10-28: a raise the room floor holds leaves the stop where it stands — the bar goes
        // on to its add, decided on that stop (compose's), as on a bar with no raise.
        let without_room = effect::raise_without_room(lot, &raise).is_some();
        if clipped_away {
            // The clipped level is no raise: the stop stands, the bar goes on to its add.
        } else if effect::raise(work, lot, judgment, &raise, &under)? {
            raised = true;
        } else if !without_room {
            // A held raise: nothing more on this bar (`bar_step`).
            return Ok(());
        }
        // FLOW-1018 §1-6: a support-confirmed raise uses its zone; the next is looked for over it.
        if raised
            && planned.row.machine == Pm::ID
            && planned.row.row.starts_with("b1s_")
            && let Some(zone) = lot.memory.protected_zone.as_mut()
        {
            zone.used = true;
        }
    }
    // A bar whose sell was held adds nothing (compose step 1).
    if sell_held {
        return Ok(());
    }

    // ── the add ──
    let asks = if raised && is_playbook {
        // S30: the add rows decided again on the raised stop.
        let ctx = LotCtx {
            lot,
            package,
            instrument: &instrument,
            price: Some(price),
            suspected: false,
            bar: Some(&facts),
            close: None,
            ext: None,
            command: None,
            invalidated: None,
            kill: None,
            now,
        };
        let sources = lot_sources(
            judgment,
            Pm::ID,
            "bar",
            &lanes(lot, input, tf, &account.sources),
            input.calendar,
            now,
        )?;
        let judged = matrix(
            judgment,
            Pm::ID,
            "bar",
            std::slice::from_ref(&ctx),
            sources,
            now,
        )?;
        let pm = decide_lot(
            &work.traces,
            lot,
            &judgment.set().pm,
            Subject {
                state: PmState::Live,
                event: Some("bar".to_owned()),
            },
            &judged.atoms,
            now,
        )?;
        // The zone's asks stand: they read no stop.
        MachineDecisions::of(&pm, PmState::Live)
            .decided
            .into_iter()
            .flat_map(|decided| {
                decided
                    .actions
                    .iter()
                    .filter(|action| action.verb == Verb::AskAdd)
                    .map(|action| (decided.row.clone(), action.clone(), decided.code.clone()))
                    .collect::<Vec<(RowRef, Action, Option<String>)>>()
            })
            .chain(
                settled
                    .asks
                    .iter()
                    .filter(|(row, _, _)| row.machine == ZoneAdd::ID)
                    .cloned(),
            )
            .collect()
    } else {
        settled.asks.clone()
    };
    let plan = compose_add(&judgment.set().compose, settled, asks, is_playbook)?;
    let Some(add) = plan.add else {
        if !raised && judge.session_ok {
            // Nothing decided: the bar's price reaches the reducer where it may arm (S25).
            lot.memory.last_hold = None;
            if arms(quality) {
                feed_price(
                    work,
                    lot,
                    now,
                    view.delivery_seq,
                    close,
                    swing_low,
                    quality,
                    &read,
                    &HoldPolicy,
                )?;
            }
        }
        return Ok(());
    };
    // FLOW-1018 §1-5 rule 4: the absorption add is sized and sent by its own lines.
    let absorb_asked = add
        .action
        .args
        .first()
        .is_some_and(|arg| arg == playbook_pm::ABSORB_ADD_CODE);
    let mut absorb_refused = None;
    let (verdict, absorb) = {
        let ctx = LotCtx {
            lot,
            package,
            instrument: &instrument,
            price: Some(price),
            suspected: false,
            bar: Some(&facts),
            close: None,
            ext: None,
            command: None,
            invalidated: None,
            kill: None,
            now,
        };
        let wrong = |cause: String| ManageError::Judgment(format!("{}: {cause}", add.row));
        let geometry = ctx
            .add_geometry()
            .map_err(wrong)?
            .ok_or(ManageError::Internal(
                "an add asked of a lot no rule may judge",
            ))?;
        let inputs = ctx
            .add_inputs(&geometry)
            .map_err(wrong)?
            .ok_or(ManageError::Internal(
                "an add asked of a lot with no pyramid book",
            ))?;
        let ladder_params = ctx.v4().ok_or(ManageError::Internal(
            "an add asked of a lot with no ladder",
        ))?;
        if absorb_asked {
            // The row asked it on these very inputs (`absorb_add_within_initial_r`, the raised
            // stop): at most the trim's shares, within the frozen 1R; the reducer's own block
            // judges it again.
            let qty = ctx.absorb_qty().map_err(wrong)?.unwrap_or(0);
            let grant = ctx.absorb_grant();
            match (qty >= 1, grant) {
                (true, Some(grant)) => (
                    PyramidVerdict::Add {
                        qty: stock_domain::numeric::Qty::new(qty, 0)?,
                        limit: inputs.mark,
                        projected_stop: inputs.current_stop,
                    },
                    Some(grant),
                ),
                (_, grant) => {
                    absorb_refused = Some(if grant.is_none() {
                        "no grant: the trim is not done or sold nothing, or the reclaim's floor \
                         is unreadable"
                            .to_owned()
                    } else {
                        format!(
                            "sized {qty} shares: the trim's sold shares and the frozen 1R over the \
                             raised stop leave none"
                        )
                    });
                    (
                        PyramidVerdict::Refused(PyramidRefusal::AddQtyBelowOne),
                        None,
                    )
                }
            }
        } else {
            let verdict = match &facts.playbook {
                Some(playbook) => {
                    propose_playbook_add(&inputs, playbook.params.max_adds, &ladder_params)?
                }
                None => {
                    let structure = facts.ladder.unwrap_or(EMPTY_LADDER_FACTS);
                    let add_facts = structure
                        .add
                        .ok_or(ManageError::Internal("a structural add without its high"))?;
                    propose_structural_add(
                        &inputs,
                        &add_facts,
                        structure.daily_atr,
                        &ladder_params,
                    )?
                }
            };
            (verdict, None)
        }
    };
    let PyramidVerdict::Add { qty, limit, .. } = verdict else {
        if absorb_asked {
            // Never dropped unsaid: the absorption add the row asked could not be sized here.
            hold_with(
                work,
                lot,
                Cause::Rule(Rule::Pyramid),
                HoldReason::AddRefused,
                absorb_refused.map(|why| format!("{}: {why}", playbook_pm::ABSORB_ADD_CODE)),
            );
        }
        return Ok(());
    };
    let absorb_filing = absorb.as_ref().map(|grant| grant.filing.clone());
    let adds_before = lot.state.pyramid_book().map(|book| book.adds_taken);
    super::pyramid::pyramid_add(
        work,
        lot,
        &judge,
        &under,
        price,
        &PyramidBar {
            close,
            swing_low,
            quality,
            read: &read,
            source_seq: view.delivery_seq,
            now,
            forecast,
            qty,
            limit,
            structural: package.ladder.is_some(),
            // The ask's trigger (a playbook variant's, the zone's); a §7-1b add has none.
            trigger: add
                .action
                .args
                .first()
                .filter(|arg| arg.as_str() != "STRUCTURAL")
                .cloned(),
            absorb,
        },
    )?;
    // FLOW-1018 §1-5 rule 4: once a filing — the absorption add that went names its rung.
    if let Some(filing) = absorb_filing
        && lot.state.pyramid_book().map(|book| book.adds_taken) > adds_before
        && let Some(rung) = lot
            .state
            .ladder()
            .rungs()
            .iter()
            .rev()
            .find(|rung| rung.absorb().is_some())
    {
        let rung = rung.id().as_str().to_owned();
        lot.memory.absorb_adds.insert(filing, rung);
    }
    // FIX-1025 H6: the pullback-low pyramid's next D1 pullback counts from the add taken.
    if lot.state.pyramid_book().map(|book| book.adds_taken) > adds_before {
        lot.memory.last_add_ns = Some(now);
    }
    // §7-1b: one daily higher low brings at most one structural add.
    if package.ladder.is_some()
        && lot.state.pyramid_book().map(|book| book.adds_taken) > adds_before
    {
        lot.memory.ladder_add_pivot_ns = higher_low_end;
        // FLOW-1018 §1-7 pyramid guard 2: the next add counts its pullback from this one.
        if let Some(tp) = lot.memory.tp.as_mut() {
            tp.pyramid_since_ns = Some(now);
        }
    }
    Ok(())
}
