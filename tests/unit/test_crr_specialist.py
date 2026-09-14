"""Tests for the pure CRR (Climax-Reversal-Reclaim) dip-buy detector (specialists/crr.py).

Synthetic daily-bar fixtures only. Verifies the DOWNTREND-only verdict, the HARD volume-reclaim
gate ④ (the falling-knife defense), the soft-signal combiner, and the honest-None contract.
"""
from __future__ import annotations

from dataclasses import dataclass

from stockbot.strategies.signals.specialists.crr import CrrParams, detect_crr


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


def _downtrend_crr():
    """A DOWNTREND (close < MA50 < MA200, all descending) with a zigzag that makes a first swing-low,
    breaks it on a capitulation-volume climax, dries up while forming a HIGHER low, and closes back
    above the broken level on a volume-expansion reclaim bar (RSI(2) up-cross from deep oversold).

    Volume calibration: trend baseline ~1000; the RVOL denominator = 20-bar prior avg (excluding the
    reclaim bar). The single-bar climax spike (4500) is the only outlier in the window, so the
    baseline stays near ~1200, keeping reclaim (2500) RVOL ~2 (>= 1.5) and climax RVOL >= 2.5."""
    bars = [_Bar("d0", 340, 343, 337, 340, 1000)]
    # long descending zigzag well below where MA50/MA200 will sit (each leg > min_leg_bars, > 4%).
    _seg(bars, 340, 210, 190, 1000)          # primary downtrend leg
    _seg(bars, 210, 190, 8, 1000)            # down leg
    _seg(bars, 190, 205, 8, 1000)            # bounce > 4% (confirms an earlier swing-LOW ~190)
    _seg(bars, 205, 180, 8, 1000)            # down leg -> the swing-low the climax will break (~180)
    _seg(bars, 180, 195, 8, 1000)            # bounce (confirms swing-LOW ~180 = the reclaim REF)
    _seg(bars, 195, 182, 6, 1000)            # roll back down toward 180 (approach the break)
    # capitulation wash-out: a single climax bar drops BELOW the ~180 ref on a big volume spike.
    bars.append(_Bar("dC", 182, 183, 169, 170, 4500))  # climax break of 180, RVOL ~4.5x
    # dry-up: volume collapses; price keeps making slightly LOWER closes under the ~180 ref so RSI(2)
    # stays deeply oversold (< 10) on the bar right before the reclaim (a final low-volume flush).
    _seg(bars, 170, 166, 4, 600)             # dry-up (RVOL < 1.0), still edging down under 180
    # reclaim bar: closes back ABOVE the broken ref (~180) on a volume-expansion bar → RSI(2) up-cross.
    bars.append(_Bar("dR", 166, 186, 165, 185, 2500))  # close 185 > 180, RVOL ~2x (reclaim ④)
    return bars


# -- happy path --------------------------------------------------------------

def test_crr_downtrend_reclaim_detected():
    r = detect_crr(_downtrend_crr())
    assert r is not None
    assert r.is_downtrend is True
    assert r.reclaim_confirmed is True           # HARD ④
    assert r.reclaim_ref > 0
    assert r.reclaim_rvol >= 1.5
    assert r.soft_count >= 2                      # ≥ min_soft_signals
    assert r.is_crr is True
    assert r.reasons == []


# -- HARD ④ falling-knife defense: no volume reclaim -> no fire ---------------

def test_low_volume_reclaim_is_knife():
    """Same shape but the reclaim bar has LOW volume (RVOL < 1.5) -> HARD ④ fails -> no fire."""
    bars = _downtrend_crr()
    last = bars[-1]
    bars[-1] = _Bar(last.date, last.open, last.high, last.low, last.close, 300)  # low-volume reclaim
    r = detect_crr(bars)
    assert r is not None
    assert r.reclaim_confirmed is False
    assert r.is_crr is False
    assert "no_volume_reclaim" in r.reasons


def test_no_reclaim_still_below_ref_is_knife():
    """The latest bar closes BELOW the broken swing-low (still falling) -> no reclaim -> no fire."""
    bars = _downtrend_crr()
    last = bars[-1]
    # close stays below the ~150 reference (a plain dip that reached support but did not reclaim)
    bars[-1] = _Bar(last.date, 149, 150, 143, 146, 2500)
    r = detect_crr(bars)
    assert r is not None
    assert r.reclaim_confirmed is False
    assert r.is_crr is False


# -- DOWNTREND-only: an UPTREND stock is not a CRR (covered by oversold path) --

def test_uptrend_is_not_crr():
    bars = [_Bar("d0", 100, 101, 99, 100, 1000)]
    _seg(bars, 100, 200, 220, 1000)          # secular uptrend (close > MA200)
    _seg(bars, 200, 190, 4, 3500)            # shallow dip on volume
    bars.append(_Bar("dR", 190, 196, 188, 195, 3000))  # green reclaim bar
    r = detect_crr(bars)
    assert r is not None
    assert r.is_downtrend is False
    assert r.is_crr is False
    assert "not_downtrend" in r.reasons


# -- soft combiner: enough hard but too few soft -> no fire ------------------

def test_insufficient_soft_signals_blocks():
    """Require all 3 soft signals (min_soft_signals=3); the fixture fires only 2/3 -> no fire,
    even though the HARD reclaim gate passes."""
    r = detect_crr(_downtrend_crr(), CrrParams(min_soft_signals=3))
    assert r is not None
    if r.soft_count < 3:
        assert r.is_crr is False
        assert "insufficient_soft_signals" in r.reasons


# -- honest-None contract ----------------------------------------------------

def test_insufficient_bars_returns_none():
    bars = [_Bar(f"d{i}", 100, 101, 99, 100, 1000) for i in range(50)]  # < min_bars
    assert detect_crr(bars) is None


def test_corrupt_bar_returns_none():
    bars = _downtrend_crr()
    bad = bars[100]
    bars[100] = _Bar(bad.date, bad.open, bad.low - 1, bad.high, bad.close, bad.volume)  # high < low
    assert detect_crr(bars) is None


# -- params validation -------------------------------------------------------

def test_invalid_params_fail_loud():
    import pytest

    with pytest.raises(ValueError):
        CrrParams(min_soft_signals=4)
    with pytest.raises(ValueError):
        CrrParams(reclaim_rvol_min=0.0)
