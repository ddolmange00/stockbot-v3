"""코호트축 엔진 어댑터(trend_state 3-state·reversal_confirmation falling-knife). measure-first 분류축.

adapters 패키지 분할(2026-06-14): god-file → 도메인 서브모듈. 동작·API 불변.
"""
from __future__ import annotations

from v3_discord.scanner.models import ClassifiedCandidate, SpecialistVote
from v3_discord.scanner.specialists.adapters._helpers import (
    _not_evaluated,
)
from v3_discord.scanner.specialists.reversal_confirmation import (
    TAG_CAPITULATION_VOLUME,
    TAG_NO_REVERSAL,
    TAG_REVERSAL_CONFIRMED,
    compute_reversal_signal,
)
from v3_discord.scanner.specialists.trend_state import compute_trend_state


def trend_state_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """종목 자체 추세 상태(3-state) 태그 — S1 cohort 분류축(measure-first, family 무접촉).

    daily-structure 엔진처럼 history 있으면 항상 실행되되, 발화/미발화가 아니라 **항상 상태 태그**를
    emit한다(close_strength 동형 always-tag): STOCK_TREND_UPTREND/DOWNTREND/SIDEWAYS. 이 태그는
    랭킹·activation·진입 무영향(family={}·key_levels={}·playbook 없음) — 측정 cohort 그룹핑용 뿐.
    history 부재/불충분 → NOT_EVALUATED(honest, "추세 없음" 날조 아님).
    """
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("trend_state_engine", "STOCK_TREND", "NO_DAILY_HISTORY")
    result = compute_trend_state(hist)
    if result is None:
        return _not_evaluated("trend_state_engine", "STOCK_TREND", "UNUSABLE_DAILY_HISTORY")
    return SpecialistVote(
        engine_name="trend_state_engine",
        family_scores={},
        votes=[f"STOCK_TREND_{result.state.value.upper()}"],
        key_levels={},
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
    )


def reversal_confirmation_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """falling-knife / 반전 확정 신호 태그 — S4 cohort 분류축(measure-first, family 무접촉).

    trend_state와 동형 always-tag: history 있으면 REVERSAL_CANDLE_CONFIRMED(반등봉 확정) 또는
    NO_REVERSAL_CANDLE(아직 미확정=떨어지는 칼 가능)를 항상 emit + 항복거래량이면 CAPITULATION_VOLUME
    추가. 랭킹/진입/activation 무영향(family={}·playbook 없음) — "지지선이 뚫리는지 vs 지지하는지"를
    S1(추세)·S3(confluence)와 교차 측정하는 cohort 그룹핑용. history 부재/불충분 → NOT_EVALUATED.
    """
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("reversal_confirmation_engine", "REVERSAL", "NO_DAILY_HISTORY")
    result = compute_reversal_signal(hist)
    if result is None:
        return _not_evaluated("reversal_confirmation_engine", "REVERSAL", "UNUSABLE_DAILY_HISTORY")
    votes = [TAG_REVERSAL_CONFIRMED if result.is_reversal_candle else TAG_NO_REVERSAL]
    if result.has_capitulation:
        votes.append(TAG_CAPITULATION_VOLUME)
    return SpecialistVote(
        engine_name="reversal_confirmation_engine",
        family_scores={},
        votes=votes,
        key_levels={},
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
    )
