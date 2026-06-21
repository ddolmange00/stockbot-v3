"""Generic completed daily OHLCV bar — shared market-data primitive.

Lives in ``engine/shared/`` (zero external deps) so BOTH sides of the process boundary can
produce/consume it: the v3_discord scanner's archetype specialists need a sequence of
completed daily bars, and the (A-1) read-only KIS daily parser promoted to ``engine/shared/``
will produce these directly. v3_discord cannot import v3_trader, so the daily-bar model
that a common parser yields MUST itself live in common — symmetric with
:class:`engine.shared.market_data.kis_minute_records.MinuteBar`.

Structurally satisfies ``v3_discord.scanner.specialists._util.DailyBarLike``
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
