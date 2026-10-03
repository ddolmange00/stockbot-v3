"""Export the deploy calendar, refusing unspecified special KR phase hours.

Exchange calendars supply regular bounds. Auction and extended-market phases
are separate source facts: a special KR session requires an explicit full table.
The Rust calendar validates those tables and remains their semantic owner.
This job does no network I/O, activation or operator-config editing.

Lake-label compatibility (``--kr-standard-grid-through DATE``): the canonical
D1 lake's KR rows of special sessions on or before 2026-10-02 (the migrated
history and every ingest before bar normalization read exchange-calendar opens)
are labelled at the standard 09:00 open, and the runner's daily backfill reads
a day's rows at the calendar's regular open only (`lake_daily.rs`
``daily_fact``) — a calendar stating 10:00 for such a day refuses the whole
month. A special session on or before ``DATE`` without a phase table is
therefore written on the standard grid (no ``kr_session_hours`` entry) and
named in ``source_revisions.kr_standard_grid_days``; one after it still needs
the sourced table. ``DATE`` is the operator's statement of how far the lake's
history carries standard labels, not a default.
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
) -> dict[str, Any]:
    """Build exactly the deploy CalendarFile fields plus non-secret source metadata.

    ``kr_standard_grid_through``: special KR sessions on or before it with no
    phase table are written on the standard grid (module doc).
    """
    if start > end:
        raise SessionError("calendar range is inverted")
    import stockcore

    if not hasattr(stockcore, "calendar_session_hours_many"):
        raise SessionError("stockcore dated calendar binding is not available")
    overrides = {} if kr_phase_hours is None else kr_phase_hours
    if overrides and (not isinstance(phase_revision, str) or not phase_revision.strip()):
        raise SessionError("explicit phase hours require a non-blank source revision")
    kr = [day.isoformat() for day, _ in exchange_sessions("KR", start, end)]
    us = [day.isoformat() for day, _ in exchange_sessions("US", start, end)]
    stray = set(overrides) - set(kr)
    if stray:
        raise SessionError(f"phase hours name closed or uncovered KR dates: {sorted(stray)}")
    # Round-trip all supplied tables through the canonical Rust validation.
    spec = {
        "market": "KR",
        "revision": phase_revision or "standard-session-policy",
        "open_days": kr,
        "range": [start.isoformat(), end.isoformat()],
        "session_hours": overrides,
    }
    resolved = {}
    standard_grid = []
    kr_hours = stockcore.calendar_session_hours_many(spec, kr)
    for day in kr:
        hours = kr_hours[day]
        opening, closing = session_bounds_ns("KR", day)
        expected = (_local_minute(opening, "KR"), _local_minute(closing, "KR"))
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
