"""Tests for pure ATR(14)/average-volume math (stockbot.market_data.indicators.daily_indicators)."""
from __future__ import annotations

import math
from dataclasses import dataclass

from stockbot.market_data.indicators import (
    avg_volume,
    bollinger_bands,
    simple_moving_average,
    wilder_atr,
    wilder_rsi,
)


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


# -- wilder_rsi --------------------------------------------------------------

def test_wilder_rsi_all_up_is_100():
    closes = [float(x) for x in range(1, 30)]  # monotone up -> no losses -> 100
    assert wilder_rsi(closes, period=14) == 100.0


def test_wilder_rsi_all_down_is_0():
    closes = [float(x) for x in range(30, 1, -1)]  # monotone down -> no gains -> 0
    assert wilder_rsi(closes, period=14) == 0.0


def test_wilder_rsi_flat_is_neutral_50():
    closes = [100.0] * 30  # no gains, no losses -> neutral
    assert wilder_rsi(closes, period=14) == 50.0


def test_wilder_rsi_mixed_in_range():
    closes = [100, 101, 100, 102, 101, 103, 102, 104, 103, 105, 104, 106, 105, 107, 106]
    rsi = wilder_rsi([float(c) for c in closes], period=14)
    assert rsi is not None
    assert 0.0 < rsi < 100.0


def test_wilder_rsi_insufficient_none():
    assert wilder_rsi([1.0, 2.0, 3.0], period=14) is None
    assert wilder_rsi([], period=2) is None


def test_wilder_rsi_nonfinite_none():
    assert wilder_rsi([1.0, 2.0, float("nan"), 4.0], period=2) is None


def test_wilder_rsi_fast_period_2():
    # Connors-style RSI(2): a deep 2-day drop drives it low.
    closes = [100.0, 101.0, 102.0, 103.0, 95.0, 94.0]
    rsi2 = wilder_rsi(closes, period=2)
    assert rsi2 is not None
    assert rsi2 < 30.0


def test_simple_moving_average_trailing_mean():
    # Only the trailing `window` closes count; earlier ones are ignored.
    assert simple_moving_average([1.0, 2.0, 3.0, 10.0, 20.0, 30.0], 3) == 20.0


def test_simple_moving_average_insufficient_none():
    assert simple_moving_average([1.0, 2.0], 3) is None


def test_simple_moving_average_nonfinite_in_window_none():
    assert simple_moving_average([1.0, 2.0, float("inf")], 3) is None


def test_simple_moving_average_earlier_nonfinite_ignored():
    # A non-finite close OUTSIDE the trailing window must not poison the result.
    assert simple_moving_average([float("nan"), 4.0, 6.0], 2) == 5.0


def test_bollinger_bands_known_value():
    lower, mid, upper = bollinger_bands([2.0, 4.0, 6.0], window=3, num_std=2.0)
    # mid = 4, population std = sqrt(8/3)
    assert mid == 4.0
    std = math.sqrt(8.0 / 3.0)
    assert math.isclose(upper, 4.0 + 2.0 * std)
    assert math.isclose(lower, 4.0 - 2.0 * std)
    assert lower <= mid <= upper


def test_bollinger_bands_flat_series_collapses_to_price():
    # Zero variance -> all three bands equal the price (a real bound, not fabricated width).
    assert bollinger_bands([5.0, 5.0, 5.0], window=3, num_std=2.0) == (5.0, 5.0, 5.0)


def test_bollinger_bands_insufficient_none():
    assert bollinger_bands([2.0, 4.0], window=3) is None


def test_bollinger_bands_nonfinite_none():
    assert bollinger_bands([2.0, 4.0, float("nan")], window=3) is None


def test_wilder_atr_prefixes_equal_each_prefix_call_bit_for_bit():
    """The one-pass series (swing thresholds) must be the per-prefix ATR exactly: seeded,
    recursive, degenerate (flat → None, then positive again) and corrupt (None from there on)."""
    import random

    from stockbot.market_data.indicators.daily_indicators import wilder_atr_prefixes

    rng = random.Random(7)
    bars = [_bar(50, 50, 50) for _ in range(6)]  # flat start: zero ATR prefixes
    price = 50.0
    for _ in range(300):
        price *= 1 + rng.uniform(-0.04, 0.04)
        bars.append(_bar(price * (1 + rng.uniform(0, 0.03)), price * (1 - rng.uniform(0, 0.03)),
                         price))
    corrupt = [*bars[:200], _bar(float("nan"), 1, 1), *bars[200:]]
    for series in (bars, corrupt):
        for period in (1, 2, 14):
            expected = [wilder_atr(series[: i + 1], period) for i in range(len(series))]
            assert wilder_atr_prefixes(series, period) == expected
    assert wilder_atr_prefixes(bars, 0) == [None] * len(bars)
