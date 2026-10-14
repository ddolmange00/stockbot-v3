#!/usr/bin/env python3
"""Desk market data + desk observations — one run (the desk's Python collector).

    C:\\stock\\venv-desk\\Scripts\\python.exe scripts\\ops\\data_jobs\\desk_sections.py
        [--env-file env\\trade.env] [--no-market-data]
        [--runtime-state <dir> --shadow-config <file> ...]

What one run does (collection only — the Rust desk projects the screen sections itself,
``stock-host`` ``legacy_import::desk_projection``):

1. ``refresh_desk_market_data`` — every Python desk market-data axis whose cadence lease is
   due (``desk_source_health.sqlite3``) writes its durable file/store under ``data/state``; a
   failed axis is recorded there and never stops step 2. With ``--runtime-state``/``--shadow-config``
   the Rust Shadow runner's held KR symbols (``runtime.sqlite`` opened read-only) are the collection
   targets of ``holding_events`` (KIS stock status); without them ``holding_events`` records
   NOT_CONFIGURED (the Rust holding-event join then shows the held symbols as not collected).
2. ``run_desk_collect`` — publishes the job's own facts (mode, order-gate verdict, resolved roots)
   and the XKRX holiday table as ``observation`` rows of ``data/observe/desk_sections.sqlite``
   (``desk_sections.v2``), rewriting only the rows that changed, and moves the store's heartbeat.

The network axes and the market-data axes ``us_market_brief``, ``kr_market_news``, ``kr_earnings``,
``public_figures``, ``open_gap_forecast`` and ``linked_ideas`` are Rust's (``stock-surface
desk-collect``, lead 6e 2026-10-14); this job runs every 15 minutes for the slower axes it keeps.

The sections whose producer is retired are seeded once from the last legacy export
(``desk_sections_seed.py``).

Exit: 0 = published, or a run is already in progress · 2 = the collection failed (the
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
    EXIT_USAGE,
    JobLog,
    add_common_arguments,
    enter_cwd,
    producer_settings,
    run_job,
)

JOB = "desk_sections"
#: The candidate symbols handed to the market-data axes (``stock_ownership``'s population) — the
#: cap the earnings batch used (the Rust ``kr_earnings`` axis reads the same files with the same 60).
_CANDIDATE_SYMBOLS_CAP = 60


def symbols_from_latest_candidates(
    observe_dir: str | Path, *, market: str = "KR", cap: int = _CANDIDATE_SYMBOLS_CAP
) -> list[str]:
    """The symbols of the latest candidate file (the largest name = the latest date), rank order,
    first occurrence kept, at most ``cap``. No file or an unreadable one = ``[]`` (no network)."""
    from stockbot.shared.utils.atomic_json import read_json_or_none

    try:
        files = sorted(Path(observe_dir).glob(f"{market}_*.json"))
        if not files:
            return []
        doc = read_json_or_none(files[-1])
        if not isinstance(doc, dict):
            return []
        out: list[str] = []
        for candidate in doc.get("candidates") or []:
            symbol = candidate.get("symbol") if isinstance(candidate, dict) else None
            if isinstance(symbol, str) and symbol and symbol not in out:
                out.append(symbol)
        return out[:cap]
    except Exception:
        return []


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog=f"data_jobs/{JOB}.py", description=__doc__.split("\n")[0])
    add_common_arguments(parser)
    parser.add_argument(
        "--no-market-data",
        action="store_true",
        help="skip step 1 (publish only the observations; the durable files stay as they are)",
    )
    parser.add_argument(
        "--runtime-state",
        action="append",
        default=[],
        help="Rust runner state directory (runtime.sqlite, read-only) — paired in order with "
        "--shadow-config",
    )
    parser.add_argument(
        "--shadow-config",
        action="append",
        default=[],
        help="that deployment's shadow_config.v1 (instrument -> KR code)",
    )
    return parser


def main(argv: list[str] | None = None) -> int:
    args = build_parser().parse_args(argv)
    if len(args.runtime_state) != len(args.shadow_config):
        print("--runtime-state and --shadow-config must be given in pairs", file=sys.stderr)
        return EXIT_USAGE
    enter_cwd(args.cwd)
    deployments = tuple(
        (Path(state), (Path(config),))
        for state, config in zip(args.runtime_state, args.shadow_config, strict=True)
    )

    from stockbot.analysis.refresh_desk_market_data import refresh_desk_market_data
    from stockbot.shared.paths import candidates_dir, resolve_observe_dir, resolve_state_dir
    from stockbot.surface.desk_sections.build import run_desk_collect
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
                runtime_deployments=deployments,
            )
            log(
                f"[{JOB}] market data attempted={list(receipt.attempted)} "
                f"failed={sorted(receipt.failures)}"
            )
        store = DeskSectionStore(desk_sections_path(resolve_observe_dir(settings)))
        try:
            published = run_desk_collect(settings, store=store)
        except Exception as exc:
            log(f"[{JOB}] collection failed — {type(exc).__name__}")
            return EXIT_PROVIDER
        log(
            f"[{JOB}] revision={published.revision} changed={list(published.changed)} "
            f"store={store.path}"
        )
        return EXIT_OK

    return run_job(JOB, state_dir, body)


if __name__ == "__main__":
    raise SystemExit(main())
