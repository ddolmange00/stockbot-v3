#!/usr/bin/env python3
"""Desk market data + desk sections — one run (replaces ``surface_refresh``).

    C:\\stock\\venv-desk\\Scripts\\python.exe scripts\\ops\\data_jobs\\desk_sections.py
        [--env-file env\\trade.env] [--no-market-data] [--no-network]

What one run does:

1. ``refresh_desk_market_data`` — unchanged: every desk market-data axis whose cadence lease is
   due (``desk_source_health.sqlite3``), so a run every two minutes calls a provider only when
   its own cadence is due; a failed axis is recorded there and never stops step 2.
2. ``run_desk_sections`` — recomputes the sections the Rust desk reads whose producer is alive
   and rewrites only the rows that changed in ``data/observe/desk_sections.sqlite``
   (``stockbot/surface/desk_sections``). Network axes are fetched only when their TTL is due —
   during their market's session at the axis TTL (60-900 s), outside it every 30 minutes.

What it no longer does: rebuild the 143 MB ``surface_snapshot.json`` and its desk projection
(46 sections, most read by no one since the legacy dashboard retired). The sections whose
producer is retired are seeded once from that last export (``desk_sections_seed.py``).

Exit: 0 = published, or a run is already in progress · 2 = the section build failed (the
market-data axes' own failures are only logged — the desk shows them per source) · 5 = fenced.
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
    producer_settings,
    run_job,
)

JOB = "desk_sections"


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog=f"data_jobs/{JOB}.py", description=__doc__.split("\n")[0])
    add_common_arguments(parser)
    parser.add_argument(
        "--no-market-data",
        action="store_true",
        help="skip step 1 (re-project the sections from what is already on disk)",
    )
    parser.add_argument(
        "--no-network",
        action="store_true",
        help="do not fetch the network axes; their last stored observation is kept",
    )
    return parser


def main(argv: list[str] | None = None) -> int:
    args = build_parser().parse_args(argv)
    enter_cwd(args.cwd)

    from stockbot.analysis.refresh_desk_market_data import refresh_desk_market_data
    from stockbot.markets.kr.sources.kr_earnings_calendar import symbols_from_latest_candidates
    from stockbot.shared.paths import candidates_dir, resolve_observe_dir, resolve_state_dir
    from stockbot.surface.desk_sections.build import run_desk_sections
    from stockbot.surface.desk_sections.store import DeskSectionStore, desk_sections_path

    settings, missing = producer_settings(args.env_file)
    state_dir = resolve_state_dir(settings)

    def body(log: JobLog) -> int:
        if missing:
            log(f"[{JOB}] {missing} — keyless axes only")
        if not args.no_market_data:
            receipt = refresh_desk_market_data(
                settings,
                state_dir=state_dir,
                earnings_symbols=symbols_from_latest_candidates(
                    candidates_dir(resolve_observe_dir(settings))
                ),
                ledger_partition_dir=None,
            )
            log(
                f"[{JOB}] market data attempted={list(receipt.attempted)} "
                f"failed={sorted(receipt.failures)}"
            )
        store = DeskSectionStore(desk_sections_path(resolve_observe_dir(settings)))
        try:
            published = run_desk_sections(
                settings, store=store, allow_network=not args.no_network
            )
        except Exception as exc:
            log(f"[{JOB}] section build failed — {type(exc).__name__}")
            return EXIT_PROVIDER
        log(
            f"[{JOB}] revision={published.revision} changed={list(published.changed)} "
            f"store={store.path}"
        )
        return EXIT_OK

    return run_job(JOB, state_dir, body)


if __name__ == "__main__":
    raise SystemExit(main())
