"""Typed additive contract for US-only official research components.

The seven sources intentionally share one small fact-row shape.  The shape is strict enough to
reject malformed/non-finite values while keeping source-specific metrics explicit instead of
growing seven loosely-related top-level CompanyAnalysis schemas.
"""
from __future__ import annotations

import math
from collections.abc import Mapping
from dataclasses import dataclass, field
from datetime import date, datetime
from typing import Any

from stockbot.shared.contracts.xbrl_dimension import XbrlDimensionEvidence

US_RESEARCH_COMPONENT_KEYS = (
    "capital_quality",
    "equity_supply",
    "segment_facts",
    "earnings_history",
    "fails_to_deliver",
    "sector_official",
    "fund_holdings",
)
_HEALTH = frozenset({"LIVE", "STALE", "BROKEN", "OFFLINE", "UNSUPPORTED"})


class UsResearchContractError(ValueError):
    """A US research payload cannot be represented without losing its source meaning."""


def _text(value: object, name: str) -> str:
    if not isinstance(value, str) or not value.strip():
        raise UsResearchContractError(f"{name} must be a non-empty string")
    return value


def _optional_text(value: object, name: str) -> str | None:
    if value is None:
        return None
    return _text(value, name)


def _iso(value: object, name: str) -> str:
    text = _text(value, name)
    try:
        parsed = datetime.fromisoformat(text.replace("Z", "+00:00"))
    except ValueError as exc:
        raise UsResearchContractError(f"{name} must be ISO-8601") from exc
    if parsed.tzinfo is None or parsed.utcoffset() is None:
        raise UsResearchContractError(f"{name} must include timezone")
    return text


def _period(value: object, name: str) -> str:
    text = _text(value, name)
    try:
        date.fromisoformat(text[:10])
    except ValueError as exc:
        raise UsResearchContractError(f"{name} must start with YYYY-MM-DD") from exc
    return text


def _mapping(value: object, name: str) -> Mapping[str, Any]:
    if not isinstance(value, Mapping):
        raise UsResearchContractError(f"{name} must be an object")
    return value


def _scalar(value: object, name: str) -> str | int | float:
    if isinstance(value, bool) or not isinstance(value, (str, int, float)):
        raise UsResearchContractError(f"{name} must be a string or finite number")
    if isinstance(value, float) and not math.isfinite(value):
        raise UsResearchContractError(f"{name} must be finite")
    if isinstance(value, str) and not value.strip():
        raise UsResearchContractError(f"{name} string must be non-empty")
    return value


@dataclass(frozen=True)
class UsResearchMetric:
    key: str
    label: str
    value: str | int | float
    unit: str | None = None

    def __post_init__(self) -> None:
        _text(self.key, "metric.key")
        _text(self.label, "metric.label")
        _scalar(self.value, "metric.value")
        _optional_text(self.unit, "metric.unit")

    def to_dict(self) -> dict[str, Any]:
        return {
            "key": self.key,
            "label": self.label,
            "value": self.value,
            **({"unit": self.unit} if self.unit is not None else {}),
        }

    @classmethod
    def from_dict(cls, raw: object) -> UsResearchMetric:
        row = _mapping(raw, "metric")
        return cls(
            key=row.get("key"), label=row.get("label"), value=row.get("value"),
            unit=row.get("unit"),
        )


@dataclass(frozen=True)
class UsResearchRecord:
    record_id: str
    kind: str
    title: str
    period: str
    source_url: str
    metrics: tuple[UsResearchMetric, ...] = field(default_factory=tuple)
    note: str | None = None
    xbrl_evidence: XbrlDimensionEvidence | None = None

    def __post_init__(self) -> None:
        _text(self.record_id, "record_id")
        _text(self.kind, "record.kind")
        _text(self.title, "record.title")
        _period(self.period, "record.period")
        source_url = _text(self.source_url, "record.source_url")
        if not source_url.startswith("https://"):
            raise UsResearchContractError("record.source_url must be https")
        if not isinstance(self.metrics, tuple) or any(
            not isinstance(item, UsResearchMetric) for item in self.metrics
        ):
            raise UsResearchContractError("record.metrics must be UsResearchMetric tuple")
        keys = [item.key for item in self.metrics]
        if len(keys) != len(set(keys)):
            raise UsResearchContractError("record metric keys must be unique")
        _optional_text(self.note, "record.note")
        if self.xbrl_evidence is not None and not isinstance(self.xbrl_evidence, XbrlDimensionEvidence):
            raise UsResearchContractError("record.xbrl_evidence requires typed source evidence")
        if self.xbrl_evidence is not None:
            values = [item for item in self.metrics if item.key == "value"]
            proof = self.xbrl_evidence
            starts = [item.value for item in self.metrics if item.key == "period_start"]
            if self.period != proof.period_end or starts != ([proof.period_start] if proof.period_start is not None else []):
                raise UsResearchContractError("XBRL reporting period must match its source context")
            if proof.value_status == "OBSERVED":
                expected_unit = proof.unit_measures[0].rsplit("}", 1)[-1] if len(proof.unit_measures) == 1 else None
                if (len(values) != 1 or values[0].value != proof.decoded_value
                        or values[0].unit != expected_unit):
                    raise UsResearchContractError("XBRL value must match its source evidence and unit")
            elif values:
                raise UsResearchContractError("NOT_READY XBRL cannot expose a usable value metric")

    def to_dict(self) -> dict[str, Any]:
        return {
            "record_id": self.record_id,
            "kind": self.kind,
            "title": self.title,
            "period": self.period,
            "source_url": self.source_url,
            "metrics": [item.to_dict() for item in self.metrics],
            **({"note": self.note} if self.note is not None else {}),
            **({"xbrl_evidence": self.xbrl_evidence.to_dict()} if self.xbrl_evidence is not None else {}),
        }

    @classmethod
    def from_dict(cls, raw: object) -> UsResearchRecord:
        row = _mapping(raw, "research record")
        metrics = row.get("metrics", ())
        if not isinstance(metrics, (list, tuple)):
            raise UsResearchContractError("record.metrics must be an array")
        return cls(
            record_id=row.get("record_id"), kind=row.get("kind"), title=row.get("title"),
            period=row.get("period"), source_url=row.get("source_url"),
            metrics=tuple(UsResearchMetric.from_dict(item) for item in metrics),
            note=row.get("note"),
            xbrl_evidence=(XbrlDimensionEvidence.from_dict(row["xbrl_evidence"])
                           if row.get("xbrl_evidence") is not None else None),
        )


@dataclass(frozen=True)
class UsResearchStoppedSource:
    """A source the component no longer reads under its terms (``USASPENDING_TERMS_STOPPED``): the
    structure of the ``"<code>: <text>"`` part of the component's ``blank_reason`` — the sentence
    keeps the part, a reader that must drop the stop reads this instead of splitting the sentence."""

    source: str
    code: str
    text: str

    def __post_init__(self) -> None:
        _text(self.source, "stopped_source.source")
        _text(self.code, "stopped_source.code")
        _text(self.text, "stopped_source.text")

    @property
    def part(self) -> str:
        """The ``blank_reason`` part it states."""
        return f"{self.code}: {self.text}"

    def to_dict(self) -> dict[str, Any]:
        return {"source": self.source, "code": self.code, "text": self.text}

    @classmethod
    def from_dict(cls, raw: object) -> UsResearchStoppedSource:
        row = _mapping(raw, "stopped source")
        return cls(source=row.get("source"), code=row.get("code"), text=row.get("text"))


@dataclass(frozen=True)
class UsResearchComponent:
    key: str
    label: str
    source: str
    cadence: str
    health: str
    as_of: str | None
    revision: str | None
    records: tuple[UsResearchRecord, ...] = field(default_factory=tuple)
    blank_reason: str | None = None
    coverage: float | None = None
    #: Optional (written only when there is one): every stop is also a ``"; "`` part of
    #: ``blank_reason``.
    stopped_sources: tuple[UsResearchStoppedSource, ...] = field(default_factory=tuple)

    def __post_init__(self) -> None:
        if self.key not in US_RESEARCH_COMPONENT_KEYS:
            raise UsResearchContractError(f"unknown US research component: {self.key!r}")
        _text(self.label, "component.label")
        _text(self.source, "component.source")
        _text(self.cadence, "component.cadence")
        if self.health not in _HEALTH:
            raise UsResearchContractError("component.health is unsupported")
        if self.as_of is not None:
            _iso(self.as_of, "component.as_of")
        _optional_text(self.revision, "component.revision")
        _optional_text(self.blank_reason, "component.blank_reason")
        if not isinstance(self.records, tuple) or any(
            not isinstance(item, UsResearchRecord) for item in self.records
        ):
            raise UsResearchContractError("component.records must be UsResearchRecord tuple")
        ids = [item.record_id for item in self.records]
        if len(ids) != len(set(ids)):
            raise UsResearchContractError("component record ids must be unique")
        if self.health in {"LIVE", "STALE"}:
            if self.as_of is None or self.revision is None:
                raise UsResearchContractError("usable component requires as_of and revision")
        elif self.records:
            raise UsResearchContractError("unusable component cannot contain records")
        if self.health in {"BROKEN", "OFFLINE", "UNSUPPORTED"} and self.blank_reason is None:
            raise UsResearchContractError("unusable component requires blank_reason")
        if self.coverage is not None and (
            isinstance(self.coverage, bool)
            or not isinstance(self.coverage, (int, float))
            or not math.isfinite(float(self.coverage))
            or not 0 <= float(self.coverage) <= 1
        ):
            raise UsResearchContractError("component.coverage must be between 0 and 1")
        if not isinstance(self.stopped_sources, tuple) or any(
            not isinstance(item, UsResearchStoppedSource) for item in self.stopped_sources
        ):
            raise UsResearchContractError(
                "component.stopped_sources must be UsResearchStoppedSource tuple"
            )
        codes = [item.code for item in self.stopped_sources]
        if len(codes) != len(set(codes)):
            raise UsResearchContractError("component stopped source codes must be unique")
        parts = (self.blank_reason or "").split("; ")
        if any(item.part not in parts for item in self.stopped_sources):
            raise UsResearchContractError("stopped source must be stated in blank_reason")

    def to_dict(self) -> dict[str, Any]:
        return {
            "key": self.key, "label": self.label, "source": self.source,
            "cadence": self.cadence, "health": self.health, "as_of": self.as_of,
            "revision": self.revision,
            "records": [item.to_dict() for item in self.records],
            "blank_reason": self.blank_reason, "coverage": self.coverage,
            **({"stopped_sources": [item.to_dict() for item in self.stopped_sources]}
               if self.stopped_sources else {}),
        }

    @classmethod
    def from_dict(cls, raw: object) -> UsResearchComponent:
        row = _mapping(raw, "research component")
        records = row.get("records", ())
        if not isinstance(records, (list, tuple)):
            raise UsResearchContractError("component.records must be an array")
        stopped = row.get("stopped_sources", ())
        if not isinstance(stopped, (list, tuple)):
            raise UsResearchContractError("component.stopped_sources must be an array")
        return cls(
            key=row.get("key"), label=row.get("label"), source=row.get("source"),
            cadence=row.get("cadence"), health=row.get("health"), as_of=row.get("as_of"),
            revision=row.get("revision"),
            records=tuple(UsResearchRecord.from_dict(item) for item in records),
            blank_reason=row.get("blank_reason"), coverage=row.get("coverage"),
            stopped_sources=tuple(UsResearchStoppedSource.from_dict(item) for item in stopped),
        )


@dataclass(frozen=True)
class UsResearchSnapshot:
    observed_at: str
    source_revision: str
    components: tuple[UsResearchComponent, ...]

    def __post_init__(self) -> None:
        _iso(self.observed_at, "us_research.observed_at")
        _text(self.source_revision, "us_research.source_revision")
        if not isinstance(self.components, tuple) or any(
            not isinstance(item, UsResearchComponent) for item in self.components
        ):
            raise UsResearchContractError("us_research.components must be component tuple")
        keys = [item.key for item in self.components]
        if len(keys) != len(set(keys)):
            raise UsResearchContractError("us_research component keys must be unique")
        if tuple(keys) != tuple(key for key in US_RESEARCH_COMPONENT_KEYS if key in keys):
            raise UsResearchContractError("us_research components must use canonical order")

    def to_dict(self) -> dict[str, Any]:
        return {
            "observed_at": self.observed_at,
            "source_revision": self.source_revision,
            "components": [item.to_dict() for item in self.components],
        }

    @classmethod
    def from_dict(cls, raw: object) -> UsResearchSnapshot:
        row = _mapping(raw, "us_research")
        components = row.get("components", ())
        if not isinstance(components, (list, tuple)):
            raise UsResearchContractError("us_research.components must be an array")
        return cls(
            observed_at=row.get("observed_at"), source_revision=row.get("source_revision"),
            components=tuple(UsResearchComponent.from_dict(item) for item in components),
        )


__all__ = [
    "US_RESEARCH_COMPONENT_KEYS", "UsResearchComponent", "UsResearchContractError",
    "UsResearchMetric", "UsResearchRecord", "UsResearchSnapshot", "UsResearchStoppedSource",
]
