"""Durable USD research-portfolio targets and single-writer admission jobs.

This is deliberately separate from the KR/KRW portfolio ledger.  It records owner-approved
research targets only; neither this module nor its jobs can create broker orders.  The Desk writes
PENDING markers and the analysis worker is the sole target writer.
"""
from __future__ import annotations

import math
import re
import uuid
from collections.abc import Callable
from dataclasses import dataclass, replace
from datetime import datetime
from enum import StrEnum
from pathlib import Path
from typing import Any

from stockbot.shared.analysis_lake import stored_analysis_document
from stockbot.shared.contracts.company_analysis import parse_company_analysis
from stockbot.shared.utils.atomic_json import JsonStateRead, read_json_state, write_json
from stockbot.shared.utils.time_utils import utc_now_iso

TARGETS_SCHEMA = "us_portfolio_targets.v1"
JOB_SCHEMA = "us_portfolio_admission_job.v1"
DEFAULT_TARGET_WEIGHT_FRAC = 0.04
SINGLE_NAME_CAP_FRAC = 0.10
TARGET_ACTIONS = frozenset({"TRIM_HALF", "EXIT_ALL"})
_SYMBOL_RE = re.compile(r"[A-Z][A-Z0-9.-]{0,14}\Z")


class UsPortfolioError(ValueError):
    pass


class UsPortfolioJobKind(StrEnum):
    ADMIT = "ADMIT"
    RETARGET = "RETARGET"
    REMOVE = "REMOVE"


class UsPortfolioJobStatus(StrEnum):
    PENDING = "PENDING"
    RUNNING = "RUNNING"
    SUCCEEDED = "SUCCEEDED"
    FAILED = "FAILED"


def _text(value: object, name: str, *, max_len: int = 500) -> str:
    if not isinstance(value, str) or not value.strip():
        raise UsPortfolioError(f"{name} is required")
    text = value.strip()
    if len(text) > max_len:
        raise UsPortfolioError(f"{name} exceeds {max_len} characters")
    return text


def _symbol(value: object) -> str:
    symbol = _text(value, "symbol", max_len=15)
    if symbol != symbol.upper() or _SYMBOL_RE.fullmatch(symbol) is None:
        raise UsPortfolioError("US symbol must be uppercase ticker syntax")
    return symbol


def _weight(value: object, *, required: bool = True) -> float | None:
    if value is None and not required:
        return None
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        raise UsPortfolioError("target_weight_frac must be numeric")
    out = float(value)
    if not math.isfinite(out) or not 0.0 < out <= SINGLE_NAME_CAP_FRAC:
        raise UsPortfolioError(f"target_weight_frac must be > 0 and <= {SINGLE_NAME_CAP_FRAC}")
    return out


@dataclass(frozen=True)
class UsExitThesis:
    target_price_usd: float
    target_action: str
    thesis_note: str
    invalidation_note: str
    review_horizon_days: int | None = None

    def __post_init__(self) -> None:
        if (
            isinstance(self.target_price_usd, bool)
            or not isinstance(self.target_price_usd, (int, float))
            or not math.isfinite(float(self.target_price_usd))
            or float(self.target_price_usd) <= 0
        ):
            raise UsPortfolioError("target_price_usd must be a finite number > 0")
        if self.target_action not in TARGET_ACTIONS:
            raise UsPortfolioError(f"target_action must be one of {sorted(TARGET_ACTIONS)}")
        _text(self.thesis_note, "thesis_note")
        _text(self.invalidation_note, "invalidation_note")
        if self.review_horizon_days is not None and (
            isinstance(self.review_horizon_days, bool)
            or not isinstance(self.review_horizon_days, int)
            or self.review_horizon_days < 1
            or self.review_horizon_days > 3650
        ):
            raise UsPortfolioError("review_horizon_days must be an integer from 1 to 3650")

    def to_dict(self) -> dict[str, Any]:
        return dict(self.__dict__)

    @classmethod
    def from_dict(cls, raw: object) -> UsExitThesis:
        if not isinstance(raw, dict):
            raise UsPortfolioError("exit_thesis must be an object")
        unknown = set(raw) - set(cls.__dataclass_fields__)
        if unknown:
            raise UsPortfolioError(f"exit_thesis has unknown fields: {sorted(unknown)}")
        try:
            return cls(**raw)
        except TypeError as exc:
            raise UsPortfolioError(f"invalid exit_thesis: {exc}") from exc


@dataclass(frozen=True)
class UsPortfolioTarget:
    symbol: str
    target_weight_frac: float
    analysis_revision: str
    exit_thesis: UsExitThesis
    added_at_utc: str
    updated_at_utc: str

    def __post_init__(self) -> None:
        _symbol(self.symbol)
        _weight(self.target_weight_frac)
        _text(self.analysis_revision, "analysis_revision", max_len=200)
        if not isinstance(self.exit_thesis, UsExitThesis):
            raise UsPortfolioError("exit_thesis must be UsExitThesis")
        for name in ("added_at_utc", "updated_at_utc"):
            value = _text(getattr(self, name), name, max_len=80)
            parsed = datetime.fromisoformat(value.replace("Z", "+00:00"))
            if parsed.tzinfo is None:
                raise UsPortfolioError(f"{name} must be timezone-aware")

    def to_dict(self) -> dict[str, Any]:
        return {**self.__dict__, "market": "US", "currency": "USD",
                "exit_thesis": self.exit_thesis.to_dict()}

    @classmethod
    def from_dict(cls, raw: object) -> UsPortfolioTarget:
        if not isinstance(raw, dict):
            raise UsPortfolioError("target must be an object")
        allowed = set(cls.__dataclass_fields__) | {"market", "currency"}
        if set(raw) - allowed:
            raise UsPortfolioError("target has unknown fields")
        if raw.get("market", "US") != "US" or raw.get("currency", "USD") != "USD":
            raise UsPortfolioError("US target identity mismatch")
        return cls(
            symbol=str(raw.get("symbol", "")),
            target_weight_frac=raw.get("target_weight_frac"),  # type: ignore[arg-type]
            analysis_revision=str(raw.get("analysis_revision", "")),
            exit_thesis=UsExitThesis.from_dict(raw.get("exit_thesis")),
            added_at_utc=str(raw.get("added_at_utc", "")),
            updated_at_utc=str(raw.get("updated_at_utc", "")),
        )


@dataclass(frozen=True)
class UsPortfolioJob:
    request_id: str
    kind: UsPortfolioJobKind
    symbol: str
    requested_at_utc: str
    analysis_revision: str | None = None
    target_weight_frac: float | None = None
    exit_thesis: UsExitThesis | None = None
    reason_codes: tuple[str, ...] = ()
    status: UsPortfolioJobStatus = UsPortfolioJobStatus.PENDING
    started_at_utc: str | None = None
    completed_at_utc: str | None = None
    applied_revision: int | None = None
    detail: str | None = None

    def __post_init__(self) -> None:
        _text(self.request_id, "request_id", max_len=120)
        _symbol(self.symbol)
        if self.kind is UsPortfolioJobKind.ADMIT:
            _text(self.analysis_revision, "analysis_revision", max_len=200)
            _weight(self.target_weight_frac)
            if self.exit_thesis is None:
                raise UsPortfolioError("US admission requires an exit thesis")
        elif self.kind is UsPortfolioJobKind.RETARGET:
            _weight(self.target_weight_frac)
        elif self.kind is UsPortfolioJobKind.REMOVE:
            if not self.reason_codes:
                raise UsPortfolioError("US removal requires reason_codes")
            if self.target_weight_frac is not None or self.exit_thesis is not None:
                raise UsPortfolioError("US removal cannot carry target or thesis")
        for code in self.reason_codes:
            _text(code, "reason_code", max_len=80)

    def to_dict(self) -> dict[str, Any]:
        return {
            "schema": JOB_SCHEMA, "market": "US", "currency": "USD",
            "request_id": self.request_id, "kind": self.kind.value, "symbol": self.symbol,
            "requested_at_utc": self.requested_at_utc,
            "analysis_revision": self.analysis_revision,
            "target_weight_frac": self.target_weight_frac,
            "exit_thesis": self.exit_thesis.to_dict() if self.exit_thesis else None,
            "reason_codes": list(self.reason_codes), "status": self.status.value,
            "started_at_utc": self.started_at_utc, "completed_at_utc": self.completed_at_utc,
            "applied_revision": self.applied_revision, "detail": self.detail,
        }

    @classmethod
    def from_dict(cls, raw: object) -> UsPortfolioJob:
        if not isinstance(raw, dict) or raw.get("schema") != JOB_SCHEMA:
            raise UsPortfolioError("unsupported US portfolio job schema")
        if raw.get("market") != "US" or raw.get("currency") != "USD":
            raise UsPortfolioError("US portfolio job identity mismatch")
        return cls(
            request_id=str(raw.get("request_id", "")),
            kind=UsPortfolioJobKind(str(raw.get("kind", ""))),
            symbol=str(raw.get("symbol", "")),
            requested_at_utc=str(raw.get("requested_at_utc", "")),
            analysis_revision=(str(raw["analysis_revision"]) if raw.get("analysis_revision") else None),
            target_weight_frac=raw.get("target_weight_frac"),
            exit_thesis=(UsExitThesis.from_dict(raw["exit_thesis"]) if raw.get("exit_thesis") else None),
            reason_codes=tuple(str(item) for item in raw.get("reason_codes", ())),
            status=UsPortfolioJobStatus(str(raw.get("status", ""))),
            started_at_utc=(str(raw["started_at_utc"]) if raw.get("started_at_utc") else None),
            completed_at_utc=(str(raw["completed_at_utc"]) if raw.get("completed_at_utc") else None),
            applied_revision=raw.get("applied_revision"),
            detail=(str(raw["detail"]) if raw.get("detail") else None),
        )


def _jobs_dir(state_dir: str | Path) -> Path:
    return Path(state_dir) / "portfolio_admission_jobs"


def _targets_path(ledger_dir: str | Path) -> Path:
    return Path(ledger_dir) / "portfolio_targets.json"


def submit_us_portfolio_job(
    state_dir: str | Path,
    *,
    kind: str,
    symbol: str,
    analysis_revision: str | None = None,
    target_weight_frac: float | None = None,
    exit_thesis: UsExitThesis | None = None,
    reason_codes: tuple[str, ...] = (),
) -> UsPortfolioJob:
    parsed_kind = UsPortfolioJobKind(kind)
    weight = target_weight_frac
    if parsed_kind is UsPortfolioJobKind.ADMIT and weight is None:
        weight = DEFAULT_TARGET_WEIGHT_FRAC
    job = UsPortfolioJob(
        request_id=f"uspf-{uuid.uuid4().hex}", kind=parsed_kind, symbol=_symbol(symbol),
        requested_at_utc=utc_now_iso(), analysis_revision=analysis_revision,
        target_weight_frac=weight, exit_thesis=exit_thesis, reason_codes=reason_codes,
    )
    write_json(_jobs_dir(state_dir) / f"{job.request_id}.json", job.to_dict())
    return job


def load_us_portfolio(ledger_dir: str | Path) -> dict[str, Any]:
    raw = read_json_state(_targets_path(ledger_dir))
    if raw is JsonStateRead.MISSING:
        return {"schema": TARGETS_SCHEMA, "revision": 0, "updated_at_utc": None,
                "targets": [], "events": []}
    if raw is JsonStateRead.UNREADABLE or not isinstance(raw, dict):
        raise UsPortfolioError("US portfolio target ledger is unreadable")
    if raw.get("schema") != TARGETS_SCHEMA:
        raise UsPortfolioError("US portfolio target ledger schema mismatch")
    targets = raw.get("targets")
    events = raw.get("events")
    if not isinstance(targets, list) or not isinstance(events, list):
        raise UsPortfolioError("US portfolio target ledger shape mismatch")
    parsed = [UsPortfolioTarget.from_dict(item).to_dict() for item in targets]
    return {**raw, "targets": parsed, "events": events}


def list_us_portfolio_jobs(state_dir: str | Path) -> tuple[UsPortfolioJob, ...]:
    jobs: list[UsPortfolioJob] = []
    for path in sorted(_jobs_dir(state_dir).glob("*.json")):
        raw = read_json_state(path)
        if isinstance(raw, dict):
            jobs.append(UsPortfolioJob.from_dict(raw))
    return tuple(jobs)


AnalysisRevisionExists = Callable[[str | Path, str, str], bool]


def _analysis_revision_exists(observe_dir: str | Path, symbol: str, revision: str) -> bool:
    """Validate the exact analysis through shared contracts only.

    ``us_trade`` must not import the KR application layer.  CompanyAnalysis is a cross-market
    contract, so the US lane reads the shared analysis lake (``stockbot.shared.analysis_lake``)
    and validates the whole document before trusting the revision.
    """
    try:
        raw = stored_analysis_document(observe_dir, "US", symbol)
    except ValueError:
        return False
    if raw is None:
        return False
    try:
        analysis = parse_company_analysis(raw)
    except (TypeError, ValueError):
        return False
    return analysis.revision == revision


def _apply_job(
    job: UsPortfolioJob, *, observe_dir: str | Path, ledger_dir: str | Path, now: str,
    analysis_revision_exists: AnalysisRevisionExists,
) -> int:
    ledger = load_us_portfolio(ledger_dir)
    targets = {item["symbol"]: UsPortfolioTarget.from_dict(item) for item in ledger["targets"]}
    current = targets.get(job.symbol)
    if job.kind is UsPortfolioJobKind.ADMIT:
        if current is not None:
            raise UsPortfolioError("US symbol is already in the target portfolio")
        assert job.analysis_revision is not None and job.exit_thesis is not None
        if not analysis_revision_exists(observe_dir, job.symbol, job.analysis_revision):
            raise UsPortfolioError("exact US CompanyAnalysis revision was not found")
        targets[job.symbol] = UsPortfolioTarget(
            symbol=job.symbol, target_weight_frac=float(job.target_weight_frac),
            analysis_revision=job.analysis_revision, exit_thesis=job.exit_thesis,
            added_at_utc=now, updated_at_utc=now,
        )
    elif job.kind is UsPortfolioJobKind.RETARGET:
        if current is None:
            raise UsPortfolioError("US target does not exist")
        new_weight = float(job.target_weight_frac)
        if new_weight > current.target_weight_frac and (
            not job.analysis_revision
            or not analysis_revision_exists(observe_dir, job.symbol, job.analysis_revision)
        ):
            raise UsPortfolioError("US target increase requires an exact fresh analysis revision")
        targets[job.symbol] = replace(
            current, target_weight_frac=new_weight,
            analysis_revision=job.analysis_revision or current.analysis_revision,
            exit_thesis=job.exit_thesis or current.exit_thesis, updated_at_utc=now,
        )
    else:
        if current is None:
            raise UsPortfolioError("US target does not exist")
        del targets[job.symbol]
    revision = int(ledger.get("revision", 0)) + 1
    event = {
        "event_id": f"uspf-event-{uuid.uuid4().hex}", "revision": revision,
        "kind": job.kind.value, "symbol": job.symbol, "at_utc": now,
        "request_id": job.request_id, "reason_codes": list(job.reason_codes),
        "target_weight_frac": job.target_weight_frac,
    }
    write_json(_targets_path(ledger_dir), {
        "schema": TARGETS_SCHEMA, "revision": revision, "updated_at_utc": now,
        "targets": [targets[key].to_dict() for key in sorted(targets)],
        "events": [*ledger["events"], event],
    })
    return revision


def drain_us_portfolio_jobs(
    state_dir: str | Path,
    observe_dir: str | Path,
    ledger_dir: str | Path,
    *,
    analysis_revision_exists: AnalysisRevisionExists = _analysis_revision_exists,
) -> tuple[UsPortfolioJob, ...]:
    processed: list[UsPortfolioJob] = []
    for job in list_us_portfolio_jobs(state_dir):
        if job.status is not UsPortfolioJobStatus.PENDING:
            continue
        path = _jobs_dir(state_dir) / f"{job.request_id}.json"
        started = replace(job, status=UsPortfolioJobStatus.RUNNING, started_at_utc=utc_now_iso())
        write_json(path, started.to_dict())
        try:
            revision = _apply_job(
                started,
                observe_dir=observe_dir,
                ledger_dir=ledger_dir,
                now=utc_now_iso(),
                analysis_revision_exists=analysis_revision_exists,
            )
            terminal = replace(
                started, status=UsPortfolioJobStatus.SUCCEEDED,
                completed_at_utc=utc_now_iso(), applied_revision=revision,
                detail="USD research target persisted; order authority remains NONE",
            )
        except Exception as exc:
            terminal = replace(
                started, status=UsPortfolioJobStatus.FAILED,
                completed_at_utc=utc_now_iso(), detail=f"{type(exc).__name__}: {exc}"[:300],
            )
        write_json(path, terminal.to_dict())
        processed.append(terminal)
    return tuple(processed)


def us_portfolio_state(state_dir: str | Path, ledger_dir: str | Path) -> dict[str, Any]:
    try:
        ledger = load_us_portfolio(ledger_dir)
        ledger_error = None
    except UsPortfolioError as exc:
        ledger = {"revision": None, "targets": [], "events": []}
        ledger_error = str(exc)
    jobs = list_us_portfolio_jobs(state_dir)
    pending = [job.to_dict() for job in jobs if job.status in {
        UsPortfolioJobStatus.PENDING, UsPortfolioJobStatus.RUNNING,
    }]
    failures = [job.to_dict() for job in jobs if job.status is UsPortfolioJobStatus.FAILED][-5:]
    return {
        "status": "UNREADABLE" if ledger_error else ("PRESENT" if ledger["targets"] else "MISSING"),
        "market": "US", "currency": "USD", "revision": ledger["revision"],
        "rows": ledger["targets"], "count": len(ledger["targets"]),
        "weight_total_frac": sum(row["target_weight_frac"] for row in ledger["targets"]),
        "pending_jobs": pending, "recent_failures": failures, "error": ledger_error,
        "execution_authority": "NONE", "order_calls": 0,
        "single_name_cap_frac": SINGLE_NAME_CAP_FRAC,
        "default_target_weight_frac": DEFAULT_TARGET_WEIGHT_FRAC,
        "default_exit_action": "TRIM_HALF",
        "default_review_horizon_days": 20,
        "thesis_note_max_chars": 500,
        "exit_action_options": [
            {"code": "TRIM_HALF", "label": "절반 익절"},
            {"code": "EXIT_ALL", "label": "전량 익절"},
        ],
    }


__all__ = [
    "DEFAULT_TARGET_WEIGHT_FRAC", "TARGET_ACTIONS", "UsExitThesis", "UsPortfolioError",
    "UsPortfolioJob", "UsPortfolioJobKind", "UsPortfolioJobStatus", "drain_us_portfolio_jobs",
    "list_us_portfolio_jobs", "load_us_portfolio", "submit_us_portfolio_job",
    "us_portfolio_state",
]
