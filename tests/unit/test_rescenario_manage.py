"""P-RS: PositionManager 가 pattern_snapshot 을 소비해 RESCENARIO 를 제안하는지.

snapshot None = 기존 거동(HOLD 경로) · 재진입/stop 인하 0.
"""
from __future__ import annotations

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


def _pos(**kw) -> Position:
    base = {
        "run_id": "t",
        "symbol": "005930",
        "entry_price": 100.0,
        "initial_stop": 95.0,
        "per_share_risk": 5.0,
        "qty_initial": 10,
        "qty_open": 10,
        "current_stop": 95.0,
        "high_water_price": 100.0,
        "state": PositionState.INITIAL_RISK,
        "strategy_id": None,  # 글로벌 ManageParams 강제(전략 오버라이드 TP 선점 방지)
        "structure_lo": 94.0,
        "target_at_entry": 110.0,
        "style_at_entry": "SWING",
    }
    base.update(kw)
    return Position(**base)


def _snap(target: float | None = 130.0, support: float | None = None) -> PatternReevalSnapshot:
    primary = PatternHit(
        engine="test",
        tag="RECTANGLE",
        status=PatternHitStatus.DETECTED,
        support=support,
        resistance=120.0,
        pattern_target=target,
        bullish=True,
    )
    return PatternReevalSnapshot(
        hits=(primary,),
        primary=primary,
        bearish_risk=False,
        primary_support=support,
        primary_resistance=120.0,
        primary_target=target,
        n_bullish_evaluated=1,
        n_bullish_alive=1,
    )


def test_manage_no_snapshot_no_rescenario():
    """snapshot None → RESCENARIO 미발화(byte-identical 경로)."""
    pm = PositionManager(ManageParams(
        rescenario_enabled=True,
        promote_to_swing_enabled=False,
        pyramid_max_adds=0,
        reverse_signal_enabled=False,
        dynamic_tp_enabled=False,
        winner_conviction_modulated=False,
        pyramid_conviction_gated=False,
    ))
    pos = _pos(high_water_price=108.0)  # mfe ~1.6R
    r = pm.manage(pos, ManageContext(last_price=108.0, data_ok=True, bars_held=2))
    assert r.action is not PositionAction.RESCENARIO


def test_manage_raises_target_on_snapshot():
    pm = PositionManager(ManageParams(
        rescenario_enabled=True,
        promote_to_swing_enabled=False,
        pyramid_max_adds=0,
        reverse_signal_enabled=False,
        dynamic_tp_enabled=False,
        winner_conviction_modulated=False,
        pyramid_conviction_gated=False,
        structure_lo_raise_enabled=False,
        rescenario_min_mfe_r=0.5,
        # TP/arm 미발화: price=108 → mfe 1.6R, tp1/arm 멀리
        tp1_r=5.0,
        tp2_r=8.0,
        arm_r=4.0,
    ))
    pos = _pos(high_water_price=108.0, current_stop=95.0, style_at_entry="SWING")
    r = pm.manage(
        pos,
        ManageContext(
            last_price=108.0, data_ok=True, bars_held=2,
            pattern_snapshot=_snap(target=130.0),
        ),
    )
    assert r.action is PositionAction.RESCENARIO
    assert r.reason == "pattern_target_raise"  # 스윙·일봉 패턴 축
    assert r.new_target_at_entry == 130.0
    assert r.new_stop_loss == pos.current_stop  # stop 무변
    assert r.exit_qty == 0
    assert r.add_qty == 0


def test_manage_raises_structure():
    pm = PositionManager(ManageParams(
        rescenario_enabled=True,
        promote_to_swing_enabled=False,
        pyramid_max_adds=0,
        reverse_signal_enabled=False,
        dynamic_tp_enabled=False,
        winner_conviction_modulated=False,
        pyramid_conviction_gated=False,
        structure_lo_raise_enabled=False,
        rescenario_min_mfe_r=99.0,  # target 경로 차단 → structure 만
        tp1_r=5.0,
        tp2_r=8.0,
        arm_r=4.0,
    ))
    pos = _pos(high_water_price=100.0, structure_lo=90.0, target_at_entry=None)
    r = pm.manage(
        pos,
        ManageContext(
            last_price=100.0, data_ok=True, bars_held=1,
            pattern_snapshot=_snap(target=None, support=96.0),
        ),
    )
    assert r.action is PositionAction.RESCENARIO
    assert r.reason == "pattern_structure_raise"
    assert r.new_structure_lo == 96.0
    assert r.new_target_at_entry is None


def test_manage_rescenario_disabled():
    pm = PositionManager(ManageParams(
        rescenario_enabled=False,
        promote_to_swing_enabled=False,
        pyramid_max_adds=0,
        reverse_signal_enabled=False,
        dynamic_tp_enabled=False,
        winner_conviction_modulated=False,
        pyramid_conviction_gated=False,
        structure_lo_raise_enabled=False,
        tp1_r=5.0,
        tp2_r=8.0,
        arm_r=4.0,
    ))
    pos = _pos(high_water_price=108.0)
    r = pm.manage(
        pos,
        ManageContext(
            last_price=108.0, data_ok=True, bars_held=2,
            pattern_snapshot=_snap(target=130.0),
        ),
    )
    assert r.action is not PositionAction.RESCENARIO
