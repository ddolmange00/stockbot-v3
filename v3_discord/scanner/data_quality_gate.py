"""Data quality gate — detects STALE and CORRUPT market data."""
from __future__ import annotations

from datetime import UTC, datetime, timedelta

from common.contracts.candidate_schema import DataQuality
from v3_discord.scanner.models import BarData


def check_quality(
    bars: dict[str, BarData],
    trading_date: str,
    provider: str = "pykrx",
    now: datetime | None = None,
) -> DataQuality:
    """Check data quality and return DataQuality object.

    CORRUPT takes priority over STALE — even one corrupt symbol upgrades status.
    """
    if now is None:
        now = datetime.now(UTC)

    if not bars:
        return DataQuality(status="STALE", provider=provider, stale_symbols=())

    corrupt: list[str] = []
    stale: list[str] = []

    for symbol, bar in bars.items():
        if _is_corrupt(bar):
            corrupt.append(symbol)
        elif _is_stale(bar, trading_date):
            stale.append(symbol)

    if corrupt:
        return DataQuality(status="CORRUPT", provider=provider, stale_symbols=tuple(sorted(corrupt)))
    if stale:
        return DataQuality(status="STALE", provider=provider, stale_symbols=tuple(sorted(stale)))
    return DataQuality(status="OK", provider=provider, stale_symbols=())


def _is_corrupt(bar: BarData) -> bool:
    return any([
        bar.open <= 0,
        bar.high <= 0,
        bar.low <= 0,
        bar.close <= 0,
        bar.volume < 0,
        bar.high < bar.low,
        bar.high < bar.open,
        bar.high < bar.close,
        bar.low > bar.open,
        bar.low > bar.close,
        bar.atr_14 < 0,
        bar.avg_volume_20 < 0,
    ])


def _is_stale(bar: BarData, trading_date: str) -> bool:
    """Return True if bar date is more than 1 trading day behind expected."""
    try:
        bar_dt = datetime.strptime(bar.trading_date, "%Y-%m-%d").replace(tzinfo=UTC)
        expected_dt = datetime.strptime(trading_date, "%Y-%m-%d").replace(tzinfo=UTC)
        return bar_dt < expected_dt - timedelta(days=1)
    except ValueError:
        return True
