"""Multi-setup rehydrate: one symbol held by several setups is readopted, clamped or blocked by the durable lots."""
from __future__ import annotations

from stockbot.position.keys import make_position_key
from stockbot.position.models import Position, PositionState
from stockbot.position.position_store import (
    OpenBuyIntent,
    RuntimeState,
    build_rehydrate_plan,
)
from stockbot.shared.kis.order_records import Holding

SYM = "000660"

_PRIMARY_STRAT = "S04_swing_breakout"
_SECOND_STRAT = "S08_event_continuation"


def _pos(symbol=SYM, *, strategy_id, qty_open=10, entry=72600.0, stop=71000.0) -> Position:
    return Position(
        run_id="paper-20260530T0600Z-ab12", symbol=symbol, entry_price=entry,
        initial_stop=stop, per_share_risk=entry - stop, qty_initial=qty_open, qty_open=qty_open,
        current_stop=stop, high_water_price=entry, state=PositionState.INITIAL_RISK,
        strategy_id=strategy_id,
    )


# ------------------------------------------------------------------ ⓗ 크래시 매트릭스(rehydrate)
def test_rehydrate_readopts_all_setups_when_balance_matches_sum(tmp_path):
    """setup A 보유 + setup B 보유(공존): balance == Σ(복합키 qty_open)면 전 setup re_adopt(정확 귀속)."""
    day_key = make_position_key(SYM, _SECOND_STRAT)
    swing_key = make_position_key(SYM, _PRIMARY_STRAT)
    state = RuntimeState(
        positions={
            day_key: _pos(strategy_id=_SECOND_STRAT, qty_open=10),
            swing_key: _pos(strategy_id=_PRIMARY_STRAT, qty_open=15),
        },
        declared_external=frozenset(),
    )
    holdings = (Holding(symbol=SYM, qty=25, avg_price=72600.0, current_price=72600.0),)  # 10 + 15 == balance
    plan = build_rehydrate_plan(state, holdings)
    assert not plan.requires_halt
    assert {p.strategy_id for p in plan.re_adopt} == {_SECOND_STRAT, _PRIMARY_STRAT}
    assert not plan.clamp_and_block and not plan.surplus_block


def test_rehydrate_multi_setup_deficit_goes_to_clamp(tmp_path):
    """공존 deficit(bq < Σ·intent 무관): clamp_and_block(심볼) — boot 이 순서 클램프 배분으로 durable
    setup 스톱을 보존 재입양·부족분만 절삭·심볼 차단(F-1 R4)."""
    day_key = make_position_key(SYM, _SECOND_STRAT)
    swing_key = make_position_key(SYM, _PRIMARY_STRAT)
    state = RuntimeState(
        positions={
            day_key: _pos(strategy_id=_SECOND_STRAT, qty_open=10),
            swing_key: _pos(strategy_id=_PRIMARY_STRAT, qty_open=15),
        },
        declared_external=frozenset(),
    )
    holdings = (Holding(symbol=SYM, qty=20, avg_price=72600.0, current_price=72600.0),)  # 20 < 25 (deficit)
    plan = build_rehydrate_plan(state, holdings)
    assert not plan.requires_halt
    assert plan.clamp_and_block == ((SYM, 20),)  # deficit → 클램프(배분은 boot)
    assert not plan.re_adopt and not plan.surplus_block


def test_rehydrate_multi_setup_surplus_readopts_durable_and_blocks_remainder(tmp_path):
    """공존 surplus(bq > Σ·unbuilt intent 없음): durable 전 setup 은 re_adopt(스톱 보존이 본질)·
    unexplained 잔여만 surplus_block(심볼 차단·naked 표면 — F-1 R3 n>=2)."""
    day_key = make_position_key(SYM, _SECOND_STRAT)
    swing_key = make_position_key(SYM, _PRIMARY_STRAT)
    state = RuntimeState(
        positions={
            day_key: _pos(strategy_id=_SECOND_STRAT, qty_open=10),
            swing_key: _pos(strategy_id=_PRIMARY_STRAT, qty_open=15),
        },
        declared_external=frozenset(),
    )
    holdings = (Holding(symbol=SYM, qty=30, avg_price=72600.0, current_price=72600.0),)  # 30 > 25 (+5 잔여)
    plan = build_rehydrate_plan(state, holdings)
    assert not plan.requires_halt
    assert {p.strategy_id for p in plan.re_adopt} == {_SECOND_STRAT, _PRIMARY_STRAT}  # 스톱 보존
    assert plan.surplus_block == ((SYM, 30),)  # 잔여 unexplained → 차단·naked 표면
    assert not plan.clamp_and_block


def _swing_intent(qty: int = 15, *, stop: float = 68000.0) -> OpenBuyIntent:
    return OpenBuyIntent(
        order_id="buy-swing-1", symbol=SYM, qty=qty, stop_loss=stop,
        run_id="r", created_at_utc="2026-05-29T06:00:00+00:00",
        commit_price=72200.0, strategy_id=_PRIMARY_STRAT,
    )


def test_rehydrate_recovers_second_setup_buy_fill(tmp_path):
    """F-1 크래시-윈도우(검수 probe): A(10) durable + B BUY 체결 후 빌드 前 크래시(open_buy durable) →
    bq=25 > Σ10 이나 잔여(15)=B intent 의 체결분 → **A re_adopt(스톱 재무장 필수) + B recover_buy_fill**.
    구버그: 심볼 전체 surplus_block → A 합성스톱 미재무장 + B recover 미도달."""
    day_key = make_position_key(SYM, _SECOND_STRAT)
    swing_key = make_position_key(SYM, _PRIMARY_STRAT)
    state = RuntimeState(
        positions={day_key: _pos(strategy_id=_SECOND_STRAT, qty_open=10)},
        declared_external=frozenset(),
        open_buys={swing_key: _swing_intent(15)},
    )
    holdings = (Holding(symbol=SYM, qty=25, avg_price=72200.0, current_price=72200.0),)
    plan = build_rehydrate_plan(state, holdings)
    assert not plan.requires_halt
    assert [p.strategy_id for p in plan.re_adopt] == [_SECOND_STRAT]  # A 정확 re_adopt(스톱 보존)
    assert plan.recover_buy_fill == (SYM,)                          # B = 크래시-윈도우 체결 회복
    assert not plan.surplus_block and not plan.clamp_and_block      # 차단 0(전량 귀속)
