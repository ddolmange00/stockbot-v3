"""Close the durable queue -> analysis -> evaluation -> nomination Shadow loop.

The universe of this coordinator is the **scenario queue**, not the candidate directory.  The queue
is the entry authority (``.claude/rules/architecture.md``): it holds the exact scenario identity
(``scenario_id``/``scenario_revision``/``match_set_id``) that the approval manifest and the entry
gate join on, together with the immutable candidate snapshot the scanner embedded in it.

DK-18 S5-⑤ (root cause of the join that never once matched): every scan mints a fresh
``run_id`` (:func:`trade.shared.utils.provenance.new_run_id`), ``candidate_id`` is
``<run_id>:<symbol>``, and every ``scenario_id`` is derived from that candidate id - while the
durable candidate file of a (market, scan_mode, trading date) is rewritten **in place**.  Choosing
the evaluation universe by "newest candidate file per symbol" therefore produced rows for whichever
run happened to sit on disk, which is never guaranteed to be the run the queue anchored; the
approval join key (``scenario_id``) intersected in zero rows.  Reading the queue removes the
mismatch by construction: the row is created for the very scenario the queue is tracking.

This coordinator performs no provider calls and creates no synthetic research or price levels.  It
submits the existing analysis-worker contract when an exact candidate-pinned analysis is missing,
then only evaluates queue records whose stored analysis is exact for the pinned candidate under the
shared contract
:func:`trade.application.nominate_candidate.check_analysis_candidate_consistency`
(same bar set, same trading day, analysis not older than the scan cutoff).

DK-18 S10-b: "same bar set" is not "same ``bar_set_id`` string".  ``bar_set_id`` is hashed over the
scan's wall-clock ``as_of`` as well as the bars, so five scans of one session mint five ids for a
byte-identical 731-bar series (실측 2026-09-04, 067290), while the analysis worker - asynchronous by
contract, hours behind, and writing into a one-record-per-symbol store - can only ever have pinned an
earlier alias.  Equality of the id string was therefore unsatisfiable by construction and produced
``analysis_inexact_bar_revision_mismatch`` 137/151 with zero evaluation jobs.  The alias is resolved
by loading both revisions and comparing the bars themselves
(:func:`trade.shared.contracts.chart_series.compare_bar_revisions`) before the consistency check.
"""
from __future__ import annotations

import hashlib
import json
import math
from collections import Counter
from collections.abc import Callable
from dataclasses import dataclass
from datetime import datetime
from pathlib import Path
from typing import Any

from stockbot.analysis.analyze_symbol_jobs import (
    AnalyzeSymbolJob,
    AnalyzeSymbolJobStatus,
    AnalyzeSymbolJobStore,
    CandidateAnalysisPin,
    submit_analyze_symbol,
)
from stockbot.analysis.build_company_analysis import content_analysis_id
from stockbot.analysis.chart_series_store import ChartSeriesStore
from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
from stockbot.analysis.daily_analysis_basis import verify_completed_daily_derivation
from stockbot.analysis.evaluate_scenarios_jobs import (
    ScenarioEvaluationJobStatus,
    ScenarioEvaluationJobStore,
    build_analysis_evaluation_document,
    evaluate_scenario_job,
    submit_scenario_evaluation,
)
from stockbot.analysis.nominate_candidate import (
    ANALYSIS_CANDIDATE_CONSISTENCY_CONTRACT,
    AnalysisCandidateConsistency,
    EvaluationRequestState,
    ScenarioEvaluationStore,
    check_analysis_candidate_consistency,
    nominate_candidate,
)
from stockbot.scenario.scenario_queue import ScenarioQueueStore, ScenarioRecord, ScenarioState
from stockbot.shared.analysis_lake import AnalysisLakeUnavailable
from stockbot.shared.contracts.candidate_schema import CandidateItem
from stockbot.shared.contracts.chart_series import ChartSeries
from stockbot.shared.contracts.company_analysis import CompanyAnalysis, SupplySnapshot
from stockbot.shared.contracts.scenario_match import ScenarioMatchStatus
from stockbot.shared.paths import scenario_queue_path

SHADOW_PREMARKET_ACTOR = "shadow_premarket"
_REASON_SAMPLE_LIMIT = 3
_REASON_SAMPLE_CHARS = 120
_ACTIVE_EVALUATION_STATES = frozenset({
    EvaluationRequestState.REQUESTED,
    EvaluationRequestState.WATCHING,
    EvaluationRequestState.READY,
})
# DK-18 S5-⑤ requirement D: the durable queue state *is* the evaluation state.  A record the queue
# already confirmed as triggered is READY; every other pre-position record is being watched.
_TERMINAL_EVALUATION_STATES = frozenset({
    EvaluationRequestState.ENTERED,
    EvaluationRequestState.REJECTED,
    EvaluationRequestState.EXPIRED,
    EvaluationRequestState.INVALIDATED,
})
_SUPERSESSION_REASON = "superseded by newer exact candidate, analysis revision or consistency contract"
_QUEUE_STATE_TO_EVALUATION = {
    ScenarioState.WATCH: EvaluationRequestState.WATCHING,
    ScenarioState.APPROACH: EvaluationRequestState.WATCHING,
    ScenarioState.RETEST_ARMED: EvaluationRequestState.WATCHING,
    ScenarioState.IN_BAND: EvaluationRequestState.WATCHING,
    ScenarioState.TRIGGERED: EvaluationRequestState.READY,
}


@dataclass(frozen=True)
class PreparationReport:
    queue_records_read: int
    queue_records_evicted: int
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
    """One queue record projected onto the exact identity the approval join needs."""

    market: str
    candidate: CandidateItem
    playbook: str
    scenario_id: str
    scenario_revision: str
    match_set_id: str
    queue_expires_at: str
    strategy_revision: str
    evaluation_state: EvaluationRequestState


def _parse_iso(value: str) -> datetime:
    parsed = datetime.fromisoformat(value.replace("Z", "+00:00"))
    if parsed.tzinfo is None or parsed.utcoffset() is None:
        raise ValueError("timestamp must include timezone")
    return parsed


def _stable_id(prefix: str, payload: dict[str, Any]) -> str:
    encoded = json.dumps(payload, sort_keys=True, separators=(",", ":"))
    return f"{prefix}-{hashlib.sha256(encoded.encode()).hexdigest()[:24]}"


def _bundle_from_record(
    record: ScenarioRecord, *, completed_at: datetime, reasons: _ReasonLog,
) -> _CandidateBundle | None:
    """Project one live queue record, or explain why it cannot back an evaluation row.

    Only identity facts are read here - nothing is synthesized.  The embedded match set is the
    scanner's own output and :func:`trade.entry.scenario_queue._heal_embedded_hypothesis_identity`
    keeps the record's ``scenario_id``/``scenario_revision``/``match_set_id`` equal to it, so a
    disagreement means the record is a hybrid the approval layer would reject anyway.
    """
    candidate = record.candidate_view
    evidence = candidate.candidate_evidence
    match_set = candidate.scenario_match_set
    if evidence is None:
        reasons.add("queue_candidate_evidence_missing", detail=record.symbol)
        return None
    if match_set is None:
        reasons.add("queue_record_match_set_missing", detail=record.symbol)
        return None
    if evidence.symbol != record.symbol or match_set.symbol != record.symbol:
        reasons.add("queue_record_identity_mismatch", detail=f"{record.symbol}: symbol")
        return None
    outcomes = [
        outcome
        for outcome in match_set.outcomes
        if outcome.playbook == record.playbook
        and outcome.status is ScenarioMatchStatus.SUPPORTED
    ]
    if len(outcomes) != 1:
        reasons.add(
            "queue_record_playbook_unresolved",
            detail=f"{record.symbol}: {record.playbook} -> {len(outcomes)} supported",
        )
        return None
    outcome = outcomes[0]
    if (
        outcome.scenario_id != record.scenario_id
        or outcome.revision != record.scenario_revision
        or match_set.match_set_id != record.match_set_id
        or match_set.candidate_id != evidence.candidate_id
    ):
        reasons.add(
            "queue_record_identity_mismatch",
            detail=f"{record.symbol}: {record.scenario_id} vs {outcome.scenario_id}",
        )
        return None
    try:
        expiry = _parse_iso(record.expires_at)
    except ValueError as exc:
        reasons.add_exception("queue_record_expiry_unreadable", exc)
        return None
    if expiry <= completed_at:
        reasons.add("queue_records_expired", detail=f"{record.symbol}: {record.expires_at}")
        return None
    evaluation_state = _QUEUE_STATE_TO_EVALUATION.get(record.state)
    if evaluation_state is None:  # records_watching() is pre-position only; fail-closed boundary
        reasons.add("queue_record_state_not_pre_position", detail=str(record.state))
        return None
    return _CandidateBundle(
        market=evidence.market,
        candidate=candidate,
        playbook=record.playbook,
        scenario_id=record.scenario_id,
        scenario_revision=str(record.scenario_revision),
        match_set_id=str(record.match_set_id),
        queue_expires_at=record.expires_at,
        # The scanner stamps the code revision it produced the features with; the embedded match
        # set is authoritative here, so this value is provenance only (it never rebuilds a set).
        strategy_revision=evidence.feature_revision or "",
        evaluation_state=evaluation_state,
    )


def _queue_anchored_candidates(
    state_dir: str | Path, *, completed_at: datetime, reasons: _ReasonLog,
) -> tuple[int, int, tuple[_CandidateBundle, ...], frozenset[str]]:
    """Return (records read, evicted, bundles, every live queue scenario id).

    The last element is deliberately the ids of **all** live pre-position records, not only the
    bundled ones: a record dropped by a projection failure is still tracked by the queue, so its
    row must not be retired as "no longer tracked".
    """
    store = ScenarioQueueStore(scenario_queue_path(Path(state_dir)))
    records = store.records_watching()
    # A record that failed deserialization is silently dropped by the store; counting it keeps an
    # all-evicted read from reading as a genuinely empty queue.
    evicted = store.last_read_evicted()
    if evicted:
        reasons.add("queue_records_evicted", count=evicted)
    bundles: dict[str, _CandidateBundle] = {}
    for record in records:
        bundle = _bundle_from_record(record, completed_at=completed_at, reasons=reasons)
        if bundle is None:
            continue
        if bundle.scenario_id in bundles:
            reasons.add("queue_scenario_id_duplicated", detail=bundle.scenario_id)
            continue
        bundles[bundle.scenario_id] = bundle
    ordered = tuple(
        bundles[key]
        for key in sorted(
            bundles, key=lambda key: (bundles[key].candidate.symbol, bundles[key].playbook, key)
        )
    )
    return (
        len(records),
        evicted,
        ordered,
        frozenset(str(record.scenario_id) for record in records),
    )


def _memoized_bar_set_loader(
    store: ChartSeriesStore,
) -> Callable[[str], ChartSeries | None]:
    """Per-pass cache in front of ``load_by_id`` (a KR daily revision is a ~700-bar file)."""
    cache: dict[str, ChartSeries | None] = {}

    def load(bar_set_id: str) -> ChartSeries | None:
        if bar_set_id not in cache:
            try:
                cache[bar_set_id] = store.load_by_id(bar_set_id)
            except (OSError, TypeError, ValueError, AnalysisLakeUnavailable):
                # Unreadable/contract-violating revision is *unknown*, never "equal": the caller
                # maps a failed load to UNRESOLVED and the candidate stays rejected.
                cache[bar_set_id] = None
        return cache[bar_set_id]

    return load


def _analysis_consistency(
    analysis: Any,
    bundle: _CandidateBundle,
    *,
    load_bar_set: Callable[[str], ChartSeries | None],
) -> tuple[AnalysisCandidateConsistency, str | None]:
    """Judge one stored analysis against one queued candidate with the shared exactness contract.

    The second element is the bar-set verdict
    (:class:`trade.shared.contracts.chart_series.BarRevisionMatch`) so a rejection can say *why*
    the bars disagreed.  Without it every rejection read identically ("analysis bar revision does
    not match candidate bar revision") whether the analysis was on the same bars under another
    scan's alias, on genuinely different bars, or simply unreadable - which is why the 9/4 runner
    log could not distinguish the three.
    """
    evidence = bundle.candidate.candidate_evidence
    if evidence is None:
        return AnalysisCandidateConsistency(
            ok=False, code="CANDIDATE_EVIDENCE_MISSING", reason="candidate evidence is missing",
        ), None
    if analysis is None:
        return AnalysisCandidateConsistency(
            ok=False, code="COMPANY_ANALYSIS_MISSING", reason="company analysis is unavailable",
        ), None
    if (
        analysis.identity.market != bundle.market
        or analysis.identity.symbol != bundle.candidate.symbol
    ):
        return AnalysisCandidateConsistency(
            ok=False,
            code="ANALYSIS_IDENTITY_MISMATCH",
            reason="stored analysis identity does not match the candidate",
        ), None
    if not _analysis_content_verified(analysis):
        return AnalysisCandidateConsistency(
            ok=False, code="ANALYSIS_CONTENT_ID_MISMATCH",
            reason="stored analysis body does not match its content address",
        ), None
    document = build_analysis_evaluation_document(
        analysis,
        candidate_bar_revision=evidence.bar_revision,
        load_bar_set=load_bar_set,
    )
    alias = document.get("bar_revision_alias")
    return check_analysis_candidate_consistency(
        document,
        candidate_bar_revision=evidence.bar_revision,
        candidate_asof=evidence.pit_cutoff,
    ), (alias.get("match") if isinstance(alias, dict) else None)


def _analysis_identity(analysis: CompanyAnalysis) -> tuple[str, str, str]:
    return analysis.analysis_id, analysis.revision, analysis.evidence.evidence_set_id


def _analysis_content_verified(analysis: CompanyAnalysis) -> bool:
    body = {key: value for key, value in analysis.to_dict().items()
            if key not in {"analysis_id", "schema_version"}}
    return content_analysis_id(body) == analysis.analysis_id


def _evaluation_identity(bundle: _CandidateBundle, analysis: CompanyAnalysis) -> dict[str, str]:
    """Pin content and queue ownership; a generator revision is not a content revision."""
    evidence = bundle.candidate.candidate_evidence
    assert evidence is not None
    return {
        "analysis_consistency_contract": ANALYSIS_CANDIDATE_CONSISTENCY_CONTRACT,
        "market": bundle.market, "symbol": bundle.candidate.symbol,
        "candidate_id": evidence.candidate_id, "scan_run_id": evidence.scan_run_id,
        "bar_revision": evidence.bar_revision,
        "analysis_id": analysis.analysis_id, "analysis_revision": analysis.revision,
        "evidence_set_id": analysis.evidence.evidence_set_id,
        "scenario_id": bundle.scenario_id, "scenario_revision": bundle.scenario_revision,
        "match_set_id": bundle.match_set_id,
    }


def _completed_job_reason(
    job: AnalyzeSymbolJob, *, bundle: _CandidateBundle,
    current: CompanyAnalysis | None, analysis_store: CompanyAnalysisStore,
    load_bar_set: Callable[[str], ChartSeries | None], reasons: _ReasonLog,
) -> None:
    """Explain a terminal research job from its actual retained result.

    This only records why the exact candidate gate is still closed; it never
    republishes a result, retries a terminal job, or makes research approvable.
    """
    expected = (job.analysis_id, job.analysis_revision, job.evidence_set_id)
    detail = f"{job.symbol}: result={job.analysis_id} current={current.analysis_id if current else 'MISSING'}"
    try:
        result = analysis_store.load(job.market, job.symbol, analysis_id=job.analysis_id)
    except (OSError, TypeError, ValueError, AnalysisLakeUnavailable) as exc:
        reasons.add_exception("exact_analysis_job_result_unreadable", exc)
        return
    if result is None:
        reasons.add("exact_analysis_job_result_missing", detail=detail)
        return
    if (_analysis_identity(result) != expected
            or result.identity.symbol != job.symbol or result.identity.market != job.market
            or not _analysis_content_verified(result)):
        reasons.add("exact_analysis_job_result_identity_mismatch", detail=detail)
        return
    if current is None:
        reasons.add("exact_analysis_job_result_not_current", detail=detail)
        return
    if (current.identity.symbol != job.symbol or current.identity.market != job.market
            or not _analysis_content_verified(current)):
        reasons.add("exact_analysis_current_identity_mismatch", detail=detail)
        return
    if _analysis_identity(current) != expected:
        reasons.add("exact_analysis_job_succeeded_but_superseded", detail=detail)
        return
    snapshot = result.market_snapshot
    pin = job.candidate_pin
    source = snapshot.candidate_source if snapshot is not None else None
    basis = snapshot.daily_basis if snapshot is not None else None
    evidence = bundle.candidate.candidate_evidence
    if pin is not None and source is not None and basis is not None and evidence is not None:
        document = json.dumps(pin.to_dict(), sort_keys=True, ensure_ascii=False, separators=(",", ":"))
        fingerprint = "candidate_pin_" + hashlib.sha256(document.encode()).hexdigest()[:24]
        if (source.input_revision != fingerprint
                or (source.input_document is not None and source.input_document != document)
                or source.candidate_id != evidence.candidate_id
                or source.scan_run_id != evidence.scan_run_id
                or source.candidate_pit_cutoff != evidence.pit_cutoff
                or basis.source_bar_revision != evidence.bar_revision
                or basis.market != bundle.market):
            reasons.add("exact_analysis_job_candidate_input_mismatch", detail=detail)
            return
        if basis.status == "NOT_READY":
            reasons.add("exact_analysis_job_completed_daily_not_ready", detail=basis.blank_reason)
            return
        if snapshot.bar_revision != evidence.bar_revision:
            try:
                raw = load_bar_set(evidence.bar_revision)
                child = load_bar_set(snapshot.bar_revision)
                if raw is None or child is None:
                    reasons.add("exact_analysis_job_input_archive_unavailable", detail=detail)
                    return
                if raw.symbol != job.symbol or raw.market != job.market:
                    raise ValueError("original input archive has another instrument identity")
                verify_completed_daily_derivation(raw, child, basis)
            except (OSError, TypeError, ValueError, AnalysisLakeUnavailable) as exc:
                reasons.add_exception("exact_analysis_job_input_lineage_unverified", exc)
                return
            reasons.add("exact_analysis_job_completed_daily_input_differs", detail=(
                f"{job.symbol}: original={evidence.bar_revision} completed={snapshot.bar_revision}"
            ))
            return
    reasons.add("exact_analysis_job_succeeded_but_inexact", detail=detail)


def _submit_analysis_job(
    state_dir: str | Path,
    *,
    bundle: _CandidateBundle,
    reasons: _ReasonLog,
    current: CompanyAnalysis | None,
    analysis_store: CompanyAnalysisStore,
    load_bar_set: Callable[[str], ChartSeries | None],
) -> tuple[bool, bool]:
    """Submit (or re-resolve) the candidate-pinned analysis job.

    Returns ``(newly_submitted, retryable)`` where ``retryable`` means "a later pass can still make
    progress on this candidate".  A job that already reached a terminal status under the same
    deterministic request id is **not** retryable - resubmitting cannot change its outcome - and is
    reported with its own reason instead of being counted as pending work.
    """
    candidate = bundle.candidate
    evidence = candidate.candidate_evidence
    if evidence is None:
        return False, False
    if bundle.market != "KR":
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
        actor=SHADOW_PREMARKET_ACTOR,
        market=bundle.market,
        request_id=request_id,
        requested_at=evidence.pit_cutoff,
        candidate_pin=pin,
    )
    if job.status is AnalyzeSymbolJobStatus.SUCCEEDED:
        _completed_job_reason(
            job, bundle=bundle, current=current, analysis_store=analysis_store,
            load_bar_set=load_bar_set, reasons=reasons,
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
    scenario_id: str,
    candidate_id: str,
    analysis_id: str,
    analysis_revision: str,
    evidence_set_id: str,
    nomination_id: str,
    live_scenario_ids: frozenset[str],
    at: str,
) -> int:
    """Retire this symbol's rows that the queue no longer backs, or that duplicate this scenario.

    Two rules, both required by the queue-anchored universe:

    * A row whose ``scenario_id`` is **not in the live queue** describes a scenario nobody tracks
      any more (re-intake replaced the record), so it is superseded.
    * A row for **this** scenario on a different candidate/analysis revision must retire, otherwise
      the ledger would hold two rows for one ``scenario_id`` and the approval join - which requires
      exactly one - would exclude the scenario entirely (EVALUATION_IDENTITY_COUNT_MISMATCH).

    Symbol-level invalidation alone was correct only while the universe held one candidate per
    symbol; the queue can hold several scenarios per symbol from different scan runs, and blanket
    retirement would kill live siblings.
    """
    store = ScenarioEvaluationStore(state_dir)
    changed = 0
    for request in store.load_all().requests:
        if (
            request.actor != SHADOW_PREMARKET_ACTOR
            or request.symbol != symbol
            or request.state not in _ACTIVE_EVALUATION_STATES
        ):
            continue
        superseded = request.scenario_id not in live_scenario_ids
        duplicate = request.scenario_id == scenario_id and (
            request.request_id != nomination_id
            or request.candidate_id != candidate_id
            or request.analysis_id != analysis_id
            or request.analysis_revision != analysis_revision
            or request.evidence_set_id != evidence_set_id
            or request.pinned_analysis is None
            or request.pinned_analysis.get("analysis_consistency_contract") != ANALYSIS_CANDIDATE_CONSISTENCY_CONTRACT
        )
        if not (superseded or duplicate):
            continue
        store.transition(
            request.request_id,
            EvaluationRequestState.INVALIDATED,
            at=at,
            reason=(
                "scenario is no longer tracked by the queue"
                if superseded
                else _SUPERSESSION_REASON
            ),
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
    """Prepare exact evaluation rows for the scenarios the queue is actually tracking."""
    completed = _parse_iso(completed_at)
    reasons = _ReasonLog()
    records_read, evicted, bundles, live_scenario_ids = _queue_anchored_candidates(
        state_dir, completed_at=completed, reasons=reasons,
    )
    analysis_submitted = evaluation_submitted = evaluation_succeeded = 0
    retryable_candidates = 0
    nominations_created = nominations_reused = invalidated = 0
    analysis_store = CompanyAnalysisStore(observe_dir)
    evaluation_job_store = ScenarioEvaluationJobStore(state_dir)
    nomination_store = ScenarioEvaluationStore(state_dir)
    # Read historical decisions independently of the request-id algorithm. Changing content or
    # policy must not reopen an entered/rejected/expired/user-cancelled original scenario.
    catalog = nomination_store.load_all()
    terminal_origins = set()
    for row in catalog.requests:
        if (row.actor == SHADOW_PREMARKET_ACTOR
                and row.state in _TERMINAL_EVALUATION_STATES
                and not (row.state is EvaluationRequestState.INVALIDATED
                         and row.timeline[-1].reason == _SUPERSESSION_REASON)):
            terminal_origins.add((row.symbol, row.candidate_id, row.scan_run_id,
                                  row.scenario_id, row.scenario_revision, row.bar_revision))
    # One memoized reader for the whole pass: each candidate compares two revisions and projects
    # the analysis document up to three times, and a KR daily revision is a ~700-bar file.
    load_bar_set = _memoized_bar_set_loader(ChartSeriesStore(observe_dir))

    for bundle in bundles:
        candidate = bundle.candidate
        evidence = candidate.candidate_evidence
        if evidence is None:  # guarded by the loader; retained as a local fail-closed boundary
            reasons.add("queue_candidate_evidence_missing")
            continue
        if catalog.errors:
            reasons.add("nomination_history_unreadable", detail=catalog.errors[0][1])
            continue
        origin = (candidate.symbol, evidence.candidate_id, evidence.scan_run_id,
                  bundle.scenario_id, bundle.scenario_revision, evidence.bar_revision)
        if origin in terminal_origins:
            reasons.add("nomination_row_is_terminal", detail=candidate.symbol)
            continue
        try:
            analysis = analysis_store.load(bundle.market, candidate.symbol)
        except (OSError, TypeError, ValueError, AnalysisLakeUnavailable) as exc:
            reasons.add_exception("company_analysis_unreadable", exc)
            continue
        consistency, bar_match = _analysis_consistency(
            analysis, bundle, load_bar_set=load_bar_set,
        )
        if not consistency.ok:
            if analysis is None:
                reasons.add("company_analysis_missing")
            else:
                reasons.add(
                    f"analysis_inexact_{consistency.code.lower()}",
                    detail=(
                        f"{candidate.symbol}: {consistency.reason} "
                        f"(bars={bar_match}, price_bars={consistency.price_bars_health})"
                    ),
                )
            try:
                submitted, retryable = _submit_analysis_job(
                    state_dir, bundle=bundle, reasons=reasons,
                    current=analysis, analysis_store=analysis_store, load_bar_set=load_bar_set,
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
        identity = _evaluation_identity(bundle, analysis)
        request_id = _stable_id("auto-evaluate", identity)
        existing_job = evaluation_job_store.load(request_id)
        try:
            if existing_job is None:
                job = submit_scenario_evaluation(
                    state_dir,
                    symbol=candidate.symbol,
                    actor=SHADOW_PREMARKET_ACTOR,
                    analysis_id=analysis.analysis_id,
                    analysis_revision=analysis.revision,
                    evidence_set_id=analysis.evidence.evidence_set_id,
                    bar_revision=evidence.bar_revision,
                    requested_at=evidence.pit_cutoff,
                    candidate_id=evidence.candidate_id,
                    scan_run_id=evidence.scan_run_id,
                    market=bundle.market,
                    request_id=request_id,
                )
                evaluation_submitted += 1
            else:
                expected_identity = (
                    candidate.symbol,
                    bundle.market,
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
            # The queue record carries the exact candidate snapshot the scenario was built from, so
            # the evaluator is handed that snapshot directly.  Re-resolving the candidate id from
            # the durable files (``run_scenario_evaluation_job``) rejects every record whose scan
            # run has since been overwritten in place - which is what produced the live
            # ``exact_candidate_identity`` rejections.
            job = evaluate_scenario_job(
                state_dir,
                request_id=job.request_id,
                analysis=build_analysis_evaluation_document(
                    analysis,
                    candidate_bar_revision=evidence.bar_revision,
                    load_bar_set=load_bar_set,
                ),
                candidate=candidate,
                expires_at=bundle.queue_expires_at,
                strategy_revision=bundle.strategy_revision,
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
        outcome = next(
            (
                item
                for item in job.match_set.outcomes
                if item.scenario_id == bundle.scenario_id
                and item.status is ScenarioMatchStatus.SUPPORTED
            ),
            None,
        )
        if outcome is None:
            # The evaluated set no longer supports the scenario the queue is tracking; creating a
            # row for a different scenario id would recreate the very mismatch this loop exists to
            # remove.
            reasons.add(
                "evaluated_set_lost_queued_scenario",
                detail=f"{candidate.symbol}: {bundle.scenario_id}",
            )
            continue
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
        analysis_document = build_analysis_evaluation_document(
            analysis,
            candidate_bar_revision=evidence.bar_revision,
            load_bar_set=load_bar_set,
        )
        nomination_id = _stable_id("auto-evaluation", identity)
        existing = nomination_store.load(nomination_id)
        if existing is not None:
            if (
                existing.candidate_id != evidence.candidate_id
                or existing.scan_run_id != evidence.scan_run_id
                or existing.symbol != candidate.symbol
                or existing.analysis_id != analysis.analysis_id
                or existing.analysis_revision != analysis.revision
                or existing.evidence_set_id != analysis.evidence.evidence_set_id
                or existing.bar_revision != evidence.bar_revision
                or existing.scenario_id != bundle.scenario_id
                or existing.scenario_revision != bundle.scenario_revision
                or existing.match_set_id != job.match_set.match_set_id
            ):
                raise ValueError("deterministic nomination id collision")
            if existing.state in _TERMINAL_EVALUATION_STATES:
                # The deterministic id cannot produce a second row, so a terminal row means this
                # scenario stays outside the approval universe until a new revision arrives.  Say
                # so instead of reporting it as reused work.
                reasons.add(
                    "nomination_row_is_terminal",
                    detail=f"{candidate.symbol}: {existing.state.value}",
                )
                continue
            nominations_reused += 1
        else:
            try:
                nominate_candidate(
                    state_dir,
                    candidate=candidate_payload,
                    analysis=analysis_document,
                    scenario_id=bundle.scenario_id,
                    expected_analysis_revision=analysis.revision,
                    actor=SHADOW_PREMARKET_ACTOR,
                    now=completed,
                    request_id=nomination_id,
                    initial_state=bundle.evaluation_state,
                )
            except (OSError, TypeError, ValueError) as exc:
                reasons.add_exception("nomination_failed", exc)
                continue
            nominations_created += 1
        # Persist the replacement first. A failed create must leave the old pinned judgment
        # intact; if retirement is interrupted, two active rows fail the approval join closed.
        invalidated += _invalidate_previous_nominations(
            state_dir, symbol=candidate.symbol, scenario_id=bundle.scenario_id,
            candidate_id=evidence.candidate_id, analysis_id=analysis.analysis_id,
            analysis_revision=analysis.revision, evidence_set_id=analysis.evidence.evidence_set_id,
            nomination_id=nomination_id, live_scenario_ids=live_scenario_ids, at=completed_at,
        )

    return PreparationReport(
        queue_records_read=records_read,
        queue_records_evicted=evicted,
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


__all__ = ["SHADOW_PREMARKET_ACTOR", "PreparationReport", "prepare_shadow_evaluations"]
