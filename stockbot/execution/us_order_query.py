"""US KIS order-query read side (U5) — 미체결(nccs)·체결내역(ccnl) 파서 + 조회 (계약 §2-C/D).

★ postmortem 핵심의 절반: 체결 판정은 발주 응답이 아니라 **여기서** 온다. ccnl 의 ``ft_ccld_qty``
(체결수량 누적)이 유일한 FILL 진실이고, nccs 의 ``nccs_qty``(미체결수량)이 resting 여부다.

계정 GET 조회라 order-capable config(prod)가 필요하지만 READ 다(주문 아님) — read client 로 수행.
필드명은 us_flow/execute/research.md §2-C/D 1차출처 verbatim. 파서는 순수(네트워크 무관·테스트 가능).
통화: 필드값 = USD(해외 계정). 미확인(P-U5-5: 잔고/미체결 OVRS_EXCG_CD 코드 불일치)은 조회측이 흡수.
"""
from __future__ import annotations

import logging
from dataclasses import dataclass

from stockbot.shared.kis.client import KisReadOnlyClient
from stockbot.shared.kis.transport import KisApiError

logger = logging.getLogger(__name__)

# 미체결 조회 [v1_해외주식-005]
US_NCCS_TR_ID = "TTTS3018R"
US_NCCS_PATH = "/uapi/overseas-stock/v1/trading/inquire-nccs"
# 체결내역 조회 [v1_해외주식-007]
US_CCNL_TR_ID = "TTTS3035R"
US_CCNL_PATH = "/uapi/overseas-stock/v1/trading/inquire-ccnl"
# 잔고 조회 [v1_해외주식-006]
US_BALANCE_TR_ID = "TTTS3012R"
US_BALANCE_PATH = "/uapi/overseas-stock/v1/trading/inquire-balance"


def _f(raw: object) -> float | None:
    try:
        return float(str(raw))
    except (TypeError, ValueError):
        return None


def _i(raw: object) -> int:
    v = _f(raw)
    return int(v) if v is not None else 0


@dataclass(frozen=True)
class UsOpenOrder:
    """inquire-nccs 미체결 1행(§2-C verbatim 필드)."""

    odno: str          # 주문번호
    orgn_odno: str     # 원주문번호(정정취소 시)
    symbol: str        # pdno
    sll_buy: str       # sll_buy_dvsn_cd (01 매도 / 02 매수)
    ord_qty: int       # ft_ord_qty
    ccld_qty: int      # ft_ccld_qty (누적 체결)
    nccs_qty: int      # nccs_qty (미체결)
    reject_reason: str # rjct_rson
    excd: str          # ovrs_excg_cd


@dataclass(frozen=True)
class UsFill:
    """inquire-ccnl 체결내역 1행(§2-D verbatim 필드)."""

    odno: str
    symbol: str
    ccld_qty: int      # ft_ccld_qty (체결수량)
    ccld_price: float  # ft_ccld_unpr3 (체결단가·USD)
    sll_buy: str
    proc_status: str   # prcs_stat_name
    reject_reason: str # rjct_rson_name


def parse_open_orders(output: list) -> tuple[UsOpenOrder, ...]:
    rows: list[UsOpenOrder] = []
    for item in output:
        if not isinstance(item, dict):
            continue
        odno = str(item.get("odno") or "").strip()
        if not odno:
            continue
        rows.append(UsOpenOrder(
            odno=odno,
            orgn_odno=str(item.get("orgn_odno") or "").strip(),
            symbol=str(item.get("pdno") or "").strip().upper(),
            sll_buy=str(item.get("sll_buy_dvsn_cd") or "").strip(),
            ord_qty=_i(item.get("ft_ord_qty")),
            ccld_qty=_i(item.get("ft_ccld_qty")),
            nccs_qty=_i(item.get("nccs_qty")),
            reject_reason=str(item.get("rjct_rson") or "").strip(),
            excd=str(item.get("ovrs_excg_cd") or "").strip(),
        ))
    return tuple(rows)


def parse_fills(output: list) -> tuple[UsFill, ...]:
    """체결내역 → UsFill. ★ ft_ccld_qty > 0 인 행만(실체결 — 미체결/거부는 fill 아님)."""
    rows: list[UsFill] = []
    for item in output:
        if not isinstance(item, dict):
            continue
        odno = str(item.get("odno") or "").strip()
        ccld_qty = _i(item.get("ft_ccld_qty"))
        if not odno or ccld_qty <= 0:
            continue
        rows.append(UsFill(
            odno=odno,
            symbol=str(item.get("pdno") or "").strip().upper(),
            ccld_qty=ccld_qty,
            ccld_price=_f(item.get("ft_ccld_unpr3")) or 0.0,
            sll_buy=str(item.get("sll_buy_dvsn") or "").strip(),
            proc_status=str(item.get("prcs_stat_name") or "").strip(),
            reject_reason=str(item.get("rjct_rson_name") or "").strip(),
        ))
    return tuple(rows)


def fetch_open_orders(
    client: KisReadOnlyClient, *, cano: str, acnt_prdt_cd: str, excd: str = "NASD"
) -> tuple[UsOpenOrder, ...]:
    """미체결 조회. excd="NASD" = 미국전체(§2-C — 공백 금지). KIS error → 빈 튜플 아닌 raise
    (미체결 진실을 얻지 못한 것을 조용히 '없음'으로 강등 금지 — reconciler fail-closed 입력)."""
    envelope = client.query(
        tr_id=US_NCCS_TR_ID, path=US_NCCS_PATH,
        params={
            "CANO": cano, "ACNT_PRDT_CD": acnt_prdt_cd, "OVRS_EXCG_CD": excd,
            "SORT_SQN": "DS", "CTX_AREA_FK200": "", "CTX_AREA_NK200": "",
        },
    )
    output = envelope.get("output")
    return parse_open_orders(output) if isinstance(output, list) else ()


def fetch_fills(
    client: KisReadOnlyClient, *, cano: str, acnt_prdt_cd: str,
    start_yyyymmdd: str, end_yyyymmdd: str, excd: str = "%",
) -> tuple[UsFill, ...]:
    """체결내역 조회(§2-D). ODNO 는 "" 필수(주문번호 검색 불가). 날짜 = 현지(ET) 기준.
    KIS error 는 raise(fill 진실 손실을 '무체결' 오판으로 강등 금지 — postmortem 핵심)."""
    envelope = client.query(
        tr_id=US_CCNL_TR_ID, path=US_CCNL_PATH,
        params={
            "CANO": cano, "ACNT_PRDT_CD": acnt_prdt_cd, "PDNO": "%",
            "ORD_STRT_DT": start_yyyymmdd, "ORD_END_DT": end_yyyymmdd,
            "SLL_BUY_DVSN": "00", "CCLD_NCCS_DVSN": "01",  # 01 = 체결만
            "OVRS_EXCG_CD": excd, "SORT_SQN": "DS", "ORD_DT": "",
            "ORD_GNO_BRNO": "", "ODNO": "",  # ★ "" 필수
            "CTX_AREA_FK200": "", "CTX_AREA_NK200": "",
        },
    )
    output = envelope.get("output")
    return parse_fills(output) if isinstance(output, list) else ()


@dataclass(frozen=True)
class UsHolding:
    """inquire-balance output1 보유 1행(§2-E verbatim 필드만 — 미확인 현금 필드는 넣지 않음·원칙 A).

    ★ boot rehydrate 의 포지션 귀속 진실(§6-3). 현금 seed 는 여기서 파생하지 않는다 — 잔고 output2
    의 '가용현금' 필드명이 1차출처 미확정(P-U5-5 인접)이라 러너가 env 로 seed 하고 이 조회는 **보유
    수량 대조**에만 쓴다(귀속불가=HALT)."""

    symbol: str        # ovrs_pdno
    qty: int           # ovrs_cblc_qty (잔고수량)
    orderable_qty: int # ord_psbl_qty (주문가능수량)
    avg_price: float   # pchs_avg_pric (매입평균가·USD)


def parse_holdings(output: list) -> tuple[UsHolding, ...]:
    rows: list[UsHolding] = []
    for item in output:
        if not isinstance(item, dict):
            continue
        symbol = str(item.get("ovrs_pdno") or "").strip().upper()
        qty = _i(item.get("ovrs_cblc_qty"))
        if not symbol or qty <= 0:  # 0 잔고 행은 보유 아님
            continue
        rows.append(UsHolding(
            symbol=symbol,
            qty=qty,
            orderable_qty=_i(item.get("ord_psbl_qty")),
            avg_price=_f(item.get("pchs_avg_pric")) or 0.0,
        ))
    return tuple(rows)


def fetch_holdings(
    client: KisReadOnlyClient, *, cano: str, acnt_prdt_cd: str, excd: str = "NASD"
) -> tuple[UsHolding, ...]:
    """해외 잔고 보유 조회(§2-E). excd="NASD"=미국전체(잔고선 코드 — 주문계와 또 다름·P-U5-5).
    TR_CRCY_CD="USD". KIS error 는 raise(보유 진실 손실을 '없음'으로 강등 금지 — boot HALT 입력)."""
    envelope = client.query(
        tr_id=US_BALANCE_TR_ID, path=US_BALANCE_PATH,
        params={
            "CANO": cano, "ACNT_PRDT_CD": acnt_prdt_cd, "OVRS_EXCG_CD": excd,
            "TR_CRCY_CD": "USD", "CTX_AREA_FK200": "", "CTX_AREA_NK200": "",
        },
    )
    output = envelope.get("output1")
    return parse_holdings(output) if isinstance(output, list) else ()


def probe_ccnl_reachable(client: KisReadOnlyClient, *, cano: str, acnt_prdt_cd: str,
                         start_yyyymmdd: str, end_yyyymmdd: str) -> bool:
    """라이브 점화 전 도달성 probe(read-only). True=조회 성공. 예외는 삼키고 False(진단용)."""
    try:
        fetch_fills(client, cano=cano, acnt_prdt_cd=acnt_prdt_cd,
                    start_yyyymmdd=start_yyyymmdd, end_yyyymmdd=end_yyyymmdd)
        return True
    except KisApiError as exc:
        logger.warning("us ccnl probe failed: %s", exc)
        return False
