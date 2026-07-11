"""Live KIS minute-bar fetch — binds the read-only client to the common paginator.

The pagination + parsing core lives in ``engine/shared/market_data/kis_minute_records.py`` so BOTH
processes share it (v3_discord cannot import v3_trader). This module is the trader-side LIVE
binding: it wires ``KisReadOnlyClient.query`` (tr_id = minute_chart) into the injected
``fetch_page`` seam of the common paginator. The discord scanner's forward-verdict 2차 will bind
the SAME common paginator to its own (future common-promoted) read-only client — the layering is
identical, only the client differs.

Param/field names are LIVE-confirmed (2026-06-01 paper probe, principle A); see
``trade.observe.market_data.kis_minute_records`` for the recorded endpoint shape.
"""
from __future__ import annotations

import logging

from trade.observe.market_data.kis_minute_records import (
    MINUTE_CHART_PATH,
    MinuteBar,
    build_minute_chart_params,
    fetch_minute_bars,
)
from v3_trader.execution.kis_client import KisReadOnlyClient

logger = logging.getLogger(__name__)

# Market -> KIS FID_COND_MRKT_DIV_CODE. Only KR equities ('J') is probe-confirmed; an unknown
# market fails loud rather than guessing a division code (principle A).
_MARKET_DIV: dict[str, str] = {"KR": "J"}


def fetch_live_minute_bars(
    client: KisReadOnlyClient,
    symbol: str,
    *,
    anchor_hhmmss: str,
    stop_at_hhmmss: str | None = None,
    max_pages: int = 14,
    market: str = "KR",
) -> list[MinuteBar]:
    """Fetch chronological, deduped 1-minute bars for ``symbol`` from the KIS time-chart.

    Pages FID_INPUT_HOUR_1 back 30 bars/call from ``anchor_hhmmss`` (HHMMSS) until
    ``stop_at_hhmmss`` (an HHMMSS floor, e.g. "090000"), an empty page, or ``max_pages``. A hard
    KIS error on any page propagates as ``KisApiError`` — we never return a silently-truncated
    series, since a gap at the recent end would corrupt downstream window maxima.
    """
    div = _MARKET_DIV.get(market)
    if div is None:
        raise ValueError(f"no KIS market-div code for market {market!r}")

    tr_id = client.config.tr_ids.minute_chart

    def _fetch_page(anchor: str) -> dict:
        return client.query(
            tr_id=tr_id,
            path=MINUTE_CHART_PATH,
            params=build_minute_chart_params(symbol, anchor, market_div=div),
        )

    return fetch_minute_bars(
        _fetch_page,
        anchor_hhmmss=anchor_hhmmss,
        stop_at_hhmmss=stop_at_hhmmss,
        max_pages=max_pages,
        market=market,
    )


__all__ = ["fetch_live_minute_bars"]
