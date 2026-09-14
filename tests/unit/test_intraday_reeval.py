"""P-RS 당일 구조 축 · 스타일 라우팅 (단타 ≠ 일봉 패턴 · 승격 ≠ P-RS)."""
from __future__ import annotations

from stockbot.position.intraday_reeval import is_day_style, reeval_intraday_structure
from stockbot.position.models import (
    ManageContext,
    ManageParams,
    Position,
    PositionAction,
    PositionState,
)
from stockbot.position.pattern_reeval import (
    PatternHit,
    PatternHitStatus,
    PatternReevalSnapshot,
)
from stockbot.position.position_manager import PositionManager
from stockbot.position.rescenario import (
    ReScenarioAction,
    decide_rescenario,
    select_rescenario_snapshot,
)


def test_is_day_style():
    assert is_day_style("DAY")
    assert is_day_style("intraday")
    assert not is_day_style("SWING")
    assert not is_day_style(None)


def test_intraday_support_prefers_highest_below_entry():
    snap = reeval_intraday_structure(
        last_price=105.0, entry=100.0,
        day_low=92.0, orb_low=96.0, live_swing_low=94.0, vwap=98.0,
    )
    # 가격 > vwap 이라 vwap 도 후보 → max(92,96,94,98)=98
    assert snap.primary_support == 98.0
    assert snap.primary is not None
    assert snap.primary.tag == "VWAP"


def test_intraday_target_day_high():
    snap = reeval_intraday_structure(
        last_price=105.0, entry=100.0,
        day_high=120.0, orb_high=115.0,
    )
    assert snap.primary_target == 120.0
    assert snap.primary is not None
    assert snap.primary.tag == "DAY_HIGH"


def test_intraday_structure_break_bearish():
    snap = reeval_intraday_structure(
        last_price=90.0, entry=100.0,
        day_low=95.0,
    )
    assert snap.bearish_risk is True


def test_select_day_uses_intraday_not_daily_pattern():
    daily = PatternReevalSnapshot(
        hits=(
            PatternHit(
                "e", "RECTANGLE", PatternHitStatus.DETECTED,
                support=80.0, resistance=110.0, pattern_target=200.0, bullish=True,
            ),
        ),
        primary=PatternHit(
            "e", "RECTANGLE", PatternHitStatus.DETECTED,
            support=80.0, resistance=110.0, pattern_target=200.0, bullish=True,
        ),
        bearish_risk=False,
        primary_support=80.0,
        primary_resistance=110.0,
        primary_target=200.0,
        n_bullish_evaluated=1,
        n_bullish_alive=1,
    )
    # 단타: 일봉 target 200 무시 · 당일 day_high 130 사용
    snap = select_rescenario_snapshot(
        style_at_entry="DAY",
        last_price=105.0,
        entry=100.0,
        day_high=130.0,
        day_low=97.0,
        daily_pattern=daily,
    )
    assert snap is not None
    assert snap.primary_target == 130.0
    assert snap.primary is not None
    assert snap.primary.tag == "DAY_HIGH"


def test_select_swing_uses_daily_only():
    primary = PatternHit(
        "e", "BULL_FLAG", PatternHitStatus.DETECTED,
        support=90.0, resistance=120.0, pattern_target=150.0, bullish=True,
    )
    daily = PatternReevalSnapshot(
        hits=(primary,),
        primary=primary,
        bearish_risk=False,
        primary_support=90.0,
        primary_resistance=120.0,
        primary_target=150.0,
        n_bullish_evaluated=1,
        n_bullish_alive=1,
    )
    snap = select_rescenario_snapshot(
        style_at_entry="SWING",
        last_price=110.0,
        entry=100.0,
        day_high=999.0,  # 스윙 축은 무시
        daily_pattern=daily,
    )
    assert snap is daily
    assert snap.primary_target == 150.0


def test_decide_intraday_target_raise_reason():
    snap = reeval_intraday_structure(
        last_price=105.0, entry=100.0, day_high=130.0,
    )
    d = decide_rescenario(
        entry=100.0, last_price=105.0, target_at_entry=110.0,
        structure_lo=95.0, mfe_r=1.0, snapshot=snap,
    )
    assert d.action is ReScenarioAction.RAISE_TARGET
    assert d.reason == "intraday_target_raise"
    assert d.new_target == 130.0


def test_manage_day_style_raises_structure_from_day_low():
    """단타: pattern_snapshot 없어도 day_low 로 structure 상향."""
    pos = Position(
        run_id="t", symbol="005930",
        entry_price=100.0, initial_stop=95.0, per_share_risk=5.0,
        qty_initial=10, qty_open=10, current_stop=95.0,
        high_water_price=100.0, state=PositionState.INITIAL_RISK,
        strategy_id=None, structure_lo=90.0, target_at_entry=None,
        style_at_entry="DAY",
    )
    pm = PositionManager(ManageParams(
        rescenario_enabled=True,
        promote_to_swing_enabled=False,
        pyramid_max_adds=0,
        reverse_signal_enabled=False,
        dynamic_tp_enabled=False,
        winner_conviction_modulated=False,
        pyramid_conviction_gated=False,
        structure_lo_raise_enabled=False,
        rescenario_min_mfe_r=99.0,  # target 경로 차단
        tp1_r=5.0, tp2_r=8.0, arm_r=4.0,
    ))
    r = pm.manage(
        pos,
        ManageContext(
            last_price=100.0, data_ok=True, bars_held=0,
            day_low=96.0, day_high=102.0, vwap=None,  # day_low 단독 지지 후보
            # pattern_snapshot 없음 — 단타는 당일 축만
        ),
    )
    assert r.action is PositionAction.RESCENARIO
    assert r.reason == "intraday_structure_raise"
    assert r.new_structure_lo == 96.0


def test_manage_swing_ignores_day_high_without_daily_pattern():
    """스윙: 일봉 패턴 없으면 day_high 있어도 RESCENARIO 안 함."""
    pos = Position(
        run_id="t", symbol="005930",
        entry_price=100.0, initial_stop=95.0, per_share_risk=5.0,
        qty_initial=10, qty_open=10, current_stop=95.0,
        high_water_price=108.0, state=PositionState.INITIAL_RISK,
        strategy_id=None, structure_lo=94.0, target_at_entry=110.0,
        style_at_entry="SWING",
    )
    pm = PositionManager(ManageParams(
        rescenario_enabled=True,
        promote_to_swing_enabled=False,
        pyramid_max_adds=0,
        reverse_signal_enabled=False,
        dynamic_tp_enabled=False,
        winner_conviction_modulated=False,
        pyramid_conviction_gated=False,
        structure_lo_raise_enabled=False,
        tp1_r=5.0, tp2_r=8.0, arm_r=4.0,
    ))
    r = pm.manage(
        pos,
        ManageContext(
            last_price=108.0, data_ok=True, bars_held=2,
            day_high=200.0, day_low=100.0, vwap=105.0,
            pattern_snapshot=None,
        ),
    )
    assert r.action is not PositionAction.RESCENARIO
