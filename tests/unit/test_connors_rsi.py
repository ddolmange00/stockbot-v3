"""Tests for the pure Connors RSI(2) composite detector (scanner/connors_rsi.py).

Synthetic daily-bar fixtures + a known-value check of the components against the V2 formula
(streak series 1:1, percent-rank == pandas rolling rank(pct=True)). Honest-None contract.
"""
from __future__ import annotations

import math
from dataclasses import dataclass

import pytest

from stockbot.strategies.signals.specialists.connors_rsi import (
    ConnorsRsiParams,
    _percent_rank,
    _streak_series,
    compute_connors_rsi,
)


@dataclass
class _Bar:
    date: str
    open: float
    high: float
    low: float
    close: float
    volume: float


def _series(closes: list[float]) -> list[_Bar]:
    bars: list[_Bar] = []
    for i, c in enumerate(closes):
        o = bars[-1].close if bars else c
        bars.append(_Bar(f"d{i}", o, max(o, c) * 1.005, min(o, c) * 0.995, c, 1000.0))
    return bars


# -- known-value component checks (faithful-port proof) ----------------------

def test_streak_series_matches_v2_example():
    # V2 docstring example: close -> streak.
    closes = [100, 101, 102, 102, 101, 100, 99, 100, 101]
    assert _streak_series(closes) == [0.0, 1.0, 2.0, 0.0, -1.0, -2.0, -3.0, 1.0, 2.0]


def test_percent_rank_unique_max_is_100():
    # latest return is the strict max of the window -> percentile 100.
    assert _percent_rank([0.01, 0.02, -0.01, 0.03], 4) == 100.0


def test_percent_rank_tie_averages_like_pandas():
    # last value ties with one earlier value: pandas rank(pct=True) averages the tie block.
    # below=2 (0.01,0.02), equal=2 -> avg_rank = 2 + (2+1)/2 = 3.5 -> 3.5/4*100 = 87.5
    assert _percent_rank([0.01, 0.03, 0.02, 0.03], 4) == 87.5


def test_percent_rank_insufficient_window_none():
    assert _percent_rank([0.01, 0.02], 100) is None


# -- composite band verdicts -------------------------------------------------

def test_steady_downtrend_is_strong_oversold():
    # a long, steady decline drives RSI2, streak-RSI and percent-rank all low -> CRSI low.
    closes = [200.0 - i * 0.4 for i in range(150)]
    r = compute_connors_rsi(_series(closes))
    assert r is not None
    assert 0.0 <= r.connors_rsi <= 100.0
    assert r.is_oversold is True
    assert r.signal in ("STRONG_OVERSOLD", "OVERSOLD")
    # composite is the mean of the three 0-100 components
    assert math.isclose(r.connors_rsi, (r.rsi + r.streak_rsi + r.percent_rank) / 3.0, rel_tol=1e-9)


def test_accelerating_uptrend_is_overbought():
    # quiet base then a sharp final rally: RSI2 + streak-RSI saturate high AND the latest 1-day
    # return ranks at the TOP of its lookback window (percent-rank high) -> composite overbought.
    closes = [100.0 + i * 0.01 for i in range(120)]              # nearly flat base
    closes += [closes[-1] * (1.03 ** k) for k in range(1, 16)]   # steep multiplicative blow-off
    r = compute_connors_rsi(_series(closes))
    assert r is not None
    assert r.is_overbought is True
    assert r.signal in ("STRONG_OVERBOUGHT", "OVERBOUGHT")
    assert r.is_oversold is False


# -- honest-None / insufficient ----------------------------------------------

def test_too_few_bars_returns_none():
    # fewer than lookback_pr + 1 closes -> percent-rank window cannot form.
    closes = [100.0 + i for i in range(50)]
    assert compute_connors_rsi(_series(closes)) is None


def test_corrupt_bar_returns_none():
    bars = _series([100.0 + i * 0.1 for i in range(150)])
    bars[60].high = bars[60].low - 1.0  # high < low
    assert compute_connors_rsi(bars) is None


def test_params_validation():
    with pytest.raises(ValueError):
        ConnorsRsiParams(oversold=50.0, overbought=40.0)  # bands out of order
    with pytest.raises(ValueError):
        ConnorsRsiParams(lookback_pr=1)


def test_custom_lookback_smaller_min_bars():
    # a smaller percent-rank lookback lowers the minimum bar count.
    p = ConnorsRsiParams(lookback_pr=20)
    closes = [120.0 - i * 0.3 for i in range(40)]
    r = compute_connors_rsi(_series(closes), p)
    assert r is not None
