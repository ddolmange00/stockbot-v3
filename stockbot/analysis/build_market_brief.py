"""Pure projection from one surface snapshot into a kind-specific MarketBrief."""
from __future__ import annotations

import hashlib
import json
from typing import Any

from stockbot.shared.contracts.market_brief import (
    BriefFact,
    BriefKind,
    BriefSection,
    BriefSectionHealth,
    MarketBrief,
)


def _source_ids(snapshot: dict[str, Any]) -> tuple[str, ...]:
    # ``market_briefs`` is a derivative archive embedded into the surface after this source digest
    # is computed.  Top-level projection metadata is likewise derivative.  Excluding both avoids a
    # self-referential digest and lets a one-shot export persist the new brief in the same snapshot
    # while still identifying the exact research facts that produced it.
    source_snapshot = {
        key: value for key, value in snapshot.items()
        if key not in {
            "market_briefs", "snapshot_id", "producer_revision", "source_as_of",
            "section_health",
            # producer_roots = 실행 환경(절대경로·pid·cwd) 각인이라 같은 사실을 다른 머신·프로세스에서
            # 재투영하면 값이 달라진다. 연구 사실의 digest 에 섞으면 brief 재현이 환경 의존이 된다.
            "producer_roots",
        }
    }
    encoded = json.dumps(
        source_snapshot, ensure_ascii=False, sort_keys=True, separators=(",", ":"), allow_nan=False
    ).encode("utf-8")
    ids = [f"surface:{hashlib.sha256(encoded).hexdigest()[:24]}"]
    candidates = snapshot.get("candidates")
    evidence = candidates.get("scan_run_evidence") if isinstance(candidates, dict) else None
    scan_id = evidence.get("scan_run_id") if isinstance(evidence, dict) else None
    if isinstance(scan_id, str) and scan_id:
        ids.append(f"scan:{scan_id}")
    if isinstance(candidates, dict):
        candidate_identity = {
            "scan_run_id": scan_id,
            "created_at_utc": candidates.get("created_at_utc"),
            "scan_mode": candidates.get("scan_mode"),
            "latest_file": candidates.get("latest_file"),
        }
        encoded_candidate = json.dumps(
            candidate_identity, sort_keys=True, separators=(",", ":"), allow_nan=False
        ).encode("utf-8")
        ids.append(f"candidate:{hashlib.sha256(encoded_candidate).hexdigest()[:24]}")
    return tuple(ids)


def _section(
    name: str,
    snapshot: dict[str, Any],
    capability: str,
    values: tuple[tuple[str, Any], ...],
    source_id: str,
    *,
    stale: bool = False,
) -> BriefSection:
    if capability not in snapshot:
        return BriefSection(
            name=name, health=BriefSectionHealth.UNSUPPORTED,
            missing_capabilities=(capability,),
        )
    facts = tuple(
        BriefFact(label=label, value=value, source_snapshot_id=source_id)
        for label, value in values if value not in (None, [], {}, ())
    )
    health = BriefSectionHealth.STALE if stale else (
        BriefSectionHealth.VALID if facts else BriefSectionHealth.EMPTY
    )
    return BriefSection(name=name, health=health, facts=facts)


def _events_for_session(snapshot: dict[str, Any], capability: str, session_date: str) -> list:
    events = snapshot.get(capability)
    if not isinstance(events, list):
        return []
    return [
        event for event in events
        if isinstance(event, dict) and event.get("effective_date") == session_date
    ]


def build_market_brief(
    snapshot: dict[str, Any],
    *,
    kind: BriefKind,
    session_date: str,
    sequence: int,
    previous_brief_id: str | None,
    supersedes_brief_id: str | None,
) -> MarketBrief:
    if not isinstance(snapshot, dict):
        raise TypeError("snapshot must be a dict")
    source_ids = _source_ids(snapshot)
    surface_id = source_ids[0]
    candidates = snapshot.get("candidates") if isinstance(snapshot.get("candidates"), dict) else {}
    scan_source = next((item for item in source_ids if item.startswith("scan:")), surface_id)
    stale = candidates.get("freshness") == "stale"
    watchlist = snapshot.get("watchlist") if isinstance(snapshot.get("watchlist"), dict) else {}
    scenarios = snapshot.get("scenarios") if isinstance(snapshot.get("scenarios"), dict) else {}
    market_flows = (
        snapshot.get("market_flows") if isinstance(snapshot.get("market_flows"), dict) else {}
    )
    watchlist_events = _events_for_session(
        snapshot, "watchlist_transition_events", session_date
    )

    if kind is BriefKind.PREMARKET:
        sections = (
            _section("overnight", snapshot, "us_market", (
                ("previous_us_close", (snapshot.get("us_market") or {}).get("quotes")),
                ("overnight_news", (snapshot.get("us_market") or {}).get("news")),
            ), surface_id),
            _section("scheduled_events", snapshot, "kr_earnings", (
                ("earnings_calendar", (snapshot.get("kr_earnings") or {}).get("rows")),
            ), surface_id),
            _section("candidate_plans", snapshot, "candidates", (
                ("top_candidates", candidates.get("top")),
            ), scan_source, stale=stale),
            _section("watch_plans", snapshot, "watchlist", (
                ("watchlist", watchlist.get("rows")),
                ("watching_scenarios", scenarios.get("watching")),
            ), surface_id),
        )
    elif kind is BriefKind.INTRADAY:
        sections = (
            _section("breadth", snapshot, "candidates", (
                ("market_context", candidates.get("market_context")),
                ("live_indices", (snapshot.get("kr_index_live") or {}).get("index")),
            ), surface_id, stale=stale),
            _section("sectors", snapshot, "sector_rs", (
                ("sector_rs", (snapshot.get("sector_rs") or {}).get("sectors")),
            ), surface_id),
            _section("flows", snapshot, "market_flows", (
                ("market_flows", market_flows.get("rows")),
            ), surface_id, stale=market_flows.get("health") == "STALE"),
            _section("candidate_changes", snapshot, "candidate_transition_events", (
                ("candidate_transition_events", snapshot.get("candidate_transition_events")),
            ), surface_id),
            _section("scenario_changes", snapshot, "scenario_transition_events", (
                ("scenario_transition_events", snapshot.get("scenario_transition_events")),
            ), surface_id),
            _section("watchlist_changes", snapshot, "watchlist_transition_events", (
                ("watchlist_transition_events", watchlist_events),
            ), surface_id),
        )
    else:
        sections = (
            _section("official_close", snapshot, "candidates", (
                ("market_context", candidates.get("market_context")),
            ), scan_source, stale=stale),
            _section("candidate_results", snapshot, "candidate_result_events", (
                ("candidate_result_events", snapshot.get("candidate_result_events")),
            ), surface_id),
            _section("scenario_results", snapshot, "scenario_result_events", (
                ("scenario_result_events", snapshot.get("scenario_result_events")),
            ), surface_id),
            _section("watchlist_results", snapshot, "watchlist_transition_events", (
                ("watchlist_transition_events", watchlist_events),
            ), surface_id),
            _section("next_session_carry", snapshot, "watchlist", (
                ("watchlist", watchlist.get("rows")),
                ("watching_scenarios", scenarios.get("watching")),
            ), surface_id),
        )

    identity_payload = {
        "kind": kind.value, "market": "KR", "session_date": session_date,
        "sequence": sequence, "data_cutoff": snapshot.get("generated_at_utc"),
        "source_snapshot_ids": source_ids, "previous": previous_brief_id,
        "supersedes": supersedes_brief_id,
        "sections": [section.to_dict() for section in sections],
    }
    digest = hashlib.sha256(json.dumps(
        identity_payload, ensure_ascii=False, sort_keys=True, separators=(",", ":"), allow_nan=False
    ).encode("utf-8")).hexdigest()[:24]
    return MarketBrief(
        briefing_id=f"brief_{digest}", kind=kind, market="KR", session_date=session_date,
        sequence=sequence, data_cutoff=str(snapshot.get("generated_at_utc") or ""),
        source_snapshot_ids=source_ids, previous_brief_id=previous_brief_id,
        supersedes_brief_id=supersedes_brief_id, sections=sections,
    )


__all__ = ["build_market_brief"]
