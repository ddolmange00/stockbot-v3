"""KOSPI/KOSDAQ 지수 history 백필 → regime state (I4·§14).

⚠️ **소스 판정 정정(2026-07-22 실측 · owner 지적)**: 이 모듈은 KRX OpenAPI/MDC 스크래핑을 1차로
쓰는데, 그 경로가 **코스닥을 5거래일 연속 못 줬다**(마지막 값 20260714 · 평일 292일 중 23일 8% 결손).
같은 시각 **KIS 는 전부 정상 반환**한다 — 실측:
```
TR FHKUP03500100 · /uapi/domestic-stock/v1/quotations/inquire-daily-indexchartprice
FID_COND_MRKT_DIV_CODE=U · FID_PERIOD_DIV_CODE=D · output2 = NEWEST-FIRST
  0001 코스피    rt_cd=0  최신 20260721  bstp_nmix_prpr=6747.95
  1001 코스닥    rt_cd=0  최신 20260721  bstp_nmix_prpr=753.34   ← KRX 가 못 준 그것
  2001 KOSPI200 rt_cd=0  최신 20260721  bstp_nmix_prpr=1073.39
```
실시간 지수는 `FHMIF10000000`(/uapi/domestic-futureoption/.../inquire-price) 의 output2(종합)·
output3(KOSPI200) 로 **장 마감 후에도 마지막 값**을 얻는다(코드 파라미터는 무시됨 — 지수만 반환).

→ **SH-8.11 = 지수 일봉 소스를 KIS 1차 · KRX 폴백으로 뒤집는다.** 이 모듈의 재시도 로직(SH-8.5)은
KRX 가 애초에 안 줄 때는 무력하다. owner: *"KIS가 더 정확하고 잘 데이터 제공해주는거 아니냐?
왜 자꾸 KRX 고집하는거야?"* — 맞다.


regime LABEL(``classify_kospi_state``)은 **>=264 완료봉** 필요. 소스 실측(원칙A·§14): pykrx index=KRX
MDC login 필요(미설정 실패)·KRX OpenAPI idx=**단일일**(range 미지원)·KIS ~100봉(264 미달로 inert).
→ KRX OpenAPI client(단일일)로 264+ 거래일을 백필하고 **디스크 캐시(증분·비거래일 skip-marker)** 로
warmup 264콜을 1회화한다. 순수 로직(``fetch_one`` 주입)=무네트워크 TDD·라이브만 다콜 백필.

캐시 = ``{date: [o,h,l,c] | None}`` (None = 확인됨-비거래일·재fetch 방지). regime LABEL 은 volume 미사용
(SMA/ADX/Donchian=OHLC only)이라 DailyBar 는 volume=0.0 으로 조립(honest — 지수는 주식 거래량 아님).
두 종류의 "빈 값"을 엄격히 구분한다(SH-8.5·"고착 None" 실사고 수리): ``FetchFailed``(예외·빈 응답=fetch
자체 실패, 캐시에 안 씀→다음 호출 자동 재시도) vs ``None``(정상 응답인데 대상 지수 부재=확인된 비거래일,
캐시됨→재시도 안 함). 이전 구현은 둘 다 ``None`` 으로 뭉개 한 번 실패한 날짜가 영구 고착됐다(§refresh_cache
docstring). 추가로 최근 거래일 창(``retry_window_days``)의 기존 ``None`` 은 원인 불문 강제 재시도해
과거 고착값을 마이그레이션 없이 자동 복구한다.
"""
from __future__ import annotations

import math
from collections.abc import Callable, Sequence
from dataclasses import dataclass
from datetime import UTC, datetime, timedelta
from pathlib import Path

from stockbot.markets.kr.market_context.kis_index_records import parse_index_daily_bars
from stockbot.markets.kr.market_context.kospi_regime import classify_kospi_state
from stockbot.markets.kr.sources.krx_openapi_client import KrxIndexBar, fetch_index_daily
from stockbot.shared.contracts.daily_bar import DailyBar, ohlcv_issue_values
from stockbot.shared.utils.atomic_json import read_json_or_none, write_json
from stockbot.shared.utils.logging import get_logger

log = get_logger(__name__)

_CACHE_VERSION = 1

# 264 거래일 ≈ 264*7/5 + 공휴일 여유 ≈ 400 cal days(warmup 상한·§14).
DEFAULT_LOOKBACK_CAL_DAYS = 400
_MIN_LABEL_BARS = 264

# SH-8.11(owner 2026-07-22): KIS 지수 일봉 TR — 모듈 docstring 실측 확정.
_KIS_INDEX_PATH = "/uapi/domestic-stock/v1/quotations/inquire-daily-indexchartprice"
# ISCD 매핑(원칙A 실측) — 0001=코스피(2026-06-03 paper probe 확정·stockbot/shared/kis/config.py 동일 근거)
# · 1001=코스닥(2026-07-22 실측 확정·probe_kis_domestic_futures.py --index, rt_cd=0 · 5행).
_KIS_INDEX_ISCD: dict[str, str] = {"KOSPI": "0001", "KOSDAQ": "1001"}
# 이 PC의 실응답은 요청 기간과 무관하게 최신 약 50행에서 잘린다. 120일 창을 쓰면 잘린 앞부분을
# 비거래일 None으로 오인해 영구 고착한다. 최악의 평일 밀도에서도 50행 미만인 45일 창으로 제한한다.
KIS_RANGE_CHUNK_CAL_DAYS = 45

# 최근 미고착 자동복구 창(거래일 단위·SH-8.5). 실패든(재시도 대상 자동 포함) 정당부재든 최근 구간은
# 항상 재확인 — 비용 상한은 max_fetch_per_call 과 동일 규모(하루 최대 ~N콜·무시 가능). env 로 재정의
# 가능(``KRX_INDEX_RETRY_WINDOW_TRADING_DAYS``·wiring=desk_collectors.build_krx_regime_bar_source).
RECENT_RETRY_TRADING_DAYS_DEFAULT = 10

# 개정 창(거래일 단위·lead 97 2026-10-12): 봉이 있는 최근 이 거래일 수는 매 호출 기준 원천으로 다시
# 받아 다르면 덮는다(provenance ``<원천>-revised-<td>`` · ``revisions`` envelope 에 이전값).
# 실사고: 15:30 커서 전환 때 받은 봉이 마감 동시호가 전 값(KOSPI 10-08 6666.92, 공식 6625.93)으로
# 굳었고 ``refresh_cache`` 는 캐시된 날짜를 다시 받지 않아 고쳐지지 않았다. 기준 = KRX OpenAPI 봉이
# 있으면 KRX, 없으면(당일 미공개 등) KIS. 라이브러리 기본은 0(비활성) — 배선(desk_collectors)이 켠다.
# 비용: 커서당 1회(``maintenance`` 표지)라 시장당 KRX 최대 N콜 + KIS 범위 1콜이 하루 1~2번이다.
# KRX OPEN API 한도 = "하나의 키당 1일(매일 0시~24시) 10,000회 이하의 요청으로 제한하며, 이를 초과할
# 경우 서비스가 중지될 수 있다"(KRX OPEN API 이용약관 제8조 ④, openapi.krx.co.kr OPPINFO002, 2026-10-12
# 확인). 같은 키를 종목 일봉 수집(krx_openapi)도 쓰므로 실행마다 부르는 설계는 금지다.
REVISE_RECENT_TRADING_DAYS_DEFAULT = 3
# 지수는 소수 2자리라 반올림 차보다 크고 0.01 보다 작은 값(1회성 처치 ``index_cache_revise`` 와 같은 값).
REVISION_TOLERANCE = 0.005


def _retry_window_cal_days(trading_days: int) -> int:
    """거래일 수 → ``calendar_dates()`` 캘린더일 창(주말/공휴일 버퍼는 DEFAULT_LOOKBACK_CAL_DAYS 와
    동일 비율[400/264]로 근사·항상 위로 반올림해 요청한 거래일수 미만이 되지 않게 함)."""
    if trading_days <= 0:
        return 0
    ratio = DEFAULT_LOOKBACK_CAL_DAYS / _MIN_LABEL_BARS
    return math.ceil(trading_days * ratio)


@dataclass(frozen=True)
class FetchFailed:
    """``fetch_one`` 실패 신호(예외 또는 빈 응답[행 0개]) — ``refresh_cache`` 는 이 결과를 캐시에 쓰지
    않아 다음 호출에서 자동 재시도된다. 정상 응답인데 대상 지수가 없는 경우(``None``)와 구분된다."""

    reason: str


FetchOneResult = list[float] | None | FetchFailed
# 개정 기준 조회 결과: (봉·None·FetchFailed, 원천 "kis"|"krx").
ReferenceResult = tuple[FetchOneResult, str]


def index_bar_to_ohlc(bar: KrxIndexBar) -> list[float] | None:
    """KrxIndexBar → [o,h,l,c] (전 가격 finite>0 ∧ high>=low>0 ∧ close∈[low,high]). 아니면 None(honest)."""
    o, h, low_, c = bar.open, bar.high, bar.low, bar.close
    if ohlcv_issue_values(o, h, low_, c, 0.0) is not None:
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
    fetch_one: Callable[[str], FetchOneResult],
    dates: Sequence[str],
    cache: dict[str, list[float] | None],
    *,
    max_fetch: int | None = None,
    retry_window_days: int = 0,
    failures: dict[str, str] | None = None,
) -> dict[str, list[float] | None]:
    """캐시에 없는 날짜(+최근창 내 기존 None)를 fetch_one 으로 채운다. in-place+반환.

    ``fetch_one(date)`` = 그 날짜 대상지수 OHLC(``[o,h,l,c]``·성공) 또는 None(정상 응답·대상지수 부재=
    확인된 비거래일·캐시되어 재fetch 안 함) 또는 ``FetchFailed``(예외/빈 응답=fetch 실패·**캐시에 안 씀**
    →다음 호출에서 자동 재시도). 순수(주입).
    ``max_fetch`` = 이 호출에서 fetch 할 결측 날짜 상한(런타임 tick-블록 방지·**최신 결측 우선**=오늘봉
    확보). None=무제한(out-of-band warmup 용·264봉 bulk). 264봉 LABEL 은 trailing window 전체가 필요해
    on-tick 증분으론 못 채운다(오래된 봉 결손) → bulk warmup 은 CLI, 런타임은 max_fetch 로 non-blocking.
    ``retry_window_days`` = ``dates`` 꼬리(최신) 이 창 안에서는 기존 ``None`` 도 강제 재시도 대상에
    포함(과거 fetch 실패로 고착된 None 을 마이그레이션 없이 자동 복구·SH-8.5). 0=비활성(기본·구 거동).
    ``failures`` 가 주어지면 이번 호출에서 실패한 날짜의 사유를 기록한다(호출자가 영속화).
    """
    recent = set(dates[-retry_window_days:]) if retry_window_days > 0 else set()
    missing = [d for d in dates if d not in cache or (cache[d] is None and d in recent)]
    if max_fetch is not None:
        missing = missing[-max_fetch:]  # 최신 결측 우선(dates=오래된→최신 → 오늘봉 포함)
    for d in missing:
        result = fetch_one(d)
        if isinstance(result, FetchFailed):
            if failures is not None:
                failures[d] = result.reason
            continue  # 실패 → 캐시에 안 씀(다음 호출 자동 재시도)
        cache[d] = result
    return cache


def same_bar(a: Sequence[float], b: Sequence[float], *, tolerance: float = REVISION_TOLERANCE) -> bool:
    """두 [o,h,l,c] 가 허용 오차 안에서 같은가."""
    return len(a) == len(b) == 4 and all(abs(x - y) <= tolerance for x, y in zip(a, b, strict=True))


def revise_recent(
    reference_one: Callable[[str], ReferenceResult],
    dates: Sequence[str],
    cache: dict[str, list[float] | None],
    *,
    recent_bars: int,
    tolerance: float = REVISION_TOLERANCE,
    unresolved: list[str] | None = None,
) -> dict[str, dict]:
    """개정 창: ``dates`` 중 봉이 있는 최근 ``recent_bars`` 거래일을 기준 원천으로 다시 받아, 허용 오차를
    넘게 다르면 캐시를 덮는다(in-place). 반환 = ``{date: {"from": 이전봉, "to": 새봉, "source": 원천}}``.

    기준이 실패(``FetchFailed``)하거나 "그날 봉 없음"(``None``)을 주면 **아무것도 바꾸지 않는다** —
    이미 받은 거래일 봉을 실패·부재 신호로 지우지 않는다(로그만). 비거래일 None 과 창 밖 날짜는
    대상이 아니다. ``unresolved`` 가 주어지면 기준 조회가 실패한 날짜를 담는다(호출자는 그 커서를
    '개정 마침'으로 표시하지 않고 다음 호출에 다시 한다). 순수(주입).
    """
    if recent_bars <= 0:
        return {}
    targets = [d for d in dates if isinstance(cache.get(d), list)][-recent_bars:]
    revised: dict[str, dict] = {}
    for d in targets:
        result, source = reference_one(d)
        if not isinstance(result, list):
            if isinstance(result, FetchFailed) and unresolved is not None:
                unresolved.append(d)
            if result is None:
                log.warning("index revision: %s says no bar on cached trading day %s - kept", source, d)
            continue
        old = cache[d]
        if old is None or same_bar(old, result, tolerance=tolerance):
            continue
        log.warning("index revision: %s %s -> %s (%s)", d, old, result, source)
        cache[d] = result
        revised[d] = {"from": old, "to": result, "source": source}
    return revised


def cache_to_bars(cache: dict[str, list[float] | None]) -> list[DailyBar]:
    """캐시 → 시간오름차순 DailyBar[](거래일만·volume=0.0). regime LABEL 입력."""
    out: list[DailyBar] = []
    for d in sorted(cache):
        ohlc = cache[d]
        if ohlc is None:
            continue
        o, h, low_, c = ohlc
        if ohlcv_issue_values(o, h, low_, c, 0.0) is not None:
            continue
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
            values = [float(x) for x in v]
            if ohlcv_issue_values(*values, 0.0) is None:
                out[str(d)] = values
        # 그 외(손상 행)는 omit → 다음 refresh 가 재fetch(honest)
    return out


def load_failures(path: str | Path) -> dict[str, str]:
    """디스크 → 실패사유 dict(``{date: reason}``·SH-8.5 §4 "실패 사유를 남긴다"). 부재/구포맷 → {}(하위호환
    — 구 408봉 파일은 ``failures`` 키가 없어도 정상 로드된다). ``load_cache``(bars)와 별개 조회."""
    data = read_json_or_none(path)
    if not data or data.get("version") != _CACHE_VERSION:
        return {}
    failures = data.get("failures")
    return {str(k): str(v) for k, v in failures.items()} if isinstance(failures, dict) else {}


def load_revisions(path: str | Path) -> dict[str, list[dict]]:
    """디스크 → 개정 이력(``{date: [{"from","to","source","stamp"}, ...]}``·오래된→최신). 부재/구포맷 → {}."""
    data = read_json_or_none(path)
    if not data or data.get("version") != _CACHE_VERSION:
        return {}
    revisions = data.get("revisions")
    if not isinstance(revisions, dict):
        return {}
    return {str(k): [e for e in v if isinstance(e, dict)] for k, v in revisions.items() if isinstance(v, list)}


def load_maintenance(path: str | Path) -> dict:
    """디스크 → 유지 표지(``{"cursor": 마친 커서, "last_call": 마지막 호출 기록}``). 부재/구포맷 → {}."""
    data = read_json_or_none(path)
    if not data or data.get("version") != _CACHE_VERSION:
        return {}
    maintenance = data.get("maintenance")
    return dict(maintenance) if isinstance(maintenance, dict) else {}


def load_provenance(path: str | Path) -> dict[str, str]:
    """디스크 → 출처 dict(``{date: "kis"|"krx"}``·SH-8.11 — owner "출처를 알 수 없다" 지적 해소).
    부재/구포맷 → {}(하위호환 — ``provenance`` 필드 없는 구 캐시도 정상 로드). ``load_cache``(bars)와
    별개 조회. 봉이 실제로 확보된 날짜만 기록된다(확인된 비거래일 None 은 출처가 무의미해 생략)."""
    data = read_json_or_none(path)
    if not data or data.get("version") != _CACHE_VERSION:
        return {}
    provenance = data.get("provenance")
    return {str(k): str(v) for k, v in provenance.items()} if isinstance(provenance, dict) else {}


def save_cache(
    path: str | Path,
    cache: dict[str, list[float] | None],
    *,
    idx_name: str,
    failures: dict[str, str] | None = None,
    provenance: dict[str, str] | None = None,
    revisions: dict[str, list[dict]] | None = None,
    maintenance: dict | None = None,
) -> None:
    """캐시 → 디스크(atomic·버전 envelope). None(비거래일 마커) 보존. ``failures``·``provenance``·
    ``revisions``·``maintenance`` 는 additive-only 필드라 미제공/빈 dict 면 envelope 에서 생략 — 구
    로더(``load_cache``)는 이 키들을 무시하므로 포맷 불변(하위호환)."""
    payload: dict = {"version": _CACHE_VERSION, "idx_name": idx_name, "bars": cache}
    if failures:
        payload["failures"] = failures
    if provenance:
        payload["provenance"] = provenance
    if revisions:
        payload["revisions"] = revisions
    if maintenance:
        payload["maintenance"] = maintenance
    write_json(path, payload)


def build_index_fetch_one(
    get_json: Callable[[str, dict[str, str], dict[str, str]], dict],
    api_key: str,
    *,
    market: str = "KOSPI",
    idx_name: str = "코스피",
    calls: dict[str, int] | None = None,
) -> Callable[[str], FetchOneResult]:
    """라이브 fetch_one(date)=KRX OpenAPI 지수 → 대상지수 OHLC 빌더.

    3-way 결과(SH-8.5 — 실패와 정당부재를 구분): ①예외 또는 빈 응답(행 0개)=``FetchFailed``(fetch 자체
    실패·재시도 대상·**캐시에 안 씀**) ②정상 응답인데 대상지수 행이 없음=``None``(확인된 비거래일·캐시됨)
    ③성공=``[o,h,l,c]``. 빈 응답을 성공으로 세지 않는다(SH-5.3 forward-source 사고와 동일 실패클래스
    반복 방지 — 빈 dict 도 실패로 계수해야 fail-loud 가 실발동한다).
    ``calls`` 가 주어지면 네트워크 호출마다 ``calls["krx"]`` 를 1 올린다(호출 수 기록용).
    """
    def _fetch_one(bas_dd: str) -> FetchOneResult:
        if calls is not None:
            calls["krx"] = calls.get("krx", 0) + 1
        try:
            bars = fetch_index_daily(get_json, api_key, bas_dd, market=market)
        except Exception as exc:  # 네트워크/API 오류 = fetch 실패(재시도 대상·비거래일과 구분)
            log.warning("krx index fetch failed for %s (market=%s): %s", bas_dd, market, type(exc).__name__)
            return FetchFailed(reason=f"exception:{type(exc).__name__}")
        if not bars:
            # 빈 성공(행 0개) = 실패로 처리(⚠️SH-5.3 반복 방지). 비거래일 여부는 ③(대상지수 부재)로만 판정.
            log.warning("krx index empty response for %s (market=%s) — treated as fetch failure", bas_dd, market)
            return FetchFailed(reason="empty_response")
        return pick_index_close(bars, idx_name)  # None = 정상 응답·대상지수 부재(확인된 비거래일)
    return _fetch_one


def build_kis_index_fetch_one(
    client,
    *,
    market: str = "KOSPI",
    max_date: str,
    range_chunk_cal_days: int = KIS_RANGE_CHUNK_CAL_DAYS,
    calls: dict[str, int] | None = None,
) -> Callable[[str], FetchOneResult]:
    """SH-8.11(owner 2026-07-22) — KIS 지수 일봉(FHKUP03500100) 1차 fetch_one. ``calls`` 가 주어지면
    범위 조회(네트워크 1콜)마다 ``calls["kis"]`` 를 1 올린다. **날짜범위 1콜을
    메모이즈**해 KRX 의 "단일일=날짜당 1콜" 백필비용을 줄인다(owner: "KIS 가 더 정확하고 잘 준다").
    ``client`` = 계좌없는 quote-only(``build_quote_client``·주문능력 구조적 0).

    ``max_date``(YYYYMMDD 포함)는 이 fetch_one 이 조회할 수 있는 최신 날짜의 상한이다 — 호출자
    (``build_regime_bar_source_from_fetch_one_factory``)가 그 호출에서 실제 필요한 최신 날짜
    (``dates[-1]``, 항상 ``<td``=과거)를 넘긴다. 이 상한 없이 [date, date+chunk] 로 무작정 미래까지
    조회하면, 아직 실현 안 된 미래 캘린더일이 "확인된 비거래일"(None)로 캐시되고, 그 날짜가 실제
    거래일로 도래했을 때 ``retry_window_trading_days`` 창 밖이면 영구 고착된다 — SH-8.5 가 고친 것과
    동일 결함 클래스(고착 None)의 재발이라 구조적으로 차단한다.

    date 요청이 들어오면 [date, min(date+range_chunk_cal_days, max_date)] 창을 1콜로 가져와 그 구간의
    모든 캘린더일을 한 번에 판정·메모이즈(거래일=파싱된 봉·비거래일=정상응답 안에 부재=None·
    전체실패=``FetchFailed``)한다. 이후 같은 창 안 날짜는 재콜 없이 즉시 반환 —
    ``refresh_cache`` 가 오래된→최신 순회하므로 264+ 거래일 백필도 약 9콜로 끝난다.
    """
    iscd = _KIS_INDEX_ISCD.get(market)
    if iscd is None:
        raise ValueError(f"unknown KIS index market {market!r} (expect KOSPI/KOSDAQ)")
    tr_id = client.config.tr_ids.index_chart
    _resolved: dict[str, FetchOneResult] = {}

    def _fetch_window(anchor: str) -> None:
        start_dt = datetime.strptime(anchor, "%Y%m%d")
        end_dt = min(
            start_dt + timedelta(days=range_chunk_cal_days),
            datetime.strptime(max_date, "%Y%m%d"),
        )
        n_days = (end_dt - start_dt).days
        if n_days < 0:  # anchor 가 max_date 를 넘음(호출자 계약 위반 방어) — 조회 없이 실패 처리
            _resolved.setdefault(anchor, FetchFailed(reason="anchor_after_max_date"))
            return
        window_dates = calendar_dates(end_dt.strftime("%Y%m%d"), n_days)  # anchor..end_dt(오래된→최신)
        if calls is not None:
            calls["kis"] = calls.get("kis", 0) + 1
        try:
            payload = client.query(
                tr_id=tr_id, path=_KIS_INDEX_PATH,
                params={
                    "FID_COND_MRKT_DIV_CODE": "U",
                    "FID_INPUT_ISCD": iscd,
                    "FID_INPUT_DATE_1": window_dates[0],
                    "FID_INPUT_DATE_2": window_dates[-1],
                    "FID_PERIOD_DIV_CODE": "D",
                },
            )
        except Exception as exc:  # 네트워크/API 오류 = fetch 실패(재시도 대상 — KRX 폴백이 담당)
            log.warning(
                "kis index range fetch failed (%s~%s market=%s): %s",
                window_dates[0], window_dates[-1], market, type(exc).__name__,
            )
            for d in window_dates:
                _resolved.setdefault(d, FetchFailed(reason=f"exception:{type(exc).__name__}"))
            return
        bars = parse_index_daily_bars(payload)
        if not bars:
            # An empty multi-day range is not evidence that every date in the window was a
            # holiday.  Treat it as a source failure so the KRX fallback can recover trading days
            # and no false non-trading window becomes durable cache state.
            log.warning(
                "kis index range returned no valid bars (%s~%s market=%s)",
                window_dates[0], window_dates[-1], market,
            )
            for d in window_dates:
                _resolved.setdefault(d, FetchFailed(reason="empty_response"))
            return
        by_date = {b.date: index_bar_to_ohlc(b) for b in bars}
        for d in window_dates:
            _resolved.setdefault(d, by_date.get(d))  # 봉 없으면(정상 응답 안에 부재) 확인된 비거래일=None

    def _fetch_one(date: str) -> FetchOneResult:
        if date not in _resolved:
            _fetch_window(date)
        return _resolved.get(date, FetchFailed(reason="kis_window_unresolved"))

    return _fetch_one


def build_kis_then_krx_fetch_one(
    kis_fetch_one: Callable[[str], FetchOneResult],
    krx_fetch_one: Callable[[str], FetchOneResult],
    *,
    provenance: dict[str, str] | None = None,
) -> Callable[[str], FetchOneResult]:
    """SH-8.11: KIS 1차 → 실패(``FetchFailed``)일 때만 KRX 로 폴백. KIS 의 정상 결과(봉 또는 확인된
    비거래일 None)는 폴백하지 않는다(이미 확정된 것을 KRX 로 재조회하지 않아 콜 낭비 방지).
    ``provenance`` 가 주어지면 실제 봉이 확보된 날짜에 소스("kis"/"krx")를 기록한다(owner:
    "출처를 알 수 없다" 문제 해소 — 확인된 비거래일 None 은 출처가 무의미해 생략)."""
    def _fetch_one(date: str) -> FetchOneResult:
        result = kis_fetch_one(date)
        source = "kis"
        if isinstance(result, FetchFailed):
            result = krx_fetch_one(date)
            source = "krx"
        if provenance is not None and isinstance(result, list):
            provenance[date] = source
        return result
    return _fetch_one


def build_reference_fetch_one(
    kis_fetch_one: Callable[[str], FetchOneResult],
    krx_fetch_one: Callable[[str], FetchOneResult],
) -> Callable[[str], ReferenceResult]:
    """개정 창의 기준(lead 97 2026-10-12 — KIS 와 다르면 KRX 를 따른다): KRX OpenAPI 가 그날 봉을 주면
    KRX, 아니면(당일 미공개 빈 응답·실패·부재) KIS. KRX 는 날짜당 1콜이라 개정 창(최근 몇 거래일)에만
    쓴다 — 백필은 여전히 KIS 1차·KRX 폴백(``build_kis_then_krx_fetch_one``)."""
    def _reference(date: str) -> ReferenceResult:
        krx = krx_fetch_one(date)
        if isinstance(krx, list):
            return krx, "krx"
        return kis_fetch_one(date), "kis"
    return _reference


def build_regime_bar_source_from_fetch_one_factory(
    fetch_one_factory: Callable[[str, dict[str, str]], Callable[[str], FetchOneResult]],
    *,
    cache_path: str | Path,
    idx_name: str,
    lookback_cal_days: int = DEFAULT_LOOKBACK_CAL_DAYS,
    max_fetch_per_call: int | None = None,
    retry_window_trading_days: int = RECENT_RETRY_TRADING_DAYS_DEFAULT,
    revise_recent_trading_days: int = 0,
    reference_factory: Callable[[str], Callable[[str], ReferenceResult]] | None = None,
    call_counter: dict[str, int] | None = None,
) -> Callable[[str], list[DailyBar]]:
    """KospiRegimeFeed ``bar_source`` 어댑터: ``td``(YYYYMMDD) → 완료봉 DailyBar[](디스크캐시 load→증분
    refresh→save→bars). fail-soft(fetch_one 실패→그 date 캐시 안 씀·다음 호출 재시도·regime 안전 degrade).

    SH-8.11: ``fetch_one`` 을 고정값이 아니라 **매 호출 새로 짓는 factory** 로 받는다 —
    ``fetch_one_factory(max_date, provenance_sink)``. ``max_date`` = 이번 호출에서 실제로 필요한 최신
    날짜(``dates[-1]``, 항상 ``<td``)이며, KIS 범위조회(``build_kis_index_fetch_one``)가 미래로 새는
    것을 구조적으로 막는 경계다(그 함수 docstring 참조). ``provenance_sink`` = 이번 호출에서 새로
    resolved 된 날짜의 출처를 담을 dict(호출자가 mutate) — 순수 KRX 전용 소스(``build_regime_bar_source``)
    는 이 인자를 무시해도 무방하다. 캐시/재시도/실패기록/오늘봉 배제 로직은 이 함수가 유일 소스이며
    ``build_regime_bar_source``·``build_kis_krx_regime_bar_source`` 둘 다 이걸 감싼 얇은 wrapper다(이원화 0).

    ``max_fetch_per_call``: **런타임 배선은 작은 값(예 5)** 으로 tick-블록 방지(콜드 캐시서도 오늘봉 몇 개만
    fetch·regime 은 264봉 채워질 때까지 None) · **out-of-band warmup 은 None**(bulk 264봉). 264봉 LABEL 은
    trailing window 전체가 필요해 on-tick 증분으론 못 채운다 → warmup CLI 로 bulk, 런타임은 warm 캐시 위 1콜.
    ``retry_window_trading_days``: 최근 이 거래일수 안의 기존 None 은 원인 불문 강제 재시도(SH-8.5 고착
    None 자동복구). 실패 사유는 ``failures`` envelope 에 누적·회복 시 제거(§4 "실패 사유를 남긴다").
    ``revise_recent_trading_days``: 봉이 있는 최근 이 거래일수는 매 호출 ``reference_factory(max_date)``
    가 짓는 기준으로 다시 받아 다르면 덮는다(``revise_recent``). 덮은 날짜의 provenance =
    ``<원천>-revised-<td>``, 이전값은 ``revisions`` envelope 에 누적. ``reference_factory`` 미제공 →
    ``fetch_one_factory`` 의 조회 자체가 기준이다(원천 = 그 조회가 남긴 provenance).

    **유지 작업은 커서당 1회**(lead 97 2026-10-12): 최근 None 재시도 창과 개정 창은 이미 받은 날짜를
    다시 부르는 일이라, ``maintenance.cursor`` 가 ``td`` 와 같으면 건너뛴다. 데스크 desk_sections 는 2분마다
    새 프로세스로 돌아 프로세스 메모리 게이트(``refresh_desk_market_data._context_dates``)가 매번 비어 있었고,
    그래서 이 둘이 실행마다 KIS 범위 1콜 + KRX 최대 N콜을 냈다(4e98e2a4 뒤 하루 약 4,300 KRX 콜). 표지는
    재시도 실패도 기준 조회 실패도 없을 때만 남긴다 — 실패가 있으면 다음 호출이 다시 한다. 캐시에 없는
    날짜(새 커서의 날짜·실패해 안 쓴 날짜)는 표지와 무관하게 매 호출 받는다.
    ``call_counter``: 네트워크 호출 수 기록(빌더가 올림). 매 호출 비우고, 끝에
    ``maintenance.last_call``(커서·시각·유지 실행 여부·호출 수)로 envelope 에 덮어쓴다 — 데이터 작업의
    stdout 은 버려지므로 실행별 호출 수를 확인하는 자리가 여기다.
    """
    retry_window_cal_days = _retry_window_cal_days(retry_window_trading_days)

    def _bar_source(td: str) -> list[DailyBar]:
        if call_counter is not None:
            call_counter.clear()
        cache = load_cache(cache_path)
        maintenance = load_maintenance(cache_path)
        maintenance_due = maintenance.get("cursor") != td
        # ★S2 fix(code-review 2026-07-14): **오늘(td)은 캐시 금지**. td 는 EOD 미마감이라 장중 fetch 가
        # None(지수 EOD row 미공개) 또는 partial close 를 반환하는데, refresh_cache 는 캐시된 키를 절대
        # 재fetch 안 함(d not in cache) → 그 오염값이 영구 고착(None=regime 2주 내 stale-inert / partial=
        # settled close 로 오인돼 MA/regime 왜곡). regime 은 완료봉(<td·kospi_regime_feed 완료필터)만 쓰므로
        # 오늘 fetch 는 무의미+유해 → 완료 세션(<td)만 백필(다음날 td 가 <td' 되면 settled 봉으로 fetch).
        dates = [d for d in calendar_dates(td, lookback_cal_days) if d < td]
        new_failures: dict[str, str] = {}
        new_provenance: dict[str, str] = {}
        fetch_one = fetch_one_factory(dates[-1] if dates else td, new_provenance)
        refresh_cache(
            fetch_one, dates, cache,
            max_fetch=max_fetch_per_call,
            retry_window_days=retry_window_cal_days if maintenance_due else 0,
            failures=new_failures,
        )
        # 실패 사유 누적 영속(SH-8.5 §4): 이번 호출서 실패한 날짜는 갱신, 재시도 안 된 기존 날짜는 유지,
        # 이번에 캐시(성공 또는 확인된 비거래일)된 날짜는 더 이상 실패가 아니므로 제거.
        failures = load_failures(cache_path)
        failures.update(new_failures)
        for d in list(failures):
            if d in cache:
                del failures[d]
        provenance = load_provenance(cache_path)
        provenance.update(new_provenance)
        revisions = load_revisions(cache_path)
        unresolved: list[str] = []
        if maintenance_due and revise_recent_trading_days > 0 and dates:
            if reference_factory is not None:
                reference_one = reference_factory(dates[-1])
            else:
                sink: dict[str, str] = {}
                plain = fetch_one_factory(dates[-1], sink)

                def reference_one(day: str) -> ReferenceResult:
                    return plain(day), sink.get(day, "unknown")
            revised = revise_recent(
                reference_one, dates, cache, recent_bars=revise_recent_trading_days, unresolved=unresolved,
            )
            for d, change in revised.items():
                provenance[d] = f"{change['source']}-revised-{td}"
                revisions.setdefault(d, []).append({**change, "stamp": td})
        if maintenance_due and not new_failures and not unresolved:
            maintenance["cursor"] = td
        maintenance["last_call"] = {
            "cursor": td,
            "at": datetime.now(UTC).isoformat(timespec="seconds"),
            "maintenance": "ran" if maintenance_due else "skipped",
            "calls": dict(call_counter or {}),
        }
        save_cache(cache_path, cache, idx_name=idx_name, failures=failures, provenance=provenance,
                   revisions=revisions, maintenance=maintenance)
        return cache_to_bars(cache)

    return _bar_source


def build_regime_bar_source(
    get_json: Callable[[str, dict[str, str], dict[str, str]], dict],
    api_key: str,
    *,
    cache_path: str | Path,
    market: str = "KOSPI",
    idx_name: str = "코스피",
    lookback_cal_days: int = DEFAULT_LOOKBACK_CAL_DAYS,
    max_fetch_per_call: int | None = None,
    retry_window_trading_days: int = RECENT_RETRY_TRADING_DAYS_DEFAULT,
    revise_recent_trading_days: int = 0,
) -> Callable[[str], list[DailyBar]]:
    """KRX 전용 bar_source(SH-8.11 이전 유일 경로 — 이제는 KRX 단독 테스트/폴백용). 실배선의 1차
    경로는 ``build_kis_krx_regime_bar_source``(KIS 1차·이 함수는 그 안에서 폴백으로 재사용된다).
    나머지 계약은 ``build_regime_bar_source_from_fetch_one_factory`` 참조(캐시/재시도/실패기록 동일 소스).
    개정 창의 기준은 KRX 자신이다.
    """
    calls: dict[str, int] = {}
    fetch_one = build_index_fetch_one(get_json, api_key, market=market, idx_name=idx_name, calls=calls)
    return build_regime_bar_source_from_fetch_one_factory(
        lambda _max_date, _provenance: fetch_one,
        cache_path=cache_path, idx_name=idx_name, lookback_cal_days=lookback_cal_days,
        max_fetch_per_call=max_fetch_per_call, retry_window_trading_days=retry_window_trading_days,
        revise_recent_trading_days=revise_recent_trading_days,
        reference_factory=lambda _max_date: (lambda day: (fetch_one(day), "krx")),
        call_counter=calls,
    )


def build_kis_krx_regime_bar_source(
    kis_client,
    get_json: Callable[[str, dict[str, str], dict[str, str]], dict],
    api_key: str,
    *,
    cache_path: str | Path,
    market: str = "KOSPI",
    idx_name: str = "코스피",
    lookback_cal_days: int = DEFAULT_LOOKBACK_CAL_DAYS,
    max_fetch_per_call: int | None = None,
    retry_window_trading_days: int = RECENT_RETRY_TRADING_DAYS_DEFAULT,
    kis_range_chunk_cal_days: int = KIS_RANGE_CHUNK_CAL_DAYS,
    revise_recent_trading_days: int = 0,
) -> Callable[[str], list[DailyBar]]:
    """SH-8.11(owner 2026-07-22) — **KIS 1차 · KRX 폴백** bar_source. ``kis_client`` = 계좌없는
    quote-only(``build_quote_client`` — 주문능력 구조적 0). KRX(``get_json``/``api_key``)는 그대로
    폴백 소스로 유지된다(KIS 가 실패한 날짜만 재조회 — 콜 낭비 없음, ``build_kis_then_krx_fetch_one``).
    개정 창(``revise_recent_trading_days``)의 기준은 KRX 우선·KIS 차선(``build_reference_fetch_one``).
    """
    calls: dict[str, int] = {}
    krx_fetch_one = build_index_fetch_one(get_json, api_key, market=market, idx_name=idx_name, calls=calls)

    def _factory(max_date: str, provenance: dict[str, str]) -> Callable[[str], FetchOneResult]:
        kis_fetch_one = build_kis_index_fetch_one(
            kis_client, market=market, max_date=max_date, range_chunk_cal_days=kis_range_chunk_cal_days,
            calls=calls,
        )
        return build_kis_then_krx_fetch_one(kis_fetch_one, krx_fetch_one, provenance=provenance)

    def _reference_factory(max_date: str) -> Callable[[str], ReferenceResult]:
        kis_fetch_one = build_kis_index_fetch_one(
            kis_client, market=market, max_date=max_date, range_chunk_cal_days=kis_range_chunk_cal_days,
            calls=calls,
        )
        return build_reference_fetch_one(kis_fetch_one, krx_fetch_one)

    return build_regime_bar_source_from_fetch_one_factory(
        _factory, cache_path=cache_path, idx_name=idx_name, lookback_cal_days=lookback_cal_days,
        max_fetch_per_call=max_fetch_per_call, retry_window_trading_days=retry_window_trading_days,
        revise_recent_trading_days=revise_recent_trading_days, reference_factory=_reference_factory,
        call_counter=calls,
    )


__all__ = [
    "DEFAULT_LOOKBACK_CAL_DAYS",
    "KIS_RANGE_CHUNK_CAL_DAYS",
    "RECENT_RETRY_TRADING_DAYS_DEFAULT",
    "REVISE_RECENT_TRADING_DAYS_DEFAULT",
    "REVISION_TOLERANCE",
    "FetchFailed",
    "build_index_fetch_one",
    "build_kis_index_fetch_one",
    "build_kis_krx_regime_bar_source",
    "build_kis_then_krx_fetch_one",
    "build_reference_fetch_one",
    "build_regime_bar_source",
    "build_regime_bar_source_from_fetch_one_factory",
    "cache_to_bars",
    "calendar_dates",
    "index_bar_to_ohlc",
    "load_cache",
    "load_failures",
    "load_maintenance",
    "load_provenance",
    "load_revisions",
    "pick_index_close",
    "refresh_cache",
    "regime_state_from_cache",
    "revise_recent",
    "same_bar",
    "save_cache",
]
