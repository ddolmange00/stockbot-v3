"""KRX 호가가격단위(tick size) — KR 보통주 가격을 유효 호가 격자에 정렬.

근거(1차/권위 출처 교차검증, 2026-06-13):
  - 2023-01-25 시행 호가단위 개편(한국거래소). 코스피·코스닥·코넥스·NXT(Nexttrade) **동일 격자로 일원화**.
  - Samsung POP 개편 공지(원문) + Hanwha 호가가격단위 안내가 아래 표로 정확히 수렴(독립 2 출처).
  - KRX 영문 global guide PDF는 구(pre-2023) 표 + 일일제한 15% 오기(현 ±30%, 2015-06-15 이후)라 stale → 미채택.

| 가격대(원)            | 호가단위(원) |
|-----------------------|------------|
| < 2,000               | 1          |
| 2,000 ~ < 5,000       | 5          |
| 5,000 ~ < 20,000      | 10         |
| 20,000 ~ < 50,000     | 50         |
| 50,000 ~ < 200,000    | 100        |
| 200,000 ~ < 500,000   | 500        |
| >= 500,000            | 1,000      |

경계는 lower-inclusive(정확히 2,000원 → 5원 단위). 모든 경계값은 인접 두 밴드 tick의 공배수라 경계로
라운딩해도 유효가다(예: 20,000은 10·50 공배수, 200,000은 100·500, 500,000은 500·1,000).

범위: **KR 보통주**. ETF/ETN/ELW(5원 정액)·기타 상품은 별도(V3 universe는 보통주). ⚠️ **최종 권위 = KIS API
수용 여부**: 문서 수렴은 높은 신뢰이나 broker 실수용은 live probe(`scripts/probe_kis_tick.py`)로 확정 후
라이브 주문경로에 적용한다(원칙 A). 이 모듈은 순수(stdlib only)·외부 의존 0.
"""
from __future__ import annotations

import math

# (upper_exclusive_won, tick_won) — price < upper 면 해당 tick. 마지막 밴드는 +inf(상한 없음).
_KR_STOCK_TICK_BANDS: tuple[tuple[float, int], ...] = (
    (2_000, 1),
    (5_000, 5),
    (20_000, 10),
    (50_000, 50),
    (200_000, 100),
    (500_000, 500),
    (math.inf, 1_000),
)

_VALID_DIRECTIONS = ("down", "up", "nearest")


def _require_positive_finite(price: float, name: str = "price") -> None:
    if (
        not isinstance(price, (int, float))
        or isinstance(price, bool)
        or not math.isfinite(price)
        or price <= 0
    ):
        raise ValueError(f"{name} must be a finite positive number, got {price!r}")


def kr_tick_size(price: float) -> int:
    """price(원)에 적용되는 KRX 호가단위(원). price는 finite·>0(아니면 ValueError — silent 0 금지)."""
    _require_positive_finite(price)
    for upper, tick in _KR_STOCK_TICK_BANDS:
        if price < upper:
            return tick
    return _KR_STOCK_TICK_BANDS[-1][1]  # unreachable(inf 밴드가 커버), 방어적 반환


def round_to_kr_tick(price: float, direction: str = "nearest") -> int:
    """price를 유효 KRX 호가 격자(정수 원)로 정렬.

    direction:
      "down"    매수 LIMIT — 원하는 매수가를 넘지 않게 내림(floor). KR 매수 보수.
      "up"      매도 LIMIT/TP — 원하는 매도가를 낮추지 않게 올림(ceil).
      "nearest" 가장 가까운 유효가(half-up, 결정론).

    경계 교차(예: 19,998 →up→ 20,000)는 경계값이 인접 tick 공배수라 항상 유효가다(docstring).
    price<=0/비유한 → ValueError(주문경로에서 조용한 clip/0 금지). 반환은 정수 원(KR 호가는 정수).
    """
    tick = kr_tick_size(price)  # price 검증 포함
    q = price / tick
    if direction == "down":
        n = math.floor(q)
    elif direction == "up":
        n = math.ceil(q)
    elif direction == "nearest":
        n = math.floor(q + 0.5)  # half-up(round()의 banker's rounding 회피 = 결정론)
    else:
        raise ValueError(f"direction must be one of {_VALID_DIRECTIONS}, got {direction!r}")
    return int(n * tick)


def is_kr_tick_aligned(price: float) -> bool:
    """price가 이미 유효 KRX 호가 격자 위인가(정수 ∧ 해당 밴드 tick의 배수). price<=0/비유한 → False."""
    if (
        not isinstance(price, (int, float))
        or isinstance(price, bool)
        or not math.isfinite(price)
        or price <= 0
    ):
        return False
    if price != int(price):
        return False
    return int(price) % kr_tick_size(price) == 0
