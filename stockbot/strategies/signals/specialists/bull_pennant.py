"""Pure Bull-Pennant (continuation) detector over daily bars.

HIGH-RECALL setup detector for the scanner funnel: surfaces a stock that has run up a strong
"flagpole" and is now consolidating in a short, tight, CONVERGING small symmetrical triangle (the
"pennant"). It does NOT confirm/chase the breakout — that is the trader activation layer's job
(책임경계 A). Pure function, duck-typed over a daily-bar sequence
(``.date/.open/.high/.low/.close/.volume``), no I/O.

STRUCTURE (the classic bull pennant — and how it DIFFERS from a bull flag):
  strong flagpole (a sharp prior advance) → short consolidation whose HIGHS make LOWER-highs while
  its LOWS make HIGHER-lows, so the upper and lower lines CONVERGE toward an apex (a small
  symmetrical triangle). The vertical range PINCHES IN (range contraction). breakout above the
  upper (descending) line continues the prior up-move.

  ⚠️ A bull FLAG consolidates inside a ~PARALLEL channel (upper ≈ lower slope, drifting down). A
  bull PENNANT consolidates inside a CONVERGING triangle (upper slope < 0 < lower slope). That
  convergence (vs parallelism) is the defining difference and the load-bearing gate here.

ANTI-OVERFIT / ANTI-LOOK-AHEAD (bull-flag / VCP / cup-handle 동형 규율):
  - ALL thresholds are :class:`BullPennantParams` (no magic numbers baked in; final weight/cutoffs
    are calibrated downstream against the forward-verdict tracker, 원칙 G).
  - completed daily bars only (caller drops today's partial bar). The pole and pennant are read from
    FIXED trailing windows — never search windows for the prettiest pennant. The windows are PAST
    data; the converging-line fits use only bars inside them. The OLS lines are EXTRAPOLATED in
    index-space to the last bar to read the "now" line value — extrapolating a past-fit line forward
    in index is NOT look-ahead (no future bar is consulted). The only "now" input is the latest
    close (vs the upper line VALUE at that same bar), used for breakout / proximity — never a future
    bar.
  - returns ``None`` ONLY for invalid/insufficient data (corrupt bar, too few bars, degenerate
    geometry) — never a fabricated pattern. An analyzable non-pattern returns
    ``BullPennantResult(is_bull_pennant=False, ...)`` with the measured facts so rejects also
    calibrate.

key levels (DETECTED only): resistance = ``pennant_upper`` (the descending upper line value at the
last bar = the breakout reference); support = ``pennant_lower`` (the ascending lower line value at
the last bar, where the converging pullbacks have been holding). Direction = BULLISH (continuation
of the pole).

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

BullPennantState = Literal["forming", "near_breakout", "broke_out"]


@dataclass(frozen=True)
class BullPennantParams:
    """Detector thresholds. Defaults are CALIBRATION STARTING POINTS (classic continuation
    convention), NOT tuned cutoffs — the forward-verdict tracker recalibrates."""

    # The full structure window = pole_window + pennant_window must fit; min_bars also covers the
    # stage filter MA (the pennant should not form below a falling long MA).
    pole_window: int = 15            # flagpole = this many completed bars BEFORE the pennant
    pennant_window: int = 10         # pennant/consolidation = the most recent this-many bars
    ma_trend: int = 50               # long-trend stage filter (pennant must form ABOVE a rising MA)
    atr_period: int = 14
    min_bars: int = 60               # >= ma_trend + pole + pennant headroom so the MA + slope exist

    # flagpole strength
    min_pole_gain_pct: float = 0.15  # cumulative close return over the pole (pole_start -> pole_end)
    min_pole_atr_move: float = 4.0   # pole price move expressed in trailing ATRs (size-normalized)

    # pennant geometry (the consolidation must be a SHORT, TIGHT, CONVERGING triangle)
    max_retrace_pct: float = 0.5     # pennant pullback depth <= this FRACTION of the pole move
    max_pennant_width_pct: float = 0.12  # channel height (upper-lower)/upper at the last bar — tight
    # convergence: the descending upper line and the ascending lower line must pinch together.
    max_upper_slope_pct: float = -0.001  # per-bar upper-line slope: must be DESCENDING (< 0)
    min_lower_slope_pct: float = 0.001   # per-bar lower-line slope: must be ASCENDING (> 0)
    min_width_contraction_ratio: float = 0.30  # (start_w - end_w)/start_w >= this (range pinches in)

    # breakout proximity (a FACT + state split, not a hard gate)
    breakout_proximity_pct: float = 0.06  # close within this of pennant_upper = near_breakout

    # KR safety facts
    limit_tr_pct: float = 0.28       # a near-±30%-limit single-direction bar (excursion / prior close)

    def __post_init__(self) -> None:
        """Fail-closed param validation (frozen-params detectors must never crash or fail-OPEN on a
        bad config, Codex 2026-06-14): the detector front-door (``detect_bull_pennant``) returns
        honest-None when ``invalid`` is set. Window/period fields must be positive INTEGERS (a float
        window would TypeError on slicing); all float THRESHOLDS must be finite (a NaN threshold makes
        every ``x > nan`` / ``x < nan`` gate silently evaluate False = a fabricated pattern)."""
        invalid = False
        for name in ("pole_window", "pennant_window", "ma_trend", "atr_period", "min_bars"):
            v = getattr(self, name)
            if not isinstance(v, int) or isinstance(v, bool) or v < 1:
                invalid = True
        for name in (
            "min_pole_gain_pct", "min_pole_atr_move", "max_retrace_pct", "max_pennant_width_pct",
            "max_upper_slope_pct", "min_lower_slope_pct", "min_width_contraction_ratio",
            "breakout_proximity_pct", "limit_tr_pct",
        ):
            v = getattr(self, name)
            if not isinstance(v, (int, float)) or isinstance(v, bool) or not math.isfinite(v):
                invalid = True
        object.__setattr__(self, "_invalid", invalid)


@dataclass(frozen=True)
class BullPennantResult:
    """Measured bull-pennant facts + the structural verdict. ``is_bull_pennant`` is the STRUCTURE
    only; ``near_breakout`` / ``state`` are separate so a high-recall scanner can surface a pennant
    that is still forming and let activation watch the breakout above ``pennant_upper``."""

    is_bull_pennant: bool
    near_breakout: bool
    state: BullPennantState

    pivot_price: float               # = pennant_upper at the last bar = breakout reference (resistance)
    breakout_distance_pct: float     # (pivot - close) / pivot ; <0 means already above the pivot
    pennant_upper: float             # descending upper line value at the last bar (resistance)
    pennant_lower: float             # ascending lower line value at the last bar (support)
    pennant_width_pct: float         # (upper - lower) / upper at the last bar (end width, normalized)
    pennant_upper_slope_pct: float   # per-bar fractional slope of the upper line (should be < 0)
    pennant_lower_slope_pct: float   # per-bar fractional slope of the lower line (should be > 0)
    start_width: float               # vertical gap (upper-lower) at the pennant START
    end_width: float                 # vertical gap at the pennant END (last bar)
    width_contraction_ratio: float   # (start_width - end_width) / start_width ; >0 = converging

    pole_gain_pct: float             # close return over the flagpole (pole_start -> pole_end)
    pole_atr_move: float             # pole price move in trailing ATRs
    pole_high: float                 # peak of the flagpole (retrace anchor)
    pole_move: float                 # flagpole vertical height (pole_high - pole_low) — measured-move
    pennant_low: float               # lowest low inside the pennant
    pennant_retrace_pct: float       # (pole_high - pennant_low) / pole_move ; depth vs pole

    ma_trend: float
    ma_trend_slope_pct: float        # slope of the long MA over ~pole horizon (stage filter)

    limit_like_pole_bar_count: int

    direction: Literal["bullish"] = "bullish"
    reasons: list[str] = field(default_factory=list)  # why is_bull_pennant is False (calibration aid)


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


def detect_bull_pennant(
    bars: Sequence[DailyBarLike], params: BullPennantParams | None = None
) -> BullPennantResult | None:
    """Detect a bull-pennant continuation setup over COMPLETED daily ``bars`` (chronological, oldest
    first).

    Returns ``None`` for invalid/insufficient data; otherwise a :class:`BullPennantResult` whose
    ``is_bull_pennant`` is the structural verdict and whose facts feed downstream ranking/calibration.
    See the module docstring for the anti-overfit / anti-look-ahead contract.
    """
    p = params or BullPennantParams()
    # Degenerate config: invalid windows/periods (0/neg/float) or non-finite thresholds. A frozen-
    # params detector must fail-closed (honest-None), never crash on slicing, never fail-OPEN on a
    # NaN gate (Codex 2026-06-14). __post_init__ records this; the front-door honors it here.
    if getattr(p, "_invalid", False):
        return None
    # A 1-bar pennant can fit no slope (OLS needs >= 2 points) → un-analyzable convergence.
    if p.pennant_window < 2:
        return None
    span = p.pole_window + p.pennant_window
    if len(bars) < p.min_bars or len(bars) < span + 1 or not bars_finite_valid(bars):
        return None

    closes = [b.close for b in bars]
    ma_trend = sma(closes, p.ma_trend)
    if ma_trend is None:
        return None
    # MA slope over ~pole horizon (the pennant should not form under a FALLING long trend).
    ma_trend_prev = sma(closes[: -p.pole_window], p.ma_trend)
    ma_trend_slope = (ma_trend - ma_trend_prev) / ma_trend_prev if ma_trend_prev else 0.0

    # --- fixed-window split (PAST data only) ---
    pennant = list(bars[-p.pennant_window:])
    pole = list(bars[-span: -p.pennant_window])
    close = closes[-1]

    # --- flagpole strength ---
    pole_start_close = pole[0].close
    pole_high = max(b.high for b in pole)
    pole_low = min(b.low for b in pole)
    pole_end_close = pole[-1].close
    pole_gain = (pole_end_close - pole_start_close) / pole_start_close if pole_start_close > 0 else 0.0
    pole_move = pole_high - pole_low
    # trailing ATR at the LAST pole bar (causal: uses only bars up to the end of the pole)
    atr_at_pole_end = wilder_atr(bars[: len(bars) - p.pennant_window], p.atr_period)
    pole_atr_move = (pole_move / atr_at_pole_end) if (atr_at_pole_end and atr_at_pole_end > 0) else 0.0

    # --- pennant triangle: OLS lines over highs (upper) and lows (lower) inside the pennant ---
    highs = [b.high for b in pennant]
    lows = [b.low for b in pennant]
    up_slope, up_b = _ols_slope_intercept(highs)
    lo_slope, lo_b = _ols_slope_intercept(lows)
    last_x = len(pennant) - 1
    pennant_upper = up_slope * last_x + up_b       # descending upper line value "now"
    pennant_lower = lo_slope * last_x + lo_b        # ascending  lower line value "now"
    start_upper = up_b                              # x = 0 (pennant start)
    start_lower = lo_b
    end_width = pennant_upper - pennant_lower
    start_width = start_upper - start_lower
    # Degenerate geometry → un-analyzable (honest-None, never a fabricated pattern), mirroring the
    # falling-wedge end_width<=0 guard (Codex 2026-06-14):
    #   - any line value non-positive (extrapolated below zero),
    #   - non-finite start/end width, OR
    #   - end_width <= 0: the lines have MET or CROSSED by the last bar (apex / inversion). A clean
    #     zero-width apex (upper == lower) is not caught by the strict `upper < lower` inversion test,
    #     yet it is a degenerate line with no tradeable upper/lower separation, and it would make
    #     pennant_width 0 (passes the too-wide ceiling) and width_contraction 1.0 (passes the
    #     convergence gate) = a fabricated pennant. Reject it outright.
    if (
        pennant_upper <= 0
        or pennant_lower <= 0
        or not (math.isfinite(start_width) and math.isfinite(end_width))
        or end_width <= 0
    ):
        return None

    # An inverted/crossed channel (upper <= lower at the last bar) is already rejected by the
    # end_width<=0 guard above (honest-None), so past this point upper > lower > 0 and width is a
    # finite positive fraction — no separate inversion reason is needed.
    pennant_width = end_width / pennant_upper        # pennant_upper > 0 guaranteed above
    upper_slope_pct = up_slope / pennant_upper
    lower_slope_pct = lo_slope / pennant_upper

    # Width contraction (the lines pinch toward an apex). Only meaningful when the pennant STARTED
    # with a positive width; if it started already-crossed (start_width <= 0) the ratio is incoherent
    # so we mark it un-converging (contraction 0.0) rather than fabricate a value.
    if start_width > 0:
        width_contraction = (start_width - end_width) / start_width
    else:
        width_contraction = 0.0

    pennant_low = min(lows)
    pennant_retrace = (pole_high - pennant_low) / pole_move if pole_move > 0 else math.inf

    pivot_price = pennant_upper
    breakout_distance = (pivot_price - close) / pivot_price if pivot_price > 0 else 0.0

    # --- KR safety facts over the flagpole (one bar of context before it so pole[0]'s prior-close
    # is real). limit_like counts a near-±30%-limit SINGLE-DIRECTION move from the prior close. ---
    pole_ctx = bars[-(span + 1): -p.pennant_window]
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
        reasons.append("not_uptrend")              # pennant must sit above a RISING long MA
    if pole_gain < p.min_pole_gain_pct:
        reasons.append("weak_pole_gain")
    if pole_atr_move < p.min_pole_atr_move:
        reasons.append("weak_pole_atr_move")
    if pennant_retrace > p.max_retrace_pct:
        reasons.append("pennant_too_deep")         # consolidation gave back too much of the pole
    if pennant_width > p.max_pennant_width_pct:
        reasons.append("pennant_too_wide")
    # convergence (the bull-pennant defining gate): upper line DESCENDS, lower line ASCENDS.
    if upper_slope_pct > p.max_upper_slope_pct:
        reasons.append("upper_not_descending")     # top not making lower-highs → not a pennant
    if lower_slope_pct < p.min_lower_slope_pct:
        reasons.append("lower_not_ascending")      # bottom not making higher-lows → not a pennant
    if width_contraction < p.min_width_contraction_ratio:
        reasons.append("not_converging")           # range did not pinch in (flag-like / widening)
    is_bull_pennant = not reasons

    if close > pennant_upper:
        state: BullPennantState = "broke_out"
    elif breakout_distance <= p.breakout_proximity_pct:
        state = "near_breakout"
    else:
        state = "forming"
    near_breakout = state == "near_breakout"

    return BullPennantResult(
        is_bull_pennant=is_bull_pennant,
        near_breakout=near_breakout,
        state=state,
        pivot_price=pivot_price,
        breakout_distance_pct=breakout_distance,
        pennant_upper=pennant_upper,
        pennant_lower=pennant_lower,
        pennant_width_pct=pennant_width,           # finite positive (guarded above)
        pennant_upper_slope_pct=upper_slope_pct,
        pennant_lower_slope_pct=lower_slope_pct,
        start_width=start_width,
        end_width=end_width,
        width_contraction_ratio=width_contraction,
        pole_gain_pct=pole_gain,
        pole_atr_move=pole_atr_move,
        pole_high=pole_high,
        pole_move=pole_move,
        pennant_low=pennant_low,
        pennant_retrace_pct=pennant_retrace if math.isfinite(pennant_retrace) else -1.0,
        ma_trend=ma_trend,
        ma_trend_slope_pct=ma_trend_slope,
        limit_like_pole_bar_count=limit_like,
        reasons=reasons,
    )
