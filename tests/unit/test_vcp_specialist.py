"""Tests for the pure VCP detector (engine/signals/specialists/vcp.py).

Synthetic daily-bar fixtures only — no I/O. Verifies the structural verdict, the
honest-None vs analyzable-non-pattern contract, and the anti-look-ahead guards
(52-week high excludes the latest bar; tightening tolerance).
"""
from __future__ import annotations

from dataclasses import dataclass

from stockbot.strategies.signals.specialists.vcp import VcpParams, detect_vcp


@dataclass
class _Bar:
    date: str
    open: float
    high: float
    low: float
    close: float
    volume: float


def _seg(bars, c0, c1, n, vol, rng=0.005):
    """Append n bars whose close moves linearly c0->c1, with a small intrabar range."""
    for i in range(1, n + 1):
        c = c0 + (c1 - c0) * i / n
        o = bars[-1].close if bars else c
        hi = max(o, c) * (1 + rng)
        lo = min(o, c) * (1 - rng)
        bars.append(_Bar(f"d{len(bars)}", o, hi, lo, c, vol))
    return bars


def _clean_vcp():
    """Uptrend -> two tightening contractions (12.8% then 8.7%) -> drift up near pivot,
    volume drying up. Calibrated so the causal zigzag confirms both contractions."""
    bars = [_Bar("d0", 100, 101, 99, 100, 1000)]
    _seg(bars, 100, 210, 245, 1000)   # long uptrend (>=253 total; rising MAs, stage 2)
    _seg(bars, 210, 185, 8, 1200)     # C1 down ~11.9%
    _seg(bars, 185, 205, 8, 1000)     # recover
    _seg(bars, 205, 189, 8, 800)      # C2 down ~7.8% (shallower, drying volume)
    _seg(bars, 189, 200, 8, 400)      # active drift up near pivot 205, low volume
    return bars


# -- happy path --------------------------------------------------------------

def test_clean_vcp_is_detected():
    r = detect_vcp(_clean_vcp())
    assert r is not None
    assert r.is_vcp is True
    assert r.reasons == []
    assert r.contraction_count == 2
    # tightening: each later contraction shallower (monotone-ish, no violations)
    assert r.contraction_depths[-1] < r.contraction_depths[0]
    assert r.monotone_violations == 0
    assert r.dryup_ratio < 0.85


def test_clean_vcp_near_pivot_state():
    r = detect_vcp(_clean_vcp())
    assert r.state == "near_pivot"
    assert r.near_pivot is True
    assert 0.0 < r.pivot_distance_pct <= VcpParams().pivot_proximity_pct


# -- honest-None: invalid / insufficient -------------------------------------

def test_too_few_bars_returns_none():
    bars = _seg([_Bar("d0", 100, 101, 99, 100, 1000)], 100, 120, 50, 1000)
    assert detect_vcp(bars) is None


def test_corrupt_bar_returns_none():
    bars = _clean_vcp()
    bars[150].high = bars[150].low - 1.0  # high < low -> invalid
    assert detect_vcp(bars) is None


def test_nonfinite_bar_returns_none():
    bars = _clean_vcp()
    bars[150].close = float("nan")
    assert detect_vcp(bars) is None


# -- analyzable non-pattern: VcpResult(is_vcp=False) NOT None ----------------

def test_downtrend_is_analyzable_not_stage2():
    bars = [_Bar("d0", 200, 202, 198, 200, 1000)]
    _seg(bars, 200, 100, 260, 1000)  # steady downtrend (>=253 bars)
    r = detect_vcp(bars)
    assert r is not None          # analyzable -> result, not None
    assert r.is_vcp is False
    assert "not_stage2" in r.reasons


def test_no_volume_dryup_is_flagged():
    bars = [_Bar("d0", 100, 101, 99, 100, 1000)]
    _seg(bars, 100, 210, 245, 1000)
    _seg(bars, 210, 185, 8, 1200)
    _seg(bars, 185, 205, 8, 1000)
    _seg(bars, 205, 189, 8, 4000)   # final contraction DOWN-leg volume HIGH -> no dry-up
    _seg(bars, 189, 200, 8, 400)
    r = detect_vcp(bars)
    assert r is not None
    assert "no_volume_dryup" in r.reasons
    assert r.is_vcp is False


# -- anti-look-ahead: 52w high excludes the latest bar -----------------------

def test_52w_high_excludes_latest_bar():
    # Uptrend to ~200, then a DECISIVE final breakout bar whose close (240) is well
    # above every prior bar's high. If the detector (correctly) excludes the latest
    # bar from the 252-day high, close_vs_52w_high is clearly POSITIVE. If it leaked
    # the latest bar in, the high would be >= the latest high (240*1.005) and the
    # metric would be negative.
    bars = [_Bar("d0", 100, 101, 99, 100, 1000)]
    _seg(bars, 100, 200, 260, 1000)
    bars.append(_Bar("dX", 201, 241, 201, 240, 5000))  # breakout gap above all prior highs
    r = detect_vcp(bars)
    assert r is not None
    assert r.close_vs_52w_high_pct > 0.0


# -- state: already above pivot ---------------------------------------------

def test_already_above_pivot_state():
    bars = [_Bar("d0", 100, 101, 99, 100, 1000)]
    _seg(bars, 100, 210, 245, 1000)
    _seg(bars, 210, 185, 8, 1200)
    _seg(bars, 185, 205, 8, 1000)
    _seg(bars, 205, 189, 8, 800)
    _seg(bars, 189, 215, 10, 400)   # drift ABOVE the last pivot (~205)
    r = detect_vcp(bars)
    assert r is not None
    assert r.state == "already_above_pivot"
    assert r.near_pivot is False
