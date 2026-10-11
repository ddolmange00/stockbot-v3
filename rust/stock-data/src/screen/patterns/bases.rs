//! Base detectors — VCP (`specialists/vcp.py`), cup-and-handle
//! (`specialists/cup_handle.py`) and rounding bottom
//! (`specialists/rounding_bottom.py`), legacy defaults, float arithmetic in the
//! legacy's order ([`crate::screen::pyf`]).

use crate::screen::pyf::{
    Kind, Ohlcv, SwingParams, closes, contraction_depths, detect_swings, finite_valid, max_of,
    median, min_of, py_sum, sma, sq, tail,
};

// ── VCP ─────────────────────────────────────────────────────────────────────

/// `VcpParams` defaults.
pub mod vcp_params {
    pub const MIN_BARS: usize = 253;
    pub const BASE_WINDOW: usize = 130;
    pub const MA_FAST: usize = 50;
    pub const MA_SLOW: usize = 200;
    pub const HIGH_LOOKBACK: usize = 252;
    pub const MIN_CONTRACTIONS: usize = 2;
    pub const MAX_CONTRACTIONS_CONSIDERED: usize = 4;
    pub const MAX_FINAL_DEPTH_PCT: f64 = 0.10;
    pub const FINAL_VS_FIRST_MAX_RATIO: f64 = 0.75;
    pub const DEPTH_REL_TOLERANCE: f64 = 0.15;
    pub const MAX_MONOTONE_VIOLATIONS: usize = 1;
    pub const DRYUP_RATIO_MAX: f64 = 0.85;
    pub const PIVOT_PROXIMITY_PCT: f64 = 0.08;
}

/// `VcpState`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VcpState {
    Forming,
    NearPivot,
    AlreadyAbovePivot,
}

impl VcpState {
    /// The legacy literal, upper-cased as the `VCP_STATE_*` tag reads it.
    pub const fn tag(self) -> &'static str {
        match self {
            VcpState::Forming => "VCP_STATE_FORMING",
            VcpState::NearPivot => "VCP_STATE_NEAR_PIVOT",
            VcpState::AlreadyAbovePivot => "VCP_STATE_ALREADY_ABOVE_PIVOT",
        }
    }
}

/// What the VCP adapter reads of `VcpResult`.
#[derive(Clone, Debug, PartialEq)]
pub struct Vcp {
    pub is_vcp: bool,
    pub near_pivot: bool,
    pub state: VcpState,
    pub pivot_price: f64,
    pub base_low: f64,
    /// The low of the last contraction — the last swing high → swing low pair the dry-up is read
    /// on (`scan-setups` rule `.4`, A3 VCP's invalidation line); `None` without such a pair.
    pub last_contraction_low: Option<f64>,
    pub reasons: Vec<&'static str>,
}

/// `detect_vcp`.
pub fn detect_vcp(bars: &[Ohlcv]) -> Option<Vcp> {
    use vcp_params as p;
    if bars.len() < p::MIN_BARS || !finite_valid(bars) {
        return None;
    }
    let cl = closes(bars);
    let ma_fast = sma(&cl, p::MA_FAST)?;
    let ma_slow = sma(&cl, p::MA_SLOW)?;
    // 52-week window excludes the latest bar (the facts it feeds are not read
    // by the verdict, but its emptiness is).
    let hi_window = &bars[bars.len().saturating_sub(p::HIGH_LOOKBACK + 1)..bars.len() - 1];
    if hi_window.is_empty() {
        return None;
    }
    let close = cl[cl.len() - 1];
    let base = tail(bars, p::BASE_WINDOW);
    let structure = &base[..base.len() - 1];
    if structure.len() < 2 {
        return None;
    }
    let base_high = max_of(structure.iter().map(|b| b.high));
    let base_low = min_of(structure.iter().map(|b| b.low));
    let swings = detect_swings(structure, &SwingParams::default());
    let depths_all = contraction_depths(&swings);
    let depths = &depths_all[depths_all
        .len()
        .saturating_sub(p::MAX_CONTRACTIONS_CONSIDERED)..];
    let pivot_price = swings
        .iter()
        .rev()
        .find(|s| s.kind == Kind::High)
        .map_or(base_high, |s| s.price);
    let pivot_distance = if pivot_price > 0.0 {
        (pivot_price - close) / pivot_price
    } else {
        0.0
    };
    let base_vols: Vec<f64> = structure.iter().map(|b| b.volume).collect();
    let volume_baseline = if base_vols.is_empty() {
        0.0
    } else {
        median(&base_vols)
    };
    let mut last_pair: Option<(usize, usize)> = None;
    let mut last_contraction_low: Option<f64> = None;
    for j in 0..swings.len().saturating_sub(1) {
        if swings[j].kind == Kind::High && swings[j + 1].kind == Kind::Low {
            last_pair = Some((swings[j].idx, swings[j + 1].idx));
            last_contraction_low = Some(swings[j + 1].price);
        }
    }
    let final_vols: Vec<f64> = match last_pair {
        Some((h, l)) => base[h..=l].iter().map(|b| b.volume).collect(),
        None => base_vols[base_vols.len().saturating_sub(3)..].to_vec(),
    };
    let final_pullback_volume = if final_vols.is_empty() {
        0.0
    } else {
        median(&final_vols)
    };
    let dryup_ratio = if volume_baseline > 0.0 {
        final_pullback_volume / volume_baseline
    } else {
        f64::INFINITY
    };
    let mut violations = 0usize;
    for k in 1..depths.len() {
        let tol = depths[k - 1] * p::DEPTH_REL_TOLERANCE;
        if depths[k] > depths[k - 1] + tol {
            violations += 1;
        }
    }
    let final_depth = depths.last().copied().unwrap_or(f64::INFINITY);
    let first_depth = depths.first().copied().unwrap_or(f64::INFINITY);

    let mut reasons = Vec::new();
    if !(close > ma_fast && ma_fast > ma_slow) {
        reasons.push("not_stage2");
    }
    if depths.len() < p::MIN_CONTRACTIONS {
        reasons.push("too_few_contractions");
    }
    if violations > p::MAX_MONOTONE_VIOLATIONS {
        reasons.push("contractions_not_tightening");
    }
    if final_depth > p::MAX_FINAL_DEPTH_PCT {
        reasons.push("final_pullback_not_tight");
    }
    if first_depth > 0.0 && final_depth > first_depth * p::FINAL_VS_FIRST_MAX_RATIO {
        reasons.push("final_not_shallower_than_first");
    }
    if dryup_ratio > p::DRYUP_RATIO_MAX {
        reasons.push("no_volume_dryup");
    }
    let state = if close >= pivot_price {
        VcpState::AlreadyAbovePivot
    } else if pivot_distance <= p::PIVOT_PROXIMITY_PCT {
        VcpState::NearPivot
    } else {
        VcpState::Forming
    };
    Some(Vcp {
        is_vcp: reasons.is_empty(),
        near_pivot: state == VcpState::NearPivot,
        state,
        pivot_price,
        base_low,
        last_contraction_low,
        reasons,
    })
}

// ── cup and handle ──────────────────────────────────────────────────────────

/// `CupHandleParams` defaults.
pub mod cup_params {
    pub const MIN_BARS: usize = 151;
    pub const BASE_WINDOW: usize = 150;
    pub const MA_FAST: usize = 50;
    pub const MA_SLOW: usize = 150;
    pub const LEFT_REGION_FRAC: f64 = 0.34;
    pub const MIN_HANDLE_BARS: usize = 3;
    pub const MIN_CUP_BARS: usize = 15;
    pub const MIN_CUP_DEPTH_PCT: f64 = 0.12;
    pub const MAX_CUP_DEPTH_PCT: f64 = 0.50;
    pub const RIM_SYMMETRY_TOL: f64 = 0.12;
    pub const MAX_HANDLE_DEPTH_PCT: f64 = 0.15;
    pub const MAX_HANDLE_VS_CUP_RATIO: f64 = 0.5;
    pub const HANDLE_MIN_LOW_FRAC: f64 = 0.5;
    pub const PIVOT_PROXIMITY_PCT: f64 = 0.08;
}

/// What the cup-and-handle adapter reads.
#[derive(Clone, Debug, PartialEq)]
pub struct CupHandle {
    pub is_cup_handle: bool,
    pub near_pivot: bool,
    pub pivot_price: f64,
    pub handle_low: f64,
    pub cup_low: f64,
    /// Left rim to right rim, in bars (`scan-setups` rule `.4` reads it against O'Neil's 7 weeks).
    pub cup_bars: usize,
    /// `(rim mean − cup low) / rim mean` (rule `.4`: O'Neil's 33 % ceiling).
    pub cup_depth: f64,
    /// Bars after the right rim (rule `.4`: O'Neil's one week).
    pub handle_bars: usize,
    pub reasons: Vec<&'static str>,
}

fn argmax_high(bars: &[Ohlcv]) -> usize {
    let (mut best, mut bi) = (f64::NEG_INFINITY, 0);
    for (i, b) in bars.iter().enumerate() {
        if b.high > best {
            best = b.high;
            bi = i;
        }
    }
    bi
}

fn argmin_low(bars: &[Ohlcv]) -> usize {
    let (mut best, mut bi) = (f64::INFINITY, 0);
    for (i, b) in bars.iter().enumerate() {
        if b.low < best {
            best = b.low;
            bi = i;
        }
    }
    bi
}

/// `detect_cup_handle`.
pub fn detect_cup_handle(bars: &[Ohlcv]) -> Option<CupHandle> {
    use cup_params as p;
    if bars.len() < p::MIN_BARS || !finite_valid(bars) {
        return None;
    }
    let base = tail(bars, p::BASE_WINDOW);
    let n = base.len();
    if n < p::MIN_HANDLE_BARS + 6 {
        return None;
    }
    let close = base[n - 1].close;
    let cl = closes(bars);
    let ma_fast = sma(&cl, p::MA_FAST)?;
    let ma_slow = sma(&cl, p::MA_SLOW)?;

    // `int(n * frac)` truncates toward zero.
    let left_end = ((n as f64 * p::LEFT_REGION_FRAC) as usize).max(1);
    let left_rim_idx = argmax_high(&base[..left_end]);
    let left_rim = base[left_rim_idx].high;
    let cup_search_end = n - p::MIN_HANDLE_BARS;
    if cup_search_end <= left_rim_idx + 1 {
        return None;
    }
    let cup_low_idx = left_rim_idx + 1 + argmin_low(&base[left_rim_idx + 1..cup_search_end]);
    let cup_low = base[cup_low_idx].low;
    let right_search = if cup_low_idx + 1 < n - 1 {
        &base[cup_low_idx + 1..n - 1]
    } else {
        &base[(cup_low_idx + 1).min(n)..]
    };
    if right_search.is_empty() {
        return None;
    }
    let right_rim_idx = cup_low_idx + 1 + argmax_high(right_search);
    let right_rim = base[right_rim_idx].high;
    let handle = &base[right_rim_idx + 1..];
    if handle.is_empty() {
        return None;
    }
    let handle_low = min_of(handle.iter().map(|b| b.low));
    let handle_bars = handle.len();

    let pivot_price = right_rim.max(max_of(handle.iter().map(|b| b.high)));
    let rim_ref = (left_rim + right_rim) / 2.0;
    let cup_depth = if rim_ref > 0.0 {
        (rim_ref - cup_low) / rim_ref
    } else {
        0.0
    };
    let rim_symmetry = if left_rim > 0.0 {
        (right_rim - left_rim).abs() / left_rim
    } else {
        f64::INFINITY
    };
    let handle_depth = if pivot_price > 0.0 {
        (pivot_price - handle_low) / pivot_price
    } else {
        f64::INFINITY
    };
    let cup_span = rim_ref - cup_low;
    let handle_low_frac = if cup_span > 0.0 {
        (handle_low - cup_low) / cup_span
    } else {
        0.0
    };
    let cup_bars = right_rim_idx - left_rim_idx;
    let pivot_distance = if pivot_price > 0.0 {
        (pivot_price - close) / pivot_price
    } else {
        0.0
    };

    let mut reasons = Vec::new();
    if !(close > ma_fast && ma_fast > ma_slow) {
        reasons.push("not_stage2");
    }
    if cup_bars < p::MIN_CUP_BARS {
        reasons.push("cup_too_short");
    }
    if handle_bars < p::MIN_HANDLE_BARS {
        reasons.push("handle_too_short");
    }
    if !(p::MIN_CUP_DEPTH_PCT..=p::MAX_CUP_DEPTH_PCT).contains(&cup_depth) {
        reasons.push("cup_depth_out_of_range");
    }
    if rim_symmetry > p::RIM_SYMMETRY_TOL {
        reasons.push("rims_not_symmetric");
    }
    if handle_depth > p::MAX_HANDLE_DEPTH_PCT {
        reasons.push("handle_too_deep");
    }
    if cup_depth > 0.0 && handle_depth > cup_depth * p::MAX_HANDLE_VS_CUP_RATIO {
        reasons.push("handle_deep_vs_cup");
    }
    if handle_low_frac < p::HANDLE_MIN_LOW_FRAC {
        reasons.push("handle_in_lower_half");
    }
    Some(CupHandle {
        is_cup_handle: reasons.is_empty(),
        near_pivot: close < pivot_price && pivot_distance <= p::PIVOT_PROXIMITY_PCT,
        pivot_price,
        handle_low,
        cup_low,
        cup_bars,
        cup_depth,
        handle_bars,
        reasons,
    })
}

// ── rounding bottom ─────────────────────────────────────────────────────────

/// `RoundingBottomParams` defaults.
pub mod rounding_params {
    pub const MIN_BARS: usize = 124;
    pub const BASE_WINDOW: usize = 120;
    pub const SMOOTH_WINDOW: usize = 5;
    pub const LEFT_FRAC: f64 = 0.33;
    pub const RIGHT_FRAC: f64 = 0.33;
    pub const MAX_LEFT_SLOPE_NORM: f64 = -0.0008;
    pub const MIN_RIGHT_SLOPE_NORM: f64 = 0.0008;
    pub const MAX_MID_ABS_SLOPE_NORM: f64 = 0.0015;
    pub const MIN_CURVATURE_NORM: f64 = 5e-06;
    pub const MAX_CURVATURE_VS_DEPTH: f64 = 0.00036;
    pub const MAX_MID_SWING_VS_DEPTH: f64 = 0.6;
    pub const MIN_DEPTH_PCT: f64 = 0.12;
    pub const MAX_DEPTH_PCT: f64 = 0.5;
    pub const MIN_RIGHT_RECOVERY_FRAC: f64 = 0.5;
    pub const RIM_PROXIMITY_PCT: f64 = 0.08;
    pub const BREAKOUT_CONFIRM_PCT: f64 = 0.0;
}

/// What the rounding-bottom adapter reads.
#[derive(Clone, Debug, PartialEq)]
pub struct RoundingBottom {
    pub is_rounding_bottom: bool,
    pub near_rim: bool,
    pub left_rim: f64,
    pub saucer_low: f64,
    pub reasons: Vec<&'static str>,
}

fn linfit_slope_seq(ys: &[f64]) -> Option<f64> {
    let n = ys.len();
    if n < 2 {
        return None;
    }
    let nf = n as f64;
    let mean_x = (nf - 1.0) / 2.0;
    let mean_y = py_sum(ys.iter().copied()) / nf;
    let sxx = py_sum((0..n).map(|i| sq(i as f64 - mean_x)));
    if sxx <= 0.0 {
        return None;
    }
    let sxy = py_sum(
        ys.iter()
            .enumerate()
            .map(|(i, y)| (i as f64 - mean_x) * (y - mean_y)),
    );
    let slope = sxy / sxx;
    slope.is_finite().then_some(slope)
}

fn quadfit_a(ys: &[f64]) -> Option<f64> {
    let n = ys.len();
    if n < 3 {
        return None;
    }
    let s0 = n as f64;
    let s1 = py_sum((0..n).map(|i| i as f64));
    let s2 = py_sum((0..n).map(|i| (i as f64).powi(2)));
    let s3 = py_sum((0..n).map(|i| (i as f64).powi(3)));
    let s4 = py_sum((0..n).map(|i| (i as f64).powi(4)));
    let t0 = py_sum(ys.iter().copied());
    let t1 = py_sum(ys.iter().enumerate().map(|(i, y)| i as f64 * y));
    // `i ** 2 * y`: the integer square, exact, times the float.
    let t2 = py_sum(ys.iter().enumerate().map(|(i, y)| ((i * i) as f64) * y));
    let det = s0 * (s2 * s4 - s3 * s3) - s1 * (s1 * s4 - s3 * s2) + s2 * (s1 * s3 - s2 * s2);
    if det == 0.0 || !det.is_finite() {
        return None;
    }
    let det_a = s0 * (s2 * t2 - t1 * s3) - s1 * (s1 * t2 - t1 * s2) + t0 * (s1 * s3 - s2 * s2);
    let a = det_a / det;
    a.is_finite().then_some(a)
}

/// `detect_rounding_bottom`.
pub fn detect_rounding_bottom(bars: &[Ohlcv]) -> Option<RoundingBottom> {
    use rounding_params as p;
    if bars.len() < p::MIN_BARS || !finite_valid(bars) {
        return None;
    }
    let base = tail(bars, p::BASE_WINDOW);
    let n = base.len();
    if n < 9 {
        return None;
    }
    let close = base[n - 1].close;
    let all = closes(bars);
    let base_start = bars.len() - n;
    let mut smoothed = Vec::with_capacity(n);
    for k in base_start..bars.len() {
        smoothed.push(sma(&all[..=k], p::SMOOTH_WINDOW)?);
    }
    let left_end = ((n as f64 * p::LEFT_FRAC) as usize).max(2);
    let right_start = (n - 2).min(n - ((n as f64 * p::RIGHT_FRAC) as usize).max(2));
    if left_end >= right_start {
        return None;
    }
    let left_seg = &smoothed[..left_end];
    let mid_seg = &smoothed[left_end..right_start];
    let right_seg = &smoothed[right_start..];
    if left_seg.len() < 2 || mid_seg.len() < 2 || right_seg.len() < 2 {
        return None;
    }
    let left_rim = max_of(base[..left_end].iter().map(|b| b.high));
    let saucer_low = min_of(base.iter().map(|b| b.low));
    let right_high = max_of(base[right_start..].iter().map(|b| b.high));
    if left_rim <= 0.0 || saucer_low <= 0.0 {
        return None;
    }
    let depth_abs = left_rim - saucer_low;
    let depth_pct = depth_abs / left_rim;
    if depth_abs <= 0.0 {
        return None;
    }
    let norm_slope = |seg: &[f64]| -> Option<f64> {
        let s = linfit_slope_seq(seg)?;
        let mean = py_sum(seg.iter().copied()) / seg.len() as f64;
        (mean > 0.0).then_some(s / mean)
    };
    let left_slope = norm_slope(left_seg)?;
    let mid_slope = norm_slope(mid_seg)?;
    let right_slope = norm_slope(right_seg)?;
    let a = quadfit_a(&smoothed)?;
    let base_mean = py_sum(smoothed.iter().copied()) / n as f64;
    if base_mean <= 0.0 {
        return None;
    }
    let curvature_norm = a / base_mean;
    let curvature_vs_depth = if depth_pct > 0.0 {
        curvature_norm / depth_pct
    } else {
        f64::INFINITY
    };
    let mid_range = max_of(mid_seg.iter().copied()) - min_of(mid_seg.iter().copied());
    let mid_swing_vs_depth = mid_range / depth_abs;
    let right_recovery_frac = (right_high - saucer_low) / depth_abs;
    let rim_distance = (left_rim - close) / left_rim;
    if ![
        depth_pct,
        curvature_norm,
        curvature_vs_depth,
        left_slope,
        mid_slope,
        right_slope,
        mid_swing_vs_depth,
        right_recovery_frac,
        rim_distance,
    ]
    .iter()
    .all(|v| v.is_finite())
    {
        return None;
    }
    let mut reasons = Vec::new();
    if left_slope > p::MAX_LEFT_SLOPE_NORM {
        reasons.push("left_not_declining");
    }
    if right_slope < p::MIN_RIGHT_SLOPE_NORM {
        reasons.push("right_not_rising");
    }
    if mid_slope.abs() > p::MAX_MID_ABS_SLOPE_NORM {
        reasons.push("middle_not_flat");
    }
    if curvature_norm < p::MIN_CURVATURE_NORM {
        reasons.push("not_convex");
    }
    if curvature_vs_depth > p::MAX_CURVATURE_VS_DEPTH {
        reasons.push("bend_too_concentrated");
    }
    if mid_swing_vs_depth > p::MAX_MID_SWING_VS_DEPTH {
        reasons.push("v_shaped_middle");
    }
    if !(p::MIN_DEPTH_PCT..=p::MAX_DEPTH_PCT).contains(&depth_pct) {
        reasons.push("depth_out_of_range");
    }
    if right_recovery_frac < p::MIN_RIGHT_RECOVERY_FRAC {
        reasons.push("right_not_recovered");
    }
    let broken_out = close > left_rim * (1.0 + p::BREAKOUT_CONFIRM_PCT);
    let near_rim = !broken_out && rim_distance <= p::RIM_PROXIMITY_PCT;
    Some(RoundingBottom {
        is_rounding_bottom: reasons.is_empty(),
        near_rim,
        left_rim,
        saucer_low,
        reasons,
    })
}
