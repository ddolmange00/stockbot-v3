"""PositionManager -- maps (Position snapshot + one price tick) to a ManageResult.

Pure, deterministic decider (same contract as EntryDecider): no mutation, no broker, no
feed. The loop applies the result -- sells exit_qty via PaperBroker.fill_exit, then rebuilds
the next Position from the new_* fields -- so every transition is unit-testable in isolation.

Branch precedence (architecture rule H -- enumerate before computing). R = per_share_risk:

  1. state == EXITED                         -> HOLD (idempotent no-op)
  2. not data_ok OR non-finite price         -> HOLD, state unchanged (never act on a bad price)
  3. last_price <= current_stop              -> FULL_EXIT (protective; highest live priority)
  3.5 INITIAL_RISK & price < tp1 & MFE>=arm_r-> TRAIL (arm breakeven, pre-TP1 giveback guard, R2-c)
  4. INITIAL_RISK & price >= entry+tp1_r*R   -> PARTIAL_EXIT tp1 + raise stop to breakeven
  5. TP1_LOCKED  & price >= entry+tp2_r*R    -> PARTIAL_EXIT tp2 + begin trailing -> RUNNER
  6. RUNNER & trail raises the stop          -> TRAIL
  7. otherwise                               -> HOLD

One ladder step per tick: a gap that clears both TP1 and TP2 takes TP1 now and TP2 on the
next tick. The stop check runs before the TP ladder so a tick that is both below the stop
and above a target always protects first (a single tick cannot be both, but precedence is
explicit). A scale-out fraction that floors to 0 shares degrades to HOLD -- never a sub-1
order. Scaling IN (불타기) is advisor-gated and deliberately absent from this slice.
"""
from __future__ import annotations

import math

from engine.position.models import (
    ManageContext,
    ManageParams,
    ManageResult,
    Position,
    PositionAction,
    PositionState,
)
from engine.position.stop_manager import arm_breakeven_stop, breakeven_stop, trail_stop
from engine.position.take_profit_manager import scale_out_qty, tp_target
from engine.shared.utils.logging import get_logger
from engine.shared.utils.time_utils import utc_now_iso

# 모듈-객체 참조(호출 시점 attribute 접근) — strategy_spec 레지스트리가 ManageParams(engine.position.models)를
# 런타임 구성(S04 manage 오버라이드·2026-07-05)하므로 from-import 는 import 순서에 따라 순환 ImportError.
from engine.strategy import strategy_spec as _strategy_spec

log = get_logger(__name__)


class PositionManager:
    def __init__(self, params: ManageParams | None = None) -> None:
        self._p = params or ManageParams()

    def _params_for(self, position: Position) -> ManageParams:
        """P4(flow/13 S00): 전략별 관리 오버라이드 — ``position.strategy_id`` → StrategySpec.manage.
        라벨 부재/미등록/오버라이드 미설정 = 글로벌 기본(오버라이드 0 이면 byte-identical).
        order_loop 과 shadow 가 같은 PositionManager 를 재사용하므로 양 경로 자동 파급."""
        if position.strategy_id is not None:
            spec = _strategy_spec.resolve_strategy_id(position.strategy_id)
            if spec is not None and spec.manage is not None:
                return spec.manage
        return self._p

    def manage(self, position: Position, ctx: ManageContext) -> ManageResult:
        p = self._params_for(position)
        r = position.per_share_risk
        entry = position.entry_price
        price = ctx.last_price

        # 1. already flat -> nothing to do
        if position.state == PositionState.EXITED:
            return self._result(
                position, PositionAction.HOLD, reason="already_exited",
                exit_qty=0, exit_price=None, new_stop=position.current_stop,
                new_qty=position.qty_open, new_high=position.high_water_price,
                new_state=PositionState.EXITED,
            )

        # 2. unreliable feed (flagged stale/corrupt OR a non-finite price) -> do NOT act on
        # this price. State is left UNCHANGED so management resumes on the next good tick;
        # we never persist a "danger" lifecycle state (it would be an absorbing trap).
        if not ctx.data_ok or not math.isfinite(price):
            return self._result(
                position, PositionAction.HOLD, reason="data_unreliable_hold",
                exit_qty=0, exit_price=None, new_stop=position.current_stop,
                new_qty=position.qty_open, new_high=position.high_water_price,
                new_state=position.state,
            )

        new_high = max(position.high_water_price, price)

        # 3. protective stop -- highest priority on a live tick
        if price <= position.current_stop:
            return self._result(
                position, PositionAction.FULL_EXIT, reason="stop_hit",
                exit_qty=position.qty_open, exit_price=position.current_stop,
                new_stop=position.current_stop, new_qty=0, new_high=new_high,
                new_state=PositionState.EXITED,
            )

        # 3.5 R2-c arm breakeven (pre-TP1 giveback protection) — INITIAL_RISK only, BETWEEN the
        # protective check and the TP1 ladder. Once the current-tick-inclusive MFE reaches arm_r R,
        # raise the stop to entry+lock_r*R (raise-only clamped in arm_breakeven_stop). It does NOT
        # preempt TP1: only arms while price < the TP1 target (giveback-before-TP1 non-preemption,
        # flow/09 §3.5-5) so a tick that clears TP1 falls straight through to branch 4. No SELL (stop
        # raise only) → PositionAction.TRAIL / reason="breakeven_armed". mfe_r uses only values already
        # computed (new_high, entry, r) — no new feed/IO. r > 0 by Position 계약; new_high >= entry so
        # mfe_r >= 0 (arm_breakeven_stop's contract).
        if position.state == PositionState.INITIAL_RISK and price < tp_target(entry, r, p.tp1_r):
            mfe_r = (new_high - entry) / r
            armed = arm_breakeven_stop(
                position.current_stop, entry, r, mfe_r, p.arm_r, p.lock_r,
            )
            if armed > position.current_stop:
                return self._result(
                    position, PositionAction.TRAIL, reason="breakeven_armed",
                    exit_qty=0, exit_price=None, new_stop=armed,
                    new_qty=position.qty_open, new_high=new_high,
                    new_state=PositionState.INITIAL_RISK,
                )

        # 4. TP1: partial out + raise stop to breakeven
        if position.state == PositionState.INITIAL_RISK:
            if price >= tp_target(entry, r, p.tp1_r):
                q = scale_out_qty(position.qty_open, p.tp1_fraction)
                if q >= 1:
                    new_qty = position.qty_open - q
                    new_stop = breakeven_stop(position.current_stop, entry)
                    state = PositionState.EXITED if new_qty == 0 else PositionState.TP1_LOCKED
                    return self._result(
                        position, PositionAction.PARTIAL_EXIT, reason="tp1_partial_breakeven_stop",
                        exit_qty=q, exit_price=tp_target(entry, r, p.tp1_r),
                        new_stop=new_stop, new_qty=new_qty, new_high=new_high, new_state=state,
                    )

        # 5. TP2: partial out + begin trailing -> RUNNER
        elif position.state == PositionState.TP1_LOCKED:
            if price >= tp_target(entry, r, p.tp2_r):
                q = scale_out_qty(position.qty_open, p.tp2_fraction)
                if q >= 1:
                    new_qty = position.qty_open - q
                    new_stop = trail_stop(position.current_stop, new_high, r, p.trail_r)
                    state = PositionState.EXITED if new_qty == 0 else PositionState.RUNNER
                    return self._result(
                        position, PositionAction.PARTIAL_EXIT, reason="tp2_partial_start_trail",
                        exit_qty=q, exit_price=tp_target(entry, r, p.tp2_r),
                        new_stop=new_stop, new_qty=new_qty, new_high=new_high, new_state=state,
                    )

        # 6. RUNNER: trail the stop up
        elif position.state == PositionState.RUNNER:
            candidate = trail_stop(position.current_stop, new_high, r, p.trail_r)
            if candidate > position.current_stop:
                return self._result(
                    position, PositionAction.TRAIL, reason="trail_raise",
                    exit_qty=0, exit_price=None, new_stop=candidate,
                    new_qty=position.qty_open, new_high=new_high, new_state=PositionState.RUNNER,
                )

        # 7. nothing fired -> hold (carry forward, high-water may have ticked up)
        return self._result(
            position, PositionAction.HOLD, reason="hold",
            exit_qty=0, exit_price=None, new_stop=position.current_stop,
            new_qty=position.qty_open, new_high=new_high, new_state=position.state,
        )

    def _result(
        self,
        position: Position,
        action: PositionAction,
        *,
        reason: str,
        exit_qty: int,
        exit_price: float | None,
        new_stop: float,
        new_qty: int,
        new_high: float,
        new_state: PositionState,
    ) -> ManageResult:
        result = ManageResult(
            run_id=position.run_id,
            evaluated_at_utc=utc_now_iso(),
            symbol=position.symbol,
            action=action,
            reason=reason,
            exit_qty=exit_qty,
            exit_price=exit_price,
            new_stop_loss=new_stop,
            new_qty_open=new_qty,
            new_high_water=new_high,
            new_state=new_state,
        )
        log.info("position_action", extra=result.to_dict())
        return result
