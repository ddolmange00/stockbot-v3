from __future__ import annotations

import json

from stockbot.analysis.build_company_analysis import content_analysis_id
from stockbot.analysis.chart_series_store import ChartSeriesStore
from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
from stockbot.analysis.produce_company_analysis import (
    CompanyAnalysisRequest,
    SectionLoad,
    produce_company_analysis,
)
from stockbot.analysis.refill_company_technicals import (
    SKIP_CHART_AFTER_CUTOFF,
    SKIP_CHART_MISSING,
    refill_company_technicals,
)
from stockbot.shared.contracts.company_analysis import TECHNICALS_REFILL_MARK, MarketSnapshot
from stockbot.shared.contracts.instrument_evidence import EvidenceHealth, SourceEvidence
from stockbot.shared.paths import company_analysis_path
from tests.unit.test_analyze_stock_script import _long_series
from tests.unit.test_produce_company_analysis import _IdentityLoader

_PIT = "2026-07-30T00:00:00+00:00"


def _produce(observe, series, *, with_chart: bool, benchmark=None):
    """One analysis through the producer, pinned to ``series`` like the candidate path."""

    def market(request: CompanyAnalysisRequest):
        return SectionLoad(
            evidence=SourceEvidence(
                source="candidate_pinned_chart_and_mark",
                section="price_bars",
                revision="candidate_market_test",
                member_revisions=(series.bar_set_id,),
                as_of="2026-07-29T06:30:00+00:00",
                health=EvidenceHealth.STALE,
                coverage=1.0,
            ),
            payload=MarketSnapshot(
                price=series.bars[-1].close,
                price_as_of="2026-07-29T06:30:00+00:00",
                bar_revision=series.bar_set_id,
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
    series = _long_series(sessions=80)
    ChartSeriesStore(tmp_path).save(series)
    benchmark = _benchmark(series)
    expected = _produce(tmp_path / "expected", series, with_chart=True, benchmark=benchmark)
    stored = _produce(tmp_path, series, with_chart=False, benchmark=benchmark)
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
    series = _long_series()
    ChartSeriesStore(tmp_path).save(series)
    _produce(tmp_path, series, with_chart=False)
    path = company_analysis_path(tmp_path, "KR", "005930")
    before = path.read_bytes()

    result = refill_company_technicals(
        tmp_path, "KR", benchmark_for=lambda _symbol: (None, None), dry_run=True
    )

    assert result.refilled == ("005930",)
    assert path.read_bytes() == before


def test_refill_skips_with_a_reason_when_the_pinned_series_is_absent_or_after_the_cutoff(
    tmp_path,
) -> None:
    absent_dir, late_dir = tmp_path / "absent", tmp_path / "late"
    _produce(absent_dir, _long_series(), with_chart=False)  # series never saved to the store
    late = _long_series(as_of="2026-07-30T06:30:00+00:00")  # as_of after the analysis cutoff
    ChartSeriesStore(late_dir).save(late)
    _produce(late_dir, late, with_chart=False)

    for observe, reason in ((absent_dir, SKIP_CHART_MISSING), (late_dir, SKIP_CHART_AFTER_CUTOFF)):
        path = company_analysis_path(observe, "KR", "005930")
        before = path.read_bytes()
        result = refill_company_technicals(
            observe, "KR", benchmark_for=lambda _symbol: (None, None)
        )
        assert result.refilled == ()
        assert dict(result.skipped) == {reason: ("005930",)}
        assert path.read_bytes() == before
        assert json.loads(before)["technicals"] is None
