from __future__ import annotations

from dataclasses import replace

from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
from stockbot.analysis.evaluate_scenarios_jobs import (
    ScenarioEvaluationJobStatus,
    ScenarioEvaluationJobStore,
    evaluate_scenario_job,
    run_scenario_evaluation_job,
    submit_scenario_evaluation,
)
from stockbot.shared.contracts.candidate_schema import (
    SCHEMA_VERSION,
    CandidateFile,
    DataQuality,
    KeyLevels,
)
from stockbot.shared.paths import candidates_dir, scenario_evaluation_job_path
from stockbot.shared.utils.atomic_json import write_json
from tests.unit.test_company_analysis import _analysis as _stored_analysis
from tests.unit.test_scenario_matcher import _candidate


def _analysis(
    *,
    bar_revision: str = "krx:005930:2026-07-29",
    price_as_of: str = "2026-07-30T00:30:00+00:00",
    price_bars_health: str = "LIVE",
) -> dict:
    """Analysis projection pinned to the candidate bar on the candidate's trading day.

    ``price_as_of`` is not before the fixture candidate PIT cutoff (2026-07-30T00:00:00Z) and lands
    on the same KST trading day, which is what approval consistency requires; the ``price_bars``
    freshness label is recorded, not gated.
    """
    return {
        "symbol": "005930",
        "market": "KR",
        "analysis_id": "analysis-1",
        "revision": "analysis-rev-1",
        "evidence_set_id": "evidence-1",
        "quick": {
            "market_snapshot": {"bar_revision": bar_revision, "price_as_of": price_as_of},
            "section_health": [["price_bars", price_bars_health]],
        },
    }


def test_noncandidate_evaluation_is_durably_rejected_without_inventing_coordinates(tmp_path):
    job = submit_scenario_evaluation(
        tmp_path,
        symbol="005930",
        actor="stock_desk",
        analysis_id="analysis-1",
        analysis_revision="analysis-rev-1",
        evidence_set_id="evidence-1",
        bar_revision="krx:005930:2026-07-29",
        requested_at="2026-07-30T01:00:00+00:00",
        request_id="evaluate-noncandidate",
    )

    result = evaluate_scenario_job(
        tmp_path,
        request_id=job.request_id,
        analysis=_analysis(),
        candidate=None,
        expires_at="2026-07-31T00:00:00+00:00",
        strategy_revision="git:test",
        completed_at="2026-07-30T01:01:00+00:00",
    )

    assert result.status is ScenarioEvaluationJobStatus.REJECTED
    assert result.match_set is None
    assert result.missing_capabilities == (
        "candidate_evidence",
        "allowed_playbooks",
        "key_levels",
    )
    assert "좌표" not in (result.detail or "")
    assert ScenarioEvaluationJobStore(tmp_path).load(job.request_id) == result


def test_explicit_request_runs_existing_matcher_for_exact_candidate_evidence(tmp_path):
    candidate = _candidate(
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
    evidence = candidate.candidate_evidence
    assert evidence is not None
    job = submit_scenario_evaluation(
        tmp_path,
        symbol="005930",
        actor="stock_desk",
        analysis_id="analysis-1",
        analysis_revision="analysis-rev-1",
        evidence_set_id="evidence-1",
        bar_revision=evidence.bar_revision,
        candidate_id=evidence.candidate_id,
        scan_run_id=evidence.scan_run_id,
        requested_at="2026-07-30T01:00:00+00:00",
        request_id="evaluate-exact-candidate",
    )

    result = evaluate_scenario_job(
        tmp_path,
        request_id=job.request_id,
        analysis=_analysis(),
        candidate=candidate,
        expires_at="2026-07-31T00:00:00+00:00",
        strategy_revision="git:test",
        completed_at="2026-07-30T01:01:00+00:00",
    )

    assert result.status is ScenarioEvaluationJobStatus.SUCCEEDED
    assert result.match_set is not None
    assert result.match_set.candidate_id == evidence.candidate_id
    assert len(result.match_set.outcomes) == 2
    assert result.missing_capabilities == ()
    assert ScenarioEvaluationJobStore(tmp_path).load(job.request_id) == result


def test_evaluation_rejects_analysis_candidate_bar_mismatch(tmp_path):
    candidate = _candidate(
        key_levels=KeyLevels(support=90.0, resistance=110.0),
        playbooks=("SWING_BREAKOUT",),
    )
    evidence = candidate.candidate_evidence
    assert evidence is not None
    job = submit_scenario_evaluation(
        tmp_path,
        symbol="005930",
        actor="stock_desk",
        analysis_id="analysis-1",
        analysis_revision="analysis-rev-1",
        evidence_set_id="evidence-1",
        bar_revision=evidence.bar_revision,
        candidate_id=evidence.candidate_id,
        scan_run_id=evidence.scan_run_id,
        requested_at="2026-07-30T01:00:00+00:00",
        request_id="evaluate-bar-mismatch",
    )

    result = evaluate_scenario_job(
        tmp_path,
        request_id=job.request_id,
        analysis=_analysis(bar_revision="different-bars"),
        candidate=replace(candidate),
        expires_at="2026-07-31T00:00:00+00:00",
        strategy_revision="git:test",
        completed_at="2026-07-30T01:01:00+00:00",
    )

    assert result.status is ScenarioEvaluationJobStatus.REJECTED
    assert result.match_set is None
    assert result.missing_capabilities == ("exact_bar_identity",)


def test_evaluation_rejects_expired_candidate_evidence(tmp_path):
    candidate = _candidate(
        key_levels=KeyLevels(support=90.0, resistance=110.0),
        playbooks=("SWING_BREAKOUT",),
    )
    evidence = candidate.candidate_evidence
    assert evidence is not None
    job = submit_scenario_evaluation(
        tmp_path,
        symbol="005930",
        actor="stock_desk",
        analysis_id="analysis-1",
        analysis_revision="analysis-rev-1",
        evidence_set_id="evidence-1",
        bar_revision=evidence.bar_revision,
        candidate_id=evidence.candidate_id,
        scan_run_id=evidence.scan_run_id,
        requested_at="2026-07-30T01:00:00+00:00",
        request_id="evaluate-expired",
    )

    result = evaluate_scenario_job(
        tmp_path,
        request_id=job.request_id,
        analysis=_analysis(),
        candidate=candidate,
        expires_at="2026-07-30T01:00:30+00:00",
        strategy_revision="git:test",
        completed_at="2026-07-30T01:01:00+00:00",
    )

    assert result.status is ScenarioEvaluationJobStatus.REJECTED
    assert result.missing_capabilities == ("unexpired_candidate_evidence",)
    assert result.match_set is None


def test_production_runner_loads_exact_analysis_and_rejects_missing_candidate_evidence(tmp_path):
    state_dir = tmp_path / "state"
    observe_dir = tmp_path / "observe"
    base_analysis = _stored_analysis()
    analysis = replace(
        base_analysis,
        evidence=replace(
            base_analysis.evidence,
            sections=tuple(
                replace(section, section="price_bars")
                if section.section == "price_supply"
                else section
                for section in base_analysis.evidence.sections
            ),
        ),
    )
    CompanyAnalysisStore(observe_dir).save(analysis)
    assert analysis.market_snapshot is not None
    job = submit_scenario_evaluation(
        state_dir,
        symbol=analysis.identity.symbol,
        actor="stock_desk",
        analysis_id=analysis.analysis_id,
        analysis_revision=analysis.revision,
        evidence_set_id=analysis.evidence.evidence_set_id,
        bar_revision=analysis.market_snapshot.bar_revision,
        requested_at="2026-07-30T01:00:00+00:00",
        request_id="evaluate-production-noncandidate",
    )

    result = run_scenario_evaluation_job(
        state_dir,
        observe_dir,
        request_id=job.request_id,
        completed_at="2026-07-30T01:01:00+00:00",
    )

    assert result.status is ScenarioEvaluationJobStatus.REJECTED
    assert result.missing_capabilities == (
        "candidate_evidence",
        "allowed_playbooks",
        "key_levels",
    )


def test_production_runner_resolves_candidate_by_pinned_id_and_runs_matcher(tmp_path):
    state_dir = tmp_path / "state"
    observe_dir = tmp_path / "observe"
    base_analysis = _stored_analysis()
    analysis = replace(
        base_analysis,
        evidence=replace(
            base_analysis.evidence,
            sections=tuple(
                replace(section, section="price_bars")
                if section.section == "price_supply"
                else section
                for section in base_analysis.evidence.sections
            ),
        ),
    )
    CompanyAnalysisStore(observe_dir).save(analysis)
    candidate = _candidate(
        key_levels=KeyLevels(
            support=90.0,
            support_zone_lo=88.0,
            support_zone_hi=92.0,
            support_zone_count=2,
            resistance=110.0,
            prior_high=120.0,
            prior_low=80.0,
        ),
        playbooks=("SWING_BREAKOUT",),
    )
    candidate_file = CandidateFile(
        schema_version=SCHEMA_VERSION,
        trading_date="2026-07-30",
        market="KR",
        scan_mode="PREMARKET",
        created_at_utc="2026-07-30T00:00:00+00:00",
        expires_at="2026-07-31T00:00:00+00:00",
        data_quality=DataQuality(status="OK", provider="fixture"),
        candidates=(candidate,),
    )
    write_json(candidates_dir(observe_dir) / "KR_PREMARKET_2026-07-30.json", candidate_file.to_dict())
    evidence = candidate.candidate_evidence
    assert evidence is not None and analysis.market_snapshot is not None
    job = submit_scenario_evaluation(
        state_dir,
        symbol=analysis.identity.symbol,
        actor="stock_desk",
        analysis_id=analysis.analysis_id,
        analysis_revision=analysis.revision,
        evidence_set_id=analysis.evidence.evidence_set_id,
        bar_revision=analysis.market_snapshot.bar_revision,
        candidate_id=evidence.candidate_id,
        scan_run_id=evidence.scan_run_id,
        requested_at="2026-07-30T01:00:00+00:00",
        request_id="evaluate-production-candidate",
    )

    result = run_scenario_evaluation_job(
        state_dir,
        observe_dir,
        request_id=job.request_id,
        completed_at="2026-07-30T01:01:00+00:00",
    )

    assert result.status is ScenarioEvaluationJobStatus.SUCCEEDED
    assert result.match_set is not None
    assert result.match_set.candidate_id == evidence.candidate_id


def test_store_pending_returns_only_unprocessed_jobs_in_request_order(tmp_path):
    first = submit_scenario_evaluation(
        tmp_path,
        symbol="005930",
        actor="stock_desk",
        analysis_id="analysis-1",
        analysis_revision="analysis-rev-1",
        evidence_set_id="evidence-1",
        bar_revision="bars-1",
        requested_at="2026-07-30T01:00:00+00:00",
        request_id="evaluate-first",
    )
    second = submit_scenario_evaluation(
        tmp_path,
        symbol="000660",
        actor="stock_desk",
        analysis_id="analysis-2",
        analysis_revision="analysis-rev-2",
        evidence_set_id="evidence-2",
        bar_revision="bars-2",
        requested_at="2026-07-30T01:01:00+00:00",
        request_id="evaluate-second",
    )
    evaluate_scenario_job(
        tmp_path,
        request_id=first.request_id,
        analysis={
            "symbol": "005930", "market": "KR", "analysis_id": "analysis-1",
            "revision": "analysis-rev-1", "evidence_set_id": "evidence-1",
            "quick": {
                "market_snapshot": {"bar_revision": "bars-1"},
                "section_health": [["price_bars", "LIVE"]],
            },
        },
        candidate=None,
        expires_at="2026-07-30T01:02:00+00:00",
        strategy_revision="git:test",
        completed_at="2026-07-30T01:02:00+00:00",
    )

    assert ScenarioEvaluationJobStore(tmp_path).pending() == (second,)


def test_store_catalog_isolates_corrupt_sibling_without_erasing_healthy_job(tmp_path):
    healthy = submit_scenario_evaluation(
        tmp_path,
        symbol="005930",
        actor="stock_desk",
        analysis_id="analysis-1",
        analysis_revision="analysis-rev-1",
        evidence_set_id="evidence-1",
        bar_revision="bars-1",
        requested_at="2026-07-30T01:00:00+00:00",
        request_id="evaluate-healthy",
    )
    corrupt_path = scenario_evaluation_job_path(tmp_path, "evaluate-corrupt")
    corrupt_path.parent.mkdir(parents=True, exist_ok=True)
    corrupt_path.write_text("{not-json", encoding="utf-8")

    catalog = ScenarioEvaluationJobStore(tmp_path).load_all()

    assert catalog.jobs == (healthy,)
    assert len(catalog.errors) == 1
    assert catalog.errors[0][0] == "evaluate-corrupt.json"
    assert "unreadable" in catalog.errors[0][1]
