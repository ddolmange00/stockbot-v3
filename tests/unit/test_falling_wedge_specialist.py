"""Tests for the pure Falling-Wedge detector (specialists/falling_wedge.py).

Synthetic daily-bar fixtures only — no I/O. Verifies the structural verdict (converging descending
wedge), the breakout state, honest-None vs analyzable-non-pattern, and the convergence gates
(upper line falls faster than the lower line; width pinches in).

The warm-up bars form a HIGH PLATEAU near the wedge top so that (a) the MA/trailing window holds
enough bars and (b) no warm-up bar sits below the wedge lows — otherwise the causal zigzag would
confirm a spurious swing low at the trailing-window boundary and pollute the lower-trendline fit.
"""
from __future__ import annotations

from dataclasses import dataclass

from stockbot.strategies.signals.specialists.falling_wedge import (
    FallingWedgeParams,
    detect_falling_wedge,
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


def _build(*, final_to=165.0):
    """A clean CONVERGING falling wedge:

    high plateau ~200 (warm-up) → swing highs 200 → 188 → 178 (fall FAST) interleaved with swing
    lows 160 → 158 → 156 (fall SLOWLY) → drift toward the upper line. The top descends faster than
    the bottom, so the lines pinch together = a falling wedge. ``final_to`` sets where the last leg
    drifts: 170 = near_breakout (below the upper line), 185 = a confirmed breakout above it.
    """
    b: list[_Bar] = []
    _seg(b, 198, 200, 50)        # high plateau near the wedge top (warm-up, no bar below wedge lows)
    _seg(b, 200, 160, 8)         # L1 ~160
    _seg(b, 160, 188, 8)         # H2 ~188 (lower high)
    _seg(b, 188, 158, 8)         # L2 ~158 (lower low, shallow)
    _seg(b, 158, 178, 8)         # H3 ~178 (lower high)
    _seg(b, 178, 156, 8)         # L3 ~156 (lower low, shallow)
    _seg(b, 156, final_to, 8)    # final leg toward / through the descending upper line
    return b


def _parallel_channel():
    """A descending PARALLEL CHANNEL (not a wedge): highs and lows fall at the SAME rate, so the
    lines never converge. Lower highs + lower lows are present, but width does not pinch in."""
    b: list[_Bar] = []
    _seg(b, 198, 200, 50)
    _seg(b, 200, 160, 8)         # L1 160
    _seg(b, 160, 188, 8)         # H2 188 (fell 12)
    _seg(b, 188, 148, 8)         # L2 148 (fell 12 — same as the highs)
    _seg(b, 148, 176, 8)         # H3 176 (fell 12)
    _seg(b, 176, 136, 8)         # L3 136 (fell 12)
    _seg(b, 136, 150, 6)
    return b


# -- happy path: clean converging falling wedge -----------------------------

def test_detects_clean_falling_wedge() -> None:
    r = detect_falling_wedge(_build())
    assert r is not None
    assert r.is_falling_wedge, f"reasons={r.reasons}"
    assert r.reasons == []
    assert r.direction == "bullish"
    # descending structure on BOTH lines
    assert r.lower_highs is True
    assert r.lower_lows is True
    # the TOP falls faster than the bottom (more-negative slope) → converging
    assert r.upper_slope_norm < r.lower_slope_norm < 0.0
    assert r.width_contraction_ratio > 0.0
    # key levels: descending resistance above the descending support
    assert r.upper_line_now > r.lower_line_now > 0.0
    assert r.swing_high_count >= 2 and r.swing_low_count >= 2


def test_near_breakout_state() -> None:
    # the final leg drifts UP to just below the descending upper line → near_breakout, not broken.
    r = detect_falling_wedge(_build(final_to=165.0))
    assert r is not None
    assert r.state == "near_breakout"
    assert r.broken_out is False
    assert r.breakout_gap_pct < 0.0  # still below the upper line


def test_breakout_above_upper_line() -> None:
    # the final leg pushes the close decisively above the descending upper line → bullish breakout.
    r = detect_falling_wedge(_build(final_to=185.0))
    assert r is not None
    assert r.is_falling_wedge, f"reasons={r.reasons}"
    assert r.broken_out is True
    assert r.state == "broken_out"
    assert r.breakout_gap_pct > FallingWedgeParams().breakout_confirm_pct


# -- honest-None: invalid / insufficient -------------------------------------

def test_none_on_insufficient_bars() -> None:
    bars = _seg([], 100, 120, 40)   # < min_bars(60)
    assert detect_falling_wedge(bars) is None


def test_none_on_too_few_swings() -> None:
    # a steady single-direction drift produces too few confirmed swings to fit either trendline.
    bars = _seg([], 200, 120, 80)   # enough bars, but one long down-leg → < 2 swings per line
    assert detect_falling_wedge(bars) is None


def test_corrupt_bar_returns_none() -> None:
    bars = _build()
    bars[60] = _Bar(bars[60].date, bars[60].open, bars[60].low - 1.0,  # high < low → invalid
                    bars[60].low, bars[60].close, bars[60].volume)
    assert detect_falling_wedge(bars) is None


# -- analyzable non-pattern: result(is_falling_wedge=False) NOT None ---------

def test_parallel_channel_not_converging() -> None:
    r = detect_falling_wedge(_parallel_channel())
    assert r is not None             # analyzable → result, not None
    assert r.is_falling_wedge is False
    # lines fall together → the width does not pinch in (the primary scale-free convergence gate).
    assert "not_converging_width" in r.reasons
    assert r.width_contraction_ratio < FallingWedgeParams().min_width_contraction_ratio
    # the descending structure itself is intact (it IS a falling channel)
    assert r.lower_highs is True
    assert r.lower_lows is True


# -- params override (config-driven, no magic numbers) -----------------------

def test_params_override_flips_verdict() -> None:
    # demand a much harder convergence than this wedge provides → flips True to False.
    strict = FallingWedgeParams(min_width_contraction_ratio=0.95)
    r = detect_falling_wedge(_build(), strict)
    assert r is not None
    assert r.is_falling_wedge is False
    assert "not_converging_width" in r.reasons


# -- adversarial regressions (Codex review, 2026-06-14) ----------------------

def test_crossed_lines_return_none() -> None:
    # a long final leg extrapolates the two trendlines until they CROSS by the last bar
    # (upper_line_now < lower_line_now, end_width < 0). Without the end_width>0 guard this would
    # fabricate a wedge (width_contraction > 1 passes the gate). It must be honest-None.
    b: list[_Bar] = []
    _seg(b, 198, 200, 50)
    _seg(b, 200, 160, 8)
    _seg(b, 160, 188, 8)
    _seg(b, 188, 158, 8)
    _seg(b, 158, 178, 8)
    _seg(b, 178, 156, 8)
    _seg(b, 156, 165, 32)   # long drift → lines cross before/at the last bar
    assert detect_falling_wedge(b) is None


def test_large_amplitude_wedge_uses_raw_slopes() -> None:
    # an extreme-amplitude wedge (highs ~200→180 falling fast; lows ~10→5 falling slowly) IS a
    # converging falling wedge: raw upper slope is far more negative than the lower. A per-line
    # NORMALIZED slope would wrongly make the tiny-priced floor "fall faster" and reject it —
    # the verdict must use RAW price-space slopes.
    b: list[_Bar] = []
    _seg(b, 198, 200, 50)
    _seg(b, 200, 10, 8, rng=0.002)
    _seg(b, 10, 190, 8, rng=0.002)
    _seg(b, 190, 8, 8, rng=0.002)
    _seg(b, 8, 180, 8, rng=0.002)
    _seg(b, 180, 6, 8, rng=0.002)
    _seg(b, 6, 160, 8, rng=0.002)
    r = detect_falling_wedge(b, FallingWedgeParams(reversal_atr_mult=0.0))
    assert r is not None
    assert r.is_falling_wedge, f"reasons={r.reasons}"
    assert r.upper_slope < r.lower_slope < 0.0  # raw: top falls strictly faster


def test_rising_floor_rejected_even_without_lower_lows_gate() -> None:
    # a converging triangle whose FLOOR is rising (lower_slope > 0) is NOT a falling wedge. Even
    # with the discrete lower-lows check disabled, the unconditional "lower line must fall" gate
    # must reject it (else only the lower-highs side would be enforced).
    b: list[_Bar] = []
    _seg(b, 198, 200, 50)
    _seg(b, 200, 160, 8)
    _seg(b, 160, 188, 8)
    _seg(b, 188, 162, 8)   # higher low
    _seg(b, 162, 176, 8)
    _seg(b, 176, 164, 8)   # higher low → rising floor
    _seg(b, 164, 170, 8)
    r = detect_falling_wedge(b, FallingWedgeParams(require_lower_lows=False))
    assert r is not None
    assert r.is_falling_wedge is False
    assert "lower_line_not_falling" in r.reasons
    assert r.lower_slope > 0.0
