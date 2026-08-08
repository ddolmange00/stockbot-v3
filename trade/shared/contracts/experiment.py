"""Immutable LAB experiment request and terminal receipt contracts."""
from __future__ import annotations

import hashlib
import json
from dataclasses import dataclass, field
from datetime import UTC, datetime
from enum import StrEnum
from pathlib import Path
from typing import Any


class ExperimentKind(StrEnum):
    MANAGE_REPLAY = "MANAGE_REPLAY"


class ExperimentStatus(StrEnum):
    COMPLETED = "COMPLETED"
    FAILED = "FAILED"


def _aware_iso(value: str, field_name: str) -> str:
    parsed = datetime.fromisoformat(value.replace("Z", "+00:00"))
    if parsed.tzinfo is None:
        raise ValueError(f"{field_name} must be timezone-aware")
    return parsed.astimezone(UTC).isoformat()


def _canonical_digest(value: object) -> str:
    raw = json.dumps(value, ensure_ascii=False, sort_keys=True, separators=(",", ":"))
    return hashlib.sha256(raw.encode("utf-8")).hexdigest()


@dataclass(frozen=True)
class ExperimentDataset:
    path: str
    sha256: str
    size_bytes: int

    @classmethod
    def from_path(cls, path: str | Path) -> ExperimentDataset:
        resolved = Path(path).resolve()
        data = resolved.read_bytes()
        return cls(
            path=str(resolved), sha256=hashlib.sha256(data).hexdigest(), size_bytes=len(data)
        )

    def to_dict(self) -> dict[str, Any]:
        return {"path": self.path, "sha256": self.sha256, "size_bytes": self.size_bytes}


@dataclass(frozen=True)
class ExperimentRequest:
    experiment_id: str
    kind: ExperimentKind
    requested_at_utc: str
    pit_cutoff: str
    strategy_manifest: dict[str, Any]
    scenario_manifest: dict[str, Any]
    manage_manifest: dict[str, Any]
    datasets: tuple[ExperimentDataset, ...]
    parameters: dict[str, Any] = field(default_factory=dict)

    def __post_init__(self) -> None:
        object.__setattr__(self, "requested_at_utc", _aware_iso(
            self.requested_at_utc, "requested_at_utc"
        ))
        object.__setattr__(self, "pit_cutoff", _aware_iso(self.pit_cutoff, "pit_cutoff"))
        if not self.datasets:
            raise ValueError("at least one dataset is required")
        for name, manifest in (
            ("strategy_manifest", self.strategy_manifest),
            ("scenario_manifest", self.scenario_manifest),
            ("manage_manifest", self.manage_manifest),
        ):
            if not isinstance(manifest, dict) or not isinstance(manifest.get("revision"), str):
                raise ValueError(f"{name}.revision is required")
        expected = self.compute_id(
            kind=self.kind,
            pit_cutoff=self.pit_cutoff,
            strategy_manifest=self.strategy_manifest,
            scenario_manifest=self.scenario_manifest,
            manage_manifest=self.manage_manifest,
            datasets=self.datasets,
            parameters=self.parameters,
        )
        if self.experiment_id != expected:
            raise ValueError("experiment_id does not match immutable inputs")

    def assert_identity(self) -> None:
        expected = self.compute_id(
            kind=self.kind,
            pit_cutoff=self.pit_cutoff,
            strategy_manifest=self.strategy_manifest,
            scenario_manifest=self.scenario_manifest,
            manage_manifest=self.manage_manifest,
            datasets=self.datasets,
            parameters=self.parameters,
        )
        if expected != self.experiment_id:
            raise ValueError("experiment immutable inputs changed after construction")

    @staticmethod
    def compute_id(
        *,
        kind: ExperimentKind,
        pit_cutoff: str,
        strategy_manifest: dict[str, Any],
        scenario_manifest: dict[str, Any],
        manage_manifest: dict[str, Any],
        datasets: tuple[ExperimentDataset, ...],
        parameters: dict[str, Any],
    ) -> str:
        identity = {
            "kind": kind.value,
            "pit_cutoff": _aware_iso(pit_cutoff, "pit_cutoff"),
            "strategy_manifest": strategy_manifest,
            "scenario_manifest": scenario_manifest,
            "manage_manifest": manage_manifest,
            "datasets": [item.to_dict() for item in datasets],
            "parameters": parameters,
        }
        return f"exp-{_canonical_digest(identity)}"

    @classmethod
    def new(
        cls,
        *,
        kind: ExperimentKind,
        pit_cutoff: str,
        strategy_manifest: dict[str, Any],
        scenario_manifest: dict[str, Any],
        manage_manifest: dict[str, Any],
        dataset_paths: list[str | Path],
        parameters: dict[str, Any] | None = None,
        requested_at_utc: str,
    ) -> ExperimentRequest:
        datasets = tuple(sorted(
            (ExperimentDataset.from_path(path) for path in dataset_paths),
            key=lambda item: item.path,
        ))
        normalized_cutoff = _aware_iso(pit_cutoff, "pit_cutoff")
        normalized_parameters = dict(parameters or {})
        experiment_id = cls.compute_id(
            kind=kind,
            pit_cutoff=normalized_cutoff,
            strategy_manifest=strategy_manifest,
            scenario_manifest=scenario_manifest,
            manage_manifest=manage_manifest,
            datasets=datasets,
            parameters=normalized_parameters,
        )
        return cls(
            experiment_id=experiment_id,
            kind=kind,
            requested_at_utc=requested_at_utc,
            pit_cutoff=normalized_cutoff,
            strategy_manifest=dict(strategy_manifest),
            scenario_manifest=dict(scenario_manifest),
            manage_manifest=dict(manage_manifest),
            datasets=datasets,
            parameters=normalized_parameters,
        )

    def to_dict(self) -> dict[str, Any]:
        return {
            "schema": "experiment_request.v1",
            "experiment_id": self.experiment_id,
            "kind": self.kind.value,
            "requested_at_utc": self.requested_at_utc,
            "pit_cutoff": self.pit_cutoff,
            "strategy_manifest": self.strategy_manifest,
            "scenario_manifest": self.scenario_manifest,
            "manage_manifest": self.manage_manifest,
            "datasets": [item.to_dict() for item in self.datasets],
            "parameters": self.parameters,
        }

    @classmethod
    def from_dict(cls, raw: object) -> ExperimentRequest:
        if not isinstance(raw, dict) or raw.get("schema") != "experiment_request.v1":
            raise ValueError("unsupported experiment request schema")
        return cls(
            experiment_id=str(raw["experiment_id"]),
            kind=ExperimentKind(str(raw["kind"])),
            requested_at_utc=str(raw["requested_at_utc"]),
            pit_cutoff=str(raw["pit_cutoff"]),
            strategy_manifest=dict(raw["strategy_manifest"]),
            scenario_manifest=dict(raw["scenario_manifest"]),
            manage_manifest=dict(raw["manage_manifest"]),
            datasets=tuple(ExperimentDataset(**item) for item in raw["datasets"]),
            parameters=dict(raw.get("parameters", {})),
        )


@dataclass(frozen=True)
class ExperimentReceipt:
    experiment_id: str
    status: ExperimentStatus
    completed_at_utc: str
    detail: str
    coverage: dict[str, Any]
    result: dict[str, Any]
    decision_contract: dict[str, str]

    def __post_init__(self) -> None:
        object.__setattr__(self, "completed_at_utc", _aware_iso(
            self.completed_at_utc, "completed_at_utc"
        ))
        if not self.detail:
            raise ValueError("detail is required")

    def to_dict(self) -> dict[str, Any]:
        return {
            "schema": "experiment_receipt.v1",
            "experiment_id": self.experiment_id,
            "status": self.status.value,
            "completed_at_utc": self.completed_at_utc,
            "detail": self.detail,
            "coverage": self.coverage,
            "result": self.result,
            "decision_contract": self.decision_contract,
        }

    @classmethod
    def from_dict(cls, raw: object) -> ExperimentReceipt:
        if not isinstance(raw, dict) or raw.get("schema") != "experiment_receipt.v1":
            raise ValueError("unsupported experiment receipt schema")
        return cls(
            experiment_id=str(raw["experiment_id"]),
            status=ExperimentStatus(str(raw["status"])),
            completed_at_utc=str(raw["completed_at_utc"]),
            detail=str(raw["detail"]),
            coverage=dict(raw.get("coverage", {})),
            result=dict(raw.get("result", {})),
            decision_contract=dict(raw.get("decision_contract", {})),
        )


__all__ = [
    "ExperimentDataset", "ExperimentKind", "ExperimentReceipt", "ExperimentRequest",
    "ExperimentStatus",
]
