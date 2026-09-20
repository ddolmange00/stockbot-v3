//! Numeric primitives shared by the quant kernels — the Rust port of
//! `stockbot/shared/quant/_numeric.py` plus the two `statistics` functions its
//! callers rely on (`fmean`, `stdev`).
//!
//! What Python had to check at runtime (`isinstance(x, (int, float))`, "a `bool`
//! is not a number") is a *type* guarantee here, so only the finiteness guards
//! survive the port. The polynomials, their evaluation order and the single
//! Halley refinement in [`norm_ppf`] are transcribed literally from the Python
//! source, because a reordered Horner step changes the last bits of every VaR
//! this crate reports.
//!
//! Float discipline (`plan/impl/IMP-CODE-RULES.md` §3): everything in this module
//! is a *statistic* — a quantile, a mean, a standard deviation — so `f64` is the
//! contract type. No price, quantity or money passes through here.
//!
//! Two numerical notes, both measured rather than assumed (2026-09-20):
//!
//! * [`fsum`] is CPython's `math.fsum` (Shewchuk exact expansion) transcribed,
//!   so [`fmean`] is **bit-identical** to `statistics.fmean`;
//! * [`erf`] is CPython's own series/continued-fraction `m_erf`, not the
//!   platform libm `erf` that `math.erf` calls on Windows. The two agree to
//!   ~1 ulp, which [`norm_ppf`]'s Halley step amplifies to at most
//!   `8.3e-14` *relative* (worst case near `p = 0.5`, where the absolute
//!   difference is `~3e-16`) over a 10^6-point sweep of `(0, 1)`. Parity
//!   fixtures therefore assert an explicit tolerance, as
//!   `plan/impl/IMP-20-KERNEL.md` Acceptance allows for `f64` statistics. The
//!   upside is that this port is platform-independent, which `math.erf` is not.

use crate::error::KernelError;

// ── finiteness guards ────────────────────────────────────────────────────────

/// Checks a return series the way `_check_returns` does: at least `min_n`
/// samples, every one of them finite.
///
/// Python returns `list(returns)`; here the caller already owns the slice, so
/// nothing is copied and the check is the whole contract.
///
/// # Errors
///
/// [`KernelError::InvalidParameter`] when the sample is smaller than `min_n`
/// (Python's `ValueError`), [`KernelError::NonFinite`] on a NaN/inf return.
pub fn check_returns(returns: &[f64], min_n: usize) -> Result<(), KernelError> {
    if returns.len() < min_n {
        return Err(KernelError::InvalidParameter {
            name: "returns",
            reason: format!("need >= {min_n} returns, got {}", returns.len()),
        });
    }
    check_all_finite(returns)
}

/// Refuses a NaN/inf anywhere in `values` (`_finite` over a sequence).
///
/// # Errors
///
/// [`KernelError::NonFinite`] naming `returns`, the field every caller in this
/// crate passes.
pub fn check_all_finite(values: &[f64]) -> Result<(), KernelError> {
    for v in values {
        if !v.is_finite() {
            return Err(KernelError::NonFinite("returns"));
        }
    }
    Ok(())
}

// ── exact summation (CPython `math.fsum`) ────────────────────────────────────

/// Correctly-rounded sum of `values` — Shewchuk's exact expansion, transcribed
/// from CPython's `math_fsum`.
///
/// Naive left-to-right addition drifts by one rounding per element, and
/// `statistics.fmean` (the Python original's mean) is defined as
/// `math.fsum(data) / n`. Reproducing the mean bit-for-bit therefore requires
/// reproducing the summation, not approximating it.
///
/// Inputs are expected finite — every caller in this crate validates first — and
/// a non-finite input simply propagates instead of raising, where CPython would
/// special-case it.
pub fn fsum(values: &[f64]) -> f64 {
    // Non-overlapping partial sums, smallest magnitude first.
    let mut partials: Vec<f64> = Vec::new();

    for &value in values {
        let mut x = value;
        let mut i = 0usize;
        let mut j = 0usize;
        while j < partials.len() {
            let mut y = partials[j];
            j += 1;
            if x.abs() < y.abs() {
                core::mem::swap(&mut x, &mut y);
            }
            let hi = x + y;
            let yr = hi - x;
            let lo = y - yr;
            if lo != 0.0 {
                partials[i] = lo;
                i += 1;
            }
            x = hi;
        }
        partials.truncate(i);
        partials.push(x);
    }

    // Sum the expansion from the top, stopping as soon as it becomes inexact.
    let mut n = partials.len();
    if n == 0 {
        return 0.0;
    }
    n -= 1;
    let mut hi = partials[n];
    let mut lo = 0.0f64;
    while n > 0 {
        let x = hi;
        n -= 1;
        let y = partials[n];
        hi = x + y;
        let yr = hi - x;
        lo = y - yr;
        if lo != 0.0 {
            break;
        }
    }
    // Half-even rounding has to see the rest of the expansion, or
    // `fsum([1e-16, 1, 1e16])` rounds the last digit the wrong way and the sum
    // stops being commutative.
    if n > 0 && ((lo < 0.0 && partials[n - 1] < 0.0) || (lo > 0.0 && partials[n - 1] > 0.0)) {
        let y = lo * 2.0;
        let x = hi + y;
        let yr = x - hi;
        if y == yr {
            hi = x;
        }
    }
    hi
}

/// Arithmetic mean via [`fsum`] — `statistics.fmean` parity.
///
/// # Errors
///
/// [`KernelError::InvalidParameter`] on an empty sample (Python's
/// `StatisticsError`), never a substituted `0`.
pub fn fmean(values: &[f64]) -> Result<f64, KernelError> {
    if values.is_empty() {
        return Err(KernelError::InvalidParameter {
            name: "values",
            reason: "fmean requires at least one data point".to_string(),
        });
    }
    Ok(fsum(values) / values.len() as f64)
}

/// Sample standard deviation (`ddof = 1`) — `statistics.stdev`'s estimator.
///
/// Python computes the sum of squared deviations in **exact rational**
/// arithmetic and rounds once; this is a two-pass float computation whose mean
/// and squared-deviation sums both go through [`fsum`]. Measured against
/// `statistics.stdev` over 2000 random samples of 30–60 points, the worst
/// relative difference was `2.2e-16` (one ulp), and the golden ramp fixture
/// matches bit-for-bit. Parity assertions use an explicit tolerance.
///
/// # Errors
///
/// [`KernelError::InvalidParameter`] on fewer than two points (Python's
/// `StatisticsError`).
pub fn stdev(values: &[f64]) -> Result<f64, KernelError> {
    let n = values.len();
    if n < 2 {
        return Err(KernelError::InvalidParameter {
            name: "values",
            reason: format!("stdev requires at least two data points, got {n}"),
        });
    }
    let mean = fsum(values) / n as f64;
    let squares: Vec<f64> = values
        .iter()
        .map(|&x| {
            let d = x - mean;
            d * d
        })
        .collect();
    Ok((fsum(&squares) / (n - 1) as f64).sqrt())
}

// ── error function (CPython `m_erf`) ─────────────────────────────────────────

/// Below this `|x|`, the Maclaurin series converges fast enough to use.
const ERF_SERIES_CUTOFF: f64 = 1.5;
/// Series terms, as in CPython.
const ERF_SERIES_TERMS: usize = 25;
/// Above this `|x|`, `erfc` underflows to zero in double precision.
const ERFC_CONTFRAC_CUTOFF: f64 = 30.0;
/// Continued-fraction terms, as in CPython.
const ERFC_CONTFRAC_TERMS: usize = 50;

/// `erf(x)` via the Maclaurin series `2x·exp(-x²)·Σ …` (CPython `m_erf_series`).
fn erf_series(x: f64) -> f64 {
    let x2 = x * x;
    let mut acc = 0.0f64;
    let mut fk = ERF_SERIES_TERMS as f64 + 0.5;
    for _ in 0..ERF_SERIES_TERMS {
        acc = 2.0 + x2 * acc / fk;
        fk -= 1.0;
    }
    acc * x * (-x2).exp() / core::f64::consts::PI.sqrt()
}

/// `erfc(x)` for `x > 0` via the continued fraction (CPython `m_erfc_contfrac`).
fn erfc_contfrac(x: f64) -> f64 {
    if x >= ERFC_CONTFRAC_CUTOFF {
        return 0.0;
    }
    let x2 = x * x;
    let mut a = 0.0f64;
    let mut da = 0.5f64;
    let (mut p, mut p_last) = (1.0f64, 0.0f64);
    let (mut q, mut q_last) = (da + x2, 1.0f64);
    for _ in 0..ERFC_CONTFRAC_TERMS {
        a += da;
        da += 2.0;
        let b = da + x2;
        let tp = p;
        p = b * p - a * p_last;
        p_last = tp;
        let tq = q;
        q = b * q - a * q_last;
        q_last = tq;
    }
    p / q * x * (-x2).exp() / core::f64::consts::PI.sqrt()
}

/// Error function `erf(x)`, the CPython fallback implementation.
///
/// See the module header for why this is not the platform `erf` and what the
/// measured difference is.
pub fn erf(x: f64) -> f64 {
    if x.is_nan() {
        return x;
    }
    let absx = x.abs();
    if absx < ERF_SERIES_CUTOFF {
        return erf_series(x);
    }
    let cf = erfc_contfrac(absx);
    if x > 0.0 { 1.0 - cf } else { cf - 1.0 }
}

// ── inverse standard normal CDF ──────────────────────────────────────────────

/// Peter Acklam's central-region numerator coefficients.
///
/// Transcribed digit for digit from the published table (and from the Python
/// original), so `A[3]` keeps a trailing zero that clippy reads as one digit
/// more than an `f64` can distinguish. The value is unchanged either way;
/// keeping the spelling is what makes a side-by-side diff against
/// `_numeric.py` readable.
#[allow(clippy::excessive_precision)]
const ACKLAM_A: [f64; 6] = [
    -3.969683028665376e+01,
    2.209460984245205e+02,
    -2.759285104469687e+02,
    1.383577518672690e+02,
    -3.066479806614716e+01,
    2.506628277459239e+00,
];
/// Acklam central-region denominator coefficients.
const ACKLAM_B: [f64; 5] = [
    -5.447609879822406e+01,
    1.615858368580409e+02,
    -1.556989798598866e+02,
    6.680131188771972e+01,
    -1.328068155288572e+01,
];
/// Acklam tail numerator coefficients.
const ACKLAM_C: [f64; 6] = [
    -7.784894002430293e-03,
    -3.223964580411365e-01,
    -2.400758277161838e+00,
    -2.549732539343734e+00,
    4.374664141464968e+00,
    2.938163982698783e+00,
];
/// Acklam tail denominator coefficients.
const ACKLAM_D: [f64; 4] = [
    7.784695709041462e-03,
    3.224671290700398e-01,
    2.445134137142996e+00,
    3.754408661907416e+00,
];
/// Boundary between the lower tail branch and the central branch.
const ACKLAM_P_LOW: f64 = 0.02425;
/// Boundary between the central branch and the upper tail branch.
const ACKLAM_P_HIGH: f64 = 1.0 - ACKLAM_P_LOW;
/// Above this `|x|`, `exp(x²/2)` overflows, so the Halley step is skipped —
/// Acklam alone is already ~1e-9 accurate out there.
const HALLEY_SKIP_ABOVE: f64 = 37.0;

/// Inverse standard normal CDF `Φ⁻¹(p)` — Acklam's rational approximation plus
/// one Halley refinement through [`erf`].
///
/// `p` is refused outside the **open** interval `(0, 1)`: the inverse CDF
/// diverges to `±∞` at the ends, and returning an infinity there would poison
/// the `sqrt`/`log` downstream instead of naming the caller's bug (the Python
/// original raises `ValueError` for the same reason).
///
/// # Errors
///
/// [`KernelError::NonFinite`] for a NaN/inf `p`, [`KernelError::InvalidParameter`]
/// for `p <= 0` or `p >= 1`.
pub fn norm_ppf(p: f64) -> Result<f64, KernelError> {
    if !p.is_finite() {
        return Err(KernelError::NonFinite("p"));
    }
    if p <= 0.0 || p >= 1.0 {
        return Err(KernelError::InvalidParameter {
            name: "p",
            reason: format!("p must be strictly in (0, 1), got {p}"),
        });
    }

    let mut x = if p < ACKLAM_P_LOW {
        let q = (-2.0 * p.ln()).sqrt();
        (((((ACKLAM_C[0] * q + ACKLAM_C[1]) * q + ACKLAM_C[2]) * q + ACKLAM_C[3]) * q
            + ACKLAM_C[4])
            * q
            + ACKLAM_C[5])
            / ((((ACKLAM_D[0] * q + ACKLAM_D[1]) * q + ACKLAM_D[2]) * q + ACKLAM_D[3]) * q + 1.0)
    } else if p <= ACKLAM_P_HIGH {
        let q = p - 0.5;
        let r = q * q;
        (((((ACKLAM_A[0] * r + ACKLAM_A[1]) * r + ACKLAM_A[2]) * r + ACKLAM_A[3]) * r
            + ACKLAM_A[4])
            * r
            + ACKLAM_A[5])
            * q
            / (((((ACKLAM_B[0] * r + ACKLAM_B[1]) * r + ACKLAM_B[2]) * r + ACKLAM_B[3]) * r
                + ACKLAM_B[4])
                * r
                + 1.0)
    } else {
        let q = (-2.0 * (-p).ln_1p()).sqrt();
        -((((((ACKLAM_C[0] * q + ACKLAM_C[1]) * q + ACKLAM_C[2]) * q + ACKLAM_C[3]) * q
            + ACKLAM_C[4])
            * q
            + ACKLAM_C[5])
            / ((((ACKLAM_D[0] * q + ACKLAM_D[1]) * q + ACKLAM_D[2]) * q + ACKLAM_D[3]) * q + 1.0))
    };

    // One Halley step on f(x) = Φ(x) - p, f'(x) = φ(x): drives |err| to ~1e-15.
    if x.abs() < HALLEY_SKIP_ABOVE {
        let e = 0.5 * (1.0 + erf(x / 2.0f64.sqrt())) - p;
        let u = e * (2.0 * core::f64::consts::PI).sqrt() * (x * x / 2.0).exp();
        x -= u / (1.0 + x * u / 2.0);
    }
    Ok(x)
}
