"""Tests for the pure Rounding-Bottom / Saucer detector (specialists/rounding_bottom.py).

Synthetic daily-bar fixtures only — no I/O. Verifies the structural verdict (a convex-up gentle
saucer), honest-None vs analyzable-non-pattern, and the geometry gates (convex curvature, gentle
flat middle, V-rejection, depth band, right-side recovery toward the rim). The detector smooths the
close over smooth_window(5) before fitting, so fixtures are built long enough (>= min_bars) for the
smoothing warm-up and the three FIXED regions of the base window to be populated.
"""
from __future__ import annotations

from dataclasses import dataclass

import pytest

from stockbot.strategies.signals.specialists.rounding_bottom import (
    RoundingBottomParams,
    detect_rounding_bottom,
)


@dataclass
class _Bar:
    date: str
    open: float
    high: float
    low: float
    close: float
    volume: float


def _push(bars, c, vol=1000.0, rng=0.004):
    """Append one bar with close c and a small intrabar range, opening at the prior close."""
    o = bars[-1].close if bars else c
    hi = max(o, c) * (1 + rng)
    lo = min(o, c) * (1 - rng)
    bars.append(_Bar(f"d{len(bars)}", o, hi, lo, c, vol))
    return bars


def _seg(bars, c0, c1, n, vol=1000.0, rng=0.004):
    """Append n bars whose close moves linearly c0 -> c1 (used for the warm-up lead-in)."""
    for i in range(1, n + 1):
        _push(bars, c0 + (c1 - c0) * i / n, vol=vol, rng=rng)
    return bars


def _saucer(bars, rim, low, n, vol=1000.0, rng=0.004):
    """Append n bars tracing a symmetric convex-up U: close = low at the middle, rising to ~rim at
    both ends via a parabola. Produces a genuine bowl (a > 0) with a gentle flat bottom and slow
    decline / rise on the sides — the textbook saucer."""
    depth = rim - low
    half = (n - 1) / 2.0
    for i in range(n):
        # parabola peaking (=rim) at the two ends, minimum (=low) at the centre
        frac = ((i - half) / half) ** 2 if half > 0 else 0.0
        _push(bars, low + depth * frac, vol=vol, rng=rng)
    return bars


def _build(*, rim=100.0, low=78.0, saucer_n=110, last=99.0, warm_n=15, vol=1000.0):
    """Build: short MA warm-up (outside the base window) → a long convex-up saucer that ends near the
    rim → an optional final nudge to set the latest close (rim proximity / reclaim).

    saucer_n(110) + warm_n(15) = 125 bars > min_bars(121); the saucer fills the base_window(120), so
    the left third declines, the middle flattens, the right third recovers toward the rim."""
    b: list[_Bar] = []
    _seg(b, low, rim, warm_n, vol=vol)        # warm-up lead-in (smoothing lead bars, outside base)
    _saucer(b, rim, low, saucer_n, vol=vol)   # the saucer itself
    if last is not None:
        _push(b, last, vol=vol)               # final bar sets the "now" close (proximity / reclaim)
    return b


# --------------------------------------------------------------------------- #
# 1) clean saucer -> structural True
def test_detects_clean_rounding_bottom() -> None:
    r = detect_rounding_bottom(_build())
    assert r is not None
    assert r.is_rounding_bottom, f"reasons={r.reasons}"
    assert r.curvature_norm > 0          # convex-up bowl
    assert r.left_slope_norm < 0         # left side declines
    assert r.right_slope_norm > 0        # right side rises
    # key levels: resistance = left rim, support = saucer low
    assert r.left_rim > r.saucer_low
    assert 0.12 <= r.depth_pct <= 0.50
    assert r.right_recovery_frac >= 0.50
    assert r.turnover_krw > 0            # liquidity FACT measured (not gated here)
    assert r.direction == "bullish"


def test_near_rim_state_when_close_below_rim() -> None:
    # the saucer ends just under the rim → near_rim (forming setup, not yet reclaimed)
    r = detect_rounding_bottom(_build(last=99.0))
    assert r is not None
    assert r.state in ("near_rim", "forming")
    assert r.rim_distance_pct >= 0       # close at/below the rim


def test_broken_out_when_close_reclaims_rim() -> None:
    # the latest close pops above the left rim → broken_out (rim reclaim)
    r = detect_rounding_bottom(_build(last=103.0))
    assert r is not None
    assert r.broken_out
    assert r.state == "broken_out"
    assert r.rim_distance_pct < 0


# 2) honest-None: insufficient / invalid data
def test_none_on_insufficient_bars() -> None:
    bars: list[_Bar] = []
    _seg(bars, 80, 100, 40)  # < min_bars(121)
    assert detect_rounding_bottom(bars) is None


def test_none_on_corrupt_bar() -> None:
    bars = _build()
    bars[60].high = bars[60].low - 1.0  # high < low -> invalid
    assert detect_rounding_bottom(bars) is None


# 3) analyzable non-pattern: result with is_rounding_bottom=False + reason
def test_v_shape_rejected() -> None:
    # a sharp V: long flat high, a fast DEEP narrow trough confined to the middle third, then a fast
    # rebound back to the high. The middle-third price swing is huge vs the depth (~0.9) and the mid
    # slope is steep — both V-rejection gates fire. NOT a gentle saucer.
    b: list[_Bar] = []
    _seg(b, 100, 100, 10)       # warm-up flat high (smoothing lead, outside the base window)
    _seg(b, 100, 100, 32)       # flat high (left side, inside the base)
    _seg(b, 100, 55, 18)        # fast steep decline into a deep narrow trough
    _seg(b, 55, 100, 18)        # fast steep rebound
    _seg(b, 100, 100, 46)       # flat high (right side)
    r = detect_rounding_bottom(b)
    assert r is not None
    assert not r.is_rounding_bottom
    assert "v_shaped_middle" in r.reasons
    assert "middle_not_flat" in r.reasons


def test_step_trough_in_side_thirds_rejected() -> None:
    # Codex MAJOR repro: a sharp decline+rebound pushed OUT into the LEFT/RIGHT thirds leaves the
    # middle third dead-flat, so a middle-only V check passes. The curvature-concentration gate
    # (bend per unit depth) catches it — a step-trough crams far more curvature into its shoulders
    # than a smooth parabolic saucer of the same depth.
    b: list[_Bar] = []
    _seg(b, 100, 100, 4)        # warm-up
    _seg(b, 100, 100, 20)       # left flat (left third)
    _seg(b, 100, 75, 14)        # steep decline (still inside the left third)
    _seg(b, 75, 75, 52)         # dead-flat bottom (middle third)
    _seg(b, 75, 100, 14)        # steep rebound (right third)
    _seg(b, 100, 100, 20)       # right flat
    r = detect_rounding_bottom(b)
    assert r is not None
    assert not r.is_rounding_bottom, f"reasons={r.reasons}"
    assert "bend_too_concentrated" in r.reasons
    # the clean saucer's bend is well under the cap; this step-trough is over it
    assert r.curvature_vs_depth > RoundingBottomParams().max_curvature_vs_depth


def test_clean_saucer_bend_under_cap() -> None:
    # the genuine saucer's curvature-per-depth stays comfortably below the concentration cap
    r = detect_rounding_bottom(_build())
    assert r is not None
    assert r.is_rounding_bottom, f"reasons={r.reasons}"
    assert r.curvature_vs_depth <= RoundingBottomParams().max_curvature_vs_depth


def test_sideways_drift_rejected_not_convex() -> None:
    # a flat sideways range has ~no curvature (not convex-up) and ~no depth → rejected.
    b: list[_Bar] = []
    _seg(b, 100, 100, 140, rng=0.01)  # flat noise, plenty of bars
    r = detect_rounding_bottom(b)
    assert r is not None
    assert not r.is_rounding_bottom
    # a flat range fails depth and/or convexity
    assert "not_convex" in r.reasons or "depth_out_of_range" in r.reasons


def test_no_right_recovery_rejected() -> None:
    # left declines and the bottom flattens, but the right side never climbs back toward the rim
    # (it stays near the lows) → right_not_recovered (still a falling/basing stock, not a ripe saucer)
    b: list[_Bar] = []
    _seg(b, 90, 100, 15)          # warm-up into the rim
    _seg(b, 100, 78, 70)          # long slow decline (left + flatten)
    _seg(b, 78, 80, 50)           # right side barely lifts off the low
    r = detect_rounding_bottom(b)
    assert r is not None
    assert not r.is_rounding_bottom
    assert "right_not_recovered" in r.reasons


# 4) params override flips the verdict (config-driven, no magic numbers)
def test_params_override_requires_deeper_saucer() -> None:
    # demand a >= 40% saucer depth → this ~22% saucer fails on depth
    strict = RoundingBottomParams(min_depth_pct=0.40)
    r = detect_rounding_bottom(_build(), strict)
    assert r is not None
    assert not r.is_rounding_bottom
    assert "depth_out_of_range" in r.reasons


def test_params_override_requires_stronger_curvature() -> None:
    # demand an extreme curvature floor → flips the clean saucer to not_convex
    strict = RoundingBottomParams(min_curvature_norm=1.0e-2)
    r = detect_rounding_bottom(_build(), strict)
    assert r is not None
    assert not r.is_rounding_bottom
    assert "not_convex" in r.reasons


# 5) fail-closed param validation (double-bottom 동형: NaN/inf threshold would silently bypass a gate)
def test_nonfinite_param_rejected() -> None:
    with pytest.raises(ValueError):
        RoundingBottomParams(min_depth_pct=float("nan"))


def test_zero_window_rejected() -> None:
    with pytest.raises(ValueError):
        RoundingBottomParams(base_window=0)


def test_inverted_depth_band_rejected() -> None:
    with pytest.raises(ValueError):
        RoundingBottomParams(min_depth_pct=0.50, max_depth_pct=0.10)


def test_region_fracs_must_leave_a_middle() -> None:
    with pytest.raises(ValueError):
        RoundingBottomParams(left_frac=0.6, right_frac=0.5)


def test_min_bars_below_smoothing_lead_rejected() -> None:
    # min_bars must cover base_window + smooth_window - 1 so the first base bar can be smoothed
    with pytest.raises(ValueError):
        RoundingBottomParams(min_bars=121, base_window=120, smooth_window=5)


def test_non_int_window_rejected() -> None:
    # a non-int window would crash deep inside detect (slice indices) — fail-closed at construction
    with pytest.raises(ValueError):
        RoundingBottomParams(smooth_window=1.5)  # type: ignore[arg-type]


def test_turnover_no_inf_leak_on_overflow() -> None:
    # close*volume can overflow to inf even with finite factors; the median turnover must stay finite
    # (no NaN/inf leakage into the Result). A huge volume on every bar would overflow the product.
    import math as _math

    bars = _build()
    for bar in bars:
        bar.volume = 1.0e308
    r = detect_rounding_bottom(bars)
    assert r is not None
    assert _math.isfinite(r.turnover_krw)


def test_subnormal_prices_return_none_no_inf_leak() -> None:
    # Codex MAJOR repro: subnormal-but-finite rim/depth (~1e-309) pass bars_finite_valid, but a finite
    # close/high against that tiny base overflows the rim/depth ratios to ±inf. A non-finite verdict-
    # input must yield honest-None (never a fabricated Result with inf facts that also flip a gate).
    b: list[_Bar] = []
    _seg(b, 1e-308, 1e-308, 4)
    _seg(b, 1e-308, 6e-309, 40)
    _seg(b, 6e-309, 5e-309, 40)
    _seg(b, 5e-309, 200.0, 40)
    assert detect_rounding_bottom(b) is None


def test_all_result_facts_finite_on_clean_saucer() -> None:
    # the no-NaN/inf contract: a valid saucer's Result carries only finite measured floats.
    import math as _math

    r = detect_rounding_bottom(_build())
    assert r is not None
    for name in (
        "rim_distance_pct", "depth_pct", "curvature_norm", "curvature_vs_depth",
        "left_slope_norm", "mid_slope_norm", "right_slope_norm",
        "mid_swing_vs_depth", "right_recovery_frac", "turnover_krw",
    ):
        assert _math.isfinite(getattr(r, name)), name
