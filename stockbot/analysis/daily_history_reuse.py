"""Extend the newest daily page with the analysis' own stored daily series (same source, verified).

The on-demand analysis pages the provider's adjusted daily chart back to a fixed depth (KR 750 bars
= 8 KIS calls, US 1,000 bars = 10+). Between two analyses of one instrument only the newest bars
change — unless a corporate action (split, bonus issue, rights; on the US adjusted chart also a
dividend) re-bases the whole adjusted history. So the analysis fetches the newest page only and
takes the older bars from the series it stored last time, **after checking that the two agree**:

* the stored series is this analysis' own (``interval=1d``, ``adjusted``, the same ``source``) and
  already holds the full target depth — a shorter series (another producer's latest, a young
  listing, a truncated fetch) proves nothing about what a full fetch would return;
* the newest page and the stored series overlap by at least ``min_overlap`` bars (the stored
  series' newest bar is left out: it may have been the in-progress day when stored), and every
  overlapping bar is equal field by field — a re-based history differs on every bar before the
  event, and an event after the stored series' end still lies inside the page, so it shows;
* no stored trading day inside the page's span is missing from the page.

If any check fails the caller pages the full history as before. The result is the page's bars
preceded by the stored bars older than the page, trimmed to the target depth — the bars a full
fetch returns when the older history is unchanged (the provider re-bases, it does not edit single
old bars; the one residual is a silent single-bar correction older than the page, which a full
fetch would carry and this does not).
"""
from __future__ import annotations

import logging
from collections.abc import Sequence
from typing import Any

from stockbot.shared.contracts.chart_series import ChartSeries, ChartSeriesContractError
from stockbot.shared.contracts.daily_bar import DailyBar

logger = logging.getLogger(__name__)

#: Bars the page and the stored series must share (≈ one month of sessions).
DEFAULT_MIN_OVERLAP = 20


def _as_daily_bars(series: ChartSeries) -> list[DailyBar]:
    return [
        DailyBar(
            date=bar.date.replace("-", ""), open=bar.open, high=bar.high, low=bar.low,
            close=bar.close, volume=bar.volume,
        )
        for bar in series.bars
    ]


def stored_series_or_none(
    chart_store: Any, market: str, symbol: str, interval: str,
) -> ChartSeries | None:
    """The stored latest series, or ``None`` when absent or unreadable (then nothing is reused)."""
    try:
        return chart_store.load(market, symbol, interval)
    except (ChartSeriesContractError, ValueError) as exc:
        logger.warning("stored %s %s %s unreadable (%r); not reused", market, symbol, interval, exc)
        return None


def extend_with_stored_daily(
    recent: Sequence[DailyBar],
    stored: ChartSeries | None,
    *,
    source: str,
    target_bars: int,
    min_overlap: int = DEFAULT_MIN_OVERLAP,
) -> tuple[DailyBar, ...] | None:
    """``recent`` (the newest page, chronological) + the older stored bars, or ``None`` = page all."""
    if (
        stored is None
        or not recent
        or stored.interval != "1d"
        or not stored.adjusted
        or stored.source != source
        or len(stored.bars) < target_bars
    ):
        return None
    stored_bars = _as_daily_bars(stored)
    by_date = {bar.date: bar for bar in stored_bars}
    page_dates = {bar.date for bar in recent}
    oldest, newest_stored = recent[0].date, stored_bars[-1].date
    compared = [bar for bar in recent if bar.date in by_date and bar.date != newest_stored]
    if len(compared) < min_overlap:
        return None
    changed = [bar.date for bar in compared if by_date[bar.date] != bar]
    if changed:
        logger.info(
            "%s %s: stored daily history differs from the newest page on %d bars (first %s) — "
            "re-based history, paging it all", stored.market, stored.symbol, len(changed), changed[0],
        )
        return None
    if any(oldest <= date <= newest_stored and date not in page_dates for date in by_date):
        return None
    merged = [bar for bar in stored_bars if bar.date < oldest] + list(recent)
    return tuple(merged[-target_bars:])


__all__ = ["DEFAULT_MIN_OVERLAP", "extend_with_stored_daily", "stored_series_or_none"]
