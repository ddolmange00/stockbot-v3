"""공존 live 슬라이스 A — 포지션 정체성 재키잉(symbol → symbol|strategy_id) 증명 (byte-identical).

shadow ③-a 의 live 미러. 이 슬라이스는 정체성 재키잉만 — 공존 개방(복수 setup)은 슬라이스 B.
증명 대상(TDD):
  ⓐ 복합키 persist/load 무손실 왕복(positions/open_buys/ladder_triggers/seen_trading_dates — 값 필드에서
     재구성, JSON 키 무시) + 구 symbol-키 파일(v3) 무손실 승계
  ⓑ strategy_id None(레거시 pre-invariant) 처분 = bare-symbol 키 유지(evict 아님·관리 지속)
  ⓒ build_rehydrate_plan 심볼 합산(복합키 positions ↔ broker symbol 잔고, 1 setup 1:1)
  ⓓ 정체성 키 = ``_position_key`` SSOT(strategy_id 유무로 복합/bare 분기)

order_tick 전(全) 라이프사이클 byte-identical 증명은 기존 test_order_loop_{entry,exit,tick}.py 가
복합키 resolver(_live_keys)로 회귀 커버(진입→관리→청산·재키잉 전후 동일 로직).
"""
from __future__ import annotations

import json

from stockbot.app.runtime.order_loop import _position_key
from stockbot.position.keys import make_position_key
from stockbot.position.models import Position, PositionState
from stockbot.position.position_store import (
    LadderTrigger,
    OpenBuyIntent,
    PyramidAddMarker,
    RuntimeState,
    RuntimeStateStore,
    build_rehydrate_plan,
)
from stockbot.shared.kis.order_records import Holding

_STRAT = "S04_swing_breakout"
_SYM = "005930"


def _pos(symbol: str = _SYM, *, strategy_id: str | None = _STRAT, qty_open: int = 10) -> Position:
    return Position(
        run_id="paper-20260529060000-ab12", symbol=symbol,
        entry_price=72600.0, initial_stop=70000.0, per_share_risk=2600.0,
        qty_initial=10, qty_open=qty_open, current_stop=70000.0, high_water_price=72600.0,
        state=PositionState.INITIAL_RISK, strategy_id=strategy_id,
    )


def _intent(symbol: str = _SYM, *, strategy_id: str | None = _STRAT) -> OpenBuyIntent:
    return OpenBuyIntent(
        order_id=f"paper-x:{symbol}:1", symbol=symbol, qty=10, stop_loss=70000.0,
        run_id="paper-20260529060000-ab12", created_at_utc="2026-05-29T06:00:00+00:00",
        broker_order_no="0000117057", commit_price=72600.0, strategy_id=strategy_id,
    )


def _trigger(symbol: str = _SYM, *, strategy_id: str = "s0d_swing") -> LadderTrigger:
    return LadderTrigger(
        symbol=symbol, leg1_price=75000.0, leg2_price=72000.0, leg2_qty=21, plan_stop=71200.0,
        strategy_id=strategy_id, support_level=72000.0, zone_hi=75000.0, zone_lo=72000.0,
        trading_date="2026-05-29", run_id="r", created_at_utc="2026-05-29T06:00:00+00:00",
    )


def _marker(symbol: str = _SYM) -> PyramidAddMarker:
    return PyramidAddMarker(
        symbol=symbol, add_qty=5, price=72000.0, expected_pyramid_count=1, orig_qty_open=10,
        trading_date="2026-05-29", run_id="r", created_at_utc="2026-05-29T06:00:00+00:00",
    )


def _holding(symbol: str, qty: int) -> Holding:
    return Holding(symbol=symbol, qty=qty, avg_price=72600.0, current_price=72600.0)


# ------------------------- ⓓ 정체성 키 SSOT -------------------------


def test_position_key_composite_when_strategy_present():
    assert _position_key(_pos(strategy_id=_STRAT)) == make_position_key(_SYM, _STRAT)
    assert _position_key(_pos(strategy_id=_STRAT)) == f"{_SYM}|{_STRAT}"


def test_position_key_bare_symbol_when_strategy_none():
    # 레거시 None(진입 게이트가 신규 None 차단) = bare symbol(evict 아님·관리 지속·shadow 와 갈림).
    assert _position_key(_pos(strategy_id=None)) == _SYM


# ------------------------- ⓐ 복합키 persist/load 무손실 왕복 -------------------------


def test_new_composite_keyed_state_round_trip(tmp_path):
    store = RuntimeStateStore(tmp_path)
    state = RuntimeState(
        positions={make_position_key(_SYM, _STRAT): _pos()},
        declared_external=frozenset(),
        open_buys={
            make_position_key("000660", "S08_event_continuation"):
                _intent("000660", strategy_id="S08_event_continuation"),
        },
        seen_trading_dates={make_position_key(_SYM, _STRAT): {"2026-05-28", "2026-05-29"}},
        ladder_triggers={make_position_key(_SYM, "s0d_swing"): _trigger()},
        pyramid_add_markers={_SYM: _marker()},  # in-flight 주문 마커 = symbol-keyed 유지
    )
    store.save(state)
    loaded = store.load()
    # JSON 키가 복합키로 직렬화되고 load 가 값 필드에서 동일 재구성.
    assert set(loaded.positions) == {make_position_key(_SYM, _STRAT)}
    assert loaded.positions[make_position_key(_SYM, _STRAT)].strategy_id == _STRAT
    assert set(loaded.open_buys) == {make_position_key("000660", "S08_event_continuation")}
    assert set(loaded.ladder_triggers) == {make_position_key(_SYM, "s0d_swing")}
    # seen_trading_dates 는 로드된 position 의 복합키로 정렬(dates 무손실).
    assert loaded.seen_trading_dates[make_position_key(_SYM, _STRAT)] == {"2026-05-28", "2026-05-29"}
    # pyramid_add_markers = in-flight 주문 마커라 symbol 키 유지.
    assert set(loaded.pyramid_add_markers) == {_SYM}


def test_old_symbol_keyed_v3_file_loads_lossless(tmp_path):
    """구 v3 파일(positions/open_buys/ladder_triggers/seen 가 symbol 키)을 load 가 복합키로 무손실 승계.
    JSON 키를 무시하고 값(pos.symbol+strategy_id)에서 재구성하므로 재발행/마이그레이션 불요."""
    store = RuntimeStateStore(tmp_path)
    # 손으로 구 포맷(symbol 키) 파일 조립 — 값 row 는 신 포맷과 동일(strategy_id 필드 포함).
    pos = _pos()
    trig = _trigger()
    raw = {
        "version": 3,
        "positions": {_SYM: {  # 구 = symbol 키
            "run_id": pos.run_id, "symbol": pos.symbol, "entry_price": pos.entry_price,
            "initial_stop": pos.initial_stop, "per_share_risk": pos.per_share_risk,
            "qty_initial": pos.qty_initial, "qty_open": pos.qty_open,
            "current_stop": pos.current_stop, "high_water_price": pos.high_water_price,
            "state": pos.state.value, "strategy_id": pos.strategy_id,
        }},
        "declared_external": [],
        "open_buys": {_SYM: _intent().to_dict()},          # 구 = symbol 키
        "seen_trading_dates": {_SYM: ["2026-05-29"]},        # 구 = symbol 키
        "ladder_triggers": {trig.symbol: trig.to_dict()},    # 구 = symbol 키
    }
    store.path.write_text(json.dumps(raw), encoding="utf-8")
    loaded = store.load()
    # 신 복합키로 무손실 복원(포지션/인텐트/트리거/세션 유실 0).
    assert make_position_key(_SYM, _STRAT) in loaded.positions
    assert make_position_key(_SYM, _STRAT) in loaded.open_buys
    assert make_position_key(_SYM, "s0d_swing") in loaded.ladder_triggers
    # seen 은 로드된 position 의 복합키로 재키잉(구 symbol-키 → bars_held 유지·유실 0).
    assert loaded.seen_trading_dates[make_position_key(_SYM, _STRAT)] == {"2026-05-29"}


# ------------------------- ⓑ 레거시 None 처분 = bare-symbol 유지 -------------------------


def test_legacy_none_strategy_position_kept_under_bare_symbol(tmp_path):
    """strategy_id None(레거시)은 evict 하지 않고 bare-symbol 키로 유지(실잔고 관리 지속·보수). shadow 는
    evict(반사실)였으나 live evict = 실 SELL 위험이라 갈림."""
    store = RuntimeStateStore(tmp_path)
    store.save(RuntimeState(
        positions={_SYM: _pos(strategy_id=None)}, declared_external=frozenset(),
    ))
    loaded = store.load()
    assert set(loaded.positions) == {_SYM}  # bare symbol(복합키 아님)
    assert loaded.positions[_SYM].strategy_id is None
    # rehydrate 도 정상 재입양(evict/drop 아님).
    plan = build_rehydrate_plan(loaded, [_holding(_SYM, 10)])
    assert [p.symbol for p in plan.re_adopt] == [_SYM]
    assert plan.requires_halt is False


# ------------------------- ⓒ build_rehydrate_plan 심볼 합산(1 setup 1:1) -------------------------


def test_rehydrate_matches_composite_position_against_symbol_balance(tmp_path):
    """복합키 positions ↔ broker symbol 잔고 대조 = pos.symbol 축 합산(오늘 1 setup 이라 단일)."""
    state = RuntimeState(
        positions={make_position_key(_SYM, _STRAT): _pos(qty_open=10)},
        declared_external=frozenset(),
    )
    # 잔고 일치 → re_adopt.
    plan_ok = build_rehydrate_plan(state, [_holding(_SYM, 10)])
    assert [p.symbol for p in plan_ok.re_adopt] == [_SYM]
    # 잔고 부족 → clamp(심볼 축).
    plan_short = build_rehydrate_plan(state, [_holding(_SYM, 6)])
    assert plan_short.clamp_and_block == ((_SYM, 6),)
    # 잔고 없음 → drop(심볼 축).
    plan_flat = build_rehydrate_plan(state, [])
    assert plan_flat.drop == (_SYM,)


def test_rehydrate_open_buy_recover_by_symbol_with_composite_key(tmp_path):
    """복합키 open_buys 의 미빌드 BUY 가 broker symbol 잔고와 매칭 → recover_buy_fill(심볼 축)."""
    state = RuntimeState(
        positions={}, declared_external=frozenset(),
        open_buys={make_position_key(_SYM, _STRAT): _intent()},
    )
    plan = build_rehydrate_plan(state, [_holding(_SYM, 10)])
    assert plan.recover_buy_fill == (_SYM,)
    assert plan.requires_halt is False
