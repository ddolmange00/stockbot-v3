"""Tests for the pure Triple-Bottom detector (specialists/triple_bottom.py).

Synthetic daily-bar fixtures only — no I/O. Verifies the confirmed-reversal verdict, honest-None vs
analyzable-non-pattern, and the L-H-L-H-L geometry gates (three lows ~level, the two intervening
rallies, prior downtrend, neckline break, invalidation below the third low). The causal zigzag
confirms a swing only after a >= max(4%, 2*ATR%) reversal spanning >= 3 bars, so each leg is built
deep + long enough; the structure (L-H-L-H-L + prior downtrend) needs many bars so fixtures are long.
"""
from __future__ import annotations

from dataclasses import dataclass

import pytest

from stockbot.strategies.signals.specialists.triple_bottom import (
    TripleBottomParams,
    detect_triple_bottom,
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


def _build(*, prior_high=140.0, l1=100.0, h1=120.0, l2=101.0, h2=121.0, l3=100.5,
           last=130.0, down_n=24, up1_n=14, down2_n=14, up2_n=14, down3_n=14, up3_n=16):
    """Build a triple bottom: prior downtrend → L1 → H1 → L2 → H2 → L3 → breakout recovery.

    prior_high → l1 = the prior downtrend leg (sets prior_drop). h1/h2 = the two intervening highs
    (neckline region). l2/l3 ~ l1. last = the final close (> resistance ⇒ confirmed). Each leg is
    >= min_leg_bars and deep enough for the causal zigzag (>= max(4%, 2*ATR%)) to confirm the swing;
    total >= min_bars(80), <= base_window(180)."""
    b: list[_Bar] = []
    _seg(b, prior_high + 5, prior_high, 10)     # rise into the prior swing HIGH
    _seg(b, prior_high, l1, down_n)             # prior downtrend into the FIRST low (L1)
    _seg(b, l1, h1, up1_n)                      # rebound to the first intervening high (H1)
    _seg(b, h1, l2, down2_n)                    # pull back to the SECOND low (L2 ~ L1)
    _seg(b, l2, h2, up2_n)                      # rebound to the second intervening high (H2)
    _seg(b, h2, l3, down3_n)                    # pull back to the THIRD low (L3 ~ L1/L2)
    _seg(b, l3, last, up3_n)                    # recovery / breakout toward & above the neckline
    return b


# --------------------------------------------------------------------------- #
# 1) clean triple bottom -> confirmed reversal True
def test_detects_confirmed_triple_bottom() -> None:
    r = detect_triple_bottom(_build())
    assert r is not None
    assert r.is_triple_bottom, f"reasons={r.reasons}"
    assert r.state == "confirmed"
    assert r.structure_ok
    assert r.neckline_price > 0
    # key levels: resistance = neckline (max of the two highs by default), support = min(L1,L2,L3)
    assert r.support_price == min(r.first_low, r.second_low, r.third_low)
    assert r.neckline_price == max(r.first_high, r.second_high)
    assert r.neckline_distance_pct < 0  # latest close is above the neckline
    assert r.lows_spread_pct <= TripleBottomParams().level_tol
    assert r.prior_drop_pct >= TripleBottomParams().min_prior_drop_pct
    assert not r.invalidated


# 2) honest-None: insufficient / no-structure data
def test_none_on_insufficient_bars() -> None:
    bars: list[_Bar] = []
    _seg(bars, 40, 100, 50)  # < min_bars(80)
    assert detect_triple_bottom(bars) is None


def test_none_on_corrupt_bar() -> None:
    bars = _build()
    bars[50].high = bars[50].low - 1.0  # high < low -> invalid
    assert detect_triple_bottom(bars) is None


def test_none_when_no_lhlhl_structure() -> None:
    # a steady downtrend has no L-H-L-H-L quintuple -> nothing to measure -> honest-None
    bars: list[_Bar] = []
    _seg(bars, 200, 100, 100)
    assert detect_triple_bottom(bars) is None


def test_none_on_only_double_bottom() -> None:
    # only TWO lows (L-H-L, no third) -> no L-H-L-H-L -> honest-None
    bars: list[_Bar] = []
    _seg(bars, 145, 140, 10)
    _seg(bars, 140, 100, 24)   # prior downtrend -> L1
    _seg(bars, 100, 120, 14)   # -> H1
    _seg(bars, 120, 101, 14)   # -> L2
    _seg(bars, 101, 130, 18)   # recovery (no third bottom)
    assert detect_triple_bottom(bars) is None


# 3) analyzable non-pattern: result with is_triple_bottom=False + reason
def test_unlevel_lows_rejected() -> None:
    # L3 (109) is ~9% above L1 (100) -> lows spread exceeds level_tol
    r = detect_triple_bottom(_build(l1=100.0, l2=101.0, l3=109.0, h1=125.0, h2=126.0, last=135.0))
    assert r is not None
    assert not r.is_triple_bottom
    assert "lows_not_level" in r.reasons


def test_no_neckline_break_is_forming() -> None:
    # recovery stalls below the neckline (last 112 < neck ~121) -> structure ok but not confirmed
    r = detect_triple_bottom(_build(last=112.0))
    assert r is not None
    assert not r.is_triple_bottom
    assert "neckline_not_broken" in r.reasons
    assert r.state in ("forming", "near_neckline")


def test_invalidation_below_third_low_rejected() -> None:
    # a real triple bottom forms and recovers, but the LATEST completed bar dips its low below the
    # third bottom -> the pattern broke down -> invalidated (rejected, not confirmed).
    bars = _build()
    third_low = min(b.low for b in bars[:-1])  # the confirmed low region
    last = bars[-1]
    bars[-1] = _Bar(last.date, last.open, last.high, third_low * 0.97, last.close, last.volume)
    r = detect_triple_bottom(bars)
    assert r is not None
    assert not r.is_triple_bottom
    assert r.invalidated
    assert "invalidated_below_support" in r.reasons


# 4) params override flips the verdict (config-driven, no magic numbers)
def test_params_override_strict_level_tol() -> None:
    # demand the three lows match within 0.3% -> the ~1% spread here fails on level
    strict = TripleBottomParams(level_tol=0.003)
    r = detect_triple_bottom(_build(l1=100.0, l2=101.0, l3=100.5), strict)
    assert r is not None
    assert not r.is_triple_bottom
    assert "lows_not_level" in r.reasons


def test_params_override_requires_deeper_prior_drop() -> None:
    # demand a 60% prior decline into L1 -> the ~29% drop here fails
    strict = TripleBottomParams(min_prior_drop_pct=0.60)
    r = detect_triple_bottom(_build(), strict)
    assert r is not None
    assert not r.is_triple_bottom
    assert "no_prior_downtrend" in r.reasons


def test_params_override_neckline_mode_mean() -> None:
    # neckline_mode='mean' -> resistance = average of the two highs (not the max)
    r = detect_triple_bottom(_build(h1=118.0, h2=122.0), TripleBottomParams(neckline_mode="mean"))
    assert r is not None
    assert r.neckline_price == pytest.approx((r.first_high + r.second_high) / 2.0)


# 5) fail-closed param validation (Codex MAJOR: NaN/inf threshold would silently bypass a gate)
def test_nonfinite_param_rejected() -> None:
    with pytest.raises(ValueError):
        TripleBottomParams(level_tol=float("nan"))


def test_empty_base_window_rejected() -> None:
    with pytest.raises(ValueError):
        TripleBottomParams(base_window=0)


def test_inverted_rally_band_rejected() -> None:
    with pytest.raises(ValueError):
        TripleBottomParams(min_mid_rally_pct=0.50, max_mid_rally_pct=0.10)


def test_bad_neckline_mode_rejected() -> None:
    with pytest.raises(ValueError):
        TripleBottomParams(neckline_mode="median")  # type: ignore[arg-type]


# 6) Codex-found-defect regressions
def test_negative_confirm_pct_rejected() -> None:
    # a negative confirm_pct would push the breakout line below the neckline, so "confirmed" would
    # no longer require a real upside break (Codex finding 3) -> fail-closed at construction.
    with pytest.raises(ValueError):
        TripleBottomParams(confirm_pct=-0.05)


def test_negative_proximity_rejected() -> None:
    with pytest.raises(ValueError):
        TripleBottomParams(neckline_proximity_pct=-0.01)


def test_no_false_neckline_not_broken_when_above() -> None:
    # structure invalid (unlevel lows) but the close is already ABOVE the neckline -> the reason
    # "neckline_not_broken" would be factually false and must NOT be appended (Codex finding 1).
    r = detect_triple_bottom(_build(l1=100.0, l2=101.0, l3=109.0, h1=125.0, h2=126.0, last=135.0))
    assert r is not None
    assert not r.is_triple_bottom
    assert "lows_not_level" in r.reasons
    assert r.neckline_distance_pct < 0  # close is above the neckline
    assert "neckline_not_broken" not in r.reasons


def test_dip_inside_support_band_not_invalidated() -> None:
    # L3 is the HIGHEST of the tolerated support cluster; the latest low dips below L3 but stays
    # above the support floor min(L1,L2,L3) -> NOT an invalidation (uses support_price, Codex F2).
    bars = _build(l1=100.0, l2=100.5, l3=103.0, h1=125.0, h2=126.0, last=135.0)
    r0 = detect_triple_bottom(bars)
    assert r0 is not None
    support = r0.support_price
    third = r0.third_low
    assert third > support  # L3 sits above the cluster floor
    # set the final low strictly between support and L3
    mid = (support + third) / 2.0
    last = bars[-1]
    bars[-1] = _Bar(last.date, last.open, last.high, mid, last.close, last.volume)
    r = detect_triple_bottom(bars)
    assert r is not None
    assert not r.invalidated, f"support={support} third={third} latest_low={mid}"
    assert "invalidated_below_support" not in r.reasons


def test_no_lookahead_last_bar_cannot_confirm_pivot() -> None:
    """Regression (Codex lookahead 2026-06-22, double_top/rectangle 동형): the latest completed bar
    must never CONFIRM the third bottom (L3) while that same close is the breakout trigger. With a
    SHORT final recovery leg (up3_n small), L3 is only confirmable once the last bar recovers — and
    that last close also breaks out above resistance. Structure is read from base[:-1], so this must
    NOT be reported as a confirmed triple bottom."""
    r = detect_triple_bottom(_build(up3_n=4, last=130.0))
    assert r is None or not r.is_triple_bottom
