"""Discord ops commands (P8-4): read-only /watchlist /journal /health /pnl /brief + /watch_add
/watch_remove (curation-request markers).

The read commands are display-only — they read shared/ files (thesis, dashboard.json, Gen2 shadow
counterfactual trade_events, candidate files) and render embeds. /watch_add /watch_remove drop a
JSON request marker (trade.infra.surface_requests) that the trade runner drains and applies to the
WatchlistCurationStore — the keyless surface holds NO order capability and NO curation write path.
NONE of these places, controls, or implies an order: this Cog imports NOTHING from the order path
(trade.execute / trade.risk); the boot guard (SurfaceEnvGuard) proves the process holds no KIS key.
The shadow P&L parser lives in trade.learn.measurement (shared base layer, consumed by both dashboard
and discord), keeping the one-way boundary (core ↛ discord surface) intact.
"""
from __future__ import annotations

import asyncio
from pathlib import Path

import discord
from discord import app_commands
from discord.ext import commands
from trade.infra.surface_requests import write_request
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

from surface.discord.brief_writer import build_candidate_brief
from surface.discord.formatters.brief_formatter import format_brief_embed
from surface.discord.formatters.ops_formatter import (
    format_engines_embed,
    format_health_embed,
    format_health_offline,
    format_journal_embed,
    format_pnl_embed,
    format_watchlist_embed,
)
from surface.discord.llm.ollama_advisor import OllamaAdvisor, OllamaAdvisorParams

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
        watchlist_requests_dir: Path,
        settings: Settings | None = None,
    ) -> None:
        self._bot = bot
        self._candidates_dir = candidates_dir
        self._state_dir = state_dir
        self._log_dir = log_dir
        self._thesis_dir = thesis_dir
        # keyless surface: manual watch add/remove drop a marker here for the trade runner to apply
        # to the WatchlistCurationStore (source="manual") — the surface holds no curation write path.
        self._watchlist_requests_dir = watchlist_requests_dir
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

    # ------------------------------------------------------------------ /watch_add
    @app_commands.command(
        name="watch_add", description="워치리스트에 수동 등록 요청 (매수 신호 아님·큐레이션)"
    )
    @app_commands.describe(symbol="종목코드 (예: 005930)", reason="등록 사유 (선택)")
    async def watch_add(
        self, interaction: discord.Interaction, symbol: str, reason: str = ""
    ) -> None:
        await self._submit_watch(interaction, "add", symbol, reason)

    # --------------------------------------------------------------- /watch_remove
    @app_commands.command(
        name="watch_remove", description="워치리스트에서 수동 제거 요청 (큐레이션)"
    )
    @app_commands.describe(symbol="종목코드 (예: 005930)", reason="제거 사유 (선택)")
    async def watch_remove(
        self, interaction: discord.Interaction, symbol: str, reason: str = ""
    ) -> None:
        await self._submit_watch(interaction, "remove", symbol, reason)

    async def _submit_watch(
        self, interaction: discord.Interaction, action: str, symbol: str, reason: str
    ) -> None:
        # Empty-symbol reject at the command (double-defense: the consumer also raises ValueError on
        # a blank symbol) — never drop a marker the runner would just log-and-discard.
        if not symbol.strip():
            await interaction.response.send_message("❌ 종목코드가 비어 있습니다.", ephemeral=True)
            return
        await interaction.response.defer(thinking=True, ephemeral=True)
        try:
            path = await asyncio.to_thread(self._request_watch, action, symbol, reason)
            verb = "등록" if action == "add" else "제거"
            await interaction.followup.send(
                f"📝 {symbol} 워치리스트 {verb} 요청을 접수했습니다 — 러너가 주기적으로 반영합니다"
                f"(매수 신호 아님·큐레이션 등록).\n`{path.name}`",
                ephemeral=True,
            )
        except Exception as exc:
            log.exception("watch_%s command failed: %s", action, exc)
            await interaction.followup.send(f"❌ 실패: {exc}", ephemeral=True)

    def _request_watch(self, action: str, symbol: str, reason: str) -> Path:
        """Drop a manual watchlist add/remove marker for the trade runner to apply (keyless surface
        holds no curation write path). Payload == trade.infra.surface_intake consume contract."""
        return write_request(
            self._watchlist_requests_dir,
            {"action": action, "symbol": symbol.strip(), "reason": reason.strip()},
        )


async def setup(
    bot: commands.Bot,
    *,
    candidates_dir: Path,
    state_dir: Path,
    log_dir: Path,
    thesis_dir: Path,
    watchlist_requests_dir: Path,
    settings: Settings | None = None,
) -> None:
    await bot.add_cog(
        OpsCommands(
            bot,
            candidates_dir=candidates_dir,
            state_dir=state_dir,
            log_dir=log_dir,
            thesis_dir=thesis_dir,
            watchlist_requests_dir=watchlist_requests_dir,
            settings=settings,
        )
    )
