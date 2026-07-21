"""EB-2 Band 상태기계 — 순수 판정 (IN_BAND / FORCE / ABORT).

현재 설계 계약 = ``flow_V2/strategy/plan.md``과 ``flow_V2/entry/plan.md``.
owner 잠금: band_worst 도달 = **FORCE_FILL**(WAIT true여도). invalidation = **ABORT**(FORCE 아님).

롱 규약 (EB-1 EntryBand 동형)
============================
``plan_stop < best ≤ worst``. 마지노선 = ``worst`` (높은 가격).
- 진입 구간: ``plan_stop < mark ≤ worst`` (best 아래도 더 유리 → 구간 안 취급)
- edge FORCE: ``mark ≥ worst`` — **IN_BAND 에서만**(2026-07-21 방향성 교정). 눌림·지지대기 시나리오는
  가격이 밴드 **위**에서 시작하는 게 정상 상태라, WATCH/APPROACH 의 ``mark ≥ worst`` 는 "이탈 직전"이
  아니라 "아직 미도달"이다. 실사고: 마크 배선 첫날(07-20) 눌림 5건 전건이 첫 마크에 즉시 강제
  TRIGGERED(011070: 43% 아래 밴드가 74% 위 가격에 격발). 밴드를 경유(IN_BAND)한 뒤 위로 이탈하려는
  순간만 FORCE 가 성립한다.
- 가격 무효: ``mark ≤ plan_stop`` 또는 ``invalidation_hit``

점 구간(best=worst): 위에서 내려와 첫 터치 = ENTER_BAND(IN_BAND), 유지·반등 이탈 시 FORCE.

**trade-inert**: 큐 상태 배선은 ``ScenarioQueueStore.advance_band`` (flag·shadow first).
WAIT_BETTER 가중합 = EB-3. 발주 0.
"""
from __future__ import annotations

import math
from enum import StrEnum


class BandAction(StrEnum):
    """1-tick band 판정 결과(상태 전이는 소비자가 맵)."""

    NONE = "none"              # 유지 (WAIT_BETTER 포함)
    ENTER_BAND = "enter_band"  # → IN_BAND
    FORCE = "force"            # → TRIGGERED (FORCE_FILL 경로 · 발주 후보는 러너)
    LOOSE_FILL = "loose_fill"  # → TRIGGERED (EB-3: score < thr · 지표 전무 포함)
    ABORT = "abort"            # → ABORTED


def _finite_pos(x: float | None) -> float | None:
    if x is None or not isinstance(x, (int, float)) or isinstance(x, bool):
        return None
    v = float(x)
    return v if math.isfinite(v) and v > 0.0 else None


def mark_in_entry_zone(
    mark: float | None,
    *,
    band_best: float,
    band_worst: float,
    plan_stop: float,
) -> bool:
    """롱 진입 구간: ``plan_stop < mark ≤ band_worst`` (best 아래 포함=더 유리).

    band_best 는 표시·지정가 앵커용; 구간 포함 판정은 stop~worst. 기하 위반/부재 → False."""
    m = _finite_pos(mark)
    lo = _finite_pos(plan_stop)
    worst = _finite_pos(band_worst)
    best = _finite_pos(band_best)
    if m is None or lo is None or worst is None or best is None:
        return False
    if not (lo < best <= worst):
        return False
    return lo < m <= worst


def mark_at_or_beyond_edge(
    mark: float | None,
    *,
    band_worst: float,
    force_at_edge: bool = True,
) -> bool:
    """롱 마지노선: ``mark ≥ band_worst``. ``force_at_edge=False`` 면 항상 False(강제 off)."""
    if not force_at_edge:
        return False
    m = _finite_pos(mark)
    worst = _finite_pos(band_worst)
    if m is None or worst is None:
        return False
    return m >= worst


def decide_band_advance(
    *,
    current_state: str,
    mark: float | None,
    band_best: float,
    band_worst: float,
    plan_stop: float,
    invalidation_hit: bool = False,
    force_at_edge: bool = True,
    wait_features: dict | None = None,
    wait_policy: object | None = None,
) -> tuple[BandAction, str | None]:
    """Band 1-tick 순수 판정 → (action, reason).

    우선순위(원칙 H):
      1. invalidation_hit 또는 mark ≤ plan_stop → ABORT (FORCE보다 앞)
      2. IN_BAND ∧ mark ≥ worst ∧ force_at_edge → FORCE (WAIT 점수 무관 · D1 — 밴드 경유 후 이탈만)
      3. WATCH/APPROACH ∧ 구간 안(미 edge) → ENTER_BAND
      4. IN_BAND ∧ 구간 안 ∧ wait_policy:
           wait_better → NONE · loose_fill → LOOSE_FILL (EB-3)
         wait_policy None → NONE (하위호환·대기)
      5. 그 외 → NONE

    ``current_state`` 는 문자열(ScenarioState.value) — 이 모듈은 queue import 0.
    ``wait_policy`` = WaitBetterPolicy | None (타입 object 로 순환 import 회피).
    """
    st = str(current_state)
    # 1) HARD invalidation
    if invalidation_hit:
        if st in ("WATCH", "APPROACH", "IN_BAND", "TRIGGERED", "RETEST_ARMED"):
            return BandAction.ABORT, "invalidation"
        return BandAction.NONE, None

    m = _finite_pos(mark)
    stop = _finite_pos(plan_stop)
    if m is not None and stop is not None and m <= stop:
        if st in ("WATCH", "APPROACH", "IN_BAND", "TRIGGERED", "RETEST_ARMED"):
            return BandAction.ABORT, "price_stop"
        return BandAction.NONE, None

    if m is None:
        return BandAction.NONE, None

    at_edge = mark_at_or_beyond_edge(
        m, band_worst=band_worst, force_at_edge=force_at_edge,
    )
    in_zone = mark_in_entry_zone(
        m, band_best=band_best, band_worst=band_worst, plan_stop=plan_stop,
    )

    # 2) FORCE at edge (D1) — WAIT 점수 무관. IN_BAND 한정: 밴드 아래(눌림 대기)에서 가격이 밴드 위에
    # 있는 것은 "미도달"이지 "이탈"이 아니다 — WATCH/APPROACH 격발은 011070 실사고(모듈 docstring).
    if at_edge and st == "IN_BAND":
        return BandAction.FORCE, "force_at_edge"

    # 3) enter band
    if in_zone and st in ("WATCH", "APPROACH"):
        return BandAction.ENTER_BAND, "enter_band"

    # 4) IN_BAND: EB-3 WaitBetter 가중합 (policy 없으면 하위호환 stay)
    if st == "IN_BAND" and in_zone:
        if wait_policy is not None:
            from trade.entry.wait_better import evaluate_wait_better

            res = evaluate_wait_better(wait_features, wait_policy)  # type: ignore[arg-type]
            if res.wait_better:
                return BandAction.NONE, "wait_better"
            return BandAction.LOOSE_FILL, "loose_fill"
        return BandAction.NONE, None

    return BandAction.NONE, None


__all__ = [
    "BandAction",
    "decide_band_advance",
    "mark_at_or_beyond_edge",
    "mark_in_entry_zone",
]
