from __future__ import annotations

from dataclasses import replace
from datetime import UTC, datetime

import pytest
from trade.application.build_trading_scenario_view import (
    TradingScenarioViewError,
    build_trading_scenario_view,
    build_trading_scenario_views_section,
)
from trade.application.nominate_candidate import EvaluationEvent, EvaluationRequestState

from tests.unit.test_auto_detail import NOW, _request

_SECTION_NOW = datetime(2026, 7, 31, tzinfo=UTC)


def _closed(state: EvaluationRequestState, **changes):
    """만료 시각이 이미 지난 종결 요청 — 실제 원장에 남아 있는 지난 기록의 형상."""
    base = _request(**changes)
    return replace(
        base,
        state=state,
        timeline=(
            *base.timeline,
            EvaluationEvent(base.state, state, NOW, "session closed", "scenario.rev1"),
        ),
    )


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
        (matched, unmatched), analysis_items=[_analysis()], now=_SECTION_NOW
    )

    assert section["status"] == "PARTIAL"
    assert [item["request_id"] for item in section["items"]] == ["evaluation-1"]
    assert section["errors"][0]["request_id"] == "evaluation-2"
    assert section["expired_lineage"] == []


def test_superseded_analysis_of_a_closed_expired_request_is_lineage_not_an_error() -> None:
    """종목당 1파일을 덮어쓰는 재분석 뒤에 남는 지난 기록 — 섹션을 BROKEN 으로 만들지 않는다."""
    closed = _closed(
        EvaluationRequestState.EXPIRED,
        request_id="evaluation-2",
        analysis_revision="analysis.other",
    )

    section = build_trading_scenario_views_section(
        (_request(), closed), analysis_items=[_analysis()], now=_SECTION_NOW
    )

    assert section["errors"] == []
    assert section["status"] == "VALID"
    assert section["expired_lineage"] == [{
        "request_id": "evaluation-2",
        "symbol": "005930",
        "reason": "ANALYSIS_ID_SUPERSEDED",
    }]


def test_a_live_request_with_a_missing_analysis_is_still_a_section_error() -> None:
    """뮤테이션: 같은 행의 상태만 살아있게 바꾸면 다시 진짜 결함으로 잡힌다."""
    live = replace(
        _closed(
            EvaluationRequestState.EXPIRED,
            request_id="evaluation-2",
            analysis_revision="analysis.other",
        ),
        state=EvaluationRequestState.WATCHING,
        timeline=(
            *_request().timeline,
            EvaluationEvent(
                EvaluationRequestState.REQUESTED, EvaluationRequestState.WATCHING,
                NOW, "band approached", "scenario.rev1",
            ),
        ),
    )

    section = build_trading_scenario_views_section(
        (live,), analysis_items=[_analysis()], now=_SECTION_NOW
    )

    assert section["expired_lineage"] == []
    assert [row["code"] for row in section["errors"]] == ["ANALYSIS_IDENTITY_MISSING"]
    assert section["status"] == "BROKEN"


def test_a_closed_request_still_inside_its_validity_window_is_a_section_error() -> None:
    closed = _closed(
        EvaluationRequestState.EXPIRED,
        request_id="evaluation-2",
        analysis_revision="analysis.other",
    )

    section = build_trading_scenario_views_section(
        (closed,), analysis_items=[_analysis()],
        now=datetime(2026, 7, 30, 5, tzinfo=UTC),  # valid_until 06:00 이전
    )

    assert section["expired_lineage"] == []
    assert [row["code"] for row in section["errors"]] == ["ANALYSIS_IDENTITY_MISSING"]


def test_lineage_only_section_says_why_it_is_blank_instead_of_claiming_none_exist() -> None:
    closed = _closed(
        EvaluationRequestState.EXPIRED,
        request_id="evaluation-2",
        analysis_revision="analysis.other",
    )

    section = build_trading_scenario_views_section(
        (closed,), analysis_items=[_analysis()], now=_SECTION_NOW
    )

    assert section["status"] == "EMPTY"
    assert section["errors"] == []
    assert "재분석" in section["blank_reason"]


def test_legacy_request_does_not_claim_confirmation_was_observed() -> None:
    view = build_trading_scenario_view(_request(), analysis=_analysis()).to_dict()

    assert view["confirmation_status"] == "LEGACY_MISSING"
    assert view["confirmation_predicates"] == []


# ── R3: 요청 시점 분석 동결(pinned_analysis) — 재분석이 저장소를 덮어써도 행이 사라지지 않는다 ──

def _pinned_analysis(**changes) -> dict:
    """``project_pinned_analysis`` 가 만드는 것과 같은 형상의 동결 투영."""
    return {**_analysis(), **changes}


def test_live_request_renders_from_pinned_analysis_when_the_store_record_was_replaced() -> None:
    """저장소 조회 실패(재분석 교체)여도 얼려 둔 근거로 렌더하고 출처를 각인한다."""
    live = replace(_request(), pinned_analysis=_pinned_analysis())

    section = build_trading_scenario_views_section(
        (live,), analysis_items=[], now=_SECTION_NOW,   # 저장소에 이 신원 없음
    )

    assert section["status"] == "VALID"
    assert section["errors"] == []
    assert section["expired_lineage"] == []
    row = section["items"][0]
    assert row["analysis_source"] == "PINNED_AT_REQUEST"
    assert row["research_status"] == "PARTIAL"          # 얼린 section_health 로 판정
    assert row["request_id"] == "evaluation-1"


def test_store_record_wins_over_the_pinned_projection() -> None:
    """뮤테이션: 저장소에 신원이 있으면 동결 사본이 아니라 현 레코드를 읽는다."""
    live = replace(_request(), pinned_analysis=_pinned_analysis())

    section = build_trading_scenario_views_section(
        (live,), analysis_items=[_analysis()], now=_SECTION_NOW,
    )

    assert section["items"][0]["analysis_source"] == "STORE"


def test_v1_request_without_a_pinned_projection_keeps_its_old_classification() -> None:
    """구 기록(pinned_analysis 부재)은 승격되지 않는다 — 지난 기록/결함 분류가 그대로다."""
    closed = _closed(
        EvaluationRequestState.EXPIRED,
        request_id="evaluation-2",
        analysis_revision="analysis.other",
    )
    assert closed.pinned_analysis is None

    section = build_trading_scenario_views_section(
        (closed,), analysis_items=[_analysis()], now=_SECTION_NOW,
    )

    assert section["items"] == []
    assert section["expired_lineage"][0]["request_id"] == "evaluation-2"


def test_scenario_view_rejects_an_unknown_analysis_source() -> None:
    with pytest.raises(TradingScenarioViewError, match="analysis_source"):
        build_trading_scenario_view(
            _request(), analysis=_analysis(), analysis_source="GUESSED",
        )
