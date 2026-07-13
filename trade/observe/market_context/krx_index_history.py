"""KOSPI/KOSDAQ 지수 history 백필 → regime state (I4·§14).

regime LABEL(``classify_kospi_state``)은 **>=264 완료봉** 필요. 소스 실측(원칙A·§14): pykrx index=KRX
MDC login 필요(미설정 실패)·KRX OpenAPI idx=**단일일**(range 미지원)·KIS ~100봉(264 미달로 inert).
→ KRX OpenAPI client(단일일)로 264+ 거래일을 백필하고 **디스크 캐시(증분·비거래일 skip-marker)** 로
warmup 264콜을 1회화한다. 순수 로직(``fetch_one`` 주입)=무네트워크 TDD·라이브만 다콜 백필.

캐시 = ``{date: [o,h,l,c] | None}`` (None = 확인됨-비거래일·재fetch 방지). regime LABEL 은 volume 미사용
(SMA/ADX/Donchian=OHLC only)이라 DailyBar 는 volume=0.0 으로 조립(honest — 지수는 주식 거래량 아님).
"""
from __future__ import annotations

from collections.abc import Callable, Sequence
from datetime import datetime, timedelta

from trade.observe.market_context.kospi_regime import classify_kospi_state
from trade.observe.providers.krx_openapi_client import KrxIndexBar
from trade.shared.contracts.daily_bar import DailyBar
from trade.shared.utils.logging import get_logger

log = get_logger(__name__)

# 264 거래일 ≈ 264*7/5 + 공휴일 여유 ≈ 400 cal days(warmup 상한·§14).
DEFAULT_LOOKBACK_CAL_DAYS = 400
_MIN_LABEL_BARS = 264


def index_bar_to_ohlc(bar: KrxIndexBar) -> list[float] | None:
    """KrxIndexBar → [o,h,l,c] (전 가격 finite>0 ∧ high>=low>0 ∧ close∈[low,high]). 아니면 None(honest)."""
    o, h, low_, c = bar.open, bar.high, bar.low, bar.close
    if any(v is None or v <= 0 for v in (o, h, low_, c)):
        return None
    if not (h >= low_ and low_ <= c <= h):
        return None
    return [o, h, low_, c]


def pick_index_close(bars: Sequence[KrxIndexBar], idx_name: str) -> list[float] | None:
    """지수 응답 여러 행에서 대상 지수(예 '코스피')의 유효 OHLC 를 고른다. 부재/무효 → None."""
    for b in bars:
        if b.idx_name == idx_name:
            return index_bar_to_ohlc(b)
    return None


def calendar_dates(end_date: str, cal_days: int) -> list[str]:
    """end_date(YYYYMMDD) 기준 과거 cal_days 일의 YYYYMMDD 목록(오래된→최신). 거래일 판정은 fetch 결과로."""
    end = datetime.strptime(end_date, "%Y%m%d").date()
    return [(end - timedelta(days=n)).strftime("%Y%m%d") for n in range(cal_days, -1, -1)]


def refresh_cache(
    fetch_one: Callable[[str], list[float] | None],
    dates: Sequence[str],
    cache: dict[str, list[float] | None],
) -> dict[str, list[float] | None]:
    """캐시에 없는 날짜만 fetch_one 으로 채운다(증분·비거래일도 None 으로 캐시해 재fetch 방지). in-place+반환.

    ``fetch_one(date)`` = 그 날짜 대상지수 OHLC(``[o,h,l,c]``) 또는 None(비거래일/무효). 순수(주입).
    """
    for d in dates:
        if d not in cache:
            cache[d] = fetch_one(d)
    return cache


def cache_to_bars(cache: dict[str, list[float] | None]) -> list[DailyBar]:
    """캐시 → 시간오름차순 DailyBar[](거래일만·volume=0.0). regime LABEL 입력."""
    out: list[DailyBar] = []
    for d in sorted(cache):
        ohlc = cache[d]
        if ohlc is None:
            continue
        o, h, low_, c = ohlc
        out.append(DailyBar(date=d, open=o, high=h, low=low_, close=c, volume=0.0))
    return out


def regime_state_from_cache(cache: dict[str, list[float] | None]) -> str | None:
    """캐시 → regime state 문자열(bull/bear/sideways) 또는 None(264봉 미만·무라벨·honest).

    ``classify_kospi_state``(canonical trend classifier·>=264봉) 단일소스 위임(이원화 0).
    """
    bars = cache_to_bars(cache)
    if len(bars) < _MIN_LABEL_BARS:
        return None
    state = classify_kospi_state(bars)
    return state.value if state is not None else None


__all__ = [
    "DEFAULT_LOOKBACK_CAL_DAYS",
    "cache_to_bars",
    "calendar_dates",
    "index_bar_to_ohlc",
    "pick_index_close",
    "refresh_cache",
    "regime_state_from_cache",
]
