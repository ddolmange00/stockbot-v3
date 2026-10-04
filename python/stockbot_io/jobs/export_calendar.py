"""Export the deploy calendar, refusing unspecified special KR phase hours.

Exchange calendars supply regular bounds. Auction and extended-market phases
are separate source facts: a special KR session requires an explicit full table.
The Rust calendar validates those tables and remains their semantic owner.
This job does no network I/O, activation or operator-config editing.

Past special sessions (``--kr-standard-grid-through DATE``): a special KR
session on or before ``DATE`` without a phase table is written on the standard
grid (no ``kr_session_hours`` entry) and named in
``source_revisions.kr_standard_grid_days``; one after it still needs the sourced
table. ``DATE`` is the operator's statement, not a default. The D1 lake does
not depend on it: the runner reads a daily row as the bar of its session date
whatever its label (`lake_daily.rs` "The session, not the label", DAT-6 — the
KRX board's 10:00 rows of 2010-2024 and the 09:00 rows of the migrated history
and later ingests alike, the off-open ones counted). What the standard grid
still gets wrong is the intraday phases of those days (open, auctions,
completion) — past days only, which no live session runs on.

Cited special sessions (``normalize/kr_special_sessions.v1.json``, read by
default): KR days whose hours a cited source states — the CSAT (수능) days
2017-2025 from the KRX press releases, which exchange_calendars 4.13.2 knows
only through 2020 — are written with that table. The source's open and
completion are the day's bounds: the installed exchange calendar must either
agree with them or still carry the standard 09:00-15:30 (it lacks the day);
any third value is refused. A cited day wins over the standard grid, and an
operator table (``--kr-phase-hours``) naming the same day must be identical.
A day whose special status is announced but whose hours are not yet
(``pending``) keeps the standard hours and is named in
``source_revisions.kr_special_sessions.pending`` — the deploy check warns on a
coming one. Dates the file does not name are untouched.

Eras: exchange_calendars closes KR at 15:00 through 2016-07-29 (the KRX
regular session ran 09:00-15:00 until it was extended to 15:30 from
2016-08-01 — KRX press release 2016-07-28 "매매거래시간 연장에 따른 투자자
유의사항 안내"). The Rust rule calendar has one KR table (15:30), so every
earlier session disagrees with the exchange bounds: it is exported only under
``--kr-standard-grid-through`` and then named in ``kr_standard_grid_days``.
"""

from __future__ import annotations

import argparse
import json
from datetime import UTC, date, datetime
from importlib.metadata import version
from pathlib import Path
from typing import Any
from zoneinfo import ZoneInfo

from stockbot_io.fsio import atomic_write_json
from stockbot_io.normalize.sessions import SessionError, exchange_sessions, session_bounds_ns

KR_SPECIAL_SESSIONS = Path(__file__).resolve().parents[1] / "normalize" / "kr_special_sessions.v1.json"
_SPECIAL_SCHEMA = "stockbot_kr_special_sessions.v1"
_PHASES = ("pre_open", "open_auction", "regular_open", "close_auction", "after_hours", "closed",
           "session_complete")


def load_kr_special_sessions(path: Path = KR_SPECIAL_SESSIONS) -> dict[str, Any]:
    """The cited special-session file, shape-checked; hours are validated by Rust on use."""
    document = json.loads(path.read_text(encoding="utf-8"))
    if not isinstance(document, dict) or document.get("schema") != _SPECIAL_SCHEMA:
        raise SessionError(f"{path.name}: not a {_SPECIAL_SCHEMA} document")
    revision = document.get("revision")
    sources = document.get("sources")
    sessions = document.get("sessions")
    pending = document.get("pending", {})
    if not isinstance(revision, str) or not revision.strip():
        raise SessionError(f"{path.name}: blank revision")
    if not all(isinstance(part, dict) for part in (sources, sessions, pending)):
        raise SessionError(f"{path.name}: sources, sessions and pending must be objects")
    if set(sessions) & set(pending):
        raise SessionError(f"{path.name}: dates both stated and pending: {sorted(set(sessions) & set(pending))}")
    for day, entry in [*sessions.items(), *pending.items()]:
        if date.fromisoformat(day).isoformat() != day:
            raise SessionError(f"{path.name}: {day!r} is not YYYY-MM-DD")
        cited = entry.get("sources") if isinstance(entry, dict) else None
        if not cited or not isinstance(cited, list) or any(name not in sources for name in cited):
            raise SessionError(f"{path.name}: {day} must cite known sources")
    for day, entry in sessions.items():
        hours = entry.get("hours")
        if (not isinstance(hours, dict) or set(hours) != set(_PHASES)
                or not all(type(value) is int for value in hours.values())):
            raise SessionError(f"{path.name}: {day} needs all seven integer phase minutes")
    for day, entry in pending.items():
        if "hours" in entry:
            raise SessionError(f"{path.name}: pending {day} must not carry hours")
    return document


def _local_minute(at_ns: int, market: str) -> int:
    local = datetime.fromtimestamp(at_ns // 10**9, UTC).astimezone(
        ZoneInfo("Asia/Seoul" if market == "KR" else "America/New_York")
    )
    if at_ns % (60 * 10**9):
        raise SessionError("calendar boundary is not minute aligned")
    return local.hour * 60 + local.minute


def build_calendar_document(
    start: date,
    end: date,
    *,
    kr_phase_hours: dict[str, dict[str, int]] | None = None,
    phase_revision: str | None = None,
    kr_standard_grid_through: date | None = None,
    kr_special_sessions: dict[str, Any] | None = None,
) -> dict[str, Any]:
    """Build exactly the deploy CalendarFile fields plus non-secret source metadata.

    ``kr_standard_grid_through``: special KR sessions on or before it with no
    phase table are written on the standard grid (module doc).
    ``kr_special_sessions``: the cited special-session document (default: the
    checked-in ``normalize/kr_special_sessions.v1.json``).
    """
    if start > end:
        raise SessionError("calendar range is inverted")
    import stockcore

    if not hasattr(stockcore, "calendar_session_hours_many"):
        raise SessionError("stockcore dated calendar binding is not available")
    overrides = {} if kr_phase_hours is None else kr_phase_hours
    if overrides and (not isinstance(phase_revision, str) or not phase_revision.strip()):
        raise SessionError("explicit phase hours require a non-blank source revision")
    special = load_kr_special_sessions() if kr_special_sessions is None else kr_special_sessions
    first, last = start.isoformat(), end.isoformat()
    cited = {day: entry["hours"] for day, entry in special["sessions"].items() if first <= day <= last}
    pending = sorted(day for day in special.get("pending", {}) if first <= day <= last)
    kr = [day.isoformat() for day, _ in exchange_sessions("KR", start, end)]
    us = [day.isoformat() for day, _ in exchange_sessions("US", start, end)]
    stray = set(overrides) - set(kr)
    if stray:
        raise SessionError(f"phase hours name closed or uncovered KR dates: {sorted(stray)}")
    closed_cited = (set(cited) | set(pending)) - set(kr)
    if closed_cited:
        raise SessionError(f"cited special sessions are not KR sessions: {sorted(closed_cited)}")
    clash = sorted(day for day in set(cited) & set(overrides) if cited[day] != overrides[day])
    if clash:
        raise SessionError(f"phase hours disagree with the cited special sessions on {clash}")
    # The standard hours of the cited days (no table), to tell "the exchange
    # calendar lacks the day" from "it states other hours".
    standard = stockcore.calendar_session_hours_many(
        {"market": "KR", "revision": "standard-session-policy", "open_days": kr,
         "range": [first, last], "session_hours": {}},
        sorted(cited),
    )
    # Round-trip all supplied tables through the canonical Rust validation.
    spec = {
        "market": "KR",
        "revision": phase_revision or (special["revision"] if cited else "standard-session-policy"),
        "open_days": kr,
        "range": [first, last],
        "session_hours": {**cited, **overrides},
    }
    resolved = {}
    standard_grid = []
    kr_hours = stockcore.calendar_session_hours_many(spec, kr)
    for day in kr:
        hours = kr_hours[day]
        opening, closing = session_bounds_ns("KR", day)
        expected = (_local_minute(opening, "KR"), _local_minute(closing, "KR"))
        if day in cited:
            stated = (cited[day]["regular_open"], cited[day]["session_complete"])
            lacking = (standard[day]["regular_open"], standard[day]["session_complete"])
            if hours != cited[day]:
                raise SessionError(f"KR {day}: the cited table did not round-trip ({hours})")
            if expected not in (stated, lacking):
                raise SessionError(
                    f"KR {day}: exchange regular bounds {expected} disagree with the cited "
                    f"special session {stated} ({special['sessions'][day]['sources']})"
                )
            resolved[day] = hours
            continue
        if (hours["regular_open"], hours["session_complete"]) != expected:
            if (
                day not in overrides
                and kr_standard_grid_through is not None
                and date.fromisoformat(day) <= kr_standard_grid_through
            ):
                standard_grid.append(day)
                continue
            raise SessionError(
                f"KR {day}: phase hours do not match exchange regular bounds {expected}; "
                "an explicit sourced phase table is required"
            )
        if day in overrides:
            resolved[day] = hours
    early = []
    us_rule = {"market": "US", "revision": "nyse-rule-calendar"}
    us_hours = stockcore.calendar_session_hours_many(us_rule, us)
    for day in us:
        hours = us_hours[day]
        opening, closing = session_bounds_ns("US", day)
        expected = (_local_minute(opening, "US"), _local_minute(closing, "US"))
        if (hours["regular_open"], hours["session_complete"]) != expected:
            raise SessionError(f"US {day}: exchange bounds disagree with the runtime rule calendar")
        if hours["session_complete"] != 16 * 60:
            early.append(day)
    return {
        "kr": kr,
        "us": us,
        "kr_early_closes": [],
        "us_early_closes": early,
        "kr_session_hours": resolved,
        "source_revisions": {
            "exchange_calendars": version("exchange-calendars"),
            "kr_phases": phase_revision,
            "kr_ad_hoc_closures": "existing-measured-20260603-20260717",
            "kr_standard_grid_through": (
                kr_standard_grid_through.isoformat() if kr_standard_grid_through else None
            ),
            "kr_standard_grid_days": standard_grid,
            # Cited special sessions written with their table, and announced
            # ones whose hours are not stated yet (standard hours; deploy warns).
            "kr_special_sessions": {
                "file": "python/stockbot_io/normalize/kr_special_sessions.v1.json",
                "revision": special["revision"],
                "days": sorted(cited),
                "pending": pending,
            },
        },
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--start", required=True, type=date.fromisoformat)
    parser.add_argument("--end", required=True, type=date.fromisoformat)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--kr-phase-hours", type=Path, help="JSON date -> seven integer local minutes")
    parser.add_argument("--phase-revision")
    parser.add_argument(
        "--kr-standard-grid-through",
        type=date.fromisoformat,
        help="special KR sessions on or before this date stay on the standard grid (lake labels)",
    )
    args = parser.parse_args(argv)
    try:
        overrides = None
        if args.kr_phase_hours is not None:
            overrides = json.loads(args.kr_phase_hours.read_text(encoding="utf-8"))
            if not isinstance(overrides, dict):
                raise SessionError("phase hours must be a date-keyed object")
        document = build_calendar_document(
            args.start,
            args.end,
            kr_phase_hours=overrides,
            phase_revision=args.phase_revision,
            kr_standard_grid_through=args.kr_standard_grid_through,
        )
        atomic_write_json(args.output, document)
    except (OSError, ValueError, TypeError) as exc:
        parser.exit(2, f"calendar export refused: {exc}\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
