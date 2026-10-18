#!/usr/bin/env python3
"""KOSPI200 option chain, daily (``options_chain.v1``, ``source_id = krx_open_api`` — `plan/impl/DESK-1018.md` §5.6).

    C:\\stock\\venv-desk\\Scripts\\python.exe scripts\\ops\\data_jobs\\options_chain.py --mode daily
        [--catch-up 5] [--env-file env\\trade.env] [--lake-root data\\lake\\canonical] [--state-dir data\\state]
        [--dry-run] [gc arguments]
    … --mode backfill [--from 2010-01-04] [--to YYYY-MM-DD] [--commit-days 5] [--pause-seconds 1.0] [--dry-run]

One KRX session = two KRX Open API calls (``drv/opt_bydd_trd`` the whole option board of the day, ``idx/kospi_dd_trd``
the KOSPI index family for the 코스피 200 close) → one row per KOSPI200 monthly regular-session series
(`stockbot_io.providers.kr.krx_option_chain` — the field table, the row rules, what is unconfirmed). Rows commit into
the month partition ``options_chain/market=KR/underlying=K200/source=krx_open_api/period=YYYY-MM`` through
``stockcore.rows_snapshot_commit`` (the same observation again = re-observation, a different value later = the next
revision).

Modes:

* ``daily`` — the last ``--catch-up`` XKRX sessions **before today (KST)** the lake does not hold yet, oldest first. KRX
  publishes a session's boards the next morning (stock boards measured: 18:30 none, 08:15 next day there —
  ``bin\\kr-morning-chain.cmd:3``; the option board's own time is not measured): an empty answer for the newest
  session is "not published yet" — nothing is written for it and the run exits 4; the next run asks again. Place it
  in the morning chain after the D1 ingest (primary) or at 18:40 KST for the previous session.
* ``backfill`` — every XKRX session from ``--to`` (default: yesterday KST) back to ``--from`` (default 2010-01-04,
  KRX's first option daily), **newest first**, skipping sessions the lake holds. The cursor
  ``<state>/options_chain/krx_backfill.json`` keeps where it stopped (the next session to fetch); a later run resumes
  there (``--from``/``--to`` are read only when no cursor exists). An empty answer for an older session is recorded in
  the cursor (``empty_sessions``) and passed.

KRX Open API terms (lead's binding conditions 2026-10-18, `docs/research/2026-10-18-source-terms-addendum.md` K3):

* Art. 8④ ≤ 10,000 calls per key per day (00:00-24:00 KST). Calls are **counted**, never estimated:
  ``<state>/options_chain/krx_calls.json`` reserves each call before it is sent (a crash still counts it), per KST
  day, shared by both modes under one lock. The job's day budget = ``krx_option_chain.DAILY_CALL_BUDGET`` [U] 3,000
  (``--daily-budget`` may only lower it); the other 7,000 are the headroom of the other jobs on the same key (their
  scheduled calls by code count ≤ ~70 a weekday, plus one-off backfills like ``backfill_krx_board`` ≈ 1,040). A
  session starts only when both its calls fit; when the day's budget is spent the run commits what it holds, saves
  the cursor and exits 6 — the next day resumes. 2010→2026 ≈ 4,130 sessions × 2 = ≈ 8,260 calls ≈ 3 days.
* Art. 11③ when the key ends, stop using it: an answered refusal (HTTP 4xx, or no ``OutBlock_1`` with
  ``respCode``/``respMsg`` — `krx_daily.KrxAnswerRefused`) is never retried; the job writes
  ``<state>/options_chain/krx_key_refused.json`` and exits 7, and every later run exits 7 without calling until a
  person checks the key and removes the file. A transport failure or 5xx exits 2 (the next scheduled run asks once).
* Art. 10③ screens built from it say "한국거래소 통계정보" — the server sends it with the values.
* Art. 6② / 11② personal, non-commercial, no third party: this job writes the local lake only; no export path.
* Only the Open API host (``data-dbg.krx.co.kr``) — KRX MDC and index.krx.co.kr are forbidden by their terms.

The key: ``KRX_OPENAPI_KEY`` alone, read from ``--env-file`` by its explicit path (the repository's env loader); it goes
in a header only and is never logged. ``--dry-run`` fetches (the calls count), parses, validates the next generation
with the commit's own rules and writes nothing to the lake; it logs the answer's shape (field census, ISU_NM samples,
index names) so one dry run settles the fields the module marks unconfirmed. The cursor is not moved by a dry run.

Exit codes: 0 done · 1 usage / missing credential · 2 KRX transport or answer shape · 3 lake refused · 4 newest
session not published yet (daily) · 5 fenced · 6 the day's call budget spent (cursor saved) · 7 KRX refused the key
(marker written, no more calls). No trading authority; registers no task.
"""

from __future__ import annotations

import argparse
import sys
import time
from collections.abc import Callable, Mapping
from datetime import date, timedelta
from pathlib import Path
from typing import Any

sys.path.insert(0, str(Path(__file__).resolve().parent))

from _common import (
    EXIT_OK,
    EXIT_PROVIDER,
    EXIT_USAGE,
    EXIT_WRITE,
    JobLog,
    add_common_arguments,
    enter_cwd,
    redact,
    run_job,
)
from stockbot_io.providers.base import ProviderError, RawPayload
from stockbot_io.providers.kr import krx_option_chain as chain
from stockbot_io.providers.kr.krx_call_ledger import KrxDailyLimitReached
from stockbot_io.providers.kr.krx_daily import KrxAnswerRefused

JOB = "options_chain"
WRITER_ID = "stockbot_io.options_chain"
EXIT_NOT_PUBLISHED = 4
EXIT_BUDGET = 6
EXIT_KEY_REFUSED = 7
KEY_NAME = "KRX_OPENAPI_KEY"
#: ``daily`` looks back this many calendar days per catch-up session (holidays).
CALENDAR_SLACK_DAYS = 14

Fetch = Callable[[str, dict[str, str]], RawPayload]
Commit = Callable[[str, list[dict[str, Any]]], dict[str, Any]]
#: The sessions a month's partition holds: session ISO → whether any of its rows is DEGRADED.
Held = Callable[[str], dict[str, bool]]
Calendar = Callable[[str, date, date], list[tuple[date, int]]]


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog=f"data_jobs/{JOB}.py", description=__doc__.split("\n")[0])
    add_common_arguments(parser)
    parser.add_argument("--mode", required=True, choices=("daily", "backfill"))
    parser.add_argument("--lake-root", default="data/lake/canonical")
    parser.add_argument(
        "--state-dir",
        default="data/state",
        help="call ledger · cursor · refusal marker · logs · lock",
    )
    parser.add_argument(
        "--catch-up", type=int, default=5, help="daily: recent sessions looked at (default 5)"
    )
    parser.add_argument(
        "--from", dest="start", default=None, help="backfill: first session (default 2010-01-04)"
    )
    parser.add_argument(
        "--to", dest="end", default=None, help="backfill: newest session (default yesterday KST)"
    )
    parser.add_argument(
        "--commit-days", type=int, default=5, help="backfill: sessions per commit (same month)"
    )
    parser.add_argument("--pause-seconds", type=float, default=1.0, help="pause between KRX calls")
    parser.add_argument(
        "--daily-budget",
        type=int,
        default=chain.DAILY_CALL_BUDGET,
        help=f"KRX calls this job may use per KST day (≤ {chain.DAILY_CALL_BUDGET}, the declared budget)",
    )
    parser.add_argument(
        "--dry-run", action="store_true", help="fetch and validate, write nothing to the lake"
    )
    from stockbot_io.manifest import add_gc_arguments

    add_gc_arguments(parser)
    return parser


def state_paths(state_dir: Path) -> tuple[Path, Path, Path]:
    """(call ledger, backfill cursor, refusal marker)."""
    base = state_dir / JOB
    return base / "krx_calls.json", base / "krx_backfill.json", base / "krx_key_refused.json"


def today_kst(now_ns: int) -> date:
    return date.fromisoformat(chain.kst_day(now_ns))


def daily_targets(calendar: Calendar, now_ns: int, catch_up: int, held: Held) -> list[date]:
    """The last ``catch_up`` XKRX sessions before today (KST) the lake does not hold — or holds
    DEGRADED (G2-T4 1: a K200 close or a field missing at the first read is asked again while the
    session is in the catch-up), oldest first."""
    today = today_kst(now_ns)
    start = today - timedelta(days=catch_up * 2 + CALENDAR_SLACK_DAYS)
    sessions = [day for day, _ in calendar(chain.MARKET, start, today - timedelta(days=1))][
        -catch_up:
    ]
    out = []
    for day in sessions:
        stored = held(day.isoformat())
        iso = day.isoformat()
        if iso not in stored or stored[iso]:
            out.append(day)
    return out


class Run:
    """One run's state: what was fetched and not committed yet, by month partition."""

    def __init__(self, log: JobLog, commit: Commit, partition_of: Callable[[str], str]) -> None:
        self.log = log
        self.commit = commit
        self.partition_of = partition_of
        self.pending: dict[str, list[dict[str, Any]]] = {}
        self.pending_sessions: list[str] = []
        self.committed_sessions: list[str] = []

    def add(self, session_iso: str, rows: list[dict[str, Any]]) -> None:
        self.pending.setdefault(self.partition_of(session_iso), []).extend(rows)
        self.pending_sessions.append(session_iso)

    def flush(self) -> int:
        """Commits every pending partition; EXIT_OK or EXIT_WRITE (what was not committed stays fetched-only)."""
        for partition, rows in sorted(self.pending.items()):
            try:
                outcome = self.commit(partition, rows)
            except (RuntimeError, ValueError, OSError) as exc:
                self.log(f"[{JOB}] {partition}: lake refused — {redact(str(exc))}")
                return EXIT_WRITE
            self.log(
                f"[{JOB}] {partition}: rows {len(rows)} · added {outcome.get('added', 0)} · "
                f"generation {outcome.get('generation')} · {'; '.join(outcome.get('notes') or []) or 'no notes'}"
            )
        self.committed_sessions.extend(self.pending_sessions)
        self.pending.clear()
        self.pending_sessions.clear()
        return EXIT_OK


def run(
    args: argparse.Namespace,
    log: JobLog,
    *,
    fetch: Fetch,
    commit: Commit,
    held: Held,
    partition_of: Callable[[str], str],
    calendar: Calendar,
    now_ns: Callable[[], int] = time.time_ns,
    sleep: Callable[[float], None] = time.sleep,
) -> int:
    """The job body over injected I/O (module doc). Returns the exit code."""
    ledger_path, cursor_path, refusal_path = state_paths(Path(args.state_dir))
    refusal = chain.KeyRefusal(refusal_path)
    marker = refusal.present()
    if marker is not None:
        log(
            f"[{JOB}] KRX refused this key before ({marker.get('at')}: {marker.get('message')}) — no call (exit 7)"
        )
        return EXIT_KEY_REFUSED
    if not 1 <= args.daily_budget <= chain.DAILY_CALL_BUDGET:
        log(f"[{JOB}] --daily-budget {args.daily_budget} is outside 1..{chain.DAILY_CALL_BUDGET}")
        return EXIT_USAGE
    ledger = chain.KrxCallLedger(ledger_path, budget=args.daily_budget, now_ns=now_ns)
    log(f"[{JOB}] KRX calls today (KST) {ledger.used_today()}/{ledger.budget} — {ledger_path}")

    cursor: chain.BackfillCursor | None = None
    if args.mode == "daily":
        targets = daily_targets(calendar, now_ns(), args.catch_up, held)
        newest = targets[-1] if targets else None
    else:
        cursor = chain.BackfillCursor.load(cursor_path)
        if cursor is None:
            first = date.fromisoformat(args.start) if args.start else chain.KRX_HISTORY_START
            last = (
                date.fromisoformat(args.end)
                if args.end
                else today_kst(now_ns()) - timedelta(days=1)
            )
            if first < chain.KRX_HISTORY_START or last < first:
                log(
                    f"[{JOB}] backfill range {first}..{last} is outside {chain.KRX_HISTORY_START}.. or reversed"
                )
                return EXIT_USAGE
            cursor = chain.BackfillCursor(
                first_session=first.isoformat(), next_session=last.isoformat()
            )
        if cursor.next_session is None:
            log(f"[{JOB}] backfill done ({cursor.sessions_done} sessions, cursor {cursor_path})")
            return EXIT_OK
        sessions = [day for day, _ in calendar(
            chain.MARKET, date.fromisoformat(cursor.first_session), date.fromisoformat(cursor.next_session)
        )]  # fmt: skip
        pending = cursor.pending(sessions)
        # The backfill takes a held session as done, DEGRADED too (the daily catch-up asks a
        # recent DEGRADED one again; an old one stays as the source answered).
        targets = [day for day in pending if day.isoformat() not in held(day.isoformat())]
        newest = None
        log(
            f"[{JOB}] backfill {cursor.first_session}..{cursor.next_session}: {len(pending)} sessions left, "
            f"{len(pending) - len(targets)} already in the lake"
        )
        if not targets:
            # Every session left is in the lake already: the backfill is done (no call made).
            cursor.next_session = None
            if not args.dry_run:
                cursor.save(cursor_path, now_ns())
            log(f"[{JOB}] backfill done — every session left is in the lake ({cursor_path})")
            return EXIT_OK
    work = Run(log, commit, partition_of)
    census_logged = False
    code = EXIT_OK

    def save_cursor(after: date | None) -> None:
        """The backfill cursor after the committed sessions (newest first: the next one is older)."""
        if cursor is None or args.dry_run:
            return
        cursor.sessions_done += len(work.committed_sessions)
        work.committed_sessions.clear()
        if after is not None:
            older = [day for day in pending if day < after]
            cursor.next_session = older[0].isoformat() if older else None
        cursor.save(cursor_path, now_ns())

    last_done: date | None = None
    for session in targets:
        iso = session.isoformat()
        if ledger.remaining() < chain.CALLS_PER_SESSION:
            log(
                f"[{JOB}] KRX call budget spent for today (KST {chain.kst_day(now_ns())}: "
                f"{ledger.used_today()}/{ledger.budget}) — stopping before {iso}; the next run resumes there"
            )
            code = EXIT_BUDGET
            break
        payloads: list[RawPayload] = []
        try:
            for endpoint in chain.ENDPOINTS:
                ledger.reserve(endpoint)
                payloads.append(fetch(endpoint, {"basDd": iso.replace("-", "")}))
                sleep(args.pause_seconds)
                if endpoint == chain.OPTIONS_ENDPOINT:
                    day = chain.parse_options(payloads[0].body, iso)
                    if day.empty:
                        break
        except KrxAnswerRefused as exc:
            refusal.record(
                endpoint=endpoint, http_status=exc.http_status, detail=exc.detail, now_ns=now_ns()
            )
            log(
                f"[{JOB}] KRX refused {endpoint} for {iso} ({redact(str(exc))}) — key marker written "
                f"({refusal_path}); no retry, no more calls until a person checks the key (KRX terms Art. 11③)"
            )
            code = EXIT_KEY_REFUSED
            break
        except (chain.BudgetSpent, KrxDailyLimitReached) as exc:
            # The job's own budget, or the key's day across every job (G2-T4 2): stop, keep the cursor.
            log(f"[{JOB}] {exc}")
            code = EXIT_BUDGET
            break
        except ProviderError as exc:
            log(f"[{JOB}] KRX call for {iso} failed — {redact(str(exc))} (the next run asks again)")
            code = EXIT_PROVIDER
            break
        except chain.ChainError as exc:
            log(
                f"[{JOB}] {iso}: the answer breaks the row rules — {exc} (stopped here; nothing of {iso} written)"
            )
            code = EXIT_PROVIDER
            break
        if day.empty:
            if args.mode == "daily" and session == newest:
                log(
                    f"[{JOB}] {iso}: KRX has not published the option board yet (0 rows) — the next run asks again"
                )
                code = EXIT_NOT_PUBLISHED
                continue
            log(f"[{JOB}] {iso}: 0 rows for an XKRX session — recorded, passed")
            if cursor is not None:
                cursor.empty_sessions.append(iso)
            last_done = session
            continue
        try:
            underlying, names = chain.parse_k200_close(payloads[1].body, iso)
            rows = chain.chain_rows(day, underlying, payloads, ingested_at_ns=now_ns())
        except chain.ChainError as exc:
            log(
                f"[{JOB}] {iso}: the answer breaks the row rules — {exc} (stopped here; nothing of {iso} written)"
            )
            code = EXIT_PROVIDER
            break
        if args.dry_run and not census_logged:
            for line in chain.census_lines(day, names):
                log(f"[{JOB}] {line}")
            census_logged = True
        for line in day.skipped:
            log(f"[{JOB}] {line}")
        if underlying.value is None:
            log(
                f"[{JOB}] {iso}: 코스피 200 close blank ({underlying.reason}) — rows carry underlying_raw NULL, DEGRADED"
            )
        work.add(iso, rows)
        last_done = session
        month_changes = len(work.pending) > 1
        if month_changes or len(work.pending_sessions) >= max(1, args.commit_days):
            if work.flush() != EXIT_OK:
                return EXIT_WRITE
            save_cursor(last_done)
    if work.flush() != EXIT_OK:
        return EXIT_WRITE
    save_cursor(last_done)
    log(f"[{JOB}] KRX calls today (KST) {ledger.used_today()}/{ledger.budget} after this run")
    return code


# ── the real I/O ──────────────────────────────────────────────────────────────


def load_key(env_file: str) -> str | None:
    """``KRX_OPENAPI_KEY`` only, from the file at its explicit path (the repository's loader); never logged."""
    from stockbot.shared.utils.env_loader import load_env

    settings = load_env(env_file)
    value = settings.get(KEY_NAME) if KEY_NAME in settings else None
    return value or None


def main(argv: list[str] | None = None) -> int:
    args = build_parser().parse_args(argv)
    enter_cwd(args.cwd)
    state_dir = Path(args.state_dir)
    lake_root = Path(args.lake_root)

    def body(log: JobLog) -> int:
        if not Path(args.env_file).is_file():
            log(f"[{JOB}] credential file not found — {args.env_file}")
            return EXIT_USAGE
        key = load_key(args.env_file)
        if not key:
            log(f"[{JOB}] {KEY_NAME} is not in {args.env_file}")
            return EXIT_USAGE
        log(f"[{JOB}] names loaded ['{KEY_NAME}'] mode={args.mode} dry_run={args.dry_run}")
        import httpx
        import stockcore
        from stockbot_io.jobs._open_commit import commit_partition
        from stockbot_io.normalize.sessions import exchange_sessions
        from stockbot_io.providers.kr.krx_daily import DEFAULT_TIMEOUT_S, fetch_block

        client = httpx.Client()

        def fetch(endpoint: str, params: dict[str, str]) -> RawPayload:
            return fetch_block(
                client, key, endpoint, params, timeout_s=DEFAULT_TIMEOUT_S, now_ns=time.time_ns,
                label=f"{endpoint}:{params['basDd']}",
            )  # fmt: skip

        def partition_of(session_iso: str) -> str:
            return stockcore.canonical_partition(
                chain.DATASET, session_iso, market=chain.MARKET, underlying=chain.UNDERLYING, source_id=chain.SOURCE_ID
            )  # fmt: skip

        held_by_partition: dict[str, dict[str, bool]] = {}

        def held(session_iso: str) -> dict[str, bool]:
            """Sessions the month's partition already holds and whether any row of one is DEGRADED —
            one (session, quality) read per month (target selection)."""
            partition = partition_of(session_iso)
            if partition not in held_by_partition:
                keys = stockcore.lake_rows_key_set(
                    str(lake_root), chain.DATASET, partition, ["session_date", "quality"]
                )
                stored: dict[str, bool] = {}
                for session, quality in keys or set():
                    stored[str(session)] = stored.get(str(session), False) or quality == "DEGRADED"
                held_by_partition[partition] = stored
            return held_by_partition[partition]

        def commit(partition: str, rows: list[dict[str, Any]]) -> Mapping[str, Any]:
            outcome = commit_partition(
                lake_root, chain.DATASET, partition, rows, writer_id=WRITER_ID, dry_run=bool(args.dry_run),
                gc_args=args, now_ns=time.time_ns, label=JOB,
            )  # fmt: skip
            return {
                "added": len(outcome.added),
                "generation": outcome.generation,
                "notes": outcome.notes,
            }

        try:
            return run(
                args, log, fetch=fetch, commit=commit, held=held, partition_of=partition_of,
                calendar=exchange_sessions,
            )  # fmt: skip
        finally:
            client.close()

    # One lock for both modes: they share the call ledger and the month partitions.
    return run_job(JOB, state_dir, body, lock_name=f"{JOB}-KR", lock_wait_s=600.0)


if __name__ == "__main__":
    raise SystemExit(main())
