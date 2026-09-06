"""EntryBand — 시나리오 leg 진입 구간 + worst-case 1R (EB-1, pure / trade-inert).

현재 설계 계약 = ``flow_V2/strategy/plan.md``과 ``flow_V2/entry/plan.md``.

롱 규약
=======
``plan_stop < best ≤ worst`` — best = 더 유리(낮은) 가격, worst = 마지노선(높은).
점 구간(구 entry1 only) = ``best == worst`` → 기존 거동에 가깝다.

1R (worst-case)
===============
``entry_ref_i = band.worst`` 로 ``build_tranche_plan`` 재사용(anti-martingale · 총 리스크 예산).
유리 체결 리스케일 = EB-5. 주문/발주 0.
"""
from __future__ import annotations

import math
from collections.abc import Sequence
from dataclasses import dataclass
from typing import Any

from trade.shared.quant.slippage import DEFAULT_MAX_PARTICIPATION_PCT, compute_liquidity_cap
from trade.shared.quant.tranche_plan import (
    TrancheLeg,
    TranchePlan,
    TrancheTrigger,
    build_tranche_plan,
)

__all__ = [
    "EntryBand",
    "EntryBandError",
    "RescaleResult",
    "apply_favorable_fill_to_sizing",
    "leg_worst_case_risk_krw",
    "point_band",
    "rescale_qty_favorable_fill",
    "rescale_qty_for_scenario_leg",
    "resolve_leg_band",
    "size_bands_worst_case_1r",
]


def leg_worst_case_risk_krw(qty: int, worst_entry: float, plan_stop: float) -> float:
    """단일 leg worst-case 1R 리스크(KRW) = ``qty*(worst_entry - plan_stop)``.

    ``size_bands_worst_case_1r`` 가 합산하는 per-leg 리스크(``TrancheLeg.risk_krw``)와 **동일 SSOT
    산식**을 재사용한다(이원화 0). 사다리 leg 무효화 후 살아남은 leg 기준으로 ``plan_risk_krw`` 를
    재계산할 때 쓴다. ``qty>=1``·``worst_entry>0``·``plan_stop < worst_entry`` 전제(위반 시 fail-loud).
    """
    return float(
        TrancheLeg(
            tranche_id=1, trigger_price=worst_entry, qty=qty,
            trigger=TrancheTrigger.IMMEDIATE,
        ).risk_krw(plan_stop)
    )


class EntryBandError(ValueError):
    """EntryBand 불변식 위반(fail-loud)."""


@dataclass(frozen=True)
class EntryBand:
    """단일 leg 진입 구간(순수·표시·사이징 입력)."""

    leg_id: int
    best: float
    worst: float
    weight: float = 1.0

    def __post_init__(self) -> None:
        if not (isinstance(self.leg_id, int) and not isinstance(self.leg_id, bool) and self.leg_id >= 1):
            raise EntryBandError(f"leg_id must be int >= 1, got {self.leg_id!r}")
        if not (math.isfinite(self.best) and self.best > 0.0):
            raise EntryBandError(f"best must be finite > 0, got {self.best!r}")
        if not (math.isfinite(self.worst) and self.worst > 0.0):
            raise EntryBandError(f"worst must be finite > 0, got {self.worst!r}")
        # 롱: best ≤ worst (점 구간 = 등호).
        if self.best > self.worst:
            raise EntryBandError(
                f"long band requires best <= worst, got best={self.best} worst={self.worst}"
            )
        if not (math.isfinite(self.weight) and self.weight > 0.0):
            raise EntryBandError(f"weight must be finite > 0, got {self.weight!r}")

    def is_point(self) -> bool:
        return self.best == self.worst

    def to_dict(self) -> dict[str, Any]:
        return {
            "leg_id": self.leg_id,
            "best": self.best,
            "worst": self.worst,
            "weight": self.weight,
        }

    @classmethod
    def from_dict(cls, d: dict[str, Any]) -> EntryBand:
        try:
            return cls(
                leg_id=int(d["leg_id"]),
                best=float(d["best"]),
                worst=float(d["worst"]),
                weight=float(d.get("weight", 1.0)),
            )
        except (KeyError, TypeError, ValueError) as exc:
            raise EntryBandError(f"corrupt EntryBand: {exc}") from exc


def point_band(leg_id: int, price: float, *, weight: float = 1.0) -> EntryBand:
    """점 구간(best=worst=price) — 구 entry1-only 호환."""
    return EntryBand(leg_id=leg_id, best=float(price), worst=float(price), weight=weight)


def resolve_leg_band(
    *,
    leg_id: int,
    worst: float,
    best: float | None = None,
    weight: float = 1.0,
) -> EntryBand:
    """worst 필수(집행 앵커) + best optional(None → 점 구간)."""
    b = float(worst) if best is None else float(best)
    return EntryBand(leg_id=leg_id, best=b, worst=float(worst), weight=weight)


def size_bands_worst_case_1r(
    bands: Sequence[EntryBand],
    *,
    plan_stop: float,
    risk_budget_krw: float,
    account_equity: float,
    plan_id: str = "band-plan",
    symbol: str = "X",
    created_at_utc: str = "1970-01-01T00:00:00+00:00",
    max_position_pct: float = 20.0,
) -> TranchePlan | None:
    """worst-case entry_ref 로 1R 사다리 수량(anti-martingale). 예산 불가면 None.

    ``bands`` 는 leg_id 오름차순·worst 가격 내림차순(leg1 최고가)이어야 한다.
    재사용 = ``build_tranche_plan`` (이원화 0).
    """
    if not bands:
        return None
    ordered = sorted(bands, key=lambda b: b.leg_id)
    prices = [b.worst for b in ordered]
    weights = [b.weight for b in ordered]
    # stop 기하: 모든 worst 위
    if not (math.isfinite(plan_stop) and plan_stop > 0.0):
        return None
    if any(not (plan_stop < p) for p in prices):
        return None
    return build_tranche_plan(
        plan_id=plan_id,
        symbol=symbol,
        ladder_prices=prices,
        plan_stop=plan_stop,
        total_risk_budget_krw=risk_budget_krw,
        account_equity=account_equity,
        created_at_utc=created_at_utc,
        max_position_pct=max_position_pct,
        weights=weights,
        first_is_immediate=True,
    )


@dataclass(frozen=True)
class RescaleResult:
    """EB-5 유리 체결 qty 리스케일 결과(순수·감사 가능)."""

    qty: int
    fill_price: float
    plan_stop: float
    residual_risk_krw: float
    risk_used_krw: float
    favorable: bool  # fill < band_worst (롱)
    capped_by: str | None  # None | "planned_qty" | "anti_martingale" | "notional" | "risk_budget"

    def __post_init__(self) -> None:
        if not (isinstance(self.qty, int) and not isinstance(self.qty, bool) and self.qty >= 0):
            raise EntryBandError(f"RescaleResult.qty must be int >= 0, got {self.qty!r}")


def rescale_qty_favorable_fill(
    *,
    fill_price: float,
    plan_stop: float,
    band_worst: float,
    risk_budget_krw: float,
    already_committed_risk_krw: float = 0.0,
    planned_qty: int | None = None,
    planned_qty_cap: int | None = None,
    max_notional_krw: float | None = None,
) -> RescaleResult | None:
    """EB-5: 롱 유리 체결 시 qty 상향 리스케일(1R 상한·anti-martingale·캡).

    설계 §4-3:
      residual_risk = budget - already_committed
      qty' = floor(residual_risk / (fill_price - plan_stop))
      qty' = min(qty', planned_qty_cap, notional_cap)
      **1R 상한 절대 초과 금지**

    규약:
      - 롱 유리 = ``fill_price < band_worst`` (마지노선보다 낮은 체결).
      - 비유리(fill ≥ worst) = 상향 금지; ``planned_qty`` 있으면 그 값(1R 재검증 후 축소만),
        없으면 residual 로 fill 기준 사이징(상향 아님·계획 없는 경로).
      - ``planned_qty_cap`` = anti-martingale·노출 상한(예: leg1 계획 qty · 상위 leg 비증가).
      - 기하 불능/예산 0 → None(honest no-size).
      - 반환 qty 에 대해 항상 ``qty*(fill-stop) ≤ residual_risk + 1e-9``.
    """
    if not all(
        math.isfinite(x) and x > 0.0
        for x in (fill_price, plan_stop, band_worst, risk_budget_krw)
    ):
        return None
    if not math.isfinite(already_committed_risk_krw) or already_committed_risk_krw < 0.0:
        return None
    if not (plan_stop < fill_price):
        return None  # long stop 계약
    residual = risk_budget_krw - already_committed_risk_krw
    if residual <= 0.0:
        return None
    per_share = fill_price - plan_stop
    if per_share <= 0.0:
        return None

    favorable = fill_price < band_worst
    # risk-budget raw qty
    qty_risk = math.floor(residual / per_share)
    if qty_risk < 1:
        return None

    qty = qty_risk
    capped_by: str | None = "risk_budget"

    if not favorable and planned_qty is not None:
        # 상향 금지: planned 을 상한(및 기본)으로 — 더 큰 risk-qty 로 올리지 않음
        if not (isinstance(planned_qty, int) and not isinstance(planned_qty, bool) and planned_qty >= 1):
            return None
        qty = min(qty_risk, planned_qty)
        capped_by = "planned_qty" if qty < qty_risk else "risk_budget"
        # planned 없으면 fill 기준 1R 만 (상향 개념 없음)

    # anti-martingale / planned cap (상·하한 공통)
    if planned_qty_cap is not None:
        if not (
            isinstance(planned_qty_cap, int)
            and not isinstance(planned_qty_cap, bool)
            and planned_qty_cap >= 1
        ):
            return None
        if qty > planned_qty_cap:
            qty = planned_qty_cap
            capped_by = "anti_martingale"

    # notional cap
    if max_notional_krw is not None:
        if not (math.isfinite(max_notional_krw) and max_notional_krw > 0.0):
            return None
        qty_notional = math.floor(max_notional_krw / fill_price)
        if qty_notional < 1:
            return None
        if qty > qty_notional:
            qty = qty_notional
            capped_by = "notional"

    if qty < 1:
        return None

    risk_used = qty * per_share
    # 1R 불변식(부동소수 여유)
    if risk_used > residual + 1e-6:
        # 이론상 floor 로 불가 — 방어적 1주 축소
        while qty >= 1 and qty * per_share > residual + 1e-6:
            qty -= 1
            capped_by = "risk_budget"
        if qty < 1:
            return None
        risk_used = qty * per_share

    return RescaleResult(
        qty=qty,
        fill_price=float(fill_price),
        plan_stop=float(plan_stop),
        residual_risk_krw=float(residual),
        risk_used_krw=float(risk_used),
        favorable=favorable,
        capped_by=capped_by,
    )


def apply_favorable_fill_to_sizing(
    *,
    qty: int,
    entry_price: float,
    stop_loss: float,
    band_worst: float | None,
    account_equity: float,
    risk_per_trade_pct: float,
    risk_multiplier: float = 1.0,
    max_position_pct: float = 20.0,
    already_committed_risk_krw: float = 0.0,
    planned_qty_cap: int | None = None,
    avg_daily_turnover_krw: float | None = None,
    max_participation_pct: float = DEFAULT_MAX_PARTICIPATION_PCT,
) -> tuple[int, str | None]:
    """EB-6 live/shadow 사이징 파리티: sizer 결과 qty 를 유리 체결 리스케일로 재검증.

    Returns ``(new_qty, capped_by|None)``. band_worst 부재·비유리·리스케일 불능이면
    입력 qty 유지(단 1R 상한 재클램프는 rescale 내부). new_qty 가 0이면 호출부가 no-entry 처리.

    ``avg_daily_turnover_krw`` (2026-09-06): 주어지면 notional 상한에 **ADV 참여율 상한**을 min 으로
    함께 건다. 사이저가 이미 clip 한 수량이라도 유리 체결 리스케일은 1R 예산 안에서 수량을 **올릴 수**
    있어, 여기서 같은 상한을 다시 걸지 않으면 상한이 이 경로로 새어 나간다(§3-J latent). None/비유한
    = ADV 부재 → 기존 notional 상한만(구 호출부 byte-identical).
    """
    if band_worst is None or not (math.isfinite(band_worst) and band_worst > 0):
        return qty, None
    if not (isinstance(qty, int) and not isinstance(qty, bool) and qty >= 1):
        return qty, None
    if not (
        math.isfinite(account_equity)
        and account_equity > 0
        and math.isfinite(risk_per_trade_pct)
        and risk_per_trade_pct > 0
        and math.isfinite(risk_multiplier)
        and risk_multiplier > 0
    ):
        return qty, None
    budget = account_equity * risk_per_trade_pct / 100.0 * risk_multiplier
    notional_cap = account_equity * max_position_pct / 100.0
    participation_bound = False
    if avg_daily_turnover_krw is not None and (
        math.isfinite(avg_daily_turnover_krw) and avg_daily_turnover_krw > 0.0
    ):
        liq = compute_liquidity_cap(
            notional_cap, avg_daily_turnover_krw, max_participation_pct=max_participation_pct
        )
        participation_bound = liq.capped_notional_krw < notional_cap
        notional_cap = liq.capped_notional_krw
    res = rescale_qty_favorable_fill(
        fill_price=entry_price,
        plan_stop=stop_loss,
        band_worst=float(band_worst),
        risk_budget_krw=budget,
        already_committed_risk_krw=already_committed_risk_krw,
        planned_qty=qty if entry_price >= float(band_worst) else None,
        planned_qty_cap=planned_qty_cap,
        max_notional_krw=notional_cap,
    )
    if res is None:
        return qty, None
    # 1R/notional 절대 상한: rescale 결과가 항상 권위. 유리면 상향·축소 모두 허용,
    # 비유리도 축소 허용(상향 금지 계약은 rescale_qty_favorable_fill 이 planned_qty 로 이미 집행).
    # 구 구현 버그(Grok HIGH): 유리일 때 입력 qty 유지 → 과대 qty 의 1R 초과 가능.
    if res.qty != qty:
        # notional 상한이 참여율에서 왔으면 라벨도 그렇게 낸다 — 왜 줄었는지가 사유로 남아야 한다.
        cap = res.capped_by or "favorable_fill_rescale"
        if participation_bound and cap == "notional":
            cap = "participation"
        return res.qty, cap
    return qty, None


def rescale_qty_for_scenario_leg(
    rec: object,
    *,
    fill_price: float,
    risk_budget_krw: float,
    leg: int = 1,
    already_committed_risk_krw: float = 0.0,
    max_notional_krw: float | None = None,
    anti_martingale_cap: int | None = None,
) -> RescaleResult | None:
    """EB-5: ScenarioRecord leg1/2 계획 필드 + band 로 유리 체결 리스케일.

    leg=1 → entry1/plan_qty_leg1 · leg=2 → entry2/plan_qty_leg2.
    ``anti_martingale_cap`` 미지정 시 leg2 는 plan_qty_leg1 을 캡으로(비증가 prior).
    plan_qty 부재 = planned 없이 residual 사이징만.
    """
    if leg not in (1, 2):
        raise EntryBandError(f"leg must be 1 or 2, got {leg!r}")
    stop = getattr(rec, "stop", None)
    if leg == 1:
        band = rec.leg1_band() if hasattr(rec, "leg1_band") else None
        planned = getattr(rec, "plan_qty_leg1", None)
        worst = band.worst if band is not None else getattr(rec, "entry1", None)
    else:
        band = rec.leg2_band() if hasattr(rec, "leg2_band") else None
        if band is None:
            return None
        planned = getattr(rec, "plan_qty_leg2", None)
        worst = band.worst
        if anti_martingale_cap is None:
            anti_martingale_cap = getattr(rec, "plan_qty_leg1", None)
    if stop is None or worst is None:
        return None
    return rescale_qty_favorable_fill(
        fill_price=fill_price,
        plan_stop=float(stop),
        band_worst=float(worst),
        risk_budget_krw=risk_budget_krw,
        already_committed_risk_krw=already_committed_risk_krw,
        planned_qty=planned if isinstance(planned, int) else None,
        planned_qty_cap=anti_martingale_cap,
        max_notional_krw=max_notional_krw,
    )
