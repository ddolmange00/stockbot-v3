"""Causal ATR-normalized zigzag swing detection — the shared SSOT for chart-pattern detectors.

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

Pure, duck-typed over a daily-bar sequence (``.high/.low/.close`` …). No I/O.
"""
from __future__ import annotations

from collections.abc import Sequence
from dataclasses import dataclass
from typing import Literal

from engine.shared.indicators.daily_indicators import wilder_atr
from v3_discord.scanner.specialists._util import DailyBarLike

__all__ = ["Swing", "SwingParams", "contraction_depths", "detect_swings", "reversal_threshold"]


@dataclass(frozen=True)
class Swing:
    """A confirmed zigzag pivot. ``kind`` 'H' (swing high) or 'L' (swing low). ``price`` is the
    high/low extreme of the leg; ``idx`` is the bar index of that extreme within the input slice."""

    idx: int
    kind: Literal["H", "L"]
    price: float


@dataclass(frozen=True)
class SwingParams:
    """Zigzag thresholds. Defaults match the VCP detector's swing settings (calibration starting
    points). reversal = max(min_pct, atr_mult * trailing ATR%); a leg must span >= min_leg_bars."""

    atr_period: int = 14
    reversal_min_pct: float = 0.04
    reversal_atr_mult: float = 2.0
    min_leg_bars: int = 3


def reversal_threshold(bars: Sequence[DailyBarLike], i: int, p: SwingParams) -> float:
    """Reversal fraction required to confirm a swing AT bar i — causal: ATR uses only bars[:i+1].
    Falls back to the floor pct when ATR is not yet computable."""
    atr = wilder_atr(bars[: i + 1], p.atr_period)
    close = bars[i].close
    if atr is None or close <= 0:
        return p.reversal_min_pct
    return max(p.reversal_min_pct, p.reversal_atr_mult * (atr / close))


def detect_swings(bars: Sequence[DailyBarLike], p: SwingParams | None = None) -> list[Swing]:
    """Causal zigzag. Direction transitions on CLOSE crossing the reversal threshold away from the
    running extreme; the confirmed swing PRICE is the high/low extreme of that leg. Only CONFIRMED
    swings are returned (the trailing active leg is excluded — look-ahead-safe)."""
    params = p or SwingParams()
    n = len(bars)
    if n < 2:
        return []
    swings: list[Swing] = []
    direction: Literal[None, "up", "down"] = None
    ext_high, ext_high_idx = bars[0].high, 0
    ext_low, ext_low_idx = bars[0].low, 0

    for i in range(1, n):
        th = reversal_threshold(bars, i, params)
        b = bars[i]
        if direction in (None, "up") and b.high >= ext_high:
            ext_high, ext_high_idx = b.high, i
        if direction in (None, "down") and b.low <= ext_low:
            ext_low, ext_low_idx = b.low, i

        # reversal DOWN -> confirm a swing HIGH
        if (
            direction in (None, "up")
            and b.close <= ext_high * (1.0 - th)
            and (i - ext_high_idx) >= params.min_leg_bars
        ):
            swings.append(Swing(ext_high_idx, "H", ext_high))
            direction = "down"
            ext_low, ext_low_idx = b.low, i
            continue
        # reversal UP -> confirm a swing LOW
        if (
            direction in (None, "down")
            and b.close >= ext_low * (1.0 + th)
            and (i - ext_low_idx) >= params.min_leg_bars
        ):
            swings.append(Swing(ext_low_idx, "L", ext_low))
            direction = "up"
            ext_high, ext_high_idx = b.high, i
            continue

    return swings


def contraction_depths(swings: Sequence[Swing]) -> list[float]:
    """Pullback depths (H -> following L): (H - L) / H, chronological (recent last)."""
    depths: list[float] = []
    for j in range(len(swings) - 1):
        a, b = swings[j], swings[j + 1]
        if a.kind == "H" and b.kind == "L" and a.price > 0:
            depths.append((a.price - b.price) / a.price)
    return depths
