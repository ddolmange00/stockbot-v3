"""Tests for the pure Bull-Flag detector (specialists/bull_flag.py).

Synthetic daily-bar fixtures only — no I/O. Verifies the structural verdict, honest-None vs
analyzable-non-pattern, and the geometry gates (strong flagpole, shallow/orderly/parallel flag
channel, breakout proximity). The MA warm-up bars sit BEFORE the flagpole so the long-trend stage
filter (ma_trend=50, rising) and its slope are real.
"""
from __future__ import annotations

from dataclasses import dataclass

from stockbot.strategies.signals.specialists.bull_flag import BullFlagParams, detect_bull_flag


@dataclass
class _Bar:
    date: str
    open: float
    high: float
    low: float
    close: float
    volume: float


def _seg(bars, c0, c1, n, vol=1000.0, rng=0.004):
    """Append n bars whose close moves linearly c0->c1. ``rng`` sets the intrabar high/low band."""
    for i in range(1, n + 1):
        c = c0 + (c1 - c0) * i / n
        o = bars[-1].close if bars else c
        hi = max(o, c) * (1 + rng)
        lo = min(o, c) * (1 - rng)
        bars.append(_Bar(f"d{len(bars)}", o, hi, lo, c, vol))
    return bars


def _build(*, warmup_n=80, warmup0=40.0, warmup1=60.0,
           pole_to=80.0, pole_n=15, flag_to=78.0, flag_n=10, flag_rng=0.004):
    """Build: long rising MA warm-up → strong flagpole (60->pole_to over pole_n) → shallow flag that
    drifts mildly DOWN (pole_to -> flag_to over flag_n).

    Defaults: pole +33% (60->80), flag gives back to 78 (~10% of the pole move) inside a tight band.
    """
    b: list[_Bar] = []
    _seg(b, warmup0, warmup1, warmup_n)          # rising MA warm-up (before the pole)
    _seg(b, warmup1, pole_to, pole_n, rng=0.006)  # flagpole (sharp advance)
    _seg(b, pole_to, flag_to, flag_n, rng=flag_rng)  # flag (orderly mild-down consolidation)
    return b


# --------------------------------------------------------------------------- #
def test_detects_clean_bull_flag() -> None:
    r = detect_bull_flag(_build())
    assert r is not None
    assert r.is_bull_flag, f"reasons={r.reasons}"
    assert r.pivot_price > 0
    assert r.flag_upper >= r.flag_lower
    assert r.pole_gain_pct >= 0.15
    assert r.flag_retrace_pct <= 0.5           # flag is only a fraction of the pole
    assert r.flag_upper_slope_pct <= 0.005     # not re-rallying


def test_none_on_insufficient_bars() -> None:
    bars: list[_Bar] = []
    _seg(bars, 40, 80, 40)  # < min_bars(60)
    assert detect_bull_flag(bars) is None


def test_weak_pole_rejected() -> None:
    # a flat "pole" (60->62, ~3% gain) is not a flagpole → weak_pole_gain / weak_pole_atr_move
    r = detect_bull_flag(_build(pole_to=62.0, flag_to=61.0))
    assert r is not None
    assert not r.is_bull_flag
    assert any(reason.startswith("weak_pole") for reason in r.reasons)


def test_deep_flag_rejected() -> None:
    # the flag gives back almost the whole pole (80 -> 62, retrace ~90% of the move) → flag_too_deep
    r = detect_bull_flag(_build(pole_to=80.0, flag_to=62.0))
    assert r is not None
    assert not r.is_bull_flag
    assert "flag_too_deep" in r.reasons


def test_rerallying_flag_rejected() -> None:
    # the "flag" keeps rising (no counter-trend pause) → upper line slopes up → flag_not_consolidating
    r = detect_bull_flag(_build(pole_to=80.0, flag_to=92.0))
    assert r is not None
    assert not r.is_bull_flag
    assert "flag_not_consolidating" in r.reasons


def test_breakout_state_above_pivot() -> None:
    # a flat flag whose last close prints above the fitted upper line → broke_out state
    r = detect_bull_flag(_build(flag_to=80.0))
    assert r is not None
    # flag holds flat at the pole top; the final close >= the (flat) upper line → broke_out
    assert r.state in ("broke_out", "near_breakout")


def test_params_override() -> None:
    # demand an impossibly strong pole (60% gain) → flips the clean ~33% pole to a reject
    strict = BullFlagParams(min_pole_gain_pct=0.60)
    r = detect_bull_flag(_build(), strict)
    assert r is not None
    assert not r.is_bull_flag
    assert "weak_pole_gain" in r.reasons


def test_corrupt_bar_returns_none() -> None:
    bars = _build()
    bad = bars[-5]
    bars[-5] = _Bar(bad.date, bad.open, float("nan"), bad.low, bad.close, bad.volume)
    assert detect_bull_flag(bars) is None


def test_zero_window_params_return_none() -> None:
    # a degenerate 0-width sub-window must fail-closed (honest-None), never crash (Codex review)
    bars = _build()
    assert detect_bull_flag(bars, BullFlagParams(pole_window=0)) is None
    assert detect_bull_flag(bars, BullFlagParams(flag_window=0)) is None
    assert detect_bull_flag(bars, BullFlagParams(atr_period=0)) is None


def test_inverted_channel_rejected() -> None:
    # build flag bars whose first bar is very wide then collapse, so the OLS upper line ends BELOW
    # the lower line (inverted channel). Must never read as a clean flag (Codex review).
    bars = _build(flag_n=10)
    flag = bars[-10:]
    # bar 0 has a far-above high (a one-off spike) so the OLS upper line is dragged DOWN steeply,
    # while the lows stay flat → the fitted upper line ends BELOW the lower line (inverted). Every
    # bar stays self-consistent (low<=open/close<=high).
    bars[-10] = _Bar(flag[0].date, 130.0, 145.0, 129.0, 130.0, 1000.0)
    for k in range(1, 10):
        f = bars[-10 + k]
        bars[-10 + k] = _Bar(f.date, 130.0, 130.0, 129.0, 129.5, 1000.0)
    r = detect_bull_flag(bars)
    assert r is not None
    assert not r.is_bull_flag
    assert "channel_inverted" in r.reasons
