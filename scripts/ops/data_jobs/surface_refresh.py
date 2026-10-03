#!/usr/bin/env python3
"""RETIRED 2026-10-04 — replaced by ``desk_sections.py``.

This job rebuilt the legacy 143 MB ``data/observe/surface_snapshot.json`` (46 sections, through
``stockbot.surface.surface_export`` and the legacy trading graph it imports) every two minutes
(working set ≈1.5 GB). The Rust desk now reads ``data/observe/desk_sections.sqlite``, written
by ``desk_sections.py`` (the same market-data step, then only the sections the desk reads,
rewritten only when changed). The scheduled task ``STOCK Data surface_refresh`` is removed; this
file stays as a refusal so a stale task or a manual call does not resurrect the export.

Exit: 1 (usage) always, with the replacement named in the job log.
"""
from __future__ import annotations

import argparse
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from _common import EXIT_USAGE, JobLog, add_common_arguments, enter_cwd

JOB = "surface_refresh"


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(prog=f"data_jobs/{JOB}.py", description=__doc__.split("\n")[0])
    add_common_arguments(parser)
    parser.add_argument("--no-market-data", action="store_true", help=argparse.SUPPRESS)
    parser.add_argument("--no-network", action="store_true", help=argparse.SUPPRESS)
    parser.add_argument("--archive-market-brief", action="store_true", help=argparse.SUPPRESS)
    args = parser.parse_args(argv)
    enter_cwd(args.cwd)

    from stockbot.shared.paths import DATA_STATE_DIR

    JobLog(Path(DATA_STATE_DIR), JOB)(
        f"[{JOB}] retired — run scripts/ops/data_jobs/desk_sections.py (desk_sections.sqlite)"
    )
    return EXIT_USAGE


if __name__ == "__main__":
    raise SystemExit(main())
