"""Paper broker-view inference (Phase 5D-2b-3).

The reconciler (5C-1) consumes a per-order :class:`BrokerOrderView`. But KIS 모의투자
exposes NO per-order broker state (live probe: daily-ccld output1 rows stay empty
even after a fill; 정정취소가능주문조회 is unavailable). The only broker TRUTH in
paper is POSITION-LEVEL: the balance holding (+ the daily-ccld output2 aggregate).

So this module INFERS a per-order BrokerOrderView for a working BUY entry from the
balance holding, and deliberately does the minimum:

  attributable = holding_qty(symbol) - external_qty(symbol)        # honest, no cap
  status       = LIVE (0) / PARTIALLY_FILLED (0<f<Q) / FILLED (f>=Q)
  avg_price    = balance avg when filled>0 and usable, else None

It does NOT re-implement any safety reasoning — the existing classify() owns that.
By passing the RAW attributable (no clamp to order_qty) and a None price when the
price is unusable, every dangerous case is surfaced by classify() as a divergence:
over-attribution -> QTY_OVER_ORDER, a fill with no price -> PRICE_UNAVAILABLE,
fewer broker fills than local booked -> LOCAL_AHEAD_OF_BROKER. No fabrication here.

SCOPE (honest, fail-loud on the rest):
  * BUY entries only. A working SELL needs the position size at submit time
    (orchestrator state) to attribute the reduction, so SELL/exit inference is
    deferred to b3 and raises here rather than guessing.
  * CREATED / terminal orders get NO view (reconciler treats local terminal/created
    + no-broker-record as benign).

PAPER LIMITATION (documented): paper cannot query working orders, so a submitted
BUY not yet reflected in the balance is reported LIVE (assumed still working) — we
LOSE per-order MISSING_AT_BROKER detection in paper. Prod restores it via the
pending-order inquiry. Mixed symbols (a bot order on a symbol ALSO held manually)
are prevented upstream by the b2-④ quarantine, so attribution here assumes no mix.
"""
from __future__ import annotations

import math
from collections.abc import Iterable

from v3_trader.execution.broker_order_view import BrokerOrderStatus, BrokerOrderView
from v3_trader.execution.kis_order_records import Holding
from v3_trader.execution.order_state_machine import (
    TERMINAL_STATES,
    OrderRecord,
    OrderState,
)
from v3_trader.execution.paper_broker import Side


class PaperBrokerViewError(Exception):
    """Raised when a view cannot be inferred safely in paper (fail-loud, never guess)."""


def _usable_price(value: float | None) -> float | None:
    if value is None or not math.isfinite(value) or value <= 0:
        return None
    return value


def build_paper_entry_view(
    *,
    order: OrderRecord,
    holding_qty: int,
    avg_price: float | None,
    external_qty: int = 0,
) -> BrokerOrderView:
    """Infer a BrokerOrderView for ONE working BUY entry from the balance holding.

    Honest attribution only; classify() does the safety reasoning. Raises on a SELL
    (b3 scope) or negative inputs (wiring bug).
    """
    if order.side is not Side.BUY:
        raise PaperBrokerViewError(
            f"paper SELL/exit view inference is b3 (order {order.order_id}); "
            f"needs the position size at submit time"
        )
    if holding_qty < 0 or external_qty < 0:
        raise PaperBrokerViewError(
            f"negative qty (holding={holding_qty}, external={external_qty})"
        )

    attributable = max(0, holding_qty - external_qty)

    if attributable == 0:
        status = BrokerOrderStatus.LIVE
    elif attributable >= order.order_qty:
        # >= (not ==): an over-attribution is passed through so classify() flags
        # QTY_OVER_ORDER rather than being silently clamped away here.
        status = BrokerOrderStatus.FILLED
    else:
        status = BrokerOrderStatus.PARTIALLY_FILLED

    price = _usable_price(avg_price) if attributable > 0 else None
    return BrokerOrderView(
        order_id=order.order_id,
        symbol=order.symbol,
        side=Side.BUY,
        status=status,
        filled_qty=attributable,
        avg_fill_price=price,
    )


def build_paper_broker_views(
    orders: Iterable[OrderRecord],
    holdings: Iterable[Holding],
    external_symbols: Iterable[str],
) -> dict[str, BrokerOrderView]:
    """Build the order_id -> BrokerOrderView map the reconciler's reconcile_all consumes.

    Produces a view for each WORKING (submitted, non-terminal) BUY order; skips
    CREATED/terminal orders (reconciler handles those as benign). Raises on a
    working SELL (b3). External holdings are subtracted per symbol so a manual
    holding is never attributed to a bot order.
    """
    holding_qty = {h.symbol: h.qty for h in holdings}
    avg_price = {h.symbol: h.avg_price for h in holdings}
    external = set(external_symbols)

    views: dict[str, BrokerOrderView] = {}
    for o in orders:
        if o.state in TERMINAL_STATES or o.state is OrderState.CREATED:
            continue  # not at broker / sealed -> no view (reconciler: benign)
        ext_qty = holding_qty.get(o.symbol, 0) if o.symbol in external else 0
        views[o.order_id] = build_paper_entry_view(
            order=o,
            holding_qty=holding_qty.get(o.symbol, 0),
            avg_price=avg_price.get(o.symbol),
            external_qty=ext_qty,
        )
    return views
