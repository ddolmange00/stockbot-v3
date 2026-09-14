"""Tests for the pure Gap-down-Reclaim detector (specialists/gapdown.py)."""
from __future__ import annotations

from dataclasses import dataclass

from stockbot.strategies.signals.specialists.gapdown import detect_gapdown_reclaim


@dataclass
class _Bar:
    date: str
    open: float
    high: float
    low: float
    close: float
    volume: float


def _seg(bars, c0, c1, n, vol, rng=0.005):
    for i in range(1, n + 1):
        c = c0 + (c1 - c0) * i / n
        o = bars[-1].close if bars else c
        bars.append(_Bar(f"d{len(bars)}", o, max(o, c) * (1 + rng), min(o, c) * (1 - rng), c, vol))
    return bars


def _uptrend(n=210):
    bars = [_Bar("d0", 100, 101, 99, 100, 1000)]
    _seg(bars, 100, 200, n, 1000)
    return bars


def _reclaim_bar(prev_close, *, open_mult, low_mult, high_mult, close_mult, vol):
    return _Bar(
        "dG", prev_close * open_mult, prev_close * high_mult,
        prev_close * low_mult, prev_close * close_mult, vol,
    )


# -- happy path --------------------------------------------------------------

def test_gapdown_reclaim_detected():
    bars = _uptrend()
    prev = bars[-1].close
    # gap down ~6%, recover to close just below prior close, near the high, on 3x volume
    bars.append(_reclaim_bar(prev, open_mult=0.94, low_mult=0.93, high_mult=1.0, close_mult=0.995, vol=3000))
    r = detect_gapdown_reclaim(bars)
    assert r is not None
    assert r.is_gapdown_reclaim is True
    assert r.reasons == []
    assert r.gap_pct <= -0.03
    assert r.green is True
    assert r.range_recovery_frac >= 0.60
    assert r.in_uptrend is True


# -- non-pattern reasons -----------------------------------------------------

def test_no_gap_down_when_flat_open():
    bars = _uptrend()
    bars.append(_Bar("dN", 200, 205, 199, 203, 3000))  # opens flat, no gap
    r = detect_gapdown_reclaim(bars)
    assert r is not None
    assert "no_gap_down" in r.reasons
    assert r.is_gapdown_reclaim is False


def test_no_green_reclaim_when_red():
    bars = _uptrend()
    prev = bars[-1].close
    # gap down and stays red (close < open) -> not reclaimed
    bars.append(_reclaim_bar(prev, open_mult=0.95, low_mult=0.90, high_mult=0.96, close_mult=0.92, vol=3000))
    r = detect_gapdown_reclaim(bars)
    assert r is not None
    assert "no_green_reclaim" in r.reasons


def test_weak_range_recovery_closes_near_low():
    bars = _uptrend()
    prev = bars[-1].close
    # green but closes in the LOWER part of the range -> weak recovery
    bars.append(_Bar("dG", prev * 0.94, prev * 0.99, prev * 0.93, prev * 0.938, 3000))
    r = detect_gapdown_reclaim(bars)
    assert r is not None
    assert "weak_range_recovery" in r.reasons


def test_downtrend_is_falling_knife():
    bars = [_Bar("d0", 200, 202, 198, 200, 1000)]
    _seg(bars, 200, 110, 210, 1000)            # below MA200
    prev = bars[-1].close
    bars.append(_reclaim_bar(prev, open_mult=0.94, low_mult=0.93, high_mult=1.0, close_mult=0.995, vol=3000))
    r = detect_gapdown_reclaim(bars)
    assert r is not None
    assert "falling_knife" in r.reasons
    assert r.in_uptrend is False


def test_no_volume_when_quiet():
    bars = _uptrend()
    prev = bars[-1].close
    bars.append(_reclaim_bar(prev, open_mult=0.94, low_mult=0.93, high_mult=1.0, close_mult=0.995, vol=900))
    r = detect_gapdown_reclaim(bars)
    assert r is not None
    assert "no_volume" in r.reasons


# -- honest-None -------------------------------------------------------------

def test_too_few_bars_returns_none():
    bars = _seg([_Bar("d0", 100, 101, 99, 100, 1000)], 100, 120, 50, 1000)
    assert detect_gapdown_reclaim(bars) is None


def test_corrupt_bar_returns_none():
    bars = _uptrend()
    bars.append(_Bar("dG", 188, 199, 186, 198, 3000))
    bars[100].open = bars[100].high + 5.0  # open above high -> invalid
    assert detect_gapdown_reclaim(bars) is None
