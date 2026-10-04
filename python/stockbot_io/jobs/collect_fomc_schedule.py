"""FOMC meeting schedule → the macro release ledger (`STRATEGY.md` §9 매크로 이벤트 창, observe-only).

    python -m stockbot_io.jobs.collect_fomc_schedule --ledger data/state/macro_releases.sqlite3 \\
        [--dry-run | --commit] [--from-file <saved fomccalendars.htm>]

Why: the §9 window kernel (`stock_data::macro_window`) requires a known future ``US_FOMC`` row before it may say
"no window open" — for both markets (a KR decision reads the overnight US release). The ledger had none (BLS ICS
and BEA list no FOMC; the weekly supplemental export is not a schedule authority), so KR and US were permanently
``NOT_READY``.

One run = one public GET of the Board's calendar page (:mod:`stockbot_io.providers.us.fed_fomc_calendar`, no key),
parse, then ``MacroReleaseStore.capture`` (the ledger's own append-only writer and lock — the same store the
BLS/BEA/MODS collectors use). Each row carries ``source_url``, ``received_at_utc`` (this fetch) and the page
sha256 (``source_sha256`` + the snapshot's ``raw_sha256``). Kept: meetings decided from 30 days before the fetch
on (the BEA collector's window). ``stockbot_io.jobs.ingest_macro_schedule`` then carries them to lake ``events``
(``MACRO_RELEASE_SCHEDULED``, available = this receipt).

Nothing is written when the page yields no meeting decided at or after the fetch — a calendar that reaches no
future meeting cannot make the window answerable and must not refresh the ledger's capture time.

Legacy gate: the desk's US brief calendar (``econ_calendar`` → ``read_us_event_soon``, the legacy US entry hold)
is built from the official collector's cycle rows, with this ledger as its fallback; the fallback leaves this
source out (``refresh_desk_market_data._macro_rows``) so the legacy hold does not change without an owner decision.

Exit 0 = done / dry-run, 2 = fetch or parse failed (nothing written), 3 = the ledger write failed.
"""

from __future__ import annotations

import argparse
import json
import sys
import time
from collections.abc import Callable, Sequence
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

import httpx

from ..providers.base import ProviderError
from ..providers.public_http import PublicHttp
from ..providers.us import fed_fomc_calendar as fomc

EXIT_OK, EXIT_SOURCE, EXIT_LEDGER = 0, 2, 3
#: The page is ~165 KB (2026-10-04); a response far beyond that is not the calendar.
MAX_PAGE_BYTES = 4 * 1024 * 1024
USER_AGENT = "stockbot-v3 macro schedule collector"


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    parser.add_argument("--ledger", default="data/state/macro_releases.sqlite3")
    parser.add_argument(
        "--from-file",
        default=None,
        help="parse a saved copy of the page instead of fetching (no network)",
    )
    parser.add_argument("--past-days", type=int, default=30)
    parser.add_argument("--timeout", type=float, default=30.0)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--dry-run", dest="dry_run", action="store_true")
    mode.add_argument("--commit", dest="dry_run", action="store_false")
    parser.set_defaults(dry_run=True)
    return parser


def fetch_page(http: httpx.Client, *, timeout: float) -> tuple[bytes, int, int | None]:
    """``(body, received_ns, last_modified_ns)`` of one GET."""
    fetched = PublicHttp(http, user_agent=USER_AGENT, retries=2).get(
        fomc.PAGE_URL, timeout=timeout, max_bytes=MAX_PAGE_BYTES
    )
    return fetched.body or b"", fetched.received_ns, fetched.last_modified_ns


def _zulu(moment: datetime) -> str:
    return moment.astimezone(UTC).isoformat(timespec="seconds").replace("+00:00", "Z")


def _iso(ns: int | None) -> str | None:
    return None if ns is None else _zulu(datetime.fromtimestamp(ns / 1e9, UTC))


def main(
    argv: Sequence[str] | None = None,
    *,
    now_ns: Callable[[], int] = time.time_ns,
    http: httpx.Client | None = None,
    store_factory: Callable[[Path], Any] | None = None,
) -> int:
    args = build_parser().parse_args(argv)
    summary: dict[str, Any] = {
        "job": "collect_fomc_schedule",
        "provider_version": fomc.PROVIDER_VERSION,
        "source_url": fomc.PAGE_URL,
        "dry_run": args.dry_run,
    }

    def done(code: int, **extra: Any) -> int:
        summary.update(extra)
        print(json.dumps(summary, ensure_ascii=False))
        return code

    last_modified: int | None = None
    try:
        if args.from_file:
            body = Path(args.from_file).read_bytes()
            received = now_ns()
            summary["from_file"] = str(args.from_file)
        else:
            owned = http is None
            client = http or httpx.Client()
            try:
                body, received, last_modified = fetch_page(client, timeout=args.timeout)
            finally:
                if owned:
                    client.close()
        parsed = fomc.parse_fomc_calendar(body)
    except (ProviderError, fomc.FomcCalendarError, OSError) as exc:
        return done(EXIT_SOURCE, error=f"{type(exc).__name__}: {exc}")
    sha = fomc.page_sha256(body)
    captured_at = datetime.fromtimestamp(received / 1e9, UTC).replace(microsecond=0)
    rows, receipts, outside = fomc.ledger_rows(
        parsed.meetings, captured_at=captured_at, raw_sha256=sha, past_days=args.past_days
    )
    upcoming = [row for row in rows if row["scheduled_at_utc"] >= _zulu(captured_at)]
    summary.update(
        received_at_utc=_zulu(captured_at),
        last_modified_utc=_iso(last_modified),
        sha256=sha,
        bytes=len(body),
        parse=parsed.stats,
        rows=len(rows),
        outside_window=outside,
        next_meeting=upcoming[0]["scheduled_at_utc"] if upcoming else None,
        last_meeting=upcoming[-1]["scheduled_at_utc"] if upcoming else None,
    )
    if not upcoming:
        return done(
            EXIT_SOURCE,
            error="NO_FUTURE_MEETING: the page lists no meeting decided after this fetch",
        )
    if args.dry_run:
        return done(EXIT_OK)
    ledger = Path(args.ledger)
    try:
        if store_factory is None:
            from stockbot.market_data.macro_release_store import MacroReleaseStore

            store = MacroReleaseStore(ledger)
        else:
            store = store_factory(ledger)
        store.capture(rows, receipts)
    except (
        Exception
    ) as exc:  # the store's lock / immutability / sqlite errors — nothing partial is claimed
        return done(
            EXIT_LEDGER, error=f"{type(exc).__name__}: {str(exc)[:200]}", ledger=str(ledger)
        )
    return done(EXIT_OK, ledger=str(ledger), captured=len(rows))


if __name__ == "__main__":
    sys.exit(main())
