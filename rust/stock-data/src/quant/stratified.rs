//! Exact stratified 2×2 test — the Rust port of
//! `stockbot/learning/stratified_test.py`.
//!
//! Candidates that share a forward session share its market move, so their
//! outcomes are not independent draws and a pooled binomial overstates
//! significance. This test compares treatment (carries the tag) with control
//! (does not) **within** each stratum (one forward session) and combines the
//! strata exactly: under H0 (common odds ratio 1), conditional on the margins,
//! a stratum's treatment-hit count `a` is Hypergeometric(N, a+c, a+b), and the
//! one-sided p-value is `P(Σa ≥ Σa_obs)` over the convolution of the
//! informative strata.
//!
//! A stratum informs the test only when all four margins are positive; the
//! others are dropped **and counted by reason** (no treatment, no control, all
//! hit or all miss). Below `min_informative_strata` informative strata the
//! p-value is `None` — unidentifiable, not a negative result.
//!
//! Effect sizes: the Mantel–Haenszel risk difference over the informative
//! strata (its numerator is the test's own centred statistic, so its sign
//! agrees with a significant p) and the MH common odds ratio over all
//! non-empty strata. The pooled rates are descriptive only.
//!
//! Arithmetic order follows the Python original operation by operation, and
//! [`lgamma`](super::multiple_testing::lgamma) is CPython's, so the numbers
//! are the doubles the original computed.

use serde::Serialize;

use super::multiple_testing::lgamma;
use super::numeric::fsum;

/// The informative-strata floor below which no p-value is reported
/// (`DEFAULT_MIN_INFORMATIVE_STRATA`).
pub const DEFAULT_MIN_INFORMATIVE_STRATA: usize = 2;

/// One stratum: treatment hit, treatment miss, control hit, control miss.
pub type Stratum = (u64, u64, u64, u64);

/// The test's result (`StratifiedResult`).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct StratifiedResult {
    /// Non-empty strata supplied.
    pub n_strata: usize,
    /// Strata with all four margins positive.
    pub n_informative: usize,
    pub n_dropped_no_treatment: usize,
    pub n_dropped_no_control: usize,
    pub n_dropped_zero_variance: usize,
    pub treat_hits: u64,
    pub treat_n: u64,
    pub control_hits: u64,
    pub control_n: u64,
    /// Naive pooled rates over every non-empty stratum (descriptive).
    pub pooled_treat_rate: Option<f64>,
    pub pooled_control_rate: Option<f64>,
    /// Mantel–Haenszel risk difference over the informative strata.
    pub risk_diff_mh: Option<f64>,
    /// Mantel–Haenszel common odds ratio over the non-empty strata.
    pub odds_ratio_mh: Option<f64>,
    /// Exact one-sided conditional p (`None` below the floor).
    pub p_value: Option<f64>,
}

fn log_comb(n: u64, k: i64) -> f64 {
    if k < 0 || k as u64 > n {
        return f64::NEG_INFINITY;
    }
    let k = k as u64;
    lgamma((n + 1) as f64) - lgamma((k + 1) as f64) - lgamma((n - k + 1) as f64)
}

/// PMF of Hypergeometric(N = `big_n`, K = `hits`, n = `draws`) over its
/// support, as `(lowest k, probabilities ascending in k)`.
fn hypergeom_pmf(big_n: u64, hits: u64, draws: u64) -> (u64, Vec<f64>) {
    let lo = draws.saturating_sub(big_n - hits);
    let hi = draws.min(hits);
    let log_denom = log_comb(big_n, draws as i64);
    let pmf = (lo..=hi)
        .map(|k| {
            let log_p = log_comb(hits, k as i64) + log_comb(big_n - hits, draws as i64 - k as i64)
                - log_denom;
            log_p.exp()
        })
        .collect();
    (lo, pmf)
}

/// `P(T ≥ t_obs)` for `T` the sum of independent strata with the given PMFs.
fn exact_upper_tail(pmfs: &[(u64, Vec<f64>)], t_obs: u64) -> f64 {
    // dist[i] = P(T = base + i); the support stays contiguous.
    let mut base = 0_u64;
    let mut dist = vec![1.0_f64];
    for (lo, pmf) in pmfs {
        let mut next = vec![0.0_f64; dist.len() + pmf.len() - 1];
        for (t, pt) in dist.iter().enumerate() {
            for (k, pk) in pmf.iter().enumerate() {
                next[t + k] += pt * pk;
            }
        }
        base += lo;
        dist = next;
    }
    let tail: Vec<f64> = dist
        .iter()
        .enumerate()
        .filter(|(i, _)| base + *i as u64 >= t_obs)
        .map(|(_, p)| *p)
        .collect();
    fsum(&tail).clamp(0.0, 1.0)
}

fn mantel_haenszel_or(strata: &[Stratum]) -> Option<f64> {
    let mut num = 0.0;
    let mut den = 0.0;
    for &(a, b, c, d) in strata {
        let n = a + b + c + d;
        if n == 0 {
            continue;
        }
        num += (a * d) as f64 / n as f64;
        den += (b * c) as f64 / n as f64;
    }
    (den > 0.0).then(|| num / den)
}

/// The exact stratified 2×2 test over `strata` (`stratified_2x2_test`).
/// Empty strata are ignored; `min_informative_strata` is at least 1.
pub fn stratified_2x2_test(strata: &[Stratum], min_informative_strata: usize) -> StratifiedResult {
    let floor = min_informative_strata.max(1);
    let mut out = StratifiedResult {
        n_strata: 0,
        n_informative: 0,
        n_dropped_no_treatment: 0,
        n_dropped_no_control: 0,
        n_dropped_zero_variance: 0,
        treat_hits: 0,
        treat_n: 0,
        control_hits: 0,
        control_n: 0,
        pooled_treat_rate: None,
        pooled_control_rate: None,
        risk_diff_mh: None,
        odds_ratio_mh: None,
        p_value: None,
    };
    let mut rd_num = 0.0_f64;
    let mut rd_den = 0.0_f64;
    let mut t_obs = 0_u64;
    let mut pmfs = Vec::new();
    for &(a, b, c, d) in strata {
        let n = a + b + c + d;
        if n == 0 {
            continue;
        }
        out.n_strata += 1;
        out.treat_hits += a;
        out.treat_n += a + b;
        out.control_hits += c;
        out.control_n += c + d;
        let (row_treat, row_ctrl) = (a + b, c + d);
        let (col_hit, col_miss) = (a + c, b + d);
        if row_treat == 0 {
            out.n_dropped_no_treatment += 1;
            continue;
        }
        if row_ctrl == 0 {
            out.n_dropped_no_control += 1;
            continue;
        }
        if col_hit == 0 || col_miss == 0 {
            out.n_dropped_zero_variance += 1;
            continue;
        }
        out.n_informative += 1;
        let centred = (a * row_ctrl) as i128 - (c * row_treat) as i128;
        rd_num += centred as f64 / n as f64;
        rd_den += (row_treat * row_ctrl) as f64 / n as f64;
        t_obs += a;
        pmfs.push(hypergeom_pmf(n, col_hit, row_treat));
    }
    out.odds_ratio_mh = mantel_haenszel_or(strata);
    if out.n_informative >= floor {
        out.p_value = Some(exact_upper_tail(&pmfs, t_obs));
    }
    out.pooled_treat_rate = (out.treat_n > 0).then(|| out.treat_hits as f64 / out.treat_n as f64);
    out.pooled_control_rate =
        (out.control_n > 0).then(|| out.control_hits as f64 / out.control_n as f64);
    out.risk_diff_mh = (rd_den > 0.0).then(|| rd_num / rd_den);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drops_are_counted_by_reason() {
        let r = stratified_2x2_test(
            &[
                (3, 0, 0, 0),
                (0, 0, 2, 3),
                (1, 1, 0, 0),
                (2, 0, 3, 0),
                (0, 4, 0, 5),
                (0, 0, 0, 0),
            ],
            2,
        );
        assert_eq!(r.n_strata, 5);
        assert_eq!(r.n_informative, 0);
        assert_eq!(r.n_dropped_no_treatment, 1);
        assert_eq!(r.n_dropped_no_control, 2);
        assert_eq!(r.n_dropped_zero_variance, 2);
        assert_eq!(r.p_value, None);
        assert_eq!(r.risk_diff_mh, None);
    }

    #[test]
    fn a_single_stratum_is_fishers_one_sided_test() {
        // (2,1,1,3): P(a >= 2) under Hypergeometric(7, 3, 3).
        let r = stratified_2x2_test(&[(2, 1, 1, 3)], 1);
        let p = r.p_value.unwrap();
        // C(3,2)C(4,1)/C(7,3) + C(3,3)C(4,0)/C(7,3) = (12 + 1) / 35
        assert!((p - 13.0 / 35.0).abs() < 1e-12);
    }
}
