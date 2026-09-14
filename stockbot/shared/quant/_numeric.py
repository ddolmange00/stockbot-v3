"""Shared numeric primitives for the quant/indicator layer (finite guards + inverse-normal CDF).

Single home for the small numeric helpers that were duplicated verbatim across the quant modules
(``_finite`` in market_regime/risk_metrics/chandelier/triple_barrier/trade_attribution,
``_finite_nonneg`` in cost_model/slippage, ``_all_finite`` in market_regime/daily_indicators,
``_check_returns`` in risk_metrics/overfitting, ``_norm_ppf`` in risk_metrics/overfitting). All were
byte-identical (``_norm_ppf``: bit-identical in result — same Acklam coefficients, same branch
polynomials, same one Halley refinement) EXCEPT ``daily_indicators._all_finite``, which was raw
``math.isfinite`` (bool treated as finite, non-numeric raised TypeError); unified here on the stricter
``_finite``-based variant (bool/non-numeric -> False -> honest-None upstream). That delta is
unreachable under the typed float bar contract; consolidation removes independent-copy drift risk.

Pure: stdlib only (math), no upward imports (engine/shared/ dependency rule). Same house style as its
callers: reject bool masquerading as a number, honest on malformed input, document the estimator.
"""
from __future__ import annotations

import math
from collections.abc import Sequence


def _finite(x: float) -> bool:
    return isinstance(x, (int, float)) and not isinstance(x, bool) and math.isfinite(x)


def _finite_nonneg(x: float) -> bool:
    return isinstance(x, (int, float)) and not isinstance(x, bool) and math.isfinite(x) and x >= 0.0


def _all_finite(*values: float) -> bool:
    return all(_finite(v) for v in values)


def _check_returns(returns: Sequence[float], min_n: int) -> list[float]:
    vals = list(returns)
    if len(vals) < min_n:
        raise ValueError(f"need >= {min_n} returns, got {len(vals)}")
    for r in vals:
        if not _finite(r):
            raise ValueError(f"returns must be finite numbers, got {r!r}")
    return vals


# Acklam's rational approximation to the inverse standard normal CDF (Φ⁻¹), |err| < ~1.15e-9
# over (0,1). Coefficients are Peter Acklam's published constants. One Halley refinement step using
# math.erf drives the result to ~1e-15 (cheap, and removes the worst-case 1e-9 tail error).
# See https://web.archive.org/web/20151030215612/http://home.online.no/~pjacklam/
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
    """Inverse standard normal CDF Φ⁻¹(p) (Acklam's approximation + 1 Halley step via erf).

    Raises ValueError for p<=0 or p>=1 (the inverse CDF diverges to ±∞ there — a caller bug,
    fail loud rather than return inf and silently poison downstream sqrt/log).
    """
    if not _finite(p):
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
    # tail (|x| > ~37) where exp(x²/2) overflows math range — Acklam alone is ~1e-9 accurate there.
    if abs(x) < 37.0:
        e = 0.5 * (1.0 + math.erf(x / math.sqrt(2.0))) - p
        u = e * math.sqrt(2.0 * math.pi) * math.exp(x * x / 2.0)
        x = x - u / (1.0 + x * u / 2.0)
    return x
