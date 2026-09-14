"""수급 streak 시그널 테스트 (Phase 1-B P2).

분기 테이블(원칙 H):
- 빈 시퀀스 → 0/None/qualifies False
- 단일 동반매수일 → combined 1, 가속 None(streak<2)
- 동반매수 가속/감속 → accelerating True/False
- inst/foreign streak 독립(한쪽만 끊김)
- combined streak 단절(음수/0/비유한)
- 오름차순 계약(마지막=최신)
- params min_streak 보정
"""
from __future__ import annotations

import math

import pytest

from stockbot.strategies.signals.flow_signals.supply_flow import (
    InvestorFlowDay,
    SupplyFlowParams,
    compute_supply_flow_signal,
)


def _day(d: str, f: float, i: float) -> InvestorFlowDay:
    return InvestorFlowDay(date=d, foreign_net=f, inst_net=i)


def test_empty_flows_all_zero_none():
    sig = compute_supply_flow_signal([])
    assert sig.combined_streak == 0
    assert sig.foreign_streak == 0
    assert sig.inst_streak == 0
    assert sig.combined_net_latest is None
    assert sig.accelerating is None
    assert sig.qualifies is False


def test_single_combined_day_streak_one_acceleration_none():
    sig = compute_supply_flow_signal([_day("20250523", 100.0, 50.0)])
    assert sig.combined_streak == 1
    assert sig.foreign_streak == 1
    assert sig.inst_streak == 1
    assert sig.combined_net_latest == 150.0
    assert sig.accelerating is None  # streak < 2
    assert sig.qualifies is False  # default min_streak 3


def test_three_day_combined_streak_qualifies():
    flows = [
        _day("20250521", 10.0, 10.0),
        _day("20250522", 20.0, 20.0),
        _day("20250523", 30.0, 30.0),
    ]
    sig = compute_supply_flow_signal(flows)
    assert sig.combined_streak == 3
    assert sig.qualifies is True
    assert sig.combined_net_latest == 60.0
    # latest 60 > mean(prior=[20,40]) = 30 → 가속
    assert sig.accelerating is True


def test_decelerating_streak_accelerating_false():
    flows = [
        _day("20250521", 100.0, 100.0),  # 200
        _day("20250522", 90.0, 90.0),  # 180
        _day("20250523", 10.0, 10.0),  # 20 (최신, 이전평균 190 미만)
    ]
    sig = compute_supply_flow_signal(flows)
    assert sig.combined_streak == 3
    assert sig.accelerating is False


def test_streak_broken_by_inst_negative_resets_combined():
    flows = [
        _day("20250521", 10.0, 10.0),
        _day("20250522", 10.0, -5.0),  # 기관 순매도 → combined 단절
        _day("20250523", 10.0, 10.0),  # 최신만 동반매수
    ]
    sig = compute_supply_flow_signal(flows)
    assert sig.combined_streak == 1  # 최신 1일만
    assert sig.foreign_streak == 3  # 외국인은 3일 연속
    assert sig.inst_streak == 1  # 기관 최신 1일
    assert sig.combined_net_latest == 20.0
    assert sig.accelerating is None


def test_foreign_and_inst_streaks_are_independent():
    flows = [
        _day("20250520", -1.0, 5.0),  # 외국인 순매도
        _day("20250521", 5.0, 5.0),
        _day("20250522", 5.0, 5.0),
        _day("20250523", 5.0, 5.0),
    ]
    sig = compute_supply_flow_signal(flows)
    assert sig.foreign_streak == 3  # 최신 3일
    assert sig.inst_streak == 4  # 기관은 4일 전부
    assert sig.combined_streak == 3


def test_zero_net_breaks_streak():
    flows = [
        _day("20250522", 10.0, 10.0),
        _day("20250523", 0.0, 10.0),  # 외국인 0 → >0 아님 → combined·foreign 단절
    ]
    sig = compute_supply_flow_signal(flows)
    assert sig.combined_streak == 0
    assert sig.foreign_streak == 0
    assert sig.inst_streak == 2  # 두 날 모두 기관 net>0 → 기관 streak 은 살아있음
    assert sig.combined_net_latest is None
    assert sig.qualifies is False


def test_non_finite_net_treated_as_zero_breaks_streak():
    flows = [
        _day("20250522", 10.0, 10.0),
        _day("20250523", float("nan"), 10.0),  # NaN → 0 취급 → 외국인·combined 단절
    ]
    sig = compute_supply_flow_signal(flows)
    assert sig.combined_streak == 0
    assert sig.foreign_streak == 0
    assert sig.inst_streak == 2  # 기관 net 은 두 날 모두 유한 양수


def test_inf_net_treated_as_zero():
    flows = [_day("20250523", float("inf"), 10.0)]
    sig = compute_supply_flow_signal(flows)
    assert sig.foreign_streak == 0  # inf → 0 → not >0
    assert sig.inst_streak == 1
    assert sig.combined_streak == 0


def test_ascending_contract_last_is_latest():
    # 최신일(마지막)이 단절이면 streak 0, 과거가 동반매수여도 carry 안 됨
    flows = [
        _day("20250521", 10.0, 10.0),
        _day("20250522", 10.0, 10.0),
        _day("20250523", -10.0, -10.0),  # 최신 순매도
    ]
    sig = compute_supply_flow_signal(flows)
    assert sig.combined_streak == 0
    assert sig.foreign_streak == 0
    assert sig.inst_streak == 0
    assert sig.combined_net_latest is None


def test_custom_min_streak_qualifies_at_two():
    flows = [
        _day("20250522", 10.0, 10.0),
        _day("20250523", 20.0, 20.0),
    ]
    sig = compute_supply_flow_signal(flows, SupplyFlowParams(min_streak=2, streak_cap=5))
    assert sig.combined_streak == 2
    assert sig.qualifies is True


def test_accelerating_two_day_streak_uses_single_prior():
    flows = [
        _day("20250522", 10.0, 10.0),  # 20 (prior)
        _day("20250523", 30.0, 30.0),  # 60 (latest > 20)
    ]
    sig = compute_supply_flow_signal(flows, SupplyFlowParams(min_streak=2, streak_cap=5))
    assert sig.combined_streak == 2
    assert sig.accelerating is True


def test_flat_two_day_streak_not_accelerating():
    flows = [
        _day("20250522", 30.0, 30.0),  # 60
        _day("20250523", 30.0, 30.0),  # 60, not > 60
    ]
    sig = compute_supply_flow_signal(flows, SupplyFlowParams(min_streak=2, streak_cap=5))
    assert sig.accelerating is False


def test_params_validation():
    with pytest.raises(ValueError):
        SupplyFlowParams(min_streak=0)
    with pytest.raises(ValueError):
        SupplyFlowParams(min_streak=4, streak_cap=3)


def test_signal_combined_net_latest_finite_when_streak_alive():
    flows = [_day("20250523", 1.5, 2.5)]
    sig = compute_supply_flow_signal(flows)
    assert sig.combined_net_latest is not None
    assert math.isfinite(sig.combined_net_latest)
    assert sig.combined_net_latest == 4.0
