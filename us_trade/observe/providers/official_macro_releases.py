"""Official-first macro schedules and point-in-time forecast merging.

The parser boundary is intentionally pure.  Network collection is bounded, host-allowlisted and
injectable so tests and read-only probes never need credentials or persistent production paths.
"""

from __future__ import annotations

import hashlib
import json
import re
from collections.abc import Callable, Iterable, Mapping
from dataclasses import dataclass
from datetime import UTC, datetime, tzinfo
from typing import Any
from urllib.parse import urlparse
from zoneinfo import ZoneInfo, ZoneInfoNotFoundError

import httpx

SOURCE_TYPES = frozenset({
    "FACT", "SURVEY_CONSENSUS", "MODEL_NOWCAST", "PREDICTION_MARKET", "DERIVED",
    "INTERPRETATION",
})

_BLS_ICS_URL = "https://www.bls.gov/schedule/news_release/bls.ics"
_BLS_API_URL = "https://api.bls.gov/publicAPI/v1/timeseries/data/"
_FAIRECONOMY_URL = "https://nfs.faireconomy.media/ff_calendar_thisweek.json"
# Cleveland Fed 인플레이션 나우캐스트(무키 공개 — 2026-08-26 실측: 페이지 차트가 이 JSON 을 직접
# 읽는다).  월간(MoM) 차트 파일 하나가 데이터월별 차트 목록이고 마지막 원소가 진행 중인 달이다.
_CLEVELAND_NOWCAST_URL = (
    "https://www.clevelandfed.org/-/media/files/webcharts/inflationnowcasting/"
    "nowcast_month.json?sc_lang=en"
)
_HOST_ALLOWLIST = frozenset({
    "www.bls.gov", "api.bls.gov", "nfs.faireconomy.media", "www.clevelandfed.org",
})
_MAX_RESPONSE_BYTES = 2_000_000
# 나우캐스트 파일은 2013년부터의 차트 전체라 실측 약 7.6MB — 일 1회 수집 전용의 별도 상한.
_NOWCAST_MAX_RESPONSE_BYTES = 16_000_000
_TITLE_KINDS: tuple[tuple[str, str], ...] = (
    ("core consumer price", "CORE_CPI"),
    ("consumer price", "CPI"),
    ("employment situation", "NFP"),
    ("producer price", "PPI"),
    ("personal income", "PCE"),
    ("gross domestic product", "GDP"),
    ("fomc", "FOMC"),
)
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
_SUPPLEMENTAL_SOURCE = "FAIRECONOMY_WEEKLY_EXPORT"
# 보조 캘린더 제목 → kind.  실측(2026-08-26, 원문 probe): 이 export 의 제목 어휘는 BLS 보도자료
# 제목("Consumer Price Index")이 아니라 "CPI m/m"·"Non-Farm Employment Change" 축약형이라
# ``_TITLE_KINDS`` 부분문자열로는 0건 매칭된다.  또한 일반 조각("personal income")을 그대로 쓰면
# "Personal Income m/m"(소득 증가율)이 PCE **물가**의 컨센서스로 오조인된다 — 그래서 보조 소스는
# 아래 **정확 제목 allowlist** 로만 매칭하고, 목록 밖 제목은 전부 버린다(추측 조인 금지).
# 우리 BLS actual 산식과 같은 축(MoM SA · NFP 천명 변화)만 등재한다.
_SUPPLEMENTAL_TITLE_KINDS: tuple[tuple[str, str], ...] = (
    # 축약형(실측 어휘)과 풀네임 표기를 함께 둔다.  core 가 비-core 조각을 먼저 소비하도록
    # 긴 조각이 앞이다.  근원 PPI 는 추적 시계열이 없어 명시적으로 차단한다.
    ("core consumer price index m/m", "CORE_CPI"),
    ("consumer price index m/m", "CPI"),
    ("core cpi m/m", "CORE_CPI"),
    ("cpi m/m", "CPI"),
    ("core producer price index m/m", "__SKIP__"),
    ("producer price index m/m", "PPI"),
    ("core ppi m/m", "__SKIP__"),
    ("ppi m/m", "PPI"),
    ("non-farm employment change", "NFP"),
)
# kind 별 기대 단위 접미사.  값은 "0.2%"·"22K" 문자열로 오며, 접미사가 기대와 다르면 그 값은
# 단위를 알 수 없으므로 버린다(0 이나 배율 추측으로 강등하지 않는다).  NFP 의 "K" = 천 명 단위
# 그대로이므로 숫자만 남긴다(BLS actual 단위 "천명"과 동일 축).
_SUPPLEMENTAL_UNIT_SUFFIX: dict[str, str] = {
    "CPI": "%", "CORE_CPI": "%", "PPI": "%", "NFP": "K",
}


def _supplemental_kind(title: object) -> str | None:
    normalized = re.sub(r"\s+", " ", str(title or "").strip().lower())
    for fragment, kind in _SUPPLEMENTAL_TITLE_KINDS:
        if fragment in normalized:
            return None if kind == "__SKIP__" else kind
    return None


def _supplemental_value(kind: str, raw: object) -> float | None:
    text = str(raw or "").strip()
    suffix = _SUPPLEMENTAL_UNIT_SUFFIX.get(kind)
    if not text or suffix is None or not text.upper().endswith(suffix.upper()):
        return None
    try:
        value = float(text[: -len(suffix)])
    except ValueError:
        return None
    return value if value == value and value not in (float("inf"), float("-inf")) else None

FetchText = Callable[[str], str]
FetchJson = Callable[[str, Mapping[str, Any]], object]

# Official monthly level series.  CPI/PPI actuals are the one-month percentage change of the
# seasonally adjusted index; NFP is the one-month change in total nonfarm payroll employment
# (thousands).  BLS revises these series, so the resulting value is explicitly labelled as the
# current official series value rather than the first print seen at release time.
_BLS_ACTUAL_SERIES: dict[str, tuple[str, str, str]] = {
    "CPI": ("CUSR0000SA0", "MOM_PERCENT", "%"),
    "CORE_CPI": ("CUSR0000SA0L1E", "MOM_PERCENT", "%"),
    "PPI": ("WPSFD4", "MOM_PERCENT", "%"),
    "NFP": ("CES0000000001", "MOM_CHANGE", "천명"),
}


@dataclass(frozen=True)
class MacroSourceConfig:
    """Collection switches and injectable HTTP boundary.

    BLS schedule is official and enabled by default.  The supplemental calendar defaults to on at
    the desk coordinator (owner 지시 2026-08-26 — 예상·서프라이즈 축 가동) but stays a switch:
    it is undocumented, PIT-guarded at merge time, and must never masquerade as an official
    actual-value source.
    """

    fetch_text: FetchText | None = None
    fetch_json: FetchJson | None = None
    include_supplemental_consensus: bool = False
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


def _kind(title: object) -> str | None:
    normalized = re.sub(r"\s+", " ", str(title or "").strip().lower())
    for fragment, kind in _TITLE_KINDS:
        if fragment in normalized:
            return kind
    return None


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
        kind = _kind(event.get("SUMMARY", ("", ""))[1])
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
            "quality": "OFFICIAL_SCHEDULE",
        })
    rows.sort(key=lambda row: (row["scheduled_at_utc"], row["event_id"]))
    stats = {
        "vevent_count": len(events),
        "kind_matched_count": kind_matched,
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


def _supplemental_rows(payload: object, *, captured_at_utc: str) -> list[dict[str, Any]]:
    if not isinstance(payload, list):
        return []
    rows: list[dict[str, Any]] = []
    for item in payload:
        if not isinstance(item, Mapping) or str(item.get("country") or "").upper() not in {"USD", "US"}:
            continue
        kind = _supplemental_kind(item.get("title") or item.get("name"))
        raw_time = _instant(item.get("date") or item.get("scheduled_at_utc"))
        if kind is None or raw_time is None:
            continue
        forecast = _supplemental_value(kind, item.get("forecast"))
        previous = _supplemental_value(kind, item.get("previous"))
        if forecast is None and previous is None:
            continue
        forecast_raw = str(item.get("forecast") or "").strip() or None
        date = raw_time.date().isoformat()
        rows.append({
            # Own identity stays in the supplemental namespace; ``join_event_id`` only *enriches* an
            # official BLS row when that row exists.  A supplemental-only event never borrows the
            # BLS id and therefore never looks like an official schedule downstream.
            "event_id": f"US:{_SUPPLEMENTAL_SOURCE}:{kind}:{date}",
            "join_event_id": f"US:BLS:{kind}:{date}",
            "kind": kind,
            "country": "US",
            "scheduled_at_utc": _zulu(raw_time),
            "survey_consensus": forecast,
            "survey_consensus_raw": forecast_raw,
            "previous_initial": previous,
            "consensus_captured_at_utc": captured_at_utc,
            "source_type": "SURVEY_CONSENSUS",
            "schedule_source": _SUPPLEMENTAL_SOURCE,
            "consensus_source": _SUPPLEMENTAL_SOURCE,
        })
    return rows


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
        out.append(row)
    return out


def merge_release_rows(
    official: Iterable[Mapping[str, Any]],
    supplemental: Iterable[Mapping[str, Any]],
    *,
    release_time: str | None = None,
) -> list[dict[str, Any]]:
    by_id = {str(row["event_id"]): dict(row) for row in official}
    shared_release = _instant(release_time)
    supplemental_only: set[str] = set()
    for source in supplemental:
        row = dict(source)
        own_id = str(row.get("event_id") or "").strip()
        join_id = str(row.get("join_event_id") or "").strip() or own_id
        if not join_id:
            continue
        target = by_id.get(join_id)
        if target is None:
            standalone_id = own_id or join_id
            target = by_id.setdefault(standalone_id, {
                "schema": "macro_release.v1",
                "event_id": standalone_id,
                "kind": row.get("kind"),
                "country": row.get("country") or "US",
                "scheduled_at_utc": row.get("scheduled_at_utc"),
                "actual": None,
                "schedule_source": row.get("schedule_source") or _SUPPLEMENTAL_SOURCE,
                "source_type": "SURVEY_CONSENSUS",
            })
            supplemental_only.add(str(target["event_id"]))
        captured_text = str(row.get("consensus_captured_at_utc") or "").strip()
        captured = _instant(captured_text)
        release = shared_release or _instant(
            target.get("released_at_utc") or target.get("scheduled_at_utc")
        )
        valid_forecast = captured is not None and (release is None or captured < release)
        if valid_forecast:
            target["survey_consensus"] = row.get("survey_consensus")
            target["survey_consensus_raw"] = row.get("survey_consensus_raw")
            target["consensus_captured_at_utc"] = captured_text or None
            target["consensus_source"] = row.get("consensus_source")
        else:
            # 발표 후 수집분은 값뿐 아니라 **증빙 스탬프도** 싣지 않는다.  스탬프를 실으면 저장소
            # fold(최신 non-None 우선)가 발표 전 유효 캡처의 수집시각을 발표 후 시각으로 덮어,
            # 정당한 서프라이즈가 look-ahead 오염처럼 읽힌다(감사 A4).  키 자체를 비워 두면
            # fold 가 이전 유효 캡처를 그대로 보존한다.
            target["consensus_rejected_reason"] = (
                "CAPTURE_TIME_MISSING" if captured is None else "CAPTURED_AFTER_RELEASE"
            )
        if target.get("previous_initial") is None and row.get("previous_initial") is not None:
            target["previous_initial"] = row.get("previous_initial")
    for row in by_id.values():
        has_actual = row.get("actual") is not None
        has_consensus = row.get("survey_consensus") is not None
        if str(row.get("event_id")) in supplemental_only:
            # No official schedule backs this row, so it must not claim an OFFICIAL_* quality.
            row["quality"] = (
                "SUPPLEMENTAL_CONSENSUS_ONLY" if has_consensus else "SUPPLEMENTAL_ONLY"
            )
        elif has_actual and has_consensus:
            row["quality"] = "OFFICIAL_ACTUAL_SUPPLEMENTAL_CONSENSUS"
        elif has_actual:
            row.setdefault("quality", "OFFICIAL_ONLY")
        elif has_consensus:
            row["quality"] = "OFFICIAL_SCHEDULE_SUPPLEMENTAL_CONSENSUS"
        else:
            row.setdefault("quality", "OFFICIAL_SCHEDULE")
    return sorted(
        by_id.values(), key=lambda row: (str(row.get("scheduled_at_utc") or ""), row["event_id"])
    )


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
                # merge 뒤에 불릴 수 있으므로(감사 A8) 컨센서스 표식을 지우지 않고 결합한다.
                "quality": (
                    "OFFICIAL_CURRENT_SERIES_SUPPLEMENTAL_CONSENSUS"
                    if row.get("survey_consensus") is not None
                    else "OFFICIAL_CURRENT_SERIES"
                ),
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
    supplemental: list[dict[str, Any]] = []
    supplemental_hash: str | None = None
    if config.include_supplemental_consensus:
        try:
            raw = _bounded_text(fetch(_FAIRECONOMY_URL), config)
            supplemental_hash = hashlib.sha256(raw.encode()).hexdigest()
            supplemental = _supplemental_rows(json.loads(raw), captured_at_utc=captured_at)
            source_status[_SUPPLEMENTAL_SOURCE] = "OK" if supplemental else "PARSED_NONE"
            receipt = {
                "source": _SUPPLEMENTAL_SOURCE,
                "captured_at_utc": captured_at,
                "status": source_status[_SUPPLEMENTAL_SOURCE],
                "row_count": len(supplemental),
                "raw_sha256": supplemental_hash,
            }
            if not supplemental:
                receipt["reason"] = "NO_TRACKED_US_ROWS"
            raw_receipts.append(receipt)
        except Exception as exc:
            source_status[_SUPPLEMENTAL_SOURCE] = "ERROR"
            raw_receipts.append({
                "source": _SUPPLEMENTAL_SOURCE,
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
                "seriesid": sorted({spec[0] for spec in _BLS_ACTUAL_SERIES.values()}),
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
    rows = merge_release_rows(official, supplemental)
    if parsed_actuals is not None:
        # 감사 A8: actual 부착은 merge **뒤** 전체 행에 건다 — 보조 전용으로 등장한 추적 kind
        # (예: CORE_CPI)도 같은 공식 시계열 값을 받아야 한다.  부착 조건(발표 시각 경과·시계열
        # 존재)은 attach_bls_actuals 가 그대로 강제한다.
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
    if nowcasts:
        rows = attach_model_nowcasts(rows, nowcasts)
    for row in rows:
        row.setdefault("received_at_utc", captured_at)
        schedule_source = str(row.get("schedule_source") or "")
        status = source_status.get(schedule_source)
        row["source_status"] = (
            "LIVE_OK" if status == "OK"
            else f"SOURCE_{status}" if status
            else "SOURCE_UNKNOWN"
        )
        evidence_hash = hashlib.sha256(
            f"{raw_hash or ''}:{supplemental_hash or ''}:{actual_hash or ''}".encode()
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
    "attach_model_nowcasts",
    "collect_macro_releases",
    "merge_release_rows",
    "parse_bls_calendar",
    "parse_bls_calendar_detail",
    "parse_bls_series",
    "parse_cleveland_nowcast_month",
]
