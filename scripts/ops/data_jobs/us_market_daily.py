#!/usr/bin/env python3
"""US market daily data — listing/screener caches, the OHLCV ledger and the breadth ledger.

    C:\\stock\\venv-desk\\Scripts\\python.exe scripts\\ops\\data_jobs\\us_market_daily.py
        [--env-file env\\trade.env] [--force]

Replaces the side effects of the retired US display scan (``us_scan`` job, STR-25 S4,
2026-10-03): the candidate file is gone (the desk shows the Rust runner's discovery), the data
other producers read is collected here — ``stockbot.markets.us.sources.us_market_daily``:

* ``<US observe>/universe/`` NASDAQ listing files + ``nasdaq_screener.json`` (US core screen:
  sector, market cap);
* ``<US state>/us_market_ohlcv_history/US_<date>.json`` (US core screen prices and its forward
  settlement);
* ``<US state>/us_breadth_daily.json`` (session briefs' US market internals).

Public sources only (NASDAQ symbol directory, NASDAQ screener, yfinance) — no credential, no
account. A pass is due when the latest completed US session is missing from either ledger;
otherwise it exits at once, so the task may fire as often as the old 15-minute trigger.
``--force`` runs the pass regardless (the ledgers stay append-only either way).

Exit: 0 = collected or nothing due · 2 = the bulk/coverage failed (nothing persisted) · 5 = fenced.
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

JOB = "us_market_daily"
#: yfinance history per symbol: the ledger's first run backfills this deep (the scan's period).
YF_PERIOD = "2y"
YF_BATCH = 200


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog=f"data_jobs/{JOB}.py", description=__doc__.split("\n")[0])
    add_common_arguments(parser)
    parser.add_argument("--force", action="store_true", help="collect even if the session is recorded")
    return parser


def main(argv: list[str] | None = None, *, collect=None, now=None) -> int:
    args = build_parser().parse_args(argv)
    enter_cwd(args.cwd)

    from stockbot.markets.us.calendar.us_calendar import UsTradingCalendar
    from stockbot.markets.us.sources.us_breadth_provider import UsBreadthDailyLedger
    from stockbot.markets.us.sources.us_market_daily import OHLCV_WRITER_LOCK
    from stockbot.markets.us.sources.us_ohlcv_history_store import UsMarketOhlcvStore
    from stockbot.markets.us.us_market_clock import latest_completed_session
    from stockbot.shared.paths import (
        resolve_state_dir,
        us_breadth_daily_path,
        us_market_ohlcv_cache_dir,
    )
    from stockbot.shared.us_paths import US_DATA_OBSERVE_DIR, US_DATA_STATE_DIR
    from stockbot.shared.utils.file_lock import try_lock_exclusive
    from stockbot.shared.utils.time_utils import market_trading_date, utc_now

    settings, _missing = producer_settings(args.env_file)

    def body(log: JobLog) -> int:
        moment = now or utc_now()
        calendar = UsTradingCalendar()
        observe_root = Path(settings.get("US_DATA_OBSERVE_DIR") or US_DATA_OBSERVE_DIR)
        state_root = Path(settings.get("US_DATA_STATE_DIR") or US_DATA_STATE_DIR)
        store = UsMarketOhlcvStore(us_market_ohlcv_cache_dir(state_root), calendar=calendar)
        ledger = UsBreadthDailyLedger(us_breadth_daily_path(state_root))
        session = latest_completed_session(moment, calendar)
        if session is None:
            log(f"[{JOB}] no completed US session in the lookback window")
            return EXIT_OK
        if not args.force:
            key = session.strftime("%Y%m%d")
            have_bars = key in set(store.load_cached_trading_days(since=key))
            have_breadth = key in ledger.load()
            if have_bars and have_breadth:
                log(f"[{JOB}] {session} already collected")
                return EXIT_OK
        run = collect
        if run is None:
            from stockbot.markets.us.sources.us_market_daily import (
                collect_us_market_daily as run,
            )
        universe_dir = observe_root / "universe"
        # The listing/screener caches are keyed by the US trading date (the scan's rule).
        stamp = market_trading_date("US", moment).replace("-", "")

        def load_universe():
            from stockbot.markets.us.sources.nasdaq_universe import (
                UsUniverseParams,
                load_nasdaq_universe,
            )

            return load_nasdaq_universe(
                UsUniverseParams(), cache_dir=universe_dir, today_yyyymmdd=stamp
            )

        def fetch_bars(yf_symbols):
            from stockbot.markets.us.sources.yf_bar_provider import fetch_yf_daily_bars_bulk

            return fetch_yf_daily_bars_bulk(yf_symbols, period=YF_PERIOD, batch_size=YF_BATCH)

        def load_sectors():
            from stockbot.markets.us.sources.us_sector_provider import load_us_sectors

            return load_us_sectors(cache_dir=universe_dir, today_yyyymmdd=stamp)

        state_root.mkdir(parents=True, exist_ok=True)
        with (state_root / OHLCV_WRITER_LOCK).open("a+") as handle:
            if not try_lock_exclusive(handle, nonblocking=True):
                log(f"[{JOB}] the OHLCV ledger writer lock is held (a backfill?) — skip")
                return EXIT_OK
            log(f"[{JOB}] collect {session}")
            summary = run(
                now=moment,
                load_universe=load_universe,
                fetch_bars=fetch_bars,
                history_store=store,
                breadth_ledger=ledger,
                load_sectors=load_sectors,
                calendar=calendar,
            )
        log(
            f"[{JOB}] session={summary.session} universe={summary.universe_size} "
            f"bars={summary.bars_returned} empty={summary.bars_empty} "
            f"failed_batches={summary.failed_batches} quality={summary.quality_passed} "
            f"degraded={summary.degraded} history={summary.history_counts} "
            f"breadth_recorded={summary.breadth_recorded} sectors={summary.sectors} "
            f"drops={dict(summary.drop_reasons)}"
        )
        if summary.drop_reasons.get("low_quality_coverage_abort") or summary.drop_reasons.get(
            "empty_universe"
        ):
            return EXIT_PROVIDER
        return EXIT_OK

    return run_job(JOB, resolve_state_dir(settings), body)


if __name__ == "__main__":
    raise SystemExit(main())
