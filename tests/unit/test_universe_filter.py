"""universe_filter(BarData post-indicator) 테스트 (Phase 1-B).

krx_universe.passes_kr_universe 단일 소스 재사용 검증 — 리팩터 회귀 방지.
turnover = close * volume(BarData 경로).
"""
from __future__ import annotations

from v3_discord.scanner.krx_universe import KR_MIN_MARKET_CAP_KRW
from v3_discord.scanner.models import BarData
from v3_discord.scanner.universe_filter import filter_universe

_BIG_MCAP = KR_MIN_MARKET_CAP_KRW * 2


def _bar(symbol: str, close: float, volume: int, mcap: float) -> BarData:
    return BarData(
        symbol=symbol,
        trading_date="20250523",
        open=close,
        high=close,
        low=close,
        close=close,
        volume=volume,
        market_cap_krw=mcap,
        avg_volume_20=volume,
        atr_14=1.0,
        rvol=1.0,
    )


def test_passes_large_liquid():
    # turnover = 10000 * 1_000_000 = 1e10 >= 50억
    bars = {"BIG": _bar("BIG", 10000.0, 1_000_000, _BIG_MCAP)}
    assert set(filter_universe(bars)) == {"BIG"}


def test_excludes_small_cap():
    bars = {"SMALL": _bar("SMALL", 10000.0, 1_000_000, 1_000_000_000.0)}
    assert filter_universe(bars) == {}


def test_excludes_low_turnover():
    # turnover = 10000 * 100 = 1e6 < 50억
    bars = {"ILLIQ": _bar("ILLIQ", 10000.0, 100, _BIG_MCAP)}
    assert filter_universe(bars) == {}


def test_excludes_penny_and_expensive():
    bars = {
        "PENNY": _bar("PENNY", 100.0, 10_000_000, _BIG_MCAP),
        "EXPENSIVE": _bar("EXPENSIVE", 600_000.0, 1_000_000, _BIG_MCAP),
    }
    assert filter_universe(bars) == {}


def test_mixed_keeps_only_eligible():
    bars = {
        "BIG": _bar("BIG", 10000.0, 1_000_000, _BIG_MCAP),
        "SMALL": _bar("SMALL", 10000.0, 1_000_000, 1_000_000_000.0),
    }
    assert set(filter_universe(bars)) == {"BIG"}
