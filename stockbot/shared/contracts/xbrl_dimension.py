"""Immutable source evidence for a dimensioned inline XBRL observation."""
from __future__ import annotations

import math
import re
from dataclasses import asdict, dataclass
from datetime import date, datetime
from typing import Any

EXTRACTOR_REVISION = "sec-dimension.v2.units_and_context"


def expanded_name(name: str, bindings: dict[str, str]) -> str | None:
    """Resolve a lexical QName using declarations at its source element, never the prefix alone."""
    if not isinstance(name, str) or not re.fullmatch(r"[A-Za-z_][A-Za-z0-9_.-]*:[A-Za-z_][A-Za-z0-9_.-]*", name):
        return None
    prefix, local = name.split(":", 1)
    uri = bindings.get(prefix)
    if not isinstance(uri, str) or not uri or any(ch in "{}" or ch.isspace() for ch in uri):
        return None
    return f"{{{uri}}}{local}"


@dataclass(frozen=True)
class XbrlDimensionEvidence:
    document_sha256: str
    accession_number: str
    accepted_at: str
    context_id: str
    period_start: str | None
    period_end: str
    period_kind: str
    entity_identifier: str | None
    entity_scheme: str | None
    fact_id: str | None
    locator: str
    concept: str
    dimensions: tuple[tuple[str, str], ...]
    unit_ref: str | None
    unit_measures: tuple[str, ...]
    raw_text: str
    scale: str
    sign: str
    format: str | None
    decimals: str | None
    value_status: str
    exclusion_reason: str | None
    decoded_value: float | None
    qname_bindings: tuple[tuple[str, str], ...] | None = None

    def __post_init__(self) -> None:
        if not isinstance(self.document_sha256, str) or not re.fullmatch(r"[a-f0-9]{64}", self.document_sha256):
            raise ValueError("XBRL source document requires SHA256")
        for name in ("accession_number", "context_id", "locator", "concept"):
            value = getattr(self, name)
            if not isinstance(value, str) or not value:
                raise ValueError(f"XBRL {name} requires text")
        for name in ("raw_text", "scale", "sign", "accepted_at"):
            if not isinstance(getattr(self, name), str):
                raise ValueError(f"XBRL {name} requires text")
        for name in ("entity_identifier", "entity_scheme", "fact_id", "unit_ref", "format", "decimals", "exclusion_reason"):
            value = getattr(self, name)
            if value is not None and not isinstance(value, str):
                raise ValueError(f"XBRL {name} requires text or null")
        accepted = datetime.fromisoformat(self.accepted_at.replace("Z", "+00:00"))
        if accepted.tzinfo is None:
            raise ValueError("XBRL acceptance metadata requires timezone")
        if (not isinstance(self.period_end, str)
                or (self.period_start is not None and not isinstance(self.period_start, str))):
            raise ValueError("XBRL reporting period requires explicit context date text")
        end = date.fromisoformat(self.period_end)
        if (self.period_kind not in {"DURATION", "INSTANT"}
                or (self.period_kind == "DURATION") != (self.period_start is not None)
                or end > accepted.date()
                or (self.period_start is not None and date.fromisoformat(self.period_start) > end)):
            raise ValueError("XBRL reporting period requires matching context dates")
        if (not isinstance(self.dimensions, tuple) or not self.dimensions
                or any(not isinstance(pair, tuple) or len(pair) != 2
                       or any(not isinstance(item, str) or not item for item in pair) for pair in self.dimensions)):
            raise ValueError("XBRL dimensions require exact axis/member pairs")
        if self.value_status not in {"OBSERVED", "NOT_READY"}:
            raise ValueError("XBRL value status unsupported")
        if (self.value_status == "NOT_READY") != bool(self.exclusion_reason):
            raise ValueError("XBRL excluded value requires its reason")
        if self.decoded_value is not None and (isinstance(self.decoded_value, bool)
                or not isinstance(self.decoded_value, (int, float)) or not math.isfinite(self.decoded_value)):
            raise ValueError("XBRL decoded value requires finite number")
        if self.value_status == "OBSERVED" and (self.decoded_value is None or not self.unit_measures):
            raise ValueError("XBRL observed value requires unit definition")
        if not isinstance(self.unit_measures, tuple) or any(not isinstance(item, str) or not item for item in self.unit_measures):
            raise ValueError("XBRL unit measures require a tuple of text")
        if self.value_status == "OBSERVED" and (len(self.unit_measures) != 1 or not self.unit_ref
                or not self.entity_identifier or self.entity_scheme != "http://www.sec.gov/CIK"
                or not re.fullmatch(r"\{http://www.xbrl.org/2003/iso4217\}[A-Z]{3}|\{http://www.xbrl.org/2003/instance\}(?:shares|pure)", self.unit_measures[0])):
            raise ValueError("XBRL observed value requires supported unit and SEC entity")
        if self.qname_bindings is not None:
            if (not isinstance(self.qname_bindings, tuple)
                    or any(not isinstance(pair, tuple) or len(pair) != 2 for pair in self.qname_bindings)):
                raise ValueError("QName source bindings require immutable prefix/URI pairs")
            bindings = dict(self.qname_bindings)
            if len(bindings) != len(self.qname_bindings) or any(
                expanded_name(name, bindings) is None
                for name in (self.concept, *(name for pair in self.dimensions for name in pair))
            ):
                raise ValueError("QName source bindings must resolve every concept/axis/member")

    def to_dict(self) -> dict[str, Any]:
        row = asdict(self)
        row["dimensions"] = [{"axis": axis, "member": member} for axis, member in self.dimensions]
        row["unit_measures"] = list(self.unit_measures)
        row.pop("qname_bindings")
        if self.qname_bindings is not None:
            bindings = dict(self.qname_bindings)
            row["qname_resolution"] = {
                "schema": "xbrl_source_qnames.v1", "basis": "ELEMENT_NAMESPACE_DECLARATIONS",
                "bindings": bindings, "concept": expanded_name(self.concept, bindings),
                "dimensions": [{"axis": expanded_name(axis, bindings), "member": expanded_name(member, bindings)}
                               for axis, member in self.dimensions],
            }
        return {"schema": "xbrl_dimension_evidence.v1", "extractor_revision": EXTRACTOR_REVISION,
                "publication_clock_basis": "SEC_ACCEPTANCE_METADATA_ONLY",
                "document_capture_status": "NOT_PROVIDED_BY_BYTES_LOADER", **row}

    @classmethod
    def from_dict(cls, raw: Any) -> XbrlDimensionEvidence:
        if not isinstance(raw, dict) or raw.get("schema") != "xbrl_dimension_evidence.v1":
            raise ValueError("XBRL source evidence schema unsupported")
        if (raw.get("extractor_revision") != EXTRACTOR_REVISION
                or raw.get("publication_clock_basis") != "SEC_ACCEPTANCE_METADATA_ONLY"
                or raw.get("document_capture_status") != "NOT_PROVIDED_BY_BYTES_LOADER"):
            raise ValueError("XBRL source evidence policy unsupported")
        data = {key: raw.get(key) for key in cls.__dataclass_fields__}
        dimensions = raw.get("dimensions")
        if not isinstance(dimensions, list) or any(not isinstance(row, dict) for row in dimensions):
            raise ValueError("XBRL source dimensions require an array")
        data["dimensions"] = tuple((row.get("axis"), row.get("member")) for row in dimensions)
        measures = raw.get("unit_measures")
        if not isinstance(measures, list) or any(not isinstance(item, str) for item in measures):
            raise ValueError("XBRL source unit measures require an array")
        data["unit_measures"] = tuple(measures)
        data["qname_bindings"] = None
        if "qname_resolution" in raw:
            resolution = raw["qname_resolution"]
            if (not isinstance(resolution, dict)
                    or set(resolution) != {"schema", "basis", "bindings", "concept", "dimensions"}
                    or resolution.get("schema") != "xbrl_source_qnames.v1"
                    or resolution.get("basis") != "ELEMENT_NAMESPACE_DECLARATIONS"
                    or not isinstance(resolution.get("bindings"), dict)):
                raise ValueError("QName resolution requires the source declaration recipe")
            data["qname_bindings"] = tuple(sorted(resolution["bindings"].items()))
        result = cls(**data)
        if result.to_dict().get("qname_resolution") != raw.get("qname_resolution"):
            raise ValueError("QName resolution differs from its retained lexical names and bindings")
        return result
