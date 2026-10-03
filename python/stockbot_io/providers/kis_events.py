"""KIS 시세 키의 관측 전용 **사건형** 계열 → `events.v1` (`plan/DAT.md` DAT-24, 매매 가중 0).

| provider | 시장 | TR | 사건 | 부르는 단위 |
|---|---|---|---|---|
| ``kis_vi`` | KR | ``FHPST01390000`` 변동성완화장치(VI) 현황 | ``VI_TRIGGER`` | 영업일마다(전 종목, ``tr_cont`` 연속조회) |
| ``kis_us_rights`` | US | ``HHDFS78330900`` 해외주식 권리종합 | ``CORPORATE_RIGHT`` | 종목마다(유니버스 · 기간 = 앞 ``back_days`` ~ 뒤 ``ahead_days``) |

**응답 필드 이름은 실호출 전이다** — 예탁원 일정(`kis_ksd_schedule`)과 같은 원칙으로 행을 해석하지 않고 원문 그대로
payload 에 싣는다. 쓰는 칸은 종목코드 하나(VI = :data:`VI_SYMBOL_FIELDS` 중 처음 있는 6자리) 또는 요청한 심볼(권리).

* ``source_event_id`` = ``<TR>:<(요청 날짜·심볼 + 행 원문) 정규 JSON sha256 앞 32자>`` — 원천이 고유 번호를 주지 않는다.
  같은 행을 다시 받으면 재관측, 칸 하나라도 바뀌면 새 사건(무엇이 무엇을 고쳤는지 원문이 말하지 않아 잇지 않는다).
* 시각: 원천이 게시 시각을 주지 않는다 → 처음 받은 순간(``EXACT``). VI 발동 시각·권리 기준일은 payload 의 원문 칸
  (``occurred_at_ns`` = None — 칸 이름을 모르는 채 시각을 지어내지 않는다).
* ``instrument_id`` = symbol master 영구 id — 수집 시작 순간에 판정(권리는 유니버스의 거래소 venue 로). 판정 실패는 행
  없음 + 사유.

판단 권한 0.
"""

from __future__ import annotations

import hashlib
import re
import time
from collections.abc import Callable, Mapping, Sequence
from dataclasses import dataclass, field
from datetime import date, timedelta
from typing import Any

from ..normalize.events import canonical_json, event_row
from .base import CallBudget, ProviderError, RawBatch, RawPayload, RawRequest, payload_sha256
from .kis import KisQuoteClient
from .symbols import resolve_many

VI = ("/uapi/domestic-stock/v1/quotations/inquire-vi-status", "FHPST01390000")
RIGHTS = ("/uapi/overseas-price/v1/quotations/rights-by-ice", "HHDFS78330900")
PROVIDER_VERSION = "1.0.0"
#: VI 응답의 종목코드 칸 후보(앞의 것부터 — 실호출 전).
VI_SYMBOL_FIELDS = ("mksc_shrn_iscd", "stck_shrn_iscd", "shrn_iscd")
ROWS_KEYS = ("output", "output1")
MAX_PAGES = 50
DEFAULT_MAX_CALLS = {"kis_vi": 200, "kis_us_rights": 400}
MAX_CONSECUTIVE_FAILURES = 5


@dataclass
class NormalizedKisEvents:
    rows: list[dict[str, Any]] = field(default_factory=list)
    unresolved_symbols: list[str] = field(default_factory=list)
    skipped: list[str] = field(default_factory=list)
    source_revisions: list[str] = field(default_factory=list)
    counts: dict[str, int] = field(default_factory=dict)


def row_digest(scope: Mapping[str, Any], row: Mapping[str, Any]) -> str:
    return hashlib.sha256(
        canonical_json({"scope": dict(scope), "row": dict(row)}).encode("utf-8")
    ).hexdigest()[:32]


def _rows(body: Mapping[str, Any]) -> list[Mapping[str, Any]]:
    for key in ROWS_KEYS:
        block = body.get(key)
        if isinstance(block, Mapping):
            return [block] if block else []
        if isinstance(block, list):
            return [row for row in block if isinstance(row, Mapping) and row]
    return []


def vi_symbol(row: Mapping[str, Any]) -> str | None:
    for name in VI_SYMBOL_FIELDS:
        text = str(row.get(name) or "").strip()
        if text:
            return text if re.fullmatch(r"[0-9A-Z]{6}", text) else None
    return None


class KisEventsProvider:
    """``kis_vi`` · ``kis_us_rights`` — `ProviderAdapter` 구현(``fetch`` → ``normalize_report``)."""

    version = PROVIDER_VERSION

    def __init__(
        self,
        provider_id: str,
        client: KisQuoteClient,
        *,
        symbol_master: str | None,
        symbol_provider: str = "kis",
        budget: CallBudget,
        now_ns: Callable[[], int] = time.time_ns,
        back_days: int = 0,
        ahead_days: int = 90,
        members: Sequence[tuple[str, str]] = (),
    ) -> None:
        if provider_id not in DEFAULT_MAX_CALLS:
            raise ProviderError(f"모르는 provider: {provider_id}")
        if back_days < 0 or ahead_days < 0 or back_days + ahead_days > 400:
            raise ProviderError("back_days·ahead_days 는 0 이상, 합 400 이하")
        if provider_id == "kis_us_rights" and not members:
            raise ProviderError("kis_us_rights: 물을 종목(유니버스)이 0")
        self.provider_id = provider_id
        self.market = "KR" if provider_id == "kis_vi" else "US"
        self._client = client
        self.symbol_master = symbol_master
        self.symbol_provider = symbol_provider
        self.budget = budget
        self._now_ns = now_ns
        self.back_days = back_days
        self.ahead_days = ahead_days
        #: (심볼, KIS 거래소 코드 = symbol master venue) — 권리만.
        self.members = list(members)
        self.failures: list[str] = []
        self.started_ns = int(now_ns())

    # ── fetch ──────────────────────────────────────────────────────────────
    def fetch(self, request: RawRequest) -> RawBatch:
        if request.market != self.market:
            raise ProviderError(f"{self.provider_id} 는 {self.market} 이다")
        day = date.fromisoformat(request.date_iso)
        payloads: list[RawPayload] = []
        if self.provider_id == "kis_vi":
            for back in range(self.back_days, -1, -1):
                target = day - timedelta(days=back)
                if target.weekday() >= 5:
                    continue
                payloads.extend(self._vi_pages(target))
        else:
            start = (day - timedelta(days=self.back_days)).strftime("%Y%m%d")
            end = (day + timedelta(days=self.ahead_days)).strftime("%Y%m%d")
            failures = 0
            for symbol, excd in self.members:
                if not self.budget.take():
                    self.failures.append(
                        f"호출 예산 {self.budget.limit}회 소진 — {symbol} 부터 미수집"
                    )
                    break
                params = {"NCOD": "US", "SYMB": symbol, "ST_YMD": start, "ED_YMD": end}
                try:
                    body = self._client.get(*RIGHTS, params)
                except ProviderError as exc:
                    self.failures.append(f"{symbol}: 호출 실패 — {exc}")
                    failures += 1
                    if failures >= MAX_CONSECUTIVE_FAILURES and not payloads:
                        raise ProviderError(
                            f"{RIGHTS[1]}: 처음 {failures}종목 연속 실패 — {exc}"
                        ) from exc
                    continue
                failures = 0
                payloads.append(
                    RawPayload(
                        f"{RIGHTS[1]}:{symbol}:{excd}",
                        params,
                        body,
                        payload_sha256(body),
                        int(self._now_ns()),
                    )
                )
        if not payloads and self.failures:
            raise ProviderError(
                f"{self.provider_id}: 받은 응답 0 — {' · '.join(self.failures[:5])}"
            )
        return RawBatch(self.provider_id, self.version, request, tuple(payloads))

    def _vi_pages(self, target: date) -> list[RawPayload]:
        params = {
            "FID_DIV_CLS_CODE": "0",
            "FID_COND_SCR_DIV_CODE": "20139",
            "FID_MRKT_CLS_CODE": "0",
            "FID_INPUT_ISCD": "",
            "FID_RANK_SORT_CLS_CODE": "0",
            "FID_INPUT_DATE_1": target.strftime("%Y%m%d"),
            "FID_TRGT_CLS_CODE": "",
            "FID_TRGT_EXLS_CLS_CODE": "",
        }
        pages: list[RawPayload] = []
        more = False
        for page in range(MAX_PAGES):
            if not self.budget.take():
                self.failures.append(
                    f"{target}: 호출 예산 {self.budget.limit}회 소진 — {page + 1}쪽부터 미수집"
                )
                return pages
            try:
                body, more = self._client.get_page(*VI, params, next_page=page > 0)
            except ProviderError as exc:
                self.failures.append(f"{target}: 호출 실패({page + 1}쪽) — {exc}")
                return pages
            pages.append(
                RawPayload(
                    f"{VI[1]}:{target.isoformat()}:{page + 1}",
                    params,
                    body,
                    payload_sha256(body),
                    int(self._now_ns()),
                )
            )
            if not more:
                return pages
        self.failures.append(f"{target}: {MAX_PAGES}쪽을 넘는다 — 뒤쪽 미수집")
        return pages

    # ── normalize ──────────────────────────────────────────────────────────
    def normalize(self, raw: RawBatch) -> list[dict[str, Any]]:
        return self.normalize_report(raw).rows

    def normalize_report(self, raw: RawBatch) -> NormalizedKisEvents:
        report = NormalizedKisEvents(skipped=list(self.failures))
        candidates: list[tuple[str, str | None, dict[str, Any], str, int]] = []
        seen: set[str] = set()
        no_symbol = 0
        for payload in raw.payloads:
            tr_id, _, rest = payload.endpoint.partition(":")
            report.source_revisions.append(f"kis:{payload.endpoint}:{payload.sha256[:16]}")
            if tr_id == VI[1]:
                target = rest.split(":")[0]
                for row in _rows(payload.body):
                    symbol = vi_symbol(row)
                    if symbol is None:
                        no_symbol += 1
                        continue
                    event = f"{tr_id}:{row_digest({'date': target}, row)}"
                    if event in seen:
                        continue
                    seen.add(event)
                    payload_json = {"date": target, "row": dict(row)}
                    candidates.append((symbol, None, payload_json, event, payload.fetched_at_ns))
            elif tr_id == RIGHTS[1]:
                symbol, excd = rest.split(":")
                for row in _rows(payload.body):
                    event = f"{tr_id}:{row_digest({'symbol': symbol}, row)}"
                    if event in seen:
                        continue
                    seen.add(event)
                    payload_json = {"symbol": symbol, "excd": excd, "row": dict(row)}
                    candidates.append((symbol, excd, payload_json, event, payload.fetched_at_ns))
            else:
                raise ValueError(f"모르는 응답: {payload.endpoint}")
        resolved, unresolved = resolve_many(
            self.symbol_master,
            self.market,
            {(s, v) for s, v, _p, _e, _t in candidates},
            provider=self.symbol_provider,
            at_ns=self.started_ns,
        )
        report.unresolved_symbols = unresolved
        kind = "VI_TRIGGER" if self.provider_id == "kis_vi" else "CORPORATE_RIGHT"
        for symbol, venue, payload_json, event, received in candidates:
            instrument = resolved.get((symbol, venue))
            if instrument is None:
                continue
            report.counts[kind] = report.counts.get(kind, 0) + 1
            report.rows.append(
                event_row(
                    source_id=self.provider_id,
                    source_event_id=event,
                    event_kind=kind,
                    source_event_kind=VI[1] if kind == "VI_TRIGGER" else RIGHTS[1],
                    instrument_id=instrument,
                    payload=payload_json,
                    ingested_at_ns=received,
                    available_at_ns=received,
                )
            )
        if no_symbol:
            report.skipped.append(
                f"종목코드 칸({'·'.join(VI_SYMBOL_FIELDS)})이 없거나 6자리가 아닌 VI 행 {no_symbol}개 — 행 없음"
            )
        report.source_revisions = sorted(set(report.source_revisions))
        return report


__all__ = [
    "DEFAULT_MAX_CALLS",
    "PROVIDER_VERSION",
    "RIGHTS",
    "VI",
    "VI_SYMBOL_FIELDS",
    "KisEventsProvider",
    "NormalizedKisEvents",
    "row_digest",
    "vi_symbol",
]
