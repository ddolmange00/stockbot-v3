"""Massive(구 Polygon.io) 기업행위 — 분할·배당 → `events.v1` (`plan/DAT.md` DAT-13 US · DAT-17 백업 원천 배정).

엔드포인트(공식 문서 https://massive.com/docs/rest/stocks/corporate-actions/splits · …/dividends, 2026-10-03 확인):

* ``GET /stocks/v1/splits`` — 전 종목 분할(``adjustment_type`` = ``forward_split``·``reverse_split``·``stock_dividend``),
  ``execution_date`` 범위 필터(``.gte``·``.lte``), ``limit`` 최대 5000, ``sort``, 다음 쪽 = 응답 ``next_url``.
* ``GET /stocks/v1/dividends`` — 전 종목 현금배당, ``ex_dividend_date`` 범위 필터, 같은 쪽 넘김.
* 둘 다 "Included in all Stocks plans" · **Stocks Basic(무료) 이력 = 2년**(Starter 이상 = 전 이력, 분할 1978-10-25~ ·
  배당 2000-01-15~). 무료 한도 "5 API Calls / Minute".

그래서 종목마다 부르지 않는다 — 날짜 범위 하나에 전 종목, 한 쪽 5000행. 2년치 분할은 몇 쪽, 배당은 수십 쪽 이하
(실호출 전 — 쪽 수는 첫 실행 manifest 로 확인).

인증: ``Authorization: Bearer <key>`` 헤더(문서의 두 방식 중 하나) — 키가 URL·``next_url``·오류 문구·계보에 실리지 않는다.
키는 환경변수 **이름**으로만 받는다(job 의 ``--api-key-env``, 기본 ``POLYGON_API_KEY`` — `env/trade.env` 에 있는 이름,
`docs/research/2026-09-19-data-plane/inventory.md`). ``next_url`` 은 같은 호스트(``https://api.massive.com/``)일 때만 따른다.

행(``events.v1``):

* ``source_id`` = ``massive_ca`` · ``event_kind`` = ``CORPORATE_ACTION`` · ``source_event_kind`` = ``MASSIVE:split`` |
  ``MASSIVE:dividend`` · ``source_event_id`` = ``<kind>:<원천 id>``(id 가 없으면 ``<kind>:<ticker>:<날짜>``).
* ``payload`` = ``{"type", "ticker", "row": 원문 행}`` — 단 ``historical_adjustment_factor``·``split_adjusted_cash_amount``
  는 뺀다: 뒤에 다른 분할이 생길 때마다 바뀌는 **누적 파생값**이라 사건이 바뀌지 않았는데 revision 이 쌓인다(원천의
  조정계수는 우리 2층이 as-of 로 계산한다).
* 시각: 분할은 공표 시각을 주지 않는다 → 받은 순간(``EXACT``). 배당은 ``declaration_date``(``NEXT_SESSION``) — 그 날짜가
  받은 날(미 동부)보다 뒤면 원천 오류라 받은 순간 + ``DEGRADED``.
* ``instrument_id`` = 티커를 **사건 날짜**(효력일·배당락일 정오 ET 무렵)에 symbol master 로 판정. US master 의 이력은
  bootstrap(2026-10-02) 부터라 과거 날짜는 ``UNKNOWN`` 이다 — 그때만 **받은 순간**으로 다시 판정하고, 그렇게 붙인 행은
  ``DEGRADED`` + payload ``resolved_at = "RECEIPT"``(티커 재사용이면 다른 증권일 수 있다는 표시). 그래도 판정 못 한
  티커(우리 마스터 밖 — OTC 등)는 행 없음 + 건수.

판단 권한 0.
"""

from __future__ import annotations

import time
from collections import deque
from collections.abc import Callable, Iterable, Mapping
from dataclasses import dataclass, field
from datetime import UTC, date, datetime, timedelta
from typing import Any
from zoneinfo import ZoneInfo

import httpx
import stockcore

from ...normalize.events import event_row
from ..base import CallBudget, ProviderError, RawBatch, RawPayload, RawRequest, payload_sha256

PROVIDER_ID = "massive_ca"
PROVIDER_VERSION = "1.0.0"
EVENT_KIND = "CORPORATE_ACTION"
BASE_URL = "https://api.massive.com"
PATHS = {"split": "/stocks/v1/splits", "dividend": "/stocks/v1/dividends"}
DATE_FIELDS = {"split": "execution_date", "dividend": "ex_dividend_date"}
KINDS = tuple(PATHS)
PAGE_LIMIT = 5000
#: Stocks Basic 무료 한도("5 API Calls / Minute").
FREE_CALLS_PER_MINUTE = 5
#: Stocks Basic 이력(“2 years”) — 백필 시작일의 기본 하한.
BASIC_HISTORY_DAYS = 730
MAX_PAGES = 200
#: 429 를 받으면 한 번만 이만큼 기다렸다 다시(그래도 429 면 실패 — 다음 실행이 이어 간다).
THROTTLE_WAIT_S = 61.0
DEFAULT_MAX_CALLS = 60
#: 원문 행에서 빼는 누적 파생값(모듈 설명).
VOLATILE_FIELDS = frozenset({"historical_adjustment_factor", "split_adjusted_cash_amount"})
ET = ZoneInfo("America/New_York")
#: manifest 에 이름을 남기는 미판정 티커 수(나머지는 건수만).
MAX_UNRESOLVED_LISTED = 200


class SlidingWindowLimiter:
    """``window_s`` 안에 ``max_calls`` 번까지. 넘으면 가장 오래된 호출이 창을 벗어날 때까지 잔다."""

    def __init__(
        self,
        max_calls: int,
        window_s: float = 60.0,
        *,
        monotonic: Callable[[], float] = time.monotonic,
        sleep: Callable[[float], None] = time.sleep,
    ) -> None:
        if max_calls < 1:
            raise ProviderError("분당 호출 수는 1 이상")
        self.max_calls = max_calls
        self.window_s = window_s
        self._monotonic = monotonic
        self._sleep = sleep
        self._stamps: deque[float] = deque()

    def acquire(self) -> None:
        now = self._monotonic()
        while self._stamps and now - self._stamps[0] >= self.window_s:
            self._stamps.popleft()
        if len(self._stamps) >= self.max_calls:
            wait = self.window_s - (now - self._stamps[0]) + 0.05
            if wait > 0:
                self._sleep(wait)
            now = self._monotonic()
            while self._stamps and now - self._stamps[0] >= self.window_s:
                self._stamps.popleft()
        self._stamps.append(now)


class MassiveClient:
    """Massive REST GET — Bearer 헤더, 분당 한도, 호출 예산(``budget.take()`` 가 거짓이면 부르지 않는다)."""

    provider_id = PROVIDER_ID

    def __init__(
        self,
        api_key: str,
        http: httpx.Client,
        *,
        budget: CallBudget | None = None,
        now_ns: Callable[[], int] = time.time_ns,
        sleep: Callable[[float], None] = time.sleep,
        monotonic: Callable[[], float] = time.monotonic,
        calls_per_minute: int = FREE_CALLS_PER_MINUTE,
    ) -> None:
        if not api_key:
            raise ProviderError("Massive API key is missing")
        self._api_key = api_key
        self._http = http
        self._now_ns = now_ns
        self._sleep = sleep
        self.budget = budget or CallBudget(DEFAULT_MAX_CALLS)
        self.limiter = SlidingWindowLimiter(calls_per_minute, monotonic=monotonic, sleep=sleep)
        self.calls = 0

    def _send(self, url: str, params: Mapping[str, str] | None) -> httpx.Response:
        if not self.budget.take():
            raise ProviderError(f"Massive 호출 예산 {self.budget.limit}회 소진")
        self.limiter.acquire()
        self.calls += 1
        try:
            return self._http.get(
                url,
                params=dict(params) if params else None,
                headers={"Authorization": f"Bearer {self._api_key}"},
                timeout=30.0,
            )
        except httpx.HTTPError:
            raise ProviderError("Massive: transport failed") from None

    def get(
        self, path_or_url: str, params: Mapping[str, str] | None = None
    ) -> tuple[dict[str, Any], str, int]:
        """``(본문, sha256, 수신 시각 ns)``. ``path_or_url`` = ``/stocks/…`` 또는 같은 호스트의 ``next_url``."""
        if path_or_url.startswith("/"):
            url = BASE_URL + path_or_url
        elif path_or_url.startswith(BASE_URL + "/"):
            url = path_or_url
        else:
            raise ProviderError("Massive next_url 이 api.massive.com 이 아니다 — 따르지 않는다")
        label = url[len(BASE_URL) :].split("?", 1)[0]
        response = self._send(url, params)
        if response.status_code == 429:
            self._sleep(THROTTLE_WAIT_S)
            response = self._send(url, params)
        if response.status_code != 200:
            raise ProviderError(f"Massive {label}: HTTP {response.status_code}")
        try:
            body = response.json()
        except ValueError:
            raise ProviderError(f"Massive {label}: invalid JSON") from None
        if not isinstance(body, dict):
            raise ProviderError(f"Massive {label}: body is not an object")
        if body.get("status") != "OK":
            raise ProviderError(f"Massive {label}: status {body.get('status')!r}")
        results = body.get("results", [])
        if not isinstance(results, list) or any(not isinstance(row, dict) for row in results):
            raise ProviderError(f"Massive {label}: results is not a list of objects")
        return body, payload_sha256(body), int(self._now_ns())

    def list_all(
        self, kind: str, start: date, end: date
    ) -> tuple[list[dict[str, Any]], list[str], int]:
        """``[start, end]`` (효력일·배당락일)의 전 종목 행 — ``next_url`` 끝까지. ``(행, 쪽별 계보, 마지막 수신 ns)``."""
        if end < start:
            raise ValueError("end precedes start")
        field_name = DATE_FIELDS[kind]
        params: Mapping[str, str] | None = {
            f"{field_name}.gte": start.isoformat(),
            f"{field_name}.lte": end.isoformat(),
            "limit": str(PAGE_LIMIT),
            "sort": f"{field_name}.asc",
        }
        target = PATHS[kind]
        rows: list[dict[str, Any]] = []
        revisions: list[str] = []
        received = 0
        for page in range(1, MAX_PAGES + 1):
            body, sha, received = self.get(target, params)
            revisions.append(f"massive:{kind}:{start.isoformat()}~{end.isoformat()}:{page}:{sha}")
            rows.extend(body.get("results", []))
            next_url = body.get("next_url")
            if not next_url:
                return rows, revisions, received
            target, params = str(next_url), None
        raise ProviderError(f"Massive {kind}: {MAX_PAGES}쪽을 넘는다 — 기간을 줄여 다시")


@dataclass
class NormalizedMassive:
    rows: list[dict[str, Any]] = field(default_factory=list)
    unresolved_symbols: list[str] = field(default_factory=list)
    skipped: list[str] = field(default_factory=list)
    source_revisions: list[str] = field(default_factory=list)
    counts: dict[str, int] = field(default_factory=dict)


def _event_instant(day: str) -> int:
    """사건 날짜의 정오(미 동부) — 그날의 티커 판정 시각."""
    local = datetime.fromisoformat(day).replace(hour=12, tzinfo=ET)
    return int(local.timestamp()) * 1_000_000_000


def _day(value: Any) -> str | None:
    text = str(value or "").strip()
    try:
        return date.fromisoformat(text).isoformat() if text else None
    except ValueError:
        return None


class MassiveCorporateActionsProvider:
    """`ProviderAdapter` 구현 — ``[start, end]`` 의 분할·배당(전 종목)."""

    provider_id = PROVIDER_ID
    version = PROVIDER_VERSION

    def __init__(
        self,
        client: MassiveClient,
        *,
        symbol_master: str | None,
        start: date,
        end: date,
        kinds: Iterable[str] = KINDS,
        symbol_provider: str = "kis",
    ) -> None:
        self._client = client
        self.symbol_master = symbol_master
        self.symbol_provider = symbol_provider
        self.start, self.end = start, end
        self.kinds = tuple(kinds)
        if not self.kinds or set(self.kinds) - set(KINDS):
            raise ProviderError(f"Massive 종류는 {KINDS} 중에서: {self.kinds}")
        if end < start:
            raise ProviderError("Massive 기간의 끝이 시작보다 앞이다")
        self.failures: list[str] = []

    @property
    def budget(self) -> CallBudget:
        return self._client.budget

    def fetch(self, request: RawRequest) -> RawBatch:
        if request.market != "US":
            raise ProviderError("Massive 는 US 만 다룬다")
        payloads = []
        for kind in self.kinds:
            rows, revisions, received = self._client.list_all(kind, self.start, self.end)
            params = {"from": self.start.isoformat(), "to": self.end.isoformat()}
            body = {"results": rows, "page_revisions": revisions}
            payloads.append(RawPayload(kind, params, body, payload_sha256(body), received))
        return RawBatch(self.provider_id, self.version, request, tuple(payloads))

    def normalize(self, raw: RawBatch) -> list[dict[str, Any]]:
        return self.normalize_report(raw).rows

    def normalize_report(self, raw: RawBatch) -> NormalizedMassive:
        report = NormalizedMassive(skipped=list(self.failures))
        items: list[tuple[str, dict[str, Any], int]] = []
        no_date = 0
        for payload in raw.payloads:
            if payload.endpoint not in PATHS:
                raise ValueError(f"모르는 응답: {payload.endpoint}")
            report.source_revisions.extend(payload.body.get("page_revisions", []))
            for row in payload.body.get("results", []):
                if (
                    not _day(row.get(DATE_FIELDS[payload.endpoint]))
                    or not str(row.get("ticker") or "").strip()
                ):
                    no_date += 1
                    continue
                items.append((payload.endpoint, row, payload.fetched_at_ns))
        if no_date:
            report.skipped.append(f"티커·효력일(배당락일) 없는 행 {no_date}개 — 행 없음")
        at_event = self._resolve_by_day(
            {
                (_day(row[DATE_FIELDS[kind]]) or "", str(row["ticker"]).strip())
                for kind, row, _r in items
            }
        )
        late = {
            (received, str(row["ticker"]).strip())
            for kind, row, received in items
            if (_day(row[DATE_FIELDS[kind]]), str(row["ticker"]).strip()) not in at_event
        }
        at_receipt = self._resolve_by_instant(late)
        unresolved: dict[str, str] = {}
        receipt_bound = 0
        seen: set[str] = set()
        for kind, row, received in items:
            ticker = str(row["ticker"]).strip()
            day = _day(row[DATE_FIELDS[kind]]) or ""
            instrument = at_event.get((day, ticker))
            fallback = False
            if instrument is None:
                instrument = at_receipt.get((received, ticker))
                fallback = instrument is not None
            if instrument is None:
                unresolved.setdefault(ticker, "UNKNOWN")
                continue
            identity = f"{kind}:{row.get('id') or f'{ticker}:{day}'}"
            if identity in seen:
                continue  # 쪽이 겹쳐 같은 행이 두 번 — 한 사건
            seen.add(identity)
            payload: dict[str, Any] = {
                "type": kind,
                "ticker": ticker,
                "row": {k: v for k, v in sorted(row.items()) if k not in VOLATILE_FIELDS},
            }
            quality = "HEALTHY"
            if fallback:
                payload["resolved_at"] = "RECEIPT"
                quality = "DEGRADED"
                receipt_bound += 1
            available: dict[str, Any] = {"available_at_ns": received}
            declared = _day(row.get("declaration_date")) if kind == "dividend" else None
            if declared is not None:
                received_day = (
                    datetime.fromtimestamp(received / 1_000_000_000, ET).date().isoformat()
                )
                if declared <= received_day:
                    available = {"available_date": declared}
                else:
                    quality = "DEGRADED"
                    payload["declaration_after_receipt"] = True
            report.rows.append(
                event_row(
                    source_id=PROVIDER_ID,
                    source_event_id=identity,
                    event_kind=EVENT_KIND,
                    source_event_kind=f"MASSIVE:{kind}",
                    instrument_id=instrument,
                    payload=payload,
                    ingested_at_ns=received,
                    quality=quality,
                    **available,
                )
            )
            report.counts[kind] = report.counts.get(kind, 0) + 1
        if receipt_bound:
            report.skipped.append(
                f"사건 날짜에 symbol master 판정이 없어 받은 순간으로 판정한 행 {receipt_bound}개 — DEGRADED"
                "(US master 이력은 bootstrap 부터)"
            )
        if unresolved:
            names = sorted(unresolved)
            report.unresolved_symbols = [
                f"{t}:{unresolved[t]}" for t in names[:MAX_UNRESOLVED_LISTED]
            ]
            report.skipped.append(
                f"symbol master 로 판정 못 한 티커 {len(names)}개(우리 유니버스 밖 포함) — 행 없음"
                + (
                    f", 앞 {MAX_UNRESOLVED_LISTED}개만 이름"
                    if len(names) > MAX_UNRESOLVED_LISTED
                    else ""
                )
            )
        report.source_revisions = sorted(set(report.source_revisions))
        return report

    def _resolve_batch(self, symbols: list[str], at_ns: int) -> dict[str, str]:
        if not self.symbol_master or not symbols:
            return {}
        verdicts = stockcore.symbol_resolve(
            self.symbol_master, "US", symbols, provider=self.symbol_provider, at_ns=at_ns
        )
        if len(verdicts) != len(symbols):
            raise RuntimeError("symbol_resolve 가 요청과 다른 개수를 돌려줬다")
        out = {}
        for symbol, verdict in zip(symbols, verdicts, strict=True):
            instrument = verdict.get("instrument_id")
            if verdict.get("status") == "RESOLVED" and isinstance(instrument, str):
                if not instrument.startswith("US-"):
                    raise ValueError("symbol master 가 canonical US id 가 아닌 값을 돌려줬다")
                out[symbol] = instrument
        return out

    def _resolve_by_day(self, pairs: set[tuple[str, str]]) -> dict[tuple[str, str], str]:
        by_day: dict[str, list[str]] = {}
        for day, ticker in pairs:
            by_day.setdefault(day, []).append(ticker)
        out: dict[tuple[str, str], str] = {}
        for day in sorted(by_day):
            tickers = sorted(set(by_day[day]))
            for ticker, instrument in self._resolve_batch(tickers, _event_instant(day)).items():
                out[(day, ticker)] = instrument
        return out

    def _resolve_by_instant(self, pairs: set[tuple[int, str]]) -> dict[tuple[int, str], str]:
        by_instant: dict[int, list[str]] = {}
        for at_ns, ticker in pairs:
            by_instant.setdefault(at_ns, []).append(ticker)
        out: dict[tuple[int, str], str] = {}
        for at_ns in sorted(by_instant):
            tickers = sorted(set(by_instant[at_ns]))
            for ticker, instrument in self._resolve_batch(tickers, at_ns).items():
                out[(at_ns, ticker)] = instrument
        return out


def default_window(today: date, *, back_days: int, ahead_days: int) -> tuple[date, date]:
    """일상 수집 창 — ``today - back_days`` ~ ``today + ahead_days``."""
    return today - timedelta(days=back_days), today + timedelta(days=ahead_days)


def basic_history_start(today: date) -> date:
    """Stocks Basic 이 주는 가장 이른 날(2년)."""
    return today - timedelta(days=BASIC_HISTORY_DAYS)


def utc_date_of(at_ns: int) -> date:
    return datetime.fromtimestamp(at_ns / 1_000_000_000, UTC).date()


__all__ = [
    "BASE_URL",
    "BASIC_HISTORY_DAYS",
    "DEFAULT_MAX_CALLS",
    "EVENT_KIND",
    "FREE_CALLS_PER_MINUTE",
    "KINDS",
    "PAGE_LIMIT",
    "PATHS",
    "PROVIDER_ID",
    "PROVIDER_VERSION",
    "VOLATILE_FIELDS",
    "MassiveClient",
    "MassiveCorporateActionsProvider",
    "NormalizedMassive",
    "SlidingWindowLimiter",
    "basic_history_start",
    "default_window",
    "utc_date_of",
]
