//! Context tags the screeners and the playbook score read — overhead supply
//! (`stockbot/structure/producers/overhead_supply.py`), the KRX limit-up
//! distance (`stockbot/markets/kr/signals/limit_up.py` with
//! `stockbot/markets/kr/kr_tick.py`) and close strength
//! (`stockbot/strategies/signals/flow_signals/close_strength.py`) — legacy
//! defaults and float order.
//!
//! Negated float comparisons and index loops are the legacy's, kept (see
//! [`super::patterns`]).
#![allow(clippy::neg_cmp_op_on_partial_ord, clippy::needless_range_loop)]

use crate::screen::pyf::{Ohlcv, finite_valid, max_of, min_of, py_sum};

// ── overhead supply ─────────────────────────────────────────────────────────

/// `OVERHEAD_SUPPLY_*`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverheadBucket {
    Heavy,
    Light,
    Clear,
}

impl OverheadBucket {
    /// The legacy tag.
    pub const fn tag(self) -> &'static str {
        match self {
            OverheadBucket::Heavy => "OVERHEAD_SUPPLY_HEAVY",
            OverheadBucket::Light => "OVERHEAD_SUPPLY_LIGHT",
            OverheadBucket::Clear => "OVERHEAD_SUPPLY_CLEAR",
        }
    }

    /// Every bucket, in the playbook's ordinal order (HEAVY < LIGHT < CLEAR).
    pub const ALL: [OverheadBucket; 3] = [
        OverheadBucket::Heavy,
        OverheadBucket::Light,
        OverheadBucket::Clear,
    ];
}

const LOOKBACK_DAYS: usize = 120;
const MIN_BARS: usize = 60;
const BIN_ATR_MULT: f64 = 0.5;
const MIN_PRICE_BIN_PCT: f64 = 0.005;
const PROMINENCE_MULT: f64 = 1.5;
const HEAVY_STRENGTH: f64 = 0.15;
const HEAVY_DIST_ATR: f64 = 1.0;
const MIN_ZONE_SESSIONS: usize = 3;
const MAX_BINS: usize = 600;
const VALUE_AREA_FRACTION: f64 = 0.70;

/// The nearest overhead supply zone of an [`OverheadSupply`] (`OverheadSupplyResult`'s zone
/// fields).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SupplyZone {
    /// `zone_lo`.
    pub lo: f64,
    /// `zone_hi`.
    pub hi: f64,
    /// `zone_strength` — the zone's volume over the window's, in (0, 1].
    pub strength: f64,
    /// `dist_atr` — `(zone_lo - price) / atr`.
    pub dist_atr: f64,
}

/// `OverheadSupplyResult`: the bucket and, unless CLEAR, its zone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OverheadSupply {
    /// The bucket.
    pub bucket: OverheadBucket,
    /// The zone (`None` = CLEAR).
    pub zone: Option<SupplyZone>,
}

/// `ValueAreaResult`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ValueArea {
    /// Point of control — the centre of the heaviest bin.
    pub poc: f64,
    /// Value-area high — the upper edge of its highest bin.
    pub vah: f64,
    /// Value-area low — the lower edge of its lowest bin.
    pub val: f64,
}

/// `_VapHistogram`: the daily-OHLCV imputed volume-at-price histogram both readers share.
struct VapHistogram {
    range_lo: f64,
    bin_width: f64,
    n_bins: usize,
    vols: Vec<f64>,
    total_vol: f64,
}

impl VapHistogram {
    /// `min(max(int((pr - lo) / w), 0), n - 1)`: `int` truncates toward 0.
    fn bin_index(&self, pr: f64) -> usize {
        let raw = ((pr - self.range_lo) / self.bin_width).trunc();
        let clamped = if raw < 0.0 { 0.0 } else { raw };
        (clamped as usize).min(self.n_bins - 1)
    }
}

/// `_build_vap_histogram` over the trailing [`LOOKBACK_DAYS`] bars; `None` where the legacy is.
fn vap_histogram(bars: &[Ohlcv], price: f64, atr: f64) -> Option<VapHistogram> {
    let window = &bars[bars.len().saturating_sub(LOOKBACK_DAYS)..];
    if window.len() < MIN_BARS || !finite_valid(window) {
        return None;
    }
    if !(price.is_finite() && price > 0.0 && atr.is_finite() && atr > 0.0) {
        return None;
    }
    let range_lo = min_of(window.iter().map(|b| b.low));
    let range_hi = max_of(window.iter().map(|b| b.high));
    if !(range_hi > range_lo) {
        return None;
    }
    let mut bin_width = (atr * BIN_ATR_MULT).max(price * MIN_PRICE_BIN_PCT);
    if !(bin_width > 0.0) {
        return None;
    }
    // `int(x) + 1` truncates toward zero; x ≥ 0 here.
    let mut n_bins = ((range_hi - range_lo) / bin_width) as usize + 1;
    if n_bins > MAX_BINS {
        n_bins = MAX_BINS;
        bin_width = (range_hi - range_lo) / n_bins as f64;
    }
    if n_bins < 1 {
        return None;
    }
    let mut hist = VapHistogram {
        range_lo,
        bin_width,
        n_bins,
        vols: vec![0.0_f64; n_bins],
        total_vol: 0.0,
    };
    for b in window {
        if b.high <= b.low {
            let i = hist.bin_index(b.close);
            hist.vols[i] += b.volume;
            continue;
        }
        let span = b.high - b.low;
        for i in hist.bin_index(b.low)..=hist.bin_index(b.high) {
            let bin_lo = range_lo + i as f64 * bin_width;
            let overlap = b.high.min(bin_lo + bin_width) - b.low.max(bin_lo);
            if overlap > 0.0 {
                hist.vols[i] += b.volume * (overlap / span);
            }
        }
    }
    hist.total_vol = py_sum(hist.vols.iter().copied());
    (hist.total_vol > 0.0).then_some(hist)
}

/// `compute_overhead_supply(bars, price=close, atr=wilder_atr(bars, 14))`'s
/// bucket; `None` where the legacy returns `None`.
pub fn overhead_supply(bars: &[Ohlcv], price: f64, atr: f64) -> Option<OverheadBucket> {
    overhead_supply_zone(bars, price, atr).map(|supply| supply.bucket)
}

/// `compute_overhead_supply(bars, price=price, atr=atr)` with the default params: the bucket and
/// the nearest zone above the price; `None` where the legacy returns `None`.
pub fn overhead_supply_zone(bars: &[Ohlcv], price: f64, atr: f64) -> Option<OverheadSupply> {
    let hist = vap_histogram(bars, price, atr)?;
    let window = &bars[bars.len().saturating_sub(LOOKBACK_DAYS)..];
    let clear = OverheadSupply {
        bucket: OverheadBucket::Clear,
        zone: None,
    };
    let (range_lo, bin_width, n_bins, vols) =
        (hist.range_lo, hist.bin_width, hist.n_bins, &hist.vols);
    let overhead: Vec<usize> = (0..n_bins)
        .filter(|&i| range_lo + i as f64 * bin_width >= price)
        .collect();
    if overhead.is_empty() {
        return Some(clear);
    }
    let overhead_mean = py_sum(overhead.iter().map(|&i| vols[i])) / overhead.len() as f64;
    if !(overhead_mean > 0.0) {
        return Some(clear);
    }
    let floor_i = overhead[0];
    let threshold = overhead_mean * PROMINENCE_MULT;
    let is_local_max = |i: usize| -> bool {
        let left_ok = i <= floor_i || vols[i] >= vols[i - 1];
        let right_ok = i == n_bins - 1 || vols[i] >= vols[i + 1];
        left_ok && right_ok
    };
    let Some(peak_i) = overhead
        .iter()
        .copied()
        .find(|&i| vols[i] >= threshold && is_local_max(i))
    else {
        return Some(clear);
    };
    let half = vols[peak_i] * 0.5;
    let mut lo_i = peak_i;
    while lo_i > floor_i && vols[lo_i - 1] >= half {
        lo_i -= 1;
    }
    let mut hi_i = peak_i;
    while hi_i + 1 < n_bins && vols[hi_i + 1] >= half {
        hi_i += 1;
    }
    let zone_lo = range_lo + lo_i as f64 * bin_width;
    let zone_hi = range_lo + (hi_i + 1) as f64 * bin_width;
    let strength = py_sum(vols[lo_i..=hi_i].iter().copied()) / hist.total_vol;
    let dist_atr = (zone_lo - price) / atr;
    let zone_sessions = window
        .iter()
        .filter(|b| {
            if b.high <= b.low {
                let i = hist.bin_index(b.close);
                lo_i <= i && i <= hi_i
            } else {
                b.high.min(zone_hi) - b.low.max(zone_lo) > 0.0
            }
        })
        .count();
    let heavy = strength >= HEAVY_STRENGTH
        && dist_atr <= HEAVY_DIST_ATR
        && zone_sessions >= MIN_ZONE_SESSIONS;
    Some(OverheadSupply {
        bucket: if heavy {
            OverheadBucket::Heavy
        } else {
            OverheadBucket::Light
        },
        zone: Some(SupplyZone {
            lo: zone_lo,
            hi: zone_hi,
            strength,
            dist_atr,
        }),
    })
}

/// `compute_value_area(bars, price=price, atr=atr)` with the default params: the 70 % value area
/// of the same histogram ([`overhead_supply_zone`]'s); `None` where the legacy returns `None`.
///
/// POC = the heaviest bin, at a tie the one whose centre is nearest the range's middle (then the
/// lower index); the area grows by two-bin sums, the larger side first, up first at a tie.
pub fn value_area(bars: &[Ohlcv], price: f64, atr: f64) -> Option<ValueArea> {
    let hist = vap_histogram(bars, price, atr)?;
    let (range_lo, bin_width, n_bins, vols) =
        (hist.range_lo, hist.bin_width, hist.n_bins, &hist.vols);
    let max_vol = max_of(vols.iter().copied());
    let center = range_lo + n_bins as f64 * bin_width / 2.0;
    let mut poc_i: Option<usize> = None;
    let mut best_dist = f64::INFINITY;
    for i in 0..n_bins {
        if vols[i] < max_vol {
            continue;
        }
        let dist = (range_lo + (i as f64 + 0.5) * bin_width - center).abs();
        if dist < best_dist {
            best_dist = dist;
            poc_i = Some(i);
        }
    }
    let poc_i = poc_i?;
    let target = hist.total_vol * VALUE_AREA_FRACTION;
    let (mut lo_i, mut hi_i) = (poc_i, poc_i);
    let mut running = vols[poc_i];
    while running < target && (lo_i > 0 || hi_i < n_bins - 1) {
        let up = if hi_i < n_bins - 1 {
            vols[hi_i + 1]
                + if hi_i + 2 < n_bins {
                    vols[hi_i + 2]
                } else {
                    0.0
                }
        } else {
            -1.0
        };
        let down = if lo_i > 0 {
            vols[lo_i - 1] + if lo_i >= 2 { vols[lo_i - 2] } else { 0.0 }
        } else {
            -1.0
        };
        if up < 0.0 && down < 0.0 {
            break;
        }
        if up >= down {
            for _ in 0..2.min(n_bins - 1 - hi_i) {
                hi_i += 1;
                running += vols[hi_i];
            }
        } else {
            for _ in 0..2.min(lo_i) {
                lo_i -= 1;
                running += vols[lo_i];
            }
        }
    }
    let poc = range_lo + (poc_i as f64 + 0.5) * bin_width;
    let vah = range_lo + (hi_i + 1) as f64 * bin_width;
    let val = range_lo + lo_i as f64 * bin_width;
    [poc, vah, val]
        .iter()
        .all(|v| v.is_finite() && *v > 0.0)
        .then_some(ValueArea { poc, vah, val })
}

// ── KRX limit-up distance ───────────────────────────────────────────────────

/// `LIMIT_UP_*`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LimitUpBucket {
    Near,
    Mid,
    Far,
}

impl LimitUpBucket {
    /// The legacy tag.
    pub const fn tag(self) -> &'static str {
        match self {
            LimitUpBucket::Near => "LIMIT_UP_NEAR",
            LimitUpBucket::Mid => "LIMIT_UP_MID",
            LimitUpBucket::Far => "LIMIT_UP_FAR",
        }
    }

    /// Every bucket.
    pub const ALL: [LimitUpBucket; 3] =
        [LimitUpBucket::Near, LimitUpBucket::Mid, LimitUpBucket::Far];
}

/// `kr_tick_size` (`_KR_STOCK_TICK_BANDS`).
fn kr_tick(price: f64) -> f64 {
    const BANDS: [(f64, f64); 6] = [
        (2000.0, 1.0),
        (5000.0, 5.0),
        (20000.0, 10.0),
        (50000.0, 50.0),
        (200000.0, 100.0),
        (500000.0, 500.0),
    ];
    for (upper, tick) in BANDS {
        if price < upper {
            return tick;
        }
    }
    1000.0
}

/// `round_to_kr_tick(price, "down")`.
fn round_down_kr_tick(price: f64) -> f64 {
    let tick = kr_tick(price);
    (price / tick).floor() * tick
}

/// `compute_limit_up_distance(bars, price=bars[-1].close)`'s bucket; `None`
/// where the legacy returns `None` (fewer than two bars, a corrupt bar, a
/// recent move past ±30.5 % — a non-standard limit — or a close above the
/// limit).
pub fn limit_up(bars: &[Ohlcv]) -> Option<LimitUpBucket> {
    const LIMIT: f64 = 0.3;
    const NEAR: f64 = 0.05;
    const FAR: f64 = 0.15;
    const CONSISTENCY: usize = 20;
    const NONSTANDARD: f64 = 0.305;
    let n = bars.len();
    if n < 2 {
        return None;
    }
    let recent = &bars[n.saturating_sub(CONSISTENCY + 1)..];
    if !finite_valid(recent) {
        return None;
    }
    let price = bars[n - 1].close;
    if !(price.is_finite() && price > 0.0) {
        return None;
    }
    let prior_close = bars[n - 2].close;
    if !(prior_close.is_finite() && prior_close > 0.0) {
        return None;
    }
    for i in 1..recent.len() {
        let pc = recent[i - 1].close;
        if pc > 0.0 && (recent[i].close / pc - 1.0).abs() > NONSTANDARD {
            return None;
        }
    }
    let limit = round_down_kr_tick(prior_close * (1.0 + LIMIT));
    if !(limit > 0.0) {
        return None;
    }
    let dist = (limit - price) / price;
    if dist < 0.0 {
        return None;
    }
    Some(if dist <= NEAR {
        LimitUpBucket::Near
    } else if dist > FAR {
        LimitUpBucket::Far
    } else {
        LimitUpBucket::Mid
    })
}

// ── close strength ──────────────────────────────────────────────────────────

/// `compute_close_strength` on the as-of bar with its ATR(14):
/// `(is_strong_close, is_weak_close, is_range_expansion)`.
pub fn close_strength(bar: &Ohlcv, atr: f64) -> Option<(bool, bool, bool)> {
    if ![bar.high, bar.low, bar.close, atr]
        .iter()
        .all(|v| v.is_finite())
    {
        return None;
    }
    let range = bar.high - bar.low;
    if range <= 0.0 || atr <= 0.0 {
        return None;
    }
    if bar.close < bar.low || bar.close > bar.high {
        return None;
    }
    let pos = (bar.close - bar.low) / range;
    let expansion = range / atr;
    if !(pos.is_finite() && expansion.is_finite()) {
        return None;
    }
    Some((pos >= 0.7, pos <= 0.3, expansion >= 1.5))
}
