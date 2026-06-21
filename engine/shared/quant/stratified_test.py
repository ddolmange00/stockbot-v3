"""Exact stratified 2x2 test — day-clustering-correct edge measurement (measure-first 프리미티브).

WHY V3 needs this (대표님 2026-06-14 measure-first 지시 + sector-edge-measurement-design 워크플로우 수렴):
``tag_verdict`` already measures a tag's net-of-cost forward hit-rate vs a POOLED baseline with a
binomial test. But for a market-structure signal (SECTOR_LEADING, breadth, 수급) the candidates that
carry the tag on the SAME forward_date all share the same market/sector regime — so the per-candidate
outcomes are NOT independent Bernoulli draws. The pooled binomial then UNDER-states the variance and
over-states significance (anti-conservative): a strong-market day where every leading-sector name rose
together looks like a per-stock SELECTION edge when it is really one correlated market-TIMING event.
That is exactly the "그럴듯한 점수 ≠ 돈 버는 점수" / Conviction AUC 0.49 trap, in statistical form.

The fix (the workflow's convergent core, Codex-reviewed): compare treatment vs control WITHIN each
``forward_date`` stratum (same regime), then combine ACROSS strata — the textbook exact stratified
2x2 test (the exact / small-sample analog of Cochran-Mantel-Haenszel). Each stratum's 2x2 is

        |  hit   miss
  treat |   a      b      (row margin a+b = treatment names that day)
  ctrl  |   c      d      (row margin c+d = control names that day)

Under H0 (no within-day treatment effect, common odds ratio = 1), conditional on the FIXED margins,
``a`` follows a central Hypergeometric(N=n, K=a+c hits, n=a+b treatment). The pooled statistic
T = Σ aᵢ over INFORMATIVE strata has, under H0, the convolution of those per-stratum hypergeometrics.
The one-sided p-value P(T ≥ T_obs) tests "does the treatment hit MORE than control, net of the
same-day market move" — i.e. does the signal have a genuine per-stock edge, not just regime exposure.

INFORMATIVE strata only: a stratum contributes to the conditional test iff ALL four margins are > 0
(both arms present AND at least one hit AND at least one miss that day). Otherwise ``a`` is fixed by
the margins (no information) and is dropped — but the DROP REASON is counted and surfaced, because a
silent drop is itself a survivorship bias (a day with only treatment names, or a flat day, vanishing
from the test changes which days the conclusion rests on). The honest output makes identifiability
visible: with few accumulated days ``n_informative`` may be 0 (un-identifiable) — that is a correct
measurement result (측정 불가 ⇒ 가중 금지, 원칙 G), NOT a negative edge.

This is a MEASUREMENT primitive (same posture as overfitting.py / multiple_testing.py): it never flips
a bot parameter and the result is a SCREENING signal, not proven edge — promotion still requires
DSR/purged-PBO + ≥2 disjoint-cohort probation (improvement_loop). Pure: stdlib only (math), no upward
imports (engine/shared/ dependency rule). House style: raise on malformed input, honest-None on degenerate.
"""
from __future__ import annotations

import math
from collections.abc import Sequence
from dataclasses import dataclass

# Minimum number of informative strata before an exact p-value is reported. Below this the
# conditional test rests on too few independent days to mean anything (a single informative day would
# otherwise yield a "significant" p from n=1 day — the small-sample false-positive the design warns of).
# Pre-specified constant (not tuned): 2 is the floor at which "across-day" has any meaning; the real
# bar for WEIGHTING is far higher (DSR/PBO + ≥2 disjoint cohort) and lives downstream.
DEFAULT_MIN_INFORMATIVE_STRATA = 2


class StratumDrop:
    """Why a stratum carried no conditional information (surfaced, never silently dropped)."""

    NO_TREATMENT = "no_treatment"          # a+b == 0 — no treatment names that day
    NO_CONTROL = "no_control"              # c+d == 0 — no control names that day
    ZERO_VARIANCE = "zero_variance"        # all hit or all miss that day (a+c==0 or b+d==0)


@dataclass(frozen=True)
class StratifiedResult:
    """Exact stratified 2x2 result. ``p_value`` is one-sided P(T ≥ T_obs) for treatment > control.

    n_strata              = non-empty strata supplied.
    n_informative         = strata contributing to the conditional test (all 4 margins > 0).
    n_dropped_no_treatment / n_dropped_no_control / n_dropped_zero_variance = drop-reason counts.
    treat_hits / treat_n  = pooled treatment hits / treatment n (over ALL non-empty strata).
    control_hits / control_n = pooled control hits / control n.
    pooled_treat_rate / pooled_control_rate = naive pooled rates (DESCRIPTIVE only — the pooled
                            comparison is the anti-conservative one this test exists to replace;
                            shown so the caller can see how far the stratified p departs from naive).
    risk_diff_mh          = Mantel-Haenszel (stratum-weighted) risk difference over the INFORMATIVE
                            strata (None if none). THE signed effect size to read: its numerator is
                            exactly Σaᵢ - Σ E[aᵢ], the same centered statistic the one-sided exact test
                            uses, so its sign is GUARANTEED to agree with a significant p — unlike a
                            pooled rate difference, which can sign-reverse via dropped strata OR Simpson's
                            paradox (differing per-stratum base rates). Range (-1, 1); >0 = treatment
                            out-performs control.
    odds_ratio_mh         = Mantel-Haenszel common odds ratio (None if its denominator is 0).
    p_value               = exact one-sided conditional p (None if n_informative < min floor, i.e.
                            un-identifiable in this sample — NOT a negative result).
    """

    n_strata: int
    n_informative: int
    n_dropped_no_treatment: int
    n_dropped_no_control: int
    n_dropped_zero_variance: int
    treat_hits: int
    treat_n: int
    control_hits: int
    control_n: int
    pooled_treat_rate: float | None
    pooled_control_rate: float | None
    risk_diff_mh: float | None
    odds_ratio_mh: float | None
    p_value: float | None

    def to_dict(self) -> dict:
        return {
            "n_strata": self.n_strata,
            "n_informative": self.n_informative,
            "n_dropped_no_treatment": self.n_dropped_no_treatment,
            "n_dropped_no_control": self.n_dropped_no_control,
            "n_dropped_zero_variance": self.n_dropped_zero_variance,
            "treat_hits": self.treat_hits,
            "treat_n": self.treat_n,
            "control_hits": self.control_hits,
            "control_n": self.control_n,
            "pooled_treat_rate": self.pooled_treat_rate,
            "pooled_control_rate": self.pooled_control_rate,
            "risk_diff_mh": self.risk_diff_mh,
            "odds_ratio_mh": self.odds_ratio_mh,
            "p_value": self.p_value,
        }


def _check_cell(v: object, name: str) -> int:
    if not isinstance(v, int) or isinstance(v, bool) or v < 0:
        raise ValueError(f"{name} must be a non-negative int, got {v!r}")
    return v


def _hypergeom_pmf(big_n: int, hits: int, draws: int) -> dict[int, float]:
    """PMF of a central Hypergeometric(N=big_n, K=hits, n=draws) over its integer support.

    P(X=k) = C(hits, k)·C(big_n-hits, draws-k) / C(big_n, draws), for k in
    [max(0, draws-(big_n-hits)), min(draws, hits)]. Stable via lgamma log-combinations.
    """
    lo = max(0, draws - (big_n - hits))
    hi = min(draws, hits)
    log_denom = _log_comb(big_n, draws)
    pmf: dict[int, float] = {}
    for k in range(lo, hi + 1):
        log_p = _log_comb(hits, k) + _log_comb(big_n - hits, draws - k) - log_denom
        pmf[k] = math.exp(log_p)
    return pmf


def _log_comb(n: int, k: int) -> float:
    """log C(n, k) via lgamma. k outside [0, n] → -inf (probability 0)."""
    if k < 0 or k > n:
        return -math.inf
    return math.lgamma(n + 1) - math.lgamma(k + 1) - math.lgamma(n - k + 1)


def stratified_2x2_test(
    strata: Sequence[tuple[int, int, int, int]],
    *,
    min_informative_strata: int = DEFAULT_MIN_INFORMATIVE_STRATA,
) -> StratifiedResult:
    """Exact stratified 2x2 test over ``strata`` = list of ``(a, b, c, d)`` per stratum (forward_date).

    ``a`` = treatment & hit, ``b`` = treatment & miss, ``c`` = control & hit, ``d`` = control & miss.
    One-sided alternative: treatment hits MORE than control (positive per-stock edge net of the
    same-day market move). Returns p_value = P(T ≥ Σaᵢ | H0) over informative strata, or None when
    fewer than ``min_informative_strata`` informative strata exist (un-identifiable — 측정 불가).

    Empty strata (all four cells 0) are ignored entirely (not counted in n_strata). Raises on
    non-int / negative cells or a non-4-tuple stratum (no silent coercion — house style).
    """
    if (not isinstance(min_informative_strata, int) or isinstance(min_informative_strata, bool)
            or min_informative_strata < 1):
        # bool is a subclass of int — reject it: ``True`` would silently become floor=1, letting a
        # single informative day yield a "significant" p (Codex /codex-quant 적발, false-positive 경로).
        raise ValueError(f"min_informative_strata must be int >= 1, got {min_informative_strata!r}")

    n_strata = 0
    n_info = 0
    drop_no_treat = drop_no_ctrl = drop_zero_var = 0
    treat_hits = treat_n = control_hits = control_n = 0
    # Mantel-Haenszel risk-difference accumulators over INFORMATIVE strata (the sign-consistent effect
    # size — see StratifiedResult.risk_diff_mh). rd_num_i = (aᵢ·n0ᵢ - cᵢ·n1ᵢ)/Nᵢ = aᵢ - E[aᵢ] (the exact
    # test's own centered statistic), rd_den_i = n1ᵢ·n0ᵢ/Nᵢ. Both are 0 for any dropped stratum.
    rd_num = rd_den = 0.0
    # Exact-test accumulators (informative strata only).
    t_obs = 0
    info_pmfs: list[dict[int, float]] = []

    for i, cell in enumerate(strata):
        if not (isinstance(cell, (tuple, list)) and len(cell) == 4):
            raise ValueError(f"stratum {i} must be a 4-tuple (a,b,c,d), got {cell!r}")
        a = _check_cell(cell[0], f"stratum {i} a")
        b = _check_cell(cell[1], f"stratum {i} b")
        c = _check_cell(cell[2], f"stratum {i} c")
        d = _check_cell(cell[3], f"stratum {i} d")
        n_i = a + b + c + d
        if n_i == 0:
            continue  # empty stratum — not a real day, ignore (not counted)
        n_strata += 1
        treat_hits += a
        treat_n += a + b
        control_hits += c
        control_n += c + d

        row_treat = a + b
        row_ctrl = c + d
        col_hit = a + c
        col_miss = b + d
        # Drop classification (a stratum informs the conditional test iff ALL 4 margins > 0).
        if row_treat == 0:
            drop_no_treat += 1
            continue
        if row_ctrl == 0:
            drop_no_ctrl += 1
            continue
        if col_hit == 0 or col_miss == 0:
            drop_zero_var += 1
            continue
        # Informative: a's conditional null distribution is Hypergeometric(n_i, col_hit, row_treat).
        n_info += 1
        # MH risk-difference: n1=row_treat, n0=row_ctrl, N=n_i (all > 0 here → no division by zero).
        rd_num += (a * row_ctrl - c * row_treat) / n_i
        rd_den += (row_treat * row_ctrl) / n_i
        t_obs += a
        info_pmfs.append(_hypergeom_pmf(n_i, col_hit, row_treat))

    # Mantel-Haenszel common odds ratio over all non-empty strata (descriptive even sub-floor).
    or_mh = _mantel_haenszel_or(strata)

    p_value: float | None = None
    if n_info >= min_informative_strata:
        p_value = _exact_upper_tail(info_pmfs, t_obs)

    return StratifiedResult(
        n_strata=n_strata,
        n_informative=n_info,
        n_dropped_no_treatment=drop_no_treat,
        n_dropped_no_control=drop_no_ctrl,
        n_dropped_zero_variance=drop_zero_var,
        treat_hits=treat_hits,
        treat_n=treat_n,
        control_hits=control_hits,
        control_n=control_n,
        pooled_treat_rate=(treat_hits / treat_n) if treat_n > 0 else None,
        pooled_control_rate=(control_hits / control_n) if control_n > 0 else None,
        risk_diff_mh=(rd_num / rd_den) if rd_den > 0 else None,
        odds_ratio_mh=or_mh,
        p_value=p_value,
    )


def _exact_upper_tail(pmfs: list[dict[int, float]], t_obs: int) -> float:
    """P(T >= t_obs) where T = sum of independent stratum variables with the given PMFs (convolution)."""
    # Convolve the per-stratum PMFs into the distribution of T.
    dist: dict[int, float] = {0: 1.0}
    for pmf in pmfs:
        nxt: dict[int, float] = {}
        for t, pt in dist.items():
            for k, pk in pmf.items():
                nxt[t + k] = nxt.get(t + k, 0.0) + pt * pk
        dist = nxt
    total = math.fsum(p for t, p in dist.items() if t >= t_obs)
    # Clamp tiny FP drift (the convolution sums to ~1).
    if total < 0.0:
        return 0.0
    if total > 1.0:
        return 1.0
    return total


def _mantel_haenszel_or(strata: Sequence[tuple[int, int, int, int]]) -> float | None:
    """Mantel-Haenszel common odds ratio = Σ(aᵢdᵢ/nᵢ) / Σ(bᵢcᵢ/nᵢ) over non-empty strata.

    None if the denominator Σ(bᵢcᵢ/nᵢ) is 0 (no discordant control-hit/treatment-miss mass) or no
    non-empty strata — the OR is undefined / +∞, do not fabricate a number.
    """
    num = 0.0
    den = 0.0
    for cell in strata:
        a, b, c, d = cell
        n_i = a + b + c + d
        if n_i == 0:
            continue
        num += (a * d) / n_i
        den += (b * c) / n_i
    if den <= 0.0:
        return None
    return num / den


__all__ = [
    "DEFAULT_MIN_INFORMATIVE_STRATA",
    "StratifiedResult",
    "StratumDrop",
    "stratified_2x2_test",
]
