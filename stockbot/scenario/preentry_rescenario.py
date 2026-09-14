"""P-RS-3 pre-entry: 시나리오 큐 좌표 재작성 / 패턴 붕괴 ABORT (재진입 0 · pure).

포지션 없는 pre-position 레코드만 대상. stop **상향만** · target **상향만** · entry1 불변(추격 금지).
발주 0. 재작성 좌표는 **항상 KRX 호가 격자 위**다(W2-6 — ``_snap``): 이 경로의 입력은 틱마다 움직이는
당일 구조 스칼라(VWAP 등)라, 정렬이 없으면 시나리오 좌표가 시장에 존재하지 않는 가격으로 흘러가
"같은 후보·같은 완료봉이면 같은 좌표"가 구조적으로 성립하지 않는다.

현재 설계 계약 = ``flow_V2/manage/plan.md``의 Rescenario 절.
"""
from __future__ import annotations

import math
from dataclasses import dataclass
from enum import StrEnum

from stockbot.entry.band_advance import evaluate_setup_phase_guard
from stockbot.markets.kr.kr_tick import round_to_kr_tick
from stockbot.position.pattern_reeval import PatternReevalSnapshot

__all__ = [
    "PreEntryAction",
    "PreEntryDecision",
    "decide_preentry_rescenario",
]


class PreEntryAction(StrEnum):
    HOLD = "hold"
    REWRITE = "rewrite"
    ABORT = "abort"


@dataclass(frozen=True)
class PreEntryDecision:
    action: PreEntryAction
    reason: str
    entry1: float | None = None  # 불변 권고 — rewrite 시에도 기존 entry1 유지
    stop: float | None = None
    target: float | None = None


def _pos(v: float | None) -> float | None:
    if v is None:
        return None
    if math.isfinite(v) and v > 0:
        return float(v)
    return None


def _snap(v: float) -> float | None:
    """재작성 좌표를 KRX 호가 격자에 내림 정렬(W2-6 좌표 안정 · honest-None).

    **왜 필요한가**: 이 경로의 support/target 후보는 당일 구조 스칼라이고 그중 VWAP 은 틱마다
    움직이는 **격자 밖** 값이다. 정렬 없이 그대로 각인하면 시나리오 stop 이 시장에 존재하지 않는
    가격이 되고(9/4 실측: 479 시나리오 중 **218건(45.5%)** 의 stop 이 격자 밖 · 전이 원장 1,168행 중
    450행), raise-only 병합(``_merged_raise_stop``) 때문에 그 좌표는 재스캔으로도 되돌아오지
    않는다 — "같은 후보·같은 완료봉이면 같은 좌표"가 구조적으로 성립 불가해진다.

    내림(``down``)인 이유 = 계획 좌표 생산자 전원이 쓰는 규약 그대로다(``trade_plan._finish_plan``
    의 stop·target 정렬). stop 은 내림이 곧 보수(더 넓은 손절), target 은 내림이 곧 보수(더 가까운
    목표)라 정렬 방향이 안전 쪽으로 일치한다. 정렬 결과가 1틱 미만 변경을 no-op 으로 만드는 것은
    부작용이 아니라 목적이다 — 9/4 stop 변경 251건 중 **133건(53.0%)이 1틱 미만**이었다.

    격자 정렬 불가(비양수·비유한)는 ``round_to_kr_tick`` 계약상 ValueError 라 호출 전에 ``_pos``
    로 걸러 들어온다. 방어적으로 한 번 더 확인한다(조용한 0 금지)."""
    if not (math.isfinite(v) and v > 0.0):
        return None
    return float(round_to_kr_tick(v, "down"))


def decide_preentry_rescenario(
    *,
    entry1: float,
    stop: float,
    target: float | None,
    last_price: float,
    snapshot: PatternReevalSnapshot | None,
    enabled: bool = True,
    archetype: str | None = None,
    current_state: str = "WATCH",
    first_touch_at: str | None = None,
) -> PreEntryDecision:
    """pre-position 시나리오 1건 재판정.

    - ABORT: 패턴/구조 붕괴(bearish_risk) 또는 (셋업 국면 가드를 통과한) price < stop
    - REWRITE: support 로 stop 상향( entry1 미만) · pattern_target 로 target 상향
    - entry1 은 추격 방지를 위해 변경하지 않음

    DK-18 S3 — ``archetype``/``current_state``/``first_touch_at`` 은 :func:`~trade.entry.band_advance.
    evaluate_setup_phase_guard` 입력(밴드 패스와 **같은 판정 SSOT**). 돌파·되찾기 셋업이 아직 트리거를
    넘지 않았으면(pre-touch) ``price < stop`` 은 손절이 아니라 정상 대기 상태다 — 2026-09-03 프리마켓
    리플레이에서 이 경로 하나가 breakout 48건을 첫 마크에 ABORT 시켰다. ``archetype=None``(미상) 은
    기존 거동(항상 적용) — 국면을 모르는 호출부에서 보호를 조용히 약화시키지 않는다.
    """
    if not enabled:
        return PreEntryDecision(PreEntryAction.HOLD, reason="preentry_inert")
    if not (
        math.isfinite(entry1)
        and entry1 > 0
        and math.isfinite(stop)
        and stop > 0
        and stop < entry1
        and math.isfinite(last_price)
        and last_price > 0
    ):
        return PreEntryDecision(PreEntryAction.HOLD, reason="bad_geometry")

    guard = evaluate_setup_phase_guard(
        archetype=archetype,
        current_state=current_state,
        first_touch_at=first_touch_at,
    )
    if guard.stop_breach_aborts and last_price < stop:
        return PreEntryDecision(PreEntryAction.ABORT, reason="price_below_scenario_stop")

    if snapshot is None:
        return PreEntryDecision(PreEntryAction.HOLD, reason="no_snapshot")

    if snapshot.bearish_risk:
        return PreEntryDecision(
            PreEntryAction.ABORT,
            reason="pattern_or_structure_failed",
        )

    # W2-6: 채택 판정은 **raw 후보**로 먼저 한다(격자 정렬이 새 케이스를 들이지 못하게 —
    # 정렬은 후보를 기각하거나 아래로 내릴 수만 있다). 통과한 후보만 격자에 정렬하고 재검한다.
    new_stop = stop
    support = _pos(snapshot.primary_support)
    if support is not None and stop < support < entry1 - 1e-9:
        snapped = _snap(support)
        if snapped is not None and stop < snapped < entry1:
            new_stop = snapped

    new_tgt = target
    pt = _pos(snapshot.primary_target)
    old_t = _pos(target)
    if pt is not None and pt > entry1 and (old_t is None or pt > old_t + 1e-9):
        snapped_t = _snap(pt)
        if snapped_t is not None and snapped_t > entry1 and (
            old_t is None or snapped_t > old_t + 1e-9
        ):
            new_tgt = snapped_t

    stop_up = new_stop > stop + 1e-9
    tgt_up = (
        new_tgt is not None
        and (old_t is None or new_tgt > old_t + 1e-9)
    )
    if not stop_up and not tgt_up:
        return PreEntryDecision(PreEntryAction.HOLD, reason="no_preentry_change")

    # 기하 재검
    if not (new_stop < entry1):
        return PreEntryDecision(PreEntryAction.HOLD, reason="rewrite_geometry_reject")
    if new_tgt is not None and not (new_tgt > entry1):
        new_tgt = target  # target 상향 실패 시 유지

    return PreEntryDecision(
        PreEntryAction.REWRITE,
        reason="preentry_structure_rewrite",
        entry1=entry1,
        stop=new_stop if stop_up else stop,
        target=new_tgt if tgt_up else target,
    )
