"""Alpha Vantage ``EARNINGS_ESTIMATES``(연간·분기 EPS·매출 추정 + 7/30/60/90일 전 값 = revision 이력) → lake ``events``
(DAT-24 US ⑥, 관측 전용 · 가중 0).

* 키 = 환경변수 **이름**(``ALPHA_VANTAGE_API_KEY``)이 지목한 값 — 쿼리에만 싣고(발행처가 쿼리 키만 받는다) 오류·계보·manifest
  어디에도 옮기지 않는다(`public_http` 오류 문구 = 호스트·경로·상태뿐).
* **예산**: 무료 하루 25회는 기존 Alpha Vantage 원장(``state/alpha_vantage_budget.json``, `stockbot.markets.us.sources.
  alpha_vantage.reserve_call`/``settle_call`` — 레거시 뉴스·풋콜 수집과 같은 파일·잠금)을 **주입받아** 쓴다(이 패키지는
  ``stockbot`` 을 import 하지 않는다 — 원장 어댑터는 data_jobs 래퍼가 넘긴다). 원장 없이는 부르지 않는다. 부르기 **전에**
  예약하고(충돌·크래시 = 쓴 것으로 남는다), 끝나면 결과를 적는다. 발행처는 한도·오류도 HTTP 200 본문(``Note``·
  ``Information``·``Error Message``)으로 주므로 그 키가 보이면 실패로 적고, 한도 문구면 남은 종목을 부르지 않는다.
* 대상 순서 = 호출자가 준 순서(래퍼: 보유 → 후보 → 관심 → 유니버스). 예산이 끝나면 남은 종목 = 사유.
* 행 = 종목·수신 한 번의 스냅샷: ``events`` ``EARNINGS_ESTIMATE_SNAPSHOT``, ``source_event_id`` = ``EARNINGS_ESTIMATES:<심볼>``
  — 같은 종목의 다음 수신이 내용이 같으면 재관측, 다르면 **다음 revision**(``supersedes``) → 추정치 판본 이력이 append-only 로
  쌓인다. payload = 응답 원문(소수는 원문 숫자 표기 문자열). 가용 시각 = 수신 순간(EXACT) — 발행처가 갱신 시각을 주지 않는다.
* 라이선스: 발행처 약관 §2.a — 개인 투자 분석·연구·모니터링 허용, 재배포 금지(레거시 모듈의 ``REDISTRIBUTION_ALLOWED=False``
  판정을 그대로 따른다). 데스크 내부 표시까지만.
"""

from __future__ import annotations

import json
from collections.abc import Callable, Sequence
from typing import Any, Protocol

from ...normalize.events import event_row
from ..base import ProviderError
from ..open_data import Collected, Pending
from ..public_http import PublicHttp

SOURCE_ID = "alpha_vantage"
PROVIDER_VERSION = "1.0.0"
URL = "https://www.alphavantage.co/query"
FUNCTION = "EARNINGS_ESTIMATES"
EVENT_KIND = "EARNINGS_ESTIMATE_SNAPSHOT"
ENVELOPE_ERRORS = ("Error Message", "Note", "Information")
#: 발행처 한도 문구의 흔적(대소문자 무시) — 보이면 남은 종목을 부르지 않는다.
LIMIT_WORDS = ("rate limit", "api call frequency", "requests per day", "premium")


class BudgetLedger(Protocol):
    """기존 원장 어댑터 — ``reserve`` = 부르기 전 예약(거절이면 (False, 사유)), ``settle`` = 결과 기록."""

    def reserve(self, function: str) -> tuple[bool, str | None]: ...

    def settle(self, function: str, outcome: str) -> None: ...


class AvEstimatesSource:
    def __init__(
        self,
        http: PublicHttp,
        *,
        api_key: str,
        symbols: Sequence[str],
        ledger: BudgetLedger | None,
        now_ns: Callable[[], int],
    ) -> None:
        if not api_key:
            raise ProviderError("Alpha Vantage 키 환경변수가 비었다")
        if ledger is None:
            raise ProviderError(
                "예산 원장 어댑터 없음 — data_jobs 래퍼(open_data --phase us_av_est)로 실행한다"
            )
        self._http = http
        self._key = api_key
        self._symbols = [s.strip().upper() for s in symbols if s.strip()]
        self._ledger = ledger
        self._now_ns = now_ns

    def collect(self) -> Collected:
        out = Collected(SOURCE_ID, "US")
        if not self._symbols:
            raise ProviderError("물을 종목이 0")
        done = attempted = 0
        for index, symbol in enumerate(self._symbols):
            allowed, reason = self._ledger.reserve(FUNCTION)
            if not allowed:
                out.note(
                    f"alpha_vantage: 예산 거절({reason}) — 남은 {len(self._symbols) - index}종목 미수집: "
                    + ",".join(self._symbols[index : index + 20])
                )
                break
            attempted += 1
            try:
                fetched = self._http.get(
                    URL, params={"function": FUNCTION, "symbol": symbol, "apikey": self._key}
                )
            except ProviderError as exc:
                self._ledger.settle(FUNCTION, "TRANSPORT_ERROR")
                out.note(f"alpha_vantage: {symbol} 실패 — {exc}")
                continue
            try:
                body = json.loads((fetched.body or b"").decode("utf-8"), parse_float=str)
            except (UnicodeDecodeError, ValueError):
                self._ledger.settle(FUNCTION, "RESPONSE_SHAPE_ERROR")
                out.note(f"alpha_vantage: {symbol} 응답이 JSON 이 아니다")
                continue
            envelope = _envelope_error(body)
            if envelope is not None:
                envelope = envelope.replace(self._key, "***")
                self._ledger.settle(FUNCTION, "UPSTREAM_LIMIT_OR_ERROR")
                out.note(f"alpha_vantage: {symbol} 발행처 거절 — {envelope[:160]}")
                if any(word in envelope.lower() for word in LIMIT_WORDS):
                    out.note(
                        f"alpha_vantage: 한도 문구 — 남은 {len(self._symbols) - index - 1}종목은 부르지 않는다"
                    )
                    break
                continue
            self._ledger.settle(FUNCTION, "OK")
            done += 1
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
        out.note(f"alpha_vantage: 성공 {done}/{len(self._symbols)}종목")
        if done == 0 and attempted:
            out.failure = f"alpha_vantage: {attempted}번 불러 하나도 받지 못했다"

        out.calls = self._http.calls
        return out


def _envelope_error(body: Any) -> str | None:
    if not isinstance(body, dict):
        return "응답이 객체가 아니다"
    for key in ENVELOPE_ERRORS:
        message = body.get(key)
        if isinstance(message, str) and message.strip():
            return f"{key}: {message.strip()}"
    return None


__all__ = [
    "EVENT_KIND",
    "FUNCTION",
    "PROVIDER_VERSION",
    "SOURCE_ID",
    "AvEstimatesSource",
    "BudgetLedger",
]
