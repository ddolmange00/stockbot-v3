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

SCOPE (S4a + S4b + S5): runtime assembly + boot reconcile (S4a), the per-tick order cycle
(``order_tick`` A-I) + supervised driver (``run_order_loop``) (S4b), and ENTRY SUBMISSION (S5).
S5 replaces the entry STUB: a would_trigger candidate now runs the live decision path
(activation -> watcher -> sizing -> risk -> decide, IDENTICAL to the paper orchestrator) and,
on an ENTER_NOW/ENTER_SMALL verdict, submits ONE market BUY via the gated order client, then
tracks it (OSM register/submit/ack + sidecar ODNO). A KIS entry fill lands LATER, via the
reconcile sweep's record_fill, and ``_build_position_on_fill`` turns a now-FILLED BUY into a
managed Position (deferred-fill: build_position recomputes R from the ACTUAL fill, W1/W2). EXIT
submission (the synthetic stop firing a SELL) stays a dry-run until S6 — manage COMPUTES
would_exit but mutates nothing and submits no SELL.

Structural 0 orders REMAINS true on live data: raw_rvol/atr come from the IndicatorFeed, and
the live feed is :class:`NullIndicatorFeed` (-> 0) until the KIS indicator slice — so activation
never activates and sizing is never sizable, and ``_attempt_entry_submission`` returns a
no-submit row. The submission path is exercised by tests injecting a stub IndicatorFeed. A
submit that raises KisApiError marks the OSM order UNKNOWN (fail-closed, BLOCKING) — never
assume "still flat" (MAJOR-2). The supervised ``main`` entrypoint (under :func:`supervise`) is S7.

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

import math
import time
from collections.abc import Callable, Iterable, Sequence
from dataclasses import dataclass, field
from datetime import datetime
from pathlib import Path

from common.contracts.candidate_schema import CandidateItem
from common.contracts.entry_decision_schema import EntryDecision
from common.utils.logging import get_logger
from common.utils.time_utils import (
    is_kr_continuous_session,
    market_trading_date,
    utc_now,
    utc_now_iso,
)
from v3_trader.activation.models import ActivationContext
from v3_trader.entry.entry_decider import EntryDecider, TriggerIntent
from v3_trader.execution.entry_gate import (
    GateAction,
    GateDecision,
    evaluate_gate,
    union_blocked_symbols,
)
from v3_trader.execution.kis_order_client import KisOrderClient
from v3_trader.execution.kis_order_records import Holding
from v3_trader.execution.kis_paper_broker_view import ExitContext, build_paper_broker_views
from v3_trader.execution.kis_transport import KisApiError
from v3_trader.execution.order_reconciler import ReconcileFinding
from v3_trader.execution.order_sidecar import OrderSidecarRegistry
from v3_trader.execution.order_state_machine import OrderRecord, OrderState
from v3_trader.execution.paper_broker import OrderType, PaperFill, Side
from v3_trader.execution.position_ownership import OwnershipReport, classify_holdings
from v3_trader.feed.models import IndicatorFeed, PriceSnapshot
from v3_trader.feed.replay_feed import NullIndicatorFeed
from v3_trader.loop.position_factory import build_position
from v3_trader.loop.signals_assembler import assemble_signals
from v3_trader.position.models import (
    ManageContext,
    ManageParams,
    Position,
    PositionAction,
)
from v3_trader.position.position_manager import PositionManager
from v3_trader.position.risk_sizer import RiskSizer
from v3_trader.risk.kill_switch import read_active
from v3_trader.risk.models import PortfolioState, RiskContext, RiskResult
from v3_trader.risk.risk_engine import RiskEngine
from v3_trader.risk.risk_score_tracker import RiskScoreTracker
from v3_trader.runtime.live_boot import LiveRuntime
from v3_trader.runtime.observe_loop import (
    EntryEvalRow,
    ObserveRuntime,
    build_observe_runtime,
)
from v3_trader.runtime.position_store import (
    RehydratePlan,
    RuntimeStateStore,
    build_rehydrate_plan,
)

log = get_logger(__name__)

# Entry-decision neutral stand-ins — parity with the paper orchestrator's LoopParams. With no
# live sector / MTF / RSI producer these can only ADD a soft penalty (a downsize) or BLOCK
# conservatively (an absent book -> spread_too_wide); none can fabricate a PASS that
# manufactures an entry. ``_ENTRY_TIER`` mirrors observe's _DRY_RUN_TIER and the sizer default.
_ENTRY_TIER = "large"
_NEUTRAL_SECTOR_SCORE = 50.0
_MISSING_SPREAD_PCT = 999.0          # absent/crossed book -> spread_too_wide hard block
_RISK_SCORE_LOG_NAME = "risk_score_log.jsonl"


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
    indicators: IndicatorFeed            # rvol/atr; NullIndicatorFeed live -> 0 -> no entry (S5)
    sizer: RiskSizer                     # fixed-risk-budget long sizing (atr-derived stop)
    risk_engine: RiskEngine              # hard-block chain + soft penalties on an entry proposal
    decider: EntryDecider                # (activation+trigger+risk+sizing) -> EntryDecision
    risk_tracker: RiskScoreTracker       # dynamic ENTER_NOW/ENTER_SMALL threshold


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
    indicators: IndicatorFeed | None = None,
) -> OrderRuntime:
    """Assemble an order-capable runtime from a booted :class:`LiveRuntime`.

    Reuses ``build_observe_runtime`` for the read path (DRY), then adds the order client,
    sidecar registry, durable state store, position manager, and the S5 entry-decision
    collaborators (sizer / risk engine / decider / risk-score tracker). Constructing the
    :class:`KisOrderClient` ENFORCES the trading gate — it raises ``OrderGateError`` unless
    env=="paper" AND enable_trading — so this function fails loudly in a non-trading process
    rather than returning a runtime that silently cannot trade.

    ``indicators`` defaults to :class:`NullIndicatorFeed` (rvol/atr -> None -> 0), which is what
    keeps live orders a structural 0: with no rvol the activation never activates and with no
    atr the sizing is never sizable, so the submission path is dead until the KIS indicator
    slice injects a real feed. Tests inject a stub feed to exercise the submission path.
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
        indicators=indicators or NullIndicatorFeed(),
        sizer=RiskSizer(),
        risk_engine=RiskEngine(),
        decider=EntryDecider(),
        risk_tracker=RiskScoreTracker(runtime.partition.log_dir / _RISK_SCORE_LOG_NAME),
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
class FillBuildRow:
    """One deferred-fill -> Position construction for one now-FILLED BUY order.

    After the reconcile sweep records a KIS entry fill into the OSM, ``_build_position_on_fill``
    turns a now-FILLED BUY into a managed Position. ``built`` False means build_position rejected
    the fill (W2 stop-at-or-above-fill, a non-finite price, a construction guard) — the shares
    are held but UNMANAGED and surfaced LOUDLY (go-flat is S6), never silently adopted.
    """

    symbol: str
    osm_order_id: str
    built: bool
    qty: int = 0
    fill_price: float = 0.0
    reject: str | None = None
    detail: str = ""

    def to_dict(self) -> dict[str, object]:
        return {
            "symbol": self.symbol,
            "osm_order_id": self.osm_order_id,
            "built": self.built,
            "qty": self.qty,
            "fill_price": self.fill_price,
            "reject": self.reject,
            "detail": self.detail,
        }


@dataclass(frozen=True)
class EntrySubmissionRow:
    """What the S5 entry path did for one would_trigger candidate.

    ``submitted`` True means ONE market BUY reached the broker and was acked (OSM ACKNOWLEDGED
    + sidecar ODNO attached). ``submitted`` False with ``action`` an EntryAction means the
    decider declined (REJECT / BLOCK / WATCH_TRIGGER / ...); with ``action`` ``"no_submit"`` it
    never reached the decider (a non-immediate trigger — resting limits are out of S5 scope,
    S6). ``action`` ``"submit_error"`` means submit_buy raised: the OSM order is UNKNOWN
    (fail-closed, BLOCKING) and the reconcile sweep owns its fate (MAJOR-2: never assume flat).
    """

    symbol: str
    submitted: bool
    action: str                       # EntryAction.value | "no_submit" | "submit_error"
    reason: str
    qty: int = 0
    osm_order_id: str | None = None
    broker_order_no: str | None = None

    def to_dict(self) -> dict[str, object]:
        return {
            "symbol": self.symbol,
            "submitted": self.submitted,
            "action": self.action,
            "reason": self.reason,
            "qty": self.qty,
            "osm_order_id": self.osm_order_id,
            "broker_order_no": self.broker_order_no,
        }


@dataclass(frozen=True)
class OrderTickReport:
    """What ONE ``order_tick`` saw and did.

    Mirrors observe_loop's ObserveReport plus the order-capable additions: the synthetic-stop
    ``manage_evals`` (exit dry-run — S6 executes), ``session_open`` (the continuous-session entry
    gate), ``fill_rows`` (deferred-fill -> Position construction), and ``submissions`` (the S5
    entry-submission outcomes). ``entry_evals`` are observe's would_trigger dry-run, gated here
    additionally by the session window. ``orders_submitted`` counts BUYs actually sent this tick
    — structurally 0 on live data (NullIndicatorFeed) until the KIS indicator slice.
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
    fill_rows: tuple[FillBuildRow, ...] = ()
    submissions: dict[str, EntrySubmissionRow] = field(default_factory=dict)
    orders_submitted: int = 0  # BUYs actually sent (structural 0 live until indicator slice)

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
            "fill_rows": [r.to_dict() for r in self.fill_rows],
            "submissions": {s: r.to_dict() for s, r in self.submissions.items()},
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


# --------------------------- S5: entry-decision input helpers ---------------------------


def _finite_or_zero(value: float | None) -> float:
    """None / NaN / inf -> 0.0 (honest no-producer). Mirrors the orchestrator helper: a 0
    rvol leaves activation unmet, a 0 atr makes sizing non-sizable — never a fabricated band."""
    if value is None:
        return 0.0
    fv = float(value)
    return fv if math.isfinite(fv) else 0.0


def _spread_pct(snapshot: PriceSnapshot) -> float:
    """(ask - bid) / mid * 100. An absent / crossed / non-positive book returns the
    conservative wide ``_MISSING_SPREAD_PCT`` so RiskEngine blocks rather than guesses
    (parity with the paper orchestrator's _spread_pct)."""
    bid, ask = snapshot.bid, snapshot.ask
    if bid is None or ask is None or not math.isfinite(bid) or not math.isfinite(ask):
        return _MISSING_SPREAD_PCT
    if ask < bid:
        return _MISSING_SPREAD_PCT  # crossed book is bad data
    mid = (bid + ask) / 2.0
    if mid <= 0:
        return _MISSING_SPREAD_PCT
    return (ask - bid) / mid * 100.0


# --------------------------- S5: deferred-fill -> Position ---------------------------


def _synthesize_fill(record: OrderRecord, decision: EntryDecision) -> PaperFill:
    """Adapt a deferred KIS entry fill (recorded into the OSM by reconcile) into the
    :class:`PaperFill` that :func:`build_position` consumes.

    A KIS fill arrives via ``osm.record_fill`` (avg_fill_price + cum_filled_qty), not as a
    PaperFill — so this builds the adapter carrying only the fields build_position reads
    (run_id / symbol / side / qty / fill_price). The paper-only cost fields
    (slippage / commission / tax) are 0: KIS bills costs out-of-band and Position ignores them.
    A None avg_fill_price (should never reach here — record_fill enforces > 0) becomes NaN so
    build_position rejects NONFINITE rather than fabricating a price.
    """
    fill_price = (
        float(record.avg_fill_price)
        if record.avg_fill_price is not None
        else float("nan")
    )
    qty = record.cum_filled_qty
    gross = qty * fill_price
    return PaperFill(
        run_id=record.run_id,
        filled_at_utc=utc_now_iso(),
        symbol=record.symbol,
        side=Side.BUY,
        order_type=record.order_type,
        qty=qty,
        requested_price=decision.entry_price,
        fill_price=fill_price,
        slippage_krw=0.0,
        commission_krw=0.0,
        tax_krw=0.0,
        gross_notional_krw=gross,
        net_cash_krw=-gross,
    )


def _build_position_on_fill(
    rt: OrderRuntime,
    managed: dict[str, Position],
    *,
    alert: Callable[[str], None] | None = None,
) -> tuple[FillBuildRow, ...]:
    """Turn BUY orders the reconcile sweep just FILLED into managed Positions (deferred-fill).

    A KIS entry fill reaches the OSM via reconcile's record_fill, not a PaperFill. After D
    (reconcile), any BUY order now FILLED whose symbol is not yet managed becomes a Position:
    its sidecar carries the EntryDecision, the OSM record carries the avg_fill_price.
    build_position recomputes R from the ACTUAL fill (W1) and rejects a position born at/past
    its stop (W2). A reject means we hold shares we cannot manage — surface LOUDLY (alert) and
    leave them for operator triage; never silently adopt a broken position. Going flat on such
    a reject needs the exit path and is S6.

    PARTIALLY_FILLED is intentionally NOT built here: S5 adopts a position only on FULL fill, so
    a partial entry waits for the remainder (merging partials into one Position is S6). The
    duplicate guard (``symbol in managed``) keeps one entry per symbol — scale-ins are a later
    slice.
    """
    rows: list[FillBuildRow] = []
    for record in rt.observe.osm.all_orders():
        if record.side is not Side.BUY or record.state is not OrderState.FILLED:
            continue
        if record.symbol in managed:
            continue  # already adopted (initial entry only; merge/scale-in is S6+)
        sidecar = rt.sidecar.get(record.order_id)
        if sidecar is None or sidecar.decision is None:
            # A filled BUY with no decision is an orphan (wiring bug / external) — never
            # fabricate a Position without its decision; ownership/reconcile own this.
            msg = (
                f"filled BUY {record.order_id} ({record.symbol}) has no sidecar decision; "
                f"cannot build a managed position"
            )
            log.error(
                "fill_without_decision",
                extra={"order_id": record.order_id, "symbol": record.symbol},
            )
            if alert is not None:
                alert(msg)
            rows.append(FillBuildRow(
                symbol=record.symbol, osm_order_id=record.order_id,
                built=False, reject="no_decision", detail=msg,
            ))
            continue
        result = build_position(_synthesize_fill(record, sidecar.decision), sidecar.decision)
        if not result.ok:
            assert result.reject is not None
            msg = (
                f"build_position rejected filled BUY {record.symbol} "
                f"({result.reject.value}: {result.detail}); shares HELD but UNMANAGED — "
                f"operator triage (go-flat is S6)"
            )
            log.critical(
                "fill_build_rejected",
                extra={
                    "order_id": record.order_id, "symbol": record.symbol,
                    "reject": result.reject.value,
                },
            )
            if alert is not None:
                alert(msg)
            rows.append(FillBuildRow(
                symbol=record.symbol, osm_order_id=record.order_id,
                built=False, reject=result.reject.value, detail=result.detail,
            ))
            continue
        position = result.position
        assert position is not None
        managed[record.symbol] = position
        log.info(
            "fill_built_position",
            extra={
                "symbol": record.symbol, "qty": position.qty_open,
                "entry": position.entry_price, "stop": position.current_stop,
            },
        )
        rows.append(FillBuildRow(
            symbol=record.symbol, osm_order_id=record.order_id,
            built=True, qty=position.qty_open, fill_price=position.entry_price,
        ))
    return tuple(rows)


# --------------------------- S5: entry submission ---------------------------


def _evaluate_and_submit_entry(
    runtime: LiveRuntime,
    rt: OrderRuntime,
    candidate: CandidateItem,
    snapshot: PriceSnapshot,
    gate_open: bool,
    *,
    managed: dict[str, Position],
    skip_submit: bool,
    account_equity: float,
    kill_switch_active: bool,
    daily_pnl_pct: float,
    data_quality_status: str,
    trading_date: str,
    alert: Callable[[str], None] | None = None,
) -> tuple[EntryEvalRow, EntrySubmissionRow | None]:
    """Evaluate one candidate's entry on live prices and, on an ENTER verdict, submit ONE BUY.

    The order-loop's entry evaluation — equivalent to observe's ``_dry_run_entry`` EXCEPT
    raw_rvol comes from the live :class:`IndicatorFeed` (not observe's 0.0 constant), so a real
    feed actually drives ``would_trigger``. The decision path that follows is IDENTICAL to the
    paper orchestrator's (activation -> watcher -> sizing -> risk -> decide); only the fill
    differs — a paper broker fills instantly, here we submit to KIS and the fill lands later via
    reconcile (deferred). raw_rvol / atr from the live NullIndicatorFeed are 0, so activation
    never activates and sizing is never sizable -> a None submission -> structural 0 orders until
    the KIS indicator slice.

    Returns ``(eval_row, submission)``. ``submission`` is None when the candidate is observe-only
    (not would_trigger) or ``skip_submit`` (already managed OR a working order already on this
    symbol — no double-entry, no concurrent duplicate order). A would_trigger candidate that is a
    resting PULLBACK_LIMIT submits NOTHING (S6) — returned as a ``no_submit`` row, not placed.
    """
    symbol = candidate.symbol
    raw_rvol = _finite_or_zero(rt.indicators.get_rvol(symbol))
    activation = rt.observe.activation.evaluate(
        ActivationContext(
            symbol=symbol,
            candidate_type=candidate.candidate_types[0] if candidate.candidate_types else "",
            activation_required=candidate.activation_required,
            raw_rvol=raw_rvol,
            signals=assemble_signals(candidate, snapshot),
            tier=_ENTRY_TIER,
        )
    )
    watch = rt.observe.watcher.evaluate(candidate, snapshot)
    trigger = watch.intent
    triggering = trigger in (TriggerIntent.IMMEDIATE, TriggerIntent.PULLBACK_LIMIT)
    would_trigger = activation.activated and triggering and gate_open
    eval_row = EntryEvalRow(
        symbol=symbol,
        activation_state=activation.state.value,
        activated=activation.activated,
        unmet=activation.unmet,
        trigger_intent=trigger.value,
        limit_price=watch.limit_price,
        gate_allowed=gate_open,
        would_trigger=would_trigger,
    )

    # Observe-only (not armed/triggered/gated) or already committed (held OR a working order on
    # this symbol) -> evaluate, do not submit. No double-entry, no concurrent duplicate order.
    if not would_trigger or skip_submit:
        return eval_row, None

    # S5 submits IMMEDIATE only. A resting PULLBACK_LIMIT needs the protective/exit path (S6).
    if trigger is not TriggerIntent.IMMEDIATE:
        return eval_row, EntrySubmissionRow(
            symbol=symbol, submitted=False, action="no_submit",
            reason=f"non_immediate_trigger:{trigger.value}",
        )

    sizing = rt.sizer.size_long(
        entry_price=snapshot.price,
        atr=_finite_or_zero(rt.indicators.get_atr(symbol)),
        account_equity=account_equity,
        tier=_ENTRY_TIER,
    )
    if sizing.sizable:
        risk = rt.risk_engine.evaluate(
            RiskContext(
                symbol=symbol,
                proposed_price=snapshot.price,
                proposed_stop_loss=sizing.stop_loss,
                proposed_qty=sizing.qty,
                current_spread_pct=_spread_pct(snapshot),
                volume_ratio=raw_rvol,
                candidate_risk_flags=candidate.risk_flags,
                rsi_14=None,
                is_mtf_aligned=False,
                sector_score=_NEUTRAL_SECTOR_SCORE,
            ),
            PortfolioState(
                kill_switch_active=kill_switch_active,
                daily_pnl_pct=daily_pnl_pct,
                open_symbols=frozenset(managed),
                account_equity=account_equity,
                data_quality_status=data_quality_status,
            ),
            rr_ratio=None,  # rr_checked=False -> decider downsizes, never blocks
        )
    else:
        risk = RiskResult.passed((), rr_checked=False)

    decision = rt.decider.decide(
        run_id=runtime.run_id,
        trading_date=trading_date,
        symbol=symbol,
        activation=activation,
        trigger=trigger,
        risk=risk,
        sizing=sizing,
        entry_price=snapshot.price,
        enter_small_threshold=rt.risk_tracker.get_dynamic_threshold(),
        limit_price=watch.limit_price,
    )
    if risk.allowed:
        rt.risk_tracker.record(symbol, risk.risk_score, trading_date)

    if not decision.is_entering:
        return eval_row, EntrySubmissionRow(
            symbol=symbol, submitted=False,
            action=decision.action.value, reason=decision.reason,
        )

    # ENTER_NOW / ENTER_SMALL -> submit ONE market BUY. (ENTER_LIMIT_PULLBACK cannot occur:
    # the decider only returns it for a PULLBACK_LIMIT trigger, excluded above.)
    return eval_row, _submit_market_buy(runtime, rt, decision, alert=alert)


def _submit_market_buy(
    runtime: LiveRuntime,
    rt: OrderRuntime,
    decision: EntryDecision,
    *,
    alert: Callable[[str], None] | None = None,
) -> EntrySubmissionRow:
    """Register, submit, and ack ONE market BUY for an ENTER decision.

    Sequence: OSM register (CREATED) -> submit (PENDING_SUBMIT) -> sidecar register_intent
    (carries the EntryDecision for deferred Position construction) -> order_client.submit_buy ->
    on ack: OSM acknowledge (ACKNOWLEDGED) + sidecar attach_ack (ODNO / org_no for
    cancel/replace). The fill itself lands LATER via reconcile (deferred-fill).

    Submit-failure contract (MAJOR-2): a KisApiError does NOT prove the order was rejected —
    KIS may have accepted it. We mark the OSM order UNKNOWN (BLOCKING: freezes new entries on
    the symbol) and let the reconcile sweep resolve it against broker truth; we never assume
    "still flat", which would risk a naked, unmanaged position.
    """
    symbol = decision.symbol
    qty = decision.qty
    # Local OSM order_id (NOT the KIS ODNO — that arrives in the ack). run_id + symbol + a
    # unique submit timestamp; the OSM rejects a duplicate id (wiring bug) loudly.
    order_id = f"{runtime.run_id}:{symbol}:{utc_now_iso()}"

    rt.observe.osm.register(
        order_id=order_id, run_id=runtime.run_id, symbol=symbol,
        side=Side.BUY, order_type=OrderType.MARKET, order_qty=qty,
    )
    rt.observe.osm.submit(order_id)
    rt.sidecar.register_intent(
        order_id=order_id, symbol=symbol, side=Side.BUY,
        qty_at_submit=0,  # fresh entry: no pre-existing bot qty (duplicate-guarded upstream)
        created_at_utc=utc_now_iso(), decision=decision,
    )

    try:
        ack = rt.order_client.submit_buy(symbol, qty, order_type=OrderType.MARKET)
    except KisApiError as exc:
        rt.observe.osm.mark_unknown(order_id, detail=f"submit_buy raised: {exc}")
        log.critical(
            "entry_submit_failed",
            extra={"symbol": symbol, "order_id": order_id, "qty": qty},
        )
        if alert is not None:
            alert(
                f"submit_buy {symbol} qty={qty} raised ({exc}); OSM marked UNKNOWN + "
                f"BLOCKING — reconcile owns its fate (never assumed flat)"
            )
        return EntrySubmissionRow(
            symbol=symbol, submitted=False, action="submit_error",
            reason=str(exc), qty=qty, osm_order_id=order_id,
        )

    rt.observe.osm.acknowledge(order_id)
    rt.sidecar.attach_ack(
        order_id, broker_order_no=ack.order_id, org_no=ack.org_no, ord_time=ack.ord_time,
    )
    log.info(
        "entry_submitted",
        extra={"symbol": symbol, "qty": qty, "order_id": order_id, "odno": ack.order_id},
    )
    return EntrySubmissionRow(
        symbol=symbol, submitted=True, action=decision.action.value,
        reason="submitted", qty=qty, osm_order_id=order_id, broker_order_no=ack.order_id,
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
    account_equity: float = 0.0,
    daily_pnl_pct: float = 0.0,
    data_quality_status: str = "OK",
    alert: Callable[[str], None] | None = None,
    now: datetime | None = None,
) -> OrderTickReport:
    """Run ONE order-capable tick (A-I). Submits entry BUYs (S5); exits stay a dry-run (S6).

    The order-capable sibling of observe_loop.observe_once: the read path (auth -> balance ->
    ownership -> reconcile -> snapshot -> entry gate), plus (D') deferred-fill Position
    construction, (F) the synthetic-stop manage dry-run for each managed position, (G) the
    continuous-session entry gate, and (H) ENTRY SUBMISSION — a would_trigger candidate runs the
    live decision path and submits ONE market BUY on an ENTER verdict. EXIT submission (the
    synthetic stop firing a SELL) stays a dry-run until S6: F computes would_exit but mutates
    nothing. ``orders_submitted`` is structurally 0 on live data (NullIndicatorFeed) until the
    KIS indicator slice. ``managed`` is MUTATED in place: a new fill is added (D'); S6 removes
    on exit. ``account_equity`` is injected (balance output2 parsing is deferred to the
    indicator slice — a 0 default keeps sizing non-sizable, an extra safety on the rvol/atr gate).

    Fail-fast / fail-loud (same contract as observe_once): a token failure (KisAuthError), a
    balance KisApiError, or an unparseable holding (BalanceParseError) propagate — a tick that
    cannot authenticate or trust the balance must surface loudly, not press on. A working SELL
    with no exit_context would raise in build_paper_broker_views — a tripwire that catches any
    accidental SELL leaking from the still-dry-run exit path.
    """
    effective_now = now if now is not None else utc_now()
    candidate_symbols = list(dict.fromkeys(c.symbol for c in candidates))
    session_open = is_kr_continuous_session(effective_now)
    trading_date = market_trading_date("KR", effective_now)

    # A. AUTH PROBE — fail-fast before any balance/quote logic (shared token issuance).
    runtime.token_manager.token()

    # B. BALANCE POLL — propagates BalanceParseError (no silent 0 cost basis) / KisApiError.
    holdings = tuple(rt.observe.client.get_balance())

    # C. OWNERSHIP — bot-owned = the symbols we manage OR have an order on. A BUY awaiting its
    #    fill is not yet a managed Position but IS ours; without counting OSM order symbols its
    #    holding would misclassify EXTERNAL, the broker-view would subtract it as someone else's,
    #    and the reconcile sweep could never see the fill — a deferred-fill DEADLOCK. The
    #    boot-declared quarantine set is unioned into external so a declared-external symbol stays
    #    quarantined even on a tick whose balance has not (yet) reflected it.
    orders = rt.observe.osm.all_orders()
    bot_owned = frozenset(managed) | frozenset(r.symbol for r in orders)
    ownership = classify_holdings(holdings, bot_owned)
    external = ownership.external_symbols | frozenset(
        s for s in quarantined if s and s.strip()
    )

    # D. RECONCILE (sidecar exit_context wired). S5 submits BUYs only and the OSM holds no SELL,
    #    so the exit-context map is empty and the sweep records entry fills (BUY catch-up). The
    #    exit_context PARAMETER is wired for S6; a working SELL with no context would fail-loud
    #    here — a tripwire catching any SELL leaking from the still-dry-run exit path.
    exit_contexts: dict[str, ExitContext] = {}
    views = build_paper_broker_views(orders, holdings, external, exit_context=exit_contexts)
    findings = rt.observe.reconciler.reconcile_all(views)
    blocked = union_blocked_symbols(
        rt.observe.reconciler.symbols_blocked(), protective_blocked, boot_blocked
    )

    # D'. BUILD POSITIONS ON FILL — deferred-fill: a BUY the reconcile sweep just moved to
    #     FILLED becomes a managed Position (synthetic stop armed by F / the next manage).
    #     Mutates `managed` in place so the new position is snapshotted (E) and managed (F)
    #     THIS tick — closing the naked window to within the tick that observed the fill.
    fill_rows = _build_position_on_fill(rt, managed, alert=alert)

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

    # H. ENTRY SUBMISSION (S5) — the entry dry-run (activation+watcher on live prices, session-
    #    gated) decides would_trigger; a would_trigger candidate then runs the FULL decision path
    #    (sizing -> risk -> decide) and submits ONE market BUY on an ENTER verdict. raw_rvol/atr
    #    are 0 live (NullIndicatorFeed) -> would_trigger structurally False -> 0 orders. A symbol
    #    already managed is skipped (no double-entry). Exits stay a dry-run (F's would_exit, S6).
    # Re-read after D' (record_fill may have moved orders to FILLED / PARTIALLY_FILLED): a symbol
    # with ANY non-terminal order is already committed — never place a second concurrent order on
    # it (a partial fill leaves a working order with no Position yet; without this guard the tick
    # would re-submit every tick until it fully fills).
    active_order_symbols = frozenset(
        r.symbol for r in rt.observe.osm.all_orders() if not r.is_terminal
    )
    entry_evals: dict[str, EntryEvalRow] = {}
    submissions: dict[str, EntrySubmissionRow] = {}
    for candidate in candidates:
        snap = snapshots.get(candidate.symbol)
        if snap is None or not snap.has_finite_price():
            continue  # cannot evaluate an entry without a price
        gate_open = gate_decisions[candidate.symbol].allowed and session_open
        skip_submit = candidate.symbol in managed or candidate.symbol in active_order_symbols
        eval_row, submission = _evaluate_and_submit_entry(
            runtime, rt, candidate, snap, gate_open,
            managed=managed,
            skip_submit=skip_submit,
            account_equity=account_equity,
            kill_switch_active=kill_switch_active,
            daily_pnl_pct=daily_pnl_pct,
            data_quality_status=data_quality_status,
            trading_date=trading_date,
            alert=alert,
        )
        entry_evals[candidate.symbol] = eval_row
        if submission is not None:
            submissions[candidate.symbol] = submission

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
        fill_rows=fill_rows,
        submissions=submissions,
        orders_submitted=sum(1 for r in submissions.values() if r.submitted),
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
    account_equity: float = 0.0,
    daily_pnl_pct: float = 0.0,
    data_quality_status: str = "OK",
    alert: Callable[[str], None] | None = None,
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
    sets pass through every tick. S5 EVOLVES the managed set: order_tick mutates it in place as
    deferred entry fills become Positions (D'); exits clearing it is S6. ``account_equity`` is
    injected (balance output2 equity parsing is deferred to the indicator slice).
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
                account_equity=account_equity,
                daily_pnl_pct=daily_pnl_pct,
                data_quality_status=data_quality_status,
                alert=alert,
                now=now_fn(),
            )
        )
        n += 1
        if max_ticks is not None and n >= max_ticks:
            break
        sleep_fn(interval_sec)
    return reports
