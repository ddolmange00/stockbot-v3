"""v3_trader entry point.

Usage:
    python -m v3_trader.main --env-file env/trader.env

Boot sequence:
    1. Parse --env-file argument
    2. load_env(path) — explicit path, no auto-discovery
    3. TraderEnvGuard.check() — raises if KIS_ENV invalid or PROD safety check fails
    4. Load candidate files from shared/candidates/
    5. Start trader loop (paper broker in Phase 3+)
"""
from __future__ import annotations

import argparse
import sys
from pathlib import Path

from common.utils.env_loader import TraderEnvGuard, load_env
from common.utils.logging import configure_logging, get_logger
from common.utils.time_utils import trading_date_str

log = get_logger(__name__)


def _parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description="v3_trader")
    parser.add_argument("--env-file", required=True, help="Path to trader.env file")
    parser.add_argument("--log-json", action="store_true", help="Emit JSON log lines")
    parser.add_argument(
        "--candidates-dir",
        default="shared/candidates",
        help="Path to shared candidates directory",
    )
    return parser.parse_args(argv)


def _boot(env_file: str, log_json: bool, candidates_dir: str) -> None:
    settings = load_env(env_file)

    try:
        TraderEnvGuard.check(settings)
    except Exception as exc:
        log.critical("Boot guard failed: %s", exc)
        sys.exit(1)

    configure_logging(level="INFO", json_output=log_json)
    kis_env = settings.get("KIS_ENV", "unknown").upper()
    log.info("v3_trader booting", extra={"env_file": env_file, "KIS_ENV": kis_env})

    from v3_trader.candidate_loader.loader import load_report
    from v3_trader.telegram.alerts import TelegramNotifier, format_load_report

    today = trading_date_str()
    report = load_report(Path(candidates_dir), today=today)

    if not report.accepted:
        log.warning("No valid candidate files found — trader will idle")
    else:
        log.info(
            "Candidates loaded",
            extra={"files": len(report.accepted), "total_candidates": report.total_candidates},
        )

    notifier = TelegramNotifier.from_settings(settings)
    notifier.send(format_load_report(report, today))

    # Phase 3+: ActivationEngine, EntryDecider, RiskEngine, PaperBroker, PositionManager
    log.info("v3_trader Phase 2 boot complete — trading loop not yet implemented")


def main() -> None:
    args = _parse_args()
    _boot(args.env_file, args.log_json, args.candidates_dir)


if __name__ == "__main__":
    main()
