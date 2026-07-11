"""Tests for surface_export — 운영표면 export 생산자 (S6-A / D4).

오프라인 완결(tmp_path 로 전역 파일 미접촉). 커버 축:
  - 순수 섹션 빌더(positions/perf/scenarios/watchlist/candidates)
  - honest-blank(소스 정상·데이터 0 → blank_reason) vs broken-blank(소스 손상 → error) 구분
  - 각 소스 유/무 조합의 통합 조립(build_surface_snapshot) + atomic export round-trip
  - redaction(계좌·키 문자열 0 — 화이트리스트 투영 구조 증명, dummy 값 사용)
  - 러너 export 스레드 fail-soft(export 실패가 tick 을 절대 차단하지 않음)
"""
from __future__ import annotations

import json
import threading
from datetime import UTC, datetime

from trade.entry.scenario_queue import (
    Archetype,
    ScenarioQueueStore,
    ScenarioRecord,
)
from trade.infra import surface_export
from trade.infra.runner import _SurfaceExportScheduler
from trade.infra.runtime.heartbeat import make_heartbeat_writer
from trade.infra.runtime.run_mode import RunMode, resolve_partition
from trade.manage.models import Position, PositionState
from trade.manage.position_store import RuntimeState, RuntimeStateStore
from trade.risk.kill_switch import KillSwitch
from trade.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from trade.shared.paths import (
    scenario_queue_path,
    surface_snapshot_path,
    watchlist_path,
)
from trade.shared.utils.atomic_json import write_json
from trade.shared.utils.env_loader import Settings
from trade.strategy.watchlist import WatchlistCurationStore, add_registration

_NOW = datetime(2026, 6, 15, 3, 0, 0, tzinfo=UTC)

# obviously-fake dummy credential-shaped strings — used ONLY to prove the snapshot never carries
# them (redaction). Not real secrets; no "secret"/"key" magic substrings that would trip the guard.
_DUMMY_ACCT = "DUMMY-ACCT-00000000"
_DUMMY_APPKEY = "DUMMY-APPKEY-00000000"
_DUMMY_APPSEC = "DUMMY-APPSEC-00000000"


# ── builders ─────────────────────────────────────────────────────────────────────
def _view(symbol: str = "005930") -> CandidateItem:
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("INTRADAY_MOMENTUM",),
        engine_family_scores=EngineFamilyScores(), allowed_playbooks=(),
        key_levels=KeyLevels(), activation_required=(), risk_flags=(), engine_votes=(),
    )


def _scenario(**over) -> ScenarioRecord:
    base = {
        "symbol": "005930",
        "playbook": "value_pullback_buy",
        "archetype": Archetype.PULLBACK,
        "entry1": 100.0,
        "entry2": 95.0,
        "stop": 90.0,
        "candidate_view": _view("005930"),
        "target": 120.0,
        "zone_lo": 99.0,
        "zone_hi": 105.0,
        "style": "DAY",
        "scan_strategy": "SCREENER_SWING_QUALITY",
        "entry_strategy": "SUPPORT_WAIT",
        "scenario_gap_reason": "no_pullback_geometry",
    }
    base.update(over)
    return ScenarioRecord(**base)


def _position(symbol: str = "005930", state: PositionState = PositionState.TP1_LOCKED) -> Position:
    return Position(
        run_id="counterfactual-20260615T0300Z-ab12", symbol=symbol, entry_price=100.0,
        initial_stop=90.0, per_share_risk=10.0, qty_initial=10, qty_open=7,
        current_stop=99.0, high_water_price=115.0, state=state, strategy_id="S01_orb",
    )


def _settings(tmp_path, *, mode: str = "shadow", **extra) -> Settings:
    values = {
        "TRADE_MODE": mode,
        "SHARED_STATE_DIR": str(tmp_path / "state"),
        "DATA_STATE_DIR": str(tmp_path / "data_state"),
        "SHARED_CANDIDATES_DIR": str(tmp_path / "candidates"),
        "DATA_OBSERVE_DIR": str(tmp_path / "observe"),
        "SCAN_MARKET": "KR",
    }
    values.update(extra)
    return Settings(values, source="test")


def _state_dir(tmp_path):
    return tmp_path / "data_state"


def _partition_state_dir(tmp_path, mode: str = "shadow"):
    run_mode = RunMode.COUNTERFACTUAL if mode == "shadow" else RunMode.LIVE
    return resolve_partition(
        run_mode, state_root=str(tmp_path / "state"), log_root=str(tmp_path / "state")
    ).state_dir


# ── 순수 섹션 빌더 ─────────────────────────────────────────────────────────────────
def test_build_positions_section_populated():
    sec = surface_export.build_positions_section([_position()])
    assert sec["error"] is None
    assert sec["blank_reason"] is None
    (row,) = sec["rows"]
    assert row["symbol"] == "005930"
    assert row["trade_id"] == "counterfactual-20260615T0300Z-ab12"
    assert row["active_sl"] == 99.0
    assert row["position_state"] == "tp1_locked"
    assert row["strategy_id"] == "S01_orb"
    assert row["tp1_done"] is True          # TP1_LOCKED → derived done
    assert row["current_price"] is None     # durable state has no live MTM (honest blank)


def test_build_positions_section_empty_is_honest_blank():
    sec = surface_export.build_positions_section([])
    assert sec["rows"] == []
    assert sec["error"] is None
    assert sec["blank_reason"] is not None   # honest-blank, not broken


def test_build_performance_section_cold():
    sec = surface_export.build_performance_section(0.0, "", 0.0, open_position_count=0)
    assert sec["realized_pnl_date"] is None
    assert sec["peak_equity_krw"] is None
    assert sec["blank_reason"] is not None
    assert sec["error"] is None


def test_build_scenarios_section_labels_and_coords():
    sec = surface_export.build_scenarios_section([_scenario()], [])
    (w,) = sec["watching"]
    assert w["scan_strategy"] == "SCREENER_SWING_QUALITY"   # 2단 라벨 1차
    assert w["entry_strategy"] == "SUPPORT_WAIT"            # 2단 라벨 2차
    assert w["entry1"] == 100.0 and w["entry2"] == 95.0 and w["stop"] == 90.0
    assert w["scenario_gap_reason"] == "no_pullback_geometry"
    assert "candidate_view" not in w                        # opaque snapshot excluded
    assert sec["error"] is None and sec["blank_reason"] is None


def test_build_candidates_section_projects_whitelist_only():
    doc = {
        "created_at_utc": "2026-06-15T00:00:00+00:00",
        "candidates": [
            {"rank": 1, "symbol": "005930", "context_score": 82.0, "opaque_extra": "DROP-ME"},
        ],
    }
    sec = surface_export.build_candidates_section(doc, "KR_PREMARKET_20260615.json")
    assert sec["count"] == 1
    (row,) = sec["top"]
    assert row == {"rank": 1, "symbol": "005930", "context_score": 82.0}
    assert "opaque_extra" not in json.dumps(sec)           # non-whitelisted field dropped


# ── 통합 조립: 모든 소스 present ─────────────────────────────────────────────────────
def test_build_surface_snapshot_all_sources(tmp_path):
    st = _settings(tmp_path)
    sdir = _state_dir(tmp_path)
    # watchlist
    wl = WatchlistCurationStore(watchlist_path(sdir))
    wl.save(add_registration({}, "005930", "manual", "owner note", on_date="2026-06-15"))
    # scenario queue
    ScenarioQueueStore(scenario_queue_path(sdir)).enqueue(_scenario(), now=_NOW)
    # positions (shadow → counterfactual partition)
    pstate = RuntimeState(
        positions={"005930": _position()}, declared_external=frozenset(),
        daily_realized_pnl_krw=1234.0, realized_pnl_date="2026-06-15", peak_equity_krw=500000.0,
    )
    RuntimeStateStore(_partition_state_dir(tmp_path)).save(pstate)
    # candidate file
    cdir = tmp_path / "candidates"
    cdir.mkdir(parents=True, exist_ok=True)
    write_json(cdir / "KR_PREMARKET_20260615.json", {
        "created_at_utc": "2026-06-15T00:00:00+00:00",
        "candidates": [{"rank": 1, "symbol": "005930", "context_score": 82.0}],
    })
    # heartbeat (fresh)
    make_heartbeat_writer(str(tmp_path / "state"), "observe", env="paper")(7, "ok")

    snap = surface_export.build_surface_snapshot(st, now=surface_export.utc_now())

    assert snap["schema_version"] == "surface_snapshot.v1"
    assert snap["watchlist"]["rows"][0]["symbol"] == "005930"
    assert snap["scenarios"]["watching"][0]["symbol"] == "005930"
    assert snap["positions"]["rows"][0]["symbol"] == "005930"
    assert snap["performance"]["daily_realized_pnl_krw"] == 1234.0
    assert snap["candidates"]["count"] == 1
    assert snap["system"]["loops"]["observe"]["alive"] is True
    assert snap["system"]["kill_switch_active"] is False
    # every section is clean (no error)
    for key in ("system", "performance", "positions", "scenarios", "watchlist", "candidates"):
        assert snap[key]["error"] is None


def test_build_surface_snapshot_all_absent_is_honest_blank(tmp_path):
    st = _settings(tmp_path)
    snap = surface_export.build_surface_snapshot(st, now=_NOW)
    # nothing produced yet → honest-blank everywhere, NO broken error
    assert snap["watchlist"]["rows"] == [] and snap["watchlist"]["error"] is None
    assert snap["watchlist"]["blank_reason"] is not None
    assert snap["scenarios"]["error"] is None and snap["scenarios"]["blank_reason"] is not None
    assert snap["positions"]["error"] is None and snap["positions"]["blank_reason"] is not None
    assert snap["candidates"]["error"] is None and snap["candidates"]["blank_reason"] is not None
    assert snap["system"]["loops"]["observe"]["alive"] is False


def test_kill_switch_surfaced(tmp_path):
    st = _settings(tmp_path)
    kill_path = (tmp_path / "state" / "kill_switch.json").resolve()
    KillSwitch(kill_path).activate("manual halt")
    snap = surface_export.build_surface_snapshot(st, now=_NOW)
    assert snap["system"]["kill_switch_active"] is True
    assert snap["system"]["kill_switch_reason"] == "manual halt"


def test_corrupt_kill_file_fails_safe_active_without_crashing(tmp_path):
    st = _settings(tmp_path)
    kill_path = (tmp_path / "state" / "kill_switch.json").resolve()
    kill_path.parent.mkdir(parents=True, exist_ok=True)
    kill_path.write_text("{corrupt kill", encoding="utf-8")
    snap = surface_export.build_surface_snapshot(st, now=_NOW)
    # damaged switch → fail-safe ACTIVE, reason unavailable, but the snapshot still builds
    assert snap["system"]["kill_switch_active"] is True
    assert snap["system"]["kill_switch_reason"] is None
    assert snap["system"]["error"] is None


# ── broken-blank: 소스 손상 → error(사문 유실 방지) ───────────────────────────────────
def test_broken_watchlist_yields_error(tmp_path):
    st = _settings(tmp_path)
    sdir = _state_dir(tmp_path)
    wp = watchlist_path(sdir)
    wp.parent.mkdir(parents=True, exist_ok=True)
    wp.write_text("{ this is not valid json", encoding="utf-8")
    snap = surface_export.build_surface_snapshot(st, now=_NOW)
    assert snap["watchlist"]["error"] is not None      # broken-blank
    assert snap["watchlist"]["blank_reason"] is None
    # other sections still export cleanly (per-section isolation)
    assert snap["scenarios"]["error"] is None


def test_broken_scenario_queue_yields_error(tmp_path):
    st = _settings(tmp_path)
    sdir = _state_dir(tmp_path)
    sp = scenario_queue_path(sdir)
    sp.parent.mkdir(parents=True, exist_ok=True)
    sp.write_text("not json at all {", encoding="utf-8")
    snap = surface_export.build_surface_snapshot(st, now=_NOW)
    assert snap["scenarios"]["error"] is not None
    assert snap["watchlist"]["error"] is None


def test_broken_runtime_state_yields_error(tmp_path):
    st = _settings(tmp_path)
    pdir = _partition_state_dir(tmp_path)
    pdir.mkdir(parents=True, exist_ok=True)
    (pdir / "runtime_state.json").write_text("<<corrupt>>", encoding="utf-8")
    snap = surface_export.build_surface_snapshot(st, now=_NOW)
    assert snap["positions"]["error"] is not None
    assert snap["performance"]["error"] is not None


def test_broken_candidate_file_yields_error(tmp_path):
    st = _settings(tmp_path)
    cdir = tmp_path / "candidates"
    cdir.mkdir(parents=True, exist_ok=True)
    (cdir / "KR_PREMARKET_20260615.json").write_text("{bad", encoding="utf-8")
    snap = surface_export.build_surface_snapshot(st, now=_NOW)
    assert snap["candidates"]["error"] is not None


# ── redaction: 계좌·키 문자열이 스냅샷에 절대 미포함 ──────────────────────────────────
def test_snapshot_carries_no_credential_dummies(tmp_path):
    st = _settings(
        tmp_path,
        KIS_ACCOUNT_NO=_DUMMY_ACCT,
        KIS_APP_KEY=_DUMMY_APPKEY,
        KIS_APP_SECRET=_DUMMY_APPSEC,
    )
    sdir = _state_dir(tmp_path)
    ScenarioQueueStore(scenario_queue_path(sdir)).enqueue(_scenario(), now=_NOW)
    RuntimeStateStore(_partition_state_dir(tmp_path)).save(
        RuntimeState(positions={"005930": _position()}, declared_external=frozenset())
    )
    snap = surface_export.build_surface_snapshot(st, now=_NOW)
    blob = json.dumps(snap, ensure_ascii=False)
    for dummy in (_DUMMY_ACCT, _DUMMY_APPKEY, _DUMMY_APPSEC):
        assert dummy not in blob


# ── atomic export round-trip ─────────────────────────────────────────────────────
def test_export_writes_readable_snapshot(tmp_path):
    st = _settings(tmp_path)
    out = surface_export.export_surface_snapshot(st, now=_NOW)
    assert out == surface_snapshot_path(str(tmp_path / "observe"))
    loaded = json.loads(out.read_text(encoding="utf-8"))
    assert loaded["schema_version"] == "surface_snapshot.v1"
    assert "system" in loaded and "positions" in loaded


def test_export_dest_override(tmp_path):
    st = _settings(tmp_path)
    dest = tmp_path / "custom" / "snap.json"
    out = surface_export.export_surface_snapshot(st, now=_NOW, dest=dest)
    assert out == dest and dest.exists()


# ── 러너 export 스레드 fail-soft ──────────────────────────────────────────────────
def test_scheduler_export_failure_is_swallowed(tmp_path, monkeypatch):
    st = _settings(tmp_path)
    scheduler = _SurfaceExportScheduler(st, stop=threading.Event())

    def _boom(_settings):
        raise ValueError("disk gone")

    monkeypatch.setattr(surface_export, "export_surface_snapshot", _boom)
    # must NOT raise — a broken export can never crash the trade tick
    scheduler._export_once()
    assert scheduler._failed_warned is True


def test_scheduler_run_stops_and_exports(tmp_path, monkeypatch):
    st = _settings(tmp_path, SURFACE_EXPORT_SEC="0.01")
    stop = threading.Event()
    scheduler = _SurfaceExportScheduler(st, stop=stop)
    calls: list[int] = []

    def _count(_settings):
        calls.append(1)

    monkeypatch.setattr(surface_export, "export_surface_snapshot", _count)
    t = threading.Thread(target=scheduler.run, daemon=True)
    t.start()
    # let it export at least once, then signal stop and join
    while not calls:
        pass
    stop.set()
    t.join(timeout=2.0)
    assert not t.is_alive()
    assert len(calls) >= 1
