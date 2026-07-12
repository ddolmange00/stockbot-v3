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
