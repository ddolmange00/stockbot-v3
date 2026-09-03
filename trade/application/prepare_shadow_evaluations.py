"""Close the durable candidate -> analysis -> evaluation -> nomination Shadow loop.

This coordinator performs no provider calls and creates no synthetic research or price levels.  It
submits the existing analysis-worker contract when an exact candidate-pinned analysis is missing,
then only evaluates candidates whose stored analysis is exact for the candidate under the shared
contract :func:`trade.application.nominate_candidate.check_analysis_candidate_consistency`
(same bar revision, same trading day, analysis not older than the scan cutoff).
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
    AnalyzeSymbolJobStatus,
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
    AnalysisCandidateConsistency,
    EvaluationRequestState,
    ScenarioEvaluationStore,
    check_analysis_candidate_consistency,
    nominate_candidate,
)
from trade.shared.contracts.candidate_schema import (
    CandidateFile,
    CandidateItem,
    parse_candidate_file,
)
from trade.shared.contracts.company_analysis import SupplySnapshot
from trade.shared.contracts.scenario_match import ScenarioMatchStatus
from trade.shared.paths import candidates_dir
from trade.shared.utils.atomic_json import read_json_or_none

_ACTOR = "shadow_premarket"
_REASON_SAMPLE_LIMIT = 3
_REASON_SAMPLE_CHARS = 120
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
    # Up to :data:`_REASON_SAMPLE_LIMIT` verbatim details per reason.  A bare counter cannot say
    # *why* a swallowed error happened, so every excepted branch keeps its exception type and the
    # first :data:`_REASON_SAMPLE_CHARS` characters of the message.
    reason_samples: dict[str, list[str]]

    def to_dict(self) -> dict[str, Any]:
        skipped = ("reason_counts", "reason_samples")
        return {
            **{key: value for key, value in self.__dict__.items() if key not in skipped},
            "reason_counts": dict(self.reason_counts),
            "reason_samples": {key: list(value) for key, value in self.reason_samples.items()},
        }


class _ReasonLog:
    """Counter plus bounded verbatim samples for every rejection/failure reason."""

    def __init__(self) -> None:
        self._counts: Counter[str] = Counter()
        self._samples: dict[str, list[str]] = {}

    def add(self, reason: str, *, count: int = 1, detail: str | None = None) -> None:
        self._counts[reason] += count
        if detail is None:
            return
        samples = self._samples.setdefault(reason, [])
        if len(samples) < _REASON_SAMPLE_LIMIT:
            samples.append(" ".join(detail.split())[:_REASON_SAMPLE_CHARS])

    def add_exception(self, reason: str, exc: BaseException) -> None:
        self.add(reason, detail=f"{type(exc).__name__}: {exc}")

    @property
    def counts(self) -> dict[str, int]:
        return dict(sorted(self._counts.items()))

    @property
    def samples(self) -> dict[str, list[str]]:
        return {key: list(self._samples[key]) for key in sorted(self._samples)}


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
    observe_dir: str | Path, *, completed_at: datetime, reasons: _ReasonLog,
) -> tuple[int, tuple[_CandidateBundle, ...]]:
    """Return the newest unexpired candidate per (market, symbol) across the durable files.

    Expired and not-OK files are counted **once per file**, not once per candidate they hold: the
    directory keeps every past trading day, so per-candidate counting grew without bound (35 stale
    files x ~170 rows on every pass) and buried the reasons that describe today's candidates.  The
    fact that files expired is kept; only the inflated unit is removed.
    """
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
        except (OSError, TypeError, ValueError) as exc:
            reasons.add_exception("candidate_file_unreadable", exc)
            continue
        files_read += 1
        if expiry <= completed_at:
            reasons.add("candidate_files_expired", detail=path.name)
            continue
        if candidate_file.data_quality.status != "OK":
            reasons.add(
                "candidate_files_not_ok",
                detail=f"{path.name}: {candidate_file.data_quality.status}",
            )
            continue
        for candidate in candidate_file.candidates:
            evidence = candidate.candidate_evidence
            if evidence is None:
                reasons.add("candidate_evidence_missing")
                continue
            if evidence.market != candidate_file.market or evidence.symbol != candidate.symbol:
                reasons.add("candidate_identity_mismatch")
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


def _analysis_consistency(
    analysis: Any, candidate: CandidateItem, market: str,
) -> AnalysisCandidateConsistency:
    """Judge one stored analysis against one candidate with the shared exactness contract."""
    evidence = candidate.candidate_evidence
    if evidence is None:
        return AnalysisCandidateConsistency(
            ok=False, code="CANDIDATE_EVIDENCE_MISSING", reason="candidate evidence is missing",
        )
    if analysis is None:
        return AnalysisCandidateConsistency(
            ok=False, code="COMPANY_ANALYSIS_MISSING", reason="company analysis is unavailable",
        )
    if analysis.identity.market != market or analysis.identity.symbol != candidate.symbol:
        return AnalysisCandidateConsistency(
            ok=False,
            code="ANALYSIS_IDENTITY_MISMATCH",
            reason="stored analysis identity does not match the candidate",
        )
    return check_analysis_candidate_consistency(
        build_analysis_evaluation_document(analysis),
        candidate_bar_revision=evidence.bar_revision,
        candidate_asof=evidence.pit_cutoff,
    )


def _submit_analysis_job(
    state_dir: str | Path,
    *,
    bundle: _CandidateBundle,
    reasons: _ReasonLog,
) -> tuple[bool, bool]:
    """Submit (or re-resolve) the candidate-pinned analysis job.

    Returns ``(newly_submitted, retryable)`` where ``retryable`` means "a later pass can still make
    progress on this candidate".  A job that already reached a terminal status under the same
    deterministic request id is **not** retryable - resubmitting cannot change its outcome - and is
    reported with its own reason instead of being counted as pending work.
    """
    candidate, candidate_file = bundle.candidate, bundle.candidate_file
    evidence = candidate.candidate_evidence
    if evidence is None:
        return False, False
    if candidate_file.market != "KR":
        reasons.add("exact_analysis_unavailable")
        return False, False
    price = candidate.capture_price
    if (
        isinstance(price, bool)
        or not isinstance(price, (int, float))
        or not math.isfinite(price)
        or price <= 0
    ):
        reasons.add("candidate_price_missing")
        return False, False
    # ``CandidateEvidence`` carries the supply snapshot as the raw object it was written as (and
    # validates that it parses); the pin contract holds the typed record.  Passing the mapping
    # through raised ``supply_snapshot must be SupplySnapshot`` for every candidate that carries
    # one - which is every KR scan candidate - so no pinned analysis job was ever created.
    supply = evidence.supply_snapshot
    pin = CandidateAnalysisPin(
        candidate_id=evidence.candidate_id,
        scan_run_id=evidence.scan_run_id,
        candidate_pit_cutoff=evidence.pit_cutoff,
        bar_revision=evidence.bar_revision,
        current_price=float(price),
        current_price_asof=evidence.pit_cutoff,
        market_cap_krw=candidate.market_cap_krw,
        supply_snapshot=(
            SupplySnapshot.from_dict(supply) if isinstance(supply, dict) else supply
        ),
    )
    request_id = _stable_id("auto-analyze", {
        "candidate_id": evidence.candidate_id,
        "bar_revision": evidence.bar_revision,
    })
    existed = AnalyzeSymbolJobStore(state_dir).load(request_id) is not None
    job = submit_analyze_symbol(
        state_dir,
        symbol=candidate.symbol,
        fallback_name=candidate.symbol,
        actor=_ACTOR,
        market=candidate_file.market,
        request_id=request_id,
        requested_at=evidence.pit_cutoff,
        candidate_pin=pin,
    )
    if job.status is AnalyzeSymbolJobStatus.SUCCEEDED:
        # The worker already produced this exact request, yet the stored analysis is not exact for
        # the candidate - the per-symbol analysis record was overwritten by a later analysis.  No
        # amount of retrying this deterministic request id changes that.
        reasons.add(
            "exact_analysis_job_succeeded_but_superseded",
            detail=f"{candidate.symbol}: analysis_revision={job.analysis_revision}",
        )
        return False, False
    if job.status is AnalyzeSymbolJobStatus.FAILED:
        reasons.add(
            "exact_analysis_job_failed", detail=f"{candidate.symbol}: {job.detail or ''}",
        )
        return False, False
    reasons.add("exact_analysis_pending")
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
    reasons = _ReasonLog()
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
            reasons.add("candidate_evidence_missing")
            continue
        try:
            analysis = analysis_store.load(candidate_file.market, candidate.symbol)
        except (OSError, TypeError, ValueError) as exc:
            reasons.add_exception("company_analysis_unreadable", exc)
            continue
        consistency = _analysis_consistency(analysis, candidate, candidate_file.market)
        if not consistency.ok:
            if analysis is None:
                reasons.add("company_analysis_missing")
            else:
                reasons.add(
                    f"analysis_inexact_{consistency.code.lower()}",
                    detail=(
                        f"{candidate.symbol}: {consistency.reason} "
                        f"(price_bars={consistency.price_bars_health})"
                    ),
                )
            try:
                submitted, retryable = _submit_analysis_job(
                    state_dir, bundle=bundle, reasons=reasons,
                )
                analysis_submitted += int(submitted)
                retryable_candidates += int(retryable)
            except (OSError, TypeError, ValueError) as exc:
                # An unexplained submit failure is not progress and not a terminal verdict; the
                # next pass must try again instead of the loop reading it as "everything is done".
                reasons.add_exception("analysis_job_submit_failed", exc)
                retryable_candidates += 1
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
        except (OSError, TypeError, ValueError) as exc:
            reasons.add_exception("scenario_evaluation_failed", exc)
            continue
        if job.status is not ScenarioEvaluationJobStatus.SUCCEEDED or job.match_set is None:
            for missing in job.missing_capabilities or ("scenario_evaluation_rejected",):
                reasons.add(str(missing), detail=f"{candidate.symbol}: {job.detail or ''}")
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
            except (OSError, TypeError, ValueError) as exc:
                reasons.add_exception("nomination_failed", exc)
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
        reason_counts=reasons.counts,
        reason_samples=reasons.samples,
    )


__all__ = ["PreparationReport", "prepare_shadow_evaluations"]
