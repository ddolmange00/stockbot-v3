from __future__ import annotations

from stockbot.analysis.build_market_brief import build_market_brief
from stockbot.analysis.market_brief_store import MarketBriefStore
from stockbot.shared.contracts.market_brief import (
    BriefKind,
    BriefSectionHealth,
    parse_market_brief,
)


def _snapshot(*, generated: str = "2026-07-30T00:10:00+00:00") -> dict:
    return {
        "schema_version": "surface_snapshot.v1",
        "generated_at_utc": generated,
        "candidates": {
            "scan_mode": "PREMARKET",
            "created_at_utc": generated,
            "scan_run_evidence": {"scan_run_id": "scan-1"},
            "top": [{"symbol": "005930", "context_score": 88.0}],
            "market_context": {
                "kospi": {"breadth_state": "NORMAL", "composite_regime": "bull_normal"}
            },
        },
        "watchlist": {"rows": [{"symbol": "005930", "classification": "earnings_watch"}]},
        "scenarios": {"watching": [{"scenario_id": "scn-1", "symbol": "005930"}], "entered": []},
        "kr_earnings": {"rows": [{"symbol": "005930", "date": "2026-07-30"}]},
        "kr_index_live": {"index": {"rows": [{"symbol": "KOSPI", "change_pct": 0.8}]}},
        "sector_rs": {"sectors": [{"sector": "반도체", "state": "LEADING"}]},
        "market_flows": {
            "status": "VALID", "health": "LIVE", "as_of": "2026-07-29",
            "rows": [{"board": "KOSPI", "state": "foreign_accum",
                      "flow_asof_session": "2026-07-29", "foreign_net_z20": 1.2}],
        },
        "us_market": {"quotes": [{"symbol": "SPY", "change_pct": 0.4}], "news": []},
    }


def test_market_brief_round_trip_preserves_identity_cutoff_and_evidence_links() -> None:
    brief = build_market_brief(
        _snapshot(),
        kind=BriefKind.PREMARKET,
        session_date="2026-07-30",
        sequence=1,
        previous_brief_id=None,
        supersedes_brief_id=None,
    )

    assert parse_market_brief(brief.to_dict()) == brief
    assert brief.briefing_id.startswith("brief_")
    assert brief.data_cutoff == "2026-07-30T00:10:00+00:00"
    assert "scan:scan-1" in brief.source_snapshot_ids
    assert all(
        fact.source_snapshot_id in brief.source_snapshot_ids
        for section in brief.sections for fact in section.facts
    )


def test_brief_kinds_have_distinct_section_vocabularies() -> None:
    snap = _snapshot()
    pre = build_market_brief(
        snap, kind=BriefKind.PREMARKET, session_date="2026-07-30", sequence=1,
        previous_brief_id=None, supersedes_brief_id=None,
    )
    intra = build_market_brief(
        snap, kind=BriefKind.INTRADAY, session_date="2026-07-30", sequence=1,
        previous_brief_id=pre.briefing_id, supersedes_brief_id=None,
    )
    post = build_market_brief(
        snap, kind=BriefKind.POSTMARKET, session_date="2026-07-30", sequence=1,
        previous_brief_id=intra.briefing_id, supersedes_brief_id=None,
    )

    assert {section.name for section in pre.sections} == {
        "overnight", "scheduled_events", "candidate_plans", "watch_plans"
    }
    assert {section.name for section in intra.sections} == {
        "breadth", "sectors", "flows", "candidate_changes", "scenario_changes",
        "watchlist_changes"
    }
    assert {section.name for section in post.sections} == {
        "official_close", "candidate_results", "scenario_results", "watchlist_results",
        "next_session_carry"
    }
    flows = next(section for section in intra.sections if section.name == "flows")
    assert flows.health is BriefSectionHealth.VALID
    assert flows.facts[0].value[0]["flow_asof_session"] == "2026-07-29"


def test_store_preserves_multiple_intraday_sequences_without_overwrite(tmp_path) -> None:
    store = MarketBriefStore(tmp_path)
    first = store.append(_snapshot(), BriefKind.INTRADAY, session_date="2026-07-30")
    second = store.append(
        _snapshot(generated="2026-07-30T02:10:00+00:00"),
        BriefKind.INTRADAY,
        session_date="2026-07-30",
    )

    assert (first.sequence, second.sequence) == (1, 2)
    assert second.previous_brief_id == first.briefing_id
    assert second.supersedes_brief_id == first.briefing_id
    catalog = store.catalog("2026-07-30")
    assert [brief.briefing_id for brief in catalog.briefs] == [
        first.briefing_id, second.briefing_id
    ]


def test_store_does_not_append_for_same_scan_snapshot_repaint(tmp_path) -> None:
    store = MarketBriefStore(tmp_path)
    first = store.append(_snapshot(), BriefKind.INTRADAY, session_date="2026-07-30")
    repaint = _snapshot(generated="2026-07-30T00:10:10+00:00")
    repaint["candidates"]["created_at_utc"] = "2026-07-30T00:10:00+00:00"

    same = store.append(repaint, BriefKind.INTRADAY, session_date="2026-07-30")

    assert same == first
    assert len(store.catalog("2026-07-30").briefs) == 1


def test_missing_section_capability_is_explicitly_unsupported() -> None:
    snap = _snapshot()
    snap.pop("kr_earnings")
    brief = build_market_brief(
        snap, kind=BriefKind.PREMARKET, session_date="2026-07-30", sequence=1,
        previous_brief_id=None, supersedes_brief_id=None,
    )
    scheduled = next(section for section in brief.sections if section.name == "scheduled_events")

    assert scheduled.health is BriefSectionHealth.UNSUPPORTED
    assert scheduled.missing_capabilities == ("kr_earnings",)
    assert scheduled.facts == ()


def test_intraday_flow_capability_preserves_unsupported_and_stale_health() -> None:
    missing = _snapshot()
    missing.pop("market_flows")
    unsupported = build_market_brief(
        missing, kind=BriefKind.INTRADAY, session_date="2026-07-30", sequence=1,
        previous_brief_id=None, supersedes_brief_id=None,
    )
    missing_flows = next(section for section in unsupported.sections if section.name == "flows")
    assert missing_flows.health is BriefSectionHealth.UNSUPPORTED
    assert missing_flows.missing_capabilities == ("market_flows",)

    stale = _snapshot()
    stale["market_flows"]["health"] = "STALE"
    stale_brief = build_market_brief(
        stale, kind=BriefKind.INTRADAY, session_date="2026-07-30", sequence=1,
        previous_brief_id=None, supersedes_brief_id=None,
    )
    stale_flows = next(section for section in stale_brief.sections if section.name == "flows")
    assert stale_flows.health is BriefSectionHealth.STALE


def test_durable_evaluation_events_fill_intraday_and_postmarket_scenario_sections() -> None:
    snap = _snapshot()
    requested = {
        "request_id": "evaluation-1", "candidate_id": "candidate-1",
        "scenario_id": "scenario-1", "scenario_revision": "scenario.rev1",
        "to_state": "REQUESTED", "reason": "operator nominated",
        "evidence_revision": "scenario.rev1", "at": "2026-07-30T01:00:00+00:00",
    }
    result = {
        "request_id": "evaluation-1", "candidate_id": "candidate-1",
        "scenario_id": "scenario-1", "scenario_revision": "scenario.rev1",
        "to_state": "INVALIDATED", "reason": "support_lost",
        "evidence_revision": "scenario_queue:abc", "at": "2026-07-30T02:00:00+00:00",
    }
    snap["candidate_transition_events"] = [requested]
    snap["scenario_transition_events"] = [requested, result]
    snap["candidate_result_events"] = [result]
    snap["scenario_result_events"] = [result]

    intra = build_market_brief(
        snap, kind=BriefKind.INTRADAY, session_date="2026-07-30", sequence=1,
        previous_brief_id=None, supersedes_brief_id=None,
    )
    post = build_market_brief(
        snap, kind=BriefKind.POSTMARKET, session_date="2026-07-30", sequence=1,
        previous_brief_id=None, supersedes_brief_id=None,
    )

    scenario_changes = next(section for section in intra.sections if section.name == "scenario_changes")
    candidate_changes = next(section for section in intra.sections if section.name == "candidate_changes")
    scenario_results = next(section for section in post.sections if section.name == "scenario_results")
    candidate_results = next(section for section in post.sections if section.name == "candidate_results")
    assert scenario_changes.health is BriefSectionHealth.VALID
    assert candidate_changes.health is BriefSectionHealth.VALID
    assert scenario_results.health is BriefSectionHealth.VALID
    assert candidate_results.health is BriefSectionHealth.VALID
    assert scenario_changes.facts[0].value[-1]["evidence_revision"] == "scenario_queue:abc"
    assert candidate_changes.facts[0].value == [requested]
    assert candidate_results.facts[0].value == [result]


def test_watchlist_brief_sections_only_include_exact_session_date_transitions() -> None:
    snap = _snapshot()
    current = {
        "event_id": "watchlist:005930:REMOVED:2026-07-30",
        "event_type": "REMOVED",
        "symbol": "005930",
        "to_state": "INACTIVE",
        "effective_date": "2026-07-30",
        "reason": "stale:5_calendar_days",
        "registration_source": "auto",
        "registration_provenance": {
            "source_context": "AUTO_SCAN", "symbol": "005930", "market": "KR",
            "candidate_id": "candidate-1", "scan_run_id": "scan-1", "bar_revision": "bar-1",
        },
    }
    old = {**current, "event_id": "watchlist:000660:REGISTERED:2026-07-29",
           "event_type": "REGISTERED", "symbol": "000660",
           "to_state": "ACTIVE", "effective_date": "2026-07-29"}
    snap["watchlist_transition_events"] = [old, current]

    intra = build_market_brief(
        snap, kind=BriefKind.INTRADAY, session_date="2026-07-30", sequence=1,
        previous_brief_id=None, supersedes_brief_id=None,
    )
    post = build_market_brief(
        snap, kind=BriefKind.POSTMARKET, session_date="2026-07-30", sequence=1,
        previous_brief_id=None, supersedes_brief_id=None,
    )

    changes = next(section for section in intra.sections if section.name == "watchlist_changes")
    results = next(section for section in post.sections if section.name == "watchlist_results")
    assert changes.health is BriefSectionHealth.VALID
    assert results.health is BriefSectionHealth.VALID
    assert changes.facts[0].value == [current]
    assert results.facts[0].value == [current]
    assert changes.facts[0].value[0]["registration_provenance"]["candidate_id"] == "candidate-1"
