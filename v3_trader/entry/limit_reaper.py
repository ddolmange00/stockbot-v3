"""Limit-order reap DECISION logic (P4 L3 substrate, pure / trade-inert).

WHY THIS EXISTS:
A resting LIMIT BUY (the L1/L2 pullback entry, EntryAction.ENTER_LIMIT_PULLBACK) sits on
the book until it fills, is cancelled, or the session ends. Two failure modes need a
"reap" (cancel) decision:

  1. STALE_TIMEOUT  — the limit has rested past its useful life (the pullback never came;
     the thesis window closed) and should be cancelled to free the slot / stop committing
     gross exposure to a dead idea.
  2. PLAN_INVALIDATED — the price has fallen THROUGH the plan-level stop (P6 tranche plan:
     the whole ladder is invalid), so every still-pending tranche LIMIT must be cancelled.

This module is the PURE decision half only. It answers "should this resting limit be
reaped, and why?" from times and prices. It does NOT call any broker cancel API, does NOT
touch order_loop, and does NOT know about KIS. The order-path WIRING (actually issuing the
cancel via kis_order_client.cancel + OSM request_cancel/confirm_cancel) is a separate,
attended/probe-gated slice — KIS resting-limit session lifetime is an unverified live probe
(PHASES.md L3 probe), so wiring a cancel cadence on an ASSUMED lifetime would violate 원칙 A.

CONSUMER (principle D — not dangling): v3_trader/entry/tranche_plan.py's plan-reap helper
imports BOTH decision functions here. STALE_TIMEOUT gates a single resting tranche; the
plan-invalidation gate fans out to all pending tranches of an invalidated TranchePlan.

A reap COOLDOWN is supported so that, once the order-path wiring exists, a failed cancel
attempt does not re-fire every tick (matches the kill-switch transition-dedup pattern).
"""
from __future__ import annotations

import math
from dataclasses import dataclass
from datetime import datetime
from enum import StrEnum

__all__ = [
    "ReapDecision",
    "ReapTrigger",
    "decide_plan_invalidation",
    "decide_stale_timeout",
]


class ReapTrigger(StrEnum):
    """Why a resting limit is being reaped."""

    STALE_TIMEOUT = "stale_timeout"        # rested past its useful life, never filled
    PLAN_INVALIDATED = "plan_invalidated"  # price fell through the plan-level stop


@dataclass(frozen=True)
class ReapDecision:
    """Outcome of a reap query. ``should_reap`` False => leave the order resting.

    ``trigger`` is the reason when should_reap is True, else None. ``detail`` is a short
    human/audit string (never None; "" when nothing notable).
    """

    should_reap: bool
    trigger: ReapTrigger | None
    detail: str

    def __post_init__(self) -> None:
        if self.should_reap and self.trigger is None:
            raise ValueError("ReapDecision.should_reap=True requires a trigger")
        if not self.should_reap and self.trigger is not None:
            raise ValueError("ReapDecision.should_reap=False must have trigger=None")


_NO_REAP = ReapDecision(should_reap=False, trigger=None, detail="")


def _require_aware(name: str, dt: datetime) -> None:
    """Reject naive datetimes up front.

    Mixing naive and aware datetimes raises TypeError on subtraction (the C1 expires_at
    incident: a naive ISO compared to an aware clock crashed the protective-SELL tick). A
    pure decision function makes tz-awareness an INPUT CONTRACT — the order-path caller is
    responsible for coercing persisted ISO strings to aware UTC before calling here.
    """
    if dt.tzinfo is None or dt.tzinfo.utcoffset(dt) is None:
        raise ValueError(f"{name} must be timezone-aware (got naive {dt!r})")


def decide_stale_timeout(
    *,
    submitted_at: datetime,
    now: datetime,
    timeout_sec: float,
    last_reap_at: datetime | None = None,
    cooldown_sec: float = 0.0,
) -> ReapDecision:
    """Decide whether a resting limit submitted at ``submitted_at`` is stale at ``now``.

    Reaps (STALE_TIMEOUT) once ``now - submitted_at`` exceeds ``timeout_sec``, UNLESS a prior
    reap attempt (``last_reap_at``) is still inside ``cooldown_sec`` — that suppresses a
    per-tick re-fire while a cancel is in flight (order-path wiring concern, pre-modelled
    here so the decision layer already carries the dedup contract).

    All datetimes must be tz-aware (input contract). ``timeout_sec`` must be finite >= 0;
    ``cooldown_sec`` finite >= 0. Negative/NaN are rejected fail-loud (a bad threshold must
    not silently disable reaping).
    """
    _require_aware("submitted_at", submitted_at)
    _require_aware("now", now)
    if not (math.isfinite(timeout_sec) and timeout_sec >= 0.0):
        raise ValueError(f"timeout_sec must be finite >= 0, got {timeout_sec!r}")
    if not (math.isfinite(cooldown_sec) and cooldown_sec >= 0.0):
        raise ValueError(f"cooldown_sec must be finite >= 0, got {cooldown_sec!r}")

    elapsed = (now - submitted_at).total_seconds()
    # A NEGATIVE elapsed means submitted_at is in the FUTURE relative to now — a timezone /
    # clock-skew bug, not a fresh order. Left unhandled it reads as "not stale yet" forever and
    # silently disables stale-reap cleanup (Codex MEDIUM). Fail loud so the bug surfaces rather
    # than quietly parking a resting LIMIT.
    if elapsed < 0.0:
        raise ValueError(
            f"submitted_at {submitted_at.isoformat()} is in the future relative to "
            f"now {now.isoformat()} (clock skew); refusing to evaluate staleness"
        )
    if elapsed < timeout_sec:
        return _NO_REAP  # not stale yet

    if last_reap_at is not None:
        _require_aware("last_reap_at", last_reap_at)
        since_reap = (now - last_reap_at).total_seconds()
        if since_reap < cooldown_sec:
            # A reap was attempted recently; do not re-fire until the cooldown elapses.
            return _NO_REAP

    return ReapDecision(
        should_reap=True,
        trigger=ReapTrigger.STALE_TIMEOUT,
        detail=f"rested {elapsed:.0f}s >= timeout {timeout_sec:.0f}s",
    )


def decide_plan_invalidation(*, plan_stop: float, reference_price: float) -> ReapDecision:
    """Decide whether a plan-level stop has been breached (=> reap all pending tranches).

    ``reference_price`` is the current/last price for the symbol. When it is at or below the
    shared ``plan_stop``, the whole ladder thesis is dead (price fell through the floor that
    every tranche's risk was measured against), so all still-pending tranche limits should be
    reaped. This is the PLAN_INVALIDATED gate that P6-3 (계획 무효화) fans out.

    Non-finite / non-positive inputs => no reap (honest: an unusable price must not
    fabricate an invalidation — that would cancel live ladders on a feed gap). The order-path
    caller already gates on data-stale separately; here we simply refuse to act on garbage.
    """
    if not (math.isfinite(plan_stop) and plan_stop > 0.0):
        return _NO_REAP
    if not (math.isfinite(reference_price) and reference_price > 0.0):
        return _NO_REAP
    if reference_price <= plan_stop:
        return ReapDecision(
            should_reap=True,
            trigger=ReapTrigger.PLAN_INVALIDATED,
            detail=f"price {reference_price:.2f} <= plan_stop {plan_stop:.2f}",
        )
    return _NO_REAP
