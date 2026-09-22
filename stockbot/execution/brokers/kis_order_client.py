"""KIS order client (Phase 5D-2a) — gated submit / cancel / replace.

This is the ONLY module in 5D that sends state-changing requests to KIS. It is
deliberately separate from KisReadOnlyClient so the read path keeps its "no order
method" property; both share the same KisTransport for identical auth/retry.

GATING (security.md / S4 E2 — two-mode shadow|live): the KIS "paper" mock-account
submission path is RETIRED. Orders are sent ONLY when ALL THREE hold: env=="prod"
(live real account) AND enable_trading (ENABLE_TRADING=true) AND confirm_live
(CONFIRM_LIVE_TRADING=YES_I_UNDERSTAND). Each condition raises its OWN OrderGateError
so the failing gate is unambiguous in the log. The gate is asserted at construction
(fail-fast — the runner only builds this client on the LIVE path) AND re-checked
before every order call (defense-in-depth). A paper/shadow config can NEVER build an
order client — env!="prod" fails closed at construction — so the shadow runner path
holds no order-capable object at all. Live real trading stays JAMMED by default
(ENABLE_TRADING=false) until an owner-gated live ignition.

OrderAck carries the KIS order identifiers (ODNO + KRX_FWDG_ORD_ORGNO + ORD_TMD)
needed to track the order in the OSM and to cancel/replace it later. An order
whose response lacks ODNO is unmanageable (we could neither protect nor cancel
it), so a missing ODNO fails closed with KisApiError rather than returning an
untrackable ack.

VERIFICATION STATUS (principle A): the request field names (CANO/PDNO/ORD_DVSN/…)
and response field names (ODNO/KRX_FWDG_ORD_ORGNO/ORD_TMD) are sourced from KIS
docs + the V2 adapter map, NOT yet live-confirmed (no order has been placed). 5D-2b
places one real paper order to confirm the actual shapes — the same probe-then-
confirm discipline used for the quote feed. Tests here use mock transports.
"""
from __future__ import annotations

import time
from collections.abc import Callable
from dataclasses import dataclass

import httpx

from stockbot.execution.brokers.shadow_broker import OrderType, Side
from stockbot.markets.kr.kr_tick import round_to_kr_tick
from stockbot.shared.kis.auth import KisTokenManager
from stockbot.shared.kis.config import KisConfig
from stockbot.shared.kis.rate_limiter import KisRateLimiter
from stockbot.shared.kis.transport import KisApiError, KisTransport

_ORDER_CASH_PATH = "/uapi/domestic-stock/v1/trading/order-cash"
_ORDER_RVSECNCL_PATH = "/uapi/domestic-stock/v1/trading/order-rvsecncl"

# KIS ORD_DVSN: "00" = 지정가(limit), "01" = 시장가(market).
_ORD_DVSN = {OrderType.LIMIT: "00", OrderType.MARKET: "01"}
# RVSE_CNCL_DVSN_CD: "01" = 정정(replace), "02" = 취소(cancel).
_RVSE_REPLACE = "01"
_RVSE_CANCEL = "02"


class OrderGateError(Exception):
    """Raised when an order is attempted while trading is not enabled/paper."""


@dataclass(frozen=True)
class OrderAck:
    """KIS acknowledgement of an accepted submit/cancel/replace request.

    order_id (ODNO) + org_no (KRX_FWDG_ORD_ORGNO) together identify the order for
    later cancel/replace; ord_time (ORD_TMD) is provenance.
    """

    order_id: str
    org_no: str
    ord_time: str


class KisOrderClient:
    """Gated KIS order submission. Construct only on the LIVE path (env=="prod" AND
    enable_trading AND confirm_live).

    SUBMIT-FAILURE CONTRACT (Risk Reviewer MAJOR-2): a raised KisApiError from a
    submit does NOT prove the order was not accepted at the broker — the response
    may have been malformed/dropped after KIS accepted the order. The loop MUST
    therefore reconcile against broker truth (never assume "still flat") after any
    submit exception; treating a submit failure as "no inventory" risks a naked,
    unmanaged position. trackability is enforced locally (missing ODNO fails
    closed), but only the reconciler can confirm the broker's actual state.

    PRICE ASSUMPTION (Slice0 갱신): KR 주식은 정수 원 + 가격대별 호가단위(tick)로 거래된다. _submit이
    송신 직전 ``round_to_kr_tick``으로 LIMIT 가격을 유효 격자에 정렬한다(매수=내림·매도=올림). 따라서
    caller는 raw float 가격을 넘겨도 된다(이전엔 int() 절삭이라 caller가 tick-aligned를 보장해야 했고
    매도에 불리했음). ⚠️ tick 표는 문서 검증분 — 라이브 점화 전 KIS probe로 확정(trade.shared.utils.kr_tick).
    """

    def __init__(
        self,
        config: KisConfig,
        token_manager: KisTokenManager,
        http: httpx.Client,
        *,
        sleep_fn: Callable[[float], None] = time.sleep,
        max_retries: int = 2,
        backoff_base_sec: float = 0.5,
        rate_limiter: KisRateLimiter | None = None,
    ) -> None:
        self._config = config
        self._assert_can_trade()  # fail-fast at construction
        self._transport = KisTransport(
            config, token_manager, http,
            sleep_fn=sleep_fn, max_retries=max_retries, backoff_base_sec=backoff_base_sec,
            rate_limiter=rate_limiter,
        )

    def _assert_can_trade(self) -> None:
        # Three independent live gates — each raises its OWN error (no relaxation,
        # no combined short-circuit) so the log names the exact gate that closed.
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        if self._config.env != "prod":
            raise OrderGateError(
                f"order client refuses non-prod env {self._config.env!r} "
                f"(the KIS paper mock-account submission path is retired; live=prod only)"
            )
        if not self._config.enable_trading:
            raise OrderGateError(
                "order client refuses to send orders: ENABLE_TRADING is not true"
            )
        if not self._config.confirm_live:
            raise OrderGateError(
                "order client refuses to send orders: CONFIRM_LIVE_TRADING is not "
                "YES_I_UNDERSTAND (the second live gate)"
            )

    # -- submit -----------------------------------------------------------------

    def submit_buy(
        self, symbol: str, qty: int, *,
        order_type: OrderType, limit_price: float | None = None,
    ) -> OrderAck:
        return self._submit(Side.BUY, symbol, qty, order_type, limit_price)

    def submit_sell(
        self, symbol: str, qty: int, *,
        order_type: OrderType, limit_price: float | None = None,
    ) -> OrderAck:
        return self._submit(Side.SELL, symbol, qty, order_type, limit_price)

    def _submit(
        self, side: Side, symbol: str, qty: int,
        order_type: OrderType, limit_price: float | None,
    ) -> OrderAck:
        self._assert_can_trade()
        if qty < 1:
            raise ValueError(f"order qty must be >= 1, got {qty}")
        if order_type is OrderType.LIMIT:
            if limit_price is None or limit_price <= 0:
                raise ValueError("LIMIT order requires a positive limit_price")
            # KR 호가단위 정렬(Slice0): raw 가격(지지 zone_hi·support 등)은 호가 격자 밖이라 KIS가 거부한다
            # → 송신 직전 단일 지점에서 유효가로 정렬. 매수 LIMIT=내림(원하는 매수가 초과 금지), 매도
            # LIMIT=올림(원하는 매도가 미만 금지 — 기존 int() 절삭이 매도가를 낮추던 PRICE ASSUMPTION 버그
            # 수정). 표=stockbot.markets.kr.kr_tick(2023-01-25 개편 검증, ⚠️라이브 점화 전 KIS probe 확정).
            direction = "down" if side is Side.BUY else "up"
            rounded = round_to_kr_tick(limit_price, direction)
            if rounded <= 0:  # sub-tick(<1원) 매수 내림 등 비현실 입력 — LIMIT 0가 금지(시장가 필드 오인)
                raise ValueError(
                    f"LIMIT price {limit_price} rounded to non-positive {rounded}"
                )
            unpr = str(rounded)
        else:
            unpr = "0"  # market order: price field is "0"

        tr_id = self._config.tr_ids.order_buy if side is Side.BUY else self._config.tr_ids.order_sell
        body = {
            "CANO": self._config.account_no,
            "ACNT_PRDT_CD": self._config.account_pd,
            "PDNO": symbol,
            "ORD_DVSN": _ORD_DVSN[order_type],
            "ORD_QTY": str(int(qty)),
            "ORD_UNPR": unpr,
        }
        payload = self._transport.request(
            "POST", _ORDER_CASH_PATH, tr_id=tr_id, json_body=body,
            retry_on_transport_error=False, retry_on_rate_limit=False,
        )
        return self._parse_ack(payload)

    # -- cancel / replace --------------------------------------------------------

    def cancel(self, order_id: str, org_no: str) -> OrderAck:
        """Cancel all remaining qty of an order. ORD_QTY/UNPR are 0 for full cancel."""
        self._assert_can_trade()
        body = self._rvsecncl_body(
            order_id, org_no, rvse_cncl=_RVSE_CANCEL,
            ord_dvsn="00", qty="0", unpr="0", qty_all="Y",
        )
        payload = self._transport.request(
            "POST", _ORDER_RVSECNCL_PATH,
            tr_id=self._config.tr_ids.order_rvsecncl, json_body=body,
            retry_on_transport_error=False, retry_on_rate_limit=False,
        )
        return self._parse_ack(payload)

    def replace(
        self, order_id: str, org_no: str, *,
        order_type: OrderType, new_qty: int, new_price: float,
    ) -> OrderAck:
        """Replace (정정) a resting LIMIT order's remaining qty/price.

        LIMIT-only by contract (Risk Reviewer MAJOR-1): a MARKET order never rests
        — it fills immediately — so there is no working market order to amend, and
        a replace that defaulted ORD_DVSN to limit would silently re-type a market
        order. `order_type` is therefore required and MARKET is rejected; resizing
        anything else (e.g. a protective STOP, whose OSM order_qty is immutable)
        must be done via cancel + resubmit, which the OSM models as a fresh order.
        replace() maps to the OSM PENDING_REPLACE -> REPLACED transition.
        """
        self._assert_can_trade()
        if order_type is not OrderType.LIMIT:
            raise ValueError(
                "replace supports LIMIT orders only; a resting MARKET order does "
                "not exist — use cancel + resubmit"
            )
        if new_qty < 1:
            raise ValueError(f"replace qty must be >= 1, got {new_qty}")
        if new_price <= 0:
            raise ValueError(f"replace price must be > 0, got {new_price}")
        body = self._rvsecncl_body(
            order_id, org_no, rvse_cncl=_RVSE_REPLACE,
            ord_dvsn=_ORD_DVSN[order_type], qty=str(int(new_qty)),
            unpr=str(int(new_price)), qty_all="N",
        )
        payload = self._transport.request(
            "POST", _ORDER_RVSECNCL_PATH,
            tr_id=self._config.tr_ids.order_rvsecncl, json_body=body,
            retry_on_transport_error=False, retry_on_rate_limit=False,
        )
        return self._parse_ack(payload)

    def _rvsecncl_body(
        self, order_id: str, org_no: str, *,
        rvse_cncl: str, ord_dvsn: str, qty: str, unpr: str, qty_all: str,
    ) -> dict[str, str]:
        if not order_id or not org_no:
            raise ValueError("cancel/replace requires order_id and org_no")
        return {
            "CANO": self._config.account_no,
            "ACNT_PRDT_CD": self._config.account_pd,
            "KRX_FWDG_ORD_ORGNO": org_no,
            "ORGN_ODNO": order_id,
            "ORD_DVSN": ord_dvsn,
            "RVSE_CNCL_DVSN_CD": rvse_cncl,
            "ORD_QTY": qty,
            "ORD_UNPR": unpr,
            "QTY_ALL_ORD_YN": qty_all,
        }

    @staticmethod
    def _parse_ack(payload: dict) -> OrderAck:
        out = payload.get("output")
        if not isinstance(out, dict):
            raise KisApiError("order response missing output object")
        order_id = str(out.get("ODNO", "")).strip()
        org_no = str(out.get("KRX_FWDG_ORD_ORGNO", "")).strip()
        # Both ids are required to cancel/replace later; an order missing either
        # is unmanageable (can't protect/cancel it), so fail closed. The live
        # probe confirmed order-cash always returns KRX_FWDG_ORD_ORGNO (MINOR-3).
        if not order_id:
            raise KisApiError("order response missing ODNO — order is untrackable")
        if not org_no:
            raise KisApiError("order response missing KRX_FWDG_ORD_ORGNO — order is uncancellable")
        return OrderAck(
            order_id=order_id,
            org_no=org_no,
            ord_time=str(out.get("ORD_TMD", "")).strip(),
        )
