"""Order-capable live loop — runtime assembly + boot reconcile (Phase 5D-2b-3, S4a).

This is the order-capable sibling of the read-only :mod:`observe_loop`. It is the FIRST
module that can submit orders — so every safety property the design review demanded is
structural here, not aspirational:

  * ENABLE_TRADING is enforced by CONSTRUCTION: :class:`OrderRuntime` holds a
    :class:`KisOrderClient`, whose constructor refuses to exist unless env=="paper" AND
    enable_trading (OrderGateError otherwise). An OrderRuntime therefore cannot be built
    in a non-trading process — the gate is the type, not a runtime check.
  * BOOT is fail-CLOSED: ``boot_rehydrate_or_halt`` loads the durable state, reconciles it
    against the live balance via ``build_rehydrate_plan`` (S0), and HALTS the loop before it
    can trade if ANY held inventory is unattributable. A held position is NEVER silently
    ignored — re-adopt / block / quarantine / drop / HALT, every symbol in exactly one bucket.

SCOPE (S4a): runtime assembly + boot reconcile only. The per-tick order cycle
(``order_tick`` A-I) and the supervised driver (``run_order_loop`` / ``main``) are S4b/S7.
Entry and exit SUBMISSION are STUBBED until S5/S6 — this module wires no submit call yet.

Boot reconcile buckets (from the S0 RehydratePlan):
  * re_adopt        -> resume management (synthetic stop re-armed by PositionManager.manage)
  * clamp / surplus -> BLOCK new entries on the symbol (operator triage). Re-arming
                       protection on a CLAMPED survivor's remaining shares needs the exit/
                       protection path and is deferred to S6 — safe here because S4 executes
                       nothing. The shares are surfaced (blocked + in the plan + alerted),
                       never silently abandoned.
  * quarantine_ext  -> declared-external (e.g. 빙그레): never auto-managed, never halted on.
  * drop            -> balance flat: the position is gone, discard.
  * halt_unattrib   -> HALT (OrderLoopHalt): unknown held inventory, operator must triage.
"""
from __future__ import annotations

import time
from collections.abc import Callable
from dataclasses import dataclass

from v3_trader.execution.kis_order_client import KisOrderClient
from v3_trader.execution.kis_order_records import Holding
from v3_trader.execution.order_sidecar import OrderSidecarRegistry
from v3_trader.position.models import ManageParams, Position
from v3_trader.position.position_manager import PositionManager
from v3_trader.runtime.live_boot import LiveRuntime
from v3_trader.runtime.observe_loop import ObserveRuntime, build_observe_runtime
from v3_trader.runtime.position_store import (
    RehydratePlan,
    RuntimeStateStore,
    build_rehydrate_plan,
)


class OrderLoopHalt(Exception):
    """A fail-closed HALT: the loop must not (begin to) trade.

    Raised when boot reconcile finds held inventory it cannot positively attribute, or
    (later, in the tick) when a condition makes continued trading unsafe. Distinct from a
    crash: the supervisor treats this as a deliberate stop semantics-wise (the caller
    decides), never a silently-restartable fault.
    """


@dataclass(frozen=True)
class OrderRuntime:
    """Order-capable runtime = the read-only :class:`ObserveRuntime` + the order/exec parts.

    Holding ``order_client`` (gated at construction) is what makes this a trading runtime;
    it cannot be assembled unless trading is enabled+paper.
    """

    observe: ObserveRuntime              # read path: client/feed/osm/reconciler/activation/watcher
    order_client: KisOrderClient         # the ONLY state-changing KIS path (gated at construction)
    sidecar: OrderSidecarRegistry        # per-order ODNO/org_no, qty_at_submit, decision
    position_store: RuntimeStateStore    # durable managed positions + declared_external
    position_manager: PositionManager    # synthetic-stop manage() decider


@dataclass(frozen=True)
class BootResult:
    """The outcome of boot reconcile: what to manage, what to freeze, what to quarantine.

    ``managed`` are the positions the loop resumes (synthetic stops re-armed via manage()).
    ``blocked_symbols`` freeze new entries (clamp/surplus survivors awaiting triage).
    ``quarantined`` are operator-declared external holdings. ``dropped`` were managed but the
    balance is flat. The full :class:`RehydratePlan` is carried for logging/alerts.
    """

    managed: dict[str, Position]
    blocked_symbols: frozenset[str]
    quarantined: frozenset[str]
    dropped: frozenset[str]
    plan: RehydratePlan

    def redacted(self) -> dict[str, object]:
        return {
            "managed": sorted(self.managed),
            "blocked_symbols": sorted(self.blocked_symbols),
            "quarantined": sorted(self.quarantined),
            "dropped": sorted(self.dropped),
            "plan": self.plan.to_dict(),
        }


def build_order_runtime(
    runtime: LiveRuntime,
    *,
    finding_sink: Callable[[dict[str, object]], None] | None = None,
    sleep_fn: Callable[[float], None] = time.sleep,
    with_depth: bool = True,
    manage_params: ManageParams | None = None,
) -> OrderRuntime:
    """Assemble an order-capable runtime from a booted :class:`LiveRuntime`.

    Reuses ``build_observe_runtime`` for the read path (DRY), then adds the order client,
    sidecar registry, durable state store, and position manager. Constructing the
    :class:`KisOrderClient` ENFORCES the trading gate — it raises ``OrderGateError`` unless
    env=="paper" AND enable_trading — so this function fails loudly in a non-trading process
    rather than returning a runtime that silently cannot trade.
    """
    observe = build_observe_runtime(
        runtime, finding_sink=finding_sink, sleep_fn=sleep_fn, with_depth=with_depth
    )
    order_client = KisOrderClient(
        runtime.config, runtime.token_manager, runtime.http, sleep_fn=sleep_fn
    )
    return OrderRuntime(
        observe=observe,
        order_client=order_client,
        sidecar=OrderSidecarRegistry(),
        position_store=RuntimeStateStore(runtime.partition.state_dir),
        position_manager=PositionManager(manage_params),
    )


def boot_rehydrate_or_halt(
    rt: OrderRuntime,
    *,
    holdings: tuple[Holding, ...] | None = None,
) -> BootResult:
    """Reconcile durable state against the live balance at boot. HALTs or returns a plan.

    Fail-closed: a corrupt/wrong-version durable store raises ``StateStoreError`` (never a
    cold-boot mistake), and any held inventory we cannot attribute raises ``OrderLoopHalt``
    — the loop must not start trading while unknown shares sit in the account.

    ``holdings`` may be injected (tests); otherwise the live balance is polled (a
    BalanceParseError on an unusable purchase price propagates — never a fabricated cost
    basis). Re-armed protection on CLAMPED survivors is deferred to S6 (see module docstring);
    here they are blocked, surfaced in the plan, and not silently abandoned.
    """
    state = rt.position_store.load()  # StateStoreError on corrupt/wrong-version (fail-loud)
    live_holdings = holdings if holdings is not None else tuple(rt.observe.client.get_balance())
    plan = build_rehydrate_plan(state, live_holdings)

    if plan.requires_halt:
        raise OrderLoopHalt(
            f"boot HALT: unattributable held inventory {list(plan.halt_unattributable)} "
            f"— operator must triage before trading"
        )

    managed = {p.symbol: p for p in plan.re_adopt}
    blocked = frozenset(sym for sym, _ in plan.clamp_and_block) | frozenset(
        sym for sym, _ in plan.surplus_block
    )
    return BootResult(
        managed=managed,
        blocked_symbols=blocked,
        quarantined=frozenset(plan.quarantine_external),
        dropped=frozenset(plan.drop),
        plan=plan,
    )
