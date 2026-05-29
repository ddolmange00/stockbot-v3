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
import secrets
import sys
import time
from collections.abc import Callable, Iterable, Sequence
from dataclasses import dataclass
from pathlib import Path

from common.utils.atomic_json import append_jsonl
from common.utils.env_loader import Settings, TraderEnvGuard, load_env
from common.utils.logging import configure_logging, get_logger
from common.utils.time_utils import utc_now_iso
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
from v3_trader.execution.order_reconciler import ReconcileFinding, Reconciler
from v3_trader.execution.order_state_machine import OrderStateMachine
from v3_trader.execution.position_ownership import OwnershipReport, classify_holdings
from v3_trader.feed.models import DataFeedProtocol, PriceSnapshot
from v3_trader.runtime.live_boot import LiveRuntime, build_live_runtime

log = get_logger(__name__)

_RECONCILE_LOG_NAME = "reconciliation_log.jsonl"


@dataclass(frozen=True)
class ObserveRuntime:
    """The read-only collaborators assembled from a :class:`LiveRuntime`. No order path."""

    client: KisReadOnlyClient
    feed: DataFeedProtocol
    osm: OrderStateMachine
    reconciler: Reconciler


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
            "reconcile": [f.to_dict() for f in self.reconcile_findings],
        }


def build_observe_runtime(
    runtime: LiveRuntime,
    *,
    finding_sink: Callable[[dict[str, object]], None] | None = None,
    sleep_fn: Callable[[float], None] = time.sleep,
    with_depth: bool = True,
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
    return ObserveRuntime(client=client, feed=feed, osm=osm, reconciler=reconciler)


def observe_once(
    runtime: LiveRuntime,
    obs: ObserveRuntime,
    *,
    candidate_symbols: Sequence[str] = (),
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
    watch = list(dict.fromkeys([h.symbol for h in holdings] + list(candidate_symbols)))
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

    report = ObserveReport(
        run_id=runtime.run_id,
        auth_ok=True,
        holdings=holdings,
        ownership=ownership,
        reconcile_findings=findings,
        blocked_symbols=blocked,
        snapshots=snapshots,
        gate_decisions=gate_decisions,
    )
    log.info("observe_pass", extra={"observe": report.redacted()})
    return report


def run_observe_loop(
    runtime: LiveRuntime,
    obs: ObserveRuntime,
    *,
    candidate_symbols: Sequence[str] = (),
    kill_switch_active: Callable[[], bool] = lambda: False,
    protective_blocked: Callable[[], Iterable[str]] = tuple,
    bot_owned_symbols: Callable[[], Iterable[str]] = tuple,
    max_passes: int | None = None,
    interval_sec: float = 5.0,
    sleep_fn: Callable[[float], None] = time.sleep,
) -> list[ObserveReport]:
    """Drive ``observe_once`` repeatedly (read-only). ``max_passes=None`` runs until interrupted.

    The kill-switch / blocked / bot-owned inputs are CALLABLES re-read each pass so a kill
    switch flipped mid-run is observed on the next pass. Submits no orders on any pass.
    """
    reports: list[ObserveReport] = []
    n = 0
    while max_passes is None or n < max_passes:
        reports.append(
            observe_once(
                runtime,
                obs,
                candidate_symbols=candidate_symbols,
                kill_switch_active=kill_switch_active(),
                protective_blocked=protective_blocked(),
                bot_owned_symbols=bot_owned_symbols(),
            )
        )
        n += 1
        if max_passes is not None and n >= max_passes:
            break
        sleep_fn(interval_sec)
    return reports


# ------------------------------- entrypoint -------------------------------


def _load_candidate_symbols(settings: Settings) -> list[str]:
    """Read accepted candidate symbols from shared/candidates (read-only).

    Reuses the intake's market filter + market-local trading date so the observe gate
    sees the same candidates the trader would. Any load problem is non-fatal: the held
    symbols are still observed, the gate simply has no candidates this run.
    """
    # imported lazily to avoid coupling module import to the intake entrypoint
    from v3_trader.candidate_loader import load_report
    from v3_trader.main import expected_trading_date, parse_markets

    markets = parse_markets(settings.get("TRADER_MARKETS"))
    candidates_dir = Path(settings.get("CANDIDATE_INPUT_DIR", "shared/candidates"))
    report = load_report(
        candidates_dir, today=expected_trading_date(markets), markets=markets
    )
    return [c.symbol for cf in report.accepted for c in cf.candidates]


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
        runtime, finding_sink=lambda rec: append_jsonl(reconcile_log, rec)
    )

    run_observe_loop(
        runtime,
        obs,
        candidate_symbols=_load_candidate_symbols(settings),
        max_passes=args.max_passes,
        interval_sec=args.interval,
    )


if __name__ == "__main__":
    main()
