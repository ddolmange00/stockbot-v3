"""Compatibility surface for the shared causal zigzag detector.

WHY: every price-structure chart pattern (double bottom, head-and-shoulders, triangle, flag,
wedge, rectangle, channel …) is defined as a sequence of confirmed swing HIGHs and LOWs. This
module is the ONE causal, look-ahead-safe swing detector they all reuse (extracted from the VCP
detector, which is now a consumer — no duplicate swing logic, 원칙 D).

LOOK-AHEAD SAFETY (the load-bearing property):
  - A swing is confirmed only AFTER price reverses past an ATR-scaled threshold away from the
    running extreme, and the threshold's ATR uses only bars[:i+1] (causal).
  - The trailing ACTIVE leg is never emitted as a swing — it would otherwise be a future-confirmed
    pivot. So the most recent confirmed swing is always in the past; the latest bar is used only by
    the caller for breakout/proximity, never to fabricate a pivot.
  - completed daily bars only (caller drops today's partial bar).

The implementation moved to :mod:`trade.shared.quant.swings` so the isolated US layer can consume
the same pure detector without importing the KR ``trade.levels`` layer. Existing KR imports remain
valid through these re-exports.
"""
from __future__ import annotations

from trade.shared.quant.swings import (
    Swing,
    SwingParams,
    _trailing_vol_strength,
    contraction_depths,
    detect_swings,
    reversal_threshold,
)

__all__ = [
    "Swing",
    "SwingParams",
    "_trailing_vol_strength",
    "contraction_depths",
    "detect_swings",
    "reversal_threshold",
]
