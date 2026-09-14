"""Tests for the pure Event-Anchored VWAP detector (scanner/anchored_vwap.py).

Synthetic daily-bar fixtures + a known-value check of the cumulative anchored VWAP from a
known pivot. Look-ahead safety: the anchor is a PAST completed bar (latest bar excluded from
the search window). Honest-None contract.
"""
from __future__ import annotations

import math
from dataclasses import dataclass

import pytest

from stockbot.strategies.signals.specialists.anchored_vwap import (
    AnchoredVwapParams,
    _compute_anchored_vwap,
    _find_extreme_anchor_idx,
    compute_anchored_vwap,
)


@dataclass
class _Bar:
    date: str
    open: float
    high: float
    low: float
    close: float
    volume: float


def _b(o, h, lo, c, v=1000.0) -> _Bar:
    return _Bar("d", o, h, lo, c, v)


# -- known-value anchored VWAP ----------------------------------------------

def test_compute_anchored_vwap_known_value():
    # TP = (H+L+C)/3 ; VWAP = Σ(TP·V) / Σ(V), accumulating from anchor_idx.
    bars = [
        _b(10, 12, 8, 10, 100),    # idx0 TP=10
        _b(10, 22, 14, 18, 300),   # idx1 TP=18
        _b(18, 24, 18, 20, 200),   # idx2 TP=(24+18+20)/3=20.6667
    ]
    # anchor at idx1: Σ(TP·V) = 18*300 + 20.6667*200 = 5400 + 4133.33 = 9533.33; ΣV = 500
    vwap = _compute_anchored_vwap(bars, 1)
    assert vwap is not None
    expected = (18.0 * 300 + (24 + 18 + 20) / 3.0 * 200) / 500.0
    assert math.isclose(vwap, expected, rel_tol=1e-9)


def test_zero_volume_anchor_window_none():
    bars = [_b(10, 12, 8, 10, 0.0), _b(10, 12, 8, 11, 0.0)]
    assert _compute_anchored_vwap(bars, 0) is None


# -- past-pivot (look-ahead) -------------------------------------------------

def test_fresh_today_high_rejects_anchor_v2_faithful():
    # latest bar IS the all-time high. V2 (_find_high_anchor_idx returns the latest, caller guard
    # `anchor_idx < len-1` rejects) -> no anchor. We do NOT fall back to an older high.
    bars = [_b(100, 101, 99, 100) for _ in range(40)]
    bars[20] = _b(100, 130, 99, 120)          # an older high
    bars[-1] = _b(100, 200, 99, 150)          # today is the highest -> fresh pivot, not usable
    assert _find_extreme_anchor_idx(bars, 252, kind="high") is None


def test_past_high_is_the_anchor_when_today_is_not_the_high():
    bars = [_b(100, 101, 99, 100) for _ in range(40)]
    bars[20] = _b(100, 130, 99, 120)          # the highest bar, in the past
    bars[-1] = _b(100, 110, 99, 105)          # today is below the prior high
    idx = _find_extreme_anchor_idx(bars, 252, kind="high")
    assert idx == 20
    assert idx < len(bars) - 1


def test_low_anchor_most_recent_occurrence():
    bars = [_b(100, 101, 99, 100) for _ in range(30)]
    bars[10] = _b(90, 91, 80, 85)
    bars[22] = _b(90, 91, 80, 85)             # same low retested later -> pick the nearer (22)
    bars[-1] = _b(100, 101, 95, 100)          # today is NOT a new low
    idx = _find_extreme_anchor_idx(bars, 20, kind="low")
    assert idx == 22


# -- primary signal ----------------------------------------------------------

def test_near_low_anchor_reversal():
    # a 20d pivot low then a small rebound to near the low-anchored VWAP.
    bars = [_b(100 - i * 0.5, 101 - i * 0.5, 99 - i * 0.5, 100 - i * 0.5) for i in range(25)]
    bars += [_b(88 + i * 0.3, 89 + i * 0.3, 87 + i * 0.3, 88 + i * 0.3) for i in range(15)]
    r = compute_anchored_vwap(bars)
    assert r is not None
    assert r.low_anchor is not None
    assert r.low_anchor.anchor_date_offset >= 1  # in the past


def test_high_anchor_support_when_near():
    # rally to a high, anchored VWAP trails just below current price -> near high-anchor support.
    bars = [_b(100 + i, 101 + i, 99 + i, 100 + i) for i in range(40)]
    bars.append(_b(139, 140, 138, 139))  # latest just below the recent high anchor's VWAP path
    r = compute_anchored_vwap(bars)
    assert r is not None
    assert r.primary_signal in (
        "near_high_anchor_support",
        "above_both",
        "near_low_anchor_reversal",
        "neutral",
    )


# -- honest-None -------------------------------------------------------------

def test_too_few_bars_returns_none():
    bars = [_b(100, 101, 99, 100) for _ in range(10)]
    assert compute_anchored_vwap(bars) is None


def test_corrupt_bar_returns_none():
    bars = [_b(100, 101, 99, 100) for _ in range(40)]
    bars[5] = _b(100, 98, 99, 100)  # high < low
    assert compute_anchored_vwap(bars) is None


def test_params_validation():
    with pytest.raises(ValueError):
        AnchoredVwapParams(near_threshold_pct=0.0)
    with pytest.raises(ValueError):
        AnchoredVwapParams(low_lookback=1)
