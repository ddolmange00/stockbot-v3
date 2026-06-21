"""Shared pure helpers for archetype specialist detectors (no I/O)."""
from __future__ import annotations

import math
from collections.abc import Sequence
from typing import Protocol


class DailyBarLike(Protocol):
    """Structural type: a completed daily bar with finite OHLC + volume + a date."""

    date: str
    open: float
    high: float
    low: float
    close: float
    volume: float


def bars_finite_valid(bars: Sequence[DailyBarLike]) -> bool:
    """True only if every bar has finite, positive OHLC, non-negative volume, and a
    coherent high/low/close (high >= low, high >= close >= low). A corrupt bar must
    make a detector return None, never a fabricated pattern."""
    for b in bars:
        if not all(math.isfinite(v) for v in (b.open, b.high, b.low, b.close, b.volume)):
            return False
        if b.open <= 0 or b.high <= 0 or b.low <= 0 or b.close <= 0 or b.volume < 0:
            return False
        # high must bound BOTH open and close; low must floor both.
        if b.high < b.low or b.high < b.close or b.high < b.open:
            return False
        if b.low > b.close or b.low > b.open:
            return False
    return True


def sma(closes: Sequence[float], window: int) -> float | None:
    """Trailing simple moving average; None when too few bars or non-positive mean."""
    if window < 1 or len(closes) < window:
        return None
    m = sum(closes[-window:]) / window
    return m if math.isfinite(m) and m > 0 else None
