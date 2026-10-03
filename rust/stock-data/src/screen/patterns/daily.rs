//! Single-bar and short-window daily detectors — oversold reversal
//! (`specialists/oversold.py`), gap-down reclaim (`gapdown.py`), money surge
//! (`volume_surge.py`), volume dry-up and the QS pullback (`volume_dryup.py`),
//! BB and TTM squeezes (`squeeze.py`), 52-week-high pullback (`pullback.py`),
//! surge-day pullback tiers (`momentum_pullback.py`), Wyckoff spring
//! (`wyckoff_spring.py`), reversal candle (`reversal_confirmation.py`),
//! Connors RSI (`connors_rsi.py`), CRR (`crr.py`) and anchored VWAP
//! (`anchored_vwap.py`) — legacy defaults and float order.
//!
//! # Money floors
//!
//! Two of them gate on a KRW amount (`close × volume ≥ 100억`: the money surge
//! and the surge day of the pullback tiers). The legacy runs them on KR only;
//! a market whose money floor is not stated (`money_floor = None`) gets every
//! outcome the unknown floor allows ([`Outcome::Possible`]) — never a guessed
//! conversion.

use crate::screen::pyf::{
    Kind, Ohlcv, SwingParams, avg_volume, closes, detect_swings, finite_valid, max_of, min_of,
    py_sum, sma, sq, wilder_atr, wilder_rsi,
};

/// A detector outcome under a possibly unknown input: decided, or the set of
/// outcomes the unknown leaves possible (at least two, in a stable order).
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome<T> {
    Decided(T),
    Possible(Vec<T>),
}

/// The legacy KRW money floor both money gates use (`100억`).
pub const KRW_MONEY_FLOOR: f64 = 10_000_000_000.0;

// ── oversold reversal ───────────────────────────────────────────────────────

/// What the oversold adapter reads.
#[derive(Clone, Debug, PartialEq)]
pub struct Oversold {
    pub is_setup: bool,
    pub via_classic: bool,
    pub via_connors: bool,
    pub recent_low: f64,
}

/// `detect_oversold_reversal`.
pub fn detect_oversold_reversal(bars: &[Ohlcv]) -> Option<Oversold> {
    if bars.len() < 210 || !finite_valid(bars) {
        return None;
    }
    let cl = closes(bars);
    let ma_long = sma(&cl, 200);
    let rsi = wilder_rsi(&cl, 14);
    let rsi_fast = wilder_rsi(&cl, 2);
    let vol_baseline = avg_volume(&bars[..bars.len() - 5], 20);
    let (ma_long, rsi, rsi_fast, vol_baseline) = (ma_long?, rsi?, rsi_fast?, vol_baseline?);
    let n = bars.len();
    let (latest, prior) = (bars[n - 1], bars[n - 2]);
    let close = latest.close;
    let reversal_candle = close > latest.open && close > prior.close;
    // `bars[-(60 + 5):-5]`.
    let support = &bars[n.saturating_sub(65)..n - 5];
    let recent_low = if support.is_empty() {
        0.0
    } else {
        min_of(support.iter().map(|b| b.low))
    };
    let in_uptrend = close > ma_long;
    let cap_window = &bars[n - 5..];
    let vrat = max_of(cap_window.iter().map(|b| b.volume)) / vol_baseline;
    let via_classic = !(rsi > 35.0) && reversal_candle && in_uptrend && !(vrat < 1.5);
    let via_connors = rsi_fast < 10.0 && in_uptrend;
    Some(Oversold {
        is_setup: via_classic || via_connors,
        via_classic,
        via_connors,
        recent_low,
    })
}

// ── gap-down reclaim ────────────────────────────────────────────────────────

/// `detect_gapdown_reclaim`: `Some(true)` when the setup holds.
pub fn detect_gapdown_reclaim(bars: &[Ohlcv]) -> Option<bool> {
    if bars.len() < 210 || !finite_valid(bars) {
        return None;
    }
    let cl = closes(bars);
    let ma_long = sma(&cl, 200)?;
    let n = bars.len();
    let vol_baseline = avg_volume(&bars[..n - 1], 20)?;
    let (today, prior) = (bars[n - 1], bars[n - 2]);
    let gap = if prior.close > 0.0 {
        (today.open - prior.close) / prior.close
    } else {
        0.0
    };
    let green = today.close > today.open;
    let range = today.high - today.low;
    let recovery = if range > 0.0 {
        (today.close - today.low) / range
    } else {
        0.0
    };
    let vrat = today.volume / vol_baseline;
    let in_uptrend = today.close > ma_long;
    Some(!(gap > -0.03) && green && !(recovery < 0.6) && !(vrat < 2.0) && in_uptrend)
}

// ── money surge ─────────────────────────────────────────────────────────────

/// What the money-surge adapter reads.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MoneySurge {
    pub is_money_surge: bool,
    pub surge_low: f64,
}

/// `detect_volume_money_surge` under `money_floor` (module doc).
pub fn detect_volume_money_surge(
    bars: &[Ohlcv],
    money_floor: Option<f64>,
) -> Option<Outcome<MoneySurge>> {
    if bars.len() < 21 || !finite_valid(bars) {
        return None;
    }
    let n = bars.len();
    let vol_baseline = avg_volume(&bars[..n - 1], 20)?;
    let today = bars[n - 1];
    let green = today.close > today.open;
    let money = today.close * today.volume;
    let vol_mult = today.volume / vol_baseline;
    let rest = green && !(vol_mult < 5.0);
    let at = |is| MoneySurge {
        is_money_surge: is,
        surge_low: today.low,
    };
    Some(match money_floor {
        Some(floor) => Outcome::Decided(at(rest && !(money < floor))),
        None if !rest => Outcome::Decided(at(false)),
        None => Outcome::Possible(vec![at(false), at(true)]),
    })
}

// ── volume dry-up · QS pullback ─────────────────────────────────────────────

/// `detect_volume_dryup`: `(is_dryup_pullback, ma20)`.
pub fn detect_volume_dryup(bars: &[Ohlcv]) -> Option<(bool, f64)> {
    if bars.len() < 22 || !finite_valid(bars) {
        return None;
    }
    let cl = closes(bars);
    let n = cl.len();
    let close = cl[n - 1];
    if n < 5 + 1 {
        return None;
    }
    let c_ago = cl[n - 6];
    if c_ago <= 0.0 {
        return None;
    }
    let chg_5d = (close / c_ago - 1.0) * 100.0;
    let vols: Vec<f64> = bars.iter().map(|b| b.volume).collect();
    let window = &vols[n - 20..];
    let avg_vol = py_sum(window.iter().copied()) / window.len() as f64;
    if avg_vol <= 0.0 {
        return None;
    }
    let vrat = vols[n - 1] / avg_vol;
    let high_5d = max_of(bars[n - 5..].iter().map(|b| b.high));
    if high_5d <= 0.0 {
        return None;
    }
    let pullback = (high_5d - close) / high_5d * 100.0;
    let rsi = wilder_rsi(&cl, 14);
    let ma20 = sma(&cl, 20);
    let (rsi, ma20) = (rsi?, ma20?);
    let ok = chg_5d > 10.0
        && vrat < 0.7
        && (3.0..=8.0).contains(&pullback)
        && (50.0..=65.0).contains(&rsi)
        && close > ma20;
    Some((ok, ma20))
}

/// `detect_qs_pullback`: `(is_qs_pullback, upleg_low)`.
pub fn detect_qs_pullback(bars: &[Ohlcv]) -> Option<(bool, f64)> {
    if bars.len() < 210 || !finite_valid(bars) {
        return None;
    }
    let cl = closes(bars);
    let n = cl.len();
    let close = cl[n - 1];
    let ma_long = sma(&cl, 200);
    let ma_short = sma(&cl, 20);
    let rsi = wilder_rsi(&cl, 5);
    let avg50 = avg_volume(bars, 50);
    let (ma_long, ma_short, rsi, avg50) = (ma_long?, ma_short?, rsi?, avg50?);
    if avg50 <= 0.0 {
        return None;
    }
    let swings = detect_swings(bars, &SwingParams::default());
    let (mut upleg_low, mut upleg_high, mut upleg_high_idx) = (0.0_f64, 0.0_f64, None);
    for j in (1..swings.len()).rev() {
        if swings[j].kind == Kind::High && swings[j - 1].kind == Kind::Low {
            upleg_high = swings[j].price;
            upleg_low = swings[j - 1].price;
            upleg_high_idx = Some(swings[j].idx);
            break;
        }
    }
    let leg = upleg_high - upleg_low;
    let retrace = if leg > 0.0 {
        (upleg_high - close) / leg
    } else {
        -1.0
    };
    let pullback_vols: Vec<f64> = match upleg_high_idx {
        Some(h) => bars[h + 1..].iter().map(|b| b.volume).collect(),
        None => Vec::new(),
    };
    let vol_ratio = if pullback_vols.is_empty() {
        -1.0
    } else {
        py_sum(pullback_vols.iter().copied()) / pullback_vols.len() as f64 / avg50
    };
    let mut ok = close > ma_long && close < ma_short && rsi < 45.0;
    // `no_upleg`, else `retrace_out_of_band`.
    if upleg_high_idx.is_none() || leg <= 0.0 || !(0.0 < retrace && retrace <= 0.67) {
        ok = false;
    }
    if vol_ratio < 0.0 || !(vol_ratio < 0.6) {
        ok = false;
    }
    Some((ok, upleg_low))
}

// ── squeezes ────────────────────────────────────────────────────────────────

fn percentile(values: &[f64], q: f64) -> f64 {
    let mut s = values.to_vec();
    s.sort_by(f64::total_cmp);
    if s.len() == 1 {
        return s[0];
    }
    let rank = (s.len() - 1) as f64 * (q / 100.0);
    let lo = rank.floor() as usize;
    let hi = (lo + 1).min(s.len() - 1);
    let frac = rank - lo as f64;
    s[lo] + frac * (s[hi] - s[lo])
}

fn bb_bands_at(cl: &[f64], end: usize, window: usize, k: f64) -> Option<(f64, f64, f64)> {
    if end + 1 < window || end >= cl.len() {
        return None;
    }
    let win = &cl[end + 1 - window..=end];
    let mid = py_sum(win.iter().copied()) / window as f64;
    if mid <= 0.0 {
        return None;
    }
    let var = py_sum(win.iter().map(|c| sq(c - mid))) / window as f64;
    let std = var.sqrt();
    Some((mid, mid + k * std, mid - k * std))
}

/// `detect_bb_squeeze`: `(is_setup, bb_upper_yest)`.
pub fn detect_bb_squeeze(bars: &[Ohlcv]) -> Option<(bool, f64)> {
    if bars.len() < 70 || !finite_valid(bars) {
        return None;
    }
    let cl = closes(bars);
    let mut widths = Vec::new();
    let mut uppers = Vec::new();
    for i in 19..bars.len() {
        let (mid, upper, lower) = bb_bands_at(&cl, i, 20, 2.0)?;
        widths.push((upper - lower) / mid);
        uppers.push(upper);
    }
    if widths.len() < 2 {
        return None;
    }
    let recent = &widths[widths.len().saturating_sub(63)..];
    if recent.len() < 30 {
        return None;
    }
    let baseline = &recent[..recent.len() - 1];
    if baseline.is_empty() {
        return None;
    }
    let pct10 = percentile(baseline, 10.0);
    let width_yest = widths[widths.len() - 2];
    let upper_yest = uppers[uppers.len() - 2];
    let n = bars.len();
    let vol_baseline = avg_volume(&bars[..n - 1], 20)?;
    let vrat = bars[n - 1].volume / vol_baseline;
    let ok = width_yest <= pct10 && cl[n - 1] > upper_yest && !(vrat <= 2.0);
    Some((ok, upper_yest))
}

/// `detect_ttm_squeeze`: `(is_fire, bb_mid)`.
pub fn detect_ttm_squeeze(bars: &[Ohlcv]) -> Option<(bool, f64)> {
    if bars.len() < 30 || !finite_valid(bars) {
        return None;
    }
    let cl = closes(bars);
    let last = cl.len() - 1;
    let today = bb_bands_at(&cl, last, 20, 2.0);
    let yest = bb_bands_at(&cl, last - 1, 20, 2.0);
    let (Some((mid_t, bb_up_t, _)), Some((mid_y, bb_up_y, bb_lo_y))) = (today, yest) else {
        return None;
    };
    let n = bars.len();
    let atr_t = wilder_atr(bars, 14);
    let atr_y = wilder_atr(&bars[..n - 1], 14);
    let (Some(atr_t), Some(atr_y)) = (atr_t, atr_y) else {
        return None;
    };
    if atr_t <= 0.0 || atr_y <= 0.0 {
        return None;
    }
    let kc_up_t = mid_t + 1.5 * atr_t;
    let (kc_up_y, kc_lo_y) = (mid_y + 1.5 * atr_y, mid_y - 1.5 * atr_y);
    let squeeze_on_yest = bb_up_y < kc_up_y && bb_lo_y > kc_lo_y;
    let fired_up = bb_up_t > kc_up_t;
    let close = cl[n - 1];
    let momentum = close - mid_t;
    let momentum_pct = momentum / mid_t * 100.0;
    let vol_baseline = avg_volume(&bars[..n - 1], 20)?;
    let vrat = bars[n - 1].volume / vol_baseline;
    let ok =
        squeeze_on_yest && fired_up && !(momentum <= 0.0 || momentum_pct < 0.5) && !(vrat < 2.0);
    Some((ok, mid_t))
}

// ── 52-week-high pullback ───────────────────────────────────────────────────

/// What the 52-week pullback adapter reads.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pullback52w {
    pub is_pullback_buy: bool,
    pub high_52w: f64,
    pub ma_fast: f64,
    /// `close / high_52w` (the playbook's `pullback_ratio` raw factor).
    pub ratio: f64,
}

/// `detect_52w_high_pullback`.
pub fn detect_52w_high_pullback(bars: &[Ohlcv]) -> Option<Pullback52w> {
    if bars.len() < 253 || !finite_valid(bars) {
        return None;
    }
    let cl = closes(bars);
    let n = cl.len();
    let high_52w = max_of(bars[n - 252..].iter().map(|b| b.high));
    let rsi = wilder_rsi(&cl, 14);
    let ma_fast = sma(&cl, 50);
    let ma_slow = sma(&cl, 200);
    let (rsi, ma_fast, ma_slow) = (rsi?, ma_fast?, ma_slow?);
    if high_52w <= 0.0 {
        return None;
    }
    let close = cl[n - 1];
    let ratio = close / high_52w;
    let in_stage2 = close > ma_fast && close > ma_slow && ma_fast > ma_slow;
    // `if ratio < lo or ratio > hi` (a NaN passes, as in the legacy).
    #[allow(clippy::manual_range_contains)]
    let ok = !(ratio < 0.88 || ratio > 0.97) && !(rsi < 50.0 || rsi > 60.0) && in_stage2;
    Some(Pullback52w {
        is_pullback_buy: ok,
        high_52w,
        ma_fast,
        ratio,
    })
}

// ── surge-day pullback tiers ────────────────────────────────────────────────

/// `MPL_T1/T2/T3_DETECTED`.
pub const MPL_TIER_TAGS: [&str; 3] = ["MPL_T1_DETECTED", "MPL_T2_DETECTED", "MPL_T3_DETECTED"];
/// `MPL_SURGE_DAY`.
pub const MPL_SURGE_DAY: &str = "MPL_SURGE_DAY";

/// What the pullback-tier adapter reads.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MomentumPullback {
    /// 0 = no tier.
    pub tier: u8,
    pub is_pullback: bool,
    /// The surge day, when one was found.
    pub surge_idx: Option<usize>,
    pub surge_low: f64,
    pub sma_fast: Option<f64>,
    pub sma_slow: Option<f64>,
}

fn mpl_at(bars: &[Ohlcv], anchor: Option<usize>) -> MomentumPullback {
    let n = bars.len();
    let close = bars[n - 1].close;
    let cl = closes(bars);
    let sma_fast = sma(&cl, 5);
    let sma_slow = sma(&cl, 20);
    let Some(anchor) = anchor else {
        return MomentumPullback {
            tier: 0,
            is_pullback: false,
            surge_idx: None,
            surge_low: 0.0,
            sma_fast,
            sma_slow,
        };
    };
    let seg = &bars[anchor..];
    // `max(range(len(seg)), key=high)`: the first index of the maximum.
    let mut peak_rel = 0usize;
    for j in 1..seg.len() {
        if seg[j].high > seg[peak_rel].high {
            peak_rel = j;
        }
    }
    let surge_high = seg[peak_rel].high;
    let surge_low = bars[anchor].low;
    let drawdown = if surge_high > 0.0 {
        (surge_high - close) / surge_high
    } else {
        0.0
    };
    let raw_tier: u8 = if (0.08..0.15).contains(&drawdown) {
        1
    } else if (0.15..0.30).contains(&drawdown) {
        2
    } else if (0.33..=0.55).contains(&drawdown) {
        3
    } else {
        0
    };
    let first_cap = raw_tier == 1
        && !detect_swings(seg, &SwingParams::default())
            .iter()
            .any(|s| s.kind == Kind::High && s.idx > peak_rel);
    let is_pullback = match raw_tier {
        0 => false,
        1 => first_cap,
        _ => true,
    };
    MomentumPullback {
        tier: raw_tier,
        is_pullback,
        surge_idx: Some(anchor),
        surge_low,
        sma_fast,
        sma_slow,
    }
}

/// `detect_momentum_pullback` under `money_floor` (module doc): the surge day
/// is the newest of the last 20 bars that rose ≥ 15 % on ≥ 5× its baseline
/// volume with `close × volume ≥ money_floor`.
pub fn detect_momentum_pullback(
    bars: &[Ohlcv],
    money_floor: Option<f64>,
) -> Option<Outcome<MomentumPullback>> {
    if bars.len() < 20 + 20 || !finite_valid(bars) {
        return None;
    }
    let n = bars.len();
    let oldest = 1usize.max(n.saturating_sub(20));
    // Newest first: each bar either passes, fails, or (unknown floor) may pass.
    let mut maybe: Vec<usize> = Vec::new();
    let mut decided: Option<usize> = None;
    for i in (oldest..n).rev() {
        let (prior, b) = (bars[i - 1], bars[i]);
        if (b.close - prior.close) / prior.close < 0.15 {
            continue;
        }
        let money_pass = money_floor.map(|floor| !(b.close * b.volume < floor));
        if money_pass == Some(false) {
            continue;
        }
        match avg_volume(&bars[..i], 20) {
            Some(base) if base > 0.0 && !(b.volume / base < 5.0) => {}
            _ => continue,
        }
        if money_pass == Some(true) {
            decided = Some(i);
            break;
        }
        maybe.push(i);
    }
    if maybe.is_empty() {
        return Some(Outcome::Decided(mpl_at(bars, decided)));
    }
    // Unknown floor: the surge day is the newest candidate that clears it, or
    // none clears it.
    let mut worlds: Vec<MomentumPullback> = maybe.iter().map(|&i| mpl_at(bars, Some(i))).collect();
    worlds.push(mpl_at(bars, decided));
    Some(Outcome::Possible(worlds))
}

// ── Wyckoff spring ──────────────────────────────────────────────────────────

/// What the spring adapter reads.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spring {
    pub detected: bool,
    pub tested: bool,
    pub support: f64,
}

/// `detect_wyckoff_spring`.
pub fn detect_wyckoff_spring(bars: &[Ohlcv]) -> Option<Spring> {
    const LOOKBACK: usize = 20;
    const SPRING_WINDOW: usize = 5;
    const RECLAIM_WITHIN: usize = 2;
    if bars.len() < 30 || !finite_valid(bars) {
        return None;
    }
    let n = bars.len();
    let last_close = bars[n - 1].close;
    let earliest = LOOKBACK.max(n - SPRING_WINDOW - RECLAIM_WITHIN);
    for i in (earliest..n).rev() {
        let support = min_of(bars[i - LOOKBACK..i].iter().map(|b| b.low));
        if !(support.is_finite() && support > 0.0) {
            continue;
        }
        let bar = bars[i];
        if bar.low >= support {
            continue;
        }
        match avg_volume(&bars[..i], 20) {
            Some(base) if base > 0.0 && !(bar.volume < 1.5 * base) => {}
            _ => continue,
        }
        let mut reclaim: Option<usize> = None;
        for r in i..=(i + RECLAIM_WITHIN).min(n - 1) {
            if bars[r].close > support {
                reclaim = Some(r);
                break;
            }
            if bars[r].low < bar.low && r > i {
                break;
            }
        }
        // `reclaim_idx < n - spring_window` with -1 for none.
        let Some(reclaim) = reclaim else { continue };
        if reclaim < n - SPRING_WINDOW {
            continue;
        }
        let spring_low = min_of(bars[i..=reclaim].iter().map(|b| b.low));
        if last_close <= spring_low {
            continue;
        }
        let mut tested = false;
        for t in reclaim + 1..n {
            let tb = bars[t];
            let tv = avg_volume(&bars[..t], 20);
            if tb.low <= support
                && tb.low > spring_low
                && tv.is_some_and(|v| v > 0.0 && tb.volume <= 0.7 * v)
            {
                tested = true;
                break;
            }
        }
        return Some(Spring {
            detected: true,
            tested,
            support,
        });
    }
    Some(Spring {
        detected: false,
        tested: false,
        support: 0.0,
    })
}

// ── reversal candle · Connors RSI · CRR ─────────────────────────────────────

/// `compute_reversal_signal(bars, avg_vol_window, capitulation_vrat_min)`:
/// `(is_reversal_candle, has_capitulation)`.
pub fn reversal_signal(bars: &[Ohlcv], vrat_min: f64) -> Option<(bool, bool)> {
    const CAP: usize = 5;
    const AVG: usize = 20;
    let min_bars = AVG + CAP + 1;
    if bars.len() < min_bars {
        return None;
    }
    let window = &bars[bars.len() - min_bars..];
    if !finite_valid(window) {
        return None;
    }
    let (latest, prior) = (window[window.len() - 1], window[window.len() - 2]);
    let is_reversal = latest.close > latest.open && latest.close > prior.close;
    let base = avg_volume(&window[..window.len() - CAP], AVG)?;
    if base <= 0.0 {
        return None;
    }
    let vrat = max_of(window[window.len() - CAP..].iter().map(|b| b.volume)) / base;
    Some((is_reversal, vrat >= vrat_min))
}

/// `compute_connors_rsi`: `(connors_rsi, rsi2)`.
pub fn connors_rsi(bars: &[Ohlcv]) -> Option<(f64, f64)> {
    const LOOKBACK: usize = 100;
    if bars.len() < LOOKBACK + 1 || !finite_valid(bars) {
        return None;
    }
    let cl = closes(bars);
    let rsi = wilder_rsi(&cl, 2);
    let mut streak = vec![0.0_f64];
    for i in 1..cl.len() {
        let d = cl[i] - cl[i - 1];
        let prev = streak[i - 1];
        streak.push(if d == 0.0 {
            0.0
        } else if d > 0.0 {
            if prev > 0.0 { prev + 1.0 } else { 1.0 }
        } else if prev < 0.0 {
            prev - 1.0
        } else {
            -1.0
        });
    }
    let streak_rsi = wilder_rsi(&streak, 2);
    let returns: Vec<f64> = (1..cl.len())
        .map(|i| {
            if cl[i - 1] > 0.0 {
                (cl[i] - cl[i - 1]) / cl[i - 1]
            } else {
                0.0
            }
        })
        .collect();
    let pr = if returns.len() < LOOKBACK {
        None
    } else {
        let window = &returns[returns.len() - LOOKBACK..];
        let x = window[LOOKBACK - 1];
        if x.is_finite() {
            let below = window.iter().filter(|v| **v < x).count();
            let equal = window.iter().filter(|v| **v == x).count();
            let avg_rank = below as f64 + (equal as f64 + 1.0) / 2.0;
            Some(avg_rank / LOOKBACK as f64 * 100.0)
        } else {
            None
        }
    };
    let (rsi, streak_rsi, pr) = (rsi?, streak_rsi?, pr?);
    if ![rsi, streak_rsi, pr].iter().all(|v| v.is_finite()) {
        return None;
    }
    let crsi = (rsi + streak_rsi + pr) / 3.0;
    crsi.is_finite().then_some((crsi, rsi))
}

/// What the CRR adapter reads.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Crr {
    pub is_crr: bool,
    pub reclaim_ref: f64,
}

/// `detect_crr`. `trend_down` is `compute_trend_state(bars) is DOWNTREND`
/// (`None` = no reading), which the caller takes from
/// [`crate::screen::trend_state`].
pub fn detect_crr(bars: &[Ohlcv], trend_down: Option<bool>) -> Option<Crr> {
    let min_bars = 200 + 20 + 1;
    if bars.len() < min_bars || !finite_valid(bars) {
        return None;
    }
    let is_downtrend = trend_down?;
    let n = bars.len();
    let (latest, prior) = (bars[n - 1], bars[n - 2]);
    // `_reclaim`.
    let ref_window = &bars[n - 21..n - 1];
    let ref_lows: Vec<f64> = detect_swings(ref_window, &SwingParams::default())
        .iter()
        .filter(|s| s.kind == Kind::Low)
        .map(|s| s.price)
        .collect();
    let reclaim_ref = if ref_lows.is_empty() {
        0.0
    } else {
        min_of(ref_lows.iter().copied())
    };
    let rvol = match avg_volume(&bars[..n - 1], 20) {
        Some(base) if base > 0.0 => latest.volume / base,
        _ => 0.0,
    };
    let reclaim_confirmed =
        reclaim_ref > 0.0 && prior.close < reclaim_ref && latest.close > reclaim_ref && rvol >= 1.5;
    // `_climax_then_dryup`.
    let pre = &bars[..n - 1];
    let climax_then_dryup = match reversal_signal(pre, 2.5) {
        Some((_, true)) => match avg_volume(&pre[..pre.len() - 3], 20) {
            Some(base) if base > 0.0 => {
                max_of(pre[pre.len() - 3..].iter().map(|b| b.volume)) / base < 1.0
            }
            _ => false,
        },
        _ => false,
    };
    // `_rsi2_upcross`.
    let rsi2_upcross = match (connors_rsi(bars), connors_rsi(&bars[..n - 1])) {
        (Some((_, latest_rsi)), Some((_, prior_rsi))) => prior_rsi < 10.0 && latest_rsi > prior_rsi,
        _ => false,
    };
    // `_higher_low`.
    let all_lows: Vec<f64> = detect_swings(bars, &SwingParams::default())
        .iter()
        .filter(|s| s.kind == Kind::Low)
        .map(|s| s.price)
        .collect();
    let higher_low =
        all_lows.len() >= 2 && all_lows[all_lows.len() - 1] > all_lows[all_lows.len() - 2];
    let soft = u8::from(climax_then_dryup) + u8::from(rsi2_upcross) + u8::from(higher_low);
    Some(Crr {
        is_crr: is_downtrend && reclaim_confirmed && soft >= 2,
        reclaim_ref,
    })
}

// ── anchored VWAP ───────────────────────────────────────────────────────────

/// `AnchoredVwapSignal`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VwapSignal {
    NearHighAnchorSupport,
    NearLowAnchorReversal,
    AboveBoth,
    BelowBoth,
    Neutral,
}

/// What the anchored-VWAP adapter reads.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AnchoredVwap {
    pub signal: VwapSignal,
    pub high_vwap: Option<f64>,
    pub low_vwap: Option<f64>,
    pub reclaimed: bool,
}

fn anchored_vwap_from(bars: &[Ohlcv], anchor: usize) -> Option<f64> {
    let (mut tpv, mut v) = (0.0_f64, 0.0_f64);
    for b in &bars[anchor..] {
        let tp = (b.high + b.low + b.close) / 3.0;
        if b.volume <= 0.0 {
            continue;
        }
        tpv += tp * b.volume;
        v += b.volume;
    }
    if v <= 0.0 {
        return None;
    }
    let vwap = tpv / v;
    (vwap.is_finite() && vwap > 0.0).then_some(vwap)
}

fn extreme_anchor(bars: &[Ohlcv], lookback: usize, high: bool) -> Option<usize> {
    let n = bars.len();
    if n < 2 {
        return None;
    }
    let start = n.saturating_sub(lookback);
    let window = &bars[start..];
    let ext = if high {
        max_of(window.iter().map(|b| b.high))
    } else {
        min_of(window.iter().map(|b| b.low))
    };
    let idx = (0..window.len())
        .rev()
        .find(|&j| {
            if high {
                window[j].high == ext
            } else {
                window[j].low == ext
            }
        })
        .map(|j| start + j)?;
    (idx < n - 1).then_some(idx)
}

fn reclaimed_since(bars: &[Ohlcv], anchor: usize, vwap_now: f64) -> bool {
    let n = bars.len();
    if anchor >= n - 1 {
        return false;
    }
    let (mut tpv, mut v) = (0.0_f64, 0.0_f64);
    let mut dipped = false;
    for i in anchor..n - 1 {
        let b = bars[i];
        if b.volume > 0.0 {
            tpv += (b.high + b.low + b.close) / 3.0 * b.volume;
            v += b.volume;
        }
        if i > anchor && v > 0.0 && b.close < tpv / v {
            dipped = true;
        }
    }
    dipped && bars[n - 1].close > vwap_now
}

/// `compute_anchored_vwap`.
pub fn compute_anchored_vwap(bars: &[Ohlcv]) -> Option<AnchoredVwap> {
    const NEAR: f64 = 2.0;
    if bars.len() < 30 || !finite_valid(bars) {
        return None;
    }
    let cur = bars[bars.len() - 1].close;
    let anchor = |idx: Option<usize>| -> Option<(usize, f64, f64, bool)> {
        let idx = idx?;
        let vwap = anchored_vwap_from(bars, idx)?;
        let dev = (cur / vwap - 1.0) * 100.0;
        Some((idx, vwap, dev, dev.abs() <= NEAR))
    };
    let high = anchor(extreme_anchor(bars, 252, true));
    let low = anchor(extreme_anchor(bars, 20, false));
    let reclaimed_high = high.is_some_and(|(i, v, _, near)| near && reclaimed_since(bars, i, v));
    let reclaimed_low = low.is_some_and(|(i, v, _, near)| near && reclaimed_since(bars, i, v));
    let signal = if high.is_some_and(|(_, _, dev, near)| near && dev >= -NEAR) {
        VwapSignal::NearHighAnchorSupport
    } else if low.is_some_and(|(_, _, _, near)| near) {
        VwapSignal::NearLowAnchorReversal
    } else if high.is_some_and(|(_, _, dev, _)| dev > 0.0)
        && low.is_some_and(|(_, _, dev, _)| dev > 0.0)
    {
        VwapSignal::AboveBoth
    } else if high.is_some_and(|(_, _, dev, _)| dev < 0.0)
        && low.is_some_and(|(_, _, dev, _)| dev < 0.0)
    {
        VwapSignal::BelowBoth
    } else {
        VwapSignal::Neutral
    };
    Some(AnchoredVwap {
        signal,
        high_vwap: high.map(|(_, v, _, _)| v),
        low_vwap: low.map(|(_, v, _, _)| v),
        reclaimed: reclaimed_high || reclaimed_low,
    })
}
