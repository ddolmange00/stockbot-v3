//! Scan setups — the [R]-lane expansion of the discovery screens
//! (`docs/research/2026-10-04-scan-setups/README.md`): base archetypes × the
//! setups that establish them × a per-setup entry timing. Research only: no
//! runner, package or discovery policy reads this module.
//!
//! [`scan`] judges the **last** bar of its input (nothing after it is read) and
//! returns every setup that holds there, each with its entry line `E`, its
//! invalidation line `X` (the structural level that says the scenario is wrong —
//! a setup without one is not emitted, STRATEGY §4-1), the hard stop
//! `H = X − 0.5 ATR` and whether the setup is ready for the next session
//! ([`Bucket::Ready`]) or only watched ([`Bucket::Watch`]). [`track`] then walks
//! the bars after the judged one under the setup's timing rule (fill, then the
//! first of hard stop / +2R target / confirmed close under `X` / horizon).
//!
//! Parameters are the originators' or public implementations' defaults (the
//! design's §2 table); none is tuned here. Prices are the bars' tick values as
//! `f64` (statistics, never sent as prices).

use crate::bar::{Bar, to_f64};
use crate::regime::adx;
use crate::screen::patterns::{bases, daily, reversals};
use crate::screen::pyf::{self, Kind, Ohlcv, SwingParams};
use crate::structure::breakout::{RectangleState, momentum_52w_facts, rectangle_facts};
use crate::structure::zones::{ZoneState, build_zones};

/// The rule version of this module (bump on any change of a definition).
pub const SETUP_RULE: &str = "scan-setups.2026-10-04.2";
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
/// observed and accumulated, never a discovery candidate.
pub const OBSERVE_ONLY: [&str; 1] = ["C5_H2_PULLBACK"];

/// Every `(setup, timing)` pair [`scan`] can emit, in its order — the vocabulary a reader of the
/// published facts (`plan/impl/IMP-50-DATA.md` §19) names them by. A new hit site adds its pair
/// here (`tests::every_emitted_pair_is_listed` checks the source).
pub const SETUP_TIMINGS: [(&str, Timing); 32] = [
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

/// The latest confirmed swing low strictly under `below` within the last `look` bars.
fn swing_low_under(s: &S, t: usize, below: f64, look: usize) -> Option<f64> {
    let from = t.saturating_sub(look);
    let sw = pyf::detect_swings(&s.b[from..t], &SwingParams::default());
    sw.iter()
        .rev()
        .filter(|w| w.kind == Kind::Low && w.price < below)
        .map(|w| w.price)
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

/// Every setup holding on the last bar of `bars` (one scale, oldest first);
/// `days` = each bar's session date (`Date32`), for the weekly setup.
pub fn scan(bars: &[Bar], days: &[i32]) -> Vec<SetupHit> {
    let mut out = Vec::new();
    if bars.len() < 60 || days.len() != bars.len() {
        return out;
    }
    let ohlcv = pyf::ohlcv_of(bars);
    let s = S { b: &ohlcv };
    let t = s.n() - 1;
    let Some(atr) = s.atr(t) else { return out };
    let ctx = Ctx { t, c: s.c(t), atr };
    let mut push = |h: Option<SetupHit>| out.extend(h);
    use Archetype as A;
    use Timing as T;

    // ── A. breakout ──
    if let Ok(Some(f)) = momentum_52w_facts(bars, None) {
        let e = to_f64(f.high_52w);
        let x = s.min_l(t.saturating_sub(29), t);
        if f.is_breakout || (f.near_high && f.tight_base) {
            push(ctx.hit(
                "A1_52W_HIGH",
                A::Breakout,
                "S04",
                T::LineCross,
                e,
                x,
                f.is_breakout,
            ));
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
        if boxed && (r.is_rectangle_breakout || r.state == RectangleState::NearTop) {
            push(ctx.hit(
                "A2_BOX_BREAKOUT",
                A::Breakout,
                "S04",
                T::LineCross,
                top,
                bottom,
                r.is_rectangle_breakout,
            ));
        }
        // D1 box-bottom retest: inside the box, the close within READY_ATR over the floor.
        if boxed && r.state == RectangleState::InBox && ctx.c - bottom <= READY_ATR * atr {
            push(ctx.hit(
                "D1_BOX_BOTTOM",
                A::Support,
                "S03s",
                T::LimitAtLine,
                bottom + 0.25 * atr,
                bottom - 0.25 * atr,
                false,
            ));
        }
    }
    if let Some(v) = bases::detect_cup_handle(&ohlcv)
        && (v.is_cup_handle || v.near_pivot)
    {
        push(ctx.hit(
            "A3_CUP_HANDLE",
            A::Breakout,
            "S04",
            T::LineCross,
            v.pivot_price,
            v.handle_low,
            v.is_cup_handle && ctx.c > v.pivot_price,
        ));
    }
    if let Some(v) = bases::detect_vcp(&ohlcv)
        && (v.is_vcp || v.near_pivot)
    {
        push(ctx.hit(
            "A3_VCP",
            A::Breakout,
            "S04",
            T::LineCross,
            v.pivot_price,
            v.base_low,
            ctx.c > v.pivot_price,
        ));
    }
    if let Some(v) = reversals::detect_double_bottom(&ohlcv)
        && (v.detected || v.near)
    {
        push(ctx.hit(
            "A3_DOUBLE_BOTTOM",
            A::Breakout,
            "S04",
            T::LineCross,
            v.resistance,
            v.support,
            ctx.c > v.resistance,
        ));
    }
    // A3 flat base: last 25 bars (5 weeks) within 15 %, after a ≥ 30 % rise into it.
    if t >= 25 + 60 {
        let (bh, bl) = (s.max_h(t - 24, t), s.min_l(t - 24, t));
        let prior_low = s.min_l(t - 24 - 60, t - 25);
        if bh > 0.0 && (bh - bl) / bh <= 0.15 && bh >= 1.30 * prior_low {
            let e = s.max_h(t - 24, t - 1).max(bl);
            push(ctx.hit(
                "A3_FLAT_BASE",
                A::Breakout,
                "S04",
                T::LineCross,
                e,
                bl,
                ctx.c > e,
            ));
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
            push(ctx.hit(
                "A4_TIGHT_AFTER_MOVE",
                A::Breakout,
                "S04",
                T::LineCross,
                e,
                cl,
                ctx.c > e,
            ));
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
                // The design lists T2 and T3 for A5: both are measured, one row each.
                push(ctx.hit(
                    "A5_HIGH_TIGHT_FLAG",
                    A::Breakout,
                    "S04",
                    T::LineCross,
                    hi,
                    flag_low,
                    ctx.c > hi,
                ));
                push(ctx.hit(
                    "A5_HIGH_TIGHT_FLAG",
                    A::Breakout,
                    "S04",
                    T::CloseConfirm,
                    hi,
                    flag_low,
                    ctx.c > hi,
                ));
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
                push(ctx.hit(code, A::Breakout, "S04", T::LineCross, e, x, ctx.c > e));
            }
        }
    }
    // A8 Weinstein stage 2 on weekly bars (ISO week = Monday-based Date32 bucket).
    if let Some(h) = weekly_stage2(&s, days, &ctx) {
        push(Some(h));
    }
    // A9 converging two-line pattern (relaxed geometry).
    if let Some(h) = converging_lines(&s, &ctx) {
        push(Some(h));
    }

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
                    push(ctx.hit(
                        "B1_PIVOT_RETEST",
                        A::Retest,
                        "S04",
                        T::LimitAtLine,
                        level,
                        x,
                        false,
                    ));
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
            if z.state == ZoneState::Flipped {
                // B2: resistance turned support.
                push(ctx.hit(
                    "B2_FLIP_RETEST",
                    A::Retest,
                    "S04",
                    T::LimitAtLine,
                    hi,
                    lo,
                    false,
                ));
            } else if uptrend(&s, t) {
                if z.families >= 2 {
                    // D2: confluence (≥ 2 source families) — the whipsaw band scaled into.
                    push(ctx.hit(
                        "D2_CONFLUENCE_ZONE",
                        A::Support,
                        "S03s",
                        T::LimitAtLine,
                        hi,
                        lo,
                        false,
                    ));
                } else {
                    // C4: nearest support zone, three tranches from its top.
                    push(ctx.hit(
                        "C4_SUPPORT_ZONE",
                        A::Pullback,
                        "S03s",
                        T::LimitAtLine,
                        hi,
                        lo,
                        false,
                    ));
                }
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
            push(ctx.hit(
                "C1_HOLY_GRAIL",
                A::Pullback,
                "S06",
                T::SignalBar,
                s.h(t),
                s.l(t),
                true,
            ));
        }
    }
    // C2 EMA10/21 surfing pullback.
    if trend_ok(&s, t) {
        for (code_w, w) in [(10usize, 10usize), (21, 21)] {
            let Some(e) = s.ema_c(t, w) else { continue };
            if s.l(t) <= e + 0.25 * atr && ctx.c >= e - 0.25 * atr {
                if let Some(x) = swing_low_under(&s, t, e, 60) {
                    let code = if code_w == 10 {
                        "C2_EMA10_PULLBACK"
                    } else {
                        "C2_EMA21_PULLBACK"
                    };
                    push(ctx.hit(code, A::Pullback, "S03s", T::LimitAtLine, e, x, false));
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
            && let Some(x) = swing_low_under(&s, t, m50, 120)
        {
            push(ctx.hit(
                "C3_SMA50_FIRST_TOUCH",
                A::Pullback,
                "S03s",
                T::LimitAtLine,
                m50,
                x,
                false,
            ));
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
                push(ctx.hit(
                    "C5_H2_PULLBACK",
                    A::Pullback,
                    "S03s",
                    T::SignalBar,
                    s.h(t),
                    x,
                    true,
                ));
            }
        }
    }
    // C6 pullback after a money surge (S06).
    if let Some(daily::Outcome::Decided(m)) = daily::detect_momentum_pullback(&ohlcv, Some(0.0))
        && m.is_pullback
        && let Some(e) = m.sma_fast
    {
        push(ctx.hit(
            "C6_SURGE_PULLBACK",
            A::Pullback,
            "S06",
            T::LimitAtLine,
            e,
            m.surge_low,
            false,
        ));
    }

    // ── E. reversal ──
    if let Some(sp) = daily::detect_wyckoff_spring(&ohlcv)
        && sp.detected
    {
        let x = s.min_l(t.saturating_sub(4), t);
        push(ctx.hit(
            "E1_SPRING",
            A::Reversal,
            "S10",
            T::CloseConfirm,
            sp.support,
            x,
            ctx.c >= sp.support,
        ));
    }
    // E2 failed breakdown: a low under the prior 20-bar low within the last 2 bars, today's close back over it.
    if t > 25 {
        for k in [t - 1, t] {
            let support = s.min_l(k - 20, k - 1);
            if s.l(k) < support && ctx.c > support {
                let x = s.min_l(k, t);
                push(ctx.hit(
                    "E2_FAILED_BREAKDOWN",
                    A::Reversal,
                    "S10",
                    T::CloseConfirm,
                    support,
                    x,
                    true,
                ));
                break;
            }
        }
    }
    if let Some(cr) = daily::detect_crr(&ohlcv, None)
        && cr.is_crr
    {
        let x = s.min_l(t.saturating_sub(9), t);
        // The design lists T3 and T6 for E3: both are measured, one row each.
        push(ctx.hit(
            "E3_CRR_RECLAIM",
            A::Reversal,
            "S09",
            T::CloseConfirm,
            cr.reclaim_ref.max(ctx.c),
            x,
            ctx.c >= cr.reclaim_ref,
        ));
        push(ctx.hit(
            "E3_CRR_RECLAIM",
            A::Reversal,
            "S09",
            T::AtClose,
            ctx.c,
            x,
            true,
        ));
    }
    // E4 RSI(2) < 10 over SMA200 (Connors): fill at the close; X = the 5-bar low.
    if let (Some(r2), Some(m200)) = (s.rsi(t, 2), s.sma_c(t, 200))
        && r2 < 10.0
        && ctx.c > m200
    {
        let x = s.min_l(t.saturating_sub(4), t);
        if x < ctx.c {
            push(ctx.hit(
                "E4_RSI2_OVERSOLD",
                A::Reversal,
                "S09",
                T::AtClose,
                ctx.c,
                x,
                true,
            ));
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
        push(ctx.hit(
            "F1_EPISODIC_PIVOT",
            A::Event,
            "S08",
            T::OpenRange,
            s.h(t),
            s.l(t),
            true,
        ));
    }
    if t > 21
        && let Some(k) = (t - 20..t).rev().find(|&k| ep(k))
    {
        let untouched = (k + 1..t).all(|i| s.ema_c(i, 20).is_some_and(|e| s.l(i) > e));
        for w in [10usize, 20] {
            let Some(e) = s.ema_c(t, w) else { continue };
            if untouched && s.l(t) <= e + 0.25 * atr && ctx.c >= e - 0.25 * atr {
                push(ctx.hit(
                    "F2_POST_GAP_PULLBACK",
                    A::Event,
                    "S08",
                    T::LimitAtLine,
                    e,
                    s.l(k),
                    false,
                ));
                break;
            }
        }
    }
    if daily::detect_gapdown_reclaim(&ohlcv) == Some(true) {
        let x = s.min_l(t.saturating_sub(1), t);
        push(ctx.hit(
            "F3_GAPDOWN_RECLAIM",
            A::Event,
            "S07",
            T::AtClose,
            ctx.c,
            x,
            true,
        ));
    }
    out
}

/// A8: weekly bars from `days` (Monday-based week buckets; the current week so far included).
fn weekly_stage2(s: &S, days: &[i32], ctx: &Ctx) -> Option<SetupHit> {
    // Date32 day 0 = 1970-01-01, a Thursday: Monday-based week = (d + 3).div_euclid(7).
    let mut weeks: Vec<(i32, f64, f64, f64)> = Vec::new(); // (week, high, low, close)
    for (i, d) in days.iter().enumerate() {
        let w = (d + 3).div_euclid(7);
        match weeks.last_mut() {
            Some(last) if last.0 == w => {
                last.1 = last.1.max(s.h(i));
                last.2 = last.2.min(s.l(i));
                last.3 = s.c(i);
            }
            _ => weeks.push((w, s.h(i), s.l(i), s.c(i))),
        }
    }
    let n = weeks.len();
    if n < 30 + 26 + 4 {
        return None;
    }
    let ma = |end: usize| weeks[end + 1 - 30..=end].iter().map(|w| w.3).sum::<f64>() / 30.0;
    let (m, m_prev) = (ma(n - 1), ma(n - 5));
    let close = weeks[n - 1].3;
    if !(close > m && m > m_prev) {
        return None;
    }
    // The base = the 25 weeks before the last two, so last week's close can be judged against it.
    let base_hi = weeks[n - 27..n - 2]
        .iter()
        .map(|w| w.1)
        .fold(f64::NEG_INFINITY, f64::max);
    // A breakout counts in the week it crosses; a stock already past the base is not this setup.
    let crossed = close > base_hi;
    if crossed && weeks[n - 2].3 > base_hi {
        return None;
    }
    // Approaching: within 3 daily ATR under the base high.
    if !crossed && base_hi - close > 3.0 * ctx.atr {
        return None;
    }
    ctx.hit(
        "A8_STAGE2_WEEKLY",
        Archetype::Breakout,
        "S04",
        Timing::CloseConfirm,
        base_hi,
        m,
        crossed,
    )
}

/// A9: two lines through the last 2–3 confirmed swing highs and lows (ordinary least squares),
/// converging (end width ≤ 0.8 × start width), each pivot within 0.5 ATR of its line, at most one
/// close outside the band (by more than 0.25 ATR) between the first pivot and the judged bar.
fn converging_lines(s: &S, ctx: &Ctx) -> Option<SetupHit> {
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
        return None;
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
        return None;
    }
    let tol = 0.5 * ctx.atr;
    if hs.iter().any(|p| (p.1 - up(p.0)).abs() > tol)
        || ls.iter().any(|p| (p.1 - lo(p.0)).abs() > tol)
    {
        return None;
    }
    let outside = (start as usize..t)
        .filter(|&i| {
            let x = i as f64;
            s.c(i) > up(x) + 0.25 * ctx.atr || s.c(i) < lo(x) - 0.25 * ctx.atr
        })
        .count();
    if outside > 1 {
        return None;
    }
    ctx.hit(
        "A9_CONVERGING_LINES",
        Archetype::Breakout,
        "S04",
        Timing::LineCross,
        up(now),
        lo(now),
        ctx.c > up(now),
    )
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
    }
}
