#!/usr/bin/env python3
"""DAT-0 data-completeness report — one market (the worker's ``desk-eod-batches`` KR/US slots).

    C:\\stock\\venv-desk\\Scripts\\python.exe scripts\\ops\\data_jobs\\data_completeness.py --market KR|US

Runs ``scripts/run_data_completeness.py`` (read-only over files already on disk, no network, no
LLM) and writes ``<learning>/data_completeness/<M>_<KST date>.json``, which ``stock-surface``
shows on the system data page (``system_ext.rs`` ``COMPLETENESS_REL``). Its inputs are the legacy
scan candidate files and the legacy counterfactual ledger: after the cutover the report keeps
measuring them honestly — the KR scan export is retired (see the README "Monday cutover" data-job
table), so KR candidate-file axes read as missing rather than going stale unseen.

Exit: 0 = written (gaps in the data are the report's content, not a failure) · 2 = the report
failed · 5 = fenced.
"""
from __future__ import annotations

import argparse
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from _common import (
    REPO,
    JobLog,
    add_common_arguments,
    enter_cwd,
    run_job,
)

JOB = "data_completeness"


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog=f"data_jobs/{JOB}.py", description=__doc__.split("\n")[0])
    add_common_arguments(parser, env_file=False)
    parser.add_argument("--market", required=True, choices=("KR", "US"))
    parser.add_argument("--state-dir", default="data/state", help="logs · lock")
    return parser


def main(argv: list[str] | None = None, *, report=None) -> int:
    args = build_parser().parse_args(argv)
    enter_cwd(args.cwd)

    def body(log: JobLog) -> int:
        run = report
        if run is None:
            import importlib.util

            spec = importlib.util.spec_from_file_location(
                "run_data_completeness", REPO / "scripts" / "run_data_completeness.py"
            )
            assert spec is not None and spec.loader is not None
            module = importlib.util.module_from_spec(spec)
            spec.loader.exec_module(module)
            run = module.main
        code = int(run(["--market", args.market]))
        log(f"[{JOB}] {args.market} exit={code}")
        return code

    return run_job(JOB, Path(args.state_dir), body, lock_name=f"{JOB}-{args.market}")


if __name__ == "__main__":
    raise SystemExit(main())
