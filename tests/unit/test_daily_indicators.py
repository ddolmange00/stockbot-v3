"""Tests for pure ATR(14)/average-volume math (v3_trader.indicators.daily_indicators)."""
from __future__ import annotations

from dataclasses import dataclass

from v3_trader.indicators import avg_volume, wilder_atr


@dataclass(frozen=True)
class Bar:
    high: float
    low: float
    close: float
    volume: float


def _bar(high: float, low: float, close: float, volume: float = 0.0) -> Bar:
    return Bar(high=high, low=low, close=close, volume=volume)


# Chronological (oldest first). With period=2:
#   B1 TR = max(110-90, |110-100|, |90-100|) = 20
#   B2 TR = max(108-98, |108-105|, |98-105|) = 10  -> seed ATR = (20+10)/2 = 15
#   B3 TR = max(112-102,|112-104|,|102-104|) = 10  -> ATR = (15*1 + 10)/2 = 12.5
_SERIES = [
    _bar(100, 100, 100),
    _bar(110, 90, 105),
    _bar(108, 98, 104),
    _bar(112, 102, 110),
]


def test_wilder_atr_known_value():
    assert wilder_atr(_SERIES[:3], period=2) == 15.0
    assert wilder_atr(_SERIES, period=2) == 12.5


def test_wilder_atr_insufficient_bars_none():
    # period+1 bars required; 2 bars with period=2 is too few.
    assert wilder_atr(_SERIES[:2], period=2) is None
    assert wilder_atr([], period=14) is None


def test_wilder_atr_nonfinite_bar_none():
    bad = [_bar(100, 100, 100), _bar(float("nan"), 90, 105), _bar(108, 98, 104)]
    assert wilder_atr(bad, period=2) is None


def test_wilder_atr_flat_series_zero_is_none():
    flat = [_bar(50, 50, 50) for _ in range(5)]
    assert wilder_atr(flat, period=2) is None  # TR all 0 -> atr 0 -> None (cannot place a stop)


def test_avg_volume_known_value():
    bars = [_bar(1, 1, 1, volume=v) for v in (10, 20, 30, 40)]
    assert avg_volume(bars, window=3) == 30.0  # (20+30+40)/3


def test_avg_volume_insufficient_none():
    bars = [_bar(1, 1, 1, volume=v) for v in (10, 20)]
    assert avg_volume(bars, window=3) is None


def test_avg_volume_nonfinite_or_negative_none():
    bars = [_bar(1, 1, 1, volume=v) for v in (10, float("inf"), 30)]
    assert avg_volume(bars, window=3) is None
    neg = [_bar(1, 1, 1, volume=v) for v in (10, -5, 30)]
    assert avg_volume(neg, window=3) is None


def test_avg_volume_all_zero_is_none():
    bars = [_bar(1, 1, 1, volume=0.0) for _ in range(3)]
    assert avg_volume(bars, window=3) is None  # zero baseline cannot be an RVOL denominator
