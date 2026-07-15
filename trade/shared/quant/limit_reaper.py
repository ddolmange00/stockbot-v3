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

CONSUMER (principle D — not dangling): engine/entry/tranche_plan.py's plan-reap helper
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
    "ReapParams",
    "ReapTrigger",
    "decide_plan_invalidation",
    "decide_stale_timeout",
    "decide_support_lost",
    "decide_volume_gone",
]


class ReapTrigger(StrEnum):
    """Why a resting limit is being reaped."""

    STALE_TIMEOUT = "stale_timeout"        # rested past its useful life, never filled
    PLAN_INVALIDATED = "plan_invalidated"  # price fell through the plan-level stop
    # S0D X-4 (research/03 E3 §5 표): 대기 주문이 상하는 두 트리거 추가.
    SUPPORT_LOST = "support_lost"          # price broke below the setup support (intraday approx)
    VOLUME_GONE = "volume_gone"            # setup rvol dried up (< floor) — breakout 동력 소실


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


@dataclass(frozen=True)
class ReapParams:
    """S0D X-4 reap thresholds (prior-first — env-exposed, shadow forward 조정).

    ``support_lost_buffer_pct``: how far BELOW the setup support the intraday price must fall to
    count as a support loss. prior 0.5% = invalidation.py's support_break_buffer_pct (whipsaw 가드
    동일 축·이원화 회피). ``rvol_floor``: setup rvol at/below which volume is "gone". prior 1.0 =
    research/03 E3 §5 표 (RVOL < 1.0 = 건조). Both validated finite (buffer [0,100), floor > 0) so a
    bad threshold fails loud rather than silently disabling the reap.
    """

    support_lost_buffer_pct: float = 0.5
    rvol_floor: float = 1.0
    # M-U7(prior-first): VOLUME_GONE·leg2 fill 에 exit-forecast 게이트.
    # True=기본 ON — 저거래 단독 reap 완화·EXIT lean 시 leg2 보류.
    # False=구거동(rvol 단독 reap·가격-only leg2).
    forecast_gated: bool = True

    def __post_init__(self) -> None:
        if not (math.isfinite(self.support_lost_buffer_pct)
                and 0.0 <= self.support_lost_buffer_pct < 100.0):
            raise ValueError(
                f"support_lost_buffer_pct must be in [0, 100), got {self.support_lost_buffer_pct!r}"
            )
        if not (math.isfinite(self.rvol_floor) and self.rvol_floor > 0.0):
            raise ValueError(f"rvol_floor must be finite > 0, got {self.rvol_floor!r}")
        if not isinstance(self.forecast_gated, bool):
            raise ValueError(
                f"forecast_gated must be bool, got {type(self.forecast_gated).__name__}"
            )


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


def decide_support_lost(
    *,
    support_level: float | None,
    reference_price: float | None,
    buffer_pct: float,
) -> ReapDecision:
    """S0D X-4: decide whether the setup's support has been LOST (=> reap the resting order).

    ``support_level`` is the level the setup's thesis rested on (support_zone_lo, or the
    plan/limit stop-derived level — the CALLER picks which). When the observed intraday price
    falls below ``support_level * (1 - buffer_pct/100)`` the entry thesis is broken and the
    pending order should be cancelled. This is an INTRADAY approximation (the trader has no
    confirmed close — same honest constraint as invalidation.py's ``*_intraday`` semantics); the
    close-confirmed variant is deferred to M-8 (귀속). ``detail`` carries ``(intraday_approx)`` so
    the reap log never claims a close-confirmed break.

    Honest-None / fail-open: a missing or non-finite/non-positive support level or price yields NO
    reap (a garbage feed must not fabricate a support-loss and cancel a live pullback order). The
    caller already gates data-staleness separately. ``buffer_pct`` in [0, 100): outside that range
    the threshold is meaningless (>=100 => threshold<=0 => never fires) so it fails loud, matching
    InvalidationParams' buffer contract — a bad buffer must not silently disable the reap.
    """
    if not (math.isfinite(buffer_pct) and 0.0 <= buffer_pct < 100.0):
        raise ValueError(f"buffer_pct must be in [0, 100), got {buffer_pct!r}")
    if support_level is None or not (math.isfinite(support_level) and support_level > 0.0):
        return _NO_REAP
    if reference_price is None or not (math.isfinite(reference_price) and reference_price > 0.0):
        return _NO_REAP
    threshold = support_level * (1.0 - buffer_pct / 100.0)
    if reference_price < threshold:
        return ReapDecision(
            should_reap=True,
            trigger=ReapTrigger.SUPPORT_LOST,
            detail=(
                f"price {reference_price:.2f} < {threshold:.2f} "
                f"(support {support_level:.2f}, buffer {buffer_pct}%) (intraday_approx)"
            ),
        )
    return _NO_REAP


def decide_volume_gone(
    *,
    rvol: float | None,
    rvol_floor: float,
) -> ReapDecision:
    """S0D X-4: decide whether the setup's volume has DRIED UP (=> reap the resting order).

    When the setup's live ``rvol`` falls below ``rvol_floor`` the breakout has lost its driving
    volume (research/03 E3 §5), so a still-pending entry limit should be cancelled rather than
    fill on a dead move. ``rvol_floor`` must be finite > 0 (a floor <= 0 could never fire — a
    silent disable, rejected fail-loud; mirrors InvalidationParams.rvol_collapse_ratio).

    Honest-None / fail-open: ``rvol`` None (no producer) or non-finite/negative => NO reap — a
    missing producer must not be read as "volume gone" and cancel a live order (the exact footgun
    invalidation.py's rvol_collapse guards against: None → SKIP, not INVALIDATED).
    """
    if not (math.isfinite(rvol_floor) and rvol_floor > 0.0):
        raise ValueError(f"rvol_floor must be finite > 0, got {rvol_floor!r}")
    if rvol is None or isinstance(rvol, bool) or not math.isfinite(rvol) or rvol < 0.0:
        return _NO_REAP
    if rvol < rvol_floor:
        return ReapDecision(
            should_reap=True,
            trigger=ReapTrigger.VOLUME_GONE,
            detail=f"rvol {rvol:.4g} < floor {rvol_floor:.4g}",
        )
    return _NO_REAP
