#!/usr/bin/env python3
"""DAT-0 data-completeness report — one market.

    C:\\stock\\venv-desk\\Scripts\\python.exe scripts\\ops\\data_jobs\\data_completeness.py --market KR|US
        [--runtime-state C:\\stock\\state --shadow-config C:\\stock\\deploy\\shadow_config.json]

Runs ``scripts/run_data_completeness.py`` (read-only over the lake and, with the deployment arguments,
the Rust runner's ``runtime.sqlite``; no network, no LLM) and writes
``<learning>/data_completeness/<M>_<KST date>.json``, which ``stock-surface`` shows on the system data
page (``system_ext.rs`` ``COMPLETENESS_REL``). Since 2026-10-04 the axes are the producers that run —
the scheduled data jobs and the runner (``stockbot.market_data.data_requirements``); the retired legacy
scan candidate files and legacy trade ledger are no longer measured. Without the deployment arguments
the runner axes read as "not measurable", not as empty. Since 2026-10-07 (DAT-14) the report also
measures the active strategy package's declared inputs (``--package``, default
``package_requirements.DEFAULT_PACKAGES``) against the deployed universe, per session.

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
    parser.add_argument("--runtime-state", default=None, help="Rust runner state dir (runtime.sqlite)")
    parser.add_argument("--shadow-config", action="append", default=[], help="runner shadow_config.v1 (repeatable)")
    parser.add_argument(
        "--package", action="append", default=[],
        help="strategy package ID@VERSION or strategy.toml for the package section (repeatable; default = the report's)",
    )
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
        forwarded = ["--market", args.market]
        if args.runtime_state:
            forwarded += ["--runtime-state", args.runtime_state]
        for config in args.shadow_config:
            forwarded += ["--shadow-config", config]
        for package in args.package:
            forwarded += ["--package", package]
        code = int(run(forwarded))
        log(f"[{JOB}] {args.market} exit={code}")
        return code

    return run_job(JOB, Path(args.state_dir), body, lock_name=f"{JOB}-{args.market}")


if __name__ == "__main__":
    raise SystemExit(main())
