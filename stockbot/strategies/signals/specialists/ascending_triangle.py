"""Pure Ascending-Triangle detector over daily bars.

HIGH-RECALL setup detector for the scanner funnel: surfaces a stock coiling under a FLAT
horizontal resistance (swing highs clustering at a level) while its lows step UP (swing lows
on a rising trendline) — a bullish continuation/accumulation shape. It surfaces the structure
and (optionally) flags a confirmed breakout of the latest close above the flat top; the trader
activation layer owns the trade decision (책임경계 A). Pure function, duck-typed over a
daily-bar sequence (``.date/.open/.high/.low/.close/.volume``), no I/O.

STRUCTURE (classic ascending triangle):
  flat upper resistance (>=2 swing highs ~level, slope ~ 0) + rising lower support (>=2 swing
  lows strictly stepping up, positive slope) + the two converge (apex ahead) → resistance =
  flat upper level, support = rising-trendline value at the latest bar → breakout when the last
  COMPLETED close clears resistance*(1 + confirm_pct).

ANTI-OVERFIT / ANTI-LOOK-AHEAD (VCP / cup_handle 동형 규율):
  - ALL thresholds are :class:`AscendingTriangleParams` (no magic numbers baked in; final
    weight/cutoffs are calibrated downstream against the forward-verdict tracker, 원칙 G).
  - swings via the shared CAUSAL ATR-normalized zigzag SSOT (:mod:`._swings`) — only CONFIRMED
    past swings drive the geometry; the trailing active leg is never used (look-ahead-safe).
  - the structure (highs/lows linear fit) is read ONLY from confirmed swings inside a FIXED
    trailing window — never search windows for the prettiest triangle. The window is PAST data;
    argmax/linear-fit WITHIN it is not look-ahead (no future bar consulted). The only "now"
    input is the latest COMPLETED close, used for breakout / proximity.
  - completed daily bars only (caller drops today's partial bar; documented contract).
  - returns ``None`` ONLY for invalid/insufficient data (corrupt bar, too few bars, too few
    swings, degenerate geometry) — never a fabricated pattern. An analyzable non-pattern returns
    ``AscendingTriangleResult(is_ascending_triangle=False, ...)`` with the measured facts so
    rejects also calibrate.

key levels (DETECTED only): resistance = flat upper level (the breakout reference);
support = rising lower-trendline value at the latest bar (where the up-stepping lows would hold).
direction = BULLISH.
"""
from __future__ import annotations

import math
from collections.abc import Sequence
from dataclasses import dataclass, field

from stockbot.strategies.signals.specialists._util import DailyBarLike, bars_finite_valid, sma
from stockbot.structure.producers._swings import (
    Swing,
    SwingParams,
    detect_swings,
)


@dataclass(frozen=True)
class AscendingTriangleParams:
    """Detector thresholds. Defaults are CALIBRATION STARTING POINTS (classic ascending-triangle
    convention), NOT tuned cutoffs — the forward-verdict tracker recalibrates."""

    min_bars: int = 151              # >= ma_slow+1 so the stage-2 MA filter is real (structure is
                                     #   read from the last base_window bars; MAs over the FULL
                                     #   series, so enough bars are required for ma_slow to exist).
    base_window: int = 130           # fixed trailing window the structure is read from (~6 months)
    ma_fast: int = 50
    ma_slow: int = 150               # stage-2 long-trend filter, sized to the base window

    # causal zigzag (mapped onto the shared SwingParams SSOT)
    atr_period: int = 14
    reversal_min_pct: float = 0.04
    reversal_atr_mult: float = 2.0
    min_leg_bars: int = 3

    # structure: how many swing highs/lows we anchor the lines on (most recent)
    min_swing_highs: int = 2         # flat top needs >= this many swing highs to be a "level"
    min_swing_lows: int = 2          # rising support needs >= this many up-stepping swing lows
    max_highs_considered: int = 4    # anchor the top on the last this-many swing highs
    max_lows_considered: int = 4     # anchor the support on the last this-many swing lows

    # flat-top tolerance: swing highs must cluster within this band, and the fitted top slope
    # (per-bar, normalized by level) must be ~flat.
    top_level_tol_pct: float = 0.04          # (max(highs)-min(highs)) / mean(highs)
    top_slope_abs_max_pct_per_bar: float = 0.0012  # |slope|/level per bar — top is ~horizontal

    # rising-support requirement: the fitted support slope per bar (normalized by level) must be
    # at least this positive, AND the swing lows must be (mostly) monotone non-decreasing.
    support_slope_min_pct_per_bar: float = 0.0008
    max_low_monotone_violations: int = 1     # real lows are noisy; allow a small budget

    # convergence: the range (top - latest support) must be tighter than the early-base range.
    convergence_min_ratio: float = 1.15      # early_range / current_range >= this (it narrowed)

    # breakout confirmation + pivot proximity (a FACT + state split, not a hard gate)
    confirm_pct: float = 0.005       # close must clear resistance*(1+this) to count as breakout
    pivot_proximity_pct: float = 0.05  # within this of the flat top = "near_resistance"


@dataclass(frozen=True)
class AscendingTriangleResult:
    """Measured ascending-triangle facts + the structural verdict. ``is_ascending_triangle`` is the
    STRUCTURE only; ``breakout`` / ``near_resistance`` are separate so a high-recall scanner can
    surface a triangle still coiling and let activation watch the breakout. direction = BULLISH."""

    is_ascending_triangle: bool
    breakout: bool                   # latest completed close cleared resistance*(1+confirm_pct)
    near_resistance: bool            # close within pivot_proximity_pct below the flat top

    resistance: float                # flat upper level = breakout reference (key level)
    support: float                   # rising lower-trendline value at the latest bar (key level)
    resistance_distance_pct: float   # (resistance - close) / resistance ; <0 means above top

    swing_high_count: int
    swing_low_count: int
    top_level_spread_pct: float      # (max-min)/mean of the anchored swing highs (flatness)
    top_slope_pct_per_bar: float     # fitted top slope / level, per bar
    support_slope_pct_per_bar: float  # fitted support slope / level, per bar
    low_monotone_violations: int

    early_range_pct: float           # early-base (top-low) range as a fraction of top
    current_range_pct: float         # (top - latest support) as a fraction of top
    convergence_ratio: float         # early_range / current_range (>1 = converging)

    ma_fast: float
    ma_slow: float

    reasons: list[str] = field(default_factory=list)  # why is_ascending_triangle is False


def _swing_params(p: AscendingTriangleParams) -> SwingParams:
    return SwingParams(
        atr_period=p.atr_period,
        reversal_min_pct=p.reversal_min_pct,
        reversal_atr_mult=p.reversal_atr_mult,
        min_leg_bars=p.min_leg_bars,
    )


def _ols_slope(xs: Sequence[float], ys: Sequence[float]) -> float | None:
    """Ordinary-least-squares slope of ys vs xs. None when degenerate (n<2 or zero x-variance).
    Pure, no look-ahead — operates only on the swing-extreme points passed in."""
    n = len(xs)
    if n < 2 or len(ys) != n:
        return None
    mean_x = sum(xs) / n
    mean_y = sum(ys) / n
    sxx = sum((x - mean_x) ** 2 for x in xs)
    if sxx <= 0:
        return None
    sxy = sum((x - mean_x) * (y - mean_y) for x, y in zip(xs, ys, strict=True))
    slope = sxy / sxx
    return slope if math.isfinite(slope) else None


def detect_ascending_triangle(
    bars: Sequence[DailyBarLike], params: AscendingTriangleParams | None = None
) -> AscendingTriangleResult | None:
    """Detect an ascending triangle over COMPLETED daily ``bars`` (chronological, oldest first).

    Returns ``None`` for invalid/insufficient data (corrupt bar, too few bars, too few confirmed
    swings, degenerate geometry); otherwise an :class:`AscendingTriangleResult` whose
    ``is_ascending_triangle`` is the structural verdict and whose facts feed downstream
    ranking/calibration. See the module docstring for the anti-overfit / anti-look-ahead contract.
    """
    p = params or AscendingTriangleParams()
    if len(bars) < p.min_bars or not bars_finite_valid(bars):
        return None

    closes = [b.close for b in bars]
    ma_fast = sma(closes, p.ma_fast)
    ma_slow = sma(closes, p.ma_slow)
    if ma_fast is None or ma_slow is None:
        return None

    base = list(bars[-p.base_window:]) if len(bars) >= p.base_window else list(bars)
    n = len(base)
    if n < p.min_leg_bars * 4:  # need room for at least two highs and two lows
        return None
    close = base[-1].close

    swings = detect_swings(base[:-1], _swing_params(p))  # exclude latest bar from pivot confirmation (look-ahead: the last bar must only drive breakout/proximity, not confirm a structural swing — Codex)
    highs = [s for s in swings if s.kind == "H"]
    # Support troughs are the pullbacks FROM the flat ceiling, so only swing lows that occur AFTER
    # the first confirmed swing high count as structure. This drops the phantom boundary low the
    # zigzag emits at the base-window's leading edge (the window-truncation extreme, not a real
    # triangle trough) — otherwise a pre-structure run-up bar would fake a rising support line.
    first_high_idx = highs[0].idx if highs else -1
    lows = [s for s in swings if s.kind == "L" and s.idx > first_high_idx]
    if len(highs) < p.min_swing_highs or len(lows) < p.min_swing_lows:
        return None  # not enough confirmed pivots to fit two lines — honest-None

    # anchor each line on the most-recent confirmed swings (recency = current structure)
    top_anchor: list[Swing] = highs[-p.max_highs_considered:]
    low_anchor: list[Swing] = lows[-p.max_lows_considered:]

    # --- flat upper resistance ---
    top_prices = [s.price for s in top_anchor]
    top_mean = sum(top_prices) / len(top_prices)
    top_level_spread = (max(top_prices) - min(top_prices)) / top_mean if top_mean > 0 else math.inf
    top_slope_raw = _ols_slope([float(s.idx) for s in top_anchor], top_prices)
    if top_slope_raw is None:
        # all swing highs at the same idx is impossible (distinct confirmed pivots), but guard.
        top_slope_raw = 0.0
    top_slope_pct = top_slope_raw / top_mean if top_mean > 0 else math.inf
    # resistance = the flat level (mean of the clustered swing highs = robust to one outlier high)
    resistance = top_mean

    # --- rising lower support ---
    low_prices = [s.price for s in low_anchor]
    low_idxs = [float(s.idx) for s in low_anchor]
    low_mean = sum(low_prices) / len(low_prices)
    support_slope_raw = _ols_slope(low_idxs, low_prices)
    if support_slope_raw is None:
        support_slope_raw = 0.0
    support_slope_pct = support_slope_raw / low_mean if low_mean > 0 else 0.0
    # support trendline value projected to the LATEST bar idx (n-1). The fit is on past swing
    # lows only; projecting the already-fitted line to the current bar consults no future data.
    last_low = low_anchor[-1]
    support = last_low.price + support_slope_raw * ((n - 1) - last_low.idx)

    # mostly-monotone up-stepping lows (real lows are noisy → a small violation budget)
    low_monotone_violations = 0
    for k in range(1, len(low_anchor)):
        if low_anchor[k].price < low_anchor[k - 1].price:
            low_monotone_violations += 1

    # --- convergence: did the (top - low) range narrow from the early base to now? ---
    # early range uses the FIRST anchored swing low; current range uses the projected support.
    first_low = low_anchor[0]
    early_range = resistance - first_low.price
    current_range = resistance - support
    early_range_pct = early_range / resistance if resistance > 0 else 0.0
    current_range_pct = current_range / resistance if resistance > 0 else 0.0
    convergence_ratio = (
        early_range / current_range if current_range > 0 else math.inf
    )

    # --- breakout / proximity off the latest COMPLETED close ---
    resistance_distance = (resistance - close) / resistance if resistance > 0 else 0.0
    breakout = resistance > 0 and close > resistance * (1.0 + p.confirm_pct)
    near_resistance = (
        (not breakout) and 0.0 <= resistance_distance <= p.pivot_proximity_pct
    )

    # --- structural verdict ---
    reasons: list[str] = []
    if not (close > ma_fast > ma_slow):
        reasons.append("not_stage2")
    if len(highs) < p.min_swing_highs:
        reasons.append("too_few_swing_highs")
    if len(lows) < p.min_swing_lows:
        reasons.append("too_few_swing_lows")
    if top_level_spread > p.top_level_tol_pct:
        reasons.append("top_not_flat")
    if abs(top_slope_pct) > p.top_slope_abs_max_pct_per_bar:
        reasons.append("top_sloping")
    if support_slope_pct < p.support_slope_min_pct_per_bar:
        reasons.append("support_not_rising")
    if low_monotone_violations > p.max_low_monotone_violations:
        reasons.append("lows_not_stepping_up")
    if not (convergence_ratio >= p.convergence_min_ratio):
        reasons.append("not_converging")
    # support must sit BELOW resistance (a real triangle still has room to the apex). If the
    # rising support has already met/crossed the flat top, the coil is exhausted, not a setup.
    if support >= resistance:
        reasons.append("support_above_resistance")
    is_ascending_triangle = not reasons

    return AscendingTriangleResult(
        is_ascending_triangle=is_ascending_triangle,
        breakout=breakout,
        near_resistance=near_resistance,
        resistance=resistance,
        support=support,
        resistance_distance_pct=resistance_distance,
        swing_high_count=len(highs),
        swing_low_count=len(lows),
        top_level_spread_pct=top_level_spread if math.isfinite(top_level_spread) else -1.0,
        top_slope_pct_per_bar=top_slope_pct if math.isfinite(top_slope_pct) else -1.0,
        support_slope_pct_per_bar=support_slope_pct,
        low_monotone_violations=low_monotone_violations,
        early_range_pct=early_range_pct,
        current_range_pct=current_range_pct,
        convergence_ratio=convergence_ratio if math.isfinite(convergence_ratio) else -1.0,
        ma_fast=ma_fast,
        ma_slow=ma_slow,
        reasons=reasons,
    )
