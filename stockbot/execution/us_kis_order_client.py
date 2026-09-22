"""US KIS overseas order client v1 (U5) — 4중 게이트·limit-only·계약 verbatim (라이브 전용).

⚠️ **order-path 최고 위험 파일**. KR ``trade/execute/kis_order_client.py``의 발주 게이트를 **동일 강도로
미러**하되, KIS 해외 실전 주문 계약(us_flow/execute/research.md §2 — 1차출처 확정)으로 짓는다. 승격
아님(us_trade 경계·라이브 안전코어 무접촉).

게이트(3중 독립 — 구성 시 fail-fast + 매 발주 재확인, 각자 고유 에러):
  env=="prod" AND enable_trading(ENABLE_TRADING=true) AND confirm_live(CONFIRM_LIVE_TRADING=
  YES_I_UNDERSTAND). shadow 러너(env=="paper")는 이 클라이언트를 **구성조차 못 한다**(fail-closed).

제출 실패 계약(KR MAJOR-2 승계): submit 예외가 "브로커 미접수"를 증명하지 않는다 — 응답이 접수 후
드롭/변형됐을 수 있다. 루프는 submit 예외 후 **반드시 reconcile**(never assume flat) — 아니면 naked
포지션. 로컬 추적성은 ODNO 결측 fail-closed 로 강제하되, 실제 브로커 상태는 reconciler 만 확정.

limit-only(롱온리 정합): 매수 ORD_DVSN = 00/32(LOO)/34(LOC) 만 — 시장가 매수 코드 자체가 KIS 계약에
부재(§2-2). us_tick 격자 정렬(매수=내림·원하는 매수가 초과 금지). hashkey 미사용(§2-3).
"""
from __future__ import annotations

import time
from collections.abc import Callable
from dataclasses import dataclass
from enum import StrEnum

import httpx

from stockbot.markets.us.us_tick import round_to_us_tick
from stockbot.shared.kis.auth import KisTokenManager
from stockbot.shared.kis.config import KisConfig
from stockbot.shared.kis.rate_limiter import KisRateLimiter
from stockbot.shared.kis.transport import KisApiError, KisTransport

# 실전 TR(1차출처 확정 — us_flow/execute/research.md §2). 모의 매도 TR 은 저장소 자기모순=미확인이라
# 넣지 않는다(실전-only). env!="prod" 는 게이트가 이미 차단하므로 실전 TR 만 상수화.
US_ORDER_PATH = "/uapi/overseas-stock/v1/trading/order"
US_ORDER_RVSECNCL_PATH = "/uapi/overseas-stock/v1/trading/order-rvsecncl"
US_TR_ORDER_BUY = "TTTT1002U"
US_TR_ORDER_SELL = "TTTT1006U"
US_TR_ORDER_RVSECNCL = "TTTT1004U"

# 주문계 거래소코드(시세계 NAS/NYS/AMS 와 별개 — §2-1 확정).
US_ORDER_EXCHANGES: tuple[str, ...] = ("NASD", "NYSE", "AMEX")
_QUOTE_TO_ORDER_EXCD = {"NAS": "NASD", "NYS": "NYSE", "AMS": "AMEX"}

_RVSE_CANCEL = "02"  # RVSE_CNCL_DVSN_CD (01=정정·02=취소)


def _fmt_us_price(price: float) -> str:
    """OVRS_ORD_UNPR 문자열 — us_tick 밴드 정합(검수 F1). ≥$1 = 0.01 격자(2소수)·<$1 = 0.0001
    격자(4소수). 2소수 고정 포맷은 서브페니 종목의 tick-정렬값을 잘라 매도가 미달/매수가 초과를
    유발한다(불변식 위반). ``round_to_us_tick`` 이 이미 정렬했으므로 여기선 밴드별 자릿수만 보존."""
    return f"{price:.4f}" if price < 1.0 else f"{price:.2f}"


class UsOrderType(StrEnum):
    """미국 매수 지원 주문구분(§2-2). 전부 지정가 계열 — 시장가 매수 코드 부재(limit-only floor)."""

    LIMIT = "00"        # 지정가
    LOO = "32"          # Limit-On-Open (장개시지정가)
    LOC = "34"          # Limit-On-Close (장마감지정가·종가배팅)


def order_excd(quote_or_order_excd: str) -> str:
    """시세계(NAS/NYS/AMS) 또는 이미 주문계(NASD/NYSE/AMEX) 코드를 주문계로 정규화."""
    code = str(quote_or_order_excd or "").upper()
    if code in US_ORDER_EXCHANGES:
        return code
    resolved = _QUOTE_TO_ORDER_EXCD.get(code)
    if resolved is None:
        raise ValueError(f"unknown exchange code for US order: {quote_or_order_excd!r}")
    return resolved


class UsOrderGateError(Exception):
    """라이브 게이트 미충족(env/enable/confirm)에서 발주 시도."""


@dataclass(frozen=True)
class UsOrderAck:
    """KIS 접수 확인(§2-A output). order_id(ODNO)+org_no(KRX_FWDG_ORD_ORGNO)=취소 키·ord_time 출처.

    ★ 접수(rt_cd=0) ≠ 체결. filled_qty=0 — 체결은 ccnl 폴링으로만(us_order_state FILL·postmortem)."""

    order_id: str
    org_no: str
    ord_time: str


class UsKisOrderClient:
    """게이트된 KIS 해외 주문 제출. 라이브 경로(env=="prod" ∧ enable ∧ confirm)에서만 구성 가능."""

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
        self._assert_can_trade()  # 구성 시 fail-fast
        self._transport = KisTransport(
            config, token_manager, http,
            sleep_fn=sleep_fn, max_retries=max_retries, backoff_base_sec=backoff_base_sec,
            rate_limiter=rate_limiter,
        )

    def _assert_can_trade(self) -> None:
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        if self._config.env != "prod":
            raise UsOrderGateError(
                f"US order client refuses non-prod env {self._config.env!r} "
                f"(shadow=paper; live=prod only)"
            )
        if not self._config.enable_trading:
            raise UsOrderGateError("US order client refuses: ENABLE_TRADING is not true")
        if not self._config.confirm_live:
            raise UsOrderGateError(
                "US order client refuses: CONFIRM_LIVE_TRADING is not YES_I_UNDERSTAND"
            )

    # -- submit (buy = limit-only) ----------------------------------------------

    def submit_buy(
        self, symbol: str, qty: int, *, excd: str,
        limit_price: float, order_type: UsOrderType = UsOrderType.LIMIT,
    ) -> UsOrderAck:
        """매수 발주(지정가/LOO/LOC — 시장가 매수 불가). us_tick 내림 정렬(매수가 초과 금지)."""
        return self._submit(US_TR_ORDER_BUY, symbol, qty, excd, limit_price,
                            order_type, sll_type="", price_dir="down")

    def submit_sell(
        self, symbol: str, qty: int, *, excd: str,
        limit_price: float, order_type: UsOrderType = UsOrderType.LIMIT,
    ) -> UsOrderAck:
        """매도 발주. us_tick 올림 정렬(매도가 미만 금지). SLL_TYPE="00"(§2-A)."""
        return self._submit(US_TR_ORDER_SELL, symbol, qty, excd, limit_price,
                            order_type, sll_type="00", price_dir="up")

    def _submit(
        self, tr_id: str, symbol: str, qty: int, excd: str, limit_price: float,
        order_type: UsOrderType, *, sll_type: str, price_dir: str,
    ) -> UsOrderAck:
        self._assert_can_trade()
        if qty < 1:
            raise ValueError(f"US order qty must be >= 1, got {qty}")  # 분수주 미지원(P-U5-2)
        if limit_price is None or limit_price <= 0:
            raise ValueError("US order requires a positive limit_price (limit-only)")
        rounded = round_to_us_tick(limit_price, price_dir)
        if rounded <= 0:
            raise ValueError(f"limit_price {limit_price} rounded to non-positive {rounded}")
        body = {
            "CANO": self._config.account_no,
            "ACNT_PRDT_CD": self._config.account_pd,
            "OVRS_EXCG_CD": order_excd(excd),
            "PDNO": symbol.upper(),
            "ORD_QTY": str(int(qty)),
            "OVRS_ORD_UNPR": _fmt_us_price(rounded),  # 밴드-aware(검수 F1 — sub-$1 서브페니 유실 차단)
            "ORD_SVR_DVSN_CD": "0",
            "ORD_DVSN": order_type.value,
            "SLL_TYPE": sll_type,
            "CTAC_TLNO": "",
            "MGCO_APTM_ODNO": "",
        }
        payload = self._transport.request(
            "POST", US_ORDER_PATH, tr_id=tr_id, json_body=body,
            retry_on_transport_error=False, retry_on_rate_limit=False,  # 발주 재시도 금지(중복 위험)
        )
        return self._parse_ack(payload)

    def cancel(self, order_id: str, *, symbol: str, excd: str) -> UsOrderAck:
        """전량 취소(§2-B). OVRS_ORD_UNPR="0"·RVSE_CNCL_DVSN_CD="02".

        해외 취소 body 는 ``ORGN_ODNO``(=order_id)만 쓰고 KR 처럼 org_no(KRX_FWDG_ORD_ORGNO)를
        요구하지 않는다(§2-B verbatim·검수 F3 정합화 — 요구하나 미사용하던 반쪽 계약 제거)."""
        self._assert_can_trade()
        if not order_id:
            raise ValueError("US cancel requires order_id (ORGN_ODNO)")
        body = {
            "CANO": self._config.account_no,
            "ACNT_PRDT_CD": self._config.account_pd,
            "OVRS_EXCG_CD": order_excd(excd),
            "PDNO": symbol.upper(),
            "ORGN_ODNO": order_id,
            "RVSE_CNCL_DVSN_CD": _RVSE_CANCEL,
            "ORD_QTY": "0",
            "OVRS_ORD_UNPR": "0",
            "MGCO_APTM_ODNO": "",
            "ORD_SVR_DVSN_CD": "0",
        }
        payload = self._transport.request(
            "POST", US_ORDER_RVSECNCL_PATH, tr_id=US_TR_ORDER_RVSECNCL, json_body=body,
            retry_on_transport_error=False, retry_on_rate_limit=False,
        )
        return self._parse_ack(payload)

    @staticmethod
    def _parse_ack(payload: dict) -> UsOrderAck:
        out = payload.get("output")
        if not isinstance(out, dict):
            raise KisApiError("US order response missing output object")
        odno = str(out.get("ODNO") or "").strip()
        if not odno:  # 추적성 fail-closed: ODNO 없는 접수 = naked 위험 → 예외(로컬 추적 불가)
            raise KisApiError("US order ack missing ODNO (untrackable — fail closed)")
        return UsOrderAck(
            order_id=odno,
            org_no=str(out.get("KRX_FWDG_ORD_ORGNO") or "").strip(),
            ord_time=str(out.get("ORD_TMD") or "").strip(),
        )
