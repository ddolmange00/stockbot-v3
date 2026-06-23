"""Swing 전용 스코어러 — day(linear mid-rank)와 다른 신호 처리 (flow/04 S3b·박사토론 §10).

swing 신호는 비단조(reversion)·횡단면 percentile(momentum)·categorical(trend)이라 day의 linear
mid-rank(`factor_normalize.normalize_batch`)를 그대로 못 쓴다. raw를 신호 성격별 per-candidate 스코어러로
0-100화한 뒤 candidate_ranker가 family 2-level(family 내/간 available-mean·§156)로 합성한다:
- **reversion**(connors·pullback): 비단조 hump → coarse band(`reversion_band`). 적정 구간=100·극단=0.
- **momentum**(rs_rating): 이미 universe percentile → affine 매핑(재rank 금지) — 후속.
- **trend/support**: categorical → equal-step ordinal — 후속.

**LIVE 규율**(박사토론 §10·과적합 0): sign-only·**frozen 경계만**(호출자가 기존 ConnorsRsiParams/
PullbackParams 주입·신규 상수 0)·equal-step. trapezoid 연속·cardinal 간격·saturating은 shadow/measurement.
S3b-2/3 = reversion coarse band(connors_rsi·pullback_ratio). momentum·trend은 소비처 배선과 함께 후속
점진(원칙 D — dead 스코어러 선제 생성 금지).
"""
from __future__ import annotations


def reversion_band(
    value: float | None, *, good_lo: float, good_hi: float, hi_inclusive: bool = False
) -> float | None:
    """비단조 reversion coarse band(박사토론 §10): 적정 구간=100·극단/밖=0.

    connors_rsi(good_lo=oversold_strong 5·good_hi=oversold 15 → moderate oversold=sweet 100·falling
    knife<5=0·non-oversold>=15=0·**half-open** [lo,hi): OVERSOLD=`crsi<oversold` 계약 일치)·pullback
    ratio(good_lo=0.90·good_hi=0.95·**closed** [lo,hi]: detect_52w_high_pullback `lo<=ratio<=hi` 계약
    일치 → hi_inclusive=True). 신호별 경계 정직성(`hi_inclusive`)으로 각 detector의 기존 band 의미를
    그대로 보존 — **frozen 경계만**(호출자가 ConnorsRsiParams/PullbackParams 주입·신규 상수 0·1 DoF).
    linear rank가 부호를 잘못 인코딩하는 비단조 신호용(Lehmann/JT1990 단기반전=loser sort 평균회귀·
    극단↑ 아님). None→None.
    """
    if value is None:
        return None
    in_band = good_lo <= value <= good_hi if hi_inclusive else good_lo <= value < good_hi
    return 100.0 if in_band else 0.0
