"""Tail-risk + drawdown measurement primitives (VaR / CVaR / max-drawdown / de-risk throttle).

Why V3 needs these (the risk-metric half of the V2-migration gate): the backtest/overfitting layer
reports Sharpe / DSR / win-rate — central-tendency and selection-bias measures. None of them
describe the LEFT TAIL or the path's worst peak-to-trough loss, which is what actually blows an
account up. V2 carried these in ``utils/cvar.py`` (Rockafellar-Uryasev CVaR), ``utils/var_cvar.py``
(portfolio VaR), and ``utils/drawdown_state.py`` (Bridgewater de-risk throttle). This module is the
PURE math of all three, so the measurement engine can report CVaR + max-drawdown alongside Sharpe
per backtest config — a config with a marginally better Sharpe but a far worse tail is exposed.

Estimators (formulas confirmed against the V2 source):
  - **VaR(alpha)** (historical) = the -(alpha-quantile) of the return sample. alpha is the TAIL probability
    (alpha=0.05 → the loss not exceeded with 95% probability). Reported as a POSITIVE loss magnitude
    (a 3% VaR means "lose 3% or more with probability alpha"). V2 ``calculate_cvar`` used
    ``confidence = 1 - alpha``; we take alpha directly (cleaner) and document the mapping.
  - **CVaR(alpha)** (historical, Rockafellar-Uryasev 2000) = the MEAN of the losses in the worst-alpha tail
    = -mean(returns ≤ -VaR). CVaR ≥ VaR always (it averages the tail beyond VaR). This is Expected
    Shortfall (Acerbi-Tasche 2002 — a coherent risk measure, unlike VaR).
  - **VaR/CVaR (parametric, Gaussian)** = -mu + z_{1-alpha}·sigma  and  -mu + sigma·φ(z_{1-alpha})/alpha  (V2 parity).
    Use only when the tail is ~normal; historical is the default (markets are fat-tailed).
  - **max_drawdown** = the largest peak-to-trough decline of the cumulative equity curve (V2
    ``drawdown_state`` peak-to-trough), as a non-negative fraction. Accepts an equity curve directly
    or a per-period return series (compounded into an equity curve first).
  - **drawdown_throttle** = the Bridgewater "1/3 rule" de-risk multiplier (V2 ``compute_throttle``):
    position size shrinks as the drawdown deepens (-5% → 1.0, -10% → 0.70, -15% → 0.50, -20% → 0.25,
    worse → 0.0). Monotonic non-increasing in drawdown depth.

These are MEASUREMENT primitives (reported, never auto-flipping a bot parameter — §G), the same
posture as the rest of engine/shared/quant.

Pure: stdlib only (math, statistics), no upward imports (engine/shared/ dependency rule). House style: raise
on malformed input, honest-None on a sample too small to estimate, document the estimator.
"""
from __future__ import annotations

import math
import statistics
from collections.abc import Sequence
from dataclasses import dataclass

# Minimum sample size for a historical tail estimate. V2 ``calculate_cvar`` used 30 (below that the
# alpha-tail has too few points to mean). Kept identical so V3 measures the same regime as V2.
_MIN_TAIL_OBS = 30


def _finite(x: float) -> bool:
    return isinstance(x, (int, float)) and not isinstance(x, bool) and math.isfinite(x)


def _check_returns(returns: Sequence[float], min_n: int) -> list[float]:
    vals = list(returns)
    if len(vals) < min_n:
        raise ValueError(f"need >= {min_n} returns, got {len(vals)}")
    for r in vals:
        if not _finite(r):
            raise ValueError(f"returns must be finite numbers, got {r!r}")
    return vals


def _percentile_linear(sorted_vals: Sequence[float], q: float) -> float:
    """Linear-interpolation percentile (numpy default 'linear'/type-7) at fraction q in [0,1].

    ``sorted_vals`` must be ascending. q=0 → min, q=1 → max. Matches numpy.percentile so the V2
    historical VaR (which used ``np.percentile``) reproduces here without numpy.
    """
    n = len(sorted_vals)
    if n == 1:
        return sorted_vals[0]
    pos = q * (n - 1)
    lo = math.floor(pos)
    hi = math.ceil(pos)
    if lo == hi:
        return sorted_vals[int(pos)]
    frac = pos - lo
    return sorted_vals[lo] * (1.0 - frac) + sorted_vals[hi] * frac


# ── Standard normal helpers (parametric branch) ──────────────────────────────────────


def _norm_pdf(x: float) -> float:
    """Standard normal PDF φ(x)."""
    return math.exp(-0.5 * x * x) / math.sqrt(2.0 * math.pi)


def _norm_ppf(p: float) -> float:
    """Inverse standard normal CDF Φ⁻¹(p) (Acklam approximation + one Halley refinement via erf).

    Self-contained (not importing overfitting._norm_ppf — that is a private helper of another module;
    duplicating this ~20-line numeric kernel keeps risk_metrics independently pure). Raises for
    p<=0 / p>=1 (the inverse CDF diverges there — fail loud, do not return inf).
    """
    if not _finite(p):
        raise ValueError(f"p must be a finite number, got {p!r}")
    if p <= 0.0 or p >= 1.0:
        raise ValueError(f"p must be strictly in (0, 1), got {p!r}")
    a = (-3.969683028665376e+01, 2.209460984245205e+02, -2.759285104469687e+02,
         1.383577518672690e+02, -3.066479806614716e+01, 2.506628277459239e+00)
    b = (-5.447609879822406e+01, 1.615858368580409e+02, -1.556989798598866e+02,
         6.680131188771972e+01, -1.328068155288572e+01)
    c = (-7.784894002430293e-03, -3.223964580411365e-01, -2.400758277161838e+00,
         -2.549732539343734e+00, 4.374664141464968e+00, 2.938163982698783e+00)
    d = (7.784695709041462e-03, 3.224671290700398e-01, 2.445134137142996e+00,
         3.754408661907416e+00)
    p_low = 0.02425
    p_high = 1.0 - p_low
    if p < p_low:
        q = math.sqrt(-2.0 * math.log(p))
        x = (((((c[0] * q + c[1]) * q + c[2]) * q + c[3]) * q + c[4]) * q + c[5]) / (
            (((d[0] * q + d[1]) * q + d[2]) * q + d[3]) * q + 1.0)
    elif p <= p_high:
        q = p - 0.5
        r = q * q
        x = (((((a[0] * r + a[1]) * r + a[2]) * r + a[3]) * r + a[4]) * r + a[5]) * q / (
            ((((b[0] * r + b[1]) * r + b[2]) * r + b[3]) * r + b[4]) * r + 1.0)
    else:
        q = math.sqrt(-2.0 * math.log1p(-p))
        x = -(((((c[0] * q + c[1]) * q + c[2]) * q + c[3]) * q + c[4]) * q + c[5]) / (
            (((d[0] * q + d[1]) * q + d[2]) * q + d[3]) * q + 1.0)
    if abs(x) < 37.0:
        e = 0.5 * (1.0 + math.erf(x / math.sqrt(2.0))) - p
        u = e * math.sqrt(2.0 * math.pi) * math.exp(x * x / 2.0)
        x = x - u / (1.0 + x * u / 2.0)
    return x


# ── VaR / CVaR ───────────────────────────────────────────────────────────────────────


def value_at_risk(returns: Sequence[float], alpha: float = 0.05, *, method: str = "historical") -> float | None:
    """Value-at-Risk at tail probability ``alpha`` — POSITIVE loss magnitude (fraction of the unit).

    ``alpha`` is the TAIL probability (0.05 = worst 5%); a 95%-confidence VaR is ``alpha=0.05``.
    ``returns`` are per-period signed returns (e.g. 0.01 = +1%). Output is the loss NOT exceeded with
    probability ``alpha`` expressed as a positive number (3% VaR → returns -0.03 as 0.03). A NEGATIVE
    VaR is possible (a sample whose alpha-quantile is itself a gain) and is returned as-is (honest — the
    tail simply isn't a loss at that alpha).

    ``method``:
      - "historical" (default): -(alpha-quantile) of the empirical sample (linear-interpolated, numpy
        parity). Needs >= 30 finite returns (V2 floor); fewer → None (do not fabricate a tail).
      - "parametric": Gaussian -mu + z_{1-alpha}·sigma (sample mean/stdev). Same 30-obs floor.

    Raises for alpha outside (0,1); honest-None on too-small / degenerate samples.
    """
    if not (_finite(alpha) and 0.0 < alpha < 1.0):
        raise ValueError(f"alpha must be in (0, 1), got {alpha!r}")
    if method not in ("historical", "parametric"):
        raise ValueError(f"method must be 'historical' or 'parametric', got {method!r}")
    vals = list(returns)
    if len(vals) < _MIN_TAIL_OBS:
        return None
    for r in vals:
        if not _finite(r):
            raise ValueError(f"returns must be finite numbers, got {r!r}")
    if method == "historical":
        svals = sorted(vals)
        q = _percentile_linear(svals, alpha)  # the alpha-quantile (a low/loss return)
        return -q
    # parametric (Gaussian)
    mean = statistics.fmean(vals)
    sd = statistics.stdev(vals)  # ddof=1
    if not (math.isfinite(sd) and sd > 0.0):
        return None
    z = _norm_ppf(1.0 - alpha)  # positive (upper quantile)
    return -mean + z * sd


def conditional_value_at_risk(
    returns: Sequence[float], alpha: float = 0.05, *, method: str = "historical"
) -> float | None:
    """Conditional VaR (Expected Shortfall) at tail probability ``alpha`` — POSITIVE loss magnitude.

    CVaR = the MEAN loss in the worst-``alpha`` tail (Rockafellar-Uryasev 2000), always >= VaR.
    Reported as a positive number with the same sign convention as ``value_at_risk``.

    ``method``:
      - "historical": -mean(returns ≤ the alpha-quantile threshold) (V2 ``calculate_cvar`` parity). If the
        tail set is empty (can happen only for degenerate ties at the threshold), falls back to VaR.
      - "parametric": Gaussian -mu + sigma·φ(z_{1-alpha})/alpha (closed form; V2 parity).

    Needs >= 30 finite returns (V2 floor); fewer → None. Raises for alpha outside (0,1).
    """
    if not (_finite(alpha) and 0.0 < alpha < 1.0):
        raise ValueError(f"alpha must be in (0, 1), got {alpha!r}")
    if method not in ("historical", "parametric"):
        raise ValueError(f"method must be 'historical' or 'parametric', got {method!r}")
    vals = list(returns)
    if len(vals) < _MIN_TAIL_OBS:
        return None
    for r in vals:
        if not _finite(r):
            raise ValueError(f"returns must be finite numbers, got {r!r}")
    if method == "historical":
        svals = sorted(vals)
        threshold = _percentile_linear(svals, alpha)  # alpha-quantile return (loss side)
        tail = [r for r in svals if r <= threshold]
        if not tail:
            return -threshold  # degenerate (no point at/below threshold) → fall back to VaR
        return -statistics.fmean(tail)
    # parametric (Gaussian closed form)
    mean = statistics.fmean(vals)
    sd = statistics.stdev(vals)  # ddof=1
    if not (math.isfinite(sd) and sd > 0.0):
        return None
    z = _norm_ppf(1.0 - alpha)
    return -mean + sd * _norm_pdf(z) / alpha


# ── Drawdown ─────────────────────────────────────────────────────────────────────────


def returns_to_equity(
    returns: Sequence[float], *, start: float = 1.0, include_start: bool = False
) -> list[float]:
    """Compound a per-period return series into a cumulative equity curve (start default 1.0).

    equity[t] = start · Π_{i<=t} (1 + return_i). Returns are signed fractions (0.01 = +1%). By default
    the output has the SAME length as ``returns`` (no leading ``start`` point — element t is the equity
    AFTER period t). With ``include_start=True`` the ``start`` origin is PREPENDED so the curve is
    ``[start, eq_0, eq_1, …]`` (length ``len(returns)+1``) — pass this when feeding ``max_drawdown`` so
    a FIRST-PERIOD loss is measured as a drawdown from the initial capital instead of silently becoming
    the running peak. Raises on a non-finite return or a return <= -1 (a -100%+ period would zero/flip
    the curve — a caller bug, fail loud).
    """
    out: list[float] = [float(start)] if include_start else []
    eq = float(start)
    for r in returns:
        if not _finite(r):
            raise ValueError(f"returns must be finite numbers, got {r!r}")
        if r <= -1.0:
            raise ValueError(f"return <= -100% wipes the curve, got {r!r}")
        eq *= (1.0 + r)
        out.append(eq)
    return out


def max_drawdown(equity_curve: Sequence[float]) -> float:
    """Maximum peak-to-trough decline of an equity curve, as a NON-NEGATIVE fraction.

    For each point, the drawdown = (equity - running_peak) / running_peak <= 0; the max drawdown is
    the magnitude of the deepest such trough (V2 ``drawdown_state`` peak-to-trough). A monotonically
    rising curve → 0.0. Returns 0.0 for an empty curve (no drawdown to measure — honest).

    ``equity_curve`` is an ABSOLUTE equity/level series (use ``returns_to_equity`` first if you have a
    return series). Raises on a non-finite or non-positive level (a peak of 0 has no defined % decline).
    """
    vals = list(equity_curve)
    if not vals:
        return 0.0
    for v in vals:
        if not (_finite(v) and v > 0.0):
            raise ValueError(f"equity levels must be finite > 0, got {v!r}")
    peak = vals[0]
    worst = 0.0
    for v in vals:
        if v > peak:
            peak = v
        dd = (v - peak) / peak  # <= 0
        if dd < worst:
            worst = dd
    return -worst  # non-negative magnitude


# ── Bridgewater de-risk throttle (V2 drawdown_state.compute_throttle) ─────────────────

# (drawdown_floor_inclusive, throttle, regime). Evaluated top-down; the first floor the (negative)
# drawdown is >= maps. VERBATIM thresholds from V2 ``_DD_LEVELS`` / ``compute_throttle``.
_THROTTLE_LEVELS: tuple[tuple[float, float, str], ...] = (
    (-0.05, 1.00, "normal"),
    (-0.10, 0.70, "caution"),
    (-0.15, 0.50, "half"),
    (-0.20, 0.25, "quarter"),
)


@dataclass(frozen=True)
class ThrottleState:
    multiplier: float
    regime: str

    def to_dict(self) -> dict:
        return {"multiplier": self.multiplier, "regime": self.regime}


def drawdown_throttle(dd_pct: float) -> ThrottleState:
    """Bridgewater de-risk multiplier from a (signed, NEGATIVE) drawdown fraction (V2 parity).

    ``dd_pct`` is a SIGNED drawdown fraction: 0 or positive (at/above peak) → 1.0 (normal); -0.12
    (-12% from peak) → 0.70; deeper buckets shrink the multiplier; below -20% → 0.0 (stop new entries).
    The map is monotonic non-increasing in drawdown DEPTH. NaN/None-like (non-finite) → normal 1.0
    (graceful, mirrors V2). This is the size SCALER a sizer would multiply by — reported here, never
    auto-applied to the live path (§G).

    Note the sign: pass the SIGNED drawdown (negative). If you have a magnitude from ``max_drawdown``
    (non-negative), negate it first.
    """
    if not _finite(dd_pct):
        return ThrottleState(1.0, "normal")
    for floor_inclusive, mult, regime in _THROTTLE_LEVELS:
        if dd_pct >= floor_inclusive:
            return ThrottleState(mult, regime)
    return ThrottleState(0.0, "stop")


__all__ = [
    "ThrottleState",
    "conditional_value_at_risk",
    "drawdown_throttle",
    "max_drawdown",
    "returns_to_equity",
    "value_at_risk",
]
