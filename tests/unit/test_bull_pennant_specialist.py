"""Tests for the pure Bull-Pennant detector (specialists/bull_pennant.py).

Synthetic daily-bar fixtures only — no I/O. Verifies the structural verdict, honest-None vs
analyzable-non-pattern, and the geometry gates (strong flagpole; SHORT/TIGHT/CONVERGING triangle:
descending highs + ascending lows that pinch toward an apex; breakout proximity). The MA warm-up
bars sit BEFORE the flagpole so the long-trend stage filter (ma_trend=50, rising) and its slope are
real.

The defining difference vs a bull FLAG is convergence: a pennant's highs make LOWER-highs while its
lows make HIGHER-lows (a small symmetrical triangle), not a ~parallel channel.
"""
from __future__ import annotations

from dataclasses import dataclass

from stockbot.strategies.signals.specialists.bull_pennant import (
    BullPennantParams,
    detect_bull_pennant,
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
    """Append n bars whose close moves linearly c0->c1. ``rng`` sets the intrabar high/low band."""
    for i in range(1, n + 1):
        c = c0 + (c1 - c0) * i / n
        o = bars[-1].close if bars else c
        hi = max(o, c) * (1 + rng)
        lo = min(o, c) * (1 - rng)
        bars.append(_Bar(f"d{len(bars)}", o, hi, lo, c, vol))
    return bars


def _pennant_seg(bars, *, hi0, hi1, lo0, lo1, n):
    """Append n bars forming a CONVERGING triangle: per-bar ``high`` moves hi0->hi1 (descending) and
    ``low`` moves lo0->lo1 (ascending). close is centered in the bar; open follows the prior close.
    The two lines pinch toward an apex (range contraction)."""
    for i in range(1, n + 1):
        hi = hi0 + (hi1 - hi0) * i / n
        lo = lo0 + (lo1 - lo0) * i / n
        c = (hi + lo) / 2.0
        o = bars[-1].close if bars else c
        # keep the bar self-consistent: high bounds open/close, low floors them.
        hi = max(hi, o, c)
        lo = min(lo, o, c)
        bars.append(_Bar(f"d{len(bars)}", o, hi, lo, c, 1000.0))
    return bars


def _build(*, warmup_n=80, warmup0=40.0, warmup1=60.0, pole_to=80.0, pole_n=15,
           hi0=81.0, hi1=79.4, lo0=78.0, lo1=79.0, pennant_n=10):
    """Build: long rising MA warm-up → strong flagpole (60->pole_to over pole_n) → a CONVERGING
    pennant (highs descend hi0->hi1, lows ascend lo0->lo1 over pennant_n).

    Defaults: pole +33% (60->80); pennant highs 81->79.4, lows 78->79 → start width 3.0,
    end width 0.4 (≈87% contraction), tight (<12% of upper), sitting just below the descending top.
    """
    b: list[_Bar] = []
    _seg(b, warmup0, warmup1, warmup_n)             # rising MA warm-up (before the pole)
    _seg(b, warmup1, pole_to, pole_n, rng=0.006)    # flagpole (sharp advance)
    _pennant_seg(b, hi0=hi0, hi1=hi1, lo0=lo0, lo1=lo1, n=pennant_n)  # converging pennant
    return b


# --------------------------------------------------------------------------- #
# ① clean pattern → True
def test_detects_clean_bull_pennant() -> None:
    r = detect_bull_pennant(_build())
    assert r is not None
    assert r.is_bull_pennant, f"reasons={r.reasons}"
    assert r.direction == "bullish"
    assert r.pivot_price > 0
    assert r.pennant_upper >= r.pennant_lower         # coherent triangle
    assert r.pole_gain_pct >= 0.15
    assert r.pennant_retrace_pct <= 0.5               # pennant is only a fraction of the pole
    # the defining convergence: upper DESCENDS, lower ASCENDS, range pinched in
    assert r.pennant_upper_slope_pct < 0.0
    assert r.pennant_lower_slope_pct > 0.0
    assert r.width_contraction_ratio >= 0.30
    # key levels: resistance (upper) above support (lower)
    assert r.pennant_upper > r.pennant_lower > 0.0


# ② insufficient data → None
def test_none_on_insufficient_bars() -> None:
    bars: list[_Bar] = []
    _seg(bars, 40, 80, 40)  # < min_bars(60)
    assert detect_bull_pennant(bars) is None


def test_corrupt_bar_returns_none() -> None:
    bars = _build()
    bad = bars[-5]
    bars[-5] = _Bar(bad.date, bad.open, float("nan"), bad.low, bad.close, bad.volume)
    assert detect_bull_pennant(bars) is None


def test_zero_window_params_return_none() -> None:
    # a degenerate 0-width sub-window must fail-closed (honest-None), never crash.
    bars = _build()
    assert detect_bull_pennant(bars, BullPennantParams(pole_window=0)) is None
    assert detect_bull_pennant(bars, BullPennantParams(pennant_window=0)) is None
    assert detect_bull_pennant(bars, BullPennantParams(atr_period=0)) is None
    # a 1-bar pennant cannot fit a slope → un-analyzable convergence (honest-None)
    assert detect_bull_pennant(bars, BullPennantParams(pennant_window=1)) is None


# ③ non-pattern → False + reason
def test_parallel_flag_not_converging() -> None:
    # a ~parallel descending channel (highs AND lows both fall the same): NOT a pennant. The lower
    # line is descending (not ascending) and the width does not pinch in → reasons surfaced.
    r = detect_bull_pennant(_build(hi0=81.0, hi1=79.0, lo0=79.0, lo1=77.0))
    assert r is not None
    assert not r.is_bull_pennant
    assert "lower_not_ascending" in r.reasons
    assert "not_converging" in r.reasons


def test_weak_pole_rejected() -> None:
    # a flat "pole" (60->62, ~3% gain) is not a flagpole → weak_pole_gain / weak_pole_atr_move
    r = detect_bull_pennant(_build(pole_to=62.0, hi0=62.5, hi1=61.6, lo0=60.5, lo1=61.4))
    assert r is not None
    assert not r.is_bull_pennant
    assert any(reason.startswith("weak_pole") for reason in r.reasons)


def test_deep_pennant_rejected() -> None:
    # a COHERENT converging triangle (highs 81->79 descend, lows 68->78 ascend, lines pinch in) whose
    # early low (68) digs deep into the pole (>50% of the 60->80 move) → pennant_too_deep, in
    # isolation. (The triangle stays geometrically valid: end_width>0, strong convergence.)
    r = detect_bull_pennant(_build(hi0=81.0, hi1=79.0, lo0=68.0, lo1=78.0))
    assert r is not None
    assert not r.is_bull_pennant
    assert "pennant_too_deep" in r.reasons
    assert r.pennant_retrace_pct > 0.5


def test_rerallying_upper_rejected() -> None:
    # the "pennant" top keeps RISING (highs ascend, no lower-highs) → upper_not_descending
    r = detect_bull_pennant(_build(hi0=80.0, hi1=84.0, lo0=78.0, lo1=79.0))
    assert r is not None
    assert not r.is_bull_pennant
    assert "upper_not_descending" in r.reasons


def test_crossed_channel_returns_none() -> None:
    # lines that CROSS by the last bar (upper ends BELOW lower, end_width < 0) are geometrically
    # incoherent → honest-None (never a fabricated pattern). Highs collapse fast / lows rise fast.
    assert detect_bull_pennant(
        _build(hi0=82.0, hi1=78.0, lo0=78.5, lo1=82.5, pennant_n=10)
    ) is None


def test_zero_width_apex_returns_none() -> None:
    # a degenerate apex where the converging lines MEET exactly at the last bar (end_width == 0) has
    # no tradeable upper/lower separation. The strict `upper < lower` inversion test does NOT catch
    # `upper == lower`, and width_contraction would be 1.0 — a fabricated pennant. The end_width<=0
    # guard must reject it as honest-None (Codex 2026-06-14).
    b: list[_Bar] = []
    _seg(b, 40.0, 60.0, 80)
    _seg(b, 60.0, 80.0, 15, rng=0.006)
    n = 10
    for i in range(1, n + 1):
        hi = 82.0 + (79.0 - 82.0) * i / n   # 82 -> 79
        lo = 76.0 + (79.0 - 76.0) * i / n   # 76 -> 79  (meet exactly at 79 on the last bar)
        c = (hi + lo) / 2.0
        o = b[-1].close
        hi = max(hi, o, c)
        lo = min(lo, o, c)
        b.append(_Bar(f"d{len(b)}", o, hi, lo, c, 1000.0))
    assert detect_bull_pennant(b) is None


# ④ params override
def test_params_override() -> None:
    # demand an impossibly strong pole (60% gain) → flips the clean ~33% pole to a reject
    strict = BullPennantParams(min_pole_gain_pct=0.60)
    r = detect_bull_pennant(_build(), strict)
    assert r is not None
    assert not r.is_bull_pennant
    assert "weak_pole_gain" in r.reasons


def test_params_override_convergence() -> None:
    # demand a much harder width contraction than this pennant provides → flips True to False.
    strict = BullPennantParams(min_width_contraction_ratio=0.999)
    r = detect_bull_pennant(_build(), strict)
    assert r is not None
    assert not r.is_bull_pennant
    assert "not_converging" in r.reasons


def test_nan_threshold_param_fails_closed() -> None:
    # a NaN gate threshold makes every `x > nan` / `x < nan` silently evaluate False = a fabricated
    # pattern (fail-OPEN). __post_init__ must mark such params invalid → honest-None (Codex review).
    bars = _build(hi0=80.0, hi1=81.0, lo0=75.0, lo1=80.6)  # rising top: a clear non-pattern
    # sanity: with valid params this is a reject (upper not descending), NOT a clean pennant.
    base = detect_bull_pennant(bars)
    assert base is not None and not base.is_bull_pennant
    # with a NaN threshold it must NOT silently flip to a fabricated True — it must fail-closed.
    assert detect_bull_pennant(bars, BullPennantParams(max_upper_slope_pct=float("nan"))) is None
    assert detect_bull_pennant(bars, BullPennantParams(min_width_contraction_ratio=float("nan"))) is None


def test_float_window_param_fails_closed() -> None:
    # a non-integer window would TypeError on bar slicing — must fail-closed to honest-None, not crash.
    bars = _build()
    assert detect_bull_pennant(bars, BullPennantParams(pole_window=1.5)) is None  # type: ignore[arg-type]
    assert detect_bull_pennant(bars, BullPennantParams(pennant_window=2.5)) is None  # type: ignore[arg-type]
    assert detect_bull_pennant(bars, BullPennantParams(ma_trend=1.5)) is None  # type: ignore[arg-type]
