"""Pure Descending-Triangle detector over daily bars (BEARISH risk shape).

MIRROR of the ascending triangle: surfaces a stock pinned against a FLAT horizontal support
(swing lows clustering at a level) while its highs step DOWN (swing highs on a falling
trendline) — a bearish continuation/distribution shape. It surfaces the structure and
(optionally) flags a confirmed BREAKDOWN of the latest close below the flat floor; the trader
activation layer owns the trade decision (책임경계 A). This is a RISK detector: the scanner
surfaces the structure for measurement / long-avoidance — the detector itself only reports
facts (measure-first, 원칙 G); no entry/avoid decision is taken here. Pure function, duck-typed
over a daily-bar sequence (``.date/.open/.high/.low/.close/.volume``), no I/O.

STRUCTURE (classic descending triangle):
  flat lower support (>=2 swing lows ~level, slope ~ 0) + falling upper resistance (>=2 swing
  highs strictly stepping down, negative slope) + the two converge (apex ahead) → support =
  flat lower level, resistance = falling-trendline value at the latest bar → breakdown when the
  last COMPLETED close drops below support*(1 - confirm_pct).

ANTI-OVERFIT / ANTI-LOOK-AHEAD (ascending_triangle 동형 규율):
  - ALL thresholds are :class:`DescendingTriangleParams` (no magic numbers baked in; final
    weight/cutoffs are calibrated downstream against the forward-verdict tracker, 원칙 G).
  - swings via the shared CAUSAL ATR-normalized zigzag SSOT (:mod:`._swings`) — only CONFIRMED
    past swings drive the geometry; the trailing active leg is never used (look-ahead-safe).
  - the structure (highs/lows linear fit) is read ONLY from confirmed swings inside a FIXED
    trailing window — never search windows for the prettiest triangle. The window is PAST data;
    argmax/linear-fit WITHIN it is not look-ahead (no future bar consulted). The only "now"
    input is the latest COMPLETED close, used for breakdown / proximity.
  - completed daily bars only (caller drops today's partial bar; documented contract).
  - returns ``None`` ONLY for invalid/insufficient data (corrupt bar, too few bars, too few
    swings, degenerate geometry) — never a fabricated pattern. An analyzable non-pattern returns
    ``DescendingTriangleResult(is_descending_triangle=False, ...)`` with the measured facts so
    rejects also calibrate.

key levels (DETECTED only): support = flat lower level (the breakdown reference);
resistance = falling upper-trendline value at the latest bar (the lower-highs ceiling now).
direction = BEARISH.
"""
from __future__ import annotations

import math
from collections.abc import Sequence
from dataclasses import dataclass, field

from engine.signals.specialists._swings import (
    Swing,
    SwingParams,
    detect_swings,
)
from engine.signals.specialists._util import DailyBarLike, bars_finite_valid, sma


@dataclass(frozen=True)
class DescendingTriangleParams:
    """Detector thresholds. Defaults are CALIBRATION STARTING POINTS (classic descending-triangle
    convention), NOT tuned cutoffs — the forward-verdict tracker recalibrates."""

    min_bars: int = 151              # >= ma_slow+1 so the stage filter is real (structure is read
                                     #   from the last base_window bars; MAs over the FULL series,
                                     #   so enough bars are required for ma_slow to exist).
    base_window: int = 130           # fixed trailing window the structure is read from (~6 months)
    ma_fast: int = 50
    ma_slow: int = 150               # long-trend filter, sized to the base window

    # causal zigzag (mapped onto the shared SwingParams SSOT)
    atr_period: int = 14
    reversal_min_pct: float = 0.04
    reversal_atr_mult: float = 2.0
    min_leg_bars: int = 3

    # structure: how many swing highs/lows we anchor the lines on (most recent)
    min_swing_highs: int = 2         # falling top needs >= this many down-stepping swing highs
    min_swing_lows: int = 2          # flat floor needs >= this many swing lows to be a "level"
    max_highs_considered: int = 4    # anchor the falling top on the last this-many swing highs
    max_lows_considered: int = 4     # anchor the flat floor on the last this-many swing lows

    # flat-floor tolerance: swing lows must cluster within this band, and the fitted floor slope
    # (per-bar, normalized by level) must be ~flat.
    floor_level_tol_pct: float = 0.04           # (max(lows)-min(lows)) / mean(lows)
    floor_slope_abs_max_pct_per_bar: float = 0.0012  # |slope|/level per bar — floor is ~horizontal

    # falling-resistance requirement: the fitted top slope per bar (normalized by level) must be
    # at least this NEGATIVE, AND the swing highs must be (mostly) monotone non-increasing.
    top_slope_max_pct_per_bar: float = -0.0008  # support_slope mirror: slope <= this (negative)
    max_high_monotone_violations: int = 1       # real highs are noisy; allow a small budget

    # convergence: the range (top - flat floor) must be tighter than the early-base range.
    convergence_min_ratio: float = 1.15      # early_range / current_range >= this (it narrowed)

    # breakdown confirmation + pivot proximity (a FACT + state split, not a hard gate)
    confirm_pct: float = 0.005       # close must drop below support*(1-this) to count as breakdown
    pivot_proximity_pct: float = 0.05  # within this of the flat floor = "near_support"

    def __post_init__(self) -> None:
        """Fail-closed on degenerate params (symmetrical_triangle 동형): a NaN/inf threshold would
        silently bypass a gate (``x > nan`` is always False) and a 0/negative window or anchor count
        would crash slicing / ``sum()/len()``. Validate at construction so a misconfiguration is a
        loud error, never a fabricated pattern or a ZeroDivisionError."""
        if self.min_bars < 1 or self.base_window < 1:
            raise ValueError("min_bars and base_window must be >= 1")
        if self.ma_fast < 1 or self.ma_slow < 1:
            raise ValueError("ma_fast and ma_slow must be >= 1")
        if self.atr_period < 1 or self.min_leg_bars < 1:
            raise ValueError("atr_period and min_leg_bars must be >= 1")
        if self.min_swing_highs < 2 or self.min_swing_lows < 2:
            raise ValueError("min_swing_highs and min_swing_lows must be >= 2 to fit a trendline")
        # anchor counts slice the swing lists (``highs[-k:]``). k<1 yields an EMPTY anchor whose mean
        # divides by zero; k==1 yields a SINGLE-point anchor whose level-spread and OLS slope are
        # IDENTICALLY 0 — that silently passes the flat-floor / falling-top gates even for a sloped
        # floor or a non-falling top (a fabricated pattern, Codex MAJOR). A trendline needs >= 2
        # anchor points, so require >= 2 for both.
        if self.max_highs_considered < 2 or self.max_lows_considered < 2:
            raise ValueError("max_highs_considered and max_lows_considered must be >= 2")
        finite_fields = (
            self.reversal_min_pct, self.reversal_atr_mult,
            self.floor_level_tol_pct, self.floor_slope_abs_max_pct_per_bar,
            self.top_slope_max_pct_per_bar, self.convergence_min_ratio,
            self.confirm_pct, self.pivot_proximity_pct,
        )
        if not all(math.isfinite(v) for v in finite_fields):
            raise ValueError("all threshold params must be finite")
        # Magnitudes/fractions must be non-negative: a NEGATIVE confirm_pct INVERTS the breakdown
        # test (``close < support*(1-neg)`` fires ABOVE support) and a negative tolerance/proximity
        # lets no/every series pass.
        if self.reversal_min_pct < 0 or self.reversal_atr_mult < 0:
            raise ValueError("reversal_min_pct and reversal_atr_mult must be >= 0")
        if self.floor_level_tol_pct < 0 or self.floor_slope_abs_max_pct_per_bar < 0:
            raise ValueError("floor_level_tol_pct and floor_slope_abs_max_pct_per_bar must be >= 0")
        if self.confirm_pct < 0 or self.pivot_proximity_pct < 0:
            raise ValueError("confirm_pct and pivot_proximity_pct must be >= 0")
        # top_slope_max_pct_per_bar is the falling-resistance gate (``top_slope_pct > this`` ->
        # "top_not_falling"). It MUST be strictly negative: at 0 or positive, a FLAT top (slope 0)
        # passes the gate and a horizontal-top series is mislabeled a descending triangle (silent
        # bad gate, Codex MAJOR). So it is excluded from the >=0 checks above but required < 0 here.
        if self.top_slope_max_pct_per_bar >= 0:
            raise ValueError("top_slope_max_pct_per_bar must be < 0 (resistance must fall)")


@dataclass(frozen=True)
class DescendingTriangleResult:
    """Measured descending-triangle facts + the structural verdict. ``is_descending_triangle`` is
    the STRUCTURE only; ``breakdown`` / ``near_support`` are separate so a high-recall scanner can
    surface a triangle still coiling and let activation watch the breakdown. direction = BEARISH."""

    is_descending_triangle: bool
    breakdown: bool                  # latest completed close broke support*(1-confirm_pct)
    near_support: bool               # close within pivot_proximity_pct above the flat floor

    support: float                   # flat lower level = breakdown reference (key level)
    resistance: float                # falling upper-trendline value at the latest bar (key level)
    support_distance_pct: float      # (close - support) / support ; <0 means below floor

    swing_high_count: int
    swing_low_count: int
    floor_level_spread_pct: float    # (max-min)/mean of the anchored swing lows (flatness)
    floor_slope_pct_per_bar: float   # fitted floor slope / level, per bar
    top_slope_pct_per_bar: float     # fitted top slope / level, per bar (negative = falling)
    high_monotone_violations: int

    early_range_pct: float           # early-base (high-floor) range as a fraction of floor
    current_range_pct: float         # (latest resistance - floor) as a fraction of floor
    convergence_ratio: float         # early_range / current_range (>1 = converging)

    ma_fast: float
    ma_slow: float

    reasons: list[str] = field(default_factory=list)  # why is_descending_triangle is False


def _swing_params(p: DescendingTriangleParams) -> SwingParams:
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


def detect_descending_triangle(
    bars: Sequence[DailyBarLike], params: DescendingTriangleParams | None = None
) -> DescendingTriangleResult | None:
    """Detect a descending triangle over COMPLETED daily ``bars`` (chronological, oldest first).

    Returns ``None`` for invalid/insufficient data (corrupt bar, too few bars, too few confirmed
    swings, degenerate geometry); otherwise a :class:`DescendingTriangleResult` whose
    ``is_descending_triangle`` is the structural verdict and whose facts feed downstream
    ranking/calibration. See the module docstring for the anti-overfit / anti-look-ahead contract.
    """
    p = params or DescendingTriangleParams()
    if len(bars) < p.min_bars or not bars_finite_valid(bars):
        return None

    closes = [b.close for b in bars]
    ma_fast = sma(closes, p.ma_fast)
    ma_slow = sma(closes, p.ma_slow)
    if ma_fast is None or ma_slow is None:
        return None

    base_start = len(bars) - p.base_window if len(bars) >= p.base_window else 0
    base = list(bars[base_start:])
    n = len(base)
    if n < p.min_leg_bars * 4:  # need room for at least two highs and two lows
        return None
    close = base[-1].close

    # Detect swings over the FULL history (causal), then keep only pivots that fall INSIDE the
    # structure window, reindexed to base-relative coordinates. This is the look-ahead-safe way to
    # kill the window-truncation BOUNDARY PHANTOM: the zigzag seeds its running extreme from its
    # first bar, so detecting on the truncated base alone fabricates a pivot at the cut edge (a
    # mid-leg price mislabeled as a swing — false POSITIVE) and can also mis-locate a real edge
    # pivot. Feeding real pre-base bars lets the zigzag confirm pivots from genuine reversals, so
    # the seed artifact never appears AND every real in-window pivot (even one at the window's
    # leading edge) survives. detect_swings is causal (ATR uses bars[:i+1], trailing active leg
    # excluded), and selecting idx >= base_start consults no future bar — no look-ahead introduced.
    # (Mirrors the same latent boundary-phantom issue in ascending_triangle's kind-ordering filter,
    # which this avoids structurally instead of with a kind heuristic.)
    # ...over bars[:-1]: the latest completed bar is EXCLUDED from structure (it is the breakdown
    # trigger only, never a pivot that completes the descending triangle — double_top/rectangle 동형,
    # Codex lookahead 2026-06-22: base[-1]'s close confirming a flat-base low while that SAME close
    # breaks down would be circular). Pre-base history still feeds the zigzag (boundary-phantom kill).
    full_swings = detect_swings(bars[:-1], _swing_params(p))
    swings = [
        Swing(s.idx - base_start, s.kind, s.price)
        for s in full_swings
        if s.idx >= base_start
    ]
    lows = [s for s in swings if s.kind == "L"]
    highs = [s for s in swings if s.kind == "H"]
    if len(highs) < p.min_swing_highs or len(lows) < p.min_swing_lows:
        return None  # not enough confirmed pivots to fit two lines — honest-None

    # anchor each line on the most-recent confirmed swings (recency = current structure)
    top_anchor: list[Swing] = highs[-p.max_highs_considered:]
    low_anchor: list[Swing] = lows[-p.max_lows_considered:]

    # --- flat lower support ---
    low_prices = [s.price for s in low_anchor]
    low_mean = sum(low_prices) / len(low_prices)
    floor_level_spread = (
        (max(low_prices) - min(low_prices)) / low_mean if low_mean > 0 else math.inf
    )
    floor_slope_raw = _ols_slope([float(s.idx) for s in low_anchor], low_prices)
    if floor_slope_raw is None:
        # all swing lows at the same idx is impossible (distinct confirmed pivots), but guard.
        floor_slope_raw = 0.0
    floor_slope_pct = floor_slope_raw / low_mean if low_mean > 0 else math.inf
    # support = the flat level (mean of the clustered swing lows = robust to one outlier low)
    support = low_mean

    # --- falling upper resistance ---
    top_prices = [s.price for s in top_anchor]
    top_idxs = [float(s.idx) for s in top_anchor]
    top_mean = sum(top_prices) / len(top_prices)
    top_slope_raw = _ols_slope(top_idxs, top_prices)
    if top_slope_raw is None:
        top_slope_raw = 0.0
    top_slope_pct = top_slope_raw / top_mean if top_mean > 0 else 0.0
    # resistance trendline value projected to the LATEST bar idx (n-1). The fit is on past swing
    # highs only; projecting the already-fitted line to the current bar consults no future data.
    last_high = top_anchor[-1]
    resistance = last_high.price + top_slope_raw * ((n - 1) - last_high.idx)

    # mostly-monotone down-stepping highs (real highs are noisy → a small violation budget)
    high_monotone_violations = 0
    for k in range(1, len(top_anchor)):
        if top_anchor[k].price > top_anchor[k - 1].price:
            high_monotone_violations += 1

    # --- convergence: did the (top - floor) range narrow from the early base to now? ---
    # early range uses the FIRST anchored swing high; current range uses the projected resistance.
    first_high = top_anchor[0]
    early_range = first_high.price - support
    current_range = resistance - support
    early_range_pct = early_range / support if support > 0 else 0.0
    current_range_pct = current_range / support if support > 0 else 0.0
    convergence_ratio = (
        early_range / current_range if current_range > 0 else math.inf
    )

    # --- breakdown / proximity off the latest COMPLETED close ---
    support_distance = (close - support) / support if support > 0 else 0.0
    breakdown = support > 0 and close < support * (1.0 - p.confirm_pct)
    near_support = (
        (not breakdown) and 0.0 <= support_distance <= p.pivot_proximity_pct
    )

    # --- structural verdict ---
    reasons: list[str] = []
    # bearish/distribution context: price under the fast MA which is under the slow MA (stage-4
    # mirror of the ascending stage-2 gate). A risk shape coils under a falling ceiling in a
    # weak-trend tape, not a strong uptrend.
    if not (close < ma_fast < ma_slow):
        reasons.append("not_downtrend")
    if len(highs) < p.min_swing_highs:
        reasons.append("too_few_swing_highs")
    if len(lows) < p.min_swing_lows:
        reasons.append("too_few_swing_lows")
    if floor_level_spread > p.floor_level_tol_pct:
        reasons.append("floor_not_flat")
    if abs(floor_slope_pct) > p.floor_slope_abs_max_pct_per_bar:
        reasons.append("floor_sloping")
    if top_slope_pct > p.top_slope_max_pct_per_bar:
        reasons.append("top_not_falling")
    if high_monotone_violations > p.max_high_monotone_violations:
        reasons.append("highs_not_stepping_down")
    if not (convergence_ratio >= p.convergence_min_ratio):
        reasons.append("not_converging")
    # resistance must sit ABOVE support (a real triangle still has room to the apex). If the
    # falling resistance has already met/crossed the flat floor, the coil is exhausted, not a setup.
    if resistance <= support:
        reasons.append("resistance_below_support")
    is_descending_triangle = not reasons

    return DescendingTriangleResult(
        is_descending_triangle=is_descending_triangle,
        breakdown=breakdown,
        near_support=near_support,
        support=support,
        resistance=resistance,
        support_distance_pct=support_distance,
        swing_high_count=len(highs),
        swing_low_count=len(lows),
        floor_level_spread_pct=floor_level_spread if math.isfinite(floor_level_spread) else -1.0,
        floor_slope_pct_per_bar=floor_slope_pct if math.isfinite(floor_slope_pct) else -1.0,
        top_slope_pct_per_bar=top_slope_pct,
        high_monotone_violations=high_monotone_violations,
        early_range_pct=early_range_pct,
        current_range_pct=current_range_pct,
        convergence_ratio=convergence_ratio if math.isfinite(convergence_ratio) else -1.0,
        ma_fast=ma_fast,
        ma_slow=ma_slow,
        reasons=reasons,
    )
