"""Tests for the read-only dashboard API after S6-B1 surface re-sourcing.

The dashboard now reads ONE surface snapshot (``surface_snapshot.v1``, produced by
``trade.infra.surface_export``) directly — no loop ``dashboard.json``, no candidate glob.
All state sources live under tmp_path (shared/ is never touched). Coverage: the offline
fallback (no producer), a populated snapshot rendered even when the bot is OFF (no heartbeat),
honest-blank vs broken-blank distinction (통점 e), a corrupt snapshot (must not crash), alert
derivation, and the read-only guarantee (no write routes -> POST yields 405).
"""
from __future__ import annotations

from pathlib import Path
from typing import Any

import pytest
from fastapi.testclient import TestClient
from trade.shared.utils.atomic_json import write_json

from dashboard.app import create_app

_SNAPSHOT_NAME = "surface_snapshot.json"


@pytest.fixture
def dirs(tmp_path):
    state_dir = tmp_path / "state"
    log_dir = tmp_path / "logs"
    state_dir.mkdir()
    log_dir.mkdir()
    return state_dir, log_dir


@pytest.fixture
def snapshot_path(tmp_path):
    return tmp_path / "observe" / _SNAPSHOT_NAME


@pytest.fixture
def client(dirs, snapshot_path):
    state_dir, log_dir = dirs
    return TestClient(create_app(state_dir, log_dir, surface_snapshot_path=snapshot_path))


def _surface_doc(**over: Any) -> dict[str, Any]:
    """유효한 surface_snapshot.v1 문서(생산자 섹션 형상 미러). override 로 섹션 교체."""
    doc: dict[str, Any] = {
        "schema_version": "surface_snapshot.v1",
        "generated_at_utc": "2026-06-15T05:00:00+00:00",
        "system": {
            "loop_running": False, "loops": {
                "order": {"present": False, "alive": False},
                "observe": {"present": False, "alive": False},
            },
            "kill_switch_active": False, "kill_switch_reason": None,
            "mode": "shadow", "env": "", "error": None,
        },
        "performance": {
            "daily_realized_pnl_krw": 1234.0, "realized_pnl_date": "2026-06-15",
            "peak_equity_krw": 500000.0, "open_position_count": 1,
            "book_source": "shadow_book", "pnl_basis": "net", "blank_reason": None, "error": None,
        },
        "positions": {
            "rows": [{
                "trade_id": "counterfactual-x", "symbol": "005930", "entry_price": 70000.0,
                "current_price": 71000.0, "r_now": None, "mfe_r": None, "mae_r": None,
                "active_sl": 69000.0, "tp1_done": True, "position_state": "tp1_locked",
                "next_action": "", "strategy_id": "S01_orb", "playbook": None,
            }],
            "book_source": "shadow_book", "blank_reason": None, "error": None,
        },
        "scenarios": {
            "watching": [{
                "scenario_id": "sc1", "symbol": "000660", "playbook": "value_pullback_buy",
                "archetype": "pullback", "state": "watch", "style": "DAY",
                "scan_strategy": "SCREENER_SWING_QUALITY", "entry_strategy": "SUPPORT_WAIT",
                "entry1": 100.0, "entry2": 95.0, "stop": 90.0, "target": 120.0,
                "zone_lo": 99.0, "zone_hi": 105.0, "scenario_gap_reason": "no_pullback_geometry",
                "expires_at": None,
            }],
            "entered": [], "blank_reason": None, "error": None,
        },
        "watchlist": {
            "rows": [{
                "symbol": "005930", "registered_at": "2026-06-15", "registration_source": "manual",
                "registration_reason": "owner note", "last_seen": "2026-06-15", "active": True,
                "scan_strategy": None, "removed_at": None, "removal_reason": None,
            }],
            "blank_reason": None, "error": None,
        },
        "candidates": {
            "latest_file": "KR_PREMARKET_20260615.json",
            "created_at_utc": "2026-06-15T00:00:00+00:00", "count": 1,
            "top": [{"rank": 1, "symbol": "005930", "context_score": 82.0}],
            "trading_date": "2026-06-15", "scan_mode": "PREMARKET", "expires_at": None,
            "age_minutes": 30.0, "freshness": "fresh", "top_score": 82.0,
            "data_quality": {"status": "ok", "provider": "kis", "stale_symbol_count": 0},
            "provenance": {"git_sha": "abc123", "generator": "scanner", "run_id": "r1"},
            "blank_reason": None, "error": None,
        },
    }
    doc.update(over)
    return doc


# --- offline fallback: no producer has exported the snapshot ------------------
class TestOffline:
    def test_status_offline_when_no_snapshot(self, client):
        # W0: 구 섹션별 라우트 6종 제거(프론트 호출 0) — 검증은 /api/surface 경유로 동일 유지.
        snap = client.get("/api/surface").json()
        assert snap["system"]["loop_running"] is False
        assert snap["data_status"] == "offline"

    def test_sections_honest_blank_when_offline(self, client):
        snap = client.get("/api/surface").json()
        pos = snap["positions"]
        assert pos["rows"] == [] and pos["error"] is None and pos["blank_reason"]
        wl = snap["watchlist"]
        assert wl["rows"] == [] and wl["error"] is None and wl["blank_reason"]
        scen = snap["scenarios"]
        assert scen["watching"] == [] and scen["error"] is None
        cand = snap["candidates"]
        assert cand["count"] == 0 and cand["error"] is None and cand["blank_reason"]

    def test_index_renders_offline(self, client):
        r = client.get("/")
        assert r.status_code == 200
        assert "STOCKBOT V3" in r.text

    def test_stock_chart_offline_non_code(self, client):
        r = client.get("/api/stock/chart?symbol=ABC")
        assert r.status_code == 200
        d = r.json()
        assert d["symbol"] == "ABC" and d["available"] is False and d["candles"] == []


# --- populated snapshot: renders even when the bot is OFF (통점 e) ------------
class TestPopulated:
    def test_status_reflects_snapshot(self, client, snapshot_path):
        write_json(snapshot_path, _surface_doc())
        snap = client.get("/api/surface").json()
        assert snap["data_status"] == "live"
        assert snap["system"]["mode"] == "shadow"
        assert snap["system"]["kill_switch_active"] is False

    def test_positions_render_bot_off(self, client, snapshot_path):
        # loop_running=False (봇 off) 여도 마지막 스냅샷 포지션이 렌더된다.
        write_json(snapshot_path, _surface_doc())
        pos = client.get("/api/surface").json()["positions"]
        assert pos["book_source"] == "shadow_book"
        assert len(pos["rows"]) == 1 and pos["rows"][0]["symbol"] == "005930"
        assert pos["rows"][0]["current_price"] == 71000.0  # shadow last_seen surfaced

    def test_watchlist_and_scenarios_render(self, client, snapshot_path):
        write_json(snapshot_path, _surface_doc())
        snap = client.get("/api/surface").json()
        wl = snap["watchlist"]
        assert wl["rows"][0]["symbol"] == "005930"
        assert wl["rows"][0]["registration_source"] == "manual"
        scen = snap["scenarios"]
        w = scen["watching"][0]
        assert w["scan_strategy"] == "SCREENER_SWING_QUALITY"   # 2단 라벨 1차
        assert w["entry_strategy"] == "SUPPORT_WAIT"            # 2단 라벨 2차
        assert w["entry1"] == 100.0 and w["stop"] == 90.0       # 시나리오 좌표
        assert w["scenario_gap_reason"] == "no_pullback_geometry"

    def test_candidates_carry_scanner_status(self, client, snapshot_path):
        write_json(snapshot_path, _surface_doc())
        cand = client.get("/api/surface").json()["candidates"]
        assert cand["count"] == 1 and cand["top"][0]["symbol"] == "005930"
        assert cand["freshness"] == "fresh"
        assert cand["provenance"]["git_sha"] == "abc123"

    def test_surface_single_fetch(self, client, snapshot_path):
        write_json(snapshot_path, _surface_doc())
        snap = client.get("/api/surface").json()
        assert snap["data_status"] == "live"
        for key in ("system", "performance", "positions", "scenarios", "watchlist", "candidates"):
            assert key in snap


# --- honest-blank vs broken-blank (통점 e) ------------------------------------
class TestBlankDistinction:
    def test_honest_blank_section_has_reason_not_error(self, client, snapshot_path):
        doc = _surface_doc(watchlist={"rows": [], "blank_reason": "등록 0건(정상).", "error": None})
        write_json(snapshot_path, doc)
        wl = client.get("/api/surface").json()["watchlist"]
        assert wl["rows"] == [] and wl["error"] is None and wl["blank_reason"] == "등록 0건(정상)."

    def test_broken_blank_section_has_error(self, client, snapshot_path):
        doc = _surface_doc(positions={"rows": [], "book_source": "shadow_book",
                                      "blank_reason": None, "error": "shadow_book 손상: boom"})
        write_json(snapshot_path, doc)
        pos = client.get("/api/surface").json()["positions"]
        assert pos["error"] == "shadow_book 손상: boom" and pos["blank_reason"] is None


# --- corrupt / wrong-schema snapshot must not crash the dashboard ------------
class TestCorruptResilience:
    def test_corrupt_json_is_broken_not_500(self, client, snapshot_path):
        snapshot_path.parent.mkdir(parents=True, exist_ok=True)
        snapshot_path.write_text("{ not json", encoding="utf-8")
        body = client.get("/api/surface").json()
        assert body["data_status"] == "broken"
        assert body["system"]["error"] is not None  # broken -> 섹션 error, not fabricated

    def test_wrong_schema_is_broken(self, client, snapshot_path):
        write_json(snapshot_path, {"schema_version": "surface_snapshot.v9"})
        body = client.get("/api/surface").json()
        assert body["data_status"] == "broken"


# --- alert derivation --------------------------------------------------------
class TestAlerts:
    def test_no_alerts_when_clean(self, client, snapshot_path):
        write_json(snapshot_path, _surface_doc())
        assert client.get("/api/alerts").json() == []

    def test_kill_switch_alert(self, client, snapshot_path):
        doc = _surface_doc()
        doc["system"]["kill_switch_active"] = True
        doc["system"]["kill_switch_reason"] = "daily_loss_limit"
        write_json(snapshot_path, doc)
        alerts = client.get("/api/alerts").json()
        assert [a["code"] for a in alerts] == ["KILL_SWITCH_ON"]
        assert alerts[0]["detail"] == "daily_loss_limit"


# --- read-only guarantee -----------------------------------------------------
class TestReadOnly:
    @pytest.mark.parametrize("path", ["/api/surface", "/api/alerts", "/api/shadow_perf", "/"])
    def test_post_is_rejected(self, client, path):
        assert client.post(path).status_code == 405

    def test_index_has_no_trade_controls(self, client):
        html = client.get("/").text.lower()
        assert "<form" not in html
        assert 'method="post"' not in html


class TestImprovement:
    """P1-4b: /api/improvement — improvement_loop promotion 기록(offline 기본, live 시 latest+history)."""

    def _client(self, tmp_path, improvement_dir):
        state_dir, log_dir = tmp_path / "s", tmp_path / "l"
        state_dir.mkdir()
        log_dir.mkdir()
        return TestClient(create_app(
            state_dir, log_dir, improvement_dir=improvement_dir,
            surface_snapshot_path=tmp_path / "observe" / _SNAPSHOT_NAME,
        ))

    def test_offline_when_no_records(self, tmp_path):
        improvement_dir = tmp_path / "improvement"
        improvement_dir.mkdir()
        body = self._client(tmp_path, improvement_dir).get("/api/improvement").json()
        assert body["data_status"] == "offline"
        assert body["latest"] is None

    def test_live_record_surfaced(self, tmp_path):
        improvement_dir = tmp_path / "improvement"
        improvement_dir.mkdir()
        rec = {
            "label": "improve-2026-06-12", "generated_at_utc": "2026-06-12T00:00:00+00:00",
            "git_sha": "deadbeef", "forward_days": 5, "n_cohorts": 2, "cohort_dates": [],
            "n_configs_tested": 1, "significant_tags": ["VCP_DETECTED"],
            "promoted": [{
                "config_name": "tag:VCP_DETECTED", "promoted": True,
                "n_cohorts_cleared": 2, "n_cohorts_evaluated": 2, "summary": "ok",
            }],
            "not_promoted": [], "insufficient_evidence": False,
            "selection_mode": "held_out", "f2_caveat_applies": False, "note": "evidence",
            "aibrain_trial_contract_hint": [{
                "trial_id": "improve-tag-VCP_DETECTED",
                "start": "2026-06-12T00:00:00+00:00",
                "sample_floor": 30,
                "success_metric": "net lift positive",
                "rollback_trigger": "net lift negative",
            }],
        }
        write_json(improvement_dir / "promotion_record_20260612T000000Z.json", rec)
        body = self._client(tmp_path, improvement_dir).get("/api/improvement").json()
        assert body["data_status"] == "live"
        assert body["latest"]["label"] == "improve-2026-06-12"

    def test_decision_requires_token_and_persists_trial_only_approval(self, tmp_path):
        improvement_dir = tmp_path / "improvement"
        improvement_dir.mkdir()
        rec = {
            "label": "improve", "generated_at_utc": "2026-06-12T00:00:00+00:00",
            "selection_mode": "held_out", "f2_caveat_applies": False,
            "insufficient_evidence": False,
            "promoted": [{"config_name": "tag:VCP_DETECTED", "promoted": True}],
            "not_promoted": [],
            "aibrain_trial_contract_hint": [{
                "trial_id": "improve-tag-VCP_DETECTED", "start": "2026-06-12T00:00:00+00:00",
                "sample_floor": 30, "success_metric": "net lift positive",
                "rollback_trigger": "net lift negative",
            }],
        }
        write_json(improvement_dir / "KR_improvement_2026-06-12.json", rec)
        client = self._client(tmp_path, improvement_dir)
        state = client.get("/api/improvement").json()
        body = {
            "source_file": state["latest"]["source_file"],
            "source_sha256": state["latest"]["source_sha256"],
            "config_name": "tag:VCP_DETECTED", "action": "APPROVE",
            "reason": "추가 shadow trial 승인", "edits": {"sample_floor": 40},
        }

        assert client.post("/api/improvement/decision", json=body).status_code == 403
        response = client.post(
            "/api/improvement/decision", json=body,
            headers={"X-Stockbot-Decision-Token": state["decision_token"]},
        )

        assert response.status_code == 200
        decision = response.json()["decision"]
        assert decision["status"] == "APPROVED_FOR_TRIAL"
        assert decision["trial_contract"]["sample_floor"] == 40
        assert decision["applies_strategy_change"] is False
        refreshed = client.get("/api/improvement").json()
        assert refreshed["decisions"][0]["decision_id"] == decision["decision_id"]

    def test_post_rejected(self, tmp_path):
        improvement_dir = tmp_path / "improvement"
        improvement_dir.mkdir()
        assert self._client(tmp_path, improvement_dir).post("/api/improvement").status_code == 405


class TestCohort:
    """W6-S5: /api/cohort — EOD cohort 리포트 축별 net-R(offline 기본, v2=live·구버전=broken)."""

    def test_offline_when_no_report(self, client):
        body = client.get("/api/cohort").json()
        assert body["data_status"] == "offline"
        assert body["available"] is False

    def test_live_v2_report(self, dirs, client):
        from trade.learn.exit_attribution.cohort_report import COHORT_REPORT_VERSION

        _, log_dir = dirs
        part = log_dir / "counterfactual"
        part.mkdir(parents=True, exist_ok=True)
        write_json(part / "cohort_report_2026-07-17.json", {
            "generator": "cohort_report", "version": COHORT_REPORT_VERSION,
            "mode": "counterfactual", "asof_session": "2026-07-17",
            "created_at": "2026-07-17T09:00:00+00:00",
            "summary": {"total_trades": 3, "closed_trades": 3, "eligible_trades": 3, "cohort_count": 1},
            "cohorts": [{"setup_archetype": "ORB", "n": 3, "win_rate": 0.33, "expectancy_r": 0.1,
                         "net_r_total": 0.3, "ranking_key_basis": "raw(보정무효)"}],
            "grade_cohorts": [], "situation_cohorts": [], "regime_side_cohorts": [],
            "situation_regime_cohorts": [],
        })
        body = client.get("/api/cohort").json()
        assert body["data_status"] == "live"
        assert body["axes"]["setup"][0]["label"] == "ORB"

    def test_post_rejected(self, client):
        assert client.post("/api/cohort").status_code == 405


# ── 전략카드/섹터/미장 슬라이스 라우트 (/api/sector_rs · /api/us/scan) ──────────────────


class TestSectorRsRoute:
    # W0: /api/sector_rs 라우트 제거(프론트 호출 0) — 섹션 검증은 /api/surface 경유 유지.
    def test_offline_honest_blank(self, client):
        sec = client.get("/api/surface").json()["sector_rs"]
        assert sec["sectors"] == [] and sec.get("error") is None

    def test_reflects_snapshot_section(self, client, snapshot_path):
        doc = _surface_doc()
        doc["sector_rs"] = {
            "sectors": [{"sector": "반도체", "rs_pct": 2.5, "rank": 1,
                         "member_count": 12, "is_leading": True, "is_lagging": False}],
            "market": "KR", "ref_date": "20260612", "asof": "2026-06-15T00:00:00+00:00",
            "age_minutes": 10.0, "freshness": "fresh", "blank_reason": None, "error": None,
        }
        write_json(snapshot_path, doc)
        sec = client.get("/api/surface").json()["sector_rs"]
        assert sec["sectors"][0]["sector"] == "반도체" and sec["sectors"][0]["is_leading"]


class TestUsScanRoute:
    def test_offline_when_no_us_candidates(self, dirs, snapshot_path, tmp_path):
        # 기본 us_candidates_dir 은 리포 상대경로(실파일 존재 가능) — 반드시 격리 dir 주입
        state_dir, log_dir = dirs
        c = TestClient(create_app(
            state_dir, log_dir, surface_snapshot_path=snapshot_path,
            us_candidates_dir=tmp_path / "us_none",
        ))
        us = c.get("/api/us/scan").json()
        assert us["available"] is False and us["items"] == []
        assert us["blank_reason"] and us.get("error") is None

    def test_serves_latest_us_candidate_file(self, dirs, snapshot_path, tmp_path):
        us_dir = tmp_path / "us_candidates"
        us_dir.mkdir()
        write_json(us_dir / "US_CLOSE_2026-07-10.json", {
            "schema_version": "candidate.v1", "trading_date": "2026-07-10",
            "market": "US", "scan_mode": "CLOSE",
            "created_at_utc": "2026-07-10T21:00:00+00:00",
            "expires_at": "2026-07-10T20:00:00-04:00",
            "data_quality": {"status": "OK", "provider": "kis_us", "stale_symbols": []},
            "provenance": {"run_id": "abc123def456", "generator": "us_trade.observe.us_scan"},
            "candidates": [{
                "rank": 1, "symbol": "NVDA", "context_score": 88.0,
                "intraday_potential_score": 60.0, "swing_context_score": 90.0,
                "candidate_types": ["SWING_TREND"], "capture_price": 210.96,
                "key_levels": {"prior_high": 212.0, "resistance": 215.5},
                "engine_votes": [{"engine": "US_MOMENTUM_12_1", "family": "trend",
                                  "pctile": 97.0, "raw": 0.2}],
                "opaque_secret_like": "DROP-ME",
            }],
        })
        state_dir, log_dir = dirs
        c = TestClient(create_app(
            state_dir, log_dir, surface_snapshot_path=snapshot_path,
            us_candidates_dir=us_dir,
        ))
        us = c.get("/api/us/scan").json()
        assert us["available"] is True and us["count"] == 1
        item = us["items"][0]
        assert item["symbol"] == "NVDA" and item["candidate_types"] == ["SWING_TREND"]
        assert item["prior_high"] == 212.0 and item["votes"][0]["engine"] == "US_MOMENTUM_12_1"
        assert "DROP-ME" not in c.get("/api/us/scan").text  # whitelist 투영(opaque 미노출)
        assert us["provenance"]["run_id"] == "abc123def456"

    def test_broken_us_file_is_broken_not_crash(self, dirs, snapshot_path, tmp_path):
        us_dir = tmp_path / "us_candidates"
        us_dir.mkdir()
        (us_dir / "US_CLOSE_2026-07-10.json").write_text("{corrupt", encoding="utf-8")
        state_dir, log_dir = dirs
        c = TestClient(create_app(
            state_dir, log_dir, surface_snapshot_path=snapshot_path,
            us_candidates_dir=us_dir,
        ))
        us = c.get("/api/us/scan").json()
        assert us["available"] is False and us["error"]


# --- 조작 레이어 B (owner 2026-07-19) — 파일 경계 컨트롤 ----------------------
class TestControlEndpoints:
    """kill/pause = 상태 파일 직접 write(러너 리더와 패리티) · exit = 요청 마커만(집행 무접촉)."""

    def test_kill_on_writes_reader_compatible_file(self, client, dirs):
        from trade.risk.kill_switch import read_active
        state_dir, _ = dirs
        r = client.post("/api/control/kill", json={"active": True, "reason": "패닉 급락"})
        assert r.status_code == 200 and r.json()["ok"] is True
        assert r.json()["kill_active"] is True
        # 러너 리더(read_active)가 그대로 읽는다 — 형식 패리티(기계 고정)
        assert read_active(Path(state_dir) / "kill_switch.json") is True

    def test_kill_off_requires_reason(self, client, dirs):
        from trade.risk.kill_switch import read_active
        state_dir, _ = dirs
        client.post("/api/control/kill", json={"active": True, "reason": "x"})
        # 사유 없는 해제 = 400 (위험 증가 방향 서버 게이트)
        r = client.post("/api/control/kill", json={"active": False})
        assert r.status_code == 400
        assert read_active(Path(state_dir) / "kill_switch.json") is True  # 여전히 ON
        # 사유 있는 해제 = 성공
        r = client.post("/api/control/kill", json={"active": False, "reason": "상황 종료 확인"})
        assert r.status_code == 200
        assert read_active(Path(state_dir) / "kill_switch.json") is False

    def test_pause_roundtrip_reader_compatible(self, client, dirs):
        from trade.risk.kill_switch import read_pause_active
        state_dir, _ = dirs
        p = Path(state_dir) / "entry_pause.json"
        r = client.post("/api/control/pause", json={"active": True, "reason": "점심 변동성 회피"})
        assert r.status_code == 200 and r.json()["entry_paused"] is True
        assert read_pause_active(p) is True   # 러너 게이트 리더와 패리티
        r = client.post("/api/control/pause", json={"active": False})
        assert r.status_code == 200
        assert read_pause_active(p) is False

    def test_exit_writes_marker_only(self, client, dirs):
        import json as _json
        state_dir, _ = dirs
        # reason 필수
        assert client.post("/api/control/exit", json={"symbol": "005930"}).status_code == 400
        r = client.post("/api/control/exit", json={"symbol": "005930", "reason": "구조 붕괴 판단"})
        assert r.status_code == 200
        markers = list((Path(state_dir) / "control_requests").glob("*.json"))
        assert len(markers) == 1
        payload = _json.loads(markers[0].read_text(encoding="utf-8"))
        assert payload["action"] == "manual_exit" and payload["symbol"] == "005930"
        assert payload["schema_version"] == "control_request.v1"
        # GET /api/control 이 pending 을 표시
        assert r.json()["pending_control_requests"] == [markers[0].name]

    def test_control_state_defaults(self, client):
        r = client.get("/api/control")
        assert r.status_code == 200
        j = r.json()
        assert j["kill_active"] is False and j["entry_paused"] is False
        assert j["pending_control_requests"] == []


    def test_control_state_damaged_files_show_conservative(self, client, dirs):
        """safety-audit C-2: 손상 컨트롤 파일 = 러너 fail-safe(동결)와 같은 방향으로 표시 —
        화면 '정지 아님' vs 코어 '동결 중' 모순 차단(거울 정직)."""
        from trade.risk.kill_switch import read_active, read_pause_active
        state_dir, _ = dirs
        kill_p = Path(state_dir) / "kill_switch.json"
        pause_p = Path(state_dir) / "entry_pause.json"
        # non-bool active(손상) — 러너는 True(동결)로 읽는다
        kill_p.write_text('{"active": null}', encoding="utf-8")
        pause_p.write_text('{"active": "yes"}', encoding="utf-8")
        assert read_active(kill_p) is True and read_pause_active(pause_p) is True
        j = client.get("/api/control").json()
        assert j["kill_active"] is True      # 화면도 같은 방향(패리티)
        assert j["entry_paused"] is True
        # 깨진 JSON 도 동일
        kill_p.write_text("{broken", encoding="utf-8")
        assert client.get("/api/control").json()["kill_active"] is True


# --------------------------------------------------------------- 템플릿 JS 구문 게이트(2026-07-20)
def test_dashboard_inline_js_parses():
    """index.html 인라인 JS 가 파싱되는지 — 구문 오류 = 대시보드 전체 백지인데 pytest 는 green.

    이 저장소의 대시보드 로직은 대부분 템플릿 안 인라인 JS(2천여 줄)에 있는데, 라우트 테스트는
    서버측 JSON 만 본다. 즉 JS 를 깨뜨려도 전 테스트가 통과한다 — 2026-07-20 세션에서 인라인 JS 를
    세 번 편집하며 이 사각을 확인했다. node 가 있으면 실제 파서로 검사하고, 없으면 skip 한다
    (없는 검증을 했다고 표기하지 않는다 — 원칙 G).
    """
    import shutil
    import subprocess
    import tempfile

    node = shutil.which("node")
    if node is None:
        pytest.skip("node 부재 — JS 파싱 검증 미실행(거짓 통과 방지용 skip)")

    import re
    html = (Path(__file__).resolve().parents[2] / "dashboard" / "templates" / "index.html").read_text(
        encoding="utf-8"
    )
    blocks = [b for b in re.findall(r"<script[^>]*>(.*?)</script>", html, re.S) if b.strip()]
    assert blocks, "index.html 에 인라인 script 블록이 없다 — 셀렉터가 낡았는지 확인"

    with tempfile.NamedTemporaryFile("w", suffix=".js", encoding="utf-8", delete=False) as fh:
        fh.write("\n;\n".join(blocks))
        path = fh.name
    proc = subprocess.run([node, "--check", path], capture_output=True, text=True)
    assert proc.returncode == 0, f"대시보드 인라인 JS 구문 오류:\n{proc.stderr}"
