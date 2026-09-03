from __future__ import annotations

from dataclasses import replace

from trade.application import prepare_shadow_evaluations as preparer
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
from trade.shared.contracts.company_analysis import SupplySnapshot
from trade.shared.contracts.instrument_evidence import EvidenceHealth
from trade.shared.paths import candidates_dir
from trade.shared.utils.atomic_json import write_json

from tests.unit.test_company_analysis import _analysis as _stored_analysis
from tests.unit.test_scenario_matcher import _candidate


def _analysis(*, price_bars_health=None, price_as_of: str | None = None, revision=None):
    """Stored analysis whose price evidence is pinned to the fixture candidate bar revision.

    ``price_bars_health`` lets a test carry the STALE freshness label that a real asynchronous
    analysis worker always produces; it must not change whether the row is approvable.
    """
    base = _stored_analysis()
    sections = tuple(
        replace(
            section,
            section="price_bars",
            health=price_bars_health or section.health,
        )
        if section.section == "price_supply"
        else section
        for section in base.evidence.sections
    )
    snapshot = base.market_snapshot
    if price_as_of is not None:
        snapshot = replace(snapshot, price_as_of=price_as_of)
    return replace(
        base,
        evidence=replace(base.evidence, sections=sections),
        market_snapshot=snapshot,
        revision=revision or base.revision,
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
    """A LIVE-labelled analysis on a different bar revision stays rejected."""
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

    assert report.reason_counts["analysis_inexact_bar_revision_mismatch"] == 1
    assert report.reason_samples["analysis_inexact_bar_revision_mismatch"] == [
        "005930: analysis bar revision does not match candidate bar revision (price_bars=LIVE)"
    ]
    assert report.analysis_jobs_submitted == 1
    assert report.evaluation_jobs_submitted == report.nominations_created == 0


def test_stale_labelled_candidate_pinned_analysis_produces_the_evaluation_row(tmp_path) -> None:
    """Regression: the bar-matched but STALE-labelled analysis is the *normal* worker output.

    ``scripts/analyze_stock.py`` stamps the candidate-pinned market section STALE whenever the
    worker runs more than ``MARK_STALE_AFTER_SECONDS`` after the scan cutoff, which is every
    asynchronous run.  While LIVE was an approval gate this case could never produce a nomination,
    so ``data/state/scenario_evaluations/`` stayed empty and every approval row was excluded.
    """
    state_dir, observe_dir = tmp_path / "state", tmp_path / "observe"
    CompanyAnalysisStore(observe_dir).save(_analysis(price_bars_health=EvidenceHealth.STALE))
    _write_candidate(observe_dir, _two_playbook_candidate())

    report = prepare_shadow_evaluations(
        state_dir, observe_dir, completed_at="2026-07-30T01:00:00+00:00"
    )

    assert report.evaluation_jobs_succeeded == 1
    assert report.nominations_created == 2
    assert report.reason_counts == {}
    requests = ScenarioEvaluationStore(state_dir).load_all().requests
    assert {request.analysis_price_bars_health for request in requests} == {"STALE"}


def test_analysis_from_another_trading_day_is_rejected_even_on_the_same_bar(tmp_path) -> None:
    state_dir, observe_dir = tmp_path / "state", tmp_path / "observe"
    CompanyAnalysisStore(observe_dir).save(
        _analysis(price_as_of="2026-07-31T00:00:00+00:00")
    )
    _write_candidate(observe_dir, _two_playbook_candidate())

    report = prepare_shadow_evaluations(
        state_dir, observe_dir, completed_at="2026-07-30T01:00:00+00:00"
    )

    assert report.reason_counts["analysis_inexact_price_as_of_other_trading_day"] == 1
    assert report.nominations_created == 0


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
    # The newer scan cutoff needs an analysis that is not older than it; the worker re-runs the
    # pinned analysis for the new candidate id.
    CompanyAnalysisStore(observe_dir).save(_analysis(price_as_of="2026-07-30T02:00:00+00:00"))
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


def test_every_submit_failure_stays_retryable_and_keeps_the_exception_detail(
    tmp_path, monkeypatch,
) -> None:
    """Regression: a pass where every submit failed used to report zero retryable work.

    ``retryable_candidates == 0`` is the runner's "this closure is finished" signal
    (:class:`trade.infra.runner._PremarketPlanPublisher`), and the submit-failure branch never
    incremented it - so 174 consecutive failures read as completion and the retry loop exited
    before the late analyses arrived.  The bare counter also lost the exception, leaving no way to
    tell a disk error from a contract conflict.
    """
    state_dir, observe_dir = tmp_path / "state", tmp_path / "observe"
    _write_candidate(observe_dir, _two_playbook_candidate())

    def _boom(*_args, **_kwargs):
        raise OSError("analysis job store is unwritable")

    monkeypatch.setattr(preparer, "submit_analyze_symbol", _boom)
    report = prepare_shadow_evaluations(
        state_dir, observe_dir, completed_at="2026-07-30T01:00:00+00:00"
    )

    assert report.candidates_considered == 1
    assert report.retryable_candidates == 1
    assert report.analysis_jobs_submitted == 0
    assert report.reason_counts["analysis_job_submit_failed"] == 1
    assert report.reason_samples["analysis_job_submit_failed"] == [
        "OSError: analysis job store is unwritable"
    ]
    assert report.to_dict()["reason_samples"]["analysis_job_submit_failed"]


def test_resubmitting_an_already_succeeded_pinned_job_is_not_an_error(tmp_path) -> None:
    """The deterministic analysis job id is a *request* id; re-resolving it must not raise.

    Whole-record equality made every later pass raise ``request_id already exists with different
    payload`` once the worker finished the job, which is what produced the observed
    ``analysis_job_submit_failed`` for the full candidate set.
    """
    state_dir, observe_dir = tmp_path / "state", tmp_path / "observe"
    _write_candidate(observe_dir, _two_playbook_candidate())
    prepare_shadow_evaluations(
        state_dir, observe_dir, completed_at="2026-07-30T01:00:00+00:00"
    )
    store = AnalyzeSymbolJobStore(state_dir)
    request_id = store.pending()[0].request_id
    store.start(request_id, started_at="2026-07-30T01:00:30+00:00")
    store.succeed(
        request_id,
        completed_at="2026-07-30T01:02:00+00:00",
        analysis_id="analysis-005930-1",
        analysis_revision="company_analysis.v1:git:other",
        evidence_set_id="ev-other",
        surface_snapshot="surface-1",
    )
    # The stored analysis is for a different revision than the finished job produced.
    CompanyAnalysisStore(observe_dir).save(_analysis(price_as_of="2026-07-29T00:00:00+00:00"))

    report = prepare_shadow_evaluations(
        state_dir, observe_dir, completed_at="2026-07-30T01:03:00+00:00"
    )

    assert report.reason_counts.get("analysis_job_submit_failed") is None
    assert report.reason_counts["exact_analysis_job_succeeded_but_superseded"] == 1
    assert report.retryable_candidates == 0
    assert store.load(request_id).status.value == "SUCCEEDED"


def test_expired_candidate_files_are_counted_once_per_file_not_per_candidate(tmp_path) -> None:
    """Expiry stays visible without being multiplied by every row an old file happens to hold."""
    state_dir, observe_dir = tmp_path / "state", tmp_path / "observe"
    _write_candidate(observe_dir, _two_playbook_candidate(), name="KR_PREMARKET_old.json")

    report = prepare_shadow_evaluations(
        state_dir, observe_dir, completed_at="2026-08-01T01:00:00+00:00"
    )

    assert report.reason_counts["candidate_files_expired"] == 1
    assert report.reason_samples["candidate_files_expired"] == ["KR_PREMARKET_old.json"]
    assert report.candidates_considered == 0


def test_candidate_supply_snapshot_is_typed_into_the_analysis_pin(tmp_path) -> None:
    """Regression: every real KR candidate carries a supply snapshot, and it broke submission.

    ``CandidateEvidence`` stores the snapshot as the mapping it was written as while
    ``CandidateAnalysisPin`` holds the typed record, so handing the mapping straight over raised
    ``supply_snapshot must be SupplySnapshot`` for every candidate that had one - no pinned
    analysis job was ever created, which is why the analyses this loop needs never existed.
    """
    state_dir, observe_dir = tmp_path / "state", tmp_path / "observe"
    candidate = _two_playbook_candidate()
    candidate = replace(
        candidate,
        candidate_evidence=replace(
            candidate.candidate_evidence,
            supply_snapshot={
                "data_date": "2026-07-29",
                "observed_at": "2026-07-30T00:00:00+00:00",
                "source_unit": "KIS_TR_PBMN",
                "source_revision": "candidate_supply_fixture",
                "foreign_net_buy": -2683.0,
                "institution_net_buy": 7.0,
            },
        ),
    )
    _write_candidate(observe_dir, candidate)

    report = prepare_shadow_evaluations(
        state_dir, observe_dir, completed_at="2026-07-30T01:00:00+00:00"
    )

    assert report.reason_counts.get("analysis_job_submit_failed") is None
    assert report.analysis_jobs_submitted == 1
    job = AnalyzeSymbolJobStore(state_dir).pending()[0]
    assert isinstance(job.candidate_pin.supply_snapshot, SupplySnapshot)
    assert job.candidate_pin.supply_snapshot.foreign_net_buy == -2683.0
