//! The float arithmetic of the legacy daily detectors, operation for
//! operation — the shared helpers every port in [`super::patterns`] and
//! [`super::context`] reads (`stockbot/strategies/signals/specialists/_util.py`,
//! `stockbot/market_data/indicators/daily_indicators.py`,
//! `stockbot/structure/swings.py`).
//!
//! The legacy detectors are float code over `DailyBar` floats. Their verdicts
//! are threshold comparisons on float statistics, so a port that recomputed
//! them in another order (or exactly) would flip a verdict exactly where the
//! legacy's last bit sits on a threshold. Every helper here therefore keeps the
//! legacy's operations in their order:
//!
//! * `sum()` of floats is CPython ≥ 3.12's **Neumaier** compensated sum
//!   ([`py_sum`]) — the repository interpreter is 3.12.10;
//! * a price is the bar's tick value as `f64` (`raw / 10^scale`, one correctly
//!   rounded division — the same double Python parses from the same decimal);
//! * a volume is its integer as `f64`.
//!
//! Nothing here reads a clock, a file or the environment.

use crate::bar::{Bar, to_f64};

/// A completed daily bar as the legacy detectors see it (`DailyBarLike`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ohlcv {
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
}

/// `bars` as the legacy floats.
pub fn ohlcv_of(bars: &[Bar]) -> Vec<Ohlcv> {
    bars.iter()
        .map(|bar| Ohlcv {
            open: to_f64(bar.open()),
            high: to_f64(bar.high()),
            low: to_f64(bar.low()),
            close: to_f64(bar.close()),
            volume: bar.volume() as f64,
        })
        .collect()
}

/// `bars_finite_valid` (`_util.py`): finite positive OHLC, non-negative volume,
/// a high over both open and close and a low under both.
pub fn finite_valid(bars: &[Ohlcv]) -> bool {
    bars.iter().all(|b| {
        [b.open, b.high, b.low, b.close, b.volume]
            .iter()
            .all(|v| v.is_finite())
            && b.open > 0.0
            && b.high > 0.0
            && b.low > 0.0
            && b.close > 0.0
            && b.volume >= 0.0
            && !(b.high < b.low || b.high < b.close || b.high < b.open)
            && !(b.low > b.close || b.low > b.open)
    })
}

/// CPython ≥ 3.12 `sum()` over floats: Neumaier's compensated summation, the
/// compensation added once at the end when it is finite and non-zero.
pub fn py_sum<I: IntoIterator<Item = f64>>(values: I) -> f64 {
    let mut total = 0.0_f64;
    let mut comp = 0.0_f64;
    for x in values {
        let t = total + x;
        if total.abs() >= x.abs() {
            comp += (total - t) + x;
        } else {
            comp += (x - t) + total;
        }
        total = t;
    }
    if comp != 0.0 && comp.is_finite() {
        total + comp
    } else {
        total
    }
}

/// `max()` over a non-empty iterator of floats (Python keeps the first of
/// equal maxima; for floats that is the same value).
pub fn max_of<I: IntoIterator<Item = f64>>(values: I) -> f64 {
    let mut iter = values.into_iter();
    let mut best = iter.next().unwrap_or(f64::NAN);
    for v in iter {
        if v > best {
            best = v;
        }
    }
    best
}

/// `min()` over a non-empty iterator of floats.
pub fn min_of<I: IntoIterator<Item = f64>>(values: I) -> f64 {
    let mut iter = values.into_iter();
    let mut best = iter.next().unwrap_or(f64::NAN);
    for v in iter {
        if v < best {
            best = v;
        }
    }
    best
}

/// `_util.sma`: the mean of the trailing `window` closes; `None` on too few
/// closes or a mean that is not a finite positive number.
pub fn sma(closes: &[f64], window: usize) -> Option<f64> {
    if window < 1 || closes.len() < window {
        return None;
    }
    let mean = py_sum(closes[closes.len() - window..].iter().copied()) / window as f64;
    (mean.is_finite() && mean > 0.0).then_some(mean)
}

fn true_ranges(bars: &[Ohlcv]) -> Option<Vec<f64>> {
    let mut out = Vec::with_capacity(bars.len().saturating_sub(1));
    for i in 1..bars.len() {
        let (cur, prev) = (bars[i], bars[i - 1]);
        if !(cur.high.is_finite() && cur.low.is_finite() && prev.close.is_finite()) {
            return None;
        }
        out.push(
            (cur.high - cur.low)
                .max((cur.high - prev.close).abs())
                .max((cur.low - prev.close).abs()),
        );
    }
    Some(out)
}

/// `wilder_atr`: SMA seed over the first `period` true ranges, then Wilder's
/// RMA; `None` on fewer than `period + 1` bars or a result that is not finite
/// positive.
pub fn wilder_atr(bars: &[Ohlcv], period: usize) -> Option<f64> {
    if period < 1 || bars.len() < period + 1 {
        return None;
    }
    let trs = true_ranges(bars)?;
    if trs.len() < period {
        return None;
    }
    let p = period as f64;
    let mut atr = py_sum(trs[..period].iter().copied()) / p;
    for tr in &trs[period..] {
        atr = (atr * (p - 1.0) + tr) / p;
    }
    (atr.is_finite() && atr > 0.0).then_some(atr)
}

/// `wilder_atr_prefixes`: `wilder_atr(bars[..=i])` for every `i`, one pass.
pub fn wilder_atr_prefixes(bars: &[Ohlcv], period: usize) -> Vec<Option<f64>> {
    let mut out = vec![None; bars.len()];
    if period < 1 {
        return out;
    }
    let p = period as f64;
    let mut trs: Vec<f64> = Vec::with_capacity(bars.len());
    let mut atr = 0.0_f64;
    for i in 1..bars.len() {
        let (cur, prev) = (bars[i], bars[i - 1]);
        if !(cur.high.is_finite() && cur.low.is_finite() && prev.close.is_finite()) {
            return out;
        }
        trs.push(
            (cur.high - cur.low)
                .max((cur.high - prev.close).abs())
                .max((cur.low - prev.close).abs()),
        );
        if trs.len() < period {
            continue;
        }
        if trs.len() == period {
            atr = py_sum(trs[..period].iter().copied()) / p;
        } else {
            atr = (atr * (p - 1.0) + trs[trs.len() - 1]) / p;
        }
        out[i] = (atr.is_finite() && atr > 0.0).then_some(atr);
    }
    out
}

/// `avg_volume`: the mean of the trailing `window` volumes; `None` on too few
/// bars, a negative or non-finite volume, or a mean that is not positive.
pub fn avg_volume(bars: &[Ohlcv], window: usize) -> Option<f64> {
    if window < 1 || bars.len() < window {
        return None;
    }
    let tail = &bars[bars.len() - window..];
    if !tail.iter().all(|b| b.volume.is_finite() && b.volume >= 0.0) {
        return None;
    }
    let mean = py_sum(tail.iter().map(|b| b.volume)) / window as f64;
    (mean.is_finite() && mean > 0.0).then_some(mean)
}

/// `wilder_rsi`: Wilder-smoothed RSI in `[0, 100]`; a zero average loss is
/// `100` (or `50` when flat); `None` on too few closes or a non-finite input.
pub fn wilder_rsi(closes: &[f64], period: usize) -> Option<f64> {
    if period < 1 || closes.len() < period + 1 {
        return None;
    }
    if !closes.iter().all(|c| c.is_finite()) {
        return None;
    }
    let mut gains = Vec::with_capacity(closes.len() - 1);
    let mut losses = Vec::with_capacity(closes.len() - 1);
    for i in 1..closes.len() {
        let delta = closes[i] - closes[i - 1];
        gains.push(delta.max(0.0));
        losses.push((-delta).max(0.0));
    }
    let p = period as f64;
    let mut avg_gain = py_sum(gains[..period].iter().copied()) / p;
    let mut avg_loss = py_sum(losses[..period].iter().copied()) / p;
    for (g, l) in gains[period..].iter().zip(&losses[period..]) {
        avg_gain = (avg_gain * (p - 1.0) + g) / p;
        avg_loss = (avg_loss * (p - 1.0) + l) / p;
    }
    if avg_loss <= 0.0 {
        return Some(if avg_gain > 0.0 { 100.0 } else { 50.0 });
    }
    let rsi = 100.0 - 100.0 / (1.0 + avg_gain / avg_loss);
    rsi.is_finite().then_some(rsi)
}

/// `statistics.median` of a non-empty slice (the mean of the two middle values
/// of an even count, `(a + b) / 2`).
pub fn median(values: &[f64]) -> f64 {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let n = sorted.len();
    if n == 0 {
        return f64::NAN;
    }
    if n % 2 == 1 {
        sorted[n / 2]
    } else {
        (sorted[n / 2 - 1] + sorted[n / 2]) / 2.0
    }
}

/// `x ** 2` for a float.
pub fn sq(x: f64) -> f64 {
    x * x
}

// ── the causal zigzag (`stockbot/structure/swings.py`) ─────────────────────

/// `SwingParams`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SwingParams {
    pub atr_period: usize,
    pub reversal_min_pct: f64,
    pub reversal_atr_mult: f64,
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

/// `"H"` / `"L"`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    High,
    Low,
}

/// One confirmed pivot (`Swing`, without the volume strength no detector here
/// reads).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Swing {
    pub idx: usize,
    pub kind: Kind,
    pub price: f64,
}

fn threshold(atr: Option<f64>, close: f64, p: &SwingParams) -> f64 {
    match atr {
        Some(atr) if close > 0.0 => p.reversal_min_pct.max(p.reversal_atr_mult * (atr / close)),
        _ => p.reversal_min_pct,
    }
}

/// `detect_swings`: confirmed pivots only, oldest first.
pub fn detect_swings(bars: &[Ohlcv], p: &SwingParams) -> Vec<Swing> {
    let mut swings = Vec::new();
    if bars.len() < 2 {
        return swings;
    }
    // None / up / down.
    let mut direction: Option<Kind> = None;
    let (mut extreme_high, mut extreme_high_index) = (bars[0].high, 0usize);
    let (mut extreme_low, mut extreme_low_index) = (bars[0].low, 0usize);
    let atrs = wilder_atr_prefixes(bars, p.atr_period);
    for index in 1..bars.len() {
        let bar = bars[index];
        let th = threshold(atrs[index], bar.close, p);
        // `direction in (None, "up")`: not down.
        let not_down = direction != Some(Kind::Low);
        let not_up = direction != Some(Kind::High);
        if not_down && bar.high >= extreme_high {
            extreme_high = bar.high;
            extreme_high_index = index;
        }
        if not_up && bar.low <= extreme_low {
            extreme_low = bar.low;
            extreme_low_index = index;
        }
        if not_down
            && bar.close <= extreme_high * (1.0 - th)
            && index - extreme_high_index >= p.min_leg_bars
        {
            swings.push(Swing {
                idx: extreme_high_index,
                kind: Kind::High,
                price: extreme_high,
            });
            direction = Some(Kind::Low);
            extreme_low = bar.low;
            extreme_low_index = index;
            continue;
        }
        if not_up
            && bar.close >= extreme_low * (1.0 + th)
            && index - extreme_low_index >= p.min_leg_bars
        {
            swings.push(Swing {
                idx: extreme_low_index,
                kind: Kind::Low,
                price: extreme_low,
            });
            direction = Some(Kind::High);
            extreme_high = bar.high;
            extreme_high_index = index;
        }
    }
    swings
}

/// `_nearest_swing_levels` (`build_company_analysis.py`): of the confirmed
/// pivots ([`detect_swings`], default params), the highest low below `price`
/// and the lowest high above it — each `None` when that side has none.
pub fn nearest_swing_levels(bars: &[Ohlcv], price: f64) -> (Option<f64>, Option<f64>) {
    let swings = detect_swings(bars, &SwingParams::default());
    let below = swings
        .iter()
        .filter(|s| s.kind == Kind::Low && s.price < price)
        .map(|s| s.price)
        .reduce(|a, b| if b > a { b } else { a });
    let above = swings
        .iter()
        .filter(|s| s.kind == Kind::High && s.price > price)
        .map(|s| s.price)
        .reduce(|a, b| if b < a { b } else { a });
    (below, above)
}

/// `bollinger_bands(closes, window, num_std)` (`daily_indicators.py`):
/// `(lower, mid, upper)` — the trailing `window` mean and `num_std` population
/// standard deviations around it; `None` on too few or non-finite closes or a
/// non-finite result.
pub fn bollinger_bands(closes: &[f64], window: usize, num_std: f64) -> Option<(f64, f64, f64)> {
    if window < 1 || !num_std.is_finite() || num_std < 0.0 || closes.len() < window {
        return None;
    }
    let tail = &closes[closes.len() - window..];
    if !tail.iter().all(|c| c.is_finite()) {
        return None;
    }
    let w = window as f64;
    let mid = py_sum(tail.iter().copied()) / w;
    let variance = py_sum(tail.iter().map(|c| sq(c - mid))) / w;
    if !mid.is_finite() || !variance.is_finite() || variance < 0.0 {
        return None;
    }
    let std = variance.sqrt();
    let (lower, upper) = (mid - num_std * std, mid + num_std * std);
    (lower.is_finite() && upper.is_finite()).then_some((lower, mid, upper))
}

/// `contraction_depths`: chronological high → following-low depths.
pub fn contraction_depths(swings: &[Swing]) -> Vec<f64> {
    let mut out = Vec::new();
    for pair in swings.windows(2) {
        if pair[0].kind == Kind::High && pair[1].kind == Kind::Low && pair[0].price > 0.0 {
            out.push((pair[0].price - pair[1].price) / pair[0].price);
        }
    }
    out
}

/// The OLS line `(slope, intercept)` of `ys` over `xs` (`_linfit` of the
/// triangle / wedge / channel detectors): `None` under two points, on a zero
/// x-spread or a non-finite fit.
pub fn linfit(xs: &[f64], ys: &[f64]) -> Option<(f64, f64)> {
    let n = xs.len();
    if n < 2 || ys.len() != n {
        return None;
    }
    let nf = n as f64;
    let mean_x = py_sum(xs.iter().copied()) / nf;
    let mean_y = py_sum(ys.iter().copied()) / nf;
    let sxx = py_sum(xs.iter().map(|x| sq(x - mean_x)));
    if sxx <= 0.0 {
        return None;
    }
    let sxy = py_sum(xs.iter().zip(ys).map(|(x, y)| (x - mean_x) * (y - mean_y)));
    let slope = sxy / sxx;
    let intercept = mean_y - slope * mean_x;
    (slope.is_finite() && intercept.is_finite()).then_some((slope, intercept))
}

/// `_ols_slope` (ascending / descending triangle): the slope only, `None` when
/// degenerate.
pub fn ols_slope(xs: &[f64], ys: &[f64]) -> Option<f64> {
    let n = xs.len();
    if n < 2 || ys.len() != n {
        return None;
    }
    let nf = n as f64;
    let mean_x = py_sum(xs.iter().copied()) / nf;
    let mean_y = py_sum(ys.iter().copied()) / nf;
    let sxx = py_sum(xs.iter().map(|x| sq(x - mean_x)));
    if sxx <= 0.0 {
        return None;
    }
    let sxy = py_sum(xs.iter().zip(ys).map(|(x, y)| (x - mean_x) * (y - mean_y)));
    let slope = sxy / sxx;
    slope.is_finite().then_some(slope)
}

/// `_ols_slope_intercept` (flag / pennant): the line over `x = 0..n`.
pub fn ols_slope_intercept(ys: &[f64]) -> (f64, f64) {
    let n = ys.len();
    if n == 0 {
        return (0.0, 0.0);
    }
    if n == 1 {
        return (0.0, ys[0]);
    }
    let nf = n as f64;
    let mean_x = (nf - 1.0) / 2.0;
    let mean_y = py_sum(ys.iter().copied()) / nf;
    let sxx = py_sum((0..n).map(|i| sq(i as f64 - mean_x)));
    let sxy = py_sum((0..n).map(|i| (i as f64 - mean_x) * (ys[i] - mean_y)));
    let slope = if sxx > 0.0 { sxy / sxx } else { 0.0 };
    (slope, mean_y - slope * mean_x)
}

/// The stage helper shared by the base detectors: `bars[-w:]` when there are
/// at least `w` bars, else all of them.
pub fn tail(bars: &[Ohlcv], window: usize) -> &[Ohlcv] {
    if bars.len() >= window {
        &bars[bars.len() - window..]
    } else {
        bars
    }
}

/// The closes of `bars`.
pub fn closes(bars: &[Ohlcv]) -> Vec<f64> {
    bars.iter().map(|b| b.close).collect()
}
