"""S0D M-5 — breakout 리테스트 2-leg 하방 사다리 (shadow-first).

breakout-family 후보가 X-2 chase-강등으로 QUEUE(리테스트 대기)에 들어가면, 단일 진입 대신
사전 확정 2-leg 사다리(leg1=돌파선 리테스트가·leg2=support_zone_hi·plan_stop=support_zone_lo
- bufferxATR = P0 구조 스톱)를 shadow 에 배치한다(E3 §2-3 계획된 눌림 사다리 프로토콜).
anti-martingale·1R 캡·단일 plan_stop 불변식은 기존 build_tranche_plan 이 기계 강제(무변경 재사용).

분기표(핀):
  breakout QUEUE(chase-강등) ∧ zone 유효 ∧ ATR ∧ 스위치 ON → 2-leg 리테스트 사다리
  breakout QUEUE ∧ zone 부재/degenerate/ATR 부재            → 사다리 X·단일 진입도 X(fail-open)
  breakout QUEUE ∧ BREAKOUT_LADDER_ENABLED=false            → 기존 거동 byte-동일(진입 0)
  눌림(_LADDER_PLAYBOOKS) 후보                              → 기존 눌림 사다리 무회귀
  비 breakout QUEUE / would_trigger=False                   → 무변경(진입 0)
"""
from __future__ import annotations

import pytest

from stockbot.entry.tranche_plan import TrancheTrigger
from stockbot.scenario.trade_plan import build_retest_ladder_plan

_TS = "2026-06-29T01:00:00+00:00"

# 리테스트 기하(픽스처): 돌파선 78000 > 지지 존 상단 75000 > 하단 72000, ATR 2000
#   plan_stop = 72000 - 0.4*2000 = 71200 (P0 구조 스톱·눌림 사다리와 동일 버퍼)
#   min-RR(leg1 기준) = (95000-78000)/(78000-71200) = 2.5 (RR 게이트는 shadow 진입 경로 소관)
_TRIGGER = 78000.0
_ZONE_HI = 75000.0
_ZONE_LO = 72000.0
_ATR = 2000.0
_PLAN_STOP = 71200.0


# ─────────────────────────────────────── A. 순수 빌더 (build_retest_ladder_plan)
def test_builder_geometry_legs_and_stop():
    plan = build_retest_ladder_plan(
        plan_id="p1", symbol="005930", breakout_trigger=_TRIGGER,
        support_zone_hi=_ZONE_HI, support_zone_lo=_ZONE_LO, daily_atr=_ATR,
        structure_buffer_atr=0.4, total_risk_budget_krw=100_000.0,
        account_equity=10_000_000.0, created_at_utc=_TS, weights=(60.0, 40.0),
    )
    assert plan is not None
    assert [leg.trigger_price for leg in plan.legs] == [_TRIGGER, _ZONE_HI]
    assert plan.plan_stop == pytest.approx(_PLAN_STOP)
    # 두 leg 모두 resting PULLBACK_LIMIT(즉시진입 아님 — 리테스트 대기가 유일 진입로)
    assert all(leg.trigger is TrancheTrigger.PULLBACK_LIMIT for leg in plan.legs)
    # anti-martingale + 1R 캡(기존 TranchePlan 불변식 위임 — 여기서 property 재핀)
    qtys = [leg.qty for leg in plan.legs]
    assert qtys[0] >= qtys[1] >= 1
    assert plan.total_risk_krw() <= 100_000.0


@pytest.mark.parametrize(
    "trig,hi,lo",
    [
        (_ZONE_HI, _ZONE_HI, _ZONE_LO),      # 돌파선이 지지 상단과 같음(trig>hi 위반)
        (74000.0, _ZONE_HI, _ZONE_LO),        # 돌파선이 지지 존 안(trig<hi)
        (_TRIGGER, _ZONE_LO, _ZONE_HI),       # 존 역전(hi<lo)
        (_TRIGGER, _ZONE_HI, _ZONE_HI),       # 존 degenerate(hi==lo)
        (None, _ZONE_HI, _ZONE_LO),           # 돌파선 부재
        (_TRIGGER, None, _ZONE_LO),           # 지지 상단 부재
        (_TRIGGER, _ZONE_HI, None),           # 지지 하단(스톱 좌표) 부재
    ],
    ids=["trig_eq_hi", "trig_below_hi", "zone_inverted", "zone_equal",
         "no_trigger", "no_zone_hi", "no_zone_lo"],
)
def test_builder_degenerate_coords_none(trig, hi, lo):
    plan = build_retest_ladder_plan(
        plan_id="p1", symbol="005930", breakout_trigger=trig,
        support_zone_hi=hi, support_zone_lo=lo, daily_atr=_ATR,
        structure_buffer_atr=0.4, total_risk_budget_krw=100_000.0,
        account_equity=10_000_000.0, created_at_utc=_TS, weights=(60.0, 40.0),
    )
    assert plan is None


def test_builder_no_atr_none():
    plan = build_retest_ladder_plan(
        plan_id="p1", symbol="005930", breakout_trigger=_TRIGGER,
        support_zone_hi=_ZONE_HI, support_zone_lo=_ZONE_LO, daily_atr=None,
        structure_buffer_atr=0.4, total_risk_budget_krw=100_000.0,
        account_equity=10_000_000.0, created_at_utc=_TS, weights=(60.0, 40.0),
    )
    assert plan is None


def test_builder_tick_collapse_none():
    """돌파선과 지지 상단이 같은 KR tick 으로 정렬되면(내림차순 붕괴) 사다리 불성립 → None."""
    plan = build_retest_ladder_plan(
        plan_id="p1", symbol="005930", breakout_trigger=75050.0,  # tick-down → 75000 == zone_hi
        support_zone_hi=_ZONE_HI, support_zone_lo=_ZONE_LO, daily_atr=_ATR,
        structure_buffer_atr=0.4, total_risk_budget_krw=100_000.0,
        account_equity=10_000_000.0, created_at_utc=_TS, weights=(60.0, 40.0),
    )
    assert plan is None
