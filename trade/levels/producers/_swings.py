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

import math
from collections.abc import Sequence
from dataclasses import dataclass
from typing import Literal

from trade.shared.indicators.daily_indicators import wilder_atr
from trade.strategy.signals.specialists._util import DailyBarLike

__all__ = ["Swing", "SwingParams", "contraction_depths", "detect_swings", "reversal_threshold"]


@dataclass(frozen=True)
class Swing:
    """A confirmed zigzag pivot. ``kind`` 'H' (swing high) or 'L' (swing low). ``price`` is the
    high/low extreme of the leg; ``idx`` is the bar index of that extreme within the input slice.

    ``vol_strength`` (A3-① schema·P8): the pivot bar's volume relative to its trailing baseline
    (= pivot volume / mean of the prior 20 bars' volume, exclusive of the pivot — standard RVOL).
    Only populated when ``detect_swings`` is given a parallel ``volumes`` sequence; ``None`` means
    "not measured" (default) — a pivot with ``None`` here is byte-identical to a pre-A3 Swing, so
    every existing caller is unaffected. This is metadata only; it does NOT gate swing detection or
    feed any weight (the "거래량 임계 피벗 게이트" / weight-boost coefficient is deferred to S3 with
    a measured prior — 자의적 placeholder 금지). look-ahead-safe: uses only bars up to the pivot."""

    idx: int
    kind: Literal["H", "L"]
    price: float
    vol_strength: float | None = None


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


def _trailing_vol_strength(volumes: Sequence[float], idx: int) -> float | None:
    """Pivot bar volume / mean of the prior 20 bars' volume (standard RVOL·look-ahead-safe).

    Baseline = the up-to-20 completed bars STRICTLY BEFORE the pivot (never bars after ``idx``), so
    the ratio measures the pivot's relative-volume spike against its recent history. honest-None
    (원칙 A·날조 0): no prior window (idx==0), a non-finite/absent pivot volume, no finite baseline
    bar, or a non-positive baseline mean → None. Never fabricates."""
    if not (0 <= idx < len(volumes)):
        return None
    pv = volumes[idx]
    if isinstance(pv, bool) or not isinstance(pv, (int, float)) or not math.isfinite(pv):
        return None
    window = [
        v for v in volumes[max(0, idx - 20):idx]
        if not isinstance(v, bool) and isinstance(v, (int, float)) and math.isfinite(v)
    ]
    if not window:
        return None
    mean = math.fsum(window) / len(window)
    if mean <= 0:
        return None
    return float(pv) / mean


def detect_swings(
    bars: Sequence[DailyBarLike],
    p: SwingParams | None = None,
    *,
    volumes: Sequence[float] | None = None,
) -> list[Swing]:
    """Causal zigzag. Direction transitions on CLOSE crossing the reversal threshold away from the
    running extreme; the confirmed swing PRICE is the high/low extreme of that leg. Only CONFIRMED
    swings are returned (the trailing active leg is excluded — look-ahead-safe).

    ``volumes`` (optional·A3-① P8): a per-bar volume sequence parallel to ``bars`` (same indexing).
    When given, each confirmed pivot gets ``vol_strength`` = pivot volume / trailing-20 mean (see
    ``_trailing_vol_strength``); when ``None`` (default) every ``vol_strength`` stays ``None`` and
    the returned swings are byte-identical to the pre-A3 behaviour. Volume never affects detection —
    it is attached metadata only."""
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
            vs = _trailing_vol_strength(volumes, ext_high_idx) if volumes is not None else None
            swings.append(Swing(ext_high_idx, "H", ext_high, vol_strength=vs))
            direction = "down"
            ext_low, ext_low_idx = b.low, i
            continue
        # reversal UP -> confirm a swing LOW
        if (
            direction in (None, "down")
            and b.close >= ext_low * (1.0 + th)
            and (i - ext_low_idx) >= params.min_leg_bars
        ):
            vs = _trailing_vol_strength(volumes, ext_low_idx) if volumes is not None else None
            swings.append(Swing(ext_low_idx, "L", ext_low, vol_strength=vs))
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
