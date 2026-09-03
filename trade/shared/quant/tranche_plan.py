"""TranchePlan — planned 1·2·3차 scale-in entry (P6, pure / trade-inert).

WHY THIS EXISTS (대표님 비전): a scale-in entry must be PLANNED in full BEFORE the first
fill — the 1st/2nd/3rd tranche prices, quantities, and the single shared stop are all fixed
up front — so the position can never be grown by emotional 물타기 (averaging down to rescue a
loser). This module is the pure model + planner + invalidation logic. It does NOT submit
orders, does NOT touch order_loop, and carries NO family_scores (랭킹·진입 활성화 무영향,
원칙 G). The order-path WIRING (actually submitting the tranche LIMITs, recording fills,
cancelling on invalidation) is a separate attended-gated slice; here we build
the substrate the dashboard can OBSERVE (예상 분할 라인) and that order-path will later consume.

ANTI-MARTINGALE — the core structural guarantee (architecture.md 포지션 규칙 4 "손실 중
물타기 금지"; design catalog 근원① 10건):

  Tranche prices DESCEND (a support ladder: buy lower on a pullback) AND quantities are
  NON-INCREASING (q1 >= q2 >= q3). A lower-priced tranche therefore never carries MORE shares
  than a higher one — the "average down with ever-bigger size to lower the breakeven" path is
  absent by CONSTRUCTION (the __post_init__ invariant rejects it; the planner cannot emit it).

TOTAL RISK = 1R (fixed up front): every tranche shares ONE plan-level stop, and the sum of
per-tranche risk (qty_i * (price_i - plan_stop)) is bounded by a single risk budget. You do
NOT size tranche 1 alone and then "add more" — the budget is committed across the whole ladder
at plan time (design catalog 근원: 예약 자본 회계 + 총리스크 사전 고정).

PLAN INVALIDATION (P6-3, consumes limit_reaper): when price falls THROUGH plan_stop, every
still-pending tranche is reaped. ``plan_reap_targets`` below imports limit_reaper's BOTH
decision functions (PLAN_INVALIDATED fan-out + per-tranche STALE_TIMEOUT) — this is the
principle-D consumer that keeps limit_reaper from being dead code.
"""
from __future__ import annotations

import math
from collections.abc import Mapping, Sequence
from dataclasses import dataclass
from datetime import datetime
from enum import StrEnum
from itertools import pairwise
from typing import Any

from trade.shared.quant.limit_reaper import (
    ReapDecision,
    decide_plan_invalidation,
    decide_stale_timeout,
)

__all__ = [
    "MAX_TRANCHES",
    "LadderSizing",
    "SizingBinding",
    "TrancheLeg",
    "TranchePlan",
    "TranchePlanError",
    "TrancheStatus",
    "TrancheTrigger",
    "build_tranche_plan",
    "plan_reap_targets",
    "solve_ladder_base",
]

# A planned ladder is capped at 3 (대표님: 1·2·3차). More legs spread the budget so thin each
# tranche risks rounding to zero shares; 3 is the design ceiling.
MAX_TRANCHES = 3


def _strict_int(value: Any, field_name: str) -> int:
    """Parse an integer field from untrusted dict data WITHOUT silent truncation.

    ``int(2.9)`` would quietly become 2 and ``int(True)`` become 1 — a corrupt/hand-edited
    persisted tranche must fail loud, not load a silently-altered qty/id (Codex 보강). Accepts a
    real int (not bool) or an integral float (2.0); rejects fractional floats and bools.
    """
    if isinstance(value, bool):
        raise TranchePlanError(f"{field_name} must be an integer, got bool {value!r}")
    if isinstance(value, int):
        return value
    if isinstance(value, float) and value.is_integer():
        return int(value)
    raise TranchePlanError(f"{field_name} must be an integer, got {value!r}")


class TranchePlanError(ValueError):
    """Raised when a TranchePlan/TrancheLeg violates a construction invariant (fail-loud)."""


class TrancheTrigger(StrEnum):
    """How a tranche enters. The first (highest) tranche may fire immediately; the lower
    tranches rest as LIMITs waiting for the pullback (L1/L2 PULLBACK_LIMIT semantics)."""

    IMMEDIATE = "immediate"
    PULLBACK_LIMIT = "pullback_limit"


class TrancheStatus(StrEnum):
    """Lifecycle of a single tranche. PENDING/FILLED/CANCELLED are the order-path states a
    later slice will drive; the model carries the enum so observation/persistence is ready."""

    PENDING = "pending"      # not yet filled (resting LIMIT or not-yet-armed)
    FILLED = "filled"        # fully filled
    CANCELLED = "cancelled"  # reaped / cancelled, will not fill


@dataclass(frozen=True)
class TrancheLeg:
    """One rung of the scale-in ladder. Immutable; status transitions produce a new leg."""

    tranche_id: int          # 1-based ladder index (1 = first/highest price)
    trigger_price: float     # the price this tranche enters at (limit_price for a LIMIT)
    qty: int                 # shares for this tranche (>= 1)
    trigger: TrancheTrigger
    status: TrancheStatus = TrancheStatus.PENDING

    def __post_init__(self) -> None:
        if not (isinstance(self.tranche_id, int) and not isinstance(self.tranche_id, bool)
                and self.tranche_id >= 1):
            raise TranchePlanError(f"tranche_id must be int >= 1, got {self.tranche_id!r}")
        if not (math.isfinite(self.trigger_price) and self.trigger_price > 0.0):
            raise TranchePlanError(
                f"trigger_price must be finite > 0, got {self.trigger_price!r}"
            )
        if not (isinstance(self.qty, int) and not isinstance(self.qty, bool) and self.qty >= 1):
            raise TranchePlanError(f"qty must be int >= 1, got {self.qty!r}")
        # The enum FIELDS must be real enum members, not bare strings. A string "pending" would
        # pass dataclass typing but fail the identity comparison in pending_legs() (`is
        # TrancheStatus.PENDING`), silently excluding the leg from the plan-invalidation reap
        # fan-out (Codex MEDIUM). Fail loud at construction so a reap can never be skipped.
        if not isinstance(self.trigger, TrancheTrigger):
            raise TranchePlanError(f"trigger must be a TrancheTrigger, got {self.trigger!r}")
        if not isinstance(self.status, TrancheStatus):
            raise TranchePlanError(f"status must be a TrancheStatus, got {self.status!r}")

    def per_share_risk(self, plan_stop: float) -> float:
        return self.trigger_price - plan_stop

    def risk_krw(self, plan_stop: float) -> float:
        return self.qty * self.per_share_risk(plan_stop)

    def notional_krw(self) -> float:
        return self.qty * self.trigger_price

    def with_status(self, status: TrancheStatus) -> TrancheLeg:
        return TrancheLeg(
            tranche_id=self.tranche_id,
            trigger_price=self.trigger_price,
            qty=self.qty,
            trigger=self.trigger,
            status=status,
        )

    def to_dict(self) -> dict[str, Any]:
        return {
            "tranche_id": self.tranche_id,
            "trigger_price": self.trigger_price,
            "qty": self.qty,
            "trigger": self.trigger.value,
            "status": self.status.value,
        }

    @classmethod
    def from_dict(cls, d: Mapping[str, Any]) -> TrancheLeg:
        try:
            return cls(
                tranche_id=_strict_int(d["tranche_id"], "tranche_id"),
                trigger_price=float(d["trigger_price"]),
                qty=_strict_int(d["qty"], "qty"),
                trigger=TrancheTrigger(str(d["trigger"])),
                status=TrancheStatus(str(d.get("status", TrancheStatus.PENDING.value))),
            )
        except (KeyError, TypeError, ValueError) as exc:
            raise TranchePlanError(f"corrupt TrancheLeg: {exc}") from exc


@dataclass(frozen=True)
class TranchePlan:
    """A fully-planned scale-in ladder. plan_id is the durable key (NOT symbol — a symbol may
    in principle host one plan at a time, but the ledger key must be plan_id + tranche_id so the
    2nd/3rd tranche of the same symbol are not collapsed; Codex P6 누락 #1).
    """

    plan_id: str
    symbol: str
    legs: tuple[TrancheLeg, ...]
    plan_stop: float               # single shared stop, below every tranche price
    account_equity_at_plan: float  # equity snapshot the 1R budget was sized against (audit)
    created_at_utc: str

    def __post_init__(self) -> None:
        if not self.plan_id.strip():
            raise TranchePlanError("plan_id must be non-empty")
        if not self.symbol.strip():
            raise TranchePlanError("symbol must be non-empty")
        if not self.created_at_utc.strip():
            raise TranchePlanError("created_at_utc must be non-empty")
        if not (1 <= len(self.legs) <= MAX_TRANCHES):
            raise TranchePlanError(
                f"legs must be 1..{MAX_TRANCHES}, got {len(self.legs)}"
            )
        if not (math.isfinite(self.plan_stop) and self.plan_stop > 0.0):
            raise TranchePlanError(f"plan_stop must be finite > 0, got {self.plan_stop!r}")
        if not (math.isfinite(self.account_equity_at_plan)
                and self.account_equity_at_plan > 0.0):
            raise TranchePlanError(
                f"account_equity_at_plan must be finite > 0, got {self.account_equity_at_plan!r}"
            )

        ids = [leg.tranche_id for leg in self.legs]
        if ids != list(range(1, len(self.legs) + 1)):
            raise TranchePlanError(f"tranche_id must be 1..N ascending distinct, got {ids}")

        prices = [leg.trigger_price for leg in self.legs]
        # Strictly DESCENDING prices: a support ladder buys progressively lower.
        for a, b in pairwise(prices):
            if not (a > b):
                raise TranchePlanError(
                    f"trigger_price must strictly descend (ladder down), got {prices}"
                )
        # plan_stop below EVERY tranche (the lowest price is prices[-1]).
        if not (self.plan_stop < prices[-1]):
            raise TranchePlanError(
                f"plan_stop {self.plan_stop} must be below lowest tranche {prices[-1]}"
            )

        # ANTI-MARTINGALE: quantities NON-INCREASING down the ladder (q1 >= q2 >= q3).
        qtys = [leg.qty for leg in self.legs]
        for a, b in pairwise(qtys):
            if a < b:
                raise TranchePlanError(
                    f"anti-martingale violated: qty must be non-increasing, got {qtys}"
                )

    # --- derived aggregates (no fitted parameters) ---
    def total_qty(self) -> int:
        return sum(leg.qty for leg in self.legs)

    def total_risk_krw(self) -> float:
        """Sum of per-tranche risk against the shared plan_stop = the committed 1R."""
        return sum(leg.risk_krw(self.plan_stop) for leg in self.legs)

    def total_notional_krw(self) -> float:
        return sum(leg.notional_krw() for leg in self.legs)

    def weighted_entry(self) -> float:
        """Quantity-weighted average entry across all tranches (the planned 평단)."""
        tq = self.total_qty()
        return sum(leg.qty * leg.trigger_price for leg in self.legs) / tq

    def pending_legs(self) -> tuple[TrancheLeg, ...]:
        return tuple(leg for leg in self.legs if leg.status is TrancheStatus.PENDING)

    def with_status(self, tranche_id: int, status: TrancheStatus) -> TranchePlan:
        """Return a new plan with the given tranche's status transitioned (immutable). A FILLED/CANCELLED
        transition never violates a construction invariant (prices/qtys unchanged) so __post_init__ re-passes.
        """
        return TranchePlan(
            plan_id=self.plan_id,
            symbol=self.symbol,
            legs=tuple(
                leg.with_status(status) if leg.tranche_id == tranche_id else leg for leg in self.legs
            ),
            plan_stop=self.plan_stop,
            account_equity_at_plan=self.account_equity_at_plan,
            created_at_utc=self.created_at_utc,
        )

    def to_dict(self) -> dict[str, Any]:
        return {
            "plan_id": self.plan_id,
            "symbol": self.symbol,
            "legs": [leg.to_dict() for leg in self.legs],
            "plan_stop": self.plan_stop,
            "account_equity_at_plan": self.account_equity_at_plan,
            "created_at_utc": self.created_at_utc,
        }

    @classmethod
    def from_dict(cls, d: Mapping[str, Any]) -> TranchePlan:
        try:
            legs = tuple(TrancheLeg.from_dict(x) for x in d["legs"])
            return cls(
                plan_id=str(d["plan_id"]),
                symbol=str(d["symbol"]),
                legs=legs,
                plan_stop=float(d["plan_stop"]),
                account_equity_at_plan=float(d["account_equity_at_plan"]),
                created_at_utc=str(d["created_at_utc"]),
            )
        except (KeyError, TypeError, ValueError) as exc:
            raise TranchePlanError(f"corrupt TranchePlan: {exc}") from exc


class SizingBinding(StrEnum):
    """WHICH budget actually set the ladder size (observability for the 1R contract).

    The planner takes ``min(risk-bound base, notional-bound base)``, so ``NOTIONAL_CAP`` means the
    position cap — not the risk budget — decided the quantity, i.e. the plan is committing LESS
    than the intended 1R (a tight stop makes 1R imply a position bigger than the cap allows).
    Arithmetic identity: risk binds exactly when the stop distance (as a fraction of entry) exceeds
    ``total_risk_budget / notional_cap``. Reporting this is what keeps "1R 예산 고정" honest instead
    of silently degrading into "cap 고정" (DK-18 S4).
    """

    RISK_BUDGET = "RISK_BUDGET"
    NOTIONAL_CAP = "NOTIONAL_CAP"
    BOTH = "BOTH"


@dataclass(frozen=True)
class LadderSizing:
    """Solved ladder scalar + which budget bound it. ``weights`` are the caller's raw per-tranche
    relative weights exactly as passed in (default equal) — NOT normalized to sum 1
    (trade_plan.py:734 "합=1 강제 없음"; quant audit 2026-09-03 U-6). Callers must not assume Σ=1."""

    base: float
    risk_bound_base: float
    notional_bound_base: float
    binding: SizingBinding
    weights: tuple[float, ...]


def solve_ladder_base(
    *,
    ladder_prices: Sequence[float],
    plan_stop: float,
    total_risk_budget_krw: float,
    account_equity: float,
    max_position_pct: float = 20.0,
    weights: Sequence[float] | None = None,
) -> LadderSizing | None:
    """Solve the single ``base`` scalar the ladder is sized on (pure; the planner's own solver).

    ``build_tranche_plan`` calls THIS — there is no second copy of the sizing arithmetic (원칙 3).
    A caller that wants to know which budget bound the size calls it with the same arguments.
    Returns None on any input the planner would refuse (same guards, same order).
    """
    n = len(ladder_prices)
    if not (1 <= n <= MAX_TRANCHES):
        return None
    prices = [float(p) for p in ladder_prices]
    if any(not (math.isfinite(p) and p > 0.0) for p in prices):
        return None
    # strictly descending
    if any(not (a > b) for a, b in pairwise(prices)):
        return None
    if not (math.isfinite(plan_stop) and plan_stop > 0.0 and plan_stop < prices[-1]):
        return None
    if not (math.isfinite(total_risk_budget_krw) and total_risk_budget_krw > 0.0):
        return None
    if not (math.isfinite(account_equity) and account_equity > 0.0):
        return None
    if not (math.isfinite(max_position_pct) and max_position_pct > 0.0):
        return None

    if weights is None:
        w = [1.0] * n
    else:
        if len(weights) != n:
            return None
        w = [float(x) for x in weights]
        if any(not (math.isfinite(x) and x > 0.0) for x in w):
            return None
        # NON-INCREASING weights — a martingale weighting is refused at the planner, so an
        # invalid request can never even be constructed into a plan.
        if any(a < b for a, b in pairwise(w)):
            return None

    psr = [p - plan_stop for p in prices]  # all > 0 (plan_stop < min price, checked above)

    # Solve one scalar `base`: qty_i = floor(base * w_i). Risk and notional are both linear in
    # base, so the binding budget gives the largest feasible base.
    risk_per_base = sum(w_i * r_i for w_i, r_i in zip(w, psr, strict=True))
    notional_per_base = sum(w_i * p_i for w_i, p_i in zip(w, prices, strict=True))
    notional_cap = account_equity * max_position_pct / 100.0
    if risk_per_base <= 0.0 or notional_per_base <= 0.0:
        return None
    risk_bound_base = total_risk_budget_krw / risk_per_base
    notional_bound_base = notional_cap / notional_per_base
    if math.isclose(risk_bound_base, notional_bound_base, rel_tol=1e-12, abs_tol=0.0):
        binding = SizingBinding.BOTH
    elif risk_bound_base < notional_bound_base:
        binding = SizingBinding.RISK_BUDGET
    else:
        binding = SizingBinding.NOTIONAL_CAP
    return LadderSizing(
        base=min(risk_bound_base, notional_bound_base),
        risk_bound_base=risk_bound_base,
        notional_bound_base=notional_bound_base,
        binding=binding,
        weights=tuple(w),
    )


def build_tranche_plan(
    *,
    plan_id: str,
    symbol: str,
    ladder_prices: Sequence[float],
    plan_stop: float,
    total_risk_budget_krw: float,
    account_equity: float,
    created_at_utc: str,
    max_position_pct: float = 20.0,
    weights: Sequence[float] | None = None,
    first_is_immediate: bool = True,
) -> TranchePlan | None:
    """Plan a 1·2·3차 ladder under a FIXED 1R risk budget with anti-martingale sizing.

    ``ladder_prices`` are the planned entry prices, strictly DESCENDING (1차 highest). ``weights``
    are per-tranche relative sizes — default equal (1,1,1); must be NON-INCREASING and positive
    (an increasing weight = martingale and is rejected, not silently fixed). Quantities solve a
    single ``base`` scalar so that BOTH the total risk (sum qty_i*(price_i-plan_stop)) stays within
    ``total_risk_budget_krw`` AND the total notional stays within ``account_equity*max_position_pct``.

    Returns None when the budget cannot fund even one share of the first tranche (honest no-plan,
    not a degenerate plan). Trailing tranches that round to <1 share are DROPPED (a smaller but
    still-valid ladder), preserving the descending-price / non-increasing-qty invariants.
    """
    sizing = solve_ladder_base(
        ladder_prices=ladder_prices,
        plan_stop=plan_stop,
        total_risk_budget_krw=total_risk_budget_krw,
        account_equity=account_equity,
        max_position_pct=max_position_pct,
        weights=weights,
    )
    if sizing is None:
        return None
    prices = [float(p) for p in ladder_prices]
    qtys = [math.floor(sizing.base * w_i) for w_i in sizing.weights]

    # Drop trailing tranches that round to 0 shares (budget too thin for the full ladder). Because
    # weights are non-increasing, only the tail can underflow — keep the contiguous head.
    kept: list[tuple[float, int]] = []
    for p_i, q_i in zip(prices, qtys, strict=True):
        if q_i < 1:
            break
        kept.append((p_i, q_i))
    if not kept:
        return None  # cannot fund even the first tranche

    legs: list[TrancheLeg] = []
    for idx, (p_i, q_i) in enumerate(kept):
        trig = (
            TrancheTrigger.IMMEDIATE
            if (idx == 0 and first_is_immediate)
            else TrancheTrigger.PULLBACK_LIMIT
        )
        legs.append(
            TrancheLeg(tranche_id=idx + 1, trigger_price=p_i, qty=q_i, trigger=trig)
        )

    # __post_init__ RE-VALIDATES every invariant (descending price, non-increasing qty,
    # plan_stop below all) — a planner bug fails loud here rather than emitting a bad plan.
    return TranchePlan(
        plan_id=plan_id,
        symbol=symbol,
        legs=tuple(legs),
        plan_stop=plan_stop,
        account_equity_at_plan=account_equity,
        created_at_utc=created_at_utc,
    )


@dataclass(frozen=True)
class TrancheReapTarget:
    """A pending tranche that should be reaped, with the reap reason."""

    tranche_id: int
    decision: ReapDecision


def plan_reap_targets(
    plan: TranchePlan,
    *,
    reference_price: float,
    now: datetime,
    submitted_ats: Mapping[int, datetime] | None = None,
    stale_timeout_sec: float | None = None,
    last_reap_ats: Mapping[int, datetime] | None = None,
    cooldown_sec: float = 0.0,
) -> tuple[TrancheReapTarget, ...]:
    """Decide which PENDING tranches of ``plan`` should be reaped (the P6-3 consumer of
    limit_reaper). Two gates, in precedence order:

      1. PLAN_INVALIDATED — if ``reference_price`` <= plan_stop, EVERY pending tranche is reaped
         (the whole ladder is dead). This dominates and short-circuits the per-tranche check.
      2. STALE_TIMEOUT — otherwise, each pending tranche with a ``submitted_ats`` timestamp older
         than ``stale_timeout_sec`` is reaped individually (subject to its cooldown).

    Pure: returns the decisions; it does NOT cancel anything. ``submitted_ats``/``last_reap_ats``
    are keyed by tranche_id. A tranche with no submitted_at (not yet on the book) is never
    stale-reaped. Returns the reap targets in tranche_id order.
    """
    pending = plan.pending_legs()
    if not pending:
        return ()

    invalidation = decide_plan_invalidation(
        plan_stop=plan.plan_stop, reference_price=reference_price
    )
    if invalidation.should_reap:
        return tuple(
            TrancheReapTarget(tranche_id=leg.tranche_id, decision=invalidation)
            for leg in pending
        )

    if stale_timeout_sec is None or submitted_ats is None:
        return ()

    targets: list[TrancheReapTarget] = []
    for leg in pending:
        submitted_at = submitted_ats.get(leg.tranche_id)
        if submitted_at is None:
            continue  # not yet resting on the book — nothing to reap
        last_reap_at = last_reap_ats.get(leg.tranche_id) if last_reap_ats else None
        d = decide_stale_timeout(
            submitted_at=submitted_at,
            now=now,
            timeout_sec=stale_timeout_sec,
            last_reap_at=last_reap_at,
            cooldown_sec=cooldown_sec,
        )
        if d.should_reap:
            targets.append(TrancheReapTarget(tranche_id=leg.tranche_id, decision=d))
    return tuple(targets)
