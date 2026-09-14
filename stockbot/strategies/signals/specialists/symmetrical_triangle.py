"""Pure Symmetrical-Triangle detector over daily bars — NEUTRAL, breakout-direction-driven.

HIGH-RECALL setup detector for the scanner funnel: surfaces a stock coiling inside a SYMMETRICAL
TRIANGLE — LOWER highs (upper trendline slope < 0) AND HIGHER lows (lower trendline slope > 0) that
converge toward an apex ahead of price. Unlike a wedge or a double-bottom, a symmetrical triangle is
DIRECTIONALLY NEUTRAL: it is a coil that can resolve EITHER way, so the detector does NOT pre-decide
a direction. ``breakout_direction`` is read ONLY from the last completed close relative to the two
extrapolated trendlines — up if it closes above the descending upper line, down if it closes below
the rising lower line, otherwise still forming. It does NOT issue an entry — that is the trader
activation layer's job (책임경계 A). Pure function, duck-typed over a daily-bar sequence
(``.date/.open/.high/.low/.close/.volume``), no I/O.

STRUCTURE (the classic symmetrical triangle):
  swing highs: lower-high → lower-high … (descending, fit = UPPER trendline, slope < 0)
  swing lows : higher-low → higher-low … (ascending,  fit = LOWER trendline, slope > 0)
  convergence: the two lines pinch toward an apex AHEAD of price = the vertical width at the triangle
               start is meaningfully wider than the width at the triangle end (current bar). With one
               line falling and the other rising the width ALWAYS shrinks, so the gate enforces a
               MEANINGFUL contraction (a flat/near-flat coil is filtered out).
  breakout   : close > upper_line(now) * (1 + confirm_pct) → "up";
               close < lower_line(now) * (1 - confirm_pct) → "down"; else still forming.

ANTI-OVERFIT / ANTI-LOOK-AHEAD (falling-wedge / double-bottom 동형 규율):
  - ALL thresholds are :class:`SymmetricalTriangleParams` (no magic numbers baked in; final weight /
    cutoffs are calibrated downstream against the forward-verdict tracker, 원칙 G).
  - swings come from the shared CAUSAL zigzag (:mod:`_swings`): the trailing ACTIVE leg is never
    emitted, so every fitted swing is CONFIRMED in the PAST. The two trendlines are least-squares
    fits over those past swings ONLY; they are then EXTRAPOLATED in index-space to the last bar to
    read the "now" line value. Extrapolating a past-fit line forward in index is NOT look-ahead —
    no future bar is consulted. The only "now" inputs are the latest close (breakout/proximity) and
    the latest bar index (where to evaluate the line).
  - structure is read from a FIXED trailing window — never search windows for the prettiest triangle.
  - returns ``None`` ONLY for invalid / insufficient data (corrupt bar, too few bars, too few swings
    to fit a line, degenerate / non-finite geometry) — never a fabricated pattern.
  - an analyzable series that is simply NOT a symmetrical triangle returns
    ``SymmetricalTriangleResult(is_symmetrical_triangle=False, ...)`` with the measured facts so
    rejects also calibrate (honest-None vs analyzable-non-pattern).

key levels (DETECTED only): resistance = upper_line(now) (the descending upper trendline);
support = lower_line(now) (the rising lower trendline). direction = NEUTRAL (a coil) until a close
breaks one line; ``breakout_direction`` carries the realized resolution (up/down/None).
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

TriangleState = Literal["forming", "near_apex", "broken_out"]
BreakoutDirection = Literal["up", "down"]


@dataclass(frozen=True)
class SymmetricalTriangleParams:
    """Detector thresholds. Defaults are CALIBRATION STARTING POINTS (classical triangle convention),
    NOT tuned cutoffs — the forward-verdict tracker recalibrates."""

    min_bars: int = 60               # enough history for the trailing window + a couple of swings
    base_window: int = 90            # fixed trailing window the triangle is read from (~4.5 months)

    # causal zigzag (mapped onto SwingParams)
    atr_period: int = 14
    reversal_min_pct: float = 0.04
    reversal_atr_mult: float = 2.0
    min_leg_bars: int = 3

    # triangle structure: need at least this many swing highs / lows to fit each trendline
    min_swings_per_line: int = 2

    # Convergence is a GEOMETRIC property in price-space tested on the RAW (price-per-bar) least-
    # squares slopes. A symmetrical triangle requires the upper line to STRICTLY fall (slope < 0)
    # and the lower line to STRICTLY rise (slope > 0). Both bounds are configurable; defaults are
    # the strict 0 boundary.
    max_upper_slope: float = 0.0        # upper trendline: raw slope must be < this (strictly fall)
    min_lower_slope: float = 0.0        # lower trendline: raw slope must be > this (strictly rise)

    # convergence by width: end width must be a meaningful fraction tighter than the start width.
    # (with one line falling and the other rising the width always shrinks; this gate filters out a
    # barely-coiling near-flat range that is not a real triangle.)
    min_width_contraction_ratio: float = 0.20   # (start_w - end_w) / start_w >= this

    # symmetry: neither side may dominate the coil. The slope magnitudes must be within this ratio
    # of each other so a "rising wedge" (steep rise, flat top) or "falling wedge" (steep fall, flat
    # bottom) masquerading as a triangle is rejected. ratio = min(|up|,|dn|) / max(|up|,|dn|).
    min_symmetry_ratio: float = 0.0     # 0.0 = symmetry not enforced by default (a measured FACT)

    # lower-high / higher-low confirmation (the discrete swing structure, not a flat range)
    require_lower_highs: bool = True
    require_higher_lows: bool = True

    # breakout / proximity (a FACT + state split, not a hard gate). NEUTRAL: tested on BOTH lines.
    breakout_confirm_pct: float = 0.005   # close beyond the line by this fraction = confirmed break
    near_apex_pct: float = 0.03           # within this fraction of EITHER line (inside) = near_apex

    def __post_init__(self) -> None:
        """Fail-closed on degenerate params (double_bottom 동형): a NaN/inf threshold would silently
        bypass a gate (``x > nan`` is always False) and a 0/negative window would crash slicing /
        ``min()``. Validate at construction so a misconfiguration is a loud error, never a fabricated
        pattern."""
        if self.min_bars < 1 or self.base_window < 1:
            raise ValueError("min_bars and base_window must be >= 1")
        if self.atr_period < 1 or self.min_leg_bars < 1:
            raise ValueError("atr_period and min_leg_bars must be >= 1")
        if self.min_swings_per_line < 2:
            raise ValueError("min_swings_per_line must be >= 2 to fit a trendline")
        finite_fields = (
            self.reversal_min_pct, self.reversal_atr_mult,
            self.max_upper_slope, self.min_lower_slope,
            self.min_width_contraction_ratio, self.min_symmetry_ratio,
            self.breakout_confirm_pct, self.near_apex_pct,
        )
        if not all(math.isfinite(v) for v in finite_fields):
            raise ValueError("all threshold params must be finite")
        # Fractions/ratios must be non-negative (Codex MAJOR, 2026-06-14): a NEGATIVE
        # breakout_confirm_pct / near_apex_pct INVERTS the breakout test (``close > line*(1+neg)``
        # fires BELOW resistance) and a negative width/symmetry threshold lets any analyzable series
        # bypass that gate. These are non-finite-passing but semantically impossible — reject loudly.
        if self.reversal_min_pct < 0 or self.reversal_atr_mult < 0:
            raise ValueError("reversal_min_pct and reversal_atr_mult must be >= 0")
        if self.min_width_contraction_ratio < 0:
            raise ValueError("min_width_contraction_ratio must be >= 0")
        if not (0.0 <= self.min_symmetry_ratio <= 1.0):
            raise ValueError("min_symmetry_ratio must be in [0, 1]")
        if self.breakout_confirm_pct < 0 or self.near_apex_pct < 0:
            raise ValueError("breakout_confirm_pct and near_apex_pct must be >= 0")


@dataclass(frozen=True)
class SymmetricalTriangleResult:
    """Measured symmetrical-triangle facts + the structural verdict. ``is_symmetrical_triangle`` is
    the STRUCTURE only (converging descending-top / ascending-bottom coil); ``broken_out`` /
    ``breakout_direction`` / ``state`` are separate so a high-recall scanner can surface a triangle
    still forming and let activation watch the breakout. NEUTRAL direction (a coil) by definition."""

    is_symmetrical_triangle: bool
    broken_out: bool
    breakout_direction: BreakoutDirection | None  # realized resolution; None while forming
    state: TriangleState

    # the two converging trendlines evaluated at the LAST bar index (the "now" levels)
    upper_line_now: float            # resistance = descending upper line
    lower_line_now: float            # support    = rising lower line
    upper_slope: float               # RAW least-squares slope (price per bar) — verdict basis
    lower_slope: float               # RAW least-squares slope (price per bar) — verdict basis
    upper_slope_norm: float          # per-bar slope / mean-line-value (scale-free FACT, reporting)
    lower_slope_norm: float
    symmetry_ratio: float            # min(|up|,|dn|) / max(|up|,|dn|) ; 1.0 = perfectly symmetric

    swing_high_count: int
    swing_low_count: int
    lower_highs: bool                # swing highs strictly descending
    higher_lows: bool                # swing lows strictly ascending

    start_width: float               # vertical gap (upper-lower) at the triangle START
    end_width: float                 # vertical gap at the triangle END (last bar)
    width_contraction_ratio: float   # (start_width - end_width) / start_width ; >0 = converging

    close: float
    upper_gap_pct: float             # (close - upper_line_now) / upper_line_now ; >0 = above top
    lower_gap_pct: float             # (close - lower_line_now) / lower_line_now ; <0 = below bottom

    triangle_bars: int               # index span the triangle fit covers
    direction: Literal["neutral"] = "neutral"

    reasons: list[str] = field(default_factory=list)  # why is_symmetrical_triangle is False


def _swing_params(p: SymmetricalTriangleParams) -> SwingParams:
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
    """True iff every value is strictly below the previous one (lower highs)."""
    return all(prices[i] < prices[i - 1] for i in range(1, len(prices)))


def _strictly_ascending(prices: Sequence[float]) -> bool:
    """True iff every value is strictly above the previous one (higher lows)."""
    return all(prices[i] > prices[i - 1] for i in range(1, len(prices)))


def detect_symmetrical_triangle(
    bars: Sequence[DailyBarLike], params: SymmetricalTriangleParams | None = None
) -> SymmetricalTriangleResult | None:
    """Detect a symmetrical triangle over COMPLETED daily ``bars`` (chronological, oldest first).

    Returns ``None`` for invalid / insufficient data (too few bars, too few confirmed swings to fit
    a trendline, degenerate geometry); otherwise a :class:`SymmetricalTriangleResult` whose
    ``is_symmetrical_triangle`` is the structural verdict and whose facts feed downstream
    ranking / calibration. See the module docstring for the anti-look-ahead contract.
    """
    p = params or SymmetricalTriangleParams()
    if len(bars) < p.min_bars or not bars_finite_valid(bars):
        return None

    base = list(bars[-p.base_window:]) if len(bars) >= p.base_window else list(bars)
    n = len(base)
    if n < 2:
        return None
    last_idx = n - 1
    close = base[-1].close

    # STRUCTURE (converging trendlines) from strictly-PAST bars (latest completed bar EXCLUDED):
    # base[-1] is the breakout trigger only, never a swing that defines a trendline (double_top/
    # rectangle 동형, Codex lookahead 2026-06-22). Lines are fit on past swings then extrapolated to
    # last_idx (now) for the breakout test.
    structure_bars = base[:-1]
    if len(structure_bars) < 2:
        return None
    swings = detect_swings(structure_bars, _swing_params(p))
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

    # the triangle fit spans from the first to the last swing used (start = earliest swing index).
    triangle_start_idx = min(highs[0].idx, lows[0].idx)
    triangle_bars = last_idx - triangle_start_idx
    start_width = upper_at(triangle_start_idx) - lower_at(triangle_start_idx)
    end_width = upper_line_now - lower_line_now

    # degenerate geometry → un-analyzable (honest-None, never a fabricated pattern):
    #   - any "now" line value non-positive (extrapolated below zero),
    #   - start_width <= 0 (lines already crossed at the triangle START), OR
    #   - end_width <= 0 (lines have CROSSED by the last bar → resistance below support; the apex is
    #     at/behind the current bar, not ahead of it → not a triangle to coil inside. Without this
    #     guard width_contraction = (start - neg)/start > 1 would fabricate a pattern — falling-wedge
    #     동형 guard).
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

    # symmetry: how balanced the two raw slopes are (a FACT; gated only if min_symmetry_ratio > 0).
    up_mag = abs(upper_slope)
    dn_mag = abs(lower_slope)
    denom = max(up_mag, dn_mag)
    symmetry_ratio = (min(up_mag, dn_mag) / denom) if denom > 0 else 0.0

    lower_highs = _strictly_descending([s.price for s in highs])
    higher_lows = _strictly_ascending([s.price for s in lows])

    upper_gap = (close - upper_line_now) / upper_line_now if upper_line_now > 0 else 0.0
    lower_gap = (close - lower_line_now) / lower_line_now if lower_line_now > 0 else 0.0

    # --- structural verdict (RAW price-space slopes; see SymmetricalTriangleParams) ---
    reasons: list[str] = []
    # upper line must STRICTLY fall and lower line must STRICTLY rise (a coil converging to an apex).
    # Both slope gates are independent of the discrete lower-highs / higher-lows checks so a flat or
    # wrong-signed continuous slope is rejected even if the discrete swings happen to step the right
    # way (falling-wedge "lower line must fall" 동형).
    if upper_slope >= p.max_upper_slope:
        reasons.append("upper_line_not_falling")
    if lower_slope <= p.min_lower_slope:
        reasons.append("lower_line_not_rising")
    if width_contraction < p.min_width_contraction_ratio:
        reasons.append("not_converging_width")
    if p.min_symmetry_ratio > 0.0 and symmetry_ratio < p.min_symmetry_ratio:
        reasons.append("not_symmetric")
    if p.require_lower_highs and not lower_highs:
        reasons.append("no_lower_highs")
    if p.require_higher_lows and not higher_lows:
        reasons.append("no_higher_lows")
    is_symmetrical_triangle = not reasons

    # --- breakout / direction / state (NEUTRAL: a close beyond EITHER line resolves the coil) ---
    broke_up = close > upper_line_now * (1.0 + p.breakout_confirm_pct)
    broke_down = close < lower_line_now * (1.0 - p.breakout_confirm_pct)
    breakout_direction: BreakoutDirection | None = None
    if broke_up:
        breakout_direction = "up"
    elif broke_down:
        breakout_direction = "down"
    broken_out = breakout_direction is not None

    if broken_out:
        state: TriangleState = "broken_out"
    elif (
        close >= upper_line_now * (1.0 - p.near_apex_pct)
        or close <= lower_line_now * (1.0 + p.near_apex_pct)
    ):
        # not yet a CONFIRMED break (within breakout_confirm_pct), but the close sits within
        # near_apex_pct of a converging line — hugging the upper line from just below, or the lower
        # line from just above (this band may extend marginally past a line but short of a confirmed
        # break) — primed for a breakout near the apex.
        state = "near_apex"
    else:
        state = "forming"

    return SymmetricalTriangleResult(
        is_symmetrical_triangle=is_symmetrical_triangle,
        broken_out=broken_out,
        breakout_direction=breakout_direction,
        state=state,
        upper_line_now=upper_line_now,
        lower_line_now=lower_line_now,
        upper_slope=upper_slope,
        lower_slope=lower_slope,
        upper_slope_norm=upper_slope_norm,
        lower_slope_norm=lower_slope_norm,
        symmetry_ratio=symmetry_ratio,
        swing_high_count=len(highs),
        swing_low_count=len(lows),
        lower_highs=lower_highs,
        higher_lows=higher_lows,
        start_width=start_width,
        end_width=end_width,
        width_contraction_ratio=width_contraction,
        close=close,
        upper_gap_pct=upper_gap,
        lower_gap_pct=lower_gap,
        triangle_bars=triangle_bars,
        reasons=reasons,
    )
