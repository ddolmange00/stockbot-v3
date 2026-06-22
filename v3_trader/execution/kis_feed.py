"""KIS price feed — DataFeedProtocol implementation (Phase 5D-1).

Produces a PriceSnapshot from the KIS paper REST quote endpoints. Field names are
verified against the live API (not assumed): inquire-price gives current price,
VWAP, day high/low and accumulated volume; the orderbook gives best bid/ask.

  inquire-price  output.stck_prpr            -> price
                 output.wghn_avrg_stck_prc   -> vwap
                 output.stck_hgpr / stck_lwpr-> day_high / day_low
                 output.acml_vol             -> volume
  orderbook      output1.bidp1 / askp1       -> bid / ask

Returning None (per the protocol) means "no usable snapshot this tick" — the
watch loop treats it as a transient gap and does not trigger. We return None
rather than fabricate when the price is missing/non-finite. bid/ask are only
populated when `with_depth=True`; when the orderbook call fails we keep the
price snapshot and leave bid/ask None (spread conditions then read as NA, honest
rather than fabricated).
"""
from __future__ import annotations

import logging
import math

from engine.shared.contracts.feed_models import PriceSnapshot
from engine.shared.utils.time_utils import utc_now_iso
from v3_trader.execution.kis_client import KisApiError, KisReadOnlyClient
from v3_trader.execution.kis_order_records import _to_float

logger = logging.getLogger(__name__)

_PRICE_PATH = "/uapi/domestic-stock/v1/quotations/inquire-price"
_ORDERBOOK_PATH = "/uapi/domestic-stock/v1/quotations/inquire-asking-price-exp-ccn"


def _finite_or_none(value: float | None) -> float | None:
    if value is None or not math.isfinite(value):
        return None
    return value


class KisDataFeed:
    """DataFeedProtocol over the KIS paper quote endpoints (KR, market div 'J')."""

    def __init__(self, client: KisReadOnlyClient, *, with_depth: bool = True) -> None:
        self._client = client
        self._with_depth = with_depth
        self._tr_price = client.config.tr_ids.price
        self._tr_book = client.config.tr_ids.orderbook

    def get_snapshot(self, symbol: str) -> PriceSnapshot | None:
        params = {"FID_COND_MRKT_DIV_CODE": "J", "FID_INPUT_ISCD": symbol}
        try:
            payload = self._client.query(
                tr_id=self._tr_price, path=_PRICE_PATH, params=params
            )
        except KisApiError as exc:
            logger.warning("kis price query failed for %s: %s", symbol, exc)
            return None

        out = payload.get("output")
        if not isinstance(out, dict):
            return None

        price = _finite_or_none(_to_float(out.get("stck_prpr")))
        if price is None or price <= 0.0:
            return None  # no usable price -> transient gap, no trigger

        bid, ask = None, None
        if self._with_depth:
            bid, ask = self._fetch_depth(symbol)

        return PriceSnapshot(
            symbol=symbol,
            ts_iso=utc_now_iso(),
            price=price,
            bid=bid,
            ask=ask,
            vwap=_finite_or_none(_to_float(out.get("wghn_avrg_stck_prc"))),
            day_high=_finite_or_none(_to_float(out.get("stck_hgpr"))),
            day_low=_finite_or_none(_to_float(out.get("stck_lwpr"))),
            volume=_finite_or_none(_to_float(out.get("acml_vol"))),
        )

    def _fetch_depth(self, symbol: str) -> tuple[float | None, float | None]:
        params = {"FID_COND_MRKT_DIV_CODE": "J", "FID_INPUT_ISCD": symbol}
        try:
            payload = self._client.query(
                tr_id=self._tr_book, path=_ORDERBOOK_PATH, params=params
            )
        except KisApiError as exc:
            logger.warning("kis orderbook query failed for %s: %s", symbol, exc)
            return None, None
        rows = payload.get("output1")
        book = rows[0] if isinstance(rows, list) and rows else rows
        if not isinstance(book, dict):
            return None, None
        bid = _positive_or_none(_to_float(book.get("bidp1")))
        ask = _positive_or_none(_to_float(book.get("askp1")))
        return bid, ask


def _positive_or_none(value: float | None) -> float | None:
    value = _finite_or_none(value)
    if value is None or value <= 0.0:
        return None
    return value
