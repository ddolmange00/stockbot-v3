"""Tests for the pure Oversold-Reversal detector (specialists/oversold.py).

Synthetic daily-bar fixtures only. Verifies the verdict, honest-None contract, and the
falling-knife filter (the confirmation the naive V2 version lacked).
"""
from __future__ import annotations

from dataclasses import dataclass

from stockbot.strategies.signals.specialists.oversold import (
    OversoldParams,
    detect_oversold_reversal,
)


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


def _oversold_in_uptrend():
    """Long uptrend (close ends above MA200) -> sharp high-volume drop (oversold,
    capitulation) -> a confirmed green reversal bar today."""
    bars = [_Bar("d0", 100, 101, 99, 100, 1000)]
    _seg(bars, 100, 200, 205, 1000)        # secular uptrend
    _seg(bars, 200, 165, 6, 3500)          # sharp drop on heavy volume
    bars.append(_Bar("dR", 165, 173, 163, 172, 3000))  # reversal candle (green, > prior close)
    return bars


# -- happy path --------------------------------------------------------------

def test_oversold_reversal_in_uptrend_detected():
    r = detect_oversold_reversal(_oversold_in_uptrend())
    assert r is not None
    assert r.is_oversold_reversal is True
    assert r.reasons == []
    assert r.rsi <= 35.0
    assert r.reversal_candle is True
    assert r.in_uptrend is True
    assert r.capitulation_vrat >= 1.5


# -- falling-knife filter (the V2 gap) ---------------------------------------

def test_downtrend_is_falling_knife():
    bars = [_Bar("d0", 200, 202, 198, 200, 1000)]
    _seg(bars, 200, 110, 210, 3500)                     # steady downtrend, below MA200
    bars.append(_Bar("dK", 111, 113, 109, 112, 4000))   # small green bounce
    r = detect_oversold_reversal(bars)
    assert r is not None
    assert r.is_oversold_reversal is False
    assert "falling_knife" in r.reasons
    assert r.in_uptrend is False


# -- non-pattern reasons -----------------------------------------------------

def test_no_reversal_candle_when_still_falling():
    bars = [_Bar("d0", 100, 101, 99, 100, 1000)]
    _seg(bars, 100, 200, 205, 1000)
    _seg(bars, 200, 165, 6, 3500)
    bars.append(_Bar("dD", 168, 169, 160, 162, 3000))  # red bar, close < prior close
    r = detect_oversold_reversal(bars)
    assert r is not None
    assert r.reversal_candle is False
    assert "no_reversal_candle" in r.reasons


def test_not_oversold_when_rsi_high():
    bars = [_Bar("d0", 100, 101, 99, 100, 1000)]
    _seg(bars, 100, 200, 211, 1000)                     # pure uptrend, RSI high
    r = detect_oversold_reversal(bars)
    assert r is not None
    assert "not_oversold" in r.reasons
    assert r.is_oversold_reversal is False


# -- Connors alt qualifier (RSI(2)<10 ∧ close>MA200) -------------------------

def _connors_still_falling():
    """Uptrend (close ends well above MA200) → a sharp multi-day fall whose LAST bars are all
    red (RSI(2) → ~0), but the dip is shallow enough that close stays above MA200. The classic
    path fails (no reversal candle) yet the Connors alt path qualifies."""
    bars = [_Bar("d0", 100, 101, 99, 100, 1000)]
    _seg(bars, 100, 200, 205, 1000)        # secular uptrend
    _seg(bars, 200, 185, 5, 1000)          # sharp fall, no capitulation volume, still red today
    return bars


def test_connors_alt_path_detects_without_reversal_candle():
    r = detect_oversold_reversal(_connors_still_falling())
    assert r is not None
    assert r.rsi_fast < 10.0
    assert r.in_uptrend is True
    assert r.reversal_candle is False            # classic path could NOT confirm a reversal
    assert r.via_classic is False
    assert r.via_connors is True
    assert r.is_oversold_reversal is True


def test_connors_gate_is_load_bearing_boundary():
    # with the Connors ceiling pushed to 0, RSI(2)=0 is NOT < 0 → alt path closed; classic also
    # fails (no reversal candle) → no detection. Proves the < is strict and the gate real.
    r = detect_oversold_reversal(
        _connors_still_falling(), OversoldParams(connors_rsi_fast_max=0.0)
    )
    assert r is not None
    assert r.via_connors is False
    assert r.via_classic is False
    assert r.is_oversold_reversal is False


def test_connors_requires_uptrend_not_falling_knife():
    # deep steady downtrend below MA200: RSI(2) is oversold but in_uptrend is False → the Connors
    # alt path must NOT wave the falling knife through (close>MA200 is the load-bearing filter).
    bars = [_Bar("d0", 200, 202, 198, 200, 1000)]
    _seg(bars, 200, 110, 210, 1000)                      # steady downtrend, below MA200
    _seg(bars, 110, 100, 4, 1000)                        # more falling → RSI(2) low
    r = detect_oversold_reversal(bars)
    assert r is not None
    assert r.rsi_fast < 10.0
    assert r.in_uptrend is False
    assert r.via_connors is False
    assert r.is_oversold_reversal is False


def test_classic_path_still_sets_via_classic():
    r = detect_oversold_reversal(_oversold_in_uptrend())
    assert r is not None
    assert r.via_classic is True
    assert r.is_oversold_reversal is True


# -- honest-None -------------------------------------------------------------

def test_too_few_bars_returns_none():
    bars = _seg([_Bar("d0", 100, 101, 99, 100, 1000)], 100, 120, 50, 1000)
    assert detect_oversold_reversal(bars) is None


def test_corrupt_bar_returns_none():
    bars = _oversold_in_uptrend()
    bars[100].high = bars[100].low - 1.0
    assert detect_oversold_reversal(bars) is None


def test_open_outside_high_low_returns_none():
    # an impossible candle (open below the low) must be rejected, not waved through
    # as a valid bar (Codex code review 2026-06-02 — bars_finite_valid open guard).
    bars = _oversold_in_uptrend()
    bars[-1].open = bars[-1].low - 5.0
    assert detect_oversold_reversal(bars) is None
