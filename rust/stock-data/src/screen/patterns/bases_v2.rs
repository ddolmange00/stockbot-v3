//! A3 bases, rule `.6` (`plan/impl/STR-32-playbooks.md` §2 PB-BRK, WP3b; lead 46 2026-10-13
//! decisions a–c): VCP, cup with handle, flat base and the O'Neil double bottom, **from the ATR
//! zigzag's swings** (`pyf::detect_swings`, threshold `max(4 %, 2 × ATR14 / close)`, legs of at
//! least 3 bars), not from fixed windows. The legacy detectors ([`super::bases`],
//! [`super::reversals`]) stay as they are — the `.5` parity goldens read them.
//!
//! Every function reads `structure` = the daily bars **before** the judged one (the base ends
//! there; the judged bar is the breakout's) and returns the base's pivot (the line a breakout
//! crosses, `E`), its invalidation (`X`) and the bars they sit on, or the reasons it is not a base
//! (`Err(reasons)`, every failed condition, for the measurement's rejection table). The trend
//! template (`screen::trend_template`, seven criteria) is the caller's gate for VCP, cup and flat;
//! the double bottom carries its own trend rule (decision b).
//!
//! **The base's start** `H0` = the highest swing high of the last [`MAX_BASE_BARS`] structure
//! bars (ties: the earliest) that no later bar's high exceeded — the left side every base is
//! measured from. A later bar above it means the base already broke out: no base.
//!
//! | base | conditions (all) | pivot `E` | `X` |
//! |---|---|---|---|
//! | VCP | contractions = the swing pairs `H → L` from `H0` (plus a trailing `H` whose pullback the zigzag has not confirmed yet: its low = the lowest low since), 2–6 of them; depths `(H − L) / H`: at most one rise over the previous depth, and that within 15 %, the last two strictly decreasing (decision a), the last ≤ 10 % and ≤ 0.75 × the first; the last contraction's median volume ≤ 0.85 × the base's; no bar under the last low after it | the last contraction's high | the last contraction's low |
//! | cup with handle | left rim `H0`; cup low = the lowest low after it; right rim = the highest high after the cup low (not a confirmed swing — a shallow handle never confirms one), within 10 % under `H0`; cup ≥ 35 bars rim to rim, depth 12–33 %; handle = the bars after the right rim, ≥ 5 of them, depth ≤ 15 % and ≤ half the cup's, low in the cup's upper half; handle median volume ≤ 0.85 × the cup's | the right rim | the handle low |
//! | flat base | the bars from `H0`, ≥ 25 of them, within 15 % of `H0`; `H0` ≥ 1.30 × the swing low before it; the last 10 bars' median volume ≤ 0.85 × the base's | `H0` | the base low |
//! | double bottom (O'Neil base in an uptrend, decision b) | swings `H0 → L1 → M → L2`, `L2` the last swing; `H0` ≥ 1.30 × the swing low before it; depth `(H0 − min(L1, L2)) / H0` ≤ 33 %; `M` under `H0`; a shakeout `L2 < L1` allowed within 3 % and recorded; the `M → L2` leg's median volume under the `H0 → L1` leg's; close over SMA200 and SMA200 not under its value 20 sessions earlier; no bar under `L2` after it | `M` (the middle peak) | `min(L1, L2)` |
//!
//! Prices are statistics (`f64`, the scan's domain); the factory puts `E` and `X` on the tick.

use crate::screen::pyf::{Kind, Ohlcv, SwingParams, closes, detect_swings, median, sma};

/// The furthest back a base may start, in structure bars (65 weeks — Minervini's longest VCP).
pub const MAX_BASE_BARS: usize = 325;
/// VCP: contractions read.
pub const VCP_MIN_CONTRACTIONS: usize = 2;
pub const VCP_MAX_CONTRACTIONS: usize = 6;
/// VCP: a depth may rise over the previous one at most once, by at most this fraction of it.
pub const VCP_DEPTH_TOLERANCE: f64 = 0.15;
pub const VCP_MAX_FINAL_DEPTH: f64 = 0.10;
pub const VCP_FINAL_VS_FIRST: f64 = 0.75;
/// Every base: the dry-up ratio (the quiet part's median volume over the base's).
pub const DRYUP_MAX: f64 = 0.85;
/// Cup: rim to rim, depth, the right rim's distance under the left, the handle.
pub const CUP_MIN_BARS: usize = 35;
pub const CUP_MIN_DEPTH: f64 = 0.12;
pub const CUP_MAX_DEPTH: f64 = 0.33;
pub const CUP_RIM_TOLERANCE: f64 = 0.10;
pub const HANDLE_MIN_BARS: usize = 5;
pub const HANDLE_MAX_DEPTH: f64 = 0.15;
/// Flat base: length, depth, the advance into it, the quiet tail.
pub const FLAT_MIN_BARS: usize = 25;
pub const FLAT_MAX_DEPTH: f64 = 0.15;
pub const PRIOR_ADVANCE: f64 = 1.30;
pub const FLAT_QUIET_BARS: usize = 10;
/// Double bottom: depth, the shakeout's allowance, SMA200's lookback for "not falling".
pub const DOUBLE_BOTTOM_MAX_DEPTH: f64 = 0.33;
pub const SHAKEOUT_MAX: f64 = 0.03;
pub const SMA200: usize = 200;
pub const SMA200_SLOPE_BARS: usize = 20;

/// A base's breakout line and invalidation.
#[derive(Clone, Debug, PartialEq)]
pub struct Base {
    /// `E`: the line a breakout crosses.
    pub pivot: f64,
    /// The bar `E` sits on (index into `structure`).
    pub pivot_at: usize,
    /// `X`.
    pub invalidation: f64,
    /// The bar `X` sits on.
    pub invalidation_at: usize,
    /// `H0`'s bar: where the base starts.
    pub start_at: usize,
    /// VCP: the contraction depths, oldest first; cup: `[cup depth, handle depth]`; flat: `[depth]`;
    /// double bottom: `[depth]`.
    pub depths: Vec<f64>,
    /// Double bottom: the second low undercut the first (a shakeout, recorded).
    pub shakeout: bool,
    /// Cup: the cup low and its bar; double bottom: `L1` and its bar.
    pub low: Option<(f64, usize)>,
}

/// Why a structure is not the base.
pub type Reasons = Vec<&'static str>;

struct Swings {
    /// `(index, kind, price)`, oldest first.
    all: Vec<(usize, Kind, f64)>,
}

fn swings(structure: &[Ohlcv]) -> Swings {
    Swings {
        all: detect_swings(structure, &SwingParams::default())
            .into_iter()
            .map(|s| (s.idx, s.kind, s.price))
            .collect(),
    }
}

fn max_high(bars: &[Ohlcv]) -> f64 {
    bars.iter()
        .map(|b| b.high)
        .fold(f64::NEG_INFINITY, f64::max)
}

fn min_low_at(bars: &[Ohlcv], from: usize) -> Option<(f64, usize)> {
    bars.iter()
        .enumerate()
        .skip(from)
        .fold(None, |best: Option<(f64, usize)>, (i, b)| match best {
            Some((low, _)) if low <= b.low => best,
            _ => Some((b.low, i)),
        })
}

fn volume_median(bars: &[Ohlcv]) -> f64 {
    let v: Vec<f64> = bars.iter().map(|b| b.volume).collect();
    if v.is_empty() { f64::NAN } else { median(&v) }
}

fn dried_up(quiet: &[Ohlcv], base: &[Ohlcv]) -> bool {
    let (q, b) = (volume_median(quiet), volume_median(base));
    b > 0.0 && q / b <= DRYUP_MAX
}

/// `H0` (module doc): the position in `s.all` of the base's start, or why there is none.
fn base_start(structure: &[Ohlcv], s: &Swings) -> Result<usize, &'static str> {
    let from = structure.len().saturating_sub(MAX_BASE_BARS);
    let mut best: Option<usize> = None;
    for (k, &(idx, kind, price)) in s.all.iter().enumerate() {
        if kind != Kind::High || idx < from {
            continue;
        }
        if best.is_none_or(|b| price > s.all[b].2) {
            best = Some(k);
        }
    }
    let k = best.ok_or("no_swing_high_in_reach")?;
    let (idx, _, price) = s.all[k];
    if max_high(&structure[idx + 1..]) > price {
        return Err("already_above_the_base_start");
    }
    Ok(k)
}

/// The swing low just before swing `k`, if any.
fn low_before(s: &Swings, k: usize) -> Option<f64> {
    s.all[..k]
        .iter()
        .rev()
        .find(|(_, kind, _)| *kind == Kind::Low)
        .map(|(_, _, p)| *p)
}

/// VCP (module doc).
pub fn vcp(structure: &[Ohlcv]) -> Result<Base, Reasons> {
    let s = swings(structure);
    let k0 = base_start(structure, &s).map_err(|r| vec![r])?;
    let start_at = s.all[k0].0;
    // Contractions: H → L pairs from H0, then a trailing H with its unconfirmed low.
    let mut pairs: Vec<(usize, f64, usize, f64)> = Vec::new();
    let mut k = k0;
    while k < s.all.len() {
        let (h_at, kind, h) = s.all[k];
        if kind != Kind::High {
            k += 1;
            continue;
        }
        match s.all.get(k + 1) {
            Some(&(l_at, Kind::Low, l)) => {
                pairs.push((h_at, h, l_at, l));
                k += 2;
            }
            _ => {
                if let Some((l, l_at)) = min_low_at(structure, h_at + 1) {
                    pairs.push((h_at, h, l_at, l));
                }
                k += 1;
            }
        }
    }
    let mut reasons = Reasons::new();
    let depths: Vec<f64> = pairs.iter().map(|&(_, h, _, l)| (h - l) / h).collect();
    if depths.len() < VCP_MIN_CONTRACTIONS {
        reasons.push("too_few_contractions");
    }
    if depths.len() > VCP_MAX_CONTRACTIONS {
        reasons.push("too_many_contractions");
    }
    let mut rises = 0;
    for w in depths.windows(2) {
        if w[1] > w[0] {
            rises += 1;
            if w[1] > w[0] * (1.0 + VCP_DEPTH_TOLERANCE) {
                reasons.push("a_contraction_widened_past_the_tolerance");
            }
        }
    }
    if rises > 1 {
        reasons.push("contractions_not_tightening");
    }
    if depths.len() >= 2 && depths[depths.len() - 1] >= depths[depths.len() - 2] {
        reasons.push("last_two_not_strictly_tightening");
    }
    let (first, last) = (
        depths.first().copied().unwrap_or(f64::INFINITY),
        depths.last().copied().unwrap_or(f64::INFINITY),
    );
    if last > VCP_MAX_FINAL_DEPTH {
        reasons.push("final_contraction_not_tight");
    }
    if last > first * VCP_FINAL_VS_FIRST {
        reasons.push("final_not_shallower_than_first");
    }
    let Some(&(h_at, h, l_at, l)) = pairs.last() else {
        return Err(reasons);
    };
    if !dried_up(&structure[h_at..=l_at.max(h_at)], &structure[start_at..]) {
        reasons.push("no_volume_dryup");
    }
    if min_low_at(structure, l_at + 1).is_some_and(|(low, _)| low < l) {
        reasons.push("undercut_the_last_contraction_low");
    }
    if !reasons.is_empty() {
        return Err(reasons);
    }
    Ok(Base {
        pivot: h,
        pivot_at: h_at,
        invalidation: l,
        invalidation_at: l_at,
        start_at,
        depths,
        shakeout: false,
        low: None,
    })
}

/// Cup with handle (module doc). The right rim is **not** a confirmed swing: a handle shallower
/// than the zigzag's threshold (4 % or 2 ATR) never confirms one, and O'Neil's handle is often
/// that shallow — so the rim is the highest high after the cup's low (the lowest low after `H0`).
pub fn cup_with_handle(structure: &[Ohlcv]) -> Result<Base, Reasons> {
    let s = swings(structure);
    let k0 = base_start(structure, &s).map_err(|r| vec![r])?;
    let (left_at, _, left) = s.all[k0];
    let Some((cup_low, cup_low_at)) = min_low_at(structure, left_at + 1) else {
        return Err(vec!["no_cup"]);
    };
    let Some((right, right_at)) = structure.iter().enumerate().skip(cup_low_at + 1).fold(
        None,
        |best: Option<(f64, usize)>, (i, b)| match best {
            Some((high, _)) if high >= b.high => best,
            _ => Some((b.high, i)),
        },
    ) else {
        return Err(vec!["no_right_rim"]);
    };
    let mut reasons = Reasons::new();
    if right < left * (1.0 - CUP_RIM_TOLERANCE) {
        reasons.push("right_rim_too_low");
    }
    let depth = (left - cup_low) / left;
    if right_at - left_at < CUP_MIN_BARS {
        reasons.push("cup_too_short");
    }
    if !(CUP_MIN_DEPTH..=CUP_MAX_DEPTH).contains(&depth) {
        reasons.push("cup_depth_out_of_range");
    }
    let handle = &structure[right_at + 1..];
    let Some((handle_low, handle_low_at)) = min_low_at(structure, right_at + 1) else {
        reasons.push("handle_too_short");
        return Err(reasons);
    };
    let handle_depth = (right - handle_low) / right;
    if handle.len() < HANDLE_MIN_BARS {
        reasons.push("handle_too_short");
    }
    if handle_depth > HANDLE_MAX_DEPTH || handle_depth > depth * 0.5 {
        reasons.push("handle_too_deep");
    }
    if handle_low < cup_low + 0.5 * (left - cup_low) {
        reasons.push("handle_in_lower_half");
    }
    if !dried_up(handle, &structure[left_at..=right_at]) {
        reasons.push("no_volume_dryup");
    }
    if !reasons.is_empty() {
        return Err(reasons);
    }
    Ok(Base {
        pivot: right,
        pivot_at: right_at,
        invalidation: handle_low,
        invalidation_at: handle_low_at,
        start_at: left_at,
        depths: vec![depth, handle_depth],
        shakeout: false,
        low: Some((cup_low, cup_low_at)),
    })
}

/// Flat base (module doc).
pub fn flat_base(structure: &[Ohlcv]) -> Result<Base, Reasons> {
    let s = swings(structure);
    let k0 = base_start(structure, &s).map_err(|r| vec![r])?;
    let (start_at, _, top) = s.all[k0];
    let base = &structure[start_at..];
    let Some((low, low_at)) = min_low_at(structure, start_at) else {
        return Err(vec!["no_base"]);
    };
    let mut reasons = Reasons::new();
    let depth = (top - low) / top;
    if base.len() < FLAT_MIN_BARS {
        reasons.push("base_too_short");
    }
    if depth > FLAT_MAX_DEPTH {
        reasons.push("base_too_deep");
    }
    if !low_before(&s, k0).is_some_and(|prior| prior > 0.0 && top >= PRIOR_ADVANCE * prior) {
        reasons.push("no_prior_advance");
    }
    if !dried_up(&base[base.len().saturating_sub(FLAT_QUIET_BARS)..], base) {
        reasons.push("no_volume_dryup");
    }
    if !reasons.is_empty() {
        return Err(reasons);
    }
    Ok(Base {
        pivot: top,
        pivot_at: start_at,
        invalidation: low,
        invalidation_at: low_at,
        start_at,
        depths: vec![depth],
        shakeout: false,
        low: None,
    })
}

/// O'Neil double bottom (module doc). `closes` = the daily closes **through the judged bar**
/// (the SMA200 rule reads the judged close).
pub fn double_bottom(structure: &[Ohlcv], judged_closes: &[f64]) -> Result<Base, Reasons> {
    let s = swings(structure);
    let k0 = base_start(structure, &s).map_err(|r| vec![r])?;
    let rest = &s.all[k0..];
    let [
        (h0_at, _, h0),
        (l1_at, Kind::Low, l1),
        (m_at, Kind::High, m),
        (l2_at, Kind::Low, l2),
    ] = rest[..]
    else {
        return Err(vec!["not_a_w_after_the_left_high"]);
    };
    let mut reasons = Reasons::new();
    if !low_before(&s, k0).is_some_and(|prior| prior > 0.0 && h0 >= PRIOR_ADVANCE * prior) {
        reasons.push("no_prior_uptrend");
    }
    let bottom = l1.min(l2);
    if (h0 - bottom) / h0 > DOUBLE_BOTTOM_MAX_DEPTH {
        reasons.push("too_deep");
    }
    if m >= h0 {
        reasons.push("middle_peak_not_under_the_left_high");
    }
    let shakeout = l2 < l1;
    if shakeout && l2 < l1 * (1.0 - SHAKEOUT_MAX) {
        reasons.push("second_low_broke_the_first");
    }
    if volume_median(&structure[m_at..=l2_at]) >= volume_median(&structure[h0_at..=l1_at]) {
        reasons.push("second_low_not_on_lighter_volume");
    }
    let sma_now = sma(judged_closes, SMA200);
    let sma_then = judged_closes
        .len()
        .checked_sub(SMA200_SLOPE_BARS)
        .and_then(|n| sma(&judged_closes[..n], SMA200));
    match (sma_now, sma_then, judged_closes.last()) {
        (Some(now), Some(then), Some(&close)) => {
            if close <= now {
                reasons.push("close_not_over_sma200");
            }
            if now < then {
                reasons.push("sma200_falling");
            }
        }
        _ => reasons.push("sma200_unknown"),
    }
    if min_low_at(structure, l2_at + 1).is_some_and(|(low, _)| low < l2) {
        reasons.push("undercut_the_second_low");
    }
    if !reasons.is_empty() {
        return Err(reasons);
    }
    let (x, x_at) = if l2 < l1 { (l2, l2_at) } else { (l1, l1_at) };
    Ok(Base {
        pivot: m,
        pivot_at: m_at,
        invalidation: x,
        invalidation_at: x_at,
        start_at: h0_at,
        depths: vec![(h0 - bottom) / h0],
        shakeout,
        low: Some((l1, l1_at)),
    })
}

/// The closes of `bars` (for [`double_bottom`]'s caller).
pub fn judged_closes(bars: &[Ohlcv]) -> Vec<f64> {
    closes(bars)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A path through `(target, bars)` legs from `start`, ±0.3 % wicks, volume per bar from `vol`.
    fn path(start: f64, legs: &[(f64, usize)], vol: impl Fn(usize) -> f64) -> Vec<Ohlcv> {
        let mut closes = vec![start];
        for &(target, n) in legs {
            let from = *closes.last().unwrap();
            for i in 1..=n {
                closes.push(from + (target - from) * i as f64 / n as f64);
            }
        }
        closes
            .iter()
            .enumerate()
            .map(|(i, &c)| {
                let o = if i == 0 { c } else { closes[i - 1] };
                Ohlcv {
                    open: o,
                    high: o.max(c) * 1.003,
                    low: o.min(c) * 0.997,
                    close: c,
                    volume: vol(i),
                }
            })
            .collect()
    }

    /// An advance from 50 to 100, then contractions of 20 %, 12 %, 6 % under 100.
    fn vcp_path(last_volume: f64) -> Vec<Ohlcv> {
        let legs = [
            (100.0, 80),
            (80.0, 15),
            (99.0, 15),
            (87.1, 12),
            (98.0, 12),
            (92.1, 10),
            (97.0, 8),
        ];
        let n: usize = 1 + legs.iter().map(|l| l.1).sum::<usize>();
        path(
            50.0,
            &legs,
            |i| if i + 18 >= n { last_volume } else { 1_000.0 },
        )
    }

    #[test]
    fn a_vcp_tightens_dries_up_and_pivots_on_its_last_contractions_high() {
        let b = vcp(&vcp_path(400.0)).expect("a VCP");
        assert_eq!(b.depths.len(), 3, "{:?}", b.depths);
        assert!(b.depths.windows(2).all(|w| w[1] < w[0]), "{:?}", b.depths);
        assert!((b.pivot - 98.0 * 1.003).abs() < 0.5, "pivot {}", b.pivot);
        assert!(b.invalidation < b.pivot);
        // The same shape on steady volume: no dry-up.
        let e = vcp(&vcp_path(1_000.0)).expect_err("no dry-up");
        assert!(e.contains(&"no_volume_dryup"), "{e:?}");
    }

    #[test]
    fn a_widening_contraction_is_not_a_vcp() {
        let legs = [(100.0, 80), (90.0, 12), (99.0, 12), (80.0, 15), (97.0, 15)];
        let e = vcp(&path(50.0, &legs, |_| 1_000.0)).expect_err("widening");
        assert!(
            e.contains(&"a_contraction_widened_past_the_tolerance")
                || e.contains(&"last_two_not_strictly_tightening"),
            "{e:?}"
        );
    }

    #[test]
    fn a_base_that_already_broke_out_has_no_start() {
        let legs = [(100.0, 80), (85.0, 15), (105.0, 20)];
        let e = flat_base(&path(50.0, &legs, |_| 1_000.0)).expect_err("broke out");
        assert_eq!(e, vec!["already_above_the_base_start"]);
    }

    #[test]
    fn a_flat_base_sits_within_fifteen_percent_after_an_advance() {
        // 70 → 60 (the swing low before), 60 → 100, then 30 bars between 92 and 100, quiet at the end.
        let mut legs = vec![(60.0, 10), (100.0, 60)];
        for _ in 0..3 {
            legs.push((92.0, 5));
            legs.push((99.0, 5));
        }
        let n: usize = 1 + legs.iter().map(|l| l.1).sum::<usize>();
        let bars = path(70.0, &legs, |i| if i + 10 >= n { 500.0 } else { 1_000.0 });
        let b = flat_base(&bars).expect("a flat base");
        assert!((b.pivot - 100.0 * 1.003).abs() < 0.5);
        assert!(b.depths[0] <= FLAT_MAX_DEPTH);
    }

    #[test]
    fn a_double_bottom_is_a_w_in_an_uptrend_with_a_lighter_second_low() {
        // 55 → 45 (the swing low before), 220 bars rising to 100 (SMA200 rising, close over it), then
        // W: 100 → 80 → 92 → 79 (a
        // shakeout of 1.25 %) → 88, the second leg on lighter volume.
        let legs = [
            (45.0, 10),
            (100.0, 220),
            (80.0, 15),
            (92.0, 15),
            (79.0, 15),
            (88.0, 6),
        ];
        let n_first = 1 + 10 + 220 + 15;
        let bars = path(
            55.0,
            &legs,
            |i| if i > n_first + 15 { 600.0 } else { 1_000.0 },
        );
        let structure = &bars[..bars.len() - 1];
        let b = double_bottom(structure, &judged_closes(&bars)).expect("a double bottom");
        assert!(b.shakeout, "79 under 80");
        assert!((b.pivot - 92.0 * 1.003).abs() < 0.5, "pivot {}", b.pivot);
        assert!(b.invalidation < 80.0);
        // A second low far under the first is no shakeout but a break.
        let legs = [
            (45.0, 10),
            (100.0, 220),
            (80.0, 15),
            (92.0, 15),
            (70.0, 15),
            (80.0, 6),
        ];
        let bars = path(55.0, &legs, |_| 1_000.0);
        let e = double_bottom(&bars[..bars.len() - 1], &judged_closes(&bars)).expect_err("broke");
        assert!(e.contains(&"second_low_broke_the_first"), "{e:?}");
    }
}
