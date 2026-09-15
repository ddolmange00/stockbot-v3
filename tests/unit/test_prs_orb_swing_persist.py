"""P-RS-day-b: ORB Position 영속 + ManageContext 주입 · 분봉 스윙 필드 계약."""
from __future__ import annotations

from stockbot.entry.assembly.position_factory import build_position
from stockbot.position.intraday_reeval import reeval_intraday_structure
from stockbot.position.models import (
    ManageContext,
    ManageParams,
    Position,
    PositionAction,
    PositionState,
)
from stockbot.position.position_manager import PositionManager
from stockbot.position.position_store import (
    OpenBuyIntent,
    _open_buy_from_dict,
    _position_from_dict,
    _position_to_dict,
)
from stockbot.position.rescenario import decide_rescenario, select_rescenario_snapshot
from stockbot.shared.contracts.entry_decision_schema import (
    SCHEMA_VERSION,
    EntryAction,
    EntryDecision,
)
from tests.unit.test_loop_helpers import _decision, _fill


def test_position_orb_roundtrip_store():
    pos = Position(
        run_id="t", symbol="005930",
        entry_price=100.0, initial_stop=95.0, per_share_risk=5.0,
        qty_initial=10, qty_open=10, current_stop=95.0,
        high_water_price=100.0, state=PositionState.INITIAL_RISK,
        style_at_entry="SWING",
        orb_low=98.0, orb_high=102.0,
    )
    d = _position_to_dict(pos)
    assert d["orb_low"] == 98.0
    assert d["orb_high"] == 102.0
    back = _position_from_dict(d)
    assert back.orb_low == 98.0
    assert back.orb_high == 102.0
    # 구 파일 부재
    del d["orb_low"]
    del d["orb_high"]
    old = _position_from_dict(d)
    assert old.orb_low is None and old.orb_high is None


def test_open_buy_intent_orb_roundtrip():
    intent = OpenBuyIntent(
        order_id="o1", symbol="005930", qty=10, stop_loss=95.0,
        run_id="t", created_at_utc="2026-07-15T00:00:00+00:00",
        orb_low=97.5, orb_high=101.0,
    )
    d = intent.to_dict()
    back = _open_buy_from_dict(d)
    assert back.orb_low == 97.5
    assert back.orb_high == 101.0


def test_build_position_stamps_orb_from_decision():
    dec = _decision(strategy_id="S04_swing_breakout")
    # EntryDecision is frozen — rebuild with orb
    dec = EntryDecision(
        schema_version=SCHEMA_VERSION,
        run_id=dec.run_id,
        decided_at_utc=dec.decided_at_utc,
        trading_date=dec.trading_date,
        symbol=dec.symbol,
        action=EntryAction.ENTER_NOW,
        reason=dec.reason,
        qty=dec.qty,
        entry_price=dec.entry_price,
        stop_loss=dec.stop_loss,
        limit_price=None,
        per_share_risk=dec.per_share_risk,
        risk_amount_krw=dec.risk_amount_krw,
        risk_score=0.0,
        rr_checked=False,
        hard_block=None,
        strategy_id="S04_swing_breakout",
        orb_low=99.0,
        orb_high=103.0,
    )
    res = build_position(_fill(), dec)
    assert res.position is not None
    assert res.position.orb_low == 99.0
    assert res.position.orb_high == 103.0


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
