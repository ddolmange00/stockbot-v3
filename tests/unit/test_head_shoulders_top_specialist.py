"""Tests for the pure Head-and-Shoulders TOP detector (specialists/head_shoulders_top.py).

Synthetic daily-bar fixtures only — no I/O. Verifies the confirmed-bearish-reversal verdict,
honest-None vs analyzable-non-pattern, and the H&S-top geometry gates (head highest, shoulders
~level, near-flat neckline, prior uptrend, neckline breakDOWN, invalidation above the right
shoulder). The causal zigzag confirms a swing only after a >= max(4%, 2*ATR%) reversal spanning
>= 3 bars, so each of the five legs is built deep + long enough; the structure is H-L-H-L-H
(LS, N1, HEAD, N2, RS). This is the MIRROR of the inverse-H&S fixture (highs/lows + break direction
flipped).
"""
from __future__ import annotations

from dataclasses import dataclass

import pytest

from stockbot.strategies.signals.specialists.head_shoulders_top import (
    HeadShouldersTopParams,
    detect_head_shoulders_top,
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


def _build(*, prior_low=90.0, ls=130.0, n1=116.0, head=140.0, n2=115.0, rs=129.0, last=108.0,
           up_n=22, down1_n=12, up2_n=12, down2_n=12, up3_n=12, down3_n=12):
    """Build a head-and-shoulders TOP: prior uptrend → LS → N1 → HEAD (higher) → N2 → RS → breakDOWN.

    prior_low -> ls = the prior uptrend leg (sets prior_rise). n1/n2 = the two reaction lows
    (neckline). head > both shoulders. rs ~ ls. last = the final close (< neckline => confirmed).
    Each leg is >= min_leg_bars and deep enough for the causal zigzag (>= max(4%, 2*ATR%)) to confirm
    the swing; total >= min_bars(80), <= base_window(160)."""
    b: list[_Bar] = []
    _seg(b, prior_low - 5, prior_low, 10)     # fall into the prior swing LOW
    _seg(b, prior_low, ls, up_n)              # prior uptrend into the LEFT shoulder (LS)
    _seg(b, ls, n1, down1_n)                   # pull back to reaction-low N1
    _seg(b, n1, head, up2_n)                   # rally to the HEAD (highest peak)
    _seg(b, head, n2, down2_n)                 # pull back to reaction-low N2 (neckline)
    _seg(b, n2, rs, up3_n)                      # rebound to the RIGHT shoulder (RS ~ LS)
    _seg(b, rs, last, down3_n)                  # roll-over / breakdown toward & below the neckline
    return b


# --------------------------------------------------------------------------- #
# 1) clean H&S top -> confirmed bearish reversal True
def test_detects_confirmed_hs_top() -> None:
    r = detect_head_shoulders_top(_build())
    assert r is not None
    assert r.is_hs_top, f"reasons={r.reasons}"
    assert r.state == "confirmed"
    assert r.structure_ok
    assert r.direction == "bearish"
    assert r.neckline_price > 0
    # head is the highest peak, above both shoulders
    assert r.head > r.left_shoulder and r.head > r.right_shoulder
    assert r.head_height_pct >= HeadShouldersTopParams().min_head_height_pct
    # shoulders are ~level
    assert r.shoulder_diff_pct <= HeadShouldersTopParams().shoulder_symmetry_tol
    # key levels: support = neckline (now), resistance = HEAD high
    assert r.resistance_price == r.head
    assert r.neckline_distance_pct < 0  # latest close is below the neckline
    assert r.prior_rise_pct >= HeadShouldersTopParams().min_prior_rise_pct
    assert not r.invalidated


# 2) honest-None: insufficient data
def test_none_on_insufficient_bars() -> None:
    bars: list[_Bar] = []
    _seg(bars, 120, 40, 40)  # < min_bars(80)
    assert detect_head_shoulders_top(bars) is None


def test_none_on_corrupt_bar() -> None:
    bars = _build()
    bars[50].high = bars[50].low - 1.0  # high < low -> invalid
    assert detect_head_shoulders_top(bars) is None


def test_none_when_no_structure() -> None:
    # a steady uptrend has no H-L-H-L-H quintuple -> nothing to measure -> honest-None
    bars: list[_Bar] = []
    _seg(bars, 100, 240, 100)
    assert detect_head_shoulders_top(bars) is None


# 3) analyzable non-pattern: result with is_hs_top=False + reason
def test_asymmetric_shoulders_rejected() -> None:
    # RS (110) sits ~15% below LS (130) -> shoulders_asymmetric. Keep head highest, neckline flat.
    r = detect_head_shoulders_top(
        _build(ls=130.0, n1=100.0, head=150.0, n2=99.0, rs=110.0, last=92.0)
    )
    assert r is not None
    assert not r.is_hs_top
    assert "shoulders_asymmetric" in r.reasons


def test_head_too_shallow_rejected() -> None:
    # HEAD (132) is only ~1.5% above the shoulders (130) -> head_too_shallow (< default 3%).
    r = detect_head_shoulders_top(
        _build(ls=130.0, n1=116.0, head=132.0, n2=115.0, rs=129.0, last=108.0),
        HeadShouldersTopParams(min_head_height_pct=0.03),
    )
    assert r is not None
    assert not r.is_hs_top
    assert "head_too_shallow" in r.reasons


def test_no_neckline_break_is_forming() -> None:
    # RS confirms (a real pullback off the right shoulder) but the roll-over STALLS above the neckline
    # (last 122 > neckline ~115) -> structure ok but NOT a confirmed breakdown. (A weaker pullback
    # off RS would not reverse enough for the causal zigzag to confirm RS at all -> honest-None;
    # this asserts the analyzable "forming/near" branch where all five swings are confirmed.)
    r = detect_head_shoulders_top(_build(last=122.0))
    assert r is not None
    assert not r.is_hs_top
    assert "neckline_not_broken" in r.reasons
    assert r.state in ("forming", "near_neckline")


def test_invalidation_above_right_shoulder_rejected() -> None:
    # a real H&S top forms and rolls over, but the LATEST completed bar pushes its high above the
    # right shoulder -> the structure broke up -> invalidated (rejected, not confirmed).
    bars = _build()
    r0 = detect_head_shoulders_top(bars)
    assert r0 is not None
    rs_high = r0.right_shoulder
    last = bars[-1]
    bars[-1] = _Bar(last.date, last.open, rs_high * 1.05, last.low, last.close, last.volume)
    r = detect_head_shoulders_top(bars)
    assert r is not None
    assert not r.is_hs_top
    assert r.invalidated
    assert "invalidated_above_right_shoulder" in r.reasons


# 4) params override flips the verdict (config-driven, no magic numbers)
def test_params_override_strict_shoulder_symmetry() -> None:
    # demand the two shoulders match within 0.2% -> the ~0.8% pair (ls=130, rs=129) fails on symmetry.
    strict = HeadShouldersTopParams(shoulder_symmetry_tol=0.002)
    r = detect_head_shoulders_top(_build(ls=130.0, rs=129.0), strict)
    assert r is not None
    assert not r.is_hs_top
    assert "shoulders_asymmetric" in r.reasons


def test_params_override_requires_deeper_prior_rise() -> None:
    # demand a 200% prior advance into LS -> the ~44% rise here fails.
    strict = HeadShouldersTopParams(min_prior_rise_pct=2.0)
    r = detect_head_shoulders_top(_build(), strict)
    assert r is not None
    assert not r.is_hs_top
    assert "no_prior_uptrend" in r.reasons


# 5) fail-closed param validation
def test_nonfinite_param_rejected() -> None:
    with pytest.raises(ValueError):
        HeadShouldersTopParams(shoulder_symmetry_tol=float("nan"))


def test_empty_base_window_rejected() -> None:
    with pytest.raises(ValueError):
        HeadShouldersTopParams(base_window=0)


def test_negative_neckline_slope_tol_rejected() -> None:
    with pytest.raises(ValueError):
        HeadShouldersTopParams(max_neckline_slope_pct=-0.01)


def test_negative_confirm_pct_rejected() -> None:
    # a negative confirm_pct would fabricate a breakdown (close < neckline*(1+0.99) is trivially
    # true for any close at/under a high neckline) -> a sub-break close falsely "confirmed".
    with pytest.raises(ValueError):
        HeadShouldersTopParams(confirm_pct=-0.5)


def test_negative_proximity_pct_rejected() -> None:
    with pytest.raises(ValueError):
        HeadShouldersTopParams(neckline_proximity_pct=-0.01)


# Codex MAJOR (2026-06-14): a NEGATIVE ratio threshold silently bypasses the gate it guards and
# fabricates a confirmed pattern. e.g. min_prior_rise_pct=-2.0 clears no_prior_uptrend on a series
# with NO prior swing low (prior_rise == -1.0); min_head_height_pct < 0 clears a flat head;
# shoulder_symmetry_tol < 0 makes every diff > tol fire. Pin all ratio thresholds >= 0 (fail-closed).
def test_negative_min_prior_rise_pct_rejected() -> None:
    with pytest.raises(ValueError):
        HeadShouldersTopParams(min_prior_rise_pct=-2.0)


def test_negative_min_head_height_pct_rejected() -> None:
    with pytest.raises(ValueError):
        HeadShouldersTopParams(min_head_height_pct=-1.0)


def test_negative_shoulder_symmetry_tol_rejected() -> None:
    with pytest.raises(ValueError):
        HeadShouldersTopParams(shoulder_symmetry_tol=-0.01)


def test_negative_reversal_min_pct_rejected() -> None:
    with pytest.raises(ValueError):
        HeadShouldersTopParams(reversal_min_pct=-0.04)


def test_negative_reversal_atr_mult_rejected() -> None:
    with pytest.raises(ValueError):
        HeadShouldersTopParams(reversal_atr_mult=-1.0)


# Codex MAJOR (2026-06-14): near_neckline is a MAGNITUDE proximity, not a one-sided `<=`. A close
# far BELOW the neckline that merely failed a structural gate must NOT read "near" — it is well
# through the neckline, so it stays "forming". (neckline_distance = (close - neckline)/neckline, so
# a bare `<= proximity` is True for any sub-neckline close.)
def test_far_below_neckline_is_forming_not_near() -> None:
    # last=50 sits ~56% below the neckline; force a structural fail (impossible head height) so it
    # is not "confirmed", then assert it is "forming", NOT a false "near_neckline".
    p = HeadShouldersTopParams(min_head_height_pct=1.0, neckline_proximity_pct=0.01)
    r = detect_head_shoulders_top(_build(last=50.0), p)
    assert r is not None
    assert not r.is_hs_top
    assert r.neckline_distance_pct < -0.1   # far below the neckline
    assert r.state == "forming"
    assert not r.near_neckline


def test_nan_window_rejected() -> None:
    with pytest.raises(ValueError):
        HeadShouldersTopParams(base_window=float("nan"))


def test_inf_window_rejected() -> None:
    with pytest.raises(ValueError):
        HeadShouldersTopParams(min_bars=float("inf"))


def test_float_window_rejected() -> None:
    with pytest.raises(ValueError):
        HeadShouldersTopParams(base_window=10.5)


def test_no_lookahead_last_bar_cannot_confirm_pivot() -> None:
    """Regression (Codex lookahead 2026-06-22, double_top/rectangle 동형): the latest completed bar
    must never CONFIRM the RIGHT shoulder (RS) while that same close is the breakdown trigger. With a
    SHORT final breakdown leg (down3_n small), RS is only confirmable once the last bar rolls over —
    and that last close also breaks the neckline. Structure is read from base[:-1], so a single bar
    cannot do double duty: this must NOT be reported as a confirmed H&S top."""
    r = detect_head_shoulders_top(_build(down3_n=4, last=108.0))
    assert r is None or not r.is_hs_top
