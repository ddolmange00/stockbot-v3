"""TradingLoop -- the Phase 5A-2 live/paper loop orchestrator.

This is the wiring that turns the per-tick seams (price feed + indicator feed) and the
pure deciders (activation, watcher, sizer, risk, entry decider, position manager) into a
running loop. It holds the only mutable state in the trading path: open positions, the
pullback watch queue, and the realized P&L that feeds the daily-loss gate. Everything it
calls is a pure function or a deterministic simulator; the loop itself does no I/O beyond
the injected EventLogWriter and an optional alert callback.

One ``tick()`` does two things, in this order:

  1. MANAGE open positions first. Each open symbol is re-priced from the feed and run
     through the PositionManager; a PARTIAL/FULL exit is sent to the broker and realized
     into P&L. Managing before entering means a stop that should fire this tick frees its
     slot before we consider new entries.

  2. ATTEMPT entries for candidates not already held. Per candidate: assemble signals ->
     activation -> watcher (queue upsert) -> (only when armed + triggering) size -> risk
     -> entry decision. Only ENTER_NOW / ENTER_SMALL reach the broker this slice;
     ENTER_LIMIT_PULLBACK is a resting-order intent deferred to the Phase 5B
     OrderStateMachine (filling it now at the limit price would fabricate a fill the
     market has not offered).

Honest no-entry by design: raw_rvol (activation gate) and atr (sizing gate) have no live
producer until the Phase 5D KIS adapter. Run with a NullIndicatorFeed and every candidate
sizes to qty=0 -> REJECT. No value is fabricated to manufacture an entry (W3).

GO-FLAT reject contract (memory: project-phase5a1-loop-helpers). A BUY is sent to the
broker BEFORE build_position validates it. If build_position then rejects with a reason
that implies real inventory we cannot manage -- STOP_AT_OR_ABOVE_FILL (W2),
CONSTRUCTION_ERROR (R-1), NONFINITE_INPUT -- the loop IMMEDIATELY sells the just-bought
shares back at market (go flat), records both fills, alerts, and does NOT retry the entry.
The other two rejects -- NOT_A_BUY_FILL / MISSING_STOP_LOSS -- are impossible after a valid
entering decision (the broker only fills BUYs; EntryDecision.__post_init__ requires a stop
for entering actions), so no inventory exists: alert as a wiring bug, never sell.
"""
from __future__ import annotations

import math
from collections.abc import Callable, Sequence
from dataclasses import dataclass, field, replace
from pathlib import Path

from dashboard.dashboard_producer import (
    WatchRow,
    build_dashboard_state,
    build_position_view,
    build_system_status,
    build_watchlist_view,
)
from engine.activation.activation.activation_engine import ActivationEngine
from engine.activation.activation.models import ActivationContext, ActivationResult
from engine.activation.watch.watch_queue import WatchQueue
from engine.activation.watch.watcher import Watcher
from engine.entry.assembly.position_factory import PositionBuildReject, build_position
from engine.entry.assembly.signals_assembler import assemble_signals
from engine.entry.entry_decider import EntryDecider, TriggerIntent
from engine.entry.execution.paper_broker import (
    OrderType,
    PaperBroker,
    PaperBrokerError,
    PaperFill,
)
from engine.measurement.event_logs import EventLogWriter
from engine.position.models import (
    ManageContext,
    ManageResult,
    Position,
    PositionAction,
    PositionState,
)
from engine.position.position_manager import PositionManager
from engine.risk.models import PortfolioState, RiskContext, RiskResult
from engine.risk.risk_engine import RiskEngine
from engine.risk.risk_score_tracker import RiskScoreTracker
from engine.risk.risk_sizer import RiskSizer, SizingResult, classify_market_cap_tier
from engine.shared.contracts.candidate_schema import CandidateItem
from engine.shared.contracts.dashboard_state import DashboardState
from engine.shared.contracts.entry_decision_schema import EntryAction, EntryDecision
from engine.shared.contracts.feed_models import DataFeedProtocol, IndicatorFeed, PriceSnapshot
from engine.shared.utils.atomic_json import write_json
from engine.shared.utils.logging import get_logger
from engine.shared.utils.time_utils import utc_now_iso

log = get_logger(__name__)

# Entering actions the paper loop fills this slice. ENTER_LIMIT_PULLBACK is intentionally
# NOT here: it is a resting-limit intent, filled by the Phase 5B OrderStateMachine.
_MARKET_ENTRIES = frozenset({EntryAction.ENTER_NOW, EntryAction.ENTER_SMALL})

# build_position rejects that imply we are holding shares we cannot manage -> go flat.
_GO_FLAT_REJECTS = frozenset({
    PositionBuildReject.STOP_AT_OR_ABOVE_FILL,
    PositionBuildReject.CONSTRUCTION_ERROR,
    PositionBuildReject.NONFINITE_INPUT,
})


@dataclass(frozen=True)
class LoopParams:
    """Neutral stand-ins for risk inputs with no live producer this slice.

    These only ever ADD a soft penalty (a downsize) or, for spread, BLOCK conservatively --
    none can fabricate a PASS that manufactures an entry. Tier is NOT a param anymore (audit
    2026-06-10 M4 parity): the paper loop derives it per candidate from market_cap_krw exactly
    like the live order loop — shadow-first gating needs the paper loop to size the way live
    would, or shadow performance is unrepresentative.
    """

    neutral_sector_score: float = 50.0   # no sector feed -> neutral; soft penalty only
    missing_spread_pct: float = 999.0     # absent/crossed book -> spread_too_wide block


@dataclass
class TickReport:
    """What one tick did. Pure observability -- the loop's behaviour does not depend on it."""

    tick: int
    skipped_no_snapshot: list[str] = field(default_factory=list)
    managed: list[str] = field(default_factory=list)
    exits: list[str] = field(default_factory=list)
    entered: list[str] = field(default_factory=list)
    rejected: list[str] = field(default_factory=list)
    blocked: list[str] = field(default_factory=list)
    go_flat: list[str] = field(default_factory=list)
    wiring_bugs: list[str] = field(default_factory=list)


class TradingLoop:
    """Owns the mutable trading state and advances it one tick at a time."""

    def __init__(
        self,
        *,
        feed: DataFeedProtocol,
        indicators: IndicatorFeed,
        watcher: Watcher,
        activation: ActivationEngine,
        risk_engine: RiskEngine,
        sizer: RiskSizer,
        decider: EntryDecider,
        broker: PaperBroker,
        position_manager: PositionManager,
        event_log: EventLogWriter,
        risk_tracker: RiskScoreTracker,
        candidates: Sequence[CandidateItem],
        run_id: str,
        trading_date: str,
        initial_equity_krw: float,
        params: LoopParams | None = None,
        alert: Callable[[str], None] | None = None,
        kill_switch_active: Callable[[], bool] | None = None,
        data_quality_status: Callable[[], str] | None = None,
    ) -> None:
        self._feed = feed
        self._indicators = indicators
        self._watcher = watcher
        self._activation = activation
        self._risk_engine = risk_engine
        self._sizer = sizer
        self._decider = decider
        self._broker = broker
        self._position_manager = position_manager
        self._event_log = event_log
        self._risk_tracker = risk_tracker
        self._candidates = tuple(candidates)
        self._run_id = run_id
        self._trading_date = trading_date
        self._initial_equity = float(initial_equity_krw)
        self._p = params or LoopParams()
        self._alert = alert
        self._kill_switch_active = kill_switch_active or (lambda: False)
        self._data_quality_status = data_quality_status or (lambda: "OK")

        self._queue = WatchQueue()
        self._positions: dict[str, Position] = {}
        # entry cash outlay (positive KRW, incl. commission) still attributable to each open
        # symbol; used to allocate cost basis when a partial/full exit realizes P&L.
        self._entry_cost: dict[str, float] = {}
        # go-flat-failed UNMANAGED inventory: shares bought but neither manageable (build_position
        # rejected) nor sellable (the go-flat sell-back was rejected). symbol -> (qty, cost_price).
        # It has NO managed Position yet is REAL committed exposure, so it must count toward the
        # RG-M2 gross cap (see _gross_exposure_krw) -- mirrors the live order_loop counting naked
        # holdings via the broker balance. Accumulates across ticks; never auto-cleared (manual
        # flatten is out-of-loop, and dropping it would re-open the cap fail-open).
        self._unmanaged_inventory: dict[str, tuple[int, float]] = {}
        self._realized_pnl_krw = 0.0
        self._tick_count = 0

        # dashboard-projection tracking (read by dashboard_state(); not in the trade path)
        self._last_price: dict[str, float] = {}      # latest priced observation per symbol
        self._low_water: dict[str, float] = {}        # min seen price since entry (for mae_r)
        self._last_action: dict[str, str] = {}        # last PositionAction value per symbol
        self._watch_rows: dict[str, WatchRow] = {}    # latest evaluated non-held candidate row

    # ----- read-only state accessors (DashboardState producer / tests consume these) -----

    @property
    def positions(self) -> dict[str, Position]:
        return dict(self._positions)

    @property
    def queue(self) -> WatchQueue:
        return self._queue

    @property
    def realized_pnl_krw(self) -> float:
        return self._realized_pnl_krw

    @property
    def equity_krw(self) -> float:
        return self._initial_equity + self._realized_pnl_krw

    @property
    def daily_pnl_pct(self) -> float:
        if self._initial_equity <= 0:
            return 0.0
        return self._realized_pnl_krw / self._initial_equity * 100.0

    # ------------------------- dashboard projection -------------------------

    def dashboard_state(self) -> DashboardState:
        """Project the current loop state onto the read-only dashboard_state.v1 contract."""
        now = utc_now_iso()
        positions = tuple(
            build_position_view(
                position,
                current_price=self._last_price.get(symbol),
                low_water=self._low_water.get(symbol),
                next_action=self._last_action.get(symbol, PositionAction.HOLD.value),
            )
            for symbol, position in self._positions.items()
        )
        watchlist = tuple(build_watchlist_view(row) for row in self._watch_rows.values())
        system = build_system_status(
            kill_switch_active=self._kill_switch_active(),
            kill_switch_reason=None,
            data_quality_raw=self._data_quality_status(),
            daily_pnl_krw=self._realized_pnl_krw,
            generated_at=now,
        )
        return build_dashboard_state(
            system=system, positions=positions, watchlist=watchlist, generated_at=now
        )

    def write_dashboard(self, state_dir: str | Path) -> None:
        """Atomically write the current dashboard projection to <state_dir>/dashboard.json."""
        write_json(Path(state_dir) / "dashboard.json", self.dashboard_state().to_dict())

    # ------------------------------- tick -------------------------------

    def tick(self) -> TickReport:
        """Advance the loop one observation: manage open positions, then attempt entries."""
        self._tick_count += 1
        report = TickReport(tick=self._tick_count)

        self._manage_open_positions(report)

        # Kill switch / bad data quality block ALL new entries this tick (KillSwitch
        # semantics). Existing positions were already managed above.
        if self._kill_switch_active():
            return report
        if self._data_quality_status() in ("STALE", "CORRUPT"):
            return report

        for candidate in self._candidates:
            if candidate.symbol in self._positions:
                continue  # already held -> never double-enter; managed in pass 1
            self._attempt_entry(candidate, report)

        return report

    # --------------------------- position management ---------------------------

    def _manage_open_positions(self, report: TickReport) -> None:
        for symbol in tuple(self._positions):  # snapshot keys -- we mutate the dict
            position = self._positions[symbol]
            snapshot = self._feed.get_snapshot(symbol)
            if snapshot is None or not snapshot.has_finite_price():
                # transient gap: cannot re-price -> leave the position unchanged this tick
                report.skipped_no_snapshot.append(symbol)
                continue

            self._last_price[symbol] = snapshot.price
            self._low_water[symbol] = min(self._low_water.get(symbol, snapshot.price), snapshot.price)

            data_ok = self._data_quality_status() not in ("STALE", "CORRUPT")
            result = self._position_manager.manage(
                position, ManageContext(last_price=snapshot.price, data_ok=data_ok)
            )
            self._event_log.position_action(result)
            self._last_action[symbol] = result.action.value
            report.managed.append(symbol)

            if result.action in (PositionAction.PARTIAL_EXIT, PositionAction.FULL_EXIT):
                self._execute_exit(symbol, position, result.exit_qty, result.exit_price)
                report.exits.append(symbol)

            self._apply_manage_result(symbol, position, result)

    def _execute_exit(
        self, symbol: str, position: Position, exit_qty: int, exit_price: float | None
    ) -> None:
        if exit_qty < 1 or exit_price is None or not math.isfinite(exit_price):
            # A manager that asks for an exit must hand a finite qty+price. Treat the
            # contradiction as a wiring bug rather than crashing the loop or guessing.
            self._wiring_alert(
                f"exit requested for {symbol} with invalid qty/price "
                f"(qty={exit_qty}, price={exit_price!r}) -- no broker order sent"
            )
            return
        exit_fill = self._broker.fill_exit(
            run_id=position.run_id, symbol=symbol, qty=exit_qty,
            price=exit_price, order_type=OrderType.MARKET,
        )
        self._event_log.paper_order(exit_fill)
        self._realize_exit(symbol, position, exit_qty, exit_fill)

    def _apply_manage_result(
        self, symbol: str, position: Position, result: ManageResult
    ) -> None:
        if result.new_qty_open <= 0 or result.new_state == PositionState.EXITED:
            self._positions.pop(symbol, None)
            self._entry_cost.pop(symbol, None)
            self._low_water.pop(symbol, None)
            self._last_action.pop(symbol, None)
            return
        self._positions[symbol] = replace(
            position,
            current_stop=result.new_stop_loss,
            qty_open=result.new_qty_open,
            high_water_price=result.new_high_water,
            state=result.new_state,
        )

    def _realize_exit(
        self, symbol: str, position: Position, exit_qty: int, exit_fill: PaperFill
    ) -> None:
        # Allocate cost basis from the still-open entry outlay, proportional to shares sold.
        # position.qty_open is the pre-exit open qty (we realize before rebuilding).
        outlay = self._entry_cost.get(symbol, 0.0)
        cost_per_share = outlay / position.qty_open if position.qty_open > 0 else 0.0
        cost_alloc = cost_per_share * exit_qty
        # net_cash_krw is signed: a SELL is a positive inflow. realized = proceeds - basis.
        self._realized_pnl_krw += exit_fill.net_cash_krw - cost_alloc
        self._entry_cost[symbol] = outlay - cost_alloc

    # ------------------------------- entries -------------------------------

    def _attempt_entry(self, candidate: CandidateItem, report: TickReport) -> None:
        symbol = candidate.symbol
        snapshot = self._feed.get_snapshot(symbol)
        if snapshot is None or not snapshot.has_finite_price():
            report.skipped_no_snapshot.append(symbol)
            return

        raw_rvol = self._finite_or_zero(self._indicators.get_rvol(symbol))
        signals = assemble_signals(candidate, snapshot)
        # Tier from the candidate's stamped market cap (M4 parity with the live loop) — one
        # derivation shared by activation and the sizer this attempt.
        tier = classify_market_cap_tier(candidate.market_cap_krw)
        activation = self._activation.evaluate(
            ActivationContext(
                symbol=symbol,
                candidate_type=candidate.candidate_types[0],
                activation_required=candidate.activation_required,
                raw_rvol=raw_rvol,
                signals=signals,
                tier=tier,
            )
        )

        watch = self._watcher.evaluate(candidate, snapshot)
        self._queue.update(symbol, watch, snapshot.ts_iso)
        trigger = watch.intent

        # Risk + sizing are only consulted at the entry boundary: armed AND a live trigger
        # that can fill (architecture state flow: ...TRIGGERED -> RISK_CHECK -> ENTER). For
        # non-entry states the decider maps activation/trigger to WATCH_TRIGGER /
        # QUEUE_PULLBACK / REJECT directly; a passing RiskResult selects that branch (no
        # hard block exists off the entry path -- kill switch / daily loss are enforced at
        # the entry boundary below and at tick scope).
        triggering = activation.activated and trigger in (
            TriggerIntent.IMMEDIATE, TriggerIntent.PULLBACK_LIMIT,
        )
        if triggering:
            sizing = self._sizer.size_long(
                entry_price=snapshot.price,
                atr=self._finite_or_zero(self._indicators.get_atr(symbol)),
                account_equity=self.equity_krw,
                tier=tier,
            )
            if sizing.sizable:
                risk = self._risk_engine.evaluate(
                    self._risk_context(candidate, snapshot, sizing, raw_rvol),
                    self._portfolio_state(),
                    rr_ratio=None,  # rr_checked=False -> decider downsizes, never blocks
                )
            else:
                risk = RiskResult.passed((), rr_checked=False)
        else:
            sizing = self._sizer.size_long(  # produces a non-sizable result off-trigger
                entry_price=snapshot.price, atr=0.0,
                account_equity=self.equity_krw, tier=tier,
            )
            risk = RiskResult.passed((), rr_checked=False)

        decision = self._decider.decide(
            run_id=self._run_id,
            trading_date=self._trading_date,
            symbol=symbol,
            activation=activation,
            trigger=trigger,
            risk=risk,
            sizing=sizing,
            entry_price=snapshot.price,
            enter_small_threshold=self._risk_tracker.get_dynamic_threshold(),
            limit_price=watch.limit_price,
        )
        self._event_log.entry_decision(decision)
        if risk.allowed:
            self._risk_tracker.record(symbol, risk.risk_score, self._trading_date)

        self._record_watch_row(candidate, snapshot, activation, decision)
        self._route_decision(decision, snapshot, report)

    def _record_watch_row(
        self,
        candidate: CandidateItem,
        snapshot: PriceSnapshot,
        activation: ActivationResult,
        decision: EntryDecision,
    ) -> None:
        self._watch_rows[candidate.symbol] = WatchRow(
            symbol=candidate.symbol,
            state=activation.state.value,
            score=candidate.context_score,
            decision=decision.action.value,
            missing_confirmations=tuple(activation.unmet),
            hard_blocks=(decision.hard_block,) if decision.hard_block else (),
            sl=decision.stop_loss,
            spread_pct=self._spread_pct(snapshot),
        )

    def _route_decision(
        self, decision: EntryDecision, snapshot: PriceSnapshot, report: TickReport
    ) -> None:
        symbol = decision.symbol
        if decision.action == EntryAction.BLOCK:
            report.blocked.append(symbol)
            return
        if decision.action not in _MARKET_ENTRIES:
            # WATCH_TRIGGER / QUEUE_PULLBACK / REJECT / ENTER_LIMIT_PULLBACK(deferred to 5B)
            report.rejected.append(symbol)
            return
        self._fill_and_build(decision, snapshot, report)

    def _fill_and_build(
        self, decision: EntryDecision, snapshot: PriceSnapshot, report: TickReport
    ) -> None:
        symbol = decision.symbol
        entry_fill = self._broker.fill_entry(decision)
        self._event_log.paper_order(entry_fill)

        result = build_position(entry_fill, decision)
        if result.ok:
            position = result.position
            self._positions[symbol] = position
            # entry outlay (positive KRW): BUY net_cash is negative (gross + commission).
            self._entry_cost[symbol] = -entry_fill.net_cash_krw
            self._last_price[symbol] = entry_fill.fill_price
            self._low_water[symbol] = entry_fill.fill_price
            self._last_action[symbol] = PositionAction.HOLD.value
            self._watch_rows.pop(symbol, None)  # now held -> shows in positions, not watchlist
            report.entered.append(symbol)
            return

        if result.reject in _GO_FLAT_REJECTS:
            self._go_flat(symbol, entry_fill, snapshot, result.detail)
            report.go_flat.append(symbol)
            return

        # NOT_A_BUY_FILL / MISSING_STOP_LOSS: impossible after a valid entering decision, so
        # no inventory exists -> wiring bug, alert only, never sell.
        self._wiring_alert(
            f"build_position wiring bug for {symbol}: {result.reject} ({result.detail}); "
            f"no inventory assumed, no go-flat sell"
        )
        report.wiring_bugs.append(symbol)

    def _go_flat(
        self, symbol: str, entry_fill: PaperFill, snapshot: PriceSnapshot, detail: str
    ) -> None:
        """Sell back shares we just bought but cannot manage. Never retry the entry.

        If the sell itself fails, the bought shares are REAL inventory that is now
        unmanaged (build_position already rejected it, so no valid Position can hold it).
        We must not crash the tick and let it vanish silently -- surface a CRITICAL alert
        naming the held qty so it can be flattened by hand. The entry-leg outflow is still
        recorded; the (failed) exit is not.
        """
        try:
            exit_fill = self._broker.fill_exit(
                run_id=entry_fill.run_id, symbol=symbol, qty=entry_fill.qty,
                price=snapshot.price, order_type=OrderType.MARKET,
            )
        except PaperBrokerError as exc:
            self._realized_pnl_krw += entry_fill.net_cash_krw  # entry outflow is real
            # REAL bought shares with no managed Position -> track them so the RG-M2 gross cap
            # counts this naked exposure (a new entry must not pile risk on top while the cap
            # reads the book as empty -- the exact fail-open the live _compute_gross_exposure
            # closes by counting balance holdings). Cost basis = snapshot.price (the MARKET price
            # when we bought), NOT entry_fill.fill_price: the fill can be non-finite/<=0 on a
            # NONFINITE_INPUT go-flat (a faulted broker), which would make gross NaN -> `NaN > cap`
            # is always False -> cap silently fail-OPEN. snapshot.price is finite & > 0 by the
            # has_finite_price() gate in _attempt_entry, so the gross stays finite and conservative
            # (market value at failure; it is NOT re-priced on later ticks -- a fault-only CRITICAL
            # state already demanding a manual flatten). A repeat same-symbol failure is a distinct
            # lot -> accumulate qty (risk-summed; this symbol is not duplicate-blocked for a managed
            # re-entry, but both lots count toward gross so total risk stays bounded). Only a real
            # (>= 1) bought qty is tracked: a faulted broker returning qty <= 0 has no inventory, and
            # a negative qty would UNDER-count gross (fail-open) -- so guard it (parity with the
            # managed side's qty_initial >= 1 invariant).
            if entry_fill.qty >= 1:
                prev_qty, _ = self._unmanaged_inventory.get(symbol, (0, snapshot.price))
                self._unmanaged_inventory[symbol] = (prev_qty + entry_fill.qty, snapshot.price)
            self._alert_now(
                f"CRITICAL GO-FLAT FAILED {symbol}: bought {entry_fill.qty} (unmanageable: "
                f"{detail}) but the sell-back order was rejected ({exc}). "
                f"{entry_fill.qty} shares are UNMANAGED -- flatten manually. Entry NOT retried."
            )
            return
        self._event_log.paper_order(exit_fill)
        # Both legs realize against P&L (a small certain loss from costs + slippage).
        self._realized_pnl_krw += entry_fill.net_cash_krw + exit_fill.net_cash_krw
        self._alert_now(
            f"GO-FLAT {symbol}: bought {entry_fill.qty} then could not build a managed "
            f"position ({detail}); sold back at market. Entry NOT retried."
        )

    # ------------------------------- helpers -------------------------------

    def _risk_context(
        self,
        candidate: CandidateItem,
        snapshot: PriceSnapshot,
        sizing: SizingResult,
        raw_rvol: float,
    ) -> RiskContext:
        return RiskContext(
            symbol=candidate.symbol,
            proposed_price=snapshot.price,
            proposed_stop_loss=sizing.stop_loss,
            proposed_qty=sizing.qty,
            current_spread_pct=self._spread_pct(snapshot),
            volume_ratio=raw_rvol,  # relative volume; 0.0 when no indicator producer
            candidate_risk_flags=candidate.risk_flags,
            rsi_14=None,            # no RSI feed -> no penalty applied
            is_mtf_aligned=False,   # no MTF feed -> conservative; soft penalty only
            sector_score=self._p.neutral_sector_score,
        )

    def _gross_price(self, symbol: str, cost_basis: float) -> float:
        """Per-symbol MARKET-value price for the gross cap: the latest priced sighting if finite
        and > 0, else ``cost_basis`` (never fabricate). Mirrors the live order_loop pricing chain
        (snap/last_price preferred; cost basis only as the finite fallback).

        CONTRACT: callers MUST pass a finite, > 0 ``cost_basis`` (managed: Position.entry_price,
        finite by invariant and > 0 from a real fill; unmanaged: snapshot.price, finite & > 0 by
        the has_finite_price() gate). A NaN/negative result would make gross NaN/under-counted and
        the cap fail-OPEN, so the fallback is only ever a sound positive price."""
        px = self._last_price.get(symbol)
        if px is not None and math.isfinite(px) and px > 0:
            return px
        return cost_basis

    def _gross_exposure_krw(self) -> float:
        """Committed gross notional (KRW) of ALL bot-owned exposure — RG-M2 parity with the live
        order-path :func:`order_loop._compute_gross_exposure`, ported to the paper model.

        Counts two sources, exactly as the live cap counts every capital-committing holding:
          1. managed ``self._positions`` (``qty_open * price``). Held positions all carry
             ``qty_open >= 1`` (zero/exited ones are popped in :meth:`_apply_manage_result`).
          2. go-flat-failed ``self._unmanaged_inventory`` — REAL bought shares with no managed
             Position. The live computation counts naked/unmanaged holdings via the broker balance
             so a new entry can't pile risk on top while the cap reads the book as empty (Codex
             /codex-safety CRITICAL); the paper model has no balance ledger, so this tracks them.
             A managed re-entry of the same symbol is a SEPARATE real lot, so the two are SUMMED
             (a lot is only ever in one dict — never double-counted).

        The paper loop holds NO working/resting BUY commitments: every entry is an immediate market
        fill (:meth:`_fill_and_build`) and PULLBACK_LIMIT is routed to ``rejected`` rather than left
        resting (see :meth:`_route_decision`). So the live open-BUY term has no analog here.

        Price is MARKET value with a finite fallback (:meth:`_gross_price`): the latest priced
        sighting (``_last_price``, refreshed for every held symbol earlier this tick in
        :meth:`_manage_open_positions`) else the cost basis (entry/fill price — a Position guarantees
        entry_price finite). Same-tick entries are bound because ``self._positions`` /
        ``self._unmanaged_inventory`` grow as candidates fill/fail and :meth:`_portfolio_state`
        re-reads them on each attempt (the proposed entry is added by the RiskEngine as
        ``proposed_notional`` and is NOT yet in ``_positions`` — no double count; entries reaching
        the gross check are always NEW *managed* symbols via the candidate-loop skip and
        ``_chk_duplicate``, which key on ``_positions`` only — an unmanaged-but-not-managed symbol
        can be re-attempted, and then its proposed adds to its own already-counted unmanaged lot,
        which is the conservative direction for a cap). Every term is non-negative.
        """
        total = 0.0
        for symbol, position in self._positions.items():
            total += position.qty_open * self._gross_price(symbol, position.entry_price)
        for symbol, (qty, cost) in self._unmanaged_inventory.items():
            total += qty * self._gross_price(symbol, cost)
        return total

    def _portfolio_state(self) -> PortfolioState:
        return PortfolioState(
            kill_switch_active=self._kill_switch_active(),
            daily_pnl_pct=self.daily_pnl_pct,
            open_symbols=frozenset(self._positions),
            account_equity=self.equity_krw,
            data_quality_status=self._data_quality_status(),
            # RG-M2: 라이브 order-path와 동일한 gross 노출 cap을 섀도우 paper 경로에도 집행 — 5*20% 같은
            # 누적 과노출이 paper P&L에서만 허용되어 라이브 리스크 프로파일과 발산하던 갭 차단.
            gross_exposure_krw=self._gross_exposure_krw(),
        )

    def _spread_pct(self, snapshot: PriceSnapshot) -> float:
        bid, ask = snapshot.bid, snapshot.ask
        if bid is None or ask is None or not math.isfinite(bid) or not math.isfinite(ask):
            return self._p.missing_spread_pct  # absent book -> conservative wide -> block
        if ask < bid:
            return self._p.missing_spread_pct  # crossed book is bad data
        mid = (bid + ask) / 2.0
        if mid <= 0:
            return self._p.missing_spread_pct
        return (ask - bid) / mid * 100.0

    @staticmethod
    def _finite_or_zero(value: float | None) -> float:
        if value is None:
            return 0.0
        fv = float(value)
        return fv if math.isfinite(fv) else 0.0

    def _alert_now(self, message: str) -> None:
        log.warning("loop_alert", extra={"alert_detail": message})
        if self._alert is not None:
            self._alert(message)

    def _wiring_alert(self, message: str) -> None:
        log.error("loop_wiring_bug", extra={"alert_detail": message})
        if self._alert is not None:
            self._alert(message)
