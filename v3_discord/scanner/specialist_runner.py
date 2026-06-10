"""Specialist engine runner.

핵심 규율(§6.7·data-honest): **측정·calibration 전에는 어떤 엔진도 family_scores를 날조하지
않는다.** 미구현 type-routed 엔진(orb/vwap/momentum/swing/gap/event)은 매직넘버 점수를 만드는
대신 `NOT_IMPLEMENTED` vote만 emit하고 family_scores는 비운다(랭킹 무영향). regime은 라이브
KOSPI 지수 추세 게이트(`kospi_trend_ok`)를 candidate에 부착하되 점수화는 하지 않는다(평가는
trader activation). 이렇게 해야 랭킹(scout_score 기반)과 reject_tracker forward verdict 측정이
날조로 오염되지 않는다(Stage-1 정직 측정 모드).

실 type-routed 엔진은 Stage-2(reject_tracker 측정 → A-2-8 calibration)에서 A-0 일봉 디텍터처럼
vote/level/playbook만 태깅하는 형태로 추가한다(점수 날조 금지).
"""
from __future__ import annotations

from collections.abc import Callable

from v3_discord.scanner.close_strength import compute_close_strength
from v3_discord.scanner.models import ClassifiedCandidate, SpecialistVote
from v3_discord.scanner.specialists.adapters import (
    anchored_vwap_engine,
    bb_squeeze_engine,
    connors_rsi_engine,
    gap_up_continuation_engine,
    gapdown_reclaim_engine,
    momentum_breakout_engine,
    mtf_confluence_engine,
    oversold_reversal_engine,
    pocket_pivot_engine,
    pullback_52w_engine,
    reversal_confirmation_engine,
    tail_reversion_engine,
    trend_state_engine,
    ttm_squeeze_engine,
    vcp_engine,
    volume_dryup_engine,
    volume_money_surge_engine,
)

EngineFunc = Callable[[ClassifiedCandidate], SpecialistVote]


def run_specialist(engine_name: str, classified: ClassifiedCandidate) -> SpecialistVote:
    """Run named specialist engine.

    미등록 엔진은 점수를 날조하는 stub로 fallback하지 않고, family_scores 비운 NOT_IMPLEMENTED
    vote를 반환(랭킹·측정 오염 방지). 등록 엔진만 신호를 낸다.
    """
    handler = _ENGINES.get(engine_name)
    if handler is None:
        return _not_implemented_engine(engine_name)
    return handler(classified)


def run_all_specialists(engines: list[str], classified: ClassifiedCandidate) -> list[SpecialistVote]:
    return [run_specialist(e, classified) for e in engines]


# ---------------------------------------------------------------------------
# Honest non-fabricating engines
# ---------------------------------------------------------------------------

def _not_implemented_engine(engine_name: str) -> SpecialistVote:
    """미구현 type-routed 엔진: 점수 날조 없이 NOT_IMPLEMENTED만 태깅(family_scores 비움)."""
    return SpecialistVote(
        engine_name=engine_name,
        family_scores={},
        votes=[f"NOT_IMPLEMENTED:{engine_name}"],
        key_levels={},
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
    )


def _liquidity_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """유동성 = universe_filter(시총/거래대금 hard gate)가 1차 책임. 여기선 측정된 fact만 태깅하고
    family_scores는 비운다(0-100 변환은 미검증 magic이라 calibration 전 점수화 금지, §6.7).
    저유동 hard 컷은 universe_filter가 이미 수행하므로 중복 soft flag도 만들지 않는다.
    """
    return SpecialistVote(
        engine_name="liquidity_engine",
        family_scores={},
        votes=["LIQUIDITY_ASSESSED"],
        key_levels={},
        activation_conditions=["spread_ok"],
        risk_flags=[],
        allowed_playbooks=[],
    )


def _regime_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """시장 레짐 게이트를 candidate에 부착(평가는 trader activation에서 라이브 KOSPI 지수로).

    `kospi_trend_ok` = KOSPI 지수가 20일선 위 ∧ 20일 수익률 > 1%(V2 'bull' 추세 절반).
    이전 `market_regime_ok`(VKOSPI 공포지수 포함)는 신뢰 가능한 라이브 VKOSPI 소스 부재
    (2026-06-03 KRX/yfinance/FDR/pykrx 전부 실패)로 영구 NA가 되어, 추세 절반만 게이트로
    전환. 공포(VKOSPI) 절반은 별도 슬라이스(소스 확보 후). family_scores는 비운다 —
    레짐은 hard gate(activation_required)이지 ranking 점수가 아니다(§6.7 측정 전 점수화 금지).
    """
    return SpecialistVote(
        engine_name="regime_engine",
        family_scores={},
        votes=["KOSPI_TREND_GATE_ATTACHED"],
        key_levels={},
        activation_conditions=["kospi_trend_ok"],
        risk_flags=[],
        allowed_playbooks=[],
    )


def _close_strength_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """완료 일봉 종가 강도를 soft 태그로 부착(SCAN-9 "그날 잘나갔던 종목").

    강한 마감(종가가 당일 레인지 상단)+레인지 확장은 익일 follow-through 경향. **측정후가중**:
    engine_votes 태그만 emit하고 family_scores는 비운다(랭킹 무영향) — reject_tracker forward
    verdict가 효용을 측정한 뒤에야 가중(매직넘버 금지). 레인지/ATR 없으면 신호 omit(honest).
    activation/playbook/risk는 안 단다(다른 엔진/정책 소관).
    """
    signal = compute_close_strength(classified.scout.bar)
    if signal is None:
        return SpecialistVote(
            engine_name="close_strength_engine",
            family_scores={},
            votes=["CLOSE_STRENGTH_NA"],  # 레인지/ATR 부재 = 평가불가(정직, "약함" 아님)
            key_levels={},
            activation_conditions=[],
            risk_flags=[],
            allowed_playbooks=[],
        )
    votes: list[str] = []
    if signal.is_strong_close:
        votes.append("CLOSE_STRONG")
    if signal.is_weak_close:
        votes.append("CLOSE_WEAK")
    if signal.is_range_expansion:
        votes.append("RANGE_EXPANSION")
    if not votes:
        votes.append("CLOSE_NEUTRAL")
    return SpecialistVote(
        engine_name="close_strength_engine",
        family_scores={},  # 측정 전 점수화 금지(랭킹 무영향)
        votes=votes,
        key_levels={},
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
    )


_ENGINES: dict[str, EngineFunc] = {
    "liquidity_engine": _liquidity_engine,
    "regime_engine": _regime_engine,
    "close_strength_engine": _close_strength_engine,
    # Daily-structure archetype detectors (A-0) — family_scores 비움, vote/level/playbook만.
    "trend_state_engine": trend_state_engine,  # S1: per-stock 추세 cohort 분류축(always-tag)
    "reversal_confirmation_engine": reversal_confirmation_engine,  # S4: falling-knife cohort(always-tag)
    "vcp_engine": vcp_engine,
    "oversold_reversal_engine": oversold_reversal_engine,
    "gapdown_reclaim_engine": gapdown_reclaim_engine,
    "gap_up_continuation_engine": gap_up_continuation_engine,
    "momentum_breakout_engine": momentum_breakout_engine,
    "pocket_pivot_engine": pocket_pivot_engine,
    "bb_squeeze_engine": bb_squeeze_engine,
    "ttm_squeeze_engine": ttm_squeeze_engine,
    "volume_money_surge_engine": volume_money_surge_engine,
    "volume_dryup_engine": volume_dryup_engine,
    "pullback_52w_engine": pullback_52w_engine,
    "tail_reversion_engine": tail_reversion_engine,
    "connors_rsi_engine": connors_rsi_engine,
    "anchored_vwap_engine": anchored_vwap_engine,
    "mtf_confluence_engine": mtf_confluence_engine,
    # orb/vwap(분봉)=미등록 → _not_implemented_engine (Stage-2서 실구현).
}
