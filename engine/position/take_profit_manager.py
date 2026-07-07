"""Take-profit ladder -- pure target/quantity math for TP1 and TP2.

Targets are entry + k*R (R = per_share_risk). Scale-out quantity is a fraction of the
OPEN shares at the moment the level fires, floored to whole shares. A fraction that rounds
to zero shares means "nothing to scale here" (the caller holds) -- never a sub-1 order.
"""
from __future__ import annotations

import math


def tp_target(entry_price: float, per_share_risk: float, r_multiple: float) -> float:
    """Price at which a take-profit level fires: entry + r_multiple * R (long)."""
    return entry_price + r_multiple * per_share_risk


def tp1_target_price(
    entry_price: float,
    per_share_risk: float,
    tp1_r: float,
    *,
    anchor: str,
    target_at_entry: float | None,
) -> float:
    """T-2 (flow/13 S0D §3 T-2 · research/03 E2 §3-1/§3-4): the effective TP1 fire price.

    anchor=="r_multiple" (default) -> pure R ladder: entry + tp1_r * R (unchanged from the
    original behavior, byte-identical). anchor=="structure_target" -> min(entry + tp1_r * R,
    target_at_entry): the entry-frozen structure target (nearest resistance above entry) takes
    the profit earlier when it is CLOSER than the R target ("구조 target 1순위"); when the R
    target is closer, this is identical to r_multiple. Always <= the R target, so TP1 only ever
    fires the same or SOONER (conservative -- never widens TP1, never relaxes a stop/exit).

    Fallback (fail-open) to the pure R target when target_at_entry is None OR <= entry (a
    degenerate structure target: the entry fill may exceed the scan-time target, so the frozen
    value is not above entry -- using it would place TP1 at/below entry, defeating the ladder).
    A recognized anchor is guaranteed by ManageParams.__post_init__ (fail-loud on unknown)."""
    r_target = tp_target(entry_price, per_share_risk, tp1_r)
    if anchor == "structure_target" and target_at_entry is not None and target_at_entry > entry_price:
        return min(r_target, target_at_entry)
    return r_target


def scale_out_qty(qty_open: int, fraction: float) -> int:
    """Whole shares to sell at a TP level: floor(qty_open * fraction), >= 0.
    Caps at qty_open (a fraction >= 1.0 closes the lot)."""
    qty = math.floor(qty_open * fraction)
    return max(0, min(qty, qty_open))
