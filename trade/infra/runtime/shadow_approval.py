"""Revision-pinned, Shadow-only approval and FIRST_VALID_WINS claim ledger.

This module has no broker or order capability.  It converts an LLM proposal into an exact
deterministic allow-list and is consumed only before ShadowBook creates new counterfactual
exposure.

DK-18 S5-③④: the LLM is not a single point of failure for entry. When it selects nothing
(WAIT/RISK_OFF/not called) or its producer fails, the same eligible universe is selected by the
DETERMINISTIC_BASELINE rule and that becomes the operational selection
(``selection_source=DETERMINISTIC_FALLBACK``). Both sources are stamped on every claim so the
measurement layer never mixes them.
"""

from __future__ import annotations

import contextlib
import hashlib
import json
import os
import uuid
from collections.abc import Mapping, Sequence
from dataclasses import dataclass
from datetime import UTC, datetime, timedelta
from pathlib import Path
from typing import Any, Protocol

from trade.application.nominate_candidate import (
    EvaluationRequestState,
    ScenarioEvaluationRequest,
    ScenarioEvaluationStore,
)
from trade.entry.scenario_queue import ScenarioQueueStore, ScenarioRecord
from trade.shared.contracts.candidate_schema import CandidateItem
from trade.shared.contracts.scenario_match import ScenarioMatchStatus
from trade.shared.contracts.shadow_comparison import (
    LLM_STATUS_FAILED,
    LLM_STATUS_NOT_CALLED,
    LLM_STATUS_SELECTED,
    LLM_STATUS_WAIT,
    SELECTION_SOURCE_DETERMINISTIC,
    SELECTION_SOURCE_LLM,
    SELECTION_SOURCES,
    ShadowComparisonArm,
    shadow_comparison_arm,
)
from trade.shared.paths import (
    scenario_queue_path,
    shadow_approval_claims_path,
    shadow_approval_manifest_path,
)
from trade.shared.utils.atomic_json import JsonStateRead, read_json_state, write_json
from trade.shared.utils.file_lock import try_lock_exclusive, unlock
from trade.strategy.strategy_spec import resolve_strategy

MANIFEST_SCHEMA = "approved_shadow_scenario_manifest.v1"
CLAIMS_SCHEMA = "shadow_scenario_claims.v1"
COMPARISON_SCHEMA = "shadow_selection_comparison.v1"

# DK-18 S5-③④: 승인 계층의 LLM 단일 실패점 제거. 선택 출처 어휘(SELECTION_SOURCE_*·
# LLM_STATUS_*)는 KR/US 공통 SSOT = ``trade.shared.contracts.shadow_comparison``.
BASELINE_SELECTION_RULE = "candidate_rank_asc_then_symbol_playbook_scenario.v1"
NOT_SELECTED_SELECTION_RULE = "eligible_universe_minus_exact_llm_selection.v1"

# fallback 이 선택하는 최대 시나리오 수. prior=5(선별일과 같은 노출 상한 감각). env 오설정은
# prior 로 되돌린다(fail-safe 방향 — 상한을 임의로 넓히지 않는다).
DEFAULT_BASELINE_MAX_SELECT = 5
BASELINE_MAX_SELECT_ENV = "SHADOW_BASELINE_MAX_SELECT"


class ShadowApprovalError(ValueError):
    """An LLM proposal cannot be proven against exact current scenario facts."""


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

    @classmethod
    def from_mapping(cls, raw: Mapping[str, Any]) -> ShadowScenarioIdentity:
        return cls(
            **{
                field: _text(raw.get(field), field)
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
                    "valid_until",
                )
            }
        )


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


def _comparison_universe(
    records: Sequence[ScenarioRecord],
    evaluations: Sequence[ScenarioEvaluationRequest],
    *,
    now_utc: datetime,
) -> tuple[list[dict[str, Any]], list[datetime], dict[str, int]]:
    """Build the exact deterministic universe without weakening selected-arm validation.

    A malformed non-selected row must not revoke a valid LLM selection. It is excluded with an explicit
    reason count, while every included row is pinned to one queue record and one current evaluation.
    """
    record_map: dict[str, list[ScenarioRecord]] = {}
    for record in records:
        record_map.setdefault(str(record.scenario_id), []).append(record)
    evaluation_map: dict[str, list[ScenarioEvaluationRequest]] = {}
    for evaluation in evaluations:
        evaluation_map.setdefault(str(evaluation.scenario_id), []).append(evaluation)

    rows: list[dict[str, Any]] = []
    expiries: list[datetime] = []
    excluded: dict[str, int] = {}

    def _exclude(reason: str, count: int = 1) -> None:
        excluded[reason] = excluded.get(reason, 0) + count

    for scenario_id in sorted(record_map):
        matching_records = record_map[scenario_id]
        if len(matching_records) != 1:
            _exclude("QUEUE_IDENTITY_COUNT_MISMATCH", len(matching_records))
            continue
        record = matching_records[0]
        try:
            identity = _record_identity(record)
            record_expiry = _aware(record.expires_at, "queue expires_at")
        except ShadowApprovalError:
            _exclude("QUEUE_IDENTITY_INVALID")
            continue
        if now_utc >= record_expiry:
            _exclude("QUEUE_EXPIRED")
            continue

        matching_evaluations = evaluation_map.get(scenario_id, [])
        if len(matching_evaluations) != 1:
            _exclude("EVALUATION_IDENTITY_COUNT_MISMATCH")
            continue
        evaluation = matching_evaluations[0]
        if _state_value(evaluation.state) not in {
            EvaluationRequestState.WATCHING.value,
            EvaluationRequestState.READY.value,
        }:
            _exclude("EVALUATION_STATE_INELIGIBLE")
            continue
        expected_eval = {key: value for key, value in identity.items() if key != "strategy_id"}
        try:
            if _evaluation_identity(evaluation) != expected_eval:
                _exclude("EVALUATION_IDENTITY_MISMATCH")
                continue
            evaluation_expiry = _aware(evaluation.valid_until, "evaluation valid_until")
            evidence_set_id = _text(evaluation.evidence_set_id, "evidence_set_id")
        except ShadowApprovalError:
            _exclude("EVALUATION_IDENTITY_INVALID")
            continue
        if now_utc >= evaluation_expiry:
            _exclude("EVALUATION_EXPIRED")
            continue
        rank = getattr(record.candidate_view, "rank", None)
        if not isinstance(rank, int) or isinstance(rank, bool) or rank < 1:
            _exclude("CANDIDATE_RANK_INVALID")
            continue
        rows.append(
            {
                **identity,
                "valid_until": evaluation_expiry.isoformat(),
                "queue_expires_at": record_expiry.isoformat(),
                "evidence_set_id": evidence_set_id,
                "candidate_rank": rank,
            }
        )
        expiries.extend((record_expiry, evaluation_expiry))

    rows.sort(
        key=lambda row: (
            row["candidate_rank"],
            row["symbol"],
            row["playbook"],
            row["scenario_id"],
        )
    )
    return rows, expiries, dict(sorted(excluded.items()))


def _baseline_limit() -> int:
    """Cap for the deterministic fallback selection (env override, fail-safe to the prior)."""
    raw = os.getenv(BASELINE_MAX_SELECT_ENV)
    if raw is None or str(raw).strip() == "":
        return DEFAULT_BASELINE_MAX_SELECT
    try:
        value = int(str(raw).strip())
    except (TypeError, ValueError):
        return DEFAULT_BASELINE_MAX_SELECT
    return value if value > 0 else DEFAULT_BASELINE_MAX_SELECT


def _baseline_selection(
    eligible_rows: Sequence[Mapping[str, Any]],
    *,
    limit: int,
) -> tuple[list[dict[str, Any]], list[datetime]]:
    """Select the operational book's scenarios from the exact universe without any LLM input.

    The ordering rule is the DETERMINISTIC_BASELINE arm rule, already applied to ``eligible_rows``
    (candidate rank asc, then symbol/playbook/scenario). No new rule is invented here: only the
    count is capped so a fallback day cannot authorize more scenarios than a selective day.
    """
    selected: list[dict[str, Any]] = []
    expiries: list[datetime] = []
    for priority, row in enumerate(eligible_rows[:limit], 1):
        entry = {key: value for key, value in row.items() if key != "queue_expires_at"}
        entry["priority"] = priority
        entry["selection_source"] = SELECTION_SOURCE_DETERMINISTIC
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
    baseline_rows = [dict(row) for row in canonical_rows]
    not_selected_rows = [
        dict(row) for row in canonical_rows if row["scenario_id"] not in selected_scenario_ids
    ]
    # 정직한 표본 수: LLM 선택이 0이면 ELIGIBLE_NOT_SELECTED 는 DETERMINISTIC_BASELINE 과 같은
    # 집합이다. 같은 모수를 두 arm 으로 발행하면 n=1 을 n=2 로 보이게 하므로 발행하지 않고
    # 붕괴 사유를 남긴다(비교 팔은 서로 다른 선택일 때만 의미가 있다).
    collapsed = bool(baseline_rows) and [row["scenario_id"] for row in not_selected_rows] == [
        row["scenario_id"] for row in baseline_rows
    ]

    def _arm(rows: list[dict[str, Any]], rule: str) -> dict[str, Any]:
        return {
            "active": bool(rows),
            "selection_rule": rule,
            "scenarios": [{**row, "priority": priority} for priority, row in enumerate(rows, 1)],
        }

    not_selected_arm = (
        {
            "active": False,
            "selection_rule": NOT_SELECTED_SELECTION_RULE,
            "scenarios": [],
            "identity_collapsed": True,
            "inactive_reason": "IDENTICAL_TO_DETERMINISTIC_BASELINE",
        }
        if collapsed
        else _arm(not_selected_rows, NOT_SELECTED_SELECTION_RULE)
    )

    return {
        "schema": COMPARISON_SCHEMA,
        "universe_fingerprint": universe_fingerprint,
        "eligible_count": len(canonical_rows),
        "excluded_count": sum(excluded_reasons.values()),
        "excluded_reasons": dict(excluded_reasons),
        "arm_identity_collapsed": collapsed,
        "arms": {
            ShadowComparisonArm.DETERMINISTIC_BASELINE.value: _arm(
                baseline_rows,
                BASELINE_SELECTION_RULE,
            ),
            ShadowComparisonArm.ELIGIBLE_NOT_SELECTED.value: not_selected_arm,
        },
    }


def build_approved_shadow_manifest(
    plan: Mapping[str, Any],
    *,
    records: Sequence[ScenarioRecord],
    evaluations: Sequence[ScenarioEvaluationRequest],
    now: datetime,
) -> dict[str, Any]:
    """Prove a proposal against the exact current queue/evaluation lineage."""
    if now.tzinfo is None:
        raise ShadowApprovalError("now must be timezone-aware")
    now_utc = now.astimezone(UTC)
    if plan.get("schema") != "premarket_trader_plan.v1":
        raise ShadowApprovalError("unsupported premarket plan schema")
    if (
        plan.get("execution_authority") != "PROPOSAL_ONLY"
        or plan.get("eligible_for_live") is not False
        or plan.get("order_calls") != 0
    ):
        raise ShadowApprovalError("premarket plan authority contract mismatch")

    stance = str(plan.get("desk_stance") or "")
    if stance not in {"WAIT", "SELECTIVE", "RISK_OFF", "MANAGE_ONLY"}:
        raise ShadowApprovalError("unsupported desk stance")
    raw_rows = plan.get("selected_exact_scenarios")
    if not isinstance(raw_rows, list):
        raise ShadowApprovalError("selected_exact_scenarios must be a list")
    if any(not isinstance(row, Mapping) for row in raw_rows):
        raise ShadowApprovalError("selected scenario row must be an object")
    if any(row.get("action") not in {"WATCH", "MANAGE"} for row in raw_rows):
        raise ShadowApprovalError("selected scenario action is unsupported")
    watch_rows = [row for row in raw_rows if row.get("action") == "WATCH"]
    if stance != "SELECTIVE":
        watch_rows = []

    record_map: dict[str, list[ScenarioRecord]] = {}
    for record in records:
        record_map.setdefault(str(record.scenario_id), []).append(record)
    evaluation_map: dict[str, list[ScenarioEvaluationRequest]] = {}
    for evaluation in evaluations:
        evaluation_map.setdefault(str(evaluation.scenario_id), []).append(evaluation)

    scenarios: list[dict[str, Any]] = []
    seen: set[str] = set()
    expiries: list[datetime] = []
    for priority, raw in enumerate(watch_rows, 1):
        identity = ShadowScenarioIdentity.from_mapping(raw)
        conviction = raw.get("conviction")
        if (
            not isinstance(conviction, int)
            or isinstance(conviction, bool)
            or not 1 <= conviction <= 5
        ):
            raise ShadowApprovalError("conviction must be an integer from 1 to 5")
        if identity.scenario_id in seen:
            raise ShadowApprovalError("duplicate scenario_id in premarket plan")
        seen.add(identity.scenario_id)
        matching_records = record_map.get(identity.scenario_id, [])
        if len(matching_records) != 1:
            raise ShadowApprovalError("scenario queue exact identity count mismatch")
        record = matching_records[0]
        if _record_identity(record) != {
            key: value for key, value in identity.to_dict().items() if key != "valid_until"
        }:
            raise ShadowApprovalError("scenario queue identity mismatch")
        record_expiry = _aware(record.expires_at, "queue expires_at")
        if now_utc >= record_expiry:
            raise ShadowApprovalError("scenario queue record expired")

        matching_evaluations = evaluation_map.get(identity.scenario_id, [])
        if len(matching_evaluations) != 1:
            raise ShadowApprovalError("scenario evaluation exact identity count mismatch")
        evaluation = matching_evaluations[0]
        if _state_value(evaluation.state) not in {
            EvaluationRequestState.WATCHING.value,
            EvaluationRequestState.READY.value,
        }:
            raise ShadowApprovalError("scenario evaluation state is not WATCHING or READY")
        expected_eval = {
            key: value
            for key, value in identity.to_dict().items()
            if key not in {"strategy_id", "valid_until"}
        }
        if _evaluation_identity(evaluation) != expected_eval:
            raise ShadowApprovalError("scenario evaluation identity mismatch")
        evaluation_expiry = _aware(evaluation.valid_until, "evaluation valid_until")
        identity_expiry = _aware(identity.valid_until, "valid_until")
        if evaluation_expiry != identity_expiry:
            raise ShadowApprovalError("scenario evaluation validity mismatch")
        if now_utc >= identity_expiry:
            raise ShadowApprovalError("scenario evaluation expired")
        revisions = raw.get("evidence_revisions")
        if not isinstance(revisions, Mapping) or (
            revisions.get("evidence_set_id") != evaluation.evidence_set_id
            or revisions.get("bar_revision") != identity.bar_revision
            or revisions.get("scenario_revision") != identity.scenario_revision
        ):
            raise ShadowApprovalError("evidence revision mismatch")
        scenarios.append(
            {
                **identity.to_dict(),
                "evidence_set_id": evaluation.evidence_set_id,
                "priority": priority,
                "conviction": conviction,
            }
        )
        expiries.extend((identity_expiry, record_expiry))

    eligible_rows, _comparison_expiries, comparison_excluded = _comparison_universe(
        records,
        evaluations,
        now_utc=now_utc,
    )
    eligible_scenario_ids = {str(row["scenario_id"]) for row in eligible_rows}
    if not seen.issubset(eligible_scenario_ids):
        raise ShadowApprovalError("selected scenario is outside the exact comparison universe")
    comparison = _comparison_manifest(
        eligible_rows,
        selected_scenario_ids=seen,
        excluded_reasons=comparison_excluded,
    )
    # DK-18 S5-③④: LLM 이 exact 선택을 내지 못했으면(WAIT/RISK_OFF/MANAGE_ONLY/미호출) 승인 자체가
    # 사라지는 대신, 같은 적격 모수에서 결정론 baseline 규칙으로 뽑은 선택이 운영 선택이 된다.
    # LLM 은 이제 "선택을 더 잘하는 층"이지 "진입 여부의 단일 실패점"이 아니다.
    llm_selected = bool(scenarios)
    if llm_selected:
        selection_source = SELECTION_SOURCE_LLM
        llm_status = LLM_STATUS_SELECTED
    else:
        selection_source = SELECTION_SOURCE_DETERMINISTIC
        llm_status = LLM_STATUS_WAIT if plan.get("model") else LLM_STATUS_NOT_CALLED
        scenarios, expiries = _baseline_selection(eligible_rows, limit=_baseline_limit())
    generated = _aware(plan.get("generated_at_utc") or now_utc.isoformat(), "generated_at_utc")
    if generated > now_utc + timedelta(minutes=5):
        raise ShadowApprovalError("premarket plan generation time is in the future")
    if now_utc - generated > timedelta(hours=24):
        raise ShadowApprovalError("premarket plan is stale")
    generated_iso = generated.isoformat()
    active = bool(scenarios)
    body: dict[str, Any] = {
        "schema": MANIFEST_SCHEMA,
        "generated_at_utc": generated_iso,
        "source_plan_fingerprint": _text(plan.get("source_fingerprint"), "source_fingerprint"),
        "source_fact_fingerprint": _text(
            plan.get("facts_fingerprint") or plan.get("source_fingerprint"),
            "facts_fingerprint",
        ),
        "source_snapshot_id": _text(plan.get("source_snapshot_id"), "source_snapshot_id"),
        "source_prompt_revision": _text(plan.get("prompt_revision"), "prompt_revision"),
        # 모델 신원은 LLM 이 실제로 선택한 manifest 에서만 필수다. 결정론 fallback 은 모델과
        # 무관하게 성립하므로 model 결손이 baseline 발행을 막지 않는다(단일 실패점 제거의 핵심).
        "source_model": (
            _text(plan.get("model"), "model") if llm_selected else plan.get("model")
        ),
        "desk_stance": stance,
        "selection_source": selection_source,
        "llm_status": llm_status,
        "active": active,
        "expires_at": (min(expiries).isoformat() if expiries else generated_iso),
        "scenarios": scenarios,
        "comparison": comparison,
        "execution_authority": "SHADOW_ONLY",
        "eligible_for_live": False,
        "order_calls": 0,
    }
    body["manifest_id"] = _canonical_id(body)
    return body


def publish_approved_shadow_manifest(
    plan: Mapping[str, Any],
    *,
    state_dir: str | Path,
    now: datetime,
) -> dict[str, Any]:
    """Load the current ledgers, validate, then atomically replace the Shadow allow-list."""
    root = Path(state_dir)
    records = ScenarioQueueStore(scenario_queue_path(root)).records_watching()
    catalog = ScenarioEvaluationStore(root).load_all()
    if catalog.errors:
        raise ShadowApprovalError("scenario evaluation ledger contains unreadable records")
    manifest = build_approved_shadow_manifest(
        plan,
        records=records,
        evaluations=catalog.requests,
        now=now,
    )
    write_json(shadow_approval_manifest_path(root), manifest)
    return manifest


def _deterministic_universe(
    state_dir: str | Path,
    *,
    now_utc: datetime,
) -> tuple[list[dict[str, Any]], dict[str, int], str | None]:
    """Read the exact eligible universe straight from the durable ledgers (no plan, no LLM).

    Used when the LLM producer failed: the deterministic arm and the fallback selection do not
    depend on the model, so an Ollama/budget failure must not take them down with it.
    """
    root = Path(state_dir)
    try:
        records = ScenarioQueueStore(scenario_queue_path(root)).records_watching()
        catalog = ScenarioEvaluationStore(root).load_all()
        if catalog.errors:
            return [], {"EVALUATION_LEDGER_UNREADABLE": len(catalog.errors)}, (
                "scenario evaluation ledger contains unreadable records"
            )
        rows, _expiries, excluded = _comparison_universe(
            records, catalog.requests, now_utc=now_utc,
        )
    except Exception as exc:  # 원인은 삼키지 않고 manifest 에 남긴다(빈 모수 = 정직한 fail-closed)
        return [], {"DETERMINISTIC_UNIVERSE_UNREADABLE": 1}, f"{type(exc).__name__}: {exc}"[:300]
    return rows, excluded, None


def deactivate_shadow_manifest(
    state_dir: str | Path,
    *,
    now: datetime,
    reason: str,
) -> dict[str, Any]:
    """Revoke the LLM selection, then republish the LLM-independent deterministic baseline.

    DK-18 S5-③④: an LLM generation/validation failure revokes only the LLM-selected arm. The
    deterministic baseline is computed from the same durable queue/evaluation ledgers, so it stays
    live (``selection_source=DETERMINISTIC_FALLBACK``) unless the ledgers themselves are unusable.
    """
    if now.tzinfo is None:
        raise ShadowApprovalError("now must be timezone-aware")
    now_utc = now.astimezone(UTC)
    generated = now_utc.isoformat()
    eligible_rows, excluded, universe_error = _deterministic_universe(state_dir, now_utc=now_utc)
    scenarios, expiries = _baseline_selection(eligible_rows, limit=_baseline_limit())
    body: dict[str, Any] = {
        "schema": MANIFEST_SCHEMA,
        "generated_at_utc": generated,
        "source_plan_fingerprint": None,
        "source_fact_fingerprint": None,
        "source_snapshot_id": None,
        "source_prompt_revision": None,
        "source_model": None,
        "desk_stance": "WAIT",
        "selection_source": SELECTION_SOURCE_DETERMINISTIC,
        "llm_status": LLM_STATUS_FAILED,
        "active": bool(scenarios),
        "expires_at": (min(expiries).isoformat() if expiries else generated),
        "scenarios": scenarios,
        "comparison": _comparison_manifest(
            eligible_rows,
            selected_scenario_ids=set(),
            excluded_reasons=(excluded or {"MANIFEST_DEACTIVATED": 1}),
        ),
        "deactivation_reason": _text(reason, "reason")[:300],
        "deterministic_universe_error": universe_error,
        "execution_authority": "SHADOW_ONLY",
        "eligible_for_live": False,
        "order_calls": 0,
    }
    body["manifest_id"] = _canonical_id(body)
    write_json(shadow_approval_manifest_path(state_dir), body)
    return body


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
    canonical_body = {key: value for key, value in raw.items() if key != "manifest_id"}
    if _canonical_id(canonical_body) != manifest_id:
        return None
    try:
        if enforce_top_expiry and now.astimezone(UTC) >= _aware(raw.get("expires_at"), "expires_at"):
            return None
    except ShadowApprovalError:
        return None
    return raw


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
        return raw, matches[0]

    def _selection_lineage(
        self,
        manifest: Mapping[str, Any],
        entry: Mapping[str, Any],
    ) -> dict[str, object]:
        """Stamp which source actually chose this trade so measurement never mixes the two."""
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
        # 계보 완결성은 출처별로 다르다: LLM 선택은 모델·프롬프트·사실 지문이 필수이고, 결정론
        # fallback 은 모델과 무관하게 성립하므로 모수 지문과 선택 규칙이 필수다. 어느 쪽도
        # 결손이면 진입을 승인하지 않는다(측정 불가능한 진입 금지).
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
                claims_doc = {
                    "schema": CLAIMS_SCHEMA,
                    "manifest_id": manifest["manifest_id"],
                    "claims": {},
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
            if raw.get("manifest_id") != reservation.manifest_id:
                return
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
    "BASELINE_MAX_SELECT_ENV",
    "BASELINE_SELECTION_RULE",
    "CLAIMS_SCHEMA",
    "COMPARISON_SCHEMA",
    "DEFAULT_BASELINE_MAX_SELECT",
    "LLM_STATUS_FAILED",
    "LLM_STATUS_NOT_CALLED",
    "LLM_STATUS_SELECTED",
    "LLM_STATUS_WAIT",
    "MANIFEST_SCHEMA",
    "NOT_SELECTED_SELECTION_RULE",
    "SELECTION_SOURCES",
    "SELECTION_SOURCE_DETERMINISTIC",
    "SELECTION_SOURCE_LLM",
    "ShadowApprovalError",
    "ShadowApprovalGate",
    "ShadowComparisonGate",
    "ShadowEntryApprovalGate",
    "ShadowReservation",
    "ShadowScenarioIdentity",
    "build_approved_shadow_manifest",
    "deactivate_shadow_manifest",
    "publish_approved_shadow_manifest",
    "shadow_identity_for_candidate",
]
