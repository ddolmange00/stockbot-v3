//! A playbook lot's management profile (`plan/impl/FLOW-1018.md` §1-7 '구현 10-18 — 프로필',
//! 정민님 2026-10-18 '익절·관리 = 셋업 × 종목 등급별 두 프로필 + 강한 저항대 판단'; its numbers are
//! [`super::pm::PM_RULE`]'s — a change of one bumps that rule).
//!
//! 정민님: "단타·스윙만 — 장투 아님", "셋업마다·종목 등급마다 다르게, 단순 통일 아님", "끝까지 트레일만은
//! 무식", "스토리 약하고 차트로 뜬 애들은 금방 죽는다".
//!
//! # Stock grade (S · A · B · C — not the card's A–D)
//!
//! The stock's own grade is its story score `S` on the grade's own table ([`super::story::grade_story`],
//! the same for every setup — G2 strategy audit M5), cut on the card grade's ladder ([`StockGrade::of_score_ppm`]: S ≥ 0.75 · A ≥ 0.55 · B ≥ 0.35 · C under
//! [U]). **The grade is cut from the items that are known** (정민님 2026-10-28 "기업정보 없으면 그걸
//! 빼고 산출해 … 그거 하나 없다고 등급 계산 안 되는 게 말이 되냐"; rule [`STOCK_GRADE_RULE`]): the
//! card's score is `Σ w·f / Σ w` over its known items (the weights of the missing ones leave the
//! denominator), and the grade carries which items it used, which it missed and why, and the
//! known weight's share ([`GradeBasis`] — the desk's "B (4/6 항목)", the data side's list of what
//! to fetch). Only a card with **no** known item grades nothing: [`Graded::Ungraded`] with the
//! cause, never a grade made up (the coverage-under-half refusal, `STORY_COVERAGE_LOW`, is gone).
//! **The rule for an ungraded stock:
//! the swing profile** — today's management side — an accumulation ladder is not refused and no
//! rebuy watch opens (the grade it needs is unknown). A lot set ungraded is "undecided" (미정):
//! managed by the swing rules until its first grade decides its profile once by the table below
//! (G2 strategy audit M7 — a lot whose TP1 machine already acted on the swing rules stays swing);
//! after that only the promotion moves it. A missing producer neither cuts the Shadow's
//! ladder packages nor hands them the day-trade exits (FLOW-1018 §G-4/G-13: an unknown value
//! drops and docks nothing).
//!
//! # Setup family × grade → profile ([`profile_of`])
//!
//! | family ([`SetupFamily::of`], by the setup's identity) | S · A | B · C | ungraded |
//! |---|---|---|---|
//! | breakout and momentum (PB-BRK · PB-BRK-PB · PB-RET · PB-MOM · PB-EVT F1) | swing | day (one entry without the ladder, [`ladder_waived`]; a package on `SWING_INVALIDATION_LADDER_V2`: B lays it, C not) | swing |
//! | pullback and support reclaim (PB-PULL · PB-REV · PB-EVT F2/F3 — the Fibonacci, FVG, trendline and support-zone pairs: C2 · C3 · C4 · D1 · D2 · C6 · C7 · C8 · D4, whatever ladder the package lays) | swing (its ladder allowed) | day, **one entry without the ladder** ([`ladder_waived`]; on `SWING_INVALIDATION_LADDER_V2`: B lays it, C not) | swing |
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
//! | trail | the trail lane's confirmed swing low (M15; PB-MOM's M3) after TP1 or the surge | the higher of the D1 confirmed higher low less ⌈0.5 D1 ATR⌉ and the highest D1 close since the fill less ⌈2 D1 ATR⌉ ([`swing_trail_level`]) after the TP1 partial (G2 strategy audit L1: a true break-even alone does not start it) |
//! | at TP1 (2026-10-29, PM-1) | half sold (exit `x14d`), the rest's stop to the average plus the round trip | a third sold (exit `x14s`), the rest's stop to the average plus the round trip |
//! | climax | the surge: a third taken ([`DAY_SURGE_PART`]) and the M15 trail started · the intraday climax ([`day_climax`], G2 strategy audit L2): a completed M15 bar of range ≥ 2 M15 ATR on ≥ 3 × its time's volume closing over the average — the stop to its low, raise-only [U] | the D1 overheat tighten |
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
//! | breakout | the close over the band's high | CVD: the bar's buy-initiated volume over its sell-initiated · TOD_RVOL: the bar's volume at or over its time-of-day expected volume · VOLUME: at or over the mean of the [`BAND_VOLUME_LOOKBACK`] bars before it |
//! | rejection | the close back under the band's low, or a long upper wick ([`long_upper_wick`]) closing under the high | CVD: sell-initiated over buy-initiated · TOD_RVOL / VOLUME: the bar's volume under that expected volume / mean |
//! | unclear | **no breakout and no rejection confirmed within the judgement window** ([`band_window_bars`]: the day M15 and the swing H1 lane 3 completed bars from the touch, the swing D1 lane 1 [U]) — never the first touch's alone (G2 strategy audit M3) | — |
//!
//! Inside the window a bar wholly under the band is a close back under its low — a rejection to
//! confirm, not "away" ([`judge_band`] `in_window`). A band whose low lies inside TP1's minimum
//! distance over the entry line (`E + 1.0·D`, [`band_inside_tp1_reach`]) is not judged.
//!
//! CVD is read only where it is measured: the instrument's `trade_flow.v1` rows with their own
//! aggressor code (`CCLD_DVSN`) — every row of the bar's minutes (G2 safety audit 2 LOW 9: a mix
//! with the US cumulative-step approximation is approximate) — covering at least
//! [`CVD_COVERAGE_PPM`] of the bar's volume ([`cvd_delta`]); else the volume decides: on an
//! intraday lane its time-of-day relative volume ([`tod_volume_confirm`], G2 strategy audit M4 —
//! the open's heavy bars and the midday's light ones are not one mean), where the host hands no
//! time-of-day baseline the bar mean, the cause recorded; on D1 the bar mean. Which one decided is
//! recorded. An unknown confirmation decides no verdict (recorded with its cause) and does not
//! count toward the window.
//!
//! # Rebuy watch ([`REBUY_WATCH_SESSIONS`])
//!
//! A swing lot that took its whole profit on a strong band's rejection, graded S or A, leaves a
//! watch: for the [`REBUY_WATCH_SESSIONS`] sessions after its exit the instrument's entries are
//! the rebuy — only a support entry under the exit's price, on the same entry rules and risk
//! budget; the watch ends early when the support under the exit closes broken
//! ([`rebuy_support_broken`]) or the stock's grade falls under A.

use stock_data::bar::Bar;
use stock_domain::market::MarketId;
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

/// The day profile's intraday climax (G2 strategy audit L2, lead 10-18): a completed M15 bar whose
/// range is at least this share of the M15 ATR14 before it, ppm (2.0) [U] …
pub const DAY_CLIMAX_RANGE_ATR_PPM: u32 = 2_000_000;

/// … on at least this multiple of its time-of-day expected volume, ppm (3.0) [U].
pub const DAY_CLIMAX_VOLUME_PPM: u32 = 3_000_000;

/// The day profile's intraday climax ([`DAY_CLIMAX_RANGE_ATR_PPM`], [`DAY_CLIMAX_VOLUME_PPM`]):
/// the completed M15 `bar`'s range at least 2 × the M15 ATR14 `atr` before it, its volume at
/// least 3 × `expected` (its time-of-day expected volume — the caller's, else the bar mean with
/// its cause), its close over the lot's `average` — the stop then goes to the bar's low (pm
/// `b10d`, raise-only, never at or over the price). `false` off one scale or without a positive
/// ATR or expected volume.
#[must_use]
pub fn day_climax(bar: &Bar, atr: Price, expected: i64, average: Price) -> bool {
    let scale = bar.price_scale();
    if atr.scale() != scale || average.scale() != scale || atr.raw() <= 0 || expected <= 0 {
        return false;
    }
    let range = i128::from(bar.high().raw()) - i128::from(bar.low().raw());
    range * 1_000_000 >= i128::from(atr.raw()) * i128::from(DAY_CLIMAX_RANGE_ATR_PPM)
        && i128::from(bar.volume()) * 1_000_000
            >= i128::from(expected) * i128::from(DAY_CLIMAX_VOLUME_PPM)
        && bar.close().raw() > average.raw()
}

/// The swing trail's cushion under the D1 confirmed higher low, D1 ATR14 ppm — 0.5 since
/// 2026-10-29 (the position-management audit's #9, the coordinator: "higher low − 0.5 ATR with the
/// 1-ATR room floor"; it was 0.3, STRATEGY §7-1 step 2's) [U].
pub const SWING_TRAIL_CUSHION_ATR_PPM: u32 = 500_000;

/// 2026-10-29 (the position-management audit's #9): the swing trail's chandelier — the highest
/// completed D1 close since the fill less this many D1 ATR14, ppm (2.0) [U]. The audit's replay:
/// a 2-ATR chandelier kept ≥ +1 ATR on 60 % (KR) / 65 % (US) of the trades that reached +2 ATR,
/// against 30 % / 45 % before; 3 ATR kept fewer.
pub const SWING_CHANDELIER_ATR_PPM: u32 = 2_000_000;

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

/// The completed bars of an intraday lane (the day M15, the swing H1) a strong band's judgement
/// window holds from the touch (G2 strategy audit M3, lead 10-18) [U].
pub const BAND_WINDOW_INTRADAY_BARS: u32 = 3;

/// The completed bars of the swing D1 lane a strong band's judgement window holds (the touch's
/// own) [U].
pub const BAND_WINDOW_D1_BARS: u32 = 1;

/// The ticks within which a band's low is the low of a band broken out of, when the fact names no
/// id to match (G2 strategy audit L10: the fact's next computation may move a low) [U].
pub const BAND_PASSED_TICKS: u32 = 2;

/// The judgement window of a lane ([`BAND_WINDOW_INTRADAY_BARS`], [`BAND_WINDOW_D1_BARS`]).
#[must_use]
pub const fn band_window_bars(daily: bool) -> u32 {
    if daily {
        BAND_WINDOW_D1_BARS
    } else {
        BAND_WINDOW_INTRADAY_BARS
    }
}

/// Whether a strong band's `lo` lies inside TP1's minimum distance over the entry line `entry` —
/// under `entry + ⌈1.0·D⌉` (`super::tp1::STRONG_WINDOW_PPM`'s near edge, one definition; G2
/// strategy audit M3): such a band is not judged — the price has to clear it anyway, and a verdict
/// that near reads noise. `false` off one scale or without a positive `atr` (`D`, the D1 ATR
/// frozen at entry).
#[must_use]
pub fn band_inside_tp1_reach(lo: Price, entry: Price, atr: Price) -> bool {
    if lo.scale() != entry.scale() || atr.scale() != entry.scale() || atr.raw() <= 0 {
        return false;
    }
    let reach =
        (i128::from(atr.raw()) * i128::from(super::tp1::STRONG_WINDOW_PPM.0) + 999_999) / 1_000_000;
    i128::from(lo.raw()) < i128::from(entry.raw()) + reach
}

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
    /// A swing lot's unclear half counted taken because the TP1 guard's own sale (its stop) sold
    /// the guard's shares — the half — first: the rest is not halved again (G2 safety audit 2
    /// LOW 3, `PM_BAND_HALF_BY_GUARD`).
    HalfByGuard,
    /// A day lot's intraday climax latched — the stop to its low (G2 strategy audit L2,
    /// `PM_DAY_CLIMAX`; the raise itself is `PM_DAY_CLIMAX_TIGHTEN`).
    DayClimax,
    /// A lot set ungraded ("미정", managed swing) decided at its first grade — once; promotion only
    /// after it (G2 strategy audit M7, `PM_PROFILE_DECIDED`).
    Decided,
    /// A closed lot's rebuy watch carried across a capital action — its prices on the new basis
    /// (G2 safety audit 2 MED residual, `PM_REBUY_WATCH_REBASED`).
    RebuyWatchRebased,
    /// A rebuy watch ended before its last session because a capital action could not be carried
    /// into it (`PM_REBUY_WATCH_ENDED`).
    RebuyWatchEnded,
    /// A person cancelled a system take-profit sale: those sales wait until the next session
    /// (lead decision 10-18, `PM_PERSON_CANCELLED_TAKE_PROFIT`).
    PersonCancelledTakeProfit,
}

impl ProfileMark {
    /// Every record.
    pub const ALL: [ProfileMark; 17] = [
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
        ProfileMark::HalfByGuard,
        ProfileMark::DayClimax,
        ProfileMark::Decided,
        ProfileMark::RebuyWatchRebased,
        ProfileMark::RebuyWatchEnded,
        ProfileMark::PersonCancelledTakeProfit,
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
            ProfileMark::HalfByGuard => "PM_BAND_HALF_BY_GUARD",
            ProfileMark::DayClimax => "PM_DAY_CLIMAX",
            ProfileMark::Decided => "PM_PROFILE_DECIDED",
            ProfileMark::RebuyWatchRebased => "PM_REBUY_WATCH_REBASED",
            ProfileMark::RebuyWatchEnded => "PM_REBUY_WATCH_ENDED",
            ProfileMark::PersonCancelledTakeProfit => "PM_PERSON_CANCELLED_TAKE_PROFIT",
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

/// The grades a KR new entry or add also admits beside a package's (정민님 2026-11-01 "국장만
/// S·A·B, 미장은 S·A"): KR's S/A pool was 10 names a session (S 0), and the 10-23..28 re-measure
/// inside the setup candidates set S/A no clear lead over B on the current grade table. To be
/// re-judged after two weeks of B's own outcome.
pub const KR_ALSO_ADMITTED: [StockGrade; 1] = [StockGrade::B];

/// The grades admitted in `market` for a package that declares `declared` (`[entry] stock_grades`):
/// KR adds [`KR_ALSO_ADMITTED`] to a package that admits A; US keeps the package's own.
#[must_use]
pub fn admitted_in_market(market: MarketId, declared: &[StockGrade]) -> Vec<StockGrade> {
    let mut admitted = declared.to_vec();
    if market == MarketId::Kr && declared.contains(&StockGrade::A) {
        for grade in KR_ALSO_ADMITTED {
            if !admitted.contains(&grade) {
                admitted.push(grade);
            }
        }
    }
    admitted
}

/// Whether a stock `graded` so is admitted to a new entry at the `admitted` grades (`[entry]
/// stock_grades`; 정민님 2026-10-28 "S,A급 종목 골라서 들어가게 하자 … 진짜 셋업 자리 확실하고 종목
/// 탄탄한 애들 … B등급은 굳이"): its grade is one of them; an ungraded stock never is
/// (`GATE_STOCK_GRADE_NOT_ADMITTED` in the planner). A held lot is managed whatever its grade, but
/// its machine buys — the main entry, ladder legs, pyramid and absorption adds — are admitted by the
/// same test (정민님 2026-11-01, the manage gate's `g19c6a`); its stop and exits never read it.
#[must_use]
pub fn admits_stock_grade(graded: &Graded, admitted: &[StockGrade]) -> bool {
    graded
        .grade()
        .is_some_and(|grade| admitted.contains(&grade))
}

/// The stock grade's rule (module doc): cut from the known items, the basis carried
/// (`.2026-10-28.1`, 정민님 2026-10-28; before it a card under half coverage graded nothing). The
/// capital link states it beside the grade. It versions the grade's own table
/// (`super::story::StoryContext::Grade`).
///
/// `.2026-10-29.2` (lead 2026-10-29): the up/down-volume item (`smart_money_ud_ratio`) is out of
/// the grade's table — the other items keep 10-18's ratios. Measured negative in both windows,
/// the item's IC over the next five sessions: KR −0.118 (fit, t −8.1) / −0.057 (holdout,
/// t −2.3), US −0.035 (fit, t −3.7) / −0.024 (holdout, t −1.2). With it out and the US 8-K 1.01
/// no catalyst (`stock_strategy::disclosure::MATERIAL_AGREEMENT`), the researcher's
/// pre-specified check of exactly those two changes: US S/A − B/C over five sessions, fit
/// −0.47 → +0.18 %p, holdout −0.39 → +0.50 %p (t 2.18); KR not worse (fit +0.12 → +0.53,
/// holdout +0.12 → +0.22) — source `scratchpad gradecheck\us\g1_out.txt` (`g1.py`). The holdout
/// was not clean: the item ICs had been looked at before this variant was chosen. The live
/// records re-check it weekly.
///
/// `.2026-11-03.1` (정민님 2026-11-03 04:3x "뉴스 비중 미장 줄이고"): the US grades on its own table
/// (`super::story::StoryContext::GradeUs`) — the news' tone at half its weight, the other five
/// unchanged: 242,424 · 181,818 · 181,818 · 181,818 · 121,212 · 90,910 ppm (earnings growth ·
/// surprise · catalyst · theme · net buying · news). A US grade reads four items at most (theme
/// and 13F `SOURCE_NOT_ACTIVE`), where the news was 23 % of the known weight and a 3-day headline
/// flip moved PLTR A → B on 11-02; now 13 %. KR keeps its table. Not measured before the change
/// [U]; the combined-grade baseline counts from this rule.
pub const STOCK_GRADE_RULE: &str = "stock-grade.2026-11-03.1";

/// What a stock grade was cut from (module doc): the grade table's items it used and the ones it
/// missed, each with its cause — the readings' (`<component>_cause`), else the card row's status
/// (`NOT_SUPPLIED`, `UNKNOWN`, `NON_FINITE`, `DUPLICATE`) — and the used weight's share.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GradeBasis {
    /// The items known (a value or a state), in table order.
    pub used: Vec<&'static str>,
    /// The items not known, in table order, each with its cause.
    pub missing: Vec<(&'static str, String)>,
    /// The known items' weight ÷ the table's weight, ppm (the card's coverage).
    pub weight_used_ppm: u32,
}

impl GradeBasis {
    /// The basis of `card` (module doc), `causes` its unknown items' causes — the readings'.
    #[must_use]
    pub fn of(card: &StoryCard, causes: &[(&'static str, String)]) -> GradeBasis {
        let mut basis = GradeBasis {
            weight_used_ppm: card.coverage_ppm,
            ..GradeBasis::default()
        };
        for item in &card.per_item {
            if item.f_ppm.is_some() {
                basis.used.push(item.id);
                continue;
            }
            let cause = causes
                .iter()
                .find(|(id, _)| *id == item.id)
                .map(|(_, cause)| cause.clone())
                .unwrap_or_else(|| status_cause(&item.status).to_owned());
            basis.missing.push((item.id, cause));
        }
        basis
    }

    /// `used / (used + missing)` items, the desk's "4/6 항목".
    #[must_use]
    pub fn items(&self) -> (usize, usize) {
        (self.used.len(), self.used.len() + self.missing.len())
    }
}

/// A card row's status as a missing item's cause, when the readings name none.
const fn status_cause(status: &super::score::IndicatorStatus) -> &'static str {
    use super::score::IndicatorStatus;
    match status {
        IndicatorStatus::Unknown => "UNKNOWN",
        IndicatorStatus::NotSupplied => "NOT_SUPPLIED",
        IndicatorStatus::NonFinite => "NON_FINITE",
        IndicatorStatus::Duplicate => "DUPLICATE",
        IndicatorStatus::Known | IndicatorStatus::Stated(_) => "KNOWN",
        IndicatorStatus::CountedInStory(_) => "COUNTED_IN_STORY",
    }
}

/// A stock grade the grade fill judged for one name (2026-10-28, `stock-analysis grade-inputs`, its
/// per-symbol record `grade_records.v1`) — computed from the stores with the inputs it fetched for
/// the funnel's survivors, so it does not wait for the session's story run: the grade (or its
/// cause) with what it read, the session its story columns judge and its instant. The planner takes
/// it over the story run's grade when it judges a session at least as new ([`Self::supersedes`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StockGradeRecord {
    /// The grade with its basis, or the cause there is none.
    pub graded: Graded,
    /// The session its story columns judge; `None` = not stated.
    pub story_session: Option<chrono::NaiveDate>,
    /// When it was judged (UTC ns).
    pub as_of_ns: i64,
}

impl StockGradeRecord {
    /// Whether it decides the stock grade over a story run that judged `run_session` (`None` = no
    /// run read): a record that states its session and it is at least the run's — the record read
    /// the same stores and what the fill fetched on top.
    #[must_use]
    pub fn supersedes(&self, run_session: Option<chrono::NaiveDate>) -> bool {
        match (self.story_session, run_session) {
            (Some(record), Some(run)) => record >= run,
            (Some(_), None) => true,
            (None, _) => false,
        }
    }
}

/// A stock graded, or why not (module doc: never a grade made up).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Graded {
    /// Its grade, the story score it was cut from (ppm) and what that score read.
    Grade {
        /// The grade.
        grade: StockGrade,
        /// The story score over the known items, ppm.
        story_ppm: u32,
        /// The items it used and missed ([`GradeBasis`]).
        basis: GradeBasis,
    },
    /// No grade: no item of the grade table is known — every item's one cause such as
    /// `STORY_NOT_SUPPLIED` · `STORY_RUN_STALE`, else `STORY_NO_KNOWN_ITEM` (or a caller's own,
    /// `NO_STORY_CARD` · `HUMAN_LOT`).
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

    /// What the grade read, when graded.
    #[must_use]
    pub const fn basis(&self) -> Option<&GradeBasis> {
        match self {
            Graded::Grade { basis, .. } => Some(basis),
            Graded::Ungraded { .. } => None,
        }
    }
}

/// The grade of a story `card` (module doc), `causes` its unknown items' causes — the readings':
/// the known items' score cut on the ladder, with its [`GradeBasis`]; no known item, ungraded.
#[must_use]
pub fn grade_of(card: &StoryCard, causes: &[(&'static str, String)]) -> Graded {
    if let Some(story_ppm) = card.score_ppm {
        return Graded::Grade {
            grade: StockGrade::of_score_ppm(story_ppm),
            story_ppm,
            basis: GradeBasis::of(card, causes),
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
///
/// FIX-1025 H4(a) (lead 10-25, 정민님 O15 '분할매수 개념') and 2026-10-29 (정민님 "3차진입까지",
/// the lead's 05:2x order): `every_entry_split` — the package pins
/// `SWING_INVALIDATION_LADDER_V2` — no grade waives it: every entry is split; a B or C lot stays
/// day-profiled (the 10-18 table: its exits are the day rules), its legs planned as an A lot's
/// are. An earlier pin keeps its meaning (AGENTS §3).
#[must_use]
pub const fn ladder_waived(
    family: SetupFamily,
    grade: Option<StockGrade>,
    every_entry_split: bool,
) -> bool {
    !every_entry_split
        && matches!(family, SetupFamily::Breakout | SetupFamily::Pullback)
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

/// The profile the first grade decides for a lot set ungraded (module doc, G2 strategy audit M7):
/// the table's for `family` at `grade` ([`lot_profile_of`]) — except a day decision on a lot whose
/// TP1 machine already acted on the swing rules (`swing_engaged`: the TP1 guard set, the line drawn
/// or the lines waived — its trail in force), which stays swing: the day rules would leave it
/// without a trail.
#[must_use]
pub const fn decided_profile(
    family: SetupFamily,
    grade: StockGrade,
    swing_engaged: bool,
) -> TradeProfile {
    match lot_profile_of(family, Some(grade)) {
        TradeProfile::Day if swing_engaged => TradeProfile::Swing,
        profile => profile,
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

/// `price` less ⌈`ppm` × `atr`⌉; `None` off `atr`'s scale, at or under zero.
fn less_atr(price: Price, atr: Price, ppm: u32) -> Option<i64> {
    if price.scale() != atr.scale() || atr.raw() <= 0 {
        return None;
    }
    let cushion = (i128::from(atr.raw()) * i128::from(ppm) + 999_999) / 1_000_000;
    i64::try_from(i128::from(price.raw()) - cushion)
        .ok()
        .filter(|level| *level > 0)
}

/// The swing trail's level (2026-10-29, the position-management audit's #9): the higher of the D1
/// confirmed higher low `low` less ⌈0.5 D1 ATR14 `atr`⌉ ([`SWING_TRAIL_CUSHION_ATR_PPM`]) and the
/// chandelier, the highest completed D1 close since the fill `highest` less ⌈2 D1 ATR14⌉
/// ([`SWING_CHANDELIER_ATR_PPM`]); either alone when the other is unknown. `None` with neither,
/// off one scale, at or under zero. The host's raise keeps its room floor over it.
#[must_use]
pub fn swing_trail_level(low: Option<Price>, highest: Option<Price>, atr: Price) -> Option<Price> {
    let higher_low = low.and_then(|low| less_atr(low, atr, SWING_TRAIL_CUSHION_ATR_PPM));
    let chandelier = highest.and_then(|high| less_atr(high, atr, SWING_CHANDELIER_ATR_PPM));
    let level = higher_low.max(chandelier)?;
    Price::new(level, atr.scale()).ok()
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
    /// The bar's volume against its time-of-day expected volume (G2 strategy audit M4): the mean
    /// over the past sessions of their volume over the same span of the session.
    TodVolume {
        /// The bar's volume.
        volume: i64,
        /// The expected volume of its span.
        expected: i64,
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
    /// The source's spelling on the record (`CVD`, `TOD_RVOL` — the derivation's `volume_basis`
    /// word — `VOLUME`), `None` when unknown.
    #[must_use]
    pub const fn basis(&self) -> Option<&'static str> {
        match self {
            BandConfirm::Cvd { .. } => Some("CVD"),
            BandConfirm::TodVolume { .. } => Some("TOD_RVOL"),
            BandConfirm::Volume { .. } => Some("VOLUME"),
            BandConfirm::Unknown(_) => None,
        }
    }

    /// The volume the bar's was compared against: the time-of-day expected or the bar mean.
    #[must_use]
    pub const fn baseline(&self) -> Option<i64> {
        match self {
            BandConfirm::TodVolume { expected, .. } => Some(*expected),
            BandConfirm::Volume { mean, .. } => Some(*mean),
            BandConfirm::Cvd { .. } | BandConfirm::Unknown(_) => None,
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
/// scale reach nothing ([`BandVerdict::Away`]). `in_window`: the bar is one of an open episode's
/// judgement window ([`band_window_bars`], G2 strategy audit M3) — a bar wholly under the band is
/// then a close back under its low (a rejection to confirm), not away; outside it (the touch is
/// still to come, or the window ended unclear) such a bar is [`BandVerdict::Away`].
#[must_use]
pub fn judge_band(
    bar: &Bar,
    band: BandEdges,
    confirm: &BandConfirm,
    in_window: bool,
) -> Option<BandVerdict> {
    let scale = bar.price_scale();
    if band.lo.scale() != scale || band.hi.scale() != scale {
        return Some(BandVerdict::Away);
    }
    if !in_window && bar.high().raw() < band.lo.raw() {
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
        BandConfirm::TodVolume {
            volume,
            expected: mean,
        }
        | BandConfirm::Volume { volume, mean } => (volume >= mean, volume < mean),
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

/// The time-of-day confirmation of an intraday bar of `volume` (module doc; G2 strategy audit M4):
/// `expected_by_session` holds each past session's volume over the bar's span of the session (the
/// host's cumulative regular profiles, on today's share count); their mean, floored, is the
/// expected volume. Unknown without a session (`BAND_TOD_NO_SESSION`) or on a zero mean
/// (`BAND_TOD_ZERO_BASELINE`) — the caller falls back to the bar mean, the cause recorded.
#[must_use]
pub fn tod_volume_confirm(volume: i64, expected_by_session: &[i64]) -> BandConfirm {
    if expected_by_session.is_empty() {
        return BandConfirm::Unknown("BAND_TOD_NO_SESSION".to_owned());
    }
    let sum: i128 = expected_by_session
        .iter()
        .map(|v| i128::from((*v).max(0)))
        .sum();
    let n = i128::try_from(expected_by_session.len()).unwrap_or(i128::MAX);
    let expected = i64::try_from(sum / n).unwrap_or(i64::MAX);
    if expected <= 0 {
        return BandConfirm::Unknown("BAND_TOD_ZERO_BASELINE".to_owned());
    }
    BandConfirm::TodVolume { volume, expected }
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

    /// No known item grades nothing — the cause, never a made-up grade.
    #[test]
    fn no_known_item_is_ungraded_with_its_cause() {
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
    }

    /// 2026-10-28: the grade fill's record decides over a story run of an older or the same session,
    /// never over a newer one, and never when it states no session.
    #[test]
    fn a_grade_record_supersedes_a_run_no_newer_than_it() {
        let day = |d: u32| chrono::NaiveDate::from_ymd_opt(2026, 10, d).expect("date");
        let record = StockGradeRecord {
            graded: Graded::Ungraded {
                cause: "NO_STORY_ROWS".to_owned(),
            },
            story_session: Some(day(27)),
            as_of_ns: 1,
        };
        assert!(record.supersedes(None));
        assert!(record.supersedes(Some(day(26))));
        assert!(record.supersedes(Some(day(27))));
        assert!(!record.supersedes(Some(day(28))));
        let unstated = StockGradeRecord {
            story_session: None,
            ..record
        };
        assert!(!unstated.supersedes(None));
    }

    /// 정민님 2026-11-01: KR admits B beside a package's S·A; US keeps S·A; a package that does
    /// not admit A (or declares nothing) is not widened.
    #[test]
    fn kr_admits_b_beside_s_and_a_and_us_does_not() {
        let sa = [StockGrade::S, StockGrade::A];
        assert_eq!(
            admitted_in_market(MarketId::Kr, &sa),
            vec![StockGrade::S, StockGrade::A, StockGrade::B]
        );
        assert_eq!(admitted_in_market(MarketId::Us, &sa), sa.to_vec());
        assert_eq!(
            admitted_in_market(MarketId::Kr, &[StockGrade::S]),
            vec![StockGrade::S]
        );
        let sab = [StockGrade::S, StockGrade::A, StockGrade::B];
        assert_eq!(admitted_in_market(MarketId::Kr, &sab), sab.to_vec());
    }

    /// 정민님 2026-10-28 (`[entry] stock_grades`): S and A are admitted at S · A; B, C and an
    /// ungraded stock are not; at S · A · B a B is.
    #[test]
    fn the_stock_grade_admission_is_the_grade_alone() {
        let graded = |grade| Graded::Grade {
            grade,
            story_ppm: 600_000,
            basis: GradeBasis::default(),
        };
        let sa = [StockGrade::S, StockGrade::A];
        assert!(admits_stock_grade(&graded(StockGrade::S), &sa));
        assert!(admits_stock_grade(&graded(StockGrade::A), &sa));
        assert!(!admits_stock_grade(&graded(StockGrade::B), &sa));
        assert!(!admits_stock_grade(&graded(StockGrade::C), &sa));
        let ungraded = Graded::Ungraded {
            cause: "STORY_NOT_SUPPLIED".to_owned(),
        };
        assert!(!admits_stock_grade(&ungraded, &sa));
        assert!(!admits_stock_grade(&ungraded, &StockGrade::ALL));
        assert!(admits_stock_grade(
            &graded(StockGrade::B),
            &[StockGrade::S, StockGrade::A, StockGrade::B]
        ));
    }

    /// 정민님 2026-10-28: one item known, the rest missing — graded from that item, the coverage
    /// and every missing item's cause stated (no `STORY_COVERAGE_LOW` refusal any more).
    #[test]
    fn a_thin_story_is_graded_from_its_known_items_with_the_basis() {
        let thin = story(StoryContext::Grade, &[("earn_growth", Some(50.0))], &[]);
        assert!(thin.score_ppm.is_some() && !thin.in_force());
        let causes = [("theme_lead", "NOT_IN_THEME_UNREAD".to_owned())];
        let graded = grade_of(&thin, &causes);
        assert_eq!(
            graded.grade(),
            Some(StockGrade::S),
            "earn growth +50 % alone: f = 1"
        );
        let basis = graded.basis().expect("graded");
        assert_eq!(basis.used, vec!["earn_growth"]);
        assert_eq!(basis.weight_used_ppm, thin.coverage_ppm);
        assert!(
            basis.weight_used_ppm < 500_000,
            "under half — graded all the same"
        );
        let (used, all) = basis.items();
        assert_eq!((used, all), (1, thin.per_item.len()));
        assert!(
            basis
                .missing
                .contains(&("theme_lead", "NOT_IN_THEME_UNREAD".to_owned())),
            "the readings' cause"
        );
        assert!(
            basis
                .missing
                .iter()
                .any(|(id, cause)| *id == "earn_surprise" && cause == "NOT_SUPPLIED"),
            "no cause in the readings: the row's status — {:?}",
            basis.missing
        );
        // Two of the grade's items known, one weak: the score is theirs alone, renormalized.
        let two = story(
            StoryContext::Grade,
            &[("earn_growth", Some(50.0)), ("news_tone", Some(-2.0))],
            &[],
        );
        let graded = grade_of(&two, &[]);
        let Graded::Grade {
            story_ppm, basis, ..
        } = &graded
        else {
            panic!("graded: {graded:?}");
        };
        assert_eq!(basis.used.len(), 2);
        assert!(*story_ppm > 0 && *story_ppm < 1_000_000, "{story_ppm}");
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
        // B·C pullbacks and breakouts enter once without the ladder; S·A and ungraded keep it —
        // on the V2 ladder pin no grade waives it (FIX-1025 H4(a), 2026-10-29: C neither).
        use StockGrade as G;
        for split in [false, true] {
            assert_eq!(ladder_waived(F::Pullback, Some(G::B), split), !split);
            assert_eq!(ladder_waived(F::Breakout, Some(G::B), split), !split);
            assert_eq!(ladder_waived(F::Pullback, Some(G::C), split), !split);
            assert_eq!(ladder_waived(F::Breakout, Some(G::C), split), !split);
            assert!(!ladder_waived(F::Pullback, Some(G::A), split));
            assert!(!ladder_waived(F::Pullback, None, split));
        }
        assert!(
            !ladder_waived(F::Accumulation, Some(G::B), true),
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

    /// G2 strategy audit M7: the first grade decides an undecided lot by the table — B or C a day
    /// lot, S or A swing — unless the swing rules already took its TP1 (then it stays swing).
    #[test]
    fn the_first_grade_decides_an_undecided_lot_once() {
        use SetupFamily as F;
        use StockGrade as G;
        use TradeProfile as P;
        assert_eq!(decided_profile(F::Breakout, G::B, false), P::Day);
        assert_eq!(decided_profile(F::Pullback, G::C, false), P::Day);
        assert_eq!(decided_profile(F::Pullback, G::A, false), P::Swing);
        assert_eq!(decided_profile(F::Breakout, G::B, true), P::Swing);
        assert_eq!(
            decided_profile(F::Accumulation, G::C, false),
            P::Day,
            "a held accumulation lot of a weak stock is day, never 'no entry'"
        );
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

    /// G2 strategy audit L2: a range of 2 M15 ATR on 3 × its time's volume, closing over the
    /// average — each condition alone is not a climax.
    #[test]
    fn the_day_climax_is_range_volume_and_a_close_over_the_average() {
        let wide = bar(10_150, 10_500, 10_100, 10_400, 3_000);
        assert!(day_climax(&wide, p(200), 1_000, p(10_000)));
        assert!(
            !day_climax(&wide, p(201), 1_000, p(10_000)),
            "range 400 < 2 x 201"
        );
        assert!(
            !day_climax(&wide, p(200), 1_001, p(10_000)),
            "volume 3,000 < 3 x 1,001"
        );
        assert!(
            !day_climax(&wide, p(200), 1_000, p(10_400)),
            "close not over the average"
        );
        assert!(!day_climax(&wide, p(0), 1_000, p(10_000)));
    }

    #[test]
    fn the_swing_trail_is_the_higher_of_the_higher_low_and_the_chandelier() {
        // ⌈0.5 × 333⌉ = 167; ⌈2 × 333⌉ = 666.
        assert_eq!(
            swing_trail_level(Some(p(10_000)), None, p(333)),
            Some(p(9_833))
        );
        assert_eq!(
            swing_trail_level(None, Some(p(10_600)), p(333)),
            Some(p(9_934))
        );
        assert_eq!(
            swing_trail_level(Some(p(10_000)), Some(p(10_600)), p(333)),
            Some(p(9_934)),
            "the chandelier over the higher low"
        );
        assert_eq!(
            swing_trail_level(Some(p(10_000)), Some(p(10_300)), p(333)),
            Some(p(9_833)),
            "the higher low over the chandelier"
        );
        assert_eq!(swing_trail_level(Some(p(100)), None, p(1_000)), None);
        assert_eq!(swing_trail_level(None, None, p(333)), None);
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
        assert_eq!(
            judge_band(&over, band, &up, false),
            Some(BandVerdict::Breakout)
        );
        assert_eq!(
            judge_band(&over, band, &down, false),
            Some(BandVerdict::Unclear)
        );
        // Back under the low: rejection on selling, unclear on buying.
        let back = bar(10_100, 10_150, 9_900, 9_950, 1_000);
        assert_eq!(
            judge_band(&back, band, &down, false),
            Some(BandVerdict::Rejection)
        );
        assert_eq!(
            judge_band(&back, band, &up, false),
            Some(BandVerdict::Unclear)
        );
        // A long upper wick closing inside the band.
        let wick = bar(10_000, 10_400, 9_990, 10_050, 1_000);
        assert!(long_upper_wick(&wick));
        let thin = BandConfirm::Volume {
            volume: 800,
            mean: 1_000,
        };
        assert_eq!(
            judge_band(&wick, band, &thin, false),
            Some(BandVerdict::Rejection)
        );
        // Inside the band, no shape: unclear; under it: away.
        let inside = bar(10_050, 10_150, 10_000, 10_100, 1_000);
        assert_eq!(
            judge_band(&inside, band, &up, false),
            Some(BandVerdict::Unclear)
        );
        let away = bar(9_500, 9_900, 9_400, 9_800, 1_000);
        assert_eq!(judge_band(&away, band, &up, false), Some(BandVerdict::Away));
        // An unknown confirmation decides no verdict.
        let unknown = BandConfirm::Unknown("BAND_VOLUME_HISTORY_SHORT".to_owned());
        assert_eq!(judge_band(&over, band, &unknown, false), None);
        assert_eq!(
            judge_band(&inside, band, &unknown, false),
            Some(BandVerdict::Unclear)
        );
    }

    /// G2 strategy audit M3: inside an episode's window a bar wholly under the band is a close
    /// back under its low — a rejection on its confirmation, unclear without it — never away; the
    /// window is 3 intraday bars, 1 D1 bar; a band inside TP1's reach (`E + ⌈1.0·D⌉`) is not
    /// judged.
    #[test]
    fn a_window_bar_under_the_band_is_a_rejection_to_confirm() {
        let band = BandEdges {
            lo: p(10_000),
            hi: p(10_200),
        };
        let dropped = bar(9_900, 9_950, 9_700, 9_750, 1_000);
        let down = BandConfirm::Cvd { delta: -300 };
        let up = BandConfirm::Cvd { delta: 300 };
        assert_eq!(
            judge_band(&dropped, band, &down, false),
            Some(BandVerdict::Away)
        );
        assert_eq!(
            judge_band(&dropped, band, &down, true),
            Some(BandVerdict::Rejection)
        );
        assert_eq!(
            judge_band(&dropped, band, &up, true),
            Some(BandVerdict::Unclear)
        );
        assert_eq!(band_window_bars(false), 3);
        assert_eq!(band_window_bars(true), 1);
        // E 10 000, D 333: the reach is 10 333 (⌈333⌉) — a band from 10 332 is inside it.
        assert!(band_inside_tp1_reach(p(10_332), p(10_000), p(333)));
        assert!(!band_inside_tp1_reach(p(10_333), p(10_000), p(333)));
        assert!(
            !band_inside_tp1_reach(p(10_100), p(10_000), p(0)),
            "no D: judged"
        );
    }

    /// G2 strategy audit M4: the time-of-day expected volume is the past sessions' mean over the
    /// bar's span; the comparison is the bar mean's (at or over = breakout's, under = rejection's).
    #[test]
    fn the_time_of_day_confirmation_reads_the_sessions_mean() {
        assert_eq!(
            tod_volume_confirm(900, &[800, 1_000, 1_200]),
            BandConfirm::TodVolume {
                volume: 900,
                expected: 1_000
            }
        );
        assert_eq!(
            tod_volume_confirm(900, &[]),
            BandConfirm::Unknown("BAND_TOD_NO_SESSION".to_owned())
        );
        assert_eq!(
            tod_volume_confirm(900, &[0, 0]),
            BandConfirm::Unknown("BAND_TOD_ZERO_BASELINE".to_owned())
        );
        let band = BandEdges {
            lo: p(10_000),
            hi: p(10_200),
        };
        let over = bar(10_100, 10_400, 10_050, 10_350, 1_000);
        let quiet = BandConfirm::TodVolume {
            volume: 1_000,
            expected: 1_200,
        };
        assert_eq!(quiet.basis(), Some("TOD_RVOL"));
        assert_eq!(quiet.baseline(), Some(1_200));
        assert_eq!(
            judge_band(&over, band, &quiet, true),
            Some(BandVerdict::Unclear),
            "a close over the band on less than its time's volume is no breakout"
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
