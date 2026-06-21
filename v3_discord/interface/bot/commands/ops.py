"""Discord read-only ops commands (P8-4): /watchlist /journal /health /pnl /brief.

ALL read-only and display-only — they read shared/ files (thesis, dashboard.json, paper log,
candidate files) and render embeds. NONE of them places, controls, or implies an order: trade
control is excluded by the process boundary (v3_discord has no account/order capability — the
boot guard proves it). This Cog imports NOTHING from v3_trader (or dashboard); it reads the
shared file contracts directly, keeping the one-way boundary intact.
"""
from __future__ import annotations

import asyncio
import json
from pathlib import Path

import discord
from discord import app_commands
from discord.ext import commands

from engine.shared.contracts.candidate_schema import parse_candidate_file
from engine.shared.contracts.dashboard_state import DashboardState, DashboardStateError
from engine.shared.utils.atomic_json import read_json_or_none
from engine.shared.utils.env_loader import Settings
from engine.shared.utils.logging import get_logger
from engine.shared.utils.time_utils import market_trading_date, utc_now_iso
from v3_discord.interface.formatters.brief_formatter import format_brief_embed
from v3_discord.interface.formatters.ops_formatter import (
    format_engines_embed,
    format_health_embed,
    format_health_offline,
    format_journal_embed,
    format_pnl_embed,
    format_watchlist_embed,
)
from v3_discord.interface.llm.ollama_advisor import OllamaAdvisor, OllamaAdvisorParams
from v3_discord.scanner.brief_writer import build_candidate_brief
from v3_discord.scanner.engine_registry import EngineToggleConfig
from v3_discord.scanner.thesis_store import ThesisStoreError, WatchlistStore

log = get_logger(__name__)

_PAPER_LOG_FILENAME = "paper_order_log.jsonl"
_DASHBOARD_FILENAME = "dashboard.json"
_MODE_FALLBACK_ORDER = ["CLOSE", "INTRADAY", "PREMARKET"]


class OpsCommands(commands.Cog):
    """Read-only operational visibility commands."""

    def __init__(
        self,
        bot: commands.Bot,
        *,
        candidates_dir: Path,
        state_dir: Path,
        log_dir: Path,
        thesis_dir: Path,
        settings: Settings | None = None,
    ) -> None:
        self._bot = bot
        self._candidates_dir = candidates_dir
        self._state_dir = state_dir
        self._log_dir = log_dir
        self._thesis_dir = thesis_dir
        self._settings = settings

    # ----------------------------------------------------------------- /watchlist
    @app_commands.command(
        name="watchlist", description="추적 중인 관찰 thesis 목록 (매수 신호 아님)"
    )
    async def watchlist(self, interaction: discord.Interaction) -> None:
        await interaction.response.defer(thinking=True)
        try:
            embed_data = await asyncio.to_thread(self._load_watchlist)
            await interaction.followup.send(embed=discord.Embed.from_dict(embed_data))
        except Exception as exc:
            log.exception("watchlist command failed: %s", exc)
            await interaction.followup.send(f"❌ 실패: {exc}", ephemeral=True)

    def _load_watchlist(self) -> dict:
        try:
            records = WatchlistStore(self._thesis_dir).load()
        except ThesisStoreError as exc:
            # corrupt/wrong-version thesis store: honest error, do not fabricate an empty list
            raise RuntimeError(f"thesis 저장소 손상: {exc}") from exc
        return format_watchlist_embed(records)

    # ------------------------------------------------------------------- /journal
    @app_commands.command(name="journal", description="특정 종목의 관찰 thesis 상세")
    @app_commands.describe(symbol="종목코드 (예: 005930)")
    async def journal(self, interaction: discord.Interaction, symbol: str) -> None:
        await interaction.response.defer(thinking=True)
        try:
            embed_data = await asyncio.to_thread(self._load_journal, symbol.strip())
            if embed_data is None:
                await interaction.followup.send(
                    f"📭 {symbol}: 추적 중인 thesis 없음.", ephemeral=True
                )
                return
            await interaction.followup.send(embed=discord.Embed.from_dict(embed_data))
        except Exception as exc:
            log.exception("journal command failed: %s", exc)
            await interaction.followup.send(f"❌ 실패: {exc}", ephemeral=True)

    def _load_journal(self, symbol: str) -> dict | None:
        try:
            records = WatchlistStore(self._thesis_dir).load()
        except ThesisStoreError as exc:
            raise RuntimeError(f"thesis 저장소 손상: {exc}") from exc
        record = records.get(symbol)
        if record is None:
            return None
        return format_journal_embed(record)

    # -------------------------------------------------------------------- /health
    @app_commands.command(name="health", description="트레이더 루프/킬스위치/데이터 헬스")
    async def health(self, interaction: discord.Interaction) -> None:
        await interaction.response.defer(thinking=True)
        try:
            embed_data = await asyncio.to_thread(self._load_health)
            await interaction.followup.send(embed=discord.Embed.from_dict(embed_data))
        except Exception as exc:
            log.exception("health command failed: %s", exc)
            await interaction.followup.send(f"❌ 실패: {exc}", ephemeral=True)

    def _load_health(self) -> dict:
        raw = read_json_or_none(self._state_dir / _DASHBOARD_FILENAME)
        if raw is None:
            return format_health_offline()
        try:
            state = DashboardState.parse(raw)
        except DashboardStateError as exc:
            # corrupt dashboard state: surface honestly rather than a fake-healthy embed
            raise RuntimeError(f"dashboard 상태 손상: {exc}") from exc
        return format_health_embed(state.system)

    # ----------------------------------------------------------------------- /pnl
    @app_commands.command(name="pnl", description="페이퍼 체결 요약 (관찰 단계는 0건)")
    async def pnl(self, interaction: discord.Interaction) -> None:
        await interaction.response.defer(thinking=True)
        try:
            embed_data = await asyncio.to_thread(self._load_pnl)
            await interaction.followup.send(embed=discord.Embed.from_dict(embed_data))
        except Exception as exc:
            log.exception("pnl command failed: %s", exc)
            await interaction.followup.send(f"❌ 실패: {exc}", ephemeral=True)

    def _load_pnl(self) -> dict:
        fills = self._read_fills_tolerant(self._log_dir / _PAPER_LOG_FILENAME)
        return format_pnl_embed(fills)

    @staticmethod
    def _read_fills_tolerant(path: Path) -> list[dict]:
        """Read paper fills, SKIPPING corrupt lines. The paper log is an append-only
        observability log — a single malformed line (e.g. a partial write) must not blank the
        whole /pnl summary. (engine.shared.read_jsonl raises on a bad line, which is right for the
        trader's own parsing but too strict for a read-only display command.)"""
        if not path.exists():
            return []
        out: list[dict] = []
        with path.open(encoding="utf-8") as fh:
            for lineno, line in enumerate(fh, 1):
                line = line.strip()
                if not line:
                    continue
                try:
                    row = json.loads(line)
                except json.JSONDecodeError:
                    log.warning("pnl_skip_corrupt_line", extra={"line": lineno})
                    continue
                if isinstance(row, dict):
                    out.append(row)
        return out

    # ------------------------------------------------------------------- /engines
    @app_commands.command(
        name="engines", description="스캐너 진입 시그널 엔진 목록·역할·on/off 상태"
    )
    async def engines(self, interaction: discord.Interaction) -> None:
        await interaction.response.defer(thinking=True)
        try:
            embed_data = await asyncio.to_thread(self._load_engines)
            await interaction.followup.send(embed=discord.Embed.from_dict(embed_data))
        except Exception as exc:
            log.exception("engines command failed: %s", exc)
            await interaction.followup.send(f"❌ 실패: {exc}", ephemeral=True)

    def _load_engines(self) -> dict:
        toggle = (
            EngineToggleConfig.from_settings(self._settings)
            if self._settings is not None
            else EngineToggleConfig()
        )
        return format_engines_embed(toggle)

    # --------------------------------------------------------------------- /brief
    @app_commands.command(
        name="brief", description="후보 종목 7섹션 브리핑 (선정 이유 설명)"
    )
    @app_commands.describe(symbol="종목코드 (예: 005930)", market="시장 (기본 KR)")
    async def brief(
        self, interaction: discord.Interaction, symbol: str, market: str = "KR"
    ) -> None:
        await interaction.response.defer(thinking=True)
        try:
            embed_data = await asyncio.to_thread(self._load_brief, symbol.strip(), market)
            if embed_data is None:
                await interaction.followup.send(
                    f"📭 {symbol}: 최신 스캔 후보에 없음.", ephemeral=True
                )
                return
            await interaction.followup.send(embed=discord.Embed.from_dict(embed_data))
        except Exception as exc:
            log.exception("brief command failed: %s", exc)
            await interaction.followup.send(f"❌ 실패: {exc}", ephemeral=True)

    def _load_brief(self, symbol: str, market: str) -> dict | None:
        advisor = self._build_advisor()
        date = market_trading_date(market)
        for mode in _MODE_FALLBACK_ORDER:
            raw = read_json_or_none(self._candidates_dir / f"{market}_{mode}_{date}.json")
            if raw is None:
                continue
            cf = parse_candidate_file(raw)
            for item in cf.candidates:
                if item.symbol == symbol:
                    brief = build_candidate_brief(
                        item,
                        generated_at_utc=utc_now_iso(),
                        data_quality=cf.data_quality,
                        advisor=advisor,
                    )
                    return format_brief_embed(brief)
        return None

    def _build_advisor(self) -> OllamaAdvisor | None:
        """Construct the LLM advisor ONLY when explicitly enabled (OLLAMA_ENABLED=true, the key in
        discord.env.example). Default off → deterministic 7-section brief, no LLM call (current
        behavior). Even when on, the advisor is fail-soft (offline/timeout/missing-model →
        llm_summary None), and the LLM has no order权."""
        if self._settings is None or not self._settings.get_bool("OLLAMA_ENABLED", False):
            return None
        return OllamaAdvisor(OllamaAdvisorParams.from_settings(self._settings))


async def setup(
    bot: commands.Bot,
    *,
    candidates_dir: Path,
    state_dir: Path,
    log_dir: Path,
    thesis_dir: Path,
    settings: Settings | None = None,
) -> None:
    await bot.add_cog(
        OpsCommands(
            bot,
            candidates_dir=candidates_dir,
            state_dir=state_dir,
            log_dir=log_dir,
            thesis_dir=thesis_dir,
            settings=settings,
        )
    )
