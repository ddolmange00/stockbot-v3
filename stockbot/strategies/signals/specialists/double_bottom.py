"""Pure Double-Bottom (W) detector over daily bars — bullish reversal setup.

HIGH-RECALL setup detector for the scanner funnel: surfaces a stock that has carved a "W" — two
similar lows (L1, L2) separated by an intervening rally to a high (H, the neckline). The pattern is
CONFIRMED (a bullish reversal) only once the latest completed close breaks back above the neckline.
It does NOT issue an entry — that is the trader activation layer's job (책임경계 A). Pure function,
duck-typed over a daily-bar sequence (``.date/.open/.high/.low/.close/.volume``), no I/O.

STRUCTURE (the classic W shape):
  prior downtrend → first low L1 → rebound to neckline high H → second low L2 (~level with L1) →
  recovery; breakout = latest close > H * (1 + confirm_pct). invalidation = a close below L2.

ANTI-OVERFIT / ANTI-LOOK-AHEAD (VCP / cup-handle 동형 규율):
  - ALL thresholds are :class:`DoubleBottomParams` (no magic numbers baked in; final weight/cutoffs
    are calibrated downstream against the forward-verdict tracker, 원칙 G).
  - the W is read from CONFIRMED swings via the shared causal zigzag (:mod:`._swings`) — those swings
    are confirmed only AFTER price has reversed past an ATR-scaled threshold using bars[:i+1] (causal).
    The trailing ACTIVE leg is never a swing, so the L-H-L structure is entirely in the PAST. The only
    "now" inputs are the latest close (neckline-break / proximity) and the latest low (invalidation) —
    never used to fabricate a pivot.
  - completed daily bars only (caller drops today's partial bar; documented contract).
  - returns ``None`` ONLY for invalid/insufficient data (corrupt bar, too few bars, no L-H-L swing
    structure) — never a fabricated pattern. An analyzable series that simply is NOT a W returns
    ``DoubleBottomResult(is_double_bottom=False, ...)`` with the measured facts so rejects calibrate.

key levels (DETECTED only): resistance = neckline H (the breakout reference); support = min(L1, L2)
(where the double bottom held — the invalidation reference). Direction: BULLISH (reversal off lows).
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

DoubleBottomState = Literal["forming", "near_neckline", "confirmed"]


@dataclass(frozen=True)
class DoubleBottomParams:
    """Detector thresholds. Defaults are CALIBRATION STARTING POINTS (classic W convention), NOT
    tuned cutoffs — the forward-verdict tracker recalibrates."""

    min_bars: int = 60               # enough history for a prior trend + a two-bottom structure
    base_window: int = 130           # fixed trailing window the W is read from (~6 months)

    # causal zigzag (mapped onto SwingParams)
    atr_period: int = 14
    reversal_min_pct: float = 0.04   # floor reversal to confirm a swing
    reversal_atr_mult: float = 2.0   # reversal = max(min_pct, atr_mult * trailing ATR%)
    min_leg_bars: int = 3            # a leg must span >= this many bars to confirm

    # W geometry
    level_tol: float = 0.04          # |L2 - L1| / L1 <= this (the two lows are ~level)
    min_mid_rally_pct: float = 0.08  # the intervening high must rally >= this above the higher low
    max_mid_rally_pct: float = 0.50  # too tall a "neckline" is not a W (a separate up-leg)

    # prior-downtrend fact (a FACT contributing to the verdict, measured into L1)
    require_prior_downtrend: bool = True
    min_prior_drop_pct: float = 0.08  # drop from the pre-L1 swing high down into L1

    # neckline break / proximity (state split, not all hard gates)
    confirm_pct: float = 0.0         # latest close must exceed neckline * (1 + this) to confirm
    neckline_proximity_pct: float = 0.08  # close within this of the neckline = near_neckline

    def __post_init__(self) -> None:
        """Fail-closed on degenerate params (Codex MAJOR): a NaN/inf threshold would silently bypass a
        gate (``x > nan`` is always False) and an empty base window would crash ``min()``/``max()``.
        Validate at construction so a misconfiguration is a loud error, never a fabricated pattern."""
        if self.min_bars < 1 or self.base_window < 1:
            raise ValueError("min_bars and base_window must be >= 1")
        if self.atr_period < 1 or self.min_leg_bars < 1:
            raise ValueError("atr_period and min_leg_bars must be >= 1")
        finite_fields = (
            self.reversal_min_pct, self.reversal_atr_mult, self.level_tol,
            self.min_mid_rally_pct, self.max_mid_rally_pct, self.min_prior_drop_pct,
            self.confirm_pct, self.neckline_proximity_pct,
        )
        if not all(math.isfinite(v) for v in finite_fields):
            raise ValueError("all threshold params must be finite")
        if self.min_mid_rally_pct > self.max_mid_rally_pct:
            raise ValueError("min_mid_rally_pct must be <= max_mid_rally_pct")


@dataclass(frozen=True)
class DoubleBottomResult:
    """Measured double-bottom facts + the structural verdict. ``is_double_bottom`` is the CONFIRMED
    bullish reversal (W structure AND a neckline break); ``near_neckline`` / ``state`` are separate so
    a high-recall scanner can surface a still-forming W and let activation watch the breakout."""

    is_double_bottom: bool           # confirmed: valid W structure AND latest close > neckline
    near_neckline: bool
    state: DoubleBottomState

    neckline_price: float            # H = breakout reference (resistance)
    neckline_distance_pct: float     # (neckline - close) / neckline ; <0 means already above
    support_price: float             # min(L1, L2) = invalidation reference (support)
    first_low: float
    second_low: float
    lows_diff_pct: float             # |L2 - L1| / L1
    mid_rally_pct: float             # (H - max(L1, L2)) / max(L1, L2)

    prior_high: float                # the swing high preceding L1 (downtrend start), -1 if none
    prior_drop_pct: float            # (prior_high - L1) / prior_high ; -1 if no prior high

    base_low: float
    base_high: float
    base_length_bars: int

    structure_ok: bool               # the W structure is valid (independent of the breakout)
    invalidated: bool                # latest low closed below the second low (W broke down)

    reasons: list[str] = field(default_factory=list)  # why is_double_bottom is False (calibration aid)


def _swing_params(p: DoubleBottomParams) -> SwingParams:
    return SwingParams(
        atr_period=p.atr_period,
        reversal_min_pct=p.reversal_min_pct,
        reversal_atr_mult=p.reversal_atr_mult,
        min_leg_bars=p.min_leg_bars,
    )


def _last_lhl(swings: Sequence[Swing]) -> tuple[int, Swing, Swing, Swing] | None:
    """The most recent confirmed (L, H, L) triple, returned with the index of the first L.

    Scans from the end so the W is the latest one in the base (the trailing active leg is already
    excluded by detect_swings, so all three are confirmed past pivots — look-ahead-safe)."""
    for i in range(len(swings) - 3, -1, -1):
        a, b, c = swings[i], swings[i + 1], swings[i + 2]
        if a.kind == "L" and b.kind == "H" and c.kind == "L":
            return i, a, b, c
    return None


def detect_double_bottom(
    bars: Sequence[DailyBarLike], params: DoubleBottomParams | None = None
) -> DoubleBottomResult | None:
    """Detect a double-bottom (W) over COMPLETED daily ``bars`` (chronological, oldest first).

    Returns ``None`` for invalid/insufficient data or when no L-H-L swing structure exists (no W to
    evaluate). Otherwise a :class:`DoubleBottomResult` whose ``is_double_bottom`` is the CONFIRMED
    bullish-reversal verdict and whose facts feed downstream ranking/calibration. See the module
    docstring for the anti-overfit / anti-look-ahead contract.
    """
    p = params or DoubleBottomParams()
    if len(bars) < p.min_bars or not bars_finite_valid(bars):
        return None

    base = list(bars[-p.base_window:]) if len(bars) >= p.base_window else list(bars)
    base_low = min(b.low for b in base)
    base_high = max(b.high for b in base)
    close = base[-1].close
    latest_low = base[-1].low

    swings = detect_swings(base[:-1], _swing_params(p))  # exclude latest bar from pivot confirmation (look-ahead: the last bar must only drive breakout/proximity, not confirm a structural swing — Codex)
    lhl = _last_lhl(swings)
    if lhl is None:
        # no two-bottom structure to evaluate -> honest-None (nothing to measure, not a fabricated
        # "not a W"). The scanner only learns from series that actually contain a candidate W.
        return None
    low1_idx, low1, high, low2 = lhl
    l1, h, l2 = low1.price, high.price, low2.price

    # higher of the two lows is the conservative base for the rally/level measures
    higher_low = max(l1, l2)
    lows_diff = abs(l2 - l1) / l1 if l1 > 0 else math.inf
    mid_rally = (h - higher_low) / higher_low if higher_low > 0 else 0.0
    support_price = min(l1, l2)

    # prior downtrend into L1: the most recent confirmed swing HIGH *before* L1 (if any)
    prior_high = -1.0
    prior_drop = -1.0
    for s in reversed(swings[:low1_idx]):
        if s.kind == "H":
            prior_high = s.price
            prior_drop = (prior_high - l1) / prior_high if prior_high > 0 else -1.0
            break

    # neckline = the intervening high H (breakout reference / resistance)
    neckline = h
    neckline_distance = (neckline - close) / neckline if neckline > 0 else 0.0

    # invalidation: the latest completed bar's low closed below the second bottom -> the W broke down
    invalidated = latest_low < l2

    # --- structural verdict (the W geometry, independent of the breakout) ---
    reasons: list[str] = []
    if lows_diff > p.level_tol:
        reasons.append("lows_not_level")
    if mid_rally < p.min_mid_rally_pct:
        reasons.append("mid_rally_too_shallow")
    if mid_rally > p.max_mid_rally_pct:
        reasons.append("mid_rally_too_tall")
    if p.require_prior_downtrend and prior_drop < p.min_prior_drop_pct:
        # no measurable prior decline into the first bottom -> not a reversal off a downtrend
        reasons.append("no_prior_downtrend")
    if invalidated:
        reasons.append("invalidated_below_second_low")
    structure_ok = not reasons

    # --- breakout / state ---
    confirmed_break = structure_ok and close > neckline * (1.0 + p.confirm_pct)
    if confirmed_break:
        state: DoubleBottomState = "confirmed"
    elif close >= neckline * (1.0 + p.confirm_pct):
        # already above the neckline but the structure is invalid -> not a confirmed reversal
        state = "near_neckline"
    elif neckline_distance <= p.neckline_proximity_pct:
        state = "near_neckline"
    else:
        state = "forming"
    near_neckline = state == "near_neckline"

    if not confirmed_break and "neckline_not_broken" not in reasons:
        reasons.append("neckline_not_broken")
    is_double_bottom = confirmed_break

    return DoubleBottomResult(
        is_double_bottom=is_double_bottom,
        near_neckline=near_neckline,
        state=state,
        neckline_price=neckline,
        neckline_distance_pct=neckline_distance,
        support_price=support_price,
        first_low=l1,
        second_low=l2,
        lows_diff_pct=lows_diff if math.isfinite(lows_diff) else -1.0,
        mid_rally_pct=mid_rally,
        prior_high=prior_high,
        prior_drop_pct=prior_drop,
        base_low=base_low,
        base_high=base_high,
        base_length_bars=len(base),
        structure_ok=structure_ok,
        invalidated=invalidated,
        reasons=reasons,
    )
