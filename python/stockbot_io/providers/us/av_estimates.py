"""Alpha Vantage ``EARNINGS_ESTIMATES``(연간·분기 EPS·매출 추정 + 7/30/60/90일 전 값 = revision 이력) → lake ``events``
(DAT-24 US ⑥, 관측 전용 · 가중 0).

* 키 = 환경변수 **이름**(``ALPHA_VANTAGE_API_KEY``)이 지목한 값 — 쿼리에만 싣고(발행처가 쿼리 키만 받는다) 오류·계보·manifest
  어디에도 옮기지 않는다(`public_http` 오류 문구 = 호스트·경로·상태뿐).
* **무료 한도**(2026-10-03 실독): support 페이지 "25 API requests per day", premium 페이지 "standard API usage limit (25 API
  requests per day)" — 일 상한만 문서에 있다. 분·초 한도 문구는 문서에 없고 **응답 본문**에만 온다: 첫 실호출(2026-10-03
  20:29 KST)의 두 번째 호출이 ``Information: … Please consider spreading out your free API requests more sparingly (1 request
  per second)`` 로 거절됐다(호출 간격 1.0초 = 앞 호출 *시작* 기준이라 응답이 늦으면 서버 도착 간격이 1초보다 짧아진다).
  그래서: 호출 사이 :data:`MIN_INTERVAL_S` (2초, 시작 기준) · 초당 한도 문구 = :data:`BURST_WAITS_S` 만큼 쉬고 같은 종목을
  다시(재시도마다 원장 예약 — 거절된 호출도 발행처 하루치에 들어갔을 수 있다) · 일 한도 문구 = 그날(UTC) 멈춤 + 진행 기록에
  남겨 같은 날 다음 실행은 부르지 않는다 · premium 문구 = 이 함수가 무료가 아니다 → 멈춤.
* **예산**: 기존 Alpha Vantage 원장(``state/alpha_vantage_budget.json``, `stockbot.markets.us.sources.alpha_vantage.
  reserve_call`/``settle_call`` — 레거시 뉴스·풋콜 수집과 같은 파일·잠금, UTC 날짜별)을 **주입받아** 쓴다(이 패키지는
  ``stockbot`` 을 import 하지 않는다 — 원장 어댑터는 data_jobs 래퍼가 넘긴다). 원장 없이는 부르지 않는다. 부르기 **전에**
  예약하고(충돌·크래시 = 쓴 것으로 남는다), 끝나면 결과를 적는다. 발행처는 한도·오류도 HTTP 200 본문(``Note``·
  ``Information``·``Error Message``)으로 준다.
* **실행 간 이어가기**: 진행 기록(``--av-progress``, 기본 ``<state>/open_data/av_estimates/progress.json``)에 종목마다 마지막
  성공·영구 오류 시각을 남긴다. 순서 = 호출자가 준 순서(래퍼: 보유 → 후보 → 관심 → 유니버스) 중 **신선 창**
  (``--fresh-days``, 기본 7일) 안에 받은 종목을 뺀 것 — 하루 20회로 146종목을 약 7일에 한 바퀴 돌고, 한도로 멈춘 다음 실행은
  남은 종목부터 이어 간다. 한도 거절은 시도로 치지 않는다(다시 부른다).
* 행 = 종목·수신 한 번의 스냅샷: ``events`` ``EARNINGS_ESTIMATE_SNAPSHOT``, ``source_event_id`` = ``EARNINGS_ESTIMATES:<심볼>``
  — 같은 종목의 다음 수신이 내용이 같으면 재관측, 다르면 **다음 revision**(``supersedes``) → 추정치 판본 이력이 append-only 로
  쌓인다. payload = 응답 원문(소수는 원문 숫자 표기 문자열). 가용 시각 = 수신 순간(EXACT) — 발행처가 갱신 시각을 주지 않는다.
* 라이선스: 발행처 약관 §2.a — 개인 투자 분석·연구·모니터링 허용, 재배포 금지(레거시 모듈의 ``REDISTRIBUTION_ALLOWED=False``
  판정을 그대로 따른다). 데스크 내부 표시까지만.
"""

from __future__ import annotations

import json
import time
from collections.abc import Callable, Sequence
from datetime import UTC, datetime
from pathlib import Path
from typing import Any, Protocol

from ...fsio import atomic_write_json, read_json
from ...normalize.events import event_row
from ..base import ProviderError
from ..open_data import Collected, Pending
from ..public_http import PublicHttp

SOURCE_ID = "alpha_vantage"
PROVIDER_VERSION = "1.1.0"
URL = "https://www.alphavantage.co/query"
FUNCTION = "EARNINGS_ESTIMATES"
EVENT_KIND = "EARNINGS_ESTIMATE_SNAPSHOT"
ENVELOPE_ERRORS = ("Error Message", "Note", "Information")
#: 호출 사이 최소 간격(앞 호출 시작 기준). 발행처 응답의 "1 request per second" 위에 응답 지연 여유.
MIN_INTERVAL_S = 2.0
#: 초당 한도 문구 뒤 같은 종목 재시도 전 대기(재시도 수 = 길이).
BURST_WAITS_S = (5.0, 20.0)
DEFAULT_FRESH_DAYS = 7
PROGRESS_SCHEMA = "av_estimates_progress.v1"
#: 결과 분류(원장 ``settle`` 에도 이 이름). ``ERROR`` 만 종목 단위(없는 심볼 등)라 신선 창 동안 다시 묻지 않고, 나머지
#: 거절은 실행을 멈추되 종목을 기록하지 않는다(키 오류·모르는 공지로 146종목을 7일 동안 건너뛰지 않게).
OK, BURST, DAILY, PREMIUM, KEY, NOTICE, ERROR = (
    "OK",
    "UPSTREAM_BURST_LIMIT",
    "UPSTREAM_DAILY_LIMIT",
    "UPSTREAM_PREMIUM_ONLY",
    "UPSTREAM_KEY_REJECTED",
    "UPSTREAM_NOTICE",
    "UPSTREAM_ERROR",
)


class BudgetLedger(Protocol):
    """기존 원장 어댑터 — ``reserve`` = 부르기 전 예약(거절이면 (False, 사유)), ``settle`` = 결과 기록."""

    def reserve(self, function: str) -> tuple[bool, str | None]: ...

    def settle(self, function: str, outcome: str) -> None: ...


def classify(envelope: str) -> str:
    """발행처 봉투(``<키>: <문구>``) → 결과. 초당 문구에도 "premium plans" 가 들어 있어 순서가 중요하다(초당 → 일 → premium)."""
    text = envelope.lower()
    if "per second" in text or "sparingly" in text:
        return BURST
    if "per day" in text or "daily" in text or "rate limit is" in text:
        return DAILY
    if "premium endpoint" in text or "premium function" in text:
        return PREMIUM
    if "apikey" in text or "api key" in text:
        return KEY
    if text.startswith("error message:"):
        return ERROR
    return NOTICE


def utc_day(at_ns: int) -> str:
    return datetime.fromtimestamp(at_ns / 1e9, UTC).date().isoformat()


class Progress:
    """종목별 마지막 결과(성공·영구 오류)와 발행처 일 한도에 닿은 UTC 날짜. 파일이 없거나 깨졌으면 빈 기록."""

    def __init__(self, path: Path | None) -> None:
        self.path = path
        doc = read_json(path) if path is not None else None
        valid = isinstance(doc, dict) and doc.get("schema") == PROGRESS_SCHEMA
        self.symbols: dict[str, dict[str, Any]] = dict(doc["symbols"]) if valid else {}
        self.daily_limit_day: str | None = doc.get("daily_limit_utc_date") if valid else None

    def fresh(self, symbol: str, now_ns: int, window_ns: int) -> bool:
        last = self.symbols.get(symbol, {}).get("settled_at_ns")
        return last is not None and now_ns - int(last) < window_ns

    def mark(self, symbol: str, outcome: str, at_ns: int) -> None:
        self.symbols[symbol] = {"outcome": outcome, "settled_at_ns": at_ns}
        self.save()

    def hit_daily_limit(self, at_ns: int) -> None:
        self.daily_limit_day = utc_day(at_ns)
        self.save()

    def save(self) -> None:
        if self.path is None:
            return
        atomic_write_json(
            self.path,
            {
                "schema": PROGRESS_SCHEMA,
                "daily_limit_utc_date": self.daily_limit_day,
                "symbols": self.symbols,
            },
        )


class AvEstimatesSource:
    def __init__(
        self,
        http: PublicHttp,
        *,
        api_key: str,
        symbols: Sequence[str],
        ledger: BudgetLedger | None,
        now_ns: Callable[[], int],
        progress: Path | None = None,
        fresh_days: int = DEFAULT_FRESH_DAYS,
        sleep: Callable[[float], None] = time.sleep,
    ) -> None:
        if not api_key:
            raise ProviderError("Alpha Vantage 키 환경변수가 비었다")
        if ledger is None:
            raise ProviderError(
                "예산 원장 어댑터 없음 — data_jobs 래퍼(open_data --phase us_av_est)로 실행한다"
            )
        if fresh_days < 0:
            raise ProviderError("--fresh-days 는 0 이상")
        self._http = http
        self._key = api_key
        self._symbols = list(dict.fromkeys(s.strip().upper() for s in symbols if s.strip()))
        self._ledger = ledger
        self._now_ns = now_ns
        self._progress = Progress(progress)
        self._window_ns = fresh_days * 86_400 * 1_000_000_000
        self._sleep = sleep

    def _call(self, symbol: str) -> tuple[str, Any, str | None]:
        """한 번 예약하고 부른다 → (결과, 본문 또는 Fetched, 문구). 예약 거절 = ``("BUDGET", None, 사유)``."""
        allowed, reason = self._ledger.reserve(FUNCTION)
        if not allowed:
            return "BUDGET", None, reason
        try:
            fetched = self._http.get(
                URL, params={"function": FUNCTION, "symbol": symbol, "apikey": self._key}
            )
        except ProviderError as exc:
            self._ledger.settle(FUNCTION, "TRANSPORT_ERROR")
            return "TRANSPORT_ERROR", None, str(exc)
        try:
            body = json.loads((fetched.body or b"").decode("utf-8"), parse_float=str)
        except (UnicodeDecodeError, ValueError):
            self._ledger.settle(FUNCTION, "RESPONSE_SHAPE_ERROR")
            return "RESPONSE_SHAPE_ERROR", None, "응답이 JSON 이 아니다"
        envelope = _envelope_error(body)
        if envelope is not None:
            outcome = classify(envelope)
            self._ledger.settle(FUNCTION, outcome)
            return outcome, None, envelope.replace(self._key, "***")[:200]
        self._ledger.settle(FUNCTION, OK)
        return OK, (body, fetched), None

    def collect(self) -> Collected:
        out = Collected(SOURCE_ID, "US")
        if not self._symbols:
            raise ProviderError("물을 종목이 0")
        now = int(self._now_ns())
        if self._progress.daily_limit_day == utc_day(now):
            out.note(
                f"alpha_vantage: 발행처 일 한도에 오늘(UTC {utc_day(now)}) 이미 닿았다 — 부르지 않는다(다음 UTC 날짜에 이어 감)"
            )
            out.calls = self._http.calls
            return out
        due = [s for s in self._symbols if not self._progress.fresh(s, now, self._window_ns)]
        fresh = len(self._symbols) - len(due)
        out.note(
            f"alpha_vantage: 대상 {len(self._symbols)} · 신선 창 안이라 건너뜀 {fresh} · 이번 차례 {len(due)}"
        )
        done = attempted = 0
        stop: str | None = None
        stopped_at = len(due)
        for index, symbol in enumerate(due):
            stopped_at = index
            waits = list(BURST_WAITS_S)
            while True:
                outcome, payload, message = self._call(symbol)
                if outcome == BURST and waits:
                    wait = waits.pop(0)
                    out.note(f"alpha_vantage: {symbol} 초당 한도 문구 — {wait:.0f}초 쉬고 다시")
                    self._sleep(wait)
                    continue
                break
            if outcome == "BUDGET":
                stop = f"예산 거절({message})"
                break
            attempted += 1
            if outcome == OK:
                body, fetched = payload
                done += 1
                self._progress.mark(symbol, OK, fetched.received_ns)
                self._pending(out, symbol, body, fetched)
                continue
            out.note(f"alpha_vantage: {symbol} 발행처 거절({outcome}) — {message}")
            if outcome == DAILY:
                self._progress.hit_daily_limit(int(self._now_ns()))
                stop = "발행처 일 한도 문구 — 오늘(UTC)은 더 부르지 않는다"
                break
            if outcome in (PREMIUM, KEY, NOTICE):
                stop = {
                    PREMIUM: "premium 전용 문구 — 이 함수는 무료 키로 받을 수 없다",
                    KEY: "키 거절 문구 — 키를 확인한다",
                    NOTICE: "모르는 발행처 공지 — 원문을 보고 판정한다",
                }[outcome]
                break
            if outcome == BURST:
                stop = (
                    f"초당 한도 문구가 {len(BURST_WAITS_S)}번 재시도 뒤에도 — 다음 실행이 이어 간다"
                )
                break
            if outcome == ERROR:
                # 종목 단위 거절(없는 심볼·자료 없음) — 신선 창 동안 다시 묻지 않는다.
                self._progress.mark(symbol, ERROR, int(self._now_ns()))
        if stop is not None:
            left = due[stopped_at:]  # 멈춘 종목도 받지 못했다 — 다음 실행의 첫 차례
            out.note(
                f"alpha_vantage: {stop} — 남은 {len(left)}종목 다음 실행: " + ",".join(left[:20])
            )
        out.note(f"alpha_vantage: 성공 {done}/{len(due)}종목(이번 차례)")
        if done == 0 and attempted:
            out.failure = f"alpha_vantage: {attempted}종목을 불러 하나도 받지 못했다"
        out.calls = self._http.calls
        return out

    def _pending(self, out: Collected, symbol: str, body: Any, fetched: Any) -> None:
        revision = f"{SOURCE_ID}:{FUNCTION}:{symbol}:{fetched.sha256[:16]}"
        out.revisions.append(revision)
        received = fetched.received_ns

        def make(ids, body=body, symbol=symbol, received=received, revision=revision):
            row = event_row(
                source_id=SOURCE_ID,
                source_event_id=f"{FUNCTION}:{symbol}",
                event_kind=EVENT_KIND,
                source_event_kind=FUNCTION,
                instrument_id=ids[0],
                payload=body,
                ingested_at_ns=received,
                available_at_ns=received,
            )
            row["_rev"] = revision
            return [row]

        out.pending.append(Pending("events", ((symbol, None),), make, (True,), f"av:{symbol}"))


def _envelope_error(body: Any) -> str | None:
    if not isinstance(body, dict):
        return "응답이 객체가 아니다"
    for key in ENVELOPE_ERRORS:
        message = body.get(key)
        if isinstance(message, str) and message.strip():
            return f"{key}: {message.strip()}"
    return None


__all__ = [
    "BURST_WAITS_S",
    "DEFAULT_FRESH_DAYS",
    "EVENT_KIND",
    "FUNCTION",
    "MIN_INTERVAL_S",
    "PROGRESS_SCHEMA",
    "PROVIDER_VERSION",
    "SOURCE_ID",
    "AvEstimatesSource",
    "BudgetLedger",
    "Progress",
    "classify",
]
