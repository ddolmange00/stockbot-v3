"""Dashboard contract pieces: governor fields, watchlist tier and the evaluate-scenarios request route."""
from __future__ import annotations

from dataclasses import replace

from fastapi.testclient import TestClient

from stockbot.analysis.evaluate_scenarios_jobs import (
    ScenarioEvaluationJobStatus,
    ScenarioEvaluationJobStore,
)
from stockbot.shared.contracts.dashboard_state import (
    SystemStatus,
    WatchlistView,
)
from stockbot.shared.paths import scenario_evaluation_jobs_dir
from stockbot.surface.dashboard.app import create_app


def test_governor_fields_backward_compat_absent_keys():
    # R7-D3: 구 dashboard.json(필드 부재) 파싱 → None(하위호환·KeyError 없음).
    old = {
        "loop_running": True, "kill_switch_active": False, "kill_switch_reason": None,
        "data_quality": "ok", "broker_connection": "connected", "daily_pnl_krw": 0.0,
        "updated_at_utc": "2026-06-15T00:00:00+00:00",
    }
    sys = SystemStatus.from_dict(old)
    assert sys.gross_exposure_pct is None and sys.auto_kill_armed is None


def test_governor_fields_present_roundtrip():
    # R7-D3: 거버너-aware 생산자가 값을 실으면 왕복 보존(float·bool).
    sys = SystemStatus(
        loop_running=True, kill_switch_active=False, kill_switch_reason=None,
        data_quality="ok", broker_connection="connected", daily_pnl_krw=0.0,
        updated_at_utc="2026-06-15T00:00:00+00:00",
        gross_exposure_pct=4.2, portfolio_heat_pct=3.1,
        cumulative_drawdown_pct=-1.5, auto_kill_armed=True,
    )
    rt = SystemStatus.from_dict(sys.to_dict())
    assert rt.gross_exposure_pct == 4.2 and rt.portfolio_heat_pct == 3.1
    assert rt.cumulative_drawdown_pct == -1.5 and rt.auto_kill_armed is True


# --------------------------- AC-4/AC-5: tier + last-seen age ---------------------------


def test_watchlistview_tier_absent_from_dict_is_none():
    # An older state file / external JSON without the optional 'tier' key must not crash from_dict.
    row = WatchlistView.from_dict({"symbol": "A", "state": "x", "decision": "OBSERVING"})
    assert row.tier is None  # absent -> honest None, no KeyError


# ── DK-1: 데스크 EVALUATE_SCENARIOS 요청 라우트 ────────────────────────────────────
# 데스크(keyless)는 요청 마커 하나만 쓴다 — matcher 실행·판정은 워커 슬롯 소관이고
# (tests/unit/test_stock_analysis_worker_surface.py), 근거 없는 좌표 합성은 여기서 400 으로 막는다.


def _evaluation_client(tmp_path):
    from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
    from tests.unit.test_company_analysis import _analysis

    base = _analysis()
    analysis = replace(
        base,
        evidence=replace(
            base.evidence,
            sections=tuple(
                replace(section, section="price_bars")
                if section.section == "price_supply"
                else section
                for section in base.evidence.sections
            ),
        ),
    )
    state_dir, ledger_dir, observe_dir = (
        tmp_path / "state", tmp_path / "ledger", tmp_path / "observe",
    )
    for path in (state_dir, ledger_dir, observe_dir):
        path.mkdir(parents=True, exist_ok=True)
    CompanyAnalysisStore(observe_dir).save(analysis)
    client = TestClient(create_app(
        state_dir, ledger_dir,
        surface_snapshot_path=observe_dir / "surface_snapshot.json",
        observe_dir=observe_dir, inbox_dir=tmp_path / "inbox",
        knowledge_root=tmp_path / "knowledge",
    ))
    return client, state_dir, analysis


def test_evaluate_scenarios_route_persists_one_pending_job_with_server_pinned_identity(tmp_path):
    client, state_dir, analysis = _evaluation_client(tmp_path)

    response = client.post("/api/stock/evaluate_scenarios", json={"symbol": "005930"})
    body = response.json()

    assert (response.status_code, body["ok"], body["status"]) == (200, True, "PENDING")
    assert body["identity_source"] == "STORED_ANALYSIS"  # 화면 입력이 아니라 정본에서 각인
    assert body["evaluation"] == "PENDING_WORKER"        # 판정 전이라는 사실을 숨기지 않는다
    assert (body["analysis_id"], body["analysis_revision"]) == (
        analysis.analysis_id, analysis.revision,
    )
    assert body["evidence_set_id"] == analysis.evidence.evidence_set_id
    assert analysis.market_snapshot is not None
    assert body["bar_revision"] == analysis.market_snapshot.bar_revision
    assert (body["candidate_id"], body["scan_run_id"]) == (None, None)
    job = ScenarioEvaluationJobStore(state_dir).load(body["request_id"])
    assert job is not None and job.status is ScenarioEvaluationJobStatus.PENDING
    assert job.actor == "desk" and job.market == "KR"


def test_evaluate_scenarios_route_creates_no_job_without_a_stored_analysis(tmp_path):
    """분석 identity 가 없으면 400 — 근거 없는 평가 좌표를 만들지 않는다(D-047)."""
    client, state_dir, _analysis = _evaluation_client(tmp_path)

    response = client.post("/api/stock/evaluate_scenarios", json={"symbol": "000660"})
    body = response.json()

    assert (response.status_code, body["ok"]) == (400, False)
    assert body["error_code"] == "ANALYSIS_REQUIRED"
    assert not scenario_evaluation_jobs_dir(state_dir).exists()


def test_evaluate_scenarios_route_rejects_incomplete_or_stale_identity_without_a_job(tmp_path):
    client, state_dir, analysis = _evaluation_client(tmp_path)

    no_symbol = client.post("/api/stock/evaluate_scenarios", json={})
    assert (no_symbol.status_code, no_symbol.json()["error_code"]) == (400, "SYMBOL_REQUIRED")
    half_candidate = client.post("/api/stock/evaluate_scenarios", json={
        "symbol": "005930", "candidate_id": "cand-1",
    })
    assert (half_candidate.status_code, half_candidate.json()["error_code"]) == (
        400, "CANDIDATE_IDENTITY_INCOMPLETE",
    )
    # 미장 후보는 별도 관측 루트라 여기서 pin 하면 영원히 REJECTED 가 된다 — 만들지 않는다.
    us_candidate = client.post("/api/stock/evaluate_scenarios", json={
        "symbol": "AAPL", "market": "US", "candidate_id": "c-1", "scan_run_id": "r-1",
    })
    assert (us_candidate.status_code, us_candidate.json()["error_code"]) == (
        400, "CANDIDATE_MARKET_UNSUPPORTED",
    )
    stale_pin = client.post("/api/stock/evaluate_scenarios", json={
        "symbol": "005930", "analysis_revision": "company_analysis.v1:git:old",
    })
    stale_body = stale_pin.json()
    assert (stale_pin.status_code, stale_body["error_code"]) == (
        409, "ANALYSIS_IDENTITY_MISMATCH",
    )
    assert stale_body["mismatched_fields"] == ["analysis_revision"]
    assert stale_body["current"]["analysis_revision"] == analysis.revision
    assert not scenario_evaluation_jobs_dir(state_dir).exists()


def test_evaluate_scenarios_route_pins_the_stored_symbol_not_the_request_casing(tmp_path):
    """소문자 요청도 정본 심볼로 각인한다 — 워커의 exact identity 대조를 통과해야 한다."""
    from stockbot.analysis.company_analysis_store import CompanyAnalysisStore

    client, state_dir, kr_analysis = _evaluation_client(tmp_path)
    us_analysis = replace(
        kr_analysis,
        analysis_id="analysis-AAPL-1",
        identity=replace(kr_analysis.identity, symbol="AAPL", market="US"),
        evidence=replace(kr_analysis.evidence, symbol="AAPL", market="US"),
    )
    CompanyAnalysisStore(tmp_path / "observe").save(us_analysis)

    body = client.post(
        "/api/stock/evaluate_scenarios", json={"symbol": "aapl", "market": "us"},
    ).json()

    assert (body["ok"], body["symbol"], body["market"]) == (True, "AAPL", "US")
    job = ScenarioEvaluationJobStore(state_dir).load(body["request_id"])
    assert job is not None and (job.symbol, job.market) == ("AAPL", "US")


def test_evaluate_scenarios_route_folds_repeat_requests_into_one_job(tmp_path):
    """같은 분석 identity 재요청은 job 을 늘리지 않고 같은 영수증을 돌려준다(멱등)."""
    client, state_dir, _analysis = _evaluation_client(tmp_path)

    first = client.post("/api/stock/evaluate_scenarios", json={"symbol": "005930"}).json()
    second = client.post("/api/stock/evaluate_scenarios", json={"symbol": "005930"}).json()

    assert first["request_id"] == second["request_id"]
    assert (first["reused"], second["reused"]) == (False, True)
    assert len(list(scenario_evaluation_jobs_dir(state_dir).glob("*.json"))) == 1
