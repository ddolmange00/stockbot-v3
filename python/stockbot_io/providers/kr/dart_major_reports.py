"""OpenDART DS005 주요사항보고서 주요정보 36종 → `events.v1` (`plan/DAT.md` DAT-24 · STR-26 입력 · 관측 전용).

흐름(호출을 아끼는 순서):

1. 공시 목록 ``list.json`` ``pblntf_ty=B``(주요사항보고) — 기간 안의 모든 회사(90일씩, `DartClient.list_filings`).
2. 보고서명 ``주요사항보고서(<종류>)`` 의 괄호 안을 공백·구두점을 지우고 :data:`REPORT_TYPES` 와 **정확히** 맞춘다
   (부분 문자열로 맞추지 않는다 — ``유무상증자결정`` 안에 ``무상증자결정`` 이 있다). 앞의 ``[기재정정]`` 류 표지는 떼고
   보되 정정 여부는 payload 에 남는다. 맞지 않는 보고서명은 행을 만들지 않고 이름별 건수로 남긴다.
3. 종류마다 그 회사의 DS005 세부 API(``<endpoint>.json?corp_code&bgn_de&end_de``)를 기간 한 번으로 부르고
   ``rcept_no`` 로 목록 행과 잇는다. 세부가 없으면(아직 미반영·응답 없음) 사건은 남기되 ``detail_status=MISSING`` ·
   DEGRADED — 공시가 났다는 사실을 세부 결손 때문에 버리지 않는다. 다음 실행에서 세부가 오면 다음 revision 이 된다.

행:

* ``source_id`` = ``dart_ds005`` · ``source_event_id`` = 접수번호 · ``event_kind`` = ``MAJOR_REPORT`` ·
  ``source_event_kind`` = ``DS005:<endpoint>`` (예 ``DS005:piicDecsn``) — 종류 판정은 소비자(STR-26 게이트)가 이 값으로.
* 시각: DART 는 접수 **날짜**만 준다 → ``available_at_ns`` = None · ``available_date`` = ``rcept_dt`` · ``NEXT_SESSION``
  (DAT-11 — 자정 위장 금지). ``occurred_at_ns`` = None(이사회 결의일 등은 날짜뿐이라 payload 의 원문 칸으로).
* ``instrument_id`` = 목록의 ``stock_code`` 를 symbol master 로 판정한 영구 id(그 접수일 끝과 수신 중 이른 순간 기준).
  비상장(``stock_code`` 빈칸)·판정 실패는 행을 만들지 않고 사유·건수.
* ``payload`` = ``{"report": 목록 행(보고서명·접수일·법인구분·제출인·비고·회사코드·종목코드), "detail": [세부 행 원문…]
  | null, "detail_status": "PRESENT"|"MISSING", "type": endpoint, "type_ko": 종류, "correction": 정정 표지 여부}``. 세부 원문
  칸은 고치지 않고 그대로 싣는다(금액·비율의 단위·형식은 DART 개발가이드 표기 — 숫자 변환은 소비자 몫).
* ``quality`` = 세부 있음·정정 아님 HEALTHY, 그 밖 DEGRADED(정정 보고서는 원 보고서와의 연결을 지어내지 않는다).

판단 권한 0 — 분류·호재/악재 판정·점수 없음.
"""

from __future__ import annotations

import json
import re
import time
from collections.abc import Callable, Mapping, Sequence
from dataclasses import dataclass, field
from datetime import date, datetime, timedelta, timezone
from typing import Any

from ...normalize.events import event_row
from ..base import CallBudget, ProviderError, RawBatch, RawPayload, RawRequest, payload_sha256
from ..symbols import resolve_canonical
from .dart_client import MAX_LIST_DAYS, DartClient, parse_dart_date, yyyymmdd

PROVIDER_ID = "dart_ds005"
PROVIDER_VERSION = "1.0.0"
EVENT_KIND = "MAJOR_REPORT"
LIST_TYPE = "B"
KST = timezone(timedelta(hours=9))
DEFAULT_DAYS = 3
MAX_DAYS = 3_650
DEFAULT_MAX_CALLS = 3_000

#: DS005 세부 API 36종 — (endpoint, 보고서 종류). 종류 = DART 보고서명 괄호 안(공백·구두점 제거 전 원문 표기).
REPORT_TYPES: tuple[tuple[str, str], ...] = (
    ("dfOcr", "부도발생"),
    ("bsnSp", "영업정지"),
    ("ctrcvsBgrq", "회생절차개시신청"),
    ("dsRsOcr", "해산사유발생"),
    ("piicDecsn", "유상증자결정"),
    ("fricDecsn", "무상증자결정"),
    ("pifricDecsn", "유무상증자결정"),
    ("crDecsn", "감자결정"),
    ("bnkMngtPcbg", "채권은행등의관리절차개시"),
    ("lwstLg", "소송등의제기"),
    ("ovLstDecsn", "해외증권시장주권등상장결정"),
    ("ovDlstDecsn", "해외증권시장주권등상장폐지결정"),
    ("ovLst", "해외증권시장주권등상장"),
    ("ovDlst", "해외증권시장주권등상장폐지"),
    ("cvbdIsDecsn", "전환사채권발행결정"),
    ("bdwtIsDecsn", "신주인수권부사채권발행결정"),
    ("exbdIsDecsn", "교환사채권발행결정"),
    ("bnkMngtPcsp", "채권은행등의관리절차중단"),
    ("wdCocobdIsDecsn", "상각형조건부자본증권발행결정"),
    ("astInhtrfEtcPtbkOpt", "자산양수도(기타), 풋백옵션"),
    ("tsstkAqDecsn", "자기주식취득결정"),
    ("tsstkDpDecsn", "자기주식처분결정"),
    ("tsstkAqTrctrCnsDecsn", "자기주식취득신탁계약체결결정"),
    ("tsstkAqTrctrCcDecsn", "자기주식취득신탁계약해지결정"),
    ("bsnInhDecsn", "영업양수결정"),
    ("bsnTrfDecsn", "영업양도결정"),
    ("tgastInhDecsn", "유형자산양수결정"),
    ("tgastTrfDecsn", "유형자산양도결정"),
    ("otcprStkInvscrInhDecsn", "타법인주식및출자증권양수결정"),
    ("otcprStkInvscrTrfDecsn", "타법인주식및출자증권양도결정"),
    ("stkrtbdInhDecsn", "주권관련사채권양수결정"),
    ("stkrtbdTrfDecsn", "주권관련사채권양도결정"),
    ("cmpMgDecsn", "회사합병결정"),
    ("cmpDvDecsn", "회사분할결정"),
    ("cmpDvmgDecsn", "회사분할합병결정"),
    ("stkExtrDecsn", "주식교환·이전결정"),
)
_PUNCT = re.compile(r"[\s·ㆍ.,()\[\]{}\-/]")
_REPORT = re.compile(r"주요사항보고서\s*\((.*)\)\s*$")
#: 목록 행에서 payload 로 옮기는 칸.
LIST_FIELDS = (
    "rcept_no",
    "rcept_dt",
    "report_nm",
    "corp_code",
    "corp_name",
    "corp_cls",
    "stock_code",
    "flr_nm",
    "rm",
)


def _key(text: str) -> str:
    return _PUNCT.sub("", text)


#: 정규화한 종류 → (endpoint, 원문 종류).
TYPE_BY_KEY = {_key(name): (endpoint, name) for endpoint, name in REPORT_TYPES}


def report_type(report_nm: str) -> tuple[str, str, bool] | None:
    """보고서명 → (endpoint, 종류, 정정 표지 여부). 주요사항보고서가 아니거나 모르는 종류면 None."""
    text = report_nm.strip()
    correction = text.startswith("[")
    bare = text.split("]")[-1].strip()
    match = _REPORT.search(bare)
    if match is None:
        return None
    found = TYPE_BY_KEY.get(_key(match.group(1)))
    return None if found is None else (*found, correction)


@dataclass
class NormalizedMajorReports:
    rows: list[dict[str, Any]] = field(default_factory=list)
    unmapped_reports: dict[str, int] = field(default_factory=dict)
    unresolved_symbols: list[str] = field(default_factory=list)
    unlisted: int = 0
    missing_detail: int = 0
    skipped: list[str] = field(default_factory=list)
    source_revisions: list[str] = field(default_factory=list)


class DartMajorReportsProvider:
    """`ProviderAdapter` 구현 — 요청 날짜(KST) 이전 ``days`` 일 ~ 요청 날짜의 주요사항보고서."""

    provider_id = PROVIDER_ID
    version = PROVIDER_VERSION

    def __init__(
        self,
        client: DartClient,
        *,
        symbol_master: str | None,
        symbol_provider: str = "kis",
        days: int = DEFAULT_DAYS,
        budget: CallBudget | None = None,
        now_ns: Callable[[], int] = time.time_ns,
    ) -> None:
        if not 1 <= days <= MAX_DAYS:
            raise ProviderError(f"days 는 1~{MAX_DAYS} 이어야 한다: {days}")
        self._client = client
        self.symbol_master = symbol_master
        self.symbol_provider = symbol_provider
        self.days = days
        self.budget = budget or CallBudget(DEFAULT_MAX_CALLS)
        self._now_ns = now_ns
        #: 부르지 못한 세부·목록과 사유.
        self.failures: list[str] = []

    # ── fetch ──────────────────────────────────────────────────────────────
    def windows(self, request: RawRequest) -> list[tuple[date, date]]:
        end = date.fromisoformat(request.date_iso)
        start = end - timedelta(days=self.days - 1)
        out = []
        cursor = start
        while cursor <= end:
            stop = min(end, cursor + timedelta(days=MAX_LIST_DAYS - 1))
            out.append((cursor, stop))
            cursor = stop + timedelta(days=1)
        return out

    def fetch(self, request: RawRequest) -> RawBatch:
        if request.market != "KR":
            raise ProviderError("DART 는 KR 만 다룬다")
        payloads: list[RawPayload] = []
        for start, end in self.windows(request):
            listing = self._list(start, end)
            payloads.append(listing)
            wanted: dict[tuple[str, str], None] = {}
            for row in listing.body["list"]:
                found = report_type(str(row.get("report_nm") or ""))
                corp = str(row.get("corp_code") or "").strip()
                if found is not None and corp:
                    wanted[(corp, found[0])] = None
            for corp, endpoint in sorted(wanted):
                if not self.budget.take():
                    self.failures.append(
                        f"호출 예산 {self.budget.limit}회 소진 — {corp}:{endpoint} 이후 세부 미수집(세부 없는 사건으로 남는다)"
                    )
                    break
                params = {"corp_code": corp, "bgn_de": yyyymmdd(start), "end_de": yyyymmdd(end)}
                try:
                    body, sha, received = self._client.get(f"{endpoint}.json", params)
                except ProviderError as exc:
                    self.failures.append(f"{corp}:{endpoint} 세부 실패 — {exc}")
                    continue
                payloads.append(RawPayload(f"detail:{endpoint}", params, body, sha, received))
        return RawBatch(self.provider_id, self.version, request, tuple(payloads))

    def _list(self, start: date, end: date) -> RawPayload:
        """한 창의 목록 — 쪽을 끝까지 넘겨 한 payload 로 합친다(계보 = 쪽마다 sha)."""
        rows, revisions = self._client.list_filings(start, end, LIST_TYPE)
        params = {"bgn_de": yyyymmdd(start), "end_de": yyyymmdd(end), "pblntf_ty": LIST_TYPE}
        body = {"list": rows, "page_revisions": revisions}
        return RawPayload("list:B", params, body, payload_sha256(body), int(self._now_ns()))

    # ── normalize ──────────────────────────────────────────────────────────
    def normalize(self, raw: RawBatch) -> list[dict[str, Any]]:
        return self.normalize_report(raw).rows

    def normalize_report(self, raw: RawBatch) -> NormalizedMajorReports:
        report = NormalizedMajorReports(skipped=list(self.failures))
        listings: dict[str, tuple[Mapping[str, Any], tuple[str, str, bool], int]] = {}
        details: dict[tuple[str, str], list[Mapping[str, Any]]] = {}
        detail_received: dict[tuple[str, str], int] = {}
        for payload in raw.payloads:
            if payload.endpoint == "list:B":
                report.source_revisions.extend(payload.body.get("page_revisions", []))
                for row in payload.body["list"]:
                    name = str(row.get("report_nm") or "").strip()
                    found = report_type(name)
                    if found is None:
                        key = name.split("]")[-1].strip() or "(빈 보고서명)"
                        report.unmapped_reports[key] = report.unmapped_reports.get(key, 0) + 1
                        continue
                    rcept = str(row.get("rcept_no") or "").strip()
                    if not re.fullmatch(r"[0-9]{14}", rcept):
                        raise ValueError(f"DART list: rcept_no 형식이 아니다: {rcept!r}")
                    listings.setdefault(rcept, (row, found, payload.fetched_at_ns))
            elif payload.endpoint.startswith("detail:"):
                endpoint = payload.endpoint.partition(":")[2]
                report.source_revisions.append(
                    f"dart:{endpoint}:{payload.params['corp_code']}:{payload.params['bgn_de']}-"
                    f"{payload.params['end_de']}:{payload.sha256}"
                )
                for row in payload.body.get("list", []):
                    rcept = str(row.get("rcept_no") or "").strip()
                    details.setdefault((rcept, endpoint), []).append(dict(row))
                    detail_received[(rcept, endpoint)] = payload.fetched_at_ns
            else:
                raise ValueError(f"모르는 응답: {payload.endpoint}")
        for rcept in sorted(listings):
            row, (endpoint, type_ko, correction), listed_at = listings[rcept]
            available = parse_dart_date(str(row.get("rcept_dt") or "")) or parse_dart_date(
                rcept[:8]
            )
            if available is None:
                raise ValueError(f"DART list {rcept}: 접수일이 없다")
            code = str(row.get("stock_code") or "").strip()
            if not code:
                report.unlisted += 1
                continue
            detail = details.get((rcept, endpoint))
            received = detail_received.get((rcept, endpoint), listed_at)
            instrument = self._resolve(code, available, received, report)
            if instrument is None:
                continue
            if detail is None:
                report.missing_detail += 1
            payload = {
                "report": {name: row.get(name) for name in LIST_FIELDS},
                "detail": detail,
                "detail_status": "MISSING" if detail is None else "PRESENT",
                "type": endpoint,
                "type_ko": type_ko,
                "correction": correction,
            }
            report.rows.append(
                event_row(
                    source_id=PROVIDER_ID,
                    source_event_id=rcept,
                    event_kind=EVENT_KIND,
                    source_event_kind=f"DS005:{endpoint}",
                    instrument_id=instrument,
                    payload=payload,
                    ingested_at_ns=received,
                    available_date=available,
                    quality="HEALTHY" if detail is not None and not correction else "DEGRADED",
                )
            )
        if report.unlisted:
            report.skipped.append(
                f"비상장(종목코드 없음) 주요사항보고서 {report.unlisted}건 — 행 없음"
            )
        if report.missing_detail:
            report.skipped.append(
                f"세부 응답에 없는 접수번호 {report.missing_detail}건 — detail_status=MISSING · DEGRADED"
            )
        if report.unmapped_reports:
            report.skipped.append(
                f"DS005 종류로 맞지 않는 주요사항 공시 {sum(report.unmapped_reports.values())}건(이름별 = manifest)"
            )
        report.unresolved_symbols = sorted(set(report.unresolved_symbols))
        report.source_revisions = sorted(set(report.source_revisions))
        return report

    def _resolve(
        self, code: str, available: str, received: int, report: NormalizedMajorReports
    ) -> str | None:
        day_end = datetime.fromisoformat(available).replace(tzinfo=KST) + timedelta(days=1)
        at_ns = min(int(day_end.timestamp()) * 1_000_000_000 - 1, received)
        instrument, status = resolve_canonical(
            self.symbol_master, "KR", code, provider=self.symbol_provider, at_ns=at_ns
        )
        if instrument is None:
            report.unresolved_symbols.append(f"{code}:{status}")
        return instrument


def regresses(previous: Mapping[str, Any], incoming: Mapping[str, Any]) -> bool:
    """세부가 있던 사건에 세부 없는 응답 = 일시 결손(정정이 아니다)."""
    old = json.loads(previous["payload_json"])
    new = json.loads(incoming["payload_json"])
    return old.get("detail_status") == "PRESENT" and new.get("detail_status") == "MISSING"


def endpoints() -> Sequence[str]:
    return [endpoint for endpoint, _name in REPORT_TYPES]


__all__ = [
    "DEFAULT_DAYS",
    "DEFAULT_MAX_CALLS",
    "EVENT_KIND",
    "PROVIDER_ID",
    "PROVIDER_VERSION",
    "REPORT_TYPES",
    "CallBudget",
    "DartMajorReportsProvider",
    "NormalizedMajorReports",
    "endpoints",
    "regresses",
    "report_type",
]
