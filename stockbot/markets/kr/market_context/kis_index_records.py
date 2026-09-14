"""KIS index daily-bar parser (inquire-daily-indexchartprice, FHKUP03500100).

Parses the ``output2`` index-OHLCV block into chronological ``IndexBar`` rows for the
KOSPI market-regime feed (regime = index above MA20 + positive 20-day return, used as a
cohort LABEL; the kospi_trend_ok activation gate was removed 2026-06-15).
Field names are LIVE-confirmed by a 2026-06-03 paper probe of the KOSPI index (0001):

  output2[].stck_bsop_date   -> date (YYYYMMDD, trading day)
           .bstp_nmix_oprc   -> open  (index points, not a share price)
           .bstp_nmix_hgpr   -> high
           .bstp_nmix_lwpr   -> low
           .bstp_nmix_prpr   -> close (the index uses *_prpr for the close, NOT *_clpr)
           .acml_vol         -> volume (constituent share volume; informational)

KIS returns output2 newest-first; this parser sorts ascending so ``bars[-1]`` is the
most recent completed bar (the regime math expects chronological order).

Robustness contract mirrors kis_daily_records: a regime bar is BASELINE data, not
cost-basis — a malformed/incomplete row is SKIPPED (logged), an empty/garbage payload
yields ``[]``. The regime feed then returns None (honest no-entry) rather than crashing.
``IndexBar`` is a distinct type from ``DailyBar`` because an index value is index points,
not a tradable price — keeping them separate avoids a share-price field being read where
an index level is meant.
"""
from __future__ import annotations

import logging
import math
from dataclasses import dataclass

from stockbot.shared.contracts.daily_bar import ohlcv_issue_values
from stockbot.shared.kis.order_records import _to_float

logger = logging.getLogger(__name__)


@dataclass(frozen=True)
class IndexBar:
    """One daily OHLCV bar of a market index (index points) from KIS output2."""

    date: str       # stck_bsop_date, YYYYMMDD
    open: float     # bstp_nmix_oprc
    high: float     # bstp_nmix_hgpr
    low: float      # bstp_nmix_lwpr
    close: float    # bstp_nmix_prpr
    volume: float   # acml_vol


def _finite_positive(value: float | None) -> float | None:
    if value is None or not math.isfinite(value) or value <= 0.0:
        return None
    return value


def parse_index_daily_bars(payload: dict) -> list[IndexBar]:
    """Parse output2 index bars, chronological (oldest first). Skips malformed rows.

    A row is kept only when its date and all OHLC values are finite and positive and
    its volume is finite and non-negative. Anything else is skipped with a log line —
    no fabricated bar enters the regime window.
    """
    rows = payload.get("output2") or []
    if not isinstance(rows, list):
        return []

    bars: list[IndexBar] = []
    for row in rows:
        if not isinstance(row, dict):
            continue
        date = str(row.get("stck_bsop_date", "")).strip()
        if len(date) != 8 or not date.isdigit():
            continue
        o = _finite_positive(_to_float(row.get("bstp_nmix_oprc")))
        h = _finite_positive(_to_float(row.get("bstp_nmix_hgpr")))
        low = _finite_positive(_to_float(row.get("bstp_nmix_lwpr")))
        c = _finite_positive(_to_float(row.get("bstp_nmix_prpr")))
        vol = _to_float(row.get("acml_vol"))
        if o is None or h is None or low is None or c is None:
            logger.warning("kis index bar %s has unusable OHLC, skipping", date)
            continue
        if vol is None or not math.isfinite(vol) or vol < 0.0:
            logger.warning("kis index bar %s has unusable volume, skipping", date)
            continue
        issue = ohlcv_issue_values(o, h, low, c, vol)
        if issue is not None:
            logger.warning("kis index bar %s rejected: %s", date, issue)
            continue
        bars.append(IndexBar(date=date, open=o, high=h, low=low, close=c, volume=vol))

    bars.sort(key=lambda b: b.date)  # KIS returns newest-first -> chronological
    return bars
