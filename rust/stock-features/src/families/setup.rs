//! A candidate's entry kernels (the scan's `setup_slot`, `playbook_verdict`, `mom_slot` and
//! `hold_verdict`). One kernel run per subject: arm, fire, the chase record and the explanation
//! read the same verdict. Each column reads the lane its scan input binds on
//! (`registry::inputs::bind_entry`): arm and fire the price lane (`SetupContext::price_tf`), the
//! hold and the X break the trigger lane (`SubjectAnchors::trigger_tf`).
//!
//! * `setup_arm` / `setup_fire` — a SetupV2 package's playbook trigger table
//!   (`playbook_entry::decide`) on the price lane and, for a reclaim or a retest, the confirmation
//!   lane (`confirm_tf`, else M5; from the session's open or ready, whichever is later).
//!   Otherwise the STR-31 timing kernel (`setup_entry::arm_fire`) on the price lane; a
//!   signal-bar timing reads the lane since ready instead. The table's rule is the support's
//!   playbook, else the pair's. A PB-BRK pair whose breakout a D1 close confirmed
//!   (`after_breakout_now`, no support) trades as PB-BRK-PB. The chase cap is the package's
//!   (`params::CHASE_BP`), 0 on a resting limit.
//! * `mom_arm` / `mom_fire` — PB-MOM (`Rule::Mom`): a completed price-lane bar begun at or after
//!   the anchor's bar closed at or over `E` (the arm and the fire of one table run, the fire held
//!   back past the chase cap). The anchor's bar is its observation less one price bar; the
//!   detection is ready, since a momentum anchor has no setup detection.
//! * `mom_x_broken` — `setup_entry::x_broken` on the price lane cut at ready (its bars begun at or
//!   after ready — the scan's `mom_slot`, lead 6e 2026-10-14: "ready 이후 X 이탈", a bar before
//!   ready is no ground) and D1. Unlike `setup_x_broken`, no M15 lane is merged in: the lane
//!   covers ready only with a bar begun at ready.
//! * `entry_chase_exceeded` — the subject's entry verdict (PB-MOM's for a momentum anchor, else the
//!   setup kernel's) held the fire back for the chase cap (`chase_exceeded`). The timing kernel
//!   records none.
//! * `setup_hold_pressure` — the T4 entry hold's pressure (`setup_entry::hold_pressure`) on the
//!   trigger lane — a lane finer than M15 on the completed M15 lane, its run in those bars
//!   (`setup_entry::hold_lane`: the window is time, FLOW-1018 §1-9) — since the session's open
//!   or ready, for a resting limit (another timing is
//!   false) whether or not the hold acts: the scan's `hold_verdict` computes it either way, and a
//!   pressure on a fire the hold does not hold back is the `SETUP_PRESS` note (de, 2026-10-14).
//!   Whether the hold acts (the package's `entry.t4_hold = ON` on a T4 pair, FLOW-1018 §1-9, or a
//!   `SWING_PM_V5` profile's `entry_hold = ON`) and the RVOL floor are the definition's. The zone
//!   is `(X − H)·zone / cushion` (`params::ZONE_PPM`: the governing hold's, 10⁶ where none
//!   governs); a package without the ladder grammar states none — its input
//!   missing, as the scan gives no verdict there.
//! * `setup_x_broken` — `setup_entry::x_broken` on the trigger lane since ready and D1. An M1 lane
//!   reads as the M15 lane, then the M1 bars after its last.
//!
//! An X break the bars cannot decide (no break, and a lane not reaching back to ready) names the
//! lane that does not: `INPUT_PARTIAL{bars_d1}` or the trigger lane's.
//!
//! The ATR the table reads is the scenario's: `(X − H)·10⁶ / cushion_ppm`, truncated. The
//! package's warmup is the scan's readiness alone (each `OHLCV.<TF>` requirement's `warmup_bars`
//! against the instrument's lane, `scan.rs` `observations`): a candidate reaches these columns
//! only once it is ready, so this layer counts no warmup of its own. The sessions are the host's
//! (`Sources::set_sessions`).

use stock_data::bar::Bar;
use stock_data::resample::fixed_width_ns;
use stock_data::screen::setups::Timing;
use stock_data::structure::playbook_entry::{self, Lanes, Lines, Record, Rule};
use stock_data::structure::setup_entry::{self, Held, Scenario, SessionPosition};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::numeric::Price;
use stock_strategy::playbook::Playbook;

use super::{Cell, Ctx, Value, lane_input, missing, partial, undefined};
use crate::anchors::{SetupContext, Subject, params};

/// One subject's entry kernel answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct EntryVerdict {
    /// The kernel arms.
    pub arm: bool,
    /// The kernel fires.
    pub fire: bool,
    /// What the table recorded (none from the timing kernel).
    pub records: Vec<Record>,
}

/// Why a shared verdict has no value, said by the column that reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Gap {
    /// An input's cause, or a column's the verdict read (as it is).
    Cause(String),
    /// `FEATURE_UNDEFINED{feature=<the column>, why}`.
    Undefined(&'static str),
}

impl From<String> for Gap {
    fn from(cause: String) -> Gap {
        Gap::Cause(cause)
    }
}

impl Gap {
    /// The cause of `feature`'s cell.
    fn cause(&self, feature: &str) -> String {
        match self {
            Gap::Cause(cause) => cause.clone(),
            Gap::Undefined(why) => undefined(feature, why),
        }
    }
}

/// A verdict computed once per supply: the kernel's (`None` = the held bars cannot decide) or
/// why there is none.
pub(crate) type Memoised = Result<Option<EntryVerdict>, Gap>;

/// The subject's setup context.
fn context(subject: &Subject) -> Result<SetupContext, Gap> {
    subject.setup.ok_or(Gap::Undefined("no_setup_context"))
}

/// The timing the candidate fires by (a support's own, else its pair's).
fn timing(setup: &SetupContext) -> Result<Timing, Gap> {
    setup.timing().ok_or(Gap::Undefined("no_setup_pair"))
}

/// The scenario's trigger timeframe: the lane the hold and the X break bind on.
fn trigger_tf(subject: &Subject) -> Result<Timeframe, Gap> {
    subject
        .anchors
        .trigger_tf
        .ok_or(Gap::Undefined("no_trigger_tf"))
}

/// A package parameter of the subject; none stated is the package input missing.
fn param(subject: &Subject, key: &str) -> Result<i64, Gap> {
    subject
        .params
        .get(key)
        .copied()
        .ok_or_else(|| Gap::Cause(missing("package")))
}

fn param_u32(subject: &Subject, key: &str) -> Result<u32, Gap> {
    u32::try_from(param(subject, key)?).map_err(|_| Gap::Undefined("param_out_of_range"))
}

/// The completed bars of the subject's `timeframe` lane.
fn lane_bars(ctx: &Ctx<'_>, subject: &Subject, timeframe: Timeframe) -> Result<Vec<Bar>, Gap> {
    let lane = ctx.bars(subject, timeframe, &lane_input(timeframe))?;
    Ok(lane.iter().map(|(bar, _)| *bar).collect())
}

/// The lane a setup judges "since ready" on: the lane itself; for an M1 lane, the completed M15
/// lane, then the M1 bars begun after its last (the scan's `since_ready_lane`; no M15 lane = the
/// M1 bars alone).
fn since_ready(
    ctx: &Ctx<'_>,
    subject: &Subject,
    timeframe: Timeframe,
    lane: Vec<Bar>,
) -> Result<Vec<Bar>, Gap> {
    if timeframe != Timeframe::M1 {
        return Ok(lane);
    }
    let mut merged: Vec<Bar> = match ctx.bars(subject, Timeframe::M15, "bars_m15") {
        Ok(held) => held.iter().map(|(bar, _)| *bar).collect(),
        Err(_) => Vec::new(),
    };
    let width = fixed_width_ns(Timeframe::M15).unwrap_or(900_000_000_000);
    let after = merged.last().map(|bar| bar.ts_ns().saturating_add(width));
    merged.extend(
        lane.into_iter()
            .filter(|bar| after.is_none_or(|end| bar.ts_ns() >= end)),
    );
    Ok(merged)
}

/// The regular session the instant falls in and its place among those opened at or after
/// `ready` (`setup_entry::SessionPosition`), from the host's sessions. Those must reach back to
/// ready: a ready before the first of them cannot be placed.
fn session_position(
    ctx: &Ctx<'_>,
    subject: &Subject,
    ready: i64,
) -> Result<Option<SessionPosition>, Gap> {
    let sessions = ctx
        .sources
        .sessions(subject.market)
        .ok_or_else(|| Gap::Cause(missing("sessions")))?;
    if sessions.first().is_none_or(|(start, _)| ready < *start) {
        return Err(Gap::Cause(missing("sessions")));
    }
    let Some(&(open, _)) = sessions
        .iter()
        .find(|(start, end)| *start <= ctx.as_of && ctx.as_of < *end)
    else {
        return Ok(None);
    };
    let after_ready = sessions
        .iter()
        .filter(|(start, _)| *start >= ready && *start <= open)
        .count();
    Ok(Some(SessionPosition {
        open_ns: open,
        after_ready: u32::try_from(after_ready).unwrap_or(u32::MAX),
    }))
}

/// The candidate's frozen scenario as the kernels read it.
fn scenario(subject: &Subject) -> Result<Scenario, Gap> {
    let anchors = &subject.anchors;
    let (Some(entry), Some(invalidation), Some(hard_stop), Some(ready_at_ns)) =
        (anchors.entry_e, anchors.x, anchors.h, anchors.ready_ns)
    else {
        return Err(Gap::Undefined("scenario_incomplete"));
    };
    Ok(Scenario {
        entry,
        invalidation,
        hard_stop,
        ready_at_ns,
        buffer_bp: param_u32(subject, params::INVALIDATION_BUFFER_BPS)?,
    })
}

/// The scenario's ATR: `(X − H)·10⁶ / cushion_ppm`, truncated, on `E`'s scale.
fn cushion_atr(subject: &Subject, scenario: &Scenario) -> Result<Price, Gap> {
    let cushion_ppm = param(subject, params::CUSHION_PPM)?;
    if cushion_ppm <= 0 {
        return Err(Gap::Undefined("no_cushion"));
    }
    let cushion = i128::from(scenario.invalidation.raw()) - i128::from(scenario.hard_stop.raw());
    i64::try_from(cushion * 1_000_000 / i128::from(cushion_ppm))
        .ok()
        .and_then(|raw| Price::new(raw, scenario.entry.scale()).ok())
        .ok_or(Gap::Undefined("atr_out_of_range"))
}

/// The table's lines of `scenario`, detected at `detected_at_ns`, under a `chase_bp` cap.
fn lines(
    subject: &Subject,
    scenario: &Scenario,
    detected_at_ns: i64,
    chase_bp: u32,
) -> Result<Lines, Gap> {
    Ok(Lines {
        entry: scenario.entry,
        invalidation: scenario.invalidation,
        hard_stop: scenario.hard_stop,
        atr: cushion_atr(subject, scenario)?,
        ready_at_ns: scenario.ready_at_ns,
        detected_at_ns,
        buffer_bp: scenario.buffer_bp,
        chase_bp,
    })
}

/// The table's rule for subject `i` (module doc).
fn table_rule(ctx: &Ctx<'_>, i: usize, setup: &SetupContext, timing: Timing) -> Result<Rule, Gap> {
    let support = setup.support.map(|(playbook, _)| playbook);
    Ok(match support.or(setup.pair_playbook()) {
        Some(Playbook::Pull) if timing == Timing::LimitAtLine => Rule::PullLimit,
        Some(Playbook::Pull) => Rule::PullReclaim,
        Some(Playbook::Brk | Playbook::BrkPb)
            if support.is_none()
                && setup.pair_playbook() == Some(Playbook::Brk)
                && ctx.truth("after_breakout_now", i)? =>
        {
            Rule::BrkPb
        }
        Some(Playbook::Brk | Playbook::BrkPb) => Rule::Brk,
        Some(Playbook::Ret) => Rule::Ret,
        Some(Playbook::Rev) => Rule::Rev,
        Some(Playbook::Evt) => Rule::Evt(timing),
        Some(Playbook::Mom) | None => return Err(Gap::Undefined("no_setup_playbook")),
    })
}

fn from_table(verdict: playbook_entry::Verdict) -> EntryVerdict {
    EntryVerdict {
        arm: verdict.arm,
        fire: verdict.fire,
        records: verdict.records,
    }
}

/// The setup verdict of subject `i` (module doc), once per supply.
pub(crate) fn setup_verdict(ctx: &Ctx<'_>, i: usize, subject: &Subject) -> Memoised {
    if let Some(held) = ctx.memo.setup.borrow().get(&i) {
        return held.clone();
    }
    let verdict = setup_now(ctx, i, subject);
    ctx.memo.setup.borrow_mut().insert(i, verdict.clone());
    verdict
}

fn setup_now(ctx: &Ctx<'_>, i: usize, subject: &Subject) -> Memoised {
    let setup = context(subject)?;
    let timing = timing(&setup)?;
    let scenario = scenario(subject)?;
    let price = lane_bars(ctx, subject, setup.price_tf)?;
    let d1 = lane_bars(ctx, subject, Timeframe::D1)?;
    let session = session_position(ctx, subject, scenario.ready_at_ns)?;
    if setup.setup_v2 {
        let rule = table_rule(ctx, i, &setup, timing)?;
        let detected = subject
            .anchors
            .detected_ns
            .ok_or(Gap::Undefined("no_detection"))?;
        let chase_bp = if timing == Timing::LimitAtLine {
            0
        } else {
            param_u32(subject, params::CHASE_BP)?
        };
        let lines = lines(subject, &scenario, detected, chase_bp)?;
        // Only a reclaim or a retest reads the confirmation lane.
        let confirm = match rule {
            Rule::PullReclaim | Rule::Rev | Rule::BrkPb | Rule::Ret => lane_bars(
                ctx,
                subject,
                subject.anchors.confirm_tf.unwrap_or(Timeframe::M5),
            )?,
            _ => Vec::new(),
        };
        let since = session.map_or(i64::MAX, |s| s.open_ns.max(scenario.ready_at_ns));
        let lanes = Lanes {
            price: &price,
            confirm: &confirm[confirm.partition_point(|bar| bar.ts_ns() < since)..],
            d1: &d1,
            session,
        };
        return playbook_entry::decide(rule, &lines, &lanes)
            .map(|verdict| verdict.map(from_table))
            .map_err(|_| Gap::Undefined("playbook_entry_refused"));
    }
    let trigger = if timing == Timing::SignalBar {
        since_ready(ctx, subject, setup.price_tf, price)?
    } else {
        price
    };
    let held = Held {
        trigger: &trigger,
        d1: &d1,
        session,
    };
    setup_entry::arm_fire(timing, &scenario, &held)
        .map(|verdict| {
            verdict.map(|verdict| EntryVerdict {
                arm: verdict.arm,
                fire: verdict.fire,
                records: Vec::new(),
            })
        })
        .map_err(|_| Gap::Undefined("setup_entry_refused"))
}

/// The PB-MOM verdict of subject `i` (module doc), once per supply.
pub(crate) fn mom_verdict(ctx: &Ctx<'_>, i: usize, subject: &Subject) -> Memoised {
    if let Some(held) = ctx.memo.mom.borrow().get(&i) {
        return held.clone();
    }
    let verdict = mom_now(ctx, subject);
    ctx.memo.mom.borrow_mut().insert(i, verdict.clone());
    verdict
}

fn mom_now(ctx: &Ctx<'_>, subject: &Subject) -> Memoised {
    let setup = context(subject)?;
    let observed = setup
        .anchor_observed_ns
        .ok_or(Gap::Undefined("no_momentum_anchor"))?;
    let scenario = scenario(subject)?;
    let price = lane_bars(ctx, subject, setup.price_tf)?;
    let d1 = lane_bars(ctx, subject, Timeframe::D1)?;
    let session = session_position(ctx, subject, scenario.ready_at_ns)?;
    let width = fixed_width_ns(setup.price_tf).unwrap_or(60_000_000_000);
    let lines = lines(
        subject,
        &scenario,
        scenario.ready_at_ns,
        param_u32(subject, params::CHASE_BP)?,
    )?;
    let lanes = Lanes {
        price: &price,
        confirm: &[],
        d1: &d1,
        session,
    };
    let rule = Rule::Mom {
        anchor_bar_ns: observed - width,
    };
    playbook_entry::decide(rule, &lines, &lanes)
        .map(|verdict| verdict.map(from_table))
        .map_err(|_| Gap::Undefined("playbook_entry_refused"))
}

/// Whether the subject's entry is PB-MOM's (a momentum anchor), not the setup kernel's.
pub(crate) fn is_momentum(subject: &Subject) -> bool {
    subject
        .setup
        .is_some_and(|setup| setup.anchor_observed_ns.is_some())
}

fn decided(verdict: Memoised, feature: &str, pick: impl Fn(&EntryVerdict) -> bool) -> Cell {
    match verdict {
        Ok(Some(verdict)) => Ok(Value::Bool(pick(&verdict))),
        Ok(None) => Err(undefined(feature, "bars_cannot_decide")),
        Err(gap) => Err(gap.cause(feature)),
    }
}

/// `setup_arm` (module doc).
pub(super) fn setup_arm(ctx: &Ctx<'_>, i: usize, subject: &Subject) -> Cell {
    decided(setup_verdict(ctx, i, subject), "setup_arm", |v| v.arm)
}

/// `setup_fire` (module doc).
pub(super) fn setup_fire(ctx: &Ctx<'_>, i: usize, subject: &Subject) -> Cell {
    decided(setup_verdict(ctx, i, subject), "setup_fire", |v| v.fire)
}

/// `mom_arm` (module doc).
pub(super) fn mom_arm(ctx: &Ctx<'_>, i: usize, subject: &Subject) -> Cell {
    decided(mom_verdict(ctx, i, subject), "mom_arm", |v| v.arm)
}

/// `mom_fire` (module doc).
pub(super) fn mom_fire(ctx: &Ctx<'_>, i: usize, subject: &Subject) -> Cell {
    decided(mom_verdict(ctx, i, subject), "mom_fire", |v| v.fire)
}

/// `mom_x_broken` (module doc).
pub(super) fn mom_x_broken(ctx: &Ctx<'_>, _: usize, subject: &Subject) -> Cell {
    mom_x(ctx, subject).map_err(|gap| gap.cause("mom_x_broken"))
}

fn mom_x(ctx: &Ctx<'_>, subject: &Subject) -> Result<Value, Gap> {
    let setup = context(subject)?;
    let scenario = scenario(subject)?;
    let price = lane_bars(ctx, subject, setup.price_tf)?;
    let since = price.partition_point(|bar| bar.ts_ns() < scenario.ready_at_ns);
    let d1 = lane_bars(ctx, subject, Timeframe::D1)?;
    let held = Held {
        trigger: &price[since..],
        d1: &d1,
        session: session_position(ctx, subject, scenario.ready_at_ns)?,
    };
    x_verdict(&scenario, &held, setup.price_tf)
}

/// `entry_chase_exceeded` (module doc).
pub(super) fn entry_chase_exceeded(ctx: &Ctx<'_>, i: usize, subject: &Subject) -> Cell {
    let verdict = if is_momentum(subject) {
        mom_verdict(ctx, i, subject)
    } else {
        setup_verdict(ctx, i, subject)
    };
    decided(verdict, "entry_chase_exceeded", |v| {
        v.records.contains(&("chase_exceeded", 1))
    })
}

/// `setup_hold_pressure` (module doc).
pub(super) fn setup_hold_pressure(ctx: &Ctx<'_>, _: usize, subject: &Subject) -> Cell {
    hold_pressure(ctx, subject).map_err(|gap| gap.cause("setup_hold_pressure"))
}

fn hold_pressure(ctx: &Ctx<'_>, subject: &Subject) -> Result<Value, Gap> {
    let setup = context(subject)?;
    let timing = timing(&setup)?;
    if timing != Timing::LimitAtLine {
        return Ok(Value::Bool(false));
    }
    let scenario = scenario(subject)?;
    let cushion_ppm = param(subject, params::CUSHION_PPM)?;
    let zone_ppm = param(subject, params::ZONE_PPM)?;
    let falling = param_u32(subject, params::FALLING_CLOSES)?;
    let x = i128::from(scenario.invalidation.raw());
    let h = i128::from(scenario.hard_stop.raw());
    if cushion_ppm == 0 || x <= h {
        return Ok(Value::Bool(false));
    }
    let zone = i64::try_from((x - h) * i128::from(zone_ppm) / i128::from(cushion_ppm))
        .ok()
        .and_then(|raw| Price::new(raw, scenario.invalidation.scale()).ok())
        .ok_or(Gap::Undefined("zone_out_of_range"))?;
    // FLOW-1018 §1-9 (lead 10-19): the window is time — a trigger lane finer than the hold bar
    // is judged on the completed M15 lane, its run in those bars (`setup_entry::hold_lane`).
    let trigger = trigger_tf(subject)?;
    let minutes = fixed_width_ns(trigger)
        .and_then(|ns| u32::try_from(ns / 60_000_000_000).ok())
        .filter(|minutes| *minutes > 0)
        .ok_or(Gap::Undefined("hold_lane_not_intraday"))?;
    let (width, falling) = setup_entry::hold_lane(minutes, falling);
    let lane_tf = if width == minutes {
        trigger
    } else {
        Timeframe::M15
    };
    let lane = lane_bars(ctx, subject, lane_tf)?;
    let bars: Vec<Bar> = match session_position(ctx, subject, scenario.ready_at_ns)? {
        Some(session) => {
            let from = session.open_ns.max(scenario.ready_at_ns);
            lane.into_iter().filter(|bar| bar.ts_ns() >= from).collect()
        }
        None => Vec::new(),
    };
    setup_entry::hold_pressure(&scenario, falling, zone, &bars)
        .map(Value::Bool)
        .map_err(|_| Gap::Undefined("setup_hold_refused"))
}

/// `setup_x_broken` (module doc).
pub(super) fn setup_x_broken(ctx: &Ctx<'_>, _: usize, subject: &Subject) -> Cell {
    x_broken(ctx, subject).map_err(|gap| gap.cause("setup_x_broken"))
}

fn x_broken(ctx: &Ctx<'_>, subject: &Subject) -> Result<Value, Gap> {
    let scenario = scenario(subject)?;
    let timeframe = trigger_tf(subject)?;
    let lane = lane_bars(ctx, subject, timeframe)?;
    let trigger = since_ready(ctx, subject, timeframe, lane)?;
    let d1 = lane_bars(ctx, subject, Timeframe::D1)?;
    let held = Held {
        trigger: &trigger,
        d1: &d1,
        session: session_position(ctx, subject, scenario.ready_at_ns)?,
    };
    x_verdict(&scenario, &held, timeframe)
}

/// `setup_entry::x_broken`'s answer; undecided, the lane that does not reach back to ready
/// (`trigger_tf` names the trigger lane).
fn x_verdict(scenario: &Scenario, held: &Held<'_>, trigger_tf: Timeframe) -> Result<Value, Gap> {
    let reaches = |bars: &[Bar]| {
        bars.first()
            .is_some_and(|oldest| oldest.ts_ns() <= scenario.ready_at_ns)
    };
    match setup_entry::x_broken(scenario, held)
        .map_err(|_| Gap::Undefined("setup_entry_refused"))?
    {
        Some(broken) => Ok(Value::Bool(broken)),
        None if !reaches(held.d1) => Err(Gap::Cause(partial("bars_d1"))),
        None => Err(Gap::Cause(partial(&lane_input(trigger_tf)))),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use stock_data::screen::setups::Timing;
    use stock_domain::arrow_schema::Timeframe;
    use stock_domain::market::MarketId;
    use stock_strategy::eval::{Column, Kleene};

    use super::super::fixtures::{DAY, bar, flat_days, lot, p};
    use crate::anchors::{SetupContext, Subject, params};
    use crate::sources::HeldBar;
    use crate::{AsOf, FeatureLayer, Sources, Supply};

    const MIN: i64 = 60_000_000_000;
    /// The candidates became ready on day 5, after its open.
    const READY: i64 = 5 * DAY + 100;
    /// An hour into day 10's session.
    const NOW: i64 = 10 * DAY + 60 * MIN;

    /// A PB-BRK pair (A2, T2) of a V2 package on the M1 price lane.
    fn brk() -> SetupContext {
        SetupContext {
            pair: Some(("A2_BOX_BREAKOUT", Timing::LineCross)),
            scope: Timeframe::D1,
            support: None,
            has_support: false,
            setup_v2: true,
            anchor_observed_ns: None,
            intraday_momentum: false,
            price_tf: Timeframe::M1,
        }
    }

    /// A PB-PULL pair at its line (C4, T4) of a package before V2, on the M15 lane.
    fn pull_limit() -> SetupContext {
        SetupContext {
            pair: Some(("C4_SUPPORT_ZONE", Timing::LimitAtLine)),
            setup_v2: false,
            price_tf: Timeframe::M15,
            ..brk()
        }
    }

    /// Instrument `instrument`'s KR candidate of `setup`: E 10,000, X 9,500, H 9,000 (the scenario's
    /// ATR 500 at a 1× cushion), buffer 50 bp, chase 100 bp, M15 trigger lane.
    fn candidate(instrument: &str, setup: SetupContext) -> Subject {
        let mut subject = lot(0);
        subject.instrument = instrument.to_owned();
        subject.anchors.first_fill_ns = None;
        subject.anchors.entry_e = Some(p(10_000));
        subject.anchors.x = Some(p(9_500));
        subject.anchors.h = Some(p(9_000));
        subject.anchors.ready_ns = Some(READY);
        subject.anchors.detected_ns = Some(READY);
        subject.anchors.trigger_tf = Some(Timeframe::M15);
        subject.params = BTreeMap::from([
            (params::INVALIDATION_BUFFER_BPS, 50),
            (params::CUSHION_PPM, 1_000_000),
            (params::CHASE_BP, 100),
        ]);
        subject.setup = Some(setup);
        subject
    }

    /// Day 10's `timeframe` bars from the open, `width` apart, closing at `closes` (a ±10 range).
    fn today(width: i64, closes: &[i64]) -> Vec<HeldBar> {
        closes
            .iter()
            .enumerate()
            .map(|(k, &close)| {
                let ts = 10 * DAY + i64::try_from(k).expect("k") * width;
                (
                    bar(ts, close, close + 10, close - 10, close, 100),
                    ts + width,
                )
            })
            .collect()
    }

    /// The KR sessions of days 0–10 (390 minutes from each day's start), D1 closes 9,800 for days
    /// 0–9 of `instruments`.
    fn market(instruments: &[&str]) -> Sources {
        let mut sources = Sources::default();
        sources.set_sessions(
            MarketId::Kr,
            (0..=10).map(|d| (d * DAY, d * DAY + 390 * MIN)).collect(),
        );
        for instrument in instruments {
            sources.set_bars(
                MarketId::Kr,
                instrument,
                Timeframe::D1,
                flat_days(10, 9_800),
            );
        }
        sources
    }

    fn supply(sources: Sources, names: &[&str], subjects: &[Subject]) -> Supply {
        FeatureLayer::new(sources)
            .supply(names, subjects, AsOf::at(NOW))
            .expect("supply")
    }

    /// Each subject's truth in column `name`, or its cause.
    fn truths(supply: &Supply, name: &str, subjects: usize) -> Vec<Result<bool, String>> {
        let (_, column) = supply
            .columns
            .iter()
            .find(|(asked, _)| asked == name)
            .expect("asked");
        let Column::Bool(words) = column else {
            panic!("a truth column");
        };
        (0..subjects)
            .map(|i| {
                Kleene::<u64>::lane(words, i)
                    .ok_or_else(|| supply.causes[&(name.to_owned(), i)].clone())
            })
            .collect()
    }

    fn ok(truths: &[bool]) -> Vec<Result<bool, String>> {
        truths.iter().copied().map(Ok).collect()
    }

    /// One PB-BRK table run feeds arm, fire, the chase column and the explanation: a close over E
    /// fires; one past `E × 1.01` arms but is held back, recorded `chase_exceeded`.
    #[test]
    fn one_table_run_feeds_arm_fire_the_chase_and_the_record() {
        let mut sources = market(&["000001", "000002"]);
        sources.set_bars(
            MarketId::Kr,
            "000001",
            Timeframe::M1,
            today(MIN, &[9_900, 9_950, 10_050]),
        );
        sources.set_bars(
            MarketId::Kr,
            "000002",
            Timeframe::M1,
            today(MIN, &[9_900, 10_000, 10_200]),
        );
        let subjects = [candidate("000001", brk()), candidate("000002", brk())];
        let names = ["setup_arm", "setup_fire", "entry_chase_exceeded"];
        let supplied = supply(sources, &names, &subjects);
        assert_eq!(truths(&supplied, "setup_arm", 2), ok(&[true, true]));
        assert_eq!(truths(&supplied, "setup_fire", 2), ok(&[true, false]));
        assert_eq!(
            truths(&supplied, "entry_chase_exceeded", 2),
            ok(&[false, true])
        );
        let records = |i: usize| {
            supplied
                .explanation(i)
                .and_then(|explanation| explanation.entry_records.clone())
        };
        assert_eq!(records(0), Some(vec![("close_location_ppm", 500_000)]));
        assert_eq!(
            records(1),
            Some(vec![("close_location_ppm", 500_000), ("chase_exceeded", 1)])
        );
    }

    /// A D1 close over E after the detection makes the PB-BRK pair PB-BRK-PB: the table reads the
    /// confirmation lane (none = its input missing; no touch of `E + ATR/2` = armed, not fired).
    #[test]
    fn a_confirmed_breakout_trades_by_the_pullback_rule() {
        let mut sources = market(&["000001", "000002"]);
        for instrument in ["000001", "000002"] {
            let mut d1 = flat_days(10, 9_800);
            d1[7].0 = bar(7 * DAY, 9_800, 10_110, 9_790, 10_100, 1_000);
            sources.set_bars(MarketId::Kr, instrument, Timeframe::D1, d1);
            sources.set_bars(
                MarketId::Kr,
                instrument,
                Timeframe::M1,
                today(MIN, &[10_050]),
            );
        }
        sources.set_bars(
            MarketId::Kr,
            "000002",
            Timeframe::M5,
            today(5 * MIN, &[10_400, 10_400]),
        );
        let subjects = [candidate("000001", brk()), candidate("000002", brk())];
        let supplied = supply(sources, &["setup_arm", "setup_fire"], &subjects);
        assert_eq!(
            truths(&supplied, "setup_fire", 2),
            [Err("INPUT_MISSING{input=bars_m5}".to_owned()), Ok(false)]
        );
        assert_eq!(truths(&supplied, "setup_arm", 2)[1], Ok(true));
        assert_eq!(
            supplied
                .explanation(1)
                .and_then(|explanation| explanation.entry_records.clone()),
            Some(vec![("brk_pb", 1)])
        );
    }

    /// No sessions cannot place the instant: the sessions are an input.
    #[test]
    fn the_sessions_are_an_input() {
        let mut sources = market(&["000001"]);
        sources.set_bars(
            MarketId::Kr,
            "000001",
            Timeframe::M1,
            today(MIN, &[9_900, 9_950, 10_050]),
        );
        let mut unsessioned = Sources::default();
        for timeframe in [Timeframe::D1, Timeframe::M1] {
            let lane = sources
                .bars(MarketId::Kr, "000001", timeframe)
                .expect("lane")
                .to_vec();
            unsessioned.set_bars(MarketId::Kr, "000001", timeframe, lane);
        }
        let supplied = supply(unsessioned, &["setup_fire"], &[candidate("000001", brk())]);
        assert_eq!(
            truths(&supplied, "setup_fire", 1),
            [Err("INPUT_MISSING{input=sessions}".to_owned())]
        );
    }

    /// Before V2 the timing kernel decides (T4: the latest close at or under the line's band and
    /// over X less the buffer) and records nothing.
    #[test]
    fn the_timing_kernel_decides_a_package_before_v2() {
        let mut sources = market(&["000001", "000002"]);
        sources.set_bars(
            MarketId::Kr,
            "000001",
            Timeframe::M15,
            today(15 * MIN, &[10_100, 9_900]),
        );
        sources.set_bars(
            MarketId::Kr,
            "000002",
            Timeframe::M15,
            today(15 * MIN, &[9_600, 9_400]),
        );
        let subjects = [
            candidate("000001", pull_limit()),
            candidate("000002", pull_limit()),
        ];
        let names = ["setup_fire", "entry_chase_exceeded"];
        let supplied = supply(sources, &names, &subjects);
        assert_eq!(truths(&supplied, "setup_fire", 2), ok(&[true, false]));
        assert_eq!(
            truths(&supplied, "entry_chase_exceeded", 2),
            ok(&[false, false])
        );
        assert_eq!(
            supplied
                .explanation(0)
                .and_then(|explanation| explanation.entry_records.clone()),
            Some(Vec::new())
        );
    }

    /// PB-MOM fires on a price bar from the anchor's on that closed at or over E; a candidate
    /// without a pair has no setup verdict.
    #[test]
    fn the_momentum_rule_fires_from_the_anchor_bar() {
        let mut sources = market(&["000001", "000002"]);
        sources.set_bars(
            MarketId::Kr,
            "000001",
            Timeframe::M1,
            today(MIN, &[10_100, 9_900, 9_950]),
        );
        sources.set_bars(
            MarketId::Kr,
            "000002",
            Timeframe::M1,
            today(MIN, &[9_900, 9_950, 10_000]),
        );
        let mom = SetupContext {
            pair: None,
            anchor_observed_ns: Some(10 * DAY + 2 * MIN),
            intraday_momentum: true,
            ..brk()
        };
        let subjects = [candidate("000001", mom), candidate("000002", mom)];
        let names = ["mom_arm", "mom_fire", "entry_chase_exceeded", "setup_arm"];
        let supplied = supply(sources, &names, &subjects);
        assert_eq!(truths(&supplied, "mom_arm", 2), ok(&[false, true]));
        assert_eq!(truths(&supplied, "mom_fire", 2), ok(&[false, true]));
        assert_eq!(
            truths(&supplied, "entry_chase_exceeded", 2),
            ok(&[false, false])
        );
        assert_eq!(
            truths(&supplied, "setup_arm", 2)[0],
            Err("FEATURE_UNDEFINED{feature=setup_arm,why=no_setup_pair}".to_owned())
        );
    }

    /// The T4 hold presses on falling trigger closes in the zone over E at the line, whether or not
    /// the hold acts (the definition's); another timing is false, a package stating no zone its
    /// input missing.
    #[test]
    fn the_entry_hold_presses_at_the_line_whether_or_not_it_acts() {
        let mut sources = market(&["000001"]);
        sources.set_bars(
            MarketId::Kr,
            "000001",
            Timeframe::M15,
            today(15 * MIN, &[10_300, 10_200, 10_100]),
        );
        let held = |setup: SetupContext| {
            let mut subject = candidate("000001", setup);
            subject
                .params
                .extend([(params::ZONE_PPM, 1_000_000), (params::FALLING_CLOSES, 2)]);
            subject
        };
        let ladderless = candidate("000001", pull_limit());
        let subjects = [held(pull_limit()), held(brk()), ladderless];
        let supplied = supply(sources, &["setup_hold_pressure"], &subjects);
        assert_eq!(
            truths(&supplied, "setup_hold_pressure", 3),
            [
                Ok(true),
                Ok(false),
                Err("INPUT_MISSING{input=package}".to_owned())
            ]
        );
    }

    /// FLOW-1018 §1-9 (lead 10-19): the hold's window is time — an M1 package's run of 45 closes
    /// (45 minutes) is judged as three closes on the completed M15 lane: three falling M15 closes
    /// press it; an M1 lane's own falling closes do not stand in for the M15 lane it lacks.
    #[test]
    fn an_m1_packages_hold_reads_the_m15_lane_for_the_same_minutes() {
        let closes = [10_400, 10_300, 10_200, 10_100];
        let mut sources = market(&["000001", "000002"]);
        sources.set_bars(
            MarketId::Kr,
            "000001",
            Timeframe::M15,
            today(15 * MIN, &closes),
        );
        sources.set_bars(MarketId::Kr, "000002", Timeframe::M1, today(MIN, &closes));
        let m1 = |instrument: &str| {
            let mut subject = candidate(instrument, pull_limit());
            subject.anchors.trigger_tf = Some(Timeframe::M1);
            subject
                .params
                .extend([(params::ZONE_PPM, 1_000_000), (params::FALLING_CLOSES, 45)]);
            subject
        };
        let subjects = [m1("000001"), m1("000002")];
        let supplied = supply(sources, &["setup_hold_pressure"], &subjects);
        let got = truths(&supplied, "setup_hold_pressure", 2);
        assert_eq!(got[0], Ok(true), "{got:?}");
        assert!(got[1].is_err(), "{got:?}");
    }

    /// A D1 close under X less the buffer since ready breaks X; a trigger lane that does not reach
    /// back to ready cannot say it held.
    #[test]
    fn x_breaks_on_a_d1_close_and_an_unbroken_x_needs_the_whole_window() {
        let mut sources = market(&["000001", "000002"]);
        let mut d1 = flat_days(10, 9_800);
        d1[7].0 = bar(7 * DAY, 9_800, 9_810, 9_390, 9_400, 1_000);
        sources.set_bars(MarketId::Kr, "000001", Timeframe::D1, d1);
        for instrument in ["000001", "000002"] {
            sources.set_bars(
                MarketId::Kr,
                instrument,
                Timeframe::M15,
                today(15 * MIN, &[9_900]),
            );
        }
        let subjects = [candidate("000001", brk()), candidate("000002", brk())];
        let supplied = supply(sources, &["setup_x_broken"], &subjects);
        assert_eq!(
            truths(&supplied, "setup_x_broken", 2),
            [Ok(true), Err("INPUT_PARTIAL{input=bars_m15}".to_owned())],
            "the M15 trigger lane does not reach back to ready"
        );
    }

    /// PB-MOM's X break reads the price lane cut at ready (lead 6e): a low at H since ready breaks;
    /// a lane holding no bar begun at ready cannot say X held, and bars before ready are no ground
    /// either way.
    #[test]
    fn the_momentum_x_break_reads_the_price_lane_from_ready() {
        let mut sources = market(&["000001", "000002", "000003"]);
        let lane = |lows: &[(i64, i64)]| -> Vec<HeldBar> {
            lows.iter()
                .map(|&(ts, low)| (bar(ts, low + 50, low + 60, low, low + 50, 100), ts + MIN))
                .collect()
        };
        // From ready: a low at H (9,000) one minute in.
        sources.set_bars(
            MarketId::Kr,
            "000001",
            Timeframe::M1,
            lane(&[(READY, 9_600), (READY + MIN, 9_000)]),
        );
        // From ready, held over H.
        sources.set_bars(
            MarketId::Kr,
            "000002",
            Timeframe::M1,
            lane(&[(READY, 9_600), (READY + MIN, 9_700)]),
        );
        // A break before ready and nothing begun at ready: no ground.
        sources.set_bars(
            MarketId::Kr,
            "000003",
            Timeframe::M1,
            lane(&[(READY - MIN, 8_900), (READY + MIN, 9_700)]),
        );
        let mom = SetupContext {
            pair: None,
            anchor_observed_ns: Some(READY + 2 * MIN),
            intraday_momentum: true,
            ..brk()
        };
        let subjects = [
            candidate("000001", mom),
            candidate("000002", mom),
            candidate("000003", mom),
        ];
        let supplied = supply(sources, &["mom_x_broken"], &subjects);
        assert_eq!(
            truths(&supplied, "mom_x_broken", 3),
            [
                Ok(true),
                Ok(false),
                Err("INPUT_PARTIAL{input=bars_m1}".to_owned())
            ]
        );
    }
}
