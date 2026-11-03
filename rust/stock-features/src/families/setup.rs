//! A candidate's entry kernels (the scan's `setup_slot`, `playbook_verdict` and `mom_slot`). One
//! kernel run per subject: arm, fire, the chase record and the explanation read the same verdict.
//! The kernels read the lanes they name; the guard slot binds on `OHLCV.D1`
//! (`registry::inputs::bind_entry`, FIX-1021 §2-5: no intraday lane is a required capability of
//! an entry).
//!
//! * `setup_arm` / `setup_fire` — a SetupV2 package's playbook trigger table
//!   (`playbook_entry::decide`) on the price lane (`SetupContext::price_tf`) and the candidate's
//!   live print (`SubjectAnchors::live_print`, the latest price when it is newer than the lane's
//!   last bar): a resting rule (PB-PULL, PB-RET, PB-REV, PB-BRK-PB and — 2026-10-28 — PB-BRK
//!   before its breakout, its `E` the factory's pre-breakout line) decides without them before
//!   the session — its limit rests at `E` for the opening auction — and inside the session waits
//!   for a print or bar of that session (2026-11-03). Otherwise the STR-31 timing kernel
//!   (`setup_entry::arm_fire`) on the price lane; a signal-bar timing reads the lane since ready
//!   instead. The table's rule is the support's playbook, else the pair's. A PB-BRK pair whose
//!   breakout a D1 close confirmed (`after_breakout_now`, no support) trades as PB-BRK-PB. The
//!   chase cap is the package's (`params::CHASE_BP`) on a marketable rule, 0 on a resting one.
//! * `mom_arm` / `mom_fire` — PB-MOM (`Rule::Mom`): a completed price-lane bar begun at or after
//!   the anchor's bar closed at or over `E` (the arm and the fire of one table run, the fire held
//!   back past the chase cap). The anchor's bar is its observation less one price bar; the
//!   detection is ready, since a momentum anchor has no setup detection.
//! * `mom_x_broken` — `setup_entry::x_broken` on the price lane cut at ready (its bars begun at or
//!   after ready — the scan's `mom_slot`, lead 6e 2026-10-14: "ready 이후 X 이탈", a bar before
//!   ready is no ground) and D1, on the daily-and-intraday ground: the lane covers ready only with
//!   a bar begun at ready.
//! * `entry_chase_exceeded` — the subject's entry verdict (PB-MOM's for a momentum anchor, else the
//!   setup kernel's) held the fire back for the chase cap (`chase_exceeded`). The timing kernel
//!   records none.
//! * `setup_x_broken` — `setup_entry::x_broken` on the daily ground (FIX-1021 §2-1): a D1 close
//!   under `X` less the buffer or a D1 low at `H` since ready, or a price-lane low at `H` since
//!   ready (the live price against `H`; the trigger lane where the package states no price lane).
//!   An unbroken `X` needs the D1 lane only.
//!
//! An X break the bars cannot decide names the lane that does not reach back to ready:
//! `INPUT_PARTIAL{bars_d1}` or the price lane's.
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
use stock_data::structure::setup_entry::{self, Ground, Held, Scenario, SessionPosition};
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

/// The lane a setup's X break reads the live price on: its price lane, else the scenario's
/// trigger lane.
fn price_lane(subject: &Subject) -> Result<Timeframe, Gap> {
    subject
        .setup
        .map(|setup| setup.price_tf)
        .or(subject.anchors.trigger_tf)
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
        Some(Playbook::Pull | Playbook::Ret | Playbook::Rev) => Rule::Resting,
        Some(Playbook::Brk | Playbook::BrkPb)
            if support.is_none()
                && setup.pair_playbook() == Some(Playbook::Brk)
                && ctx.truth("after_breakout_now", i)? =>
        {
            Rule::BrkPb
        }
        // 2026-10-28: a breakout pair before its breakout rests its limit inside the base (the
        // factory's pre-breakout `E`) — the print-at-the-pivot rule is gone.
        Some(Playbook::Brk | Playbook::BrkPb) => Rule::Resting,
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
    let d1 = lane_bars(ctx, subject, Timeframe::D1)?;
    let session = session_position(ctx, subject, scenario.ready_at_ns)?;
    if setup.setup_v2 {
        let rule = table_rule(ctx, i, &setup, timing)?;
        let detected = subject
            .anchors
            .detected_ns
            .ok_or(Gap::Undefined("no_detection"))?;
        // A resting limit needs no intraday lane before the session (module doc): an absent one
        // reads empty — inside the session the table then waits for the session's first price.
        let price = match lane_bars(ctx, subject, setup.price_tf) {
            Ok(price) => price,
            Err(_) if !rule.marketable() => Vec::new(),
            Err(gap) => return Err(gap),
        };
        let chase_bp = if rule.marketable() {
            param_u32(subject, params::CHASE_BP)?
        } else {
            0
        };
        let lines = lines(subject, &scenario, detected, chase_bp)?;
        let lanes = Lanes {
            price: &price,
            d1: &d1,
            session,
            tick: subject.anchors.live_print,
        };
        return playbook_entry::decide(rule, &lines, &lanes)
            .map(|verdict| verdict.map(from_table))
            .map_err(|_| Gap::Undefined("playbook_entry_refused"));
    }
    let price = lane_bars(ctx, subject, setup.price_tf)?;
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
        d1: &d1,
        session,
        tick: None,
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
    x_verdict(&scenario, &held, setup.price_tf, Ground::DailyAndIntraday)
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

/// `setup_x_broken` (module doc).
pub(super) fn setup_x_broken(ctx: &Ctx<'_>, _: usize, subject: &Subject) -> Cell {
    x_broken(ctx, subject).map_err(|gap| gap.cause("setup_x_broken"))
}

fn x_broken(ctx: &Ctx<'_>, subject: &Subject) -> Result<Value, Gap> {
    let scenario = scenario(subject)?;
    let timeframe = price_lane(subject)?;
    // The live price against H is a reading: an absent lane reads empty (module doc).
    let price = lane_bars(ctx, subject, timeframe).unwrap_or_default();
    let d1 = lane_bars(ctx, subject, Timeframe::D1)?;
    let held = Held {
        trigger: &price,
        d1: &d1,
        session: session_position(ctx, subject, scenario.ready_at_ns)?,
    };
    x_verdict(&scenario, &held, timeframe, Ground::Daily)
}

/// `setup_entry::x_broken`'s answer on `ground`; undecided, the lane that does not reach back to
/// ready (`intraday` names the intraday lane).
fn x_verdict(
    scenario: &Scenario,
    held: &Held<'_>,
    intraday: Timeframe,
    ground: Ground,
) -> Result<Value, Gap> {
    let reaches = |bars: &[Bar]| {
        bars.first()
            .is_some_and(|oldest| oldest.ts_ns() <= scenario.ready_at_ns)
    };
    match setup_entry::x_broken(scenario, held, ground)
        .map_err(|_| Gap::Undefined("setup_entry_refused"))?
    {
        Some(broken) => Ok(Value::Bool(broken)),
        None if !reaches(held.d1) => Err(Gap::Cause(partial("bars_d1"))),
        None => Err(Gap::Cause(partial(&lane_input(intraday)))),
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
            score_tables: stock_strategy::playbook::score::ScoreTables::V1,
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

    /// The cause of a slot the held bars cannot decide.
    fn undecided(feature: &str) -> Result<bool, String> {
        Err(format!(
            "FEATURE_UNDEFINED{{feature={feature},why=bars_cannot_decide}}"
        ))
    }

    /// 2026-10-28: a PB-BRK pair before its breakout rests its limit at `E` (the factory's
    /// pre-breakout line) — it fires whatever the price over `X`, nothing is held back for a chase
    /// and nothing is recorded.
    #[test]
    fn a_breakout_pair_rests_its_limit_before_its_breakout() {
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
        assert_eq!(truths(&supplied, "setup_fire", 2), ok(&[true, true]));
        assert_eq!(
            truths(&supplied, "entry_chase_exceeded", 2),
            ok(&[false, false])
        );
        let records = |i: usize| {
            supplied
                .explanation(i)
                .and_then(|explanation| explanation.entry_records.clone())
        };
        assert_eq!(records(0), Some(Vec::new()));
        assert_eq!(records(1), Some(Vec::new()));
    }

    /// A D1 close over E after the detection makes the PB-BRK pair PB-BRK-PB, which rests its
    /// limit at E (FIX-1021 §2-2): no confirmation lane, no band touch — it fires on the D1 lane,
    /// once the session has a price of its own (2026-11-03: inside the session the previous
    /// close is not the price now; the instrument with no minute of the session waits).
    #[test]
    fn a_confirmed_breakout_rests_its_limit_at_e() {
        let mut sources = market(&["000001", "000002"]);
        for instrument in ["000001", "000002"] {
            let mut d1 = flat_days(10, 9_800);
            d1[7].0 = bar(7 * DAY, 9_800, 10_110, 9_790, 10_100, 1_000);
            sources.set_bars(MarketId::Kr, instrument, Timeframe::D1, d1);
        }
        sources.set_bars(MarketId::Kr, "000002", Timeframe::M1, today(MIN, &[10_400]));
        let subjects = [candidate("000001", brk()), candidate("000002", brk())];
        let supplied = supply(sources, &["setup_arm", "setup_fire"], &subjects);
        assert_eq!(
            truths(&supplied, "setup_fire", 2),
            vec![undecided("setup_fire"), Ok(true)]
        );
        assert_eq!(
            truths(&supplied, "setup_arm", 2),
            vec![undecided("setup_arm"), Ok(true)]
        );
        assert_eq!(
            supplied
                .explanation(1)
                .and_then(|explanation| explanation.entry_records.clone()),
            Some(vec![("brk_pb", 1)])
        );
    }

    /// FIX-1021 §2-2 · A6: a pullback rests its limit at E whatever its timing, and a price under
    /// X less the buffer holds it. 2026-11-03 (039200): inside the session, with no print or minute
    /// of that session yet, it waits — undecided, never fired on the previous close (before the
    /// session it still rests with no intraday lane: `playbook_entry`'s own test).
    #[test]
    fn a_pullback_waits_for_a_session_price_inside_the_session() {
        let mut sources = market(&["000001", "000002", "000003"]);
        sources.set_bars(MarketId::Kr, "000002", Timeframe::M1, today(MIN, &[9_400]));
        let pull = |pair: (&'static str, Timing)| SetupContext {
            pair: Some(pair),
            ..brk()
        };
        let subjects = [
            candidate("000001", pull(("C4_SUPPORT_ZONE", Timing::LimitAtLine))),
            candidate("000002", pull(("C4_SUPPORT_ZONE", Timing::LimitAtLine))),
            candidate("000003", pull(("C5_H2_PULLBACK", Timing::SignalBar))),
        ];
        let supplied = supply(sources, &["setup_arm", "setup_fire"], &subjects);
        assert_eq!(
            truths(&supplied, "setup_fire", 3),
            vec![undecided("setup_fire"), Ok(false), undecided("setup_fire")]
        );
        assert_eq!(
            truths(&supplied, "setup_arm", 3),
            vec![undecided("setup_arm"), Ok(false), undecided("setup_arm")]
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

    /// FIX-1021 §2-1: a D1 close under X less the buffer since ready breaks X, and so does a
    /// price-lane low at H; an unbroken X needs only the D1 lane — no M15 lane, no M1 lane.
    #[test]
    fn x_breaks_on_a_d1_close_or_a_low_at_h_and_holds_on_the_d1_lane() {
        let mut sources = market(&["000001", "000002", "000003"]);
        let mut d1 = flat_days(10, 9_800);
        d1[7].0 = bar(7 * DAY, 9_800, 9_810, 9_390, 9_400, 1_000);
        sources.set_bars(MarketId::Kr, "000001", Timeframe::D1, d1);
        sources.set_bars(MarketId::Kr, "000003", Timeframe::M1, today(MIN, &[9_010]));
        let subjects = [
            candidate("000001", brk()),
            candidate("000002", brk()),
            candidate("000003", brk()),
        ];
        let supplied = supply(sources, &["setup_x_broken"], &subjects);
        assert_eq!(
            truths(&supplied, "setup_x_broken", 3),
            ok(&[true, false, true])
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
