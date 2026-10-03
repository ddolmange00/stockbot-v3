"""Revision-pinned, Shadow-only approval and FIRST_VALID_WINS claim ledger.

This module has no broker or order capability.  It proves the exact current scenario queue and
evaluation ledgers, publishes a deterministic allow-list, and is consumed only before ShadowBook
creates new counterfactual exposure.

2026-09-14 (owner: "장전에 llm이 종목 선정하는걸 없애고 스캔 후보 결과들을 자체 로직으로 점수화"): the
premarket LLM selection is gone.  The operational selection is **every eligible scenario** of the
exact universe in scanner candidate-rank order (``selection_source=DETERMINISTIC_RULE``,
``selection_rule=OPERATIONAL_SELECTION_RULE``).  Two scenarios of one symbol both stay in the
manifest; simultaneous exposure is prevented by the symbol-level claim ledger, not by selection.
Legacy ``LLM_SELECTED`` / ``DETERMINISTIC_FALLBACK`` source labels keep their lineage.
New exposure additionally requires the current consistency
contract and frozen analysis proof; old documents without that proof remain historical records.
"""

from __future__ import annotations

import contextlib
import hashlib
import json
import uuid
from collections.abc import Mapping, Sequence
from copy import deepcopy
from dataclasses import dataclass
from datetime import UTC, datetime, timedelta
from pathlib import Path
from typing import Any, Protocol

from stockbot.analysis.nominate_candidate import (
    ANALYSIS_CANDIDATE_CONSISTENCY_CONTRACT,
    TERMINAL_EVALUATION_STATES,
    EvaluationRequestState,
    ScenarioEvaluationRequest,
    ScenarioEvaluationStore,
    check_analysis_candidate_consistency,
)
from stockbot.scenario.scenario_queue import ScenarioQueueStore, ScenarioRecord
from stockbot.shared.contracts.candidate_schema import CandidateItem
from stockbot.shared.contracts.scenario_match import ScenarioMatchStatus
from stockbot.shared.contracts.shadow_comparison import (
    LLM_STATUS_NOT_CALLED,
    SELECTION_SOURCE_DETERMINISTIC_RULE,
    SELECTION_SOURCE_LLM,
    SELECTION_SOURCES,
    ShadowComparisonArm,
    shadow_comparison_arm,
)
from stockbot.shared.paths import (
    scenario_queue_path,
    shadow_approval_claims_path,
    shadow_approval_manifest_path,
)
from stockbot.shared.utils.atomic_json import JsonStateRead, read_json_state, write_json
from stockbot.shared.utils.file_lock import try_lock_exclusive, unlock
from stockbot.strategies.strategy_spec import resolve_strategy

MANIFEST_SCHEMA = "approved_shadow_scenario_manifest.v1"
CLAIMS_SCHEMA = "shadow_scenario_claims.v1"
COMPARISON_SCHEMA = "shadow_selection_comparison.v1"
_TERMINAL_EVAL_STATE_VALUES = frozenset(state.value for state in TERMINAL_EVALUATION_STATES)

# 선택 출처 어휘(SELECTION_SOURCE_*·LLM_STATUS_*)는 KR/US 공통 SSOT =
# ``stockbot.shared.contracts.shadow_comparison``.
#
# 운영 선정 규칙 revision. 적격 모수 **전부**를 스캐너 candidate rank 오름차순(동률은 symbol·playbook·
# scenario_id)으로 — 상한·종목 중복 제거 없음. 점수는 새로 만들지 않는다: rank 는 스캐너
# ``stockbot.strategies.ranking.candidate_ranker.rank`` 의 ``context_score`` 순위다. 규칙을 바꾸면 revision 을
# 올린다(계보·코호트가 규칙 단위로 갈린다 — v1 = 상한 5·종목당 1 의 LLM 시절 fallback 규칙).
OPERATIONAL_SELECTION_RULE = "eligible_all_candidate_rank_asc_then_symbol_playbook_scenario.v2"
NOT_SELECTED_SELECTION_RULE = "eligible_universe_minus_operational_selection.v2"


class ShadowApprovalError(ValueError):
    """A Shadow selection cannot be proven against exact current scenario facts."""


class ShadowLedgerError(ShadowApprovalError):
    """The durable queue/evaluation ledgers could not be read or trusted.

    A publication that raises this (or any error) is revoked fail-closed by the caller: an unknown
    universe must never be read as "no eligible scenario".
    """


def _aware(value: object, field: str) -> datetime:
    if not isinstance(value, str) or not value:
        raise ShadowApprovalError(f"{field} is required")
    try:
        parsed = datetime.fromisoformat(value.replace("Z", "+00:00"))
    except ValueError as exc:
        raise ShadowApprovalError(f"{field} must be an ISO datetime") from exc
    if parsed.tzinfo is None:
        raise ShadowApprovalError(f"{field} must be timezone-aware")
    return parsed.astimezone(UTC)


def _text(value: object, field: str) -> str:
    if not isinstance(value, str) or not value.strip():
        raise ShadowApprovalError(f"{field} is required")
    return value.strip()


def _state_value(value: object) -> str:
    return str(getattr(value, "value", value))


@dataclass(frozen=True)
class ShadowScenarioIdentity:
    scenario_id: str
    scenario_revision: str
    candidate_id: str
    scan_run_id: str
    match_set_id: str
    symbol: str
    playbook: str
    strategy_id: str
    bar_revision: str
    valid_until: str

    def __post_init__(self) -> None:
        for field in (
            "scenario_id",
            "scenario_revision",
            "candidate_id",
            "scan_run_id",
            "match_set_id",
            "symbol",
            "playbook",
            "strategy_id",
            "bar_revision",
        ):
            _text(getattr(self, field), field)
        normalized = _aware(self.valid_until, "valid_until").isoformat()
        object.__setattr__(self, "valid_until", normalized)

    def to_dict(self) -> dict[str, str]:
        return {
            "scenario_id": self.scenario_id,
            "scenario_revision": self.scenario_revision,
            "candidate_id": self.candidate_id,
            "scan_run_id": self.scan_run_id,
            "match_set_id": self.match_set_id,
            "symbol": self.symbol,
            "playbook": self.playbook,
            "strategy_id": self.strategy_id,
            "bar_revision": self.bar_revision,
            "valid_until": self.valid_until,
        }


def shadow_identity_for_candidate(
    candidate: CandidateItem,
    playbook: str,
) -> ShadowScenarioIdentity:
    """Read the exact lineage embedded by the scanner; never synthesize an ID."""
    evidence = candidate.candidate_evidence
    match_set = candidate.scenario_match_set
    if evidence is None or match_set is None:
        raise ShadowApprovalError("candidate exact lineage is missing")
    if (
        match_set.candidate_id != evidence.candidate_id
        or match_set.scan_run_id != evidence.scan_run_id
        or match_set.symbol != candidate.symbol
    ):
        raise ShadowApprovalError("candidate and match-set identity mismatch")
    matches = [
        outcome
        for outcome in match_set.outcomes
        if outcome.playbook == playbook and outcome.status is ScenarioMatchStatus.SUPPORTED
    ]
    if len(matches) != 1:
        raise ShadowApprovalError("playbook does not resolve to one supported scenario")
    outcome = matches[0]
    if outcome.strategy_id is None:
        raise ShadowApprovalError("supported scenario strategy identity is missing")
    return ShadowScenarioIdentity(
        scenario_id=outcome.scenario_id,
        scenario_revision=outcome.revision,
        candidate_id=evidence.candidate_id,
        scan_run_id=evidence.scan_run_id,
        match_set_id=match_set.match_set_id,
        symbol=candidate.symbol,
        playbook=outcome.playbook,
        strategy_id=outcome.strategy_id,
        bar_revision=evidence.bar_revision,
        valid_until=outcome.valid_until,
    )


def _record_identity(record: ScenarioRecord) -> dict[str, str]:
    evidence = record.candidate_view.candidate_evidence
    spec = resolve_strategy(record.playbook) if record.playbook else None
    if evidence is None or spec is None:
        raise ShadowApprovalError("queue record exact identity is missing")
    identity = {
        "scenario_id": _text(record.scenario_id, "scenario_id"),
        "scenario_revision": _text(record.scenario_revision, "scenario_revision"),
        "candidate_id": _text(evidence.candidate_id, "candidate_id"),
        "scan_run_id": _text(evidence.scan_run_id, "scan_run_id"),
        "match_set_id": _text(record.match_set_id, "match_set_id"),
        "symbol": _text(record.symbol, "symbol"),
        "playbook": _text(record.playbook, "playbook"),
        "strategy_id": _text(spec.strategy_id, "strategy_id"),
        "bar_revision": _text(evidence.bar_revision, "bar_revision"),
    }
    if isinstance(record.candidate_view, CandidateItem):
        embedded = shadow_identity_for_candidate(record.candidate_view, record.playbook)
        embedded_identity = {
            key: value for key, value in embedded.to_dict().items() if key != "valid_until"
        }
        if embedded_identity != identity:
            raise ShadowApprovalError("queue record and embedded scenario identity mismatch")
    return identity


def _evaluation_identity(evaluation: ScenarioEvaluationRequest) -> dict[str, str]:
    return {
        field: _text(getattr(evaluation, field), field)
        for field in (
            "scenario_id",
            "scenario_revision",
            "candidate_id",
            "scan_run_id",
            "match_set_id",
            "symbol",
            "playbook",
            "bar_revision",
        )
    }


def _canonical_id(payload: Mapping[str, Any]) -> str:
    encoded = json.dumps(payload, ensure_ascii=False, sort_keys=True, separators=(",", ":"))
    return "shadow-approval-" + hashlib.sha256(encoded.encode()).hexdigest()[:24]


# ``generated_at_utc`` is a *publication* timestamp, not content: the retry loop republishes the
# same selection every ``SHADOW_LLM_PLAN_RETRY_SEC`` seconds (key name kept from the LLM era), and
# folding the clock into the id rotated it on every pass.  The claim ledger keys on the manifest id, so a rotating id erased the
# COMMITTED claims every 30s and broke the "manifest membership is a one-shot authorization"
# invariant (``observe_loop`` shadow entry).  Every other field - including ``expires_at`` and the
# whole selection - stays inside the digest, so tampering is still detected.
_MANIFEST_ID_EXCLUDED_FIELDS = ("manifest_id", "generated_at_utc")


def _manifest_id(body: Mapping[str, Any]) -> str:
    return _canonical_id(
        {key: value for key, value in body.items() if key not in _MANIFEST_ID_EXCLUDED_FIELDS}
    )


@dataclass(frozen=True)
class _JoinedScenario:
    """One scenario proven identical across the queue and the evaluation ledger."""

    identity: dict[str, str]
    record: ScenarioRecord
    record_expiry: datetime
    evaluation: ScenarioEvaluationRequest
    evaluation_expiry: datetime
    evidence_set_id: str
    candidate_rank: int

    def to_row(self) -> dict[str, Any]:
        return {
            **self.identity,
            "valid_until": self.evaluation_expiry.isoformat(),
            "queue_expires_at": self.record_expiry.isoformat(),
            "evidence_set_id": self.evidence_set_id,
            "candidate_rank": self.candidate_rank,
            "analysis_id": self.evaluation.analysis_id,
            "analysis_revision": self.evaluation.analysis_revision,
            "analysis_proof": deepcopy(self.evaluation.pinned_analysis),
            "candidate_asof": self.evaluation.price_asof,
            "evaluation_created_at": self.evaluation.created_at,
            "evaluation_state_observed_at": self.evaluation.timeline[-1].at,
        }


def _join_scenario_lineage(
    scenario_id: str,
    *,
    record_map: Mapping[str, Sequence[ScenarioRecord]],
    evaluation_map: Mapping[str, Sequence[ScenarioEvaluationRequest]],
    now_utc: datetime,
) -> tuple[_JoinedScenario | None, str | None, int]:
    """Join one queue record to one evaluation row on ``scenario_id`` (single definition).

    This is the **only** place the queue -> evaluation join is expressed; the eligible universe is
    the set of scenarios this join accepts.

    Returns ``(joined, failure_code, weight)``; ``weight`` is how many records the failing code
    describes, so a duplicated queue identity is not undercounted as one exclusion.
    """
    matching_records = list(record_map.get(scenario_id, ()))
    if len(matching_records) != 1:
        return None, "QUEUE_IDENTITY_COUNT_MISMATCH", max(len(matching_records), 1)
    record = matching_records[0]
    try:
        identity = _record_identity(record)
        record_expiry = _aware(record.expires_at, "queue expires_at")
    except ShadowApprovalError:
        return None, "QUEUE_IDENTITY_INVALID", 1
    if now_utc >= record_expiry:
        return None, "QUEUE_EXPIRED", 1

    matching_evaluations = list(evaluation_map.get(scenario_id, ()))
    # Retired rows are retained history, not a second current approval. Keep every nonterminal
    # row in the ambiguity check: two active/pending rows must still refuse the whole scenario.
    current_evaluations = [item for item in matching_evaluations
        if _state_value(item.state) not in _TERMINAL_EVAL_STATE_VALUES]
    if current_evaluations:
        matching_evaluations = current_evaluations
    if len(matching_evaluations) != 1:
        return None, "EVALUATION_IDENTITY_COUNT_MISMATCH", 1
    evaluation = matching_evaluations[0]
    if _state_value(evaluation.state) not in {
        EvaluationRequestState.WATCHING.value,
        EvaluationRequestState.READY.value,
    }:
        return None, "EVALUATION_STATE_INELIGIBLE", 1
    expected_eval = {key: value for key, value in identity.items() if key != "strategy_id"}
    try:
        if _evaluation_identity(evaluation) != expected_eval:
            return None, "EVALUATION_IDENTITY_MISMATCH", 1
        evaluation_expiry = _aware(evaluation.valid_until, "evaluation valid_until")
        evidence_set_id = _text(evaluation.evidence_set_id, "evidence_set_id")
    except ShadowApprovalError:
        return None, "EVALUATION_IDENTITY_INVALID", 1
    if now_utc >= evaluation_expiry:
        return None, "EVALUATION_EXPIRED", 1
    proof = getattr(evaluation, "pinned_analysis", None)
    if not isinstance(proof, dict):
        return None, "EVALUATION_ANALYSIS_PROOF_MISSING", 1
    if not isinstance(proof.get("quick"), dict) or "pit_cutoff" not in proof["quick"]:
        return None, "EVALUATION_ANALYSIS_PROOF_MISSING", 1
    if proof.get("analysis_consistency_contract") != ANALYSIS_CANDIDATE_CONSISTENCY_CONTRACT:
        return None, "EVALUATION_ANALYSIS_PROOF_POLICY_MISMATCH", 1
    try:
        if any(proof.get(key) != value for key, value in {
            "symbol": evaluation.symbol, "analysis_id": evaluation.analysis_id,
            "revision": evaluation.analysis_revision, "evidence_set_id": evidence_set_id,
        }.items()):
            return None, "EVALUATION_ANALYSIS_PROOF_IDENTITY_MISMATCH", 1
        candidate_at = _aware(record.candidate_view.candidate_evidence.pit_cutoff, "candidate cutoff")
        if _aware(evaluation.price_asof, "evaluation candidate as-of") != candidate_at:
            return None, "EVALUATION_CANDIDATE_CLOCK_MISMATCH", 1
        created = _aware(evaluation.created_at, "evaluation created_at")
        transition = _aware(evaluation.timeline[-1].at, "evaluation state observed_at")
        if created > now_utc or transition > now_utc or candidate_at > created:
            return None, "EVALUATION_NOT_AVAILABLE", 1
        if transition < created:
            return None, "EVALUATION_STATE_CLOCK_INVALID", 1
        consistency = check_analysis_candidate_consistency(
            proof, candidate_bar_revision=evaluation.bar_revision,
            candidate_asof=evaluation.price_asof,
        )
    except (AttributeError, IndexError, TypeError, ValueError):
        return None, "EVALUATION_ANALYSIS_PROOF_INVALID", 1
    if not consistency.ok:
        return None, f"EVALUATION_{consistency.code}", 1
    rank = getattr(record.candidate_view, "rank", None)
    if not isinstance(rank, int) or isinstance(rank, bool) or rank < 1:
        return None, "CANDIDATE_RANK_INVALID", 1
    return (
        _JoinedScenario(
            identity=identity,
            record=record,
            record_expiry=record_expiry,
            evaluation=evaluation,
            evaluation_expiry=evaluation_expiry,
            evidence_set_id=evidence_set_id,
            candidate_rank=rank,
        ),
        None,
        1,
    )


def _by_scenario_id(items: Sequence[Any]) -> dict[str, list[Any]]:
    grouped: dict[str, list[Any]] = {}
    for item in items:
        grouped.setdefault(str(item.scenario_id), []).append(item)
    return grouped


def _comparison_universe(
    records: Sequence[ScenarioRecord],
    evaluations: Sequence[ScenarioEvaluationRequest],
    *,
    now_utc: datetime,
    evicted_queue_records: int = 0,
) -> tuple[list[dict[str, Any]], list[datetime], dict[str, int]]:
    """Build the exact eligible universe (the operational selection is all of it).

    A malformed row must not revoke the other eligible scenarios. It is excluded with an explicit
    reason count, while every included row is pinned to one queue record and one current evaluation.
    """
    record_map = _by_scenario_id(records)
    evaluation_map = _by_scenario_id(evaluations)

    rows: list[dict[str, Any]] = []
    expiries: list[datetime] = []
    excluded: dict[str, int] = {}
    if evicted_queue_records:
        # A queue record that failed deserialization never reaches ``records``; counting it keeps a
        # shrunken universe from reading as "the queue simply had fewer scenarios".
        excluded["QUEUE_RECORDS_EVICTED"] = int(evicted_queue_records)

    for scenario_id in sorted(record_map):
        joined, failure, weight = _join_scenario_lineage(
            scenario_id,
            record_map=record_map,
            evaluation_map=evaluation_map,
            now_utc=now_utc,
        )
        if joined is None:
            excluded[str(failure)] = excluded.get(str(failure), 0) + weight
            continue
        rows.append(joined.to_row())
        expiries.extend((joined.record_expiry, joined.evaluation_expiry))

    rows.sort(
        key=lambda row: (
            row["candidate_rank"],
            row["symbol"],
            row["playbook"],
            row["scenario_id"],
        )
    )
    return rows, expiries, dict(sorted(excluded.items()))


def _operational_selection(
    eligible_rows: Sequence[Mapping[str, Any]],
) -> tuple[list[dict[str, Any]], list[datetime]]:
    """Select **every** eligible scenario in the universe order (:data:`OPERATIONAL_SELECTION_RULE`).

    No cap and no per-symbol de-duplication: a second scenario of the same symbol stays in the
    manifest so it can be claimed once the first scenario's claim is released or expires.  The
    symbol-level claim ledger (:meth:`ShadowApprovalGate.reserve`) is what prevents two concurrent
    exposures of one symbol, and exposure caps live in the book/risk layer - not in selection.
    """
    selected: list[dict[str, Any]] = []
    expiries: list[datetime] = []
    for priority, row in enumerate(eligible_rows, 1):
        # ``queue_expires_at`` stays on the row: both gates enforce the row's own expiry.
        entry = dict(row)
        entry["priority"] = priority
        selected.append(entry)
        expiries.append(_aware(row.get("valid_until"), "valid_until"))
        expiries.append(_aware(row.get("queue_expires_at"), "queue_expires_at"))
    return selected, expiries


def _comparison_manifest(
    eligible_rows: Sequence[Mapping[str, Any]],
    *,
    selected_scenario_ids: set[str],
    excluded_reasons: Mapping[str, int],
) -> dict[str, Any]:
    canonical_rows = [dict(row) for row in eligible_rows]
    encoded = json.dumps(
        canonical_rows,
        ensure_ascii=False,
        sort_keys=True,
        separators=(",", ":"),
    )
    universe_fingerprint = "shadow-universe-" + hashlib.sha256(encoded.encode()).hexdigest()[:24]
    # The baseline arm is the counterfactual "what the operational rule would run" over the same
    # universe, so it uses the same rule (every eligible scenario).
    baseline_rows = canonical_rows
    not_selected_rows = [
        dict(row) for row in canonical_rows if row["scenario_id"] not in selected_scenario_ids
    ]
    baseline_ids = {str(row["scenario_id"]) for row in baseline_rows}
    not_selected_ids = {str(row["scenario_id"]) for row in not_selected_rows}
    # 정직한 표본 수: 같은 선택 집합을 두 book 으로 발행하면 n=1 을 n=2 로 보이게 한다. 붕괴는 출처가
    # 아니라 **실제 선택 집합**을 비교해 판정한다(운영 선택이 모수의 부분집합이면 비교 팔은 산다).
    baseline_collapsed = bool(baseline_ids) and baseline_ids == selected_scenario_ids
    not_selected_collapsed = (
        not baseline_collapsed and bool(not_selected_ids) and not_selected_ids == baseline_ids
    )

    def _arm(rows: list[dict[str, Any]], rule: str) -> dict[str, Any]:
        return {
            "active": bool(rows),
            "selection_rule": rule,
            "scenarios": [{**row, "priority": priority} for priority, row in enumerate(rows, 1)],
        }

    def _collapsed_arm(rule: str, reason: str) -> dict[str, Any]:
        return {
            "active": False,
            "selection_rule": rule,
            "scenarios": [],
            "identity_collapsed": True,
            "inactive_reason": reason,
        }

    baseline_arm = (
        _collapsed_arm(OPERATIONAL_SELECTION_RULE, "IDENTICAL_TO_OPERATIONAL_SELECTION")
        if baseline_collapsed
        else _arm(baseline_rows, OPERATIONAL_SELECTION_RULE)
    )
    not_selected_arm = (
        _collapsed_arm(NOT_SELECTED_SELECTION_RULE, "IDENTICAL_TO_DETERMINISTIC_BASELINE")
        if not_selected_collapsed
        else _arm(not_selected_rows, NOT_SELECTED_SELECTION_RULE)
    )

    return {
        "schema": COMPARISON_SCHEMA,
        "universe_fingerprint": universe_fingerprint,
        "eligible_count": len(canonical_rows),
        "excluded_count": sum(excluded_reasons.values()),
        "excluded_reasons": dict(excluded_reasons),
        "arm_identity_collapsed": baseline_collapsed or not_selected_collapsed,
        "arms": {
            ShadowComparisonArm.DETERMINISTIC_BASELINE.value: baseline_arm,
            ShadowComparisonArm.ELIGIBLE_NOT_SELECTED.value: not_selected_arm,
        },
    }


# 적격 시나리오가 0 인 발행 문서의 비활성 사유(발행 실패 revoke 사유와 같은 필드·다른 값).
NO_ELIGIBLE_SCENARIO_REASON = "NO_ELIGIBLE_SCENARIO"


def _manifest_body(
    *,
    generated: datetime,
    scenarios: list[dict[str, Any]],
    expiries: Sequence[datetime],
    comparison: dict[str, Any],
    deactivation_reason: str | None,
) -> dict[str, Any]:
    """One manifest shape for publication and fail-closed revocation (no second schema)."""
    generated_iso = generated.isoformat()
    body: dict[str, Any] = {
        "schema": MANIFEST_SCHEMA,
        "analysis_consistency_contract": ANALYSIS_CANDIDATE_CONSISTENCY_CONTRACT,
        "generated_at_utc": generated_iso,
        # 결정론 정식 경로의 근거 = 적격 모수 지문 + 선정 규칙 revision. 모델·프롬프트·데스크 stance 는
        # 이 경로에 존재하지 않으므로 필드 자체를 만들지 않는다(가짜 값으로 채우지 않는다).
        "selection_source": SELECTION_SOURCE_DETERMINISTIC_RULE,
        "selection_rule": OPERATIONAL_SELECTION_RULE,
        "universe_fingerprint": comparison["universe_fingerprint"],
        "llm_status": LLM_STATUS_NOT_CALLED,
        "active": bool(scenarios),
        # 매니페스트 수명 = **가장 늦게 만료되는 픽**. 픽별 만료는 각 row 의 ``valid_until`` 이 소유하고
        # 진입 게이트가 row 단위로 강제한다(:meth:`ShadowApprovalGate._manifest_entry`).
        "expires_at": (max(expiries).isoformat() if expiries else generated_iso),
        "scenarios": scenarios,
        "comparison": comparison,
        # 비활성 문서는 왜 비었는지를 싣는다(적격 0 과 발행 실패 revoke 를 같은 빈 문서로 두지 않는다).
        "deactivation_reason": deactivation_reason,
        "execution_authority": "SHADOW_ONLY",
        "eligible_for_live": False,
        "order_calls": 0,
    }
    body["manifest_id"] = _manifest_id(body)
    return body


def build_approved_shadow_manifest(
    *,
    records: Sequence[ScenarioRecord],
    evaluations: Sequence[ScenarioEvaluationRequest],
    now: datetime,
    evicted_queue_records: int = 0,
) -> dict[str, Any]:
    """Prove the exact current queue/evaluation lineage and select every eligible scenario.

    ``now`` is both the eligibility clock and the publication stamp: the caller measures it once,
    right before publishing (after any slow preparation), so the two can never disagree.
    """
    if now.tzinfo is None:
        raise ShadowApprovalError("now must be timezone-aware")
    now_utc = now.astimezone(UTC)
    eligible_rows, _comparison_expiries, excluded = _comparison_universe(
        records,
        evaluations,
        now_utc=now_utc,
        evicted_queue_records=evicted_queue_records,
    )
    scenarios, expiries = _operational_selection(eligible_rows)
    comparison = _comparison_manifest(
        eligible_rows,
        selected_scenario_ids={str(row["scenario_id"]) for row in scenarios},
        excluded_reasons=excluded,
    )
    return _manifest_body(
        generated=now_utc,
        scenarios=scenarios,
        expiries=expiries,
        comparison=comparison,
        deactivation_reason=None if scenarios else NO_ELIGIBLE_SCENARIO_REASON,
    )


def _read_queue_records(root: Path) -> tuple[list[ScenarioRecord], int]:
    """Return the live pre-position records plus how many corrupt ones the store evicted."""
    store = ScenarioQueueStore(scenario_queue_path(root))
    records = store.records_watching()
    return records, store.last_read_evicted()


def publish_approved_shadow_manifest(
    *,
    state_dir: str | Path,
    now: datetime,
) -> dict[str, Any]:
    """Load the current ledgers, select every eligible scenario, then atomically replace the list."""
    root = Path(state_dir)
    try:
        records, evicted = _read_queue_records(root)
        catalog = ScenarioEvaluationStore(root).load_all()
    except Exception as exc:  # 원장 판독 실패 = 모수를 모른다 → 호출부가 fail-closed 로 revoke 한다
        raise ShadowLedgerError(f"durable ledger read failed: {type(exc).__name__}") from exc
    if catalog.errors:
        raise ShadowLedgerError("scenario evaluation ledger contains unreadable records")
    manifest = build_approved_shadow_manifest(
        records=records,
        evaluations=catalog.requests,
        now=now,
        evicted_queue_records=evicted,
    )
    write_json(shadow_approval_manifest_path(root), manifest)
    return manifest


def deactivate_shadow_manifest(
    state_dir: str | Path,
    *,
    now: datetime,
    reason: str,
) -> dict[str, Any]:
    """Revoke the Shadow allow-list fail-closed after a preparation or publication failure.

    A failed pass means the current universe is not proven, so no scenario is approved
    (``active=False``) and the cause is kept verbatim (first 300 chars) in ``deactivation_reason``.
    There is no alternate selection path to fall back to.
    """
    if now.tzinfo is None:
        raise ShadowApprovalError("now must be timezone-aware")
    detail = _text(reason, "reason")[:300]
    body = _manifest_body(
        generated=now.astimezone(UTC),
        scenarios=[],
        expiries=[],
        comparison=_comparison_manifest(
            [],
            selected_scenario_ids=set(),
            excluded_reasons={"MANIFEST_DEACTIVATED": 1},
        ),
        deactivation_reason=detail,
    )
    write_json(shadow_approval_manifest_path(state_dir), body)
    return body


def _carry_over_claims(claims: object, *, now: datetime) -> dict[str, Any]:
    """Keep every live claim when the manifest is republished (expired ones are dropped)."""
    if not isinstance(claims, dict):
        return {}
    carried: dict[str, Any] = {}
    for symbol, claim in claims.items():
        if not isinstance(claim, dict) or claim.get("status") not in {"RESERVED", "COMMITTED"}:
            continue
        try:
            if now.astimezone(UTC) >= _aware(claim.get("expires_at"), "claim expires_at"):
                continue
        except ShadowApprovalError:
            continue
        carried[str(symbol)] = claim
    return carried


@dataclass(frozen=True)
class ShadowReservation:
    manifest_id: str
    identity: ShadowScenarioIdentity
    claim_token: str
    selection_lineage: Mapping[str, object]
    already_committed: bool = False


class ShadowEntryApprovalGate(Protocol):
    """Entry-side contract shared by the operational and isolated comparison gates."""

    def reserve(
        self,
        identity: ShadowScenarioIdentity,
        *,
        now: datetime,
    ) -> ShadowReservation | None: ...

    def finalize(self, reservation: ShadowReservation, *, established: bool) -> None: ...


def _read_valid_manifest(
    path: Path,
    now: datetime,
    *,
    require_selected_active: bool,
    enforce_top_expiry: bool = True,
) -> dict[str, Any] | None:
    if now.tzinfo is None:
        return None
    raw = read_json_state(path)
    if raw in (JsonStateRead.MISSING, JsonStateRead.UNREADABLE) or not isinstance(raw, dict):
        return None
    if (
        raw.get("schema") != MANIFEST_SCHEMA
        or raw.get("analysis_consistency_contract") != ANALYSIS_CANDIDATE_CONSISTENCY_CONTRACT
        or (require_selected_active and raw.get("active") is not True)
        # 알 수 없는 선택 출처는 측정 분리를 깨뜨리므로 fail-closed(구 manifest = LLM_SELECTED).
        or raw.get("selection_source", SELECTION_SOURCE_LLM) not in SELECTION_SOURCES
        or raw.get("execution_authority") != "SHADOW_ONLY"
        or raw.get("eligible_for_live") is not False
        or raw.get("order_calls") != 0
    ):
        return None
    manifest_id = raw.get("manifest_id")
    if not isinstance(manifest_id, str):
        return None
    if _manifest_id(raw) != manifest_id:
        return None
    try:
        if now.astimezone(UTC) < _aware(raw.get("generated_at_utc"), "generated_at_utc"):
            return None
        if enforce_top_expiry and now.astimezone(UTC) >= _aware(raw.get("expires_at"), "expires_at"):
            return None
    except ShadowApprovalError:
        return None
    return raw


def _entry_analysis_proven(row: Mapping[str, Any], now: datetime) -> bool:
    proof = row.get("analysis_proof")
    if not isinstance(proof, dict):
        return False
    if not isinstance(proof.get("quick"), dict) or "pit_cutoff" not in proof["quick"]:
        return False
    if proof.get("analysis_consistency_contract") != ANALYSIS_CANDIDATE_CONSISTENCY_CONTRACT:
        return False
    try:
        if any(proof.get(key) != _text(row.get(field), field) for key, field in (
            ("symbol", "symbol"), ("analysis_id", "analysis_id"),
            ("revision", "analysis_revision"), ("evidence_set_id", "evidence_set_id"),
        )):
            return False
        candidate_at = _aware(row.get("candidate_asof"), "candidate_asof")
        created = _aware(row.get("evaluation_created_at"), "evaluation_created_at")
        observed = _aware(row.get("evaluation_state_observed_at"), "evaluation_state_observed_at")
        if not candidate_at <= created <= observed <= now.astimezone(UTC):
            return False
        return check_analysis_candidate_consistency(
            proof, candidate_bar_revision=_text(row.get("bar_revision"), "bar_revision"),
            candidate_asof=_text(row.get("candidate_asof"), "candidate_asof"),
        ).ok
    except (AttributeError, KeyError, TypeError, ValueError):
        return False


class ShadowApprovalGate:
    """Fail-closed reader and durable symbol-level claim writer for one state root."""

    def __init__(self, state_dir: str | Path, *, claims_path: str | Path | None = None) -> None:
        self._manifest_path = shadow_approval_manifest_path(state_dir)
        self._claims_path = (
            Path(claims_path) if claims_path is not None else shadow_approval_claims_path(state_dir)
        )
        self._lock_path = self._claims_path.with_suffix(self._claims_path.suffix + ".lock")

    def _manifest_entry(
        self,
        identity: ShadowScenarioIdentity,
        now: datetime,
    ) -> tuple[dict[str, Any], dict[str, Any]] | None:
        raw = _read_valid_manifest(self._manifest_path, now, require_selected_active=True)
        if raw is None:
            return None
        rows = raw.get("scenarios")
        if not isinstance(rows, list):
            return None
        matches = [
            row
            for row in rows
            if isinstance(row, dict)
            and all(row.get(key) == value for key, value in identity.to_dict().items())
        ]
        if len(matches) != 1:
            return None
        if not _entry_analysis_proven(matches[0], now):
            return None
        # 문서 수명은 마지막 픽까지지만 **각 픽은 자기 valid_until 로 만료**한다(#13). row 단위 만료를
        # 여기서 강제하지 않으면 늘어난 문서 수명이 만료된 픽의 승인으로 새어 나간다.
        try:
            if any(
                now.astimezone(UTC) >= _aware(matches[0].get(field), field)
                for field in ("valid_until", "queue_expires_at")
                if matches[0].get(field) is not None
            ):
                return None
        except ShadowApprovalError:
            return None
        return raw, matches[0]

    def _selection_lineage(
        self,
        manifest: Mapping[str, Any],
        entry: Mapping[str, Any],
    ) -> dict[str, object]:
        """Stamp which source/rule actually chose this trade so measurement never mixes them."""
        source = str(manifest.get("selection_source") or SELECTION_SOURCE_LLM)
        lineage: dict[str, object] = {
            "cohort": source,
            "selection_source": source,
            "llm_status": manifest.get("llm_status"),
            "manifest_id": manifest["manifest_id"],
            "model": manifest.get("source_model"),
            "prompt_revision": manifest.get("source_prompt_revision"),
            "fact_fingerprint": manifest.get("source_fact_fingerprint"),
            "plan_fingerprint": manifest.get("source_plan_fingerprint"),
            "snapshot_id": manifest.get("source_snapshot_id"),
            "selection_priority": entry.get("priority"),
            "selection_conviction": entry.get("conviction"),
        }
        if source != SELECTION_SOURCE_LLM:
            comparison = manifest.get("comparison")
            arms = comparison.get("arms") if isinstance(comparison, dict) else None
            baseline = (
                arms.get(ShadowComparisonArm.DETERMINISTIC_BASELINE.value)
                if isinstance(arms, dict)
                else None
            )
            lineage["universe_fingerprint"] = (
                comparison.get("universe_fingerprint") if isinstance(comparison, dict) else None
            )
            # 결정론 정식 경로는 규칙 revision 을 문서 최상위가 소유한다. 업그레이드 이전에 발행된
            # DETERMINISTIC_FALLBACK 문서는 그 규칙을 baseline arm 에만 실었으므로 거기서 읽는다.
            if source == SELECTION_SOURCE_DETERMINISTIC_RULE:
                lineage["selection_rule"] = manifest.get("selection_rule")
            else:
                lineage["selection_rule"] = (
                    baseline.get("selection_rule") if isinstance(baseline, dict) else None
                )
            lineage["candidate_rank"] = entry.get("candidate_rank")
        return lineage

    @contextlib.contextmanager
    def _claim_lock(self):
        handle = None
        try:
            self._lock_path.parent.mkdir(parents=True, exist_ok=True)
            handle = self._lock_path.open("a+", encoding="utf-8")
            acquired = try_lock_exclusive(handle, nonblocking=True)
        except OSError:
            if handle is not None:
                with contextlib.suppress(OSError):
                    handle.close()
            yield None
            return
        if not acquired:
            with contextlib.suppress(OSError):
                handle.close()
            yield None
            return
        try:
            yield handle
        finally:
            if handle is not None:
                with contextlib.suppress(OSError):
                    unlock(handle)
                with contextlib.suppress(OSError):
                    handle.close()

    def reserve(
        self,
        identity: ShadowScenarioIdentity,
        *,
        now: datetime,
    ) -> ShadowReservation | None:
        approved = self._manifest_entry(identity, now)
        if approved is None:
            return None
        manifest, entry = approved
        selection_lineage = self._selection_lineage(manifest, entry)
        # 계보 완결성은 출처별로 다르다: (구) LLM 선택은 모델·프롬프트·사실 지문이 필수이고, 결정론
        # 선택(정식 규칙·구 fallback)은 모델과 무관하게 성립하므로 모수 지문과 선택 규칙이 필수다.
        # 어느 쪽도 결손이면 진입을 승인하지 않는다(측정 불가능한 진입 금지).
        required = (
            ("model", "prompt_revision", "fact_fingerprint", "plan_fingerprint")
            if selection_lineage.get("cohort") == SELECTION_SOURCE_LLM
            else ("manifest_id", "universe_fingerprint", "selection_rule")
        )
        if any(selection_lineage.get(key) in (None, "") for key in required):
            return None
        with self._claim_lock() as lock:
            if lock is None:
                return None
            raw = read_json_state(self._claims_path)
            if raw is JsonStateRead.UNREADABLE:
                return None
            if raw is JsonStateRead.MISSING:
                claims_doc: dict[str, Any] = {
                    "schema": CLAIMS_SCHEMA,
                    "manifest_id": manifest["manifest_id"],
                    "claims": {},
                }
            elif not isinstance(raw, dict) or raw.get("schema") != CLAIMS_SCHEMA:
                return None
            elif raw.get("manifest_id") != manifest.get("manifest_id"):
                # 매니페스트가 갱신돼도 이미 성립한 claim 은 승계한다. 통째로 비우면
                # "manifest membership = one-shot authorization"(observe_loop) 이 무너져 같은
                # 셋업이 재발행마다 다시 진입 가능해진다.
                claims_doc = {
                    "schema": CLAIMS_SCHEMA,
                    "manifest_id": manifest["manifest_id"],
                    "claims": _carry_over_claims(raw.get("claims"), now=now),
                }
            else:
                claims_doc = raw
            claims = claims_doc.get("claims")
            if not isinstance(claims, dict):
                return None
            existing = claims.get(identity.symbol)
            if isinstance(existing, dict):
                if existing.get("status") not in {"RESERVED", "COMMITTED"}:
                    return None
                try:
                    expired = now.astimezone(UTC) >= _aware(
                        existing.get("expires_at"), "claim expires_at"
                    )
                except ShadowApprovalError:
                    return None
                if expired:
                    claims.pop(identity.symbol, None)
                elif (
                    existing.get("scenario_id") != identity.scenario_id
                    or existing.get("scenario_revision") != identity.scenario_revision
                ):
                    return None
                else:
                    token = str(existing.get("claim_token") or "")
                    if not token:
                        return None
                    return ShadowReservation(
                        manifest_id=str(manifest["manifest_id"]),
                        identity=identity,
                        claim_token=token,
                        selection_lineage=selection_lineage,
                        already_committed=existing.get("status") == "COMMITTED",
                    )
            token = "claim-" + uuid.uuid4().hex
            claims[identity.symbol] = {
                "scenario_id": identity.scenario_id,
                "scenario_revision": identity.scenario_revision,
                "claim_token": token,
                "status": "RESERVED",
                "claimed_at_utc": now.astimezone(UTC).isoformat(),
                "expires_at": entry["valid_until"],
            }
            try:
                write_json(self._claims_path, claims_doc)
            except OSError:
                return None
            return ShadowReservation(
                manifest_id=str(manifest["manifest_id"]),
                identity=identity,
                claim_token=token,
                selection_lineage=selection_lineage,
            )

    def finalize(self, reservation: ShadowReservation, *, established: bool) -> None:
        if reservation.already_committed:
            return
        with self._claim_lock() as lock:
            if lock is None:
                return
            raw = read_json_state(self._claims_path)
            if not isinstance(raw, dict) or raw.get("schema") != CLAIMS_SCHEMA:
                return
            # 매니페스트 id 는 비교하지 않는다 — claim_token 이 이 예약의 유일 신원이고, 재발행으로
            # 문서 id 가 바뀌었다는 이유로 finalize 를 건너뛰면 RESERVED 가 영구히 남아 그 심볼을
            # 만료까지 막는다(승계 + 토큰 검증이 같은 보호를 더 정확히 준다).
            claims = raw.get("claims")
            if not isinstance(claims, dict):
                return
            claim = claims.get(reservation.identity.symbol)
            if not isinstance(claim, dict) or claim.get("claim_token") != reservation.claim_token:
                return
            if established:
                claim["status"] = "COMMITTED"
            elif claim.get("status") == "RESERVED":
                claims.pop(reservation.identity.symbol, None)
            try:
                write_json(self._claims_path, raw)
            except OSError:
                return


class ShadowComparisonGate(ShadowApprovalGate):
    """Exact arm allow-list with a claim ledger isolated from the operational selected book."""

    def __init__(
        self,
        state_dir: str | Path,
        *,
        arm: str | ShadowComparisonArm,
        claims_dir: str | Path,
    ) -> None:
        self.arm = shadow_comparison_arm(arm)
        super().__init__(
            state_dir,
            claims_path=Path(claims_dir) / shadow_approval_claims_path().name,
        )

    def _manifest_entry(
        self,
        identity: ShadowScenarioIdentity,
        now: datetime,
    ) -> tuple[dict[str, Any], dict[str, Any]] | None:
        raw = _read_valid_manifest(
            self._manifest_path,
            now,
            require_selected_active=False,
            enforce_top_expiry=False,
        )
        if raw is None:
            return None
        try:
            generated = _aware(raw.get("generated_at_utc"), "generated_at_utc")
        except ShadowApprovalError:
            return None
        if now.astimezone(UTC) - generated > timedelta(hours=24):
            return None
        comparison = raw.get("comparison")
        if not isinstance(comparison, dict) or comparison.get("schema") != COMPARISON_SCHEMA:
            return None
        universe_fingerprint = comparison.get("universe_fingerprint")
        arms = comparison.get("arms")
        if not isinstance(universe_fingerprint, str) or not isinstance(arms, dict):
            return None
        arm_doc = arms.get(self.arm.value)
        if not isinstance(arm_doc, dict) or arm_doc.get("active") is not True:
            return None
        rows = arm_doc.get("scenarios")
        if not isinstance(rows, list):
            return None
        matches = [
            row
            for row in rows
            if isinstance(row, dict)
            and all(row.get(key) == value for key, value in identity.to_dict().items())
        ]
        if len(matches) != 1:
            return None
        try:
            if not _entry_analysis_proven(matches[0], now):
                return None
            if any(
                now.astimezone(UTC) >= _aware(matches[0].get(field), field)
                for field in ("valid_until", "queue_expires_at")
            ):
                return None
        except ShadowApprovalError:
            return None
        return raw, matches[0]

    def _selection_lineage(
        self,
        manifest: Mapping[str, Any],
        entry: Mapping[str, Any],
    ) -> dict[str, object]:
        comparison = manifest["comparison"]
        arm_doc = comparison["arms"][self.arm.value]
        return {
            "cohort": self.arm.value,
            "manifest_id": manifest["manifest_id"],
            "model": manifest.get("source_model"),
            "prompt_revision": manifest.get("source_prompt_revision"),
            "fact_fingerprint": manifest.get("source_fact_fingerprint"),
            "plan_fingerprint": manifest.get("source_plan_fingerprint"),
            "snapshot_id": manifest.get("source_snapshot_id"),
            "universe_fingerprint": comparison.get("universe_fingerprint"),
            "selection_rule": arm_doc.get("selection_rule"),
            "selection_priority": entry.get("priority"),
            "candidate_rank": entry.get("candidate_rank"),
        }


__all__ = [
    "CLAIMS_SCHEMA",
    "COMPARISON_SCHEMA",
    "MANIFEST_SCHEMA",
    "NOT_SELECTED_SELECTION_RULE",
    "NO_ELIGIBLE_SCENARIO_REASON",
    "OPERATIONAL_SELECTION_RULE",
    "ShadowApprovalError",
    "ShadowApprovalGate",
    "ShadowComparisonGate",
    "ShadowEntryApprovalGate",
    "ShadowLedgerError",
    "ShadowReservation",
    "ShadowScenarioIdentity",
    "build_approved_shadow_manifest",
    "deactivate_shadow_manifest",
    "publish_approved_shadow_manifest",
    "shadow_identity_for_candidate",
]
