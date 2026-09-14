"""Bulk daily bars via yfinance — full-universe breadth feed (U3b).

Replaces per-symbol KIS pagination (``fetch_us_daily_bars_paged``, retired) FOR THE SCAN PATH.
yfinance's multi-ticker ``download`` returns thousands of symbols' daily history in a handful of
batched calls — the US analogue of KR's per-session bulk snapshot (``_by_ticker``): call count =
number of batches, NOT number of symbols, so the KIS rate-limit that capped the scan at ~150
deep symbols no longer binds. Each ticker's frame is adapted to the shared ``DailyBar``.

Discipline:
  - auto_adjust=True → split/dividend-adjusted OHLC (no separate Adj Close); consistent price
    scale across history (un-adjusted bars would fabricate gaps at split dates).
  - Ascending, YYYYMMDD dates. The partial today-bar hazard is the CONSUMER's duty — us_gates
    performs the look-ahead cut against ``latest_completed`` — so this adapter passes every row
    through with its honest date and never guesses completeness (DailyBar contract).
  - yfinance is an UNOFFICIAL Yahoo scraper (owner-approved 2026-07-13 for the SCAN only, never a
    live-order dependency): batched with bounded retry on empty results, and silent per-symbol
    drops are surfaced (requested vs returned diff) rather than hidden as absent-neutral.

The ``download`` callable is injected (default = yfinance) so tests run fully offline.
"""
from __future__ import annotations

import logging
import time
from collections.abc import Callable
from dataclasses import dataclass

from stockbot.shared.contracts.daily_bar import DailyBar, daily_bar_issue_values

logger = logging.getLogger(__name__)

_OHLCV = ("Open", "High", "Low", "Close", "Volume")


@dataclass(frozen=True)
class BulkBarsResult:
    """Bulk fetch outcome + observability (no silent drops)."""

    bars: dict[str, tuple[DailyBar, ...]]   # yf_symbol → ascending bars (only non-empty symbols)
    requested: int
    returned: int
    empty_symbols: tuple[str, ...]          # requested but yielded no usable bar
    failed_batches: int                     # batches that stayed empty after all retries


def _default_download(batch: list[str], *, period: str, timeout: float):
    import yfinance as yf  # lazy — importing this module must not require yfinance/network

    return yf.download(
        batch,
        period=period,
        interval="1d",
        auto_adjust=True,
        progress=False,
        threads=True,
        group_by="ticker",
        timeout=timeout,
    )


def _adapt_ticker_frame(frame) -> tuple[DailyBar, ...]:
    """One ticker's OHLCV DataFrame → ascending DailyBar tuple. Rows with any non-finite or
    non-positive OHLC are dropped here (NaN from a missing session); the quality gate re-checks."""
    if frame is None or getattr(frame, "empty", True):
        return ()
    cols = set(frame.columns)
    if not {"Open", "High", "Low", "Close", "Volume"}.issubset(cols):
        return ()
    bars: list[DailyBar] = []
    for idx, row in frame.iterrows():
        try:
            o, h, low, c, v = (float(row[k]) for k in _OHLCV)
        except (TypeError, ValueError):
            continue
        issue = daily_bar_issue_values(o, h, low, c, v)
        if issue is not None:
            logger.warning("yf daily bar %s rejected: %s", idx.strftime("%Y%m%d"), issue)
            continue
        bars.append(
            DailyBar(date=idx.strftime("%Y%m%d"), open=o, high=h, low=low, close=c, volume=v)
        )
    bars.sort(key=lambda b: b.date)  # yfinance is ascending already; enforce the contract
    return tuple(bars)


def _extract_frames(df, batch: list[str]) -> dict[str, tuple[DailyBar, ...]]:
    """Split a (possibly multi-ticker) download result into per-symbol DailyBar tuples."""
    out: dict[str, tuple[DailyBar, ...]] = {}
    if df is None or getattr(df, "empty", True):
        return out
    columns = df.columns
    is_multi = getattr(columns, "nlevels", 1) > 1
    if not is_multi and len(batch) != 1:
        # a flat (single-level) frame is only well-formed for a 1-symbol batch. Assigning
        # it to every symbol of an N>1 batch would fan ONE ticker's bars out to ALL of them
        # (phantom momentum/RVOL candidates). Unexpected shape for N>1 → surface, don't guess.
        logger.warning("yf flat frame for a %d-symbol batch — unexpected shape, dropping batch", len(batch))
        return out
    for sym in batch:
        try:
            frame = df[sym] if is_multi else df
        except KeyError:
            continue
        bars = _adapt_ticker_frame(frame)
        if bars:
            out[sym] = bars
    return out


def fetch_yf_daily_bars_bulk(
    yf_symbols: list[str],
    *,
    period: str = "2y",
    batch_size: int = 200,
    timeout: float = 30.0,
    max_retries: int = 2,
    retry_sleep: float = 3.0,
    inter_batch_sleep: float = 0.0,
    download: Callable | None = None,
    sleep: Callable[[float], None] = time.sleep,
) -> BulkBarsResult:
    """Fetch daily bars for every symbol, batched. Returns per-symbol ascending DailyBars +
    the drop observability. ``period`` is sized so >=252 completed bars are available for the
    12-1 momentum window (2y ≈ 500 sessions) even with recent-listing shortfalls.

    A batch that comes back empty is retried up to ``max_retries`` (transient Yahoo throttle);
    if it never fills, its symbols land in ``empty_symbols`` and ``failed_batches`` increments —
    honest partial coverage, never a silent zero."""
    dl = download or _default_download
    unique = list(dict.fromkeys(s for s in yf_symbols if s))  # order-preserving dedupe
    bars: dict[str, tuple[DailyBar, ...]] = {}
    failed_batches = 0

    for start in range(0, len(unique), batch_size):
        batch = unique[start : start + batch_size]
        got: dict[str, tuple[DailyBar, ...]] = {}
        remaining = list(batch)
        for attempt in range(max_retries + 1):
            try:
                df = dl(remaining, period=period, timeout=timeout)
            except Exception as exc:  # unofficial scraper; never abort the whole scan
                logger.warning(
                    "yf batch [%d:%d] attempt %d error (%d unresolved): %s",
                    start, start + len(batch), attempt, len(remaining), exc,
                )
                df = None
            got.update(_extract_frames(df, remaining))
            remaining = [symbol for symbol in remaining if symbol not in got]
            if not remaining:
                break
            if attempt < max_retries:
                sleep(retry_sleep)
        if remaining:
            failed_batches += 1
            logger.warning(
                "yf batch [%d:%d] incomplete after retries (%d/%d unresolved)",
                start, start + len(batch), len(remaining), len(batch),
            )
        bars.update(got)
        if inter_batch_sleep and start + batch_size < len(unique):
            sleep(inter_batch_sleep)

    empty = tuple(s for s in unique if s not in bars)
    logger.info(
        "yf bulk: requested=%d returned=%d empty=%d failed_batches=%d",
        len(unique), len(bars), len(empty), failed_batches,
    )
    return BulkBarsResult(
        bars=bars,
        requested=len(unique),
        returned=len(bars),
        empty_symbols=empty,
        failed_batches=failed_batches,
    )
