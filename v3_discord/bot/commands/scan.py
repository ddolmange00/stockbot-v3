"""Discord /scan slash command."""
from __future__ import annotations

import asyncio
from pathlib import Path

import discord
from discord import app_commands
from discord.ext import commands

from common.contracts.candidate_schema import parse_candidate_file
from common.utils.atomic_json import read_json_or_none
from common.utils.logging import get_logger
from common.utils.time_utils import trading_date_str
from v3_discord.formatters.discord_scan_formatter import format_scan_embed

log = get_logger(__name__)

_VALID_MARKETS = ["KR", "US"]
_VALID_MODES = ["PREMARKET", "INTRADAY", "CLOSE"]


class ScanCommands(commands.Cog):
    def __init__(self, bot: commands.Bot, shared_candidates_dir: Path) -> None:
        self._bot = bot
        self._candidates_dir = shared_candidates_dir

    @app_commands.command(name="scan", description="Show latest scan results")
    @app_commands.describe(
        market="Market to scan (KR or US)",
        mode="Scan mode (PREMARKET, INTRADAY, CLOSE)",
        top="Number of top candidates to show (1-10)",
    )
    @app_commands.choices(
        market=[app_commands.Choice(name=m, value=m) for m in _VALID_MARKETS],
        mode=[app_commands.Choice(name=m, value=m) for m in _VALID_MODES],
    )
    async def scan(
        self,
        interaction: discord.Interaction,
        market: str = "KR",
        mode: str = "INTRADAY",
        top: int = 5,
    ) -> None:
        top = max(1, min(top, 10))
        await interaction.response.defer(thinking=True)
        try:
            embed_data = await asyncio.to_thread(
                self._load_scan_embed, market, mode, top
            )
            embed = discord.Embed.from_dict(embed_data)
            await interaction.followup.send(embed=embed)
        except Exception as exc:
            log.exception("scan command failed: %s", exc)
            await interaction.followup.send(
                f"❌ Scan failed: {exc}", ephemeral=True
            )

    def _load_scan_embed(self, market: str, mode: str, top: int) -> dict:
        date = trading_date_str()
        filename = f"{market}_{mode}_{date}.json"
        path = self._candidates_dir / filename
        raw = read_json_or_none(path)
        if raw is None:
            raise FileNotFoundError(f"No scan file for {market} {mode} {date}")
        candidate_file = parse_candidate_file(raw)
        return format_scan_embed(candidate_file, top_n=top)


async def setup(bot: commands.Bot, shared_candidates_dir: Path) -> None:
    await bot.add_cog(ScanCommands(bot, shared_candidates_dir))
