"""US equity tick size (SEC Rule 612 sub-penny rule) — align $ prices to the valid quote grid.

근거(1차 출처, 2026-07-12 조사 — ``us_flow/shared/research.md`` Ⅱ):
  - 17 CFR 242.612: 호가 >= $1.00 → 최소 증분 $0.01, < $1.00 → $0.0001. 거래소는 서브페니
    지정가를 display/rank/accept 자체를 거부하므로 제출 전 자체 라운딩이 필수다.
  - 2024-09 채택된 $0.005 틱 개정은 컴플라이언스가 2027-11 첫 영업일로 재연장(2026-06-11 SEC
    exemptive order 34-105656) + Rule 612 자체 재검토 지시 → 현행 코드는 2단 밴드만 구현한다
    (선제 분기 = 미시행 규정 날조, 원칙 A).

| 가격대($)   | 호가단위($) |
|-------------|------------|
| < 1.00      | 0.0001     |
| >= 1.00     | 0.01       |

경계는 lower-inclusive(정확히 $1.00 → $0.01). $1.00은 0.0001의 배수이기도 하므로 경계로
라운딩해도 항상 유효가다(KR 밴드 경계 공배수 규약 동형). 반환은 float($ 소수 — KR의 정수 원과
달리 US 호가는 소수)이며, FP 오차는 ``Decimal(str(price))`` 정확 산술로 차단한다(150.03 같은
이진 비표현 값이 floor에서 한 틱 미끄러지는 사고 방지).

범위: **US 보통주/ETF 공통 그리드**. ⚠️ 최종 권위 = KIS 해외주문 창구 수용 여부(거부 vs 자동
라운딩 미확정 — U5 실주문 probe, research Ⅱ UNCERTAIN ③). 순수(stdlib only)·외부 의존 0.
"""
from __future__ import annotations

import math
from decimal import ROUND_CEILING, ROUND_FLOOR, ROUND_HALF_UP, Decimal

_SUBPENNY_BOUND = 1.00          # price < $1.00 → sub-penny grid
_TICK_GE_1 = Decimal("0.01")
_TICK_LT_1 = Decimal("0.0001")

_VALID_DIRECTIONS = ("down", "up", "nearest")

_ROUNDING = {
    "down": ROUND_FLOOR,      # 매수 LIMIT — 원하는 매수가를 넘지 않게 내림. 보수.
    "up": ROUND_CEILING,      # 매도 LIMIT/TP — 원하는 매도가를 낮추지 않게 올림.
    "nearest": ROUND_HALF_UP,  # 가장 가까운 유효가(half-up, 결정론 — KR floor(q+0.5) 동형)
}


def _require_positive_finite(price: float, name: str = "price") -> None:
    if (
        not isinstance(price, (int, float))
        or isinstance(price, bool)
        or not math.isfinite(price)
        or price <= 0
    ):
        raise ValueError(f"{name} must be a finite positive number, got {price!r}")


def _tick_decimal(price: float) -> Decimal:
    return _TICK_GE_1 if price >= _SUBPENNY_BOUND else _TICK_LT_1


def us_tick_size(price: float) -> float:
    """price($)에 적용되는 Rule 612 호가단위($). price는 finite·>0(아니면 ValueError — silent 0 금지)."""
    _require_positive_finite(price)
    return float(_tick_decimal(price))


def round_to_us_tick(price: float, direction: str = "nearest") -> float:
    """price를 유효 US 호가 격자($ 소수)로 정렬.

    direction:
      "down"    매수 LIMIT — floor. "up" 매도 LIMIT/TP — ceil. "nearest" half-up(결정론).

    밴드 선택은 입력가 기준(kr_tick 동형): $0.9999를 up 하면 $1.00(양 그리드 공통 유효가)까지만
    오를 수 있고 경계 위 $0.01 그리드로 건너뛰지 않는다. price<=0/비유한 → ValueError(주문경로
    조용한 clip/0 금지). 산술은 Decimal(str(price)) — 이진 FP 오차로 한 틱 미끄러지지 않는다.
    """
    _require_positive_finite(price)
    if direction not in _VALID_DIRECTIONS:
        raise ValueError(f"direction must be one of {_VALID_DIRECTIONS}, got {direction!r}")
    tick = _tick_decimal(price)
    q = (Decimal(str(price)) / tick).to_integral_value(rounding=_ROUNDING[direction])
    return float(q * tick)


def is_us_tick_aligned(price: float) -> bool:
    """price가 이미 유효 US 호가 격자 위인가(해당 밴드 tick의 정확한 배수). price<=0/비유한 → False."""
    if (
        not isinstance(price, (int, float))
        or isinstance(price, bool)
        or not math.isfinite(price)
        or price <= 0
    ):
        return False
    return Decimal(str(price)) % _tick_decimal(price) == 0
