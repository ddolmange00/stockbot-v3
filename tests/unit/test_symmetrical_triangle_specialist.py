"""Tests for the pure Symmetrical-Triangle detector (specialists/symmetrical_triangle.py).

Synthetic daily-bar fixtures only — no I/O. Verifies the structural verdict (converging
descending-top / ascending-bottom coil), the NEUTRAL breakout-direction (up/down read only from the
last close), honest-None vs analyzable-non-pattern, and the convergence / slope-sign gates.

The warm-up bars form a HIGH PLATEAU near the FIRST swing high (the triangle top) so that (a) the
trailing window holds enough bars and (b) no warm-up bar pokes below the rising lows — otherwise the
causal zigzag would confirm a spurious swing LOW at the trailing-window boundary (above the real
higher-lows) and invert the lower-trendline fit (falling_wedge fixture 동형 caveat).
"""
from __future__ import annotations

from dataclasses import dataclass

import pytest

from stockbot.strategies.signals.specialists.symmetrical_triangle import (
    SymmetricalTriangleParams,
    detect_symmetrical_triangle,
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
    """Append n bars whose close moves linearly c0->c1, with a small intrabar range."""
    for i in range(1, n + 1):
        c = c0 + (c1 - c0) * i / n
        o = bars[-1].close if bars else c
        hi = max(o, c) * (1 + rng)
        lo = min(o, c) * (1 - rng)
        bars.append(_Bar(f"d{len(bars)}", o, hi, lo, c, vol))
    return bars


def _build(*, final_to=170.0):
    """A clean CONVERGING symmetrical triangle:

    high plateau ~200 (warm-up, the triangle top) → swing HIGHS 200 → 188 → 178 (lower highs,
    falling) interleaved with swing LOWS 150 → 158 → 166 (higher lows, rising). The descending top
    and the ascending bottom pinch toward an apex ahead of price = a symmetrical triangle.
    ``final_to`` sets where the last leg drifts: ~170 = forming/near_apex inside the coil, 192 =
    breakout UP above the upper line, 152 = breakout DOWN below the lower line.
    """
    b: list[_Bar] = []
    _seg(b, 198, 200, 46)        # high plateau near the triangle top (warm-up, no bar below the lows)
    _seg(b, 200, 150, 8)         # L1 ~150 (first low)
    _seg(b, 150, 190, 8)         # H2 ~190 (lower high)
    _seg(b, 190, 156, 8)         # L2 ~156 (higher low)
    _seg(b, 156, 182, 8)         # H3 ~182 (lower high)
    _seg(b, 182, 162, 8)         # L3 ~162 (higher low)
    _seg(b, 162, final_to, 8)    # final leg toward / through one of the converging lines (apex ahead)
    return b


def _ascending_triangle():
    """An ASCENDING triangle (not symmetrical): FLAT top (~200 highs) + RISING lows. The upper line
    does not fall, so the symmetric-coil verdict must reject it on the upper-slope gate."""
    b: list[_Bar] = []
    _seg(b, 198, 200, 46)        # high plateau near the (flat) top
    _seg(b, 200, 150, 8)         # L1 150
    _seg(b, 150, 200, 8)         # H2 200 (flat top, NOT a lower high)
    _seg(b, 200, 162, 8)         # L2 162 (higher low)
    _seg(b, 162, 200, 8)         # H3 200 (flat top)
    _seg(b, 200, 174, 8)         # L3 174 (higher low)
    _seg(b, 174, 188, 8)
    return b


# -- happy path: clean converging symmetrical triangle -----------------------

def test_detects_clean_symmetrical_triangle() -> None:
    r = detect_symmetrical_triangle(_build())
    assert r is not None
    assert r.is_symmetrical_triangle, f"reasons={r.reasons}"
    assert r.reasons == []
    assert r.direction == "neutral"
    # descending top, ascending bottom
    assert r.lower_highs is True
    assert r.higher_lows is True
    assert r.upper_slope < 0.0 < r.lower_slope
    # the two lines pinch toward an apex
    assert r.width_contraction_ratio > 0.0
    # key levels: descending resistance above the rising support, apex still ahead
    assert r.upper_line_now > r.lower_line_now > 0.0
    assert r.swing_high_count >= 2 and r.swing_low_count >= 2
    assert 0.0 <= r.symmetry_ratio <= 1.0


def test_forming_no_breakout_neutral() -> None:
    # the final leg stays inside the coil → no breakout, direction None (neutral, unresolved).
    r = detect_symmetrical_triangle(_build(final_to=170.0))
    assert r is not None
    assert r.broken_out is False
    assert r.breakout_direction is None
    assert r.state in ("forming", "near_apex")
    # inside the coil: below the upper line and above the lower line
    assert r.upper_gap_pct < 0.0 < r.lower_gap_pct


def test_breakout_up_above_upper_line() -> None:
    # the final leg pushes the close above the descending upper line → breakout UP.
    r = detect_symmetrical_triangle(_build(final_to=192.0))
    assert r is not None
    assert r.is_symmetrical_triangle, f"reasons={r.reasons}"
    assert r.broken_out is True
    assert r.breakout_direction == "up"
    assert r.state == "broken_out"
    assert r.upper_gap_pct > SymmetricalTriangleParams().breakout_confirm_pct


def test_breakout_down_below_lower_line() -> None:
    # the final leg pushes the close below the rising lower line → breakout DOWN.
    r = detect_symmetrical_triangle(_build(final_to=152.0))
    assert r is not None
    assert r.is_symmetrical_triangle, f"reasons={r.reasons}"
    assert r.broken_out is True
    assert r.breakout_direction == "down"
    assert r.state == "broken_out"
    assert r.lower_gap_pct < -SymmetricalTriangleParams().breakout_confirm_pct


# -- honest-None: invalid / insufficient -------------------------------------

def test_none_on_insufficient_bars() -> None:
    bars = _seg([], 100, 120, 40)   # < min_bars(60)
    assert detect_symmetrical_triangle(bars) is None


def test_none_on_too_few_swings() -> None:
    # a steady single-direction drift produces too few confirmed swings to fit either trendline.
    bars = _seg([], 120, 200, 80)   # enough bars, but one long up-leg → < 2 swings per line
    assert detect_symmetrical_triangle(bars) is None


def test_corrupt_bar_returns_none() -> None:
    bars = _build()
    bars[60] = _Bar(bars[60].date, bars[60].open, bars[60].low - 1.0,  # high < low → invalid
                    bars[60].low, bars[60].close, bars[60].volume)
    assert detect_symmetrical_triangle(bars) is None


# -- analyzable non-pattern: result(is_symmetrical_triangle=False) NOT None ---

def test_ascending_triangle_flat_top_rejected() -> None:
    r = detect_symmetrical_triangle(_ascending_triangle())
    assert r is not None             # analyzable → result, not None
    assert r.is_symmetrical_triangle is False
    # the top does not fall → the symmetric-coil verdict rejects it on the upper-slope gate
    # (and/or the discrete lower-highs check, since the top is flat, not descending).
    assert "upper_line_not_falling" in r.reasons or "no_lower_highs" in r.reasons
    # the rising-lows side is intact (it IS an ascending triangle)
    assert r.higher_lows is True
    assert r.lower_slope > 0.0


# -- params override (config-driven, no magic numbers) -----------------------

def test_params_override_width_flips_verdict() -> None:
    # demand a much harder width contraction than this triangle provides → flips True to False.
    strict = SymmetricalTriangleParams(min_width_contraction_ratio=0.95)
    r = detect_symmetrical_triangle(_build(), strict)
    assert r is not None
    assert r.is_symmetrical_triangle is False
    assert "not_converging_width" in r.reasons


def test_params_override_symmetry_gate() -> None:
    # enforce a strict symmetry ratio. The fixture's top/bottom slopes are not perfectly balanced,
    # so a near-1.0 demand rejects it on the symmetry gate.
    strict = SymmetricalTriangleParams(min_symmetry_ratio=0.99)
    r = detect_symmetrical_triangle(_build(), strict)
    assert r is not None
    assert r.is_symmetrical_triangle is False
    assert "not_symmetric" in r.reasons


# -- fail-closed param validation (double_bottom 동형) ------------------------

def test_nonfinite_param_rejected() -> None:
    with pytest.raises(ValueError):
        SymmetricalTriangleParams(min_width_contraction_ratio=float("nan"))


def test_zero_window_rejected() -> None:
    with pytest.raises(ValueError):
        SymmetricalTriangleParams(base_window=0)


def test_min_swings_below_two_rejected() -> None:
    with pytest.raises(ValueError):
        SymmetricalTriangleParams(min_swings_per_line=1)


# -- range validation (Codex MAJOR, 2026-06-14): negative fractions invert the breakout logic ----

def test_negative_breakout_confirm_pct_rejected() -> None:
    # a negative confirm pct would make ``close > line*(1+neg)`` fire BELOW resistance → fabricated
    # breakout. Must be rejected at construction (finite but semantically impossible).
    with pytest.raises(ValueError):
        SymmetricalTriangleParams(breakout_confirm_pct=-0.2)


def test_negative_near_apex_pct_rejected() -> None:
    with pytest.raises(ValueError):
        SymmetricalTriangleParams(near_apex_pct=-0.01)


def test_negative_width_contraction_ratio_rejected() -> None:
    # a negative width gate would let ANY analyzable series pass the convergence check.
    with pytest.raises(ValueError):
        SymmetricalTriangleParams(min_width_contraction_ratio=-0.1)


def test_symmetry_ratio_out_of_range_rejected() -> None:
    with pytest.raises(ValueError):
        SymmetricalTriangleParams(min_symmetry_ratio=1.5)
    with pytest.raises(ValueError):
        SymmetricalTriangleParams(min_symmetry_ratio=-0.1)
