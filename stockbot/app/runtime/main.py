"""v3_trader entry point -- the scenario-queue intake boot slice (S4-6c1 cutover).

Usage:
    python -m trade.infra.runtime.main --env-file env/trader.paper.env

Boot sequence:
    1. Parse --env-file argument
    2. load_env(path) -- explicit path, no auto-discovery
    3. TraderEnvGuard.check() -- raises if KIS_ENV / prod-confirm invariants are violated
    4. run_once(): rehydrate the scenario queue -> append intake log -> Telegram notify

Scope: this is the INTAKE slice only (the live trading loop lives in order_loop/observe_loop). Since
S4-6c1 the trader's INPUT boundary is the scenario queue (``data/state/scenario_queue.json``), not
the candidate.v1 file directory: the scanner enqueues scenario records (each carrying an opaque
candidate_view) and the loops source their live candidate set from the queue. run_once is read-only
over the queue and appends only to the audit log; it never sends an order.

``parse_markets`` / ``expected_trading_date`` remain as generic market->local-date helpers (a future
US queue-split may reuse them); they are no longer on the trader's live candidate path.
"""
from __future__ import annotations

import argparse
import sys
from dataclasses import dataclass
from pathlib import Path

from stockbot.scenario.scenario_queue import ScenarioQueueStore
from stockbot.shared.contracts.candidate_schema import MARKETS
from stockbot.shared.paths import DATA_LEDGER_DIR, resolve_state_dir, scenario_queue_path
from stockbot.shared.utils.atomic_json import append_jsonl
from stockbot.shared.utils.env_loader import (
    BootGuardError,
    Settings,
    TraderEnvGuard,
    load_env,
    reject_legacy_shared_dirs,
)
from stockbot.shared.utils.logging import configure_logging, get_logger
from stockbot.shared.utils.time_utils import market_trading_date, trading_date_str, utc_now_iso
from stockbot.surface.telegram.notifier import TelegramNotifier

log = get_logger(__name__)

_IMPORT_LOG_NAME = "scenario_intake_log.jsonl"


@dataclass(frozen=True)
class QueueIntakeSummary:
    """One scenario-queue intake pass (replaces LoadReport). Read-only projection of the queue."""

    reloaded_at_utc: str
    scenarios: int
    symbols: tuple[str, ...]

    def to_dict(self) -> dict:
        return {
            "reloaded_at_utc": self.reloaded_at_utc,
            "scenarios": self.scenarios,
            "symbols": list(self.symbols),
        }


def parse_markets(raw: str | None) -> frozenset[str] | None:
    """TRADER_MARKETS env -> validated market set (None = accept any market).

    Raises BootGuardError on an unknown market so a typo fails the boot rather than silently
    skipping every file.
    """
    if not raw or not raw.strip():
        return None
    tokens = frozenset(t.strip().upper() for t in raw.split(",") if t.strip())
    unknown = tokens - MARKETS
    if unknown:
        raise BootGuardError(
            f"TRADER_MARKETS has unknown markets {sorted(unknown)}; allowed {sorted(MARKETS)}"
        )
    return tokens or None


def expected_trading_date(markets: frozenset[str] | None) -> str:
    """The trading date the intake should require, in the market's local timezone.

    A market's candidate files are dated in the EXCHANGE-LOCAL calendar (KR=KST); using a UTC
    date would reject same-day premarket files near the day boundary. With exactly one market
    configured we use its local date. For an unconstrained (None) or multi-timezone market set
    we fall back to the UTC date and log it -- correct per-market date handling for a
    multi-timezone trader is deferred until a second market is actually adopted (PHASES.md).
    """
    if markets is not None and len(markets) == 1:
        return market_trading_date(next(iter(markets)))
    today = trading_date_str()
    log.warning(
        "trading_date_utc_fallback",
        extra={"markets": sorted(markets) if markets else None, "today_utc": today},
    )
    return today


def run_once(
    *,
    store: ScenarioQueueStore,
    notifier: TelegramNotifier,
    import_log_path: Path,
) -> QueueIntakeSummary:
    """One intake pass: rehydrate the scenario queue + audit-log + notify. Read-only over the queue.

    The active (non-terminal) records are the trader's live watch set; scenario-less candidates were
    honest-skipped at intake and are absent (진입 대상 제외). Never submits an order.
    """
    from stockbot.shared.legacy_retirement import require_legacy_authority
    require_legacy_authority()
    records = store.active_records()
    summary = QueueIntakeSummary(
        reloaded_at_utc=utc_now_iso(),
        scenarios=len(records),
        symbols=tuple(r.symbol for r in records),
    )
    append_jsonl(import_log_path, summary.to_dict())
    notifier.notify_queue_intake(summary)
    log.info("scenario_intake_done", extra={"scenarios": summary.scenarios})
    return summary


def _parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description="v3_trader candidate intake")
    parser.add_argument("--env-file", required=True, help="Path to trader env file")
    parser.add_argument("--log-json", action="store_true", help="Force JSON log lines")
    return parser.parse_args(argv)


def _boot(env_file: str, force_log_json: bool) -> Settings:
    settings = load_env(env_file)
    try:
        TraderEnvGuard.check(settings)
        reject_legacy_shared_dirs(settings)  # D5: SHARED_* env 폐기 — fail-loud
    except Exception as exc:
        log.critical("Boot guard failed: %s", exc)
        sys.exit(1)
    configure_logging(
        level=settings.get("LOG_LEVEL", "INFO") or "INFO",
        json_output=force_log_json or settings.get_bool("LOG_JSON", True),
    )
    log.info("v3_trader booting", extra={"env_file": env_file, "kis_env": settings.get("KIS_ENV")})
    return settings


def main(argv: list[str] | None = None) -> None:
    from stockbot.shared.legacy_retirement import require_legacy_authority
    require_legacy_authority()
    args = _parse_args(argv)
    settings = _boot(args.env_file, args.log_json)

    store = ScenarioQueueStore(
        scenario_queue_path(resolve_state_dir(settings))
    )
    log_dir = Path(settings.get("DATA_LEDGER_DIR", DATA_LEDGER_DIR))
    notifier = TelegramNotifier.from_settings(settings)

    run_once(
        store=store,
        notifier=notifier,
        import_log_path=log_dir / _IMPORT_LOG_NAME,
    )


if __name__ == "__main__":
    main()
