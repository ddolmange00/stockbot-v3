"""KR daily bars from the canonical lake — the reader that replaced the per-date JSON ledger.

Until 2026-10-04 the KR core screen, its forward settlement, the desk's market internals and the legacy
scan's universe read ``data/state/market_ohlcv_history/KR_<date>.json`` (one ~300 KB file per session,
669 files / 201 MB, written by ``krx_ohlcv_cache``'s backfill CLI and the KIS sweep write-through). The
same fact is in the lake: ``bars/market=KR/tf=D1`` holds every listed name's KRX board print (the board
backfill from 2010-01-04 and the daily ingest, task ``STOCK Ingest D1 KR evening``). This module reads
that lake through ``stockcore.bars_view_panel`` (Rust reads the month partitions and applies each lane's
corporate-action view; only the requested columns reach Python) and keeps the read API the ledger's
consumers used (:meth:`load_cached_trading_days`, :meth:`history_fetch`, :meth:`official_values`,
:meth:`official_cross_section`).

What changed for a consumer, stated rather than hidden:

* **price basis**: the ledger held raw prints and its reader dropped a whole series when two adjacent
  closes were more than a fixed ±31 % apart (``_has_corporate_action_gap``) or when raw and adjusted dates
  mixed. Here each lane is its corporate-action view as of the reading instant (DAT-13,
  ``stock_analysis::price_basis``): back-adjusted where the ledger holds a knowable factor (volume divided
  by the same factor, traded value kept), raw otherwise. :meth:`history_fetch` returns nothing for a
  window that crosses a **cut** of the view — a break nothing explains under the dated KRX limit
  (±15 % before 2015-06-15, ±30 % since), an action without a factor, a basis nobody can tell — so a
  split the ledger explains no longer removes the symbol, and a dividend or small rights issue the
  ledger holds no longer leaves a step in the series.
* **which sessions exist**: a JSON file existed when a writer wrote it. A lake session is *available*
  when a ``coverage:D1:<date>`` marker says it was collected and at least :data:`MIN_ROW_COVERAGE` of the
  reference instrument count had a bar that day (a session holding only the runner's symbols is not a
  board cross-section).
* **official values**: the traded value is the bar's own (``ACC_TRDVAL`` for the KRX board rows; a row a
  source gave without it is NaN, never ``close × volume``). The market cap is the analysis lake's
  reference (``instrument_reference``: KRX ``MKTCAP`` of ``krx_openapi_daily`` as of that date, else the
  value master's) — no longer a cap stored beside each day's bars, so a date the reference collection did
  not reach reads the latest cap known as of it.
* **reading instant**: rows are read as known at ``known_at_ns`` (default: the construction instant).

Network 0, credentials 0, writes 0.
"""
from __future__ import annotations

import math
import time
from bisect import bisect_left, bisect_right
from collections.abc import Iterable
from datetime import date, datetime, timedelta
from pathlib import Path
from typing import Any

from stockbot.shared.contracts.daily_bar import DailyBar, daily_bar_issue_values

MARKET = "KR"
#: A session is a board cross-section when at least this share of the reference count had a bar.
MIN_ROW_COVERAGE = 0.5
#: Calendar days scanned when a caller gives no ``since`` (≈ 375 sessions — the screen's 253-session
#: momentum window and the breadth's 253 with room).
DEFAULT_LOOKBACK_DAYS = 550
#: Without ``reference_symbols``, the reference count is the busiest session of at least this many
#: calendar days before ``end``.
REFERENCE_LOOKBACK_DAYS = 365
#: A ``limit`` the default span does not fill doubles the span up to this many calendar days (the
#: KRX board history starts 2010-01-04).
MAX_LOOKBACK_DAYS = 9_000


def _iso(yyyymmdd: str) -> str:
    return f"{yyyymmdd[:4]}-{yyyymmdd[4:6]}-{yyyymmdd[6:8]}"


def _parse(yyyymmdd: str) -> date:
    return datetime.strptime(yyyymmdd, "%Y%m%d").date()


def _shift(yyyymmdd: str, days: int) -> str:
    return (_parse(yyyymmdd) + timedelta(days=days)).strftime("%Y%m%d")


class KrLakeDailyBars:
    """Read-only KR ``D1`` reader over ``<lake-root>`` (``data/lake/canonical``).

    ``analysis_root`` = the analysis lake (``data/lake/analysis``) the caps are read from (``None`` =
    caps unknown, NaN). ``reference_symbols`` = the instrument count a full session is measured against
    (``None`` = the busiest session of the scanned window).
    """

    def __init__(
        self,
        lake_root: str | Path,
        *,
        analysis_root: str | Path | None = None,
        known_at_ns: int | None = None,
        reference_symbols: int | None = None,
        min_row_coverage: float = MIN_ROW_COVERAGE,
        today: date | None = None,
    ) -> None:
        if not 0 < min_row_coverage <= 1:
            raise ValueError("min_row_coverage must be in (0, 1]")
        self._root = str(lake_root)
        self._analysis = str(analysis_root) if analysis_root is not None else None
        self._known_at_ns = known_at_ns if known_at_ns is not None else time.time_ns()
        self._reference = reference_symbols
        self._coverage = min_row_coverage
        self._today = today
        self._sessions_cache: dict[tuple[str, str], list[str]] = {}
        #: The warmed window ``(start, end)`` and its lanes: symbol → (days, bars, cut days, turnovers).
        self._window: tuple[str, str] | None = None
        self._lanes: dict[str, tuple[list[str], tuple[DailyBar, ...], frozenset[str], tuple[float, ...]]] = {}
        self._caps: dict[str, dict[str, float]] = {}
        #: The span of the last :meth:`load_cached_trading_days` answer — the first bar read warms it
        #: whole (a caller that asked for the sessions reads inside them; one panel read, not one per
        #: request).
        self._scan_span: tuple[str, str] | None = None
        self.lanes_adjusted = 0

    @property
    def lake_root(self) -> str:
        return self._root

    @property
    def known_at_ns(self) -> int:
        return self._known_at_ns

    def _end_default(self) -> str:
        today = self._today or datetime.fromtimestamp(self._known_at_ns / 1e9).date()
        return today.strftime("%Y%m%d")

    def load_cached_trading_days(
        self,
        *,
        limit: int | None = None,
        end_date: str | None = None,
        since: str | None = None,
    ) -> list[str]:
        """Available sessions (``YYYYMMDD``, ascending) in ``[since, end_date]``; ``limit`` = the newest N.

        Available = collected (a ``coverage:D1`` marker) and a board cross-section (bars ≥
        :data:`MIN_ROW_COVERAGE` × reference). Without ``since`` the scan reaches back
        :data:`DEFAULT_LOOKBACK_DAYS` calendar days, doubling (up to :data:`MAX_LOOKBACK_DAYS`) until it
        holds ``limit`` sessions.
        """
        end = end_date or self._end_default()
        if since is not None:
            available = self._available(since, end)
        else:
            span = DEFAULT_LOOKBACK_DAYS
            if limit is not None:
                span = max(span, int(limit * 1.6) + 30)
            while True:
                available = self._available(_shift(end, -span), end)
                if limit is None or len(available) >= limit or span >= MAX_LOOKBACK_DAYS:
                    break
                span = min(span * 2, MAX_LOOKBACK_DAYS)
        if limit is not None:
            available = available[-limit:] if limit > 0 else []
        if available:
            span_days = (available[0], available[-1])
            if self._scan_span is not None:
                span_days = (
                    min(span_days[0], self._scan_span[0]), max(span_days[1], self._scan_span[1])
                )
            self._scan_span = span_days
        return list(available)

    def _available(self, start: str, end: str) -> list[str]:
        import stockcore  # the PyO3 lake reader — absent means the reader cannot run, not "empty"

        if start > end:
            return []
        key = (start, end)
        if key not in self._sessions_cache:
            scan_start = start
            if self._reference is None:
                scan_start = min(start, _shift(end, -REFERENCE_LOOKBACK_DAYS))
            panel = stockcore.bars_daily_panel(
                self._root, MARKET, _iso(scan_start), _iso(end),
                symbols=[], known_at_ns=self._known_at_ns,
            )
            rows: dict[str, int] = panel["session_rows"]
            covered = set(panel["covered"])
            reference = self._reference or max(rows.values(), default=0)
            floor = math.ceil(self._coverage * reference) if reference else 1
            self._sessions_cache[key] = sorted(
                day for day, count in rows.items()
                if day >= start and day in covered and count >= floor
            )
        return self._sessions_cache[key]

    def warm(self, start: str, end: str, symbols: Iterable[str] | None = None) -> None:
        """Read ``[start, end]`` (``YYYYMMDD``) once for ``symbols`` (every instrument when ``None``).

        :meth:`history_fetch` and :meth:`official_values` inside the window are then memory reads; a
        request outside it reads again (the window grows to cover both).
        """
        import stockcore

        if self._window is not None:
            start = min(start, self._window[0])
            end = max(end, self._window[1])
        panel = stockcore.bars_view_panel(
            self._root, MARKET, _iso(start), _iso(end),
            known_at_ns=self._known_at_ns,
            symbols=list(dict.fromkeys(symbols)) if symbols is not None else None,
        )
        lanes: dict[str, tuple[list[str], tuple[DailyBar, ...], frozenset[str], tuple[float, ...]]] = {}
        for symbol, cols in panel["bars"].items():
            bars: list[DailyBar] = []
            turnovers: list[float] = []
            for day, o, h, low, c, v, t in zip(
                cols["days"], cols["open"], cols["high"], cols["low"], cols["close"],
                cols["volume"], cols["turnover"], strict=True,
            ):
                if daily_bar_issue_values(o, h, low, c, float(v)) is not None:
                    continue
                bars.append(DailyBar(date=day, open=o, high=h, low=low, close=c, volume=float(v)))
                turnovers.append(math.nan if t is None else float(t))
            lanes[symbol] = (
                [bar.date for bar in bars], tuple(bars), frozenset(cols["cuts"]), tuple(turnovers)
            )
        self._lanes = lanes
        self._window = (start, end)
        self.lanes_adjusted = int(panel["lanes_adjusted"])

    def _ensure(self, start: str, end: str) -> None:
        if self._window is not None and self._window[0] <= start and end <= self._window[1]:
            return
        if self._scan_span is not None:
            start, end = min(start, self._scan_span[0]), max(end, self._scan_span[1])
        self.warm(start, end)

    def history_fetch(self, start: str, end: str, ticker: str) -> tuple[DailyBar, ...]:
        """``ticker``'s completed bars in ``[start, end]`` oldest first — ``()`` when the window crosses
        a cut of its view (the ``(start, end, ticker) -> tuple[DailyBar]`` contract of the ledger)."""
        self._ensure(start, end)
        lane = self._lanes.get(ticker)
        if lane is None:
            return ()
        days, bars, cuts, _turnovers = lane
        lo, hi = bisect_left(days, start), bisect_right(days, end)
        if cuts and any(day in cuts for day in days[lo + 1:hi]):
            return ()
        return bars[lo:hi]

    def _caps_on(self, day: str) -> dict[str, float]:
        if self._analysis is None:
            return {}
        if day not in self._caps:
            import stockcore

            out = stockcore.analysis_kr_reference(
                self._analysis, _iso(day), known_at_ns=self._known_at_ns
            )
            self._caps[day] = {symbol: float(entry[0]) for symbol, entry in out["caps"].items()}
        return self._caps[day]

    def official_values(self, day: str, ticker: str) -> tuple[float, float]:
        """``(traded value, market cap)`` of ``ticker`` on ``day`` — NaN where unknown."""
        self._ensure(day, day)
        turnover = math.nan
        lane = self._lanes.get(ticker)
        if lane is not None:
            at = bisect_left(lane[0], day)
            if at < len(lane[0]) and lane[0][at] == day:
                turnover = lane[3][at]
        return turnover, self._caps_on(day).get(ticker, math.nan)

    def official_cross_section(self, day: str) -> dict[str, tuple[float, float]]:
        """``{ticker: (traded value, market cap)}`` of every instrument with a bar on ``day``."""
        self._ensure(day, day)
        caps = self._caps_on(day)
        out: dict[str, tuple[float, float]] = {}
        for ticker, (days, _bars, _cuts, turnovers) in self._lanes.items():
            at = bisect_left(days, day)
            if at < len(days) and days[at] == day:
                out[ticker] = (turnovers[at], caps.get(ticker, math.nan))
        return out

    def reference(self, day: str) -> dict[str, Any]:
        """The analysis lake's KR reference as of ``day``: ``{"boards": {board: [symbol]},
        "caps": {symbol: (cap, source, as_of)}}`` (empty without ``analysis_root``)."""
        if self._analysis is None:
            return {"boards": {}, "caps": {}}
        import stockcore

        return stockcore.analysis_kr_reference(
            self._analysis, _iso(day), known_at_ns=self._known_at_ns
        )


__all__ = [
    "DEFAULT_LOOKBACK_DAYS",
    "MARKET",
    "MAX_LOOKBACK_DAYS",
    "MIN_ROW_COVERAGE",
    "REFERENCE_LOOKBACK_DAYS",
    "KrLakeDailyBars",
]
