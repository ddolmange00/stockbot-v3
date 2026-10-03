from __future__ import annotations

import hashlib
import json
from dataclasses import replace
from datetime import UTC, datetime, timedelta

import pytest

from stockbot.analysis import prepare_shadow_evaluations as preparer
from stockbot.analysis.analyze_symbol_jobs import AnalyzeSymbolJobStore
from stockbot.analysis.build_chart_series import build_chart_series
from stockbot.analysis.build_company_analysis import content_analysis_id
from stockbot.analysis.chart_series_store import ChartSeriesStore
from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
from stockbot.analysis.daily_analysis_basis import completed_daily_series
from stockbot.analysis.evaluate_scenarios_jobs import (
    ScenarioEvaluationJobStatus,
    ScenarioEvaluationJobStore,
    build_analysis_evaluation_document,
    evaluate_scenario_job,
    submit_scenario_evaluation,
)
from stockbot.analysis.nominate_candidate import EvaluationRequestState, ScenarioEvaluationStore
from stockbot.analysis.prepare_shadow_evaluations import prepare_shadow_evaluations
from stockbot.app.runtime.shadow_approval import (
    _comparison_universe,
    deactivate_shadow_manifest,
    publish_approved_shadow_manifest,
)
from stockbot.scenario.scenario_intake import scenarios_from_candidates
from stockbot.scenario.scenario_matcher import build_scenario_match_set
from stockbot.scenario.scenario_queue import ScenarioQueueStore
from stockbot.shared.analysis_lake import AnalysisLakeUnavailable
from stockbot.shared.contracts.candidate_schema import (
    SCHEMA_VERSION,
    CandidateFile,
    DataQuality,
    KeyLevels,
)
from stockbot.shared.contracts.company_analysis import (
    CandidateAnalysisSource,
    MarketSnapshot,
    SupplySnapshot,
)
from stockbot.shared.contracts.daily_bar import DailyBar
from stockbot.shared.contracts.instrument_evidence import EvidenceHealth
from stockbot.shared.paths import candidates_dir, scenario_queue_path
from stockbot.shared.utils.atomic_json import write_json
from tests.unit.test_company_analysis import _analysis as _stored_analysis
from tests.unit.test_scenario_matcher import _candidate


def _analysis(
    *,
    price_bars_health=None,
    price_as_of: str | None = None,
    revision=None,
    bar_revision: str | None = None,
):
    """Stored analysis whose price evidence is pinned to the fixture candidate bar revision.

    ``price_bars_health`` lets a test carry the STALE freshness label that a real asynchronous
    analysis worker always produces; it must not change whether the row is approvable.
    ``bar_revision`` re-pins the price section *and* the market snapshot together, which is how a
    real worker output looks when it ran against another scan's revision of the same bars.
    """
    base = _stored_analysis()
    sections = tuple(
        replace(
            section,
            section="price_bars",
            health=price_bars_health or section.health,
            revision=bar_revision or section.revision,
        )
        if section.section == "price_supply"
        else section
        for section in base.evidence.sections
    )
    snapshot = base.market_snapshot
    if price_as_of is not None:
        snapshot = replace(snapshot, price_as_of=price_as_of)
    if bar_revision is not None:
        snapshot = replace(snapshot, bar_revision=bar_revision)
    return _content_addressed(replace(
        base,
        evidence=replace(base.evidence, sections=sections),
        market_snapshot=snapshot,
        revision=revision or base.revision,
    ))


NOW = datetime(2026, 7, 30, 1, 0, tzinfo=UTC)
FILE_EXPIRES_AT = "2026-07-31T00:00:00+00:00"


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
        expires_at=FILE_EXPIRES_AT,
        data_quality=DataQuality(status="OK", provider="fixture"),
        candidates=(candidate,),
    )
    write_json(candidates_dir(observe_dir) / name, candidate_file.to_dict())


def _scanned(candidate):
    """Embed the scanner's exact match set, exactly as ``candidate_writer`` persists it.

    Every live KR candidate carries this set (verified on ``data/observe/candidates/``), and it is
    the identity the scenario queue anchors, so a fixture without it cannot exercise the join.
    """
    return replace(
        candidate,
        scenario_match_set=build_scenario_match_set(
            candidate, expires_at=FILE_EXPIRES_AT, strategy_revision="git:test",
        ),
        expires_at=FILE_EXPIRES_AT,
    )


def _enqueue(state_dir, candidate, *, now=NOW) -> ScenarioQueueStore:
    """Load one scan run into the scenario queue through the real intake path."""
    store = ScenarioQueueStore(scenario_queue_path(state_dir))
    for record in scenarios_from_candidates([candidate]):
        store.enqueue(record, now=now)
    return store


def _rerun(candidate, run_id: str, *, pit_cutoff: str | None = None):
    """The same symbol re-scanned under a new ``run_id`` (a new candidate/scenario identity)."""
    evidence = replace(
        candidate.candidate_evidence,
        candidate_id=f"{run_id}:{candidate.symbol}",
        scan_run_id=run_id,
        pit_cutoff=pit_cutoff or candidate.candidate_evidence.pit_cutoff,
    )
    return _scanned(replace(candidate, candidate_evidence=evidence, scenario_match_set=None))


def _two_playbook_candidate():
    return _scanned(
        _candidate(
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
    )


def _one_playbook_candidate():
    return _scanned(
        _candidate(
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
    )


def test_queue_anchored_universe_survives_the_candidate_file_overwrite(tmp_path) -> None:
    """Closed loop: two scan runs -> queue anchors run 1 -> approval join must still be eligible.

    ``run_id`` is a fresh uuid per scan (``trade.shared.utils.provenance.new_run_id``) and every
    scenario id is derived from ``candidate_id = <run_id>:<symbol>``, while the durable candidate
    file for a (market, scan_mode, date) is rewritten in place.  Sourcing the evaluation universe
    from those files therefore produced rows for whichever run happened to be on disk, never for
    the run the queue was anchored to - the join key intersection was empty by construction.
    """
    state_dir, observe_dir = tmp_path / "state", tmp_path / "observe"
    CompanyAnalysisStore(observe_dir).save(_analysis())
    first = _two_playbook_candidate()
    _write_candidate(observe_dir, first)
    queue = _enqueue(state_dir, first)
    # The next scan overwrites the same durable file: run-1 rows no longer exist on disk.
    _write_candidate(observe_dir, _rerun(first, "scan-2"), created_at="2026-07-30T00:30:00+00:00")

    report = prepare_shadow_evaluations(state_dir, observe_dir, completed_at=NOW.isoformat())

    records = queue.records_watching()
    queued = {record.scenario_id for record in records}
    requests = ScenarioEvaluationStore(state_dir).load_all().requests
    assert len(queued) == 2
    assert report.nominations_created == 2
    assert {request.scenario_id for request in requests} == queued
    rows, _expiries, excluded = _comparison_universe(records, requests, now_utc=NOW)
    assert excluded == {}
    assert {row["scenario_id"] for row in rows} == queued
    # 큐가 앵커한 run 이 곧 승인 모수다 — 발행하면 그 두 시나리오가 그대로 운영 선택이 된다.
    manifest = publish_approved_shadow_manifest(state_dir=state_dir, now=NOW)
    assert manifest["active"] is True
    assert manifest["selection_source"] == "DETERMINISTIC_RULE"
    assert {row["scenario_id"] for row in manifest["scenarios"]} == queued
    # 반대로 발행 실패 취소는 승인을 남기지 않는다(구 fallback 발행 계약은 폐기).
    revoked = deactivate_shadow_manifest(
        state_dir, now=NOW, reason="OSError: evaluation store unreadable",
    )
    assert revoked["active"] is False and revoked["scenarios"] == []


def test_queue_anchored_rows_are_created_in_the_state_the_queue_is_actually_in(tmp_path) -> None:
    """A row for a tracked scenario is WATCHING (or READY once triggered), never REQUESTED.

    The approval join only accepts WATCHING/READY.  Creating queue-anchored rows as REQUESTED made
    every freshly published manifest exclude them with ``EVALUATION_STATE_INELIGIBLE`` until some
    queue transition happened to fire - which for a record sitting in ``WATCH`` never happened.
    """
    state_dir, observe_dir = tmp_path / "state", tmp_path / "observe"
    CompanyAnalysisStore(observe_dir).save(_analysis())
    queue = _enqueue(state_dir, _two_playbook_candidate())
    triggered = queue.records_watching()[0]
    queue.mark_triggered(triggered.scenario_id, at=NOW.isoformat())

    prepare_shadow_evaluations(state_dir, observe_dir, completed_at=NOW.isoformat())

    requests = ScenarioEvaluationStore(state_dir).load_all().requests
    states = {request.scenario_id: request.state for request in requests}
    assert states[triggered.scenario_id] is EvaluationRequestState.READY
    assert set(states.values()) == {
        EvaluationRequestState.READY,
        EvaluationRequestState.WATCHING,
    }


def test_preparation_closes_queue_analysis_evaluation_nomination_loop_idempotently(
    tmp_path,
) -> None:
    state_dir, observe_dir = tmp_path / "state", tmp_path / "observe"
    CompanyAnalysisStore(observe_dir).save(_analysis())
    _enqueue(state_dir, _two_playbook_candidate())

    first = prepare_shadow_evaluations(
        state_dir, observe_dir, completed_at="2026-07-30T01:00:00+00:00"
    )
    second = prepare_shadow_evaluations(
        state_dir, observe_dir, completed_at="2026-07-30T01:00:00+00:00"
    )

    assert first.queue_records_read == first.candidates_considered == 2
    assert first.evaluation_jobs_submitted == first.evaluation_jobs_succeeded == 2
    assert first.nominations_created == 2 and first.reason_counts == {}
    assert second.evaluation_jobs_submitted == 0
    assert second.nominations_created == 0 and second.nominations_reused == 2
    requests = ScenarioEvaluationStore(state_dir).load_all().requests
    assert len(requests) == 2
    assert {request.state for request in requests} == {EvaluationRequestState.WATCHING}


def test_missing_analysis_submits_exact_candidate_pinned_analysis_job(tmp_path) -> None:
    state_dir, observe_dir = tmp_path / "state", tmp_path / "observe"
    candidate = _one_playbook_candidate()
    _enqueue(state_dir, candidate)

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
    _enqueue(state_dir, _two_playbook_candidate())

    pending = prepare_shadow_evaluations(
        state_dir, observe_dir, completed_at="2026-07-30T01:00:00+00:00"
    )
    CompanyAnalysisStore(observe_dir).save(_analysis())
    completed = prepare_shadow_evaluations(
        state_dir, observe_dir, completed_at="2026-07-30T01:01:00+00:00"
    )

    # One deterministic analysis request covers the symbol; both queued scenarios stay retryable
    # until it lands, and neither is silently dropped.
    assert pending.retryable_candidates == 2
    assert pending.analysis_jobs_submitted == 1
    assert completed.retryable_candidates == 0
    assert completed.nominations_created == 2


def test_analysis_bar_mismatch_never_reaches_scenario_evaluation(tmp_path) -> None:
    """A LIVE-labelled analysis on a different bar revision stays rejected."""
    state_dir, observe_dir = tmp_path / "state", tmp_path / "observe"
    CompanyAnalysisStore(observe_dir).save(_analysis())
    candidate = _one_playbook_candidate()
    candidate = _scanned(
        replace(
            candidate,
            scenario_match_set=None,
            candidate_evidence=replace(
                candidate.candidate_evidence, bar_revision="bars-new",
            ),
        )
    )
    _enqueue(state_dir, candidate)

    report = prepare_shadow_evaluations(
        state_dir, observe_dir, completed_at="2026-07-30T01:00:00+00:00"
    )

    assert report.reason_counts["analysis_inexact_bar_revision_mismatch"] == 1
    # ``bars=UNRESOLVED``: 이 fixture 의 revision 은 chart 저장소에 없는 문자열이라 별칭 해소가
    # 불가하다 — 판정 불가를 "같다"로 강등하지 않고 사유에 그대로 남긴다.
    assert report.reason_samples["analysis_inexact_bar_revision_mismatch"] == [
        "005930: analysis bar revision does not match candidate bar revision "
        "(bars=UNRESOLVED, price_bars=LIVE)"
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
    _enqueue(state_dir, _two_playbook_candidate())

    report = prepare_shadow_evaluations(
        state_dir, observe_dir, completed_at="2026-07-30T01:00:00+00:00"
    )

    assert report.evaluation_jobs_succeeded == 2
    assert report.nominations_created == 2
    assert report.reason_counts == {}
    requests = ScenarioEvaluationStore(state_dir).load_all().requests
    assert {request.analysis_price_bars_health for request in requests} == {"STALE"}


def test_analysis_from_another_trading_day_is_rejected_even_on_the_same_bar(tmp_path) -> None:
    state_dir, observe_dir = tmp_path / "state", tmp_path / "observe"
    CompanyAnalysisStore(observe_dir).save(
        _analysis(price_as_of="2026-07-31T00:00:00+00:00")
    )
    _enqueue(state_dir, _one_playbook_candidate())

    report = prepare_shadow_evaluations(
        state_dir, observe_dir, completed_at="2026-07-30T01:00:00+00:00"
    )

    assert report.reason_counts["analysis_inexact_price_as_of_other_trading_day"] == 1
    assert report.nominations_created == 0


def test_newer_queue_revision_invalidates_only_old_automatic_nominations(tmp_path) -> None:
    """Re-intake replaces the queue record identity; the row it superseded must be INVALIDATED."""
    state_dir, observe_dir = tmp_path / "state", tmp_path / "observe"
    CompanyAnalysisStore(observe_dir).save(_analysis())
    first_candidate = _two_playbook_candidate()
    _enqueue(state_dir, first_candidate)
    prepare_shadow_evaluations(
        state_dir, observe_dir, completed_at="2026-07-30T01:00:00+00:00"
    )

    second_candidate = _rerun(
        first_candidate, "scan-2", pit_cutoff="2026-07-30T02:00:00+00:00"
    )
    # The newer scan cutoff needs an analysis that is not older than it; the worker re-runs the
    # pinned analysis for the new candidate id.
    CompanyAnalysisStore(observe_dir).save(_analysis(price_as_of="2026-07-30T02:00:00+00:00"))
    queue = _enqueue(
        state_dir, second_candidate, now=datetime(2026, 7, 30, 2, 30, tzinfo=UTC),
    )

    report = prepare_shadow_evaluations(
        state_dir, observe_dir, completed_at="2026-07-30T03:00:00+00:00"
    )

    requests = ScenarioEvaluationStore(state_dir).load_all().requests
    old = [request for request in requests if request.candidate_id == "scan-1:005930"]
    new = [request for request in requests if request.candidate_id == "scan-2:005930"]
    assert {
        record.candidate_view.candidate_evidence.candidate_id
        for record in queue.records_watching()
    } == {"scan-2:005930"}
    assert report.previous_nominations_invalidated == 2
    assert {request.state for request in old} == {EvaluationRequestState.INVALIDATED}
    assert len(new) == 2 and {request.state for request in new} == {
        EvaluationRequestState.WATCHING
    }


def test_sibling_scenarios_of_one_symbol_from_different_runs_both_survive(tmp_path) -> None:
    """심볼 단위 일괄 무효화는 큐가 심볼당 여러 시나리오를 들 수 있는 순간 살아있는 형제를 죽인다.

    구 규칙(모수 = 심볼당 후보 1건)에서는 옳았으나, 큐 앵커 모수에서는 다른 스캔 런에서 온 형제
    레코드가 공존한다 — 두 번째 nomination 이 첫 번째를 superseded 로 지우면 안 된다.
    """
    state_dir, observe_dir = tmp_path / "state", tmp_path / "observe"
    CompanyAnalysisStore(observe_dir).save(_analysis())
    breakout = _one_playbook_candidate()
    pullback = _scanned(
        replace(
            _candidate(
                key_levels=KeyLevels(
                    support=90.0,
                    support_zone_lo=88.0,
                    support_zone_hi=92.0,
                    support_zone_count=2,
                    resistance=110.0,
                    prior_high=120.0,
                    prior_low=80.0,
                ),
                playbooks=("SWING_PULLBACK_BUY",),
            ),
            candidate_evidence=replace(
                breakout.candidate_evidence,
                candidate_id="scan-2:005930",
                scan_run_id="scan-2",
            ),
        )
    )
    queue = _enqueue(state_dir, breakout)
    _enqueue(state_dir, pullback)

    report = prepare_shadow_evaluations(state_dir, observe_dir, completed_at=NOW.isoformat())

    requests = ScenarioEvaluationStore(state_dir).load_all().requests
    assert report.nominations_created == 2
    assert report.previous_nominations_invalidated == 0
    assert {request.candidate_id for request in requests} == {"scan-1:005930", "scan-2:005930"}
    assert {request.state for request in requests} == {EvaluationRequestState.WATCHING}
    rows, _expiries, excluded = _comparison_universe(
        queue.records_watching(), requests, now_utc=NOW,
    )
    assert len(rows) == 2 and excluded == {}


def test_a_new_analysis_revision_leaves_exactly_one_row_per_scenario(tmp_path) -> None:
    """한 scenario_id 에 행이 둘이면 승인 join 은 그 시나리오를 통째로 제외한다(정확히 1건 요구)."""
    state_dir, observe_dir = tmp_path / "state", tmp_path / "observe"
    CompanyAnalysisStore(observe_dir).save(_analysis())
    queue = _enqueue(state_dir, _one_playbook_candidate())
    first = prepare_shadow_evaluations(state_dir, observe_dir, completed_at=NOW.isoformat())

    # Another revision is another content, so another content address (the store keys on it).
    CompanyAnalysisStore(observe_dir).save(_analysis(revision="company_analysis.v1:git:next"))
    second = prepare_shadow_evaluations(
        state_dir, observe_dir, completed_at="2026-07-30T01:05:00+00:00"
    )

    requests = ScenarioEvaluationStore(state_dir).load_all().requests
    active = [
        request
        for request in requests
        if request.state is not EvaluationRequestState.INVALIDATED
    ]
    assert first.nominations_created == second.nominations_created == 1
    assert second.previous_nominations_invalidated == 1
    assert len(requests) == 2 and len(active) == 1
    assert active[0].analysis_revision == "company_analysis.v1:git:next"
    rows, _expiries, excluded = _comparison_universe(
        queue.records_watching(), active, now_utc=NOW,
    )
    assert rows == [] and excluded == {"EVALUATION_NOT_AVAILABLE": 1}
    rows, _expiries, excluded = _comparison_universe(
        queue.records_watching(), active, now_utc=NOW + timedelta(minutes=5),
    )
    assert len(rows) == 1 and excluded == {}


@pytest.mark.parametrize("changed", ["content", "evidence"])
def test_same_generator_revision_with_new_content_gets_an_independent_pinned_evaluation(tmp_path, changed):
    state, observe = tmp_path / "state", tmp_path / "observe"
    store = CompanyAnalysisStore(observe)
    parent = _content_addressed(_analysis())
    store.save(parent)
    _enqueue(state, _one_playbook_candidate())
    first = prepare_shadow_evaluations(state, observe, completed_at=NOW.isoformat())
    old_row = ScenarioEvaluationStore(state).load_all().requests[0]
    old_job = ScenarioEvaluationJobStore(state).load_all().jobs[0]
    old_text = store.load_text("KR", "005930", analysis_id=parent.analysis_id)
    child = _content_addressed(replace(parent, **({
        "identity": replace(parent.identity, name="same-input revised description"),
    } if changed == "content" else {
        "evidence": replace(parent.evidence, evidence_set_id="revised-evidence-manifest"),
    })))
    assert child.revision == parent.revision and child.analysis_id != parent.analysis_id
    store.save(child)
    assert store.load("KR", "005930") == child
    at = NOW + timedelta(minutes=2)
    second = prepare_shadow_evaluations(state, observe, completed_at=at.isoformat())
    assert "scenario_evaluation_failed" not in second.reason_counts
    assert first.nominations_created == second.nominations_created == 1
    assert second.evaluation_jobs_submitted == second.evaluation_jobs_succeeded == 1
    rows = ScenarioEvaluationStore(state).load_all().requests
    active = [row for row in rows if row.state is EvaluationRequestState.WATCHING]
    assert len(rows) == 2 and len(active) == 1
    assert active[0].analysis_id == child.analysis_id
    assert active[0].evidence_set_id == child.evidence.evidence_set_id
    assert active[0].request_id != old_row.request_id
    retired = next(row for row in rows if row.request_id == old_row.request_id)
    assert retired.state is EvaluationRequestState.INVALIDATED
    assert retired.pinned_analysis == old_row.pinned_analysis
    assert retired.timeline[:-1] == old_row.timeline
    assert ScenarioEvaluationJobStore(state).load(old_job.request_id) == old_job
    assert store.load_text("KR", "005930", analysis_id=parent.analysis_id) == old_text
    manifest = publish_approved_shadow_manifest(state_dir=state, now=at)
    assert manifest["active"] and manifest["scenarios"][0]["analysis_id"] == child.analysis_id
    again = prepare_shadow_evaluations(state, observe, completed_at=(at + timedelta(minutes=1)).isoformat())
    assert again.evaluation_jobs_submitted == again.nominations_created == 0
    assert again.nominations_reused == 1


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
    _enqueue(state_dir, _one_playbook_candidate())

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


def _content_addressed(analysis):
    body = {key: value for key, value in analysis.to_dict().items()
            if key not in {"analysis_id", "schema_version"}}
    return replace(analysis, analysis_id=content_analysis_id(body))


def test_current_body_changed_under_the_same_content_address_is_not_evaluated(tmp_path, monkeypatch):
    state, observe = tmp_path / "state", tmp_path / "observe"
    parent = _analysis()
    store = CompanyAnalysisStore(observe)
    store.save(parent)
    retained = store.load_text("KR", "005930")
    _enqueue(state, _one_playbook_candidate())
    original_load = CompanyAnalysisStore.load

    def poisoned_load(self, market, symbol, *, analysis_id=None):
        result = original_load(self, market, symbol, analysis_id=analysis_id)
        return replace(result, identity=replace(result.identity, name="unhashed replacement"))

    monkeypatch.setattr(CompanyAnalysisStore, "load", poisoned_load)
    report = prepare_shadow_evaluations(state, observe, completed_at=NOW.isoformat())
    assert report.reason_counts["analysis_inexact_analysis_content_id_mismatch"] == 1
    assert report.evaluation_jobs_submitted == report.nominations_created == 0
    assert ScenarioEvaluationStore(state).load_all().requests == ()
    assert store.load_text("KR", "005930") == retained


@pytest.mark.parametrize("terminal", [EvaluationRequestState.REJECTED,
    EvaluationRequestState.ENTERED, EvaluationRequestState.EXPIRED, EvaluationRequestState.INVALIDATED])
@pytest.mark.parametrize("changed", ["content", "generator"])
def test_content_or_generator_change_does_not_reopen_a_concluded_origin(tmp_path, terminal, changed):
    state, observe = tmp_path / "state", tmp_path / "observe"
    parent = _analysis()
    store = CompanyAnalysisStore(observe)
    store.save(parent)
    _enqueue(state, _one_playbook_candidate())
    prepare_shadow_evaluations(state, observe, completed_at=NOW.isoformat())
    nominations = ScenarioEvaluationStore(state)
    row = nominations.load_all().requests[0]
    at = NOW + timedelta(seconds=30)
    if terminal is EvaluationRequestState.ENTERED:
        nominations.transition(row.request_id, EvaluationRequestState.READY,
            at=at.isoformat(), reason="entry confirmed", evidence_revision=row.scenario_revision)
    # The supersession text cannot make another terminal state reopen either.
    reason = "user cancelled" if terminal is EvaluationRequestState.INVALIDATED else preparer._SUPERSESSION_REASON
    ended = nominations.transition(row.request_id, terminal, at=at.isoformat(),
        reason=reason, evidence_revision=row.scenario_revision)
    jobs = ScenarioEvaluationJobStore(state).load_all().jobs
    child = _content_addressed(replace(parent, **({
        "identity": replace(parent.identity, name="revised description"),
    } if changed == "content" else {"revision": "company_analysis.v1:git:next"})))
    store.save(child)
    report = prepare_shadow_evaluations(state, observe,
        completed_at=(NOW + timedelta(minutes=1)).isoformat())
    assert report.reason_counts["nomination_row_is_terminal"] == 1
    assert report.nominations_created == report.evaluation_jobs_submitted == 0
    assert nominations.load_all().requests == (ended,)
    assert ScenarioEvaluationJobStore(state).load_all().jobs == jobs
    manifest = publish_approved_shadow_manifest(state_dir=state, now=NOW + timedelta(minutes=1))
    assert not manifest["active"]


def test_failed_replacement_create_preserves_old_active_judgment_then_retries(tmp_path, monkeypatch):
    state, observe = tmp_path / "state", tmp_path / "observe"
    parent = _analysis()
    store = CompanyAnalysisStore(observe)
    store.save(parent)
    _enqueue(state, _one_playbook_candidate())
    prepare_shadow_evaluations(state, observe, completed_at=NOW.isoformat())
    nominations = ScenarioEvaluationStore(state)
    old = nominations.load_all().requests[0]
    child = _content_addressed(replace(parent, identity=replace(parent.identity, name="new evidence")))
    store.save(child)
    with monkeypatch.context() as patch:
        def fail_create(*_args, **_kwargs):
            raise OSError("replacement write unavailable")
        patch.setattr(preparer, "nominate_candidate", fail_create)
        failed = prepare_shadow_evaluations(state, observe,
            completed_at=(NOW + timedelta(minutes=1)).isoformat())
    assert failed.reason_counts["nomination_failed"] == 1
    assert failed.previous_nominations_invalidated == failed.nominations_created == 0
    assert nominations.load_all().requests == (old,)
    recovered = prepare_shadow_evaluations(state, observe,
        completed_at=(NOW + timedelta(minutes=2)).isoformat())
    assert recovered.nominations_created == recovered.previous_nominations_invalidated == 1
    rows = nominations.load_all().requests
    assert len(rows) == 2 and sum(row.state is EvaluationRequestState.WATCHING for row in rows) == 1
    assert publish_approved_shadow_manifest(state_dir=state, now=NOW + timedelta(minutes=2))["active"]


def test_corrupt_decision_history_cannot_be_treated_as_no_previous_decision(tmp_path):
    from stockbot.shared.paths import scenario_evaluations_dir

    state, observe = tmp_path / "state", tmp_path / "observe"
    CompanyAnalysisStore(observe).save(_analysis())
    _enqueue(state, _one_playbook_candidate())
    path = scenario_evaluations_dir(state) / "corrupt-request.json"
    write_json(path, {"schema_version": "invalid", "request_id": "corrupt-request"})
    original = path.read_bytes()
    report = prepare_shadow_evaluations(state, observe, completed_at=NOW.isoformat())
    assert report.reason_counts["nomination_history_unreadable"] == 1
    assert report.evaluation_jobs_submitted == report.nominations_created == 0
    assert path.read_bytes() == original


def test_resubmitting_an_already_succeeded_pinned_job_is_not_an_error(tmp_path) -> None:
    """The deterministic analysis job id is a *request* id; re-resolving it must not raise.

    Whole-record equality made every later pass raise ``request_id already exists with different
    payload`` once the worker finished the job, which is what produced the observed
    ``analysis_job_submit_failed`` for the full candidate set.
    """
    state_dir, observe_dir = tmp_path / "state", tmp_path / "observe"
    _enqueue(state_dir, _one_playbook_candidate())
    prepare_shadow_evaluations(
        state_dir, observe_dir, completed_at="2026-07-30T01:00:00+00:00"
    )
    store = AnalyzeSymbolJobStore(state_dir)
    request_id = store.pending()[0].request_id
    produced = _content_addressed(_analysis(price_as_of="2026-07-29T00:00:00+00:00"))
    analysis_store = CompanyAnalysisStore(observe_dir)
    analysis_store.save(produced)
    store.start(request_id, started_at="2026-07-30T01:00:30+00:00")
    store.succeed(
        request_id,
        completed_at="2026-07-30T01:02:00+00:00",
        analysis_id=produced.analysis_id,
        analysis_revision=produced.revision,
        evidence_set_id=produced.evidence.evidence_set_id,
        surface_snapshot="surface-1",
    )
    # The stored analysis is for a different revision than the finished job produced.
    analysis_store.save(_content_addressed(_analysis(
        price_as_of="2026-07-29T00:00:00+00:00", revision="company_analysis.v1:git:other",
    )))

    report = prepare_shadow_evaluations(
        state_dir, observe_dir, completed_at="2026-07-30T01:03:00+00:00"
    )

    assert report.reason_counts.get("analysis_job_submit_failed") is None
    assert report.reason_counts["exact_analysis_job_succeeded_but_superseded"] == 1
    assert report.retryable_candidates == 0
    assert store.load(request_id).status.value == "SUCCEEDED"


def _completed_candidate_job(tmp_path, *, calendar_unknown=False):
    from tests.unit.test_daily_analysis_basis import source

    state_dir, observe_dir = tmp_path / "state", tmp_path / "observe"
    raw = source("KR", "2026-07-30T00:00:00+00:00", ["2026-07-28", "2026-07-29", "2026-07-30"])
    candidate = _repinned_candidate(raw.bar_set_id)
    _enqueue(state_dir, candidate)
    prepare_shadow_evaluations(state_dir, observe_dir, completed_at=NOW.isoformat())
    jobs = AnalyzeSymbolJobStore(state_dir)
    job = jobs.pending()[0]
    pin = job.candidate_pin
    document = json.dumps(pin.to_dict(), sort_keys=True, ensure_ascii=False, separators=(",", ":"))
    receipt = CandidateAnalysisSource(
        candidate_id=pin.candidate_id, scan_run_id=pin.scan_run_id,
        candidate_pit_cutoff=pin.candidate_pit_cutoff,
        input_revision="candidate_pin_" + hashlib.sha256(document.encode()).hexdigest()[:24],
        schema_version="candidate_analysis_source.v2", input_document=document,
    )
    def missing_calendar(*_args):
        raise LookupError("session source unavailable")

    child, basis = completed_daily_series(raw, **({
        "resolve_session": missing_calendar, "calendar_revision": "fixture:unavailable",
    } if calendar_unknown else {}))
    chart_store = ChartSeriesStore(observe_dir)
    chart_store.archive_many([raw, *([child] if child is not None else [])])
    revision = child.bar_set_id if child is not None else raw.bar_set_id
    base = _analysis(bar_revision=revision)
    snapshot = MarketSnapshot(
        price=pin.current_price, price_as_of=pin.current_price_asof,
        bar_revision=revision, daily_basis=basis, candidate_source=receipt,
    )
    sections = tuple(replace(section, member_revisions=(
        raw.bar_set_id, basis.calendar_revision, basis.revision,
        receipt.input_revision, pin.candidate_id, pin.scan_run_id,
    )) if section.section == "price_bars" else section for section in base.evidence.sections)
    result = _content_addressed(replace(
        base, market_snapshot=snapshot, evidence=replace(base.evidence, sections=sections),
    ))
    CompanyAnalysisStore(observe_dir).save(result)
    jobs.start(job.request_id, started_at="2026-07-30T01:00:30+00:00")
    jobs.succeed(job.request_id, completed_at="2026-07-30T01:02:00+00:00",
        analysis_id=result.analysis_id, analysis_revision=result.revision,
        evidence_set_id=result.evidence.evidence_set_id, surface_snapshot="surface-1")
    return state_dir, observe_dir, raw, child, result, jobs.load(job.request_id)


@pytest.mark.parametrize("case,reason", [
    ("completed", "exact_analysis_job_completed_daily_input_differs"),
    ("missing_result", "exact_analysis_job_result_missing"),
    ("unreadable_result", "exact_analysis_job_result_unreadable"),
    ("identity_mismatch", "exact_analysis_job_result_identity_mismatch"),
    ("content_tampered", "exact_analysis_job_result_identity_mismatch"),
    ("current_missing", "exact_analysis_job_result_not_current"),
    ("current_tampered", "exact_analysis_current_identity_mismatch"),
    ("missing_archive", "exact_analysis_job_input_archive_unavailable"),
    ("unavailable_archive", "exact_analysis_job_input_archive_unavailable"),
    ("poisoned_archive", "exact_analysis_job_input_lineage_unverified"),
    ("different_pin", "exact_analysis_job_candidate_input_mismatch"),
    ("unknown_calendar", "exact_analysis_job_completed_daily_not_ready"),
])
def test_completed_research_reasons_preserve_original_gate_and_terminal_job(
    tmp_path, monkeypatch, case, reason,
) -> None:
    state, observe, raw, child, result, job = _completed_candidate_job(
        tmp_path, calendar_unknown=case == "unknown_calendar",
    )
    result_before = CompanyAnalysisStore(observe).load_text("KR", "005930")
    original_load = CompanyAnalysisStore.load
    def load_result(store, market, symbol, *, analysis_id=None):
        if analysis_id is not None:
            if case == "missing_result":
                return None
            if case == "unreadable_result":
                raise AnalysisLakeUnavailable("result archive binding unavailable")
            if case == "identity_mismatch":
                return replace(result, revision="company_analysis.v1:git:tampered")
            if case == "content_tampered":
                return replace(result, identity=replace(result.identity, name="tampered name"))
        elif case == "current_missing":
            return None
        elif case == "current_tampered":
            return replace(result, identity=replace(result.identity, name="tampered current name"))
        return original_load(store, market, symbol, analysis_id=analysis_id)

    monkeypatch.setattr(CompanyAnalysisStore, "load", load_result)
    original_chart = ChartSeriesStore.load_by_id
    def load_chart(store, revision):
        if case == "missing_archive" and revision == raw.bar_set_id:
            return None
        if case == "unavailable_archive":
            raise AnalysisLakeUnavailable("chart archive binding unavailable")
        if case == "poisoned_archive" and revision == child.bar_set_id:
            return replace(child, bars=child.bars[:-1])
        return original_chart(store, revision)

    monkeypatch.setattr(ChartSeriesStore, "load_by_id", load_chart)
    if case == "different_pin":
        # A valid result from the same origin identity can still have a different price pin.
        different = replace(job, candidate_pin=replace(job.candidate_pin,
            current_price=job.candidate_pin.current_price + 1))
        monkeypatch.setattr(preparer, "submit_analyze_symbol", lambda *_args, **_kwargs: different)

    report = prepare_shadow_evaluations(state, observe, completed_at="2026-07-30T01:03:00+00:00")
    assert report.reason_counts[reason] == 1
    assert "exact_analysis_job_succeeded_but_superseded" not in report.reason_counts
    assert report.analysis_jobs_submitted == report.retryable_candidates == 0
    assert report.evaluation_jobs_submitted == report.nominations_created == 0
    assert AnalyzeSymbolJobStore(state).load(job.request_id) == job
    assert CompanyAnalysisStore(observe).load_text("KR", "005930") == result_before
    assert ScenarioEvaluationStore(state).load_all().requests == ()


def test_explicit_evaluation_rejects_not_ready_even_when_raw_bar_id_is_exact(tmp_path):
    state, _observe, raw, _child, result, _job = _completed_candidate_job(
        tmp_path, calendar_unknown=True,
    )
    candidate = _repinned_candidate(raw.bar_set_id)
    evidence = candidate.candidate_evidence
    job = submit_scenario_evaluation(
        state, symbol=candidate.symbol, market="KR", actor="stock_desk",
        analysis_id=result.analysis_id, analysis_revision=result.revision,
        evidence_set_id=result.evidence.evidence_set_id, bar_revision=raw.bar_set_id,
        candidate_id=evidence.candidate_id, scan_run_id=evidence.scan_run_id,
        requested_at=evidence.pit_cutoff, request_id="explicit-not-ready",
    )
    evaluated = evaluate_scenario_job(
        state, request_id=job.request_id, analysis=build_analysis_evaluation_document(result),
        candidate=candidate, expires_at=FILE_EXPIRES_AT, strategy_revision="git:test",
        completed_at="2026-07-30T01:03:00+00:00",
    )
    assert evaluated.status is ScenarioEvaluationJobStatus.REJECTED
    assert evaluated.match_set is None
    assert "DAILY_BASIS_NOT_READY" in evaluated.detail
    assert ScenarioEvaluationJobStore(state).load(job.request_id) == evaluated


def test_unavailable_current_analysis_is_reported_without_submitting_or_nominating(
    tmp_path, monkeypatch,
):
    state, observe, _raw, _child, _result, job = _completed_candidate_job(tmp_path)
    def unavailable(*_args, **_kwargs):
        raise AnalysisLakeUnavailable("current analysis binding unavailable")

    monkeypatch.setattr(CompanyAnalysisStore, "load", unavailable)
    report = prepare_shadow_evaluations(state, observe, completed_at="2026-07-30T01:03:00+00:00")
    assert report.reason_counts["company_analysis_unreadable"] == 1
    assert report.analysis_jobs_submitted == report.nominations_created == 0
    assert AnalyzeSymbolJobStore(state).load(job.request_id) == job


@pytest.mark.parametrize("state", [
    EvaluationRequestState.WATCHING, EvaluationRequestState.REJECTED,
    EvaluationRequestState.ENTERED, EvaluationRequestState.INVALIDATED,
])
@pytest.mark.parametrize("id_scheme", ["legacy", "revision_only"])
def test_policy_upgrade_preserves_old_input_and_does_not_resurrect_terminal_nomination(tmp_path, state, id_scheme):
    from stockbot.analysis.nominate_candidate import EvaluationEvent, nominate_candidate

    state_dir, observe_dir = tmp_path / "state", tmp_path / "observe"
    candidate = _one_playbook_candidate()
    queue = _enqueue(state_dir, candidate)
    scenario = queue.records_watching()[0]
    analysis = _analysis()
    CompanyAnalysisStore(observe_dir).save(analysis)
    evidence = candidate.candidate_evidence
    old_id = preparer._stable_id("auto-evaluation", {
        "candidate_id": evidence.candidate_id, "analysis_revision": analysis.revision,
        "scenario_id": scenario.scenario_id,
        **({"analysis_consistency_contract": preparer.ANALYSIS_CANDIDATE_CONSISTENCY_CONTRACT}
           if id_scheme == "revision_only" else {}),
    })
    payload = candidate.to_dict()
    payload.update(candidate_id=evidence.candidate_id, scan_run_id=evidence.scan_run_id,
        evidence_status="VALID", bar_revision=evidence.bar_revision,
        current_price=candidate.capture_price, current_price_asof=evidence.pit_cutoff,
        current_price_stale=False)
    row = nominate_candidate(tmp_path / "legacy-fixture-factory", candidate=payload,
        analysis=build_analysis_evaluation_document(analysis), scenario_id=scenario.scenario_id,
        expected_analysis_revision=analysis.revision, actor=preparer.SHADOW_PREMARKET_ACTOR,
        now=NOW, request_id=old_id, initial_state=EvaluationRequestState.WATCHING)
    old_pin = {key: row.pinned_analysis[key] for key in (
        "symbol", "analysis_id", "revision", "evidence_set_id",
    )}
    old_pin["quick"] = {"section_health": [["price_bars", "LIVE"]]}
    if id_scheme == "revision_only":
        old_pin = row.pinned_analysis
    timeline = row.timeline
    if state is not EvaluationRequestState.WATCHING:
        timeline = (*timeline, EvaluationEvent(EvaluationRequestState.WATCHING, state,
            NOW.isoformat(), "old decision concluded", scenario.scenario_revision))
    old = replace(row, pinned_analysis=old_pin, state=state, timeline=timeline)
    ScenarioEvaluationStore(state_dir).create(old)
    report = prepare_shadow_evaluations(state_dir, observe_dir,
        completed_at=(NOW + timedelta(minutes=1)).isoformat())
    rows = ScenarioEvaluationStore(state_dir).load_all().requests
    if state is EvaluationRequestState.WATCHING:
        assert report.nominations_created == report.previous_nominations_invalidated == 1
        saved_old = next(item for item in rows if item.request_id == old_id)
        assert saved_old.pinned_analysis == old_pin and saved_old.timeline[:-1] == old.timeline
        assert saved_old.state is EvaluationRequestState.INVALIDATED
        active = [item for item in rows if item.state is EvaluationRequestState.WATCHING]
        assert len(active) == 1 and active[0].request_id != old_id
        manifest = publish_approved_shadow_manifest(state_dir=state_dir, now=NOW + timedelta(minutes=1))
        assert manifest["active"] and len(manifest["scenarios"]) == 1
        again = prepare_shadow_evaluations(state_dir, observe_dir,
            completed_at=(NOW + timedelta(minutes=2)).isoformat())
        assert again.nominations_created == 0 and again.nominations_reused == 1
    else:
        assert report.reason_counts["nomination_row_is_terminal"] == 1
        assert report.evaluation_jobs_submitted == report.nominations_created == 0
        assert rows == (old,)


def test_expired_queue_records_are_reported_and_never_nominated(tmp_path) -> None:
    """A record past its TTL is not evaluation material, and the drop stays visible."""
    state_dir, observe_dir = tmp_path / "state", tmp_path / "observe"
    CompanyAnalysisStore(observe_dir).save(_analysis())
    _enqueue(state_dir, _one_playbook_candidate())

    report = prepare_shadow_evaluations(
        state_dir, observe_dir, completed_at="2026-08-01T01:00:00+00:00"
    )

    assert report.queue_records_read == 1
    assert report.reason_counts["queue_records_expired"] == 1
    assert report.candidates_considered == 0
    assert report.nominations_created == 0


def test_candidate_supply_snapshot_is_typed_into_the_analysis_pin(tmp_path) -> None:
    """Regression: every real KR candidate carries a supply snapshot, and it broke submission.

    ``CandidateEvidence`` stores the snapshot as the mapping it was written as while
    ``CandidateAnalysisPin`` holds the typed record, so handing the mapping straight over raised
    ``supply_snapshot must be SupplySnapshot`` for every candidate that had one - no pinned
    analysis job was ever created, which is why the analyses this loop needs never existed.
    """
    state_dir, observe_dir = tmp_path / "state", tmp_path / "observe"
    candidate = _one_playbook_candidate()
    candidate = _scanned(
        replace(
            candidate,
            scenario_match_set=None,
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
    )
    _enqueue(state_dir, candidate)

    report = prepare_shadow_evaluations(
        state_dir, observe_dir, completed_at="2026-07-30T01:00:00+00:00"
    )

    assert report.reason_counts.get("analysis_job_submit_failed") is None
    assert report.analysis_jobs_submitted == 1
    job = AnalyzeSymbolJobStore(state_dir).pending()[0]
    assert isinstance(job.candidate_pin.supply_snapshot, SupplySnapshot)
    assert job.candidate_pin.supply_snapshot.foreign_net_buy == -2683.0


# ── DK-18 S10-b: 스캔마다 갈리는 bar_set_id 별칭 ─────────────────────────────
def _dated_series(*, as_of: str, bar_count: int = 60):
    """One KR daily series ending before the fixture trading date; ``as_of`` is the only thing a
    re-scan changes (``bar_count`` grows only when a genuinely later bar completed)."""
    bars: list[DailyBar] = []
    day = datetime(2026, 4, 1, tzinfo=UTC)
    while len(bars) < bar_count:
        if day.weekday() < 5:
            price = 70000.0 + len(bars)
            bars.append(DailyBar(
                day.strftime("%Y%m%d"), price, price + 1000, price - 500, price + 500, 1_000_000,
            ))
        day += timedelta(days=1)
    return build_chart_series(
        symbol="005930", market="KR", interval="1d", adjusted=True,
        timezone="Asia/Seoul", session="KRX_REGULAR", source="kis_daily_history",
        as_of=as_of, gap_count=None, bars=tuple(bars),
    )


def _repinned_candidate(bar_revision: str):
    candidate = _one_playbook_candidate()
    return _scanned(
        replace(
            candidate,
            scenario_match_set=None,
            candidate_evidence=replace(
                candidate.candidate_evidence, bar_revision=bar_revision,
            ),
        )
    )


def _alias_case(tmp_path, *, analysis_series, analysis_price_as_of: str, store_analysis=True):
    """9/4 실형상: 후보 revision 과 분석 revision 이 서로 다른 스캔에서 발행된 상태."""
    state_dir, observe_dir = tmp_path / "state", tmp_path / "observe"
    chart_store = ChartSeriesStore(observe_dir)
    candidate_series = _dated_series(as_of="2026-07-30T00:00:00+00:00")
    chart_store.save(candidate_series)
    if store_analysis and analysis_series is not None:
        chart_store.save(analysis_series)
    if analysis_series is not None:
        CompanyAnalysisStore(observe_dir).save(_analysis(
            bar_revision=analysis_series.bar_set_id,
            price_as_of=analysis_price_as_of,
            price_bars_health=EvidenceHealth.STALE,
        ))
    _enqueue(state_dir, _repinned_candidate(candidate_series.bar_set_id))
    return state_dir, observe_dir, candidate_series


def test_same_bars_published_by_an_earlier_scan_is_exact_for_the_candidate(tmp_path) -> None:
    """실사고 근본 회귀: 봉이 byte 동일한데 발행 시각만 다른 별칭은 exact 여야 한다.

    ``bar_set_id`` 는 봉뿐 아니라 스캔 벽시계 ``as_of`` 까지 해시하므로, 한 세션에 5번 도는 스캔이
    같은 731봉에 5개 id 를 발행한다(2026-09-04 067290 실측). 분석 워커는 요청 당시 revision 을 pin
    한 채 몇 시간 뒤에 끝나고 심볼당 한 칸짜리 저장소에 쓰므로, 저장된 분석은 **항상 같은 봉의 옛
    별칭**을 들고 있었다 → ``analysis_inexact_bar_revision_mismatch`` 137/151·평가 job 0.
    """
    analysis_series = _dated_series(as_of="2026-07-29T23:00:00+00:00")
    state_dir, observe_dir, candidate_series = _alias_case(
        tmp_path,
        analysis_series=analysis_series,
        analysis_price_as_of="2026-07-30T00:30:00+00:00",
    )
    assert analysis_series.bar_set_id != candidate_series.bar_set_id
    assert analysis_series.bars == candidate_series.bars

    report = prepare_shadow_evaluations(
        state_dir, observe_dir, completed_at="2026-07-30T01:00:00+00:00"
    )

    assert "analysis_inexact_bar_revision_mismatch" not in report.reason_counts
    assert report.evaluation_jobs_succeeded == 1
    assert report.nominations_created == 1
    request = ScenarioEvaluationStore(state_dir).load_all().requests[0]
    # 영속되는 bar_revision 은 후보의 것 그대로 — 별칭 해소는 판정용이지 원장을 바꾸지 않는다.
    assert request.bar_revision == candidate_series.bar_set_id
    assert request.state is EvaluationRequestState.WATCHING


def test_analysis_on_a_later_completed_bar_is_never_aliased_into_exact(tmp_path) -> None:
    """뮤테이션: 분석이 후보보다 미래 봉을 봤으면 절대 exact 가 아니다(look-ahead 차단)."""
    state_dir, observe_dir, _candidate_series = _alias_case(
        tmp_path,
        analysis_series=_dated_series(as_of="2026-07-30T00:20:00+00:00", bar_count=61),
        analysis_price_as_of="2026-07-30T00:30:00+00:00",
    )

    report = prepare_shadow_evaluations(
        state_dir, observe_dir, completed_at="2026-07-30T01:00:00+00:00"
    )

    assert report.reason_counts["analysis_inexact_bar_revision_mismatch"] == 1
    assert report.evaluation_jobs_submitted == report.nominations_created == 0


def test_unreadable_analysis_revision_stays_mismatch_not_exact(tmp_path) -> None:
    """정직성: 한쪽 revision 을 읽을 수 없으면 UNRESOLVED — '같다'로 강등하지 않는다."""
    state_dir, observe_dir, _candidate_series = _alias_case(
        tmp_path,
        analysis_series=_dated_series(as_of="2026-07-29T23:00:00+00:00"),
        analysis_price_as_of="2026-07-30T00:30:00+00:00",
        store_analysis=False,
    )

    report = prepare_shadow_evaluations(
        state_dir, observe_dir, completed_at="2026-07-30T01:00:00+00:00"
    )

    assert report.reason_counts["analysis_inexact_bar_revision_mismatch"] == 1
    assert report.nominations_created == 0


def test_same_bars_and_earlier_snapshot_on_the_same_trading_day_is_exact(tmp_path) -> None:
    """DK-18 S10-b 잔여(lead 적용): 별칭이 해소돼 봉 집합이 byte 동일(SAME_BAR_SET)이면, 분석 스냅샷
    시각이 후보 컷오프보다 **앞서도** stale 이 아니라 look-ahead 가 더 적은 것이다 — 같은 거래일이면 exact.
    9/4 INTRADAY 후보 219건 중 같은 봉 155건이 이 분기에서만 거부됐다(수리 전 0 → 155 통과).
    같은 거래일 검사는 그대로 살아 있다(아래 테스트)."""
    state_dir, observe_dir, _candidate_series = _alias_case(
        tmp_path,
        analysis_series=_dated_series(as_of="2026-07-29T23:00:00+00:00"),
        analysis_price_as_of="2026-07-29T23:10:00+00:00",
    )

    report = prepare_shadow_evaluations(
        state_dir, observe_dir, completed_at="2026-07-30T01:00:00+00:00"
    )

    assert "analysis_inexact_price_as_of_before_candidate" not in report.reason_counts
    assert report.nominations_created == 1


def test_same_bars_but_earlier_snapshot_on_a_previous_trading_day_is_still_rejected(tmp_path) -> None:
    """뮤테이션 짝: 봉이 같아도 스냅샷이 **전 거래일**이면 같은 거래일 검사가 계속 거부한다 —
    SAME_BAR_SET 면제는 PRICE_AS_OF_BEFORE_CANDIDATE 한 분기에만 적용된다."""
    state_dir, observe_dir, _candidate_series = _alias_case(
        tmp_path,
        analysis_series=_dated_series(as_of="2026-07-29T05:00:00+00:00"),
        analysis_price_as_of="2026-07-29T05:10:00+00:00",
    )

    report = prepare_shadow_evaluations(
        state_dir, observe_dir, completed_at="2026-07-30T01:00:00+00:00"
    )

    assert report.nominations_created == 0
    assert "analysis_inexact_price_as_of_before_candidate" not in report.reason_counts
    assert report.reason_counts["analysis_inexact_price_as_of_other_trading_day"] == 1
