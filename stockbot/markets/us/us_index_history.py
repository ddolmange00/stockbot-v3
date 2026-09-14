"""미장 벤치마크(S&P500 대용 ETF ``SPY``) 일봉 history 캐시 — 베타·잔차변동성의 회귀 대상.

## 왜 있나

미장 분석의 ``beta``/``beta_window_days``/``beta_sample``/``beta_benchmark``/
``realized_vol_annual_pct``/``residual_vol_annual_pct`` 6필드가 전부 비어 있었다. 계산기
(:func:`trade.application.build_company_analysis.attach_market_risk`)는 이미 시장중립인데
**US 지수 일봉이 디스크에 없어서** 호출부가 ``benchmark_closes=None`` 을 넘겼기 때문이다.
이 모듈이 그 결손 producer 다 — 국장의 ``*_index_history.json``(보드별 지수)과 **같은 자리·
같은 envelope 스키마**를 쓰고, codec 은 그 모듈을 그대로 재사용한다(이원화 0).

## 소스 — 새 외부 의존 0

KIS 해외 일봉 ``HHDFS76240000``(:func:`us_trade...fetch_us_daily_history`)이며, 분석 워커가
이미 들고 있는 **계정 없는 quote-only 클라이언트**로 그대로 조회한다(주문 능력 구조적 0).
``SPY@AMS`` 는 실측 확인된 조합이다(``trade/observe/providers/kis_us_realtime.py`` 모듈
docstring §EXCD 표 — 2026-07-22 실콜 ``SPY 748.07``). 지수 자체(SPX/DJI/IXIC)는 라이선스
지수라 무료 티어에서 일봉을 주지 않으므로(``us_flow/data_apis.md``) 시장 관례대로 ETF 대용을
쓴다 — 라벨(:data:`US_BENCHMARK_LABEL`)에 그 사실을 실어 화면이 "지수"로 위장하지 않는다.

## 호출 예산

콜드 캐시 = ``ceil(600/100)`` = 6콜(1콜 ~100행·BYMD 커서 페이징) · 이미 최신 완료봉을 들고
있으면 **0콜**(파일 읽기만) · 하루가 지나면 1페이지 top-up 1콜. 갱신 판정은 벽시계가 아니라
**마지막 완료 US 세션**(:func:`latest_completed_session`)으로 한다.

## look-ahead

완료 세션(``<= latest_completed_session``)만 캐시에 쓴다. 장중 조회는 오늘의 **미완료 봉**을
줄 수 있는데(``DailyBar`` 계약의 명시 caveat), 그 값이 캐시에 굳으면 다음 날 정정되지 않고
베타의 마지막 관측을 오염시킨다 — 국장 캐시가 ``td`` 를 배제하는 이유와 같은 결함 클래스다.
"""
from __future__ import annotations

from dataclasses import dataclass
from datetime import datetime
from pathlib import Path

from stockbot.markets.kr.market_context.krx_index_history import (
    index_bar_to_ohlc,
    load_cache,
    load_provenance,
    save_cache,
)
from stockbot.markets.us.calendar.us_calendar import UsTradingCalendar
from stockbot.markets.us.sources.kis_us_quote_feed import fetch_us_daily_history
from stockbot.markets.us.us_market_clock import latest_completed_session
from stockbot.shared.paths import us_index_history_cache_path
from stockbot.shared.utils.logging import get_logger

log = get_logger(__name__)

# 벤치마크 계약 — 심볼·거래소·표시 라벨을 한 자리에 못박는다(EXCD 추측 금지: 틀리면 KIS 가
# rt_cd=0 + 빈 문자열을 주고 조용히 결손된다 — kis_us_realtime 모듈 docstring §EXCD).
US_BENCHMARK_SYMBOL = "SPY"
US_BENCHMARK_EXCD = "AMS"
US_BENCHMARK_LABEL = "S&P500(SPY)"

# 콜드 스타트 깊이(~2.5년 거래일). 베타 창은 60거래일이지만 종목 봉과 **날짜 교집합**으로
# 맞추므로 여유 이력이 있어야 상장 이력이 짧거나 휴장이 어긋난 구간에서도 창이 찬다.
COLD_START_TARGET_BARS = 600
# 이미 이력이 있으면 최신 1페이지만 받아 이어붙인다(주말·연휴 공백도 100행이면 덮는다).
TOPUP_TARGET_BARS = 100
_MAX_PAGES = 8  # 600행 = 6페이지 + 경계 중복행 여유

_PROVENANCE_SOURCE = "kis_overseas_daily"
_US_CALENDAR = UsTradingCalendar()


@dataclass(frozen=True)
class UsIndexHistoryRefresh:
    """갱신 1회의 결과 영수증 — 값과 "왜 그 값인지"를 같이 낸다(조용한 빈 결과 금지).

    ``bars`` = 갱신 후 캐시에 남은 완료봉 수 · ``fetched`` = 이번 호출이 실제로 KIS 를 쳤는지
    (False = 파일 읽기만·0콜) · ``reason`` = 봉을 못 늘린 사유(정상 갱신이면 None).
    """

    bars: int
    fetched: bool
    reason: str | None = None


def refresh_us_index_history(
    quote_client,
    *,
    state_dir: str | Path,
    now: datetime,
    target_bars: int = COLD_START_TARGET_BARS,
    fetch_history=fetch_us_daily_history,
    calendar: UsTradingCalendar = _US_CALENDAR,
) -> UsIndexHistoryRefresh:
    """벤치마크 일봉 캐시를 마지막 완료 US 세션까지 증분 갱신한다(멱등·완료봉만).

    ``quote_client`` = 계정 없는 KIS 해외 quote 클라이언트. ``fetch_history`` 는 주입 가능하며
    (무네트워크 테스트) 기본값이 실경로다. 조회 실패는 **삼키지 않고 그대로 올린다** — 벤치마크는
    분석의 보조축이므로 fail-soft 판정은 호출부(분석 1회의 경계)가 가진다.
    """
    path = us_index_history_cache_path(US_BENCHMARK_SYMBOL, state_dir)
    cache = load_cache(path)
    completed = latest_completed_session(now, calendar)
    if completed is None:
        return UsIndexHistoryRefresh(len(cache), False, "no_completed_us_session")
    completed_key = completed.strftime("%Y%m%d")
    if completed_key in cache:
        return UsIndexHistoryRefresh(len(cache), False, None)  # 최신 완료봉 보유 = 조회 0
    want = target_bars if len(cache) < target_bars else TOPUP_TARGET_BARS
    bars = fetch_history(
        quote_client,
        US_BENCHMARK_SYMBOL,
        target_bars=want,
        excd=US_BENCHMARK_EXCD,
        max_pages=_MAX_PAGES,
    )
    # 완료 세션만 채택 + 국장 캐시와 **같은 유효성 규칙**(finite>0·high>=low·close∈[low,high]).
    # ``index_bar_to_ohlc`` 는 open/high/low/close 만 읽으므로 ``DailyBar`` 에 그대로 적용된다.
    fresh: dict[str, list[float]] = {}
    for bar in bars:
        if bar.date > completed_key:
            continue  # 미완료(오늘) 봉 — 캐시에 굳히면 정정되지 않는다
        ohlc = index_bar_to_ohlc(bar)
        if ohlc is not None:
            fresh[bar.date] = ohlc
    if not fresh:
        log.warning(
            "us index history: %s@%s 응답에 사용 가능한 완료봉 0 (요청 %d봉) — 캐시 유지",
            US_BENCHMARK_SYMBOL, US_BENCHMARK_EXCD, want,
        )
        return UsIndexHistoryRefresh(len(cache), True, "no_usable_completed_bars")
    cache.update(fresh)
    provenance = load_provenance(path)
    provenance.update(dict.fromkeys(fresh, _PROVENANCE_SOURCE))
    save_cache(path, cache, idx_name=US_BENCHMARK_SYMBOL, provenance=provenance)
    return UsIndexHistoryRefresh(len(cache), True, None)


def load_us_benchmark(
    state_dir: str | Path,
) -> tuple[str | None, dict[str, float] | None]:
    """캐시 → ``(표시 라벨, {YYYYMMDD: 종가})``. 캐시 부재/전량 손상 → ``(None, None)``.

    표본 하한을 여기서 다시 정하지 않는다 — 몇 개부터 베타를 내는지는
    :func:`trade.application.build_company_analysis.attach_market_risk` 하나가 소유한다
    (``MARKET_RISK_MIN_OBS`` · 교집합 정렬 후 판정). 두 자리에 임계를 두면 서로 어긋난다.
    """
    cache = load_cache(us_index_history_cache_path(US_BENCHMARK_SYMBOL, state_dir))
    closes = {date: ohlc[3] for date, ohlc in cache.items() if ohlc is not None}
    if not closes:
        return None, None
    return US_BENCHMARK_LABEL, closes


__all__ = [
    "COLD_START_TARGET_BARS",
    "TOPUP_TARGET_BARS",
    "US_BENCHMARK_EXCD",
    "US_BENCHMARK_LABEL",
    "US_BENCHMARK_SYMBOL",
    "UsIndexHistoryRefresh",
    "load_us_benchmark",
    "refresh_us_index_history",
]
