"""Immutable evidence-linked KR market briefing contract."""
from __future__ import annotations

import json
from dataclasses import dataclass
from datetime import date, datetime
from enum import StrEnum
from typing import Any

SCHEMA_VERSION = "market_brief.v1"


class MarketBriefError(ValueError):
    pass


class BriefKind(StrEnum):
    PREMARKET = "PREMARKET"
    INTRADAY = "INTRADAY"
    POSTMARKET = "POSTMARKET"


class BriefSectionHealth(StrEnum):
    VALID = "VALID"
    EMPTY = "EMPTY"
    STALE = "STALE"
    UNSUPPORTED = "UNSUPPORTED"


def _text(value: object, name: str) -> str:
    if not isinstance(value, str) or not value.strip():
        raise MarketBriefError(f"{name} must be a non-empty string")
    return value


def _aware_iso(value: object, name: str) -> str:
    text = _text(value, name)
    try:
        parsed = datetime.fromisoformat(text.replace("Z", "+00:00"))
    except ValueError as exc:
        raise MarketBriefError(f"{name} must be ISO-8601") from exc
    if parsed.tzinfo is None or parsed.utcoffset() is None:
        raise MarketBriefError(f"{name} must include timezone")
    return text


@dataclass(frozen=True)
class BriefFact:
    label: str
    value: Any
    source_snapshot_id: str

    def __post_init__(self) -> None:
        _text(self.label, "fact label")
        _text(self.source_snapshot_id, "source_snapshot_id")
        try:
            json.dumps(self.value, ensure_ascii=False, allow_nan=False)
        except (TypeError, ValueError) as exc:
            raise MarketBriefError("fact value must be finite JSON") from exc

    def to_dict(self) -> dict[str, Any]:
        return {
            "label": self.label,
            "value": self.value,
            "source_snapshot_id": self.source_snapshot_id,
        }


@dataclass(frozen=True)
class BriefSection:
    name: str
    health: BriefSectionHealth
    facts: tuple[BriefFact, ...] = ()
    missing_capabilities: tuple[str, ...] = ()

    def __post_init__(self) -> None:
        _text(self.name, "section name")
        if not isinstance(self.health, BriefSectionHealth):
            raise MarketBriefError("section health must be BriefSectionHealth")
        if any(not isinstance(item, BriefFact) for item in self.facts):
            raise MarketBriefError("section facts must be BriefFact records")
        if self.health is BriefSectionHealth.UNSUPPORTED and not self.missing_capabilities:
            raise MarketBriefError("UNSUPPORTED section requires missing_capabilities")

    def to_dict(self) -> dict[str, Any]:
        return {
            "name": self.name,
            "health": self.health.value,
            "facts": [item.to_dict() for item in self.facts],
            "missing_capabilities": list(self.missing_capabilities),
        }


@dataclass(frozen=True)
class MarketBrief:
    briefing_id: str
    kind: BriefKind
    market: str
    session_date: str
    sequence: int
    data_cutoff: str
    source_snapshot_ids: tuple[str, ...]
    sections: tuple[BriefSection, ...]
    previous_brief_id: str | None = None
    supersedes_brief_id: str | None = None
    schema_version: str = SCHEMA_VERSION

    def __post_init__(self) -> None:
        _text(self.briefing_id, "briefing_id")
        if self.schema_version != SCHEMA_VERSION:
            raise MarketBriefError("unsupported market brief schema")
        if not isinstance(self.kind, BriefKind):
            raise MarketBriefError("kind must be BriefKind")
        if self.market != "KR":
            raise MarketBriefError("market brief v1 supports KR only")
        try:
            date.fromisoformat(self.session_date)
        except ValueError as exc:
            raise MarketBriefError("session_date must be YYYY-MM-DD") from exc
        if isinstance(self.sequence, bool) or not isinstance(self.sequence, int) or self.sequence < 1:
            raise MarketBriefError("sequence must be int >= 1")
        _aware_iso(self.data_cutoff, "data_cutoff")
        if not self.source_snapshot_ids or len(set(self.source_snapshot_ids)) != len(self.source_snapshot_ids):
            raise MarketBriefError("source_snapshot_ids must be non-empty and unique")
        if any(not isinstance(item, BriefSection) for item in self.sections):
            raise MarketBriefError("sections must contain BriefSection records")
        sources = set(self.source_snapshot_ids)
        for section in self.sections:
            for fact in section.facts:
                if fact.source_snapshot_id not in sources:
                    raise MarketBriefError("fact references an undeclared source snapshot")

    def to_dict(self) -> dict[str, Any]:
        return {
            "schema_version": self.schema_version,
            "briefing_id": self.briefing_id,
            "kind": self.kind.value,
            "market": self.market,
            "session_date": self.session_date,
            "sequence": self.sequence,
            "data_cutoff": self.data_cutoff,
            "source_snapshot_ids": list(self.source_snapshot_ids),
            "previous_brief_id": self.previous_brief_id,
            "supersedes_brief_id": self.supersedes_brief_id,
            "sections": [section.to_dict() for section in self.sections],
        }


def parse_market_brief(raw: object) -> MarketBrief:
    if not isinstance(raw, dict):
        raise MarketBriefError("market brief must be an object")
    try:
        sections = tuple(
            BriefSection(
                name=str(section["name"]),
                health=BriefSectionHealth(str(section["health"])),
                facts=tuple(
                    BriefFact(
                        label=str(fact["label"]), value=fact.get("value"),
                        source_snapshot_id=str(fact["source_snapshot_id"]),
                    )
                    for fact in section.get("facts", ())
                ),
                missing_capabilities=tuple(str(item) for item in section.get("missing_capabilities", ())),
            )
            for section in raw["sections"]
        )
        return MarketBrief(
            schema_version=raw.get("schema_version"),
            briefing_id=str(raw["briefing_id"]),
            kind=BriefKind(str(raw["kind"])), market=str(raw["market"]),
            session_date=str(raw["session_date"]), sequence=int(raw["sequence"]),
            data_cutoff=str(raw["data_cutoff"]),
            source_snapshot_ids=tuple(str(item) for item in raw["source_snapshot_ids"]),
            previous_brief_id=(
                None if raw.get("previous_brief_id") is None else str(raw["previous_brief_id"])
            ),
            supersedes_brief_id=(
                None if raw.get("supersedes_brief_id") is None else str(raw["supersedes_brief_id"])
            ),
            sections=sections,
        )
    except (KeyError, TypeError, ValueError) as exc:
        raise MarketBriefError(f"corrupt market brief: {exc}") from exc


__all__ = [
    "BriefFact", "BriefKind", "BriefSection", "BriefSectionHealth", "MarketBrief",
    "MarketBriefError", "parse_market_brief",
]
