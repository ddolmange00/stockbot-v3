"""Typed, durable runtime-control request and terminal-receipt ledger.

This module has no broker, PID-signal, launchd, or restart-script capability.  A
separate supervisor consumer may apply a validated request; desk processes only
append requests and read receipts.
"""
from __future__ import annotations

import re
import uuid
from collections.abc import Callable
from dataclasses import dataclass, field
from datetime import UTC, datetime
from enum import StrEnum
from pathlib import Path
from typing import Any

from stockbot.shared.utils.atomic_json import (
    JsonStateRead,
    read_json_or_none,
    read_json_state,
    write_json,
)
from stockbot.shared.utils.time_utils import utc_now_iso

REQUEST_SCHEMA = "runtime_control_request.v1"
RECEIPT_SCHEMA = "runtime_control_receipt.v1"
_ID_RE = re.compile(r"\A[A-Za-z0-9._:-]{1,160}\Z")


class ControlAction(StrEnum):
    START_ENGINE = "START_ENGINE"
    STOP_ENGINE = "STOP_ENGINE"
    STATUS = "STATUS"
    ARM_ENTRY_COHORT = "ARM_ENTRY_COHORT"
    DISARM_ENTRY = "DISARM_ENTRY"


class ReceiptStatus(StrEnum):
    PENDING = "PENDING"
    COMPLETED = "COMPLETED"
    REJECTED = "REJECTED"
    FAILED = "FAILED"


_TERMINAL = frozenset({ReceiptStatus.COMPLETED, ReceiptStatus.REJECTED, ReceiptStatus.FAILED})


def _aware_iso(value: object, field_name: str) -> str:
    if not isinstance(value, str) or not value:
        raise ValueError(f"{field_name} is required")
    try:
        parsed = datetime.fromisoformat(value.replace("Z", "+00:00"))
    except ValueError as exc:
        raise ValueError(f"{field_name} must be ISO datetime") from exc
    if parsed.tzinfo is None:
        raise ValueError(f"{field_name} must be timezone-aware")
    return parsed.astimezone(UTC).isoformat()


def _valid_id(value: object, field_name: str) -> str:
    if not isinstance(value, str) or _ID_RE.fullmatch(value) is None:
        raise ValueError(f"invalid {field_name}")
    return value


@dataclass(frozen=True)
class ControlRequest:
    request_id: str
    action: ControlAction
    requested_at_utc: str
    requested_by: str
    reason: str
    expected_boot_id: str | None = None
    payload: dict[str, Any] = field(default_factory=dict)

    def __post_init__(self) -> None:
        _valid_id(self.request_id, "request_id")
        object.__setattr__(self, "requested_at_utc", _aware_iso(
            self.requested_at_utc, "requested_at_utc"
        ))
        if not self.requested_by.strip():
            raise ValueError("requested_by is required")
        if not self.reason.strip():
            raise ValueError("reason is required")
        if self.expected_boot_id is not None:
            _valid_id(self.expected_boot_id, "expected_boot_id")
        if not isinstance(self.payload, dict):
            raise ValueError("payload must be an object")
        normalized = dict(self.payload)
        if self.action is ControlAction.ARM_ENTRY_COHORT:
            scan_run_id = _valid_id(normalized.get("scan_run_id"), "scan_run_id")
            evidence_revision = _valid_id(
                normalized.get("evidence_revision"), "evidence_revision"
            )
            raw_ids = normalized.get("scenario_ids")
            if not isinstance(raw_ids, list) or not raw_ids:
                raise ValueError("scenario_ids must be a non-empty list")
            scenario_ids = sorted({_valid_id(v, "scenario_id") for v in raw_ids})
            raw_revisions = normalized.get("scenario_revisions")
            if not isinstance(raw_revisions, dict):
                raise ValueError("scenario_revisions must be an object")
            scenario_revisions = {
                _valid_id(key, "scenario_id"): _valid_id(value, "scenario_revision")
                for key, value in raw_revisions.items()
            }
            if set(scenario_revisions) != set(scenario_ids):
                raise ValueError("scenario_revisions must exactly cover scenario_ids")
            expires_at = _aware_iso(normalized.get("expires_at"), "expires_at")
            if datetime.fromisoformat(expires_at) <= datetime.fromisoformat(self.requested_at_utc):
                raise ValueError("expires_at must be after requested_at_utc")
            normalized = {
                "scan_run_id": scan_run_id,
                "scenario_ids": scenario_ids,
                "scenario_revisions": {
                    scenario_id: scenario_revisions[scenario_id]
                    for scenario_id in scenario_ids
                },
                "evidence_revision": evidence_revision,
                "expires_at": expires_at,
            }
        elif normalized:
            raise ValueError(f"{self.action.value} payload must be empty")
        object.__setattr__(self, "payload", normalized)

    @classmethod
    def new(
        cls,
        *,
        action: ControlAction,
        requested_by: str,
        reason: str,
        payload: dict[str, Any] | None = None,
        expected_boot_id: str | None = None,
        request_id: str | None = None,
        requested_at_utc: str | None = None,
    ) -> ControlRequest:
        return cls(
            request_id=request_id or f"ctl-{uuid.uuid4().hex}",
            action=action,
            requested_at_utc=requested_at_utc or utc_now_iso(),
            requested_by=requested_by,
            reason=reason,
            expected_boot_id=expected_boot_id,
            payload=payload or {},
        )

    def to_dict(self) -> dict[str, Any]:
        return {
            "schema": REQUEST_SCHEMA,
            "request_id": self.request_id,
            "action": self.action.value,
            "requested_at_utc": self.requested_at_utc,
            "requested_by": self.requested_by,
            "reason": self.reason,
            "expected_boot_id": self.expected_boot_id,
            "payload": dict(self.payload),
        }

    @classmethod
    def from_dict(cls, raw: object) -> ControlRequest:
        if not isinstance(raw, dict) or raw.get("schema") != REQUEST_SCHEMA:
            raise ValueError("unsupported runtime control request schema")
        return cls(
            request_id=str(raw["request_id"]),
            action=ControlAction(str(raw["action"])),
            requested_at_utc=str(raw["requested_at_utc"]),
            requested_by=str(raw["requested_by"]),
            reason=str(raw["reason"]),
            expected_boot_id=(
                str(raw["expected_boot_id"]) if raw.get("expected_boot_id") is not None else None
            ),
            payload=raw.get("payload", {}),
        )


@dataclass(frozen=True)
class ControlReceipt:
    request_id: str
    action: ControlAction
    status: ReceiptStatus
    decided_at_utc: str
    detail: str
    observed_boot_id: str | None = None
    result: dict[str, Any] = field(default_factory=dict)

    def __post_init__(self) -> None:
        _valid_id(self.request_id, "request_id")
        if self.status not in _TERMINAL:
            raise ValueError("persisted receipt status must be terminal")
        object.__setattr__(self, "decided_at_utc", _aware_iso(
            self.decided_at_utc, "decided_at_utc"
        ))
        if not self.detail.strip():
            raise ValueError("detail is required")
        if self.observed_boot_id is not None:
            _valid_id(self.observed_boot_id, "observed_boot_id")
        if not isinstance(self.result, dict):
            raise ValueError("result must be an object")

    def to_dict(self) -> dict[str, Any]:
        return {
            "schema": RECEIPT_SCHEMA,
            "request_id": self.request_id,
            "action": self.action.value,
            "status": self.status.value,
            "decided_at_utc": self.decided_at_utc,
            "detail": self.detail,
            "observed_boot_id": self.observed_boot_id,
            "result": dict(self.result),
        }

    @classmethod
    def from_dict(cls, raw: object) -> ControlReceipt:
        if not isinstance(raw, dict) or raw.get("schema") != RECEIPT_SCHEMA:
            raise ValueError("unsupported runtime control receipt schema")
        return cls(
            request_id=str(raw["request_id"]),
            action=ControlAction(str(raw["action"])),
            status=ReceiptStatus(str(raw["status"])),
            decided_at_utc=str(raw["decided_at_utc"]),
            detail=str(raw["detail"]),
            observed_boot_id=(
                str(raw["observed_boot_id"]) if raw.get("observed_boot_id") is not None else None
            ),
            result=raw.get("result", {}),
        )


class RuntimeControlStore:
    def __init__(self, state_root: str | Path) -> None:
        self.root = Path(state_root).resolve() / "runtime_control"
        self.requests = self.root / "requests"
        self.receipts = self.root / "receipts"

    def submit(self, request: ControlRequest) -> ControlRequest:
        path = self.requests / f"{request.request_id}.json"
        prior = read_json_or_none(path)
        if prior is not None:
            existing = ControlRequest.from_dict(prior)
            if existing != request:
                raise ValueError("request_id conflict")
            return existing
        write_json(path, request.to_dict())
        return request

    def record_receipt(self, receipt: ControlReceipt) -> ControlReceipt:
        path = self.receipts / f"{receipt.request_id}.json"
        prior = read_json_or_none(path)
        if prior is not None:
            existing = ControlReceipt.from_dict(prior)
            if existing != receipt:
                raise ValueError("terminal receipt conflict")
            return existing
        request_raw = read_json_or_none(self.requests / f"{receipt.request_id}.json")
        if request_raw is None:
            raise ValueError("receipt request does not exist")
        request = ControlRequest.from_dict(request_raw)
        if request.action is not receipt.action:
            raise ValueError("receipt action mismatch")
        write_json(path, receipt.to_dict())
        return receipt

    def pending(self) -> tuple[ControlRequest, ...]:
        if not self.requests.exists():
            return ()
        result = []
        for path in sorted(self.requests.glob("*.json")):
            if (self.receipts / path.name).exists():
                continue
            raw = read_json_or_none(path)
            result.append(ControlRequest.from_dict(raw))
        return tuple(result)

    def receipt(self, request_id: str) -> ControlReceipt | None:
        raw = read_json_or_none(self.receipts / f"{_valid_id(request_id, 'request_id')}.json")
        return None if raw is None else ControlReceipt.from_dict(raw)

    def all_receipts(self) -> tuple[ControlReceipt, ...]:
        if not self.receipts.exists():
            return ()
        result = []
        for path in sorted(self.receipts.glob("*.json")):
            result.append(ControlReceipt.from_dict(read_json_or_none(path)))
        return tuple(sorted(result, key=lambda item: (item.decided_at_utc, item.request_id)))


def entry_cohort_allows(
    state_root: str | Path,
    *,
    scenario_id: str,
    scenario_revision: str | None,
    match_set_id: str | None,
    now_utc: str | None = None,
) -> bool:
    """Fail-closed exact ARM check used immediately before a new-exposure fire marker."""
    if not scenario_id or not scenario_revision or not match_set_id:
        return False
    raw = read_json_state(Path(state_root).resolve() / "entry_arm_cohort.json")
    if raw in (JsonStateRead.MISSING, JsonStateRead.UNREADABLE) or not isinstance(raw, dict):
        return False
    if raw.get("schema") != "entry_arm_cohort.v1":
        return False
    if raw.get("active") is not True:
        return False
    scenario_ids = raw.get("scenario_ids")
    if not isinstance(scenario_ids, list) or scenario_id not in scenario_ids:
        return False
    scenario_revisions = raw.get("scenario_revisions")
    if not isinstance(scenario_revisions, dict):
        return False
    if scenario_revisions.get(scenario_id) != scenario_revision:
        return False
    if raw.get("evidence_revision") != match_set_id:
        return False
    try:
        expires = datetime.fromisoformat(str(raw["expires_at"]).replace("Z", "+00:00"))
        now = datetime.fromisoformat(_aware_iso(now_utc or utc_now_iso(), "now_utc"))
    except (KeyError, TypeError, ValueError):
        return False
    if expires.tzinfo is None:
        return False
    return now < expires.astimezone(UTC)


def validate_arm_against_evaluations(
    state_root: str | Path,
    request: ControlRequest,
    *,
    now_utc: str | None = None,
) -> tuple[bool, str]:
    """Validate an ARM request against exact READY evaluation revisions."""
    from stockbot.analysis.nominate_candidate import (
        EvaluationRequestState,
        ScenarioEvaluationStore,
    )

    if request.action is not ControlAction.ARM_ENTRY_COHORT:
        return False, "request is not ARM_ENTRY_COHORT"
    now = datetime.fromisoformat(_aware_iso(now_utc or utc_now_iso(), "now_utc"))
    catalog = ScenarioEvaluationStore(state_root).load_all()
    if catalog.errors:
        return False, "scenario evaluation ledger contains unreadable records"
    expected_ids = set(request.payload["scenario_ids"])
    expected_revisions = request.payload["scenario_revisions"]
    requested_expiry = datetime.fromisoformat(request.payload["expires_at"])
    matched: dict[str, list[Any]] = {scenario_id: [] for scenario_id in expected_ids}
    for evaluation in catalog.requests:
        if (
            evaluation.scenario_id in expected_ids
            and evaluation.scan_run_id == request.payload["scan_run_id"]
            and evaluation.match_set_id == request.payload["evidence_revision"]
        ):
            matched[evaluation.scenario_id].append(evaluation)
    for scenario_id, rows in matched.items():
        if len(rows) != 1:
            return False, f"scenario {scenario_id} exact evaluation count is {len(rows)}"
        evaluation = rows[0]
        if evaluation.state is not EvaluationRequestState.READY:
            return False, f"scenario {scenario_id} is not READY"
        valid_until = datetime.fromisoformat(evaluation.valid_until.replace("Z", "+00:00"))
        if valid_until.tzinfo is None or now >= valid_until.astimezone(UTC):
            return False, f"scenario {scenario_id} evaluation expired"
        if requested_expiry > valid_until.astimezone(UTC):
            return False, f"scenario {scenario_id} ARM expiry exceeds evaluation validity"
        if expected_revisions[scenario_id] != evaluation.scenario_revision:
            return False, f"scenario {scenario_id} requested revision mismatch"
        if evaluation.timeline[-1].evidence_revision != evaluation.scenario_revision:
            return False, f"scenario {scenario_id} READY revision mismatch"
    return True, "exact READY scenario cohort verified"


def consume_runtime_control_requests(
    state_root: str | Path,
    *,
    now_utc: str | None = None,
    open_position_count: int | None = None,
    working_order_count: int | None = None,
    validate_arm: Callable[[ControlRequest], tuple[bool, str]] | None = None,
    cohort_gate_wired: bool = False,
    start_runtime: Callable[[], tuple[bool, str]] | None = None,
    stop_runtime: Callable[[object], tuple[bool, str]] | None = None,
) -> int:
    """Single supervisor-side consumer. It never signals a PID or invokes a script."""
    from stockbot.shared.legacy_retirement import require_legacy_authority
    require_legacy_authority()
    from stockbot.app.runtime.runtime_manifest import (
        DESIRED_MANAGE_ONLY,
        DESIRED_RUNNING,
        DESIRED_STOPPED,
        read_runtime_manifest,
        update_runtime_desired_state,
    )

    if (
        (open_position_count is not None and open_position_count < 0)
        or (working_order_count is not None and working_order_count < 0)
    ):
        raise ValueError("exposure counts must be non-negative")
    store = RuntimeControlStore(state_root)
    root = Path(state_root).resolve()
    now = _aware_iso(now_utc or utc_now_iso(), "now_utc")
    handled = 0
    for request in store.pending():
        manifest = read_runtime_manifest(root)
        observed_boot = manifest.boot_id if manifest is not None else None

        def finish(
            status: ReceiptStatus,
            detail: str,
            result: dict[str, Any] | None = None,
            *,
            _request: ControlRequest = request,
            _observed_boot: str | None = observed_boot,
        ) -> None:
            store.record_receipt(ControlReceipt(
                request_id=_request.request_id,
                action=_request.action,
                status=status,
                decided_at_utc=now,
                detail=detail,
                observed_boot_id=_observed_boot,
                result=result or {},
            ))

        try:
            if (
                request.expected_boot_id is not None
                and request.expected_boot_id != observed_boot
            ):
                finish(ReceiptStatus.REJECTED, "runtime boot identity mismatch")
            elif request.action is ControlAction.STATUS:
                finish(ReceiptStatus.COMPLETED, "runtime status observed", {
                    "manifest": manifest.to_dict() if manifest is not None else None,
                    "open_position_count": open_position_count,
                    "working_order_count": working_order_count,
                })
            elif request.action is ControlAction.DISARM_ENTRY:
                write_json(root / "entry_pause.json", {
                    "active": True, "reason": request.reason,
                    "requested_by": request.requested_by, "at": now,
                    "request_id": request.request_id,
                })
                prior_arm = read_json_state(root / "entry_arm_cohort.json")
                if isinstance(prior_arm, dict):
                    write_json(root / "entry_arm_cohort.json", {
                        **prior_arm, "active": False, "revoked_at_utc": now,
                        "revoked_by_request_id": request.request_id,
                    })
                finish(ReceiptStatus.COMPLETED, "new entry disarmed")
            elif request.action is ControlAction.ARM_ENTRY_COHORT:
                if datetime.fromisoformat(str(request.payload["expires_at"])) <= datetime.fromisoformat(now):
                    finish(ReceiptStatus.REJECTED, "ARM cohort request expired")
                elif validate_arm is None:
                    finish(ReceiptStatus.REJECTED, "ARM evidence validator unavailable")
                else:
                    valid, detail = validate_arm(request)
                    if not valid:
                        finish(ReceiptStatus.REJECTED, detail or "ARM evidence rejected")
                    elif not cohort_gate_wired:
                        finish(
                            ReceiptStatus.REJECTED,
                            "exact cohort execution gate is not wired; entry remains disarmed",
                        )
                    else:
                        # Exact immutable cohort: later scan runs cannot expand this file in place.
                        write_json(root / "entry_arm_cohort.json", {
                            "schema": "entry_arm_cohort.v1",
                            "active": True,
                            "request_id": request.request_id,
                            **request.payload,
                            "armed_at_utc": now,
                        })
                        write_json(root / "entry_pause.json", {
                            "active": False, "reason": request.reason,
                            "requested_by": request.requested_by, "at": now,
                            "request_id": request.request_id,
                        })
                        finish(ReceiptStatus.COMPLETED, detail or "entry cohort armed", {
                            "scan_run_id": request.payload["scan_run_id"],
                            "scenario_ids": request.payload["scenario_ids"],
                            "scenario_revisions": request.payload["scenario_revisions"],
                        })
            elif request.action is ControlAction.STOP_ENGINE:
                if manifest is None:
                    finish(ReceiptStatus.REJECTED, "runtime manifest missing or corrupt")
                elif open_position_count is None or working_order_count is None:
                    finish(
                        ReceiptStatus.REJECTED,
                        "current position/order exposure is not proven; STOP refused",
                    )
                else:
                    # Freeze new exposure before changing runtime intent.
                    write_json(root / "entry_pause.json", {
                        "active": True, "reason": request.reason,
                        "requested_by": request.requested_by, "at": now,
                        "request_id": request.request_id,
                    })
                    exposed = open_position_count > 0 or working_order_count > 0
                    desired = DESIRED_MANAGE_ONLY if exposed else DESIRED_STOPPED
                    if not exposed and stop_runtime is None:
                        finish(
                            ReceiptStatus.REJECTED,
                            "controlled termination executor is not wired",
                        )
                        handled += 1
                        continue
                    updated = update_runtime_desired_state(
                        root, desired_state=desired,
                        expected_boot_id=manifest.boot_id, now_utc=now,
                    )
                    if updated is None:
                        finish(ReceiptStatus.REJECTED, "runtime identity changed during request")
                    elif not exposed:
                        stopped, stop_detail = stop_runtime(updated)
                        finish(
                            ReceiptStatus.COMPLETED if stopped else ReceiptStatus.FAILED,
                            stop_detail or (
                                "runtime stopped" if stopped else "runtime termination not observed"
                            ),
                            {"disposition": "STOPPED", "open_position_count": 0,
                             "working_order_count": 0},
                        )
                    else:
                        disposition = "MANAGE_ONLY" if exposed else "STOPPED"
                        finish(ReceiptStatus.COMPLETED, f"runtime desired state set to {desired}", {
                            "disposition": disposition,
                            "open_position_count": open_position_count,
                            "working_order_count": working_order_count,
                        })
            elif request.action is ControlAction.START_ENGINE:
                if manifest is None:
                    finish(ReceiptStatus.REJECTED, "runtime manifest missing; bootstrap is not wired")
                elif start_runtime is None:
                    finish(ReceiptStatus.REJECTED, "controlled start executor is not wired")
                else:
                    updated = update_runtime_desired_state(
                        root, desired_state=DESIRED_RUNNING,
                        expected_boot_id=manifest.boot_id, now_utc=now,
                    )
                    if updated is None:
                        finish(ReceiptStatus.REJECTED, "runtime identity changed during request")
                    else:
                        started, start_detail = start_runtime()
                        current = read_runtime_manifest(root)
                        proven = bool(
                            started and current is not None and current.boot_id != manifest.boot_id
                        )
                        finish(
                            ReceiptStatus.COMPLETED if proven else ReceiptStatus.FAILED,
                            start_detail or (
                                "new runtime observed" if proven else "new runtime not observed"
                            ),
                            {"previous_boot_id": manifest.boot_id,
                             "observed_boot_id": current.boot_id if current is not None else None},
                        )
            else:  # pragma: no cover - enum exhaustiveness guard
                finish(ReceiptStatus.REJECTED, "unsupported control action")
        except Exception as exc:
            # A terminal failure receipt prevents poison-request replay while preserving the error.
            finish(ReceiptStatus.FAILED, f"{type(exc).__name__}: {exc}")
        handled += 1
    return handled


__all__ = [
    "ControlAction", "ControlReceipt", "ControlRequest", "ReceiptStatus",
    "RuntimeControlStore",
    "consume_runtime_control_requests",
    "entry_cohort_allows",
    "validate_arm_against_evaluations",
]
