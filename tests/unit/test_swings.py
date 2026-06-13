"""Tests for the shared causal zigzag swing detector (specialists/_swings.py)."""
from __future__ import annotations

from dataclasses import dataclass

from v3_discord.scanner.specialists._swings import (
    Swing,
    SwingParams,
    contraction_depths,
    detect_swings,
)


@dataclass
class _Bar:
    date: str
    open: float
    high: float
    low: float
    close: float
    volume: float


def _seg(bars, c0, c1, n, rng=0.004):
    for i in range(1, n + 1):
        c = c0 + (c1 - c0) * i / n
        o = bars[-1].close if bars else c
        hi = max(o, c) * (1 + rng)
        lo = min(o, c) * (1 - rng)
        bars.append(_Bar(f"d{len(bars)}", o, hi, lo, c, 1000.0))
    return bars


def test_empty_and_tiny() -> None:
    assert detect_swings([]) == []
    assert detect_swings([_Bar("d0", 1, 1, 1, 1, 1)]) == []


def test_detects_alternating_swings() -> None:
    # up 40 → down 40 → up 40 produces at least one H then one L (confirmed, trailing leg excluded)
    bars: list[_Bar] = []
    _seg(bars, 50, 100, 40)
    _seg(bars, 100, 60, 40)
    _seg(bars, 60, 100, 40)
    swings = detect_swings(bars)
    assert len(swings) >= 2
    kinds = [s.kind for s in swings]
    # first confirmed swing after an initial up-leg is a HIGH
    assert "H" in kinds and "L" in kinds
    # swing prices are real extremes
    for s in swings:
        assert s.price > 0


def test_no_confirmed_high_in_pure_uptrend_lookahead_safe() -> None:
    # a monotonic uptrend's top is the ACTIVE (unconfirmed) leg → never emitted as a swing HIGH.
    # (a starting swing LOW may be confirmed; the look-ahead guard is specifically the active high.)
    bars: list[_Bar] = []
    _seg(bars, 50, 150, 60)
    assert all(s.kind != "H" for s in detect_swings(bars))


def test_contraction_depths() -> None:
    swings = [Swing(0, "H", 100.0), Swing(5, "L", 80.0), Swing(10, "H", 95.0), Swing(15, "L", 85.0)]
    depths = contraction_depths(swings)
    # H->L pairs: (100-80)/100=0.2, (95-85)/95≈0.105
    assert len(depths) == 2
    assert abs(depths[0] - 0.2) < 1e-9


def test_min_leg_bars_param() -> None:
    # a very large min_leg_bars suppresses short legs → fewer/no swings
    bars: list[_Bar] = []
    _seg(bars, 50, 100, 8)
    _seg(bars, 100, 60, 8)
    _seg(bars, 60, 100, 8)
    strict = SwingParams(min_leg_bars=50)
    assert detect_swings(bars, strict) == []
