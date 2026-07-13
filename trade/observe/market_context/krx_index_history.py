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
from pathlib import Path

from trade.observe.market_context.kospi_regime import classify_kospi_state
from trade.observe.providers.krx_openapi_client import KrxIndexBar, fetch_index_daily
from trade.shared.contracts.daily_bar import DailyBar
from trade.shared.utils.atomic_json import read_json_or_none, write_json
from trade.shared.utils.logging import get_logger

log = get_logger(__name__)

_CACHE_VERSION = 1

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
    *,
    max_fetch: int | None = None,
) -> dict[str, list[float] | None]:
    """캐시에 없는 날짜만 fetch_one 으로 채운다(증분·비거래일도 None 으로 캐시해 재fetch 방지). in-place+반환.

    ``fetch_one(date)`` = 그 날짜 대상지수 OHLC(``[o,h,l,c]``) 또는 None(비거래일/무효). 순수(주입).
    ``max_fetch`` = 이 호출에서 fetch 할 결측 날짜 상한(런타임 tick-블록 방지·**최신 결측 우선**=오늘봉
    확보). None=무제한(out-of-band warmup 용·264봉 bulk). 264봉 LABEL 은 trailing window 전체가 필요해
    on-tick 증분으론 못 채운다(오래된 봉 결손) → bulk warmup 은 CLI, 런타임은 max_fetch 로 non-blocking.
    """
    missing = [d for d in dates if d not in cache]
    if max_fetch is not None:
        missing = missing[-max_fetch:]  # 최신 결측 우선(dates=오래된→최신 → 오늘봉 포함)
    for d in missing:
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


def load_cache(path: str | Path) -> dict[str, list[float] | None]:
    """디스크 → 캐시 dict(``{date: [o,h,l,c] | None}``). 부재/손상 → {}(honest·warmup 재백필)."""
    data = read_json_or_none(path)
    if not data or data.get("version") != _CACHE_VERSION:
        return {}
    bars = data.get("bars")
    if not isinstance(bars, dict):
        return {}
    out: dict[str, list[float] | None] = {}
    for d, v in bars.items():
        if v is None:
            out[str(d)] = None
        elif isinstance(v, list) and len(v) == 4 and all(isinstance(x, (int, float)) for x in v):
            out[str(d)] = [float(x) for x in v]
        # 그 외(손상 행)는 omit → 다음 refresh 가 재fetch(honest)
    return out


def save_cache(path: str | Path, cache: dict[str, list[float] | None], *, idx_name: str) -> None:
    """캐시 → 디스크(atomic·버전 envelope). None(비거래일 마커) 보존."""
    write_json(path, {"version": _CACHE_VERSION, "idx_name": idx_name, "bars": cache})


def build_index_fetch_one(
    get_json: Callable[[str, dict[str, str], dict[str, str]], dict],
    api_key: str,
    *,
    market: str = "KOSPI",
    idx_name: str = "코스피",
) -> Callable[[str], list[float] | None]:
    """라이브 fetch_one(date)=KRX OpenAPI 지수 → 대상지수 OHLC 빌더. fail-soft(예외→None·regime honest)."""
    def _fetch_one(bas_dd: str) -> list[float] | None:
        try:
            bars = fetch_index_daily(get_json, api_key, bas_dd, market=market)
        except Exception as exc:  # 네트워크/API 오류 = honest-None(비거래일과 같이 처리·재시도 가능)
            log.warning("krx index fetch failed for %s: %s", bas_dd, type(exc).__name__)
            return None
        return pick_index_close(bars, idx_name)
    return _fetch_one


def build_regime_bar_source(
    get_json: Callable[[str, dict[str, str], dict[str, str]], dict],
    api_key: str,
    *,
    cache_path: str | Path,
    market: str = "KOSPI",
    idx_name: str = "코스피",
    lookback_cal_days: int = DEFAULT_LOOKBACK_CAL_DAYS,
    max_fetch_per_call: int | None = None,
) -> Callable[[str], list[DailyBar]]:
    """KospiRegimeFeed ``bar_source`` 어댑터: ``td``(YYYYMMDD) → 완료봉 DailyBar[](디스크캐시 load→증분
    refresh→save→bars). fail-soft(fetch_one 예외→그 date None·regime 안전 degrade).

    ``max_fetch_per_call``: **런타임 배선은 작은 값(예 5)** 으로 tick-블록 방지(콜드 캐시서도 오늘봉 몇 개만
    fetch·regime 은 264봉 채워질 때까지 None) · **out-of-band warmup 은 None**(bulk 264봉). 264봉 LABEL 은
    trailing window 전체가 필요해 on-tick 증분으론 못 채운다 → warmup CLI 로 bulk, 런타임은 warm 캐시 위 1콜.
    """
    fetch_one = build_index_fetch_one(get_json, api_key, market=market, idx_name=idx_name)

    def _bar_source(td: str) -> list[DailyBar]:
        cache = load_cache(cache_path)
        # ★S2 fix(code-review 2026-07-14): **오늘(td)은 캐시 금지**. td 는 EOD 미마감이라 장중 fetch 가
        # None(지수 EOD row 미공개) 또는 partial close 를 반환하는데, refresh_cache 는 캐시된 키를 절대
        # 재fetch 안 함(d not in cache) → 그 오염값이 영구 고착(None=regime 2주 내 stale-inert / partial=
        # settled close 로 오인돼 MA/regime 왜곡). regime 은 완료봉(<td·kospi_regime_feed 완료필터)만 쓰므로
        # 오늘 fetch 는 무의미+유해 → 완료 세션(<td)만 백필(다음날 td 가 <td' 되면 settled 봉으로 fetch).
        dates = [d for d in calendar_dates(td, lookback_cal_days) if d < td]
        refresh_cache(fetch_one, dates, cache, max_fetch=max_fetch_per_call)
        save_cache(cache_path, cache, idx_name=idx_name)
        return cache_to_bars(cache)

    return _bar_source


__all__ = [
    "DEFAULT_LOOKBACK_CAL_DAYS",
    "build_index_fetch_one",
    "build_regime_bar_source",
    "cache_to_bars",
    "calendar_dates",
    "index_bar_to_ohlc",
    "load_cache",
    "pick_index_close",
    "refresh_cache",
    "regime_state_from_cache",
    "save_cache",
]
