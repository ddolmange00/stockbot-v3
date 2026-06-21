"""KIS order-record -> BrokerOrderView normalization (Phase 5D-2a, pure logic).

KIS does NOT report a single "order status" field. An order's fate is DERIVED
from the relation between ordered / filled / remaining quantities plus terminal
flags (cancel-confirmed, rejected, session-expired). This module owns that pure
derivation so the reconciler — above the 5C<->5D seam — receives a normalized
BrokerOrderStatus and never reasons about KIS quantity arithmetic.

Deliberate split (principle A, no fabrication):
  - 5D-2a (here): the qty/flags -> status derivation, exhaustively testable now.
  - 5D-2b (next): the raw KIS daily-ccld dict -> (order_qty, filled_qty, flags)
    extraction, whose field names will be LIVE-CONFIRMED by placing a real paper
    order and probing the actual row shape (same discipline used for quotes).
    Until then this module takes already-extracted, typed inputs.

Precedence rationale: a COMPLETE fill is terminal-good and wins over any flag (a
fully-filled order is FILLED even if a late cancel flag is also set). For a not-
fully-filled order the adverse terminal flags decide (rejected > cancelled >
expired), then partial, then still-working (LIVE). A partial-fill-then-cancel is
reported truthfully as CANCELLED with filled_qty>0 — the reconciler records the
fills and confirms the cancel from that.
"""
from __future__ import annotations

from engine.entry.execution.broker_order_view import BrokerOrderStatus, BrokerOrderView
from engine.entry.execution.paper_broker import Side


def derive_broker_status(
    *,
    order_qty: int,
    filled_qty: int,
    is_cancelled: bool = False,
    is_rejected: bool = False,
    is_expired: bool = False,
) -> BrokerOrderStatus:
    """Derive the normalized broker status from quantities + terminal flags.

    Raises ValueError on impossible inputs (negative qty, overfill) so a
    malformed broker record fails closed at the seam rather than producing a
    misleading status.
    """
    if order_qty < 0:
        raise ValueError(f"order_qty must be >= 0, got {order_qty}")
    if filled_qty < 0:
        raise ValueError(f"filled_qty must be >= 0, got {filled_qty}")
    if order_qty > 0 and filled_qty > order_qty:
        raise ValueError(
            f"filled_qty {filled_qty} exceeds order_qty {order_qty} (overfill)"
        )

    # Complete fill is terminal-good and outranks any flag.
    if order_qty > 0 and filled_qty >= order_qty:
        return BrokerOrderStatus.FILLED
    if is_rejected:
        return BrokerOrderStatus.REJECTED
    if is_cancelled:
        return BrokerOrderStatus.CANCELLED
    if is_expired:
        return BrokerOrderStatus.EXPIRED
    if filled_qty > 0:
        return BrokerOrderStatus.PARTIALLY_FILLED
    return BrokerOrderStatus.LIVE


def build_broker_view(
    *,
    order_id: str,
    symbol: str,
    side: Side,
    order_qty: int,
    filled_qty: int,
    avg_fill_price: float | None,
    is_cancelled: bool = False,
    is_rejected: bool = False,
    is_expired: bool = False,
) -> BrokerOrderView:
    """Assemble a BrokerOrderView from typed, already-extracted KIS order fields.

    The status is derived; the BrokerOrderView __post_init__ then enforces the
    seam invariants (FILLED requires filled_qty>=1, avg_fill_price finite>0 or
    None — never a fabricated price). avg_fill_price is passed through untouched:
    a reported fill with no usable price stays None and the reconciler flags
    PRICE_UNAVAILABLE rather than synthesizing a price.
    """
    status = derive_broker_status(
        order_qty=order_qty,
        filled_qty=filled_qty,
        is_cancelled=is_cancelled,
        is_rejected=is_rejected,
        is_expired=is_expired,
    )
    return BrokerOrderView(
        order_id=order_id,
        symbol=symbol,
        side=side,
        status=status,
        filled_qty=filled_qty,
        avg_fill_price=avg_fill_price,
    )
