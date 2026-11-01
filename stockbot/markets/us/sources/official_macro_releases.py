"""Official macro schedules (BLS ICS, BEA release dates, Census), BLS and Census actuals and model nowcasts.

The parser boundary is intentionally pure.  Network collection is bounded, host-allowlisted and
injectable so tests and read-only probes never need credentials or persistent production paths.

설문 예상치(survey consensus)는 수집하지 않는다.  하나뿐이던 원천 ForexFactory 주간 export
(``https://nfs.faireconomy.media/ff_calendar_thisweek.json``)는 약관
(https://www.forexfactory.com/notices, 2026-10-18 확인)이 "calendar schedules and specs" 를
포함한 FEI 저작물의 복제·재배포를 사전 서면 동의 없이 금지해 2026-10-18 에 멈췄다.  그래서 새
행에는 ``survey_consensus`` 가 없고, 해석은 예상치 부재를 그 이유와 함께 드러낸다
(``macro_interpretation.usable_consensus``).  원장에 남은 ``FAIRECONOMY_WEEKLY_EXPORT`` 행은 과거
기록으로 그대로 읽힌다.
"""

from __future__ import annotations

import hashlib
import json
import re
from collections.abc import Callable, Iterable, Mapping
from dataclasses import dataclass
from datetime import UTC, datetime, timedelta, tzinfo
from email.utils import parsedate_to_datetime
from html import unescape as html_unescape
from typing import Any
from urllib.parse import urlparse
from xml.etree import ElementTree
from zoneinfo import ZoneInfo, ZoneInfoNotFoundError

import httpx

from stockbot.shared.contracts.macro_actual import BLS_ACTUAL_DEFINITIONS, BLS_LABOR_DEFINITIONS
from stockbot.shared.contracts.macro_release_scope import bls_release_kind

SOURCE_TYPES = frozenset({
    "FACT", "SURVEY_CONSENSUS", "MODEL_NOWCAST", "PREDICTION_MARKET", "DERIVED",
    "INTERPRETATION",
})

_BLS_ICS_URL = "https://www.bls.gov/schedule/news_release/bls.ics"
_BLS_API_URL = "https://api.bls.gov/publicAPI/v1/timeseries/data/"
# Cleveland Fed 인플레이션 나우캐스트(무키 공개 — 2026-08-26 실측: 페이지 차트가 이 JSON 을 직접
# 읽는다).  월간(MoM) 차트 파일 하나가 데이터월별 차트 목록이고 마지막 원소가 진행 중인 달이다.
_CLEVELAND_NOWCAST_URL = (
    "https://www.clevelandfed.org/-/media/files/webcharts/inflationnowcasting/"
    "nowcast_month.json?sc_lang=en"
)
# BEA 공식 발표일정(무키 공개 JSON — 2026-09-05 실측: 200 · 9,053 B · 지표 31종 ·
# ``"2026-09-30T12:30:00+00:00"`` 형태의 **UTC 오프셋 포함 시각**).  BLS ICS 는 CPI/PPI/고용만
# 다루고 FRED releases 는 날짜만 주므로, GDP·PCE 의 **발표 시각**은 이 파일이 유일한 무키 원천이다.
# 약관 근거 = ``www.bea.gov/robots.txt`` 가 이 경로를 막지 않고, BEA 산출물은 연방저작물
# (17 U.S.C. §105)이다(조사 W4 §1 ⑥ 행).  파일에 ``file_last_updated`` 가 함께 오므로 수집
# receipt 에 그대로 싣는다 — 미래 일정이 있어도 파일 자체가 낡았을 수 있다.
_BEA_RELEASE_DATES_URL = "https://apps.bea.gov/API/signup/release_dates.json"
# Census 경제지표 발표일정(무키 공개 HTML 목록 — 2026-10-18 실측: 지표·발표일·ET 시각·대상 기간, 행마다
# ``sorttable_customkey="YYYYMMDDHHMM"`` = 미 동부 현지 일시).  약관 근거 = 미 연방기관 저작물(17 U.S.C. §105, 저작권
# 없음) · ``www.census.gov/robots.txt`` 가 이 경로를 막지 않음(부록 'official schedule sources').  기본 목록은 최신 연도
# 달력이라 올해 달력(``-<연도>``)도 함께 읽는다.
_CENSUS_CALENDAR_URL = "https://www.census.gov/economic-indicators/calendar-listview.html"
_CENSUS_CALENDAR_YEAR_URL = "https://www.census.gov/economic-indicators/calendar-listview-{year}.html"
_CENSUS_SOURCE_URL = "https://www.census.gov/economic-indicators/calendar-listview.html"
_HOST_ALLOWLIST = frozenset({
    "www.bls.gov", "api.bls.gov", "www.clevelandfed.org", "apps.bea.gov", "www.census.gov",
})
_MAX_RESPONSE_BYTES = 2_000_000
# 나우캐스트 파일은 2013년부터의 차트 전체라 실측 약 7.6MB — 일 1회 수집 전용의 별도 상한.
_NOWCAST_MAX_RESPONSE_BYTES = 16_000_000
# BLS ICS 제목 → kind 는 ``macro_release_scope.bls_release_kind`` 한 곳 — **정확 일치만**(BEA·Census 와 같은 규칙).
# 예전 부분문자열 규칙("employment situation" 포함)은 연 1회 10:00 ET 의 "Employment Situation of Veterans" 를
# NFP 로 만들었다(원장 ``US:BLS:NFP:2025-03-20``·``2026-04-28`` — 그 계약 모듈 설명).  원장 판독기가 같은 분류기로
# 다시 판정할 수 있게 일정 행에 원 제목(``source_title``)을 싣는다.
# BLS publishes every release as ``DTSTART;TZID=US-Eastern:<local time>`` (probed 2026-08-23), so the
# TZID parameter is the only timezone carrier in the feed.  Only explicitly known zones are promoted;
# an unknown TZID stays dropped and is counted in the receipt instead of being guessed into UTC.
_TZID_TO_IANA = {
    "US-EASTERN": "America/New_York",
    "US/EASTERN": "America/New_York",
    "AMERICA/NEW_YORK": "America/New_York",
    "EASTERN": "America/New_York",
    "US-CENTRAL": "America/Chicago",
    "US/CENTRAL": "America/Chicago",
    "AMERICA/CHICAGO": "America/Chicago",
    "US-MOUNTAIN": "America/Denver",
    "US/MOUNTAIN": "America/Denver",
    "AMERICA/DENVER": "America/Denver",
    "US-PACIFIC": "America/Los_Angeles",
    "US/PACIFIC": "America/Los_Angeles",
    "AMERICA/LOS_ANGELES": "America/Los_Angeles",
    "UTC": "UTC",
    "GMT": "UTC",
    "ETC/UTC": "UTC",
}
# BEA 지표명 → 우리 kind.  **정확 일치만** 등재한다(부분문자열 금지 — 같은 조각을 품은 다른
# 지표가 이 kind 로 둔갑한다).
# 실측 31 지표 중 우리 kind 어휘(이벤트 창 커널이 아는 GDP·PCE)에 이미 있는 둘만 매핑하고 나머지는 receipt 에
# 개수로 남긴다(새 kind 를 지어내면 소비자·측정 계약이 모르는 이름이 원장에 들어간다).
_BEA_TITLE_KINDS: dict[str, str] = {
    "gross domestic product": "GDP",
    "personal income and outlays": "PCE",
}
# 수집 창(일).  BEA 파일은 2년치를 통째로 주므로 그대로 적재하면 관측 불가한 과거 일정 행이
# 원장을 채운다 — 지난 30일 + 앞으로 1년만 담고 나머지는 개수로 남긴다.
# Census 지표명 → 우리 kind.  **정확 일치만**(BEA 와 같은 규칙).  일정 전용 kind 라 이벤트 창 커널(stock-data
# event_windows 의 EventKind)에는 들어가지 않는다 — 데스크 일정 · 해석에만 쓰인다(거래 동작 변경 없음).  나머지 지표는
# receipt 에 이름으로 남긴다.
_CENSUS_TITLE_KINDS: dict[str, str] = {
    "advance monthly sales for retail and food services": "RETAIL_SALES",
    "advance report on durable goods--manufacturers' shipments, inventories, and orders": "DURABLE_GOODS",
    "new residential construction (building permits, housing starts, and housing completions)": "HOUSING_STARTS",
    "new residential sales": "NEW_HOME_SALES",
    "u.s. international trade in goods and services": "TRADE_BALANCE",
}
_CENSUS_ROW = re.compile(
    r'<tr[^>]*>\s*<td[^>]*>\s*(?:<a[^>]*>)?(?P<name>[^<]+?)(?:</a>)?\s*</td>\s*'
    r'<td[^>]*sorttable_customkey="(?P<key>\d{12})"[^>]*>[^<]*</td>\s*'
    r'<td[^>]*>[^<]*</td>\s*<td[^>]*>(?P<period>[^<]*)</td>',
    re.S,
)
# Census 발표값(실제치) — Economic Briefing Room RSS(무키 공개 · 2026-10-21 실측: 200 · 10.9 KB · 지표 18개, 지표마다
# 최신 발표 1건).  항목 = ``guid``(지표) · ``pubDate``(발표 시각, RFC 2822 + 동부 오프셋 = PIT 의 기준) · 설명 끝의
# ``<월 연도>: ±x.x % Change`` (이번 달) 와 ``<전월> (r): ±x.x % Change`` (수정된 전월) — 별표(*)·도(°)는 통계적 유의성
# 표지라 값에서 뗀다.  Census Data API(api.census.gov)는 2026-10-21 현재 키 없는 요청을 ``missing_key.html`` 로 돌려보내고
# (키 = 새 계정 = owner 승인 사항) 통째 내려받기(econ_getzippedfile)는 400 이라, 키 없이 닿는 공식 발표 원천은 이 피드다.
# 피드는 최신 발표만 실으므로 매일 수집이 그날 발표를 그 일정 행에 붙이고, 원장(MacroReleaseStore)이 붙은 값을 접어 보존한다.
_CENSUS_INDICATOR_FEED_URL = "https://www.census.gov/economic-indicators/indicator.xml"
_CENSUS_ACTUAL_SOURCE = "CENSUS_ECONOMIC_BRIEFING_ROOM"
# 피드 guid → 우리 kind(정확 일치, 요청 범위 셋).  셋 다 Census 가 머리 숫자로 싣는 전월 대비 % 변화다.
_CENSUS_FEED_KINDS: dict[str, str] = {
    "retail_sales": "RETAIL_SALES",
    "durable_goods": "DURABLE_GOODS",
    "housing_starts": "HOUSING_STARTS",
}
_MONTHS = {name: number for number, name in enumerate(
    ("january", "february", "march", "april", "may", "june", "july", "august", "september",
     "october", "november", "december"), start=1)}
_CENSUS_CHANGE = re.compile(
    r"(?P<month>[A-Za-z]+) (?P<year>\d{4})(?: \((?P<mark>[a-z])\))?:\s*"
    r"(?P<value>[+-]?\d+(?:\.\d+)?)\s*[*\u00b0]?\s*% Change"
)
_ET = ZoneInfo("America/New_York")
_BEA_PAST_WINDOW_DAYS = 30
_BEA_FUTURE_WINDOW_DAYS = 365

FetchText = Callable[[str], str]
FetchJson = Callable[[str, Mapping[str, Any]], object]

# Official monthly level series.  CPI/PPI actuals are the one-month percentage change of the
# seasonally adjusted index; NFP is the one-month change in total nonfarm payroll employment
# (thousands).  BLS revises these series, so the resulting value is explicitly labelled as the
# current official series value rather than the first print seen at release time.
_BLS_ACTUAL_SERIES: dict[str, tuple[str, str, str]] = {
    kind: (spec.series_id, spec.calculation, spec.unit)
    for kind, spec in BLS_ACTUAL_DEFINITIONS.items()
}


@dataclass(frozen=True)
class MacroSourceConfig:
    """Collection switches and injectable HTTP boundary.

    BLS schedule is official and enabled by default; BEA schedule and the model nowcast are
    switches.  There is no survey-consensus switch: no such source is collected (module docstring).
    """

    fetch_text: FetchText | None = None
    fetch_json: FetchJson | None = None
    # BEA 공식 발표일정(GDP·PCE 의 **시각**).  기본 OFF: 켜면 원장에 새 OFFICIAL_SCHEDULE 행이
    # 생기고, 그 행을 그대로 먹는 ``us_market_brief.read_us_event_soon`` 이 GDP/PCE 날을 새로
    # 이벤트일로 판정한다(보수 방향이지만 **거래 동작 변경**이라 owner/lead 판정 대상이다).
    include_bea_schedule: bool = False
    # Census 경제지표 발표일정(소매판매·내구재·주택착공·신규주택판매·무역수지의 **시각**).  일정 전용 kind 라 이벤트 창
    # 커널에 들어가지 않는다(거래 동작 변경 없음) — 리드 2026-10-18 승인으로 데스크 조정자가 켠다.
    include_census_schedule: bool = False
    # 모델 나우캐스트(MODEL_NOWCAST)는 설문 컨센서스와 **다른 종류의 숫자**다 — 별도 필드로만
    # 싣고 서프라이즈 계산에 쓰지 않는다(계획 §2: 설문 예상치 명칭 금지).
    include_model_nowcast: bool = False
    timeout_sec: float = 15.0
    max_response_bytes: int = _MAX_RESPONSE_BYTES


def _instant(value: object) -> datetime | None:
    text = str(value or "").strip()
    if not text:
        return None
    try:
        parsed = datetime.fromisoformat(text.replace("Z", "+00:00"))
    except ValueError:
        return None
    if parsed.tzinfo is None:
        parsed = parsed.replace(tzinfo=UTC)
    return parsed.astimezone(UTC)


def _zulu(value: datetime) -> str:
    return value.astimezone(UTC).isoformat(timespec="seconds").replace("+00:00", "Z")


def _unfold_ics(text: str) -> list[str]:
    lines: list[str] = []
    for raw in text.replace("\r\n", "\n").replace("\r", "\n").split("\n"):
        if raw.startswith((" ", "\t")) and lines:
            lines[-1] += raw[1:]
        else:
            lines.append(raw)
    return lines


def _tzid(params: str) -> str | None:
    for part in params.split(";"):
        name, _, value = part.partition("=")
        if name.strip().upper() == "TZID":
            return value.strip().strip('"') or None
    return None


def _ics_zone(tzid: str) -> tzinfo | None:
    key = _TZID_TO_IANA.get(tzid.strip().upper())
    if key is None:
        return None
    try:
        return ZoneInfo(key)
    except (ZoneInfoNotFoundError, ValueError):
        return None


def _parse_ics_datetime(value: str, tzid: str | None) -> tuple[datetime | None, str | None]:
    """Return ``(utc_instant, drop_reason)``; a dropped value never becomes a UTC fact.

    ``DTSTART`` carries the timezone either as a trailing ``Z`` or as a ``TZID`` parameter.  A local
    timestamp with no TZID at all stays dropped, and a TZID outside the known map is dropped too so
    an unmodelled zone cannot silently shift a release by hours.
    """
    raw = value.strip()
    for pattern in ("%Y%m%dT%H%M%SZ", "%Y%m%dT%H%M%S", "%Y%m%d"):
        try:
            parsed = datetime.strptime(raw, pattern)
        except ValueError:
            continue
        if pattern == "%Y%m%dT%H%M%SZ":
            return parsed.replace(tzinfo=UTC), None
        if tzid is None:
            return None, "NAIVE_NO_TZ"
        zone = _ics_zone(tzid)
        if zone is None:
            return None, "UNKNOWN_TZID"
        if pattern == "%Y%m%d":
            # A date-only entry has no release clock; a midnight instant would be fake precision.
            return None, "DATE_ONLY"
        return parsed.replace(tzinfo=zone).astimezone(UTC), None
    return None, "UNPARSED_DATETIME"


def _parse_ics_events(text: str) -> list[dict[str, tuple[str, str]]]:
    """VEVENT blocks as ``NAME -> (params, value)``; parameters are kept for TZID resolution."""
    events: list[dict[str, tuple[str, str]]] = []
    current: dict[str, tuple[str, str]] | None = None
    for line in _unfold_ics(text):
        stripped = line.strip()
        if stripped == "BEGIN:VEVENT":
            current = {}
            continue
        if stripped == "END:VEVENT":
            if current is not None:
                events.append(current)
            current = None
            continue
        if current is None or ":" not in line:
            continue
        key, value = line.split(":", 1)
        name, _, params = key.partition(";")
        current[name.strip().upper()] = (params.strip(), value.strip())
    return events


def parse_bls_calendar_detail(text: str) -> tuple[list[dict[str, Any]], dict[str, Any]]:
    """Parsed rows plus a drop ledger so a total loss cannot be reported as an empty calendar."""
    events = _parse_ics_events(text)
    rows: list[dict[str, Any]] = []
    dropped: dict[str, int] = {}
    unknown_tzids: set[str] = set()
    kind_matched = 0

    def drop(reason: str) -> None:
        dropped[reason] = dropped.get(reason, 0) + 1

    for event in events:
        title = event.get("SUMMARY", ("", ""))[1]
        kind = bls_release_kind(title)
        if kind is None:
            drop("NO_KIND_MATCH")
            continue
        kind_matched += 1
        params, raw_start = event.get("DTSTART", ("", ""))
        if not raw_start:
            drop("MISSING_DTSTART")
            continue
        tzid = _tzid(params)
        scheduled, reason = _parse_ics_datetime(raw_start, tzid)
        if scheduled is None:
            drop(reason or "UNPARSED_DATETIME")
            if reason == "UNKNOWN_TZID" and tzid:
                unknown_tzids.add(tzid)
            continue
        date = scheduled.date().isoformat()
        source_url = event.get("URL", ("", ""))[1]
        if not source_url.startswith("https://www.bls.gov/"):
            source_url = "https://www.bls.gov/schedule/news_release/"
        rows.append({
            "schema": "macro_release.v1",
            "event_id": f"US:BLS:{kind}:{date}",
            "kind": kind,
            "country": "US",
            "scheduled_at_utc": _zulu(scheduled),
            "source_type": "FACT",
            "schedule_source": "BLS",
            "source_url": source_url,
            "source_title": title,
            "quality": "OFFICIAL_SCHEDULE",
        })
    rows.sort(key=lambda row: (row["scheduled_at_utc"], row["event_id"]))
    kind_counts: dict[str, int] = {}
    for row in rows:
        kind_counts[row["kind"]] = kind_counts.get(row["kind"], 0) + 1
    stats = {
        "vevent_count": len(events),
        "kind_matched_count": kind_matched,
        # 추적 kind 별 행 수 — 한 kind 만 통째로 사라져도(제목 형식 변경 등) receipt 에서 보인다.
        "kind_counts": dict(sorted(kind_counts.items())),
        "row_count": len(rows),
        "dropped_counts": dropped,
        "unknown_tzids": sorted(unknown_tzids),
    }
    return rows, stats


def parse_bls_calendar(text: str, *, now: datetime | None = None) -> list[dict[str, Any]]:
    del now  # parser output is content-derived; caller controls windowing after parsing
    rows, _stats = parse_bls_calendar_detail(text)
    return rows


def _parsed_none_reason(stats: Mapping[str, Any]) -> str:
    if not stats.get("vevent_count"):
        return "NO_VEVENTS"
    if not stats.get("kind_matched_count"):
        return "NO_TRACKED_RELEASE_IN_CALENDAR"
    dropped = stats.get("dropped_counts") or {}
    ranked = sorted(
        ((reason, count) for reason, count in dropped.items() if reason != "NO_KIND_MATCH"),
        key=lambda item: (-item[1], item[0]),
    )
    return f"ALL_ROWS_DROPPED:{ranked[0][0]}" if ranked else "ALL_ROWS_DROPPED"


def parse_bea_release_dates(payload: object) -> tuple[list[dict[str, Any]], dict[str, Any]]:
    """BEA ``release_dates.json`` → (일정 행, 파싱 통계).  네트워크 0 · 순수.

    형식(2026-09-05 실측) = ``{"<지표명>": {"release_dates": ["2026-09-30T12:30:00+00:00", …]},
    …, "file_last_updated": "2026-07-13T08:00:42.402013"}``.  시각은 **UTC 오프셋 포함**이라
    타임존을 추측할 필요가 없다(BLS ICS 의 TZID 문제와 다르다).  같은 날짜가 두 번 실린 지표가
    있어(실측: 무역수지 2026-06-09 중복) event_id 단위로 접는다.

    창(window) 적용은 하지 않는다 — BLS 파서와 같은 계약으로 **호출자가** 자른다.
    """
    if not isinstance(payload, Mapping):
        raise ValueError("BEA release_dates payload must be an object")
    rows: dict[str, dict[str, Any]] = {}
    untracked: list[str] = []
    malformed = 0
    for name, block in payload.items():
        if name == "file_last_updated":
            continue
        kind = _BEA_TITLE_KINDS.get(re.sub(r"\s+", " ", str(name).strip().lower()))
        if kind is None:
            untracked.append(str(name))
            continue
        dates = block.get("release_dates") if isinstance(block, Mapping) else None
        for raw in dates if isinstance(dates, list) else []:
            scheduled = _instant(raw)
            if scheduled is None:
                malformed += 1
                continue
            date = scheduled.date().isoformat()
            event_id = f"US:BEA:{kind}:{date}"
            rows[event_id] = {
                "schema": "macro_release.v1",
                "event_id": event_id,
                "kind": kind,
                "country": "US",
                "scheduled_at_utc": _zulu(scheduled),
                "source_type": "FACT",
                "schedule_source": "BEA",
                "source_url": "https://www.bea.gov/news/schedule",
                "quality": "OFFICIAL_SCHEDULE",
            }
    ordered = sorted(rows.values(), key=lambda row: (row["scheduled_at_utc"], row["event_id"]))
    stats = {
        "indicator_count": sum(1 for key in payload if key != "file_last_updated"),
        "tracked_indicator_count": len(_BEA_TITLE_KINDS),
        "row_count": len(ordered),
        "untracked_indicators": sorted(untracked),
        "malformed_date_count": malformed,
        "file_last_updated": str(payload.get("file_last_updated") or "") or None,
    }
    return ordered, stats



def _census_period(text: str) -> str | None:
    """Census 목록의 대상 기간 — ``<월> <연도>`` 는 원장의 ``YYYY-MM``(BLS·발표값 묶음과 같은 꼴: 같은 발표를 일정만 다시
    수집해도 접힌 실제치의 기간을 바꾸지 않는다), 그 밖의 꼴은 공백만 정리해 그대로."""
    cleaned = re.sub(r"\s+", " ", text).strip()
    parts = cleaned.split(" ")
    month = _census_month(*parts) if len(parts) == 2 else None
    return month or cleaned or None


def parse_census_calendar(text: str) -> tuple[list[dict[str, Any]], dict[str, Any]]:
    """Census 경제지표 발표일정 HTML 목록 → (일정 행, 파싱 통계).  네트워크 0 · 순수.

    행 = 지표명 · ``sorttable_customkey``(``YYYYMMDDHHMM`` 미 동부 현지 일시) · 대상 기간.  현지 일시는
    ``America/New_York`` 으로 UTC 로 바꾼다(서머타임 포함 — 추측 없음).  추적 지표(:data:`_CENSUS_TITLE_KINDS`)만
    행이 되고 나머지는 이름으로 센다.  창은 BLS·BEA 와 같은 계약으로 **호출자가** 자른다.
    """
    rows: dict[str, dict[str, Any]] = {}
    untracked: set[str] = set()
    matched = 0
    malformed = 0
    for m in _CENSUS_ROW.finditer(text):
        matched += 1
        name = re.sub(r"\s+", " ", html_unescape(m.group("name")).strip())
        kind = _CENSUS_TITLE_KINDS.get(name.lower())
        if kind is None:
            untracked.add(name)
            continue
        try:
            local = datetime.strptime(m.group("key"), "%Y%m%d%H%M").replace(tzinfo=_ET)
        except ValueError:
            malformed += 1
            continue
        event_id = f"US:CENSUS:{kind}:{local.date().isoformat()}"
        rows[event_id] = {
            "schema": "macro_release.v1",
            "event_id": event_id,
            "kind": kind,
            "country": "US",
            "scheduled_at_utc": _zulu(local.astimezone(UTC)),
            "data_period": _census_period(html_unescape(m.group("period"))),
            "source_type": "FACT",
            "schedule_source": "CENSUS",
            "source_url": _CENSUS_SOURCE_URL,
            "quality": "OFFICIAL_SCHEDULE",
        }
    ordered = sorted(rows.values(), key=lambda row: (row["scheduled_at_utc"], row["event_id"]))
    stats = {
        "table_row_count": matched,
        "tracked_indicator_count": len(_CENSUS_TITLE_KINDS),
        "row_count": len(ordered),
        "untracked_indicators": sorted(untracked),
        "malformed_date_count": malformed,
    }
    return ordered, stats


def _census_month(month: str, year: str) -> str | None:
    number = _MONTHS.get(month.strip().lower())
    return f"{int(year):04d}-{number:02d}" if number and year.isdigit() else None


def parse_census_indicator_feed(text: str) -> tuple[dict[str, dict[str, Any]], dict[str, Any]]:
    """Census Economic Briefing Room RSS → (kind → 최신 발표값, 파싱 통계).  네트워크 0 · 순수.

    추적 지표(:data:`_CENSUS_FEED_KINDS`)마다 발표 시각(``pubDate``, UTC 로) · 대상 월 · 전월 대비 % 변화 · 수정된 전월과
    그 값.  발표 시각이나 이번 달 변화가 읽히지 않는 항목은 값을 짓지 않고 ``unreadable`` 로 센다.
    """
    root = ElementTree.fromstring(text)
    out: dict[str, dict[str, Any]] = {}
    unreadable: list[str] = []
    items = root.findall("./channel/item")
    for item in items:
        guid = (item.findtext("guid") or "").strip()
        kind = _CENSUS_FEED_KINDS.get(guid)
        if kind is None:
            continue
        try:
            published = parsedate_to_datetime((item.findtext("pubDate") or "").strip())
        except (TypeError, ValueError):
            published = None
        changes = list(_CENSUS_CHANGE.finditer(item.findtext("description") or ""))
        current = changes[0] if changes else None
        period = _census_month(current.group("month"), current.group("year")) if current else None
        if published is None or published.tzinfo is None or current is None or period is None:
            unreadable.append(guid)
            continue
        previous = changes[1] if len(changes) > 1 else None
        previous_period = _census_month(previous.group("month"), previous.group("year")) if previous else None
        out[kind] = {
            "guid": guid,
            "released_at_utc": _zulu(published),
            "data_period": period,
            "actual": float(current.group("value")) + 0.0,  # "-0.0" → 0.0
            "previous_period": previous_period,
            "previous": float(previous.group("value")) if previous and previous_period else None,
        }
    stats = {
        "item_count": len(items),
        "tracked_indicator_count": len(_CENSUS_FEED_KINDS),
        "read": sorted(out),
        "unreadable": sorted(unreadable),
    }
    return out, stats


# Cleveland Fed 월간 차트의 시리즈명 → 우리 kind.  PCE 계열은 BEA 축이라 actual 시계열이 아직
# 없지만 나우캐스트 자체는 유효한 관측이므로 함께 파싱해 두되, 부착은 일정 행이 있는 kind 에만
# 일어난다(없는 이벤트를 만들지 않는다).
_NOWCAST_SERIES_KINDS: dict[str, str] = {
    "cpi inflation": "CPI",
    "core cpi inflation": "CORE_CPI",
    "pce inflation": "PCE",
    "core pce inflation": "CORE_PCE",
}


def parse_cleveland_nowcast_month(payload: object) -> dict[tuple[str, str], dict[str, Any]]:
    """``(kind, data_period YYYY-MM) -> {value, model_as_of}`` — 각 데이터월 차트의 최신 나우캐스트.

    파일은 차트 목록(월별)이고 각 차트의 ``dataset`` 시리즈가 as-of 날짜 축을 따라 값이 갱신된다.
    마지막 유한값이 그 달의 현재 나우캐스트다.  ``Actual *`` 시리즈(발표 후 채워짐)는 모델
    전망이 아니므로 무시한다.  형식이 어긋난 차트는 조용히 건너뛰지 않고 개수로 남긴다.
    """
    if not isinstance(payload, list):
        raise ValueError("cleveland nowcast payload must be a list of charts")
    out: dict[tuple[str, str], dict[str, Any]] = {}
    for chart_obj in payload:
        if not isinstance(chart_obj, Mapping):
            continue
        chart = chart_obj.get("chart")
        subcaption = str(chart.get("subcaption") or "") if isinstance(chart, Mapping) else ""
        match = re.fullmatch(r"(\d{4})-(\d{1,2})", subcaption.strip())
        if match is None:
            continue
        period = f"{int(match.group(1)):04d}-{int(match.group(2)):02d}"
        model_as_of = str(chart.get("_comment") or "").strip() or None
        datasets = chart_obj.get("dataset")
        if not isinstance(datasets, list):
            continue
        for series in datasets:
            if not isinstance(series, Mapping):
                continue
            name = re.sub(r"\s+", " ", str(series.get("seriesname") or "").strip().lower())
            kind = _NOWCAST_SERIES_KINDS.get(name)
            if kind is None:
                continue
            latest: float | None = None
            for point in series.get("data") if isinstance(series.get("data"), list) else []:
                if not isinstance(point, Mapping):
                    continue
                try:
                    value = float(str(point.get("value")))
                except (TypeError, ValueError):
                    continue
                if value == value and value not in (float("inf"), float("-inf")):
                    latest = value
            if latest is not None:
                out[(kind, period)] = {"value": round(latest, 4), "model_as_of": model_as_of}
    return out


def attach_model_nowcasts(
    rows: Iterable[Mapping[str, Any]],
    nowcasts: Mapping[tuple[str, str], Mapping[str, Any]],
    *, captured_at_utc: str | None = None, raw_sha256: str | None = None,
) -> list[dict[str, Any]]:
    """일정 행의 (kind, 보고 대상월)에 맞는 모델 나우캐스트를 별도 필드로 부착한다.

    ``survey_consensus`` 와 절대 합치지 않는다 — 설문과 모델은 다른 종류의 숫자다.
    """
    out: list[dict[str, Any]] = []
    for source in rows:
        row = dict(source)
        scheduled = _instant(row.get("scheduled_at_utc"))
        kind = str(row.get("kind") or "").upper()
        if scheduled is not None:
            hit = nowcasts.get((kind, _reported_period(scheduled)))
            if hit is not None:
                row["model_nowcast"] = hit.get("value")
                row["model_nowcast_as_of"] = hit.get("model_as_of")
                row["model_nowcast_source"] = "CLEVELAND_FED_NOWCAST"
                row["model_nowcast_captured_at_utc"] = captured_at_utc
                row["model_nowcast_raw_sha256"] = raw_sha256
        out.append(row)
    return out


def _response_cap(config: MacroSourceConfig, url: str) -> int:
    # 나우캐스트 차트 파일은 역사 전체를 담아 기본 상한(2MB)보다 크다 — 그 URL 에만 전용 상한.
    return _NOWCAST_MAX_RESPONSE_BYTES if "inflationnowcasting" in url else config.max_response_bytes


def _default_fetch_text(config: MacroSourceConfig, url: str) -> str:
    parsed = urlparse(url)
    if parsed.scheme != "https" or parsed.hostname not in _HOST_ALLOWLIST:
        raise ValueError("macro source URL is not allowlisted")
    with httpx.Client(timeout=config.timeout_sec, follow_redirects=False) as client:
        response = client.get(url, headers={"User-Agent": "stockbot-v3 desk research"})
        response.raise_for_status()
        body = response.content
    if len(body) > _response_cap(config, url):
        raise ValueError("macro source response exceeds size cap")
    return body.decode("utf-8", errors="replace")


def _default_fetch_json(
    config: MacroSourceConfig, url: str, payload: Mapping[str, Any]
) -> object:
    parsed = urlparse(url)
    if parsed.scheme != "https" or parsed.hostname not in _HOST_ALLOWLIST:
        raise ValueError("macro source URL is not allowlisted")
    with httpx.Client(timeout=config.timeout_sec, follow_redirects=False) as client:
        response = client.post(
            url,
            json=dict(payload),
            headers={"User-Agent": "stockbot-v3 desk research"},
        )
        response.raise_for_status()
        body = response.content
    if len(body) > config.max_response_bytes:
        raise ValueError("macro source response exceeds size cap")
    return json.loads(body)


def parse_bls_series(payload: object) -> dict[str, dict[str, float]]:
    """Pure BLS Public Data API parser: ``series id -> YYYY-MM -> level``.

    Annual rows and malformed/non-finite values are excluded.  A response-level failure is loud so
    the source receipt cannot say OK while silently publishing no measurements.
    """
    if not isinstance(payload, Mapping) or payload.get("status") != "REQUEST_SUCCEEDED":
        raise ValueError("BLS public data API request did not succeed")
    results = payload.get("Results")
    series_rows = results.get("series") if isinstance(results, Mapping) else None
    if not isinstance(series_rows, list):
        raise ValueError("BLS public data API series payload missing")
    parsed: dict[str, dict[str, float]] = {}
    for series in series_rows:
        if not isinstance(series, Mapping):
            continue
        series_id = str(series.get("seriesID") or "").strip().upper()
        if not series_id:
            continue
        observations: dict[str, float] = {}
        for item in series.get("data") if isinstance(series.get("data"), list) else []:
            if not isinstance(item, Mapping):
                continue
            year = str(item.get("year") or "")
            period = str(item.get("period") or "")
            if not (len(year) == 4 and year.isdigit() and re.fullmatch(r"M(?:0[1-9]|1[0-2])", period)):
                continue
            try:
                value = float(item.get("value"))
            except (TypeError, ValueError):
                continue
            if value != value or value in (float("inf"), float("-inf")):
                continue
            observations[f"{year}-{period[1:]}"] = value
        parsed[series_id] = observations
    return parsed


def _previous_month(period: str) -> str:
    year, month = (int(part) for part in period.split("-", 1))
    return f"{year - 1:04d}-12" if month == 1 else f"{year:04d}-{month - 1:02d}"


def _reported_period(scheduled: datetime) -> str:
    return _previous_month(f"{scheduled.year:04d}-{scheduled.month:02d}")


def _derived_actual(
    kind: str, period: str, series: Mapping[str, Mapping[str, float]]
) -> float | None:
    spec = _BLS_ACTUAL_SERIES.get(kind)
    if spec is None:
        return None
    series_id, calculation, _unit = spec
    values = series.get(series_id) or {}
    current = values.get(period)
    previous = values.get(_previous_month(period))
    if current is None or previous is None:
        return None
    if calculation == "MOM_PERCENT":
        return round((current / previous - 1.0) * 100.0, 1) if previous else None
    return round(current - previous, 0)


def attach_bls_actuals(
    rows: Iterable[Mapping[str, Any]],
    series: Mapping[str, Mapping[str, float]],
    *,
    now: datetime,
) -> list[dict[str, Any]]:
    """Attach released official current-series values without inventing future observations."""
    out: list[dict[str, Any]] = []
    cutoff = now.astimezone(UTC) if now.tzinfo is not None else now.replace(tzinfo=UTC)
    for source in rows:
        row = dict(source)
        scheduled = _instant(row.get("scheduled_at_utc"))
        kind = str(row.get("kind") or "").upper()
        spec = _BLS_ACTUAL_SERIES.get(kind)
        if scheduled is None or scheduled > cutoff or spec is None:
            out.append(row)
            continue
        period = _reported_period(scheduled)
        actual = _derived_actual(kind, period, series)
        if actual is not None:
            series_id, calculation, unit = spec
            row.update({
                "actual": actual,
                "unit": unit,
                "data_period": period,
                "released_at_utc": row.get("scheduled_at_utc"),
                "actual_source": "BLS_PUBLIC_DATA_API",
                "actual_series_id": series_id,
                "actual_calculation": calculation,
                "actual_basis": "CURRENT_OFFICIAL_SERIES",
                "actual_previous_current_series": _derived_actual(kind, _previous_month(period), series),
                "actual_previous_period": _previous_month(period),
                # 원장에서 읽은 행엔 과거 컨센서스가 있을 수 있으므로(감사 A8) 표식을 지우지 않고
                # 결합한다.
                "quality": (
                    "OFFICIAL_CURRENT_SERIES_SUPPLEMENTAL_CONSENSUS"
                    if row.get("survey_consensus") is not None
                    else "OFFICIAL_CURRENT_SERIES"
                ),
            })
            if kind == "NFP":
                row["actual_labor_components"] = {
                    "schema": "macro_labor_inputs.v1", "data_period": period,
                    "source": "BLS_PUBLIC_DATA_API", "basis": "CURRENT_OFFICIAL_SERIES",
                    "seasonal_adjustment": "SA",
                    "components": [{
                        "metric": metric, "series_id": definition.series_id,
                        "unit": definition.unit, "survey": definition.survey,
                        "current": {"period": period, "value": series.get(definition.series_id, {}).get(period)},
                        "previous": {"period": _previous_month(period),
                                     "value": series.get(definition.series_id, {}).get(_previous_month(period))},
                    } for metric, definition in BLS_LABOR_DEFINITIONS.items()],
                }
        out.append(row)
    return out


def attach_census_actuals(
    rows: Iterable[Mapping[str, Any]],
    feed: Mapping[str, Mapping[str, Any]],
    *,
    now: datetime,
) -> list[dict[str, Any]]:
    """Census 일정 행에 그 발표의 값을 붙인다 — 같은 kind 이고 발표 시각(``pubDate``)의 동부 날짜가 일정 날짜와 같으며
    발표 시각이 ``now`` 이전인 행에만.  일정 행의 대상 기간이 피드의 달과 다르면 붙이지 않는다(다른 발표의 값을 짓지 않는다).
    """
    out: list[dict[str, Any]] = []
    cutoff = now.astimezone(UTC) if now.tzinfo is not None else now.replace(tzinfo=UTC)
    for source in rows:
        row = dict(source)
        release = feed.get(str(row.get("kind") or "")) if row.get("schedule_source") == "CENSUS" else None
        scheduled = _instant(row.get("scheduled_at_utc"))
        released = _instant(release.get("released_at_utc")) if release else None
        if (
            release is None or scheduled is None or released is None or released > cutoff
            or released.astimezone(_ET).date() != scheduled.astimezone(_ET).date()
        ):
            out.append(row)
            continue
        stated = row.get("data_period")
        if stated and stated != release["data_period"]:
            out.append(row)
            continue
        row.update({
            "actual": release["actual"],
            "unit": "%",
            "data_period": release["data_period"],
            "released_at_utc": release["released_at_utc"],
            "actual_source": _CENSUS_ACTUAL_SOURCE,
            "actual_series_id": release["guid"],
            "actual_calculation": "MOM_PERCENT",
            # 발표 시점의 머리 숫자(속보치) — BLS 의 현재 공식 시계열 값과 다른 기준이라 이름을 나눈다.
            "actual_basis": "RELEASE_HEADLINE",
            "actual_previous_current_series": release["previous"],
            "actual_previous_period": release["previous_period"],
            "quality": "OFFICIAL_RELEASE_HEADLINE",
        })
        out.append(row)
    return out


def _bounded_text(value: object, config: MacroSourceConfig) -> str:
    if not isinstance(value, str):
        raise ValueError("macro source response must be text")
    if len(value.encode()) > config.max_response_bytes:
        raise ValueError("macro source response exceeds size cap")
    return value


def collect_macro_releases(
    now: datetime,
    config: MacroSourceConfig,
) -> tuple[list[dict[str, Any]], list[dict[str, Any]]]:
    fetch = config.fetch_text or (lambda url: _default_fetch_text(config, url))
    captured_at = _zulu(now)
    raw_receipts: list[dict[str, Any]] = []
    official: list[dict[str, Any]] = []
    raw_hash: str | None = None
    # Per-source status drives both the receipt and the per-row ``source_status`` below, so a
    # failed or fully dropped source can never be published as a live-OK row.
    source_status: dict[str, str] = {}
    try:
        ics_text = _bounded_text(fetch(_BLS_ICS_URL), config)
        if "BEGIN:VCALENDAR" not in ics_text or "END:VCALENDAR" not in ics_text:
            raise ValueError("malformed BLS calendar")
        official, parse_stats = parse_bls_calendar_detail(ics_text)
        raw_hash = hashlib.sha256(ics_text.encode()).hexdigest()
        source_status["BLS"] = "OK" if official else "PARSED_NONE"
        receipt = {
            "source": "BLS",
            "captured_at_utc": captured_at,
            "status": source_status["BLS"],
            "row_count": len(official),
            "raw_sha256": raw_hash,
            "parse_stats": parse_stats,
        }
        if not official:
            receipt["reason"] = _parsed_none_reason(parse_stats)
        raw_receipts.append(receipt)
    except Exception as exc:
        source_status["BLS"] = "ERROR"
        raw_receipts.append({
            "source": "BLS",
            "captured_at_utc": captured_at,
            "status": "ERROR",
            "error_code": "SOURCE_FETCH_OR_PARSE_ERROR",
            "error_type": type(exc).__name__,
            "row_count": 0,
        })
    bea_hash: str | None = None
    if config.include_bea_schedule:
        try:
            bea_raw = _bounded_text(fetch(_BEA_RELEASE_DATES_URL), config)
            bea_hash = hashlib.sha256(bea_raw.encode()).hexdigest()
            bea_rows, bea_stats = parse_bea_release_dates(json.loads(bea_raw))
            window_start = now - timedelta(days=_BEA_PAST_WINDOW_DAYS)
            window_end = now + timedelta(days=_BEA_FUTURE_WINDOW_DAYS)
            in_window = [
                row for row in bea_rows
                if (moment := _instant(row["scheduled_at_utc"])) is not None
                and window_start <= moment <= window_end
            ]
            bea_stats["outside_window_count"] = len(bea_rows) - len(in_window)
            bea_stats["window_days"] = [-_BEA_PAST_WINDOW_DAYS, _BEA_FUTURE_WINDOW_DAYS]
            official.extend(in_window)
            source_status["BEA"] = "OK" if in_window else "PARSED_NONE"
            receipt = {
                "source": "BEA",
                "captured_at_utc": captured_at,
                "status": source_status["BEA"],
                "row_count": len(in_window),
                "raw_sha256": bea_hash,
                "parse_stats": bea_stats,
            }
            if not in_window:
                receipt["reason"] = (
                    "NO_TRACKED_BEA_INDICATOR" if not bea_rows else "ALL_ROWS_OUTSIDE_WINDOW"
                )
            raw_receipts.append(receipt)
        except Exception as exc:
            source_status["BEA"] = "ERROR"
            raw_receipts.append({
                "source": "BEA",
                "captured_at_utc": captured_at,
                "status": "ERROR",
                "error_code": "SOURCE_FETCH_OR_PARSE_ERROR",
                "error_type": type(exc).__name__,
                "row_count": 0,
            })
    actual_hash: str | None = None
    parsed_actuals: dict[str, dict[str, float]] | None = None
    # An injected text fetcher denotes a hermetic test/source boundary.  Do not unexpectedly escape
    # it through the default JSON client; callers can inject ``fetch_json`` when testing actuals.
    fetch_json = config.fetch_json or (
        (lambda url, payload: _default_fetch_json(config, url, payload))
        if config.fetch_text is None else None
    )
    if official and fetch_json is not None:
        try:
            payload = {
                "seriesid": sorted({spec[0] for spec in _BLS_ACTUAL_SERIES.values()}
                                   | {spec.series_id for spec in BLS_LABOR_DEFINITIONS.values()}),
                "startyear": str(now.year - 2),
                "endyear": str(now.year),
            }
            raw_actuals = fetch_json(_BLS_API_URL, payload)
            encoded = json.dumps(
                raw_actuals, ensure_ascii=False, sort_keys=True, separators=(",", ":")
            ).encode()
            if len(encoded) > config.max_response_bytes:
                raise ValueError("macro source response exceeds size cap")
            actual_hash = hashlib.sha256(encoded).hexdigest()
            parsed_actuals = parse_bls_series(raw_actuals)
        except Exception as exc:
            raw_receipts.append({
                "source": "BLS_PUBLIC_DATA_API",
                "captured_at_utc": captured_at,
                "status": "ERROR",
                "error_code": "SOURCE_FETCH_OR_PARSE_ERROR",
                "error_type": type(exc).__name__,
                "row_count": 0,
            })
    census_hash: str | None = None
    census_feed: dict[str, dict[str, Any]] | None = None
    census_feed_hash: str | None = None
    census_feed_stats: dict[str, Any] = {}
    if config.include_census_schedule:
        try:
            pages = [_CENSUS_CALENDAR_URL, _CENSUS_CALENDAR_YEAR_URL.format(year=now.astimezone(_ET).year)]
            texts = [_bounded_text(fetch(url), config) for url in pages]
            census_hash = hashlib.sha256("\n".join(texts).encode()).hexdigest()
            by_id: dict[str, dict[str, Any]] = {}
            census_stats: dict[str, Any] = {"pages": []}
            for url, text in zip(pages, texts, strict=True):
                page_rows, page_stats = parse_census_calendar(text)
                census_stats["pages"].append({"url": url, **page_stats})
                for row in page_rows:
                    by_id.setdefault(row["event_id"], row)
            window_start = now - timedelta(days=_BEA_PAST_WINDOW_DAYS)
            window_end = now + timedelta(days=_BEA_FUTURE_WINDOW_DAYS)
            in_window = [
                row for row in sorted(by_id.values(), key=lambda r: (r["scheduled_at_utc"], r["event_id"]))
                if (moment := _instant(row["scheduled_at_utc"])) is not None
                and window_start <= moment <= window_end
            ]
            census_stats["outside_window_count"] = len(by_id) - len(in_window)
            official.extend(in_window)
            if in_window:
                try:
                    feed_text = _bounded_text(fetch(_CENSUS_INDICATOR_FEED_URL), config)
                    census_feed_hash = hashlib.sha256(feed_text.encode()).hexdigest()
                    census_feed, census_feed_stats = parse_census_indicator_feed(feed_text)
                except Exception as exc:
                    raw_receipts.append({
                        "source": _CENSUS_ACTUAL_SOURCE,
                        "captured_at_utc": captured_at,
                        "status": "ERROR",
                        "error_code": "SOURCE_FETCH_OR_PARSE_ERROR",
                        "error_type": type(exc).__name__,
                        "row_count": 0,
                    })
            source_status["CENSUS"] = "OK" if in_window else "PARSED_NONE"
            receipt = {
                "source": "CENSUS",
                "captured_at_utc": captured_at,
                "status": source_status["CENSUS"],
                "row_count": len(in_window),
                "raw_sha256": census_hash,
                "parse_stats": census_stats,
            }
            if not in_window:
                receipt["reason"] = "NO_TRACKED_CENSUS_INDICATOR" if not by_id else "ALL_ROWS_OUTSIDE_WINDOW"
            raw_receipts.append(receipt)
        except Exception as exc:
            source_status["CENSUS"] = "ERROR"
            raw_receipts.append({
                "source": "CENSUS",
                "captured_at_utc": captured_at,
                "status": "ERROR",
                "error_code": "SOURCE_FETCH_OR_PARSE_ERROR",
                "error_type": type(exc).__name__,
                "row_count": 0,
            })
    nowcasts: dict[tuple[str, str], dict[str, Any]] = {}
    nowcast_hash: str | None = None
    if config.include_model_nowcast:
        try:
            raw_nowcast = fetch(_CLEVELAND_NOWCAST_URL)
            if not isinstance(raw_nowcast, str):
                raise ValueError("macro source response must be text")
            if len(raw_nowcast.encode()) > _NOWCAST_MAX_RESPONSE_BYTES:
                raise ValueError("macro source response exceeds size cap")
            nowcast_hash = hashlib.sha256(raw_nowcast.encode()).hexdigest()
            nowcasts = parse_cleveland_nowcast_month(json.loads(raw_nowcast))
            raw_receipts.append({
                "source": "CLEVELAND_FED_NOWCAST",
                "captured_at_utc": captured_at,
                "status": "OK" if nowcasts else "PARSED_NONE",
                "row_count": len(nowcasts),
                "raw_sha256": nowcast_hash,
                **({"reason": "NO_TRACKED_NOWCAST_SERIES"} if not nowcasts else {}),
            })
        except Exception as exc:
            raw_receipts.append({
                "source": "CLEVELAND_FED_NOWCAST",
                "captured_at_utc": captured_at,
                "status": "ERROR",
                "error_code": "SOURCE_FETCH_OR_PARSE_ERROR",
                "error_type": type(exc).__name__,
                "row_count": 0,
            })
    # 공식 일정 행만 남는다(설문 원천 없음).  같은 event_id 는 나중 행이 이기고(구 merge 와 같다),
    # BEA 행이 BLS 뒤에 붙으므로 시각순으로 다시 세운다.  quality 는 컨센서스 없는 공식 행의 값 —
    # 파서가 이미 OFFICIAL_SCHEDULE 을 주고, 실제치가 붙으면 아래 attach_bls_actuals 가
    # OFFICIAL_CURRENT_SERIES 로 바꾼다.
    by_id: dict[str, dict[str, Any]] = {}
    for source in official:
        row = dict(source)
        row.setdefault(
            "quality", "OFFICIAL_ONLY" if row.get("actual") is not None else "OFFICIAL_SCHEDULE"
        )
        by_id[str(row["event_id"])] = row
    rows = sorted(
        by_id.values(), key=lambda row: (str(row.get("scheduled_at_utc") or ""), row["event_id"])
    )
    if parsed_actuals is not None:
        # actual 부착은 정렬된 전체 일정 행에 건다.  부착 조건(발표 시각 경과·시계열 존재)은
        # attach_bls_actuals 가 그대로 강제한다.
        rows = attach_bls_actuals(rows, parsed_actuals, now=now)
        actual_count = sum(row.get("actual") is not None for row in rows)
        raw_receipts.append({
            "source": "BLS_PUBLIC_DATA_API",
            "captured_at_utc": captured_at,
            "status": "OK" if actual_count else "PARSED_NONE",
            "row_count": actual_count,
            "raw_sha256": actual_hash,
            **({"reason": "NO_RELEASED_TRACKED_ACTUALS"} if not actual_count else {}),
        })
    if census_feed is not None:
        rows = attach_census_actuals(rows, census_feed, now=now)
        census_actuals = sum(row.get("actual_source") == _CENSUS_ACTUAL_SOURCE for row in rows)
        raw_receipts.append({
            "source": _CENSUS_ACTUAL_SOURCE,
            "captured_at_utc": captured_at,
            "status": "OK" if census_actuals else "PARSED_NONE",
            "row_count": census_actuals,
            "raw_sha256": census_feed_hash,
            "parse_stats": census_feed_stats,
            **({"reason": "NO_RELEASED_TRACKED_ACTUALS"} if not census_actuals else {}),
        })
    if nowcasts:
        rows = attach_model_nowcasts(rows, nowcasts, captured_at_utc=captured_at, raw_sha256=nowcast_hash)
    for row in rows:
        row.setdefault("received_at_utc", captured_at)
        schedule_source = str(row.get("schedule_source") or "")
        status = source_status.get(schedule_source)
        row["source_status"] = (
            "LIVE_OK" if status == "OK"
            else f"SOURCE_{status}" if status
            else "SOURCE_UNKNOWN"
        )
        # 활성 추가 원천도 행의 증빙에 포함한다.  가운데 빈 칸 = 2026-10-18 에 멈춘 설문 캘린더의
        # 자리다 — 비워 둔 채 두어야 그 스위치를 끈 회차와 같은 해시가 나온다(원장 무회귀).
        evidence_hash = hashlib.sha256(
            (
                f"{raw_hash or ''}::{actual_hash or ''}"
                + (f":{bea_hash}" if bea_hash else "")
                + (f":census:{census_hash}" if census_hash else "")
                + (f":census_actual:{census_feed_hash}" if census_feed_hash else "")
                + (f":model:{nowcast_hash}" if nowcast_hash else "")
            ).encode()
        ).hexdigest()
        raw_receipts.append({
            "event_id": row["event_id"],
            "captured_at_utc": captured_at,
            "source_type": "FACT" if schedule_source == "BLS" else "SURVEY_CONSENSUS",
            "raw_sha256": evidence_hash,
        })
    return rows, raw_receipts


__all__ = [
    "SOURCE_TYPES",
    "MacroSourceConfig",
    "attach_bls_actuals",
    "attach_census_actuals",
    "attach_model_nowcasts",
    "collect_macro_releases",
    "parse_bea_release_dates",
    "parse_bls_calendar",
    "parse_bls_calendar_detail",
    "parse_bls_series",
    "parse_census_calendar",
    "parse_census_indicator_feed",
    "parse_cleveland_nowcast_month",
]
