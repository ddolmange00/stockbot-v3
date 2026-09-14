"""Keyless discord surface entry point (S6-B).

Usage:
    python -m surface.discord.main --env-file env/discord.env

Boot sequence:
    1. Parse --env-file argument
    2. load_env(path) — explicit path, no auto-discovery
    3. SurfaceEnvGuard.check() — raises if ANY KIS_* env is present (keyless surface)
    4. reject_legacy_shared_dirs() — raises if legacy SHARED_* path env is present (D5 이관)
    5. Start Discord bot
"""
from __future__ import annotations

import argparse
import asyncio
import sys
from pathlib import Path

import discord
from discord.ext import commands

from stockbot.shared.paths import (
    DATA_LEARNING_DIR,
    DATA_LEDGER_DIR,
    DATA_OBSERVE_DIR,
    candidates_dir,
    resolve_state_dir,
    scan_requests_dir,
    watchlist_requests_dir,
    watchlist_thesis_dir,
)
from stockbot.shared.utils.env_loader import (
    SurfaceEnvGuard,
    load_env,
    reject_legacy_shared_dirs,
)
from stockbot.shared.utils.logging import configure_logging, get_logger

log = get_logger(__name__)


def _parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description="discord surface bot")
    parser.add_argument("--env-file", required=True, help="Path to discord.env file")
    parser.add_argument("--log-json", action="store_true", help="Emit JSON log lines")
    return parser.parse_args(argv)


async def _main(env_file: str, log_json: bool) -> None:
    settings = load_env(env_file)

    try:
        SurfaceEnvGuard.check(settings)
        reject_legacy_shared_dirs(settings)  # D5: SHARED_* env 폐기 — fail-loud
    except Exception as exc:
        log.critical("Boot guard failed: %s", exc)
        sys.exit(1)

    configure_logging(level="INFO", json_output=log_json)
    log.info("discord surface booting", extra={"env_file": env_file})

    token = settings.require("DISCORD_TOKEN")
    # Keyless surface: read-only display dirs resolve under the SAME data/ 4-layer roots the trade
    # runner writes (D5 SSOT = stockbot.shared.paths). /scan refresh + /watch add/remove drop request
    # markers under DATA_STATE_DIR the runner drains — so the surface's write dir == the runner's
    # consume dir. No KIS key / no scan-execute / no curation-write here.
    # ⚠️ The defaults are RELATIVE ("data/state" etc.) — if this process and the runner boot from
    # different CWDs the marker dirs silently diverge (requests become no-ops). The resolved absolute
    # state root is logged below so an operator can cross-check both processes; set an absolute
    # DATA_STATE_DIR in the env files to pin it.
    # resolve_state_dir(W7 item5): 빈문자 env 도 기본으로 수렴 — 러너와 같은 키를 같은 규칙으로 해석
    # (marker producer/consumer split-brain 마지막 갭 폐쇄).
    state_dir = resolve_state_dir(settings)
    candidates_path = candidates_dir(settings.get("DATA_OBSERVE_DIR", DATA_OBSERVE_DIR))
    log_dir = Path(settings.get("DATA_LEDGER_DIR", DATA_LEDGER_DIR))
    thesis_dir = watchlist_thesis_dir(settings.get("DATA_LEARNING_DIR", DATA_LEARNING_DIR))
    log.info(
        "surface request-marker root resolved",
        extra={"data_state_root": str(state_dir.resolve())},
    )

    intents = discord.Intents.default()
    bot = commands.Bot(command_prefix="!", intents=intents)

    @bot.event
    async def on_ready() -> None:
        log.info("Discord bot ready", extra={"user": str(bot.user)})
        await bot.tree.sync()

    # Register commands. /scan refresh:true drops a scan-request marker for the trade runner to
    # execute (the boot guard already proved this process has no order/account/scan capability).
    from stockbot.surface.discord.bot.commands.scan import setup as setup_scan
    await setup_scan(bot, candidates_path, scan_requests_dir(state_dir))

    # P8-4: read-only ops commands (/watchlist /journal /health /pnl /brief) + /watch_add /watch_remove.
    # Reads are display-only; watch add/remove drop curation-request markers for the runner to apply.
    from stockbot.surface.discord.bot.commands.ops import setup as setup_ops
    await setup_ops(
        bot,
        candidates_dir=candidates_path,
        state_dir=state_dir,
        log_dir=log_dir,
        thesis_dir=thesis_dir,
        watchlist_requests_dir=watchlist_requests_dir(state_dir),
        observe_dir=Path(settings.get("DATA_OBSERVE_DIR", DATA_OBSERVE_DIR)),
        settings=settings,
    )

    await bot.start(token)


def main() -> None:
    args = _parse_args()
    asyncio.run(_main(args.env_file, args.log_json))


if __name__ == "__main__":
    main()
