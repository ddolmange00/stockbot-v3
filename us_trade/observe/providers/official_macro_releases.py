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
from datetime import UTC, datetime
from typing import Any
from urllib.parse import urlparse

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


def _parse_ics_datetime(value: str) -> datetime | None:
    raw = value.split(":", 1)[-1].strip()
    for pattern in ("%Y%m%dT%H%M%SZ", "%Y%m%dT%H%M%S", "%Y%m%d"):
        try:
            parsed = datetime.strptime(raw, pattern)
        except ValueError:
            continue
        # Release calendars without an explicit timezone are not promoted into UTC facts.
        if pattern != "%Y%m%dT%H%M%SZ":
            return None
        return parsed.replace(tzinfo=UTC)
    return None


def parse_bls_calendar(text: str, *, now: datetime | None = None) -> list[dict[str, Any]]:
    del now  # parser output is content-derived; caller controls windowing after parsing
    events: list[dict[str, str]] = []
    current: dict[str, str] | None = None
    for line in _unfold_ics(text):
        if line == "BEGIN:VEVENT":
            current = {}
            continue
        if line == "END:VEVENT":
            if current is not None:
                events.append(current)
            current = None
            continue
        if current is None or ":" not in line:
            continue
        key, value = line.split(":", 1)
        current[key.split(";", 1)[0].upper()] = value.strip()
    rows: list[dict[str, Any]] = []
    for event in events:
        kind = _kind(event.get("SUMMARY"))
        scheduled = _parse_ics_datetime(f"DTSTART:{event.get('DTSTART', '')}")
        if kind is None or scheduled is None:
            continue
        date = scheduled.date().isoformat()
        source_url = str(event.get("URL") or "").strip()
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
    return sorted(rows, key=lambda row: (row["scheduled_at_utc"], row["event_id"]))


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
        rows.append({
            "event_id": f"US:BLS:{kind}:{raw_time.date().isoformat()}",
            "survey_consensus": forecast,
            "previous_initial": previous,
            "consensus_captured_at_utc": captured_at_utc,
            "source_type": "SURVEY_CONSENSUS",
            "consensus_source": "FAIRECONOMY_WEEKLY_EXPORT",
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
    for source in supplemental:
        row = dict(source)
        event_id = str(row.get("event_id") or "").strip()
        if not event_id:
            continue
        target = by_id.setdefault(event_id, {"event_id": event_id, "actual": None})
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
        if has_actual and has_consensus:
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
    try:
        ics_text = _bounded_text(fetch(_BLS_ICS_URL), config)
        if "BEGIN:VCALENDAR" not in ics_text or "END:VCALENDAR" not in ics_text:
            raise ValueError("malformed BLS calendar")
        official = parse_bls_calendar(ics_text, now=now)
        raw_hash = hashlib.sha256(ics_text.encode()).hexdigest()
        raw_receipts.append({
            "source": "BLS",
            "captured_at_utc": captured_at,
            "status": "OK",
            "row_count": len(official),
            "raw_sha256": raw_hash,
        })
    except Exception as exc:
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
            raw_receipts.append({
                "source": "FAIRECONOMY_WEEKLY_EXPORT",
                "captured_at_utc": captured_at,
                "status": "OK",
                "row_count": len(supplemental),
                "raw_sha256": supplemental_hash,
            })
        except Exception as exc:
            raw_receipts.append({
                "source": "FAIRECONOMY_WEEKLY_EXPORT",
                "captured_at_utc": captured_at,
                "status": "ERROR",
                "error_code": "SOURCE_FETCH_OR_PARSE_ERROR",
                "error_type": type(exc).__name__,
                "row_count": 0,
            })
    rows = merge_release_rows(official, supplemental)
    for row in rows:
        row.setdefault("received_at_utc", captured_at)
        row["source_status"] = "LIVE_OK"
        evidence_hash = hashlib.sha256(
            f"{raw_hash or ''}:{supplemental_hash or ''}".encode()
        ).hexdigest()
        raw_receipts.append({
            "event_id": row["event_id"],
            "captured_at_utc": captured_at,
            "source_type": "FACT" if row.get("schedule_source") else "SURVEY_CONSENSUS",
            "raw_sha256": evidence_hash,
        })
    return rows, raw_receipts


__all__ = [
    "SOURCE_TYPES",
    "MacroSourceConfig",
    "collect_macro_releases",
    "merge_release_rows",
    "parse_bls_calendar",
]
