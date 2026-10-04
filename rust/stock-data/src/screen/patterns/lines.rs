//! Trendline detectors — ascending triangle (`specialists/ascending_triangle.py`),
//! descending triangle (`descending_triangle.py`), symmetrical triangle
//! (`symmetrical_triangle.py`), falling wedge (`falling_wedge.py`) and price
//! channel (`price_channel.py`), legacy defaults and float order.

use crate::screen::pyf::{
    Kind, Ohlcv, Swing, SwingParams, closes, detect_swings, finite_valid, linfit, max_of, min_of,
    ols_slope, py_sum, sma, tail,
};

fn highs(swings: &[Swing]) -> Vec<Swing> {
    swings
        .iter()
        .filter(|s| s.kind == Kind::High)
        .copied()
        .collect()
}

fn lows(swings: &[Swing]) -> Vec<Swing> {
    swings
        .iter()
        .filter(|s| s.kind == Kind::Low)
        .copied()
        .collect()
}

fn last_n(v: &[Swing], n: usize) -> &[Swing] {
    &v[v.len().saturating_sub(n)..]
}

fn idxs(v: &[Swing]) -> Vec<f64> {
    v.iter().map(|s| s.idx as f64).collect()
}

fn prices(v: &[Swing]) -> Vec<f64> {
    v.iter().map(|s| s.price).collect()
}

// ── geometry (chart display; the verdicts never read it) ────────────────────

/// A detector's line in the bar index of the slice it was handed:
/// `price(i) = y0 + slope * (i - x0)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrendLine {
    pub x0: usize,
    pub y0: f64,
    pub slope: f64,
}

impl TrendLine {
    /// The line's price at bar `i`.
    pub fn at(&self, i: usize) -> f64 {
        self.y0 + self.slope * (i as f64 - self.x0 as f64)
    }
}

/// Where a detector drew its two lines over the bars it was handed: the
/// first swing either line rests on (`start`), the bar it judged
/// (`as_of = bars.len() - 1`), and the swings each line was fitted through.
/// Indices are into the detector's input slice.
#[derive(Clone, Debug, PartialEq)]
pub struct PatternGeometry {
    pub start: usize,
    pub as_of: usize,
    pub upper: TrendLine,
    pub lower: TrendLine,
    pub upper_touches: Vec<(usize, f64)>,
    pub lower_touches: Vec<(usize, f64)>,
}

fn touches(v: &[Swing], offset: usize) -> Vec<(usize, f64)> {
    v.iter().map(|s| (s.idx + offset, s.price)).collect()
}

// ── ascending triangle ──────────────────────────────────────────────────────

/// What the ascending-triangle adapter reads.
#[derive(Clone, Debug, PartialEq)]
pub struct AscendingTriangle {
    pub is_ascending_triangle: bool,
    pub breakout: bool,
    pub near_resistance: bool,
    pub resistance: f64,
    pub support: f64,
    pub early_range_pct: f64,
    pub reasons: Vec<&'static str>,
}

/// `detect_ascending_triangle`.
pub fn detect_ascending_triangle(bars: &[Ohlcv]) -> Option<AscendingTriangle> {
    ascending_triangle(bars).map(|(v, _)| v)
}

/// [`detect_ascending_triangle`] with its lines: the flat top at the mean of
/// the last four swing highs, the support through the last swing low at the
/// fitted slope of the last four swing lows.
pub fn ascending_triangle(bars: &[Ohlcv]) -> Option<(AscendingTriangle, PatternGeometry)> {
    const MIN_BARS: usize = 151;
    const BASE_WINDOW: usize = 130;
    const MIN_LEG_BARS: usize = 3;
    if bars.len() < MIN_BARS || !finite_valid(bars) {
        return None;
    }
    let cl = closes(bars);
    let ma_fast = sma(&cl, 50)?;
    let ma_slow = sma(&cl, 150)?;
    let base = tail(bars, BASE_WINDOW);
    let n = base.len();
    if n < MIN_LEG_BARS * 4 {
        return None;
    }
    let close = base[n - 1].close;
    let swings = detect_swings(&base[..n - 1], &SwingParams::default());
    let hs = highs(&swings);
    let first_high_idx: Option<usize> = hs.first().map(|s| s.idx);
    // `s.idx > first_high_idx` with -1 when there is no high.
    let ls: Vec<Swing> = swings
        .iter()
        .filter(|s| s.kind == Kind::Low && first_high_idx.is_none_or(|f| s.idx > f))
        .copied()
        .collect();
    if hs.len() < 2 || ls.len() < 2 {
        return None;
    }
    let top = last_n(&hs, 4);
    let low = last_n(&ls, 4);
    let top_prices = prices(top);
    let top_mean = py_sum(top_prices.iter().copied()) / top_prices.len() as f64;
    let spread = if top_mean > 0.0 {
        (max_of(top_prices.iter().copied()) - min_of(top_prices.iter().copied())) / top_mean
    } else {
        f64::INFINITY
    };
    let top_slope_raw = ols_slope(&idxs(top), &top_prices).unwrap_or(0.0);
    let top_slope_pct = if top_mean > 0.0 {
        top_slope_raw / top_mean
    } else {
        f64::INFINITY
    };
    let resistance = top_mean;
    let low_prices = prices(low);
    let low_mean = py_sum(low_prices.iter().copied()) / low_prices.len() as f64;
    let support_slope_raw = ols_slope(&idxs(low), &low_prices).unwrap_or(0.0);
    let support_slope_pct = if low_mean > 0.0 {
        support_slope_raw / low_mean
    } else {
        0.0
    };
    let last_low = low[low.len() - 1];
    let support = last_low.price + support_slope_raw * ((n - 1) as f64 - last_low.idx as f64);
    let mut violations = 0usize;
    for k in 1..low.len() {
        if low[k].price < low[k - 1].price {
            violations += 1;
        }
    }
    let first_low = low[0];
    let early_range = resistance - first_low.price;
    let current_range = resistance - support;
    let early_range_pct = if resistance > 0.0 {
        early_range / resistance
    } else {
        0.0
    };
    let convergence = if current_range > 0.0 {
        early_range / current_range
    } else {
        f64::INFINITY
    };
    let distance = if resistance > 0.0 {
        (resistance - close) / resistance
    } else {
        0.0
    };
    let breakout = resistance > 0.0 && close > resistance * (1.0 + 0.005);
    let near_resistance = !breakout && (0.0..=0.05).contains(&distance);
    let mut reasons = Vec::new();
    if !(close > ma_fast && ma_fast > ma_slow) {
        reasons.push("not_stage2");
    }
    if spread > 0.04 {
        reasons.push("top_not_flat");
    }
    if top_slope_pct.abs() > 0.0012 {
        reasons.push("top_sloping");
    }
    if support_slope_pct < 0.0008 {
        reasons.push("support_not_rising");
    }
    if violations > 1 {
        reasons.push("lows_not_stepping_up");
    }
    if !(convergence >= 1.15) {
        reasons.push("not_converging");
    }
    if support >= resistance {
        reasons.push("support_above_resistance");
    }
    let offset = bars.len() - n;
    let geometry = PatternGeometry {
        start: offset + top[0].idx.min(low[0].idx),
        as_of: bars.len() - 1,
        upper: TrendLine {
            x0: offset,
            y0: resistance,
            slope: 0.0,
        },
        lower: TrendLine {
            x0: offset + last_low.idx,
            y0: last_low.price,
            slope: support_slope_raw,
        },
        upper_touches: touches(top, offset),
        lower_touches: touches(low, offset),
    };
    Some((
        AscendingTriangle {
            is_ascending_triangle: reasons.is_empty(),
            breakout,
            near_resistance,
            resistance,
            support,
            early_range_pct,
            reasons,
        },
        geometry,
    ))
}

// ── descending triangle ─────────────────────────────────────────────────────

/// What the descending-triangle adapter reads.
#[derive(Clone, Debug, PartialEq)]
pub struct DescendingTriangle {
    pub is_descending_triangle: bool,
    pub breakdown: bool,
    pub near_support: bool,
    pub support: f64,
    pub resistance: f64,
    pub reasons: Vec<&'static str>,
}

/// `detect_descending_triangle` — its swings are read over the **whole**
/// series minus the latest bar, then re-indexed into the base window.
pub fn detect_descending_triangle(bars: &[Ohlcv]) -> Option<DescendingTriangle> {
    descending_triangle(bars).map(|(v, _)| v)
}

/// [`detect_descending_triangle`] with its lines: the flat floor at the mean
/// of the last four swing lows, the top through the last swing high at the
/// fitted slope of the last four swing highs.
pub fn descending_triangle(bars: &[Ohlcv]) -> Option<(DescendingTriangle, PatternGeometry)> {
    const MIN_BARS: usize = 151;
    const BASE_WINDOW: usize = 130;
    if bars.len() < MIN_BARS || !finite_valid(bars) {
        return None;
    }
    let cl = closes(bars);
    let ma_fast = sma(&cl, 50)?;
    let ma_slow = sma(&cl, 150)?;
    let base_start = if bars.len() >= BASE_WINDOW {
        bars.len() - BASE_WINDOW
    } else {
        0
    };
    let base = &bars[base_start..];
    let n = base.len();
    if n < 3 * 4 {
        return None;
    }
    let close = base[n - 1].close;
    let full = detect_swings(&bars[..bars.len() - 1], &SwingParams::default());
    let swings: Vec<Swing> = full
        .iter()
        .filter(|s| s.idx >= base_start)
        .map(|s| Swing {
            idx: s.idx - base_start,
            kind: s.kind,
            price: s.price,
        })
        .collect();
    let ls = lows(&swings);
    let hs = highs(&swings);
    if hs.len() < 2 || ls.len() < 2 {
        return None;
    }
    let top = last_n(&hs, 4);
    let low = last_n(&ls, 4);
    let low_prices = prices(low);
    let low_mean = py_sum(low_prices.iter().copied()) / low_prices.len() as f64;
    let floor_spread = if low_mean > 0.0 {
        (max_of(low_prices.iter().copied()) - min_of(low_prices.iter().copied())) / low_mean
    } else {
        f64::INFINITY
    };
    let floor_slope_raw = ols_slope(&idxs(low), &low_prices).unwrap_or(0.0);
    let floor_slope_pct = if low_mean > 0.0 {
        floor_slope_raw / low_mean
    } else {
        f64::INFINITY
    };
    let support = low_mean;
    let top_prices = prices(top);
    let top_mean = py_sum(top_prices.iter().copied()) / top_prices.len() as f64;
    let top_slope_raw = ols_slope(&idxs(top), &top_prices).unwrap_or(0.0);
    let top_slope_pct = if top_mean > 0.0 {
        top_slope_raw / top_mean
    } else {
        0.0
    };
    let last_high = top[top.len() - 1];
    let resistance = last_high.price + top_slope_raw * ((n - 1) as f64 - last_high.idx as f64);
    let mut violations = 0usize;
    for k in 1..top.len() {
        if top[k].price > top[k - 1].price {
            violations += 1;
        }
    }
    let first_high = top[0];
    let early_range = first_high.price - support;
    let current_range = resistance - support;
    let convergence = if current_range > 0.0 {
        early_range / current_range
    } else {
        f64::INFINITY
    };
    let support_distance = if support > 0.0 {
        (close - support) / support
    } else {
        0.0
    };
    let breakdown = support > 0.0 && close < support * (1.0 - 0.005);
    let near_support = !breakdown && (0.0..=0.05).contains(&support_distance);
    let mut reasons = Vec::new();
    if !(close < ma_fast && ma_fast < ma_slow) {
        reasons.push("not_downtrend");
    }
    if floor_spread > 0.04 {
        reasons.push("floor_not_flat");
    }
    if floor_slope_pct.abs() > 0.0012 {
        reasons.push("floor_sloping");
    }
    if top_slope_pct > -0.0008 {
        reasons.push("top_not_falling");
    }
    if violations > 1 {
        reasons.push("highs_not_stepping_down");
    }
    if !(convergence >= 1.15) {
        reasons.push("not_converging");
    }
    if resistance <= support {
        reasons.push("resistance_below_support");
    }
    let geometry = PatternGeometry {
        start: base_start + top[0].idx.min(low[0].idx),
        as_of: bars.len() - 1,
        upper: TrendLine {
            x0: base_start + last_high.idx,
            y0: last_high.price,
            slope: top_slope_raw,
        },
        lower: TrendLine {
            x0: base_start,
            y0: support,
            slope: 0.0,
        },
        upper_touches: touches(top, base_start),
        lower_touches: touches(low, base_start),
    };
    Some((
        DescendingTriangle {
            is_descending_triangle: reasons.is_empty(),
            breakdown,
            near_support,
            support,
            resistance,
            reasons,
        },
        geometry,
    ))
}

// ── two fitted lines (symmetrical triangle · falling wedge · price channel) ──

/// The two lines fitted through a base's swing highs and swing lows.
struct Lines {
    /// Index of the base window's first bar in the detector's input.
    offset: usize,
    n: usize,
    close: f64,
    highs: Vec<Swing>,
    lows: Vec<Swing>,
    upper: (f64, f64),
    lower: (f64, f64),
    upper_now: f64,
    lower_now: f64,
    start_idx: usize,
    start_width: f64,
    end_width: f64,
}

impl Lines {
    fn geometry(&self) -> PatternGeometry {
        let line = |(slope, y0): (f64, f64)| TrendLine {
            x0: self.offset,
            y0,
            slope,
        };
        PatternGeometry {
            start: self.offset + self.start_idx,
            as_of: self.offset + self.n - 1,
            upper: line(self.upper),
            lower: line(self.lower),
            upper_touches: touches(&self.highs, self.offset),
            lower_touches: touches(&self.lows, self.offset),
        }
    }
    fn upper_at(&self, x: f64) -> f64 {
        self.upper.0 * x + self.upper.1
    }
    fn lower_at(&self, x: f64) -> f64 {
        self.lower.0 * x + self.lower.1
    }
}

/// The shared prefix of the three: `None` exactly where each legacy detector
/// returns `None` before its verdict.
fn fit_lines(bars: &[Ohlcv], base_window: usize) -> Option<Lines> {
    if bars.len() < 60 || !finite_valid(bars) {
        return None;
    }
    let base = tail(bars, base_window);
    let n = base.len();
    if n < 2 {
        return None;
    }
    let structure = &base[..n - 1];
    if structure.len() < 2 {
        return None;
    }
    let swings = detect_swings(structure, &SwingParams::default());
    let hs = highs(&swings);
    let ls = lows(&swings);
    if hs.len() < 2 || ls.len() < 2 {
        return None;
    }
    let upper = linfit(&idxs(&hs), &prices(&hs))?;
    let lower = linfit(&idxs(&ls), &prices(&ls))?;
    let last = (n - 1) as f64;
    let start_idx = hs[0].idx.min(ls[0].idx);
    let mut lines = Lines {
        offset: bars.len() - n,
        n,
        close: base[n - 1].close,
        highs: hs,
        lows: ls,
        upper,
        lower,
        upper_now: upper.0 * last + upper.1,
        lower_now: lower.0 * last + lower.1,
        start_idx,
        start_width: 0.0,
        end_width: 0.0,
    };
    let s = start_idx as f64;
    lines.start_width = lines.upper_at(s) - lines.lower_at(s);
    lines.end_width = lines.upper_now - lines.lower_now;
    if !(lines.start_width.is_finite() && lines.end_width.is_finite())
        || lines.upper_now <= 0.0
        || lines.lower_now <= 0.0
        || lines.start_width <= 0.0
        || lines.end_width <= 0.0
    {
        return None;
    }
    Some(lines)
}

fn strictly_descending(v: &[f64]) -> bool {
    v.windows(2).all(|w| w[1] < w[0])
}

fn strictly_ascending(v: &[f64]) -> bool {
    v.windows(2).all(|w| w[1] > w[0])
}

/// Where a two-line pattern's close sits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineBreak {
    Up,
    Down,
}

/// What the symmetrical-triangle adapter reads.
#[derive(Clone, Debug, PartialEq)]
pub struct SymmetricalTriangle {
    pub is_symmetrical_triangle: bool,
    pub breakout_direction: Option<LineBreak>,
    pub upper_line_now: f64,
    pub lower_line_now: f64,
    pub start_width: f64,
    pub reasons: Vec<&'static str>,
}

/// `detect_symmetrical_triangle`.
pub fn detect_symmetrical_triangle(bars: &[Ohlcv]) -> Option<SymmetricalTriangle> {
    symmetrical_triangle(bars).map(|(v, _)| v)
}

/// [`detect_symmetrical_triangle`] with its two fitted lines.
pub fn symmetrical_triangle(bars: &[Ohlcv]) -> Option<(SymmetricalTriangle, PatternGeometry)> {
    let l = fit_lines(bars, 90)?;
    let width_contraction = (l.start_width - l.end_width) / l.start_width;
    let lower_highs = strictly_descending(&prices(&l.highs));
    let higher_lows = strictly_ascending(&prices(&l.lows));
    let mut reasons = Vec::new();
    if l.upper.0 >= 0.0 {
        reasons.push("upper_line_not_falling");
    }
    if l.lower.0 <= 0.0 {
        reasons.push("lower_line_not_rising");
    }
    if width_contraction < 0.2 {
        reasons.push("not_converging_width");
    }
    if !lower_highs {
        reasons.push("no_lower_highs");
    }
    if !higher_lows {
        reasons.push("no_higher_lows");
    }
    let breakout_direction = if l.close > l.upper_now * (1.0 + 0.005) {
        Some(LineBreak::Up)
    } else if l.close < l.lower_now * (1.0 - 0.005) {
        Some(LineBreak::Down)
    } else {
        None
    };
    Some((
        SymmetricalTriangle {
            is_symmetrical_triangle: reasons.is_empty(),
            breakout_direction,
            upper_line_now: l.upper_now,
            lower_line_now: l.lower_now,
            start_width: l.start_width,
            reasons,
        },
        l.geometry(),
    ))
}

/// What the falling-wedge adapter reads.
#[derive(Clone, Debug, PartialEq)]
pub struct FallingWedge {
    pub is_falling_wedge: bool,
    pub near_breakout: bool,
    pub upper_line_now: f64,
    pub lower_line_now: f64,
    pub reasons: Vec<&'static str>,
}

/// `detect_falling_wedge`.
pub fn detect_falling_wedge(bars: &[Ohlcv]) -> Option<FallingWedge> {
    falling_wedge(bars).map(|(v, _)| v)
}

/// [`detect_falling_wedge`] with its two fitted lines.
pub fn falling_wedge(bars: &[Ohlcv]) -> Option<(FallingWedge, PatternGeometry)> {
    let l = fit_lines(bars, 90)?;
    let width_contraction = (l.start_width - l.end_width) / l.start_width;
    let lower_highs = strictly_descending(&prices(&l.highs));
    let lower_lows = strictly_descending(&prices(&l.lows));
    let mut reasons = Vec::new();
    if l.upper.0 >= 0.0 {
        reasons.push("upper_line_not_falling");
    }
    if l.lower.0 >= 0.0 {
        reasons.push("lower_line_not_falling");
    }
    if !(l.upper.0 < l.lower.0) {
        reasons.push("not_converging_slopes");
    }
    if width_contraction < 0.1 {
        reasons.push("not_converging_width");
    }
    if !lower_highs {
        reasons.push("no_lower_highs");
    }
    if !lower_lows {
        reasons.push("no_lower_lows");
    }
    let broken_out = l.close > l.upper_now * (1.0 + 0.005);
    let near_breakout = !broken_out && l.close >= l.upper_now * (1.0 - 0.03);
    Some((
        FallingWedge {
            is_falling_wedge: reasons.is_empty(),
            near_breakout,
            upper_line_now: l.upper_now,
            lower_line_now: l.lower_now,
            reasons,
        },
        l.geometry(),
    ))
}

/// `ChannelType`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChannelType {
    Up,
    Down,
    Flat,
}

impl ChannelType {
    /// `PRICE_CHANNEL_<TYPE>`.
    pub const fn tag(self) -> &'static str {
        match self {
            ChannelType::Up => "PRICE_CHANNEL_UP",
            ChannelType::Down => "PRICE_CHANNEL_DOWN",
            ChannelType::Flat => "PRICE_CHANNEL_FLAT",
        }
    }
}

fn classify_slope(norm: f64, tol: f64) -> ChannelType {
    if norm > tol {
        ChannelType::Up
    } else if norm < -tol {
        ChannelType::Down
    } else {
        ChannelType::Flat
    }
}

/// What the price-channel adapter reads.
#[derive(Clone, Debug, PartialEq)]
pub struct PriceChannel {
    pub is_price_channel: bool,
    pub channel_type: ChannelType,
    pub upper_line_now: f64,
    pub lower_line_now: f64,
    pub reasons: Vec<&'static str>,
}

/// `detect_price_channel`.
pub fn detect_price_channel(bars: &[Ohlcv]) -> Option<PriceChannel> {
    price_channel(bars).map(|(v, _)| v)
}

/// [`detect_price_channel`] with its two fitted lines.
pub fn price_channel(bars: &[Ohlcv]) -> Option<(PriceChannel, PatternGeometry)> {
    let base = tail(bars, 90);
    let l = fit_lines(bars, 90)?;
    let width_pct = l.end_width / l.lower_now;
    let drift = (l.end_width - l.start_width).abs() / l.start_width;
    let upper_mean = (l.upper_at(0.0) + l.upper_now) / 2.0;
    let lower_mean = (l.lower_at(0.0) + l.lower_now) / 2.0;
    let upper_norm = if upper_mean > 0.0 {
        l.upper.0 / upper_mean
    } else {
        0.0
    };
    let lower_norm = if lower_mean > 0.0 {
        l.lower.0 / lower_mean
    } else {
        0.0
    };
    let band_mean = (upper_mean + lower_mean) / 2.0;
    let slope_delta = if band_mean > 0.0 {
        (l.upper.0 - l.lower.0).abs() / band_mean
    } else {
        f64::INFINITY
    };
    let structure_len = l.n - 1;
    let mut inside = 0usize;
    for x in 0..structure_len {
        let xf = x as f64;
        let (lo, hi) = (l.lower_at(xf), l.upper_at(xf));
        if hi < lo {
            continue;
        }
        let b = base[x];
        if b.low <= hi && b.high >= lo {
            inside += 1;
        }
    }
    let inside_ratio = if structure_len > 0 {
        inside as f64 / structure_len as f64
    } else {
        0.0
    };
    let upper_type = classify_slope(upper_norm, 0.0008);
    let lower_type = classify_slope(lower_norm, 0.0008);
    let mut reasons = Vec::new();
    if slope_delta > 0.004 {
        reasons.push("not_parallel");
    }
    if drift > 0.35 {
        reasons.push("width_drift");
    }
    if upper_type != lower_type {
        reasons.push("inconsistent_slope_direction");
    }
    if inside_ratio < 0.7 {
        reasons.push("insufficient_containment");
    }
    if width_pct < 0.02 {
        reasons.push("channel_too_narrow");
    }
    Some((
        PriceChannel {
            is_price_channel: reasons.is_empty(),
            channel_type: upper_type,
            upper_line_now: l.upper_now,
            lower_line_now: l.lower_now,
            reasons,
        },
        l.geometry(),
    ))
}
