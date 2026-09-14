"""C1c RETEST phase-1 순수 판정 분기표 테스트 (break_observed · retest_confirmed).

phase-1 은 trade-inert(순수 함수) — 래치 상태·shadow 배선은 C1c-1b(별도·safety-auditor).
"""
from __future__ import annotations

from dataclasses import dataclass

import pytest

from stockbot.entry.retest import (
    break_failed,
    break_observed,
    hold_above_n_bars,
    rejection_wick,
    retest_confirmed,
    touched_level,
)


@dataclass(frozen=True)
class _Bar:
    """확정 분봉 stub (RetestBar 프로토콜 충족 — OHLC 만 필요)."""

    open: float
    high: float
    low: float
    close: float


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


# ── break_failed (A-4: 종가확정 하방 무효화 = close < level*(1-buf/100), decide_support_lost 미러) ──
def test_break_failed_close_below_level_by_buffer():
    # close 가 반전 지지를 버퍼 이상 하향 이탈 → 무효화(True).
    assert break_failed(broken_level=100.0, reference_close=99.0, buffer_pct=0.5) is True


def test_break_failed_close_within_buffer_is_no_abort():
    # 버퍼 안(99.6 >= 99.5) = 아직 홀드 → 무효화 아님. close==level 도 아님.
    assert break_failed(broken_level=100.0, reference_close=99.6, buffer_pct=0.5) is False
    assert break_failed(broken_level=100.0, reference_close=100.0, buffer_pct=0.5) is False


def test_break_failed_zero_buffer_strict_below():
    # buffer 0 이면 threshold==level, close<level 만 무효화(경계 strict).
    assert break_failed(broken_level=100.0, reference_close=99.99, buffer_pct=0.0) is True
    assert break_failed(broken_level=100.0, reference_close=100.0, buffer_pct=0.0) is False


def test_break_failed_mirrors_break_observed_boundary():
    # break_observed(UP) 와 break_failed(DOWN) 는 같은 버퍼 계약의 반대 미러 — 밴드 안은 둘 다 False.
    assert break_observed(resistance_level=100.0, reference_close=100.3, buffer_pct=0.5) is False
    assert break_failed(broken_level=100.0, reference_close=99.7, buffer_pct=0.5) is False


@pytest.mark.parametrize("level,close", [
    (None, 99.0), (100.0, None), (0.0, 99.0), (100.0, float("nan")), (100.0, float("inf")),
])
def test_break_failed_honest_fail_open(level, close):
    # 레벨/종가 부재·비유한·<=0 → False(fail-open — 무효화 날조 금지).
    assert break_failed(broken_level=level, reference_close=close, buffer_pct=0.5) is False


def test_break_failed_bad_buffer_fails_loud():
    with pytest.raises(ValueError, match=r"buffer_pct"):
        break_failed(broken_level=100.0, reference_close=99.0, buffer_pct=100.0)
    with pytest.raises(ValueError, match=r"buffer_pct"):
        break_failed(broken_level=100.0, reference_close=99.0, buffer_pct=-1.0)


# ── W1-C6 hold_above_n_bars (확정 N봉 종가 유지 = 리테스트 홀드) ──────────────────────
def test_hold_above_n_bars_all_closes_hold():
    # 최근 2봉 종가(101, 100.5) 전부 level=100 이상 → 홀드 True.
    bars = [_Bar(100, 102, 99.5, 101.0), _Bar(101, 101.5, 100.2, 100.5)]
    assert hold_above_n_bars(bars, 100.0, 2) is True


def test_hold_above_n_bars_one_close_below_fails():
    # 최근 2봉 중 하나(마지막 close=99.8 < 100) → False. (그 이전 봉만 홀드해도 미확인)
    bars = [_Bar(100, 102, 99.5, 101.0), _Bar(101, 101.5, 99.0, 99.8)]
    assert hold_above_n_bars(bars, 100.0, 2) is False


def test_hold_above_n_bars_uses_only_last_n():
    # 3봉 중 첫 봉은 이탈(close=99)이나 최근 2봉만 판정 → True (윈도우 = 최근 N).
    bars = [_Bar(99, 99.5, 98, 99.0), _Bar(100, 102, 99.5, 101.0), _Bar(101, 101.5, 100, 100.5)]
    assert hold_above_n_bars(bars, 100.0, 2) is True


@pytest.mark.parametrize("bars", [None, [], [_Bar(100, 102, 99.5, 101.0)]])
def test_hold_above_n_bars_insufficient_is_none(bars):
    # 버퍼 부재/부족(len<n) → None (판정 불가 = 세션 스칼라 폴백 신호, False 아님).
    assert hold_above_n_bars(bars, 100.0, 2) is None


def test_hold_above_n_bars_corrupt_close_is_none():
    bars = [_Bar(100, 102, 99.5, 101.0), _Bar(101, 101.5, 100, float("nan"))]
    assert hold_above_n_bars(bars, 100.0, 2) is None


@pytest.mark.parametrize("level", [None, 0.0, float("nan")])
def test_hold_above_n_bars_bad_level_is_none(level):
    bars = [_Bar(100, 102, 99.5, 101.0), _Bar(101, 101.5, 100, 100.5)]
    assert hold_above_n_bars(bars, level, 2) is None


# ── W1-C6 S2 touched_level (구간 내 되돌림 터치 — hold 확증의 필수 선행 조건) ────────────
def test_touched_level_any_bar_low_reaches_zone():
    # level=100·tol 0.5% → 임계 100.5. 첫 봉 low=100.2 ≤ 100.5 → 터치 True(어느 봉이든).
    bars = [_Bar(101, 102, 100.2, 101.5), _Bar(102, 103, 101.5, 102.5)]
    assert touched_level(bars, 100.0, tol_pct=0.5) is True


def test_touched_level_all_bars_above_zone_is_false():
    # 전 봉 low > 임계 100.5 = 되돌림 없음(고공행진) → False (S2: 이때 hold 만으로 확증 금지).
    bars = [_Bar(104, 106, 103.5, 105.0), _Bar(105, 106, 104.5, 105.5)]
    assert touched_level(bars, 100.0, tol_pct=0.5) is False


@pytest.mark.parametrize("bars", [None, []])
def test_touched_level_empty_is_false(bars):
    assert touched_level(bars, 100.0, tol_pct=0.5) is False


def test_touched_level_corrupt_low_cannot_fabricate_touch():
    # 손상 저가(NaN)는 무시 — 유효 저가가 전부 존 위면 False(터치 날조 금지).
    bars = [_Bar(104, 106, float("nan"), 105.0), _Bar(105, 106, 104.5, 105.5)]
    assert touched_level(bars, 100.0, tol_pct=0.5) is False


def test_touched_level_bad_tol_fails_loud():
    with pytest.raises(ValueError, match="tol_pct"):
        touched_level([_Bar(101, 102, 100.2, 101.5)], 100.0, tol_pct=150.0)


# ── W1-C6 rejection_wick (지지 거부 pin-bar = 터치 ∧ 홀드 ∧ 긴 하단 윅) ─────────────────
def test_rejection_wick_pin_bar_at_support():
    # level=100. low=99.6(터치·tol 0.5%→임계 100.5), close=101(홀드), 하단윅=min(o,c)-low=100.5-99.6=0.9,
    # 몸통=|101-100.5|=0.5 → 윅/몸통=1.8 >= 1.0 → 거부 True.
    bars = [_Bar(100.5, 101.5, 99.6, 101.0)]
    assert rejection_wick(bars, 100.0, touch_tol_pct=0.5, min_wick_body_ratio=1.0) is True


def test_rejection_wick_no_touch_is_false():
    # 저가가 레벨 존 위(low=101 > 임계 100.5) = 되돌림 터치 없음 → False.
    bars = [_Bar(101.5, 103, 101.0, 102.5)]
    assert rejection_wick(bars, 100.0, touch_tol_pct=0.5, min_wick_body_ratio=1.0) is False


def test_rejection_wick_close_below_level_not_held():
    # 터치했으나 종가가 레벨 아래(close=99.5 < 100) = 지지 실패 → 거부 아님.
    bars = [_Bar(100.0, 100.2, 99.0, 99.5)]
    assert rejection_wick(bars, 100.0, touch_tol_pct=0.5, min_wick_body_ratio=1.0) is False


def test_rejection_wick_short_wick_is_false():
    # 터치·홀드 하나 하단윅(100.9-99.8=1.1... )보다 몸통이 큼: o=100, c=102 → 몸통=2, 하단윅=min(100,102)-99.8=0.2
    # 윅/몸통=0.1 < 1.0 → 약한 윅 = 거부 아님(추세 마감봉).
    bars = [_Bar(100.0, 102.5, 99.8, 102.0)]
    assert rejection_wick(bars, 100.0, touch_tol_pct=0.5, min_wick_body_ratio=1.0) is False


def test_rejection_wick_doji_long_wick_is_true():
    # 몸통≈0(o≈c) doji + 긴 하단 윅 → range 대비 판정. o=c=100.5, low=99.5, high=100.7.
    # 하단윅=100.5-99.5=1.0, range=1.2 → 1.0 >= 0.5*1.2=0.6 → 거부 True.
    bars = [_Bar(100.5, 100.7, 99.5, 100.5)]
    assert rejection_wick(bars, 100.0, touch_tol_pct=0.5, min_wick_body_ratio=1.0) is True


def test_rejection_wick_evaluates_latest_bar_only():
    # 최근 봉만 판정: 마지막 봉이 pin 이 아니면(추세 마감) 이전 봉이 pin 이어도 False.
    bars = [_Bar(100.5, 101.5, 99.6, 101.0), _Bar(101.0, 103, 100.8, 102.8)]
    assert rejection_wick(bars, 100.0, touch_tol_pct=0.5, min_wick_body_ratio=1.0) is False


@pytest.mark.parametrize("bars", [None, []])
def test_rejection_wick_empty_is_none(bars):
    assert rejection_wick(bars, 100.0, touch_tol_pct=0.5, min_wick_body_ratio=1.0) is None


def test_rejection_wick_corrupt_bar_is_none():
    bars = [_Bar(float("nan"), 101.5, 99.6, 101.0)]
    assert rejection_wick(bars, 100.0, touch_tol_pct=0.5, min_wick_body_ratio=1.0) is None


@pytest.mark.parametrize("level", [None, 0.0, float("nan")])
def test_rejection_wick_bad_level_is_none(level):
    bars = [_Bar(100.5, 101.5, 99.6, 101.0)]
    assert rejection_wick(bars, level, touch_tol_pct=0.5, min_wick_body_ratio=1.0) is None


def test_rejection_wick_bad_params_fail_loud():
    bars = [_Bar(100.5, 101.5, 99.6, 101.0)]
    with pytest.raises(ValueError, match="touch_tol_pct"):
        rejection_wick(bars, 100.0, touch_tol_pct=150.0, min_wick_body_ratio=1.0)
    with pytest.raises(ValueError, match="min_wick_body_ratio"):
        rejection_wick(bars, 100.0, touch_tol_pct=0.5, min_wick_body_ratio=-1.0)
