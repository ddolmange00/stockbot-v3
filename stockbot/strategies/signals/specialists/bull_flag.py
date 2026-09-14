"""Pure Bull-Flag (continuation) detector over daily bars.

HIGH-RECALL setup detector for the scanner funnel: surfaces a stock that has run up a strong
"flagpole" and is now consolidating in a short, tight, slightly-downward/sideways "flag" channel,
sitting below a breakout pivot (the flag's upper line). It does NOT confirm/chase the breakout —
that is the trader activation layer's job (책임경계 A). Pure function, duck-typed over a daily-bar
sequence (``.date/.open/.high/.low/.close/.volume``), no I/O.

STRUCTURE (the classic bull flag):
  strong flagpole (a sharp prior advance) → short counter-trend consolidation that drifts DOWN or
  sideways inside a narrow PARALLEL channel (flag) → breakout above the flag's upper line continues
  the prior up-move. The flag retrace is only a FRACTION of the pole (a shallow, orderly pause).

ANTI-OVERFIT / ANTI-LOOK-AHEAD (VCP / cup-handle 동형 규율):
  - ALL thresholds are :class:`BullFlagParams` (no magic numbers baked in; final weight/cutoffs are
    calibrated downstream against the forward-verdict tracker, 원칙 G).
  - completed daily bars only (caller drops today's partial bar). The pole and flag are read from
    FIXED trailing windows — never search windows for the prettiest flag. The windows are PAST data;
    the channel line fits use only bars inside them. The only "now" input is the latest close (vs the
    upper line VALUE at that same bar), used for breakout / proximity — never a future bar.
  - returns ``None`` ONLY for invalid/insufficient data (corrupt bar, too few bars, degenerate
    geometry) — never a fabricated pattern. An analyzable non-pattern returns
    ``BullFlagResult(is_bull_flag=False, ...)`` with the measured facts so rejects also calibrate.

key levels (DETECTED only): resistance = ``flag_upper`` (the upper channel line value at the last
bar = the breakout reference); support = ``flag_lower`` (the lower channel line value at the last
bar, where the orderly pullback has been holding). Direction = BULLISH (continuation of the pole).

KR safety facts: ``limit_like_pole_bar_count`` records near-±30%-limit single-direction bars inside
the flagpole, so a pole that is really one limit-up gap (not a sustainable run) can be gated
downstream.
"""
from __future__ import annotations

import math
from collections.abc import Sequence
from dataclasses import dataclass, field
from typing import Literal

from stockbot.market_data.indicators.daily_indicators import wilder_atr
from stockbot.strategies.signals.specialists._util import DailyBarLike, bars_finite_valid, sma

BullFlagState = Literal["forming", "near_breakout", "broke_out"]


@dataclass(frozen=True)
class BullFlagParams:
    """Detector thresholds. Defaults are CALIBRATION STARTING POINTS (classic continuation
    convention), NOT tuned cutoffs — the forward-verdict tracker recalibrates."""

    # The full structure window = pole_window + flag_window must fit; min_bars also covers the
    # stage filter MA (the flag should not form below a falling long MA).
    pole_window: int = 15            # flagpole = this many completed bars BEFORE the flag
    flag_window: int = 10            # flag/consolidation = the most recent this-many completed bars
    ma_trend: int = 50               # long-trend stage filter (flag must form ABOVE a rising MA)
    atr_period: int = 14
    min_bars: int = 60               # >= ma_trend + pole + flag headroom so the MA + its slope exist

    # flagpole strength
    min_pole_gain_pct: float = 0.15  # cumulative close return over the pole (pole_start -> pole_end)
    min_pole_atr_move: float = 4.0   # pole price move expressed in trailing ATRs (size-normalized)

    # flag geometry (the consolidation must be a SHALLOW, ORDERLY, parallel channel)
    max_retrace_pct: float = 0.5     # flag pullback depth <= this FRACTION of the pole move
    max_flag_width_pct: float = 0.12 # channel height (upper-lower)/upper at the last bar — tight
    max_flag_slope_pct: float = 0.005  # per-bar upper-line slope ceiling: flag must NOT re-rally
    min_flag_slope_pct: float = -0.03  # per-bar upper-line slope floor: flag drifts down only mildly
    parallel_tol_pct: float = 0.02   # |upper_slope - lower_slope| / flag_upper — channel ~parallel

    # breakout proximity (a FACT + state split, not a hard gate)
    breakout_proximity_pct: float = 0.06  # close within this of flag_upper = near_breakout

    # KR safety facts
    limit_tr_pct: float = 0.28       # a near-±30%-limit single-direction bar (excursion / prior close)


@dataclass(frozen=True)
class BullFlagResult:
    """Measured bull-flag facts + the structural verdict. ``is_bull_flag`` is the STRUCTURE only;
    ``near_breakout`` / ``state`` are separate so a high-recall scanner can surface a flag that is
    still forming and let activation watch the breakout above ``flag_upper``."""

    is_bull_flag: bool
    near_breakout: bool
    state: BullFlagState

    pivot_price: float               # = flag_upper at the last bar = breakout reference (resistance)
    breakout_distance_pct: float     # (pivot - close) / pivot ; <0 means already above the pivot
    flag_upper: float                # upper channel line value at the last bar (resistance)
    flag_lower: float                # lower channel line value at the last bar (support)
    flag_width_pct: float            # (upper - lower) / upper at the last bar
    flag_upper_slope_pct: float      # per-bar fractional slope of the upper line
    flag_lower_slope_pct: float      # per-bar fractional slope of the lower line
    parallel_gap_pct: float          # |upper_slope - lower_slope| / flag_upper

    pole_gain_pct: float             # close return over the flagpole (pole_start -> pole_end)
    pole_atr_move: float             # pole price move in trailing ATRs
    pole_high: float                 # peak of the flagpole (retrace anchor)
    pole_move: float                 # flagpole vertical height (pole_high - pole_low) — measured-move
    flag_low: float                  # lowest low inside the flag
    flag_retrace_pct: float          # (pole_high - flag_low) / pole_move ; flag depth vs pole

    ma_trend: float
    ma_trend_slope_pct: float        # slope of the long MA over ~pole horizon (stage filter)

    limit_like_pole_bar_count: int

    reasons: list[str] = field(default_factory=list)  # why is_bull_flag is False (calibration aid)


def _ols_slope_intercept(ys: Sequence[float]) -> tuple[float, float]:
    """Least-squares fit of ``ys`` against x = 0..n-1. Returns (slope_per_bar, intercept).
    For n < 2 returns (0.0, ys[0] or 0.0) — a flat line through the single point."""
    n = len(ys)
    if n == 0:
        return 0.0, 0.0
    if n == 1:
        return 0.0, ys[0]
    mean_x = (n - 1) / 2.0
    mean_y = sum(ys) / n
    sxx = sum((i - mean_x) ** 2 for i in range(n))
    sxy = sum((i - mean_x) * (ys[i] - mean_y) for i in range(n))
    slope = sxy / sxx if sxx > 0 else 0.0
    intercept = mean_y - slope * mean_x
    return slope, intercept


def detect_bull_flag(
    bars: Sequence[DailyBarLike], params: BullFlagParams | None = None
) -> BullFlagResult | None:
    """Detect a bull-flag continuation setup over COMPLETED daily ``bars`` (chronological, oldest
    first).

    Returns ``None`` for invalid/insufficient data; otherwise a :class:`BullFlagResult` whose
    ``is_bull_flag`` is the structural verdict and whose facts feed downstream ranking/calibration.
    See the module docstring for the anti-overfit / anti-look-ahead contract.
    """
    p = params or BullFlagParams()
    # Degenerate config: both sub-windows must be positive (a 0-width pole/flag slice would either
    # crash on pole[0] or, via Python's bars[-0:]==whole-list footgun, read the wrong window). A
    # frozen-params detector must fail-closed (honest-None), never crash (Codex review).
    if p.pole_window < 1 or p.flag_window < 1 or p.atr_period < 1:
        return None
    span = p.pole_window + p.flag_window
    if len(bars) < p.min_bars or len(bars) < span + 1 or not bars_finite_valid(bars):
        return None

    closes = [b.close for b in bars]
    ma_trend = sma(closes, p.ma_trend)
    if ma_trend is None:
        return None
    # MA slope over ~pole horizon (the flag should not form under a FALLING long trend).
    ma_trend_prev = sma(closes[: -p.pole_window], p.ma_trend)
    ma_trend_slope = (ma_trend - ma_trend_prev) / ma_trend_prev if ma_trend_prev else 0.0

    # --- fixed-window split (PAST data only) ---
    flag = list(bars[-p.flag_window:])
    pole = list(bars[-span: -p.flag_window])
    close = closes[-1]

    # --- flagpole strength ---
    pole_start_close = pole[0].close
    pole_high = max(b.high for b in pole)
    pole_low = min(b.low for b in pole)
    pole_end_close = pole[-1].close
    pole_gain = (pole_end_close - pole_start_close) / pole_start_close if pole_start_close > 0 else 0.0
    pole_move = pole_high - pole_low
    # trailing ATR at the LAST pole bar (causal: uses only bars up to the end of the pole)
    atr_at_pole_end = wilder_atr(bars[: len(bars) - p.flag_window], p.atr_period)
    pole_atr_move = (pole_move / atr_at_pole_end) if (atr_at_pole_end and atr_at_pole_end > 0) else 0.0

    # --- flag channel: OLS lines over highs (upper) and lows (lower) inside the flag ---
    highs = [b.high for b in flag]
    lows = [b.low for b in flag]
    up_slope, up_b = _ols_slope_intercept(highs)
    lo_slope, lo_b = _ols_slope_intercept(lows)
    last_x = len(flag) - 1
    flag_upper = up_slope * last_x + up_b
    flag_lower = lo_slope * last_x + lo_b
    if flag_upper <= 0:
        return None  # degenerate channel geometry
    # An inverted channel (upper line below the lower line) is geometrically incoherent — width goes
    # NEGATIVE, which the "too wide" gate (a positive ceiling) does not catch. Flag it explicitly so
    # such a fit can never read as a clean flag (Codex review: missing inversion guard).
    channel_inverted = flag_upper < flag_lower
    flag_width = (flag_upper - flag_lower) / flag_upper
    upper_slope_pct = up_slope / flag_upper if flag_upper > 0 else 0.0
    lower_slope_pct = lo_slope / flag_upper if flag_upper > 0 else 0.0
    parallel_gap = abs(up_slope - lo_slope) / flag_upper if flag_upper > 0 else math.inf

    flag_low = min(lows)
    flag_retrace = (pole_high - flag_low) / pole_move if pole_move > 0 else math.inf

    pivot_price = flag_upper
    breakout_distance = (pivot_price - close) / pivot_price if pivot_price > 0 else 0.0

    # --- KR safety facts over the flagpole (one bar of context before it so pole[0]'s prior-close
    # is real). limit_like counts a near-±30%-limit SINGLE-DIRECTION move from the prior close. ---
    pole_ctx = bars[-(span + 1): -p.flag_window]
    limit_like = 0
    for i in range(1, len(pole_ctx)):
        prev_close = pole_ctx[i - 1].close
        if prev_close <= 0:
            continue
        excursion = max(pole_ctx[i].high - prev_close, prev_close - pole_ctx[i].low) / prev_close
        if excursion >= p.limit_tr_pct:
            limit_like += 1

    # --- structural verdict ---
    reasons: list[str] = []
    if not (close > ma_trend and ma_trend_slope > 0):
        reasons.append("not_uptrend")              # flag must sit above a RISING long MA
    if pole_gain < p.min_pole_gain_pct:
        reasons.append("weak_pole_gain")
    if pole_atr_move < p.min_pole_atr_move:
        reasons.append("weak_pole_atr_move")
    if flag_retrace > p.max_retrace_pct:
        reasons.append("flag_too_deep")            # consolidation gave back too much of the pole
    if channel_inverted:
        reasons.append("channel_inverted")        # upper line below lower line — incoherent fit
    if flag_width > p.max_flag_width_pct:
        reasons.append("flag_channel_too_wide")
    if upper_slope_pct > p.max_flag_slope_pct:
        reasons.append("flag_not_consolidating")   # re-rallying, not a counter-trend pause
    if upper_slope_pct < p.min_flag_slope_pct:
        reasons.append("flag_dropping_too_fast")   # not an orderly drift — a breakdown
    if parallel_gap > p.parallel_tol_pct:
        reasons.append("channel_not_parallel")
    is_bull_flag = not reasons

    if close > flag_upper:
        state: BullFlagState = "broke_out"
    elif breakout_distance <= p.breakout_proximity_pct:
        state = "near_breakout"
    else:
        state = "forming"
    near_breakout = state == "near_breakout"

    return BullFlagResult(
        is_bull_flag=is_bull_flag,
        near_breakout=near_breakout,
        state=state,
        pivot_price=pivot_price,
        breakout_distance_pct=breakout_distance,
        flag_upper=flag_upper,
        flag_lower=flag_lower,
        flag_width_pct=flag_width,
        flag_upper_slope_pct=upper_slope_pct,
        flag_lower_slope_pct=lower_slope_pct,
        parallel_gap_pct=parallel_gap if math.isfinite(parallel_gap) else -1.0,
        pole_gain_pct=pole_gain,
        pole_atr_move=pole_atr_move,
        pole_high=pole_high,
        pole_move=pole_move,
        flag_low=flag_low,
        flag_retrace_pct=flag_retrace if math.isfinite(flag_retrace) else -1.0,
        ma_trend=ma_trend,
        ma_trend_slope_pct=ma_trend_slope,
        limit_like_pole_bar_count=limit_like,
        reasons=reasons,
    )
