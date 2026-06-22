"""universe_filter(BarData post-indicator) 테스트 (Phase 1-B).

krx_universe.passes_kr_universe 단일 소스 재사용 검증 — 리팩터 회귀 방지.
turnover = close * volume(BarData 경로).
"""
from __future__ import annotations

from engine.discovery.gates.universe_filter import filter_universe
from engine.discovery.providers.krx_universe import KR_MIN_MARKET_CAP_KRW
from engine.shared.contracts.scanner_models import BarData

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


def _bar_turnover(symbol: str, close: float, volume: int, mcap: float, turnover: float) -> BarData:
    return BarData(
        symbol=symbol, trading_date="20250523", open=close, high=close, low=close,
        close=close, volume=volume, market_cap_krw=mcap, avg_volume_20=volume,
        atr_14=1.0, rvol=1.0, turnover_krw=turnover,
    )


def test_uses_official_turnover_not_close_times_volume():
    # R2: 공식 거래대금이 close*volume 과 다를 때 필터는 공식값을 쓴다.
    # close*volume = 1e10 (>=50억 통과) 이지만 공식 거래대금 = 10억 (<50억) → 제외.
    low_real = _bar_turnover("X", 10000.0, 1_000_000, _BIG_MCAP, 1_000_000_000.0)
    assert filter_universe({"X": low_real}) == {}
    # 반대: close*volume = 1e6 (실패) 이지만 공식 거래대금 = 60억 (>=50억) → 통과.
    high_real = _bar_turnover("Y", 10000.0, 100, _BIG_MCAP, 6_000_000_000.0)
    assert set(filter_universe({"Y": high_real})) == {"Y"}


def test_falls_back_to_close_times_volume_when_turnover_missing():
    # turnover_krw 미제공(None=비-KRX BarData) → 기존 close*volume fallback 보존.
    nan_real = _bar_turnover("N", 10000.0, 1_000_000, _BIG_MCAP, float("nan"))  # NaN → fallback
    assert set(filter_universe({"N": nan_real})) == {"N"}  # close*vol=1e10 통과
    none_bar = _bar("Z", 10000.0, 1_000_000, _BIG_MCAP)  # turnover None → fallback
    assert set(filter_universe({"Z": none_bar})) == {"Z"}
