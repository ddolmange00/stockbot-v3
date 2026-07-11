"""Keyless discord surface entry point (S6-B).

Usage:
    python -m surface.discord.main --env-file env/discord.env

Boot sequence:
    1. Parse --env-file argument
    2. load_env(path) — explicit path, no auto-discovery
    3. SurfaceEnvGuard.check() — raises if ANY KIS_* env is present (keyless surface)
    4. Start Discord bot
"""
from __future__ import annotations

import argparse
import asyncio
import sys
from pathlib import Path

import discord
from discord.ext import commands
from trade.shared.paths import (
    DATA_STATE_DIR,
    scan_requests_dir,
    watchlist_requests_dir,
)
from trade.shared.utils.env_loader import SurfaceEnvGuard, load_env
from trade.shared.utils.logging import configure_logging, get_logger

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
    except Exception as exc:
        log.critical("Boot guard failed: %s", exc)
        sys.exit(1)

    configure_logging(level="INFO", json_output=log_json)
    log.info("discord surface booting", extra={"env_file": env_file})

    token = settings.require("DISCORD_TOKEN")
    candidates_dir = Path(settings.get("SHARED_CANDIDATES_DIR", "shared/candidates"))
    state_dir = Path(settings.get("SHARED_STATE_DIR", "shared/state"))
    log_dir = Path(settings.get("SHARED_LOG_DIR", "shared/logs"))
    thesis_dir = Path(settings.get("SHARED_THESIS_DIR", "shared/watchlist_thesis"))
    # Keyless surface: /scan refresh + /watch add/remove drop request markers under the SAME
    # DATA_STATE_DIR the trade runner drains (runner.py reads DATA_STATE_DIR too) — so the surface's
    # write dir == the runner's consume dir. No KIS key / no scan-execute / no curation-write here.
    # ⚠️ The default is a RELATIVE path ("data/state") — if this process and the runner boot from
    # different CWDs the marker dirs silently diverge (requests become no-ops). The resolved absolute
    # path is logged below so an operator can cross-check both processes; set an absolute
    # DATA_STATE_DIR in the env files to pin it.
    data_state_root = Path(settings.get("DATA_STATE_DIR", DATA_STATE_DIR))
    log.info(
        "surface request-marker root resolved",
        extra={"data_state_root": str(data_state_root.resolve())},
    )

    intents = discord.Intents.default()
    bot = commands.Bot(command_prefix="!", intents=intents)

    @bot.event
    async def on_ready() -> None:
        log.info("Discord bot ready", extra={"user": str(bot.user)})
        await bot.tree.sync()

    # Register commands. /scan refresh:true drops a scan-request marker for the trade runner to
    # execute (the boot guard already proved this process has no order/account/scan capability).
    from surface.discord.bot.commands.scan import setup as setup_scan
    await setup_scan(bot, candidates_dir, scan_requests_dir(data_state_root))

    # P8-4: read-only ops commands (/watchlist /journal /health /pnl /brief) + /watch_add /watch_remove.
    # Reads are display-only; watch add/remove drop curation-request markers for the runner to apply.
    from surface.discord.bot.commands.ops import setup as setup_ops
    await setup_ops(
        bot,
        candidates_dir=candidates_dir,
        state_dir=state_dir,
        log_dir=log_dir,
        thesis_dir=thesis_dir,
        watchlist_requests_dir=watchlist_requests_dir(data_state_root),
        settings=settings,
    )

    await bot.start(token)


def main() -> None:
    args = _parse_args()
    asyncio.run(_main(args.env_file, args.log_json))


if __name__ == "__main__":
    main()
