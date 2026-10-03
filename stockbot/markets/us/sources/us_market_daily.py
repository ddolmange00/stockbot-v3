"""US market daily collection — the market data the retired US display scan kept as side effects.

STR-25 S4 (2026-10-03) retired the legacy US display scan (``app/us_scan_runner`` →
``strategies/us_scan``): its candidate file had no deciding reader and the desk now shows the
Rust runner's own discovery. Three things that pass wrote were never about candidates, and
other producers read them, so they are collected here on their own, once per completed session:

* the NASDAQ listing files and screener caches (``<US observe>/universe/`` —
  ``nasdaq_universe``, ``us_sector_provider``): the US core screen reads the screener cache for
  sector and market cap;
* the per-date completed-session OHLCV ledger (:class:`UsMarketOhlcvStore`): the US core screen
  and its forward settlement read prices from it;
* the market-internals daily ledger (:class:`UsBreadthDailyLedger`): the session briefs read it.

The rules are the scan's, unchanged: one yfinance bulk of the listing universe; a pass whose
quality coverage (bars whose tail reaches the latest completed session) is below
:data:`HISTORY_MIN_PASS_RATE` is a source outage and persists nothing; a degraded pass (a failed
batch, or coverage below the floor) writes only the latest session, never a deep backfill into
the immutable ledger; the breadth row is the session's first and is never rewritten. Every step
past the bulk is fail-soft against the others: a screener failure does not stop the ledgers.

This module collects; it does not rank, grade or select anything.
"""
from __future__ import annotations

import logging
from collections import Counter
from collections.abc import Callable
from dataclasses import dataclass, field
from datetime import UTC, date, datetime

from stockbot.market_data.us_gates import check_us_bars_quality
from stockbot.markets.us.calendar.us_calendar import UsTradingCalendar
from stockbot.markets.us.sources.nasdaq_universe import NasdaqUniverse
from stockbot.markets.us.sources.us_breadth_provider import (
    UsBreadthDailyLedger,
    UsBreadthProvider,
)
from stockbot.markets.us.sources.us_ohlcv_history_store import UsMarketOhlcvStore
from stockbot.markets.us.sources.us_sector_provider import (
    UsSectorMap,
    UsSectorParseError,
    UsSectorScreenerError,
)
from stockbot.markets.us.sources.yf_bar_provider import BulkBarsResult
from stockbot.markets.us.us_market_clock import latest_completed_session

logger = logging.getLogger(__name__)

#: Single-writer lock of the OHLCV ledger, under the US state root: this job and the manual deep
#: backfill (``scripts/backfill_us_ohlcv_history.py``) take it non-blocking. (The retired scan held
#: ``.us_scan.lock`` for the same purpose.)
OHLCV_WRITER_LOCK = ".us_market_ohlcv.lock"
#: Minimum completed bars for a symbol to count toward quality coverage (the scan's gate).
QUALITY_MIN_BARS = 21
#: Below this share of the universe with a fresh tail, the pass is a source outage: nothing is
#: persisted (2026-08-18: zero failed batches, yet 6,143/6,174 stale — yfinance returning old
#: bars successfully).
HISTORY_MIN_PASS_RATE = 0.5


@dataclass
class UsMarketDailySummary:
    """What one pass did. ``session`` is the latest completed US session it collected."""

    session: date | None = None
    universe_size: int = 0
    bars_returned: int = 0
    bars_empty: int = 0
    failed_batches: int = 0
    quality_passed: int = 0
    degraded: bool = False
    history_counts: dict = field(default_factory=dict)
    breadth_recorded: bool | None = None
    breadth_counts: dict = field(default_factory=dict)
    sectors: int | None = None
    drop_reasons: Counter = field(default_factory=Counter)


def collect_us_market_daily(
    *,
    now: datetime,
    load_universe: Callable[[], NasdaqUniverse],
    fetch_bars: Callable[[list[str]], BulkBarsResult],
    history_store: UsMarketOhlcvStore,
    breadth_ledger: UsBreadthDailyLedger,
    load_sectors: Callable[[], UsSectorMap] | None = None,
    calendar: UsTradingCalendar | None = None,
) -> UsMarketDailySummary:
    """One collection pass for the latest completed US session (``now`` must be tz-aware)."""
    if now.tzinfo is None:
        raise ValueError("now must be timezone-aware")
    calendar = calendar or UsTradingCalendar()
    summary = UsMarketDailySummary()

    if load_sectors is not None:
        try:
            summary.sectors = len(load_sectors().rows)
        except (UsSectorScreenerError, UsSectorParseError, OSError, ValueError) as exc:
            summary.drop_reasons["sector_screener_unavailable"] += 1
            logger.warning("us_market_daily: screener cache not refreshed: %s", exc)

    latest_completed = latest_completed_session(now, calendar)
    if latest_completed is None:
        summary.drop_reasons["no_completed_session_in_window"] += 1
        return summary
    summary.session = latest_completed

    universe = load_universe()
    summary.universe_size = len(universe.symbols)
    if not universe.symbols:
        summary.drop_reasons["empty_universe"] += 1
        return summary

    bulk = fetch_bars([s.yf_symbol for s in universe.symbols])
    summary.bars_returned = bulk.returned
    summary.bars_empty = len(bulk.empty_symbols)
    summary.failed_batches = bulk.failed_batches

    market_panel = {
        sym.symbol: bars
        for sym in universe.symbols
        if (bars := bulk.bars.get(sym.yf_symbol))
    }
    for bars in market_panel.values():
        quality = check_us_bars_quality(
            list(bars), latest_completed=latest_completed, min_bars=QUALITY_MIN_BARS
        )
        if quality.ok:
            summary.quality_passed += 1
    pass_rate = summary.quality_passed / summary.universe_size
    if pass_rate < HISTORY_MIN_PASS_RATE:
        summary.drop_reasons["low_quality_coverage_abort"] += 1
        logger.warning(
            "us_market_daily: quality coverage %.1f%% (%d/%d) below %.1f%% — nothing persisted",
            pass_rate * 100.0, summary.quality_passed, summary.universe_size,
            HISTORY_MIN_PASS_RATE * 100.0,
        )
        return summary

    summary.degraded = bool(bulk.failed_batches)
    try:
        summary.history_counts = history_store.write_through(
            market_panel,
            latest_completed=latest_completed,
            fetched_at=now,
            requested_symbols=summary.universe_size,
            max_backfill_dates=(1 if summary.degraded else None),
        ).as_counts()
    except (OSError, ValueError) as exc:
        summary.drop_reasons["history_store_unavailable"] += 1
        logger.warning("us_market_daily: OHLCV ledger write failed: %s", exc)

    try:
        breadth = UsBreadthProvider(
            latest_completed.strftime("%Y%m%d"),
            bars_by_symbol=market_panel,
            store=history_store,
            computed_at_utc=now.astimezone(UTC).isoformat(),
        )
        snapshot = breadth.get_breadth_internals()
        summary.breadth_counts = breadth.counts()
        if snapshot is None:
            summary.drop_reasons["breadth_unavailable"] += 1
        else:
            summary.breadth_recorded = breadth_ledger.record(
                snapshot, panel_source=breadth.panel_source or ""
            )
    except (AttributeError, OSError, TypeError, ValueError) as exc:
        summary.drop_reasons["breadth_unavailable"] += 1
        logger.warning("us_market_daily: market breadth unavailable: %s", exc)
    return summary


__all__ = [
    "HISTORY_MIN_PASS_RATE",
    "OHLCV_WRITER_LOCK",
    "QUALITY_MIN_BARS",
    "UsMarketDailySummary",
    "collect_us_market_daily",
]
