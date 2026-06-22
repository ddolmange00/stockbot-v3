"""Universe filter — apply market cap, volume, price filters to enriched BarData.

Post-indicator stage: narrows already-built BarData. The KR thresholds and the
pass/fail predicate live in krx_universe.py (single source) — this module reuses
`passes_kr_universe` so there is one definition of "KR universe eligibility"
shared with the pre-indicator universe builder.
"""
from __future__ import annotations

import math

from engine.discovery.providers.krx_universe import (
    KR_MAX_PRICE,
    KR_MIN_MARKET_CAP_KRW,
    KR_MIN_PRICE,
    KR_MIN_TURNOVER_KRW,
    passes_kr_universe,
)
from engine.shared.contracts.scanner_models import BarData


def _effective_turnover(bar: BarData) -> float:
    """공식 거래대금(bar.turnover_krw)이 유한하면 그것을, 아니면 closexvolume fallback (R2).

    KRX universe 경로는 항상 공식 거래대금을 제공(krx_ohlcv 거래대금 컬럼). 비-KRX BarData
    (intraday/test 등 turnover 미제공)이나 KRX 결손 셀(NaN)은 기존 closexvolume 로 graceful
    fallback — 공식 거래대금(Σ 체결가x수량)은 closexvolume 보다 정확해 50억 경계 오판정을 제거.
    """
    tv = bar.turnover_krw
    if tv is not None and math.isfinite(tv):
        return tv
    return bar.close * bar.volume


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
            turnover_krw=_effective_turnover(bar),
            min_market_cap=min_market_cap,
            min_turnover=min_turnover_krw,
            min_price=min_price,
            max_price=max_price,
        )
    }
