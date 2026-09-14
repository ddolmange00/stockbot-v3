"""Tests for the pure Ascending-Triangle detector (specialists/ascending_triangle.py).

Synthetic daily-bar fixtures only — no I/O. Verifies the structural verdict, honest-None vs
analyzable-non-pattern, the geometry gates (flat top, rising support, convergence), and breakout
state. The MA warm-up bars sit OUTSIDE the base_window(130) so the triangle structure occupies the
structure window. The zigzag confirms swings only after an ATR-scaled reversal, so each oscillation
leg must travel far enough (~>=5%) and span >= min_leg_bars(3) to register a confirmed pivot.
"""
from __future__ import annotations

from dataclasses import dataclass

from stockbot.strategies.signals.specialists.ascending_triangle import (
    AscendingTriangleParams,
    detect_ascending_triangle,
)


@dataclass
class _Bar:
    date: str
    open: float
    high: float
    low: float
    close: float
    volume: float


def _seg(bars, c0, c1, n, vol=1000.0, rng=0.004):
    """Append n bars whose close moves linearly c0->c1 (highs/lows hug the close)."""
    for i in range(1, n + 1):
        c = c0 + (c1 - c0) * i / n
        o = bars[-1].close if bars else c
        hi = max(o, c) * (1 + rng)
        lo = min(o, c) * (1 - rng)
        bars.append(_Bar(f"d{len(bars)}", o, hi, lo, c, vol))
    return bars


def _build(
    *,
    top=100.0,
    tops=None,
    lows=(82.0, 88.0, 93.0),
    leg_n=8,
    final_to=96.0,
    warmup_to=80.0,
    warmup_n=95,
):
    """Build an ascending triangle: MA warm-up (outside the structure) → sawtooth that repeatedly
    taps a FLAT top(=top) while the troughs step UP (lows[0]<lows[1]<...) → a final drift toward
    the top.

    Each up-leg rallies to `top`, each down-leg falls to the next-higher low. leg_n bars per leg
    (>= min_leg_bars) and the ~5-18% excursions clear the ATR reversal so the zigzag confirms a
    swing HIGH at the top and a swing LOW at each rising trough. warmup_n is long enough that the
    total bar count clears min_bars(151) AND the ma_slow(150) warm-up is real.
    """
    # `tops` (optional) overrides the per-leg ceiling so a NON-flat (e.g. descending) top can be
    # built; default = the same flat `top` every leg.
    ceilings = list(tops) if tops is not None else [top] * (len(lows) + 1)
    b: list[_Bar] = []
    _seg(b, 55, warmup_to, warmup_n)        # MA warm-up (monotone rise into the base)
    prev = warmup_to
    for i, lo in enumerate(lows):
        _seg(b, prev, ceilings[i], leg_n)   # rally to the ceiling -> swing HIGH
        _seg(b, ceilings[i], lo, leg_n)     # pull back to the (rising) trough -> swing LOW
        prev = lo
    _seg(b, prev, ceilings[-1], leg_n)      # final rally to the ceiling (one more top tap)
    _seg(b, ceilings[-1], final_to, max(1, leg_n // 2))  # drift just under the top (coiling)
    return b


# --------------------------------------------------------------------------- #
def test_detects_clean_ascending_triangle() -> None:
    r = detect_ascending_triangle(_build())
    assert r is not None
    assert r.is_ascending_triangle, f"reasons={r.reasons}"
    assert r.resistance > 0
    assert r.support > 0
    assert r.support < r.resistance               # still room to the apex
    assert r.support_slope_pct_per_bar > 0        # support is rising
    assert r.swing_high_count >= 2 and r.swing_low_count >= 2
    assert r.convergence_ratio > 1.0              # range narrowed


def test_detects_breakout() -> None:
    # latest completed close pokes ABOVE the flat top -> breakout=True, near_resistance=False
    r = detect_ascending_triangle(_build(final_to=104.0))
    assert r is not None
    assert r.breakout
    assert not r.near_resistance
    assert r.resistance_distance_pct < 0          # close is above resistance


def test_none_on_insufficient_bars() -> None:
    bars: list[_Bar] = []
    _seg(bars, 40, 100, 50)  # < min_bars(151)
    assert detect_ascending_triangle(bars) is None


def test_none_when_too_few_swings() -> None:
    # a clean monotone uptrend has no oscillation -> too few confirmed swing highs/lows -> None
    bars: list[_Bar] = []
    _seg(bars, 40, 160, 200)
    r = detect_ascending_triangle(bars)
    assert r is None


def test_non_flat_top_rejected() -> None:
    # the ceiling DESCENDS leg over leg (110->105->100->96) instead of clustering flat. With rising
    # lows this is a symmetric/descending triangle, NOT an ascending one -> analyzable False with a
    # top-flatness/slope reason (not None).
    r = detect_ascending_triangle(
        _build(tops=(110.0, 105.0, 100.0, 96.0), lows=(70.0, 78.0, 85.0), final_to=93.0),
    )
    assert r is not None
    assert not r.is_ascending_triangle
    assert ("top_not_flat" in r.reasons) or ("top_sloping" in r.reasons)


def test_flat_support_rejected() -> None:
    # the troughs do NOT step up (all at the same low) -> support_not_rising -> analyzable False
    r = detect_ascending_triangle(_build(lows=(85.0, 85.0, 85.0)))
    assert r is not None
    assert not r.is_ascending_triangle
    assert "support_not_rising" in r.reasons


def test_params_override() -> None:
    # demand a steeper rising support than this fixture provides -> flips the verdict
    # (config-driven, no magic numbers baked into the detector).
    strict = AscendingTriangleParams(support_slope_min_pct_per_bar=0.10)
    r = detect_ascending_triangle(_build(), strict)
    assert r is not None
    assert not r.is_ascending_triangle
    assert "support_not_rising" in r.reasons
