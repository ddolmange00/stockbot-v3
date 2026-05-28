"""Universe filter — apply market cap, volume, price filters.

Thresholds are Phase 1 defaults for KR market. Quant Researcher review pending.
"""
from __future__ import annotations

from v3_discord.scanner.models import BarData

# KR market defaults — aligned with V2 kr_universe_selector thresholds
_KR_MIN_MARKET_CAP_KRW = 100_000_000_000  # 1000억 KRW (SMALL tier lower bound ~650B; 1000B = 안전 마진)
_KR_MIN_TURNOVER_KRW = 5_000_000_000      # 50억 KRW daily turnover (V2: 50억 기준)
_KR_MIN_PRICE = 500                       # 500 KRW (V2: 500 KRW min)
_KR_MAX_PRICE = 500_000                   # 50만 KRW


def filter_universe(
    bars: dict[str, BarData],
    min_market_cap: float = _KR_MIN_MARKET_CAP_KRW,
    min_turnover_krw: float = _KR_MIN_TURNOVER_KRW,
    min_price: float = _KR_MIN_PRICE,
    max_price: float = _KR_MAX_PRICE,
) -> dict[str, BarData]:
    """Return bars that pass all market cap, turnover, and price filters."""
    return {
        sym: bar
        for sym, bar in bars.items()
        if _passes(bar, min_market_cap, min_turnover_krw, min_price, max_price)
    }


def _passes(
    bar: BarData,
    min_market_cap: float,
    min_turnover_krw: float,
    min_price: float,
    max_price: float,
) -> bool:
    daily_turnover = bar.close * bar.volume
    return (
        bar.market_cap_krw >= min_market_cap
        and daily_turnover >= min_turnover_krw
        and min_price <= bar.close <= max_price
    )
