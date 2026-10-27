#!/usr/bin/env python3
"""US reference ETFs — QQQ and the eleven sector SPDRs as D1 bars in the canonical lake, observe-only.

    C:\\stock\\venv-desk\\Scripts\\python.exe scripts\\ops\\data_jobs\\reference_etfs.py
        [--history-sessions N] [--to YYYY-MM-DD] [--env-file env\\trade.env] [--dry-run]

The list is `python/stockbot_io/universe/us_reference_etfs.v1.json` (docs/research/2026-10-05-us-regime-design.md
2-1: QQQ as the candidate regime basis next to SPY, the sector SPDRs as observed sector context). Each ETF goes
through `stockbot_io.jobs.ingest_benchmarks --reference-etf` — the same KIS overseas daily path and commit rules as
SPY. No runner rule reads these bars until the owner approves the sector-to-basis table: collection only.

``--to`` = the newest US session that closed at least ``--settle-minutes`` ago (the exchange calendar), unless
given. ``--history-sessions`` = 5 for the daily run; 260 once for the history the §3-4 labeller (SMA200) needs.

Exit: 0 every ETF ok (or re-observed) · the first non-zero ingest code otherwise (every ETF is still tried).
Credentials: ``KIS_QUOTE_*`` only, from ``--env-file``.
"""

from __future__ import annotations

import argparse
import sys
import time
from datetime import UTC, datetime, timedelta
from pathlib import Path
from zoneinfo import ZoneInfo

sys.path.insert(0, str(Path(__file__).resolve().parent))

from _common import (
    EXIT_USAGE,
    JobLog,
    add_common_arguments,
    call_collector_locked,
    enter_cwd,
    run_job,
)

JOB = "reference_etfs"
NEW_YORK = ZoneInfo("America/New_York")


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog=f"data_jobs/{JOB}.py", description=__doc__.split("\n")[0])
    add_common_arguments(parser)
    parser.add_argument("--canonical-root", default="data/lake/canonical")
    parser.add_argument("--state-dir", default="data/state")
    parser.add_argument("--history-sessions", type=int, default=5)
    parser.add_argument("--to", default=None, help="last US session YYYY-MM-DD (default: newest closed)")
    parser.add_argument("--settle-minutes", type=int, default=60)
    parser.add_argument("--reference-etfs", default=None, help="the ETF list (default: the committed one)")
    parser.add_argument("--dry-run", action="store_true")
    return parser


def newest_closed_session(now_ns: int, settle_minutes: int, sessions) -> str | None:
    """The newest US session whose close plus the settle margin is at or before ``now_ns``."""
    today = datetime.fromtimestamp(now_ns / 1e9, UTC).astimezone(NEW_YORK).date()
    settle_ns = settle_minutes * 60 * 1_000_000_000
    closed = [day for day, close_ns in sessions("US", today - timedelta(days=14), today) if close_ns + settle_ns <= now_ns]
    return max(closed).isoformat() if closed else None


def main(
    argv: list[str] | None = None, *, ingest=None, sessions=None, now_ns=time.time_ns, sleep=time.sleep
) -> int:
    args = build_parser().parse_args(argv)
    enter_cwd(args.cwd)
    from stockbot_io.universe import DEFAULT_REFERENCE_ETFS, UniverseError, load_reference_etfs

    def body(log: JobLog) -> int:
        try:
            etfs = load_reference_etfs(Path(args.reference_etfs) if args.reference_etfs else DEFAULT_REFERENCE_ETFS)
        except (OSError, UniverseError) as exc:
            log(f"[{JOB}] list: {type(exc).__name__}: {exc}")
            return EXIT_USAGE
        to = args.to
        if to is None:
            if sessions is None:
                from stockbot_io.normalize.sessions import exchange_sessions as calendar
            else:
                calendar = sessions
            to = newest_closed_session(now_ns(), args.settle_minutes, calendar)
            if to is None:
                log(f"[{JOB}] no US session closed in the last 14 days")
                return EXIT_USAGE
        run = ingest
        if run is None:
            from stockbot_io.jobs.ingest_benchmarks import main as run
        log(f"[{JOB}] {len(etfs)} ETFs · to {to} · history {args.history_sessions} sessions")
        first_failure = 0
        for symbol in etfs:
            argv = ["--market", "US", "--reference-etf", symbol, "--to", to,
                    "--lake-root", args.canonical_root, "--token-cache-dir", args.state_dir,
                    "--history-sessions", str(args.history_sessions)]  # fmt: skip
            if args.reference_etfs:
                argv += ["--reference-etfs", args.reference_etfs]
            if Path(args.env_file).is_file():
                argv += ["--env-file", args.env_file]
            if args.dry_run:
                argv.append("--dry-run")
            # One writer per D1 partition: under the US daily ingest's lock (`market_d1_lock`).
            code = call_collector_locked(
                log, f"[{JOB}] {symbol}:", run, argv, state_dir=Path(args.state_dir), market="US", sleep=sleep
            )
            if code and not first_failure:
                first_failure = code
        return first_failure

    return run_job(JOB, Path(args.state_dir), body, lock_name=JOB, lock_wait_s=0.0)


if __name__ == "__main__":
    raise SystemExit(main())
