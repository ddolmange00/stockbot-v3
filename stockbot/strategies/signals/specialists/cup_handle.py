"""Pure Cup-and-Handle (O'Neil) detector over daily bars.

HIGH-RECALL setup detector for the scanner funnel: surfaces a stock that has formed a rounded
"cup" base and a shallow "handle" near the right rim, sitting below a breakout pivot. It does NOT
confirm the breakout - that is the trader activation layer's job (책임경계 A). Pure function,
duck-typed over a daily-bar sequence (``.date/.open/.high/.low/.close/.volume``), no I/O.

STRUCTURE (the classic O'Neil shape):
  left rim → rounded cup bottom (U-shaped, not a sharp V) → right rim (~symmetric to the left rim)
  → handle (a shallow pullback in the upper part of the cup) → pivot = handle/right-rim high.

ANTI-OVERFIT / ANTI-LOOK-AHEAD (VCP detector 동형 규율):
  - ALL thresholds are :class:`CupHandleParams` (no magic numbers baked in; final weight/cutoffs
    are calibrated downstream against the forward-verdict tracker, 원칙 G).
  - completed daily bars only (caller drops today's partial bar). Structure is read from a FIXED
    trailing window - never search windows for the prettiest cup. The window is PAST data; using
    argmax/argmin WITHIN it is not look-ahead (no future bar is consulted). The only "now" input is
    the latest close, used for pivot proximity.
  - returns ``None`` ONLY for invalid/insufficient data (corrupt bar, too few bars, degenerate
    geometry) - never a fabricated pattern. An analyzable non-pattern returns
    ``CupHandleResult(is_cup_handle=False, ...)`` with the measured facts so rejects also calibrate.

key levels (DETECTED only): resistance = pivot (handle/right-rim high, the breakout reference);
support = handle low (where the shallow handle pullback held).
"""
from __future__ import annotations

import math
from collections.abc import Sequence
from dataclasses import dataclass, field

from stockbot.strategies.signals.specialists._util import DailyBarLike, bars_finite_valid, sma


@dataclass(frozen=True)
class CupHandleParams:
    """Detector thresholds. Defaults are CALIBRATION STARTING POINTS (O'Neil convention), NOT tuned
    cutoffs - the forward-verdict tracker recalibrates."""

    min_bars: int = 151                # >= ma_slow+1 so the stage-2 MA filter is real (the
                                       #   structure is read from the last base_window bars; the MAs
                                       #   are computed over the FULL series, so enough bars are
                                       #   required for ma_slow to exist - else detect returns None)
    base_window: int = 150             # fixed trailing window the structure is read from (~7mo)
    ma_fast: int = 50
    ma_slow: int = 150                 # stage-2 long-trend filter, sized to the base window

    # cup geometry
    left_region_frac: float = 0.34     # left rim is the high within the first this-fraction
    min_handle_bars: int = 3           # reserve at least this many bars on the right for a handle
    min_cup_bars: int = 15             # cup must span enough bars (rounded U, not a sharp V)
    min_cup_depth_pct: float = 0.12    # O'Neil: ~12-35% deep
    max_cup_depth_pct: float = 0.50    # too deep = a failed/broken base, not a cup
    rim_symmetry_tol: float = 0.12     # |right_rim - left_rim| / left_rim (rims ~level)

    # handle geometry
    max_handle_depth_pct: float = 0.15           # handle pullback is shallow
    max_handle_vs_cup_ratio: float = 0.5         # handle depth <= cup depth * this (O'Neil ~1/3-1/2)
    handle_min_low_frac: float = 0.5             # handle low sits in the UPPER half of the cup

    # pivot proximity (a FACT + state split, not a hard gate)
    pivot_proximity_pct: float = 0.08


@dataclass(frozen=True)
class CupHandleResult:
    """Measured cup-and-handle facts + the structural verdict. ``is_cup_handle`` is the STRUCTURE
    only; ``near_pivot`` is separate so a high-recall scanner can surface a base still below pivot
    and let activation watch the breakout."""

    is_cup_handle: bool
    near_pivot: bool

    pivot_price: float                 # handle/right-rim high = breakout reference (resistance)
    pivot_distance_pct: float          # (pivot - close) / pivot ; <0 means already above pivot
    left_rim: float
    right_rim: float
    cup_low: float
    cup_depth_pct: float
    rim_symmetry_pct: float
    cup_bars: int

    handle_low: float
    handle_depth_pct: float
    handle_low_frac_in_cup: float      # where the handle low sits in the cup [0=low,1=rim]
    handle_bars: int

    ma_fast: float
    ma_slow: float

    reasons: list[str] = field(default_factory=list)  # why is_cup_handle is False (calibration aid)


def _argmax_high(bars: Sequence[DailyBarLike]) -> int:
    best, bi = -math.inf, 0
    for i, b in enumerate(bars):
        if b.high > best:
            best, bi = b.high, i
    return bi


def _argmin_low(bars: Sequence[DailyBarLike]) -> int:
    best, bi = math.inf, 0
    for i, b in enumerate(bars):
        if b.low < best:
            best, bi = b.low, i
    return bi


def detect_cup_handle(
    bars: Sequence[DailyBarLike], params: CupHandleParams | None = None
) -> CupHandleResult | None:
    """Detect a cup-and-handle base over COMPLETED daily ``bars`` (chronological, oldest first).

    Returns ``None`` for invalid/insufficient data; otherwise a :class:`CupHandleResult` whose
    ``is_cup_handle`` is the structural verdict and whose facts feed downstream ranking/calibration.
    """
    p = params or CupHandleParams()
    if len(bars) < p.min_bars or not bars_finite_valid(bars):
        return None

    base = list(bars[-p.base_window:]) if len(bars) >= p.base_window else list(bars)
    n = len(base)
    # base length is bounded by base_window (the structure window), which is independent of min_bars
    # (the latter gates the FULL series so the MAs exist). This is a SANITY floor for the geometry to
    # be computable — it must NOT depend on min_cup_bars (a tunable reason threshold; gating on it
    # would turn "cup too short" into a silent None instead of an analyzable EVALUATED_FALSE).
    if n < p.min_handle_bars + 6:
        return None
    close = base[-1].close

    closes = [b.close for b in bars]
    ma_fast = sma(closes, p.ma_fast)
    ma_slow = sma(closes, p.ma_slow)
    if ma_fast is None or ma_slow is None:
        return None

    # --- left rim: highest high in the left region ---
    left_end = max(1, int(n * p.left_region_frac))
    left_rim_idx = _argmax_high(base[:left_end])
    left_rim = base[left_rim_idx].high

    # --- cup low: lowest low between the left rim and the reserved handle window on the right ---
    cup_search_end = n - p.min_handle_bars
    if cup_search_end <= left_rim_idx + 1:
        return None  # not enough room for a cup + handle
    cup_low_idx = left_rim_idx + 1 + _argmin_low(base[left_rim_idx + 1: cup_search_end])
    cup_low = base[cup_low_idx].low

    # --- right rim: highest high after the cup low (recovery), leaving room for a handle ---
    right_search = base[cup_low_idx + 1: n - 1] if cup_low_idx + 1 < n - 1 else base[cup_low_idx + 1:]
    if not right_search:
        return None
    right_rim_idx = cup_low_idx + 1 + _argmax_high(right_search)
    right_rim = base[right_rim_idx].high

    # --- handle: the pullback after the right rim ---
    handle_region = base[right_rim_idx + 1:]
    if len(handle_region) < 1:
        return None
    handle_low = min(b.low for b in handle_region)
    handle_bars = len(handle_region)

    # --- measured facts ---
    # pivot = breakout reference = the highest high of right rim + handle. handle_depth is measured
    # against the PIVOT (not just right_rim): if the latest bar prints a big upper wick that lifts the
    # pivot, that same wick must deepen the measured handle pullback (Codex MAJOR) — else a failed
    # wick bar masquerades as a shallow handle.
    pivot_price = max(right_rim, max(b.high for b in handle_region))
    rim_ref = (left_rim + right_rim) / 2.0
    cup_depth = (rim_ref - cup_low) / rim_ref if rim_ref > 0 else 0.0
    rim_symmetry = abs(right_rim - left_rim) / left_rim if left_rim > 0 else math.inf
    handle_depth = (pivot_price - handle_low) / pivot_price if pivot_price > 0 else math.inf
    cup_span = (rim_ref - cup_low)
    handle_low_frac = (handle_low - cup_low) / cup_span if cup_span > 0 else 0.0
    cup_bars = right_rim_idx - left_rim_idx

    pivot_distance = (pivot_price - close) / pivot_price if pivot_price > 0 else 0.0

    # --- structural verdict ---
    reasons: list[str] = []
    if not (close > ma_fast > ma_slow):
        reasons.append("not_stage2")
    if cup_bars < p.min_cup_bars:
        reasons.append("cup_too_short")  # a sharp V, not a rounded cup
    if handle_bars < p.min_handle_bars:
        reasons.append("handle_too_short")  # a 1-2 bar "handle" is noise, not a handle (Codex MAJOR)
    if not (p.min_cup_depth_pct <= cup_depth <= p.max_cup_depth_pct):
        reasons.append("cup_depth_out_of_range")
    if rim_symmetry > p.rim_symmetry_tol:
        reasons.append("rims_not_symmetric")
    if handle_depth > p.max_handle_depth_pct:
        reasons.append("handle_too_deep")
    if cup_depth > 0 and handle_depth > cup_depth * p.max_handle_vs_cup_ratio:
        reasons.append("handle_deep_vs_cup")
    if handle_low_frac < p.handle_min_low_frac:
        reasons.append("handle_in_lower_half")
    is_cup_handle = not reasons

    near_pivot = close < pivot_price and pivot_distance <= p.pivot_proximity_pct

    return CupHandleResult(
        is_cup_handle=is_cup_handle,
        near_pivot=near_pivot,
        pivot_price=pivot_price,
        pivot_distance_pct=pivot_distance,
        left_rim=left_rim,
        right_rim=right_rim,
        cup_low=cup_low,
        cup_depth_pct=cup_depth,
        rim_symmetry_pct=rim_symmetry if math.isfinite(rim_symmetry) else -1.0,
        cup_bars=cup_bars,
        handle_low=handle_low,
        handle_depth_pct=handle_depth if math.isfinite(handle_depth) else -1.0,
        handle_low_frac_in_cup=handle_low_frac,
        handle_bars=handle_bars,
        ma_fast=ma_fast,
        ma_slow=ma_slow,
        reasons=reasons,
    )
