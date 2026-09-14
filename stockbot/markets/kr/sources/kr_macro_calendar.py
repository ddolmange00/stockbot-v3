"""KR-MC — 국가데이터처(mods.go.kr) 경제지표 발표 캘린더 provider (W4-P0b).

**왜 신설했나**: 저장소의 경제 캘린더는 US 전용이었다 — BLS ICS·FRED releases·ForexFactory 주간
export 는 전부 미국 축이고, ForexFactory 실측(2026-09-05 lead probe: 114행 USD 27·EUR 26·JPY 10·
CNY 4…)에 **KRW 는 0행**이다.  즉 KR 지표 발표 시각을 아는 소스가 하나도 없었다.

**소스와 이용약관(원문 실독 2026-09-05)**
  * 월간 보도계획 ``https://mods.go.kr/newsPln.es?mid=a10305000000`` — 서버 렌더 HTML 표
    (보도일자/보도시간/보도자료명/담당과/비고).  실측 200 · 99,132 B · UTF-8.
  * 연간 보도계획 ``https://mods.go.kr/ansk/file/schedule_<YYYY>.xlsx`` — 무인증 정적 파일.
    실측 200 · 21,230 B · 유효 xlsx(201행).  **HEAD 는 403 이라 GET 만 쓴다**(서버 메서드 제한).
  * robots(``https://mods.go.kr/robots.txt`` 200 · 109 B) 원문 전량 = ``User-agent: *`` /
    ``Disallow: /ksows/wisenut/`` + Googlebot 전용 1행.  위 두 경로는 **금지 목록 밖**이다.
  * 저작권정책(``/menu.es?mid=a10706000000`` 실독): "저작권법 제24조의2 … 공공누리(KOGL)를
    부착하고 있으며, 별도의 이용허락 없이 자유이용이 가능", 모든 출처표시 유형은 **출처를 반드시
    표시**.  다만 **보도계획 페이지에 유형 배지(제1~4유형)가 없다** — 실측: 페이지 전체에
    ``공공누리`` 2회(푸터 마크 링크)뿐이고 유형 문자열 0회.
  * 따라서 **유형 미확인 = 상업적 이용 가능 여부 미확정**.  제2/제4유형이면 상업적 이용 금지이므로
    수집은 :data:`KR_MACRO_CALENDAR_ENABLED_ENV` **기본 OFF**(fail-closed)이고, owner 가 유형을
    확인(공공저작물 관리책임관 042-481-6902 — 페이지 명시 연락처)한 뒤에만 켠다.  켜진 뒤에도 모든
    행이 :data:`SOURCE_ATTRIBUTION` 을 달고 나가 표면까지 출처표시가 따라간다.

**PIT 계약**: 보도계획은 사전(forward-looking) 일정이라 "발표 예정 시각"이 사실이다.  행은
``scheduled_at_utc``(KST → UTC 변환) 하나만 시각으로 싣고 ``actual`` 은 만들지 않는다(값 소스가
아니다).  수집 시각은 ``received_at_utc``/receipt ``captured_at_utc`` 로만 남기며, 일정이 바뀌면
새 스냅샷이 쌓일 뿐 과거 관측을 고쳐 쓰지 않는다(:class:`MacroReleaseStore` append-only 계약).

**층위(신뢰 우선순위)**
  L1 월간 보도계획 = 당월 **정본**(정정이 반영되는 채널).
  L2 연간 보도계획 XLSX = 연 지평 벌크.  같은 (kind, 대상월)을 L1 이 덮으면 L2 행은 canonical 에서
     빠지고 ``OFFICIAL_SCHEDULE_SUPERSEDED`` 로 별도 보존된다(일정 변경 관측 = 버리지 않는다).

**추적 kind 3종**: 소비자물가동향(CPI)·고용동향(EMPLOYMENT)·산업활동동향(INDUSTRIAL_ACTIVITY).
임의 선정이 아니라 **발행처 자신의 묶음**이다 — 보도계획 페이지의 별도 다운로드 항목이
"2026년 **물가, 고용, 산업활동** 보도계획"(원문)이다.  나머지 보도자료(MOU·학술대회·인구동향 등)는
``NO_KIND_MATCH`` 로 집계만 하고 행을 만들지 않는다(US ``parse_bls_calendar_detail`` 동형).

**소비자**
  * KR 사실시트 — :func:`load_kr_macro_upcoming` (표시 전용 소축).
  * 진입 리스크 예산 다이얼 — :func:`read_kr_macro_event_soon` / :func:`load_kr_macro_event_soon`.
    US ``US_EVENT_SOON_SIZE_MULT`` 대칭이되 **기본 배수 1.0 = OFF**다: KR 발표 임박의 사이징 효과는
    이 저장소에서 **한 번도 측정된 적이 없다**(UNMEASURED_PRIOR — US 의 0.5 는 미 지표 문헌 관례라
    KR 로 그대로 옮길 근거가 없다).  진입 경로 배선은 별도 SH 소관이며 이 모듈은 판독기만 낸다.
  * PIT 원장 — :class:`MacroReleaseStore` (``country="KR"``).  **주의(배선 선행조건)**: 현재
    ``trade/application/refresh_desk_market_data.py:1048 _macro_rows`` 와
    ``trade/infra/surface_export.py:5060,5117`` 은 같은 원장을 **country 필터 없이** 읽어 US 브리핑
    ``econ_calendar``(→ ``read_us_event_soon`` US 진입 게이트)와 "지표 발표 해석" 카드로 투영한다.
    KR 행을 공용 ``macro_releases.sqlite3`` 에 넣기 전에 그 3곳에 country 필터가 들어가야 한다 —
    그래서 :func:`refresh_kr_macro_calendar` 의 ``store`` 는 **기본 None(적재 안 함)**이고, 호출자가
    명시로 주입할 때만 적재한다(조용한 오염 대신 명시 배선).
"""
from __future__ import annotations

import hashlib
import logging
import re
import xml.etree.ElementTree as ET
import zipfile
from collections.abc import Callable, Iterable, Mapping, Sequence
from dataclasses import dataclass
from datetime import UTC, datetime, timedelta
from html.parser import HTMLParser
from io import BytesIO
from pathlib import Path
from typing import Any, Protocol
from urllib.parse import urlparse
from zoneinfo import ZoneInfo

import httpx

from stockbot.shared.utils.atomic_json import JsonStateRead, read_json_state, write_json
from stockbot.shared.utils.time_utils import market_trading_date, utc_now

log = logging.getLogger(__name__)

KR_MACRO_CALENDAR_FILENAME = "kr_macro_calendar.json"
KR_MACRO_CALENDAR_SCHEMA = "kr_macro_calendar.v1"

MONTHLY_PLAN_URL = "https://mods.go.kr/newsPln.es?mid=a10305000000"
ANNUAL_PLAN_URL_TEMPLATE = "https://mods.go.kr/ansk/file/schedule_{year}.xlsx"
MONTHLY_SOURCE = "MODS_MONTHLY_PLAN"
ANNUAL_SOURCE = "MODS_ANNUAL_PLAN"
_HOST_ALLOWLIST = frozenset({"mods.go.kr"})
_MAX_RESPONSE_BYTES = 2_000_000

# 저작권정책 원문 예시 형식("'국가데이터처, mods.go.kr'에서 무료로 다운받으실 수 있습니다")에 맞춘
# 출처표시.  모든 행에 실려 화면까지 함께 간다 — 출처표시는 어느 KOGL 유형에서도 의무다.
SOURCE_ATTRIBUTION = "국가데이터처(mods.go.kr) 보도계획"
LICENSE_STATUS = "KOGL_TYPE_UNCONFIRMED"
LICENSE_NOTE = (
    "국가데이터처 저작권정책은 공공누리 부착 저작물의 자유이용을 안내하나 보도계획 페이지에 "
    "유형(제1~4유형) 표기가 없다. 제2/제4유형이면 상업적 이용이 금지되므로 owner 가 유형을 "
    "확인하기 전까지 수집은 기본 OFF 다."
)

# ── env 계약(소비자가 참조하는 SSOT — 이 모듈은 env 를 직접 읽지 않는다) ──────────────
KR_MACRO_CALENDAR_ENABLED_ENV = "KR_MACRO_CALENDAR_ENABLED"
KR_MACRO_EVENT_SOON_SIZE_MULT_ENV = "KR_MACRO_EVENT_SOON_SIZE_MULT"
# 기본 1.0 = 다이얼 OFF(축소 없음). US 의 0.5 는 미 지표 문헌 관례이고 KR 표본은 0 이다.
KR_MACRO_EVENT_SOON_SIZE_MULT_DEFAULT = 1.0
KR_MACRO_EVENT_SOON_BASIS = "UNMEASURED_PRIOR"
# 발표 "직전" 창(시간). KR 지표는 08:00/12:00 KST 로 분 단위까지 공표되므로 US 의 날짜 창보다
# 좁게 잡을 수 있다. 발표가 끝난 시각은 불확실성이 해소된 것이라 창에서 제외한다(과거 미포함).
KR_MACRO_EVENT_SOON_WINDOW_HOURS = 24

_KST = ZoneInfo("Asia/Seoul")
_WEEKDAY_TOKENS = "월화수목금토일"
_ANNUAL_REFETCH_DAYS = 7

# 추적 kind — 발행처 자신의 묶음("물가, 고용, 산업활동 보도계획")과 동일.  실 fixture 의
# sharedStrings 405개 전수 대조로 과매칭 0 확인: "지역별고용조사"·"이민자체류실태및고용조사"·
# "운수업조사[물류산업통계 포함]" 은 아래 조각 어느 것도 포함하지 않는다.
_TITLE_KINDS: tuple[tuple[str, str], ...] = (
    ("소비자물가동향", "CPI"),
    ("고용동향", "EMPLOYMENT"),
    ("산업활동동향", "INDUSTRIAL_ACTIVITY"),
)
KR_MACRO_KIND_LABELS: dict[str, str] = {
    "CPI": "소비자물가동향",
    "EMPLOYMENT": "고용동향",
    "INDUSTRIAL_ACTIVITY": "산업활동동향",
}

# xlsx 내장 시각 서식 id(h:mm 계열).  경과시간(46)·분초(45/47)는 하루 중 시각이 아니라 제외한다.
_BUILTIN_TIME_NUMFMT_IDS = frozenset({"18", "19", "20", "21"})
_XLSX_NS = "{http://schemas.openxmlformats.org/spreadsheetml/2006/main}"

FetchText = Callable[[str], str]
FetchBytes = Callable[[str], bytes]


class MacroReleaseSink(Protocol):
    """:class:`trade.infra.macro_release_store.MacroReleaseStore` 의 구조적 타입.

    provider(observe) → infra 직접 import 는 의존 방향 위반이라 형상으로만 받는다.
    """

    def capture(
        self, rows: Iterable[Mapping[str, Any]], raw_receipts: Iterable[Mapping[str, Any]]
    ) -> None: ...


@dataclass(frozen=True)
class KrMacroCalendarConfig:
    """수집 스위치와 주입 가능한 HTTP 경계(무네트워크 테스트·read-only probe 용)."""

    fetch_text: FetchText | None = None
    fetch_bytes: FetchBytes | None = None
    timeout_sec: float = 15.0
    max_response_bytes: int = _MAX_RESPONSE_BYTES


# ── 순수 파서 ────────────────────────────────────────────────────────────────────


def _normalize(text: object) -> str:
    return re.sub(r"\s+", " ", str(text or "")).strip()


def _kind(title: object) -> str | None:
    normalized = _normalize(title)
    for fragment, kind in _TITLE_KINDS:
        if fragment in normalized:
            return kind
    return None


def _data_period(title: object) -> str | None:
    """보도자료명 앞머리의 대상 기간("2026년 8월 …") → ``YYYY-MM``.  없으면 None(추측 금지)."""
    match = re.match(r"\s*(\d{4})\s*년\s*(\d{1,2})\s*월", str(title or ""))
    if match is None:
        return None
    month = int(match.group(2))
    return f"{int(match.group(1)):04d}-{month:02d}" if 1 <= month <= 12 else None


def _zulu(value: datetime) -> str:
    return value.astimezone(UTC).isoformat(timespec="seconds").replace("+00:00", "Z")


def _aware(moment: datetime | None) -> datetime:
    if moment is None:
        return utc_now()
    return (moment if moment.tzinfo is not None else moment.replace(tzinfo=UTC)).astimezone(UTC)


def _parse_date_token(token: str) -> tuple[int, int, str] | None:
    """``9.2.(수)`` / ``2.26(목)`` / ``9. 8.(화)`` → ``(월, 일, 요일문자)``.

    실측 변형 3종을 그대로 받는다(연간 XLSX 201행에 마침표 누락·공백 삽입이 섞여 있다).
    연도는 토큰에 없으므로 호출자가 문서 문맥에서 주고, 요일 문자로 교차검증한다.
    """
    compact = re.sub(r"\s+", "", token or "")
    match = re.fullmatch(r"(\d{1,2})\.(\d{1,2})\.?\(([월화수목금토일])\)", compact)
    if match is None:
        return None
    return int(match.group(1)), int(match.group(2)), match.group(3)


def _parse_time_token(token: str) -> tuple[int, int] | None:
    match = re.fullmatch(r"(\d{1,2}):(\d{2})", re.sub(r"\s+", "", token or ""))
    if match is None:
        return None
    hour, minute = int(match.group(1)), int(match.group(2))
    return (hour, minute) if hour <= 23 and minute <= 59 else None


def _release_row(
    *,
    year: int,
    month: int,
    day: int,
    weekday_token: str,
    hour: int,
    minute: int,
    title: str,
    division: str,
    source: str,
    source_url: str,
    fallback_years: Sequence[int] = (),
) -> tuple[dict[str, Any] | None, str | None]:
    """검증된 일정 행 또는 ``(None, 사유)``.  요일 토큰과 어긋나는 날짜는 만들지 않는다."""
    kind = _kind(title)
    if kind is None:
        return None, "NO_KIND_MATCH"
    scheduled_kst: datetime | None = None
    for candidate_year in (year, *fallback_years):
        try:
            local = datetime(candidate_year, month, day, hour, minute, tzinfo=_KST)
        except ValueError:
            continue
        if _WEEKDAY_TOKENS[local.weekday()] == weekday_token:
            scheduled_kst = local
            break
    if scheduled_kst is None:
        # 요일 불일치 = 문서의 연도 문맥과 날짜가 어긋난다.  UTC 사실로 승격하지 않는다.
        return None, "WEEKDAY_MISMATCH"
    release_date = scheduled_kst.date().isoformat()
    row: dict[str, Any] = {
        "schema": "macro_release.v1",
        "event_id": f"KR:MODS:{kind}:{release_date}",
        "kind": kind,
        "country": "KR",
        "scheduled_at_utc": _zulu(scheduled_kst),
        "scheduled_at_kst": scheduled_kst.isoformat(timespec="seconds"),
        "source_type": "FACT",
        "schedule_source": source,
        "source_url": source_url,
        "quality": "OFFICIAL_SCHEDULE",
        "title": _normalize(title),
        "owner_division": _normalize(division) or None,
        "source_attribution": SOURCE_ATTRIBUTION,
    }
    period = _data_period(title)
    if period is not None:
        row["data_period"] = period
    return row, None


class _PlanTableParser(HTMLParser):
    """보도계획 ``<table>`` 의 셀 텍스트 수집(stdlib — 저장소 HTML 파싱 관례)."""

    def __init__(self) -> None:
        super().__init__(convert_charrefs=True)
        self.rows: list[list[str]] = []
        self.headers: list[str] = []
        self._in_row = False
        self._in_cell = False
        self._is_header_cell = False
        self._cell: list[str] = []
        self._row: list[str] = []

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        if tag == "tr":
            self._in_row, self._row = True, []
        elif tag in {"td", "th"} and self._in_row:
            self._in_cell, self._cell, self._is_header_cell = True, [], tag == "th"

    def handle_endtag(self, tag: str) -> None:
        if tag in {"td", "th"} and self._in_cell:
            text = _normalize("".join(self._cell))
            (self.headers if self._is_header_cell else self._row).append(text)
            self._in_cell = False
        elif tag == "tr" and self._in_row:
            if self._row:
                self.rows.append(self._row)
            self._in_row = False

    def handle_data(self, data: str) -> None:
        if self._in_cell:
            self._cell.append(data)


def parse_monthly_plan(html: str) -> tuple[list[dict[str, Any]], dict[str, Any]]:
    """월간 보도계획 HTML → (일정 행, 파싱 통계).

    통계에 드롭 사유를 남겨 "전량 유실"이 "빈 캘린더"로 위장하지 못하게 한다(US 동형).
    연도는 표에 없고 제목(``2026년 09월 보도계획``)에만 있으므로 제목에서만 읽는다 — 없으면
    행을 하나도 만들지 않는다(오늘 연도로 추측하지 않는다).
    """
    dropped: dict[str, int] = {}

    def drop(reason: str) -> None:
        dropped[reason] = dropped.get(reason, 0) + 1

    heading = re.search(r"(\d{4})\s*년\s*(\d{1,2})\s*월\s*보도계획", html)
    plan_month: int | None = None
    if heading is not None:
        plan_year, plan_month = int(heading.group(1)), int(heading.group(2))
    else:
        whole_year = re.search(r"(\d{4})\s*년\s*전체\s*보도계획", html)
        plan_year = int(whole_year.group(1)) if whole_year is not None else 0
    parser = _PlanTableParser()
    parser.feed(html)
    stats: dict[str, Any] = {
        "table_row_count": len(parser.rows),
        "header_seen": sorted({h for h in parser.headers if h}),
        "plan_year": plan_year or None,
        "plan_month": plan_month,
    }
    if not plan_year:
        stats["dropped_counts"] = {"NO_PLAN_PERIOD": len(parser.rows)}
        stats["row_count"] = 0
        return [], stats

    rows: list[dict[str, Any]] = []
    for cells in parser.rows:
        if len(cells) < 4:
            drop("SHORT_ROW")
            continue
        parsed_date = _parse_date_token(cells[0])
        if parsed_date is None:
            drop("UNPARSED_DATE")
            continue
        parsed_time = _parse_time_token(cells[1])
        if parsed_time is None:
            # 시각 없는 계획행은 "언제"가 없다 — 00:00 으로 채우면 가짜 정밀도가 된다.
            drop("UNPARSED_TIME")
            continue
        month, day, weekday = parsed_date
        # 12월 페이지가 1월 일정을 함께 실을 때만 연도 이월을 후보로 둔다(요일 토큰이 최종 판정).
        fallback = (
            (plan_year + 1,) if plan_month == 12 and month == 1
            else (plan_year - 1,) if plan_month == 1 and month == 12
            else ()
        )
        row, reason = _release_row(
            year=plan_year, month=month, day=day, weekday_token=weekday,
            hour=parsed_time[0], minute=parsed_time[1],
            title=cells[2], division=cells[3],
            source=MONTHLY_SOURCE, source_url=MONTHLY_PLAN_URL, fallback_years=fallback,
        )
        if row is None:
            drop(reason or "UNPARSED_ROW")
            continue
        rows.append(row)
    rows.sort(key=lambda row: (row["scheduled_at_utc"], row["event_id"]))
    stats["dropped_counts"] = dropped
    stats["row_count"] = len(rows)
    return rows, stats


def _xlsx_shared_strings(archive: zipfile.ZipFile) -> list[str]:
    try:
        raw = archive.read("xl/sharedStrings.xml")
    except KeyError:
        return []
    return [
        "".join(node.text or "" for node in item.iter(f"{_XLSX_NS}t"))
        for item in ET.fromstring(raw)
    ]


def _xlsx_time_style_indexes(archive: zipfile.ZipFile) -> frozenset[int]:
    """시각 서식이 걸린 cellXfs 인덱스 집합.

    보도시간 칸은 문자열 ``12:00`` 과 **엑셀 시각 일련값**(0.5 = 12:00)이 섞여 있다(실측: 201행 중
    22행이 숫자).  숫자 셀은 서식이 시각일 때만 시각으로 읽는다 — 서식 확인 없이 숫자를 시각으로
    바꾸면 그냥 추측이다.
    """
    try:
        styles = ET.fromstring(archive.read("xl/styles.xml"))
    except KeyError:
        return frozenset()
    custom_time_ids = {
        str(node.get("numFmtId")): str(node.get("formatCode") or "")
        for node in styles.iter(f"{_XLSX_NS}numFmt")
    }
    cell_xfs = styles.find(f"{_XLSX_NS}cellXfs")
    if cell_xfs is None:
        return frozenset()
    time_indexes: set[int] = set()
    for index, xf in enumerate(cell_xfs):
        fmt_id = str(xf.get("numFmtId") or "")
        code = custom_time_ids.get(fmt_id)
        is_time = fmt_id in _BUILTIN_TIME_NUMFMT_IDS or (
            code is not None and "h" in code.lower() and ":" in code
        )
        if is_time:
            time_indexes.add(index)
    return frozenset(time_indexes)


def _xlsx_cell_value(
    cell: ET.Element, shared: list[str]
) -> tuple[str | None, bool]:
    """``(값, 숫자여부)``.  공유문자열/인라인문자열/숫자를 구분해 돌려준다."""
    cell_type = cell.get("t")
    if cell_type == "inlineStr":
        inline = cell.find(f"{_XLSX_NS}is")
        if inline is None:
            return None, False
        return "".join(node.text or "" for node in inline.iter(f"{_XLSX_NS}t")), False
    value = cell.find(f"{_XLSX_NS}v")
    if value is None or value.text is None:
        return None, False
    if cell_type == "s":
        try:
            return shared[int(value.text)], False
        except (ValueError, IndexError):
            return None, False
    return value.text, cell_type is None


def _serial_time(raw: str) -> tuple[int, int] | None:
    try:
        fraction = float(raw)
    except (TypeError, ValueError):
        return None
    if not 0.0 <= fraction < 1.0:
        return None
    minutes = round(fraction * 24 * 60)
    return (minutes // 60) % 24, minutes % 60


def parse_annual_plan(content: bytes) -> tuple[list[dict[str, Any]], dict[str, Any]]:
    """연간 보도계획 XLSX(bytes) → (일정 행, 파싱 통계).

    stdlib ``zipfile`` + ``ElementTree`` 만 쓴다(저장소에 openpyxl 없음 · dart_client 동형).
    연도는 A1 제목("2026년 국가데이터처 연간 보도계획")에서만 읽는다.
    """
    dropped: dict[str, int] = {}

    def drop(reason: str) -> None:
        dropped[reason] = dropped.get(reason, 0) + 1

    try:
        archive = zipfile.ZipFile(BytesIO(content))
    except (zipfile.BadZipFile, OSError) as exc:
        raise ValueError("annual plan is not a valid xlsx archive") from exc
    with archive:
        shared = _xlsx_shared_strings(archive)
        time_styles = _xlsx_time_style_indexes(archive)
        try:
            sheet = ET.fromstring(archive.read("xl/worksheets/sheet1.xml"))
        except (KeyError, ET.ParseError) as exc:
            raise ValueError("annual plan sheet1 is missing or malformed") from exc
    sheet_data = sheet.find(f"{_XLSX_NS}sheetData")
    sheet_rows = list(sheet_data) if sheet_data is not None else []

    plan_year = 0
    for row in sheet_rows[:5]:
        for cell in row:
            text, _ = _xlsx_cell_value(cell, shared)
            match = re.search(r"(\d{4})\s*년.*보도계획", str(text or ""))
            if match is not None:
                plan_year = int(match.group(1))
                break
        if plan_year:
            break
    stats: dict[str, Any] = {
        "sheet_row_count": len(sheet_rows),
        "plan_year": plan_year or None,
        "numeric_time_cells": 0,
    }
    if not plan_year:
        stats["dropped_counts"] = {"NO_PLAN_PERIOD": len(sheet_rows)}
        stats["row_count"] = 0
        return [], stats

    rows: list[dict[str, Any]] = []
    for sheet_row in sheet_rows:
        cells: dict[str, ET.Element] = {}
        for cell in sheet_row:
            reference = str(cell.get("r") or "")
            column = re.match(r"[A-Z]+", reference)
            if column is not None:
                cells[column.group(0)] = cell
        if "A" not in cells:
            continue
        date_text, _ = _xlsx_cell_value(cells["A"], shared)
        parsed_date = _parse_date_token(str(date_text or ""))
        if parsed_date is None:
            continue  # 제목/헤더/빈 행 — 계획행이 아니므로 드롭 사유로 세지 않는다
        time_cell = cells.get("B")
        time_text, numeric = (
            _xlsx_cell_value(time_cell, shared) if time_cell is not None else (None, False)
        )
        parsed_time = _parse_time_token(str(time_text or ""))
        if parsed_time is None and numeric and time_cell is not None:
            style_index = int(time_cell.get("s") or 0)
            if style_index in time_styles:
                parsed_time = _serial_time(str(time_text))
                if parsed_time is not None:
                    stats["numeric_time_cells"] += 1
            else:
                drop("TIME_CELL_NOT_TIME_FORMAT")
                continue
        if parsed_time is None:
            drop("UNPARSED_TIME")
            continue
        title_text, _ = _xlsx_cell_value(cells["C"], shared) if "C" in cells else (None, False)
        division_text, _ = _xlsx_cell_value(cells["D"], shared) if "D" in cells else (None, False)
        month, day, weekday = parsed_date
        row, reason = _release_row(
            year=plan_year, month=month, day=day, weekday_token=weekday,
            hour=parsed_time[0], minute=parsed_time[1],
            title=str(title_text or ""), division=str(division_text or ""),
            source=ANNUAL_SOURCE,
            source_url=ANNUAL_PLAN_URL_TEMPLATE.format(year=plan_year),
        )
        if row is None:
            drop(reason or "UNPARSED_ROW")
            continue
        rows.append(row)
    rows.sort(key=lambda row: (row["scheduled_at_utc"], row["event_id"]))
    stats["dropped_counts"] = dropped
    stats["row_count"] = len(rows)
    return rows, stats


def _supersede_key(row: Mapping[str, Any]) -> tuple[str, str]:
    """같은 발표의 동일성 = (kind, 대상월).  대상월이 없으면 발표월로 대신한다.

    ``event_id`` 는 **발표일**을 담아서 일정이 하루 밀리면 id 가 달라진다 — 그것만으로 dedupe 하면
    옛 날짜(연간 계획)와 새 날짜(월간 정정)가 둘 다 살아남아 유령 발표가 생긴다.
    """
    kind = str(row.get("kind") or "")
    period = str(row.get("data_period") or "") or str(row.get("scheduled_at_utc") or "")[:7]
    return kind, period


def merge_plan_rows(
    monthly: Iterable[Mapping[str, Any]], annual: Iterable[Mapping[str, Any]]
) -> tuple[list[dict[str, Any]], list[dict[str, Any]]]:
    """``(canonical, superseded)`` — 월간(정본)이 연간(벌크)을 덮는다.

    덮인 연간 행은 버리지 않고 ``OFFICIAL_SCHEDULE_SUPERSEDED`` 로 남긴다: "계획이 언제 어디서
    어디로 옮겨졌는가"는 그 자체가 관측이고, 조용히 사라지면 스토어에 남은 옛 일정이 왜 안 오는지
    설명할 수 없다.
    """
    canonical: dict[str, dict[str, Any]] = {}
    monthly_keys: dict[tuple[str, str], str] = {}
    for source_row in monthly:
        row = dict(source_row)
        canonical[str(row["event_id"])] = row
        monthly_keys[_supersede_key(row)] = str(row["event_id"])
    superseded: list[dict[str, Any]] = []
    for source_row in annual:
        row = dict(source_row)
        event_id = str(row["event_id"])
        winner = monthly_keys.get(_supersede_key(row))
        if winner is None:
            canonical.setdefault(event_id, row)
            continue
        if winner == event_id:
            continue  # 같은 일정을 두 소스가 동일하게 말한다 — 정본만 남긴다
        row["quality"] = "OFFICIAL_SCHEDULE_SUPERSEDED"
        row["superseded_by_event_id"] = winner
        superseded.append(row)
    ordered = sorted(
        canonical.values(), key=lambda row: (str(row["scheduled_at_utc"]), str(row["event_id"]))
    )
    superseded.sort(key=lambda row: (str(row["scheduled_at_utc"]), str(row["event_id"])))
    return ordered, superseded


# ── 수집(네트워크 경계) ──────────────────────────────────────────────────────────


def _check_url(url: str) -> None:
    parsed = urlparse(url)
    if parsed.scheme != "https" or parsed.hostname not in _HOST_ALLOWLIST:
        raise ValueError("kr macro calendar URL is not allowlisted")


def _default_fetch_bytes(config: KrMacroCalendarConfig, url: str) -> bytes:
    _check_url(url)
    with httpx.Client(timeout=config.timeout_sec, follow_redirects=False) as client:
        # HEAD 는 이 호스트에서 403 이다(실측) — GET 만 쓴다.
        response = client.get(url, headers={"User-Agent": "stockbot-v3 desk research"})
        response.raise_for_status()
        body = response.content
    if len(body) > config.max_response_bytes:
        raise ValueError("kr macro calendar response exceeds size cap")
    return body


def _default_fetch_text(config: KrMacroCalendarConfig, url: str) -> str:
    return _default_fetch_bytes(config, url).decode("utf-8", errors="replace")


def _parsed_none_reason(stats: Mapping[str, Any]) -> str:
    dropped = dict(stats.get("dropped_counts") or {})
    if dropped.get("NO_PLAN_PERIOD"):
        return "NO_PLAN_PERIOD"
    ranked = sorted(
        ((reason, count) for reason, count in dropped.items() if reason != "NO_KIND_MATCH"),
        key=lambda item: (-item[1], item[0]),
    )
    if ranked:
        return f"ALL_ROWS_DROPPED:{ranked[0][0]}"
    return "NO_TRACKED_RELEASE_IN_PLAN"


def collect_kr_macro_calendar(
    now: datetime,
    config: KrMacroCalendarConfig,
    *,
    fetch_annual_year: int | None = None,
) -> tuple[list[dict[str, Any]], list[dict[str, Any]], list[dict[str, Any]]]:
    """``(월간 행, 연간 행, 소스 receipt)``.  실패는 receipt 에 사유로 남고 예외로 새지 않는다.

    ``fetch_annual_year`` 가 None 이면 연간 파일을 아예 부르지 않는다(호출자의 주 1회 cadence).
    """
    fetch_text = config.fetch_text or (lambda url: _default_fetch_text(config, url))
    fetch_bytes = config.fetch_bytes or (lambda url: _default_fetch_bytes(config, url))
    captured_at = _zulu(now)
    receipts: list[dict[str, Any]] = []
    monthly: list[dict[str, Any]] = []
    annual: list[dict[str, Any]] = []

    try:
        html = fetch_text(MONTHLY_PLAN_URL)
        if not isinstance(html, str):
            raise TypeError("monthly plan response must be text")
        if len(html.encode()) > config.max_response_bytes:
            raise ValueError("kr macro calendar response exceeds size cap")
        monthly, stats = parse_monthly_plan(html)
        receipt: dict[str, Any] = {
            "source": MONTHLY_SOURCE,
            "captured_at_utc": captured_at,
            "status": "OK" if monthly else "PARSED_NONE",
            "row_count": len(monthly),
            "raw_sha256": hashlib.sha256(html.encode()).hexdigest(),
            "parse_stats": stats,
            "source_url": MONTHLY_PLAN_URL,
        }
        if not monthly:
            receipt["reason"] = _parsed_none_reason(stats)
        receipts.append(receipt)
    except Exception as exc:
        receipts.append({
            "source": MONTHLY_SOURCE,
            "captured_at_utc": captured_at,
            "status": "ERROR",
            "error_code": "SOURCE_FETCH_OR_PARSE_ERROR",
            "error_type": type(exc).__name__,
            "row_count": 0,
        })

    if fetch_annual_year is not None:
        url = ANNUAL_PLAN_URL_TEMPLATE.format(year=fetch_annual_year)
        try:
            content = fetch_bytes(url)
            if not isinstance(content, bytes | bytearray):
                raise TypeError("annual plan response must be bytes")
            if len(content) > config.max_response_bytes:
                raise ValueError("kr macro calendar response exceeds size cap")
            annual, stats = parse_annual_plan(bytes(content))
            receipt = {
                "source": ANNUAL_SOURCE,
                "captured_at_utc": captured_at,
                "status": "OK" if annual else "PARSED_NONE",
                "row_count": len(annual),
                "raw_sha256": hashlib.sha256(bytes(content)).hexdigest(),
                "parse_stats": stats,
                "source_url": url,
            }
            if not annual:
                receipt["reason"] = _parsed_none_reason(stats)
            receipts.append(receipt)
        except Exception as exc:
            receipts.append({
                "source": ANNUAL_SOURCE,
                "captured_at_utc": captured_at,
                "status": "ERROR",
                "error_code": "SOURCE_FETCH_OR_PARSE_ERROR",
                "error_type": type(exc).__name__,
                "row_count": 0,
            })
    return monthly, annual, receipts


def _event_receipts(
    rows: Iterable[Mapping[str, Any]], *, captured_at: str, evidence: str
) -> list[dict[str, Any]]:
    return [
        {
            "event_id": str(row["event_id"]),
            "captured_at_utc": captured_at,
            "source_type": "FACT",
            "raw_sha256": evidence,
        }
        for row in rows
    ]


# ── 일 캐시 갱신(러너/워커 슬롯 진입점) ────────────────────────────────────────────


def _cache_path(state_dir: str | Path) -> Path:
    return Path(state_dir) / KR_MACRO_CALENDAR_FILENAME


def _read_cache(state_dir: str | Path) -> dict[str, Any] | JsonStateRead:
    raw = read_json_state(_cache_path(state_dir))
    if isinstance(raw, JsonStateRead):
        return raw
    return raw if isinstance(raw, dict) else JsonStateRead.UNREADABLE


def _annual_due(cached: Mapping[str, Any] | None, *, today_kst: str, year: int) -> bool:
    """연간 파일 재조회 여부 — 주 1회 + 연도 전환 시.  월간 정정은 월간 페이지가 담당한다."""
    annual = (cached or {}).get("annual")
    if not isinstance(annual, dict) or int(annual.get("year") or 0) != year:
        return True
    fetched = str(annual.get("fetched_kst") or "")
    try:
        gap = (
            datetime.fromisoformat(today_kst).date() - datetime.fromisoformat(fetched).date()
        ).days
    except ValueError:
        return True
    return gap >= _ANNUAL_REFETCH_DAYS or gap < 0


def refresh_kr_macro_calendar(
    state_dir: str | Path,
    *,
    now: datetime | None = None,
    enabled: bool = False,
    store: MacroReleaseSink | None = None,
    config: KrMacroCalendarConfig | None = None,
    force: bool = False,
) -> dict[str, Any]:
    """KST 일 캐시 갱신(same-day = fetch 0).  절대 raise 하지 않는다(데몬 무중단 계약).

    콜 예산 = 하루 최대 2콜(월간 HTML 1 + 연간 XLSX 주 1회).  ``enabled=False``(기본)면 콜 0·쓰기 0.
    ``store`` 를 주면 같은 행을 PIT 원장에도 적재한다 — 공용 원장 오염 방지를 위해 기본은 None 이다
    (모듈 docstring "배선 선행조건" 참조).
    """
    moment = _aware(now)
    today_kst = market_trading_date("KR", moment)
    path = _cache_path(state_dir)
    try:
        if not enabled:
            return {
                "status": "DISABLED_BY_CONFIG",
                "row_count": 0,
                "reason": LICENSE_STATUS,
                "blank_reason": LICENSE_NOTE,
            }
        cached_raw = _read_cache(state_dir)
        cached = cached_raw if isinstance(cached_raw, dict) else None
        if cached_raw is JsonStateRead.UNREADABLE:
            log.warning("kr_macro_calendar: 캐시 판독 실패 — 새로 수집한다")
        if not force and cached is not None and cached.get("kst_date") == today_kst:
            return {
                "status": str((cached.get("health") or {}).get("status") or "OK"),
                "row_count": len(cached.get("rows") or []),
                "cached": True,
                "last_success_at": str(cached.get("generated_at_utc") or ""),
            }

        year = int(today_kst[:4])
        annual_due = _annual_due(cached, today_kst=today_kst, year=year)
        monthly, annual, receipts = collect_kr_macro_calendar(
            moment, config or KrMacroCalendarConfig(),
            fetch_annual_year=year if annual_due else None,
        )
        source_status = {
            str(receipt["source"]): str(receipt["status"]) for receipt in receipts
        }
        errors = sorted(
            name for name, status in source_status.items() if status.startswith("ERROR")
        )
        empty = sorted(
            name for name, status in source_status.items() if status == "PARSED_NONE"
        )
        reason = "; ".join(
            f"{receipt.get('source')!s}:{receipt.get('reason') or receipt.get('status')}"
            for receipt in receipts
        ) or "NO_SOURCE_ATTEMPTED"
        if source_status.get(MONTHLY_SOURCE) != "OK" and (cached or {}).get("rows"):
            # 정본 채널(월간 페이지)이 죽은 회차에 연간 벌크만으로 캘린더를 다시 그리면, 직전에
            # 월간 정정으로 덮었던 일정이 옛 날짜로 되살아난다.  실패한 회차는 아무것도 고치지
            # 않고 직전 캐시를 그대로 둔다(kr_earnings_calendar fail-soft 동형).
            log.warning("kr_macro_calendar: 월간 정본 실패 — 구 캐시 유지 (%s)", reason)
            return {
                "status": "PARTIAL",
                "row_count": len(cached.get("rows") or []),
                "kept_cache": True,
                "blank_reason": reason,
                "source_errors": errors,
                "empty_sources": empty,
            }

        cached_annual = (cached or {}).get("annual")
        annual_ok = source_status.get(ANNUAL_SOURCE) == "OK"
        annual_year = year
        # 성공한 회차에만 수집일을 전진시킨다 — 실패를 "오늘 받았다"로 적으면 주 1회 cadence 가
        # 다음 재시도를 일주일 미뤄 실패가 조용히 굳는다.
        annual_fetched_kst = today_kst if annual_ok else ""
        if not annual and isinstance(cached_annual, dict):
            # 이번 회차에 안 불렀거나(주 1회 cadence) 실패했으면 **직전 파싱분을 승계**한다.
            # 여기서 빈 목록으로 내려가면 연 지평이 사라지고 supersede 판정도 못 한다.
            reused = [row for row in cached_annual.get("rows") or [] if isinstance(row, dict)]
            annual = reused
            annual_year = int(cached_annual.get("year") or year)
            annual_fetched_kst = str(cached_annual.get("fetched_kst") or "")
            source_status.setdefault(ANNUAL_SOURCE, "REUSED_CACHE")
            if annual_due and ANNUAL_SOURCE in source_status:
                source_status[ANNUAL_SOURCE] = f"{source_status[ANNUAL_SOURCE]}_REUSED_CACHE"

        rows, superseded = merge_plan_rows(monthly, annual)
        if not rows:
            if (cached or {}).get("rows"):
                log.warning("kr_macro_calendar: 산출 0행 — 구 캐시 유지 (%s)", reason)
                return {
                    "status": "PARTIAL", "row_count": len(cached.get("rows") or []),
                    "kept_cache": True, "blank_reason": reason,
                    "source_errors": errors, "empty_sources": empty,
                }
            return {
                "status": "UNAVAILABLE_NO_PLAN_ROWS", "row_count": 0,
                "blank_reason": reason, "source_errors": errors, "empty_sources": empty,
            }

        captured_at = _zulu(moment)
        for row in (*rows, *superseded):
            row["received_at_utc"] = captured_at
            row["source_status"] = (
                "LIVE_OK"
                if source_status.get(str(row.get("schedule_source"))) == "OK"
                else f"SOURCE_{source_status.get(str(row.get('schedule_source')), 'UNKNOWN')}"
            )
        health = {
            "status": "PARTIAL" if errors or empty else "OK",
            "sources": source_status,
            "source_errors": errors,
            "empty_sources": empty,
        }
        payload = {
            "schema": KR_MACRO_CALENDAR_SCHEMA,
            "kst_date": today_kst,
            "generated_at_utc": captured_at,
            "source": SOURCE_ATTRIBUTION,
            "attribution": SOURCE_ATTRIBUTION,
            "license": {"status": LICENSE_STATUS, "note": LICENSE_NOTE},
            "health": health,
            "annual": {
                "year": annual_year,
                "fetched_kst": annual_fetched_kst,
                "rows": annual,
            },
            "rows": rows,
            "superseded": superseded,
        }
        write_json(path, payload)

        ledger = "SKIPPED_NO_STORE"
        if store is not None:
            evidence = hashlib.sha256(
                ":".join(
                    str(receipt.get("raw_sha256") or "") for receipt in receipts
                ).encode()
            ).hexdigest()
            store.capture(
                [*rows, *superseded],
                [
                    *receipts,
                    *_event_receipts(
                        (*rows, *superseded), captured_at=captured_at, evidence=evidence
                    ),
                ],
            )
            ledger = "CAPTURED"
        return {
            "status": health["status"],
            "row_count": len(rows),
            "superseded_count": len(superseded),
            "last_success_at": captured_at,
            "ledger": ledger,
            "source_errors": errors,
            "empty_sources": empty,
        }
    except Exception as exc:  # 워커/러너 무중단 계약 — 전파 금지
        log.warning("kr_macro_calendar: refresh 실패(fail-soft): %r", exc)
        return {
            "status": "ERROR",
            "row_count": 0,
            "error_type": type(exc).__name__,
            "blank_reason": "KR 매크로 캘린더 갱신 실패",
        }


# ── 판독기(소비자) ──────────────────────────────────────────────────────────────


def _cache_rows(state_dir: str | Path) -> list[dict[str, Any]] | None:
    """``None`` = 판독 실패(손상·스키마 결손).  빈 목록 = 정상 판독한 빈 캘린더."""
    raw = _read_cache(state_dir)
    if raw is JsonStateRead.MISSING:
        return []
    if raw is JsonStateRead.UNREADABLE or not isinstance(raw, dict):
        log.warning("kr_macro_calendar: 캘린더 판독 실패")
        return None
    rows = raw.get("rows")
    if not isinstance(rows, list):
        log.warning("kr_macro_calendar: 캘린더 스키마 결손 — rows 부재")
        return None
    return [row for row in rows if isinstance(row, dict)]


def read_kr_macro_event_soon(
    state_dir: str | Path,
    *,
    now: datetime | None = None,
    hours: int = KR_MACRO_EVENT_SOON_WINDOW_HOURS,
) -> bool | None:
    """발표 임박 **3상** 판독(US :func:`read_us_event_soon` 대칭).

      * ``True``  = 지금부터 ``hours`` 안에 추적 지표 발표가 예정돼 있다.
      * ``False`` = 정상 판독 결과 없다(캐시 부재 = 생산자 미가동 = inert 포함).
      * ``None``  = 판독 실패(손상·스키마 결손) **또는 달력 소진**(모든 일정이 과거 = 생산자가
        멎어 캘린더가 낡음).  "없다"와 "모른다"를 한 값으로 접지 않는다.

    발표가 끝난 시각은 창에 넣지 않는다 — 불확실성은 발표로 해소되고, 지난 발표로 진입을 계속
    조이면 근거 없는 상시 축소가 된다.
    """
    rows = _cache_rows(state_dir)
    if rows is None:
        return None
    if not rows:
        return False
    moment = _aware(now)
    horizon = moment + timedelta(hours=max(0, hours))
    latest = ""
    hit = False
    for row in rows:
        scheduled = str(row.get("scheduled_at_utc") or "")
        if not scheduled or str(row.get("kind") or "") not in KR_MACRO_KIND_LABELS:
            continue
        latest = max(latest, scheduled)
        if _zulu(moment) <= scheduled <= _zulu(horizon):
            hit = True
    if hit:
        return True
    if latest and latest < _zulu(moment):
        log.warning("kr_macro_calendar: 캘린더 소진(마지막 일정 %s) — 임박 판독 불가", latest)
        return None
    return False


def load_kr_macro_event_soon(
    state_dir: str | Path,
    *,
    now: datetime | None = None,
    hours: int = KR_MACRO_EVENT_SOON_WINDOW_HOURS,
) -> bool:
    """보수 방향으로 접은 불리언 뷰 — 판독 실패/달력 소진은 True(주의)로 본다.

    이 값의 유일한 허용 용도는 **보수화**(신규 진입 리스크 예산 축소·추가 매수 보류)다. 청산·스톱·
    보호 관리를 이 값으로 막지 않는다(EXIT-always 불변식).
    """
    verdict = read_kr_macro_event_soon(state_dir, now=now, hours=hours)
    return True if verdict is None else verdict


def load_kr_macro_upcoming(
    state_dir: str | Path,
    *,
    now: datetime | None = None,
    days: int = 14,
    limit: int = 6,
) -> dict[str, Any]:
    """KR 사실시트/데스크용 소축 투영 — 다가오는 발표 목록과 결손 사유.

    표시 전용이다(판단·사이징 소비 금지).  출처표시는 :data:`SOURCE_ATTRIBUTION` 로 함께 나간다.
    """
    if _read_cache(state_dir) is JsonStateRead.MISSING:
        # 수집 기본 OFF(KOGL 유형 미확인) 또는 첫 배치 전 — "예정 발표 없음"으로 위장하지 않는다.
        return {
            "status": "EMPTY", "rows": [], "attribution": SOURCE_ATTRIBUTION,
            "blank_reason": (
                f"KR 경제지표 캘린더 캐시 없음 — 수집 기본 OFF({LICENSE_STATUS}: "
                f"{KR_MACRO_CALENDAR_ENABLED_ENV} 로 개방) 또는 첫 배치 전"
            ),
        }
    rows = _cache_rows(state_dir)
    if rows is None:
        return {
            "status": "BROKEN", "rows": [], "attribution": SOURCE_ATTRIBUTION,
            "blank_reason": "KR 경제지표 캘린더 캐시를 읽을 수 없습니다.",
        }
    moment = _aware(now)
    start, end = _zulu(moment), _zulu(moment + timedelta(days=max(0, days)))
    upcoming = [
        {
            "event_id": row.get("event_id"),
            "kind": row.get("kind"),
            "label": KR_MACRO_KIND_LABELS.get(str(row.get("kind") or ""), str(row.get("kind"))),
            "title": row.get("title"),
            "scheduled_at_utc": row.get("scheduled_at_utc"),
            "scheduled_at_kst": row.get("scheduled_at_kst"),
            "data_period": row.get("data_period"),
            "source_url": row.get("source_url"),
            "quality": row.get("quality"),
        }
        for row in rows
        if str(row.get("kind") or "") in KR_MACRO_KIND_LABELS
        and start <= str(row.get("scheduled_at_utc") or "") <= end
    ]
    upcoming.sort(key=lambda row: str(row.get("scheduled_at_utc") or ""))
    return {
        "status": "OK" if upcoming else "EMPTY",
        "rows": upcoming[: max(0, limit)],
        "attribution": SOURCE_ATTRIBUTION,
        "blank_reason": None if upcoming else f"향후 {days}일 내 예정된 KR 주요 지표 발표 없음",
    }


__all__ = [
    "ANNUAL_PLAN_URL_TEMPLATE",
    "ANNUAL_SOURCE",
    "KR_MACRO_CALENDAR_ENABLED_ENV",
    "KR_MACRO_CALENDAR_FILENAME",
    "KR_MACRO_CALENDAR_SCHEMA",
    "KR_MACRO_EVENT_SOON_BASIS",
    "KR_MACRO_EVENT_SOON_SIZE_MULT_DEFAULT",
    "KR_MACRO_EVENT_SOON_SIZE_MULT_ENV",
    "KR_MACRO_EVENT_SOON_WINDOW_HOURS",
    "KR_MACRO_KIND_LABELS",
    "LICENSE_NOTE",
    "LICENSE_STATUS",
    "MONTHLY_PLAN_URL",
    "MONTHLY_SOURCE",
    "SOURCE_ATTRIBUTION",
    "KrMacroCalendarConfig",
    "MacroReleaseSink",
    "collect_kr_macro_calendar",
    "load_kr_macro_event_soon",
    "load_kr_macro_upcoming",
    "merge_plan_rows",
    "parse_annual_plan",
    "parse_monthly_plan",
    "read_kr_macro_event_soon",
    "refresh_kr_macro_calendar",
]
