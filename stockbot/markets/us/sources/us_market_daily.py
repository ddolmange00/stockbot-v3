"""US market daily collection — what the retired US display scan kept as side effects, on the lake.

STR-25 S4 (2026-10-03) retired the legacy US display scan; this job kept what other producers read.
Since 2026-10-04 (``plan/DAT.md``, per-date JSON ledgers → lake) it no longer downloads a yfinance
bulk or writes per-date JSON:

* the NASDAQ screener cache (``<US observe>/universe/nasdaq_screener.json`` — ``us_sector_provider``,
  one document, same-day cached): the US core screen, the atlas and the analysis universe read it for
  sector and market cap;
* the daily OHLCV the core screen and its settlement read is the lake's US ``D1``
  (``STOCK Ingest D1 US atlas``: ~6,100 symbols of KIS exchange prints) — read through
  :class:`~stockbot.markets.us.sources.us_lake_daily.UsLakeDailyBars`, nothing to collect here;
* the market internals the session briefs read are derived from that lake into ``features``
  ``MKT:US`` (``stockbot_io.derive.us_breadth``, ``us_breadth_<field>``) for every recent completed
  session the lake already holds as a cross-section and the features do not hold yet.

A session the atlas has not collected yet is **not** computed (the lake's ``D1`` would hold only the
runner's 135 symbols that day — a "market breadth" of 135 names is not the fact); the next run picks
it up. Every computed row is append-only (first receipt wins in the features merge).

This module collects and derives; it does not rank, grade or select anything.
"""
from __future__ import annotations

import logging
from collections import Counter
from collections.abc import Callable, Sequence
from dataclasses import dataclass, field
from datetime import UTC, date, datetime, timedelta
from pathlib import Path
from types import SimpleNamespace
from typing import Any
from zoneinfo import ZoneInfo

from stockbot.markets.us.calendar.us_calendar import UsTradingCalendar
from stockbot.markets.us.sources.us_lake_daily import UsLakeDailyBars
from stockbot.markets.us.sources.us_sector_provider import (
    UsSectorMap,
    UsSectorParseError,
    UsSectorScreenerError,
)
from stockbot.markets.us.us_market_clock import latest_completed_session
from stockbot.strategies.us_core_screen import CORPORATE_ACTION_LOG_RETURN_LIMIT

logger = logging.getLogger(__name__)

#: Recent completed sessions re-checked each run (a session the atlas collected late is computed by
#: the next run; older gaps are a backfill, ``scripts/ops/migrate_us_ledgers.py --breadth-since``).
CATCH_UP_SESSIONS = 5
#: Trading-day axis of one breadth reading: the longest window (52 weeks = 252) + the prior session.
BREADTH_AXIS_SESSIONS = 253
WRITER_ID = "stockbot.us_market_daily"
FEATURES_DATASET = "features"
#: The feature whose presence says "this session's breadth is already in the lake".
MARKER_FIELD = "member_count"
_NY = ZoneInfo("America/New_York")


@dataclass
class UsMarketDailySummary:
    """What one pass did."""

    session: date | None = None
    sectors: int | None = None
    available: list[str] = field(default_factory=list)
    already: list[str] = field(default_factory=list)
    computed: dict[str, dict[str, Any]] = field(default_factory=dict)
    rows_added: int = 0
    generations: dict[str, int] = field(default_factory=dict)
    notes: list[str] = field(default_factory=list)
    drop_reasons: Counter = field(default_factory=Counter)


def _features_partitions(sessions: Sequence[date]) -> list[str]:
    import stockcore

    months = sorted({datetime(d.year, d.month, 1, tzinfo=UTC) for d in sessions})
    return [
        stockcore.market_features_partition("US", int(month.timestamp()) * 1_000_000_000)
        for month in months
    ]


def recorded_sessions(features_root: Path, sessions: Sequence[date], version: str) -> set[str]:
    """Sessions (``YYYYMMDD``) whose ``us_breadth_member_count`` row of ``version`` is committed."""
    import stockcore
    from stockbot_io.derive.us_breadth import feature_id

    wanted = feature_id(MARKER_FIELD)
    out: set[str] = set()
    for partition in _features_partitions(sessions):
        current = stockcore.lake_current_generation(str(features_root), FEATURES_DATASET, partition)
        if current is None:
            continue
        read = stockcore.lake_read_features(str(features_root), partition)
        if read["quarantined"] or read["generation"] != current:
            raise RuntimeError(f"{partition}: 격리된 파일이 있거나 읽는 사이 generation 이 바뀌었다")
        for row in read["rows"]:
            if row["feature_id"] == wanted and row["feature_version"] == version:
                at = datetime.fromtimestamp(row["ts_ns"] / 1e9, UTC)
                out.add(at.astimezone(_NY).strftime("%Y%m%d"))
    return out


def collect_us_market_daily(
    *,
    now: datetime,
    bars_root: Path,
    features_root: Path,
    load_sectors: Callable[[], UsSectorMap] | None = None,
    calendar: UsTradingCalendar | None = None,
    catch_up: int = CATCH_UP_SESSIONS,
    dry_run: bool = False,
) -> UsMarketDailySummary:
    """One pass at ``now`` (tz-aware): screener cache, then breadth for the due sessions."""
    if now.tzinfo is None:
        raise ValueError("now must be timezone-aware")
    from stockbot_io.derive.us_breadth import FEATURE_VERSION, derive_rows
    from stockbot_io.jobs._open_commit import commit_partition

    calendar = calendar or UsTradingCalendar()
    summary = UsMarketDailySummary()
    now_ns = int(now.timestamp() * 1_000_000_000)

    if load_sectors is not None:
        try:
            summary.sectors = len(load_sectors().rows)
        except (UsSectorScreenerError, UsSectorParseError, OSError, ValueError) as exc:
            summary.drop_reasons["sector_screener_unavailable"] += 1
            logger.warning("us_market_daily: screener cache not refreshed: %s", exc)

    latest = latest_completed_session(now, calendar)
    if latest is None:
        summary.drop_reasons["no_completed_session_in_window"] += 1
        return summary
    summary.session = latest
    history = calendar.trading_days_between(latest - timedelta(days=420), latest)
    recent = history[-max(catch_up, 1):]
    reader = UsLakeDailyBars(bars_root, calendar=calendar, known_at_ns=now_ns, today=latest)
    available = set(
        reader.load_cached_trading_days(
            since=recent[0].strftime("%Y%m%d"), end_date=latest.strftime("%Y%m%d")
        )
    )
    summary.available = sorted(available)
    done = recorded_sessions(features_root, recent, FEATURE_VERSION)
    summary.already = sorted(done & {d.strftime("%Y%m%d") for d in recent})
    groups: dict[str, list[dict[str, Any]]] = {}
    import stockcore

    for day in recent:
        key = day.strftime("%Y%m%d")
        if key in done:
            continue
        if key not in available:
            summary.notes.append(f"{day}: lake US D1 이 아직 시장 단면이 아니다(아틀라스 미수집) — 다음 실행")
            continue
        index = history.index(day)
        axis = [d.isoformat() for d in history[max(0, index + 1 - BREADTH_AXIS_SESSIONS) : index + 1]]
        report, counts = derive_rows(
            bars_root, axis, now_ns, ca_log_return_limit=CORPORATE_ACTION_LOG_RETURN_LIMIT
        )
        summary.computed[key] = {**counts, "rows": len(report.rows), "axis": len(axis)}
        summary.notes.extend(report.skipped)
        for row in report.rows:
            partition = stockcore.market_features_partition("US", row["ts_ns"])
            groups.setdefault(partition, []).append(row)
    gc_args = SimpleNamespace(
        no_gc=False, gc_grace_hours=None, pin_registry=None, pin_evidence=None,
        pin_binding_sha256=None, pin_authority_db=None,
    )
    for partition, rows in sorted(groups.items()):
        outcome = commit_partition(
            features_root,
            FEATURES_DATASET,
            partition,
            rows,
            writer_id=WRITER_ID,
            dry_run=dry_run,
            gc_args=gc_args,
            now_ns=lambda: int(datetime.now(UTC).timestamp() * 1_000_000_000),
            label="us_market_daily",
        )
        summary.rows_added += len(outcome.added)
        summary.notes.extend(outcome.notes)
        if outcome.generation is not None:
            summary.generations[partition] = outcome.generation
    return summary


__all__ = [
    "BREADTH_AXIS_SESSIONS",
    "CATCH_UP_SESSIONS",
    "UsMarketDailySummary",
    "collect_us_market_daily",
    "recorded_sessions",
]
