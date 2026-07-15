"""P-RS-3: 보유 중 패턴 → strategy_id 재매핑 (재진입 0 · pure).

스윙 홀딩 중 완료 일봉 패턴 재판정 태그로 manage 프로파일(strategy_id)을 동족 스윙 전략으로
갱신한다. 단타 승격(#20 ``_PROMOTE_SWING_STRATEGY``)과 별개 — 이미 SWING 인 자리의 패턴 정합.

설계 = ``flow_V2/manage/plan_rescenario_pattern.md`` P-RS-3.
"""
from __future__ import annotations

import math

from trade.strategy import strategy_spec as _spec

__all__ = [
    "decide_pattern_strategy_remap",
    "resolve_strategy_from_pattern_tag",
]

# 차트패턴 태그 → 스윙 StrategySpec.id (playbook 가족 prior).
# 대부분 SWING_BREAKOUT 계열. 눌림/추세는 후속 태그 확장.
_PATTERN_TAG_TO_STRATEGY: dict[str, str] = {
    "RECTANGLE": "S04_swing_breakout",
    "BULL_FLAG": "S04_swing_breakout",
    "ASC_TRIANGLE": "S04_swing_breakout",
    "VCP": "S04_swing_breakout",
    "DOUBLE_BOTTOM": "S04_swing_breakout",
    "FALLING_WEDGE": "S04_swing_breakout",
    "BULL_PENNANT": "S04_swing_breakout",
    "SYMMETRICAL_TRIANGLE": "S04_swing_breakout",
    "CUP_HANDLE": "S04_swing_breakout",
    "TRIPLE_BOTTOM": "S04_swing_breakout",
    "IHS": "S04_swing_breakout",
    "INVERSE_HS": "S04_swing_breakout",
    "ROUNDING_BOTTOM": "S04_swing_breakout",
    "ISLAND_BOTTOM": "S04_swing_breakout",
}


def resolve_strategy_from_pattern_tag(tag: str | None) -> str | None:
    """패턴 태그 → 스윙 strategy_id. 미등록/단타 대상 = None."""
    if tag is None:
        return None
    key = str(tag).strip().upper()
    sid = _PATTERN_TAG_TO_STRATEGY.get(key)
    if sid is None:
        return None
    s = _spec.resolve_strategy_id(sid)
    if s is None or s.eod_flatten:
        return None
    return sid


def decide_pattern_strategy_remap(
    *,
    current_strategy_id: str | None,
    style_at_entry: str | None,
    pattern_tag: str | None,
    mfe_r: float,
    min_mfe_r: float = 0.5,
    enabled: bool = True,
) -> str | None:
    """보유 중 패턴 기반 strategy 재매핑 제안.

    조건: enabled ∧ style SWING ∧ MFE≥thr ∧ 태그→스윙 strategy 존재 ∧ 현재와 다름.
    단타(DAY)는 #20 승격 경로 전담 — 여기선 거부.
    """
    if not enabled:
        return None
    st = (style_at_entry or "").strip().upper()
    if st != "SWING":
        return None
    if not (math.isfinite(mfe_r) and mfe_r >= min_mfe_r):
        return None
    target = resolve_strategy_from_pattern_tag(pattern_tag)
    if target is None:
        return None
    if current_strategy_id is not None and target == current_strategy_id:
        return None
    return target
