"""Macro release **schedule** ledger → lake ``events`` (`STRATEGY.md` §9 매크로 이벤트 창, observe-only).

    python -m stockbot_io.jobs.ingest_macro_schedule --ledger data/state/macro_releases.sqlite3 \\
        --lake-root data/lake/canonical [--dry-run | --commit]

The ledger (``macro_releases.sqlite3`` · ``macro_release_snapshots``, written by the macro collectors —
BLS ICS · BEA release dates · mods.go.kr 보도계획 · the weekly supplemental export) is read **read-only**
(``mode=ro``). Each snapshot whose payload names a tracked kind and a ``scheduled_at_utc`` becomes one
``events.v1`` row:

* ``market=GLOBAL/source=macro_releases/period=<UTC year of the receipt>`` — a release is not a security;
  the country is in the payload (a KR decision reads US releases too: the overnight-carry window).
* ``source_event_id`` = the ledger ``event_id``, ``event_kind = MACRO_RELEASE_SCHEDULED``,
  ``source_event_kind`` = the ledger's ``source_type`` column.
* ``available_at_ns`` = the snapshot's receipt (payload ``received_at_utc``, else ``captured_at_utc``) —
  ``EXACT``: the schedule was known to us from that instant, not earlier (no back-dating to the
  agency's publication).
* payload = ``{country, kind, ledger_event_id, scheduled_at_utc,
  scheduled_at_utc_ns}`` — no capture time, so a re-captured unchanged schedule is a
  re-observation and a moved date is the next revision (`events.v1` merge, first receipt stands).
  ``scheduled_at_utc_ns`` is ``null`` when the instant has no UTC offset (never assumed UTC — the
  Rust window kernel counts the row ``LEDGER_ROW_UNUSABLE``).

The windows themselves are computed in Rust (``stock_data::macro_window`` over these rows; the
``stock-analysis macro-window`` CLI writes the sampled ``MKT:<M>`` feature). Nothing here decides.

Exit 0 = done (nothing new is done), 2 = the ledger could not be read, 3 = a lake commit failed.
"""

from __future__ import annotations

import argparse
import json
import sqlite3
import sys
import time
from collections.abc import Callable, Iterable, Mapping, Sequence
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

from ..events_layout import group_by_partition
from ..manifest import add_gc_arguments
from ..normalize.events import event_row
from ._open_commit import commit_partition

SOURCE_ID = "macro_releases"
EVENT_KIND = "MACRO_RELEASE_SCHEDULED"
#: The ledger-refresh row (one identity; each newer capture is its next revision).
CAPTURE_KIND = "MACRO_SCHEDULE_CAPTURE"
CAPTURE_EVENT_ID = "ledger_capture"
WRITER_ID = "stockbot_io.ingest_macro_schedule"
EXIT_OK, EXIT_SOURCE, EXIT_LAKE = 0, 2, 3
#: The kinds `stock_data::event_windows` tracks (`LEDGER_KINDS_US` · `LEDGER_KINDS_KR`).
TRACKED: dict[str, frozenset[str]] = {
    "US": frozenset({"FOMC", "CPI", "CORE_CPI", "NFP", "PPI", "PCE", "GDP"}),
    "KR": frozenset({"CPI", "EMPLOYMENT", "INDUSTRIAL_ACTIVITY"}),
}


def instant_ns(text: Any) -> int | None:
    """ISO-8601 with an offset (``Z`` accepted) → UTC ns; naive or unreadable → ``None``."""
    if not isinstance(text, str) or not text.strip():
        return None
    try:
        value = datetime.fromisoformat(text.strip().replace("Z", "+00:00"))
    except ValueError:
        return None
    if value.tzinfo is None:
        return None
    return int(value.astimezone(UTC).timestamp()) * 1_000_000_000 + value.microsecond * 1_000


def read_snapshots(ledger: Path) -> list[tuple[str, str, str, str]]:
    """``(event_id, captured_at_utc, source_type, payload_json)`` in capture order — read-only."""
    conn = sqlite3.connect(f"file:{ledger.as_posix()}?mode=ro", uri=True, timeout=5.0)
    try:
        conn.execute("PRAGMA query_only = 1")
        return conn.execute(
            "SELECT event_id, captured_at_utc, source_type, payload_json FROM macro_release_snapshots "
            "ORDER BY captured_at_utc, event_id, source_type"
        ).fetchall()
    finally:
        conn.close()


def schedule_rows(
    snapshots: Iterable[Sequence[str]], *, now_ns: int
) -> tuple[list[dict[str, Any]], dict[str, int]]:
    """Snapshots → ``events.v1`` rows (one per change of an event's schedule payload) + skip counts."""
    skipped: dict[str, int] = {}
    last: dict[str, str] = {}
    rows: list[dict[str, Any]] = []

    def skip(reason: str) -> None:
        skipped[reason] = skipped.get(reason, 0) + 1

    snapshots_seen = list(snapshots)
    for event_id, captured_at, source_type, payload_json in snapshots_seen:
        try:
            raw = json.loads(payload_json)
        except (TypeError, ValueError):
            skip("payload_not_json")
            continue
        if not isinstance(raw, Mapping):
            skip("payload_not_object")
            continue
        country = str(raw.get("country") or "US").strip().upper()  # legacy rows: US only
        kind = str(raw.get("kind") or "").strip()
        if country not in TRACKED or kind not in TRACKED[country]:
            skip("untracked_kind")
            continue
        scheduled = raw.get("scheduled_at_utc")
        if not isinstance(scheduled, str) or not scheduled.strip():
            skip("no_schedule")
            continue
        received = instant_ns(raw.get("received_at_utc")) or instant_ns(captured_at)
        if received is None or received > now_ns:
            skip("receipt_unreadable_or_future")
            continue
        # The schedule only: the ledger's `quality`/`source_type` alternate between the schedule
        # snapshot (OFFICIAL_SCHEDULE) and the actual-value snapshot (OFFICIAL_CURRENT_SERIES) of
        # the same release (measured 2026-10-04: 1,404 flips over 119 events), and `schedule_source`
        # between the agency file and the weekly export (6) — they would make
        # every capture a "revision" of an unchanged date.
        payload = {
            "country": country,
            "kind": kind,
            "ledger_event_id": str(event_id),
            "scheduled_at_utc": scheduled,
            "scheduled_at_utc_ns": instant_ns(scheduled),
        }
        encoded = json.dumps(payload, sort_keys=True, ensure_ascii=False)
        if last.get(str(event_id)) == encoded:
            continue  # same schedule re-captured: the first receipt stands
        last[str(event_id)] = encoded
        rows.append(
            event_row(
                source_id=SOURCE_ID,
                source_event_id=str(event_id),
                event_kind=EVENT_KIND,
                source_event_kind=str(source_type),
                instrument_id=None,
                payload=payload,
                ingested_at_ns=now_ns,
                available_at_ns=received,
                quality="HEALTHY" if payload["scheduled_at_utc_ns"] is not None else "DEGRADED",
            )
        )
    # The ledger's own refresh: one row whose payload is the newest capture instant. Schedule rows
    # collapse re-captures (first receipt stands), so without it a reader could not tell a ledger
    # refreshed this morning from one whose collector stopped weeks ago (the Rust window kernel's
    # staleness rule reads the newest `available_at_ns` of the partition).
    captures = [instant_ns(snapshot[1]) for snapshot in snapshots_seen]
    newest = max((c for c in captures if c is not None and c <= now_ns), default=None)
    if newest is not None:
        rows.append(
            event_row(
                source_id=SOURCE_ID,
                source_event_id=CAPTURE_EVENT_ID,
                event_kind=CAPTURE_KIND,
                source_event_kind=None,
                instrument_id=None,
                payload={"last_captured_at_ns": newest, "ledger": "macro_release_snapshots"},
                ingested_at_ns=now_ns,
                available_at_ns=newest,
            )
        )
    return rows, skipped


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    parser.add_argument("--ledger", default="data/state/macro_releases.sqlite3")
    parser.add_argument("--lake-root", default="data/lake/canonical", help="…/lake/canonical")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--dry-run", dest="dry_run", action="store_true")
    mode.add_argument("--commit", dest="dry_run", action="store_false")
    parser.set_defaults(dry_run=True)
    add_gc_arguments(parser)
    return parser


def main(argv: Sequence[str] | None = None, *, now_ns: Callable[[], int] = time.time_ns) -> int:
    args = build_parser().parse_args(argv)
    started = now_ns()
    ledger = Path(args.ledger)
    if not ledger.is_file():
        print(f"[ingest_macro_schedule] ledger not found: {ledger}", file=sys.stderr)
        return EXIT_SOURCE
    try:
        snapshots = read_snapshots(ledger)
    except sqlite3.Error as exc:
        print(f"[ingest_macro_schedule] ledger unreadable: {type(exc).__name__}", file=sys.stderr)
        return EXIT_SOURCE
    rows, skipped = schedule_rows(snapshots, now_ns=started)
    summary: dict[str, Any] = {
        "job": "ingest_macro_schedule",
        "snapshots": len(snapshots),
        "rows": len(rows),
        "skipped": skipped,
        "dry_run": args.dry_run,
        "partitions": [],
    }
    lake_root = Path(args.lake_root)
    for partition, part in sorted(group_by_partition(rows).items()):
        try:
            outcome = commit_partition(
                lake_root,
                "events",
                partition,
                part,
                writer_id=WRITER_ID,
                dry_run=args.dry_run,
                gc_args=args,
                now_ns=now_ns,
                label="ingest_macro_schedule",
            )
        except (ValueError, RuntimeError, OSError) as exc:
            summary["error"] = f"{partition}: {exc}"
            print(json.dumps(summary, ensure_ascii=False))
            return EXIT_LAKE
        summary["partitions"].append(
            {
                "partition": partition,
                "offered": outcome.rows,
                "added": len(outcome.added),
                "generation": outcome.generation,
                "notes": outcome.notes,
            }
        )
    print(json.dumps(summary, ensure_ascii=False))
    return EXIT_OK


if __name__ == "__main__":
    raise SystemExit(main())
