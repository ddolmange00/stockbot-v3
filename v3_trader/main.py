"""v3_trader manual entry point.

Usage:
    python -m v3_trader.main
    python -m v3_trader.main --intake-once

Boot sequence:
    Default: delegate to v3_trader.runtime.order_loop in paper_execution mode.
    --intake-once: legacy candidate import audit slice, read-only over shared/candidates.
"""
from __future__ import annotations

import argparse
import sys
from pathlib import Path

if __package__ in (None, ""):
    sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from common.contracts.candidate_schema import MARKETS
from common.utils.atomic_json import append_jsonl
from common.utils.env_loader import BootGuardError, Settings, TraderEnvGuard, load_env
from common.utils.logging import configure_logging, get_logger
from common.utils.time_utils import market_trading_date, trading_date_str
from v3_trader.candidate_loader import LoadReport, load_report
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


def _parse_intake_args(argv: list[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description="v3_trader candidate intake")
    parser.add_argument(
        "--intake-once",
        action="store_true",
        help="Run the legacy candidate import audit once instead of the live order loop",
    )
    parser.add_argument("--env-file", default="env/trader.paper.env", help="Path to trader env file")
    parser.add_argument("--log-json", action="store_true", help="Force JSON log lines")
    return parser.parse_args(argv)


def _manual_help_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description=(
            "v3_trader manual paper trading entrypoint "
            "(default: shadow_record — real environment, no real orders)"
        )
    )
    parser.add_argument("--env-file", default="env/trader.paper.env", help="Path to trader env file")
    parser.add_argument("--interval", type=float, default=5.0, help="Seconds between ticks")
    parser.add_argument("--max-ticks", type=int, default=None, help="Stop after N ticks")
    parser.add_argument("--max-runtime-sec", type=float, default=None, help="Stop after N seconds")
    parser.add_argument("--account-equity", type=float, default=0.0, help="Sizing equity override")
    parser.add_argument("--log-json", action="store_true", help="Force JSON log lines")
    parser.add_argument(
        "--system-mode",
        choices=("paper_execution", "shadow_record"),
        default="shadow_record",
        help=(
            "Manual main default is shadow_record (real environment, no real orders). "
            "Pass paper_execution explicitly to submit KIS paper orders."
        ),
    )
    parser.add_argument("--no-live-indicators", action="store_true", help="Force NullIndicatorFeed")
    parser.add_argument(
        "--intake-once",
        action="store_true",
        help="Run the legacy candidate import audit once instead of the trading loop",
    )
    return parser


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


def _run_intake_once(env_file: str, log_json: bool) -> None:
    settings = _boot(env_file, log_json)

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


def _run_order_loop(argv: list[str] | None = None) -> None:
    from v3_trader.runtime.order_loop import main as order_loop_main

    order_loop_main(argv)


def main(argv: list[str] | None = None) -> None:
    raw_argv = list(sys.argv[1:] if argv is None else argv)
    if "--intake-once" not in raw_argv and ("--help" in raw_argv or "-h" in raw_argv):
        _manual_help_parser().print_help()
        return
    if "--intake-once" not in raw_argv:
        _run_order_loop(raw_argv)
        return

    args = _parse_intake_args(raw_argv)
    _run_intake_once(args.env_file, args.log_json)


if __name__ == "__main__":
    main()
