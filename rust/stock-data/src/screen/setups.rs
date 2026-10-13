//! Scan setups — the [R]-lane expansion of the discovery screens
//! (`docs/research/2026-10-04-scan-setups/README.md`) and, from rule `.3`, the setup catalog
//! the runner and the desk read (`plan/impl/STR-31-setups.md`): base archetypes × the setups
//! that establish them × a per-setup entry timing.
//!
//! [`scan`] judges the **last** bar of its input (nothing after it is read) and
//! returns every setup that holds there, each with its entry line `E`, its
//! invalidation line `X` (the structural level that says the scenario is wrong —
//! a setup without one is not emitted, STRATEGY §4-1), the hard stop
//! `H = X − 0.5 ATR` and whether the setup is ready for the next session
//! ([`Bucket::Ready`]) or only watched ([`Bucket::Watch`]). [`track`] then walks
//! the bars after the judged one under the setup's timing rule (fill, then the
//! first of hard stop / +2R target / confirmed close under `X` / horizon).
//! [`scan_with_geometry`] returns the same hits, in the same order, each with the
//! chart geometry it was judged on ([`SetupGeometry`]: lines, boxes and pivots
//! anchored on the input bars) for the desk's `overlays.setups` (STR-31 §6).
//!
//! Readers: the lake producer `stock-analysis setup-facts` (`scan_setup`,
//! `plan/impl/IMP-50-DATA.md` §19), the runner's `STRUCTURE.SETUPS` fact
//! (STR-31 §1) and the desk. [`track`] is the research measurement rule; the
//! entry rules the runner applies to a ready candidate are
//! [`crate::structure::setup_entry`]'s (STR-31 §4).
//!
//! Rule `.3` over `.2` (2026-10-11): `D3_DOWNTREND_SUPPORT_LADDER` is added
//! (STR-31 §0), `C5_H2_PULLBACK` is no longer observe-only, the geometry is
//! new, and D2 and E3 (both timings), which `.2` could never fire, fire.
//!
//! Rule `.4` over `.3` (2026-10-11, `docs/research/2026-10-11-setup-logic-audit/
//! rule-4-definitions.md` — the originators' definitions fixed before any
//! measurement, the lead's decisions in its §6): the A3 setups emit only when
//! formed; a base, handle, flag or range ends on the bar before the judged one;
//! the entry and invalidation lines follow the definitions (the VCP's last
//! contraction, the box's extreme rail members, the next valid support under a
//! zone, the base low as the nearest support zone of the base, …); the
//! originators' conditions are added (Weinstein's completed weeks and volume,
//! Bulkowski's touches and the rising wedge, the Holy Grail's ADX before the
//! pullback, Brooks' H2 count, Wyckoff's range spring, Turtle Soup's four bars,
//! the CRR trend before the reclaim, Williams' Oops, the turtles' S1 skip, the
//! trend template for C2 / C4 / C5); the moving-average pullbacks are met before
//! the touch; the proximity bound is the package's chase cap
//! ([`chase_cap_bp`]); C6 needs the market's money floor. No pair judges as
//! `.3` did byte for byte; the zone pairs keep their gates and entries (golden:
//! the frozen `.3` judge).
//!
//! Parameters are the originators' or public implementations' defaults (the
//! design's §2 table); none is tuned here. Prices are the bars' tick values as
//! `f64` (statistics, never sent as prices).

use crate::bar::{Bar, to_f64};
use crate::indicators::wilder_atr;
use crate::regime::adx;
use crate::screen::patterns::{bases_v2, daily};
use crate::screen::pyf::{self, Kind, Ohlcv, SwingParams};
use crate::screen::trend_state::{TrendState, trend_state};
use crate::screen::trend_template::{TrendTemplateGrade, trend_template};
use crate::structure::breakout::{
    Detection, Momentum52wParams, RECTANGLE_BASE_WINDOW, RectangleState, momentum_52w,
    momentum_52w_facts, rectangle, rectangle_facts,
};
use crate::structure::key_levels::{KeyLevelInputs, build_key_levels};
use crate::structure::level_map::KeyLevels;
use crate::structure::swings::SwingKind;
use crate::structure::zones::{Zone, ZoneSet, ZoneState, build_zones};

/// The rule version of this module (bump on any change of a definition). `.5` (2026-10-12): the
/// zone setups' `X` falls back to the entry zone's own bottom when the next support's would make
/// the planned stop wider than the package's cap ([`zone_x`]). `.6` (2026-10-13, STR-32 WP3b, lead
/// 46 decisions a–c): the four A3 bases from the ATR zigzag ([`super::patterns::bases_v2`]) —
/// the trend template, 2–6 tightening contractions, a volume dry-up, the pivot on the last
/// contraction's high, the double bottom an O'Neil base in an uptrend; every other pair as `.5`.
/// `.7` (2026-10-13, review A A1-1..3, lead 46): a judged bar whose low reached the hard stop `H`
/// is no setup (every pair — [`Ctx::hit`]); E1's spring low is the lowest low from the
/// penetration through the judged bar, not only to the recovery ([`spring`]); a swing low is a
/// pivot of the zigzag over the whole series, never one the window's first bar invents
/// ([`swing_low_under`], A9's lines alike).
pub const SETUP_RULE: &str = "scan-setups.2026-10-13.7";
/// Distance (in ATR) under which a line is reachable next session.
pub const READY_ATR: f64 = 0.5;
/// The research tracking rule's chase cap over a breakout entry line (O'Neil's buy range, the
/// design's §6-1 fills in [`track`]). A candidate's proximity reads its package's cap instead
/// ([`chase_cap_bp`]).
pub const CHASE_CAP: f64 = 0.05;
/// Confirmation buffer of a close under `X`.
pub const X_BUFFER: f64 = 0.005;
/// Hard-stop cushion under `X`, in ATR.
pub const H_ATR: f64 = 0.5;
/// Target in R from the fill.
pub const TARGET_R: f64 = 2.0;

/// Base archetype (the owner's framing).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Archetype {
    Breakout,
    Retest,
    Pullback,
    Support,
    Reversal,
    Event,
}

impl Archetype {
    pub const fn code(self) -> &'static str {
        match self {
            Archetype::Breakout => "BREAKOUT",
            Archetype::Retest => "RETEST",
            Archetype::Pullback => "PULLBACK",
            Archetype::Support => "SUPPORT",
            Archetype::Reversal => "REVERSAL",
            Archetype::Event => "EVENT",
        }
    }
}

/// Entry timing family (design §3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Timing {
    /// Opening range: buy-stop at the event day's high from the next session.
    OpenRange,
    /// Intraday buy-stop at `E`, chase cap `E × (1 + cap)` — the package's ([`chase_cap_bp`]).
    LineCross,
    /// Close confirmation: fill at the first close at or above `E`.
    CloseConfirm,
    /// Resting limit at `E`.
    LimitAtLine,
    /// Buy-stop above the signal bar's high.
    SignalBar,
    /// Fill at the judged bar's close.
    AtClose,
}

impl Timing {
    pub const fn code(self) -> &'static str {
        match self {
            Timing::OpenRange => "T1_OPEN_RANGE",
            Timing::LineCross => "T2_LINE_CROSS",
            Timing::CloseConfirm => "T3_CLOSE_CONFIRM",
            Timing::LimitAtLine => "T4_LIMIT_AT_LINE",
            Timing::SignalBar => "T5_SIGNAL_BAR",
            Timing::AtClose => "T6_AT_CLOSE",
        }
    }

    /// `T1`…`T6`: the code's number part.
    pub const fn short(self) -> &'static str {
        match self {
            Timing::OpenRange => "T1",
            Timing::LineCross => "T2",
            Timing::CloseConfirm => "T3",
            Timing::LimitAtLine => "T4",
            Timing::SignalBar => "T5",
            Timing::AtClose => "T6",
        }
    }
}

/// Ready for the next session, or watched until invalidation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Bucket {
    Ready,
    Watch,
}

impl Bucket {
    pub const fn code(self) -> &'static str {
        match self {
            Bucket::Ready => "READY",
            Bucket::Watch => "WATCH",
        }
    }
}

/// One setup holding on the judged bar.
#[derive(Clone, Debug, PartialEq)]
pub struct SetupHit {
    /// Setup code (design §2, e.g. `A1_52W_HIGH`).
    pub setup: &'static str,
    pub archetype: Archetype,
    /// The STRATEGY §3-2b playbook it feeds.
    pub playbook: &'static str,
    pub timing: Timing,
    /// Entry line.
    pub entry: f64,
    /// Invalidation line.
    pub invalidation: f64,
    /// Hard stop `X − H_ATR × ATR`.
    pub hard_stop: f64,
    /// ATR(14) at the judged bar.
    pub atr: f64,
    /// Close of the judged bar.
    pub close: f64,
    /// The setup's signal completed on the judged bar (vs. still forming).
    pub fired: bool,
    pub bucket: Bucket,
}

/// Setups published with weight 0 (owner 2026-10-06, scan-measurement decision ②): their facts are
/// observed and accumulated, never a discovery candidate. Empty from rule `.3`: `C5_H2_PULLBACK`
/// left it on 2026-10-11 (정민님 "all", `plan/impl/STR-31-setups.md` §0).
pub const OBSERVE_ONLY: [&str; 0] = [];

/// Every `(setup, timing)` pair [`scan`] can emit, in its order — the vocabulary a reader of the
/// published facts (`plan/impl/IMP-50-DATA.md` §19) names them by. A new hit site adds its pair
/// here (`tests::every_emitted_pair_is_listed` checks the source); a new pair is appended, so the
/// index of every earlier pair stays what its readers hold (rule `.3` appended D3 as the 33rd).
pub const SETUP_TIMINGS: [(&str, Timing); 33] = [
    ("A1_52W_HIGH", Timing::LineCross),
    ("A2_BOX_BREAKOUT", Timing::LineCross),
    ("D1_BOX_BOTTOM", Timing::LimitAtLine),
    ("A3_CUP_HANDLE", Timing::LineCross),
    ("A3_VCP", Timing::LineCross),
    ("A3_DOUBLE_BOTTOM", Timing::LineCross),
    ("A3_FLAT_BASE", Timing::LineCross),
    ("A4_TIGHT_AFTER_MOVE", Timing::LineCross),
    ("A5_HIGH_TIGHT_FLAG", Timing::LineCross),
    ("A5_HIGH_TIGHT_FLAG", Timing::CloseConfirm),
    ("A6_DONCHIAN_20", Timing::LineCross),
    ("A7_DONCHIAN_55", Timing::LineCross),
    ("A8_STAGE2_WEEKLY", Timing::CloseConfirm),
    ("A9_CONVERGING_LINES", Timing::LineCross),
    ("B1_PIVOT_RETEST", Timing::LimitAtLine),
    ("B2_FLIP_RETEST", Timing::LimitAtLine),
    ("D2_CONFLUENCE_ZONE", Timing::LimitAtLine),
    ("C4_SUPPORT_ZONE", Timing::LimitAtLine),
    ("C1_HOLY_GRAIL", Timing::SignalBar),
    ("C2_EMA10_PULLBACK", Timing::LimitAtLine),
    ("C2_EMA21_PULLBACK", Timing::LimitAtLine),
    ("C3_SMA50_FIRST_TOUCH", Timing::LimitAtLine),
    ("C5_H2_PULLBACK", Timing::SignalBar),
    ("C6_SURGE_PULLBACK", Timing::LimitAtLine),
    ("E1_SPRING", Timing::CloseConfirm),
    ("E2_FAILED_BREAKDOWN", Timing::CloseConfirm),
    ("E3_CRR_RECLAIM", Timing::CloseConfirm),
    ("E3_CRR_RECLAIM", Timing::AtClose),
    ("E4_RSI2_OVERSOLD", Timing::AtClose),
    ("F1_EPISODIC_PIVOT", Timing::OpenRange),
    ("F2_POST_GAP_PULLBACK", Timing::LimitAtLine),
    ("F3_GAPDOWN_RECLAIM", Timing::AtClose),
    ("D3_DOWNTREND_SUPPORT_LADDER", Timing::LimitAtLine),
];

/// The published facts' id of one `(setup, timing)`: the lower-cased setup + `_t1`…`_t6`
/// (`a5_high_tight_flag_t2`) — the `<ID>` of `scan_setup__<ID>__<field>`.
pub fn fact_id(setup: &str, timing: Timing) -> String {
    format!(
        "{}_{}",
        setup.to_ascii_lowercase(),
        timing.short().to_ascii_lowercase()
    )
}

/// The archetype and playbook of every setup (design §2, `STRATEGY.md` §3-2b) — what each of its
/// hits states, so a reader of the published facts names them without judging bars (the desk's
/// setups screen, `plan/impl/STR-31-setups.md` §6). `tests::every_hit_states_its_catalog_row`
/// holds every hit site of the judge to it.
pub const SETUP_CATALOG: [(&str, Archetype, &str); 31] = [
    ("A1_52W_HIGH", Archetype::Breakout, "S04"),
    ("A2_BOX_BREAKOUT", Archetype::Breakout, "S04"),
    ("A3_CUP_HANDLE", Archetype::Breakout, "S04"),
    ("A3_VCP", Archetype::Breakout, "S04"),
    ("A3_DOUBLE_BOTTOM", Archetype::Breakout, "S04"),
    ("A3_FLAT_BASE", Archetype::Breakout, "S04"),
    ("A4_TIGHT_AFTER_MOVE", Archetype::Breakout, "S04"),
    ("A5_HIGH_TIGHT_FLAG", Archetype::Breakout, "S04"),
    ("A6_DONCHIAN_20", Archetype::Breakout, "S04"),
    ("A7_DONCHIAN_55", Archetype::Breakout, "S04"),
    ("A8_STAGE2_WEEKLY", Archetype::Breakout, "S04"),
    ("A9_CONVERGING_LINES", Archetype::Breakout, "S04"),
    ("B1_PIVOT_RETEST", Archetype::Retest, "S04"),
    ("B2_FLIP_RETEST", Archetype::Retest, "S04"),
    ("C1_HOLY_GRAIL", Archetype::Pullback, "S06"),
    ("C2_EMA10_PULLBACK", Archetype::Pullback, "S03s"),
    ("C2_EMA21_PULLBACK", Archetype::Pullback, "S03s"),
    ("C3_SMA50_FIRST_TOUCH", Archetype::Pullback, "S03s"),
    ("C4_SUPPORT_ZONE", Archetype::Pullback, "S03s"),
    ("C5_H2_PULLBACK", Archetype::Pullback, "S03s"),
    ("C6_SURGE_PULLBACK", Archetype::Pullback, "S06"),
    ("D1_BOX_BOTTOM", Archetype::Support, "S03s"),
    ("D2_CONFLUENCE_ZONE", Archetype::Support, "S03s"),
    ("D3_DOWNTREND_SUPPORT_LADDER", Archetype::Support, "S09"),
    ("E1_SPRING", Archetype::Reversal, "S10"),
    ("E2_FAILED_BREAKDOWN", Archetype::Reversal, "S10"),
    ("E3_CRR_RECLAIM", Archetype::Reversal, "S09"),
    ("E4_RSI2_OVERSOLD", Archetype::Reversal, "S09"),
    ("F1_EPISODIC_PIVOT", Archetype::Event, "S08"),
    ("F2_POST_GAP_PULLBACK", Archetype::Event, "S08"),
    ("F3_GAPDOWN_RECLAIM", Archetype::Event, "S07"),
];

/// The [`SETUP_CATALOG`] row of `setup`: its archetype and playbook.
pub fn catalog(setup: &str) -> Option<(Archetype, &'static str)> {
    SETUP_CATALOG
        .iter()
        .find(|(code, _, _)| *code == setup)
        .map(|&(_, archetype, playbook)| (archetype, playbook))
}

/// Each setup's chase cap in basis points of `E`: its package's (`plan/impl/STR-31-setups.md` §2 —
/// the discovery rule's entry archetype: Breakout 300, Recovery 150, Pullback 100; golden
/// `golden_setup_packages`). A setup's pairs all sit in one package.
const SETUP_CHASE_BP: [(&str, u32); 31] = [
    ("A1_52W_HIGH", 300),
    ("A2_BOX_BREAKOUT", 300),
    ("A3_CUP_HANDLE", 300),
    ("A3_VCP", 300),
    ("A3_DOUBLE_BOTTOM", 300),
    ("A3_FLAT_BASE", 300),
    ("A4_TIGHT_AFTER_MOVE", 300),
    ("A5_HIGH_TIGHT_FLAG", 300),
    ("A6_DONCHIAN_20", 300),
    ("A7_DONCHIAN_55", 300),
    ("A8_STAGE2_WEEKLY", 300),
    ("A9_CONVERGING_LINES", 300),
    ("B1_PIVOT_RETEST", 100),
    ("B2_FLIP_RETEST", 100),
    ("C1_HOLY_GRAIL", 100),
    ("C2_EMA10_PULLBACK", 100),
    ("C2_EMA21_PULLBACK", 100),
    ("C3_SMA50_FIRST_TOUCH", 100),
    ("C4_SUPPORT_ZONE", 100),
    ("C5_H2_PULLBACK", 100),
    ("C6_SURGE_PULLBACK", 100),
    ("D1_BOX_BOTTOM", 100),
    ("D2_CONFLUENCE_ZONE", 100),
    ("D3_DOWNTREND_SUPPORT_LADDER", 100),
    ("E1_SPRING", 150),
    ("E2_FAILED_BREAKDOWN", 150),
    ("E3_CRR_RECLAIM", 100),
    ("E4_RSI2_OVERSOLD", 100),
    ("F1_EPISODIC_PIVOT", 300),
    ("F2_POST_GAP_PULLBACK", 300),
    ("F3_GAPDOWN_RECLAIM", 150),
];

/// The chase cap of `setup` in basis points of its entry line ([`SETUP_TIMINGS`]' setups; `None`
/// for any other code): rule `.4`'s proximity bound of T1, T2, T3 and T5 and the "already left"
/// bound of T1 and T2 — the cap the package's order is placed under.
pub fn chase_cap_bp(setup: &str) -> Option<u32> {
    SETUP_CHASE_BP
        .iter()
        .find(|(code, _)| *code == setup)
        .map(|&(_, bp)| bp)
}

/// [`chase_cap_bp`] as a fraction of `E`.
fn chase_cap(setup: &str) -> Option<f64> {
    chase_cap_bp(setup).map(|bp| f64::from(bp) / 10_000.0)
}

/// The zone setups — `E` the support zone's top, `X` read by [`zone_x`] (rule `.5`).
pub const ZONE_SETUPS: [&str; 4] = [
    "B2_FLIP_RETEST",
    "C4_SUPPORT_ZONE",
    "D2_CONFLUENCE_ZONE",
    "D3_DOWNTREND_SUPPORT_LADDER",
];
/// The zone setups' stop width cap, in ppm of `E`: their packages' `stop_width_cap_pct`
/// (S04_SWING_RETEST, S03S_SWING_PULLBACK_BUY, S09_VALUE_PULLBACK_BUY — 8 %; golden
/// `golden_setup_packages`). The setup factory refuses a pair whose `E − H` is wider
/// (`STOP_TOO_WIDE`, `stock-strategy` `lifecycle/factory.rs`).
pub const ZONE_STOP_WIDTH_CAP_PPM: u32 = 80_000;
/// The zone setups' hard-stop cushion, in ppm of the ATR: their packages' `hard_stop_cushion_atr`
/// (0.5; golden `golden_setup_packages`) — the factory's `H = X − cushion × ATR`.
pub const ZONE_HARD_STOP_CUSHION_ATR_PPM: u32 = 500_000;

/// The timing's entry-line proximity on the judged close (`READY_ATR`; owner decision ①), without
/// the `fired` short-cut of [`Bucket::Ready`]. Rule `.4`: a breakout, signal-bar, opening-range or
/// close-confirm line is in reach only up to the setup's chase cap ([`chase_cap_bp`]; none, never).
pub fn within_reach(
    setup: &str,
    timing: Timing,
    entry: f64,
    invalidation: f64,
    close: f64,
    atr: f64,
) -> bool {
    let capped = || chase_cap(setup).is_some_and(|cap| close <= entry * (1.0 + cap));
    match timing {
        Timing::LineCross | Timing::SignalBar | Timing::OpenRange => {
            (entry - close) <= READY_ATR * atr && capped()
        }
        Timing::LimitAtLine => close >= entry - 0.25 * atr && (close - entry) <= READY_ATR * atr,
        Timing::CloseConfirm => {
            (entry - close) <= READY_ATR * atr && close >= invalidation && capped()
        }
        Timing::AtClose => true,
    }
}

impl SetupHit {
    /// `(E − close) / ATR`; positive = the close sits under the entry line.
    pub fn entry_dist_atr(&self) -> f64 {
        (self.entry - self.close) / self.atr
    }

    /// The entry line is within the timing's reach (decision ①).
    pub fn proximity_ok(&self) -> bool {
        within_reach(
            self.setup,
            self.timing,
            self.entry,
            self.invalidation,
            self.close,
            self.atr,
        )
    }

    /// `max(0, 1 − |entry_dist_atr| / READY_ATR)`: 1 on the line, 0 at `READY_ATR` away. A
    /// display/ordering fact, not a trading weight.
    pub fn proximity_score(&self) -> f64 {
        (1.0 - self.entry_dist_atr().abs() / READY_ATR).max(0.0)
    }

    /// Published with weight 0 (decision ②).
    pub fn observe_only(&self) -> bool {
        OBSERVE_ONLY.contains(&self.setup)
    }
}

// ── chart geometry (rule `.3`, STR-31 §6) ───────────────────────────────────

/// What a [`GeometryLine`] marks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum LineRole {
    /// The upper line of a two-line pattern (A9).
    Upper,
    /// The lower line of a two-line pattern (A9).
    Lower,
    /// The entry line `E`.
    Entry,
    /// The invalidation line `X`.
    Invalidation,
    /// The hard stop `H`.
    HardStop,
    /// A moving average the setup is judged on: two of its values.
    Ma,
}

impl LineRole {
    pub const ALL: [LineRole; 6] = [
        LineRole::Upper,
        LineRole::Lower,
        LineRole::Entry,
        LineRole::Invalidation,
        LineRole::HardStop,
        LineRole::Ma,
    ];

    pub const fn code(self) -> &'static str {
        match self {
            LineRole::Upper => "UPPER",
            LineRole::Lower => "LOWER",
            LineRole::Entry => "ENTRY",
            LineRole::Invalidation => "INVALIDATION",
            LineRole::HardStop => "HARD_STOP",
            LineRole::Ma => "MA",
        }
    }
}

/// What a [`GeometryBox`] marks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum BoxRole {
    /// A base the setup breaks out of (A1, A3 VCP / flat, A4, A8).
    Base,
    /// A rectangle (A2, D1).
    Box,
    /// A flag after its pole (A5).
    Flag,
    /// A support zone (B2, C4, D2, D3).
    Zone,
    /// A price channel (A6, A7).
    Range,
    /// A gap between two bars (F1, F2, F3).
    Gap,
}

impl BoxRole {
    pub const ALL: [BoxRole; 6] = [
        BoxRole::Base,
        BoxRole::Box,
        BoxRole::Flag,
        BoxRole::Zone,
        BoxRole::Range,
        BoxRole::Gap,
    ];

    pub const fn code(self) -> &'static str {
        match self {
            BoxRole::Base => "BASE",
            BoxRole::Box => "BOX",
            BoxRole::Flag => "FLAG",
            BoxRole::Zone => "ZONE",
            BoxRole::Range => "RANGE",
            BoxRole::Gap => "GAP",
        }
    }
}

/// What a [`GeometryPivot`] marks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PivotLabel {
    /// A1: the 52-week high.
    High52w,
    /// A breakout pivot (the buy point's high): A3 cup / VCP / flat, A4, B1.
    Pivot,
    /// The low of the base `X` sits on: A1, A3 VCP / flat, A4, B1.
    BaseLow,
    /// A8: the weekly base's high.
    BaseHigh,
    /// A3 cup: the handle's low.
    HandleLow,
    /// A3 cup: the cup's low.
    CupLow,
    /// A3 double bottom: the neckline high.
    Neckline,
    /// A support low: A3 double bottom, E1, E2.
    Support,
    /// A3 flat, A4: the low before the ≥ 30 % rise.
    PriorLow,
    /// A5: the pole's low.
    PoleLow,
    /// A5: the flag's high.
    FlagHigh,
    /// A5: the flag's low.
    FlagLow,
    /// A6, A7: the channel high.
    ChannelHigh,
    /// A6, A7: the low `X` sits on.
    ChannelLow,
    /// A confirmed swing high (A9, a zone member) or C5's pullback high.
    SwingHigh,
    /// A confirmed swing low: A9, a zone member, C2, C3, E4.
    SwingLow,
    /// B1: the breakout close.
    Breakout,
    /// C1, C5: the signal bar's high.
    Signal,
    /// C6: the surge day's low.
    SurgeDay,
    /// E1: the spring low.
    SpringLow,
    /// E2: the low of the breakdown.
    Breakdown,
    /// E3: the reclaimed swing low.
    ReclaimRef,
    /// F1, F2: the gap day's low.
    GapDay,
    /// The low of a short window `X` sits on: E3, F3.
    RecentLow,
}

impl PivotLabel {
    pub const ALL: [PivotLabel; 24] = [
        PivotLabel::High52w,
        PivotLabel::Pivot,
        PivotLabel::BaseLow,
        PivotLabel::BaseHigh,
        PivotLabel::HandleLow,
        PivotLabel::CupLow,
        PivotLabel::Neckline,
        PivotLabel::Support,
        PivotLabel::PriorLow,
        PivotLabel::PoleLow,
        PivotLabel::FlagHigh,
        PivotLabel::FlagLow,
        PivotLabel::ChannelHigh,
        PivotLabel::ChannelLow,
        PivotLabel::SwingHigh,
        PivotLabel::SwingLow,
        PivotLabel::Breakout,
        PivotLabel::Signal,
        PivotLabel::SurgeDay,
        PivotLabel::SpringLow,
        PivotLabel::Breakdown,
        PivotLabel::ReclaimRef,
        PivotLabel::GapDay,
        PivotLabel::RecentLow,
    ];

    pub const fn code(self) -> &'static str {
        match self {
            PivotLabel::High52w => "HIGH_52W",
            PivotLabel::Pivot => "PIVOT",
            PivotLabel::BaseLow => "BASE_LOW",
            PivotLabel::BaseHigh => "BASE_HIGH",
            PivotLabel::HandleLow => "HANDLE_LOW",
            PivotLabel::CupLow => "CUP_LOW",
            PivotLabel::Neckline => "NECKLINE",
            PivotLabel::Support => "SUPPORT",
            PivotLabel::PriorLow => "PRIOR_LOW",
            PivotLabel::PoleLow => "POLE_LOW",
            PivotLabel::FlagHigh => "FLAG_HIGH",
            PivotLabel::FlagLow => "FLAG_LOW",
            PivotLabel::ChannelHigh => "CHANNEL_HIGH",
            PivotLabel::ChannelLow => "CHANNEL_LOW",
            PivotLabel::SwingHigh => "SWING_HIGH",
            PivotLabel::SwingLow => "SWING_LOW",
            PivotLabel::Breakout => "BREAKOUT",
            PivotLabel::Signal => "SIGNAL",
            PivotLabel::SurgeDay => "SURGE_DAY",
            PivotLabel::SpringLow => "SPRING_LOW",
            PivotLabel::Breakdown => "BREAKDOWN",
            PivotLabel::ReclaimRef => "RECLAIM_REF",
            PivotLabel::GapDay => "GAP_DAY",
            PivotLabel::RecentLow => "RECENT_LOW",
        }
    }
}

/// A point of a line: an input bar and a level on it (price units, a statistic).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Anchor {
    /// Index into the bars the geometry was judged on.
    pub at: usize,
    pub level: f64,
}

/// A straight line between two anchors (`from.at <= to.at`); `extend` = drawn on to the right of
/// `to`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GeometryLine {
    pub role: LineRole,
    pub from: Anchor,
    pub to: Anchor,
    pub extend: bool,
}

/// A price band `[lo, hi]` over the bars `from_at..=to_at`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GeometryBox {
    pub role: BoxRole,
    pub from_at: usize,
    pub to_at: usize,
    pub lo: f64,
    pub hi: f64,
}

/// A marked bar and the price on it the setup reads (one of that bar's own prices).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GeometryPivot {
    pub at: usize,
    pub price: f64,
    pub label: PivotLabel,
}

/// The geometry one hit was judged on ([`scan_with_geometry`]). Every bar index is at most
/// [`SetupGeometry::as_of`]; the ENTRY, INVALIDATION and HARD_STOP lines are horizontal at the
/// hit's `E`, `X` and `H`, end on the judged bar and extend to the right.
#[derive(Clone, Debug, PartialEq)]
pub struct SetupGeometry {
    /// The earliest bar any line, box or pivot refers to.
    pub start: usize,
    /// The judged bar (the input's last).
    pub as_of: usize,
    pub lines: Vec<GeometryLine>,
    pub boxes: Vec<GeometryBox>,
    pub pivots: Vec<GeometryPivot>,
}

/// One [`scan_with_geometry`] result: a [`scan`] hit and its geometry.
#[derive(Clone, Debug, PartialEq)]
pub struct GeometryHit {
    pub hit: SetupHit,
    pub geometry: SetupGeometry,
}

// ── series helpers (f64 statistics over one instrument) ─────────────────────

struct S<'a> {
    b: &'a [Ohlcv],
}

impl S<'_> {
    fn n(&self) -> usize {
        self.b.len()
    }
    fn c(&self, i: usize) -> f64 {
        self.b[i].close
    }
    fn h(&self, i: usize) -> f64 {
        self.b[i].high
    }
    fn l(&self, i: usize) -> f64 {
        self.b[i].low
    }
    fn o(&self, i: usize) -> f64 {
        self.b[i].open
    }
    fn v(&self, i: usize) -> f64 {
        self.b[i].volume
    }
    /// Simple mean of `f` over `[end + 1 − w, end]`.
    fn sma(&self, end: usize, w: usize, f: fn(&Ohlcv) -> f64) -> Option<f64> {
        (w > 0 && end + 1 >= w)
            .then(|| self.b[end + 1 - w..=end].iter().map(f).sum::<f64>() / w as f64)
    }
    fn sma_c(&self, end: usize, w: usize) -> Option<f64> {
        self.sma(end, w, |b| b.close)
    }
    /// EMA of the close at `end`, seeded with the first window's mean.
    fn ema_c(&self, end: usize, w: usize) -> Option<f64> {
        if w == 0 || end + 1 < w {
            return None;
        }
        let alpha = 2.0 / (w as f64 + 1.0);
        let mut e = self.b[..w].iter().map(|b| b.close).sum::<f64>() / w as f64;
        for i in w..=end {
            e += alpha * (self.c(i) - e);
        }
        Some(e)
    }
    /// Wilder ATR(14) at `end`.
    fn atr(&self, end: usize) -> Option<f64> {
        self.atr_n(end, 14)
    }
    /// Wilder ATR(`p`) at `end`, seeded with the first `p` true ranges' mean.
    fn atr_n(&self, end: usize, p: usize) -> Option<f64> {
        if p == 0 || end < p {
            return None;
        }
        let tr = |i: usize| {
            let pc = self.c(i - 1);
            (self.h(i) - self.l(i))
                .max((self.h(i) - pc).abs())
                .max((self.l(i) - pc).abs())
        };
        let mut a = (1..=p).map(tr).sum::<f64>() / p as f64;
        for i in p + 1..=end {
            a = (a * (p as f64 - 1.0) + tr(i)) / p as f64;
        }
        (a.is_finite() && a > 0.0).then_some(a)
    }
    /// Wilder RSI(p) of the close at `end`.
    fn rsi(&self, end: usize, p: usize) -> Option<f64> {
        if end < p {
            return None;
        }
        let d = |i: usize| self.c(i) - self.c(i - 1);
        let (mut g, mut l) = (0.0, 0.0);
        for i in 1..=p {
            let x = d(i);
            if x > 0.0 { g += x } else { l -= x }
        }
        g /= p as f64;
        l /= p as f64;
        for i in p + 1..=end {
            let x = d(i);
            g = (g * (p as f64 - 1.0) + x.max(0.0)) / p as f64;
            l = (l * (p as f64 - 1.0) + (-x).max(0.0)) / p as f64;
        }
        if l == 0.0 {
            return Some(100.0);
        }
        Some(100.0 - 100.0 / (1.0 + g / l))
    }
    fn max_h(&self, from: usize, to: usize) -> f64 {
        self.b[from..=to]
            .iter()
            .map(|b| b.high)
            .fold(f64::NEG_INFINITY, f64::max)
    }
    fn min_l(&self, from: usize, to: usize) -> f64 {
        self.b[from..=to]
            .iter()
            .map(|b| b.low)
            .fold(f64::INFINITY, f64::min)
    }
    /// The last bar in `[from, to]` whose high is exactly `level`: a detector's level found on
    /// the bar that printed it (geometry only).
    fn last_high_at(&self, from: usize, to: usize, level: f64) -> Option<usize> {
        (from..=to).rev().find(|&i| self.h(i) == level)
    }
    /// The last bar in `[from, to]` whose low is exactly `level` (geometry only).
    fn last_low_at(&self, from: usize, to: usize, level: f64) -> Option<usize> {
        (from..=to).rev().find(|&i| self.l(i) == level)
    }
}

/// Lighter uptrend for pullback setups: SMA50 over SMA200 and the close over SMA200.
fn uptrend(s: &S, t: usize) -> bool {
    match (s.sma_c(t, 50), s.sma_c(t, 200)) {
        (Some(m50), Some(m200)) => m50 > m200 && s.c(t) > m200,
        _ => false,
    }
}

/// The mirror of [`uptrend`] (D3, STR-31 §0): SMA50 under SMA200 and the close under SMA200.
fn downtrend(s: &S, t: usize) -> bool {
    match (s.sma_c(t, 50), s.sma_c(t, 200)) {
        (Some(m50), Some(m200)) => m50 < m200 && s.c(t) < m200,
        _ => false,
    }
}

/// The latest confirmed swing low strictly under `below` among the pivots of the last `look`
/// bars: its bar and its price. The zigzag runs over every bar before `t` (rule `.7`, review A
/// A1-3): run over the window alone it starts afresh at the window's first bar, which a 4 % rise
/// then "confirms" as a swing low that the whole series never had.
fn swing_low_under(s: &S, t: usize, below: f64, look: usize) -> Option<(usize, f64)> {
    let from = t.saturating_sub(look);
    let sw = pyf::detect_swings(&s.b[..t], &SwingParams::default());
    sw.iter()
        .rev()
        .filter(|w| w.kind == Kind::Low && w.idx >= from && w.price < below)
        .map(|w| (w.idx, w.price))
        .next()
}

struct Ctx {
    t: usize,
    c: f64,
    /// The judged bar's low (rule `.7`: a low at or under `H` invalidated the setup that day).
    l: f64,
    atr: f64,
    /// The pairs whose structure stood but a guard of [`Ctx::hit`] dropped ([`scan_misses`]).
    misses: std::cell::RefCell<Vec<SetupMiss>>,
}

/// A pair whose structure stood on the judged bar but [`Ctx::hit`] dropped it — the desk's
/// "nearest setup and the condition it missed" (SB-69, 정민님 2026-10-13 04:1x ③): its levels
/// and which guard dropped it ([`SetupMiss::reason`]).
#[derive(Clone, Debug, PartialEq)]
pub struct SetupMiss {
    /// Setup code.
    pub setup: &'static str,
    /// Its timing.
    pub timing: Timing,
    /// Entry line, invalidation line and hard stop it would have had.
    pub entry: f64,
    /// Invalidation line.
    pub invalidation: f64,
    /// Hard stop `X − H_ATR × ATR`.
    pub hard_stop: f64,
    /// Close and ATR(14) of the judged bar.
    pub close: f64,
    /// ATR(14) at the judged bar.
    pub atr: f64,
    /// `CLOSE_BELOW_X` (a close under `X` less the buffer), `LOW_AT_H` (the judged bar's low
    /// reached the hard stop, rule `.7`) or `BEYOND_CHASE_CAP` (a breakout line left behind
    /// beyond the setup's chase cap).
    pub reason: &'static str,
}

impl SetupMiss {
    /// `(close − entry) / ATR`, signed: how far the judged close is from the entry line.
    pub fn distance_atr(&self) -> f64 {
        (self.close - self.entry) / self.atr
    }
}

impl Ctx {
    /// A hit, or `None` when the levels break `H < X < E` or are not finite.
    #[allow(clippy::too_many_arguments)]
    fn hit(
        &self,
        setup: &'static str,
        archetype: Archetype,
        playbook: &'static str,
        timing: Timing,
        entry: f64,
        invalidation: f64,
        fired: bool,
    ) -> Option<SetupHit> {
        let hard_stop = invalidation - H_ATR * self.atr;
        if !(entry.is_finite()
            && invalidation.is_finite()
            && hard_stop > 0.0
            && invalidation < entry)
        {
            return None;
        }
        // Already invalidated on the judged bar: not a candidate — a close under `X`, or a low
        // that reached the hard stop (rule `.7`, review A A1-1: `setup_entry` never looks back
        // at the judged bar, and STRATEGY §4-1 has `H` touched before the entry void the setup).
        let miss = |reason: &'static str| SetupMiss {
            setup,
            timing,
            entry,
            invalidation,
            hard_stop,
            close: self.c,
            atr: self.atr,
            reason,
        };
        if self.c < invalidation * (1.0 - X_BUFFER) {
            self.misses.borrow_mut().push(miss("CLOSE_BELOW_X"));
            return None;
        }
        if self.l <= hard_stop {
            self.misses.borrow_mut().push(miss("LOW_AT_H"));
            return None;
        }
        let reach = within_reach(setup, timing, entry, invalidation, self.c, self.atr);
        // A confirming close (T3) is READY only inside the chase cap its next-session order is
        // placed under (rule `.4`); other fired signals stand.
        let ready = reach || (fired && timing != Timing::CloseConfirm);
        // A breakout line already left behind beyond the setup's chase cap is no longer its entry.
        if matches!(timing, Timing::LineCross | Timing::OpenRange)
            && chase_cap(setup).is_some_and(|cap| self.c > entry * (1.0 + cap))
        {
            self.misses.borrow_mut().push(miss("BEYOND_CHASE_CAP"));
            return None;
        }
        Some(SetupHit {
            setup,
            archetype,
            playbook,
            timing,
            entry,
            invalidation,
            hard_stop,
            atr: self.atr,
            close: self.c,
            fired,
            bucket: if ready { Bucket::Ready } else { Bucket::Watch },
        })
    }
}

// ── where the judge puts its hits ───────────────────────────────────────────

/// The hits alone ([`scan`]) or each with its geometry ([`scan_with_geometry`]); the geometry
/// closure runs only for the latter, so [`scan`] pays nothing for it.
trait Sink {
    fn emit(&mut self, hit: Option<SetupHit>, geometry: impl FnOnce(&SetupHit) -> SetupGeometry);
}

struct Hits(Vec<SetupHit>);

impl Sink for Hits {
    fn emit(&mut self, hit: Option<SetupHit>, _: impl FnOnce(&SetupHit) -> SetupGeometry) {
        self.0.extend(hit);
    }
}

struct WithGeometry(Vec<GeometryHit>);

/// A sink that keeps nothing ([`scan_misses`] reads the misses alone).
struct Discard;

impl Sink for Discard {
    fn emit(&mut self, _: Option<SetupHit>, _: impl FnOnce(&SetupHit) -> SetupGeometry) {}
}

impl Sink for WithGeometry {
    fn emit(&mut self, hit: Option<SetupHit>, geometry: impl FnOnce(&SetupHit) -> SetupGeometry) {
        if let Some(hit) = hit {
            let geometry = geometry(&hit);
            self.0.push(GeometryHit { hit, geometry });
        }
    }
}

/// Bars between the two anchors of an MA line (the average `MA_SPAN` bars before the judged one
/// and at it — a chord of the curve, both ends exact).
const MA_SPAN: usize = 5;

/// A8: the completed weeks its 30-week average needs four weeks back (the breakout week `w`, the
/// average at `w − 4` over 30 weeks).
const A8_MIN_WEEKS: usize = 34;

/// One hit's [`SetupGeometry`] under construction.
struct Geo {
    as_of: usize,
    lines: Vec<GeometryLine>,
    boxes: Vec<GeometryBox>,
    pivots: Vec<GeometryPivot>,
}

impl Geo {
    /// The hit's ENTRY line from `entry_at` and its INVALIDATION and HARD_STOP lines from `x_at`,
    /// horizontal to the judged bar `as_of` and extended right.
    fn new(h: &SetupHit, as_of: usize, entry_at: usize, x_at: usize) -> Geo {
        let ray = |role, at, level| GeometryLine {
            role,
            from: Anchor { at, level },
            to: Anchor { at: as_of, level },
            extend: true,
        };
        Geo {
            as_of,
            lines: vec![
                ray(LineRole::Entry, entry_at, h.entry),
                ray(LineRole::Invalidation, x_at, h.invalidation),
                ray(LineRole::HardStop, x_at, h.hard_stop),
            ],
            boxes: Vec::new(),
            pivots: Vec::new(),
        }
    }

    /// A line between two `(bar, level)` anchors, not extended.
    fn line(mut self, role: LineRole, from: (usize, f64), to: (usize, f64)) -> Geo {
        self.lines.push(GeometryLine {
            role,
            from: Anchor {
                at: from.0,
                level: from.1,
            },
            to: Anchor {
                at: to.0,
                level: to.1,
            },
            extend: false,
        });
        self
    }

    /// The MA line from `ma` at `MA_SPAN` bars before the judged bar to `now`, the value the
    /// setup read on the judged bar; none while `ma` is undefined back there.
    fn ma(self, ma: impl Fn(usize) -> Option<f64>, now: f64) -> Geo {
        let as_of = self.as_of;
        match as_of
            .checked_sub(MA_SPAN)
            .and_then(|at| ma(at).map(|level| (at, level)))
        {
            Some(back) => self.line(LineRole::Ma, back, (as_of, now)),
            None => self,
        }
    }

    fn rect(mut self, role: BoxRole, from_at: usize, to_at: usize, lo: f64, hi: f64) -> Geo {
        self.boxes.push(GeometryBox {
            role,
            from_at,
            to_at,
            lo,
            hi,
        });
        self
    }

    /// A pivot on bar `at`; nothing when the bar was not found.
    fn pivot(mut self, at: Option<usize>, price: f64, label: PivotLabel) -> Geo {
        if let Some(at) = at {
            self.pivots.push(GeometryPivot { at, price, label });
        }
        self
    }

    fn done(self) -> SetupGeometry {
        let start = self
            .lines
            .iter()
            .map(|l| l.from.at)
            .chain(self.boxes.iter().map(|b| b.from_at))
            .chain(self.pivots.iter().map(|p| p.at))
            .min()
            .unwrap_or(self.as_of);
        SetupGeometry {
            start,
            as_of: self.as_of,
            lines: self.lines,
            boxes: self.boxes,
            pivots: self.pivots,
        }
    }
}

/// Every setup holding on the last bar of `bars` (one scale, oldest first);
/// `days` = each bar's session date (`Date32`), for the weekly setup; `money_floor` = the market's
/// stated money floor in its currency (`close × volume` of C6's surge day — KR:
/// [`daily::KRW_MONEY_FLOOR`]); `None` = none stated, and C6 is not judged (rule `.4`, decision
/// D-5: no guessed conversion).
pub fn scan(bars: &[Bar], days: &[i32], money_floor: Option<f64>) -> Vec<SetupHit> {
    let mut sink = Hits(Vec::new());
    judge(bars, days, money_floor, &mut sink);
    sink.0
}

/// The pairs whose structure stood on the last bar but a guard dropped ([`SetupMiss`]), in the
/// judge's order — what [`scan`] judged and did not emit. Empty when the judge read nothing
/// (fewer than 60 bars, no ATR) or every structure that stood became a hit.
pub fn scan_misses(bars: &[Bar], days: &[i32], money_floor: Option<f64>) -> Vec<SetupMiss> {
    judge(bars, days, money_floor, &mut Discard)
}

/// [`scan`]'s hits, in its order, each with the geometry it was judged on (STR-31 §6).
///
/// Known limits (v1, accepted 2026-10-11):
///
/// * A2 and D1 boxes span the rectangle detector's whole window (`RECTANGLE_BASE_WINDOW`
///   bars): `RectangleFacts` reports the rails' extreme members, not their bars.
/// * MA lines are chords of the curve: the average `MA_SPAN` (5) bars before the judged bar and
///   at it, both values exact.
/// * A level a detector reports without its bar is anchored on the last bar of the detector's
///   window that printed it; an equal price elsewhere in that window is not told apart.
/// * D2 is drawn as its zone; the key level that made the zone a confluence is not drawn.
/// * D3's bucket is C4's reach (`within_reach` for T4): a close more than 0.25 ATR under the
///   zone top is WATCH, not READY.
///
/// Every geometry carries the ENTRY / INVALIDATION / HARD_STOP lines ([`SetupGeometry`]) plus:
///
/// | setup | E line from / X, H lines from | box | other lines, pivots |
/// |---|---|---|---|
/// | A1 | the 52-week-high bar / the base low (its zone's founding pivot, or its bar) | BASE: the 30 bars before the judged one | `HIGH_52W`, `BASE_LOW` |
/// | A2, D1 | the rectangle's window (`RECTANGLE_BASE_WINDOW` bars) | BOX: the rails' extreme members over that window | — |
/// | A3 cup | pivot / handle low | — | `PIVOT`, `HANDLE_LOW`, `CUP_LOW` |
/// | A3 VCP | pivot / the last contraction's low | BASE: the structure window | `PIVOT`, `BASE_LOW` |
/// | A3 double bottom | neckline / support | — | `NECKLINE`, `SUPPORT` |
/// | A3 flat, A4 | pivot / the base low | BASE | `PIVOT`, `BASE_LOW`, `PRIOR_LOW` |
/// | A5 (T2, T3) | flag high / flag low | FLAG | `FLAG_HIGH`, `FLAG_LOW`, `POLE_LOW` |
/// | A6, A7 | channel high / channel low | RANGE: the channel | `CHANNEL_HIGH`, `CHANNEL_LOW` |
/// | A8 | base high / the breakout week's last bar | BASE: the 25-week base | MA: the 30-week average 4 weeks apart; `BASE_HIGH` |
/// | A9 | the judged bar | — | UPPER, LOWER through the fitted swings, to the judged bar (E is the upper line one bar on); `SWING_HIGH`, `SWING_LOW` |
/// | B1 | channel high / base low | — | `PIVOT`, `BREAKOUT`, `BASE_LOW` |
/// | B2, C4, D2, D3 | the zone's founding pivot / the next support's founding pivot (the zone's own without one) | ZONE | the zone's member swings |
/// | C1 | the judged bar | — | MA: EMA20; `SIGNAL` |
/// | C2, C3 | the judged bar / the swing low | — | MA: the EMA / SMA50; `SWING_LOW` |
/// | C5 | the judged bar | — | `SWING_HIGH` (the pullback's high), `SIGNAL` |
/// | C6 | the nearest support zone's founding pivot / X's bar | ZONE: that support | `SURGE_DAY` |
/// | E1 | the tested support's founding pivot / the spring bar | — | `SUPPORT`, `SPRING_LOW` |
/// | E2 | support / breakdown low | — | `SUPPORT`, `BREAKDOWN` |
/// | E3 (T3, T6) | the judged bar / the 10-bar low | — | `RECLAIM_REF`, `RECENT_LOW` |
/// | E4 | the judged bar / the swing low | — | MA: SMA200; `SWING_LOW` |
/// | F1, F2 | the judged bar / the gap day | GAP | F2 MA: the EMA; `GAP_DAY` |
/// | F3 | the judged bar / the 2-bar low | GAP | `RECENT_LOW` |
///
/// A detector that reports a level but not its bar (A1's 52-week high, A3, E3) is anchored on the
/// last bar of the window it read whose high (low) equals that level exactly — a bar that printed
/// it; a level that is no bar's price (a rectangle rail mean, a moving average) starts at its
/// window or at the judged bar.
pub fn scan_with_geometry(
    bars: &[Bar],
    days: &[i32],
    money_floor: Option<f64>,
) -> Vec<GeometryHit> {
    let mut sink = WithGeometry(Vec::new());
    judge(bars, days, money_floor, &mut sink);
    sink.0
}

/// The judge behind [`scan`] and [`scan_with_geometry`]: every setup holding on the last bar.
fn judge<K: Sink>(
    bars: &[Bar],
    days: &[i32],
    money_floor: Option<f64>,
    sink: &mut K,
) -> Vec<SetupMiss> {
    if bars.len() < 60 || days.len() != bars.len() {
        return Vec::new();
    }
    let ohlcv = pyf::ohlcv_of(bars);
    let s = S { b: &ohlcv };
    let t = s.n() - 1;
    let Some(atr) = s.atr(t) else {
        return Vec::new();
    };
    let ctx = Ctx {
        t,
        c: s.c(t),
        l: s.l(t),
        atr,
        misses: std::cell::RefCell::new(Vec::new()),
    };
    // The zones the zone setups, the base lows (A1, A3 flat, A4) and C6 read (STR-24), nearest
    // support first.
    let zone_set = build_zones(bars, None, None).ok();
    let supports: Vec<&Zone> = zone_set.as_ref().map(ZoneSet::supports).unwrap_or_default();
    // The trend template (design §2-F1: `trend_template.rs`'s seven criteria), C2, C4 and C5's
    // trend filter.
    let template = trend_template(bars)
        .ok()
        .flatten()
        .is_some_and(|tt| tt.grade == TrendTemplateGrade::Pass);
    use Archetype as A;
    use Timing as T;

    // ── A. breakout ──
    if let Ok(Some(f)) = momentum_52w_facts(bars, None) {
        let e = to_f64(f.high_52w);
        if f.is_breakout || (f.near_high && f.tight_base) {
            // The 30-bar base before the judged bar; X = its base low.
            let base = t - 30;
            let (x, x_at) = base_low(&supports, &s, e, base, t - 1);
            sink.emit(
                ctx.hit(
                    "A1_52W_HIGH",
                    A::Breakout,
                    "S04",
                    T::LineCross,
                    e,
                    x,
                    f.is_breakout,
                ),
                |h| {
                    let window = Momentum52wParams::default().high_window;
                    let high_at = s.last_high_at(t.saturating_sub(window - 1), t - 1, e);
                    Geo::new(h, t, high_at.unwrap_or(base), x_at)
                        .rect(
                            BoxRole::Base,
                            base,
                            t - 1,
                            s.min_l(base, t - 1),
                            s.max_h(base, t - 1),
                        )
                        .pivot(high_at, e, PivotLabel::High52w)
                        .pivot(
                            s.last_low_at(x_at.min(base), t - 1, x),
                            x,
                            PivotLabel::BaseLow,
                        )
                        .done()
                },
            );
        }
    }
    let rect = rectangle_facts(bars, None).ok().flatten();
    if let Some(r) = &rect {
        let mean = |m: crate::structure::breakout::ExactMean| {
            m.sum_raw() as f64 / f64::from(m.count()) / 10f64.powi(i32::from(m.scale()))
        };
        let bottom = mean(r.box_bottom);
        // The box's edges are its rails' extreme members (the rails' means are their levels).
        let (top_high, bottom_low) = (to_f64(r.top_high), to_f64(r.bottom_low));
        // The box holds on every state: no reason but the breakout's own (trend, touches, width,
        // alternation).
        let boxed = r.reasons.iter().all(|&why| why == "no_breakout");
        // The rails' member swings are not reported: the box spans the window they were read from.
        let window = t.saturating_sub(RECTANGLE_BASE_WINDOW - 1);
        let boxed_geometry = |h: &SetupHit| {
            Geo::new(h, t, window, window)
                .rect(BoxRole::Box, window, t, bottom_low, top_high)
                .done()
        };
        if boxed
            && matches!(
                r.state,
                RectangleState::BrokeOut | RectangleState::AboveBox | RectangleState::NearTop
            )
        {
            sink.emit(
                ctx.hit(
                    "A2_BOX_BREAKOUT",
                    A::Breakout,
                    "S04",
                    T::LineCross,
                    top_high,
                    bottom_low,
                    ctx.c > top_high,
                ),
                boxed_geometry,
            );
        }
        // D1 box-bottom retest (Wyckoff's secondary test): the rails hold (the trend is the
        // breakout's condition, not the floor's), the close inside the box within READY_ATR over
        // the bottom rail, the last bars contracting; E = the bottom rail, X = its lowest member.
        let rails = r
            .reasons
            .iter()
            .all(|&why| why == "no_breakout" || why == "close_below_trend");
        if rails
            && r.state == RectangleState::InBox
            && ctx.c - bottom <= READY_ATR * atr
            && contracting(&s, t)
        {
            sink.emit(
                ctx.hit(
                    "D1_BOX_BOTTOM",
                    A::Support,
                    "S03s",
                    T::LimitAtLine,
                    bottom,
                    bottom_low,
                    false,
                ),
                boxed_geometry,
            );
        }
    }
    // A3 bases, rule `.6` (STR-32 WP3b, `patterns::bases_v2`): from the ATR zigzag's swings, the
    // trend template gating VCP, cup and flat, the double bottom an O'Neil base in an uptrend.
    let structure = &ohlcv[..t];
    let mut a3 = |name: &'static str, base: &bases_v2::Base| {
        sink.emit(
            ctx.hit(
                name,
                A::Breakout,
                "S04",
                T::LineCross,
                base.pivot,
                base.invalidation,
                ctx.c > base.pivot,
            ),
            |h| {
                let mut geo = Geo::new(h, t, base.pivot_at, base.invalidation_at)
                    .rect(
                        BoxRole::Base,
                        base.start_at,
                        t - 1,
                        s.min_l(base.start_at, t - 1),
                        s.max_h(base.start_at, t - 1),
                    )
                    .pivot(Some(base.pivot_at), base.pivot, PivotLabel::Pivot);
                geo = match (name, base.low) {
                    ("A3_CUP_HANDLE", Some((low, at))) => geo
                        .pivot(
                            Some(base.invalidation_at),
                            base.invalidation,
                            PivotLabel::HandleLow,
                        )
                        .pivot(Some(at), low, PivotLabel::CupLow),
                    ("A3_DOUBLE_BOTTOM", Some((low, at))) => {
                        geo.pivot(Some(at), low, PivotLabel::Support).pivot(
                            Some(base.invalidation_at),
                            base.invalidation,
                            PivotLabel::BaseLow,
                        )
                    }
                    _ => geo.pivot(
                        Some(base.invalidation_at),
                        base.invalidation,
                        PivotLabel::BaseLow,
                    ),
                };
                geo.done()
            },
        );
    };
    if template {
        if let Ok(base) = bases_v2::cup_with_handle(structure) {
            a3("A3_CUP_HANDLE", &base);
        }
        if let Ok(base) = bases_v2::vcp(structure) {
            a3("A3_VCP", &base);
        }
        if let Ok(base) = bases_v2::flat_base(structure) {
            a3("A3_FLAT_BASE", &base);
        }
    }
    if let Ok(base) = bases_v2::double_bottom(structure, &bases_v2::judged_closes(&ohlcv[..=t])) {
        a3("A3_DOUBLE_BOTTOM", &base);
    }
    // A4 tight consolidation after a ≥ 30 % move (Qullamaggie): the 10 bars before the judged one,
    // higher lows and a tightening range (the last 5 bars' range under the first 5's), over EMA20;
    // X = the consolidation's base low.
    if t >= 75 {
        let (from, to) = (t - 10, t - 1);
        let range = |a: usize, b: usize| s.max_h(a, b) - s.min_l(a, b);
        let moved = s.c(t - 11) >= 1.30 * s.min_l(t - 74, t - 11);
        let tightening = range(t - 5, t - 1) < range(t - 10, t - 6);
        let higher_lows = s.min_l(t - 5, t - 1) > s.min_l(t - 10, t - 6);
        let over = s.ema_c(t, 20).is_some_and(|e| ctx.c > e);
        if moved && tightening && higher_lows && over {
            let e = s.max_h(from, to);
            let (x, x_at) = base_low(&supports, &s, e, from, to);
            sink.emit(
                ctx.hit(
                    "A4_TIGHT_AFTER_MOVE",
                    A::Breakout,
                    "S04",
                    T::LineCross,
                    e,
                    x,
                    ctx.c > e,
                ),
                |h| {
                    let pivot_at = s.last_high_at(from, to, e);
                    let move_low = s.min_l(t - 74, t - 11);
                    let move_at = s.last_low_at(t - 74, t - 11, move_low);
                    Geo::new(h, t, pivot_at.unwrap_or(from), x_at)
                        .rect(BoxRole::Base, from, to, s.min_l(from, to), e)
                        .pivot(pivot_at, e, PivotLabel::Pivot)
                        .pivot(s.last_low_at(x_at.min(from), to, x), x, PivotLabel::BaseLow)
                        .pivot(move_at, move_low, PivotLabel::PriorLow)
                        .done()
                },
            );
        }
    }
    // A5 high tight flag: the pole's top = the highest high of the 42 bars before the judged one,
    // ≥ 1.9 × the lowest low before it; the flag = the bars after it up to the judged one's eve
    // (≥ 3), ≤ 25 % deep.
    if t >= 43 {
        let from = t - 42;
        let (mut hi_i, mut hi) = (from, f64::NEG_INFINITY);
        for i in from..t {
            if s.h(i) > hi {
                (hi_i, hi) = (i, s.h(i));
            }
        }
        if hi_i + 4 <= t && hi_i > from {
            let pole_low = s.min_l(from, hi_i - 1);
            let flag_low = s.min_l(hi_i + 1, t - 1);
            if hi >= 1.9 * pole_low && flag_low >= 0.75 * hi {
                let flag_geometry = |h: &SetupHit| {
                    let low_at = s.last_low_at(hi_i + 1, t - 1, flag_low);
                    let pole_at = s.last_low_at(from, hi_i - 1, pole_low);
                    Geo::new(h, t, hi_i, low_at.unwrap_or(hi_i))
                        .rect(BoxRole::Flag, hi_i, t - 1, flag_low, hi)
                        .pivot(Some(hi_i), hi, PivotLabel::FlagHigh)
                        .pivot(low_at, flag_low, PivotLabel::FlagLow)
                        .pivot(pole_at, pole_low, PivotLabel::PoleLow)
                        .done()
                };
                // The design lists T2 and T3 for A5: both are measured, one row each.
                sink.emit(
                    ctx.hit(
                        "A5_HIGH_TIGHT_FLAG",
                        A::Breakout,
                        "S04",
                        T::LineCross,
                        hi,
                        flag_low,
                        ctx.c > hi,
                    ),
                    flag_geometry,
                );
                sink.emit(
                    ctx.hit(
                        "A5_HIGH_TIGHT_FLAG",
                        A::Breakout,
                        "S04",
                        T::CloseConfirm,
                        hi,
                        flag_low,
                        ctx.c > hi,
                    ),
                    flag_geometry,
                );
            }
        }
    }
    // A6 / A7 Donchian 20 / 55 (the turtles' S1 / S2): X = the exit channel's low.
    for (code, w, xw) in [
        ("A6_DONCHIAN_20", 20usize, 10usize),
        ("A7_DONCHIAN_55", 55, 20),
    ] {
        if t > w + 1 {
            let e = s.max_h(t - w, t - 1);
            let x = s.min_l(t - xw, t - 1);
            // Fresh only: yesterday's close was still inside yesterday's channel (a lane making a
            // new high every day is already in its trend, not a new candidate).
            let was_inside = s.c(t - 1) <= s.max_h(t - 1 - w, t - 2);
            // Watched only while the line is within 1 ATR (every lane has a channel high above it).
            let near = ctx.c <= e && e - ctx.c <= atr;
            // S1 skips the breakout after a winning one (S2 never skips).
            let skipped = w == 20 && last_s1_breakout_won(&s, t);
            if !skipped && (near || (ctx.c > e && was_inside)) {
                sink.emit(
                    ctx.hit(code, A::Breakout, "S04", T::LineCross, e, x, ctx.c > e),
                    |h| {
                        let high_at = s.last_high_at(t - w, t - 1, e);
                        let low_at = s.last_low_at(t - xw, t - 1, x);
                        Geo::new(h, t, high_at.unwrap_or(t - w), low_at.unwrap_or(t - xw))
                            .rect(BoxRole::Range, t - w, t - 1, s.min_l(t - w, t - 1), e)
                            .pivot(high_at, e, PivotLabel::ChannelHigh)
                            .pivot(low_at, x, PivotLabel::ChannelLow)
                            .done()
                    },
                );
            }
        }
    }
    // A8 Weinstein stage 2 on the completed weekly bars.
    weekly_stage2(&s, days, &ctx, sink);
    // A9 converging two-line pattern (relaxed geometry).
    converging_lines(&s, &ctx, sink);

    // ── B. breakout retest ──
    // B1: the first fresh 55-bar breakout close of the last 10 bars (its bar before not one), the
    // close back within ±3 % of the level it broke on lighter volume.
    if t >= 70 {
        let fresh =
            |k: usize| s.c(k) > s.max_h(k - 55, k - 1) && s.c(k - 1) <= s.max_h(k - 56, k - 2);
        if let Some(k) = (t - 10..t).find(|&k| fresh(k)) {
            let level = s.max_h(k - 55, k - 1);
            let near = (ctx.c - level).abs() <= 0.03 * level;
            let lighter = s.sma(t, 3, |b| b.volume).is_some_and(|v| v < s.v(k));
            if near && lighter {
                let x = s.min_l(k - 20, k - 1);
                sink.emit(
                    ctx.hit(
                        "B1_PIVOT_RETEST",
                        A::Retest,
                        "S04",
                        T::LimitAtLine,
                        level,
                        x,
                        false,
                    ),
                    |h| {
                        let pivot_at = s.last_high_at(k - 55, k - 1, level);
                        let low_at = s.last_low_at(k - 20, k - 1, x);
                        Geo::new(h, t, pivot_at.unwrap_or(k - 55), low_at.unwrap_or(k - 20))
                            .pivot(pivot_at, level, PivotLabel::Pivot)
                            .pivot(Some(k), s.c(k), PivotLabel::Breakout)
                            .pivot(low_at, x, PivotLabel::BaseLow)
                            .done()
                    },
                );
            }
        }
    }
    // The zone setups: the nearest support zone the close sits in or within READY_ATR above; E =
    // its top, X = the next valid support zone's bottom under it (STR-24, decision D-2) while the
    // package's planned stop on it fits the cap, else its own bottom (rule `.5`, `zone_x`).
    for &z in &supports {
        let (lo, hi) = (to_f64(z.lo), to_f64(z.hi));
        if !(ctx.c >= lo && ctx.c - hi <= READY_ATR * atr) {
            continue;
        }
        let (x, below) = zone_x(hi, z, next_support_below(&supports, z), atr);
        let geometry = |h: &SetupHit| zone_geometry(h, z, below, t);
        if z.state == ZoneState::Flipped {
            // B2: resistance turned support.
            sink.emit(
                ctx.hit(
                    "B2_FLIP_RETEST",
                    A::Retest,
                    "S04",
                    T::LimitAtLine,
                    hi,
                    x,
                    false,
                ),
                geometry,
            );
        } else {
            // D2: confluence (≥ 2 source families) — the whipsaw band scaled into, in the pullback
            // uptrend; the zone's families with the support key levels attached (`d2_confluent`).
            if uptrend(&s, t) && d2_confluent(bars, days, z) {
                sink.emit(
                    ctx.hit(
                        "D2_CONFLUENCE_ZONE",
                        A::Support,
                        "S03s",
                        T::LimitAtLine,
                        hi,
                        x,
                        false,
                    ),
                    geometry,
                );
            }
            // C4: nearest support zone in the trend template, three tranches from its top.
            if template {
                sink.emit(
                    ctx.hit(
                        "C4_SUPPORT_ZONE",
                        A::Pullback,
                        "S03s",
                        T::LimitAtLine,
                        hi,
                        x,
                        false,
                    ),
                    geometry,
                );
            }
        }
        break; // nearest qualifying support only
    }

    // ── C. pullback in an uptrend ──
    let up = uptrend(&s, t);
    // C1 Holy Grail: ADX(14) > 30 and rising where the pullback started (the highest high of the
    // 10 bars before the judged one), the low touches EMA20 → buy-stop over the bar's high.
    if up && t > 30 {
        let p = s
            .last_high_at(t - 10, t - 1, s.max_h(t - 10, t - 1))
            .unwrap_or(t - 1);
        let adx_at = |end: usize| adx(&bars[..=end], 14).ok().flatten();
        if let (Some(a), Some(before), Some(e20)) = (adx_at(p), adx_at(p - 1), s.ema_c(t, 20))
            && a > 30.0
            && a > before
            && s.l(t) <= e20
            && ctx.c >= e20 - 0.25 * atr
        {
            sink.emit(
                ctx.hit(
                    "C1_HOLY_GRAIL",
                    A::Pullback,
                    "S06",
                    T::SignalBar,
                    s.h(t),
                    s.l(t),
                    true,
                ),
                |h| {
                    Geo::new(h, t, t, t)
                        .ma(|i| s.ema_c(i, 20), e20)
                        .pivot(Some(t), s.h(t), PivotLabel::Signal)
                        .done()
                },
            );
        }
    }
    // C2 EMA10/21 surfing pullback in the trend template, met before the touch (decision D-1 (A)):
    // the low still over the EMA, the close within 1 ATR of it — the limit at the EMA takes the
    // first touch.
    if template {
        for (code_w, w) in [(10usize, 10usize), (21, 21)] {
            let Some(e) = s.ema_c(t, w) else { continue };
            if s.l(t) > e && ctx.c - e <= atr {
                if let Some((x_at, x)) = swing_low_under(&s, t, e, 60) {
                    let code = if code_w == 10 {
                        "C2_EMA10_PULLBACK"
                    } else {
                        "C2_EMA21_PULLBACK"
                    };
                    sink.emit(
                        ctx.hit(code, A::Pullback, "S03s", T::LimitAtLine, e, x, false),
                        |h| {
                            Geo::new(h, t, t, x_at)
                                .ma(|i| s.ema_c(i, w), e)
                                .pivot(Some(x_at), x, PivotLabel::SwingLow)
                                .done()
                        },
                    );
                }
                break;
            }
        }
    }
    // C3 first SMA50 touch after a 55-bar breakout within 60 bars, met before the touch (decision
    // D-1 (A)): the last 20 lows over the average, the judged low still over it and the close
    // within 1 ATR of it.
    if up
        && t >= 120
        && let Some(m50) = s.sma_c(t, 50)
    {
        let broke = (t - 60..t).any(|k| s.c(k) > s.max_h(k - 55, k - 1));
        let first = (t - 20..t).all(|i| s.sma_c(i, 50).is_some_and(|m| s.l(i) > m));
        if broke
            && first
            && s.l(t) > m50
            && ctx.c - m50 <= atr
            && let Some((x_at, x)) = swing_low_under(&s, t, m50, 120)
        {
            sink.emit(
                ctx.hit(
                    "C3_SMA50_FIRST_TOUCH",
                    A::Pullback,
                    "S03s",
                    T::LimitAtLine,
                    m50,
                    x,
                    false,
                ),
                |h| {
                    Geo::new(h, t, t, x_at)
                        .ma(|i| s.sma_c(i, 50), m50)
                        .pivot(Some(x_at), x, PivotLabel::SwingLow)
                        .done()
                },
            );
        }
    }
    // C5 daily H2 (Brooks) in the trend template: a pullback from the highest high of the 20 bars
    // before the judged one with exactly one attempt up behind it (H1: a run of bars each over the
    // bar before), the judged bar a lower-high bar of the second leg — the H2 signal bar.
    if template && t > 20 {
        let p = s
            .last_high_at(t - 20, t - 1, s.max_h(t - 20, t - 1))
            .unwrap_or(t - 1);
        let up_bar = |i: usize| s.h(i) > s.h(i - 1);
        let attempts = (p + 1..t)
            .filter(|&i| up_bar(i) && (i == p + 1 || !up_bar(i - 1)))
            .count();
        if p + 2 <= t && attempts == 1 && !up_bar(t) {
            sink.emit(
                ctx.hit(
                    "C5_H2_PULLBACK",
                    A::Pullback,
                    "S03s",
                    T::SignalBar,
                    s.h(t),
                    s.l(t),
                    true,
                ),
                |h| {
                    Geo::new(h, t, t, t)
                        .pivot(Some(p), s.h(p), PivotLabel::SwingHigh)
                        .pivot(Some(t), s.h(t), PivotLabel::Signal)
                        .done()
                },
            );
        }
    }
    // C6 pullback after a money surge (S06): the surge day over the market's money floor (no floor
    // stated, no C6 — decision D-5); E = the nearest support zone's top, X = the deeper of its
    // bottom and the last confirmed swing low under E.
    if let Some(floor) = money_floor
        && let Some(daily::Outcome::Decided(m)) =
            daily::detect_momentum_pullback(&ohlcv, Some(floor))
        && m.is_pullback
        && let Some(&z) = supports.first()
    {
        let (e, lo) = (to_f64(z.hi), to_f64(z.lo));
        let (x, x_at) = match swing_low_under(&s, t, e, 60) {
            Some((at, low)) if low < lo => (low, at),
            _ => (lo, z.created_idx),
        };
        sink.emit(
            ctx.hit(
                "C6_SURGE_PULLBACK",
                A::Pullback,
                "S06",
                T::LimitAtLine,
                e,
                x,
                false,
            ),
            |h| {
                Geo::new(h, t, z.created_idx, x_at)
                    .rect(BoxRole::Zone, z.created_idx, t, lo, e)
                    .pivot(m.surge_idx, m.surge_low, PivotLabel::SurgeDay)
                    .done()
            },
        );
    }

    // ── E. reversal ──
    // E1 Wyckoff spring: a low under a tested support's bottom, the close back over it within 2
    // bars ([`spring`]); E = the bottom, X = the spring's low.
    if let Some((support, spring_at, spring_low, zone_at)) = spring(bars, &s, t) {
        sink.emit(
            ctx.hit(
                "E1_SPRING",
                A::Reversal,
                "S10",
                T::CloseConfirm,
                support,
                spring_low,
                ctx.c >= support,
            ),
            |h| {
                Geo::new(h, t, zone_at, spring_at)
                    .pivot(
                        s.last_low_at(zone_at, zone_at, support),
                        support,
                        PivotLabel::Support,
                    )
                    .pivot(
                        s.last_low_at(spring_at, t, spring_low),
                        spring_low,
                        PivotLabel::SpringLow,
                    )
                    .done()
            },
        );
    }
    // E2 failed breakdown (Turtle Soup): a low under the prior 20-bar low — printed at least 4 bars
    // before — within the last 2 bars, today's close back over it.
    if t > 25 {
        for k in [t - 1, t] {
            let support = s.min_l(k - 20, k - 1);
            let printed = s.last_low_at(k - 20, k - 1, support).unwrap_or(k - 1);
            if s.l(k) < support && ctx.c > support && k - printed >= 4 {
                let x = s.min_l(k, t);
                sink.emit(
                    ctx.hit(
                        "E2_FAILED_BREAKDOWN",
                        A::Reversal,
                        "S10",
                        T::CloseConfirm,
                        support,
                        x,
                        true,
                    ),
                    |h| {
                        let low_at = s.last_low_at(k, t, x);
                        Geo::new(h, t, printed, low_at.unwrap_or(k))
                            .pivot(Some(printed), support, PivotLabel::Support)
                            .pivot(low_at, x, PivotLabel::Breakdown)
                            .done()
                    },
                );
                break;
            }
        }
    }
    // E3: the CRR engine with the trend reading its contract names (`daily::detect_crr`:
    // `trend_down` = the instrument's `trend_state` is DOWNTREND), read on the bar before the
    // reclaim — the reclaim's own close must not undo the downtrend it reclaims in.
    let trend_down = trend_state(&bars[..t])
        .ok()
        .flatten()
        .map(|state| state == TrendState::Downtrend);
    if let Some(cr) = daily::detect_crr(&ohlcv, trend_down)
        && cr.is_crr
    {
        let x = s.min_l(t.saturating_sub(9), t);
        let crr_geometry = |h: &SetupHit| {
            let recent = t.saturating_sub(9);
            let low_at = s.last_low_at(recent, t, x);
            let reclaim_at = s.last_low_at(t.saturating_sub(20), t - 1, cr.reclaim_ref);
            Geo::new(h, t, t, low_at.unwrap_or(recent))
                .pivot(reclaim_at, cr.reclaim_ref, PivotLabel::ReclaimRef)
                .pivot(low_at, x, PivotLabel::RecentLow)
                .done()
        };
        // The design lists T3 and T6 for E3: both are measured, one row each.
        sink.emit(
            ctx.hit(
                "E3_CRR_RECLAIM",
                A::Reversal,
                "S09",
                T::CloseConfirm,
                cr.reclaim_ref.max(ctx.c),
                x,
                ctx.c >= cr.reclaim_ref,
            ),
            crr_geometry,
        );
        sink.emit(
            ctx.hit(
                "E3_CRR_RECLAIM",
                A::Reversal,
                "S09",
                T::AtClose,
                ctx.c,
                x,
                true,
            ),
            crr_geometry,
        );
    }
    // E4 RSI(2) < 10 over SMA200 (Connors): fill at the close; X = the last confirmed swing low
    // under the close (the design's; without one, no scenario).
    if let (Some(r2), Some(m200)) = (s.rsi(t, 2), s.sma_c(t, 200))
        && r2 < 10.0
        && ctx.c > m200
        && let Some((x_at, x)) = swing_low_under(&s, t, ctx.c, 60)
    {
        sink.emit(
            ctx.hit(
                "E4_RSI2_OVERSOLD",
                A::Reversal,
                "S09",
                T::AtClose,
                ctx.c,
                x,
                true,
            ),
            |h| {
                Geo::new(h, t, t, x_at)
                    .ma(|i| s.sma_c(i, 200), m200)
                    .pivot(Some(x_at), x, PivotLabel::SwingLow)
                    .done()
            },
        );
    }

    // ── F. event / gap ──
    let ep = |k: usize| -> bool {
        k >= 63
            && s.o(k) >= 1.10 * s.c(k - 1)
            && s.sma(k - 1, 20, |b| b.volume)
                .is_some_and(|v| v > 0.0 && s.v(k) >= 3.0 * v)
            && s.c(k - 1) <= 1.30 * s.c(k - 63)
    };
    if ep(t) {
        sink.emit(
            ctx.hit(
                "F1_EPISODIC_PIVOT",
                A::Event,
                "S08",
                T::OpenRange,
                s.h(t),
                s.l(t),
                true,
            ),
            |h| {
                Geo::new(h, t, t, t)
                    .rect(BoxRole::Gap, t - 1, t, s.c(t - 1), s.o(t))
                    .pivot(Some(t), s.l(t), PivotLabel::GapDay)
                    .done()
            },
        );
    }
    // F2 the first EMA10/20 pullback after an episodic pivot within 20 bars, met before the touch
    // (decision D-1 (A)): the line itself untouched since the gap day, the judged low still over it
    // and the close within 1 ATR of it.
    if t > 21
        && let Some(k) = (t - 20..t).rev().find(|&k| ep(k))
    {
        for w in [10usize, 20] {
            let Some(e) = s.ema_c(t, w) else { continue };
            let untouched = (k + 1..=t).all(|i| s.ema_c(i, w).is_some_and(|ei| s.l(i) > ei));
            if untouched && ctx.c - e <= atr {
                sink.emit(
                    ctx.hit(
                        "F2_POST_GAP_PULLBACK",
                        A::Event,
                        "S08",
                        T::LimitAtLine,
                        e,
                        s.l(k),
                        false,
                    ),
                    |h| {
                        Geo::new(h, t, t, k)
                            .rect(BoxRole::Gap, k - 1, k, s.c(k - 1), s.o(k))
                            .ma(|i| s.ema_c(i, w), e)
                            .pivot(Some(k), s.l(k), PivotLabel::GapDay)
                            .done()
                    },
                );
                break;
            }
        }
    }
    // F3 gap-down reclaim (Larry Williams' "Oops"): the engine's day, opened under the prior low and
    // closed back at or over it.
    if daily::detect_gapdown_reclaim(&ohlcv) == Some(true)
        && s.o(t) < s.l(t - 1)
        && ctx.c >= s.l(t - 1)
    {
        let x = s.min_l(t - 1, t);
        sink.emit(
            ctx.hit(
                "F3_GAPDOWN_RECLAIM",
                A::Event,
                "S07",
                T::AtClose,
                ctx.c,
                x,
                true,
            ),
            |h| {
                let recent = t - 1;
                let low_at = s.last_low_at(recent, t, x);
                Geo::new(h, t, t, low_at.unwrap_or(recent))
                    .rect(BoxRole::Gap, recent, t, s.o(t), s.c(recent))
                    .pivot(low_at, x, PivotLabel::RecentLow)
                    .done()
            },
        );
    }

    // ── D3. downtrend support ladder (STR-31 §0) ──
    // In a downtrend (the mirror of the pullback uptrend), the nearest ACTIVE support zone touched
    // at least twice whose box the close sits in or within READY_ATR above (C4's proximity rule):
    // E = its top, X = the next valid support zone's bottom under it while the planned stop on it
    // fits the package's cap, else its own (decision D-2, rule `.5`, `zone_x`). The ladder under E
    // is the strategy's, not this judge's.
    if downtrend(&s, t)
        && let Some(&z) = supports.iter().find(|z| {
            let (lo, hi) = (to_f64(z.lo), to_f64(z.hi));
            z.state == ZoneState::Active
                && z.touches >= 2
                && ctx.c >= lo
                && ctx.c - hi <= READY_ATR * atr
        })
    {
        let (x, below) = zone_x(to_f64(z.hi), z, next_support_below(&supports, z), atr);
        sink.emit(
            ctx.hit(
                "D3_DOWNTREND_SUPPORT_LADDER",
                A::Support,
                "S09",
                T::LimitAtLine,
                to_f64(z.hi),
                x,
                false,
            ),
            |h| zone_geometry(h, z, below, t),
        );
    }
    ctx.misses.into_inner()
}

/// The base low of A1, A3 flat and A4 (the design's "base low", read through STRATEGY §4-1's S04
/// row: "the broken-out base zone's bottom — the nearest support zone's bottom"): the bottom of the
/// nearest support zone under `e` with a member pivot in `[from, to]`, else the lowest low of
/// `[from, to]`; with the bar its X lines start on (the zone's founding pivot, or that low's bar).
fn base_low(supports: &[&Zone], s: &S, e: f64, from: usize, to: usize) -> (f64, usize) {
    match supports
        .iter()
        .find(|z| to_f64(z.hi) < e && z.pivots.iter().any(|p| (from..=to).contains(&p.idx)))
    {
        Some(z) => (to_f64(z.lo), z.created_idx),
        None => {
            let x = s.min_l(from, to);
            (x, s.last_low_at(from, to, x).unwrap_or(from))
        }
    }
}

/// The next valid support under `zone` (STR-24; the zone setups' X, decision D-2): the nearest
/// support zone wholly under its bottom — `ZoneSet::supports_below(zone.lo)`'s first — out of
/// `supports`, nearest first.
fn next_support_below<'z>(supports: &[&'z Zone], zone: &Zone) -> Option<&'z Zone> {
    supports
        .iter()
        .copied()
        .find(|z| z.hi.raw() < zone.lo.raw())
}

/// A zone setup's `X` and the zone its line starts at (rule `.5`; decision D-2 as amended
/// 2026-10-12, `docs/research/2026-10-11-setup-logic-audit/rule-4-definitions.md`): the bottom of
/// the next valid support under the entry zone (`below`) while the stop the setup factory plans
/// on it fits the package's cap — `E − (X − cushion × ATR) ≤ cap × E`, the factory's
/// `STOP_TOO_WIDE` test in floating point, on [`ZONE_STOP_WIDTH_CAP_PPM`] and
/// [`ZONE_HARD_STOP_CUSHION_ATR_PPM`] — else the entry zone's own bottom (rule `.3`'s `X`), which
/// is also `X` with no support under it; `None` = the entry zone's own line. The factory rounds
/// `E`, `X` and `H` onto the tick grid (`H` and `X` down), so its width can exceed this one by a
/// couple of ticks: a next support inside the cap by less than that is kept here and still
/// refused there. The own bottom is published even when it is outside the cap too — the factory
/// then refuses it as before.
fn zone_x<'z>(e: f64, zone: &Zone, below: Option<&'z Zone>, atr: f64) -> (f64, Option<&'z Zone>) {
    let own = to_f64(zone.lo);
    let Some(next) = below else {
        return (own, None);
    };
    let x = to_f64(next.lo);
    let h = x - f64::from(ZONE_HARD_STOP_CUSHION_ATR_PPM) / 1e6 * atr;
    if (e - h) * 1e6 <= f64::from(ZONE_STOP_WIDTH_CAP_PPM) * e {
        (x, Some(next))
    } else {
        (own, None)
    }
}

/// D1's contraction (the design's "falling range and volume", Wyckoff's secondary test): the last
/// 3 bars' mean range and mean volume both under the 20 bars' before them.
fn contracting(s: &S, t: usize) -> bool {
    if t < 22 {
        return false;
    }
    let mean = |from: usize, to: usize, f: &dyn Fn(usize) -> f64| {
        (from..=to).map(f).sum::<f64>() / (to + 1 - from) as f64
    };
    let range = |i: usize| s.h(i) - s.l(i);
    let volume = |i: usize| s.v(i);
    mean(t - 2, t, &range) < mean(t - 22, t - 3, &range)
        && mean(t - 2, t, &volume) < mean(t - 22, t - 3, &volume)
}

/// The turtles' S1 filter (A6): whether the latest fresh 20-day breakout before `t` — a close over
/// the 20 bars before it, its bar before not one — was a winner by the original rules, replayed on
/// the bars before `t` only: entry at its channel high, stop 2N under it (N = the Wilder ATR(20) of
/// the bars before it), exit on a new 10-day low, whichever level the price meets first. A trade
/// still open, or one the bars cannot replay, is no winner.
fn last_s1_breakout_won(s: &S, t: usize) -> bool {
    const W: usize = 20;
    const EXIT: usize = 10;
    let fresh =
        |k: usize| s.c(k) > s.max_h(k - W, k - 1) && s.c(k - 1) <= s.max_h(k - 1 - W, k - 2);
    let Some(k) = (W + 2..t).rev().find(|&k| fresh(k)) else {
        return false;
    };
    let entry = s.max_h(k - W, k - 1);
    let Some(n) = s.atr_n(k - 1, W) else {
        return false;
    };
    let stop = entry - 2.0 * n;
    for j in k + 1..t {
        let exit = s.min_l(j - EXIT, j - 1);
        // Falling through both, the higher level is met first.
        if exit >= stop {
            if s.l(j) < exit {
                return exit > entry;
            }
        } else if s.l(j) <= stop {
            return false;
        }
    }
    false
}

/// E1's spring (Wyckoff): the latest bar `i` of the last 5 whose low pierces the bottom of the
/// nearest tested support — `ACTIVE` and touched at least twice as of the bar before those 5 (the
/// range a spring tests is older than the spring) — after a close at or over that bottom on the bar
/// before `i`, and a close back at or over it by `i + 2`: `(the bottom, i, the spring's low, the
/// zone's founding pivot)`. Volume gates nothing (a light spring is the strongest).
fn spring(bars: &[Bar], s: &S, t: usize) -> Option<(f64, usize, f64, usize)> {
    let before = t.checked_sub(5)?;
    let zones = build_zones(&bars[..=before], None, None).ok()?;
    let floors: Vec<&Zone> = zones
        .supports()
        .into_iter()
        .filter(|z| z.state == ZoneState::Active && z.touches >= 2)
        .collect();
    for i in (before + 1..=t).rev() {
        let Some(z) = floors
            .iter()
            .find(|z| s.c(i - 1) >= to_f64(z.lo) && s.l(i) < to_f64(z.lo))
        else {
            continue;
        };
        let lo = to_f64(z.lo);
        if !(i..=(i + 2).min(t)).any(|r| s.c(r) >= lo) {
            continue;
        }
        // The spring's low: the lowest from the penetration through the judged bar — a low after
        // the recovery is under the spring too (rule `.7`, review A A1-2).
        return Some((lo, i, s.min_l(i, t), z.created_idx));
    }
    None
}

/// A8 (Weinstein): the stage-2 breakout on the completed Monday-based weeks of `days`
/// ([`completed_week_spans`]: not the judged bar's week, not a first week the window starts inside
/// — a close on a weekday is not a weekly close).
fn weekly_stage2<K: Sink>(s: &S, days: &[i32], ctx: &Ctx, sink: &mut K) {
    // (high, low, close, volume, first daily bar, last daily bar)
    let weeks: Vec<(f64, f64, f64, f64, usize, usize)> = completed_week_spans(days)
        .into_iter()
        .map(|(first, last)| {
            (
                s.max_h(first, last),
                s.min_l(first, last),
                s.c(last),
                (first..=last).map(|i| s.v(i)).sum(),
                first,
                last,
            )
        })
        .collect();
    let n = weeks.len();
    if n < A8_MIN_WEEKS {
        return;
    }
    // The last completed week.
    let w = n - 1;
    let ma = |end: usize| weeks[end + 1 - 30..=end].iter().map(|wk| wk.2).sum::<f64>() / 30.0;
    let (m, m_prev) = (ma(w), ma(w - 4));
    let close = weeks[w].2;
    if !(close > m && m > m_prev) {
        return;
    }
    // The base = the 25 weeks before the last two, so the week before `w` can be judged against it.
    let base_hi = weeks[w - 26..=w - 2]
        .iter()
        .map(|wk| wk.0)
        .fold(f64::NEG_INFINITY, f64::max);
    // A breakout counts in the week it crosses; a stock already past the base is not this setup.
    let crossed = close > base_hi;
    if crossed && weeks[w - 1].2 > base_hi {
        return;
    }
    if crossed {
        // The breakout week on at least twice the 4 weeks' mean volume before it.
        let mean4 = weeks[w - 4..w].iter().map(|wk| wk.3).sum::<f64>() / 4.0;
        if weeks[w].3 < 2.0 * mean4 {
            return;
        }
    } else if base_hi - close > 3.0 * ctx.atr {
        // Approaching: within 3 daily ATR under the base high.
        return;
    }
    sink.emit(
        ctx.hit(
            "A8_STAGE2_WEEKLY",
            Archetype::Breakout,
            "S04",
            Timing::CloseConfirm,
            base_hi,
            m,
            crossed,
        ),
        |h| {
            let t = ctx.t;
            let (base_from, base_to) = (weeks[w - 26].4, weeks[w - 2].5);
            let base_at = s.last_high_at(base_from, base_to, base_hi);
            Geo::new(h, t, base_at.unwrap_or(base_from), weeks[w].5)
                .rect(
                    BoxRole::Base,
                    base_from,
                    base_to,
                    s.min_l(base_from, base_to),
                    base_hi,
                )
                .line(LineRole::Ma, (weeks[w - 4].5, m_prev), (weeks[w].5, m))
                .pivot(base_at, base_hi, PivotLabel::BaseHigh)
                .done()
        },
    );
}

/// A9: two lines through the last 2–3 confirmed swing highs and lows (ordinary least squares), five
/// pivots at least — three on one line, two on the other (Bulkowski) — converging (end width ≤ 0.8 ×
/// start width), each pivot within 0.5 ATR of its line, at most one close outside the band (by more
/// than 0.25 ATR) between the first pivot and the judged bar; not a rising wedge. E = the upper
/// line one bar on (where the next session's order meets it), X = the lower line at the judged bar.
fn converging_lines<K: Sink>(s: &S, ctx: &Ctx, sink: &mut K) {
    let t = ctx.t;
    let from = t.saturating_sub(120);
    // The whole series' zigzag, its pivots of the last 120 bars (rule `.7`, as [`swing_low_under`]).
    let sw = pyf::detect_swings(&s.b[..t], &SwingParams::default());
    let pick = |kind: Kind| -> Vec<(f64, f64)> {
        let v: Vec<(f64, f64)> = sw
            .iter()
            .filter(|w| w.kind == kind && w.idx >= from)
            .map(|w| (w.idx as f64, w.price))
            .collect();
        v[v.len().saturating_sub(3)..].to_vec()
    };
    let (hs, ls) = (pick(Kind::High), pick(Kind::Low));
    if hs.len() < 2 || ls.len() < 2 || hs.len() + ls.len() < 5 {
        return;
    }
    let fit = |p: &[(f64, f64)]| -> (f64, f64) {
        let n = p.len() as f64;
        let mx = p.iter().map(|q| q.0).sum::<f64>() / n;
        let my = p.iter().map(|q| q.1).sum::<f64>() / n;
        let sxx: f64 = p.iter().map(|q| (q.0 - mx).powi(2)).sum();
        let sxy: f64 = p.iter().map(|q| (q.0 - mx) * (q.1 - my)).sum();
        let slope = if sxx > 0.0 { sxy / sxx } else { 0.0 };
        (slope, my - slope * mx)
    };
    let (us, ui) = fit(&hs);
    let (ls_, li) = fit(&ls);
    let up = |x: f64| us * x + ui;
    let lo = |x: f64| ls_ * x + li;
    let start = hs[0].0.min(ls[0].0);
    let now = t as f64;
    let (w0, w1) = (up(start) - lo(start), up(now) - lo(now));
    if !(w0 > 0.0 && w1 > 0.0 && w1 <= 0.8 * w0) {
        return;
    }
    let tol = 0.5 * ctx.atr;
    if hs.iter().any(|p| (p.1 - up(p.0)).abs() > tol)
        || ls.iter().any(|p| (p.1 - lo(p.0)).abs() > tol)
    {
        return;
    }
    let outside = (start as usize..t)
        .filter(|&i| {
            let x = i as f64;
            s.c(i) > up(x) + 0.25 * ctx.atr || s.c(i) < lo(x) - 0.25 * ctx.atr
        })
        .count();
    if outside > 1 {
        return;
    }
    // A rising wedge — the lower line rising and the upper one too, by more than the pivots'
    // tolerance over the pattern (an upper line flat within it is an ascending triangle's) — breaks
    // down more often than up (Bulkowski): not this setup.
    if ls_ > 0.0 && us * (now - start) > tol {
        return;
    }
    let e = up(now + 1.0);
    sink.emit(
        ctx.hit(
            "A9_CONVERGING_LINES",
            Archetype::Breakout,
            "S04",
            Timing::LineCross,
            e,
            lo(now),
            ctx.c > e,
        ),
        |h| {
            // `start` and every pivot abscissa are bar indices held as f64 (exact).
            let first = start as usize;
            let mut g = Geo::new(h, t, t, t)
                .line(LineRole::Upper, (first, up(start)), (t, up(now)))
                .line(LineRole::Lower, (first, lo(start)), (t, lo(now)));
            for &(x, price) in &hs {
                g = g.pivot(Some(x as usize), price, PivotLabel::SwingHigh);
            }
            for &(x, price) in &ls {
                g = g.pivot(Some(x as usize), price, PivotLabel::SwingLow);
            }
            g.done()
        },
    );
}

/// B2, C4, D2, D3: the zone's box from its founding pivot to the judged bar `t`, its member
/// swings, the entry line from the founding pivot and the X / H lines from the founding pivot of
/// the support [`zone_x`] took `X` from (`below`), the zone's own when `X` is its own bottom.
fn zone_geometry(h: &SetupHit, z: &Zone, below: Option<&Zone>, t: usize) -> SetupGeometry {
    let x_at = below.map_or(z.created_idx, |b| b.created_idx);
    let mut g = Geo::new(h, t, z.created_idx, x_at).rect(
        BoxRole::Zone,
        z.created_idx,
        t,
        to_f64(z.lo),
        to_f64(z.hi),
    );
    for p in &z.pivots {
        let label = match p.kind {
            SwingKind::Low => PivotLabel::SwingLow,
            SwingKind::High => PivotLabel::SwingHigh,
        };
        g = g.pivot(Some(p.idx), to_f64(p.price), label);
    }
    g.done()
}

/// D2 (rule `.3`): whether `zone` — one of the zones every zone setup reads,
/// `build_zones(bars, None, None)` — has sources in at least two families once the support key
/// levels of [`d2_key_levels`] are attached: its swing pivots plus a weekly swing, moving
/// average, trendline or detector level within the zones' own tolerance. Key levels never create
/// or move a zone (`zones` module doc), so the zone is found again by its ordinal; B2, C4 and D3
/// keep reading the zones without them.
fn d2_confluent(bars: &[Bar], days: &[i32], zone: &Zone) -> bool {
    let Some(levels) = d2_key_levels(bars, days) else {
        return false;
    };
    let Ok(with_levels) = build_zones(bars, Some(&levels), None) else {
        return false;
    };
    with_levels
        .zones
        .get(zone.ordinal)
        .is_some_and(|z| z.lo == zone.lo && z.hi == zone.hi && z.families >= 2)
}

/// D2's support evidence: the key levels the runner's `STRUCTURE.ZONES` producer attaches
/// (`build_key_levels` over the daily bars, their [`completed_weeks`], the last close, ATR(14)
/// and the last bar's two breakout detections — the inputs `composition/derive.rs` passes),
/// without the prior session's high and low. That `Intraday` family is the very price visit the
/// zone's own touch counts, not a second support: the design's D2 is two support zones meeting
/// (`docs/research/2026-10-04-scan-setups/README.md` §2, the `LEVEL_CONFLUENCE_n` levels are
/// structural ones). `None` when the levels cannot be built.
fn d2_key_levels(bars: &[Bar], days: &[i32]) -> Option<KeyLevels> {
    let last = bars.last()?;
    let weeks = completed_weeks(bars, days)?;
    let atr = wilder_atr(bars, 14).ok()?;
    let detections: Vec<Detection> = [momentum_52w(bars).ok()?, rectangle(bars).ok()?]
        .into_iter()
        .flatten()
        .collect();
    let mut levels = build_key_levels(
        &KeyLevelInputs {
            d1: bars,
            w1: &weeks,
            price: last.close(),
            atr,
            detections: &detections,
        },
        None,
    )
    .ok()?;
    levels.prior_high = None;
    levels.prior_low = None;
    Some(levels)
}

/// The complete Monday-based weeks of `days` as `(first bar, last bar)`: the week of the last bar
/// is left out (not complete; the legacy drops the latest week unconditionally) and so is a first
/// week the window starts inside (a part of a week is not a week). Without a calendar this can
/// differ from the runner's calendar weeks around holidays and early closes.
fn completed_week_spans(days: &[i32]) -> Vec<(usize, usize)> {
    // (week, its first bar, its last bar)
    let mut spans: Vec<(i32, usize, usize)> = Vec::new();
    for (i, d) in days.iter().enumerate() {
        let w = (d + 3).div_euclid(7);
        match spans.last_mut() {
            Some(last) if last.0 == w => last.2 = i,
            _ => spans.push((w, i, i)),
        }
    }
    spans.pop();
    // Date32 day 0 is a Thursday: Monday = (d + 3) mod 7 == 0.
    if spans
        .first()
        .is_some_and(|&(_, first, _)| (days[first] + 3).rem_euclid(7) != 0)
    {
        spans.remove(0);
    }
    spans
        .into_iter()
        .map(|(_, first, last)| (first, last))
        .collect()
}

/// The complete weeks of `bars` ([`completed_week_spans`] of `days`) as weekly bars, rolled up as
/// A8 rolls them. `None` when a week does not make a bar.
fn completed_weeks(bars: &[Bar], days: &[i32]) -> Option<Vec<Bar>> {
    completed_week_spans(days)
        .iter()
        .map(|&(first, last)| {
            let week = &bars[first..=last];
            let high = week.iter().map(Bar::high).max_by_key(|p| p.raw())?;
            let low = week.iter().map(Bar::low).min_by_key(|p| p.raw())?;
            let volume = week
                .iter()
                .try_fold(0_i64, |sum, bar| sum.checked_add(bar.volume()))?;
            Bar::new(
                week[0].ts_ns(),
                week[0].open(),
                high,
                low,
                week[week.len() - 1].close(),
                volume,
            )
            .ok()
        })
        .collect()
}

// ── forward tracking ────────────────────────────────────────────────────────

/// How a tracked setup ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Outcome {
    /// Never filled; the watch ended on a confirmed close under `X`.
    WatchInvalidated,
    /// Never filled; still valid at the horizon.
    WatchOpen,
    /// Filled, then the hard stop.
    Stop,
    /// Filled, then a confirmed close under `X`.
    Invalidated,
    /// Filled, then the +2R target.
    Target,
    /// Filled, still held at the horizon (closed at its close).
    Timeout,
}

impl Outcome {
    pub const fn code(self) -> &'static str {
        match self {
            Outcome::WatchInvalidated => "WATCH_INVALIDATED",
            Outcome::WatchOpen => "WATCH_OPEN",
            Outcome::Stop => "STOP",
            Outcome::Invalidated => "INVALIDATED",
            Outcome::Target => "TARGET",
            Outcome::Timeout => "TIMEOUT",
        }
    }
}

/// One setup's path after the judged bar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Track {
    pub outcome: Outcome,
    /// Bars after the judged bar to the fill (0 = filled at the judged close).
    pub fill_after: Option<usize>,
    pub fill: Option<f64>,
    /// Exit price (filled outcomes).
    pub exit: Option<f64>,
    /// Bars after the judged bar to the end (exit or watch end).
    pub end_after: usize,
    /// Gross return of the trade, fraction.
    pub gross: Option<f64>,
    /// Result in R (R = fill − H).
    pub r: Option<f64>,
    /// Max favourable / adverse excursion while held, in R.
    pub mfe_r: Option<f64>,
    pub mae_r: Option<f64>,
}

/// Walks `after` (the bars after the judged one, oldest first, at most the horizon) under the
/// hit's timing rule. Intraday fills and same-bar stop/target ambiguity resolve pessimistically.
pub fn track(hit: &SetupHit, after: &[Ohlcv]) -> Track {
    let (e, x, h) = (hit.entry, hit.invalidation, hit.hard_stop);
    let x_break = |c: f64| c < x * (1.0 - X_BUFFER);
    let mut fill: Option<(usize, f64, bool)> = None; // (bars after, price, intraday)
    if hit.timing == Timing::AtClose || (hit.timing == Timing::CloseConfirm && hit.fired) {
        fill = Some((0, hit.close, false));
    }
    let mut i = 0;
    while fill.is_none() && i < after.len() {
        let b = after[i];
        let cap = e * (1.0 + CHASE_CAP);
        let filled = match hit.timing {
            Timing::LineCross | Timing::SignalBar | Timing::OpenRange => {
                if hit.close >= e {
                    (b.low <= cap).then(|| b.open.min(cap))
                } else if b.open >= e {
                    (b.open <= cap).then_some(b.open)
                } else {
                    (b.high >= e).then_some(e)
                }
            }
            Timing::LimitAtLine => (b.low <= e).then(|| b.open.min(e)),
            Timing::CloseConfirm => (b.close >= e && !x_break(b.close)).then_some(b.close),
            Timing::AtClose => None,
        };
        if let Some(p) = filled {
            fill = Some((i + 1, p, hit.timing != Timing::CloseConfirm));
            break;
        }
        if x_break(b.close) || b.low <= h {
            return Track {
                outcome: Outcome::WatchInvalidated,
                fill_after: None,
                fill: None,
                exit: None,
                end_after: i + 1,
                gross: None,
                r: None,
                mfe_r: None,
                mae_r: None,
            };
        }
        i += 1;
    }
    let Some((at, p, intraday)) = fill else {
        return Track {
            outcome: Outcome::WatchOpen,
            fill_after: None,
            fill: None,
            exit: None,
            end_after: after.len(),
            gross: None,
            r: None,
            mfe_r: None,
            mae_r: None,
        };
    };
    let risk = p - h;
    if risk <= 0.0 {
        // Filled at or under the hard stop (a gap through it): out at the fill.
        return finish(Outcome::Stop, at, p, p, at, 1.0, 0.0, 0.0);
    }
    let target = p + TARGET_R * risk;
    let (mut mfe, mut mae) = (0.0f64, 0.0f64);
    // An intraday fill bar: only its stop matters (pessimistic), its close can invalidate.
    let start = if at == 0 { 0 } else { at - 1 };
    for (k, b) in after.iter().enumerate().skip(start) {
        let first = k == start && at > 0;
        if first && !intraday {
            continue; // filled at this bar's close
        }
        mfe = mfe.max((b.high - p) / risk);
        mae = mae.min((b.low - p) / risk);
        if !first && b.open <= h {
            return finish(Outcome::Stop, at, p, b.open, k + 1, risk, mfe, mae);
        }
        if b.low <= h {
            return finish(Outcome::Stop, at, p, h, k + 1, risk, mfe, mae);
        }
        if !first && b.high >= target {
            return finish(Outcome::Target, at, p, target, k + 1, risk, mfe, mae);
        }
        if x_break(b.close) {
            return finish(Outcome::Invalidated, at, p, b.close, k + 1, risk, mfe, mae);
        }
    }
    let last = after.last().map_or(p, |b| b.close);
    finish(Outcome::Timeout, at, p, last, after.len(), risk, mfe, mae)
}

#[allow(clippy::too_many_arguments)]
fn finish(
    outcome: Outcome,
    at: usize,
    p: f64,
    exit: f64,
    end: usize,
    risk: f64,
    mfe: f64,
    mae: f64,
) -> Track {
    Track {
        outcome,
        fill_after: Some(at),
        fill: Some(p),
        exit: Some(exit),
        end_after: end,
        gross: Some(exit / p - 1.0),
        r: Some((exit - p) / risk),
        mfe_r: Some(mfe),
        mae_r: Some(mae),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn timing_named(name: &str) -> Timing {
        match name {
            "OpenRange" => Timing::OpenRange,
            "LineCross" => Timing::LineCross,
            "CloseConfirm" => Timing::CloseConfirm,
            "LimitAtLine" => Timing::LimitAtLine,
            "SignalBar" => Timing::SignalBar,
            "AtClose" => Timing::AtClose,
            other => panic!("no timing {other}"),
        }
    }

    /// [`SETUP_TIMINGS`] against this file's hit sites: every setup code the judge names is listed,
    /// every literal `(code, timing)` a hit states is listed, and a hit whose code is a variable
    /// states the timing its listed codes carry.
    fn ohlcv(close: f64) -> pyf::Ohlcv {
        pyf::Ohlcv {
            open: close,
            high: close * 1.002,
            low: close * 0.998,
            close,
            volume: 1_000.0,
        }
    }

    /// Rule `.7` (review A A1-1): a judged bar whose low reached `H` is no setup, whatever its
    /// close — A5's case: flag low `X` 80, ATR 4, `H` 78, the bar's low 77 and close 80.5.
    #[test]
    fn hit_dropped_when_judged_low_touched_hard_stop() {
        let hit = |l: f64| {
            Ctx {
                t: 0,
                c: 80.5,
                l,
                atr: 4.0,
                misses: std::cell::RefCell::new(Vec::new()),
            }
            .hit(
                "A5_HIGH_TIGHT_FLAG",
                Archetype::Breakout,
                "S04",
                Timing::LimitAtLine,
                82.0,
                80.0,
                false,
            )
        };
        assert!(hit(77.0).is_none(), "the low went through H 78");
        assert!(hit(78.0).is_none(), "touching H is reaching it");
        assert!(hit(78.5).is_some(), "over H: a setup");
    }

    /// SB-69: a structure a guard drops is recorded with the guard (`scan_misses`), its levels
    /// and how far the close is from the entry in ATR — a low at `H`, a close under `X`, a
    /// breakout line left beyond its chase cap.
    #[test]
    fn a_dropped_structure_is_recorded_as_a_miss_with_its_guard() {
        let ctx = |c: f64, l: f64| Ctx {
            t: 0,
            c,
            l,
            atr: 4.0,
            misses: std::cell::RefCell::new(Vec::new()),
        };
        let at = |ctx: &Ctx, timing: Timing| {
            ctx.hit(
                "A5_HIGH_TIGHT_FLAG",
                Archetype::Breakout,
                "S04",
                timing,
                82.0,
                80.0,
                false,
            )
        };
        let low = ctx(80.5, 77.0);
        assert!(at(&low, Timing::LimitAtLine).is_none());
        let under = ctx(79.0, 78.5);
        assert!(at(&under, Timing::LimitAtLine).is_none());
        let chased = ctx(90.0, 89.0);
        assert!(at(&chased, Timing::LineCross).is_none());
        let fine = ctx(81.0, 80.5);
        assert!(at(&fine, Timing::LimitAtLine).is_some());
        let reasons = |ctx: Ctx| -> Vec<&'static str> {
            ctx.misses
                .into_inner()
                .iter()
                .map(|miss| miss.reason)
                .collect()
        };
        assert_eq!(reasons(low), ["LOW_AT_H"]);
        assert_eq!(reasons(under), ["CLOSE_BELOW_X"]);
        assert_eq!(reasons(chased), ["BEYOND_CHASE_CAP"]);
        assert!(reasons(fine).is_empty(), "a hit is no miss");
        let miss = ctx(79.0, 78.5);
        let _ = at(&miss, Timing::LimitAtLine);
        let recorded = miss.misses.into_inner();
        assert_eq!(recorded[0].distance_atr(), (79.0 - 82.0) / 4.0);
        assert_eq!(recorded[0].hard_stop, 80.0 - H_ATR * 4.0);
    }

    /// Rule `.7` (review A A1-3): a gentle rise with no 4 % pullback has no swing low in the
    /// window — the window's first bar is not one.
    #[test]
    fn swing_low_under_ignores_window_edge() {
        let bars: Vec<pyf::Ohlcv> = (0..100).map(|i| ohlcv(100.0 * 1.003_f64.powi(i))).collect();
        let s = S { b: &bars };
        let t = 99;
        assert_eq!(swing_low_under(&s, t, s.c(t), 60), None);
        // The zigzag over the window alone would have invented one at the window's edge.
        let windowed = pyf::detect_swings(&s.b[39..t], &SwingParams::default());
        assert!(
            windowed.iter().any(|w| w.kind == Kind::Low && w.idx == 0),
            "the old reading's edge pivot"
        );
    }

    /// Rule `.7` (review A A1-2): the spring's low covers the lows after the recovery — the
    /// review's case: penetration low 97 at `t − 3`, recovery at `t − 2`, the judged bar's low 95.
    #[test]
    fn e1_x_covers_lows_after_recovery() {
        let mut bars: Vec<pyf::Ohlcv> = (0..6).map(|_| ohlcv(101.0)).collect();
        bars[2].low = 97.0;
        bars[2].close = 99.0;
        bars[5].low = 95.0;
        bars[5].close = 98.0;
        let s = S { b: &bars };
        assert_eq!(
            s.min_l(2, 5),
            95.0,
            "the spring low E1 states from rule `.7` on"
        );
    }

    #[test]
    fn every_emitted_pair_is_listed() {
        let source = include_str!("setups.rs");
        let from = source.find("pub fn scan(").expect("scan");
        let to = source.find("// ── forward tracking").expect("tracking");
        let judge = &source[from..to];
        let is_code = |s: &str| {
            let b = s.as_bytes();
            b.len() > 3
                && (b'A'..=b'F').contains(&b[0])
                && b[1].is_ascii_digit()
                && b[2] == b'_'
                && b.iter()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || *c == b'_')
        };
        let named: std::collections::BTreeSet<&str> = judge
            .split('"')
            .skip(1)
            .step_by(2)
            .filter(|s| is_code(s))
            .collect();
        let listed: std::collections::BTreeSet<&str> =
            SETUP_TIMINGS.iter().map(|(s, _)| *s).collect();
        assert_eq!(named, listed);
        let mut literal_codes = std::collections::BTreeSet::new();
        let mut variable_timings = Vec::new();
        for site in judge.split("ctx.hit(").skip(1) {
            let args: Vec<&str> = site.splitn(5, ',').take(4).map(str::trim).collect();
            let timing = timing_named(args[3].rsplit("::").next().expect("timing"));
            if let Some(code) = args[0].strip_prefix('"').and_then(|a| a.strip_suffix('"')) {
                assert!(
                    SETUP_TIMINGS.contains(&(code, timing)),
                    "{code} {timing:?} is not listed"
                );
                literal_codes.insert(code);
            } else {
                variable_timings.push(timing);
            }
        }
        for (code, timing) in SETUP_TIMINGS {
            if !literal_codes.contains(code) {
                assert!(variable_timings.contains(&timing), "{code} {timing:?}");
            }
        }
        let mut pairs: Vec<_> = SETUP_TIMINGS.to_vec();
        pairs.sort();
        pairs.dedup();
        assert_eq!(pairs.len(), SETUP_TIMINGS.len(), "a pair is listed twice");
        assert_eq!(
            fact_id("A5_HIGH_TIGHT_FLAG", Timing::LineCross),
            "a5_high_tight_flag_t2"
        );
        assert!(OBSERVE_ONLY.iter().all(|s| listed.contains(s)));
        // Rule `.3`: D3 is appended (every pair of `.2` keeps its index) and C5 is shaped.
        assert_eq!(
            SETUP_TIMINGS[32],
            ("D3_DOWNTREND_SUPPORT_LADDER", Timing::LimitAtLine)
        );
        assert_eq!(
            fact_id("D3_DOWNTREND_SUPPORT_LADDER", Timing::LimitAtLine),
            "d3_downtrend_support_ladder_t4"
        );
        assert!(!OBSERVE_ONLY.contains(&"C5_H2_PULLBACK"));
    }

    /// [`SETUP_CATALOG`] against this file's hit sites: one row per listed setup, and every hit
    /// states its setup's row — a literal code its own, a variable code (the A6 / A7 channels, the
    /// C2 averages) the row of every code of its timing no literal site names.
    #[test]
    fn every_hit_states_its_catalog_row() {
        let listed: std::collections::BTreeSet<&str> =
            SETUP_TIMINGS.iter().map(|(s, _)| *s).collect();
        let cataloged: std::collections::BTreeSet<&str> =
            SETUP_CATALOG.iter().map(|(s, _, _)| *s).collect();
        assert_eq!(cataloged, listed);
        assert_eq!(
            cataloged.len(),
            SETUP_CATALOG.len(),
            "a setup is cataloged twice"
        );
        let archetype_named = |name: &str| match name {
            "Breakout" => Archetype::Breakout,
            "Retest" => Archetype::Retest,
            "Pullback" => Archetype::Pullback,
            "Support" => Archetype::Support,
            "Reversal" => Archetype::Reversal,
            "Event" => Archetype::Event,
            other => panic!("no archetype {other}"),
        };
        let source = include_str!("setups.rs");
        let from = source.find("pub fn scan(").expect("scan");
        let to = source.find("// ── forward tracking").expect("tracking");
        let judge = &source[from..to];
        let mut literal = std::collections::BTreeSet::new();
        let mut variable: Vec<(Timing, Archetype, String)> = Vec::new();
        for site in judge.split("ctx.hit(").skip(1) {
            let args: Vec<&str> = site.splitn(5, ',').take(4).map(str::trim).collect();
            let archetype = archetype_named(args[1].rsplit("::").next().expect("archetype"));
            let playbook = args[2].trim_matches('"').to_string();
            let timing = timing_named(args[3].rsplit("::").next().expect("timing"));
            if let Some(code) = args[0].strip_prefix('"').and_then(|a| a.strip_suffix('"')) {
                assert_eq!(
                    catalog(code),
                    Some((archetype, playbook.as_str())),
                    "{code}"
                );
                literal.insert(code);
            } else {
                variable.push((timing, archetype, playbook));
            }
        }
        for (code, timing) in SETUP_TIMINGS {
            if literal.contains(code) {
                continue;
            }
            let (archetype, playbook) = catalog(code).expect("cataloged");
            let sites: Vec<&(Timing, Archetype, String)> =
                variable.iter().filter(|(t, _, _)| *t == timing).collect();
            assert!(!sites.is_empty(), "{code}: no hit site of its timing");
            for (_, a, p) in sites {
                assert_eq!((archetype, playbook), (*a, p.as_str()), "{code}");
            }
        }
    }

    /// Every setup the judge names has a chase cap and nothing else does (rule `.4`); the caps are
    /// the three entry archetypes' (the package comparison is `golden_setup_packages`).
    #[test]
    fn every_setup_has_one_chase_cap() {
        let setups: std::collections::BTreeSet<&str> =
            SETUP_TIMINGS.iter().map(|(s, _)| *s).collect();
        let capped: std::collections::BTreeSet<&str> =
            SETUP_CHASE_BP.iter().map(|(s, _)| *s).collect();
        assert_eq!(capped, setups);
        assert_eq!(capped.len(), SETUP_CHASE_BP.len(), "a setup listed twice");
        assert!(
            SETUP_CHASE_BP
                .iter()
                .all(|(_, bp)| [100, 150, 300].contains(bp))
        );
        assert_eq!(chase_cap_bp("E1_SPRING"), Some(150));
        assert_eq!(chase_cap_bp("TEST"), None);
        // No cap, no reach for a capped timing; T4 and T6 never read one.
        assert!(!within_reach(
            "TEST",
            Timing::LineCross,
            100.0,
            90.0,
            100.0,
            4.0
        ));
        assert!(within_reach(
            "TEST",
            Timing::LimitAtLine,
            100.0,
            90.0,
            100.0,
            4.0
        ));
        // T3 is capped (`.3` was not): E1's 1.5 %.
        assert!(within_reach(
            "E1_SPRING",
            Timing::CloseConfirm,
            100.0,
            90.0,
            101.4,
            4.0
        ));
        assert!(!within_reach(
            "E1_SPRING",
            Timing::CloseConfirm,
            100.0,
            90.0,
            101.6,
            4.0
        ));
    }

    /// The geometry vocabularies' wire codes are distinct (the desk keys its legend on them).
    #[test]
    fn geometry_codes_are_distinct() {
        let mut codes: Vec<&str> = LineRole::ALL.iter().map(|r| r.code()).collect();
        codes.extend(BoxRole::ALL.iter().map(|r| r.code()));
        let lines_and_boxes = codes.len();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), lines_and_boxes);
        let mut labels: Vec<&str> = PivotLabel::ALL.iter().map(|l| l.code()).collect();
        labels.sort_unstable();
        labels.dedup();
        assert_eq!(labels.len(), PivotLabel::ALL.len());
    }
}
