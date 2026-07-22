"""Human decision contract for measured improvement candidates.

An approval freezes a bounded Shadow trial contract.  It never edits strategy source, changes a
weight, or activates a policy; those remain separate implementation and rollout actions.
"""
from __future__ import annotations

import hashlib
import json
from datetime import datetime
from pathlib import Path
from typing import Any

_ACTIONS = {"APPROVE", "REJECT", "EDIT"}
_EDITABLE_FIELDS = {"sample_floor", "success_metric", "rollback_trigger"}


def improvement_source_sha256(record: dict[str, Any]) -> str:
    payload = json.dumps(
        record, ensure_ascii=False, sort_keys=True, separators=(",", ":"), allow_nan=False
    ).encode("utf-8")
    return hashlib.sha256(payload).hexdigest()


def _trial_id_for(config_name: str) -> str:
    slug = config_name.replace(":", "-").replace("+", "_AND_").replace(" ", "")
    return f"improve-{slug}"


def _promoted(record: dict[str, Any], config_name: str) -> bool:
    rows = record.get("promoted")
    return isinstance(rows, list) and any(
        isinstance(row, dict)
        and row.get("config_name") == config_name
        and row.get("promoted") is True
        for row in rows
    )


def _trial_hint(record: dict[str, Any], config_name: str) -> dict[str, Any]:
    hints = record.get("aibrain_trial_contract_hint")
    expected_id = _trial_id_for(config_name)
    if not isinstance(hints, list):
        raise ValueError("promoted config has no trial contract hint")
    matches = [row for row in hints if isinstance(row, dict) and row.get("trial_id") == expected_id]
    if len(matches) != 1:
        raise ValueError("promoted config must have exactly one matching trial contract hint")
    return dict(matches[0])


def _validate_decided_at(value: str) -> str:
    try:
        parsed = datetime.fromisoformat(value)
    except (TypeError, ValueError) as exc:
        raise ValueError("decided_at must be an ISO timestamp") from exc
    if parsed.tzinfo is None:
        raise ValueError("decided_at must be timezone-aware")
    return value


def _freeze_trial(hint: dict[str, Any], edits: dict[str, Any]) -> dict[str, Any]:
    unknown = sorted(set(edits) - _EDITABLE_FIELDS)
    if unknown:
        raise ValueError(f"unsupported edit field(s): {', '.join(unknown)}")
    base_floor = hint.get("sample_floor")
    if isinstance(base_floor, bool) or not isinstance(base_floor, int) or base_floor < 1:
        raise ValueError("trial hint sample_floor must be a positive integer")
    floor = edits.get("sample_floor", base_floor)
    if isinstance(floor, bool) or not isinstance(floor, int) or floor < base_floor:
        raise ValueError(f"sample_floor cannot be lower than evidence floor {base_floor}")

    success = edits.get("success_metric", hint.get("success_metric"))
    rollback = edits.get("rollback_trigger", hint.get("rollback_trigger"))
    for name, value in (("success_metric", success), ("rollback_trigger", rollback)):
        if not isinstance(value, str) or not value.strip() or len(value) > 1_000:
            raise ValueError(f"{name} must be a non-empty string up to 1000 characters")
    trial_id = hint.get("trial_id")
    start = hint.get("start")
    if not isinstance(trial_id, str) or not trial_id or not isinstance(start, str) or not start:
        raise ValueError("trial hint identity is incomplete")
    return {
        "schema_version": "improvement_trial.v1",
        "trial_id": trial_id,
        "start": start,
        "sample_floor": floor,
        "success_metric": success.strip(),
        "rollback_trigger": rollback.strip(),
    }


def build_improvement_decision(
    record: dict[str, Any],
    *,
    source_file: str,
    config_name: str,
    action: str,
    reason: str,
    edits: dict[str, Any],
    decided_at: str,
) -> dict[str, Any]:
    """Validate an operator decision and return an immutable audit payload."""
    if Path(source_file).name != source_file or not source_file.endswith(".json"):
        raise ValueError("source_file must be a JSON basename")
    if action not in _ACTIONS:
        raise ValueError(f"unsupported action: {action!r}")
    if not isinstance(reason, str) or not reason.strip() or len(reason) > 1_000:
        raise ValueError("reason must be a non-empty string up to 1000 characters")
    if not isinstance(config_name, str) or not config_name:
        raise ValueError("config_name is required")
    if not isinstance(edits, dict):
        raise ValueError("edits must be an object")
    if not _promoted(record, config_name):
        raise ValueError("config is not a promoted candidate in the source record")

    trial: dict[str, Any] | None = None
    if action != "REJECT":
        if record.get("selection_mode") != "held_out" or record.get("f2_caveat_applies") is True:
            raise ValueError("approval requires held_out evidence without an F2 caveat")
        if record.get("insufficient_evidence") is True:
            raise ValueError("insufficient-evidence record cannot be approved")
        trial = _freeze_trial(_trial_hint(record, config_name), edits)
    elif edits:
        raise ValueError("REJECT does not accept edits")

    source_sha256 = improvement_source_sha256(record)
    at = _validate_decided_at(decided_at)
    decision_key = f"{source_sha256}:{config_name}:{action}:{at}"
    return {
        "schema_version": "improvement_decision.v1",
        "decision_id": hashlib.sha256(decision_key.encode("utf-8")).hexdigest()[:24],
        "source_file": source_file,
        "source_sha256": source_sha256,
        "config_name": config_name,
        "action": action,
        "status": (
            "REJECTED" if action == "REJECT"
            else "EDITED_FOR_TRIAL" if action == "EDIT"
            else "APPROVED_FOR_TRIAL"
        ),
        "reason": reason.strip(),
        "decided_at": at,
        "trial_contract": trial,
        "applies_strategy_change": False,
    }


__all__ = ["build_improvement_decision", "improvement_source_sha256"]
