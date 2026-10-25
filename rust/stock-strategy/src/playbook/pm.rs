//! Playbook management variants (`plan/impl/STR-32-playbooks.md` §2 "관리", WP6; rule
//! [`PM_RULE`]): how a lot opened by a playbook scenario raises its stop — the support-confirmed
//! break-even, the intraday swing trail, the switch to a daily moving average — and which add it
//! may make once.
//!
//! | variant | playbooks | break-even | trail | switch | add (once) |
//! |---|---|---|---|---|---|
//! | [`PmVariant::Pull`] | PB-PULL, PB-REV | support-confirmed (host rows) | the latest confirmed M15 swing low, **once break-even is true** and every leg filled | once break-even is true: D1 EMA21 | the pullback's high broken on volume ([`AddTrigger::PullbackHighBreak`]) |
//! | [`PmVariant::Brk`] | PB-BRK, PB-BRK-PB, PB-RET, PB-EVT | support-confirmed (host rows) | the latest confirmed M15 swing low, **once break-even is true** | MFE ≥ 3 R: D1 EMA10 | a successful PB-BRK-PB reclaim ([`AddTrigger::BreakoutPullbackReclaim`]) |
//! | [`PmVariant::Mom`] | PB-MOM | — | the latest confirmed M3 swing low (no break-even wait) | — | a new high on volume ([`AddTrigger::NewHighOnVolume`]) |
//!
//! **Rule `.2026-10-18.3` — the profiles** (FLOW-1018 §1-7 '구현 10-18 — 프로필', 정민님 10-18; the
//! table above is the old rule, [`raise`] its counterfactual arm): a lot's trail, break-even,
//! climax tighten and pyramid are its profile's ([`super::profile`]) — the day profile trails the
//! trail lane's confirmed swing low (M15; PB-MOM's own M3, then M15) from TP1 or the surge, breaks
//! even fast (the lane's confirmed low over the average plus the round trip, or the surge) and adds
//! nothing; the swing profile breaks even on support only, trails the D1 confirmed higher low less
//! ⌈0.3 D1 ATR⌉ from TP1 or a true break-even, tightens on the D1 overheat and adds under the
//! pyramid guard. No live row switches to a D1 average any more. The variant keeps its add trigger,
//! its trail lane, its core invalidation and PB-MOM's day low.
//!
//! **The support-confirmed break-even** (`plan/impl/FLOW-1018.md` §1-6, 정민님 2026-10-18 #6 —
//! it replaces `MFE ≥ 1 R → average + cost`, which shook normal pullbacks out): the lot's
//! protected zone — the breakout band for PB-BRK and its kin, the first support band over the
//! average for PB-PULL and PB-REV — is dipped into and reclaimed on M5 (the zone machine's
//! `confirm::reclaim`), the trigger close back over the zone; the stop then goes to
//! `max(X, ⌊zone low × (1 − b)⌋) − cushion` (the zone breakout's `X′` less the entry's cushion),
//! a true break-even when that is at or over the average plus the round trip
//! ([`BREAKEVEN_SUPPORT_CONFIRMED_CODE`]), a structural raise under it otherwise
//! ([`STRUCTURE_SUPPORT_CONFIRMED_CODE`]). The zone and the rows are the host's (`stock-host`
//! `composition/manage`, `strategies/judge/pm.toml` `b1s_*`): this module states the codes and the
//! waits below.
//!
//! **Before a true break-even the stop moves on structure only** (FLOW-1018 §1-6 rule 7, 정민님
//! #7 '노이즈에 털리지 않게'): the support-confirmed raise, the zone breakout's `X′`, the core
//! invalidation's raises. The M15 swing trail and the EMA21 switch wait for the stop at or over
//! the average plus the round trip ([`PmFacts::true_breakeven_done`]) — PB-MOM's M3 trail does
//! not wait (an intraday momentum lot has no support zone to confirm). The swing trail also waits
//! for every planned leg to have filled (lead 46 pre-install review 2026-10-13): STRATEGY §7-1
//! 단계 0 holds the stop at `H` while the price is above `X` — a dip there is the normal pullback
//! the 2nd and 3rd legs buy ("넓게 잡고 그 안에서 3차까지") — so a swing low may not lift the
//! stop over a leg still to fill (the ladder would cancel it, `LADDER_UNDER_STOP`).
//!
//! Held lots run the zone machine on top (TRADING-PIPELINE §12-1, SB-74 B, lead 46 2026-10-13;
//! `stock-host` `composition/manage.rs`): a resistance band approached, broken on the M15 close
//! with session RVOL (one confirmation, decision h), re-opens the lot's scenario under it — the
//! stop to the band's `X − cushion` ([`ZONE_BREAKOUT_CODE`]) and an add — a rejection tightens to
//! the M15 swing low ([`ZONE_REJECT_CODE`]), the first pullback into the broken band reclaimed on
//! M5 adds again. Adds in all: [`PmParams::max_adds`], three for every variant (rule .3).
//!
//! Common to every variant (STRATEGY §7, 정민님 10-06): the stop only rises (the caller keeps the
//! higher of this and the stop in force), nothing outside the plan is added, and there is **no
//! holding-time exit and no fixed take-profit**. PB-MOM is not closed at the session's end: after
//! the close its lot is managed as a swing, the day's structure low as its hard stop and the M15
//! swing low as its trail ([`PmParams::after_close`]) — the host freezes that low (the latest
//! confirmed M3 swing low of the first session since the fill) at the first decision after the
//! session and offers it raise-only ([`MOM_DAY_LOW_CODE`]).
//!
//! **Core invalidation per playbook** (정민님 §19 ⑨, lead 46 approved 2026-10-13 17:3x; rule .4,
//! [`Invalidation`]): where the scenario's reason to be held is gone before `X` breaks, judged on
//! completed bars only (no wick), one definition and at most one confirmation (decision h). It
//! replaces `ANTICIPATORY_STOP` and `REVERSE_SIGNAL` for playbook lots; a lot of any other
//! package keeps them. `X`'s close confirmation (§4-1 `EXIT_BY_AVG`), `H`, the failed breakout
//! (PB-BRK B1) and an adverse filing stay the exits; these conditions only raise the stop, withdraw
//! the legs not yet filled, or are recorded:
//!
//! | code | playbook | definition (confirmation) | action |
//! |---|---|---|---|
//! | `PM_INVALID_BRK_B2` | PB-BRK | within [`B2_WINDOW_SESSIONS`] D1 bars after the breakout bar, none closed over `pivot + 1 ATR` ([`B2_FOLLOW_THROUGH_ATR_PPM`]) and one closed under the pivot | raise to the breakout band's floor `pivot − 0.5 ATR − (X − H)` |
//! | `PM_INVALID_BRKPB_P2` · `PM_INVALID_RET_P2` | PB-BRK-PB · PB-RET | the pullback's volume — the score row `pullback_volume_ratio`, one definition — over [`P2_PULLBACK_VOLUME_RATIO_PPM`] | withdraw the legs |
//! | `PM_INVALID_RET_P3` | PB-RET | [`P3_CLOSES`] completed M15 closes in a row under `level × (1 − b)`, `X` unbroken | withdraw the legs |
//! | `PM_INVALID_PULL_L1` | PB-PULL | a confirmed D1 lower low after the fill (confirmation: the latest D1 close under the D1 SMA [`L1_TREND_SMA`]) | withdraw the legs |
//! | `PM_INVALID_PULL_L2` | PB-PULL | the pullback deeper than [`L2_DEPTH_ATR_PPM`] D1 ATR under the highest D1 high of the pullback window, legs open | recorded only |
//! | `PM_INVALID_REV_R2` | PB-REV | [`R2_WINDOW_SESSIONS`] D1 bars after the fill, none closed over the range's low (`E`) | raise to the spring's low (`X`) |
//! | `PM_INVALID_MOM_M2` | PB-MOM | the latest completed M15 close under the session VWAP ∧ the session RVOL under [`M2_RVOL_MIN_PPM`] | raise to the entry bar's low |
//! | `PM_INVALID_EVT_E2` | PB-EVT F2 | a D1 close under the gap's midpoint `(prior close + gap open) / 2` | withdraw the legs |
//!
//! PB-EVT F1's "D1 close under the gap day's low" is `X` itself (the pair's `X` is that low, a band
//! only moves it up): §4-1's close confirmation. PB-BRK B3 ("the breakout day's volume multiple
//! under 1.0") is the card's `breakout_volume_multiple` row, recorded at the entry. A withdrawal
//! names [`NEXT_SUPPORT_LINK`] (the support revision's cause). Each condition acts once a lot.
//!
//! A variant applies to a lot whose package pins `SETUP_SCENARIO_FACTORY_V2` (the STR-32 package
//! versions); every other lot keeps its package's position policy. Every number is `[U]`,
//! preregistered here; changing one bumps [`PM_RULE`] (a new trial, STRATEGY §11).

use stock_domain::market::MarketId;
use stock_domain::numeric::Price;

use super::Playbook;

/// Rule version of this module (bump on any change of a variant's numbers). `.2026-10-18.2`
/// (FLOW-1018 §1-7): the TP1 guard's numbers ([`super::tp1`]), the pyramid guard's
/// ([`PYRAMID_ROOM_ATR_PPM`], [`PYRAMID_UPPER_LIMIT_BPS`]) and the overheat tighten are this rule's too.
/// `.2026-10-18.3` (FLOW-1018 §1-7 '구현 10-18 — 프로필', 정민님 10-18): the day and swing profiles
/// ([`super::profile`] — the stock grade's cut points, the family × grade table, the surge, the
/// swing D1 trail, the strong band's verdict, the rebuy watch) are this rule's; the trail is the
/// profile's (the live rows no longer switch to a D1 average — [`raise`] keeps the switch as the
/// old rule's counterfactual arm). `.2026-10-18.4` (FLOW-1018 §1-7 '10. G2 감사 보정', lead 10-18): the
/// G2 audit's profile changes — the surge after the fill only (H2), the band's judgement window,
/// TP1 reach and time-of-day volume (M3, M4), a passed band by its id (L10), a day lot's rejection
/// whatever its average (M12), the undecided profile (M7), the grade's own table (M5), the swing
/// trail after TP1 only (L1), the day climax tighten (L2), the swing half bound to the guard
/// (LOW 3). `.2026-10-19.1` (FLOW-1018 §1-9, lead 10-19): a playbook lot's round trip — the true
/// break-even and the take-profit's 'at or over the average plus the round trip' — is its market's
/// ([`round_trip_cost_bps`]: KR 30 · US 60 bp), not the package's `ladder_breakeven_cost_bps`.
pub const PM_RULE: &str = "playbook-pm.2026-10-19.1";

/// A playbook lot's round trip in `market`, bp of its average (FLOW-1018 §1-6 · §1-9, lead 10-19:
/// the cost is the market's and its venue's fact, not a strategy parameter — one table, both
/// markets the same path): what a true break-even keeps over the average and what a take-profit
/// stands at or over. KR 30 bp (§10: commission both ways and the securities transaction tax ≈
/// 0.3 %) · US 60 bp (commission both ways, the SEC and FINRA fees and the wider spread) `[U]`.
/// A package's `ladder_breakeven_cost_bps` stays the ladder raise stages' of a lot no playbook
/// manages (the `breakeven` level, `SWING_PM_V4` as published).
pub const fn round_trip_cost_bps(market: MarketId) -> u32 {
    match market {
        MarketId::Kr => 30,
        MarketId::Us => 60,
    }
}

/// A management variant (module doc table).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PmVariant {
    /// PM-PULL.
    Pull,
    /// PM-BRK.
    Brk,
    /// PM-MOM.
    Mom,
}

impl PmVariant {
    /// Stable code.
    pub const fn code(self) -> &'static str {
        match self {
            PmVariant::Pull => "PM_PULL",
            PmVariant::Brk => "PM_BRK",
            PmVariant::Mom => "PM_MOM",
        }
    }
}

/// The variant a playbook's lot is managed by (module doc table).
pub const fn variant_of(playbook: Playbook) -> PmVariant {
    match playbook {
        Playbook::Pull | Playbook::Rev => PmVariant::Pull,
        Playbook::Brk | Playbook::BrkPb | Playbook::Ret | Playbook::Evt => PmVariant::Brk,
        Playbook::Mom => PmVariant::Mom,
    }
}

/// The trail's timeframe: M3 (a roll-up of M1, PB-MOM — the domain has no M3 lane) or M15.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrailTf {
    /// Three minutes, rolled up from the M1 lane.
    M3,
    /// Fifteen minutes.
    M15,
}

impl TrailTf {
    /// Its width in minutes.
    pub const fn minutes(self) -> u32 {
        match self {
            TrailTf::M3 => 3,
            TrailTf::M15 => 15,
        }
    }
}

/// A daily moving average the trail switches to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MovingAverage {
    /// D1 EMA of this period.
    D1Ema(u32),
}

/// The one add a variant may make.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddTrigger {
    /// PM-PULL: a close over the pullback's high with session RVOL ≥ the package's minimum.
    PullbackHighBreak,
    /// PM-BRK: the PB-BRK-PB reclaim confirmed (`playbook_entry` `Rule::BrkPb`).
    BreakoutPullbackReclaim,
    /// PM-MOM: a new session high with session RVOL ≥ the package's minimum.
    NewHighOnVolume,
}

impl AddTrigger {
    /// The add's record code (the host's `pm_add_<code>` on the add's link).
    pub const fn code(self) -> &'static str {
        match self {
            AddTrigger::PullbackHighBreak => "PM_ADD_PULLBACK_HIGH_BREAK",
            AddTrigger::BreakoutPullbackReclaim => "PM_ADD_BREAKOUT_PULLBACK_RECLAIM",
            AddTrigger::NewHighOnVolume => "PM_ADD_NEW_HIGH_ON_VOLUME",
        }
    }
}

/// What PB-MOM's lot becomes after the session's close.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AfterClose {
    /// Its trail's timeframe from then on.
    pub trail_tf: TrailTf,
}

/// A variant's numbers (module doc table).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PmParams {
    /// The variant.
    pub variant: PmVariant,
    /// The trail's timeframe (its latest confirmed swing low).
    pub trail_tf: TrailTf,
    /// When the trail switches to [`PmParams::switch_ma`]: at this MFE in R as ppm, or (`None`)
    /// once break-even is true ([`PmFacts::true_breakeven_done`]).
    pub switch_r_ppm: Option<u32>,
    /// The daily moving average the trail switches to; `None` = no switch.
    pub switch_ma: Option<MovingAverage>,
    /// How many adds in all: the variant's trigger and the zone machine's (rule .3: three, the
    /// reducer's safety cap; each add under §7-1b's rules and the plan's 1R).
    pub max_adds: u32,
    /// The add's trigger.
    pub add: AddTrigger,
    /// PB-MOM after the close; `None` for the swing variants.
    pub after_close: Option<AfterClose>,
}

/// The numbers of `variant` (module doc table).
pub const fn params(variant: PmVariant) -> PmParams {
    match variant {
        PmVariant::Pull => PmParams {
            variant,
            trail_tf: TrailTf::M15,
            switch_r_ppm: None,
            switch_ma: Some(MovingAverage::D1Ema(21)),
            max_adds: 3,
            add: AddTrigger::PullbackHighBreak,
            after_close: None,
        },
        PmVariant::Brk => PmParams {
            variant,
            trail_tf: TrailTf::M15,
            switch_r_ppm: Some(3_000_000),
            switch_ma: Some(MovingAverage::D1Ema(10)),
            max_adds: 3,
            add: AddTrigger::BreakoutPullbackReclaim,
            after_close: None,
        },
        PmVariant::Mom => PmParams {
            variant,
            trail_tf: TrailTf::M3,
            switch_r_ppm: None,
            switch_ma: None,
            max_adds: 3,
            add: AddTrigger::NewHighOnVolume,
            after_close: Some(AfterClose {
                trail_tf: TrailTf::M15,
            }),
        },
    }
}

/// What a lot shows at a decision (all prices on one scale; the caller's).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PmFacts {
    /// The lot's average price.
    pub average: Price,
    /// 1 R per share (the frozen `average − H` of the plan), > 0.
    pub risk: Price,
    /// The highest price since the first fill.
    pub high_water: Price,
    /// Every planned leg has filled (a lot without legs: true).
    pub all_legs_filled: bool,
    /// The latest confirmed swing low of the trail's timeframe since the first fill; it trails
    /// only once every planned leg has filled and, but for PB-MOM, break-even is true (module doc).
    pub trail_swing_low: Option<Price>,
    /// The switch average's latest value.
    pub switch_ma: Option<Price>,
    /// The stop in force is at or over the average plus the round trip — a true break-even
    /// (module doc; the host's, from its cost and the lot's books).
    pub true_breakeven_done: bool,
}

/// Why a stop was proposed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RaiseReason {
    /// The trail's confirmed swing low.
    SwingLow,
    /// The daily moving average after the switch.
    MovingAverage,
}

impl RaiseReason {
    /// Stable code.
    pub const fn code(self) -> &'static str {
        match self {
            RaiseReason::SwingLow => "PM_SWING_LOW",
            RaiseReason::MovingAverage => "PM_MOVING_AVERAGE",
        }
    }
}

/// The zone machine's raise on a resistance broken on the M15 close (module doc).
pub const ZONE_BREAKOUT_CODE: &str = "PM_ZONE_BREAKOUT";
/// The zone machine's raise on a resistance that rejected the price (module doc).
pub const ZONE_REJECT_CODE: &str = "PM_ZONE_REJECT";
/// The zone machine's add at the breakout of a resistance.
pub const ZONE_ADD_BREAKOUT_CODE: &str = "PM_ADD_ZONE_BREAKOUT";
/// The zone machine's add on the first pullback into a broken band, reclaimed.
pub const ZONE_ADD_RETEST_CODE: &str = "PM_ADD_ZONE_RETEST";
/// FLOW-1018 §1-8: the add a held lot's own breakout signal asks (pm `b5_held_brk`), under the
/// pyramid guard.
pub const HELD_BREAKOUT_ADD_CODE: &str = "PM_ADD_HELD_BREAKOUT_SETUP";
/// FLOW-1018 §1-5 rule 4: the absorption add (pm `b7_absorb`) — its own invariant block in the
/// reducer (`PositionEvent::AbsorbAddRequested`).
pub const ABSORB_ADD_CODE: &str = "PM_ADD_ABSORB_RECLAIM";
/// FLOW-1018 §1-5 rule 4: the raise to the absorption reclaim's floor before its add.
pub const ABSORB_FLOOR_CODE: &str = "PM_ABSORB_FLOOR";
/// The support-confirmed raise at or over the average plus the round trip — a true break-even
/// (module doc, FLOW-1018 §1-6).
pub const BREAKEVEN_SUPPORT_CONFIRMED_CODE: &str = "PM_BREAKEVEN_SUPPORT_CONFIRMED";
/// The support-confirmed raise under the average plus the round trip — structural, no break-even.
pub const STRUCTURE_SUPPORT_CONFIRMED_CODE: &str = "PM_STRUCTURE_SUPPORT_CONFIRMED";
/// PB-MOM's raise to its first session's structure low once that session ended (module doc,
/// STR-32 §2 "마감 뒤에는 그날 구조 저점을 H 로").
pub const MOM_DAY_LOW_CODE: &str = "PM_MOM_DAY_LOW";

/// FLOW-1018 §1-7 (G-8): the overheat tighten's record code — after TP1, an overheated lot (the
/// D1 close over EMA20 + 3 ATR, or three wide up D1 bars) raises its stop to the prior completed
/// D1 low or the last confirmed intraday low, the higher, less the cushion.
pub const OVERHEAT_TIGHTEN_CODE: &str = "PM_OVERHEAT_TIGHTEN";

/// FLOW-1018 §1-7 '프로필' (day): the fast break-even — the trail lane's confirmed swing low at or
/// over the average plus the round trip raises the stop to that line (pm `b8be`).
pub const DAY_BREAKEVEN_STRUCTURE_CODE: &str = "PM_BREAKEVEN_DAY_STRUCTURE";
/// FLOW-1018 §1-7 '프로필' (day): the surge's break-even (pm `b8s`, before its third is taken).
pub const DAY_BREAKEVEN_SURGE_CODE: &str = "PM_BREAKEVEN_DAY_SURGE";
/// FLOW-1018 §1-7 '프로필' (swing): the D1 confirmed higher low less ⌈0.3 D1 ATR⌉ (pm `b3s`).
pub const SWING_LOW_D1_CODE: &str = "PM_SWING_LOW_D1";
/// FLOW-1018 §1-7 '프로필' (swing): a strong band broken out of, confirmed — the stop to just under
/// the band (pm `b9_band`).
pub const BAND_BREAKOUT_FLOOR_CODE: &str = "PM_BAND_BREAKOUT_FLOOR";
/// FLOW-1018 §1-7 '프로필' (day, G2 strategy audit L2): the intraday climax — a completed M15 bar
/// of range at least 2 M15 ATR on at least 3 × its time-of-day volume, closing over the average —
/// raises the stop to that bar's low (pm `b10d`, `super::profile::day_climax`).
pub const DAY_CLIMAX_CODE: &str = "PM_DAY_CLIMAX_TIGHTEN";
/// FIX-1025 H6 (정민님 O16): the pullback-low pyramid's add (pm `b5_pb`, a package on the
/// `SWING_INVALIDATION_LADDER_V2` tranche pin) — a confirmed D1 pullback low in a held trend.
pub const PULLBACK_LOW_ADD_CODE: &str = "PM_ADD_PULLBACK_LOW";
/// FIX-1025 H6: the raise that goes with it — the pullback's low less ⌊0.25 D1 ATR14⌋.
pub const PYRAMID_PULLBACK_STOP_CODE: &str = "PM_PYRAMID_PULLBACK_STOP";
/// FLOW-1018 §1-7 '프로필' (day): TP1 touched — the whole lot's stop to the TP1 line (`pm.tp1`
/// `t1line`, [`super::tp1::Tp1Mark::LineSet`]'s code).
pub const TP1_LINE_CODE: &str = "PM_TP1_LINE_SET";

/// FLOW-1018 §1-7 pyramid guard 4: a playbook add needs the price at least this far over the
/// stop, in D1 ATR ppm (1.0 ATR) [U] — no add next to the stop.
pub const PYRAMID_ROOM_ATR_PPM: i64 = 1_000_000;

/// FLOW-1018 §1-7 pyramid guard 3: no KR playbook add within this far under the day's upper
/// limit, bp (5 %) [U].
pub const PYRAMID_UPPER_LIMIT_BPS: i64 = 500;

/// FIX-1025 H6 (정민님 O16): the pullback-low pyramid's stop — the D1 pullback's low less this
/// much of the D1 ATR14, ppm (0.25 ATR), rounded so the stop sits lower (pm `b5_pb`,
/// [`PYRAMID_PULLBACK_STOP_CODE`]).
pub const PYRAMID_PULLBACK_STOP_ATR_PPM: i64 = 250_000;

/// PB-BRK B2: the D1 bars after the breakout bar the follow-through is waited for [U].
pub const B2_WINDOW_SESSIONS: usize = 3;
/// PB-BRK B2: the follow-through, a D1 close over `pivot +` this many D1 ATR (ppm) [U].
pub const B2_FOLLOW_THROUGH_ATR_PPM: i64 = 1_000_000;
/// PB-BRK-PB / PB-RET P2: the pullback's volume ratio (ppm) over which it falls on heavy volume
/// [U].
pub const P2_PULLBACK_VOLUME_RATIO_PPM: i64 = 1_500_000;
/// PB-RET P3: completed M15 closes in a row under the level [U].
pub const P3_CLOSES: usize = 2;
/// PB-PULL L1: the trend average the lower low is confirmed under, a D1 SMA of this period [U]
/// (lead 46: the PULL trend's average).
pub const L1_TREND_SMA: usize = 50;
/// PB-PULL L2: the pullback depth recorded past this many D1 ATR (ppm) [U].
pub const L2_DEPTH_ATR_PPM: i64 = 3_000_000;
/// PB-REV R2: the D1 bars after the fill a close back over the range's low is waited for [U].
pub const R2_WINDOW_SESSIONS: usize = 3;
/// PB-MOM M2: the session RVOL (ppm) under which the momentum is lost [U].
pub const M2_RVOL_MIN_PPM: i64 = 1_000_000;
/// PB-EVT E2: the gap day — an open at least this multiple (ppm) of the prior close (F1's
/// episodic pivot's gap) — among the D1 bars ending at or before the fill [U].
pub const E2_GAP_OPEN_PPM: i64 = 1_100_000;
/// PB-EVT E2: how many D1 bars back from the fill the gap day is looked for (F2's window).
pub const E2_GAP_LOOKBACK: usize = 20;

/// What a core invalidation does (module doc).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InvalidAction {
    /// The stop rises to the condition's level (raise-only, the reducer's).
    Raise,
    /// The legs not yet filled are withdrawn ([`NEXT_SUPPORT_LINK`]).
    Wait,
    /// Recorded only.
    Record,
}

/// A core invalidation condition (module doc table).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Invalidation {
    /// PB-BRK B2: no follow-through.
    BrkB2,
    /// PB-BRK-PB P2: the pullback on heavy volume.
    BrkPbP2,
    /// PB-RET P2: the pullback on heavy volume.
    RetP2,
    /// PB-RET P3: closes under the level.
    RetP3,
    /// PB-PULL L1: the trend broke.
    PullL1,
    /// PB-PULL L2: the pullback too deep.
    PullL2,
    /// PB-REV R2: the test failed.
    RevR2,
    /// PB-MOM M2: the momentum lost.
    MomM2,
    /// PB-EVT E2: under the gap's midpoint.
    EvtE2,
}

impl Invalidation {
    /// Every condition, in the table's order.
    pub const ALL: [Invalidation; 9] = [
        Invalidation::BrkB2,
        Invalidation::BrkPbP2,
        Invalidation::RetP2,
        Invalidation::RetP3,
        Invalidation::PullL1,
        Invalidation::PullL2,
        Invalidation::RevR2,
        Invalidation::MomM2,
        Invalidation::EvtE2,
    ];

    /// Stable code (`PM_INVALID_<playbook>_<n>`).
    pub const fn code(self) -> &'static str {
        match self {
            Invalidation::BrkB2 => "PM_INVALID_BRK_B2",
            Invalidation::BrkPbP2 => "PM_INVALID_BRKPB_P2",
            Invalidation::RetP2 => "PM_INVALID_RET_P2",
            Invalidation::RetP3 => "PM_INVALID_RET_P3",
            Invalidation::PullL1 => "PM_INVALID_PULL_L1",
            Invalidation::PullL2 => "PM_INVALID_PULL_L2",
            Invalidation::RevR2 => "PM_INVALID_REV_R2",
            Invalidation::MomM2 => "PM_INVALID_MOM_M2",
            Invalidation::EvtE2 => "PM_INVALID_EVT_E2",
        }
    }

    /// Parses [`Invalidation::code`].
    pub fn from_code(code: &str) -> Option<Invalidation> {
        Invalidation::ALL.into_iter().find(|it| it.code() == code)
    }

    /// What it does (module doc table).
    pub const fn action(self) -> InvalidAction {
        match self {
            Invalidation::BrkB2 | Invalidation::RevR2 | Invalidation::MomM2 => InvalidAction::Raise,
            Invalidation::BrkPbP2
            | Invalidation::RetP2
            | Invalidation::RetP3
            | Invalidation::PullL1
            | Invalidation::EvtE2 => InvalidAction::Wait,
            Invalidation::PullL2 => InvalidAction::Record,
        }
    }

    /// The conditions a lot of `playbook` is judged by (module doc table).
    pub const fn of(playbook: Playbook) -> &'static [Invalidation] {
        match playbook {
            Playbook::Brk => &[Invalidation::BrkB2],
            Playbook::BrkPb => &[Invalidation::BrkPbP2],
            Playbook::Ret => &[Invalidation::RetP2, Invalidation::RetP3],
            Playbook::Pull => &[Invalidation::PullL1, Invalidation::PullL2],
            Playbook::Rev => &[Invalidation::RevR2],
            Playbook::Mom => &[Invalidation::MomM2],
            Playbook::Evt => &[Invalidation::EvtE2],
        }
    }
}

/// The link a withdrawal of the legs names (module doc): the support revision's cause.
pub const NEXT_SUPPORT_LINK: &str = "SCENARIO_NEXT_SUPPORT";

/// Every code a playbook raise records: [`record_code`]'s, the support-confirmed raise's and the
/// zone machine's (the desk's evidence reader lists them as the categories of `pm_reason`,
/// `stock-host` `surface_http/runtime/evidence.rs`). `PM_BREAKEVEN_1R` and `PM_BREAKEVEN` stay
/// for the rows rule `.4` and before wrote (no raise records them from rule `2026-10-18.1` on).
pub const RECORD_CODES: [&str; 24] = [
    "PM_BREAKEVEN_1R",
    "PM_BREAKEVEN",
    BREAKEVEN_SUPPORT_CONFIRMED_CODE,
    STRUCTURE_SUPPORT_CONFIRMED_CODE,
    "PM_SWING_LOW_M3",
    "PM_SWING_LOW_M15",
    "PM_EMA10",
    "PM_EMA21",
    "PM_MOVING_AVERAGE",
    ZONE_BREAKOUT_CODE,
    ZONE_REJECT_CODE,
    MOM_DAY_LOW_CODE,
    OVERHEAT_TIGHTEN_CODE,
    ABSORB_FLOOR_CODE,
    Invalidation::BrkB2.code(),
    Invalidation::RevR2.code(),
    Invalidation::MomM2.code(),
    DAY_BREAKEVEN_STRUCTURE_CODE,
    DAY_BREAKEVEN_SURGE_CODE,
    SWING_LOW_D1_CODE,
    BAND_BREAKOUT_FLOOR_CODE,
    TP1_LINE_CODE,
    DAY_CLIMAX_CODE,
    PYRAMID_PULLBACK_STOP_CODE,
];

/// The decision record's code for a raise of `params` for `reason` (lead 46, 2026-10-13: the desk
/// shows why the stop went where it did, 정민님 "원인을 정확히"): the reason with the variant's
/// number — `PM_SWING_LOW_M3` / `PM_SWING_LOW_M15` (`trail_tf` = the trail in force), `PM_EMA10`
/// / `PM_EMA21`. A number no variant declares keeps the bare reason code.
pub const fn record_code(
    reason: RaiseReason,
    params: &PmParams,
    trail_tf: TrailTf,
) -> &'static str {
    match reason {
        RaiseReason::SwingLow => match trail_tf {
            TrailTf::M3 => "PM_SWING_LOW_M3",
            TrailTf::M15 => "PM_SWING_LOW_M15",
        },
        RaiseReason::MovingAverage => match params.switch_ma {
            Some(MovingAverage::D1Ema(10)) => "PM_EMA10",
            Some(MovingAverage::D1Ema(21)) => "PM_EMA21",
            _ => reason.code(),
        },
    }
}

/// The highest stop the variant proposes for `facts`, and why; `None` = none yet (a proposal at or
/// under the stop in force is the caller's to drop — raise-only is the reducer's invariant).
/// `None` too when a price is on another scale than the average or 1 R is not positive. The
/// support-confirmed break-even is the host's row, not a proposal here (module doc).
pub fn raise(params: &PmParams, facts: &PmFacts) -> Option<(Price, RaiseReason)> {
    let scale = facts.average.scale();
    let same = |price: Price| price.scale() == scale;
    if !same(facts.risk) || !same(facts.high_water) || facts.risk.raw() <= 0 {
        return None;
    }
    let average = i128::from(facts.average.raw());
    let risk = i128::from(facts.risk.raw());
    let mfe_ppm = (i128::from(facts.high_water.raw()) - average) * 1_000_000 / risk;
    let switched = params.switch_ma.is_some()
        && match params.switch_r_ppm {
            Some(r) => mfe_ppm >= i128::from(r),
            None => facts.true_breakeven_done,
        };
    if switched {
        let ma = facts.switch_ma.filter(|ma| same(*ma))?;
        return Some((ma, RaiseReason::MovingAverage));
    }
    let trails =
        facts.all_legs_filled && (facts.true_breakeven_done || params.variant == PmVariant::Mom);
    if !trails {
        return None;
    }
    let low = facts.trail_swing_low.filter(|low| same(*low))?;
    Some((low, RaiseReason::SwingLow))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn record_codes_name_the_variant_number() {
        let pull = params(PmVariant::Pull);
        let brk = params(PmVariant::Brk);
        let mom = params(PmVariant::Mom);
        assert_eq!(
            record_code(RaiseReason::SwingLow, &pull, TrailTf::M15),
            "PM_SWING_LOW_M15"
        );
        assert_eq!(
            record_code(RaiseReason::SwingLow, &mom, TrailTf::M3),
            "PM_SWING_LOW_M3"
        );
        assert_eq!(
            record_code(RaiseReason::MovingAverage, &pull, TrailTf::M15),
            "PM_EMA21"
        );
        assert_eq!(
            record_code(RaiseReason::MovingAverage, &brk, TrailTf::M15),
            "PM_EMA10"
        );
        for code in [
            BREAKEVEN_SUPPORT_CONFIRMED_CODE,
            STRUCTURE_SUPPORT_CONFIRMED_CODE,
            "PM_BREAKEVEN_1R",
        ] {
            assert!(RECORD_CODES.contains(&code), "{code}");
        }
    }

    fn p(raw: i64) -> Price {
        Price::new(raw, 0).expect("price")
    }

    fn facts(high_water: i64, all_legs: bool, breakeven: bool) -> PmFacts {
        PmFacts {
            average: p(10_000),
            risk: p(500),
            high_water: p(high_water),
            all_legs_filled: all_legs,
            trail_swing_low: Some(p(9_800)),
            switch_ma: Some(p(10_600)),
            true_breakeven_done: breakeven,
        }
    }

    #[test]
    fn the_table() {
        assert_eq!(variant_of(Playbook::Rev), PmVariant::Pull);
        assert_eq!(variant_of(Playbook::Ret), PmVariant::Brk);
        assert_eq!(variant_of(Playbook::Mom), PmVariant::Mom);
        assert!(params(PmVariant::Mom).after_close.is_some());
        for variant in [PmVariant::Pull, PmVariant::Brk, PmVariant::Mom] {
            assert_eq!(
                params(variant).max_adds,
                3,
                "{variant:?}: three adds (rule .3)"
            );
        }
    }

    /// FLOW-1018 §1-6: no variant proposes a break-even at 1 R any more — PM-PULL at 1 R and every
    /// leg filled, before a true break-even, proposes nothing (the old rule raised to 10,030 and
    /// switched to the EMA21).
    #[test]
    fn pull_does_not_break_even_at_one_r_any_more() {
        let pull = params(PmVariant::Pull);
        assert_eq!(raise(&pull, &facts(10_500, true, false)), None);
        assert_eq!(raise(&pull, &facts(10_400, true, false)), None);
    }

    /// FLOW-1018 §1-6 rule 7: after a true break-even PM-PULL switches to the EMA21 at once; the
    /// swing trail never lifts the stop over a leg still to fill.
    #[test]
    fn ema21_switch_waits_for_true_breakeven() {
        let pull = params(PmVariant::Pull);
        assert_eq!(
            raise(&pull, &facts(10_400, true, true)),
            Some((p(10_600), RaiseReason::MovingAverage))
        );
        let brk = params(PmVariant::Brk);
        assert_eq!(raise(&brk, &facts(10_400, false, true)), None, "a leg open");
    }

    /// PM-BRK: before a true break-even nothing trails (1 R or more alike); after it, the M15 swing
    /// low trails until 3 R switches to the EMA10.
    #[test]
    fn m15_swing_trail_waits_for_true_breakeven() {
        let brk = params(PmVariant::Brk);
        assert_eq!(raise(&brk, &facts(10_500, true, false)), None);
        assert_eq!(
            raise(&brk, &facts(10_500, true, true)),
            Some((p(9_800), RaiseReason::SwingLow))
        );
        assert_eq!(
            raise(&brk, &facts(11_500, true, false)),
            Some((p(10_600), RaiseReason::MovingAverage)),
            "the 3 R switch is no break-even"
        );
    }

    /// ⑨: every condition's code parses back, each playbook is judged by its own, and the raise
    /// codes are the recorded raise categories.
    #[test]
    fn the_invalidation_table() {
        for it in Invalidation::ALL {
            assert_eq!(Invalidation::from_code(it.code()), Some(it));
            assert!(it.code().starts_with("PM_INVALID_"));
            if it.action() == InvalidAction::Raise {
                assert!(RECORD_CODES.contains(&it.code()), "{it:?}");
            }
        }
        assert_eq!(Invalidation::of(Playbook::Brk), &[Invalidation::BrkB2]);
        assert_eq!(Invalidation::PullL2.action(), InvalidAction::Record);
        assert_eq!(Invalidation::of(Playbook::Mom), &[Invalidation::MomM2]);
    }

    /// PM-MOM: its M3 swing low trails with no break-even wait (FLOW-1018 §1-6 rule 7).
    #[test]
    fn mom_keeps_its_m3_trail_before_breakeven() {
        let mom = params(PmVariant::Mom);
        assert_eq!(
            raise(&mom, &facts(12_000, true, false)),
            Some((p(9_800), RaiseReason::SwingLow))
        );
    }
}
