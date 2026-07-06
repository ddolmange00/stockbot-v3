"""Tests for the durable runtime-state store + boot-rehydrate plan
(engine/position/position_store.py, Phase 5D-2b-3 S0).

The safety property under test: a restart never silently abandons held inventory.
Every held symbol lands in exactly one rehydrate bucket; a corrupt store fails loud
rather than masquerading as a cold boot.
"""
from __future__ import annotations

import json

import pytest

from engine.position.models import Position, PositionState
from engine.position.position_store import (
    OpenBuyIntent,
    RuntimeState,
    RuntimeStateStore,
    StateStoreError,
    build_rehydrate_plan,
)
from v3_trader.execution.kis_order_records import Holding

BINGGRAE = "005180"


def _intent(symbol: str = "000660", *, qty: int = 10, stop: float = 70000.0) -> OpenBuyIntent:
    return OpenBuyIntent(
        order_id=f"paper-x:{symbol}:1", symbol=symbol, qty=qty, stop_loss=stop,
        run_id="paper-20260529060000-ab12", created_at_utc="2026-05-29T06:00:00+00:00",
        broker_order_no="0000117057",
    )


def _position(symbol: str = "000660", *, qty_open: int = 10, qty_initial: int = 10) -> Position:
    # entry 72600, stop 70000 -> per_share_risk 2600 (== entry - initial_stop, required)
    return Position(
        run_id="paper-20260529060000-ab12",
        symbol=symbol,
        entry_price=72600.0,
        initial_stop=70000.0,
        per_share_risk=2600.0,
        qty_initial=qty_initial,
        qty_open=qty_open,
        current_stop=70000.0,
        high_water_price=72600.0,
        state=PositionState.INITIAL_RISK,
    )


def _holding(symbol: str, qty: int) -> Holding:
    return Holding(symbol=symbol, qty=qty, avg_price=72600.0, current_price=72600.0)


# --------------------------- store round-trip ---------------------------


def test_save_load_round_trip(tmp_path):
    store = RuntimeStateStore(tmp_path)
    state = RuntimeState(
        positions={"000660": _position("000660")},
        declared_external=frozenset({BINGGRAE}),
    )
    store.save(state)
    loaded = store.load()
    assert set(loaded.positions) == {"000660"}
    p = loaded.positions["000660"]
    assert p.entry_price == pytest.approx(72600.0)
    assert p.per_share_risk == pytest.approx(2600.0)
    assert p.qty_open == 10
    assert p.state is PositionState.INITIAL_RISK
    assert loaded.declared_external == frozenset({BINGGRAE})


def test_daily_pnl_round_trip(tmp_path):
    # durable date-keyed daily P&L (Risk Reviewer MAJOR-2) survives save/load, including a loss.
    store = RuntimeStateStore(tmp_path)
    store.save(RuntimeState(
        positions={}, declared_external=frozenset(),
        daily_realized_pnl_krw=-1234.5, realized_pnl_date="2026-05-29",
    ))
    loaded = store.load()
    assert loaded.daily_realized_pnl_krw == pytest.approx(-1234.5)
    assert loaded.realized_pnl_date == "2026-05-29"


def test_peak_equity_round_trip(tmp_path):
    # A3: durable cumulative-DD high-water mark survives save/load (restart preserves the drawdown).
    store = RuntimeStateStore(tmp_path)
    store.save(RuntimeState(
        positions={}, declared_external=frozenset(), peak_equity_krw=123_456_789.0,
    ))
    assert store.load().peak_equity_krw == pytest.approx(123_456_789.0)


def test_peak_equity_absent_in_old_file_defaults_zero(tmp_path):
    # pre-A3 파일(peak_equity_krw 키 부재)은 0.0으로 graceful 로드(첫 틱에 라이브 equity로 재구축).
    store = RuntimeStateStore(tmp_path)
    store.save(RuntimeState(positions={}, declared_external=frozenset()))
    data = json.loads(store.path.read_text(encoding="utf-8"))
    data.pop("peak_equity_krw", None)
    store.path.write_text(json.dumps(data), encoding="utf-8")
    assert store.load().peak_equity_krw == 0.0


def test_peak_equity_negative_fails_loud(tmp_path):
    # 손상된 음수/비유한 HWM은 조용히 drawdown 가드를 망가뜨리지 않고 fail-loud(StateStoreError).
    store = RuntimeStateStore(tmp_path)
    store.save(RuntimeState(positions={}, declared_external=frozenset()))
    data = json.loads(store.path.read_text(encoding="utf-8"))
    data["peak_equity_krw"] = -1.0
    store.path.write_text(json.dumps(data), encoding="utf-8")
    with pytest.raises(StateStoreError):
        store.load()


# --------------------------- R3-s2 L1: daily-loss denominator anchor (durable) ---------------------------


def test_session_anchor_round_trip(tmp_path):
    # L1: the day-start daily-loss denominator anchor + its date survive save/load (same-day restart
    # keeps the same denominator instead of re-anchoring to a mid-day equity).
    store = RuntimeStateStore(tmp_path)
    store.save(RuntimeState(
        positions={}, declared_external=frozenset(),
        session_anchor_equity_krw=98_765_432.0, session_anchor_date="2026-07-06",
    ))
    loaded = store.load()
    assert loaded.session_anchor_equity_krw == pytest.approx(98_765_432.0)
    assert loaded.session_anchor_date == "2026-07-06"


def test_session_anchor_absent_in_old_file_defaults(tmp_path):
    # 구 파일(anchor 키 부재)은 0.0/"" 로 graceful 로드(다음 소싱에서 재동결·하위호환).
    store = RuntimeStateStore(tmp_path)
    store.save(RuntimeState(positions={}, declared_external=frozenset()))
    data = json.loads(store.path.read_text(encoding="utf-8"))
    data.pop("session_anchor_equity_krw", None)
    data.pop("session_anchor_date", None)
    store.path.write_text(json.dumps(data), encoding="utf-8")
    loaded = store.load()
    assert loaded.session_anchor_equity_krw == 0.0
    assert loaded.session_anchor_date == ""


def test_session_anchor_negative_fails_loud(tmp_path):
    # equity 앵커이므로 >= 0. 손상된 음수는 조용히 게이트 분모를 오염시키지 않고 fail-loud.
    store = RuntimeStateStore(tmp_path)
    store.save(RuntimeState(positions={}, declared_external=frozenset()))
    data = json.loads(store.path.read_text(encoding="utf-8"))
    data["session_anchor_equity_krw"] = -1.0
    store.path.write_text(json.dumps(data), encoding="utf-8")
    with pytest.raises(StateStoreError):
        store.load()


def test_cold_boot_absent_file_is_empty(tmp_path):
    # absent state file is a legitimate cold boot, not an error
    store = RuntimeStateStore(tmp_path)
    loaded = store.load()
    assert loaded.positions == {}
    assert loaded.declared_external == frozenset()


def test_corrupt_file_is_fail_loud_not_cold_boot(tmp_path):
    store = RuntimeStateStore(tmp_path)
    store.path.write_text("{ this is not json", encoding="utf-8")
    with pytest.raises(StateStoreError):
        store.load()


def test_wrong_version_refuses_to_boot(tmp_path):
    store = RuntimeStateStore(tmp_path)
    store.path.write_text(json.dumps({"version": 999, "positions": {}}), encoding="utf-8")
    with pytest.raises(StateStoreError):
        store.load()


def test_corrupt_position_row_fails_loud(tmp_path):
    store = RuntimeStateStore(tmp_path)
    store.save(RuntimeState(positions={"000660": _position()}, declared_external=frozenset()))
    # tamper: widen the stop above entry -> Position.__post_init__ would reject -> StateStoreError
    raw = json.loads(store.path.read_text())
    raw["positions"]["000660"]["initial_stop"] = 99999.0
    store.path.write_text(json.dumps(raw), encoding="utf-8")
    with pytest.raises(StateStoreError):
        store.load()


def test_key_symbol_mismatch_is_corruption(tmp_path):
    store = RuntimeStateStore(tmp_path)
    store.save(RuntimeState(positions={"000660": _position()}, declared_external=frozenset()))
    raw = json.loads(store.path.read_text())
    raw["positions"]["999999"] = raw["positions"].pop("000660")  # key no longer matches row symbol
    store.path.write_text(json.dumps(raw), encoding="utf-8")
    with pytest.raises(StateStoreError):
        store.load()


# --------------------------- rehydrate plan ---------------------------


def test_rehydrate_re_adopt_when_balance_matches(tmp_path):
    state = RuntimeState(positions={"000660": _position(qty_open=10)}, declared_external=frozenset())
    plan = build_rehydrate_plan(state, [_holding("000660", 10)])
    assert [p.symbol for p in plan.re_adopt] == ["000660"]
    assert plan.clamp_and_block == () and plan.surplus_block == () and plan.drop == ()
    assert plan.requires_halt is False


def test_rehydrate_clamp_when_balance_short(tmp_path):
    # balance shows fewer shares than managed -> someone sold from under us
    state = RuntimeState(positions={"000660": _position(qty_open=10)}, declared_external=frozenset())
    plan = build_rehydrate_plan(state, [_holding("000660", 6)])
    assert plan.clamp_and_block == (("000660", 6),)
    assert plan.re_adopt == ()


def test_rehydrate_surplus_block_when_balance_over(tmp_path):
    state = RuntimeState(positions={"000660": _position(qty_open=10)}, declared_external=frozenset())
    plan = build_rehydrate_plan(state, [_holding("000660", 15)])
    assert plan.surplus_block == (("000660", 15),)
    assert plan.re_adopt == ()


def test_rehydrate_drop_when_balance_flat(tmp_path):
    # we believed we held it; balance shows nothing -> it is flat, drop it
    state = RuntimeState(positions={"000660": _position()}, declared_external=frozenset())
    plan = build_rehydrate_plan(state, [])
    assert plan.drop == ("000660",)
    assert plan.re_adopt == ()


def test_rehydrate_quarantine_declared_external(tmp_path):
    # 빙그레: operator-declared external holding, not managed -> quarantine, NOT halt
    state = RuntimeState(positions={}, declared_external=frozenset({BINGGRAE}))
    plan = build_rehydrate_plan(state, [_holding(BINGGRAE, 1)])
    assert plan.quarantine_external == (BINGGRAE,)
    assert plan.halt_unattributable == ()
    assert plan.requires_halt is False


def test_rehydrate_halt_on_unattributable_holding(tmp_path):
    # held inventory that is neither bot-managed nor declared-external -> HALT for triage
    state = RuntimeState(positions={}, declared_external=frozenset())
    plan = build_rehydrate_plan(state, [_holding("000660", 5)])
    assert plan.halt_unattributable == ("000660",)
    assert plan.requires_halt is True


def test_rehydrate_mixed_scenario(tmp_path):
    # managed match + declared-external quarantine + unattributable halt, all at once
    state = RuntimeState(
        positions={"000660": _position("000660", qty_open=10)},
        declared_external=frozenset({BINGGRAE}),
    )
    plan = build_rehydrate_plan(
        state,
        [_holding("000660", 10), _holding(BINGGRAE, 1), _holding("035720", 3)],
    )
    assert [p.symbol for p in plan.re_adopt] == ["000660"]
    assert plan.quarantine_external == (BINGGRAE,)
    assert plan.halt_unattributable == ("035720",)
    assert plan.requires_halt is True


def test_rehydrate_plan_to_dict_serializable(tmp_path):
    state = RuntimeState(positions={"000660": _position()}, declared_external=frozenset())
    plan = build_rehydrate_plan(state, [_holding("000660", 10)])
    blob = json.dumps(plan.to_dict())  # must be JSON-serializable for logging
    assert "000660" in blob


# --------------------------- Fix D: durable open-BUY intents ---------------------------


def test_open_buys_round_trip(tmp_path):
    # schema v3: open-BUY intents persist and reload (the crash-window recovery set).
    store = RuntimeStateStore(tmp_path)
    store.save(RuntimeState(
        positions={}, declared_external=frozenset(),
        open_buys={"000660": _intent("000660", qty=10, stop=70000.0)},
    ))
    loaded = store.load()
    assert set(loaded.open_buys) == {"000660"}
    it = loaded.open_buys["000660"]
    assert it.qty == 10 and it.stop_loss == pytest.approx(70000.0)
    assert it.broker_order_no == "0000117057"


def test_rehydrate_recovers_held_symbol_with_open_intent(tmp_path):
    # A held symbol with NO persisted Position but a matching open-BUY intent is a crash-window
    # fill -> recover_buy_fill (NOT halt). Without the intent it would halt_unattributable.
    state = RuntimeState(
        positions={}, declared_external=frozenset(),
        open_buys={"000660": _intent("000660")},
    )
    plan = build_rehydrate_plan(state, [_holding("000660", 10)])
    assert plan.recover_buy_fill == ("000660",)
    assert plan.halt_unattributable == ()
    assert plan.requires_halt is False


def test_rehydrate_intent_does_not_mask_a_different_unattributable_holding(tmp_path):
    # An intent for symbol A must NOT excuse an unrelated held symbol B -> B still halts.
    state = RuntimeState(
        positions={}, declared_external=frozenset(),
        open_buys={"000660": _intent("000660")},
    )
    plan = build_rehydrate_plan(state, [_holding("000660", 10), _holding("035720", 3)])
    assert plan.recover_buy_fill == ("000660",)
    assert plan.halt_unattributable == ("035720",)
    assert plan.requires_halt is True


def test_corrupt_open_buy_row_fails_loud(tmp_path):
    store = RuntimeStateStore(tmp_path)
    store.save(RuntimeState(positions={}, declared_external=frozenset(),
                            open_buys={"000660": _intent()}))
    raw = json.loads(store.path.read_text(encoding="utf-8"))
    raw["open_buys"]["000660"]["qty"] = "not-an-int"
    store.path.write_text(json.dumps(raw), encoding="utf-8")
    with pytest.raises(StateStoreError):
        store.load()
