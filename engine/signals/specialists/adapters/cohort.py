"""코호트축 엔진 어댑터(trend_state 3-state·reversal_confirmation falling-knife). measure-first 분류축.

adapters 패키지 분할(2026-06-14): god-file → 도메인 서브모듈. 동작·API 불변.
"""
from __future__ import annotations

from engine.shared.contracts.scanner_models import ClassifiedCandidate, SpecialistVote
from engine.shared.indicators.daily_indicators import wilder_atr
from engine.signals.specialists.adapters._helpers import (
    _not_evaluated,
)
from engine.signals.specialists.limit_up import compute_limit_up_distance
from engine.signals.specialists.overhead_supply import compute_overhead_supply
from engine.signals.specialists.reversal_confirmation import (
    TAG_CAPITULATION_VOLUME,
    TAG_NO_REVERSAL,
    TAG_REVERSAL_CONFIRMED,
    compute_reversal_signal,
)
from engine.signals.specialists.trend_state import TrendState, compute_trend_state

# trend quality 등간격 ordinal(박사토론 §169·flow/04 S3b-4·순서/부호만·fitted gap 없음). UPTREND>SIDEWAYS>
# DOWNTREND. DOWNTREND **hard-exclude 금지**(trend_quality=0일 뿐·support-reclaim reversion 생존). index는
# [0, len(TrendState)-1] 범위 → ranker swing_score.ordinal_score가 0-100 equal-step으로 매핑.
_TREND_ORDINAL: dict[TrendState, float] = {
    TrendState.DOWNTREND: 0.0,
    TrendState.SIDEWAYS: 1.0,
    TrendState.UPTREND: 2.0,
}


def trend_state_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """종목 자체 추세 상태(3-state) 태그 — S1 cohort 분류축(measure-first, family 무접촉).

    daily-structure 엔진처럼 history 있으면 항상 실행되되, 발화/미발화가 아니라 **항상 상태 태그**를
    emit한다(close_strength 동형 always-tag): STOCK_TREND_UPTREND/DOWNTREND/SIDEWAYS. 이 태그는
    랭킹·activation·진입 무영향(family={}·key_levels={}·playbook 없음) — 측정 cohort 그룹핑용 뿐.
    S3b-4부터는 **같은 compute로** trend_quality 등간격 ordinal raw(`trend_state_ord`)도 함께 실어보낸다
    (§169 중복 금지 — swing_measurement에서 재계산 안 함). raw_factors는 measurement snapshot(S0)·ranker
    swing family score(S3b)만 소비 = trade-inert(랭킹 정렬·cohort 태그 불변). 부재/불충분 → NOT_EVALUATED.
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
        raw_factors={"trend_state_ord": _TREND_ORDINAL[result.state]},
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


def overhead_supply_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """매물대(현재가 위 거래량 천장) 태그 — Market Map/Projection 측정축(measure-first·CONTEXT role).

    완료 일봉 VAP로 현재가(hist 마지막 완료봉 종가) 위 가까운 매물벽을 추정 → OVERHEAD_SUPPLY_
    HEAVY/LIGHT/CLEAR 태그 + key_levels(supply_zone_lo/hi/strength) emit. 랭킹/activation/진입 무영향
    (family={}·playbook 없음) — forward edge(매물 두꺼우면 상승 막히나·CLEAR면 더 오르나)를 측정하는
    cohort 그룹핑용. price/atr 모두 완료 일봉(hist)에서만 도출 = look-ahead-safe. history 부재/불충분/
    손상(bars_finite_valid 실패·atr None) → NOT_EVALUATED(honest, "매물 없음" 날조 아님).
    """
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("overhead_supply_engine", "OVERHEAD_SUPPLY", "NO_DAILY_HISTORY")
    atr = wilder_atr(hist, 14)
    if atr is None:
        return _not_evaluated("overhead_supply_engine", "OVERHEAD_SUPPLY", "UNUSABLE_DAILY_HISTORY")
    result = compute_overhead_supply(hist, price=hist[-1].close, atr=atr)
    if result is None:
        return _not_evaluated("overhead_supply_engine", "OVERHEAD_SUPPLY", "UNUSABLE_DAILY_HISTORY")
    key_levels: dict[str, float] = {}
    if result.zone_lo is not None and result.zone_hi is not None and result.zone_strength is not None:
        key_levels = {
            "supply_zone_lo": result.zone_lo,
            "supply_zone_hi": result.zone_hi,
            "supply_zone_strength": result.zone_strength,
        }
    return SpecialistVote(
        engine_name="overhead_supply_engine",
        family_scores={},
        votes=[result.bucket],
        key_levels=key_levels,
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
    )


def limit_up_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """상한가 거리(KR ±30% 하드 천장) 태그 — Market Map/Projection 측정축(measure-first·CONTEXT role).

    완료 일봉에서 오늘 상한가(prior_close x1.30 호가내림)까지 남은 상방 거리 → LIMIT_UP_NEAR/MID/FAR
    태그 + key_levels(limit_up_price 단일 가격만; 거리는 상한가 마감 dist==0 드롭 문제로 stamp 안 함)
    emit. 랭킹/activation/진입 무영향(family={}·playbook
    없음) — 상한가 근접이 momentum 강세인가 exhaustion 위험인가를 forward로 측정하는 cohort 그룹핑용.
    price=hist[-1].close·prior_close=hist[-2].close(detector 내부) 둘 다 완료봉=look-ahead-safe. history
    부재/<2봉/손상/비표준 제한폭(ETF/ETN/신규상장) → NOT_EVALUATED(honest, 상한가 날조 아님).
    """
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("limit_up_engine", "LIMIT_UP", "NO_DAILY_HISTORY")
    result = compute_limit_up_distance(hist, price=hist[-1].close)
    if result is None:
        return _not_evaluated("limit_up_engine", "LIMIT_UP", "UNUSABLE_OR_NON_STANDARD")
    return SpecialistVote(
        engine_name="limit_up_engine",
        family_scores={},
        votes=[result.bucket],
        # 거리(dist_pct)는 stamp 안 함 — 상한가 마감 dist==0이 ranker value<=0 드롭에 걸림(Codex MAJOR).
        # 측정은 버킷 태그(result.bucket), KeyLevels엔 단일 가격(항상>0)만.
        key_levels={"limit_up_price": result.limit_up_price},
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
    )
