"""Tests for the pure Price-Channel detector (specialists/price_channel.py).

Synthetic daily-bar fixtures only — no I/O. Verifies the structural verdict (two PARALLEL lines
containing price), the channel TYPE classification (up / down / flat), the breakout/edge state,
honest-None vs analyzable-non-pattern, and the parallelism gate (a converging triangle is NOT a
channel).

A channel is built by oscillating price between a LOWER line and an UPPER line that share the SAME
slope (parallel). Warm-up bars sit INSIDE the channel band at the channel start so the causal zigzag
does not confirm a spurious swing at the trailing-window boundary.
"""
from __future__ import annotations

from dataclasses import dataclass

from stockbot.strategies.signals.specialists.price_channel import (
    PriceChannelParams,
    detect_price_channel,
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


def _channel(*, low0, high0, slope, leg_bars=10, warmup_n=50, start="bot", final_to=None):
    """Build a clean PARALLEL channel. The lower line is ``low0 + slope*k`` and the upper line is
    ``high0 + slope*k`` (k = bar index from the channel start), so BOTH lines share the same slope
    (parallel). Price zig-zags between the two lines, each swing turning EXACTLY on its line at a known
    index, so the causal zigzag confirms swings that lie on the two parallel lines and the OLS fits
    recover them.

    The warm-up rides the line price DEPARTS FROM (the lower line when the first leg is up, the upper
    line when the first leg is down) BACKWARD into the past, so (a) it always sits on a band edge — no
    warm-up bar pokes outside the extrapolated band — and (b) the warm-up→channel junction is monotone
    (no reversal), so the zigzag confirms no spurious swing at the trailing-window boundary.
    """
    b: list[_Bar] = []

    def lower(k):
        return low0 + slope * k

    def upper(k):
        return high0 + slope * k

    if start == "bot":
        _seg(b, lower(-warmup_n), lower(0), warmup_n)   # warm-up on the band floor; departs UP
        sides = ["bot", "top", "bot", "top", "bot", "top"]
    else:
        _seg(b, upper(-warmup_n), upper(0), warmup_n)   # warm-up on the band ceiling; departs DOWN
        sides = ["top", "bot", "top", "bot", "top", "bot"]

    prev = b[-1].close
    for i, side in enumerate(sides):
        k = i * leg_bars
        tgt = lower(k) if side == "bot" else upper(k)
        n = leg_bars if i > 0 else 1   # first point is already the warm-up end
        _seg(b, prev, tgt, max(n, 1))
        prev = tgt
    if final_to is not None:
        _seg(b, prev, float(final_to), 6)
    return b


def _rising_channel(final_to=None):
    """A clean RISING channel: lower line 100→ (slope +0.5/bar), upper line 120→ parallel."""
    return _channel(low0=100.0, high0=120.0, slope=0.5, start="bot", final_to=final_to)


def _falling_channel():
    """A clean FALLING channel: both lines slope -0.5/bar, parallel; price oscillates inside."""
    return _channel(low0=185.0, high0=210.0, slope=-0.5, start="top")


def _flat_channel():
    """A clean HORIZONTAL (rectangle) channel: both lines flat; price oscillates between them."""
    return _channel(low0=100.0, high0=120.0, slope=0.0, start="bot")


def _megaphone():
    """A same-direction broadening MEGAPHONE (NOT a channel): both lines slope UP but the upper line
    rises FASTER (0.8 vs 0.5/bar), so the band SPREADS APART over the span (~4.4x). The per-bar slope
    delta is tiny (passes slope_delta_tol) yet the cumulative width drift is huge — only the
    width-drift gate rejects it (Codex MED, 2026-06-14)."""
    b: list[_Bar] = []

    def lower(k):
        return 100.0 + 0.5 * k

    def upper(k):
        return 120.0 + 0.8 * k

    _seg(b, lower(-50), lower(0), 50)   # warm-up on the band floor; departs UP
    sides = ["bot", "top", "bot", "top", "bot", "top"]
    prev = b[-1].close
    for i, side in enumerate(sides):
        k = i * 10
        tgt = lower(k) if side == "bot" else upper(k)
        n = 10 if i > 0 else 1
        _seg(b, prev, tgt, max(n, 1))
        prev = tgt
    return b


def _converging_triangle():
    """A converging triangle (NOT a channel): upper line falls, lower line RISES → the two slopes
    differ in sign → not parallel. The warm-up plateau sits at the first swing-high level (200) so it
    does not create a spurious swing low that would pollute the lower-line fit."""
    b: list[_Bar] = []
    _seg(b, 198, 200, 50)            # plateau at the first swing-high level (no spurious low)
    _seg(b, 200, 120, 8)             # L1 120
    _seg(b, 120, 188, 8)             # H2 188 (lower high)
    _seg(b, 188, 132, 8)             # L2 132 (higher low)
    _seg(b, 132, 176, 8)             # H3 176 (lower high)
    _seg(b, 176, 150, 8)             # L3 150 (higher low) → lines converge
    _seg(b, 150, 163, 6)             # settle inside the narrowing apex
    return b


# -- happy path: clean parallel channels ------------------------------------

def test_detects_clean_rising_channel() -> None:
    r = detect_price_channel(_rising_channel())
    assert r is not None
    assert r.is_price_channel, f"reasons={r.reasons}"
    assert r.reasons == []
    assert r.channel_type == "up"
    assert r.direction == "up"
    # parallel: the two raw slopes are similar (within tolerance)
    assert r.slope_delta_norm <= PriceChannelParams().slope_delta_tol
    # both lines slope up
    assert r.upper_slope > 0.0 and r.lower_slope > 0.0
    # key levels: resistance above support, both positive
    assert r.upper_line_now > r.lower_line_now > 0.0
    # price is contained inside the band most of the time
    assert r.inside_ratio >= PriceChannelParams().min_inside_ratio
    assert r.swing_high_count >= 2 and r.swing_low_count >= 2


def test_detects_clean_falling_channel() -> None:
    r = detect_price_channel(_falling_channel())
    assert r is not None
    assert r.is_price_channel, f"reasons={r.reasons}"
    assert r.channel_type == "down"
    assert r.direction == "down"
    assert r.upper_slope < 0.0 and r.lower_slope < 0.0
    assert r.upper_line_now > r.lower_line_now > 0.0


def test_detects_flat_channel() -> None:
    r = detect_price_channel(_flat_channel())
    assert r is not None
    assert r.is_price_channel, f"reasons={r.reasons}"
    assert r.channel_type == "flat"
    assert r.direction == "flat"


def test_breakout_above_upper_line() -> None:
    # the final leg pushes the close decisively above the rising upper line → breakout up.
    r = detect_price_channel(_rising_channel(final_to=200.0))
    assert r is not None
    assert r.broken_out is True
    assert r.breakout_direction == "up"
    assert r.state == "broken_out"
    assert r.upper_gap_pct > PriceChannelParams().breakout_confirm_pct


# -- honest-None: invalid / insufficient -------------------------------------

def test_none_on_insufficient_bars() -> None:
    bars = _seg([], 100, 120, 40)   # < min_bars(60)
    assert detect_price_channel(bars) is None


def test_none_on_too_few_swings() -> None:
    # a steady single-direction drift produces too few confirmed swings to fit either trendline.
    bars = _seg([], 200, 120, 80)   # enough bars, but one long down-leg → < 2 swings per line
    assert detect_price_channel(bars) is None


def test_corrupt_bar_returns_none() -> None:
    bars = _rising_channel()
    bars[60] = _Bar(bars[60].date, bars[60].open, bars[60].low - 1.0,  # high < low → invalid
                    bars[60].low, bars[60].close, bars[60].volume)
    assert detect_price_channel(bars) is None


# -- analyzable non-pattern: result(is_price_channel=False) NOT None ---------

def test_converging_triangle_not_parallel() -> None:
    r = detect_price_channel(_converging_triangle())
    assert r is not None             # analyzable → result, not None
    assert r.is_price_channel is False
    # the lines converge (one up, one down) → not parallel and inconsistent direction.
    assert "not_parallel" in r.reasons or "inconsistent_slope_direction" in r.reasons


def test_megaphone_rejected_by_width_drift() -> None:
    # a same-direction broadening megaphone has a TINY per-bar slope delta (passes slope_delta_tol)
    # but the band widens ~4.4x across the span → only the cumulative width-drift gate catches it.
    r = detect_price_channel(_megaphone())
    assert r is not None
    assert r.is_price_channel is False
    assert "width_drift" in r.reasons
    # the slope-delta gate alone would NOT have flagged it (this is the gap the drift gate closes).
    assert r.slope_delta_norm <= PriceChannelParams().slope_delta_tol
    assert r.width_drift_ratio > PriceChannelParams().max_width_drift_ratio


# -- params override (config-driven, no magic numbers) -----------------------

def test_params_override_flips_verdict() -> None:
    # demand a much tighter parallelism than this real channel provides → flips True to False.
    strict = PriceChannelParams(slope_delta_tol=0.0)
    r = detect_price_channel(_rising_channel(), strict)
    assert r is not None
    assert r.is_price_channel is False
    assert "not_parallel" in r.reasons


def test_params_reject_bad_construction() -> None:
    # NaN/negative gates must fail-closed at construction (never silently bypass a gate).
    import math

    for kwargs in (
        {"min_inside_ratio": 1.5},          # out of [0, 1]
        {"breakout_confirm_pct": -0.01},    # negative → inverts the breakout test
        {"base_window": float("nan")},      # non-int window
        {"slope_delta_tol": math.inf},      # non-finite
        {"max_width_drift_ratio": -0.1},    # negative → width-drift gate bypassed
        {"max_width_drift_ratio": math.nan},  # NaN → `drift > nan` always False = gate bypassed
        {"max_width_drift_ratio": math.inf},  # inf → gate can never fire
    ):
        try:
            PriceChannelParams(**kwargs)
        except ValueError:
            continue
        raise AssertionError(f"expected ValueError for {kwargs}")
