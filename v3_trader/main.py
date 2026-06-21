"""v3_trader entry point -- the candidate-intake boot slice.

Usage:
    python -m v3_trader.main --env-file env/trader.paper.env

Boot sequence:
    1. Parse --env-file argument
    2. load_env(path) -- explicit path, no auto-discovery
    3. TraderEnvGuard.check() -- raises if KIS_ENV / prod-confirm invariants are violated
    4. run_once(): load_report(shared/candidates) -> append import log -> Telegram notify

Scope: this is the INTAKE slice only. The live trading loop (watcher -> ActivationEngine ->
EntryDecider -> RiskEngine -> PaperBroker -> PositionManager) needs a price feed (seam ③,
DataFeedProtocol) that does not exist until the KIS adapter in Phase 5, so it is intentionally
NOT wired here. run_once is read-only over shared/candidates and appends only to the audit log;
it never sends an order.

The market filter (TRADER_MARKETS env) is the consumer of architecture seam ① -- a KR-first
trader passes markets={"KR"} and other markets' candidate files are skipped, so the same
shared/ directory can later serve a separate US process without any core change.
"""
from __future__ import annotations

import argparse
import sys
from pathlib import Path

from engine.activation.candidate_loader import LoadReport, load_report
from engine.shared.contracts.candidate_schema import MARKETS
from engine.shared.utils.atomic_json import append_jsonl
from engine.shared.utils.env_loader import BootGuardError, Settings, TraderEnvGuard, load_env
from engine.shared.utils.logging import configure_logging, get_logger
from engine.shared.utils.time_utils import market_trading_date, trading_date_str
from v3_trader.interface.telegram.alerts import TelegramNotifier

log = get_logger(__name__)

_IMPORT_LOG_NAME = "candidate_import_log.jsonl"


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


def _import_log_record(report: LoadReport) -> dict:
    """Compact, secret-free audit record of one intake pass (full payloads stay in shared/)."""
    return {
        "loaded_at_utc": report.loaded_at_utc,
        "accepted": [
            {
                "market": cf.market,
                "scan_mode": cf.scan_mode,
                "trading_date": cf.trading_date,
                "n": len(cf.candidates),
                "symbols": [c.symbol for c in cf.candidates],
            }
            for cf in report.accepted
        ],
        "rejected": [r.to_dict() for r in report.rejected],
        "skipped": [s.to_dict() for s in report.skipped],
    }


def run_once(
    *,
    candidates_dir: Path,
    markets: frozenset[str] | None,
    notifier: TelegramNotifier,
    import_log_path: Path,
    today: str | None = None,
) -> LoadReport:
    """One intake pass: load + audit-log + notify. Read-only over shared/candidates."""
    report = load_report(candidates_dir, today=today, markets=markets)
    append_jsonl(import_log_path, _import_log_record(report))
    notifier.notify_load_report(report)
    log.info(
        "candidate_intake_done",
        extra={
            "accepted": len(report.accepted),
            "rejected": len(report.rejected),
            "skipped": len(report.skipped),
        },
    )
    return report


def _parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description="v3_trader candidate intake")
    parser.add_argument("--env-file", required=True, help="Path to trader env file")
    parser.add_argument("--log-json", action="store_true", help="Force JSON log lines")
    return parser.parse_args(argv)


def _boot(env_file: str, force_log_json: bool) -> Settings:
    settings = load_env(env_file)
    try:
        TraderEnvGuard.check(settings)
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
    args = _parse_args(argv)
    settings = _boot(args.env_file, args.log_json)

    try:
        markets = parse_markets(settings.get("TRADER_MARKETS"))
    except BootGuardError as exc:
        log.critical("Boot config failed: %s", exc)
        sys.exit(1)

    candidates_dir = Path(settings.get("CANDIDATE_INPUT_DIR", "shared/candidates"))
    log_dir = Path(settings.get("SHARED_LOG_DIR", "shared/logs"))
    notifier = TelegramNotifier.from_settings(settings)

    run_once(
        candidates_dir=candidates_dir,
        markets=markets,
        notifier=notifier,
        import_log_path=log_dir / _IMPORT_LOG_NAME,
        today=expected_trading_date(markets),
    )


if __name__ == "__main__":
    main()
