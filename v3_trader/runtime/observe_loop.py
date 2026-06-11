"""Read-only live observe loop (Phase 5D-2b-3 / b3-②).

This is the FIRST end-to-end wiring of the live KIS paper runtime — and it submits
NO orders. Its job is to exercise the b2 pure tracking layer (run_context provenance,
position ownership, paper broker-view inference, the entry gate) against the REAL KIS
paper account, so the seams are proven live before b3-③ sends the first autonomous order.

Structural no-order guarantee: this module imports NO order client. The only KIS client
it constructs is :class:`KisReadOnlyClient`, which has no order path by construction
(5D-1). There is therefore no code path here that can submit/cancel/replace — ``orders_submitted``
is a literal 0, not a runtime tally.

One observe pass (``observe_once``):

  1. AUTH PROBE (fail-fast): issue the KIS token up front so bad credentials fail the
     pass immediately with a clear KisAuthError, before any balance/quote logic.
  2. BALANCE POLL: read holdings. A holding with an unusable purchase price raises
     BalanceParseError (fail-loud, never a fabricated 0 cost basis) — propagated here.
  3. OWNERSHIP: classify each holding bot-owned vs external. With no bot orders yet the
     manual 빙그레 position classifies EXTERNAL and is quarantined from the gate.
  4. RECONCILE: infer per-order broker views from the balance (paper has no per-order
     broker state) and sweep them through the reconciler — the live exercise of the 5C-1
     seam. With no local orders this is benign/empty, which is the honest current state.
  5. SNAPSHOTS: pull a live PriceSnapshot for every held + candidate symbol (None = a
     transient gap, never fabricated).
  6. GATE: evaluate the NEW-ENTRY gate for each candidate (kill switch / blocked union /
     external quarantine). Observe only — the decision is logged, never acted on.

Pure-of-network only where it can be: ``observe_once`` takes already-constructed,
injectable collaborators (client/feed/osm/reconciler) so tests drive it with a
MockTransport. The fail-fast errors propagate by design — an observe pass that cannot
authenticate or cannot trust the balance must surface loudly, not press on.
"""
from __future__ import annotations

import argparse
import math
import secrets
import sys
import time
from collections.abc import Callable, Iterable, Sequence
from dataclasses import dataclass, replace
from datetime import datetime
from pathlib import Path

from common.contracts.candidate_schema import CandidateItem
from common.contracts.dashboard_state import (
    DASHBOARD_STATE_SCHEMA,
    DashboardState,
    SystemStatus,
    WatchlistView,
)
from common.utils.atomic_json import append_jsonl, write_json
from common.utils.env_loader import Settings, TraderEnvGuard, load_env
from common.utils.logging import configure_logging, get_logger
from common.utils.time_utils import (
    is_kr_continuous_session,
    market_trading_date,
    utc_now_iso,
)
from v3_trader.activation.activation_engine import ActivationEngine
from v3_trader.activation.conditions import build_default_conditions
from v3_trader.activation.defaults import DEFAULT_CORROBORATION_MAP
from v3_trader.activation.models import ActivationContext
from v3_trader.activation.rvol_band import RvolBandClassifier
from v3_trader.entry.entry_decider import TriggerIntent
from v3_trader.execution.entry_gate import (
    GateAction,
    GateDecision,
    evaluate_gate,
    union_blocked_symbols,
)
from v3_trader.execution.kis_client import KisReadOnlyClient
from v3_trader.execution.kis_feed import KisDataFeed
from v3_trader.execution.kis_order_records import Holding
from v3_trader.execution.kis_paper_broker_view import build_paper_broker_views
from v3_trader.execution.kospi_regime_feed import KospiRegimeFeed
from v3_trader.execution.order_reconciler import ReconcileFinding, Reconciler
from v3_trader.execution.order_state_machine import OrderStateMachine
from v3_trader.execution.position_ownership import OwnershipReport, classify_holdings
from v3_trader.feed.models import DataFeedProtocol, PriceSnapshot
from v3_trader.loop.signals_assembler import assemble_signals, kospi_regime_signals
from v3_trader.position.risk_sizer import classify_market_cap_tier
from v3_trader.runtime.live_boot import LiveRuntime, build_live_runtime
from v3_trader.runtime.observation_history import (
    ObservationHistoryStore,
    update_observation_day,
)
from v3_trader.watch.watcher import Watcher

# Entry dry-run constants (mirror the loop's neutral stand-ins). There is NO live RVOL
# producer for KIS yet, so the dry-run feeds raw_rvol=0.0 exactly as the loop's
# NullIndicatorFeed would — activation then honestly reports rvol_confirm as unmet rather
# than fabricating a band. The dry-run's value is the WATCHER firing on live prices.
# Tier mirrors the live loop's M4 derivation (classify_market_cap_tier from the candidate's
# stamped market cap) so the dry-run predicts the same activation gates the loop would apply.
_DRY_RUN_RAW_RVOL = 0.0
_TRIGGERING_INTENTS = frozenset({TriggerIntent.IMMEDIATE, TriggerIntent.PULLBACK_LIMIT})
_RVOL_BAND_LOG_NAME = "rvol_band_log.jsonl"

log = get_logger(__name__)

_RECONCILE_LOG_NAME = "reconciliation_log.jsonl"


@dataclass(frozen=True)
class ObserveRuntime:
    """The read-only collaborators assembled from a :class:`LiveRuntime`. No order path."""

    client: KisReadOnlyClient
    feed: DataFeedProtocol
    osm: OrderStateMachine
    reconciler: Reconciler
    activation: ActivationEngine
    watcher: Watcher
    kospi_regime_feed: KospiRegimeFeed | None = None  # market-wide KOSPI regime (kospi_trend_ok dry-run)


@dataclass(frozen=True)
class EntryEvalRow:
    """One candidate's no-order entry dry-run on live prices.

    Runs the real activation + watcher path so we can verify, before any autonomous order,
    that the live snapshot actually drives the decision precursors — the watcher firing on
    real key-level crosses (the V2 vwap-field-name class of bug would surface here as a
    watcher that never triggers). ``would_trigger`` means all precursors aligned (activated
    AND a fillable trigger AND the gate open); it is NOT a claim an order was or would be
    placed — sizing/risk are not run here (no live RVOL/ATR producer yet).
    """

    symbol: str
    activation_state: str
    activated: bool
    unmet: tuple[str, ...]          # conditions blocking activation (incl. rvol_confirm)
    trigger_intent: str
    limit_price: float | None
    gate_allowed: bool
    would_trigger: bool

    def to_dict(self) -> dict[str, object]:
        return {
            "symbol": self.symbol,
            "activation_state": self.activation_state,
            "activated": self.activated,
            "unmet": list(self.unmet),
            "trigger_intent": self.trigger_intent,
            "limit_price": self.limit_price,
            "gate_allowed": self.gate_allowed,
            "would_trigger": self.would_trigger,
        }


@dataclass(frozen=True)
class ObserveReport:
    """What one observe pass saw. Pure observability — strictly read-only, 0 orders."""

    run_id: str
    auth_ok: bool
    holdings: tuple[Holding, ...]
    ownership: OwnershipReport
    reconcile_findings: tuple[ReconcileFinding, ...]
    blocked_symbols: frozenset[str]
    snapshots: dict[str, PriceSnapshot | None]
    gate_decisions: dict[str, GateDecision]
    entry_evals: dict[str, EntryEvalRow]
    orders_submitted: int = 0  # structural: this module has no order client

    def redacted(self) -> dict[str, object]:
        """Secret-free summary safe to log (account is already hashed in provenance)."""
        return {
            "run_id": self.run_id,
            "auth_ok": self.auth_ok,
            "orders_submitted": self.orders_submitted,
            "holdings": [{"symbol": h.symbol, "qty": h.qty} for h in self.holdings],
            "ownership": self.ownership.to_dict(),
            "blocked_symbols": sorted(self.blocked_symbols),
            "priced_symbols": sorted(s for s, snap in self.snapshots.items() if snap is not None),
            "unpriced_symbols": sorted(s for s, snap in self.snapshots.items() if snap is None),
            "gate": {s: d.to_dict() for s, d in self.gate_decisions.items()},
            "entry_evals": {s: r.to_dict() for s, r in self.entry_evals.items()},
            "reconcile": [f.to_dict() for f in self.reconcile_findings],
        }


def build_observe_runtime(
    runtime: LiveRuntime,
    *,
    finding_sink: Callable[[dict[str, object]], None] | None = None,
    sleep_fn: Callable[[float], None] = time.sleep,
    with_depth: bool = True,
    enable_kospi_regime: bool = False,
) -> ObserveRuntime:
    """Assemble the read-only collaborators from a booted :class:`LiveRuntime`.

    The client + feed share the runtime's token manager and httpx client (single token
    issuance). A fresh OrderStateMachine is created empty: b3-② tracks no orders, but the
    reconciler still sweeps it so the seam is exercised against live balance data.
    """
    client = KisReadOnlyClient(
        runtime.config, runtime.token_manager, runtime.http, sleep_fn=sleep_fn
    )
    feed = KisDataFeed(client, with_depth=with_depth)
    osm = OrderStateMachine()
    reconciler = Reconciler(osm, finding_sink=finding_sink)
    # Entry dry-run collaborators (pure). The rvol band classifier only READS its log to
    # derive thresholds (classify(), not record()), so the dry-run writes nothing here; an
    # empty/short log simply yields the fallback thresholds.
    activation = ActivationEngine(
        RvolBandClassifier(runtime.partition.log_dir / _RVOL_BAND_LOG_NAME),
        build_default_conditions(),
        DEFAULT_CORROBORATION_MAP,
    )
    watcher = Watcher()
    # KOSPI regime is read-only (index daily fetch) and order-free, so observe can evaluate
    # kospi_trend_ok live for the dry-run. Opt-in: the loop's main() enables it; tests and the
    # order-loop (which uses its own opt-in regime paired with live indicators) leave it off.
    kospi_regime_feed = KospiRegimeFeed(client) if enable_kospi_regime else None
    return ObserveRuntime(
        client=client, feed=feed, osm=osm, reconciler=reconciler,
        activation=activation, watcher=watcher, kospi_regime_feed=kospi_regime_feed,
    )


def observe_once(
    runtime: LiveRuntime,
    obs: ObserveRuntime,
    *,
    candidates: Sequence[CandidateItem] = (),
    kill_switch_active: bool = False,
    protective_blocked: Iterable[str] = (),
    bot_owned_symbols: Iterable[str] = (),
) -> ObserveReport:
    """Run ONE read-only observe pass. Submits no orders.

    Fail-fast / fail-loud by design: a token-issuance failure (KisAuthError), a KIS API
    error on the balance read (KisApiError), or an unparseable holding (BalanceParseError)
    propagate — an observe pass that cannot authenticate or cannot trust the balance must
    surface loudly rather than press on with fabricated state.
    """
    candidate_symbols = list(dict.fromkeys(c.symbol for c in candidates))

    # 1. AUTH PROBE — fail-fast before any balance/quote logic. Shares the token manager
    #    the client's transport uses, so this is the single real issuance for the pass.
    runtime.token_manager.token()

    # 2. BALANCE POLL — propagates BalanceParseError (no silent 0 cost basis) / KisApiError.
    holdings = tuple(obs.client.get_balance())

    # 3. OWNERSHIP — anything not positively bot-owned is external/quarantined (fail-safe).
    ownership = classify_holdings(holdings, bot_owned_symbols)

    # 4. RECONCILE — infer per-order broker views from the balance, sweep through 5C-1.
    orders = obs.osm.all_orders()
    views = build_paper_broker_views(orders, holdings, ownership.external_symbols)
    findings = obs.reconciler.reconcile_all(views)
    blocked = union_blocked_symbols(obs.reconciler.symbols_blocked(), protective_blocked)

    # 5. SNAPSHOTS — held + candidate symbols (dedup, stable order). None = transient gap.
    watch = list(dict.fromkeys([h.symbol for h in holdings] + candidate_symbols))
    snapshots: dict[str, PriceSnapshot | None] = {s: obs.feed.get_snapshot(s) for s in watch}

    # 6. GATE — observe only. The decision is recorded, never acted on (no order client).
    gate_decisions = {
        s: evaluate_gate(
            action=GateAction.ENTRY,
            symbol=s,
            kill_switch_active=kill_switch_active,
            blocked_symbols=blocked,
            external_symbols=ownership.external_symbols,
        )
        for s in candidate_symbols
    }

    # 7. ENTRY DRY-RUN — run the real activation + watcher on live prices (no order). Skips a
    #    candidate with no usable snapshot (transient gap) — cannot evaluate without a price.
    entry_evals: dict[str, EntryEvalRow] = {}
    for candidate in candidates:
        snap = snapshots.get(candidate.symbol)
        if snap is None or not snap.has_finite_price():
            continue
        entry_evals[candidate.symbol] = _dry_run_entry(
            obs, candidate, snap, gate_decisions[candidate.symbol].allowed
        )

    report = ObserveReport(
        run_id=runtime.run_id,
        auth_ok=True,
        holdings=holdings,
        ownership=ownership,
        reconcile_findings=findings,
        blocked_symbols=blocked,
        snapshots=snapshots,
        gate_decisions=gate_decisions,
        entry_evals=entry_evals,
    )
    log.info("observe_pass", extra={"observe": report.redacted()})
    return report


def _dry_run_entry(
    obs: ObserveRuntime,
    candidate: CandidateItem,
    snapshot: PriceSnapshot,
    gate_allowed: bool,
) -> EntryEvalRow:
    """Evaluate the activation + watcher precursors for one candidate on a live snapshot.

    No sizing/risk/order — raw_rvol is the honest no-producer 0.0 (mirrors NullIndicatorFeed),
    so activation surfaces rvol_confirm as unmet rather than fabricating a band. The watcher
    intent IS live and meaningful (real price vs the candidate's key levels).
    """
    primary_type = candidate.candidate_types[0] if candidate.candidate_types else ""
    # Market-wide KOSPI regime (cached once per trading date). None -> kospi_* omitted ->
    # kospi_trend_ok NA. With it enabled the dry-run shows the real kospi_trend_ok verdict.
    regime = obs.kospi_regime_feed.get_regime() if obs.kospi_regime_feed is not None else None
    activation = obs.activation.evaluate(
        ActivationContext(
            symbol=candidate.symbol,
            candidate_type=primary_type,
            activation_required=candidate.activation_required,
            raw_rvol=_DRY_RUN_RAW_RVOL,
            signals={**assemble_signals(candidate, snapshot), **kospi_regime_signals(regime)},
            tier=classify_market_cap_tier(candidate.market_cap_krw),
        )
    )
    watch = obs.watcher.evaluate(candidate, snapshot)
    triggering = watch.intent in _TRIGGERING_INTENTS
    return EntryEvalRow(
        symbol=candidate.symbol,
        activation_state=activation.state.value,
        activated=activation.activated,
        unmet=activation.unmet,
        trigger_intent=watch.intent.value,
        limit_price=watch.limit_price,
        gate_allowed=gate_allowed,
        would_trigger=activation.activated and triggering and gate_allowed,
    )


def _observe_spread_pct(snap: PriceSnapshot | None) -> float | None:
    """(ask - bid) / mid * 100 from a snapshot, or None when the book is absent/crossed."""
    if snap is None:
        return None
    bid, ask = snap.bid, snap.ask
    if bid is None or ask is None or not math.isfinite(bid) or not math.isfinite(ask):
        return None
    if ask < bid:
        return None  # crossed book = bad data, don't fabricate a spread
    mid = (bid + ask) / 2.0
    return (ask - bid) / mid * 100.0 if mid > 0 else None


def _observe_decision(ev: EntryEvalRow, gate_allowed: bool) -> str:
    """A human-readable judgment for one candidate this pass (read-only — NEVER an order).

    BLOCKED       — a hard gate (kill / blocked / external) refuses entry.
    READY_ENTER   — every precursor aligned (activated ∧ fillable trigger ∧ gate open); the
                    order loop WOULD submit here. Observe does not.
    WATCH:<intent>— activated and the watcher is tracking a trigger/pullback level (목표진입가 관찰).
    OBSERVING     — not yet activated (precursors unmet); pure observation.
    """
    if not gate_allowed:
        return "BLOCKED"
    if ev.would_trigger:
        return "READY_ENTER"
    if ev.activated:
        return f"WATCH:{ev.trigger_intent}"
    return "OBSERVING"


def _empty_watchlist_note(generated_at: str, *, has_candidates: bool) -> str:
    """A human reason WHY the live watchlist is empty, so the panel reads '정상 대기' vs '고장'.

    Distinguishes the operationally-different cases an empty panel would otherwise blur: outside the
    KR continuous session (장전/마감 후 — normal idle) vs in-session (장중 — needs a look). The
    ``has_candidates`` flag separates 'no candidates loaded at all' (no scan / all expired at boot)
    from 'candidates exist but none evaluated this pass' (transient price gaps)."""
    try:
        in_session = is_kr_continuous_session(datetime.fromisoformat(generated_at))
    except (ValueError, TypeError):
        in_session = False
    if not has_candidates:
        if in_session:
            return (
                "장중인데 관찰 후보 0건 — 스캔 후보가 아직 없거나 전부 만료/거부됨(스캔 상태 확인). "
                "observe는 정상 가동 중(주문 0)."
            )
        return (
            "장중 아님(장전/마감 후) — 관찰 후보 대기. observe는 정상 가동 중이며 다음 장중"
            "(평일 09:00~15:20)에 유효 후보로 채워집니다."
        )
    # Candidates loaded but none produced a row this pass (e.g. transient unpriced snapshots).
    return "관찰 후보는 있으나 이번 패스에서 평가 0건 — 일시적 시세 공백일 수 있음(다음 패스 갱신)."


def build_observe_dashboard_state(
    report: ObserveReport,
    candidates: Sequence[CandidateItem],
    *,
    generated_at: str,
) -> DashboardState:
    """Project ONE read-only observe pass into the dashboard's DashboardState contract.

    Bridges the gap that left the dashboard's '트레이딩 루프 실시간' panel blank: observe_once
    already produces the per-candidate judgment (activation/watcher/gate), but it was only LOGGED.
    This maps it onto the existing WatchlistView so the live panel shows, per candidate: the
    activation state, a decision (READY_ENTER / WATCH / OBSERVING / BLOCKED), the unmet
    confirmations (왜 진입 안 되는지), and any hard gate blocks. No orders, no positions (observe is
    read-only — positions are the order loop's domain), and sl/tp/rr stay None until the dry-run
    sizing slice (Phase 3); they are surfaced as honest blanks, never fabricated (principle D).
    """
    by_symbol = {c.symbol: c for c in candidates}
    watchlist: list[WatchlistView] = []
    for symbol, ev in report.entry_evals.items():
        gate = report.gate_decisions.get(symbol)
        gate_allowed = gate.allowed if gate is not None else True
        cand = by_symbol.get(symbol)
        snap = report.snapshots.get(symbol)
        # DASH-2 observation context: live price, the candidate's support level (예상 지지라인), and
        # the pullback target the watcher would fill at (목표진입가; None for a breakout/immediate
        # trigger). All honest blanks (None) when unavailable — never fabricated (principle D).
        current_price = (
            snap.price if snap is not None and snap.has_finite_price() else None
        )
        support = (
            cand.key_levels.support
            if cand is not None and cand.key_levels is not None
            else None
        )
        watchlist.append(
            WatchlistView(
                symbol=symbol,
                state=ev.activation_state,
                score=cand.context_score if cand is not None else 0.0,
                decision=_observe_decision(ev, gate_allowed),
                missing_confirmations=ev.unmet,
                hard_blocks=gate.reasons if (gate is not None and not gate.allowed) else (),
                sl=None, tp1=None, rr=None,  # dry-run sizing not run yet (DASH-3) — honest blanks
                spread_pct=_observe_spread_pct(snap),
                data_age_sec=None,
                current_price=current_price,
                support=support,
                target_price=ev.limit_price,  # pullback fill target (None for breakout/immediate)
                capture_price=cand.capture_price if cand is not None else None,
                capture_volume=cand.capture_volume if cand is not None else None,
            )
        )
    # Kill state is not stored on the report; derive it from the gate reasons (when the kill switch
    # is on, every entry gate carries 'kill_switch_active'), so the status bar reflects it honestly.
    kill_active = any(
        "kill_switch_active" in d.reasons for d in report.gate_decisions.values()
    )
    system = SystemStatus(
        loop_running=True,  # an observe pass IS running — unblanks the panel (template gate)
        kill_switch_active=kill_active,
        kill_switch_reason=None,
        data_quality="ok" if report.auth_ok else "unknown",
        broker_connection="connected" if report.auth_ok else "disconnected",
        daily_pnl_krw=0.0,  # observe has no realized/MTM P&L (no positions)
        updated_at_utc=generated_at,
    )
    # Explain an empty watchlist so the panel reads "정상 대기" vs "고장" (장중 아님 / 장중인데 0건 / …).
    note = (
        _empty_watchlist_note(generated_at, has_candidates=bool(candidates))
        if not watchlist else None
    )
    return DashboardState(
        schema_version=DASHBOARD_STATE_SCHEMA,
        generated_at_utc=generated_at,
        system=system,
        positions=(),  # read-only observe: no managed positions (order loop's domain)
        watchlist=tuple(watchlist),
        watchlist_note=note,
    )


def run_observe_loop(
    runtime: LiveRuntime,
    obs: ObserveRuntime,
    *,
    candidates: Sequence[CandidateItem] = (),
    kill_switch_active: Callable[[], bool] = lambda: False,
    protective_blocked: Callable[[], Iterable[str]] = tuple,
    bot_owned_symbols: Callable[[], Iterable[str]] = tuple,
    max_passes: int | None = None,
    interval_sec: float = 5.0,
    sleep_fn: Callable[[float], None] = time.sleep,
    dashboard_sink: Callable[[ObserveReport], None] | None = None,
) -> list[ObserveReport]:
    """Drive ``observe_once`` repeatedly (read-only). ``max_passes=None`` runs until interrupted.

    The kill-switch / blocked / bot-owned inputs are CALLABLES re-read each pass so a kill
    switch flipped mid-run is observed on the next pass. Submits no orders on any pass.
    ``dashboard_sink`` (when set) receives each pass's report — main() wires it to project the
    pass into the dashboard's DashboardState and atomically write shared/state/dashboard.json so
    the live '트레이딩 루프 실시간' panel reflects the observation (injected so the loop stays I/O-free
    and testable).
    """
    reports: list[ObserveReport] = []
    n = 0
    while max_passes is None or n < max_passes:
        report = observe_once(
            runtime,
            obs,
            candidates=candidates,
            kill_switch_active=kill_switch_active(),
            protective_blocked=protective_blocked(),
            bot_owned_symbols=bot_owned_symbols(),
        )
        reports.append(report)
        if dashboard_sink is not None:
            dashboard_sink(report)
        n += 1
        if max_passes is not None and n >= max_passes:
            break
        sleep_fn(interval_sec)
    return reports


# ------------------------------- entrypoint -------------------------------


def _load_candidates(settings: Settings) -> list[CandidateItem]:
    """Read accepted candidates from shared/candidates (read-only).

    Reuses the intake's market filter + market-local trading date so the observe gate +
    entry dry-run see the same candidates the trader would. Any load problem is non-fatal:
    the held symbols are still observed, the gate/dry-run simply have no candidates this run.
    """
    # imported lazily to avoid coupling module import to the intake entrypoint
    from v3_trader.candidate_loader import load_report
    from v3_trader.main import expected_trading_date, parse_markets

    markets = parse_markets(settings.get("TRADER_MARKETS"))
    candidates_dir = Path(settings.get("CANDIDATE_INPUT_DIR", "shared/candidates"))
    report = load_report(
        candidates_dir, today=expected_trading_date(markets), markets=markets
    )
    # C1: 파일 루트의 expires_at을 per-item에 부착(평탄화하며 파일별 만료시각 보존) → order_tick이
    # per-tick 만료 후보를 진입서 제외(부팅 스냅샷 고정으로 만료 스캔이 진입 구동하던 갭 차단).
    return [
        replace(c, expires_at=cf.expires_at)
        for cf in report.accepted
        for c in cf.candidates
    ]


class CandidateReloader:
    """Detect changes in shared/candidates and re-load them live (C1a forward full-reload).

    The trader boots ONCE but scans refresh through the day — the INTRADAY scan runs 4x and each
    run OVERWRITES the day's ``{MARKET}_{PROFILE}_{DATE}.json``. Without live reload the trader
    trades the STALE boot snapshot for the whole session and never sees the newer scans (C1-minimal
    only stops EXPIRED candidates from driving entries; it does not surface fresh ones). ``poll``
    returns a freshly-loaded candidate list when the candidate files changed since the last poll,
    else ``None`` (a cheap no-op — a handful of ``stat()`` calls).

    The change signature is the sorted set of ``(name, mtime_ns, size)`` over ``*.json`` in the dir,
    so an add / remove / overwrite all trigger a reload (size guards the mtime-granularity edge — a
    same-mtime rewrite flips the signature when the byte size differs; a same-mtime SAME-size
    rewrite is still invisible, acceptable because the production writer is atomic-rename with a
    fresh mtime per scan; Codex shakeout #6); ``_load_candidates`` re-filters
    by market + trading date and is fail-soft on any read error. A transient read error yields ``[]``
    (entries PAUSE — fail-SAFE, never a wrong entry — and self-heal on the next good poll). Replacing the set
    only affects NEW entries: managed positions are tracked independently of ``candidates`` and stay
    managed even if their symbol drops out of the latest scan; the entry gate (already-managed /
    working-order skip, MAX_POSITIONS, expiry-block) still bounds entries against the fresh set.

    ``current()`` always returns the latest loaded set (re-loading only on a change), and the loaded
    list is CACHED — so a supervised RESTART that re-enters ``run_order_loop`` recovers the latest
    candidates from the cache instead of reverting to the boot snapshot (Codex safety MAJOR: keying
    only off the signature, not the list, stranded the trader on stale boot candidates after a
    restart until the next scan change).
    """

    def __init__(
        self,
        settings: Settings,
        *,
        load_fn: Callable[[Settings], list[CandidateItem]] = _load_candidates,
    ) -> None:
        self._settings = settings
        self._dir = Path(settings.get("CANDIDATE_INPUT_DIR", "shared/candidates"))
        self._load_fn = load_fn
        self._signature: tuple[tuple[str, int, int], ...] | None = None
        self._cache: list[CandidateItem] = []
        self._loaded = False

    def _current_signature(self) -> tuple[tuple[str, int, int], ...] | None:
        try:
            sig: list[tuple[str, int, int]] = []
            for p in self._dir.glob("*.json"):
                st = p.stat()
                sig.append((p.name, st.st_mtime_ns, st.st_size))
            return tuple(sorted(sig))
        except OSError:
            return None  # dir unreadable -> treat as "changed" so the next good read re-loads

    def current(self) -> list[CandidateItem]:
        """The current candidate set: re-load only when the files changed, else return the cache.

        Cheap on the no-change path (a handful of ``stat()`` calls). The FIRST call loads (boot).
        Always returns a list (never None) so callers can assign it directly — across a restart it
        returns the cached latest, never reverting to a stale boot snapshot.

        Defense-in-depth (Codex shakeout #4): ``_load_candidates`` is already fail-soft internally,
        but ``current()`` runs INSIDE the order tick — an unexpected raise here would crash the
        loop mid-session. So a raising load yields ``[]`` for THIS tick (entries PAUSE, fail-safe;
        managed positions are unaffected) WITHOUT consuming the signature or clobbering the cache,
        and the next poll retries the load.
        """
        sig = self._current_signature()
        if not self._loaded or sig != self._signature:
            try:
                loaded = self._load_fn(self._settings)
            except Exception:
                log.warning("candidates_reload_failed", exc_info=True)
                return []  # pause entries this tick; signature untouched -> retried next poll
            self._signature = sig
            self._cache = loaded
            self._loaded = True
            log.info("candidates_reloaded", extra={"count": len(self._cache)})
        return self._cache


def _parse_args(argv: list[str] | None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="v3_trader read-only observe loop (b3-②, submits no orders)"
    )
    parser.add_argument("--env-file", required=True, help="Path to trader env file")
    parser.add_argument("--interval", type=float, default=5.0, help="Seconds between passes")
    parser.add_argument(
        "--max-passes", type=int, default=None,
        help="Stop after N passes (default: run until interrupted)",
    )
    parser.add_argument("--log-json", action="store_true", help="Force JSON log lines")
    return parser.parse_args(argv)


def main(argv: list[str] | None = None) -> None:
    """Boot the live paper runtime and run the read-only observe loop. No orders.

    Boot guard runs FIRST (TraderEnvGuard), then build_live_runtime secures the mode
    partition before anything writes. The token is probed on the first pass (fail-fast).
    """
    args = _parse_args(argv)
    settings = load_env(args.env_file)
    try:
        TraderEnvGuard.check(settings)
    except Exception as exc:  # boot guard failure must exit non-zero
        log.critical("Boot guard failed: %s", exc)
        sys.exit(1)
    configure_logging(
        level=settings.get("LOG_LEVEL", "INFO") or "INFO",
        json_output=args.log_json or settings.get_bool("LOG_JSON", True),
    )

    runtime = build_live_runtime(
        settings, now_iso=utc_now_iso(), nonce=secrets.token_hex(2)
    )
    log.info("observe_boot", extra={"boot": runtime.redacted()})

    reconcile_log = runtime.partition.log_dir / _RECONCILE_LOG_NAME
    obs = build_observe_runtime(
        runtime,
        finding_sink=lambda rec: append_jsonl(reconcile_log, rec),
        enable_kospi_regime=True,  # observe is order-free -> safe to evaluate kospi_trend_ok live
    )

    observe_candidates = _load_candidates(settings)
    # Bridge the observation to the dashboard: project each pass into DashboardState and write the
    # ROOT shared/state/dashboard.json (NOT the mode partition — the dashboard reads the root, same
    # as the orchestrator's write_dashboard). This lights up the live '트레이딩 루프 실시간' panel with
    # the per-candidate judgment/state/blocks instead of leaving it blank (the data was log-only).
    state_root = settings.get("SHARED_STATE_DIR", "shared/state") or "shared/state"
    dashboard_path = Path(state_root) / "dashboard.json"
    # DASH-4: accumulate per-candidate '왜 진입 안 됐나' per trading day under
    # <state_root>/observation_history/<date>.json. Disk is the accumulator (load→update→save each
    # pass) so a restart resumes the day; multiple days build the time series the operator wants and
    # the cohort axis RG-M1 will read once enough days accrue.
    obs_history = ObservationHistoryStore(state_root)

    def _write_dashboard(report: ObserveReport) -> None:
        now = utc_now_iso()
        state = build_observe_dashboard_state(report, observe_candidates, generated_at=now)
        write_json(dashboard_path, state.to_dict())
        # Persist the day's accumulated observation (same WatchlistView projection — one source).
        trading_date = market_trading_date("KR")
        day = update_observation_day(
            obs_history.load(trading_date), state.watchlist,
            trading_date=trading_date, now_utc=now,
        )
        obs_history.save(trading_date, day)

    run_observe_loop(
        runtime,
        obs,
        candidates=observe_candidates,
        max_passes=args.max_passes,
        interval_sec=args.interval,
        dashboard_sink=_write_dashboard,
    )


if __name__ == "__main__":
    main()
