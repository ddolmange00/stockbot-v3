"""Multiple-testing FDR control + exact binomial tail (T1 measurement primitive).

Why V3 needs this: ``tag_verdict`` reports a per-tag hit-rate "lift" across ~15 soft tags
(8 daily-structure detectors + sector RS + supply/short/news/intraday/close-strength). Testing
15 tags against one baseline, several will show positive lift BY CHANCE. A raw lift ratio cannot
tell a real edge from a lucky cohort — so a tag could earn ranking weight on noise, exactly the
over-fit V3's measure-then-weight discipline exists to prevent (§G). This module supplies:

  - ``binomial_sf_ge(k, n, p)``  — exact P(X >= k) under Binomial(n, p): the one-sided p-value
    for "did this tag's candidates hit MORE than the baseline rate than chance allows".
  - ``bh_qvalues`` / ``bhy_qvalues`` — Benjamini-Hochberg / Benjamini-Yekutieli FDR-adjusted
    q-values. Tags carried by the same candidate are dependent (one candidate fires many tags),
    so BHY (valid under arbitrary dependence) is the honest default for tag_verdict; BH is the
    independent-test variant.
  - ``fdr_reject`` — boolean significance mask at a target FDR level.

Numerically stable via lgamma (no overflow for large n). Pure: stdlib only, no upward imports.

NB: V2's ``utils/walk_forward.py`` had a real bug here (subscripting the adjust-p-values dict
return by int 0 → silent KeyError → BHY q never populated). This is a correct from-scratch port.
"""
from __future__ import annotations

import math
from collections.abc import Sequence


def binomial_sf_ge(k: int, n: int, p: float) -> float:
    """Exact upper-tail P(X >= k) for X ~ Binomial(n, p). One-sided over-performance p-value.

    Stable via log-pmf (lgamma). Bounds: k<=0 → 1.0; k>n → 0.0; n==0 → (1.0 if k<=0 else 0.0).
    Degenerate p: p<=0 → 1.0 iff k<=0 else 0.0; p>=1 → 1.0 iff k<=n else 0.0.
    """
    if not isinstance(k, int) or not isinstance(n, int):
        raise TypeError("k and n must be int")
    if n < 0:
        raise ValueError("n must be >= 0")
    if not (isinstance(p, (int, float)) and math.isfinite(p)):
        raise ValueError(f"p must be a finite number, got {p!r}")
    if not (0.0 <= p <= 1.0):
        # A probability outside [0,1] is a caller bug — fail loud, don't silently coerce
        # (Codex review: p<0 / p>1 were being treated like the 0/1 degenerate cases).
        raise ValueError(f"p must be a probability in [0,1], got {p!r}")
    if k <= 0:
        return 1.0
    if k > n:
        return 0.0
    # n >= k >= 1, and p in [0,1] here.
    if p == 0.0:
        return 0.0          # X is a.s. 0, and k >= 1
    if p == 1.0:
        return 1.0          # X is a.s. n, and k <= n
    logp = math.log(p)
    log1p = math.log1p(-p)
    log_nfact = math.lgamma(n + 1)
    total = 0.0
    # Sum the shorter tail for speed, but k..n is the definition; n is small for tag cohorts.
    for i in range(k, n + 1):
        log_pmf = (
            log_nfact
            - math.lgamma(i + 1)
            - math.lgamma(n - i + 1)
            + i * logp
            + (n - i) * log1p
        )
        total += math.exp(log_pmf)
    # Clamp tiny FP drift.
    if total < 0.0:
        return 0.0
    if total > 1.0:
        return 1.0
    return total


def _harmonic(m: int) -> float:
    """c(m) = sum_{i=1..m} 1/i — the Benjamini-Yekutieli dependence penalty."""
    return sum(1.0 / i for i in range(1, m + 1))


def _step_up_qvalues(pvalues: Sequence[float], factor: float) -> list[float]:
    """Generic BH-style step-up adjustment, scaled by ``factor`` (1.0 = BH, c(m) = BHY).

    q_(i) = min over j>=i of clamp( factor * m / rank_j * p_(j) ), enforced monotone non-decreasing
    in the original p-order. Returns q-values aligned to the INPUT order.
    """
    m = len(pvalues)
    if m == 0:
        return []
    for p in pvalues:
        if not (isinstance(p, (int, float)) and math.isfinite(p)) or not (0.0 <= p <= 1.0):
            raise ValueError(f"p-values must be finite in [0,1], got {p!r}")
    order = sorted(range(m), key=lambda i: pvalues[i])  # ascending by p
    q = [0.0] * m
    running_min = 1.0
    # Walk from largest rank (m) down to 1, keeping the running minimum (step-up monotonicity).
    for rank in range(m, 0, -1):
        idx = order[rank - 1]
        raw = factor * m / rank * pvalues[idx]
        running_min = min(running_min, min(1.0, raw))
        q[idx] = running_min
    return q


def bh_qvalues(pvalues: Sequence[float]) -> list[float]:
    """Benjamini-Hochberg FDR-adjusted q-values (independent / PRDS tests)."""
    return _step_up_qvalues(pvalues, 1.0)


def bhy_qvalues(pvalues: Sequence[float]) -> list[float]:
    """Benjamini-Yekutieli FDR-adjusted q-values (valid under ARBITRARY dependence).

    Honest default for correlated tests (e.g. tag_verdict, where one candidate fires many tags).
    """
    m = len(pvalues)
    if m == 0:
        return []
    return _step_up_qvalues(pvalues, _harmonic(m))


def fdr_reject(
    pvalues: Sequence[float],
    alpha: float,
    *,
    method: str = "bhy",
) -> list[bool]:
    """Boolean significance mask at target FDR ``alpha`` (q-value <= alpha).

    method: "bh" (independent) or "bhy" (dependence-robust, default).
    """
    if not (isinstance(alpha, (int, float)) and 0.0 < alpha <= 1.0):
        raise ValueError(f"alpha must be in (0, 1], got {alpha!r}")
    if method == "bh":
        q = bh_qvalues(pvalues)
    elif method == "bhy":
        q = bhy_qvalues(pvalues)
    else:
        raise ValueError(f"method must be 'bh' or 'bhy', got {method!r}")
    return [qi <= alpha for qi in q]
