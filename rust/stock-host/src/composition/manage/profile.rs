//! FLOW-1018 §1-7 '구현 10-18 — 프로필' (정민님 2026-10-18 '익절·관리 = 셋업 × 종목 등급별 두 프로필 +
//! 강한 저항대 판단'): a held playbook lot's management profile, its strong-band judgment, the day
//! profile's surge and the rebuy watch a swing lot leaves at a rejection's exit — the host's
//! observations on an actionable bar, made before the machines read the lot (`judge::bar`); the
//! rules and the numbers are `stock_strategy::playbook::profile`'s.
//!
//! # The profile ([`observe_profile`])
//!
//! Set once, at the lot's first actionable bar — the bar that draws its TP lines — from its setup
//! family (its playbook and its pair's identity) and its stock grade: the grade's own story table
//! (G2 strategy audit M5, the same for every setup) on the instrument's `scrin_story` run
//! (`stock_features::score_supply::held_story`'s `grade_card`, the entry card's reading). A lot whose TP lines an earlier binary drew takes it on
//! the first bar this one judges (`LATE`). A person's lot is managed swing, its grade unread
//! (`HUMAN_LOT`): the playbook they chose manages it, the system takes no profit on it. An ungraded
//! stock (the story not in force) is swing — the cause kept, no grade made up — and undecided
//! (G2 strategy audit M7, "미정"): its first grade decides the profile once (`PM_PROFILE_DECIDED`;
//! one whose TP1 machine already acted stays swing), the promotion only after it.
//!
//! The grade is judged again once per new story run session: a day lot (not an F4 one) graded S or
//! A then is promoted to swing for the shares it holds, once, never back (`PM_PROFILE_PROMOTED`);
//! a swing lot's grade is kept current for its rebuy watch.
//!
//! # The strong band ([`observe_band`])
//!
//! On each new completed bar of the profile's timeframe (day M15; swing H1, else D1 where no H1
//! lane is held — the timeframe recorded) a resistance band of the bar's `STRUCTURE.CONFLUENCE`
//! fact whose strength is the zone machine's "strong" ([`super::ZONE_TP_MIN_STRENGTH_MILLI`]),
//! whose low is over the lot's average and outside TP1's minimum distance over the entry line
//! (`E + ⌈1.0·D⌉`, G2 strategy audit M3 — unknown `E` or `D`: the average alone, said on the
//! touch) and which the lot has not broken out of (its id, else its low within
//! `BAND_PASSED_TICKS` ticks — L10), once the bar reaches it, is frozen and judged on that bar and
//! the next ones (`stock_strategy::playbook::profile::judge_band`): its confirmation is the bar's
//! measured CVD — the instrument's `trade_flow.v1` minutes, every row on its own aggressor code
//! (`CCLD_DVSN`), covering at least half the bar's volume — else on an intraday lane its volume
//! against its time-of-day expected volume (the past 20 sessions over the bar's span, the
//! derivation's profiles — M4), where none is handed the mean of the 20 bars before it, and on D1
//! that mean; which one recorded with why. A breakout or a rejection decides at once; "unclear"
//! only once the judgement window — the touch and the next bars, 3 on M15 and H1, 1 on D1 [U] —
//! ended with neither confirmed (M3): the window's bars until then are `PENDING`, recorded on the
//! band's latest judged bar only, and a bar whose confirmation is unknown does not count. An
//! episode keeps the timeframe its band was frozen on (a lot promoted mid-episode, an H1 lane that
//! appears under a D1 episode); a new episode reads the profile's. A bar is judged once: one
//! ending at or before the last judged end is not read again, on whichever timeframe. What each
//! verdict leaves for the rows:
//!
//! | verdict | day | swing |
//! |---|---|---|
//! | breakout | recorded (the M15 trail goes on) | `breakout_floor` = `⌊lo × (1 − b)⌋ −` the entry's cushion (pm `b9_band`, raise-only) |
//! | rejection, closed at or over the average plus the round trip | `reject_due` (exit `x11`: the whole lot, `TAKE_PROFIT`) | the same, and a rebuy watch for an S or A stock |
//! | unclear (the window ended, once an episode) | recorded | `half_due` once a lot (exit `x12`: the guard's shares, else ⌊q/2⌋) |
//!
//! A person's lot: every verdict recorded, no sale latched (the breakout's floor is a raise —
//! management — and stands). A rejection under the average plus the round trip takes no profit:
//! the stop and `X` hold the lot.
//!
//! # The surge ([`observe_surge`])
//!
//! A day lot whose completed trigger bar closes at least 2 × D1 ATR14 over the prior completed D1
//! close surged — once a lot (`PM_DAY_SURGE`): a third is taken on the surge itself (exit `x13`;
//! 2026-10-29, audit #4: the break-even it waited for, pm `b8s`, is gone), and the M15 trail starts
//! (pm `b3d` — the climax tighten).
//!
//! # The climax ([`observe_climax`])
//!
//! G2 strategy audit L2 (lead 10-18, [U]): a day lot's latest completed M15 bar after the fill
//! whose range is at least 2 × the M15 ATR14 of the bars before it, on at least 3 × its
//! time-of-day expected volume (the derivation's profiles, as the band's confirmation reads them;
//! else the bar mean, the cause recorded), closing over the average, is latched (`day_climax`,
//! `PM_DAY_CLIMAX`): pm `b10d` raises the stop to its low — raise-only, never at or over the price.
//!
//! # The rebuy watch ([`RebuyWatch`], [`rebuy_gate`])
//!
//! Left on the lot at a swing rejection's take-profit when the stock is graded S or A: the exit's
//! price (the rejection bar's close), the support under it (the highest `STRUCTURE.CONFLUENCE`
//! support band under it, else the lot's protected zone), its floor and the last session of the
//! watch (the 5th session after the exit's). In force once the lot is closed: the planner holds an
//! entry of the instrument whose `E` is not under the exit's price, or that is no support setup's
//! (a T4 limit at a support line; G2 strategy audit M2), (`GATE_REBUY_ABOVE_EXIT`) until the watch
//! ends — that session passed, a completed D1 close under the support's floor, or the entry's card
//! grading the stock under A — and the runner keeps the instrument on the watch list meanwhile
//! (`REBUY_WATCH`, M1).

use chrono::{Datelike, NaiveDate};
use serde::{Deserialize, Serialize};
use stock_data::bar::Bar;
use stock_data::calendar::{MarketCalendar, local_datetime, market_tz};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::numeric::{Price, RoundMode};
use stock_features::Sources;
use stock_runtime::event::EventId;
use stock_strategy::playbook::Playbook;
use stock_strategy::playbook::profile::{
    ACCUMULATION_PAIRS, ADVERSE_ABSORB_PAIR, BAND_PASSED_TICKS, BandConfirm, BandEdges,
    BandVerdict, EVENT_BREAKOUT_PAIR, Graded, ProfileMark, REBUY_WATCH_SESSIONS, SetupFamily,
    StockGrade, TradeProfile, band_inside_tp1_reach, band_window_bars, cvd_delta, day_climax,
    day_surge, decided_profile, grade_of, judge_band, ladder_waived, lot_profile_of, profile_of,
    promotes, rebuy_support_broken, surge_base, tod_volume_confirm, volume_confirm,
};
use stock_stream::facts::NormalizedFact;

use super::{
    BarStore, CapabilityId, Cause, ManageError, ManageOutput, ManagedLot, STRUCTURE_CONFLUENCE,
    TruthView, Work, ZONE_TP_MIN_STRENGTH_MILLI, actionable, before_rebase, entry_cushion,
    fact_event_id, readable_bars, tape_error,
};

/// The lot's readable `tf` bars on its basis (G2 safety audit 2 MED 2): [`readable_bars`] less
/// every bar that ended before the lot's latest capital action took effect — a judged bar, the
/// prior close and the volume history never mix the old basis with the new.
fn lot_lane(
    lot: &ManagedLot,
    bars: &BarStore,
    tf: Timeframe,
    scale: u8,
    now: i64,
) -> Vec<(Bar, i64)> {
    readable_bars(bars, lot.instrument(), tf, scale, now)
        .into_iter()
        .filter(|(_, end)| !before_rebase(lot, *end))
        .collect()
}

/// A held playbook lot's profile (module doc).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ProfileMemory {
    /// `DAY` or `SWING` (`TradeProfile::code`).
    pub(super) profile: String,
    /// `BREAKOUT` · `PULLBACK` · `ACCUMULATION` · `ADVERSE_ABSORB` (`SetupFamily::code`).
    pub(super) family: String,
    /// `S` … `C` when graded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) grade: Option<String>,
    /// Why not graded (`STORY_COVERAGE_LOW`, `STORY_NOT_SUPPLIED`, `HUMAN_LOT` …).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) grade_cause: Option<String>,
    /// The story score the grade was cut from, ppm.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) story_ppm: Option<u32>,
    /// The story run's session last judged (`YYYYMMDD`): the grade is judged again on a newer one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) story_session: Option<i64>,
    /// How it was set: `FIRST_BAR`, `LATE` (a lot whose TP lines an earlier binary drew),
    /// `HUMAN_LOT`.
    pub(super) source: String,
    /// When it was set, UTC ns.
    pub(super) set_at_ns: i64,
    /// When a day lot was promoted to swing, UTC ns.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) promoted_at_ns: Option<i64>,
    /// G2 strategy audit M7 (lead 10-18): set ungraded — managed by the swing rules, the profile
    /// not decided yet ("미정"); the first grade decides it once ([`observe_profile`]), after which
    /// only the promotion moves it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) undecided: bool,
    /// When the first grade decided an undecided lot's profile, UTC ns.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) decided_at_ns: Option<i64>,
    /// The first grade decided the lot day while ladder legs were planned or resting (G2
    /// strategy audit M7, lead 10-18): they are withdrawn on the next bar the lot is not frozen
    /// ([`legs_withdrawal_due`]), then this clears.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) legs_due: bool,
    /// Lead decision 10-18 (G2 safety recheck): a person cancelled one of the system's
    /// take-profit sales (the TP1 line's, a band rejection's, the unclear half, the surge's
    /// third) — none is sent again that session ([`person_hold_today`]); the stop and the
    /// protective sales are untouched; the next session judges again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) person_hold: Option<PersonHold>,
}

/// A person's cancel of a system take-profit sale ([`ProfileMemory::person_hold`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PersonHold {
    /// The cancelled sale's cause code.
    pub(super) cause: String,
    /// The market-local session it was cancelled in, `YYYYMMDD`.
    pub(super) session: i64,
    /// The person's command.
    pub(super) command_id: String,
    /// When, UTC ns.
    pub(super) at_ns: i64,
}

/// The sales a person's cancel holds for the session ([`ProfileMemory::person_hold`]): the
/// system's take-profit sales and (G3 8th safety recheck LOW-MED 5, lead 10-19) its reduce
/// filing's third (x1r) — a person who cancelled one is not sent it again that session.
pub(super) const fn person_holds(cause: Cause) -> bool {
    matches!(
        cause,
        Cause::Tp1(stock_strategy::playbook::tp1::Tp1Mark::LineSell)
            | Cause::BandRejectTakeProfit
            | Cause::BandUnclearHalf
            | Cause::DaySurgePart
            | Cause::Tp1Part
            | Cause::AdverseReduce
    )
}

/// Whether a person's cancel holds `lot`'s system take-profit sales now: cancelled in the
/// market-local session of `now`.
pub(super) fn person_hold_today(lot: &ManagedLot, now: i64) -> bool {
    let today = day_of(local_datetime(now, market_tz(lot.market())).date_naive());
    lot.memory
        .profile
        .as_ref()
        .and_then(|profile| profile.person_hold.as_ref())
        .is_some_and(|hold| hold.session == today)
}

/// Lead decision 10-18: a person's cancel of `lot`'s system take-profit sale of `cause` holds
/// those sales for the session — noted once, recorded (`PM_PERSON_CANCELLED_TAKE_PROFIT`).
/// Returns whether it held them: not for another cause, nor on a lot without profile memory.
pub(super) fn note_person_cancel(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    (cause, command_id): (Cause, &str),
    now: i64,
) -> bool {
    if !person_holds(cause) {
        return false;
    }
    let session = day_of(local_datetime(now, market_tz(lot.market())).date_naive());
    let Some(profile) = lot.memory.profile.as_mut() else {
        return false;
    };
    profile.person_hold = Some(PersonHold {
        cause: cause.code().to_owned(),
        session,
        command_id: command_id.to_owned(),
        at_ns: now,
    });
    record(
        work,
        lot,
        ProfileMark::PersonCancelledTakeProfit,
        format!(
            "a person cancelled the {} sale ({command_id}): the system's take-profit sales wait \
             until the next session ({session} held); the stop and the protective sales stand",
            cause.code()
        ),
    );
    true
}

impl ProfileMemory {
    /// The profile.
    pub(super) fn profile(&self) -> Option<TradeProfile> {
        TradeProfile::from_code(&self.profile)
    }

    /// The family.
    pub(super) fn family(&self) -> Option<SetupFamily> {
        SetupFamily::from_code(&self.family)
    }

    /// The grade, when graded.
    pub(super) fn grade(&self) -> Option<StockGrade> {
        self.grade.as_deref().and_then(StockGrade::from_code)
    }
}

/// The lot's profile when it has one (`None` before its first actionable bar and for every lot
/// that is no playbook lot).
pub(super) fn lot_profile(lot: &ManagedLot) -> Option<TradeProfile> {
    lot.memory.profile.as_ref().and_then(ProfileMemory::profile)
}

/// One strong band judged (module doc).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct BandWatch {
    /// Its low.
    pub(super) lo: Price,
    /// Its high.
    pub(super) hi: Price,
    /// Its strength, scale 3.
    pub(super) strength_milli: i64,
    /// The fact's id of it (`res<k>_id`), when stated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) id: Option<String>,
    /// The judgment timeframe (`M15`, `H1`, `D1`).
    pub(super) tf: String,
    /// The end of the bar that first reached it, UTC ns.
    pub(super) touched_end_ns: i64,
    /// An unclear verdict was recorded for it: its judgement window ended.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) unclear: bool,
    /// The bars of its judgement window judged so far without a breakout or a rejection (G2
    /// strategy audit M3; a bar whose confirmation is unknown is not counted).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub(super) judged: u32,
}

fn is_zero(value: &u32) -> bool {
    *value == 0
}

/// The latest bar judged against a band (module doc): the desk's why.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct BandJudged {
    /// `BREAKOUT` · `REJECTION` · `UNCLEAR` · `AWAY`, or `UNJUDGED`.
    pub(super) verdict: String,
    /// The judgment timeframe.
    pub(super) tf: String,
    /// The confirmation's source (`CVD`, `VOLUME`), when one was read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) basis: Option<String>,
    /// Why the CVD did not confirm it (`CVD_NOT_SUBSCRIBED`, `CVD_COVERAGE_LOW`,
    /// `CVD_SIDE_APPROXIMATE` …), or why no confirmation was read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) why: Option<String>,
    /// The bar's end, UTC ns.
    pub(super) bar_end_ns: i64,
    /// The bar's close.
    pub(super) close: Price,
    /// The band's low and high.
    pub(super) lo: Price,
    /// The band's high.
    pub(super) hi: Price,
    /// The bar's volume.
    pub(super) volume: i64,
    /// The volume the bar's was compared against: its time-of-day expected volume (`basis`
    /// `TOD_RVOL`) or the mean of the bars before it (`VOLUME`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) volume_mean: Option<i64>,
    /// The bar's CVD (buy- less sell-initiated volume), when measured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) cvd_delta: Option<i64>,
}

/// A held playbook lot's strong-band judgment (module doc).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct BandMemory {
    /// The band an episode is about, while one is open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) watch: Option<BandWatch>,
    /// The end of the last judgment bar read, UTC ns.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) last_judged_end_ns: Option<i64>,
    /// The latest bar judged against a band.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) last: Option<BandJudged>,
    /// The lows of the bands broken out of: never judged again as resistance (nor a band whose low
    /// lies within [`BAND_PASSED_TICKS`] ticks of one — the fact's next computation may move it).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) passed: Vec<Price>,
    /// The fact's ids of the bands broken out of (`res<k>_id`, when stated; G2 strategy audit L10).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) passed_ids: Vec<String>,
    /// A swing lot's breakout: the stop to this level (pm `b9_band`, raise-only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) breakout_floor: Option<Price>,
    /// A rejection at a profit decided the whole lot's take-profit (exit `x11`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) reject_due: bool,
    /// A swing lot's unclear verdict asked its half (exit `x12`), until the sale registers.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) half_due: bool,
    /// The half taken — once a lot.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) half_taken: bool,
}

/// A day lot's surge (module doc).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SurgeMemory {
    /// When it surged, UTC ns.
    pub(super) at_ns: i64,
    /// The trigger bar's close.
    pub(super) close: Price,
    /// The prior completed D1 close.
    pub(super) prior_close: Price,
    /// The base the surge was measured from: the higher of the prior D1 close and the average
    /// (G2 strategy audit H2); absent on a surge recorded before it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) base: Option<Price>,
    /// The D1 ATR14.
    pub(super) atr: Price,
    /// Its third taken (or a third rounded to no share).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) part_taken: bool,
    /// A capital action's basis could not carry its prices (G2 safety audit 2 LOW ②): they are the
    /// old basis's, kept for the record only — the surge stood and its third's once-a-lot mark
    /// stays (no decision reads a surge's prices).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) basis_lost: bool,
}

impl BandMemory {
    /// What stays when a capital action's basis cannot carry the band's prices (G2 safety audit 2
    /// LOW ②): the once-a-lot marks — the half taken or asked, a rejection's decided take-profit —
    /// the last judged end and the passed bands' ids; the prices go.
    pub(super) fn latches_only(&self) -> BandMemory {
        BandMemory {
            last_judged_end_ns: self.last_judged_end_ns,
            passed_ids: self.passed_ids.clone(),
            reject_due: self.reject_due,
            half_due: self.half_due,
            half_taken: self.half_taken,
            ..BandMemory::default()
        }
    }

    /// Every price re-based by `opt` (G2 safety audit 2 MED 2): the watched band, the passed
    /// lows, the breakout floor; the last judged bar (display) is dropped — its volume and close
    /// are the old basis's. `None` when a price cannot be priced on the new basis.
    pub(super) fn rebased(&self, opt: &dyn Fn(Price) -> Option<Price>) -> Option<BandMemory> {
        let watch = match &self.watch {
            Some(watch) => Some(BandWatch {
                lo: opt(watch.lo)?,
                hi: opt(watch.hi)?,
                ..watch.clone()
            }),
            None => None,
        };
        let passed = self
            .passed
            .iter()
            .map(|low| opt(*low))
            .collect::<Option<Vec<_>>>()?;
        let breakout_floor = match self.breakout_floor {
            Some(floor) => Some(opt(floor)?),
            None => None,
        };
        Some(BandMemory {
            watch,
            last: None,
            passed,
            breakout_floor,
            ..self.clone()
        })
    }
}

impl SurgeMemory {
    /// Every price re-based by `opt` (the closes, the base, the ATR); `None` when one cannot be.
    pub(super) fn rebased(&self, opt: &dyn Fn(Price) -> Option<Price>) -> Option<SurgeMemory> {
        let base = match self.base {
            Some(base) => Some(opt(base)?),
            None => None,
        };
        Some(SurgeMemory {
            close: opt(self.close)?,
            prior_close: opt(self.prior_close)?,
            base,
            atr: opt(self.atr)?,
            ..self.clone()
        })
    }
}

/// A day lot's latest intraday climax (module doc, "The climax"; G2 strategy audit L2): the pm row
/// `b10d` raises the stop to its low.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ClimaxMemory {
    /// The climax M15 bar's end, UTC ns.
    pub(super) bar_end_ns: i64,
    /// Its low: the stop's level.
    pub(super) low: Price,
    /// The M15 ATR14 before it.
    pub(super) atr: Price,
    /// Its volume.
    pub(super) volume: i64,
    /// The volume it was compared against: its time-of-day expected volume (`TOD_RVOL`) or the
    /// bar mean (`VOLUME`).
    pub(super) expected: i64,
    /// `TOD_RVOL` or `VOLUME`.
    pub(super) basis: String,
    /// When it was latched, UTC ns.
    pub(super) at_ns: i64,
}

impl ClimaxMemory {
    /// Its prices re-based by `opt` (G2 safety audit 2 MED 2: the low, the ATR); `None` when one
    /// cannot be.
    pub(super) fn rebased(&self, opt: &dyn Fn(Price) -> Option<Price>) -> Option<ClimaxMemory> {
        Some(ClimaxMemory {
            low: opt(self.low)?,
            atr: opt(self.atr)?,
            ..self.clone()
        })
    }
}

/// The rebuy watch a swing lot leaves at a rejection's take-profit (module doc).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RebuyWatch {
    /// The exit's price: the rejection bar's close.
    pub(super) exit_price: Price,
    /// The exit decision's market-local session, `YYYYMMDD`.
    pub(super) exit_day: i64,
    /// The watch's last session, `YYYYMMDD` (the [`REBUY_WATCH_SESSIONS`]th after the exit's).
    pub(super) until_day: i64,
    /// The support under the exit, when one was found: its low and high.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) support_lo: Option<Price>,
    /// Its high.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) support_hi: Option<Price>,
    /// `SUPPORT_BAND` or `PROTECTED_ZONE`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) support_source: Option<String>,
    /// A completed D1 close under it ends the watch: `⌊lo × (1 − b)⌋`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) floor: Option<Price>,
    /// The stock's grade at the exit (S or A).
    pub(super) grade: String,
    /// The rejected band's low and high.
    pub(super) band_lo: Price,
    /// Its high.
    pub(super) band_hi: Price,
    /// When the watch was left, UTC ns.
    pub(super) armed_at_ns: i64,
    /// The capital actions carried into the watch since it was left (G2 safety audit 2 MED
    /// residual, [`carry_watch`]): each one's identity, revision and factor.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) actions: Vec<WatchAction>,
    /// The latest carried action's boundary, UTC ns: the support's closes count from it (one
    /// basis).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) basis_from_ns: Option<i64>,
}

/// A capital action a rebuy watch was carried across ([`RebuyWatch::actions`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct WatchAction {
    /// The action's identity (`KnownAction::identity`).
    pub(super) id: String,
    /// Its revision carried.
    pub(super) revision: u32,
    /// Its share factor carried: new shares per old, `num / den`.
    pub(super) num: i64,
    /// The factor's denominator.
    pub(super) den: i64,
}

/// What the capital actions since a rebuy watch was left do to it ([`carry_watch`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum WatchCarry {
    /// No action inside the watch is new: it stands as it is.
    Same,
    /// Carried onto the new basis: the watch, and each action's words.
    Moved(Box<RebuyWatch>, Vec<String>),
    /// It cannot be carried: the watch ends, and why.
    Ended(String),
}

/// The rebuy watch `watch` carried across `actions` known at `now` (G2 safety audit 2 MED
/// residual, lead 10-18): every action whose boundary falls after the watch was left and at or
/// before `now` moves its prices — the exit's, the support's, the floor, the band's — by its
/// factor (a correction of one carried by `new / old`), as an open lot's memory moves
/// (`ManageMemory::rebased`); its boundary starts the support's closes. A price that cannot be
/// carried, or an action of no stated factor inside the watch, ends it (a split left uncarried
/// would let an entry at half the exit pass as under it, a consolidation would hold every
/// entry to the end).
///
/// `applied`: the actions the lot's position took while it was open (`PositionState::rebases`,
/// id → revision) — the open lot's memory moved the watch then (`ManageMemory::rebased`), so
/// one of them at or under that revision is never applied again (G2 safety recheck MED, lead
/// 10-18: a 1:2 split twice is a quarter); a broker-derived one (`<id>:BROKER_QTY`) covers its
/// unresolved action.
pub(super) fn carry_watch(
    watch: &RebuyWatch,
    actions: &crate::execution::share_actions::ShareActions,
    applied: &std::collections::BTreeMap<String, u32>,
    now: i64,
) -> WatchCarry {
    let inside = |boundary: i64| boundary > watch.armed_at_ns && boundary <= now;
    let mut carried = watch.clone();
    let mut notes = Vec::new();
    for action in &actions.known {
        if !inside(action.share.boundary_ns)
            || applied
                .get(&action.identity)
                .is_some_and(|revision| *revision >= action.revision)
        {
            continue;
        }
        let factor = action.share.factor;
        let held = carried
            .actions
            .iter()
            .position(|kept| kept.id == action.identity);
        let step = match held {
            Some(index) => {
                let kept = &carried.actions[index];
                let Ok(old) = stock_position::QtyFactor::new(kept.num, kept.den) else {
                    return WatchCarry::Ended(format!(
                        "the carried factor of {} cannot be read",
                        action.identity
                    ));
                };
                if old == factor || kept.revision >= action.revision {
                    continue;
                }
                match factor.over(old) {
                    Ok(step) => step,
                    Err(error) => {
                        return WatchCarry::Ended(format!(
                            "the correction of {} cannot be stepped: {error}",
                            action.identity
                        ));
                    }
                }
            }
            None => factor,
        };
        let opt = |price: Price| {
            step.price(price, stock_domain::numeric::RoundMode::Nearest)
                .ok()
        };
        let Some(mut moved) = carried.rebased(&opt) else {
            return WatchCarry::Ended(format!(
                "{} (ex {}, {}:{}) cannot price the watch on its basis",
                action.identity,
                action.ex_date,
                factor.num(),
                factor.den()
            ));
        };
        notes.push(format!(
            "{} ex {} ({}:{}): exit {} -> {}",
            action.identity,
            action.ex_date,
            factor.num(),
            factor.den(),
            carried.exit_price.raw(),
            moved.exit_price.raw()
        ));
        let entry = WatchAction {
            id: action.identity.clone(),
            revision: action.revision,
            num: factor.num(),
            den: factor.den(),
        };
        match held {
            Some(index) => moved.actions[index] = entry,
            None => moved.actions.push(entry),
        }
        moved.basis_from_ns = Some(
            moved
                .basis_from_ns
                .map_or(action.share.boundary_ns, |from| {
                    from.max(action.share.boundary_ns)
                }),
        );
        carried = moved;
    }
    if let Some(pending) = actions.unresolved.iter().find(|pending| {
        inside(pending.boundary_ns)
            && !applied.contains_key(&format!("{}{}", pending.identity, super::BROKER_QTY_SUFFIX))
    }) {
        return WatchCarry::Ended(format!(
            "{} ({}) states no factor ({}): the watch's prices cannot be carried",
            pending.identity, pending.date, pending.status
        ));
    }
    if notes.is_empty() {
        WatchCarry::Same
    } else {
        WatchCarry::Moved(Box::new(carried), notes)
    }
}

/// Whether `watch` has not passed its last session at `now` in `market` (its support aside).
pub(super) fn watch_open_on(
    watch: &RebuyWatch,
    market: stock_domain::market::MarketId,
    now: i64,
) -> bool {
    day_of(local_datetime(now, market_tz(market)).date_naive()) <= watch.until_day
}

/// A closed lot's rebuy watch across the capital actions known at `now` ([`carry_watch`]):
/// moved and recorded (`PM_REBUY_WATCH_REBASED`), or ended and recorded
/// (`PM_REBUY_WATCH_ENDED`) — normal rules then.
pub(super) fn rebuy_across_actions(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    actions: &crate::execution::share_actions::ShareActions,
    now: i64,
) {
    let Some(watch) = lot.memory.rebuy.clone() else {
        return;
    };
    let applied: std::collections::BTreeMap<String, u32> = lot
        .state
        .rebases()
        .iter()
        .map(|rebase| (rebase.action_id.clone(), rebase.revision))
        .collect();
    match carry_watch(&watch, actions, &applied, now) {
        WatchCarry::Same => {}
        WatchCarry::Moved(moved, notes) => {
            lot.memory.rebuy = Some(*moved);
            record(
                work,
                lot,
                ProfileMark::RebuyWatchRebased,
                format!("the rebuy watch carried across {}", notes.join("; ")),
            );
        }
        WatchCarry::Ended(why) => {
            lot.memory.rebuy = None;
            record(
                work,
                lot,
                ProfileMark::RebuyWatchEnded,
                format!("the rebuy watch ends: {why}"),
            );
        }
    }
}

/// G2 safety recheck MED (lead 10-18): an open lot's memory moved `watch` by the capital action
/// `id` at `revision` with `factor` (`ManageMemory::rebased` — the lot's own bars are on the
/// new basis from the action, `lot_lane`): noted on the watch, so the closed lot's carry never
/// applies it again ([`carry_watch`]), and its closes counted from `boundary_ns` (the action's
/// market-local midnight, as the carry's) — one basis however the watch was moved.
pub(super) fn note_watch_action(
    watch: &mut RebuyWatch,
    (id, revision): (&str, u32),
    factor: stock_position::QtyFactor,
    boundary_ns: Option<i64>,
) {
    let entry = WatchAction {
        id: id.to_owned(),
        revision,
        num: factor.num(),
        den: factor.den(),
    };
    match watch.actions.iter_mut().find(|kept| kept.id == id) {
        Some(kept) => *kept = entry,
        None => watch.actions.push(entry),
    }
    if let Some(boundary) = boundary_ns {
        watch.basis_from_ns = Some(
            watch
                .basis_from_ns
                .map_or(boundary, |from| from.max(boundary)),
        );
    }
}

impl RebuyWatch {
    /// Every price re-based by `opt` (G2 safety audit 2 MED 2): the exit's, the support's, the
    /// floor, the band's; `None` when one cannot be.
    pub(super) fn rebased(&self, opt: &dyn Fn(Price) -> Option<Price>) -> Option<RebuyWatch> {
        let option = |price: Option<Price>| match price {
            Some(price) => opt(price).map(Some),
            None => Some(None),
        };
        Some(RebuyWatch {
            exit_price: opt(self.exit_price)?,
            support_lo: option(self.support_lo)?,
            support_hi: option(self.support_hi)?,
            floor: option(self.floor)?,
            band_lo: opt(self.band_lo)?,
            band_hi: opt(self.band_hi)?,
            ..self.clone()
        })
    }
}

/// `YYYYMMDD` of a date.
fn day_of(date: NaiveDate) -> i64 {
    i64::from(date.year()) * 10_000 + i64::from(date.month()) * 100 + i64::from(date.day())
}

/// One record of the lot's profile (`Cause::Profile`).
fn record(work: &mut Work<'_>, lot: &ManagedLot, mark: ProfileMark, detail: String) {
    work.output(ManageOutput::Recorded {
        position_id: lot.position_id.clone(),
        cause: Cause::Profile(mark),
        code: mark.code().to_owned(),
        detail: Some(detail),
        intent_id: None,
    });
}

/// The lot's setup family (module doc): its playbook and its pair's identity (F4, PB-EVT's F1 and
/// a split-defined pair decide by the pair — G2 strategy audit H1: a ladder does not make a pair
/// an accumulation).
fn lot_family(lot: &ManagedLot, playbook: Playbook) -> SetupFamily {
    let scope = lot.memory.candidate_id.structural_scope();
    let pair = [ADVERSE_ABSORB_PAIR, EVENT_BREAKOUT_PAIR]
        .into_iter()
        .chain(ACCUMULATION_PAIRS)
        .find(|pair| scope.contains(pair));
    SetupFamily::of(playbook, pair)
}

/// The grade the instrument's story run gives the lot now, with the run's session.
fn judged_grade(
    lot: &ManagedLot,
    playbook: Playbook,
    sources: &Sources,
    calendar: &dyn MarketCalendar,
    now: i64,
) -> (Graded, Option<i64>) {
    let held = stock_features::score_supply::held_story(
        sources,
        calendar,
        lot.market(),
        lot.instrument(),
        playbook,
        now,
    );
    // G2 strategy audit M5: the grade's own table, not the lot's context.
    (
        grade_of(&held.grade_card, &held.causes),
        held.session.map(day_of),
    )
}

/// The record's words of a grade.
fn grade_words(graded: &Graded) -> String {
    match graded {
        Graded::Grade {
            grade,
            story_ppm,
            basis,
        } => {
            let (used, all) = basis.items();
            format!(
                "grade {} (story {story_ppm} ppm, {used}/{all} items, weight {} ppm, rule {})",
                grade.code(),
                basis.weight_used_ppm,
                stock_strategy::playbook::profile::STOCK_GRADE_RULE,
            )
        }
        Graded::Ungraded { cause } => format!("ungraded: {cause}"),
    }
}

/// The profile of a held playbook lot of `playbook` (module doc): set once at its first actionable
/// bar, its grade judged again on a newer story run and a day lot promoted.
pub(super) fn observe_profile(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    playbook: Playbook,
    sources: &Sources,
    calendar: &dyn MarketCalendar,
    now: i64,
) {
    let human = lot.state.pin().is_human_manual();
    let Some(memory) = lot.memory.profile.clone() else {
        let family = lot_family(lot, playbook);
        let (profile, graded, session, source) = if human {
            (
                TradeProfile::Swing,
                Graded::Ungraded {
                    cause: "HUMAN_LOT".to_owned(),
                },
                None,
                "HUMAN_LOT",
            )
        } else {
            let (graded, session) = judged_grade(lot, playbook, sources, calendar, now);
            let profile = lot_profile_of(family, graded.grade());
            let source = if lot.memory.tp.is_some() {
                "LATE"
            } else {
                "FIRST_BAR"
            };
            (profile, graded, session, source)
        };
        let (grade, grade_cause, story_ppm) = match &graded {
            Graded::Grade {
                grade, story_ppm, ..
            } => (Some(grade.code().to_owned()), None, Some(*story_ppm)),
            Graded::Ungraded { cause } => (None, Some(cause.clone()), None),
        };
        // G2 strategy audit M7: ungraded, the swing rules manage it until the first grade decides.
        let undecided = !human && graded.grade().is_none() && family != SetupFamily::AdverseAbsorb;
        lot.memory.profile = Some(ProfileMemory {
            profile: profile.code().to_owned(),
            family: family.code().to_owned(),
            grade,
            grade_cause,
            story_ppm,
            story_session: session,
            source: source.to_owned(),
            set_at_ns: now,
            promoted_at_ns: None,
            undecided,
            decided_at_ns: None,
            legs_due: false,
            person_hold: None,
        });
        record(
            work,
            lot,
            ProfileMark::Set,
            format!(
                "profile {}{} family {} {} source {source}{}",
                profile.code(),
                if undecided {
                    " (undecided: the swing rules until the first grade decides it)"
                } else {
                    ""
                },
                family.code(),
                grade_words(&graded),
                session.map_or_else(String::new, |day| format!(" story run {day}")),
            ),
        );
        return;
    };
    if human {
        return;
    }
    let (graded, session) = judged_grade(lot, playbook, sources, calendar, now);
    // Once per newer story run (a run not read changes nothing: no grade is made up).
    let Some(session) = session.filter(|day| memory.story_session.is_none_or(|last| *day > last))
    else {
        return;
    };
    let (Some(profile), Some(family)) = (memory.profile(), memory.family()) else {
        return;
    };
    if memory.undecided
        && let Some(grade) = graded.grade()
    {
        decide_profile(work, lot, (family, grade, &graded), session, now);
        return;
    }
    let promoted = promotes(profile, family, graded.grade());
    if let Some(kept) = lot.memory.profile.as_mut() {
        kept.story_session = Some(session);
        match &graded {
            Graded::Grade {
                grade, story_ppm, ..
            } => {
                kept.grade = Some(grade.code().to_owned());
                kept.grade_cause = None;
                kept.story_ppm = Some(*story_ppm);
            }
            // FIX-1025 H4(c) (lead 10-25, TNL 10-22): a newer run that grades nothing does not
            // wipe the grade the lot already has — the profile was cut from it and stays, so the
            // grade it shows stays with it (an unknown value drops nothing); a lot never graded
            // takes the newer run's cause.
            Graded::Ungraded { cause } => {
                if kept.grade.is_none() {
                    kept.grade_cause = Some(cause.clone());
                }
            }
        }
        if promoted {
            kept.profile = TradeProfile::Swing.code().to_owned();
            kept.promoted_at_ns = Some(now);
        }
    }
    if promoted {
        record(
            work,
            lot,
            ProfileMark::Promoted,
            format!(
                "day to swing: family {} {} story run {session} — the shares held",
                family.code(),
                grade_words(&graded)
            ),
        );
    }
}

/// G2 strategy audit M7 (lead 10-18): the first grade of a lot set ungraded decides its profile,
/// once (`PM_PROFILE_DECIDED`) — the table's for its family and grade ([`lot_profile_of`]); a lot
/// whose TP1 machine already acted on the swing rules (`Guarded`, `Lined`, `Waived`: the TP1 guard
/// or its trail in force) stays swing, said so — the day rules would leave it without a trail.
/// After it, only the promotion moves the profile.
fn decide_profile(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    (family, grade, graded): (SetupFamily, StockGrade, &Graded),
    session: i64,
    now: i64,
) {
    let table = lot_profile_of(family, Some(grade));
    let tp_state = lot.memory.tp.as_ref().map(|tp| tp.state.clone());
    let acted = tp_state
        .as_deref()
        .is_some_and(|state| matches!(state, "Guarded" | "Lined" | "Waived"));
    let profile = decided_profile(family, grade, acted);
    // Lead 10-18 (M7): a lot decided day on a grade whose entry waives the ladder — a B or C
    // breakout or pullback (H1, [`ladder_waived`]) or an accumulation pair not entered at B or C —
    // enters once without its ladder: its legs not filled are withdrawn; the shares filled stay.
    // FIX-1025 H4(a) (lead 10-25) and 2026-10-29 (정민님 "3차진입까지"): on the V2 ladder pin
    // (`PmPackage::ladder_v2`) no grade withdraws the legs — a B or C lot keeps them as its entry
    // laid them; every earlier pin keeps its meaning.
    let every_entry_split = work.package(lot).is_ok_and(|package| package.ladder_v2);
    let waived = ladder_waived(family, Some(grade), every_entry_split)
        || (!every_entry_split && profile_of(family, Some(grade)).is_none());
    let legs = profile == TradeProfile::Day && waived && has_open_legs(lot);
    if let Some(kept) = lot.memory.profile.as_mut() {
        kept.story_session = Some(session);
        if let Graded::Grade {
            grade, story_ppm, ..
        } = graded
        {
            kept.grade = Some(grade.code().to_owned());
            kept.grade_cause = None;
            kept.story_ppm = Some(*story_ppm);
        }
        kept.profile = profile.code().to_owned();
        kept.undecided = false;
        kept.decided_at_ns = Some(now);
        kept.legs_due = legs;
    }
    record(
        work,
        lot,
        ProfileMark::Decided,
        format!(
            "decided {} at the first grade: family {} {} story run {session}{}{}",
            profile.code(),
            family.code(),
            grade_words(graded),
            if legs {
                " — its ladder legs not filled are withdrawn (one entry without the ladder), the \
                 shares filled managed as a day lot"
            } else {
                ""
            },
            if profile == table {
                String::new()
            } else {
                format!(
                    " — the table's DAY not taken: the TP1 machine already {} on the swing rules",
                    tp_state.as_deref().unwrap_or("-")
                )
            }
        ),
    );
}

/// The prior completed D1 close of `instrument` at `now`: the latest readable D1 bar of a session
/// before `now`'s market-local date.
fn prior_d1_close(lot: &ManagedLot, bars: &BarStore, scale: u8, now: i64) -> Option<Price> {
    let tz = market_tz(lot.market());
    let today = local_datetime(now, tz).date_naive();
    lot_lane(lot, bars, Timeframe::D1, scale, now)
        .iter()
        .rev()
        .find(|(_, end)| local_datetime(*end, tz).date_naive() < today)
        .map(|(bar, _)| bar.close())
}

/// The day profile's surge (module doc), judged on the completed trigger bar's `close` with the
/// D1 ATR14 of the lot's own basis ([`basis_d1_atr`]): once a lot.
pub(super) fn observe_surge(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    bars: &BarStore,
    (close, bar_start_ns): (Price, i64),
    now: i64,
) {
    if lot_profile(lot) != Some(TradeProfile::Day) || lot.memory.day_surge.is_some() {
        return;
    }
    // G2 strategy audit H2 (10-18): the move after the fill only — a bar that began before the
    // first fill does not count, and the base is the higher of the prior D1 close and the
    // average (a lot bought on the gap does not count the gap it paid for).
    if lot
        .memory
        .first_fill_ns
        .is_none_or(|first| bar_start_ns < first)
    {
        return;
    }
    let atr = basis_d1_atr(lot, bars, close.scale(), now);
    let (Some(atr), Some(prior)) = (atr, prior_d1_close(lot, bars, close.scale(), now)) else {
        return;
    };
    let base = surge_base(prior, lot.state.avg_price());
    if !day_surge(close, base, atr) {
        return;
    }
    lot.memory.day_surge = Some(SurgeMemory {
        at_ns: now,
        close,
        prior_close: prior,
        base: Some(base),
        atr,
        part_taken: false,
        basis_lost: false,
    });
    record(
        work,
        lot,
        ProfileMark::DaySurge,
        format!(
            "close {} over {} (the higher of the prior D1 close {} and the average) by 2 x D1 \
             ATR {} or more, on a bar after the fill: break-even first, then a third, and the M15 \
             trail starts",
            close.raw(),
            base.raw(),
            prior.raw(),
            atr.raw()
        ),
    );
}

/// The D1 ATR14 of `lot` on its own basis (G2 safety audit 2 LOW ③): the completed D1 bars the lot
/// may read less every bar that ended before its latest capital action ([`lot_lane`]) — the surge's
/// threshold never mixes the old basis's ranges with the new; `None` under fifteen such bars.
fn basis_d1_atr(lot: &ManagedLot, bars: &BarStore, scale: u8, now: i64) -> Option<Price> {
    let daily: Vec<Bar> = lot_lane(lot, bars, Timeframe::D1, scale, now)
        .into_iter()
        .map(|(bar, _)| bar)
        .collect();
    stock_data::indicators::wilder_atr(&daily, CLIMAX_ATR_PERIOD)
        .ok()
        .flatten()
        .and_then(|atr| atr.to_price_delta(RoundMode::Nearest).ok())
        .filter(|atr| atr.raw() > 0)
}

/// The ATR14 periods the climax reads on the M15 lane (the D1 ATR's period).
const CLIMAX_ATR_PERIOD: usize = 14;

/// The day profile's intraday climax (module doc, "The climax"; G2 strategy audit L2): the latest
/// completed M15 bar after the fill — its range against the M15 ATR14 of the bars before it, its
/// volume against its time-of-day expected volume (else the bar mean, the cause recorded), its
/// close against the average ([`day_climax`]) — latched as the lot's latest climax, recorded once a
/// bar; pm `b10d` raises the stop to its low. Read from `sources` (the time-of-day profiles).
pub(super) fn observe_climax(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    bars: &BarStore,
    sources: &Sources,
    now: i64,
) {
    if lot_profile(lot) != Some(TradeProfile::Day) || lot.state.pin().is_human_manual() {
        return;
    }
    let Some(first) = lot.memory.first_fill_ns else {
        return;
    };
    let average = lot.state.avg_price();
    let lane = lot_lane(lot, bars, Timeframe::M15, average.scale(), now);
    let Some(((bar, end), before)) = lane.split_last() else {
        return;
    };
    let (bar, end) = (*bar, *end);
    if bar.ts_ns() < first
        || lot
            .memory
            .day_climax
            .as_ref()
            .is_some_and(|climax| climax.bar_end_ns >= end)
    {
        return;
    }
    let prior: Vec<Bar> = before.iter().map(|(bar, _)| *bar).collect();
    let Some(atr) = stock_data::indicators::wilder_atr(&prior, CLIMAX_ATR_PERIOD)
        .ok()
        .flatten()
        .and_then(|atr| atr.to_price_delta(RoundMode::Up).ok())
    else {
        return;
    };
    // The volume it is held to: its time of day's, else the bar mean with the cause.
    let volumes: Vec<i64> = before.iter().map(|(bar, _)| bar.volume()).collect();
    let (expected, basis, why) = match tod_expected(lot, sources, (bar.ts_ns(), end)) {
        Ok(expected) => match tod_volume_confirm(bar.volume(), &expected) {
            BandConfirm::TodVolume { expected, .. } => (Some(expected), "TOD_RVOL", None),
            other => (
                volume_confirm(bar.volume(), &volumes).baseline(),
                "VOLUME",
                match other {
                    BandConfirm::Unknown(cause) => Some(cause),
                    _ => None,
                },
            ),
        },
        // G2 safety audit 2 LOW ④: a share basis not known compares nothing — no climax judged.
        Err(cause) if tod_basis_unknown(&cause) => return,
        Err(cause) => (
            volume_confirm(bar.volume(), &volumes).baseline(),
            "VOLUME",
            Some(cause),
        ),
    };
    let Some(expected) = expected else {
        return;
    };
    if !day_climax(&bar, atr, expected, average) {
        return;
    }
    lot.memory.day_climax = Some(ClimaxMemory {
        bar_end_ns: end,
        low: bar.low(),
        atr,
        volume: bar.volume(),
        expected,
        basis: basis.to_owned(),
        at_ns: now,
    });
    record(
        work,
        lot,
        ProfileMark::DayClimax,
        format!(
            "M15 bar ending {end}: range {}-{} over 2 x M15 ATR {}, volume {} over 3 x {} ({basis}{}), \
             close {} over the average {} — the stop to its low {} (raise-only)",
            bar.low().raw(),
            bar.high().raw(),
            atr.raw(),
            bar.volume(),
            expected,
            why.map_or_else(String::new, |why| format!(": {why}")),
            bar.close().raw(),
            average.raw(),
            bar.low().raw()
        ),
    );
}

/// The judgment timeframe of a lot on `profile` (module doc): day M15; swing H1 when the store
/// holds an H1 bar after the fill, else D1.
fn judgment_tf(
    lot: &ManagedLot,
    profile: TradeProfile,
    bars: &BarStore,
    (scale, first, now): (u8, i64, i64),
) -> Timeframe {
    match profile {
        TradeProfile::Day => Timeframe::M15,
        TradeProfile::Swing => {
            let h1 = lot_lane(lot, bars, Timeframe::H1, scale, now)
                .iter()
                .any(|(_, end)| *end > first);
            if h1 { Timeframe::H1 } else { Timeframe::D1 }
        }
    }
}

/// The bar's width in ns on an intraday timeframe (the CVD's window); `None` for D1.
const fn intraday_width_ns(tf: Timeframe) -> Option<i64> {
    match tf {
        Timeframe::M15 => Some(15 * 60_000_000_000),
        Timeframe::H1 => Some(60 * 60_000_000_000),
        _ => None,
    }
}

/// The one confirmation of `bar` (ending `end`, of `tf`) after the bars `prior` (module doc): its
/// measured CVD — every row of its minutes on the print's own aggressor code (G2 safety audit 2
/// LOW 9: one approximate minute makes the window `CVD_SIDE_MIXED`) — else on an intraday lane
/// its time-of-day volume (G2 strategy audit M4), where that cannot be read its volume against the
/// bar mean; on D1 the bar mean — with why the CVD (and the time of day) did not decide.
fn confirmation(
    lot: &ManagedLot,
    sources: &Sources,
    (bar, end, tf): (&Bar, i64, Timeframe),
    prior: &[i64],
) -> (BandConfirm, Option<String>) {
    let volume = || volume_confirm(bar.volume(), prior);
    let Some(width) = intraday_width_ns(tf) else {
        return (volume(), Some("CVD_D1_NOT_READ".to_owned()));
    };
    let start = end - width;
    let why = match sources.minute_flow(lot.market(), lot.instrument()) {
        None => "CVD_FLOW_NOT_HANDED".to_owned(),
        Some(Err(error)) => format!("CVD_FLOW_UNREADABLE:{error}"),
        Some(Ok(None)) => "CVD_NOT_SUBSCRIBED".to_owned(),
        Some(Ok(Some(flow))) => match flow.window_sides(start, end) {
            (0, approximate) if approximate > 0 => "CVD_SIDE_APPROXIMATE".to_owned(),
            (_, approximate) if approximate > 0 => "CVD_SIDE_MIXED".to_owned(),
            _ => {
                let (buy, sell) = flow.window(start, end);
                match cvd_delta(buy, sell, bar.volume()) {
                    Ok(delta) => return (BandConfirm::Cvd { delta }, None),
                    Err(cause) => cause.to_owned(),
                }
            }
        },
    };
    match tod_expected(lot, sources, (bar.ts_ns(), end)) {
        Ok(expected) => match tod_volume_confirm(bar.volume(), &expected) {
            BandConfirm::Unknown(cause) => (volume(), Some(format!("{why},{cause}"))),
            tod => (tod, Some(why)),
        },
        // G2 safety audit 2 LOW ④: the session's share basis not known (no share-action ledger
        // read, one unreadable, an action of no factor inside the baseline) — the volume is
        // compared with nothing, not with the bar mean: no verdict, the cause recorded.
        // (`observe_band` names the cause after the CVD's).
        Err(cause) if tod_basis_unknown(&cause) => (BandConfirm::Unknown(cause), Some(why)),
        Err(cause) => (volume(), Some(format!("{why},{cause}"))),
    }
}

/// The time-of-day causes of a share basis not known (G2 safety audit 2 LOW ④): the comparison
/// is not made at all (no bar-mean stand-in).
const TOD_BASIS_CAUSES: [&str; 3] = [
    "RVOL_TOD_SHARE_BASIS_UNKNOWN",
    "RVOL_TOD_SHARE_ACTIONS_UNREADABLE",
    "RVOL_TOD_SPLIT_UNRESOLVED",
];

/// Whether `cause` ([`tod_expected`]'s) is a share basis not known.
fn tod_basis_unknown(cause: &str) -> bool {
    cause
        .strip_prefix("TOD_BASELINE:")
        .is_some_and(|code| TOD_BASIS_CAUSES.contains(&code))
}

/// The past sessions' volumes over the span `[start, end)` of today's session (G2 strategy audit
/// M4; the derivation's profiles as the runner handed them, on today's share count): each
/// profile's cumulative volume at the span's end less at its start, the offsets counted from the
/// session's regular open — or why not (`TOD_NOT_HANDED`, `TOD_BASELINE:<code>` — the
/// derivation's refusal or `TOD_PROFILES_NOT_SET` — `TOD_OTHER_SESSION:<session>`,
/// `TOD_PROFILE_EMPTY`).
fn tod_expected(
    lot: &ManagedLot,
    sources: &Sources,
    (start, end): (i64, i64),
) -> Result<Vec<i64>, String> {
    let Some(tod) = sources.tod_profiles(lot.market(), lot.instrument()) else {
        return Err("TOD_NOT_HANDED".to_owned());
    };
    let profiles = tod
        .profiles
        .as_ref()
        .map_err(|why| format!("TOD_BASELINE:{}", why.split(':').next().unwrap_or(why)))?;
    if start < tod.open_ns || end <= start {
        return Err(format!("TOD_OTHER_SESSION:{}", tod.session));
    }
    profiles
        .iter()
        .map(|profile| {
            let at_end = stock_data::intraday::profile_at(profile, end - tod.open_ns)?;
            let at_start = stock_data::intraday::profile_at(profile, start - tod.open_ns)?;
            Some(at_end.saturating_sub(at_start))
        })
        .collect::<Option<Vec<i64>>>()
        .ok_or_else(|| "TOD_PROFILE_EMPTY".to_owned())
}

/// TP1's minimum distance over the entry line of `lot` (G2 strategy audit M3): its entry line `E`
/// (the core invalidation's frozen level, as the TP lines read it) and the D1 ATR frozen at entry
/// `D` on `scale`, when both are known.
fn tp1_reach_base(lot: &ManagedLot, scale: u8) -> Option<(Price, Price)> {
    let entry = lot
        .memory
        .invalid
        .as_ref()
        .map(|memory| memory.level)
        .filter(|line| line.scale() == scale)?;
    let atr = lot.memory.atr_at_entry.filter(|atr| atr.scale() == scale)?;
    Some((entry, atr))
}

/// Whether the band `(lo, id)` is one the lot broke out of (G2 strategy audit L10): its fact id
/// among the passed ids, or its low within [`BAND_PASSED_TICKS`] ticks of a passed low — the
/// fact's next computation may move a low by a tick or two.
fn band_passed(lot: &ManagedLot, memory: Option<&BandMemory>, lo: Price, id: Option<&str>) -> bool {
    let Some(memory) = memory else {
        return false;
    };
    if id.is_some_and(|id| memory.passed_ids.iter().any(|passed| passed == id)) {
        return true;
    }
    let tolerance = stock_data::tick::tick_size(lot.market(), lo)
        .ok()
        .and_then(|tick| tick.normalize_to(lo.scale()).ok())
        .map_or(0, |tick| {
            i128::from(tick.raw()) * i128::from(BAND_PASSED_TICKS)
        });
    memory.passed.iter().any(|low| {
        low.scale() == lo.scale()
            && (i128::from(low.raw()) - i128::from(lo.raw())).abs() <= tolerance
    })
}

/// The strong resistance bands of the view's `STRUCTURE.CONFLUENCE` fact over the lot's average,
/// outside TP1's minimum distance over its entry line when that is known (G2 strategy audit M3)
/// and that the lot has not broken out of ([`band_passed`]), on the lot's `scale`, lowest first;
/// the fact; and the words of the TP1 reach read.
fn strong_bands<'v>(
    lot: &ManagedLot,
    view: &'v TruthView,
    scale: u8,
    now: i64,
) -> Option<(&'v NormalizedFact, Vec<BandWatch>, String)> {
    let fact = view
        .facts
        .get(&CapabilityId(STRUCTURE_CONFLUENCE.to_owned()))
        .filter(|fact| {
            actionable(fact.quality) && fact.occurred_at_ns <= now && fact.available_at_ns <= now
        })?;
    let average = lot.state.avg_price();
    let memory = lot.memory.band.as_ref();
    let reach = tp1_reach_base(lot, scale);
    let reach_words = reach.map_or_else(
        || {
            "TP1's reach not read (no entry line or entry ATR on the lot's scale): over the average"
                .to_owned()
        },
        |(entry, atr)| {
            format!(
                "outside TP1's reach (E {} + 1.0 x D {})",
                entry.raw(),
                atr.raw()
            )
        },
    );
    let mut bands: Vec<BandWatch> = (1_u8..=5)
        .filter_map(|k| {
            let edge = |field: &str| {
                fact.values
                    .get(&format!("res{k}_{field}"))
                    .copied()
                    .and_then(|value| value.normalize_to(scale).ok())
            };
            let strength_milli = fact
                .values
                .get(&format!("res{k}_strength"))
                .copied()
                .and_then(|value| value.normalize_to(3).ok())
                .map(|value| value.raw())?;
            let (lo, hi) = (edge("lo")?, edge("hi")?);
            let id = fact.codes.get(&format!("res{k}_id")).cloned();
            let strong = strength_milli >= ZONE_TP_MIN_STRENGTH_MILLI;
            let over = average.scale() == scale && lo.raw() > average.raw();
            let reached = reach.is_none_or(|(entry, atr)| !band_inside_tp1_reach(lo, entry, atr));
            let fresh = !band_passed(lot, memory, lo, id.as_deref());
            (strong && over && reached && fresh && lo.raw() < hi.raw()).then(|| BandWatch {
                lo,
                hi,
                strength_milli,
                id,
                tf: String::new(),
                touched_end_ns: 0,
                unclear: false,
                judged: 0,
            })
        })
        .collect();
    bands.sort_by_key(|band| band.lo.raw());
    Some((fact, bands, reach_words))
}

/// The average plus the round trip (`cost_bps`) — what a take-profit stands at or over.
fn breakeven_line(lot: &ManagedLot, cost_bps: u32) -> i128 {
    let average = i128::from(lot.state.avg_price().raw());
    average + average * i128::from(cost_bps) / 10_000
}

/// Whether the TP1 guard's own sale sold the guard's shares (G2 safety audit 2 LOW 3): the TP1
/// machine is `Guarded` while the reducer holds no guard and the lot still holds shares — the
/// reducer ends a guard only when its bound sale sold all it kept (`settle_guard`; another sale
/// takes the structural shares first) — so the lot's half went at the guard's line.
pub(super) fn half_sold_by_guard(lot: &ManagedLot) -> bool {
    lot.memory
        .tp
        .as_ref()
        .is_some_and(|tp| tp.state == "Guarded")
        && lot.state.tp1_guard().is_none()
        && lot.state.qty().raw() > 0
        && !lot.state.phase().is_terminal()
}

/// LOW 3: a swing lot's unclear half not taken yet whose guard's shares its stop sold is taken —
/// once, recorded (`PM_BAND_HALF_BY_GUARD`): the half the profile asks is the guard's shares, and
/// they are gone; the rest is never halved again (no 75 % total).
fn settle_half_by_guard(work: &mut Work<'_>, lot: &mut ManagedLot) {
    let open = lot.memory.band.as_ref().is_none_or(|band| !band.half_taken);
    if !open || lot_profile(lot) != Some(TradeProfile::Swing) || !half_sold_by_guard(lot) {
        return;
    }
    let band = lot.memory.band.get_or_insert_with(BandMemory::default);
    let was_due = band.half_due;
    band.half_due = false;
    band.half_taken = true;
    record(
        work,
        lot,
        ProfileMark::HalfByGuard,
        format!(
            "the TP1 guard's stop sold the guard's shares{}: the swing lot's half (an unclear \
             verdict's) counts taken, the {} shares held are not halved again",
            if was_due {
                " before the unclear half's sale went"
            } else {
                ""
            },
            lot.state.qty().raw()
        ),
    );
}

/// Whether `lot` has a ladder leg planned or resting (M7's withdrawal has something to do).
fn has_open_legs(lot: &ManagedLot) -> bool {
    lot.state.ladder().rungs().iter().any(|rung| {
        rung.kind() == stock_position::RungKind::Ladder
            && (rung.status() == stock_position::RungStatus::Planned || rung.status().is_open())
    })
}

/// G2 strategy audit M7: whether a day decision's ladder withdrawal is due on `lot` now — taken
/// (cleared) when it is; a lot frozen by a contradiction or recovering an unknown order waits
/// (as `ladder.discard_unsent` does).
pub(super) fn legs_withdrawal_due(lot: &mut ManagedLot) -> bool {
    let due = lot
        .memory
        .profile
        .as_ref()
        .is_some_and(|profile| profile.legs_due);
    if !due
        || lot.memory.contradicted
        || lot.state.phase() == stock_position::PositionPhase::UnknownRecovery
    {
        return false;
    }
    if let Some(profile) = lot.memory.profile.as_mut() {
        profile.legs_due = false;
    }
    true
}

/// The strong-band judgment of a held playbook lot on its profile's timeframe (module doc): the
/// band frozen at the first bar that reaches it, each new completed bar judged against it, the
/// rows' latches set, the records written; the fact read joins the bar's read set.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub(super) fn observe_band(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    (view, read): (&TruthView, &mut Vec<EventId>),
    bars: &BarStore,
    sources: &Sources,
    (buffer_bps, cost_bps): (i64, u32),
    calendar: &dyn MarketCalendar,
    now: i64,
) -> Result<(), ManageError> {
    let Some(profile) = lot_profile(lot) else {
        return Ok(());
    };
    // G2 safety audit 2 LOW 3: the half is the guard's shares — once its stop sold them, taken.
    if !lot.state.pin().is_human_manual() {
        settle_half_by_guard(work, lot);
    }
    let Some(first) = lot.memory.first_fill_ns else {
        return Ok(());
    };
    let scale = lot.state.avg_price().scale();
    // An open episode keeps the timeframe its band was frozen on (a promoted lot's M15 band, a
    // swing lot's D1 band when an H1 lane appears); a new one reads the profile's.
    let tf = match lot
        .memory
        .band
        .as_ref()
        .and_then(|band| band.watch.as_ref())
    {
        Some(watch) => Timeframe::from_code(&watch.tf)
            .map_err(|_| ManageError::Internal("a band watch of no timeframe"))?,
        None => judgment_tf(lot, profile, bars, (scale, first, now)),
    };
    let lane = lot_lane(lot, bars, tf, scale, now);
    let Some(((bar, end), before)) = lane.split_last() else {
        return Ok(());
    };
    let (bar, end) = (*bar, *end);
    let last = lot
        .memory
        .band
        .as_ref()
        .and_then(|band| band.last_judged_end_ns);
    if end <= first || last.is_some_and(|last| end <= last) {
        return Ok(());
    }
    let mut memory = lot.memory.band.clone().unwrap_or_default();
    memory.last_judged_end_ns = Some(end);
    // The band: the episode's frozen one, else the lowest strong band the bar reaches.
    let mut watch = memory.watch.clone();
    if watch.is_none() {
        let Some((fact, bands, reach_words)) = strong_bands(lot, view, scale, now) else {
            lot.memory.band = Some(memory);
            return Ok(());
        };
        let Some(band) = bands
            .into_iter()
            .find(|band| bar.high().raw() >= band.lo.raw())
        else {
            lot.memory.band = Some(memory);
            return Ok(());
        };
        let id = fact_event_id(fact).map_err(tape_error)?;
        if !read.contains(&id) {
            read.push(id);
        }
        let band = BandWatch {
            tf: tf.code().to_owned(),
            touched_end_ns: end,
            ..band
        };
        record(
            work,
            lot,
            ProfileMark::BandTouched,
            format!(
                "strong band {}-{} (strength {}e-3{}, {reach_words}) reached on the {} bar ending \
                 {end}: judged over a window of {} bars",
                band.lo.raw(),
                band.hi.raw(),
                band.strength_milli,
                band.id
                    .as_deref()
                    .map_or_else(String::new, |id| format!(", {id}")),
                band.tf,
                band_window_bars(tf == Timeframe::D1)
            ),
        );
        watch = Some(band);
    }
    let Some(mut band) = watch else {
        lot.memory.band = Some(memory);
        return Ok(());
    };
    let prior: Vec<i64> = before.iter().map(|(bar, _)| bar.volume()).collect();
    let (confirm, why) = confirmation(lot, sources, (&bar, end, tf), &prior);
    let edges = BandEdges {
        lo: band.lo,
        hi: band.hi,
    };
    // G2 strategy audit M3: a breakout or a rejection decides at once; "unclear" only once the
    // judgement window ended with neither confirmed — its bars until then are pending (a bar of
    // unknown confirmation does not count). Inside the window a bar wholly under the band is a
    // close back under its low, not away.
    let window = band_window_bars(tf == Timeframe::D1);
    let verdict = judge_band(&bar, edges, &confirm, !band.unclear);
    let pending = !band.unclear
        && verdict == Some(BandVerdict::Unclear)
        && band.judged.saturating_add(1) < window;
    let volume_mean = confirm.baseline();
    let cvd = match &confirm {
        BandConfirm::Cvd { delta } => Some(*delta),
        _ => None,
    };
    let why = match &confirm {
        BandConfirm::Unknown(cause) => {
            Some(why.map_or_else(|| cause.clone(), |why| format!("{why},{cause}")))
        }
        _ => why,
    };
    memory.last = Some(BandJudged {
        verdict: if pending {
            "PENDING"
        } else {
            verdict.map_or("UNJUDGED", BandVerdict::code)
        }
        .to_owned(),
        tf: tf.code().to_owned(),
        basis: confirm.basis().map(str::to_owned),
        why: why.clone(),
        bar_end_ns: end,
        close: bar.close(),
        lo: band.lo,
        hi: band.hi,
        volume: bar.volume(),
        volume_mean,
        cvd_delta: cvd,
    });
    let human = lot.state.pin().is_human_manual();
    let in_profit = i128::from(bar.close().raw()) >= breakeven_line(lot, cost_bps);
    let words = format!(
        "band {}-{} on the {} bar ending {end}: close {} volume {}{}{}{}",
        band.lo.raw(),
        band.hi.raw(),
        tf.code(),
        bar.close().raw(),
        bar.volume(),
        volume_mean.map_or_else(String::new, |mean| format!(
            " {} {mean}",
            if confirm.basis() == Some("TOD_RVOL") {
                "expected at its time"
            } else {
                "mean"
            }
        )),
        cvd.map_or_else(String::new, |delta| format!(" cvd {delta}")),
        why.as_deref()
            .map_or_else(String::new, |why| format!(" ({why})")),
    );
    match verdict {
        None => {
            record(work, lot, ProfileMark::BandUnjudged, words);
            memory.watch = Some(band);
        }
        Some(BandVerdict::Away) => {
            // After an unclear window (or off the lot's scale) the episode ends without another
            // verdict: a later reach is a new one.
            memory.watch = None;
        }
        Some(BandVerdict::Breakout) => {
            memory.passed.push(band.lo);
            if let Some(id) = &band.id
                && !memory.passed_ids.contains(id)
            {
                memory.passed_ids.push(id.clone());
            }
            memory.watch = None;
            let floor = (profile == TradeProfile::Swing)
                .then(|| band_floor(lot, band.lo, buffer_bps))
                .flatten();
            if let Some(floor) = floor {
                memory.breakout_floor = Some(match memory.breakout_floor {
                    Some(kept) if kept.raw() >= floor.raw() => kept,
                    _ => floor,
                });
            }
            record(
                work,
                lot,
                ProfileMark::BandBreakout,
                format!(
                    "{words}: settled over the band, confirmed by {}{}",
                    confirm.basis().unwrap_or("-"),
                    floor.map_or_else(
                        || " — the trail goes on".to_owned(),
                        |floor| format!(" — the stop to just under it, {}", floor.raw())
                    )
                ),
            );
        }
        Some(BandVerdict::Rejection) => {
            memory.watch = None;
            // G2 strategy audit M12: a day lot leaves on a confirmed rejection whatever its
            // average (the day profile's "거부 = 전량"); a swing lot takes the profit only at or
            // over the average plus the round trip — under it the stop and X hold it.
            let day = profile == TradeProfile::Day;
            let take = !human && (in_profit || day);
            if take {
                memory.reject_due = true;
            }
            record(
                work,
                lot,
                ProfileMark::BandRejected,
                format!(
                    "{words}: turned back, confirmed by {}{}",
                    confirm.basis().unwrap_or("-"),
                    if human {
                        " — a person's lot: recorded, no sale"
                    } else if take && in_profit {
                        " — the whole lot takes its profit"
                    } else if take {
                        " — a day lot: the whole lot leaves even under its average"
                    } else {
                        " — under the average plus the round trip: no take-profit (the stop and X \
                         hold the lot)"
                    }
                ),
            );
            if take && profile == TradeProfile::Swing {
                arm_rebuy(
                    work,
                    lot,
                    view,
                    (&bar, band.lo, band.hi),
                    buffer_bps,
                    calendar,
                    now,
                );
            }
        }
        Some(BandVerdict::Unclear) if pending => {
            band.judged = band.judged.saturating_add(1);
            memory.watch = Some(band);
        }
        Some(BandVerdict::Unclear) => {
            if !band.unclear {
                band.judged = band.judged.saturating_add(1);
                band.unclear = true;
                let half = profile == TradeProfile::Swing
                    && !human
                    && !memory.half_taken
                    && lot.state.qty().raw() >= 2
                    && in_profit;
                if half {
                    memory.half_due = true;
                }
                record(
                    work,
                    lot,
                    ProfileMark::BandUnclear,
                    format!(
                        "{words}: neither a breakout nor a rejection confirmed in the window of \
                         {window} {} bars{}",
                        tf.code(),
                        if half {
                            " — half the lot takes its profit, the rest trails"
                        } else {
                            " — the trail goes on"
                        }
                    ),
                );
            }
            memory.watch = Some(band);
        }
    }
    lot.memory.band = Some(memory);
    Ok(())
}

/// A swing breakout's floor: `⌊lo × (1 − b)⌋` less the entry's cushion; `None` at or under zero.
fn band_floor(lot: &ManagedLot, lo: Price, buffer_bps: i64) -> Option<Price> {
    let under =
        i64::try_from(i128::from(lo.raw()) * i128::from(10_000 - buffer_bps) / 10_000).ok()?;
    let level = under.checked_sub(entry_cushion(lot)?)?;
    (level > 0)
        .then(|| Price::new(level, lo.scale()).ok())
        .flatten()
}

/// The watch's last session: the [`REBUY_WATCH_SESSIONS`]th open session after `day`; `None`
/// when the calendar does not answer within 30 days.
fn watch_until(calendar: &dyn MarketCalendar, day: NaiveDate) -> Option<NaiveDate> {
    let mut sessions = 0;
    for ahead in 1..=30_u64 {
        let next = day.checked_add_days(chrono::Days::new(ahead))?;
        match calendar.is_open_day(next) {
            Some(true) => {
                sessions += 1;
                if sessions == REBUY_WATCH_SESSIONS {
                    return Some(next);
                }
            }
            Some(false) => {}
            None => return None,
        }
    }
    None
}

/// The rebuy watch a swing lot leaves at a rejection's take-profit (module doc): an S or A stock
/// only, recorded either way.
fn arm_rebuy(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    view: &TruthView,
    (bar, band_lo, band_hi): (&Bar, Price, Price),
    buffer_bps: i64,
    calendar: &dyn MarketCalendar,
    now: i64,
) {
    let grade = lot.memory.profile.as_ref().and_then(ProfileMemory::grade);
    let Some(grade) = grade.filter(|grade| grade.strong()) else {
        let why = lot.memory.profile.as_ref().map_or_else(
            || "NO_PROFILE".to_owned(),
            |profile| match (&profile.grade, &profile.grade_cause) {
                (Some(grade), _) => format!("GRADE_{grade}"),
                (None, Some(cause)) => format!("UNGRADED:{cause}"),
                (None, None) => "UNGRADED".to_owned(),
            },
        );
        record(
            work,
            lot,
            ProfileMark::RebuyWatchNotSet,
            format!("no rebuy watch: the stock is not graded S or A ({why})"),
        );
        return;
    };
    let close = bar.close();
    let day = local_datetime(now, market_tz(lot.market())).date_naive();
    let Some(until) = watch_until(calendar, day) else {
        record(
            work,
            lot,
            ProfileMark::RebuyWatchNotSet,
            "no rebuy watch: the calendar does not answer the sessions after the exit".to_owned(),
        );
        return;
    };
    let support = support_under(lot, view, close, now);
    let floor = support.and_then(|(lo, _, _)| {
        i64::try_from(i128::from(lo.raw()) * i128::from(10_000 - buffer_bps) / 10_000)
            .ok()
            .and_then(|raw| Price::new(raw, lo.scale()).ok())
    });
    lot.memory.rebuy = Some(RebuyWatch {
        exit_price: close,
        exit_day: day_of(day),
        until_day: day_of(until),
        support_lo: support.map(|(lo, _, _)| lo),
        support_hi: support.map(|(_, hi, _)| hi),
        support_source: support.map(|(_, _, source)| source.to_owned()),
        floor,
        grade: grade.code().to_owned(),
        band_lo,
        band_hi,
        armed_at_ns: now,
        actions: Vec::new(),
        basis_from_ns: None,
    });
    record(
        work,
        lot,
        ProfileMark::RebuyWatchSet,
        format!(
            "rebuy watch until {}: only a support entry under the exit {} (grade {}){}",
            day_of(until),
            close.raw(),
            grade.code(),
            support.map_or_else(
                || ", no support band found under it".to_owned(),
                |(lo, hi, source)| format!(", support {}-{} ({source})", lo.raw(), hi.raw())
            )
        ),
    );
}

/// The support under the exit's `close`: the highest `STRUCTURE.CONFLUENCE` support band whose
/// high is under it, else the lot's protected zone when its high is under it.
fn support_under(
    lot: &ManagedLot,
    view: &TruthView,
    close: Price,
    now: i64,
) -> Option<(Price, Price, &'static str)> {
    let scale = close.scale();
    let band = view
        .facts
        .get(&CapabilityId(STRUCTURE_CONFLUENCE.to_owned()))
        .filter(|fact| {
            actionable(fact.quality) && fact.occurred_at_ns <= now && fact.available_at_ns <= now
        })
        .and_then(|fact| {
            (1_u8..=5)
                .filter_map(|k| {
                    let edge = |field: &str| {
                        fact.values
                            .get(&format!("sup{k}_{field}"))
                            .copied()
                            .and_then(|value| value.normalize_to(scale).ok())
                    };
                    let (lo, hi) = (edge("lo")?, edge("hi")?);
                    (lo.raw() < hi.raw() && hi.raw() < close.raw()).then_some((lo, hi))
                })
                .max_by_key(|(lo, _)| lo.raw())
        })
        .map(|(lo, hi)| (lo, hi, "SUPPORT_BAND"));
    band.or_else(|| {
        lot.memory
            .protected_zone
            .as_ref()
            .filter(|zone| zone.lo.scale() == scale && zone.hi.raw() < close.raw())
            .map(|zone| (zone.lo, zone.hi, "PROTECTED_ZONE"))
    })
}

/// The rebuy watch in force on a closed `lot` at `now` (module doc): its exit's price and its
/// last session, unless that session passed or a completed D1 close since the exit's session is
/// under the support's floor; `None` for an open lot or one that left no watch.
pub(super) fn rebuy_gate(
    lot: &ManagedLot,
    bars: &BarStore,
    now: i64,
) -> Option<super::super::plan::RebuyGate> {
    if !lot.state.phase().is_terminal() {
        return None;
    }
    let watch = lot.memory.rebuy.as_ref()?;
    let tz = market_tz(lot.market());
    let today = day_of(local_datetime(now, tz).date_naive());
    if today > watch.until_day {
        return None;
    }
    if let Some(floor) = watch.floor {
        let closes: Vec<Price> = lot_lane(lot, bars, Timeframe::D1, floor.scale(), now)
            .into_iter()
            .filter(|(_, end)| day_of(local_datetime(*end, tz).date_naive()) > watch.exit_day)
            // G2 safety audit 2 MED residual: one basis — no close from before a carried action.
            .filter(|(_, end)| watch.basis_from_ns.is_none_or(|from| *end > from))
            .map(|(bar, _)| bar.close())
            .collect();
        if rebuy_support_broken(&closes, floor) {
            return None;
        }
    }
    Some(super::super::plan::RebuyGate {
        exit_price: watch.exit_price,
        exit_day: watch.exit_day,
        until_day: watch.until_day,
        lot_id: lot.lot_id.as_str().to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(raw: i64) -> Price {
        Price::new(raw, 0).expect("price")
    }

    /// A watch left at 100 (armed at 1,000 ns) on 10,800 with its support 9,600–9,900, floor 9,500.
    fn watch() -> RebuyWatch {
        RebuyWatch {
            exit_price: p(10_800),
            exit_day: 20_261_016,
            until_day: 20_261_023,
            support_lo: Some(p(9_600)),
            support_hi: Some(p(9_900)),
            support_source: Some("SUPPORT_BAND".to_owned()),
            floor: Some(p(9_500)),
            grade: "A".to_owned(),
            band_lo: p(11_000),
            band_hi: p(11_200),
            armed_at_ns: 1_000,
            actions: Vec::new(),
            basis_from_ns: None,
        }
    }

    fn known(
        id: &str,
        revision: u32,
        boundary: i64,
        num: i64,
        den: i64,
    ) -> crate::execution::share_actions::KnownAction {
        crate::execution::share_actions::KnownAction {
            identity: id.to_owned(),
            revision,
            rows: Vec::new(),
            ex_date: "2026-10-19".to_owned(),
            share: stock_execution::corporate::ShareAction {
                boundary_ns: boundary,
                factor: stock_position::QtyFactor::new(num, den).expect("factor"),
            },
            prior: None,
        }
    }

    /// G2 safety audit 2 LOW ④: a share basis not known (no ledger read, one unreadable, an action
    /// of no factor inside the baseline) is no volume comparison; a short baseline or profiles not
    /// handed fall back to the bar mean (the cause recorded).
    #[test]
    fn a_share_basis_not_known_compares_no_volume() {
        for code in TOD_BASIS_CAUSES {
            assert!(tod_basis_unknown(&format!("TOD_BASELINE:{code}")), "{code}");
        }
        assert!(!tod_basis_unknown("TOD_BASELINE:RVOL_TOD_BASELINE_SHORT"));
        assert!(!tod_basis_unknown("TOD_BASELINE:TOD_PROFILES_NOT_SET"));
        assert!(!tod_basis_unknown("TOD_NOT_HANDED"));
    }

    /// G2 safety audit 2 MED residual (lead 10-18): a closed lot's rebuy watch is carried across a
    /// capital action inside it — a 1:2 split halves every price (an entry at 5,400 is no longer
    /// "under" a stale 10,800), a 5:1 consolidation multiplies them by five (an entry at 50,000 is
    /// not held to the old exit), the support's closes count from the action's boundary; carried
    /// once (a second reading changes nothing), a correction by new / old; an action before the
    /// watch or after `now` is not its; one of no stated factor ends the watch.
    #[test]
    fn a_closed_lots_rebuy_watch_is_carried_across_a_split_and_a_consolidation() {
        use crate::execution::share_actions::{ShareActions, UnresolvedAction};
        let split = ShareActions {
            known: vec![known("A:2026-10-19:SHARE", 1, 5_000, 2, 1)],
            unresolved: Vec::new(),
        };
        let none = std::collections::BTreeMap::new();
        let WatchCarry::Moved(halved, notes) = carry_watch(&watch(), &split, &none, 9_000) else {
            panic!("carried");
        };
        assert_eq!(
            (
                halved.exit_price,
                halved.support_lo,
                halved.floor,
                halved.band_hi
            ),
            (p(5_400), Some(p(4_800)), Some(p(4_750)), p(5_600))
        );
        assert_eq!(halved.basis_from_ns, Some(5_000));
        assert_eq!(halved.actions.len(), 1);
        assert!(notes[0].contains("exit 10800 -> 5400"), "{notes:?}");
        assert_eq!(
            carry_watch(&halved, &split, &none, 9_500),
            WatchCarry::Same,
            "once"
        );
        // Not inside the watch: before it was left, after now.
        assert_eq!(
            carry_watch(&watch(), &split, &none, 4_999),
            WatchCarry::Same
        );
        let before = ShareActions {
            known: vec![known("B:2026-10-01:SHARE", 1, 900, 2, 1)],
            unresolved: Vec::new(),
        };
        assert_eq!(
            carry_watch(&watch(), &before, &none, 9_000),
            WatchCarry::Same
        );

        let merge = ShareActions {
            known: vec![known("C:2026-10-19:SHARE", 1, 5_000, 1, 5)],
            unresolved: Vec::new(),
        };
        let WatchCarry::Moved(five, _) = carry_watch(&watch(), &merge, &none, 9_000) else {
            panic!("carried");
        };
        assert_eq!((five.exit_price, five.floor), (p(54_000), Some(p(47_500))));

        // A correction of the split to 1:4: the carried watch steps by 4/2.
        let corrected = ShareActions {
            known: vec![known("A:2026-10-19:SHARE", 2, 5_000, 4, 1)],
            unresolved: Vec::new(),
        };
        let WatchCarry::Moved(quarter, _) = carry_watch(&halved, &corrected, &none, 9_600) else {
            panic!("corrected");
        };
        assert_eq!(quarter.exit_price, p(2_700));
        assert_eq!(
            (quarter.actions[0].revision, quarter.actions[0].num),
            (2, 4)
        );

        let unknown = ShareActions {
            known: Vec::new(),
            unresolved: vec![UnresolvedAction {
                identity: "D:2026-10-19:SHARE".to_owned(),
                date: "2026-10-19".to_owned(),
                boundary_ns: 5_000,
                status: "FACTOR_MISSING: no ratio".to_owned(),
                rows: Vec::new(),
            }],
        };
        let WatchCarry::Ended(why) = carry_watch(&watch(), &unknown, &none, 9_000) else {
            panic!("ended");
        };
        assert!(why.contains("states no factor"), "{why}");

        // G2 safety recheck MED: open → the split → closed → the next tick. The open lot's
        // memory moved the watch and noted the action; the position took it — neither a
        // second halving by the note nor by the position's rebase.
        let open_moved = {
            let step = stock_position::QtyFactor::new(2, 1).expect("factor");
            let opt = |price: Price| {
                step.price(price, stock_domain::numeric::RoundMode::Nearest)
                    .ok()
            };
            let mut moved = watch().rebased(&opt).expect("moved");
            note_watch_action(&mut moved, ("A:2026-10-19:SHARE", 1), step, Some(5_000));
            moved
        };
        assert_eq!(open_moved.exit_price, p(5_400));
        assert_eq!(
            open_moved.basis_from_ns,
            Some(5_000),
            "one basis, as the carry's"
        );
        assert_eq!(
            carry_watch(&open_moved, &split, &none, 9_000),
            WatchCarry::Same,
            "the note: no second halving"
        );
        let taken = std::collections::BTreeMap::from([("A:2026-10-19:SHARE".to_owned(), 1)]);
        let WatchCarry::Moved(unnoted, _) = carry_watch(&watch(), &split, &none, 9_000) else {
            panic!("carried");
        };
        let mut stripped = (*unnoted).clone();
        stripped.actions.clear();
        assert_eq!(
            carry_watch(&stripped, &split, &taken, 9_000),
            WatchCarry::Same,
            "the position's rebase: no second halving"
        );
        let derived =
            std::collections::BTreeMap::from([("D:2026-10-19:SHARE:BROKER_QTY".to_owned(), 0)]);
        assert_eq!(
            carry_watch(&watch(), &unknown, &derived, 9_000),
            WatchCarry::Same,
            "a broker-derived rebase covers its unresolved action"
        );
    }

    /// G2 safety audit 2 MED 2: a capital action moves every price the profile memories hold —
    /// a 1:2 split halves them, a 5:1 consolidation multiplies them by five — the band's watch,
    /// passed lows and floor, the surge's closes, base and ATR, the rebuy watch's prices; the
    /// band's last judged bar (the old basis's volume and close) is dropped; a price the new
    /// basis cannot carry drops the memory (the caller names it).
    #[test]
    fn the_profile_memories_move_with_a_split_and_a_consolidation() {
        let band = BandMemory {
            watch: Some(BandWatch {
                lo: p(10_000),
                hi: p(10_400),
                strength_milli: 5_000,
                id: Some("res1".to_owned()),
                tf: "M15".to_owned(),
                touched_end_ns: 9,
                unclear: false,
                judged: 1,
            }),
            last_judged_end_ns: Some(9),
            last: Some(BandJudged {
                verdict: "UNCLEAR".to_owned(),
                tf: "M15".to_owned(),
                basis: Some("VOLUME".to_owned()),
                why: None,
                bar_end_ns: 9,
                close: p(10_200),
                lo: p(10_000),
                hi: p(10_400),
                volume: 1_000,
                volume_mean: Some(900),
                cvd_delta: None,
            }),
            passed: vec![p(9_000)],
            breakout_floor: Some(p(9_800)),
            ..BandMemory::default()
        };
        let surge = SurgeMemory {
            at_ns: 5,
            close: p(12_000),
            prior_close: p(10_000),
            base: Some(p(10_000)),
            atr: p(400),
            part_taken: true,
            basis_lost: false,
        };
        let rebuy = RebuyWatch {
            exit_price: p(10_800),
            exit_day: 20_261_016,
            until_day: 20_261_023,
            support_lo: Some(p(9_600)),
            support_hi: Some(p(9_900)),
            support_source: Some("SUPPORT_BAND".to_owned()),
            floor: Some(p(9_500)),
            grade: "A".to_owned(),
            band_lo: p(11_000),
            band_hi: p(11_200),
            armed_at_ns: 7,
            actions: Vec::new(),
            basis_from_ns: None,
        };
        let split = |price: Price| Price::new(price.raw() / 2, price.scale()).ok();
        let merge = |price: Price| Price::new(price.raw() * 5, price.scale()).ok();
        let halved = band.rebased(&split).expect("halved");
        let watch = halved.watch.as_ref().expect("the watch");
        assert_eq!((watch.lo, watch.hi), (p(5_000), p(5_200)));
        assert_eq!(
            (halved.passed.clone(), halved.breakout_floor),
            (vec![p(4_500)], Some(p(4_900)))
        );
        assert_eq!(halved.last, None, "the old basis's last bar is dropped");
        assert_eq!(halved.last_judged_end_ns, Some(9));
        let five = band.rebased(&merge).expect("consolidated");
        assert_eq!(five.breakout_floor, Some(p(49_000)));
        let surge_half = surge.rebased(&split).expect("halved");
        assert_eq!(
            (
                surge_half.close,
                surge_half.prior_close,
                surge_half.base,
                surge_half.atr
            ),
            (p(6_000), p(5_000), Some(p(5_000)), p(200))
        );
        assert_eq!(surge.rebased(&merge).expect("five").atr, p(2_000));
        let rebuy_half = rebuy.rebased(&split).expect("halved");
        assert_eq!(
            (rebuy_half.exit_price, rebuy_half.floor, rebuy_half.band_hi),
            (p(5_400), Some(p(4_750)), p(5_600))
        );
        assert_eq!(rebuy.rebased(&merge).expect("five").exit_price, p(54_000));
        let refuse = |_: Price| None;
        assert_eq!(band.rebased(&refuse), None);
        assert_eq!(surge.rebased(&refuse), None);
        assert_eq!(rebuy.rebased(&refuse), None);
        // G2 safety audit 2 LOW ②: what a basis cannot carry keeps its once-a-lot marks.
        let kept = BandMemory {
            half_taken: true,
            reject_due: true,
            ..band.clone()
        }
        .latches_only();
        assert!(kept.half_taken && kept.reject_due, "{kept:?}");
        assert!(
            kept.watch.is_none() && kept.passed.is_empty() && kept.breakout_floor.is_none(),
            "{kept:?}"
        );
        assert_eq!(kept.last_judged_end_ns, Some(9));
    }
}
