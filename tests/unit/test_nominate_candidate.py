from __future__ import annotations

from dataclasses import replace
from datetime import UTC, datetime, timedelta

import pytest

from stockbot.analysis.nominate_candidate import (
    ANALYSIS_CANDIDATE_CONSISTENCY_CONTRACT,
    EvaluationRequestError,
    EvaluationRequestState,
    ScenarioEvaluationRequest,
    ScenarioEvaluationStore,
    apply_scenario_queue_transitions,
    mark_evaluation_entered,
    nominate_candidate,
)
from stockbot.app.runtime.control_requests import (
    ControlAction,
    ControlRequest,
    validate_arm_against_evaluations,
)
from stockbot.scenario.scenario_intake import _record_from_hypothesis
from stockbot.scenario.scenario_queue import (
    ScenarioQueueStore,
    ScenarioState,
    ScenarioTransition,
)
from stockbot.shared.contracts.candidate_schema import parse_candidate_item
from stockbot.shared.contracts.scenario_match import parse_scenario_match_set
from stockbot.surface.surface_intake import consume_scenario_evaluation_requests

NOW = datetime(2026, 7, 30, 1, 0, tzinfo=UTC)


def _candidate(*, price_stale: bool = False) -> dict:
    return {
        "symbol": "005930",
        "candidate_id": "scan-1:005930",
        "scan_run_id": "scan-1",
        "evidence_status": "VALID",
        "bar_revision": "bars.rev1",
        "current_price": 101.0,
        "current_price_asof": NOW.isoformat(),
        "current_price_stale": price_stale,
        "scenario_match_set": {
            "schema_version": "scenario_match_set.v1",
            "match_set_id": "match-1",
            "candidate_id": "scan-1:005930",
            "scan_run_id": "scan-1",
            "symbol": "005930",
            "evaluated_playbooks": ["SWING_BREAKOUT"],
            "outcomes": [{
                "scenario_id": "scenario-1",
                "revision": "scenario.rev1",
                "candidate_id": "scan-1:005930",
                "scan_run_id": "scan-1",
                "symbol": "005930",
                "playbook": "SWING_BREAKOUT",
                "strategy_id": "strategy-1",
                "strategy_revision": "strategy.rev1",
                "template_id": "T01",
                "status": "SUPPORTED",
                "confirmation": [{"predicate_id": "breakout", "evaluator": "price_gte_entry"}],
                "invalidation": [{"predicate_id": "support_lost", "evaluator": "price_lte_stop"}],
                "timeout": {"predicate_id": "timeout", "evaluator": "valid_until"},
                "freshness": [{"predicate_id": "price_fresh", "evaluator": "mark_age_lte_60s"}],
                "entry": 100.0,
                "stop": 90.0,
                "target": 120.0,
                "rr": 2.0,
                "basis": "breakout",
                "legs": [{"leg": 1, "entry_price": 100.0, "source": "scenario"}],
                "evidence_keys": ["bars.rev1"],
                "pit_cutoff": NOW.isoformat(),
                "valid_until": (NOW + timedelta(hours=4)).isoformat(),
                "rejection_reason": None,
                "rejection_evidence": [],
            }],
        },
    }


def _analysis(
    *,
    revision: str = "analysis.rev1",
    bar_revision: str = "bars.rev1",
    price_as_of: str = NOW.isoformat(),
    price_bars_health: str = "LIVE",
    market: str = "KR",
) -> dict:
    return {
        "symbol": "005930",
        "market": market,
        "analysis_id": "analysis-1",
        "revision": revision,
        "evidence_set_id": "evidence-1",
        "quick": {
            "pit_cutoff": NOW.isoformat(),
            "market_snapshot": {"bar_revision": bar_revision, "price_as_of": price_as_of},
            "section_health": [["price_bars", price_bars_health]],
        },
    }


def test_nomination_is_durable_typed_evaluation_request_not_order(tmp_path):
    request = nominate_candidate(
        tmp_path,
        candidate=_candidate(),
        analysis=_analysis(),
        scenario_id="scenario-1",
        expected_analysis_revision="analysis.rev1",
        actor="desk",
        now=NOW,
        request_id="evaluation-1",
    )

    assert request.state is EvaluationRequestState.REQUESTED
    assert request.analysis_revision == "analysis.rev1"
    assert request.scenario_revision == "scenario.rev1"
    assert request.confirmation_predicates == ("breakout",)
    assert request.confirmation_contract_version == "predicate_refs.v1"
    assert request.entry_band == (100.0, 100.0)
    assert request.invalidation_predicates == ("support_lost",)
    assert not hasattr(request, "order_type")
    assert ScenarioEvaluationStore(tmp_path).load("evaluation-1") == request


def test_arm_validator_requires_exact_ready_evaluation_revision(tmp_path):
    evaluation = nominate_candidate(
        tmp_path, candidate=_candidate(), analysis=_analysis(),
        scenario_id="scenario-1", expected_analysis_revision="analysis.rev1",
        actor="desk", now=NOW, request_id="evaluation-1",
    )
    store = ScenarioEvaluationStore(tmp_path)
    store.transition(
        evaluation.request_id, EvaluationRequestState.WATCHING,
        at=(NOW + timedelta(minutes=1)).isoformat(), reason="queue attached",
        evidence_revision=evaluation.scenario_revision,
    )
    store.transition(
        evaluation.request_id, EvaluationRequestState.READY,
        at=(NOW + timedelta(minutes=2)).isoformat(), reason="activation confirmed",
        evidence_revision=evaluation.scenario_revision,
    )
    arm = ControlRequest.new(
        action=ControlAction.ARM_ENTRY_COHORT, requested_by="desk", reason="승인",
        request_id="arm-1", requested_at_utc=NOW.isoformat(),
        payload={"scan_run_id": "scan-1", "scenario_ids": ["scenario-1"],
                 "scenario_revisions": {"scenario-1": evaluation.scenario_revision},
                 "evidence_revision": "match-1",
                 "expires_at": (NOW + timedelta(hours=1)).isoformat()},
    )

    assert validate_arm_against_evaluations(
        tmp_path, arm, now_utc=(NOW + timedelta(minutes=3)).isoformat(),
    ) == (True, "exact READY scenario cohort verified")
    wrong = replace(arm, payload={**arm.payload, "evidence_revision": "match-wrong"})
    assert validate_arm_against_evaluations(
        tmp_path, wrong, now_utc=(NOW + timedelta(minutes=3)).isoformat(),
    )[0] is False
    too_long = replace(arm, payload={
        **arm.payload, "expires_at": (NOW + timedelta(hours=5)).isoformat(),
    })
    valid, detail = validate_arm_against_evaluations(
        tmp_path, too_long, now_utc=(NOW + timedelta(minutes=3)).isoformat(),
    )
    assert valid is False
    assert "exceeds evaluation validity" in detail


def test_nomination_rejects_analysis_revision_race(tmp_path):
    with pytest.raises(EvaluationRequestError, match="analysis revision changed"):
        nominate_candidate(
            tmp_path,
            candidate=_candidate(),
            analysis=_analysis(revision="analysis.rev2"),
            scenario_id="scenario-1",
            expected_analysis_revision="analysis.rev1",
            actor="desk",
            now=NOW,
        )


def test_nomination_rejects_analysis_bar_identity_mismatch(tmp_path):
    with pytest.raises(EvaluationRequestError, match="bar revision does not match"):
        nominate_candidate(
            tmp_path,
            candidate=_candidate(),
            analysis=_analysis(bar_revision="bars.other"),
            scenario_id="scenario-1",
            expected_analysis_revision="analysis.rev1",
            actor="desk",
            now=NOW,
        )


def test_nomination_accepts_stale_labelled_analysis_and_records_the_label(tmp_path):
    """STALE is a wall-clock freshness label, not an approval verdict.

    The analysis worker is asynchronous by contract, so a candidate-pinned analysis is virtually
    always produced more than ``MARK_STALE_AFTER_SECONDS`` after the scan cutoff it pins.  Gating
    on LIVE therefore demanded two mutually exclusive things (reuse the scan's pinned bars *and*
    carry a mark younger than 300s) and no evaluation row was ever produced.  Consistency is bar
    identity plus same-trading-day decision identity; the label is recorded on the request.
    """
    request = nominate_candidate(
        tmp_path,
        candidate=_candidate(),
        analysis=_analysis(price_bars_health="STALE"),
        scenario_id="scenario-1",
        expected_analysis_revision="analysis.rev1",
        actor="desk",
        now=NOW,
        request_id="evaluation-stale-label",
    )

    assert request.state is EvaluationRequestState.REQUESTED
    assert request.analysis_price_bars_health == "STALE"
    assert ScenarioEvaluationStore(tmp_path).load(
        "evaluation-stale-label"
    ).analysis_price_bars_health == "STALE"


@pytest.mark.parametrize("mutation,error", [
    ("ready", None),
    ("not_ready", "DAILY_BASIS_NOT_READY"),
    ("bad_count", "DAILY_BASIS_INVALID"),
    ("wrong_revision", "DAILY_BASIS_INVALID"),
    ("wrong_market", "DAILY_BASIS_INVALID"),
    ("unknown_session", "DAILY_BASIS_INVALID"),
    ("missing_field", "DAILY_BASIS_INVALID"),
    ("after_price", "DAILY_BASIS_AFTER_PRICE"),
])
def test_nomination_does_not_accept_equal_bar_ids_with_unusable_completed_receipt(
    tmp_path, mutation, error,
):
    from stockbot.analysis.daily_analysis_basis import completed_daily_series
    from stockbot.analysis.nominate_candidate import check_analysis_candidate_consistency
    from tests.unit.test_daily_analysis_basis import source

    raw = source("KR", NOW.isoformat(), ["2026-07-28", "2026-07-29", "2026-07-30"])
    child, basis = completed_daily_series(raw)
    receipt = basis.to_dict()
    analysis = _analysis(bar_revision=child.bar_set_id)
    candidate = _candidate()
    candidate["bar_revision"] = child.bar_set_id
    candidate["scenario_match_set"]["outcomes"][0]["evidence_keys"] = [child.bar_set_id]
    if mutation == "not_ready":
        receipt.update(status="NOT_READY", included_count=0, completed_bar_revision=None,
            completed_through=None, completed_at=None, blank_reason="session boundaries unknown")
    elif mutation == "bad_count":
        receipt["included_count"] = 0
    elif mutation == "wrong_revision":
        receipt["completed_bar_revision"] = raw.bar_set_id
    elif mutation == "wrong_market":
        receipt["market"] = "US"
    elif mutation == "unknown_session":
        receipt["exclusions"] = [{"date": "2026-07-30", "reason": "CALENDAR_UNKNOWN"}]
    elif mutation == "missing_field":
        del receipt["cutoff"]
    elif mutation == "after_price":
        receipt["cutoff"] = (NOW + timedelta(minutes=1)).isoformat()
    analysis["quick"]["market_snapshot"]["daily_basis"] = receipt
    verdict = check_analysis_candidate_consistency(analysis,
        candidate_bar_revision=child.bar_set_id, candidate_asof=NOW.isoformat())
    if error is None:
        assert verdict.ok and verdict.code == "EXACT"
        request = nominate_candidate(tmp_path, candidate=candidate, analysis=analysis,
            scenario_id="scenario-1", expected_analysis_revision="analysis.rev1", actor="desk", now=NOW)
        assert ScenarioEvaluationStore(tmp_path).load(request.request_id) == request
        return
    assert not verdict.ok and verdict.code == error
    with pytest.raises(EvaluationRequestError):
        nominate_candidate(tmp_path, candidate=candidate, analysis=analysis,
            scenario_id="scenario-1", expected_analysis_revision="analysis.rev1", actor="desk", now=NOW)
    assert ScenarioEvaluationStore(tmp_path).load_all().requests == ()


def test_nomination_rejects_analysis_market_older_than_candidate_cutoff(tmp_path):
    with pytest.raises(EvaluationRequestError, match="precedes the candidate decision cutoff"):
        nominate_candidate(
            tmp_path,
            candidate=_candidate(),
            analysis=_analysis(
                price_as_of=(NOW - timedelta(minutes=1)).isoformat(),
            ),
            scenario_id="scenario-1",
            expected_analysis_revision="analysis.rev1",
            actor="desk",
            now=NOW,
        )


def test_nomination_rejects_analysis_market_from_another_trading_day(tmp_path):
    """Same bar revision on the next KST session is different-day evidence, not this decision."""
    with pytest.raises(EvaluationRequestError, match="different trading day"):
        nominate_candidate(
            tmp_path,
            candidate=_candidate(),
            analysis=_analysis(price_as_of=(NOW + timedelta(days=1)).isoformat()),
            scenario_id="scenario-1",
            expected_analysis_revision="analysis.rev1",
            actor="desk",
            now=NOW,
        )


def test_nomination_requires_recorded_price_bars_health_and_known_market(tmp_path):
    analysis = _analysis()
    analysis["quick"]["section_health"] = [["financials", "LIVE"]]
    with pytest.raises(EvaluationRequestError, match="price_bars health is required"):
        nominate_candidate(
            tmp_path, candidate=_candidate(), analysis=analysis, scenario_id="scenario-1",
            expected_analysis_revision="analysis.rev1", actor="desk", now=NOW,
        )
    with pytest.raises(EvaluationRequestError, match="analysis market is required"):
        nominate_candidate(
            tmp_path, candidate=_candidate(), analysis=_analysis(market="MARS"),
            scenario_id="scenario-1", expected_analysis_revision="analysis.rev1",
            actor="desk", now=NOW,
        )


def test_nomination_rejects_scenario_that_did_not_pin_candidate_bar(tmp_path):
    candidate = _candidate()
    candidate["scenario_match_set"]["outcomes"][0]["evidence_keys"] = ["bars.other"]

    with pytest.raises(EvaluationRequestError, match="scenario does not pin candidate bar"):
        nominate_candidate(
            tmp_path,
            candidate=candidate,
            analysis=_analysis(),
            scenario_id="scenario-1",
            expected_analysis_revision="analysis.rev1",
            actor="desk",
            now=NOW,
        )


def test_nomination_rejects_stale_price_instead_of_synthesizing_distance(tmp_path):
    with pytest.raises(EvaluationRequestError, match="price evidence is stale"):
        nominate_candidate(
            tmp_path,
            candidate=_candidate(price_stale=True),
            analysis=_analysis(),
            scenario_id="scenario-1",
            expected_analysis_revision="analysis.rev1",
            actor="desk",
            now=NOW,
        )


def test_same_request_id_is_idempotent_and_transition_requires_evidence(tmp_path):
    first = nominate_candidate(
        tmp_path,
        candidate=_candidate(),
        analysis=_analysis(),
        scenario_id="scenario-1",
        expected_analysis_revision="analysis.rev1",
        actor="desk",
        now=NOW,
        request_id="evaluation-1",
    )
    second = nominate_candidate(
        tmp_path,
        candidate=_candidate(),
        analysis=_analysis(),
        scenario_id="scenario-1",
        expected_analysis_revision="analysis.rev1",
        actor="desk",
        now=NOW,
        request_id="evaluation-1",
    )
    store = ScenarioEvaluationStore(tmp_path)
    watching = store.transition(
        "evaluation-1",
        EvaluationRequestState.WATCHING,
        at=(NOW + timedelta(minutes=1)).isoformat(),
        reason="scenario queue attached",
        evidence_revision="scenario_queue.rev1",
    )

    assert first == second
    assert watching.timeline[-1].evidence_revision == "scenario_queue.rev1"
    assert watching.timeline[-1].from_state is EvaluationRequestState.REQUESTED
    with pytest.raises(EvaluationRequestError, match="evidence_revision"):
        store.transition(
            "evaluation-1",
            EvaluationRequestState.READY,
            at=(NOW + timedelta(minutes=2)).isoformat(),
            reason="gate passed",
            evidence_revision="",
        )


def test_intake_attaches_request_to_exact_queue_revision_then_marks_ready(tmp_path):
    request = nominate_candidate(
        tmp_path, candidate=_candidate(), analysis=_analysis(), scenario_id="scenario-1",
        expected_analysis_revision="analysis.rev1", actor="desk", now=NOW,
        request_id="evaluation-1",
    )
    raw_candidate = {
        "symbol": "005930", "rank": 1, "context_score": 80.0,
        "intraday_potential_score": 70.0, "swing_context_score": 60.0,
        "candidate_types": ["SWING_BREAKOUT"], "engine_family_scores": {},
        "allowed_playbooks": ["SWING_BREAKOUT"], "key_levels": {},
        "activation_required": [], "risk_flags": [], "engine_votes": [],
    }
    item = parse_candidate_item(raw_candidate)
    hypothesis = parse_scenario_match_set(_candidate()["scenario_match_set"]).outcomes[0]
    record, reason, _ = _record_from_hypothesis(
        item, hypothesis, scan_profile="PREMARKET", trading_date="2026-07-30",
        risk_budget_krw=None, account_equity=None,
    )
    assert reason is None and record is not None
    record = replace(record, match_set_id="match-1")
    queue = ScenarioQueueStore(tmp_path / "scenario_queue.json")
    queue.enqueue(record, data_quality="OK", now=NOW)

    assert consume_scenario_evaluation_requests(tmp_path, now=NOW) == 1
    watching = ScenarioEvaluationStore(tmp_path).load(request.request_id)
    assert watching is not None and watching.state is EvaluationRequestState.WATCHING
    queue.mark_triggered("scenario-1", at=(NOW + timedelta(minutes=1)).isoformat())
    assert consume_scenario_evaluation_requests(
        tmp_path, now=NOW + timedelta(minutes=1)
    ) == 1
    ready = ScenarioEvaluationStore(tmp_path).load(request.request_id)
    assert ready is not None and ready.state is EvaluationRequestState.READY
    assert ready.timeline[-1].evidence_revision.startswith("scenario_queue:")


def test_intake_expires_from_pinned_valid_until_without_queue_inference(tmp_path):
    request = nominate_candidate(
        tmp_path, candidate=_candidate(), analysis=_analysis(), scenario_id="scenario-1",
        expected_analysis_revision="analysis.rev1", actor="desk", now=NOW,
        request_id="evaluation-1",
    )

    assert consume_scenario_evaluation_requests(
        tmp_path, now=NOW + timedelta(hours=5)
    ) == 1
    expired = ScenarioEvaluationStore(tmp_path).load(request.request_id)
    assert expired is not None and expired.state is EvaluationRequestState.EXPIRED
    assert expired.timeline[-1].evidence_revision == "scenario.rev1"


def test_queue_invalidation_event_closes_matching_evaluation_with_exact_reason(tmp_path):
    request = nominate_candidate(
        tmp_path, candidate=_candidate(), analysis=_analysis(), scenario_id="scenario-1",
        expected_analysis_revision="analysis.rev1", actor="desk", now=NOW,
        request_id="evaluation-1",
    )
    transition = ScenarioTransition(
        scenario_id="scenario-1", symbol="005930", from_state=ScenarioState.WATCH,
        to_state=ScenarioState.ABORTED, reason="support_lost",
        at=(NOW + timedelta(minutes=1)).isoformat(),
    )

    assert apply_scenario_queue_transitions(tmp_path, [transition]) == 1
    invalidated = ScenarioEvaluationStore(tmp_path).load(request.request_id)
    assert invalidated is not None and invalidated.state is EvaluationRequestState.INVALIDATED
    assert invalidated.timeline[-1].reason == "support_lost"
    assert invalidated.timeline[-1].evidence_revision == "scenario.rev1"


def test_exact_position_lineage_advances_evaluation_to_entered(tmp_path):
    request = nominate_candidate(
        tmp_path, candidate=_candidate(), analysis=_analysis(), scenario_id="scenario-1",
        expected_analysis_revision="analysis.rev1", actor="desk", now=NOW,
        request_id="evaluation-1",
    )

    assert mark_evaluation_entered(
        tmp_path, scenario_id="scenario-1", scenario_revision="scenario.rev1",
        bar_revision="bars.rev1", position_id="trade-1",
        at=(NOW + timedelta(minutes=2)).isoformat(),
    ) == 1
    entered = ScenarioEvaluationStore(tmp_path).load(request.request_id)
    assert entered is not None and entered.state is EvaluationRequestState.ENTERED
    assert [event.to_state for event in entered.timeline[-3:]] == [
        EvaluationRequestState.WATCHING,
        EvaluationRequestState.READY,
        EvaluationRequestState.ENTERED,
    ]
    assert entered.timeline[-1].evidence_revision == "position:trade-1:bars.rev1"


# ── R3: pinned_analysis 동결 계약 ──

def test_nomination_freezes_the_consumer_contract_of_the_analysis_not_the_whole_document(tmp_path):
    request = nominate_candidate(
        tmp_path, candidate=_candidate(), analysis=_analysis(),
        scenario_id="scenario-1", expected_analysis_revision="analysis.rev1",
        actor="desk", now=NOW, request_id="evaluation-1",
    )

    assert request.schema_version == "scenario_evaluation.v2"
    assert request.pinned_analysis == {
        "analysis_consistency_contract": ANALYSIS_CANDIDATE_CONSISTENCY_CONTRACT,
        "symbol": "005930",
        "analysis_id": "analysis-1",
        "revision": "analysis.rev1",
        "evidence_set_id": "evidence-1",
        "market": "KR",
        "quick": {"section_health": [["price_bars", "LIVE"]],
                  "pit_cutoff": NOW.isoformat(),
                  "market_snapshot": {"bar_revision": "bars.rev1", "price_as_of": NOW.isoformat()}},
    }
    # 전문 사본 금지 — 소비자가 읽지 않는 축은 싣지 않는다(두 번째 사본 = 계보 분기).
    assert "price" not in request.pinned_analysis["quick"]["market_snapshot"]
    assert "financial_periods" not in request.pinned_analysis
    reloaded = ScenarioEvaluationStore(tmp_path).load("evaluation-1")
    assert reloaded.pinned_analysis == request.pinned_analysis


def test_pinned_analysis_identity_must_match_the_request(tmp_path):
    request = nominate_candidate(
        tmp_path, candidate=_candidate(), analysis=_analysis(),
        scenario_id="scenario-1", expected_analysis_revision="analysis.rev1",
        actor="desk", now=NOW, request_id="evaluation-1",
    )

    with pytest.raises(EvaluationRequestError, match="pinned analysis identity"):
        replace(
            request,
            pinned_analysis={**request.pinned_analysis, "revision": "analysis.other"},
        )


def test_v1_records_written_before_the_projection_still_load(tmp_path):
    """구 기록 판독 호환: v1 파일은 pinned_analysis 없이 그대로 읽힌다(거부 아님)."""
    request = nominate_candidate(
        tmp_path, candidate=_candidate(), analysis=_analysis(),
        scenario_id="scenario-1", expected_analysis_revision="analysis.rev1",
        actor="desk", now=NOW, request_id="evaluation-1",
    )
    legacy = request.to_dict()
    legacy["schema_version"] = "scenario_evaluation.v1"
    legacy.pop("pinned_analysis")

    restored = ScenarioEvaluationRequest.from_dict(legacy)

    assert restored.schema_version == "scenario_evaluation.v1"
    assert restored.pinned_analysis is None


def test_unknown_schema_version_is_still_rejected(tmp_path):
    """뮤테이션: 호환 집합은 v1/v2 뿐 — 아무 문자열이나 통과하지 않는다."""
    request = nominate_candidate(
        tmp_path, candidate=_candidate(), analysis=_analysis(),
        scenario_id="scenario-1", expected_analysis_revision="analysis.rev1",
        actor="desk", now=NOW, request_id="evaluation-1",
    )
    raw = request.to_dict()
    raw["schema_version"] = "scenario_evaluation.v3"

    with pytest.raises(EvaluationRequestError, match="unsupported scenario evaluation schema"):
        ScenarioEvaluationRequest.from_dict(raw)


def test_pinned_projection_rejects_a_malformed_persisted_value(tmp_path):
    request = nominate_candidate(
        tmp_path, candidate=_candidate(), analysis=_analysis(),
        scenario_id="scenario-1", expected_analysis_revision="analysis.rev1",
        actor="desk", now=NOW, request_id="evaluation-1",
    )
    raw = request.to_dict()
    raw["pinned_analysis"] = ["not", "an", "object"]

    with pytest.raises(EvaluationRequestError, match="pinned_analysis must be an object"):
        ScenarioEvaluationRequest.from_dict(raw)


@pytest.mark.parametrize("missing", [
    "parent_analysis_id", "reprocessed_at", "policy_revision", "basis_revision",
    "benchmark_status", "interpretation", "schema_version",
])
def test_reprocessing_receipt_does_not_default_missing_provenance(missing):
    from stockbot.shared.contracts.company_analysis import AnalysisReprocessingReceipt

    receipt = AnalysisReprocessingReceipt(parent_analysis_id="parent", reprocessed_at=NOW.isoformat(),
        policy_revision="completed_daily_reprocessing.v1", basis_revision="daily_basis_fixture").to_dict()
    del receipt[missing]
    with pytest.raises(ValueError, match=f"reprocessing requires {missing}"):
        AnalysisReprocessingReceipt.from_dict(receipt)


@pytest.mark.parametrize("mutation,code", [
    ("basis", "ANALYSIS_REPROCESSING_INVALID"),
    ("parent", "ANALYSIS_REPROCESSING_INVALID"),
    ("naive", "ANALYSIS_REPROCESSING_INVALID"),
    ("role", "ANALYSIS_REPROCESSING_INVALID"),
    ("before_pit", "ANALYSIS_REPROCESSING_INVALID"),
    ("future_pit", "ANALYSIS_PIT_AFTER_CANDIDATE"),
])
def test_retrospective_receipt_must_match_selected_view_basis_and_clocks(mutation, code):
    from stockbot.analysis.daily_analysis_basis import completed_daily_series
    from stockbot.analysis.nominate_candidate import check_analysis_candidate_consistency
    from stockbot.shared.contracts.company_analysis import AnalysisReprocessingReceipt
    from tests.unit.test_daily_analysis_basis import source

    raw = source("KR", NOW.isoformat(), ["2026-07-28", "2026-07-29", "2026-07-30"])
    child, basis = completed_daily_series(raw)
    analysis = _analysis(bar_revision=child.bar_set_id)
    view = analysis["quick"]
    view["market_snapshot"]["daily_basis"] = basis.to_dict()
    receipt = AnalysisReprocessingReceipt(parent_analysis_id="parent", reprocessed_at=NOW.isoformat(),
        policy_revision="completed_daily_reprocessing.v1", basis_revision=basis.revision).to_dict()
    if mutation == "basis":
        receipt["basis_revision"] = "unrelated_basis"
    elif mutation == "parent":
        receipt["parent_analysis_id"] = analysis["analysis_id"]
    elif mutation == "naive":
        receipt["reprocessed_at"] = "2026-07-30T01:00:00"
    elif mutation == "role":
        receipt["interpretation"] = "ORIGINAL_DECISION"
    elif mutation == "before_pit":
        receipt["reprocessed_at"] = (NOW - timedelta(minutes=1)).isoformat()
    elif mutation == "future_pit":
        view["pit_cutoff"] = (NOW + timedelta(minutes=1)).isoformat()
    view["reprocessing"] = receipt
    verdict = check_analysis_candidate_consistency(analysis,
        candidate_bar_revision=child.bar_set_id, candidate_asof=NOW.isoformat())
    assert not verdict.ok and verdict.code == code


def test_frozen_projection_uses_health_and_clock_from_the_same_view_as_the_bars():
    from stockbot.analysis.nominate_candidate import project_pinned_analysis

    analysis = _analysis()
    selected = analysis.pop("quick")
    analysis["quick"] = {"section_health": [["price_bars", "UNSUPPORTED"]]}
    analysis["full"] = selected
    frozen = project_pinned_analysis(analysis)
    assert frozen["quick"]["section_health"] == [["price_bars", "LIVE"]]
    assert frozen["quick"]["pit_cutoff"] == selected["pit_cutoff"]
    assert frozen["quick"]["market_snapshot"] == selected["market_snapshot"]


def test_an_omitted_correction_in_quick_is_not_repaired_using_another_view():
    from stockbot.analysis.nominate_candidate import check_analysis_candidate_consistency

    analysis = _analysis()
    analysis["full"] = {"reprocessing": {"interpretation": "RETROSPECTIVE_CORRECTION"}}
    verdict = check_analysis_candidate_consistency(analysis,
        candidate_bar_revision="bars.rev1", candidate_asof=NOW.isoformat())
    assert not verdict.ok and verdict.code == "ANALYSIS_REPROCESSING_VIEW_MISMATCH"
