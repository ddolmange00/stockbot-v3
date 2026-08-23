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
    "FACT", "SURVEY_CONSENSUS", "MODEL_NOWCAST", "DERIVED", "INTERPRETATION"
})

_BLS_ICS_URL = "https://www.bls.gov/schedule/news_release/bls.ics"
_FAIRECONOMY_URL = "https://nfs.faireconomy.media/ff_calendar_thisweek.json"
_HOST_ALLOWLIST = frozenset({"www.bls.gov", "nfs.faireconomy.media"})
_MAX_RESPONSE_BYTES = 2_000_000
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

FetchText = Callable[[str], str]


@dataclass(frozen=True)
class MacroSourceConfig:
    """Collection switches and injectable HTTP boundary.

    BLS schedule is official and enabled by default.  The supplemental calendar is opt-in because
    it is undocumented and must never masquerade as an official actual-value source.
    """

    fetch_text: FetchText | None = None
    include_supplemental_consensus: bool = False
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
        kind = _kind(item.get("title") or item.get("name"))
        raw_time = _instant(item.get("date") or item.get("scheduled_at_utc"))
        if kind is None or raw_time is None:
            continue
        forecast = item.get("forecast")
        previous = item.get("previous")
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
            "previous_initial": previous,
            "consensus_captured_at_utc": captured_at_utc,
            "source_type": "SURVEY_CONSENSUS",
            "schedule_source": _SUPPLEMENTAL_SOURCE,
            "consensus_source": _SUPPLEMENTAL_SOURCE,
        })
    return rows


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
        target["survey_consensus"] = row.get("survey_consensus") if valid_forecast else None
        target["consensus_captured_at_utc"] = captured_text or None
        target["consensus_source"] = row.get("consensus_source")
        if not valid_forecast:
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
            row["quality"] = "OFFICIAL_ONLY"
        elif has_consensus:
            row["quality"] = "OFFICIAL_SCHEDULE_SUPPLEMENTAL_CONSENSUS"
        else:
            row.setdefault("quality", "OFFICIAL_SCHEDULE")
    return sorted(
        by_id.values(), key=lambda row: (str(row.get("scheduled_at_utc") or ""), row["event_id"])
    )


def _default_fetch_text(config: MacroSourceConfig, url: str) -> str:
    parsed = urlparse(url)
    if parsed.scheme != "https" or parsed.hostname not in _HOST_ALLOWLIST:
        raise ValueError("macro source URL is not allowlisted")
    with httpx.Client(timeout=config.timeout_sec, follow_redirects=False) as client:
        response = client.get(url, headers={"User-Agent": "stockbot-v3 desk research"})
        response.raise_for_status()
        body = response.content
    if len(body) > config.max_response_bytes:
        raise ValueError("macro source response exceeds size cap")
    return body.decode("utf-8", errors="replace")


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
    rows = merge_release_rows(official, supplemental)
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
            f"{raw_hash or ''}:{supplemental_hash or ''}".encode()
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
    "collect_macro_releases",
    "merge_release_rows",
    "parse_bls_calendar",
    "parse_bls_calendar_detail",
]
