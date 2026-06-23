"""swing_score 순수 스코어러 단위테스트 — S3b-2 (reversion coarse band·flow/04·박사토론 §10)."""
from __future__ import annotations

from engine.ranking.swing_score import reversion_band


def test_reversion_band_moderate_is_sweet():
    # connors moderate oversold[5,15) = mean-reversion sweet → 100
    assert reversion_band(10.0, good_lo=5.0, good_hi=15.0) == 100.0
    assert reversion_band(5.0, good_lo=5.0, good_hi=15.0) == 100.0   # good_lo 포함(half-open)


def test_reversion_band_extremes_zero():
    assert reversion_band(3.0, good_lo=5.0, good_hi=15.0) == 0.0     # falling knife <5
    assert reversion_band(15.0, good_lo=5.0, good_hi=15.0) == 0.0    # good_hi 제외(non-oversold)
    assert reversion_band(40.0, good_lo=5.0, good_hi=15.0) == 0.0    # 과매수 아님


def test_reversion_band_pullback_thresholds_reuse():
    # pullback ratio 공용(good_lo=0.90·good_hi=0.95) — 함수는 경계만 받는 범용
    assert reversion_band(0.92, good_lo=0.90, good_hi=0.95) == 100.0
    assert reversion_band(0.85, good_lo=0.90, good_hi=0.95) == 0.0
    assert reversion_band(0.99, good_lo=0.90, good_hi=0.95) == 0.0


def test_reversion_band_none_passthrough():
    # None(데이터 부족/invalid) → None(날조 금지·coverage gap으로 scout fallback)
    assert reversion_band(None, good_lo=5.0, good_hi=15.0) is None


def test_reversion_band_hi_inclusive_boundary():
    # hi_inclusive=True(pullback closed [lo,hi]): good_hi 정확히=100. half-open(default)=0.
    # detect_52w_high_pullback의 `ratio<=hi` 계약과 일치(connors는 `crsi<oversold` half-open).
    assert reversion_band(0.95, good_lo=0.90, good_hi=0.95, hi_inclusive=True) == 100.0
    assert reversion_band(0.95, good_lo=0.90, good_hi=0.95) == 0.0          # default half-open 제외
    assert reversion_band(15.0, good_lo=5.0, good_hi=15.0, hi_inclusive=True) == 100.0
