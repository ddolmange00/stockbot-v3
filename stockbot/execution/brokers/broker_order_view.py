"""Broker-side order snapshot -- the Phase 5C<->5D reconciliation seam.

The KIS adapter (Phase 5D) queries the broker's order book / fill ledger and normalizes each
raw KIS response into a :class:`BrokerOrderView` with a :class:`BrokerOrderStatus`. The
:mod:`order_reconciler` consumes these views to keep the local :class:`OrderStateMachine`
(the operational cache) in step with the broker (the source of truth). This module has zero
external dependencies and never touches KIS -- the raw-code -> normalized-status mapping is
5D's job, on the broker side of this seam.

Why a normalized status enum (not raw KIS codes): the reconciler must reason about order fate
without knowing KIS specifics. 5D owns the (KIS_ENV-specific) translation table; everything
above this seam speaks the normalized vocabulary.
"""

from __future__ import annotations

import math
from dataclasses import dataclass
from enum import StrEnum
from typing import Any

from stockbot.execution.brokers.shadow_broker import Side


class BrokerOrderStatus(StrEnum):
    """Normalized broker-reported order fate. 5D maps raw KIS status codes onto these."""

    LIVE = "live"                      # accepted and working at the broker (resting)
    PARTIALLY_FILLED = "partially_filled"  # some qty filled, remainder still working
    FILLED = "filled"                  # fully filled
    CANCELLED = "cancelled"            # cancel confirmed at the broker
    REJECTED = "rejected"              # broker rejected the order
    EXPIRED = "expired"                # session/market expired the order
    UNKNOWN = "unknown"                # broker itself reports an indeterminate state


# Broker statuses that mean "this order will never change again" on the broker side.
BROKER_TERMINAL_STATUSES: frozenset[BrokerOrderStatus] = frozenset({
    BrokerOrderStatus.FILLED,
    BrokerOrderStatus.CANCELLED,
    BrokerOrderStatus.REJECTED,
    BrokerOrderStatus.EXPIRED,
})


@dataclass(frozen=True)
class BrokerOrderView:
    """One order as the broker currently reports it. Produced by the 5D KIS adapter; consumed
    by the reconciler. ``avg_fill_price`` is ``None`` when the broker reports no fills (or does
    not supply a price) -- the reconciler must NOT fabricate a price to "catch up" a fill.
    """

    order_id: str
    symbol: str
    side: Side
    status: BrokerOrderStatus
    filled_qty: int
    avg_fill_price: float | None

    def __post_init__(self) -> None:
        if not self.order_id:
            raise ValueError("BrokerOrderView requires a non-empty order_id")
        if not self.symbol:
            raise ValueError("BrokerOrderView requires a non-empty symbol")
        if self.filled_qty < 0:
            raise ValueError(f"filled_qty must be >= 0, got {self.filled_qty}")
        # A terminal-FILLED view with zero filled qty is internally contradictory; reject at the
        # seam so the reconciler never has to reason about a malformed broker report.
        if self.status is BrokerOrderStatus.FILLED and self.filled_qty < 1:
            raise ValueError("BrokerOrderStatus.FILLED requires filled_qty >= 1")
        if self.avg_fill_price is not None and (
            not math.isfinite(self.avg_fill_price) or self.avg_fill_price <= 0
        ):
            raise ValueError(f"avg_fill_price must be finite and > 0, got {self.avg_fill_price!r}")
        # A reported fill with no usable price is allowed (avg_fill_price=None) but flagged here
        # so callers know the reconciler will refuse to synthesize the missing price.

    @property
    def has_fills(self) -> bool:
        return self.filled_qty > 0

    def to_dict(self) -> dict[str, Any]:
        return {
            "order_id": self.order_id,
            "symbol": self.symbol,
            "side": self.side.value,
            "status": self.status.value,
            "filled_qty": self.filled_qty,
            "avg_fill_price": self.avg_fill_price,
        }
