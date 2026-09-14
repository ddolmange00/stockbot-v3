"""셋업 진입 기하의 시장-중립 커널 (KR/US 공용 · 순수 · 무IO · W2-6/W2-7).

WHY THIS EXISTS
===============
같은 규칙이 세 곳에 따로 구현돼 있었다. 규칙이 같으면 구현도 하나여야 한다(§7-8③ data-source
fork 방지) — 셋 중 하나만 고치면 계획·실행·시장이 서로 다른 좌표를 믿게 되고, 그 발산은 원장에
"왜"가 남지 않는 형태로 나타난다(W2 감사가 잰 1:21 괴리의 형상).

이 모듈은 **재설계가 아니라 승격**이다. 각 함수는 승격 전 구현과 부동소수 연산 순서까지 같아
호출부의 산출값이 byte-identical 이다(락 = ``tests/unit/test_w2_plan_stability.py``).

담는 것 / 담지 않는 것
======================
담는 것 = 시장·셋업과 무관하게 참인 기하 규칙(ATR 스톱 하한, 좌표 지문). 담지 않는 것 = 레벨
선택·사다리 배치·목표 산출처럼 **시장별 구조 입력에 종속된** 알고리즘 — KR 은 멀티TF 키레벨
confluence 에서, US 는 전일 레인지 x 시드 오프셋에서 좌표를 뽑는다. 둘은 같은 규칙의 두 구현이
아니라 서로 다른 알고리즘이므로, 하나로 합치는 것은 이원화 제거가 아니라 재설계다.

無-IO·無-env: 값은 전부 인자로 받는다(env 노브 해석은 호출부 소관 — 커널이 프로세스 환경에 따라
다른 좌표를 내면 "같은 입력 = 같은 좌표"가 성립하지 않는다).
"""
from __future__ import annotations

import hashlib
import math
from collections.abc import Sequence
from dataclasses import dataclass

__all__ = [
    "PLAN_FINGERPRINT_SCHEMA",
    "StopFloor",
    "apply_stop_atr_floor",
    "plan_coordinate_fingerprint",
    "stop_atr_floor_distance",
]


def _finite_pos(x: float | None) -> bool:
    return (
        x is not None
        and isinstance(x, (int, float))
        and not isinstance(x, bool)
        and math.isfinite(float(x))
        and float(x) > 0.0
    )


def stop_atr_floor_distance(atr: float | None, min_stop_atr: float) -> float:
    """이 계획에 실제로 적용되는 ATR 스톱 하한 **거리**(미적용 = 0.0).

    거리를 값으로 내는 이유: US 계획은 같은 거리를 스톱 확대와 rung 판정(``leg2 - stop <
    floor_distance``) 양쪽에 쓴다 — 두 번 곱하면 두 값이 갈릴 수 있다.
    ATR 부재/비정상 또는 배수 <= 0 → 0.0(하한 미적용 = 정직한 '판정 불가', 0 을 날조한 게 아니다).
    """
    if not _finite_pos(atr):
        return 0.0
    if not (isinstance(min_stop_atr, (int, float)) and not isinstance(min_stop_atr, bool)):
        return 0.0
    k = float(min_stop_atr)
    if not (math.isfinite(k) and k > 0.0):
        return 0.0
    return k * float(atr)


@dataclass(frozen=True)
class StopFloor:
    """:func:`apply_stop_atr_floor` 결과. ``widened`` = 하한이 실제로 스톱을 넓혔는가(provenance)."""

    stop: float
    widened: bool
    floor_distance: float


def apply_stop_atr_floor(
    *, entry: float, stop: float, atr: float | None, min_stop_atr: float,
) -> StopFloor:
    """스톱거리 ATR 하한 — **넓히기만** 한다(widen-only).

    규칙 = ``stop' = min(stop, entry - k*atr)``. 하한 미만으로 좁은 스톱은 종목의 통상 노이즈 안에
    놓여 방향과 무관하게 긁히므로 아래로 밀고(수량은 1R 예산이 자동으로 줄인다 — 대표님 원칙
    "SL 폭이 넓어지면 수량 줄임"), 이미 하한보다 넓은 스톱은 손대지 않는다(좁히기 금지 =
    raise-only 불변식과 같은 방향).

    승격 전 3구현과 **연산 순서까지 동일**(byte-identical):
      · ``stockbot.scenario.trade_plan._finish_plan``   : ``if raw_stop > entry - k*atr: raw_stop = ...``
      · ``stockbot.shared.quant.risk_sizer.size_long``  : 같은 식(구조 스톱 경로)
      · ``stockbot.scenario.us_scenario.build_us_scenario`` : ``if leg1 - k*atr < raw_stop: ...``
    세 조건은 같은 부등식의 좌우 교환일 뿐이라 결과가 같다.

    하한 미적용(ATR 부재·배수 <= 0) → 입력 스톱 그대로 · ``widened=False`` · ``floor_distance=0.0``.
    하한 적용 결과가 <= 0 이 되는 것(초저가 x 고 ATR)은 여기서 막지 않는다 — 계획 성립 여부는
    호출부의 최종 기하 게이트(``leg1 > stop > 0``)가 사유와 함께 판정한다(조용한 폴백 금지).
    """
    distance = stop_atr_floor_distance(atr, min_stop_atr)
    if distance <= 0.0:
        return StopFloor(stop=float(stop), widened=False, floor_distance=0.0)
    floor_stop = float(entry) - distance
    if floor_stop < float(stop):
        return StopFloor(stop=floor_stop, widened=True, floor_distance=distance)
    return StopFloor(stop=float(stop), widened=False, floor_distance=distance)


# 지문 스키마 마커. 좌표 축(어떤 필드가 지문에 들어가나)이 바뀌면 bump 한다 — 그래야 구 지문과
# 신 지문을 "값이 갈렸다"로 오독하지 않는다.
PLAN_FINGERPRINT_SCHEMA = "plan_coords.v1"

_FP_ABSENT = "~"          # None 좌표. 빈 문자열과 구분해야 "target 없음"과 "target=''"이 안 겹친다.


def _fp_num(v: float | None) -> str:
    """좌표 1개의 지문 토큰 — ``repr(float)`` 은 왕복(round-trip) 정확하므로 값 손실이 없다.

    반올림해서 넣으면 "지문은 같은데 좌표는 다른" 창이 생긴다(1틱 미만 재유도 = W2-6 이 잰
    바로 그 계급의 갈림). 지문은 요약이 아니라 **동일성 판정**이므로 손실 압축을 쓰지 않는다.
    """
    if v is None:
        return _FP_ABSENT
    f = float(v)
    if not math.isfinite(f):
        return _FP_ABSENT
    return repr(f)


def plan_coordinate_fingerprint(
    *,
    setup: str | None,
    entry1: float | None,
    entry2: float | None,
    stop: float | None,
    target: float | None,
    invalidation: Sequence[str] = (),
) -> str:
    """계획 좌표 1벌의 **동일성 지문**(KR 시나리오 레코드 · US 시나리오 공용).

    같은 후보·같은 완료봉이면 재스캔·재기동·재키잉을 거쳐도 이 값이 같아야 한다(W2-6 계약).
    갈리면 그 사실이 원장에 남아야 하므로 좌표를 **바꾼 쪽**이 지문을 다시 계산하지 않는다 —
    레코드가 각인해 온 계획 지문과 현재 좌표의 지문을 나란히 두면 "언제 무엇이 갈렸나"가
    사후에 읽힌다(``ScenarioRecord.plan_coords_drifted``).

    ``invalidation`` 은 **순서 보존**으로 넣는다: 무효화 토큰의 순서는 셋업 선언 순서이고
    (``StrategySpec.invalidation``), 순서가 바뀌었다는 것 자체가 재키잉이 갈렸다는 사실이다.
    정렬해 넣으면 그 갈림이 지문에서 사라진다.
    """
    payload = "\x1f".join((
        PLAN_FINGERPRINT_SCHEMA,
        setup or _FP_ABSENT,
        _fp_num(entry1),
        _fp_num(entry2),
        _fp_num(stop),
        _fp_num(target),
        "\x1e".join(str(t) for t in invalidation),
    ))
    return hashlib.sha256(payload.encode("utf-8")).hexdigest()[:16]
