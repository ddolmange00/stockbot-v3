"""Swing 전용 스코어러 — day(linear mid-rank)와 다른 신호 처리 (flow/04 S3b·박사토론 §10).

swing 신호는 비단조(reversion)·횡단면 percentile(momentum)·categorical(trend)이라 day의 linear
mid-rank(`factor_normalize.normalize_batch`)를 그대로 못 쓴다. raw를 신호 성격별 per-candidate 스코어러로
0-100화한 뒤 candidate_ranker가 family 2-level(family 내/간 available-mean·§156)로 합성한다:
- **reversion**(connors·pullback): 비단조 hump → coarse band(`reversion_band`). 적정 구간=100·밖=absent(None).
- **trend/support**: categorical StrEnum → equal-step ordinal(`ordinal_score`). UPTREND>SIDEWAYS>DOWNTREND.
- **momentum**(rs_rating): 이미 universe percentile → affine 매핑(`momentum_affine`·normalize BYPASS·재rank 금지).

**LIVE 규율**(박사토론 §10·과적합 0): sign-only·**frozen 경계만**(호출자가 기존 ConnorsRsiParams/
PullbackParams 주입·신규 상수 0)·equal-step. trapezoid 연속·cardinal 간격·saturating은 shadow/measurement.
S3b-2/3 = reversion(connors_rsi·pullback_ratio)·S3b-4 = trend_quality(trend_state_ord)·S3b-5 =
support_structure(support_state_ord)·S3b-6 = value_quality(fund_quality·sue coarse)·S3b-7 = momentum
(rs_rating affine·BYPASS normalize). accumulation(flow intensity·kr_flow)는 owner #5 defer(소비처
배선·forward 검증 후). 전부 equal-step ordinal/band/affine·sign-only(원칙 D — dead 스코어러 금지).
"""
from __future__ import annotations


def reversion_band(
    value: float | None, *, good_lo: float, good_hi: float, hi_inclusive: bool = False
) -> float | None:
    """비단조 reversion coarse band(박사토론 §10): 적정 구간=100·밖=None(absent·"반전 셋업 아님").

    connors_rsi(good_lo=oversold_strong 5·good_hi=oversold 15 → moderate oversold=sweet 100·falling
    knife<5=None·non-oversold>=15=None·**half-open** [lo,hi): OVERSOLD=`crsi<oversold` 계약 일치)·pullback
    ratio(good_lo=0.90·good_hi=0.95·**closed** [lo,hi]: detect_52w_high_pullback `lo<=ratio<=hi` 계약
    일치 → hi_inclusive=True). 신호별 경계 정직성(`hi_inclusive`)으로 각 detector의 기존 band 의미를
    그대로 보존 — **frozen 경계만**(호출자가 ConnorsRsiParams/PullbackParams 주입·신규 상수 0·1 DoF).
    linear rank가 부호를 잘못 인코딩하는 비단조 신호용(Lehmann/JT1990 단기반전=loser sort 평균회귀·
    극단↑ 아님).

    **밴드 밖 = None(absent)이지 0(나쁨)이 아니다** (prior-first 랭킹 배선 이후·S2 수정 2026-07-10):
    context_score가 質(day/swing available-mean)을 정렬키로 쓰므로, 밖=0이면 "reversion 셋업이 아니라는
    이유로" 돌파·모멘텀 리더가 강등된다(직교 전략 anti-correlated). None(absent)이면 available-mean에서
    제외되어 momentum/trend family만으로 質이 산출된다(available-weight 규율). falling knife 위험은
    reversion_band의 역할이 아니라 별도 신호(REVERSAL_CANDLE_CONFIRMED 부재·risk family)가 커버. None→None.
    """
    if value is None:
        return None
    in_band = good_lo <= value <= good_hi if hi_inclusive else good_lo <= value < good_hi
    return 100.0 if in_band else None


def momentum_affine(rating: float | None) -> float | None:
    """이미 산출된 universe percentile rating(1-99)을 0-100으로 parameter-free affine 매핑(§167).

    `((rating-1)/98)*100`. rs_rating은 **provider top-N liquid universe** 횡단면 percentile(krx_rs_provider
    build 시점·rs_rating.py:90-97)이라 이미 정규화돼 있다 → **normalize_batch BYPASS(재rank 금지)**. scout
    survivor로 재rank하면 `P(F≤x|scout_passed)` selection-conditioned 오염·day-to-day drift(박사토론 (a)
    만장일치). 단조(momentum monotone). 범위 밖(<1·>99)/None → None(계약 honest·날조 금지).
    """
    if rating is None:
        return None
    if not 1.0 <= rating <= 99.0:
        return None
    return (rating - 1.0) / 98.0 * 100.0


def ordinal_score(value: float | None, *, n_levels: int) -> float | None:
    """등간격 ordinal → 0-100(박사토론 §169·**순서/부호만**·cardinal 거리 날조 금지).

    `value`=ordinal index ∈ [0, n_levels-1](낮을수록 약·높을수록 강)·equal-step `value/(n_levels-1)*100`
    (fitted gap 없음). 3-state(trend UPTREND>SIDEWAYS>DOWNTREND)면 0/50/100. categorical StrEnum을
    cardinal(UP:100·SIDE:50 등 임의 간격)로 박으면 combine mean에 hand-weight 밀반입(AUC-0.49 축소판)이라
    등간격만 LIVE. 범위 밖/n_levels<2 → None(계약 위반 honest). None→None.
    """
    if value is None:
        return None
    if n_levels < 2 or not 0.0 <= value <= n_levels - 1:
        return None
    return value / (n_levels - 1) * 100.0
