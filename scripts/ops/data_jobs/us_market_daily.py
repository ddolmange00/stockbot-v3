#!/usr/bin/env python3
"""US market daily data — the NASDAQ screener cache and the US market internals in the lake.

    C:\\stock\\venv-desk\\Scripts\\python.exe scripts\\ops\\data_jobs\\us_market_daily.py
        [--env-file env\\trade.env] [--catch-up 5] [--dry-run]

Replaces the side effects of the retired US display scan (STR-25 S4) —
``stockbot.markets.us.sources.us_market_daily``:

* ``<US observe>/universe/nasdaq_screener.json`` (US core screen · atlas · analysis universe: sector,
  market cap) — same-day cached;
* lake ``features`` ``MKT:US`` ``us_breadth_<field>`` (session briefs' US market internals), derived
  from the lake's US ``D1`` for every recent completed session the atlas already collected
  (``STOCK Ingest D1 US atlas``, 07:15 KST). Each run recomputes the catch-up window and writes a
  session again (next patch version) only when its value changed — the 07:15 pass reads the last
  session during after-hours, the 20:20 KST final pass (``STOCK Ingest D1 US final``) commits the
  final bars as revisions, so a run after it restates the morning's provisional breadth.

Since 2026-10-04 it writes no per-date JSON (``us_market_ohlcv_history/US_<date>.json`` and
``us_breadth_daily.json`` are frozen; their history went to the lake through
``scripts/ops/migrate_us_ledgers.py``) and calls no yfinance — the US daily bars are the lake's.
Public source only (NASDAQ screener), no credential, no account. Nothing changed = nothing written
(~1.2 s of Rust kernel per recomputed session), so the task may fire repeatedly; it must run after
the atlas ingest to find the session collected, and again after the final pass to restate it.

Exit: 0 = done or nothing due · 3 = the lake refused (read/commit) · 5 = fenced.
"""
from __future__ import annotations

import argparse
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from _common import (
    EXIT_OK,
    EXIT_WRITE,
    JobLog,
    add_common_arguments,
    enter_cwd,
    producer_settings,
    run_job,
)

JOB = "us_market_daily"


def _us_reference_default() -> str:
    from stockbot.markets.us.sources.us_open_reference import US_REFERENCE

    return US_REFERENCE


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog=f"data_jobs/{JOB}.py", description=__doc__.split("\n")[0])
    add_common_arguments(parser)
    parser.add_argument("--bars-root", default="data/lake/canonical", help="lake canonical root (US D1)")
    parser.add_argument("--features-root", default="data/lake/features", help="lake features root")
    parser.add_argument("--catch-up", type=int, default=None, help="recent completed sessions re-checked")
    parser.add_argument("--dry-run", action="store_true", help="derive and merge, commit nothing")
    parser.add_argument(
        "--us-reference", choices=("nasdaq", "open"), default=_us_reference_default(),
        help="sector cache: nasdaq = fetch the NASDAQ screener (terms C6 forbid it) · open = read the day's "
        "us_open_reference.json the analysis_universe job writes, no call (T4.12). Default = "
        "us_open_reference.US_REFERENCE (the switch commit flips it)",
    )
    return parser


def main(argv: list[str] | None = None, *, now=None, load_sectors=None) -> int:
    args = build_parser().parse_args(argv)
    enter_cwd(args.cwd)

    from stockbot.markets.us.calendar.us_calendar import UsTradingCalendar
    from stockbot.markets.us.sources.us_market_daily import (
        CATCH_UP_SESSIONS,
        collect_us_market_daily,
    )
    from stockbot.shared.paths import resolve_state_dir
    from stockbot.shared.us_paths import US_DATA_OBSERVE_DIR
    from stockbot.shared.utils.time_utils import market_trading_date, utc_now

    settings, _missing = producer_settings(args.env_file)

    def body(log: JobLog) -> int:
        moment = now or utc_now()
        observe_root = Path(settings.get("US_DATA_OBSERVE_DIR") or US_DATA_OBSERVE_DIR)
        universe_dir = observe_root / "universe"
        # The screener cache is keyed by the US trading date (the retired scan's rule).
        stamp = market_trading_date("US", moment).replace("-", "")
        sectors = load_sectors
        if sectors is None and args.us_reference == "open":

            def sectors():
                from stockbot.markets.us.sources.us_open_reference import load_open_us_sectors

                return load_open_us_sectors(universe_dir, today_yyyymmdd=stamp)

        elif sectors is None:

            def sectors():
                from stockbot.markets.us.sources.us_sector_provider import load_us_sectors

                return load_us_sectors(cache_dir=universe_dir, today_yyyymmdd=stamp)

        try:
            summary = collect_us_market_daily(
                now=moment,
                bars_root=Path(args.bars_root),
                features_root=Path(args.features_root),
                load_sectors=sectors,
                calendar=UsTradingCalendar(),
                catch_up=args.catch_up if args.catch_up is not None else CATCH_UP_SESSIONS,
                dry_run=args.dry_run,
            )
        except (RuntimeError, ValueError, OSError) as exc:
            log(f"[{JOB}] lake 실패 {type(exc).__name__}: {str(exc)[:300]}")
            return EXIT_WRITE
        log(
            f"[{JOB}] session={summary.session} sectors={summary.sectors} "
            f"available={summary.available} already={summary.already} "
            f"computed={summary.computed} restated={summary.restated} unchanged={summary.unchanged} "
            f"rows_added={summary.rows_added} "
            f"generations={summary.generations} dry_run={args.dry_run} "
            f"drops={dict(summary.drop_reasons)}"
        )
        for note in summary.notes[:20]:
            log(f"[{JOB}]   {note}")
        if len(summary.notes) > 20:
            log(f"[{JOB}]   … {len(summary.notes) - 20} more")
        return EXIT_OK

    return run_job(JOB, resolve_state_dir(settings), body)


if __name__ == "__main__":
    raise SystemExit(main())
