"""Generic daily OHLCV bar — shared market-data primitive.

Lives in the base layer ``trade/shared/contracts/`` (zero external deps) so every consumer (scan
funnel, specialists, feeds) shares one type without pulling in a core-layer module. Shape-symmetric
with :class:`trade.observe.market_data.kis_minute_records.MinuteBar` (which stays in observe — the
base layer must not depend on it).

⚠️ Completeness is NOT guaranteed by the type: ``parse_daily_bars`` (KIS output2) may include
TODAY'S PARTIAL bar as the newest element (KIS probe 실측). Consumers that need completed bars
only must drop it themselves (e.g. ``_drop_todays_bar``) — treating every DailyBar as completed
is a look-ahead hazard.

Structurally satisfies ``trade.strategy.signals.specialists._util.DailyBarLike``
(``date``/``open``/``high``/``low``/``close``/``volume``). Validation (finite, positive,
coherent high/low) is the detector's job via ``bars_finite_valid`` — this model stays a
plain value object and never fabricates.
"""
from __future__ import annotations

import math
from dataclasses import dataclass


@dataclass(frozen=True)
class DailyBar:
    """One completed daily OHLCV bar with an ``YYYYMMDD`` date string."""

    date: str       # YYYYMMDD (exchange-local trading date)
    open: float
    high: float
    low: float
    close: float
    volume: float


def ohlcv_issue_values(
    open_: object,
    high: object,
    low: object,
    close: object,
    volume: object,
) -> str | None:
    """Return the first machine-readable OHLCV contract violation, if any.

    A gap between sessions is deliberately irrelevant here.  The only range rule is
    *within one bar*: both open and close must lie inside ``[low, high]``.  Keeping this
    pure helper beside :class:`DailyBar` lets daily, minute, and index adapters enforce
    one contract without making their value objects raise (detectors still need to
    construct hostile bars in tests and reject them explicitly).
    """
    prices = (open_, high, low, close)
    if not all(isinstance(value, (int, float)) and math.isfinite(value) for value in prices):
        return "OHLC_NON_FINITE"
    if not all(float(value) > 0.0 for value in prices):
        return "OHLC_NON_POSITIVE"
    if not isinstance(volume, (int, float)) or not math.isfinite(volume):
        return "VOLUME_NON_FINITE"
    if float(volume) < 0.0:
        return "VOLUME_NEGATIVE"
    if (
        float(high) < max(float(open_), float(close))
        or float(low) > min(float(open_), float(close))
        or float(high) < float(low)
    ):
        return "OHLC_RANGE_IMPOSSIBLE"
    return None


def daily_bar_issue_values(
    open_: object,
    high: object,
    low: object,
    close: object,
    volume: object,
) -> str | None:
    """Backward-compatible daily-bar name for :func:`ohlcv_issue_values`."""
    return ohlcv_issue_values(open_, high, low, close, volume)


def daily_bar_issue(bar: DailyBar) -> str | None:
    """Return :func:`daily_bar_issue_values` for an existing ``DailyBar``."""
    return ohlcv_issue_values(bar.open, bar.high, bar.low, bar.close, bar.volume)
