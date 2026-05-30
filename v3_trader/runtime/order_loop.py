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

SCOPE (S4a + S4b): runtime assembly + boot reconcile (S4a), plus the per-tick order cycle
(``order_tick`` A-I) and its supervised driver (``run_order_loop``) (S4b). Entry and exit
SUBMISSION remain STUBBED until S5/S6: ``order_tick`` COMPUTES and RECORDS what it would
submit — an entry's would_trigger (the live activation+watcher dry-run) and an exit's
would_exit (the synthetic-stop manage dry-run) — but wires NO submit/cancel/replace call
and MUTATES no position. ``orders_submitted`` is therefore a structural 0, like observe_loop.
The supervised ``main`` entrypoint (run under :func:`supervise`) is S7.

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
from collections.abc import Callable, Iterable, Sequence
from dataclasses import dataclass
from datetime import datetime
from pathlib import Path

from common.contracts.candidate_schema import CandidateItem
from common.utils.logging import get_logger
from common.utils.time_utils import is_kr_continuous_session, utc_now
from v3_trader.execution.entry_gate import (
    GateAction,
    GateDecision,
    evaluate_gate,
    union_blocked_symbols,
)
from v3_trader.execution.kis_order_client import KisOrderClient
from v3_trader.execution.kis_order_records import Holding
from v3_trader.execution.kis_paper_broker_view import ExitContext, build_paper_broker_views
from v3_trader.execution.order_reconciler import ReconcileFinding
from v3_trader.execution.order_sidecar import OrderSidecarRegistry
from v3_trader.execution.position_ownership import OwnershipReport, classify_holdings
from v3_trader.feed.models import PriceSnapshot
from v3_trader.position.models import (
    ManageContext,
    ManageParams,
    Position,
    PositionAction,
)
from v3_trader.position.position_manager import PositionManager
from v3_trader.risk.kill_switch import read_active
from v3_trader.runtime.live_boot import LiveRuntime
from v3_trader.runtime.observe_loop import (
    EntryEvalRow,
    ObserveRuntime,
    _dry_run_entry,
    build_observe_runtime,
)
from v3_trader.runtime.position_store import (
    RehydratePlan,
    RuntimeStateStore,
    build_rehydrate_plan,
)

log = get_logger(__name__)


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


# --------------------------- S4b: the per-tick order cycle ---------------------------


@dataclass(frozen=True)
class ManageEvalRow:
    """One managed position's synthetic-stop DRY-RUN for one tick.

    ``order_tick`` runs ``PositionManager.manage`` on a fresh snapshot and RECORDS the
    result; it does NOT mutate the position and does NOT submit the SELL (submission is
    STUBBED until S6). ``would_exit`` marks a PARTIAL/FULL exit the manager asked for — what
    S6 will execute. ``priced`` is False when no usable snapshot was available this tick,
    meaning the synthetic stop could NOT be evaluated — a real protection gap to surface,
    never silently swallowed.
    """

    symbol: str
    action: str               # PositionAction.value
    reason: str
    would_exit: bool          # PARTIAL_EXIT / FULL_EXIT — what S6 would submit
    exit_qty: int
    new_stop_loss: float
    priced: bool

    def to_dict(self) -> dict[str, object]:
        return {
            "symbol": self.symbol,
            "action": self.action,
            "reason": self.reason,
            "would_exit": self.would_exit,
            "exit_qty": self.exit_qty,
            "new_stop_loss": self.new_stop_loss,
            "priced": self.priced,
        }


@dataclass(frozen=True)
class OrderTickReport:
    """What ONE ``order_tick`` saw and would have done. Pure observability — 0 orders (STUB).

    Mirrors observe_loop's ObserveReport plus the two order-capable additions: the
    synthetic-stop ``manage_evals`` (exit dry-run) and ``session_open`` (the continuous-
    session entry gate). ``entry_evals`` reuse observe's would_trigger dry-run, gated here
    additionally by the session window. ``orders_submitted`` is a structural 0.
    """

    run_id: str
    auth_ok: bool
    session_open: bool
    holdings: tuple[Holding, ...]
    ownership: OwnershipReport
    reconcile_findings: tuple[ReconcileFinding, ...]
    blocked_symbols: frozenset[str]
    snapshots: dict[str, PriceSnapshot | None]
    managed_symbols: frozenset[str]
    manage_evals: dict[str, ManageEvalRow]
    gate_decisions: dict[str, GateDecision]
    entry_evals: dict[str, EntryEvalRow]
    orders_submitted: int = 0  # structural: S4b submits nothing

    def redacted(self) -> dict[str, object]:
        """Secret-free summary safe to log (account already hashed in provenance)."""
        return {
            "run_id": self.run_id,
            "auth_ok": self.auth_ok,
            "session_open": self.session_open,
            "orders_submitted": self.orders_submitted,
            "holdings": [{"symbol": h.symbol, "qty": h.qty} for h in self.holdings],
            "ownership": self.ownership.to_dict(),
            "managed": sorted(self.managed_symbols),
            "blocked_symbols": sorted(self.blocked_symbols),
            "priced_symbols": sorted(
                s for s, snap in self.snapshots.items() if snap is not None
            ),
            "unpriced_symbols": sorted(
                s for s, snap in self.snapshots.items() if snap is None
            ),
            "manage_evals": {s: r.to_dict() for s, r in self.manage_evals.items()},
            "gate": {s: d.to_dict() for s, d in self.gate_decisions.items()},
            "entry_evals": {s: r.to_dict() for s, r in self.entry_evals.items()},
            "reconcile": [f.to_dict() for f in self.reconcile_findings],
        }


def _dry_run_manage(
    rt: OrderRuntime, position: Position, snapshot: PriceSnapshot | None
) -> ManageEvalRow:
    """Evaluate the synthetic stop for ONE managed position on a fresh snapshot (no order).

    No snapshot (transient gap) -> the stop cannot be checked this tick: HOLD, priced=False,
    so the protection gap is surfaced rather than hidden. Otherwise run the real manage()
    decider and record what it would do — never mutate the position, never submit the SELL
    (S6 executes the exit).
    """
    if snapshot is None or not snapshot.has_finite_price():
        return ManageEvalRow(
            symbol=position.symbol,
            action=PositionAction.HOLD.value,
            reason="unpriced_no_snapshot",
            would_exit=False,
            exit_qty=0,
            new_stop_loss=position.current_stop,
            priced=False,
        )
    result = rt.position_manager.manage(
        position, ManageContext(last_price=snapshot.price, data_ok=True)
    )
    would_exit = result.action in (PositionAction.PARTIAL_EXIT, PositionAction.FULL_EXIT)
    return ManageEvalRow(
        symbol=position.symbol,
        action=result.action.value,
        reason=result.reason,
        would_exit=would_exit,
        exit_qty=result.exit_qty,
        new_stop_loss=result.new_stop_loss,
        priced=True,
    )


def order_tick(
    runtime: LiveRuntime,
    rt: OrderRuntime,
    managed: dict[str, Position],
    *,
    candidates: Sequence[CandidateItem] = (),
    kill_switch_active: bool = False,
    boot_blocked: Iterable[str] = (),
    quarantined: Iterable[str] = (),
    protective_blocked: Iterable[str] = (),
    now: datetime | None = None,
) -> OrderTickReport:
    """Run ONE order-capable tick (A-I). Submits NO order (S4b STUB).

    The order-capable sibling of observe_loop.observe_once: the same read path (auth ->
    balance -> ownership -> reconcile -> snapshot -> entry gate), plus (F) the synthetic-stop
    manage dry-run for each managed position and (G) the continuous-session entry gate. (H)
    is the explicit submission STUB: an entry's would_trigger and an exit's would_exit are
    computed and recorded, but no submit/cancel/replace is called and no position is mutated.

    Fail-fast / fail-loud (same contract as observe_once): a token failure (KisAuthError), a
    balance KisApiError, or an unparseable holding (BalanceParseError) propagate — a tick
    that cannot authenticate or trust the balance must surface loudly, not press on. A working
    SELL with no exit_context would raise in build_paper_broker_views — a tripwire that
    catches any accidental SELL leaking from the still-STUBBED submission path.
    """
    candidate_symbols = list(dict.fromkeys(c.symbol for c in candidates))
    session_open = is_kr_continuous_session(now if now is not None else utc_now())

    # A. AUTH PROBE — fail-fast before any balance/quote logic (shared token issuance).
    runtime.token_manager.token()

    # B. BALANCE POLL — propagates BalanceParseError (no silent 0 cost basis) / KisApiError.
    holdings = tuple(rt.observe.client.get_balance())

    # C. OWNERSHIP — bot-owned = the symbols we manage; everything else is external. The
    #    boot-declared quarantine set is unioned in so a declared-external symbol stays
    #    quarantined even on a tick whose balance has not (yet) reflected it.
    ownership = classify_holdings(holdings, managed.keys())
    external = ownership.external_symbols | frozenset(
        s for s in quarantined if s and s.strip()
    )

    # D. RECONCILE (sidecar exit_context wired). S4b submits no SELL and the OSM holds no
    #    orders, so the exit-context map is empty and the sweep is benign. The exit_context
    #    PARAMETER is wired for S6 (qty_at_submit + a sourced fill_price); a working SELL with
    #    no context would fail-loud here — a STUB-violation tripwire.
    orders = rt.observe.osm.all_orders()
    exit_contexts: dict[str, ExitContext] = {}
    views = build_paper_broker_views(orders, holdings, external, exit_context=exit_contexts)
    findings = rt.observe.reconciler.reconcile_all(views)
    blocked = union_blocked_symbols(
        rt.observe.reconciler.symbols_blocked(), protective_blocked, boot_blocked
    )

    # E. SNAPSHOTS — managed + held + candidate symbols (dedup, stable). None = transient gap.
    watch = list(
        dict.fromkeys(list(managed) + [h.symbol for h in holdings] + candidate_symbols)
    )
    snapshots: dict[str, PriceSnapshot | None] = {
        s: rt.observe.feed.get_snapshot(s) for s in watch
    }

    # F. MANAGE (synthetic-stop DRY-RUN) — compute manage() for each managed position on a
    #    fresh snapshot and RECORD it; mutate nothing, submit nothing (S6 executes exits).
    manage_evals = {
        symbol: _dry_run_manage(rt, position, snapshots.get(symbol))
        for symbol, position in managed.items()
    }

    # G. ENTRY GATE — kill / blocked-union / external AND the continuous-session window.
    #    Entry only: exits are never gated (entry_gate's EXIT-always-allowed invariant), and a
    #    synthetic stop must be free to fire outside the session — so manage above is NOT
    #    session-gated; only new entries are.
    gate_decisions = {
        s: evaluate_gate(
            action=GateAction.ENTRY,
            symbol=s,
            kill_switch_active=kill_switch_active,
            blocked_symbols=blocked,
            external_symbols=external,
        )
        for s in candidate_symbols
    }

    # H. SUBMISSION STUB — NO KIS call. Entry: the real activation+watcher dry-run on live
    #    prices, gated additionally by the session window; would_trigger marks what S5 would
    #    submit. Exit: the would_exit rows from F mark what S6 would submit. orders=0.
    entry_evals: dict[str, EntryEvalRow] = {}
    for candidate in candidates:
        snap = snapshots.get(candidate.symbol)
        if snap is None or not snap.has_finite_price():
            continue  # cannot evaluate an entry without a price
        gate_open = gate_decisions[candidate.symbol].allowed and session_open
        entry_evals[candidate.symbol] = _dry_run_entry(
            rt.observe, candidate, snap, gate_open
        )

    # I. REPORT
    report = OrderTickReport(
        run_id=runtime.run_id,
        auth_ok=True,
        session_open=session_open,
        holdings=holdings,
        ownership=ownership,
        reconcile_findings=findings,
        blocked_symbols=blocked,
        snapshots=snapshots,
        managed_symbols=frozenset(managed),
        manage_evals=manage_evals,
        gate_decisions=gate_decisions,
        entry_evals=entry_evals,
    )
    log.info("order_tick", extra={"tick": report.redacted()})
    return report


def run_order_loop(
    runtime: LiveRuntime,
    rt: OrderRuntime,
    boot: BootResult,
    *,
    candidates: Sequence[CandidateItem] = (),
    kill_switch_path: Path | None = None,
    protective_blocked: Callable[[], Iterable[str]] = tuple,
    max_ticks: int | None = None,
    interval_sec: float = 5.0,
    sleep_fn: Callable[[float], None] = time.sleep,
    now_fn: Callable[[], datetime] = utc_now,
) -> list[OrderTickReport]:
    """Drive ``order_tick`` under the boot plan. ``max_ticks=None`` runs until stopped.

    Designed to run UNDER :func:`supervise` (S7 wires ``main``): a clean return (max_ticks
    reached) is an intentional stop the supervisor does not restart; an exception is a crash
    it does. The kill switch is RE-READ from disk EACH tick (read_active, fail-safe ACTIVE on
    a corrupt file) so an externally-flipped switch is observed mid-run — a long-lived loop
    must never miss an external trip (b3 critique, MAJOR). ``now`` is re-read each tick too so
    the continuous-session gate tracks the wall clock. Submits no order on any tick (S4b STUB).

    The managed set is seeded from ``boot.managed`` and the boot-frozen blocked / quarantined
    sets pass through every tick. S4b mutates no position (manage is a dry-run), so the managed
    set is stable across ticks; S5/S6 will evolve it as entries fill and exits clear.
    """
    managed = dict(boot.managed)
    reports: list[OrderTickReport] = []
    n = 0
    while max_ticks is None or n < max_ticks:
        kill = read_active(kill_switch_path) if kill_switch_path is not None else False
        reports.append(
            order_tick(
                runtime,
                rt,
                managed,
                candidates=candidates,
                kill_switch_active=kill,
                boot_blocked=boot.blocked_symbols,
                quarantined=boot.quarantined,
                protective_blocked=protective_blocked(),
                now=now_fn(),
            )
        )
        n += 1
        if max_ticks is not None and n >= max_ticks:
            break
        sleep_fn(interval_sec)
    return reports
