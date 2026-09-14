"""W11-B — Alpha Vantage 무료 티어 2축: 뉴스 감성 · 지수 대용 put/call 비율.  DAY_LEVEL · 가중 0.

## 무엇을 채우는가 (그리고 무엇을 일부러 안 가져오는가)

owner 가 무료 키를 줬고, W4 조사(``C:/tmp/w4_free_sources/FINAL_REPORT.md`` §1)가 이 소스를
"키 probe = owner 결정"으로 남겼다.  무료 상한이 하루 25콜이라 **무엇을 안 부를지가 설계의 절반**
이다.  저장소에 이미 정본이 있는 축은 부르지 않는다:

  * ``ECONOMIC``(CPI·금리·실업) = **기각**.  발행처 약관 §20 이 "Economic Indicators APIs and
    Commodities APIs **use the FRED® API**" 라고 스스로 밝힌다 — 이 저장소는 FRED 를 직접 읽고
    있으므로(``us_trade/observe/providers/fred_client.py``) 같은 값을 한 다리 건너 받는 것이다.
  * ``EARNINGS_CALENDAR`` = **기각**.  Finnhub 가 이미 살아 있고 더 넓다
    (``finnhub_client.fetch_earnings_calendar`` → ``hour``(bmo/amc)·``quarter``·``year``·
    ``eps_estimate``·``revenue_estimate``; 실측 ``data/state/us_market_brief.json`` 40행,
    2026-09-05 수집).  Alpha Vantage CSV 에는 발표 시각대(bmo/amc)가 없다 = 순수 열위.
  * 일봉·분봉·지수 = **기각**.  일봉은 이 저장소의 US 원장(``us_ohlcv_history_store``)이, 분봉은
    KIS 가 정본이고, ``TIME_SERIES_INTRADAY``·``INDEX_DATA`` 는 발행처 문서상 **Premium** 이다.

남는 것이 아래 2축이고, 둘 다 저장소 grep 0 인 진짜 결손이다.

  1. **NEWS_SENTIMENT** — 티커별 감성·관련도 점수.  현재 US 뉴스(Finnhub ``company-news``)는
     헤드라인만 주고 감성 라벨이 없다(``finnhub_client.UsNewsItem`` docstring).  **종목당 1콜이
     아니라 시장 전체 1콜**로 받는다 — 한 응답의 ``feed[].ticker_sentiment[]`` 가 수십~수백 종목을
     동시에 덮으므로 예산이 종목 수와 무관해진다(실측: demo 응답 50건에 서로 다른 티커 44개).
     ``tickers=A,B`` 는 OR 가 아니라 **AND**(문서: "articles that *simultaneously* mention")라
     여러 종목을 한 콜로 묶는 용도로 쓸 수 없다.
  2. **HISTORICAL_PUT_CALL_RATIO** — W4 ③ 시장심리 축에서 유일하게 살아 있던 후보다.  Cboe 무료
     put/call CSV 는 발행처 표기 2019-10-04 종료, FRED 에는 해당 시리즈가 없다(W4 §3 실증).
     심볼 단위 API 라 **지수 대용(SPY) 옵션체인 전체 비율**을 시장 프록시로 관측한다.

## 판정 계층 (임계를 코드에 박지 않는다)

두 축 모두 이 저장소에서 한 번도 측정된 적이 없다.  그래서 산출은 값·표본 수·발행처가 스스로 밝힌
라벨 정의뿐이고 :data:`DECISION_WEIGHT` 는 0.0 이다 — 진입·사이징·게이트에 쓰지 않는다.
특히 SPY put/call 은 지수 헤지 수요 때문에 개별주보다 구조적으로 높게 나온다(발행처 문서도
"often used as a contrarian indicator" 라고만 하고 임계를 주지 않는다).  "1.0 위면 약세" 류
해석을 코드에 박으면 그건 관측이 아니라 날조다.

## 소스·약관 (2026-09-06 원문 실독 — W4 §4-3 "AV ToS 미확인" 을 닫는다)

  * 상한 원문(``https://www.alphavantage.co/support/`` 실취득 23,660 B):
    "We are pleased to provide free stock API service covering the majority of our datasets for
    **25 API requests per day** and unlimited API requests for verified open-source or educational
    projects."  Premium 페이지도 같은 수치를 반복한다("standard API usage limit (25 API requests
    per day)").  **분당 한도 문구는 무료 티어 설명에 없다**(있는 것은 premium 플랜의 분당 등급뿐)
    — 그래서 이 모듈은 일 상한만 원장으로 강제하고 분당 가정은 하지 않는다.
  * 이용약관 = PDF(``https://www.alphavantage.co/terms_of_service/`` 156,583 B, 4쪽 실독).
    §2.a: "Alpha Vantage grants the right to install, use, access, display and run the software …
    for **personal, non-commercial use** … Usage falls under 'commercial use' if any of the
    following criteria apply to you: (i) You intend to use the Alpha Vantage Platform for any
    purpose that goes beyond **investment analysis, research, testing, monitoring, and any other
    activities that are private and individual in nature** … (iii) You plan to use or provide
    information accessed through the Alpha Vantage Platform as part of any type of commercial
    activity that **allows individuals or entities other than User to access information** directly
    or indirectly …"
  * 판정: owner 개인의 투자 분석·연구·모니터링은 §2.a.i 가 명시적으로 개인 용도로 인정하는 범위
    안이다 → **수집 자체는 허용**.  그러나 §2.a.iii 때문에 **재배포는 허용되지 않는다**
    (:data:`REDISTRIBUTION_ALLOWED` = ``False``) — 이 저장소 로드맵의 Phase 5 "Discord 외부
    사용자 표면"이 이 값을 외부에 노출하면 그 순간 상업적 이용이 된다.  소비자는 산출물에 붙는
    :data:`LICENSE_STATUS` 를 보고 내부 표면(Desk)에만 투영해야 한다.
  * ``https://www.alphavantage.co/robots.txt`` = **HTTP 404**(2026-09-06 실호출) — 금지 지시가
    없다.  우회·UA 위장 0건.

## 응답 봉투 계약 (실측 — 상태코드로 실패를 판별할 수 없다)

발행처는 **오류도 HTTP 200** 으로 준다.  2026-09-06 demo 키 실호출 4건 전부 200 이었고, 커버되지
않는 질의는 본문이 ``{"Information": "The **demo** API key is for demo purposes only. …"}`` 였다
(220 B).  그래서 :func:`check_envelope` 가 ``Note``/``Information``/``Error Message`` 키를 실패로
승격한다 — 이것을 빼면 상한 도달이 "기사 0건"이라는 조용한 정상으로 둔갑한다.

⚠️ 같은 회차 실측에서 **엉터리 키**(``apikey=THIS_IS_NOT_A_KEY``)로 문서 예제 URL
(``NEWS_SENTIMENT&tickers=AAPL``)을 부르면 정상 피드 116,559 B 가 그대로 왔다 — 발행처가 문서
예제 질의를 키와 무관하게 서빙한다.  따라서 **문서 예제 질의는 키 유효성의 증거가 되지 않는다**
(키 probe 는 예제 밖 질의로만 한다).

## PIT

기사의 as-of 는 발행처가 준 ``time_published``(``YYYYMMDDTHHMMSS``, 문서 예제가 같은 형식을
"1:30am **UTC**" 로 설명 = UTC)이고, put/call 의 as-of 는 응답이 되돌려주는 ``date`` 다.  우리
조회 시각은 ``fetched_at_utc`` 로 따로 남으며 둘을 섞지 않는다 — 수집 실패 회차에 as-of 를
현재로 갱신하지 않는다.

⚠️ put/call 의 ``date`` echo 실측(2026-09-05 SPY, owner 키): ``date`` 파라미터를 **안 보내면
발행처는 날짜가 아니라 문자열 ``"latest"`` 를 되돌려준다**(문서 서술은 "previous trading
session" 이지만 어느 세션인지는 응답에 없다).  그래서 이 모듈은 그 문자열을 날짜로 저장하지
않는다 — ``session_date=None`` + 사유이고, 세션을 확정하려면 호출자가
``AlphaVantageConfig.put_call_session_date`` 에 US 거래 캘린더의 완료 세션
(``us_trade.observe.us_market_clock.latest_completed_session``)을 넣어야 한다.  그때는 echo 가
요청과 같은지까지 대조한다(다른 세션 값의 오귀속 차단).

## 키 취급

키는 caller 가 ``settings.get("ALPHA_VANTAGE_API_KEY")`` 로 읽어 주입한다(이 모듈은 ``os.environ``
무접촉).  발행처는 키를 **쿼리 파라미터**로만 받으므로 요청 URL 자체가 비밀이다:
  * 로그·receipt·예산 원장에 URL 을 통째로 남기지 않는다(``function`` 이름과 호스트만).
  * 외부로 나가는 모든 문자열은 :func:`redact` 를 통과한다(예외 메시지에 URL 이 실려 오는 경로
    — httpx ``ConnectError`` 등 — 를 막는다).
  * 이 클라이언트를 쓰는 프로세스는 httpx 로거를 WARNING 이상으로 둬야 한다(finnhub_client 와
    같은 제약 — INFO 싱크가 요청 URL 을 찍는다).
"""
from __future__ import annotations

import contextlib
import hashlib
import json
import logging
import re
from collections.abc import Callable, Iterable, Mapping, Sequence
from dataclasses import dataclass
from datetime import UTC, datetime
from pathlib import Path
from typing import Any
from urllib.parse import urlparse

import httpx

from stockbot.shared.paths import alpha_vantage_state_path
from stockbot.shared.utils.atomic_json import JsonStateRead, read_json_state, write_json
from stockbot.shared.utils.file_lock import try_lock_exclusive, unlock

log = logging.getLogger(__name__)

ALPHA_VANTAGE_BUDGET_SCHEMA = "alpha_vantage_budget.v1"
ALPHA_VANTAGE_NEWS_SENTIMENT_SCHEMA = "alpha_vantage_news_sentiment.v1"
ALPHA_VANTAGE_PUT_CALL_SCHEMA = "alpha_vantage_put_call_ratio.v1"

BASE_URL = "https://www.alphavantage.co/query"
_HOST_ALLOWLIST = frozenset({"www.alphavantage.co"})

#: 발행처가 support 페이지에 명시한 무료 티어 일 상한(원문 = 모듈 docstring).
FREE_DAILY_REQUEST_LIMIT = 25
#: 우리가 스스로 거는 일 상한.  상한의 의미는 "여기까지 쓴다"가 아니라 "여기서 멈춘다"다 —
#: 배선 실수(루프 안 호출 등)가 하루치를 태우는 경로를 원장으로 막는다.
DEFAULT_DAILY_CALL_CAP = 5
#: 한 사이클의 계획 콜 수(뉴스 1 + put/call 심볼 수).  기본 2 콜.
DEFAULT_NEWS_LIMIT = 200
DEFAULT_PUT_CALL_SYMBOLS: tuple[str, ...] = ("SPY",)

MAX_RESPONSE_BYTES = 12_000_000
DEFAULT_TIMEOUT_SEC = 30.0

SOURCE_NAME = "Alpha Vantage (free tier)"
SOURCE_ATTRIBUTION = "Alpha Vantage Inc. — alphavantage.co"
LICENSE_STATUS = "TOS_READ_PERSONAL_NONCOMMERCIAL_NO_REDISTRIBUTION"
LICENSE_NOTE = (
    "이용약관 §2.a 실독(2026-09-06): 개인·비상업 용도로 'investment analysis, research, testing, "
    "monitoring' 은 명시 허용이나, §2.a.iii 가 'User 이외의 개인·주체가 접근하게 하는' 상업적 "
    "제공을 상업적 이용으로 규정한다. 따라서 내부 관측·데스크 표시까지만 허용하고 외부 사용자 "
    "표면(Discord 등) 재배포는 금지다."
)
#: 소비자가 외부 표면 투영 전에 반드시 확인해야 하는 값.  True 로 바꾸려면 서면 상업 라이선스가
#: 먼저다(premium@alphavantage.co).
REDISTRIBUTION_ALLOWED = False
#: 소비자가 참조하는 env 키 이름(이 모듈은 env 를 직접 읽지 않는다 — finnhub_client 동형).
ALPHA_VANTAGE_KEY_ENV = "ALPHA_VANTAGE_API_KEY"

DECISION_WEIGHT = 0.0
ANALYSIS_UNIT = "DAY_LEVEL"

#: 사유 문자열(호출자·화면이 그대로 쓴다 — 조용한 빈 값 금지).
REASON_NO_KEY = "DISABLED_NO_KEY"
REASON_BUDGET = "BUDGET_EXHAUSTED"
REASON_UPSTREAM = "UPSTREAM_LIMIT_OR_ERROR"
REASON_TRANSPORT = "TRANSPORT_ERROR"
REASON_PARSE = "RESPONSE_SHAPE_ERROR"

#: 세션 날짜를 확정하지 못했을 때 관측에 함께 실리는 사유(빈칸을 사실로 위장하지 않는다).
_SESSION_DATE_UNRESOLVED = (
    "발행처가 세션 날짜 대신 {declared!r} 를 echo 했다 — 호출자가 put_call_session_date 로 명시하면 확정된다."
)

#: 실패를 200 본문으로 돌려주는 발행처 봉투 키(실측 — 모듈 docstring).
_ENVELOPE_ERROR_KEYS = ("Error Message", "Note", "Information")

#: 발행처가 되돌려주는 세션 echo 가 진짜 날짜인지 판별한다(``"latest"`` 를 날짜로 삼지 않는다).
_ISO_DATE_RE = re.compile(r"\d{4}-\d{2}-\d{2}")


class AlphaVantageError(RuntimeError):
    """수집 실패(전송·상한·봉투 오류).  ``reason`` 은 위 REASON_* 중 하나."""

    def __init__(self, reason: str, message: str) -> None:
        super().__init__(message)
        self.reason = reason


class AlphaVantageParseError(ValueError):
    """응답이 계약 형상을 벗어났다(스키마 드리프트 — fail-loud, 호출자 fail-soft)."""


# ── 키 위생 ────────────────────────────────────────────────────────────────────


def redact(text: object, key: str | None) -> str:
    """문자열에서 API 키를 지운다.  키가 없으면 원문 그대로(지울 것이 없다).

    ``apikey=<key>`` 형태와 맨 키 문자열을 모두 지운다 — httpx 예외 메시지는 요청 URL 을 통째로
    싣고 오므로 쿼리 형태만 지우면 새는 경로가 남는다.
    """
    body = str(text)
    token = (key or "").strip()
    if token:
        body = body.replace(f"apikey={token}", "apikey=***REDACTED***")
        body = body.replace(token, "***REDACTED***")
    return body


def _redacted_error(exc: BaseException, key: str | None) -> str:
    return f"{type(exc).__name__}: {redact(exc, key)[:300]}"


# ── 예산 원장 ──────────────────────────────────────────────────────────────────


@dataclass(frozen=True)
class BudgetDecision:
    """예약 판정.  ``allowed=False`` 면 **네트워크 콜을 하지 않는다**."""

    allowed: bool
    reason: str | None
    used: int
    cap: int
    utc_date: str

    @property
    def remaining(self) -> int:
        return max(0, self.cap - self.used)


def _zulu(moment: datetime) -> str:
    aware = moment if moment.tzinfo else moment.replace(tzinfo=UTC)
    return aware.astimezone(UTC).isoformat().replace("+00:00", "Z")


def _utc_date(moment: datetime) -> str:
    aware = moment if moment.tzinfo else moment.replace(tzinfo=UTC)
    return aware.astimezone(UTC).date().isoformat()


@contextlib.contextmanager
def _budget_lock(path: Path):
    """프로세스-간 예산 잠금.  잠금 불가 경로면 조정만 잃고 계속한다(원장은 여전히 원자적 쓰기).

    ``scenario_queue._locked`` 와 같은 규약 — 락 실패가 수집 자체를 막지는 않는다.
    """
    handle = None
    lock_path = path.with_suffix(path.suffix + ".lock")
    try:
        lock_path.parent.mkdir(parents=True, exist_ok=True)
        handle = lock_path.open("a+", encoding="utf-8")
        if not try_lock_exclusive(handle, nonblocking=False):
            raise OSError("alpha vantage budget lock not acquired")
    except OSError as exc:
        if handle is not None:
            with contextlib.suppress(OSError):
                handle.close()
        handle = None
        log.warning("alpha_vantage: 예산 락 저하 — 프로세스-간 조정 없이 진행 (%s)", exc)
    try:
        yield
    finally:
        if handle is not None:
            with contextlib.suppress(OSError):
                unlock(handle)
            with contextlib.suppress(OSError):
                handle.close()


def _read_state(path: Path) -> dict[str, Any] | None:
    """``None`` = 부재 또는 판독 실패.  손상은 조용히 빈 관측으로 강등하지 않고 경고를 남긴다."""
    raw = read_json_state(path)
    if raw is JsonStateRead.MISSING:
        return None
    if raw is JsonStateRead.UNREADABLE or not isinstance(raw, dict):
        log.warning("alpha_vantage: 상태 판독 실패 — 부재로 취급한다 (%s)", path.name)
        return None
    return raw


def read_budget(
    state_dir: str | Path,
    *,
    now: datetime | None = None,
    daily_cap: int | None = None,
) -> dict[str, Any]:
    """오늘자 예산 현황(콜 0).  날짜가 바뀌었으면 사용량 0 으로 **읽기만** 롤오버해 보여준다.

    ``daily_cap`` 을 주면 그 상한 기준으로 잔량을 계산한다(원장이 아직 없을 때 기본값 상한을
    보여줘 호출자 설정과 어긋나 보이는 것을 막는다).
    """
    moment = now or datetime.now(UTC)
    today = _utc_date(moment)
    path = alpha_vantage_state_path(state_dir, "budget")
    cached = _read_state(path) or {}
    same_day = cached.get("utc_date") == today
    used = int(cached.get("used") or 0) if same_day else 0
    if daily_cap is not None:
        cap = max(0, min(int(daily_cap), FREE_DAILY_REQUEST_LIMIT))
    else:
        cap = int(cached.get("cap") or DEFAULT_DAILY_CALL_CAP)
    return {
        "schema": ALPHA_VANTAGE_BUDGET_SCHEMA,
        "utc_date": today,
        "used": used,
        "cap": cap,
        "remaining": max(0, cap - used),
        "free_daily_limit": FREE_DAILY_REQUEST_LIMIT,
        "rolled_over": bool(cached) and not same_day,
        "calls": list(cached.get("calls") or []) if same_day else [],
    }


def reserve_call(
    state_dir: str | Path,
    *,
    function: str,
    now: datetime | None = None,
    daily_cap: int = DEFAULT_DAILY_CALL_CAP,
) -> BudgetDecision:
    """콜 **전에** 예산을 소비 기록한다(reserve-then-call).

    크래시가 나면 쓴 것으로 남는다 — 예산 원장에서 보수적인 방향은 "덜 부르는" 쪽이다.  자체 상한
    ``daily_cap`` 과 발행처 상한 :data:`FREE_DAILY_REQUEST_LIMIT` 중 **작은 값**이 실효 상한이다.
    """
    moment = now or datetime.now(UTC)
    today = _utc_date(moment)
    cap = max(0, min(int(daily_cap), FREE_DAILY_REQUEST_LIMIT))
    path = alpha_vantage_state_path(state_dir, "budget")
    with _budget_lock(path):
        cached = _read_state(path) or {}
        same_day = cached.get("utc_date") == today
        used = int(cached.get("used") or 0) if same_day else 0
        calls = list(cached.get("calls") or []) if same_day else []
        if used + 1 > cap:
            return BudgetDecision(False, REASON_BUDGET, used, cap, today)
        calls.append({
            "function": str(function),
            "at_utc": _zulu(moment),
            "outcome": "RESERVED",
        })
        write_json(path, {
            "schema": ALPHA_VANTAGE_BUDGET_SCHEMA,
            "utc_date": today,
            "used": used + 1,
            "cap": cap,
            "free_daily_limit": FREE_DAILY_REQUEST_LIMIT,
            "updated_at_utc": _zulu(moment),
            # 원장에 URL·키를 남기지 않는다 — function 이름과 결과만.
            "calls": calls[-FREE_DAILY_REQUEST_LIMIT:],
        })
        return BudgetDecision(True, None, used + 1, cap, today)


def settle_call(
    state_dir: str | Path,
    *,
    function: str,
    outcome: str,
    now: datetime | None = None,
) -> None:
    """직전 예약의 결과를 기록한다(사용량은 이미 소비 — 되돌리지 않는다)."""
    moment = now or datetime.now(UTC)
    today = _utc_date(moment)
    path = alpha_vantage_state_path(state_dir, "budget")
    with _budget_lock(path):
        cached = _read_state(path)
        if not isinstance(cached, dict) or cached.get("utc_date") != today:
            return
        calls = list(cached.get("calls") or [])
        for record in reversed(calls):
            if isinstance(record, dict) and record.get("function") == str(function) \
                    and record.get("outcome") == "RESERVED":
                record["outcome"] = str(outcome)
                break
        else:
            return
        cached["calls"] = calls
        cached["updated_at_utc"] = _zulu(moment)
        write_json(path, cached)


# ── 전송 경계 ──────────────────────────────────────────────────────────────────


def check_envelope(payload: object) -> Mapping[str, Any]:
    """발행처 봉투 검사.  실패는 **HTTP 200 본문**으로 오므로 여기서만 판별된다."""
    if not isinstance(payload, Mapping):
        raise AlphaVantageParseError("alpha vantage response is not a JSON object")
    for key in _ENVELOPE_ERROR_KEYS:
        message = payload.get(key)
        if isinstance(message, str) and message.strip():
            raise AlphaVantageError(REASON_UPSTREAM, f"{key}: {message.strip()[:300]}")
    return payload


@dataclass(frozen=True)
class AlphaVantageConfig:
    """수집 파라미터.  ``fetch_json`` 미주입 시 기본 HTTPS GET(리다이렉트 미추종)."""

    api_key: str | None = None
    fetch_json: Callable[[str, Mapping[str, str]], Any] | None = None
    timeout_sec: float = DEFAULT_TIMEOUT_SEC
    max_response_bytes: int = MAX_RESPONSE_BYTES
    news_limit: int = DEFAULT_NEWS_LIMIT
    put_call_symbols: tuple[str, ...] = DEFAULT_PUT_CALL_SYMBOLS
    #: 명시하면 ``date=`` 로 보내고 echo 동일성을 검사한다(권장 — 호출자가 US 거래 캘린더의
    #: ``latest_completed_session`` 을 넘긴다).  ``None`` 이면 발행처 기본(직전 거래 세션)이지만
    #: echo 가 ``"latest"`` 라 세션 날짜가 확정되지 않는다.
    put_call_session_date: str | None = None
    daily_cap: int = DEFAULT_DAILY_CALL_CAP


def _default_fetch_json(
    cfg: AlphaVantageConfig, function: str, params: Mapping[str, str]
) -> Any:
    """기본 전송.  URL 은 만들되 **어디에도 남기지 않는다**(키가 쿼리에 실린다)."""
    parsed = urlparse(BASE_URL)
    if parsed.scheme != "https" or parsed.hostname not in _HOST_ALLOWLIST:
        raise AlphaVantageError(REASON_TRANSPORT, "alpha vantage base URL is not allowlisted")
    query = {"function": function, **dict(params), "apikey": cfg.api_key or ""}
    try:
        with httpx.Client(timeout=cfg.timeout_sec, follow_redirects=False) as client:
            response = client.get(
                BASE_URL, params=query,
                headers={"User-Agent": "stockbot-v3 desk research"},
            )
            response.raise_for_status()
            body = response.content
    except Exception as exc:
        raise AlphaVantageError(
            REASON_TRANSPORT, _redacted_error(exc, cfg.api_key)
        ) from None
    if len(body) > cfg.max_response_bytes:
        raise AlphaVantageError(REASON_TRANSPORT, "alpha vantage response exceeds size cap")
    try:
        return json.loads(body.decode("utf-8"))
    except Exception as exc:
        raise AlphaVantageParseError(
            f"alpha vantage response is not JSON: {type(exc).__name__}"
        ) from None


def _call(
    cfg: AlphaVantageConfig, function: str, params: Mapping[str, str]
) -> tuple[Mapping[str, Any], str]:
    """1콜 → (봉투 검사를 통과한 payload, 원문 sha256).

    sha256 은 **정규화한 payload** 의 해시다(원문 bytes 를 보관하지 않는다 — 원문에는 우리가
    보낸 쿼리가 없지만, receipt 를 만드는 쪽에서 bytes 를 들고 다니면 키가 붙은 URL 과 같은
    수명주기를 갖게 된다).  같은 응답이면 같은 해시라는 성질만 필요하다.
    """
    fetcher = cfg.fetch_json or (lambda fn, pr: _default_fetch_json(cfg, fn, pr))
    payload = fetcher(function, dict(params))
    checked = check_envelope(payload)
    digest = hashlib.sha256(
        json.dumps(checked, sort_keys=True, ensure_ascii=False).encode("utf-8")
    ).hexdigest()
    return checked, digest


# ── NEWS_SENTIMENT 파서(순수) ───────────────────────────────────────────────────


@dataclass(frozen=True)
class TickerSentiment:
    """한 기사 안의 한 티커 판정.  값은 발행처 문자열을 float 로만 좁힌다."""

    symbol: str
    relevance: float
    score: float
    label: str


@dataclass(frozen=True)
class NewsArticle:
    """한 기사.  ``time_published`` 는 발행처 UTC(``YYYYMMDDTHHMMSS``)를 ISO-8601 로 정규화."""

    title: str
    url: str
    time_published: str
    source: str
    source_domain: str
    overall_score: float | None
    overall_label: str
    topics: tuple[str, ...]
    tickers: tuple[TickerSentiment, ...]


def _float_or_none(value: object) -> float | None:
    if isinstance(value, bool) or value is None:
        return None
    if isinstance(value, (int, float)):
        parsed = float(value)
    else:
        text = str(value).strip()
        if not text:
            return None
        try:
            parsed = float(text)
        except ValueError:
            return None
    if parsed != parsed or parsed in (float("inf"), float("-inf")):
        return None
    return parsed


#: 발행처 스탬프 형식 — **길이로 고정한다**.  ``strptime`` 은 자릿수에 관대해서
#: ``"20260905T1311"`` 을 ``%H%M%S`` 로도 받아들여 13:01:01 이라는 없는 시각을 만든다(실측).
_TIME_PUBLISHED_FORMATS = {15: "%Y%m%dT%H%M%S", 13: "%Y%m%dT%H%M"}


def parse_time_published(value: object) -> str | None:
    """``20260905T131126`` → ``2026-09-05T13:11:26Z``.  형식을 벗어나면 ``None``."""
    text = str(value or "").strip()
    fmt = _TIME_PUBLISHED_FORMATS.get(len(text))
    if fmt is None:
        return None
    try:
        return _zulu(datetime.strptime(text, fmt).replace(tzinfo=UTC))
    except ValueError:
        return None


def normalize_symbol(symbol: object) -> str:
    """``us_sector_provider``/``spdr_sector_holdings`` 와 같은 조인 형(점 표기)."""
    return str(symbol or "").strip().upper().replace("/", ".")


def parse_news_sentiment(
    payload: Mapping[str, Any],
) -> tuple[tuple[NewsArticle, ...], dict[str, Any]]:
    """NEWS_SENTIMENT 응답 → (기사 목록, 통계).  ``feed`` 부재는 스키마 드리프트다."""
    feed = payload.get("feed")
    if not isinstance(feed, list):
        raise AlphaVantageParseError("NEWS_SENTIMENT response has no 'feed' array")
    stats: dict[str, Any] = {
        "feed_rows": len(feed),
        "dropped_counts": {},
        # 발행처가 스스로 밝힌 라벨 정의 — 우리가 임계를 만들지 않는 근거로 함께 보관한다.
        "sentiment_score_definition": str(payload.get("sentiment_score_definition") or ""),
        "relevance_score_definition": str(payload.get("relevance_score_definition") or ""),
        # ``items`` 는 문자열로 온다(실측 "50") — 그대로 두지 않고 정수로 좁힌다.
        "reported_items": int(_float_or_none(payload.get("items")) or 0),
    }

    def drop(reason: str) -> None:
        counts = stats["dropped_counts"]
        counts[reason] = int(counts.get(reason, 0)) + 1

    articles: list[NewsArticle] = []
    seen_urls: set[str] = set()
    for row in feed:
        if not isinstance(row, Mapping):
            drop("NOT_AN_OBJECT")
            continue
        title = str(row.get("title") or "").strip()
        published = parse_time_published(row.get("time_published"))
        if not title or published is None:
            drop("NO_TITLE_OR_TIMESTAMP")
            continue
        url = str(row.get("url") or "").strip()
        if url and url in seen_urls:
            drop("DUPLICATE_URL")
            continue
        if url:
            seen_urls.add(url)
        tickers: list[TickerSentiment] = []
        seen_symbols: set[str] = set()
        for entry in row.get("ticker_sentiment") or []:
            if not isinstance(entry, Mapping):
                drop("TICKER_NOT_AN_OBJECT")
                continue
            symbol = normalize_symbol(entry.get("ticker"))
            relevance = _float_or_none(entry.get("relevance_score"))
            score = _float_or_none(entry.get("ticker_sentiment_score"))
            if not symbol or relevance is None or score is None:
                drop("TICKER_FIELD_MISSING")
                continue
            if symbol in seen_symbols:
                drop("TICKER_DUPLICATE_IN_ARTICLE")
                continue
            seen_symbols.add(symbol)
            tickers.append(TickerSentiment(
                symbol=symbol,
                relevance=relevance,
                score=score,
                label=str(entry.get("ticker_sentiment_label") or "").strip(),
            ))
        topics = tuple(
            str(t.get("topic") or "").strip()
            for t in (row.get("topics") or [])
            if isinstance(t, Mapping) and str(t.get("topic") or "").strip()
        )
        articles.append(NewsArticle(
            title=title[:300],
            url=url if url.startswith(("https://", "http://")) else "",
            time_published=published,
            source=str(row.get("source") or "").strip(),
            source_domain=str(row.get("source_domain") or "").strip(),
            overall_score=_float_or_none(row.get("overall_sentiment_score")),
            overall_label=str(row.get("overall_sentiment_label") or "").strip(),
            topics=topics,
            tickers=tuple(tickers),
        ))
    articles.sort(key=lambda a: a.time_published, reverse=True)
    stats["article_count"] = len(articles)
    return tuple(articles), stats


def index_by_symbol(articles: Sequence[NewsArticle]) -> dict[str, dict[str, Any]]:
    """기사 목록 → 심볼별 집계.  **보관된 기사만** 근거다(피드 절단은 호출자가 함께 각인).

    ``relevance_weighted_score`` = Σ(relevance·score)/Σ(relevance).  관련도가 전부 0 이면 가중
    평균이 정의되지 않으므로 ``None`` 이고 단순 평균만 낸다(0 으로 강등하지 않는다).
    """
    buckets: dict[str, dict[str, Any]] = {}
    for article in articles:
        for entry in article.tickers:
            row = buckets.setdefault(entry.symbol, {
                "symbol": entry.symbol,
                "article_count": 0,
                "_score_sum": 0.0,
                "_weight_sum": 0.0,
                "_weighted_sum": 0.0,
                "max_relevance": 0.0,
                "latest_time_published": "",
                "label_counts": {},
            })
            row["article_count"] += 1
            row["_score_sum"] += entry.score
            row["_weight_sum"] += entry.relevance
            row["_weighted_sum"] += entry.relevance * entry.score
            row["max_relevance"] = max(float(row["max_relevance"]), entry.relevance)
            if article.time_published > str(row["latest_time_published"]):
                row["latest_time_published"] = article.time_published
            if entry.label:
                counts = row["label_counts"]
                counts[entry.label] = int(counts.get(entry.label, 0)) + 1
    out: dict[str, dict[str, Any]] = {}
    for symbol, row in buckets.items():
        count = int(row["article_count"])
        weight_sum = float(row["_weight_sum"])
        out[symbol] = {
            "symbol": symbol,
            "article_count": count,
            "mean_score": round(float(row["_score_sum"]) / count, 6) if count else None,
            "relevance_weighted_score": (
                round(float(row["_weighted_sum"]) / weight_sum, 6) if weight_sum > 0 else None
            ),
            "max_relevance": round(float(row["max_relevance"]), 6),
            "latest_time_published": row["latest_time_published"] or None,
            "label_counts": dict(row["label_counts"]),
        }
    return out


# ── HISTORICAL_PUT_CALL_RATIO 파서(순수) ────────────────────────────────────────


@dataclass(frozen=True)
class PutCallRatio:
    """한 심볼의 한 세션.  ``by_expiration`` 은 (만기일, 비율) 오름차순.

    ``session_date`` 는 **ISO 날짜로 확정된 세션**이고, ``session_date_declared`` 는 발행처가
    되돌려준 원문이다.  둘을 나눈 이유 = ``date`` 를 안 보내면 발행처가 날짜가 아니라 문자열
    ``"latest"`` 를 echo 한다(2026-09-05 SPY 실측).  그것을 날짜인 척 저장하면 관측의 as-of 가
    날조된다 — 확정 못 한 세션은 ``None`` 이고 사유가 따라간다.
    """

    symbol: str
    session_date: str | None
    session_date_declared: str
    full_chain: float
    by_expiration: tuple[tuple[str, float], ...]
    #: 값이 ``null`` 이거나 숫자가 아니어서 제외한 만기 수(실측: IBM 2026-11-20 이 ``null``).
    #: 조용히 사라지면 "만기가 원래 그만큼"으로 읽힌다 — 관측에 수를 함께 남긴다.
    dropped_expirations: int = 0


def parse_put_call_ratio(
    payload: Mapping[str, Any], *, requested_date: str | None = None
) -> PutCallRatio:
    """HISTORICAL_PUT_CALL_RATIO 응답 → :class:`PutCallRatio`.  값은 문자열로 온다(실측).

    ``requested_date`` 를 주면 발행처 echo 와 **동일성**을 검사한다 — 다른 세션의 값을 요청한
    세션의 값으로 귀속시키는 경로를 막는다(형상 오류로 승격).
    """
    symbol = normalize_symbol(payload.get("symbol"))
    declared = str(payload.get("date") or "").strip()
    full_chain = _float_or_none(payload.get("put_call_ratio_full_chain"))
    if not symbol or not declared or full_chain is None:
        raise AlphaVantageParseError(
            "HISTORICAL_PUT_CALL_RATIO response has no symbol/date/full-chain ratio"
        )
    wanted = (requested_date or "").strip()
    if wanted and declared != wanted:
        raise AlphaVantageParseError(
            f"HISTORICAL_PUT_CALL_RATIO echoed session {declared!r} for requested {wanted!r}"
        )
    session_date = declared if _ISO_DATE_RE.fullmatch(declared) else None
    rows: list[tuple[str, float]] = []
    dropped = 0
    for entry in payload.get("put_call_ratio_by_expiration") or []:
        if not isinstance(entry, Mapping):
            dropped += 1
            continue
        expiry = str(entry.get("date") or "").strip()
        value = _float_or_none(entry.get("value"))
        if expiry and value is not None:
            rows.append((expiry, value))
        else:
            dropped += 1
    rows.sort()
    return PutCallRatio(
        symbol=symbol,
        session_date=session_date,
        session_date_declared=declared,
        full_chain=full_chain,
        by_expiration=tuple(rows),
        dropped_expirations=dropped,
    )


# ── 수집(워커 슬롯 진입점) ───────────────────────────────────────────────────────


def _disabled_result(kind: str, reason: str, note: str) -> dict[str, Any]:
    return {
        "status": reason,
        "kind": kind,
        "blank_reason": note,
        "analysis_unit": ANALYSIS_UNIT,
        "decision_weight": DECISION_WEIGHT,
    }


def refresh_news_sentiment(
    state_dir: str | Path,
    *,
    config: AlphaVantageConfig | None = None,
    now: datetime | None = None,
    force: bool = False,
) -> dict[str, Any]:
    """시장 전체 뉴스 감성 1콜 → 심볼 색인 관측.  **절대 raise 하지 않는다**(워커 무중단).

    같은 UTC 날짜에 이미 성공했으면 콜 0(``force`` 제외).  키 부재·예산 소진도 콜 0 이고 사유를
    반환한다 — 빈 결과를 "뉴스 없음"으로 위장하지 않는다.
    """
    cfg = config or AlphaVantageConfig()
    moment = now or datetime.now(UTC)
    today = _utc_date(moment)
    path = alpha_vantage_state_path(state_dir, "news_sentiment")
    try:
        if not (cfg.api_key or "").strip():
            return _disabled_result(
                "news_sentiment", REASON_NO_KEY,
                f"{ALPHA_VANTAGE_KEY_ENV} 미설정 — Alpha Vantage 수집을 하지 않는다.",
            )
        cached = _read_state(path)
        if not force and cached is not None and cached.get("utc_date") == today:
            return {
                "status": "OK",
                "kind": "news_sentiment",
                "cached": True,
                "article_count": int(cached.get("article_count") or 0),
                "symbol_count": int(cached.get("symbol_count") or 0),
                "last_success_at": str(cached.get("generated_at_utc") or ""),
            }
        decision = reserve_call(
            state_dir, function="NEWS_SENTIMENT", now=moment, daily_cap=cfg.daily_cap
        )
        if not decision.allowed:
            return _disabled_result(
                "news_sentiment", REASON_BUDGET,
                f"일 콜 예산 소진({decision.used}/{decision.cap}, UTC {decision.utc_date}).",
            )
        try:
            payload, digest = _call(cfg, "NEWS_SENTIMENT", {
                "sort": "LATEST",
                "limit": str(max(1, int(cfg.news_limit))),
            })
            articles, stats = parse_news_sentiment(payload)
        except AlphaVantageError as exc:
            settle_call(
                state_dir, function="NEWS_SENTIMENT", outcome=exc.reason, now=moment
            )
            log.warning("alpha_vantage news_sentiment 실패: %s", redact(exc, cfg.api_key))
            return _disabled_result(
                "news_sentiment", exc.reason,
                f"Alpha Vantage 뉴스 감성 수집 실패: {redact(exc, cfg.api_key)[:200]}",
            )
        except AlphaVantageParseError as exc:
            settle_call(state_dir, function="NEWS_SENTIMENT", outcome=REASON_PARSE, now=moment)
            log.warning("alpha_vantage news_sentiment 형상 오류: %s", redact(exc, cfg.api_key))
            return _disabled_result(
                "news_sentiment", REASON_PARSE,
                f"Alpha Vantage 뉴스 감성 응답 형상 오류: {redact(exc, cfg.api_key)[:200]}",
            )
        settle_call(state_dir, function="NEWS_SENTIMENT", outcome="OK", now=moment)
        index = index_by_symbol(articles)
        payload_out = {
            "schema": ALPHA_VANTAGE_NEWS_SENTIMENT_SCHEMA,
            "utc_date": today,
            "generated_at_utc": _zulu(moment),
            "source": SOURCE_NAME,
            "attribution": SOURCE_ATTRIBUTION,
            "license": {
                "status": LICENSE_STATUS,
                "note": LICENSE_NOTE,
                "redistribution_allowed": REDISTRIBUTION_ALLOWED,
            },
            "analysis_unit": ANALYSIS_UNIT,
            "decision_weight": DECISION_WEIGHT,
            "role": "DISPLAY_ONLY_NOT_A_DECISION_INPUT",
            "requested_limit": max(1, int(cfg.news_limit)),
            "article_count": len(articles),
            "symbol_count": len(index),
            "window_oldest": articles[-1].time_published if articles else None,
            "window_newest": articles[0].time_published if articles else None,
            "symbols": index,
            "articles": [
                {
                    "title": a.title,
                    "url": a.url,
                    "time_published": a.time_published,
                    "source": a.source,
                    "source_domain": a.source_domain,
                    "overall_score": a.overall_score,
                    "overall_label": a.overall_label,
                    "topics": list(a.topics),
                    "tickers": [
                        {
                            "symbol": t.symbol,
                            "relevance": t.relevance,
                            "score": t.score,
                            "label": t.label,
                        }
                        for t in a.tickers
                    ],
                }
                for a in articles
            ],
            "receipt": {
                "source": SOURCE_NAME,
                "function": "NEWS_SENTIMENT",
                # URL 을 남기지 않는다 — 키가 쿼리 파라미터로 실린다(모듈 docstring 키 취급 절).
                "host": "www.alphavantage.co",
                "payload_sha256": digest,
                "fetched_at_utc": _zulu(moment),
                "parse_stats": stats,
                "budget_used": decision.used,
                "budget_cap": decision.cap,
            },
        }
        write_json(path, payload_out)
        return {
            "status": "OK",
            "kind": "news_sentiment",
            "article_count": len(articles),
            "symbol_count": len(index),
            "budget_used": decision.used,
            "budget_cap": decision.cap,
            "last_success_at": _zulu(moment),
        }
    except Exception as exc:  # 워커 무중단 계약 — 전파 금지
        log.warning(
            "alpha_vantage news_sentiment refresh 실패(fail-soft): %s",
            _redacted_error(exc, cfg.api_key),
        )
        return _disabled_result(
            "news_sentiment", "ERROR", "Alpha Vantage 뉴스 감성 갱신 실패",
        )


def refresh_put_call_ratio(
    state_dir: str | Path,
    *,
    config: AlphaVantageConfig | None = None,
    now: datetime | None = None,
    force: bool = False,
) -> dict[str, Any]:
    """지수 대용(기본 SPY) put/call 비율 관측.  심볼당 1콜 · **절대 raise 하지 않는다**."""
    cfg = config or AlphaVantageConfig()
    moment = now or datetime.now(UTC)
    today = _utc_date(moment)
    path = alpha_vantage_state_path(state_dir, "put_call_ratio")
    try:
        if not (cfg.api_key or "").strip():
            return _disabled_result(
                "put_call_ratio", REASON_NO_KEY,
                f"{ALPHA_VANTAGE_KEY_ENV} 미설정 — Alpha Vantage 수집을 하지 않는다.",
            )
        cached = _read_state(path)
        if not force and cached is not None and cached.get("utc_date") == today:
            return {
                "status": "OK",
                "kind": "put_call_ratio",
                "cached": True,
                "symbol_count": len(cached.get("symbols") or {}),
                "last_success_at": str(cached.get("generated_at_utc") or ""),
            }
        rows: dict[str, Any] = {}
        receipts: list[dict[str, Any]] = []
        errors: list[str] = []
        for symbol in cfg.put_call_symbols:
            wanted = normalize_symbol(symbol)
            if not wanted:
                continue
            decision = reserve_call(
                state_dir,
                function="HISTORICAL_PUT_CALL_RATIO",
                now=moment,
                daily_cap=cfg.daily_cap,
            )
            if not decision.allowed:
                errors.append(f"{wanted}:{REASON_BUDGET}")
                receipts.append({
                    "symbol": wanted, "status": REASON_BUDGET,
                    "blank_reason": (
                        f"일 콜 예산 소진({decision.used}/{decision.cap}, "
                        f"UTC {decision.utc_date})."
                    ),
                })
                break
            requested_date = (cfg.put_call_session_date or "").strip()
            params = {"symbol": wanted}
            if requested_date:
                params["date"] = requested_date
            try:
                payload, digest = _call(cfg, "HISTORICAL_PUT_CALL_RATIO", params)
                parsed = parse_put_call_ratio(payload, requested_date=requested_date or None)
            except (AlphaVantageError, AlphaVantageParseError) as exc:
                reason = getattr(exc, "reason", REASON_PARSE)
                settle_call(
                    state_dir, function="HISTORICAL_PUT_CALL_RATIO",
                    outcome=reason, now=moment,
                )
                errors.append(f"{wanted}:{reason}")
                receipts.append({
                    "symbol": wanted, "status": reason,
                    "blank_reason": redact(exc, cfg.api_key)[:200],
                })
                continue
            settle_call(
                state_dir, function="HISTORICAL_PUT_CALL_RATIO", outcome="OK", now=moment
            )
            rows[parsed.symbol] = {
                "symbol": parsed.symbol,
                "session_date": parsed.session_date,
                "session_date_declared": parsed.session_date_declared,
                "session_date_reason": (
                    None if parsed.session_date else _SESSION_DATE_UNRESOLVED.format(
                        declared=parsed.session_date_declared
                    )
                ),
                "put_call_ratio_full_chain": parsed.full_chain,
                "expiration_count": len(parsed.by_expiration),
                "expiration_dropped": parsed.dropped_expirations,
                "by_expiration": [
                    {"date": expiry, "value": value}
                    for expiry, value in parsed.by_expiration
                ],
            }
            receipts.append({
                "symbol": parsed.symbol,
                "status": "OK",
                "session_date": parsed.session_date,
                "session_date_declared": parsed.session_date_declared,
                "requested_date": requested_date or None,
                "payload_sha256": digest,
                "budget_used": decision.used,
                "budget_cap": decision.cap,
            })
        if not rows:
            if cached is not None and cached.get("symbols"):
                log.warning("alpha_vantage put_call_ratio: 전 심볼 실패 — 구 관측 유지 (%s)", errors)
                return _disabled_result(
                    "put_call_ratio", "PARTIAL",
                    "이번 회차 전 심볼 수집 실패 — 직전 관측을 유지한다.",
                ) | {"source_errors": errors}
            return _disabled_result(
                "put_call_ratio", "UNAVAILABLE_NO_SYMBOL",
                "put/call 비율 수집이 전 심볼에서 실패했다.",
            ) | {"source_errors": errors}
        write_json(path, {
            "schema": ALPHA_VANTAGE_PUT_CALL_SCHEMA,
            "utc_date": today,
            "generated_at_utc": _zulu(moment),
            "source": SOURCE_NAME,
            "attribution": SOURCE_ATTRIBUTION,
            "license": {
                "status": LICENSE_STATUS,
                "note": LICENSE_NOTE,
                "redistribution_allowed": REDISTRIBUTION_ALLOWED,
            },
            "analysis_unit": ANALYSIS_UNIT,
            "decision_weight": DECISION_WEIGHT,
            "role": "OBSERVATION_ONLY_UNMEASURED_PRIOR",
            "basis": (
                "지수 대용 ETF 옵션체인 전체 put/call 비율. 지수 헤지 수요 때문에 개별주보다 "
                "구조적으로 높다 — 절대 임계 해석 금지, 이 저장소 측정 표본 0."
            ),
            "symbols": rows,
            "receipts": receipts,
            "health": {
                "status": "PARTIAL" if errors else "OK",
                "source_errors": errors,
                "symbol_count": len(rows),
            },
        })
        return {
            "status": "PARTIAL" if errors else "OK",
            "kind": "put_call_ratio",
            "symbol_count": len(rows),
            "source_errors": errors,
            "last_success_at": _zulu(moment),
        }
    except Exception as exc:  # 워커 무중단 계약 — 전파 금지
        log.warning(
            "alpha_vantage put_call_ratio refresh 실패(fail-soft): %s",
            _redacted_error(exc, cfg.api_key),
        )
        return _disabled_result(
            "put_call_ratio", "ERROR", "Alpha Vantage put/call 비율 갱신 실패",
        )


def refresh_alpha_vantage_daily(
    state_dir: str | Path,
    *,
    api_key: str | None = None,
    config: AlphaVantageConfig | None = None,
    now: datetime | None = None,
    force: bool = False,
) -> dict[str, Any]:
    """워커 슬롯 1회분(뉴스 1콜 + put/call 심볼당 1콜 = 기본 2콜).  절대 raise 하지 않는다."""
    cfg = config or AlphaVantageConfig(api_key=api_key)
    moment = now or datetime.now(UTC)
    news = refresh_news_sentiment(state_dir, config=cfg, now=moment, force=force)
    put_call = refresh_put_call_ratio(state_dir, config=cfg, now=moment, force=force)
    return {
        "news_sentiment": news,
        "put_call_ratio": put_call,
        "budget": read_budget(state_dir, now=moment, daily_cap=cfg.daily_cap),
    }


# ── 판독기(소비자) ──────────────────────────────────────────────────────────────


def load_news_sentiment(state_dir: str | Path) -> dict[str, Any] | None:
    """durable 관측 판독(부재·손상 = None — 호출자가 사유를 붙인다)."""
    return _read_state(alpha_vantage_state_path(state_dir, "news_sentiment"))


def load_put_call_ratio(state_dir: str | Path) -> dict[str, Any] | None:
    """durable 관측 판독(부재·손상 = None — 호출자가 사유를 붙인다)."""
    return _read_state(alpha_vantage_state_path(state_dir, "put_call_ratio"))


def read_symbol_sentiment(
    state_dir: str | Path,
    symbol: str,
    *,
    payload: Mapping[str, Any] | None = None,
    max_articles: int = 3,
) -> dict[str, Any]:
    """한 종목의 감성 관측(**표시 전용**).  부재는 사유와 함께 낸다.

    피드에 없다는 것은 "감성이 중립"이 아니라 "이 창의 시장 전체 피드에서 그 종목을 언급한 기사가
    없었다"는 사실이다 — 0 으로 강등하지 않는다.
    """
    cache = payload if payload is not None else load_news_sentiment(state_dir)
    wanted = normalize_symbol(symbol)
    base = {
        "analysis_unit": ANALYSIS_UNIT,
        "decision_weight": DECISION_WEIGHT,
        "redistribution_allowed": REDISTRIBUTION_ALLOWED,
    }
    if not isinstance(cache, Mapping) or not wanted:
        return {
            **base,
            "status": "UNAVAILABLE",
            "blank_reason": "Alpha Vantage 뉴스 감성 관측 파일이 없다(수집 슬롯 미가동 또는 키 부재).",
        }
    row = (cache.get("symbols") or {}).get(wanted)
    if not isinstance(row, Mapping):
        return {
            **base,
            "status": "NOT_IN_FEED",
            "as_of": cache.get("generated_at_utc"),
            "blank_reason": (
                f"{wanted} 를 언급한 기사가 이 창의 시장 전체 피드에 없다"
                f"(감성 중립이 아니라 관측 부재)."
            ),
        }
    articles: list[dict[str, Any]] = []
    for article in cache.get("articles") or []:
        if not isinstance(article, Mapping):
            continue
        match = next(
            (
                t for t in article.get("tickers") or []
                if isinstance(t, Mapping) and t.get("symbol") == wanted
            ),
            None,
        )
        if match is None:
            continue
        articles.append({
            "title": article.get("title"),
            "url": article.get("url"),
            "time_published": article.get("time_published"),
            "source": article.get("source"),
            "relevance": match.get("relevance"),
            "score": match.get("score"),
            "label": match.get("label"),
        })
        if len(articles) >= max(0, int(max_articles)):
            break
    return {
        **base,
        "status": "OK",
        "as_of": cache.get("generated_at_utc"),
        "window_oldest": cache.get("window_oldest"),
        "window_newest": cache.get("window_newest"),
        "summary": dict(row),
        "articles": articles,
        "score_definition": (
            (cache.get("receipt") or {}).get("parse_stats") or {}
        ).get("sentiment_score_definition"),
        "note": (
            "표시 전용이다. 발행처 라벨 정의를 그대로 싣고 우리 임계는 만들지 않는다. "
            "약관상 외부 사용자 표면 재배포 금지(license.status 확인)."
        ),
    }


def read_market_put_call(
    state_dir: str | Path,
    *,
    symbol: str = "SPY",
    payload: Mapping[str, Any] | None = None,
) -> dict[str, Any]:
    """지수 대용 put/call 비율 판독(**관측 전용**).  부재는 사유와 함께 낸다."""
    cache = payload if payload is not None else load_put_call_ratio(state_dir)
    wanted = normalize_symbol(symbol)
    base = {
        "analysis_unit": ANALYSIS_UNIT,
        "decision_weight": DECISION_WEIGHT,
        "redistribution_allowed": REDISTRIBUTION_ALLOWED,
    }
    if not isinstance(cache, Mapping):
        return {
            **base,
            "status": "UNAVAILABLE",
            "blank_reason": "Alpha Vantage put/call 관측 파일이 없다(수집 슬롯 미가동 또는 키 부재).",
        }
    row = (cache.get("symbols") or {}).get(wanted)
    if not isinstance(row, Mapping):
        return {
            **base,
            "status": "NOT_COLLECTED",
            "as_of": cache.get("generated_at_utc"),
            "blank_reason": f"{wanted} 는 이번 회차 수집 대상이 아니었거나 수집에 실패했다.",
        }
    return {
        **base,
        "status": "OK",
        "as_of": cache.get("generated_at_utc"),
        "session_date": row.get("session_date"),
        "session_date_declared": row.get("session_date_declared"),
        "session_date_reason": row.get("session_date_reason"),
        "put_call_ratio_full_chain": row.get("put_call_ratio_full_chain"),
        "expiration_count": row.get("expiration_count"),
        "expiration_dropped": row.get("expiration_dropped"),
        "basis": cache.get("basis"),
    }


def project_for_facts(
    state_dir: str | Path,
    *,
    symbol: str = "SPY",
) -> dict[str, Any]:
    """데스크 사실 시트용 얇은 투영(값 + as-of + 가중 0 각인)."""
    return {
        "market_put_call": read_market_put_call(state_dir, symbol=symbol),
        "source": SOURCE_NAME,
        "attribution": SOURCE_ATTRIBUTION,
        "decision_weight": DECISION_WEIGHT,
    }


def iter_symbol_sentiments(
    state_dir: str | Path, symbols: Iterable[str]
) -> dict[str, dict[str, Any]]:
    """여러 종목을 **파일 1회 판독**으로 훑는다(관심종목 카드용 — 심볼마다 재판독 금지)."""
    cache = load_news_sentiment(state_dir)
    return {
        normalize_symbol(symbol): read_symbol_sentiment(
            state_dir, symbol, payload=cache or {}
        )
        for symbol in symbols
    }


__all__ = [
    "ALPHA_VANTAGE_BUDGET_SCHEMA",
    "ALPHA_VANTAGE_KEY_ENV",
    "ALPHA_VANTAGE_NEWS_SENTIMENT_SCHEMA",
    "ALPHA_VANTAGE_PUT_CALL_SCHEMA",
    "ANALYSIS_UNIT",
    "BASE_URL",
    "DECISION_WEIGHT",
    "DEFAULT_DAILY_CALL_CAP",
    "DEFAULT_NEWS_LIMIT",
    "DEFAULT_PUT_CALL_SYMBOLS",
    "FREE_DAILY_REQUEST_LIMIT",
    "LICENSE_NOTE",
    "LICENSE_STATUS",
    "MAX_RESPONSE_BYTES",
    "REASON_BUDGET",
    "REASON_NO_KEY",
    "REASON_PARSE",
    "REASON_TRANSPORT",
    "REASON_UPSTREAM",
    "REDISTRIBUTION_ALLOWED",
    "SOURCE_ATTRIBUTION",
    "SOURCE_NAME",
    "AlphaVantageConfig",
    "AlphaVantageError",
    "AlphaVantageParseError",
    "BudgetDecision",
    "NewsArticle",
    "PutCallRatio",
    "TickerSentiment",
    "check_envelope",
    "index_by_symbol",
    "iter_symbol_sentiments",
    "load_news_sentiment",
    "load_put_call_ratio",
    "normalize_symbol",
    "parse_news_sentiment",
    "parse_put_call_ratio",
    "parse_time_published",
    "project_for_facts",
    "read_budget",
    "read_market_put_call",
    "read_symbol_sentiment",
    "redact",
    "refresh_alpha_vantage_daily",
    "refresh_news_sentiment",
    "refresh_put_call_ratio",
    "reserve_call",
    "settle_call",
]
