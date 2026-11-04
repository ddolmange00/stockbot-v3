#!/usr/bin/env python3
"""Runner input producers (observe-only, trading weight 0) — one phase per scheduled run.

    C:\\stock\\venv-desk\\Scripts\\python.exe scripts\\ops\\data_jobs\\runner_inputs.py --phase <phase>
        [--env-file env\\trade.env] [--hot-demand C:\\stock\\state\\hot_demand.v1.json] [--dry-run]

| phase | collector | names | proposed slot (registration = operator) |
|---|---|---|---|
| ``fomc_schedule`` | ``stockbot_io.jobs.collect_fomc_schedule`` (federalreserve.gov FOMC calendar, one public GET → ``state/macro_releases.sqlite3``) | — | daily 07:05 KST (before ``macro_schedule``) |
| ``macro_schedule`` | ``stockbot_io.jobs.ingest_macro_schedule`` (``state/macro_releases.sqlite3`` read-only → events ``source=macro_releases``) | — | daily 07:15 and 21:15 KST (after the macro calendar collectors) |
| ``disclosures_kr`` | ``stockbot_io.jobs.poll_adverse_disclosures --market KR`` (DART ``list.json`` types I·B, today, every page; hot-demand targets) | ``DART_API_KEY`` * | every 5 min 07:00-19:00 KST weekdays |
| ``disclosures_us`` | ``stockbot_io.jobs.poll_adverse_disclosures --market US`` (SEC submissions per target CIK) | ``SEC_USER_AGENT`` * | every 5 min 18:00-08:00 KST Mon-Sat |
| ``merger_reread_us`` | ``stockbot_io.jobs.poll_adverse_disclosures --market US --us-since <date> --us-near-per-run 0 --reread-kept-cash-out`` (one-off, O-30c: every hot-demand filer's 8-Ks since the date, the 1.01 · 1.02 · 2.01 bodies read once; a kept cash-out without its figure and a kept 1.01 NO_CASH_MERGER read once more) | ``SEC_USER_AGENT`` * | by hand |
| ``sec_filings_us`` | ``stockbot_io.jobs.poll_adverse_disclosures --market US --universe <file>`` (SEC submissions per universe filer, 8-K/10-K/10-Q/4 of the last ``--us-since-days``; the universe-wide record the hot-demand poll never builds) | ``SEC_USER_AGENT`` * | daily 09:30 KST Tue-Sat (after the US evening's filings) |

Credentials: only the names a phase lists, from ``--env-file`` (existing loader) and, when the file does
not carry one, this process's environment (``SEC_USER_AGENT`` is a user environment variable on the desk
PC — `open_data.py`). No value is printed. Each phase holds its own lock; a run still holding it makes the
next one skip (exit 0), never pile up.
"""

from __future__ import annotations

import argparse
import os
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from _common import EXIT_USAGE, JobLog, add_common_arguments, call_collector, enter_cwd, run_job
from open_data import load_names

JOB = "runner_inputs"
#: phase -> (credential names, required)
PHASES: dict[str, tuple[tuple[str, ...], bool]] = {
    "fomc_schedule": ((), False),
    "macro_schedule": ((), False),
    "disclosures_kr": (("DART_API_KEY",), True),
    "disclosures_us": (("SEC_USER_AGENT",), True),
    "sec_filings_us": (("SEC_USER_AGENT",), True),
    "merger_reread_us": (("SEC_USER_AGENT",), True),
}


def collector_argv(phase: str, args: argparse.Namespace) -> list[str]:
    if phase == "fomc_schedule":
        argv = ["--ledger", str(Path(args.state_dir) / "macro_releases.sqlite3")]
    elif phase == "macro_schedule":
        argv = ["--ledger", str(Path(args.state_dir) / "macro_releases.sqlite3"),
                "--lake-root", args.canonical_root]  # fmt: skip
    elif phase == "merger_reread_us":
        # O-30c one-off: the hot-demand filers' 8-Ks since --us-since, every one (no rotation) — the poll reads
        # each 1.01 · 1.02 · 2.01 it has no kept reading of (one SEC document a filing, the poll's pacing), and
        # a payload that gains a reading is committed as the event's next revision.
        if not args.hot_demand:
            raise ValueError(f"{phase} needs --hot-demand (the runner's hot_demand.v1.json)")
        argv = ["--market", "US"]
        for path in args.hot_demand:
            argv += ["--hot-demand", path]
        argv += ["--us-since", args.us_since, "--us-near-per-run", "0", "--lake-root", args.canonical_root,
                 "--symbol-master", args.canonical_root, "--state-dir", args.state_dir,
                 "--reread-kept-cash-out"]  # fmt: skip
    elif phase == "sec_filings_us":
        if not args.universe:
            raise ValueError(f"{phase} needs --universe (a stockbot_universe.v1 US file)")
        argv = ["--market", "US"]
        for path in args.universe:
            argv += ["--universe", path]
        argv += ["--us-since-days", str(args.us_since_days), "--lake-root", args.canonical_root,
                 "--symbol-master", args.canonical_root, "--state-dir", args.state_dir]  # fmt: skip
    else:
        if not args.hot_demand:
            raise ValueError(f"{phase} needs --hot-demand (the runner's hot_demand.v1.json)")
        argv = ["--market", "KR" if phase == "disclosures_kr" else "US"]
        for path in args.hot_demand:
            argv += ["--hot-demand", path]
        argv += ["--lake-root", args.canonical_root, "--symbol-master", args.canonical_root,
                 "--state-dir", args.state_dir]  # fmt: skip
    argv.append("--dry-run" if args.dry_run else "--commit")
    return argv


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog=f"data_jobs/{JOB}.py", description=__doc__.split("\n")[0])
    add_common_arguments(parser)
    parser.add_argument("--phase", required=True, choices=sorted(PHASES))
    parser.add_argument("--canonical-root", default="data/lake/canonical")
    parser.add_argument("--state-dir", default="data/state")
    parser.add_argument("--hot-demand", action="append", default=[])
    parser.add_argument("--universe", action="append", default=[],
                        help="sec_filings_us: stockbot_universe.v1 US file, or a versions folder (the version valid today)")
    parser.add_argument("--us-since-days", type=int, default=100,
                        help="sec_filings_us: window in days (SB-54: the runner's 100-day no-news window)")
    parser.add_argument("--us-since", default="2026-01-01",
                        help="merger_reread_us: filings on or after this date (YYYY-MM-DD)")
    parser.add_argument("--dry-run", action="store_true")
    return parser


def main(argv: list[str] | None = None, *, collector=None) -> int:
    args = build_parser().parse_args(argv)
    enter_cwd(args.cwd)
    names, required = PHASES[args.phase]

    def body(log: JobLog) -> int:
        env_file = args.env_file if Path(args.env_file).is_file() else None
        environ, from_file, from_process = load_names(env_file, names, os.environ)
        log(f"[{JOB}] {args.phase}: names from file {from_file} · from process {from_process}")
        if required and not all(environ.get(n) for n in names):
            log(f"[{JOB}] {args.phase}: required name missing — {', '.join(names)}")
            return EXIT_USAGE
        run = collector
        if run is None:
            if args.phase == "fomc_schedule":
                from stockbot_io.jobs.collect_fomc_schedule import main as run
            elif args.phase == "macro_schedule":
                from stockbot_io.jobs.ingest_macro_schedule import main as run
            else:
                from stockbot_io.jobs.poll_adverse_disclosures import main as run
        kwargs = {} if args.phase in {"fomc_schedule", "macro_schedule"} else {"environ": environ}
        return call_collector(log, f"[{JOB}] {args.phase}:", run, collector_argv(args.phase, args), **kwargs)

    # O-30c: the one-off re-read holds the 300 s US poll's own lock — two SEC pacers at once would pass SEC's
    # 10 requests a second; while it runs the poll's launches are logged skips.
    lock = "disclosures_us" if args.phase == "merger_reread_us" else args.phase
    return run_job(JOB, Path(args.state_dir), body, lock_name=f"{JOB}-{lock}", lock_wait_s=0.0)


if __name__ == "__main__":
    raise SystemExit(main())
