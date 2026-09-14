"""Immutable append-only MarketBrief store."""
from __future__ import annotations

from dataclasses import dataclass
from pathlib import Path

from stockbot.analysis.build_market_brief import build_market_brief
from stockbot.shared.contracts.market_brief import (
    BriefKind,
    MarketBrief,
    MarketBriefError,
    parse_market_brief,
)
from stockbot.shared.paths import market_briefs_dir
from stockbot.shared.utils.atomic_json import JsonStateRead, read_json_state, write_json


@dataclass(frozen=True)
class MarketBriefCatalog:
    briefs: tuple[MarketBrief, ...]
    errors: tuple[tuple[str, str], ...]


class MarketBriefStore:
    def __init__(self, state_dir: str | Path) -> None:
        self._root = market_briefs_dir(state_dir)

    def catalog(self, session_date: str | None = None) -> MarketBriefCatalog:
        root = self._root / session_date if session_date else self._root
        if not root.exists():
            return MarketBriefCatalog((), ())
        briefs: list[MarketBrief] = []
        errors: list[tuple[str, str]] = []
        for path in sorted(root.glob("**/*.json")):
            raw = read_json_state(path)
            if raw is JsonStateRead.MISSING or raw is JsonStateRead.UNREADABLE:
                errors.append((str(path.relative_to(self._root)), "unreadable JSON"))
                continue
            try:
                briefs.append(parse_market_brief(raw))
            except MarketBriefError as exc:
                errors.append((str(path.relative_to(self._root)), str(exc)[:300]))
        briefs.sort(key=lambda item: (item.data_cutoff, item.kind.value, item.sequence))
        return MarketBriefCatalog(tuple(briefs), tuple(errors))

    def append(
        self, snapshot: dict, kind: BriefKind, *, session_date: str
    ) -> MarketBrief:
        catalog = self.catalog(session_date)
        same_kind = [item for item in catalog.briefs if item.kind is kind]
        source_ids = build_market_brief(
            snapshot, kind=kind, session_date=session_date, sequence=1,
            previous_brief_id=None, supersedes_brief_id=None,
        ).source_snapshot_ids
        cutoff = snapshot.get("generated_at_utc")
        candidate_ids = {item for item in source_ids if item.startswith("candidate:")}
        for item in same_kind:
            existing_candidate_ids = {
                source for source in item.source_snapshot_ids if source.startswith("candidate:")
            }
            if candidate_ids and candidate_ids == existing_candidate_ids:
                return item
            if not candidate_ids and item.data_cutoff == cutoff and item.source_snapshot_ids == source_ids:
                return item
        previous = catalog.briefs[-1] if catalog.briefs else None
        supersedes = same_kind[-1] if same_kind else None
        brief = build_market_brief(
            snapshot,
            kind=kind,
            session_date=session_date,
            sequence=(max((item.sequence for item in same_kind), default=0) + 1),
            previous_brief_id=previous.briefing_id if previous else None,
            supersedes_brief_id=supersedes.briefing_id if supersedes else None,
        )
        path = self._root / session_date / kind.value / f"{brief.sequence:04d}_{brief.briefing_id}.json"
        write_json(path, brief.to_dict())
        return brief


__all__ = ["MarketBriefCatalog", "MarketBriefStore"]
