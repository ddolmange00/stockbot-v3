//! Edge events over one continuous segment of completed daily bars and their
//! outcome labels ([`EDGE_EVENT_RULE`]).
//!
//! # Point in time
//!
//! The zones ([`build_zones`]) and the structure ([`build_market_structure`])
//! are built once over the segment, which is the same as building them as of
//! every bar: both folds are causal — the items of `bars[..=k]` are exactly
//! the whole series' items with `confirmed_idx <= k`, with the same immutable
//! boxes, and a lifecycle index (mitigation, …) after `k` is not there yet.
//! Every event below is therefore decided from its anchor's confirmation, the
//! bars up to the event bar and the causal ATR **before** the event bar; the
//! label reads only bars from the event on.
//!
//! # Events (`kind` · `side` · `condition`)
//!
//! `side` is the reaction the evidence implies: `BULL` = up (support,
//! demand, swept lows), `BEAR` = down.
//!
//! | kind | event bar | box | condition |
//! |---|---|---|---|
//! | `ZONE_RETEST` | a bar `t > confirmed_idx` that touches the zone (`high >= lo && low <= hi`) when bar `t − 1` did not, before the zone's first close against its origin role | zone `[lo, hi]`, side = origin role | `FIRST` = 1st retest, `REPEAT` = 2nd and later |
//! | `OB_REVISIT` | the block's first revisit (`mitigated_idx`) | block `[lo, hi]`, side = block direction | pivot depth `SWING` / `INTERNAL` |
//! | `BOS_RETEST` | the first bar within `retest_window` bars after a BOS whose wick returns to the broken level (bull: `low <= level`) | `[level, level]` | pivot depth |
//! | `SWEEP_REVERSAL` | the sweep bar (its close is back inside) | — | `SWING` |
//! | `FVG_FILL` | the gap's confirming bar (chart timeframe) | gap `[lo, hi]` | `CHART` |
//!
//! A touch event (zone, block, BOS retest) needs volume on its bar and a
//! causal ATR at the bar before; a sweep needs the ATR at its own bar.
//!
//! # Labels (`horizon` bars from the event bar)
//!
//! Touch events: the touch happens *inside* the event bar, before its close,
//! so the event bar counts with its **close only** (its high/low may predate
//! the touch). Bull: `reference = min(hi, open)` (the first price inside the
//! box), `target = hi + ⌈target_atr × ATR⌉` ticks, invalidation = a close
//! below `lo`; bear mirrored. A sweep is known at its close: the window starts
//! at the next bar, `reference` = the sweep close, `target` = reference ∓
//! `target_atr × ATR`, invalidation = a close beyond the sweep extreme.
//!
//! Scanning the window bar by bar:
//!
//! * target reached (bull: `high >= target`, the event bar: `close >= target`)
//!   and no invalidating close on that bar → `HIT` (held / reversed);
//! * an invalidating close without the target → `FAIL` (broken);
//! * both on one bar → `AMBIGUOUS` (daily bars cannot order them; IN-0087);
//! * neither within `horizon` bars → `TIMEOUT`;
//! * the window runs past the segment, or meets a zero-volume bar (a halt),
//!   before it resolves → `CENSORED` with the reason — never a forced win or
//!   loss.
//!
//! `FVG_FILL`: from the bar after confirmation, `HIT` = the first bar that
//! trades the whole gap (bull: `low <= lo`) within `fvg_horizon` bars,
//! `TIMEOUT` otherwise, `CENSORED` as above; no MFE/MAE.
//!
//! MFE/MAE are in ATRs from `reference` over the bars read up to the
//! resolution (the whole window for a timeout): favourable = high (bull, the
//! event bar's close for a touch event), adverse = low.

use serde::{Deserialize, Serialize};
use stock_domain::numeric::{Fixed, Price};

use crate::bar::{Bar, check_series, scale_factor};
use crate::error::KernelError;
use crate::indicators::{AtrValue, wilder_atr_prefixes};
use crate::structure::fvg::{Bias, GapFrame};
use crate::structure::market_structure::{
    BreakKind, Depth, MarketStructure, StructureParams, build_market_structure,
};
use crate::structure::swings::SwingKind;
use crate::structure::zones::{Zone, ZoneParams, ZoneSet, build_zones};

/// Rule version of the event definitions and labels (bump on any change of a
/// definition, label rule or default).
pub const EDGE_EVENT_RULE: &str = "edge-events.2026-10-03.1";
/// Label window of touch and sweep events, in bars (event bar included for a
/// touch event).
pub const DEFAULT_HORIZON: usize = 10;
/// Reaction a `HIT` needs, in ATRs beyond the box.
pub const DEFAULT_TARGET_ATR: f64 = 1.0;
/// Fill window of a fair-value gap, in bars after its confirmation.
pub const DEFAULT_FVG_HORIZON: usize = 20;
/// Bars after a BOS in which a retest of the broken level is looked for.
pub const DEFAULT_RETEST_WINDOW: usize = 10;

/// Event parameters — priors named by [`EDGE_EVENT_RULE`], not fitted values.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct EdgeParams {
    /// Zone engine parameters (its defaults: the chart's zones).
    pub zones: ZoneParams,
    /// Structure parameters (its defaults: the chart's structure overlay).
    pub structure: StructureParams,
    /// Label window of touch and sweep events.
    pub horizon: usize,
    /// Reaction a `HIT` needs, in ATRs.
    pub target_atr: f64,
    /// Fill window of a gap.
    pub fvg_horizon: usize,
    /// BOS retest search window.
    pub retest_window: usize,
}

impl Default for EdgeParams {
    fn default() -> Self {
        EdgeParams {
            zones: ZoneParams::default(),
            structure: StructureParams::default(),
            horizon: DEFAULT_HORIZON,
            target_atr: DEFAULT_TARGET_ATR,
            fvg_horizon: DEFAULT_FVG_HORIZON,
            retest_window: DEFAULT_RETEST_WINDOW,
        }
    }
}

impl EdgeParams {
    /// Refuses a zero window, a non-finite or non-positive target and invalid
    /// zone/structure parameters.
    pub fn validate(&self) -> Result<(), KernelError> {
        for (name, value) in [
            ("horizon", self.horizon),
            ("fvg_horizon", self.fvg_horizon),
            ("retest_window", self.retest_window),
        ] {
            if value == 0 {
                return Err(KernelError::InvalidParameter {
                    name: "EdgeParams",
                    reason: format!("{name} must be >= 1"),
                });
            }
        }
        if !self.target_atr.is_finite() || self.target_atr <= 0.0 {
            return Err(KernelError::InvalidParameter {
                name: "EdgeParams",
                reason: format!("target_atr must be finite and > 0, got {}", self.target_atr),
            });
        }
        self.zones.validate()?;
        self.structure.validate()
    }
}

/// Event family.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum EdgeKind {
    /// Support/resistance zone retest.
    ZoneRetest,
    /// Order-block revisit.
    BlockRevisit,
    /// Break-of-structure retest.
    BreakRetest,
    /// Liquidity-sweep reversal.
    SweepReversal,
    /// Fair-value-gap fill.
    GapFill,
}

impl EdgeKind {
    /// Every kind, in wire order.
    pub const ALL: [EdgeKind; 5] = [
        EdgeKind::ZoneRetest,
        EdgeKind::BlockRevisit,
        EdgeKind::BreakRetest,
        EdgeKind::SweepReversal,
        EdgeKind::GapFill,
    ];

    /// Wire code.
    pub const fn code(self) -> &'static str {
        match self {
            EdgeKind::ZoneRetest => "ZONE_RETEST",
            EdgeKind::BlockRevisit => "OB_REVISIT",
            EdgeKind::BreakRetest => "BOS_RETEST",
            EdgeKind::SweepReversal => "SWEEP_REVERSAL",
            EdgeKind::GapFill => "FVG_FILL",
        }
    }

    /// The kind of a wire code.
    pub fn from_code(code: &str) -> Option<EdgeKind> {
        EdgeKind::ALL.into_iter().find(|k| k.code() == code)
    }
}

/// The condition an event is grouped by within its kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum EdgeCondition {
    /// The zone's first retest after its confirmation.
    First,
    /// A later retest, the zone still unbroken.
    Repeat,
    /// Swing-depth pivot.
    Swing,
    /// Internal (fractal) pivot.
    Internal,
    /// Chart-timeframe gap.
    Chart,
}

impl EdgeCondition {
    /// Every condition, in wire order.
    pub const ALL: [EdgeCondition; 5] = [
        EdgeCondition::First,
        EdgeCondition::Repeat,
        EdgeCondition::Swing,
        EdgeCondition::Internal,
        EdgeCondition::Chart,
    ];

    /// Wire code.
    pub const fn code(self) -> &'static str {
        match self {
            EdgeCondition::First => "FIRST",
            EdgeCondition::Repeat => "REPEAT",
            EdgeCondition::Swing => "SWING",
            EdgeCondition::Internal => "INTERNAL",
            EdgeCondition::Chart => "CHART",
        }
    }

    /// The condition of a wire code.
    pub fn from_code(code: &str) -> Option<EdgeCondition> {
        EdgeCondition::ALL.into_iter().find(|c| c.code() == code)
    }

    const fn of_depth(depth: Depth) -> EdgeCondition {
        match depth {
            Depth::Swing => EdgeCondition::Swing,
            Depth::Internal => EdgeCondition::Internal,
        }
    }
}

/// An event's label (module doc).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Outcome {
    /// Target first (held, reversed, filled).
    Hit,
    /// Invalidating close first (broken).
    Fail,
    /// Neither within the window.
    Timeout,
    /// Target and invalidating close on one bar.
    Ambiguous,
    /// The window could not be observed to its end.
    Censored,
}

impl Outcome {
    /// Every outcome, in wire order.
    pub const ALL: [Outcome; 5] = [
        Outcome::Hit,
        Outcome::Fail,
        Outcome::Timeout,
        Outcome::Ambiguous,
        Outcome::Censored,
    ];

    /// Wire code.
    pub const fn code(self) -> &'static str {
        match self {
            Outcome::Hit => "HIT",
            Outcome::Fail => "FAIL",
            Outcome::Timeout => "TIMEOUT",
            Outcome::Ambiguous => "AMBIGUOUS",
            Outcome::Censored => "CENSORED",
        }
    }

    /// The outcome of a wire code.
    pub fn from_code(code: &str) -> Option<Outcome> {
        Outcome::ALL.into_iter().find(|o| o.code() == code)
    }

    /// `HIT`, `FAIL` and `TIMEOUT` — the outcomes a rate's denominator holds.
    pub const fn is_resolved(self) -> bool {
        matches!(self, Outcome::Hit | Outcome::Fail | Outcome::Timeout)
    }
}

/// Why a label window could not be observed to its end.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum CensorReason {
    /// The series ends (data end, delisting or a halt that never resumed —
    /// the bars alone cannot tell them apart).
    SeriesEnd,
    /// A close ratio no session can produce (corporate action suspected).
    PriceBreak,
    /// A calendar gap between two bars beyond the segment rule.
    CalendarGap,
    /// A zero-volume bar inside the window (no trade — a halt).
    ZeroVolume,
}

impl CensorReason {
    /// Every reason, in wire order.
    pub const ALL: [CensorReason; 4] = [
        CensorReason::SeriesEnd,
        CensorReason::PriceBreak,
        CensorReason::CalendarGap,
        CensorReason::ZeroVolume,
    ];

    /// Wire code.
    pub const fn code(self) -> &'static str {
        match self {
            CensorReason::SeriesEnd => "SERIES_END",
            CensorReason::PriceBreak => "PRICE_BREAK",
            CensorReason::CalendarGap => "CALENDAR_GAP",
            CensorReason::ZeroVolume => "ZERO_VOLUME",
        }
    }

    /// The reason of a wire code.
    pub fn from_code(code: &str) -> Option<CensorReason> {
        CensorReason::ALL.into_iter().find(|r| r.code() == code)
    }
}

/// One labelled event (module doc). Indices are bar indices of the segment.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct EdgeEvent {
    /// Family.
    pub kind: EdgeKind,
    /// Implied reaction.
    pub side: Bias,
    /// Group within the kind.
    pub condition: EdgeCondition,
    /// The anchor within its list: zone ordinal, block / break / sweep / gap
    /// index of the structure lists.
    pub anchor: usize,
    /// The anchor's confirming bar (zone, block, gap, broken pivot's break bar
    /// for a BOS retest, sweep bar for a sweep).
    pub anchor_confirmed_idx: usize,
    /// Retest number for a zone (1 = first); 1 otherwise.
    pub ordinal: u32,
    /// Event bar.
    pub idx: usize,
    /// First bar of the label window.
    pub label_from: usize,
    /// Last bar of the label window (may lie past the segment).
    pub window_end: usize,
    /// Label.
    pub outcome: Outcome,
    /// Why the window was cut, for `CENSORED`.
    pub censor: Option<CensorReason>,
    /// Bar the label resolved on (`HIT`, `FAIL`, `AMBIGUOUS`).
    pub resolved_idx: Option<usize>,
    /// `resolved_idx − idx` (0 = the event bar's own close).
    pub bars_to_outcome: Option<u32>,
    /// Reference price of MFE/MAE.
    pub reference: Price,
    /// Target level.
    pub target: Price,
    /// Invalidation level (`None` for a gap fill).
    pub invalidation: Option<Price>,
    /// The causal ATR the target was set with (price units).
    pub atr: Option<f64>,
    /// Maximum favourable excursion, in ATRs.
    pub mfe_atr: Option<f64>,
    /// Maximum adverse excursion, in ATRs.
    pub mae_atr: Option<f64>,
}

/// One event's label window as the labeller reads it.
struct Setup {
    /// Reaction direction the target sits in.
    side: Bias,
    start: usize,
    /// The first bar counts with its close only (a touch inside it).
    close_only_first: bool,
    reference: i64,
    target: i64,
    invalidation: Option<i64>,
    horizon: usize,
}

struct Label {
    outcome: Outcome,
    censor: Option<CensorReason>,
    resolved: Option<usize>,
    favourable: Option<i64>,
    adverse: Option<i64>,
}

fn label(bars: &[Bar], s: &Setup, tail: CensorReason) -> Label {
    let mut out = Label {
        outcome: Outcome::Timeout,
        censor: None,
        resolved: None,
        favourable: None,
        adverse: None,
    };
    let end = s.start + s.horizon - 1;
    for j in s.start..=end {
        let Some(bar) = bars.get(j) else {
            out.outcome = Outcome::Censored;
            out.censor = Some(tail);
            return out;
        };
        if bar.volume() == 0 {
            out.outcome = Outcome::Censored;
            out.censor = Some(CensorReason::ZeroVolume);
            return out;
        }
        let partial = j == s.start && s.close_only_first;
        let close = bar.close().raw();
        let (fav, adv) = match s.side {
            Bias::Bull => (
                if partial { close } else { bar.high().raw() },
                bar.low().raw(),
            ),
            Bias::Bear => (
                if partial { close } else { bar.low().raw() },
                bar.high().raw(),
            ),
        };
        let better = |x: i64, held: Option<i64>, up: bool| {
            Some(held.map_or(x, |h| if up { h.max(x) } else { h.min(x) }))
        };
        out.favourable = better(fav, out.favourable, s.side == Bias::Bull);
        out.adverse = better(adv, out.adverse, s.side == Bias::Bear);
        let hit = match s.side {
            Bias::Bull => fav >= s.target,
            Bias::Bear => fav <= s.target,
        };
        let fail = s.invalidation.is_some_and(|v| match s.side {
            Bias::Bull => close < v,
            Bias::Bear => close > v,
        });
        let outcome = match (hit, fail) {
            (true, true) => Outcome::Ambiguous,
            (true, false) => Outcome::Hit,
            (false, true) => Outcome::Fail,
            (false, false) => continue,
        };
        out.outcome = outcome;
        out.resolved = Some(j);
        return out;
    }
    out
}

fn px(raw: i64, scale: u8) -> Result<Price, KernelError> {
    Fixed::new(raw, scale).map_err(KernelError::from)
}

/// `value` price units → ticks, rounded up (a target is never nearer than
/// asked).
fn ceil_ticks(value: f64, sf: f64) -> Result<i64, KernelError> {
    let scaled = (value * sf).ceil();
    if !scaled.is_finite() {
        return Err(KernelError::NonFinite("edge target"));
    }
    if !(0.0..9.0e18).contains(&scaled) {
        return Err(KernelError::Overflow);
    }
    Ok(scaled as i64)
}

/// The segment and its derived inputs every scanner reads.
struct Ctx<'a> {
    bars: &'a [Bar],
    atr: Vec<Option<AtrValue>>,
    scale: u8,
    sf: f64,
    p: EdgeParams,
    tail: CensorReason,
}

/// What a touch scanner hands the event builder.
struct Touch {
    kind: EdgeKind,
    side: Bias,
    condition: EdgeCondition,
    anchor: usize,
    anchor_confirmed_idx: usize,
    ordinal: u32,
    idx: usize,
    lo: i64,
    hi: i64,
}

impl Ctx<'_> {
    /// A touch event at `t.idx` (module doc), or `None` without volume on the
    /// bar or a causal ATR before it.
    fn touch(&self, t: &Touch) -> Result<Option<EdgeEvent>, KernelError> {
        let bar = &self.bars[t.idx];
        let Some(atr) = t.idx.checked_sub(1).and_then(|i| self.atr[i]) else {
            return Ok(None);
        };
        if bar.volume() == 0 {
            return Ok(None);
        }
        let reach = ceil_ticks(atr.stat() * self.p.target_atr, self.sf)?;
        let open = bar.open().raw();
        let (reference, target, invalidation) = match t.side {
            Bias::Bull => (open.min(t.hi), t.hi.checked_add(reach), t.lo),
            Bias::Bear => (open.max(t.lo), t.lo.checked_sub(reach), t.hi),
        };
        let target = target.ok_or(KernelError::Overflow)?;
        let setup = Setup {
            side: t.side,
            start: t.idx,
            close_only_first: true,
            reference,
            target,
            invalidation: Some(invalidation),
            horizon: self.p.horizon,
        };
        self.event(t, &setup, Some(atr.stat()), true).map(Some)
    }

    fn event(
        &self,
        t: &Touch,
        setup: &Setup,
        atr: Option<f64>,
        excursions: bool,
    ) -> Result<EdgeEvent, KernelError> {
        let l = label(self.bars, setup, self.tail);
        let per_atr = |ticks: i64| atr.map(|a| ticks as f64 / (a * self.sf));
        let (mfe, mae) = match (excursions, l.favourable, l.adverse) {
            (true, Some(f), Some(a)) => match setup.side {
                Bias::Bull => (per_atr(f - setup.reference), per_atr(setup.reference - a)),
                Bias::Bear => (per_atr(setup.reference - f), per_atr(a - setup.reference)),
            },
            _ => (None, None),
        };
        Ok(EdgeEvent {
            kind: t.kind,
            side: t.side,
            condition: t.condition,
            anchor: t.anchor,
            anchor_confirmed_idx: t.anchor_confirmed_idx,
            ordinal: t.ordinal,
            idx: t.idx,
            label_from: setup.start,
            window_end: setup.start + setup.horizon - 1,
            outcome: l.outcome,
            censor: l.censor,
            resolved_idx: l.resolved,
            bars_to_outcome: l
                .resolved
                .map(|r| u32::try_from(r - t.idx).unwrap_or(u32::MAX)),
            reference: px(setup.reference, self.scale)?,
            target: px(setup.target, self.scale)?,
            invalidation: setup.invalidation.map(|v| px(v, self.scale)).transpose()?,
            atr,
            mfe_atr: mfe,
            mae_atr: mae,
        })
    }
}

/// A zone's retests and break as of the last bar of `bars` (module doc:
/// `ZONE_RETEST`). Shared by the event scanner and the chart's hover, so the
/// condition a live zone is shown under is the one its events were counted
/// under.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ZoneRetests {
    /// Retest bars (touch-run starts after confirmation, before the break).
    pub retests: Vec<usize>,
    /// The first close against the origin role after confirmation.
    pub broken_idx: Option<usize>,
    /// The last bar touches the box.
    pub touching_now: bool,
}

impl ZoneRetests {
    /// The condition the zone's next retest — or the retest under way when
    /// the last bar touches — is counted under; `None` once broken (later
    /// retests are outside this rule version).
    pub fn live_condition(&self) -> Option<(EdgeCondition, u32)> {
        if self.broken_idx.is_some() {
            return None;
        }
        let done = u32::try_from(self.retests.len()).unwrap_or(u32::MAX);
        let ordinal = if self.touching_now && done > 0 {
            done
        } else {
            done.saturating_add(1)
        };
        Some((
            if ordinal <= 1 {
                EdgeCondition::First
            } else {
                EdgeCondition::Repeat
            },
            ordinal,
        ))
    }
}

/// The retests of `zone` over `bars` (the bars the zone was built on).
pub fn zone_retests(zone: &Zone, bars: &[Bar]) -> ZoneRetests {
    let (lo, hi) = (zone.lo.raw(), zone.hi.raw());
    let inside = |b: &Bar| b.high().raw() >= lo && b.low().raw() <= hi;
    let mut out = ZoneRetests {
        retests: Vec::new(),
        broken_idx: None,
        touching_now: bars.last().is_some_and(inside),
    };
    let c = zone.confirmed_idx;
    for t in c + 1..bars.len() {
        if inside(&bars[t]) && !inside(&bars[t - 1]) {
            out.retests.push(t);
        }
        let close = bars[t].close().raw();
        let against = match zone.origin {
            SwingKind::Low => close < lo,
            SwingKind::High => close > hi,
        };
        if against {
            out.broken_idx = Some(t);
            break;
        }
    }
    // The run under way at the break or at the last bar must have started
    // after confirmation to be a retest at all.
    if out.touching_now && out.broken_idx.is_none() {
        let mut k = bars.len() - 1;
        while k > c && inside(&bars[k - 1]) {
            k -= 1;
        }
        if k <= c {
            out.touching_now = false;
        }
    }
    out
}

fn zone_events(ctx: &Ctx<'_>, set: &ZoneSet, out: &mut Vec<EdgeEvent>) -> Result<(), KernelError> {
    for zone in &set.zones {
        let side = match zone.origin {
            SwingKind::Low => Bias::Bull,
            SwingKind::High => Bias::Bear,
        };
        for (k, &t) in zone_retests(zone, ctx.bars).retests.iter().enumerate() {
            let ordinal = u32::try_from(k + 1).unwrap_or(u32::MAX);
            let touch = Touch {
                kind: EdgeKind::ZoneRetest,
                side,
                condition: if ordinal == 1 {
                    EdgeCondition::First
                } else {
                    EdgeCondition::Repeat
                },
                anchor: zone.ordinal,
                anchor_confirmed_idx: zone.confirmed_idx,
                ordinal,
                idx: t,
                lo: zone.lo.raw(),
                hi: zone.hi.raw(),
            };
            if let Some(e) = ctx.touch(&touch)? {
                out.push(e);
            }
        }
    }
    Ok(())
}

fn structure_events(
    ctx: &Ctx<'_>,
    ms: &MarketStructure,
    out: &mut Vec<EdgeEvent>,
) -> Result<(), KernelError> {
    let bars = ctx.bars;
    // ── order-block revisits ──
    for (i, b) in ms.order_blocks.iter().enumerate() {
        let Some(m) = b.mitigated_idx else { continue };
        let touch = Touch {
            kind: EdgeKind::BlockRevisit,
            side: b.direction,
            condition: EdgeCondition::of_depth(b.depth),
            anchor: i,
            anchor_confirmed_idx: b.confirmed_idx,
            ordinal: 1,
            idx: m,
            lo: b.lo.raw(),
            hi: b.hi.raw(),
        };
        if let Some(e) = ctx.touch(&touch)? {
            out.push(e);
        }
    }
    // ── BOS retests ──
    for (i, b) in ms.breaks.iter().enumerate() {
        if b.kind != BreakKind::Bos {
            continue;
        }
        let level = b.level.raw();
        let last = b.idx + ctx.p.retest_window;
        let found =
            (b.idx + 1..=last.min(bars.len().saturating_sub(1))).find(|&j| match b.direction {
                Bias::Bull => bars[j].low().raw() <= level,
                Bias::Bear => bars[j].high().raw() >= level,
            });
        let Some(r) = found else { continue };
        let touch = Touch {
            kind: EdgeKind::BreakRetest,
            side: b.direction,
            condition: EdgeCondition::of_depth(b.depth),
            anchor: i,
            anchor_confirmed_idx: b.idx,
            ordinal: 1,
            idx: r,
            lo: level,
            hi: level,
        };
        if let Some(e) = ctx.touch(&touch)? {
            out.push(e);
        }
    }
    // ── sweep reversals ──
    for (i, s) in ms.sweeps.iter().enumerate() {
        let k = s.idx;
        let Some(atr) = ctx.atr[k] else { continue };
        let reach = ceil_ticks(atr.stat() * ctx.p.target_atr, ctx.sf)?;
        let close = bars[k].close().raw();
        let target = match s.direction {
            Bias::Bull => close.checked_add(reach),
            Bias::Bear => close.checked_sub(reach),
        }
        .ok_or(KernelError::Overflow)?;
        let t = Touch {
            kind: EdgeKind::SweepReversal,
            side: s.direction,
            condition: EdgeCondition::Swing,
            anchor: i,
            anchor_confirmed_idx: k,
            ordinal: 1,
            idx: k,
            lo: 0,
            hi: 0,
        };
        let setup = Setup {
            side: s.direction,
            start: k + 1,
            close_only_first: false,
            reference: close,
            target,
            invalidation: Some(s.extreme.raw()),
            horizon: ctx.p.horizon,
        };
        out.push(ctx.event(&t, &setup, Some(atr.stat()), true)?);
    }
    // ── fair-value-gap fills (chart timeframe) ──
    for (i, g) in ms.fair_value_gaps.iter().enumerate() {
        if g.frame != GapFrame::Chart {
            continue;
        }
        let c = g.confirmed_idx;
        // A bull gap fills downward to its low, a bear gap upward to its high.
        let (fill_side, target) = match g.direction {
            Bias::Bull => (Bias::Bear, g.lo.raw()),
            Bias::Bear => (Bias::Bull, g.hi.raw()),
        };
        let t = Touch {
            kind: EdgeKind::GapFill,
            side: g.direction,
            condition: EdgeCondition::Chart,
            anchor: i,
            anchor_confirmed_idx: c,
            ordinal: 1,
            idx: c,
            lo: g.lo.raw(),
            hi: g.hi.raw(),
        };
        let setup = Setup {
            side: fill_side,
            start: c + 1,
            close_only_first: false,
            reference: bars[c].close().raw(),
            target,
            invalidation: None,
            horizon: ctx.p.fvg_horizon,
        };
        out.push(ctx.event(&t, &setup, ctx.atr[c].map(|a| a.stat()), false)?);
    }
    Ok(())
}

/// The zones and structure of one segment the events are read from — handed
/// back so a caller (the chart) can show live anchors under the same rule.
#[derive(Clone, Debug)]
pub struct SegmentEdge {
    /// Labelled events, by event bar then kind, side, condition, anchor.
    pub events: Vec<EdgeEvent>,
    /// The zone set the zone events came from.
    pub zones: ZoneSet,
}

/// Every event of one continuous segment of completed daily bars (oldest
/// first), labelled; a window that runs past the segment is censored with
/// `tail`. Module doc for every rule.
pub fn segment_events(
    bars: &[Bar],
    tail: CensorReason,
    params: Option<&EdgeParams>,
) -> Result<SegmentEdge, KernelError> {
    let p = params.copied().unwrap_or_default();
    p.validate()?;
    check_series(bars)?;
    let zones = build_zones(bars, None, Some(&p.zones))?;
    let Some(first) = bars.first() else {
        return Ok(SegmentEdge {
            events: Vec::new(),
            zones,
        });
    };
    let scale = first.price_scale();
    let ctx = Ctx {
        bars,
        atr: wilder_atr_prefixes(bars, p.zones.swing.atr_period)?,
        scale,
        sf: scale_factor(scale),
        p,
        tail,
    };
    // Trendline breaks are not an event here; `trendline_from = len` skips
    // their per-bar refit.
    let ms = build_market_structure(bars, None, bars.len(), Some(&p.structure))?;
    let mut events = Vec::new();
    zone_events(&ctx, &zones, &mut events)?;
    structure_events(&ctx, &ms, &mut events)?;
    events.sort_by(|a, b| {
        a.idx
            .cmp(&b.idx)
            .then(a.kind.cmp(&b.kind))
            .then(a.side.code().cmp(b.side.code()))
            .then(a.condition.cmp(&b.condition))
            .then(a.anchor.cmp(&b.anchor))
    });
    Ok(SegmentEdge { events, zones })
}

/// Overlap clusters of one instrument's events of **one** group (kind, side,
/// condition): two events share a cluster when they have the same anchor or
/// their label windows `[label_from, window_end]` overlap (transitively).
/// Returns one cluster id per event, in input order (ids are dense from 0, by
/// first appearance in time).
pub fn overlap_clusters(events: &[&EdgeEvent]) -> Vec<u32> {
    let n = events.len();
    let mut parent: Vec<usize> = (0..n).collect();
    fn find(parent: &mut [usize], mut x: usize) -> usize {
        while parent[x] != x {
            parent[x] = parent[parent[x]];
            x = parent[x];
        }
        x
    }
    fn union(parent: &mut [usize], a: usize, b: usize) {
        let (ra, rb) = (find(parent, a), find(parent, b));
        if ra != rb {
            let (lo, hi) = if ra < rb { (ra, rb) } else { (rb, ra) };
            parent[hi] = lo;
        }
    }
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by_key(|&i| (events[i].label_from, events[i].idx, i));
    // Same anchor.
    let mut by_anchor: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
    for &i in &order {
        match by_anchor.get(&events[i].anchor) {
            Some(&j) => union(&mut parent, i, j),
            None => {
                by_anchor.insert(events[i].anchor, i);
            }
        }
    }
    // Overlapping windows (sweep over start order).
    let mut run: Option<(usize, usize)> = None; // (member, max window_end)
    for &i in &order {
        let e = events[i];
        match run {
            Some((member, end)) if e.label_from <= end => {
                union(&mut parent, i, member);
                run = Some((member, end.max(e.window_end)));
            }
            _ => run = Some((i, e.window_end)),
        }
    }
    let mut ids: std::collections::HashMap<usize, u32> = std::collections::HashMap::new();
    let mut out = vec![0u32; n];
    for &i in &order {
        let root = find(&mut parent, i);
        let next = u32::try_from(ids.len()).unwrap_or(u32::MAX);
        out[i] = *ids.entry(root).or_insert(next);
    }
    out
}
