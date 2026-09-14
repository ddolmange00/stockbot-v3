"""Pure Falling-Wedge (bullish reversal / continuation) detector over daily bars.

HIGH-RECALL setup detector for the scanner funnel: surfaces a stock in a CONVERGING falling
wedge — a downward-sloping price structure making LOWER highs AND LOWER lows where the upper
trendline (through the swing highs) descends FASTER than the lower trendline (through the swing
lows). That converging "wedge" with fading downside momentum typically resolves UPWARD; a close
above the upper trendline is the bullish breakout. It does NOT decide the trade — that is the
trader activation layer's job (책임경계 A). Pure function, duck-typed over a daily-bar sequence
(``.date/.open/.high/.low/.close/.volume``), no I/O.

STRUCTURE (the classic falling wedge):
  swing highs: lower-high → lower-high … (descending, fit = UPPER trendline)
  swing lows : lower-low  → lower-low  … (descending, fit = LOWER trendline)
  convergence: upper_slope < lower_slope < 0  (both fall; the TOP falls faster) AND the vertical
               width at the wedge start > width at the wedge end (the lines pinch together).
  breakout   : last completed close > upper_line(now) * (1 + confirm_pct)  → bullish.

ANTI-OVERFIT / ANTI-LOOK-AHEAD (VCP / cup-handle 동형 규율):
  - ALL thresholds are :class:`FallingWedgeParams` (no magic numbers baked in; final weight /
    cutoffs are calibrated downstream against the forward-verdict tracker, 원칙 G).
  - swings come from the shared CAUSAL zigzag (:mod:`_swings`): the trailing ACTIVE leg is never
    emitted, so every fitted swing is CONFIRMED in the PAST. The two trendlines are least-squares
    fits over those past swings ONLY; they are then EXTRAPOLATED in index-space to the last bar to
    read the "now" line value. Extrapolating a past-fit line forward in index is NOT look-ahead —
    no future bar is consulted. The only "now" inputs are the latest close (breakout/proximity)
    and the latest bar index (where to evaluate the line).
  - structure is read from a FIXED trailing window — never search windows for the prettiest wedge.
  - returns ``None`` ONLY for invalid / insufficient data (corrupt bar, too few bars, too few
    swings to fit a line, degenerate / non-finite geometry) — never a fabricated pattern.
  - an analyzable series that is simply NOT a falling wedge returns
    ``FallingWedgeResult(is_falling_wedge=False, ...)`` with the measured facts so rejects also
    calibrate (honest-None vs analyzable-non-pattern).

key levels (DETECTED only): resistance = upper_line(now) (the descending breakout trendline);
support = lower_line(now) (the descending lower trendline / wedge floor). direction = bullish.
"""
from __future__ import annotations

import math
from collections.abc import Sequence
from dataclasses import dataclass, field
from typing import Literal

from stockbot.strategies.signals.specialists._util import DailyBarLike, bars_finite_valid
from stockbot.structure.producers._swings import (
    Swing,
    SwingParams,
    detect_swings,
)

WedgeState = Literal["forming", "near_breakout", "broken_out"]


@dataclass(frozen=True)
class FallingWedgeParams:
    """Detector thresholds. Defaults are CALIBRATION STARTING POINTS (classical wedge convention),
    NOT tuned cutoffs — the forward-verdict tracker recalibrates."""

    min_bars: int = 60               # enough history for the trailing window + a couple of swings
    base_window: int = 90            # fixed trailing window the wedge is read from (~4.5 months)

    # causal zigzag (mapped onto SwingParams)
    atr_period: int = 14
    reversal_min_pct: float = 0.04
    reversal_atr_mult: float = 2.0
    min_leg_bars: int = 3

    # wedge structure: need at least this many swing highs / lows to fit each trendline
    min_swings_per_line: int = 2

    # Convergence is a GEOMETRIC property in price-space, so the slope ordering is tested on the
    # RAW (price-per-bar) least-squares slopes — NOT on each line's own normalized slope. Dividing
    # each slope by its own mean level is incoherent for COMPARING two lines (a low-priced floor
    # gets a huge normalized slope and falsely "wins" the steepness race). Both lines must fall
    # (raw slope < 0) and the TOP must fall strictly faster (more-negative raw slope). The DEGREE
    # of convergence is then enforced scale-free by the width-contraction ratio below.
    max_raw_slope: float = 0.0          # both trendlines: raw slope must be < this (strictly fall)

    # convergence by width: end width must be a meaningful fraction tighter than the start width.
    min_width_contraction_ratio: float = 0.10   # (start_w - end_w) / start_w >= this

    # lower-high / lower-low confirmation (descending structure, not a flat range)
    require_lower_highs: bool = True
    require_lower_lows: bool = True

    # breakout / proximity (a FACT + state split, not a hard gate)
    breakout_confirm_pct: float = 0.005   # close > upper_line_now * (1 + this) = confirmed breakout
    near_breakout_pct: float = 0.03       # within this fraction BELOW the upper line = near


@dataclass(frozen=True)
class FallingWedgeResult:
    """Measured falling-wedge facts + the structural verdict. ``is_falling_wedge`` is the STRUCTURE
    only (converging descending wedge); ``broken_out`` / ``state`` are separate so a high-recall
    scanner can surface a wedge still forming and let activation watch the breakout."""

    is_falling_wedge: bool
    broken_out: bool
    state: WedgeState

    # the two descending trendlines evaluated at the LAST bar index (the "now" levels)
    upper_line_now: float            # resistance = descending breakout line
    lower_line_now: float            # support    = descending wedge floor
    upper_slope: float               # RAW least-squares slope (price per bar) — verdict basis
    lower_slope: float               # RAW least-squares slope (price per bar) — verdict basis
    upper_slope_norm: float          # per-bar slope / mean-line-value (scale-free FACT, reporting)
    lower_slope_norm: float

    swing_high_count: int
    swing_low_count: int
    lower_highs: bool                # swing highs strictly descending
    lower_lows: bool                 # swing lows strictly descending

    start_width: float               # vertical gap (upper-lower) at the wedge START
    end_width: float                 # vertical gap at the wedge END (last bar)
    width_contraction_ratio: float   # (start_width - end_width) / start_width ; >0 = converging

    close: float
    breakout_gap_pct: float          # (close - upper_line_now) / upper_line_now ; <0 = below line

    wedge_bars: int                  # index span the wedge fit covers
    direction: Literal["bullish"] = "bullish"

    reasons: list[str] = field(default_factory=list)  # why is_falling_wedge is False (calibration)


def _swing_params(p: FallingWedgeParams) -> SwingParams:
    return SwingParams(
        atr_period=p.atr_period,
        reversal_min_pct=p.reversal_min_pct,
        reversal_atr_mult=p.reversal_atr_mult,
        min_leg_bars=p.min_leg_bars,
    )


def _linfit(xs: Sequence[float], ys: Sequence[float]) -> tuple[float, float] | None:
    """Ordinary least-squares slope/intercept for y = slope*x + intercept.

    Returns ``None`` when fewer than 2 points or x has zero variance (vertical/degenerate) or any
    coefficient is non-finite — the caller treats that as un-analyzable (honest-None upstream)."""
    n = len(xs)
    if n < 2 or n != len(ys):
        return None
    mean_x = sum(xs) / n
    mean_y = sum(ys) / n
    sxx = sum((x - mean_x) ** 2 for x in xs)
    if sxx <= 0:
        return None
    sxy = sum((x - mean_x) * (y - mean_y) for x, y in zip(xs, ys, strict=True))
    slope = sxy / sxx
    intercept = mean_y - slope * mean_x
    if not (math.isfinite(slope) and math.isfinite(intercept)):
        return None
    return slope, intercept


def _strictly_descending(prices: Sequence[float]) -> bool:
    """True iff every value is strictly below the previous one (lower highs / lower lows)."""
    return all(prices[i] < prices[i - 1] for i in range(1, len(prices)))


def detect_falling_wedge(
    bars: Sequence[DailyBarLike], params: FallingWedgeParams | None = None
) -> FallingWedgeResult | None:
    """Detect a falling wedge over COMPLETED daily ``bars`` (chronological, oldest first).

    Returns ``None`` for invalid / insufficient data (too few bars, too few confirmed swings to fit
    a trendline, degenerate geometry); otherwise a :class:`FallingWedgeResult` whose
    ``is_falling_wedge`` is the structural verdict and whose facts feed downstream
    ranking / calibration. See the module docstring for the anti-look-ahead contract.
    """
    p = params or FallingWedgeParams()
    if len(bars) < p.min_bars or not bars_finite_valid(bars):
        return None

    base = list(bars[-p.base_window:]) if len(bars) >= p.base_window else list(bars)
    n = len(base)
    if n < 2:
        return None
    last_idx = n - 1
    close = base[-1].close

    swings = detect_swings(base[:-1], _swing_params(p))  # exclude latest bar from pivot confirmation (look-ahead: the last bar must only drive breakout/proximity, not confirm a structural swing — Codex)
    highs: list[Swing] = [s for s in swings if s.kind == "H"]
    lows: list[Swing] = [s for s in swings if s.kind == "L"]

    # need enough confirmed swings on BOTH lines to fit a trendline at all → else un-analyzable.
    if len(highs) < p.min_swings_per_line or len(lows) < p.min_swings_per_line:
        return None

    upper = _linfit([s.idx for s in highs], [s.price for s in highs])
    lower = _linfit([s.idx for s in lows], [s.price for s in lows])
    if upper is None or lower is None:
        return None
    upper_slope, upper_b = upper
    lower_slope, lower_b = lower

    def upper_at(x: int) -> float:
        return upper_slope * x + upper_b

    def lower_at(x: int) -> float:
        return lower_slope * x + lower_b

    # evaluate the two lines at the "now" bar index (extrapolated forward from the past-fit lines —
    # no future bar consulted; look-ahead-safe).
    upper_line_now = upper_at(last_idx)
    lower_line_now = lower_at(last_idx)

    # the wedge fit spans from the first to the last swing used (start = earliest swing index).
    wedge_start_idx = min(highs[0].idx, lows[0].idx)
    wedge_bars = last_idx - wedge_start_idx
    start_width = upper_at(wedge_start_idx) - lower_at(wedge_start_idx)
    end_width = upper_line_now - lower_line_now

    # degenerate geometry → un-analyzable (honest-None, never a fabricated pattern):
    #   - any "now" line value non-positive (extrapolated below zero),
    #   - start_width <= 0 (lines already crossed at the wedge START), OR
    #   - end_width <= 0 (lines have CROSSED by the last bar → resistance below support, which is
    #     not a wedge at all; without this guard width_contraction = (start - neg)/start > 1 and the
    #     pattern would be fabricated — Codex HIGH, 2026-06-14).
    if (
        not (math.isfinite(start_width) and math.isfinite(end_width))
        or upper_line_now <= 0
        or lower_line_now <= 0
        or start_width <= 0
        or end_width <= 0
    ):
        return None
    width_contraction = (start_width - end_width) / start_width

    # scale-free slopes: per-bar slope as a fraction of the line's mean level over the window.
    upper_mean = (upper_at(0) + upper_line_now) / 2.0
    lower_mean = (lower_at(0) + lower_line_now) / 2.0
    upper_slope_norm = upper_slope / upper_mean if upper_mean > 0 else 0.0
    lower_slope_norm = lower_slope / lower_mean if lower_mean > 0 else 0.0

    lower_highs = _strictly_descending([s.price for s in highs])
    lower_lows = _strictly_descending([s.price for s in lows])

    breakout_gap = (close - upper_line_now) / upper_line_now if upper_line_now > 0 else 0.0

    # --- structural verdict (RAW price-space slopes; see FallingWedgeParams) ---
    reasons: list[str] = []
    # both trendlines must STRICTLY fall (raw slope < 0) — the lower line is required to fall
    # INDEPENDENTLY of the discrete lower-lows check, else a converging triangle with a RISING
    # floor would pass (Codex MEDIUM, 2026-06-14).
    if upper_slope >= p.max_raw_slope:
        reasons.append("upper_line_not_falling")
    if lower_slope >= p.max_raw_slope:
        reasons.append("lower_line_not_falling")
    # converging: the TOP must fall strictly faster than the bottom = MORE-negative RAW slope.
    # Tested on raw slopes (geometry is price-space); the DEGREE of convergence is enforced
    # scale-free by the width-contraction gate below (Codex MEDIUM, 2026-06-14).
    if not (upper_slope < lower_slope):
        reasons.append("not_converging_slopes")
    if width_contraction < p.min_width_contraction_ratio:
        reasons.append("not_converging_width")
    if p.require_lower_highs and not lower_highs:
        reasons.append("no_lower_highs")
    if p.require_lower_lows and not lower_lows:
        reasons.append("no_lower_lows")
    is_falling_wedge = not reasons

    broken_out = close > upper_line_now * (1.0 + p.breakout_confirm_pct)
    if broken_out:
        state: WedgeState = "broken_out"
    elif close >= upper_line_now * (1.0 - p.near_breakout_pct):
        state = "near_breakout"
    else:
        state = "forming"

    return FallingWedgeResult(
        is_falling_wedge=is_falling_wedge,
        broken_out=broken_out,
        state=state,
        upper_line_now=upper_line_now,
        lower_line_now=lower_line_now,
        upper_slope=upper_slope,
        lower_slope=lower_slope,
        upper_slope_norm=upper_slope_norm,
        lower_slope_norm=lower_slope_norm,
        swing_high_count=len(highs),
        swing_low_count=len(lows),
        lower_highs=lower_highs,
        lower_lows=lower_lows,
        start_width=start_width,
        end_width=end_width,
        width_contraction_ratio=width_contraction,
        close=close,
        breakout_gap_pct=breakout_gap,
        wedge_bars=wedge_bars,
        reasons=reasons,
    )
