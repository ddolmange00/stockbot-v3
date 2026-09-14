from __future__ import annotations

from dataclasses import replace

from stockbot.shared.contracts.company_analysis import (
    DerivedMetrics,
    DrawdownFromHigh,
    PiotroskiSnapshot,
    TechnicalSnapshot,
    ValuationSnapshot,
)
from stockbot.shared.contracts.instrument_evidence import EvidenceHealth, SourceEvidence
from stockbot.strategies.ranking.investment_sleeves import (
    SLEEVE_ARK_INNOVATION,
    SLEEVE_BUFFETT_CORE,
    SLEEVE_BURRY_CONTRARIAN,
    STATUS_FUTURE_DATA_BLOCKED,
    STATUS_INSUFFICIENT_DATA,
    STATUS_NO_MATCH,
    STATUS_RESEARCH_WATCH,
    classify_investment_sleeves,
)
from tests.unit.test_company_analysis import _analysis


def _rich_analysis():
    base = _analysis()
    annual = replace(
        base.financial_periods[0], revenue_yoy_pct=25.0, gross_margin_pct=40.0,
    )
    tech = TechnicalSnapshot(
        as_of=base.pit_cutoff, price=100.0,
        bar_revision=base.market_snapshot.bar_revision, bar_count=260,
        sma60=80.0, rsi14=40.0,
    )
    valuation = ValuationSnapshot(
        as_of=base.pit_cutoff, price=100.0,
        price_revision=base.market_snapshot.bar_revision,
        fundamentals_revision=annual.source_revision,
        eps=10.0, per=10.0, pbr=1.2, pbr_source="self",
    )
    derived_revision = "derived:sleeve:test"
    derived = DerivedMetrics(
        as_of=base.pit_cutoff, source_revision=derived_revision,
        bar_revision=base.market_snapshot.bar_revision,
        drawdown=DrawdownFromHigh(
            lookback_bars=750, window_start_date="2023-07-01",
            window_end_date="2026-07-29", price=100.0, peak_close=140.0,
            peak_close_date="2025-01-02", peak_high=150.0,
            peak_high_date="2025-01-02", drawdown_from_close_pct=-28.57,
            drawdown_from_high_pct=-33.33,
        ),
        preferred_spread=None, market_cap=None,
        blank_reasons=(("preferred_spread", "not_available"), ("market_cap", "not_available")),
    )
    evidence = replace(
        base.evidence,
        sections=(*base.evidence.sections, SourceEvidence(
            section="derived_metrics", source="test", revision=derived_revision,
            member_revisions=(derived_revision, base.market_snapshot.bar_revision),
            as_of=base.pit_cutoff, health=EvidenceHealth.LIVE,
        )),
    )
    return replace(
        base, evidence=evidence, financial_periods=(annual,), technicals=tech,
        valuation=valuation, derived_metrics=derived,
        piotroski=PiotroskiSnapshot(
            f_score=8, coverage=9, source="test",
            fundamentals_revision=annual.source_revision,
            current_period="2025FY", prior_period="2024FY",
        ),
    )


def _by_sleeve(analysis):
    return {row.sleeve: row for row in classify_investment_sleeves(
        analysis, decision_cutoff=analysis.pit_cutoff,
    )}


def test_distinct_lenses_detect_from_pit_pinned_facts_without_entry_authority() -> None:
    rows = _by_sleeve(_rich_analysis())

    assert rows[SLEEVE_BUFFETT_CORE].status == STATUS_RESEARCH_WATCH
    assert rows[SLEEVE_ARK_INNOVATION].status == STATUS_RESEARCH_WATCH
    assert rows[SLEEVE_BURRY_CONTRARIAN].status == STATUS_RESEARCH_WATCH
    assert all(row.authority == "WATCH_ONLY" and row.short_capability is False for row in rows.values())
    assert "product_adoption" in rows[SLEEVE_ARK_INNOVATION].missing_capabilities
    assert "durable_moat_evidence" in rows[SLEEVE_BUFFETT_CORE].missing_capabilities


def test_non_detection_does_not_turn_missing_or_weak_facts_into_positive_evidence() -> None:
    base = _rich_analysis()
    weak_annual = replace(
        base.financial_periods[0], revenue_yoy_pct=-10.0, free_cash_flow=-1.0,
        roa_pct=-2.0, debt_ratio_pct=250.0, gross_margin_pct=10.0,
    )
    weak = replace(
        base, financial_periods=(weak_annual,),
        valuation=replace(base.valuation, per=60.0, pbr=8.0),
        technicals=replace(base.technicals, price=50.0, sma60=80.0),
        derived_metrics=replace(
            base.derived_metrics,
            drawdown=replace(base.derived_metrics.drawdown, drawdown_from_high_pct=-5.0),
        ),
        piotroski=replace(base.piotroski, f_score=2),
    )

    assert {row.status for row in _by_sleeve(weak).values()} == {STATUS_NO_MATCH}


def test_missing_analysis_axes_are_insufficient_not_zero_or_no_risk() -> None:
    sparse = replace(
        _analysis(), financial_periods=(), valuation=None, technicals=None,
        derived_metrics=None, piotroski=None,
    )
    rows = _by_sleeve(sparse)

    assert rows[SLEEVE_BUFFETT_CORE].status == STATUS_INSUFFICIENT_DATA
    assert rows[SLEEVE_ARK_INNOVATION].status == STATUS_INSUFFICIENT_DATA
    assert rows[SLEEVE_BURRY_CONTRARIAN].status == STATUS_INSUFFICIENT_DATA


def test_analysis_after_decision_cutoff_is_rejected_for_all_sleeves() -> None:
    rows = classify_investment_sleeves(
        _rich_analysis(), decision_cutoff="2026-07-29T23:59:59+00:00",
    )

    assert {row.status for row in rows} == {STATUS_FUTURE_DATA_BLOCKED}
    assert all(row.score is None for row in rows)
