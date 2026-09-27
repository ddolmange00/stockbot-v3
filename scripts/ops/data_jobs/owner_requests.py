#!/usr/bin/env python3
"""Owner requests — one settlement of ``data/observe/owner_requests.json`` (the worker's slot).

    C:\\stock\\venv-desk\\Scripts\\python.exe scripts\\ops\\data_jobs\\owner_requests.py [--no-notify]

The owner-request channel lists what only a person can do (re-collect the KRX MDC short-balance
CSV, confirm the AAII / SPDR terms). ``stock-surface`` reads the ledger as ``owner_requests``
(``/api/v1/safety`` ``owner_requests``). The analysis worker settled it every minute; this job
runs the worker's own settlement (``_refresh_owner_requests`` and its three producers — read
already-persisted verdicts only, no network, no order) once, so the ledger keeps moving after the
worker stops. A new ACTION/URGENT request is sent once to Telegram when the digest credential file
is configured (the worker's ``build_owner_request_notifier``), unless ``--no-notify``.

The short-balance CSV inbox itself (``data/inbox/krx_mdc/short_balance``) is drained by the flows
producer, not here.

Exit: 0 = settled (or a run is in progress) · 2 = the ledger could not be written · 5 = fenced.
"""
from __future__ import annotations

import argparse
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from _common import (
    EXIT_OK,
    EXIT_PROVIDER,
    JobLog,
    add_common_arguments,
    enter_cwd,
    load_worker_slots,
    producer_settings,
    run_job,
)

JOB = "owner_requests"


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog=f"data_jobs/{JOB}.py", description=__doc__.split("\n")[0])
    add_common_arguments(parser)
    parser.add_argument("--no-notify", action="store_true", help="settle without Telegram")
    return parser


def main(argv: list[str] | None = None) -> int:
    args = build_parser().parse_args(argv)
    enter_cwd(args.cwd)
    worker = load_worker_slots()
    # The producers read two collection gates (AAII/SPDR) from the credential file; they get the
    # producer view of it, never the trading names the worker's own loader would have kept.
    settings, _missing = producer_settings(args.env_file)
    worker._surface_settings = lambda: settings
    state_dir, _observe_dir, _ledger_dir = worker.worker_dirs()

    def body(log: JobLog) -> int:
        worker._owner_request_notifier = (
            None if args.no_notify else worker.build_owner_request_notifier()
        )
        settled = worker._refresh_owner_requests(force=True)
        log(f"[{JOB}] settled={settled}")
        return EXIT_OK if settled else EXIT_PROVIDER

    return run_job(JOB, Path(state_dir), body)


if __name__ == "__main__":
    raise SystemExit(main())
