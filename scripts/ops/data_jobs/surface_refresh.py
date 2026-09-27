#!/usr/bin/env python3
"""Desk market data + surface snapshot — one run (replaces the worker's ``desk-surface-enrichment``).

    C:\\stock\\venv-desk\\Scripts\\python.exe scripts\\ops\\data_jobs\\surface_refresh.py
        [--env-file env\\trade.env] [--no-market-data] [--no-network] [--archive-market-brief]

What one run does (the analysis worker did the same every 60 s until the cutover stopped it):

1. ``refresh_desk_market_data`` — every desk market-data axis whose cadence lease is due
   (official macro calendar · VIX term structure · macro predictions and reactions · US market
   brief data · KR market news · watchlist news · KR earnings calendar · holding events · KR macro
   calendar · KR market context (KOSPI/KOSDAQ index history) · stock ownership · public figures
   and their reactions · open-gap forecast · linked ideas). The cadences live in the durable
   ``desk_source_health.sqlite3`` lease store, so a run every two minutes calls a provider only
   when its own cadence is due; a failed axis is recorded there and never stops the export.
2. ``export_surface_snapshot`` — rebuilds ``data/observe/surface_snapshot.json`` (and the desk
   projection) from the durable stores, yielding when a live legacy runner still owns it.

Not done here (other owners): the session-report archive ``data/state/market_briefs`` (market
briefs — off unless ``--archive-market-brief``), the desk quote poll ``quote_poll.json`` (marks),
LLM digests. ``holding_events`` is refreshed but its earnings-day agenda is not written into the
legacy counterfactual ledger: after the cutover that ledger has no reader.

Exit: 0 = exported, or yielded to a live writer, or a run is already in progress · 2 = the export
failed (the market-data axes' own failures are only logged — the desk shows them per source) ·
5 = fenced.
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

JOB = "surface_refresh"


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog=f"data_jobs/{JOB}.py", description=__doc__.split("\n")[0])
    add_common_arguments(parser)
    parser.add_argument(
        "--no-market-data",
        action="store_true",
        help="skip step 1 (re-project the snapshot from what is already on disk)",
    )
    parser.add_argument(
        "--no-network",
        action="store_true",
        help="export without the network enrichment of the snapshot sections",
    )
    parser.add_argument(
        "--archive-market-brief",
        action="store_true",
        help="also append the session report to data/state/market_briefs (owned by the brief "
        "producer; off by default)",
    )
    return parser


def main(argv: list[str] | None = None) -> int:
    args = build_parser().parse_args(argv)
    enter_cwd(args.cwd)

    from stockbot.analysis.refresh_desk_market_data import refresh_desk_market_data
    from stockbot.markets.kr.sources.kr_earnings_calendar import symbols_from_latest_candidates
    from stockbot.shared.paths import candidates_dir, resolve_observe_dir, resolve_state_dir
    from stockbot.surface.surface_export import SurfaceWriterActiveError, export_surface_snapshot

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
        try:
            path = export_surface_snapshot(
                settings,
                allow_network_enrichment=not args.no_network,
                archive_market_brief=args.archive_market_brief,
                require_inactive_writer=True,
            )
        except SurfaceWriterActiveError as exc:
            log(f"[{JOB}] yield — {exc}")
            return EXIT_OK
        except Exception as exc:
            log(f"[{JOB}] export failed — {type(exc).__name__}")
            return EXIT_PROVIDER
        log(f"[{JOB}] exported {path}")
        return EXIT_OK

    return run_job(JOB, state_dir, body)


if __name__ == "__main__":
    raise SystemExit(main())
