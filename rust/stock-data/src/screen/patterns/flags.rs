//! Continuation flags — bull flag (`specialists/bull_flag.py`) and bull
//! pennant (`specialists/bull_pennant.py`), legacy defaults and float order.

use crate::screen::pyf::{
    Ohlcv, closes, finite_valid, max_of, min_of, ols_slope_intercept, sma, wilder_atr,
};

const POLE_WINDOW: usize = 15;
const BODY_WINDOW: usize = 10;
const MA_TREND: usize = 50;
const ATR_PERIOD: usize = 14;
const MIN_BARS: usize = 60;
const MIN_POLE_GAIN_PCT: f64 = 0.15;
const MIN_POLE_ATR_MOVE: f64 = 4.0;
const MAX_RETRACE_PCT: f64 = 0.5;
const BREAKOUT_PROXIMITY_PCT: f64 = 0.06;

/// The pole and the trend both flag detectors measure first.
struct Pole {
    close: f64,
    ma_trend: f64,
    ma_trend_slope: f64,
    pole_gain: f64,
    pole_high: f64,
    pole_move: f64,
    pole_atr_move: f64,
}

fn pole(bars: &[Ohlcv]) -> Option<Pole> {
    let span = POLE_WINDOW + BODY_WINDOW;
    if bars.len() < MIN_BARS || bars.len() < span + 1 || !finite_valid(bars) {
        return None;
    }
    let cl = closes(bars);
    let ma_trend = sma(&cl, MA_TREND)?;
    let ma_prev = sma(&cl[..cl.len() - POLE_WINDOW], MA_TREND);
    let ma_trend_slope = match ma_prev {
        Some(prev) if prev != 0.0 => (ma_trend - prev) / prev,
        _ => 0.0,
    };
    let n = bars.len();
    let pole = &bars[n - span..n - BODY_WINDOW];
    let pole_start_close = pole[0].close;
    let pole_high = max_of(pole.iter().map(|b| b.high));
    let pole_low = min_of(pole.iter().map(|b| b.low));
    let pole_end_close = pole[pole.len() - 1].close;
    let pole_gain = if pole_start_close > 0.0 {
        (pole_end_close - pole_start_close) / pole_start_close
    } else {
        0.0
    };
    let pole_move = pole_high - pole_low;
    let atr = wilder_atr(&bars[..n - BODY_WINDOW], ATR_PERIOD);
    let pole_atr_move = match atr {
        Some(atr) if atr > 0.0 => pole_move / atr,
        _ => 0.0,
    };
    Some(Pole {
        close: cl[n - 1],
        ma_trend,
        ma_trend_slope,
        pole_gain,
        pole_high,
        pole_move,
        pole_atr_move,
    })
}

/// What the flag / pennant adapters read.
#[derive(Clone, Debug, PartialEq)]
pub struct Flag {
    pub detected: bool,
    pub near_breakout: bool,
    pub upper: f64,
    pub lower: f64,
    pub pole_move: f64,
    pub reasons: Vec<&'static str>,
}

/// `detect_bull_flag`.
pub fn detect_bull_flag(bars: &[Ohlcv]) -> Option<Flag> {
    let pl = pole(bars)?;
    let body = &bars[bars.len() - BODY_WINDOW..];
    let hs: Vec<f64> = body.iter().map(|b| b.high).collect();
    let ls: Vec<f64> = body.iter().map(|b| b.low).collect();
    let (up_slope, up_b) = ols_slope_intercept(&hs);
    let (lo_slope, lo_b) = ols_slope_intercept(&ls);
    let last_x = (body.len() - 1) as f64;
    let upper = up_slope * last_x + up_b;
    let lower = lo_slope * last_x + lo_b;
    if upper <= 0.0 {
        return None;
    }
    let inverted = upper < lower;
    let width = (upper - lower) / upper;
    let upper_slope_pct = up_slope / upper;
    let parallel_gap = (up_slope - lo_slope).abs() / upper;
    let flag_low = min_of(ls.iter().copied());
    let retrace = if pl.pole_move > 0.0 {
        (pl.pole_high - flag_low) / pl.pole_move
    } else {
        f64::INFINITY
    };
    let distance = (upper - pl.close) / upper;
    let mut reasons = Vec::new();
    if !(pl.close > pl.ma_trend && pl.ma_trend_slope > 0.0) {
        reasons.push("not_uptrend");
    }
    if pl.pole_gain < MIN_POLE_GAIN_PCT {
        reasons.push("weak_pole_gain");
    }
    if pl.pole_atr_move < MIN_POLE_ATR_MOVE {
        reasons.push("weak_pole_atr_move");
    }
    if retrace > MAX_RETRACE_PCT {
        reasons.push("flag_too_deep");
    }
    if inverted {
        reasons.push("channel_inverted");
    }
    if width > 0.12 {
        reasons.push("flag_channel_too_wide");
    }
    if upper_slope_pct > 0.005 {
        reasons.push("flag_not_consolidating");
    }
    if upper_slope_pct < -0.03 {
        reasons.push("flag_dropping_too_fast");
    }
    if parallel_gap > 0.02 {
        reasons.push("channel_not_parallel");
    }
    let near_breakout = !(pl.close > upper) && distance <= BREAKOUT_PROXIMITY_PCT;
    Some(Flag {
        detected: reasons.is_empty(),
        near_breakout,
        upper,
        lower,
        pole_move: pl.pole_move,
        reasons,
    })
}

/// `detect_bull_pennant`.
pub fn detect_bull_pennant(bars: &[Ohlcv]) -> Option<Flag> {
    let pl = pole(bars)?;
    let body = &bars[bars.len() - BODY_WINDOW..];
    let hs: Vec<f64> = body.iter().map(|b| b.high).collect();
    let ls: Vec<f64> = body.iter().map(|b| b.low).collect();
    let (up_slope, up_b) = ols_slope_intercept(&hs);
    let (lo_slope, lo_b) = ols_slope_intercept(&ls);
    let last_x = (body.len() - 1) as f64;
    let upper = up_slope * last_x + up_b;
    let lower = lo_slope * last_x + lo_b;
    let end_width = upper - lower;
    let start_width = up_b - lo_b;
    if upper <= 0.0
        || lower <= 0.0
        || !(start_width.is_finite() && end_width.is_finite())
        || end_width <= 0.0
    {
        return None;
    }
    let width = end_width / upper;
    let upper_slope_pct = up_slope / upper;
    let lower_slope_pct = lo_slope / upper;
    let contraction = if start_width > 0.0 {
        (start_width - end_width) / start_width
    } else {
        0.0
    };
    let pennant_low = min_of(ls.iter().copied());
    let retrace = if pl.pole_move > 0.0 {
        (pl.pole_high - pennant_low) / pl.pole_move
    } else {
        f64::INFINITY
    };
    let distance = (upper - pl.close) / upper;
    let mut reasons = Vec::new();
    if !(pl.close > pl.ma_trend && pl.ma_trend_slope > 0.0) {
        reasons.push("not_uptrend");
    }
    if pl.pole_gain < MIN_POLE_GAIN_PCT {
        reasons.push("weak_pole_gain");
    }
    if pl.pole_atr_move < MIN_POLE_ATR_MOVE {
        reasons.push("weak_pole_atr_move");
    }
    if retrace > MAX_RETRACE_PCT {
        reasons.push("pennant_too_deep");
    }
    if width > 0.12 {
        reasons.push("pennant_too_wide");
    }
    if upper_slope_pct > -0.001 {
        reasons.push("upper_not_descending");
    }
    if lower_slope_pct < 0.001 {
        reasons.push("lower_not_ascending");
    }
    if contraction < 0.3 {
        reasons.push("not_converging");
    }
    let near_breakout = !(pl.close > upper) && distance <= BREAKOUT_PROXIMITY_PCT;
    Some(Flag {
        detected: reasons.is_empty(),
        near_breakout,
        upper,
        lower,
        pole_move: pl.pole_move,
        reasons,
    })
}
