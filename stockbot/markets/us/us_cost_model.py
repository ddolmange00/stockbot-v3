"""US cash-equity round-trip cost model — single source of truth (KrCostModel의 미장 자매, U1).

같은 이유로 ``trade/shared/quant/``에 산다: 가상 체결의 비용은 shadow 체결 경로와 측정 경로
양쪽에서 동일 산식으로 감산돼야 한다(이원화 금지). ``KrCostModel``과의 호환은 **부분적**이다
(정직 표기 — 검수 2026-07-12): ``slippage_pct``만 진짜 duck-호환이고 ``round_trip_pct``는 TAF가
per-share라 ``price`` 키워드가 필수 = drop-in 아님. 다형 소비가 필요해지는 시점(U4, KR shadow
스택 주입)에 공통 Protocol로 통일한다(선제 추상화 금지 — us_flow/shared/plan.md U1 잔여 ①).

US cash market cost components (요율 1차출처 = ``us_flow/shared/research.md`` Ⅱ, 2026-07-12):
  - commission: % of notional, BOTH sides — KIS 미국 온라인 위탁수수료 0.25%(공식 페이지).
  - SEC Section 31 fee: % of SELL notional only — $20.60/백만 = 0.00206% (2026-04-04 발효,
    KIS 공식 페이지 "매도 시 0.00206%" 전가 명시).
  - FINRA TAF: per-SHARE fee, SELL only — $0.000195/주, per-trade cap $9.79 (2026-01-01 발효).
    KIS의 고객 전가 여부는 미확정(research Ⅱ UNCERTAIN ②) → 보수적으로 포함(과대비용 = 안전
    방향). 실거래 전환 probe에서 정산내역과 대조해 확정한다.
  - slippage: bps of price, per MARKET fill side. LIMIT fills take none — US 설계는 limit-only
    진입(us_flow/plan.md §0)이라 진입측은 보통 0. 5.0bps는 KR 동형 to-be-tuned prior.

Pure: stdlib only, no upward imports (trade/shared dependency rule).
"""
from __future__ import annotations

import math
from dataclasses import dataclass

from stockbot.shared.quant._numeric import _finite_nonneg


@dataclass(frozen=True)
class UsCostModel:
    """US cash-equity transaction cost rates (single source — shadow/측정 양 경로 공용).

    ``commission_rate_pct`` / ``sec_fee_rate_pct`` are in PERCENT of notional;
    ``taf_per_share_usd`` / ``taf_cap_per_trade_usd`` are USD; ``slippage_bps`` is in BASIS
    POINTS of price. All non-negative finite.
    """

    commission_rate_pct: float = 0.25       # both sides, % of notional — KIS US 온라인 요율
    sec_fee_rate_pct: float = 0.00206       # SELL only, % of notional — $20.60/1M, 2026-04-04~
    taf_per_share_usd: float = 0.000195     # SELL only, $ per share — FINRA TAF 2026-01-01~
    taf_cap_per_trade_usd: float = 9.79     # TAF per-trade cap — FINRA Schedule A 2026
    slippage_bps: float = 5.0               # per MARKET side, bps of price (KR 동형 prior)

    def __post_init__(self) -> None:
        for name in (
            "commission_rate_pct",
            "sec_fee_rate_pct",
            "taf_per_share_usd",
            "taf_cap_per_trade_usd",
            "slippage_bps",
        ):
            v = getattr(self, name)
            if not _finite_nonneg(v):
                raise ValueError(f"{name} must be a finite number >= 0, got {v!r}")

    def slippage_pct(self) -> float:
        """Per-side MARKET slippage as % of price (bps → %)."""
        return self.slippage_bps / 100.0

    def round_trip_pct(
        self,
        *,
        price: float,
        market_entry: bool = False,
        market_exit: bool = True,
    ) -> float:
        """Round-trip cost as % of notional for a buy→sell cycle at ``price``.

        commission(both sides) + SEC fee(sell) + TAF(sell, per-share → % 환산에 ``price`` 필수)
        + slippage on each MARKET side. ``market_entry`` 기본 False = limit-only 진입 설계 반영
        (LIMIT leg은 slippage 없음 — KrCostModel 규약 동형).

        FIRST-ORDER additive approximation (KR 동형): TAF cap은 여기서 무시한다 — cap은 비용을
        낮추기만 하므로 screening 관점에서 보수적. 정확한 실현 비용은
        :func:`realized_costs_usd` (cap 반영)를 쓴다.
        """
        if not isinstance(price, (int, float)) or isinstance(price, bool) or (
            not math.isfinite(price) or price <= 0
        ):
            raise ValueError(f"price must be a finite positive number, got {price!r}")
        commission = self.commission_rate_pct * 2.0
        sec_fee = self.sec_fee_rate_pct
        taf_pct = self.taf_per_share_usd / price * 100.0
        slip = self.slippage_pct()
        slippage = slip * ((1.0 if market_entry else 0.0) + (1.0 if market_exit else 0.0))
        return commission + sec_fee + taf_pct + slippage


# Module-level default so callers get the same numbers without re-deriving them.
DEFAULT_US_COST = UsCostModel()


def realized_costs_usd(
    entry_price: float, exit_price: float, qty: int, model: UsCostModel
) -> tuple[float, float, float]:
    """(commission both-sides, SEC fee sell-side, TAF sell-side) in USD, one long round-trip leg.

    commission = rate% * (entry_notional + exit_notional); SEC fee = rate% * exit_notional;
    TAF = min(qty * per_share, per-trade cap) — SELL only. Slippage is NOT charged here — it is
    internalized in the fill prices (KrCostModel ``realized_costs_krw`` 규약 동형: 이중계상 금지).

    NB: partial closes — commission/SEC fee는 notional 선형이라 leg 합 = 총량 1회 호출과 동일하나,
    **TAF cap은 per-trade**라 분할 매도가 많을수록 cap 혜택이 줄어 leg 합 >= 총량 1회. 호출자는
    실제 매도 체결 단위로 이 함수를 불러야 정직하다(선형 가정 금지 — KR과 다른 점).
    """
    entry_notional = entry_price * qty
    exit_notional = exit_price * qty
    commission = (model.commission_rate_pct / 100.0) * (entry_notional + exit_notional)
    sec_fee = (model.sec_fee_rate_pct / 100.0) * exit_notional
    taf = min(qty * model.taf_per_share_usd, model.taf_cap_per_trade_usd)
    return commission, sec_fee, taf


def realized_net_usd(
    entry_price: float, exit_price: float, qty: int, model: UsCostModel
) -> float:
    """Net realized P&L (USD, long) = gross - commission - SEC fee - TAF.

    ``gross = qty * (exit_price - entry_price)``; costs from :func:`realized_costs_usd`.
    Slippage internalized in fills (not subtracted). 환율 축은 여기 없음 — USD 순손익이며
    KRW 환산·환리스크는 측정 스탬프의 별도 축(us_flow/research.md §7-4).
    """
    gross = qty * (exit_price - entry_price)
    commission, sec_fee, taf = realized_costs_usd(entry_price, exit_price, qty, model)
    return gross - commission - sec_fee - taf


def buy_cost_usd(price: float, qty: int, model: UsCostModel) -> float:
    """One-side BUY 비용(USD) = commission only (SEC fee·TAF 는 SELL-only). 라이브 현금원장이
    체결마다 편측 비용을 차감할 때 사용(round-trip realized_costs_usd 와 정합 — 매수측 몫)."""
    return (model.commission_rate_pct / 100.0) * price * qty


def sell_cost_usd(price: float, qty: int, model: UsCostModel) -> float:
    """One-side SELL 비용(USD) = commission + SEC fee + TAF(per-trade cap·분할매도 단위 호출).

    TAF cap 은 per-trade 라 매 매도 체결 단위로 호출해야 정직하다(realized_costs_usd docstring 규약)."""
    notional = price * qty
    commission = (model.commission_rate_pct / 100.0) * notional
    sec_fee = (model.sec_fee_rate_pct / 100.0) * notional
    taf = min(qty * model.taf_per_share_usd, model.taf_cap_per_trade_usd)
    return commission + sec_fee + taf
