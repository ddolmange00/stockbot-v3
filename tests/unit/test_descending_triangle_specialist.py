"""Tests for the pure Descending-Triangle detector (specialists/descending_triangle.py).

Synthetic daily-bar fixtures only — no I/O. Verifies the structural verdict, honest-None vs
analyzable-non-pattern, the geometry gates (flat floor, falling resistance, convergence), and
breakdown state. The MA warm-up bars sit OUTSIDE the base_window(130) so the triangle structure
occupies the structure window. The zigzag confirms swings only after an ATR-scaled reversal, so
each oscillation leg must travel far enough (~>=5%) and span >= min_leg_bars(3) to register a
confirmed pivot. This is the BEARISH mirror of the ascending-triangle fixtures: the warm-up
DECLINES into the base (so the latest close sits below both MAs = downtrend context), the troughs
are FLAT, and the peaks step DOWN.
"""
from __future__ import annotations

from dataclasses import dataclass

import pytest

from stockbot.strategies.signals.specialists.descending_triangle import (
    DescendingTriangleParams,
    detect_descending_triangle,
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
    floor=100.0,
    floors=None,
    highs=(132.0, 122.0, 114.0),
    leg_n=8,
    final_to=105.0,
    warmup_from=180.0,
    warmup_n=95,
):
    """Build a descending triangle: MA warm-up (outside the structure) → sawtooth that repeatedly
    taps a FLAT floor(=floor) while the peaks step DOWN (highs[0]>highs[1]>...) → a final drift
    toward the floor.

    Each down-leg falls to `floor`, each up-leg rallies to the next-lower high. leg_n bars per leg
    (>= min_leg_bars) and the ~10-30% excursions clear the ATR reversal so the zigzag confirms a
    swing LOW at the floor and a swing HIGH at each falling peak. warmup_n is long enough that the
    total bar count clears min_bars(151) AND the ma_slow(150) warm-up is real. The warm-up DECLINES
    (warmup_from -> highs[0]) so the latest close ends up below both MAs (downtrend context).
    """
    # `floors` (optional) overrides the per-leg floor so a NON-flat (e.g. rising) floor can be
    # built; default = the same flat `floor` every leg.
    bottoms = list(floors) if floors is not None else [floor] * (len(highs) + 1)
    b: list[_Bar] = []
    _seg(b, warmup_from, highs[0], warmup_n)   # MA warm-up (monotone decline into the base)
    prev = highs[0]
    for i, hi in enumerate(highs):
        _seg(b, prev, bottoms[i], leg_n)       # sell off to the floor -> swing LOW
        _seg(b, bottoms[i], hi, leg_n)         # rally to the (falling) peak -> swing HIGH
        prev = hi
    _seg(b, prev, bottoms[-1], leg_n)          # final sell-off to the floor (one more floor tap)
    _seg(b, bottoms[-1], final_to, max(1, leg_n // 2))  # drift just above the floor (coiling)
    return b


# --------------------------------------------------------------------------- #
def test_detects_clean_descending_triangle() -> None:
    r = detect_descending_triangle(_build())
    assert r is not None
    assert r.is_descending_triangle, f"reasons={r.reasons}"
    assert r.support > 0
    assert r.resistance > 0
    assert r.resistance > r.support               # still room to the apex
    assert r.top_slope_pct_per_bar < 0            # resistance is falling
    assert r.swing_high_count >= 2 and r.swing_low_count >= 2
    assert r.convergence_ratio > 1.0              # range narrowed


def test_detects_breakdown() -> None:
    # latest completed close drops BELOW the flat floor -> breakdown=True, near_support=False
    r = detect_descending_triangle(_build(final_to=94.0))
    assert r is not None
    assert r.breakdown
    assert not r.near_support
    assert r.support_distance_pct < 0             # close is below support


def test_none_on_insufficient_bars() -> None:
    bars: list[_Bar] = []
    _seg(bars, 160, 100, 50)  # < min_bars(151)
    assert detect_descending_triangle(bars) is None


def test_none_when_too_few_swings() -> None:
    # a clean monotone downtrend has no oscillation -> too few confirmed swing highs/lows -> None
    bars: list[_Bar] = []
    _seg(bars, 200, 40, 200)
    r = detect_descending_triangle(bars)
    assert r is None


def test_non_flat_floor_rejected() -> None:
    # the floor RISES leg over leg (88->94->99) instead of clustering flat. With falling highs this
    # is a symmetric triangle, NOT a descending one -> analyzable False with a floor-flatness/slope
    # reason (not None).
    r = detect_descending_triangle(
        _build(floors=(88.0, 94.0, 99.0, 102.0), highs=(140.0, 128.0, 118.0), final_to=104.0),
    )
    assert r is not None
    assert not r.is_descending_triangle
    assert ("floor_not_flat" in r.reasons) or ("floor_sloping" in r.reasons)


def test_flat_resistance_rejected() -> None:
    # the peaks do NOT step down (all at the same high) -> top_not_falling -> analyzable False
    r = detect_descending_triangle(_build(highs=(125.0, 125.0, 125.0)))
    assert r is not None
    assert not r.is_descending_triangle
    assert "top_not_falling" in r.reasons


def test_detects_when_structure_starts_with_a_lower_high() -> None:
    # A real descending triangle may START with the first lower-high (no leading swing low). The
    # boundary-phantom handling must never delete a legitimate first swing high — otherwise this
    # clean two-lower-high / two-flat-low structure is a false negative. (Regression for the
    # over-broad "highs after first swing low" kind-ordering filter, which would drop the first
    # high.)
    # Each rally/sell-off leg is a LARGE excursion (>=15%) so every pivot is a GENUINELY confirmed
    # zigzag swing in full history (not a truncation artifact). The structure's first in-window
    # pivot is the lower-high at ~150 (its preceding low sits OFF-window), so it lands near the
    # window's leading edge and must survive.
    bars: list[_Bar] = []
    _seg(bars, 200.0, 100.0, 70)   # decline into a low (this low is OFF the base window)
    _seg(bars, 100.0, 150.0, 30)   # big rally -> FIRST lower-HIGH (in-window leading-edge pivot)
    _seg(bars, 150.0, 100.0, 30)   # sell-off -> swing LOW (flat floor)
    _seg(bars, 100.0, 130.0, 30)   # rally -> lower swing HIGH
    _seg(bars, 130.0, 100.0, 30)   # sell-off -> swing LOW (flat floor)
    _seg(bars, 100.0, 116.0, 15)   # rally -> lower swing HIGH
    _seg(bars, 116.0, 100.0, 15)   # sell-off -> swing LOW (flat floor)
    _seg(bars, 100.0, 104.0, 8)    # coil up off the floor
    r = detect_descending_triangle(bars)
    assert r is not None
    assert r.swing_high_count >= 2, f"first lower-high was wrongly dropped: {r.swing_high_count}"
    assert r.swing_low_count >= 2
    assert r.is_descending_triangle, f"reasons={r.reasons}"
    assert r.top_slope_pct_per_bar < 0
    assert r.resistance > r.support


def test_window_truncation_phantom_not_a_false_positive() -> None:
    # The base window cuts THROUGH a steep decline: the seed bar at the window's leading edge sits
    # mid-leg at ~140, far below the real off-window peak (~179). A naive detector that runs the
    # zigzag on the truncated window alone would mislabel that mid-leg price as a "lower high" and
    # fabricate a descending triangle (FALSE POSITIVE). Detecting over full history with pre-base
    # context confirms the in-window highs are real, so the boundary artifact never appears — only
    # one real high lies inside the window -> honest-None, NOT a fabricated pattern.
    bars: list[_Bar] = []
    _seg(bars, 180.0, 140.0, 21)   # steep decline; window will cut here (peak 179 lands off-base)
    _seg(bars, 140.0, 140.0, 1)
    _seg(bars, 140.0, 100.0, 30)   # continue down to the floor -> real swing LOW
    _seg(bars, 100.0, 126.0, 40)   # rally -> the only REAL in-window swing HIGH
    _seg(bars, 126.0, 100.0, 40)   # back to the floor -> swing LOW
    _seg(bars, 100.0, 104.0, 19)   # coil off the floor
    r = detect_descending_triangle(bars)
    # one genuine in-window high => too few confirmed highs to fit a falling line => honest-None
    assert r is None


def test_params_override() -> None:
    # demand a steeper falling resistance than this fixture provides -> flips the verdict
    # (config-driven, no magic numbers baked into the detector).
    strict = DescendingTriangleParams(top_slope_max_pct_per_bar=-0.10)
    r = detect_descending_triangle(_build(), strict)
    assert r is not None
    assert not r.is_descending_triangle
    assert "top_not_falling" in r.reasons


@pytest.mark.parametrize(
    "kwargs",
    [
        {"max_highs_considered": -999},   # negative anchor -> empty slice -> div-by-zero (guarded)
        {"max_lows_considered": 0},       # zero anchor -> empty slice -> div-by-zero (guarded)
        {"max_lows_considered": 1},       # single anchor -> spread/slope identically 0 -> fake flat
        {"max_highs_considered": 1},      # single anchor -> slope identically 0 -> fake "falling"
        {"min_bars": 0},                  # non-positive window
        {"min_swing_highs": 1},           # < 2 cannot fit a trendline
        {"confirm_pct": -0.01},           # negative -> would INVERT the breakdown test
        {"floor_level_tol_pct": float("nan")},  # non-finite -> would silently bypass a gate
        {"top_slope_max_pct_per_bar": float("inf")},  # non-finite threshold
        {"top_slope_max_pct_per_bar": 0.0},   # >=0 -> flat top would be mislabeled as falling
        {"top_slope_max_pct_per_bar": 0.01},  # positive -> a RISING top would pass "is falling"
    ],
)
def test_params_fail_closed_on_degenerate(kwargs) -> None:
    # Degenerate params must raise loudly at construction (fail-closed), never silently fabricate a
    # pattern or crash with a raw ZeroDivisionError deep in the detector.
    with pytest.raises(ValueError):
        DescendingTriangleParams(**kwargs)


def test_negative_top_slope_threshold_is_allowed() -> None:
    # top_slope_max_pct_per_bar is INTENTIONALLY negative (the resistance must fall) — the
    # non-negativity check must NOT reject the legitimate default/negative value.
    DescendingTriangleParams(top_slope_max_pct_per_bar=-0.05)  # must not raise
