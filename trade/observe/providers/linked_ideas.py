"""Evidence-gated linked-asset ideas using common point-in-time sessions only."""

from __future__ import annotations

import math
import statistics
from collections.abc import Mapping, Sequence
from itertools import pairwise
from typing import Any


def pair_divergence(
    *,
    kr: Sequence[tuple[str, float]],
    linked: Sequence[tuple[str, float]],
) -> dict[str, Any]:
    kr_by_session = {str(session): float(price) for session, price in kr}
    linked_by_session = {str(session): float(price) for session, price in linked}
    sessions = sorted(set(kr_by_session) & set(linked_by_session))
    if len(sessions) < 2:
        return {"common_sessions": len(sessions), "spread_returns": [], "zscore": None}
    spreads: list[float] = []
    for previous, current in pairwise(sessions):
        kr_return = kr_by_session[current] / kr_by_session[previous] - 1.0
        linked_return = linked_by_session[current] / linked_by_session[previous] - 1.0
        spreads.append(kr_return - linked_return)
    zscore = None
    if len(spreads) >= 3:
        deviation = statistics.stdev(spreads)
        if math.isfinite(deviation) and deviation > 0:
            zscore = (spreads[-1] - statistics.fmean(spreads)) / deviation
    return {
        "common_sessions": len(sessions),
        "spread_returns": spreads,
        "zscore": zscore,
    }


def build_linked_ideas(
    registry: Mapping[str, Any],
    *,
    series: Mapping[str, Sequence[tuple[str, float]]],
) -> dict[str, Any]:
    if registry.get("schema") != "linked_asset_registry.v1":
        raise ValueError("linked asset registry schema mismatch")
    rows: list[dict[str, Any]] = []
    for source in registry.get("relations") or []:
        if not isinstance(source, Mapping) or source.get("status") != "ACTIVE":
            continue
        evidence_url = str(source.get("evidence_url") or "")
        verified_at = str(source.get("verified_at") or "")
        if not evidence_url.startswith("https://") or not verified_at:
            continue
        kr_symbol = str(source.get("kr_symbol") or "")
        linked_symbol = str(source.get("linked_symbol") or "")
        divergence = pair_divergence(
            kr=series.get(kr_symbol, ()), linked=series.get(linked_symbol, ())
        )
        rows.append({**dict(source), **divergence})
    return {
        "schema": "linked_ideas.v1",
        "status": "OBSERVED" if rows else "EMPTY",
        "rows": rows,
        "blank_reason": None if rows else "1차 근거로 활성화된 연계 관계가 없습니다.",
    }


__all__ = ["build_linked_ideas", "pair_divergence"]
