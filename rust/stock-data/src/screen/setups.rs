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
//! new, and the two setups `.2` could never fire now fire (no row in either
//! market's measurement): D2 counts its zone's source families with the support
//! key levels attached (the zones every other zone setup reads carry none), and
//! E3 (both timings) hands the CRR engine the trend reading its contract names.
//! The other 29 pairs of `.2` judge byte-identically (golden
//! `old_pairs_identical_to_rule_2`), so `.2` candidate files stay valid.
//!
//! Parameters are the originators' or public implementations' defaults (the
//! design's §2 table); none is tuned here. Prices are the bars' tick values as
//! `f64` (statistics, never sent as prices).

use crate::bar::{Bar, to_f64};
use crate::indicators::wilder_atr;
use crate::regime::adx;
use crate::screen::patterns::{bases, daily, reversals};
use crate::screen::pyf::{self, Kind, Ohlcv, SwingParams};
use crate::screen::trend_state::{TrendState, trend_state};
use crate::structure::breakout::{
    Detection, Momentum52wParams, RECTANGLE_BASE_WINDOW, RectangleState, momentum_52w,
    momentum_52w_facts, rectangle, rectangle_facts,
};
use crate::structure::key_levels::{KeyLevelInputs, build_key_levels};
use crate::structure::level_map::KeyLevels;
use crate::structure::swings::SwingKind;
use crate::structure::zones::{Zone, ZoneState, build_zones};

/// The rule version of this module (bump on any change of a definition).
pub const SETUP_RULE: &str = "scan-setups.2026-10-11.3";
/// Distance (in ATR) under which a line is reachable next session.
pub const READY_ATR: f64 = 0.5;
/// Chase cap above a breakout entry line (O'Neil buy range).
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
    /// Intraday buy-stop at `E`, chase cap `E × (1 + CHASE_CAP)`.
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

/// The timing's entry-line proximity on the judged close (`READY_ATR`; owner decision ①), without
/// the `fired` short-cut of [`Bucket::Ready`].
pub fn within_reach(timing: Timing, entry: f64, invalidation: f64, close: f64, atr: f64) -> bool {
    match timing {
        Timing::LineCross | Timing::SignalBar | Timing::OpenRange => {
            (entry - close) <= READY_ATR * atr && close <= entry * (1.0 + CHASE_CAP)
        }
        Timing::LimitAtLine => close >= entry - 0.25 * atr && (close - entry) <= READY_ATR * atr,
        Timing::CloseConfirm => (entry - close) <= READY_ATR * atr && close >= invalidation,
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
    /// A confirmed swing high: A9, a zone member, C5.
    SwingHigh,
    /// A confirmed swing low: A9, a zone member, C2, C3.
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
    /// The low of a short window `X` sits on: C5, E3, E4, F3.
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
        const P: usize = 14;
        if end < P {
            return None;
        }
        let tr = |i: usize| {
            let pc = self.c(i - 1);
            (self.h(i) - self.l(i))
                .max((self.h(i) - pc).abs())
                .max((self.l(i) - pc).abs())
        };
        let mut a = (1..=P).map(tr).sum::<f64>() / P as f64;
        for i in P + 1..=end {
            a = (a * (P as f64 - 1.0) + tr(i)) / P as f64;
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

/// Trend template core (Minervini, RS omitted — it needs the cross-section).
fn trend_ok(s: &S, t: usize) -> bool {
    let (Some(m50), Some(m150), Some(m200)) = (s.sma_c(t, 50), s.sma_c(t, 150), s.sma_c(t, 200))
    else {
        return false;
    };
    let Some(m200_prev) = (t >= 21).then(|| s.sma_c(t - 21, 200)).flatten() else {
        return false;
    };
    let c = s.c(t);
    let hi = s.max_h(t.saturating_sub(251), t);
    c > m150 && c > m200 && m150 > m200 && m200 > m200_prev && c > m50 && c >= 0.75 * hi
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

/// The latest confirmed swing low strictly under `below` within the last `look` bars: its bar
/// and its price.
fn swing_low_under(s: &S, t: usize, below: f64, look: usize) -> Option<(usize, f64)> {
    let from = t.saturating_sub(look);
    let sw = pyf::detect_swings(&s.b[from..t], &SwingParams::default());
    sw.iter()
        .rev()
        .filter(|w| w.kind == Kind::Low && w.price < below)
        .map(|w| (w.idx + from, w.price))
        .next()
}

struct Ctx {
    t: usize,
    c: f64,
    atr: f64,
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
        // Already invalidated on the judged bar: not a candidate.
        if self.c < invalidation * (1.0 - X_BUFFER) {
            return None;
        }
        let ready = fired || within_reach(timing, entry, invalidation, self.c, self.atr);
        // A breakout line already left behind beyond the chase cap is no longer this setup's entry.
        if matches!(timing, Timing::LineCross | Timing::OpenRange)
            && self.c > entry * (1.0 + CHASE_CAP)
        {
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

/// The window `reversals::detect_double_bottom` reads its swings from (`tail(bars, 130)`).
const DOUBLE_BOTTOM_WINDOW: usize = 130;

/// How far back `daily::detect_wyckoff_spring`'s support can sit: a 20-bar lookback before a
/// spring bar at most 7 bars back (spring window 5 + reclaim 2).
const SPRING_SUPPORT_REACH: usize = 26;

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
/// `days` = each bar's session date (`Date32`), for the weekly setup.
pub fn scan(bars: &[Bar], days: &[i32]) -> Vec<SetupHit> {
    let mut sink = Hits(Vec::new());
    judge(bars, days, &mut sink);
    sink.0
}

/// [`scan`]'s hits, in its order, each with the geometry it was judged on (STR-31 §6).
///
/// Known limits (v1, accepted 2026-10-11):
///
/// * A2 and D1 boxes span the rectangle detector's whole window (`RECTANGLE_BASE_WINDOW`
///   bars): `RectangleFacts` reports the rails' means, not their member swings.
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
/// | A1 | the 52-week-high bar / the 30-bar base's low | BASE: the 30 bars | `HIGH_52W`, `BASE_LOW` |
/// | A2, D1 | the rectangle's window (`RECTANGLE_BASE_WINDOW` bars) | BOX: the rails over that window | — |
/// | A3 cup | pivot / handle low | — | `PIVOT`, `HANDLE_LOW`, `CUP_LOW` |
/// | A3 VCP | pivot / base low | BASE: the structure window | `PIVOT`, `BASE_LOW` |
/// | A3 double bottom | neckline / support | — | `NECKLINE`, `SUPPORT` |
/// | A3 flat, A4 | pivot / base low | BASE | `PIVOT`, `BASE_LOW`, `PRIOR_LOW` |
/// | A5 (T2, T3) | flag high / flag low | FLAG | `FLAG_HIGH`, `FLAG_LOW`, `POLE_LOW` |
/// | A6, A7 | channel high / channel low | RANGE: the channel | `CHANNEL_HIGH`, `CHANNEL_LOW` |
/// | A8 | base high / the judged bar | BASE: the 25-week base | MA: the 30-week average 4 weeks apart; `BASE_HIGH` |
/// | A9 | the judged bar | — | UPPER, LOWER through the fitted swings; `SWING_HIGH`, `SWING_LOW` |
/// | B1 | channel high / base low | — | `PIVOT`, `BREAKOUT`, `BASE_LOW` |
/// | B2, C4, D2, D3 | the zone's founding pivot | ZONE | the zone's member swings |
/// | C1 | the judged bar | — | MA: EMA20; `SIGNAL` |
/// | C2, C3 | the judged bar / the swing low | — | MA: the EMA / SMA50; `SWING_LOW` |
/// | C5 | the judged bar / the pullback low | — | `SWING_HIGH`, `RECENT_LOW`, `SIGNAL` |
/// | C6 | the judged bar / the surge day | — | MA: SMA5; `SURGE_DAY` |
/// | E1 | support / spring low | — | `SUPPORT`, `SPRING_LOW` |
/// | E2 | support / breakdown low | — | `SUPPORT`, `BREAKDOWN` |
/// | E3 (T3, T6) | the judged bar / the 10-bar low | — | `RECLAIM_REF`, `RECENT_LOW` |
/// | E4 | the judged bar / the 5-bar low | — | MA: SMA200; `RECENT_LOW` |
/// | F1, F2 | the judged bar / the gap day | GAP | F2 MA: the EMA; `GAP_DAY` |
/// | F3 | the judged bar / the 2-bar low | GAP | `RECENT_LOW` |
///
/// A detector that reports a level but not its bar (A1's 52-week high, A3, E1, E3) is anchored on
/// the last bar of the window it read whose high (low) equals that level exactly — a bar that
/// printed it; a level that is no bar's price (a rectangle rail mean, a moving average) starts at
/// its window or at the judged bar.
pub fn scan_with_geometry(bars: &[Bar], days: &[i32]) -> Vec<GeometryHit> {
    let mut sink = WithGeometry(Vec::new());
    judge(bars, days, &mut sink);
    sink.0
}

/// The judge behind [`scan`] and [`scan_with_geometry`]: every setup holding on the last bar.
fn judge<K: Sink>(bars: &[Bar], days: &[i32], sink: &mut K) {
    if bars.len() < 60 || days.len() != bars.len() {
        return;
    }
    let ohlcv = pyf::ohlcv_of(bars);
    let s = S { b: &ohlcv };
    let t = s.n() - 1;
    let Some(atr) = s.atr(t) else { return };
    let ctx = Ctx { t, c: s.c(t), atr };
    use Archetype as A;
    use Timing as T;

    // ── A. breakout ──
    if let Ok(Some(f)) = momentum_52w_facts(bars, None) {
        let e = to_f64(f.high_52w);
        let x = s.min_l(t.saturating_sub(29), t);
        if f.is_breakout || (f.near_high && f.tight_base) {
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
                    let base = t.saturating_sub(29);
                    let window = Momentum52wParams::default().high_window;
                    let high_at = s.last_high_at(t.saturating_sub(window - 1), t - 1, e);
                    let low_at = s.last_low_at(base, t, x);
                    Geo::new(h, t, high_at.unwrap_or(base), low_at.unwrap_or(base))
                        .rect(BoxRole::Base, base, t, x, s.max_h(base, t))
                        .pivot(high_at, e, PivotLabel::High52w)
                        .pivot(low_at, x, PivotLabel::BaseLow)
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
        let (top, bottom) = (mean(r.box_top), mean(r.box_bottom));
        let boxed =
            r.top_touches >= 2 && r.bottom_touches >= 2 && (0.04..=0.35).contains(&r.box_width);
        // The rails' member swings are not reported: the box spans the window they were read from.
        let window = t.saturating_sub(RECTANGLE_BASE_WINDOW - 1);
        let boxed_geometry = |h: &SetupHit| {
            Geo::new(h, t, window, window)
                .rect(BoxRole::Box, window, t, bottom, top)
                .done()
        };
        if boxed && (r.is_rectangle_breakout || r.state == RectangleState::NearTop) {
            sink.emit(
                ctx.hit(
                    "A2_BOX_BREAKOUT",
                    A::Breakout,
                    "S04",
                    T::LineCross,
                    top,
                    bottom,
                    r.is_rectangle_breakout,
                ),
                boxed_geometry,
            );
        }
        // D1 box-bottom retest: inside the box, the close within READY_ATR over the floor.
        if boxed && r.state == RectangleState::InBox && ctx.c - bottom <= READY_ATR * atr {
            sink.emit(
                ctx.hit(
                    "D1_BOX_BOTTOM",
                    A::Support,
                    "S03s",
                    T::LimitAtLine,
                    bottom + 0.25 * atr,
                    bottom - 0.25 * atr,
                    false,
                ),
                boxed_geometry,
            );
        }
    }
    if let Some(v) = bases::detect_cup_handle(&ohlcv)
        && (v.is_cup_handle || v.near_pivot)
    {
        sink.emit(
            ctx.hit(
                "A3_CUP_HANDLE",
                A::Breakout,
                "S04",
                T::LineCross,
                v.pivot_price,
                v.handle_low,
                v.is_cup_handle && ctx.c > v.pivot_price,
            ),
            |h| {
                let window = t.saturating_sub(bases::cup_params::BASE_WINDOW - 1);
                let pivot_at = s.last_high_at(window, t, v.pivot_price);
                let handle_at = s.last_low_at(window, t, v.handle_low);
                let cup_at = s.last_low_at(window, t, v.cup_low);
                Geo::new(
                    h,
                    t,
                    pivot_at.unwrap_or(window),
                    handle_at.unwrap_or(window),
                )
                .pivot(pivot_at, v.pivot_price, PivotLabel::Pivot)
                .pivot(handle_at, v.handle_low, PivotLabel::HandleLow)
                .pivot(cup_at, v.cup_low, PivotLabel::CupLow)
                .done()
            },
        );
    }
    if let Some(v) = bases::detect_vcp(&ohlcv)
        && (v.is_vcp || v.near_pivot)
    {
        sink.emit(
            ctx.hit(
                "A3_VCP",
                A::Breakout,
                "S04",
                T::LineCross,
                v.pivot_price,
                v.base_low,
                ctx.c > v.pivot_price,
            ),
            |h| {
                // The structure is the base window without the judged bar.
                let window = t.saturating_sub(bases::vcp_params::BASE_WINDOW - 1);
                let pivot_at = s.last_high_at(window, t - 1, v.pivot_price);
                let low_at = s.last_low_at(window, t - 1, v.base_low);
                Geo::new(h, t, pivot_at.unwrap_or(window), low_at.unwrap_or(window))
                    .rect(
                        BoxRole::Base,
                        window,
                        t - 1,
                        v.base_low,
                        s.max_h(window, t - 1),
                    )
                    .pivot(pivot_at, v.pivot_price, PivotLabel::Pivot)
                    .pivot(low_at, v.base_low, PivotLabel::BaseLow)
                    .done()
            },
        );
    }
    if let Some(v) = reversals::detect_double_bottom(&ohlcv)
        && (v.detected || v.near)
    {
        sink.emit(
            ctx.hit(
                "A3_DOUBLE_BOTTOM",
                A::Breakout,
                "S04",
                T::LineCross,
                v.resistance,
                v.support,
                ctx.c > v.resistance,
            ),
            |h| {
                // The swings come from the window without the judged bar.
                let window = t.saturating_sub(DOUBLE_BOTTOM_WINDOW - 1);
                let neck_at = s.last_high_at(window, t - 1, v.resistance);
                let support_at = s.last_low_at(window, t - 1, v.support);
                Geo::new(
                    h,
                    t,
                    neck_at.unwrap_or(window),
                    support_at.unwrap_or(window),
                )
                .pivot(neck_at, v.resistance, PivotLabel::Neckline)
                .pivot(support_at, v.support, PivotLabel::Support)
                .done()
            },
        );
    }
    // A3 flat base: last 25 bars (5 weeks) within 15 %, after a ≥ 30 % rise into it.
    if t >= 25 + 60 {
        let (bh, bl) = (s.max_h(t - 24, t), s.min_l(t - 24, t));
        let prior_low = s.min_l(t - 24 - 60, t - 25);
        if bh > 0.0 && (bh - bl) / bh <= 0.15 && bh >= 1.30 * prior_low {
            let e = s.max_h(t - 24, t - 1).max(bl);
            sink.emit(
                ctx.hit(
                    "A3_FLAT_BASE",
                    A::Breakout,
                    "S04",
                    T::LineCross,
                    e,
                    bl,
                    ctx.c > e,
                ),
                |h| {
                    let pivot_at = s.last_high_at(t - 24, t - 1, e);
                    let low_at = s.last_low_at(t - 24, t, bl);
                    let prior_at = s.last_low_at(t - 24 - 60, t - 25, prior_low);
                    Geo::new(h, t, pivot_at.unwrap_or(t - 24), low_at.unwrap_or(t - 24))
                        .rect(BoxRole::Base, t - 24, t, bl, bh)
                        .pivot(pivot_at, e, PivotLabel::Pivot)
                        .pivot(low_at, bl, PivotLabel::BaseLow)
                        .pivot(prior_at, prior_low, PivotLabel::PriorLow)
                        .done()
                },
            );
        }
    }
    // A4 tight consolidation after a ≥ 30 % move (Qullamaggie): 10-bar range ≤ 15 %, higher lows, over EMA20.
    if t >= 75 {
        let (ch, cl) = (s.max_h(t - 9, t), s.min_l(t - 9, t));
        let moved = s.c(t - 10) >= 1.30 * s.min_l(t - 73, t - 10);
        let tight = ch > 0.0 && (ch - cl) / ch <= 0.15;
        let higher_lows = s.min_l(t - 4, t) > s.min_l(t - 9, t - 5);
        let over = s.ema_c(t, 20).is_some_and(|e| ctx.c > e);
        if moved && tight && higher_lows && over {
            let e = s.max_h(t - 9, t - 1);
            sink.emit(
                ctx.hit(
                    "A4_TIGHT_AFTER_MOVE",
                    A::Breakout,
                    "S04",
                    T::LineCross,
                    e,
                    cl,
                    ctx.c > e,
                ),
                |h| {
                    let pivot_at = s.last_high_at(t - 9, t - 1, e);
                    let low_at = s.last_low_at(t - 9, t, cl);
                    let move_low = s.min_l(t - 73, t - 10);
                    let move_at = s.last_low_at(t - 73, t - 10, move_low);
                    Geo::new(h, t, pivot_at.unwrap_or(t - 9), low_at.unwrap_or(t - 9))
                        .rect(BoxRole::Base, t - 9, t, cl, ch)
                        .pivot(pivot_at, e, PivotLabel::Pivot)
                        .pivot(low_at, cl, PivotLabel::BaseLow)
                        .pivot(move_at, move_low, PivotLabel::PriorLow)
                        .done()
                },
            );
        }
    }
    // A5 high tight flag: highest high of 42 bars ≥ 1.9 × the lowest low before it; flag ≥ 3 bars, ≤ 25 % deep.
    if t >= 42 {
        let from = t - 41;
        let (mut hi_i, mut hi) = (from, f64::NEG_INFINITY);
        for i in from..=t {
            if s.h(i) > hi {
                (hi_i, hi) = (i, s.h(i));
            }
        }
        if hi_i + 3 <= t && hi_i > from {
            let pole_low = s.min_l(from, hi_i - 1);
            let flag_low = s.min_l(hi_i + 1, t);
            if hi >= 1.9 * pole_low && flag_low >= 0.75 * hi {
                let flag_geometry = |h: &SetupHit| {
                    let low_at = s.last_low_at(hi_i + 1, t, flag_low);
                    let pole_at = s.last_low_at(from, hi_i - 1, pole_low);
                    Geo::new(h, t, hi_i, low_at.unwrap_or(hi_i))
                        .rect(BoxRole::Flag, hi_i, t, flag_low, hi)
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
    // A6 / A7 Donchian 20 / 55.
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
            if near || (ctx.c > e && was_inside) {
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
    // A8 Weinstein stage 2 on weekly bars (ISO week = Monday-based Date32 bucket).
    weekly_stage2(&s, days, &ctx, sink);
    // A9 converging two-line pattern (relaxed geometry).
    converging_lines(&s, &ctx, sink);

    // ── B. breakout retest ──
    // B1: a 55-bar breakout close in the last 10 bars, the close back within ±3 % of that level on lighter volume.
    if t >= 70 {
        for k in (t - 10..t).rev() {
            let level = s.max_h(k - 55, k - 1);
            if s.c(k) > level {
                let near = (ctx.c - level).abs() <= 0.03 * level;
                let lighter = s.sma(t, 3, |b| b.volume).is_some_and(|v| v < s.v(k));
                if near && lighter && k < t {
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
                break;
            }
        }
    }
    let zone_set = build_zones(bars, None, None).ok();
    if let Some(zs) = &zone_set {
        for z in zs.supports() {
            let (lo, hi) = (to_f64(z.lo), to_f64(z.hi));
            if !(ctx.c >= lo && ctx.c - hi <= READY_ATR * atr) {
                continue;
            }
            let geometry = |h: &SetupHit| zone_geometry(h, z, t);
            if z.state == ZoneState::Flipped {
                // B2: resistance turned support.
                sink.emit(
                    ctx.hit(
                        "B2_FLIP_RETEST",
                        A::Retest,
                        "S04",
                        T::LimitAtLine,
                        hi,
                        lo,
                        false,
                    ),
                    geometry,
                );
            } else if uptrend(&s, t) {
                // D2: confluence (≥ 2 source families) — the whipsaw band scaled into. Rule `.3`
                // counts the zone's families with the support key levels attached
                // (`d2_confluent`); the zones here carry none, so in `.2` this never held and C4
                // took every such zone. C4 still does (unchanged), so D2 fires beside it.
                if d2_confluent(bars, days, z) {
                    sink.emit(
                        ctx.hit(
                            "D2_CONFLUENCE_ZONE",
                            A::Support,
                            "S03s",
                            T::LimitAtLine,
                            hi,
                            lo,
                            false,
                        ),
                        geometry,
                    );
                }
                // C4: nearest support zone, three tranches from its top.
                sink.emit(
                    ctx.hit(
                        "C4_SUPPORT_ZONE",
                        A::Pullback,
                        "S03s",
                        T::LimitAtLine,
                        hi,
                        lo,
                        false,
                    ),
                    geometry,
                );
            }
            break; // nearest qualifying support only
        }
    }

    // ── C. pullback in an uptrend ──
    let up = uptrend(&s, t);
    // C1 Holy Grail: ADX(14) > 30 and rising, the low touches EMA20 → buy-stop over the bar's high.
    if up && t > 30 {
        let a_now = adx(bars, 14).ok().flatten();
        let a_prev = adx(&bars[..t], 14).ok().flatten();
        if let (Some(a), Some(p), Some(e20)) = (a_now, a_prev, s.ema_c(t, 20))
            && a > 30.0
            && a > p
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
    // C2 EMA10/21 surfing pullback.
    if trend_ok(&s, t) {
        for (code_w, w) in [(10usize, 10usize), (21, 21)] {
            let Some(e) = s.ema_c(t, w) else { continue };
            if s.l(t) <= e + 0.25 * atr && ctx.c >= e - 0.25 * atr {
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
    // C3 first SMA50 touch after a 55-bar breakout within 60 bars.
    if up
        && t >= 120
        && let Some(m50) = s.sma_c(t, 50)
    {
        let broke = (t - 60..t).any(|k| s.c(k) > s.max_h(k - 55, k - 1));
        let first = (t - 20..t).all(|i| s.sma_c(i, 50).is_some_and(|m| s.l(i) > m));
        if broke
            && first
            && s.l(t) <= m50 + 0.25 * atr
            && ctx.c >= m50 - 0.25 * atr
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
    // C5 daily H2: a pullback from a swing high ≥ 3 bars ago with one failed H1 already; today a lower-high bar.
    if up && t > 20 {
        let sw = pyf::detect_swings(&s.b[t - 20..t], &SwingParams::default());
        if let Some(p) = sw
            .iter()
            .rev()
            .find(|w| w.kind == Kind::High)
            .map(|w| w.idx + t - 20)
            && p + 3 <= t
        {
            let h1 = (p + 1..t).filter(|&i| s.h(i) > s.h(i - 1)).count();
            if h1 >= 1 && s.h(t) < s.h(t - 1) {
                let x = s.min_l(p, t);
                sink.emit(
                    ctx.hit(
                        "C5_H2_PULLBACK",
                        A::Pullback,
                        "S03s",
                        T::SignalBar,
                        s.h(t),
                        x,
                        true,
                    ),
                    |h| {
                        let low_at = s.last_low_at(p, t, x);
                        Geo::new(h, t, t, low_at.unwrap_or(p))
                            .pivot(Some(p), s.h(p), PivotLabel::SwingHigh)
                            .pivot(low_at, x, PivotLabel::RecentLow)
                            .pivot(Some(t), s.h(t), PivotLabel::Signal)
                            .done()
                    },
                );
            }
        }
    }
    // C6 pullback after a money surge (S06).
    if let Some(daily::Outcome::Decided(m)) = daily::detect_momentum_pullback(&ohlcv, Some(0.0))
        && m.is_pullback
        && let Some(e) = m.sma_fast
    {
        sink.emit(
            ctx.hit(
                "C6_SURGE_PULLBACK",
                A::Pullback,
                "S06",
                T::LimitAtLine,
                e,
                m.surge_low,
                false,
            ),
            |h| {
                Geo::new(h, t, t, m.surge_idx.unwrap_or(t))
                    .ma(|i| pyf::sma(&pyf::closes(&s.b[..=i]), 5), e)
                    .pivot(m.surge_idx, m.surge_low, PivotLabel::SurgeDay)
                    .done()
            },
        );
    }

    // ── E. reversal ──
    if let Some(sp) = daily::detect_wyckoff_spring(&ohlcv)
        && sp.detected
    {
        let x = s.min_l(t.saturating_sub(4), t);
        sink.emit(
            ctx.hit(
                "E1_SPRING",
                A::Reversal,
                "S10",
                T::CloseConfirm,
                sp.support,
                x,
                ctx.c >= sp.support,
            ),
            |h| {
                let recent = t.saturating_sub(4);
                let support_at =
                    s.last_low_at(t.saturating_sub(SPRING_SUPPORT_REACH), t - 1, sp.support);
                let low_at = s.last_low_at(recent, t, x);
                Geo::new(h, t, support_at.unwrap_or(recent), low_at.unwrap_or(recent))
                    .pivot(support_at, sp.support, PivotLabel::Support)
                    .pivot(low_at, x, PivotLabel::SpringLow)
                    .done()
            },
        );
    }
    // E2 failed breakdown: a low under the prior 20-bar low within the last 2 bars, today's close back over it.
    if t > 25 {
        for k in [t - 1, t] {
            let support = s.min_l(k - 20, k - 1);
            if s.l(k) < support && ctx.c > support {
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
                        let support_at = s.last_low_at(k - 20, k - 1, support);
                        let low_at = s.last_low_at(k, t, x);
                        Geo::new(h, t, support_at.unwrap_or(k - 20), low_at.unwrap_or(k))
                            .pivot(support_at, support, PivotLabel::Support)
                            .pivot(low_at, x, PivotLabel::Breakdown)
                            .done()
                    },
                );
                break;
            }
        }
    }
    // E3: the CRR engine with the trend reading its contract names (`daily::detect_crr`:
    // `trend_down` = the instrument's `trend_state` is DOWNTREND, as `run_engines`' callers pass
    // it). Rule `.2` passed none, so the engine never judged and E3 never fired.
    let trend_down = trend_state(bars)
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
    // E4 RSI(2) < 10 over SMA200 (Connors): fill at the close; X = the 5-bar low.
    if let (Some(r2), Some(m200)) = (s.rsi(t, 2), s.sma_c(t, 200))
        && r2 < 10.0
        && ctx.c > m200
    {
        let x = s.min_l(t.saturating_sub(4), t);
        if x < ctx.c {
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
                    let recent = t.saturating_sub(4);
                    let low_at = s.last_low_at(recent, t, x);
                    Geo::new(h, t, t, low_at.unwrap_or(recent))
                        .ma(|i| s.sma_c(i, 200), m200)
                        .pivot(low_at, x, PivotLabel::RecentLow)
                        .done()
                },
            );
        }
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
    if t > 21
        && let Some(k) = (t - 20..t).rev().find(|&k| ep(k))
    {
        let untouched = (k + 1..t).all(|i| s.ema_c(i, 20).is_some_and(|e| s.l(i) > e));
        for w in [10usize, 20] {
            let Some(e) = s.ema_c(t, w) else { continue };
            if untouched && s.l(t) <= e + 0.25 * atr && ctx.c >= e - 0.25 * atr {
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
    if daily::detect_gapdown_reclaim(&ohlcv) == Some(true) {
        let x = s.min_l(t.saturating_sub(1), t);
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
                let recent = t.saturating_sub(1);
                let low_at = s.last_low_at(recent, t, x);
                Geo::new(h, t, t, low_at.unwrap_or(recent))
                    .rect(BoxRole::Gap, recent, t, s.o(t), s.c(recent))
                    .pivot(low_at, x, PivotLabel::RecentLow)
                    .done()
            },
        );
    }

    // ── D3. downtrend support ladder (rule `.3`, STR-31 §0) ──
    // In a downtrend (the mirror of the pullback uptrend), the nearest ACTIVE support zone touched
    // at least twice whose box the close sits in or within READY_ATR above (C4's proximity rule):
    // E = its top, X = its bottom. The ladder under E is the strategy's, not this judge's.
    if downtrend(&s, t)
        && let Some(z) = zone_set.as_ref().and_then(|zs| {
            zs.supports().into_iter().find(|z| {
                let (lo, hi) = (to_f64(z.lo), to_f64(z.hi));
                z.state == ZoneState::Active
                    && z.touches >= 2
                    && ctx.c >= lo
                    && ctx.c - hi <= READY_ATR * atr
            })
        })
    {
        sink.emit(
            ctx.hit(
                "D3_DOWNTREND_SUPPORT_LADDER",
                A::Support,
                "S09",
                T::LimitAtLine,
                to_f64(z.hi),
                to_f64(z.lo),
                false,
            ),
            |h| zone_geometry(h, z, t),
        );
    }
}

/// A8: weekly bars from `days` (Monday-based week buckets; the current week so far included).
fn weekly_stage2<K: Sink>(s: &S, days: &[i32], ctx: &Ctx, sink: &mut K) {
    // Date32 day 0 = 1970-01-01, a Thursday: Monday-based week = (d + 3).div_euclid(7).
    // (week, high, low, close, first daily bar, last daily bar)
    let mut weeks: Vec<(i32, f64, f64, f64, usize, usize)> = Vec::new();
    for (i, d) in days.iter().enumerate() {
        let w = (d + 3).div_euclid(7);
        match weeks.last_mut() {
            Some(last) if last.0 == w => {
                last.1 = last.1.max(s.h(i));
                last.2 = last.2.min(s.l(i));
                last.3 = s.c(i);
                last.5 = i;
            }
            _ => weeks.push((w, s.h(i), s.l(i), s.c(i), i, i)),
        }
    }
    let n = weeks.len();
    if n < 30 + 26 + 4 {
        return;
    }
    let ma = |end: usize| weeks[end + 1 - 30..=end].iter().map(|w| w.3).sum::<f64>() / 30.0;
    let (m, m_prev) = (ma(n - 1), ma(n - 5));
    let close = weeks[n - 1].3;
    if !(close > m && m > m_prev) {
        return;
    }
    // The base = the 25 weeks before the last two, so last week's close can be judged against it.
    let base_hi = weeks[n - 27..n - 2]
        .iter()
        .map(|w| w.1)
        .fold(f64::NEG_INFINITY, f64::max);
    // A breakout counts in the week it crosses; a stock already past the base is not this setup.
    let crossed = close > base_hi;
    if crossed && weeks[n - 2].3 > base_hi {
        return;
    }
    // Approaching: within 3 daily ATR under the base high.
    if !crossed && base_hi - close > 3.0 * ctx.atr {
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
            let (base_from, base_to) = (weeks[n - 27].4, weeks[n - 3].5);
            let base_at = s.last_high_at(base_from, base_to, base_hi);
            Geo::new(h, t, base_at.unwrap_or(base_from), t)
                .rect(
                    BoxRole::Base,
                    base_from,
                    base_to,
                    s.min_l(base_from, base_to),
                    base_hi,
                )
                .line(LineRole::Ma, (weeks[n - 5].5, m_prev), (t, m))
                .pivot(base_at, base_hi, PivotLabel::BaseHigh)
                .done()
        },
    );
}

/// A9: two lines through the last 2–3 confirmed swing highs and lows (ordinary least squares),
/// converging (end width ≤ 0.8 × start width), each pivot within 0.5 ATR of its line, at most one
/// close outside the band (by more than 0.25 ATR) between the first pivot and the judged bar.
fn converging_lines<K: Sink>(s: &S, ctx: &Ctx, sink: &mut K) {
    let t = ctx.t;
    let from = t.saturating_sub(120);
    let sw = pyf::detect_swings(&s.b[from..t], &SwingParams::default());
    let pick = |kind: Kind| -> Vec<(f64, f64)> {
        let v: Vec<(f64, f64)> = sw
            .iter()
            .filter(|w| w.kind == kind)
            .map(|w| ((w.idx + from) as f64, w.price))
            .collect();
        v[v.len().saturating_sub(3)..].to_vec()
    };
    let (hs, ls) = (pick(Kind::High), pick(Kind::Low));
    if hs.len() < 2 || ls.len() < 2 {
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
    sink.emit(
        ctx.hit(
            "A9_CONVERGING_LINES",
            Archetype::Breakout,
            "S04",
            Timing::LineCross,
            up(now),
            lo(now),
            ctx.c > up(now),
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
/// swings, and the lines from the founding pivot.
fn zone_geometry(h: &SetupHit, z: &Zone, t: usize) -> SetupGeometry {
    let mut g = Geo::new(h, t, z.created_idx, z.created_idx).rect(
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

/// The complete weeks of `bars` as weekly bars, rolled up on the Monday-based weeks of `days` as
/// A8 rolls them: the week of the last bar is left out (not complete; the legacy drops the latest
/// week unconditionally) and so is a first week the window starts inside (a part of a week is not
/// a week). Without a calendar this can differ from the runner's calendar weeks around holidays
/// and early closes. `None` when a week does not make a bar.
fn completed_weeks(bars: &[Bar], days: &[i32]) -> Option<Vec<Bar>> {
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
        .iter()
        .map(|&(_, first, last)| {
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
