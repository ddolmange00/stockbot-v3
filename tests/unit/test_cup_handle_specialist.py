"""Tests for the pure Cup-and-Handle detector (specialists/cup_handle.py).

Synthetic daily-bar fixtures only — no I/O. Verifies the structural verdict, honest-None vs
analyzable-non-pattern, and the geometry gates (rim symmetry, cup depth, shallow handle in the
upper half, rounded cup not a V). The MA warm-up bars sit OUTSIDE the base_window(150) so the
left rim lands in the left region of the structure window.
"""
from __future__ import annotations

from dataclasses import dataclass

from stockbot.strategies.signals.specialists.cup_handle import CupHandleParams, detect_cup_handle


@dataclass
class _Bar:
    date: str
    open: float
    high: float
    low: float
    close: float
    volume: float


def _seg(bars, c0, c1, n, vol=1000.0, rng=0.004):
    """Append n bars whose close moves linearly c0->c1."""
    for i in range(1, n + 1):
        c = c0 + (c1 - c0) * i / n
        o = bars[-1].close if bars else c
        hi = max(o, c) * (1 + rng)
        lo = min(o, c) * (1 - rng)
        bars.append(_Bar(f"d{len(bars)}", o, hi, lo, c, vol))
    return bars


def _build(*, cup_down=45, cup_up=45, cup_lo=76.0, left_rim=100.0, right_to=100.0,
           handle_n=10, handle_lo=95.0, drift_n=5):
    """Build: 60-bar MA warm-up (outside base) → left rim → cup → handle → drift toward pivot.

    NOTE: everything after the right rim counts as the handle (handle_region), so drift bars add to
    handle_bars. drift_n=0 makes a genuinely short handle for the min_handle_bars test."""
    b: list[_Bar] = []
    _seg(b, 50, 85, 60)              # MA warm-up (outside base_window)
    _seg(b, 85, left_rim, 25)        # rise into the left rim
    _seg(b, left_rim, cup_lo, cup_down)
    _seg(b, cup_lo, right_to, cup_up)
    _seg(b, right_to, handle_lo, handle_n)   # handle pullback
    if drift_n > 0:
        _seg(b, handle_lo, handle_lo + 3, drift_n)   # drift back toward pivot
    return b


# --------------------------------------------------------------------------- #
def test_detects_clean_cup_handle() -> None:
    r = detect_cup_handle(_build())
    assert r is not None
    assert r.is_cup_handle, f"reasons={r.reasons}"
    assert r.pivot_price > 0
    assert r.handle_low > 0
    assert 0.12 <= r.cup_depth_pct <= 0.50
    assert r.handle_depth_pct < r.cup_depth_pct  # handle shallower than cup


def test_none_on_insufficient_bars() -> None:
    bars: list[_Bar] = []
    _seg(bars, 40, 100, 50)  # < min_bars(151)
    assert detect_cup_handle(bars) is None


def test_short_cup_rejected() -> None:
    # cup_too_short gate (a sharp V, not a rounded cup) — demanded via params (no magic fixture)
    strict = CupHandleParams(min_cup_bars=200)  # impossibly long cup → the clean ~90-bar cup fails
    r = detect_cup_handle(_build(), strict)
    assert r is not None
    assert not r.is_cup_handle
    assert "cup_too_short" in r.reasons


def test_deep_handle_rejected() -> None:
    # handle pulls back 16% (> 15% cap) and deep vs cup
    r = detect_cup_handle(_build(handle_lo=84.0))
    assert r is not None
    assert not r.is_cup_handle
    assert any("handle" in reason for reason in r.reasons)


def test_asymmetric_rims_rejected() -> None:
    # left rim 120, right rim only ~100 (17% lower)
    r = detect_cup_handle(_build(left_rim=120.0, right_to=100.0, cup_lo=80.0, handle_lo=97.0))
    assert r is not None
    assert not r.is_cup_handle
    assert "rims_not_symmetric" in r.reasons


def test_params_override() -> None:
    # demand a deeper cup than this ~24% one → flips the verdict (config-driven, no magic numbers)
    strict = CupHandleParams(min_cup_depth_pct=0.30)
    r = detect_cup_handle(_build(), strict)
    assert r is not None
    assert not r.is_cup_handle
    assert "cup_depth_out_of_range" in r.reasons


def test_one_bar_handle_rejected() -> None:
    # a 1-bar "handle" is noise, not a handle (Codex MAJOR: min_handle_bars must actually apply)
    r = detect_cup_handle(_build(handle_n=1, drift_n=0))
    assert r is not None
    assert not r.is_cup_handle
    assert "handle_too_short" in r.reasons


def test_upper_wick_pivot_deepens_handle() -> None:
    # the last completed bar has a big upper wick that lifts the pivot far above the right rim;
    # handle_depth must be measured against the pivot, so this fails (not a shallow handle).
    bars = _build(handle_lo=95.0)
    last = bars[-1]
    bars[-1] = _Bar(last.date, last.open, last.high * 1.30, last.low, last.close, last.volume)
    r = detect_cup_handle(bars)
    assert r is not None
    # pivot jumps to ~130 while handle_low ~95 → ~27% handle depth → rejected
    assert not r.is_cup_handle
    assert any("handle" in reason for reason in r.reasons)
