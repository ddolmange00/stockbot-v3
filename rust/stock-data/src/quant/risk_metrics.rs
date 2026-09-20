//! Tail-risk and drawdown measurement — the Rust port of
//! `stockbot/shared/quant/risk_metrics.py`.
//!
//! These are **measurement** primitives. Sharpe and win-rate describe the middle
//! of a distribution; VaR, CVaR and max-drawdown describe the left tail and the
//! worst peak-to-trough path, which is what actually empties an account. The
//! estimators, their sign conventions and the 30-observation floor are carried
//! over unchanged:
//!
//! * **VaR(α)** — historical: `-(α-quantile)` of the sample, linear-interpolated
//!   (numpy `percentile` type-7 parity); parametric: `-μ + z_{1-α}·σ`. Reported
//!   as a positive loss magnitude, and a *negative* VaR is returned as-is — a
//!   sample whose α-quantile is a gain has no loss to report and faking one
//!   would be dishonest.
//! * **CVaR(α)** — Rockafellar-Uryasev expected shortfall, the mean loss beyond
//!   VaR; `>= VaR` by construction.
//! * **max_drawdown** — deepest peak-to-trough decline of an equity curve, as a
//!   non-negative fraction.
//! * **drawdown_throttle** — the Bridgewater de-risk multiplier.
//!
//! [`drawdown_throttle`] has **no authority** on any live path (STR-22: the
//! throttle's power to block was removed; it is displayed and measured only).
//! This module ports the arithmetic and decides nothing — whether a size is
//! actually scaled is the caller's contract, not this function's.
//!
//! Float discipline: every output here is a *statistic* (a fraction, a multiple,
//! a ratio) and so is `f64`. The one place a price enters,
//! [`unrealized_r_multiple`], takes integer-tick [`Price`] values and divides
//! their exact raw differences — see that function for the one intentional
//! numerical improvement over Python.

use serde::Serialize;
use stock_domain::numeric::Price;

use crate::error::KernelError;
use crate::quant::numeric::{check_all_finite, erf, fmean, norm_ppf, stdev};

/// Minimum sample size for a tail estimate. Below this the α-tail has too few
/// points to mean, so the estimators return `Ok(None)` rather than a fabricated
/// number. Same floor as the Python original (and V2 before it).
pub const MIN_TAIL_OBS: usize = 30;

/// Which estimator [`value_at_risk`] / [`conditional_value_at_risk`] use.
///
/// Python passes the strings `"historical"` / `"parametric"` and raises on
/// anything else; here the refusal is a compile error instead.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize)]
pub enum VarMethod {
    /// Empirical quantile of the sample. The default — markets are fat-tailed.
    Historical,
    /// Gaussian closed form. Only honest when the tail really is normal.
    Parametric,
}

impl VarMethod {
    /// Every variant, in declaration order.
    pub const ALL: [VarMethod; 2] = [VarMethod::Historical, VarMethod::Parametric];

    /// Stable contract string — the same word the Python keyword takes.
    pub const fn code(self) -> &'static str {
        match self {
            VarMethod::Historical => "historical",
            VarMethod::Parametric => "parametric",
        }
    }
}

// ── quantile / density helpers ───────────────────────────────────────────────

/// Linear-interpolation percentile (numpy `'linear'` / type-7) at fraction `q`.
///
/// `sorted_vals` must be ascending; `q = 0` is the minimum, `q = 1` the maximum.
/// This reproduces `np.percentile` so the historical VaR matches the V2 numbers
/// without numpy.
///
/// # Errors
///
/// [`KernelError::InvalidParameter`] on an empty sample or a `q` outside
/// `[0, 1]`. Python leaves both cases to an `IndexError`/silent wrap-around
/// because only checked call sites reach it; refusing here is the deliberate
/// difference, since a negative index in Rust would panic.
pub fn percentile_linear(sorted_vals: &[f64], q: f64) -> Result<f64, KernelError> {
    let n = sorted_vals.len();
    if n == 0 {
        return Err(KernelError::InvalidParameter {
            name: "sorted_vals",
            reason: "percentile of an empty sample is undefined".to_string(),
        });
    }
    if !(q.is_finite() && (0.0..=1.0).contains(&q)) {
        return Err(KernelError::InvalidParameter {
            name: "q",
            reason: format!("q must be in [0, 1], got {q}"),
        });
    }
    if n == 1 {
        return Ok(sorted_vals[0]);
    }
    let pos = q * (n - 1) as f64;
    let lo = pos.floor();
    let hi = pos.ceil();
    if lo == hi {
        return Ok(sorted_vals[pos as usize]);
    }
    let frac = pos - lo;
    Ok(sorted_vals[lo as usize] * (1.0 - frac) + sorted_vals[hi as usize] * frac)
}

/// Standard normal PDF `φ(x)`.
pub fn norm_pdf(x: f64) -> f64 {
    (-0.5 * x * x).exp() / (2.0 * core::f64::consts::PI).sqrt()
}

/// Standard normal CDF `Φ(x)`, through the same [`erf`] the inverse uses.
///
/// Not present in the Python module; exposed because a caller that has a
/// `norm_ppf` almost always needs the forward direction too, and a second copy
/// of `0.5 * (1 + erf(x / √2))` elsewhere would be the data-source fork this
/// port exists to prevent.
pub fn norm_cdf(x: f64) -> f64 {
    0.5 * (1.0 + erf(x / 2.0f64.sqrt()))
}

// ── per-position unrealized R multiple ───────────────────────────────────────

/// Unrealized P&L as an R multiple for a long: `(current - entry) / (entry - stop)`.
///
/// `entry - stop` is the per-share risk the position was sized against, so
/// `stop` must be the **initial** stop that set the 1R budget, not a trailed one.
/// Python takes that risk as a third float argument (`per_share_risk`); here the
/// two prices that define it are the arguments, because a `Price` cannot be
/// combined with a loose `f64` risk without inventing a scale for it.
///
/// `Ok(None)` when the per-share risk is not positive — an honest blank, never a
/// fabricated `0` (Python returns `None` for the same case). The non-finite
/// guards Python needs are gone: an integer-tick price cannot be NaN.
///
/// For the favourable/adverse excursion (MFE/MAE) the caller passes the high or
/// low water mark as `current` and applies its own sign floor, exactly as in
/// Python.
///
/// **Intentionally more exact than Python.** The raw tick differences are
/// subtracted as integers and only the final ratio is a float, so
/// `entry = 120.00, stop = 117.50, current = 123.45` gives exactly `1.38` here,
/// where Python's `(123.45 - 120.0) / 2.5` gives `1.3800000000000012`. The
/// binary-float residue is the error, not the fix — the same call the cost
/// kernel makes.
///
/// # Errors
///
/// [`KernelError::MixedScale`] when the three prices are not on one tick grid,
/// [`KernelError::Overflow`] if a tick difference leaves `i64`.
pub fn unrealized_r_multiple(
    entry: Price,
    stop: Price,
    current: Price,
) -> Result<Option<f64>, KernelError> {
    let scale = entry.scale();
    for p in [stop, current] {
        if p.scale() != scale {
            return Err(KernelError::MixedScale {
                left: scale,
                right: p.scale(),
            });
        }
    }
    let risk = entry
        .raw()
        .checked_sub(stop.raw())
        .ok_or(KernelError::Overflow)?;
    if risk <= 0 {
        return Ok(None);
    }
    let gain = current
        .raw()
        .checked_sub(entry.raw())
        .ok_or(KernelError::Overflow)?;
    Ok(Some(gain as f64 / risk as f64))
}

// ── VaR / CVaR ───────────────────────────────────────────────────────────────

/// Shared entry checks for both tail estimators, in the Python order: `alpha`
/// first, then the sample-size floor, then finiteness.
fn tail_preflight(returns: &[f64], alpha: f64) -> Result<bool, KernelError> {
    if !(alpha.is_finite() && 0.0 < alpha && alpha < 1.0) {
        return Err(KernelError::InvalidParameter {
            name: "alpha",
            reason: format!("alpha must be in (0, 1), got {alpha}"),
        });
    }
    if returns.len() < MIN_TAIL_OBS {
        return Ok(false);
    }
    check_all_finite(returns)?;
    Ok(true)
}

/// Ascending copy of `returns`. Every element is finite by the time this runs,
/// so `total_cmp` is an ordinary ascending sort.
fn sorted_ascending(returns: &[f64]) -> Vec<f64> {
    let mut svals = returns.to_vec();
    svals.sort_by(f64::total_cmp);
    svals
}

/// Value-at-Risk at tail probability `alpha`, as a **positive loss magnitude**.
///
/// `alpha` is the tail probability, so a 95%-confidence VaR is `alpha = 0.05`.
/// `returns` are per-period signed fractions (`0.01` = +1%). A `3%` VaR comes
/// back as `0.03`.
///
/// `Ok(None)` when the sample is below [`MIN_TAIL_OBS`], or — parametric only —
/// when the sample deviation is not positive and finite (no dispersion to scale
/// the quantile by). Neither becomes `0`.
///
/// # Errors
///
/// [`KernelError::InvalidParameter`] for an `alpha` outside `(0, 1)`,
/// [`KernelError::NonFinite`] for a NaN/inf return.
pub fn value_at_risk(
    returns: &[f64],
    alpha: f64,
    method: VarMethod,
) -> Result<Option<f64>, KernelError> {
    if !tail_preflight(returns, alpha)? {
        return Ok(None);
    }
    match method {
        VarMethod::Historical => {
            let svals = sorted_ascending(returns);
            let q = percentile_linear(&svals, alpha)?;
            Ok(Some(-q))
        }
        VarMethod::Parametric => {
            let mean = fmean(returns)?;
            let sd = stdev(returns)?;
            if !(sd.is_finite() && sd > 0.0) {
                return Ok(None);
            }
            let z = norm_ppf(1.0 - alpha)?;
            Ok(Some(-mean + z * sd))
        }
    }
}

/// Conditional VaR (expected shortfall) at tail probability `alpha`, as a
/// **positive loss magnitude**.
///
/// The mean loss inside the worst-`alpha` tail, so `CVaR >= VaR` always. The
/// historical branch falls back to VaR when the tail set comes out empty, which
/// only happens on degenerate ties at the threshold (Python parity).
///
/// `Ok(None)` on the same two conditions as [`value_at_risk`].
///
/// # Errors
///
/// Same as [`value_at_risk`].
pub fn conditional_value_at_risk(
    returns: &[f64],
    alpha: f64,
    method: VarMethod,
) -> Result<Option<f64>, KernelError> {
    if !tail_preflight(returns, alpha)? {
        return Ok(None);
    }
    match method {
        VarMethod::Historical => {
            let svals = sorted_ascending(returns);
            let threshold = percentile_linear(&svals, alpha)?;
            let tail: Vec<f64> = svals.iter().copied().filter(|&r| r <= threshold).collect();
            if tail.is_empty() {
                return Ok(Some(-threshold));
            }
            Ok(Some(-fmean(&tail)?))
        }
        VarMethod::Parametric => {
            let mean = fmean(returns)?;
            let sd = stdev(returns)?;
            if !(sd.is_finite() && sd > 0.0) {
                return Ok(None);
            }
            let z = norm_ppf(1.0 - alpha)?;
            Ok(Some(-mean + sd * norm_pdf(z) / alpha))
        }
    }
}

// ── drawdown ─────────────────────────────────────────────────────────────────

/// Compounds a per-period return series into a cumulative equity curve.
///
/// `equity[t] = start · Π_{i<=t} (1 + r_i)`. With `include_start = false` the
/// output is the same length as `returns` (element `t` is the equity *after*
/// period `t`); with `include_start = true` the `start` origin is prepended, so
/// a first-period loss is measured against initial capital instead of silently
/// becoming the running peak.
///
/// # Errors
///
/// [`KernelError::NonFinite`] for a NaN/inf return or `start`,
/// [`KernelError::InvalidParameter`] for a return `<= -1` (a -100% period zeroes
/// or flips the curve — a caller bug, not a result).
///
/// The `start` guard is the one check Python does not make: there a non-finite
/// `start` quietly produces a NaN curve that only `max_drawdown` later refuses,
/// and propagating a NaN is exactly what `.claude/rules/principles.md` §D bans.
pub fn returns_to_equity(
    returns: &[f64],
    start: f64,
    include_start: bool,
) -> Result<Vec<f64>, KernelError> {
    if !start.is_finite() {
        return Err(KernelError::NonFinite("start"));
    }
    let mut out: Vec<f64> = if include_start {
        vec![start]
    } else {
        Vec::new()
    };
    let mut eq = start;
    for &r in returns {
        if !r.is_finite() {
            return Err(KernelError::NonFinite("returns"));
        }
        if r <= -1.0 {
            return Err(KernelError::InvalidParameter {
                name: "returns",
                reason: format!("return <= -100% wipes the curve, got {r}"),
            });
        }
        eq *= 1.0 + r;
        out.push(eq);
    }
    Ok(out)
}

/// Deepest peak-to-trough decline of an equity curve, as a non-negative
/// fraction.
///
/// `equity_curve` is an absolute level series — run [`returns_to_equity`] first
/// if you hold returns. A monotonically rising curve and an empty curve both
/// measure no drawdown.
///
/// Python returns `-0.0` for "no drawdown" (it negates a `0.0` accumulator) and
/// `0.0` for an empty curve; both are carried over literally, since `-0.0 == 0.0`
/// for every caller but a sign-bit inspection.
///
/// # Errors
///
/// [`KernelError::InvalidParameter`] on a non-finite or non-positive level — a
/// peak of `0` has no defined percentage decline.
pub fn max_drawdown(equity_curve: &[f64]) -> Result<f64, KernelError> {
    let Some(&first) = equity_curve.first() else {
        return Ok(0.0);
    };
    for &v in equity_curve {
        if !(v.is_finite() && v > 0.0) {
            return Err(KernelError::InvalidParameter {
                name: "equity_curve",
                reason: format!("equity levels must be finite > 0, got {v}"),
            });
        }
    }
    let mut peak = first;
    let mut worst = 0.0f64;
    for &v in equity_curve {
        if v > peak {
            peak = v;
        }
        let dd = (v - peak) / peak; // <= 0
        if dd < worst {
            worst = dd;
        }
    }
    Ok(-worst)
}

// ── Bridgewater de-risk throttle ─────────────────────────────────────────────

/// Named drawdown bucket reported by [`drawdown_throttle`].
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize)]
pub enum ThrottleRegime {
    /// At or above -5% of the peak.
    Normal,
    /// Deeper than -5%, down to -10%.
    Caution,
    /// Deeper than -10%, down to -15%.
    Half,
    /// Deeper than -15%, down to -20%.
    Quarter,
    /// Deeper than -20%.
    Stop,
}

impl ThrottleRegime {
    /// Every variant, in declaration order (deepening drawdown).
    pub const ALL: [ThrottleRegime; 5] = [
        ThrottleRegime::Normal,
        ThrottleRegime::Caution,
        ThrottleRegime::Half,
        ThrottleRegime::Quarter,
        ThrottleRegime::Stop,
    ];

    /// Stable contract string — the exact word the Python `regime` field holds.
    pub const fn code(self) -> &'static str {
        match self {
            ThrottleRegime::Normal => "normal",
            ThrottleRegime::Caution => "caution",
            ThrottleRegime::Half => "half",
            ThrottleRegime::Quarter => "quarter",
            ThrottleRegime::Stop => "stop",
        }
    }
}

/// `(inclusive drawdown floor, multiplier, regime)`, evaluated top-down: the
/// first floor the signed drawdown is `>=` wins. Thresholds are verbatim from
/// the Python table, which is itself verbatim from V2 `_DD_LEVELS`.
pub const THROTTLE_LEVELS: [(f64, f64, ThrottleRegime); 4] = [
    (-0.05, 1.00, ThrottleRegime::Normal),
    (-0.10, 0.70, ThrottleRegime::Caution),
    (-0.15, 0.50, ThrottleRegime::Half),
    (-0.20, 0.25, ThrottleRegime::Quarter),
];

/// Multiplier below every declared floor — new risk stops.
pub const THROTTLE_STOP_MULTIPLIER: f64 = 0.0;

/// Result of [`drawdown_throttle`]: a size multiplier and the bucket that
/// produced it.
#[derive(Copy, Clone, Debug, PartialEq, Serialize)]
pub struct ThrottleState {
    multiplier: f64,
    regime: ThrottleRegime,
}

impl ThrottleState {
    /// Size scaler in `[0, 1]`.
    pub const fn multiplier(&self) -> f64 {
        self.multiplier
    }

    /// Bucket the drawdown fell into.
    pub const fn regime(&self) -> ThrottleRegime {
        self.regime
    }
}

/// Bridgewater de-risk multiplier from a **signed** drawdown fraction.
///
/// Pass the signed value: `-0.07` means 7% below the peak. A magnitude from
/// [`max_drawdown`] (non-negative) must be negated first. At or above the peak →
/// `1.0`; below -20% → `0.0`. The map is monotonic non-increasing in drawdown
/// depth. A non-finite input maps to `1.0 / normal`, as in Python — this is a
/// display scaler, not a gate, so refusing would be louder than the value is
/// worth.
///
/// **No authority (STR-22).** The throttle's power to block entries was removed;
/// this function reports the multiplier and nothing in this crate applies it.
pub fn drawdown_throttle(dd_pct: f64) -> ThrottleState {
    if !dd_pct.is_finite() {
        return ThrottleState {
            multiplier: 1.0,
            regime: ThrottleRegime::Normal,
        };
    }
    for (floor_inclusive, multiplier, regime) in THROTTLE_LEVELS {
        if dd_pct >= floor_inclusive {
            return ThrottleState { multiplier, regime };
        }
    }
    ThrottleState {
        multiplier: THROTTLE_STOP_MULTIPLIER,
        regime: ThrottleRegime::Stop,
    }
}
