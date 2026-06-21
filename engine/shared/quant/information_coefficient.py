"""Information Coefficient (rank-IC) + ICIR — does a signal score rank forward returns? (pure).

Why V3 needs this (sibling of tag_verdict's hit-rate lift): tag_verdict answers "do candidates
carrying this TAG hit more often" (a binary, per-tag question). The IC answers the COMPLEMENTARY,
finer question for a CONTINUOUS score: "does a higher score rank-correlate with a higher forward
return, cross-sectionally?" — the Grinold-Kahn Information Coefficient (Active Portfolio Management):

    IC_t = Spearman rank-corr( score_i , forward_return_i )  over the names ranked on day t

A single IC is noisy; the quality of a score is its IC averaged over many cross-sections relative to
its volatility — the IC Information Ratio:

    ICIR = mean(IC_t) / stdev(IC_t)        (optionally x sqrt(n_periods) to annualize a per-period IR)

Both are MEASUREMENT primitives (same posture as the rest of engine/shared/quant): they say whether a
score CARRIES forward information, never flip a bot parameter (§G). With few accumulated cross-
sections the ICIR is unstable — the loop accumulates daily (mirror of Track2's "며칠 누적 후").

Spearman here is a CORRECT from-scratch implementation: rank-with-TIE-AVERAGING then Pearson on the
ranks (the textbook definition). V2's stdlib fallback used ordinal ranks (ties broken arbitrarily),
which biases rho when scores tie — a real risk for discrete/bucketed scores. Honest-None on
degenerate input (n<2, or a constant score/return whose rank variance is 0 → rho undefined, do not
fabricate 0).

Pure: stdlib only (math, statistics), no upward imports (engine/shared/ dependency rule). House style:
raise on malformed input (non-finite, length mismatch), None on statistically-undefined.
"""
from __future__ import annotations

import math
import statistics
from collections.abc import Sequence


def _check_pair(x: Sequence[float], y: Sequence[float]) -> tuple[list[float], list[float]]:
    xs = list(x)
    ys = list(y)
    if len(xs) != len(ys):
        raise ValueError(f"x and y must be equal length, got {len(xs)} and {len(ys)}")
    for name, vals in (("x", xs), ("y", ys)):
        for v in vals:
            if not (isinstance(v, (int, float)) and not isinstance(v, bool) and math.isfinite(v)):
                raise ValueError(f"{name} must be finite numbers, got {v!r}")
    return xs, ys


def _average_ranks(vals: Sequence[float]) -> list[float]:
    """Fractional ranks with TIES AVERAGED (1-based). Tied values share the mean of their ranks.

    e.g. [10, 30, 30, 50] → [1.0, 2.5, 2.5, 4.0]. This is the rank convention the textbook Spearman
    coefficient requires; ordinal (tie-broken) ranks bias rho when values tie.
    """
    n = len(vals)
    order = sorted(range(n), key=lambda i: vals[i])
    ranks = [0.0] * n
    i = 0
    while i < n:
        j = i
        # advance over a run of equal values
        while j + 1 < n and vals[order[j + 1]] == vals[order[i]]:
            j += 1
        # ranks i..j (0-based positions) share the average 1-based rank
        avg_rank = (i + j) / 2.0 + 1.0
        for k in range(i, j + 1):
            ranks[order[k]] = avg_rank
        i = j + 1
    return ranks


def _pearson(x: Sequence[float], y: Sequence[float]) -> float | None:
    """Pearson correlation. None if either series has zero variance (corr undefined)."""
    n = len(x)
    mx = statistics.fmean(x)
    my = statistics.fmean(y)
    sxx = math.fsum((xi - mx) ** 2 for xi in x)
    syy = math.fsum((yi - my) ** 2 for yi in y)
    if sxx <= 0.0 or syy <= 0.0:
        return None
    sxy = math.fsum((x[i] - mx) * (y[i] - my) for i in range(n))
    r = sxy / math.sqrt(sxx * syy)
    # clamp tiny FP drift outside [-1, 1]
    if r < -1.0:
        return -1.0
    if r > 1.0:
        return 1.0
    return r


def spearman_ic(scores: Sequence[float], forwards: Sequence[float]) -> float | None:
    """Spearman rank-IC rho in [-1, 1] between a signal score and a forward return (cross-section).

    = Pearson correlation of the AVERAGE-rank-transformed inputs (textbook Spearman, tie-correct).
    Needs >= 2 aligned pairs. Returns None when rho is statistically undefined: n<2, or every score is
    equal, or every forward is equal (zero rank-variance → no correlation to measure — honest None,
    never a fabricated 0.0). Raises on length mismatch or non-finite values.
    """
    xs, ys = _check_pair(scores, forwards)
    if len(xs) < 2:
        return None
    return _pearson(_average_ranks(xs), _average_ranks(ys))


def icir(ic_series: Sequence[float], *, annualize_periods: int | None = None) -> float | None:
    """IC Information Ratio = mean(IC) / stdev(IC) over periods (Grinold-Kahn).

    ``ic_series`` = one IC per cross-section/period (e.g. one per trading day). Needs >= 2 finite ICs
    and a positive stdev; returns None for a degenerate series (n<2 or zero IC-variance — a constant
    IC series has no information RATIO, do not fabricate inf). If ``annualize_periods`` is given
    (e.g. 252), the per-period IR is scaled by sqrt(annualize_periods) — the standard IR
    annualization (must be a positive int; raises otherwise). Raises on non-finite ICs.
    """
    vals = list(ic_series)
    for v in vals:
        if not (isinstance(v, (int, float)) and not isinstance(v, bool) and math.isfinite(v)):
            raise ValueError(f"ic_series must be finite numbers, got {v!r}")
    if len(vals) < 2:
        return None
    sd = statistics.stdev(vals)  # ddof=1
    if not (math.isfinite(sd) and sd > 0.0):
        return None
    ir = statistics.fmean(vals) / sd
    if annualize_periods is not None:
        if not isinstance(annualize_periods, int) or annualize_periods < 1:
            raise ValueError(f"annualize_periods must be int >= 1, got {annualize_periods!r}")
        ir *= math.sqrt(annualize_periods)
    return ir


__all__ = ["icir", "spearman_ic"]
