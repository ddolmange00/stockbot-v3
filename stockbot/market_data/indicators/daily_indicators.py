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

from stockbot.shared.quant._numeric import _all_finite


class _BarLike(Protocol):
    """Structural type: any daily bar exposing finite OHLC + volume."""

    high: float
    low: float
    close: float
    volume: float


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


def wilder_atr_prefixes(bars: Sequence[_BarLike], period: int = 14) -> list[float | None]:
    """``[wilder_atr(bars[:i + 1], period) for i in range(len(bars))]`` in one pass.

    Same arithmetic in the same order as :func:`wilder_atr` on each prefix — the seed is the same
    ``sum`` over the same first ``period`` true ranges and every later value the same recursion —
    so each element equals that call bit for bit; only the repeated work of recomputing every
    prefix from its first bar (quadratic in the series length) is gone. A non-finite bar makes
    that prefix and every longer one ``None``, as it makes each of those calls return ``None``.
    """
    out: list[float | None] = [None] * len(bars)
    if period < 1:
        return out
    true_ranges: list[float] = []
    atr = 0.0
    for i in range(1, len(bars)):
        cur, prev = bars[i], bars[i - 1]
        if not _all_finite(cur.high, cur.low, prev.close):
            return out  # this prefix and every longer one hold the corrupt bar
        true_ranges.append(max(
            cur.high - cur.low,
            abs(cur.high - prev.close),
            abs(cur.low - prev.close),
        ))
        if len(true_ranges) < period:
            continue
        if len(true_ranges) == period:
            atr = sum(true_ranges[:period]) / period  # SMA seed
        else:
            atr = (atr * (period - 1) + true_ranges[-1]) / period  # Wilder RMA
        out[i] = atr if math.isfinite(atr) and atr > 0.0 else None
    return out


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


def simple_moving_average(closes: Sequence[float], window: int) -> float | None:
    """Mean of the trailing `window` closes (the current SMA value).

    Same honest-None contract as the other gates: returns None when there are fewer
    than `window` closes, when any close in the window is non-finite, or when the mean
    is non-finite/non-positive (a price average must be a real positive price). KR chart
    convention uses the 5/20/60/120/240-day averages; the caller picks the window.
    """
    if window < 1 or len(closes) < window:
        return None
    tail = closes[-window:]
    if not all(math.isfinite(c) for c in tail):
        return None
    mean = sum(tail) / window
    if not math.isfinite(mean) or mean <= 0.0:
        return None
    return mean


def bollinger_bands(
    closes: Sequence[float], window: int = 20, num_std: float = 2.0
) -> tuple[float, float, float] | None:
    """Bollinger Bands (Bollinger 1992) over `closes`: returns (lower, mid, upper).

    ``mid`` is the ``window``-period SMA and the bands are ``num_std`` population
    standard deviations away. Returns None when there are fewer than ``window`` closes,
    when any close in the window is non-finite, or when the result is non-finite — never
    a fabricated band on insufficient data. Population std (n divisor) matches the
    classic definition. This is band math only; the squeeze-breakout detector keeps its
    own bandwidth-percentile logic and is out of this function's scope.
    """
    if window < 1 or not math.isfinite(num_std) or num_std < 0 or len(closes) < window:
        return None
    tail = closes[-window:]
    if not all(math.isfinite(c) for c in tail):
        return None
    mid = sum(tail) / window
    variance = sum((c - mid) ** 2 for c in tail) / window
    if not math.isfinite(mid) or not math.isfinite(variance) or variance < 0.0:
        return None
    std = math.sqrt(variance)
    lower, upper = mid - num_std * std, mid + num_std * std
    if not (math.isfinite(lower) and math.isfinite(mid) and math.isfinite(upper)):
        return None
    return (lower, mid, upper)
