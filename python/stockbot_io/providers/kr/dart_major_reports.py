"""OpenDART DS005 주요사항보고서 주요정보 36종 → `events.v1` (`plan/DAT.md` DAT-24 · STR-26 입력 · 관측 전용).

흐름(호출을 아끼는 순서):

1. 공시 목록 ``list.json`` ``pblntf_ty=B``(주요사항보고) — 기간 안의 모든 회사(90일씩, `DartClient.list_filings`).
2. 보고서명 정규화(:func:`classify_report`): 앞뒤 공백 · 앞의 ``[기재정정]``·``[첨부정정]``·``[첨부추가]`` 류 표지(여럿일
   수 있다)를 떼고, ``주요사항보고서(<종류>)`` 감싸기가 있으면 괄호 안을, 없으면(목록에 ``유상증자결정`` 처럼 맨 이름으로
   오는 행이 있다 — 2026-10-03 실행) 이름 전체를 공백·가운뎃점(``·``/``ㆍ`` 등)·구두점을 지운 열쇠로 만들어 표와
   **정확히** 맞춘다(부분 문자열 금지 — ``유무상증자결정`` 안에 ``무상증자결정`` 이 있다). 표는 둘이다:
   :data:`REPORT_TYPES` = OpenDART 개발가이드 DS005 목록 36종(세부 API 있음), :data:`NO_DETAIL_TYPES` = ``pblntf_ty=B``
   목록에 실제로 나오지만 DS005 에 **세부 API 가 없는** 종류(행은 목록 정보로 남기고 ``detail_status=NOT_AVAILABLE``).
   둘 다 아니면 "맞지 않음" — 행 없이 이름별 건수(새 종류가 보이면 사람이 표에 넣는다, 짐작으로 맞추지 않는다).
3. 종류마다 그 회사의 DS005 세부 API(``<endpoint>.json?corp_code&bgn_de&end_de``)를 실행 전체에 한 번 부르고
   ``rcept_no`` 로 목록 행과 잇는다. 개발가이드: ``bgn_de``/``end_de`` = **최초접수일** — 기간 밖 원 보고서의
   ``[기재정정]`` 은 접수일 창으로는 세부가 오지 않는다. 그래서 정정 표지가 있는 (회사, 종류)는 시작일을
   :data:`CORRECTION_LOOKBACK_DAYS` 일 앞당긴다. 세부 응답은 한 결정의 **최신 본문판** 접수번호 하나로만 온다
   (2026-10-03 실데이터: 같은 회사·종류의 여러 판 중 마지막 ``[기재정정]`` 만 일치, ``[첨부정정]`` 은 직전 본문판이 유지).
   잇지 못한 행의 사유를 나눈다(세부를 지어내지 않고, 다른 판의 세부를 붙이지도 않는다 — 나중 판 값은 미래 정보):

   * ``ATTACHMENT_ONLY`` — ``[첨부정정]``·``[첨부추가]``: 첨부만 바뀐 판이라 DS005 세부는 본문판에 남는다.
   * ``SUPERSEDED`` — 목록 비고(``rm``)에 ``정``(이후 정정 있음): DS005 는 마지막 판만 준다.
   * ``MISSING`` — 그 밖(아직 미반영·조회 없음·원 보고서가 앞당긴 창보다 오래됨). 다음 실행에서 세부가 오면 다음 revision.

   어느 쪽이든 사건은 남기되 DEGRADED — 공시가 났다는 사실을 세부 결손 때문에 버리지 않는다.

행:

* ``source_id`` = ``dart_ds005`` · ``source_event_id`` = 접수번호 · ``event_kind`` = ``MAJOR_REPORT`` ·
  ``source_event_kind`` = ``DS005:<endpoint>`` (예 ``DS005:piicDecsn``), 세부 API 없는 종류 = ``DART_B:<정규화 종류명>``
  (예 ``DART_B:자기전환사채만기전취득결정``, payload ``type`` = null) — 종류 판정은 소비자(STR-26 게이트)가 이 값으로.
* 시각: DART 는 접수 **날짜**만 준다 → ``available_at_ns`` = None · ``available_date`` = ``rcept_dt`` · ``NEXT_SESSION``
  (DAT-11 — 자정 위장 금지). ``occurred_at_ns`` = None(이사회 결의일 등은 날짜뿐이라 payload 의 원문 칸으로).
* ``instrument_id`` = 목록의 ``stock_code`` 를 symbol master 로 판정한 영구 id(그 접수일 끝과 수신 중 이른 순간 기준).
  비상장(``stock_code`` 빈칸)·판정 실패는 행을 만들지 않고 사유·건수.
* ``payload`` = ``{"report": 목록 행(보고서명·접수일·법인구분·제출인·비고·회사코드·종목코드), "detail": [세부 행 원문…]
  | null, "detail_status": "PRESENT"|"MISSING"|"SUPERSEDED"|"ATTACHMENT_ONLY"|"NOT_AVAILABLE", "type": endpoint | null,
  "type_ko": 종류, "correction": 정정 표지 여부}``. 세부 원문
  칸은 고치지 않고 그대로 싣는다(금액·비율의 단위·형식은 DART 개발가이드 표기 — 숫자 변환은 소비자 몫).
* ``quality`` = 세부 있음·정정 아님 HEALTHY, 그 밖 DEGRADED(정정 보고서는 원 보고서와의 연결을 지어내지 않는다).

선택(DAT-13 기업행위 이력):

* ``endpoints`` — 세부를 부르고 행을 만들 DS005 종류를 이것만으로 좁힌다(과거 백필 = :data:`CORPORATE_ACTION_ENDPOINTS`).
  범위 밖 종류의 목록 행은 행을 만들지 않고 이름별로 센다 — 세부를 부르지 않은 종류를 ``MISSING`` 사건으로 남기면 나중
  실행의 온전한 판이 정정 revision 처럼 보인다.
* ``split_filings`` — 거래소공시 목록(``pblntf_ty=I``)도 읽어 보고서명이 :data:`SPLIT_FILING_TYPES`
  (``주식분할결정``·``주식병합결정``, 정정 표지 허용)와 **정확히** 같은 행만 사건으로 남긴다(``source_event_kind`` =
  ``DART_I:<종류>``, 세부 API 없음 → ``NOT_AVAILABLE``·DEGRADED). 액면분할·병합은 DS005 36종에 없다. 이름에 ``주식분할``·
  ``주식병합`` 이 들어 있지만 표와 다른 행은 이름별 건수로만 남긴다(표기 확인용 — 짐작으로 맞추지 않는다).
* ``dividend_filings`` — 같은 거래소공시 목록에서 ``현금ㆍ현물배당결정``(:data:`dart_dividend.DIVIDEND_FILING_TYPES`)
  행을 사건으로 남기고(``source_event_kind`` = ``DART_I:현금현물배당결정``), 세부 API 가 없으므로 공시서류 원본
  (``document.xml``, 접수번호마다 호출 하나)을 받아 표를 읽는다(:func:`dart_dividend.dividend_decision`). payload ``detail`` =
  ``[읽은 칸]`` · ``cells`` = 표 행 글자(파서가 바뀌어도 다시 받지 않고 다시 읽는다) · ``detail_status`` = ``PRESENT``(읽음) ·
  ``UNPARSED``(원문은 받았으나 배당기준일·1주당 배당금 칸을 못 찾음, ``parse_status`` 로 이유) · ``ATTACHMENT_ONLY``(첨부만
  바뀐 판 — 원문을 부르지 않음) · ``MISSING``(원문 호출 실패·예산 소진). 이름에 ``배당결정`` 이 있으나 표와 다른 행은
  이름별 건수.

판단 권한 0 — 분류·호재/악재 판정·점수 없음.
"""

from __future__ import annotations

import json
import re
import time
from collections.abc import Callable, Collection, Mapping, Sequence
from dataclasses import dataclass, field
from datetime import date, datetime, timedelta, timezone
from typing import Any

from ...normalize.events import event_row
from ..base import CallBudget, ProviderError, RawBatch, RawPayload, RawRequest, payload_sha256
from ..symbols import resolve_canonical
from . import dart_dividend
from .dart_client import MAX_LIST_DAYS, DartClient, parse_dart_date, yyyymmdd

PROVIDER_ID = "dart_ds005"
PROVIDER_VERSION = "1.3.0"
EVENT_KIND = "MAJOR_REPORT"
LIST_TYPE = "B"
KST = timezone(timedelta(hours=9))
DEFAULT_DAYS = 3
MAX_DAYS = 3_650
DEFAULT_MAX_CALLS = 3_000
#: 정정 공시가 있는 (회사, 종류)의 세부 조회 시작일을 앞당기는 일수 — DS005 ``bgn_de`` 는 최초접수일이다.
#: 이보다 오래된 원 보고서의 정정은 ``MISSING`` 으로 남는다(지어내지 않는다).
CORRECTION_LOOKBACK_DAYS = 730
#: DS005 정보 제공 시작(개발가이드 "2015년 이후 부터 정보제공").
DS005_FIRST_DAY = date(2015, 1, 1)

#: ``detail_status`` 값.
PRESENT = "PRESENT"
MISSING = "MISSING"
SUPERSEDED = "SUPERSEDED"
ATTACHMENT_ONLY = "ATTACHMENT_ONLY"
NOT_AVAILABLE = "NOT_AVAILABLE"
#: 배당결정 원문을 받았으나 표에서 배당기준일·1주당 배당금을 못 찾음(``detail[0].parse_status``).
UNPARSED = "UNPARSED"
DETAIL_STATUSES = (PRESENT, MISSING, SUPERSEDED, ATTACHMENT_ONLY, NOT_AVAILABLE, UNPARSED)

#: DS005 세부 API 36종 — (endpoint, 보고서 종류). OpenDART 개발가이드 DS005 목록
#: (https://opendart.fss.or.kr/guide/main.do?apiGrpCd=DS005, 2026-10-03 확인: 36종, 요청 URL
#: ``https://opendart.fss.or.kr/api/<endpoint>.json``)과 같은 순서는 아니고 같은 집합이다. 종류 = 보고서명 괄호 안 표기.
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
#: ``pblntf_ty=B`` 목록에 실제로 나오지만 DS005 세부 API 가 **없는** 종류(2026-10-03 30일 실행 manifest 의 "맞지 않음"
#: 이름 중 36종 어느 것과도 같지 않은 것). 감싸기 있는 이름(``주요사항보고서(…)``)과 맨 이름(주요경영사항 류)을 같이 둔다.
#: ``취득``≠``양수`` 처럼 뜻이 비슷해도 다른 이름은 DS005 종류로 바꾸지 않는다.
NO_DETAIL_TYPES: tuple[str, ...] = (
    "자기전환사채만기전취득결정",
    "자기전환사채매도결정",
    "자기신주인수권부사채만기전취득결정",
    "자기신주인수권부사채매도결정",
    "자본으로인정되는채무증권발행결정",
    "전환사채매수선택권행사자지정",
    "제3자의전환사채매수선택권행사",
    "풋백옵션등계약체결결정",
    "비유동자산취득결정",
    "비유동자산처분결정",
    "타법인주식및출자증권취득결정",
    "타인을위한채무보증결정",
    "타인을위한담보제공결정",
    "증여결정",
    "채무인수결정",
)
#: 가격 기준·주주 지분을 바꾸는 DS005 종류 — 기업행위 이력 백필이 세부를 부르는 범위(DAT-13).
CORPORATE_ACTION_ENDPOINTS: tuple[str, ...] = (
    "piicDecsn",
    "fricDecsn",
    "pifricDecsn",
    "crDecsn",
    "cmpMgDecsn",
    "cmpDvDecsn",
    "cmpDvmgDecsn",
    "stkExtrDecsn",
)
#: 거래소공시(``pblntf_ty=I``) 중 액면분할·병합 결정 — 세부 API 가 없다(``source_event_kind`` = ``DART_I:<종류>``).
SPLIT_FILING_TYPES: tuple[str, ...] = ("주식분할결정", "주식병합결정")
SPLIT_LIST_TYPE = "I"
#: 지우는 글자: 공백 · 가운뎃점 변형(· U+00B7, ㆍ U+318D, ‧ U+2027, ・ U+30FB, ∙ U+2219, • U+2022) · 구두점 · 전각 괄호.
_PUNCT = re.compile(r"[\s·ㆍ‧・∙•.,、()\[\]{}\uff08\uff09\-/]")
_TAGS = re.compile(r"^(?:\s*\[[^\]]*\])+")
_REPORT = re.compile(r"^주요사항보고서\s*[(\uff08](.*)[)\uff09]$")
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
#: 정규화한 종류 → 원문 종류(세부 API 없음).
NO_DETAIL_BY_KEY = {_key(name): name for name in NO_DETAIL_TYPES}
if set(TYPE_BY_KEY) & set(NO_DETAIL_BY_KEY):  # pragma: no cover - 표 자체의 불변식
    raise RuntimeError("DS005 종류와 세부 없는 종류가 겹친다")


@dataclass(frozen=True)
class ReportClass:
    """정규화한 보고서명. ``endpoint`` = None 이면 DS005 세부 API 없는 종류."""

    endpoint: str | None
    type_ko: str
    key: str
    correction: bool
    attachment: bool
    wrapped: bool

    @property
    def source_event_kind(self) -> str:
        if self.endpoint:
            return f"DS005:{self.endpoint}"
        if self.key in SPLIT_FILING_BY_KEY or self.key in DIVIDEND_FILING_BY_KEY:
            return f"DART_I:{self.key}"
        return f"DART_B:{self.key}"

    @property
    def dividend(self) -> bool:
        return self.endpoint is None and self.key in DIVIDEND_FILING_BY_KEY


def report_body(report_nm: str) -> tuple[str, list[str]]:
    """``(표지를 뗀 이름, 표지들)`` — ``"[기재정정] 주요사항보고서(…)"`` → ``("주요사항보고서(…)", ["기재정정"])``."""
    text = report_nm.strip()
    match = _TAGS.match(text)
    if match is None:
        return text, []
    tags = re.findall(r"\[([^\]]*)\]", match.group(0))
    return text[match.end() :].strip(), [tag.strip() for tag in tags]


def classify_report(report_nm: str) -> ReportClass | None:
    """보고서명 → :class:`ReportClass`. 36종도 세부 없는 종류도 아니면 None("맞지 않음")."""
    body, tags = report_body(report_nm)
    match = _REPORT.match(body)
    inner, wrapped = (match.group(1), True) if match else (body, False)
    key = _key(inner)
    correction = bool(tags)
    attachment = any("첨부" in tag for tag in tags)
    found = TYPE_BY_KEY.get(key)
    if found is not None:
        return ReportClass(found[0], found[1], key, correction, attachment, wrapped)
    name = NO_DETAIL_BY_KEY.get(key)
    if name is not None:
        return ReportClass(None, name, key, correction, attachment, wrapped)
    return None


#: 정규화한 종류 → 원문 종류(거래소공시 주식분할·병합 결정).
SPLIT_FILING_BY_KEY = {_key(name): name for name in SPLIT_FILING_TYPES}


def classify_split_filing(report_nm: str) -> ReportClass | None:
    """거래소공시 보고서명 → 주식분할·병합 결정이면 :class:`ReportClass`(``endpoint`` = None), 아니면 None."""
    body, tags = report_body(report_nm)
    key = _key(body)
    name = SPLIT_FILING_BY_KEY.get(key)
    if name is None:
        return None
    return ReportClass(None, name, key, bool(tags), any("첨부" in tag for tag in tags), False)


#: 정규화한 종류 → 원문 종류(거래소공시 현금ㆍ현물배당결정).
DIVIDEND_FILING_BY_KEY = {_key(name): name for name in dart_dividend.DIVIDEND_FILING_TYPES}


def classify_dividend_filing(report_nm: str) -> ReportClass | None:
    """거래소공시 보고서명 → 현금ㆍ현물배당결정이면 :class:`ReportClass`(``endpoint`` = None), 아니면 None.

    목록은 이름 뒤에 배당구분을 붙여 준다(``현금ㆍ현물배당결정              (분기배당)``, 2026-10-07 실행) —
    :data:`dart_dividend.DIVIDEND_KIND_SUFFIXES` 중 하나면 같은 공시다(열쇠·종류는 꼬리 없는 이름). 다른 꼬리
    (``(자회사의 주요경영사항)``)는 맞지 않음."""
    body, tags = report_body(report_nm)
    key = _key(body)
    for suffix in ("", *(_key(s) for s in dart_dividend.DIVIDEND_KIND_SUFFIXES)):
        if suffix and not key.endswith(suffix):
            continue
        base = key[: len(key) - len(suffix)] if suffix else key
        name = DIVIDEND_FILING_BY_KEY.get(base)
        if name is not None:
            return ReportClass(
                None, name, base, bool(tags), any("첨부" in tag for tag in tags), False
            )
    return None


def classify_exchange_filing(report_nm: str) -> ReportClass | None:
    """거래소공시 목록 행 → 주식분할·병합 결정 또는 현금ㆍ현물배당결정."""
    return classify_split_filing(report_nm) or classify_dividend_filing(report_nm)


def report_type(report_nm: str) -> tuple[str, str, bool] | None:
    """보고서명 → (endpoint, 종류, 정정 표지 여부). DS005 36종이 아니면 None(세부 없는 종류도 None)."""
    found = classify_report(report_nm)
    if found is None or found.endpoint is None:
        return None
    return found.endpoint, found.type_ko, found.correction


def detail_status(found: ReportClass, rm: str, detail: Sequence[Any] | None) -> str:
    """잇지 못한 행의 사유 — 세부가 있으면 PRESENT, 그 밖은 위 모듈 설명의 순서로. 배당결정 = 원문을 읽었으면 PRESENT,
    받았으나 못 읽었으면 UNPARSED, 첨부만 바뀐 판 ATTACHMENT_ONLY, 그 밖 MISSING."""
    if found.dividend:
        if detail is not None:
            return PRESENT if detail[0].get("parse_status") == "PARSED" else UNPARSED
        return ATTACHMENT_ONLY if found.attachment else MISSING
    if found.endpoint is None:
        return NOT_AVAILABLE
    if detail is not None:
        return PRESENT
    if found.attachment:
        return ATTACHMENT_ONLY
    if "정" in rm:
        return SUPERSEDED
    return MISSING


@dataclass
class NormalizedMajorReports:
    rows: list[dict[str, Any]] = field(default_factory=list)
    unmapped_reports: dict[str, int] = field(default_factory=dict)
    #: DS005 세부 API 없는 종류 — 이름별 건수(행은 NOT_AVAILABLE 로 남는다, 비상장 포함 목록 기준).
    no_detail_reports: dict[str, int] = field(default_factory=dict)
    #: 행을 쓴 사건의 ``detail_status`` 별 건수.
    detail_statuses: dict[str, int] = field(default_factory=dict)
    unresolved_symbols: list[str] = field(default_factory=list)
    #: 미판정 종목코드 → DART 목록의 ``corp_cls``·회사명(상폐·스팩 등 판정은 사람이 — 여기서 짐작하지 않는다).
    unresolved_listing: dict[str, str] = field(default_factory=dict)
    unlisted: int = 0
    missing_detail: int = 0
    skipped: list[str] = field(default_factory=list)
    source_revisions: list[str] = field(default_factory=list)
    #: ``endpoints`` 로 좁혔을 때 범위 밖이라 행을 만들지 않은 종류 → 건수.
    out_of_scope_reports: dict[str, int] = field(default_factory=dict)
    #: 거래소공시 목록에서 이름에 ``주식분할``·``주식병합`` 이 있으나 :data:`SPLIT_FILING_TYPES` 와 다른 이름 → 건수.
    split_name_variants: dict[str, int] = field(default_factory=dict)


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
        endpoints: Collection[str] | None = None,
        split_filings: bool = False,
        dividend_filings: bool = False,
    ) -> None:
        if not 1 <= days <= MAX_DAYS:
            raise ProviderError(f"days 는 1~{MAX_DAYS} 이어야 한다: {days}")
        known = {endpoint for endpoint, _name in REPORT_TYPES}
        if endpoints is not None and (not endpoints or set(endpoints) - known):
            raise ProviderError(
                f"모르는 DS005 종류: {sorted(set(endpoints) - known) or '(빈 목록)'}"
            )
        self._client = client
        self.symbol_master = symbol_master
        self.symbol_provider = symbol_provider
        self.days = days
        self.budget = budget or CallBudget(DEFAULT_MAX_CALLS)
        self._now_ns = now_ns
        self.endpoints = frozenset(endpoints) if endpoints is not None else None
        self.split_filings = split_filings
        self.dividend_filings = dividend_filings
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
        last = date.fromisoformat(request.date_iso)
        #: (회사, endpoint) → [가장 이른 창 시작, 정정 판 있음, 본문판 있음].
        wanted: dict[tuple[str, str], list[Any]] = {}
        documents: list[str] = []
        for start, end in self.windows(request):
            listing = self._list(start, end)
            payloads.append(listing)
            if self.split_filings or self.dividend_filings:
                exchange = self._split_list(start, end)
                payloads.append(exchange)
                for row in exchange.body["list"]:
                    found = classify_dividend_filing(str(row.get("report_nm") or ""))
                    if found is not None and not found.attachment:
                        documents.append(str(row.get("rcept_no") or "").strip())
            for row in listing.body["list"]:
                found = classify_report(str(row.get("report_nm") or ""))
                corp = str(row.get("corp_code") or "").strip()
                if found is None or found.endpoint is None or not corp:
                    continue
                if self.endpoints is not None and found.endpoint not in self.endpoints:
                    continue
                group = wanted.setdefault((corp, found.endpoint), [start, False, False])
                group[0] = min(group[0], start)
                group[1] = group[1] or (found.correction and not found.attachment)
                group[2] = group[2] or not found.attachment
        # 세부는 (회사, 종류)마다 실행 전체에 한 번 — bgn_de/end_de = 최초접수일 창. 정정 판이 있으면 원 보고서가 창보다
        # 앞설 수 있어 시작을 앞당긴다. 첨부정정만 있는 묶음은 이을 본문판이 목록에 없어 부르지 않는다.
        for (corp, endpoint), (first, corrected, body) in sorted(wanted.items()):
            if not body:
                continue
            if not self.budget.take():
                self.failures.append(
                    f"호출 예산 {self.budget.limit}회 소진 — {corp}:{endpoint} 이후 세부 미수집(세부 없는 사건으로 남는다)"
                )
                break
            begin = (
                max(DS005_FIRST_DAY, first - timedelta(days=CORRECTION_LOOKBACK_DAYS))
                if corrected
                else first
            )
            params = {"corp_code": corp, "bgn_de": yyyymmdd(begin), "end_de": yyyymmdd(last)}
            try:
                body_json, sha, received = self._client.get(f"{endpoint}.json", params)
            except ProviderError as exc:
                self.failures.append(f"{corp}:{endpoint} 세부 실패 — {exc}")
                continue
            payloads.append(RawPayload(f"detail:{endpoint}", params, body_json, sha, received))
        # 배당결정 원문 — 접수번호마다 한 번(세부 API 가 없다). 실패·예산 소진 = 그 사건은 MISSING 으로 남는다.
        for rcept in sorted(set(documents)):
            if not self.budget.take():
                self.failures.append(
                    f"호출 예산 {self.budget.limit}회 소진 — 배당결정 원문 {rcept} 이후 미수집(MISSING 으로 남는다)"
                )
                break
            try:
                files, sha, received = self._client.get_document(rcept)
            except ProviderError as exc:
                self.failures.append(f"배당결정 원문 {rcept} 실패 — {exc}")
                continue
            payloads.append(
                RawPayload(
                    f"document:{rcept}", {"rcept_no": rcept}, {"files": files}, sha, received
                )
            )
        return RawBatch(self.provider_id, self.version, request, tuple(payloads))

    def _list(self, start: date, end: date) -> RawPayload:
        """한 창의 목록 — 쪽을 끝까지 넘겨 한 payload 로 합친다(계보 = 쪽마다 sha)."""
        rows, revisions = self._client.list_filings(start, end, LIST_TYPE)
        params = {"bgn_de": yyyymmdd(start), "end_de": yyyymmdd(end), "pblntf_ty": LIST_TYPE}
        body = {"list": rows, "page_revisions": revisions}
        return RawPayload("list:B", params, body, payload_sha256(body), int(self._now_ns()))

    def _split_list(self, start: date, end: date) -> RawPayload:
        """거래소공시 목록 한 창 — 켠 종류(주식분할·병합 결정 · 현금ㆍ현물배당결정)의 행만 싣는다(나머지 수만 건은 이름에
        ``주식분할``·``주식병합``·``배당결정`` 이 든 것만 이름별 건수로). 계보 = 쪽마다 sha(전체 쪽을 읽었다는 증거)."""
        rows, revisions = self._client.list_filings(start, end, SPLIT_LIST_TYPE)
        kept: list[dict[str, Any]] = []
        variants: dict[str, int] = {}
        for row in rows:
            name = str(row.get("report_nm") or "").strip()
            split = self.split_filings and classify_split_filing(name) is not None
            dividend = self.dividend_filings and classify_dividend_filing(name) is not None
            if split or dividend:
                kept.append(row)
            elif (self.split_filings and ("주식분할" in name or "주식병합" in name)) or (
                self.dividend_filings and "배당결정" in name
            ):
                key = report_body(name)[0]
                variants[key] = variants.get(key, 0) + 1
        params = {"bgn_de": yyyymmdd(start), "end_de": yyyymmdd(end), "pblntf_ty": SPLIT_LIST_TYPE}
        body = {"list": kept, "page_revisions": revisions, "name_variants": variants}
        return RawPayload("list:I", params, body, payload_sha256(body), int(self._now_ns()))

    # ── normalize ──────────────────────────────────────────────────────────
    def normalize(self, raw: RawBatch) -> list[dict[str, Any]]:
        return self.normalize_report(raw).rows

    def normalize_report(self, raw: RawBatch) -> NormalizedMajorReports:
        report = NormalizedMajorReports(skipped=list(self.failures))
        listings: dict[str, tuple[Mapping[str, Any], ReportClass, int]] = {}
        details: dict[tuple[str, str], list[Mapping[str, Any]]] = {}
        detail_received: dict[tuple[str, str], int] = {}
        #: 접수번호 → (읽은 칸, 표 행, 수신 시각) — 배당결정 원문.
        documents: dict[str, tuple[dict[str, Any], list[list[str]], int]] = {}
        for payload in raw.payloads:
            if payload.endpoint == "list:B":
                report.source_revisions.extend(payload.body.get("page_revisions", []))
                for row in payload.body["list"]:
                    name = str(row.get("report_nm") or "").strip()
                    found = classify_report(name)
                    if found is None:
                        key = report_body(name)[0] or "(빈 보고서명)"
                        report.unmapped_reports[key] = report.unmapped_reports.get(key, 0) + 1
                        continue
                    if self.endpoints is not None and found.endpoint not in self.endpoints:
                        report.out_of_scope_reports[found.type_ko] = (
                            report.out_of_scope_reports.get(found.type_ko, 0) + 1
                        )
                        continue
                    if found.endpoint is None:
                        report.no_detail_reports[found.type_ko] = (
                            report.no_detail_reports.get(found.type_ko, 0) + 1
                        )
                    rcept = str(row.get("rcept_no") or "").strip()
                    if not re.fullmatch(r"[0-9]{14}", rcept):
                        raise ValueError(f"DART list: rcept_no 형식이 아니다: {rcept!r}")
                    listings.setdefault(rcept, (row, found, payload.fetched_at_ns))
            elif payload.endpoint == "list:I":
                report.source_revisions.extend(payload.body.get("page_revisions", []))
                for name, count in (payload.body.get("name_variants") or {}).items():
                    report.split_name_variants[name] = (
                        report.split_name_variants.get(name, 0) + count
                    )
                for row in payload.body["list"]:
                    found = classify_exchange_filing(str(row.get("report_nm") or ""))
                    if found is None:
                        raise ValueError(
                            f"list:I 에 주식분할·병합 결정·배당결정이 아닌 행: {row.get('report_nm')!r}"
                        )
                    rcept = str(row.get("rcept_no") or "").strip()
                    if not re.fullmatch(r"[0-9]{14}", rcept):
                        raise ValueError(f"DART list: rcept_no 형식이 아니다: {rcept!r}")
                    listings.setdefault(rcept, (row, found, payload.fetched_at_ns))
            elif payload.endpoint.startswith("document:"):
                rcept = payload.params["rcept_no"]
                report.source_revisions.append(f"dart:document:{rcept}:{payload.sha256}")
                files = payload.body.get("files") or {}
                cells: list[list[str]] = []
                for name in sorted(files):
                    cells.extend(dart_dividend.table_rows(files[name]))
                documents.setdefault(
                    rcept, (dart_dividend.dividend_decision(files), cells, payload.fetched_at_ns)
                )
            elif payload.endpoint.startswith("detail:"):
                endpoint = payload.endpoint.partition(":")[2]
                report.source_revisions.append(
                    f"dart:{endpoint}:{payload.params['corp_code']}:{payload.params['bgn_de']}-"
                    f"{payload.params['end_de']}:{payload.sha256}"
                )
                fresh: dict[tuple[str, str], list[Mapping[str, Any]]] = {}
                for row in payload.body.get("list", []):
                    rcept = str(row.get("rcept_no") or "").strip()
                    fresh.setdefault((rcept, endpoint), []).append(dict(row))
                for key, rows in fresh.items():
                    # 겹치는 조회(같은 접수번호가 두 응답에)면 먼저 온 응답 하나만 — 행을 두 번 싣지 않는다.
                    if key not in details:
                        details[key] = rows
                        detail_received[key] = payload.fetched_at_ns
            else:
                raise ValueError(f"모르는 응답: {payload.endpoint}")
        for rcept in sorted(listings):
            row, found, listed_at = listings[rcept]
            endpoint, type_ko, correction = found.endpoint, found.type_ko, found.correction
            available = parse_dart_date(str(row.get("rcept_dt") or "")) or parse_dart_date(
                rcept[:8]
            )
            if available is None:
                raise ValueError(f"DART list {rcept}: 접수일이 없다")
            code = str(row.get("stock_code") or "").strip()
            if not code:
                report.unlisted += 1
                continue
            detail = details.get((rcept, endpoint)) if endpoint is not None else None
            received = detail_received.get((rcept, endpoint), listed_at)
            cells: list[list[str]] | None = None
            if found.dividend and rcept in documents:
                fields, cells, received = documents[rcept]
                detail = [fields]
            instrument = self._resolve(code, available, received, report, row)
            if instrument is None:
                continue
            status = detail_status(found, str(row.get("rm") or ""), detail)
            report.detail_statuses[status] = report.detail_statuses.get(status, 0) + 1
            if status == MISSING:
                report.missing_detail += 1
            payload = {
                "report": {name: row.get(name) for name in LIST_FIELDS},
                "detail": detail,
                "detail_status": status,
                "type": endpoint,
                "type_ko": type_ko,
                "correction": correction,
            }
            if found.dividend:
                payload["cells"] = cells
            report.rows.append(
                event_row(
                    source_id=PROVIDER_ID,
                    source_event_id=rcept,
                    event_kind=EVENT_KIND,
                    source_event_kind=found.source_event_kind,
                    instrument_id=instrument,
                    payload=payload,
                    ingested_at_ns=received,
                    available_date=available,
                    quality="HEALTHY" if status == PRESENT and not correction else "DEGRADED",
                )
            )
        if report.unlisted:
            report.skipped.append(
                f"비상장(종목코드 없음) 주요사항보고서 {report.unlisted}건 — 행 없음"
            )
        if report.detail_statuses:
            report.skipped.append(
                "세부 상태별 행 "
                + json.dumps(report.detail_statuses, ensure_ascii=False, sort_keys=True)
                + f" — {PRESENT} 외 DEGRADED(SUPERSEDED = 이후 정정판에만 세부 · ATTACHMENT_ONLY = 첨부만 바뀐 판 ·"
                f" NOT_AVAILABLE = DS005 세부 API 없음)"
            )
        if report.missing_detail:
            report.skipped.append(
                f"세부 응답에 없는 접수번호 {report.missing_detail}건 — detail_status=MISSING · DEGRADED"
            )
        if report.unmapped_reports:
            report.skipped.append(
                f"DS005 종류로 맞지 않는 주요사항 공시 {sum(report.unmapped_reports.values())}건(이름별 = manifest)"
            )
        if report.out_of_scope_reports:
            report.skipped.append(
                "세부 범위(endpoints) 밖이라 행을 만들지 않은 종류: "
                + json.dumps(report.out_of_scope_reports, ensure_ascii=False, sort_keys=True)
            )
        if report.split_name_variants:
            report.skipped.append(
                "거래소공시 중 '주식분할'·'주식병합'·'배당결정' 이 들어 있으나 표와 다른 보고서명(행 없음): "
                + json.dumps(report.split_name_variants, ensure_ascii=False, sort_keys=True)
            )
        report.unresolved_symbols = sorted(set(report.unresolved_symbols))
        report.source_revisions = sorted(set(report.source_revisions))
        return report

    def _resolve(
        self,
        code: str,
        available: str,
        received: int,
        report: NormalizedMajorReports,
        row: Mapping[str, Any],
    ) -> str | None:
        day_end = datetime.fromisoformat(available).replace(tzinfo=KST) + timedelta(days=1)
        at_ns = min(int(day_end.timestamp()) * 1_000_000_000 - 1, received)
        instrument, status = resolve_canonical(
            self.symbol_master, "KR", code, provider=self.symbol_provider, at_ns=at_ns
        )
        if instrument is None:
            report.unresolved_symbols.append(f"{code}:{status}")
            # 목록이 주는 법인구분(Y 유가 · K 코스닥 · N 코넥스 · E 기타)과 이름 — 상폐·스팩 여부는 여기서 짐작하지 않는다.
            cls = str(row.get("corp_cls") or "?").strip() or "?"
            report.unresolved_listing.setdefault(
                code, f"{cls} {str(row.get('corp_name') or '').strip()}".strip()
            )
        return instrument


def regresses(previous: Mapping[str, Any], incoming: Mapping[str, Any]) -> bool:
    """세부가 있던 사건에 세부 없는 응답 = 유지(정정이 아니다).

    MISSING(일시 결손)뿐 아니라 SUPERSEDED 도 — 그 판의 세부는 받았을 때 맞았고, 이후 정정판은 자기 접수번호의 사건으로
    따로 남는다. 세부 있던 revision 을 세부 없는 revision 으로 덮지 않는다.
    """
    old = json.loads(previous["payload_json"])
    new = json.loads(incoming["payload_json"])
    return old.get("detail_status") == PRESENT and new.get("detail_status") != PRESENT


#: The same rule as the events merge kernel runs it (``stock_data::rows_merge::events::Regress::DartDetailStatus``) —
#: ``normalize.events.merge_events`` passes this name to Rust instead of calling the function per row.
regresses.policy = "dart_detail_status"  # type: ignore[attr-defined]


def endpoints() -> Sequence[str]:
    return [endpoint for endpoint, _name in REPORT_TYPES]


__all__ = [
    "ATTACHMENT_ONLY",
    "CORPORATE_ACTION_ENDPOINTS",
    "CORRECTION_LOOKBACK_DAYS",
    "DEFAULT_DAYS",
    "DEFAULT_MAX_CALLS",
    "DETAIL_STATUSES",
    "EVENT_KIND",
    "MISSING",
    "NOT_AVAILABLE",
    "NO_DETAIL_TYPES",
    "PRESENT",
    "PROVIDER_ID",
    "PROVIDER_VERSION",
    "REPORT_TYPES",
    "SPLIT_FILING_TYPES",
    "SUPERSEDED",
    "UNPARSED",
    "CallBudget",
    "DartMajorReportsProvider",
    "NormalizedMajorReports",
    "ReportClass",
    "classify_dividend_filing",
    "classify_exchange_filing",
    "classify_report",
    "classify_split_filing",
    "detail_status",
    "endpoints",
    "regresses",
    "report_body",
    "report_type",
]
