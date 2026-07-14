"""C1c RETEST phase-1 순수 판정 분기표 테스트 (break_observed · retest_confirmed).

phase-1 은 trade-inert(순수 함수) — 래치 상태·shadow 배선은 C1c-1b(별도·safety-auditor).
"""
from __future__ import annotations

import pytest
from trade.entry.retest import break_observed, retest_confirmed


# ── break_observed (돌파 관측 = close > level*(1+buf/100)) ──────────────────────────
def test_break_observed_close_clears_level_by_buffer():
    # level=100, buf=0.5% → 임계 100.5. close=101 > 100.5 → 돌파.
    assert break_observed(resistance_level=100.0, reference_close=101.0, buffer_pct=0.5) is True


def test_break_observed_close_within_buffer_is_no_break():
    # close=100.4 < 임계 100.5 → 미돌파(버퍼 미달 = 스탑헌팅/노이즈 배제).
    assert break_observed(resistance_level=100.0, reference_close=100.4, buffer_pct=0.5) is False
    # 레벨 정타(close==level)도 미돌파.
    assert break_observed(resistance_level=100.0, reference_close=100.0, buffer_pct=0.5) is False


def test_break_observed_zero_buffer_strict_above():
    # buf=0 → close > level 엄격.
    assert break_observed(resistance_level=100.0, reference_close=100.01, buffer_pct=0.0) is True
    assert break_observed(resistance_level=100.0, reference_close=100.0, buffer_pct=0.0) is False


@pytest.mark.parametrize("level,close", [
    (None, 101.0), (100.0, None), (0.0, 101.0), (float("nan"), 101.0),
    (100.0, float("inf")), (-5.0, 101.0),
])
def test_break_observed_honest_fail_open(level, close):
    """레벨/종가 부재·비유한·<=0 → False(돌파 날조 금지·가비지 피드 방어)."""
    assert break_observed(resistance_level=level, reference_close=close, buffer_pct=0.5) is False


def test_break_observed_bad_buffer_fails_loud():
    with pytest.raises(ValueError, match="buffer_pct"):
        break_observed(resistance_level=100.0, reference_close=101.0, buffer_pct=100.0)
    with pytest.raises(ValueError, match="buffer_pct"):
        break_observed(resistance_level=100.0, reference_close=101.0, buffer_pct=-1.0)


# ── retest_confirmed (되돌림 터치 ∧ 종가 홀드) ─────────────────────────────────────
def test_retest_confirmed_touch_and_hold():
    # level=100(반전된 지지). low=100.2(레벨 근처 터치·tol 0.5%→임계 100.5), close=100.8(레벨 위 홀드).
    assert retest_confirmed(
        broken_level=100.0, bar_low=100.2, reference_close=100.8, tol_pct=0.5) is True


def test_retest_confirmed_no_pullback_is_unconfirmed():
    # 고공행진(low=101.0 > 임계 100.5) = 아직 리테스트 안 옴 → 미확인.
    assert retest_confirmed(
        broken_level=100.0, bar_low=101.0, reference_close=101.5, tol_pct=0.5) is False


def test_retest_confirmed_close_below_level_is_support_fail():
    # 되돌아왔으나(low=99.5 터치) 종가가 레벨 아래(close=99.8 < 100) = 지지 실패 → 미확인.
    assert retest_confirmed(
        broken_level=100.0, bar_low=99.5, reference_close=99.8, tol_pct=0.5) is False


def test_retest_confirmed_close_at_level_holds():
    # close==level 은 홀드(>=) 로 인정.
    assert retest_confirmed(
        broken_level=100.0, bar_low=100.1, reference_close=100.0, tol_pct=0.5) is True


@pytest.mark.parametrize("level,low,close", [
    (None, 100.2, 100.8), (100.0, None, 100.8), (100.0, 100.2, None),
    (0.0, 100.2, 100.8), (100.0, float("nan"), 100.8), (100.0, 100.2, float("inf")),
])
def test_retest_confirmed_honest_fail_open(level, low, close):
    assert retest_confirmed(
        broken_level=level, bar_low=low, reference_close=close, tol_pct=0.5) is False


def test_retest_confirmed_bad_tol_fails_loud():
    with pytest.raises(ValueError, match="tol_pct"):
        retest_confirmed(broken_level=100.0, bar_low=100.2, reference_close=100.8, tol_pct=150.0)
