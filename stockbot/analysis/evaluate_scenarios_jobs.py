"""Durable explicit EVALUATE_SCENARIOS requests with fail-closed receipts."""
from __future__ import annotations

import uuid
from collections.abc import Callable
from dataclasses import dataclass, replace
from datetime import datetime
from enum import StrEnum
from pathlib import Path
from typing import Any

from stockbot.analysis.chart_series_store import ChartSeriesStore
from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
from stockbot.analysis.nominate_candidate import check_analysis_candidate_consistency
from stockbot.scenario.scenario_matcher import build_scenario_match_set
from stockbot.shared.contracts.candidate_schema import CandidateItem, parse_candidate_file
from stockbot.shared.contracts.chart_series import (
    BarRevisionMatch,
    ChartSeries,
    compare_bar_revisions,
)
from stockbot.shared.contracts.scenario_match import ScenarioMatchSet, parse_scenario_match_set
from stockbot.shared.paths import (
    candidates_dir,
    scenario_evaluation_job_path,
    scenario_evaluation_jobs_dir,
)
from stockbot.shared.utils.atomic_json import (
    JsonStateRead,
    read_json_or_none,
    read_json_state,
    write_json,
)

SCHEMA_VERSION = "scenario_evaluation_job.v1"


class ScenarioEvaluationJobError(ValueError):
    pass


class ScenarioEvaluationJobStatus(StrEnum):
    PENDING = "PENDING"
    SUCCEEDED = "SUCCEEDED"
    REJECTED = "REJECTED"
    FAILED = "FAILED"


@dataclass(frozen=True)
class ScenarioEvaluationJobCatalog:
    jobs: tuple[ScenarioEvaluationJob, ...]
    errors: tuple[tuple[str, str], ...]


def _text(value: object, name: str) -> str:
    if not isinstance(value, str) or not value.strip():
        raise ScenarioEvaluationJobError(f"{name} is required")
    return value.strip()


def _iso(value: object, name: str) -> str:
    text = _text(value, name)
    try:
        parsed = datetime.fromisoformat(text.replace("Z", "+00:00"))
    except ValueError as exc:
        raise ScenarioEvaluationJobError(f"{name} must be ISO-8601") from exc
    if parsed.tzinfo is None or parsed.utcoffset() is None:
        raise ScenarioEvaluationJobError(f"{name} must include timezone")
    return text


@dataclass(frozen=True)
class ScenarioEvaluationJob:
    request_id: str
    actor: str
    symbol: str
    market: str
    analysis_id: str
    analysis_revision: str
    evidence_set_id: str
    bar_revision: str
    requested_at: str
    candidate_id: str | None = None
    scan_run_id: str | None = None
    status: ScenarioEvaluationJobStatus = ScenarioEvaluationJobStatus.PENDING
    completed_at: str | None = None
    match_set: ScenarioMatchSet | None = None
    missing_capabilities: tuple[str, ...] = ()
    detail: str | None = None
    schema_version: str = SCHEMA_VERSION

    def __post_init__(self) -> None:
        if self.schema_version != SCHEMA_VERSION:
            raise ScenarioEvaluationJobError("unsupported scenario evaluation job schema")
        try:
            scenario_evaluation_job_path(Path("."), self.request_id)
        except ValueError as exc:
            raise ScenarioEvaluationJobError(str(exc)) from exc
        for name in (
            "actor", "symbol", "analysis_id", "analysis_revision", "evidence_set_id",
            "bar_revision",
        ):
            _text(getattr(self, name), name)
        if self.market not in {"KR", "US", "CRYPTO"}:
            raise ScenarioEvaluationJobError("unsupported market")
        _iso(self.requested_at, "requested_at")
        if bool(self.candidate_id) != bool(self.scan_run_id):
            raise ScenarioEvaluationJobError(
                "candidate_id and scan_run_id must be both present or both absent"
            )
        if self.candidate_id is not None:
            _text(self.candidate_id, "candidate_id")
            _text(self.scan_run_id, "scan_run_id")
        if len(set(self.missing_capabilities)) != len(self.missing_capabilities) or any(
            not isinstance(value, str) or not value.strip()
            for value in self.missing_capabilities
        ):
            raise ScenarioEvaluationJobError(
                "missing_capabilities must be unique non-empty strings"
            )
        if self.status is ScenarioEvaluationJobStatus.PENDING:
            if self.completed_at is not None or self.match_set is not None:
                raise ScenarioEvaluationJobError("PENDING job cannot contain terminal results")
            if self.missing_capabilities or self.detail is not None:
                raise ScenarioEvaluationJobError("PENDING job cannot contain rejection detail")
        else:
            _iso(self.completed_at, "completed_at")
        if self.status is ScenarioEvaluationJobStatus.SUCCEEDED:
            if self.match_set is None or self.missing_capabilities:
                raise ScenarioEvaluationJobError(
                    "SUCCEEDED job requires match_set without missing capabilities"
                )
        elif self.status in {
            ScenarioEvaluationJobStatus.REJECTED,
            ScenarioEvaluationJobStatus.FAILED,
        } and self.match_set is not None:
            raise ScenarioEvaluationJobError("rejected/failed job cannot contain match_set")
        if self.detail is not None and len(self.detail) > 300:
            raise ScenarioEvaluationJobError("detail exceeds 300 characters")

    def to_dict(self) -> dict[str, object]:
        return {
            "schema_version": self.schema_version,
            "request_id": self.request_id,
            "actor": self.actor,
            "symbol": self.symbol,
            "market": self.market,
            "analysis_id": self.analysis_id,
            "analysis_revision": self.analysis_revision,
            "evidence_set_id": self.evidence_set_id,
            "bar_revision": self.bar_revision,
            "requested_at": self.requested_at,
            "candidate_id": self.candidate_id,
            "scan_run_id": self.scan_run_id,
            "status": self.status.value,
            "completed_at": self.completed_at,
            "match_set": self.match_set.to_dict() if self.match_set is not None else None,
            "missing_capabilities": list(self.missing_capabilities),
            "detail": self.detail,
        }

    @classmethod
    def from_dict(cls, raw: object) -> ScenarioEvaluationJob:
        if not isinstance(raw, dict):
            raise ScenarioEvaluationJobError("scenario evaluation job must be an object")
        try:
            return cls(
                schema_version=raw.get("schema_version"),
                request_id=raw["request_id"],
                actor=raw["actor"],
                symbol=raw["symbol"],
                market=raw["market"],
                analysis_id=raw["analysis_id"],
                analysis_revision=raw["analysis_revision"],
                evidence_set_id=raw["evidence_set_id"],
                bar_revision=raw["bar_revision"],
                requested_at=raw["requested_at"],
                candidate_id=raw.get("candidate_id"),
                scan_run_id=raw.get("scan_run_id"),
                status=ScenarioEvaluationJobStatus(raw["status"]),
                completed_at=raw.get("completed_at"),
                match_set=(
                    parse_scenario_match_set(raw["match_set"])
                    if raw.get("match_set") is not None
                    else None
                ),
                missing_capabilities=tuple(raw.get("missing_capabilities", ())),
                detail=raw.get("detail"),
            )
        except (KeyError, TypeError, ValueError) as exc:
            if isinstance(exc, ScenarioEvaluationJobError):
                raise
            raise ScenarioEvaluationJobError(f"corrupt scenario evaluation job: {exc}") from exc


class ScenarioEvaluationJobStore:
    def __init__(self, state_dir: str | Path) -> None:
        self._state_dir = Path(state_dir)

    def load(self, request_id: str) -> ScenarioEvaluationJob | None:
        raw = read_json_state(scenario_evaluation_job_path(self._state_dir, request_id))
        if raw is JsonStateRead.MISSING:
            return None
        if raw is JsonStateRead.UNREADABLE:
            raise ScenarioEvaluationJobError(f"unreadable job: {request_id}")
        job = ScenarioEvaluationJob.from_dict(raw)
        if job.request_id != request_id:
            raise ScenarioEvaluationJobError("request_id does not match filename")
        return job

    def save(self, job: ScenarioEvaluationJob) -> ScenarioEvaluationJob:
        write_json(scenario_evaluation_job_path(self._state_dir, job.request_id), job.to_dict())
        return job

    def load_all(self) -> ScenarioEvaluationJobCatalog:
        root = scenario_evaluation_jobs_dir(self._state_dir)
        if not root.exists():
            return ScenarioEvaluationJobCatalog((), ())
        jobs: list[ScenarioEvaluationJob] = []
        errors: list[tuple[str, str]] = []
        for path in sorted(root.glob("*.json")):
            try:
                job = self.load(path.stem)
            except (OSError, ScenarioEvaluationJobError, ValueError) as exc:
                errors.append((path.name, str(exc)[:300]))
                continue
            if job is not None:
                jobs.append(job)
        return ScenarioEvaluationJobCatalog(
            tuple(sorted(jobs, key=lambda item: (item.requested_at, item.request_id))),
            tuple(errors),
        )

    def pending(self) -> tuple[ScenarioEvaluationJob, ...]:
        return tuple(
            job
            for job in self.load_all().jobs
            if job.status is ScenarioEvaluationJobStatus.PENDING
        )


def submit_scenario_evaluation(
    state_dir: str | Path,
    *,
    symbol: str,
    actor: str,
    analysis_id: str,
    analysis_revision: str,
    evidence_set_id: str,
    bar_revision: str,
    requested_at: str,
    candidate_id: str | None = None,
    scan_run_id: str | None = None,
    market: str = "KR",
    request_id: str | None = None,
) -> ScenarioEvaluationJob:
    job = ScenarioEvaluationJob(
        request_id=request_id or f"evaluate-{uuid.uuid4().hex}",
        actor=actor,
        symbol=symbol,
        market=market,
        analysis_id=analysis_id,
        analysis_revision=analysis_revision,
        evidence_set_id=evidence_set_id,
        bar_revision=bar_revision,
        requested_at=requested_at,
        candidate_id=candidate_id,
        scan_run_id=scan_run_id,
    )
    store = ScenarioEvaluationJobStore(state_dir)
    existing = store.load(job.request_id)
    if existing is not None:
        if existing != job:
            raise ScenarioEvaluationJobError(
                "request_id already exists with different payload"
            )
        return existing
    return store.save(job)


def _reject(
    store: ScenarioEvaluationJobStore,
    job: ScenarioEvaluationJob,
    *,
    completed_at: str,
    missing: tuple[str, ...],
    detail: str,
) -> ScenarioEvaluationJob:
    return store.save(replace(
        job,
        status=ScenarioEvaluationJobStatus.REJECTED,
        completed_at=completed_at,
        missing_capabilities=missing,
        detail=detail[:300],
    ))


def evaluate_scenario_job(
    state_dir: str | Path,
    *,
    request_id: str,
    analysis: dict[str, Any],
    candidate: CandidateItem | None,
    expires_at: str,
    strategy_revision: str,
    completed_at: str,
) -> ScenarioEvaluationJob:
    """Evaluate exact evidence or persist a reasoned rejection without synthetic levels."""
    store = ScenarioEvaluationJobStore(state_dir)
    job = store.load(request_id)
    if job is None:
        raise ScenarioEvaluationJobError(f"job not found: {request_id}")
    if job.status is not ScenarioEvaluationJobStatus.PENDING:
        return job
    _iso(expires_at, "expires_at")
    _iso(completed_at, "completed_at")
    identity = (
        analysis.get("symbol"),
        analysis.get("market"),
        analysis.get("analysis_id"),
        analysis.get("revision"),
        analysis.get("evidence_set_id"),
    )
    if identity != (
        job.symbol,
        job.market,
        job.analysis_id,
        job.analysis_revision,
        job.evidence_set_id,
    ):
        return _reject(
            store, job, completed_at=completed_at,
            missing=("exact_analysis_identity",),
            detail="analysis identity does not match request",
        )
    if candidate is None:
        return _reject(
            store, job, completed_at=completed_at,
            missing=(
                ("exact_candidate_identity",)
                if job.candidate_id is not None
                else ("candidate_evidence", "allowed_playbooks", "key_levels")
            ),
            detail="required scanner evidence is unavailable",
        )
    evidence = candidate.candidate_evidence
    if (
        evidence is None
        or job.candidate_id != evidence.candidate_id
        or job.scan_run_id != evidence.scan_run_id
        or evidence.symbol != job.symbol
        or evidence.bar_revision != job.bar_revision
    ):
        return _reject(
            store, job, completed_at=completed_at,
            missing=("exact_candidate_identity",),
            detail="candidate evidence does not match request",
        )
    # Bar identity + decision-time identity is the approval contract (SSOT =
    # check_analysis_candidate_consistency): the analysis must pin the candidate's bar set and sit
    # on the same trading day, not before the candidate's PIT cutoff.  The ``price_bars`` freshness
    # label is recorded in the detail and never gated on - the analysis worker is asynchronous by
    # contract, so demanding a LIVE (<= MARK_STALE_AFTER_SECONDS) mark *and* reuse of the scan's
    # pinned bars was unsatisfiable and rejected every candidate-pinned analysis.  ``bar identity``
    # is the *bar set*, not the id string: ``build_analysis_evaluation_document`` above resolved the
    # per-scan ``bar_set_id`` alias (DK-18 S10-b) before this comparison, so an analysis computed on
    # byte-identical bars is exact and one computed on different bars still is not.
    consistency = check_analysis_candidate_consistency(
        analysis,
        candidate_bar_revision=evidence.bar_revision,
        candidate_asof=evidence.pit_cutoff,
    )
    if not consistency.ok:
        return _reject(
            store, job, completed_at=completed_at,
            missing=("exact_bar_identity",),
            detail=(
                f"{consistency.reason} (code={consistency.code}, "
                f"price_bars={consistency.price_bars_health})"
            ),
        )
    expiry = datetime.fromisoformat(expires_at.replace("Z", "+00:00"))
    completion = datetime.fromisoformat(completed_at.replace("Z", "+00:00"))
    if expiry <= completion:
        return _reject(
            store,
            job,
            completed_at=completed_at,
            missing=("unexpired_candidate_evidence",),
            detail="candidate evidence is expired",
        )
    missing: list[str] = []
    if not candidate.allowed_playbooks:
        missing.append("allowed_playbooks")
    if not candidate.key_levels.to_dict():
        missing.append("key_levels")
    if missing:
        return _reject(
            store, job, completed_at=completed_at,
            missing=tuple(missing),
            detail="required matcher evidence is unavailable",
        )
    match_set = candidate.scenario_match_set or build_scenario_match_set(
        candidate,
        expires_at=expires_at,
        strategy_revision=_text(strategy_revision, "strategy_revision"),
    )
    if match_set is None:
        return _reject(
            store, job, completed_at=completed_at,
            missing=("scenario_match_set",),
            detail="matcher could not evaluate candidate evidence",
        )
    return store.save(replace(
        job,
        status=ScenarioEvaluationJobStatus.SUCCEEDED,
        completed_at=completed_at,
        match_set=match_set,
    ))


def build_analysis_evaluation_document(
    analysis: Any,
    *,
    candidate_bar_revision: str | None = None,
    load_bar_set: Callable[[str], ChartSeries | None] | None = None,
) -> dict[str, Any]:
    """Project one stored analysis into the exact identity contract used by evaluation.

    ``candidate_bar_revision``/``load_bar_set`` resolve the **bar_set_id alias** problem that made
    the approval consistency check unsatisfiable in production (DK-18 S10-b).  ``bar_set_id`` is
    hashed over the scan's wall-clock ``as_of`` as well as the bars, so every scan mints a fresh
    revision for a byte-identical bar set (2026-09-04 실측: 067290 의 731봉이 5개 revision).  The
    analysis worker pins the revision of the scan that requested it, runs asynchronously for hours,
    and ``CompanyAnalysisStore`` keeps one record per symbol - so the stored analysis always pinned
    an *older alias of the same bars* and string equality rejected it forever
    (``analysis_inexact_bar_revision_mismatch`` 137/151).

    When both revisions provably address the **same bar set**
    (:func:`trade.shared.contracts.chart_series.compare_bar_revisions`), the projection reports the
    candidate's alias so the identity comparison sees what is true - the two records were computed
    on the very same bars.  Nothing is invented: the alias is only applied after loading both
    revisions and finding every bar and every series identity field equal, the analysis's own
    revision is kept in ``analysis_bar_revision``, and an analysis that saw *different* bars
    (including a later completed bar - look-ahead) keeps its own revision and is rejected.
    """
    market = analysis.market_snapshot.to_dict() if analysis.market_snapshot is not None else None
    alias: dict[str, Any] | None = None
    if (
        isinstance(market, dict)
        and candidate_bar_revision is not None
        and load_bar_set is not None
    ):
        analysis_bar_revision = market.get("bar_revision")
        match = compare_bar_revisions(
            candidate_bar_revision, analysis_bar_revision, load_bar_set=load_bar_set,
        )
        market["analysis_bar_revision"] = analysis_bar_revision
        market["bar_revision_match"] = match.value
        if match is BarRevisionMatch.SAME_BAR_SET:
            market["bar_revision"] = candidate_bar_revision
        alias = {
            "candidate_bar_revision": candidate_bar_revision,
            "analysis_bar_revision": analysis_bar_revision,
            "match": match.value,
        }
    document = {
        "symbol": analysis.identity.symbol,
        "market": analysis.identity.market,
        "analysis_id": analysis.analysis_id,
        "revision": analysis.revision,
        "evidence_set_id": analysis.evidence.evidence_set_id,
        "quick": {
            "pit_cutoff": analysis.pit_cutoff,
            **({"reprocessing": analysis.reprocessing.to_dict()} if analysis.reprocessing is not None else {}),
            "market_snapshot": market,
            "section_health": [
                [item.section or item.source, item.health.value]
                for item in analysis.evidence.sections
            ],
        },
    }
    if alias is not None:
        document["bar_revision_alias"] = alias
    return document


def _find_exact_candidate(
    observe_dir: str | Path,
    *,
    candidate_id: str,
) -> tuple[CandidateItem, str, str] | None:
    """Resolve a pinned candidate ID across durable files; never join by symbol."""
    root = candidates_dir(observe_dir)
    if not root.exists():
        return None
    found: tuple[CandidateItem, str, str] | None = None
    for path in sorted(root.glob("*.json")):
        try:
            raw = read_json_or_none(path)
            if not isinstance(raw, dict):
                continue
            candidate_file = parse_candidate_file(raw)
        except (OSError, TypeError, ValueError):
            continue
        for item in candidate_file.candidates:
            evidence = item.candidate_evidence
            if evidence is None or evidence.candidate_id != candidate_id:
                continue
            resolved = (
                item,
                candidate_file.expires_at,
                evidence.feature_revision,
            )
            if found is not None and found != resolved:
                raise ScenarioEvaluationJobError(
                    "candidate_id resolves to conflicting durable payloads"
                )
            found = resolved
    return found


def run_scenario_evaluation_job(
    state_dir: str | Path,
    observe_dir: str | Path,
    *,
    request_id: str,
    completed_at: str,
) -> ScenarioEvaluationJob:
    """Load the exact durable analysis and process one request without provider calls."""
    store = ScenarioEvaluationJobStore(state_dir)
    job = store.load(request_id)
    if job is None:
        raise ScenarioEvaluationJobError(f"job not found: {request_id}")
    if job.status is not ScenarioEvaluationJobStatus.PENDING:
        return job
    analysis = CompanyAnalysisStore(observe_dir).load(job.market, job.symbol)
    if analysis is None:
        return _reject(
            store,
            job,
            completed_at=completed_at,
            missing=("company_analysis",),
            detail="company analysis is unavailable",
        )
    candidate_bundle = (
        _find_exact_candidate(observe_dir, candidate_id=job.candidate_id)
        if job.candidate_id is not None
        else None
    )
    candidate, expires_at, strategy_revision = (
        candidate_bundle
        if candidate_bundle is not None
        else (None, completed_at, "git:unavailable")
    )
    chart_store = ChartSeriesStore(observe_dir)
    return evaluate_scenario_job(
        state_dir,
        request_id=request_id,
        analysis=build_analysis_evaluation_document(
            analysis,
            candidate_bar_revision=job.bar_revision,
            load_bar_set=chart_store.load_by_id,
        ),
        candidate=candidate,
        expires_at=expires_at,
        strategy_revision=strategy_revision,
        completed_at=completed_at,
    )


__all__ = [
    "ScenarioEvaluationJob",
    "ScenarioEvaluationJobCatalog",
    "ScenarioEvaluationJobError",
    "ScenarioEvaluationJobStatus",
    "ScenarioEvaluationJobStore",
    "build_analysis_evaluation_document",
    "evaluate_scenario_job",
    "run_scenario_evaluation_job",
    "submit_scenario_evaluation",
]
