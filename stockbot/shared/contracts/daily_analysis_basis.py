"""Immutable receipt of the exact completed daily-bar set used in research."""
from __future__ import annotations

import hashlib
import json
from dataclasses import dataclass
from datetime import date, datetime
from typing import Any


@dataclass(frozen=True)
class DailyAnalysisBasis:
    market: str
    cutoff: str
    source_bar_revision: str
    completed_bar_revision: str | None
    calendar_revision: str
    calendar_source: str
    completed_through: str | None
    completed_at: str | None
    included_count: int
    exclusions: tuple[tuple[str, str], ...]
    status: str
    blank_reason: str | None = None
    schema_version: str = "daily_analysis_basis.v1"

    def __post_init__(self) -> None:
        if self.schema_version != "daily_analysis_basis.v1" or self.market not in {"KR", "US"}:
            raise ValueError("unsupported daily analysis basis")
        for value in (self.source_bar_revision, self.calendar_revision, self.calendar_source):
            if not isinstance(value, str) or not value.strip():
                raise ValueError("daily analysis basis requires source/calendar revisions")
        cutoff = datetime.fromisoformat(self.cutoff.replace("Z", "+00:00"))
        if cutoff.tzinfo is None or cutoff.utcoffset() is None:
            raise ValueError("daily basis cutoff must include timezone")
        if isinstance(self.included_count, bool) or not isinstance(self.included_count, int) or self.included_count < 0:
            raise ValueError("daily basis included_count must be nonnegative")
        if self.status not in {"READY", "PARTIAL", "NOT_READY"}:
            raise ValueError("invalid daily basis status")
        if not isinstance(self.exclusions, tuple):
            raise ValueError("daily basis exclusions must be immutable")
        previous = ""
        for day, reason in self.exclusions:
            if date.fromisoformat(day).isoformat() != day or day <= previous:
                raise ValueError("daily basis exclusion dates must be canonical and ordered")
            if reason not in {"FORMING", "PRE_SESSION", "FUTURE", "CLOSED_SESSION", "CALENDAR_UNKNOWN"}:
                raise ValueError("invalid daily basis exclusion reason")
            previous = day
        ready = self.status in {"READY", "PARTIAL"}
        if ready != (self.included_count > 0):
            raise ValueError("daily basis readiness/count mismatch")
        if ready:
            if not self.completed_bar_revision or not self.completed_through or not self.completed_at:
                raise ValueError("ready daily basis requires completed set/date/clock")
            if date.fromisoformat(self.completed_through).isoformat() != self.completed_through:
                raise ValueError("daily basis completed date must be canonical")
            closed = datetime.fromisoformat(self.completed_at.replace("Z", "+00:00"))
            if closed.tzinfo is None or closed.utcoffset() is None or closed > cutoff:
                raise ValueError("daily basis completion must be known by cutoff")
            if any(day <= self.completed_through and reason in {"FORMING", "PRE_SESSION", "FUTURE", "CALENDAR_UNKNOWN"}
                   for day, reason in self.exclusions):
                raise ValueError("daily basis has unproved rows inside completed set")
        elif any(value is not None for value in (self.completed_bar_revision, self.completed_through, self.completed_at)):
            raise ValueError("not-ready daily basis cannot claim a completed set")
        if self.status != "READY" and not self.blank_reason:
            raise ValueError("incomplete daily basis requires reason")

    def to_dict(self) -> dict[str, Any]:
        return {"schema_version": self.schema_version, "market": self.market, "cutoff": self.cutoff,
                "source_bar_revision": self.source_bar_revision,
                "completed_bar_revision": self.completed_bar_revision, "calendar_revision": self.calendar_revision,
                "calendar_source": self.calendar_source,
                "completed_through": self.completed_through, "completed_at": self.completed_at,
                "included_count": self.included_count,
                "exclusions": [{"date": day, "reason": reason} for day, reason in self.exclusions],
                "status": self.status, "blank_reason": self.blank_reason}

    @property
    def revision(self) -> str:
        content = json.dumps(self.to_dict(), sort_keys=True, ensure_ascii=False, separators=(",", ":"))
        return "daily_basis_" + hashlib.sha256(content.encode()).hexdigest()[:24]

    @classmethod
    def from_dict(cls, raw: object) -> DailyAnalysisBasis:
        if not isinstance(raw, dict) or not isinstance(raw.get("exclusions"), list):
            raise ValueError("daily analysis basis must be an object with exclusions")
        return cls(**{key: value for key, value in raw.items() if key != "exclusions"},
                   exclusions=tuple((row["date"], row["reason"]) for row in raw["exclusions"]))
