#!/usr/bin/env python3
"""One-shot: copy the retired-producer sections from the last legacy export into the desk store.

    C:\\stock\\venv-desk\\Scripts\\python.exe scripts\\ops\\data_jobs\\desk_sections_seed.py
        [--snapshot data\\observe\\surface_snapshot.json]

Run once before the first ``desk_sections`` run (``stockbot/surface/desk_sections/seed.py``).
Reads the export read-only, slice by slice (never parsed whole); writes only
``data/observe/desk_sections.sqlite``. Running it again re-copies the same rows (no change when
the export is unchanged). Not a scheduled job.

Exit: 0 = seeded · 1 = the export is missing or not the legacy layout · 3 = the store write failed.
"""
from __future__ import annotations

import argparse
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from _common import (
    EXIT_OK,
    EXIT_USAGE,
    EXIT_WRITE,
    JobLog,
    add_common_arguments,
    enter_cwd,
    run_job,
)

JOB = "desk_sections_seed"


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(prog=f"data_jobs/{JOB}.py", description=__doc__.split("\n")[0])
    add_common_arguments(parser, env_file=False)
    parser.add_argument(
        "--snapshot",
        default=None,
        help="legacy export to read (default: <observe>/surface_snapshot.json)",
    )
    args = parser.parse_args(argv)
    enter_cwd(args.cwd)

    from stockbot.shared.paths import DATA_OBSERVE_DIR, DATA_STATE_DIR, surface_snapshot_path
    from stockbot.surface.desk_sections.seed import SeedError, seed_from_snapshot
    from stockbot.surface.desk_sections.store import DeskSectionStore, desk_sections_path

    snapshot = Path(args.snapshot) if args.snapshot else surface_snapshot_path(DATA_OBSERVE_DIR)
    store = DeskSectionStore(desk_sections_path(DATA_OBSERVE_DIR))

    def body(log: JobLog) -> int:
        try:
            receipt = seed_from_snapshot(snapshot, store)
        except SeedError as exc:
            log(f"[{JOB}] refused — {exc}")
            return EXIT_USAGE
        except OSError as exc:
            log(f"[{JOB}] store write failed — {type(exc).__name__}: {exc}")
            return EXIT_WRITE
        log(f"[{JOB}] revision={receipt.revision} changed={list(receipt.changed)} store={store.path}")
        return EXIT_OK

    return run_job(JOB, Path(DATA_STATE_DIR), body)


if __name__ == "__main__":
    raise SystemExit(main())
