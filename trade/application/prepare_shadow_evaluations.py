"""Close the durable candidate -> analysis -> evaluation -> nomination Shadow loop.

This coordinator performs no provider calls and creates no synthetic research or price levels.  It
submits the existing analysis-worker contract when an exact candidate-pinned analysis is missing,
then only evaluates candidates whose stored analysis already pins the same bar revision.
"""
from __future__ import annotations

import hashlib
import json
import math
from collections import Counter
from dataclasses import dataclass
from datetime import datetime
from pathlib import Path
from typing import Any

from trade.application.analyze_symbol_jobs import (
    AnalyzeSymbolJobStore,
    CandidateAnalysisPin,
    submit_analyze_symbol,
)
from trade.application.company_analysis_store import CompanyAnalysisStore
from trade.application.evaluate_scenarios_jobs import (
    ScenarioEvaluationJobStatus,
    ScenarioEvaluationJobStore,
    build_analysis_evaluation_document,
    run_scenario_evaluation_job,
    submit_scenario_evaluation,
)
from trade.application.nominate_candidate import (
    EvaluationRequestState,
    ScenarioEvaluationStore,
    nominate_candidate,
)
from trade.shared.contracts.candidate_schema import (
    CandidateFile,
    CandidateItem,
    parse_candidate_file,
)
from trade.shared.contracts.scenario_match import ScenarioMatchStatus
from trade.shared.paths import candidates_dir
from trade.shared.utils.atomic_json import read_json_or_none

_ACTOR = "shadow_premarket"
_ACTIVE_EVALUATION_STATES = frozenset({
    EvaluationRequestState.REQUESTED,
    EvaluationRequestState.WATCHING,
    EvaluationRequestState.READY,
})


@dataclass(frozen=True)
class PreparationReport:
    candidate_files_read: int
    candidates_considered: int
    retryable_candidates: int
    analysis_jobs_submitted: int
    evaluation_jobs_submitted: int
    evaluation_jobs_succeeded: int
    nominations_created: int
    nominations_reused: int
    previous_nominations_invalidated: int
    reason_counts: dict[str, int]

    def to_dict(self) -> dict[str, Any]:
        return {
            **{key: value for key, value in self.__dict__.items() if key != "reason_counts"},
            "reason_counts": dict(self.reason_counts),
        }


@dataclass(frozen=True)
class _CandidateBundle:
    candidate_file: CandidateFile
    candidate: CandidateItem


def _parse_iso(value: str) -> datetime:
    parsed = datetime.fromisoformat(value.replace("Z", "+00:00"))
    if parsed.tzinfo is None or parsed.utcoffset() is None:
        raise ValueError("timestamp must include timezone")
    return parsed


def _stable_id(prefix: str, payload: dict[str, Any]) -> str:
    encoded = json.dumps(payload, sort_keys=True, separators=(",", ":"))
    return f"{prefix}-{hashlib.sha256(encoded.encode()).hexdigest()[:24]}"


def _latest_unexpired_candidates(
    observe_dir: str | Path, *, completed_at: datetime, reasons: Counter[str],
) -> tuple[int, tuple[_CandidateBundle, ...]]:
    root = candidates_dir(observe_dir)
    if not root.exists():
        return 0, ()
    files_read = 0
    latest: dict[tuple[str, str], _CandidateBundle] = {}
    for path in sorted(root.glob("*.json")):
        try:
            raw = read_json_or_none(path)
            if not isinstance(raw, dict):
                raise ValueError("candidate file must be an object")
            candidate_file = parse_candidate_file(raw)
            expiry = _parse_iso(candidate_file.expires_at)
            created = _parse_iso(candidate_file.created_at_utc)
        except (OSError, TypeError, ValueError):
            reasons["candidate_file_unreadable"] += 1
            continue
        files_read += 1
        if expiry <= completed_at:
            reasons["candidate_file_expired"] += len(candidate_file.candidates)
            continue
        if candidate_file.data_quality.status != "OK":
            reasons["candidate_file_not_ok"] += len(candidate_file.candidates)
            continue
        for candidate in candidate_file.candidates:
            evidence = candidate.candidate_evidence
            if evidence is None:
                reasons["candidate_evidence_missing"] += 1
                continue
            if evidence.market != candidate_file.market or evidence.symbol != candidate.symbol:
                reasons["candidate_identity_mismatch"] += 1
                continue
            key = (candidate_file.market, candidate.symbol)
            existing = latest.get(key)
            existing_created = (
                _parse_iso(existing.candidate_file.created_at_utc) if existing is not None else None
            )
            if existing_created is None or (created, evidence.candidate_id) > (
                existing_created,
                existing.candidate.candidate_evidence.candidate_id,
            ):
                latest[key] = _CandidateBundle(candidate_file, candidate)
    return files_read, tuple(
        latest[key] for key in sorted(latest, key=lambda item: (item[0], item[1]))
    )


def _analysis_is_exact(analysis: Any, candidate: CandidateItem, market: str) -> bool:
    evidence = candidate.candidate_evidence
    if evidence is None or analysis is None:
        return False
    if analysis.identity.market != market or analysis.identity.symbol != candidate.symbol:
        return False
    document = build_analysis_evaluation_document(analysis)
    quick = document.get("quick")
    market_snapshot = quick.get("market_snapshot") if isinstance(quick, dict) else None
    health_rows = quick.get("section_health") if isinstance(quick, dict) else None
    health = {
        str(row[0]): str(row[1])
        for row in health_rows or []
        if isinstance(row, list) and len(row) == 2
    }
    return (
        isinstance(market_snapshot, dict)
        and market_snapshot.get("bar_revision") == evidence.bar_revision
        and health.get("price_bars") == "LIVE"
    )


def _submit_analysis_job(
    state_dir: str | Path,
    *,
    bundle: _CandidateBundle,
    reasons: Counter[str],
) -> tuple[bool, bool]:
    candidate, candidate_file = bundle.candidate, bundle.candidate_file
    evidence = candidate.candidate_evidence
    if evidence is None:
        return False, False
    if candidate_file.market != "KR":
        reasons["exact_analysis_unavailable"] += 1
        return False, False
    price = candidate.capture_price
    if (
        isinstance(price, bool)
        or not isinstance(price, (int, float))
        or not math.isfinite(price)
        or price <= 0
    ):
        reasons["candidate_price_missing"] += 1
        return False, False
    pin = CandidateAnalysisPin(
        candidate_id=evidence.candidate_id,
        scan_run_id=evidence.scan_run_id,
        candidate_pit_cutoff=evidence.pit_cutoff,
        bar_revision=evidence.bar_revision,
        current_price=float(price),
        current_price_asof=evidence.pit_cutoff,
        market_cap_krw=candidate.market_cap_krw,
        supply_snapshot=evidence.supply_snapshot,
    )
    request_id = _stable_id("auto-analyze", {
        "candidate_id": evidence.candidate_id,
        "bar_revision": evidence.bar_revision,
    })
    store = AnalyzeSymbolJobStore(state_dir)
    existed = store.load(request_id) is not None
    submit_analyze_symbol(
        state_dir,
        symbol=candidate.symbol,
        fallback_name=candidate.symbol,
        actor=_ACTOR,
        market=candidate_file.market,
        request_id=request_id,
        requested_at=evidence.pit_cutoff,
        candidate_pin=pin,
    )
    reasons["exact_analysis_pending"] += 1
    return not existed, True


def _invalidate_previous_nominations(
    state_dir: str | Path,
    *,
    symbol: str,
    candidate_id: str,
    analysis_revision: str,
    at: str,
) -> int:
    store = ScenarioEvaluationStore(state_dir)
    changed = 0
    for request in store.load_all().requests:
        if (
            request.actor != _ACTOR
            or request.symbol != symbol
            or request.state not in _ACTIVE_EVALUATION_STATES
            or (
                request.candidate_id == candidate_id
                and request.analysis_revision == analysis_revision
            )
        ):
            continue
        store.transition(
            request.request_id,
            EvaluationRequestState.INVALIDATED,
            at=at,
            reason="superseded by newer exact candidate or analysis revision",
            evidence_revision=candidate_id,
        )
        changed += 1
    return changed


def prepare_shadow_evaluations(
    state_dir: str | Path,
    observe_dir: str | Path,
    *,
    completed_at: str,
) -> PreparationReport:
    """Prepare exact supported scenarios using only durable, revision-matched evidence."""
    completed = _parse_iso(completed_at)
    reasons: Counter[str] = Counter()
    files_read, bundles = _latest_unexpired_candidates(
        observe_dir, completed_at=completed, reasons=reasons,
    )
    analysis_submitted = evaluation_submitted = evaluation_succeeded = 0
    retryable_candidates = 0
    nominations_created = nominations_reused = invalidated = 0
    analysis_store = CompanyAnalysisStore(observe_dir)
    evaluation_job_store = ScenarioEvaluationJobStore(state_dir)
    nomination_store = ScenarioEvaluationStore(state_dir)

    for bundle in bundles:
        candidate, candidate_file = bundle.candidate, bundle.candidate_file
        evidence = candidate.candidate_evidence
        if evidence is None:  # guarded by loader; retained as a local fail-closed boundary
            reasons["candidate_evidence_missing"] += 1
            continue
        try:
            analysis = analysis_store.load(candidate_file.market, candidate.symbol)
        except (OSError, TypeError, ValueError):
            reasons["company_analysis_unreadable"] += 1
            continue
        if not _analysis_is_exact(analysis, candidate, candidate_file.market):
            if analysis is None:
                reasons["company_analysis_missing"] += 1
            else:
                reasons["analysis_bar_or_health_mismatch"] += 1
            try:
                submitted, retryable = _submit_analysis_job(
                    state_dir, bundle=bundle, reasons=reasons,
                )
                analysis_submitted += int(submitted)
                retryable_candidates += int(retryable)
            except (OSError, TypeError, ValueError):
                reasons["analysis_job_submit_failed"] += 1
            continue
        assert analysis is not None
        request_id = _stable_id("auto-evaluate", {
            "candidate_id": evidence.candidate_id,
            "analysis_revision": analysis.revision,
            "bar_revision": evidence.bar_revision,
        })
        existing_job = evaluation_job_store.load(request_id)
        try:
            if existing_job is None:
                job = submit_scenario_evaluation(
                    state_dir,
                    symbol=candidate.symbol,
                    actor=_ACTOR,
                    analysis_id=analysis.analysis_id,
                    analysis_revision=analysis.revision,
                    evidence_set_id=analysis.evidence.evidence_set_id,
                    bar_revision=evidence.bar_revision,
                    requested_at=evidence.pit_cutoff,
                    candidate_id=evidence.candidate_id,
                    scan_run_id=evidence.scan_run_id,
                    market=candidate_file.market,
                    request_id=request_id,
                )
                evaluation_submitted += 1
            else:
                expected_identity = (
                    candidate.symbol,
                    candidate_file.market,
                    analysis.analysis_id,
                    analysis.revision,
                    analysis.evidence.evidence_set_id,
                    evidence.bar_revision,
                    evidence.candidate_id,
                    evidence.scan_run_id,
                )
                actual_identity = (
                    existing_job.symbol,
                    existing_job.market,
                    existing_job.analysis_id,
                    existing_job.analysis_revision,
                    existing_job.evidence_set_id,
                    existing_job.bar_revision,
                    existing_job.candidate_id,
                    existing_job.scan_run_id,
                )
                if actual_identity != expected_identity:
                    raise ValueError("deterministic evaluation job id collision")
                job = existing_job
            job = run_scenario_evaluation_job(
                state_dir,
                observe_dir,
                request_id=job.request_id,
                completed_at=completed_at,
            )
        except (OSError, TypeError, ValueError):
            reasons["scenario_evaluation_failed"] += 1
            continue
        if job.status is not ScenarioEvaluationJobStatus.SUCCEEDED or job.match_set is None:
            for missing in job.missing_capabilities or ("scenario_evaluation_rejected",):
                reasons[str(missing)] += 1
            continue
        evaluation_succeeded += 1
        invalidated += _invalidate_previous_nominations(
            state_dir,
            symbol=candidate.symbol,
            candidate_id=evidence.candidate_id,
            analysis_revision=analysis.revision,
            at=completed_at,
        )
        candidate_payload = candidate.to_dict()
        candidate_payload.update({
            "candidate_id": evidence.candidate_id,
            "scan_run_id": evidence.scan_run_id,
            "evidence_status": "VALID",
            "bar_revision": evidence.bar_revision,
            "current_price": candidate.capture_price,
            "current_price_asof": evidence.pit_cutoff,
            "current_price_stale": False,
            "scenario_match_set": job.match_set.to_dict(),
        })
        analysis_document = build_analysis_evaluation_document(analysis)
        for outcome in job.match_set.outcomes:
            if outcome.status is not ScenarioMatchStatus.SUPPORTED:
                continue
            nomination_id = _stable_id("auto-evaluation", {
                "candidate_id": evidence.candidate_id,
                "analysis_revision": analysis.revision,
                "scenario_id": outcome.scenario_id,
            })
            existing = nomination_store.load(nomination_id)
            if existing is not None:
                if (
                    existing.candidate_id != evidence.candidate_id
                    or existing.analysis_revision != analysis.revision
                    or existing.scenario_id != outcome.scenario_id
                ):
                    raise ValueError("deterministic nomination id collision")
                nominations_reused += 1
                continue
            try:
                nominate_candidate(
                    state_dir,
                    candidate=candidate_payload,
                    analysis=analysis_document,
                    scenario_id=outcome.scenario_id,
                    expected_analysis_revision=analysis.revision,
                    actor=_ACTOR,
                    now=completed,
                    request_id=nomination_id,
                )
            except (OSError, TypeError, ValueError):
                reasons["nomination_failed"] += 1
                continue
            nominations_created += 1

    return PreparationReport(
        candidate_files_read=files_read,
        candidates_considered=len(bundles),
        retryable_candidates=retryable_candidates,
        analysis_jobs_submitted=analysis_submitted,
        evaluation_jobs_submitted=evaluation_submitted,
        evaluation_jobs_succeeded=evaluation_succeeded,
        nominations_created=nominations_created,
        nominations_reused=nominations_reused,
        previous_nominations_invalidated=invalidated,
        reason_counts=dict(sorted(reasons.items())),
    )


__all__ = ["PreparationReport", "prepare_shadow_evaluations"]
