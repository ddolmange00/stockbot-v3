//! Multiple-testing FDR control and the exact binomial upper tail — the Rust
//! port of `stockbot/learning/multiple_testing.py`.
//!
//! * [`binomial_sf_ge`] — `P(X ≥ k)` under `Binomial(n, p)`: the one-sided
//!   p-value of "these candidates hit more often than the baseline allows".
//! * [`bh_qvalues`] / [`bhy_qvalues`] — Benjamini–Hochberg and
//!   Benjamini–Yekutieli step-up q-values, aligned to the input order. Tags
//!   carried by one candidate are dependent, so BHY (valid under arbitrary
//!   dependence) is the default the tag-edge measurement uses.
//! * [`lgamma`] — CPython's own `math.lgamma` (the Lanczos sum CPython ships
//!   in `Modules/mathmodule.c`, not the C library's), so a log-pmf here is the
//!   same double the Python original computed.
//!
//! Pure: no I/O, no clock. Statistics are `f64` (`IMP-CODE-RULES.md` §3).

use crate::error::KernelError;
use crate::screen::pyf::py_sum;

const LANCZOS_N: usize = 13;
/// CPython's literal, kept verbatim (it parses to the same double as the truncated form).
#[allow(clippy::excessive_precision)]
const LANCZOS_G: f64 = 6.024_680_040_776_729_583_740_234_375;
#[allow(clippy::excessive_precision, clippy::unreadable_literal)]
const LANCZOS_NUM: [f64; LANCZOS_N] = [
    23531376880.410759688572007674451636754734846804940,
    42919803642.649098768957899047001988850926355848959,
    35711959237.355668049440185451547166705960488635843,
    17921034426.037209699919755754458931112671403265390,
    6039542586.3520280050642916443072979210699388420708,
    1439720407.3117216736632230727949123939715485786772,
    248874557.86205415651146038641322942321632125127801,
    31426415.585400194380614231628318205362874684987640,
    2876370.6289353724412254090516208496135991145378768,
    186056.26539522349504029498971604569928220784236328,
    8071.6720023658162106380029022722506138218516325024,
    210.82427775157934587250973392071336271166969580291,
    2.5066282746310002701649081771338373386264310793408,
];
const LANCZOS_DEN: [f64; LANCZOS_N] = [
    0.0,
    39_916_800.0,
    120_543_840.0,
    150_917_976.0,
    105_258_076.0,
    45_995_730.0,
    13_339_535.0,
    2_637_558.0,
    357_423.0,
    32_670.0,
    1_925.0,
    66.0,
    1.0,
];

fn lanczos_sum(x: f64) -> f64 {
    let mut num = 0.0;
    let mut den = 0.0;
    if x < 5.0 {
        for i in (0..LANCZOS_N).rev() {
            num = num * x + LANCZOS_NUM[i];
            den = den * x + LANCZOS_DEN[i];
        }
    } else {
        for i in 0..LANCZOS_N {
            num = num / x + LANCZOS_NUM[i];
            den = den / x + LANCZOS_DEN[i];
        }
    }
    num / den
}

/// `log Γ(x)` for `x > 0` exactly as CPython's `math.lgamma` computes it
/// (`m_lgamma`): `0` at 1 and 2, `-log x` below `1e-20`, otherwise the
/// Lanczos approximation with `g = 6.0246…`. Non-positive or non-finite
/// arguments return `+∞`/NaN instead of raising — every caller here passes a
/// positive count.
pub fn lgamma(x: f64) -> f64 {
    if !x.is_finite() {
        return if x.is_nan() { x } else { f64::INFINITY };
    }
    if x == x.floor() && x <= 2.0 {
        return if x <= 0.0 { f64::INFINITY } else { 0.0 };
    }
    let absx = x.abs();
    if absx < 1e-20 {
        return -absx.ln();
    }
    let mut r = lanczos_sum(absx).ln() - LANCZOS_G;
    r += (absx - 0.5) * ((absx + LANCZOS_G - 0.5).ln() - 1.0);
    if x < 0.0 {
        // The reflection branch is never reached by a count; CPython computes
        // it with `m_sinpi`. Refuse to guess rather than approximate.
        return f64::NAN;
    }
    r
}

/// Exact upper tail `P(X ≥ k)` for `X ~ Binomial(n, p)` (`binomial_sf_ge`).
///
/// Bounds: `k ≤ 0` → 1, `k > n` → 0; `p = 0` → 0 and `p = 1` → 1 once
/// `1 ≤ k ≤ n`. The tail is summed from `k` to `n` over log-pmfs, then
/// clamped to `[0, 1]`.
///
/// # Errors
///
/// [`KernelError::InvalidParameter`] when `p` is not a finite probability.
pub fn binomial_sf_ge(k: i64, n: i64, p: f64) -> Result<f64, KernelError> {
    if n < 0 {
        return Err(KernelError::InvalidParameter {
            name: "n",
            reason: format!("must be >= 0, got {n}"),
        });
    }
    if !(p.is_finite() && (0.0..=1.0).contains(&p)) {
        return Err(KernelError::InvalidParameter {
            name: "p",
            reason: format!("must be a probability in [0,1], got {p}"),
        });
    }
    if k <= 0 {
        return Ok(1.0);
    }
    if k > n {
        return Ok(0.0);
    }
    if p == 0.0 {
        return Ok(0.0);
    }
    if p == 1.0 {
        return Ok(1.0);
    }
    let logp = p.ln();
    let log1p = (-p).ln_1p();
    let log_nfact = lgamma((n + 1) as f64);
    let mut total = 0.0;
    for i in k..=n {
        let log_pmf = log_nfact - lgamma((i + 1) as f64) - lgamma((n - i + 1) as f64)
            + i as f64 * logp
            + (n - i) as f64 * log1p;
        total += log_pmf.exp();
    }
    Ok(total.clamp(0.0, 1.0))
}

fn harmonic(m: usize) -> f64 {
    py_sum((1..=m).map(|i| 1.0 / i as f64))
}

/// Step-up q-values scaled by `factor` (1 = BH, `c(m)` = BHY), aligned to the
/// input order: `q_(i) = min_{j ≥ i} min(1, factor · m / rank_j · p_(j))`.
fn step_up(pvalues: &[f64], factor: f64) -> Result<Vec<f64>, KernelError> {
    let m = pvalues.len();
    if m == 0 {
        return Ok(Vec::new());
    }
    if let Some(bad) = pvalues
        .iter()
        .find(|p| !(p.is_finite() && (0.0..=1.0).contains(*p)))
    {
        return Err(KernelError::InvalidParameter {
            name: "pvalues",
            reason: format!("must be finite in [0,1], got {bad}"),
        });
    }
    let mut order: Vec<usize> = (0..m).collect();
    // `sorted(range(m), key=p)`: stable ascending, so equal p keep input order.
    order.sort_by(|a, b| {
        pvalues[*a]
            .partial_cmp(&pvalues[*b])
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut q = vec![0.0; m];
    let mut running_min = 1.0_f64;
    for rank in (1..=m).rev() {
        let idx = order[rank - 1];
        let raw = factor * m as f64 / rank as f64 * pvalues[idx];
        let capped = if raw < 1.0 { raw } else { 1.0 };
        if capped < running_min {
            running_min = capped;
        }
        q[idx] = running_min;
    }
    Ok(q)
}

/// Benjamini–Hochberg q-values (independent / PRDS tests).
///
/// # Errors
///
/// [`KernelError::InvalidParameter`] for a p-value outside `[0, 1]`.
pub fn bh_qvalues(pvalues: &[f64]) -> Result<Vec<f64>, KernelError> {
    step_up(pvalues, 1.0)
}

/// Benjamini–Yekutieli q-values (valid under arbitrary dependence).
///
/// # Errors
///
/// [`KernelError::InvalidParameter`] for a p-value outside `[0, 1]`.
pub fn bhy_qvalues(pvalues: &[f64]) -> Result<Vec<f64>, KernelError> {
    if pvalues.is_empty() {
        return Ok(Vec::new());
    }
    step_up(pvalues, harmonic(pvalues.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lgamma_matches_log_factorials_at_small_integers() {
        assert_eq!(lgamma(1.0), 0.0);
        assert_eq!(lgamma(2.0), 0.0);
        let mut log_fact = 0.0_f64;
        for n in 2..30 {
            log_fact += (n as f64).ln();
            assert!((lgamma(n as f64 + 1.0) - log_fact).abs() < 1e-12 * log_fact.max(1.0));
        }
    }

    #[test]
    fn binomial_bounds() {
        assert_eq!(binomial_sf_ge(0, 5, 0.3).unwrap(), 1.0);
        assert_eq!(binomial_sf_ge(6, 5, 0.3).unwrap(), 0.0);
        assert_eq!(binomial_sf_ge(1, 5, 0.0).unwrap(), 0.0);
        assert_eq!(binomial_sf_ge(5, 5, 1.0).unwrap(), 1.0);
        assert!(binomial_sf_ge(1, 5, 1.5).is_err());
        assert!(binomial_sf_ge(1, 5, f64::NAN).is_err());
    }

    #[test]
    fn step_up_is_monotone_in_p_order() {
        let p = [0.05, 0.01, 0.2, 0.01, 1.0, 0.0];
        let q = bh_qvalues(&p).unwrap();
        let mut idx: Vec<usize> = (0..p.len()).collect();
        idx.sort_by(|a, b| p[*a].total_cmp(&p[*b]));
        for w in idx.windows(2) {
            assert!(q[w[0]] <= q[w[1]]);
        }
        assert!(bhy_qvalues(&[0.2, 1.2]).is_err());
    }
}
