"""Discord read-only ops commands (P8-4): /watchlist /journal /health /pnl /brief.

ALL read-only and display-only — they read shared/ files (thesis, dashboard.json, Gen2 shadow
counterfactual trade_events, candidate files) and render embeds. NONE of them places, controls, or
implies an order: trade control is excluded by the process boundary (v3_discord has no account/order
capability — the boot guard proves it). This Cog imports NOTHING from v3_trader (or dashboard); the
shadow P&L parser lives in trade.learn.measurement (shared base layer, consumed by both dashboard and
discord), keeping the one-way process boundary intact.
"""
from __future__ import annotations

import asyncio
from pathlib import Path

import discord
from discord import app_commands
from discord.ext import commands
from trade.learn.measurement.shadow_trade_summary import (
    load_shadow_closed_trades,
    summarize_shadow_trades,
)
from trade.learn.thesis_store import ThesisStoreError, WatchlistStore
from trade.shared.contracts.candidate_schema import parse_candidate_file
from trade.shared.contracts.dashboard_state import DashboardState, DashboardStateError
from trade.shared.utils.atomic_json import read_json_or_none
from trade.shared.utils.env_loader import Settings
from trade.shared.utils.logging import get_logger
from trade.shared.utils.time_utils import market_trading_date, utc_now_iso
from trade.strategy.engine_registry import EngineToggleConfig

from out_discord.brief_writer import build_candidate_brief
from out_discord.formatters.brief_formatter import format_brief_embed
from out_discord.formatters.ops_formatter import (
    format_engines_embed,
    format_health_embed,
    format_health_offline,
    format_journal_embed,
    format_pnl_embed,
    format_watchlist_embed,
)
from out_discord.llm.ollama_advisor import OllamaAdvisor, OllamaAdvisorParams

log = get_logger(__name__)

_COUNTERFACTUAL_PARTITION = "counterfactual"  # R7-D2: Gen2 shadow trade_events 파티션(=ShadowPerfReader mode)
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
    @app_commands.command(name="pnl", description="반사실(shadow) 매매 요약 — gross 손익·전략별")
    async def pnl(self, interaction: discord.Interaction) -> None:
        await interaction.response.defer(thinking=True)
        try:
            embed_data = await asyncio.to_thread(self._load_pnl)
            await interaction.followup.send(embed=discord.Embed.from_dict(embed_data))
        except Exception as exc:
            log.exception("pnl command failed: %s", exc)
            await interaction.followup.send(f"❌ 실패: {exc}", ephemeral=True)

    def _load_pnl(self) -> dict:
        # R7-D2: Gen2 counterfactual trade_events(shadow) 를 SSOT 로더/요약으로 집계한다. 옛 Gen1
        # paper_order_log.jsonl(부재 파일 → 영구 빈값)을 대체. dashboard→discord import 경계를 넘지 않도록
        # 파서는 trade.learn.measurement 공유 위치(dashboard·discord 양쪽 소비)이며, 파티션은 log_dir 하위의
        # counterfactual(=ShadowPerfReader mode="counterfactual" 와 동일 경로). 손상 라인 honest-skip.
        trades = load_shadow_closed_trades(self._log_dir / _COUNTERFACTUAL_PARTITION)
        return format_pnl_embed(summarize_shadow_trades(trades))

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
