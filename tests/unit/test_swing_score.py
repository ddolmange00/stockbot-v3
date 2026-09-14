"""swing_score 순수 스코어러 단위테스트 — S3b-2 (reversion coarse band·flow/04·박사토론 §10)."""
from __future__ import annotations

from stockbot.strategies.ranking.swing_score import momentum_affine, ordinal_score, reversion_band


def test_reversion_band_moderate_is_sweet():
    # connors moderate oversold[5,15) = mean-reversion sweet → 100
    assert reversion_band(10.0, good_lo=5.0, good_hi=15.0) == 100.0
    assert reversion_band(5.0, good_lo=5.0, good_hi=15.0) == 100.0   # good_lo 포함(half-open)


def test_reversion_band_extremes_absent():
    # 밴드 밖 = None(absent·"반전 셋업 아님") — 0(나쁨) 아님. 돌파/모멘텀 리더가 available-mean서 안 깎임(S2 수정).
    assert reversion_band(3.0, good_lo=5.0, good_hi=15.0) is None     # falling knife <5
    assert reversion_band(15.0, good_lo=5.0, good_hi=15.0) is None    # good_hi 제외(non-oversold)
    assert reversion_band(40.0, good_lo=5.0, good_hi=15.0) is None    # 과매수 아님


def test_reversion_band_pullback_thresholds_reuse():
    # pullback ratio 공용(good_lo=0.90·good_hi=0.95) — 함수는 경계만 받는 범용
    assert reversion_band(0.92, good_lo=0.90, good_hi=0.95) == 100.0
    assert reversion_band(0.85, good_lo=0.90, good_hi=0.95) is None    # 밴드 밖 = absent(S2 수정)
    assert reversion_band(0.99, good_lo=0.90, good_hi=0.95) is None    # 밴드 밖 = absent


def test_reversion_band_none_passthrough():
    # None(데이터 부족/invalid) → None(날조 금지·coverage gap으로 scout fallback)
    assert reversion_band(None, good_lo=5.0, good_hi=15.0) is None


def test_reversion_band_hi_inclusive_boundary():
    # hi_inclusive=True(pullback closed [lo,hi]): good_hi 정확히=100. half-open(default)=0.
    # detect_52w_high_pullback의 `ratio<=hi` 계약과 일치(connors는 `crsi<oversold` half-open).
    assert reversion_band(0.95, good_lo=0.90, good_hi=0.95, hi_inclusive=True) == 100.0
    assert reversion_band(0.95, good_lo=0.90, good_hi=0.95) is None         # half-open 제외 = absent(S2)
    assert reversion_band(15.0, good_lo=5.0, good_hi=15.0, hi_inclusive=True) == 100.0


def test_ordinal_score_equal_step():
    # §169 등간격: 3-state ordinal 0/1/2 → 0/50/100(fitted gap 없음·cardinal 거리 날조 금지).
    assert ordinal_score(0.0, n_levels=3) == 0.0
    assert ordinal_score(1.0, n_levels=3) == 50.0
    assert ordinal_score(2.0, n_levels=3) == 100.0


def test_ordinal_score_out_of_range_and_degenerate():
    assert ordinal_score(3.0, n_levels=3) is None      # index > n_levels-1
    assert ordinal_score(-1.0, n_levels=3) is None     # index < 0
    assert ordinal_score(1.0, n_levels=1) is None      # n_levels<2 (등간격 불가·div by zero 차단)
    assert ordinal_score(None, n_levels=3) is None


def test_momentum_affine_endpoints_and_mid():
    # §167: universe percentile rating(1-99) → ((r-1)/98)*100 affine. 1→0·50→50·99→100.
    assert momentum_affine(1.0) == 0.0
    assert momentum_affine(50.0) == 50.0
    assert momentum_affine(99.0) == 100.0


def test_momentum_affine_out_of_range_and_none():
    assert momentum_affine(0.0) is None        # rating<1 (계약 위반·percentile 1-99)
    assert momentum_affine(100.0) is None       # rating>99
    assert momentum_affine(None) is None
