"""US daily bars from the canonical lake — the reader that replaced the per-date JSON ledger.

Until 2026-10-04 the US core screen, its forward settlement and the session briefs' market
internals read ``data/us/state/us_market_ohlcv_history/US_<date>.json`` (one ~400 KB JSON file per
session, 2,533 files / 1.04 GB, written from a yfinance bulk by ``us_market_daily``). The same fact
— every US listing's completed daily bar — has been in the lake since the atlas backfill
(``scripts/ops/backfill_us_daily.py``, task ``STOCK Ingest D1 US atlas``: ~6,100 symbols, KIS
``HHDFS76240000`` exchange prints, ``bars/market=US/tf=D1/period=YYYY-MM``). This module reads that
lake instead, through ``stockcore.bars_daily_panel`` (Rust reads the month partitions; only the
requested columns reach Python), and keeps the read API the ledger's consumers used
(:meth:`load_cached_trading_days`, :meth:`bar_series`, :meth:`close_series`).

What changed for a consumer, stated rather than hidden:

* **price basis**: the lake's daily ingest stores exchange prints (``MODP=0``, raw). The JSON ledger
  stored yfinance ``auto_adjust`` prices adjusted as of each file's fetch. A split is therefore a
  price jump here; the consumers' own guards already treat it as one (the screen's
  ``has_corporate_action_jump`` |log return| ≥ 0.4 omits the window, the settlement quarantines
  large signed returns). A dividend is no longer folded into the series. History older than the
  KIS rows is the migrated ledger (``source_id`` = :data:`MIGRATED_SOURCE`, adjusted, see
  ``scripts/ops/migrate_us_ledgers.py``), so a long window can cross one basis seam per symbol —
  :meth:`price_basis_of` names the basis of every source.
* **which sessions exist**: a JSON file existed when a yfinance pass wrote it. A lake session is
  *available* when a ``coverage:D1:<date>`` marker says it was collected **and** at least
  :data:`MIN_ROW_COVERAGE` of the reference instrument count had a bar that day (the ledger's own
  floor — a session the atlas did not collect yet, holding only the runner's 135 symbols, is not a
  market cross-section).
* **reading instant**: rows are read as known at ``known_at_ns`` (default: every committed row);
  of the revisions of one bar the highest known one.

Network 0, credentials 0, writes 0.
"""
from __future__ import annotations

import math
import time
from collections.abc import Iterable, Mapping
from datetime import date, datetime, timedelta
from pathlib import Path
from typing import Any

from stockbot.markets.us.calendar.us_calendar import UsTradingCalendar
from stockbot.shared.contracts.bar_integrity import (
    PRICE_BASIS_ADJUSTED,
    PRICE_BASIS_UNKNOWN,
)
from stockbot.shared.contracts.daily_bar import DailyBar, daily_bar_issue_values

MARKET = "US"
#: The KIS exchange-print source of the daily ingest and the atlas backfill.
KIS_SOURCE = "kis_overseas_dailyprice"
#: The legacy chart series ``stock-migrate`` imported (provider-adjusted, ``adjusted: true`` only).
LEGACY_CHART_SOURCE = "kis_us_daily_history"
#: The yfinance ledger history the one-shot migration put in front of the KIS rows.
MIGRATED_SOURCE = "yfinance_adjusted_history"
#: Raw exchange prints (``bar_integrity`` has no constant for it; the vocabulary is the lake's).
PRICE_BASIS_RAW = "raw"
SOURCE_BASIS: Mapping[str, str] = {
    KIS_SOURCE: PRICE_BASIS_RAW,
    LEGACY_CHART_SOURCE: PRICE_BASIS_ADJUSTED,
    MIGRATED_SOURCE: PRICE_BASIS_ADJUSTED,
}
#: A session is a cross-section when at least this share of the reference count had a bar — the
#: JSON ledger's ``MIN_ROW_COVERAGE`` (a sparse pass was not allowed to occupy a date).
MIN_ROW_COVERAGE = 0.5
#: Calendar days scanned when a caller gives no ``since`` (≈ 380 sessions — the screen's 253-session
#: momentum window and the breadth's 253 with room).
DEFAULT_LOOKBACK_DAYS = 550
#: Without a ``reference_symbols``, the reference count is the busiest session of at least this many
#: calendar days before ``end`` — a short window would measure a sparse day against itself, and if the
#: atlas stopped for weeks every day of a month-long window would hold only the runner's symbols.
REFERENCE_LOOKBACK_DAYS = 365


def _iso(yyyymmdd: str) -> str:
    return f"{yyyymmdd[:4]}-{yyyymmdd[4:6]}-{yyyymmdd[6:8]}"


def _parse(yyyymmdd: str) -> date:
    return datetime.strptime(yyyymmdd, "%Y%m%d").date()


class UsLakeDailyBars:
    """Read-only US ``D1`` reader over ``<lake-root>`` (``data/lake/canonical``).

    ``reference_symbols`` = the instrument count a full session is measured against (the caller's
    universe size); ``None`` = the busiest session of the scanned window (at least the last
    :data:`REFERENCE_LOOKBACK_DAYS` calendar days).
    """

    def __init__(
        self,
        lake_root: str | Path,
        *,
        calendar: UsTradingCalendar | None = None,
        known_at_ns: int | None = None,
        reference_symbols: int | None = None,
        min_row_coverage: float = MIN_ROW_COVERAGE,
        today: date | None = None,
    ) -> None:
        if not 0 < min_row_coverage <= 1:
            raise ValueError("min_row_coverage must be in (0, 1]")
        self._root = str(lake_root)
        self._calendar = calendar or UsTradingCalendar()
        self._known_at_ns = known_at_ns
        self._reference = reference_symbols
        self._coverage = min_row_coverage
        self._today = today
        self._sessions_cache: dict[tuple[str, str], list[str]] = {}

    @property
    def lake_root(self) -> str:
        return self._root

    @staticmethod
    def price_basis_of(source_id: str) -> str:
        """The price basis of a lake source (``unknown`` for a source this reader does not know)."""
        return SOURCE_BASIS.get(source_id, PRICE_BASIS_UNKNOWN)

    def _panel(self, start: str, end: str, symbols: list[str] | None) -> dict[str, Any]:
        import stockcore  # the PyO3 lake reader — absent means the reader cannot run, not "empty"

        return stockcore.bars_daily_panel(
            self._root,
            MARKET,
            _iso(start),
            _iso(end),
            symbols=symbols,
            known_at_ns=self._known_at_ns,
        )

    def _end_default(self) -> str:
        today = self._today or datetime.fromtimestamp(time.time()).date()
        return today.strftime("%Y%m%d")

    def load_cached_trading_days(
        self,
        *,
        limit: int | None = None,
        end_date: str | None = None,
        since: str | None = None,
    ) -> list[str]:
        """Available sessions (``YYYYMMDD``, ascending) in ``[since, end_date]``.

        Available = an exchange trading day, collected (a ``coverage:D1`` marker) and a
        cross-section (bars ≥ :data:`MIN_ROW_COVERAGE` × reference). ``limit`` = the newest N.
        """
        end = end_date or self._end_default()
        start = since or (_parse(end) - timedelta(days=DEFAULT_LOOKBACK_DAYS)).strftime("%Y%m%d")
        if start > end:
            return []
        key = (start, end)
        if key not in self._sessions_cache:
            scan_start = start
            if self._reference is None:
                floor_start = (_parse(end) - timedelta(days=REFERENCE_LOOKBACK_DAYS)).strftime("%Y%m%d")
                scan_start = min(start, floor_start)
            panel = self._panel(scan_start, end, [])
            rows: dict[str, int] = panel["session_rows"]
            covered = set(panel["covered"])
            reference = self._reference or max(rows.values(), default=0)
            floor = math.ceil(self._coverage * reference) if reference else 1
            trading = {
                d.strftime("%Y%m%d")
                for d in self._calendar.trading_days_between(_parse(start), _parse(end))
            }
            self._sessions_cache[key] = sorted(
                day
                for day, count in rows.items()
                if day >= start and day in trading and day in covered and count >= floor
            )
        available = self._sessions_cache[key]
        if limit is not None:
            available = available[-limit:] if limit > 0 else []
        return list(available)

    def bar_series(
        self,
        symbols: Iterable[str],
        *,
        start: str | None = None,
        end: str | None = None,
    ) -> dict[str, tuple[DailyBar, ...]]:
        """``{symbol: (DailyBar, …)}`` oldest → newest for ``[start, end]`` (``YYYYMMDD``).

        A requested symbol without a bar is an empty tuple (observed 0, not dropped). A bar that
        breaks the ``DailyBar`` contract (``daily_bar_issue_values``) is left out, as the ledger's
        reader left a broken row out.
        """
        wanted = list(dict.fromkeys(symbols))
        if not wanted:
            return {}
        end_key = end or self._end_default()
        start_key = start or (_parse(end_key) - timedelta(days=DEFAULT_LOOKBACK_DAYS)).strftime(
            "%Y%m%d"
        )
        out: dict[str, list[DailyBar]] = {symbol: [] for symbol in wanted}
        if start_key > end_key:
            return dict.fromkeys(wanted, ())
        panel = self._panel(start_key, end_key, wanted)
        for symbol, cols in panel["bars"].items():
            bars = out.get(symbol)
            if bars is None:
                continue
            for day, o, h, low, c, v in zip(
                cols["days"], cols["open"], cols["high"], cols["low"], cols["close"], cols["volume"],
                strict=True,
            ):
                if daily_bar_issue_values(o, h, low, c, float(v)) is not None:
                    continue
                bars.append(DailyBar(date=day, open=o, high=h, low=low, close=c, volume=float(v)))
        return {symbol: tuple(rows) for symbol, rows in out.items()}

    def close_series(
        self,
        symbols: Iterable[str],
        *,
        start: str | None = None,
        end: str | None = None,
    ) -> dict[str, tuple[tuple[str, float], ...]]:
        """``{symbol: ((YYYYMMDD, close), …)}`` — :meth:`bar_series` projected to closes."""
        return {
            symbol: tuple((bar.date, bar.close) for bar in bars)
            for symbol, bars in self.bar_series(symbols, start=start, end=end).items()
        }


__all__ = [
    "DEFAULT_LOOKBACK_DAYS",
    "KIS_SOURCE",
    "LEGACY_CHART_SOURCE",
    "MIGRATED_SOURCE",
    "MIN_ROW_COVERAGE",
    "PRICE_BASIS_RAW",
    "REFERENCE_LOOKBACK_DAYS",
    "SOURCE_BASIS",
    "UsLakeDailyBars",
]
