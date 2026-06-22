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


def scale_out_qty(qty_open: int, fraction: float) -> int:
    """Whole shares to sell at a TP level: floor(qty_open * fraction), >= 0.
    Caps at qty_open (a fraction >= 1.0 closes the lot)."""
    qty = math.floor(qty_open * fraction)
    return max(0, min(qty, qty_open))
