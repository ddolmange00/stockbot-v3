"""Pure Rounding-Bottom / Saucer (bullish reversal) detector over daily bars.

HIGH-RECALL setup detector for the scanner funnel: surfaces a stock that has carved a long, gentle
"U" — a saucer base. Left side declines slowly, the middle flattens into a broad rounded low (NOT a
sharp V), and the right side rises slowly back toward the left rim. When the right side recovers to
near the left rim the saucer is "ripe"; a reclaim of that rim is the bullish breakout. It does NOT
decide the trade — that is the trader activation layer's job (책임경계 A). Pure function, duck-typed
over a daily-bar sequence (``.date/.open/.high/.low/.close/.volume``), no I/O.

STRUCTURE (the classic saucer):
  left rim (high, left third) → slow decline (left slope < 0) → broad flat rounded low (middle third,
  small slope, low variability) → slow recovery (right slope > 0) → right side approaches the rim.
  The WHOLE base is fit by a quadratic close(index) = a*idx^2 + b*idx + c with a > 0 (convex-up = a
  bowl) and a >= min_curvature (a too-flat fit is a sideways drift, not a saucer). The V-rejection is
  the curvature floor PLUS a max on the middle-third slope/variability — a sharp V has a huge
  mid-section slope swing, not a gentle flat bottom.

ANTI-OVERFIT / ANTI-LOOK-AHEAD (VCP / cup-handle / double-bottom 동형 규율):
  - ALL thresholds are :class:`RoundingBottomParams` (no magic numbers baked in; final weight /
    cutoffs are calibrated downstream against the forward-verdict tracker, 원칙 G).
  - completed daily bars only (caller drops today's partial bar). The structure is read from a FIXED
    trailing window — never search windows for the prettiest saucer. The three regions are FIXED
    fractions of that PAST window; the quadratic is fit over PAST closes only. Using argmax/min and a
    regression WITHIN a past window consults no future bar. The only "now" inputs are the latest
    close (rim proximity / reclaim) and that the last bar terminates the window.
  - returns ``None`` ONLY for invalid / insufficient data (corrupt bar, too few bars, degenerate
    geometry — e.g. a non-finite quadratic fit). An analyzable series that is simply NOT a saucer
    returns ``RoundingBottomResult(is_rounding_bottom=False, ...)`` with the measured facts so
    rejects also calibrate (honest-None vs analyzable-non-pattern).
  - KR low-liquidity long-sideways stocks fake a smooth saucer on illiquid prints — ``turnover_krw``
    (median close*volume over the base) is a measured FACT for downstream calibration, NOT a hard
    gate here (gating belongs to the liquidity filter, 책임경계).

key levels (DETECTED only): resistance = left rim (the saucer's recovery target / breakout
reference); support = saucer low (the rounded base — invalidation reference). direction = bullish.
"""
from __future__ import annotations

import math
from collections.abc import Sequence
from dataclasses import dataclass, field
from statistics import median
from typing import Literal

from stockbot.strategies.signals.specialists._util import DailyBarLike, bars_finite_valid, sma

RoundingBottomState = Literal["forming", "near_rim", "broken_out"]


@dataclass(frozen=True)
class RoundingBottomParams:
    """Detector thresholds. Defaults are CALIBRATION STARTING POINTS (classical saucer convention),
    NOT tuned cutoffs — the forward-verdict tracker recalibrates."""

    min_bars: int = 124               # >= base_window + smooth_window - 1 so EVERY bar of a full base
                                      #   window has >= smooth_window lead closes to smooth (the first
                                      #   base bar is the binding one). __post_init__ enforces this so
                                      #   a caller feeding exactly min_bars never silently gets None.
    base_window: int = 120            # fixed trailing window the saucer is read from (~6 months)
    smooth_window: int = 5            # SMA smoothing of close before fitting (saucers are gentle;
                                      #   raw daily noise would inflate the mid-section variability)

    # the three regions as fractions of the base window (left decline / flat bottom / right rise)
    left_frac: float = 0.33           # first this-fraction of the base = the left (declining) side
    right_frac: float = 0.33          # last this-fraction of the base = the right (rising) side
                                      #   (the middle = 1 - left_frac - right_frac = the flat bottom)

    # slope gates (normalized: per-bar slope as a fraction of the region's mean level, scale-free)
    max_left_slope_norm: float = -0.0008   # left side must DECLINE: norm slope <= this (< 0)
    min_right_slope_norm: float = 0.0008   # right side must RISE: norm slope >= this (> 0)
    max_mid_abs_slope_norm: float = 0.0015  # middle is ~flat: |norm slope| <= this (gentle bottom)

    # curvature: the whole-base quadratic must be convex-up (a bowl), scaled by the mean level so it
    # is comparable across price levels (a*idx^2 has units price/bar^2; /mean makes it scale-free).
    min_curvature_norm: float = 5.0e-6   # a/mean >= this (convex-up bowl, not a flat line)

    # curvature CONCENTRATION cap: a genuine saucer spreads its bend smoothly over the whole base, so
    # its curvature PER UNIT DEPTH is bounded. A step/V-trough (a flat bottom with the bend crammed
    # into the shoulders, possibly hidden in the side thirds) packs far MORE curvature into the same
    # depth. Cap (curvature_norm / depth_pct) to reject those (Codex MAJOR 2026-06-14: a sharp
    # decline+rebound placed in the LEFT/RIGHT thirds leaves the middle flat and slips a middle-only
    # V check). Empirically parabolic saucers cluster ~25-30e-5 regardless of depth; a step-trough
    # runs ~42-44e-5. Threshold left as a calibration starting point (원칙 G).
    max_curvature_vs_depth: float = 36.0e-5

    # V-rejection: a sharp V has a large middle-third price swing (deep dip + quick rebound) relative
    # to the saucer depth. A gentle saucer's mid swing is a small fraction of its total depth.
    max_mid_swing_vs_depth: float = 0.60   # (mid range) / (saucer depth) <= this → rounded, not a V

    # depth (the saucer must be a real base, not a shallow wiggle, and not a crash)
    min_depth_pct: float = 0.12       # (left_rim - saucer_low) / left_rim >= this
    max_depth_pct: float = 0.50       # too deep = a broken / crashed base, not a saucer

    # rim recovery / proximity (state split, not all hard gates)
    require_right_recovers: bool = True
    min_right_recovery_frac: float = 0.50  # right-side high must recover >= this of the saucer depth
    rim_proximity_pct: float = 0.08        # close within this of the left rim = near_rim
    breakout_confirm_pct: float = 0.0      # close > rim * (1 + this) = broken_out (reclaim)

    def __post_init__(self) -> None:
        """Fail-closed on degenerate params (double-bottom 동형, Codex MAJOR): a NaN/inf threshold
        would silently bypass a gate (``x > nan`` is always False) and a zero/negative window would
        crash slicing/min()/max(). Validate at construction so a misconfiguration is a loud error,
        never a fabricated pattern (honest-None upstream)."""
        # window params index slices / range() — non-int silently crashes deep in detect (Codex
        # MEDIUM-LOW). bool is an int subclass; reject it too (a window of True is a misconfig).
        for name in ("min_bars", "base_window", "smooth_window"):
            v = getattr(self, name)
            if not isinstance(v, int) or isinstance(v, bool):
                raise ValueError(f"{name} must be an int")
        if self.min_bars < 1 or self.base_window < 1 or self.smooth_window < 1:
            raise ValueError("min_bars, base_window, smooth_window must be >= 1")
        # the first bar of a FULL base window has (min_bars - base_window + 1) lead closes; it needs
        # >= smooth_window of them to smooth, else detect would silently return None at min_bars.
        if self.min_bars < self.base_window + self.smooth_window - 1:
            raise ValueError("min_bars must be >= base_window + smooth_window - 1 (smoothing lead)")
        if not (0.0 < self.left_frac < 1.0 and 0.0 < self.right_frac < 1.0):
            raise ValueError("left_frac and right_frac must be in (0, 1)")
        if self.left_frac + self.right_frac >= 1.0:
            raise ValueError("left_frac + right_frac must be < 1 (a non-empty middle region)")
        finite_fields = (
            self.max_left_slope_norm, self.min_right_slope_norm, self.max_mid_abs_slope_norm,
            self.min_curvature_norm, self.max_curvature_vs_depth, self.max_mid_swing_vs_depth,
            self.min_depth_pct, self.max_depth_pct, self.min_right_recovery_frac,
            self.rim_proximity_pct, self.breakout_confirm_pct,
        )
        if not all(math.isfinite(v) for v in finite_fields):
            raise ValueError("all threshold params must be finite")
        if self.min_depth_pct > self.max_depth_pct:
            raise ValueError("min_depth_pct must be <= max_depth_pct")


@dataclass(frozen=True)
class RoundingBottomResult:
    """Measured rounding-bottom facts + the structural verdict. ``is_rounding_bottom`` is the
    STRUCTURE only (a convex-up gentle saucer that recovered toward the rim); ``near_rim`` /
    ``broken_out`` / ``state`` are separate so a high-recall scanner can surface a saucer still
    forming and let activation watch the rim reclaim."""

    is_rounding_bottom: bool
    near_rim: bool
    broken_out: bool
    state: RoundingBottomState

    left_rim: float                   # resistance = saucer recovery target / breakout reference
    saucer_low: float                 # support = rounded base / invalidation reference
    rim_distance_pct: float           # (left_rim - close) / left_rim ; <0 means already above rim
    depth_pct: float                  # (left_rim - saucer_low) / left_rim

    curvature_norm: float             # quadratic a-coefficient / mean level (>0 = convex-up bowl)
    curvature_vs_depth: float         # curvature_norm / depth_pct (bend concentration; small=smooth)
    left_slope_norm: float            # per-bar slope / mean, left third (should be < 0)
    mid_slope_norm: float             # per-bar slope / mean, middle third (~0)
    right_slope_norm: float           # per-bar slope / mean, right third (should be > 0)
    mid_swing_vs_depth: float         # middle-third price range / saucer depth (small = rounded)
    right_recovery_frac: float        # right-side high climbed back up the saucer depth, as a
                                      #   fraction (0=stuck at low, 1=back to rim, >1=overshot rim)

    turnover_krw: float               # median close*volume over the base (liquidity FACT, not a gate)
    base_length_bars: int

    direction: Literal["bullish"] = "bullish"

    reasons: list[str] = field(default_factory=list)  # why is_rounding_bottom is False (calibration)


def _linfit_slope(ys: Sequence[float]) -> float | None:
    """Ordinary least-squares slope of ys against index 0..n-1 (price per bar).

    Returns ``None`` when fewer than 2 points or a non-finite result — the caller treats that as
    un-analyzable (honest-None upstream). x has fixed nonzero variance for n >= 2 (0..n-1)."""
    n = len(ys)
    if n < 2:
        return None
    mean_x = (n - 1) / 2.0
    mean_y = sum(ys) / n
    sxx = sum((i - mean_x) ** 2 for i in range(n))
    if sxx <= 0:
        return None
    sxy = sum((i - mean_x) * (y - mean_y) for i, y in enumerate(ys))
    slope = sxy / sxx
    return slope if math.isfinite(slope) else None


def _quadfit_a(ys: Sequence[float]) -> float | None:
    """Leading (a) coefficient of the least-squares quadratic y = a*x^2 + b*x + c fit against
    index x = 0..n-1. a > 0 ⇒ convex-up (a bowl / saucer). Returns ``None`` when fewer than 3
    points or the normal-equation system is singular / non-finite (honest-None upstream).

    Solves the 3x3 normal equations directly via Cramer's rule on the moment sums S0..S4 / T0..T2.
    Pure stdlib — no numpy dependency."""
    n = len(ys)
    if n < 3:
        return None
    # power sums of x = 0..n-1
    s0 = float(n)
    s1 = sum(float(i) for i in range(n))
    s2 = sum(float(i) ** 2 for i in range(n))
    s3 = sum(float(i) ** 3 for i in range(n))
    s4 = sum(float(i) ** 4 for i in range(n))
    # RHS: sums of y, x*y, x^2*y
    t0 = sum(ys)
    t1 = sum(i * y for i, y in enumerate(ys))
    t2 = sum((i ** 2) * y for i, y in enumerate(ys))
    # normal-equation matrix M (rows for c, b, a unknowns):
    #   [s0 s1 s2][c]   [t0]
    #   [s1 s2 s3][b] = [t1]
    #   [s2 s3 s4][a]   [t2]
    det = (
        s0 * (s2 * s4 - s3 * s3)
        - s1 * (s1 * s4 - s3 * s2)
        + s2 * (s1 * s3 - s2 * s2)
    )
    if det == 0 or not math.isfinite(det):
        return None
    # Cramer's rule for the 'a' unknown (replace the 3rd column with the RHS vector).
    det_a = (
        s0 * (s2 * t2 - t1 * s3)
        - s1 * (s1 * t2 - t1 * s2)
        + t0 * (s1 * s3 - s2 * s2)
    )
    a = det_a / det
    return a if math.isfinite(a) else None


def detect_rounding_bottom(
    bars: Sequence[DailyBarLike], params: RoundingBottomParams | None = None
) -> RoundingBottomResult | None:
    """Detect a rounding-bottom / saucer over COMPLETED daily ``bars`` (chronological, oldest first).

    Returns ``None`` for invalid / insufficient data (too few bars, corrupt bar, degenerate geometry
    such as a non-finite quadratic / regression fit); otherwise a :class:`RoundingBottomResult` whose
    ``is_rounding_bottom`` is the structural verdict and whose facts feed downstream
    ranking / calibration. See the module docstring for the anti-look-ahead contract.
    """
    p = params or RoundingBottomParams()
    if len(bars) < p.min_bars or not bars_finite_valid(bars):
        return None

    base = list(bars[-p.base_window:]) if len(bars) >= p.base_window else list(bars)
    n = len(base)
    # need enough bars per region for slope/quadratic fits to be meaningful (>= 2 per region for a
    # slope, >= 3 over the whole base for a quadratic). This is a SANITY floor for computability —
    # not a tunable reason gate (gating here would turn "too short to fit" into a silent None).
    if n < 9:
        return None
    close = base[-1].close

    # smoothed close series for the fits (saucers are gentle; raw daily noise inflates mid variance).
    # The SMA is computed over the FULL series so the smoothing has warm-up lead bars, then aligned to
    # the base window (one smoothed value per base bar). Still causal — only past closes are averaged.
    all_closes = [b.close for b in bars]
    base_start = len(bars) - n
    smoothed: list[float] = []
    for k in range(base_start, len(bars)):
        m = sma(all_closes[: k + 1], p.smooth_window)
        if m is None:
            return None  # too few lead bars to smooth → un-analyzable (honest-None)
        smoothed.append(m)
    if len(smoothed) != n:  # defensive: alignment invariant
        return None

    # --- fixed three regions of the PAST window (no window search) ---
    left_end = max(2, int(n * p.left_frac))
    right_start = min(n - 2, n - max(2, int(n * p.right_frac)))
    if not (left_end < right_start):  # middle region would be empty/inverted → un-analyzable
        return None
    left_seg = smoothed[:left_end]
    mid_seg = smoothed[left_end:right_start]
    right_seg = smoothed[right_start:]
    if len(left_seg) < 2 or len(mid_seg) < 2 or len(right_seg) < 2:
        return None

    # --- rim / saucer levels (FACTS from the PAST window) ---
    # left rim = highest high in the left region (the saucer's pre-decline level / recovery target).
    left_rim = max(b.high for b in base[:left_end])
    # saucer low = lowest low across the whole base (the rounded floor).
    saucer_low = min(b.low for b in base)
    # right-side recovery high = highest high in the right region (how far it climbed back).
    right_high = max(b.high for b in base[right_start:])

    if left_rim <= 0 or saucer_low <= 0:
        return None
    depth_abs = left_rim - saucer_low
    depth_pct = depth_abs / left_rim
    if depth_abs <= 0:  # rim not above the floor → not a bowl (degenerate)
        return None

    # --- normalized regional slopes (scale-free: per-bar slope / region mean level) ---
    def _norm_slope(seg: Sequence[float]) -> float | None:
        s = _linfit_slope(seg)
        if s is None:
            return None
        mean = sum(seg) / len(seg)
        if mean <= 0:
            return None
        return s / mean

    left_slope = _norm_slope(left_seg)
    mid_slope = _norm_slope(mid_seg)
    right_slope = _norm_slope(right_seg)
    if left_slope is None or mid_slope is None or right_slope is None:
        return None

    # --- whole-base curvature (convex-up bowl) ---
    a = _quadfit_a(smoothed)
    base_mean = sum(smoothed) / n
    if a is None or base_mean <= 0:
        return None
    curvature_norm = a / base_mean
    # curvature concentration = bend per unit depth. depth_pct > 0 here (guarded by depth_abs > 0
    # above). A smooth parabolic saucer keeps this small; a step/V-trough inflates it.
    curvature_vs_depth = curvature_norm / depth_pct if depth_pct > 0 else math.inf

    # --- V-rejection: middle-third price swing vs the saucer depth ---
    mid_range = max(mid_seg) - min(mid_seg)
    mid_swing_vs_depth = mid_range / depth_abs if depth_abs > 0 else math.inf

    # --- right-side recovery up the saucer depth (how much of the dip was reclaimed; may exceed 1
    # when the right side overshoots the rim — that is a real fact, not clamped) ---
    right_recovery_frac = (right_high - saucer_low) / depth_abs if depth_abs > 0 else 0.0

    # --- liquidity FACT (median ₩-turnover over the base), NOT a hard gate (책임경계: liquidity
    # filter owns gating). A smooth saucer on illiquid prints is a known KR false-positive. Drop any
    # non-finite product (close*volume can overflow to inf even when both factors are finite — Codex
    # MEDIUM) so no inf leaks into the Result (no-NaN/inf contract). ---
    turnovers = sorted(
        t for t in (b.close * b.volume for b in base) if math.isfinite(t)
    )
    turnover_krw = float(median(turnovers)) if turnovers else 0.0

    rim_distance = (left_rim - close) / left_rim if left_rim > 0 else 0.0

    # --- degenerate-geometry guard: every measured fact that feeds a gate (or the Result) must be
    # finite. Individual denominators are guarded for ==0, but a SUBNORMAL rim/depth (e.g. ~1e-309
    # prices that still pass bars_finite_valid) against a finite close/high overflows a ratio to
    # ±inf. An inf verdict-input would (a) leak a non-finite value into the Result (no-NaN/inf
    # contract) and (b) silently flip a gate (``inf > thr`` / ``-inf < thr``), fabricating a verdict.
    # Treat any non-finite fact as un-analyzable → honest-None, never a fabricated pattern (Codex
    # MAJOR 2026-06-14). ---
    if not all(
        math.isfinite(v)
        for v in (
            depth_pct, curvature_norm, curvature_vs_depth,
            left_slope, mid_slope, right_slope,
            mid_swing_vs_depth, right_recovery_frac, rim_distance,
        )
    ):
        return None

    # --- structural verdict ---
    reasons: list[str] = []
    if left_slope > p.max_left_slope_norm:
        reasons.append("left_not_declining")
    if right_slope < p.min_right_slope_norm:
        reasons.append("right_not_rising")
    if abs(mid_slope) > p.max_mid_abs_slope_norm:
        reasons.append("middle_not_flat")  # a steep mid section = a V / trend, not a saucer floor
    if curvature_norm < p.min_curvature_norm:
        reasons.append("not_convex")       # too flat / concave = a drift or a dome, not a bowl
    if curvature_vs_depth > p.max_curvature_vs_depth:
        reasons.append("bend_too_concentrated")  # curvature crammed into shoulders = a step/V-trough
    if mid_swing_vs_depth > p.max_mid_swing_vs_depth:
        reasons.append("v_shaped_middle")  # large mid swing relative to depth = a sharp V
    if not (p.min_depth_pct <= depth_pct <= p.max_depth_pct):
        reasons.append("depth_out_of_range")
    if p.require_right_recovers and right_recovery_frac < p.min_right_recovery_frac:
        reasons.append("right_not_recovered")  # right side never climbed back toward the rim
    is_rounding_bottom = not reasons

    # --- breakout / state (rim reclaim) ---
    broken_out = close > left_rim * (1.0 + p.breakout_confirm_pct)
    if broken_out:
        state: RoundingBottomState = "broken_out"
    elif rim_distance <= p.rim_proximity_pct:
        state = "near_rim"
    else:
        state = "forming"
    near_rim = state == "near_rim"

    return RoundingBottomResult(
        is_rounding_bottom=is_rounding_bottom,
        near_rim=near_rim,
        broken_out=broken_out,
        state=state,
        left_rim=left_rim,
        saucer_low=saucer_low,
        rim_distance_pct=rim_distance,
        depth_pct=depth_pct,
        curvature_norm=curvature_norm,
        curvature_vs_depth=curvature_vs_depth,
        left_slope_norm=left_slope,
        mid_slope_norm=mid_slope,
        right_slope_norm=right_slope,
        mid_swing_vs_depth=mid_swing_vs_depth,
        right_recovery_frac=right_recovery_frac,
        turnover_krw=turnover_krw,
        base_length_bars=n,
        reasons=reasons,
    )
