from __future__ import annotations

from dataclasses import replace

import pytest
from trade.application.build_trading_scenario_view import (
    TradingScenarioViewError,
    build_trading_scenario_view,
    build_trading_scenario_views_section,
)

from tests.unit.test_auto_detail import _request


def _analysis() -> dict:
    return {
        "symbol": "005930",
        "analysis_id": "analysis-1",
        "revision": "analysis.rev1",
        "evidence_set_id": "evidence-1",
        "quick": {
            "section_health": [
                ["identity", "LIVE"], ["fundamentals", "LIVE"],
                ["price_bars", "LIVE"], ["news", "UNSUPPORTED"],
            ],
        },
    }


def test_scenario_view_preserves_machine_predicates_without_order_inference() -> None:
    request = replace(
        _request(),
        confirmation_predicates=("breakout", "volume_confirmed"),
        confirmation_contract_version="predicate_refs.v1",
    )

    view = build_trading_scenario_view(
        request,
        analysis=_analysis(),
        satisfied_confirmation_predicates=("breakout",),
    ).to_dict()

    assert view["research_status"] == "PARTIAL"
    assert view["confirmation_predicates"] == ["breakout", "volume_confirmed"]
    assert view["confirmation_status"] == "OBSERVED"
    assert view["unmet_confirmation_predicates"] == ["volume_confirmed"]
    assert view["invalidation_predicates"] == ["support_lost"]
    assert view["automation_status"] == "NOT_ARMED"
    assert view["playbook"] == "breakout"
    assert view["strategy_id"] is None  # 과거/알 수 없는 어휘는 뷰를 깨지 않고 명시한다
    assert view["candidate_id"] == "candidate-1"
    assert view["scan_run_id"] == "scan-1"
    assert view["match_set_id"] == "match-1"
    assert view["bar_revision"] == "bars.rev1"
    assert view["evidence_revisions"] == {
        "evidence_set_id": "evidence-1",
        "bar_revision": "bars.rev1",
        "scenario_revision": "scenario.rev1",
    }
    assert "order_status" not in view
    assert "risk_gate_status" not in view


def test_scenario_view_derives_strategy_identity_from_catalog() -> None:
    view = build_trading_scenario_view(
        replace(_request(), playbook="SWING_TREND_FOLLOW"), analysis=_analysis()
    ).to_dict()

    assert view["playbook"] == "SWING_TREND_FOLLOW"
    assert view["strategy_id"] == "S06_trend_follow"


def test_scenario_view_rejects_analysis_identity_mismatch() -> None:
    analysis = _analysis()
    analysis["revision"] = "analysis.other"

    with pytest.raises(TradingScenarioViewError, match="analysis identity"):
        build_trading_scenario_view(_request(), analysis=analysis)


def test_scenario_view_section_isolates_unmatched_analysis() -> None:
    matched = _request()
    unmatched = replace(
        _request(), request_id="evaluation-2", analysis_revision="analysis.other",
    )

    section = build_trading_scenario_views_section(
        (matched, unmatched), analysis_items=[_analysis()]
    )

    assert section["status"] == "PARTIAL"
    assert [item["request_id"] for item in section["items"]] == ["evaluation-1"]
    assert section["errors"][0]["request_id"] == "evaluation-2"


def test_legacy_request_does_not_claim_confirmation_was_observed() -> None:
    view = build_trading_scenario_view(_request(), analysis=_analysis()).to_dict()

    assert view["confirmation_status"] == "LEGACY_MISSING"
    assert view["confirmation_predicates"] == []
