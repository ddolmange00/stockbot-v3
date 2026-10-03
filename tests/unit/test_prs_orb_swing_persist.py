"""P-RS-day-b: ORB Position 영속 + ManageContext 주입 · 분봉 스윙 필드 계약."""
from __future__ import annotations

from stockbot.position.intraday_reeval import reeval_intraday_structure
from stockbot.position.models import (
    ManageContext,
    ManageParams,
    Position,
    PositionAction,
    PositionState,
)
from stockbot.position.position_manager import PositionManager
from stockbot.position.rescenario import decide_rescenario, select_rescenario_snapshot


def test_manage_intraday_axis_uses_position_orb_as_structure():
    """지평 미상(일봉 패턴 부재) → 당일 축 폴백: ctx.orb_low 가 structure_lo 보다 높으면 상향."""
    pos = Position(
        run_id="t", symbol="005930",
        entry_price=100.0, initial_stop=95.0, per_share_risk=5.0,
        qty_initial=10, qty_open=10, current_stop=95.0,
        high_water_price=100.0, state=PositionState.INITIAL_RISK,
        strategy_id=None, structure_lo=90.0, target_at_entry=None,
        style_at_entry=None,
        orb_low=96.0, orb_high=105.0,
    )
    pm = PositionManager(ManageParams(
        rescenario_enabled=True,
        pyramid_max_adds=0,
        reverse_signal_enabled=False,
        dynamic_tp_enabled=False,
        winner_conviction_modulated=False,
        pyramid_conviction_gated=False,
        structure_lo_raise_enabled=False,
        rescenario_min_mfe_r=99.0,
        tp1_r=5.0, tp2_r=8.0, arm_r=4.0,
    ))
    r = pm.manage(
        pos,
        ManageContext(
            last_price=100.0, data_ok=True, bars_held=0,
            day_low=None, day_high=None, vwap=None,
            orb_low=pos.orb_low, orb_high=pos.orb_high,
        ),
    )
    assert r.action is PositionAction.RESCENARIO
    assert r.new_structure_lo == 96.0
    assert r.reason == "intraday_structure_raise"


def test_live_swing_low_wins_when_highest_below_entry():
    snap = reeval_intraday_structure(
        last_price=105.0, entry=100.0,
        day_low=92.0, orb_low=93.0, live_swing_low=97.0, vwap=None,
    )
    assert snap.primary_support == 97.0
    assert snap.primary is not None
    assert snap.primary.tag == "SWING_LOW"


def test_select_unknown_style_routes_orb_and_swing():
    # STR-3: DAY 라우팅 삭제 — 지평 미상 + 일봉 패턴 부재면 당일 구조로 폴백한다.
    snap = select_rescenario_snapshot(
        style_at_entry=None,
        last_price=104.0,
        entry=100.0,
        day_low=91.0,
        orb_low=95.0,
        live_swing_low=94.0,
        daily_pattern=None,
    )
    assert snap is not None
    assert snap.primary_support == 95.0  # max of 91/95/94
    d = decide_rescenario(
        entry=100.0, last_price=104.0, target_at_entry=None,
        structure_lo=90.0, mfe_r=0.0, snapshot=snap,
        min_mfe_for_target_raise=99.0,
    )
    from stockbot.position.rescenario import ReScenarioAction
    assert d.action is ReScenarioAction.RAISE_STRUCTURE
    assert d.new_structure_lo == 95.0
