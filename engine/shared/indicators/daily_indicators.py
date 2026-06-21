"""Pure ATR(14) and average-volume math over daily bars.

These are the two indicator gates the live loop needs (ATR -> initial-stop sizing,
RVOL -> activation band). A feed adapter sources completed daily bars and feeds
them here; the math has NO external dependency and NO broker/feed knowledge — it
only reads ``high``/``low``/``close``/``volume`` off whatever bar objects it is
given. Lives in ``engine/shared/`` so every consumer (discord scanner, trader feed,
backtest, report) computes the *same* value — two implementations would mean two
ATRs and a backtest that cannot reproduce the live entry condition.

Honest-None contract (mirrors the IndicatorFeed seam): every function returns
``None`` rather than fabricating a value when the input is insufficient or
non-finite. A None propagates to the loop as the no-entry path (activation stays
unmet / sizing non-sizable) — never a manufactured indicator that would invent an
entry. This is the same discipline as the V2 vwap-field incident: no silent
defaults on the path that decides whether real money is committed.

References (V2 implementation, field/formula confirmed):
  - ATR: Wilder (1978) RMA. TR = max(H-L, |H-PC|, |L-PC|), PC = prior close.
    Seed = SMA of the first `period` true ranges, then recursive smoothing.
  - RVOL baseline: mean of the trailing `window` completed daily volumes.
"""
from __future__ import annotations

import math
from collections.abc import Sequence
from typing import Protocol


class _BarLike(Protocol):
    """Structural type: any daily bar exposing finite OHLC + volume."""

    high: float
    low: float
    close: float
    volume: float


def _all_finite(*values: float) -> bool:
    return all(math.isfinite(v) for v in values)


def wilder_atr(bars: Sequence[_BarLike], period: int = 14) -> float | None:
    """Wilder ATR over `bars` (chronological: oldest first, newest last).

    Returns None when there are too few bars to seed the average (need at least
    ``period + 1`` bars: the first bar only supplies a prior-close for the first
    true range, so `period` true ranges require `period + 1` bars) or when any bar
    in the window is non-finite (a corrupt bar must not yield a fabricated ATR).

    The result is the LAST smoothed value (the current ATR). A non-positive or
    non-finite result returns None — a zero/degenerate ATR cannot place a stop and
    would otherwise make sizing divide-by-zero / non-sizable in a hidden way.
    """
    if period < 1 or len(bars) < period + 1:
        return None

    true_ranges: list[float] = []
    for i in range(1, len(bars)):
        cur, prev = bars[i], bars[i - 1]
        if not _all_finite(cur.high, cur.low, prev.close):
            return None  # corrupt bar -> no fabricated ATR
        tr = max(
            cur.high - cur.low,
            abs(cur.high - prev.close),
            abs(cur.low - prev.close),
        )
        true_ranges.append(tr)

    if len(true_ranges) < period:
        return None

    atr = sum(true_ranges[:period]) / period  # SMA seed
    for tr in true_ranges[period:]:
        atr = (atr * (period - 1) + tr) / period  # Wilder RMA

    if not math.isfinite(atr) or atr <= 0.0:
        return None
    return atr


def avg_volume(bars: Sequence[_BarLike], window: int = 20) -> float | None:
    """Mean of the trailing `window` daily volumes (RVOL denominator baseline).

    The caller passes COMPLETED bars only (today's partial bar excluded upstream),
    so this is a clean prior-day baseline. Returns None when there are fewer than
    `window` bars, when any volume in the window is non-finite/negative, or when the
    mean is non-positive (a zero baseline cannot be an RVOL denominator).
    """
    if window < 1 or len(bars) < window:
        return None
    window_vols = [b.volume for b in bars[-window:]]
    if not all(math.isfinite(v) and v >= 0.0 for v in window_vols):
        return None
    mean = sum(window_vols) / window
    if not math.isfinite(mean) or mean <= 0.0:
        return None
    return mean


def wilder_rsi(closes: Sequence[float], period: int = 14) -> float | None:
    """Wilder RSI over `closes` (chronological: oldest first, newest last).

    Wilder (1978) smoothing of average gains/losses (the same RMA as ATR). Returns a
    value in [0, 100], or None when there are too few closes (need `period + 1` for
    `period` deltas), when any close is non-finite, or when the result is non-finite.
    When average loss is zero (an unbroken up-run) RSI is 100.0 — a real bound, not a
    fabrication. A short fast RSI (period=2, Connors) is a valid call.
    """
    if period < 1 or len(closes) < period + 1:
        return None
    if not all(math.isfinite(c) for c in closes):
        return None

    gains: list[float] = []
    losses: list[float] = []
    for i in range(1, len(closes)):
        delta = closes[i] - closes[i - 1]
        gains.append(max(delta, 0.0))
        losses.append(max(-delta, 0.0))

    if len(gains) < period:
        return None
    avg_gain = sum(gains[:period]) / period  # SMA seed
    avg_loss = sum(losses[:period]) / period
    for g, loss in zip(gains[period:], losses[period:], strict=True):
        avg_gain = (avg_gain * (period - 1) + g) / period  # Wilder RMA
        avg_loss = (avg_loss * (period - 1) + loss) / period

    if avg_loss <= 0.0:
        return 100.0 if avg_gain > 0.0 else 50.0  # no losses -> 100; flat -> neutral
    rsi = 100.0 - 100.0 / (1.0 + avg_gain / avg_loss)
    return rsi if math.isfinite(rsi) else None
