"""Tests for the pure Rectangle / box range-breakout detector (specialists/rectangle_breakout.py).

Synthetic daily-bar fixtures only — no I/O. Verifies the structural+breakout verdict, honest-None
vs analyzable-non-pattern, the box-rail clustering / width / alternation gates, and params override.
The MA warm-up bars sit OUTSIDE the base_window so the swing rails are read inside the structure
window; the warm-up keeps the long trend MA below the breakout close (stage filter is real).
"""
from __future__ import annotations

from dataclasses import dataclass

from stockbot.strategies.signals.specialists.rectangle_breakout import (
    RectangleParams,
    detect_rectangle_breakout,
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
    """Append n bars whose close moves linearly c0->c1."""
    for i in range(1, n + 1):
        c = c0 + (c1 - c0) * i / n
        o = bars[-1].close if bars else c
        hi = max(o, c) * (1 + rng)
        lo = min(o, c) * (1 - rng)
        bars.append(_Bar(f"d{len(bars)}", o, hi, lo, c, vol))
    return bars


def _build(*, box_lo=90.0, box_hi=100.0, breakout_to=105.0, leg=6, warmup_from=50.0):
    """Build: 60-bar MA warm-up (outside base_window) → three full up/down oscillations between
    box_lo and box_hi (≥3 swing highs + ≥3 swing lows clustered on each rail) → a final leg to
    ``breakout_to``. ``breakout_to`` above box_hi*(1+confirm) makes a confirmed breakout; below the
    top leaves it consolidating (no_breakout)."""
    b: list[_Bar] = []
    _seg(b, warmup_from, box_lo, 60)             # warm-up rise into the box (outside base_window)
    _seg(b, box_lo, box_hi, leg)
    _seg(b, box_hi, box_lo, leg)
    _seg(b, box_lo, box_hi, leg)
    _seg(b, box_hi, box_lo, leg)
    _seg(b, box_lo, box_hi, leg)
    _seg(b, box_hi, box_lo, leg)
    _seg(b, box_lo, breakout_to, 4)              # final leg (breakout if > box_hi, else still in box)
    return b


# --------------------------------------------------------------------------- #
def test_detects_clean_rectangle_breakout() -> None:
    r = detect_rectangle_breakout(_build(breakout_to=105.0))
    assert r is not None
    assert r.is_rectangle_breakout, f"reasons={r.reasons}"
    assert r.state == "broke_out"
    assert r.top_touches >= 2 and r.bottom_touches >= 2
    assert r.alternation_ok
    assert r.box_top > r.box_bottom > 0
    assert r.close > r.box_top                  # closed above the resistance rail
    assert 0.04 <= r.box_width_pct <= 0.35      # a tradeable box, not a flat line / wide channel


def test_none_on_insufficient_bars() -> None:
    bars: list[_Bar] = []
    _seg(bars, 40, 100, 40)  # < min_bars(60)
    assert detect_rectangle_breakout(bars) is None


def test_non_pattern_no_breakout_false() -> None:
    # a clean, alternating box that has NOT yet broken out (close stays inside) → analyzable False
    r = detect_rectangle_breakout(_build(breakout_to=94.0))
    assert r is not None
    assert not r.is_rectangle_breakout
    assert "no_breakout" in r.reasons
    assert r.state in ("in_box", "near_top", "below_box")


def test_box_too_wide_rejected() -> None:
    # a 100% range (50→100) is a trend channel, not a tight box — width gate fires
    r = detect_rectangle_breakout(_build(box_lo=50.0, box_hi=100.0, breakout_to=108.0))
    assert r is not None
    assert not r.is_rectangle_breakout
    assert "box_too_wide" in r.reasons


def test_params_override_confirm_pct() -> None:
    # demand a 10% breakout margin → this ~5% break above the top no longer confirms (config-driven)
    strict = RectangleParams(confirm_pct=0.10)
    r = detect_rectangle_breakout(_build(breakout_to=105.0), strict)
    assert r is not None
    assert not r.is_rectangle_breakout
    assert "no_breakout" in r.reasons


def test_params_override_min_touches() -> None:
    # demand 5 touches per rail → the 3-touch box fails the rail-count gate (config-driven)
    strict = RectangleParams(min_touches_per_rail=5)
    r = detect_rectangle_breakout(_build(breakout_to=105.0), strict)
    assert r is not None
    assert not r.is_rectangle_breakout
    assert "too_few_top_touches" in r.reasons or "too_few_bottom_touches" in r.reasons


def test_none_when_no_box_definable() -> None:
    # a pure one-directional ramp has no clustered swing rails → honest None (no fabricated box)
    bars: list[_Bar] = []
    _seg(bars, 50, 160, 100)
    assert detect_rectangle_breakout(bars) is None


def test_key_levels_are_rails() -> None:
    # resistance = clustered swing-high level (box_top), support = clustered swing-low level
    r = detect_rectangle_breakout(_build(box_lo=90.0, box_hi=100.0, breakout_to=105.0))
    assert r is not None
    assert abs(r.box_top - 100.0) / 100.0 < 0.05    # top rail ~ box high
    assert abs(r.box_bottom - 90.0) / 90.0 < 0.05   # bottom rail ~ box low


def test_above_box_not_breakout_state() -> None:
    # close pokes ABOVE the top rail but does NOT clear the confirm threshold → state 'above_box'
    # (not the wrong 'below_box'), and the verdict stays False with 'no_breakout' (Codex MAJOR).
    r = detect_rectangle_breakout(_build(box_lo=90.0, box_hi=100.0, breakout_to=100.6))
    assert r is not None
    assert r.close > r.box_top                       # above the box
    assert r.state == "above_box"
    assert not r.is_rectangle_breakout
    assert "no_breakout" in r.reasons


def test_trend_filter_off_is_pure_geometry() -> None:
    # use_trend_filter=False must NOT degenerate to None even when the MA window is uncomputable
    # (Codex MINOR: the MA was hard-required regardless of the flag). ma_trend=999 > series ⇒ MA None.
    geom = RectangleParams(use_trend_filter=False, ma_trend=999)
    r = detect_rectangle_breakout(_build(breakout_to=105.0), geom)
    assert r is not None
    assert r.is_rectangle_breakout, f"reasons={r.reasons}"
    assert r.ma_trend == -1.0                        # sentinel: MA not computed (filter off)
    assert "close_below_trend" not in r.reasons


def test_rail_dispersion_within_tol() -> None:
    # the returned rail level is the cluster mean and EVERY member sits within level_tol of it —
    # the mean-shift never yields a rail looser than declared (Codex MAJOR: anchor-only membership).
    r = detect_rectangle_breakout(_build(box_lo=90.0, box_hi=100.0, breakout_to=105.0))
    assert r is not None
    tol = RectangleParams().level_tol
    assert r.top_dispersion_pct <= tol
    assert r.bottom_dispersion_pct <= tol
