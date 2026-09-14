"""Immutable research evidence contracts shared by human and automation consumers.

These records carry identities and source receipts.  They do not contain UI state or
trade instructions, and surfaces must project them without manufacturing new IDs.
"""
from __future__ import annotations

import math
from collections.abc import Mapping
from dataclasses import dataclass, field
from datetime import datetime
from enum import StrEnum
from itertools import pairwise
from typing import Any

SCAN_RUN_SCHEMA_VERSION = "scan_run_evidence.v1"
CANDIDATE_SCHEMA_VERSION = "candidate_evidence.v1"
INSTRUMENT_SCHEMA_VERSION = "instrument_evidence.v1"
_MARKETS = frozenset({"KR", "US", "CRYPTO"})


class EvidenceContractError(ValueError):
    """Evidence is incomplete, contradictory, or not safely parseable."""


class EvidenceHealth(StrEnum):
    LIVE = "LIVE"
    STALE = "STALE"
    EMPTY = "EMPTY"
    BROKEN = "BROKEN"
    OFFLINE = "OFFLINE"
    UNSUPPORTED = "UNSUPPORTED"


def _required_text(value: object, field_name: str) -> str:
    if not isinstance(value, str) or not value.strip():
        raise EvidenceContractError(f"{field_name} must be a non-empty string")
    return value


def _iso(value: object, field_name: str) -> str:
    text = _required_text(value, field_name)
    try:
        parsed = datetime.fromisoformat(text.replace("Z", "+00:00"))
    except ValueError as exc:
        raise EvidenceContractError(f"{field_name} must be an ISO-8601 datetime") from exc
    if parsed.tzinfo is None or parsed.utcoffset() is None:
        raise EvidenceContractError(f"{field_name} must include a timezone")
    return text


def _non_negative_int(value: object, field_name: str) -> int:
    if isinstance(value, bool) or not isinstance(value, int) or value < 0:
        raise EvidenceContractError(f"{field_name} must be a non-negative integer")
    return value


def _mapping(raw: object, field_name: str) -> Mapping[str, Any]:
    if not isinstance(raw, Mapping):
        raise EvidenceContractError(f"{field_name} must be an object")
    return raw


@dataclass(frozen=True)
class SourceEvidence:
    """One provider/source revision observed by a scan or instrument snapshot."""

    source: str
    revision: str | None
    as_of: str | None
    health: EvidenceHealth
    section: str | None = None
    coverage: float | None = None
    latency_ms: int | None = None
    blank_reason: str | None = None
    error_code: str | None = None
    member_revisions: tuple[str, ...] = field(default_factory=tuple)

    def __post_init__(self) -> None:
        _required_text(self.source, "source")
        if self.section is not None:
            _required_text(self.section, "section")
        if self.revision is not None:
            _required_text(self.revision, "revision")
        if self.as_of is not None:
            _iso(self.as_of, "as_of")
        if not isinstance(self.health, EvidenceHealth):
            raise EvidenceContractError("health must be an EvidenceHealth")
        if self.coverage is not None and (
            isinstance(self.coverage, bool)
            or not isinstance(self.coverage, (int, float))
            or not math.isfinite(self.coverage)
            or not 0 <= self.coverage <= 1
        ):
            raise EvidenceContractError("coverage must be finite and between 0 and 1")
        if self.latency_ms is not None:
            _non_negative_int(self.latency_ms, "latency_ms")
        if self.blank_reason is not None:
            _required_text(self.blank_reason, "blank_reason")
        if self.error_code is not None:
            _required_text(self.error_code, "error_code")
        if (
            not isinstance(self.member_revisions, tuple)
            or len(set(self.member_revisions)) != len(self.member_revisions)
            or any(not isinstance(value, str) or not value.strip() for value in self.member_revisions)
        ):
            raise EvidenceContractError(
                "member_revisions must be a unique tuple of non-empty revisions"
            )
        if self.member_revisions and self.revision is None:
            raise EvidenceContractError("member_revisions require a manifest revision")
        if self.health is EvidenceHealth.LIVE and self.as_of is None:
            raise EvidenceContractError("LIVE source evidence requires as_of")
        if (
            self.health in {
                EvidenceHealth.EMPTY,
                EvidenceHealth.BROKEN,
                EvidenceHealth.OFFLINE,
                EvidenceHealth.UNSUPPORTED,
            }
            and self.blank_reason is None
            and self.error_code is None
        ):
            raise EvidenceContractError(
                f"{self.health.value} source evidence requires blank_reason or error_code"
            )

    def to_dict(self) -> dict[str, Any]:
        return {
            key: value
            for key, value in {
                "source": self.source,
                "section": self.section,
                "revision": self.revision,
                "as_of": self.as_of,
                "health": self.health.value,
                "coverage": self.coverage,
                "latency_ms": self.latency_ms,
                "blank_reason": self.blank_reason,
                "error_code": self.error_code,
                "member_revisions": list(self.member_revisions) if self.member_revisions else None,
            }.items()
            if value is not None
        }

    @classmethod
    def from_dict(cls, raw: object) -> SourceEvidence:
        doc = _mapping(raw, "source evidence")
        try:
            health = EvidenceHealth(doc.get("health"))
        except (TypeError, ValueError) as exc:
            raise EvidenceContractError(f"unknown evidence health: {doc.get('health')!r}") from exc
        return cls(
            source=doc.get("source"),
            section=doc.get("section"),
            revision=doc.get("revision"),
            as_of=doc.get("as_of"),
            health=health,
            coverage=doc.get("coverage"),
            latency_ms=doc.get("latency_ms"),
            blank_reason=doc.get("blank_reason"),
            error_code=doc.get("error_code"),
            member_revisions=tuple(doc.get("member_revisions", ())),
        )


@dataclass(frozen=True)
class RejectEvidence:
    """Durable aggregate receipt for an explicit rejection or unavailable input."""

    stage: str
    reason_code: str
    count: int

    def __post_init__(self) -> None:
        _required_text(self.stage, "stage")
        _required_text(self.reason_code, "reason_code")
        if _non_negative_int(self.count, "count") == 0:
            raise EvidenceContractError("reject count must be greater than zero")

    def to_dict(self) -> dict[str, Any]:
        return {"stage": self.stage, "reason_code": self.reason_code, "count": self.count}

    @classmethod
    def from_dict(cls, raw: object) -> RejectEvidence:
        doc = _mapping(raw, "reject evidence")
        return cls(stage=doc.get("stage"), reason_code=doc.get("reason_code"), count=doc.get("count"))


@dataclass(frozen=True)
class ScanRunEvidence:
    scan_run_id: str
    market: str
    scan_profile: str
    pit_cutoff: str
    started_at: str
    completed_at: str
    generator_revision: str
    universe_count: int
    filtered_count: int
    scout_count: int
    candidate_count: int
    providers: tuple[SourceEvidence, ...] = field(default_factory=tuple)
    rejects: tuple[RejectEvidence, ...] = field(default_factory=tuple)
    schema_version: str = SCAN_RUN_SCHEMA_VERSION

    def __post_init__(self) -> None:
        _required_text(self.scan_run_id, "scan_run_id")
        if self.market not in _MARKETS:
            raise EvidenceContractError(f"unsupported market: {self.market!r}")
        _required_text(self.scan_profile, "scan_profile")
        pit = datetime.fromisoformat(_iso(self.pit_cutoff, "pit_cutoff").replace("Z", "+00:00"))
        started = datetime.fromisoformat(_iso(self.started_at, "started_at").replace("Z", "+00:00"))
        completed = datetime.fromisoformat(_iso(self.completed_at, "completed_at").replace("Z", "+00:00"))
        _required_text(self.generator_revision, "generator_revision")
        if completed < started:
            raise EvidenceContractError("completed_at cannot precede started_at")
        if pit > completed:
            raise EvidenceContractError("pit_cutoff cannot be later than completed_at")
        funnel_counts = (
            _non_negative_int(self.universe_count, "universe_count"),
            _non_negative_int(self.filtered_count, "filtered_count"),
            _non_negative_int(self.scout_count, "scout_count"),
        )
        _non_negative_int(self.candidate_count, "candidate_count")
        if any(left < right for left, right in pairwise(funnel_counts)):
            raise EvidenceContractError(
                "funnel counts must satisfy universe >= filtered >= scout; "
                "candidate_count is independent because seed candidates can be additive"
            )
        if self.schema_version != SCAN_RUN_SCHEMA_VERSION:
            raise EvidenceContractError(f"schema_version must be {SCAN_RUN_SCHEMA_VERSION!r}")
        if any(not isinstance(item, SourceEvidence) for item in self.providers):
            raise EvidenceContractError("providers must contain SourceEvidence records")
        if any(not isinstance(item, RejectEvidence) for item in self.rejects):
            raise EvidenceContractError("rejects must contain RejectEvidence records")

    def to_dict(self) -> dict[str, Any]:
        return {
            "schema_version": self.schema_version,
            "scan_run_id": self.scan_run_id,
            "market": self.market,
            "scan_profile": self.scan_profile,
            "pit_cutoff": self.pit_cutoff,
            "started_at": self.started_at,
            "completed_at": self.completed_at,
            "generator_revision": self.generator_revision,
            "universe_count": self.universe_count,
            "filtered_count": self.filtered_count,
            "scout_count": self.scout_count,
            "candidate_count": self.candidate_count,
            "providers": [item.to_dict() for item in self.providers],
            "rejects": [item.to_dict() for item in self.rejects],
        }


@dataclass(frozen=True)
class CandidateEvidence:
    candidate_id: str
    scan_run_id: str
    symbol: str
    market: str
    selection_rank: int
    display_rank: int
    origin: str
    pit_cutoff: str
    feature_revision: str
    bar_revision: str
    fundamentals_revision: str | None = None
    disclosure_revision: str | None = None
    supply_snapshot: dict[str, Any] | None = None
    missing_capabilities: tuple[str, ...] = field(default_factory=tuple)
    rejects: tuple[RejectEvidence, ...] = field(default_factory=tuple)
    schema_version: str = CANDIDATE_SCHEMA_VERSION

    def __post_init__(self) -> None:
        for name in ("candidate_id", "scan_run_id", "symbol", "origin", "feature_revision", "bar_revision"):
            _required_text(getattr(self, name), name)
        if self.market not in _MARKETS:
            raise EvidenceContractError(f"unsupported market: {self.market!r}")
        _iso(self.pit_cutoff, "pit_cutoff")
        for name in ("selection_rank", "display_rank"):
            if _non_negative_int(getattr(self, name), name) == 0:
                raise EvidenceContractError(f"{name} must be greater than zero")
        for name in ("fundamentals_revision", "disclosure_revision"):
            value = getattr(self, name)
            if value is not None:
                _required_text(value, name)
        if self.supply_snapshot is not None:
            if not isinstance(self.supply_snapshot, dict):
                raise EvidenceContractError("supply_snapshot must be an object")
            try:
                # Local import avoids a module cycle: company_analysis itself owns
                # InstrumentEvidence while CandidateEvidence only carries this additive payload.
                from stockbot.shared.contracts.company_analysis import SupplySnapshot

                SupplySnapshot.from_dict(self.supply_snapshot)
            except ValueError as exc:
                raise EvidenceContractError(f"invalid supply_snapshot: {exc}") from exc
        if any(not isinstance(value, str) or not value.strip() for value in self.missing_capabilities):
            raise EvidenceContractError("missing_capabilities must contain non-empty strings")
        if len(set(self.missing_capabilities)) != len(self.missing_capabilities):
            raise EvidenceContractError("missing_capabilities must not contain duplicates")
        if any(not isinstance(item, RejectEvidence) for item in self.rejects):
            raise EvidenceContractError("rejects must contain RejectEvidence records")
        if self.schema_version != CANDIDATE_SCHEMA_VERSION:
            raise EvidenceContractError(f"schema_version must be {CANDIDATE_SCHEMA_VERSION!r}")

    def to_dict(self) -> dict[str, Any]:
        doc: dict[str, Any] = {
            "schema_version": self.schema_version,
            "candidate_id": self.candidate_id,
            "scan_run_id": self.scan_run_id,
            "symbol": self.symbol,
            "market": self.market,
            "selection_rank": self.selection_rank,
            "display_rank": self.display_rank,
            "origin": self.origin,
            "pit_cutoff": self.pit_cutoff,
            "feature_revision": self.feature_revision,
            "bar_revision": self.bar_revision,
            "missing_capabilities": list(self.missing_capabilities),
            "rejects": [item.to_dict() for item in self.rejects],
        }
        if self.fundamentals_revision is not None:
            doc["fundamentals_revision"] = self.fundamentals_revision
        if self.disclosure_revision is not None:
            doc["disclosure_revision"] = self.disclosure_revision
        if self.supply_snapshot is not None:
            doc["supply_snapshot"] = dict(self.supply_snapshot)
        return doc


@dataclass(frozen=True)
class InstrumentEvidence:
    """Point-in-time source manifest for one symbol analysis revision.

    Section payloads live in their owning stores.  This contract pins which revisions
    were used and keeps health isolated per section so one provider failure cannot erase
    otherwise valid evidence.
    """

    evidence_set_id: str
    symbol: str
    market: str
    pit_cutoff: str
    sections: tuple[SourceEvidence, ...]
    schema_version: str = INSTRUMENT_SCHEMA_VERSION

    def __post_init__(self) -> None:
        _required_text(self.evidence_set_id, "evidence_set_id")
        _required_text(self.symbol, "symbol")
        if self.market not in _MARKETS:
            raise EvidenceContractError(f"unsupported market: {self.market!r}")
        cutoff = datetime.fromisoformat(_iso(self.pit_cutoff, "pit_cutoff").replace("Z", "+00:00"))
        if not self.sections:
            raise EvidenceContractError("sections must contain at least one source receipt")
        if any(not isinstance(item, SourceEvidence) for item in self.sections):
            raise EvidenceContractError("sections must contain SourceEvidence records")
        names = [item.section for item in self.sections]
        if any(name is None for name in names):
            raise EvidenceContractError("instrument source receipts require section")
        if len(set(names)) != len(names):
            raise EvidenceContractError("instrument section names must be unique")
        for item in self.sections:
            if item.as_of is not None:
                as_of = datetime.fromisoformat(item.as_of.replace("Z", "+00:00"))
                if as_of > cutoff:
                    raise EvidenceContractError(
                        f"section {item.section!r} as_of cannot exceed pit_cutoff"
                    )
        if self.schema_version != INSTRUMENT_SCHEMA_VERSION:
            raise EvidenceContractError(f"schema_version must be {INSTRUMENT_SCHEMA_VERSION!r}")

    def section(self, name: str) -> SourceEvidence:
        for item in self.sections:
            if item.section == name:
                return item
        raise KeyError(name)

    def to_dict(self) -> dict[str, Any]:
        return {
            "schema_version": self.schema_version,
            "evidence_set_id": self.evidence_set_id,
            "symbol": self.symbol,
            "market": self.market,
            "pit_cutoff": self.pit_cutoff,
            "sections": [item.to_dict() for item in self.sections],
        }


def parse_scan_run_evidence(raw: object) -> ScanRunEvidence:
    doc = _mapping(raw, "scan run evidence")
    return ScanRunEvidence(
        schema_version=doc.get("schema_version"),
        scan_run_id=doc.get("scan_run_id"),
        market=doc.get("market"),
        scan_profile=doc.get("scan_profile"),
        pit_cutoff=doc.get("pit_cutoff"),
        started_at=doc.get("started_at"),
        completed_at=doc.get("completed_at"),
        generator_revision=doc.get("generator_revision"),
        universe_count=doc.get("universe_count"),
        filtered_count=doc.get("filtered_count"),
        scout_count=doc.get("scout_count"),
        candidate_count=doc.get("candidate_count"),
        providers=tuple(SourceEvidence.from_dict(item) for item in doc.get("providers", ())),
        rejects=tuple(RejectEvidence.from_dict(item) for item in doc.get("rejects", ())),
    )


def parse_candidate_evidence(raw: object) -> CandidateEvidence:
    doc = _mapping(raw, "candidate evidence")
    return CandidateEvidence(
        schema_version=doc.get("schema_version"),
        candidate_id=doc.get("candidate_id"),
        scan_run_id=doc.get("scan_run_id"),
        symbol=doc.get("symbol"),
        market=doc.get("market"),
        selection_rank=doc.get("selection_rank"),
        display_rank=doc.get("display_rank"),
        origin=doc.get("origin"),
        pit_cutoff=doc.get("pit_cutoff"),
        feature_revision=doc.get("feature_revision"),
        bar_revision=doc.get("bar_revision"),
        fundamentals_revision=doc.get("fundamentals_revision"),
        disclosure_revision=doc.get("disclosure_revision"),
        supply_snapshot=doc.get("supply_snapshot"),
        missing_capabilities=tuple(doc.get("missing_capabilities", ())),
        rejects=tuple(RejectEvidence.from_dict(item) for item in doc.get("rejects", ())),
    )


def parse_instrument_evidence(raw: object) -> InstrumentEvidence:
    doc = _mapping(raw, "instrument evidence")
    raw_sections = doc.get("sections")
    if not isinstance(raw_sections, (list, tuple)):
        raise EvidenceContractError("sections must be a list")
    return InstrumentEvidence(
        schema_version=doc.get("schema_version"),
        evidence_set_id=doc.get("evidence_set_id"),
        symbol=doc.get("symbol"),
        market=doc.get("market"),
        pit_cutoff=doc.get("pit_cutoff"),
        sections=tuple(SourceEvidence.from_dict(item) for item in raw_sections),
    )
