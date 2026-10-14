//! The zone machine on a held playbook lot's bar (preservation map B.2 `zone_step` /
//! `zone_decide`, design appendix A, TRADING-PIPELINE §12-1): stage 1 of the bar — four
//! sub-machines over the lot's zone memory, decided and acted on before the core invalidation,
//! the exit and the pm machines read what they moved (stage 2, `bar.rs`; lead 10-14: a breakout's
//! new X and its withdrawn legs are what they read, as the tag's zone step ran first).
//!
//! # Order (the tag's one event a bar)
//!
//! 1. The memory, created on the first bar with X and H (the scenario's revision, the cushion
//!    `X − H`); a lot with neither has no zone machine.
//! 2. `zone.tp`, `zone.resist` and `zone.support` on the bar-start memory — the resistance side's
//!    breakout or rejection excludes the retest, a retest a new watch (row conditions, lead 10-14
//!    Q2). A row left undecided holds under its cause; a broken band waiting for its retest
//!    notes `ZONE_RETEST:M1_LANE_EMPTY` while the M1 lane is empty (CODEMAP A11).
//! 3. Their moves and effects, in the tag's order — the memory (a watch takes the band, the
//!    touch, a breakout's X', the broken band and the add it asks, a rejection's take-profit
//!    waiting), the scenario's revision (`scenario` s5 / s6 on the revision compose derives from
//!    the row: its `SCENARIO_REVISION` link), the event's record (the band's numbers and the
//!    row's emits), the legs a breakout withdraws (`LEGS_WITHDRAWN_ON_ZONE_BREAKOUT`). A weak
//!    rejection (r5) is recorded once stage 2 priced the variant's raises its record compares
//!    (lead 10-14 measurement: subsumed, under the stop). A take-profit given up (t3) is
//!    recorded. The M15 bar judged moves on.
//! 4. `zone.add` on the moved memory: a pending add is asked while no add was taken since and
//!    the close stays over the support (a2b, a2r), else dropped (a1) — the event's add is asked
//!    on its own bar, as the tag's post-processing did.
//!
//! Compose takes the zone's sell (r3, t2: the tag's early exit), raise (r1 `h_prime`, r5 the M15
//! trail) and add with the other machines' (`bar.rs`).
//!
//! # D3 — the holding revision's legs (`STRATEGY.md` §7-3 "새 E·새 다리", lead 10-14)
//!
//! A breakout's revision (`scenario` s5 `ladder.revise(revised_legs)`) lays new legs under the
//! band it broke: the setup ladder's own tranche rule (`plan_setup_ladder`) over `E′` (the band's
//! high, down onto the tick grid), `X′` and the lot's stop as it stands (`H′` once the
//! breakout's raise went through — the stop the reducer checks the legs against), sized on the
//! 1R the lot has left (`initial_risk_1r − total_committed_risk`), the instrument's notional cap
//! (the account's, or a profile lot's own) less what it holds, and 1 % of ADV; every tranche a
//! ladder leg (`z<rev>l<n>`), sent later by the ladder's l9 / l11. They wait (`revise` in the
//! zone memory, the reason recorded once each) while an old leg's order works, the breakout's
//! own add is still asked or a pyramid add is live — the breakout's add goes first (the tag's
//! order; its plan withdrawal would write off legs laid before it) — while a buy is unknown, and
//! while the cap is unknown. A bar that sells lays nothing (compose); the lot leaving, its
//! scenario invalidated, a kill engaged or a later breakout's revision drops a waiting one
//! (recorded). No room in the 1R, the cap or ADV records `LADDER_REVISE_NO_ROOM`; a refusal of
//! the kernel or the reducer `LADDER_REVISE_REFUSED{reason}`.

use stock_data::tick::round_to_market_tick;
use stock_domain::human::ActionActor;
use stock_domain::numeric::{Price, Qty, RoundMode};
use stock_domain::scenario::ScenarioRevisionKind;
use stock_features::DecisionPrice;
use stock_judge::columns::input_missing;
use stock_judge::machines::{
    ExitState, Scenario, ZoneAddState, ZoneResist, ZoneResistState, ZoneSupport, ZoneSupportState,
    ZoneTp, ZoneTpState,
};
use stock_judge::{
    ComposeOrder, Decision as RowDecision, Decisions, Machine, MachineDecisions, Outcome,
    RevisionKind, RowRef, Subject, Table, Verb, decide_batch,
};
use stock_position::{
    HoldPolicy, Invariant, KillState, PositionError, PositionEvent, PositionPhase, RevisedLeg,
    RungId, RungKind,
};
use stock_runtime::event::EventId;
use stock_runtime::queue::PriorityClass;
use stock_runtime::tape::{NumericObservation, StepItem, StepKind, TapeLink};
use stock_strategy::playbook::pm::{ZONE_ADD_BREAKOUT_CODE, ZONE_ADD_RETEST_CODE};
use stock_strategy::policy_params::PPM;
use stock_strategy::swing_ladder::{LadderRefusal, SetupLadderInput, plan_setup_ladder};

use stock_data::bar::Bar;
use stock_data::structure::SwingKind;
use stock_data::structure::market_structure::fractal_pivots;
use stock_domain::arrow_schema::Timeframe;

use super::super::{
    ADV_PARTICIPATION_BP, AccountGates, BP, BarView, Cause, Decision, InstrumentGates, Judge,
    ManageError, ManageOutput, ManagedLot, PmPackage, Work, ZONE_REJECT_BEFORE_START,
    ZONE_TP_MIN_STRENGTH_MILLI, ZoneBand, ZoneMark, ZoneMemory, ZoneRevise, framed_digest,
    note_unjudged, observation, pm_link, readable_bars, reduce, roll_minutes, tape_error,
    withdraw_zone_legs,
};
use super::bar::{BarFacts, lanes};
use super::lot::LotCtx;
use super::memory::{
    exit_state, scenario_state, zone_add_state, zone_resist_state, zone_support_state,
    zone_tp_state,
};
use super::pyramid::instrument_cap_ppm;
use super::{Judged, hold_unjudged, lanes_unread, lot_sources, matrix};

/// What a zone decision read and when: its links' facts and order.
#[derive(Clone, Copy)]
pub(super) struct ZoneRead<'a> {
    /// The bar's read set (the `STRUCTURE.CONFLUENCE` fact among it).
    pub(super) read: &'a [EventId],
    /// The decision instant.
    pub(super) now: i64,
    /// The bar's delivery sequence.
    pub(super) source_seq: u64,
}

/// What stage 1 leaves the bar.
pub(super) struct ZoneStage {
    /// The four sub-machines' decisions: compose ranks their sell, raise and add.
    pub(super) machines: Vec<MachineDecisions>,
    /// A weak rejection (r5) whose revision and record wait for stage 2's variant raises.
    pub(super) weak: Option<WeakReject>,
}

/// A weak rejection's revision and record, written by [`finish_weak`].
pub(super) struct WeakReject {
    /// Its band.
    band: ZoneBand,
    /// Its row's emits.
    emits: Vec<String>,
    /// The zone's take-profit waiting before the bar (the record's `zone_take_profit`).
    take_profit_before: bool,
}

/// The emits the band's numbers cover ([`zone_notes`]).
const BAND_NOTES: [&str; 6] = [
    "zone_rev",
    "zone_lo",
    "zone_hi",
    "zone_strength",
    "zone_x",
    "zone_h",
];

/// The facts of a bar the zone machine reads beyond the lot (the bar's lanes, `bar.rs`).
#[derive(Clone, Copy, Debug, Default)]
pub(in crate::composition::manage) struct ZoneLanes {
    /// The latest completed M15 bar's end.
    pub(super) m15_end: Option<i64>,
    /// The latest confirmed M15 swing low since the fill (`fractal_pivots`; r5's trail).
    pub(super) trail: Option<Price>,
    /// The latest M5 close of the M1 lane (`roll_minutes`; the breakout's record).
    pub(super) m5_close: Option<Price>,
    /// A sell of the lot's account and instrument works (`Work::sell_working`).
    pub(super) sell_working: bool,
    /// The package's `X` buffer in bp (the breakout's `X'`).
    pub(super) buffer_bps: Option<u32>,
}

/// One zone sub-machine decided on the bar for `lot` (stage 1's matrix, one subject).
#[allow(clippy::too_many_arguments)]
fn decide<M: Machine>(
    work: &Work<'_>,
    lot: &ManagedLot,
    package: &PmPackage,
    input: &BarView<'_>,
    facts: &BarFacts,
    price: DecisionPrice,
    (instrument, account): (&InstrumentGates, &AccountGates),
    (table, state, now): (&Table<M>, M::State, i64),
) -> Result<(Decisions<M>, Judged), ManageError> {
    let judgment = work.judgment;
    let ctx = LotCtx {
        lot,
        package,
        instrument,
        price: Some(price),
        suspected: false,
        bar: Some(facts),
        close: None,
        ext: None,
        command: None,
        invalidated: None,
        kill: None,
        now,
    };
    let sources = lot_sources(
        judgment,
        M::ID,
        "bar",
        &lanes(lot, input, package.trigger_tf, &account.sources),
        input.calendar,
        now,
    )?;
    let judged = matrix(
        judgment,
        M::ID,
        "bar",
        std::slice::from_ref(&ctx),
        sources,
        now,
    )?;
    let decided = decide_batch(
        table,
        &[Subject {
            state,
            event: Some("bar".to_owned()),
        }],
        &judged.atoms,
    )?
    .into_iter()
    .next()
    .ok_or(ManageError::Internal("a zone decision for no lot"))?;
    Ok((decided, judged))
}

/// Stage 1 of `lot`'s bar (module doc); `None` for a lot the zone machine does not run on (no X
/// or H to start its memory from).
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub(super) fn zone_stage(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    package: &PmPackage,
    input: &BarView<'_>,
    facts: &BarFacts,
    price: DecisionPrice,
    (instrument, account, judge): (&InstrumentGates, &AccountGates, &Judge),
    zread: ZoneRead<'_>,
) -> Result<Option<ZoneStage>, ManageError> {
    let judgment = work.judgment;
    let now = zread.now;
    let set = judgment.set();
    // 1. The memory.
    if lot.memory.zone.is_none() {
        let (Some(x), Some(h)) = (lot.memory.entry_structure_lo, lot.state.initial_stop()) else {
            return Ok(None);
        };
        lot.memory.zone = Some(ZoneMemory {
            rev: lot.state.pin().originating_scenario_revision(),
            cushion: x.raw().saturating_sub(h.raw()).max(0),
            ..ZoneMemory::default()
        });
    }
    let gates = (instrument, account);

    // 2. The take-profit, the resistance and the support on the bar-start memory.
    let tp_before = zone_tp_state(lot);
    let resist_before = zone_resist_state(lot);
    let support_before = zone_support_state(lot);
    let (tp, _) = decide(
        work,
        lot,
        package,
        input,
        facts,
        price,
        gates,
        (&set.zone_tp, tp_before, now),
    )?;
    let (resist, resist_judged) = decide(
        work,
        lot,
        package,
        input,
        facts,
        price,
        gates,
        (&set.zone_resist, resist_before, now),
    )?;
    let (support, support_judged) = decide(
        work,
        lot,
        package,
        input,
        facts,
        price,
        gates,
        (&set.zone_support, support_before, now),
    )?;
    hold_unjudged(work, lot, Cause::Lattice, &tp);
    hold_unjudged(work, lot, Cause::Lattice, &resist);
    hold_unjudged(work, lot, Cause::Lattice, &support);
    // CODEMAP A11: a broken band waits for its retest on M5 rolled from the M1 lane — an empty
    // lane says so rather than never firing unseen.
    if support_before == ZoneSupportState::Broken {
        let empty = input_missing("bars_m1");
        let unread = support_judged
            .atoms
            .causes("m5_reclaim_band", 0)
            .iter()
            .any(|cause| *cause == empty);
        note_unjudged(lot, "ZONE_RETEST", unread, now);
    }

    // 3. The moves and their effects.
    let resist_res1 = res1_band(&resist_judged);
    let mut weak = None;
    if let Outcome::Decided(decision) = &resist.chain {
        weak = act(
            work,
            lot,
            facts,
            price,
            (judge, account),
            zread,
            Acted {
                machine: ZoneResist::ID,
                decision,
                moved: (decision.next != resist_before).then_some(decision.next),
                res1: resist_res1.as_ref(),
            },
        )?;
    }
    if let Outcome::Decided(decision) = &support.chain {
        act(
            work,
            lot,
            facts,
            price,
            (judge, account),
            zread,
            Acted {
                machine: ZoneSupport::ID,
                decision,
                moved: None,
                res1: None,
            },
        )?;
        if decision.next == ZoneSupportState::Retested
            && let Some(zone) = lot.memory.zone.as_mut()
        {
            zone.retested = true;
        }
    }
    if let (Some(end), Some(zone)) = (facts.zone.m15_end, lot.memory.zone.as_mut()) {
        zone.last_m15_end_ns = Some(zone.last_m15_end_ns.map_or(end, |last| last.max(end)));
    }
    if let Outcome::Decided(decision) = &tp.chain {
        for action in &decision.actions {
            match action.verb {
                Verb::Record => work.output(ManageOutput::Recorded {
                    position_id: lot.position_id.clone(),
                    cause: Cause::ZoneRejectTakeProfit,
                    code: action.args.first().cloned().unwrap_or_default(),
                    detail: Some(format!(
                        "the close {} at or under the average {}",
                        price.price.raw(),
                        lot.state.avg_price().raw()
                    )),
                    intent_id: None,
                }),
                Verb::SellDiscretionary => {}
                other => return Err(not_acted(ZoneTp::ID, &decision.row, other)),
            }
        }
        if decision.next == ZoneTpState::None
            && let Some(zone) = lot.memory.zone.as_mut()
        {
            zone.take_profit = false;
        }
    }

    // 4. The add on the moved memory.
    let add_before = zone_add_state(lot);
    let (add, _) = decide(
        work,
        lot,
        package,
        input,
        facts,
        price,
        gates,
        (&set.zone_add, add_before, now),
    )?;
    hold_unjudged(work, lot, Cause::Lattice, &add);
    if let Outcome::Decided(decision) = &add.chain
        && decision.next == ZoneAddState::None
        && let Some(zone) = lot.memory.zone.as_mut()
    {
        zone.pending_add = None;
    }
    Ok(Some(ZoneStage {
        machines: vec![
            MachineDecisions::of(&tp, tp_before),
            MachineDecisions::of(&resist, resist_before),
            MachineDecisions::of(&support, support_before),
            MachineDecisions::of(&add, add_before),
        ],
        weak,
    }))
}

/// The first resistance band the bar's `STRUCTURE.CONFLUENCE` fact states (the feature layer's
/// `res1_*` columns), when it states one a decision may read.
fn res1_band(judged: &Judged) -> Option<ZoneBand> {
    let row = judged.row(0);
    Some(ZoneBand {
        lo: row.number("res1_lo")?,
        hi: row.number("res1_hi")?,
        id: row.code("res1_id").map(str::to_owned),
        strength_milli: row
            .number("res1_strength")
            .filter(|strength| strength.scale() == 3)
            .map(|strength| strength.raw()),
        at_ns: 0,
    })
}

/// One sub-machine's decided row, as [`act`] takes it.
struct Acted<'d, M: Machine> {
    /// The table's machine.
    machine: &'static str,
    /// The decision.
    decision: &'d RowDecision<M>,
    /// The resistance side's new state, when it moved.
    moved: Option<ZoneResistState>,
    /// The first resistance band the bar states (a watch takes it).
    res1: Option<&'d ZoneBand>,
}

/// Acts on one zone row (module doc, step 3): the memory, the scenario's revision, the record,
/// the legs withdrawn — a weak rejection's revision and record left to [`finish_weak`].
#[allow(clippy::too_many_lines)]
fn act<M: Machine>(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    facts: &BarFacts,
    price: DecisionPrice,
    (judge, account): (&Judge, &AccountGates),
    zread: ZoneRead<'_>,
    acted: Acted<'_, M>,
) -> Result<Option<WeakReject>, ManageError> {
    let decision = acted.decision;
    let reference = RowRef {
        machine: acted.machine.to_owned(),
        row: decision.row.clone(),
    };
    let revision = judge_revision(&work.judgment.set().compose, &reference, acted.moved);
    let Some(zone) = lot.memory.zone.clone() else {
        return Ok(None);
    };
    let mut next = zone.clone();
    let emits: Vec<String> = decision
        .actions
        .iter()
        .filter(|action| action.verb == Verb::Emit)
        .filter_map(|action| action.args.first().cloned())
        .collect();
    // The band the row is about: the watched one leaving, the one a watch takes, the broken one
    // a retest is of.
    let band = if acted.machine == ZoneResist::ID {
        match acted.moved {
            Some(ZoneResistState::Watching | ZoneResistState::Touched) if zone.watch.is_none() => {
                acted.res1.cloned()
            }
            _ => zone.watch.clone(),
        }
    } else {
        zone.broken.clone()
    };
    let adds_taken = lot.state.pyramid_book().map_or(0, |book| book.adds_taken);
    let strong = band.as_ref().is_some_and(|band| {
        band.strength_milli
            .is_some_and(|strength| strength >= ZONE_TP_MIN_STRENGTH_MILLI)
    });
    let mut record = None;
    let mut withdraw = None;
    let mut x_prime = None;
    // The memory.
    match acted.moved {
        Some(ZoneResistState::Idle) => {
            next.watch = None;
            next.touched = false;
            next.last.clone_from(&band);
        }
        Some(ZoneResistState::Watching) => {
            next.watch.clone_from(&band);
            next.touched = false;
        }
        Some(ZoneResistState::Touched) => {
            if next.watch.is_none() {
                next.watch.clone_from(&band);
            }
            next.touched = true;
        }
        None => {}
    }
    if revision.is_some() {
        next.rev = next.rev.saturating_add(1);
    }
    for action in &decision.actions {
        let arg = action.args.first().map(String::as_str);
        match (action.verb, arg) {
            (Verb::SetX, _) => {
                let lo = band
                    .as_ref()
                    .ok_or(ManageError::Internal("a breakout without its band"))?
                    .lo;
                x_prime = Some(x_prime_of(lot, lo, facts)?);
            }
            (Verb::Set, Some("zone.support")) => {
                next.broken = band.clone().map(|band| ZoneBand {
                    at_ns: facts.zone.m15_end.unwrap_or(zread.now),
                    ..band
                });
                next.retested = false;
                next.m5_close_over_hi = match (&band, facts.zone.m5_close) {
                    (Some(band), Some(close)) => Some(close.raw() > band.hi.raw()),
                    _ => None,
                };
            }
            (Verb::Set, Some("zone.add")) => {
                next.pending_add = Some(
                    match action.args.get(1).map(String::as_str) {
                        Some("PendingRetest") => ZONE_ADD_RETEST_CODE,
                        _ => ZONE_ADD_BREAKOUT_CODE,
                    }
                    .to_owned(),
                );
                next.adds_at_pending = adds_taken;
                if acted.machine == ZoneSupport::ID {
                    next.last.clone_from(&band);
                }
            }
            (Verb::Set, Some("zone.tp")) => next.take_profit = true,
            (Verb::Record, Some(code)) => {
                if code == ZONE_REJECT_BEFORE_START {
                    next.noted = Some(ZONE_REJECT_BEFORE_START.to_owned());
                }
                record = Some(ZoneMark::from_code(code).ok_or_else(|| {
                    ManageError::Judgment(format!("{reference}: `{code}` is no zone record"))
                })?);
            }
            (Verb::WithdrawLegs, Some(code)) => withdraw = Some(Cause::from_code(code)?),
            (Verb::Emit | Verb::RaiseStop | Verb::SellDiscretionary | Verb::AskAdd, _) => {}
            (other, _) => return Err(not_acted(acted.machine, &decision.row, other)),
        }
    }
    if let Some(x) = x_prime {
        lot.memory.entry_structure_lo = Some(x);
    }
    let take_profit_before = zone.take_profit;
    // A weak rejection (its trail raise, no take-profit): its revision and record wait.
    if revision == Some(RevisionKind::Weaken) && emits.iter().any(|name| name == "zone_trail") {
        lot.memory.zone = Some(next);
        let band = band.ok_or(ManageError::Internal("a rejection without its band"))?;
        return Ok(Some(WeakReject {
            band,
            emits,
            take_profit_before,
        }));
    }
    // The scenario's revision, then the record, then the legs.
    if let (Some(kind), Some(band)) = (revision, &band) {
        let (link, lay) = revise(work, lot, &next, kind, band, zread)?;
        if lay && let Some(x) = lot.memory.entry_structure_lo {
            if let Some(waiting) = next.revise.take() {
                revise_record(
                    work,
                    lot,
                    format!(
                        "LADDER_REVISE_DROPPED_SUPERSEDED{{revision_link={}}}",
                        waiting.link
                    ),
                    None,
                );
            }
            next.revise = Some(ZoneRevise {
                link: link.clone(),
                rev: next.rev,
                entry: band.hi,
                x,
                waiting: None,
            });
        }
        next.revision_link = Some(link);
    }
    lot.memory.zone = Some(next.clone());
    if let (Some(mark), Some(band)) = (record, &band) {
        let mut notes = zone_notes(&next, band, lot.memory.entry_structure_lo)?;
        for name in emits
            .iter()
            .filter(|name| !BAND_NOTES.contains(&name.as_str()))
        {
            let value = match name.as_str() {
                "zone_m5_close_over_hi" => next.m5_close_over_hi.map(i128::from),
                "zone_strong" => Some(i128::from(strong)),
                "zone_take_profit" => Some(i128::from(if strong {
                    price.price.raw() > lot.state.avg_price().raw()
                } else {
                    take_profit_before
                })),
                other => {
                    return Err(ManageError::Judgment(format!(
                        "{reference}: `{other}` is no zone note"
                    )));
                }
            };
            if let Some(value) = value {
                notes.push(NumericObservation::new(name.clone(), value, 0).map_err(tape_error)?);
            }
        }
        zone_record(work, lot, (judge, account), zread, mark, notes)?;
    }
    if let Some(cause) = withdraw {
        let decision = Decision {
            cause,
            actor: ActionActor::Auto,
            facts: zread.read.to_vec(),
            class: PriorityClass::Position,
            source_seq: zread.source_seq,
            at_ns: zread.now,
            account,
            context: judge.context(),
        };
        withdraw_zone_legs(work, lot, &decision)?;
    }
    Ok(None)
}

/// The revision a moved resistance row derives (compose's strengthen / weaken lists): only a
/// transition revises.
fn judge_revision(
    order: &ComposeOrder,
    row: &RowRef,
    moved: Option<ZoneResistState>,
) -> Option<RevisionKind> {
    moved.and_then(|_| order.revision_of(row))
}

/// The scenario's revision of a held lot (`scenario` s5 / s6 — its one writer): the
/// `SCENARIO_REVISION` link, whose id the zone keeps as the next one's `after`, and whether the
/// row lays new legs (s5 `ladder.revise`, D3).
fn revise(
    work: &mut Work<'_>,
    lot: &ManagedLot,
    zone: &ZoneMemory,
    kind: RevisionKind,
    band: &ZoneBand,
    zread: ZoneRead<'_>,
) -> Result<(String, bool), ManageError> {
    let judgment = work.judgment;
    let event = match kind {
        RevisionKind::Strengthen => "zone_strengthen",
        RevisionKind::Weaken => "zone_weaken",
    };
    let before = scenario_state(lot);
    let sources = lanes_unread(judgment, Scenario::ID, event)?;
    let package = work.package(lot)?;
    let ctx = LotCtx {
        lot,
        package,
        instrument: &InstrumentGates::UNKNOWN,
        price: None,
        suspected: false,
        bar: None,
        close: None,
        ext: None,
        command: None,
        invalidated: None,
        kill: None,
        now: zread.now,
    };
    let judged = matrix(
        judgment,
        Scenario::ID,
        event,
        std::slice::from_ref(&ctx),
        sources,
        zread.now,
    )?;
    let decided = decide_batch(
        &judgment.set().scenario,
        &[Subject {
            state: before,
            event: Some(event.to_owned()),
        }],
        &judged.atoms,
    )?
    .into_iter()
    .next()
    .ok_or(ManageError::Internal("a scenario decision for no lot"))?;
    let Outcome::Decided(decision) = &decided.chain else {
        return Err(ManageError::Judgment(format!(
            "scenario on `{event}` is undecided for a held lot"
        )));
    };
    let mut link = None;
    let mut lay = false;
    for action in &decision.actions {
        match (action.verb, action.args.first().map(String::as_str)) {
            (Verb::Revise, Some("STRENGTHENED")) => {
                link = Some(zone_revision_link(
                    work,
                    lot,
                    zone,
                    ScenarioRevisionKind::Strengthened,
                    band,
                    zread,
                )?);
            }
            (Verb::Revise, Some("WEAKENED")) => {
                link = Some(zone_revision_link(
                    work,
                    lot,
                    zone,
                    ScenarioRevisionKind::Weakened,
                    band,
                    zread,
                )?);
            }
            // D3's legs: laid once nothing they wait on is live (`lay_revised`).
            (Verb::LadderRevise, _) => lay = true,
            (other, _) => return Err(not_acted(Scenario::ID, &decision.row, other)),
        }
    }
    link.map(|link| (link, lay)).ok_or_else(|| {
        ManageError::Judgment(format!(
            "scenario.{} on `{event}` revises nothing",
            decision.row
        ))
    })
}

/// A D3 record of `lot` (cause `LADDER_REVISED`), `code` in the registry's text form.
fn revise_record(work: &mut Work<'_>, lot: &ManagedLot, code: String, detail: Option<String>) {
    work.output(ManageOutput::Recorded {
        position_id: lot.position_id.clone(),
        cause: Cause::LadderRevised,
        code,
        detail,
        intent_id: None,
    });
}

/// Drops `lot`'s waiting revision (module doc, D3), recorded `LADDER_REVISE_DROPPED_<why>`
/// (`EXIT`, `INVALIDATED`, `KILL`).
pub(super) fn drop_revise(work: &mut Work<'_>, lot: &mut ManagedLot, why: &str) {
    let Some(waiting) = lot.memory.zone.as_mut().and_then(|zone| zone.revise.take()) else {
        return;
    };
    revise_record(
        work,
        lot,
        format!(
            "LADDER_REVISE_DROPPED_{why}{{revision_link={}}}",
            waiting.link
        ),
        None,
    );
}

/// What a waiting revision's legs wait on (module doc, D3), recorded
/// `LADDER_REVISE_WAIT_<why>`; `None` = nothing.
fn revise_waits(lot: &ManagedLot, cap_known: bool) -> Option<&'static str> {
    let state = &lot.state;
    if state
        .ladder()
        .rungs()
        .iter()
        .any(|rung| rung.kind() == RungKind::Ladder && rung.status().is_open())
    {
        Some("LEGS_LIVE")
    } else if lot
        .memory
        .zone
        .as_ref()
        .is_some_and(|zone| zone.pending_add.is_some())
    {
        Some("ADD_PENDING")
    } else if state.pyramid_book().is_some_and(|book| book.add_live) {
        Some("ADD_LIVE")
    } else if state.has_unknown_buy() {
        Some("UNKNOWN_BUY")
    } else if !cap_known {
        Some("CAP_UNKNOWN")
    } else {
        None
    }
}

/// The reducer's refusal as the registry names it: the invariant it guards.
fn refusal_reason(error: &PositionError) -> &'static str {
    match error {
        PositionError::InvariantViolated(invariant) => invariant.code(),
        _ => Invariant::PlannedLadderOnly.code(),
    }
}

/// D3 on a bar that sells nothing (module doc): `lot`'s waiting revision dropped, kept waiting,
/// or its legs sized and laid (`PositionEvent::LadderRevised`, one PM link naming them).
#[allow(clippy::too_many_lines)]
pub(super) fn lay_revised(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    (instrument, account, judge): (&InstrumentGates, &AccountGates, &Judge),
    zread: ZoneRead<'_>,
) -> Result<(), ManageError> {
    let Some(pending) = lot
        .memory
        .zone
        .as_ref()
        .and_then(|zone| zone.revise.clone())
    else {
        return Ok(());
    };
    if exit_state(lot) != ExitState::Holding {
        drop_revise(work, lot, "INVALIDATED");
        return Ok(());
    }
    if lot.state.kill() == KillState::Engaged {
        drop_revise(work, lot, "KILL");
        return Ok(());
    }
    if !matches!(
        lot.state.phase(),
        PositionPhase::Open | PositionPhase::Reducing
    ) {
        drop_revise(work, lot, "EXIT");
        return Ok(());
    }
    let package = work.package(lot)?;
    let cap = match (
        account.capital_base,
        instrument_cap_ppm(package, lot, account),
    ) {
        (Some(base), Some(ppm)) => Some(i128::from(base.raw()) * i128::from(ppm) / i128::from(PPM)),
        _ => None,
    };
    if let Some(why) = revise_waits(lot, cap.is_some()) {
        if pending.waiting.as_deref() != Some(why) {
            revise_record(
                work,
                lot,
                format!("LADDER_REVISE_WAIT_{why}{{revision_link={}}}", pending.link),
                None,
            );
            if let Some(revise) = lot
                .memory
                .zone
                .as_mut()
                .and_then(|zone| zone.revise.as_mut())
            {
                revise.waiting = Some(why.to_owned());
            }
        }
        return Ok(());
    }
    // From here the revision is laid or recorded why not: it waits no more.
    if let Some(zone) = lot.memory.zone.as_mut() {
        zone.revise = None;
    }
    let link = pending.link.clone();
    let refused = |reason: &str, detail: String| {
        (
            format!("LADDER_REVISE_REFUSED{{revision_link={link},reason={reason}}}"),
            Some(detail),
        )
    };
    let no_room = format!("LADDER_REVISE_NO_ROOM{{revision_link={link}}}");
    let market = lot.market();
    let (Some(stop), Some(cap)) = (lot.state.stop(), cap) else {
        let (code, detail) = refused(
            Invariant::PlannedLadderOnly.code(),
            "a lot without a stop lays no leg".to_owned(),
        );
        revise_record(work, lot, code, detail);
        return Ok(());
    };
    if stop.scale() != account.money_scale {
        let (code, detail) = refused(
            LadderRefusal::Geometry.code(),
            format!(
                "the stop is at scale {}, the account's money at {}",
                stop.scale(),
                account.money_scale
            ),
        );
        revise_record(work, lot, code, detail);
        return Ok(());
    }
    let committed = lot.state.total_committed_risk()?;
    let budget = i128::from(lot.state.initial_risk_1r().raw()) - i128::from(committed.raw());
    let held = account
        .exposure_by_instrument
        .get(lot.instrument())
        .map_or(0, |money| i128::from(money.raw()));
    if budget <= 0 || cap - held <= 0 {
        revise_record(
            work,
            lot,
            no_room,
            Some(format!(
                "the 1R has {budget} left, the cap {} after {held} held",
                cap - held
            )),
        );
        return Ok(());
    }
    let entry = match round_to_market_tick(market, pending.entry, RoundMode::Down) {
        Ok(entry) => entry,
        Err(_) => {
            let (code, detail) = refused(
                LadderRefusal::Tick.code(),
                format!("E' {} is off the tick grid", pending.entry.raw()),
            );
            revise_record(work, lot, code, detail);
            return Ok(());
        }
    };
    let input = SetupLadderInput {
        market,
        entry,
        invalidation: pending.x,
        hard_stop: stop,
        budget_1r: budget,
        notional_cap: cap - held,
        order_cap: instrument
            .adv_turnover
            .map(|adv| i128::from(adv.raw()) * i128::from(ADV_PARTICIPATION_BP) / i128::from(BP)),
    };
    let ladder = match plan_setup_ladder(&input) {
        Ok(ladder) => ladder,
        Err(LadderRefusal::NoShares) => {
            revise_record(
                work,
                lot,
                no_room,
                Some(format!(
                    "no share fits {budget} of the 1R, {} of the cap or the ADV clip",
                    cap - held
                )),
            );
            return Ok(());
        }
        Err(refusal) => {
            let (code, detail) = refused(
                refusal.code(),
                format!(
                    "E' {} X' {} stop {}",
                    entry.raw(),
                    pending.x.raw(),
                    stop.raw()
                ),
            );
            revise_record(work, lot, code, detail);
            return Ok(());
        }
    };
    let mut legs = Vec::with_capacity(ladder.tranches.len());
    let mut numeric = Vec::with_capacity(ladder.tranches.len() * 2 + 2);
    for (n, tranche) in ladder.tranches.iter().enumerate() {
        let id = RungId::new(format!("z{}l{}", pending.rev, n + 1))?;
        numeric.push(observation(&format!("revised_{id}"), tranche.price)?);
        numeric.push(
            NumericObservation::new(format!("revised_qty_{id}"), i128::from(tranche.qty), 0)
                .map_err(tape_error)?,
        );
        legs.push(RevisedLeg {
            id,
            trigger_price: tranche.price,
            planned_qty: Qty::new(tranche.qty, 0)?,
        });
    }
    numeric.push(
        NumericObservation::new("revised_planned_risk", ladder.planned_risk, stop.scale())
            .map_err(tape_error)?,
    );
    numeric.push(
        NumericObservation::new("revised_sized_budget", ladder.sized_budget, stop.scale())
            .map_err(tape_error)?,
    );
    let count = legs.len();
    let ordering = work.key(
        PriorityClass::Position,
        zread.source_seq,
        format!("revise:{}:{link}", lot.lot_id.as_str()),
    )?;
    match reduce(
        lot,
        &PositionEvent::LadderRevised {
            ordering,
            scenario_revision_link: link.clone(),
            legs,
        },
        stock_domain::quality::Quality::Healthy,
        &HoldPolicy,
    ) {
        Ok(_) => {}
        Err(ManageError::Position(error)) => {
            let (code, detail) = refused(refusal_reason(&error), error.to_string());
            revise_record(work, lot, code, detail);
            return Ok(());
        }
        Err(other) => return Err(other),
    }
    let decision = Decision {
        cause: Cause::LadderRevised,
        actor: ActionActor::Auto,
        facts: zread.read.to_vec(),
        class: PriorityClass::Position,
        source_seq: zread.source_seq,
        at_ns: zread.now,
        account,
        context: judge.context(),
    };
    let (pm, _) = pm_link(work, lot, &decision, numeric)?;
    work.link(&lot.account, pm);
    revise_record(
        work,
        lot,
        format!("LADDER_REVISED{{revision_link={link},legs={count}}}"),
        None,
    );
    Ok(())
}

/// A weak rejection's revision and record (module doc, step 3): `variant` is the PM variant's
/// own raise this bar (the highest of its decided raises, stage 2), `trail` the rejection's.
pub(super) fn finish_weak(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    weak: WeakReject,
    (trail, variant): (Option<Price>, Option<Price>),
    (judge, account): (&Judge, &AccountGates),
    zread: ZoneRead<'_>,
) -> Result<(), ManageError> {
    let Some(mut zone) = lot.memory.zone.clone() else {
        return Ok(());
    };
    zone.revision_link = Some(revise(work, lot, &zone, RevisionKind::Weaken, &weak.band, zread)?.0);
    lot.memory.zone = Some(zone.clone());
    let mut notes = zone_notes(&zone, &weak.band, lot.memory.entry_structure_lo)?;
    let stop = lot.state.stop();
    for name in weak
        .emits
        .iter()
        .filter(|name| !BAND_NOTES.contains(&name.as_str()))
    {
        // Lead 6e 2026-10-14: a weak rejection's raise at or under the PM variant's own proposal,
        // or under the stop in force, moves nothing — recorded, so Shadow measures how often
        // before any tighter rule (정민님 §2-1: no cut without a measurement).
        let note = match name.as_str() {
            "zone_strong" => Some(NumericObservation::new("zone_strong", 0, 0)),
            "zone_take_profit" => Some(NumericObservation::new(
                "zone_take_profit",
                i128::from(weak.take_profit_before),
                0,
            )),
            "zone_trail" => {
                if let Some(level) = trail {
                    notes.push(observation("zone_trail", level)?);
                }
                None
            }
            "zone_reject_raise_subsumed" => trail
                .zip(variant)
                .filter(|(level, held)| level.raw() <= held.raw())
                .map(|_| NumericObservation::new("zone_reject_raise_subsumed", 1, 0)),
            "zone_variant_stop" => {
                if let (Some(level), Some(held)) = (trail, variant)
                    && level.raw() <= held.raw()
                {
                    notes.push(observation("zone_variant_stop", held)?);
                }
                None
            }
            "zone_reject_raise_under_stop" => trail
                .zip(stop)
                .filter(|(level, stop)| level.raw() <= stop.raw())
                .map(|_| NumericObservation::new("zone_reject_raise_under_stop", 1, 0)),
            other => {
                return Err(ManageError::Judgment(format!(
                    "zone.resist: `{other}` is no zone note"
                )));
            }
        };
        if let Some(note) = note {
            notes.push(note.map_err(tape_error)?);
        }
    }
    zone_record(work, lot, (judge, account), zread, ZoneMark::Reject, notes)
}

/// A zone row's action the bar does not act on.
fn not_acted(machine: &str, row: &str, verb: Verb) -> ManageError {
    ManageError::Judgment(format!(
        "{machine}.{row}: `{}` is not acted on a bar",
        verb.spelling()
    ))
}

/// The breakout's `X' = max(X, ⌊band low × (1 − b)⌋)`: the broken resistance is the new support.
fn x_prime_of(lot: &ManagedLot, lo: Price, facts: &BarFacts) -> Result<Price, ManageError> {
    let buffer = i128::from(facts.zone.buffer_bps.unwrap_or(0));
    let x_now = lot.memory.entry_structure_lo.map_or(i64::MIN, |x| x.raw());
    let x_band = i64::try_from(i128::from(lo.raw()) * (10_000 - buffer) / 10_000)
        .map_err(|_| ManageError::Internal("a zone line overflows"))?;
    Ok(Price::new(x_now.max(x_band), lo.scale())?)
}

/// The numbers a zone event's record and revision carry (CODEMAP A5, the desk's "어느 존·근거"):
/// the lot's scenario revision after the event, the band's edges and strength (scale 3), and
/// `X` and `H` (`X` less the entry's cushion) as they stand after it.
pub(super) fn zone_notes(
    zone: &ZoneMemory,
    band: &ZoneBand,
    x: Option<Price>,
) -> Result<Vec<NumericObservation>, ManageError> {
    let mut notes = vec![
        NumericObservation::new("zone_rev", i128::from(zone.rev), 0).map_err(tape_error)?,
        observation("zone_lo", band.lo)?,
        observation("zone_hi", band.hi)?,
    ];
    if let Some(strength) = band.strength_milli {
        notes.push(
            NumericObservation::new("zone_strength", i128::from(strength), 3)
                .map_err(tape_error)?,
        );
    }
    if let Some(x) = x {
        notes.push(observation("zone_x", x)?);
        let h = x.raw().saturating_sub(zone.cushion);
        if h > 0 {
            notes.push(observation("zone_h", Price::new(h, x.scale())?)?);
        }
    }
    Ok(notes)
}

/// A zone event's record ([`ZoneMark`]): a PM link under the event's cause with no order and no
/// stop under it, naming the decision's read set (the band's `STRUCTURE.CONFLUENCE` among it);
/// `notes` follow its one-hot label. A record its decision already made is not made twice.
fn zone_record(
    work: &mut Work<'_>,
    lot: &ManagedLot,
    (judge, account): (&Judge, &AccountGates),
    zread: ZoneRead<'_>,
    mark: ZoneMark,
    notes: Vec<NumericObservation>,
) -> Result<(), ManageError> {
    let decision = Decision {
        cause: Cause::Zone(mark),
        actor: ActionActor::Auto,
        facts: zread.read.to_vec(),
        class: PriorityClass::Position,
        source_seq: zread.source_seq,
        at_ns: zread.now,
        account,
        context: judge.context(),
    };
    let link_id = TapeLink::link_id_for(StepKind::EntryPmIntent, &decision.id(lot));
    if work.batch.links.iter().any(|link| link.link_id == link_id) {
        return Ok(());
    }
    let mut numeric = vec![NumericObservation::new(mark.label(), 1, 0).map_err(tape_error)?];
    numeric.extend(notes);
    let (link, _) = pm_link(work, lot, &decision, numeric)?;
    work.link(&lot.account, link);
    Ok(())
}

/// The rule id a held lot's zone revision fingerprint is framed under (CODEMAP A5).
const ZONE_REVISION_RULE: &str = "manage_zone_revision.v1";

/// A held lot's scenario revision on the tape (TRADING-PIPELINE §12-D 8, CODEMAP A5, lead 6e
/// 2026-10-14): a `SCENARIO_REVISION` link `zone:<scenario_id>@<rev>@<decision_at_ns>` caused by
/// the entry's `CANDIDATE_TRANSITION` link — the tape orders a parent's kind strictly before its
/// child's, so a revision cannot hang under the one before it — and following the lot's previous
/// revision (`after`): the entry's scenario link first, then the last zone revision
/// ([`ZoneMemory::revision_link`], read from `zone` before the caller replaces it). Its numbers:
/// the kind (`revision_scenario_strengthened` / `revision_scenario_weakened` = 1) and
/// [`zone_notes`]; its facts the decision's read set; its fingerprint frames the position, the
/// kind, the id, the band, `X`, the cushion and the facts. The lot's PM links keep the entry's
/// scenario link as their parent (the exit plan's prefix, `ExecutionPlan::order`). Returns its
/// link id.
fn zone_revision_link(
    work: &mut Work<'_>,
    lot: &ManagedLot,
    zone: &ZoneMemory,
    kind: ScenarioRevisionKind,
    band: &ZoneBand,
    zread: ZoneRead<'_>,
) -> Result<String, ManageError> {
    let package = work.package(lot)?;
    let id = format!(
        "zone:{}@{}@{}",
        lot.state.pin().scenario_id(),
        zone.rev,
        zread.now
    );
    let x = lot.memory.entry_structure_lo;
    let mut numeric = vec![
        NumericObservation::new(
            format!("revision_{}", kind.code().to_ascii_lowercase()),
            1,
            0,
        )
        .map_err(tape_error)?,
    ];
    numeric.extend(zone_notes(zone, band, x)?);
    let mut lines = vec![
        lot.position_id.as_str().to_owned(),
        kind.code().to_owned(),
        id.clone(),
        band.lo.raw().to_string(),
        band.hi.raw().to_string(),
        band.id.clone().unwrap_or_default(),
        x.map_or_else(String::new, |x| x.raw().to_string()),
        zone.cushion.to_string(),
    ];
    lines.extend(zread.read.iter().map(|fact| fact.as_str().to_owned()));
    let framed: Vec<&str> = lines.iter().map(String::as_str).collect();
    let fingerprint = stock_domain::fingerprint::compute(
        &package.abi,
        &framed_digest(ZONE_REVISION_RULE, &framed),
    );
    let ordering = work.key(PriorityClass::Position, zread.source_seq, id.clone())?;
    let item = StepItem::new(
        StepKind::ScenarioRevision,
        id,
        fingerprint,
        ordering,
        numeric,
    )
    .map_err(tape_error)?;
    let parent = TapeLink::link_id_for(
        StepKind::CandidateTransition,
        lot.memory.entry.candidate_item.id(),
    );
    let after = zone
        .revision_link
        .clone()
        .unwrap_or_else(|| lot.memory.entry.scenario_link.clone());
    let link = TapeLink::new(Some(parent), zread.read.to_vec(), item).with_after(after);
    let link_id = link.link_id.clone();
    work.link(&lot.account, link);
    Ok(link_id)
}

/// The zone's state values and the band its rows judge, for the lot family's arms
/// (`lot.rs`): the watched band while one is watched, else the first resistance band the bar
/// states.
pub(super) fn judged_band(lot: &ManagedLot, row: &super::FeatureRow<'_>) -> Option<ZoneBand> {
    match lot.memory.zone.as_ref().and_then(|zone| zone.watch.clone()) {
        Some(band) => Some(band),
        None => Some(ZoneBand {
            lo: row.number("res1_lo")?,
            hi: row.number("res1_hi")?,
            id: row.code("res1_id").map(str::to_owned),
            strength_milli: row
                .number("res1_strength")
                .filter(|strength| strength.scale() == 3)
                .map(|strength| strength.raw()),
            at_ns: 0,
        }),
    }
}

/// Whether `a` and `b` are the same band: af's ids when both carry one, else the edges.
pub(super) fn same_band(a: &ZoneBand, b: &ZoneBand) -> bool {
    match (&a.id, &b.id) {
        (Some(left), Some(right)) => left == right,
        _ => a.lo == b.lo && a.hi == b.hi,
    }
}

/// The bar's lanes the zone machine reads (`ZoneLanes`: the M15 bar's end, the M15 trail since
/// `first`, the M1 lane's latest M5 close), at the lot's price `scale` as a decision at `now`
/// may read them; the caller adds what is not a lane.
pub(super) fn zone_lanes(
    input: &BarView<'_>,
    lot: &ManagedLot,
    pivot_bars: usize,
    first: i64,
    scale: u8,
    now: i64,
) -> ZoneLanes {
    let m15 = readable_bars(input.bars, lot.instrument(), Timeframe::M15, scale, now);
    let bars: Vec<Bar> = m15.iter().map(|(bar, _)| *bar).collect();
    let trail = fractal_pivots(&bars, pivot_bars)
        .into_iter()
        .rfind(|pivot| pivot.kind == SwingKind::Low && bars[pivot.idx].ts_ns() >= first)
        .map(|pivot| pivot.price);
    let m1: Vec<Bar> = readable_bars(input.bars, lot.instrument(), Timeframe::M1, scale, now)
        .into_iter()
        .map(|(bar, _)| bar)
        .collect();
    ZoneLanes {
        m15_end: m15.last().map(|(_, end)| *end),
        trail,
        m5_close: roll_minutes(&m1, 5).last().map(Bar::close),
        sell_working: false,
        buffer_bps: None,
    }
}
