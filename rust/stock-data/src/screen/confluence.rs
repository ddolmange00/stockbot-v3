//! Level confluence (`stockbot/structure/producers/level_confluence.py`
//! `compute_level_confluence`, `ConfluenceParams` defaults) and the scan bar's
//! candidate types (`stockbot/strategies/classify/candidate_type_classifier.py`
//! `classify`, `ClassifierParams` defaults, with the scout's level proximity
//! `stockbot/strategies/signals/route/cheap_scout_runner.py:_level_proximity_score`).

use serde::Serialize;

use crate::screen::pyf::py_sum;
use crate::structure::cluster_levels;

/// `tolerance_atr_mult`.
pub const TOLERANCE_ATR_MULT: f64 = 0.5;
/// `min_count_for_confluence`.
pub const MIN_COUNT: usize = 2;

/// One confluence zone (`ConfluenceZone`).
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct ConfluenceZone {
    pub lo: f64,
    pub hi: f64,
    pub center: f64,
    pub count: usize,
}

/// The nearest support zone (wholly at or under the price) and the nearest
/// resistance zone (wholly at or over it) of `levels`, clustered at
/// `atr × 0.5` (`0` when the ATR is not a finite positive number). Levels that
/// are not finite positive are dropped; equal levels from different engines
/// are **not** merged — each is one corroboration.
pub fn level_confluence(
    levels: &[f64],
    price: f64,
    atr: f64,
) -> (Option<ConfluenceZone>, Option<ConfluenceZone>) {
    let mut valid: Vec<f64> = levels
        .iter()
        .copied()
        .filter(|x| x.is_finite() && *x > 0.0)
        .collect();
    valid.sort_by(f64::total_cmp);
    if valid.is_empty() {
        return (None, None);
    }
    let tol = if atr.is_finite() && atr > 0.0 {
        atr * TOLERANCE_ATR_MULT
    } else {
        0.0
    };
    let mut zones: Vec<ConfluenceZone> = cluster_levels(&valid, tol, |x| *x)
        .into_iter()
        .filter(|c| c.len() >= MIN_COUNT)
        .map(|c| ConfluenceZone {
            lo: c[0],
            hi: c[c.len() - 1],
            // `math.fsum(c) / len(c)`.
            center: crate::quant::numeric::fsum(&c) / c.len() as f64,
            count: c.len(),
        })
        .collect();
    zones.sort_by(|a, b| b.count.cmp(&a.count).then(a.center.total_cmp(&b.center)));
    if !(price.is_finite() && price > 0.0) {
        return (None, None);
    }
    // `max(below, key=center)` / `min(above, key=center)`: first of equal keys.
    let mut support: Option<ConfluenceZone> = None;
    for z in zones.iter().filter(|z| z.hi <= price) {
        if support.is_none_or(|s| z.center > s.center) {
            support = Some(*z);
        }
    }
    let mut resistance: Option<ConfluenceZone> = None;
    for z in zones.iter().filter(|z| z.lo >= price) {
        if resistance.is_none_or(|s| z.center < s.center) {
            resistance = Some(*z);
        }
    }
    (support, resistance)
}

/// The scan bar the classifier and the scout read (`BarData`): the as-of
/// completed bar, the session before it, and the 25-session ATR(14) and
/// RVOL(20) of `krx_bar_provider._build_bar`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct ScanBar {
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub prior_high: f64,
    pub prior_low: f64,
    pub prior_close: f64,
    pub atr: f64,
    pub rvol: f64,
}

/// `LEVEL_PROXIMITY_ATR_SPAN`.
pub const LEVEL_PROXIMITY_ATR_SPAN: f64 = 2.0;

/// `_level_proximity_score`: 0–100 from the nearest of the prior high and
/// prior low (a daily bar has no VWAP or premarket level).
pub fn level_proximity_score(bar: &ScanBar) -> f64 {
    if bar.atr <= 0.0 {
        return 0.0;
    }
    let mut scores = Vec::new();
    for level in [bar.prior_high, bar.prior_low] {
        if level <= 0.0 {
            continue;
        }
        let dist = (bar.close - level).abs() / bar.atr;
        scores
            .push(((LEVEL_PROXIMITY_ATR_SPAN - dist) / LEVEL_PROXIMITY_ATR_SPAN).max(0.0) * 100.0);
    }
    scores
        .into_iter()
        .fold(0.0_f64, |best, s| if s > best { s } else { best })
}

/// Python `round(x, 2)` (correctly rounded on the binary value).
pub fn round2(value: f64) -> f64 {
    format!("{value:.2}").parse().unwrap_or(value)
}

/// `CANDIDATE_TYPE_ORDER` of the four types the classifier can still emit.
pub const CANDIDATE_TYPES: [&str; 4] = [
    "SWING_BREAKOUT",
    "SWING_PULLBACK",
    "GAP_FOLLOW",
    "EVENT_DRIVEN",
];

/// `classify`: the candidate types of the scan bar, in the declared order.
/// The scout's level score is rounded to 2 decimals before the 50.0 test, as
/// `ScoutResult.level_proximity_score` stores it.
pub fn candidate_types(bar: &ScanBar) -> Vec<&'static str> {
    let close_gap = if bar.prior_close.is_finite() && bar.prior_close > 0.0 {
        Some((bar.open - bar.prior_close) / bar.prior_close)
    } else {
        None
    };
    let range_gap = if !(bar.prior_high.is_finite() && bar.prior_low.is_finite())
        || bar.prior_high <= 0.0
        || bar.prior_low <= 0.0
        || bar.prior_low > bar.prior_high
    {
        None
    } else if bar.open > bar.prior_high {
        Some((bar.open - bar.prior_high) / bar.prior_high)
    } else if bar.open < bar.prior_low {
        Some((bar.open - bar.prior_low) / bar.prior_low)
    } else {
        Some(0.0)
    };
    let gap_follow =
        close_gap.is_some_and(|g| g.abs() >= 0.01) && range_gap.is_some_and(|g| g != 0.0);
    let near_level = round2(level_proximity_score(bar)) >= 50.0;
    let mut out = Vec::new();
    if bar.atr > 0.0 && (bar.close - bar.prior_high).abs() <= bar.atr * 0.5 {
        out.push("SWING_BREAKOUT");
    }
    if near_level {
        out.push("SWING_PULLBACK");
    }
    if gap_follow {
        out.push("GAP_FOLLOW");
    }
    if bar.rvol >= 5.0 {
        out.push("EVENT_DRIVEN");
    }
    out
}

/// `GRADE_TYPES_MIN`.
pub const GRADE_TYPES_MIN: usize = 3;

/// The mean of `values` the way `statistics`-free legacy code takes it
/// (`sum(values) / len(values)`).
pub fn py_mean(values: &[f64]) -> f64 {
    py_sum(values.iter().copied()) / values.len() as f64
}
