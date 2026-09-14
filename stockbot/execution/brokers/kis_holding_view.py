"""Paper broker-view inference (Phase 5D-2b-3).

The reconciler (5C-1) consumes a per-order :class:`BrokerOrderView`. But KIS 모의투자
exposes NO per-order broker state (live probe: daily-ccld output1 rows stay empty
even after a fill; 정정취소가능주문조회 is unavailable). The only broker TRUTH in
paper is POSITION-LEVEL: the balance holding (+ the daily-ccld output2 aggregate).

So this module INFERS a per-order BrokerOrderView from POSITION-LEVEL truth, and
deliberately does the minimum:

  BUY entry:  attributable = holding_qty(symbol) - external_qty(symbol)   # no cap
  SELL exit:  reduction    = qty_at_submit - (holding_qty - external_qty) # no cap
  status      = LIVE (0) / PARTIALLY_FILLED (0<f<Q) / FILLED (f>=Q)
  avg_price   = BUY: balance avg | SELL: caller-sourced sell price (see below)

It does NOT re-implement any safety reasoning — the existing classify() owns that.
By passing the RAW attributable (no clamp to order_qty) and a None price when the
price is unusable, every dangerous case is surfaced by classify() as a divergence:
over-attribution -> QTY_OVER_ORDER, a fill with no price -> PRICE_UNAVAILABLE,
fewer broker fills than local booked -> LOCAL_AHEAD_OF_BROKER. No fabrication here.

SCOPE (honest, fail-loud on the rest):
  * BUY entries: build_paper_entry_view — fill inferred from the balance HOLDING.
  * SELL exits: build_paper_exit_view — fill inferred from the balance REDUCTION
    against the position size at submit (qty_at_submit, supplied by the loop's order
    sidecar). The SELL execution PRICE cannot come from the balance row — a full exit
    DELETES the row, and a surviving partial row carries the PURCHASE avg, not the
    sell price. The caller MUST source the sell price from the daily-ccld output2
    aggregate / a fresh snapshot / the exit-trigger price and pass it in. A detected
    reduction with no usable price is passed through as avg_fill_price=None so
    classify() diverges PRICE_UNAVAILABLE (fail-closed halt) rather than fabricating a
    sell price (CRITICAL #2 from the b3 design review).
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
from collections.abc import Iterable, Mapping
from dataclasses import dataclass

from stockbot.execution.brokers.broker_order_view import BrokerOrderStatus, BrokerOrderView
from stockbot.execution.brokers.shadow_broker import Side
from stockbot.execution.order_state_machine import (
    TERMINAL_STATES,
    OrderRecord,
    OrderState,
)
from stockbot.shared.kis.order_records import Holding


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
    (route through build_paper_exit_view) or negative inputs (wiring bug).
    """
    if order.side is not Side.BUY:
        raise PaperBrokerViewError(
            f"build_paper_entry_view is BUY-only (order {order.order_id} is "
            f"{order.side.value}); route SELL exits through build_paper_exit_view"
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


@dataclass(frozen=True)
class ExitContext:
    """Per-SELL-order inputs the exit view needs but the balance cannot supply.

    ``qty_at_submit`` is the bot-attributable position size when the SELL was placed
    (the loop's order sidecar owns it — the balance alone cannot say how much of a
    reduction belongs to which order). ``fill_price`` is the SELL execution price the
    caller sourced from the daily-ccld output2 aggregate / a fresh snapshot / the exit
    trigger — NEVER the balance holding row (CRITICAL #2). ``None`` when the caller
    could not source a price; the resulting view then diverges PRICE_UNAVAILABLE.
    """

    qty_at_submit: int
    fill_price: float | None


def build_paper_exit_view(
    *,
    order: OrderRecord,
    qty_at_submit: int,
    current_holding_qty: int,
    fill_price: float | None,
    external_qty: int = 0,
) -> BrokerOrderView:
    """Infer a BrokerOrderView for ONE working SELL exit from the balance REDUCTION.

    The executed sell qty is the drop in the bot-attributable holding since the SELL
    was submitted:  reduction = qty_at_submit - (current_holding - external).  Honest
    attribution only; classify() owns the safety reasoning (over-reduction ->
    QTY_OVER_ORDER, a reduction we cannot price -> PRICE_UNAVAILABLE).

    The sell PRICE comes from ``fill_price`` (output2 / snapshot / exit-trigger), never
    the balance row — a full exit deletes the row and a surviving row holds the
    PURCHASE avg, not the sell price (CRITICAL #2). Raises on a non-SELL order, negative
    inputs, or a holding that GREW while the SELL was working (an anomaly we refuse to
    guess past).
    """
    if order.side is not Side.SELL:
        raise PaperBrokerViewError(
            f"build_paper_exit_view is SELL-only (order {order.order_id} is "
            f"{order.side.value}); route BUY entries through build_paper_entry_view"
        )
    if qty_at_submit < 0 or current_holding_qty < 0 or external_qty < 0:
        raise PaperBrokerViewError(
            f"negative qty (qty_at_submit={qty_at_submit}, "
            f"current_holding={current_holding_qty}, external={external_qty})"
        )

    attributable_now = max(0, current_holding_qty - external_qty)
    reduction = qty_at_submit - attributable_now
    if reduction < 0:
        # The bot holding GREW while a SELL was working (a manual buy, or a concurrent
        # opposite-side order the no-mix assumption forbids). The balance no longer
        # describes this sell — fail loud rather than fabricate a fill or a flat.
        raise PaperBrokerViewError(
            f"holding grew while SELL {order.order_id} working: qty_at_submit="
            f"{qty_at_submit} < attributable_now={attributable_now}"
        )

    if reduction == 0:
        status = BrokerOrderStatus.LIVE
    elif reduction >= order.order_qty:
        # >= (not ==): an over-reduction is passed through RAW so classify() flags
        # QTY_OVER_ORDER rather than being silently clamped away here.
        status = BrokerOrderStatus.FILLED
    else:
        status = BrokerOrderStatus.PARTIALLY_FILLED

    price = _usable_price(fill_price) if reduction > 0 else None
    return BrokerOrderView(
        order_id=order.order_id,
        symbol=order.symbol,
        side=Side.SELL,
        status=status,
        filled_qty=reduction,
        avg_fill_price=price,
    )


def build_paper_broker_views(
    orders: Iterable[OrderRecord],
    holdings: Iterable[Holding],
    external_symbols: Iterable[str],
    exit_context: Mapping[str, ExitContext] | None = None,
) -> dict[str, BrokerOrderView]:
    """Build the order_id -> BrokerOrderView map the reconciler's reconcile_all consumes.

    BUY orders are inferred from the balance HOLDING; SELL orders from the balance
    REDUCTION using the per-order ``exit_context`` (qty_at_submit + a sourced
    fill_price, supplied by the loop's order sidecar). Skips CREATED/terminal orders
    (reconciler handles those as benign). A working SELL with NO exit_context raises
    (fail-loud: a sell cannot be attributed from the balance without its baseline).
    External holdings are subtracted per symbol so a manual holding is never attributed
    to a bot order.
    """
    holding_qty = {h.symbol: h.qty for h in holdings}
    avg_price = {h.symbol: h.avg_price for h in holdings}
    external = set(external_symbols)
    exit_ctx = exit_context or {}

    views: dict[str, BrokerOrderView] = {}
    for o in orders:
        if o.state in TERMINAL_STATES or o.state is OrderState.CREATED:
            continue  # not at broker / sealed -> no view (reconciler: benign)
        ext_qty = holding_qty.get(o.symbol, 0) if o.symbol in external else 0
        if o.side is Side.SELL:
            ctx = exit_ctx.get(o.order_id)
            if ctx is None:
                raise PaperBrokerViewError(
                    f"working SELL {o.order_id} has no exit_context (qty_at_submit + "
                    f"fill_price); cannot attribute a sell from the balance without "
                    f"its baseline"
                )
            views[o.order_id] = build_paper_exit_view(
                order=o,
                qty_at_submit=ctx.qty_at_submit,
                current_holding_qty=holding_qty.get(o.symbol, 0),
                fill_price=ctx.fill_price,
                external_qty=ext_qty,
            )
        else:
            views[o.order_id] = build_paper_entry_view(
                order=o,
                holding_qty=holding_qty.get(o.symbol, 0),
                avg_price=avg_price.get(o.symbol),
                external_qty=ext_qty,
            )
    return views
