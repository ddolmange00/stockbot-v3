"""Discord /scan slash command."""
from __future__ import annotations

import asyncio
from pathlib import Path

import discord
from discord import app_commands
from discord.ext import commands

from engine.shared.contracts.candidate_schema import parse_candidate_file
from engine.shared.utils.atomic_json import read_json_or_none
from engine.shared.utils.env_loader import Settings
from engine.shared.utils.logging import get_logger
from engine.shared.utils.time_utils import market_trading_date
from v3_discord.interface.formatters.discord_scan_formatter import format_scan_embed

log = get_logger(__name__)

_VALID_MARKETS = ["KR", "US"]
_VALID_MODES = ["PREMARKET", "INTRADAY", "CLOSE"]
# When the user doesn't pick a mode, try the produced files in this order (read path), and on a
# refresh a live scan runs at the mode matching the current time (current_scan_mode).
_MODE_FALLBACK_ORDER = ["CLOSE", "INTRADAY", "PREMARKET"]


class ScanCommands(commands.Cog):
    def __init__(
        self,
        bot: commands.Bot,
        shared_candidates_dir: Path,
        settings: Settings | None = None,
    ) -> None:
        self._bot = bot
        self._candidates_dir = shared_candidates_dir
        # settings present -> /scan refresh:true can run a live on-demand scan (KRX auth + funnel).
        # Absent (e.g. unit tests) -> refresh degrades to the read path.
        self._settings = settings
        # Process-wide single-flight for live refreshes: a live scan installs a pykrx GLOBAL auth
        # session (krx_session.authenticate_krx), which is NOT thread-safe — two concurrent
        # refreshes would clobber each other's session mid-scan (Codex review). Serialize them.
        self._refresh_lock = asyncio.Lock()

    @app_commands.command(name="scan", description="Show scan results (refresh=live re-scan)")
    @app_commands.describe(
        market="Market to scan (KR or US)",
        mode="Scan mode (default: latest available / current session on refresh)",
        top="Number of top candidates to show (1-10)",
        refresh="Run a fresh live scan now (slower, ~tens of seconds) instead of reading the latest file",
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
            if refresh and self._settings is not None:
                if self._refresh_lock.locked():
                    await interaction.followup.send(
                        "⏳ 라이브 스캔이 이미 진행 중입니다. 끝난 뒤 다시 시도하세요.",
                        ephemeral=True,
                    )
                    return
                async with self._refresh_lock:
                    embed_data = await asyncio.to_thread(
                        self._run_live_scan, market, mode, top
                    )
            else:
                if refresh and self._settings is None:
                    log.warning("scan refresh requested but no settings wired; reading latest file")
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

    def _run_live_scan(self, market: str, mode: str | None, top: int) -> dict:
        """On-demand live scan (KRX auth + funnel). mode defaults to the current session's mode.

        capture_rejects=False: the on-demand scan does NOT persist reject_records (only the
        scheduled launchd scan feeds Track2), so repeated /scan refreshes don't pollute the
        forward-verdict cohort. Heavy (~tens of seconds) — run in a worker thread by the caller.

        SCAN-6 슬라이스4 후속: INTRADAY(명시 또는 장중 시각)는 이제 INTRADAY_HOT을 돌린다
        (KRX 일봉 + KIS UN 분봉). 분봉 fetch로 PREMARKET/CLOSE보다 느리고(rate-limit), KIS 키가
        없으면 build_quote_client가 KisConfigError로 fail-loud → "❌ Scan failed"로 표면화한다
        (빈 스캔 날조 대신 정직 실패, 원칙 D). discord.env엔 paper KIS 키가 주입돼 있다.
        """
        from v3_discord.scan_runner import execute_live_scan, resolve_runnable_scan_profile

        profile = resolve_runnable_scan_profile(mode)
        report = execute_live_scan(
            self._settings, market=market, profile=profile, top_n=top, capture_rejects=False
        )
        if report.path is None:
            raise FileNotFoundError(f"Live scan produced no file ({market} {profile})")
        raw = read_json_or_none(report.path)
        if raw is None:
            raise FileNotFoundError(f"Live scan file missing after scan ({report.path})")
        candidate_file = parse_candidate_file(raw)
        return format_scan_embed(candidate_file, top_n=top)


async def setup(
    bot: commands.Bot,
    shared_candidates_dir: Path,
    settings: Settings | None = None,
) -> None:
    await bot.add_cog(ScanCommands(bot, shared_candidates_dir, settings))
