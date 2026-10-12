//! Causal ATR-normalized zigzag swing detection — the Rust port of
//! `stockbot/structure/swings.py`.
//!
//! A pivot is emitted **only after a causal reversal confirms it**: the trailing
//! active leg is never exposed, and the reversal threshold at bar `i` is derived
//! from `bars[..=i]` alone. That is what makes the output usable as a feature —
//! nothing here can see a bar the decision could not have seen.
//!
//! There is no market-specific price grid, provider or strategy dependency: the
//! detector reads high/low/close off completed bars and nothing else.

use serde::{Deserialize, Serialize};
use stock_domain::numeric::Price;

use crate::bar::{Bar, check_series, to_f64};
use crate::error::KernelError;
use crate::indicators::{AtrValue, wilder_atr, wilder_atr_prefixes};

/// Number of bars in the trailing window that normalizes pivot volume.
const VOL_STRENGTH_WINDOW: usize = 20;

/// Which extreme a confirmed pivot marks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SwingKind {
    /// Swing high (local maximum confirmed by a downward reversal).
    High,
    /// Swing low (local minimum confirmed by an upward reversal).
    Low,
}

/// One confirmed zigzag pivot and its optional pivot-volume strength.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Swing {
    /// Index of the pivot bar in the input series.
    pub idx: usize,
    /// High or low.
    pub kind: SwingKind,
    /// Pivot price in integer ticks (the bar's high for a `High`, low for a `Low`).
    pub price: Price,
    /// Pivot volume over the trailing-20 mean, when volumes were supplied and
    /// that mean exists and is positive. `None` stays `None` — never `0.0`.
    pub vol_strength: Option<f64>,
}

/// Zigzag thresholds. [`Default`] preserves the original VCP-derived contract
/// (`atr_period = 14`, `reversal_min_pct = 0.04`, `reversal_atr_mult = 2.0`,
/// `min_leg_bars = 3`).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SwingParams {
    /// Wilder ATR period used to normalize the reversal threshold.
    pub atr_period: usize,
    /// Floor on the reversal fraction, whatever the ATR says.
    pub reversal_min_pct: f64,
    /// Multiplier applied to `ATR / close`.
    pub reversal_atr_mult: f64,
    /// Minimum bars between the pivot and its confirming bar.
    pub min_leg_bars: usize,
}

impl Default for SwingParams {
    fn default() -> Self {
        SwingParams {
            atr_period: 14,
            reversal_min_pct: 0.04,
            reversal_atr_mult: 2.0,
            min_leg_bars: 3,
        }
    }
}

impl SwingParams {
    /// Refuses a non-finite threshold parameter.
    ///
    /// A NaN threshold would make every reversal comparison false and silently
    /// return "no swings" — an empty result indistinguishable from a genuinely
    /// trendless series. It is refused instead.
    fn validate(&self) -> Result<(), KernelError> {
        if !self.reversal_min_pct.is_finite() {
            return Err(KernelError::InvalidParameter {
                name: "reversal_min_pct",
                reason: format!("must be finite, got {}", self.reversal_min_pct),
            });
        }
        if !self.reversal_atr_mult.is_finite() {
            return Err(KernelError::InvalidParameter {
                name: "reversal_atr_mult",
                reason: format!("must be finite, got {}", self.reversal_atr_mult),
            });
        }
        Ok(())
    }
}

/// The timeframes the level engine (STR-32 §1-1 E1) and the intraday levels
/// (WP3b, M15 BOS/CHoCH) read pivots on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum PivotTimeframe {
    /// Three-minute bars (WP5 PB-MOM's invalidation swing, STR-32 §2).
    M3,
    /// Fifteen-minute bars (HOT names, intraday).
    M15,
    /// Hourly bars.
    H1,
    /// Daily bars.
    D1,
    /// Weekly bars.
    W1,
}

impl PivotTimeframe {
    /// Wire code.
    pub const fn code(self) -> &'static str {
        match self {
            PivotTimeframe::M3 => "M3",
            PivotTimeframe::M15 => "M15",
            PivotTimeframe::H1 => "H1",
            PivotTimeframe::D1 => "D1",
            PivotTimeframe::W1 => "W1",
        }
    }
}

/// The one pivot table per timeframe, shared by every reader of pivots on
/// these timeframes (`level_engine`, the intraday M15 structure) — preregistered
/// `[U]` priors, never tuned on outcomes (STR-32 §1-1, lead 46 2026-10-13).
///
/// `reversal_atr_mult` (k) is 2.0 everywhere, the D1 contract's own value.
/// The fixed floor `reversal_min_pct` is what differs: the D1 default 4 %
/// would swallow the ATR term on hourly and 15-minute bars (a 4 % reversal is
/// rarely seen inside a session), so no H1/M15 pivot would form. The floors
/// follow the D1 floor scaled by √(bar length / session) — ATR% grows roughly
/// with the square root of the bar's duration [U]: W1 ≈ 4 % × √5 ≈ 9 %, held
/// at 6 %; H1 ≈ 4 % / √6.5 ≈ 1.6 %, set 1.5 %; M15 ≈ 4 % / √26 ≈ 0.8 %, set
/// 0.6 %; M3 ≈ 4 % / √130 ≈ 0.35 %, set 0.3 % (02 2026-10-13, WP5 PB-MOM).
/// `min_leg_bars` stays 3 (2 on W1, where 3 weeks is a long leg).
pub const fn pivot_params(tf: PivotTimeframe) -> SwingParams {
    match tf {
        PivotTimeframe::M3 => SwingParams {
            atr_period: 14,
            reversal_min_pct: 0.003,
            reversal_atr_mult: 2.0,
            min_leg_bars: 3,
        },
        PivotTimeframe::M15 => SwingParams {
            atr_period: 14,
            reversal_min_pct: 0.006,
            reversal_atr_mult: 2.0,
            min_leg_bars: 3,
        },
        PivotTimeframe::H1 => SwingParams {
            atr_period: 14,
            reversal_min_pct: 0.015,
            reversal_atr_mult: 2.0,
            min_leg_bars: 3,
        },
        PivotTimeframe::D1 => SwingParams {
            atr_period: 14,
            reversal_min_pct: 0.04,
            reversal_atr_mult: 2.0,
            min_leg_bars: 3,
        },
        PivotTimeframe::W1 => SwingParams {
            atr_period: 14,
            reversal_min_pct: 0.06,
            reversal_atr_mult: 2.0,
            min_leg_bars: 2,
        },
    }
}

/// Direction of the leg currently being tracked; `None` until the first pivot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Direction {
    Up,
    Down,
}

/// Causal reversal fraction at `index`; the ATR sees only `bars[..=index]`.
///
/// Falls back to `params.reversal_min_pct` when the ATR is still in warmup or the
/// close is non-positive — that floor is the contract's own value, not a
/// substitute for a missing one.
pub fn reversal_threshold(
    bars: &[Bar],
    index: usize,
    params: &SwingParams,
) -> Result<f64, KernelError> {
    params.validate()?;
    let bar = bars
        .get(index)
        .ok_or_else(|| KernelError::InvalidParameter {
            name: "index",
            reason: format!("index {index} is outside a series of {} bars", bars.len()),
        })?;
    let close = to_f64(bar.close());
    let atr = wilder_atr(&bars[..=index], params.atr_period)?;
    Ok(threshold_from(close, atr, params))
}

/// The reversal fraction itself, once the causal ATR at the bar is in hand.
///
/// Shared by [`reversal_threshold`] (which computes that ATR from the prefix) and
/// [`detect_swings`] (which takes it from the one forward pass), so the two can
/// never drift apart.
fn threshold_from(close: f64, atr: Option<AtrValue>, params: &SwingParams) -> f64 {
    let Some(atr) = atr else {
        return params.reversal_min_pct;
    };
    if close <= 0.0 {
        return params.reversal_min_pct;
    }
    params
        .reversal_min_pct
        .max(params.reversal_atr_mult * (atr.stat() / close))
}

/// A confirmed pivot together with the bar whose completion confirmed it.
///
/// `swing.idx` is where the extreme printed; `confirmed_idx` is the first bar
/// on which the reversal rule accepted it (always `> swing.idx`). Nothing that
/// reads `bars[..confirmed_idx]` may know this pivot exists — that gap is the
/// pivot's confirmation delay, and a consumer that stamps a level with the
/// pivot bar instead of this one has looked ahead.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ConfirmedSwing {
    /// The pivot itself.
    pub swing: Swing,
    /// Index of the confirming bar.
    pub confirmed_idx: usize,
}

/// Confirmed HIGH/LOW pivots, oldest first; the unconfirmed active leg is omitted.
///
/// `volumes` is optional and indexed in parallel with `bars`; when absent every
/// pivot carries `vol_strength: None`.
///
/// The causal ATR behind each bar's threshold comes from one forward pass
/// ([`wilder_atr_prefixes`]) rather than a fresh [`wilder_atr`] per bar; the
/// values are bit-identical, so the pivots are the same ones the per-bar
/// [`reversal_threshold`] produces.
pub fn detect_swings(
    bars: &[Bar],
    params: &SwingParams,
    volumes: Option<&[i64]>,
) -> Result<Vec<Swing>, KernelError> {
    Ok(detect_confirmed_swings(bars, params, volumes)?
        .into_iter()
        .map(|c| c.swing)
        .collect())
}

/// [`detect_swings`] with each pivot's confirming bar.
///
/// The detector is a forward fold whose state at bar `i` depends on
/// `bars[..=i]` only, so the pivots of a prefix `bars[..=k]` are exactly the
/// pivots of the whole series with `confirmed_idx <= k` — a later bar can
/// confirm a new pivot but never move or remove an earlier one.
pub fn detect_confirmed_swings(
    bars: &[Bar],
    params: &SwingParams,
    volumes: Option<&[i64]>,
) -> Result<Vec<ConfirmedSwing>, KernelError> {
    check_series(bars)?;
    params.validate()?;
    if bars.len() < 2 {
        return Ok(Vec::new());
    }
    // Computed after the length gate so a 0/1-bar series keeps returning an empty
    // result rather than the `InvalidWindow` a zero `atr_period` would raise.
    let atr_prefixes = wilder_atr_prefixes(bars, params.atr_period)?;

    let mut swings: Vec<ConfirmedSwing> = Vec::new();
    let mut direction: Option<Direction> = None;
    let (mut extreme_high, mut extreme_high_index) = (bars[0].high(), 0usize);
    let (mut extreme_low, mut extreme_low_index) = (bars[0].low(), 0usize);

    for (index, bar) in bars.iter().enumerate().skip(1) {
        let close = to_f64(bar.close());
        let threshold = threshold_from(close, atr_prefixes[index], params);

        // `check_series` pinned one scale, so raw ticks compare directly.
        if direction != Some(Direction::Down) && bar.high().raw() >= extreme_high.raw() {
            extreme_high = bar.high();
            extreme_high_index = index;
        }
        if direction != Some(Direction::Up) && bar.low().raw() <= extreme_low.raw() {
            extreme_low = bar.low();
            extreme_low_index = index;
        }

        // Both extreme indices are earlier bars, so the subtraction never wraps.
        if direction != Some(Direction::Down)
            && close <= to_f64(extreme_high) * (1.0 - threshold)
            && index.saturating_sub(extreme_high_index) >= params.min_leg_bars
        {
            swings.push(ConfirmedSwing {
                swing: Swing {
                    idx: extreme_high_index,
                    kind: SwingKind::High,
                    price: extreme_high,
                    vol_strength: volumes
                        .and_then(|v| trailing_vol_strength(v, extreme_high_index)),
                },
                confirmed_idx: index,
            });
            direction = Some(Direction::Down);
            extreme_low = bar.low();
            extreme_low_index = index;
            continue;
        }
        if direction != Some(Direction::Up)
            && close >= to_f64(extreme_low) * (1.0 + threshold)
            && index.saturating_sub(extreme_low_index) >= params.min_leg_bars
        {
            swings.push(ConfirmedSwing {
                swing: Swing {
                    idx: extreme_low_index,
                    kind: SwingKind::Low,
                    price: extreme_low,
                    vol_strength: volumes.and_then(|v| trailing_vol_strength(v, extreme_low_index)),
                },
                confirmed_idx: index,
            });
            direction = Some(Direction::Up);
            extreme_high = bar.high();
            extreme_high_index = index;
        }
    }
    Ok(swings)
}

/// Nearest confirmed swing low below `price` and swing high above it, using the
/// default [`SwingParams`].
pub fn nearest_swing_levels(
    bars: &[Bar],
    price: Price,
) -> Result<(Option<Price>, Option<Price>), KernelError> {
    if let Some(first) = bars.first()
        && price.scale() != first.price_scale()
    {
        return Err(KernelError::MixedScale {
            left: first.price_scale(),
            right: price.scale(),
        });
    }
    let swings = detect_swings(bars, &SwingParams::default(), None)?;
    let below = swings
        .iter()
        .filter(|s| s.kind == SwingKind::Low && s.price.raw() < price.raw())
        .map(|s| s.price)
        .max_by_key(|p| p.raw());
    let above = swings
        .iter()
        .filter(|s| s.kind == SwingKind::High && s.price.raw() > price.raw())
        .map(|s| s.price)
        .min_by_key(|p| p.raw());
    Ok((below, above))
}

/// Chronological HIGH → following-LOW pullback depths, as fractions of the high.
///
/// Pairs that are not `High` then `Low`, or whose high is non-positive, are
/// skipped — they carry no depth, and inventing one would distort every
/// contraction statistic built on top.
pub fn contraction_depths(swings: &[Swing]) -> Vec<f64> {
    let mut depths: Vec<f64> = Vec::new();
    for pair in swings.windows(2) {
        let [high, low] = pair else { continue };
        if high.kind == SwingKind::High && low.kind == SwingKind::Low && high.price.raw() > 0 {
            let h = to_f64(high.price);
            depths.push((h - to_f64(low.price)) / h);
        }
    }
    depths
}

/// Pivot volume over the mean of the trailing 20 volumes, exclusive of the pivot.
///
/// `None` when the index is out of range, when there is no trailing window at all
/// (the pivot is the first bar), or when that mean is non-positive — a zero
/// baseline is not a denominator.
fn trailing_vol_strength(volumes: &[i64], index: usize) -> Option<f64> {
    let pivot = *volumes.get(index)?;
    let window = volumes.get(index.saturating_sub(VOL_STRENGTH_WINDOW)..index)?;
    if window.is_empty() {
        return None;
    }
    let mut total: i64 = 0;
    for v in window {
        total = total.checked_add(*v)?;
    }
    let mean = total as f64 / window.len() as f64;
    if mean <= 0.0 {
        return None;
    }
    Some(pivot as f64 / mean)
}
