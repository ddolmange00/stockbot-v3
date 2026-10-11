from __future__ import annotations

from dataclasses import dataclass

import pytest

from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
from stockbot.analysis.produce_company_analysis import (
    CompanyAnalysisRequest,
    SectionLoad,
    SectionNoData,
    SectionUnavailable,
    produce_company_analysis,
)
from stockbot.shared.contracts.company_analysis import (
    AnalysisFact,
    CompanyIdentity,
    DisclosureFact,
    MarketSnapshot,
    NewsFact,
    ShortInterestSnapshot,
)
from stockbot.shared.contracts.instrument_evidence import EvidenceHealth, SourceEvidence
from tests.unit.test_company_analysis import _analysis, _chart_series


@dataclass
class _IdentityLoader:
    calls: int = 0

    def __call__(self, request: CompanyAnalysisRequest) -> SectionLoad[CompanyIdentity]:
        self.calls += 1
        return SectionLoad(
            evidence=SourceEvidence(
                source="dart_company",
                section="identity",
                revision="dart:company:00126380:20260730",
                as_of=request.pit_cutoff,
                health=EvidenceHealth.LIVE,
            ),
            payload=_analysis().identity,
        )


def test_producer_calls_injected_sources_once_and_persists_partial_analysis(tmp_path) -> None:
    source = _analysis()
    identity_loader = _IdentityLoader()

    def fundamentals(request: CompanyAnalysisRequest):
        return SectionLoad(
            evidence=SourceEvidence(
                source="kis_fundamentals",
                section="fundamentals",
                revision=source.financial_periods[0].source_revision,
                as_of=request.pit_cutoff,
                health=EvidenceHealth.LIVE,
                coverage=source.financial_periods[0].coverage,
            ),
            payload=source.financial_periods,
        )

    analysis = produce_company_analysis(
        CompanyAnalysisRequest(
            symbol="005930", market="KR", fallback_name="삼성전자",
            pit_cutoff="2026-07-30T00:00:00+00:00", generator_revision="git:test",
        ),
        store=CompanyAnalysisStore(tmp_path),
        identity_loader=identity_loader,
        fundamentals_loader=fundamentals,
    )

    assert identity_loader.calls == 1
    assert analysis.financial_periods == source.financial_periods
    assert analysis.evidence.section("fundamentals").health is EvidenceHealth.LIVE
    assert analysis.evidence.section("business").health is EvidenceHealth.UNSUPPORTED
    assert "business" in analysis.missing_capabilities
    assert "ownership" in analysis.missing_capabilities
    assert CompanyAnalysisStore(tmp_path).load("KR", "005930") == analysis


def test_producer_pins_live_market_snapshot_to_price_bars_evidence(tmp_path) -> None:
    source = _analysis()
    market_calls = 0

    def market(request: CompanyAnalysisRequest):
        nonlocal market_calls
        market_calls += 1
        return SectionLoad(
            evidence=SourceEvidence(
                source="kis_daily_history",
                section="price_bars",
                revision=source.market_snapshot.bar_revision,
                as_of=request.pit_cutoff,
                health=EvidenceHealth.LIVE,
            ),
            payload=source.market_snapshot,
        )

    analysis = produce_company_analysis(
        CompanyAnalysisRequest(
            symbol="005930", market="KR", fallback_name="삼성전자",
            pit_cutoff="2026-07-30T00:00:00+00:00", generator_revision="git:test",
        ),
        store=CompanyAnalysisStore(tmp_path),
        identity_loader=_IdentityLoader(),
        market_loader=market,
    )

    assert market_calls == 1
    assert analysis.market_snapshot == source.market_snapshot
    assert analysis.evidence.section("price_bars").health is EvidenceHealth.LIVE
    assert "price_bars" not in analysis.missing_capabilities
    assert CompanyAnalysisStore(tmp_path).load("KR", "005930") == analysis


def test_producer_marks_short_unsupported_without_loader(tmp_path) -> None:
    analysis = produce_company_analysis(
        CompanyAnalysisRequest(
            symbol="005930", market="KR", fallback_name="삼성전자",
            pit_cutoff="2026-07-30T00:00:00+00:00", generator_revision="git:test",
        ),
        store=CompanyAnalysisStore(tmp_path),
        identity_loader=_IdentityLoader(),
    )
    assert analysis.short_interest is None
    assert analysis.evidence.section("short").health is EvidenceHealth.UNSUPPORTED
    assert "short" in analysis.missing_capabilities


def test_producer_pins_short_interest_to_short_evidence(tmp_path) -> None:
    def short(request: CompanyAnalysisRequest):
        return SectionLoad(
            evidence=SourceEvidence(
                source="krx_short_interest", section="short",
                revision="krx_short_1", as_of=request.pit_cutoff,
                health=EvidenceHealth.STALE,  # T+6 공시지연 정상 반영
            ),
            payload=ShortInterestSnapshot(
                data_date="2026-07-24", observed_at=request.pit_cutoff,
                source_revision="krx_short_1", short_ratio_pct=4.2,
                balance_qty=2_000_000.0, rel_change_pct=-35.0, cover_signal=True,
            ),
        )

    analysis = produce_company_analysis(
        CompanyAnalysisRequest(
            symbol="005930", market="KR", fallback_name="삼성전자",
            pit_cutoff="2026-07-30T00:00:00+00:00", generator_revision="git:test",
        ),
        store=CompanyAnalysisStore(tmp_path),
        identity_loader=_IdentityLoader(),
        short_loader=short,
    )
    assert analysis.short_interest is not None
    assert analysis.short_interest.short_ratio_pct == 4.2
    assert analysis.short_interest.cover_signal is True
    assert analysis.evidence.section("short").health is EvidenceHealth.STALE
    assert CompanyAnalysisStore(tmp_path).load("KR", "005930") == analysis


def test_producer_rejects_short_revision_not_pinned(tmp_path) -> None:
    def short(request: CompanyAnalysisRequest):
        return SectionLoad(
            evidence=SourceEvidence(
                source="krx_short_interest", section="short",
                revision="krx_short_pinned", as_of=request.pit_cutoff,
                health=EvidenceHealth.LIVE,
            ),
            payload=ShortInterestSnapshot(
                data_date="2026-07-24", observed_at=request.pit_cutoff,
                source_revision="krx_short_OTHER", short_ratio_pct=4.2,  # evidence 와 불일치
            ),
        )

    with pytest.raises(ValueError, match="short revision is not pinned"):
        produce_company_analysis(
            CompanyAnalysisRequest(
                symbol="005930", market="KR", fallback_name="삼성전자",
                pit_cutoff="2026-07-30T00:00:00+00:00", generator_revision="git:test",
            ),
            store=CompanyAnalysisStore(tmp_path),
            identity_loader=_IdentityLoader(),
            short_loader=short,
        )


def test_producer_derives_and_persists_technicals_from_market_chart_series(tmp_path) -> None:
    """price_bars 섹션이 실어 온 봉 시계열로 기술지표를 파생·영속한다(UI 재계산 아님)."""
    source = _analysis()
    series = _chart_series(30)

    def market(request: CompanyAnalysisRequest):
        return SectionLoad(
            evidence=SourceEvidence(
                source="kis_daily_history",
                section="price_bars",
                revision=source.market_snapshot.bar_revision,
                member_revisions=(series.bar_set_id,),
                as_of=request.pit_cutoff,
                health=EvidenceHealth.LIVE,
            ),
            payload=source.market_snapshot,
            chart_series=series,
        )

    analysis = produce_company_analysis(
        CompanyAnalysisRequest(
            symbol="005930", market="KR", fallback_name="삼성전자",
            pit_cutoff="2026-07-30T00:00:00+00:00", generator_revision="git:test",
        ),
        store=CompanyAnalysisStore(tmp_path),
        identity_loader=_IdentityLoader(),
        market_loader=market,
    )

    assert analysis.technicals is not None
    assert analysis.technicals.bar_count == 30
    assert analysis.technicals.rsi14 == 100.0
    assert analysis.technicals.bar_revision == series.bar_set_id
    # 영속·재적재 왕복에서 지표가 무손실 보존된다.
    assert CompanyAnalysisStore(tmp_path).load("KR", "005930") == analysis


def test_producer_rejects_market_chart_series_revision_not_pinned(tmp_path) -> None:
    """봉 시계열 revision 이 price_bars evidence 로 pin 되지 않으면 store write 전에 거부한다."""
    source = _analysis()
    unpinned = _chart_series(30)  # bar_set_id 는 price_supply revision 과 같지만

    def market(request: CompanyAnalysisRequest):
        return SectionLoad(
            evidence=SourceEvidence(
                source="kis_daily_history",
                section="price_bars",
                revision="kis:other:bar",  # snapshot 도 series 도 pin 하지 못하는 revision
                as_of=request.pit_cutoff,
                health=EvidenceHealth.LIVE,
            ),
            payload=MarketSnapshot(
                price=source.market_snapshot.price,
                price_as_of=source.market_snapshot.price_as_of,
                bar_revision="kis:other:bar",
            ),
            chart_series=unpinned,
        )

    with pytest.raises(ValueError, match="chart_series revision is not pinned"):
        produce_company_analysis(
            CompanyAnalysisRequest(
                symbol="005930", market="KR", fallback_name="삼성전자",
                pit_cutoff="2026-07-30T00:00:00+00:00", generator_revision="git:test",
            ),
            store=CompanyAnalysisStore(tmp_path),
            identity_loader=_IdentityLoader(),
            market_loader=market,
        )


def test_producer_preserves_stale_payload_but_marks_capability_missing_without_score(tmp_path) -> None:
    source = _analysis()

    def stale_market(request: CompanyAnalysisRequest):
        return SectionLoad(
            evidence=SourceEvidence(
                source="candidate_pin", section="price_bars",
                revision=source.market_snapshot.bar_revision,
                as_of=request.pit_cutoff, health=EvidenceHealth.STALE,
                blank_reason="candidate mark exceeded freshness limit",
            ),
            payload=source.market_snapshot,
        )

    analysis = produce_company_analysis(
        CompanyAnalysisRequest(
            symbol="005930", market="KR", fallback_name="삼성전자",
            pit_cutoff="2026-07-30T00:00:00+00:00", generator_revision="git:test",
        ),
        store=CompanyAnalysisStore(tmp_path),
        identity_loader=_IdentityLoader(),
        market_loader=stale_market,
    )

    assert analysis.market_snapshot == source.market_snapshot
    assert analysis.evidence.section("price_bars").health is EvidenceHealth.STALE
    assert "price_bars" in analysis.missing_capabilities
    assert not hasattr(analysis, "score")


def test_producer_isolates_market_provider_failure_without_faking_price(tmp_path) -> None:
    def broken_market(_request: CompanyAnalysisRequest):
        raise RuntimeError("provider failure with credential-shaped details")

    analysis = produce_company_analysis(
        CompanyAnalysisRequest(
            symbol="005930", market="KR", fallback_name="삼성전자",
            pit_cutoff="2026-07-30T00:00:00+00:00", generator_revision="git:test",
        ),
        store=CompanyAnalysisStore(tmp_path),
        identity_loader=_IdentityLoader(),
        market_loader=broken_market,
    )

    evidence = analysis.evidence.section("price_bars")
    assert analysis.market_snapshot is None
    assert evidence.health is EvidenceHealth.BROKEN
    assert evidence.error_code == "PROVIDER_ERROR"
    assert "credential-shaped" not in str(analysis.to_dict())


def test_producer_rejects_market_snapshot_revision_mismatch_before_store_write(tmp_path) -> None:
    source = _analysis()

    def mismatched(request: CompanyAnalysisRequest):
        return SectionLoad(
            evidence=SourceEvidence(
                source="kis_daily_history", section="price_bars",
                revision="bars_different", as_of=request.pit_cutoff,
                health=EvidenceHealth.LIVE,
            ),
            payload=MarketSnapshot(
                price=source.market_snapshot.price,
                price_as_of=source.market_snapshot.price_as_of,
                bar_revision=source.market_snapshot.bar_revision,
            ),
        )

    with pytest.raises(ValueError, match="revision"):
        produce_company_analysis(
            CompanyAnalysisRequest(
                symbol="005930", market="KR", fallback_name="삼성전자",
                pit_cutoff="2026-07-30T00:00:00+00:00", generator_revision="git:test",
            ),
            store=CompanyAnalysisStore(tmp_path),
            identity_loader=_IdentityLoader(),
            market_loader=mismatched,
        )

    assert CompanyAnalysisStore(tmp_path).load("KR", "005930") is None


def test_producer_persists_business_disclosure_and_news_with_exact_source_pins(tmp_path) -> None:
    source = _analysis()

    def business(request: CompanyAnalysisRequest):
        return SectionLoad(
            evidence=SourceEvidence(
                source="dart_business_report", section="business",
                revision=source.business_facts[0].source_revision,
                as_of=request.pit_cutoff, health=EvidenceHealth.LIVE,
            ),
            payload=source.business_facts,
        )

    def disclosures(request: CompanyAnalysisRequest):
        return SectionLoad(
            evidence=SourceEvidence(
                source="dart_disclosures", section="disclosures",
                revision=source.disclosures[0].source_revision,
                as_of=request.pit_cutoff, health=EvidenceHealth.LIVE,
            ),
            payload=source.disclosures,
        )

    def news(request: CompanyAnalysisRequest):
        return SectionLoad(
            evidence=SourceEvidence(
                source="news_provider", section="news",
                revision=source.news[0].source_revision,
                as_of=request.pit_cutoff, health=EvidenceHealth.LIVE,
            ),
            payload=source.news,
        )

    analysis = produce_company_analysis(
        CompanyAnalysisRequest(
            symbol="005930", market="KR", fallback_name="삼성전자",
            pit_cutoff="2026-07-30T00:00:00+00:00", generator_revision="git:test",
        ),
        store=CompanyAnalysisStore(tmp_path),
        identity_loader=_IdentityLoader(),
        business_loader=business,
        disclosure_loader=disclosures,
        news_loader=news,
    )

    assert analysis.business_facts == source.business_facts
    assert analysis.disclosures == source.disclosures
    assert analysis.news == source.news
    assert analysis.evidence.section("business").health is EvidenceHealth.LIVE
    assert analysis.evidence.section("disclosures").health is EvidenceHealth.LIVE
    assert analysis.evidence.section("news").health is EvidenceHealth.LIVE


@pytest.mark.parametrize(
    ("loader_name", "section", "payload"),
    [
        ("business_loader", "business", (AnalysisFact("공식 사업", "wrong"),)),
        (
            "disclosure_loader", "disclosures",
            (DisclosureFact("1", "공시", "2026-07-30T00:00:00+00:00", "INFO", "wrong"),),
        ),
        (
            "news_loader", "news",
            (NewsFact("뉴스", "2026-07-30T00:00:00+00:00", "source", "https://x.test", "wrong"),),
        ),
    ],
)
def test_producer_rejects_unpinned_text_section_payloads_before_store_write(
    tmp_path, loader_name, section, payload
) -> None:
    def mismatched(request: CompanyAnalysisRequest):
        return SectionLoad(
            evidence=SourceEvidence(
                source=f"{section}_provider", section=section,
                revision="expected", as_of=request.pit_cutoff,
                health=EvidenceHealth.LIVE,
            ),
            payload=payload,
        )

    kwargs = {loader_name: mismatched}
    with pytest.raises(ValueError, match="revision"):
        produce_company_analysis(
            CompanyAnalysisRequest(
                symbol="005930", market="KR", fallback_name="삼성전자",
                pit_cutoff="2026-07-30T00:00:00+00:00", generator_revision="git:test",
            ),
            store=CompanyAnalysisStore(tmp_path),
            identity_loader=_IdentityLoader(),
            **kwargs,
        )

    assert CompanyAnalysisStore(tmp_path).load("KR", "005930") is None


def test_producer_isolates_text_section_provider_failures_without_partial_payload(tmp_path) -> None:
    def broken(_request: CompanyAnalysisRequest):
        raise RuntimeError("secret-shaped provider detail")

    analysis = produce_company_analysis(
        CompanyAnalysisRequest(
            symbol="005930", market="KR", fallback_name="삼성전자",
            pit_cutoff="2026-07-30T00:00:00+00:00", generator_revision="git:test",
        ),
        store=CompanyAnalysisStore(tmp_path),
        identity_loader=_IdentityLoader(),
        business_loader=broken,
        disclosure_loader=broken,
        news_loader=broken,
    )

    assert analysis.business_facts == ()
    assert analysis.disclosures == ()
    assert analysis.news == ()
    for section in ("business", "disclosures", "news"):
        assert analysis.evidence.section(section).health is EvidenceHealth.BROKEN
    assert "secret-shaped" not in str(analysis.to_dict())


def test_producer_distinguishes_verified_unavailable_section_from_provider_failure(tmp_path) -> None:
    def unavailable(_request: CompanyAnalysisRequest):
        raise SectionUnavailable("official API returned no annual report")

    analysis = produce_company_analysis(
        CompanyAnalysisRequest(
            symbol="005930", market="KR", fallback_name="삼성전자",
            pit_cutoff="2026-07-30T00:00:00+00:00", generator_revision="git:test",
        ),
        store=CompanyAnalysisStore(tmp_path),
        identity_loader=_IdentityLoader(),
        fundamentals_loader=unavailable,
    )

    evidence = analysis.evidence.section("fundamentals")
    assert evidence.health is EvidenceHealth.UNSUPPORTED
    assert evidence.blank_reason == "official API returned no annual report"
    assert analysis.financial_periods == ()


def test_producer_distinguishes_verified_empty_section_from_unsupported_capability(tmp_path) -> None:
    def empty(_request: CompanyAnalysisRequest):
        raise SectionNoData("official API 조회 결과 데이터 없음")

    analysis = produce_company_analysis(
        CompanyAnalysisRequest(
            symbol="005930", market="KR", fallback_name="삼성전자",
            pit_cutoff="2026-07-30T00:00:00+00:00", generator_revision="git:test",
        ),
        store=CompanyAnalysisStore(tmp_path),
        identity_loader=_IdentityLoader(),
        fundamentals_loader=empty,
    )

    evidence = analysis.evidence.section("fundamentals")
    assert evidence.health is EvidenceHealth.EMPTY
    assert evidence.blank_reason == "official API 조회 결과 데이터 없음"
    assert "fundamentals" not in analysis.missing_capabilities
    assert analysis.financial_periods == ()


def test_producer_isolates_provider_exception_as_broken_without_faking_financials(tmp_path) -> None:
    def broken_fundamentals(_request: CompanyAnalysisRequest):
        raise RuntimeError("provider parser failed with secret-like details")

    analysis = produce_company_analysis(
        CompanyAnalysisRequest(
            symbol="005930", market="KR", fallback_name="삼성전자",
            pit_cutoff="2026-07-30T00:00:00+00:00", generator_revision="git:test",
        ),
        store=CompanyAnalysisStore(tmp_path),
        identity_loader=_IdentityLoader(),
        fundamentals_loader=broken_fundamentals,
    )

    evidence = analysis.evidence.section("fundamentals")
    assert analysis.financial_periods == ()
    assert evidence.health is EvidenceHealth.BROKEN
    assert evidence.error_code == "PROVIDER_ERROR"
    # The exception class is kept (which failure it was), never its message.
    assert evidence.blank_reason == "fundamentals provider failed (RuntimeError)"
    assert "secret-like" not in str(analysis.to_dict())


def test_producer_rejects_source_payload_revision_mismatch_before_store_write(tmp_path) -> None:
    source = _analysis()

    def mismatched(_request: CompanyAnalysisRequest):
        return SectionLoad(
            evidence=SourceEvidence(
                source="kis_fundamentals", section="fundamentals",
                revision="kis:different", as_of="2026-07-30T00:00:00+00:00",
                health=EvidenceHealth.LIVE,
            ),
            payload=source.financial_periods,
        )

    try:
        produce_company_analysis(
            CompanyAnalysisRequest(
                symbol="005930", market="KR", fallback_name="삼성전자",
                pit_cutoff="2026-07-30T00:00:00+00:00", generator_revision="git:test",
            ),
            store=CompanyAnalysisStore(tmp_path),
            identity_loader=_IdentityLoader(),
            fundamentals_loader=mismatched,
        )
    except ValueError as exc:
        assert "revision" in str(exc)
    else:
        raise AssertionError("revision mismatch must fail closed")

    assert CompanyAnalysisStore(tmp_path).load("KR", "005930") is None


def test_concurrent_sections_overlap_loaders_and_store_the_same_bytes(tmp_path) -> None:
    """Loaders run at once (each waits for the others at a barrier — sequential calls would
    time out), every outcome kind keeps its meaning, and the stored file is the same bytes."""
    import threading

    source = _analysis()
    barrier = threading.Barrier(3, timeout=5)

    def market(request: CompanyAnalysisRequest):
        barrier.wait()
        return SectionLoad(
            evidence=SourceEvidence(
                source="kis_daily_history", section="price_bars",
                revision=source.market_snapshot.bar_revision, as_of=request.pit_cutoff,
                health=EvidenceHealth.LIVE,
            ),
            payload=source.market_snapshot,
        )

    def empty(_request: CompanyAnalysisRequest):
        barrier.wait()
        raise SectionNoData("official API 조회 결과 데이터 없음")

    def broken(_request: CompanyAnalysisRequest):
        barrier.wait()
        raise RuntimeError("provider detail")

    def produce(root, concurrent: bool):
        barrier.reset()
        if not concurrent:  # the sequential path must not wait at the barrier
            barrier_wait, barrier.wait = barrier.wait, (lambda: None)
        try:
            return produce_company_analysis(
                CompanyAnalysisRequest(
                    symbol="005930", market="KR", fallback_name="삼성전자",
                    pit_cutoff="2026-07-30T00:00:00+00:00", generator_revision="git:test",
                ),
                store=CompanyAnalysisStore(root),
                identity_loader=_IdentityLoader(),
                market_loader=market,
                fundamentals_loader=empty,
                news_loader=broken,
                concurrent_sections=concurrent,
            )
        finally:
            if not concurrent:
                barrier.wait = barrier_wait

    from stockbot.analysis.produce_company_analysis import SECTION_TIMINGS

    sequential = produce(tmp_path / "sequential", False)
    timings: dict[str, float] = {}
    token = SECTION_TIMINGS.set(timings)
    try:
        concurrent = produce(tmp_path / "concurrent", True)
    finally:
        SECTION_TIMINGS.reset(token)
    # A caller that asks gets every concurrent loader's wall time, failures included.
    assert set(timings) == {"identity", "price_bars", "fundamentals", "news"}
    assert all(seconds >= 0 for seconds in timings.values())

    assert concurrent.evidence.section("fundamentals").health is EvidenceHealth.EMPTY
    assert concurrent.evidence.section("news").health is EvidenceHealth.BROKEN
    assert concurrent.market_snapshot == source.market_snapshot
    stored = [
        CompanyAnalysisStore(tmp_path / name).load_text("KR", "005930")
        for name in ("sequential", "concurrent")
    ]
    assert stored[0] is not None
    assert stored[0] == stored[1]
    assert sequential == concurrent
