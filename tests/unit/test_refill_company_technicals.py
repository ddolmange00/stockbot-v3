from __future__ import annotations

import json
from dataclasses import replace

import pytest

from stockbot.analysis.build_company_analysis import content_analysis_id
from stockbot.analysis.chart_series_store import ChartSeriesStore
from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
from stockbot.analysis.daily_analysis_basis import completed_daily_series
from stockbot.analysis.produce_company_analysis import (
    CompanyAnalysisRequest,
    SectionLoad,
    produce_company_analysis,
)
from stockbot.analysis.refill_company_technicals import (
    SKIP_CHART_MISSING,
    SKIP_DAILY_BASIS_REQUIRED,
    refill_company_technicals,
    reprocess_completed_daily_analyses,
    with_completed_daily_basis,
)
from stockbot.shared.contracts.company_analysis import TECHNICALS_REFILL_MARK, MarketSnapshot
from stockbot.shared.contracts.instrument_evidence import EvidenceHealth, SourceEvidence
from tests.unit.test_analyze_stock_script import _long_series
from tests.unit.test_produce_company_analysis import _IdentityLoader

_PIT = "2026-07-30T00:00:00+00:00"


def _produce(observe, series, *, with_chart: bool, benchmark=None, basis=None,
             price_as_of="2026-07-29T06:30:00+00:00"):
    """One analysis through the producer, pinned to ``series`` like the candidate path."""

    def market(request: CompanyAnalysisRequest):
        return SectionLoad(
            evidence=SourceEvidence(
                source="candidate_pinned_chart_and_mark",
                section="price_bars",
                revision="candidate_market_test",
                member_revisions=tuple(dict.fromkeys((series.bar_set_id, *(
                    (basis.source_bar_revision, basis.calendar_revision, basis.revision) if basis else ()
                )))),
                as_of=price_as_of,
                health=EvidenceHealth.STALE,
                coverage=1.0,
            ),
            payload=MarketSnapshot(
                price=series.bars[-1].close,
                price_as_of=price_as_of,
                bar_revision=series.bar_set_id,
                daily_basis=basis,
            ),
            chart_series=series if with_chart else None,
        )

    label, closes = benchmark or (None, None)
    return produce_company_analysis(
        CompanyAnalysisRequest(
            symbol="005930", market="KR", fallback_name="삼성전자",
            pit_cutoff=_PIT, generator_revision="git:test",
        ),
        store=CompanyAnalysisStore(observe),
        identity_loader=_IdentityLoader(),
        market_loader=market,
        benchmark_label=label,
        benchmark_closes=closes,
    )


def _benchmark(series):
    closes = {bar.date.replace("-", ""): 2500.0 + (index % 5) * 7 - index * 0.3
              for index, bar in enumerate(series.bars)}
    return "KOSPI", closes


def test_refill_derives_the_same_technicals_the_producer_derives_from_the_pinned_series(
    tmp_path,
) -> None:
    series, basis = completed_daily_series(_long_series(sessions=80))
    ChartSeriesStore(tmp_path).save(series)
    benchmark = _benchmark(series)
    expected = _produce(tmp_path / "expected", series, with_chart=True, benchmark=benchmark, basis=basis)
    stored = _produce(tmp_path, series, with_chart=False, benchmark=benchmark, basis=basis)
    assert stored.technicals is None  # the defect this refill repairs
    assert expected.technicals is not None and expected.technicals.beta is not None

    result = refill_company_technicals(tmp_path, "KR", benchmark_for=lambda _symbol: benchmark)

    assert result.refilled == ("005930",) and dict(result.skipped) == {}
    refilled = CompanyAnalysisStore(tmp_path).load("KR", "005930")
    assert refilled is not None
    assert refilled.technicals == expected.technicals
    # Everything else is the stored analysis; the revision is marked and the id re-addressed.
    assert refilled.evidence == stored.evidence and refilled.pit_cutoff == stored.pit_cutoff
    assert refilled.derived_metrics == stored.derived_metrics
    assert refilled.revision == stored.revision + TECHNICALS_REFILL_MARK
    assert refilled.analysis_id != stored.analysis_id
    body = refilled.to_dict()
    body.pop("schema_version")
    body.pop("analysis_id")
    assert content_analysis_id(body) == refilled.analysis_id

    again = refill_company_technicals(tmp_path, "KR", benchmark_for=lambda _symbol: benchmark)
    assert again.refilled == () and again.already_present == 1


def test_refill_dry_run_writes_nothing(tmp_path) -> None:
    series, basis = completed_daily_series(_long_series())
    ChartSeriesStore(tmp_path).save(series)
    _produce(tmp_path, series, with_chart=False, basis=basis)
    store = CompanyAnalysisStore(tmp_path)
    before = store.texts("KR", all_revisions=True)

    result = refill_company_technicals(
        tmp_path, "KR", benchmark_for=lambda _symbol: (None, None), dry_run=True
    )

    assert result.refilled == ("005930",)
    assert store.texts("KR", all_revisions=True) == before


def test_refill_skips_with_a_reason_when_the_pinned_series_is_absent_or_after_the_cutoff(
    tmp_path,
) -> None:
    absent_dir, late_dir = tmp_path / "absent", tmp_path / "late"
    absent, absent_basis = completed_daily_series(_long_series())
    _produce(absent_dir, absent, with_chart=False, basis=absent_basis)  # not saved
    late = _long_series(as_of="2026-07-30T06:30:00+00:00")  # as_of after the analysis cutoff
    ChartSeriesStore(late_dir).save(late)
    _produce(late_dir, late, with_chart=False)

    for observe, reason in ((absent_dir, SKIP_CHART_MISSING), (late_dir, SKIP_DAILY_BASIS_REQUIRED)):
        store = CompanyAnalysisStore(observe)
        before = store.texts("KR", all_revisions=True)
        result = refill_company_technicals(
            observe, "KR", benchmark_for=lambda _symbol: (None, None)
        )
        assert result.refilled == ()
        assert dict(result.skipped) == {reason: ("005930",)}
        assert store.texts("KR", all_revisions=True) == before
        assert json.loads(before[0][1])["technicals"] is None


def test_reprocess_preserves_original_and_latest_chart_and_recalculates_completed_inputs(tmp_path):
    raw = _long_series(sessions=80, as_of="2026-07-29T01:00:00Z")
    charts = ChartSeriesStore(tmp_path)
    charts.save(raw)
    original = _produce(tmp_path, raw, with_chart=True, benchmark=_benchmark(raw))
    store = CompanyAnalysisStore(tmp_path)
    old_text = store.load_text("KR", "005930")
    pointers = charts.latest_index()
    # The old path may not introduce another forming-bar calculation.
    missing = _produce(tmp_path / "missing", raw, with_chart=False)
    assert missing.technicals is None
    skipped = refill_company_technicals(tmp_path / "missing", "KR", benchmark_for=lambda _: (None, None))
    assert skipped.skipped == {SKIP_DAILY_BASIS_REQUIRED: ("005930",)}
    result = reprocess_completed_daily_analyses(tmp_path, "KR", reprocessed_at="2026-10-01T02:00:00Z")
    assert result.refilled == ("005930",) and result.skipped == {}
    updated = store.load("KR", "005930")
    assert updated.analysis_id != original.analysis_id
    assert store.load_text("KR", "005930", analysis_id=original.analysis_id) == old_text
    assert charts.latest_index() == pointers
    assert updated.reprocessing.parent_analysis_id == original.analysis_id
    assert updated.reprocessing.interpretation == "RETROSPECTIVE_CORRECTION"
    assert updated.pit_cutoff == original.pit_cutoff
    basis = updated.market_snapshot.daily_basis
    assert basis.completed_through == "2026-07-28"
    assert ("2026-07-29", "FORMING") in basis.exclusions
    assert updated.technicals.bar_count == basis.included_count < len(raw.bars)
    assert updated.derived_metrics.drawdown.window_end_date == basis.completed_through
    assert updated.derived_metrics.bar_revision == updated.technicals.bar_revision == basis.completed_bar_revision
    assert updated.technicals.beta is None and original.technicals.beta is not None
    assert "benchmark_pit_receipt_for_reprocessing" in updated.missing_capabilities
    assert charts.load_by_id(basis.completed_bar_revision) is not None
    assert updated.financial_periods == original.financial_periods and updated.valuation == original.valuation
    assert store.load("KR", "005930", analysis_id=updated.analysis_id) == updated
    with pytest.raises(ValueError, match="derived metrics differ"):
        replace(updated, derived_metrics=replace(updated.derived_metrics, bar_revision=raw.bar_set_id))
    with pytest.raises(ValueError, match="derived metrics differ"):
        replace(updated, derived_metrics=replace(updated.derived_metrics, drawdown=replace(
            updated.derived_metrics.drawdown, lookback_bars=len(raw.bars))))
    again = reprocess_completed_daily_analyses(tmp_path, "KR", reprocessed_at="2026-10-01T03:00:00Z")
    assert again.already_present == 1 and again.refilled == ()


def test_reprocess_preview_and_archive_failure_cannot_publish_changed_analysis(tmp_path, monkeypatch):
    raw = _long_series()
    charts = ChartSeriesStore(tmp_path)
    charts.save(raw)
    _produce(tmp_path, raw, with_chart=True)
    store = CompanyAnalysisStore(tmp_path)
    old_text = store.load_text("KR", "005930")
    preview = reprocess_completed_daily_analyses(
        tmp_path, "KR", reprocessed_at="2026-10-01T02:00:00Z", dry_run=True)
    assert preview.refilled == ("005930",) and store.load_text("KR", "005930") == old_text
    def fail(*args):
        raise RuntimeError("archive unavailable")
    monkeypatch.setattr(ChartSeriesStore, "archive_many", fail)
    with pytest.raises(RuntimeError, match="archive unavailable"):
        reprocess_completed_daily_analyses(tmp_path, "KR", reprocessed_at="2026-10-01T02:00:00Z")
    assert store.load_text("KR", "005930") == old_text


def test_reprocessing_receipt_reaches_views_and_blocks_past_candidate_consistency(tmp_path):
    from stockbot.analysis.analyze_symbol import build_full_analysis_view, build_quick_analysis_view
    from stockbot.analysis.evaluate_scenarios_jobs import build_analysis_evaluation_document
    from stockbot.analysis.nominate_candidate import (
        check_analysis_candidate_consistency,
        project_pinned_analysis,
    )

    raw = _long_series(sessions=80)
    parent = _produce(tmp_path, raw, with_chart=True, price_as_of=_PIT)
    parent_text = CompanyAnalysisStore(tmp_path).load_text("KR", "005930")
    corrected, child = with_completed_daily_basis(parent, raw, reprocessed_at="2026-07-30T00:01:00Z")
    receipt = corrected.reprocessing.to_dict()
    quick = build_quick_analysis_view(corrected).to_dict()
    full = build_full_analysis_view(corrected).to_dict()
    assert quick["reprocessing"] == full["reprocessing"] == receipt
    assert "reprocessing" not in build_quick_analysis_view(parent).to_dict()
    assert "reprocessing" not in build_full_analysis_view(parent).to_dict()
    document = build_analysis_evaluation_document(corrected,
        candidate_bar_revision=child.bar_set_id, load_bar_set=lambda _: child)
    assert document["quick"]["reprocessing"] == receipt
    frozen = project_pinned_analysis(document)
    assert frozen["quick"]["reprocessing"] == receipt
    past = check_analysis_candidate_consistency(frozen,
        candidate_bar_revision=child.bar_set_id, candidate_asof=_PIT)
    assert not past.ok and past.code == "ANALYSIS_REPROCESSED_AFTER_CANDIDATE"
    for cutoff in ("2026-07-30T00:01:00Z", "2026-07-30T00:02:00Z"):
        assert check_analysis_candidate_consistency(frozen,
            candidate_bar_revision=child.bar_set_id, candidate_asof=cutoff).ok
    document["quick"]["reprocessing"]["reprocessed_at"] = "2026-07-30T00:00:00Z"
    document["quick"]["market_snapshot"]["daily_basis"]["included_count"] = 0
    assert frozen["quick"]["reprocessing"] == receipt
    assert frozen["quick"]["market_snapshot"]["daily_basis"]["included_count"] > 0
    assert CompanyAnalysisStore(tmp_path).load_text("KR", "005930") == parent_text


def test_unknown_calendar_keeps_quote_and_parent_but_removes_bar_dependent_outputs(tmp_path):
    raw = _long_series()
    original = _produce(tmp_path, raw, with_chart=True)
    def unavailable(*args):
        raise ValueError("calendar coverage unknown")
    updated, child = with_completed_daily_basis(
        original, raw, reprocessed_at="2026-10-01T02:00:00Z",
        resolve_session=unavailable, calendar_revision="fixture:unknown")
    assert child is None and updated.technicals is None
    assert updated.market_snapshot.price == original.market_snapshot.price
    assert updated.market_snapshot.daily_basis.status == "NOT_READY"
    assert updated.derived_metrics.drawdown is None
    assert "미확인" in dict(updated.derived_metrics.blank_reasons)["drawdown"]
    with pytest.raises(ValueError, match="distinct prior analysis and clock"):
        replace(updated, reprocessing=replace(updated.reprocessing, reprocessed_at="2026-07-01T00:00:00Z"))
    with pytest.raises(ValueError, match="basis differs"):
        replace(updated, reprocessing=replace(updated.reprocessing, basis_revision="wrong"))
