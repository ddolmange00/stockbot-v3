"""Tests for P8-4 read-only ops: ops_formatter (pure) + OpsCommands._load_* (file IO)."""
from __future__ import annotations

from datetime import UTC, datetime
from pathlib import Path

import pytest

from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
from stockbot.app.runtime.shadow_lifecycle import ShadowBook
from stockbot.learning.measurement.shadow_trade_summary import (
    load_shadow_closed_trades,
    summarize_shadow_trades,
)
from stockbot.scenario.thesis_store import (
    ThesisRecord,
    ThesisState,
    WatchlistStore,
)
from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from stockbot.shared.contracts.dashboard_state import (
    DASHBOARD_STATE_SCHEMA,
    DashboardState,
    SystemStatus,
)
from stockbot.shared.contracts.feed_models import PriceSnapshot
from stockbot.shared.utils.atomic_json import write_json
from stockbot.strategies.engine_registry import EngineToggleConfig
from stockbot.surface.discord.bot.commands.ops import OpsCommands
from stockbot.surface.discord.formatters.ops_formatter import (
    format_engines_embed,
    format_health_embed,
    format_health_offline,
    format_journal_embed,
    format_pnl_embed,
    format_watchlist_embed,
)
from tests.unit.test_company_analysis import _analysis


def _shadow_closed_partition(tmp_path: Path) -> Path:
    """R7-D2: tmp_path/counterfactual 에 실 청산 trade 1건(진입→stop-out)을 ShadowBook 로 기록(mock 0)."""
    log_dir = tmp_path / "counterfactual"
    log_dir.mkdir(exist_ok=True)
    book = ShadowBook(log_dir, run_id="counterfactual-test")
    now = datetime(2026, 6, 26, 1, 0, 0, tzinfo=UTC)
    cand = CandidateItem(
        symbol="005930", rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("INTRADAY_MOMENTUM",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("INTRADAY_ORB",),
        key_levels=KeyLevels(orb_high=72000.0, support=70000.0, resistance=80000.0),
        activation_required=(), risk_flags=(), engine_votes=(), scenario_stop=70000.0,
    )
    book.consider_entry(
        cand, PriceSnapshot(symbol="005930", ts_iso="2026-06-26T01:00:00+00:00", price=72000.0),
        would_trigger=True, now=now,
    )
    book.consider_manage(
        "005930", PriceSnapshot(symbol="005930", ts_iso="2026-06-26T01:00:00+00:00", price=69000.0),
        now=now,
    )
    return log_dir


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
    # R7-D2: Gen2 요약 — 청산·오픈 0 → offline-honest 빈 embed
    emb = format_pnl_embed(summarize_shadow_trades([]))
    assert "없음" in emb["description"]
    assert emb["fields"] == []


def test_pnl_summary(tmp_path: Path) -> None:
    # 실 로직: ShadowBook 이 counterfactual 파티션에 청산 trade 기록 → 로더 → 요약 → embed
    log_dir = _shadow_closed_partition(tmp_path)
    trades = load_shadow_closed_trades(log_dir)
    emb = format_pnl_embed(summarize_shadow_trades(trades))
    vals = {f["name"]: f["value"] for f in emb["fields"]}
    assert "청산 trade" in vals
    assert "1" in vals["청산 trade"]
    # net 완전(청산 1건 net 보유) → net 주 기준·gross 병기(구 "gross 전용·비용 미배선" 라벨 제거)
    assert "누적 net P&L" in vals and "누적 gross P&L" in vals
    assert "전략별 (net R)" in vals
    assert "gross" in vals["전략별 (net R)"]  # 전략 라인에 gross 병기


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
        watchlist_requests_dir=tmp / "watch_requests",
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
    # counterfactual 파티션 부재(봇 미가동) → offline-honest 빈 embed
    emb = _cog(tmp_path)._load_pnl()
    assert "없음" in emb["description"]


def test_load_pnl_reads_counterfactual_partition(tmp_path: Path) -> None:
    # R7-D2: _load_pnl 은 log_dir/counterfactual 의 Gen2 trade_events 를 집계한다
    _shadow_closed_partition(tmp_path)
    emb = _cog(tmp_path)._load_pnl()
    vals = {f["name"]: f["value"] for f in emb["fields"]}
    assert "청산 trade" in vals


def test_load_pnl_skips_corrupt_line(tmp_path: Path) -> None:
    # a single malformed JSONL line must NOT blank the whole /pnl (tolerant honest-skip read)
    log_dir = _shadow_closed_partition(tmp_path)
    part = next(p for p in log_dir.iterdir() if p.name.startswith("trade_events"))
    with part.open("a", encoding="utf-8") as fh:
        fh.write("{ this is not valid json\n")
    emb = _cog(tmp_path)._load_pnl()
    vals = {f["name"]: f["value"] for f in emb["fields"]}
    assert "청산 trade" in vals  # valid trade still counted, corrupt line skipped


def test_load_health_corrupt_raises(tmp_path: Path) -> None:
    # corrupt dashboard.json must surface as an error, not a fake-healthy embed
    write_json(tmp_path / "dashboard.json", {"schema_version": "wrong.v9"})
    with pytest.raises(RuntimeError, match="손상"):
        _cog(tmp_path)._load_health()


def test_load_brief_not_in_scan(tmp_path: Path) -> None:
    # no durable CompanyAnalysis => honest missing result, independent of candidate files
    assert _cog(tmp_path)._load_brief("005930", "KR") is None


def test_load_brief_reads_company_analysis_without_candidate_score_or_scenario(tmp_path: Path) -> None:
    CompanyAnalysisStore(tmp_path).save(_analysis())

    embed = _cog(tmp_path)._load_brief("005930", "KR")

    assert embed is not None
    assert "005930" in embed["title"]
    values = " ".join(field["value"] for field in embed["fields"])
    assert "반도체" in values
    assert "2025FY" in values
    assert "analysis-005930-1" in values
    assert "rank" not in str(embed).lower()
    assert "진입" not in str(embed)
    assert "목표" not in str(embed)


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


# --------------------------------------------------------------------------- #
# /watch_add /watch_remove (keyless surface → request marker → runner intake)
# --------------------------------------------------------------------------- #
def _watch_cog(state_root: Path) -> OpsCommands:
    from stockbot.shared.paths import watchlist_requests_dir
    return OpsCommands(
        None,  # type: ignore[arg-type]
        candidates_dir=state_root, state_dir=state_root, log_dir=state_root, thesis_dir=state_root,
        watchlist_requests_dir=watchlist_requests_dir(state_root),
    )


def test_request_watch_writes_consume_contract_marker(tmp_path: Path) -> None:
    import json

    cog = _watch_cog(tmp_path / "state")
    path = cog._request_watch("add", " 005930 ", " 지지선 풀백 ")
    # exactly one marker written, content == the stockbot.surface.surface_intake._apply_one contract
    # (symbol/reason stripped at the surface — double-strip is idempotent with the consumer).
    assert path.exists()
    assert json.loads(path.read_text(encoding="utf-8")) == {
        "action": "add", "symbol": "005930", "reason": "지지선 풀백",
    }


def test_watch_add_round_trip_registers_manual(tmp_path: Path) -> None:
    from stockbot.scenario.watchlist import WatchlistCurationStore
    from stockbot.shared.paths import watchlist_path
    from stockbot.surface.surface_intake import consume_watchlist_requests

    state = tmp_path / "state"
    cog = _watch_cog(state)
    cog._request_watch("add", "005930", "지지선 풀백")
    applied = consume_watchlist_requests(state, on_date="2026-06-15")
    assert applied == 1
    records = WatchlistCurationStore(watchlist_path(state)).load()
    assert "005930" in records
    rec = records["005930"]
    assert rec.active is True
    assert rec.registration_source == "manual"
    assert rec.registered_at == "2026-06-15"


def test_watch_remove_round_trip_deactivates(tmp_path: Path) -> None:
    from stockbot.scenario.watchlist import WatchlistCurationStore
    from stockbot.shared.paths import watchlist_path
    from stockbot.surface.surface_intake import consume_watchlist_requests

    state = tmp_path / "state"
    cog = _watch_cog(state)
    cog._request_watch("add", "005930", "add")
    consume_watchlist_requests(state, on_date="2026-06-15")
    cog._request_watch("remove", "005930", "손절 이탈")
    applied = consume_watchlist_requests(state, on_date="2026-06-16")
    assert applied == 1
    records = WatchlistCurationStore(watchlist_path(state)).load()
    rec = records["005930"]
    assert rec.active is False
    assert rec.removed_at == "2026-06-16"
    assert rec.removal_reason == "손절 이탈"
