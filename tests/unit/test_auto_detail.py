from __future__ import annotations

from dataclasses import replace

from stockbot.analysis.build_auto_detail import build_auto_detail, build_auto_section
from stockbot.analysis.nominate_candidate import (
    EvaluationEvent,
    EvaluationRequestState,
    ScenarioEvaluationRequest,
)
from stockbot.shared.contracts.scenario_match import ScenarioLeg

NOW = "2026-07-30T01:00:00+00:00"


def _request(**changes) -> ScenarioEvaluationRequest:
    initial = EvaluationEvent(
        None, EvaluationRequestState.REQUESTED, NOW, "operator nomination", "scenario.rev1"
    )
    base = ScenarioEvaluationRequest(
        request_id="evaluation-1", actor="desk", symbol="005930",
        candidate_id="candidate-1", scan_run_id="scan-1", analysis_id="analysis-1",
        analysis_revision="analysis.rev1", evidence_set_id="evidence-1",
        match_set_id="match-1", scenario_id="scenario-1",
        scenario_revision="scenario.rev1", playbook="breakout",
        supported_scenario_count=2, rejected_scenario_count=1,
        legs=(ScenarioLeg(leg=1, entry_price=100.0, source="scenario"),),
        entry_band=(99.0, 100.0), stop=90.0, target=120.0,
        valid_until="2026-07-30T06:00:00+00:00",
        invalidation_predicates=("support_lost",), data_quality_status="VALID",
        bar_revision="bars.rev1", price=101.0, price_asof=NOW,
        distance_to_entry_pct=1.0, state=EvaluationRequestState.REQUESTED,
        created_at=NOW, timeline=(initial,),
    )
    return replace(base, **changes)


def test_auto_list_does_not_compute_distance_from_stale_mark():
    section = build_auto_section(
        [_request()],
        marks={"005930": {"price": 105.0, "asof": NOW, "stale": True}},
        positions=[],
    )
    row = section["lanes"]["REQUESTED"]["items"][0]

    assert row["price_health"] == "STALE"
    assert row["current_price"] == 105.0
    assert row["distance_to_entry_pct"] is None
    assert row["supported_scenario_count"] == 2
    assert row["rejected_scenario_count"] == 1
    assert section["lanes"]["INVALIDATED"]["status"] == "UNSUPPORTED"


def test_auto_detail_joins_position_only_by_originating_scenario_identity():
    selected = _request()
    sibling = _request(
        request_id="evaluation-2", scenario_id="scenario-2",
        scenario_revision="scenario.rev2", playbook="pullback", entry_band=(95.0, 96.0),
    )
    wrong_sibling_position = {
        "symbol": "005930", "originating_scenario_id": "scenario-2",
        "originating_scenario_revision": "scenario.rev2", "actual_avg_entry": 95.5,
        "current_stop": 92.0,
    }

    detail = build_auto_detail(
        selected.request_id, [selected, sibling], positions=[wrong_sibling_position]
    )

    assert len(detail["scenario_cohort"]) == 2
    assert detail["position"] is None
    assert detail["position_status"] == "NOT_ENTERED"
    assert detail["selected_scenario"]["entry_band"] == [99.0, 100.0]


def test_auto_detail_keeps_planned_and_actual_values_distinct():
    selected = _request()
    own_position = {
        "symbol": "005930", "originating_scenario_id": "scenario-1",
        "originating_scenario_revision": "scenario.rev1", "actual_avg_entry": 100.5,
        "current_stop": 93.0, "quantity": 3,
    }

    detail = build_auto_detail(selected.request_id, [selected], positions=[own_position])

    assert detail["position"]["actual_avg_entry"] == 100.5
    assert detail["selected_scenario"]["entry_band"] == [99.0, 100.0]
    assert detail["position"]["current_stop"] == 93.0
    assert detail["selected_scenario"]["planned_stop"] == 90.0
    assert detail["selected_scenario"]["legs"][0]["entry_price"] == 100.0


def test_auto_detail_carries_current_mark_with_asof_and_health():
    selected = _request()

    detail = build_auto_detail(
        selected.request_id,
        [selected],
        positions=[],
        marks={"005930": {"price": 101.0, "asof": NOW, "stale": False}},
    )

    assert detail["market_mark"] == {
        "current_price": 101.0,
        "price_asof": NOW,
        "price_health": "LIVE",
        "distance_to_entry_pct": 1.0,
    }


def test_auto_detail_does_not_publish_distance_for_stale_mark():
    selected = _request()

    detail = build_auto_detail(
        selected.request_id,
        [selected],
        positions=[],
        marks={"005930": {"price": 101.0, "asof": NOW, "stale": True}},
    )

    assert detail["market_mark"]["price_health"] == "STALE"
    assert detail["market_mark"]["distance_to_entry_pct"] is None


def test_first_ready_scenario_is_cohort_winner_and_siblings_are_suppressed():
    base = _request()
    ready_event = EvaluationEvent(
        EvaluationRequestState.REQUESTED, EvaluationRequestState.WATCHING,
        "2026-07-30T01:01:00+00:00", "queue attached", "queue.rev1",
    )
    trigger_event = EvaluationEvent(
        EvaluationRequestState.WATCHING, EvaluationRequestState.READY,
        "2026-07-30T01:02:00+00:00", "triggered", "queue.rev2",
    )
    winner = replace(
        base, state=EvaluationRequestState.READY,
        timeline=(*base.timeline, ready_event, trigger_event),
    )
    sibling = _request(
        request_id="evaluation-2", scenario_id="scenario-2", scenario_revision="scenario.rev2",
    )

    detail = build_auto_detail(sibling.request_id, [sibling, winner], positions=[])

    assert detail["winner_request_id"] == "evaluation-1"
    rows = {row["request_id"]: row for row in detail["scenario_cohort"]}
    assert rows["evaluation-1"]["suppressed"] is False
    assert rows["evaluation-2"]["suppressed"] is True
