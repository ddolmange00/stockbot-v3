//! A playbook lot's management profile (`plan/impl/FLOW-1018.md` §1-7 '구현 10-18 — 프로필',
//! 정민님 2026-10-18 '익절·관리 = 셋업 × 종목 등급별 두 프로필 + 강한 저항대 판단'; its numbers are
//! [`super::pm::PM_RULE`]'s — a change of one bumps that rule).
//!
//! 정민님: "단타·스윙만 — 장투 아님", "셋업마다·종목 등급마다 다르게, 단순 통일 아님", "끝까지 트레일만은
//! 무식", "스토리 약하고 차트로 뜬 애들은 금방 죽는다".
//!
//! # Stock grade (S · A · B · C — not the card's A–D)
//!
//! The stock's own grade is its story score `S` ([`super::story`]) in the lot's context, cut on
//! the card grade's ladder ([`StockGrade::of_score_ppm`]: S ≥ 0.75 · A ≥ 0.55 · B ≥ 0.35 · C under
//! [U]). A story not in force (coverage under half, no known item) grades nothing: the lot is
//! [`Graded::Ungraded`] with the cause, never a grade made up. **The rule for an ungraded stock:
//! the swing profile** — today's management side — an accumulation ladder is not refused and no
//! rebuy watch opens (the grade it needs is unknown). A missing producer neither cuts the Shadow's
//! ladder packages nor hands them the day-trade exits (FLOW-1018 §G-4/G-13: an unknown value
//! drops and docks nothing).
//!
//! # Setup family × grade → profile ([`profile_of`])
//!
//! | family ([`SetupFamily::of`], by the setup's identity) | S · A | B · C | ungraded |
//! |---|---|---|---|
//! | breakout and momentum (PB-BRK · PB-BRK-PB · PB-RET · PB-MOM · PB-EVT F1) | swing | day | swing |
//! | pullback and support reclaim (PB-PULL · PB-REV · PB-EVT F2/F3 — the Fibonacci, FVG, trendline and support-zone pairs: C2 · C3 · C4 · D1 · D2 · C6 · C7 · C8 · D4, whatever ladder the package lays) | swing (its ladder allowed) | **day, one entry without the ladder** ([`ladder_waived`]) | swing |
//! | accumulation — a pair whose definition is the split ([`ACCUMULATION_PAIRS`]: D3) | swing | **no entry** | swing |
//! | adverse-news absorption (F4) | day | day | day |
//!
//! (G2 strategy audit H1, lead 10-18: the family is the setup's identity, not whether the package
//! lays a ladder for it — KR and US alike.)
//!
//! **Promotion** ([`promotes`]): a day lot whose grade rises to S or A goes swing for the shares it
//! holds — one way, never back; an F4 lot is day whatever its grade, so it is never promoted.
//!
//! # The profiles (the host's `pm`/`pm.tp1`/`exit` rows)
//!
//! | | day | swing |
//! |---|---|---|
//! | break-even | fast: the trail lane's confirmed low over the average plus the round trip · a surge ([`day_surge`], 2 × D1 ATR over the prior close) | late: the support-confirmed raise only (no intraday or 1.5 R fallback) |
//! | at TP1 | the whole lot's stop to `TP1 − ⌈0.3·D⌉` (a line, every share) | the TP1 guard (half at `TP1 − ⌈0.3·D⌉`), the rest on structure |
//! | trail | the trail lane's confirmed swing low (M15; PB-MOM's M3) after TP1 or the surge | the D1 confirmed higher low less ⌈0.3 D1 ATR⌉ ([`SWING_TRAIL_CUSHION_ATR_PPM`]) after TP1 or a true break-even |
//! | climax | the surge: a third taken ([`DAY_SURGE_PART`]) and the M15 trail started | the D1 overheat tighten |
//! | pyramid | none | while the stop is at or over the average (the pyramid guard) |
//!
//! # A strong resistance band ([`judge_band`])
//!
//! Every `STRUCTURE.CONFLUENCE` resistance band over the lot's average whose strength is the zone
//! machine's "strong" — TP1's and TP2's included — is judged on completed bars of the profile's
//! timeframe (day M15 · swing H1, D1 where no H1 lane is held): one definition and one confirmation
//! (정민님 10-13 — no AND chain):
//!
//! | verdict | definition | confirmation (one source: [`BandConfirm`]) |
//! |---|---|---|
//! | breakout | the close over the band's high | CVD: the bar's buy-initiated volume over its sell-initiated · VOLUME: the bar's volume at or over the mean of the [`BAND_VOLUME_LOOKBACK`] bars before it |
//! | rejection | the close back under the band's low, or a long upper wick ([`long_upper_wick`]) closing under the high | CVD: sell-initiated over buy-initiated · VOLUME: the bar's volume under that mean |
//! | unclear | the band touched, neither of the above | — |
//!
//! CVD is read only where it is measured: the instrument's `trade_flow.v1` rows with their own
//! aggressor code (`CCLD_DVSN`), covering at least [`CVD_COVERAGE_PPM`] of the bar's volume
//! ([`cvd_delta`]); else the volume decides, and which one did is recorded. An unknown
//! confirmation decides no verdict (recorded with its cause).
//!
//! # Rebuy watch ([`REBUY_WATCH_SESSIONS`])
//!
//! A swing lot that took its whole profit on a strong band's rejection, graded S or A, leaves a
//! watch: for the [`REBUY_WATCH_SESSIONS`] sessions after its exit the instrument's entries are
//! the rebuy — only a support entry under the exit's price, on the same entry rules and risk
//! budget; the watch ends early when the support under the exit closes broken
//! ([`rebuy_support_broken`]) or the stock's grade falls under A.

use stock_data::bar::Bar;
use stock_domain::numeric::Price;

use super::Playbook;
use super::story::StoryCard;

/// The story score's cut points of the stock grade, ppm (the card grade's ladder, score.rs:
/// A ≥ .75 · B ≥ .55 · C ≥ .35) [U]: S, A, B — C under the last.
pub const STOCK_GRADE_CUTS_PPM: [u32; 3] = [750_000, 550_000, 350_000];

/// The day profile's surge, in D1 ATR14 ppm over the prior completed D1 close (2.0) [U].
pub const DAY_SURGE_ATR_PPM: u32 = 2_000_000;

/// The share the day profile's surge takes (`sell.part(THIRD, TAKE_PROFIT)` — "본절 + 일부") [U].
pub const DAY_SURGE_PART: &str = "THIRD";

/// The swing trail's cushion under the D1 confirmed higher low, D1 ATR14 ppm (0.3, STRATEGY §7-1
/// step 2's cushion) [U].
pub const SWING_TRAIL_CUSHION_ATR_PPM: u32 = 300_000;

/// A long upper wick: the wick over the body's top at least this share of the bar's range, ppm
/// (0.5) [U].
pub const BAND_WICK_PPM: u32 = 500_000;

/// The bars before the judged one whose mean volume the volume confirmation reads (20) [U].
pub const BAND_VOLUME_LOOKBACK: usize = 20;

/// The fewest bars before the judged one the volume mean is read from; fewer = the confirmation
/// unknown (`BAND_VOLUME_HISTORY_SHORT`).
pub const BAND_VOLUME_MIN_BARS: usize = 5;

/// CVD reads as measured when the bar's sided flow (buy- plus sell-initiated volume) covers at
/// least this share of its volume, ppm (0.5) [U].
pub const CVD_COVERAGE_PPM: u32 = 500_000;

/// The sessions after the exit's a rebuy watch lasts (정민님 10-18: 5거래일).
pub const REBUY_WATCH_SESSIONS: u32 = 5;

/// The records of a lot's profile, its strong-band judgment, its surge and the rebuy watch it
/// leaves (the host's `Cause::Profile`; the reason registry's owner `pm`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ProfileMark {
    /// The profile set (`PM_PROFILE_SET`): the family, the grade or why none, the source.
    Set,
    /// Day promoted to swing (`PM_PROFILE_PROMOTED`).
    Promoted,
    /// A strong band touched — its judgment opens (`PM_BAND_TOUCHED`).
    BandTouched,
    /// A strong band broken out of, confirmed (`PM_BAND_BREAKOUT`).
    BandBreakout,
    /// A strong band's rejection, confirmed (`PM_BAND_REJECT`).
    BandRejected,
    /// A strong band touched, neither confirmed (`PM_BAND_UNCLEAR`).
    BandUnclear,
    /// A touched band's bar with its confirmation unknown (`PM_BAND_UNJUDGED`).
    BandUnjudged,
    /// The day profile's surge (`PM_DAY_SURGE`).
    DaySurge,
    /// A rebuy watch left at the exit (`PM_REBUY_WATCH_SET`).
    RebuyWatchSet,
    /// A rejection's exit that leaves no rebuy watch, and why (`PM_REBUY_WATCH_NOT_SET`).
    RebuyWatchNotSet,
    /// A partial take-profit (the unclear half, the surge's third) of no share: taken, nothing
    /// sold (`PM_PART_QTY_ZERO`).
    PartQtyZero,
}

impl ProfileMark {
    /// Every record.
    pub const ALL: [ProfileMark; 11] = [
        ProfileMark::Set,
        ProfileMark::Promoted,
        ProfileMark::BandTouched,
        ProfileMark::BandBreakout,
        ProfileMark::BandRejected,
        ProfileMark::BandUnclear,
        ProfileMark::BandUnjudged,
        ProfileMark::DaySurge,
        ProfileMark::RebuyWatchSet,
        ProfileMark::RebuyWatchNotSet,
        ProfileMark::PartQtyZero,
    ];

    /// The reason registry's code (owner `pm`).
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            ProfileMark::Set => "PM_PROFILE_SET",
            ProfileMark::Promoted => "PM_PROFILE_PROMOTED",
            ProfileMark::BandTouched => "PM_BAND_TOUCHED",
            ProfileMark::BandBreakout => "PM_BAND_BREAKOUT",
            ProfileMark::BandRejected => "PM_BAND_REJECT",
            ProfileMark::BandUnclear => "PM_BAND_UNCLEAR",
            ProfileMark::BandUnjudged => "PM_BAND_UNJUDGED",
            ProfileMark::DaySurge => "PM_DAY_SURGE",
            ProfileMark::RebuyWatchSet => "PM_REBUY_WATCH_SET",
            ProfileMark::RebuyWatchNotSet => "PM_REBUY_WATCH_NOT_SET",
            ProfileMark::PartQtyZero => "PM_PART_QTY_ZERO",
        }
    }

    /// The record a code names.
    #[must_use]
    pub fn from_code(code: &str) -> Option<ProfileMark> {
        ProfileMark::ALL
            .into_iter()
            .find(|mark| mark.code() == code)
    }
}

/// A stock's own grade (module doc).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum StockGrade {
    /// S — the story strongest.
    S,
    /// A.
    A,
    /// B.
    B,
    /// C — the story weakest.
    C,
}

impl StockGrade {
    /// Every grade, strongest first.
    pub const ALL: [StockGrade; 4] = [StockGrade::S, StockGrade::A, StockGrade::B, StockGrade::C];

    /// The grade of a story score `ppm` ([`STOCK_GRADE_CUTS_PPM`]).
    #[must_use]
    pub const fn of_score_ppm(ppm: u32) -> StockGrade {
        if ppm >= STOCK_GRADE_CUTS_PPM[0] {
            StockGrade::S
        } else if ppm >= STOCK_GRADE_CUTS_PPM[1] {
            StockGrade::A
        } else if ppm >= STOCK_GRADE_CUTS_PPM[2] {
            StockGrade::B
        } else {
            StockGrade::C
        }
    }

    /// S or A — the swing side of the table, a rebuy's grade.
    #[must_use]
    pub const fn strong(self) -> bool {
        matches!(self, StockGrade::S | StockGrade::A)
    }

    /// Stable spelling (`S` … `C`).
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            StockGrade::S => "S",
            StockGrade::A => "A",
            StockGrade::B => "B",
            StockGrade::C => "C",
        }
    }

    /// The grade a spelling names.
    #[must_use]
    pub fn from_code(code: &str) -> Option<StockGrade> {
        StockGrade::ALL
            .into_iter()
            .find(|grade| grade.code() == code)
    }
}

/// A stock graded, or why not (module doc: never a grade made up).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Graded {
    /// Its grade, and the story score it was cut from (ppm).
    Grade {
        /// The grade.
        grade: StockGrade,
        /// The story score, ppm.
        story_ppm: u32,
    },
    /// No grade: the story is not in force — the cause (`STORY_COVERAGE_LOW`, or every item's
    /// one cause such as `STORY_NOT_SUPPLIED` · `STORY_RUN_STALE`, else `STORY_NO_KNOWN_ITEM`).
    Ungraded {
        /// The cause.
        cause: String,
    },
}

impl Graded {
    /// The grade, when graded.
    #[must_use]
    pub const fn grade(&self) -> Option<StockGrade> {
        match self {
            Graded::Grade { grade, .. } => Some(*grade),
            Graded::Ungraded { .. } => None,
        }
    }
}

/// The grade of a story `card` (module doc), `causes` its unknown items' causes — the readings'.
#[must_use]
pub fn grade_of(card: &StoryCard, causes: &[(&'static str, String)]) -> Graded {
    if card.in_force()
        && let Some(story_ppm) = card.score_ppm
    {
        return Graded::Grade {
            grade: StockGrade::of_score_ppm(story_ppm),
            story_ppm,
        };
    }
    if card.score_ppm.is_some() {
        return Graded::Ungraded {
            cause: "STORY_COVERAGE_LOW".to_owned(),
        };
    }
    // No known item: one cause shared by every unknown item names it (a run not supplied, stale).
    let mut named = causes.iter().map(|(_, cause)| cause.as_str());
    let cause = match named.next() {
        Some(first) if named.all(|other| other == first) => first.to_owned(),
        _ => "STORY_NO_KNOWN_ITEM".to_owned(),
    };
    Graded::Ungraded { cause }
}

/// The pairs whose definition is the split itself (the accumulation family, module doc): the
/// downtrend support ladder D3 — its three legs are the setup (STR-31 §0). A support-zone pair a
/// package lays a ladder on (C4, D2, the profile's C2 · C3 · D1) is a pullback.
pub const ACCUMULATION_PAIRS: [&str; 1] = ["D3_DOWNTREND_SUPPORT_LADDER"];

/// The setup family a lot is managed by (module doc table) — one judgement on the setup's
/// identity: its playbook and its pair.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SetupFamily {
    /// Breakout and momentum.
    Breakout,
    /// Pullback and support reclaim.
    Pullback,
    /// Accumulation: a pair whose definition is the split ([`ACCUMULATION_PAIRS`]).
    Accumulation,
    /// Adverse-news absorption (F4).
    AdverseAbsorb,
}

/// The F4 pair (the adverse-news absorption reclaim): day whatever its grade.
pub const ADVERSE_ABSORB_PAIR: &str = "F4_ADVERSE_ABSORB_RECLAIM";

/// PB-EVT's breakout pair (the episodic pivot's gap): breakout; PB-EVT's others are pullbacks.
pub const EVENT_BREAKOUT_PAIR: &str = "F1_EPISODIC_PIVOT";

impl SetupFamily {
    /// Every family.
    pub const ALL: [SetupFamily; 4] = [
        SetupFamily::Breakout,
        SetupFamily::Pullback,
        SetupFamily::Accumulation,
        SetupFamily::AdverseAbsorb,
    ];

    /// The family of a lot of `playbook` on `setup` (its pair, when it has one): F4 absorbs, a
    /// split-defined pair accumulates ([`ACCUMULATION_PAIRS`]), every other by its playbook — a
    /// ladder the package lays does not make a pair an accumulation; a starter splits an entry,
    /// it does not accumulate.
    #[must_use]
    pub fn of(playbook: Playbook, setup: Option<&str>) -> SetupFamily {
        if setup == Some(ADVERSE_ABSORB_PAIR) {
            return SetupFamily::AdverseAbsorb;
        }
        if setup.is_some_and(|setup| ACCUMULATION_PAIRS.contains(&setup)) {
            return SetupFamily::Accumulation;
        }
        match playbook {
            Playbook::Brk | Playbook::BrkPb | Playbook::Ret | Playbook::Mom => {
                SetupFamily::Breakout
            }
            Playbook::Evt if setup == Some(EVENT_BREAKOUT_PAIR) => SetupFamily::Breakout,
            Playbook::Evt | Playbook::Pull | Playbook::Rev => SetupFamily::Pullback,
        }
    }

    /// Stable spelling.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            SetupFamily::Breakout => "BREAKOUT",
            SetupFamily::Pullback => "PULLBACK",
            SetupFamily::Accumulation => "ACCUMULATION",
            SetupFamily::AdverseAbsorb => "ADVERSE_ABSORB",
        }
    }

    /// The family a spelling names.
    #[must_use]
    pub fn from_code(code: &str) -> Option<SetupFamily> {
        SetupFamily::ALL
            .into_iter()
            .find(|family| family.code() == code)
    }
}

/// A lot's management profile (module doc).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TradeProfile {
    /// 단타.
    Day,
    /// 스윙.
    Swing,
}

impl TradeProfile {
    /// Stable spelling.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            TradeProfile::Day => "DAY",
            TradeProfile::Swing => "SWING",
        }
    }

    /// The profile a spelling names.
    #[must_use]
    pub fn from_code(code: &str) -> Option<TradeProfile> {
        [TradeProfile::Day, TradeProfile::Swing]
            .into_iter()
            .find(|profile| profile.code() == code)
    }
}

/// The profile of `family` at `grade` (module doc table; `None` grade = ungraded); `None` = no
/// entry (an accumulation ladder of a B or C stock).
#[must_use]
pub const fn profile_of(family: SetupFamily, grade: Option<StockGrade>) -> Option<TradeProfile> {
    match (family, grade) {
        (SetupFamily::AdverseAbsorb, _) => Some(TradeProfile::Day),
        (_, None) => Some(TradeProfile::Swing),
        (_, Some(StockGrade::S | StockGrade::A)) => Some(TradeProfile::Swing),
        (SetupFamily::Accumulation, Some(_)) => None,
        (SetupFamily::Breakout | SetupFamily::Pullback, Some(_)) => Some(TradeProfile::Day),
    }
}

/// Whether an entry of `family` at `grade` enters once without the ladder its package lays
/// (module doc table, G2 strategy audit H1): a B or C stock is a day trade — one entry at `E`
/// on its single-entry risk, never the split; an accumulation pair is not entered at all
/// ([`profile_of`] `None`), F4 has no ladder, an ungraded or S/A stock keeps its ladder.
#[must_use]
pub const fn ladder_waived(family: SetupFamily, grade: Option<StockGrade>) -> bool {
    matches!(family, SetupFamily::Breakout | SetupFamily::Pullback)
        && matches!(grade, Some(StockGrade::B | StockGrade::C))
}

/// The profile an open lot of `family` takes at `grade` when it is first judged (the lot exists:
/// an accumulation ladder whose grade fell between its plan and its fill is day, never "no entry").
#[must_use]
pub const fn lot_profile_of(family: SetupFamily, grade: Option<StockGrade>) -> TradeProfile {
    match profile_of(family, grade) {
        Some(profile) => profile,
        None => TradeProfile::Day,
    }
}

/// Whether a lot on `profile` of `family` is promoted at `grade` (module doc): day to swing at S
/// or A, never an F4 lot, never back.
#[must_use]
pub const fn promotes(
    profile: TradeProfile,
    family: SetupFamily,
    grade: Option<StockGrade>,
) -> bool {
    matches!(profile, TradeProfile::Day)
        && !matches!(family, SetupFamily::AdverseAbsorb)
        && matches!(grade, Some(StockGrade::S | StockGrade::A))
}

/// The day profile's surge (module doc): the completed bar's `close` at least
/// [`DAY_SURGE_ATR_PPM`] of the D1 ATR14 `atr` over `base` — the higher of the prior completed
/// D1 close and the lot's average (G2 strategy audit H2 10-18: the move after the fill only, so a
/// lot bought high on a gap day does not count the gap it paid for); `false` off one scale or
/// without a positive ATR. Whether the bar began after the fill is the caller's.
#[must_use]
pub fn day_surge(close: Price, base: Price, atr: Price) -> bool {
    if close.scale() != base.scale() || atr.scale() != close.scale() || atr.raw() <= 0 {
        return false;
    }
    (i128::from(close.raw()) - i128::from(base.raw())) * 1_000_000
        >= i128::from(atr.raw()) * i128::from(DAY_SURGE_ATR_PPM)
}

/// The day surge's base ([`day_surge`]): the higher of the prior completed D1 close and the
/// lot's average, when both are on one scale; else the prior close.
#[must_use]
pub fn surge_base(prior_close: Price, average: Price) -> Price {
    if average.scale() == prior_close.scale() && average.raw() > prior_close.raw() {
        average
    } else {
        prior_close
    }
}

/// The swing trail's level: the D1 confirmed higher low `low` less ⌈0.3 D1 ATR14 `atr`⌉
/// ([`SWING_TRAIL_CUSHION_ATR_PPM`]); `None` off one scale, at or under zero.
#[must_use]
pub fn swing_trail_level(low: Price, atr: Price) -> Option<Price> {
    if low.scale() != atr.scale() || atr.raw() <= 0 {
        return None;
    }
    let cushion =
        (i128::from(atr.raw()) * i128::from(SWING_TRAIL_CUSHION_ATR_PPM) + 999_999) / 1_000_000;
    let level = i64::try_from(i128::from(low.raw()) - cushion).ok()?;
    (level > 0)
        .then(|| Price::new(level, low.scale()).ok())
        .flatten()
}

/// A band's edges on the lot's price scale.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BandEdges {
    /// Its low.
    pub lo: Price,
    /// Its high.
    pub hi: Price,
}

/// The one confirmation a band's verdict reads (module doc), or why there is none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BandConfirm {
    /// The bar's measured CVD: buy-initiated less sell-initiated volume.
    Cvd {
        /// The delta.
        delta: i64,
    },
    /// The bar's volume against the mean of the bars before it.
    Volume {
        /// The bar's volume.
        volume: i64,
        /// The mean before it.
        mean: i64,
    },
    /// Neither can be read: the cause (`BAND_VOLUME_HISTORY_SHORT` …).
    Unknown(String),
}

impl BandConfirm {
    /// The source's spelling on the record (`CVD`, `VOLUME`), `None` when unknown.
    #[must_use]
    pub const fn basis(&self) -> Option<&'static str> {
        match self {
            BandConfirm::Cvd { .. } => Some("CVD"),
            BandConfirm::Volume { .. } => Some("VOLUME"),
            BandConfirm::Unknown(_) => None,
        }
    }
}

/// A band's verdict on one completed bar ([`judge_band`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BandVerdict {
    /// Settled over the band, confirmed.
    Breakout,
    /// Turned back under it, confirmed.
    Rejection,
    /// Touched, neither confirmed.
    Unclear,
    /// The bar did not reach the band.
    Away,
}

impl BandVerdict {
    /// Stable spelling.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            BandVerdict::Breakout => "BREAKOUT",
            BandVerdict::Rejection => "REJECTION",
            BandVerdict::Unclear => "UNCLEAR",
            BandVerdict::Away => "AWAY",
        }
    }
}

/// A long upper wick (module doc): the wick over the body's top at least [`BAND_WICK_PPM`] of a
/// positive range.
#[must_use]
pub fn long_upper_wick(bar: &Bar) -> bool {
    let range = i128::from(bar.high().raw()) - i128::from(bar.low().raw());
    if range <= 0 {
        return false;
    }
    let top = bar.open().raw().max(bar.close().raw());
    let wick = i128::from(bar.high().raw()) - i128::from(top);
    wick * 1_000_000 >= range * i128::from(BAND_WICK_PPM)
}

/// The verdict on `band` of the completed `bar` under `confirm` (module doc); `None` when the bar
/// reached the band but its confirmation is unknown — no verdict made up. Prices off the bar's
/// scale reach nothing ([`BandVerdict::Away`]).
#[must_use]
pub fn judge_band(bar: &Bar, band: BandEdges, confirm: &BandConfirm) -> Option<BandVerdict> {
    let scale = bar.price_scale();
    if band.lo.scale() != scale || band.hi.scale() != scale || bar.high().raw() < band.lo.raw() {
        return Some(BandVerdict::Away);
    }
    let close = bar.close().raw();
    let up = close > band.hi.raw();
    let down = !up && (close < band.lo.raw() || long_upper_wick(bar));
    if !up && !down {
        return Some(BandVerdict::Unclear);
    }
    let (confirmed_up, confirmed_down) = match confirm {
        BandConfirm::Cvd { delta } => (*delta > 0, *delta < 0),
        BandConfirm::Volume { volume, mean } => (volume >= mean, volume < mean),
        BandConfirm::Unknown(_) => return None,
    };
    Some(match (up, confirmed_up, confirmed_down) {
        (true, true, _) => BandVerdict::Breakout,
        (false, _, true) => BandVerdict::Rejection,
        _ => BandVerdict::Unclear,
    })
}

/// The bar's measured CVD (module doc): `buy − sell` when the sided flow covers at least
/// [`CVD_COVERAGE_PPM`] of the bar's `volume`, else why not (`CVD_BAR_VOLUME_ZERO`,
/// `CVD_COVERAGE_LOW`).
///
/// # Errors
///
/// The cause, as above.
pub fn cvd_delta(buy: i64, sell: i64, volume: i64) -> Result<i64, &'static str> {
    if volume <= 0 {
        return Err("CVD_BAR_VOLUME_ZERO");
    }
    let sided = i128::from(buy.max(0)) + i128::from(sell.max(0));
    if sided * 1_000_000 < i128::from(volume) * i128::from(CVD_COVERAGE_PPM) {
        return Err("CVD_COVERAGE_LOW");
    }
    Ok(buy.saturating_sub(sell))
}

/// The volume confirmation of a bar of `volume` after `prior` (oldest first; the last
/// [`BAND_VOLUME_LOOKBACK`] of them read): its mean, floored; unknown under
/// [`BAND_VOLUME_MIN_BARS`] bars (`BAND_VOLUME_HISTORY_SHORT`).
#[must_use]
pub fn volume_confirm(volume: i64, prior: &[i64]) -> BandConfirm {
    let start = prior.len().saturating_sub(BAND_VOLUME_LOOKBACK);
    let window = &prior[start..];
    if window.len() < BAND_VOLUME_MIN_BARS {
        return BandConfirm::Unknown("BAND_VOLUME_HISTORY_SHORT".to_owned());
    }
    let sum: i128 = window.iter().map(|v| i128::from((*v).max(0))).sum();
    let n = i128::try_from(window.len()).unwrap_or(i128::MAX);
    let mean = i64::try_from(sum / n).unwrap_or(i64::MAX);
    BandConfirm::Volume { volume, mean }
}

/// Whether a rebuy watch's support broke (module doc): a completed D1 close under `floor` (the
/// support's low less the package's `X` buffer) among the closes since the exit.
#[must_use]
pub fn rebuy_support_broken(closes_since: &[Price], floor: Price) -> bool {
    closes_since
        .iter()
        .any(|close| close.scale() == floor.scale() && close.raw() < floor.raw())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::playbook::story::{StoryContext, story};

    fn p(raw: i64) -> Price {
        Price::new(raw, 0).expect("price")
    }

    fn bar(open: i64, high: i64, low: i64, close: i64, volume: i64) -> Bar {
        Bar::new(0, p(open), p(high), p(low), p(close), volume).expect("bar")
    }

    #[test]
    fn the_grade_is_the_card_grade_ladder() {
        assert_eq!(StockGrade::of_score_ppm(750_000), StockGrade::S);
        assert_eq!(StockGrade::of_score_ppm(749_999), StockGrade::A);
        assert_eq!(StockGrade::of_score_ppm(550_000), StockGrade::A);
        assert_eq!(StockGrade::of_score_ppm(350_000), StockGrade::B);
        assert_eq!(StockGrade::of_score_ppm(349_999), StockGrade::C);
        for grade in StockGrade::ALL {
            assert_eq!(StockGrade::from_code(grade.code()), Some(grade));
        }
    }

    /// A story not in force grades nothing — the cause, never a made-up grade.
    #[test]
    fn a_story_out_of_force_is_ungraded_with_its_cause() {
        let none = story(StoryContext::Breakout, &[], &[]);
        let causes = [
            ("earn_growth", "STORY_NOT_SUPPLIED".to_owned()),
            ("theme_lead", "STORY_NOT_SUPPLIED".to_owned()),
        ];
        assert_eq!(
            grade_of(&none, &causes),
            Graded::Ungraded {
                cause: "STORY_NOT_SUPPLIED".to_owned()
            }
        );
        let mixed = [
            ("earn_growth", "ROW_ABSENT".to_owned()),
            ("theme_lead", "NOT_IN_THEME_UNREAD".to_owned()),
        ];
        assert_eq!(
            grade_of(&none, &mixed),
            Graded::Ungraded {
                cause: "STORY_NO_KNOWN_ITEM".to_owned()
            }
        );
        // One item known, coverage under half: scored, not in force.
        let thin = story(StoryContext::Breakout, &[("earn_growth", Some(50.0))], &[]);
        assert!(thin.score_ppm.is_some() && !thin.in_force());
        assert_eq!(
            grade_of(&thin, &[]),
            Graded::Ungraded {
                cause: "STORY_COVERAGE_LOW".to_owned()
            }
        );
    }

    #[test]
    fn a_story_in_force_is_graded_on_its_score() {
        let full = story(
            StoryContext::Breakout,
            &[
                ("earn_growth", Some(50.0)),
                ("earn_surprise", Some(20.0)),
                ("catalyst_filing", Some(30.0)),
                ("news_tone", Some(2.0)),
                ("theme_lead", Some(0.1)),
                ("smart_money_ud_ratio", Some(1.5)),
                ("smart_money_net_buy", Some(20.0)),
            ],
            &[],
        );
        assert!(full.in_force());
        assert_eq!(grade_of(&full, &[]).grade(), Some(StockGrade::S));
    }

    #[test]
    fn the_family_is_one_judgement() {
        use SetupFamily as F;
        assert_eq!(
            F::of(Playbook::Rev, Some(ADVERSE_ABSORB_PAIR)),
            F::AdverseAbsorb
        );
        // G2 H1: the identity, not the package's ladder — a profile-laddered C3 and the equal
        // ladders' C4 / D2 are pullbacks; only D3, whose definition is the split, accumulates.
        for pair in [
            "C3_SMA50_FIRST_TOUCH",
            "C4_SUPPORT_ZONE",
            "D2_CONFLUENCE_ZONE",
            "C7_FIB_618_RETRACE",
            "C8_FVG_FILL",
            "D4_TRENDLINE_SUPPORT",
        ] {
            assert_eq!(F::of(Playbook::Pull, Some(pair)), F::Pullback, "{pair}");
        }
        assert_eq!(
            F::of(Playbook::Rev, Some("D3_DOWNTREND_SUPPORT_LADDER")),
            F::Accumulation
        );
        assert_eq!(F::of(Playbook::Brk, Some("A2_BOX_BREAKOUT")), F::Breakout);
        assert_eq!(F::of(Playbook::Mom, None), F::Breakout);
        assert_eq!(F::of(Playbook::Ret, Some("B1_PIVOT_RETEST")), F::Breakout);
        assert_eq!(F::of(Playbook::Evt, Some(EVENT_BREAKOUT_PAIR)), F::Breakout);
        assert_eq!(
            F::of(Playbook::Evt, Some("F2_POST_GAP_PULLBACK")),
            F::Pullback
        );
        assert_eq!(F::of(Playbook::Pull, Some("C1_HOLY_GRAIL")), F::Pullback);
        assert_eq!(F::of(Playbook::Rev, Some("E1_SPRING")), F::Pullback);
        // B·C pullbacks and breakouts enter once without the ladder; S·A and ungraded keep it.
        use StockGrade as G;
        assert!(ladder_waived(F::Pullback, Some(G::B)));
        assert!(ladder_waived(F::Pullback, Some(G::C)));
        assert!(ladder_waived(F::Breakout, Some(G::C)));
        assert!(!ladder_waived(F::Pullback, Some(G::A)));
        assert!(!ladder_waived(F::Pullback, None));
        assert!(
            !ladder_waived(F::Accumulation, Some(G::B)),
            "not entered at all"
        );
        for family in F::ALL {
            assert_eq!(F::from_code(family.code()), Some(family));
        }
    }

    /// 정민님 10-18 table: S·A swing, B·C day, a weak stock's ladder no entry, F4 day always;
    /// ungraded = swing (module doc rule).
    #[test]
    fn the_profile_table() {
        use SetupFamily as F;
        use StockGrade as G;
        use TradeProfile as P;
        for family in [F::Breakout, F::Pullback, F::Accumulation] {
            assert_eq!(profile_of(family, Some(G::S)), Some(P::Swing));
            assert_eq!(profile_of(family, Some(G::A)), Some(P::Swing));
            assert_eq!(
                profile_of(family, None),
                Some(P::Swing),
                "{family:?} ungraded"
            );
        }
        for family in [F::Breakout, F::Pullback] {
            assert_eq!(profile_of(family, Some(G::B)), Some(P::Day));
            assert_eq!(profile_of(family, Some(G::C)), Some(P::Day));
        }
        assert_eq!(profile_of(F::Accumulation, Some(G::B)), None);
        assert_eq!(profile_of(F::Accumulation, Some(G::C)), None);
        assert_eq!(lot_profile_of(F::Accumulation, Some(G::C)), P::Day);
        for grade in [Some(G::S), Some(G::C), None] {
            assert_eq!(profile_of(F::AdverseAbsorb, grade), Some(P::Day));
        }
    }

    #[test]
    fn promotion_is_one_way_and_never_an_f4_lot() {
        use SetupFamily as F;
        use StockGrade as G;
        use TradeProfile as P;
        assert!(promotes(P::Day, F::Breakout, Some(G::A)));
        assert!(promotes(P::Day, F::Accumulation, Some(G::S)));
        assert!(!promotes(P::Day, F::Breakout, Some(G::B)));
        assert!(!promotes(P::Day, F::Breakout, None));
        assert!(!promotes(P::Day, F::AdverseAbsorb, Some(G::S)));
        assert!(!promotes(P::Swing, F::Breakout, Some(G::C)), "never back");
    }

    #[test]
    fn the_surge_is_two_atr_over_the_prior_close() {
        assert!(day_surge(p(12_000), p(10_000), p(1_000)));
        assert!(!day_surge(p(11_999), p(10_000), p(1_000)));
        assert!(!day_surge(p(12_000), p(10_000), p(0)));
        // G2 H2: measured from the higher of the prior close and the average — a lot bought at
        // 11 000 on a gap from 10 000 needs 13 000 to have surged after its fill.
        let base = surge_base(p(10_000), p(11_000));
        assert_eq!(base, p(11_000));
        assert!(!day_surge(p(12_000), base, p(1_000)));
        assert!(day_surge(p(13_000), base, p(1_000)));
        assert_eq!(surge_base(p(10_000), p(9_000)), p(10_000));
    }

    #[test]
    fn the_swing_trail_is_the_higher_low_less_a_rounded_up_cushion() {
        // ⌈0.3 × 333⌉ = 100.
        assert_eq!(swing_trail_level(p(10_000), p(333)), Some(p(9_900)));
        assert_eq!(swing_trail_level(p(100), p(1_000)), None);
    }

    /// One definition and one confirmation (module doc table).
    #[test]
    fn a_band_is_judged_by_its_close_and_one_confirmation() {
        let band = BandEdges {
            lo: p(10_000),
            hi: p(10_200),
        };
        let up = BandConfirm::Cvd { delta: 500 };
        let down = BandConfirm::Cvd { delta: -500 };
        // Settled over the high: breakout on buying, unclear on selling.
        let over = bar(10_100, 10_400, 10_050, 10_350, 1_000);
        assert_eq!(judge_band(&over, band, &up), Some(BandVerdict::Breakout));
        assert_eq!(judge_band(&over, band, &down), Some(BandVerdict::Unclear));
        // Back under the low: rejection on selling, unclear on buying.
        let back = bar(10_100, 10_150, 9_900, 9_950, 1_000);
        assert_eq!(judge_band(&back, band, &down), Some(BandVerdict::Rejection));
        assert_eq!(judge_band(&back, band, &up), Some(BandVerdict::Unclear));
        // A long upper wick closing inside the band.
        let wick = bar(10_000, 10_400, 9_990, 10_050, 1_000);
        assert!(long_upper_wick(&wick));
        let thin = BandConfirm::Volume {
            volume: 800,
            mean: 1_000,
        };
        assert_eq!(judge_band(&wick, band, &thin), Some(BandVerdict::Rejection));
        // Inside the band, no shape: unclear; under it: away.
        let inside = bar(10_050, 10_150, 10_000, 10_100, 1_000);
        assert_eq!(judge_band(&inside, band, &up), Some(BandVerdict::Unclear));
        let away = bar(9_500, 9_900, 9_400, 9_800, 1_000);
        assert_eq!(judge_band(&away, band, &up), Some(BandVerdict::Away));
        // An unknown confirmation decides no verdict.
        let unknown = BandConfirm::Unknown("BAND_VOLUME_HISTORY_SHORT".to_owned());
        assert_eq!(judge_band(&over, band, &unknown), None);
        assert_eq!(
            judge_band(&inside, band, &unknown),
            Some(BandVerdict::Unclear)
        );
    }

    #[test]
    fn cvd_reads_only_where_the_flow_covers_the_bar() {
        assert_eq!(cvd_delta(400, 200, 1_000), Ok(200));
        assert_eq!(cvd_delta(300, 100, 1_000), Err("CVD_COVERAGE_LOW"));
        assert_eq!(cvd_delta(0, 0, 0), Err("CVD_BAR_VOLUME_ZERO"));
    }

    #[test]
    fn the_volume_mean_reads_the_last_twenty_bars() {
        let prior: Vec<i64> = (1..=25).map(|i| i * 100).collect();
        // The last 20: 600 … 2,500, mean 1,550.
        assert_eq!(
            volume_confirm(1_600, &prior),
            BandConfirm::Volume {
                volume: 1_600,
                mean: 1_550
            }
        );
        assert_eq!(
            volume_confirm(1_600, &[100, 200, 300, 400]),
            BandConfirm::Unknown("BAND_VOLUME_HISTORY_SHORT".to_owned())
        );
    }

    #[test]
    fn a_rebuy_watch_ends_on_a_close_under_its_support() {
        assert!(rebuy_support_broken(&[p(10_100), p(9_899)], p(9_900)));
        assert!(!rebuy_support_broken(&[p(10_100), p(9_900)], p(9_900)));
    }
}
