"""Tests for the pure Inverse Head-and-Shoulders detector (specialists/inverse_head_shoulders.py).

Synthetic daily-bar fixtures only — no I/O. Verifies the confirmed-reversal verdict, honest-None vs
analyzable-non-pattern, and the iH&S geometry gates (head deepest, shoulders ~level, near-flat
neckline, prior downtrend, neckline break, invalidation below the right shoulder). The causal zigzag
confirms a swing only after a >= max(4%, 2*ATR%) reversal spanning >= 3 bars, so each of the five
legs is built deep + long enough; the structure is L-H-L-H-L (LS, R1, HEAD, R2, RS).
"""
from __future__ import annotations

from dataclasses import dataclass

import pytest

from stockbot.strategies.signals.specialists.inverse_head_shoulders import (
    InverseHsParams,
    detect_inverse_head_shoulders,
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


def _build(*, prior_high=150.0, ls=110.0, r1=124.0, head=100.0, r2=125.0, rs=111.0, last=132.0,
           down_n=22, up1_n=12, down2_n=12, up2_n=12, down3_n=12, up3_n=12):
    """Build an inverse H&S: prior downtrend → LS → R1 → HEAD (deeper) → R2 → RS → breakout.

    prior_high -> ls = the prior downtrend leg (sets prior_drop). r1/r2 = the two reaction highs
    (neckline). head < both shoulders. rs ~ ls. last = the final close (> neckline => confirmed).
    Each leg is >= min_leg_bars and deep enough for the causal zigzag (>= max(4%, 2*ATR%)) to confirm
    the swing; total >= min_bars(80), <= base_window(160)."""
    b: list[_Bar] = []
    _seg(b, prior_high + 5, prior_high, 10)   # rise into the prior swing HIGH
    _seg(b, prior_high, ls, down_n)           # prior downtrend into the LEFT shoulder (LS)
    _seg(b, ls, r1, up1_n)                     # rebound to reaction-high R1
    _seg(b, r1, head, down2_n)                 # drop to the HEAD (deepest low)
    _seg(b, head, r2, up2_n)                   # rebound to reaction-high R2 (neckline)
    _seg(b, r2, rs, down3_n)                   # pull back to the RIGHT shoulder (RS ~ LS)
    _seg(b, rs, last, up3_n)                   # recovery / breakout toward & above the neckline
    return b


# --------------------------------------------------------------------------- #
# 1) clean inverse H&S -> confirmed reversal True
def test_detects_confirmed_inverse_hs() -> None:
    r = detect_inverse_head_shoulders(_build())
    assert r is not None
    assert r.is_inverse_hs, f"reasons={r.reasons}"
    assert r.state == "confirmed"
    assert r.structure_ok
    assert r.neckline_price > 0
    # head is the deepest low, below both shoulders
    assert r.head < r.left_shoulder and r.head < r.right_shoulder
    assert r.head_depth_pct >= InverseHsParams().min_head_depth_pct
    # shoulders are ~level
    assert r.shoulder_diff_pct <= InverseHsParams().shoulder_symmetry_tol
    # key levels: resistance = neckline (now), support = RS low
    assert r.support_price == r.right_shoulder
    assert r.neckline_distance_pct < 0  # latest close is above the neckline
    assert r.prior_drop_pct >= InverseHsParams().min_prior_drop_pct
    assert not r.invalidated


# 2) honest-None: insufficient data
def test_none_on_insufficient_bars() -> None:
    bars: list[_Bar] = []
    _seg(bars, 40, 120, 40)  # < min_bars(80)
    assert detect_inverse_head_shoulders(bars) is None


def test_none_on_corrupt_bar() -> None:
    bars = _build()
    bars[50].high = bars[50].low - 1.0  # high < low -> invalid
    assert detect_inverse_head_shoulders(bars) is None


def test_none_when_no_structure() -> None:
    # a steady downtrend has no L-H-L-H-L quintuple -> nothing to measure -> honest-None
    bars: list[_Bar] = []
    _seg(bars, 240, 100, 100)
    assert detect_inverse_head_shoulders(bars) is None


# 3) analyzable non-pattern: result with is_inverse_hs=False + reason
def test_asymmetric_shoulders_rejected() -> None:
    # RS (130) sits ~18% above LS (110) -> shoulders_asymmetric. Keep head deepest, neckline flat.
    r = detect_inverse_head_shoulders(
        _build(ls=110.0, r1=140.0, head=100.0, r2=141.0, rs=130.0, last=150.0)
    )
    assert r is not None
    assert not r.is_inverse_hs
    assert "shoulders_asymmetric" in r.reasons


def test_head_too_shallow_rejected() -> None:
    # HEAD (108) is only ~1.8% below the shoulders (110) -> head_too_shallow (< default 3%).
    r = detect_inverse_head_shoulders(
        _build(ls=110.0, r1=124.0, head=108.0, r2=125.0, rs=111.0, last=132.0),
        InverseHsParams(min_head_depth_pct=0.03),
    )
    assert r is not None
    assert not r.is_inverse_hs
    assert "head_too_shallow" in r.reasons


def test_no_neckline_break_is_forming() -> None:
    # RS confirms (a real rally off the right shoulder) but the recovery STALLS below the neckline
    # (last 118 < neckline ~126) -> structure ok but NOT a confirmed breakout. (A weaker recovery
    # off RS would not reverse enough for the causal zigzag to confirm RS at all -> honest-None;
    # this asserts the analyzable "forming/near" branch where all five swings are confirmed.)
    r = detect_inverse_head_shoulders(_build(last=118.0))
    assert r is not None
    assert not r.is_inverse_hs
    assert "neckline_not_broken" in r.reasons
    assert r.state in ("forming", "near_neckline")


def test_invalidation_below_right_shoulder_rejected() -> None:
    # a real iH&S forms and recovers, but the LATEST completed bar dips its low below the right
    # shoulder -> the structure broke down -> invalidated (rejected, not confirmed).
    bars = _build()
    r0 = detect_inverse_head_shoulders(bars)
    assert r0 is not None
    rs_low = r0.right_shoulder
    last = bars[-1]
    bars[-1] = _Bar(last.date, last.open, last.high, rs_low * 0.95, last.close, last.volume)
    r = detect_inverse_head_shoulders(bars)
    assert r is not None
    assert not r.is_inverse_hs
    assert r.invalidated
    assert "invalidated_below_right_shoulder" in r.reasons


# 4) params override flips the verdict (config-driven, no magic numbers)
def test_params_override_strict_shoulder_symmetry() -> None:
    # demand the two shoulders match within 0.2% -> the ~0.9% pair (ls=110, rs=111) fails on symmetry.
    strict = InverseHsParams(shoulder_symmetry_tol=0.002)
    r = detect_inverse_head_shoulders(_build(ls=110.0, rs=111.0), strict)
    assert r is not None
    assert not r.is_inverse_hs
    assert "shoulders_asymmetric" in r.reasons


def test_params_override_requires_deeper_prior_drop() -> None:
    # demand a 60% prior decline into LS -> the ~27% drop here fails.
    strict = InverseHsParams(min_prior_drop_pct=0.60)
    r = detect_inverse_head_shoulders(_build(), strict)
    assert r is not None
    assert not r.is_inverse_hs
    assert "no_prior_downtrend" in r.reasons


# 5) fail-closed param validation
def test_nonfinite_param_rejected() -> None:
    with pytest.raises(ValueError):
        InverseHsParams(shoulder_symmetry_tol=float("nan"))


def test_empty_base_window_rejected() -> None:
    with pytest.raises(ValueError):
        InverseHsParams(base_window=0)


def test_negative_neckline_slope_tol_rejected() -> None:
    with pytest.raises(ValueError):
        InverseHsParams(max_neckline_slope_pct=-0.01)


# Codex MAJOR (2026-06-14): a negative confirm_pct would fabricate a breakout
# (close > neckline*(1-0.99) is trivially true) -> a sub-neckline close falsely "confirmed".
def test_negative_confirm_pct_rejected() -> None:
    with pytest.raises(ValueError):
        InverseHsParams(confirm_pct=-0.5)


def test_negative_proximity_pct_rejected() -> None:
    with pytest.raises(ValueError):
        InverseHsParams(neckline_proximity_pct=-0.01)


# Codex MAJOR (2026-06-14): nan/inf/float window slips a bare `< 1` check (nan<1 is False) and
# crashes slicing/min() downstream -> validate windows as ints >= 1 at construction (fail-closed).
def test_nan_window_rejected() -> None:
    with pytest.raises(ValueError):
        InverseHsParams(base_window=float("nan"))


def test_inf_window_rejected() -> None:
    with pytest.raises(ValueError):
        InverseHsParams(min_bars=float("inf"))


def test_float_window_rejected() -> None:
    with pytest.raises(ValueError):
        InverseHsParams(base_window=10.5)
