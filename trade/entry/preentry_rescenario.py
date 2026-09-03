"""P-RS-3 pre-entry: 시나리오 큐 좌표 재작성 / 패턴 붕괴 ABORT (재진입 0 · pure).

포지션 없는 pre-position 레코드만 대상. stop **상향만** · target **상향만** · entry1 불변(추격 금지).
발주 0.

현재 설계 계약 = ``flow_V2/manage/plan.md``의 Rescenario 절.
"""
from __future__ import annotations

import math
from dataclasses import dataclass
from enum import StrEnum

from trade.entry.band_advance import evaluate_setup_phase_guard
from trade.manage.pattern_reeval import PatternReevalSnapshot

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

    new_stop = stop
    support = _pos(snapshot.primary_support)
    if support is not None and stop < support < entry1 - 1e-9:
        new_stop = support

    new_tgt = target
    pt = _pos(snapshot.primary_target)
    old_t = _pos(target)
    if pt is not None and pt > entry1 and (old_t is None or pt > old_t + 1e-9):
        new_tgt = pt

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
