"""Machine-readable candidate-to-scenario match contracts."""
from __future__ import annotations

import math
from dataclasses import dataclass
from datetime import datetime
from enum import StrEnum
from typing import Any

SCENARIO_MATCH_SCHEMA_VERSION = "scenario_match_set.v1"


class ScenarioMatchContractError(ValueError):
    pass


class ScenarioMatchStatus(StrEnum):
    SUPPORTED = "SUPPORTED"
    REJECTED = "REJECTED"


def _text(value: object, name: str) -> str:
    if not isinstance(value, str) or not value.strip():
        raise ScenarioMatchContractError(f"{name} must be a non-empty string")
    return value


def _iso(value: object, name: str) -> str:
    text = _text(value, name)
    try:
        parsed = datetime.fromisoformat(text.replace("Z", "+00:00"))
    except ValueError as exc:
        raise ScenarioMatchContractError(f"{name} must be ISO-8601") from exc
    if parsed.tzinfo is None:
        raise ScenarioMatchContractError(f"{name} must include timezone")
    return text


def _price(value: object, name: str, *, optional: bool = False) -> float | None:
    if value is None and optional:
        return None
    if (
        isinstance(value, bool)
        or not isinstance(value, (int, float))
        or not math.isfinite(value)
        or value <= 0
    ):
        raise ScenarioMatchContractError(f"{name} must be finite and positive")
    return float(value)


def _array(raw: dict[str, Any], name: str) -> list[Any]:
    value = raw.get(name)
    if not isinstance(value, list):
        raise ScenarioMatchContractError(f"{name} must be an array")
    return value


@dataclass(frozen=True)
class PredicateRef:
    predicate_id: str
    evaluator: str

    def __post_init__(self) -> None:
        _text(self.predicate_id, "predicate_id")
        _text(self.evaluator, "evaluator")

    def to_dict(self) -> dict[str, str]:
        return {"predicate_id": self.predicate_id, "evaluator": self.evaluator}

    @classmethod
    def from_dict(cls, raw: object) -> PredicateRef:
        if not isinstance(raw, dict):
            raise ScenarioMatchContractError("predicate must be an object")
        return cls(predicate_id=raw.get("predicate_id"), evaluator=raw.get("evaluator"))


@dataclass(frozen=True)
class ScenarioLeg:
    leg: int
    entry_price: float
    source: str

    def __post_init__(self) -> None:
        if isinstance(self.leg, bool) or not isinstance(self.leg, int) or self.leg < 1:
            raise ScenarioMatchContractError("leg must be a positive integer")
        _price(self.entry_price, "entry_price")
        _text(self.source, "source")

    def to_dict(self) -> dict[str, Any]:
        return {"leg": self.leg, "entry_price": self.entry_price, "source": self.source}

    @classmethod
    def from_dict(cls, raw: object) -> ScenarioLeg:
        if not isinstance(raw, dict):
            raise ScenarioMatchContractError("scenario leg must be an object")
        return cls(leg=raw.get("leg"), entry_price=raw.get("entry_price"), source=raw.get("source"))


@dataclass(frozen=True)
class ScenarioHypothesis:
    scenario_id: str
    revision: str
    candidate_id: str
    scan_run_id: str
    symbol: str
    playbook: str
    strategy_id: str | None
    strategy_revision: str
    template_id: str | None
    status: ScenarioMatchStatus
    confirmation: tuple[PredicateRef, ...]
    invalidation: tuple[PredicateRef, ...]
    timeout: PredicateRef
    freshness: tuple[PredicateRef, ...]
    entry: float | None
    stop: float | None
    target: float | None
    rr: float | None
    basis: str | None
    legs: tuple[ScenarioLeg, ...]
    evidence_keys: tuple[str, ...]
    pit_cutoff: str
    valid_until: str
    rejection_reason: str | None = None
    rejection_evidence: tuple[str, ...] = ()
    #: STR-6 스톱 floor provenance(∈ candidate_schema.SCENARIO_STOP_FLOOR_SOURCES). 이 가설의 stop 이
    #: '선언 구조'에서 왔는지 '눌림 존 하단'에서 왔는지 — 셋업별로 다르므로 가설마다 각인한다.
    #: additive-optional(구 파일 → None).
    stop_floor_source: str | None = None

    def __post_init__(self) -> None:
        for name in (
            "scenario_id", "revision", "candidate_id", "scan_run_id", "symbol", "playbook",
            "strategy_revision",
        ):
            _text(getattr(self, name), name)
        if self.strategy_id is not None:
            _text(self.strategy_id, "strategy_id")
        if self.template_id is not None:
            _text(self.template_id, "template_id")
        if not isinstance(self.status, ScenarioMatchStatus):
            raise ScenarioMatchContractError("status must be ScenarioMatchStatus")
        if not isinstance(self.timeout, PredicateRef):
            raise ScenarioMatchContractError("timeout must be a predicate")
        if not self.freshness or not all(isinstance(item, PredicateRef) for item in self.freshness):
            raise ScenarioMatchContractError("freshness must contain predicates")
        pit_cutoff = _iso(self.pit_cutoff, "pit_cutoff")
        valid_until = _iso(self.valid_until, "valid_until")
        pit_dt = datetime.fromisoformat(pit_cutoff.replace("Z", "+00:00"))
        valid_dt = datetime.fromisoformat(valid_until.replace("Z", "+00:00"))
        if valid_dt <= pit_dt:
            raise ScenarioMatchContractError("valid_until must be after pit_cutoff")
        for field_name in ("confirmation", "invalidation"):
            values = getattr(self, field_name)
            if not all(isinstance(item, PredicateRef) for item in values):
                raise ScenarioMatchContractError(f"{field_name} must contain predicates")
        if self.status is ScenarioMatchStatus.SUPPORTED:
            entry = _price(self.entry, "entry")
            stop = _price(self.stop, "stop")
            target = _price(self.target, "target", optional=True)
            if stop >= entry:
                raise ScenarioMatchContractError("supported scenario requires stop < entry")
            if target is not None and target <= entry:
                raise ScenarioMatchContractError("target must be above entry")
            if self.strategy_id is None or self.template_id is None:
                raise ScenarioMatchContractError("supported scenario requires strategy and template")
            if self.rejection_reason is not None:
                raise ScenarioMatchContractError("supported scenario cannot have rejection_reason")
            if not self.legs or self.legs[0].entry_price != entry:
                raise ScenarioMatchContractError("supported scenario requires leg1 at entry")
            if tuple(leg.leg for leg in self.legs) != tuple(range(1, len(self.legs) + 1)):
                raise ScenarioMatchContractError(
                    "supported scenario legs must be unique and ordered from 1"
                )
            if any(not stop < leg.entry_price <= entry for leg in self.legs):
                raise ScenarioMatchContractError(
                    "supported scenario leg prices must satisfy stop < leg <= entry"
                )
        elif self.rejection_reason is None:
            raise ScenarioMatchContractError("rejected scenario requires rejection_reason")
        if self.rr is not None and (
            isinstance(self.rr, bool) or not isinstance(self.rr, (int, float)) or not math.isfinite(self.rr)
        ):
            raise ScenarioMatchContractError("rr must be finite when present")
        if len(set(self.evidence_keys)) != len(self.evidence_keys):
            raise ScenarioMatchContractError("evidence_keys must be unique")

    def to_dict(self) -> dict[str, Any]:
        return {
            "scenario_id": self.scenario_id,
            "revision": self.revision,
            "candidate_id": self.candidate_id,
            "scan_run_id": self.scan_run_id,
            "symbol": self.symbol,
            "playbook": self.playbook,
            "strategy_id": self.strategy_id,
            "strategy_revision": self.strategy_revision,
            "template_id": self.template_id,
            "status": self.status.value,
            "confirmation": [item.to_dict() for item in self.confirmation],
            "invalidation": [item.to_dict() for item in self.invalidation],
            "timeout": self.timeout.to_dict(),
            "freshness": [item.to_dict() for item in self.freshness],
            "entry": self.entry,
            "stop": self.stop,
            "target": self.target,
            "rr": self.rr,
            "basis": self.basis,
            "legs": [item.to_dict() for item in self.legs],
            "evidence_keys": list(self.evidence_keys),
            "pit_cutoff": self.pit_cutoff,
            "valid_until": self.valid_until,
            "rejection_reason": self.rejection_reason,
            "rejection_evidence": list(self.rejection_evidence),
            "stop_floor_source": self.stop_floor_source,
        }


@dataclass(frozen=True)
class ScenarioMatchSet:
    match_set_id: str
    candidate_id: str
    scan_run_id: str
    symbol: str
    evaluated_playbooks: tuple[str, ...]
    outcomes: tuple[ScenarioHypothesis, ...]
    schema_version: str = SCENARIO_MATCH_SCHEMA_VERSION

    def __post_init__(self) -> None:
        for name in ("match_set_id", "candidate_id", "scan_run_id", "symbol"):
            _text(getattr(self, name), name)
        if self.schema_version != SCENARIO_MATCH_SCHEMA_VERSION:
            raise ScenarioMatchContractError("unsupported scenario match schema")
        if len(set(self.evaluated_playbooks)) != len(self.evaluated_playbooks):
            raise ScenarioMatchContractError("evaluated_playbooks must be unique")
        outcome_playbooks = tuple(outcome.playbook for outcome in self.outcomes)
        if outcome_playbooks != self.evaluated_playbooks:
            raise ScenarioMatchContractError(
                "outcomes must correspond one-to-one and in order with evaluated_playbooks"
            )
        for outcome in self.outcomes:
            if (
                outcome.candidate_id != self.candidate_id
                or outcome.scan_run_id != self.scan_run_id
                or outcome.symbol != self.symbol
            ):
                raise ScenarioMatchContractError("outcome identity must match match set")

    def to_dict(self) -> dict[str, Any]:
        return {
            "schema_version": self.schema_version,
            "match_set_id": self.match_set_id,
            "candidate_id": self.candidate_id,
            "scan_run_id": self.scan_run_id,
            "symbol": self.symbol,
            "evaluated_playbooks": list(self.evaluated_playbooks),
            "outcomes": [outcome.to_dict() for outcome in self.outcomes],
        }


def _parse_hypothesis(raw: object) -> ScenarioHypothesis:
    if not isinstance(raw, dict):
        raise ScenarioMatchContractError("scenario hypothesis must be an object")
    try:
        status = ScenarioMatchStatus(raw.get("status"))
    except (TypeError, ValueError) as exc:
        raise ScenarioMatchContractError("unknown scenario match status") from exc
    return ScenarioHypothesis(
        scenario_id=raw.get("scenario_id"), revision=raw.get("revision"),
        candidate_id=raw.get("candidate_id"), scan_run_id=raw.get("scan_run_id"),
        symbol=raw.get("symbol"), playbook=raw.get("playbook"),
        strategy_id=raw.get("strategy_id"), strategy_revision=raw.get("strategy_revision"),
        template_id=raw.get("template_id"), status=status,
        confirmation=tuple(PredicateRef.from_dict(item) for item in _array(raw, "confirmation")),
        invalidation=tuple(PredicateRef.from_dict(item) for item in _array(raw, "invalidation")),
        timeout=PredicateRef.from_dict(raw.get("timeout")),
        freshness=tuple(PredicateRef.from_dict(item) for item in _array(raw, "freshness")),
        entry=raw.get("entry"), stop=raw.get("stop"), target=raw.get("target"), rr=raw.get("rr"),
        basis=raw.get("basis"),
        legs=tuple(ScenarioLeg.from_dict(item) for item in _array(raw, "legs")),
        evidence_keys=tuple(_array(raw, "evidence_keys")), pit_cutoff=raw.get("pit_cutoff"),
        valid_until=raw.get("valid_until"), rejection_reason=raw.get("rejection_reason"),
        rejection_evidence=tuple(_array(raw, "rejection_evidence")),
        stop_floor_source=raw.get("stop_floor_source"),
    )


def parse_scenario_match_set(raw: object) -> ScenarioMatchSet:
    if not isinstance(raw, dict):
        raise ScenarioMatchContractError("scenario match set must be an object")
    return ScenarioMatchSet(
        schema_version=raw.get("schema_version"), match_set_id=raw.get("match_set_id"),
        candidate_id=raw.get("candidate_id"), scan_run_id=raw.get("scan_run_id"),
        symbol=raw.get("symbol"), evaluated_playbooks=tuple(_array(raw, "evaluated_playbooks")),
        outcomes=tuple(_parse_hypothesis(item) for item in _array(raw, "outcomes")),
    )
