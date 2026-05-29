"""Stop-loss management -- the single home of the raise-only invariant.

Architecture rule (architecture.md "포지션 관리 원칙" #1-3): a long stop may only be
RAISED, never lowered. Loss-avoidance stop widening is categorically banned. Every stop
change in the position layer routes through `raise_only` so the invariant is enforced in
exactly one place and is trivially auditable.

`trail_stop` computes the runner trailing stop (high_water - trail_r * R) and then clamps
it through `raise_only`, so a falling high-water can never drag the stop down.
"""
from __future__ import annotations


def raise_only(current_stop: float, candidate_stop: float) -> float:
    """Return the new stop, never below the current one. The whole safety rule in one line."""
    return max(current_stop, candidate_stop)


def breakeven_stop(current_stop: float, entry_price: float) -> float:
    """Move the stop to breakeven (entry) at TP1 -- but only if that raises it."""
    return raise_only(current_stop, entry_price)


def trail_stop(current_stop: float, high_water: float, per_share_risk: float, trail_r: float) -> float:
    """Runner trailing stop: trail_r R below the high-water mark, raise-only clamped."""
    candidate = high_water - trail_r * per_share_risk
    return raise_only(current_stop, candidate)
