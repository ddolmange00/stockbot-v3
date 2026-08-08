"""Revision-pinned, Shadow-only approval and FIRST_VALID_WINS claim ledger.

This module has no broker or order capability.  It converts an LLM proposal into
an exact deterministic allow-list and is consumed only before ShadowBook creates
new counterfactual exposure.
"""
from __future__ import annotations

import contextlib
import hashlib
import json
import uuid
from collections.abc import Mapping, Sequence
from dataclasses import dataclass
from datetime import UTC, datetime, timedelta
from pathlib import Path
from typing import Any

from trade.application.nominate_candidate import (
    EvaluationRequestState,
    ScenarioEvaluationRequest,
    ScenarioEvaluationStore,
)
from trade.entry.scenario_queue import ScenarioQueueStore, ScenarioRecord
from trade.shared.contracts.candidate_schema import CandidateItem
from trade.shared.contracts.scenario_match import ScenarioMatchStatus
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
            "scenario_id", "scenario_revision", "candidate_id", "scan_run_id",
            "match_set_id", "symbol", "playbook", "strategy_id", "bar_revision",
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
        return cls(**{field: _text(raw.get(field), field) for field in (
            "scenario_id", "scenario_revision", "candidate_id", "scan_run_id",
            "match_set_id", "symbol", "playbook", "strategy_id", "bar_revision",
            "valid_until",
        )})


def shadow_identity_for_candidate(
    candidate: CandidateItem, playbook: str,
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
        outcome for outcome in match_set.outcomes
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
            "scenario_id", "scenario_revision", "candidate_id", "scan_run_id",
            "match_set_id", "symbol", "playbook", "bar_revision",
        )
    }


def _canonical_id(payload: Mapping[str, Any]) -> str:
    encoded = json.dumps(payload, ensure_ascii=False, sort_keys=True, separators=(",", ":"))
    return "shadow-approval-" + hashlib.sha256(encoded.encode()).hexdigest()[:24]


def build_approved_shadow_manifest(
    plan: Mapping[str, Any], *, records: Sequence[ScenarioRecord],
    evaluations: Sequence[ScenarioEvaluationRequest], now: datetime,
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
            key: value for key, value in identity.to_dict().items()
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
        scenarios.append({
            **identity.to_dict(),
            "evidence_set_id": evaluation.evidence_set_id,
            "priority": priority,
            "conviction": conviction,
        })
        expiries.extend((identity_expiry, record_expiry))

    generated = _aware(
        plan.get("generated_at_utc") or now_utc.isoformat(), "generated_at_utc"
    )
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
        "source_snapshot_id": _text(plan.get("source_snapshot_id"), "source_snapshot_id"),
        "source_prompt_revision": _text(plan.get("prompt_revision"), "prompt_revision"),
        "desk_stance": stance,
        "active": active,
        "expires_at": (min(expiries).isoformat() if expiries else generated_iso),
        "scenarios": scenarios,
        "execution_authority": "SHADOW_ONLY",
        "eligible_for_live": False,
        "order_calls": 0,
    }
    body["manifest_id"] = _canonical_id(body)
    return body


def publish_approved_shadow_manifest(
    plan: Mapping[str, Any], *, state_dir: str | Path, now: datetime,
) -> dict[str, Any]:
    """Load the current ledgers, validate, then atomically replace the Shadow allow-list."""
    root = Path(state_dir)
    records = ScenarioQueueStore(scenario_queue_path(root)).records_watching()
    catalog = ScenarioEvaluationStore(root).load_all()
    if catalog.errors:
        raise ShadowApprovalError("scenario evaluation ledger contains unreadable records")
    manifest = build_approved_shadow_manifest(
        plan, records=records, evaluations=catalog.requests, now=now,
    )
    write_json(shadow_approval_manifest_path(root), manifest)
    return manifest


def deactivate_shadow_manifest(
    state_dir: str | Path, *, now: datetime, reason: str,
) -> dict[str, Any]:
    """Atomically revoke stale approval after plan generation or validation failure."""
    if now.tzinfo is None:
        raise ShadowApprovalError("now must be timezone-aware")
    generated = now.astimezone(UTC).isoformat()
    body: dict[str, Any] = {
        "schema": MANIFEST_SCHEMA,
        "generated_at_utc": generated,
        "source_plan_fingerprint": None,
        "source_snapshot_id": None,
        "source_prompt_revision": None,
        "desk_stance": "WAIT",
        "active": False,
        "expires_at": generated,
        "scenarios": [],
        "deactivation_reason": _text(reason, "reason")[:300],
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
    already_committed: bool = False


class ShadowApprovalGate:
    """Fail-closed reader and durable symbol-level claim writer for one state root."""

    def __init__(self, state_dir: str | Path) -> None:
        self._manifest_path = shadow_approval_manifest_path(state_dir)
        self._claims_path = shadow_approval_claims_path(state_dir)
        self._lock_path = self._claims_path.with_suffix(self._claims_path.suffix + ".lock")

    def _manifest_entry(
        self, identity: ShadowScenarioIdentity, now: datetime,
    ) -> tuple[dict[str, Any], dict[str, Any]] | None:
        if now.tzinfo is None:
            return None
        raw = read_json_state(self._manifest_path)
        if raw in (JsonStateRead.MISSING, JsonStateRead.UNREADABLE) or not isinstance(raw, dict):
            return None
        if (
            raw.get("schema") != MANIFEST_SCHEMA
            or raw.get("active") is not True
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
            if now.astimezone(UTC) >= _aware(raw.get("expires_at"), "expires_at"):
                return None
        except ShadowApprovalError:
            return None
        rows = raw.get("scenarios")
        if not isinstance(rows, list):
            return None
        matches = [
            row for row in rows
            if isinstance(row, dict)
            and all(row.get(key) == value for key, value in identity.to_dict().items())
        ]
        if len(matches) != 1:
            return None
        return raw, matches[0]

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
        self, identity: ShadowScenarioIdentity, *, now: datetime,
    ) -> ShadowReservation | None:
        approved = self._manifest_entry(identity, now)
        if approved is None:
            return None
        manifest, entry = approved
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
                        manifest_id=str(manifest["manifest_id"]), identity=identity,
                        claim_token=token,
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
                manifest_id=str(manifest["manifest_id"]), identity=identity, claim_token=token,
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


__all__ = [
    "CLAIMS_SCHEMA", "MANIFEST_SCHEMA", "ShadowApprovalError", "ShadowApprovalGate",
    "ShadowReservation", "ShadowScenarioIdentity", "build_approved_shadow_manifest",
    "deactivate_shadow_manifest", "publish_approved_shadow_manifest",
    "shadow_identity_for_candidate",
]
