"""#20 caller 소비: entry style 스탬프 + PROMOTE 시 EOD 면제 + 스윙 strategy 주입."""
from __future__ import annotations

from dataclasses import replace
from datetime import UTC, datetime

from stockbot.entry.assembly.position_factory import build_position
from stockbot.position.models import (
    ManageContext,
    ManageParams,
    Position,
    PositionAction,
    PositionState,
)
from stockbot.position.position_manager import PositionManager
from stockbot.strategies.strategy_spec import (
    entry_style_label,
    eod_flatten_enabled,
    resolve_promote_swing_strategy,
    resolve_strategy_id,
)
from tests.unit.test_loop_helpers import _decision, _fill

_NOW = datetime(2026, 7, 15, 6, 20, 0, tzinfo=UTC)


def test_entry_style_label_day_vs_swing():
    assert entry_style_label("S01_orb") == "DAY"
    assert entry_style_label("S04_swing_breakout") == "SWING"
    assert entry_style_label(None) is None
    assert entry_style_label("no_such") is None


def test_eod_flatten_respects_style_override():
    # 단타 전략이어도 SWING 승격 후 EOD 면제
    assert eod_flatten_enabled("S01_orb") is True
    assert eod_flatten_enabled("S01_orb", style_at_entry="SWING") is False
    assert eod_flatten_enabled("S01_orb", style_at_entry="DAY") is True
    # 스윙 전략
    assert eod_flatten_enabled("S04_swing_breakout") is False
    assert eod_flatten_enabled("S04_swing_breakout", style_at_entry="DAY") is True


def test_build_position_stamps_style_at_entry():
    res = build_position(_fill(), _decision(strategy_id="S01_orb"))
    assert res.position is not None
    assert res.position.style_at_entry == "DAY"
    res2 = build_position(_fill(), _decision(strategy_id="S04_swing_breakout"))
    assert res2.position is not None
    assert res2.position.style_at_entry == "SWING"


def test_resolve_promote_swing_strategy_map():
    assert resolve_promote_swing_strategy("S01_orb") == "S04_swing_breakout"
    assert resolve_promote_swing_strategy("S02_vwap_reclaim") == "S06_trend_follow"
    assert resolve_promote_swing_strategy("S03d_pullback_day") == "S03s_pullback_swing"
    assert resolve_promote_swing_strategy("S05_momentum_chase") == "S04_swing_breakout"
    # 이미 스윙·미등록
    assert resolve_promote_swing_strategy("S04_swing_breakout") is None
    assert resolve_promote_swing_strategy(None) is None
    assert resolve_promote_swing_strategy("no_such") is None


def test_manage_promote_then_eod_skipped_and_strategy_injected():
    pos = Position(
        run_id="t", symbol="005930", entry_price=100.0, initial_stop=90.0,
        per_share_risk=10.0, qty_initial=100, qty_open=100,
        current_stop=100.0, high_water_price=115.0, state=PositionState.INITIAL_RISK,
        strategy_id="S01_orb", style_at_entry="DAY", structure_lo=95.0,
    )
    pm = PositionManager(ManageParams(
        winner_conviction_modulated=True,
        pyramid_conviction_gated=False,
        pyramid_max_adds=0,
        structure_lo_raise_enabled=False,
        reverse_signal_enabled=False,
        dynamic_tp_enabled=False,
        promote_to_swing_enabled=True,
        promote_min_mfe_r=1.0,
        giveback_frac=0.9,
        arm_r=0.35,
    ))
    ctx = ManageContext(
        last_price=105.0, data_ok=True, bars_held=0,  # 진입 당일 승격
        rvol=3.0, rsi=75.0, vwap=102.0, day_high=116.0, day_low=100.0,
    )
    res = pm.manage(pos, ctx)
    assert res.action is PositionAction.PROMOTE_TO_SWING
    assert res.new_style == "SWING"
    assert res.new_strategy_id == "S04_swing_breakout"
    promoted = replace(
        pos,
        style_at_entry=res.new_style or "SWING",
        strategy_id=res.new_strategy_id or pos.strategy_id,
    )
    assert eod_flatten_enabled(
        promoted.strategy_id, style_at_entry=promoted.style_at_entry,
    ) is False
    # 승격 전은 EOD 대상
    assert eod_flatten_enabled(pos.strategy_id, style_at_entry=pos.style_at_entry) is True
    # 다음 틱 manage 프로파일 = S04 (넓은 trail·러너 TP) ≠ 단타 글로벌
    s04 = resolve_strategy_id("S04_swing_breakout")
    assert s04 is not None and s04.manage is not None
    p_after = pm._params_for(promoted)
    assert p_after.trail_r == s04.manage.trail_r
    assert p_after.tp2_r == s04.manage.tp2_r
    assert p_after.trail_r > 1.0  # 스윙 trail > 단타 기본 1.0


def test_post_promote_manage_uses_swing_tp_not_day():
    """승격 후 같은 가격대에서도 스윙 TP 사다리(S04 tp1_frac 0.25)로 관리."""
    day = Position(
        run_id="t", symbol="005930", entry_price=100.0, initial_stop=90.0,
        per_share_risk=10.0, qty_initial=100, qty_open=100,
        current_stop=100.0, high_water_price=115.0, state=PositionState.INITIAL_RISK,
        strategy_id="S01_orb", style_at_entry="DAY", structure_lo=95.0,
    )
    pm = PositionManager(ManageParams(
        winner_conviction_modulated=False,
        pyramid_conviction_gated=False,
        pyramid_max_adds=0,
        structure_lo_raise_enabled=False,
        reverse_signal_enabled=False,
        dynamic_tp_enabled=False,
        promote_to_swing_enabled=False,  # 이미 승격된 포지션 관리만 검증
        giveback_frac=0.9,
        arm_r=0.35,
    ))
    # S01 manage=None → 글로벌 tp1_frac=0.4; S04 tp1_frac=0.25
    swing = replace(
        day, style_at_entry="SWING", strategy_id="S04_swing_breakout",
    )
    assert pm._params_for(day).tp1_fraction == 0.4  # 글로벌
    assert pm._params_for(swing).tp1_fraction == 0.25  # S04
    assert pm._params_for(swing).trail_r == 2.0
    assert pm._params_for(swing).tp2_r == 3.0


def test_eod_flatten_none_style_falls_back_to_strategy():
    assert eod_flatten_enabled("S01_orb", style_at_entry=None) is True
    assert eod_flatten_enabled("S04_swing_breakout", style_at_entry=None) is False
