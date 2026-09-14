"""#8 트레일 조임/보류 (pure · trade-inert).

문제: RUNNER 트레일은 후보가 current 보다 높으면 **항상** TRAIL 발화(``stop_manager.trail_stop``
→ max 조임만). 승자(ADD lean) 구간에서도 매 틱 조이면 숨 쉴 공간이 없다.

설계 prior (P-DYN 승자 레버 · raise-only 불변):
- **EXIT / HOLD** → 보류 금지(보호·기본 트레일 유지)
- **ADD** → 보류 허용(러너 여유) — 단 **danger zone** 이면 절대 보류 금지
  (price <= current_stop + danger_r*R → 조임 강제)
- 보류해도 stop 을 **내리지 않음**(후보 미적용 = 현상 유지 = raise-only 정합)

stop 기하 계산은 기존 ``trail_stop`` 몫. 이 모듈은 "이번 틱에 올릴지" 게이트만.
"""
from __future__ import annotations

import math

from stockbot.position.exit_forecast import ForecastLean

__all__ = [
    "should_defer_trail_raise",
]


def should_defer_trail_raise(
    *,
    lean: ForecastLean,
    candidate_stop: float,
    current_stop: float,
    last_price: float,
    per_share_risk: float,
    danger_r: float = 0.35,
    enabled: bool = True,
) -> bool:
    """True = 이번 틱 TRAIL 발화 보류(stop 유지).

    보류 조건(전부):
      ① enabled
      ② candidate > current (올릴 여지가 있을 때만 보류 의미)
      ③ lean == ADD
      ④ price 가 danger zone 밖 (current_stop + danger_r*R 위)
    """
    if not enabled:
        return False
    if not (
        math.isfinite(candidate_stop)
        and math.isfinite(current_stop)
        and candidate_stop > current_stop + 1e-12
    ):
        return False
    if lean is not ForecastLean.ADD:
        return False
    if not (
        math.isfinite(last_price)
        and last_price > 0
        and math.isfinite(per_share_risk)
        and per_share_risk > 0
        and math.isfinite(danger_r)
        and danger_r >= 0
    ):
        # 기하 불명 → 보류 금지(보호 우선 fail-closed on defer)
        return False
    danger_ceiling = current_stop + float(danger_r) * float(per_share_risk)
    return last_price > danger_ceiling
