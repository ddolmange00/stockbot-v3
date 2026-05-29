"""Poll shared/candidates/ for new candidate files and validate them.

Design:
- Scans for files matching {MARKET}_{SCAN_MODE}_{DATE}.json
- Validates each via validator.validate()
- Appends import result to shared/logs/candidate_import_log.jsonl
- Returns only validated CandidateFile objects (rejects logged, not raised)
"""
from __future__ import annotations

import json
import re
from dataclasses import dataclass, field
from datetime import datetime
from pathlib import Path

from common.contracts.candidate_schema import CandidateFile
from common.utils.atomic_json import append_jsonl
from common.utils.logging import get_logger
from common.utils.time_utils import trading_date_str, utc_now_iso
from v3_trader.candidate_loader.validator import validate

logger = get_logger(__name__)

_FILENAME_PATTERN = re.compile(
    r"^(?P<market>[A-Z]+)_(?P<scan_mode>[A-Z]+)_(?P<date>\d{4}-\d{2}-\d{2})\.json$"
)
_DEFAULT_LOG = Path("shared/logs/candidate_import_log.jsonl")


@dataclass(frozen=True)
class RejectedFile:
    filename: str
    reason: str


@dataclass(frozen=True)
class LoadReport:
    accepted: list[CandidateFile] = field(default_factory=list)
    rejected: list[RejectedFile] = field(default_factory=list)

    @property
    def total_candidates(self) -> int:
        return sum(len(cf.candidates) for cf in self.accepted)


def load_report(
    candidates_dir: Path | str,
    today: str | None = None,
    log_path: Path | str | None = None,
    now: datetime | None = None,
) -> LoadReport:
    """Scan candidates_dir, validate, log results, return accepted + rejected.

    Args:
        candidates_dir: Directory to scan (e.g. shared/candidates/).
        today: YYYY-MM-DD override; defaults to UTC today.
        log_path: Path to JSONL import log; defaults to shared/logs/candidate_import_log.jsonl.
        now: Reference time for the expiry check (defaults to real utc_now()).
            Injected so expiry evaluation is deterministic in tests.

    Returns:
        LoadReport with accepted CandidateFiles and rejected (filename, reason) pairs.
    """
    if today is None:
        today = trading_date_str()

    candidates_dir = Path(candidates_dir)
    log_path = Path(log_path) if log_path else _DEFAULT_LOG

    if not candidates_dir.exists():
        logger.warning("candidates_dir does not exist", extra={"path": str(candidates_dir)})
        return LoadReport()

    json_files = sorted(candidates_dir.glob("*.json"))
    accepted: list[CandidateFile] = []
    rejected: list[RejectedFile] = []

    for path in json_files:
        if not _FILENAME_PATTERN.match(path.name):
            logger.debug("skipping non-candidate filename", extra={"file": path.name})
            continue

        cf, reason = _load_and_validate(path, today, now)
        _log_import(log_path, path, today, cf, reason)

        if cf is not None:
            accepted.append(cf)
        else:
            rejected.append(RejectedFile(filename=path.name, reason=reason))

    return LoadReport(accepted=accepted, rejected=rejected)


def load_candidates(
    candidates_dir: Path | str,
    today: str | None = None,
    log_path: Path | str | None = None,
    now: datetime | None = None,
) -> list[CandidateFile]:
    """Thin wrapper over load_report — returns only accepted CandidateFiles."""
    return load_report(candidates_dir, today=today, log_path=log_path, now=now).accepted


def _load_and_validate(
    path: Path, today: str, now: datetime | None = None
) -> tuple[CandidateFile | None, str]:
    try:
        raw = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as exc:
        reason = f"read_error: {exc}"
        logger.error("failed to read candidate file", extra={"file": str(path), "error": str(exc)})
        return None, reason

    vr = validate(raw, today=today, now=now)
    if not vr.ok:
        # run_id (if any) helps trace a rejected file back to its producing run.
        prov = raw.get("provenance") if isinstance(raw, dict) else None
        run_id = prov.get("run_id") if isinstance(prov, dict) else None
        logger.info(
            "candidate file rejected",
            extra={"file": path.name, "reason": vr.reason, "run_id": run_id},
        )
        return None, vr.reason

    cf = vr.candidate_file
    run_id = cf.provenance.run_id if cf.provenance is not None else None  # type: ignore[union-attr]
    logger.info(
        "candidate file loaded",
        extra={"file": path.name, "candidates": len(cf.candidates), "run_id": run_id},  # type: ignore[union-attr]
    )
    return cf, ""


def _log_import(
    log_path: Path,
    file_path: Path,
    today: str,
    result: CandidateFile | None,
    reason: str = "",
) -> None:
    record: dict = {
        "ts": utc_now_iso(),
        "trading_date": today,
        "file": file_path.name,
        "ok": result is not None,
    }
    if result is not None:
        record["market"] = result.market
        record["scan_mode"] = result.scan_mode
        record["candidates"] = len(result.candidates)
        record["data_quality"] = result.data_quality.status
        if result.provenance is not None:
            record["run_id"] = result.provenance.run_id
            record["git_sha"] = result.provenance.git_sha
    else:
        record["reason"] = reason
    try:
        log_path.parent.mkdir(parents=True, exist_ok=True)
        append_jsonl(log_path, record)
    except OSError as exc:
        logger.warning("failed to write import log", extra={"error": str(exc)})
