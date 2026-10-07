"""Tiingo 일봉 응답의 분할·배당 칸 → `events.v1` (`plan/DAT.md` DAT-13 US 과거 기업행위 원천, source 계열 ``tiingo_actions``).

왜: US 원장의 분할은 Massive 무료 2년(2024-10~)뿐이라 lake 의 2010~2024 원가 이력(Tiingo 원가 `backfill_us_history.py`)과
2024-08~10 KIS 원가 앞쪽의 분할이 계수 없이 단절로 남는다. Tiingo EOD 응답(`tiingo_daily`)은 행마다 ``splitFactor``·
``divCash`` 를 싣는다 — 한 종목 전 이력이 **한 호출**이다. 2026-10-04 원가 백필은 원문을 남기지 않았다(계보에 sha 만,
봉에는 원가만) → 이 원천은 같은 엔드포인트를 다시 부른다(`jobs.backfill_corporate_actions --source tiingo_actions`).

칸의 뜻(Tiingo 공식 문서 "End-of-Day" 응답 칸, 실호출 표본 대조 전):

* ``splitFactor`` — 그 세션에 적용된 분할 계수 = **이후:이전 주식수**(4:1 분할 = 4.0, 1:10 병합 = 0.1). 1 이 아니면 그 세션이
  새 기준의 첫 세션(ex-date)이다. 원장 1층(`normalize.corporate_actions._tiingo`)이 SPLIT/REVERSE_SPLIT 으로 옮긴다.
* ``divCash`` — 그 세션(배당락일)의 주당 현금배당. **통화를 말하지 않는다**(캐나다 상장사의 Massive 배당은 CAD — 2026-10-04
  원장 실측 261행) → 금액은 이 이벤트 payload 에만 두고 원장 행은 배당락일만 싣는다.

행(``events.v1``):

* ``source_id`` = ``tiingo_actions`` · ``event_kind`` = ``CORPORATE_ACTION`` · ``source_event_kind`` = ``TIINGO:split`` |
  ``TIINGO:dividend`` · ``source_event_id`` = ``<kind>:<우리 심볼>:<세션>``(한 세션에 분할과 배당이 함께면 두 사건).
* ``payload`` = ``{"type", "symbol", "ticker"(Tiingo 표기), "row": {"date", "splitFactor"|"divCash"}}`` — 원가·조정값
  (``adj*``)은 싣지 않는다: 가격 정정마다 사건이 바뀐 것처럼 revision 이 쌓이지 않게(조정은 우리 2층이 as-of 로 계산한다).
* 시각: Tiingo 는 공표 시각을 주지 않는다 → **받은 순간**(``EXACT``) — 2014 년 분할이라도 2026 년에 받았으면 그때부터 안다
  (IDEAL_PIT 재생의 과거 뷰는 이 행을 쓰지 않는다). 사건 날짜는 payload 의 세션이다(effective ≠ knowable).
* ``instrument_id`` = 우리 심볼을 사건 날짜에 symbol master 로(`ticker_resolution`), 안 되면 받은 순간 + ``DEGRADED`` +
  ``resolved_at = "RECEIPT"`` — Massive 와 같은 규칙. 판정 못 한 심볼은 행 없음 + 건수.
* 손상된 칸(수치 아님·0 이하 분할 계수·음수 배당)은 행 없음 + 사유 — 0 이나 1 로 바꾸지 않는다.

호출: 한 종목 = 한 호출(``startDate``~``endDate``). 무료 한도 = 시간 50 · 일 1,000 · **월 고유 종목 500** — 쉼은
:class:`PacedTiingo`(기본 75초 = 시간 48), 일 상한·재개는 백필 원장이 맡는다. 키는 헤더로만(`tiingo_daily.TiingoClient`).

판단 권한 0.
"""

from __future__ import annotations

import time
from collections.abc import Callable, Mapping
from dataclasses import dataclass, field
from datetime import date
from decimal import Decimal, InvalidOperation
from typing import Any

from ...normalize.events import event_row
from ..base import CallBudget, ProviderError, RawBatch, RawPayload, RawRequest
from .ticker_resolution import TickerResolver
from .tiingo_daily import TiingoClient, tiingo_ticker

PROVIDER_ID = "tiingo_actions"
PROVIDER_VERSION = "1.0.0"
EVENT_KIND = "CORPORATE_ACTION"
#: 시간 50 한도 안(3600 / 75 = 48).
DEFAULT_MIN_INTERVAL_S = 75.0


class PacedTiingo:
    """:class:`TiingoClient` + 호출 예산 + 최소 간격. 예산이 거짓이면 부르지 않는다(``ProviderError``)."""

    def __init__(
        self,
        client: TiingoClient,
        *,
        budget: CallBudget,
        min_interval_s: float = DEFAULT_MIN_INTERVAL_S,
        monotonic: Callable[[], float] = time.monotonic,
        sleep: Callable[[float], None] = time.sleep,
    ) -> None:
        self._client = client
        self.budget = budget
        self.min_interval_s = min_interval_s
        self._monotonic = monotonic
        self._sleep = sleep
        self._last: float | None = None
        self.calls = 0

    def prices(self, symbol: str, start: date, end: date) -> RawPayload:
        if not self.budget.take():
            raise ProviderError(f"Tiingo 호출 예산 {self.budget.limit}회 소진")
        if self._last is not None:
            wait = self.min_interval_s - (self._monotonic() - self._last)
            if wait > 0:
                self._sleep(wait)
        self.calls += 1
        try:
            return self._client.prices(symbol, start, end)
        finally:
            self._last = self._monotonic()


@dataclass
class NormalizedTiingoActions:
    rows: list[dict[str, Any]] = field(default_factory=list)
    unresolved_symbols: list[str] = field(default_factory=list)
    skipped: list[str] = field(default_factory=list)
    source_revisions: list[str] = field(default_factory=list)
    counts: dict[str, int] = field(default_factory=dict)
    #: Rows whose event-date symbol named another security than the receipt one (DAT-30 reuse).
    receipt_over_event: int = 0


def _number(value: Any) -> Decimal | None:
    """JSON 수치 → 정확한 10진(float 의 최단 표기 그대로). bool·문자·비유한 = None."""
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        return None
    try:
        number = Decimal(str(value))
    except InvalidOperation:
        return None
    return number if number.is_finite() else None


def action_items(rows: Any) -> tuple[list[tuple[str, str, Any]], list[str]]:
    """응답 행 목록 → ``[(종류, 세션, 원문 값)]`` + 행을 못 만든 사유. 1 인 분할 계수·0 인 배당은 사건이 아니다."""
    items: list[tuple[str, str, Any]] = []
    problems: list[str] = []
    if not isinstance(rows, list):
        return items, ["응답이 행 목록이 아니다"]
    for index, row in enumerate(rows):
        if not isinstance(row, Mapping):
            problems.append(f"[{index}] 객체가 아니다")
            continue
        try:
            day = date.fromisoformat(str(row.get("date") or "")[:10]).isoformat()
        except ValueError:
            problems.append(f"[{index}] date {row.get('date')!r} 가 날짜가 아니다")
            continue
        if "splitFactor" in row and row["splitFactor"] is not None:
            factor = _number(row["splitFactor"])
            if factor is None or factor <= 0:
                problems.append(f"{day}: splitFactor {row['splitFactor']!r} 가 양의 수가 아니다")
            elif factor != 1:
                items.append(("split", day, row["splitFactor"]))
        if "divCash" in row and row["divCash"] is not None:
            cash = _number(row["divCash"])
            if cash is None or cash < 0:
                problems.append(f"{day}: divCash {row['divCash']!r} 가 0 이상의 수가 아니다")
            elif cash > 0:
                items.append(("dividend", day, row["divCash"]))
    return items, problems


class TiingoActionsProvider:
    """`ProviderAdapter` 구현 — 한 종목의 ``[start, end]`` 분할·배당."""

    provider_id = PROVIDER_ID
    version = PROVIDER_VERSION

    def __init__(
        self,
        client: PacedTiingo,
        *,
        symbol: str,
        start: date,
        end: date,
        symbol_master: str | None,
        symbol_provider: str = "kis",
    ) -> None:
        if end < start:
            raise ProviderError("Tiingo 기간의 끝이 시작보다 앞이다")
        self._client = client
        self.symbol = symbol.strip().upper()
        self.start, self.end = start, end
        self._resolver = TickerResolver(symbol_master, symbol_provider)
        self.failures: list[str] = []

    @property
    def budget(self) -> CallBudget:
        return self._client.budget

    def fetch(self, request: RawRequest) -> RawBatch:
        if request.market != "US":
            raise ProviderError("Tiingo 기업행위는 US 만 다룬다")
        payload = self._client.prices(self.symbol, self.start, self.end)
        return RawBatch(self.provider_id, self.version, request, (payload,))

    def normalize(self, raw: RawBatch) -> list[dict[str, Any]]:
        return self.normalize_report(raw).rows

    def normalize_report(self, raw: RawBatch) -> NormalizedTiingoActions:
        report = NormalizedTiingoActions(skipped=list(self.failures))
        (payload,) = raw.payloads
        received = int(payload.fetched_at_ns)
        report.source_revisions = [
            f"{PROVIDER_ID}:{raw.request.date_iso}:{payload.endpoint}:{payload.sha256}"
        ]
        items, problems = action_items(payload.body.get("rows"))
        if problems:
            report.skipped.append(
                f"{self.symbol}: 행을 만들지 않은 칸 {len(problems)}개 — "
                + " · ".join(problems[:10])
            )
        if not items:
            return report
        at_event = self._resolver.by_day({(day, self.symbol) for _k, day, _v in items})
        # Tiingo is asked by today's symbol and stamps every past row with it (measured 10-07: Barrick's
        # 2010 dividends under B — Barnes Group's ticker then): always resolve at receipt too (DAT-30).
        at_receipt = self._resolver.by_instant({(received, self.symbol)})
        receipt_bound = 0
        unresolved = 0
        for kind, day, value in items:
            instrument = at_event.get((day, self.symbol))
            receipt = at_receipt.get((received, self.symbol))
            fallback = False
            if receipt is not None and instrument is not None and receipt != instrument:
                instrument = receipt  # the event date names an earlier holder of the symbol
                fallback = True
                report.receipt_over_event += 1
            elif instrument is None:
                instrument = receipt
                fallback = instrument is not None
            if instrument is None:
                unresolved += 1
                continue
            field_name = "splitFactor" if kind == "split" else "divCash"
            event_payload: dict[str, Any] = {
                "type": kind,
                "symbol": self.symbol,
                "ticker": tiingo_ticker(self.symbol),
                "row": {"date": day, field_name: value},
            }
            quality = "HEALTHY"
            if fallback:
                event_payload["resolved_at"] = "RECEIPT"
                quality = "DEGRADED"
                receipt_bound += 1
            report.rows.append(
                event_row(
                    source_id=PROVIDER_ID,
                    source_event_id=f"{kind}:{self.symbol}:{day}",
                    event_kind=EVENT_KIND,
                    source_event_kind=f"TIINGO:{kind}",
                    instrument_id=instrument,
                    payload=event_payload,
                    ingested_at_ns=received,
                    available_at_ns=received,
                    quality=quality,
                )
            )
            report.counts[kind] = report.counts.get(kind, 0) + 1
        if receipt_bound:
            report.skipped.append(
                f"{self.symbol}: 사건 날짜에 symbol master 판정이 없어 받은 순간으로 판정한 행 {receipt_bound}개 — DEGRADED"
                "(US master 이력은 bootstrap 부터)"
            )
        if unresolved:
            report.unresolved_symbols = [f"{self.symbol}:UNKNOWN"]
            report.skipped.append(
                f"{self.symbol}: symbol master 로 판정 못 함 — 사건 {unresolved}개 행 없음"
            )
        return report


__all__ = [
    "DEFAULT_MIN_INTERVAL_S",
    "EVENT_KIND",
    "PROVIDER_ID",
    "PROVIDER_VERSION",
    "NormalizedTiingoActions",
    "PacedTiingo",
    "TiingoActionsProvider",
    "action_items",
]
