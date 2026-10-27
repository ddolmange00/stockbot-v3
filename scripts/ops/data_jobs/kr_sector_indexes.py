#!/usr/bin/env python3
"""KR sector indexes — the 46 KIS 업종 indexes of the atlas KR sectors as D1 bars in the canonical lake.

    C:\\stock\\venv-desk\\Scripts\\python.exe scripts\\ops\\data_jobs\\kr_sector_indexes.py
        [--history-sessions N] [--to YYYY-MM-DD] [--env-file env\\trade.env] [--dry-run]

The list is `python/stockbot_io/universe/kr_sector_indexes.v1.json` (owner decision 12, 2026-10-13: "KR = 아틀라스 섹터
→ KRX 업종지수"): a KR name's atlas sector is its `kis_sector_master` middle class, whose code is the KIS 업종 index
code of its own board (KOSPI 00xx, KOSDAQ 10xx). Each index goes through `stockbot_io.jobs.ingest_benchmarks
--reference-index` — the KOSPI benchmark's KIS 업종 일자별지수 path (FHPUP02120000) and commit rules. The runner reads
them through `regime_basis.v1.json` `markets.KR.sector_indexes` (`rust/stock-host/src/composition/derive_sector.rs`).

``--to`` = the newest KR session that closed at least ``--settle-minutes`` ago (the exchange calendar), unless given:
180 by default — the KIS index daily bar right after 15:30 is the value before the closing auction, the 18:30 one the
official close (the KOSPI 10-08 case, 6666.92 vs 6625.93). ``--history-sessions`` = 5 for the daily run (a later
official value is a same-source revision); 300 once for the history the sector context reads (SMA200 · 420 days).

Exit: 0 every index ok (or re-observed) · the first non-zero ingest code otherwise (every index is still tried).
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

JOB = "kr_sector_indexes"
SEOUL = ZoneInfo("Asia/Seoul")


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog=f"data_jobs/{JOB}.py", description=__doc__.split("\n")[0])
    add_common_arguments(parser)
    parser.add_argument("--canonical-root", default="data/lake/canonical")
    parser.add_argument("--state-dir", default="data/state")
    parser.add_argument("--history-sessions", type=int, default=5)
    parser.add_argument("--to", default=None, help="last KR session YYYY-MM-DD (default: newest settled)")
    parser.add_argument("--settle-minutes", type=int, default=180)
    parser.add_argument("--reference-indexes", default=None, help="the index list (default: the committed one)")
    parser.add_argument("--dry-run", action="store_true")
    return parser


def newest_settled_session(now_ns: int, settle_minutes: int, sessions) -> str | None:
    """The newest KR session whose close plus the settle margin is at or before ``now_ns``."""
    today = datetime.fromtimestamp(now_ns / 1e9, UTC).astimezone(SEOUL).date()
    settle_ns = settle_minutes * 60 * 1_000_000_000
    settled = [day for day, close_ns in sessions("KR", today - timedelta(days=14), today) if close_ns + settle_ns <= now_ns]
    return max(settled).isoformat() if settled else None


def main(
    argv: list[str] | None = None, *, ingest=None, sessions=None, now_ns=time.time_ns, sleep=time.sleep
) -> int:
    args = build_parser().parse_args(argv)
    enter_cwd(args.cwd)
    from stockbot_io.universe import (
        DEFAULT_REFERENCE_INDEXES,
        UniverseError,
        load_reference_indexes,
    )

    def body(log: JobLog) -> int:
        try:
            indexes = load_reference_indexes(
                Path(args.reference_indexes) if args.reference_indexes else DEFAULT_REFERENCE_INDEXES
            )
        except (OSError, UniverseError) as exc:
            log(f"[{JOB}] list: {type(exc).__name__}: {exc}")
            return EXIT_USAGE
        to = args.to
        if to is None:
            if sessions is None:
                from stockbot_io.normalize.sessions import exchange_sessions as calendar
            else:
                calendar = sessions
            to = newest_settled_session(now_ns(), args.settle_minutes, calendar)
            if to is None:
                log(f"[{JOB}] no KR session settled in the last 14 days")
                return EXIT_USAGE
        run = ingest
        if run is None:
            from stockbot_io.jobs.ingest_benchmarks import main as run
        log(f"[{JOB}] {len(indexes)} indexes · to {to} · history {args.history_sessions} sessions")
        first_failure = 0
        for index in indexes:
            argv = ["--market", "KR", "--reference-index", index, "--to", to,
                    "--lake-root", args.canonical_root, "--token-cache-dir", args.state_dir,
                    "--history-sessions", str(args.history_sessions)]  # fmt: skip
            if args.reference_indexes:
                argv += ["--reference-indexes", args.reference_indexes]
            if Path(args.env_file).is_file():
                argv += ["--env-file", args.env_file]
            if args.dry_run:
                argv.append("--dry-run")
            # One writer per D1 partition: under the KR daily ingest's lock (`market_d1_lock`).
            code = call_collector_locked(
                log, f"[{JOB}] {index}:", run, argv, state_dir=Path(args.state_dir), market="KR", sleep=sleep
            )
            if code and not first_failure:
                first_failure = code
        return first_failure

    return run_job(JOB, Path(args.state_dir), body, lock_name=JOB, lock_wait_s=0.0)


if __name__ == "__main__":
    raise SystemExit(main())
