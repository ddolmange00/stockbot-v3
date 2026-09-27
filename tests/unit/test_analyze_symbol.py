from __future__ import annotations

from stockbot.analysis.analyze_symbol import (
    build_full_analysis_view,
    build_quick_analysis_view,
    load_analyze_symbol,
)
from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
from tests.unit.test_company_analysis import (
    _analysis,
    _analysis_with_derived,
    _analysis_with_research_axes,
)


def test_full_view_projects_technicals_and_short_interest_to_desk() -> None:
    """producer 가 저장한 technicals·short_interest 가 desk 가 읽는 full view 까지 관통한다.

    이 키가 view projection 에서 빠지면 desk 는 값을 영영 못 읽고 '미주입'으로 거짓 표기한다
    (§3-O 소비자 배선 미완결 회귀 잠금).
    """
    analysis = _analysis_with_derived()
    full = build_full_analysis_view(analysis)

    assert full.technicals is analysis.technicals
    assert full.short_interest is analysis.short_interest
    payload = full.to_dict()
    assert payload["technicals"] is not None
    assert payload["technicals"]["rsi14"] == analysis.technicals.rsi14
    assert payload["short_interest"] is not None
    assert payload["short_interest"]["short_ratio_pct"] == 4.2
    assert payload["short_interest"]["cover_signal"] is True


def test_quick_and_full_views_are_pure_projections_of_one_analysis_revision() -> None:
    analysis = _analysis()

    quick = build_quick_analysis_view(analysis)
    full = build_full_analysis_view(analysis)

    assert quick.analysis_id == full.analysis_id == analysis.analysis_id
    assert quick.revision == full.revision == analysis.revision
    assert quick.evidence_set_id == full.evidence_set_id == analysis.evidence.evidence_set_id
    assert quick.pit_cutoff == full.pit_cutoff == analysis.pit_cutoff
    assert quick.business_summary == analysis.business_facts[0].text
    assert quick.latest_financial == analysis.financial_periods[0]
    assert full.financial_periods == analysis.financial_periods
    assert full.section_health == (
        ("fundamentals", "LIVE"),
        ("business", "LIVE"),
        ("disclosures", "LIVE"),
        ("price_supply", "LIVE"),
        ("news", "LIVE"),
        ("ownership", "UNSUPPORTED"),
    )


def test_analysis_views_do_not_create_trading_scenarios_or_scores() -> None:
    quick = build_quick_analysis_view(_analysis())
    full = build_full_analysis_view(_analysis())

    for view in (quick, full):
        assert not hasattr(view, "scenario_id")
        assert not hasattr(view, "entry")
        assert not hasattr(view, "target")
        assert not hasattr(view, "score")


def test_load_analyze_symbol_reads_non_candidate_from_durable_analysis_store(tmp_path) -> None:
    analysis = _analysis()
    CompanyAnalysisStore(tmp_path / "observe").save(analysis)

    result = load_analyze_symbol(
        CompanyAnalysisStore(tmp_path / "observe"), symbol="005930", market="kr"
    )

    assert result is not None
    assert result.quick.analysis_id == result.full.analysis_id == analysis.analysis_id
    assert result.quick.revision == result.full.revision == analysis.revision
    assert not hasattr(result.quick, "candidate_id")


def test_load_analyze_symbol_returns_none_without_synthesizing_missing_analysis(tmp_path) -> None:
    assert load_analyze_symbol(
        CompanyAnalysisStore(tmp_path / "observe"), symbol="005930", market="KR"
    ) is None


def test_full_view_projects_research_axes_to_desk() -> None:
    """컨센서스·일별 수급·공매도/대차가 desk 가 읽는 full view 까지 관통한다.

    producer 가 저장해도 view projection 에서 빠지면 화면은 영영 못 읽는다(§3-O 소비자 배선).
    """
    analysis = _analysis_with_research_axes()
    full = build_full_analysis_view(analysis)

    assert full.consensus is analysis.consensus
    assert full.investor_flow is analysis.investor_flow
    assert full.short_flow is analysis.short_flow

    payload = full.to_dict()
    assert payload["consensus"]["target_price_avg"] == 100_000.0
    assert len(payload["consensus"]["opinions"]) == 2
    assert payload["consensus"]["opinions"][0]["prior_opinion"] == "중립"
    assert payload["investor_flow"]["decomposed"] is True
    assert payload["investor_flow"]["rows"][0]["pension_net_qty"] == 1_179_147.0
    assert payload["short_flow"]["loan_rows"][0]["balance_qty"] == 94_663_584.0
    assert payload["short_flow"]["sale_rows"][0]["short_volume_ratio_pct"] == 2.91
    assert {row["sleeve"] for row in payload["investment_sleeves"]} == {
        "BUFFETT_CORE", "ARK_INNOVATION", "BURRY_CONTRARIAN",
    }
    assert all(row["authority"] == "WATCH_ONLY" for row in payload["investment_sleeves"])
    scores = payload["horizon_decision_scores"]
    assert scores["aggregation_rule"] == "NO_CROSS_HORIZON_OVERALL_SCORE"
    assert set(scores["scores"]) == {"INTRADAY", "SWING", "LONG_TERM"}


def test_full_view_keeps_research_axes_absent_for_older_revisions() -> None:
    payload = build_full_analysis_view(_analysis()).to_dict()

    assert payload["consensus"] is None
    assert payload["investor_flow"] is None
    assert payload["short_flow"] is None
