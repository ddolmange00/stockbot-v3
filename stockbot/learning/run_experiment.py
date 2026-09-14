"""Durable LAB experiment runner over the production replay decision contracts."""
from __future__ import annotations

import hashlib
from collections.abc import Callable
from datetime import datetime
from pathlib import Path
from typing import Any

from stockbot.shared.contracts.candidate_schema import parse_candidate_file
from stockbot.shared.contracts.experiment import (
    ExperimentKind,
    ExperimentReceipt,
    ExperimentRequest,
    ExperimentStatus,
)
from stockbot.shared.utils.atomic_json import read_json_or_none, write_json
from stockbot.shared.utils.time_utils import utc_now_iso

DECISION_CONTRACT = {
    "manage": "stockbot.position.position_manager.PositionManager",
    "replay": "stockbot.learning.measurement.manage_resim_replay.load_and_replay",
    "bars": "stockbot.learning.measurement.archive_bar_source.ArchiveBarSource",
    "cost": "stockbot.markets.kr.cost_model.DEFAULT_KR_COST",
    "lookahead": (
        "stockbot.learning.measurement.reject_tracker.backtest_overfitting_runner."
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
    """LAB manage-replay 실행 — forward 봉 소스 = **로컬 봉 아카이브**(네트워크·로그인 0).

    ``load_and_replay`` 는 DK-18 S8-c 이후 봉 소스를 **필수 인자**로 받는다(구 "인자 없으면
    pykrx + KRX MDC 로그인" 암묵 기본값 삭제). 이 executor 가 소스를 안 넘기면 모든 LAB 요청이
    ``ValueError`` 로 떨어져 영구 ``FAILED`` 영수증만 쌓인다 — 실험 계약이 아니라 배선 결손이다.

    아카이브 경로는 ``request.parameters['bars_archive']`` 가 정하며, 없으면
    ``archive_daily_source.DEFAULT_ARCHIVE_DB``(SSOT·리터럴 재선언 0)다. 경로가 파라미터에 실리므로
    **실험 identity(=content hash)에 봉 소스가 포함**된다 — 다른 아카이브로 돌린 결과가 같은
    experiment_id 로 뭉개지지 않는다.
    """
    from stockbot.learning.measurement.archive_bar_source import ArchiveBarSource
    from stockbot.learning.measurement.manage_resim_replay import load_and_replay
    from stockbot.markets.kr.sources.archive_daily_source import DEFAULT_ARCHIVE_DB
    from stockbot.position.models import ManageParams

    params_raw = request.manage_manifest.get("params", {})
    if not isinstance(params_raw, dict):
        raise ValueError("manage_manifest.params must be an object")
    parameters = request.parameters
    archive_db = str(parameters.get("bars_archive") or DEFAULT_ARCHIVE_DB)
    try:
        archive = ArchiveBarSource(archive_db)
    except Exception as exc:
        # 아카이브 부재/손상은 **terminal FAILED 영수증의 사유**로 남아야 한다 — run_experiment 의
        # except 절이 잡는 타입으로 정규화하지 않으면 워커가 영수증 없이 크래시한다(사유 유실).
        raise ValueError(
            f"bars archive unavailable: {archive_db} ({type(exc).__name__}: {exc})"
        ) from exc
    try:
        _, summary = load_and_replay(
            [dataset.path for dataset in request.datasets],
            now_iso=request.pit_cutoff,
            forward_days=int(parameters.get("forward_days", 20)),
            risk_budget_krw=float(parameters.get("risk_budget_krw", 1_000_000.0)),
            params=ManageParams(**params_raw),
            history_provider=archive.history_fn,
            market=str(parameters.get("market", "KR")),
        )
    finally:
        archive.close()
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
