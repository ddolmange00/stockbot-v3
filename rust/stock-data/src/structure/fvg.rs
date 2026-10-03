//! Fair-value gaps (three-bar imbalances) on the chart's own timeframe and on
//! **completed** higher-timeframe bars (DAT-25, observe-only).
//!
//! Concept after LuxAlgo "Fair Value Gap" / "Smart Money Concepts"
//! (CC BY-NC-SA 4.0), independent implementation — no LuxAlgo code is used;
//! only the published definition (luxalgo.com/library/concept/fair-value-gap).
//!
//! # Gap
//!
//! Bars `i-2, i-1, i` (completed, oldest first):
//!
//! * bullish — `low[i] > high[i-2]`: the box is `[high[i-2], low[i]]`;
//! * bearish — `high[i] < low[i-2]`: the box is `[high[i], low[i-2]]`;
//! * the gap must be at least `min_gap_atr × ATR(i)` wide (the causal Wilder
//!   ATR at the third bar, floored to ticks; in ATR warm-up the floor is 0 — a
//!   strictly positive gap only, never a guessed width).
//!
//! `created_idx = i-1` (the displacement bar), `confirmed_idx = i`: the gap
//! does not exist before the third bar has completed.
//!
//! # Fill (bars after `confirmed_idx`, first occurrence each)
//!
//! | event | bullish | bearish |
//! |---|---|---|
//! | `touched_idx` — price re-entered the gap | `low <= hi` | `high >= lo` |
//! | `filled_idx` — a wick traded the whole gap | `low <= lo` | `high >= hi` |
//! | `invalidated_idx` — a close through the far edge (inversion) | `close < lo` | `close > hi` |
//!
//! Scanning stops at invalidation. The box itself never changes.
//!
//! # Higher timeframe (MTF)
//!
//! [`higher_tf_gaps`] groups the chart bars by a caller-supplied period key
//! (an ISO week, say) and runs the same rule over the grouped bars — but a
//! period is used only once it is **complete**, and it is known complete only
//! at the first chart bar of a later period. The forming period never enters
//! a gap, so the Pine idiom `request.security(…, lookahead_on)` + `high[0]`
//! (which reads the current, unfinished higher bar's extremes) has no
//! equivalent here. A higher-timeframe gap is confirmed at the chart bar that
//! first proves its third period closed; its fill is tracked on chart bars
//! after that. No exchange calendar is needed for that rule; the cost is a
//! one-bar delay against a calendar that could prove the last session.

use serde::{Deserialize, Serialize};
use stock_domain::numeric::{Fixed, Price};

use crate::bar::{Bar, check_series, scale_factor};
use crate::error::KernelError;
use crate::indicators::{AtrValue, wilder_atr_prefixes};

/// Which way the imbalance points.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Bias {
    /// Upward (support side).
    Bull,
    /// Downward (resistance side).
    Bear,
}

impl Bias {
    /// Wire code.
    pub const fn code(self) -> &'static str {
        match self {
            Bias::Bull => "BULL",
            Bias::Bear => "BEAR",
        }
    }
}

/// The bars a gap was found on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum GapFrame {
    /// The chart's own bars.
    Chart,
    /// Completed higher-timeframe periods of the chart's bars.
    Higher,
}

impl GapFrame {
    /// Wire code.
    pub const fn code(self) -> &'static str {
        match self {
            GapFrame::Chart => "CHART",
            GapFrame::Higher => "HIGHER",
        }
    }
}

/// A gap's state as of the last bar (derived from the fill indices).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum GapState {
    /// Not revisited yet.
    Open,
    /// Re-entered, not traded through.
    Touched,
    /// A wick traded the whole gap; no close beyond it yet.
    Filled,
    /// A close through the far edge.
    Invalidated,
}

impl GapState {
    /// Wire code.
    pub const fn code(self) -> &'static str {
        match self {
            GapState::Open => "OPEN",
            GapState::Touched => "TOUCHED",
            GapState::Filled => "FILLED",
            GapState::Invalidated => "INVALIDATED",
        }
    }

    /// Still an imbalance (open or only touched).
    pub const fn is_live(self) -> bool {
        matches!(self, GapState::Open | GapState::Touched)
    }
}

/// One fair-value gap (module doc). Indices are chart-bar indices.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FairValueGap {
    /// Direction.
    pub direction: Bias,
    /// Chart or higher timeframe.
    pub frame: GapFrame,
    /// Box lower bound (immutable).
    pub lo: Price,
    /// Box upper bound (immutable).
    pub hi: Price,
    /// The displacement bar (for a higher-timeframe gap: the first chart bar
    /// of the middle period).
    pub created_idx: usize,
    /// The bar from whose close the gap is known.
    pub confirmed_idx: usize,
    /// First re-entry after confirmation.
    pub touched_idx: Option<usize>,
    /// First wick through the whole gap.
    pub filled_idx: Option<usize>,
    /// First close through the far edge.
    pub invalidated_idx: Option<usize>,
}

impl FairValueGap {
    /// State as of the last bar.
    pub fn state(&self) -> GapState {
        if self.invalidated_idx.is_some() {
            GapState::Invalidated
        } else if self.filled_idx.is_some() {
            GapState::Filled
        } else if self.touched_idx.is_some() {
            GapState::Touched
        } else {
            GapState::Open
        }
    }
}

/// `value` price units → ticks, floored (a tolerance never widens by rounding).
pub(crate) fn floor_ticks(value: f64, scale: u8) -> Result<i64, KernelError> {
    let scaled = value * scale_factor(scale);
    if !scaled.is_finite() {
        return Err(KernelError::NonFinite("structure tolerance"));
    }
    let rounded = scaled.floor();
    if !(0.0..9.0e18).contains(&rounded) {
        return Err(KernelError::Overflow);
    }
    Ok(rounded as i64)
}

/// The minimum gap in ticks at a bar with causal ATR `atr`.
fn min_gap(atr: Option<AtrValue>, min_gap_atr: f64, scale: u8) -> Result<i64, KernelError> {
    match atr {
        Some(a) => floor_ticks(a.stat() * min_gap_atr, scale),
        None => Ok(0),
    }
}

/// The gap formed by three consecutive bars, if any (`(direction, lo, hi)` in
/// ticks), at least `min` ticks wide.
fn three_bar_gap(first: &Bar, third: &Bar, min: i64) -> Option<(Bias, i64, i64)> {
    let (h1, l1) = (first.high().raw(), first.low().raw());
    let (h3, l3) = (third.high().raw(), third.low().raw());
    if l3 > h1 && l3 - h1 >= min {
        return Some((Bias::Bull, h1, l3));
    }
    if h3 < l1 && l1 - h3 >= min {
        return Some((Bias::Bear, h3, l1));
    }
    None
}

/// Fill indices of a gap over `bars` after `confirmed_idx` (module doc table).
fn track_fill(gap: &mut FairValueGap, bars: &[Bar]) {
    let (lo, hi) = (gap.lo.raw(), gap.hi.raw());
    for (t, bar) in bars.iter().enumerate().skip(gap.confirmed_idx + 1) {
        let (low, high, close) = (bar.low().raw(), bar.high().raw(), bar.close().raw());
        let (touched, filled, invalid) = match gap.direction {
            Bias::Bull => (low <= hi, low <= lo, close < lo),
            Bias::Bear => (high >= lo, high >= hi, close > hi),
        };
        if touched && gap.touched_idx.is_none() {
            gap.touched_idx = Some(t);
        }
        if filled && gap.filled_idx.is_none() {
            gap.filled_idx = Some(t);
        }
        if invalid {
            gap.invalidated_idx = Some(t);
            break;
        }
    }
}

fn price(raw: i64, scale: u8) -> Result<Price, KernelError> {
    Fixed::new(raw, scale).map_err(KernelError::from)
}

fn check_min_gap(min_gap_atr: f64) -> Result<(), KernelError> {
    if !min_gap_atr.is_finite() || min_gap_atr < 0.0 {
        return Err(KernelError::InvalidParameter {
            name: "min_gap_atr",
            reason: format!("must be finite and >= 0, got {min_gap_atr}"),
        });
    }
    Ok(())
}

/// Fair-value gaps on the chart's own completed bars, in confirmation order.
pub fn chart_gaps(
    bars: &[Bar],
    atr_period: usize,
    min_gap_atr: f64,
) -> Result<Vec<FairValueGap>, KernelError> {
    check_min_gap(min_gap_atr)?;
    check_series(bars)?;
    let Some(first) = bars.first() else {
        return Ok(Vec::new());
    };
    let scale = first.price_scale();
    let atr = wilder_atr_prefixes(bars, atr_period)?;
    let mut out = Vec::new();
    for i in 2..bars.len() {
        let min = min_gap(atr[i], min_gap_atr, scale)?;
        if let Some((direction, lo, hi)) = three_bar_gap(&bars[i - 2], &bars[i], min) {
            let mut gap = FairValueGap {
                direction,
                frame: GapFrame::Chart,
                lo: price(lo, scale)?,
                hi: price(hi, scale)?,
                created_idx: i - 1,
                confirmed_idx: i,
                touched_idx: None,
                filled_idx: None,
                invalidated_idx: None,
            };
            track_fill(&mut gap, bars);
            out.push(gap);
        }
    }
    Ok(out)
}

/// One completed higher-timeframe period: its rolled-up bar, its first chart
/// bar, and the chart bar at which it is first known complete.
struct Period {
    bar: Bar,
    start: usize,
    known_at: usize,
}

/// Completed periods of `bars` grouped by `period_keys` (module doc).
fn completed_periods(bars: &[Bar], period_keys: &[i64]) -> Result<Vec<Period>, KernelError> {
    if period_keys.len() != bars.len() {
        return Err(KernelError::InvalidParameter {
            name: "period_keys",
            reason: format!(
                "{} keys for {} bars — one key per chart bar",
                period_keys.len(),
                bars.len()
            ),
        });
    }
    if let Some(k) = period_keys.windows(2).position(|w| w[1] < w[0]) {
        return Err(KernelError::InvalidParameter {
            name: "period_keys",
            reason: format!("period key decreases at bar {}", k + 1),
        });
    }
    // Group starts: every index whose key differs from the previous one.
    let mut starts: Vec<usize> = Vec::new();
    for (i, key) in period_keys.iter().enumerate() {
        if i == 0 || *key != period_keys[i - 1] {
            starts.push(i);
        }
    }
    let mut out = Vec::new();
    // The last group has no later bar: it is not known complete — skipped.
    for g in 0..starts.len().saturating_sub(1) {
        let (start, next) = (starts[g], starts[g + 1]);
        let members = &bars[start..next];
        let mut high = members[0].high();
        let mut low = members[0].low();
        let mut volume: i64 = 0;
        for b in members {
            if b.high().raw() > high.raw() {
                high = b.high();
            }
            if b.low().raw() < low.raw() {
                low = b.low();
            }
            volume = volume
                .checked_add(b.volume())
                .ok_or(KernelError::Overflow)?;
        }
        let bar = Bar::new(
            members[0].ts_ns(),
            members[0].open(),
            high,
            low,
            members[members.len() - 1].close(),
            volume,
        )?;
        out.push(Period {
            bar,
            start,
            known_at: next,
        });
    }
    Ok(out)
}

/// Fair-value gaps on the **completed** higher-timeframe periods of `bars`
/// (`period_keys[i]` = the period of chart bar `i`, non-decreasing), with
/// chart-bar indices and fill tracked on the chart bars (module doc).
pub fn higher_tf_gaps(
    bars: &[Bar],
    period_keys: &[i64],
    atr_period: usize,
    min_gap_atr: f64,
) -> Result<Vec<FairValueGap>, KernelError> {
    check_min_gap(min_gap_atr)?;
    check_series(bars)?;
    let Some(first) = bars.first() else {
        if period_keys.is_empty() {
            return Ok(Vec::new());
        }
        return Err(KernelError::InvalidParameter {
            name: "period_keys",
            reason: format!("{} keys for 0 bars", period_keys.len()),
        });
    };
    let scale = first.price_scale();
    let periods = completed_periods(bars, period_keys)?;
    let htf: Vec<Bar> = periods.iter().map(|p| p.bar).collect();
    let atr = wilder_atr_prefixes(&htf, atr_period)?;
    let mut out = Vec::new();
    for j in 2..periods.len() {
        let min = min_gap(atr[j], min_gap_atr, scale)?;
        if let Some((direction, lo, hi)) = three_bar_gap(&htf[j - 2], &htf[j], min) {
            let mut gap = FairValueGap {
                direction,
                frame: GapFrame::Higher,
                lo: price(lo, scale)?,
                hi: price(hi, scale)?,
                created_idx: periods[j - 1].start,
                confirmed_idx: periods[j].known_at,
                touched_idx: None,
                filled_idx: None,
                invalidated_idx: None,
            };
            track_fill(&mut gap, bars);
            out.push(gap);
        }
    }
    Ok(out)
}
