"""Tests for the pure 52w-high pullback detector (specialists/pullback.py).

V2 us_52w_high_pullback (George-Hwang 2004), re-cast for KR. Pure, look-ahead safe.
The happy tape: slow base (MA200) → sharp rise (MA50 lags low) → mild pullback that holds
above MA50 with RSI back in [50, 60].
"""
from __future__ import annotations

from dataclasses import dataclass

from stockbot.strategies.signals.specialists.pullback import (
    PullbackParams,
    detect_52w_high_pullback,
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


def _pullback_bars(today_close: float = 193.0) -> list[_Bar]:
    bars: list[_Bar] = []
    for i in range(210):
        bars.append(_bar(100 + i * 50 / 209))      # slow rise 100->150 (MA200 base)
    for i in range(50):
        bars.append(_bar(150 + i * 55 / 49))        # sharp rise 150->205 (MA50 lags low)
    bars.append(_bar(today_close, o=200.0))         # today: pullback from ~205
    return bars


def test_52w_pullback_detected():
    bars = _pullback_bars()
    r = detect_52w_high_pullback(bars)
    assert r is not None
    assert r.is_pullback_buy is True, r.reasons
    assert r.reasons == []
    assert 0.90 <= r.ratio <= 0.95
    assert 50.0 <= r.rsi <= 60.0
    assert r.in_stage2 is True


def test_52w_pullback_not_in_zone_when_at_high():
    # today closes back near the high → ratio ~1.0, outside [0.90, 0.95]
    bars = _pullback_bars(today_close=205.0)
    r = detect_52w_high_pullback(bars)
    assert r is not None
    assert r.is_pullback_buy is False
    assert "not_in_pullback_zone" in r.reasons


def test_52w_pullback_too_deep_not_in_zone():
    # a deep pullback (ratio < 0.90) is not the shallow-pullback archetype
    bars = _pullback_bars(today_close=170.0)
    r = detect_52w_high_pullback(bars)
    assert r is not None
    assert "not_in_pullback_zone" in r.reasons


def test_52w_pullback_not_stage2_when_downtrend():
    # flat/declining tape: 52w high is old, MA50 below MA200 → not Stage-2
    bars: list[_Bar] = []
    for i in range(210):
        bars.append(_bar(200 - i * 60 / 209))       # decline 200 -> 140 (MA50 < MA200)
    for i in range(51):
        bars.append(_bar(140 - i * 5 / 50))
    bars.append(_bar(135.0))
    r = detect_52w_high_pullback(bars)
    assert r is not None
    assert "not_stage2_uptrend" in r.reasons
    assert r.is_pullback_buy is False


def test_52w_pullback_insufficient_bars_none():
    bars = _pullback_bars()[:200]  # < 253
    assert detect_52w_high_pullback(bars) is None


def test_52w_pullback_corrupt_bar_none():
    bars = _pullback_bars()
    bars[-1] = _Bar("bad", 200.0, 150.0, 190.0, 193.0, 1000.0)  # high < close
    assert detect_52w_high_pullback(bars) is None


def test_pullback_zone_widened_to_0_88_0_97():
    # zone widened 0.90-0.95 -> 0.88-0.97 (supply more SWING_PULLBACK_BUY candidates). RSI band
    # neutralized so ONLY the pullback zone gates. 0.96 and 0.886 were outside the old band, now in.
    wide = PullbackParams(rsi_lo=0.0, rsi_hi=100.0)
    assert detect_52w_high_pullback(_pullback_bars(today_close=197.0), wide).is_pullback_buy is True
    assert detect_52w_high_pullback(_pullback_bars(today_close=182.0), wide).is_pullback_buy is True
    # still outside the widened band (below 0.88)
    r_out = detect_52w_high_pullback(_pullback_bars(today_close=175.0), wide)
    assert "not_in_pullback_zone" in r_out.reasons


def test_52w_pullback_rsi_band_override():
    # tightening the RSI band so the (real) ~54 RSI falls outside → rsi_out_of_band
    bars = _pullback_bars()
    r = detect_52w_high_pullback(bars, PullbackParams(rsi_lo=58.0, rsi_hi=60.0))
    assert r is not None
    assert "rsi_out_of_band" in r.reasons
