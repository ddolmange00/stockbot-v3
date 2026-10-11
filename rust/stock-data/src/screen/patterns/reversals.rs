//! Swing-sequence reversal patterns — double bottom (`specialists/double_bottom.py`),
//! triple bottom (`triple_bottom.py`), inverse head-and-shoulders
//! (`inverse_head_shoulders.py`), island bottom (`island_bottom.py`) and the
//! bearish context patterns double top (`double_top.py`) and head-and-shoulders
//! top (`head_shoulders_top.py`), legacy defaults and float order.

use crate::screen::pyf::{Kind, Ohlcv, Swing, SwingParams, detect_swings, finite_valid, tail};

/// What a neckline-reversal adapter reads.
#[derive(Clone, Debug, PartialEq)]
pub struct Reversal {
    /// The adapter's `detected` (a confirmed break of the neckline).
    pub detected: bool,
    pub near: bool,
    /// The level the adapter stamps as `resistance`.
    pub resistance: f64,
    /// The level the adapter stamps as `support`.
    pub support: f64,
    pub reasons: Vec<&'static str>,
}

fn last_pattern(swings: &[Swing], kinds: &[Kind]) -> Option<usize> {
    let k = kinds.len();
    if swings.len() < k {
        return None;
    }
    (0..=swings.len() - k)
        .rev()
        .find(|&i| (0..k).all(|j| swings[i + j].kind == kinds[j]))
}

/// The prior opposite swing before `idx`: its price.
fn prior_kind(swings: &[Swing], idx: usize, kind: Kind) -> Option<f64> {
    swings[..idx]
        .iter()
        .rev()
        .find(|s| s.kind == kind)
        .map(|s| s.price)
}

/// [`detect_double_bottom`]'s verdict with the W's left high — the swing high before its first
/// bottom, the start of the base (`scan-setups` rule `.4` reads the W's depth from it).
#[derive(Clone, Debug, PartialEq)]
pub struct DoubleBottom {
    pub reversal: Reversal,
    /// `None` without a swing high before the first bottom (then `no_prior_downtrend` holds).
    pub left_high: Option<f64>,
}

/// `detect_double_bottom`.
pub fn detect_double_bottom(bars: &[Ohlcv]) -> Option<Reversal> {
    detect_double_bottom_full(bars).map(|d| d.reversal)
}

/// [`detect_double_bottom`] with the W's left high ([`DoubleBottom`]); the verdict is the same.
pub fn detect_double_bottom_full(bars: &[Ohlcv]) -> Option<DoubleBottom> {
    if bars.len() < 60 || !finite_valid(bars) {
        return None;
    }
    let base = tail(bars, 130);
    let n = base.len();
    let close = base[n - 1].close;
    let latest_low = base[n - 1].low;
    let swings = detect_swings(&base[..n - 1], &SwingParams::default());
    let i = last_pattern(&swings, &[Kind::Low, Kind::High, Kind::Low])?;
    let (l1, h, l2) = (swings[i].price, swings[i + 1].price, swings[i + 2].price);
    let higher_low = l1.max(l2);
    let lows_diff = if l1 > 0.0 {
        (l2 - l1).abs() / l1
    } else {
        f64::INFINITY
    };
    let mid_rally = if higher_low > 0.0 {
        (h - higher_low) / higher_low
    } else {
        0.0
    };
    let support = l1.min(l2);
    let left_high = prior_kind(&swings, i, Kind::High);
    let prior_drop = match left_high {
        Some(ph) if ph > 0.0 => (ph - l1) / ph,
        _ => -1.0,
    };
    let neckline = h;
    let distance = if neckline > 0.0 {
        (neckline - close) / neckline
    } else {
        0.0
    };
    let invalidated = latest_low < l2;
    let mut reasons = Vec::new();
    if lows_diff > 0.04 {
        reasons.push("lows_not_level");
    }
    if mid_rally < 0.08 {
        reasons.push("mid_rally_too_shallow");
    }
    if mid_rally > 0.5 {
        reasons.push("mid_rally_too_tall");
    }
    if prior_drop < 0.08 {
        reasons.push("no_prior_downtrend");
    }
    if invalidated {
        reasons.push("invalidated_below_second_low");
    }
    let structure_ok = reasons.is_empty();
    let confirmed = structure_ok && close > neckline * (1.0 + 0.0);
    let near = !confirmed && (close >= neckline * (1.0 + 0.0) || distance <= 0.08);
    Some(DoubleBottom {
        reversal: Reversal {
            detected: confirmed,
            near,
            resistance: neckline,
            support,
            reasons,
        },
        left_high,
    })
}

/// `detect_triple_bottom` (neckline = the higher of the two reaction highs).
pub fn detect_triple_bottom(bars: &[Ohlcv]) -> Option<Reversal> {
    if bars.len() < 80 || !finite_valid(bars) {
        return None;
    }
    let base = tail(bars, 180);
    let n = base.len();
    let structure = &base[..n - 1];
    if structure.len() < 2 {
        return None;
    }
    let close = base[n - 1].close;
    let latest_low = base[n - 1].low;
    let swings = detect_swings(structure, &SwingParams::default());
    let lhlhl = [Kind::Low, Kind::High, Kind::Low, Kind::High, Kind::Low];
    let i = last_pattern(&swings, &lhlhl)?;
    let (l1, h1, l2, h2, l3) = (
        swings[i].price,
        swings[i + 1].price,
        swings[i + 2].price,
        swings[i + 3].price,
        swings[i + 4].price,
    );
    let min_low = l1.min(l2).min(l3);
    let max_low = l1.max(l2).max(l3);
    let spread = if min_low > 0.0 {
        (max_low - min_low) / min_low
    } else {
        f64::INFINITY
    };
    let support = min_low;
    let base1 = l1.max(l2);
    let base2 = l2.max(l3);
    let rally1 = if base1 > 0.0 {
        (h1 - base1) / base1
    } else {
        0.0
    };
    let rally2 = if base2 > 0.0 {
        (h2 - base2) / base2
    } else {
        0.0
    };
    let prior_drop = match prior_kind(&swings, i, Kind::High) {
        Some(ph) if ph > 0.0 => (ph - l1) / ph,
        _ => -1.0,
    };
    let neckline = h1.max(h2);
    let distance = if neckline > 0.0 {
        (neckline - close) / neckline
    } else {
        0.0
    };
    let invalidated = latest_low < support;
    let mut reasons = Vec::new();
    if spread > 0.04 {
        reasons.push("lows_not_level");
    }
    if rally1 < 0.06 || rally2 < 0.06 {
        reasons.push("mid_rally_too_shallow");
    }
    if rally1 > 0.5 || rally2 > 0.5 {
        reasons.push("mid_rally_too_tall");
    }
    if prior_drop < 0.08 {
        reasons.push("no_prior_downtrend");
    }
    if invalidated {
        reasons.push("invalidated_below_support");
    }
    let structure_ok = reasons.is_empty();
    let broke = close > neckline * (1.0 + 0.0);
    let confirmed = structure_ok && broke;
    let near = !confirmed && (broke || distance <= 0.08);
    Some(Reversal {
        detected: confirmed,
        near,
        resistance: neckline,
        support,
        reasons,
    })
}

/// `detect_inverse_head_shoulders` — support = the right shoulder, resistance =
/// the neckline projected to the latest bar.
pub fn detect_inverse_head_shoulders(bars: &[Ohlcv]) -> Option<Reversal> {
    if bars.len() < 80 || !finite_valid(bars) {
        return None;
    }
    let base = tail(bars, 160);
    let n = base.len();
    let close = base[n - 1].close;
    let latest_low = base[n - 1].low;
    let last_idx = (n - 1) as f64;
    let swings = detect_swings(&base[..n - 1], &SwingParams::default());
    let lhlhl = [Kind::Low, Kind::High, Kind::Low, Kind::High, Kind::Low];
    let i = last_pattern(&swings, &lhlhl)?;
    let (ls, r1s, head, r2s, rs) = (
        swings[i].price,
        swings[i + 1],
        swings[i + 2].price,
        swings[i + 3],
        swings[i + 4].price,
    );
    let (r1, r2) = (r1s.price, r2s.price);
    let higher_shoulder = ls.max(rs);
    let head_depth = if higher_shoulder > 0.0 {
        (higher_shoulder - head) / higher_shoulder
    } else {
        0.0
    };
    let shoulder_diff = if ls > 0.0 {
        (rs - ls).abs() / ls
    } else {
        f64::INFINITY
    };
    let (x1, x2) = (r1s.idx, r2s.idx);
    if x1 == x2 {
        return None;
    }
    let slope = (r2 - r1) / (x2 as f64 - x1 as f64);
    let intercept = r1 - slope * x1 as f64;
    let neckline_now = slope * last_idx + intercept;
    if !(slope.is_finite() && neckline_now.is_finite()) || neckline_now <= 0.0 {
        return None;
    }
    let r_mean = (r1 + r2) / 2.0;
    let slope_norm = if r_mean > 0.0 { slope / r_mean } else { 0.0 };
    let distance = (neckline_now - close) / neckline_now;
    let prior_drop = match prior_kind(&swings, i, Kind::High) {
        Some(ph) if ph > 0.0 => (ph - ls) / ph,
        _ => -1.0,
    };
    let invalidated = latest_low < rs;
    let mut reasons = Vec::new();
    if !(head < ls && head < rs) {
        reasons.push("head_not_lowest");
    }
    if head_depth < 0.03 {
        reasons.push("head_too_shallow");
    }
    if shoulder_diff > 0.06 {
        reasons.push("shoulders_asymmetric");
    }
    if slope_norm.abs() > 0.02 {
        reasons.push("neckline_too_steep");
    }
    if prior_drop < 0.08 {
        reasons.push("no_prior_downtrend");
    }
    if invalidated {
        reasons.push("invalidated_below_right_shoulder");
    }
    let structure_ok = reasons.is_empty();
    let confirmed = structure_ok && close > neckline_now * (1.0 + 0.0);
    let near = !confirmed && distance <= 0.08;
    Some(Reversal {
        detected: confirmed,
        near,
        resistance: neckline_now,
        support: rs,
        reasons,
    })
}

/// `detect_double_top` (bearish context): resistance = the higher top,
/// support = the neckline (the dip between).
pub fn detect_double_top(bars: &[Ohlcv]) -> Option<Reversal> {
    if bars.len() < 60 || !finite_valid(bars) {
        return None;
    }
    let base = tail(bars, 130);
    let n = base.len();
    let close = base[n - 1].close;
    let latest_high = base[n - 1].high;
    let structure = &base[..n - 1];
    if structure.len() < 2 {
        return None;
    }
    let swings = detect_swings(structure, &SwingParams::default());
    let i = last_pattern(&swings, &[Kind::High, Kind::Low, Kind::High])?;
    let (h1, lo, h2) = (swings[i].price, swings[i + 1].price, swings[i + 2].price);
    let lower_high = h1.min(h2);
    let highs_diff = if h1 > 0.0 {
        (h2 - h1).abs() / h1
    } else {
        f64::INFINITY
    };
    let mid_dip = if lower_high > 0.0 {
        (lower_high - lo) / lower_high
    } else {
        0.0
    };
    let resistance = h1.max(h2);
    let prior_rise = match prior_kind(&swings, i, Kind::Low) {
        Some(pl) if pl > 0.0 => (h1 - pl) / pl,
        _ => -1.0,
    };
    let neckline = lo;
    let distance = if neckline > 0.0 {
        (close - neckline) / neckline
    } else {
        0.0
    };
    let invalidated = latest_high > h2;
    let mut reasons = Vec::new();
    if highs_diff > 0.04 {
        reasons.push("highs_not_level");
    }
    if mid_dip < 0.08 {
        reasons.push("mid_dip_too_shallow");
    }
    if mid_dip > 0.5 {
        reasons.push("mid_dip_too_deep");
    }
    if prior_rise < 0.08 {
        reasons.push("no_prior_uptrend");
    }
    if invalidated {
        reasons.push("invalidated_above_second_high");
    }
    let structure_ok = reasons.is_empty();
    let confirmed = structure_ok && close < neckline * (1.0 - 0.0);
    let near = !confirmed && (close <= neckline * (1.0 - 0.0) || distance <= 0.08);
    Some(Reversal {
        detected: confirmed,
        near,
        resistance,
        support: neckline,
        reasons,
    })
}

/// `detect_head_shoulders_top` (bearish context): resistance = the head,
/// support = the neckline projected to the latest bar.
pub fn detect_head_shoulders_top(bars: &[Ohlcv]) -> Option<Reversal> {
    if bars.len() < 80 || !finite_valid(bars) {
        return None;
    }
    let base = tail(bars, 160);
    let n = base.len();
    let structure = &base[..n - 1];
    if structure.len() < 2 {
        return None;
    }
    let close = base[n - 1].close;
    let latest_high = base[n - 1].high;
    let last_idx = (n - 1) as f64;
    let swings = detect_swings(structure, &SwingParams::default());
    let hlhlh = [Kind::High, Kind::Low, Kind::High, Kind::Low, Kind::High];
    let i = last_pattern(&swings, &hlhlh)?;
    let (ls, n1s, head, n2s, rs) = (
        swings[i].price,
        swings[i + 1],
        swings[i + 2].price,
        swings[i + 3],
        swings[i + 4].price,
    );
    let (n1, n2) = (n1s.price, n2s.price);
    let lower_shoulder = ls.min(rs);
    let head_height = if lower_shoulder > 0.0 {
        (head - lower_shoulder) / lower_shoulder
    } else {
        0.0
    };
    let shoulder_diff = if ls > 0.0 {
        (rs - ls).abs() / ls
    } else {
        f64::INFINITY
    };
    let (x1, x2) = (n1s.idx, n2s.idx);
    if x1 == x2 {
        return None;
    }
    let slope = (n2 - n1) / (x2 as f64 - x1 as f64);
    let intercept = n1 - slope * x1 as f64;
    let neckline_now = slope * last_idx + intercept;
    if !(slope.is_finite() && neckline_now.is_finite()) || neckline_now <= 0.0 {
        return None;
    }
    let n_mean = (n1 + n2) / 2.0;
    let slope_norm = if n_mean > 0.0 { slope / n_mean } else { 0.0 };
    let distance = (close - neckline_now) / neckline_now;
    let prior_rise = match prior_kind(&swings, i, Kind::Low) {
        Some(pl) if pl > 0.0 => (ls - pl) / pl,
        _ => -1.0,
    };
    let invalidated = latest_high > rs;
    let mut reasons = Vec::new();
    if !(head > ls && head > rs) {
        reasons.push("head_not_highest");
    }
    if head_height < 0.03 {
        reasons.push("head_too_shallow");
    }
    if shoulder_diff > 0.06 {
        reasons.push("shoulders_asymmetric");
    }
    if slope_norm.abs() > 0.02 {
        reasons.push("neckline_too_steep");
    }
    if prior_rise < 0.08 {
        reasons.push("no_prior_uptrend");
    }
    if invalidated {
        reasons.push("invalidated_above_right_shoulder");
    }
    let structure_ok = reasons.is_empty();
    let confirmed = structure_ok && close < neckline_now * (1.0 - 0.0);
    let near = !confirmed && distance.abs() <= 0.08;
    Some(Reversal {
        detected: confirmed,
        near,
        resistance: head,
        support: neckline_now,
        reasons,
    })
}

// ── island bottom ───────────────────────────────────────────────────────────

const ISLAND_MAX_BARS: usize = 5;
const ISLAND_MAX_RANGE_PCT: f64 = 0.12;
const ISLAND_MIN_GAP_PCT: f64 = 0.02;
const ISLAND_COMPLETION_MAX_AGE: usize = 10;

fn canonical_island(base: &[Ohlcv], e: usize, gapup_low: f64) -> Option<usize> {
    if gapup_low <= base[e].high {
        return None;
    }
    let mut island_high = base[e].high;
    let mut island_low = base[e].low;
    let mut start = e as isize;
    loop {
        let nxt = start - 1;
        if e as isize - nxt + 1 > ISLAND_MAX_BARS as isize || nxt - 1 < 0 {
            break;
        }
        let nb = base[nxt as usize];
        if nb.high >= gapup_low {
            break;
        }
        let cand_high = island_high.max(nb.high);
        let cand_low = island_low.min(nb.low);
        let range = if cand_low > 0.0 {
            (cand_high - cand_low) / cand_low
        } else {
            f64::INFINITY
        };
        if range > ISLAND_MAX_RANGE_PCT {
            break;
        }
        island_high = cand_high;
        island_low = cand_low;
        start = nxt;
    }
    (start > 0).then_some(start as usize)
}

fn island_passes(base: &[Ohlcv], start: usize, e: usize, gapup_low: f64) -> bool {
    let island = &base[start..=e];
    let high = island
        .iter()
        .map(|b| b.high)
        .fold(f64::NEG_INFINITY, |a, b| if b > a { b } else { a });
    let low = island
        .iter()
        .map(|b| b.low)
        .fold(f64::INFINITY, |a, b| if b < a { b } else { a });
    let prior_low = base[start - 1].low;
    let down_gap = if prior_low > 0.0 {
        (prior_low - high) / prior_low
    } else {
        0.0
    };
    let up_gap = if high > 0.0 {
        (gapup_low - high) / high
    } else {
        0.0
    };
    let range = if low > 0.0 {
        (high - low) / low
    } else {
        f64::INFINITY
    };
    down_gap >= ISLAND_MIN_GAP_PCT && up_gap >= ISLAND_MIN_GAP_PCT && range <= ISLAND_MAX_RANGE_PCT
}

fn post_gap_min_low(base: &[Ohlcv], gapup: usize) -> f64 {
    base[gapup + 1..]
        .iter()
        .map(|b| b.low)
        .fold(f64::INFINITY, |a, b| if b < a { b } else { a })
}

fn find_island(base: &[Ohlcv]) -> Option<(usize, usize, usize)> {
    let last = base.len() - 1;
    let mut tier2 = None;
    let mut tier3 = None;
    // `range(last, last - completion_max_age - 1, -1)`, stopping below 0.
    let lowest = last as isize - ISLAND_COMPLETION_MAX_AGE as isize;
    for gapup in (lowest..=last as isize).rev() {
        if gapup < 0 {
            break;
        }
        let g = gapup as usize;
        if g == 0 {
            continue;
        }
        let e = g - 1;
        let gapup_low = base[g].low;
        let Some(start) = canonical_island(base, e, gapup_low) else {
            continue;
        };
        if island_passes(base, start, e, gapup_low) {
            let confirmed = post_gap_min_low(base, g) >= gapup_low
                && base[last].close > gapup_low * (1.0 + 0.0);
            if confirmed {
                return Some((start, e, g));
            }
            if tier2.is_none() {
                tier2 = Some((start, e, g));
            }
        } else if tier3.is_none() {
            tier3 = Some((start, e, g));
        }
    }
    tier2.or(tier3)
}

/// `detect_island_bottom` — resistance = the breakaway gap bar's low, support
/// = the island low.
pub fn detect_island_bottom(bars: &[Ohlcv]) -> Option<Reversal> {
    if bars.len() < 30 || !finite_valid(bars) {
        return None;
    }
    let base = tail(bars, 60);
    let close = base[base.len() - 1].close;
    let Some((start, e, gapup)) = find_island(base) else {
        return Some(Reversal {
            detected: false,
            near: false,
            resistance: -1.0,
            support: -1.0,
            reasons: vec!["no_island_structure"],
        });
    };
    let island = &base[start..=e];
    let island_low = island
        .iter()
        .map(|b| b.low)
        .fold(f64::INFINITY, |a, b| if b < a { b } else { a });
    let island_high = island
        .iter()
        .map(|b| b.high)
        .fold(f64::NEG_INFINITY, |a, b| if b > a { b } else { a });
    let prior_low = base[start - 1].low;
    let gap_up_low = base[gapup].low;
    let range = if island_low > 0.0 {
        (island_high - island_low) / island_low
    } else {
        f64::INFINITY
    };
    let gap_down = if prior_low > 0.0 {
        (prior_low - island_high) / prior_low
    } else {
        0.0
    };
    let gap_up = if island_high > 0.0 {
        (gap_up_low - island_high) / island_high
    } else {
        0.0
    };
    let resistance = gap_up_low;
    let distance = if resistance > 0.0 {
        (resistance - close) / resistance
    } else {
        0.0
    };
    let invalidated = post_gap_min_low(base, gapup) < gap_up_low;
    let mut reasons = Vec::new();
    if range > ISLAND_MAX_RANGE_PCT {
        reasons.push("island_not_compact");
    }
    if gap_down < ISLAND_MIN_GAP_PCT {
        reasons.push("down_gap_too_small");
    }
    if gap_up < ISLAND_MIN_GAP_PCT {
        reasons.push("up_gap_too_small");
    }
    if invalidated {
        reasons.push("breakaway_gap_filled");
    }
    let structure_ok = reasons.is_empty();
    let confirmed = structure_ok && close > resistance * (1.0 + 0.0);
    let near = !confirmed && distance <= 0.08;
    Some(Reversal {
        detected: confirmed,
        near,
        resistance,
        support: island_low,
        reasons,
    })
}
