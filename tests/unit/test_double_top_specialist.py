"""Tests for the pure Double-Top (M) detector (specialists/double_top.py).

Synthetic daily-bar fixtures only — no I/O. Verifies the confirmed-breakdown verdict, honest-None vs
analyzable-non-pattern, and the M geometry gates (highs ~level, intervening dip, prior uptrend,
neckline break DOWN, invalidation above the second high). The causal zigzag confirms a swing only
after a >= max(4%, 2*ATR%) reversal spanning >= 3 bars, so each leg is built deep + long enough.
The exact mirror of test_double_bottom_specialist.py.
"""
from __future__ import annotations

from dataclasses import dataclass

import pytest

from stockbot.strategies.signals.specialists.double_top import (
    DoubleTopParams,
    detect_double_top,
)


@dataclass
class _Bar:
    date: str
    open: float
    high: float
    low: float
    close: float
    volume: float


def _seg(bars, c0, c1, n, vol=1000.0, rng=0.004):
    """Append n bars whose close moves linearly c0->c1, with a small intrabar range."""
    for i in range(1, n + 1):
        c = c0 + (c1 - c0) * i / n
        o = bars[-1].close if bars else c
        hi = max(o, c) * (1 + rng)
        lo = min(o, c) * (1 - rng)
        bars.append(_Bar(f"d{len(bars)}", o, hi, lo, c, vol))
    return bars


def _build(*, prior_low=80.0, h1=120.0, neck=100.0, h2=119.0, last=92.0,
           up_n=22, down1_n=14, up2_n=14, down2_n=14):
    """Build an M: prior uptrend low -> H1 -> pullback to neckline -> H2 -> breakdown decline.

    prior_low -> h1 = the prior uptrend leg (sets prior_rise). neck = intervening low L. h2 ~ h1.
    last = the final close (< neck => confirmed). Each leg is >= min_leg_bars and deep enough for the
    causal zigzag (>= max(4%, 2*ATR%)) to confirm the swing; total >= min_bars(60), < base_window."""
    b: list[_Bar] = []
    _seg(b, prior_low - 5, prior_low, 10)       # fall into the prior swing LOW
    _seg(b, prior_low, h1, up_n)                # prior uptrend into the FIRST high (H1)
    _seg(b, h1, neck, down1_n)                  # pull back to the neckline low (L)
    _seg(b, neck, h2, up2_n)                    # rebound to the SECOND high (H2 ~ H1)
    _seg(b, h2, last, down2_n)                  # decline / breakdown toward & below the neckline
    return b


# --------------------------------------------------------------------------- #
# 1) clean M -> confirmed breakdown True
def test_detects_confirmed_double_top() -> None:
    r = detect_double_top(_build())
    assert r is not None
    assert r.is_double_top, f"reasons={r.reasons}"
    assert r.state == "confirmed"
    assert r.structure_ok
    assert r.direction == "bearish"
    assert r.neckline_price > 0
    # key levels: support = neckline (L), resistance = max(H1, H2)
    assert r.resistance_price == max(r.first_high, r.second_high)
    assert r.neckline_distance_pct < 0  # latest close is below the neckline
    assert r.highs_diff_pct <= DoubleTopParams().level_tol
    assert r.prior_rise_pct >= DoubleTopParams().min_prior_rise_pct
    assert not r.invalidated


# 2) honest-None: insufficient data
def test_none_on_insufficient_bars() -> None:
    bars: list[_Bar] = []
    _seg(bars, 100, 40, 30)  # < min_bars(60)
    assert detect_double_top(bars) is None


def test_none_on_corrupt_bar() -> None:
    bars = _build()
    bars[40].high = bars[40].low - 1.0  # high < low -> invalid
    assert detect_double_top(bars) is None


def test_none_when_no_m_structure() -> None:
    # a steady uptrend has no H-L-H triple -> nothing to measure -> honest-None
    bars: list[_Bar] = []
    _seg(bars, 100, 200, 80)
    assert detect_double_top(bars) is None


# 3) analyzable non-pattern: result with is_double_top=False + reason
def test_unlevel_highs_rejected() -> None:
    # H2 (110) is ~8% below H1 (120) -> highs_not_level
    r = detect_double_top(_build(h1=120.0, h2=110.0, neck=95.0, last=88.0))
    assert r is not None
    assert not r.is_double_top
    assert "highs_not_level" in r.reasons


def test_no_neckline_break_is_forming() -> None:
    # decline stalls above the neckline (last 108 > neck 100) -> structure ok but not confirmed
    r = detect_double_top(_build(last=108.0))
    assert r is not None
    assert not r.is_double_top
    assert "neckline_not_broken" in r.reasons
    assert r.state in ("forming", "near_neckline")


def test_no_lookahead_last_bar_cannot_confirm_pivot() -> None:
    """Regression (Codex CRITICAL 2026-06-14, rectangle_breakout 동형): the latest completed bar must
    never CONFIRM the second high H2 while that same close is the breakdown trigger. With a SHORT
    final decline (down2_n small), H2 is only confirmable once the last bar reverses down — and that
    last close also breaks the neckline. If structure swings included base[-1], the detector would
    fabricate a 'confirmed' M from a single bar doing double duty. Structure is read from base[:-1],
    so this series must NOT be reported as a confirmed double top."""
    bars = _build(down2_n=4, last=92.0)
    r = detect_double_top(bars)
    # H2 is not a strictly-past confirmed swing here -> no H-L-H over base[:-1] -> honest-None
    # (or at minimum: never a confirmed breakdown driven by the leaking last bar).
    assert r is None or not r.is_double_top


def test_latest_low_does_not_leak_into_base_facts() -> None:
    """Regression (Codex 2026-06-14): the latest completed LOW is NOT a permitted "now" input — only
    the latest close (breakdown/proximity) and latest high (invalidation) are. A manipulated final
    low must therefore not leak into the reported base_low (descriptive facts are strictly-past)."""
    bars = _build()
    clean = detect_double_top(bars)
    assert clean is not None
    last = bars[-1]
    bars[-1] = _Bar(last.date, last.open, last.high, 1.0, last.close, last.volume)  # absurd low
    leaked = detect_double_top(bars)
    assert leaked is not None
    assert leaked.base_low == clean.base_low  # the absurd final low did not move the base range
    assert leaked.base_low > 1.0


def test_invalidation_above_second_high_rejected() -> None:
    # a real M forms (H1-L-H2 confirmed) and declines, but the LATEST completed bar pops its high
    # above the second top -> the M broke up -> invalidated (rejected, not confirmed).
    bars = _build(h1=120.0, h2=119.0, neck=100.0, last=92.0)
    second_high = max(b.high for b in bars[:-1])  # the confirmed H2 region high
    last = bars[-1]
    bars[-1] = _Bar(last.date, last.open, second_high * 1.03, last.low, last.close, last.volume)
    r = detect_double_top(bars)
    assert r is not None
    assert not r.is_double_top
    assert r.invalidated
    assert "invalidated_above_second_high" in r.reasons


# 4) params override flips the verdict (config-driven, no magic numbers)
def test_params_override_strict_level_tol() -> None:
    # demand the two highs match within 0.5% -> this ~1% pair fails on level
    strict = DoubleTopParams(level_tol=0.005)
    r = detect_double_top(_build(h1=120.0, h2=119.0), strict)
    assert r is not None
    assert not r.is_double_top
    assert "highs_not_level" in r.reasons


def test_params_override_requires_deeper_prior_rise() -> None:
    # demand a 100% prior advance into H1 -> the ~50% rise here fails
    strict = DoubleTopParams(min_prior_rise_pct=1.00)
    r = detect_double_top(_build(), strict)
    assert r is not None
    assert not r.is_double_top
    assert "no_prior_uptrend" in r.reasons


# 5) fail-closed param validation (Codex MAJOR: NaN/inf threshold would silently bypass a gate)
def test_nonfinite_param_rejected() -> None:
    with pytest.raises(ValueError):
        DoubleTopParams(level_tol=float("nan"))


def test_empty_base_window_rejected() -> None:
    with pytest.raises(ValueError):
        DoubleTopParams(base_window=0)


def test_nonint_base_window_rejected() -> None:
    # nan < 1 is False -> a bare "< 1" check would let it slip through to crash slicing.
    with pytest.raises(ValueError):
        DoubleTopParams(base_window=float("inf"))


def test_negative_confirm_pct_rejected() -> None:
    with pytest.raises(ValueError):
        DoubleTopParams(confirm_pct=-0.01)


def test_inverted_dip_band_rejected() -> None:
    with pytest.raises(ValueError):
        DoubleTopParams(min_mid_dip_pct=0.50, max_mid_dip_pct=0.10)
