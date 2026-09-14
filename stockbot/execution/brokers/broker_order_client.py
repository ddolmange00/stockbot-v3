"""BrokerOrderClient -- the structural typing seam for the ONLY state-changing broker path.

R5 typing slice (byte-identical): this Protocol lifts the four order-submitting methods that the
order loop depends on off the concrete :class:`KisOrderClient`, so the runtime can be typed against
a broker CONTRACT rather than one KIS implementation (a future LS/Toss adapter, or a test double,
satisfies the same shape). It introduces NO runtime behavior -- the concrete client is unchanged
and still constructed exactly as before; only the type annotation at the ``OrderRuntime`` seam
moves from ``KisOrderClient`` to this Protocol.

SAFETY CONTRACT any conforming adapter MUST honor (do not weaken these in an implementation):

  1. SUBMIT EXCEPTIONS ARE TWO TYPES.  A failed submit/cancel/replace raises EITHER ``KisApiError``
     OR ``KisAuthError``.  These are NOT in a subclass relationship (``KisAuthError`` does not
     inherit ``KisApiError``), so the loop's submit wrapper catches BOTH explicitly
     ``except (KisApiError, KisAuthError)``.  An adapter must not raise some third, uncaught
     exception type from these methods, or a durable-state-then-crash window opens.

  2. A RAISED EXCEPTION DOES NOT PROVE NON-ACCEPTANCE.  A transport error / malformed response can
     be raised AFTER the broker already accepted the order.  Therefore the caller MUST treat a
     submit exception as INDETERMINATE: mark the order UNKNOWN + BLOCKING in the OSM and let
     reconcile resolve it against broker truth -- never assume "still flat" (that risks a naked,
     unmanaged position).

  3. TRADING GATE IS UNCONDITIONAL.  A conforming client refuses to EXIST unless trading is
     enabled AND env=="prod" AND confirm_live (CONFIRM_LIVE_TRADING=YES_I_UNDERSTAND) — the three
     live gates (``OrderGateError`` at construction), and re-asserts that gate on EVERY
     submit/cancel/replace call.  The gate is a construction-time AND per-call invariant, not a
     one-shot check.

  4. TICK ROUNDING STAYS INSIDE THE CONCRETE ADAPTER.  KR 호가단위 rounding of LIMIT prices is a
     broker-specific concern owned by the concrete implementation; it is deliberately NOT lifted
     onto this Protocol (callers pass raw prices; the adapter aligns them to the valid grid).

  5. NO INTERNAL SUBMIT AUTO-RETRY (v3-safety 2026-07-06).  An adapter MUST NOT retry a submit
     internally on transport error/timeout -- a retry after an ambiguous failure can DOUBLE-ORDER.
     Ambiguity resolution belongs to the caller's OSM+reconcile path (item 2); the KIS adapter
     complies via ``retry_on_transport_error=False``.  A future adapter (LS/Toss/KIS-overseas)
     that quietly retries would satisfy this Protocol structurally while violating safety.

  6. ORDER IDS ARE BROKER-DURABLE, FAIL-CLOSED.  ``OrderAck`` fields must come verbatim from the
     broker response; if the durable order id is absent/malformed the adapter MUST raise (never
     fabricate/placeholder an id -- reconcile keys on it).  KIS adapter complies in ``_parse_ack``.

The method signatures below are verbatim copies of ``KisOrderClient``'s (keyword-only args, return
``OrderAck``); keeping them identical is what makes the annotation swap byte-identical.
"""

from __future__ import annotations

from typing import TYPE_CHECKING, Protocol

if TYPE_CHECKING:
    from stockbot.execution.brokers.kis_order_client import OrderAck
    from stockbot.execution.brokers.shadow_broker import OrderType


class BrokerOrderClient(Protocol):
    """Structural type of the state-changing broker order path (see module docstring for the
    safety contract). Intentionally NOT ``@runtime_checkable`` -- there is no ``isinstance`` check
    anywhere; the seam is a static typing contract only."""

    def submit_buy(
        self, symbol: str, qty: int, *,
        order_type: OrderType, limit_price: float | None = None,
    ) -> OrderAck: ...

    def submit_sell(
        self, symbol: str, qty: int, *,
        order_type: OrderType, limit_price: float | None = None,
    ) -> OrderAck: ...

    def cancel(self, order_id: str, org_no: str) -> OrderAck: ...

    def replace(
        self, order_id: str, org_no: str, *,
        order_type: OrderType, new_qty: int, new_price: float,
    ) -> OrderAck: ...


__all__ = ["BrokerOrderClient"]
