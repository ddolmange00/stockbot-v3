"""Federal Reserve FOMC meeting calendar → macro ledger rows (`STRATEGY.md` §9 매크로 이벤트 창, observe-only).

Source = the Board's official calendar page, a key-less public GET:
``https://www.federalreserve.gov/monetarypolicy/fomccalendars.htm`` (fetched 2026-10-04 12:20 UTC: HTTP 200,
165,460 B, ``Last-Modified: Wed, 16 Sep 2026 19:37:22 GMT``, sha256 ``a44b4c4c…a6118``; recorded as
``tests/fixtures/fed_fomccalendars_2026_10_04.htm``). The page is one panel per year
(``<h4>…<YYYY> FOMC Meetings</h4>``, 2021-2027 on that day) and one row per meeting: a month cell
(``January`` · ``Apr/May`` for a meeting spanning two months) and a date cell (``27-28`` · ``17-18*`` ·
``22 (notation vote)``). The panel footer says ``* Meeting associated with a Summary of Economic Projections``;
the page notes ``Each meeting date is tentative until confirmed at the meeting immediately preceding it`` and
names the first meeting of the year after the last panel in a sentence (``A two-day meeting is scheduled for
January 25-26, 2028``).

What a row says:

* the **decision day** = the meeting's last day; ``scheduled_at_utc`` = 14:00 America/New_York that day. The
  page lists dates only; the time is the Board's release practice, read on the statements themselves
  ("For release at 2:00 p.m. EDT" — ``newsevents/pressreleases/monetary20260916a.htm``; "… 2:00 p.m. EST" —
  ``monetary20260128a.htm``, both 2026-10-04) and is labelled ``statement_time_basis`` so no reader takes it
  for a per-meeting published time.
* ``summary_of_economic_projections`` = the ``*`` mark (``None`` for the note-sentence meeting, which has none).
* Rows carrying a parenthetical (``notation vote``, ``unscheduled`` …) are not scheduled releases — they are
  only listed after the fact — and are counted, not emitted.

The parser is pure (bytes in, rows + counts out); the job (`stockbot_io.jobs.collect_fomc_schedule`) fetches and
writes. Nothing here decides anything.
"""

from __future__ import annotations

import hashlib
import re
from collections.abc import Iterable
from dataclasses import dataclass, field
from datetime import UTC, date, datetime, time, timedelta
from html.parser import HTMLParser
from typing import Any
from zoneinfo import ZoneInfo

PAGE_URL = "https://www.federalreserve.gov/monetarypolicy/fomccalendars.htm"
PROVIDER_VERSION = "fed_fomc_calendar.2026-10-04.1"
SCHEDULE_SOURCE = "FED_FOMC_CALENDAR"
#: The Board releases the post-meeting statement at 2:00 p.m. Eastern (module doc).
STATEMENT_LOCAL_TIME = time(14, 0)
STATEMENT_TIME_BASIS = "FED_STATEMENT_PRACTICE_1400_ET"
_ET = ZoneInfo("America/New_York")
_MONTHS = {
    name: number
    for number, names in enumerate(
        (
            ("january", "jan"),
            ("february", "feb"),
            ("march", "mar"),
            ("april", "apr"),
            ("may",),
            ("june", "jun"),
            ("july", "jul"),
            ("august", "aug"),
            ("september", "sep", "sept"),
            ("october", "oct"),
            ("november", "nov"),
            ("december", "dec"),
        ),
        start=1,
    )
    for name in names
}
_PANEL = re.compile(r"^\s*(\d{4})\s+FOMC\s+Meetings\s*$", re.IGNORECASE)
_DATE_CELL = re.compile(r"^(\d{1,2})(?:\s*-\s*(\d{1,2}))?\s*(\*)?\s*(?:\((.+?)\))?\s*(\*)?$")
_NOTE_MEETING = re.compile(
    r"meeting is scheduled for\s+([A-Za-z]+)\s+(\d{1,2})\s*-\s*(?:([A-Za-z]+)\s+)?(\d{1,2}),\s*(\d{4})",
    re.IGNORECASE,
)
_TENTATIVE_NOTE = re.compile(r"tentative until confirmed", re.IGNORECASE)


class FomcCalendarError(ValueError):
    """The page is not the calendar this parser reads (no year panel, no meeting rows)."""


@dataclass(frozen=True)
class Meeting:
    """One regularly scheduled meeting."""

    start: date
    decision: date
    sep: bool | None
    origin: str  # "PANEL" | "NOTE"

    @property
    def scheduled_at_utc(self) -> datetime:
        return datetime.combine(self.decision, STATEMENT_LOCAL_TIME, tzinfo=_ET).astimezone(UTC)


@dataclass
class ParseResult:
    meetings: list[Meeting]
    stats: dict[str, Any] = field(default_factory=dict)


class _Cells(HTMLParser):
    """Collects, in document order, ``("PANEL", text)`` for each ``<h4>`` and ``("MONTH"|"DATE", text)`` for
    each ``fomc-meeting__month`` / ``fomc-meeting__date`` div, plus the page's plain text."""

    def __init__(self) -> None:
        super().__init__(convert_charrefs=True)
        self.items: list[tuple[str, str]] = []
        self.text: list[str] = []
        self._open: list[tuple[str, str | None]] = []  # (tag, capture label)
        self._buffer: list[str] = []

    def _capturing(self) -> str | None:
        for _tag, label in reversed(self._open):
            if label is not None:
                return label
        return None

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        if tag in {"br", "img", "input", "meta", "link", "hr"}:
            return
        classes = (dict(attrs).get("class") or "").split()
        label = None
        if self._capturing() is None:
            if tag == "h4":
                label = "PANEL"
            elif tag == "div" and "fomc-meeting__month" in classes:
                label = "MONTH"
            elif tag == "div" and "fomc-meeting__date" in classes:
                label = "DATE"
            if label is not None:
                self._buffer = []
        self._open.append((tag, label))

    def handle_endtag(self, tag: str) -> None:
        for index in range(len(self._open) - 1, -1, -1):
            if self._open[index][0] == tag:
                closing = self._open[index:]
                del self._open[index:]
                for _tag, label in closing:
                    if label is not None:
                        self.items.append(
                            (label, re.sub(r"\s+", " ", "".join(self._buffer)).strip())
                        )
                        self._buffer = []
                return

    def handle_data(self, data: str) -> None:
        self.text.append(data)
        if self._capturing() is not None:
            self._buffer.append(data)


def _month(text: str) -> int | None:
    return _MONTHS.get(text.strip().lower().rstrip("."))


def _meeting(year: int, month_text: str, date_text: str) -> tuple[Meeting | None, str | None]:
    """One panel row → meeting, or the reason it is not one."""
    match = _DATE_CELL.match(date_text)
    if match is None:
        return None, "UNREADABLE_DATE_CELL"
    first_day, last_day, star, note, star_after = match.groups()
    if note:
        return None, "NOT_REGULAR:" + re.sub(r"[^a-z]+", "_", note.strip().lower()).strip("_")
    months = [m.strip() for m in month_text.split("/")]
    if not 1 <= len(months) <= 2:
        return None, "UNREADABLE_MONTH_CELL"
    start_month = _month(months[0])
    end_month = _month(months[-1])
    if start_month is None or end_month is None:
        return None, "UNREADABLE_MONTH_CELL"
    end_year = year + 1 if end_month < start_month else year
    try:
        start = date(year, start_month, int(first_day))
        decision = date(end_year, end_month, int(last_day or first_day))
    except ValueError:
        return None, "IMPOSSIBLE_DATE"
    if decision < start or (decision - start).days > 3:
        return None, "IMPOSSIBLE_DATE"
    return Meeting(
        start=start, decision=decision, sep=bool(star or star_after), origin="PANEL"
    ), None


def _note_meetings(text: str) -> list[Meeting]:
    out: list[Meeting] = []
    for match in _NOTE_MEETING.finditer(text):
        first_month, first_day, second_month, last_day, year_text = match.groups()
        start_month = _month(first_month)
        end_month = _month(second_month) if second_month else start_month
        if start_month is None or end_month is None:
            continue
        year = int(year_text)
        try:
            start = date(year, start_month, int(first_day))
            decision = date(year, end_month, int(last_day))
        except ValueError:
            continue
        if decision < start or (decision - start).days > 3:
            continue
        out.append(Meeting(start=start, decision=decision, sep=None, origin="NOTE"))
    return out


def parse_fomc_calendar(body: bytes | str) -> ParseResult:
    """The page → regular meetings (decision-day order) + counts. Raises :class:`FomcCalendarError` when the
    page has no year panel or no meeting row (a redesign must not read as "no meetings")."""
    text = body.decode("utf-8-sig", errors="replace") if isinstance(body, bytes) else body
    cells = _Cells()
    cells.feed(text)
    cells.close()
    meetings: dict[date, Meeting] = {}
    skipped: dict[str, int] = {}
    per_year: dict[str, int] = {}
    year: int | None = None
    month_text: str | None = None
    rows_seen = 0
    for label, value in cells.items:
        if label == "PANEL":
            found = _PANEL.match(value)
            year = int(found.group(1)) if found else None
            month_text = None
            continue
        if year is None:
            continue
        if label == "MONTH":
            month_text = value
            continue
        rows_seen += 1
        if month_text is None:
            skipped["DATE_WITHOUT_MONTH"] = skipped.get("DATE_WITHOUT_MONTH", 0) + 1
            continue
        meeting, reason = _meeting(year, month_text, value)
        month_text = None
        if meeting is None:
            skipped[str(reason)] = skipped.get(str(reason), 0) + 1
            continue
        meetings[meeting.decision] = meeting
        per_year[str(year)] = per_year.get(str(year), 0) + 1
    if not per_year and rows_seen == 0:
        raise FomcCalendarError("no FOMC year panel with meeting rows on the page")
    plain = re.sub(r"\s+", " ", "".join(cells.text))
    note_added = 0
    for meeting in _note_meetings(plain):
        if meeting.decision not in meetings:
            meetings[meeting.decision] = meeting
            note_added += 1
    ordered = sorted(meetings.values(), key=lambda m: m.decision)
    return ParseResult(
        meetings=ordered,
        stats={
            "meeting_rows": rows_seen,
            "regular_meetings": len(ordered),
            "meetings_per_panel_year": dict(sorted(per_year.items())),
            "note_meetings": note_added,
            "skipped": dict(sorted(skipped.items())),
            "tentative_note": bool(_TENTATIVE_NOTE.search(plain)),
            "first_decision": ordered[0].decision.isoformat() if ordered else None,
            "last_decision": ordered[-1].decision.isoformat() if ordered else None,
        },
    )


def _zulu(moment: datetime) -> str:
    return moment.astimezone(UTC).isoformat(timespec="seconds").replace("+00:00", "Z")


def ledger_rows(
    meetings: Iterable[Meeting],
    *,
    captured_at: datetime,
    raw_sha256: str,
    past_days: int = 30,
) -> tuple[list[dict[str, Any]], list[dict[str, Any]], int]:
    """Meetings → ``macro_release.v1`` rows for ``MacroReleaseStore.capture`` (+ per-event receipts) and the
    count left out as older than ``past_days`` before the capture (the BEA collector's window: a past schedule
    captured now cannot have been known then, so old rows only fill the ledger)."""
    if captured_at.tzinfo is None:
        raise ValueError("captured_at must be timezone-aware")
    captured = _zulu(captured_at)
    floor = captured_at.astimezone(UTC) - timedelta(days=past_days)
    rows: list[dict[str, Any]] = []
    receipts: list[dict[str, Any]] = []
    outside = 0
    for meeting in meetings:
        scheduled = meeting.scheduled_at_utc
        if scheduled < floor:
            outside += 1
            continue
        event_id = f"US:FED:FOMC:{meeting.decision.isoformat()}"
        rows.append(
            {
                "schema": "macro_release.v1",
                "event_id": event_id,
                "kind": "FOMC",
                "country": "US",
                "scheduled_at_utc": _zulu(scheduled),
                "meeting_start_date": meeting.start.isoformat(),
                "summary_of_economic_projections": meeting.sep,
                "statement_time_basis": STATEMENT_TIME_BASIS,
                "schedule_origin": meeting.origin,
                "source_type": "FACT",
                "schedule_source": SCHEDULE_SOURCE,
                "source_url": PAGE_URL,
                "source_sha256": raw_sha256,
                "quality": "OFFICIAL_SCHEDULE",
                "received_at_utc": captured,
                "source_status": "LIVE_OK",
            }
        )
        receipts.append(
            {
                "event_id": event_id,
                "captured_at_utc": captured,
                "source_type": "FACT",
                "raw_sha256": raw_sha256,
            }
        )
    return rows, receipts, outside


def page_sha256(body: bytes) -> str:
    return hashlib.sha256(body).hexdigest()


__all__ = [
    "PAGE_URL",
    "PROVIDER_VERSION",
    "SCHEDULE_SOURCE",
    "STATEMENT_TIME_BASIS",
    "FomcCalendarError",
    "Meeting",
    "ParseResult",
    "ledger_rows",
    "page_sha256",
    "parse_fomc_calendar",
]
