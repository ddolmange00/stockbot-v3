"""Tests for surface_export — 운영표면 export 생산자 (S6-A / D4).

오프라인 완결(tmp_path 로 전역 파일 미접촉). 커버 축:
  - 순수 섹션 빌더(positions/perf/scenarios/watchlist/candidates)
  - honest-blank(소스 정상·데이터 0 → blank_reason) vs broken-blank(소스 손상 → error) 구분
  - 각 소스 유/무 조합의 통합 조립(build_surface_snapshot) + atomic export round-trip
  - redaction(계좌·키 문자열 0 — 화이트리스트 투영 구조 증명, dummy 값 사용)
  - 러너 export 스레드 fail-soft(export 실패가 tick 을 절대 차단하지 않음)
"""
from __future__ import annotations

import dataclasses
import json
import os
import threading
from datetime import UTC, datetime, timedelta
from time import monotonic as _monotonic
from zoneinfo import ZoneInfo

import pytest

from stockbot.analysis.analyze_symbol_jobs import submit_analyze_symbol
from stockbot.analysis.build_market_brief import build_market_brief
from stockbot.analysis.evaluate_scenarios_jobs import submit_scenario_evaluation
from stockbot.analysis.explain_snapshot import explain_snapshot
from stockbot.app import runner
from stockbot.app.runner import _SurfaceExportScheduler
from stockbot.app.runtime.heartbeat import make_heartbeat_writer
from stockbot.app.runtime.run_mode import RunMode, resolve_partition
from stockbot.app.runtime.runtime_manifest import RuntimeIdentity, write_runtime_running
from stockbot.learning.run_experiment import ExperimentStore, run_experiment
from stockbot.position.models import Position, PositionState
from stockbot.position.position_store import RuntimeState, RuntimeStateStore
from stockbot.risk.kill_switch import KillSwitch
from stockbot.scenario.scenario_queue import (
    Archetype,
    ScenarioQueueStore,
    ScenarioRecord,
)
from stockbot.scenario.watchlist import (
    WatchlistCurationStore,
    add_registration,
    remove_registration,
)
from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from stockbot.shared.contracts.experiment import ExperimentKind, ExperimentRequest
from stockbot.shared.contracts.instrument_evidence import CandidateEvidence
from stockbot.shared.contracts.market_brief import BriefKind
from stockbot.shared.contracts.watchlist import WatchlistRegistrationProvenance
from stockbot.shared.paths import (
    candidates_dir,
    external_position_annotations_path,
    index_history_cache_path,
    scenario_queue_path,
    surface_snapshot_path,
    watchlist_path,
)
from stockbot.shared.utils.atomic_json import write_json
from stockbot.shared.utils.env_loader import Settings
from stockbot.shared.utils.file_lock import try_lock_exclusive
from stockbot.surface import surface_export
from stockbot.surface.desk_sections import live_axes as desk_live_axes
from stockbot.surface.desk_sections import readers as desk_readers

_NOW = datetime(2026, 6, 15, 3, 0, 0, tzinfo=UTC)

# obviously-fake dummy credential-shaped strings — used ONLY to prove the snapshot never carries
# them (redaction). Not real secrets; no "secret"/"key" magic substrings that would trip the guard.
_DUMMY_ACCT = "DUMMY-ACCT-00000000"
_DUMMY_APPKEY = "DUMMY-APPKEY-00000000"
_DUMMY_APPSEC = "DUMMY-APPSEC-00000000"



def _patch_now(monkeypatch, clock) -> None:
    """``utc_now`` of the export and of the desk-section modules it re-imports (moved 2026-10-04)."""
    for module in (surface_export, desk_live_axes, desk_readers):
        monkeypatch.setattr(module, "utc_now", clock)


def test_surface_generated_at_uses_injected_snapshot_cutoff(tmp_path):
    snapshot = surface_export.build_surface_snapshot(
        _settings(tmp_path), now=_NOW, allow_network_enrichment=False
    )

    assert snapshot["generated_at_utc"] == _NOW.isoformat()


def test_surface_projects_broad_kr_market_news_with_source_time(tmp_path):
    write_json(tmp_path / "kr_market_news.json", {
        "schema": "kr_market_news.v1",
        "status": "PARTIAL",
        "generated_at_utc": "2026-08-23T00:20:00+00:00",
        "source": "Naver News Search API",
        "failed_topics": ["RATES"],
        "rows": [{
            "market": "KR", "topic": "FX", "title": "원달러 환율 변동 확대",
            "url": "https://news.example.com/fx",
            "published_at": "2026-08-23T09:15:00+09:00",
            "source": "Naver News Search",
        }],
    })

    section = surface_export._read_kr_market_news(tmp_path)

    assert section["status"] == "PARTIAL"
    assert section["generated_at_utc"] == "2026-08-23T00:20:00+00:00"
    assert section["rows"][0]["topic"] == "FX"
    assert section["rows"][0]["published_at"].endswith("+09:00")


def test_surface_projects_watchlist_news_and_separates_missing_from_broken(tmp_path):
    """관심종목별 기사 투영 — '아직 안 돌았다'와 '모르는 생산자가 썼다'를 구분해 말한다."""
    missing = surface_export._read_watchlist_news(tmp_path)
    assert missing["status"] == "EMPTY" and missing["rows"] == []
    assert missing["blank_reason"] and "error" not in missing

    write_json(tmp_path / "watchlist_news.json", {"schema": "watchlist_news.v9", "rows": []})
    broken = surface_export._read_watchlist_news(tmp_path)
    assert broken["status"] == "BROKEN" and broken["error"]

    write_json(tmp_path / "watchlist_news.json", {
        "schema": "watchlist_news.v1",
        "status": "PARTIAL",
        "generated_at_utc": "2026-08-23T00:20:00+00:00",
        "source": "Naver News Search API",
        "failed_symbols": ["000660"],
        "rows": [
            {
                "symbol": "005930", "name": "삼성전자", "market": "KR", "status": "OK",
                "fetched_at_utc": "2026-08-23T00:20:00+00:00", "error": None,
                "items": [{
                    "title": "삼성전자 실적 발표",
                    "url": "https://news.example.com/a",
                    "published_at": "2026-08-23T09:15:00+09:00",
                    "source": "Naver News Search",
                }],
            },
            {
                "symbol": "AAPL", "name": None, "market": "US",
                "status": "NOT_SUPPORTED_US_V1", "fetched_at_utc": None,
                "error": None, "items": [],
            },
        ],
    })

    section = surface_export._read_watchlist_news(tmp_path)

    assert section["status"] == "PARTIAL" and section["failed_symbols"] == ["000660"]
    assert section["generated_at_utc"] == "2026-08-23T00:20:00+00:00"
    assert section["rows"][0]["items"][0]["url"] == "https://news.example.com/a"
    assert section["rows"][0]["items"][0]["published_at"].endswith("+09:00")
    # 미장 심볼은 기사를 지어내지 않고 미지원 사유를 그대로 들고 온다.
    assert section["rows"][1]["status"] == "NOT_SUPPORTED_US_V1"
    assert section["rows"][1]["items"] == []


def test_surface_snapshot_and_dashboard_reader_carry_watchlist_news(tmp_path):
    """생산자 섹션 키가 스냅샷·판독층·봇-off 미러 세 곳에 모두 살아 있다(§3-O 소비자 배선)."""
    from stockbot.surface.dashboard.surface_reader import _SECTION_KEYS, SurfaceReader

    assert "watchlist_news" in surface_export._SURFACE_SECTION_KEYS
    assert "watchlist_news" in _SECTION_KEYS

    write_json(_state_dir(tmp_path) / "watchlist_news.json", {
        "schema": "watchlist_news.v1",
        "status": "OK",
        "generated_at_utc": "2026-08-23T00:20:00+00:00",
        "source": "Naver News Search API",
        "failed_symbols": [],
        "rows": [{
            "symbol": "005930", "name": "삼성전자", "market": "KR", "status": "OK",
            "fetched_at_utc": "2026-08-23T00:20:00+00:00", "error": None,
            "items": [{
                "title": "삼성전자 실적 발표",
                "url": "https://news.example.com/a",
                "published_at": "2026-08-23T09:15:00+09:00",
                "source": "Naver News Search",
            }],
        }],
    })
    surface_export.export_surface_snapshot(_settings(tmp_path), now=_NOW)

    read = SurfaceReader(surface_snapshot_path(tmp_path / "observe")).state()
    assert read["watchlist_news"]["rows"][0]["items"][0]["title"] == "삼성전자 실적 발표"

    offline = SurfaceReader(tmp_path / "nope.json").state()
    assert offline["watchlist_news"]["rows"] == [] and offline["watchlist_news"]["blank_reason"]


def test_surface_snapshot_has_stable_identity_and_uniform_section_envelopes(
    tmp_path, monkeypatch,
):
    monkeypatch.setattr(surface_export, "current_git_sha", lambda: "abc123")

    first = surface_export.build_surface_snapshot(
        _settings(tmp_path), now=_NOW, allow_network_enrichment=False
    )
    second = surface_export.build_surface_snapshot(
        _settings(tmp_path), now=_NOW, allow_network_enrichment=False
    )

    assert first["snapshot_id"] == second["snapshot_id"]
    assert first["snapshot_id"].startswith("surface_")
    assert first["producer_revision"] == "git:abc123"
    assert first["source_as_of"] == _NOW.isoformat()
    assert first["section_health"] == {
        name: first[name]["health"] for name in first["section_health"]
    }
    for name in (
        "system", "positions", "candidates", "company_analysis", "watchlist",
        "scenarios", "market_briefs", "market_flows", "experiments", "command_receipts",
    ):
        section = first[name]
        assert set(section) >= {
            "health", "source", "as_of", "blank_reason", "error_code"
        }


def test_broken_surface_section_keeps_healthy_siblings_and_machine_error_code(
    tmp_path, monkeypatch,
):
    monkeypatch.setattr(
        surface_export,
        "build_company_analysis_section",
        lambda _path, **_kwargs: {
            "status": "BROKEN", "count": 0, "items": [],
            "errors": [{"file": "bad.json", "error": "corrupt"}],
            "blank_reason": None,
        },
    )

    snapshot = surface_export.build_surface_snapshot(
        _settings(tmp_path), now=_NOW, allow_network_enrichment=False
    )

    assert snapshot["company_analysis"]["health"] == "BROKEN"
    assert snapshot["company_analysis"]["error_code"] == "SECTION_ERROR"
    assert snapshot["watchlist"]["health"] == "LIVE"
    assert isinstance(snapshot["watchlist"]["rows"], list)


def test_surface_projects_pending_analyze_symbol_jobs(tmp_path):
    submit_analyze_symbol(
        tmp_path,
        symbol="005930",
        fallback_name="삼성전자",
        actor="stock_desk",
        request_id="analysis-job-1",
        requested_at=_NOW.isoformat(),
    )

    section = surface_export.build_analysis_jobs_section(tmp_path)

    assert section["status"] == "OBSERVED"
    assert section["count"] == 1
    assert section["items"][0]["request_id"] == "analysis-job-1"
    assert section["items"][0]["status"] == "PENDING"


def test_surface_projects_durable_scenario_evaluation_jobs_and_isolates_damage(tmp_path):
    job = submit_scenario_evaluation(
        tmp_path,
        symbol="005930",
        actor="stock_desk",
        analysis_id="analysis-1",
        analysis_revision="analysis-rev-1",
        evidence_set_id="evidence-1",
        bar_revision="bars-1",
        requested_at=_NOW.isoformat(),
        request_id="evaluate-surface-1",
    )
    bad = tmp_path / "scenario_evaluation_jobs" / "evaluate-bad.json"
    bad.parent.mkdir(parents=True, exist_ok=True)
    bad.write_text("{not-json", encoding="utf-8")

    section = surface_export.build_scenario_evaluation_jobs_section(tmp_path)

    assert section["status"] == "PARTIAL"
    assert section["count"] == 1
    assert section["items"][0] == job.to_dict()
    assert section["errors"][0]["file"] == "evaluate-bad.json"


def test_surface_snapshot_includes_scenario_evaluation_jobs_section(tmp_path):
    submit_scenario_evaluation(
        tmp_path / "state",
        symbol="005930",
        actor="stock_desk",
        analysis_id="analysis-1",
        analysis_revision="analysis-rev-1",
        evidence_set_id="evidence-1",
        bar_revision="bars-1",
        requested_at=_NOW.isoformat(),
        request_id="evaluate-snapshot-1",
    )

    snapshot = surface_export.build_surface_snapshot(
        _settings(tmp_path), now=_NOW, allow_network_enrichment=False
    )

    assert snapshot["scenario_evaluation_jobs"]["count"] == 1
    assert snapshot["scenario_evaluation_jobs"]["health"] == "LIVE"
    assert snapshot["section_health"]["scenario_evaluation_jobs"] == "LIVE"


def test_inactive_entry_pause_does_not_export_stale_reason(tmp_path):
    pause = tmp_path / "entry_pause.json"
    write_json(pause, {"active": False, "reason": "operator:dashboard — 스모크 종료"})

    assert surface_export._pause_reason(pause) is None


def test_watchdog_health_requires_fresh_timestamp_not_stored_healthy_label(tmp_path):
    write_json(tmp_path / "runtime_watchdog.json", {
        "schema": "runtime_watchdog.v1", "attempts": [],
        "halted": False, "last_result": "healthy",
    })

    old = surface_export.build_system_section(
        tmp_path, mode="shadow", env="prod", now=_NOW,
    )["runtime"]["watchdog"]

    assert old["last_result"] == "healthy"
    assert old["status"] == "NOT_OBSERVED"
    assert old["age_seconds"] is None

    write_json(tmp_path / "runtime_watchdog.json", {
        "schema": "runtime_watchdog.v1", "attempts": [],
        "halted": False, "last_result": "healthy",
        "updated_at_utc": (_NOW - timedelta(seconds=60)).isoformat(),
    })
    fresh = surface_export.build_system_section(
        tmp_path, mode="shadow", env="prod", now=_NOW,
    )["runtime"]["watchdog"]
    assert fresh["status"] == "FRESH"
    assert fresh["age_seconds"] == 60.0


def test_order_capability_projection_is_redacted_and_mode_aware(tmp_path):
    shadow = surface_export.build_surface_snapshot(
        _settings(
            tmp_path, mode="shadow", KIS_ENV="prod", ENABLE_TRADING="true",
            CONFIRM_LIVE_TRADING="YES_I_UNDERSTAND",
        ),
        now=_NOW,
        allow_network_enrichment=False,
    )["system"]["order_capability"]
    live = surface_export.build_surface_snapshot(
        _settings(
            tmp_path, mode="live", KIS_ENV="prod", ENABLE_TRADING="true",
            CONFIRM_LIVE_TRADING="YES_I_UNDERSTAND",
        ),
        now=_NOW,
        allow_network_enrichment=False,
    )["system"]["order_capability"]
    denied = surface_export.build_surface_snapshot(
        _settings(
            tmp_path, mode="live", KIS_ENV="prod", ENABLE_TRADING="true",
            CONFIRM_LIVE_TRADING="",
        ),
        now=_NOW,
        allow_network_enrichment=False,
    )["system"]["order_capability"]

    assert shadow == {"status": "DISABLED", "reason": "SHADOW_READ_ONLY"}
    assert live == {"status": "ENABLED", "reason": "LIVE_GATES_ENABLED"}
    assert denied == {"status": "DENIED", "reason": "LIVE_CONFIRMATION_MISSING"}
    assert "account" not in str((shadow, live, denied)).lower()


# ── builders ─────────────────────────────────────────────────────────────────────
def _view(symbol: str = "005930") -> CandidateItem:
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("SWING_BREAKOUT",),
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
        "style": "SWING",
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
        current_stop=99.0, high_water_price=115.0, state=state, strategy_id="S04_swing_breakout",
    )


def _settings(tmp_path, *, mode: str = "shadow", **extra) -> Settings:
    values = {
        "TRADE_MODE": mode,
        "DATA_STATE_DIR": str(tmp_path / "state"),
        "DATA_LEDGER_DIR": str(tmp_path / "logs"),  # shadow_book(counterfactual) 소스 격리
        "DATA_OBSERVE_DIR": str(tmp_path / "observe"),
        # DK-8 신호 스코어카드가 learning 계층에 쓰므로 4번째 루트도 tmp 로 격리한다
        # (실 data/learning 오염 = SC-0 동형 결함).
        "DATA_LEARNING_DIR": str(tmp_path / "learning"),
        "SCAN_MARKET": "KR",
    }
    values.update(extra)
    return Settings(values, source="test")


def _state_dir(tmp_path):
    # D5: scenarios/watchlist read from the SAME DATA_STATE_DIR the partition/system use (unified root).
    return tmp_path / "state"


def test_surface_projects_lab_terminal_receipt_from_durable_ledger(tmp_path):
    candidate = tmp_path / "lab-candidate.json"
    write_json(candidate, {
        "schema_version": "candidate.v1", "trading_date": "2026-06-15",
        "market": "KR", "scan_mode": "PREMARKET",
        "created_at_utc": "2026-06-14T23:30:00+00:00",
        "expires_at": "2026-06-15T06:30:00+00:00",
        "data_quality": {"status": "OK", "provider": "fixture", "stale_symbols": []},
        "candidates": [],
    })
    request = ExperimentRequest.new(
        kind=ExperimentKind.MANAGE_REPLAY,
        pit_cutoff="2026-06-15T03:00:00+00:00",
        strategy_manifest={"revision": "strategy.rev1"},
        scenario_manifest={"revision": "scenario.rev1"},
        manage_manifest={"revision": "manage.rev1", "params": {}},
        dataset_paths=[candidate], parameters={"forward_days": 20},
        requested_at_utc="2026-06-15T03:00:00+00:00",
    )
    run_experiment(
        _state_dir(tmp_path), request,
        executor=lambda _request: {"n_campaigns": 4, "mean_net_r": 0.2},
        now_utc="2026-06-15T03:01:00+00:00",
    )

    section = surface_export.build_surface_snapshot(_settings(tmp_path), now=_NOW)["experiments"]

    assert section["status"] == "OBSERVED"
    assert section["items"][0]["experiment_id"] == request.experiment_id
    assert section["items"][0]["status"] == "COMPLETED"
    assert section["items"][0]["result"]["n_campaigns"] == 4
    assert ExperimentStore(_state_dir(tmp_path)).receipt(request.experiment_id) is not None


def test_surface_projects_trade_inert_explanation_receipt(tmp_path):
    explain_snapshot(
        _state_dir(tmp_path),
        {"generated_at_utc": "2026-06-15T03:00:00+00:00", "candidates": {"count": 0}},
        requested_by="desk", model="none", now_utc="2026-06-15T03:01:00+00:00",
    )

    section = surface_export.build_surface_snapshot(_settings(tmp_path), now=_NOW)["explanations"]

    assert section["status"] == "OBSERVED"
    assert section["items"][0]["status"] == "FALLBACK"
    assert section["items"][0]["trade_inert"] is True


def _partition_state_dir(tmp_path, mode: str = "shadow"):
    run_mode = RunMode.COUNTERFACTUAL if mode == "shadow" else RunMode.LIVE
    return resolve_partition(
        run_mode, state_root=str(tmp_path / "state"), log_root=str(tmp_path / "state")
    ).state_dir


def _shadow_book_path(tmp_path):
    """shadow(counterfactual) book 영속 파일 경로 — surface_export 가 읽는 곳과 동일(log_root 파티션)."""
    return (
        resolve_partition(
            RunMode.COUNTERFACTUAL, state_root=str(tmp_path / "logs"), log_root=str(tmp_path / "logs")
        ).log_dir
        / surface_export.SHADOW_BOOK_FILENAME
    )


def _write_shadow_book(tmp_path, *, positions=None, equity=None, capital_halt_episodes=None):
    """최소 shadow_book.json 페이로드 작성(shadow_lifecycle._persist 스키마의 읽기용 부분집합).

    **회계 계열은 반드시 ``equity`` 하위에 둔다** — 프로덕션 ``_persist`` 배치가 그렇다. 예전에
    이 헬퍼가 ``capital_halt_episodes`` 를 최상위에 써서, 최상위를 읽던 요약기와 짝이 맞아
    테스트는 통과하는데 실런타임에선 항상 count 0 이던 2단계 거짓통과가 있었다(2026-07-20).
    배치 자체는 아래 ``test_capital_halt_placement_matches_persist`` 가 실 _persist 산출물로 잠근다.
    """
    path = _shadow_book_path(tmp_path)
    path.parent.mkdir(parents=True, exist_ok=True)
    eq = dict(equity or {})
    if capital_halt_episodes is not None:
        eq["capital_halt_episodes"] = capital_halt_episodes
    book = {"version": 2, "positions": positions or {}, "equity": eq}
    write_json(path, book)
    return path


def _mark(price, *, at=None, age_minutes=None, stale=False):
    """W6-S1 마크 레코드({price,asof,age_minutes,stale}) — _read_marks 산출 형상 미러(테스트 주입용)."""
    return {"price": price, "asof": at, "age_minutes": age_minutes, "stale": stale}


def _shadow_pos_record(symbol="005930", *, state="tp1_locked", last_seen=105.0):
    return {
        "position": {
            "run_id": "counterfactual-20260615T0300Z-ab12",
            "symbol": symbol,
            "entry_price": 100.0,
            "initial_stop": 90.0,
            "per_share_risk": 10.0,
            "qty_initial": 10,
            "qty_open": 7,
            "current_stop": 99.0,
            "high_water_price": 115.0,
            "state": state,
            "strategy_id": "S04_swing_breakout",
        },
        "trade_id": "counterfactual-20260615T0300Z-ab12",
        "entry_decision_ts": "2026-06-15T03:00:00+00:00",
        "last_seen_price": last_seen,
    }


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
    assert row["strategy_id"] == "S04_swing_breakout"
    assert row["tp1_done"] is True          # TP1_LOCKED → derived done
    assert row["current_price"] is None     # durable state has no live MTM (honest blank)


def test_position_surface_exposes_exact_originating_scenario_without_symbol_join():
    pos = dataclasses.replace(
        _position(), originating_scenario_id="scenario-1",
        originating_scenario_revision="scenario.rev1",
        bar_revision="bars_aaaaaaaaaaaaaaaaaaaaaaaa",
    )
    row = surface_export.build_positions_section([pos])["rows"][0]

    assert row["originating_scenario_id"] == "scenario-1"
    assert row["originating_scenario_revision"] == "scenario.rev1"
    assert row["bar_revision"] == "bars_aaaaaaaaaaaaaaaaaaaaaaaa"
    assert row["actual_avg_entry"] == 100.0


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
    # ST6: template_id는 candidate_view.scenario_template_id 투영(없으면 None 정직)
    assert "scenario_template_id" in w
    assert w["scenario_template_id"] is None
    assert sec["error"] is None and sec["blank_reason"] is None


def test_build_scenarios_section_current_price_from_marks():
    # marks 맵에 있는 심볼 → current_price 주입 + 마크 시각(asof/age/stale) 동반, 없으면 None(정직한 blank).
    sec = surface_export.build_scenarios_section(
        [_scenario(symbol="005930", candidate_view=_view("005930"))], [],
        {"005930": _mark(101.5, at="2026-06-15T02:58:00+00:00", age_minutes=2.0, stale=False)},
    )
    w = sec["watching"][0]
    assert w["current_price"] == 101.5
    assert w["current_price_asof"] == "2026-06-15T02:58:00+00:00"
    assert w["current_price_age_min"] == 2.0
    assert w["current_price_stale"] is False
    # marks 부재 심볼 → current_price/시각 전부 None(라이브 위장 없음)
    sec2 = surface_export.build_scenarios_section([_scenario()], [], {})
    w2 = sec2["watching"][0]
    assert w2["current_price"] is None
    assert w2["current_price_asof"] is None
    assert w2["current_price_age_min"] is None
    assert w2["current_price_stale"] is None


def test_scenario_surface_exposes_reason_and_current_entry_distance():
    view = dataclasses.replace(
        _view("005930"),
        capture_price=80.0,
        atr_at_scan=5.0,
        thesis_text="추세는 유효하지만 지지 확인을 기다림",
        activation_required=("support_hold",),
    )
    sec = surface_export.build_scenarios_section(
        [
            _scenario(
                candidate_view=view,
                expires_at=(_NOW + timedelta(hours=2)).isoformat(),
                trading_date="2026-06-15",
                scan_profile="close",
            )
        ],
        [],
        {"005930": _mark(95.0, stale=False)},
        now=_NOW,
    )

    row = sec["watching"][0]
    assert row["candidate_rank"] == 1
    assert row["candidate_context_score"] == 80.0
    assert row["capture_price"] == 80.0
    assert row["entry_distance_pct"] == pytest.approx(5.263, abs=1e-3)
    assert row["capture_entry_distance_pct"] == 25.0
    assert row["entry_distance_atr"] == 1.0
    assert row["thesis_text"] == "추세는 유효하지만 지지 확인을 기다림"
    assert row["activation_required"] == ["support_hold"]
    assert row["trading_date"] == "2026-06-15"
    assert row["lifecycle_status"] == "ACTIVE"


def test_close_review_profile_is_analysis_only_regardless_of_case():
    sec = surface_export.build_scenarios_section(
        [_scenario(scan_profile="close_review")], []
    )

    row = sec["watching"][0]
    assert row["execution_eligible"] is False
    assert "재검증" in row["execution_ineligible_reason"]


def test_scenario_surface_hides_expired_and_below_stop_but_keeps_stale_mark_unknown():
    future = (_NOW + timedelta(hours=2)).isoformat()
    expired = _scenario(
        symbol="005930", candidate_view=_view("005930"),
        expires_at=(_NOW - timedelta(seconds=1)).isoformat(),
    )
    rebuild = _scenario(
        symbol="000660", candidate_view=_view("000660"), expires_at=future,
    )
    unknown = _scenario(
        symbol="035420", candidate_view=_view("035420"), expires_at=future,
    )

    sec = surface_export.build_scenarios_section(
        [expired, rebuild, unknown],
        [],
        {
            "000660": _mark(89.0, stale=False),
            "035420": _mark(80.0, stale=True),
        },
        now=_NOW,
    )

    assert [row["symbol"] for row in sec["watching"]] == ["035420"]
    assert sec["watching"][0]["lifecycle_status"] == "FRESHNESS_UNKNOWN"
    assert {row["symbol"]: row["lifecycle_status"] for row in sec["inactive"]} == {
        "005930": "EXPIRED",
        "000660": "REBUILD_REQUIRED",
    }
    assert sec["inactive_count"] == 2


# ── R2: 계획 stop(시나리오) vs 실행 stop(active_sl) 대조 조인 ─────────────────────────
def test_annotate_position_plan_stops_join_and_divergence():
    # 포지션 active_sl=99, 소속 시나리오(entered) 계획 stop=90 → 괴리 = (99-90)/90*100 = +10% (>임계 → divergent).
    pos = dataclasses.replace(
        _position(), originating_scenario_id="scenario-1",
        originating_scenario_revision="scenario.rev1", bar_revision="bars.rev1",
    )
    pos_sec = surface_export.build_positions_section([pos])
    scen_sec = surface_export.build_scenarios_section([], [_scenario(
        scenario_id="scenario-1", scenario_revision="scenario.rev1", stop=90.0,
    )])
    surface_export.annotate_position_plan_stops(pos_sec, scen_sec)
    (row,) = pos_sec["rows"]
    assert row["plan_stop"] == 90.0
    assert row["plan_stop_divergence_pct"] == pytest.approx(10.0)
    assert row["plan_stop_divergent"] is True


def test_annotate_position_plan_stops_uses_exact_revision_not_same_symbol_sibling():
    pos = dataclasses.replace(
        _position(), originating_scenario_id="scenario-own",
        originating_scenario_revision="scenario.rev-own", bar_revision="bars.rev-own",
    )
    pos_sec = surface_export.build_positions_section([pos])
    scen_sec = surface_export.build_scenarios_section(
        [_scenario(scenario_id="scenario-sibling", scenario_revision="scenario.rev-sibling",
                   stop=80.0)],
        [_scenario(scenario_id="scenario-own", scenario_revision="scenario.rev-own", stop=90.0)],
    )
    surface_export.annotate_position_plan_stops(pos_sec, scen_sec)
    assert pos_sec["rows"][0]["plan_stop"] == 90.0


def test_annotate_position_plan_stops_within_threshold_not_divergent():
    # active_sl=90.5, plan_stop=90 → +0.56% (< 임계 1.0%) → 강조 안 함(정상 트레일).
    pos = dataclasses.replace(
        _position(), current_stop=90.5, originating_scenario_id="scenario-1",
        originating_scenario_revision="scenario.rev1", bar_revision="bars.rev1",
    )
    pos_sec = surface_export.build_positions_section([pos])
    scen_sec = surface_export.build_scenarios_section([], [_scenario(
        scenario_id="scenario-1", scenario_revision="scenario.rev1", stop=90.0,
    )])
    surface_export.annotate_position_plan_stops(pos_sec, scen_sec)
    row = pos_sec["rows"][0]
    assert row["plan_stop_divergence_pct"] == pytest.approx((90.5 - 90.0) / 90.0 * 100.0)
    assert row["plan_stop_divergent"] is False


def test_annotate_position_plan_stops_no_match_is_honest_blank():
    pos = dataclasses.replace(
        _position(symbol="005930"), originating_scenario_id="scenario-own",
        originating_scenario_revision="scenario.rev-own", bar_revision="bars.rev-own",
    )
    pos_sec = surface_export.build_positions_section([pos])
    scen_sec = surface_export.build_scenarios_section([], [_scenario(
        symbol="005930", scenario_id="scenario-sibling",
        scenario_revision="scenario.rev-sibling", stop=90.0,
    )])
    surface_export.annotate_position_plan_stops(pos_sec, scen_sec)
    row = pos_sec["rows"][0]
    assert row["plan_stop"] is None
    assert row["plan_stop_divergence_pct"] is None
    assert row["plan_stop_divergent"] is False


def test_annotate_position_plan_stops_empty_rows_noop():
    pos_sec = surface_export.build_positions_section([])  # honest-blank rows=[]
    scen_sec = surface_export.build_scenarios_section([], [_scenario(stop=90.0)])
    # broken/blank 섹션에도 raise 없이 no-op.
    surface_export.annotate_position_plan_stops(pos_sec, scen_sec)
    assert pos_sec["rows"] == []


def test_position_lanes_keep_bot_and_manual_external_separate():
    section = surface_export.build_position_lanes(
        [{"symbol": "005930", "trade_id": "bot-1"}],
        manual_external=[{"symbol": "005930", "trade_id": "manual-1"}],
        manual_status="NOT_WIRED",
    )

    assert section["BOT_SHADOW"]["items"][0]["trade_id"] == "bot-1"
    assert section["MANUAL_EXTERNAL"]["items"][0]["trade_id"] == "manual-1"
    assert section["MANUAL_EXTERNAL"]["status"] == "NOT_WIRED"


def test_external_broker_snapshot_projects_manual_detail_without_scenario_invention(tmp_path):
    snapshot_path = tmp_path / "external_broker_snapshot.json"
    write_json(snapshot_path, {
        "schema_version": "external_broker_snapshot.v1",
        "snapshot_id": "external_snapshot_0123456789abcdef01234567",
        "broker": "TOSS",
        "account_id": "toss_acct_0123456789abcdef01234567",
        "observed_at": "2026-07-30T09:20:58+09:00",
        "status": "LIVE",
        "positions": [{
            "position_id": "external_pos_0123456789abcdef01234567",
            "symbol": "005930",
            "name": "삼성전자",
            "market": "KR",
            "currency": "KRW",
            "quantity": "10.00000000000000000001",
            "current_price": "72000.20",
            "actual_avg_entry": "65000.10",
            "market_value": {
                "purchase_amount": "650001", "amount": "720002",
                "amount_after_cost": "719900.3",
            },
            "profit_loss": {
                "amount": "70001", "amount_after_cost": "69899.3",
                "rate": "0.1077", "rate_after_cost": "0.1075",
            },
            "daily_profit_loss": {"amount": "1000.01", "rate": "0.0141"},
            "cost": {"commission": "101.7", "tax": None},
            "ownership": "MANUAL_EXTERNAL",
            "execution_authority": "ADVISORY_ONLY",
        }],
    })

    lane = surface_export.build_external_positions_lane(
        snapshot_path,
        now=datetime(2026, 7, 30, 0, 22, tzinfo=UTC),
        stale_after_seconds=300,
    )

    assert lane["status"] == "LIVE"
    assert lane["source_snapshot_id"] == "external_snapshot_0123456789abcdef01234567"
    (row,) = lane["items"]
    assert row["ownership"] == "MANUAL_EXTERNAL"
    assert row["execution_authority"] == "ADVISORY_ONLY"
    assert row["current_price"] == "72000.20"
    assert row["actual_avg_entry"] == "65000.10"
    assert row["_position_detail"]["originating_scenario_status"] == "UNATTRIBUTED"
    assert row["_position_detail"]["planned_entry_band"] is None
    assert row["_position_detail"]["current_stop"] is None
    assert row["_position_detail"]["target_policy"] is None
    assert row["_position_detail"]["costs"]["commission"] == "101.7"

    surface_export.attach_external_position_reviews(
        lane, state_dir=tmp_path / "state", observe_dir=tmp_path / "observe"
    )
    assert row["_position_review"]["decision"] == "REVIEW"
    assert row["_position_review"]["reason_codes"] == ["INSTRUMENT_EVIDENCE_MISSING"]
    assert row["_position_detail"]["operator_stop"] is None

    annotation_path = external_position_annotations_path(tmp_path / "state")
    write_json(annotation_path, {
        "schema_version": "external_position_annotations.v1",
        "records": {},
        "history": [{"request_id": "broken"}],
    })
    surface_export.attach_external_position_reviews(
        lane, state_dir=tmp_path / "state", observe_dir=tmp_path / "observe"
    )

    assert lane["annotation_status"] == "BROKEN"
    assert lane["annotation_error"] == "annotation store unreadable: ValueError"
    assert row["_position_review"]["reason_codes"] == ["ANNOTATION_STORE_BROKEN"]
    assert row["_position_review"]["stale_gate"] == "BLOCKED"
    assert row["_position_detail"]["thesis_status"] == "BROKEN"
    assert row["_position_detail"]["management_alternatives_status"] == "BLOCKED"


def test_external_broker_snapshot_becomes_stale_and_damage_is_broken(tmp_path):
    missing = surface_export.build_external_positions_lane(
        tmp_path / "missing.json", now=datetime(2026, 7, 30, tzinfo=UTC)
    )
    assert missing["status"] == "NOT_WIRED"

    damaged_path = tmp_path / "damaged.json"
    damaged_path.write_text("{", encoding="utf-8")
    damaged = surface_export.build_external_positions_lane(
        damaged_path, now=datetime(2026, 7, 30, tzinfo=UTC)
    )
    assert damaged["status"] == "BROKEN"
    assert damaged["items"] == []

    stale_path = tmp_path / "stale.json"
    write_json(stale_path, {
        "schema_version": "external_broker_snapshot.v1",
        "snapshot_id": "external_snapshot_old",
        "broker": "TOSS",
        "account_id": "toss_acct_old",
        "observed_at": "2026-07-29T00:00:00+00:00",
        "status": "LIVE",
        "positions": [],
    })
    stale = surface_export.build_external_positions_lane(
        stale_path, now=datetime(2026, 7, 30, tzinfo=UTC), stale_after_seconds=300
    )
    assert stale["status"] == "STALE"
    assert stale["items"] == []


def test_attach_position_details_uses_only_exact_originating_scenario_revision():
    from tests.unit.test_auto_detail import _request

    own = _request()
    sibling = dataclasses.replace(
        own, request_id="evaluation-2", scenario_id="scenario-2",
        scenario_revision="scenario.rev2", stop=80.0, target=130.0,
    )
    pos = dataclasses.replace(
        _position(), originating_scenario_id="scenario-1",
        originating_scenario_revision="scenario.rev1", bar_revision="bars.rev1",
    )
    section = surface_export.build_positions_section([pos])

    surface_export.attach_position_details(
        section, evaluation_requests=[sibling, own], trade_events=(), malformed_event_total=0,
    )

    row = section["rows"][0]
    detail = row["_position_detail"]
    assert detail["originating_scenario"]["scenario_id"] == "scenario-1"
    assert detail["originating_scenario"]["planned_stop"] == 90.0
    assert detail["planned_entry_band"] == [99.0, 100.0]
    assert detail["actual_avg_entry"] == 100.0
    assert detail["current_stop"] == 99.0
    assert detail["cost_status"] == "UNSUPPORTED"
    assert row["_trade_timeline"]["status"] == "MISSING"
    assert section["lanes"]["BOT_SHADOW"]["items"][0]["_position_detail"] == detail


def test_live_position_movie_joins_journal_entry_order_not_runner_run_id():
    from stockbot.shared.contracts.trade_journal import TradeEvent, TradeEventType

    pos = dataclasses.replace(_position(), journal_trade_id="entry-order-1")
    section = surface_export.build_positions_section([pos])
    event = TradeEvent(
        event_id="entry-snapshot-1", event_type=TradeEventType.ENTRY_SNAPSHOT,
        trade_id="entry-order-1", ts="2026-07-30T00:00:00+00:00", payload={},
    )

    surface_export.attach_position_details(
        section, evaluation_requests=(), trade_events=(event,), malformed_event_total=0,
    )

    movie = section["rows"][0]["_trade_timeline"]
    assert movie["trade_id"] == "entry-order-1"
    assert movie["status"] == "OPEN"
    # RD-8.10: 원본 event 배열은 표면에 싣지 않는다(소비자 0·durable 원장 보존). 무결성 요약만 남는다.
    assert "events" not in movie
    assert movie["events_projection"] == "OMITTED_NO_SURFACE_CONSUMER"
    assert movie["integrity"]["event_total"] == 1
    assert movie["missing_event_types"] == [] and movie["integrity_warnings"] == [
        "FILL_OR_PARTIAL_FILL"
    ]


def test_position_lanes_do_not_duplicate_the_trade_timeline():
    """RD-8.10: lanes 는 rows 사본이므로 무거운 timeline 을 한 번만 싣는다(스냅샷 2배 비대 제거)."""
    from stockbot.shared.contracts.trade_journal import TradeEvent, TradeEventType

    pos = dataclasses.replace(_position(), journal_trade_id="entry-order-1")
    section = surface_export.build_positions_section([pos])
    event = TradeEvent(
        event_id="entry-snapshot-1", event_type=TradeEventType.ENTRY_SNAPSHOT,
        trade_id="entry-order-1", ts="2026-07-30T00:00:00+00:00", payload={},
    )

    surface_export.attach_position_details(
        section, evaluation_requests=(), trade_events=(event,), malformed_event_total=0,
    )

    lane_item = section["lanes"]["BOT_SHADOW"]["items"][0]
    assert "_trade_timeline" in section["rows"][0]
    assert "_trade_timeline" not in lane_item
    # 나머지 계약은 그대로(소유권 라벨·상세 투영은 lane 에도 있다).
    assert lane_item["ownership"] == "BOT_SHADOW"
    assert lane_item["execution_authority"] == "SHADOW_ONLY"
    assert lane_item["_position_detail"] == section["rows"][0]["_position_detail"]


def test_build_watchlist_section_price_context(tmp_path):
    from stockbot.scenario.watchlist import WatchlistRecord
    records = {
        "005930": WatchlistRecord(
            symbol="005930", registered_at="2026-07-16", registration_source="auto",
            registration_reason="screener", last_seen="2026-07-16", active=True,
            capture_price=100.0,
        ),
        "000660": WatchlistRecord(  # capture 없음(구 레코드 소급 불가) → observed/change blank
            symbol="000660", registered_at="2026-07-16", registration_source="auto",
            registration_reason="screener", last_seen="2026-07-16", active=True,
        ),
    }
    sec = surface_export.build_watchlist_section(
        records, {"005930": _mark(110.0, at="2026-07-16T05:00:00+00:00", age_minutes=1.0, stale=False)}
    )
    by = {r["symbol"]: r for r in sec["rows"]}
    assert by["005930"]["observed_price"] == 100.0
    assert by["005930"]["current_price"] == 110.0
    assert by["005930"]["change_pct"] == 10.0            # (110-100)/100*100
    assert by["005930"]["current_price_asof"] == "2026-07-16T05:00:00+00:00"
    assert by["005930"]["current_price_stale"] is False
    assert by["000660"]["observed_price"] is None        # 소급 불가
    assert by["000660"]["current_price"] is None         # marks 부재
    assert by["000660"]["change_pct"] is None            # 둘 중 하나라도 None → blank
    assert by["000660"]["current_price_asof"] is None    # 마크 부재 → 시각도 blank
    assert by["000660"]["current_price_stale"] is None


def test_build_watchlist_section_projects_exact_registration_and_removal_facts():
    provenance = WatchlistRegistrationProvenance(
        source_context="AUTO_SCAN",
        symbol="005930",
        market="KR",
        candidate_id="candidate-1",
        scan_run_id="scan-1",
        bar_revision="bar-1",
    )
    records = add_registration(
        {}, "005930", "auto", "screener:breakout",
        on_date="2026-07-29", capture_price=100.0,
        scan_strategy="BREAKOUT", registration_provenance=provenance,
    )
    records = remove_registration(
        records, "005930", "stale:5_calendar_days", on_date="2026-07-30"
    )

    section = surface_export.build_watchlist_section(records)

    assert section["rows"] == []
    assert section["transition_events"] == [
        {
            "event_id": "watchlist:005930:REGISTERED:2026-07-29",
            "event_type": "REGISTERED",
            "symbol": "005930",
            "to_state": "ACTIVE",
            "effective_date": "2026-07-29",
            "reason": "screener:breakout",
            "registration_source": "auto",
            "scan_strategy": "BREAKOUT",
            "registration_provenance": provenance.to_dict(),
        },
        {
            "event_id": "watchlist:005930:REMOVED:2026-07-30",
            "event_type": "REMOVED",
            "symbol": "005930",
            "to_state": "INACTIVE",
            "effective_date": "2026-07-30",
            "reason": "stale:5_calendar_days",
            "registration_source": "auto",
            "scan_strategy": "BREAKOUT",
            "registration_provenance": provenance.to_dict(),
        },
    ]
    assert all("current_price" not in event for event in section["transition_events"])


def test_surface_snapshot_exports_watchlist_transitions_from_durable_store(tmp_path):
    settings = _settings(tmp_path)
    store = WatchlistCurationStore(watchlist_path(tmp_path / "state"))
    records = add_registration(
        {}, "005930", "manual", "operator_review", on_date="2026-06-14"
    )
    records = remove_registration(
        records, "005930", "stale:5_calendar_days", on_date="2026-06-15"
    )
    store.save(records)

    snapshot = surface_export.build_surface_snapshot(
        settings, now=_NOW, allow_network_enrichment=False
    )

    assert snapshot["watchlist_transition_events"] == (
        snapshot["watchlist"]["transition_events"]
    )
    brief = build_market_brief(
        snapshot, kind=BriefKind.POSTMARKET, session_date="2026-06-15", sequence=1,
        previous_brief_id=None, supersedes_brief_id=None,
    )
    results = next(section for section in brief.sections if section.name == "watchlist_results")
    assert [event["event_type"] for event in snapshot["watchlist_transition_events"]] == [
        "REGISTERED", "REMOVED"
    ]
    assert results.facts[0].value[0]["event_type"] == "REMOVED"
    assert results.facts[0].value[0]["reason"] == "stale:5_calendar_days"


def test_build_watchlist_section_eod_fallback(tmp_path):
    """감시 품질 슬라이스(2026-07-19): 라이브 마크 부재 시 워치 EOD 종가 폴백 + price_basis 정직 표기."""
    from stockbot.scenario.watchlist import WatchlistRecord
    def rec(sym, cap=None):
        return WatchlistRecord(
            symbol=sym, registered_at="2026-07-16", registration_source="auto",
            registration_reason="screener", last_seen="2026-07-16", active=True,
            capture_price=cap,
        )
    records = {"005930": rec("005930", cap=100.0), "000660": rec("000660", cap=200.0),
               "035720": rec("035720")}
    live = {"005930": _mark(110.0, at="2026-07-16T05:00:00+00:00", age_minutes=1.0, stale=False)}
    eod = {
        "005930": {"close": 999.0, "trading_date": "2026-07-16"},  # 라이브 있음 → EOD 무시
        "000660": {"close": 190.0, "trading_date": "2026-07-16"},  # 라이브 없음 → EOD 폴백
        "035720": {"close": -1.0, "trading_date": "2026-07-16"},   # 비양수 → 정직 blank
    }
    sec = surface_export.build_watchlist_section(records, live, eod_marks=eod)
    by = {r["symbol"]: r for r in sec["rows"]}
    # 라이브 우선 — EOD 로 덮지 않음.
    assert by["005930"]["current_price"] == 110.0
    assert by["005930"]["price_basis"] == "live"
    # EOD 폴백 — basis·asof(거래일) 정직 표기 + 등락률 계산.
    assert by["000660"]["current_price"] == 190.0
    assert by["000660"]["price_basis"] == "eod_close"
    assert by["000660"]["current_price_asof"] == "2026-07-16"
    assert by["000660"]["change_pct"] == -5.0            # (190-200)/200*100
    assert by["000660"]["current_price_stale"] is None   # EOD 는 live-stale 축 미적용
    # 결손 EOD(비양수) → 날조 없이 blank.
    assert by["035720"]["current_price"] is None
    assert by["035720"]["price_basis"] is None
    # eod_marks 미주입(구 호출) = 기존 거동 그대로.
    sec2 = surface_export.build_watchlist_section(records, live)
    assert {r["symbol"]: r for r in sec2["rows"]}["000660"]["current_price"] is None


def test_change_pct_guards():
    assert surface_export._change_pct(110.0, 100.0) == 10.0
    assert surface_export._change_pct(90.0, 100.0) == -10.0
    assert surface_export._change_pct(None, 100.0) is None
    assert surface_export._change_pct(100.0, None) is None
    assert surface_export._change_pct(100.0, 0.0) is None       # div-by-zero 가드
    assert surface_export._change_pct(float("nan"), 100.0) is None


def test_read_marks_parses_and_filters(tmp_path):
    from stockbot.shared.paths import marks_path
    now = datetime(2026, 6, 15, 3, 0, 0, tzinfo=UTC)
    write_json(marks_path(tmp_path), {"version": 1, "marks": {
        "005930": {"price": 101.5, "at": "2026-06-15T02:58:00+00:00"},  # 2분 전 → fresh
        "000660": {"price": -5.0},        # 비양수 → 제외
        "035720": {"price": "bad"},       # 비수치 → 제외
        "051910": {"price": 200.0, "at": "2026-06-15T02:40:00+00:00"},  # 20분 전 → stale
        "068270": {"price": 300.0},       # at 부재 → asof/age None·stale False(위장 없음)
    }})
    out = surface_export._read_marks(tmp_path, now)
    assert set(out) == {"005930", "051910", "068270"}
    assert out["005930"]["price"] == 101.5
    assert out["005930"]["asof"] == "2026-06-15T02:58:00+00:00"
    assert out["005930"]["age_minutes"] == 2.0
    assert out["005930"]["stale"] is False
    assert out["051910"]["age_minutes"] == 20.0 and out["051910"]["stale"] is True   # >5분
    assert out["068270"]["asof"] is None and out["068270"]["age_minutes"] is None
    assert out["068270"]["stale"] is False   # 시각 미상 → stale 단언 안 함(honest)
    # 부재 → {}
    assert surface_export._read_marks(tmp_path / "nope", now) == {}


def test_read_current_marks_uses_newest_valid_kr_quote_and_runtime_wins_ties(tmp_path):
    from stockbot.shared.paths import marks_path, quote_poll_path

    now = datetime(2026, 8, 6, 3, 0, tzinfo=UTC)
    write_json(marks_path(tmp_path), {"version": 1, "marks": {
        "005930": {"price": 100.0, "at": "2026-08-06T02:55:00+00:00"},
        "000660": {"price": 200.0, "at": "2026-08-06T02:59:00+00:00"},
        "035720": {"price": 50.0, "at": "2026-08-06T02:58:00+00:00"},
    }})
    write_json(quote_poll_path(tmp_path), {
        "schema_version": "quote_poll.v1",
        "quotes": {
            # newer quote replaces the runtime mark
            "KR_005930": {
                "symbol": "005930", "market": "KR", "price": 110.0,
                "change_pct": 1.0, "asof_utc": "2026-08-06T02:58:00+00:00",
                "poll_source": "WATCHLIST",
            },
            # older quote must not replace a newer runtime mark
            "KR_000660": {
                "symbol": "000660", "market": "KR", "price": 190.0,
                "change_pct": 1.0, "asof_utc": "2026-08-06T02:57:00+00:00",
                "poll_source": "WATCHLIST",
            },
            # exact tie belongs to the runtime writer
            "KR_035720": {
                "symbol": "035720", "market": "KR", "price": 55.0,
                "change_pct": 1.0, "asof_utc": "2026-08-06T02:58:00+00:00",
                "poll_source": "WATCHLIST",
            },
        },
    })

    out = surface_export._read_current_marks(tmp_path, now)

    assert out["005930"]["price"] == 110.0
    assert out["005930"]["source"] == "quote_poll"
    assert out["000660"]["price"] == 200.0
    assert out["000660"]["source"] == "runtime_marks"
    assert out["035720"]["price"] == 50.0
    assert out["035720"]["source"] == "runtime_marks"


def test_sector_flow_missing_is_pending_not_live(tmp_path):
    now = datetime(2026, 8, 6, 3, 0, tzinfo=UTC)
    section = surface_export._read_sector_flow(tmp_path, now)
    assert section["status"] == "PENDING"
    assert surface_export._section_health(section)[0] == "PENDING"


def test_sector_flow_contract_rejects_wrong_schema_and_marks_partial_coverage(tmp_path):
    from stockbot.shared.paths import sector_flow_snapshot_path

    now = datetime(2026, 8, 6, 3, 0, tzinfo=UTC)
    path = sector_flow_snapshot_path(tmp_path, market="KR")
    write_json(path, {"schema_version": "wrong", "sectors": []})
    broken = surface_export._read_sector_flow(tmp_path, now)
    assert broken["error"] and broken["status"] == "BROKEN"

    write_json(path, {
        "schema_version": "sector_flow.v1", "market": "KR",
        "data_date": "2026-08-05", "asof": "2026-08-05T18:00:00+09:00",
        "source_unit": "KIS_TR_PBMN", "universe_count": 2, "covered_count": 1,
        "sectors": [{
            "sector": "전기전자", "sector_code": "013", "foreign_net": 100.0,
            "institution_net": 50.0, "total_net": 150.0,
            "symbol_count": 2, "covered_count": 1, "coverage": 0.5,
        }],
    })
    partial = surface_export._read_sector_flow(tmp_path, now)
    assert partial["status"] == "PARTIAL"
    assert surface_export._section_health(partial)[0] == "PARTIAL"


def test_source_date_mismatch_is_not_read_as_live_observation():
    """가격일 ≠ 수급일로 결합을 거부한 축이 "정상 관측 중"으로 읽히면 안 된다."""
    from stockbot.analysis.market_flow_analysis import build_market_flow_analysis

    section = build_market_flow_analysis(
        {"ref_date": "2026-08-21", "sectors": [{"sector": "전기전자", "return_pct": 1.0}]},
        {"data_date": "2026-08-20", "sectors": [{"sector": "전기전자", "total_net": 100.0}]},
    )
    assert section["status"] == "SOURCE_DATE_MISMATCH"
    assert surface_export._section_health(section) == (
        "PARTIAL", "SECTION_SOURCE_DATE_MISMATCH",
    )


def test_every_unavailable_reason_suffix_reads_as_unsupported():
    """UNAVAILABLE 사유는 계속 늘어난다 — 열거를 놓친 새 사유가 LIVE 로 떨어지면 안 된다."""
    for status in (
        "UNAVAILABLE",
        "UNAVAILABLE_NO_APPROVED_MODEL",
        "UNAVAILABLE_INSUFFICIENT_INPUTS",
        "UNAVAILABLE_NO_CREDENTIALS",
    ):
        assert surface_export._section_health({"status": status}) == (
            "UNSUPPORTED", "SECTION_UNSUPPORTED",
        ), status


def test_build_scenarios_section_template_id_from_candidate_view():
    view = CandidateItem(
        symbol="005930", rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(), allowed_playbooks=(),
        key_levels=KeyLevels(), activation_required=(), risk_flags=(), engine_votes=(),
        scenario_template_id="T07",
    )
    sec = surface_export.build_scenarios_section([_scenario(candidate_view=view)], [])
    assert sec["watching"][0]["scenario_template_id"] == "T07"


def test_scenario_surface_projects_pinned_candidate_bar_revision():
    evidence = CandidateEvidence(
        candidate_id="scan-1:005930", scan_run_id="scan-1", symbol="005930", market="KR",
        selection_rank=1, display_rank=1, origin="UNIVERSE_SCAN",
        pit_cutoff="2026-06-15T00:00:00+00:00", feature_revision="git:test",
        bar_revision="bars_exact",
    )
    view = dataclasses.replace(_view("005930"), candidate_evidence=evidence)

    sec = surface_export.build_scenarios_section([_scenario(candidate_view=view)], [])

    assert sec["watching"][0]["bar_revision"] == "bars_exact"


# ── DK-18 S9-e: 리더십 근거(S9-b) 시나리오 뷰 투영 ──────────────────────────────────
def _votes_view(*votes: str) -> CandidateItem:
    return dataclasses.replace(_view("005930"), engine_votes=tuple(votes))


def test_scenario_view_projects_leadership_evidence_from_the_matrix_ssot():
    """근거 문장은 **매트릭스가 소유**하고 표면은 그대로 옮긴다(리터럴 재작성 0)."""
    from stockbot.strategies.matrix import LEADERSHIP_EVIDENCE
    from stockbot.strategies.signals.enrich.momentum import TAG_COUNTER_TREND_LEADER

    sec = surface_export.build_scenarios_section(
        [_scenario(candidate_view=_votes_view(TAG_COUNTER_TREND_LEADER))], []
    )

    # SUPPORT_WAIT(기본 시나리오 라벨)는 이 근거가 뒷받침하는 2차 라벨이라 실린다.
    assert sec["watching"][0]["leadership_evidence"] == [
        LEADERSHIP_EVIDENCE[TAG_COUNTER_TREND_LEADER].line()
    ]


def test_scenario_view_hides_positive_evidence_that_does_not_back_this_entry_label():
    """다일 지평 근거를 일중 대기 후보에 붙이지 않는다(오배선 차단) — 회피 근거는 항상 남는다."""
    from stockbot.strategies.matrix import LEADERSHIP_EVIDENCE
    from stockbot.strategies.signals.enrich.momentum import (
        TAG_COUNTER_TREND_LAGGARD,
        TAG_COUNTER_TREND_LEADER,
    )

    view = _votes_view(TAG_COUNTER_TREND_LEADER, TAG_COUNTER_TREND_LAGGARD)
    sec = surface_export.build_scenarios_section(
        [_scenario(candidate_view=view, entry_strategy="VWAP_RECLAIM_WAIT")], []
    )

    assert sec["watching"][0]["leadership_evidence"] == [
        LEADERSHIP_EVIDENCE[TAG_COUNTER_TREND_LAGGARD].line()
    ]


def test_scenario_view_leadership_evidence_is_empty_for_unregistered_votes():
    """미등록 태그·후보 뷰 부재는 빈 목록(날조 0) — 키 자체는 항상 실린다(소비자 undefined 금지)."""
    sec = surface_export.build_scenarios_section(
        [_scenario(candidate_view=_votes_view("TOTALLY_MADE_UP_TAG"))], []
    )
    assert sec["watching"][0]["leadership_evidence"] == []

    entered = surface_export.build_scenarios_section([], [_scenario(candidate_view=_view())])
    assert entered["entered"][0]["leadership_evidence"] == []


def test_scenario_view_leadership_evidence_carries_no_numbers_for_ranking():
    """계약 락: 반환은 문자열뿐이라 소비자가 이 축으로 수량·순위를 만들 수 없다(가중 0)."""
    from stockbot.strategies.signals.enrich.momentum import TAG_COUNTER_TREND_LEADER

    sec = surface_export.build_scenarios_section(
        [_scenario(candidate_view=_votes_view(TAG_COUNTER_TREND_LEADER))], []
    )
    row = sec["watching"][0]

    assert all(isinstance(line, str) for line in row["leadership_evidence"])
    # 순위·사이징 좌표는 근거 유무와 무관하게 그대로다(이 축은 표시 계층이다).
    plain = surface_export.build_scenarios_section([_scenario()], [])["watching"][0]
    for key in ("entry1", "entry2", "stop", "target", "plan_qty_leg1", "plan_qty_leg2",
                "plan_risk_krw", "candidate_rank", "candidate_context_score"):
        assert row[key] == plain[key]


def test_build_candidates_section_projects_whitelist_only():
    doc = {
        "created_at_utc": "2026-06-15T00:00:00+00:00",
        "candidates": [
            {
                "rank": 1,
                "symbol": "005930",
                "context_score": 82.0,
                "opaque_extra": "DROP-ME",
                "scan_strategy": "SWING_BREAKOUT",
                "entry_strategy": "BREAKOUT_WAIT",
                "style": "SWING",
                "engine_votes": ["SECTOR_LEADING"],
                "scenario_template_id": "T01",
            },
        ],
    }
    sec = surface_export.build_candidates_section(doc, "KR_PREMARKET_20260615.json", now=_NOW)
    assert sec["count"] == 1
    (row,) = sec["top"]
    # D3: top 화이트리스트 = 점수 + 2단 라벨 + template + 섹터 플래그 (+ W6-S3 approach_facts) (opaque 제외)
    assert row == {
        "rank": 1,
        "display_rank": 1,
        "selection_rank": 1,
        "candidate_origin": "universe",
        "symbol": "005930",
        "context_score": 82.0,
        "scan_strategy": "SWING_BREAKOUT",
        "entry_strategy": "BREAKOUT_WAIT",
        "style": "SWING",
        "board": None,           # W0: 후보에 board 미기재(구 파일) → honest None
        "sector_rs_flag": "LEADING",
        "scenario_template_id": "T01",
        "situation": None,       # allowed_playbooks 부재 → primary None → situation 미상(honest)
        "target_policy": None,
        # W6-S3: approach_facts 부재 → 3필드 전부 honest-None(ApproachFacts 미스탬프 후보)
        "approach_facts": {
            "rvol": None,
            "buy_strength_pct": None,
            "nearest_level_dist_atr": None,
        },
        # key_levels 부재(구파일) → {} honest blank(계약의 "전 필드 None" 과 동형 — 0 날조 0)
        "key_levels": {},
        "candidate_id": None,
        "scan_run_id": None,
        "feature_revision": None,
        "bar_revision": None,
        "missing_capabilities": [],
        "evidence_status": "UNSUPPORTED",
        "evidence_error": None,
        "scenario_match_set": None,
        "scenario_match_status": "UNSUPPORTED",
        "scenario_match_error": None,
        "scan_price": None,
        "scan_price_as_of": None,
    }
    assert "opaque_extra" not in json.dumps(sec)           # non-whitelisted field dropped
    (item,) = sec["items"]
    assert item["scenario_template_id"] == "T01"
    assert item["sector_rs_flag"] == "LEADING"


def test_build_candidates_section_separates_dense_display_rank_from_seed_selection_rank():
    """top_n universe 뒤 seed가 붙어도 표면 행 순위와 원본 선정 순위를 혼동하지 않는다."""
    from stockbot.scenario.watchlist import WATCHLIST_SEED_TAG

    doc = {
        "created_at_utc": "2026-06-15T00:00:00+00:00",
        "candidates": [
            {"rank": 60, "symbol": "336260", "context_score": 81.0, "engine_votes": []},
            {
                "rank": 70,
                "symbol": "131100",
                "context_score": 79.0,
                "engine_votes": [WATCHLIST_SEED_TAG],
            },
        ],
    }

    sec = surface_export.build_candidates_section(doc, "KR_PREMARKET_20260615.json", now=_NOW)

    assert [row["display_rank"] for row in sec["items"]] == [1, 2]
    assert [row["selection_rank"] for row in sec["items"]] == [60, 70]
    assert [row["candidate_origin"] for row in sec["items"]] == ["universe", "watchlist_seed"]


def test_build_candidates_section_preserves_authoritative_evidence_identity():
    scan = {
        "schema_version": "scan_run_evidence.v1",
        "scan_run_id": "scan-surface-1",
        "market": "KR",
        "scan_profile": "premarket_daily",
        "pit_cutoff": "2026-06-15T00:00:00+00:00",
        "started_at": "2026-06-15T00:00:00+00:00",
        "completed_at": "2026-06-15T00:00:01+00:00",
        "generator_revision": "git:test",
        "universe_count": 100,
        "filtered_count": 80,
        "scout_count": 60,
        "candidate_count": 1,
        "providers": [{
            "source": "fake",
            "revision": "bars:2026-06-14",
            "as_of": "2026-06-15T00:00:00+00:00",
            "health": "LIVE",
            "coverage": 1.0,
        }],
        "rejects": [{"stage": "SCOUT_SCORE", "reason_code": "NOT_PASSED", "count": 20}],
    }
    candidate = {
        "schema_version": "candidate_evidence.v1",
        "candidate_id": "scan-surface-1:131100",
        "scan_run_id": "scan-surface-1",
        "symbol": "131100",
        "market": "KR",
        "selection_rank": 70,
        "display_rank": 4,
        "origin": "WATCHLIST_SEED",
        "pit_cutoff": "2026-06-15T00:00:00+00:00",
        "feature_revision": "git:test",
        "bar_revision": "fake:131100:2026-06-14",
        "missing_capabilities": ["fundamentals"],
        "rejects": [],
    }
    doc = {
        "created_at_utc": "2026-06-15T00:00:01+00:00",
        "provenance": {"run_id": "scan-surface-1"},
        "scan_run_evidence": scan,
        "candidates": [{
            "rank": 999,
            "symbol": "131100",
            "context_score": 79.0,
            "engine_votes": [],
            "candidate_evidence": candidate,
        }],
    }

    section = surface_export.build_candidates_section(doc, "fixture.json", now=_NOW)

    assert section["scan_run_evidence"] == scan
    row = section["items"][0]
    assert row["candidate_id"] == "scan-surface-1:131100"
    assert row["scan_run_id"] == "scan-surface-1"
    assert row["selection_rank"] == 70
    assert row["display_rank"] == 4
    assert row["candidate_origin"] == "watchlist_seed"
    assert row["feature_revision"] == "git:test"
    assert row["bar_revision"] == "fake:131100:2026-06-14"
    assert row["missing_capabilities"] == ["fundamentals"]
    assert row["evidence_error"] is None


def test_malformed_candidate_evidence_does_not_erase_other_candidates():
    doc = {
        "created_at_utc": "2026-06-15T00:00:01+00:00",
        "candidates": [
            {"rank": 1, "symbol": "GOOD", "context_score": 80.0},
            {
                "rank": 2,
                "symbol": "BAD-EVIDENCE",
                "context_score": 79.0,
                "candidate_evidence": {"schema_version": "candidate_evidence.v1"},
            },
        ],
    }

    section = surface_export.build_candidates_section(doc, "fixture.json", now=_NOW)

    assert [row["symbol"] for row in section["items"]] == ["GOOD", "BAD-EVIDENCE"]
    assert section["items"][0]["evidence_status"] == "UNSUPPORTED"
    assert section["items"][1]["evidence_status"] == "BROKEN"
    assert section["items"][1]["evidence_error"]


def test_candidate_scenario_match_set_is_validated_and_projected_without_recalculation():
    from stockbot.scenario.scenario_matcher import build_scenario_match_set
    from stockbot.shared.contracts.instrument_evidence import CandidateEvidence

    evidence = CandidateEvidence(
        candidate_id="scan-surface-2:005930",
        scan_run_id="scan-surface-2",
        symbol="005930",
        market="KR",
        selection_rank=1,
        display_rank=1,
        origin="UNIVERSE_SCAN",
        pit_cutoff="2026-06-15T00:00:00+00:00",
        feature_revision="git:test",
        bar_revision="krx:005930:2026-06-14",
    )
    view = CandidateItem(
        symbol="005930", rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=75.0, candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(), allowed_playbooks=("SWING_BREAKOUT",),
        key_levels=KeyLevels(resistance=110.0, prior_high=120.0, prior_low=80.0),
        activation_required=(), risk_flags=(), engine_votes=(), atr_at_scan=5.0,
        capture_price=100.0, style="SWING", candidate_evidence=evidence,
    )
    match_set = build_scenario_match_set(
        view, expires_at="2026-06-16T00:00:00+00:00", strategy_revision="git:test"
    )
    assert match_set is not None
    doc = {
        "created_at_utc": "2026-06-15T00:00:01+00:00",
        "candidates": [{
            "rank": 1,
            "symbol": "005930",
            "context_score": 80.0,
            "capture_price": 100.0,
            "candidate_evidence": evidence.to_dict(),
            "scenario_match_set": match_set.to_dict(),
        }],
    }

    section = surface_export.build_candidates_section(doc, "fixture.json", now=_NOW)

    projected = section["items"][0]["scenario_match_set"]
    assert projected == match_set.to_dict()
    assert projected["outcomes"][0]["scenario_id"] == match_set.outcomes[0].scenario_id
    assert projected["outcomes"][0]["status"] == "SUPPORTED"
    assert section["items"][0]["scenario_match_error"] is None
    assert section["items"][0]["scan_price"] == 100.0
    assert section["items"][0]["scan_price_as_of"] == "2026-06-15T00:00:00+00:00"


def test_build_candidates_section_situation_from_primary_playbook():
    # allowed_playbooks 있으면 primary 재파생(select_primary_playbook → resolve_strategy → situation).
    from stockbot.strategies.strategy_spec import resolve_strategy, select_primary_playbook
    allowed = ["value_pullback_buy"]
    doc = {
        "created_at_utc": "2026-06-15T00:00:00+00:00",
        "candidates": [{
            "rank": 1, "symbol": "005930", "context_score": 82.0,
            "allowed_playbooks": allowed, "style": "SWING", "scenario_template_id": "T01",
        }],
    }
    sec = surface_export.build_candidates_section(doc, "KR_INTRADAY_20260615.json", now=_NOW)
    primary = select_primary_playbook(allowed, style="SWING")
    spec = resolve_strategy(primary) if primary else None
    expected = spec.situation if spec is not None else None
    assert sec["top"][0]["situation"] == expected
    assert sec["items"][0]["situation"] == expected


def test_build_candidates_section_projects_approach_facts():
    # W6-S3: candidate.v1 approach_facts(rvol·buy_strength_pct·nearest_level_dist_atr) 화이트리스트 투영.
    # 존재값은 sanitize 후 그대로, 비유한/부재는 honest-None(날조 0). trade-inert 사실 스탬프.
    doc = {
        "created_at_utc": "2026-06-15T00:00:00+00:00",
        "candidates": [{
            "rank": 1, "symbol": "005930", "context_score": 82.0,
            "approach_facts": {
                "rvol": 3.2, "buy_strength_pct": 61.0,
                "nearest_level_dist_atr": float("inf"),  # 비유한 → None sanitize
            },
        }],
    }
    sec = surface_export.build_candidates_section(doc, "KR_INTRADAY_20260615.json", now=_NOW)
    for row in (sec["top"][0], sec["items"][0]):
        af = row["approach_facts"]
        assert af == {"rvol": 3.2, "buy_strength_pct": 61.0, "nearest_level_dist_atr": None}


def test_build_candidates_section_projects_key_levels_contract_dict():
    """key_levels = KeyLevels 계약 dict 를 있는 그대로 투영(지지·저항·매물대·VP·confluence zone).

    필드 선별 복제가 아니라 계약 파생 화이트리스트(_KEY_LEVEL_FIELDS) 전수라 producer 의 to_dict 와
    동형이고 ``KeyLevels(**view)`` 로 무손실 복원된다(계약 확장 시 표면이 자동으로 따라감 = 드리프트 0).
    계약 밖 키·비유한 값은 드롭(화이트리스트 불변·JSON 정직), int 필드는 float 승격 없이 타입 보존.
    """
    levels = KeyLevels(
        support=95_000.0,
        resistance=110_000.0,
        support_zone_lo=94_000.0,
        support_zone_hi=96_000.0,
        support_zone_count=3,
        supply_zone_lo=108_000.0,
        supply_zone_hi=121_000.0,
        supply_zone_strength=0.52,
        vp_poc=115_000.0,
        vp_vah=121_000.0,
        vp_val=99_000.0,
    )
    raw = dict(levels.to_dict())
    raw["opaque_level"] = 1.0                 # 계약 밖 키 → 드롭
    raw["trendline_support"] = float("nan")   # 비유한 → 레벨로 위장하지 않고 드롭
    doc = {
        "created_at_utc": "2026-06-15T00:00:00+00:00",
        "candidates": [
            {"rank": 1, "symbol": "005930", "context_score": 82.0, "key_levels": raw},
        ],
    }

    sec = surface_export.build_candidates_section(doc, "KR_PREMARKET_20260615.json", now=_NOW)

    for row in (sec["top"][0], sec["items"][0]):
        kl = row["key_levels"]
        assert kl == levels.to_dict()            # 계약 dict 전량(supply_zone_*·vp_* 포함)
        assert KeyLevels(**kl) == levels         # 계약으로 무손실 복원(선별 복제 0)
        assert kl["support_zone_count"] == 3
        assert isinstance(kl["support_zone_count"], int)
        assert "opaque_level" not in kl
        assert "trendline_support" not in kl
    assert "opaque_level" not in json.dumps(sec)


def test_build_candidates_section_key_levels_absent_stays_blank_not_zero():
    """key_levels 부재/None/손상 → ``{}`` honest blank. 없는 레벨을 0 으로 강등하지 않는다(원칙 D)."""
    doc = {
        "created_at_utc": "2026-06-15T00:00:00+00:00",
        "candidates": [
            {"rank": 1, "symbol": "005930", "context_score": 82.0},                       # 키 부재
            {"rank": 2, "symbol": "000660", "context_score": 80.0, "key_levels": None},
            {"rank": 3, "symbol": "035720", "context_score": 79.0, "key_levels": "BROKEN"},
            {
                "rank": 4, "symbol": "051910", "context_score": 78.0,
                "key_levels": {"support": None, "resistance": 110_000.0},                 # 부분 산출
            },
        ],
    }

    sec = surface_export.build_candidates_section(doc, "KR_PREMARKET_20260615.json", now=_NOW)

    expected = [{}, {}, {}, {"resistance": 110_000.0}]
    assert [row["key_levels"] for row in sec["items"]] == expected
    assert [row["key_levels"] for row in sec["top"]] == expected
    # 미산출 레벨은 키 자체가 없다 — 0 이나 빈 숫자로 채워 "레벨 있음"으로 위장하지 않는다.
    assert "support" not in sec["items"][3]["key_levels"]


# ── 통합 조립: 모든 소스 present ─────────────────────────────────────────────────────
def test_build_surface_snapshot_all_sources(tmp_path):
    st = _settings(tmp_path)
    sdir = _state_dir(tmp_path)
    # watchlist
    wl = WatchlistCurationStore(watchlist_path(sdir))
    wl.save(add_registration({}, "005930", "manual", "owner note", on_date="2026-06-15"))
    # scenario queue
    ScenarioQueueStore(scenario_queue_path(sdir)).enqueue(
        _scenario(expires_at="2999-01-01T00:00:00+00:00"), now=_NOW
    )
    # positions/performance (shadow → ShadowBook counterfactual book, NOT runtime_state)
    _write_shadow_book(
        tmp_path,
        positions={"005930|S04_swing_breakout": _shadow_pos_record("005930")},
        equity={
            "realized_net_today_krw": 1234.0,
            "realized_today_date": "2026-06-15",
            "peak_equity_krw": 500000.0,
        },
    )
    # candidate file
    cdir = candidates_dir(tmp_path / "observe")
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
    assert snap["positions"]["book_source"] == "shadow_book"
    assert snap["positions"]["rows"][0]["current_price"] == 105.0  # last_seen_price surfaced (honest)
    assert snap["performance"]["daily_realized_pnl_krw"] == 1234.0
    assert snap["performance"]["pnl_basis"] == "net"          # shadow book realized is net-of-cost
    assert snap["candidates"]["count"] == 1
    assert snap["system"]["loops"]["observe"]["alive"] is True
    assert snap["system"]["kill_switch_active"] is False
    # every section is clean (no error)
    for key in ("system", "performance", "positions", "scenarios", "watchlist", "candidates"):
        assert snap[key]["error"] is None


# ── SC-0(2026-08-04) 계층 루트 계약: durable 원장이 비었지 않으면 스냅샷도 0 일 수 없다 ────────
def test_surface_snapshot_projects_durable_state_stores_from_the_same_root(tmp_path):
    """워치리스트·분석잡 원장이 있는데 스냅샷이 0 건이면 producer 경로가 어긋난 것이다.

    실사고(2026-08-04): 원장에 워치리스트 19·분석잡 47 이 있는데 데스크는 전부 0 을 "등록 0건(정상)"
    으로 표시했다 — producer 가 다른 state 루트를 읽었다. 이 테스트가 "같은 루트를 준 producer 는
    원장 값을 반드시 싣는다"를 잠그고, 형제 테스트가 어긋난 루트를 이상신호로 잡는다.
    """
    st = _settings(tmp_path)
    sdir = _state_dir(tmp_path)
    WatchlistCurationStore(watchlist_path(sdir)).save(
        add_registration({}, "005930", "manual", "owner note", on_date="2026-06-15")
    )
    submit_analyze_symbol(
        sdir, symbol="000660", fallback_name="SK하이닉스", actor="stock_desk",
        request_id="analysis-job-root-contract", requested_at=_NOW.isoformat(),
    )

    snap = surface_export.build_surface_snapshot(
        st, now=_NOW, allow_network_enrichment=False
    )

    assert [row["symbol"] for row in snap["watchlist"]["rows"]] == ["005930"]
    assert snap["analysis_jobs"]["count"] == 1
    roots = snap["producer_roots"]
    assert roots["state_dir_resolved"] == str(sdir.resolve())
    assert roots["observe_dir_resolved"] == str((tmp_path / "observe").resolve())
    assert roots["state_dir_exists"] is True
    assert roots["state_layer_anomaly"] is None


def test_surface_snapshot_flags_state_root_mismatch_instead_of_claiming_zero_is_normal(tmp_path):
    """state 루트만 어긋난 producer(=SC-0 형상)는 "0건(정상)" 이 아니라 이상신호를 남겨야 한다."""
    sdir = _state_dir(tmp_path)
    WatchlistCurationStore(watchlist_path(sdir)).save(
        add_registration({}, "005930", "manual", "owner note", on_date="2026-06-15")
    )
    submit_analyze_symbol(
        sdir, symbol="000660", fallback_name="SK하이닉스", actor="stock_desk",
        request_id="analysis-job-root-mismatch", requested_at=_NOW.isoformat(),
    )
    cdir = candidates_dir(tmp_path / "observe")
    cdir.mkdir(parents=True, exist_ok=True)
    write_json(cdir / "KR_PREMARKET_20260615.json", {
        "created_at_utc": "2026-06-15T00:00:00+00:00",
        "candidates": [{"rank": 1, "symbol": "005930", "context_score": 82.0}],
    })
    wrong_state = tmp_path / "elsewhere-state"

    snap = surface_export.build_surface_snapshot(
        _settings(tmp_path, DATA_STATE_DIR=str(wrong_state)),
        now=_NOW,
        allow_network_enrichment=False,
    )

    assert snap["watchlist"]["rows"] == []          # 원장은 있는데 못 읽는다
    assert snap["analysis_jobs"]["count"] == 0
    assert snap["candidates"]["count"] == 1         # observe 계층은 실데이터 = SC-0 지문
    roots = snap["producer_roots"]
    assert roots["state_dir_resolved"] == str(wrong_state.resolve())
    assert roots["state_dir_exists"] is False
    assert roots["state_population"] == 0 and roots["observe_population"] >= 1
    assert roots["state_layer_anomaly"] is not None


def test_surface_snapshot_does_not_flag_anomaly_on_a_genuinely_empty_install(tmp_path):
    """빈 저장소(첫 기동)는 state·observe 둘 다 0 이므로 경로 이상이 아니다 — 거짓 경보 금지."""
    snap = surface_export.build_surface_snapshot(
        _settings(tmp_path), now=_NOW, allow_network_enrichment=False
    )

    assert snap["producer_roots"]["state_layer_anomaly"] is None
    assert snap["producer_roots"]["observe_population"] == 0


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


def test_shadow_stale_order_heartbeat_is_not_applicable_not_dead(tmp_path):
    """shadow 에서 order 루프는 안 도는 게 정상 — 구식 order stamp 가 loop_running 을 떨어뜨리거나
    화면에 dead 로 보이면 정상 상태를 결함처럼 표시하는 거울 왜곡(2026-07-20).

    observe 는 fresh, order 는 없음(=shadow 실제 상황). 기대: observe expected+alive, order
    expected=False, loop_running=True(기대 루프만 판정).
    """
    st = _settings(tmp_path)  # shadow
    make_heartbeat_writer(str(tmp_path / "state"), "observe", env="paper")(9, "running")
    snap = surface_export.build_surface_snapshot(st, now=surface_export.utc_now())
    sysd = snap["system"]
    assert sysd["loops"]["observe"]["expected"] is True
    assert sysd["loops"]["observe"]["alive"] is True
    assert sysd["loops"]["order"]["expected"] is False   # shadow 는 order 를 기대 안 함
    assert sysd["loop_running"] is True                  # observe 만으로 가동 판정(order 부재 무관)


def test_live_expects_both_loops(tmp_path):
    """live 는 order·observe 둘 다 기대 — order 부재면 loop_running 이 observe 만으로 True 가 되면 안 된다."""
    st = _settings(tmp_path, mode="live", KIS_ENV="prod")
    make_heartbeat_writer(str(tmp_path / "state"), "observe", env="prod")(3, "running")
    snap = surface_export.build_surface_snapshot(st, now=surface_export.utc_now())
    loops = snap["system"]["loops"]
    assert loops["order"]["expected"] is True and loops["observe"]["expected"] is True


def test_system_projects_exact_runtime_identity_and_observed_state(tmp_path):
    st = _settings(tmp_path)
    state_root = tmp_path / "state"
    write_runtime_running(
        state_root, mode="shadow", boot_id="boot-a", pid=os.getpid(),
        process_started_at_utc="2026-06-15T02:00:00+00:00",
        expected_loops=("observe",), expected_threads=("scan",),
        identity=RuntimeIdentity("code-a", "config-a", "schema-a", "deps-a", "roster-a"),
        now_utc="2026-06-15T02:00:00+00:00",
    )
    make_heartbeat_writer(str(state_root), "observe", env="paper")(1, "running")

    system = surface_export.build_surface_snapshot(st, now=surface_export.utc_now())["system"]

    assert system["runtime"]["boot_id"] == "boot-a"
    assert system["runtime"]["pid"] == os.getpid()
    assert system["runtime"]["desired_state"] == "running"
    assert system["runtime"]["observed_state"] == "RUNNING"
    assert system["runtime"]["identity"]["strategy_roster_digest"] == "roster-a"


def test_system_projects_durable_scan_slot_status_without_inference(tmp_path):
    st = _settings(tmp_path)
    marker_dir = tmp_path / "state" / "scan_markers"
    write_json(marker_dir / "scan.intraday1.20260615.status.json", {
        "schema": "scan_slot_status.v1", "slot": "intraday1",
        "trading_date": "20260615", "status": "gave_up",
        "marker_status": "missing_marker", "tries": 3,
        "updated_at_utc": "2026-06-15T03:10:00+00:00",
        "error_type": "TimeoutError", "alert_requested": True,
    })

    system = surface_export.build_surface_snapshot(st, now=_NOW)["system"]

    assert system["scan_supervision"]["last_slot"]["status"] == "gave_up"
    assert system["scan_supervision"]["last_slot"]["marker_status"] == "missing_marker"
    assert system["scan_supervision"]["last_healthy_at_utc"] is None
    assert system["scan_supervision"]["alert_receipt"] == "REQUESTED"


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
    # live 모드 = runtime_state(order_loop book) 소스. 손상 → broken(error). KIS_ENV=prod → LIVE 파티션.
    st = _settings(tmp_path, mode="live", KIS_ENV="prod")
    pdir = _partition_state_dir(tmp_path, mode="live")
    pdir.mkdir(parents=True, exist_ok=True)
    (pdir / "runtime_state.json").write_text("<<corrupt>>", encoding="utf-8")
    snap = surface_export.build_surface_snapshot(st, now=_NOW)
    assert snap["positions"]["error"] is not None
    assert snap["positions"]["book_source"] == "runtime_state"
    assert snap["performance"]["error"] is not None


def test_shadow_book_positions_and_net_performance(tmp_path):
    # shadow 모드 = ShadowBook 소스. 진행 중 반사실 포지션 + net realized 를 shadow_book.json 에서 읽는다.
    st = _settings(tmp_path)  # 기본 shadow
    _write_shadow_book(
        tmp_path,
        positions={"005930|S04_swing_breakout": _shadow_pos_record("005930", last_seen=104.0)},
        equity={"realized_net_today_krw": -500.0, "realized_today_date": "2026-06-15"},
    )
    snap = surface_export.build_surface_snapshot(st, now=_NOW)
    (row,) = snap["positions"]["rows"]
    assert row["symbol"] == "005930" and row["current_price"] == 104.0
    assert row["strategy_id"] == "S04_swing_breakout" and row["tp1_done"] is True
    # W6-S1: R 지표 = shadow_book 존재 필드 산출(entry 100·psr 10·last_seen 104·high_water 115).
    assert row["r_now"] == 0.4                    # (104-100)/10
    assert row["mfe_r"] == 1.5                    # max(0, (115-100)/10)
    assert row["mae_r"] is None                   # 이 레코드는 low_water_price 부재 → honest-blank
    # W6-S2: situation = strategy_id 재파생(S04_swing_breakout → 레지스트리 situation·template 부재 → target_policy None).
    assert row["situation"] == surface_export.resolve_strategy_id("S04_swing_breakout").situation
    assert row["target_policy"] is None
    assert snap["positions"]["book_source"] == "shadow_book"
    assert snap["performance"]["daily_realized_pnl_krw"] == -500.0
    assert snap["performance"]["pnl_basis"] == "net"
    assert snap["performance"]["open_position_count"] == 1


def test_shadow_position_surface_preserves_originating_scenario_lineage(tmp_path):
    record = _shadow_pos_record("005930", last_seen=104.0)
    record["position"].update({
        "originating_scenario_id": "scenario-1",
        "originating_scenario_revision": "scenario.rev1",
        "bar_revision": "bars_aaaaaaaaaaaaaaaaaaaaaaaa",
    })
    _write_shadow_book(tmp_path, positions={"005930|S04_swing_breakout": record})

    row = surface_export.build_surface_snapshot(_settings(tmp_path), now=_NOW)["positions"]["rows"][0]

    assert row["originating_scenario_id"] == "scenario-1"
    assert row["originating_scenario_revision"] == "scenario.rev1"
    assert row["bar_revision"] == "bars_aaaaaaaaaaaaaaaaaaaaaaaa"


def test_shadow_capital_halt_episodes_projected(tmp_path):
    """SH-4.2b 미러: would-halt 마커(capital_halt_episodes)가 performance.capital_halt 로 투영된다.

    shadow 표본수집기가 "live 였다면 여기서 멈췄다"를 기록한 것 — operator 가 보는 신호(차단 아님)."""
    st = _settings(tmp_path)
    _write_shadow_book(
        tmp_path,
        equity={"realized_net_today_krw": -500.0, "realized_today_date": "2026-06-15"},
        capital_halt_episodes=[
            {"kind": "daily_loss", "value_pct": -2.5, "limit_pct": -2.0, "at": "2026-06-15T01:00:00+00:00"},
            {"kind": "daily_loss", "value_pct": -3.1, "limit_pct": -2.0, "at": "2026-06-15T02:00:00+00:00"},
            {"kind": "cumulative_dd", "value_pct": -9.0, "limit_pct": -8.0, "at": "2026-06-15T03:00:00+00:00"},
        ],
    )
    ch = surface_export.build_surface_snapshot(st, now=_NOW)["performance"]["capital_halt"]
    assert ch["count"] == 3
    assert ch["by_kind"] == {"daily_loss": 2, "cumulative_dd": 1}
    assert ch["most_recent"]["kind"] == "cumulative_dd"     # 최신 at
    assert ch["most_recent"]["at"] == "2026-06-15T03:00:00+00:00"


def test_shadow_capital_halt_absent_is_honest_empty(tmp_path):
    """마커 부재(정상 무-breach shadow) → count 0·honest-empty(날조 0)."""
    st = _settings(tmp_path)
    _write_shadow_book(tmp_path, equity={"realized_net_today_krw": 0.0})
    ch = surface_export.build_surface_snapshot(st, now=_NOW)["performance"]["capital_halt"]
    assert ch == {"count": 0, "by_kind": {}, "most_recent": None}


def test_capital_halt_summary_malformed_is_empty():
    """손상 episodes(list 아님·dict 아님 원소) → honest-empty(never raise)."""
    assert surface_export.capital_halt_summary({"equity": {"capital_halt_episodes": "x"}})["count"] == 0
    assert surface_export.capital_halt_summary({"equity": {"capital_halt_episodes": [1, None]}})["count"] == 0
    assert surface_export.capital_halt_summary({"equity": "garbage"})["count"] == 0
    assert surface_export.capital_halt_summary({})["count"] == 0


def test_capital_halt_placement_matches_persist(tmp_path):
    """**배치 락**: 요약기가 읽는 자리 == 실 ``ShadowBook._persist`` 가 쓰는 자리.

    손수 만든 픽스처는 배치가 틀려도 요약기와 짝만 맞으면 통과한다(2단계 거짓통과). 그래서 이
    테스트만은 픽스처를 쓰지 않고 **진짜 book 을 persist 시켜 그 파일을 읽는다** — 어느 한쪽이
    자리를 옮기면 여기서 깨진다. 2026-07-20 실사고(요약기=최상위 / persist=equity 하위 → 패널이
    항상 count 0)의 회귀 락이다. 같은 이유로 journal_emit 계열도 함께 잠근다.
    """
    from stockbot.app.runtime.shadow_lifecycle import ShadowBook

    book = ShadowBook(tmp_path / "cf", run_id="placement-20260720010000-ab12")
    book.capital_halt_episodes.append(
        {"kind": "daily_loss", "value_pct": -3.1, "limit_pct": -3.0, "at": "2026-07-20T01:00:00+00:00"}
    )
    book.journal_emit_failure_total = 7
    book.journal_emit_failures.append(
        {"event_type": "TRADE_CLOSED", "trade_id": "T1", "error": "boom", "at": "2026-07-20T02:00:00+00:00"}
    )
    book._persist()

    persisted = json.loads((tmp_path / "cf" / "shadow_book.json").read_text(encoding="utf-8"))
    ch = surface_export.capital_halt_summary(persisted)
    assert ch["count"] == 1 and ch["by_kind"] == {"daily_loss": 1}
    jh = surface_export.journal_health_summary(persisted)
    assert jh["emit_failure_total"] == 7          # 단조 총계(표본 1건보다 큼 — 캡 과소계상 차단)
    assert jh["sample_count"] == 1
    assert jh["most_recent"]["trade_id"] == "T1"


def test_journal_health_absent_is_honest_empty(tmp_path):
    """추적 필드 부재는 UNKNOWN — 실패 0 으로 세탁하지 않는다."""
    _write_shadow_book(tmp_path)
    st = _settings(tmp_path)
    jh = surface_export.build_surface_snapshot(st, now=_NOW)["performance"]["journal_health"]
    assert jh == {
        "tracking_status": "UNKNOWN",
        "emit_failure_total": None,
        "sample_count": 0,
        "most_recent": None,
        "restore_corruption_total": 0,
    }


def test_book_persist_failure_history_is_projected_after_storage_recovers(tmp_path, monkeypatch):
    from stockbot.app.runtime import shadow_lifecycle as sl

    real_write = sl.write_json
    attempts = 0

    def _fail_three_then_write(path, payload):
        nonlocal attempts
        # book 저장만 실패시킨다 — degraded sidecar(별도 파일)까지 세면 book 실패 횟수가 줄어
        # 테스트 의도(book write 3회 실패)가 깨진다(2026-07-20 sidecar 도입 후 정정).
        if path.name != "shadow_book.json":
            real_write(path, payload)
            return
        attempts += 1
        if attempts <= 3:
            raise OSError("disk full")
        real_write(path, payload)

    monkeypatch.setattr(sl, "write_json", _fail_three_then_write)
    book = sl.ShadowBook(tmp_path, run_id="surface-20260720010000-ab12")
    for _ in range(4):
        book._persist()

    raw = json.loads((tmp_path / "shadow_book.json").read_text(encoding="utf-8"))
    summary = surface_export.book_persist_health_summary(raw)
    assert summary["failure_total"] == 3
    assert summary["consecutive_failures"] == 0
    assert summary["degraded"] is False
    assert "disk full" in summary["most_recent"]["error"]


def test_journal_health_total_never_below_sample_count():
    """총계가 손상/부재여도 표본 수 아래로 내려가지 않는다(누락률 분자 과소계상 차단)."""
    samples = [{"event_type": "FILL", "trade_id": f"T{i}", "at": f"2026-07-20T0{i}:00:00+00:00"}
               for i in range(1, 4)]
    for bad_total in (None, -5, "3", True):
        jh = surface_export.journal_health_summary(
            {"equity": {"journal_emit_failures": samples, "journal_emit_failure_total": bad_total}}
        )
        assert jh["emit_failure_total"] == 3, bad_total


def test_journal_health_declared_tracked_but_malformed_fields_is_broken():
    jh = surface_export.journal_health_summary({
        "equity": {
            "measurement_tracking_status": "TRACKED",
            "journal_emit_failures": "not-a-list",
            "journal_emit_failure_total": 0,
        }
    })
    assert jh["tracking_status"] == "BROKEN"


def test_broken_shadow_book_capital_halt_schema_consistent(tmp_path):
    """손상 book 도 capital_halt 키 유지(스키마 일관·소비자가 KeyError 안 나게)."""
    st = _settings(tmp_path)
    bp = _shadow_book_path(tmp_path)
    bp.parent.mkdir(parents=True, exist_ok=True)
    bp.write_text("<<corrupt>>", encoding="utf-8")
    ch = surface_export.build_surface_snapshot(st, now=_NOW)["performance"]["capital_halt"]
    assert ch == {"count": 0, "by_kind": {}, "most_recent": None}


def test_broken_shadow_book_yields_error(tmp_path):
    st = _settings(tmp_path)  # shadow
    bp = _shadow_book_path(tmp_path)
    bp.parent.mkdir(parents=True, exist_ok=True)
    bp.write_text("<<corrupt shadow book>>", encoding="utf-8")
    snap = surface_export.build_surface_snapshot(st, now=_NOW)
    assert snap["positions"]["error"] is not None
    assert snap["positions"]["book_source"] == "shadow_book"
    assert snap["performance"]["error"] is not None


@pytest.mark.parametrize("content", ["null", "[1, 2]"])
def test_non_dict_shadow_book_is_broken_not_unknown(tmp_path, content):
    st = _settings(tmp_path)
    bp = _shadow_book_path(tmp_path)
    bp.parent.mkdir(parents=True, exist_ok=True)
    bp.write_text(content, encoding="utf-8")

    snap = surface_export.build_surface_snapshot(st, now=_NOW)
    assert snap["positions"]["error"] is not None
    assert snap["performance"]["journal_health"]["tracking_status"] == "BROKEN"


# ── W6-S1/S2: shadow position R 지표 + situation 재파생 ─────────────────────────────
def test_shadow_position_r_metrics_parity_and_honest_mae():
    from stockbot.shared.quant.risk_metrics import unrealized_r_multiple
    rec = _shadow_pos_record("005930", last_seen=106.0)  # entry 100·psr 10·high_water 115
    view = surface_export._shadow_position_view(rec)
    # r_now·mfe_r = 공용 SSOT(unrealized_r_multiple) 산출 — shadow_perf_reader._open_row 와 동일 공식.
    assert view["r_now"] == unrealized_r_multiple(106.0, 100.0, 10.0) == 0.6
    assert view["mfe_r"] == max(0.0, unrealized_r_multiple(115.0, 100.0, 10.0)) == 1.5
    assert view["mae_r"] is None   # low_water_price 부재(구 레코드) → honest-blank


def test_shadow_position_mae_sourced_from_low_water():
    """W6-S1b: low_water_price 직렬화 → mae_r = min(0, R(low_water)) 실소싱(mfe 동형·SSOT 공식)."""
    from stockbot.shared.quant.risk_metrics import unrealized_r_multiple
    rec = _shadow_pos_record("005930", last_seen=106.0)  # entry 100·psr 10
    rec["position"]["low_water_price"] = 94.0             # 진입가 아래 running low
    view = surface_export._shadow_position_view(rec)
    assert view["mae_r"] == min(0.0, unrealized_r_multiple(94.0, 100.0, 10.0)) == -0.6


def test_shadow_position_mae_floored_at_zero():
    """low_water == entry(불리 여정 없음) → mae_r=0.0(min(0,·) floor·양수 불가)."""
    rec = _shadow_pos_record("005930", last_seen=106.0)
    rec["position"]["low_water_price"] = 100.0
    view = surface_export._shadow_position_view(rec)
    assert view["mae_r"] == 0.0


def test_shadow_position_mfe_floored_at_zero():
    # high_water == entry(여정 없음) → mfe_r=0.0(음수 유리여정 없음·floor).
    rec = _shadow_pos_record("005930", last_seen=98.0)
    rec["position"]["high_water_price"] = 100.0
    view = surface_export._shadow_position_view(rec)
    assert view["mfe_r"] == 0.0
    assert view["r_now"] == -0.2   # (98-100)/10


def test_shadow_position_missing_psr_yields_none_r():
    # per_share_risk 부재/0 → R 산출 불가 → r_now/mfe_r None(뷰는 정상 생성·current_price 는 보존).
    rec = _shadow_pos_record("005930", last_seen=106.0)
    del rec["position"]["per_share_risk"]
    view = surface_export._shadow_position_view(rec)
    assert view is not None
    assert view["current_price"] == 106.0
    assert view["r_now"] is None and view["mfe_r"] is None


def test_position_situation_unregistered_strategy_is_honest_none():
    # 미등록 strategy_id → resolve_strategy_id None → situation/target_policy None(honest-skip).
    rec = _shadow_pos_record("005930")
    rec["position"]["strategy_id"] = "ZZ_not_a_real_strategy"
    view = surface_export._shadow_position_view(rec)
    assert view["situation"] is None and view["target_policy"] is None


def test_scenario_situation_rederived_from_playbook():
    # 시나리오 situation = playbook 재파생(resolve_strategy 레지스트리 SSOT). 미등록 playbook → None.
    from stockbot.strategies.strategy_spec import resolve_strategy
    spec = resolve_strategy("value_pullback_buy")
    sec = surface_export.build_scenarios_section([_scenario()], [])
    w = sec["watching"][0]
    if spec is not None:
        assert w["situation"] == spec.situation
    else:
        assert w["situation"] is None


def test_shadow_book_filename_matches_producer(tmp_path):
    # drift-guard(원칙 A): surface_export 의 로컬 상수 == shadow_lifecycle 의 SSOT 사설 상수.
    from stockbot.app.runtime.shadow_lifecycle import _BOOK_FILENAME

    assert surface_export.SHADOW_BOOK_FILENAME == _BOOK_FILENAME


def test_broken_candidate_file_yields_error(tmp_path):
    st = _settings(tmp_path)
    cdir = candidates_dir(tmp_path / "observe")
    cdir.mkdir(parents=True, exist_ok=True)
    (cdir / "KR_PREMARKET_20260615.json").write_text("{bad", encoding="utf-8")
    snap = surface_export.build_surface_snapshot(st, now=_NOW)
    assert snap["candidates"]["error"] is not None


def test_latest_candidate_picks_newest_by_mtime_not_filename(tmp_path):
    # 같은 날 PREMARKET(먼저) + INTRADAY(나중) 스캔이 있으면 대시보드는 **더 최근**(intraday)을 잡아야.
    # 파일명 정렬은 P>I 라 항상 stale PREMARKET 을 골랐다(회귀 가드). mtime 을 명시 설정해 결정론.
    import os

    cdir = candidates_dir(tmp_path / "observe")
    cdir.mkdir(parents=True, exist_ok=True)
    pre = cdir / "KR_PREMARKET_20260715.json"
    intr = cdir / "KR_INTRADAY_20260715.json"
    write_json(pre, {"created_at_utc": "2026-07-15T04:47:00+00:00",
                     "candidates": [{"rank": 1, "symbol": "005930", "context_score": 80.0}]})
    write_json(intr, {"created_at_utc": "2026-07-15T04:50:00+00:00",
                      "candidates": [{"rank": 1, "symbol": "000660", "context_score": 81.0}]})
    os.utime(pre, (1_000_000, 1_000_000))    # older
    os.utime(intr, (1_000_180, 1_000_180))   # newer (3 min later, like the live 13:47 vs 13:50)

    sec = surface_export._read_latest_candidate(cdir, "KR", _NOW)
    assert sec["latest_file"] == "KR_INTRADAY_20260715.json"
    assert sec["items"][0]["symbol"] == "000660"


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
def test_scheduler_uses_shared_market_refresh_before_export(tmp_path, monkeypatch):
    """Runner도 app-only worker와 동일한 pre-refresh 진입점을 사용한다."""
    from stockbot.analysis import refresh_desk_market_data as refresh_module

    st = _settings(tmp_path)
    scheduler = _SurfaceExportScheduler(st, stop=threading.Event())
    calls: list[tuple[str, object]] = []

    def _refresh(actual, **kwargs):
        calls.append(("refresh", (actual, kwargs)))

    monkeypatch.setattr(refresh_module, "refresh_desk_market_data", _refresh)
    monkeypatch.setattr(
        surface_export,
        "export_surface_snapshot",
        lambda actual: calls.append(("export", actual)),
    )

    scheduler._export_once()

    assert calls[0][0] == "refresh"
    actual, kwargs = calls[0][1]
    assert actual is st
    assert kwargs["state_dir"] == tmp_path / "state"
    assert isinstance(kwargs["now"], datetime)
    assert calls[1] == ("export", st)


def test_scheduler_export_failure_is_swallowed(tmp_path, monkeypatch):
    st = _settings(tmp_path)
    scheduler = _SurfaceExportScheduler(st, stop=threading.Event())

    def _boom(_settings):
        raise ValueError("disk gone")

    monkeypatch.setattr(surface_export, "export_surface_snapshot", _boom)
    # must NOT raise — a broken export can never crash the trade tick
    scheduler._export_once()
    assert scheduler._fail_count == 1


def test_scheduler_export_failure_rewarns_every_n(tmp_path, monkeypatch, caplog):
    """지속 export 실패가 최초 1회 warning 후 영영 소실되지 않는다 — re-intake 와 동일 클래스
    (`_log_failsoft_failure`): 최초 + 매 _FAILURE_REWARN_EVERY 회마다 warning, 사이는 debug, 성공 시 리셋."""
    import logging

    st = _settings(tmp_path)
    scheduler = _SurfaceExportScheduler(st, stop=threading.Event())

    def _boom(_settings):
        raise ValueError("disk gone")

    monkeypatch.setattr(surface_export, "export_surface_snapshot", _boom)
    n = runner._FAILURE_REWARN_EVERY
    levels: list[str] = []
    with caplog.at_level(logging.DEBUG, logger="stockbot.app.runner"):
        for _ in range(n + 1):  # n+1 회 연속 실패
            caplog.clear()
            scheduler._export_once()
            rec = [
                r for r in caplog.records
                if r.msg in ("surface_export_failed", "surface_export_failed_again")
            ][-1]
            levels.append(rec.levelname)
            assert rec.consecutive_failures == len(levels)
    assert levels[0] == "WARNING"        # 1회차 = warning
    assert levels[1] == "DEBUG"          # 2회차 = debug
    assert levels[n - 1] == "WARNING"    # n회차(= _FAILURE_REWARN_EVERY 배수) = 재승격 warning
    assert levels[n] == "DEBUG"          # n+1회차 = 다시 debug
    # 성공 시 카운트 리셋 → 다음 실패는 다시 warning(최초 취급).
    monkeypatch.setattr(surface_export, "export_surface_snapshot", lambda _s: None)
    scheduler._export_once()
    assert scheduler._fail_count == 0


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


# ── 전략 카드 items 투영 + sector_rs 섹션 (대시보드 전략카드/섹터 우세 슬라이스) ────────────


def test_candidates_items_project_strategy_labels_and_sector_flag():
    doc = {
        "created_at_utc": "2026-06-15T00:00:00+00:00",
        "candidates": [
            {
                "rank": 1, "symbol": "005930", "context_score": 82.0,
                "scan_strategy": "SCREENER_SEPA_STAGE2",
                "scan_strategies": ["SCREENER_SEPA_STAGE2", "SCREENER_SWING_QUALITY", 42],
                "entry_strategy": "BREAKOUT_WAIT",
                "candidate_types": ["SWING_BREAKOUT"],
                "style": "SWING",
                "engine_votes": ["SECTOR_LEADING", "RANGE_EXPANSION", {"not": "str"}],
                "opaque_extra": "DROP-ME",
            },
            {"rank": 2, "symbol": "000660", "context_score": 70.0,
             "engine_votes": ["SECTOR_LAGGING"]},
            {"rank": 3, "symbol": "035720", "context_score": 60.0},
        ],
    }
    sec = surface_export.build_candidates_section(doc, "KR_PREMARKET_20260615.json", now=_NOW)
    assert len(sec["items"]) == 3
    first = sec["items"][0]
    assert first["scan_strategy"] == "SCREENER_SEPA_STAGE2"
    assert first["scan_strategies"] == ["SCREENER_SEPA_STAGE2", "SCREENER_SWING_QUALITY"]
    assert first["entry_strategy"] == "BREAKOUT_WAIT"
    assert first["candidate_types"] == ["SWING_BREAKOUT"]
    assert first["sector_rs_flag"] == "LEADING"
    assert sec["items"][1]["sector_rs_flag"] == "LAGGING"
    # 라벨 도입 전 파일(구파일) = None 정직 투영 (대시보드 "미라벨" 카드)
    assert sec["items"][2]["scan_strategy"] is None
    assert sec["items"][2]["sector_rs_flag"] is None
    assert "opaque_extra" not in json.dumps(sec)
    # 전략 어휘 = 검색식 레지스트리 파생(발화 0 전략 빈 카드용)
    assert "SCREENER_SEPA_STAGE2" in sec["strategy_vocab"]
    assert len(sec["strategy_vocab"]) >= 10


def test_candidates_items_project_both_horizon_scores_for_the_desk_table():
    """DK-18 S6-②: 단타(intraday_potential_score)·스윙(swing_context_score) 축은 후보 계약에
    필수 필드로 있는데(candidate_schema) items 화이트리스트가 통째로 드롭해 국장 표에는 종합
    점수 하나만 도달했다 — 미장 표는 같은 두 축을 이미 컬럼으로 쓴다(us_observe_reader).
    구 파일·비유한값은 0 으로 강등하지 않고 None 으로 남긴다."""
    doc = {
        "created_at_utc": "2026-06-15T00:00:00+00:00",
        "candidates": [
            {"rank": 1, "symbol": "005930", "context_score": 82.0,
             "intraday_potential_score": 67.31, "swing_context_score": 100.0},
            {"rank": 2, "symbol": "000660", "context_score": 70.0,
             "intraday_potential_score": float("nan"), "swing_context_score": "x"},
            {"rank": 3, "symbol": "035720", "context_score": 60.0},          # 구 파일 = 키 부재
        ],
    }
    sec = surface_export.build_candidates_section(doc, "KR_PREMARKET_20260615.json", now=_NOW)
    first = sec["items"][0]
    assert first["intraday_potential_score"] == 67.31
    assert first["swing_context_score"] == 100.0
    # NaN·비수치는 JSON 을 깨거나 0 으로 위장하지 않는다.
    assert sec["items"][1]["intraday_potential_score"] is None
    assert sec["items"][1]["swing_context_score"] is None
    assert sec["items"][2]["intraday_potential_score"] is None
    assert sec["items"][2]["swing_context_score"] is None
    json.dumps(sec)                                                   # 직렬화 가능(NaN 누출 0)


# ── DK-18 S9-c: 후보 등급·검색식 부정 영수증 표면 투영 ────────────────────────────────
# 생산자(S7(b))가 후보 파일에 이미 싣던 두 축이 표면 화이트리스트에서 끊겨 데스크가 못 보던 결함의
# 회귀 락. 등급은 trade-inert 이므로 여기서 재산출하지 않고 **투영 사실**만 잠근다.


def _grade_doc(*candidates):
    return {"created_at_utc": "2026-09-04T00:30:00+00:00", "candidates": list(candidates)}


def test_candidate_grade_projects_axes_and_basis_without_recomputation():
    from stockbot.strategies.ranking.screeners import SCREENER_TAGS

    doc = _grade_doc({
        "rank": 1, "symbol": "005930", "context_score": 82.0,
        "engine_votes": [SCREENER_TAGS[0]],
        "candidate_grade": {
            "grade": "A",
            "axes_hit": ["SCREENER_HIT", "CANDIDATE_TYPES", "SUPPORT_CONFLUENCE"],
            "axes_missing": ["LEADERSHIP"],
            "basis": "UNMEASURED_PRIOR",
            "measurement_contract": {"metric": "rank_ic_spearman", "horizon_days": 21},
        },
    })
    sec = surface_export.build_candidates_section(doc, "f.json", now=_NOW)
    grade = sec["items"][0]["candidate_grade"]
    assert grade["grade"] == "A" and grade["status"] == "PRESENT"
    # 못 잰 축은 적중 축과 **별 축**으로 남는다(합치면 커버리지가 사라진다).
    assert grade["axes_hit"] == ["SCREENER_HIT", "CANDIDATE_TYPES", "SUPPORT_CONFLUENCE"]
    assert grade["axes_missing"] == ["LEADERSHIP"] and grade["blank_reason"] is None
    assert grade["basis"] == "UNMEASURED_PRIOR"
    # 어휘·계약 사실은 섹션에 실린다(화면이 지어내지 않게).
    assert sec["grade_vocab"] == ["A", "B", "C"]
    assert "가중 0" in sec["grade_note"] and "UNMEASURED_PRIOR" in sec["grade_note"]


def test_candidate_grade_absent_and_broken_carry_reasons_not_c_grade():
    """구 스키마·계약 위반을 C 로 강등하거나 조용히 비우지 않는다(원칙 D · §3-O⑤)."""
    doc = _grade_doc(
        {"rank": 1, "symbol": "005930", "context_score": 82.0},                  # 구 스키마
        {"rank": 2, "symbol": "000660", "context_score": 70.0,
         "candidate_grade": {"grade": "S", "basis": "UNMEASURED_PRIOR"}},        # 어휘 밖 등급
        {"rank": 3, "symbol": "035720", "context_score": 60.0,
         "candidate_grade": {"grade": "A", "basis": "MEASURED_SOMEHOW"}},        # 어휘 밖 기준
        {"rank": 4, "symbol": "051910", "context_score": 50.0,
         "candidate_grade": "A"},                                               # 손상 타입
    )
    items = surface_export.build_candidates_section(doc, "f.json", now=_NOW)["items"]
    assert [i["candidate_grade"]["grade"] for i in items] == [None, None, None, None]
    assert [i["candidate_grade"]["status"] for i in items] == [
        "ABSENT", "BROKEN", "BROKEN", "BROKEN",
    ]
    assert "구 스키마" in items[0]["candidate_grade"]["blank_reason"]
    assert "'S'" in items[1]["candidate_grade"]["blank_reason"]
    assert "MEASURED_SOMEHOW" in items[2]["candidate_grade"]["blank_reason"]
    assert items[3]["candidate_grade"]["blank_reason"]


def test_screener_receipts_count_hits_and_first_death_gates_from_vocabulary():
    from stockbot.strategies.ranking.screeners import (
        SCREENER_DEATH_INFIX,
        SCREENER_DEATH_TAGS,
        SCREENER_TAGS,
    )

    # 태그는 전부 어휘에서 집는다(리터럴 조립 = 어휘 밖 태그가 되어 집계가 조용히 0 이 된다).
    death_a = SCREENER_DEATH_TAGS[0]
    screener_a = death_a.split(SCREENER_DEATH_INFIX, 1)[0]
    death_b = next(
        t for t in SCREENER_DEATH_TAGS if not t.startswith(screener_a + SCREENER_DEATH_INFIX)
    )
    hit_tag = next(t for t in SCREENER_TAGS if t != screener_a)
    doc = _grade_doc(
        {"rank": 1, "symbol": "005930", "engine_votes": [hit_tag, death_a]},
        {"rank": 2, "symbol": "000660", "engine_votes": [death_a, death_b]},
        {"rank": 3, "symbol": "035720", "engine_votes": ["SCREENER_NOT_A_REAL_ONE_DIED_AT_X"]},
    )
    rec = surface_export.build_candidates_section(doc, "f.json", now=_NOW)["screener_receipts"]
    assert rec["status"] == "PRESENT" and rec["blank_reason"] is None
    assert rec["scanned_count"] == 3 and rec["death_tag_count"] == 3
    # 행은 어휘 전량 = 0발화 검색식도 자리를 지킨다(빈 자리를 숨기면 "그런 검색식은 없다"가 된다).
    assert [row["screener"] for row in rec["rows"]] == list(SCREENER_TAGS)
    by_tag = {row["screener"]: row for row in rec["rows"]}
    assert by_tag[hit_tag]["hit_count"] == 1
    gate_a = death_a.split(SCREENER_DEATH_INFIX, 1)[1]
    assert by_tag[screener_a]["died_count"] == 2
    assert by_tag[screener_a]["top_death_gate"] == gate_a
    assert by_tag[screener_a]["top_death_count"] == 2
    # 어휘 밖 태그는 드롭하지 않고 따로 센다(생산자 어휘가 앞서 나간 경우를 숨기지 않는다).
    assert rec["unknown_tags"] == [{"tag": "SCREENER_NOT_A_REAL_ONE_DIED_AT_X", "count": 1}]


def test_screener_receipts_old_file_without_death_tags_says_so():
    from stockbot.strategies.ranking.screeners import SCREENER_TAGS

    doc = _grade_doc({"rank": 1, "symbol": "005930", "engine_votes": [SCREENER_TAGS[0]]})
    rec = surface_export.build_candidates_section(doc, "f.json", now=_NOW)["screener_receipts"]
    assert rec["status"] == "ABSENT" and rec["death_tag_count"] == 0
    assert "구 스키마" in rec["blank_reason"]
    # 매칭 건수는 그래도 센다(영수증 부재 ≠ 매칭 부재).
    assert {row["screener"]: row["hit_count"] for row in rec["rows"]}[SCREENER_TAGS[0]] == 1

    novotes = _grade_doc({"rank": 1, "symbol": "005930"})
    rec2 = surface_export.build_candidates_section(novotes, "f.json", now=_NOW)["screener_receipts"]
    assert rec2["status"] == "UNSUPPORTED" and rec2["blank_reason"]


def test_candidates_empty_sections_still_carry_vocab_and_items_shape():
    for sec in (
        surface_export.build_candidates_section(None, None, now=_NOW),
        surface_export._broken_candidates_section("boom"),
    ):
        assert sec["items"] == []
        assert isinstance(sec["strategy_vocab"], list) and sec["strategy_vocab"]
        # S9-c: 등급 어휘·영수증 블록도 같은 형상으로 남는다(키가 사라지면 화면이 사유를 못 쓴다).
        assert sec["grade_vocab"] == ["A", "B", "C"] and sec["grade_note"]
        assert sec["screener_receipts"]["status"] == "UNSUPPORTED"
        assert sec["screener_receipts"]["rows"] == []
        assert sec["screener_receipts"]["blank_reason"]


def test_read_sector_rs_absent_broken_and_present(tmp_path):
    from stockbot.shared.paths import sector_rs_snapshot_path

    # 부재 = honest-blank
    sec = surface_export._read_sector_rs(tmp_path, _NOW)
    assert sec["sectors"] == [] and sec["blank_reason"] and sec["error"] is None
    # 손상 = broken
    p = sector_rs_snapshot_path(tmp_path, market="KR")
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text("{corrupt", encoding="utf-8")
    sec = surface_export._read_sector_rs(tmp_path, _NOW)
    assert sec["error"] and sec["sectors"] == []
    # 정상 = 화이트리스트 투영 + freshness
    p.write_text(json.dumps({
        "schema_version": "sector_rs.v1", "market": "KR", "ref_date": "20260612",
        "asof": "2026-06-15T00:00:00+00:00",
        "sectors": [
            {"sector": "반도체", "rs_pct": 2.5, "cap_weighted_return_pct": 3.0,
             "market_return_pct": 0.5, "rank": 1, "n_sectors": 5, "member_count": 12,
             "is_leading": True, "is_lagging": False, "opaque": "DROP-ME"},
            "garbage-row",
        ],
    }), encoding="utf-8")
    sec = surface_export._read_sector_rs(tmp_path, _NOW)
    assert sec["error"] is None and len(sec["sectors"]) == 1
    row = sec["sectors"][0]
    assert row["sector"] == "반도체" and row["is_leading"] is True and row["rank"] == 1
    assert "opaque" not in json.dumps(sec)
    assert sec["freshness"] in ("fresh", "recent", "stale")


def test_build_surface_snapshot_includes_sector_rs_section(tmp_path):
    snap = surface_export.build_surface_snapshot(_settings(tmp_path), now=_NOW)
    assert "sector_rs" in snap
    assert snap["sector_rs"]["sectors"] == []  # 스냅샷 파일 없음 = honest-blank


# ── W6-S4: 후보→시나리오 전환 퍼널 섹션 ─────────────────────────────────────────────
def test_build_intake_funnel_section_blank_when_none():
    section = surface_export.build_intake_funnel_section(None, now=_NOW)
    assert section["candidates"] is None
    assert section["scenario_attempts"] is None
    assert section["skipped_by_reason"] == {} and section["entry2_by_source"] == {}
    assert section["blank_reason"] is not None and section["error"] is None
    assert section["freshness"] == "unknown"


def test_build_intake_funnel_section_projects_and_sanitizes():
    doc = {
        "schema_version": surface_export.SCENARIO_INTAKE_SUMMARY_SCHEMA,
        "generated_at_utc": "2026-07-11T04:00:00+00:00",
        "trading_date": "2026-07-11",
        "scan_profile": "premarket_daily",
        "candidates": 5,
        "scenario_attempts": 7,
        "converted": 3,
        "skipped_total": 4,
        "intake_rate": 0.4286,
        "skipped_by_reason": {"rr_below_floor": 1, "evidence_conflict": 1, "bad": "x"},
        "entry2_by_source": {"structure": 2, "range_frac": 1},
        "intake_by_playbook": {"SWING_BREAKOUT": {"converted": 3, "skipped": 0, "junk": None}},
    }
    section = surface_export.build_intake_funnel_section(doc, now=_NOW)
    assert section["candidates"] == 5 and section["scenario_attempts"] == 7
    assert section["converted"] == 3
    assert section["intake_rate"] == 0.4286
    # 비-정수 카운트("bad": "x")는 sanitize 로 드롭(JSON 오염 차단).
    assert section["skipped_by_reason"] == {"rr_below_floor": 1, "evidence_conflict": 1}
    assert section["entry2_by_source"] == {"structure": 2, "range_frac": 1}
    assert section["intake_by_playbook"]["SWING_BREAKOUT"] == {"converted": 3, "skipped": 0}
    assert section["error"] is None


def test_read_intake_summary_broken_on_wrong_schema(tmp_path):
    from stockbot.shared.paths import intake_summary_path

    observe_dir = tmp_path / "observe"
    write_json(intake_summary_path(observe_dir), {"schema_version": "old.v0", "candidates": 1})
    section = surface_export._read_intake_summary(observe_dir, _NOW)
    assert section["error"] is not None and section["candidates"] is None


def test_build_surface_snapshot_includes_intake_funnel_absent_blank(tmp_path):
    snap = surface_export.build_surface_snapshot(_settings(tmp_path), now=_NOW)
    assert "intake_funnel" in snap
    assert snap["intake_funnel"]["candidates"] is None
    assert snap["intake_funnel"]["error"] is None
    assert snap["intake_funnel"]["blank_reason"] is not None


def test_company_analysis_section_projects_same_quick_and_full_revision_and_isolates_damage(
    tmp_path,
):
    from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
    from tests.unit._analysis_lake import store_raw_analysis
    from tests.unit.test_company_analysis import _analysis

    store = CompanyAnalysisStore(tmp_path)
    store.save(_analysis())
    store_raw_analysis(tmp_path, "KR", "000660")  # passes the lake, not the contract

    section = surface_export.build_company_analysis_section(tmp_path)

    assert section["status"] == "PARTIAL"
    assert section["count"] == 1
    assert len(section["errors"]) == 1
    item = section["items"][0]
    assert item["symbol"] == "005930"
    assert item["quick"]["analysis_id"] == item["full"]["analysis_id"]
    assert item["quick"]["revision"] == item["full"]["revision"]
    assert item["quick"]["evidence_set_id"] == item["full"]["evidence_set_id"]
    assert item["quick"]["latest_financial"]["revenue"] == 300_000_000.0
    # SC-4: 항목마다 횡단면 맥락이 붙는다. 소스가 없는 tmp 환경에서도 **키는 존재**하고 각 축이
    # 자기 사유를 말한다(빈 dict 로 사라지면 화면이 "맥락 없음"과 "축 실패"를 구별 못 한다).
    context = item["context"]
    assert context["schema_version"] == "analysis_context.v1"
    assert set(context) >= {"peers", "screen", "flow"}
    assert context["peers"]["available"] is False and context["peers"]["blank_reason"]
    assert context["screen"]["available"] is False and context["screen"]["blank_reason"]


# ── S13-3: company_analysis 요약행 계약 ─────────────────────────────────────────────
# 실측(2026-09-05) 표면 스냅샷 59.69MB 중 이 섹션이 46.06MB(77.2%)였고, 그 90.5%가 항목별
# ``full`` 전량이었다. 요약행은 **여러 종목을 한 번에 보는 화면**이 읽는 축만 남기고 본문은
# ``/api/stock/analysis`` 가 정본에서 읽는다. 아래 락은 그 경계가 흔들리면 red 가 된다.
_SUMMARY_ROW_KEYS = {
    "symbol", "market", "analysis_id", "revision", "evidence_set_id", "quick", "full", "context",
}


def _analysis_summary_snapshot(tmp_path):
    """정본 1건을 저장하고 실제 export 스냅샷의 company_analysis 섹션을 돌려준다."""
    from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
    from tests.unit.test_company_analysis import _analysis

    CompanyAnalysisStore(tmp_path / "observe").save(_analysis())
    snapshot = surface_export.build_surface_snapshot(
        _settings(tmp_path), now=_NOW, allow_network_enrichment=False,
    )
    return snapshot, snapshot["company_analysis"]


def test_company_analysis_snapshot_rows_are_summaries_with_a_stated_body_delivery(tmp_path):
    """스냅샷 행 = 요약행. 본문 축은 빠지고 **어디 사는지**를 섹션이 말한다(§3-O⑤)."""
    _snap, section = _analysis_summary_snapshot(tmp_path)

    assert section["status"] == "VALID" and section["count"] == 1 and section["errors"] == []
    assert section["body_delivery"] == surface_export.COMPANY_ANALYSIS_BODY_DELIVERY
    item = section["items"][0]
    assert set(item) == _SUMMARY_ROW_KEYS
    # 소비자가 실제로 읽는 4축 + 신원은 남는다.
    assert set(item["full"]) <= set(surface_export._COMPANY_ANALYSIS_SUMMARY_FULL_KEYS)
    assert {"identity", "market_snapshot", "technicals", "news"} <= set(item["full"])
    assert item["quick"]["identity"]["sector"] == "전기전자"          # portfolio_ledger 소비
    assert item["full"]["market_snapshot"]["price"] == 70100.0        # resolve_local_price 소비
    assert isinstance(item["context"], dict) and {"peers", "screen", "flow"} <= set(item["context"])
    # 본문 축(공시·재무 시계열·지분·수급 심화)은 스냅샷에 없다 — 그것이 이 슬라이스의 목적이다.
    for dropped in (
        "disclosures", "financial_periods", "governance", "us_research", "credit_balance",
        "investor_flow", "short_flow", "piotroski", "consensus", "business_facts",
        "institutional_ownership", "investment_sleeves", "horizon_decision_scores",
        "derived_metrics", "supply_snapshot", "short_interest", "section_blank_reasons",
    ):
        assert dropped not in item["full"], f"요약행에 본문 축이 남았다: {dropped}"


def test_company_analysis_summary_row_is_much_smaller_than_the_full_section(tmp_path):
    """축소가 실제로 일어났는지 바이트로 확인한다(라벨만 바뀌고 크기가 그대로면 red)."""
    import json

    from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
    from tests.unit.test_company_analysis import _analysis

    observe = tmp_path / "observe"
    CompanyAnalysisStore(observe).save(_analysis())
    full_section = surface_export.build_company_analysis_section(observe)
    slim_section = surface_export.slim_company_analysis_section(full_section)

    def size(section):
        return len(json.dumps(section, ensure_ascii=False).encode("utf-8"))

    assert size(slim_section) < size(full_section)
    # 전량 섹션은 변형되지 않는다(같은 export 안에서 다른 소비자가 계속 읽는다).
    assert "disclosures" in full_section["items"][0]["full"]


def test_slim_company_analysis_section_keeps_the_health_envelope(tmp_path):
    """손상 섹션의 status/count/errors/blank_reason 계약은 축소로 바뀌지 않는다."""
    from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
    from tests.unit._analysis_lake import store_raw_analysis
    from tests.unit.test_company_analysis import _analysis

    observe = tmp_path / "observe"
    CompanyAnalysisStore(observe).save(_analysis())
    store_raw_analysis(observe, "KR", "000660")  # passes the lake, not the contract

    full_section = surface_export.build_company_analysis_section(observe)
    slim_section = surface_export.slim_company_analysis_section(full_section)

    for key in ("status", "count", "errors", "blank_reason"):
        assert slim_section[key] == full_section[key]
    assert slim_section["status"] == "PARTIAL" and len(slim_section["errors"]) == 1


def test_summary_row_still_feeds_the_briefing_projection_news_lane(tmp_path):
    """브리핑 투영(``BRIEFING_NEWS_ONLY``)이 읽는 ``full.news``/``full.identity.market`` 보존 락."""
    snapshot, _section = _analysis_summary_snapshot(tmp_path)

    projected = surface_export.build_briefing_surface_projection(snapshot)["company_analysis"]

    assert projected["delivery"] == "BRIEFING_NEWS_ONLY"
    row = projected["items"][0]
    assert row["symbol"] == "005930"
    assert row["full"]["identity"]["market"] == "KR"
    assert row["full"]["news"][0]["title"] == "삼성전자 실적 발표"


def test_summary_row_keeps_the_keys_the_unmodifiable_interpretation_brief_reads(tmp_path):
    """**수정 불가 소비자** 호환 락 — ``interpretation_brief`` 를 그대로 import 해 실행한다.

    그 모듈(:mod:`trade.observe.market_context.interpretation_brief`)은 스냅샷 파일을 직접 읽어
    종목 뉴스 노트(``full.news`` 의 ``title``/``published_at``)와 구조 지문을 만든다. 이 슬라이스는
    그 파일을 고칠 수 없으므로, 요약행이 그 두 키를 계속 실어야 한다는 사실을 **실행으로** 증명한다.
    """
    from stockbot.analysis import interpretation_brief as brief

    snapshot, _section = _analysis_summary_snapshot(tmp_path)
    # 사실 축약기는 시장 컨텍스트가 있어야 동작한다(없으면 해석 자체를 생략) — 최소값만 채운다.
    snapshot["candidates"] = {
        **(snapshot.get("candidates") or {}),
        "market_context": {"kospi": {"close": 3100.0, "change_pct": 0.4}},
    }

    facts = brief._facts_from_snapshot(snapshot)

    assert facts is not None
    notes = facts["국장_뉴스"]
    analysis_notes = [row for row in notes if row["basis"] == "COMPANY_ANALYSIS"]
    assert analysis_notes, "요약행에서 종목 분석 뉴스 노트가 사라졌다(수정 불가 소비자 파손)"
    assert analysis_notes[0]["symbol"] == "005930"
    assert analysis_notes[0]["title"] == "삼성전자 실적 발표"
    assert analysis_notes[0]["published_at"] == "2026-07-29T23:00:00+00:00"
    # 구조 지문도 같은 두 키를 읽는다 — 비면 재분석이 브리핑을 갱신하지 못한다.
    fingerprint = brief._structural_fingerprint(snapshot, "2026-07-30", "")
    assert "005930:2026-07-29T23:00:00+00:00" in fingerprint


def test_summary_row_mutation_breaks_the_unmodifiable_consumer(tmp_path):
    """뮤테이션 락(자기검증): 요약행에서 ``full.news`` 를 빼면 위 소비자 락이 red 가 된다."""
    import pytest

    from stockbot.analysis import interpretation_brief as brief

    original = surface_export._COMPANY_ANALYSIS_SUMMARY_FULL_KEYS
    try:
        surface_export._COMPANY_ANALYSIS_SUMMARY_FULL_KEYS = tuple(
            key for key in original if key != "news"
        )
        snapshot, _section = _analysis_summary_snapshot(tmp_path)
        snapshot["candidates"] = {
            **(snapshot.get("candidates") or {}),
            "market_context": {"kospi": {"close": 3100.0, "change_pct": 0.4}},
        }
        facts = brief._facts_from_snapshot(snapshot)
        assert not [row for row in facts["국장_뉴스"] if row["basis"] == "COMPANY_ANALYSIS"]
        # 같은 뮤테이션 아래에서 위 호환 락이 실제로 red 가 되어야 가드가 공허하지 않다.
        with pytest.raises(AssertionError, match="수정 불가 소비자 파손"):
            test_summary_row_keeps_the_keys_the_unmodifiable_interpretation_brief_reads(
                tmp_path / "mutation"
            )
    finally:
        surface_export._COMPANY_ANALYSIS_SUMMARY_FULL_KEYS = original


def test_us_trader_advisor_reads_the_store_not_the_summary_section(tmp_path):
    """**수정 불가 소비자 2** — ``us_trader_advisor`` 는 표면 섹션이 아니라 정본 store 를 읽는다.

    그 모듈의 ``analysis_projection``(``_compact`` 입력)은 ``CompanyAnalysis.to_dict()`` 형상이고
    소스는 ``CompanyAnalysisStore.load('US', symbol)`` 이다(us_trader_advisor.py:566,577,599).
    따라서 이 슬라이스의 요약행 축소와 **무관**하다 — 그 사실을 실행으로 고정한다.
    """
    from stockbot.analysis import us_trader_advisor
    from tests.unit.test_company_analysis import _analysis

    analysis = _analysis()
    facts = us_trader_advisor._facts_for(_CandidateStub(), _IdentityStub(), analysis)
    company = facts["company_analysis"]
    # 요약행에는 없는 축이 그대로 실린다(= 표면 섹션을 읽지 않는다는 증거).
    assert company["analysis_id"] == analysis.analysis_id
    assert {"business_facts", "financial_periods", "valuation", "filing_intelligence"} <= set(company)
    assert company["projection_receipt"]["full_analysis_id"] == analysis.analysis_id


class _CandidateStub:
    """``_facts_for`` 가 후보에서 읽는 표면(``rank``·``to_dict``)만 가진 최소 스텁."""

    rank = 1

    def to_dict(self):
        return {"symbol": "005930", "rank": 1, "candidate_evidence": {"symbol": "005930"}}


class _IdentityStub:
    def to_dict(self):
        return {"scenario_revision": "scenario-rev-1", "symbol": "005930"}


def test_us_company_analysis_gets_cap_only_nasdaq_peer_context(tmp_path) -> None:
    from tests.unit.test_produce_us_company_analysis import _FakeUsQuoteClient, _produce

    _produce(
        tmp_path, _FakeUsQuoteClient(), company_name="Apple Inc.",
        sector="Technology", industry="Computer Manufacturing",
        market_cap_usd=3.4e12, profile_asof="20260730",
    )
    cache = tmp_path / "nasdaq_screener.json"
    cache.write_text(
        '{"fetched_date":"20260730","rows":['
        '{"symbol":"AAPL","name":"Apple Inc.","sector":"Technology",'
        '"industry":"Computer Manufacturing","marketCap":"3400000000000"},'
        '{"symbol":"DELL","name":"Dell Technologies","sector":"Technology",'
        '"industry":"Computer Manufacturing","marketCap":"90000000000"}]}'
    )

    section = surface_export.build_company_analysis_section(
        tmp_path, market="KR", us_screener_cache_path=cache
    )
    item = next(row for row in section["items"] if row["symbol"] == "AAPL")

    assert item["context"]["peers"]["available"] is True
    assert item["context"]["peers"]["currency"] == "USD"
    assert item["context"]["peers"]["rank"] == 1
    assert item["context"]["screen"]["available"] is False


def test_company_analysis_context_reaches_the_desk_from_todays_files_without_reanalysis(
    tmp_path,
):
    """§3-O 소비자 배선 — 표면 스냅샷의 분석 항목이 **오늘의** 순위·섹터 맥락을 실어 나른다.

    durable 분석은 손대지 않는다(SC-4 이전 revision 그대로). 그런데도 맥락이 붙어야 한다 —
    그것이 "분석을 다시 만들지 않아도 새 섹션이 뜬다"의 계약이다.
    """
    from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
    from stockbot.markets.kr.sources.kis_sector_master import (
        KisValueRow,
        KisValueSnapshot,
        MasterRow,
        ValueMetrics,
        save_master_cache,
        save_sector_names_cache,
        save_value_master_cache,
    )
    from stockbot.shared.paths import (
        kis_sector_master_cache_path,
        kis_sector_names_cache_path,
        kis_value_master_cache_path,
        sector_rs_snapshot_path,
    )
    from tests.unit.test_company_analysis import _analysis

    observe_dir = tmp_path / "observe"
    state_dir = tmp_path / "state"
    CompanyAnalysisStore(observe_dir).save(_analysis())
    save_master_cache(
        kis_sector_master_cache_path(state_dir),
        {"KOSPI": {
            code: MasterRow(
                code=code, name=name, group_code="ST",
                sector_large="00", sector_mid="0013", sector_small="",
            )
            for code, name in (("005930", "삼성전자"), ("000660", "SK하이닉스"))
        }},
        fetched_at_utc="2026-08-04T00:00:00+00:00", asof="20260804",
    )
    save_sector_names_cache(
        kis_sector_names_cache_path(state_dir), {"0013": "전기·전자"},
        fetched_at_utc="2026-08-04T00:00:00+00:00", asof="20260804",
    )
    save_value_master_cache(
        kis_value_master_cache_path(state_dir),
        KisValueSnapshot(
            rows={
                "005930": KisValueRow(
                    code="005930", name="삼성전자", market="KOSPI", market_cap_100m=4_000_000,
                    fiscal_period_end="20260331",
                    metrics=ValueMetrics(earnings_yield=0.04, roe_pct=19.2),
                ),
                "000660": KisValueRow(
                    code="000660", name="SK하이닉스", market="KOSPI", market_cap_100m=3_000_000,
                    fiscal_period_end="20260331",
                    metrics=ValueMetrics(earnings_yield=0.09, roe_pct=61.2),
                ),
            },
            fetched_at_utc="2026-08-04T00:00:00+00:00", asof="20260804",
        ),
    )
    write_json(sector_rs_snapshot_path(observe_dir, market="KR"), {
        "schema_version": "sector_rs.v1", "market": "KR", "ref_date": "20260731",
        "asof": "2026-08-02T21:30:00+00:00",
        "sectors": [{
            "sector": "전기·전자", "rs_pct": 7.7, "cap_weighted_return_pct": 26.5,
            "market_return_pct": 18.8, "rank": 1, "n_sectors": 28, "member_count": 399,
            "is_leading": True, "is_lagging": False,
        }],
    })

    snapshot = surface_export.build_surface_snapshot(
        _settings(tmp_path), now=_NOW, allow_network_enrichment=False
    )

    item = snapshot["company_analysis"]["items"][0]
    assert item["symbol"] == "005930"
    # 분석 정본은 순위를 갖고 있지 않은 구 revision인데도 화면에는 오늘 순위가 붙는다.
    # S13-3: 스냅샷 행은 요약행이라 ``derived_metrics`` 를 싣지 않는다 — 그 사실은 전량 섹션
    # (같은 producer 의 pre-slim 산출)에서 확인한다.
    full_item = surface_export.build_company_analysis_section(
        observe_dir, state_dir=state_dir, market="KR",
    )["items"][0]
    assert full_item["full"]["derived_metrics"] is None or (
        (full_item["full"]["derived_metrics"].get("market_cap") or {}).get("sector_rank") is None
    )
    peers = item["context"]["peers"]
    assert peers["available"] is True
    assert (peers["rank"], peers["peer_count"]) == (1, 2)
    assert peers["asof"] == "20260804"
    assert [row["symbol"] for row in peers["rows"]] == ["005930", "000660"]
    flow = item["context"]["flow"]
    assert flow["rs"]["rank"] == 1 and flow["sector"] == "전기·전자"
    # 최상위 sector_rs 섹션과 **같은 판독 1건**을 쓴다(같은 스냅샷 안에서 나이가 갈리지 않는다).
    assert snapshot["sector_rs"]["ref_date"] == flow["rs_ref_date"]


def test_build_surface_snapshot_includes_honest_empty_company_analysis(tmp_path):
    snap = surface_export.build_surface_snapshot(_settings(tmp_path), now=_NOW)

    assert snap["company_analysis"]["status"] == "EMPTY"
    assert snap["company_analysis"]["items"] == []
    assert snap["company_analysis"]["blank_reason"] is not None
    assert snap["instrument_workspaces"]["status"] == "EMPTY"
    assert snap["instrument_workspaces"]["items"] == []
    assert snap["trading_scenario_views"]["status"] == "EMPTY"
    assert snap["trading_scenario_views"]["items"] == []


def test_chart_series_section_projects_bar_identity_from_the_latest_pointers(tmp_path):
    from stockbot.analysis.chart_series_store import ChartSeriesStore
    from tests.unit.test_chart_series import _series

    store = ChartSeriesStore(tmp_path)
    store.save(_series())

    section = surface_export.build_chart_series_section(tmp_path)

    assert section["status"] == "VALID"
    assert section["count"] == 1
    assert section["errors"] == []
    item = section["items"][0]
    # S13-2: 행은 봉 본문이 아니라 **신원 인덱스**다(봉은 store·차트 API 소관).
    assert set(item) == {"bar_set_id", "symbol", "market", "interval", "as_of", "bar_count"}
    assert item["symbol"] == "005930"
    assert item["bar_set_id"].startswith("bars_")
    assert item["bar_count"] == len(_series().bars)
    assert section["bars_delivery"] == surface_export.CHART_SERIES_BARS_DELIVERY


def test_chart_series_section_can_project_only_pinned_revisions(tmp_path):
    from dataclasses import replace

    from stockbot.analysis.build_chart_series import build_chart_series
    from stockbot.analysis.chart_series_store import ChartSeriesStore
    from tests.unit.test_chart_series import _bars, _series

    original = _series()
    latest = build_chart_series(
        symbol="005930", market="KR", interval="1d", adjusted=False,
        timezone="Asia/Seoul", session="KRX_REGULAR", source="kis_daily_history",
        as_of="2026-07-30T06:30:00+00:00", gap_count=0,
        bars=(*_bars()[:-1], replace(_bars()[-1], close=71700)),
    )
    store = ChartSeriesStore(tmp_path)
    store.save(original)
    store.save(latest)

    section = surface_export.build_chart_series_section(
        tmp_path, bar_set_ids=(original.bar_set_id,)
    )

    assert section["status"] == "VALID"
    assert [item["bar_set_id"] for item in section["items"]] == [original.bar_set_id]
    # pin 된 판본의 신원만 실린다 — 같은 심볼의 더 새로운 latest 로 미끄러지지 않는다.
    assert section["items"][0]["as_of"] == original.as_of
    assert section["items"][0]["bar_count"] == len(original.bars)
    assert "bars" not in section["items"][0]
    # 그 신원으로 정본 store 를 직독하면 원래 봉 전량이 그대로 나온다(본문 이관의 왕복 증명).
    loaded = store.load_by_id(section["items"][0]["bar_set_id"])
    assert loaded is not None
    assert [bar.to_dict() for bar in loaded.bars][-1]["close"] == 71800.0


def test_chart_series_index_only_names_revisions_that_really_exist(tmp_path):
    """S13-2 참조 무결 락: 인덱스가 가리키는 ``bar_set_id`` 는 lake 에 **실재**해야 한다.

    인덱스 행 하나가 곧 "그 id 를 읽으면 봉이 있다"는 약속이다 — 저장되지 않은 id 를 pin 하면 행이
    생기지 않고 ``errors`` 에 사유가 남아야 한다(유령 행으로 남으면 화면이 빈 차트를 정상으로 오인한다).
    """
    from stockbot.analysis.chart_series_store import ChartSeriesStore
    from tests.unit.test_chart_series import _series

    series = _series()
    store = ChartSeriesStore(tmp_path)
    store.save(series)
    ghost = "bars_" + "0" * 24

    section = surface_export.build_chart_series_section(
        tmp_path, bar_set_ids=(series.bar_set_id, ghost)
    )
    assert [row["bar_set_id"] for row in section["items"]] == [series.bar_set_id]
    assert store.load_by_id(series.bar_set_id) == series
    assert section["status"] == "PARTIAL"
    assert section["errors"] == [{"file": ghost, "error": "missing revision"}]

    surface_export._CHART_INDEX_CACHE.clear()
    after = surface_export.build_chart_series_section(tmp_path, bar_set_ids=(ghost,))
    assert after["items"] == []
    assert after["status"] == "BROKEN"


def test_chart_series_index_memo_never_serves_a_different_file(tmp_path):
    """memo 는 **stat 신원**(경로·크기·mtime_ns)에 묶인다 — 내용이 갈리면 히트가 성립하지 않는다.

    같은 ``bar_set_id`` 를 서로 다른 내용으로 손수 쓴 두 루트를 연달아 투영해, 두 번째 투영이
    첫 번째의 캐시 행을 재사용하지 않는지 본다(테스트 간 오염·fixture 위조 방어).
    """
    from dataclasses import replace as _replace

    from stockbot.analysis.chart_series_store import ChartSeriesStore
    from tests.unit.test_chart_series import _series

    original = _series()
    first = tmp_path / "one"
    second = tmp_path / "two"
    ChartSeriesStore(first).save(original)
    # 같은 id 를 유지한 채 심볼만 다른 위조 revision(내용 주소 지정 규약을 어긴 문서).
    forged = _replace(original, symbol="000660")
    ChartSeriesStore(second).save(forged)

    first_rows = surface_export.build_chart_series_section(
        first, bar_set_ids=(original.bar_set_id,)
    )["items"]
    second_rows = surface_export.build_chart_series_section(
        second, bar_set_ids=(original.bar_set_id,)
    )["items"]

    assert first_rows[0]["symbol"] == "005930"
    assert second_rows[0]["symbol"] == "000660"


def test_market_briefs_section_delivers_dates_and_names_the_history_owner(tmp_path):
    """S13-1 락: 스냅샷은 브리핑 **이력 본문**을 싣지 않고 날짜 + 소유자만 말한다."""
    from stockbot.analysis.market_brief_store import MarketBriefStore
    from stockbot.shared.contracts.market_brief import BriefKind
    from tests.unit.test_market_brief import _snapshot

    store = MarketBriefStore(tmp_path)
    store.append(_snapshot(), BriefKind.PREMARKET, session_date="2026-07-29")
    store.append(_snapshot(), BriefKind.PREMARKET, session_date="2026-07-30")

    section = surface_export.build_market_briefs_section(tmp_path, session_date="2026-07-30")

    assert "history" not in section
    assert section["available_dates"] == ["2026-07-29", "2026-07-30"]
    assert section["history_delivery"] == surface_export.MARKET_BRIEF_HISTORY_DELIVERY
    # 선택 거래일 본문은 그대로 실린다(이력만 뺀 것이지 오늘 것을 뺀 게 아니다).
    assert [item["session_date"] for item in section["kinds"]["PREMARKET"]["items"]] == [
        "2026-07-30"
    ]
    # 지난 날짜 본문은 정본 원장에 그대로 있다 — "없어진" 것이 아니라 "옮긴" 것이다.
    assert len(store.catalog("2026-07-29").briefs) == 1


def test_prior_network_axes_partial_read_matches_a_full_parse(tmp_path):
    """부분 판독이 전량 판독과 **같은 값**을 준다 + 형식이 다르면 폴백한다(S13 동반②)."""
    from stockbot.shared.utils.atomic_json import write_json

    document = {
        "schema_version": "surface_snapshot.v1",
        "us_market": {"index_live": {"status": "OK", "rows": [{"note": chr(34) + chr(92) + chr(10) + " quote-backslash-newline"}]}},
        "kr_index_live": {"status": "OK"},
        "candidates": {"count": 2, "items": [{"symbol": "005930"}, {"symbol": "000660"}]},
        "trailing": {"nested": {"deep": [1, 2, 3]}},
    }
    path = tmp_path / "surface_snapshot.json"
    write_json(path, document)

    keys = ("us_market", "kr_index_live", "candidates", "trailing", "absent_section")
    partial = surface_export._read_snapshot_sections(path, keys)

    assert partial is not None
    assert "absent_section" not in partial          # 없는 키를 지어내지 않는다
    for key in ("us_market", "kr_index_live", "candidates", "trailing"):
        assert partial[key] == document[key]        # 마지막 최상위 키까지 정확히 잘린다

    compact = tmp_path / "compact.json"
    compact.write_text(json.dumps(document, separators=(",", ":")), encoding="utf-8")
    assert surface_export._read_snapshot_sections(compact, keys) is None  # 전제 밖 = 폴백 신호
    assert surface_export._read_snapshot_sections(tmp_path / "missing.json", keys) is None


def test_prior_network_axes_reads_the_carry_axes_without_a_full_parse(tmp_path, monkeypatch):
    """승계 축 판독이 부분 경로를 쓰고, 그 경로가 죽어도 전량 판독으로 **같은 답**을 낸다."""
    from stockbot.shared.utils.atomic_json import write_json

    axis = {"status": "OK", "rows": [{"symbol": "SPY"}]}
    write_json(
        surface_export.surface_snapshot_path(tmp_path / "observe"),
        {
            "schema_version": "surface_snapshot.v1",
            "us_market": {"index_live": axis, "futures_live": {"status": "NOT_REQUESTED"}},
            "macro_kr": axis,
            "candidates": {"count": 0},
        },
    )
    settings = _settings(tmp_path)

    partial = surface_export._prior_network_axes(settings)

    monkeypatch.setattr(surface_export, "_read_snapshot_sections", lambda path, keys: None)
    fallback = surface_export._prior_network_axes(settings)

    assert partial == fallback
    assert partial == {"us:index_live": axis, "macro_kr": axis}  # NOT_REQUESTED 는 승계 대상 아님


def test_surface_export_warns_when_the_snapshot_exceeds_its_byte_budget(tmp_path, monkeypatch, caplog):
    """크기 예산 초과는 **경고로 드러내고** export 는 계속한다(스냅샷 상실이 더 나쁘다)."""
    import logging

    settings = _settings(tmp_path)
    dest = tmp_path / "observe" / "surface_snapshot.json"

    monkeypatch.setattr(surface_export, "SURFACE_SNAPSHOT_BYTE_BUDGET", 10**9)
    with caplog.at_level(logging.WARNING, logger=surface_export.log.name):
        surface_export.export_surface_snapshot(settings, dest=dest)
    assert not [r for r in caplog.records if r.message == "surface_snapshot_over_byte_budget"]

    caplog.clear()
    monkeypatch.setattr(surface_export, "SURFACE_SNAPSHOT_BYTE_BUDGET", 16)
    with caplog.at_level(logging.WARNING, logger=surface_export.log.name):
        output = surface_export.export_surface_snapshot(settings, dest=dest)

    over = [r for r in caplog.records if r.message == "surface_snapshot_over_byte_budget"]
    assert len(over) == 1
    assert over[0].bytes == output.stat().st_size
    assert over[0].budget_basis == "UNMEASURED_PRIOR"
    assert output.is_file()  # 경고는 export 를 막지 않는다


def test_real_surface_snapshot_tripwire_compares_content_not_mtime(tmp_path, monkeypatch):
    """conftest tripwire 자체 검증(S13 동반③): 판정 의미는 **내용 비교** 그대로다.

    구 구현은 테스트마다 실 스냅샷(실측 176MB)을 두 번 읽어 두 바이트열을 동시에 들고 비교했다
    (전수 17,000+ 테스트 × 2회). 지금은 (크기, mtime_ns, 파일 ID) 신원 + 스트리밍 sha256 이고 세대별 캐시가
    재계산을 막는다 — 같은 내용을 다시 쓴 경우는 여전히 **통과**해야 하고(무해), 내용이 바뀌면
    반드시 **다르게** 보여야 한다. 가드가 조용히 무력화되면 실 스냅샷 오염이 다시 초록으로 지나간다.
    """
    from tests import conftest as guard

    probe = tmp_path / "surface_snapshot.json"
    probe.write_bytes(b'{"a": 1}')
    first_identity, first_digest = guard._real_snapshot_fingerprint(probe)
    assert first_identity is not None and first_digest

    hashed = {"count": 0}
    original_digest = guard._real_snapshot_digest

    def _counted(path):
        hashed["count"] += 1
        return original_digest(path)

    monkeypatch.setattr(guard, "_real_snapshot_digest", _counted)
    assert guard._real_snapshot_fingerprint(probe)[1] == first_digest
    assert hashed["count"] == 0  # 같은 세대 = 재해시 0(캐시)

    # 같은 내용을 다시 써서 mtime 만 바꾼다 → 신원은 달라도 digest 는 같아야 한다(통과 의미 보존).
    os.utime(probe, (1_600_000_000, 1_600_000_000))
    rewritten_identity, rewritten_digest = guard._real_snapshot_fingerprint(probe)
    assert rewritten_identity != first_identity
    assert rewritten_digest == first_digest
    assert hashed["count"] == 1

    # 내용이 바뀐 세대 = producer 계약대로 **atomic replace**(새 파일 ID). 같은 크기를 제자리에 다시
    # 쓰면 한 시계 tick 안에서 (크기, mtime_ns) 가 첫 세대와 충돌해 캐시된 옛 digest 가 나올 수
    # 있다(W10-A probe 200회 중 116) — 실 스냅샷은 write_json 이 atomic replace 로만 쓰므로 그
    # 경로가 계약이고, 신원의 파일 ID 축이 세대를 가른다.
    changed = tmp_path / "surface_snapshot.json.tmp"
    changed.write_bytes(b'{"a": 2}')
    os.replace(changed, probe)
    assert guard._real_snapshot_fingerprint(probe)[1] != first_digest

    probe.unlink()
    assert guard._real_snapshot_fingerprint(probe) == (None, None)


def test_referenced_chart_ids_collects_only_explicit_pins_without_symbol_guessing():
    refs = surface_export._referenced_chart_ids(
        candidates={"items": [{"bar_revision": "bars_111111111111111111111111"}]},
        scenarios={
            "watching": [{"bar_revision": "bars_222222222222222222222222"}],
            "entered": [{"bar_revision": "legacy:005930:date"}],
        },
        positions={"rows": [{"bar_revision": "bars_333333333333333333333333"}]},
        company_analysis={
            "items": [{"full": {"market_snapshot": {
                "bar_revision": "bars_111111111111111111111111",
                "intraday_bar_revision": "bars_444444444444444444444444",
                "intraday_bar_revisions": {
                    "1m": "bars_555555555555555555555555",
                    "5m": "bars_666666666666666666666666",
                    "15m": "bars_444444444444444444444444",
                },
            }}}]
        },
    )

    assert refs == (
        "bars_111111111111111111111111",
        "bars_222222222222222222222222",
        "bars_333333333333333333333333",
        "bars_444444444444444444444444",
    )


def test_build_surface_snapshot_includes_honest_empty_chart_series(tmp_path):
    snap = surface_export.build_surface_snapshot(_settings(tmp_path), now=_NOW)

    assert snap["chart_series"]["status"] == "EMPTY"
    assert snap["chart_series"]["items"] == []
    assert snap["chart_series"]["blank_reason"] is not None


def test_surface_command_receipts_projects_pending_timeout_as_unknown(tmp_path):
    from stockbot.surface.surface_command_receipts import (
        CommandAction,
        SurfaceCommandReceipt,
        SurfaceCommandReceiptStore,
    )

    SurfaceCommandReceiptStore(tmp_path).create_pending(SurfaceCommandReceipt(
        request_id="req-old",
        action=CommandAction.ADD_WATCHLIST,
        actor="desk",
        symbol="005930",
        created_at="2026-06-15T00:00:00+00:00",
    ))

    section = surface_export.build_surface_command_receipts_section(
        tmp_path, now=datetime(2026, 6, 15, 0, 10, tzinfo=UTC), pending_timeout_seconds=60
    )

    assert section["status"] == "VALID"
    assert section["items"][0]["durable_status"] == "PENDING"
    assert section["items"][0]["display_status"] == "UNKNOWN"
    assert section["items"][0]["age_seconds"] == 600.0


def test_surface_command_receipts_isolates_corrupt_sibling(tmp_path):
    from stockbot.shared.paths import surface_command_receipts_dir
    from stockbot.surface.surface_command_receipts import (
        CommandAction,
        SurfaceCommandReceipt,
        SurfaceCommandReceiptStore,
    )

    SurfaceCommandReceiptStore(tmp_path).create_pending(SurfaceCommandReceipt(
        request_id="req-ok",
        action=CommandAction.REMOVE_WATCHLIST,
        actor="desk",
        symbol="005930",
        created_at="2026-06-15T00:00:00+00:00",
    ))
    (surface_command_receipts_dir(tmp_path) / "broken.json").write_text(
        "{broken", encoding="utf-8"
    )

    section = surface_export.build_surface_command_receipts_section(tmp_path, now=_NOW)

    assert section["status"] == "PARTIAL"
    assert section["count"] == 1
    assert len(section["errors"]) == 1


def test_market_briefs_does_not_reuse_previous_date_for_missing_kind(tmp_path):
    from stockbot.analysis.market_brief_store import MarketBriefStore
    from stockbot.shared.contracts.market_brief import BriefKind
    from tests.unit.test_market_brief import _snapshot

    MarketBriefStore(tmp_path).append(
        _snapshot(), BriefKind.PREMARKET, session_date="2026-07-29"
    )

    section = surface_export.build_market_briefs_section(tmp_path, session_date="2026-07-30")

    pre = section["kinds"]["PREMARKET"]
    assert pre["status"] == "NOT_PRODUCED"
    assert pre["items"] == []
    assert pre["last_successful_at"] == "2026-07-30T00:10:00+00:00"
    assert pre["last_successful_session_date"] == "2026-07-29"


def test_market_briefs_surface_preserves_intraday_sequence_history(tmp_path):
    from stockbot.analysis.market_brief_store import MarketBriefStore
    from stockbot.shared.contracts.market_brief import BriefKind
    from tests.unit.test_market_brief import _snapshot

    store = MarketBriefStore(tmp_path)
    store.append(_snapshot(), BriefKind.INTRADAY, session_date="2026-07-30")
    store.append(
        _snapshot(generated="2026-07-30T02:10:00+00:00"),
        BriefKind.INTRADAY,
        session_date="2026-07-30",
    )

    section = surface_export.build_market_briefs_section(tmp_path, session_date="2026-07-30")

    intra = section["kinds"]["INTRADAY"]
    assert intra["status"] == "PRODUCED"
    assert [item["sequence"] for item in intra["items"]] == [1, 2]


def test_surface_export_archives_structured_brief_independent_of_llm(tmp_path, monkeypatch):
    from stockbot.analysis.market_brief_store import MarketBriefStore
    from stockbot.shared.contracts.market_brief import BriefKind
    from tests.unit.test_market_brief import _snapshot

    snap = _snapshot()
    snap["candidates"]["scan_mode"] = "PREMARKET"
    monkeypatch.setattr(
        surface_export,
        "build_surface_snapshot",
        lambda settings, now=None, allow_network_enrichment=True: snap,
    )
    settings = _settings(tmp_path)

    output = surface_export.export_surface_snapshot(
        settings, dest=tmp_path / "observe" / "surface_snapshot.json"
    )

    (brief,) = MarketBriefStore(tmp_path / "state").catalog("2026-07-30").briefs
    assert brief.kind is BriefKind.PREMARKET
    persisted = json.loads(output.read_text(encoding="utf-8"))
    projected = persisted["market_briefs"]["kinds"]["PREMARKET"]
    assert projected["status"] == "PRODUCED"
    assert projected["items"][0]["briefing_id"] == brief.briefing_id
    rebuilt = build_market_brief(
        persisted, kind=BriefKind.PREMARKET, session_date="2026-07-30", sequence=1,
        previous_brief_id=None, supersedes_brief_id=None,
    )
    assert rebuilt.source_snapshot_ids[0] == brief.source_snapshot_ids[0]


def test_surface_export_skips_brief_when_scan_content_is_from_another_session(tmp_path, monkeypatch):
    """DK-1 회귀: 비거래일/새벽에 남아 있는 전 거래일 스캔 산출로 오늘 자 브리핑을 짓지 않는다.

    실사고(2026-08-16 일요일): 금요일(08-14) CLOSE 후보 파일의 scan_mode 로 session_date=08-16
    POSTMARKET 브리핑이 발행됐다. 계약 = candidates.trading_date ≠ 현재 세션 날짜면 발행 skip.
    """
    from stockbot.analysis.market_brief_store import MarketBriefStore
    from tests.unit.test_market_brief import _snapshot

    snap = _snapshot()  # generated 2026-07-30(수) 세션
    snap["candidates"]["scan_mode"] = "CLOSE"
    snap["candidates"]["trading_date"] = "2026-07-28"  # 다른 세션의 산출물
    monkeypatch.setattr(
        surface_export,
        "build_surface_snapshot",
        lambda settings, now=None, allow_network_enrichment=True: snap,
    )

    surface_export.export_surface_snapshot(
        _settings(tmp_path), dest=tmp_path / "observe" / "surface_snapshot.json"
    )

    assert MarketBriefStore(tmp_path / "state").catalog("2026-07-30").briefs == ()

    # 같은 세션 산출물이면 발행된다(게이트가 과차단이 아님을 함께 고정).
    snap["candidates"]["trading_date"] = "2026-07-30"
    surface_export.export_surface_snapshot(
        _settings(tmp_path), dest=tmp_path / "observe" / "surface_snapshot.json"
    )
    (brief,) = MarketBriefStore(tmp_path / "state").catalog("2026-07-30").briefs
    assert brief.kind is BriefKind.POSTMARKET


def test_surface_export_uses_briefing_session_for_stale_scan_gate(
    tmp_path, monkeypatch, caplog,
):
    """장마감 다음 날 실행돼도 브리핑 발행·로그의 기준일은 완결 세션 날짜를 따른다."""
    import logging

    from stockbot.analysis.market_brief_store import MarketBriefStore
    from tests.unit.test_market_brief import _snapshot

    snap = _snapshot(generated="2026-08-20T20:10:00+00:00")  # KST 08-21 05:10
    snap["candidates"]["scan_mode"] = "CLOSE"
    snap["candidates"]["trading_date"] = "2026-08-18"
    snap["briefing_session"] = {
        "session_date": "2026-08-20",
        "basis": "LATEST_COMPLETED_KR_SESSION",
    }
    monkeypatch.setattr(
        surface_export,
        "build_surface_snapshot",
        lambda settings, now=None, allow_network_enrichment=True: snap,
    )

    with caplog.at_level(logging.INFO, logger="stockbot.surface.surface_export"):
        surface_export.export_surface_snapshot(
            _settings(tmp_path), dest=tmp_path / "observe" / "surface_snapshot.json"
        )

    assert MarketBriefStore(tmp_path / "state").catalog("2026-08-20").briefs == ()
    skips = [
        record
        for record in caplog.records
        if record.getMessage() == "market_brief_skipped_stale_scan_content"
    ]
    assert [record.session_date for record in skips] == ["2026-08-20"]


class _FakeKrHolidayCalendar:
    """주입용 거래일 캘린더 — 날짜별 ``is_open_day`` 판정을 고정한다(실 XKRX 의존 제거)."""

    def __init__(self, verdicts: dict[str, bool | None], *, raises: bool = False) -> None:
        self._verdicts = verdicts
        self._raises = raises
        self.asked: list[str] = []

    def is_open_day(self, yyyymmdd: str) -> bool | None:
        self.asked.append(yyyymmdd)
        if self._raises:
            raise RuntimeError("date out of calendar bounds")
        return self._verdicts.get(yyyymmdd)


def _holiday_snapshot(trading_date: str, *, generated: str):
    from tests.unit.test_market_brief import _snapshot

    snap = _snapshot(generated=generated)
    snap["candidates"]["scan_mode"] = "CLOSE"
    snap["candidates"]["trading_date"] = trading_date  # 같은 날짜 = 위 stale 게이트는 통과한다
    return snap


def test_surface_export_skips_brief_on_a_confirmed_non_trading_session(tmp_path, monkeypatch, caplog):
    """2026-08-17(광복절 대체공휴일) 회귀: 휴장일 세션 브리핑은 발행하지 않는다.

    앞의 stale 게이트는 "후보 거래일 ≠ 세션 날짜"만 본다. 휴장 평일에는 스캔이 실제로 그날 날짜로
    돌아 산출을 내므로 두 날짜가 같아 그 게이트를 통과하고, 순수 달력 날짜인 ``market_trading_date``
    가 휴장일을 세션으로 오인해 발행됐다(실물 PREMARKET 1 + POSTMARKET 3건). 발행 직전 캘린더로
    한 번 더 막는다.
    """
    import logging

    from stockbot.analysis.market_brief_store import MarketBriefStore

    snap = _holiday_snapshot("2026-08-17", generated="2026-08-17T00:10:00+00:00")  # KST 09:10
    calendar = _FakeKrHolidayCalendar({"20260817": False, "20260818": True})
    monkeypatch.setattr(
        surface_export,
        "build_surface_snapshot",
        lambda settings, now=None, allow_network_enrichment=True: snap,
    )
    monkeypatch.setattr(desk_readers, "_kr_holiday_calendar_or_none", lambda: calendar)

    with caplog.at_level(logging.INFO, logger="stockbot.surface.surface_export"):
        surface_export.export_surface_snapshot(
            _settings(tmp_path), dest=tmp_path / "observe" / "surface_snapshot.json"
        )

    assert MarketBriefStore(tmp_path / "state").catalog("2026-08-17").briefs == ()
    skips = [r for r in caplog.records if r.getMessage() == "market_brief_skipped_non_trading_session"]
    assert [r.session_date for r in skips] == ["2026-08-17"]
    assert [r.kind for r in skips] == [BriefKind.POSTMARKET.value]
    assert calendar.asked == ["20260817"]

    # 다음 거래일(개장 확정)은 그대로 발행된다 — 게이트가 과차단이 아님을 같은 캘린더로 고정.
    open_snap = _holiday_snapshot("2026-08-18", generated="2026-08-18T00:10:00+00:00")
    monkeypatch.setattr(
        surface_export,
        "build_surface_snapshot",
        lambda settings, now=None, allow_network_enrichment=True: open_snap,
    )
    surface_export.export_surface_snapshot(
        _settings(tmp_path), dest=tmp_path / "observe" / "surface_snapshot.json"
    )
    (brief,) = MarketBriefStore(tmp_path / "state").catalog("2026-08-18").briefs
    assert brief.kind is BriefKind.POSTMARKET


@pytest.mark.parametrize(
    "calendar_factory",
    [
        pytest.param(lambda: _FakeKrHolidayCalendar({"20260817": None}), id="unknown"),
        pytest.param(lambda: None, id="calendar-unavailable"),
        pytest.param(lambda: _FakeKrHolidayCalendar({}, raises=True), id="lookup-raises"),
    ],
)
def test_surface_export_still_publishes_when_the_trading_day_is_not_confirmed_closed(
    tmp_path, monkeypatch, calendar_factory,
):
    """확정 휴장(``is False``)만 차단한다 — 모름·미가용·조회예외는 기존 발행 동작을 유지한다.

    조회 예외까지 흡수하는 이유: XKRX 세션 범위는 구성 시점 기준 ±1년이라 장수 프로세스가 경계를
    넘으면 ``DateOutOfBounds`` 가 나는데, 전파시키면 브리핑 한 건 때문에 표면 스냅샷 전체를 잃는다.
    """
    from stockbot.analysis.market_brief_store import MarketBriefStore

    snap = _holiday_snapshot("2026-08-17", generated="2026-08-17T00:10:00+00:00")
    monkeypatch.setattr(
        surface_export,
        "build_surface_snapshot",
        lambda settings, now=None, allow_network_enrichment=True: snap,
    )
    monkeypatch.setattr(desk_readers, "_kr_holiday_calendar_or_none", calendar_factory)

    surface_export.export_surface_snapshot(
        _settings(tmp_path), dest=tmp_path / "observe" / "surface_snapshot.json"
    )

    (brief,) = MarketBriefStore(tmp_path / "state").catalog("2026-08-17").briefs
    assert brief.kind is BriefKind.POSTMARKET


def test_market_briefs_section_marks_a_confirmed_non_trading_session(tmp_path, monkeypatch):
    """이미 원장에 남은 **휴장일 오발행**을 이력에서 정상 세션처럼 보이지 않게 한다(additive).

    발행 게이트는 앞으로를 막지만 2026-08-17 실물 4건은 원장에 남는다(삭제 금지). 소비자가 구분할
    수 있도록 선택 날짜와 이력 날짜에 확정 휴장 여부를 실어 준다 — 기존 키는 하나도 바꾸지 않는다.
    """
    from stockbot.analysis.market_brief_store import MarketBriefStore
    from tests.unit.test_market_brief import _snapshot

    store = MarketBriefStore(tmp_path)
    store.append(_snapshot(), BriefKind.PREMARKET, session_date="2026-08-17")  # 휴장일 오발행
    store.append(
        _snapshot(generated="2026-08-18T02:10:00+00:00"),
        BriefKind.INTRADAY,
        session_date="2026-08-18",
    )
    monkeypatch.setattr(
        desk_readers,
        "_kr_holiday_calendar_or_none",
        lambda: _FakeKrHolidayCalendar({"20260817": False, "20260818": True}),
    )

    holiday = surface_export.build_market_briefs_section(tmp_path, session_date="2026-08-17")
    assert holiday["non_trading_session"] is True
    assert holiday["non_trading_dates"] == ["2026-08-17"]
    assert holiday["kinds"]["PREMARKET"]["status"] == "PRODUCED"  # 사실은 그대로 보존
    assert holiday["status"] == "VALID"
    assert sorted(holiday["available_dates"]) == ["2026-08-17", "2026-08-18"]

    trading = surface_export.build_market_briefs_section(tmp_path, session_date="2026-08-18")
    assert trading["non_trading_session"] is False
    assert trading["non_trading_dates"] == ["2026-08-17"]  # 이력의 그 날짜는 계속 표식


@pytest.mark.parametrize(
    "calendar_factory",
    [
        pytest.param(lambda: _FakeKrHolidayCalendar({"20260817": None}), id="unknown"),
        pytest.param(lambda: None, id="calendar-unavailable"),
        pytest.param(lambda: _FakeKrHolidayCalendar({}, raises=True), id="lookup-raises"),
    ],
)
def test_market_briefs_section_does_not_fabricate_a_non_trading_flag(
    tmp_path, monkeypatch, calendar_factory,
):
    """모름·미가용·조회예외는 False — 확정 휴장(``is False``)만 True 다(날조 0)."""
    from stockbot.analysis.market_brief_store import MarketBriefStore
    from tests.unit.test_market_brief import _snapshot

    MarketBriefStore(tmp_path).append(
        _snapshot(), BriefKind.PREMARKET, session_date="2026-08-17",
    )
    monkeypatch.setattr(desk_readers, "_kr_holiday_calendar_or_none", calendar_factory)

    section = surface_export.build_market_briefs_section(tmp_path, session_date="2026-08-17")
    assert section["non_trading_session"] is False
    assert section["non_trading_dates"] == []


def test_market_briefs_section_reads_the_real_exchange_calendar_for_2026_08_17(tmp_path):
    """회귀 앵커: 주입 없이 **실 XKRX** 로도 광복절 대체공휴일이 비거래일로 표시된다."""
    from stockbot.analysis.market_brief_store import MarketBriefStore
    from tests.unit.test_market_brief import _snapshot

    MarketBriefStore(tmp_path).append(
        _snapshot(), BriefKind.PREMARKET, session_date="2026-08-17",
    )

    section = surface_export.build_market_briefs_section(tmp_path, session_date="2026-08-17")
    assert section["non_trading_session"] is True
    assert section["non_trading_dates"] == ["2026-08-17"]


def test_surface_export_holiday_calendar_is_constructed_once_per_process(monkeypatch):
    """XKRX 구성은 첫 호출에 수 초 — 60초 주기 export 가 매번 재구성하면 안 된다(미가용도 1회)."""
    builds = {"n": 0}

    def _build():
        builds["n"] += 1
        return None

    monkeypatch.setattr(desk_readers, "xkrx_calendar_or_none", _build)
    monkeypatch.setattr(desk_readers, "_kr_holiday_calendar", None)
    monkeypatch.setattr(desk_readers, "_kr_holiday_calendar_built", False)

    assert surface_export._kr_holiday_calendar_or_none() is None
    assert surface_export._kr_holiday_calendar_or_none() is None
    assert builds["n"] == 1
    assert surface_export._kr_confirmed_non_trading_session("2026-08-17") is False


def test_surface_export_can_reproject_without_creating_market_brief(tmp_path, monkeypatch):
    from stockbot.analysis.market_brief_store import MarketBriefStore
    from tests.unit.test_market_brief import _snapshot

    snap = _snapshot()
    snap["candidates"]["scan_mode"] = "INTRADAY"
    monkeypatch.setattr(
        surface_export,
        "build_surface_snapshot",
        lambda settings, now=None, allow_network_enrichment=True: snap,
    )

    surface_export.export_surface_snapshot(
        _settings(tmp_path),
        dest=tmp_path / "observe" / "surface_snapshot.json",
        allow_network_enrichment=False,
        archive_market_brief=False,
    )

    assert MarketBriefStore(tmp_path / "state").catalog("2026-07-30").briefs == ()


def test_local_surface_refresh_refuses_current_live_writer(tmp_path) -> None:
    now = surface_export.utc_now()
    make_heartbeat_writer(str(tmp_path / "state"), "observe", env="paper")(
        1, "running"
    )

    with pytest.raises(surface_export.SurfaceWriterActiveError):
        surface_export.export_surface_snapshot(
            _settings(tmp_path),
            now=now,
            dest=tmp_path / "observe" / "surface_snapshot.json",
            allow_network_enrichment=False,
            archive_market_brief=False,
            require_inactive_writer=True,
        )


def test_local_surface_refresh_refuses_held_cross_process_writer_lock(tmp_path) -> None:
    destination = tmp_path / "observe" / "surface_snapshot.json"
    lock_path = surface_export.surface_snapshot_lock_path(destination)
    lock_path.parent.mkdir(parents=True, exist_ok=True)
    with lock_path.open("a+", encoding="utf-8") as lock_file:
        assert try_lock_exclusive(lock_file, nonblocking=True)
        with pytest.raises(surface_export.SurfaceWriterActiveError):
            surface_export.export_surface_snapshot(
                _settings(tmp_path),
                dest=destination,
                allow_network_enrichment=False,
                archive_market_brief=False,
                require_inactive_writer=True,
            )


def test_surface_finalize_is_idempotent_for_derived_metadata(tmp_path):
    snapshot = surface_export.build_surface_snapshot(
        _settings(tmp_path), now=_NOW, allow_network_enrichment=False
    )
    first_id = snapshot["snapshot_id"]

    surface_export._finalize_surface_snapshot(snapshot)

    assert snapshot["snapshot_id"] == first_id


def test_build_surface_snapshot_reads_durable_intake_summary(tmp_path):
    from stockbot.scenario.scenario_intake import scenarios_from_candidates
    from stockbot.shared.contracts.candidate_schema import (
        CandidateItem,
        EngineFamilyScores,
        KeyLevels,
    )

    def _cand(symbol):
        return CandidateItem(
            symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
            swing_context_score=80.0, candidate_types=("SWING_BREAKOUT",),
            engine_family_scores=EngineFamilyScores(),
            allowed_playbooks=("SWING_BREAKOUT",), key_levels=KeyLevels(support=90.0),
            activation_required=(), risk_flags=(), engine_votes=(), style="SWING",
            scenario_entry=100.0, scenario_stop=90.0, scenario_target=130.0,
            scan_strategy="SCREENER_X", entry_strategy="BREAK_WAIT", invalidation=(),
        )

    observe_dir = tmp_path / "observe"
    scenarios_from_candidates(
        [_cand("A"), _cand("B")], trading_date="2026-07-11", observe_dir=observe_dir
    )
    snap = surface_export.build_surface_snapshot(_settings(tmp_path), now=_NOW)
    assert snap["intake_funnel"]["candidates"] == 2
    assert snap["intake_funnel"]["converted"] == 2
    assert snap["intake_funnel"]["error"] is None


# ════════════ W0(대시보드): market_context 관통 — "오늘의 판"의 데이터 축 ════════════


def test_candidates_section_projects_market_context():
    """후보 파일 provenance 의 market_regime/market_context 가 표면에 도달한다(구 3키 화이트리스트가
    전부 드롭 — 감사 2026-07-17 최대 발견). 화이트리스트 명시 투영·원문 dict 통짜 전달 금지."""
    doc = {
        "created_at_utc": "2026-06-15T00:00:00+00:00",
        "candidates": [],
        "provenance": {
            "git_sha": "abc", "generator": "g", "run_id": "r",
            "market_regime": "DETERIORATING",
            "market_context": {
                "asof_session": "2026-07-17",
                "computed_at_utc": "2026-07-16T23:30:31+00:00",
                "data_sources": {
                    "investor_flow": "kis_market_investor(FHPTJ04040000)"
                },
                "kospi": {
                    "trend_state": "bull", "volatility_state": "panic",
                    "composite_regime": "bull_panic", "kr_flow_state": "neutral",
                    "flow_asof_session": "2026-07-16",
                    "flow_source": "kis",
                    "breadth_state": "narrow_strength", "advance_decline_ratio": 0.573,
                    "confidence": 0.571,
                    "secret_looking_extra": "DROP-ME",
                    "trend_metrics": {"ma200_dist_pct": 22.1, "ret_63d_pct": 14.3,
                                      "adx_14": 23.1, "vote": 3, "extra": "DROP"},
                    "vol_metrics": {"rv20_annual_pct": 79.8, "rv20_percentile": 98.3,
                                    "atr_pct": 7.82, "atr_percentile": 99.8},
                    "flow_metrics": {"foreign_net_z20": 0.28, "inst_net_z20": -1.01,
                                     "foreign_cum5_krw": -1.0e11, "foreign_cum20_krw": -4.06e13},
                },
                "kosdaq": None,
            },
        },
    }
    sec = surface_export.build_candidates_section(doc, "KR_CLOSE_20260717.json", now=_NOW)
    mc = sec["market_context"]
    assert mc["market_regime"] == "DETERIORATING"
    k = mc["kospi"]
    assert k["composite_regime"] == "bull_panic"
    assert k["trend"]["ma200_dist_pct"] == 22.1 and k["trend"]["vote"] == 3
    assert k["vol"]["rv20_percentile"] == 98.3
    assert k["flow"]["foreign_cum20_krw"] == -4.06e13
    assert k["flow_asof_session"] == "2026-07-16"
    assert k["flow_source"] == "kis"
    assert mc["data_sources"]["investor_flow"] == "kis_market_investor(FHPTJ04040000)"
    # O-3(거울): 봇 manage 실소비 유효 레짐 투영 — bull+panic → sideways·강등 축 ["vol"]
    # (화면 composite "bull_panic" vs 봇 사고 "sideways" 불일치 봉합·조건 SSOT = effective_demote_axes).
    assert k["effective_manage_regime"] == "sideways"
    assert k["effective_demoted_axes"] == ["vol"]
    assert mc["kosdaq"] is None  # 비-dict → honest None
    dumped = json.dumps(sec)
    assert "DROP-ME" not in dumped and '"extra"' not in dumped  # 화이트리스트 외 드롭


def test_market_flows_section_requires_exact_board_asof_and_provider_source():
    candidates = {
        "freshness": "fresh",
        "market_context": {
            "computed_at_utc": "2026-07-30T00:05:00+00:00",
            "data_sources": {"investor_flow": "kis_market_investor(FHPTJ04040000)"},
            "kospi": {
                "kr_flow_state": "foreign_accum", "flow_asof_session": "2026-07-29",
                "flow_source": "kis",
                "flow": {"foreign_net_z20": 1.2, "inst_net_z20": 0.4,
                         "foreign_cum5_krw": 1.0e12, "foreign_cum20_krw": 2.0e12},
            },
            "kosdaq": None,
        },
    }

    section = surface_export.build_market_flows_section(candidates)

    assert section["status"] == "VALID"
    assert section["source"] == "KOSPI:kis"
    assert section["as_of"] == "2026-07-29"
    assert section["rows"] == [{
        "board": "KOSPI", "state": "foreign_accum",
        "flow_asof_session": "2026-07-29",
        "source": "kis",
        "foreign_net_z20": 1.2, "inst_net_z20": 0.4,
        "foreign_cum5_krw": 1.0e12, "foreign_cum20_krw": 2.0e12,
    }]

    missing_asof = {
        **candidates,
        "market_context": {
            **candidates["market_context"],
            "kospi": {**candidates["market_context"]["kospi"], "flow_asof_session": None},
        },
    }
    unsupported = surface_export.build_market_flows_section(missing_asof)
    assert unsupported["status"] == "UNSUPPORTED"
    assert unsupported["rows"] == []
    assert "as-of" in unsupported["blank_reason"]


def test_surface_snapshot_exposes_unavailable_market_flows_as_unsupported(tmp_path):
    snapshot = surface_export.build_surface_snapshot(
        _settings(tmp_path), now=_NOW, allow_network_enrichment=False
    )

    assert snapshot["market_flows"]["rows"] == []
    assert snapshot["market_flows"]["health"] == "UNSUPPORTED"
    assert snapshot["section_health"]["market_flows"] == "UNSUPPORTED"


def test_market_context_effective_regime_axes_branches():
    """O-3 분기: flow 단독 강등(["flow"])·무강등(=추세 그대로·빈 축)·bear 불변(빈 축)."""
    def _doc(trend, vol, flow):
        return {
            "created_at_utc": "2026-06-15T00:00:00+00:00", "candidates": [],
            "provenance": {"market_context": {"kospi": {
                "trend_state": trend, "volatility_state": vol, "kr_flow_state": flow,
            }, "kosdaq": None}},
        }
    k = surface_export.build_candidates_section(
        _doc("bull", "calm", "foreign_distrib"), "f.json", now=_NOW)["market_context"]["kospi"]
    assert k["effective_manage_regime"] == "sideways" and k["effective_demoted_axes"] == ["flow"]
    k = surface_export.build_candidates_section(
        _doc("bull", "normal", "neutral"), "f.json", now=_NOW)["market_context"]["kospi"]
    assert k["effective_manage_regime"] == "bull" and k["effective_demoted_axes"] == []
    k = surface_export.build_candidates_section(
        _doc("bear", "panic", "foreign_distrib"), "f.json", now=_NOW)["market_context"]["kospi"]
    assert k["effective_manage_regime"] == "bear" and k["effective_demoted_axes"] == []


def test_candidates_section_market_context_absent_is_honest_blank():
    doc = {"created_at_utc": "2026-06-15T00:00:00+00:00", "candidates": []}
    sec = surface_export.build_candidates_section(doc, "f.json", now=_NOW)
    assert sec["market_context"]["kospi"] is None
    assert sec["market_context"]["blank_reason"]


# ── W6-e 시장 내부지표 투영(생산자 → 표면) ───────────────────────────────────
# 화이트리스트가 **명시**라 새 축은 여기 등재되기 전까지 파일에 값이 있어도 화면까지 못 간다
# (§3-O 생산자만 만들고 끝내지 않기). 세 board 필드 + 형제 블록 2종을 함께 잠근다.

_W6E_BOARD_INTERNALS = {
    "session": "20260903", "member_count": 900, "advances": 400, "declines": 460,
    "unchanged": 40, "advance_decline_ratio": 0.87, "net_advance_pct": -6.98,
    "net_advance_pct_ma": -2.5, "smoothing_sessions": 10, "smoothing_sessions_used": 10,
    "above_ma20_pct": 41.2, "above_ma20_counted": 890,
    "above_ma50_pct": 35.0, "above_ma50_counted": 888,
    "above_ma200_pct": 27.006, "above_ma200_counted": 870,
    "high_low_window": 252, "new_high_count": 5, "new_low_count": 31,
    "new_high_low_counted": 860, "new_high_pct": 0.581, "new_low_pct": 3.605,
    "net_new_high_pct": -3.023, "nh_nl_ratio": 0.161,
    "symbols_seen": 960, "absent_at_session": 60, "ad_missing_prior": 4,
    "ad_corporate_action_suspect": 1, "corporate_action_suspect": 3,
    "concentration_hhi": 0.129512, "blank_reasons": ["ma200:SHORT_WINDOW"],
}


def _w6e_doc():
    return {
        "created_at_utc": "2026-06-15T00:00:00+00:00", "candidates": [],
        "provenance": {"market_context": {
            "asof_session": "20260903",
            "kospi": {
                "trend_state": "bull", "volatility_state": "normal",
                "composite_regime": "bull", "above_ma200_pct": 27.006,
                "concentration_hhi": 0.129512, "index_up_breadth_down": False,
            },
            "kosdaq": None,
            "breadth_internals": {
                "requested_anchor": "20260904", "effective_anchor": "20260903",
                "window_sessions": 253, "symbols_scanned": 2716,
                "symbols_with_anchor_bar": 900, "source": "market_ohlcv_cache",
                "stale": True, "blank_reason": None,
                "measurement_contract": {
                    "metric": "rank_ic_spearman", "horizon_days": 21,
                    "basis": "NEXT_OPEN_TO_CLOSE", "observation_unit": "MONTH",
                    "min_observations": 12, "min_abs_t": 2.0,
                },
                "boards": {"KOSPI": dict(_W6E_BOARD_INTERNALS)},
            },
            "unsupported_axes": {"vkospi": "KIS 변동성지수 TR 미배선"},
        }},
    }


def test_market_context_projects_the_three_breadth_board_fields():
    """생산자가 채우기 시작한 3축이 board 투영에 실린다. bool 축은 숫자로 변환되지 않는다."""
    k = surface_export.build_candidates_section(
        _w6e_doc(), "f.json", now=_NOW)["market_context"]["kospi"]

    assert k["above_ma200_pct"] == 27.006
    assert k["concentration_hhi"] == 0.129512
    assert k["index_up_breadth_down"] is False   # False 이지 0.0/None 이 아니다


def test_market_context_projects_breadth_internals_with_denominators():
    """비율만 옮기면 화면이 모집단을 말할 수 없다 — 각 비율의 분모가 같이 나가는지 잠근다."""
    mc = surface_export.build_candidates_section(
        _w6e_doc(), "f.json", now=_NOW)["market_context"]
    bi = mc["breadth_internals"]

    assert bi["effective_anchor"] == "20260903" and bi["requested_anchor"] == "20260904"
    assert bi["stale"] is True and bi["window_sessions"] == 253
    assert bi["measurement_contract"]["min_abs_t"] == 2.0
    board = bi["boards"]["KOSPI"]
    for pct_key, counted_key in (
        ("above_ma20_pct", "above_ma20_counted"),
        ("above_ma50_pct", "above_ma50_counted"),
        ("above_ma200_pct", "above_ma200_counted"),
    ):
        assert board[pct_key] is not None and board[counted_key] is not None
    assert board["new_high_low_counted"] == 860 and board["advances"] == 400
    assert board["concentration_hhi"] == 0.129512
    assert board["blank_reasons"] == ["ma200:SHORT_WINDOW"]
    assert mc["unsupported_axes"] == {"vkospi": "KIS 변동성지수 TR 미배선"}


def test_market_context_breadth_internals_absent_stays_none_not_empty():
    """구 스냅샷(축 부재)과 "산출됐는데 비었다"를 화면이 구분할 수 있게 키는 늘 있고 값은 None."""
    doc = {
        "created_at_utc": "2026-06-15T00:00:00+00:00", "candidates": [],
        "provenance": {"market_context": {"kospi": {"composite_regime": "bull"}, "kosdaq": None}},
    }
    mc = surface_export.build_candidates_section(doc, "f.json", now=_NOW)["market_context"]

    assert mc["breadth_internals"] is None and mc["unsupported_axes"] is None
    assert mc["kospi"]["above_ma200_pct"] is None
    assert mc["kospi"]["index_up_breadth_down"] is None


def test_market_context_breadth_internals_nan_does_not_crash_json():
    """손상 파일의 리터럴 NaN 이 새 블록으로 새어 /api/surface 전 패널을 500 으로 만들지 않는다."""
    import json as _json

    doc = _w6e_doc()
    board = doc["provenance"]["market_context"]["breadth_internals"]["boards"]["KOSPI"]
    board["above_ma200_pct"] = float("nan")
    board["concentration_hhi"] = float("inf")
    sec = surface_export.build_candidates_section(doc, "f.json", now=_NOW)

    _json.dumps(sec, allow_nan=False)
    assert sec["market_context"]["breadth_internals"]["boards"]["KOSPI"]["above_ma200_pct"] is None


def test_candidates_items_carry_board():
    """후보의 board(KOSPI/KOSDAQ)가 드롭되지 않는다 — 보드별 레짐 귀속 표시 축."""
    doc = {
        "created_at_utc": "2026-06-15T00:00:00+00:00",
        "candidates": [
            {"rank": 1, "symbol": "005930", "context_score": 80.0, "board": "KOSPI",
             "engine_votes": []},
            {"rank": 2, "symbol": "247540", "context_score": 70.0, "board": "KOSDAQ",
             "engine_votes": []},
        ],
    }
    sec = surface_export.build_candidates_section(doc, "f.json", now=_NOW)
    assert [i["board"] for i in sec["items"]] == ["KOSPI", "KOSDAQ"]
    assert [t["board"] for t in sec["top"]] == ["KOSPI", "KOSDAQ"]


def test_market_context_nan_does_not_crash_json():
    """검수 MINOR: 손상 파일의 리터럴 NaN 이 _broken 게이트를 우회해도 _finite 가 봉합한다 —
    Starlette JSONResponse(allow_nan=False)가 500 을 내던 경로 차단(never-crash-JSON 불변식)."""
    import json as _json

    doc = {
        "created_at_utc": "2026-06-15T00:00:00+00:00", "candidates": [],
        "provenance": {"market_context": {"kospi": {
            "composite_regime": "bull_panic",
            "advance_decline_ratio": float("nan"), "confidence": float("inf"),
            "trend_metrics": {"adx_14": float("nan"), "vote": 3},
            "vol_metrics": {"rv20_annual_pct": float("nan")},
            "flow_metrics": {"foreign_cum20_krw": float("-inf")},
        }, "kosdaq": None}},
    }
    sec = surface_export.build_candidates_section(doc, "f.json", now=_NOW)
    # allow_nan=False 로 직렬화 가능해야(= NaN/inf 가 None 으로 봉합됨)
    _json.dumps(sec, allow_nan=False)
    k = sec["market_context"]["kospi"]
    assert k["advance_decline_ratio"] is None and k["confidence"] is None
    assert k["trend"]["adx_14"] is None and k["trend"]["vote"] == 3.0  # 유한값은 보존
    assert k["flow"]["foreign_cum20_krw"] is None


def test_market_context_blank_shapes_match():
    """검수 NIT: 3 blank 경로가 정상 경로와 같은 최상위 키(asof_session/computed_at_utc 포함).

    SH-8.9(2026-07-22): 3경로(doc=None·broken·doc 있으나 market_context 없음) 전부 이제 단일 함수
    ``_read_market_context``로 수렴(캐시 폴백 통합) — "source" 키도 정상 경로와 완전히 동일해졌다
    (이전엔 blank 전용 헬퍼가 별도로 6키만 반환해 정상 경로의 7번째 키[source]와 미묘하게 어긋났다).
    """
    normal_keys = {
        "market_regime", "asof_session", "computed_at_utc", "data_sources", "kospi", "kosdaq",
        # W6-e(2026-09-05): board 3필드 밖의 내부지표(분모 포함)와 UNSUPPORTED 각인도 같은 계약이다 —
        # blank 경로에서 키 자체가 빠지면 화면이 "축 없는 옛 스냅샷"과 "값이 없음"을 구분하지 못한다.
        "breadth_internals", "unsupported_axes",
        "source", "blank_reason",
    }
    none_doc = surface_export.build_candidates_section(None, None, now=_NOW)
    assert set(none_doc["market_context"]) == normal_keys
    broken = surface_export._broken_candidates_section("boom")
    assert set(broken["market_context"]) == normal_keys


# ════════════ W2: news_digest 투영 — 봇이 실참조한 뉴스만 ════════════


def test_candidates_section_projects_news_digest():
    doc = {
        "created_at_utc": "2026-06-15T00:00:00+00:00", "candidates": [],
        "provenance": {"news_digest": [
            {"symbol": "005930", "rank": 1, "title": "삼성전자 대규모 수주",
             "published_at": "2026-07-18T01:00:00+00:00",
             "tags": ["CATALYST_ORDER_WIN", "NEWS_VELOCITY_SURGE"]},
            {"symbol": "", "title": "심볼 없음 drop"},
            {"symbol": "000660", "title": ""},          # 제목 없음 drop
            "garbage",
            {"symbol": "247540", "rank": "x", "title": "T" * 300, "tags": "notalist"},
        ]},
    }
    sec = surface_export.build_candidates_section(doc, "f.json", now=_NOW)
    rows = sec["news_digest"]
    assert [r["symbol"] for r in rows] == ["005930", "247540"]
    assert rows[0]["tags"] == ["CATALYST_ORDER_WIN", "NEWS_VELOCITY_SURGE"]
    assert len(rows[1]["title"]) == 200 and rows[1]["rank"] is None and rows[1]["tags"] == []


def test_news_digest_absent_is_empty_list():
    sec = surface_export.build_candidates_section(
        {"created_at_utc": "2026-06-15T00:00:00+00:00", "candidates": []}, "f.json", now=_NOW)
    assert sec["news_digest"] == []
    assert surface_export.build_candidates_section(None, None, now=_NOW)["news_digest"] == []


def test_news_digest_title_cleaning_defends_old_files():
    """구파일(producer 정리 전)의 <b> 마크업·HTML 엔티티도 표시 전 제거."""
    doc = {"created_at_utc": "2026-06-15T00:00:00+00:00", "candidates": [],
           "provenance": {"news_digest": [
               {"symbol": "024110", "title": "<b>은행</b>권 &quot;하투&quot; 불붙나"}]}}
    sec = surface_export.build_candidates_section(doc, "f.json", now=_NOW)
    assert sec["news_digest"][0]["title"] == '은행권 "하투" 불붙나'


# ── 슬라이스 D: forecast_trace 화이트리스트 투영(표면 재계산 0) ───────────────────────────
def test_shadow_position_forecast_trace_passthrough_and_honest_none():
    rec = _shadow_pos_record("005930", last_seen=106.0)
    # 부재(구 book) = None(honest 미표시).
    assert surface_export._shadow_position_view(rec)["forecast_trace"] is None
    # 스탬프 존재 = 그대로 투영(재계산·필드 발명 0).
    tr = {"lean": "add", "score": 1.34, "n_axes": 3, "regime_bias": 0.4,
          "thesis_bias": 0.0, "catalyst_bias": 0.13, "sector_bias": -0.2, "at": "2026-07-19T01:00:00+00:00"}
    rec["last_forecast"] = tr
    assert surface_export._shadow_position_view(rec)["forecast_trace"] == tr
    # 파손(비dict) = None.
    rec["last_forecast"] = "corrupt"
    assert surface_export._shadow_position_view(rec)["forecast_trace"] is None


# ── DK-18 S7 A3: 포지션 슬리브 축(style_at_entry) ─────────────────────────────────────────
@pytest.mark.parametrize("style", ["DAY", "SWING"])
def test_shadow_position_projects_style_at_entry_and_sleeve(style):
    """원장의 진입 시점 style 이 표면 행에 원본 그대로 + 파생 sleeve/sleeve_source 로 도달한다."""
    rec = _shadow_pos_record("005930")
    rec["position"]["style_at_entry"] = style
    view = surface_export._shadow_position_view(rec)
    assert view["style_at_entry"] == style          # 원장 값 그대로(가공 0)
    assert view["sleeve"] == style
    assert view["sleeve_source"] == "style_at_entry"


def test_shadow_position_sleeve_absent_is_unknown_not_day():
    """구 book(필드 부재) → UNKNOWN/MISSING. 모르는 것을 DAY 로 접지 않는다(관리 사다리 오해석 방지)."""
    rec = _shadow_pos_record("005930")
    assert "style_at_entry" not in rec["position"]
    view = surface_export._shadow_position_view(rec)
    assert view["style_at_entry"] is None
    assert view["sleeve"] == "UNKNOWN"
    assert view["sleeve_source"] == "MISSING"


def test_shadow_position_sleeve_uses_entry_label_not_current_strategy_id():
    """슬리브는 **진입 시점** 라벨(``style_at_entry``) 소유 — 보유 중 리맵된 strategy_id 로
    덮어쓰지 않는다. 구 원장이 들고 있는 ``DAY`` 값도 그대로 읽는다(정정·삭제 0)."""
    from stockbot.strategies.strategy_spec import resolve_horizon, resolve_strategy_id
    rec = _shadow_pos_record("005930")
    rec["position"]["strategy_id"] = "S04_swing_breakout"
    rec["position"]["style_at_entry"] = "DAY"
    # 함정 증명: 현재 strategy_id 로 라벨을 만들면 SWING 이 나온다(= 원장 값이 위조됨).
    assert resolve_horizon(spec=resolve_strategy_id("S04_swing_breakout")) == "SWING"
    view = surface_export._shadow_position_view(rec)
    assert view["strategy_id"] == "S04_swing_breakout"
    assert view["sleeve"] == "DAY"          # 구 원장 값 그대로(SLEEVES 어휘에 아직 있다)
    assert view["sleeve_source"] == "style_at_entry"


def test_shadow_position_sleeve_unrecognized_value_keeps_source_name():
    """어휘 밖 값 → sleeve 만 UNKNOWN. 값이 있었는데 MISSING 이라 적어 부재로 위장하지 않는다."""
    rec = _shadow_pos_record("005930")
    rec["position"]["style_at_entry"] = "day-trade"
    view = surface_export._shadow_position_view(rec)
    assert view["style_at_entry"] == "day-trade"    # 원장 값 보존(정정·삭제 0)
    assert view["sleeve"] == "UNKNOWN"
    assert view["sleeve_source"] == "style_at_entry"


def test_shadow_position_core_book_row_keeps_core_sleeve():
    """CORE 장부 행이 같은 view 를 타면 CORE 로 나온다(SLEEVES 어휘 SSOT — DAY/SWING 로 강등 0)."""
    from stockbot.shared.contracts.candidate_schema import SLEEVES
    assert "CORE" in SLEEVES
    rec = _shadow_pos_record("005930")
    rec["position"]["style_at_entry"] = "CORE"
    view = surface_export._shadow_position_view(rec)
    assert view["sleeve"] == "CORE"
    assert view["sleeve_source"] == "style_at_entry"


def test_shadow_positions_section_rows_carry_sleeve_axis():
    """섹션 조립까지 관통(행 화이트리스트 통과 — 대시보드/서술이 읽는 실제 경로)."""
    rec = _shadow_pos_record("005930")
    rec["position"]["style_at_entry"] = "SWING"
    (row,) = surface_export.build_shadow_positions_section(
        {"positions": {"p1": rec}}
    )["rows"]
    assert (row["style_at_entry"], row["sleeve"], row["sleeve_source"]) == (
        "SWING", "SWING", "style_at_entry",
    )


# ── DK-18 S7 A3: 후보 items 매매 논리(thesis) 축 ──────────────────────────────────────────
def _thesis_candidate_doc() -> dict:
    """계약(CandidateItem.to_dict) 산출 그대로를 후보 파일 한 건으로 쓴다 — 필드명 드리프트 가드."""
    view = dataclasses.replace(
        _view("005930"),
        style="SWING",
        thesis_text="20일 신고가 눌림 후 재돌파 대기",
        thesis_state="WATCHING",
        thesis_days_tracked=3,
        expected_path="BREAK_AND_RUN",
        invalidation=("LOSE_TRIGGER_LEVEL",),
        do_not_chase_above=75000.0,
        ladder_leg1=71000.0,
        ladder_leg2=70200.0,
        ladder_leg_source="structure",
        eligible_sleeves=("DAY", "SWING"),
    )
    return {
        "created_at_utc": "2026-06-15T00:00:00+00:00",
        "candidates": [view.to_dict()],
    }


def test_build_candidates_section_projects_thesis_axis():
    sec = surface_export.build_candidates_section(
        _thesis_candidate_doc(), "KR_PREMARKET_20260615.json", now=_NOW
    )
    (item,) = sec["items"]
    assert item["thesis_text"] == "20일 신고가 눌림 후 재돌파 대기"
    assert item["thesis_state"] == "WATCHING"
    assert item["thesis_days_tracked"] == 3
    assert isinstance(item["thesis_days_tracked"], int)   # 계약 타입 보존(float 승격 0)
    assert item["expected_path"] == "BREAK_AND_RUN"
    assert item["invalidation"] == ["LOSE_TRIGGER_LEVEL"]
    assert item["do_not_chase_above"] == 75000.0
    assert (item["ladder_leg1"], item["ladder_leg2"]) == (71000.0, 70200.0)
    assert item["ladder_leg_source"] == "structure"


def test_build_candidates_section_eligible_sleeves_is_separate_axis_from_style():
    """style(단일 primary 셋업)과 eligible_sleeves(적격 sleeve 집합)는 별 축 — 하나로 접지 않는다."""
    sec = surface_export.build_candidates_section(
        _thesis_candidate_doc(), "KR_PREMARKET_20260615.json", now=_NOW
    )
    (item,) = sec["items"]
    assert item["style"] == "SWING"
    assert item["eligible_sleeves"] == ["DAY", "SWING"]


def test_build_candidates_section_thesis_axis_absent_is_blank_not_zero():
    """구 후보 파일(thesis 필드 전무) → 같은 키 집합 + None/빈 리스트. 0·"없음" 강등 0."""
    doc = {
        "created_at_utc": "2026-06-15T00:00:00+00:00",
        "candidates": [{"rank": 1, "symbol": "005930", "context_score": 82.0}],
    }
    sec = surface_export.build_candidates_section(doc, "old.json", now=_NOW)
    (item,) = sec["items"]
    for field in (
        "thesis_text", "thesis_state", "thesis_days_tracked", "expected_path",
        "do_not_chase_above", "ladder_leg1", "ladder_leg2", "ladder_leg_source",
    ):
        assert field in item and item[field] is None, field
    assert item["invalidation"] == []
    assert item["eligible_sleeves"] == []


def test_build_candidates_section_thesis_axis_rejects_corrupt_types():
    """손상 타입은 스냅샷에 새지 않는다(bool→int 오인·NaN→JSON 오염·비리스트 집합)."""
    doc = {
        "created_at_utc": "2026-06-15T00:00:00+00:00",
        "candidates": [{
            "rank": 1, "symbol": "005930", "context_score": 82.0,
            "thesis_text": 12345,                 # 문자열 아님
            "thesis_days_tracked": True,          # bool 은 int 하위형이지만 일수가 아님
            "do_not_chase_above": float("nan"),   # 비유한
            "invalidation": "LOSE_TRIGGER_LEVEL",  # 리스트 아님
            "eligible_sleeves": ["DAY", 7],       # 비문자열 원소
            "ladder_leg_source": ["structure"],
        }],
    }
    sec = surface_export.build_candidates_section(doc, "corrupt.json", now=_NOW)
    (item,) = sec["items"]
    assert item["thesis_text"] is None
    assert item["thesis_days_tracked"] is None
    assert item["do_not_chase_above"] is None
    assert item["invalidation"] == []
    assert item["eligible_sleeves"] == ["DAY"]
    assert item["ladder_leg_source"] is None
    json.dumps(sec)   # NaN 이 새면 여기서 값이 남는다


def test_build_candidates_section_thesis_axis_not_in_top_rows():
    """top 표는 기존 화이트리스트 그대로(A3 범위 = items). top 소비자 계약 무변경."""
    sec = surface_export.build_candidates_section(
        _thesis_candidate_doc(), "KR_PREMARKET_20260615.json", now=_NOW
    )
    (row,) = sec["top"]
    assert "thesis_text" not in row and "eligible_sleeves" not in row


def test_market_context_projects_posture_layer():
    """다층 국면(owner 2026-07-19): posture 라벨 + 단기 메트릭이 표면에 도달·부재는 honest None."""
    board = {
        "trend_state": "bull", "volatility_state": "panic", "composite_regime": "bull_panic",
        "posture": "correction_in_uptrend",
        "posture_metrics": {"ret_20d_pct": -19.8, "dd_from_high_60d_pct": -26.9,
                            "ma20_dist_pct": -16.5, "ma50_dist_pct": -14.0,
                            "short_state": "down", "extra": "DROP"},
    }
    doc = {
        "created_at_utc": "2026-07-19T00:00:00+00:00", "candidates": [],
        "provenance": {"git_sha": "a", "generator": "g", "run_id": "r",
                       "market_context": {"kospi": board, "kosdaq": {"trend_state": "bear"}}},
    }
    sec = surface_export.build_candidates_section(doc, "KR_CLOSE_20260719.json", now=_NOW)
    k = sec["market_context"]["kospi"]
    assert k["posture"] == "correction_in_uptrend"
    assert k["short"]["ret_20d_pct"] == -19.8
    assert k["short"]["dd_from_high_60d_pct"] == -26.9
    assert '"extra"' not in json.dumps(sec)  # 화이트리스트 외 드롭
    # posture 미산출(구 스냅샷/미분류) = None + short 전부 None(honest).
    kd = sec["market_context"]["kosdaq"]
    assert kd["posture"] is None
    assert kd["short"]["ret_20d_pct"] is None


# ------------------------------------- W0 오늘의 판: 같은 거래일 daily→intraday market_context 폴백
def test_market_context_falls_back_to_same_date_daily_scan(tmp_path):
    """market_context 는 daily 프로파일(PREMARKET/CLOSE)에서만 산출된다(설계). 최신 파일이 INTRADAY
    (미산출)여도 **같은 trading_date** 의 PREMARKET 산출분을 이식해 오늘의 판이 장중 내내 빈칸이
    되지 않아야 한다(2026-07-20 owner 실화면 실사고). 출처(scan_mode)는 정직 스탬프."""
    import os
    import time as _t

    st = _settings(tmp_path)
    cdir = tmp_path / "observe" / "candidates"
    cdir.mkdir(parents=True, exist_ok=True)
    mc = {"asof_session": "2026-07-18", "computed_at_utc": "2026-07-20T04:40:04+00:00",
          "kospi": {"composite_regime": "bull"}}
    write_json(cdir / "KR_PREMARKET_2026-07-20.json", {
        "trading_date": "2026-07-20", "scan_mode": "PREMARKET",
        "created_at_utc": "2026-07-20T04:40:04+00:00",
        "provenance": {"market_regime": "bull", "market_context": mc},
        "candidates": [],
    })
    _t.sleep(0.02)
    write_json(cdir / "KR_INTRADAY_2026-07-20.json", {
        "trading_date": "2026-07-20", "scan_mode": "INTRADAY",
        "created_at_utc": "2026-07-20T04:44:00+00:00",
        "provenance": {},  # INTRADAY = market_context 미산출(설계)
        "candidates": [],
    })
    # 최신 = INTRADAY 보장(mtime)
    os.utime(cdir / "KR_INTRADAY_2026-07-20.json")

    snap = surface_export.build_surface_snapshot(st, now=_NOW)
    sec = snap["candidates"]["market_context"]
    assert sec["blank_reason"] is None, "같은 날 PREMARKET 산출분이 있는데 빈칸"
    assert sec["asof_session"] == "2026-07-18"
    assert (sec.get("source") or {}).get("scan_mode") == "PREMARKET"  # 출처 정직 스탬프
    assert snap["candidates"]["latest_file"].startswith("KR_INTRADAY")  # 후보 자체는 최신 파일 유지


def test_market_context_never_crosses_trading_date(tmp_path):
    """폴백은 같은 trading_date 안에서만 — 전일 레짐을 오늘 판으로 위장하면 안 된다."""
    import os
    import time as _t

    st = _settings(tmp_path)
    cdir = tmp_path / "observe" / "candidates"
    cdir.mkdir(parents=True, exist_ok=True)
    write_json(cdir / "KR_PREMARKET_2026-07-17.json", {
        "trading_date": "2026-07-17", "scan_mode": "PREMARKET",
        "provenance": {"market_context": {"asof_session": "2026-07-16"}},
        "candidates": [],
    })
    _t.sleep(0.02)
    write_json(cdir / "KR_INTRADAY_2026-07-20.json", {
        "trading_date": "2026-07-20", "scan_mode": "INTRADAY",
        "provenance": {}, "candidates": [],
    })
    os.utime(cdir / "KR_INTRADAY_2026-07-20.json")

    snap = surface_export.build_surface_snapshot(st, now=_NOW)
    sec = snap["candidates"]["market_context"]
    assert sec["blank_reason"] is not None, "전일 market_context 가 오늘 판으로 위장됨"


# ------------------------------------- SH-8.9: 스캔-비의존 지수 캐시 폴백 (owner 2026-07-22)
def _write_fallback_file(tmp_path, *, kospi_trend="bull") -> None:
    """market_context_builder.refresh_market_context_cache_fallback 산출물 형태를 직접 write
    (그 함수 자체의 정확성은 test_market_context_builder.py 소관 — 여기는 소비 측만 검증)."""
    from stockbot.shared.paths import market_context_fallback_path

    fb = {
        "asof_session": "2026-07-22",
        "computed_at_utc": "2026-07-22T00:05:00+00:00",
        "kospi": {"microstructure": "unknown", "confidence": 2 / 7, "trend_state": kospi_trend,
                   "volatility_state": "calm", "composite_regime": f"{kospi_trend}_calm"},
        "kosdaq": {"microstructure": "unknown", "confidence": 2 / 7, "trend_state": "sideways",
                    "volatility_state": "normal", "composite_regime": "sideways_normal"},
        "data_sources": {"index_regime": "krx_index_ohlcv"},
        "source_fingerprint": "kospi:20260721:270|kosdaq:20260721:266",
        "kospi_bar_count": 270,
        "kosdaq_bar_count": 266,
    }
    write_json(market_context_fallback_path(_state_dir(tmp_path)), fb)


def test_market_context_cache_fallback_used_when_no_candidate_file(tmp_path):
    """owner 결함 재현: 스캔이 한 번도 안 돌아(candidate 파일 0건) 재기동 직후여도 저장된 지수 캐시
    폴백이 있으면 "오늘의 판"이 빈칸이 아니라 실값으로 채워지고, 출처가 캐시 재계산임을 정직 스탬프."""
    st = _settings(tmp_path)
    _write_fallback_file(tmp_path)

    snap = surface_export.build_surface_snapshot(st, now=_NOW)
    sec = snap["candidates"]["market_context"]
    assert sec["blank_reason"] is None
    assert sec["kospi"]["trend_state"] == "bull"
    assert sec["kospi"]["volatility_state"] == "calm"
    assert sec["kospi"]["composite_regime"] == "bull_calm"
    assert sec["source"]["kind"] == "index_cache_fallback"
    assert sec["source"]["computed_at_utc"] == "2026-07-22T00:05:00+00:00"
    assert sec["source"]["kospi_bar_count"] == 270


def test_newer_market_context_fallback_replaces_stale_candidate_context(tmp_path):
    """봇 OFF로 후보 스캔이 멈춰도 더 최신 지수 캐시 레짐을 오래된 후보 레짐이 가리지 않는다."""
    st = _settings(tmp_path)
    _write_fallback_file(tmp_path, kospi_trend="bull")
    cdir = tmp_path / "observe" / "candidates"
    cdir.mkdir(parents=True, exist_ok=True)
    write_json(cdir / "KR_CLOSE_2026-06-15.json", {
        "trading_date": "2026-06-15",
        "scan_mode": "CLOSE",
        "provenance": {"market_context": {
            "asof_session": "2026-06-13",
            "computed_at_utc": "2026-06-13T07:00:00+00:00",
            "kospi": {"trend_state": "bear", "volatility_state": "panic",
                      "composite_regime": "bear_panic"},
            "kosdaq": {"trend_state": "bear", "volatility_state": "panic",
                       "composite_regime": "bear_panic"},
        }},
        "candidates": [],
    })

    sec = surface_export.build_surface_snapshot(st, now=_NOW)["candidates"]["market_context"]

    assert sec["asof_session"] == "2026-07-22"
    assert sec["kospi"]["trend_state"] == "bull"
    assert sec["source"]["kind"] == "index_cache_fallback"


def test_market_context_cache_fallback_used_when_candidate_has_no_context(tmp_path):
    """후보 파일은 있지만(스캔은 돌았지만) market_context 가 전혀 없을 때(INTRADAY 뿐이고 같은 날
    daily 산출분도 없을 때)도 폴백이 개입한다 — _read_latest_candidate 의 daily-relay 폴백과 SH-8.9
    캐시 폴백이 순서대로(파일 우선 → 캐시 재계산) 작동."""
    st = _settings(tmp_path)
    cdir = tmp_path / "observe" / "candidates"
    cdir.mkdir(parents=True, exist_ok=True)
    write_json(cdir / "KR_INTRADAY_2026-07-22.json", {
        "trading_date": "2026-07-22", "scan_mode": "INTRADAY",
        "provenance": {}, "candidates": [],
    })
    _write_fallback_file(tmp_path)

    snap = surface_export.build_surface_snapshot(st, now=_NOW)
    sec = snap["candidates"]["market_context"]
    assert sec["blank_reason"] is None
    assert sec["kospi"]["trend_state"] == "bull"
    assert sec["source"]["kind"] == "index_cache_fallback"
    # 후보 자체는 진짜 스캔 파일 유지(폴백은 market_context 만 대체 — 위조 아님).
    assert snap["candidates"]["latest_file"] == "KR_INTRADAY_2026-07-22.json"


def test_market_context_cache_fallback_used_when_candidate_context_is_hollow(tmp_path):
    """⚠️ 실사고 재현(2026-07-22): 후보 파일이 market_context **키는 갖되 값이 전부 None 인 껍데기**를
    실었을 때도 폴백이 개입해야 한다.

    기존 폴백은 ``mc is None`` 만 검사해 이 경우를 "값이 있다"로 오판하고 껍데기를 그대로 화면에
    투영했다. 폴백 파일은 바로 옆에서 정상 로드되는데도 쓰이지 않아, owner 화면의 "오늘의 판"이
    봇 재기동 후에도 계속 빈칸이었다. 위 두 테스트가 **키 부재**만 덮고 있어 이 구멍이 통과했다.
    """
    st = _settings(tmp_path)
    cdir = tmp_path / "observe" / "candidates"
    cdir.mkdir(parents=True, exist_ok=True)
    write_json(cdir / "KR_INTRADAY_2026-07-22.json", {
        "trading_date": "2026-07-22", "scan_mode": "INTRADAY", "candidates": [],
        "provenance": {
            # 실제 사고 데이터 모양 그대로 — 7키가 다 있으나 board 값이 전부 비어 있다.
            "market_regime": None,
            "market_context": {
                "market_regime": None, "asof_session": None, "computed_at_utc": None,
                "kospi": {}, "kosdaq": {},
            },
            "market_context_source": {
                "file": "KR_PREMARKET_2026-07-22.json", "scan_mode": "PREMARKET",
                "created_at_utc": "2026-07-21T23:44:22+00:00",
            },
        },
    })
    _write_fallback_file(tmp_path)

    snap = surface_export.build_surface_snapshot(st, now=_NOW)
    sec = snap["candidates"]["market_context"]

    assert sec["kospi"]["composite_regime"] == "bull_calm"
    # 출처도 껍데기가 가리키던 PREMARKET 파일이 아니라 폴백으로 정직하게 바뀌어야 한다.
    assert sec["source"]["kind"] == "index_cache_fallback"
    assert sec["source"]["kospi_bar_count"] == 270


def test_market_context_hollow_detector_keeps_real_scan_values(tmp_path):
    """껍데기 판정이 **실값 스캔 산출까지 폴백으로 덮어쓰면 안 된다**(SH-8.9 우선순위 설계 유지).

    한 board 만 실값이어도 스캔 산출로 취급한다 — 폴백은 '표시할 판이 아예 없을 때'의 수단이다.
    """
    st = _settings(tmp_path)
    cdir = tmp_path / "observe" / "candidates"
    cdir.mkdir(parents=True, exist_ok=True)
    write_json(cdir / "KR_INTRADAY_2026-07-22.json", {
        "trading_date": "2026-07-22", "scan_mode": "INTRADAY", "candidates": [],
        "provenance": {"market_context": {
            "kospi": {"trend_state": "bear", "composite_regime": "bear_elevated"},
            "kosdaq": {},   # 한쪽이 비어도 스캔 산출이다
        }},
    })
    _write_fallback_file(tmp_path)

    sec = surface_export.build_surface_snapshot(st, now=_NOW)["candidates"]["market_context"]

    assert sec["kospi"]["composite_regime"] == "bear_elevated"   # 폴백(bull_calm)이 아니다
    assert (sec.get("source") or {}).get("kind") != "index_cache_fallback"


def test_market_context_candidate_file_takes_priority_over_cache_fallback(tmp_path):
    """후보 파일에 실제 market_context 가 있으면(스캔 시점 사실) 캐시 폴백보다 항상 우선한다."""
    st = _settings(tmp_path)
    cdir = tmp_path / "observe" / "candidates"
    cdir.mkdir(parents=True, exist_ok=True)
    scan_mc = {"asof_session": "2026-07-22", "computed_at_utc": "2026-07-22T05:00:00+00:00",
               "kospi": {"trend_state": "bear", "composite_regime": "bear_panic"}}
    write_json(cdir / "KR_PREMARKET_2026-07-22.json", {
        "trading_date": "2026-07-22", "scan_mode": "PREMARKET",
        "provenance": {"market_context": scan_mc}, "candidates": [],
    })
    _write_fallback_file(tmp_path, kospi_trend="bull")  # 폴백은 다른 값 — 우선순위 검증용 미끼

    snap = surface_export.build_surface_snapshot(st, now=_NOW)
    sec = snap["candidates"]["market_context"]
    assert sec["kospi"]["trend_state"] == "bear"  # 스캔값 우선(폴백 무시)
    assert sec["source"] is None  # 직접 산출(daily 파일이 최신) — 폴백 스탬프 없음


def test_market_context_cache_fallback_absent_stays_honest_blank(tmp_path):
    """폴백 파일도 없으면(캐시 warmup 전) 기존과 동일하게 honest blank(위조 없음)."""
    st = _settings(tmp_path)
    snap = surface_export.build_surface_snapshot(st, now=_NOW)
    sec = snap["candidates"]["market_context"]
    assert sec["kospi"] is None
    assert sec["blank_reason"] is not None
    assert sec["source"] is None


# -------------------------------------------- 실시간 미국 지수선물(표시 전용·TTL 캐시·fail-soft)
def test_us_futures_live_ttl_and_failsoft(monkeypatch):
    """①성공 rows 캐시 ②TTL 내 재호출 없음 ③실패 시 마지막 성공값 유지(정직 나이) ④무이력 실패 = blank."""
    calls = {"n": 0}

    def _fake_fetch():
        calls["n"] += 1
        return [{"symbol": "ES=F", "label": "S&P500 선물", "current": 7500.0,
                 "prev_close": 7490.0, "change_pct": 0.13}]

    # 캐시 초기화
    surface_export._us_futures_cache.update(at_mono=None, rows=None, fetched_at_utc=None)

    r1 = surface_export._us_futures_live(fetch_fn=_fake_fetch)
    assert r1["rows"][0]["symbol"] == "ES=F" and r1["blank_reason"] is None
    assert calls["n"] == 1

    r2 = surface_export._us_futures_live(fetch_fn=_fake_fetch)   # TTL(90s) 내 — 재호출 없음
    assert calls["n"] == 1 and r2["rows"] == r1["rows"]

    # TTL 만료 후 실패 → 마지막 성공값 유지(빈칸 안 만듦)
    surface_export._us_futures_cache["at_mono"] = -1e9

    def _boom():
        calls["n"] += 1
        raise RuntimeError("yahoo down")

    r3 = surface_export._us_futures_live(fetch_fn=_boom)
    assert r3["rows"] == r1["rows"] and r3["blank_reason"] is None

    # 무이력 + 실패 = honest blank
    surface_export._us_futures_cache.update(at_mono=None, rows=None, fetched_at_utc=None)
    r4 = surface_export._us_futures_live(fetch_fn=_boom)
    assert r4["rows"] == [] and r4["blank_reason"] is not None


# ── SH-8.12 그룹 C: KIS 실시간 지수·업종이 **표면까지 실제로 흐르는지** ──────────────────────
# 판정 기준 = "provider 가 존재하는가"가 아니라 "스냅샷/대시보드/해석 입력이 그것을 읽는가".


class _StubIndexProvider:
    """KisIndexRealtimeProvider 의 3 메서드만 흉내내는 stub(네트워크 0)."""

    def __init__(self, index, kosdaq, sectors):
        self._index, self._kosdaq, self._sectors = index, kosdaq, sectors
        self.calls: list[str] = []

    def get_index(self):
        self.calls.append("index")
        return self._index

    def get_kosdaq_index(self):
        self.calls.append("kosdaq")
        return self._kosdaq

    def get_sectors(self):
        self.calls.append("sectors")
        return self._sectors


def _index_snapshot(*quotes, blank_reason=None, fetched_at="2026-06-15T03:00:00+00:00"):
    from stockbot.markets.kr.sources.kis_index_realtime import IndexSnapshot

    return IndexSnapshot(
        quotes=tuple(quotes),
        fetched_at_utc=fetched_at if quotes else None,
        source="kis",
        blank_reason=None if quotes else (blank_reason or "테스트 빈값"),
    )


def _quote(code, name, current, change=1.0, change_pct=0.5):
    from stockbot.markets.kr.sources.kis_index_realtime import IndexQuote

    return IndexQuote(code=code, name=name, current=current, change=change, change_pct=change_pct)


def test_kr_index_live_projects_values_with_observation_time(tmp_path):
    """값과 ``fetched_at_utc`` 는 **항상 같이** 나간다 — 화면이 값의 나이를 알아야 한다."""
    provider = _StubIndexProvider(
        index=_index_snapshot(_quote("0001", "종합", 6747.95), _quote("2001", "KOSPI200", 1073.39)),
        kosdaq=_index_snapshot(_quote("1001", "종합", 753.34)),
        sectors=_index_snapshot(_quote("0002", "대형주", 800.0)),
    )
    section = surface_export._kr_index_live(_settings(tmp_path), provider=provider)

    assert provider.calls == ["index", "kosdaq", "sectors"]
    assert [r["name"] for r in section["index"]["rows"]] == ["종합", "KOSPI200"]
    assert section["kosdaq"]["rows"][0]["current"] == 753.34   # 코스닥 실시간 배선(753 대 = 코스닥)
    assert section["sectors"]["rows"][0]["name"] == "대형주"
    for block in ("index", "kosdaq", "sectors"):
        assert section[block]["fetched_at_utc"] is not None
        assert section[block]["blank_reason"] is None
        assert section[block]["source"] == "kis"


def test_kr_index_live_projects_suspect_verdict_with_raw_values(tmp_path):
    """KP-4.4c: 등락률 타당성 판정이 행 단위로 표면까지 간다(원값 보존 · 행 삭제 없음).

    화면(desk 통합 지수 보드·업종 표)은 이 두 필드로 "수치 대신 사유"를 낸다 — 투영에서 빠지면
    가드가 있어도 화면은 계속 의심값을 사실처럼 띄운다(생산자만 있고 소비자 0 = 없는 것과 같다).
    """
    from stockbot.markets.kr.sources.kis_index_realtime import IndexQuote

    suspect = IndexQuote(
        code="0001", name="종합", current=6595.45, change=1001.89, change_pct=17.91,
        suspect=True, suspect_reason="등락률 타당성 실패 — 원값 +17.91%(지수 6595.45). 원값 보존",
    )
    # 교차검증 PASS + 범위 초과 = 보류가 아니라 주석(수치는 정상 표시) — 배타 필드도 함께 흐른다.
    noted = IndexQuote(
        code="2001", name="KOSPI200", current=1046.81, change=174.32, change_pct=19.98,
        plausibility_note="원값 +19.98% 는 역대 범위를 넘지만 KIS 일봉 캐시가 같은 값을 재현",
    )
    provider = _StubIndexProvider(
        index=_index_snapshot(suspect, noted),
        kosdaq=_index_snapshot(_quote("1001", "종합", 753.34)),
        sectors=_index_snapshot(_quote("0002", "대형주", 800.0)),
    )
    section = surface_export._kr_index_live(_settings(tmp_path), provider=provider)

    rows = section["index"]["rows"]
    assert len(rows) == 2                                   # suspect 행을 rows 에서 빼지 않는다
    assert rows[0]["suspect"] is True and "타당성 실패" in rows[0]["suspect_reason"]
    assert (rows[0]["current"], rows[0]["change_pct"]) == (6595.45, 17.91)   # 원값 그대로
    assert rows[0]["plausibility_note"] is None             # suspect 와 주석은 배타
    assert rows[1]["suspect"] is False and rows[1]["suspect_reason"] is None
    assert "재현" in rows[1]["plausibility_note"]
    assert section["kosdaq"]["rows"][0]["plausibility_note"] is None   # 정상 행엔 표식 없음
    # 섹션 봉투는 그대로다 — 전 행이 의심스러워도 "조회 실패"로 위장되지 않는다.
    assert section["index"]["fetched_at_utc"] is not None
    assert section["index"]["blank_reason"] is None


def test_kr_index_live_failure_is_honest_blank_not_silent_empty(tmp_path):
    """실패는 조용한 빈값이 아니라 사유 문자열로 드러난다(``x or {}`` 폴백 금지)."""
    provider = _StubIndexProvider(
        index=_index_snapshot(blank_reason="KIS 실시간 지수 조회 실패(KisApiError)."),
        kosdaq=_index_snapshot(blank_reason="KIS 종합지수 조회 실패(KisApiError)."),
        sectors=_index_snapshot(blank_reason="KIS 업종 시세 조회 실패(KisApiError)."),
    )
    section = surface_export._kr_index_live(_settings(tmp_path), provider=provider)
    for block in ("index", "kosdaq", "sectors"):
        assert section[block]["rows"] == []
        assert section[block]["fetched_at_utc"] is None      # 빈값엔 시각을 지어내지 않는다
        assert "실패" in section[block]["blank_reason"]


def test_build_surface_snapshot_includes_kr_index_live_section(tmp_path):
    """스냅샷 조립이 kr_index_live 섹션을 낸다 — 자격증명 없는 테스트 환경에선 honest blank."""
    snap = surface_export.build_surface_snapshot(_settings(tmp_path), now=_NOW)
    section = snap["kr_index_live"]
    assert set(section) >= {
        "index", "kosdaq", "sectors", "health", "source", "as_of",
        "blank_reason", "error_code",
    }
    for name in ("index", "kosdaq", "sectors"):
        block = section[name]
        assert block["rows"] == []
        assert block["blank_reason"]            # 왜 비었는지 항상 말한다
        assert block["fetched_at_utc"] is None


def test_build_surface_snapshot_can_refresh_durable_desk_without_network_enrichment(
    tmp_path, monkeypatch
):
    def forbidden(*_args, **_kwargs):
        raise AssertionError("network enrichment must not run")

    monkeypatch.setattr(surface_export, "_us_futures_live", forbidden)
    monkeypatch.setattr(surface_export, "_us_realtime_live", forbidden)
    monkeypatch.setattr(surface_export, "_kr_index_live", forbidden)
    monkeypatch.setattr(surface_export, "_kr_night_live", forbidden)

    snapshot = surface_export.build_surface_snapshot(
        _settings(tmp_path),
        now=datetime(2026, 7, 30, 1, 0, tzinfo=UTC),
        allow_network_enrichment=False,
    )

    assert snapshot["us_market"]["futures_live"]["status"] == "NOT_REQUESTED"
    assert snapshot["us_market"]["index_live"]["status"] == "NOT_REQUESTED"
    assert snapshot["us_market"]["sectors_live"]["status"] == "NOT_REQUESTED"
    assert snapshot["kr_index_live"]["status"] == "NOT_REQUESTED"
    assert snapshot["kr_night_live"]["status"] == "NOT_REQUESTED"
    assert snapshot["kr_night_live"]["tokenized"] == []
    assert snapshot["kr_night_live"]["blank_reason"]
    assert snapshot["company_analysis"]["status"] in {"EMPTY", "VALID", "PARTIAL"}

    path = surface_export.export_surface_snapshot(
        _settings(tmp_path),
        now=datetime(2026, 7, 30, 1, 0, tzinfo=UTC),
        dest=tmp_path / "durable_only_surface.json",
        allow_network_enrichment=False,
    )
    persisted = json.loads(path.read_text(encoding="utf-8"))
    assert persisted["kr_index_live"]["status"] == "NOT_REQUESTED"


def test_non_enrich_export_carries_prior_observed_network_axes(tmp_path, monkeypatch):
    """DK-1 회귀: one-shot(비-enrich) export 가 직전 스냅샷의 관측 축을 blank 로 되돌리지 않는다.

    실사고(2026-08-16 진단): 분석 job 의 export_surface_snapshot(allow_network_enrichment=False)
    이 워커가 방금 enrich 한 kr_index_live 등 5축을 NOT_REQUESTED 로 재작성해 데스크 시장판이
    분석 1건마다 최대 60초 blank 였다. 계약 = 관측 축은 원본 fetched_at 그대로 승계, 직전 값이
    없는 축만 기존 honest blank.
    """
    from stockbot.shared.paths import surface_snapshot_path

    settings = _settings(tmp_path)
    observe_dir = tmp_path / "observe"
    observe_dir.mkdir(parents=True, exist_ok=True)
    prior = {
        "schema_version": "surface_snapshot.v1",
        "us_market": {
            "futures_live": {"status": "OBSERVED", "rows": [{"symbol": "ES=F"}],
                             "fetched_at_utc": "2026-07-30T00:55:00+00:00"},
        },
        "kr_index_live": {"status": "LIVE", "index": {"rows": [{"code": "0001"}]},
                          "fetched_at_utc": "2026-07-30T00:59:00+00:00"},
        # macro_kr 는 직전에도 NOT_REQUESTED — 승계 대상이 아님을 함께 고정.
        "macro_kr": {"status": "NOT_REQUESTED", "rows": [], "fetched_at_utc": None,
                     "blank_reason": "one-shot durable surface refresh did not request network enrichment"},
    }
    surface_snapshot_path(observe_dir).parent.mkdir(parents=True, exist_ok=True)
    surface_snapshot_path(observe_dir).write_text(
        json.dumps(prior, ensure_ascii=False), encoding="utf-8"
    )

    def forbidden(*args, **kwargs):  # 비-enrich 계약: 네트워크 producer 호출 0 은 그대로 유지
        raise AssertionError("network producer must not be called")

    monkeypatch.setattr(surface_export, "_us_futures_live", forbidden)
    monkeypatch.setattr(surface_export, "_us_realtime_live", forbidden)
    monkeypatch.setattr(surface_export, "_kr_index_live", forbidden)
    monkeypatch.setattr(surface_export, "_kr_night_live", forbidden)

    snapshot = surface_export.build_surface_snapshot(
        settings,
        now=datetime(2026, 7, 30, 1, 0, tzinfo=UTC),
        allow_network_enrichment=False,
    )

    # 관측 축은 원본 그대로 승계(값·fetched_at 불변 — 신선도 판정은 소비자 몫).
    assert snapshot["kr_index_live"]["status"] == "LIVE"
    assert snapshot["kr_index_live"]["fetched_at_utc"] == "2026-07-30T00:59:00+00:00"
    assert snapshot["us_market"]["futures_live"]["status"] == "OBSERVED"
    # 직전에 없던/NOT_REQUESTED 축은 기존과 동일한 honest blank.
    assert snapshot["macro_kr"]["status"] == "NOT_REQUESTED"
    assert snapshot["kr_night_live"]["status"] == "NOT_REQUESTED"
    assert snapshot["us_market"]["index_live"]["status"] == "NOT_REQUESTED"


def test_non_enrich_export_repairs_carried_nxt_premarket_zero_index(tmp_path, monkeypatch):
    """분석 job의 무네트워크 재투영도 08:00 KIS 0% 리셋을 화면에 재고정하지 않는다."""
    settings = _settings(tmp_path)
    observe_dir = tmp_path / "observe"
    state_dir = _state_dir(tmp_path)
    observe_dir.mkdir(parents=True, exist_ok=True)
    zero_block = {
        "rows": [{
            "code": "0001", "name": "종합", "current": 6852.58,
            "change": 0.0, "change_pct": 0.0,
        }],
        "fetched_at_utc": "2026-08-21T08:05:00+09:00",
        "source": "kis",
        "blank_reason": None,
    }
    zero_kq = {
        **zero_block,
        "rows": [{
            "code": "", "name": "코스닥 종합", "current": 840.89,
            "change": 0.0, "change_pct": 0.0,
        }],
    }
    write_json(surface_snapshot_path(observe_dir), {
        "schema_version": "surface_snapshot.v1",
        "kr_index_live": {
            "status": "LIVE", "index": zero_block, "kosdaq": zero_kq,
            "sectors": zero_block,
        },
    })
    for market, bars in (
        ("KOSPI", {"20260819": [6471.17] * 4, "20260820": [6852.58] * 4}),
        ("KOSDAQ", {"20260819": [824.46] * 4, "20260820": [840.89] * 4}),
    ):
        write_json(index_history_cache_path(market, state_dir), {
            "version": 1, "idx_name": market, "bars": bars,
        })
    preopen = datetime(2026, 8, 21, 8, 5, tzinfo=_KST_TZ)
    _patch_now(monkeypatch, lambda: preopen)

    snapshot = surface_export.build_surface_snapshot(
        settings, now=preopen, allow_network_enrichment=False,
    )

    assert snapshot["kr_index_live"]["index"]["rows"][0]["change_pct"] == 5.89
    assert snapshot["kr_index_live"]["kosdaq"]["rows"][0]["change_pct"] == 1.99
    assert snapshot["kr_index_live"]["sectors"]["rows"] == []


def test_dashboard_reader_passes_kr_index_live_through(tmp_path):
    """대시보드 판독층이 섹션을 통과시킨다 — 화이트리스트 누락 시 화면에서 조용히 사라진다."""
    from stockbot.surface.dashboard.surface_reader import _SECTION_KEYS, SurfaceReader

    assert "kr_index_live" in _SECTION_KEYS
    surface_export.export_surface_snapshot(_settings(tmp_path), now=_NOW)
    read = SurfaceReader(surface_snapshot_path(tmp_path / "observe")).state()
    assert read["data_status"] == "live"
    assert set(read["kr_index_live"]) >= {"index", "kosdaq", "sectors"}
    # 봇-off(스냅샷 부재) 렌더에서도 섹션이 사라지지 않는다 — 빈 패널 위장 방지(§6 미러).
    offline = SurfaceReader(tmp_path / "nope.json").state()
    assert set(offline["kr_index_live"]) >= {"index", "kosdaq", "sectors"}


def test_interpretation_facts_consume_realtime_kr_index():
    """봇 실소비 증명: 해석 브리핑 입력에 실시간 국장 지수가 실제로 들어간다(표시 전용 아님).

    완료봉 기반 ``국면`` 블록과 **분리**돼야 한다 — 나이가 다른 사실을 한 묶음에 넣으면 모델이
    어느 쪽이 지금인지 구분하지 못한다(미국선물 축과 동일 규율).
    """
    from stockbot.analysis.interpretation_brief import _facts_from_snapshot

    snap = {
        "candidates": {"items": [{"symbol": "005930"}],
                       "market_context": {"kospi": {"trend_state": "UP"}}, "news_digest": []},
        "us_market": {},
        "sector_rs": {"sectors": []},
        "kr_index_live": {
            "index": {"rows": [{"name": "종합", "current": 6747.95}],
                      "fetched_at_utc": "2026-06-15T03:00:00+00:00", "blank_reason": None},
            "kosdaq": {"rows": [{"name": "종합", "current": 753.34}],
                       "fetched_at_utc": "2026-06-15T03:00:00+00:00", "blank_reason": None},
            "sectors": {"rows": [], "fetched_at_utc": None, "blank_reason": "x"},
        },
    }
    facts = _facts_from_snapshot(snap)
    assert facts is not None
    live = facts["실시간_국장지수"]
    assert live["값"] == [{"name": "종합", "current": 6747.95}]
    assert live["코스닥"] == [{"name": "종합", "current": 753.34}]
    assert live["관측시각_utc"] == "2026-06-15T03:00:00+00:00"
    assert live["미수신_사유"] is None
    # 완료봉 국면 블록과 **분리**돼 있다(나이 혼동 금지 — 미국선물 축과 동일 규율).
    assert "실시간_국장지수" not in facts["국장_시장국면"]
    assert facts["국장_시장국면"]["코스피"]["trend_state"] == "UP"


def test_interpretation_facts_report_missing_realtime_index_reason():
    """실시간 지수를 못 받으면 사유가 모델 입력에 그대로 간다 — 빈칸을 종가로 메우지 않게."""
    from stockbot.analysis.interpretation_brief import _facts_from_snapshot

    facts = _facts_from_snapshot({
        "candidates": {"items": [{"symbol": "005930"}],
                       "market_context": {"kospi": {"trend_state": "UP"}}, "news_digest": []},
        "us_market": {},
        "sector_rs": {"sectors": []},
        "kr_index_live": {
            "index": {"rows": [], "fetched_at_utc": None, "blank_reason": "KIS quote 자격증명 부재"},
        },
    })
    assert facts["실시간_국장지수"]["값"] == []
    assert facts["실시간_국장지수"]["미수신_사유"] == "KIS quote 자격증명 부재"


# ── SH-8.14-A: 실시간 미국 지수·우량 섹터 (KIS) ────────────────────────────────────────────
class _StubUsProvider:
    """``KisUsRealtimeProvider`` 계약 스텁 — 축별 호출 횟수를 센다(TTL 분리 증명용)."""

    def __init__(self, index, sectors):
        self._index, self._sectors = index, sectors
        self.calls: list[str] = []

    def get_index(self):
        self.calls.append("index")
        return self._index

    def get_sectors(self):
        self.calls.append("sectors")
        return self._sectors


def _us_snapshot(*quotes, fetched_at="2026-06-15T03:00:00+00:00", blank_reason=None):
    from stockbot.markets.us.sources.kis_us_realtime import UsQuoteSnapshot

    return UsQuoteSnapshot(
        quotes=tuple(quotes),
        fetched_at_utc=fetched_at if quotes else None,
        source="kis",
        blank_reason=None if quotes else (blank_reason or "테스트 빈값"),
    )


def _us_quote(symbol, label, current, prev_close):
    from stockbot.markets.us.sources.kis_us_realtime import UsQuote

    change = current - prev_close
    return UsQuote(symbol=symbol, label=label, current=current, prev_close=prev_close,
                   change=change, change_pct=change / prev_close * 100.0)


def test_us_realtime_live_projects_values_with_observation_time(tmp_path):
    """값과 ``fetched_at_utc`` 는 **항상 같이** 나간다 — 소비자가 값의 나이를 알아야 한다."""
    provider = _StubUsProvider(
        index=_us_snapshot(_us_quote("SPY", "S&P500 (SPY)", 748.00, 742.09)),
        sectors=_us_snapshot(_us_quote("XLK", "기술", 180.72, 175.71)),
    )
    section = surface_export._us_realtime_live(_settings(tmp_path), provider=provider)

    assert provider.calls == ["index", "sectors"]
    assert section["index_live"]["rows"][0]["symbol"] == "SPY"
    assert section["index_live"]["rows"][0]["change_pct"] == 0.8
    assert section["sectors_live"]["rows"][0]["label"] == "기술"
    for block in ("index_live", "sectors_live"):
        assert section[block]["fetched_at_utc"] == "2026-06-15T03:00:00+00:00"
        assert section[block]["blank_reason"] is None
        assert section[block]["source"] == "kis"


def test_us_realtime_rows_carry_market_tag_for_color_convention(tmp_path):
    """미장은 서양식 색(초록↑/빨강↓)이라 국장(빨강↑/파랑↓)과 규약이 다르다 — 표면이 심볼명으로
    추측하지 않도록 시장 구분이 데이터에 실려야 한다."""
    provider = _StubUsProvider(
        index=_us_snapshot(_us_quote("SPY", "S&P500 (SPY)", 748.00, 742.09)),
        sectors=_us_snapshot(_us_quote("XLC", "커뮤니케이션", 110.03, 110.80)),
    )
    section = surface_export._us_realtime_live(_settings(tmp_path), provider=provider)
    assert section["index_live"]["market"] == "US"
    assert section["index_live"]["rows"][0]["market"] == "US"
    assert section["sectors_live"]["rows"][0]["market"] == "US"
    assert section["sectors_live"]["rows"][0]["change_pct"] == -0.69  # 하락 부호 보존


def test_us_realtime_failure_is_honest_blank_not_silent_empty(tmp_path):
    """실패는 조용한 빈값이 아니라 사유 문자열로 드러난다(``x or {}`` 폴백 금지)."""
    provider = _StubUsProvider(
        index=_us_snapshot(blank_reason="KIS 미국 시세 3종목 전부 사용 불가(실패 3건)."),
        sectors=_us_snapshot(blank_reason="KIS 미국 시세 11종목 전부 사용 불가(실패 11건)."),
    )
    section = surface_export._us_realtime_live(_settings(tmp_path), provider=provider)
    for block in ("index_live", "sectors_live"):
        assert section[block]["rows"] == []
        assert section[block]["fetched_at_utc"] is None   # 빈값엔 시각을 지어내지 않는다
        assert "사용 불가" in section[block]["blank_reason"]


def test_us_realtime_axes_have_separate_ttls():
    """지수 60s · 섹터 300s — 섹터 11콜이 지수 주기에 끌려가면 rate-limit 예산을 독식한다."""
    assert surface_export._US_INDEX_TTL_SEC == 60.0
    assert surface_export._US_SECTOR_TTL_SEC == 300.0
    assert surface_export._US_SECTOR_TTL_SEC > surface_export._US_INDEX_TTL_SEC


def test_build_surface_snapshot_includes_us_realtime_sections(tmp_path):
    """스냅샷 조립이 미장 실시간 섹션을 낸다 — 자격증명 없는 테스트 환경에선 honest blank.

    ``us_market`` 안에서 전일 종가(``quotes``)와 **키가 분리**돼 있어야 한다(나이 혼동 금지).
    ``sectors`` 는 일 캐시가 있을 때만 실리므로(캐시 부재 blank 형태에는 없다) 여기서 요구하지 않는다.
    """
    snap = surface_export.build_surface_snapshot(_settings(tmp_path), now=_NOW)
    us = snap["us_market"]
    assert {"index_live", "sectors_live", "futures_live", "quotes"} <= set(us)
    for block in ("index_live", "sectors_live"):
        assert set(us[block]) >= {"rows", "fetched_at_utc", "source", "market", "blank_reason"}
        assert us[block]["rows"] == []
        assert us[block]["blank_reason"]          # 사유 없는 빈 섹션 금지
        assert us[block]["fetched_at_utc"] is None


def test_us_market_header_as_of_uses_freshest_live_axis_not_old_daily_brief() -> None:
    merged = surface_export._merge_us_market_sections(
        {
            "fetched_at_utc": "2026-08-02T15:01:09+00:00",
            "kst_date": "2026-08-03",
            "quotes": [{"symbol": "SPY"}],
        },
        {
            "futures_live": {"fetched_at_utc": "2026-08-05T22:24:36+00:00"},
            "index_live": {"fetched_at_utc": "2026-08-05T22:24:37+00:00"},
            "sectors_live": {"fetched_at_utc": "2026-08-05T22:24:39+00:00"},
        },
    )

    assert merged["fetched_at_utc"] == "2026-08-02T15:01:09+00:00"  # 일 캐시 시각 보존
    assert merged["as_of"] == "2026-08-05T22:24:39+00:00"  # 카드 대표 시각은 최신 관측


def test_interpretation_facts_consume_realtime_us_index_and_sectors():
    """봇 실소비 증명(SH-8.14-A): 해석 브리핑 입력에 실시간 미국 지수·섹터가 실제로 들어간다.

    전일 확정 종가(``전일_미장``)와 **분리**돼야 한다 — 나이가 다른 사실을 한 묶음에 넣으면
    모델이 어느 쪽이 지금인지 구분하지 못한다(미국선물·국장지수 축과 동일 규율).
    """
    from stockbot.analysis.interpretation_brief import _facts_from_snapshot

    facts = _facts_from_snapshot({
        "candidates": {"items": [{"symbol": "005930"}],
                       "market_context": {"kospi": {"trend_state": "UP"}}, "news_digest": []},
        "us_market": {
            "quotes": [{"symbol": "SPY", "current": 742.09}],   # 전일 확정
            "sectors": [{"symbol": "XLK", "change_pct": 1.1}],  # 전일 확정
            "index_live": {"rows": [{"symbol": "SPY", "current": 748.0, "change_pct": 0.8}],
                           "fetched_at_utc": "2026-07-22T05:00:00+00:00", "blank_reason": None},
            "sectors_live": {"rows": [{"symbol": "XLK", "label": "기술", "change_pct": 2.85}],
                             "fetched_at_utc": "2026-07-22T05:00:00+00:00", "blank_reason": None},
        },
        "sector_rs": {"sectors": []},
    })
    assert facts is not None
    idx = facts["실시간_미국지수"]
    assert idx["값"] == [{"symbol": "SPY", "current": 748.0, "change_pct": 0.8}]
    assert idx["관측시각_utc"] == "2026-07-22T05:00:00+00:00"
    assert idx["미수신_사유"] is None
    sec = facts["실시간_미국섹터"]
    assert sec["값"][0]["label"] == "기술"
    assert sec["관측시각_utc"] == "2026-07-22T05:00:00+00:00"
    # 전일 확정 종가와 **키가 분리**돼 있다(나이 혼동 금지).
    assert facts["전일_미장"]["지수"] == [{"symbol": "SPY", "current": 742.09}]
    assert "실시간_미국지수" not in facts["전일_미장"]


def test_interpretation_facts_report_missing_realtime_us_reason():
    """실시간 미장을 못 받으면 사유가 모델 입력에 그대로 간다 — 빈칸을 종가로 메우지 않게."""
    from stockbot.analysis.interpretation_brief import _facts_from_snapshot

    facts = _facts_from_snapshot({
        "candidates": {"items": [{"symbol": "005930"}],
                       "market_context": {"kospi": {"trend_state": "UP"}}, "news_digest": []},
        "us_market": {
            "index_live": {"rows": [], "fetched_at_utc": None,
                           "blank_reason": "KIS quote 자격증명 부재"},
            "sectors_live": {"rows": [], "fetched_at_utc": None,
                             "blank_reason": "KIS quote 자격증명 부재"},
        },
        "sector_rs": {"sectors": []},
    })
    for key in ("실시간_미국지수", "실시간_미국섹터"):
        assert facts[key]["값"] == []
        assert facts[key]["관측시각_utc"] is None
        assert facts[key]["미수신_사유"] == "KIS quote 자격증명 부재"


def test_interpretation_fingerprint_tracks_realtime_us_axes():
    """지문 누락 방지: 실시간 미국 축이 갱신되면 브리핑이 재생성돼야 한다.

    입력에 넣고도 지문에서 빠뜨리면 "넣었는데 반영 안 되는" 상태가 된다(배선 미완료의 전형).
    """
    from stockbot.analysis.interpretation_brief import _fingerprint

    def snap(index_at, sectors_at):
        return {"candidates": {"created_at_utc": "T0"},
                "us_market": {"kst_date": "2026-07-22",
                              "futures_live": {"fetched_at_utc": "2026-07-22T05:00:00+00:00"},
                              "index_live": {"fetched_at_utc": index_at},
                              "sectors_live": {"fetched_at_utc": sectors_at}}}

    base = _fingerprint(snap("2026-07-22T05:00:00+00:00", "2026-07-22T05:00:00+00:00"), "2026-07-22")
    assert base != _fingerprint(
        snap("2026-07-22T05:01:00+00:00", "2026-07-22T05:00:00+00:00"), "2026-07-22")
    assert base != _fingerprint(
        snap("2026-07-22T05:00:00+00:00", "2026-07-22T05:05:00+00:00"), "2026-07-22")
    # 초 단위 변동은 무시한다(분 절삭 — LLM 과호출 방지).
    assert base == _fingerprint(
        snap("2026-07-22T05:00:41+00:00", "2026-07-22T05:00:59+00:00"), "2026-07-22")


# ── 세션 인지 절전: 장이 닫힌 축은 재조회를 보류하고 마지막 포착값을 유지한다(owner 2026-08-01) ──
# 판정 기준 = "값을 지우는가"(아니오 — 마지막 포착값과 그때의 관측시각이 그대로 나간다)가 아니라
# "닫힌 시장을 60초마다 계속 다시 물어보는가"(아니오여야 한다).

_KST_TZ = ZoneInfo("Asia/Seoul")
_KR_OPEN_NOW = datetime(2026, 7, 29, 12, 0, tzinfo=_KST_TZ)     # 수요일 12:00 = 국장 장중
_ALL_CLOSED_NOW = datetime(2026, 8, 1, 23, 0, tzinfo=_KST_TZ)   # 토요일 밤 = 국장·미장 전부 닫힘


def _kr_provider_stub():
    snap = _index_snapshot(_quote("0001", "코스피", 6747.95))
    return _StubIndexProvider(snap, snap, snap)


def test_off_session_ttl_extends_only_when_the_market_is_closed():
    base = 60.0
    assert surface_export._live_ttl_sec(base, market_open=True) == base
    assert (
        surface_export._live_ttl_sec(base, market_open=False)
        == surface_export._OFF_SESSION_TTL_SEC
    )


def test_kr_index_live_refetches_each_ttl_during_the_session(tmp_path, monkeypatch):
    """장중 거동 변경 0: 기본 TTL(60s)이 지나면 그대로 다시 조회한다."""
    _patch_now(monkeypatch, lambda: _KR_OPEN_NOW)
    provider = _kr_provider_stub()
    monkeypatch.setattr(desk_live_axes, "_kr_index_provider", provider)
    monkeypatch.setitem(surface_export._kr_index_cache, "at_mono", None)
    monkeypatch.setitem(surface_export._kr_index_cache, "section", None)

    surface_export._kr_index_live(_settings(tmp_path))
    after_first = len(provider.calls)
    surface_export._kr_index_cache["at_mono"] = _monotonic() - 61.0
    surface_export._kr_index_live(_settings(tmp_path))
    assert len(provider.calls) > after_first


def test_kr_index_live_holds_last_capture_off_session(tmp_path, monkeypatch):
    """국장 마감 후: TTL 이 지나도 재조회 0 — 마지막 포착값이 그대로 나간다(blank·삭제 아님)."""
    _patch_now(monkeypatch, lambda: _ALL_CLOSED_NOW)
    provider = _kr_provider_stub()
    monkeypatch.setattr(desk_live_axes, "_kr_index_provider", provider)
    monkeypatch.setitem(surface_export._kr_index_cache, "at_mono", None)
    monkeypatch.setitem(surface_export._kr_index_cache, "section", None)

    first = surface_export._kr_index_live(_settings(tmp_path))  # 콜드 캐시 = 1회는 반드시 조회
    after_first = len(provider.calls)
    assert after_first > 0
    surface_export._kr_index_cache["at_mono"] = _monotonic() - 61.0
    held = surface_export._kr_index_live(_settings(tmp_path))
    assert len(provider.calls) == after_first                   # 재조회 0
    assert held == first                                        # 값·관측시각 유지
    assert held["index"]["fetched_at_utc"] is not None           # 나이는 계속 노출된다


def test_kr_index_live_reconciles_new_completed_bar_inside_off_session_ttl(
    tmp_path, monkeypatch,
):
    """일봉 coordinator가 뒤늦게 최신 봉을 붙여도 30분 quote TTL이 전일 화면을 고정하지 않는다."""
    _patch_now(monkeypatch, lambda: _ALL_CLOSED_NOW)
    zero = _index_snapshot(_quote("0001", "종합", 6852.58, change=0.0, change_pct=0.0))
    zero_kq = _index_snapshot(
        _quote("", "코스닥 종합", 840.89, change=0.0, change_pct=0.0)
    )
    provider = _StubIndexProvider(zero, zero_kq, zero)
    monkeypatch.setattr(desk_live_axes, "_kr_index_provider", provider)
    monkeypatch.setitem(surface_export._kr_index_cache, "at_mono", None)
    monkeypatch.setitem(surface_export._kr_index_cache, "section", None)
    for market, bars in (
        ("KOSPI", {"20260819": [6471.17] * 4, "20260820": [6852.58] * 4}),
        ("KOSDAQ", {"20260819": [824.46] * 4, "20260820": [840.89] * 4}),
    ):
        write_json(index_history_cache_path(market, _state_dir(tmp_path)), {
            "version": 1, "idx_name": market, "bars": bars,
        })

    first = surface_export._kr_index_live(_settings(tmp_path))
    calls = len(provider.calls)
    assert first["index"]["data_date"] == "2026-08-20"

    for market, bars in (
        ("KOSPI", {"20260819": [6471.17] * 4, "20260820": [6852.58] * 4,
                   "20260821": [6912.95] * 4}),
        ("KOSDAQ", {"20260819": [824.46] * 4, "20260820": [840.89] * 4,
                    "20260821": [801.94] * 4}),
    ):
        write_json(index_history_cache_path(market, _state_dir(tmp_path)), {
            "version": 1, "idx_name": market, "bars": bars,
        })

    held = surface_export._kr_index_live(_settings(tmp_path))
    assert len(provider.calls) == calls  # KIS 재조회 없이 로컬 완료봉만 재조립
    assert held["index"]["data_date"] == "2026-08-21"
    assert held["index"]["rows"][0]["change_pct"] == 0.88
    assert held["kosdaq"]["data_date"] == "2026-08-21"
    assert held["kosdaq"]["rows"][0]["change_pct"] == -4.63


def test_kr_index_live_repairs_off_session_all_zero_reset_from_completed_bars(
    tmp_path, monkeypatch,
):
    """새벽 KIS 0% 초기화가 전일 장마감 등락률을 덮어쓰지 않는다."""
    _patch_now(monkeypatch, lambda: _ALL_CLOSED_NOW)
    zero = _index_snapshot(_quote("0001", "종합", 6852.58, change=0.0, change_pct=0.0))
    zero_kq = _index_snapshot(
        _quote("", "코스닥 종합", 840.89, change=0.0, change_pct=0.0)
    )
    provider = _StubIndexProvider(zero, zero_kq, zero)
    for market, bars in (
        ("KOSPI", {"20260819": [6471.17] * 4, "20260820": [6852.58] * 4}),
        ("KOSDAQ", {"20260819": [824.46] * 4, "20260820": [840.89] * 4}),
    ):
        write_json(index_history_cache_path(market, _state_dir(tmp_path)), {
            "version": 1,
            "idx_name": market,
            "bars": bars,
        })

    section = surface_export._kr_index_live(
        _settings(tmp_path), provider=provider, prior={"index": zero, "kosdaq": zero_kq, "sectors": zero}
    )

    assert section["index"]["rows"][0]["change_pct"] == 5.89
    assert section["kosdaq"]["rows"][0]["change_pct"] == 1.99
    assert section["index"]["data_date"] == "2026-08-20"
    assert section["index"]["basis"] == "COMPLETED_DAILY_BAR"
    assert section["sectors"]["rows"] == []
    assert "0 초기화" in section["sectors"]["blank_reason"]


def test_kr_index_live_uses_completed_daily_bar_off_session_even_if_provider_moves(
    tmp_path, monkeypatch,
):
    """휴장 중 KIS 비정규 응답은 완료 일봉보다 우선할 수 없다."""
    _patch_now(monkeypatch, lambda: _ALL_CLOSED_NOW)
    odd = _index_snapshot(_quote("0001", "종합", 6912.95, change=60.37, change_pct=0.88))
    odd_kq = _index_snapshot(
        _quote("", "코스닥 종합", 801.94, change=-38.95, change_pct=-4.63)
    )
    provider = _StubIndexProvider(odd, odd_kq, odd)
    for market, bars in (
        ("KOSPI", {"20260820": [6852.58] * 4, "20260821": [6907.58] * 4}),
        ("KOSDAQ", {"20260820": [840.89] * 4, "20260821": [847.62] * 4}),
    ):
        write_json(index_history_cache_path(market, _state_dir(tmp_path)), {
            "version": 1,
            "idx_name": market,
            "bars": bars,
        })

    section = surface_export._kr_index_live(_settings(tmp_path), provider=provider)

    assert section["index"]["rows"][0]["current"] == 6907.58
    assert section["kosdaq"]["rows"][0]["current"] == 847.62
    assert section["index"]["data_date"] == "2026-08-21"
    assert section["index"]["basis"] == "COMPLETED_DAILY_BAR"


def test_kr_index_live_repairs_nxt_premarket_zero_reset_from_completed_bars(
    tmp_path, monkeypatch,
):
    """08:00 NXT는 활성 창이지만 KRX 지수는 개장 전이므로 0%를 전일 등락으로 오인하지 않는다."""
    _patch_now(monkeypatch, lambda: datetime(2026, 8, 21, 8, 5, tzinfo=_KST_TZ),
    )
    zero = _index_snapshot(_quote("0001", "종합", 6852.58, change=0.0, change_pct=0.0))
    zero_kq = _index_snapshot(
        _quote("", "코스닥 종합", 840.89, change=0.0, change_pct=0.0)
    )
    provider = _StubIndexProvider(zero, zero_kq, zero)
    for market, bars in (
        ("KOSPI", {"20260819": [6471.17] * 4, "20260820": [6852.58] * 4}),
        ("KOSDAQ", {"20260819": [824.46] * 4, "20260820": [840.89] * 4}),
    ):
        write_json(index_history_cache_path(market, _state_dir(tmp_path)), {
            "version": 1,
            "idx_name": market,
            "bars": bars,
        })

    section = surface_export._kr_index_live(
        _settings(tmp_path), provider=provider,
        prior={"index": zero, "kosdaq": zero_kq, "sectors": zero},
    )

    assert section["index"]["rows"][0]["change_pct"] == 5.89
    assert section["kosdaq"]["rows"][0]["change_pct"] == 1.99
    assert section["sectors"]["rows"] == []


def test_kr_index_live_keeps_same_close_meaningful_sector_capture_on_zero_reset(
    tmp_path, monkeypatch,
):
    _patch_now(monkeypatch, lambda: _ALL_CLOSED_NOW)
    zero = _index_snapshot(_quote("0001", "종합", 6852.58, change=0.0, change_pct=0.0))
    provider = _StubIndexProvider(zero, zero, zero)
    prior_sector = {
        "rows": [{
            "code": "0001", "name": "종합", "current": 6852.58,
            "change": 381.41, "change_pct": 5.89,
        }, {
            "code": "0013", "name": "전기·전자", "current": 110356.78,
            "change": 9291.79, "change_pct": 9.19,
        }],
        "fetched_at_utc": "2026-08-20T06:30:00+00:00",
        "source": "kis",
        "blank_reason": None,
    }

    section = surface_export._kr_index_live(
        _settings(tmp_path), provider=provider,
        prior={"index": zero, "kosdaq": zero, "sectors": prior_sector},
    )

    assert section["sectors"]["rows"][1]["change_pct"] == 9.19
    assert section["sectors"]["basis"] == "LAST_MEANINGFUL_CAPTURE"


def test_us_realtime_holds_last_capture_when_us_is_closed(tmp_path, monkeypatch):
    _patch_now(monkeypatch, lambda: _ALL_CLOSED_NOW)
    snap = _us_snapshot(_us_quote("SPY", "S&P500", 748.07, 745.0))
    provider = _StubUsProvider(snap, snap)
    monkeypatch.setattr(desk_live_axes, "_us_realtime_provider", provider)
    for key in ("index_at_mono", "index", "sectors_at_mono", "sectors"):
        monkeypatch.setitem(surface_export._us_realtime_cache, key, None)

    first = surface_export._us_realtime_live(_settings(tmp_path))
    after_first = len(provider.calls)
    assert after_first > 0
    surface_export._us_realtime_cache["index_at_mono"] = _monotonic() - 61.0
    surface_export._us_realtime_cache["sectors_at_mono"] = _monotonic() - 301.0
    held = surface_export._us_realtime_live(_settings(tmp_path))
    assert len(provider.calls) == after_first
    assert held["index_live"] == first["index_live"]
    assert held["sectors_live"] == first["sectors_live"]


def test_us_futures_keep_polling_during_the_kr_session(monkeypatch):
    """지수선물은 KR 장중(미국 야간)에도 움직인다 — 둘 다 닫힌 국면에서만 절전한다."""
    _patch_now(monkeypatch, lambda: _KR_OPEN_NOW)
    calls = {"n": 0}

    def _fetch():
        calls["n"] += 1
        return [{"symbol": "ES=F", "label": "S&P500 선물", "current": 7500.0,
                 "prev_close": 7490.0, "change_pct": 0.13}]

    for key, value in (("at_mono", None), ("rows", None), ("fetched_at_utc", None)):
        monkeypatch.setitem(surface_export._us_futures_cache, key, value)

    surface_export._us_futures_live(fetch_fn=_fetch)
    surface_export._us_futures_cache["at_mono"] = _monotonic() - 91.0
    surface_export._us_futures_live(fetch_fn=_fetch)
    assert calls["n"] == 2                                   # 장중 = 기존 TTL 그대로

    _patch_now(monkeypatch, lambda: _ALL_CLOSED_NOW)
    surface_export._us_futures_cache["at_mono"] = _monotonic() - 91.0
    surface_export._us_futures_live(fetch_fn=_fetch)
    assert calls["n"] == 2                                   # 주말(CME 휴장) = 재조회 0


# ══════════════════════════════════════════════════════════════════════════════════════
# KR 야간 시장 축(owner 2026-08-02): TTL **위상 반전** · 섹션 투영 · 판독층 통과
# ══════════════════════════════════════════════════════════════════════════════════════

class _StubNightProvider:
    """NightMarketProvider 의 snapshot() 만 흉내내는 stub(네트워크 0)."""

    def __init__(self):
        self.calls: list[tuple] = []

    def snapshot(self, *, us_futures_pcts=(), us_futures_observed_at=None, now=None):
        from stockbot.markets.kr.sources import night_market as nm

        self.calls.append(tuple(us_futures_pcts))
        self.observed_ats = getattr(self, "observed_ats", [])
        self.observed_ats.append(us_futures_observed_at)
        return nm.NightMarketSnapshot(
            tokenized=(nm.NightQuote(
                symbol="005930", name="삼성전자", venue="binance", price_usd=162.97,
                price_krw=234123.0, close_krw=262500.0, close_date="2026-07-31",
                change_pct=-10.81, cross_venue_diff_pct=0.29,
                fetched_at_utc="2026-08-01T17:39:06.143000+00:00",
                status=nm.STATUS_OK, blank_reason=None,
            ),),
            gdr=(nm.NightQuote(
                symbol="005930", name="삼성전자 GDR", venue="lse_iob", price_usd=4188.0,
                price_krw=240659.2, close_krw=262500.0, close_date="2026-07-31",
                change_pct=-8.32, cross_venue_diff_pct=None,
                fetched_at_utc="2026-07-31T15:35:23+00:00",
                status=nm.STATUS_OK, blank_reason=None,
            ),),
            night_futures=nm.NightFuturesQuote(
                contract_code="A01609", contract_name="F 202609", market_div="CM",
                price=978.4, base_price=1030.65, change=-52.25, change_pct=-5.07,
                change_basis=nm.NIGHT_CHANGE_BASIS, last_trade_date="20260910",
                session_state=nm.SESSION_CLOSED, observed_at_utc="2026-08-01T17:54:12+00:00",
            ),
            night_futures_blank_reason=None,
            index_perp=None,
            # 신선도 게이트를 통과하는 고정 시각 세트(벽시계 비의존 — 결정적 stub).
            fear_greed=nm.compose_fear_greed(
                night_futures_pct=-5.07, tokenized_pcts=[-10.81], us_futures_pcts=[0.42],
                vix_level=15.99, gdr_pcts=[-8.32],
                night_futures_observed_at="2026-08-01T17:54:12+00:00",
                night_futures_session=nm.SESSION_OPEN,
                tokenized_observed_at="2026-08-01T17:39:06+00:00",
                us_futures_observed_at="2026-08-01T17:40:00+00:00",
                vix_observed_at="2026-08-01T17:35:00+00:00",
                gdr_observed_at="2026-08-01T15:35:23+00:00",
                now=datetime(2026, 8, 1, 17, 55, tzinfo=UTC),
            ),
            usdkrw=1436.6, usdkrw_blank_reason=None,
            as_of="2026-08-01T17:54:11+00:00",
        )


def _reset_night_cache(monkeypatch):
    monkeypatch.setitem(surface_export._kr_night_cache, "at_mono", None)
    monkeypatch.setitem(surface_export._kr_night_cache, "section", None)


def test_night_ttl_phase_is_inverted_against_the_kr_session(tmp_path, monkeypatch):
    """야간 축의 TTL 위상은 다른 실시간 축과 **반대**다.

    · 국장 장중 → 정규장 시세가 정본이므로 야간 축 재조회 보류(마지막 값 유지)
    · 국장 마감 → 90s TTL 로 갱신(이때가 이 카드가 일하는 시간)
    기존 절전 게이트를 그대로 베끼면(=kr_session_open 을 그대로 넘기면) 야간 카드가 밤새 얼어붙는다.
    """
    provider = _StubNightProvider()

    # ① 국장 마감(토요일 밤) — TTL 이 지나면 다시 조회한다.
    _patch_now(monkeypatch, lambda: _ALL_CLOSED_NOW)
    monkeypatch.setattr(desk_live_axes, "_kr_night_provider", provider)
    _reset_night_cache(monkeypatch)
    surface_export._kr_night_live(_settings(tmp_path))
    assert len(provider.calls) == 1
    surface_export._kr_night_cache["at_mono"] = _monotonic() - 91.0
    surface_export._kr_night_live(_settings(tmp_path))
    assert len(provider.calls) == 2                      # 마감 후 = 갱신 유지

    # ② 국장 장중 — 같은 만료 상태여도 재조회하지 않는다(정규장 시세가 정본).
    _patch_now(monkeypatch, lambda: _KR_OPEN_NOW)
    surface_export._kr_night_cache["at_mono"] = _monotonic() - 91.0
    surface_export._kr_night_live(_settings(tmp_path))
    assert len(provider.calls) == 2


def test_night_section_projection_carries_basis_and_components(tmp_path, monkeypatch):
    """섹션 투영이 등락의 **기준가**와 공포탐욕 **재료 전량**을 싣는다(라벨 없는 숫자·블랙박스 금지)."""
    provider = _StubNightProvider()
    _patch_now(monkeypatch, lambda: _ALL_CLOSED_NOW)
    monkeypatch.setattr(desk_live_axes, "_kr_night_provider", provider)
    _reset_night_cache(monkeypatch)

    section = surface_export._kr_night_live(_settings(tmp_path), us_futures_pcts=[0.42, 0.61])

    assert provider.calls[0] == (0.42, 0.61)             # 미 선물은 재조회 0(이미 관측한 값 재사용)
    assert section["status"] == "OBSERVED"
    assert section["tokenized"][0]["perp_krw"] == 234123.0
    assert section["tokenized"][0]["close_date"] == "2026-07-31"
    assert section["gdr"][0]["gdr_krw"] == 240659.2
    # GDR 은 런던 종가 시각을 그대로 낸다(조회 시각으로 덮으면 옛 값이 '방금'이 된다).
    assert section["gdr"][0]["fetched_at"] == "2026-07-31T15:35:23+00:00"
    futures = section["night_futures"]
    assert futures["price"] == 978.4 and futures["base_price"] == 1030.65
    assert futures["price"] - futures["base_price"] == pytest.approx(futures["change"])
    assert "전일 종가가 아니다" in futures["change_basis"]
    assert futures["session_state"] == "CLOSED"          # 세션 밖 = 마지막 세션 종가
    gauge = section["fear_greed"]
    assert gauge["score"] is not None and gauge["label"]
    assert len(gauge["components"]) == gauge["component_count"] == 5
    # observed_at_utc = 재료별 관측 시각(owner 2026-08-26 — 시각 없는 심리 점수 금지) 투영 계약.
    assert all(
        {"key", "score", "value", "available", "detail", "observed_at_utc"} <= set(c)
        for c in gauge["components"]
    )
    assert section["usdkrw"] == 1436.6


def test_night_section_blank_is_honest_without_credentials(tmp_path, monkeypatch):
    """provider 조립이 실패해도 export 는 죽지 않고 **사유가 남는다**(조용한 빈 섹션 금지)."""
    _patch_now(monkeypatch, lambda: _ALL_CLOSED_NOW)
    monkeypatch.setattr(desk_live_axes, "_kr_night_provider", None)
    _reset_night_cache(monkeypatch)

    class _Boom:
        def snapshot(self, **_kw):
            raise RuntimeError("axis down")

    section = surface_export._kr_night_live(_settings(tmp_path), provider=_Boom())
    assert section["status"] == "EMPTY"
    assert section["tokenized"] == [] and section["gdr"] == []
    assert section["blank_reason"]
    assert section["fear_greed"]["score"] is None
    assert section["night_futures"]["blank_reason"]


def test_build_surface_snapshot_includes_kr_night_live(tmp_path, monkeypatch):
    """스냅샷 조립이 야간 섹션을 낸다 — 자격증명·네트워크 없는 테스트 환경에서도 키가 산다."""
    provider = _StubNightProvider()
    monkeypatch.setattr(desk_live_axes, "_kr_night_provider", provider)
    _reset_night_cache(monkeypatch)

    snap = surface_export.build_surface_snapshot(_settings(tmp_path), now=_NOW)
    section = snap["kr_night_live"]
    assert {"tokenized", "gdr", "night_futures", "fear_greed", "usdkrw"} <= set(section)
    assert snap["section_health"]["kr_night_live"]      # finalize 가 섹션을 인지한다
    assert "kr_night_live" in surface_export._SURFACE_SECTION_KEYS


def test_dashboard_reader_passes_kr_night_live_through(tmp_path, monkeypatch):
    """판독층 화이트리스트 누락 = 화면에서 조용히 사라짐. 봇-off 미러도 같은 키를 유지한다."""
    from stockbot.surface.dashboard.surface_reader import _SECTION_KEYS, SurfaceReader

    assert "kr_night_live" in _SECTION_KEYS
    monkeypatch.setattr(desk_live_axes, "_kr_night_provider", _StubNightProvider())
    _reset_night_cache(monkeypatch)
    surface_export.export_surface_snapshot(_settings(tmp_path), now=_NOW)

    read = SurfaceReader(surface_snapshot_path(tmp_path / "observe")).state()
    assert read["data_status"] == "live"
    assert read["kr_night_live"]["tokenized"][0]["symbol"] == "005930"

    offline = SurfaceReader(tmp_path / "nope.json").state()
    assert set(offline["kr_night_live"]) >= {"tokenized", "gdr", "night_futures", "fear_greed"}
    assert offline["kr_night_live"]["blank_reason"]
    assert offline["section_health"]["kr_night_live"] == "OFFLINE"


def test_yahoo_quote_rows_carry_market_time(monkeypatch):
    """Yahoo 행에 **거래소 최종 체결시각**이 실린다 — 주말 GDR 은 조회 시각과 20시간 이상 벌어진다."""
    class _Resp:
        def raise_for_status(self):
            return None

        @staticmethod
        def json():
            return {"chart": {"result": [{"meta": {
                "regularMarketPrice": 4188.0, "chartPreviousClose": 4112.0,
                "regularMarketTime": 1785512123,
            }}]}}

    class _Client:
        def __enter__(self):
            return self

        def __exit__(self, *_a):
            return False

        def get(self, *_a, **_k):
            return _Resp()

    import httpx
    monkeypatch.setattr(httpx, "Client", lambda *a, **k: _Client())
    rows = surface_export._fetch_yahoo_quotes_once((("SMSN.IL", "삼성 GDR"),))
    assert rows[0]["market_time_utc"] == "2026-07-31T15:35:23+00:00"
    assert rows[0]["current"] == 4188.0


# ══════════════════════════════════════════════════════════════════════════════════════
# 벤치마크 레이스 보드(owner 2026-08-02): 6시간 TTL · 섹션 투영 · 판독층 통과
# ══════════════════════════════════════════════════════════════════════════════════════

class _StubRaceProvider:
    """BenchmarkRaceProvider 의 snapshot() 만 흉내내는 stub(네트워크 0)."""

    def __init__(self):
        self.calls = 0

    def snapshot(self, **_kw):
        from stockbot.analysis import benchmark_race as br

        self.calls += 1
        return br.BenchmarkRaceSnapshot(
            curves=(
                br.RaceCurve(
                    key=br.BOT_SERIES_KEY, name=br.BOT_DISPLAY_NAME, kind=br.KIND_BOT,
                    basis=br.BASIS_BOT_REALIZED_NET, source="trade_events:counterfactual",
                    points=(br.CurvePoint("2026-06-30", 100.0), br.CurvePoint("2026-07-28", 100.05)),
                    n_points=2, n_observations=8, first_date="2026-06-30",
                    last_date="2026-07-28", anchored=True,
                    ret_1m=0.05, ret_3m=None, ret_1y=None, ann_pct=None, coverage_days=28,
                    n_closed_trades=19, net_available=True, equity_base_krw=20_000_000.0,
                    fetched_at_utc=None, blank_reason="청산 표본 19건 — 수익률 비교는 통계적으로 얇다",
                ),
                br.RaceCurve(
                    key="buffett", name="워런 버핏(버크셔 BRK-B)", kind=br.KIND_US_EQUITY,
                    basis=br.BASIS_ADJUSTED_CLOSE, source="yahoo:BRK-B",
                    points=(br.CurvePoint("2026-06-30", 100.0), br.CurvePoint("2026-07-31", 102.23)),
                    n_points=2, n_observations=23, first_date="2025-08-01",
                    last_date="2026-07-31", anchored=True,
                    ret_1m=2.36, ret_3m=8.15, ret_1y=8.18, ann_pct=8.21, coverage_days=364,
                    n_closed_trades=None, net_available=None, equity_base_krw=None,
                    fetched_at_utc="2026-08-01T22:47:52+00:00", blank_reason=None,
                ),
                br.RaceCurve(
                    key="cathie", name="캐시 우드(ARKK)", kind=br.KIND_US_EQUITY, basis=None,
                    source="yahoo:ARKK", points=(), n_points=0, n_observations=0,
                    first_date=None, last_date=None,
                    anchored=False, ret_1m=None, ret_3m=None, ret_1y=None, ann_pct=None,
                    coverage_days=None, n_closed_trades=None, net_available=None,
                    equity_base_krw=None, fetched_at_utc=None,
                    blank_reason="ARKK 일봉 미확보(무응답 또는 신원 불일치) — 값을 지어내지 않는다.",
                ),
            ),
            anchor_date="2026-06-30", window_days=31,
            as_of="2026-08-01T22:47:50+00:00", blank_reason=None,
        )


def _reset_race_cache(monkeypatch):
    monkeypatch.setitem(surface_export._benchmark_race_cache, "at_mono", None)
    monkeypatch.setitem(surface_export._benchmark_race_cache, "section", None)


def test_benchmark_race_section_projects_curves_with_their_basis(tmp_path, monkeypatch):
    """곡선·기간수익률·정체(basis)·표본 진단이 함께 나간다 — 숫자만 내보내면 화면이 정체를 모른다."""
    _reset_race_cache(monkeypatch)
    section = surface_export._benchmark_race_live(
        _settings(tmp_path), provider=_StubRaceProvider()
    )

    assert section["schema"] == "benchmark_race.v1"
    assert section["status"] == "OBSERVED"
    assert section["anchor_date"] == "2026-06-30" and section["window_days"] == 31
    rows = {r["key"]: r for r in section["series"]}
    assert set(rows) == {"bot", "buffett", "cathie"}
    bot = rows["bot"]
    assert bot["name"] == "KAIVROS"                       # 표시명 SSOT(카이브로스 확정 2026-08-02)
    assert bot["basis"] == "REALIZED_NET_EQUITY"         # 실현 손익 누적 — 시가평가가 아니다
    assert bot["points"][0] == {"date": "2026-06-30", "value": 100.0}
    assert bot["n_closed_trades"] == 19 and bot["net_available"] is True
    assert bot["equity_base_krw"] == 20_000_000.0
    assert rows["buffett"]["ret_1y"] == 8.18 and rows["buffett"]["anchored"] is True
    # 결손 축은 행이 사라지지 않고 사유를 갖는다(빈칸을 숨기지 않는다).
    assert rows["cathie"]["points"] == [] and rows["cathie"]["blank_reason"]


def test_benchmark_race_ttl_holds_the_section_for_six_hours(tmp_path, monkeypatch):
    """일봉 축이라 6시간 TTL. 세션 절전 게이트는 걸지 않는다(미장 종가는 한국 새벽에 확정된다)."""
    provider = _StubRaceProvider()
    monkeypatch.setattr(surface_export, "_benchmark_race_provider", provider)
    _reset_race_cache(monkeypatch)

    clock = {"t": 1000.0}
    monkeypatch.setattr(surface_export._time, "monotonic", lambda: clock["t"])

    first = surface_export._benchmark_race_live(_settings(tmp_path))
    clock["t"] += surface_export._BENCHMARK_RACE_TTL_SEC - 1.0
    cached = surface_export._benchmark_race_live(_settings(tmp_path))
    assert provider.calls == 1 and cached is first

    clock["t"] += 2.0
    surface_export._benchmark_race_live(_settings(tmp_path))
    assert provider.calls == 2


def test_benchmark_race_blank_is_honest_when_the_provider_breaks(tmp_path, monkeypatch):
    """provider 가 터져도 export 는 죽지 않고 **사유가 남는다**(조용한 빈 섹션 금지)."""
    _reset_race_cache(monkeypatch)

    class _Boom:
        def snapshot(self, **_kw):
            raise RuntimeError("board down")

    section = surface_export._benchmark_race_live(_settings(tmp_path), provider=_Boom())
    assert section["status"] == "EMPTY" and section["series"] == []
    assert section["blank_reason"] and section["anchor_date"] is None


def test_build_surface_snapshot_includes_benchmark_race(tmp_path, monkeypatch):
    """스냅샷 조립이 레이스 섹션을 낸다 — 자격증명·네트워크 없는 테스트 환경에서도 키가 산다."""
    monkeypatch.setattr(surface_export, "_benchmark_race_provider", _StubRaceProvider())
    monkeypatch.setattr(desk_live_axes, "_kr_night_provider", _StubNightProvider())
    _reset_race_cache(monkeypatch)
    _reset_night_cache(monkeypatch)

    snap = surface_export.build_surface_snapshot(_settings(tmp_path), now=_NOW)
    section = snap["benchmark_race"]
    assert {"series", "anchor_date", "window_days", "schema"} <= set(section)
    assert snap["section_health"]["benchmark_race"]          # finalize 가 섹션을 인지한다
    assert "benchmark_race" in surface_export._SURFACE_SECTION_KEYS


def test_offline_refresh_marks_benchmark_race_not_requested(tmp_path):
    """무네트워크 one-shot refresh 는 레이스 축을 조용히 비우지 않고 NOT_REQUESTED 로 말한다."""
    snap = surface_export.build_surface_snapshot(
        _settings(tmp_path), now=_NOW, allow_network_enrichment=False
    )
    section = snap["benchmark_race"]
    assert section["status"] == "NOT_REQUESTED" and section["blank_reason"]
    assert snap["section_health"]["benchmark_race"] == "UNSUPPORTED"


def test_dashboard_reader_passes_benchmark_race_through(tmp_path, monkeypatch):
    """판독층 화이트리스트 누락 = 화면에서 조용히 사라짐. 봇-off 미러도 같은 키를 유지한다."""
    from stockbot.surface.dashboard.surface_reader import _SECTION_KEYS, SurfaceReader

    assert "benchmark_race" in _SECTION_KEYS
    monkeypatch.setattr(surface_export, "_benchmark_race_provider", _StubRaceProvider())
    monkeypatch.setattr(desk_live_axes, "_kr_night_provider", _StubNightProvider())
    _reset_race_cache(monkeypatch)
    _reset_night_cache(monkeypatch)
    surface_export.export_surface_snapshot(_settings(tmp_path), now=_NOW)

    read = SurfaceReader(surface_snapshot_path(tmp_path / "observe")).state()
    assert read["data_status"] == "live"
    assert read["benchmark_race"]["series"][0]["key"] == "bot"

    offline = SurfaceReader(tmp_path / "nope.json").state()
    assert set(offline["benchmark_race"]) >= {"series", "anchor_date", "window_days"}
    assert offline["benchmark_race"]["blank_reason"]
    assert offline["section_health"]["benchmark_race"] == "OFFLINE"


class _StubMacroProvider:
    """ECOS 매크로 provider 스텁(네트워크 0) — 관측 1축 + 결손 1축 + 파생 2축."""

    def __init__(self):
        self.calls = 0

    def snapshot(self, **_kw):
        from stockbot.markets.kr.sources import ecos_macro as em

        self.calls += 1
        return em.EcosMacroSnapshot(
            status=em.STATUS_OBSERVED,
            indicators=(
                em.MacroIndicator(
                    key="base_rate", name="한국은행 기준금리", freq=em.FREQ_DAILY,
                    value=2.75, prev=2.5, change=0.25, change_pct=10.0,
                    unit="연%", item_name="한국은행 기준금리",
                    asof="2026-07-31", prev_asof="2026-07-30",
                    series=(em.SeriesPoint("2026-07-30", 2.5), em.SeriesPoint("2026-07-31", 2.75)),
                    n_observations=30, source=em.ECOS_SOURCE, blank_reason=None,
                ),
                em.MacroIndicator(
                    key="m2", name="M2(평잔·계절조정)", freq=em.FREQ_MONTHLY,
                    value=None, prev=None, change=None, change_pct=None,
                    unit=None, item_name=None, asof=None, prev_asof=None,
                    series=(), n_observations=0, source=em.ECOS_SOURCE,
                    blank_reason="ECOS 오류 ERROR-602: 과도한 OpenAPI호출",
                ),
            ),
            derived={
                "term_spread": em.MacroDerived(
                    key="term_spread", name="국고채 장단기 스프레드(10년-3년)", unit="%p",
                    value=0.457, prev=0.5, change=-0.043,
                    asof="2026-07-31", prev_asof="2026-07-30",
                    series=(em.SeriesPoint("2026-07-31", 0.457),), n_observations=30,
                    blank_reason=None,
                ),
                "cpi_yoy": em.MacroDerived(
                    key="cpi_yoy", name="소비자물가 전년동월비(총지수 자체 계산)", unit="%",
                    value=None, prev=None, change=None, asof=None, prev_asof=None,
                    series=(), n_observations=0,
                    blank_reason="CPI 총지수 관측 결손 — 전년동월비 산출 불가.",
                ),
            },
            as_of="2026-08-02T00:30:00+00:00",
            blank_reason=None,
        )


def _reset_macro_cache(monkeypatch):
    monkeypatch.setitem(surface_export._macro_kr_cache, "at_mono", None)
    monkeypatch.setitem(surface_export._macro_kr_cache, "section", None)
    monkeypatch.setattr(surface_export, "_macro_kr_provider", None)


def test_macro_kr_section_projects_indicators_with_bok_provenance(tmp_path, monkeypatch):
    """값·직전·변화와 함께 **한국은행이 붙인 이름/단위**가 나간다 — 숫자만 내면 정체를 모른다."""
    _reset_macro_cache(monkeypatch)
    section = surface_export._macro_kr_live(_settings(tmp_path), provider=_StubMacroProvider())

    assert section["schema"] == "macro_kr.v1" and section["status"] == "OBSERVED"
    rows = {row["key"]: row for row in section["indicators"]}
    assert rows["base_rate"]["value"] == 2.75 and rows["base_rate"]["prev"] == 2.5
    assert rows["base_rate"]["unit"] == "연%" and rows["base_rate"]["item_name"] == "한국은행 기준금리"
    assert rows["base_rate"]["freq"] == "D" and rows["base_rate"]["asof"] == "2026-07-31"
    assert rows["base_rate"]["series"][0] == {"t": "2026-07-30", "v": 2.5}
    # 다운샘플을 숨기지 않는다(실린 점 2개 · 원 관측 30개).
    assert rows["base_rate"]["n_observations"] == 30
    # 결손 축은 행이 사라지지 않고 사유를 갖는다.
    assert rows["m2"]["value"] is None and "ERROR-602" in rows["m2"]["blank_reason"]
    assert section["derived"]["term_spread"]["value"] == 0.457
    assert section["derived"]["cpi_yoy"]["value"] is None
    assert section["derived"]["cpi_yoy"]["blank_reason"]


def test_macro_kr_ttl_holds_the_section_for_six_hours(tmp_path, monkeypatch):
    """최고 해상도가 일별인 축이라 6시간 TTL(ECOS 는 3분 300콜에서 30분 차단)."""
    provider = _StubMacroProvider()
    _reset_macro_cache(monkeypatch)
    monkeypatch.setattr(surface_export, "_macro_kr_provider", provider)

    clock = {"t": 5000.0}
    monkeypatch.setattr(surface_export._time, "monotonic", lambda: clock["t"])
    settings = _settings(tmp_path, BOK_API_KEY="test-key-not-used-by-stub")

    first = surface_export._macro_kr_live(settings)
    clock["t"] += surface_export._MACRO_KR_TTL_SEC - 1.0
    cached = surface_export._macro_kr_live(settings)
    assert provider.calls == 1 and cached is first

    clock["t"] += 2.0
    surface_export._macro_kr_live(settings)
    assert provider.calls == 2


def test_macro_kr_without_a_key_is_not_configured_and_never_cached(tmp_path, monkeypatch):
    """키 미설정 = 네트워크 0 · 값 날조 0 · **캐시 금지**(env 영속 직후 바로 살아나야 한다)."""
    _reset_macro_cache(monkeypatch)
    section = surface_export._macro_kr_live(_settings(tmp_path))

    assert section["status"] == "NOT_CONFIGURED"
    assert section["blank_reason"] == "BOK_API_KEY 미설정 — env 영속 대기"
    assert section["indicators"] == [] and section["derived"] == {}
    assert surface_export._macro_kr_cache["at_mono"] is None      # 6시간 굳히기 금지
    assert surface_export._macro_kr_provider is None              # 키 없이 provider 를 만들지 않는다

    # 키가 생기면 같은 프로세스에서 다음 export 가 즉시 관측으로 전환된다.
    provider = _StubMacroProvider()
    monkeypatch.setattr(surface_export, "_macro_kr_provider", provider)
    revived = surface_export._macro_kr_live(_settings(tmp_path, BOK_API_KEY="present"))
    assert revived["status"] == "OBSERVED" and provider.calls == 1


def test_macro_kr_blank_is_honest_when_the_provider_breaks(tmp_path, monkeypatch):
    """provider 가 터져도 export 는 죽지 않고 사유가 남는다(조용한 빈 섹션 금지)."""
    _reset_macro_cache(monkeypatch)

    class _Boom:
        def snapshot(self, **_kw):
            raise RuntimeError("ecos down https://ecos.bok.or.kr/api/StatisticSearch/SECRET/json")

    section = surface_export._macro_kr_live(_settings(tmp_path), provider=_Boom())
    assert section["status"] == "EMPTY" and section["indicators"] == []
    # 사유에 예외 **메시지**를 싣지 않는다 — 이 경로의 메시지엔 요청 URL(=키)이 섞일 수 있다.
    assert "SECRET" not in section["blank_reason"] and "RuntimeError" in section["blank_reason"]


def test_build_surface_snapshot_includes_macro_kr(tmp_path, monkeypatch):
    """스냅샷 조립이 매크로 섹션을 낸다 — 키 없는 테스트 환경에서도 키가 살고 상태가 정직하다."""
    monkeypatch.setattr(surface_export, "_benchmark_race_provider", _StubRaceProvider())
    monkeypatch.setattr(desk_live_axes, "_kr_night_provider", _StubNightProvider())
    _reset_race_cache(monkeypatch)
    _reset_night_cache(monkeypatch)
    _reset_macro_cache(monkeypatch)

    snap = surface_export.build_surface_snapshot(_settings(tmp_path), now=_NOW)
    section = snap["macro_kr"]
    assert {"indicators", "derived", "schema", "status"} <= set(section)
    assert section["status"] == "NOT_CONFIGURED"
    # NOT_CONFIGURED 를 LIVE 로 읽으면 화면이 "정상 관측 중"이라 거짓말한다.
    assert snap["section_health"]["macro_kr"] == "UNSUPPORTED"
    assert "macro_kr" in surface_export._SURFACE_SECTION_KEYS


def test_offline_refresh_marks_macro_kr_not_requested(tmp_path):
    """무네트워크 one-shot refresh 는 매크로 축을 조용히 비우지 않고 NOT_REQUESTED 로 말한다."""
    snap = surface_export.build_surface_snapshot(
        _settings(tmp_path), now=_NOW, allow_network_enrichment=False
    )
    section = snap["macro_kr"]
    assert section["status"] == "NOT_REQUESTED" and section["blank_reason"]
    assert snap["section_health"]["macro_kr"] == "UNSUPPORTED"


def test_dashboard_reader_passes_macro_kr_through(tmp_path, monkeypatch):
    """판독층 화이트리스트 누락 = 화면에서 조용히 사라짐. 봇-off 미러도 같은 키를 유지한다."""
    from stockbot.surface.dashboard.surface_reader import _SECTION_KEYS, SurfaceReader

    assert "macro_kr" in _SECTION_KEYS
    monkeypatch.setattr(surface_export, "_benchmark_race_provider", _StubRaceProvider())
    monkeypatch.setattr(desk_live_axes, "_kr_night_provider", _StubNightProvider())
    _reset_race_cache(monkeypatch)
    _reset_night_cache(monkeypatch)
    _reset_macro_cache(monkeypatch)
    monkeypatch.setattr(surface_export, "_macro_kr_provider", _StubMacroProvider())
    surface_export.export_surface_snapshot(
        _settings(tmp_path, BOK_API_KEY="present"), now=_NOW
    )

    read = SurfaceReader(surface_snapshot_path(tmp_path / "observe")).state()
    assert read["data_status"] == "live"
    assert read["macro_kr"]["indicators"][0]["key"] == "base_rate"
    assert read["macro_kr"]["derived"]["term_spread"]["value"] == 0.457

    offline = SurfaceReader(tmp_path / "nope.json").state()
    assert set(offline["macro_kr"]) >= {"indicators", "derived", "schema"}
    assert offline["macro_kr"]["blank_reason"]
    assert offline["section_health"]["macro_kr"] == "OFFLINE"


class _StubCustomsProvider:
    """관세청 순별 수출입 provider 스텁(네트워크 0) — 관측 1축 + 결손 1축.

    실제 조립은 provider 소관이라 여기서는 **표면 투영 계약**만 잠근다(값의 의미는
    tests/unit/test_customs_trade.py 가 검증한다).
    """

    def __init__(self):
        self.calls = 0

    def snapshot(self, **_kw):
        from stockbot.markets.kr.sources import customs_trade as ct

        self.calls += 1
        rows = (
            ct.SlotRow(
                code="00", label="전체", label_status=ct.LABEL_CONFIRMED, field="itemUsdAmt00",
                value=22_000_000.0, prior_value=20_000_000.0, yoy_pct=10.0,
                is_total=True, rank=None, blank_reason=None,
            ),
            ct.SlotRow(
                code="01", label="반도체", label_status=ct.LABEL_CONFIRMED, field="itemUsdAmt01",
                value=7_500_000.0, prior_value=6_000_000.0, yoy_pct=25.0,
                is_total=False, rank=1, blank_reason=None,
            ),
            ct.SlotRow(
                code="07", label=None, label_status=ct.LABEL_UNKNOWN, field="itemUsdAmt07",
                value=1_420_000.0, prior_value=None, yoy_pct=None,
                is_total=False, rank=None,
                blank_reason="슬롯 라벨 미확인(첫 라이브 콜 확정 대상)",
            ),
        )
        observed = ct.DatasetObservation(
            key="export_item", name="수출 품목별 순별 실적", flow=ct.FLOW_EXPORT,
            dimension=ct.DIMENSION_ITEM, status=ct.STATUS_OBSERVED,
            period_year=2026, period_month=7, period_slot="2",
            period_label="2026-07 순별 2", prior_period_label="2025-07 순별 2",
            period_semantics=ct.SEMANTICS_CUMULATIVE,
            period_semantics_reason="누적 판정(완결 월 2개 · 배율 중앙값 3.00).",
            rows=rows, field_prefix="item", n_records=5, n_prior_records=5, total_count=5,
            slots_by_month={"2026-06": 3, "2026-07": 2}, blank_reason=None,
        )
        broken = ct.DatasetObservation(
            key="import_item", name="수입 품목별 순별 실적", flow=ct.FLOW_IMPORT,
            dimension=ct.DIMENSION_ITEM, status=ct.STATUS_EMPTY,
            period_year=None, period_month=None, period_slot=None,
            period_label=None, prior_period_label=None,
            period_semantics=ct.SEMANTICS_UNDETERMINED,
            period_semantics_reason="완결 월 표본 0.",
            rows=(), field_prefix=None, n_records=0, n_prior_records=0, total_count=None,
            slots_by_month={}, blank_reason="관세청 조회 실패(ConnectTimeout).",
        )
        datasets = (observed, broken)
        highlights = ct.build_highlights(datasets, semantics=ct.SEMANTICS_CUMULATIVE)
        return ct.CustomsTradeSnapshot(
            status=ct.STATUS_OBSERVED, unit=ct.UNIT_LABEL,
            period_semantics=ct.SEMANTICS_CUMULATIVE,
            period_semantics_reason="누적 판정(완결 월 2개 · 배율 중앙값 3.00).",
            headline=next(item for item in highlights if item.key == ct.HEADLINE_KEY),
            highlights=highlights, datasets=datasets,
            as_of="2026-08-02T00:30:00+00:00", blank_reason=None,
        )


def _reset_customs_cache(monkeypatch):
    monkeypatch.setitem(surface_export._customs_trade_cache, "at_mono", None)
    monkeypatch.setitem(surface_export._customs_trade_cache, "section", None)
    monkeypatch.setattr(surface_export, "_customs_trade_provider", None)


def test_customs_trade_section_projects_rows_with_observed_provenance(tmp_path, monkeypatch):
    """값·전년비와 함께 **관측된 필드명·라벨 확신도·구간 판정 근거**가 나간다."""
    _reset_customs_cache(monkeypatch)
    section = surface_export._customs_trade_live(
        _settings(tmp_path), provider=_StubCustomsProvider()
    )

    assert section["schema"] == "customs_trade.v1" and section["status"] == "OBSERVED"
    assert section["unit"] == "천달러"
    # 구간 의미는 판정 결과 + 근거가 함께 간다(우리 가정이 아니라 데이터가 말한다).
    assert section["period_semantics"] == "CUMULATIVE" and section["period_semantics_reason"]
    assert "누적" in section["period_note"]
    # 헤드라인 = 반도체 수출 순별 전년동기비.
    assert section["headline"]["key"] == "semiconductor_export"
    assert section["headline"]["yoy_pct"] == 25.0
    assert section["headline"]["period_label"] == "2026-07 순별 2"
    assert section["headline"]["prior_period_label"] == "2025-07 순별 2"

    datasets = {item["key"]: item for item in section["datasets"]}
    rows = {row["code"]: row for row in datasets["export_item"]["rows"]}
    assert rows["01"]["value"] == 7_500_000.0 and rows["01"]["rank"] == 1
    # field = 응답에서 관측한 실제 태그명(첫 라이브에서 스펙 대조에 쓴다).
    assert rows["01"]["field"] == "itemUsdAmt01"
    assert rows["00"]["is_total"] is True and rows["00"]["rank"] is None
    # 라벨 미확인 슬롯은 라벨을 비우고 순위에서 빠지되 **행은 남는다**.
    assert rows["07"]["label"] is None and rows["07"]["label_status"] == "UNKNOWN"
    assert rows["07"]["rank"] is None and rows["07"]["blank_reason"]
    assert datasets["export_item"]["slots_by_month"] == {"2026-06": 3, "2026-07": 2}
    # 결손 데이터셋은 사라지지 않고 사유를 갖는다(축별 실패 격리).
    assert datasets["import_item"]["status"] == "EMPTY"
    assert "ConnectTimeout" in datasets["import_item"]["blank_reason"]
    # 그 데이터셋에 걸린 하이라이트도 값 없이 사유만 남는다.
    capex = next(
        item for item in section["highlights"] if item["key"] == "semiconductor_equipment_import"
    )
    assert capex["value"] is None and capex["blank_reason"]


def test_customs_trade_ttl_holds_the_section_for_twelve_hours(tmp_path, monkeypatch):
    """공표가 월 3회(11·21·익월 1일)라 12시간 TTL 이면 공표 당일 안에 반드시 잡힌다."""
    provider = _StubCustomsProvider()
    _reset_customs_cache(monkeypatch)
    monkeypatch.setattr(surface_export, "_customs_trade_provider", provider)

    clock = {"t": 5000.0}
    monkeypatch.setattr(surface_export._time, "monotonic", lambda: clock["t"])
    settings = _settings(tmp_path, CUSTOMS_API_KEY="test-key-not-used-by-stub")

    first = surface_export._customs_trade_live(settings)
    clock["t"] += surface_export._CUSTOMS_TRADE_TTL_SEC - 1.0
    cached = surface_export._customs_trade_live(settings)
    assert provider.calls == 1 and cached is first

    clock["t"] += 2.0
    surface_export._customs_trade_live(settings)
    assert provider.calls == 2


def test_customs_trade_without_a_key_is_not_configured_and_never_cached(tmp_path, monkeypatch):
    """키 미설정 = 네트워크 0 · 값 날조 0 · **캐시 금지**(env 영속 직후 바로 살아나야 한다)."""
    _reset_customs_cache(monkeypatch)
    section = surface_export._customs_trade_live(_settings(tmp_path))

    assert section["status"] == "NOT_CONFIGURED"
    assert section["blank_reason"] == "CUSTOMS_API_KEY 미설정 — env 영속 대기"
    assert section["datasets"] == [] and section["highlights"] == []
    assert surface_export._customs_trade_cache["at_mono"] is None    # 12시간 굳히기 금지
    assert surface_export._customs_trade_provider is None            # 키 없이 provider 를 만들지 않는다

    # 키가 생기면 같은 프로세스에서 다음 export 가 즉시 관측으로 전환된다.
    provider = _StubCustomsProvider()
    monkeypatch.setattr(surface_export, "_customs_trade_provider", provider)
    revived = surface_export._customs_trade_live(
        _settings(tmp_path, CUSTOMS_API_KEY="present")
    )
    assert revived["status"] == "OBSERVED" and provider.calls == 1


def test_customs_trade_blank_is_honest_when_the_provider_breaks(tmp_path, monkeypatch):
    """provider 가 터져도 export 는 죽지 않고 사유가 남는다(조용한 빈 섹션 금지)."""
    _reset_customs_cache(monkeypatch)

    class _Boom:
        def snapshot(self, **_kw):
            raise RuntimeError("customs down https://apis.data.go.kr/1220000?serviceKey=SECRET")

    section = surface_export._customs_trade_live(_settings(tmp_path), provider=_Boom())
    assert section["status"] == "EMPTY" and section["datasets"] == []
    # 사유에 예외 **메시지**를 싣지 않는다 — 이 경로의 메시지엔 요청 URL(=키)이 섞일 수 있다.
    assert "SECRET" not in section["blank_reason"] and "RuntimeError" in section["blank_reason"]


def test_customs_trade_blank_mirrors_the_provider_constants():
    """빈 섹션의 하드코딩 문자열이 provider 상수에서 발산하지 않는다(§6 drift 가드)."""
    from stockbot.markets.kr.sources import customs_trade as ct

    blank = surface_export._customs_trade_blank("reason")
    assert blank["schema"] == ct.CUSTOMS_TRADE_SCHEMA
    assert blank["source"] == ct.CUSTOMS_SOURCE
    assert blank["unit"] == ct.UNIT_LABEL
    assert blank["period_semantics"] == ct.SEMANTICS_UNDETERMINED


def test_build_surface_snapshot_includes_customs_trade(tmp_path, monkeypatch):
    """스냅샷 조립이 수출입 섹션을 낸다 — 키 없는 환경에서도 키가 살고 상태가 정직하다."""
    monkeypatch.setattr(surface_export, "_benchmark_race_provider", _StubRaceProvider())
    monkeypatch.setattr(desk_live_axes, "_kr_night_provider", _StubNightProvider())
    _reset_race_cache(monkeypatch)
    _reset_night_cache(monkeypatch)
    _reset_macro_cache(monkeypatch)
    _reset_customs_cache(monkeypatch)

    snap = surface_export.build_surface_snapshot(_settings(tmp_path), now=_NOW)
    section = snap["customs_trade"]
    assert {"headline", "highlights", "datasets", "schema", "status"} <= set(section)
    assert section["status"] == "NOT_CONFIGURED"
    # NOT_CONFIGURED 를 LIVE 로 읽으면 화면이 "정상 관측 중"이라 거짓말한다.
    assert snap["section_health"]["customs_trade"] == "UNSUPPORTED"
    assert "customs_trade" in surface_export._SURFACE_SECTION_KEYS


def test_offline_refresh_marks_customs_trade_not_requested(tmp_path):
    """무네트워크 one-shot refresh 는 수출입 축을 조용히 비우지 않고 NOT_REQUESTED 로 말한다."""
    snap = surface_export.build_surface_snapshot(
        _settings(tmp_path), now=_NOW, allow_network_enrichment=False
    )
    section = snap["customs_trade"]
    assert section["status"] == "NOT_REQUESTED" and section["blank_reason"]
    assert snap["section_health"]["customs_trade"] == "UNSUPPORTED"


def test_dashboard_reader_passes_customs_trade_through(tmp_path, monkeypatch):
    """판독층 화이트리스트 누락 = 화면에서 조용히 사라짐. 봇-off 미러도 같은 키를 유지한다."""
    from stockbot.surface.dashboard.surface_reader import _SECTION_KEYS, SurfaceReader

    assert "customs_trade" in _SECTION_KEYS
    monkeypatch.setattr(surface_export, "_benchmark_race_provider", _StubRaceProvider())
    monkeypatch.setattr(desk_live_axes, "_kr_night_provider", _StubNightProvider())
    _reset_race_cache(monkeypatch)
    _reset_night_cache(monkeypatch)
    _reset_macro_cache(monkeypatch)
    _reset_customs_cache(monkeypatch)
    monkeypatch.setattr(surface_export, "_customs_trade_provider", _StubCustomsProvider())
    surface_export.export_surface_snapshot(
        _settings(tmp_path, CUSTOMS_API_KEY="present"), now=_NOW
    )

    read = SurfaceReader(surface_snapshot_path(tmp_path / "observe")).state()
    assert read["data_status"] == "live"
    assert read["customs_trade"]["headline"]["yoy_pct"] == 25.0
    assert read["customs_trade"]["datasets"][0]["rows"][0]["code"] == "00"

    offline = SurfaceReader(tmp_path / "nope.json").state()
    assert set(offline["customs_trade"]) >= {"headline", "highlights", "datasets", "schema"}
    assert offline["customs_trade"]["blank_reason"]
    assert offline["section_health"]["customs_trade"] == "OFFLINE"


def test_yahoo_daily_fetch_isolates_one_failed_symbol(monkeypatch):
    """일봉 fetch 는 심볼 단위 격리 — 한 심볼 실패가 나머지 곡선을 죽이지 않는다."""
    class _Resp:
        def __init__(self, symbol):
            self._symbol = symbol

        def raise_for_status(self):
            return None

        def json(self):
            return {"chart": {"result": [{"meta": {"symbol": self._symbol}}]}}

    class _Client:
        def __enter__(self):
            return self

        def __exit__(self, *_a):
            return False

        def get(self, url, **_k):
            if "ARKK" in url:
                raise RuntimeError("boom")
            return _Resp(url.rsplit("/", 1)[-1])

    import httpx
    monkeypatch.setattr(httpx, "Client", lambda *a, **k: _Client())
    out = surface_export._fetch_yahoo_daily_charts_once(("BRK-B", "ARKK", "^GSPC"))

    assert set(out) == {"BRK-B", "^GSPC"}       # 실패 심볼은 키 누락으로 표현(빈 dict 위장 아님)
    assert out["BRK-B"]["chart"]["result"][0]["meta"]["symbol"] == "BRK-B"
def test_briefing_session_uses_latest_completed_anchor_and_preserves_stale_source_dates() -> None:
    from stockbot.surface.surface_export import build_briefing_session_section

    section = build_briefing_session_section(
        candidates={
            "trading_date": "2026-08-18",
            "market_context": {"asof_session": "2026-08-20"},
        },
        market_flows={"as_of": "2026-08-20"},
        sector_flow={"data_date": "2026-08-20"},
        sector_rs={"ref_date": "20260821"},
        intake_funnel={"trading_date": "2026-08-18"},
    )

    assert section["session_date"] == "2026-08-21"
    assert section["basis"] == "LATEST_COMPLETED_KR_SESSION"
    assert section["source_dates"] == {
        "candidate_scan": "2026-08-18",
        "intake_funnel": "2026-08-18",
        "market_context": "2026-08-20",
        "market_flows": "2026-08-20",
        "sector_flow": "2026-08-20",
        "sector_rs": "2026-08-21",
    }
    assert {row["section"] for row in section["stale_sources"]} == {
        "candidate_scan", "intake_funnel", "market_context", "market_flows", "sector_flow",
    }


# ── DK-8 외부 컨텍스트 결정 피처 배선 ─────────────────────────────────────────────────
def test_ownership_registration_adds_only_active_us_watchlist_symbols(tmp_path):
    us_state = tmp_path / "us" / "state"
    records = add_registration(
        {}, "AAPL", "manual", "US radar", on_date="2026-06-15",
    )
    records = add_registration(
        records, "MSFT", "manual", "removed", on_date="2026-06-15",
    )
    records = remove_registration(
        records, "MSFT", "owner removed", on_date="2026-06-16",
    )
    WatchlistCurationStore(watchlist_path(us_state)).save(records)

    rows, error = surface_export._ownership_registration_rows(
        [{"symbol": "005930", "name": "삼성전자"}], _state_dir(tmp_path),
    )

    assert error is None
    assert [(row["market"], row["symbol"]) for row in rows] == [
        ("KR", "005930"), ("US", "AAPL"),
    ]


def test_surface_ownership_radar_registers_us_watchlist_and_sec_events(
    monkeypatch, tmp_path,
):
    us_state = tmp_path / "us" / "state"
    WatchlistCurationStore(watchlist_path(us_state)).save(add_registration(
        {}, "AAPL", "manual", "US radar", on_date="2026-06-15",
    ))
    monkeypatch.setattr(surface_export, "build_company_analysis_section", lambda *_a, **_k: {
        "status": "VALID",
        "count": 1,
        "errors": [],
        "blank_reason": None,
        "items": [{
            "symbol": "AAPL",
            "market": "US",
            "full": {"governance": {"insider_trades": [{
                "transaction_date": "2026-06-10",
                "filing_date": "2026-06-12",
                "delta_shares": 100,
            }]}},
        }],
    })

    snap = surface_export.build_surface_snapshot(
        _settings(tmp_path), now=_NOW, allow_network_enrichment=False,
    )

    radar = snap["stock_ownership_radar"]
    assert radar["registered_symbols"] == ["AAPL"]
    row = radar["rows"][0]
    assert row["market"] == "US"
    assert row["underlying_events"][0]["event_type"] == "SEC_FORM4"
    assert row["underlying_events"][0]["market"] == "US"


def test_surface_ownership_radar_reports_corrupt_us_watchlist(tmp_path):
    write_json(watchlist_path(tmp_path / "us" / "state"), {
        "version": "watchlist.v999", "records": {},
    })

    snap = surface_export.build_surface_snapshot(
        _settings(tmp_path), now=_NOW, allow_network_enrichment=False,
    )

    radar = snap["stock_ownership_radar"]
    assert radar["status"] == "PARTIAL"
    assert radar["registration_error"]
    assert "US 워치리스트 손상" in radar["error"]


def test_build_surface_snapshot_includes_external_context_features(tmp_path):
    """빈 저장소에서도 축이 살아 있고 정책 신원(버전·권한)을 정직하게 말한다."""
    snap = surface_export.build_surface_snapshot(
        _settings(tmp_path), now=_NOW, allow_network_enrichment=False
    )

    section = snap["external_context_features"]
    assert section["schema"] == "external_context_features.v1"
    assert section["status"] == "EMPTY" and section["rows"] == []
    assert section["blank_reason"] and section["error"] is None
    # 정책은 config 의 커밋된 계약에서 온다(런타임 유일 로드 지점).
    assert section["policy_version"] == "external-context-policy.v2"  # S12-b: 스캐너 수급 레인·US book v2 로 피처 구성 변경 → 스코어카드 코호트 분리
    assert section["authority"] == "SHADOW_DECISION"
    assert "external_context_features" in surface_export._SURFACE_SECTION_KEYS
    assert snap["section_health"]["external_context_features"] == "EMPTY"

    scorecard = snap["signal_scorecard"]
    assert scorecard["status"] == "UNAVAILABLE" and scorecard["summary"] is None
    assert scorecard["horizon_sessions"] == 5
    assert snap["section_health"]["signal_scorecard"] == "UNSUPPORTED"


def test_surface_snapshot_projects_external_context_rows_for_watched_symbols(tmp_path):
    """워치리스트 종목에 저장 분석이 있으면 그룹 점수·커버리지가 표면에 실린다."""
    from stockbot.analysis.company_analysis_store import CompanyAnalysisStore

    sdir = _state_dir(tmp_path)
    WatchlistCurationStore(watchlist_path(sdir)).save(
        add_registration({}, "005930", "manual", "owner note", on_date="2026-06-15")
    )
    CompanyAnalysisStore(tmp_path / "observe").save(_analysis_with_investor_flow())

    snap = surface_export.build_surface_snapshot(
        _settings(tmp_path), now=_NOW, allow_network_enrichment=False
    )

    rows = snap["external_context_features"]["rows"]
    assert [row["symbol"] for row in rows] == ["005930"]
    row = rows[0]
    assert row["groups"]["flow"]["status"] == "OBSERVED"
    assert row["groups"]["flow"]["score"] == 0.6          # 3 연속 동반 순매수 / cap 5
    assert row["groups"]["macro"]["status"] == "UNAVAILABLE"
    assert row["quality_status"] == "INSUFFICIENT_COVERAGE"
    assert row["aggregate_score"] is not None
    # durable 번들이 남아 후속 소비자(분석 맥락·판단 배선)가 같은 사실을 읽는다.
    from stockbot.shared.paths import external_context_bundles_path
    from stockbot.shared.utils.atomic_json import read_json_or_none

    doc = read_json_or_none(external_context_bundles_path(sdir))
    assert doc["schema"] == "external_context_bundles.v1"
    assert doc["symbols"]["005930"]["evidence_ids"]


def _analysis_with_investor_flow():
    """저장 정본 + 일별 수급 시계열(외인·기관 3 연속 동반 순매수)."""
    from stockbot.shared.contracts.company_analysis import (
        InvestorFlowRow,
        InvestorFlowSeries,
    )
    from stockbot.shared.contracts.instrument_evidence import EvidenceHealth, SourceEvidence
    from tests.unit.test_company_analysis import _analysis

    base = _analysis()
    # 계약 규율: 수급 시계열도 **usable evidence 로 pin** 돼야 저장된다(provenance 없는 값 금지).
    evidence = dataclasses.replace(
        base.evidence,
        sections=(
            *base.evidence.sections,
            SourceEvidence(
                section="investor_flow",
                source="kis_investor_flow",
                revision="rev-1",
                as_of="2026-06-15T02:00:00+00:00",
                health=EvidenceHealth.LIVE,
            ),
        ),
    )
    return dataclasses.replace(
        base,
        evidence=evidence,
        investor_flow=InvestorFlowSeries(
            as_of="2026-06-15T02:00:00+00:00",
            source_revision="rev-1",
            source="FHPTJ04160001",
            decomposed=True,
            rows=(
                InvestorFlowRow(
                    date="2026-06-11", foreign_net_value=-10.0, institution_net_value=5.0
                ),
                InvestorFlowRow(
                    date="2026-06-12", foreign_net_value=10.0, institution_net_value=5.0
                ),
                InvestorFlowRow(
                    date="2026-06-13", foreign_net_value=20.0, institution_net_value=6.0
                ),
                InvestorFlowRow(
                    date="2026-06-14", foreign_net_value=30.0, institution_net_value=7.0
                ),
            ),
        ),
    )


def test_dashboard_reader_passes_external_context_features_through(tmp_path):
    """판독층 화이트리스트 누락 = 화면에서 조용히 사라짐. 봇-off 미러도 같은 키를 유지한다."""
    from stockbot.surface.dashboard.surface_reader import _SECTION_KEYS, SurfaceReader

    assert "external_context_features" in _SECTION_KEYS and "signal_scorecard" in _SECTION_KEYS
    surface_export.export_surface_snapshot(
        _settings(tmp_path), now=_NOW, allow_network_enrichment=False
    )

    read = SurfaceReader(surface_snapshot_path(tmp_path / "observe")).state()
    assert read["data_status"] == "live"
    assert read["external_context_features"]["authority"] == "SHADOW_DECISION"

    offline = SurfaceReader(tmp_path / "nope.json").state()
    assert set(offline["external_context_features"]) >= {
        "schema", "status", "rows", "policy_version", "authority",
    }
    assert offline["external_context_features"]["blank_reason"]
    assert offline["section_health"]["signal_scorecard"] == "OFFLINE"


def test_watchlist_disclosure_projection_keeps_row_level_retention_facts(tmp_path):
    """행 단위 보존 격리 결과(UNDATED·사유)가 표면 화이트리스트에서 걸러지지 않는다."""
    from stockbot.shared.paths import watchlist_disclosures_path

    observe = tmp_path / "observe"
    write_json(watchlist_disclosures_path(observe), {
        "schema_version": "watchlist_disclosures.v1",
        "status": "LIVE",
        "fetched_at_utc": "2026-06-15T02:00:00+00:00",
        "rows": [{
            "event_id": "DART:1", "source": "OpenDART", "symbol": "005930",
            "receipt_no": "20260615000001", "title": "기타경영사항",
            "document_status": "FETCH_FAILED",
            "retention_status": "UNDATED",
            "data_issue": "보존 기준 시각 판독 불가",
        }],
    })

    section = surface_export._read_watchlist_disclosures(observe)

    row = section["rows"][0]
    assert row["retention_status"] == "UNDATED"
    assert row["data_issue"] == "보존 기준 시각 판독 불가"


def test_macro_projection_replay_excludes_later_reactions_and_revisions(tmp_path):
    from stockbot.market_data.macro_release_store import MacroReleaseStore

    state = tmp_path / "state"
    path = state / "macro_releases.sqlite3"
    store = MacroReleaseStore(path)
    event_id = "US:BLS:CPI:2026-09-24"
    from tests.unit.test_macro_interpretation import _measured_release
    for row, captured, sha in [
        ({"event_id": event_id, "kind": "CPI", "actual": 2.7,
          "scheduled_at_utc": "2026-09-24T12:30:00Z", "released_at_utc": "2026-09-24T12:30:00Z",
          "survey_consensus": 2.8, "consensus_captured_at_utc": "2026-09-24T12:00:00Z"},
         "2026-09-24T12:30:01Z", "a"),
        ({"event_id": event_id, "actual": 2.6, "reactions": {"NQ": 1.0, "US2Y": -0.1},
          "reaction_quality": "T30M_OBSERVED"}, "2026-09-24T13:10:00Z", "b"),
    ]:
        if row.get("reactions"):
            row = _measured_release({**row, "kind": "CPI", "released_at_utc": "2026-09-24T12:30:00Z"})
        store.capture([row], [{"event_id": event_id, "captured_at_utc": captured,
                               "raw_sha256": sha * 64}])
    before = path.read_bytes()
    early = surface_export._read_macro_release_analysis(state, datetime(2026, 9, 24, 12, 35, tzinfo=UTC))
    assert early["rows"][0]["actual"] == 2.7
    assert early["rows"][0]["surprise"] == pytest.approx(-0.1)
    assert early["rows"][0]["confirmation"] == "UNOBSERVED"
    assert early["reaction_history"] == {}
    late = surface_export._read_macro_release_analysis(state, datetime(2026, 9, 24, 13, 10, tzinfo=UTC))
    assert late["rows"][0]["actual"] == 2.6
    assert late["rows"][0]["confirmation"] == "CONFIRMED_RISK_ON"
    assert late["reaction_history"]["CPI"]["n"] == 1
    assert path.read_bytes() == before


def test_macro_projection_preserves_post_release_consensus_as_raw_without_adopting_it(tmp_path):
    from stockbot.market_data.macro_release_store import MacroReleaseStore

    state = tmp_path / "state"
    row = {"event_id": "US:CPI:2026-09-24", "kind": "CPI", "actual": 2.7,
        "released_at_utc": "2026-09-24T12:30:00Z", "survey_consensus": 2.8,
        "consensus_captured_at_utc": "2026-09-24T13:30:00+01:00"}
    MacroReleaseStore(state / "macro_releases.sqlite3").capture([row], [{
        "event_id": row["event_id"], "captured_at_utc": "2026-09-24T12:31:00Z", "raw_sha256": "c" * 64}])
    projected = surface_export._read_macro_release_analysis(state, datetime(2026, 9, 24, 12, 35, tzinfo=UTC))["rows"][0]
    assert projected["survey_consensus"] is None and projected["survey_consensus_raw"] == 2.8
    assert projected["surprise"] is None and projected["consensus_unavailable_reason"]


def test_macro_release_projection_carries_the_collection_time(tmp_path):
    """해석 산출에는 없는 **수집 시각**을 함께 싣는다 — 결정 피처의 PIT 게이트가 그것만 쓴다."""
    from stockbot.market_data.macro_release_store import MacroReleaseStore

    state = tmp_path / "state"
    row = {
        "schema": "macro_release.v1",
        "event_id": "US:BLS:CPI:2026-06",
        "kind": "CPI",
        "actual": 2.7,
        "survey_consensus": 2.9,
        "received_at_utc": "2026-06-15T02:30:00+00:00",
    }
    MacroReleaseStore(state / "macro_releases.sqlite3").capture([row], [{
        "event_id": row["event_id"],
        "captured_at_utc": row["received_at_utc"],
        "source_type": "FACT",
        "raw_sha256": "b" * 64,
    }])

    section = surface_export._read_macro_release_analysis(
        state, datetime(2026, 6, 16, tzinfo=UTC)
    )

    assert section["status"] == "OBSERVED"
    assert section["rows"][0]["received_at_utc"] == "2026-06-15T02:30:00+00:00"
    assert section["rows"][0]["what_changed"] == "ACTUAL_WITHOUT_CONSENSUS"
    assert section["rows"][0]["survey_consensus"] is None
    assert section["rows"][0]["survey_consensus_raw"] == 2.9
    assert section["rows"][0]["consensus_unavailable_reason"]


def test_macro_projection_splits_foreign_schedule_from_the_us_axis(tmp_path):
    """W11-A: 원장의 비-US 보조 행을 **버리지도 섞지도 않는다** — 별 축(foreign_upcoming)으로 낸다.

    섞으면 미장 카드가 국가 표기 없이 유로존 항목을 미국 일정처럼 보여주고, 버리면 owner 가
    수집한 사실이 화면에서 사라진다(§3-O⑤ 숨김 금지).
    """
    from stockbot.market_data.macro_release_store import MacroReleaseStore

    state = tmp_path / "state"
    store = MacroReleaseStore(state / "macro_releases.sqlite3")
    rows = [
        {
            "schema": "macro_release.v1", "event_id": "US:BLS:CPI:2026-09-10",
            "kind": "CPI", "country": "US",
            "scheduled_at_utc": "2026-09-10T12:30:00+00:00",
            "quality": "OFFICIAL_SCHEDULE",
        },
        {
            "schema": "macro_release.v1",
            "event_id": "EUR:FAIRECONOMY_WEEKLY_EXPORT:GERMAN_PRELIM_CPI_M_M:2026-09-11",
            "kind": "GERMAN_PRELIM_CPI_M_M", "country": "EUR",
            "scheduled_at_utc": "2026-09-11T06:00:00+00:00",
            "title_raw": "German Prelim CPI m/m", "importance_raw": "High",
            "previous_raw": "0.1%",
            "schedule_source": "FAIRECONOMY_WEEKLY_EXPORT",
        },
        {
            "schema": "macro_release.v1",
            "event_id": "JPY:FAIRECONOMY_WEEKLY_EXPORT:BOJ_POLICY_RATE:2026-09-12",
            "kind": "BOJ_POLICY_RATE", "country": "JPY",
            "scheduled_at_utc": "2026-09-12T03:00:00+00:00",
            "title_raw": "BOJ Policy Rate", "importance_raw": "High",
            "schedule_source": "FAIRECONOMY_WEEKLY_EXPORT",
        },
    ]
    store.capture(rows, [
        {
            "event_id": row["event_id"],
            "captured_at_utc": "2026-09-06T00:00:00+00:00",
            "source_type": "FACT", "raw_sha256": "e" * 64,
        }
        for row in rows
    ])

    section = surface_export._read_macro_release_analysis(
        state, datetime(2026, 9, 6, tzinfo=UTC)
    )

    assert [row["event_id"] for row in section["upcoming"]] == ["US:BLS:CPI:2026-09-10"]
    foreign = section["foreign_upcoming"]
    assert [row["country"] for row in foreign] == ["EUR", "JPY"]
    assert foreign[0]["title_raw"] == "German Prelim CPI m/m"
    assert foreign[0]["importance_raw"] == "High"
    # 비-US 행은 숫자 컨센서스 축을 갖지 않는다(생산자가 승격을 막는다 — 화면도 만들지 않는다).
    assert "survey_consensus" not in foreign[0]
    assert section["foreign_countries"] == {"EUR": 1, "JPY": 1}
    assert "서프라이즈" in section["foreign_note"]


def test_kr_calendar_rows_stay_with_their_own_card_not_the_foreign_axis(tmp_path):
    """KR 발표(W4-P0b mods.go.kr)는 전용 카드가 소유한다 — 해외 축에 겹쳐 실으면 두 번 뜬다."""
    from stockbot.market_data.macro_release_store import MacroReleaseStore

    state = tmp_path / "state"
    rows = [
        {
            "schema": "macro_release.v1", "event_id": "KR:MODS:CPI:2026-09-10",
            "kind": "CPI", "country": "KR",
            "scheduled_at_utc": "2026-09-10T00:00:00+00:00",
            "schedule_source": "MODS",
        },
        {
            "schema": "macro_release.v1",
            "event_id": "EUR:FAIRECONOMY_WEEKLY_EXPORT:ECB_RATE:2026-09-11",
            "kind": "ECB_RATE", "country": "EUR",
            "scheduled_at_utc": "2026-09-11T12:15:00+00:00",
            "title_raw": "Main Refinancing Rate",
            "schedule_source": "FAIRECONOMY_WEEKLY_EXPORT",
        },
    ]
    MacroReleaseStore(state / "macro_releases.sqlite3").capture(rows, [
        {
            "event_id": row["event_id"], "captured_at_utc": "2026-09-06T00:00:00+00:00",
            "source_type": "FACT", "raw_sha256": "f" * 64,
        }
        for row in rows
    ])

    section = surface_export._read_macro_release_analysis(
        state, datetime(2026, 9, 6, tzinfo=UTC)
    )

    assert [row["country"] for row in section["foreign_upcoming"]] == ["EUR"]
    assert section["upcoming"] == []          # KR 행이 US 축으로 새지도 않는다


def test_macro_release_projection_carries_reaction_and_consensus_provenance(tmp_path):
    """반응 수집기(DERIVED 스냅샷)가 접힌 이벤트의 타임라인·근거·PIT 증빙이 화면 계약까지 온다."""
    from stockbot.market_data.macro_release_store import MacroReleaseStore

    state = tmp_path / "state"
    store = MacroReleaseStore(state / "macro_releases.sqlite3")
    store.capture([{
        "schema": "macro_release.v1", "event_id": "US:BLS:CPI:2026-08-12",
        "kind": "CPI", "scheduled_at_utc": "2026-08-12T12:30:00+00:00",
        "released_at_utc": "2026-08-12T12:30:00+00:00",
        "actual": 0.2, "unit": "%",
        "survey_consensus": 0.3, "consensus_source": "FAIRECONOMY_WEEKLY_EXPORT",
        "consensus_captured_at_utc": "2026-08-11T01:00:00Z",
        "received_at_utc": "2026-08-12T13:00:00+00:00",
    }], [{
        "event_id": "US:BLS:CPI:2026-08-12",
        "captured_at_utc": "2026-08-12T13:00:00+00:00",
        "source_type": "FACT", "raw_sha256": "c" * 64,
    }])
    store.capture([{
        "event_id": "US:BLS:CPI:2026-08-12",
        "reactions": {"US2Y": -0.03, "DXY": -0.2, "NQ": 0.5, "BTC": 0.9},
        "reaction_timeline": {"NQ": {"5": 0.2, "30": 0.5}},
        "reaction_basis": {"NQ": "나스닥100 선물 %변화"},
        "reaction_windows_min": [5, 30],
        "reaction_quality": "T30M_OBSERVED",
        "reaction_captured_at_utc": "2026-08-12T13:10:00Z",
    }], [{
        "event_id": "US:BLS:CPI:2026-08-12",
        "captured_at_utc": "2026-08-12T13:10:00Z",
        "source_type": "DERIVED", "raw_sha256": "d" * 64,
    }])

    section = surface_export._read_macro_release_analysis(
        state, datetime(2026, 8, 26, tzinfo=UTC)
    )

    row = section["rows"][0]
    assert row["what_changed"] == "BELOW_CONSENSUS"          # 컨센서스가 수치로 살아 왔다
    assert row["confirmation"] == "REACTION_UNVERIFIED"  # observed numbers and unverified receipt differ
    assert row["reaction_quality"] == "T30M_OBSERVED"
    assert row["transmission"] == {} and row["raw_transmission"]["NQ"] == 0.5
    assert row["reaction_validation"]["status"] == "UNVERIFIED"
    assert row["reaction_timeline"]["NQ"]["30"] == 0.5
    assert row["reaction_basis"]["NQ"] == "나스닥100 선물 %변화"
    assert row["reaction_windows_min"] == [5, 30]
    assert row["survey_consensus"] == 0.3
    assert row["consensus_source"] == "FAIRECONOMY_WEEKLY_EXPORT"
    assert row["consensus_captured_at_utc"] == "2026-08-11T01:00:00Z"


def test_macro_projection_upcoming_history_and_first_arrival(tmp_path):
    """①다음 발표(upcoming) = 예상(설문/모델)과 함께 별도 목록 ②반응 이력 = kind 별 관측 분포
    ③도착시각 = actual 이 **처음** 관측된 캡처 시각(감사 A5 — 매 사이클 전진 금지)."""
    from stockbot.market_data.macro_release_store import MacroReleaseStore

    state = tmp_path / "state"
    store = MacroReleaseStore(state / "macro_releases.sqlite3")
    # 발표 완료 + 반응 관측(과거) — actual 은 08-13 에 처음 관측, 08-20 재수집으로 received 전진.
    store.capture([{
        "schema": "macro_release.v1", "event_id": "US:BLS:CPI:2026-08-12", "kind": "CPI",
        "scheduled_at_utc": "2026-08-12T12:30:00Z", "released_at_utc": "2026-08-12T12:30:00Z",
        "actual": 0.1, "received_at_utc": "2026-08-13T00:00:00Z",
    }], [{
        "event_id": "US:BLS:CPI:2026-08-12", "captured_at_utc": "2026-08-13T00:00:00Z",
        "source_type": "FACT", "raw_sha256": "a" * 64,
    }])
    store.capture([{
        "schema": "macro_release.v1", "event_id": "US:BLS:CPI:2026-08-12", "kind": "CPI",
        "scheduled_at_utc": "2026-08-12T12:30:00Z", "released_at_utc": "2026-08-12T12:30:00Z",
        "actual": 0.1, "received_at_utc": "2026-08-20T00:00:00Z",
    }], [{
        "event_id": "US:BLS:CPI:2026-08-12", "captured_at_utc": "2026-08-20T00:00:00Z",
        "source_type": "FACT", "raw_sha256": "b" * 64,
    }])
    from tests.unit.test_macro_interpretation import _measured_release
    measured = _measured_release({"event_id": "US:BLS:CPI:2026-08-12", "actual": .1,
        "released_at_utc": "2026-08-12T12:30:00Z"}, closes={
        "NQ=F": (100.5, 100.5), "ZT=F": (100.05, 100.05),
        "DX-Y.NYB": (100., 100.), "BTCUSDT": (100., 100.)})
    store.capture([measured], [{
        "event_id": "US:BLS:CPI:2026-08-12", "captured_at_utc": "2026-08-13T01:00:00Z",
        "source_type": "DERIVED", "raw_sha256": "c" * 64,
    }])
    # 미래 일정 + 예상(설문·모델)
    store.capture([{
        "schema": "macro_release.v1", "event_id": "US:BLS:CPI:2026-09-10", "kind": "CPI",
        "scheduled_at_utc": "2026-09-10T12:30:00Z", "actual": None,
        "survey_consensus": 0.3, "consensus_captured_at_utc": "2026-08-25T00:00:00Z",
        "model_nowcast": 0.347, "model_nowcast_as_of": "2026-08-25 00:00",
        "model_nowcast_captured_at_utc": "2026-08-25T00:00:00Z",
        "model_nowcast_source": "CLEVELAND_FED_NOWCAST",
        "received_at_utc": "2026-08-25T00:00:00Z",
    }], [{
        "event_id": "US:BLS:CPI:2026-09-10", "captured_at_utc": "2026-08-25T00:00:00Z",
        "source_type": "FACT", "raw_sha256": "d" * 64,
    }])
    store.capture([{
        "event_id": "US:BLS:CPI:2026-09-10",
        "prediction_market_captured_at_utc": "2026-08-25T01:00:00Z",
        "prediction_markets": [{
            "provider": "POLYMARKET",
            "provider_route": "POLYGON_ONCHAIN",
            "mapping_id": "CPI-SEP-YES",
            "market_id": None,
            "condition_id": "0x" + "a" * 64,
            "outcome_token_id": "123",
            "market_slug": "will-cpi-be-above-3-in-september-2026",
            "question": "Will CPI be above 3% in September 2026?",
            "outcome_label": "Yes",
            "probability": 0.63,
            "probability_basis": "LAST_CONFIRMED_ONCHAIN_FILL",
            "observed_at_utc": "2026-08-25T01:00:00Z",
            "provider_updated_at_utc": "2026-08-25T00:59:00Z",
            "market_closes_at_utc": "2026-09-10T12:30:00Z",
            "volume_usd": 125000,
            "liquidity_usd": 12000,
            "source_url": "https://polymarket.com/event/will-cpi-be-above-3-in-september-2026",
            "evidence_url": "https://polygonscan.com/tx/0x" + "b" * 64 + "#eventlog",
            "mapping_basis": "EXACT_ONCHAIN_TOKEN_REGISTRY",
            "identity_verification": "FINALIZED_TRANSACTION_CONDITION_AND_TOKEN_ID",
            "chain_id": 137,
            "confirmation_basis": "POLYGON_FINALIZED_BLOCK_TAG",
            "exchange": "NEG_RISK_CTF",
            "exchange_address": "0xe2222d279d744050d28e00520010520000310f59",
            "side": "BUY",
            "block_number": 92750000,
            "block_hash": "0x" + "c" * 64,
            "transaction_hash": "0x" + "b" * 64,
            "log_index": 7,
            "decision_use": "CONTEXT_ONLY",
            "secret": "must-not-project",
        }, {
            "provider": "UNAPPROVED",
            "probability": 0.99,
            "mapping_basis": "EXACT_ONCHAIN_TOKEN_REGISTRY",
            "decision_use": "CONTEXT_ONLY",
        }],
    }], [{
        "event_id": "US:BLS:CPI:2026-09-10",
        "captured_at_utc": "2026-08-25T01:00:00Z",
        "source_type": "PREDICTION_MARKET",
        "raw_sha256": "e" * 64,
    }])

    section = surface_export._read_macro_release_analysis(
        state, datetime(2026, 8, 26, tzinfo=UTC)
    )

    row = section["rows"][0]
    # 도착시각 = actual 최초 관측(08-13) — 08-20 재수집이 전진시키지 못한다.
    assert row["received_at_utc"] == "2026-08-13T00:00:00Z"
    assert [u["event_id"] for u in section["upcoming"]] == ["US:BLS:CPI:2026-09-10"]
    up = section["upcoming"][0]
    assert up["survey_consensus"] == 0.3 and up["model_nowcast"] == 0.347
    assert up["prediction_market_captured_at_utc"] == "2026-08-25T01:00:00Z"
    assert len(up["prediction_markets"]) == 1
    prediction = up["prediction_markets"][0]
    assert prediction["probability"] == 0.63
    assert prediction["decision_use"] == "CONTEXT_ONLY"
    assert prediction["probability_basis"] == "LAST_CONFIRMED_ONCHAIN_FILL"
    assert prediction["block_number"] == 92750000
    assert prediction["evidence_url"].startswith("https://polygonscan.com/tx/")
    assert "secret" not in prediction
    hist = section["reaction_history"]["CPI"]
    assert hist["n"] == 1
    assert hist["axes"]["NQ"] == {"median_pct": 0.5, "min_pct": 0.5, "max_pct": 0.5, "n": 1}
    assert "표본 분포" in section["reaction_history_basis"]


def test_macro_release_projection_excludes_future_schedules_and_sorts_recent_first(tmp_path):
    from stockbot.market_data.macro_release_store import MacroReleaseStore

    state = tmp_path / "state"
    captured = "2026-08-26T01:00:00+00:00"
    rows = [
        {
            "schema": "macro_release.v1", "event_id": "US:BLS:CPI:2026-08-12",
            "kind": "CPI", "scheduled_at_utc": "2026-08-12T12:30:00+00:00",
            "actual": 0.2, "unit": "%", "actual_basis": "CURRENT_OFFICIAL_SERIES",
            "received_at_utc": captured,
        },
        {
            "schema": "macro_release.v1", "event_id": "US:BLS:NFP:2026-08-07",
            "kind": "NFP", "scheduled_at_utc": "2026-08-07T12:30:00+00:00",
            "actual": 125.0, "unit": "천명", "received_at_utc": captured,
        },
        {
            "schema": "macro_release.v1", "event_id": "US:BLS:PPI:2026-09-10",
            "kind": "PPI", "scheduled_at_utc": "2026-09-10T12:30:00+00:00",
            "actual": None, "received_at_utc": captured,
        },
    ]
    receipts = [
        {
            "event_id": row["event_id"], "captured_at_utc": captured,
            "source_type": "FACT", "raw_sha256": f"{index + 1}" * 64,
        }
        for index, row in enumerate(rows)
    ]
    MacroReleaseStore(state / "macro_releases.sqlite3").capture(rows, receipts)

    section = surface_export._read_macro_release_analysis(
        state, datetime(2026, 8, 26, 1, tzinfo=UTC)
    )

    assert [row["kind"] for row in section["rows"]] == ["CPI", "NFP"]
    assert section["observed_count"] == 2 and section["unobserved_count"] == 0
    assert section["rows"][0]["actual"] == 0.2
    assert section["rows"][0]["actual_basis"] == "CURRENT_OFFICIAL_SERIES"


def _source_health_doc(*rows) -> dict:
    return {
        "schema": "desk_source_health.v1",
        "updated_at_utc": "2026-08-23T03:40:17+00:00",
        "sources": {row["source"]: row for row in rows},
    }


def test_source_health_section_stays_observed_when_every_row_is_healthy(tmp_path):
    """설계된 정직 blank(자격증명 미배선·승인 모델 부재)는 실패가 아니라 결손으로 센다."""
    state = tmp_path / "state"
    state.mkdir()
    write_json(state / "desk_source_health.json", _source_health_doc(
        {"source": "kr_market_news", "status": "OK", "row_count": 37, "error": None,
         "error_code": None, "stalled": False},
        {"source": "open_gap_forecast", "status": "UNAVAILABLE_NO_APPROVED_MODEL",
         "row_count": 0, "error": None, "error_code": None, "stalled": False},
    ))

    section = surface_export._read_source_health(state)

    assert section["status"] == "OBSERVED"
    assert (section["ok_count"], section["blank_count"], section["problem_count"]) == (1, 1, 0)
    assert section["partial_reason"] is None
    bearing = {row["source"]: row["data_bearing"] for row in section["rows"]}
    assert bearing == {"kr_market_news": True, "open_gap_forecast": False}


def test_stalled_or_failed_source_degrades_the_section_to_partial(tmp_path):
    """정지·오류 행이 있는데 섹션이 OBSERVED 로 나가면 section_health 가 LIVE 로 떨어져
    화면 전역 신선도 배지가 "전 구획 정상 관측"이라고 거짓말한다(§3-O② 조용한 폴백)."""
    state = tmp_path / "state"
    state.mkdir()
    write_json(state / "desk_source_health.json", _source_health_doc(
        {"source": "kr_market_news", "status": "OK", "row_count": 37, "error": None,
         "error_code": None, "stalled": False},
        {"source": "linked_ideas", "status": "RUNNING", "row_count": None,
         "error": "lease 만료", "error_code": "SOURCE_LEASE_EXPIRED", "stalled": True},
        {"source": "stock_ownership", "status": "ERROR", "row_count": None,
         "error": "provider 500", "error_code": "SOURCE_REFRESH_ERROR", "stalled": False},
    ))

    section = surface_export._read_source_health(state)

    assert section["status"] == "PARTIAL"
    assert surface_export._section_health(section) == ("PARTIAL", None)
    assert section["problem_sources"] == ["linked_ideas", "stock_ownership"]
    assert "linked_ideas" in section["partial_reason"]
    assert section["error"] is None  # 섹션 판독 자체는 성공했다(BROKEN 으로 부풀리지 않는다)


def test_shadow_position_view_carries_management_axes_from_the_ledger():
    """W13 후속: 원장에 있던 atr_at_entry·structure_lo 가 화이트리스트를 통과한다(부재 = None, 재계산 0)."""
    rec = _shadow_pos_record("005930", last_seen=106.0)
    rec["position"]["atr_at_entry"] = 2.5
    rec["position"]["structure_lo"] = 97.4
    view = surface_export._shadow_position_view(rec)
    assert view["atr_at_entry"] == 2.5 and view["structure_lo"] == 97.4
    rec["position"].pop("atr_at_entry")
    rec["position"].pop("structure_lo")
    view = surface_export._shadow_position_view(rec)
    assert view["atr_at_entry"] is None and view["structure_lo"] is None


def test_superseded_research_lineage_does_not_flip_sections_to_broken(tmp_path):
    """계약 회귀: 재스캔·재분석 뒤 남은 **지난** 평가행만으로 두 연구 구획이 BROKEN 이 되면
    데스크 헤더가 통째로 DEGRADED 로 떨어진다.  실제 원장 형상(스캔 2회차·재분석 1회·평가행
    만료)을 그대로 태워 생산자→소비자→health 경로를 확인한다."""
    from dataclasses import replace

    from stockbot.analysis.build_instrument_workspace import build_instrument_workspace_section
    from stockbot.analysis.build_trading_scenario_view import (
        build_trading_scenario_views_section,
    )
    from stockbot.analysis.nominate_candidate import (
        EvaluationRequestState,
        ScenarioEvaluationStore,
    )
    from tests.unit.test_auto_detail import _request

    old_bar = "bars_aaaaaaaaaaaaaaaaaaaaaaaa"
    new_bar = "bars_bbbbbbbbbbbbbbbbbbbbbbbb"
    store = ScenarioEvaluationStore(tmp_path)
    store.create(replace(
        _request(), request_id="auto-evaluation-old", candidate_id="scan-1:005930",
        scan_run_id="scan-1", analysis_id="analysis-old", analysis_revision="analysis.rev0",
        evidence_set_id="evidence-old", bar_revision=old_bar,
    ))
    store.transition(
        "auto-evaluation-old", EvaluationRequestState.EXPIRED,
        at="2026-07-30T06:00:01+00:00", reason="valid_until passed",
        evidence_revision="scenario.rev1",
    )
    store.create(replace(
        _request(), request_id="auto-evaluation-live", candidate_id="scan-2:005930",
        scan_run_id="scan-2", analysis_id="analysis-new", analysis_revision="analysis.rev1",
        evidence_set_id="evidence-new", bar_revision=new_bar,
    ))
    requests = store.load_all().requests
    assert len(requests) == 2

    analysis_items = [{
        "symbol": "005930", "market": "KR", "analysis_id": "analysis-new",
        "revision": "analysis.rev1", "evidence_set_id": "evidence-new",
        "quick": {
            "pit_cutoff": "2026-07-30T23:00:00+00:00",
            "market_snapshot": {"bar_revision": new_bar},
        },
    }]
    candidate_rows = [{  # export 는 최신 스캔 파일 1개만 싣는다 — 1회차 후보는 이미 없다
        "symbol": "005930", "candidate_id": "scan-2:005930", "scan_run_id": "scan-2",
        "scan_price_as_of": "2026-07-30T22:59:00+00:00", "bar_revision": new_bar,
    }]

    views = build_trading_scenario_views_section(
        requests, analysis_items=analysis_items, now=datetime(2026, 7, 31, tzinfo=UTC),
    )
    view_ids = {
        str(item["request_id"]): item["view_id"] for item in views["items"]
    }
    workspaces = build_instrument_workspace_section(
        analysis_items=analysis_items,
        chart_items=[{"symbol": "005930", "market": "KR", "bar_set_id": new_bar}],
        candidate_rows=candidate_rows,
        watchlist_rows=[],
        scenario_rows=[
            {**request.to_dict(), "trading_scenario_view_id": view_ids.get(request.request_id)}
            for request in requests
        ],
        position_rows=[],
    )

    assert surface_export._section_health(views) == ("LIVE", None)
    assert surface_export._section_health(workspaces) == ("LIVE", None)
    assert views["errors"] == [] and workspaces["errors"] == []
    assert views["expired_lineage"] == [{
        "request_id": "auto-evaluation-old", "symbol": "005930",
        "reason": "ANALYSIS_ID_SUPERSEDED",
    }]
    assert [row["code"] for row in workspaces["warnings"]] == ["SCENARIO_FROM_EARLIER_SCAN"]
    # 살아있는 계보는 그대로 링크된다(등급만 분류했지 데이터를 숨기지 않았다).
    (workspace,) = workspaces["items"]
    assert [ref["request_id"] for ref in workspace["scenario_refs"]] == ["auto-evaluation-live"]
