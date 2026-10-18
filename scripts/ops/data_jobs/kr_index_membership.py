#!/usr/bin/env python3
"""KR index membership — the day's KOSPI200 / KOSDAQ150 constituents from the KIS public stock masters' index flags.

    C:\\stock\\venv-desk\\Scripts\\python.exe scripts\\ops\\data_jobs\\kr_index_membership.py
        [--canonical-root data\\lake\\canonical] [--symbol-master data\\lake\\canonical] [--dry-run]

One run of ``stockbot_io.jobs.collect_kr_index_membership`` (lead 2026-10-18): both master zips once (keyless,
``new.real.download.dws.co.kr``), the ``KOSPI200섹터업종`` / ``KOSDAQ150지수여부`` flags parsed byte-exact, one snapshot
committed to lake ``relations`` ``source=kis_master_index/period=<year>`` (row ``period`` = the snapshot's KST date). A
same-day re-run with the same bytes is a no-op. Readers take the newest snapshot received at or before their decision
time (``stockbot_io.kr_index_membership.load_index_membership``) — the company-analysis KR coverage set does.

It replaces the KRX index-site collector (``index.krx.co.kr``, removed 2026-10-18 — robots ``Disallow: /`` and KRX's
notice barring reproduction without consent). The paper contest list stays the stored 2026-09-21 one.

Slot (registration = operator): daily 18:30 KST, after the KRX close. Exit: the collector's (0 ok / no-op, 2 source or
layout, 3 lake). No credentials.
"""

from __future__ import annotations

import argparse
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from _common import JobLog, add_common_arguments, call_collector, enter_cwd, run_job

JOB = "kr_index_membership"


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog=f"data_jobs/{JOB}.py", description=__doc__.split("\n")[0])
    add_common_arguments(parser, env_file=False)
    parser.add_argument("--canonical-root", default="data/lake/canonical")
    parser.add_argument("--symbol-master", default="data/lake/canonical")
    parser.add_argument("--state-dir", default="data/state")
    parser.add_argument("--dry-run", action="store_true")
    return parser


def main(argv: list[str] | None = None, *, collect=None) -> int:
    args = build_parser().parse_args(argv)
    enter_cwd(args.cwd)

    def body(log: JobLog) -> int:
        run = collect
        if run is None:
            from stockbot_io.jobs.collect_kr_index_membership import main as run
        argv = ["--canonical-root", args.canonical_root, "--symbol-master", args.symbol_master,
                "--dry-run" if args.dry_run else "--commit"]  # fmt: skip
        return call_collector(log, f"[{JOB}]", run, argv)

    return run_job(JOB, Path(args.state_dir), body, lock_name=JOB, lock_wait_s=0.0)


if __name__ == "__main__":
    raise SystemExit(main())
