"""KIS price feed — DataFeedProtocol implementation (Phase 5D-1).

Produces a PriceSnapshot from the KIS paper REST quote endpoints. Field names are
verified against the live API (not assumed): inquire-price gives current price,
VWAP, day high/low and accumulated volume; the orderbook gives best bid/ask.

  inquire-price  output.stck_prpr            -> price
                 output.wghn_avrg_stck_prc   -> vwap
                 output.stck_hgpr / stck_lwpr-> day_high / day_low
                 output.acml_vol             -> volume
                 output.vi_cls_code /        -> vi_active (S0D X-3; probe 2026-06-01:
                   ovtm_vi_cls_code             정상 'N', VI 발동 시 'N' 아님)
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

from stockbot.shared.contracts.feed_models import PriceSnapshot
from stockbot.shared.kis.client import KisApiError, KisReadOnlyClient
from stockbot.shared.kis.order_records import _to_float
from stockbot.shared.utils.time_utils import utc_now_iso

logger = logging.getLogger(__name__)

_PRICE_PATH = "/uapi/domestic-stock/v1/quotations/inquire-price"
_ORDERBOOK_PATH = "/uapi/domestic-stock/v1/quotations/inquire-asking-price-exp-ccn"


def _finite_or_none(value: float | None) -> float | None:
    if value is None or not math.isfinite(value):
        return None
    return value


def _vi_active(out: dict) -> bool | None:
    """VI 발동 여부 from inquire-price ``vi_cls_code``/``ovtm_vi_cls_code`` (S0D X-3).

    KIS 규약(probe 2026-06-01, memory reference-kis-paper-probe): 정상 = 'N', VI 발동 시
    'N' 아님(정적/동적 VI 구분 코드). 정규장 + 시간외 두 코드 중 하나라도 비-'N'이면 발동 중.
    두 코드가 모두 부재(비 KR 어댑터·필드 미제공)면 None(미상) → 게이트 fail-open. 값은 있으나
    빈 문자열/비문자열이면 정상(N)으로 간주하지 않고 부재 취급(날조 금지·원칙 A)."""
    codes = [out.get("vi_cls_code"), out.get("ovtm_vi_cls_code")]
    present = [c for c in codes if isinstance(c, str) and c.strip() != ""]
    if not present:
        return None  # 필드 부재/미상 — VI 미평가(fail-open)
    return any(c.strip().upper() != "N" for c in present)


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

        bid, ask, best_bid_qty, best_ask_qty = None, None, None, None
        if self._with_depth:
            bid, ask, best_bid_qty, best_ask_qty = self._fetch_depth(symbol)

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
            vi_active=_vi_active(out),  # S0D X-3: VI 발동 중이면 진입 발화 이번 틱 보류
            session_upper_limit=_positive_or_none(_to_float(out.get("stck_mxpr"))),
            session_lower_limit=_positive_or_none(_to_float(out.get("stck_llam"))),
            session_reference_price=_positive_or_none(_to_float(out.get("stck_sdpr"))),
            best_bid_qty=best_bid_qty,
            best_ask_qty=best_ask_qty,
        )

    def _fetch_depth(
        self, symbol: str
    ) -> tuple[float | None, float | None, float | None, float | None]:
        params = {"FID_COND_MRKT_DIV_CODE": "J", "FID_INPUT_ISCD": symbol}
        try:
            payload = self._client.query(
                tr_id=self._tr_book, path=_ORDERBOOK_PATH, params=params
            )
        except KisApiError as exc:
            logger.warning("kis orderbook query failed for %s: %s", symbol, exc)
            return None, None, None, None
        rows = payload.get("output1")
        book = rows[0] if isinstance(rows, list) and rows else rows
        if not isinstance(book, dict):
            return None, None, None, None
        bid = _positive_or_none(_to_float(book.get("bidp1")))
        ask = _positive_or_none(_to_float(book.get("askp1")))
        best_bid_qty = _nonnegative_or_none(_to_float(book.get("bidp_rsqn1")))
        best_ask_qty = _nonnegative_or_none(_to_float(book.get("askp_rsqn1")))
        return bid, ask, best_bid_qty, best_ask_qty


def _positive_or_none(value: float | None) -> float | None:
    value = _finite_or_none(value)
    if value is None or value <= 0.0:
        return None
    return value


def _nonnegative_or_none(value: float | None) -> float | None:
    """Return finite depth quantity including material zero; negative/absent stays unknown."""

    value = _finite_or_none(value)
    if value is None or value < 0.0:
        return None
    return value
