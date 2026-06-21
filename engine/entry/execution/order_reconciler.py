"""Order reconciler -- broker is the source of truth, the local state machine is a cache.

The reconciler compares each local :class:`OrderRecord` against the broker's report
(:class:`BrokerOrderView`) and does one of three things, classifying the *cause* every time:

  * **IN_SYNC**   -- local already matches broker; no action.
  * **CAUGHT_UP** -- broker is legitimately ahead; apply the legal OSM transition(s) to bring the
                     cache forward (this is the "local = 운영 캐시" contract).
  * **DIVERGED**  -- a genuine contradiction broker truth cannot legally explain; halt trading on
                     that symbol and surface the cause.

Why cause classification is first-class (V2 post-mortem): V2 detected mismatches only by late
polling and never recorded *why* local and broker disagreed, so an unmanaged/phantom position
could not be triaged (manual liquidation vs. auto go-flat vs. transient query gap). Every finding
here carries a :class:`MismatchCause` and is persisted via ``finding_sink`` ->
reconciliation_log.jsonl, and (for non-terminal locals) tagged into the OSM transition ``detail``
-> order_state_log.jsonl.

Critical safety property this module must honor: the OSM seals terminal states -- a FILLED /
CANCELLED / REJECTED / EXPIRED order accepts NO events, including MARK_UNKNOWN. So when a local
order we believe is terminal contradicts the broker, the reconciler cannot push that order to
UNKNOWN. It instead records the divergence in its OWN blocked set, so the symbol still freezes new
entries. ``symbols_blocked()`` is therefore the union of OSM's BLOCKING_STATES symbols and the
reconciler's own diverged symbols -- the live loop must gate new entries on this union, not on the
OSM set alone. Zero external dependencies (pure in-memory + the injected OSM).
"""

from __future__ import annotations

import logging
import threading
from collections.abc import Callable
from dataclasses import dataclass
from enum import StrEnum
from typing import Any

from engine.entry.execution.broker_order_view import BrokerOrderStatus, BrokerOrderView
from engine.entry.execution.order_state_machine import (
    TERMINAL_STATES,
    OrderRecord,
    OrderState,
    OrderStateMachine,
)

log = logging.getLogger(__name__)


# Local states from which each catch-up event is legal. These MIRROR the OSM legality table
# (_BASE_ALLOWED); the apply step below defensively re-checks each OSM call's result so any drift
# between this mirror and the OSM table fails closed (escalates to UNKNOWN) instead of silently.
_FILL_LEGAL: frozenset[OrderState] = frozenset({
    OrderState.PENDING_SUBMIT, OrderState.ACKNOWLEDGED, OrderState.PARTIALLY_FILLED,
    OrderState.PENDING_CANCEL, OrderState.PENDING_REPLACE, OrderState.REPLACED,
})
_EXPIRE_LEGAL: frozenset[OrderState] = _FILL_LEGAL  # identical set in the OSM table
_REJECT_LEGAL: frozenset[OrderState] = frozenset({OrderState.PENDING_SUBMIT})
_CONFIRM_CANCEL_LEGAL: frozenset[OrderState] = frozenset({OrderState.PENDING_CANCEL})


class ReconcileOutcome(StrEnum):
    IN_SYNC = "in_sync"
    CAUGHT_UP = "caught_up"   # legal catch-up transition(s) applied to the local cache
    DIVERGED = "diverged"     # contradiction -> halt this symbol


class MismatchCause(StrEnum):
    NONE = "none"                                  # IN_SYNC
    BROKER_AHEAD_FILL = "broker_ahead_fill"        # broker filled more than local knew (caught up)
    BROKER_TERMINAL = "broker_terminal"            # broker reached cancel/reject/expire (caught up)
    BROKER_FILLED = "broker_filled"                # broker fully filled (caught up)
    LOCAL_AHEAD_OF_BROKER = "local_ahead_of_broker"  # local cum > broker filled (phantom fills)
    QTY_OVER_ORDER = "qty_over_order"              # broker filled qty exceeds order_qty
    MISSING_AT_BROKER = "missing_at_broker"        # we think it is live; broker has no record
    ORPHAN_AT_BROKER = "orphan_at_broker"          # broker reports a live order we do not track
    STATUS_CONTRADICTION = "status_contradiction"  # states no legal transition can reconcile
    TERMINAL_CONTRADICTION = "terminal_contradiction"  # local terminal, broker disagrees (sealed)
    PRICE_UNAVAILABLE = "price_unavailable"        # broker reports a fill with no usable price
    BROKER_UNKNOWN = "broker_unknown"              # broker itself reports an indeterminate state
    AWAITING_RESOLUTION = "awaiting_resolution"    # local already UNKNOWN; needs manual resolve


class _ActionKind(StrEnum):
    RECORD_FILL = "record_fill"
    CONFIRM_CANCEL = "confirm_cancel"
    REJECT = "reject"
    EXPIRE = "expire"
    MARK_UNKNOWN = "mark_unknown"


@dataclass(frozen=True)
class _Action:
    """One OSM call expressed as data, so classification stays pure and testable."""

    kind: _ActionKind
    fill_qty: int | None = None
    fill_price: float | None = None


@dataclass(frozen=True)
class ReconcileFinding:
    """The audit record + plan for one reconciled order. ``actions`` is the ordered list of OSM
    calls the reconciler will (or did) apply; empty when nothing can or should be mutated."""

    order_id: str
    symbol: str
    outcome: ReconcileOutcome
    cause: MismatchCause
    local_state: OrderState | None       # None for an orphan (broker order we do not track)
    broker_status: BrokerOrderStatus | None  # None when the broker has no record (missing)
    local_cum: int
    broker_filled: int
    actions: tuple[_Action, ...]
    detail: str

    def to_dict(self) -> dict[str, Any]:
        return {
            "order_id": self.order_id,
            "symbol": self.symbol,
            "outcome": self.outcome.value,
            "cause": self.cause.value,
            "local_state": self.local_state.value if self.local_state else None,
            "broker_status": self.broker_status.value if self.broker_status else None,
            "local_cum": self.local_cum,
            "broker_filled": self.broker_filled,
            "actions": [a.kind.value for a in self.actions],
            "detail": self.detail,
        }


def _finding(
    *,
    order_id: str,
    symbol: str,
    outcome: ReconcileOutcome,
    cause: MismatchCause,
    local: OrderRecord | None,
    broker: BrokerOrderView | None,
    actions: tuple[_Action, ...] = (),
    detail: str,
) -> ReconcileFinding:
    return ReconcileFinding(
        order_id=order_id,
        symbol=symbol,
        outcome=outcome,
        cause=cause,
        local_state=local.state if local else None,
        broker_status=broker.status if broker else None,
        local_cum=local.cum_filled_qty if local else 0,
        broker_filled=broker.filled_qty if broker else 0,
        actions=actions,
        detail=detail,
    )


def _diverge(
    order_id: str,
    symbol: str,
    cause: MismatchCause,
    local: OrderRecord | None,
    broker: BrokerOrderView | None,
    detail: str,
) -> ReconcileFinding:
    """A contradiction. If the local order is non-terminal we can push it to UNKNOWN; if it is
    terminal (sealed) or absent, no OSM mutation is possible and the reconciler's own blocked set
    must carry the halt."""
    actions: tuple[_Action, ...] = ()
    if local is not None and local.state not in TERMINAL_STATES and local.state is not OrderState.UNKNOWN:
        actions = (_Action(_ActionKind.MARK_UNKNOWN),)
    return _finding(
        order_id=order_id, symbol=symbol, outcome=ReconcileOutcome.DIVERGED, cause=cause,
        local=local, broker=broker, actions=actions, detail=detail,
    )


def classify(local: OrderRecord | None, broker: BrokerOrderView | None) -> ReconcileFinding:
    """Pure: decide the outcome + cause + OSM action plan for one (local, broker) pair.

    Raises ValueError only on a wiring bug (both inputs None). Never mutates anything.
    """
    if local is None and broker is None:
        raise ValueError("classify requires at least one of local / broker")

    # ---- orphan: broker reports an order we never registered locally ----
    if local is None:
        assert broker is not None
        return _finding(
            order_id=broker.order_id, symbol=broker.symbol,
            outcome=ReconcileOutcome.DIVERGED, cause=MismatchCause.ORPHAN_AT_BROKER,
            local=None, broker=broker, actions=(),
            detail=f"broker reports untracked order in {broker.status.value}",
        )

    oid, sym = local.order_id, local.symbol

    # ---- missing: broker has no record of an order we hold locally ----
    if broker is None:
        if local.state in TERMINAL_STATES or local.state is OrderState.CREATED:
            # A completed order the broker no longer lists, or one we never submitted: benign.
            return _finding(
                order_id=oid, symbol=sym, outcome=ReconcileOutcome.IN_SYNC,
                cause=MismatchCause.NONE, local=local, broker=None,
                detail="no broker record; local terminal/created (benign)",
            )
        # We believe this order is live but the broker has no record of it: halt.
        return _diverge(
            oid, sym, MismatchCause.MISSING_AT_BROKER, local, None,
            f"local {local.state.value} but broker has no record",
        )

    # ---- both present ----
    L, Cl, Q = local.state, local.cum_filled_qty, local.order_qty
    B, Cb, P = broker.status, broker.filled_qty, broker.avg_fill_price

    # Already-UNKNOWN local stays blocked until an operator resolves it; the reconciler never
    # auto-resolves UNKNOWN (that safety stop is manual by design).
    if L is OrderState.UNKNOWN:
        return _finding(
            order_id=oid, symbol=sym, outcome=ReconcileOutcome.DIVERGED,
            cause=MismatchCause.AWAITING_RESOLUTION, local=local, broker=broker,
            detail=f"local UNKNOWN; broker {B.value} -- awaiting manual resolution",
        )

    # Phantom-inventory guards (the dangerous direction): broker shows FEWER fills than we booked,
    # or more fills than we ever ordered. Never try to "un-fill"; halt.
    if Cb > Q:
        return _diverge(oid, sym, MismatchCause.QTY_OVER_ORDER, local, broker,
                        f"broker filled {Cb} > ordered {Q}")
    if Cb < Cl:
        return _diverge(oid, sym, MismatchCause.LOCAL_AHEAD_OF_BROKER, local, broker,
                        f"local cum {Cl} > broker filled {Cb}")

    delta = Cb - Cl  # >= 0, and Cb <= Q

    # broker itself is unsure -> never catch up; halt.
    if B is BrokerOrderStatus.UNKNOWN:
        return _diverge(oid, sym, MismatchCause.BROKER_UNKNOWN, local, broker,
                        "broker reports UNKNOWN status")

    # A fill delta we would need to apply but cannot price honestly -> halt (no fabrication).
    def _needs_unpriced_fill() -> bool:
        return delta > 0 and (P is None)

    # ---- broker still working (LIVE / PARTIALLY_FILLED) ----
    if B in (BrokerOrderStatus.LIVE, BrokerOrderStatus.PARTIALLY_FILLED):
        if L in TERMINAL_STATES or L is OrderState.CREATED:
            return _diverge(oid, sym, MismatchCause.STATUS_CONTRADICTION, local, broker,
                            f"local {L.value} but broker still working ({B.value})")
        if delta == 0:
            return _finding(order_id=oid, symbol=sym, outcome=ReconcileOutcome.IN_SYNC,
                            cause=MismatchCause.NONE, local=local, broker=broker,
                            detail=f"both working, cum {Cl}")
        if _needs_unpriced_fill():
            return _diverge(oid, sym, MismatchCause.PRICE_UNAVAILABLE, local, broker,
                            f"broker shows +{delta} fill with no price")
        if L not in _FILL_LEGAL:
            return _diverge(oid, sym, MismatchCause.STATUS_CONTRADICTION, local, broker,
                            f"+{delta} fill not legal from {L.value}")
        return _finding(
            order_id=oid, symbol=sym, outcome=ReconcileOutcome.CAUGHT_UP,
            cause=MismatchCause.BROKER_AHEAD_FILL, local=local, broker=broker,
            actions=(_Action(_ActionKind.RECORD_FILL, fill_qty=delta, fill_price=P),),
            detail=f"caught up +{delta} fill @ {P}",
        )

    # ---- broker fully filled ----
    if B is BrokerOrderStatus.FILLED:
        if Cb != Q:
            return _diverge(oid, sym, MismatchCause.STATUS_CONTRADICTION, local, broker,
                            f"broker FILLED at {Cb} != ordered {Q}")
        if L is OrderState.FILLED:
            return _finding(order_id=oid, symbol=sym, outcome=ReconcileOutcome.IN_SYNC,
                            cause=MismatchCause.NONE, local=local, broker=broker,
                            detail=f"both filled {Q}")
        if L in TERMINAL_STATES:
            return _diverge(oid, sym, MismatchCause.TERMINAL_CONTRADICTION, local, broker,
                            f"local terminal {L.value} but broker FILLED {Q}")
        if L is OrderState.CREATED:
            return _diverge(oid, sym, MismatchCause.STATUS_CONTRADICTION, local, broker,
                            "local CREATED but broker FILLED")
        if _needs_unpriced_fill():
            return _diverge(oid, sym, MismatchCause.PRICE_UNAVAILABLE, local, broker,
                            f"broker FILLED needs +{delta} fill with no price")
        if L not in _FILL_LEGAL:
            return _diverge(oid, sym, MismatchCause.STATUS_CONTRADICTION, local, broker,
                            f"fill to FILLED not legal from {L.value}")
        return _finding(
            order_id=oid, symbol=sym, outcome=ReconcileOutcome.CAUGHT_UP,
            cause=MismatchCause.BROKER_FILLED, local=local, broker=broker,
            actions=(_Action(_ActionKind.RECORD_FILL, fill_qty=delta, fill_price=P),),
            detail=f"caught up to FILLED +{delta} @ {P}",
        )

    # ---- broker cancelled ----
    if B is BrokerOrderStatus.CANCELLED:
        if L is OrderState.CANCELLED:
            return _finding(order_id=oid, symbol=sym, outcome=ReconcileOutcome.IN_SYNC,
                            cause=MismatchCause.NONE, local=local, broker=broker,
                            detail="both cancelled")
        if L in TERMINAL_STATES:
            return _diverge(oid, sym, MismatchCause.TERMINAL_CONTRADICTION, local, broker,
                            f"local terminal {L.value} but broker CANCELLED")
        if Cb == Q:
            # Fully filled AND cancelled is contradictory -- a completed order cannot be cancelled.
            return _diverge(oid, sym, MismatchCause.STATUS_CONTRADICTION, local, broker,
                            "broker CANCELLED but filled_qty == order_qty")
        if L not in _CONFIRM_CANCEL_LEGAL:
            # Broker/exchange-initiated cancel we never requested (or we are mid-replace): a
            # surprise we cannot represent as a confirm -> surface it.
            return _diverge(oid, sym, MismatchCause.STATUS_CONTRADICTION, local, broker,
                            f"broker CANCELLED but local {L.value} (no cancel requested)")
        if _needs_unpriced_fill():
            return _diverge(oid, sym, MismatchCause.PRICE_UNAVAILABLE, local, broker,
                            f"cancel after +{delta} fill with no price")
        acts: list[_Action] = []
        if delta > 0:
            acts.append(_Action(_ActionKind.RECORD_FILL, fill_qty=delta, fill_price=P))
        acts.append(_Action(_ActionKind.CONFIRM_CANCEL))
        return _finding(
            order_id=oid, symbol=sym, outcome=ReconcileOutcome.CAUGHT_UP,
            cause=MismatchCause.BROKER_TERMINAL, local=local, broker=broker,
            actions=tuple(acts), detail=f"caught up to CANCELLED (filled {Cb})",
        )

    # ---- broker rejected ----
    if B is BrokerOrderStatus.REJECTED:
        if L is OrderState.REJECTED:
            return _finding(order_id=oid, symbol=sym, outcome=ReconcileOutcome.IN_SYNC,
                            cause=MismatchCause.NONE, local=local, broker=broker,
                            detail="both rejected")
        if L in TERMINAL_STATES:
            return _diverge(oid, sym, MismatchCause.TERMINAL_CONTRADICTION, local, broker,
                            f"local terminal {L.value} but broker REJECTED")
        if L not in _REJECT_LEGAL:
            return _diverge(oid, sym, MismatchCause.STATUS_CONTRADICTION, local, broker,
                            f"broker REJECTED but local {L.value}")
        return _finding(
            order_id=oid, symbol=sym, outcome=ReconcileOutcome.CAUGHT_UP,
            cause=MismatchCause.BROKER_TERMINAL, local=local, broker=broker,
            actions=(_Action(_ActionKind.REJECT),), detail="caught up to REJECTED",
        )

    # ---- broker expired ----
    if B is BrokerOrderStatus.EXPIRED:
        if L is OrderState.EXPIRED:
            return _finding(order_id=oid, symbol=sym, outcome=ReconcileOutcome.IN_SYNC,
                            cause=MismatchCause.NONE, local=local, broker=broker,
                            detail="both expired")
        if L in TERMINAL_STATES:
            return _diverge(oid, sym, MismatchCause.TERMINAL_CONTRADICTION, local, broker,
                            f"local terminal {L.value} but broker EXPIRED")
        if Cb == Q:
            return _diverge(oid, sym, MismatchCause.STATUS_CONTRADICTION, local, broker,
                            "broker EXPIRED but filled_qty == order_qty")
        if L not in _EXPIRE_LEGAL:
            return _diverge(oid, sym, MismatchCause.STATUS_CONTRADICTION, local, broker,
                            f"broker EXPIRED but local {L.value}")
        if _needs_unpriced_fill():
            return _diverge(oid, sym, MismatchCause.PRICE_UNAVAILABLE, local, broker,
                            f"expire after +{delta} fill with no price")
        acts2: list[_Action] = []
        if delta > 0:
            acts2.append(_Action(_ActionKind.RECORD_FILL, fill_qty=delta, fill_price=P))
        acts2.append(_Action(_ActionKind.EXPIRE))
        return _finding(
            order_id=oid, symbol=sym, outcome=ReconcileOutcome.CAUGHT_UP,
            cause=MismatchCause.BROKER_TERMINAL, local=local, broker=broker,
            actions=tuple(acts2), detail=f"caught up to EXPIRED (filled {Cb})",
        )

    # Defensive: BrokerOrderStatus is exhaustively handled above.
    raise ValueError(f"unhandled broker status {B!r}")  # pragma: no cover


@dataclass
class _BlockedEntry:
    symbol: str
    finding: ReconcileFinding


class Reconciler:
    """Applies broker truth to the local OSM and tracks symbols that must freeze new entries.

    ``finding_sink`` (optional) receives every finding's ``to_dict()`` -> wire it to a
    reconciliation_log.jsonl writer. The reconciler holds a lock so concurrent broker polls do not
    interleave their apply steps; the sink is called outside the lock.
    """

    def __init__(
        self,
        osm: OrderStateMachine,
        *,
        finding_sink: Callable[[dict[str, Any]], None] | None = None,
    ) -> None:
        self._osm = osm
        self._sink = finding_sink
        self._lock = threading.Lock()
        # order_id -> the diverged finding currently halting its symbol
        self._blocked: dict[str, _BlockedEntry] = {}

    def reconcile_order(
        self, order_id: str, broker_view: BrokerOrderView | None
    ) -> ReconcileFinding:
        """Reconcile a single local order against its broker report (or None if the broker has no
        record). Applies any catch-up/halt transitions and updates the blocked set."""
        with self._lock:
            local = self._osm.get(order_id)
            if local is None and broker_view is None:
                raise ValueError(f"reconcile_order: unknown order_id {order_id!r} and no broker view")
            finding = classify(local, broker_view)
            self._apply_locked(finding)
        if self._sink is not None:
            self._sink(finding.to_dict())
        return finding

    def reconcile_all(
        self, broker_views: dict[str, BrokerOrderView]
    ) -> tuple[ReconcileFinding, ...]:
        """Reconcile every locally tracked order against ``broker_views`` (missing -> None), then
        surface any orphan broker orders we do not track. One finding per order."""
        findings: list[ReconcileFinding] = []
        with self._lock:
            local_ids = {r.order_id for r in self._osm.all_orders()}
            for oid in sorted(local_ids):
                local = self._osm.get(oid)
                if local is None:  # pragma: no cover - registry is stable under our lock
                    continue
                finding = classify(local, broker_views.get(oid))
                self._apply_locked(finding)
                findings.append(finding)
            for oid in sorted(set(broker_views) - local_ids):
                finding = classify(None, broker_views[oid])
                self._apply_locked(finding)
                findings.append(finding)
        if self._sink is not None:
            for f in findings:
                self._sink(f.to_dict())
        return tuple(findings)

    def symbols_blocked(self) -> frozenset[str]:
        """Symbols that must freeze new entries: OSM's UNKNOWN/FAILED_SAFE symbols UNION the
        reconciler's own diverged symbols (which include terminal contradictions the OSM cannot
        represent). The live loop MUST gate new entries on this union."""
        osm_blocked = self._osm.symbols_blocking_new_orders()
        with self._lock:
            recon_blocked = frozenset(e.symbol for e in self._blocked.values())
        return osm_blocked | recon_blocked

    def blocking_findings(self) -> tuple[ReconcileFinding, ...]:
        """The diverged findings currently halting symbols (for the dashboard / alerts)."""
        with self._lock:
            return tuple(e.finding for e in self._blocked.values())

    # ----------------------------- internal -----------------------------

    def _apply_locked(self, finding: ReconcileFinding) -> None:
        """Execute the finding's action plan against the OSM and update the blocked set. Caller
        holds self._lock. Any catch-up action the OSM unexpectedly rejects (our legality mirror
        drifted) fails closed: escalate that order to UNKNOWN and record it as diverged."""
        oid = finding.order_id
        drifted = False
        for action in finding.actions:
            res = self._dispatch(oid, action)
            if res is not None and not res.ok:
                drifted = True
                log.error(
                    "reconcile_action_rejected",
                    extra={
                        "order_id": oid, "symbol": finding.symbol,
                        "reconcile_action": action.kind.value, "reason": res.reason,
                    },
                )
                break

        effective = finding
        if drifted:
            # Our planned catch-up was illegal at the OSM -> the cache is in a state we did not
            # expect. Fail closed: mark UNKNOWN if we still can, and treat as diverged.
            current = self._osm.get(oid)
            if current is not None and current.state not in TERMINAL_STATES \
                    and current.state is not OrderState.UNKNOWN:
                self._osm.mark_unknown(oid, detail="reconciler: action drift -> fail closed")
            effective = ReconcileFinding(
                order_id=finding.order_id, symbol=finding.symbol,
                outcome=ReconcileOutcome.DIVERGED, cause=MismatchCause.STATUS_CONTRADICTION,
                local_state=finding.local_state, broker_status=finding.broker_status,
                local_cum=finding.local_cum, broker_filled=finding.broker_filled,
                actions=finding.actions, detail=finding.detail + " | action drift",
            )

        if effective.outcome is ReconcileOutcome.DIVERGED:
            self._blocked[oid] = _BlockedEntry(symbol=effective.symbol, finding=effective)
        else:
            # IN_SYNC / CAUGHT_UP: this order is no longer a source of divergence.
            self._blocked.pop(oid, None)

    def _dispatch(self, order_id: str, action: _Action):  # type: ignore[no-untyped-def]
        osm = self._osm
        detail = f"reconciler: {action.kind.value}"
        if action.kind is _ActionKind.RECORD_FILL:
            assert action.fill_qty is not None and action.fill_price is not None
            return osm.record_fill(
                order_id, fill_qty=action.fill_qty, fill_price=action.fill_price, detail=detail
            )
        if action.kind is _ActionKind.CONFIRM_CANCEL:
            return osm.confirm_cancel(order_id, detail=detail)
        if action.kind is _ActionKind.REJECT:
            return osm.reject(order_id, detail=detail)
        if action.kind is _ActionKind.EXPIRE:
            return osm.expire(order_id, detail=detail)
        if action.kind is _ActionKind.MARK_UNKNOWN:
            return osm.mark_unknown(order_id, detail=detail)
        raise ValueError(f"unhandled action {action.kind!r}")  # pragma: no cover
