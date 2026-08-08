"""Durable LAB experiment runner over the production replay decision contracts."""
from __future__ import annotations

import hashlib
from collections.abc import Callable
from datetime import datetime
from pathlib import Path
from typing import Any

from trade.shared.contracts.candidate_schema import parse_candidate_file
from trade.shared.contracts.experiment import (
    ExperimentKind,
    ExperimentReceipt,
    ExperimentRequest,
    ExperimentStatus,
)
from trade.shared.utils.atomic_json import read_json_or_none, write_json
from trade.shared.utils.time_utils import utc_now_iso

DECISION_CONTRACT = {
    "manage": "trade.manage.position_manager.PositionManager",
    "replay": "trade.learn.measurement.manage_resim_replay.load_and_replay",
    "cost": "trade.shared.quant.cost_model.DEFAULT_KR_COST",
    "lookahead": (
        "trade.learn.measurement.reject_tracker.backtest_overfitting_runner."
        "build_signal_paths"
    ),
}


class ExperimentStore:
    def __init__(self, state_root: str | Path) -> None:
        root = Path(state_root).resolve() / "experiments"
        self.requests = root / "requests"
        self.receipts = root / "receipts"
        self.progress = root / "progress"

    def submit(self, request: ExperimentRequest) -> ExperimentRequest:
        request.assert_identity()
        path = self.requests / f"{request.experiment_id}.json"
        prior = read_json_or_none(path)
        if prior is not None:
            existing = ExperimentRequest.from_dict(prior)
            if existing != request:
                raise ValueError("experiment request identity conflict")
            return existing
        write_json(path, request.to_dict())
        return request

    def request(self, experiment_id: str) -> ExperimentRequest | None:
        raw = read_json_or_none(self.requests / f"{experiment_id}.json")
        return None if raw is None else ExperimentRequest.from_dict(raw)

    def receipt(self, experiment_id: str) -> ExperimentReceipt | None:
        raw = read_json_or_none(self.receipts / f"{experiment_id}.json")
        return None if raw is None else ExperimentReceipt.from_dict(raw)

    def all_requests(self) -> tuple[ExperimentRequest, ...]:
        if not self.requests.exists():
            return ()
        rows = [
            ExperimentRequest.from_dict(read_json_or_none(path))
            for path in sorted(self.requests.glob("*.json"))
        ]
        return tuple(sorted(rows, key=lambda row: (row.requested_at_utc, row.experiment_id)))

    def record_receipt(self, receipt: ExperimentReceipt) -> ExperimentReceipt:
        if self.request(receipt.experiment_id) is None:
            raise ValueError("experiment request does not exist")
        path = self.receipts / f"{receipt.experiment_id}.json"
        prior = read_json_or_none(path)
        if prior is not None:
            existing = ExperimentReceipt.from_dict(prior)
            if existing != receipt:
                raise ValueError("terminal experiment receipt conflict")
            return existing
        write_json(path, receipt.to_dict())
        return receipt

    def all_receipts(self) -> tuple[ExperimentReceipt, ...]:
        if not self.receipts.exists():
            return ()
        rows = [
            ExperimentReceipt.from_dict(read_json_or_none(path))
            for path in sorted(self.receipts.glob("*.json"))
        ]
        return tuple(sorted(rows, key=lambda row: (row.completed_at_utc, row.experiment_id)))

    def record_progress(
        self,
        experiment_id: str,
        *,
        phase: str,
        completed_steps: int,
        total_steps: int,
        at_utc: str,
    ) -> None:
        if self.request(experiment_id) is None:
            raise ValueError("experiment request does not exist")
        write_json(self.progress / f"{experiment_id}.json", {
            "schema": "experiment_progress.v1",
            "experiment_id": experiment_id,
            "phase": phase,
            "completed_steps": completed_steps,
            "total_steps": total_steps,
            "at_utc": at_utc,
        })

    def progress_record(self, experiment_id: str) -> dict[str, Any] | None:
        raw = read_json_or_none(self.progress / f"{experiment_id}.json")
        if raw is None:
            return None
        if raw.get("schema") != "experiment_progress.v1":
            raise ValueError("unsupported experiment progress schema")
        return raw


def _validate_datasets(request: ExperimentRequest) -> dict[str, int]:
    cutoff = datetime.fromisoformat(request.pit_cutoff)
    total_bytes = 0
    candidate_rows = 0
    candidate_documents = 0
    for dataset in request.datasets:
        path = Path(dataset.path)
        data = path.read_bytes()
        if hashlib.sha256(data).hexdigest() != dataset.sha256 or len(data) != dataset.size_bytes:
            raise ValueError(f"dataset digest changed: {path.name}")
        raw = read_json_or_none(path)
        parsed = parse_candidate_file(raw)
        created = datetime.fromisoformat(parsed.created_at_utc.replace("Z", "+00:00"))
        if created > cutoff:
            raise ValueError(f"dataset created after PIT cutoff: {path.name}")
        total_bytes += dataset.size_bytes
        candidate_documents += 1
        candidate_rows += len(parsed.candidates)
    return {
        "dataset_count": len(request.datasets),
        "dataset_bytes": total_bytes,
        "candidate_documents": candidate_documents,
        "candidate_rows": candidate_rows,
    }


def _default_manage_executor(request: ExperimentRequest) -> dict[str, Any]:
    from trade.learn.measurement.manage_resim_replay import load_and_replay
    from trade.manage.models import ManageParams

    params_raw = request.manage_manifest.get("params", {})
    if not isinstance(params_raw, dict):
        raise ValueError("manage_manifest.params must be an object")
    parameters = request.parameters
    _, summary = load_and_replay(
        [dataset.path for dataset in request.datasets],
        now_iso=request.pit_cutoff,
        forward_days=int(parameters.get("forward_days", 20)),
        risk_budget_krw=float(parameters.get("risk_budget_krw", 1_000_000.0)),
        params=ManageParams(**params_raw),
        market=str(parameters.get("market", "KR")),
    )
    return summary.to_dict()


def run_experiment(
    state_root: str | Path,
    request: ExperimentRequest,
    *,
    executor: Callable[[ExperimentRequest], dict[str, Any]] | None = None,
    now_utc: str | None = None,
) -> ExperimentReceipt:
    """Validate immutable inputs, invoke the shared replay engine, and persist one terminal receipt."""
    store = ExperimentStore(state_root)
    store.submit(request)
    prior = store.receipt(request.experiment_id)
    if prior is not None:
        return prior
    completed_at = now_utc or utc_now_iso()
    coverage: dict[str, Any] = {}
    try:
        store.record_progress(
            request.experiment_id, phase="VALIDATING", completed_steps=0,
            total_steps=2, at_utc=completed_at,
        )
        if request.kind is not ExperimentKind.MANAGE_REPLAY:
            raise ValueError(f"unsupported experiment kind: {request.kind.value}")
        coverage = _validate_datasets(request)
        store.record_progress(
            request.experiment_id, phase="RUNNING", completed_steps=1,
            total_steps=2, at_utc=completed_at,
        )
        result = (executor or _default_manage_executor)(request)
        if not isinstance(result, dict):
            raise TypeError("experiment executor must return an object")
        receipt = ExperimentReceipt(
            experiment_id=request.experiment_id,
            status=ExperimentStatus.COMPLETED,
            completed_at_utc=completed_at,
            detail="shared manage replay completed",
            coverage=coverage,
            result=result,
            decision_contract=DECISION_CONTRACT,
        )
    except (OSError, TypeError, ValueError, KeyError) as exc:
        receipt = ExperimentReceipt(
            experiment_id=request.experiment_id,
            status=ExperimentStatus.FAILED,
            completed_at_utc=completed_at,
            detail=f"{type(exc).__name__}: {exc}",
            coverage=coverage,
            result={},
            decision_contract=DECISION_CONTRACT,
        )
    persisted = store.record_receipt(receipt)
    store.record_progress(
        request.experiment_id, phase=persisted.status.value, completed_steps=2,
        total_steps=2, at_utc=completed_at,
    )
    return persisted


__all__ = ["DECISION_CONTRACT", "ExperimentStore", "run_experiment"]
