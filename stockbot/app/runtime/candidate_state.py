"""Derived runtime candidate-state reducer (skeleton §2 / §9 S-B1, spine §S1).

ONE place that maps a candidate's live evaluation → a single lifecycle state. This is a DERIVED,
read-only projection: it never decides whether/what to order. If the state is wrong, only the
stockbot/surface/dashboard/measurement is wrong — the order path computes its own gates independently (spine §S1).

NAMING (Codex CX-1): this state is ``runtime_candidate_state``, deliberately NOT ``thesis_state``.
The candidate FILE already carries a ``thesis_state`` field (WATCHING/READY/RETIRED) — that is the
scanner-private W2 multi-day *maturation* provenance, a different axis. Keeping the names distinct
avoids a second source of truth for "READY". The order path must never read either as an entry
authority; this reducer is consumed by observe/dashboard only.

The reducer takes plain booleans (already computed by the watcher/activation/invalidation layers)
so it stays pure and trivially testable — it introduces NO new thresholds and NO new behavior.
``_observe_decision`` (observe_loop) delegates to it, mapping the enum back to its existing human
strings byte-identically (proven by test), so this slice is behavior-invariant.
"""
from __future__ import annotations

from enum import StrEnum


class RuntimeCandidateState(StrEnum):
    """The pre-trade lifecycle state derivable from one observe/eval pass (spine §S1).

    Post-entry states (SUBMITTED/POSITION_OPEN) are NOT here: their truth is owned by the order
    ledger (position_store/open_buys/sidecar), joined into the dashboard view separately (skeleton
    §2.1). This reducer only covers what a read-only eval pass can know.
    """

    RETIRED = "RETIRED"                  # candidate expired — no longer actionable
    BLOCKED = "BLOCKED"                  # a hard gate (kill/blocked/external) refuses entry
    INVALIDATED = "INVALIDATED"          # precursors aligned BUT thesis broke → order loop vetoes
    ENTRY_ELIGIBLE = "ENTRY_ELIGIBLE"    # every precursor aligned; the order loop WOULD submit
    ARMED = "ARMED"                      # activated; watcher tracking the trigger (not firing yet)
    WATCHING = "WATCHING"                # precursors unmet; pure observation


def derive_runtime_candidate_state(
    *,
    gate_allowed: bool,
    would_trigger: bool,
    invalidated: bool,
    activated: bool,
    expired: bool = False,
) -> RuntimeCandidateState:
    """Map a candidate's evaluated facts → one lifecycle state. Pure, order-inert.

    Precedence (highest first) — the order matters, each guard assumes the ones above are false:

    1. ``expired``            → RETIRED        (don't act on an expired candidate, dominates all)
    2. ``not gate_allowed``   → BLOCKED        (a hard gate refuses entry)
    3. ``would_trigger`` ∧ ``invalidated`` → INVALIDATED  (ready, but thesis broke → vetoed)
    4. ``would_trigger``      → ENTRY_ELIGIBLE (the order loop would submit here)
    5. ``activated``          → ARMED          (precursors met; watching the trigger)
    6. else                   → WATCHING       (not yet activated)

    Notes on inputs (all already computed upstream, observe_loop EntryEvalRow):
    - ``would_trigger`` = activated ∧ triggering ∧ gate open (so it implies ``activated``).
    - ``invalidated`` only matters once ``would_trigger`` (an un-ready candidate isn't vetoed).
    """
    if expired:
        return RuntimeCandidateState.RETIRED
    if not gate_allowed:
        return RuntimeCandidateState.BLOCKED
    if would_trigger and invalidated:
        return RuntimeCandidateState.INVALIDATED
    if would_trigger:
        return RuntimeCandidateState.ENTRY_ELIGIBLE
    if activated:
        return RuntimeCandidateState.ARMED
    return RuntimeCandidateState.WATCHING
