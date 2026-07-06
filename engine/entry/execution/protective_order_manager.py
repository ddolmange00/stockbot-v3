"""Protective-order watchdog -- guarantees open long inventory is covered by a live stop.

The single rule this module enforces: **a long position you hold must, at all times, be
covered by a live protective SELL order (a stop) at the broker.** An open long with no live
stop is an unbounded-loss exposure -- exactly the unattended-bot failure that wrecks accounts.

Why this is a separate, first-class guard (V2 post-mortem direction): detecting an order
mismatch (the reconciler's job) is not the same as detecting that *inventory is naked*. A
position can be perfectly in sync with the broker (the BUY filled, both agree) yet have no
stop attached -- the reconciler sees nothing wrong. This watchdog closes that gap.

Design (mirrors the reconciler split):
  * :func:`classify_protection` is PURE -- (intent + resolved order records) -> a finding. No
    OSM, no I/O, fully unit-testable.
  * :class:`ProtectiveOrderManager` is the stateful shell: it resolves each symbol's protective
    orders from the OSM, classifies, tracks which symbols must freeze new entries, and fans
    findings out to an audit sink and (for the dangerous cases) a critical-alert sink.

What counts as protection -- and what does NOT:
  * The loop tells us which order_ids it placed as protective stops (``protective_order_ids``).
    We do NOT guess a stop from a generic SELL: the OSM has no stop/take-profit distinction
    (no stop_price field, no order-purpose tag), so inferring "this SELL is the stop" would be
    a fabrication (principle A). A take-profit limit SELL above market protects nothing on the
    downside -- only the explicitly-registered protective id counts.
  * A protective order only counts while it is RESTING at the broker (ACKNOWLEDGED /
    PARTIALLY_FILLED remainder / REPLACED / PENDING_REPLACE). An in-flight submit counts as
    PENDING (not yet protecting). Anything cancelled/terminal/UNKNOWN/CREATED/PENDING_CANCEL
    protects nothing.

Fail-safe: a watchdog must never crash the loop. A protective id that is unknown to the OSM,
points at the wrong symbol, or is a BUY contributes ZERO coverage and is flagged -- it never
raises. The only hard error is a negative open_qty (a caller wiring bug).

Preconditions the live loop MUST uphold (not wired here -- see PHASES.md; Risk Reviewer 5C-2):
  1. Gate new-entry admission on ``reconciler.symbols_blocked() | protective_mgr.symbols_blocked()``
     -- never the protective set alone.
  2. Run the reconciler every broker poll. This is the backstop for a stop stuck in
     PENDING_SUBMIT that the broker never registered: the reconciler classifies that as
     MISSING_AT_BROKER -> DIVERGED, so a silently-dropped protective submit still halts the
     symbol even though this watchdog rates a PENDING_SUBMIT as a tolerable transient. (A
     dwell-bound escalation of long-stuck PROTECTION_PENDING is deferred defense-in-depth.)
  3. Source ``ProtectionIntent.open_qty`` from the SAME post-fill Position the reconciler
     validated -- this watchdog trusts the supplied open_qty (only a negative value raises).
  4. Re-size protective stops by CANCEL + re-submit as a fresh order (correct ``order_qty``),
     not an in-place qty modify: the OSM's ``order_qty`` is immutable from register, so
     ``open_qty`` is an exact coverage measure only when the resting order's order_qty equals
     the intended coverage.
Zero external deps.
"""

from __future__ import annotations

import logging
import threading
from collections.abc import Callable, Iterable
from dataclasses import dataclass
from enum import StrEnum
from typing import Any

from engine.entry.execution.order_state_machine import (
    OrderRecord,
    OrderState,
    OrderStateMachine,
)
from engine.entry.execution.paper_broker import Side

log = logging.getLogger(__name__)


# A protective SELL actively guards inventory only while it is resting at the broker, ready to
# trigger. PENDING_REPLACE still rests (the broker keeps the working order until the modify
# confirms); PENDING_CANCEL does NOT (it is on its way out).
PROTECTIVE_RESTING_STATES: frozenset[OrderState] = frozenset({
    OrderState.ACKNOWLEDGED,
    OrderState.PARTIALLY_FILLED,
    OrderState.REPLACED,
    OrderState.PENDING_REPLACE,
})
# In flight to the broker, not yet confirmed resting -> not protecting *yet*, but self-correcting
# on the next reconcile/poll, so it is a tolerable transient rather than a naked exposure.
PROTECTIVE_PENDING_STATES: frozenset[OrderState] = frozenset({
    OrderState.PENDING_SUBMIT,
})


class ProtectionStatus(StrEnum):
    NO_INVENTORY = "no_inventory"            # flat -> nothing to protect
    PROTECTED = "protected"                  # resting stop coverage >= open inventory
    PROTECTION_PENDING = "protection_pending"  # in-flight stop will cover the gap (transient)
    PARTIALLY_PROTECTED = "partially_protected"  # some shares resting-covered, some naked
    UNPROTECTED = "unprotected"              # no resting/in-flight coverage at all -> naked


class ProtectionCause(StrEnum):
    NONE = "none"
    IN_FLIGHT = "in_flight"                          # gap is covered by a PENDING_SUBMIT stop
    PROTECTIVE_ORDER_MISSING = "protective_order_missing"  # zero coverage on a held long
    PROTECTIVE_ORDER_PARTIAL = "protective_order_partial"  # coverage < open inventory


class RemedyAction(StrEnum):
    NONE = "none"
    BLOCK_NEW_ENTRIES = "block_new_entries"  # freeze new risk; existing stop(s) still being set
    EMERGENCY_EXIT = "emergency_exit"        # naked shares exist -> flatten the uncovered qty


# Statuses that must freeze new entries until protection is restored.
_BLOCKING_STATUSES: frozenset[ProtectionStatus] = frozenset({
    ProtectionStatus.PROTECTION_PENDING,
    ProtectionStatus.PARTIALLY_PROTECTED,
    ProtectionStatus.UNPROTECTED,
})


@dataclass(frozen=True)
class ProtectionIntent:
    """What the loop asserts for one symbol: how many long shares it believes it holds, and the
    order_ids it placed as that position's protective stop(s)."""

    symbol: str
    open_qty: int
    protective_order_ids: tuple[str, ...] = ()


@dataclass(frozen=True)
class ProtectionFinding:
    """Audit record + remedy for one symbol's protection check.

    ``exit_qty`` is the number of naked shares to flatten if the loop honors an EMERGENCY_EXIT
    (0 otherwise). ``bad_order_ids`` lists protective ids that resolved to nothing usable
    (unknown / wrong symbol / wrong side) -- a loop bookkeeping bug worth surfacing even when
    coverage from the remaining ids is sufficient."""

    symbol: str
    status: ProtectionStatus
    cause: ProtectionCause
    open_qty: int
    resting_qty: int
    pending_qty: int
    unprotected_qty: int
    remedy: RemedyAction
    exit_qty: int
    bad_order_ids: tuple[str, ...]
    detail: str

    @property
    def is_blocking(self) -> bool:
        return self.status in _BLOCKING_STATUSES

    @property
    def is_critical(self) -> bool:
        """Naked shares exist right now (not merely in-flight) -> critical alert."""
        return self.remedy is RemedyAction.EMERGENCY_EXIT

    def to_dict(self) -> dict[str, Any]:
        return {
            "symbol": self.symbol,
            "status": self.status.value,
            "cause": self.cause.value,
            "open_qty": self.open_qty,
            "resting_qty": self.resting_qty,
            "pending_qty": self.pending_qty,
            "unprotected_qty": self.unprotected_qty,
            "remedy": self.remedy.value,
            "exit_qty": self.exit_qty,
            "bad_order_ids": list(self.bad_order_ids),
            "detail": self.detail,
        }


def classify_protection(
    intent: ProtectionIntent,
    orders: dict[str, OrderRecord | None],
) -> ProtectionFinding:
    """Pure: decide a symbol's protection status from its open inventory and the resolved records
    of its declared protective orders.

    ``orders`` maps each id in ``intent.protective_order_ids`` to its OSM record (or None if the
    OSM does not know it). Raises ValueError only on a caller wiring bug (negative open_qty).
    """
    sym = intent.symbol
    open_inv = intent.open_qty
    if open_inv < 0:
        raise ValueError(f"open_qty must be >= 0, got {open_inv} for {sym!r}")

    resting = 0
    pending = 0
    bad: list[str] = []
    for oid in intent.protective_order_ids:
        rec = orders.get(oid)
        if rec is None:
            bad.append(oid)  # we think this protects us, but the OSM has no such order
            continue
        if rec.symbol != sym:
            bad.append(oid)  # an order for a different symbol cannot protect this one
            continue
        if rec.side is not Side.SELL:
            bad.append(oid)  # a BUY cannot protect a long
            continue
        if rec.state in PROTECTIVE_RESTING_STATES:
            resting += rec.open_qty
        elif rec.state in PROTECTIVE_PENDING_STATES:
            pending += rec.open_qty
        # else: terminal / cancelled / pending_cancel / created / unknown -> contributes nothing

    bad_t = tuple(bad)

    # ---- flat: nothing to protect ----
    if open_inv == 0:
        note = "flat" if resting == 0 and pending == 0 else (
            f"flat but {resting + pending} stale protective qty still live (should be cancelled)"
        )
        return ProtectionFinding(
            symbol=sym, status=ProtectionStatus.NO_INVENTORY, cause=ProtectionCause.NONE,
            open_qty=0, resting_qty=resting, pending_qty=pending, unprotected_qty=0,
            remedy=RemedyAction.NONE, exit_qty=0, bad_order_ids=bad_t, detail=note,
        )

    # ---- fully covered by resting stops ----
    if resting >= open_inv:
        detail = f"resting stop covers {resting} >= open {open_inv}"
        if bad_t:
            detail += f"; ignored {len(bad_t)} bad protective id(s)"
        return ProtectionFinding(
            symbol=sym, status=ProtectionStatus.PROTECTED, cause=ProtectionCause.NONE,
            open_qty=open_inv, resting_qty=resting, pending_qty=pending, unprotected_qty=0,
            remedy=RemedyAction.NONE, exit_qty=0, bad_order_ids=bad_t, detail=detail,
        )

    # resting < open: how many shares have neither a resting nor an in-flight stop?
    naked = open_inv - resting - pending

    # ---- gap fully covered by an in-flight (PENDING_SUBMIT) stop: tolerable transient ----
    if naked <= 0:
        return ProtectionFinding(
            symbol=sym, status=ProtectionStatus.PROTECTION_PENDING, cause=ProtectionCause.IN_FLIGHT,
            open_qty=open_inv, resting_qty=resting, pending_qty=pending, unprotected_qty=0,
            remedy=RemedyAction.BLOCK_NEW_ENTRIES, exit_qty=0, bad_order_ids=bad_t,
            detail=f"resting {resting} + in-flight {pending} covers open {open_inv}",
        )

    # ---- naked shares exist NOW -> flatten the uncovered qty + halt the symbol ----
    if resting > 0 or pending > 0:
        status = ProtectionStatus.PARTIALLY_PROTECTED
        cause = ProtectionCause.PROTECTIVE_ORDER_PARTIAL
        detail = f"only {resting} resting + {pending} in-flight vs open {open_inv}: {naked} naked"
    else:
        status = ProtectionStatus.UNPROTECTED
        cause = ProtectionCause.PROTECTIVE_ORDER_MISSING
        detail = f"no protective coverage for {open_inv} open shares"
    if bad_t:
        detail += f"; {len(bad_t)} declared protective id(s) unusable"
    return ProtectionFinding(
        symbol=sym, status=status, cause=cause, open_qty=open_inv, resting_qty=resting,
        pending_qty=pending, unprotected_qty=naked, remedy=RemedyAction.EMERGENCY_EXIT,
        exit_qty=naked, bad_order_ids=bad_t, detail=detail,
    )


@dataclass
class _BlockedEntry:
    symbol: str
    finding: ProtectionFinding


class ProtectiveOrderManager:
    """Stateful watchdog over the OSM. Each tick the loop hands it the open inventory + declared
    protective ids per symbol; it classifies, remembers which symbols are unprotected, and emits
    findings.

    ``finding_sink`` receives every finding (audit -> protective_order_log.jsonl). ``alert_sink``
    receives only the critical ones (naked inventory -> Telegram critical). Both are called
    OUTSIDE the lock so a slow/blocking sink cannot stall concurrent checks. The manager never
    places or cancels orders itself -- it returns a remedy and the loop acts (separation of
    detection from execution).
    """

    def __init__(
        self,
        osm: OrderStateMachine,
        *,
        finding_sink: Callable[[dict[str, Any]], None] | None = None,
        alert_sink: Callable[[dict[str, Any]], None] | None = None,
    ) -> None:
        self._osm = osm
        self._finding_sink = finding_sink
        self._alert_sink = alert_sink
        self._lock = threading.Lock()
        self._blocked: dict[str, _BlockedEntry] = {}  # symbol -> latest blocking finding

    def check_symbol(self, intent: ProtectionIntent) -> ProtectionFinding:
        """Classify one symbol and update the blocked set. Resolves protective ids from the OSM."""
        finding = self._classify(intent)
        with self._lock:
            self._update_blocked_locked(finding)
        self._emit(finding)
        return finding

    def check_all(self, intents: Iterable[ProtectionIntent]) -> tuple[ProtectionFinding, ...]:
        """Classify a FULL SNAPSHOT of the currently-open symbols (one intent per open symbol).

        SNAPSHOT CONTRACT: ``intents`` MUST be the COMPLETE set of open symbols for this poll — not
        a partial batch. Symbols currently in the blocked set but ABSENT from this snapshot are
        treated as no-longer-open (position closed / flattened) and EVICTED. Without that reconcile
        a symbol that has gone flat keeps freezing new entries forever (a stale block the loop can
        never clear, since only a fresh finding for that symbol pops it). ``check_symbol`` is the
        per-symbol incremental path and does NOT evict — only this snapshot call reconciles absences.
        Findings are computed and the blocked set is reconciled under a single lock so a concurrent
        ``symbols_blocked()`` poll cannot see a half-updated set; sinks fire afterward.
        """
        materialized = list(intents)
        findings = [self._classify(i) for i in materialized]
        present = {f.symbol for f in findings}
        with self._lock:
            for f in findings:
                self._update_blocked_locked(f)
            # Reconcile the snapshot: a blocked symbol missing from this poll is now flat -> drop it.
            for sym in [s for s in self._blocked if s not in present]:
                del self._blocked[sym]
        for f in findings:
            self._emit(f)
        return tuple(findings)

    def symbols_blocked(self) -> frozenset[str]:
        """Symbols with unprotected/partially/pending inventory -> the live loop must freeze new
        entries on these (in UNION with the reconciler's blocked set)."""
        with self._lock:
            return frozenset(self._blocked.keys())

    def blocking_findings(self) -> tuple[ProtectionFinding, ...]:
        """The findings currently halting symbols (for the dashboard / alerts)."""
        with self._lock:
            return tuple(e.finding for e in self._blocked.values())

    # ----------------------------- internal -----------------------------

    def _classify(self, intent: ProtectionIntent) -> ProtectionFinding:
        orders: dict[str, OrderRecord | None] = {
            oid: self._osm.get(oid) for oid in intent.protective_order_ids
        }
        return classify_protection(intent, orders)

    def _update_blocked_locked(self, finding: ProtectionFinding) -> None:
        if finding.is_blocking:
            self._blocked[finding.symbol] = _BlockedEntry(symbol=finding.symbol, finding=finding)
        else:
            self._blocked.pop(finding.symbol, None)

    def _emit(self, finding: ProtectionFinding) -> None:
        if self._finding_sink is not None:
            self._finding_sink(finding.to_dict())
        if finding.is_critical and self._alert_sink is not None:
            self._alert_sink(finding.to_dict())
        if finding.is_critical:
            log.error(
                "protective_order_missing",
                extra={
                    "symbol": finding.symbol, "protection_status": finding.status.value,
                    "naked_qty": finding.unprotected_qty, "open_qty": finding.open_qty,
                },
            )
