"""KIS raw-response parsers (Phase 5D-2b-1). Field names LIVE-CONFIRMED by a
controlled paper probe on 2026-05-29 (fixtures under tests/fixtures/kis/).

KEY PAPER FINDINGS (these shape the reconciler's broker-view source in b2/b3):

  1. inquire-daily-ccld output1 (per-order execution ROWS) stays EMPTY in KIS
     모의투자 even AFTER a confirmed fill (observed on the fill day, incl. post-
     close). Only output2 AGGREGATE reflects fills (tot_ord_qty/tot_ccld_qty/...).
     => paper has NO per-order execution-row source.
  2. 정정취소가능주문조회 (inquire-psbl-rvsecncl) is NOT provided in 모의투자
     ("모의투자에서는 해당업무가 제공되지 않습니다"). => no pending-order inquiry in paper.
  3. inquire-balance output1 RELIABLY reflects holdings after a fill, confirmed
     against a real 1-share fill (pdno/hldg_qty/pchs_avg_pric/prpr).

Therefore the AUTHORITATIVE paper fill signal is the BALANCE holding, not a
per-order daily-ccld row (prod-only). The reconciler's paper broker-view (b2/b3)
infers an order's fill from the balance holding for its symbol plus the daily-ccld
output2 aggregate; this module provides the confirmed low-level parsers only.

All parsers are pure and tolerant: KIS sends numbers as strings (commas, blanks,
even "-nan" for an undefined average) — never crash, map unusable values to None.
"""
from __future__ import annotations

import math
from dataclasses import dataclass


class BalanceParseError(Exception):
    """A balance holding row is malformed in a way that would corrupt cost basis.

    Raised instead of silently defaulting (the V2-style accumulating-error trap):
    a held position whose purchase price cannot be parsed must surface LOUDLY so
    the caller fails closed (halt new entries + alert) rather than trading on a
    fabricated 0 cost basis.
    """


class OrderExecutionParseError(Exception):
    """An exact ODNO row cannot safely establish cumulative order fate."""


def _to_float(value: object) -> float | None:
    if value is None:
        return None
    s = str(value).replace(",", "").strip()
    if not s:
        return None
    try:
        return float(s)
    except ValueError:
        return None


def _finite_or_none(value: float | None) -> float | None:
    # KIS sends "-nan" / "nan" for an undefined average price; float() parses
    # those to nan WITHOUT raising, so guard finiteness explicitly.
    if value is None or not math.isfinite(value):
        return None
    return value


def _to_int(value: object) -> int:
    f = _to_float(value)
    return int(f) if f is not None and math.isfinite(f) else 0


@dataclass(frozen=True)
class Holding:
    """One held position from inquire-balance output1 (read-only view)."""

    symbol: str          # pdno
    qty: int             # hldg_qty
    avg_price: float     # pchs_avg_pric
    current_price: float | None  # prpr


@dataclass(frozen=True)
class OrderExecution:
    """One ODNO-keyed execution row from inquire-daily-ccld (prod authority)."""

    order_no: str
    order_qty: int
    filled_qty: int
    remaining_qty: int
    avg_fill_price: float | None
    cancelled: bool


def parse_order_execution(payload: dict, order_no: str) -> OrderExecution | None:
    """Return the exact ODNO row; never fall back to account aggregates."""
    for row in payload.get("output1") or []:
        if not isinstance(row, dict) or str(row.get("odno", "")).strip() != order_no:
            continue
        quantities: dict[str, int] = {}
        for field in ("ord_qty", "tot_ccld_qty", "rmn_qty"):
            raw = row.get(field)
            value = _finite_or_none(_to_float(raw))
            if value is None or value < 0 or not value.is_integer():
                raise OrderExecutionParseError(
                    f"ODNO {order_no} has unusable {field}={raw!r}"
                )
            quantities[field] = int(value)
        ordered = quantities["ord_qty"]
        filled = quantities["tot_ccld_qty"]
        remaining = quantities["rmn_qty"]
        if filled > ordered or remaining > ordered or filled + remaining > ordered:
            raise OrderExecutionParseError(
                f"ODNO {order_no} has inconsistent qty ordered={ordered} "
                f"filled={filled} remaining={remaining}"
            )
        avg = _finite_or_none(_to_float(row.get("avg_prvs")))
        if filled > 0 and (avg is None or avg <= 0):
            raise OrderExecutionParseError(
                f"ODNO {order_no} filled={filled} has unusable avg_prvs={row.get('avg_prvs')!r}"
            )
        return OrderExecution(
            order_no=order_no,
            order_qty=ordered,
            filled_qty=filled,
            remaining_qty=remaining,
            avg_fill_price=avg if avg is not None and avg > 0 else None,
            cancelled=str(row.get("cncl_yn", "")).strip().upper() == "Y",
        )
    return None


def parse_balance_holdings(payload: dict) -> list[Holding]:
    """Parse non-zero holdings from an inquire-balance response (output1).

    Skips zero-qty and symbol-less(패딩) rows. Field names confirmed against a real 빙그레 fill.

    SB-4 티켓(qty 0 날조 제거): 심볼이 **있는** 보유행의 ``hldg_qty`` 가 판독 불가(결측·쓰레기·
    비정수·음수)인데 0 으로 날조하면 그 실보유가 목록에서 조용히 사라진다 — reconcile/ownership 이
    "미보유"로 오판하는 침묵 실패. ``pchs_avg_pric`` 과 같은 정책으로 fail-closed(raise) 한다.
    심볼 검사가 먼저라 KIS 가 빈 패딩 행(전 필드 공백)을 보내도 여기 걸리지 않는다.
    """
    rows = payload.get("output1") or []
    holdings: list[Holding] = []
    for row in rows:
        if not isinstance(row, dict):
            continue
        symbol = str(row.get("pdno", "")).strip()
        if not symbol:
            continue  # 심볼 없는 행 = 보유행 아님(빈 패딩) — 정당한 스킵
        raw_qty = row.get("hldg_qty")
        qty_f = _finite_or_none(_to_float(raw_qty))
        if qty_f is None or qty_f < 0 or qty_f != int(qty_f):
            raise BalanceParseError(
                f"holding {symbol} has unusable hldg_qty={raw_qty!r}"
            )
        qty = int(qty_f)
        if qty == 0:
            continue  # 명시적 0 보유(예: 전량 매도 직후 잔행) — 정당한 스킵
        # A held position MUST have a usable purchase price; defaulting a missing
        # one to 0.0 would silently corrupt cost basis (and every P&L/R derived
        # from it). Surface the anomaly instead — the caller fails closed.
        avg = _finite_or_none(_to_float(row.get("pchs_avg_pric")))
        if avg is None or avg < 0:
            raise BalanceParseError(
                f"holding {symbol} qty={qty} has unusable pchs_avg_pric="
                f"{row.get('pchs_avg_pric')!r}"
            )
        holdings.append(
            Holding(
                symbol=symbol,
                qty=qty,
                avg_price=avg,
                current_price=_to_float(row.get("prpr")),
            )
        )
    return holdings


def parse_account_equity(payload: dict) -> float | None:
    """Parse the total account equity from an inquire-balance response (output2 summary).

    KIS returns the account aggregate as ``output2`` — a list whose first element holds
    ``tot_evlu_amt`` (총평가금액 = cash + position valuations = the account's total value) and
    ``dnca_tot_amt`` (예수금 = deposit/cash). The equity denominator the daily-loss MTM gate and
    the position sizer need is ``tot_evlu_amt`` (field name from the V2 KIS adapter, the same
    proven-field source as the order client — live-confirm with the read probe).

    Tolerant + non-fatal (unlike the holdings parser): an absent / empty output2 or an unparseable
    value returns ``None`` so the caller falls back to its injected equity (the gate degrades to
    inert, never crashes or trades on a fabricated equity). A non-positive equity also returns None
    (a degenerate/empty account cannot be a sizing or loss-limit denominator).
    """
    rows = payload.get("output2") or []
    if not isinstance(rows, list) or not rows or not isinstance(rows[0], dict):
        return None
    equity = _finite_or_none(_to_float(rows[0].get("tot_evlu_amt")))
    if equity is None or equity <= 0:
        return None
    return equity


@dataclass(frozen=True)
class AccountCash:
    """Cash / deposit fields from inquire-balance output2 summary (read-only, KRW).

    These are the deposit + settlement projections KIS returns alongside ``tot_evlu_amt``
    (the equity ``parse_account_equity`` reads from the SAME output2[0]). Field names confirmed
    against ``tests/fixtures/kis/inquire_balance_with_holding.json`` (a real paper account with a
    small holding) and the live read probe.

    ``deposit_cash_krw`` (dnca_tot_amt = 예수금총금액) is the gross deposit/cash. The settlement
    projections (nxdy/prvs) differ from it by unsettled T+2 receivables. ⚠️ This is the
    cash-accounting FOUNDATION (sourced + observed), NOT yet an order-sizing gate: the
    broker-AUTHORITATIVE orderable cash (주문가능현금 = ``ord_psbl_cash``) lives in a SEPARATE
    inquire-psbl-order call (live-probe-confirmed ABSENT from inquire-balance) — wiring that as a
    capital-pool buying-power cap is the watchlist/scale-in design's job (probe-gated). No field is
    relabeled as "orderable" here (원칙 A — don't claim a semantic the probe hasn't confirmed).
    """

    deposit_cash_krw: float          # dnca_tot_amt — 예수금총금액 (gross deposit/cash)
    settle_next_day_krw: float | None  # nxdy_excc_amt — 익일정산금액 (D+1 projected settled cash)
    settle_prvs_krw: float | None      # prvs_rcdl_excc_amt — 가수도정산금액 (provisional settlement)


def parse_account_cash(payload: dict) -> AccountCash | None:
    """Parse the cash/deposit summary from an inquire-balance response (output2[0]).

    Tolerant + non-fatal (like ``parse_account_equity``): absent/empty/unparseable output2 → None
    so a caller degrades to "cash unknown" rather than fabricating a number. ``deposit_cash_krw``
    (dnca_tot_amt) is REQUIRED + must be finite and >= 0 (cash CAN legitimately be 0, unlike the
    equity denominator) — an absent/negative/NaN deposit returns None (the whole cash view is
    untrustworthy). The settlement projections are SUPPLEMENTARY: each is None individually when
    absent/unparseable, never failing the whole parse.
    """
    rows = payload.get("output2") or []
    if not isinstance(rows, list) or not rows or not isinstance(rows[0], dict):
        return None
    row = rows[0]
    deposit = _finite_or_none(_to_float(row.get("dnca_tot_amt")))
    if deposit is None or deposit < 0:
        return None
    return AccountCash(
        deposit_cash_krw=deposit,
        settle_next_day_krw=_finite_or_none(_to_float(row.get("nxdy_excc_amt"))),
        settle_prvs_krw=_finite_or_none(_to_float(row.get("prvs_rcdl_excc_amt"))),
    )


@dataclass(frozen=True)
class CcldSummary:
    """inquire-daily-ccld output2 AGGREGATE — the only fill signal daily-ccld
    surfaces in paper (per-order output1 rows stay empty there).
    """

    total_ordered: int          # tot_ord_qty
    total_filled: int           # tot_ccld_qty
    total_filled_amount: float  # tot_ccld_amt
    avg_fill_price: float | None  # pchs_avg_pric ("-nan" -> None)


def parse_ccld_summary(payload: dict) -> CcldSummary | None:
    """Parse the daily-ccld aggregate (output2). Returns None if absent.

    output2 is a dict for daily-ccld (a list elsewhere); handle both.
    """
    o2 = payload.get("output2")
    if isinstance(o2, list):
        o2 = o2[0] if o2 else None
    if not isinstance(o2, dict):
        return None
    if "tot_ord_qty" not in o2 and "tot_ccld_qty" not in o2:
        return None
    return CcldSummary(
        total_ordered=_to_int(o2.get("tot_ord_qty")),
        total_filled=_to_int(o2.get("tot_ccld_qty")),
        total_filled_amount=_to_float(o2.get("tot_ccld_amt")) or 0.0,
        avg_fill_price=_finite_or_none(_to_float(o2.get("pchs_avg_pric"))),
    )
