//! Diagonal (sloped) trendline support/resistance — the Rust port of
//! `stockbot/structure/trendline.py`.
//!
//! Every other level producer in the kernel is horizontal, so structures like a
//! rising channel floor or a post-spike pullback line had no coordinate at all.
//! This module raises a straight line through **same-side swing pivot pairs**
//! and keeps the valid ones:
//!
//! 1. pivots come from the shared causal detector
//!    ([`crate::structure::swings::detect_swings`]) — no second pivot rule;
//! 2. candidate lines are every same-side pivot pair (`O(P²)`, and `P` is small
//!    inside one lookback window);
//! 3. a line is valid when it has at least `min_touches` touches (a bar extreme
//!    within `tol = touch_tol_atr_mult × ATR` of the line) and is un-penetrated
//!    (the fraction of bars whose **close** left the line by more than `tol`
//!    stays at or below `max_penetration_frac`);
//! 4. the score is `touches / mean_distance × recency`, and only the top line
//!    per side survives;
//! 5. the level is the line's **as-of projection**: its value at `x = n`, one
//!    index past the last completed bar.
//!
//! Look-ahead safety: pivots, touches and penetrations are judged on completed
//! bars `[anchor, n-1]` only. The projection at `x = n` reads no data — it is
//! pure geometry.
//!
//! # Numeric contract
//!
//! Slope, score and distances are `f64` *statistics* — a regression-style line
//! has no place on the tick grid. Only the projected level becomes a [`Price`],
//! through an explicit [`TrendlineParams::price_round`], and its unrounded value
//! stays beside it as `value_stat` for parity.

use serde::{Deserialize, Serialize};
use stock_domain::numeric::{Fixed, Price, RoundMode};

use crate::bar::{Bar, check_series, scale_factor, to_f64};
use crate::error::KernelError;
use crate::indicators::AtrValue;
use crate::structure::swings::{SwingKind, SwingParams, detect_swings};

/// Engine-vote tag: at least one of support/resistance was produced.
pub const TRENDLINE_LEVEL_PRESENT: &str = "TRENDLINE_LEVEL_PRESENT";
/// Engine-vote tag: bars and swings exist but no line was valid.
pub const TRENDLINE_LEVEL_ABSENT: &str = "TRENDLINE_LEVEL_ABSENT";
/// Both tags, for a consumer that enumerates the vocabulary.
pub const TRENDLINE_LEVEL_TAGS: [&str; 2] = [TRENDLINE_LEVEL_PRESENT, TRENDLINE_LEVEL_ABSENT];

/// Floor on the ATR-normalized mean distance. A perfect fit (`dist = 0`) would
/// otherwise send the score to infinity; the floor keeps the ranking finite and
/// deterministic.
const MIN_DIST_FLOOR_ATR: f64 = 0.02;

/// `f64` bounds of the `i64` range, for the one float → tick conversion below.
const I64_MIN_F64: f64 = -9_223_372_036_854_775_808.0;
/// `i64::MAX + 1` is exactly representable in `f64`; the check is exclusive.
const I64_BOUND_F64: f64 = 9_223_372_036_854_775_808.0;

/// Which side of price a line is being fitted for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TrendlineSide {
    /// Fitted through swing lows; touches read bar lows, penetration is a close
    /// below the line.
    Support,
    /// Fitted through swing highs; touches read bar highs, penetration is a
    /// close above the line.
    Resistance,
}

/// Trendline thresholds — literature/open-source priors, to be corrected by
/// shadow performance rather than asserted.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TrendlineParams {
    /// Touch tolerance as an ATR multiple.
    pub touch_tol_atr_mult: f64,
    /// Search window: the most recent N completed bars.
    pub lookback_bars: usize,
    /// Minimum touches for a valid line (2 anchors + 1 confirmation).
    pub min_touches: u32,
    /// Maximum fraction of bars whose close left the line beyond `tol`.
    pub max_penetration_frac: f64,
    /// Below this many bars a trendline is undefined → honest `None`.
    pub min_bars: usize,
    /// Rounding applied to the as-of projection when it becomes a [`Price`].
    pub price_round: RoundMode,
}

impl Default for TrendlineParams {
    fn default() -> Self {
        TrendlineParams {
            touch_tol_atr_mult: 0.25,
            lookback_bars: 120,
            min_touches: 3,
            max_penetration_frac: 0.1,
            min_bars: 20,
            price_round: RoundMode::Nearest,
        }
    }
}

impl TrendlineParams {
    /// Refuses a parameter that would make the validity gate meaningless.
    ///
    /// `min_touches < 2` would accept the anchor pair itself as confirmation
    /// (the three-point rule needs at least one more bar), a non-finite or
    /// non-positive tolerance would silently reject or accept every bar, and a
    /// penetration fraction above 1.0 disables the un-penetrated gate entirely.
    pub fn validate(&self) -> Result<(), KernelError> {
        for (name, value) in [
            ("lookback_bars", self.lookback_bars),
            ("min_bars", self.min_bars),
        ] {
            if value < 1 {
                return Err(KernelError::InvalidParameter {
                    name: "TrendlineParams",
                    reason: format!("{name} must be >= 1, got {value}"),
                });
            }
        }
        if self.min_touches < 2 {
            return Err(KernelError::InvalidParameter {
                name: "TrendlineParams",
                reason: format!("min_touches must be >= 2, got {}", self.min_touches),
            });
        }
        for (name, value) in [
            ("touch_tol_atr_mult", self.touch_tol_atr_mult),
            ("max_penetration_frac", self.max_penetration_frac),
        ] {
            if !value.is_finite() || value <= 0.0 {
                return Err(KernelError::InvalidParameter {
                    name: "TrendlineParams",
                    reason: format!("{name} must be finite > 0, got {value}"),
                });
            }
        }
        if self.max_penetration_frac > 1.0 {
            return Err(KernelError::InvalidParameter {
                name: "TrendlineParams",
                reason: format!(
                    "max_penetration_frac must be <= 1.0, got {}",
                    self.max_penetration_frac
                ),
            });
        }
        Ok(())
    }
}

/// One valid trendline: its as-of projection plus the geometry that justifies it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TrendlineFit {
    /// As-of projection (`x = n`) on the tick grid.
    pub value: Price,
    /// Unrounded projection in price units — the parity coordinate.
    pub value_stat: f64,
    /// Slope in price units per bar (positive = rising).
    pub slope: f64,
    /// Line value at window index 0, i.e. `price_anchor - slope × idx_anchor`.
    ///
    /// Derived diagnostic with no Python counterpart: together with `slope` it
    /// reproduces the line at any index without carrying the anchor pair.
    pub intercept: f64,
    /// Bars whose extreme fell within `tol` of the line, over `[anchor, n-1]`.
    pub touches: u32,
    /// Bars since the last touch (`0` = the last completed bar touched).
    pub age_bars: u32,
    /// `touches / mean_distance × recency` — why this line was chosen.
    pub score: f64,
}

/// Valid support/resistance trendlines relative to the current price.
///
/// `support_fit`/`resistance_fit` are the diagnostic geometry; only the scalar
/// levels flow on to `KeyLevels`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TrendlineResult {
    /// Valid support line below price, if any.
    pub support: Option<Price>,
    /// Valid resistance line above price, if any.
    pub resistance: Option<Price>,
    /// Geometry behind `support`.
    pub support_fit: Option<TrendlineFit>,
    /// Geometry behind `resistance`.
    pub resistance_fit: Option<TrendlineFit>,
}

/// A candidate line before it is turned into a [`TrendlineFit`].
///
/// The projection stays an `f64` until one candidate has won, so rounding
/// happens once and cannot influence the ranking.
#[derive(Clone, Copy, Debug)]
struct Candidate {
    value_stat: f64,
    slope: f64,
    intercept: f64,
    touches: u32,
    age_bars: i64,
    score: f64,
    anchor_idx: usize,
}

impl Candidate {
    /// Deterministic ranking: score, then the most recent touch, then the
    /// steeper slope, then the later anchor. Total, so even a float tie has one
    /// winner.
    fn beats(&self, other: &Candidate) -> bool {
        self.score
            .total_cmp(&other.score)
            .then_with(|| other.age_bars.cmp(&self.age_bars))
            .then_with(|| self.slope.total_cmp(&other.slope))
            .then_with(|| self.anchor_idx.cmp(&other.anchor_idx))
            == core::cmp::Ordering::Greater
    }
}

/// Converts a price-unit `f64` onto the tick grid of `scale`.
fn round_price(value: f64, scale: u8, mode: RoundMode) -> Result<Price, KernelError> {
    let scaled = value * scale_factor(scale);
    if !scaled.is_finite() {
        return Err(KernelError::NonFinite("trendline projection"));
    }
    let rounded = match mode {
        RoundMode::Down => scaled.floor(),
        RoundMode::Up => scaled.ceil(),
        RoundMode::Nearest => scaled.round(),
    };
    if !(I64_MIN_F64..I64_BOUND_F64).contains(&rounded) {
        return Err(KernelError::Overflow);
    }
    Fixed::new(rounded as i64, scale).map_err(KernelError::from)
}

/// The window-wide facts every candidate line is judged against.
#[derive(Clone, Copy, Debug)]
struct FitContext {
    /// Touch tolerance in price units (`touch_tol_atr_mult × ATR`).
    tol: f64,
    /// The ATR statistic that normalizes the mean distance.
    atr_stat: f64,
    /// Number of completed bars in the window; the projection is read at `n`.
    n: usize,
    /// Current price in the float domain, for the direction-coherence gate.
    price_f: f64,
}

/// Evaluates every same-side pivot pair and returns the single best valid line.
///
/// Validity is `touches >= min_touches` **and** penetration within budget **and**
/// direction coherence: a support projection must land below the current price
/// and a resistance projection above it. Without that last gate the highest
/// score could be a line price has already broken, which is no longer support or
/// resistance at all.
fn best_fit(
    bars: &[Bar],
    pivots: &[(usize, Price)],
    side: TrendlineSide,
    ctx: FitContext,
    params: &TrendlineParams,
) -> Option<Candidate> {
    let is_support = side == TrendlineSide::Support;
    let FitContext {
        tol,
        atr_stat,
        n,
        price_f,
    } = ctx;
    let mut best: Option<Candidate> = None;

    for (a, &(idx_a, price_a)) in pivots.iter().enumerate() {
        let anchor = to_f64(price_a);
        for &(idx_b, price_b) in &pivots[a + 1..] {
            if idx_b == idx_a {
                continue; // guard: an equal index pair has no slope
            }
            let slope = (to_f64(price_b) - anchor) / (idx_b as f64 - idx_a as f64);

            let mut touches: u32 = 0;
            let mut penetrations: u32 = 0;
            let mut dist_sum = 0.0f64;
            let mut last_touch_idx: i64 = -1;
            // The window is exactly `n` bars, so skipping to the anchor walks
            // the same span the Python `range(idx_a, n)` does.
            for (k, bar) in bars.iter().enumerate().skip(idx_a) {
                let line = anchor + slope * (k - idx_a) as f64;
                if line <= 0.0 {
                    continue;
                }
                let extreme = if is_support {
                    to_f64(bar.low())
                } else {
                    to_f64(bar.high())
                };
                let d = (extreme - line).abs();
                if d <= tol {
                    touches = touches.saturating_add(1);
                    dist_sum += d;
                    if k as i64 > last_touch_idx {
                        last_touch_idx = k as i64;
                    }
                }
                let close = to_f64(bar.close());
                let penetrated = if is_support {
                    close < line - tol
                } else {
                    close > line + tol
                };
                if penetrated {
                    penetrations = penetrations.saturating_add(1);
                }
            }

            // `idx_a` is a pivot index inside the window, so the span is never
            // empty and the fraction below never divides by zero.
            let span_len = n - idx_a;
            if touches < params.min_touches {
                continue;
            }
            if f64::from(penetrations) / span_len as f64 > params.max_penetration_frac {
                continue;
            }
            let value_stat = anchor + slope * (n - idx_a) as f64;
            if !value_stat.is_finite() || value_stat <= 0.0 {
                continue;
            }
            if (is_support && value_stat >= price_f) || (!is_support && value_stat <= price_f) {
                continue;
            }
            let mean_dist_norm =
                ((dist_sum / f64::from(touches)) / atr_stat).max(MIN_DIST_FLOOR_ATR);
            let recency = (last_touch_idx + 1) as f64 / n as f64;
            let candidate = Candidate {
                value_stat,
                slope,
                intercept: anchor - slope * idx_a as f64,
                touches,
                age_bars: (n as i64 - 1) - last_touch_idx,
                score: f64::from(touches) / mean_dist_norm * recency,
                anchor_idx: idx_a,
            };
            if best.is_none_or(|current| candidate.beats(&current)) {
                best = Some(candidate);
            }
        }
    }
    best
}

/// Turns the winning candidate into a [`TrendlineFit`] on the tick grid.
fn finish(
    candidate: Option<Candidate>,
    scale: u8,
    mode: RoundMode,
) -> Result<Option<TrendlineFit>, KernelError> {
    let Some(c) = candidate else {
        return Ok(None);
    };
    Ok(Some(TrendlineFit {
        value: round_price(c.value_stat, scale, mode)?,
        value_stat: c.value_stat,
        slope: c.slope,
        intercept: c.intercept,
        touches: c.touches,
        // `last_touch_idx <= n - 1` whenever there is a touch, so the age is
        // non-negative by construction.
        age_bars: u32::try_from(c.age_bars).map_err(|_| KernelError::Overflow)?,
        score: c.score,
    }))
}

/// Diagonal support/resistance trendlines from completed daily bars
/// (oldest first).
///
/// `Ok(None)` = **not evaluated**: `price` is unusable, or the window is shorter
/// than `min_bars`. `Ok(Some(TrendlineResult { support: None, resistance: None,
/// .. }))` = **absent**: bars and swings exist but no line was valid — an honest
/// result, not a fabricated level. One side may be present and the other absent.
///
/// `Err` = malformed input: bars out of order, mixed scales, or a non-positive
/// price on a bar. The Python original folds that case into its `None`; this
/// crate keeps "insufficient data" and "malformed input" apart, so corrupt bars
/// surface instead of looking like a quiet market.
pub fn compute_trendlines(
    daily_bars: &[Bar],
    price: Price,
    atr: AtrValue,
    params: Option<&TrendlineParams>,
) -> Result<Option<TrendlineResult>, KernelError> {
    let p = params.copied().unwrap_or_default();
    p.validate()?;
    check_series(daily_bars)?;

    let Some(first) = daily_bars.first() else {
        return Ok(None); // no bars at all is below any `min_bars`
    };
    let scale = first.price_scale();
    if price.scale() != scale {
        return Err(KernelError::MixedScale {
            left: scale,
            right: price.scale(),
        });
    }
    if atr.price_scale() != scale {
        return Err(KernelError::MixedScale {
            left: scale,
            right: atr.price_scale(),
        });
    }
    // `Bar::new` already pins `low <= min(open, close)` and `high >= max(open,
    // close)` with a non-negative volume, so a positive low is all that is left
    // of the Python `bars_finite_valid` contract.
    for bar in daily_bars {
        if bar.low().raw() <= 0 {
            return Err(KernelError::InvalidBar(format!(
                "non-positive low {} at ts {}",
                bar.low().raw(),
                bar.ts_ns()
            )));
        }
    }
    if price.raw() <= 0 {
        return Ok(None);
    }

    let window = if daily_bars.len() > p.lookback_bars {
        &daily_bars[daily_bars.len() - p.lookback_bars..]
    } else {
        daily_bars
    };
    let n = window.len();
    if n < p.min_bars {
        return Ok(None); // a trendline is undefined here
    }

    let swings = detect_swings(window, &SwingParams::default(), None)?;
    let lows: Vec<(usize, Price)> = swings
        .iter()
        .filter(|s| s.kind == SwingKind::Low)
        .map(|s| (s.idx, s.price))
        .collect();
    let highs: Vec<(usize, Price)> = swings
        .iter()
        .filter(|s| s.kind == SwingKind::High)
        .map(|s| (s.idx, s.price))
        .collect();
    let ctx = FitContext {
        tol: p.touch_tol_atr_mult * atr.stat(),
        atr_stat: atr.stat(),
        n,
        price_f: to_f64(price),
    };

    let support_fit = finish(
        best_fit(window, &lows, TrendlineSide::Support, ctx, &p),
        scale,
        p.price_round,
    )?;
    let resistance_fit = finish(
        best_fit(window, &highs, TrendlineSide::Resistance, ctx, &p),
        scale,
        p.price_round,
    )?;

    Ok(Some(TrendlineResult {
        support: support_fit.map(|f| f.value),
        resistance: resistance_fit.map(|f| f.value),
        support_fit,
        resistance_fit,
    }))
}
