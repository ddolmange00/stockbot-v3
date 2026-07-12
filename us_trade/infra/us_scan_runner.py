"""US scan runner v1 — manual one-shot CLI for the U3 scanner (read-only, no order path).

Usage:
    .venv/bin/python -m us_trade.infra.us_scan_runner [--dry-run]

Env resolution mirrors the KR trade process (env/trade.env, fallback env/trader.paper.env)
+ ``TraderEnvGuard`` — the US feed rides the SAME appkey as domestic (probe ③). The client
is account-less read-only (``KisQuoteOnlyConfig`` — no order capability by construction).

All scan knobs are env-tunable with sourced defaults (us_flow/observe/plan.md U3 §파라미터):
  US_SCAN_MIN_PRICE_USD      default 1.0    (NYSE/Nasdaq $1 continued-listing rule)
  US_SCAN_MIN_MARKET_CAP_USD default 3e8    (V2 penny cut, measured operating value)
  US_SCAN_MIN_TURNOVER_USD   default 1e7    (liquidity floor — operating knob, shadow-tuned)
  US_SCAN_MIN_ADV_USD        default 1e7    (local 20d average re-check of the same floor)
  US_SCAN_UNIVERSE_TARGET    default 500
  US_SCAN_DEEP_LIMIT         default 150    (history budget: ~3 calls/symbol at 20/s)
  US_SCAN_TOP_N              default 25     (candidate pass width — wide net)
  US_SCAN_EXCLUDE_FUNDS      default true   (fund/ETP heuristic — 개별주 셋업 시스템)
Scheduling (launchd com.stockbot.us.*) is a later slice — U3 is manual/cron-invocable.
"""
from __future__ import annotations

import logging
import os
import sys
from datetime import UTC, datetime
from pathlib import Path

from trade.shared.us_calendar import UsTradingCalendar
from trade.shared.utils.env_loader import Settings, TraderEnvGuard, load_env

from us_trade.observe.providers.kis_us_quote_feed import build_us_quote_client
from us_trade.observe.us_scan import UsScanConfig, run_us_scan
from us_trade.observe.us_scout import UsScoutThresholds
from us_trade.observe.us_universe import UsUniverseParams
from us_trade.paths import US_DATA_OBSERVE_DIR

logger = logging.getLogger(__name__)


def _env_float(settings: Settings, key: str, default: float) -> float:
    raw = settings.get(key)
    if raw is None or str(raw).strip() == "":
        return default
    try:
        return float(str(raw))
    except ValueError as exc:
        raise SystemExit(f"{key} must be numeric, got {raw!r}") from exc


def _env_int(settings: Settings, key: str, default: int) -> int:
    return int(_env_float(settings, key, float(default)))


def build_config(settings: Settings) -> UsScanConfig:
    return UsScanConfig(
        universe=UsUniverseParams(
            min_price_usd=_env_float(settings, "US_SCAN_MIN_PRICE_USD", 1.0),
            min_market_cap_usd=_env_float(settings, "US_SCAN_MIN_MARKET_CAP_USD", 300e6),
            min_turnover_usd=_env_float(settings, "US_SCAN_MIN_TURNOVER_USD", 10e6),
            target_size=_env_int(settings, "US_SCAN_UNIVERSE_TARGET", 500),
            exclude_funds=str(
                settings.get("US_SCAN_EXCLUDE_FUNDS") or "true"
            ).strip().lower() != "false",
        ),
        thresholds=UsScoutThresholds(),
        deep_limit=_env_int(settings, "US_SCAN_DEEP_LIMIT", 150),
        top_n=_env_int(settings, "US_SCAN_TOP_N", 25),
        min_adv_usd=_env_float(settings, "US_SCAN_MIN_ADV_USD", 10e6),
        min_price_usd=_env_float(settings, "US_SCAN_MIN_PRICE_USD", 1.0),
    )


def _resolve_env_file() -> str:
    for candidate in ("env/trade.env", "env/trader.paper.env"):
        if os.path.exists(candidate):
            return candidate
    return "env/trade.env"  # absent — load_env fails loud


def main(argv: list[str] | None = None) -> int:
    args = argv if argv is not None else sys.argv[1:]
    dry_run = "--dry-run" in args
    logging.basicConfig(level=logging.INFO, format="%(asctime)s %(levelname)s %(message)s")

    settings = load_env(_resolve_env_file())
    TraderEnvGuard.check(settings)
    config = build_config(settings)
    client = build_us_quote_client(settings)
    calendar = UsTradingCalendar()
    observe_root = Path(settings.get("US_DATA_OBSERVE_DIR", US_DATA_OBSERVE_DIR) or US_DATA_OBSERVE_DIR)
    output_dir = observe_root / "candidates"

    if dry_run:
        print(f"[us-scan] dry-run: config={config} output_dir={output_dir}")
        return 0

    summary = run_us_scan(
        client, calendar, config, now=datetime.now(tz=UTC), output_dir=output_dir
    )
    print(
        f"[us-scan] {summary.trading_date} phase={summary.phase} mode={summary.scan_mode} "
        f"universe={summary.universe_size} deep={summary.deep_scanned} "
        f"quality={summary.quality_passed} liquidity={summary.liquidity_passed} "
        f"typed={summary.typed} written={summary.written} run_id={summary.run_id}"
    )
    if summary.drop_reasons:
        for reason, count in summary.drop_reasons.most_common():
            print(f"  drop {reason}: {count}")
    if summary.output_path:
        print(f"  -> {summary.output_path}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
