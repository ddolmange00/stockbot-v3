"""OrderStateMachine -- the authoritative lifecycle of a single broker order.

Phase 5B. This is the safety spine that 5C (ProtectiveOrderManager + Reconciler) and 5D
(KIS broker) drive events INTO. It has ZERO external dependencies: pure in-memory state +
transition validation + per-symbol locking + an optional persistence sink. No network, no
file I/O of its own (the sink, if supplied, owns persistence), so the whole machine is
deterministic and unit-testable without a broker.

Why a real state machine (V2 had none -- just PENDING/FILLED/REJECTED/CANCELLED flags +
external poll dicts, Code Mapper 2026-05-29): V2 was reactive (detect mismatches in a daily
batch, auto-heal or escalate). V3 is proactive and fail-closed -- every order carries an
explicit state, every transition is validated against a table, and a broker/local mismatch
moves the order to UNKNOWN (which blocks new entries) rather than being silently tolerated.

Design (principle H -- cases enumerated as a table, then applied):
  - A LEGALITY table maps each state -> the set of events allowed from it. Terminal states
    allow no events. This answers "is this broker message legal for this order right now?".
  - The resulting state is COMPUTED (not table-encoded) where it depends on context -- a FILL
    lands in PARTIALLY_FILLED or FILLED depending on cumulative qty; a cancel/replace REJECT
    returns the order to PARTIALLY_FILLED (if anything filled) or ACKNOWLEDGED.

Raise vs reject (mirrors position_factory's split):
  - An illegal (state, event) does NOT raise -- it returns a rejected TransitionResult. A
    spurious or out-of-order broker message must never crash the loop; the caller surfaces it
    and can escalate via mark_unknown (fail-closed).
  - A WIRING bug -- unknown order_id, duplicate registration, an overfill (cum > ordered),
    a resolve to an illegal target -- raises OrderStateError. These are programmer errors,
    not runtime broker conditions.

Locking: every transition for a given symbol is serialized by a per-symbol lock, so two
concurrent events on the same symbol (e.g. a fill poll racing a reconciler) can never
interleave a read-modify-write. Orders for different symbols proceed in parallel. The
persistence sink is invoked AFTER the lock is released (never hold a lock across I/O).
"""
from __future__ import annotations

import threading
from collections.abc import Callable
from dataclasses import dataclass, field, replace
from enum import StrEnum
from typing import Any

from stockbot.execution.brokers.shadow_broker import OrderType, Side
from stockbot.shared.utils.logging import get_logger
from stockbot.shared.utils.time_utils import utc_now_iso

log = get_logger(__name__)


class OrderState(StrEnum):
    CREATED = "created"                    # built locally, not yet submitted
    PENDING_SUBMIT = "pending_submit"      # submit request in flight to broker
    ACKNOWLEDGED = "acknowledged"          # broker accepted, resting, no fills yet
    PARTIALLY_FILLED = "partially_filled"  # some qty filled, remainder still working
    FILLED = "filled"                      # fully filled (terminal, success)
    PENDING_CANCEL = "pending_cancel"      # cancel request in flight
    CANCELLED = "cancelled"                # cancel confirmed (terminal)
    PENDING_REPLACE = "pending_replace"    # replace/modify request in flight
    REPLACED = "replaced"                  # replace confirmed; order resumes resting
    REJECTED = "rejected"                  # broker rejected the order (terminal)
    EXPIRED = "expired"                    # session/market expired the order (terminal)
    UNKNOWN = "unknown"                    # local/broker mismatch -> blocks new entries
    FAILED_SAFE_MODE = "failed_safe_mode"  # unrecoverable -> halt (terminal, failure)


class OrderEvent(StrEnum):
    SUBMIT = "submit"
    ACK = "ack"
    FILL = "fill"
    REJECT = "reject"
    REQUEST_CANCEL = "request_cancel"
    CONFIRM_CANCEL = "confirm_cancel"
    CANCEL_REJECTED = "cancel_rejected"
    REQUEST_REPLACE = "request_replace"
    CONFIRM_REPLACE = "confirm_replace"
    REPLACE_REJECTED = "replace_rejected"
    EXPIRE = "expire"
    MARK_UNKNOWN = "mark_unknown"
    RESOLVE = "resolve"
    FAIL_SAFE = "fail_safe"


# Terminal states accept no further events.
TERMINAL_STATES: frozenset[OrderState] = frozenset({
    OrderState.FILLED,
    OrderState.CANCELLED,
    OrderState.REJECTED,
    OrderState.EXPIRED,
    OrderState.FAILED_SAFE_MODE,
})

# States that block new entries (a fate-uncertain or halted order must freeze new risk).
BLOCKING_STATES: frozenset[OrderState] = frozenset({
    OrderState.UNKNOWN,
    OrderState.FAILED_SAFE_MODE,
})

# RESOLVE (out of UNKNOWN) may only land on a concrete, broker-confirmed fate.
_RESOLVABLE_TARGETS: frozenset[OrderState] = frozenset({
    OrderState.ACKNOWLEDGED,
    OrderState.PARTIALLY_FILLED,
    OrderState.FILLED,
    OrderState.CANCELLED,
    OrderState.REJECTED,
    OrderState.EXPIRED,
})

# FAIL_SAFE and MARK_UNKNOWN are reachable from every non-terminal state, so they are added
# to every row below programmatically rather than repeated by hand.
_BASE_ALLOWED: dict[OrderState, frozenset[OrderEvent]] = {
    OrderState.CREATED: frozenset({OrderEvent.SUBMIT}),
    OrderState.PENDING_SUBMIT: frozenset({
        OrderEvent.ACK, OrderEvent.REJECT, OrderEvent.FILL, OrderEvent.EXPIRE,
    }),
    OrderState.ACKNOWLEDGED: frozenset({
        OrderEvent.FILL, OrderEvent.REQUEST_CANCEL, OrderEvent.REQUEST_REPLACE,
        OrderEvent.EXPIRE,
    }),
    OrderState.PARTIALLY_FILLED: frozenset({
        OrderEvent.FILL, OrderEvent.REQUEST_CANCEL, OrderEvent.REQUEST_REPLACE,
        OrderEvent.EXPIRE,
    }),
    OrderState.PENDING_CANCEL: frozenset({
        OrderEvent.CONFIRM_CANCEL, OrderEvent.CANCEL_REJECTED, OrderEvent.FILL,
        OrderEvent.EXPIRE,
    }),
    OrderState.PENDING_REPLACE: frozenset({
        OrderEvent.CONFIRM_REPLACE, OrderEvent.REPLACE_REJECTED, OrderEvent.FILL,
        OrderEvent.EXPIRE,
    }),
    OrderState.REPLACED: frozenset({
        OrderEvent.FILL, OrderEvent.REQUEST_CANCEL, OrderEvent.REQUEST_REPLACE,
        OrderEvent.EXPIRE,
    }),
    OrderState.UNKNOWN: frozenset({OrderEvent.RESOLVE}),
}


def _allowed_events(state: OrderState) -> frozenset[OrderEvent]:
    """Events legal from ``state``. Terminal states allow nothing; every non-terminal,
    non-UNKNOWN state additionally allows MARK_UNKNOWN and FAIL_SAFE (always-available
    escape hatches). UNKNOWN allows RESOLVE + FAIL_SAFE but NOT MARK_UNKNOWN (already there).
    """
    if state in TERMINAL_STATES:
        return frozenset()
    base = _BASE_ALLOWED.get(state, frozenset())
    if state is OrderState.UNKNOWN:
        return base | {OrderEvent.FAIL_SAFE}
    return base | {OrderEvent.MARK_UNKNOWN, OrderEvent.FAIL_SAFE}


class OrderStateError(ValueError):
    """Raised on a wiring bug: unknown/duplicate order_id, overfill, illegal resolve target,
    or a transition called with missing required arguments. NOT raised for a merely illegal
    (state, event) -- that returns a rejected TransitionResult."""


@dataclass(frozen=True)
class OrderTransition:
    """One committed (or rejected) state change -- the audit unit persisted to the sink."""

    order_id: str
    symbol: str
    from_state: OrderState
    to_state: OrderState
    event: OrderEvent
    at_utc: str
    cum_filled_qty: int
    detail: str = ""
    fill_qty: int | None = None
    fill_price: float | None = None

    def to_dict(self) -> dict[str, Any]:
        return {
            "order_id": self.order_id,
            "symbol": self.symbol,
            "from_state": self.from_state.value,
            "to_state": self.to_state.value,
            "event": self.event.value,
            "at_utc": self.at_utc,
            "cum_filled_qty": self.cum_filled_qty,
            "detail": self.detail,
            "fill_qty": self.fill_qty,
            "fill_price": self.fill_price,
        }


@dataclass(frozen=True)
class OrderRecord:
    """Immutable snapshot of one order's lifecycle. The machine replaces it on every
    transition (never mutates in place), so a captured reference is a stable point-in-time
    view and the history tuple is an append-only audit trail."""

    order_id: str
    run_id: str
    symbol: str
    side: Side
    order_type: OrderType
    order_qty: int
    limit_price: float | None
    state: OrderState
    cum_filled_qty: int
    avg_fill_price: float | None
    created_at_utc: str
    updated_at_utc: str
    history: tuple[OrderTransition, ...] = field(default_factory=tuple)

    @property
    def is_terminal(self) -> bool:
        return self.state in TERMINAL_STATES

    @property
    def open_qty(self) -> int:
        return self.order_qty - self.cum_filled_qty


@dataclass(frozen=True)
class TransitionResult:
    """Outcome of an attempted transition. ``ok`` False means the event was illegal for the
    current state and the record is UNCHANGED; ``reason`` says why."""

    ok: bool
    record: OrderRecord
    transition: OrderTransition | None = None
    reason: str = ""


class OrderStateMachine:
    """Holds the authoritative state of every live order, keyed by order_id.

    Thread-safe per symbol: transitions on the same symbol are serialized; different symbols
    run in parallel. ``transition_sink`` (optional) receives ``transition.to_dict()`` after
    each COMMITTED transition, outside the lock -- wire it to an order_state_log writer.
    """

    def __init__(
        self, *, transition_sink: Callable[[dict[str, Any]], None] | None = None
    ) -> None:
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        self._orders: dict[str, OrderRecord] = {}
        self._sink = transition_sink
        self._registry_lock = threading.Lock()       # guards _orders + _symbol_locks maps
        self._symbol_locks: dict[str, threading.Lock] = {}

    # --------------------------- registration ---------------------------

    def register(
        self,
        *,
        order_id: str,
        run_id: str,
        symbol: str,
        side: Side,
        order_type: OrderType,
        order_qty: int,
        limit_price: float | None = None,
    ) -> OrderRecord:
        """Create a new order in CREATED. Raises on a duplicate order_id or non-positive qty."""
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        if order_qty < 1:
            raise OrderStateError(f"order_qty must be >= 1, got {order_qty}")
        if order_type is OrderType.LIMIT and limit_price is None:
            raise OrderStateError("LIMIT order requires a limit_price")
        now = utc_now_iso()
        with self._registry_lock:
            if order_id in self._orders:
                raise OrderStateError(f"duplicate order_id: {order_id!r}")
            record = OrderRecord(
                order_id=order_id, run_id=run_id, symbol=symbol, side=side,
                order_type=order_type, order_qty=order_qty, limit_price=limit_price,
                state=OrderState.CREATED, cum_filled_qty=0, avg_fill_price=None,
                created_at_utc=now, updated_at_utc=now,
            )
            self._orders[order_id] = record
            self._symbol_locks.setdefault(symbol, threading.Lock())
        log.info("order_registered", extra={
            "order_id": order_id, "symbol": symbol, "side": side.value,
            "order_type": order_type.value, "order_qty": order_qty,
        })
        return record

    # --------------------------- queries ---------------------------

    def get(self, order_id: str) -> OrderRecord | None:
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        with self._registry_lock:
            return self._orders.get(order_id)

    def orders_for_symbol(self, symbol: str) -> tuple[OrderRecord, ...]:
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        with self._registry_lock:
            return tuple(r for r in self._orders.values() if r.symbol == symbol)

    def all_orders(self) -> tuple[OrderRecord, ...]:
        """Consistent snapshot of every tracked order. Used by the reconciler (5C) to sweep the
        full local book against a broker poll. Read-only; takes the registry lock."""
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        with self._registry_lock:
            return tuple(self._orders.values())

    def symbols_blocking_new_orders(self) -> frozenset[str]:
        """Symbols with an order in a fate-uncertain or halted state (UNKNOWN / FAILED_SAFE).
        The ProtectiveOrderManager/Reconciler (5C) gates new entries on this set."""
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        with self._registry_lock:
            return frozenset(
                r.symbol for r in self._orders.values() if r.state in BLOCKING_STATES
            )

    # --------------------------- named transitions (the public contract) ---------------------------
    # Each method encodes the correct event + required arguments for one broker/reconciler
    # message, then delegates to the single validated _apply. This is the API 5C/5D call.

    def submit(self, order_id: str, *, detail: str = "") -> TransitionResult:
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        return self._apply(order_id, OrderEvent.SUBMIT, detail=detail)

    def acknowledge(self, order_id: str, *, detail: str = "") -> TransitionResult:
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        return self._apply(order_id, OrderEvent.ACK, detail=detail)

    def record_fill(
        self, order_id: str, *, fill_qty: int, fill_price: float, detail: str = ""
    ) -> TransitionResult:
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        if fill_qty < 1:
            raise OrderStateError(f"fill_qty must be >= 1, got {fill_qty}")
        if not (fill_price > 0):
            raise OrderStateError(f"fill_price must be > 0, got {fill_price!r}")
        return self._apply(
            order_id, OrderEvent.FILL, fill_qty=fill_qty, fill_price=fill_price, detail=detail
        )

    def reject(self, order_id: str, *, detail: str = "") -> TransitionResult:
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        return self._apply(order_id, OrderEvent.REJECT, detail=detail)

    def request_cancel(self, order_id: str, *, detail: str = "") -> TransitionResult:
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        return self._apply(order_id, OrderEvent.REQUEST_CANCEL, detail=detail)

    def confirm_cancel(self, order_id: str, *, detail: str = "") -> TransitionResult:
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        return self._apply(order_id, OrderEvent.CONFIRM_CANCEL, detail=detail)

    def cancel_rejected(self, order_id: str, *, detail: str = "") -> TransitionResult:
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        return self._apply(order_id, OrderEvent.CANCEL_REJECTED, detail=detail)

    def request_replace(self, order_id: str, *, detail: str = "") -> TransitionResult:
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        return self._apply(order_id, OrderEvent.REQUEST_REPLACE, detail=detail)

    def confirm_replace(self, order_id: str, *, detail: str = "") -> TransitionResult:
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        return self._apply(order_id, OrderEvent.CONFIRM_REPLACE, detail=detail)

    def replace_rejected(self, order_id: str, *, detail: str = "") -> TransitionResult:
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        return self._apply(order_id, OrderEvent.REPLACE_REJECTED, detail=detail)

    def expire(self, order_id: str, *, detail: str = "") -> TransitionResult:
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        return self._apply(order_id, OrderEvent.EXPIRE, detail=detail)

    def mark_unknown(self, order_id: str, *, detail: str = "") -> TransitionResult:
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        return self._apply(order_id, OrderEvent.MARK_UNKNOWN, detail=detail)

    def resolve_unknown(
        self, order_id: str, *, resolve_to: OrderState, detail: str = ""
    ) -> TransitionResult:
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        if resolve_to not in _RESOLVABLE_TARGETS:
            raise OrderStateError(
                f"resolve target must be one of {sorted(s.value for s in _RESOLVABLE_TARGETS)}, "
                f"got {resolve_to.value}"
            )
        return self._apply(order_id, OrderEvent.RESOLVE, resolve_to=resolve_to, detail=detail)

    def fail_safe(self, order_id: str, *, detail: str = "") -> TransitionResult:
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        return self._apply(order_id, OrderEvent.FAIL_SAFE, detail=detail)

    # --------------------------- the single validated transition ---------------------------

    def _apply(
        self,
        order_id: str,
        event: OrderEvent,
        *,
        fill_qty: int | None = None,
        fill_price: float | None = None,
        resolve_to: OrderState | None = None,
        detail: str = "",
    ) -> TransitionResult:
        symbol_lock = self._lock_for(order_id)
        committed: OrderTransition | None = None
        with symbol_lock:
            record = self.get(order_id)
            if record is None:
                raise OrderStateError(f"unknown order_id: {order_id!r}")

            if event not in _allowed_events(record.state):
                reason = f"illegal event {event.value} from state {record.state.value}"
                log.warning("order_transition_rejected", extra={
                    "order_id": order_id, "symbol": record.symbol,
                    "state": record.state.value, "event": event.value,
                })
                return TransitionResult(ok=False, record=record, reason=reason)

            new_state, new_cum, new_avg = self._next(record, event, fill_qty, fill_price, resolve_to)
            now = utc_now_iso()
            transition = OrderTransition(
                order_id=order_id, symbol=record.symbol, from_state=record.state,
                to_state=new_state, event=event, at_utc=now, cum_filled_qty=new_cum,
                detail=detail, fill_qty=fill_qty, fill_price=fill_price,
            )
            updated = replace(
                record, state=new_state, cum_filled_qty=new_cum, avg_fill_price=new_avg,
                updated_at_utc=now, history=(*record.history, transition),
            )
            with self._registry_lock:
                self._orders[order_id] = updated
            committed = transition

        log.info("order_transition", extra=committed.to_dict())
        if self._sink is not None:
            self._sink(committed.to_dict())
        return TransitionResult(ok=True, record=updated, transition=committed)

    def _next(
        self,
        record: OrderRecord,
        event: OrderEvent,
        fill_qty: int | None,
        fill_price: float | None,
        resolve_to: OrderState | None,
    ) -> tuple[OrderState, int, float | None]:
        """Compute (new_state, new_cum_filled_qty, new_avg_fill_price). Pure; the event is
        already validated as legal for record.state. Raises only on wiring bugs (overfill,
        a FILL missing qty/price, a RESOLVE missing target)."""
        cum, avg = record.cum_filled_qty, record.avg_fill_price

        if event is OrderEvent.SUBMIT:
            return OrderState.PENDING_SUBMIT, cum, avg
        if event is OrderEvent.ACK:
            return OrderState.ACKNOWLEDGED, cum, avg
        if event is OrderEvent.FILL:
            if fill_qty is None or fill_price is None:
                raise OrderStateError("FILL requires fill_qty and fill_price")
            new_cum = cum + fill_qty
            if new_cum > record.order_qty:
                # Overfill = broker/local divergence. Fail-closed: do NOT silently accept.
                raise OrderStateError(
                    f"overfill on {record.order_id}: cum {new_cum} > ordered "
                    f"{record.order_qty} (caller must mark_unknown instead)"
                )
            new_avg = self._vwap(cum, avg, fill_qty, fill_price)
            if new_cum == record.order_qty:
                # Fully filled -> terminal, regardless of any in-flight cancel/replace
                # (the request is now moot; a late confirm correctly hits a sealed FILLED).
                return OrderState.FILLED, new_cum, new_avg
            if record.state in (OrderState.PENDING_CANCEL, OrderState.PENDING_REPLACE):
                # A *partial* fill does NOT resolve the in-flight cancel/replace. Keep the
                # pending state so the broker's eventual CONFIRM_*/.*_REJECTED stays legal;
                # dropping to PARTIALLY_FILLED here would discard that context and make the
                # later confirmation an illegal event that is silently rejected (fail-open).
                return record.state, new_cum, new_avg
            return OrderState.PARTIALLY_FILLED, new_cum, new_avg
        if event is OrderEvent.REJECT:
            return OrderState.REJECTED, cum, avg
        if event is OrderEvent.REQUEST_CANCEL:
            return OrderState.PENDING_CANCEL, cum, avg
        if event is OrderEvent.CONFIRM_CANCEL:
            return OrderState.CANCELLED, cum, avg
        if event in (OrderEvent.CANCEL_REJECTED, OrderEvent.REPLACE_REJECTED):
            # The in-flight cancel/replace failed; the order is still live -> resume resting.
            resumed = OrderState.PARTIALLY_FILLED if cum > 0 else OrderState.ACKNOWLEDGED
            return resumed, cum, avg
        if event is OrderEvent.REQUEST_REPLACE:
            return OrderState.PENDING_REPLACE, cum, avg
        if event is OrderEvent.CONFIRM_REPLACE:
            return OrderState.REPLACED, cum, avg
        if event is OrderEvent.EXPIRE:
            return OrderState.EXPIRED, cum, avg
        if event is OrderEvent.MARK_UNKNOWN:
            return OrderState.UNKNOWN, cum, avg
        if event is OrderEvent.RESOLVE:
            if resolve_to is None:
                raise OrderStateError("RESOLVE requires resolve_to")
            return resolve_to, cum, avg
        if event is OrderEvent.FAIL_SAFE:
            return OrderState.FAILED_SAFE_MODE, cum, avg
        raise OrderStateError(f"unhandled event {event!r}")  # defensive; table keeps this dead

    @staticmethod
    def _vwap(
        cum: int, avg: float | None, fill_qty: int, fill_price: float
    ) -> float:
        """Volume-weighted average fill price across cumulative fills."""
        if avg is None or cum == 0:
            return fill_price
        return (avg * cum + fill_price * fill_qty) / (cum + fill_qty)

    def _lock_for(self, order_id: str) -> threading.Lock:
        with self._registry_lock:
            record = self._orders.get(order_id)
            if record is None:
                # Surface as a wiring bug under the registry lock's consistency, but raise
                # outside any symbol lock (we hold none yet).
                raise OrderStateError(f"unknown order_id: {order_id!r}")
            return self._symbol_locks[record.symbol]
