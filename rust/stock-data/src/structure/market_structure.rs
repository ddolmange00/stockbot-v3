//! Market-structure evidence over one timeframe's completed bars (DAT-25) —
//! **observe-only**: nothing here is an entry, stop, sizing or ranking input,
//! and no runner composition reads it. MEA-16 measures it before any weight.
//!
//! Concepts after LuxAlgo "Smart Money Concepts (SMC)", "Break of Structure",
//! "Change of Character", "Order Block", "Liquidity Sweep" and "Trendlines
//! with Breaks" (CC BY-NC-SA 4.0), independent implementation — no LuxAlgo
//! code is used; only the definitions published in the LuxAlgo Library
//! (luxalgo.com/library). Personal, non-commercial use.
//!
//! Every item carries the bar from whose close it is known
//! (`confirmed_idx` / the event bar `idx`), and the fold is causal: the
//! structure of `bars[..=k]` is exactly the whole series' items known by bar
//! `k`, with the same immutable fields; lifecycle indices (mitigation,
//! invalidation, take-out) after `k` are simply not there yet.
//!
//! # Pivots — two depths
//!
//! * **swing** — the zone engine's own causal zigzag
//!   ([`detect_confirmed_swings`], default [`SwingParams`]): the same pivots
//!   the chart's support/resistance zones are built on.
//! * **internal** — a fractal of `internal_len` bars: bar `i` is a pivot high
//!   when its high is strictly above the `L` highs after it and not below the
//!   `L` highs before it (lows mirrored), known at bar `i + L`.
//!
//! # BOS / CHoCH (per depth)
//!
//! Each depth keeps its latest confirmed pivot high and low. A bar's **close**
//! beyond a pivot that was confirmed on an *earlier* bar is a break (one per
//! pivot); a newly confirmed pivot replaces the previous one of its kind.
//! Against the depth's current trend the break is a CHoCH, otherwise a BOS
//! (the first break, with no trend yet, is a BOS); the break sets the trend.
//! An internal break of the same level, same bar and direction as a swing
//! break is not repeated.
//!
//! # Order block
//!
//! For a bullish break at bar `k` of the pivot high at `p`: the move's origin
//! is the lowest low in `(p, k)` (latest on ties), and the block is the last
//! down-closing bar (`close < open`) from that origin back to `p + 1`, as its
//! full `[low, high]` range. None found → no block. Bearish mirrored (highest
//! high, last up-closing bar). Known at `k` (the block does not exist before
//! the break that validates it). After `k`: the first bar reaching the block
//! (`low <= hi` / `high >= lo`) mitigates it; the first **close** through the
//! far edge (`close < lo` / `close > hi`) invalidates it. One block per
//! (bar, direction).
//!
//! # Equal highs / lows
//!
//! Fractal pivots of `equal_len` bars. A pivot high within
//! `equal_atr × ATR` (causal ATR at its confirmation; exact equality in
//! warm-up) of the previous pivot high, with no high in between above the
//! pair, is an EQH known at its confirmation; the first later high above the
//! pair takes it. Lows mirrored.
//!
//! # Liquidity sweep
//!
//! Swing-depth pivots stay live from the bar after their confirmation until a
//! close beyond them (a break — no sweep) or a sweep: a bar whose wick goes
//! beyond the level but whose close does not. One event per bar and side,
//! carrying the furthest swept level and how many were swept.
//!
//! # Trendline break (non-backpaint)
//!
//! The existing diagonal trendline producer ([`compute_trendlines`]) already
//! projects its best support/resistance line one bar past the bars it saw.
//! For each bar `k >= trendline_from`, the lines are fitted on the completed
//! bars before `k` (price = the previous close, ATR = the causal ATR at
//! `k − 1`) and projected to `k`; bar `k`'s close beyond a projection is a
//! break. The line drawn at a bar is the one known before it — later bars
//! never redraw it, so there is no backpaint.

use serde::{Deserialize, Serialize};
use stock_domain::numeric::Price;

use crate::bar::{Bar, check_series};
use crate::error::KernelError;
use crate::indicators::{AtrValue, wilder_atr_prefixes};
use crate::structure::fvg::{Bias, FairValueGap, chart_gaps, floor_ticks, higher_tf_gaps};
use crate::structure::swings::{SwingKind, SwingParams, detect_confirmed_swings};
use crate::structure::trendline::{TrendlineParams, compute_trendlines};
use crate::structure::zones::{ZoneSet, ZoneSource};

/// Rule version of this module's output (bump on any change of a formula,
/// default or rule).
pub const STRUCTURE_RULE: &str = "market-structure.2026-10-03.1";
/// Internal-structure fractal length (bars each side).
pub const DEFAULT_INTERNAL_LEN: usize = 5;
/// Equal-high/low fractal length (bars each side).
pub const DEFAULT_EQUAL_LEN: usize = 3;
/// Equal-high/low tolerance, in ATRs.
pub const DEFAULT_EQUAL_ATR: f64 = 0.1;
/// Minimum fair-value gap, in ATRs.
pub const DEFAULT_FVG_MIN_ATR: f64 = 0.1;

/// Parameters. Every value is a structure prior, not a measured edge;
/// [`STRUCTURE_RULE`] names the set.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct StructureParams {
    /// Swing-depth pivots (the zone engine's default) and the ATR period.
    pub swing: SwingParams,
    /// Internal fractal length.
    pub internal_len: usize,
    /// Equal-high/low fractal length.
    pub equal_len: usize,
    /// Equal-high/low tolerance in ATRs.
    pub equal_atr: f64,
    /// Minimum fair-value gap in ATRs.
    pub fvg_min_atr: f64,
    /// Trendline producer parameters (its defaults).
    pub trendline: TrendlineParams,
}

impl Default for StructureParams {
    fn default() -> Self {
        StructureParams {
            swing: SwingParams::default(),
            internal_len: DEFAULT_INTERNAL_LEN,
            equal_len: DEFAULT_EQUAL_LEN,
            equal_atr: DEFAULT_EQUAL_ATR,
            fvg_min_atr: DEFAULT_FVG_MIN_ATR,
            trendline: TrendlineParams::default(),
        }
    }
}

impl StructureParams {
    /// Refuses a zero length or ATR period, a non-finite or negative
    /// tolerance, and an invalid trendline parameter set.
    pub fn validate(&self) -> Result<(), KernelError> {
        for (name, value) in [
            ("internal_len", self.internal_len),
            ("equal_len", self.equal_len),
            ("swing.atr_period", self.swing.atr_period),
        ] {
            if value == 0 {
                return Err(KernelError::InvalidParameter {
                    name: "StructureParams",
                    reason: format!("{name} must be >= 1"),
                });
            }
        }
        for (name, value) in [
            ("equal_atr", self.equal_atr),
            ("fvg_min_atr", self.fvg_min_atr),
        ] {
            if !value.is_finite() || value < 0.0 {
                return Err(KernelError::InvalidParameter {
                    name: "StructureParams",
                    reason: format!("{name} must be finite and >= 0, got {value}"),
                });
            }
        }
        self.trendline.validate()
    }
}

/// Pivot depth.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Depth {
    /// Fractal of `internal_len` bars.
    Internal,
    /// The zone engine's zigzag.
    Swing,
}

impl Depth {
    /// Wire code.
    pub const fn code(self) -> &'static str {
        match self {
            Depth::Internal => "INTERNAL",
            Depth::Swing => "SWING",
        }
    }
}

/// Break kind relative to the depth's trend.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BreakKind {
    /// With the trend (or the first break).
    Bos,
    /// Against the trend.
    Choch,
}

impl BreakKind {
    /// Wire code.
    pub const fn code(self) -> &'static str {
        match self {
            BreakKind::Bos => "BOS",
            BreakKind::Choch => "CHOCH",
        }
    }
}

/// A confirmed pivot of either depth.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StructurePivot {
    /// Pivot bar.
    pub idx: usize,
    /// Bar from whose close the pivot is known.
    pub confirmed_idx: usize,
    /// High or low.
    pub kind: SwingKind,
    /// The bar's high (pivot high) or low (pivot low).
    pub price: Price,
}

/// A close through a confirmed pivot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StructureBreak {
    /// Pivot depth.
    pub depth: Depth,
    /// BOS or CHoCH.
    pub kind: BreakKind,
    /// `Bull` = close above a pivot high, `Bear` = close below a pivot low.
    pub direction: Bias,
    /// The broken pivot's price.
    pub level: Price,
    /// The broken pivot's bar.
    pub pivot_idx: usize,
    /// The broken pivot's confirming bar.
    pub pivot_confirmed_idx: usize,
    /// The breaking bar — the event is known at its close.
    pub idx: usize,
}

/// An order block's state as of the last bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BlockState {
    /// Not revisited since the break.
    Active,
    /// Revisited, not closed through.
    Mitigated,
    /// Closed through the far edge.
    Invalidated,
}

impl BlockState {
    /// Wire code.
    pub const fn code(self) -> &'static str {
        match self {
            BlockState::Active => "ACTIVE",
            BlockState::Mitigated => "MITIGATED",
            BlockState::Invalidated => "INVALIDATED",
        }
    }
}

/// An order block (module doc).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrderBlock {
    /// Depth of the validating break.
    pub depth: Depth,
    /// `Bull` = demand (below the break), `Bear` = supply.
    pub direction: Bias,
    /// Kind of the validating break.
    pub cause: BreakKind,
    /// Block lower bound (the candle's low).
    pub lo: Price,
    /// Block upper bound (the candle's high).
    pub hi: Price,
    /// The block candle.
    pub idx: usize,
    /// The validating break's bar — the block is known from its close.
    pub confirmed_idx: usize,
    /// The pivot the validating break went through.
    pub break_pivot_idx: usize,
    /// First revisit after `confirmed_idx`.
    pub mitigated_idx: Option<usize>,
    /// First close through the far edge after `confirmed_idx`.
    pub invalidated_idx: Option<usize>,
}

impl OrderBlock {
    /// State as of the last bar.
    pub fn state(&self) -> BlockState {
        if self.invalidated_idx.is_some() {
            BlockState::Invalidated
        } else if self.mitigated_idx.is_some() {
            BlockState::Mitigated
        } else {
            BlockState::Active
        }
    }
}

/// Equal highs (`kind = High`) or equal lows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EqualLevel {
    /// `High` = EQH, `Low` = EQL.
    pub kind: SwingKind,
    /// Lower of the two pivot prices.
    pub lo: Price,
    /// Higher of the two pivot prices.
    pub hi: Price,
    /// Earlier pivot bar.
    pub first_idx: usize,
    /// Later pivot bar.
    pub second_idx: usize,
    /// The later pivot's confirming bar — the pair is known from its close.
    pub confirmed_idx: usize,
    /// First later bar beyond the pair (high above `hi` / low below `lo`).
    pub taken_idx: Option<usize>,
}

/// A wick beyond swing liquidity that closed back (module doc).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiquiditySweep {
    /// `Bear` = highs swept (close back below), `Bull` = lows swept.
    pub direction: Bias,
    /// The furthest swept pivot price.
    pub level: Price,
    /// That pivot's bar.
    pub pivot_idx: usize,
    /// That pivot's confirming bar.
    pub pivot_confirmed_idx: usize,
    /// The sweeping bar.
    pub idx: usize,
    /// The sweeping bar's wick extreme (high for `Bear`, low for `Bull`).
    pub extreme: Price,
    /// Live levels swept on this bar.
    pub levels_swept: u32,
}

/// A close through the as-of trendline projection (module doc).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TrendlineBreak {
    /// `Bull` = close above the resistance line, `Bear` = below the support line.
    pub direction: Bias,
    /// The line's projection at the breaking bar (tick grid).
    pub level: Price,
    /// The breaking bar.
    pub idx: usize,
    /// The line's slope, price units per bar.
    pub slope: f64,
    /// The line's touches over the bars it was fitted on.
    pub touches: u32,
}

/// Every structure item of one series as of its last bar.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MarketStructure {
    /// Internal fractal pivots, confirmation order.
    pub internal_pivots: Vec<StructurePivot>,
    /// Swing zigzag pivots, confirmation order.
    pub swing_pivots: Vec<StructurePivot>,
    /// BOS/CHoCH of both depths, by bar (swing before internal on one bar).
    pub breaks: Vec<StructureBreak>,
    /// Order blocks, by confirmation.
    pub order_blocks: Vec<OrderBlock>,
    /// Chart-timeframe then higher-timeframe gaps, each by confirmation.
    pub fair_value_gaps: Vec<FairValueGap>,
    /// Equal highs/lows, by confirmation.
    pub equal_levels: Vec<EqualLevel>,
    /// Liquidity sweeps, by bar.
    pub sweeps: Vec<LiquiditySweep>,
    /// Trendline breaks at bars `>= trendline_from`, by bar.
    pub trendline_breaks: Vec<TrendlineBreak>,
    /// Index of the last bar (`None` for an empty series).
    pub as_of_idx: Option<usize>,
    /// First bar evaluated for trendline breaks.
    pub trendline_from: usize,
    /// Whether higher-timeframe gaps were evaluated.
    pub higher_tf: bool,
    /// The parameters used.
    pub params: StructureParams,
}

/// Fractal pivots of `len` bars each side (module doc), by confirmation.
pub fn fractal_pivots(bars: &[Bar], len: usize) -> Vec<StructurePivot> {
    let mut out = Vec::new();
    if len == 0 || bars.len() < 2 * len + 1 {
        return out;
    }
    for i in len..bars.len() - len {
        let (h, l) = (bars[i].high().raw(), bars[i].low().raw());
        let left = &bars[i - len..i];
        let right = &bars[i + 1..=i + len];
        if right.iter().all(|b| b.high().raw() < h) && left.iter().all(|b| b.high().raw() <= h) {
            out.push(StructurePivot {
                idx: i,
                confirmed_idx: i + len,
                kind: SwingKind::High,
                price: bars[i].high(),
            });
        }
        if right.iter().all(|b| b.low().raw() > l) && left.iter().all(|b| b.low().raw() >= l) {
            out.push(StructurePivot {
                idx: i,
                confirmed_idx: i + len,
                kind: SwingKind::Low,
                price: bars[i].low(),
            });
        }
    }
    out
}

/// BOS/CHoCH over one depth's pivots (module doc).
fn breaks_over(bars: &[Bar], pivots: &[StructurePivot], depth: Depth) -> Vec<StructureBreak> {
    let mut out = Vec::new();
    let mut trend: Option<Bias> = None;
    let mut high: Option<(StructurePivot, bool)> = None;
    let mut low: Option<(StructurePivot, bool)> = None;
    let mut next = 0usize;
    for (k, bar) in bars.iter().enumerate() {
        let close = bar.close().raw();
        for (slot, direction) in [(&mut high, Bias::Bull), (&mut low, Bias::Bear)] {
            let Some((pivot, crossed)) = slot.as_mut() else {
                continue;
            };
            let beyond = match direction {
                Bias::Bull => close > pivot.price.raw(),
                Bias::Bear => close < pivot.price.raw(),
            };
            if *crossed || !beyond {
                continue;
            }
            *crossed = true;
            let against = matches!(
                (trend, direction),
                (Some(Bias::Bear), Bias::Bull) | (Some(Bias::Bull), Bias::Bear)
            );
            out.push(StructureBreak {
                depth,
                kind: if against {
                    BreakKind::Choch
                } else {
                    BreakKind::Bos
                },
                direction,
                level: pivot.price,
                pivot_idx: pivot.idx,
                pivot_confirmed_idx: pivot.confirmed_idx,
                idx: k,
            });
            trend = Some(direction);
        }
        while next < pivots.len() && pivots[next].confirmed_idx <= k {
            let pivot = pivots[next];
            match pivot.kind {
                SwingKind::High => high = Some((pivot, false)),
                SwingKind::Low => low = Some((pivot, false)),
            }
            next += 1;
        }
    }
    out
}

/// The order block a break validates, without its lifecycle (module doc).
fn order_block_for(bars: &[Bar], brk: &StructureBreak) -> Option<OrderBlock> {
    let (p, k) = (brk.pivot_idx, brk.idx);
    if k < p + 2 {
        return None;
    }
    // The move's origin in (p, k), latest on ties.
    let mut origin = p + 1;
    for j in p + 1..k {
        let better = match brk.direction {
            Bias::Bull => bars[j].low().raw() <= bars[origin].low().raw(),
            Bias::Bear => bars[j].high().raw() >= bars[origin].high().raw(),
        };
        if better {
            origin = j;
        }
    }
    let candle = (p + 1..=origin).rev().find(|&j| {
        let (o, c) = (bars[j].open().raw(), bars[j].close().raw());
        match brk.direction {
            Bias::Bull => c < o,
            Bias::Bear => c > o,
        }
    })?;
    Some(OrderBlock {
        depth: brk.depth,
        direction: brk.direction,
        cause: brk.kind,
        lo: bars[candle].low(),
        hi: bars[candle].high(),
        idx: candle,
        confirmed_idx: k,
        break_pivot_idx: p,
        mitigated_idx: None,
        invalidated_idx: None,
    })
}

/// Mitigation and invalidation of a block over the bars after its break.
fn track_block(block: &mut OrderBlock, bars: &[Bar]) {
    let (lo, hi) = (block.lo.raw(), block.hi.raw());
    for (t, bar) in bars.iter().enumerate().skip(block.confirmed_idx + 1) {
        let (reached, through) = match block.direction {
            Bias::Bull => (bar.low().raw() <= hi, bar.close().raw() < lo),
            Bias::Bear => (bar.high().raw() >= lo, bar.close().raw() > hi),
        };
        if reached && block.mitigated_idx.is_none() {
            block.mitigated_idx = Some(t);
        }
        if through {
            block.invalidated_idx = Some(t);
            break;
        }
    }
}

/// Equal highs/lows over fractal pivots (module doc).
fn equal_levels(
    bars: &[Bar],
    pivots: &[StructurePivot],
    atr: &[Option<AtrValue>],
    equal_atr: f64,
    scale: u8,
) -> Result<Vec<EqualLevel>, KernelError> {
    let mut out = Vec::new();
    let mut previous: [Option<StructurePivot>; 2] = [None, None];
    for pivot in pivots {
        let slot = usize::from(pivot.kind == SwingKind::Low);
        if let Some(prev) = previous[slot] {
            let tol = match atr[pivot.confirmed_idx] {
                Some(a) => floor_ticks(a.stat() * equal_atr, scale)?,
                None => 0,
            };
            let (a, b) = (prev.price.raw(), pivot.price.raw());
            let (lo, hi) = (a.min(b), a.max(b));
            let between = &bars[prev.idx + 1..pivot.idx];
            let clear = match pivot.kind {
                SwingKind::High => between.iter().all(|x| x.high().raw() <= hi),
                SwingKind::Low => between.iter().all(|x| x.low().raw() >= lo),
            };
            if hi - lo <= tol && clear {
                let (lo_p, hi_p) = if a <= b {
                    (prev.price, pivot.price)
                } else {
                    (pivot.price, prev.price)
                };
                let taken_idx = bars
                    .iter()
                    .enumerate()
                    .skip(pivot.confirmed_idx + 1)
                    .find(|(_, x)| match pivot.kind {
                        SwingKind::High => x.high().raw() > hi,
                        SwingKind::Low => x.low().raw() < lo,
                    })
                    .map(|(t, _)| t);
                out.push(EqualLevel {
                    kind: pivot.kind,
                    lo: lo_p,
                    hi: hi_p,
                    first_idx: prev.idx,
                    second_idx: pivot.idx,
                    confirmed_idx: pivot.confirmed_idx,
                    taken_idx,
                });
            }
        }
        previous[slot] = Some(*pivot);
    }
    Ok(out)
}

/// Liquidity sweeps of swing pivots (module doc).
fn sweeps(bars: &[Bar], pivots: &[StructurePivot]) -> Result<Vec<LiquiditySweep>, KernelError> {
    let mut out = Vec::new();
    let mut highs: Vec<StructurePivot> = Vec::new();
    let mut lows: Vec<StructurePivot> = Vec::new();
    let mut next = 0usize;
    for (k, bar) in bars.iter().enumerate() {
        let (h, l, c) = (bar.high().raw(), bar.low().raw(), bar.close().raw());
        for (live, direction) in [(&mut highs, Bias::Bear), (&mut lows, Bias::Bull)] {
            let mut furthest: Option<StructurePivot> = None;
            let mut count: u32 = 0;
            live.retain(|p| {
                let level = p.price.raw();
                let (closed_beyond, wicked_beyond) = match direction {
                    Bias::Bear => (c > level, h > level),
                    Bias::Bull => (c < level, l < level),
                };
                if closed_beyond {
                    return false;
                }
                if !wicked_beyond {
                    return true;
                }
                count = count.saturating_add(1);
                let further = furthest.is_none_or(|f| match direction {
                    Bias::Bear => level >= f.price.raw(),
                    Bias::Bull => level <= f.price.raw(),
                });
                if further {
                    furthest = Some(*p);
                }
                false
            });
            if let Some(p) = furthest {
                out.push(LiquiditySweep {
                    direction,
                    level: p.price,
                    pivot_idx: p.idx,
                    pivot_confirmed_idx: p.confirmed_idx,
                    idx: k,
                    extreme: match direction {
                        Bias::Bear => bar.high(),
                        Bias::Bull => bar.low(),
                    },
                    levels_swept: count,
                });
            }
        }
        while next < pivots.len() && pivots[next].confirmed_idx <= k {
            let pivot = pivots[next];
            match pivot.kind {
                SwingKind::High => highs.push(pivot),
                SwingKind::Low => lows.push(pivot),
            }
            next += 1;
        }
    }
    Ok(out)
}

/// Trendline breaks at bars `>= from` (module doc).
fn trendline_breaks(
    bars: &[Bar],
    from: usize,
    atr: &[Option<AtrValue>],
    params: &TrendlineParams,
) -> Result<Vec<TrendlineBreak>, KernelError> {
    let mut out = Vec::new();
    for k in from.max(1)..bars.len() {
        let Some(a) = atr[k - 1] else {
            continue;
        };
        // `compute_trendlines` reads only the last `lookback_bars` of what it
        // is given, so the slice is the same input in less copying.
        let window = &bars[k.saturating_sub(params.lookback_bars)..k];
        let Some(lines) = compute_trendlines(window, bars[k - 1].close(), a, Some(params))? else {
            continue;
        };
        let close = bars[k].close().raw();
        if let Some(fit) = lines.resistance_fit
            && close > fit.value.raw()
        {
            out.push(TrendlineBreak {
                direction: Bias::Bull,
                level: fit.value,
                idx: k,
                slope: fit.slope,
                touches: fit.touches,
            });
        }
        if let Some(fit) = lines.support_fit
            && close < fit.value.raw()
        {
            out.push(TrendlineBreak {
                direction: Bias::Bear,
                level: fit.value,
                idx: k,
                slope: fit.slope,
                touches: fit.touches,
            });
        }
    }
    Ok(out)
}

/// Market structure of `bars` (completed bars of one timeframe, oldest first)
/// as of its last bar — module doc for every rule.
///
/// `higher_tf_keys` (one non-decreasing period key per bar, e.g. the ISO week)
/// adds fair-value gaps of the **completed** higher-timeframe periods;
/// `None` = chart-timeframe gaps only. Trendline breaks are evaluated at bars
/// `>= trendline_from` (each from the bars before it, so the bound changes
/// which bars are evaluated, never an event's value).
pub fn build_market_structure(
    bars: &[Bar],
    higher_tf_keys: Option<&[i64]>,
    trendline_from: usize,
    params: Option<&StructureParams>,
) -> Result<MarketStructure, KernelError> {
    let p = params.copied().unwrap_or_default();
    p.validate()?;
    check_series(bars)?;
    let empty = MarketStructure {
        internal_pivots: Vec::new(),
        swing_pivots: Vec::new(),
        breaks: Vec::new(),
        order_blocks: Vec::new(),
        fair_value_gaps: Vec::new(),
        equal_levels: Vec::new(),
        sweeps: Vec::new(),
        trendline_breaks: Vec::new(),
        as_of_idx: None,
        trendline_from,
        higher_tf: higher_tf_keys.is_some(),
        params: p,
    };
    let Some(first) = bars.first() else {
        if let Some(keys) = higher_tf_keys
            && !keys.is_empty()
        {
            return Err(KernelError::InvalidParameter {
                name: "higher_tf_keys",
                reason: format!("{} keys for 0 bars", keys.len()),
            });
        }
        return Ok(empty);
    };
    let scale = first.price_scale();
    let atr = wilder_atr_prefixes(bars, p.swing.atr_period)?;

    let internal_pivots = fractal_pivots(bars, p.internal_len);
    let swing_pivots: Vec<StructurePivot> = detect_confirmed_swings(bars, &p.swing, None)?
        .into_iter()
        .map(|c| StructurePivot {
            idx: c.swing.idx,
            confirmed_idx: c.confirmed_idx,
            kind: c.swing.kind,
            price: c.swing.price,
        })
        .collect();

    // ── BOS / CHoCH ──
    let swing_breaks = breaks_over(bars, &swing_pivots, Depth::Swing);
    let mut breaks: Vec<StructureBreak> = breaks_over(bars, &internal_pivots, Depth::Internal)
        .into_iter()
        .filter(|b| {
            !swing_breaks.iter().any(|s| {
                s.idx == b.idx && s.direction == b.direction && s.level.raw() == b.level.raw()
            })
        })
        .collect();
    breaks.extend(swing_breaks);
    breaks.sort_by(|a, b| {
        a.idx
            .cmp(&b.idx)
            .then_with(|| b.depth.cmp(&a.depth))
            .then_with(|| a.direction.code().cmp(b.direction.code()))
    });

    // ── order blocks ──
    let mut order_blocks: Vec<OrderBlock> = Vec::new();
    for brk in &breaks {
        let Some(mut block) = order_block_for(bars, brk) else {
            continue;
        };
        if order_blocks
            .iter()
            .any(|b| b.idx == block.idx && b.direction == block.direction)
        {
            continue;
        }
        track_block(&mut block, bars);
        order_blocks.push(block);
    }

    // ── fair-value gaps ──
    let mut fair_value_gaps = chart_gaps(bars, p.swing.atr_period, p.fvg_min_atr)?;
    if let Some(keys) = higher_tf_keys {
        fair_value_gaps.extend(higher_tf_gaps(
            bars,
            keys,
            p.swing.atr_period,
            p.fvg_min_atr,
        )?);
    }

    let equal_pivots = fractal_pivots(bars, p.equal_len);
    let equal_levels = equal_levels(bars, &equal_pivots, &atr, p.equal_atr, scale)?;
    let sweeps = sweeps(bars, &swing_pivots)?;
    let trendline_breaks = trendline_breaks(bars, trendline_from, &atr, &p.trendline)?;

    Ok(MarketStructure {
        internal_pivots,
        swing_pivots,
        breaks,
        order_blocks,
        fair_value_gaps,
        equal_levels,
        sweeps,
        trendline_breaks,
        as_of_idx: Some(bars.len() - 1),
        ..empty
    })
}

/// Structure evidence at one swing zone — a separate list beside the zone set
/// (the zone's own `sources`, `families`, `strength` and ranking are not
/// touched).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ZoneEvidence {
    /// The zone's `ordinal`.
    pub ordinal: usize,
    /// Distinct structure sources, by name.
    pub sources: Vec<ZoneSource>,
}

/// Which structure items sit at which swing zone, as of the set's last bar.
///
/// Tolerance = the zone set's `merge_atr × ATR(as-of)` (the same band the
/// zone engine attaches key levels with). A break, sweep or equal level
/// attaches when its level is within the band of the box; a live order block
/// (not invalidated) or a live gap (open or touched) when its box overlaps the
/// band. Only zones with at least one source are listed, by ordinal.
pub fn structure_zone_evidence(
    set: &ZoneSet,
    structure: &MarketStructure,
) -> Result<Vec<ZoneEvidence>, KernelError> {
    if set.as_of_idx != structure.as_of_idx {
        return Err(KernelError::InvalidParameter {
            name: "structure",
            reason: format!(
                "zone set as of {:?} but structure as of {:?} — same bars required",
                set.as_of_idx, structure.as_of_idx
            ),
        });
    }
    let Some(first) = set.zones.first() else {
        return Ok(Vec::new());
    };
    let scale = first.lo.scale();
    let tol = match set.atr {
        Some(a) => floor_ticks(a.stat() * set.params.merge_atr, scale)?,
        None => 0,
    };
    let mut out = Vec::new();
    for zone in &set.zones {
        let (lo, hi) = (
            zone.lo.raw().saturating_sub(tol),
            zone.hi.raw().saturating_add(tol),
        );
        let near = |p: Price| p.raw() >= lo && p.raw() <= hi;
        let overlaps = |a: Price, b: Price| a.raw() <= hi && b.raw() >= lo;
        let mut sources: Vec<ZoneSource> = Vec::new();
        for b in structure.breaks.iter().filter(|b| near(b.level)) {
            sources.push(match b.kind {
                BreakKind::Bos => ZoneSource::Bos,
                BreakKind::Choch => ZoneSource::Choch,
            });
        }
        if structure.sweeps.iter().any(|s| near(s.level)) {
            sources.push(ZoneSource::LiquiditySweep);
        }
        for e in structure
            .equal_levels
            .iter()
            .filter(|e| overlaps(e.lo, e.hi))
        {
            sources.push(match e.kind {
                SwingKind::High => ZoneSource::EqualHighs,
                SwingKind::Low => ZoneSource::EqualLows,
            });
        }
        if structure
            .order_blocks
            .iter()
            .any(|b| b.state() != BlockState::Invalidated && overlaps(b.lo, b.hi))
        {
            sources.push(ZoneSource::OrderBlock);
        }
        if structure
            .fair_value_gaps
            .iter()
            .any(|g| g.state().is_live() && overlaps(g.lo, g.hi))
        {
            sources.push(ZoneSource::FairValueGap);
        }
        if sources.is_empty() {
            continue;
        }
        sources.sort_by(|a, b| a.name().cmp(b.name()));
        sources.dedup();
        out.push(ZoneEvidence {
            ordinal: zone.ordinal,
            sources,
        });
    }
    Ok(out)
}
