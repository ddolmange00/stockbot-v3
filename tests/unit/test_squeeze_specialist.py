"""Tests for the pure volatility-squeeze detectors (specialists/squeeze.py).

V2 volatility C1 (Bollinger squeeze breakout) + C3 (TTM squeeze). Pure, look-ahead safe,
honest-None. Fixtures construct a compressed-then-expanding tape.
"""
from __future__ import annotations

from dataclasses import dataclass

from stockbot.strategies.signals.specialists.squeeze import (
    SqueezeParams,
    _percentile,
    detect_bb_squeeze,
    detect_ttm_squeeze,
)


@dataclass
class _Bar:
    date: str
    open: float
    high: float
    low: float
    close: float
    volume: float


def _flat_bar(close: float, vol: float, half_range_pct: float) -> _Bar:
    hr = close * half_range_pct
    return _Bar("d", close, close + hr, close - hr, close, vol)


# ── BB squeeze fixtures ───────────────────────────────────────────────────────

def _bb_bars(*, breakout_close: float, today_vol: float, flat_n: int = 22) -> list[_Bar]:
    """55 oscillating bars (wide BB width) → flat_n tight bars (squeeze) → 1 today bar."""
    bars: list[_Bar] = []
    # oscillating section: closes alternate 96/104 → large 20d std → wide BB width
    for i in range(55):
        c = 96.0 if i % 2 == 0 else 104.0
        bars.append(_Bar(f"o{i}", c, c * 1.01, c * 0.99, c, 1000.0))
    # tight section: flat at 100, tiny intraday range → ~0 width (the squeeze)
    for _ in range(flat_n):
        bars.append(_flat_bar(100.0, 1000.0, 0.001))
    # today: the breakout/no-breakout bar
    bars.append(_Bar("today", 100.0, max(breakout_close, 100.0) * 1.001,
                     99.9, breakout_close, today_vol))
    return bars


def test_bb_squeeze_breakout_detected():
    bars = _bb_bars(breakout_close=108.0, today_vol=3000.0)
    r = detect_bb_squeeze(bars)
    assert r is not None
    assert r.is_bb_squeeze_breakout is True, r.reasons
    assert r.reasons == []
    assert r.in_squeeze is True
    assert r.broke_out is True
    assert r.vrat > 2.0
    assert r.bb_upper_yest > 0


def test_bb_squeeze_no_breakout_when_close_below_band():
    # squeeze present, but today closes inside the band (no breakout)
    bars = _bb_bars(breakout_close=100.0, today_vol=3000.0)
    r = detect_bb_squeeze(bars)
    assert r is not None
    assert r.is_bb_squeeze_breakout is False
    assert "no_breakout" in r.reasons


def test_bb_squeeze_no_volume_blocks():
    bars = _bb_bars(breakout_close=108.0, today_vol=1000.0)  # vrat ~1.0
    r = detect_bb_squeeze(bars)
    assert r is not None
    assert r.is_bb_squeeze_breakout is False
    assert "no_volume" in r.reasons


def test_bb_no_squeeze_when_recent_width_high():
    # inverse of the happy tape: tight EARLY (low width), volatile RECENTLY → yesterday's
    # width sits ABOVE the bottom decile of the lookback → not squeezed.
    bars: list[_Bar] = []
    for _ in range(55):
        bars.append(_flat_bar(100.0, 1000.0, 0.001))         # tight early
    for i in range(22):
        c = 96.0 if i % 2 == 0 else 104.0                    # volatile recent → wide width
        bars.append(_Bar(f"o{i}", c, c * 1.01, c * 0.99, c, 1000.0))
    bars.append(_Bar("today", 100.0, 108.108, 99.9, 108.0, 3000.0))
    r = detect_bb_squeeze(bars)
    assert r is not None
    assert "no_squeeze" in r.reasons
    assert r.is_bb_squeeze_breakout is False


def test_bb_squeeze_insufficient_bars_none():
    bars = _bb_bars(breakout_close=108.0, today_vol=3000.0)[:60]  # < 70
    assert detect_bb_squeeze(bars) is None


def test_bb_squeeze_corrupt_bar_none():
    bars = _bb_bars(breakout_close=108.0, today_vol=3000.0)
    bars[-1] = _Bar("bad", 100.0, 90.0, 99.0, 108.0, 3000.0)  # high < close (corrupt)
    assert detect_bb_squeeze(bars) is None


# ── TTM squeeze fixtures ──────────────────────────────────────────────────────

def _ttm_bars(*, jump_close: float, today_vol: float, squeeze: bool = True) -> list[_Bar]:
    """34 bars then 1 today bar. squeeze=True → flat closes + tiny ATR (BB inside KC);
    squeeze=False → wide closes (BB wider than KC)."""
    bars: list[_Bar] = []
    for i in range(34):
        if squeeze:
            bars.append(_flat_bar(100.0, 1000.0, 0.003))  # flat close, ~0.6% range
        else:
            # smooth uptrend: wide close-to-close std (BB wide) but tiny intraday range
            # (small ATR → narrow KC) → BB OUTSIDE KC = no squeeze.
            c = 90.0 + i * 1.2
            bars.append(_Bar(f"t{i}", c, c * 1.001, c * 0.999, c, 1000.0))
    bars.append(_Bar("today", 100.0, max(jump_close, 100.0), 100.0, jump_close, today_vol))
    return bars


def test_ttm_squeeze_fire_detected():
    bars = _ttm_bars(jump_close=108.0, today_vol=3000.0)
    r = detect_ttm_squeeze(bars)
    assert r is not None
    assert r.is_ttm_fire is True, r.reasons
    assert r.reasons == []
    assert r.squeeze_on_yest is True
    assert r.fired_up is True
    assert r.momentum_pct >= 0.5
    assert r.vrat >= 2.0


def test_ttm_weak_momentum_blocks():
    # squeeze + fire attempt but close barely above mid (momentum < 0.5%)
    bars = _ttm_bars(jump_close=100.2, today_vol=3000.0)
    r = detect_ttm_squeeze(bars)
    assert r is not None
    assert r.is_ttm_fire is False
    assert ("weak_momentum" in r.reasons) or ("no_upside_fire" in r.reasons)


def test_ttm_no_squeeze_when_bb_wider_than_kc():
    bars = _ttm_bars(jump_close=108.0, today_vol=3000.0, squeeze=False)
    r = detect_ttm_squeeze(bars)
    assert r is not None
    assert "no_squeeze_yesterday" in r.reasons
    assert r.is_ttm_fire is False


def test_ttm_no_volume_blocks():
    bars = _ttm_bars(jump_close=108.0, today_vol=1000.0)  # vrat ~1.0
    r = detect_ttm_squeeze(bars)
    assert r is not None
    assert r.is_ttm_fire is False
    assert "no_volume" in r.reasons


def test_ttm_insufficient_bars_none():
    bars = _ttm_bars(jump_close=108.0, today_vol=3000.0)[:25]  # < 30
    assert detect_ttm_squeeze(bars) is None


# ── _percentile (numpy linear-interpolation parity) ──────────────────────────

def test_percentile_linear_interpolation():
    # numpy.percentile([0,1,2,...,9], 10) == 0.9 (linear)
    assert abs(_percentile(list(range(10)), 10.0) - 0.9) < 1e-9


def test_percentile_single_value():
    assert _percentile([5.0], 10.0) == 5.0


def test_params_override():
    # tightening min_vrat should not crash; smoke check the dataclass is wired
    p = SqueezeParams(min_vrat=5.0)
    bars = _bb_bars(breakout_close=108.0, today_vol=3000.0)  # vrat ~3 < 5
    r = detect_bb_squeeze(bars, p)
    assert r is not None
    assert "no_volume" in r.reasons
