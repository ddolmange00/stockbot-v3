"""Causal ATR-normalized zigzag swing detection shared by KR and US consumers.

The detector is deliberately in the base kernel: it is pure over completed daily bars and contains
no market-specific price grid, provider, or strategy dependency. A swing is emitted only after a
causal reversal confirms it; the trailing active leg is never exposed as a pivot.
"""
from __future__ import annotations

import math
from collections.abc import Sequence
from dataclasses import dataclass
from typing import Literal, Protocol

from stockbot.market_data.indicators.daily_indicators import wilder_atr, wilder_atr_prefixes


class SwingBarLike(Protocol):
    high: float
    low: float
    close: float


@dataclass(frozen=True)
class Swing:
    """One confirmed zigzag pivot and its optional pivot-volume strength."""

    idx: int
    kind: Literal["H", "L"]
    price: float
    vol_strength: float | None = None


@dataclass(frozen=True)
class SwingParams:
    """Zigzag thresholds; defaults preserve the original VCP-derived detector contract."""

    atr_period: int = 14
    reversal_min_pct: float = 0.04
    reversal_atr_mult: float = 2.0
    min_leg_bars: int = 3


def reversal_threshold(
    bars: Sequence[SwingBarLike], index: int, params: SwingParams
) -> float:
    """Causal reversal fraction at ``index``; ATR uses only ``bars[:index+1]``."""
    return _threshold_from_atr(
        wilder_atr(bars[: index + 1], params.atr_period), bars[index].close, params
    )


def _threshold_from_atr(atr: float | None, close: float, params: SwingParams) -> float:
    if atr is None or close <= 0:
        return params.reversal_min_pct
    return max(params.reversal_min_pct, params.reversal_atr_mult * (atr / close))


def _trailing_vol_strength(volumes: Sequence[float], index: int) -> float | None:
    """Pivot volume divided by the finite positive trailing-20 mean, exclusive of the pivot."""
    if not 0 <= index < len(volumes):
        return None
    pivot = volumes[index]
    if (
        isinstance(pivot, bool)
        or not isinstance(pivot, (int, float))
        or not math.isfinite(pivot)
    ):
        return None
    window = [
        value
        for value in volumes[max(0, index - 20) : index]
        if not isinstance(value, bool)
        and isinstance(value, (int, float))
        and math.isfinite(value)
    ]
    if not window:
        return None
    mean = math.fsum(window) / len(window)
    return None if mean <= 0 else float(pivot) / mean


def detect_swings(
    bars: Sequence[SwingBarLike],
    params: SwingParams | None = None,
    *,
    volumes: Sequence[float] | None = None,
) -> list[Swing]:
    """Return only confirmed HIGH/LOW pivots; the unconfirmed active leg is omitted."""
    resolved = params or SwingParams()
    if len(bars) < 2:
        return []
    swings: list[Swing] = []
    direction: Literal[None, "up", "down"] = None
    extreme_high, extreme_high_index = bars[0].high, 0
    extreme_low, extreme_low_index = bars[0].low, 0

    # reversal_threshold(bars, index) for every index, from one ATR pass (each prefix ATR is the
    # same value wilder_atr gives that prefix — the per-index recomputation was quadratic).
    atrs = wilder_atr_prefixes(bars, resolved.atr_period)
    for index in range(1, len(bars)):
        threshold = _threshold_from_atr(atrs[index], bars[index].close, resolved)
        bar = bars[index]
        if direction in (None, "up") and bar.high >= extreme_high:
            extreme_high, extreme_high_index = bar.high, index
        if direction in (None, "down") and bar.low <= extreme_low:
            extreme_low, extreme_low_index = bar.low, index

        if (
            direction in (None, "up")
            and bar.close <= extreme_high * (1.0 - threshold)
            and index - extreme_high_index >= resolved.min_leg_bars
        ):
            strength = (
                _trailing_vol_strength(volumes, extreme_high_index)
                if volumes is not None
                else None
            )
            swings.append(Swing(extreme_high_index, "H", extreme_high, strength))
            direction = "down"
            extreme_low, extreme_low_index = bar.low, index
            continue
        if (
            direction in (None, "down")
            and bar.close >= extreme_low * (1.0 + threshold)
            and index - extreme_low_index >= resolved.min_leg_bars
        ):
            strength = (
                _trailing_vol_strength(volumes, extreme_low_index)
                if volumes is not None
                else None
            )
            swings.append(Swing(extreme_low_index, "L", extreme_low, strength))
            direction = "up"
            extreme_high, extreme_high_index = bar.high, index
            continue
    return swings


def nearest_swing_levels(
    bars: Sequence[SwingBarLike], price: float
) -> tuple[float | None, float | None]:
    """Nearest confirmed swing low below and swing high above ``price``."""
    swings = detect_swings(bars)
    below = [swing.price for swing in swings if swing.kind == "L" and swing.price < price]
    above = [swing.price for swing in swings if swing.kind == "H" and swing.price > price]
    return (max(below) if below else None, min(above) if above else None)


def contraction_depths(swings: Sequence[Swing]) -> list[float]:
    """Chronological H→following-L pullback depths."""
    depths: list[float] = []
    for index in range(len(swings) - 1):
        high, low = swings[index], swings[index + 1]
        if high.kind == "H" and low.kind == "L" and high.price > 0:
            depths.append((high.price - low.price) / high.price)
    return depths


__all__ = [
    "Swing",
    "SwingBarLike",
    "SwingParams",
    "contraction_depths",
    "detect_swings",
    "nearest_swing_levels",
    "reversal_threshold",
]
