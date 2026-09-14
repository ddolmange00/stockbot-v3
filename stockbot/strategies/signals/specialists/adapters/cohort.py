"""코호트축 엔진 어댑터(trend_state 3-state·reversal_confirmation falling-knife). cohort 분류축.

adapters 패키지 분할(2026-06-14): god-file → 도메인 서브모듈. 동작·API 불변.
"""
from __future__ import annotations

import math

from stockbot.market_data.indicators.daily_indicators import wilder_atr
from stockbot.markets.kr.signals.limit_up import compute_limit_up_distance
from stockbot.shared.contracts.scanner_models import ClassifiedCandidate, SpecialistVote
from stockbot.strategies.signals.specialists.adapters._helpers import (
    _evaluated_false,
    _not_evaluated,
)
from stockbot.strategies.signals.specialists.momentum_pullback import (
    MPL_SURGE_DAY,
    MPL_TIER_TAG,
    detect_momentum_pullback,
)
from stockbot.strategies.signals.specialists.reversal_confirmation import (
    TAG_CAPITULATION_VOLUME,
    TAG_NO_REVERSAL,
    TAG_REVERSAL_CONFIRMED,
    compute_reversal_signal,
)
from stockbot.strategies.signals.specialists.trend_state import TrendState, compute_trend_state
from stockbot.strategies.signals.specialists.trend_template import compute_trend_template
from stockbot.strategies.signals.specialists.wyckoff_spring import (
    WYCKOFF_SPRING_DETECTED,
    WYCKOFF_SPRING_TESTED,
    detect_wyckoff_spring,
)
from stockbot.structure.producers.fibonacci_levels import (
    FIB_LEVEL_ABSENT,
    FIB_LEVEL_PRESENT,
    compute_fibonacci_levels,
)
from stockbot.structure.producers.ma_levels import (
    MA_LEVEL_ABSENT,
    MA_LEVEL_PRESENT,
    compute_ma_levels,
)
from stockbot.structure.producers.overhead_supply import (
    compute_overhead_supply,
    compute_value_area,
)
from stockbot.structure.producers.weekly_levels import (
    WEEKLY_LEVEL_ABSENT,
    WEEKLY_LEVEL_PRESENT,
    compute_weekly_levels,
)
from stockbot.structure.trendline import (
    TRENDLINE_LEVEL_ABSENT,
    TRENDLINE_LEVEL_PRESENT,
    compute_trendlines,
)

# trend quality 등간격 ordinal(박사토론 §169·flow/04 S3b-4·순서/부호만·fitted gap 없음). UPTREND>SIDEWAYS>
# DOWNTREND. DOWNTREND **hard-exclude 금지**(trend_quality=0일 뿐·support-reclaim reversion 생존). index는
# [0, len(TrendState)-1] 범위 → ranker swing_score.ordinal_score가 0-100 equal-step으로 매핑.
_TREND_ORDINAL: dict[TrendState, float] = {
    TrendState.DOWNTREND: 0.0,
    TrendState.SIDEWAYS: 1.0,
    TrendState.UPTREND: 2.0,
}


def trend_state_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """종목 자체 추세 상태(3-state) 태그 — S1 cohort 분류축(family 무접촉).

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


def trend_template_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """Minervini Trend Template(SEPA 7기준) 추세 성숙도 태그 — DAILY_STRUCTURE cohort 분류축.

    trend_state_engine 동형 always-tag: history 있으면 TREND_TEMPLATE_PASS/NEAR/FAIL 중 하나를 항상
    emit(가격/MA/52주 구조 7기준 등급 — RS #8은 별도 rs_rating 엔진 축, 여기서 중복 산출 안 함). 랭킹·
    activation·진입 무영향(family={}·key_levels={}·playbook 없음) — trend_state(2-MA 3-state)의 상위집합
    으로, "추세 성숙도 x archetype"의 forward edge를 측정하는 cohort 그룹핑용(measure-first, 원칙 G).
    RS_LEADER 태그와 screener 레이어에서 AND 조합하면 완전 SEPA 8기준. 부재/불충분/손상 → NOT_EVALUATED.
    """
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("trend_template_engine", "TREND_TEMPLATE", "NO_DAILY_HISTORY")
    result = compute_trend_template(hist)
    if result is None:
        return _not_evaluated("trend_template_engine", "TREND_TEMPLATE", "UNUSABLE_DAILY_HISTORY")
    return SpecialistVote(
        engine_name="trend_template_engine",
        family_scores={},
        votes=[result.tag],
        key_levels={},
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
    )


def momentum_pullback_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """급등일-되돌림 눌림(donsan 3-tier) 태그 — DAILY_STRUCTURE 측정 cohort 축(family 무접촉).

    급등일(거래대금 급증 + 일봉 +15% 장대양봉) 이후 급등고점 대비 되돌림 tier(T1 8~15%·T2 15~30%·
    T3 33~55%)를 판정해 tier 태그(MPL_T1/T2/T3 DETECTED — momentum_pullback.MPL_TAGS)를 emit한다.
    trend_template_engine 동형 cohort 축이나 **조건부 발화**(급등일-되돌림 셋업이 있을 때만). 랭킹·family
    무영향(family={}). 진입권한(SL5 후속): T1/T2 tier 태그(MPL_T1/T2_DETECTED)는 랭커가 catalog grant-
    trigger 로 SWING_PULLBACK_BUY 를 재구성 부여(표준 grant 경로·prior-first) — 단 어댑터 자신은 stamp 하지
    않는다(``allowed_playbooks=[]``·SL1b 규율 유지). T3(33~55% 통발)는 grant 제외·기존 CRR 반전확인 게이트
    (falling-knife 방어) 경유. pullback_52w_engine(52주고 얕은 눌림)과 **직교**(같은 pullback 이름 미재사용·별도 신호).

    key_levels: 급등봉 저가(mpl_surge_low = 무효화 stop 후보) + tier 지지 이평(T1=SMA5·T2=SMA20이
    confluence support 앵커·T3은 깊어 MA 무앵커·surge_low만). 급등일이 있으면 참고 provenance
    MPL_SURGE_DAY도 함께(tier 무관·미등록 측정 태그). history 부재/불충분/손상 → NOT_EVALUATED·
    급등일 없거나 tier 미해당 → EVALUATED_FALSE(분석가능). measure-first(원칙 G·prior-first).
    """
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("momentum_pullback_engine", "MPL", "NO_DAILY_HISTORY")
    result = detect_momentum_pullback(hist)
    if result is None:
        return _not_evaluated("momentum_pullback_engine", "MPL", "UNUSABLE_DAILY_HISTORY")

    votes: list[str] = []
    key_levels: dict[str, float] = {}
    if result.surge_idx >= 0:
        votes.append(MPL_SURGE_DAY)                     # 참고 provenance(급등일 존재·tier 무관)
        if result.surge_low > 0:
            key_levels["mpl_surge_low"] = result.surge_low   # 무효화 stop 후보(급등봉 저가)
    if result.is_pullback:
        votes.append(MPL_TIER_TAG[result.tier])
        tier_ma = result.sma_fast_value if result.tier == 1 else (
            result.sma_slow_value if result.tier == 2 else None)   # T3=None(깊음·MA 무앵커)
        if tier_ma is not None and tier_ma > 0:
            key_levels["support"] = tier_ma             # confluence support 앵커(눌림 지지 이평)
    if not votes:
        return _evaluated_false("momentum_pullback_engine", "MPL")
    return SpecialistVote(
        engine_name="momentum_pullback_engine",
        family_scores={},
        votes=votes,
        key_levels=key_levels,
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
    )


def reversal_confirmation_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """falling-knife / 반전 확정 신호 태그 — S4 cohort 분류축(family 무접촉).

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
    """매물대(현재가 위 거래량 천장) 태그 — Market Map/Projection 측정축(CONTEXT role).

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
    price = hist[-1].close
    result = compute_overhead_supply(hist, price=price, atr=atr)
    if result is None:
        return _not_evaluated("overhead_supply_engine", "OVERHEAD_SUPPLY", "UNUSABLE_DAILY_HISTORY")
    key_levels: dict[str, float] = {}
    if result.zone_lo is not None and result.zone_hi is not None and result.zone_strength is not None:
        key_levels = {
            "supply_zone_lo": result.zone_lo,
            "supply_zone_hi": result.zone_hi,
            "supply_zone_strength": result.zone_strength,
        }
    # L-5: 정식 Value Area(POC/VAH/VAL) — 같은 히스토그램(compute_value_area SSOT)의 별개 축(전체 분포
    # 가치 S/R). all-or-nothing 스탬프(스키마 계약). None(불충분)이면 미스탬프(honest·supply_zone 독립).
    va = compute_value_area(hist, price=price, atr=atr)
    if va is not None:
        key_levels["vp_poc"] = va.poc
        key_levels["vp_vah"] = va.vah
        key_levels["vp_val"] = va.val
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
    """상한가 거리(KR ±30% 하드 천장) 태그 — Market Map/Projection 측정축(CONTEXT role).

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
        # 측정은 버킷 태그(result.bucket), KeyLevels엔 가격만(항상>0). prior_close = 상한가·정적 VI
        # 공통 base(직전 완료세션 종가) — L-7 정적 VI(±10%) 레벨 산출의 정확 소스(상한가 tick-내림은
        # 역산 불가 판정: worst ~4틱·49% tick-mismatch). 항상>0(ranker 드롭 무관)·first-writer(단일 producer).
        key_levels={"limit_up_price": result.limit_up_price, "prior_close": result.prior_close},
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
    )


def _level_key_levels(
    prefix: str, support: float | None, resistance: float | None
) -> dict[str, float]:
    """멀티TF 레벨을 **네임스페이스 키**(f"{prefix}_support"/f"{prefix}_resistance")로 방출.

    ⚠️ plain "support"/"resistance" 방출 금지(검수 F1 CONFIRMED): plain 키는 ranker min/max 병합이
    kl.support/resistance 를 움직여 level_respect activation arming·support_break 무효화 veto 임계를
    침묵 변경한다(min-merge 라 주봉 원거리 swing-low 가 intraday support 를 덮어 veto 약화).
    네임스페이스 키는 L-6 멀티TF 병합기가 의도적으로 소비할 원료 — 그 전까지 plain S/R·activation·
    veto 무접촉(재발 방지 가드 = test_multitf_level_adapters). 양수 유한만(merge 가드와 정합).
    """
    kl: dict[str, float] = {}
    if support is not None and math.isfinite(support) and support > 0:
        kl[f"{prefix}_support"] = support
    if resistance is not None and math.isfinite(resistance) and resistance > 0:
        kl[f"{prefix}_resistance"] = resistance
    return kl


def weekly_levels_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """주봉 스윙 지지/저항 레벨 — 멀티TF 레벨 맵 L-1(CONTEXT role, playbook 없음).

    완료 일봉→주봉 집계→현재가 근방 최근접 주봉 swing-low/swing-high 를 **네임스페이스 키**
    weekly_support/weekly_resistance 로 방출 — L-6 멀티TF 병합기가 의도적으로 소비할 원료(plain
    S/R·activation·veto 무접촉, 검수 F1). 랭킹/activation/진입 무영향(family={}·playbook 없음) —
    주봉 저항선 첫 산출(research/04 I1 §3: 코드상 부재)이라 멀티TF 측정축.
    price=hist[-1].close(완료봉)·look-ahead-safe. 부재/불충분 → NOT_EVALUATED.
    """
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("weekly_levels_engine", "WEEKLY_LEVEL", "NO_DAILY_HISTORY")
    result = compute_weekly_levels(hist, price=hist[-1].close)
    if result is None:
        return _not_evaluated("weekly_levels_engine", "WEEKLY_LEVEL", "UNUSABLE_DAILY_HISTORY")
    key_levels = _level_key_levels("weekly", result.support, result.resistance)
    tag = WEEKLY_LEVEL_PRESENT if key_levels else WEEKLY_LEVEL_ABSENT
    return SpecialistVote(
        engine_name="weekly_levels_engine",
        family_scores={},
        votes=[tag],
        key_levels=key_levels,
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
    )


def ma_levels_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """이동평균 동적 지지/저항 레벨 — 멀티TF 레벨 맵 L-2(CONTEXT role, playbook 없음).

    한국 HTS 표준 MA {5,20,60,120,224} 중 현재가 근접(|price-MA|<=2ATR) MA 를 **네임스페이스 키**
    ma_support/ma_resistance 로 방출(아래 최근접 strict <·위 최근접 strict >) — L-6 병합기 원료
    (plain S/R·activation·veto 무접촉, 검수 F1). [상충] 이평선은 단독 트리거 금지·confluence 가점
    소스(research/03 E1 §4)라 CONTEXT role. atr=wilder_atr(hist,14), price=hist[-1].close 둘 다
    완료봉=look-ahead-safe. 부재/불충분/근접 MA 전무 → NOT_EVALUATED.
    """
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("ma_levels_engine", "MA_LEVEL", "NO_DAILY_HISTORY")
    atr = wilder_atr(hist, 14)
    if atr is None:
        return _not_evaluated("ma_levels_engine", "MA_LEVEL", "UNUSABLE_DAILY_HISTORY")
    result = compute_ma_levels(hist, price=hist[-1].close, atr=atr)
    if result is None:
        return _not_evaluated("ma_levels_engine", "MA_LEVEL", "UNUSABLE_DAILY_HISTORY")
    key_levels = _level_key_levels("ma", result.support, result.resistance)
    tag = MA_LEVEL_PRESENT if key_levels else MA_LEVEL_ABSENT
    return SpecialistVote(
        engine_name="ma_levels_engine",
        family_scores={},
        votes=[tag],
        key_levels=key_levels,
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
    )


def fibonacci_levels_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """피보나치 되돌림/확장 지지·저항 레벨 — 멀티TF 레벨 맵 L-3(CONTEXT role, playbook 없음).

    최근 확정 상승 임펄스(진폭>=3ATR)에서 되돌림 38.2/50/61.8%(현재가 아래)·확장 127.2/161.8%(위)를
    현재가 근방 최근접 1개씩 **네임스페이스 키** fib_support/fib_resistance 로 방출 — L-6 병합기 원료
    (plain S/R·activation·veto 무접촉, 검수 F1). [합의] 단독 사용 금지·confluence 확인 필수
    (research/03 E1 §5)라 CONTEXT role. atr=wilder_atr(hist,14), price=hist[-1].close 완료봉=
    look-ahead-safe. 부재/임펄스 미형성/진폭 미달 → NOT_EVALUATED.
    """
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("fibonacci_levels_engine", "FIB_LEVEL", "NO_DAILY_HISTORY")
    atr = wilder_atr(hist, 14)
    if atr is None:
        return _not_evaluated("fibonacci_levels_engine", "FIB_LEVEL", "UNUSABLE_DAILY_HISTORY")
    result = compute_fibonacci_levels(hist, price=hist[-1].close, atr=atr)
    if result is None:
        return _not_evaluated("fibonacci_levels_engine", "FIB_LEVEL", "UNUSABLE_DAILY_HISTORY")
    key_levels = _level_key_levels("fib", result.support, result.resistance)
    tag = FIB_LEVEL_PRESENT if key_levels else FIB_LEVEL_ABSENT
    return SpecialistVote(
        engine_name="fibonacci_levels_engine",
        family_scores={},
        votes=[tag],
        key_levels=key_levels,
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
    )


def trendline_levels_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """빗각(대각) 추세선 지지/저항 레벨 — 멀티TF 레벨 맵 L-8(CONTEXT role, playbook 없음).

    완료 일봉에서 동측 swing 피벗 쌍으로 유효 추세선(≥3 터치·무관통)을 세워 현재가 아래 지지선·위
    저항선을 **네임스페이스 키** trendline_support/trendline_resistance 로 방출 — L-6 병합기 원료
    (plain S/R·activation·veto 무접촉, 검수 F1·weekly/ma/fib 선례 동형). trade/levels 최초 빗각
    producer(수평 레벨만 있던 이원화 해소). atr=wilder_atr(hist,14)·price=hist[-1].close 둘 다
    완료봉=look-ahead-safe(투영만 오늘). 부재/봉수 부족/손상 → NOT_EVALUATED, 유효선 0 → ABSENT.
    """
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("trendline_levels_engine", "TRENDLINE_LEVEL", "NO_DAILY_HISTORY")
    atr = wilder_atr(hist, 14)
    if atr is None:
        return _not_evaluated("trendline_levels_engine", "TRENDLINE_LEVEL", "UNUSABLE_DAILY_HISTORY")
    result = compute_trendlines(hist, price=hist[-1].close, atr=atr)
    if result is None:
        return _not_evaluated("trendline_levels_engine", "TRENDLINE_LEVEL", "UNUSABLE_DAILY_HISTORY")
    key_levels = _level_key_levels("trendline", result.support, result.resistance)
    tag = TRENDLINE_LEVEL_PRESENT if key_levels else TRENDLINE_LEVEL_ABSENT
    return SpecialistVote(
        engine_name="trendline_levels_engine",
        family_scores={},
        votes=[tag],
        key_levels=key_levels,
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
    )


def wyckoff_spring_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """Wyckoff Spring(레인지 지지 거짓 이탈 + 리클레임) 태그 — DAILY_STRUCTURE ENTRY_SETUP 축.

    momentum_pullback_engine 동형 규율: 어댑터는 votes(DETECTED/TESTED)·key_levels 만 산출하고
    stamp 하지 않는다(``allowed_playbooks=[]``·SL1b) — 진입권한(WYCKOFF_SPRING)은 랭커가 catalog
    grant-trigger(WYCKOFF_SPRING_DETECTED)로 재구성 부여(표준 grant 경로·prior-first).

    key_levels: ``support`` = 리클레임한 레인지 지지(confluence support 앵커 — S10 stop_source
    support_zone_lo 가 이 클러스터 하단을 소비) + ``wyckoff_spring_low`` = spring 저점(무효화 스톱
    후보·provenance — mpl_surge_low 동형 비화이트리스트 참고 레벨). history 부재/불충분/손상 →
    NOT_EVALUATED · spring 없음 → EVALUATED_FALSE(분석가능).
    """
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("wyckoff_spring_engine", "WYCKOFF_SPRING", "NO_DAILY_HISTORY")
    result = detect_wyckoff_spring(hist)
    if result is None:
        return _not_evaluated("wyckoff_spring_engine", "WYCKOFF_SPRING", "UNUSABLE_DAILY_HISTORY")
    if not result.detected:
        return _evaluated_false("wyckoff_spring_engine", "WYCKOFF_SPRING")
    votes = [WYCKOFF_SPRING_DETECTED]
    if result.tested:
        votes.append(WYCKOFF_SPRING_TESTED)
    key_levels: dict[str, float] = {}
    if result.support > 0:
        key_levels["support"] = result.support
    if result.spring_low > 0:
        key_levels["wyckoff_spring_low"] = result.spring_low
    return SpecialistVote(
        engine_name="wyckoff_spring_engine",
        family_scores={},
        votes=votes,
        key_levels=key_levels,
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
    )
