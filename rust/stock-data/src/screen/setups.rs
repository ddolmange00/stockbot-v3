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
//! Rule `.8` over `.7` (2026-10-18, `plan/impl/FLOW-1018.md` §1-2, 정민님 10-18 #2): five pairs are
//! appended (every earlier pair keeps its index) — C7 the Fibonacci 0.618 retracement, C8 the
//! fair-value gap fill, D4 the trendline support, E5 the early uptrend (CHoCH → first higher low
//! → break of structure) and F4 the adverse-news absorption reclaim, which alone reads more than
//! the bars ([`ScanContext`]: the adverse filings and the quality gate; without them it is absent
//! `EVENTS_UNSTATED`). Their `X` is a structure, never a bare ratio (STRATEGY §4-1).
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
use crate::screen::trend_template::{
    MIN_BARS as TREND_TEMPLATE_MIN_BARS, TrendTemplate, TrendTemplateGrade, trend_template,
};
use crate::structure::breakout::{
    Detection, MOMENTUM_52W_MIN_BARS, Momentum52wParams, RECTANGLE_BASE_WINDOW, RectangleFacts,
    RectangleState, momentum_52w, momentum_52w_facts, rectangle, rectangle_facts,
};
use crate::structure::fvg::{Bias, FairValueGap, chart_gaps};
use crate::structure::key_levels::{KeyLevelInputs, build_key_levels};
use crate::structure::level_map::KeyLevels;
use crate::structure::swings::SwingKind;
use crate::structure::trendline::{TrendlineParams, TrendlineResult, compute_trendlines};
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
/// ([`swing_low_under`], A9's lines alike). `.8` (2026-10-18, FLOW-1018 §1-2): C7, C8, D4, E5
/// and F4 appended (module doc); every earlier pair as `.7`.
pub const SETUP_RULE: &str = "scan-setups.2026-10-18.8";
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
/// C7: the up-leg `L → Hh` is at least this many ATR long [U] (FLOW-1018 §1-2).
pub const C7_IMPULSE_ATR: f64 = 3.0;
/// C7: the entry line's retracement ratio — the golden ratio's reciprocal (Fischer 1993).
pub const C7_RATIO: f64 = 0.618;
/// C8: a gap at least this many ATR wide (`structure::fvg` `min_gap_atr`) [U].
pub const C8_MIN_GAP_ATR: f64 = 0.3;
/// C8: the gap is confirmed within this many bars of the judged one [U].
pub const C8_GAP_LOOKBACK: usize = 40;
/// D4: the latest swing low on the line lies at least this many bars back [U].
pub const D4_TOUCH_GAP: usize = 3;
/// F4: the adverse filing became known within this many sessions of the judged one [U].
pub const F4_EVENT_SESSIONS: usize = 20;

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
pub const SETUP_TIMINGS: [(&str, Timing); 38] = [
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
    ("C7_FIB_618_RETRACE", Timing::LimitAtLine),
    ("C8_FVG_FILL", Timing::LimitAtLine),
    ("D4_TRENDLINE_SUPPORT", Timing::LimitAtLine),
    ("E5_EARLY_UPTREND_BOS", Timing::LineCross),
    ("F4_ADVERSE_ABSORB_RECLAIM", Timing::CloseConfirm),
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
pub const SETUP_CATALOG: [(&str, Archetype, &str); 36] = [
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
    ("C7_FIB_618_RETRACE", Archetype::Pullback, "S12"),
    ("C8_FVG_FILL", Archetype::Pullback, "S12"),
    ("D4_TRENDLINE_SUPPORT", Archetype::Support, "S12"),
    ("E5_EARLY_UPTREND_BOS", Archetype::Reversal, "S13"),
    ("F4_ADVERSE_ABSORB_RECLAIM", Archetype::Event, "S14"),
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
const SETUP_CHASE_BP: [(&str, u32); 36] = [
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
    ("C7_FIB_618_RETRACE", 100),
    ("C8_FVG_FILL", 100),
    ("D4_TRENDLINE_SUPPORT", 100),
    ("E5_EARLY_UPTREND_BOS", 300),
    ("F4_ADVERSE_ABSORB_RECLAIM", 150),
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
    /// A Fibonacci retracement level of the leg the setup read (C7: F500, F786).
    Fib,
}

impl LineRole {
    pub const ALL: [LineRole; 7] = [
        LineRole::Upper,
        LineRole::Lower,
        LineRole::Entry,
        LineRole::Invalidation,
        LineRole::HardStop,
        LineRole::Ma,
        LineRole::Fib,
    ];

    pub const fn code(self) -> &'static str {
        match self {
            LineRole::Upper => "UPPER",
            LineRole::Lower => "LOWER",
            LineRole::Entry => "ENTRY",
            LineRole::Invalidation => "INVALIDATION",
            LineRole::HardStop => "HARD_STOP",
            LineRole::Ma => "MA",
            LineRole::Fib => "FIB",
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
    /// The lower high whose close-through was the change of character (E5).
    Choch,
    /// The session the adverse filing became known (F4).
    EventDay,
}

impl PivotLabel {
    pub const ALL: [PivotLabel; 26] = [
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
        PivotLabel::Choch,
        PivotLabel::EventDay,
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
            PivotLabel::Choch => "CHOCH",
            PivotLabel::EventDay => "EVENT_DAY",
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
    /// [`scan_explain`]: the detectors record why a setup's structure did not form ([`scan`],
    /// [`scan_with_geometry`] and [`scan_misses`] record nothing and format nothing).
    explain: bool,
    /// The causes recorded so far, the first per setup ([`Ctx::absent`]).
    absent: std::cell::RefCell<Vec<SetupAbsent>>,
    /// The setups [`Ctx::hit`] returned a hit for (explain only).
    hit_setups: std::cell::RefCell<Vec<&'static str>>,
}

/// A setup whose structure did not form on the judged bar — neither a hit nor a [`SetupMiss`] —
/// with the first precondition its detector found failing (SB-69 part 2, lead 46 2026-10-13: the
/// desk names why there is no setup instead of showing nothing). [`scan_explain`] accounts for
/// every setup of [`SETUP_TIMINGS`] once per call: a hit, a miss, or one of these (a setup with
/// two timings once, as soon as one of its pairs hit or missed it is not absent).
#[derive(Clone, Debug, PartialEq)]
pub struct SetupAbsent {
    /// Setup code.
    pub setup: &'static str,
    /// The first failed precondition, one of [`ABSENT_CAUSES`] (setup-independent).
    pub cause: &'static str,
    /// The numbers the detector read for it (ASCII, for display; never parsed).
    pub detail: String,
}

/// Every [`SetupAbsent::cause`] the judge can record (the desk keys its wording on them).
/// `BARS_SHORT` / `WEEKS_SHORT` state the count read and the count needed in the detail;
/// `STRUCTURE_NOT_FORMED` is a detector that cannot say which of its clauses failed;
/// `LEVELS_INVALID` is a structure that stood with levels not ordered `H < X < E` (no miss).
pub const ABSENT_CAUSES: &[&str] = &[
    "BARS_SHORT",
    "DAYS_MISMATCH",
    "NO_ATR",
    "LEVELS_INVALID",
    "STRUCTURE_NOT_FORMED",
    "DETECTOR_ERROR",
    "INVALID_BARS",
    "VOLUME_ZERO",
    "NO_52W_HIGH_NEAR",
    "BASE_TOO_WIDE",
    "BOX_NOT_FOUND",
    "CLOSE_UNDER_TREND_MA",
    "BOX_TOUCHES_SHORT",
    "BOX_TOO_NARROW",
    "BOX_TOO_WIDE",
    "BOX_NOT_ALTERNATING",
    "NOT_NEAR_BOX_TOP",
    "NOT_IN_BOX",
    "BOX_BOTTOM_FAR",
    "NO_CONTRACTION",
    "TREND_TEMPLATE_FAIL",
    "NO_TEMPLATE_READING",
    "NO_BASE",
    "ABOVE_BASE_START",
    "TOO_MANY_CONTRACTIONS",
    "CONTRACTIONS_NOT_TIGHTENING",
    "FINAL_CONTRACTION_WIDE",
    "NO_VOLUME_DRYUP",
    "BASE_LOW_UNDERCUT",
    "NO_CUP",
    "NO_RIGHT_RIM",
    "RIGHT_RIM_LOW",
    "CUP_TOO_SHORT",
    "CUP_DEPTH_OUT_OF_RANGE",
    "HANDLE_TOO_SHORT",
    "HANDLE_TOO_DEEP",
    "HANDLE_LOW_IN_CUP",
    "BASE_TOO_SHORT",
    "BASE_TOO_DEEP",
    "NO_PRIOR_ADVANCE",
    "NO_W_SHAPE",
    "MIDDLE_PEAK_HIGH",
    "SECOND_LOW_BROKE",
    "CLOSE_UNDER_SMA200",
    "MA_NOT_RISING",
    "NO_HIGHER_LOWS",
    "CLOSE_UNDER_EMA20",
    "FLAG_TOO_SHORT",
    "NO_POLE",
    "FLAG_TOO_DEEP",
    "S1_SKIP_AFTER_WIN",
    "BREAKOUT_NOT_FRESH",
    "CHANNEL_HIGH_FAR",
    "WEEKS_SHORT",
    "CLOSE_UNDER_MA30W",
    "VOLUME_LOW",
    "BASE_HIGH_FAR",
    "NO_PIVOT",
    "NOT_CONVERGING",
    "PIVOT_OFF_LINE",
    "CLOSES_OUTSIDE",
    "RISING_WEDGE",
    "NO_RECENT_BREAKOUT",
    "LEVEL_FAR",
    "VOLUME_NOT_LIGHTER",
    "NO_ZONES",
    "NO_SUPPORT_ZONE",
    "NO_ZONE_IN_REACH",
    "ZONE_FLIPPED",
    "ZONE_NOT_FLIPPED",
    "NOT_UPTREND",
    "NO_CONFLUENCE",
    "NO_ADX_READING",
    "ADX_LOW",
    "ADX_NOT_RISING",
    "NO_EMA20_TOUCH",
    "MA_TOUCHED",
    "MA_FAR",
    "NO_SWING_LOW",
    "EMA10_MET_FIRST",
    "NOT_FIRST_TOUCH",
    "NO_PULLBACK",
    "NOT_H2",
    "SIGNAL_BAR_HIGHER",
    "MONEY_FLOOR_UNSTATED",
    "MONEY_FLOOR",
    "NO_SURGE",
    "NOT_PULLBACK",
    "NO_TESTED_SUPPORT",
    "NO_SPRING",
    "NOT_RECLAIMED",
    "NO_BREAKDOWN",
    "SUPPORT_TOO_RECENT",
    "NO_TREND_READING",
    "NOT_DOWNTREND",
    "PRIOR_CLOSE_OVER_REF",
    "CRR_SOFT_SHORT",
    "RSI2_NOT_OVERSOLD",
    "NO_GAP",
    "EXTENDED_BEFORE_GAP",
    "NO_RECENT_EPISODIC_PIVOT",
    "NOT_GREEN_CLOSE",
    "WEAK_RECOVERY",
    "NOT_UNDER_PRIOR_LOW",
    "NO_IMPULSE",
    "NO_STRUCTURE_BREAK",
    "NEW_HIGH_SINCE",
    "RETRACE_TOO_DEEP",
    "RETRACE_SHALLOW",
    "NO_BULL_GAP",
    "GAP_INVERTED",
    "TRENDLINE_FLAT",
    "NO_TRENDLINE",
    "TOUCH_TOO_RECENT",
    "TRENDLINE_BROKEN",
    "NO_LINE_PIVOT",
    "NO_DOWN_STRUCTURE",
    "NO_CHOCH",
    "NO_HIGHER_LOW",
    "EVENTS_UNSTATED",
    "QUALITY_UNSTATED",
    "QUALITY_FAILED",
    "NO_ADVERSE_EVENT",
    "NO_ABSORPTION",
];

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
    fn new(t: usize, c: f64, l: f64, atr: f64, explain: bool) -> Ctx {
        Ctx {
            t,
            c,
            l,
            atr,
            misses: std::cell::RefCell::new(Vec::new()),
            explain,
            absent: std::cell::RefCell::new(Vec::new()),
            hit_setups: std::cell::RefCell::new(Vec::new()),
        }
    }

    /// Records why `setup`'s structure did not form ([`SetupAbsent`]) — explain only, the first
    /// cause per setup; `detail` runs only when recorded.
    fn absent(&self, setup: &'static str, cause: &'static str, detail: impl FnOnce() -> String) {
        if !self.explain {
            return;
        }
        let mut absent = self.absent.borrow_mut();
        if absent.iter().all(|a| a.setup != setup) {
            absent.push(SetupAbsent {
                setup,
                cause,
                detail: detail(),
            });
        }
    }

    /// The misses and, explain only, one [`SetupAbsent`] per setup of [`SETUP_TIMINGS`] that
    /// neither hit nor missed: its recorded cause, else `STRUCTURE_NOT_FORMED` (a path no detector
    /// instrumented; `tests::explain_partitions_every_setup` holds the corpus to none).
    fn into_explained(self) -> (Vec<SetupMiss>, Vec<SetupAbsent>) {
        let misses = self.misses.into_inner();
        if !self.explain {
            return (misses, Vec::new());
        }
        let hits = self.hit_setups.into_inner();
        let mut recorded = self.absent.into_inner();
        let mut absent = Vec::new();
        for setup in setup_codes() {
            if hits.contains(&setup) || misses.iter().any(|m| m.setup == setup) {
                continue;
            }
            match recorded.iter().position(|a| a.setup == setup) {
                Some(i) => absent.push(recorded.swap_remove(i)),
                None => absent.push(SetupAbsent {
                    setup,
                    cause: "STRUCTURE_NOT_FORMED",
                    detail: "the detector recorded no cause".to_string(),
                }),
            }
        }
        (misses, absent)
    }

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
            if self.explain {
                // The structure stood with unusable levels: this cause replaces any earlier one.
                self.absent.borrow_mut().retain(|a| a.setup != setup);
                self.absent(setup, "LEVELS_INVALID", || {
                    format!("E {entry:.4}, X {invalidation:.4}, H {hard_stop:.4}: not H < X < E")
                });
            }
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
        if self.explain {
            self.hit_setups.borrow_mut().push(setup);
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
    scan_in(bars, days, money_floor, &ScanContext::NONE)
}

/// What the judge reads beyond the bars (rule `.8`, FLOW-1018 §1-5) — F4 alone reads it.
/// `None` = not supplied: F4 is absent with that cause, never judged on a guess.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScanContext<'a> {
    /// The session dates (`Date32`) from which each adverse filing of the reduce categories
    /// (`stock_strategy::disclosure` — capital reduction, unfaithful disclosure, rights issue,
    /// dilutive bond; SEC 8-K 3.03 / 3.02) is known — the caller's point-in-time reading.
    pub adverse_days: Option<&'a [i32]>,
    /// The company passes the quality gate: the junk filter (FLOW-1018 §1-1) and the cash
    /// quality (operating cash flow and operating profit over zero, STRATEGY §3-2a).
    pub quality_ok: Option<bool>,
}

impl ScanContext<'_> {
    /// Nothing beyond the bars.
    pub const NONE: ScanContext<'static> = ScanContext {
        adverse_days: None,
        quality_ok: None,
    };
}

/// [`scan`] with what the judge reads beyond the bars ([`ScanContext`]).
pub fn scan_in(
    bars: &[Bar],
    days: &[i32],
    money_floor: Option<f64>,
    extra: &ScanContext,
) -> Vec<SetupHit> {
    let mut sink = Hits(Vec::new());
    judge(bars, days, money_floor, extra, false, &mut sink);
    sink.0
}

/// The pairs whose structure stood on the last bar but a guard dropped ([`SetupMiss`]), in the
/// judge's order — what [`scan`] judged and did not emit. Empty when the judge read nothing
/// (fewer than 60 bars, no ATR) or every structure that stood became a hit.
pub fn scan_misses(bars: &[Bar], days: &[i32], money_floor: Option<f64>) -> Vec<SetupMiss> {
    scan_misses_in(bars, days, money_floor, &ScanContext::NONE)
}

/// [`scan_misses`] with what the judge reads beyond the bars ([`ScanContext`]).
pub fn scan_misses_in(
    bars: &[Bar],
    days: &[i32],
    money_floor: Option<f64>,
    extra: &ScanContext,
) -> Vec<SetupMiss> {
    judge(bars, days, money_floor, extra, false, &mut Discard).0
}

/// [`scan_misses`] and why every other setup is not there ([`SetupAbsent`], in
/// [`SETUP_TIMINGS`]' order of first appearance): with [`scan`]'s hits, each setup of
/// [`SETUP_TIMINGS`] is a hit, a miss or absent on every call — the judge reads nothing (fewer
/// than 60 bars, no ATR), every setup is absent with that cause. The hits and misses are
/// [`scan`]'s and [`scan_misses`]' exactly (a record only).
pub fn scan_explain(
    bars: &[Bar],
    days: &[i32],
    money_floor: Option<f64>,
) -> (Vec<SetupMiss>, Vec<SetupAbsent>) {
    scan_explain_in(bars, days, money_floor, &ScanContext::NONE)
}

/// [`scan_explain`] with what the judge reads beyond the bars ([`ScanContext`]).
pub fn scan_explain_in(
    bars: &[Bar],
    days: &[i32],
    money_floor: Option<f64>,
    extra: &ScanContext,
) -> (Vec<SetupMiss>, Vec<SetupAbsent>) {
    judge(bars, days, money_floor, extra, true, &mut Discard)
}

/// The distinct setup codes of [`SETUP_TIMINGS`], in their order of first appearance.
fn setup_codes() -> Vec<&'static str> {
    let mut codes: Vec<&'static str> = Vec::new();
    for (code, _) in SETUP_TIMINGS {
        if !codes.contains(&code) {
            codes.push(code);
        }
    }
    codes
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
/// | C7 | Hh's bar / X's bar (its zone's founding pivot, or L) | — | FIB: F500 and F786 from Hh; `SWING_LOW` (L), `SWING_HIGH` (Hh) |
/// | C8 | the displacement bar | GAP: the gap to the judged bar | `BREAKOUT` (the displacement close) |
/// | D4 | the judged bar / the swing low on the line | — | LOWER: the line over its window; `SWING_LOW` |
/// | E5 | Hc's bar / HL's bar | — | `CHOCH` (LH), `SWING_LOW` (LL, HL), `SWING_HIGH` (Hc) |
/// | F4 | Hm's bar / X's bar | — | `EVENT_DAY`, `SWING_LOW` (L*, L2), `SWING_HIGH` (Hm) |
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
    scan_with_geometry_in(bars, days, money_floor, &ScanContext::NONE)
}

/// [`scan_with_geometry`] with what the judge reads beyond the bars ([`ScanContext`]).
pub fn scan_with_geometry_in(
    bars: &[Bar],
    days: &[i32],
    money_floor: Option<f64>,
    extra: &ScanContext,
) -> Vec<GeometryHit> {
    let mut sink = WithGeometry(Vec::new());
    judge(bars, days, money_floor, extra, false, &mut sink);
    sink.0
}

/// Bars the judge reads at the least: under it every setup is absent `BARS_SHORT` (the detectors'
/// shared context — ATR(14), the zones, the 30-bar bases — needs them); a setup needing more says
/// so itself (its own `BARS_SHORT`, the count read and needed). The setups' minimum history
/// (lead 46 C1-1, 2026-10-13): the runner, the lake scan and the desk judge a lane from this many
/// bars, not from the 252-bar setups' need.
pub const JUDGE_MIN_BARS: usize = 60;

/// Every setup absent with one cause (the judge read nothing); explain only.
fn all_absent(explain: bool, cause: &'static str, detail: String) -> Vec<SetupAbsent> {
    if !explain {
        return Vec::new();
    }
    setup_codes()
        .into_iter()
        .map(|setup| SetupAbsent {
            setup,
            cause,
            detail: detail.clone(),
        })
        .collect()
}

/// The judge behind [`scan`], [`scan_with_geometry`], [`scan_misses`] and [`scan_explain`]:
/// every setup holding on the last bar, the misses, and (`explain`) why the others are absent.
fn judge<K: Sink>(
    bars: &[Bar],
    days: &[i32],
    money_floor: Option<f64>,
    extra: &ScanContext,
    explain: bool,
    sink: &mut K,
) -> (Vec<SetupMiss>, Vec<SetupAbsent>) {
    if bars.len() < JUDGE_MIN_BARS {
        let detail = if explain {
            format!("{} bars, the judge needs {JUDGE_MIN_BARS}", bars.len())
        } else {
            String::new()
        };
        return (Vec::new(), all_absent(explain, "BARS_SHORT", detail));
    }
    if days.len() != bars.len() {
        let detail = if explain {
            format!("{} session dates for {} bars", days.len(), bars.len())
        } else {
            String::new()
        };
        return (Vec::new(), all_absent(explain, "DAYS_MISMATCH", detail));
    }
    let ohlcv = pyf::ohlcv_of(bars);
    let s = S { b: &ohlcv };
    let t = s.n() - 1;
    let Some(atr) = s.atr(t) else {
        let detail = if explain {
            "ATR(14) of the judged bar is not positive and finite".to_string()
        } else {
            String::new()
        };
        return (Vec::new(), all_absent(explain, "NO_ATR", detail));
    };
    let ctx = Ctx::new(t, s.c(t), s.l(t), atr, explain);
    // The zones the zone setups, the base lows (A1, A3 flat, A4) and C6 read (STR-24), nearest
    // support first.
    let zone_set = build_zones(bars, None, None).ok();
    let supports: Vec<&Zone> = zone_set.as_ref().map(ZoneSet::supports).unwrap_or_default();
    // The trend template (design §2-F1: `trend_template.rs`'s seven criteria), C2, C4 and C5's
    // trend filter.
    let tt = trend_template(bars).ok().flatten();
    let template = tt.is_some_and(|tt| tt.grade == TrendTemplateGrade::Pass);
    use Archetype as A;
    use Timing as T;

    // ── A. breakout ──
    let a1 = momentum_52w_facts(bars, None);
    if let Ok(Some(f)) = &a1 {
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
        } else {
            let cause = if f.near_high {
                "BASE_TOO_WIDE"
            } else {
                "NO_52W_HIGH_NEAR"
            };
            ctx.absent("A1_52W_HIGH", cause, || {
                format!(
                    "close {:.2} is {:.2}% under the 52w high {e:.2} (near = within 1%); base cv {:.4} (tight under 0.06); breakout reasons {}",
                    ctx.c,
                    (e - ctx.c) / e * 100.0,
                    f.base_cv,
                    f.reasons().join(",")
                )
            });
        }
    } else {
        match &a1 {
            Err(e) => ctx.absent("A1_52W_HIGH", "DETECTOR_ERROR", || {
                format!("momentum_52w_facts: {e}")
            }),
            Ok(_) if bars.len() < MOMENTUM_52W_MIN_BARS => {
                ctx.absent("A1_52W_HIGH", "BARS_SHORT", || {
                    format!("{} bars, need {MOMENTUM_52W_MIN_BARS}", bars.len())
                })
            }
            Ok(_) => ctx.absent("A1_52W_HIGH", "VOLUME_ZERO", || {
                "no volume in the 20 bars before the judged one".to_string()
            }),
        }
    }
    let rect_read = rectangle_facts(bars, None);
    let rect_err = rect_read.as_ref().err().cloned();
    let rect = rect_read.ok().flatten();
    if rect.is_none() {
        for code in ["A2_BOX_BREAKOUT", "D1_BOX_BOTTOM"] {
            match &rect_err {
                Some(e) => ctx.absent(code, "DETECTOR_ERROR", || format!("rectangle_facts: {e}")),
                None => ctx.absent(code, "BOX_NOT_FOUND", || {
                    "no top and bottom rail among the swings of the last 80 bars".to_string()
                }),
            }
        }
    }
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
        } else {
            let cause = if boxed {
                "NOT_NEAR_BOX_TOP"
            } else {
                box_reason_cause(&r.reasons, &["no_breakout"])
            };
            ctx.absent("A2_BOX_BREAKOUT", cause, || {
                box_detail(r, ctx.c, bottom, atr)
            });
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
        } else {
            let cause = if rails {
                first_failed(
                    &[
                        (r.state == RectangleState::InBox, "NOT_IN_BOX"),
                        (ctx.c - bottom <= READY_ATR * atr, "BOX_BOTTOM_FAR"),
                    ],
                    "NO_CONTRACTION",
                )
            } else {
                box_reason_cause(&r.reasons, &["no_breakout", "close_below_trend"])
            };
            ctx.absent("D1_BOX_BOTTOM", cause, || {
                let detail = box_detail(r, ctx.c, bottom, atr);
                match contraction(&s, t) {
                    Some((range, volume)) => format!(
                        "{detail}; last 3 bars' mean range / volume over the 20 before: {range:.2} / {volume:.2} (contracting under 1)"
                    ),
                    None => detail,
                }
            });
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
        match bases_v2::cup_with_handle(structure) {
            Ok(base) => a3("A3_CUP_HANDLE", &base),
            Err(why) => base_absent(&ctx, "A3_CUP_HANDLE", &why),
        }
        match bases_v2::vcp(structure) {
            Ok(base) => a3("A3_VCP", &base),
            Err(why) => base_absent(&ctx, "A3_VCP", &why),
        }
        match bases_v2::flat_base(structure) {
            Ok(base) => a3("A3_FLAT_BASE", &base),
            Err(why) => base_absent(&ctx, "A3_FLAT_BASE", &why),
        }
    } else {
        for code in ["A3_CUP_HANDLE", "A3_VCP", "A3_FLAT_BASE"] {
            template_absent(&ctx, code, bars.len(), tt);
        }
    }
    match bases_v2::double_bottom(structure, &bases_v2::judged_closes(&ohlcv[..=t])) {
        Ok(base) => a3("A3_DOUBLE_BOTTOM", &base),
        Err(why) => base_absent(&ctx, "A3_DOUBLE_BOTTOM", &why),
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
        } else {
            let cause = if !moved {
                "NO_PRIOR_ADVANCE"
            } else if !tightening {
                "NO_CONTRACTION"
            } else if !higher_lows {
                "NO_HIGHER_LOWS"
            } else {
                "CLOSE_UNDER_EMA20"
            };
            ctx.absent("A4_TIGHT_AFTER_MOVE", cause, || {
                format!(
                    "move into the base {:+.1}% (need +30%); last 5 bars' range {:.2} vs the 5 before {:.2}; their lows {:.2} vs {:.2}; close {:.2} vs EMA20 {}",
                    (s.c(t - 11) / s.min_l(t - 74, t - 11) - 1.0) * 100.0,
                    range(t - 5, t - 1),
                    range(t - 10, t - 6),
                    s.min_l(t - 5, t - 1),
                    s.min_l(t - 10, t - 6),
                    ctx.c,
                    num(s.ema_c(t, 20))
                )
            });
        }
    } else {
        ctx.absent("A4_TIGHT_AFTER_MOVE", "BARS_SHORT", || {
            format!("{} bars, need 76", t + 1)
        });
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
            } else {
                let cause = first_failed(&[(hi >= 1.9 * pole_low, "NO_POLE")], "FLAG_TOO_DEEP");
                ctx.absent("A5_HIGH_TIGHT_FLAG", cause, || {
                    format!(
                        "pole top {hi:.2} over its low {pole_low:.2}: x{:.2} (need x1.9); flag low {flag_low:.2}, {:.1}% under the top (at most 25%)",
                        hi / pole_low,
                        (1.0 - flag_low / hi) * 100.0
                    )
                });
            }
        } else {
            let cause = if hi_i + 4 > t {
                "FLAG_TOO_SHORT"
            } else {
                "NO_POLE"
            };
            ctx.absent("A5_HIGH_TIGHT_FLAG", cause, || {
                format!(
                    "the 42-bar high {hi:.2} is {} bars before the judged bar (the flag needs 4); it is the window's first bar: {}",
                    t - hi_i,
                    hi_i == from
                )
            });
        }
    } else {
        ctx.absent("A5_HIGH_TIGHT_FLAG", "BARS_SHORT", || {
            format!("{} bars, need 44", t + 1)
        });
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
            } else {
                let cause = if skipped {
                    "S1_SKIP_AFTER_WIN"
                } else if ctx.c > e {
                    "BREAKOUT_NOT_FRESH"
                } else {
                    "CHANNEL_HIGH_FAR"
                };
                ctx.absent(code, cause, || {
                    format!(
                        "channel high {e:.2} ({w} bars), close {:.2}: {:.2} ATR under it (watched within 1); the close before it was inside its channel: {was_inside}",
                        ctx.c,
                        (e - ctx.c) / atr
                    )
                });
            }
        } else {
            ctx.absent(code, "BARS_SHORT", || {
                format!("{} bars, need {}", t + 1, w + 3)
            });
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
            } else {
                let cause = if !near {
                    "LEVEL_FAR"
                } else {
                    "VOLUME_NOT_LIGHTER"
                };
                ctx.absent("B1_PIVOT_RETEST", cause, || {
                    format!(
                        "55-bar breakout {} bars ago over {level:.2}; close {:.2} is {:+.2}% from it (within 3%); last 3 bars' mean volume {} vs the breakout day's {:.0}",
                        t - k,
                        ctx.c,
                        (ctx.c / level - 1.0) * 100.0,
                        num(s.sma(t, 3, |b| b.volume)),
                        s.v(k)
                    )
                });
            }
        } else {
            ctx.absent("B1_PIVOT_RETEST", "NO_RECENT_BREAKOUT", || {
                "no fresh 55-bar breakout close in the last 10 bars".to_string()
            });
        }
    } else {
        ctx.absent("B1_PIVOT_RETEST", "BARS_SHORT", || {
            format!("{} bars, need 71", t + 1)
        });
    }
    // The zone setups: the nearest support zone the close sits in or within READY_ATR above; E =
    // its top, X = the next valid support zone's bottom under it (STR-24, decision D-2) while the
    // package's planned stop on it fits the cap, else its own bottom (rule `.5`, `zone_x`).
    let mut zone_judged = false;
    for &z in &supports {
        let (lo, hi) = (to_f64(z.lo), to_f64(z.hi));
        if !(ctx.c >= lo && ctx.c - hi <= READY_ATR * atr) {
            continue;
        }
        zone_judged = true;
        let (x, below) = zone_x(hi, z, next_support_below(&supports, z), atr);
        let geometry = |h: &SetupHit| zone_geometry(h, z, below, t);
        let zone_detail = || {
            format!(
                "zone [{lo:.2}, {hi:.2}] {}, {} touches, {} source families; close {:.2}",
                z.state.code(),
                z.touches,
                z.families,
                ctx.c
            )
        };
        if z.state == ZoneState::Flipped {
            for code in ["D2_CONFLUENCE_ZONE", "C4_SUPPORT_ZONE"] {
                ctx.absent(code, "ZONE_FLIPPED", zone_detail);
            }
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
            ctx.absent("B2_FLIP_RETEST", "ZONE_NOT_FLIPPED", zone_detail);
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
            } else if !uptrend(&s, t) {
                ctx.absent("D2_CONFLUENCE_ZONE", trend_cause(&s, t, true), || {
                    trend_detail(&s, t)
                });
            } else {
                ctx.absent("D2_CONFLUENCE_ZONE", "NO_CONFLUENCE", || {
                    format!(
                        "{}; fewer than 2 source families with the support key levels attached",
                        zone_detail()
                    )
                });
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
            } else {
                template_absent(&ctx, "C4_SUPPORT_ZONE", bars.len(), tt);
            }
        }
        break; // nearest qualifying support only
    }
    if !zone_judged {
        let (cause, detail) = match (&zone_set, supports.first()) {
            (None, _) => ("NO_ZONES", None),
            (Some(_), None) => ("NO_SUPPORT_ZONE", None),
            (Some(_), Some(&z)) => ("NO_ZONE_IN_REACH", Some(z)),
        };
        for code in ["B2_FLIP_RETEST", "D2_CONFLUENCE_ZONE", "C4_SUPPORT_ZONE"] {
            ctx.absent(code, cause, || match detail {
                None if cause == "NO_ZONES" => "the zones could not be built".to_string(),
                None => "no zone acts as support under the close".to_string(),
                Some(z) => nearest_zone_detail(z, ctx.c, atr),
            });
        }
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
        } else if ctx.explain {
            let (a, before, e20) = (adx_at(p), adx_at(p - 1), s.ema_c(t, 20));
            let cause = match (a, before, e20) {
                (Some(a), Some(before), Some(e20)) => first_failed(
                    &[
                        (a > 30.0, "ADX_LOW"),
                        (a > before, "ADX_NOT_RISING"),
                        (s.l(t) <= e20, "NO_EMA20_TOUCH"),
                        (ctx.c >= e20 - 0.25 * atr, "CLOSE_UNDER_EMA20"),
                    ],
                    "STRUCTURE_NOT_FORMED",
                ),
                _ => "NO_ADX_READING",
            };
            ctx.absent("C1_HOLY_GRAIL", cause, || {
                format!(
                    "ADX(14) {} where the pullback started, {} the bar before (need over 30 and rising); low {:.2}, close {:.2}, EMA20 {}",
                    num(a),
                    num(before),
                    s.l(t),
                    ctx.c,
                    num(e20)
                )
            });
        }
    } else {
        let cause = if up {
            "BARS_SHORT"
        } else {
            trend_cause(&s, t, true)
        };
        ctx.absent("C1_HOLY_GRAIL", cause, || trend_detail(&s, t));
    }
    // C2 EMA10/21 surfing pullback in the trend template, met before the touch (decision D-1 (A)):
    // the low still over the EMA, the close within 1 ATR of it — the limit at the EMA takes the
    // first touch.
    if template {
        for (code_w, w) in [(10usize, 10usize), (21, 21)] {
            let code = if code_w == 10 {
                "C2_EMA10_PULLBACK"
            } else {
                "C2_EMA21_PULLBACK"
            };
            let Some(e) = s.ema_c(t, w) else {
                ctx.absent(code, "BARS_SHORT", || {
                    format!("{} bars, EMA{w} needs {w}", t + 1)
                });
                continue;
            };
            let ema_detail = || {
                format!(
                    "low {:.2}, close {:.2}, EMA{w} {e:.2}: close {:.2} ATR over it (within 1, the low still over it)",
                    s.l(t),
                    ctx.c,
                    (ctx.c - e) / atr
                )
            };
            if s.l(t) > e && ctx.c - e <= atr {
                if let Some((x_at, x)) = swing_low_under(&s, t, e, 60) {
                    sink.emit(
                        ctx.hit(code, A::Pullback, "S03s", T::LimitAtLine, e, x, false),
                        |h| {
                            Geo::new(h, t, t, x_at)
                                .ma(|i| s.ema_c(i, w), e)
                                .pivot(Some(x_at), x, PivotLabel::SwingLow)
                                .done()
                        },
                    );
                } else {
                    ctx.absent(code, "NO_SWING_LOW", || {
                        format!(
                            "{}; no confirmed swing low under it in 60 bars",
                            ema_detail()
                        )
                    });
                }
                if code_w == 10 {
                    ctx.absent("C2_EMA21_PULLBACK", "EMA10_MET_FIRST", ema_detail);
                }
                break;
            }
            let cause = if s.l(t) > e { "MA_FAR" } else { "MA_TOUCHED" };
            ctx.absent(code, cause, ema_detail);
        }
    } else {
        for code in ["C2_EMA10_PULLBACK", "C2_EMA21_PULLBACK"] {
            template_absent(&ctx, code, bars.len(), tt);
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
        } else if ctx.explain {
            let cause = first_failed(
                &[
                    (broke, "NO_RECENT_BREAKOUT"),
                    (first, "NOT_FIRST_TOUCH"),
                    (s.l(t) > m50, "MA_TOUCHED"),
                    (ctx.c - m50 <= atr, "MA_FAR"),
                ],
                "NO_SWING_LOW",
            );
            ctx.absent("C3_SMA50_FIRST_TOUCH", cause, || {
                format!(
                    "55-bar breakout close in the last 60 bars: {broke}; the last 20 lows over SMA50: {first}; low {:.2}, close {:.2}, SMA50 {m50:.2}: close {:.2} ATR over it (within 1)",
                    s.l(t),
                    ctx.c,
                    (ctx.c - m50) / atr
                )
            });
        }
    } else {
        let cause = if up {
            "BARS_SHORT"
        } else {
            trend_cause(&s, t, true)
        };
        ctx.absent("C3_SMA50_FIRST_TOUCH", cause, || {
            format!("{}; C3 reads 121 bars", trend_detail(&s, t))
        });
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
        } else {
            let cause = first_failed(
                &[(p + 2 <= t, "NO_PULLBACK"), (attempts == 1, "NOT_H2")],
                "SIGNAL_BAR_HIGHER",
            );
            ctx.absent("C5_H2_PULLBACK", cause, || {
                format!(
                    "the 20-bar high {:.2} is {} bars back; {attempts} attempts up since (H2 needs 1); judged high {:.2} vs {:.2} the bar before",
                    s.h(p),
                    t - p,
                    s.h(t),
                    s.h(t - 1)
                )
            });
        }
    } else if template {
        ctx.absent("C5_H2_PULLBACK", "BARS_SHORT", || {
            format!("{} bars, need 22", t + 1)
        });
    } else {
        template_absent(&ctx, "C5_H2_PULLBACK", bars.len(), tt);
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
    } else if ctx.explain {
        let (cause, detail) = c6_absent(&ohlcv, money_floor, supports.is_empty());
        ctx.absent("C6_SURGE_PULLBACK", cause, || detail);
    }

    // ── E. reversal ──
    // E1 Wyckoff spring: a low under a tested support's bottom, the close back over it within 2
    // bars ([`spring`]); E = the bottom, X = the spring's low.
    let sprung = spring(bars, &s, t);
    if ctx.explain
        && let Err(why) = &sprung
    {
        let (cause, detail) = match *why {
            SpringWhy::NoZones => (
                "NO_ZONES",
                "the zones before the last 5 bars could not be built".to_string(),
            ),
            SpringWhy::NoTestedSupport => (
                "NO_TESTED_SUPPORT",
                "no ACTIVE support touched twice as of the bar before the last 5".to_string(),
            ),
            SpringWhy::NoPierce { floors } => (
                "NO_SPRING",
                format!(
                    "no low of the last 5 bars pierced one of {floors} tested supports after a close on it"
                ),
            ),
            SpringWhy::NotReclaimed { bottom, at } => (
                "NOT_RECLAIMED",
                format!(
                    "the low {} bars ago pierced the support bottom {bottom:.2}; no close back on it within 2 bars",
                    t - at
                ),
            ),
        };
        ctx.absent("E1_SPRING", cause, || detail);
    }
    if let Ok((support, spring_at, spring_low, zone_at)) = sprung {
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
        if ctx.explain {
            // How far each candidate bar got: 0 no breakdown, 1 not reclaimed, 2 support printed
            // under 4 bars before, 3 the setup's condition held (its hit site ran).
            let stage = |k: usize| {
                let support = s.min_l(k - 20, k - 1);
                let printed = s.last_low_at(k - 20, k - 1, support).unwrap_or(k - 1);
                let held = [s.l(k) < support, ctx.c > support, k - printed >= 4];
                (
                    held.iter().take_while(|h| **h).count(),
                    support,
                    k - printed,
                )
            };
            let (before, judged) = (stage(t - 1), stage(t));
            if before.0 < 3 && judged.0 < 3 {
                let (n, support, back) = if judged.0 >= before.0 { judged } else { before };
                let cause = ["NO_BREAKDOWN", "NOT_RECLAIMED", "SUPPORT_TOO_RECENT"][n];
                ctx.absent("E2_FAILED_BREAKDOWN", cause, || {
                    format!(
                        "prior 20-bar low {support:.2} printed {back} bars before (at least 4); lows of the last 2 bars {:.2}, {:.2}; close {:.2}",
                        s.l(t - 1),
                        s.l(t),
                        ctx.c
                    )
                });
            }
        }
    } else {
        ctx.absent("E2_FAILED_BREAKDOWN", "BARS_SHORT", || {
            format!("{} bars, need 27", t + 1)
        });
    }
    // E3: the CRR engine with the trend reading its contract names (`daily::detect_crr`:
    // `trend_down` = the instrument's `trend_state` is DOWNTREND), read on the bar before the
    // reclaim — the reclaim's own close must not undo the downtrend it reclaims in.
    let trend_down = trend_state(&bars[..t])
        .ok()
        .flatten()
        .map(|state| state == TrendState::Downtrend);
    let crr = daily::detect_crr(&ohlcv, trend_down);
    if ctx.explain && !crr.is_some_and(|cr| cr.is_crr) {
        let (cause, detail) = e3_absent(&ohlcv, trend_down, crr);
        ctx.absent("E3_CRR_RECLAIM", cause, || detail);
    }
    if let Some(cr) = crr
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
    } else if ctx.explain {
        let (r2, m200) = (s.rsi(t, 2), s.sma_c(t, 200));
        let cause = match (r2, m200) {
            (Some(r2), Some(m200)) => first_failed(
                &[
                    (r2 < 10.0, "RSI2_NOT_OVERSOLD"),
                    (ctx.c > m200, "CLOSE_UNDER_SMA200"),
                ],
                "NO_SWING_LOW",
            ),
            _ => "BARS_SHORT",
        };
        ctx.absent("E4_RSI2_OVERSOLD", cause, || {
            format!(
                "RSI(2) {} (under 10); close {:.2} vs SMA200 {} ({} bars, SMA200 needs 200); a confirmed swing low under the close in 60 bars: {}",
                num(r2),
                ctx.c,
                num(m200),
                t + 1,
                swing_low_under(&s, t, ctx.c, 60).is_some()
            )
        });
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
    } else if ctx.explain {
        // The clauses of `ep(t)`, in its order.
        let baseline = s.sma(t - 1, 20, |b| b.volume);
        let cause = first_failed(
            &[
                (t >= 63, "BARS_SHORT"),
                (s.o(t) >= 1.10 * s.c(t - 1), "NO_GAP"),
                (
                    baseline.is_some_and(|v| v > 0.0 && s.v(t) >= 3.0 * v),
                    "VOLUME_LOW",
                ),
                (
                    t < 63 || s.c(t - 1) <= 1.30 * s.c(t - 63),
                    "EXTENDED_BEFORE_GAP",
                ),
            ],
            "STRUCTURE_NOT_FORMED",
        );
        ctx.absent("F1_EPISODIC_PIVOT", cause, || {
            format!(
                "open {:+.1}% over the prior close (need +10%); volume x{} the 20-bar mean (need x3); {} bars",
                (s.o(t) / s.c(t - 1) - 1.0) * 100.0,
                num(baseline.map(|v| s.v(t) / v)),
                t + 1
            )
        });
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
        if ctx.explain {
            // Per EMA: (untouched since the gap day, the close within 1 ATR over it).
            let read = |w: usize| {
                s.ema_c(t, w).map(|e| {
                    let untouched =
                        (k + 1..=t).all(|i| s.ema_c(i, w).is_some_and(|ei| s.l(i) > ei));
                    (untouched, ctx.c - e <= atr, e)
                })
            };
            let (r10, r20) = (read(10), read(20));
            let met = |r: Option<(bool, bool, f64)>| r.is_some_and(|(u, near, _)| u && near);
            if !(met(r10) || met(r20)) {
                let untouched = |r: Option<(bool, bool, f64)>| r.is_some_and(|(u, _, _)| u);
                let cause = if untouched(r10) || untouched(r20) {
                    "MA_FAR"
                } else {
                    "MA_TOUCHED"
                };
                ctx.absent("F2_POST_GAP_PULLBACK", cause, || {
                    format!(
                        "episodic pivot {} bars ago; EMA10 {} untouched {}, EMA20 {} untouched {}; close {:.2} (within 1 ATR over the EMA)",
                        t - k,
                        num(r10.map(|r| r.2)),
                        untouched(r10),
                        num(r20.map(|r| r.2)),
                        untouched(r20),
                        ctx.c
                    )
                });
            }
        }
    } else if t > 21 {
        ctx.absent("F2_POST_GAP_PULLBACK", "NO_RECENT_EPISODIC_PIVOT", || {
            "no episodic pivot (a 10% gap up on 3x volume, not extended) in the last 20 bars"
                .to_string()
        });
    } else {
        ctx.absent("F2_POST_GAP_PULLBACK", "BARS_SHORT", || {
            format!("{} bars, need 23", t + 1)
        });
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
    } else if ctx.explain {
        let (cause, detail) = f3_absent(&ohlcv);
        ctx.absent("F3_GAPDOWN_RECLAIM", cause, || detail);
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
    } else if ctx.explain {
        let down = downtrend(&s, t);
        let tested: Vec<&Zone> = supports
            .iter()
            .copied()
            .filter(|z| z.state == ZoneState::Active && z.touches >= 2)
            .collect();
        let cause = if !down {
            trend_cause(&s, t, false)
        } else if zone_set.is_none() {
            "NO_ZONES"
        } else if tested.is_empty() {
            "NO_TESTED_SUPPORT"
        } else {
            "NO_ZONE_IN_REACH"
        };
        ctx.absent("D3_DOWNTREND_SUPPORT_LADDER", cause, || {
            match tested.first() {
                Some(&z) if down => nearest_zone_detail(z, ctx.c, atr),
                _ => format!(
                    "{}; {} ACTIVE supports touched twice",
                    trend_detail(&s, t),
                    tested.len()
                ),
            }
        });
    }
    // ── FLOW-1018 setups (rule `.8`, 2026-10-18 — 정민님 10-18 #2) ──
    // One pivot rule (the zigzag every setup here reads, over the bars before the judged one).
    let swings = pyf::detect_swings(&s.b[..t], &SwingParams::default());
    let active_supports: Vec<&Zone> = supports
        .iter()
        .copied()
        .filter(|z| z.state == ZoneState::Active)
        .collect();
    // C7 Fibonacci 0.618 retracement (Fischer 1993, Murphy 1999 — the level `Hh − r (Hh − L)` of
    // the last completed up-leg; LuxAlgo `fib-retracement` for the anchors): in the pullback
    // uptrend, the latest confirmed swing is a high Hh over the swing high before it (a structure
    // break), its leg from the confirmed swing low L between them at least `C7_IMPULSE_ATR` ATR
    // long, no high over Hh and no close under F786 less the buffer since Hh, the close back at or
    // under F500 + READY_ATR ATR. E = F618; X = the nearest structure under F618 within the leg —
    // the highest ACTIVE support zone bottom in [L, F618), else L (STRATEGY §4-1: X is a
    // structure, never a bare ratio — F786 is drawn, not traded).
    match swings.as_slice() {
        [.., ph, l, h] if ph.kind == Kind::High && l.kind == Kind::Low && h.kind == Kind::High => {
            let up = uptrend(&s, t);
            let range = h.price - l.price;
            let fib = |r: f64| h.price - r * range;
            let (f500, f618, f786) = (fib(0.5), fib(C7_RATIO), fib(0.786));
            let broke = h.price > ph.price;
            let long = range >= C7_IMPULSE_ATR * atr;
            let no_new_high = s.max_h(h.idx + 1, t) <= h.price;
            let held = (h.idx + 1..=t).all(|i| s.c(i) >= f786 * (1.0 - X_BUFFER));
            let back = ctx.c <= f500 + READY_ATR * atr;
            if up && broke && long && no_new_high && held && back {
                let zone = active_supports
                    .iter()
                    .filter(|z| {
                        let lo = to_f64(z.lo);
                        lo >= l.price && lo < f618
                    })
                    .max_by(|a, b| to_f64(a.lo).total_cmp(&to_f64(b.lo)));
                let (x, x_at) = zone.map_or((l.price, l.idx), |z| (to_f64(z.lo), z.created_idx));
                sink.emit(
                    ctx.hit(
                        "C7_FIB_618_RETRACE",
                        A::Pullback,
                        "S12",
                        T::LimitAtLine,
                        f618,
                        x,
                        false,
                    ),
                    |hit| {
                        Geo::new(hit, t, h.idx, x_at)
                            .line(LineRole::Fib, (h.idx, f500), (t, f500))
                            .line(LineRole::Fib, (h.idx, f786), (t, f786))
                            .pivot(Some(l.idx), l.price, PivotLabel::SwingLow)
                            .pivot(Some(h.idx), h.price, PivotLabel::SwingHigh)
                            .done()
                    },
                );
            } else if ctx.explain {
                let cause = if up {
                    first_failed(
                        &[
                            (broke, "NO_STRUCTURE_BREAK"),
                            (long, "NO_IMPULSE"),
                            (no_new_high, "NEW_HIGH_SINCE"),
                            (held, "RETRACE_TOO_DEEP"),
                        ],
                        "RETRACE_SHALLOW",
                    )
                } else {
                    trend_cause(&s, t, true)
                };
                ctx.absent("C7_FIB_618_RETRACE", cause, || {
                    format!(
                        "leg L {:.2} (bar {}) to Hh {:.2} (bar {}), {:.2} ATR (need {C7_IMPULSE_ATR}); prior swing high {:.2}; F500 {f500:.2}, F618 {f618:.2}, F786 {f786:.2}; close {:.2}",
                        l.price,
                        l.idx,
                        h.price,
                        h.idx,
                        range / atr,
                        ph.price,
                        ctx.c
                    )
                });
            }
        }
        _ => ctx.absent("C7_FIB_618_RETRACE", "NO_IMPULSE", || {
            format!(
                "{} confirmed swings: they do not end with a high, a low and a high (no completed up-leg)",
                swings.len()
            )
        }),
    }
    // C8 fair-value gap fill (ICT — Huddleston; `structure::fvg` is the definition and its
    // completed-bar timing; LuxAlgo `fair-value-gap` for the entry at the consequent encroachment
    // and the invalidation past the far edge): in the pullback uptrend, the latest bullish gap
    // confirmed within `C8_GAP_LOOKBACK` bars, at least `C8_MIN_GAP_ATR` ATR wide, not inverted (no
    // close under its low since), whose displacement bar closed over the confirmed swing high
    // before it (the significance filter: a gap that broke structure). E = its midpoint, X = its
    // low.
    match chart_gaps(bars, 14, C8_MIN_GAP_ATR) {
        Ok(gaps) => {
            let up = uptrend(&s, t);
            let recent: Vec<&FairValueGap> = gaps
                .iter()
                .filter(|g| g.direction == Bias::Bull && g.confirmed_idx + C8_GAP_LOOKBACK >= t)
                .collect();
            let live: Vec<&FairValueGap> = recent
                .iter()
                .copied()
                .filter(|g| g.invalidated_idx.is_none())
                .collect();
            let broke_structure = |g: &FairValueGap| {
                pyf::detect_swings(&s.b[..g.created_idx], &SwingParams::default())
                    .iter()
                    .rev()
                    .find(|w| w.kind == Kind::High)
                    .is_some_and(|w| s.c(g.created_idx) > w.price)
            };
            let gap = live.iter().rev().copied().find(|g| broke_structure(g));
            if up && let Some(g) = gap {
                let (lo, hi) = (to_f64(g.lo), to_f64(g.hi));
                let ce = (lo + hi) / 2.0;
                sink.emit(
                    ctx.hit(
                        "C8_FVG_FILL",
                        A::Pullback,
                        "S12",
                        T::LimitAtLine,
                        ce,
                        lo,
                        false,
                    ),
                    |hit| {
                        Geo::new(hit, t, g.created_idx, g.created_idx)
                            .rect(BoxRole::Gap, g.created_idx, t, lo, hi)
                            .pivot(
                                Some(g.created_idx),
                                s.c(g.created_idx),
                                PivotLabel::Breakout,
                            )
                            .done()
                    },
                );
            } else if ctx.explain {
                let cause = if !up {
                    trend_cause(&s, t, true)
                } else if recent.is_empty() {
                    "NO_BULL_GAP"
                } else if live.is_empty() {
                    "GAP_INVERTED"
                } else {
                    "NO_STRUCTURE_BREAK"
                };
                ctx.absent("C8_FVG_FILL", cause, || {
                    format!(
                        "{} bullish gaps of at least {C8_MIN_GAP_ATR} ATR in the last {C8_GAP_LOOKBACK} bars, {} not inverted, none whose displacement close broke the swing high before it; {}",
                        recent.len(),
                        live.len(),
                        trend_detail(&s, t)
                    )
                });
            }
        }
        Err(e) => ctx.absent("C8_FVG_FILL", "DETECTOR_ERROR", || {
            format!("chart_gaps: {e}")
        }),
    }
    // D4 trendline support (Edwards & Magee; `structure::trendline` — same-side pivot pairs, at
    // least three touches, un-penetrated, the as-of projection one bar on): the rising support line
    // of the last `lookback_bars` bars, the judged close at or over the line less its touch
    // tolerance, the latest confirmed swing low on the line (within the tolerance) at least
    // `D4_TOUCH_GAP` bars back. E = the projection one bar on; X = that swing low.
    let fit = match wilder_atr(bars, 14) {
        Ok(Some(a)) => compute_trendlines(bars, bars[t].close(), a, None),
        Ok(None) => Ok(None),
        Err(e) => Err(e),
    };
    match fit {
        Ok(Some(TrendlineResult {
            support_fit: Some(f),
            ..
        })) if f.slope > 0.0 => {
            let p = TrendlineParams::default();
            let w0 = bars.len() - bars.len().min(p.lookback_bars);
            let at = |i: usize| f.intercept + f.slope * (i - w0) as f64;
            let tol = p.touch_tol_atr_mult * atr;
            let e = to_f64(f.value);
            let on_line = ctx.c >= at(t) - tol;
            let pivot = swings
                .iter()
                .rev()
                .find(|w| w.kind == Kind::Low && w.idx >= w0 && (w.price - at(w.idx)).abs() <= tol);
            let aged = pivot.is_some_and(|w| t - w.idx >= D4_TOUCH_GAP);
            if on_line
                && aged
                && let Some(w) = pivot
            {
                sink.emit(
                    ctx.hit(
                        "D4_TRENDLINE_SUPPORT",
                        A::Support,
                        "S12",
                        T::LimitAtLine,
                        e,
                        w.price,
                        false,
                    ),
                    |hit| {
                        Geo::new(hit, t, t, w.idx)
                            .line(LineRole::Lower, (w0, at(w0)), (t, at(t)))
                            .pivot(Some(w.idx), w.price, PivotLabel::SwingLow)
                            .done()
                    },
                );
            } else if ctx.explain {
                let cause = if !on_line {
                    "TRENDLINE_BROKEN"
                } else if pivot.is_none() {
                    "NO_LINE_PIVOT"
                } else {
                    "TOUCH_TOO_RECENT"
                };
                ctx.absent("D4_TRENDLINE_SUPPORT", cause, || {
                    format!(
                        "line {:.2} at the judged bar, {e:.2} one bar on, slope {:.4}/bar, {} touches; close {:.2}, tolerance {tol:.2}; last swing low on it {}",
                        at(t),
                        f.slope,
                        f.touches,
                        ctx.c,
                        pivot.map_or("none".to_string(), |w| format!(
                            "{:.2} at bar {} ({} bars back, need {D4_TOUCH_GAP})",
                            w.price,
                            w.idx,
                            t - w.idx
                        ))
                    )
                });
            }
        }
        Ok(Some(r)) => {
            let cause = if r.support_fit.is_some() {
                "TRENDLINE_FLAT"
            } else {
                "NO_TRENDLINE"
            };
            ctx.absent("D4_TRENDLINE_SUPPORT", cause, || {
                format!(
                    "support line {}",
                    r.support_fit.map_or("absent".to_string(), |f| format!(
                        "slope {:.4}/bar",
                        f.slope
                    ))
                )
            });
        }
        Ok(None) => ctx.absent("D4_TRENDLINE_SUPPORT", "NO_TRENDLINE", || {
            "no ATR or too few bars for a trendline".to_string()
        }),
        Err(e) => ctx.absent("D4_TRENDLINE_SUPPORT", "DETECTOR_ERROR", || {
            format!("compute_trendlines: {e}")
        }),
    }
    // E5 early uptrend (상승초입 — Weinstein 1988 stage 1 → 2; Dow's trend change; LuxAlgo
    // `change-of-character`: a lone CHoCH is a warning, the entry is the break of structure after
    // the first higher low): the confirmed swings end high H0, low L0, high LH, low LL, high Hc,
    // low HL with LH under H0 and LL under L0 (a down structure), a close over LH between LL and Hc
    // (the CHoCH, a body close), HL over LL (the first higher low), and no close over Hc since HL.
    // E = Hc (T2: the break of structure in the new direction), X = HL.
    match swings.as_slice() {
        [.., h0, l0, lh, ll, hc, hl]
            if [h0, lh, hc].iter().all(|w| w.kind == Kind::High)
                && [l0, ll, hl].iter().all(|w| w.kind == Kind::Low) =>
        {
            let down = lh.price < h0.price && ll.price < l0.price;
            let choch = (ll.idx + 1..=hc.idx).any(|i| s.c(i) > lh.price);
            let higher_low = hl.price > ll.price;
            let fresh = (hl.idx + 1..t).all(|i| s.c(i) <= hc.price);
            if down && choch && higher_low && fresh {
                sink.emit(
                    ctx.hit(
                        "E5_EARLY_UPTREND_BOS",
                        A::Reversal,
                        "S13",
                        T::LineCross,
                        hc.price,
                        hl.price,
                        ctx.c > hc.price,
                    ),
                    |hit| {
                        Geo::new(hit, t, hc.idx, hl.idx)
                            .pivot(Some(lh.idx), lh.price, PivotLabel::Choch)
                            .pivot(Some(ll.idx), ll.price, PivotLabel::SwingLow)
                            .pivot(Some(hc.idx), hc.price, PivotLabel::SwingHigh)
                            .pivot(Some(hl.idx), hl.price, PivotLabel::SwingLow)
                            .done()
                    },
                );
            } else if ctx.explain {
                let cause = first_failed(
                    &[
                        (down, "NO_DOWN_STRUCTURE"),
                        (choch, "NO_CHOCH"),
                        (higher_low, "NO_HIGHER_LOW"),
                    ],
                    "BREAKOUT_NOT_FRESH",
                );
                ctx.absent("E5_EARLY_UPTREND_BOS", cause, || {
                    format!(
                        "highs H0 {:.2}, LH {:.2}, Hc {:.2}; lows L0 {:.2}, LL {:.2}, HL {:.2}; a close over LH between LL and Hc: {choch}; close {:.2}",
                        h0.price, lh.price, hc.price, l0.price, ll.price, hl.price, ctx.c
                    )
                });
            }
        }
        _ => ctx.absent("E5_EARLY_UPTREND_BOS", "NO_DOWN_STRUCTURE", || {
            format!(
                "{} confirmed swings: not six alternating ones ending on a low",
                swings.len()
            )
        }),
    }
    // F4 adverse-news absorption reclaim (FLOW-1018 §1-5; Wyckoff's absorption, test and sign of
    // strength): an adverse filing of the reduce categories known on a session within the last
    // `F4_EVENT_SESSIONS` sessions (`ScanContext::adverse_days`), a company that passes the quality
    // gate (`ScanContext::quality_ok` — the junk filter and the cash quality, FLOW §1-1), and after
    // the event the confirmed swings low L*, high Hm, low L2 with L2 over L* and no close over Hm
    // since L2. E = Hm (T3: a D1 close over it); X = L* while the stop on it fits the zone setups'
    // cap, else L2 (rule `.5`, as `zone_x`).
    match (extra.adverse_days, extra.quality_ok) {
        (None, _) => ctx.absent("F4_ADVERSE_ABSORB_RECLAIM", "EVENTS_UNSTATED", || {
            "no adverse filing feed was given to the judge".to_string()
        }),
        (Some(_), None) => ctx.absent("F4_ADVERSE_ABSORB_RECLAIM", "QUALITY_UNSTATED", || {
            "the quality gate (junk filter and cash quality) was not given".to_string()
        }),
        (Some(_), Some(false)) => ctx.absent("F4_ADVERSE_ABSORB_RECLAIM", "QUALITY_FAILED", || {
            "the company fails the quality gate".to_string()
        }),
        (Some(adverse), Some(true)) => {
            let known = adverse.iter().copied().filter(|&d| d <= days[t]).max();
            let i0 = known.and_then(|d| days.iter().position(|&day| day >= d));
            let after: Vec<pyf::Swing> = match i0 {
                Some(i0) if t - i0 <= F4_EVENT_SESSIONS => {
                    swings.iter().copied().filter(|w| w.idx >= i0).collect()
                }
                _ => Vec::new(),
            };
            let shaped = after
                .iter()
                .position(|w| w.kind == Kind::Low)
                .and_then(|k| match after.get(k..k + 3) {
                    Some(&[a, b, c]) if b.kind == Kind::High && c.kind == Kind::Low => {
                        Some((a, b, c))
                    }
                    _ => None,
                });
            match shaped {
                Some((l1, hm, l2))
                    if l2.price > l1.price && (l2.idx + 1..t).all(|i| s.c(i) <= hm.price) =>
                {
                    let cap = f64::from(ZONE_STOP_WIDTH_CAP_PPM) / 1_000_000.0;
                    let fits = |x: f64| hm.price - (x - H_ATR * atr) <= cap * hm.price;
                    let (x, x_at) = if fits(l1.price) {
                        (l1.price, l1.idx)
                    } else {
                        (l2.price, l2.idx)
                    };
                    let event_at = i0.unwrap_or(l1.idx);
                    sink.emit(
                        ctx.hit(
                            "F4_ADVERSE_ABSORB_RECLAIM",
                            A::Event,
                            "S14",
                            T::CloseConfirm,
                            hm.price,
                            x,
                            ctx.c >= hm.price,
                        ),
                        |hit| {
                            Geo::new(hit, t, hm.idx, x_at)
                                .pivot(Some(event_at), s.c(event_at), PivotLabel::EventDay)
                                .pivot(Some(l1.idx), l1.price, PivotLabel::SwingLow)
                                .pivot(Some(hm.idx), hm.price, PivotLabel::SwingHigh)
                                .pivot(Some(l2.idx), l2.price, PivotLabel::SwingLow)
                                .done()
                        },
                    );
                }
                _ if ctx.explain => {
                    let cause = match (i0, shaped) {
                        (None, _) => "NO_ADVERSE_EVENT",
                        (Some(i0), _) if t - i0 > F4_EVENT_SESSIONS => "NO_ADVERSE_EVENT",
                        (_, None) => "NO_ABSORPTION",
                        (_, Some((l1, _, l2))) if l2.price <= l1.price => "NO_HIGHER_LOW",
                        _ => "BREAKOUT_NOT_FRESH",
                    };
                    ctx.absent("F4_ADVERSE_ABSORB_RECLAIM", cause, || {
                        format!(
                            "latest adverse filing known on day {}; event bar {}; {} confirmed swings after it (need a low, a high and a higher low within {F4_EVENT_SESSIONS} sessions)",
                            known.map_or("none".to_string(), |d| d.to_string()),
                            i0.map_or("none".to_string(), |i| i.to_string()),
                            after.len()
                        )
                    });
                }
                _ => {}
            }
        }
    }
    ctx.into_explained()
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

// ── why a structure did not form ([`scan_explain`]) ─────────────────────────

/// The cause of the first clause of `clauses` that does not hold (`(held, cause)`, in the
/// detector's order), else `otherwise` — a clause read as the detector reads it (a NaN fails).
fn first_failed(clauses: &[(bool, &'static str)], otherwise: &'static str) -> &'static str {
    clauses
        .iter()
        .find(|(held, _)| !held)
        .map_or(otherwise, |&(_, cause)| cause)
}

/// A detail's number: two decimals, or `none` when the value has no reading.
fn num(value: Option<f64>) -> String {
    value.map_or_else(|| "none".to_string(), |v| format!("{v:.2}"))
}

/// D1's contraction as ratios: the last 3 bars' mean range and mean volume over the 20 bars'
/// before them (under 1 = contracting, [`contracting`]); `None` under 23 bars.
fn contraction(s: &S, t: usize) -> Option<(f64, f64)> {
    if t < 22 {
        return None;
    }
    let mean = |from: usize, to: usize, f: &dyn Fn(usize) -> f64| {
        (from..=to).map(f).sum::<f64>() / (to + 1 - from) as f64
    };
    let range = |i: usize| s.h(i) - s.l(i);
    let volume = |i: usize| s.v(i);
    Some((
        mean(t - 2, t, &range) / mean(t - 22, t - 3, &range),
        mean(t - 2, t, &volume) / mean(t - 22, t - 3, &volume),
    ))
}

/// The trend template's cause for a setup it gates (A3 cup / VCP / flat, C2, C4, C5): no reading
/// under its 252 bars, else the grade and the criteria that failed.
fn template_absent(ctx: &Ctx, setup: &'static str, bars: usize, tt: Option<TrendTemplate>) {
    const CRITERIA: [&str; 7] = [
        "close over SMA150 and SMA200",
        "SMA150 over SMA200",
        "SMA200 rising over 22 bars",
        "SMA50 over SMA150 and SMA200",
        "close over SMA50",
        "close at least 30% over the 52-week low",
        "close within 25% of the 52-week high",
    ];
    match tt {
        Some(tt) => ctx.absent(setup, "TREND_TEMPLATE_FAIL", || {
            let failed: Vec<String> = tt
                .criteria
                .iter()
                .zip(CRITERIA)
                .enumerate()
                .filter(|(_, (held, _))| !**held)
                .map(|(i, (_, name))| format!("{} {name}", i + 1))
                .collect();
            format!(
                "{}, {}/7 met; failed: {}",
                tt.grade.tag(),
                tt.criteria_met,
                failed.join("; ")
            )
        }),
        None if bars < TREND_TEMPLATE_MIN_BARS => ctx.absent(setup, "BARS_SHORT", || {
            format!("{bars} bars, the trend template needs {TREND_TEMPLATE_MIN_BARS}")
        }),
        None => ctx.absent(setup, "NO_TEMPLATE_READING", || {
            "the trend template has no reading (a non-positive price or a flat 52-week window)"
                .to_string()
        }),
    }
}

/// An A3 base's cause: its detector's first reason ([`bases_v2`], `Err(reasons)`) as a code, every
/// reason in the detail.
fn base_absent(ctx: &Ctx, setup: &'static str, reasons: &[&'static str]) {
    let cause = match reasons.first().copied().unwrap_or("") {
        "no_swing_high_in_reach" | "no_base" => "NO_BASE",
        "already_above_the_base_start" => "ABOVE_BASE_START",
        "too_few_contractions" => "NO_CONTRACTION",
        "too_many_contractions" => "TOO_MANY_CONTRACTIONS",
        "a_contraction_widened_past_the_tolerance"
        | "contractions_not_tightening"
        | "last_two_not_strictly_tightening" => "CONTRACTIONS_NOT_TIGHTENING",
        "final_contraction_not_tight" | "final_not_shallower_than_first" => {
            "FINAL_CONTRACTION_WIDE"
        }
        "no_volume_dryup" | "second_low_not_on_lighter_volume" => "NO_VOLUME_DRYUP",
        "undercut_the_last_contraction_low" | "undercut_the_second_low" => "BASE_LOW_UNDERCUT",
        "no_cup" => "NO_CUP",
        "no_right_rim" => "NO_RIGHT_RIM",
        "right_rim_too_low" => "RIGHT_RIM_LOW",
        "cup_too_short" => "CUP_TOO_SHORT",
        "cup_depth_out_of_range" => "CUP_DEPTH_OUT_OF_RANGE",
        "handle_too_short" => "HANDLE_TOO_SHORT",
        "handle_too_deep" => "HANDLE_TOO_DEEP",
        "handle_in_lower_half" => "HANDLE_LOW_IN_CUP",
        "base_too_short" => "BASE_TOO_SHORT",
        "base_too_deep" | "too_deep" => "BASE_TOO_DEEP",
        "no_prior_advance" | "no_prior_uptrend" => "NO_PRIOR_ADVANCE",
        "not_a_w_after_the_left_high" => "NO_W_SHAPE",
        "middle_peak_not_under_the_left_high" => "MIDDLE_PEAK_HIGH",
        "second_low_broke_the_first" => "SECOND_LOW_BROKE",
        "close_not_over_sma200" => "CLOSE_UNDER_SMA200",
        "sma200_falling" => "MA_NOT_RISING",
        "sma200_unknown" => "BARS_SHORT",
        _ => "STRUCTURE_NOT_FORMED",
    };
    ctx.absent(setup, cause, || {
        format!("base rejected: {}", reasons.join(", "))
    });
}

/// A2's or D1's cause from the rectangle's reasons: the first reason not in `allowed`.
fn box_reason_cause(reasons: &[&'static str], allowed: &[&str]) -> &'static str {
    match reasons
        .iter()
        .copied()
        .find(|why| !allowed.contains(why))
        .unwrap_or("")
    {
        "close_below_trend" => "CLOSE_UNDER_TREND_MA",
        "too_few_top_touches" | "too_few_bottom_touches" => "BOX_TOUCHES_SHORT",
        "box_too_narrow" => "BOX_TOO_NARROW",
        "box_too_wide" => "BOX_TOO_WIDE",
        "touches_not_alternating" => "BOX_NOT_ALTERNATING",
        _ => "STRUCTURE_NOT_FORMED",
    }
}

/// What the rectangle detector read, for A2's and D1's detail.
fn box_detail(r: &RectangleFacts, close: f64, bottom: f64, atr: f64) -> String {
    format!(
        "box {}, width {:.1}%, touches {} top / {} bottom, close {:+.1}% vs the top and {:.2} ATR over the bottom rail {bottom:.2} (close {close:.2}); reasons: {}",
        r.state.label(),
        r.box_width * 100.0,
        r.top_touches,
        r.bottom_touches,
        r.close_vs_top * 100.0,
        (close - bottom) / atr,
        r.reasons.join(", ")
    )
}

/// The cause of a failed [`uptrend`] (`up`) or [`downtrend`] filter: `BARS_SHORT` while SMA200
/// has no reading.
fn trend_cause(s: &S, t: usize, up: bool) -> &'static str {
    if s.sma_c(t, 200).is_none() {
        "BARS_SHORT"
    } else if up {
        "NOT_UPTREND"
    } else {
        "NOT_DOWNTREND"
    }
}

/// What [`uptrend`] / [`downtrend`] read.
fn trend_detail(s: &S, t: usize) -> String {
    format!(
        "close {:.2}, SMA50 {}, SMA200 {} ({} bars)",
        s.c(t),
        num(s.sma_c(t, 50)),
        num(s.sma_c(t, 200)),
        t + 1
    )
}

/// The nearest support zone's distance from the close, for a zone setup out of reach (the close
/// in the zone or within READY_ATR over its top).
fn nearest_zone_detail(z: &Zone, close: f64, atr: f64) -> String {
    let (lo, hi) = (to_f64(z.lo), to_f64(z.hi));
    format!(
        "nearest support [{lo:.2}, {hi:.2}] {}, {} touches: close {close:.2} is {:.2} ATR over its top (within 0.5) and {:.2} ATR over its bottom",
        z.state.code(),
        z.touches,
        (close - hi) / atr,
        (close - lo) / atr
    )
}

/// C6's cause and detail: no stated floor, the detector's reading, the floor (a surge that clears
/// every condition but the money floor), the pullback tier, a support zone.
fn c6_absent(
    ohlcv: &[Ohlcv],
    money_floor: Option<f64>,
    no_support: bool,
) -> (&'static str, String) {
    let Some(floor) = money_floor else {
        return (
            "MONEY_FLOOR_UNSTATED",
            "the market states no money floor: C6 is not judged".to_string(),
        );
    };
    let m = match daily::detect_momentum_pullback(ohlcv, Some(floor)) {
        Some(daily::Outcome::Decided(m)) => m,
        Some(daily::Outcome::Possible(_)) => {
            return (
                "STRUCTURE_NOT_FORMED",
                "detect_momentum_pullback: no decided reading under a stated floor".to_string(),
            );
        }
        None => {
            return (
                "INVALID_BARS",
                format!(
                    "detect_momentum_pullback: no reading ({} bars, need 40 valid)",
                    ohlcv.len()
                ),
            );
        }
    };
    let Some(surge) = m.surge_idx else {
        // The same detector with no floor to clear: a surge there is one the floor refused.
        let unfloored = match daily::detect_momentum_pullback(ohlcv, Some(0.0)) {
            Some(daily::Outcome::Decided(any)) => any.surge_idx,
            _ => None,
        };
        return match unfloored {
            Some(i) => (
                "MONEY_FLOOR",
                format!(
                    "the surge {} bars ago traded {:.0} (close x volume), under the floor {floor:.0}",
                    ohlcv.len() - 1 - i,
                    ohlcv[i].close * ohlcv[i].volume
                ),
            ),
            None => (
                "NO_SURGE",
                "no bar of the last 20 rose 15% on 5x its 20-bar volume".to_string(),
            ),
        };
    };
    let close = ohlcv[ohlcv.len() - 1].close;
    if !m.is_pullback {
        let peak = ohlcv[surge..]
            .iter()
            .map(|b| b.high)
            .fold(f64::NEG_INFINITY, f64::max);
        return (
            "NOT_PULLBACK",
            format!(
                "surge {} bars ago; close {:.1}% under its high {peak:.2} (tier {}: 8-15% first pullback, 15-30%, 33-55%)",
                ohlcv.len() - 1 - surge,
                (1.0 - close / peak) * 100.0,
                m.tier
            ),
        );
    }
    if no_support {
        return (
            "NO_SUPPORT_ZONE",
            "a pullback after the surge, but no zone acts as support under the close".to_string(),
        );
    }
    (
        "STRUCTURE_NOT_FORMED",
        "every C6 clause read as held".to_string(),
    )
}

/// E3's cause: the CRR engine's clauses in its order (`daily::detect_crr`: the downtrend, the
/// reclaim of the 20 bars' lowest swing low on 1.5x volume, then at least 2 of 3 soft signals —
/// the engine reports neither of those, so `CRR_SOFT_SHORT` is what is left once the rest held).
fn e3_absent(
    ohlcv: &[Ohlcv],
    trend_down: Option<bool>,
    crr: Option<daily::Crr>,
) -> (&'static str, String) {
    let n = ohlcv.len();
    let Some(cr) = crr else {
        return if n < 221 {
            ("BARS_SHORT", format!("{n} bars, the CRR engine needs 221"))
        } else if trend_down.is_none() {
            (
                "NO_TREND_READING",
                "trend_state has no reading on the bars before the judged one".to_string(),
            )
        } else {
            (
                "INVALID_BARS",
                "detect_crr: a non-finite or non-positive bar".to_string(),
            )
        };
    };
    let (prior, close) = (ohlcv[n - 2].close, ohlcv[n - 1].close);
    let rvol = match pyf::avg_volume(&ohlcv[..n - 1], 20) {
        Some(base) if base > 0.0 => ohlcv[n - 1].volume / base,
        _ => 0.0,
    };
    let cause = first_failed(
        &[
            (trend_down == Some(true), "NOT_DOWNTREND"),
            (cr.reclaim_ref > 0.0, "NO_SWING_LOW"),
            (prior < cr.reclaim_ref, "PRIOR_CLOSE_OVER_REF"),
            (close > cr.reclaim_ref, "NOT_RECLAIMED"),
            (rvol >= 1.5, "VOLUME_LOW"),
        ],
        "CRR_SOFT_SHORT",
    );
    (
        cause,
        format!(
            "downtrend {}; reclaim reference (the 20 bars' lowest swing low) {:.2}; prior close {prior:.2}, close {close:.2}; volume x{rvol:.2} (need x1.5); soft signals need 2 of 3",
            trend_down.map_or("none", |down| if down { "yes" } else { "no" }),
            cr.reclaim_ref
        ),
    )
}

/// F3's cause: the Oops engine's clauses (`daily::detect_gapdown_reclaim`, in its order) read on
/// the same inputs, then the open under the prior low and the close back at or over it.
fn f3_absent(ohlcv: &[Ohlcv]) -> (&'static str, String) {
    let n = ohlcv.len();
    if n < 210 {
        return (
            "BARS_SHORT",
            format!("{n} bars, the gap-down engine needs 210"),
        );
    }
    if !pyf::finite_valid(ohlcv) {
        return (
            "INVALID_BARS",
            "a non-finite or inconsistent bar".to_string(),
        );
    }
    let (today, prior) = (ohlcv[n - 1], ohlcv[n - 2]);
    let (Some(ma_long), Some(baseline)) = (
        pyf::sma(&pyf::closes(ohlcv), 200),
        pyf::avg_volume(&ohlcv[..n - 1], 20),
    ) else {
        return (
            "VOLUME_ZERO",
            "no volume baseline over the 20 bars before the judged one".to_string(),
        );
    };
    let gap = if prior.close > 0.0 {
        (today.open - prior.close) / prior.close
    } else {
        0.0
    };
    let range = today.high - today.low;
    let recovery = if range > 0.0 {
        (today.close - today.low) / range
    } else {
        0.0
    };
    let vrat = today.volume / baseline;
    let cause = first_failed(
        &[
            (gap <= -0.03, "NO_GAP"),
            (today.close > today.open, "NOT_GREEN_CLOSE"),
            (recovery >= 0.6, "WEAK_RECOVERY"),
            (vrat >= 2.0, "VOLUME_LOW"),
            (today.close > ma_long, "CLOSE_UNDER_SMA200"),
            (today.open < prior.low, "NOT_UNDER_PRIOR_LOW"),
            (today.close >= prior.low, "NOT_RECLAIMED"),
        ],
        "STRUCTURE_NOT_FORMED",
    );
    (
        cause,
        format!(
            "gap {:+.1}% (need -3% or more), recovery {:.0}% of the range (need 60%), volume x{vrat:.2} (need x2), close {:.2} vs SMA200 {ma_long:.2}, open {:.2} vs the prior low {:.2}",
            gap * 100.0,
            recovery * 100.0,
            today.close,
            today.open,
            prior.low
        ),
    )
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
fn spring(bars: &[Bar], s: &S, t: usize) -> Result<(f64, usize, f64, usize), SpringWhy> {
    let before = t.checked_sub(5).ok_or(SpringWhy::NoZones)?;
    let zones = build_zones(&bars[..=before], None, None).map_err(|_| SpringWhy::NoZones)?;
    let floors: Vec<&Zone> = zones
        .supports()
        .into_iter()
        .filter(|z| z.state == ZoneState::Active && z.touches >= 2)
        .collect();
    if floors.is_empty() {
        return Err(SpringWhy::NoTestedSupport);
    }
    let mut unreclaimed: Option<(f64, usize)> = None;
    for i in (before + 1..=t).rev() {
        let Some(z) = floors
            .iter()
            .find(|z| s.c(i - 1) >= to_f64(z.lo) && s.l(i) < to_f64(z.lo))
        else {
            continue;
        };
        let lo = to_f64(z.lo);
        if !(i..=(i + 2).min(t)).any(|r| s.c(r) >= lo) {
            if unreclaimed.is_none() {
                unreclaimed = Some((lo, i));
            }
            continue;
        }
        // The spring's low: the lowest from the penetration through the judged bar — a low after
        // the recovery is under the spring too (rule `.7`, review A A1-2).
        return Ok((lo, i, s.min_l(i, t), z.created_idx));
    }
    Err(match unreclaimed {
        Some((bottom, at)) => SpringWhy::NotReclaimed { bottom, at },
        None => SpringWhy::NoPierce {
            floors: floors.len(),
        },
    })
}

/// Why [`spring`] found no spring (E1's [`SetupAbsent`] causes).
#[derive(Clone, Copy, Debug)]
enum SpringWhy {
    /// The zones before the last 5 bars could not be built (or there are no 5 bars before).
    NoZones,
    /// No ACTIVE support touched at least twice.
    NoTestedSupport,
    /// No bar of the last 5 pierced a tested support after a close at or over it.
    NoPierce { floors: usize },
    /// The latest piercing bar `at` saw no close back at or over `bottom` within 2 bars.
    NotReclaimed { bottom: f64, at: usize },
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
    const A8: &str = "A8_STAGE2_WEEKLY";
    if n < A8_MIN_WEEKS {
        ctx.absent(A8, "WEEKS_SHORT", || {
            format!("{n} completed weeks, need {A8_MIN_WEEKS}")
        });
        return;
    }
    // The last completed week.
    let w = n - 1;
    let ma = |end: usize| weeks[end + 1 - 30..=end].iter().map(|wk| wk.2).sum::<f64>() / 30.0;
    let (m, m_prev) = (ma(w), ma(w - 4));
    let close = weeks[w].2;
    if !(close > m && m > m_prev) {
        let cause = first_failed(&[(close > m, "CLOSE_UNDER_MA30W")], "MA_NOT_RISING");
        ctx.absent(A8, cause, || {
            format!("weekly close {close:.2}, 30-week average {m:.2} (4 weeks before {m_prev:.2})")
        });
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
        ctx.absent(A8, "BREAKOUT_NOT_FRESH", || {
            format!(
                "base high {base_hi:.2}: the week before already closed over it ({:.2})",
                weeks[w - 1].2
            )
        });
        return;
    }
    if crossed {
        // The breakout week on at least twice the 4 weeks' mean volume before it.
        let mean4 = weeks[w - 4..w].iter().map(|wk| wk.3).sum::<f64>() / 4.0;
        if weeks[w].3 < 2.0 * mean4 {
            ctx.absent(A8, "VOLUME_LOW", || {
                format!(
                    "breakout week volume {:.0} is x{:.2} the 4 weeks' mean (need x2)",
                    weeks[w].3,
                    weeks[w].3 / mean4
                )
            });
            return;
        }
    } else if base_hi - close > 3.0 * ctx.atr {
        // Approaching: within 3 daily ATR under the base high.
        ctx.absent(A8, "BASE_HIGH_FAR", || {
            format!(
                "weekly close {close:.2} is {:.2} daily ATR under the base high {base_hi:.2} (watched within 3)",
                (base_hi - close) / ctx.atr
            )
        });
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
    const A9: &str = "A9_CONVERGING_LINES";
    if hs.len() < 2 || ls.len() < 2 || hs.len() + ls.len() < 5 {
        ctx.absent(A9, "NO_PIVOT", || {
            format!(
                "{} swing highs and {} swing lows in the last 120 bars (need 2 + 2, five in all)",
                hs.len(),
                ls.len()
            )
        });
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
        ctx.absent(A9, "NOT_CONVERGING", || {
            format!("band width {w0:.2} at the first pivot, {w1:.2} now (need at most 0.8 x)")
        });
        return;
    }
    let tol = 0.5 * ctx.atr;
    if hs.iter().any(|p| (p.1 - up(p.0)).abs() > tol)
        || ls.iter().any(|p| (p.1 - lo(p.0)).abs() > tol)
    {
        ctx.absent(A9, "PIVOT_OFF_LINE", || {
            let off = hs
                .iter()
                .map(|p| (p.1 - up(p.0)).abs())
                .chain(ls.iter().map(|p| (p.1 - lo(p.0)).abs()))
                .fold(0.0, f64::max);
            format!(
                "a pivot lies {:.2} ATR off its fitted line (within 0.5)",
                off / ctx.atr
            )
        });
        return;
    }
    let outside = (start as usize..t)
        .filter(|&i| {
            let x = i as f64;
            s.c(i) > up(x) + 0.25 * ctx.atr || s.c(i) < lo(x) - 0.25 * ctx.atr
        })
        .count();
    if outside > 1 {
        ctx.absent(A9, "CLOSES_OUTSIDE", || {
            format!("{outside} closes outside the band by over 0.25 ATR since the first pivot (at most 1)")
        });
        return;
    }
    // A rising wedge — the lower line rising and the upper one too, by more than the pivots'
    // tolerance over the pattern (an upper line flat within it is an ascending triangle's) — breaks
    // down more often than up (Bulkowski): not this setup.
    if ls_ > 0.0 && us * (now - start) > tol {
        ctx.absent(A9, "RISING_WEDGE", || {
            format!(
                "both lines rise: lower {ls_:.4} per bar, upper {:.2} ATR over the pattern",
                us * (now - start) / ctx.atr
            )
        });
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
            Ctx::new(0, 80.5, l, 4.0, false).hit(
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
        let ctx = |c: f64, l: f64| Ctx::new(0, c, l, 4.0, false);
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

    const DAY_NS: i64 = 86_400_000_000_000;

    /// Rows `(open, high, low, close, volume)` → bars (cents) on a weekday calendar from
    /// 2024-01-01, the high and low widened over the body.
    fn bars_of(rows: &[(f64, f64, f64, f64, f64)]) -> (Vec<Bar>, Vec<i32>) {
        let cents = |p: f64| (p * 100.0).round() as i64;
        let px = |c: i64| stock_domain::numeric::Fixed::new(c, 2).expect("a price");
        let mut bars = Vec::with_capacity(rows.len());
        let mut days = Vec::with_capacity(rows.len());
        let mut day: i32 = 19_723; // 2024-01-01 (Monday)
        for (i, &(o, h, l, c, v)) in rows.iter().enumerate() {
            let (o, c) = (cents(o), cents(c));
            let (h, l) = (cents(h).max(o).max(c), cents(l).min(o).min(c));
            bars.push(
                Bar::new(
                    i as i64 * DAY_NS,
                    px(o),
                    px(h),
                    px(l),
                    px(c),
                    v.round() as i64,
                )
                .expect("a valid bar"),
            );
            days.push(day);
            day += if (day + 3).rem_euclid(7) == 4 { 3 } else { 1 };
        }
        (bars, days)
    }

    /// SplitMix64 (the golden corpus' stream): a seeded walk, no dependency.
    struct Rng(u64);

    impl Rng {
        fn next_u64(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        }

        fn unit(&mut self) -> f64 {
            (self.next_u64() >> 11) as f64 / (1_u64 << 53) as f64
        }

        fn between(&mut self, lo: f64, hi: f64) -> f64 {
            lo + (hi - lo) * self.unit()
        }
    }

    /// A seeded walk through drift regimes with gap-ups on heavy volume, reclaimed gap-downs and
    /// money surges (the golden corpus' shapes, shorter).
    fn walk(seed: u64, len: usize) -> (Vec<Bar>, Vec<i32>) {
        const DRIFTS: [f64; 7] = [-0.006, -0.003, 0.0, 0.0, 0.002, 0.004, 0.008];
        let mut rng = Rng(seed);
        let mut close = rng.between(20.0, 150.0);
        let base_volume = rng.between(2.0e5, 2.0e6);
        let (mut drift, mut sigma, mut left) = (0.0, 0.02, 0_usize);
        let mut rows = Vec::with_capacity(len);
        for _ in 0..len {
            if left == 0 {
                drift = DRIFTS[(rng.next_u64() % 7) as usize];
                sigma = rng.between(0.006, 0.03);
                left = 15 + (rng.next_u64() % 90) as usize;
            }
            left -= 1;
            let event = rng.unit();
            let (gap, change, volume) = if event < 0.012 {
                (
                    rng.between(0.10, 0.20),
                    rng.between(-0.02, 0.06),
                    rng.between(3.5, 8.0),
                )
            } else if event < 0.022 {
                (
                    rng.between(-0.08, -0.03),
                    rng.between(0.03, 0.07),
                    rng.between(2.2, 4.0),
                )
            } else if event < 0.03 {
                (
                    rng.between(0.0, 0.03),
                    rng.between(0.15, 0.22),
                    rng.between(5.5, 9.0),
                )
            } else {
                let noise = rng.between(-1.0, 1.0);
                (
                    sigma * 0.25 * noise,
                    drift + sigma * rng.between(-1.7, 1.7),
                    rng.between(0.6, 1.5),
                )
            };
            let open = (close * (1.0 + gap)).max(1.0);
            let next = (open * (1.0 + change)).max(1.0);
            let high = open.max(next) * (1.0 + sigma * rng.unit());
            let low = open.min(next) * (1.0 - sigma * rng.unit());
            rows.push((open, high, low, next, base_volume * volume));
            close = next;
        }
        bars_of(&rows)
    }

    /// SB-69 part 2: every setup of `SETUP_TIMINGS` is a hit, a miss or absent on every call —
    /// absent exactly when it neither hit nor missed, once, with a listed cause and an ASCII
    /// detail, never the unrecorded fallback — and the misses are `scan_misses`' exactly.
    #[test]
    fn explain_partitions_every_setup() {
        let codes: std::collections::BTreeSet<&str> = setup_codes().into_iter().collect();
        assert_eq!(codes.len(), SETUP_CATALOG.len());
        assert_eq!(
            setup_codes().len(),
            codes.len(),
            "setup_codes repeats a code"
        );
        let mut causes = std::collections::BTreeSet::new();
        for seed in [7_u64, 11, 23] {
            let (bars, days) = walk(seed, 420);
            for end in (40..=bars.len()).step_by(29) {
                let (b, d) = (&bars[..end], &days[..end]);
                let floor = Some(0.0);
                let hits = scan(b, d, floor);
                let (misses, absent) = scan_explain(b, d, floor);
                assert_eq!(misses, scan_misses(b, d, floor), "seed {seed} end {end}");
                let hit: std::collections::BTreeSet<&str> = hits.iter().map(|h| h.setup).collect();
                let missed: std::collections::BTreeSet<&str> =
                    misses.iter().map(|m| m.setup).collect();
                let gone: std::collections::BTreeSet<&str> =
                    absent.iter().map(|a| a.setup).collect();
                assert_eq!(gone.len(), absent.len(), "one cause per setup");
                assert!(
                    gone.iter()
                        .all(|g| !(hit.contains(g) || missed.contains(g))),
                    "seed {seed} end {end}: absent and judged"
                );
                let all: std::collections::BTreeSet<&str> = hit
                    .union(&missed)
                    .copied()
                    .chain(gone.iter().copied())
                    .collect();
                assert_eq!(all, codes, "seed {seed} end {end}");
                for a in &absent {
                    assert!(ABSENT_CAUSES.contains(&a.cause), "{} {}", a.setup, a.cause);
                    assert!(a.detail.is_ascii() && !a.detail.is_empty(), "{a:?}");
                    assert_ne!(
                        a.detail, "the detector recorded no cause",
                        "seed {seed} end {end}: {} has an uninstrumented path",
                        a.setup
                    );
                    causes.insert(a.cause);
                }
            }
        }
        // The corpus reaches past the bar-count gates into the detectors' own clauses.
        assert!(causes.len() >= 10, "{causes:?}");
    }

    /// Fewer bars than the judge reads: every setup absent with the count; a calendar that does
    /// not match the bars likewise.
    #[test]
    fn a_short_series_is_bars_short_for_every_setup() {
        let rows = vec![(100.0, 100.2, 99.8, 100.0, 1.0e6); 60];
        let (bars, days) = bars_of(&rows);
        let (misses, absent) = scan_explain(&bars[..59], &days[..59], None);
        assert!(misses.is_empty());
        assert_eq!(absent.len(), SETUP_CATALOG.len());
        assert!(
            absent
                .iter()
                .all(|a| a.cause == "BARS_SHORT" && a.detail == "59 bars, the judge needs 60")
        );
        let (_, absent) = scan_explain(&bars, &days[..59], None);
        assert!(absent.iter().all(|a| a.cause == "DAYS_MISMATCH"));
        assert_eq!(absent.len(), SETUP_CATALOG.len());
        // Nothing is recorded or formatted for the hits' readers.
        assert!(
            judge(
                &bars[..59],
                &days[..59],
                None,
                &ScanContext::NONE,
                false,
                &mut Discard
            )
            .1
            .is_empty()
        );
    }

    /// A flat series: the trend template has a reading and fails (criterion 6 among others), so
    /// every setup it gates states it; no stated money floor is C6's own cause; under the
    /// template's 252 bars the gate states the bar count instead of a fail.
    #[test]
    fn a_flat_series_names_the_template_and_the_floor() {
        let rows = vec![(100.0, 100.2, 99.8, 100.0, 1.0e6); 300];
        let (bars, days) = bars_of(&rows);
        let (_, absent) = scan_explain(&bars, &days, None);
        let of = |absent: &[SetupAbsent], setup: &str| {
            absent
                .iter()
                .find(|a| a.setup == setup)
                .map(|a| (a.cause, a.detail.clone()))
        };
        for setup in [
            "A3_CUP_HANDLE",
            "A3_VCP",
            "A3_FLAT_BASE",
            "C2_EMA10_PULLBACK",
            "C2_EMA21_PULLBACK",
            "C5_H2_PULLBACK",
        ] {
            let (cause, detail) = of(&absent, setup).expect(setup);
            assert_eq!(cause, "TREND_TEMPLATE_FAIL", "{setup}");
            assert!(
                detail.contains("6 close at least 30% over the 52-week low"),
                "{setup}: {detail}"
            );
        }
        assert_eq!(
            of(&absent, "C6_SURGE_PULLBACK").map(|(cause, _)| cause),
            Some("MONEY_FLOOR_UNSTATED")
        );
        // No close under SMA50 / SMA200 either way: neither the pullback uptrend nor D3's
        // downtrend holds on a flat line.
        assert_eq!(
            of(&absent, "C1_HOLY_GRAIL").map(|(cause, _)| cause),
            Some("NOT_UPTREND")
        );
        assert_eq!(
            of(&absent, "D3_DOWNTREND_SUPPORT_LADDER").map(|(cause, _)| cause),
            Some("NOT_DOWNTREND")
        );
        let (_, absent) = scan_explain(&bars[..120], &days[..120], None);
        assert_eq!(
            of(&absent, "C2_EMA10_PULLBACK"),
            Some((
                "BARS_SHORT",
                "120 bars, the trend template needs 252".to_string()
            ))
        );
    }

    /// Every cause the judge names is listed in `ABSENT_CAUSES` and every listed one is named:
    /// the quoted all-caps codes of the judge's source from `Ctx`'s methods on, less the setup
    /// codes, the playbooks and the miss reasons.
    #[test]
    fn every_absent_cause_is_listed() {
        let source = include_str!("setups.rs");
        let from = source.find("impl Ctx {").expect("Ctx");
        let to = source.find("// ── forward tracking").expect("tracking");
        let setups: std::collections::BTreeSet<&str> =
            SETUP_TIMINGS.iter().map(|(s, _)| *s).collect();
        let playbooks: std::collections::BTreeSet<&str> =
            SETUP_CATALOG.iter().map(|(_, _, p)| *p).collect();
        let named: std::collections::BTreeSet<&str> = source[from..to]
            .split('"')
            .skip(1)
            .step_by(2)
            .filter(|q| {
                q.len() > 1
                    && q.as_bytes()[0].is_ascii_uppercase()
                    && q.bytes()
                        .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'_')
            })
            .filter(|q| !setups.contains(q) && !playbooks.contains(q))
            .filter(|q| !["CLOSE_BELOW_X", "LOW_AT_H", "BEYOND_CHASE_CAP"].contains(q))
            .collect();
        let listed: std::collections::BTreeSet<&str> = ABSENT_CAUSES.iter().copied().collect();
        assert_eq!(listed.len(), ABSENT_CAUSES.len(), "a cause listed twice");
        assert_eq!(named, listed);
        assert!(ABSENT_CAUSES.iter().all(|c| c.is_ascii()));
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

    // ── rule `.8` (FLOW-1018 §1-2): the owner's 10-18 setups ──

    /// Bars through `knots` `(bar, close)`: closes linear between the knots, each bar opening at
    /// the close before it, its high and low 0.3 % over and under its body.
    fn path_rows(knots: &[(usize, f64)]) -> Vec<(f64, f64, f64, f64, f64)> {
        let last = knots.last().expect("knots").0;
        let mut closes = vec![0.0; last + 1];
        for w in knots.windows(2) {
            let ((i0, c0), (i1, c1)) = (w[0], w[1]);
            for (i, close) in closes.iter_mut().enumerate().take(i1 + 1).skip(i0) {
                *close = c0 + (c1 - c0) * (i - i0) as f64 / (i1 - i0) as f64;
            }
        }
        let mut rows = Vec::with_capacity(closes.len());
        let mut open = closes[0];
        for &close in &closes {
            rows.push((
                open,
                open.max(close) * 1.003,
                open.min(close) * 0.997,
                close,
                1.0e6,
            ));
            open = close;
        }
        rows
    }

    fn hit_of<'h>(hits: &'h [GeometryHit], setup: &str) -> Option<&'h GeometryHit> {
        hits.iter().find(|g| g.hit.setup == setup)
    }

    fn cause_of(absent: &[SetupAbsent], setup: &str) -> Option<&'static str> {
        absent.iter().find(|a| a.setup == setup).map(|a| a.cause)
    }

    fn pivot_prices(g: &SetupGeometry, label: PivotLabel) -> Vec<f64> {
        g.pivots
            .iter()
            .filter(|p| p.label == label)
            .map(|p| p.price)
            .collect()
    }

    /// Rule `.8`: the five pairs are appended after D3 — every earlier pair keeps its index (the
    /// lake's columns and the runner's facts are keyed on them).
    #[test]
    fn the_10_18_pairs_are_appended_after_d3() {
        assert_eq!(
            SETUP_TIMINGS[32],
            ("D3_DOWNTREND_SUPPORT_LADDER", Timing::LimitAtLine)
        );
        assert_eq!(
            SETUP_TIMINGS[33..],
            [
                ("C7_FIB_618_RETRACE", Timing::LimitAtLine),
                ("C8_FVG_FILL", Timing::LimitAtLine),
                ("D4_TRENDLINE_SUPPORT", Timing::LimitAtLine),
                ("E5_EARLY_UPTREND_BOS", Timing::LineCross),
                ("F4_ADVERSE_ABSORB_RECLAIM", Timing::CloseConfirm),
            ]
        );
        assert_eq!(
            fact_id("E5_EARLY_UPTREND_BOS", Timing::LineCross),
            "e5_early_uptrend_bos_t2"
        );
        assert_eq!(
            catalog("C7_FIB_618_RETRACE"),
            Some((Archetype::Pullback, "S12"))
        );
        assert_eq!(
            catalog("F4_ADVERSE_ABSORB_RECLAIM"),
            Some((Archetype::Event, "S14"))
        );
    }

    /// C7: an up-leg L → Hh that broke the swing high before it, pulled back to F500 — E is the
    /// leg's 0.618 retracement and X a structure under it within the leg (never F786, a ratio).
    #[test]
    fn c7_fib_e_is_618_x_is_the_structure_below() {
        let rows = path_rows(&[
            (0, 50.0),
            (180, 95.0),
            (189, 100.0),
            (199, 94.0),
            (214, 130.0),
            (229, 112.0),
        ]);
        let (bars, days) = bars_of(&rows);
        let hits = scan_with_geometry(&bars, &days, None);
        let g = hit_of(&hits, "C7_FIB_618_RETRACE").expect("a C7 setup");
        let low = pivot_prices(&g.geometry, PivotLabel::SwingLow)[0];
        let high = pivot_prices(&g.geometry, PivotLabel::SwingHigh)[0];
        let f618 = high - C7_RATIO * (high - low);
        let f786 = high - 0.786 * (high - low);
        assert!((g.hit.entry - f618).abs() < 1e-9, "E = F618");
        assert!(
            g.hit.invalidation >= low && g.hit.invalidation < g.hit.entry,
            "X is a structure in [L, F618)"
        );
        assert!(
            g.geometry
                .lines
                .iter()
                .any(|l| l.role == LineRole::Fib && (l.from.level - f786).abs() < 1e-9),
            "F786 is drawn"
        );
        assert_eq!(g.hit.timing, Timing::LimitAtLine);
    }

    /// C7: a leg whose high stayed under the swing high before it broke no structure.
    #[test]
    fn c7_needs_a_structure_break() {
        let rows = path_rows(&[
            (0, 50.0),
            (180, 95.0),
            (189, 110.0),
            (199, 94.0),
            (214, 106.0),
            (229, 100.0),
        ]);
        let (bars, days) = bars_of(&rows);
        let (_, absent) = scan_explain(&bars, &days, None);
        assert_eq!(
            cause_of(&absent, "C7_FIB_618_RETRACE"),
            Some("NO_STRUCTURE_BREAK")
        );
    }

    /// C8: a bullish gap whose displacement close broke the swing high before it, revisited —
    /// E is the gap's midpoint, X its low.
    #[test]
    fn c8_fvg_entry_is_the_midpoint_x_the_low() {
        let mut rows = path_rows(&[(0, 50.0), (200, 100.0), (208, 94.0), (214, 95.0)]);
        rows.push((95.0, 96.0, 94.8, 95.8, 1.0e6));
        rows.push((95.8, 104.5, 95.7, 104.0, 3.0e6));
        rows.push((104.0, 106.0, 99.0, 105.0, 1.5e6));
        let tail = path_rows(&[(0, 105.0), (12, 98.0)]);
        rows.extend(tail.into_iter().skip(1));
        let (bars, days) = bars_of(&rows);
        let hits = scan_with_geometry(&bars, &days, None);
        let g = hit_of(&hits, "C8_FVG_FILL").expect("a C8 setup");
        assert!(
            (g.hit.invalidation - 96.0).abs() < 1e-9,
            "X = the gap's low"
        );
        assert!((g.hit.entry - 97.5).abs() < 1e-9, "E = the gap's midpoint");
        assert!(g.geometry.boxes.iter().any(|b| b.role == BoxRole::Gap));
    }

    /// C8: a gap closed through (inverted) is no setup.
    #[test]
    fn c8_an_inverted_gap_is_no_setup() {
        let mut rows = path_rows(&[(0, 50.0), (200, 100.0), (208, 94.0), (214, 95.0)]);
        rows.push((95.0, 96.0, 94.8, 95.8, 1.0e6));
        rows.push((95.8, 104.5, 95.7, 104.0, 3.0e6));
        rows.push((104.0, 106.0, 99.0, 105.0, 1.5e6));
        let tail = path_rows(&[(0, 105.0), (12, 95.0)]);
        rows.extend(tail.into_iter().skip(1));
        let (bars, days) = bars_of(&rows);
        assert!(hit_of(&scan_with_geometry(&bars, &days, None), "C8_FVG_FILL").is_none());
    }

    /// D4: a rising line through five lows, revisited — E is the kernel's projection one bar on,
    /// X the latest swing low on the line.
    #[test]
    fn d4_trendline_e_is_the_projection_x_the_last_touch() {
        let line = |i: usize| 80.0 + 0.1 * i as f64;
        let mut knots = vec![(0, 100.0)];
        for p in [60_usize, 80, 100, 120, 140] {
            knots.push((p, line(p) + 0.3));
            knots.push((p + 10, line(p + 10) * 1.08));
        }
        knots.push((160, line(160) + 0.3));
        let mut rows = path_rows(&knots);
        for p in [60_usize, 80, 100, 120, 140] {
            rows[p].2 = line(p);
        }
        let (bars, days) = bars_of(&rows);
        let atr = wilder_atr(&bars, 14).expect("atr").expect("an atr");
        let fit = compute_trendlines(&bars, bars[160].close(), atr, None)
            .expect("trendlines")
            .and_then(|r| r.support_fit)
            .expect("a support line");
        let hits = scan_with_geometry(&bars, &days, None);
        let g = hit_of(&hits, "D4_TRENDLINE_SUPPORT").expect("a D4 setup");
        assert!(
            (g.hit.entry - to_f64(fit.value)).abs() < 1e-9,
            "E = the projection"
        );
        assert!(
            (g.hit.invalidation - line(140)).abs() < 0.02,
            "X = the swing low at bar 140"
        );
    }

    /// E5: a down structure, the change of character, the first higher low — E is the CHoCH leg's
    /// high (the break of structure to come), X the higher low.
    #[test]
    fn e5_fires_on_the_break_after_the_first_higher_low() {
        let rows = path_rows(&[
            (0, 100.0),
            (10, 120.0),
            (20, 105.0),
            (30, 115.0),
            (40, 95.0),
            (50, 118.0),
            (60, 108.0),
            (70, 117.0),
        ]);
        let (bars, days) = bars_of(&rows);
        let hits = scan_with_geometry(&bars, &days, None);
        let g = hit_of(&hits, "E5_EARLY_UPTREND_BOS").expect("an E5 setup");
        let highs = pivot_prices(&g.geometry, PivotLabel::SwingHigh);
        let lows = pivot_prices(&g.geometry, PivotLabel::SwingLow);
        assert_eq!(highs, [g.hit.entry], "E = Hc");
        assert_eq!(lows.last(), Some(&g.hit.invalidation), "X = HL");
        assert_eq!(pivot_prices(&g.geometry, PivotLabel::Choch).len(), 1);
        assert_eq!(g.hit.timing, Timing::LineCross);
    }

    /// E5: a lone change of character with no higher low after it is a warning, not a setup.
    #[test]
    fn e5_a_choch_alone_is_not_a_setup() {
        let rows = path_rows(&[
            (0, 100.0),
            (10, 120.0),
            (20, 105.0),
            (30, 115.0),
            (40, 95.0),
            (50, 118.0),
            (60, 93.0),
            (70, 99.0),
        ]);
        let (bars, days) = bars_of(&rows);
        let (_, absent) = scan_explain(&bars, &days, None);
        assert!(
            hit_of(
                &scan_with_geometry(&bars, &days, None),
                "E5_EARLY_UPTREND_BOS"
            )
            .is_none()
        );
        assert!(cause_of(&absent, "E5_EARLY_UPTREND_BOS").is_some());
    }

    /// F4 reads the adverse filings and the quality gate (`ScanContext`): without them it is
    /// absent with the cause; with them, after the event a low, a high and a higher low — E is
    /// that high and X the post-news low unless the stop on it is wider than the cap (then the
    /// higher low).
    #[test]
    fn f4_needs_the_event_and_the_quality_then_the_absorption() {
        let rows = path_rows(&[
            (0, 50.0),
            (150, 100.0),
            (158, 85.0),
            (162, 93.0),
            (165, 88.0),
            (170, 92.8),
        ]);
        let (bars, days) = bars_of(&rows);
        let (_, absent) = scan_explain(&bars, &days, None);
        assert_eq!(
            cause_of(&absent, "F4_ADVERSE_ABSORB_RECLAIM"),
            Some("EVENTS_UNSTATED")
        );
        let event = [days[151]];
        let failed = ScanContext {
            adverse_days: Some(&event),
            quality_ok: Some(false),
        };
        let (_, absent) = scan_explain_in(&bars, &days, None, &failed);
        assert_eq!(
            cause_of(&absent, "F4_ADVERSE_ABSORB_RECLAIM"),
            Some("QUALITY_FAILED")
        );
        let good = ScanContext {
            adverse_days: Some(&event),
            quality_ok: Some(true),
        };
        let hits = scan_with_geometry_in(&bars, &days, None, &good);
        let g = hit_of(&hits, "F4_ADVERSE_ABSORB_RECLAIM").expect("an F4 setup");
        let lows = pivot_prices(&g.geometry, PivotLabel::SwingLow);
        let highs = pivot_prices(&g.geometry, PivotLabel::SwingHigh);
        assert_eq!(highs, [g.hit.entry], "E = the high between the lows");
        assert!(
            lows.contains(&g.hit.invalidation),
            "X is one of the two lows"
        );
        assert!(lows[1] > lows[0], "a higher low");
        assert_eq!(pivot_prices(&g.geometry, PivotLabel::EventDay).len(), 1);
        assert_eq!(scan_in(&bars, &days, None, &good).len(), hits.len());
    }
}
