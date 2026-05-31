"""Universe filter — apply market cap, volume, price filters to enriched BarData.

Post-indicator stage: narrows already-built BarData. The KR thresholds and the
pass/fail predicate live in krx_universe.py (single source) — this module reuses
`passes_kr_universe` so there is one definition of "KR universe eligibility"
shared with the pre-indicator universe builder.
"""
from __future__ import annotations

from v3_discord.scanner.krx_universe import (
    KR_MAX_PRICE,
    KR_MIN_MARKET_CAP_KRW,
    KR_MIN_PRICE,
    KR_MIN_TURNOVER_KRW,
    passes_kr_universe,
)
from v3_discord.scanner.models import BarData


def filter_universe(
    bars: dict[str, BarData],
    min_market_cap: float = KR_MIN_MARKET_CAP_KRW,
    min_turnover_krw: float = KR_MIN_TURNOVER_KRW,
    min_price: float = KR_MIN_PRICE,
    max_price: float = KR_MAX_PRICE,
) -> dict[str, BarData]:
    """Return bars that pass all market cap, turnover, and price filters."""
    return {
        sym: bar
        for sym, bar in bars.items()
        if passes_kr_universe(
            market_cap_krw=bar.market_cap_krw,
            close=bar.close,
            turnover_krw=bar.close * bar.volume,
            min_market_cap=min_market_cap,
            min_turnover=min_turnover_krw,
            min_price=min_price,
            max_price=max_price,
        )
    }
