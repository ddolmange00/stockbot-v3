"""반전/컨텍스트 엔진 어댑터(tail 반전·Connors RSI·Anchored VWAP·MTF 합치).

adapters 패키지 분할(2026-06-14): god-file → 도메인 서브모듈. 동작·API 불변.
"""
from __future__ import annotations

from stockbot.shared.contracts.scanner_models import ClassifiedCandidate, SpecialistVote
from stockbot.strategies.signals.specialists.adapters._helpers import (
    _evaluated_false,
    _not_evaluated,
)
from stockbot.strategies.signals.specialists.anchored_vwap import compute_anchored_vwap
from stockbot.strategies.signals.specialists.connors_rsi import compute_connors_rsi
from stockbot.strategies.signals.specialists.crr import TAG_CRR_RECLAIM_CONFIRMED, detect_crr
from stockbot.strategies.signals.specialists.tail_reversion import detect_tail_risk_reversion
from stockbot.strategies.signals.specialists.weekly_bars import compute_mtf_confluence


def crr_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """CRR(Climax-Reversal-Reclaim) 하락추세 저점매수 디텍터 → **CONTEXT vote 태그 + support 레벨**.

    하락추세 종목이 투매소진 + 볼륨확장 리클레임 종가(하드 ④)로 국소 반전을 확정하면 CRR_RECLAIM_
    CONFIRMED 태그를 emit한다. ⚠️ tail_reversion_engine 과 동형으로 **playbook 은 emit하지 않는다**
    (reversion.py:22 경고 — SWING_PULLBACK_BUY 재사용 시 watcher 가 "52주低 재접근 매수"로 오독해
    thesis 역전). 진입권한(VALUE_PULLBACK_BUY)은 랭커 cross-vote 게이트(candidate_ranker.
    _tag_value_pullback_buy)가 이 태그 ∧ 질 필터(하드 ⑤ — Piotroski/disclosure/상대강도, 후보별
    엔진이 못 보는 cross-vote)로 부여한다(S08 EVENT_CONTINUATION 동형). support 레벨(reclaim_ref =
    리클레임한 구조 저점)은 confluence 코호트가 support_zone_lo 로 클러스터링해 눌림 stop_source·
    watcher PULLBACK 트리거 소스가 된다. is_crr=False 여도 태그는 안 붙인다(발화 0 — 하드 게이트 방어)."""
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("crr_engine", "CRR", "NO_DAILY_HISTORY")
    result = detect_crr(hist)
    if result is None:
        return _not_evaluated("crr_engine", "CRR", "UNUSABLE_DAILY_HISTORY")
    if not result.is_crr:
        return _evaluated_false("crr_engine", "CRR")

    key_levels: dict[str, float] = {}
    if result.reclaim_ref > 0:
        key_levels["support"] = result.reclaim_ref
    return SpecialistVote(
        engine_name="crr_engine",
        family_scores={},
        votes=[TAG_CRR_RECLAIM_CONFIRMED],
        key_levels=key_levels,
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
    )


def tail_reversion_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """패닉 급락 반전 디텍터 → **vote-only 태그**(playbook/key_levels 없음).

    Codex MAJOR: 발화봉은 아직 떨어지는 red 패닉일(바운스 미확정)이고, 52주低는 진입레벨이 아니라
    리스크 바닥이다. support=52주低 + SWING_PULLBACK_BUY로 매핑하면 watcher가 "52주低 재접근 매수"
    로 해석해 **thesis가 역전**(반전이 아니라 더 깊은 knife 매수)된다. 따라서 진입 주장(playbook)을
    내지 않고 측정 태그만 emit — 실제 진입은 바운스 확정 기준을 정의한 뒤(별도 슬라이스).
    falling-knife 리스크는 vote 이름·tag-only 자체로 표면화(RISK_FLAGS 화이트리스트엔 해당 플래그 없음).
    """
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("tail_reversion_engine", "TAIL_REVERSION", "NO_DAILY_HISTORY")
    result = detect_tail_risk_reversion(hist)
    if result is None:
        return _not_evaluated("tail_reversion_engine", "TAIL_REVERSION", "UNUSABLE_DAILY_HISTORY")
    if not result.is_tail_reversion:
        return _evaluated_false("tail_reversion_engine", "TAIL_REVERSION")

    return SpecialistVote(
        engine_name="tail_reversion_engine",
        family_scores={},
        votes=["TAIL_REVERSION_DETECTED"],
        key_levels={},
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
    )


def connors_rsi_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """Connors RSI(2) 합성 디텍터 → **vote-only soft 태그**(playbook/key_levels/activation 없음).

    Connors RSI는 단기 mean-reversion CONTEXT(과매도/과매수 정도)일 뿐 진입 thesis가 아니다 —
    close_strength와 동형으로 측정 태그만 emit한다(가중 배선은 prior-first로 예정). STRONG_OVERSOLD/
    OVERSOLD는 매수 setup 후보, STRONG_OVERBOUGHT/OVERBOUGHT는 과열(추격 회피) 신호.
    중립(neutral band)은 vote 없이 EVALUATED_FALSE(검사했으나 신호 없음).
    """
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("connors_rsi_engine", "CONNORS_RSI", "NO_DAILY_HISTORY")
    result = compute_connors_rsi(hist)
    if result is None:
        return _not_evaluated("connors_rsi_engine", "CONNORS_RSI", "UNUSABLE_DAILY_HISTORY")

    votes: list[str] = []
    if result.is_strong_oversold:
        votes.append("CONNORS_RSI_STRONG_OVERSOLD")
    elif result.is_oversold:
        votes.append("CONNORS_RSI_OVERSOLD")
    elif result.is_strong_overbought:
        votes.append("CONNORS_RSI_STRONG_OVERBOUGHT")
    elif result.is_overbought:
        votes.append("CONNORS_RSI_OVERBOUGHT")
    if not votes:
        return _evaluated_false("connors_rsi_engine", "CONNORS_RSI")
    return SpecialistVote(
        engine_name="connors_rsi_engine",
        family_scores={},
        votes=votes,
        key_levels={},
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
    )


def anchored_vwap_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """Event-anchored VWAP 디텍터 → vote + key_levels(near anchor일 때만).

    near_high_anchor_support → 신고가 후 누적 VWAP이 동적 SUPPORT(가격이 근접/위) → support 레벨 제공.
    near_low_anchor_reversal → 단기 저점 후 누적 VWAP 근접(반등 후보) → support 레벨 제공.
    reclaim(약세→VWAP 회복)은 별도 태그로 표면화. 진입 playbook/activation은 emit하지 않는다 —
    anchored VWAP은 동적 지지/저항 CONTEXT이지 그 자체로 진입 트리거가 아니다(tag-only,
    V3 ⑤; intraday_vote·tail_reversion과 동형으로 playbook 변질 회피). 레벨은 실측 VWAP(날조 아님).
    """
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("anchored_vwap_engine", "ANCHORED_VWAP", "NO_DAILY_HISTORY")
    result = compute_anchored_vwap(hist)
    if result is None:
        return _not_evaluated("anchored_vwap_engine", "ANCHORED_VWAP", "UNUSABLE_DAILY_HISTORY")
    if result.primary_signal == "neutral":
        return _evaluated_false("anchored_vwap_engine", "ANCHORED_VWAP")

    votes: list[str] = []
    key_levels: dict[str, float] = {}
    if result.primary_signal == "near_high_anchor_support":
        votes.append("ANCHORED_VWAP_HIGH_ANCHOR_SUPPORT")
        if result.high_anchor is not None and result.high_anchor.vwap_now > 0:
            key_levels["support"] = result.high_anchor.vwap_now
    elif result.primary_signal == "near_low_anchor_reversal":
        votes.append("ANCHORED_VWAP_LOW_ANCHOR_REVERSAL")
        if result.low_anchor is not None and result.low_anchor.vwap_now > 0:
            key_levels["support"] = result.low_anchor.vwap_now
    elif result.primary_signal == "above_both":
        votes.append("ANCHORED_VWAP_ABOVE_BOTH")
    elif result.primary_signal == "below_both":
        votes.append("ANCHORED_VWAP_BELOW_BOTH")
    if result.reclaimed_high_anchor or result.reclaimed_low_anchor:
        votes.append("ANCHORED_VWAP_RECLAIM")
    if not votes:
        return _evaluated_false("anchored_vwap_engine", "ANCHORED_VWAP")
    return SpecialistVote(
        engine_name="anchored_vwap_engine",
        family_scores={},
        votes=votes,
        key_levels=key_levels,
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
    )


def mtf_confluence_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """다중 시간프레임(일봉 ∧ 주봉) 추세 합치 디텍터 → **vote-only soft 태그**.

    MTF_ALIGNED = 일봉 추세 ∧ 주봉 추세 동시 상승(higher-TF 합치 = 가짜 신호 감소, 승률 향상).
    합치하지 않으면(DAILY_ONLY/NONE) EVALUATED_FALSE — 추세 합치는 다른 setup을 강화하는 CONTEXT
    필터이지 그 자체로 진입 thesis가 아니므로 playbook/activation/key_levels 없이 측정 태그만 emit
    (가중 배선은 prior-first로 예정; close_strength와 동형). 주봉 부족/이력 부족 → UNUSABLE(honest).
    """
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("mtf_confluence_engine", "MTF", "NO_DAILY_HISTORY")
    result = compute_mtf_confluence(hist)
    if result is None:
        return _not_evaluated("mtf_confluence_engine", "MTF", "UNUSABLE_DAILY_HISTORY")
    if not result.is_aligned:
        return _evaluated_false("mtf_confluence_engine", "MTF")
    return SpecialistVote(
        engine_name="mtf_confluence_engine",
        family_scores={},
        votes=["MTF_ALIGNED"],
        key_levels={},
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
    )
