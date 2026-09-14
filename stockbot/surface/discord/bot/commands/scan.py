"""Discord /scan slash command (S6-B2 keyless surface).

READ path: reads the latest produced candidate file (keyless — no KIS, no scan engine).
REFRESH: the surface holds NO KIS credentials (SurfaceEnvGuard), so it cannot run a live scan
in-process. Instead ``refresh:true`` drops a scan-request MARKER that the trade runner (the
key-holding process) drains and executes ("러너/스캔 실행은 trade 소관"). The operator re-runs
``/scan`` shortly after to read the freshly produced file.
"""
from __future__ import annotations

import asyncio
from pathlib import Path

import discord
from discord import app_commands
from discord.ext import commands

from stockbot.shared.contracts.candidate_schema import parse_candidate_file
from stockbot.shared.utils.atomic_json import read_json_or_none
from stockbot.shared.utils.logging import get_logger
from stockbot.shared.utils.time_utils import market_trading_date
from stockbot.surface.discord.formatters.discord_scan_formatter import format_scan_embed
from stockbot.surface.surface_requests import write_request

log = get_logger(__name__)

_VALID_MARKETS = ["KR", "US"]
_VALID_MODES = ["PREMARKET", "INTRADAY", "CLOSE"]
# When the user doesn't pick a mode, try the produced files in this order (read path).
_MODE_FALLBACK_ORDER = ["CLOSE", "INTRADAY", "PREMARKET"]


class ScanCommands(commands.Cog):
    def __init__(
        self,
        bot: commands.Bot,
        shared_candidates_dir: Path,
        requests_dir: Path,
    ) -> None:
        self._bot = bot
        self._candidates_dir = shared_candidates_dir
        # keyless surface: refresh drops a marker here for the trade runner to execute (no in-process
        # scan — the boot guard proved this process holds no KIS key / scan capability).
        self._requests_dir = requests_dir

    @app_commands.command(name="scan", description="Show scan results (refresh=request a live re-scan)")
    @app_commands.describe(
        market="Market to scan (KR or US)",
        mode="Scan mode (default: latest available)",
        top="Number of top candidates to show (1-10)",
        refresh="Request a fresh live scan from the trade runner (result appears shortly; re-run /scan)",
    )
    @app_commands.choices(
        market=[app_commands.Choice(name=m, value=m) for m in _VALID_MARKETS],
        mode=[app_commands.Choice(name=m, value=m) for m in _VALID_MODES],
    )
    async def scan(
        self,
        interaction: discord.Interaction,
        market: str = "KR",
        mode: str | None = None,
        top: int = 5,
        refresh: bool = False,
    ) -> None:
        top = max(1, min(top, 10))
        await interaction.response.defer(thinking=True)
        try:
            if refresh:
                path = await asyncio.to_thread(self._request_live_scan, market, mode)
                await interaction.followup.send(
                    f"🛰️ 라이브 스캔을 요청했습니다({market} {mode or 'auto'}). 트레이드 러너가 곧 "
                    f"실행합니다 — 잠시 후 `/scan` 으로 결과를 확인하세요.\n`{path.name}`",
                    ephemeral=True,
                )
                return
            embed_data = await asyncio.to_thread(self._load_scan_embed, market, mode, top)
            embed = discord.Embed.from_dict(embed_data)
            await interaction.followup.send(embed=embed)
        except Exception as exc:
            log.exception("scan command failed: %s", exc)
            await interaction.followup.send(f"❌ Scan failed: {exc}", ephemeral=True)

    def _load_scan_embed(self, market: str, mode: str | None, top: int) -> dict:
        # Market-local trading date (KR=KST) so a KST-premarket scan matches the writer's date.
        date = market_trading_date(market)
        # Explicit mode -> that one only; no mode -> first produced file in fallback order.
        modes = [mode] if mode else _MODE_FALLBACK_ORDER
        for m in modes:
            path = self._candidates_dir / f"{market}_{m}_{date}.json"
            raw = read_json_or_none(path)
            if raw is not None:
                candidate_file = parse_candidate_file(raw)
                return format_scan_embed(candidate_file, top_n=top)
        raise FileNotFoundError(f"No scan file for {market} [{', '.join(modes)}] {date}")

    def _request_live_scan(self, market: str, mode: str | None) -> Path:
        """Drop a scan-request marker for the trade runner to execute (keyless surface can't scan)."""
        return write_request(self._requests_dir, {"market": market, "mode": mode})


async def setup(
    bot: commands.Bot,
    shared_candidates_dir: Path,
    requests_dir: Path,
) -> None:
    await bot.add_cog(ScanCommands(bot, shared_candidates_dir, requests_dir))
