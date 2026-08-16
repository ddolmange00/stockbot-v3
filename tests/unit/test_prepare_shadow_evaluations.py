from __future__ import annotations

from dataclasses import replace

from trade.application.analyze_symbol_jobs import AnalyzeSymbolJobStore
from trade.application.company_analysis_store import CompanyAnalysisStore
from trade.application.nominate_candidate import EvaluationRequestState, ScenarioEvaluationStore
from trade.application.prepare_shadow_evaluations import prepare_shadow_evaluations
from trade.shared.contracts.candidate_schema import (
    SCHEMA_VERSION,
    CandidateFile,
    DataQuality,
    KeyLevels,
)
from trade.shared.paths import candidates_dir
from trade.shared.utils.atomic_json import write_json

from tests.unit.test_company_analysis import _analysis as _stored_analysis
from tests.unit.test_scenario_matcher import _candidate


def _analysis():
    base = _stored_analysis()
    return replace(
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


def _write_candidate(
    observe_dir,
    candidate,
    *,
    name: str = "KR_PREMARKET_2026-07-30.json",
    created_at: str = "2026-07-30T00:00:00+00:00",
) -> None:
    candidate_file = CandidateFile(
        schema_version=SCHEMA_VERSION,
        trading_date="2026-07-30",
        market="KR",
        scan_mode="PREMARKET",
        created_at_utc=created_at,
        expires_at="2026-07-31T00:00:00+00:00",
        data_quality=DataQuality(status="OK", provider="fixture"),
        candidates=(candidate,),
    )
    write_json(candidates_dir(observe_dir) / name, candidate_file.to_dict())


def _two_playbook_candidate():
    return _candidate(
        key_levels=KeyLevels(
            support=90.0,
            support_zone_lo=88.0,
            support_zone_hi=92.0,
            support_zone_count=2,
            resistance=110.0,
            prior_high=120.0,
            prior_low=80.0,
        ),
        playbooks=("SWING_BREAKOUT", "SWING_PULLBACK_BUY"),
    )


def test_preparation_closes_candidate_analysis_evaluation_nomination_loop_idempotently(
    tmp_path,
) -> None:
    state_dir, observe_dir = tmp_path / "state", tmp_path / "observe"
    CompanyAnalysisStore(observe_dir).save(_analysis())
    _write_candidate(observe_dir, _two_playbook_candidate())

    first = prepare_shadow_evaluations(
        state_dir, observe_dir, completed_at="2026-07-30T01:00:00+00:00"
    )
    second = prepare_shadow_evaluations(
        state_dir, observe_dir, completed_at="2026-07-30T01:00:00+00:00"
    )

    assert first.candidates_considered == 1
    assert first.evaluation_jobs_submitted == first.evaluation_jobs_succeeded == 1
    assert first.nominations_created == 2 and first.reason_counts == {}
    assert second.evaluation_jobs_submitted == 0
    assert second.nominations_created == 0 and second.nominations_reused == 2
    requests = ScenarioEvaluationStore(state_dir).load_all().requests
    assert len(requests) == 2
    assert {request.state for request in requests} == {EvaluationRequestState.REQUESTED}


def test_missing_analysis_submits_exact_candidate_pinned_analysis_job(tmp_path) -> None:
    state_dir, observe_dir = tmp_path / "state", tmp_path / "observe"
    candidate = _two_playbook_candidate()
    _write_candidate(observe_dir, candidate)

    report = prepare_shadow_evaluations(
        state_dir, observe_dir, completed_at="2026-07-30T01:00:00+00:00"
    )

    assert report.analysis_jobs_submitted == 1
    assert report.retryable_candidates == 1
    assert report.evaluation_jobs_submitted == report.nominations_created == 0
    assert report.reason_counts["company_analysis_missing"] == 1
    assert report.reason_counts["exact_analysis_pending"] == 1
    job = AnalyzeSymbolJobStore(state_dir).pending()[0]
    assert job.candidate_pin is not None
    assert job.candidate_pin.candidate_id == candidate.candidate_evidence.candidate_id
    assert job.candidate_pin.bar_revision == candidate.candidate_evidence.bar_revision


def test_retryable_candidate_closes_after_exact_analysis_arrives(tmp_path) -> None:
    state_dir, observe_dir = tmp_path / "state", tmp_path / "observe"
    _write_candidate(observe_dir, _two_playbook_candidate())

    pending = prepare_shadow_evaluations(
        state_dir, observe_dir, completed_at="2026-07-30T01:00:00+00:00"
    )
    CompanyAnalysisStore(observe_dir).save(_analysis())
    completed = prepare_shadow_evaluations(
        state_dir, observe_dir, completed_at="2026-07-30T01:01:00+00:00"
    )

    assert pending.retryable_candidates == 1
    assert completed.retryable_candidates == 0
    assert completed.nominations_created == 2


def test_analysis_bar_mismatch_never_reaches_scenario_evaluation(tmp_path) -> None:
    state_dir, observe_dir = tmp_path / "state", tmp_path / "observe"
    CompanyAnalysisStore(observe_dir).save(_analysis())
    candidate = _two_playbook_candidate()
    candidate = replace(
        candidate,
        candidate_evidence=replace(candidate.candidate_evidence, bar_revision="bars-new"),
    )
    _write_candidate(observe_dir, candidate)

    report = prepare_shadow_evaluations(
        state_dir, observe_dir, completed_at="2026-07-30T01:00:00+00:00"
    )

    assert report.reason_counts["analysis_bar_or_health_mismatch"] == 1
    assert report.analysis_jobs_submitted == 1
    assert report.evaluation_jobs_submitted == report.nominations_created == 0


def test_newer_candidate_revision_invalidates_only_old_automatic_nominations(tmp_path) -> None:
    state_dir, observe_dir = tmp_path / "state", tmp_path / "observe"
    CompanyAnalysisStore(observe_dir).save(_analysis())
    first_candidate = _two_playbook_candidate()
    _write_candidate(observe_dir, first_candidate, name="early.json")
    prepare_shadow_evaluations(
        state_dir, observe_dir, completed_at="2026-07-30T01:00:00+00:00"
    )

    second_evidence = replace(
        first_candidate.candidate_evidence,
        candidate_id="scan-2:005930",
        scan_run_id="scan-2",
        pit_cutoff="2026-07-30T02:00:00+00:00",
    )
    second_candidate = replace(first_candidate, candidate_evidence=second_evidence)
    _write_candidate(
        observe_dir,
        second_candidate,
        name="main.json",
        created_at="2026-07-30T02:00:00+00:00",
    )

    report = prepare_shadow_evaluations(
        state_dir, observe_dir, completed_at="2026-07-30T03:00:00+00:00"
    )

    requests = ScenarioEvaluationStore(state_dir).load_all().requests
    old = [request for request in requests if request.candidate_id == "scan-1:005930"]
    new = [request for request in requests if request.candidate_id == "scan-2:005930"]
    assert report.previous_nominations_invalidated == 2
    assert {request.state for request in old} == {EvaluationRequestState.INVALIDATED}
    assert len(new) == 2 and {request.state for request in new} == {
        EvaluationRequestState.REQUESTED
    }
