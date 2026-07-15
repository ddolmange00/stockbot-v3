"""EntryBand — 시나리오 leg 진입 구간 + worst-case 1R (EB-1, pure / trade-inert).

설계 SSOT = ``flow_V2/strategy/plan_entry_band_invalidation.md`` §2·§4-1·§6.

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

from trade.shared.quant.tranche_plan import TranchePlan, build_tranche_plan

__all__ = [
    "EntryBand",
    "EntryBandError",
    "point_band",
    "resolve_leg_band",
    "size_bands_worst_case_1r",
]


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
