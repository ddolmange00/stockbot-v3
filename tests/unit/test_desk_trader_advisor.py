from __future__ import annotations

from fastapi.testclient import TestClient
from trade.application.desk_trader_advisor import (
    build_premarket_trader_plan,
    build_trader_fact_sheet,
    generate_premarket_trader_plan,
    generate_trader_advice,
    validate_trader_advice,
)
from trade.shared.utils.atomic_json import write_json

from dashboard.app import create_app


def _scenario(**changes) -> dict:
    row = {
        "scenario_id": "sc-1", "symbol": "005930",
        "strategy_id": "S06_trend_follow", "playbook": "SWING_TREND_FOLLOW",
        "research_status": "VALID", "evaluation_state": "WATCHING",
        "automation_status": "NOT_ARMED", "entry_band": [70000, 71000],
        "stop": 68000, "target": 76000, "valid_until": "2026-08-10T06:00:00+00:00",
        "candidate_id": "candidate-1", "scan_run_id": "scan-1",
        "match_set_id": "match-set-1", "bar_revision": "bars.rev1",
        "confirmation_status": "OBSERVED", "unmet_confirmation_predicates": ["breakout"],
        "invalidation_predicates": ["support_lost"],
    }
    row.update(changes)
    return row


def _snapshot(*scenarios: dict) -> dict:
    return {
        "schema_version": "surface_snapshot.v1",
        "generated_at_utc": "2026-08-09T01:00:00+00:00",
        "system": {"status": "LIVE", "runner_alive": False},
        "performance": {"status": "VALID", "daily_realized_pnl_krw": 0},
        "interpretation": {"status": "LIVE", "regime": "NEUTRAL"},
        "candidates": {"status": "VALID", "items": [{"symbol": "005930"}]},
        "scenarios": {"watching": [], "entered": []},
        "trading_scenario_views": {"status": "VALID", "items": list(scenarios)},
    }


def _valid_output() -> dict:
    return {
        "desk_stance": "SELECTIVE", "headline": "확인 조건이 남아 있어 선별 관찰합니다.",
        "market_context": ["시장 국면은 중립입니다."],
        "opportunities": [{
            "scenario_id": "sc-1", "symbol": "005930",
            "strategy_id": "S06_trend_follow", "playbook": "SWING_TREND_FOLLOW",
            "action": "WATCH", "conviction": 3,
            "rationale": ["카탈로그 전략과 유효한 분석이 연결됐습니다."],
            "counter_evidence": ["돌파 확인이 남았습니다."],
            "trigger": "70,000~71,000 진입대와 breakout 확인",
            "invalidation": "support_lost 조건 또는 68,000 이탈",
        }],
        "risks": ["확인 전 추격 위험"], "data_gaps": [],
    }


def test_fact_sheet_accepts_only_catalog_consistent_scenarios_and_covers_sections() -> None:
    sheet = build_trader_fact_sheet(_snapshot(
        _scenario(), _scenario(scenario_id="bad", strategy_id="S01_orb")
    ))

    assert list(sheet.allowed) == ["sc-1"]
    assert sheet.facts["authority"] == {
        "mode": "ADVISORY_ONLY", "may_create_scenario": False,
        "may_place_order": False, "may_bypass_risk_gate": False,
    }
    covered = {row["section"] for row in sheet.facts["data_coverage"]}
    assert {"system", "performance", "interpretation", "candidates"} <= covered


def test_validator_rejects_a_hallucinated_or_identity_swapped_scenario() -> None:
    sheet = build_trader_fact_sheet(_snapshot(_scenario()))
    unknown = _valid_output()
    unknown["opportunities"][0]["scenario_id"] = "invented"
    swapped = _valid_output()
    swapped["opportunities"][0]["strategy_id"] = "S01_orb"

    assert validate_trader_advice(unknown, sheet) is None
    assert validate_trader_advice(swapped, sheet) is None


def test_no_supported_scenario_returns_wait_without_calling_llm_or_writing(tmp_path) -> None:
    calls = []

    advice, cached = generate_trader_advice(
        _snapshot(), state_dir=tmp_path, generate_fn=lambda *_: calls.append(True)
    )

    assert calls == [] and cached is False
    assert advice["desk_stance"] == "WAIT"
    assert advice["reason_code"] == "NO_SUPPORTED_SCENARIO"
    assert advice["execution_authority"] == "ADVISORY_ONLY"
    assert list(tmp_path.iterdir()) == []


def test_valid_advice_is_cached_by_complete_fact_sheet(tmp_path) -> None:
    calls = []

    def generate(_model, _facts):
        calls.append(True)
        return _valid_output()

    first, first_cached = generate_trader_advice(
        _snapshot(_scenario()), state_dir=tmp_path, model="test-model", generate_fn=generate
    )
    second, second_cached = generate_trader_advice(
        _snapshot(_scenario()), state_dir=tmp_path, model="test-model", generate_fn=generate
    )

    assert first_cached is False and second_cached is True and len(calls) == 1
    assert first["execution_authority"] == "ADVISORY_ONLY"
    assert first["order_calls"] == 0
    assert second["source_fingerprint"] == first["source_fingerprint"]


def test_premarket_plan_pins_exact_coordinates_and_remains_ineligible_for_live(tmp_path) -> None:
    snapshot = _snapshot(_scenario(evidence_revisions={"candidate": "cand-r1"}))
    advice = {
        **_valid_output(),
        "generated_at_utc": "2026-08-09T01:01:00+00:00",
        "source_fingerprint": "source-fp",
        "model": "test-model",
    }

    plan = build_premarket_trader_plan(snapshot, advice)

    selected = plan["selected_exact_scenarios"][0]
    assert selected["scenario_id"] == "sc-1"
    assert selected["entry_band"] == [70000, 71000]
    assert selected["stop"] == 68000 and selected["target"] == 76000
    assert selected["candidate_id"] == "candidate-1"
    assert selected["scan_run_id"] == "scan-1"
    assert selected["match_set_id"] == "match-set-1"
    assert selected["bar_revision"] == "bars.rev1"
    assert selected["evidence_revisions"] == {"candidate": "cand-r1"}
    assert plan["execution_authority"] == "PROPOSAL_ONLY"
    assert plan["eligible_for_live"] is False and plan["order_calls"] == 0


def test_premarket_plan_is_durable_but_never_creates_an_arm_or_order(tmp_path) -> None:
    plan, cached = generate_premarket_trader_plan(
        _snapshot(_scenario()), state_dir=tmp_path, model="test-model",
        generate_fn=lambda *_: _valid_output(),
    )

    assert cached is False and plan["selected_exact_scenarios"][0]["scenario_id"] == "sc-1"
    files = {path.name for path in tmp_path.iterdir()}
    assert files == {"desk_trader_advice.json", "premarket_trader_plan.json"}
    assert not list(tmp_path.glob("*arm*"))


def test_dashboard_route_is_explicit_post_and_passes_current_surface(tmp_path) -> None:
    snapshot_path = tmp_path / "observe" / "surface_snapshot.json"
    snapshot = _snapshot(_scenario())
    write_json(snapshot_path, snapshot)
    captured = []

    def advise(received, **kwargs):
        captured.append((received, kwargs))
        return ({**_valid_output(), "execution_authority": "ADVISORY_ONLY",
                 "generated_at_utc": "2026-08-09T01:01:00+00:00", "model": "fake"}, False)

    client = TestClient(create_app(
        tmp_path / "state", tmp_path / "logs", surface_snapshot_path=snapshot_path,
        trader_advice_fn=advise,
    ))

    assert client.get("/api/desk/trader-advice").status_code == 405
    response = client.post("/api/desk/trader-advice", json={"force": True})

    assert response.status_code == 200
    assert response.json()["execution_authority"] == "ADVISORY_ONLY"
    assert captured[0][0]["schema_version"] == "surface_snapshot.v1"
    assert captured[0][1]["force"] is True


def test_desk_ui_requires_explicit_button_and_reload_does_not_call_llm(tmp_path) -> None:
    client = TestClient(create_app(tmp_path / "state", tmp_path / "logs"))
    html = client.get("/desk").text

    assert "현재 데이터로 판단" in html
    assert "fetch('/api/desk/trader-advice'" in html
    reload_handler = html.split("$('reloadBtn').addEventListener", 1)[1].split(";", 1)[0]
    assert "/api/desk/trader-advice" not in reload_handler
