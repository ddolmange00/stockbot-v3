"""v3_discord entry point.

Usage:
    python -m v3_discord.main --env-file env/discord.env

Boot sequence:
    1. Parse --env-file argument
    2. load_env(path) — explicit path, no auto-discovery
    3. DiscordEnvGuard.check() — raises if KIS keys detected
    4. Start Discord bot
"""
from __future__ import annotations

import argparse
import asyncio
import sys
from pathlib import Path

import discord
from discord.ext import commands

from engine.shared.utils.env_loader import DiscordEnvGuard, load_env
from engine.shared.utils.logging import configure_logging, get_logger

log = get_logger(__name__)


def _parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description="v3_discord bot")
    parser.add_argument("--env-file", required=True, help="Path to discord.env file")
    parser.add_argument("--log-json", action="store_true", help="Emit JSON log lines")
    return parser.parse_args(argv)


async def _main(env_file: str, log_json: bool) -> None:
    settings = load_env(env_file)

    try:
        DiscordEnvGuard.check(settings)
    except Exception as exc:
        log.critical("Boot guard failed: %s", exc)
        sys.exit(1)

    configure_logging(level="INFO", json_output=log_json)
    log.info("v3_discord booting", extra={"env_file": env_file})

    token = settings.require("DISCORD_TOKEN")
    candidates_dir = Path(settings.get("SHARED_CANDIDATES_DIR", "shared/candidates"))
    state_dir = Path(settings.get("SHARED_STATE_DIR", "shared/state"))
    log_dir = Path(settings.get("SHARED_LOG_DIR", "shared/logs"))
    thesis_dir = Path(settings.get("SHARED_THESIS_DIR", "shared/watchlist_thesis"))

    intents = discord.Intents.default()
    bot = commands.Bot(command_prefix="!", intents=intents)

    @bot.event
    async def on_ready() -> None:
        log.info("Discord bot ready", extra={"user": str(bot.user)})
        await bot.tree.sync()

    # Register commands. settings is passed so /scan refresh:true can run a live on-demand scan
    # (the boot guard already proved this process has no order/account capability).
    from v3_discord.interface.bot.commands.scan import setup as setup_scan
    await setup_scan(bot, candidates_dir, settings)

    # P8-4: read-only ops commands (/watchlist /journal /health /pnl /brief). All display-only;
    # the boot guard already proved this process has no order/account capability.
    from v3_discord.interface.bot.commands.ops import setup as setup_ops
    await setup_ops(
        bot,
        candidates_dir=candidates_dir,
        state_dir=state_dir,
        log_dir=log_dir,
        thesis_dir=thesis_dir,
        settings=settings,
    )

    await bot.start(token)


def main() -> None:
    args = _parse_args()
    asyncio.run(_main(args.env_file, args.log_json))


if __name__ == "__main__":
    main()
