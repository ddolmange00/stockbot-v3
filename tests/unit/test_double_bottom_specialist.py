"""Tests for the pure Double-Bottom (W) detector (specialists/double_bottom.py).

Synthetic daily-bar fixtures only — no I/O. Verifies the confirmed-reversal verdict, honest-None vs
analyzable-non-pattern, and the W geometry gates (lows ~level, intervening rally, prior downtrend,
neckline break, invalidation below the second low). The causal zigzag confirms a swing only after a
>= max(4%, 2*ATR%) reversal spanning >= 3 bars, so each leg is built deep + long enough.
"""
from __future__ import annotations

from dataclasses import dataclass

import pytest

from stockbot.strategies.signals.specialists.double_bottom import (
    DoubleBottomParams,
    detect_double_bottom,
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


def _build(*, prior_high=140.0, l1=100.0, neck=120.0, l2=101.0, last=128.0,
           down_n=22, up1_n=14, down2_n=14, up2_n=14):
    """Build a W: prior downtrend high -> L1 -> rally to neckline -> L2 -> breakout recovery.

    prior_high -> l1 = the prior downtrend leg (sets prior_drop). neck = intervening high H. l2 ~ l1.
    last = the final close (> neck => confirmed). Each leg is >= min_leg_bars and deep enough for the
    causal zigzag (>= max(4%, 2*ATR%)) to confirm the swing; total >= min_bars(60), < base_window."""
    b: list[_Bar] = []
    _seg(b, prior_high + 5, prior_high, 10)     # rise into the prior swing HIGH
    _seg(b, prior_high, l1, down_n)             # prior downtrend into the FIRST low (L1)
    _seg(b, l1, neck, up1_n)                    # rebound to the neckline high (H)
    _seg(b, neck, l2, down2_n)                  # pull back to the SECOND low (L2 ~ L1)
    _seg(b, l2, last, up2_n)                    # recovery / breakout toward & above the neckline
    return b


# --------------------------------------------------------------------------- #
# 1) clean W -> confirmed reversal True
def test_detects_confirmed_double_bottom() -> None:
    r = detect_double_bottom(_build())
    assert r is not None
    assert r.is_double_bottom, f"reasons={r.reasons}"
    assert r.state == "confirmed"
    assert r.structure_ok
    assert r.neckline_price > 0
    # key levels: resistance = neckline (H), support = min(L1, L2)
    assert r.support_price == min(r.first_low, r.second_low)
    assert r.neckline_distance_pct < 0  # latest close is above the neckline
    assert r.lows_diff_pct <= DoubleBottomParams().level_tol
    assert r.prior_drop_pct >= DoubleBottomParams().min_prior_drop_pct
    assert not r.invalidated


# 2) honest-None: insufficient data
def test_none_on_insufficient_bars() -> None:
    bars: list[_Bar] = []
    _seg(bars, 40, 100, 30)  # < min_bars(60)
    assert detect_double_bottom(bars) is None


def test_none_on_corrupt_bar() -> None:
    bars = _build()
    bars[40].high = bars[40].low - 1.0  # high < low -> invalid
    assert detect_double_bottom(bars) is None


def test_none_when_no_w_structure() -> None:
    # a steady downtrend has no L-H-L triple -> nothing to measure -> honest-None
    bars: list[_Bar] = []
    _seg(bars, 200, 100, 80)
    assert detect_double_bottom(bars) is None


# 3) analyzable non-pattern: result with is_double_bottom=False + reason
def test_unlevel_lows_rejected() -> None:
    # L2 (108) is ~8% above L1 (100) -> lows_not_level
    r = detect_double_bottom(_build(l1=100.0, l2=108.0, neck=125.0, last=130.0))
    assert r is not None
    assert not r.is_double_bottom
    assert "lows_not_level" in r.reasons


def test_no_neckline_break_is_forming() -> None:
    # recovery stalls below the neckline (last 112 < neck 120) -> structure ok but not confirmed
    r = detect_double_bottom(_build(last=112.0))
    assert r is not None
    assert not r.is_double_bottom
    assert "neckline_not_broken" in r.reasons
    assert r.state in ("forming", "near_neckline")


def test_invalidation_below_second_low_rejected() -> None:
    # a real W forms (L1-H-L2 confirmed) and recovers, but the LATEST completed bar dips its low
    # below the second bottom -> the W broke down -> invalidated (rejected, not confirmed).
    bars = _build(l1=100.0, l2=101.0, neck=120.0, last=128.0)
    second_low = min(b.low for b in bars[:-1])  # the confirmed L2 region low
    last = bars[-1]
    bars[-1] = _Bar(last.date, last.open, last.high, second_low * 0.97, last.close, last.volume)
    r = detect_double_bottom(bars)
    assert r is not None
    assert not r.is_double_bottom
    assert r.invalidated
    assert "invalidated_below_second_low" in r.reasons


# 4) params override flips the verdict (config-driven, no magic numbers)
def test_params_override_strict_level_tol() -> None:
    # demand the two lows match within 0.5% -> this ~1% pair fails on level
    strict = DoubleBottomParams(level_tol=0.005)
    r = detect_double_bottom(_build(l1=100.0, l2=101.0), strict)
    assert r is not None
    assert not r.is_double_bottom
    assert "lows_not_level" in r.reasons


def test_params_override_requires_deeper_prior_drop() -> None:
    # demand a 60% prior decline into L1 -> the ~29% drop here fails
    strict = DoubleBottomParams(min_prior_drop_pct=0.60)
    r = detect_double_bottom(_build(), strict)
    assert r is not None
    assert not r.is_double_bottom
    assert "no_prior_downtrend" in r.reasons


# 5) fail-closed param validation (Codex MAJOR: NaN/inf threshold would silently bypass a gate)
def test_nonfinite_param_rejected() -> None:
    with pytest.raises(ValueError):
        DoubleBottomParams(level_tol=float("nan"))


def test_empty_base_window_rejected() -> None:
    with pytest.raises(ValueError):
        DoubleBottomParams(base_window=0)


def test_inverted_rally_band_rejected() -> None:
    with pytest.raises(ValueError):
        DoubleBottomParams(min_mid_rally_pct=0.50, max_mid_rally_pct=0.10)
