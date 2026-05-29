"""ActivationEngine — CONTEXT_ONLY → ACTIVATION_PENDING → ACTIVATED.

A loaded candidate starts as CONTEXT_ONLY (watch contract, no entry intent).
This engine evaluates each candidate's `activation_required` conditions against
a live condition snapshot and decides whether it is ACTIVATED (all required
conditions met) or still ACTIVATION_PENDING (waiting on conditions).

Design:
- Pure function — no live feed, no logging, no I/O. The caller supplies the
  snapshot and threads run_id/logging in the loop. This keeps activation logic
  fully unit-testable.
- A missing condition (not present in the snapshot) is treated as *pending*
  (data not yet confirmed), NOT as failed. Distinguishing pending from unmet
  lets the dashboard answer "why is this not activated yet?" precisely.

Not yet handled (future gates, tracked in PHASES.md Phase 3):
- regime_fingerprint comparison (schema field not yet added) — would gate
  activation when the market regime has flipped since the scan.
"""
from __future__ import annotations

from collections.abc import Mapping
from dataclasses import dataclass

from common.contracts.candidate_schema import CandidateItem

CONTEXT_ONLY = "CONTEXT_ONLY"
ACTIVATION_PENDING = "ACTIVATION_PENDING"
ACTIVATED = "ACTIVATED"

ACTIVATION_STATES = frozenset({CONTEXT_ONLY, ACTIVATION_PENDING, ACTIVATED})


@dataclass(frozen=True)
class ActivationResult:
    symbol: str
    state: str
    met: tuple[str, ...]
    unmet: tuple[str, ...]
    pending: tuple[str, ...]

    @property
    def is_activated(self) -> bool:
        return self.state == ACTIVATED


def evaluate_activation(
    candidate: CandidateItem,
    snapshot: Mapping[str, bool],
) -> ActivationResult:
    """Evaluate one candidate's activation_required against a condition snapshot.

    Args:
        candidate: The loaded candidate (carries activation_required).
        snapshot: condition_name -> bool. Presence means the condition was
            evaluated (True=met, False=not met); absence means not yet known.

    Returns:
        ActivationResult. state is ACTIVATED only when every required condition
        is present and True; otherwise ACTIVATION_PENDING. A candidate with no
        required conditions activates immediately.
    """
    required = candidate.activation_required
    if not required:
        return ActivationResult(
            symbol=candidate.symbol,
            state=ACTIVATED,
            met=(),
            unmet=(),
            pending=(),
        )

    met: list[str] = []
    unmet: list[str] = []
    pending: list[str] = []
    for cond in required:
        val = snapshot.get(cond)
        if val is True:
            met.append(cond)
        elif val is False:
            unmet.append(cond)
        else:
            pending.append(cond)

    state = ACTIVATED if not unmet and not pending else ACTIVATION_PENDING
    return ActivationResult(
        symbol=candidate.symbol,
        state=state,
        met=tuple(met),
        unmet=tuple(unmet),
        pending=tuple(pending),
    )


def evaluate_file(
    candidates: tuple[CandidateItem, ...],
    snapshots: Mapping[str, Mapping[str, bool]],
) -> list[ActivationResult]:
    """Evaluate every candidate. snapshots maps symbol -> condition snapshot.

    A symbol with no snapshot is evaluated against an empty snapshot, so all of
    its required conditions become pending (ACTIVATION_PENDING).
    """
    return [
        evaluate_activation(c, snapshots.get(c.symbol, {}))
        for c in candidates
    ]
