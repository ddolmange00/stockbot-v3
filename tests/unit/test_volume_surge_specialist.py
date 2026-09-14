"""Tests for the pure Volume/Money-surge detector (specialists/volume_surge.py).

V2 kr_volume_money_surge (Llorente 2002). Pure, look-ahead safe, honest-None.
"""
from __future__ import annotations

from dataclasses import dataclass

from stockbot.strategies.signals.specialists.volume_surge import (
    VolumeSurgeParams,
    detect_volume_money_surge,
)


@dataclass
class _Bar:
    date: str
    open: float
    high: float
    low: float
    close: float
    volume: float


def _bars(*, today_open: float, today_close: float, today_vol: float,
          base_vol: float = 50_000.0, n: int = 25) -> list[_Bar]:
    bars = [_Bar(f"d{i}", 50_000.0, 50_500.0, 49_500.0, 50_000.0, base_vol) for i in range(n)]
    hi = max(today_open, today_close) * 1.001
    lo = min(today_open, today_close) * 0.999
    bars.append(_Bar("today", today_open, hi, lo, today_close, today_vol))
    return bars


def test_volume_money_surge_detected():
    # green, money = 51000*300000 = 1.53e10 >= 1e10, vol_mult = 300000/50000 = 6 >= 5
    bars = _bars(today_open=50_000.0, today_close=51_000.0, today_vol=300_000.0)
    r = detect_volume_money_surge(bars)
    assert r is not None
    assert r.is_money_surge is True, r.reasons
    assert r.reasons == []
    assert r.green is True
    assert r.vol_mult >= 5.0
    assert r.money_krw >= 1e10


def test_volume_surge_no_green_blocks():
    bars = _bars(today_open=51_000.0, today_close=50_000.0, today_vol=300_000.0)  # red
    r = detect_volume_money_surge(bars)
    assert r is not None
    assert r.is_money_surge is False
    assert "no_green" in r.reasons


def test_volume_surge_low_money_blocks():
    # green + vol_mult high, but tiny price → money = 1000*300000 = 3e8 < 1e10
    bars = _bars(today_open=1_000.0, today_close=1_010.0, today_vol=300_000.0)
    r = detect_volume_money_surge(bars)
    assert r is not None
    assert r.is_money_surge is False
    assert "low_money" in r.reasons


def test_volume_surge_no_volume_surge_blocks():
    # money ok (50000*200000 = 1e10) but vol_mult = 200000/50000 = 4 < 5
    bars = _bars(today_open=49_500.0, today_close=50_000.0, today_vol=200_000.0)
    r = detect_volume_money_surge(bars)
    assert r is not None
    assert r.is_money_surge is False
    assert "no_volume_surge" in r.reasons


def test_volume_surge_insufficient_bars_none():
    bars = _bars(today_open=50_000.0, today_close=51_000.0, today_vol=300_000.0, n=15)  # < 21
    assert detect_volume_money_surge(bars) is None


def test_volume_surge_corrupt_bar_none():
    bars = _bars(today_open=50_000.0, today_close=51_000.0, today_vol=300_000.0)
    bars[-1] = _Bar("bad", 50_000.0, 40_000.0, 49_000.0, 51_000.0, 300_000.0)  # high < close
    assert detect_volume_money_surge(bars) is None


def test_volume_surge_params_override():
    bars = _bars(today_open=50_000.0, today_close=51_000.0, today_vol=300_000.0)  # vol_mult 6
    r = detect_volume_money_surge(bars, VolumeSurgeParams(min_vol_mult=10.0))
    assert r is not None
    assert "no_volume_surge" in r.reasons
