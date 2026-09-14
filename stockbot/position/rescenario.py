"""재진입 없는 re-scenario 판정 (pure · trade-inert).

보유 중 구조 재판정 스냅샷 → 관리 시나리오 갱신 제안만.
- 신규 BUY/재진입 금지
- stop 인하 금지(이 모듈은 stop 을 건드리지 않음)
- target/structure 는 **상향만**

**P-RS ≠ #20 승격.** 스냅샷 축 선택 = ``select_rescenario_snapshot``:
- 단타/당일(DAY|INTRADAY) → 당일 구조(``intraday_reeval``)
- 스윙(SWING) → 완료 일봉 패턴(``pattern_reeval``)

현재 설계 계약 = ``flow_V2/manage/plan.md``의 Rescenario 절.
"""
from __future__ import annotations

import math
from dataclasses import dataclass
from enum import StrEnum

from stockbot.position.intraday_reeval import is_day_style, reeval_intraday_structure
from stockbot.position.pattern_reeval import PatternReevalSnapshot

__all__ = [
    "ReScenarioAction",
    "ReScenarioDecision",
    "decide_rescenario",
    "select_rescenario_snapshot",
]


class ReScenarioAction(StrEnum):
    HOLD = "hold"
    RAISE_TARGET = "raise_target"
    RAISE_STRUCTURE = "raise_structure"
    PATTERN_FAILED = "pattern_failed"


@dataclass(frozen=True)
class ReScenarioDecision:
    action: ReScenarioAction
    reason: str
    new_target: float | None = None
    new_structure_lo: float | None = None
    pattern_tag: str | None = None


def _finite_pos(v: float | None) -> float | None:
    if v is None:
        return None
    if math.isfinite(v) and v > 0:
        return float(v)
    return None


def select_rescenario_snapshot(
    *,
    style_at_entry: str | None,
    last_price: float,
    entry: float,
    day_low: float | None = None,
    day_high: float | None = None,
    vwap: float | None = None,
    orb_low: float | None = None,
    orb_high: float | None = None,
    live_swing_low: float | None = None,
    daily_pattern: PatternReevalSnapshot | None = None,
) -> PatternReevalSnapshot | None:
    """스타일 → P-RS 축 선택.

    - DAY/INTRADAY → 항상 당일 구조 스냅샷(레벨 전부 None 이면 빈 스냅샷 → decide HOLD)
    - SWING → 완료 일봉 패턴만(None 이면 inert)
    - style 미상 → 일봉 있으면 일봉, 없으면 당일 구조(구 포지션 fail-soft)
    """
    if is_day_style(style_at_entry):
        return reeval_intraday_structure(
            last_price=last_price,
            entry=entry,
            day_low=day_low,
            day_high=day_high,
            vwap=vwap,
            orb_low=orb_low,
            orb_high=orb_high,
            live_swing_low=live_swing_low,
        )
    st = (style_at_entry or "").strip().upper()
    if st == "SWING":
        return daily_pattern
    # 미상: 일봉 우선, 없으면 당일
    if daily_pattern is not None:
        return daily_pattern
    return reeval_intraday_structure(
        last_price=last_price,
        entry=entry,
        day_low=day_low,
        day_high=day_high,
        vwap=vwap,
        orb_low=orb_low,
        orb_high=orb_high,
        live_swing_low=live_swing_low,
    )


def decide_rescenario(
    *,
    entry: float,
    last_price: float,
    target_at_entry: float | None,
    structure_lo: float | None,
    mfe_r: float,
    snapshot: PatternReevalSnapshot | None,
    min_mfe_for_target_raise: float = 0.5,
    structure_hold_buffer_frac: float = 0.0,
    enabled: bool = True,
) -> ReScenarioDecision:
    """패턴 스냅샷 → re-scenario 1액션.

    우선순위: RAISE_TARGET > RAISE_STRUCTURE > PATTERN_FAILED > HOLD.
    snapshot None / disabled → HOLD(byte-identical 경로).
    """
    if not enabled or snapshot is None:
        return ReScenarioDecision(ReScenarioAction.HOLD, reason="rescenario_inert")

    if not (math.isfinite(entry) and entry > 0 and math.isfinite(last_price) and last_price > 0):
        return ReScenarioDecision(ReScenarioAction.HOLD, reason="bad_price")

    tag = snapshot.primary.tag if snapshot.primary is not None else None
    new_tgt = _finite_pos(snapshot.primary_target)
    old_tgt = _finite_pos(target_at_entry)
    mfe_ok = math.isfinite(mfe_r) and mfe_r >= min_mfe_for_target_raise

    # 1) 목표 상향 — 승자만 · 목표가 현재가 위 · 기존보다 높을 때만
    if (
        new_tgt is not None
        and mfe_ok
        and new_tgt > last_price
        and new_tgt > entry
        and (old_tgt is None or new_tgt > old_tgt + 1e-9)
    ):
        # 사유 prefix: 일봉 패턴 vs 당일 구조 관측 구분(로그·측정)
        axis = "intraday" if tag in (
            "DAY_HIGH", "DAY_LOW", "ORB_HIGH", "ORB_LOW", "SWING_LOW", "VWAP", "INTRADAY",
        ) else "pattern"
        return ReScenarioDecision(
            ReScenarioAction.RAISE_TARGET,
            reason=f"{axis}_target_raise",
            new_target=new_tgt,
            pattern_tag=tag,
        )

    # 2) structure_lo 상향 — 새 지지가 기존보다 높고 가격이 버퍼 위
    # 지지가 진입가 이상이면 anticipatory 밴드 붕괴 → 스킵(honest)
    new_s = _finite_pos(snapshot.primary_support)
    old_s = _finite_pos(structure_lo)
    if (
        new_s is not None
        and new_s < entry
        and (old_s is None or new_s > old_s + 1e-9)
    ):
        buf = max(0.0, float(structure_hold_buffer_frac))
        hold_floor = new_s * (1.0 + buf)
        if last_price >= hold_floor:
            axis = "intraday" if tag in (
                "DAY_HIGH", "DAY_LOW", "ORB_HIGH", "ORB_LOW", "SWING_LOW", "VWAP", "INTRADAY",
            ) else "pattern"
            return ReScenarioDecision(
                ReScenarioAction.RAISE_STRUCTURE,
                reason=f"{axis}_structure_raise",
                new_structure_lo=new_s,
                pattern_tag=tag,
            )

    # 3) 패턴 붕괴 관측(v1 = 강제청산 아님 · 사유만)
    if snapshot.bearish_risk:
        return ReScenarioDecision(
            ReScenarioAction.PATTERN_FAILED,
            reason="bearish_pattern_detected",
            pattern_tag=next(
                (h.tag for h in snapshot.hits
                 if (not h.bullish) and h.status.value == "detected"),
                "BEARISH",
            ),
        )
    if (
        snapshot.n_bullish_evaluated >= 1
        and snapshot.n_bullish_alive == 0
        and snapshot.primary is None
    ):
        return ReScenarioDecision(
            ReScenarioAction.PATTERN_FAILED,
            reason="bullish_patterns_all_false",
            pattern_tag=None,
        )

    return ReScenarioDecision(ReScenarioAction.HOLD, reason="no_rescenario_change", pattern_tag=tag)
