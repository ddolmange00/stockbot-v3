"""Swing measurement vote — completed daily bars의 swing 신호 raw 수집 (flow/04 S3b·점진 1차).

`intraday_measurement_vote`(분봉·S1) 동형의 **일봉 버전**. swing 신호 raw를 votes 생성과 **무관하게
unconditional emit**(selection-conditioned 편향 차단·S1 NO-GO fix 동형). votes=[]·family_scores={}·
key_levels={}이라 `_merge_specialist_votes`/`aggregate`/`_tag_*` 무기여(byte-identity); snapshot 측정
채널(S0)과 ranker swing profile(S3b-2)이 `raw_factors`를 소비한다.

S3b-1 = reversion `connors_rsi`(0-100)부터. compute_connors_rsi는 데이터 충분 시 votes/signal과
무관하게 raw를 내므로 unconditional(None은 invalid/lookback 부족뿐 — positive-tag 종속 아님). pullback
ratio·tail·trend·htf·momentum(provider)는 후속(pullback은 detect_52w_high_pullback이 범위-조건부 None이라
편향 → unconditional 52w-high ratio를 별도 계산해 합류).
"""
from __future__ import annotations

from engine.shared.contracts.scanner_models import ClassifiedCandidate, SpecialistVote
from engine.signals.specialists.connors_rsi import compute_connors_rsi


def swing_measurement_vote(classified: ClassifiedCandidate) -> SpecialistVote | None:
    """완료 일봉 → swing 신호 raw(votes 무관·unconditional). raw 없으면 None(data-honest)."""
    hist = classified.completed_daily_history
    if not hist:
        return None
    raw_factors: dict[str, float] = {}
    crsi = compute_connors_rsi(hist)
    if crsi is not None:
        raw_factors["connors_rsi"] = crsi.connors_rsi  # 0-100·비단조(S3b-2 reversion band가 hump 스코어)
    if not raw_factors:
        return None
    return SpecialistVote(
        engine_name="swing_measurement",
        family_scores={},
        votes=[],
        key_levels={},
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
        raw_factors=raw_factors,
    )
