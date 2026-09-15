"""fill -> Position factory (PHASES.md hazards W1 + W2).

The loop sizes and decides on a *pre-fill* price, then the broker fills at a price that is almost
never equal to it (market slippage, or a pullback limit below the trigger). Two silent-corruption
hazards follow, both of which this factory closes at the single point where a Position is born:

  W1  per_share_risk (R) must be recomputed from the ACTUAL fill_price, never copied from
      decision.per_share_risk (which was entry_price - stop_loss at the pre-fill price). Every
      R-anchored target downstream -- TP = entry + k*R, trail = high_water - k*R -- is wrong if R
      is stale. Position.__post_init__ now hard-fails the stale-R copy, but we must hand it the
      correct R, not merely rely on the guard to crash.

  W2  a fill can land at or below the pre-computed stop (a pullback limit set below the trigger, or
      a market buy that slipped up while the stop stayed fixed). A Position born past its own stop
      is unmanageable -- it would trip Position.__post_init__ (initial_stop < entry_price) or be an
      instant stop-out. We reject it here as a typed no-trade outcome so the caller can go flat +
      alert rather than carry a broken position.

This is a pure function: it returns a result object, raises nothing, logs nothing. The loop owns
the side effects (going flat on a reject, alerting, logging). R-1: a PositionError from the
construction guard is caught and surfaced as a reject, never an uncaught crash.

NOTE for the Risk Reviewer (market-fill budget overrun): qty was sized on the pre-fill price, so a
market buy that slips UP widens R and makes risk_amount = qty * R exceed the sized budget by the
slippage fraction. That cannot be corrected after the fill (the shares are already held); only
pre-fill sizing on a slippage-adjusted price could prevent it. This factory keeps qty as filled and
fixes only the R-math consistency. Flagged, not silently absorbed.
"""
from __future__ import annotations

import math
from dataclasses import dataclass
from enum import StrEnum

from stockbot.execution.brokers.shadow_broker import PaperFill, Side
from stockbot.position.models import Position, PositionError, PositionState
from stockbot.shared.contracts.entry_decision_schema import EntryDecision


class PositionBuildReject(StrEnum):
    """Why a fill did not become a managed Position. All are no-trade (go flat), not retryable."""

    NOT_A_BUY_FILL = "not_a_buy_fill"          # programming error: factory is entry-only (BUY)
    MISSING_STOP_LOSS = "missing_stop_loss"    # decision carried no stop -> nothing to anchor R on
    NONFINITE_INPUT = "nonfinite_input"        # NaN/inf fill_price or stop -> cannot compute R
    STOP_AT_OR_ABOVE_FILL = "stop_at_or_above_fill"  # W2: born past its stop -> unmanageable
    CONSTRUCTION_ERROR = "construction_error"  # R-1: Position.__post_init__ rejected the inputs


@dataclass(frozen=True)
class PositionBuildResult:
    """ok -> position is set, reject is None. not ok -> position is None, reject + detail explain."""

    position: Position | None
    reject: PositionBuildReject | None
    detail: str

    @property
    def ok(self) -> bool:
        return self.position is not None


def _reject(reason: PositionBuildReject, detail: str) -> PositionBuildResult:
    return PositionBuildResult(position=None, reject=reason, detail=detail)


def build_position(fill: PaperFill, decision: EntryDecision) -> PositionBuildResult:
    """Construct the initial managed Position from an entry fill, recomputing R from the fill price.

    Returns a no-trade reject (never raises) for any input that cannot yield a sound long position.
    """
    if fill.side != Side.BUY:
        return _reject(PositionBuildReject.NOT_A_BUY_FILL, f"side={fill.side.value}")

    stop = decision.stop_loss
    if stop is None:
        return _reject(PositionBuildReject.MISSING_STOP_LOSS, "decision.stop_loss is None")

    fill_price = fill.fill_price
    if not (math.isfinite(fill_price) and math.isfinite(stop)):
        return _reject(
            PositionBuildReject.NONFINITE_INPUT, f"fill_price={fill_price!r} stop={stop!r}"
        )

    # W2: a fill at/below the pre-computed stop yields a position born past its own stop.
    if stop >= fill_price:
        return _reject(
            PositionBuildReject.STOP_AT_OR_ABOVE_FILL,
            f"stop {stop} >= fill {fill_price}: position would be born at/past its stop",
        )

    # W1: R is the distance from the ACTUAL fill to the stop, not the pre-fill decision.per_share_risk.
    per_share_risk = fill_price - stop

    # 진입 지평 스탬프(``STYLES``). 등록 셋업 → "SWING" · 미등록/부재 → None(honest·날조 금지).
    from stockbot.strategies.strategy_spec import resolve_horizon, resolve_strategy_id

    try:
        position = Position(
            run_id=fill.run_id,
            symbol=fill.symbol,
            entry_price=fill_price,
            initial_stop=stop,
            per_share_risk=per_share_risk,
            qty_initial=fill.qty,
            qty_open=fill.qty,
            current_stop=stop,
            high_water_price=fill_price,
            state=PositionState.INITIAL_RISK,
            strategy_id=decision.strategy_id,  # P1/P2(flow/13 S00): 전략별 관리 조인 키
            structure_lo=decision.structure_lo,  # S0D-D1: 선제 손절 기준 레벨(진입 동결)
            atr_at_entry=decision.atr_at_entry,  # M-2(alpha C2): Chandelier 트레일 앵커(shadow-live 파리티·finite>0/None)
            target_at_entry=decision.target_at_entry,  # T-2(alpha C2): target-앵커 TP1 구조 목표가(파리티)
            style_at_entry=(
                resolve_horizon(spec=resolve_strategy_id(decision.strategy_id))
                if decision.strategy_id else None
            ),
            orb_low=decision.orb_low,  # P-RS-day-b: 진입 ORB 동결
            orb_high=decision.orb_high,
        )
    except PositionError as exc:  # R-1: never let the construction guard crash the loop
        return _reject(PositionBuildReject.CONSTRUCTION_ERROR, str(exc))

    return PositionBuildResult(position=position, reject=None, detail="ok")
