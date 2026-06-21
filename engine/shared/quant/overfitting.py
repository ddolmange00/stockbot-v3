"""Backtest overfitting-control statistics — Deflated Sharpe Ratio + PBO (López de Prado).

Why V3 needs this (the "백테스트 DSR/PBO" V2-migration gate): V3's measure-then-weight
discipline (§G) compares many candidate-selection configs (each soft tag as a filter, a
top-K config, a baseline) on the SAME forward data. When you try N configs and keep the best
Sharpe, that maximum is inflated by multiple testing — a config can look profitable on noise
alone. Two complementary defenses, both pure-math here, both consumed by the strategy-comparison
driver (``backtest_overfitting_runner``) so they are NOT dangling (원칙 D):

  - **Deflated Sharpe Ratio (DSR)** — Bailey & López de Prado (2014), "The Deflated Sharpe Ratio:
    Correcting for Selection Bias, Backtest Overfitting and Non-Normality". DSR = the Probabilistic
    Sharpe Ratio (PSR) of the BEST config, but benchmarked against the *expected maximum* Sharpe
    under the null of zero true skill across N trials (``expected_max_sharpe``), and adjusting for
    the return distribution's skew/kurtosis. Significant if DSR > 0.95.
  - **Probability of Backtest Overfitting (PBO)** — Bailey, Borwein, López de Prado, Zhu (2017),
    "The Probability of Backtest Overfitting" (J. Computational Finance), via Combinatorially
    Symmetric Cross-Validation (CSCV). PBO = the fraction of train/test splits in which the config
    that was best in-sample under-performs the median config out-of-sample (rank-based) — i.e. the
    probability that IS-selection does not generalize. High PBO ⇒ the selection procedure overfits.

Both are MEASUREMENT primitives, not gates that flip bot parameters — same posture as the rest of
engine/shared/quant. With few accumulated trading days the returns matrix is tiny (T small), so the
numbers are COMPUTED but statistically uninformative until data accumulates (mirror of Track2's
"며칠 누적 후 calibration"). The machinery is the deliverable; it sharpens as data grows.

Pure: stdlib only (math, itertools, statistics), no upward imports (engine/shared/ dependency rule).
Matches multiple_testing.py house style: raise on bad input, clamp tiny FP drift, document the
estimator. ``observed_sr`` and the trial Sharpes fed to DSR MUST be the SAME frequency
(per-observation here — non-annualized); mixing frequencies silently corrupts the deflation.
"""
from __future__ import annotations

import itertools
import math
import statistics
from collections.abc import Sequence
from dataclasses import dataclass

# Euler-Mascheroni constant (Bailey & López de Prado 2014, E[max Sharpe] expression).
_EULER_MASCHERONI = 0.5772156649015329


# ── Normal distribution helpers (multiple_testing.py has none — added here) ──────────


def _norm_cdf(x: float) -> float:
    """Standard normal CDF Φ(x) = 0.5*(1 + erf(x/√2)) via math.erf (exact to FP precision)."""
    if not (isinstance(x, (int, float)) and not isinstance(x, bool) and math.isfinite(x)):
        raise ValueError(f"x must be a finite number, got {x!r}")
    return 0.5 * (1.0 + math.erf(x / math.sqrt(2.0)))


# Acklam's rational approximation to the inverse standard normal CDF (Φ⁻¹), |err| < ~1.15e-9
# over (0,1). Coefficients are Peter Acklam's published constants. We add ONE Halley refinement
# step using math.erf so the result is accurate to ~1e-15 (cheap, and removes the worst-case
# 1e-9 tail error). See https://web.archive.org/web/20151030215612/http://home.online.no/~pjacklam/
_ACKLAM_A = (
    -3.969683028665376e+01, 2.209460984245205e+02, -2.759285104469687e+02,
    1.383577518672690e+02, -3.066479806614716e+01, 2.506628277459239e+00,
)
_ACKLAM_B = (
    -5.447609879822406e+01, 1.615858368580409e+02, -1.556989798598866e+02,
    6.680131188771972e+01, -1.328068155288572e+01,
)
_ACKLAM_C = (
    -7.784894002430293e-03, -3.223964580411365e-01, -2.400758277161838e+00,
    -2.549732539343734e+00, 4.374664141464968e+00, 2.938163982698783e+00,
)
_ACKLAM_D = (
    7.784695709041462e-03, 3.224671290700398e-01, 2.445134137142996e+00,
    3.754408661907416e+00,
)
_ACKLAM_P_LOW = 0.02425
_ACKLAM_P_HIGH = 1.0 - _ACKLAM_P_LOW


def _norm_ppf(p: float) -> float:
    """Inverse standard normal CDF Φ⁻¹(p) (Acklam's approximation + 1 Halley step).

    Raises ValueError for p<=0 or p>=1 (the inverse CDF diverges to ±∞ there — a caller bug,
    fail loud rather than return inf and silently poison downstream sqrt/log).
    """
    if not (isinstance(p, (int, float)) and not isinstance(p, bool) and math.isfinite(p)):
        raise ValueError(f"p must be a finite number, got {p!r}")
    if p <= 0.0 or p >= 1.0:
        raise ValueError(f"p must be strictly in (0, 1), got {p!r}")

    if p < _ACKLAM_P_LOW:
        q = math.sqrt(-2.0 * math.log(p))
        x = (((((_ACKLAM_C[0] * q + _ACKLAM_C[1]) * q + _ACKLAM_C[2]) * q + _ACKLAM_C[3]) * q
              + _ACKLAM_C[4]) * q + _ACKLAM_C[5]) / (
            (((_ACKLAM_D[0] * q + _ACKLAM_D[1]) * q + _ACKLAM_D[2]) * q + _ACKLAM_D[3]) * q + 1.0)
    elif p <= _ACKLAM_P_HIGH:
        q = p - 0.5
        r = q * q
        x = (((((_ACKLAM_A[0] * r + _ACKLAM_A[1]) * r + _ACKLAM_A[2]) * r + _ACKLAM_A[3]) * r
              + _ACKLAM_A[4]) * r + _ACKLAM_A[5]) * q / (
            ((((_ACKLAM_B[0] * r + _ACKLAM_B[1]) * r + _ACKLAM_B[2]) * r + _ACKLAM_B[3]) * r
             + _ACKLAM_B[4]) * r + 1.0)
    else:
        q = math.sqrt(-2.0 * math.log1p(-p))
        x = -(((((_ACKLAM_C[0] * q + _ACKLAM_C[1]) * q + _ACKLAM_C[2]) * q + _ACKLAM_C[3]) * q
               + _ACKLAM_C[4]) * q + _ACKLAM_C[5]) / (
            (((_ACKLAM_D[0] * q + _ACKLAM_D[1]) * q + _ACKLAM_D[2]) * q + _ACKLAM_D[3]) * q + 1.0)

    # One Halley refinement: f(x)=Φ(x)-p, f'=φ(x). Drives |err| to ~1e-15. Skipped in the extreme
    # tail (|x| > ~37) where exp(x²/2) overflows math range — Acklam alone is ~1e-9 accurate there,
    # and this path is unreachable via expected_max_sharpe anyway (Codex 종합감사 MINOR, defensive).
    if abs(x) < 37.0:
        e = _norm_cdf(x) - p
        u = e * math.sqrt(2.0 * math.pi) * math.exp(x * x / 2.0)
        x = x - u / (1.0 + x * u / 2.0)
    return x


# ── Sample moments (per-observation, non-annualized) ─────────────────────────────────


def _check_returns(returns: Sequence[float], min_n: int) -> list[float]:
    vals = list(returns)
    if len(vals) < min_n:
        raise ValueError(f"need >= {min_n} returns, got {len(vals)}")
    for r in vals:
        if not (isinstance(r, (int, float)) and not isinstance(r, bool) and math.isfinite(r)):
            raise ValueError(f"returns must be finite numbers, got {r!r}")
    return vals


def sample_sharpe(returns: Sequence[float]) -> float | None:
    """Per-observation Sharpe = mean / stdev (ddof=1). NON-annualized.

    Needs >= 2 returns and a positive sample stdev; returns None for a degenerate sample
    (n<2 or zero variance — a constant series has no Sharpe, do not fabricate inf/0).
    """
    vals = list(returns)
    if len(vals) < 2:
        return None
    for r in vals:
        if not (isinstance(r, (int, float)) and not isinstance(r, bool) and math.isfinite(r)):
            raise ValueError(f"returns must be finite numbers, got {r!r}")
    sd = statistics.stdev(vals)  # ddof=1
    if not (math.isfinite(sd) and sd > 0.0):
        return None
    return statistics.fmean(vals) / sd


def sample_skew_kurt(returns: Sequence[float]) -> tuple[float, float]:
    """(skewness g1, FULL kurtosis) of a return sample. Needs >= 4 returns.

    Estimator (population/biased moment form, the convention Bailey-LdP's PSR uses):
      m_k = (1/n) Σ (r_i - mean)^k  (k-th central moment, divided by n — NOT ddof-corrected)
      skew = m3 / m2^(3/2)
      kurt = m4 / m2^2    ← FULL kurtosis (3.0 for a normal distribution, NOT excess)
    Raises if the variance is zero (skew/kurt undefined for a constant series).
    """
    vals = _check_returns(returns, 4)
    mean = statistics.fmean(vals)
    m2 = statistics.fmean([(r - mean) ** 2 for r in vals])
    if not (math.isfinite(m2) and m2 > 0.0):
        raise ValueError("variance is zero — skew/kurtosis undefined for a constant series")
    m3 = statistics.fmean([(r - mean) ** 3 for r in vals])
    m4 = statistics.fmean([(r - mean) ** 4 for r in vals])
    skew = m3 / (m2 ** 1.5)
    kurt = m4 / (m2 * m2)
    return skew, kurt


# ── Deflated / Probabilistic Sharpe (Bailey & López de Prado 2014) ───────────────────


def expected_max_sharpe(n_trials: int, sharpe_variance: float) -> float:
    """E[max Sharpe] over ``n_trials`` independent strategies under the null of zero true SR.

    Bailey & López de Prado (2014), eq. for the expected maximum of N i.i.d. estimated Sharpe
    ratios (each ~ N(0, sharpe_variance)):

        sqrt(V) * ( (1 - g)·Φ⁻¹(1 - 1/N) + g·Φ⁻¹(1 - 1/(N·e)) )

    with g = Euler-Mascheroni (gamma), e = math.e, V = sharpe_variance. This is the benchmark the DSR
    deflates against: the Sharpe you'd EXPECT to see from the luckiest of N coin-flips.

    N>=1 required. N=1 → 0.0 (a single trial has no selection inflation; the Φ⁻¹(1-1/1)=Φ⁻¹(0)
    term is undefined, so this special case is handled explicitly and returned as 0.0).
    sharpe_variance>=0 required; V=0 → 0.0.
    """
    if not isinstance(n_trials, int) or n_trials < 1:
        raise ValueError(f"n_trials must be int >= 1, got {n_trials!r}")
    if not (isinstance(sharpe_variance, (int, float)) and math.isfinite(sharpe_variance)
            and sharpe_variance >= 0.0):
        raise ValueError(f"sharpe_variance must be finite >= 0, got {sharpe_variance!r}")
    if n_trials == 1 or sharpe_variance == 0.0:
        return 0.0
    n = float(n_trials)
    z1 = _norm_ppf(1.0 - 1.0 / n)
    z2 = _norm_ppf(1.0 - 1.0 / (n * math.e))
    return math.sqrt(sharpe_variance) * ((1.0 - _EULER_MASCHERONI) * z1 + _EULER_MASCHERONI * z2)


def probabilistic_sharpe_ratio(
    observed_sr: float,
    benchmark_sr: float,
    n_obs: int,
    skew: float,
    kurt: float,
) -> float | None:
    """Probabilistic Sharpe Ratio: P(true SR > benchmark_sr) given the observed sample.

    Bailey & López de Prado (2014):

        PSR = Φ( ( (SR - SR*)·sqrt(n - 1) ) / sqrt(1 - g3·SR + ((g4 - 1)/4)·SR²) )

    where SR=observed_sr, SR*=benchmark_sr, g3=skew, g4=FULL kurtosis (3 for normal), n=n_obs.
    All Sharpes are per-observation (non-annualized) and the n-1 here is the SAME n_obs as the
    return sample SR was estimated from — keep frequencies consistent.

    The radicand (the variance of the SR estimator) can go <= 0 for extreme skew/kurtosis
    combinations; that means the moment estimates are internally inconsistent / the asymptotic
    SR-variance is invalid, so we return None (uninformative) rather than take sqrt of a
    non-positive number or silently clamp. n_obs>=2 required (n-1 must be positive).
    """
    if not isinstance(n_obs, int) or n_obs < 2:
        raise ValueError(f"n_obs must be int >= 2, got {n_obs!r}")
    for name, v in (("observed_sr", observed_sr), ("benchmark_sr", benchmark_sr),
                    ("skew", skew), ("kurt", kurt)):
        if not (isinstance(v, (int, float)) and not isinstance(v, bool) and math.isfinite(v)):
            raise ValueError(f"{name} must be a finite number, got {v!r}")
    radicand = 1.0 - skew * observed_sr + ((kurt - 1.0) / 4.0) * observed_sr * observed_sr
    if radicand <= 0.0:
        return None
    z = ((observed_sr - benchmark_sr) * math.sqrt(n_obs - 1)) / math.sqrt(radicand)
    return _norm_cdf(z)


def deflated_sharpe_ratio(
    observed_sr: float,
    *,
    n_obs: int,
    skew: float,
    kurt: float,
    n_trials: int,
    sharpe_variance: float,
) -> float | None:
    """Deflated Sharpe Ratio = PSR of the best config vs the EXPECTED-MAX Sharpe benchmark.

    DSR = ``probabilistic_sharpe_ratio(observed_sr, benchmark, n_obs, skew, kurt)`` with
    ``benchmark = expected_max_sharpe(n_trials, sharpe_variance)``. It answers: given that we
    selected this config as the best of ``n_trials`` and its return distribution has this
    skew/kurtosis, what is P(its TRUE Sharpe exceeds what the luckiest null trial would show)?
    Significant (genuine, selection-bias-corrected skill) iff DSR > 0.95.

    REQUIRED FREQUENCY CONSISTENCY: ``observed_sr``, the Sharpes whose dispersion produced
    ``sharpe_variance``, and ``n_obs`` must ALL be at the same (per-observation) frequency.
    Annualizing one but not the others silently inflates/deflates the result.

    Returns None if the underlying PSR radicand is non-positive (see ``probabilistic_sharpe_ratio``).
    """
    benchmark = expected_max_sharpe(n_trials, sharpe_variance)
    return probabilistic_sharpe_ratio(observed_sr, benchmark, n_obs, skew, kurt)


# ── Probability of Backtest Overfitting via CSCV (Bailey et al. 2017) ────────────────


@dataclass(frozen=True)
class PboResult:
    """CSCV probability-of-backtest-overfitting result.

    pbo                = fraction of train/test combinations whose IS-best config has logit<=0 OS
                         (i.e. the IS-best ranked at/below the OS median → selection didn't generalize).
    n_combinations     = number of CSCV splits actually scored (C(S, S/2), minus any skipped).
    n_skipped          = combinations dropped because IS or OS Sharpe was degenerate for the
                         IS-best config (None Sharpe) — surfaced, not silently counted as overfit.
    logits             = per-combination logit λ = log(ω/(1-ω)) of the IS-best's OS rank-fraction;
                         λ<=0 ⇒ that combination overfit. Empty if every combo was skipped.
    n_partitions       = S (the number of disjoint row-blocks the matrix was split into).
    n_configs          = N (number of strategy columns compared).
    n_obs_used         = rows actually used (T after trimming the remainder to a multiple of S).
    """

    pbo: float | None
    n_combinations: int
    n_skipped: int
    logits: tuple[float, ...]
    n_partitions: int
    n_configs: int
    n_obs_used: int

    def to_dict(self) -> dict:
        return {
            "pbo": self.pbo,
            "n_combinations": self.n_combinations,
            "n_skipped": self.n_skipped,
            "n_partitions": self.n_partitions,
            "n_configs": self.n_configs,
            "n_obs_used": self.n_obs_used,
            # logits can be long (C(S,S/2)); keep summary stats, omit the full vector from the dict
            "logit_count": len(self.logits),
            "logit_mean": (statistics.fmean(self.logits) if self.logits else None),
        }


def probability_backtest_overfitting(
    returns_matrix: Sequence[Sequence[float]],
    *,
    n_partitions: int = 16,
) -> PboResult:
    """PBO via Combinatorially Symmetric Cross-Validation (Bailey, Borwein, LdP, Zhu 2017).

    ``returns_matrix`` = T rows (time observations) x N cols (strategy configs); element [t][n] is
    config n's return in period t. The SAME period t must align across all configs (the driver is
    responsible for that alignment — see its docstring). Requires N>=2 configs and an even
    ``n_partitions`` S with T>=S.

    Procedure:
      1. Split the T rows into S disjoint, contiguous, equal-size submatrices. If T is not a
         multiple of S, the LAST ``T mod S`` rows are TRIMMED (documented; CSCV requires equal
         blocks, and trimming the tail is the standard handling — it never reorders/duplicates).
      2. For each way of choosing S/2 of the S submatrices as the in-sample (IS) training set
         (the rest = out-of-sample OS test set) — C(S, S/2) combinations, e.g. S=16 → 12870:
           - IS performance per config = ``sample_sharpe`` over the concatenated IS rows.
           - n* = argmax IS Sharpe (the config a naive backtester would select).
           - OS performance per config = ``sample_sharpe`` over the concatenated OS rows.
           - rank n* among the OS Sharpes (0=worst … N-1=best); ω = (rank+1)/(N+1) ∈ (0,1);
             λ = log(ω/(1-ω)). Overfit iff λ <= 0 (IS-best is at/below OS median).
      3. PBO = (# combinations with λ<=0) / (# scored combinations).

    Degenerate Sharpes (None: a sub-sample with <2 rows or zero variance) are handled honestly,
    and the IS-best is ranked against the FULL N-config OS population (canonical ω=(rank+1)/(N+1)):
      - If the IS-best cannot be determined (all IS Sharpes None), the combination is skipped.
      - If ANY config has a None OS Sharpe, the full N-config OS ranking is undefined, so the
        combination is skipped (counted in n_skipped, excluded from the PBO denominator) rather
        than ranked against a reduced population (which would be a different, biased statistic).
    ⚠️ This is COMPLETE-CASE deletion: it is strictly unbiased only if the occurrence of a
    degenerate OS Sharpe is independent of config performance. For a very sparse config (flat over
    a whole OS block → zero-variance → None) the skip is correlated with sparsity, so treat
    ``n_skipped`` as a data-sufficiency signal (a large fraction skipped ⇒ T too small / configs
    too sparse to judge — same small-sample caveat as the rest of this module), not noise.

    Returns ``PboResult`` with pbo=None if every combination was skipped (no informative split).
    Brute-force over combinations is intentional: T is small for V3 (few days of candidates), so
    C(S, S/2) is tractable and correctness beats cleverness.
    """
    if not isinstance(n_partitions, int) or n_partitions < 2 or n_partitions % 2 != 0:
        raise ValueError(f"n_partitions must be an even int >= 2, got {n_partitions!r}")

    rows = [list(r) for r in returns_matrix]
    t_full = len(rows)
    if t_full < n_partitions:
        raise ValueError(f"need at least n_partitions={n_partitions} rows, got {t_full}")
    n_configs = len(rows[0]) if rows else 0
    if n_configs < 2:
        raise ValueError(f"need >= 2 configs (columns), got {n_configs}")
    for ri, r in enumerate(rows):
        if len(r) != n_configs:
            raise ValueError(f"row {ri} has {len(r)} cols, expected {n_configs}")
        for v in r:
            if not (isinstance(v, (int, float)) and not isinstance(v, bool) and math.isfinite(v)):
                raise ValueError(f"returns_matrix must be finite numbers, got {v!r}")

    # 1. Trim the tail to a multiple of S, then split into S equal contiguous blocks.
    block = t_full // n_partitions
    t_used = block * n_partitions
    rows = rows[:t_used]
    blocks: list[list[list[float]]] = [
        rows[i * block:(i + 1) * block] for i in range(n_partitions)
    ]

    def _col(block_rows: list[list[float]], cfg: int) -> list[float]:
        return [br[cfg] for br in block_rows]

    half = n_partitions // 2
    n_overfit = 0
    n_scored = 0
    n_skipped = 0
    logits: list[float] = []

    for is_idx in itertools.combinations(range(n_partitions), half):
        is_set = set(is_idx)
        is_rows: list[list[float]] = []
        os_rows: list[list[float]] = []
        for b in range(n_partitions):
            (is_rows if b in is_set else os_rows).extend(blocks[b])

        # IS Sharpe per config → argmax (the naively-selected best).
        is_sharpes = [sample_sharpe(_col(is_rows, c)) for c in range(n_configs)]
        best_cfg = None
        best_val = -math.inf
        for c, s in enumerate(is_sharpes):
            if s is not None and s > best_val:
                best_val, best_cfg = s, c
        if best_cfg is None:
            n_skipped += 1
            continue

        # OS Sharpe per config; the IS-best is ranked among ALL N configs (canonical CSCV).
        os_sharpes = [sample_sharpe(_col(os_rows, c)) for c in range(n_configs)]
        # Canonical PBO ranks against the FULL N-config OS population with ω=(rank+1)/(N+1)
        # (Bailey et al. 2017). A reduced-population rank (dropping None-OS configs) is a different
        # statistic and biases λ (Codex review). So if ANY config has a degenerate OS Sharpe, the
        # full OS ranking is undefined → skip this split honestly rather than rank against a subset.
        if any(s is None for s in os_sharpes):
            n_skipped += 1
            continue
        best_os = os_sharpes[best_cfg]
        # rank = number of configs strictly worse OS than the IS-best (0..N-1).
        rank = sum(1 for s in os_sharpes if s < best_os)
        omega = (rank + 1) / (n_configs + 1)  # ∈ (0,1) since rank ∈ [0, N-1]
        # Clamp defensively against FP edge (ω is already strictly interior by construction).
        omega = min(max(omega, 1e-12), 1.0 - 1e-12)
        lam = math.log(omega / (1.0 - omega))
        logits.append(lam)
        if lam <= 0.0:
            n_overfit += 1
        n_scored += 1

    pbo = (n_overfit / n_scored) if n_scored else None
    return PboResult(
        pbo=pbo,
        n_combinations=n_scored,
        n_skipped=n_skipped,
        logits=tuple(logits),
        n_partitions=n_partitions,
        n_configs=n_configs,
        n_obs_used=t_used,
    )


__all__ = [
    "PboResult",
    "deflated_sharpe_ratio",
    "expected_max_sharpe",
    "probabilistic_sharpe_ratio",
    "probability_backtest_overfitting",
    "sample_sharpe",
    "sample_skew_kurt",
]
