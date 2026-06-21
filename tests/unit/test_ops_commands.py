"""Tests for P8-4 read-only ops: ops_formatter (pure) + OpsCommands._load_* (file IO)."""
from __future__ import annotations

from pathlib import Path

import pytest

from engine.shared.contracts.dashboard_state import (
    DASHBOARD_STATE_SCHEMA,
    DashboardState,
    SystemStatus,
)
from engine.shared.utils.atomic_json import write_json
from v3_discord.interface.bot.commands.ops import OpsCommands
from v3_discord.interface.formatters.ops_formatter import (
    format_engines_embed,
    format_health_embed,
    format_health_offline,
    format_journal_embed,
    format_pnl_embed,
    format_watchlist_embed,
)
from v3_discord.scanner.engine_registry import EngineToggleConfig
from v3_discord.scanner.thesis_store import (
    ThesisRecord,
    ThesisState,
    WatchlistStore,
)


def _record(symbol="005930", state=ThesisState.WATCHING, days=("2026-06-10", "2026-06-13")) -> ThesisRecord:
    return ThesisRecord(
        symbol=symbol,
        first_seen=days[0],
        first_seen_at_utc=f"{days[0]}T00:00:00+00:00",
        last_seen=days[-1],
        seen_trading_dates=tuple(days),
        state=state,
        thesis_text=f"{symbol} 관찰: 지지선 풀백 대기",
    )


def _status(**kw) -> SystemStatus:
    base = {
        "loop_running": True,
        "kill_switch_active": False,
        "kill_switch_reason": None,
        "data_quality": "ok",
        "broker_connection": "connected",
        "daily_pnl_krw": 0.0,
        "updated_at_utc": "2026-06-15T00:00:00+00:00",
    }
    base.update(kw)
    return SystemStatus(**base)


# --------------------------------------------------------------------------- #
# ops_formatter (pure)
# --------------------------------------------------------------------------- #
def test_watchlist_embed_orders_ready_first() -> None:
    recs = {
        "A": _record("A", ThesisState.WATCHING),
        "B": _record("B", ThesisState.READY),
        "C": _record("C", ThesisState.RETIRED),
    }
    emb = format_watchlist_embed(recs)
    symbols = [f["name"].split(" ")[0] for f in emb["fields"]]
    assert symbols[0] == "B"  # READY first
    assert "C" not in symbols  # RETIRED excluded
    assert "매수 신호 아님" in emb["title"]


def test_journal_embed_has_thesis() -> None:
    emb = format_journal_embed(_record("005930"))
    assert "005930" in emb["title"]
    field_text = " ".join(f["value"] for f in emb["fields"])
    assert "지지선 풀백" in field_text


def test_health_embed_running() -> None:
    emb = format_health_embed(_status())
    vals = {f["name"]: f["value"] for f in emb["fields"]}
    assert "가동" in vals["루프"]
    assert "inactive" in vals["킬스위치"]


def test_health_embed_killswitch_active() -> None:
    emb = format_health_embed(_status(kill_switch_active=True, kill_switch_reason="manual"))
    vals = {f["name"]: f["value"] for f in emb["fields"]}
    assert "ACTIVE" in vals["킬스위치"]
    assert "manual" in vals["킬스위치"]


def test_health_offline() -> None:
    emb = format_health_offline()
    assert emb["fields"] == []
    assert "없음" in emb["description"]


def test_pnl_empty() -> None:
    emb = format_pnl_embed([])
    assert "없음" in emb["description"]
    assert emb["fields"] == []


def test_pnl_summary() -> None:
    fills = [
        {"side": "BUY", "net_cash_krw": -1_000_000, "commission_krw": 150, "tax_krw": 0, "slippage_krw": 50},
        {"side": "SELL", "net_cash_krw": 1_050_000, "commission_krw": 157, "tax_krw": 2100, "slippage_krw": 50},
    ]
    emb = format_pnl_embed(fills)
    vals = {f["name"]: f["value"] for f in emb["fields"]}
    assert "매수 1" in vals["체결 수"]
    assert "매도 1" in vals["체결 수"]


def test_pnl_ignores_bad_numbers() -> None:
    fills = [{"side": "BUY", "net_cash_krw": "garbage", "commission_krw": None}]
    emb = format_pnl_embed(fills)  # must not crash
    assert emb["fields"]


# --------------------------------------------------------------------------- #
# OpsCommands._load_* (file IO, no discord)
# --------------------------------------------------------------------------- #
def _cog(tmp: Path) -> OpsCommands:
    return OpsCommands(
        None,  # type: ignore[arg-type]
        candidates_dir=tmp,
        state_dir=tmp,
        log_dir=tmp,
        thesis_dir=tmp,
    )


def test_load_watchlist_reads_store(tmp_path: Path) -> None:
    WatchlistStore(tmp_path).save({"005930": _record("005930", ThesisState.READY)})
    emb = _cog(tmp_path)._load_watchlist()
    assert any("005930" in f["name"] for f in emb["fields"])


def test_load_journal_found(tmp_path: Path) -> None:
    WatchlistStore(tmp_path).save({"005930": _record("005930")})
    emb = _cog(tmp_path)._load_journal("005930")
    assert emb is not None and "005930" in emb["title"]


def test_load_journal_not_found(tmp_path: Path) -> None:
    WatchlistStore(tmp_path).save({"005930": _record("005930")})
    assert _cog(tmp_path)._load_journal("999999") is None


def test_load_health_offline_when_no_file(tmp_path: Path) -> None:
    emb = _cog(tmp_path)._load_health()
    assert emb["fields"] == []  # offline embed


def test_load_health_reads_dashboard(tmp_path: Path) -> None:
    state = DashboardState(
        schema_version=DASHBOARD_STATE_SCHEMA,
        generated_at_utc="2026-06-15T00:00:00+00:00",
        system=_status(),
    )
    write_json(tmp_path / "dashboard.json", state.to_dict())
    emb = _cog(tmp_path)._load_health()
    vals = {f["name"]: f["value"] for f in emb["fields"]}
    assert "가동" in vals["루프"]


def test_load_pnl_empty_when_no_log(tmp_path: Path) -> None:
    emb = _cog(tmp_path)._load_pnl()
    assert "없음" in emb["description"]


def test_load_pnl_skips_corrupt_line(tmp_path: Path) -> None:
    # a single malformed JSONL line must NOT blank the whole /pnl (tolerant read)
    log_path = tmp_path / "paper_order_log.jsonl"
    log_path.write_text(
        '{"side": "BUY", "net_cash_krw": -1000, "commission_krw": 5, "tax_krw": 0, "slippage_krw": 1}\n'
        "{ this is not valid json\n"
        '{"side": "SELL", "net_cash_krw": 1100, "commission_krw": 5, "tax_krw": 2, "slippage_krw": 1}\n',
        encoding="utf-8",
    )
    emb = _cog(tmp_path)._load_pnl()
    vals = {f["name"]: f["value"] for f in emb["fields"]}
    assert "매수 1" in vals["체결 수"]  # both valid lines counted, corrupt one skipped
    assert "매도 1" in vals["체결 수"]


def test_load_health_corrupt_raises(tmp_path: Path) -> None:
    # corrupt dashboard.json must surface as an error, not a fake-healthy embed
    write_json(tmp_path / "dashboard.json", {"schema_version": "wrong.v9"})
    with pytest.raises(RuntimeError, match="손상"):
        _cog(tmp_path)._load_health()


def test_load_brief_not_in_scan(tmp_path: Path) -> None:
    # no candidate files => brief returns None (honest "not in scan")
    assert _cog(tmp_path)._load_brief("005930", "KR") is None


# --------------------------------------------------------------------------- #
# /engines (대표님 비전 ②: 엔진 역할·on/off 가시화)
# --------------------------------------------------------------------------- #
def test_engines_embed_lists_all() -> None:
    emb = format_engines_embed(EngineToggleConfig())
    # all engines enabled by default
    assert "켜짐" in emb["description"]
    # ENTRY_SETUP engines (vcp/cup_handle) appear with a pattern
    text = " ".join(f["value"] for f in emb["fields"])
    assert "vcp_engine" in text
    assert "cup_handle_engine" in text
    assert "원칙 G" in emb["description"]


def test_engines_embed_shows_disabled() -> None:
    cfg = EngineToggleConfig(disabled=frozenset({"vcp_engine"}))
    emb = format_engines_embed(cfg)
    text = " ".join(f["value"] for f in emb["fields"])
    # vcp shown with the disabled mark
    assert "⛔ `vcp_engine`" in text
    assert "✅ `cup_handle_engine`" in text


def test_load_engines_via_cog(tmp_path: Path) -> None:
    emb = _cog(tmp_path)._load_engines()  # no settings => all enabled
    assert emb["title"].startswith("🔧")
    assert emb["fields"]


def test_brief_advisor_off_by_default(tmp_path: Path) -> None:
    # no settings => advisor None (deterministic brief, no LLM call)
    assert _cog(tmp_path)._build_advisor() is None


def test_brief_advisor_on_when_enabled(tmp_path: Path) -> None:
    from engine.shared.utils.env_loader import Settings
    from v3_discord.interface.llm.ollama_advisor import OllamaAdvisor
    cog = OpsCommands(
        None,  # type: ignore[arg-type]
        candidates_dir=tmp_path, state_dir=tmp_path, log_dir=tmp_path, thesis_dir=tmp_path,
        settings=Settings({"OLLAMA_ENABLED": "true", "OLLAMA_MODEL": "llama3.1:8b"}, "test"),
    )
    assert isinstance(cog._build_advisor(), OllamaAdvisor)
