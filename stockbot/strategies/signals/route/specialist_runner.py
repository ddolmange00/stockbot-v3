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

from stockbot.shared.contracts.scanner_models import ClassifiedCandidate, SpecialistVote
from stockbot.shared.utils.logging import get_logger
from stockbot.strategies.signals.flow_signals.close_strength import compute_close_strength
from stockbot.strategies.signals.specialists.adapters import (
    anchored_vwap_engine,
    ascending_triangle_engine,
    bb_squeeze_engine,
    bull_flag_engine,
    bull_pennant_engine,
    connors_rsi_engine,
    crr_engine,
    cup_handle_engine,
    descending_triangle_engine,
    double_bottom_engine,
    double_top_engine,
    falling_wedge_engine,
    fibonacci_levels_engine,
    gap_up_continuation_engine,
    gapdown_reclaim_engine,
    head_shoulders_top_engine,
    inverse_head_shoulders_engine,
    island_bottom_engine,
    limit_up_engine,
    ma_levels_engine,
    momentum_breakout_engine,
    momentum_pullback_engine,
    mtf_confluence_engine,
    overhead_supply_engine,
    oversold_reversal_engine,
    pocket_pivot_engine,
    price_channel_engine,
    pullback_52w_engine,
    rectangle_breakout_engine,
    reversal_confirmation_engine,
    rounding_bottom_engine,
    symmetrical_triangle_engine,
    tail_reversion_engine,
    trend_state_engine,
    trend_template_engine,
    trendline_levels_engine,
    triple_bottom_engine,
    ttm_squeeze_engine,
    vcp_engine,
    volume_dryup_engine,
    volume_money_surge_engine,
    weekly_levels_engine,
    wyckoff_spring_engine,
)

log = get_logger(__name__)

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
    """Run every routed specialist, isolating each engine's failure (F 등록부 G).

    A single specialist raising (a pattern-detector bug on one bar shape, a bad-data crash)
    must NOT abort the whole scan and drop ALL candidate output. On an unexpected exception we
    log a WARNING and substitute an honest error vote (empty family_scores = ranking/measurement
    무영향, same 정직성 규율 as the NOT_IMPLEMENTED path) so the remaining engines' verdicts are
    preserved. A persistent bug surfaces as a repeated per-engine warning, not a silent scan kill.
    """
    votes: list[SpecialistVote] = []
    for e in engines:
        try:
            votes.append(run_specialist(e, classified))
        except Exception as exc:
            log.warning(
                "specialist_engine_failed",
                extra={
                    "engine": e,
                    "symbol": classified.scout.symbol,
                    "error_type": type(exc).__name__,
                    "error": str(exc),
                },
            )
            votes.append(_engine_error_vote(e))
    return votes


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


def _engine_error_vote(engine_name: str) -> SpecialistVote:
    """엔진이 예외로 죽었을 때 대체하는 정직 vote(family_scores 비움 = 랭킹·측정 무영향)."""
    return SpecialistVote(
        engine_name=engine_name,
        family_scores={},
        votes=[f"ENGINE_ERROR:{engine_name}"],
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
    """시장 레짐을 **vote-only soft 마커**로 부착(activation 게이트 아님).

    2026-06-13 대표님 지침: 시장 추세(kospi_trend_ok)는 진입을 전역 차단하는 hard gate에서
    제거됐다 — 하락장이라고 좋은 가격에 도달한 좋은 종목을 차단하면 value/pullback 진입을 죽인다.
    레짐은 ①trader-side 소프트 가중치(RiskEngine REGIME_WEAK risk_score, 차단 아님) ②P5-1
    KospiRegimeState BULL/SIDEWAYS/BEAR 코호트 측정축(forward edge를 레짐별로 측정)으로 분리된다.
    스캐너는 라이브 KOSPI 지수를 갖지 않으므로(레짐 평가는 trader-side) 여기선 게이트도 점수도
    달지 않고, 게이트가 의도적으로 제거됐음을 표시하는 감사 마커만 emit한다(family_scores·
    activation_conditions·key_levels 전부 비움 — pocket_pivot vote-only 선례 3948723 동형).
    """
    return SpecialistVote(
        engine_name="regime_engine",
        family_scores={},
        votes=["KOSPI_REGIME_SOFT_WEIGHT"],
        key_levels={},
        activation_conditions=[],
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
    "trend_template_engine": trend_template_engine,  # S1+: SEPA 7기준 추세 성숙도 cohort(always-tag)
    "reversal_confirmation_engine": reversal_confirmation_engine,  # S4: falling-knife cohort(always-tag)
    "overhead_supply_engine": overhead_supply_engine,  # 매물대(VAP 천장) CONTEXT 측정축(always-tag)
    "limit_up_engine": limit_up_engine,  # 상한가 거리(±30% 하드 천장) CONTEXT 측정축(always-tag)
    "weekly_levels_engine": weekly_levels_engine,  # L-1 주봉 스윙 S/R 레벨(CONTEXT, confluence 합류)
    "ma_levels_engine": ma_levels_engine,  # L-2 MA {5,20,60,120,224} 동적 S/R 레벨(CONTEXT, confluence)
    "fibonacci_levels_engine": fibonacci_levels_engine,  # L-3 피보 되돌림/확장 S/R 레벨(CONTEXT, confluence)
    "trendline_levels_engine": trendline_levels_engine,  # L-8 빗각 추세선 S/R 레벨(CONTEXT, confluence)
    "vcp_engine": vcp_engine,
    "cup_handle_engine": cup_handle_engine,
    "rectangle_breakout_engine": rectangle_breakout_engine,
    "ascending_triangle_engine": ascending_triangle_engine,
    "bull_flag_engine": bull_flag_engine,
    "falling_wedge_engine": falling_wedge_engine,
    "double_bottom_engine": double_bottom_engine,
    "symmetrical_triangle_engine": symmetrical_triangle_engine,
    "bull_pennant_engine": bull_pennant_engine,
    "inverse_head_shoulders_engine": inverse_head_shoulders_engine,
    "triple_bottom_engine": triple_bottom_engine,
    "rounding_bottom_engine": rounding_bottom_engine,
    "descending_triangle_engine": descending_triangle_engine,
    "double_top_engine": double_top_engine,
    "head_shoulders_top_engine": head_shoulders_top_engine,
    "price_channel_engine": price_channel_engine,
    "island_bottom_engine": island_bottom_engine,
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
    "crr_engine": crr_engine,  # CRR 하락추세 저점매수 CONTEXT 태그(랭커가 VALUE_PULLBACK_BUY 부여)
    "momentum_pullback_engine": momentum_pullback_engine,  # 급등일-되돌림 3-tier 눌림 cohort(donsan)
    "wyckoff_spring_engine": wyckoff_spring_engine,  # Wyckoff Spring 레인지 거짓이탈+리클레임(배치2 S10)
    "anchored_vwap_engine": anchored_vwap_engine,
    "mtf_confluence_engine": mtf_confluence_engine,
    # orb/vwap(분봉)=미등록 → _not_implemented_engine (Stage-2서 실구현).
}
