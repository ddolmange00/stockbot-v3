"""Tests for the pure tail-risk-reversion detector (specialists/tail_reversion.py).

V2 tail_risk_reversion (De Bondt-Thaler 1985). Pure, look-ahead safe, honest-None.
The happy tape: an early dip sets the 52w low, recovery, recent decline into oversold, then
a panic >=5% drop on >=2x volume while still holding above the 52w-low floor.
"""
from __future__ import annotations

from dataclasses import dataclass

from stockbot.strategies.signals.specialists.tail_reversion import (
    TailReversionParams,
    detect_tail_risk_reversion,
)


@dataclass
class _Bar:
    date: str
    open: float
    high: float
    low: float
    close: float
    volume: float


def _bar(c: float, o: float | None = None, vol: float = 1000.0) -> _Bar:
    o = c if o is None else o
    return _Bar("d", o, max(o, c) * 1.002, min(o, c) * 0.998, c, vol)


def _tail_bars(*, today_close_mult: float = 0.94, today_vol: float = 4000.0) -> list[_Bar]:
    bars: list[_Bar] = []
    for _ in range(70):
        bars.append(_bar(100))
    for i in range(20):
        bars.append(_bar(100 - i * 30 / 19))        # dip to 70 (sets 52w low)
    for i in range(20):
        bars.append(_bar(70 + i * 25 / 19))          # recover to ~95
    for _ in range(140):
        bars.append(_bar(95))
    for i in range(15):
        bars.append(_bar(95 - i * 13 / 14))          # recent decline 95 -> ~82 (oversold)
    prev = bars[-1].close
    bars.append(_bar(prev * today_close_mult, o=prev, vol=today_vol))  # today: panic drop
    return bars


def test_tail_reversion_detected():
    bars = _tail_bars()
    r = detect_tail_risk_reversion(bars)
    assert r is not None
    assert r.is_tail_reversion is True, r.reasons
    assert r.reasons == []
    assert r.drop_pct <= -5.0
    assert r.vrat >= 2.0
    assert r.rsi < 30.0
    assert r.above_floor is True


def test_tail_reversion_no_panic_when_small_drop():
    bars = _tail_bars(today_close_mult=0.98)  # only -2%
    r = detect_tail_risk_reversion(bars)
    assert r is not None
    assert r.is_tail_reversion is False
    assert "no_panic_drop" in r.reasons


def test_tail_reversion_no_volume_blocks():
    bars = _tail_bars(today_vol=1000.0)  # vrat ~1.0
    r = detect_tail_risk_reversion(bars)
    assert r is not None
    assert r.is_tail_reversion is False
    assert "no_volume" in r.reasons


def test_tail_reversion_below_floor_blocks():
    # a brutal -30% gap that lands at/below the 52w-low floor → at_or_below_floor
    bars = _tail_bars(today_close_mult=0.70)
    r = detect_tail_risk_reversion(bars)
    assert r is not None
    assert r.is_tail_reversion is False
    assert "at_or_below_floor" in r.reasons


def test_tail_reversion_not_oversold_blocks():
    # tightening rsi_max below the (real) RSI so the oversold gate fails
    bars = _tail_bars()
    r = detect_tail_risk_reversion(bars, TailReversionParams(rsi_max=-1.0))
    assert r is not None
    assert "not_oversold" in r.reasons


def test_tail_reversion_insufficient_bars_none():
    bars = _tail_bars()[:200]  # < 253
    assert detect_tail_risk_reversion(bars) is None


def test_tail_reversion_corrupt_bar_none():
    bars = _tail_bars()
    bars[-1] = _Bar("bad", 82.0, 70.0, 75.0, 77.0, 4000.0)  # high < open
    assert detect_tail_risk_reversion(bars) is None
