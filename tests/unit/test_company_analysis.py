from __future__ import annotations

import json
from dataclasses import replace
from pathlib import Path

import pytest

from stockbot.shared.contracts.company_analysis import (
    AnalysisFact,
    CompanyAnalysis,
    CompanyAnalysisContractError,
    CompanyIdentity,
    ConsensusOpinion,
    ConsensusSnapshot,
    CreditBalanceRow,
    CreditBalanceSeries,
    DerivedMetrics,
    DilutionEvent,
    DisclosureFact,
    DrawdownFromHigh,
    FilingDigest,
    FilingFinding,
    FinancialPeriod,
    GovernanceEvents,
    InsiderTrade,
    InvestorFlowRow,
    InvestorFlowSeries,
    LoanBalanceRow,
    MarketCapStanding,
    MarketSnapshot,
    NewsFact,
    PiotroskiSnapshot,
    PreferredSpread,
    RecommendationTrend,
    ShortFlowSeries,
    ShortSaleRow,
    StatementScope,
    TechnicalSnapshot,
    ValuationSnapshot,
    build_consensus_snapshot,
    compute_valuation,
    parse_company_analysis,
    summarize_consensus_targets,
)
from stockbot.shared.contracts.daily_analysis_basis import DailyAnalysisBasis
from stockbot.shared.contracts.instrument_evidence import (
    EvidenceHealth,
    InstrumentEvidence,
    SourceEvidence,
)


def _evidence() -> InstrumentEvidence:
    return InstrumentEvidence(
        evidence_set_id="ev-005930-20260730",
        symbol="005930",
        market="KR",
        pit_cutoff="2026-07-30T00:00:00+00:00",
        sections=(
            SourceEvidence(
                section="fundamentals",
                source="kis_fundamentals",
                revision="kis:005930:202512",
                as_of="2026-03-31T00:00:00+00:00",
                health=EvidenceHealth.LIVE,
                coverage=1.0,
            ),
            SourceEvidence(
                section="business",
                source="dart_business_report",
                revision="dart:rcept:20260331000123",
                as_of="2026-03-31T00:00:00+00:00",
                health=EvidenceHealth.LIVE,
            ),
            SourceEvidence(
                section="disclosures",
                source="dart_disclosures",
                revision="dart:disclosures:20260730",
                as_of="2026-07-30T00:00:00+00:00",
                health=EvidenceHealth.LIVE,
            ),
            SourceEvidence(
                section="price_supply",
                source="krx_daily",
                revision="krx:005930:2026-07-29",
                as_of="2026-07-30T00:00:00+00:00",
                health=EvidenceHealth.LIVE,
            ),
            SourceEvidence(
                section="news",
                source="news_provider",
                revision="news:005930:20260730",
                as_of="2026-07-30T00:00:00+00:00",
                health=EvidenceHealth.LIVE,
            ),
            SourceEvidence(
                section="ownership",
                source="ownership_provider",
                revision=None,
                as_of=None,
                health=EvidenceHealth.UNSUPPORTED,
                blank_reason="ownership provider not loaded",
            ),
        ),
    )


def _analysis() -> CompanyAnalysis:
    return CompanyAnalysis(
        analysis_id="analysis-005930-1",
        revision="company_analysis.v1:git:test",
        pit_cutoff="2026-07-30T00:00:00+00:00",
        evidence=_evidence(),
        identity=CompanyIdentity(
            symbol="005930",
            market="KR",
            name="삼성전자",
            corp_code="00126380",
            sector="전기전자",
            industry="반도체 제조업",
            market_cap_krw=400_000_000_000_000.0,
        ),
        business_facts=(
            AnalysisFact(
                text="반도체 및 전자제품 사업을 영위한다.",
                source_revision="dart:rcept:20260331000123",
            ),
        ),
        financial_periods=(
            FinancialPeriod(
                period="2025FY",
                period_type="ANNUAL",
                fiscal_year=2025,
                fiscal_quarter=None,
                statement_scope=StatementScope.CONSOLIDATED,
                currency="KRW",
                unit=1_000_000,
                revenue=300_000_000.0,
                operating_profit=30_000_000.0,
                net_income=25_000_000.0,
                total_assets=500_000_000.0,
                total_liabilities=120_000_000.0,
                total_equity=380_000_000.0,
                operating_cash_flow=45_000_000.0,
                free_cash_flow=31_000_000.0,
                eps=5500.0,
                roa_pct=5.2,
                debt_ratio_pct=31.6,
                current_ratio_pct=180.0,
                gross_margin_pct=38.0,
                source_revision="kis:005930:202512",
                coverage=0.75,
                proxy_fields=(),
            ),
        ),
        disclosures=(
            DisclosureFact(
                receipt_no="20260730000123",
                title="단일판매ㆍ공급계약체결",
                filed_at="2026-07-30T00:00:00+00:00",
                risk_level="INFO",
                source_revision="dart:disclosures:20260730",
            ),
        ),
        market_snapshot=MarketSnapshot(
            price=70100.0,
            price_as_of="2026-07-30T00:00:00+00:00",
            bar_revision="krx:005930:2026-07-29",
            foreign_net_buy_krw=None,
            institution_net_buy_krw=None,
        ),
        news=(
            NewsFact(
                title="삼성전자 실적 발표",
                published_at="2026-07-29T23:00:00+00:00",
                source="연합뉴스",
                url="https://example.com/news/1",
                source_revision="news:005930:20260730",
            ),
        ),
        missing_capabilities=("verified_business_detail",),
    )


def test_company_analysis_round_trip_preserves_one_evidence_identity() -> None:
    analysis = _analysis()

    parsed = parse_company_analysis(json.loads(json.dumps(analysis.to_dict())))

    assert parsed == analysis
    assert parsed.evidence.evidence_set_id == "ev-005930-20260730"
    assert parsed.financial_periods[0].statement_scope is StatementScope.CONSOLIDATED
    assert parsed.evidence.section("ownership").health is EvidenceHealth.UNSUPPORTED


def test_company_identity_round_trip_preserves_official_profile_fields() -> None:
    identity = CompanyIdentity(
        symbol="005930",
        market="KR",
        name="삼성전자",
        corp_code="00126380",
        industry_code="264",
        ceo_name="대표자",
        corp_class="Y",
        address="경기도 수원시",
        established_date="1969-01-13",
        fiscal_month=12,
        homepage_url="https://www.samsung.com",
        ir_url="https://www.samsung.com/sec/ir",
    )

    assert CompanyIdentity.from_dict(identity.to_dict()) == identity


def test_company_identity_rejects_invalid_official_profile_fields() -> None:
    with pytest.raises(CompanyAnalysisContractError, match="established_date"):
        CompanyIdentity(
            symbol="005930", market="KR", name="삼성전자",
            established_date="19690113",
        )
    with pytest.raises(CompanyAnalysisContractError, match="fiscal_month"):
        CompanyIdentity(
            symbol="005930", market="KR", name="삼성전자", fiscal_month=13,
        )
    with pytest.raises(CompanyAnalysisContractError, match="homepage_url"):
        CompanyIdentity(
            symbol="005930", market="KR", name="삼성전자", homepage_url="javascript:x",
        )


def test_company_analysis_never_contains_trading_scenario_coordinates() -> None:
    payload = _analysis().to_dict()

    serialized = json.dumps(payload, ensure_ascii=False)

    assert "scenario_id" not in serialized
    assert "entry_price" not in serialized
    assert "target_price" not in serialized
    assert "stop_price" not in serialized


def test_company_analysis_rejects_identity_or_pit_mismatch() -> None:
    analysis = _analysis()

    with pytest.raises(CompanyAnalysisContractError):
        replace(analysis, identity=replace(analysis.identity, symbol="000660"))

    with pytest.raises(CompanyAnalysisContractError):
        replace(analysis, pit_cutoff="2026-07-31T00:00:00+00:00")


def test_company_analysis_rejects_payload_revision_not_pinned_by_evidence() -> None:
    analysis = _analysis()

    with pytest.raises(CompanyAnalysisContractError):
        replace(
            analysis,
            news=(replace(analysis.news[0], source_revision="news:unknown"),),
        )


@pytest.mark.parametrize(
    ("field", "value"),
    (
        ("currency", ""),
        ("unit", 0),
        ("period_type", "MONTHLY"),
        ("fiscal_quarter", 5),
    ),
)
def test_financial_period_rejects_ambiguous_units_and_periods(field: str, value: object) -> None:
    financial = _analysis().financial_periods[0]

    with pytest.raises(CompanyAnalysisContractError):
        replace(financial, **{field: value})


def test_financial_period_requires_explicit_coverage_and_unique_proxy_fields() -> None:
    financial = _analysis().financial_periods[0]

    with pytest.raises(CompanyAnalysisContractError, match="coverage"):
        replace(financial, coverage=1.01)
    with pytest.raises(CompanyAnalysisContractError, match="proxy_fields"):
        replace(financial, proxy_fields=("operating_cash_flow", "operating_cash_flow"))


def test_company_analysis_accepts_multiple_periods_only_when_manifest_pins_members() -> None:
    analysis = _analysis()
    first = analysis.financial_periods[0]
    second = replace(
        first,
        period="2024FY",
        fiscal_year=2024,
        source_revision="kis:005930:202412",
    )
    sections = tuple(
        replace(
            item,
            revision="kis:005930:manifest",
            member_revisions=(first.source_revision, second.source_revision),
        ) if item.section == "fundamentals" else item
        for item in analysis.evidence.sections
    )

    result = replace(
        analysis,
        evidence=replace(analysis.evidence, sections=sections),
        financial_periods=(first, second),
    )

    assert [item.period for item in result.financial_periods] == ["2025FY", "2024FY"]


# ── 파생 밸류에이션 저장(자동매매 참조 정본 — UI 재계산 아님) ────────────────────
def _completed(
    market: MarketSnapshot, close: float | None = None, market_code: str = "KR",
) -> MarketSnapshot:
    """``market`` with its completed daily series — the price every multiple divides (G4)."""
    basis = DailyAnalysisBasis(
        market=market_code, cutoff=market.price_as_of, source_bar_revision=market.bar_revision,
        completed_bar_revision=market.bar_revision, calendar_revision="calendar:test",
        calendar_source="test", completed_through="2026-07-29",
        completed_at="2026-07-29T06:30:00+00:00", included_count=1, exclusions=(),
        status="READY",
    )
    return replace(
        market, daily_basis=basis,
        completed_close=market.price if close is None else close,
    )


def _pinning(evidence: InstrumentEvidence, market: MarketSnapshot) -> InstrumentEvidence:
    """``evidence`` whose price section pins ``market``'s daily basis."""
    basis = market.daily_basis
    assert basis is not None
    sections = tuple(
        replace(item, member_revisions=(
            *item.member_revisions, basis.calendar_revision, basis.revision,
        )) if item.section == "price_supply" else item
        for item in evidence.sections
    )
    return replace(evidence, sections=sections)


def test_compute_valuation_derives_per_and_leaves_pbr_missing() -> None:
    from stockbot.shared.contracts.company_analysis import compute_valuation

    analysis = _analysis()
    val = compute_valuation(_completed(analysis.market_snapshot), analysis.financial_periods)
    assert val is not None
    assert round(val.per, 4) == round(70100.0 / 5500.0, 4)  # PER = 완료 종가 / 최근 연간 EPS
    assert val.eps == 5500.0
    assert val.pbr is None and val.bps is None  # 상장주식수 미배선 — 지어내지 않고 None
    # 빈 지표마다 기준의 원인이 그대로 실린다(데스크가 다시 추리하지 않음).
    gaps = {metric: code for metric, code, _detail in val.basis_gaps}
    assert gaps == {"pbr": "SHARES_MISSING", "bps": "SHARES_MISSING"}
    assert val.price_revision == "krx:005930:2026-07-29"  # 완료 일봉 시계열 provenance
    assert val.as_of == "2026-07-29T06:30:00+00:00"       # 그 종가가 확정된 시각
    assert val.fundamentals_revision == "kis:005930:202512"


def test_compute_valuation_none_when_no_price_or_financials() -> None:
    from stockbot.shared.contracts.company_analysis import compute_valuation

    analysis = _analysis()
    assert compute_valuation(None, analysis.financial_periods) is None
    assert compute_valuation(_completed(analysis.market_snapshot), ()) is None
    # 장중 가격만 있고 완료 일봉 종가가 없으면 배수를 내지 않는다(G4 — 장중 체결가로 나누지 않음).
    assert compute_valuation(analysis.market_snapshot, analysis.financial_periods) is None


def test_compute_valuation_uses_latest_annual_eps_even_when_quarterly_present() -> None:
    """분기(YTD EPS)가 섞여도 PER 은 최신 연간 EPS 로만 계산한다(순서 의존·왜곡 제거)."""
    from stockbot.shared.contracts.company_analysis import compute_valuation

    base = _analysis()
    annual = base.financial_periods[0]  # 2025FY, eps=5500, source_revision pinned
    quarterly = replace(
        annual, period="2025 3Q누적", period_type="QUARTERLY", fiscal_quarter=3,
        eps=1800.0,  # 분기 누적 EPS — 이걸 쓰면 PER 이 왜곡됨
    )
    # 분기를 먼저 둬도(순서 무관) 연간 EPS 로 계산.
    val = compute_valuation(_completed(base.market_snapshot), (quarterly, annual))
    assert val is not None
    assert val.eps == 5500.0
    assert round(val.per, 4) == round(70100.0 / 5500.0, 4)


def test_compute_valuation_none_when_only_quarterly_periods() -> None:
    """연간이 없고 분기만 있으면 PER 을 내지 않는다(YTD EPS 로 지어내지 않음)."""
    from stockbot.shared.contracts.company_analysis import compute_valuation

    base = _analysis()
    quarterly = replace(
        base.financial_periods[0], period="2025 3Q누적",
        period_type="QUARTERLY", fiscal_quarter=3,
    )
    assert compute_valuation(_completed(base.market_snapshot), (quarterly,)) is None


def test_valuation_persists_through_round_trip() -> None:
    from stockbot.shared.contracts.company_analysis import (
        compute_valuation,
        parse_company_analysis,
    )

    base = _analysis()
    val = compute_valuation(_completed(base.market_snapshot), base.financial_periods)
    restored = parse_company_analysis(replace(base, valuation=val).to_dict())
    assert restored.valuation is not None
    assert restored.valuation.per == val.per and restored.valuation.eps == 5500.0


def test_valuation_rejects_price_revision_not_pinned_by_evidence() -> None:
    from stockbot.shared.contracts.company_analysis import ValuationSnapshot

    base = _analysis()
    bogus = ValuationSnapshot(
        as_of="2026-07-30T00:00:00+00:00", price=70100.0,
        price_revision="unpinned:bar", fundamentals_revision="kis:005930:202512",
        eps=5500.0, per=12.7,
    )
    with pytest.raises(CompanyAnalysisContractError):
        replace(base, valuation=bogus)


def test_build_company_analysis_computes_and_stores_valuation() -> None:
    """producer 조립 지점이 밸류에이션을 계산·영속하고 PBR 부재를 정직 표기한다(§3-O 저장)."""
    from stockbot.analysis.build_company_analysis import build_company_analysis

    base = _analysis()
    market = _completed(base.market_snapshot)
    built = build_company_analysis(
        revision=base.revision, evidence=_pinning(base.evidence, market), identity=base.identity,
        business_facts=base.business_facts, financial_periods=base.financial_periods,
        disclosures=base.disclosures, market_snapshot=market, news=base.news,
    )
    assert built.valuation is not None
    assert round(built.valuation.per, 4) == round(70100.0 / 5500.0, 4)
    assert "valuation_shares_outstanding" in built.missing_capabilities


def _analysis_with_derived() -> CompanyAnalysis:
    """technicals + short_interest 가 실제로 채워진 분석 fixture (projection view 통과 검증용).

    base evidence 의 price_supply 가 technicals 를, 추가한 "short" 섹션이 short_interest 를 pin 한다.
    """
    from stockbot.shared.contracts.company_analysis import (
        ShortInterestSnapshot,
        compute_technicals,
    )

    base = _analysis()
    tech = compute_technicals(_chart_series(30), base.market_snapshot)
    short_rev = "krx_short_fixture"
    short_section = SourceEvidence(
        section="short", source="krx_short_interest", revision=short_rev,
        as_of="2026-07-30T00:00:00+00:00", health=EvidenceHealth.STALE,
    )
    evidence = replace(base.evidence, sections=(*base.evidence.sections, short_section))
    short = ShortInterestSnapshot(
        data_date="2026-07-24", observed_at="2026-07-30T00:00:00+00:00",
        source_revision=short_rev, short_ratio_pct=4.2, balance_qty=2_000_000.0,
        rel_change_pct=-35.0, cover_signal=True,
    )
    return replace(base, evidence=evidence, technicals=tech, short_interest=short)


def test_short_interest_snapshot_round_trip_and_rejects_negative_ratio() -> None:
    from stockbot.shared.contracts.company_analysis import ShortInterestSnapshot

    snap = ShortInterestSnapshot(
        data_date="2026-07-24", observed_at="2026-07-30T00:00:00+00:00",
        source_revision="krx_short_abc", short_ratio_pct=3.5, balance_qty=1_000_000.0,
        rel_change_pct=-32.0, cover_signal=True, surge_risk=False,
        ratio_denominator_qty=28_000_000.0,
        ratio_denominator_date="2026-06-30",
        ratio_denominator_basis="SEC_DILUTED_WAVG",
        change_basis="PREVIOUS_SEMIMONTHLY_SETTLEMENT",
    )
    assert ShortInterestSnapshot.from_dict(snap.to_dict()) == snap
    with pytest.raises(CompanyAnalysisContractError):
        ShortInterestSnapshot(
            data_date="2026-07-24", observed_at="2026-07-30T00:00:00+00:00",
            source_revision="x", short_ratio_pct=-1.0,  # 음수 잔고 비중은 불가
        )


def test_short_interest_rejects_revision_not_pinned_by_evidence() -> None:
    from stockbot.shared.contracts.company_analysis import ShortInterestSnapshot

    base = _analysis()  # evidence 에 "short" 섹션이 없다
    bogus = ShortInterestSnapshot(
        data_date="2026-07-24", observed_at="2026-07-30T00:00:00+00:00",
        source_revision="unpinned:short", short_ratio_pct=3.5,
    )
    with pytest.raises(CompanyAnalysisContractError):
        replace(base, short_interest=bogus)


def _chart_series(bar_count: int = 30):
    """price_supply revision 에 pin 되는 ChartSeries (technicals provenance 가 통과하도록)."""
    from datetime import datetime, timedelta

    from stockbot.shared.contracts.chart_series import ChartBar, ChartSeries

    base = datetime(2026, 6, 1)
    bars = []
    for offset in range(bar_count):
        close = 100.0 + offset  # strictly rising -> RSI 100, price above every MA
        bars.append(
            ChartBar(
                date=(base + timedelta(days=offset)).strftime("%Y-%m-%d"),
                open=close - 1.0, high=close + 1.0, low=close - 2.0, close=close,
                volume=1000.0 + offset,
            )
        )
    return ChartSeries(
        bar_set_id="krx:005930:2026-07-29",  # == price_supply section revision in _evidence()
        symbol="005930", market="KR", interval="1d", adjusted=False,
        timezone="Asia/Seoul", session="KRX_AS_OF", source="test_daily",
        as_of="2026-07-30T00:00:00+00:00", gap_count=None, bars=tuple(bars),
    )


def test_compute_technicals_derives_indicators_and_leaves_long_windows_none() -> None:
    from stockbot.shared.contracts.company_analysis import compute_technicals

    base = _analysis()
    series = _chart_series(30)
    tech = compute_technicals(series, base.market_snapshot)
    assert tech is not None
    assert tech.bar_count == 30
    assert tech.bar_revision == "krx:005930:2026-07-29"  # 입력 provenance 보존
    assert tech.atr14 is not None and tech.rsi14 == 100.0  # unbroken up-run -> RSI 100
    assert tech.sma5 is not None and tech.sma20 is not None
    # 봉 부족 지표는 지어내지 않고 None (원칙 A/D)
    assert tech.sma60 is None and tech.sma120 is None and tech.sma240 is None
    assert tech.high_252 is None and tech.low_252 is None
    assert tech.bb_lower <= tech.bb_mid <= tech.bb_upper


def test_compute_technicals_none_when_no_series_or_market() -> None:
    from stockbot.shared.contracts.company_analysis import compute_technicals

    base = _analysis()
    assert compute_technicals(None, base.market_snapshot) is None
    assert compute_technicals(_chart_series(30), None) is None


def test_technicals_persists_through_round_trip() -> None:
    from stockbot.shared.contracts.company_analysis import compute_technicals

    base = _analysis()
    tech = compute_technicals(_chart_series(30), base.market_snapshot)
    restored = parse_company_analysis(replace(base, technicals=tech).to_dict())
    assert restored.technicals is not None
    assert restored.technicals.rsi14 == tech.rsi14
    assert restored.technicals.sma20 == tech.sma20
    assert restored.technicals.bar_count == 30


def test_technicals_rejects_bar_revision_not_pinned_by_evidence() -> None:
    from stockbot.shared.contracts.company_analysis import TechnicalSnapshot

    base = _analysis()
    bogus = TechnicalSnapshot(
        as_of="2026-07-30T00:00:00+00:00", price=70100.0,
        bar_revision="unpinned:bar", bar_count=30, atr14=1.0, rsi14=55.0,
    )
    with pytest.raises(CompanyAnalysisContractError):
        replace(base, technicals=bogus)


def test_build_company_analysis_computes_and_stores_technicals() -> None:
    """producer 조립 지점이 봉 시계열에서 기술지표를 계산·영속한다(정본 SSOT, UI 재계산 아님)."""
    from stockbot.analysis.build_company_analysis import build_company_analysis

    base = _analysis()
    built = build_company_analysis(
        revision=base.revision, evidence=base.evidence, identity=base.identity,
        business_facts=base.business_facts, financial_periods=base.financial_periods,
        disclosures=base.disclosures, market_snapshot=base.market_snapshot, news=base.news,
        chart_series=_chart_series(30),
    )
    assert built.technicals is not None
    assert built.technicals.rsi14 == 100.0
    assert built.technicals.bar_revision == "krx:005930:2026-07-29"


def test_build_company_analysis_technicals_none_without_chart_series() -> None:
    from stockbot.analysis.build_company_analysis import build_company_analysis

    base = _analysis()
    built = build_company_analysis(
        revision=base.revision, evidence=base.evidence, identity=base.identity,
        market_snapshot=base.market_snapshot,
    )
    assert built.technicals is None  # 봉 없으면 지어내지 않는다


def test_compute_technicals_fills_long_windows_when_enough_bars() -> None:
    """봉이 충분하면(≥252) sma240·52주 고저가 실제 값을 낸다 — 능력이 배선돼 있음을 증명한다.

    라이브 KR fetch(180일≈120봉)로는 이 윈도우가 채워지지 않는 것은 별개의 데이터-공급 이슈(owner
    probe)다. 이 테스트는 compute_technicals 자체가 봉만 충분하면 올바로 산출함을 못박는다(F3 회귀 잠금).
    """
    from stockbot.shared.contracts.company_analysis import compute_technicals

    base = _analysis()
    tech = compute_technicals(_chart_series(260), base.market_snapshot)
    assert tech is not None
    assert tech.bar_count == 260
    assert tech.sma240 is not None and tech.sma120 is not None
    assert tech.high_252 is not None and tech.low_252 is not None
    assert tech.low_252 <= tech.high_252


def _volatile_chart_series():
    """bb_lower 가 0 이하로 내려가는 고변동 20봉(급등주) — bar_set_id 는 price_supply 에 pin."""
    from datetime import datetime, timedelta

    from stockbot.shared.contracts.chart_series import ChartBar, ChartSeries

    base = datetime(2026, 6, 1)
    closes = [100.0] * 10 + [1000.0] * 10  # 급등: 20봉 std 가 커 lower = mid - 2std < 0
    bars = [
        ChartBar(
            date=(base + timedelta(days=i)).strftime("%Y-%m-%d"),
            open=c, high=c + 1.0, low=c - 2.0, close=c, volume=1000.0 + i,
        )
        for i, c in enumerate(closes)
    ]
    return ChartSeries(
        bar_set_id="krx:005930:2026-07-29", symbol="005930", market="KR", interval="1d",
        adjusted=False, timezone="Asia/Seoul", session="KRX_AS_OF", source="test_daily",
        as_of="2026-07-30T00:00:00+00:00", gap_count=None, bars=tuple(bars),
    )


def test_technicals_accepts_non_positive_bollinger_lower_without_crashing_pipeline() -> None:
    """고변동 종목에서 bb_lower≤0 은 정상 산출 — 계약이 던지지 않고 build 파이프라인이 통과한다(F1)."""
    from stockbot.analysis.build_company_analysis import build_company_analysis
    from stockbot.shared.contracts.company_analysis import compute_technicals

    base = _analysis()
    series = _volatile_chart_series()
    tech = compute_technicals(series, base.market_snapshot)
    assert tech is not None
    assert tech.bb_lower is not None and tech.bb_lower <= 0.0  # 밴드 하단이 음수여도 유효
    assert tech.bb_lower <= tech.bb_mid <= tech.bb_upper
    # 계약이 이를 거부하지 않아 CompanyAnalysis 생산 전체가 abort 되지 않는다.
    built = build_company_analysis(
        revision=base.revision, evidence=base.evidence, identity=base.identity,
        market_snapshot=base.market_snapshot, chart_series=series,
    )
    assert built.technicals is not None and built.technicals.bb_lower <= 0.0


def _level_chart_series():
    """레벨 블록용 92봉 — 위쪽 대량 매물 congestion → 하락 → 저점 반등(스윙 확정) 구조.

    현재가 100 기준: 118~123 구간에 전체 거래량의 대부분이 쌓여 overhead supply zone 이 생기고,
    확정 스윙은 고점 1개(위)·저점 1개(아래)가 남는다. 마지막 봉 날짜 = as_of 세션(2026-07-30)이라
    prior_high/low 가 당일 봉을 건너뛰고 직전 거래일(2026-07-29)을 가리키는지도 검증할 수 있다.
    """
    from datetime import datetime, timedelta

    from stockbot.shared.contracts.chart_series import ChartBar, ChartSeries

    closes = (
        [120.0, 122.0, 118.0, 121.0] * 10          # 40봉 상단 congestion(대량 거래)
        + [120.0 - i * 0.5 for i in range(40)]      # 40봉 하락 120 -> 100.5
        + [100.0] * 5                              # 5봉 횡보
        + [98.0, 96.0, 94.0, 92.0]                 # 4봉 저점 형성
        + [95.0, 98.0, 100.0]                      # 3봉 반등 -> swing low 확정
    )
    last = datetime(2026, 7, 30)  # as_of(2026-07-30T00:00:00+00:00) 의 Asia/Seoul 세션 날짜
    bars = tuple(
        ChartBar(
            date=(last - timedelta(days=len(closes) - 1 - i)).strftime("%Y-%m-%d"),
            open=close, high=close + 1.0, low=close - 1.0, close=close,
            volume=10_000.0 if i < 40 else 1_000.0,
        )
        for i, close in enumerate(closes)
    )
    return ChartSeries(
        bar_set_id="krx:005930:2026-07-29", symbol="005930", market="KR", interval="1d",
        adjusted=False, timezone="Asia/Seoul", session="KRX_AS_OF", source="test_daily",
        as_of="2026-07-30T00:00:00+00:00", gap_count=None, bars=bars,
    )


def _analysis_at_price(price: float) -> CompanyAnalysis:
    """같은 evidence(bar_revision pin)를 유지한 채 현재가만 바꾼 분석 fixture."""
    base = _analysis()
    return replace(base, market_snapshot=replace(base.market_snapshot, price=price))


def test_build_company_analysis_attaches_supply_value_area_and_swing_levels() -> None:
    """봉이 충분하면 임의 검색 종목의 분석도 매물대·Value Area·전일 고저·스윙 S/R 을 갖는다.

    스캔 후보 경로와 **같은 producer**(trade/levels/producers)가 산출하므로 값의 이원화가 없다.
    """
    from stockbot.analysis.build_company_analysis import build_company_analysis

    base = _analysis_at_price(100.0)
    series = _level_chart_series()
    built = build_company_analysis(
        revision=base.revision, evidence=base.evidence, identity=base.identity,
        market_snapshot=base.market_snapshot, chart_series=series,
    )
    tech = built.technicals
    assert tech is not None and tech.bar_count == 92

    # 매물대: 현재가 위 congestion 이 zone 으로 잡히고 버킷 라벨이 붙는다.
    assert tech.supply_bucket == "LIGHT"  # 두껍지만 현재가에서 1 ATR 보다 멀다
    assert tech.supply_zone_lo is not None and tech.supply_zone_lo >= tech.price
    assert tech.supply_zone_hi > tech.supply_zone_lo
    assert 0.0 < tech.supply_zone_strength <= 1.0
    assert 117.0 <= tech.supply_zone_lo <= 122.0

    # Value Area: 거래량 대부분이 몰린 congestion 대역에 형성된다.
    assert tech.vp_val <= tech.vp_poc <= tech.vp_vah
    assert 115.0 <= tech.vp_poc <= 124.0

    # 전일 고저: 마지막 봉(as_of 세션 = 2026-07-30)이 아니라 직전 거래일(2026-07-29) 봉.
    assert series.bars[-1].date == "2026-07-30" and series.bars[-2].date == "2026-07-29"
    assert tech.prior_high == series.bars[-2].high
    assert tech.prior_low == series.bars[-2].low
    assert tech.prior_high != series.bars[-1].high

    # 스윙 S/R: 확정 피벗만(진행 중 leg 제외) — 아래 최근접 저점 / 위 최근접 고점.
    assert tech.swing_support == 91.0
    assert tech.swing_resistance == 123.0
    assert tech.swing_support < tech.price < tech.swing_resistance


def test_price_levels_stay_none_when_bars_are_insufficient() -> None:
    """봉 부족(<min_bars)이면 매물대·Value Area 를 지어내지 않는다 — 스윙도 확정 피벗이 없으면 None."""
    from stockbot.analysis.build_company_analysis import build_company_analysis

    base = _analysis()
    series = _chart_series(30)  # OverheadSupplyParams.min_bars = 60 미달
    built = build_company_analysis(
        revision=base.revision, evidence=base.evidence, identity=base.identity,
        market_snapshot=base.market_snapshot, chart_series=series,
    )
    tech = built.technicals
    assert tech is not None and tech.bar_count == 30
    assert tech.supply_bucket is None
    assert tech.supply_zone_lo is None and tech.supply_zone_hi is None
    assert tech.supply_zone_strength is None
    assert tech.vp_poc is None and tech.vp_vah is None and tech.vp_val is None
    # 스윙은 별개 producer 라 VAP 표본 부족과 무관하게 확정 피벗만 방출한다. 단조 상승 30봉에서는
    # 첫 저점만 확정되고(위쪽 확정 고점은 진행 중 leg 라 방출 금지) 저항은 None 으로 남는다.
    assert tech.swing_support == series.bars[0].low
    assert tech.swing_resistance is None
    # 전일 고저는 별개 축 — as_of 이전 마지막 저장봉이 있으면 그 봉을 정직하게 쓴다.
    assert tech.prior_high == series.bars[-1].high
    assert tech.prior_low == series.bars[-1].low


def test_prior_day_levels_use_the_market_session_date_not_the_utc_stamp() -> None:
    """as_of 는 운영 경로에서 UTC(scripts/analyze_stock.py 의 pit_cutoff)로 들어온다.

    KST 08:30(=전일 23:30 UTC) 조회에서 UTC 날짜를 그대로 세션 날짜로 쓰면 직전 거래일이 하루 더
    과거로 밀린다. 시계열이 선언한 타임존(Asia/Seoul)으로 환산해야 마지막 거래일을 가리킨다.
    """
    from stockbot.analysis.build_company_analysis import attach_price_levels
    from stockbot.shared.contracts.company_analysis import compute_technicals

    base = _analysis_at_price(100.0)
    series = _level_chart_series()
    # 장 시작 전: 오늘(2026-07-30) 봉은 아직 없고 마지막 저장봉이 직전 거래일(2026-07-29)이다.
    premarket = replace(
        series, bars=series.bars[:-1], as_of="2026-07-29T23:30:00+00:00",
    )
    assert premarket.bars[-1].date == "2026-07-29"
    tech = attach_price_levels(
        compute_technicals(premarket, base.market_snapshot), premarket
    )
    assert tech is not None
    assert tech.prior_high == premarket.bars[-1].high
    assert tech.prior_low == premarket.bars[-1].low
    assert tech.prior_high != premarket.bars[-2].high  # 하루 더 과거로 밀리지 않는다


def test_price_levels_absent_when_atr_unavailable() -> None:
    """atr14 가 없으면(봉 부족) VAP 기반 레벨은 계산 자체가 불가 — None 유지."""
    from stockbot.analysis.build_company_analysis import attach_price_levels
    from stockbot.shared.contracts.company_analysis import compute_technicals

    base = _analysis()
    series = _chart_series(5)  # wilder_atr(14) 산출 불가
    tech = attach_price_levels(compute_technicals(series, base.market_snapshot), series)
    assert tech is not None and tech.atr14 is None
    assert tech.supply_bucket is None and tech.vp_poc is None
    assert attach_price_levels(None, series) is None


def test_price_levels_survive_round_trip_and_old_snapshots_still_parse() -> None:
    """신규 레벨 필드는 저장·재파싱을 통과하고, 그 키가 없는 구 저장본도 그대로 읽힌다(하위호환)."""
    from stockbot.analysis.build_company_analysis import build_company_analysis

    base = _analysis_at_price(100.0)
    built = build_company_analysis(
        revision=base.revision, evidence=base.evidence, identity=base.identity,
        market_snapshot=base.market_snapshot, chart_series=_level_chart_series(),
    )
    payload = json.loads(json.dumps(built.to_dict()))
    restored = parse_company_analysis(payload)
    assert restored.technicals == built.technicals

    legacy = json.loads(json.dumps(payload))
    for field_name in (
        "prior_high", "prior_low", "supply_bucket", "supply_zone_lo", "supply_zone_hi",
        "supply_zone_strength", "vp_poc", "vp_vah", "vp_val",
        "swing_support", "swing_resistance",
    ):
        del legacy["technicals"][field_name]
    old = parse_company_analysis(legacy)
    assert old.technicals is not None
    assert old.technicals.rsi14 == built.technicals.rsi14  # 기존 지표는 그대로
    assert old.technicals.bar_count == built.technicals.bar_count
    assert old.technicals.supply_bucket is None
    assert old.technicals.prior_high is None and old.technicals.swing_support is None
    assert old.technicals.vp_poc is None and old.technicals.vp_val is None


def test_technical_level_block_rejects_incoherent_partial_levels() -> None:
    """반쪽 레벨은 계약이 fail-loud 로 막는다 — 존재하지 않는 벽을 표면에 흘리지 않는다."""
    from stockbot.shared.contracts.company_analysis import TechnicalSnapshot

    def _snapshot(**kwargs) -> TechnicalSnapshot:
        return TechnicalSnapshot(
            as_of="2026-07-30T00:00:00+00:00", price=100.0,
            bar_revision="krx:005930:2026-07-29", bar_count=92, **kwargs,
        )

    with pytest.raises(CompanyAnalysisContractError, match="prior day"):
        _snapshot(prior_high=101.0)
    with pytest.raises(CompanyAnalysisContractError, match="prior_low"):
        _snapshot(prior_high=100.0, prior_low=101.0)
    with pytest.raises(CompanyAnalysisContractError, match="supply_bucket"):
        _snapshot(supply_bucket="OVERHEAD_SUPPLY_HEAVY")
    with pytest.raises(CompanyAnalysisContractError, match="supply zone"):
        _snapshot(supply_bucket="LIGHT", supply_zone_lo=110.0)
    with pytest.raises(CompanyAnalysisContractError, match="requires a zone"):
        _snapshot(supply_bucket="HEAVY")
    with pytest.raises(CompanyAnalysisContractError, match="HEAVY or LIGHT"):
        _snapshot(
            supply_bucket="CLEAR", supply_zone_lo=110.0, supply_zone_hi=112.0,
            supply_zone_strength=0.3,
        )
    with pytest.raises(CompanyAnalysisContractError, match="supply_zone_strength"):
        _snapshot(
            supply_bucket="LIGHT", supply_zone_lo=110.0, supply_zone_hi=112.0,
            supply_zone_strength=1.5,
        )
    with pytest.raises(CompanyAnalysisContractError, match="value area"):
        _snapshot(vp_poc=110.0, vp_vah=112.0)
    with pytest.raises(CompanyAnalysisContractError, match="ordered"):
        _snapshot(vp_poc=113.0, vp_vah=112.0, vp_val=109.0)
    with pytest.raises(CompanyAnalysisContractError, match="swing_support"):
        _snapshot(swing_support=120.0, swing_resistance=110.0)
    # CLEAR(현재가 위 유의 매물 없음)는 zone 없이 정상 — 버킷만 남는다.
    assert _snapshot(supply_bucket="CLEAR").supply_zone_lo is None


# ---------------------------------------------------------------------------
# 리포트 심화 3축(컨센서스·일별 수급·공매도/대차) — 계약·하위호환·provenance
# ---------------------------------------------------------------------------


def _research_sections() -> tuple[SourceEvidence, ...]:
    return tuple(
        SourceEvidence(
            section=name,
            source=f"kis_{name}",
            revision=f"rev:{name}",
            as_of="2026-07-30T00:00:00+00:00",
            health=EvidenceHealth.LIVE,
            coverage=1.0,
        )
        for name in ("consensus", "investor_flow", "short_flow")
    )


def _consensus(**kwargs) -> ConsensusSnapshot:
    opinions = kwargs.pop("opinions", (
        ConsensusOpinion(
            date="2026-07-29", firm="한국투자", opinion="매수", change="CHANGED",
            prior_opinion="중립", target_price=95_000.0, close_price=70_100.0,
            divergence_pct=-26.2, source_tr="FHKST663300C0",
        ),
        ConsensusOpinion(
            date="2026-07-28", firm="삼성", opinion="BUY", change="MAINTAINED",
            prior_opinion="BUY", target_price=105_000.0,
        ),
    ))
    return build_consensus_snapshot(
        opinions,
        as_of=kwargs.pop("as_of", "2026-07-30T00:00:00+00:00"),
        source_revision=kwargs.pop("source_revision", "rev:consensus"),
        window_start=kwargs.pop("window_start", "2025-07-30"),
        window_end=kwargs.pop("window_end", "2026-07-30"),
        **kwargs,
    )


def _investor_flow() -> InvestorFlowSeries:
    return InvestorFlowSeries(
        as_of="2026-07-30T00:00:00+00:00",
        source_revision="rev:investor_flow",
        source="FHPTJ04160001",
        decomposed=True,
        rows=(
            InvestorFlowRow(
                date="2026-07-29", close=69_000.0, volume=1_000.0, trade_value=69_000.0,
                foreign_net_qty=-3_550_689.0, foreign_net_value=-724_283.0,
                institution_net_qty=5_971_830.0, institution_net_value=1_286_301.0,
                pension_net_qty=1_179_147.0, private_fund_net_qty=1_708_847.0,
            ),
            InvestorFlowRow(
                date="2026-07-30", close=70_100.0,
                foreign_net_qty=8_359_011.0, foreign_net_value=2_099_936.0,
                individual_net_qty=-11_681_307.0,
            ),
        ),
    )


def _short_flow() -> ShortFlowSeries:
    return ShortFlowSeries(
        as_of="2026-07-30T00:00:00+00:00",
        source_revision="rev:short_flow",
        sources=("FHPST04830000", "HHPST074500C0"),
        sale_rows=(
            ShortSaleRow(
                date="2026-07-30", close=70_100.0, short_qty=1_700_722.0,
                short_value=428_959_384_500.0, short_volume_ratio_pct=2.91,
                short_avg_price=252_221.0, accum_short_ratio_pct=3.27,
            ),
        ),
        loan_rows=(
            LoanBalanceRow(
                date="2026-07-30", new_qty=5_241_643.0, redeem_qty=936_771.0,
                balance_qty=94_663_584.0, balance_change_qty=4_304_872.0,
                balance_value=24_849_190.0,
            ),
        ),
    )


def _analysis_with_research_axes() -> CompanyAnalysis:
    base = _analysis()
    return replace(
        base,
        evidence=replace(
            base.evidence, sections=(*base.evidence.sections, *_research_sections())
        ),
        consensus=_consensus(),
        investor_flow=_investor_flow(),
        short_flow=_short_flow(),
    )


def _analysis_with_contract_finding() -> CompanyAnalysis:
    """Research axes + one parsed disclosure with a HIGH contract finding (shared fixture).

    Moved here from the deleted research-advisor test (STR-25) — the artifact-history and
    financial-comparison tests still build their analysis with it.
    """
    base = _analysis_with_research_axes()
    disclosure = replace(
        base.disclosures[0],
        document_status="PARSED",
        analysis_lenses=("유동성", "계약의 금액과 해지권"),
        findings=(FilingFinding(
            finding_id="F-000123-research01",
            category="contract",
            importance="HIGH",
            text="회사는 장기 공급계약을 체결했고 해지권 조건을 공시했다.",
            evidence_basis="BODY",
        ),),
    )
    return replace(base, disclosures=(disclosure,))


def test_research_axes_survive_a_serialization_roundtrip() -> None:
    analysis = _analysis_with_research_axes()

    restored = parse_company_analysis(json.loads(json.dumps(analysis.to_dict())))

    assert restored == analysis
    assert restored.consensus.opinions[0].nday_divergence_pct is None
    assert restored.investor_flow.rows[0].pension_net_qty == 1_179_147.0
    assert restored.investor_flow.decomposed is True
    assert restored.short_flow.loan_rows[0].balance_qty == 94_663_584.0
    assert restored.short_flow.sale_rows[0].short_volume_ratio_pct == 2.91


def test_stored_analysis_without_research_axes_still_parses() -> None:
    """구 저장본 하위호환 — 심화 3축 키가 통째로 없어도 그대로 읽힌다."""
    document = _analysis().to_dict()
    for key in ("consensus", "investor_flow", "short_flow"):
        document.pop(key, None)

    restored = parse_company_analysis(document)

    assert restored.consensus is None
    assert restored.investor_flow is None
    assert restored.short_flow is None


def test_research_axes_require_evidence_pinned_revisions() -> None:
    base = _analysis()

    for field_name, payload in (
        ("consensus", _consensus()),
        ("investor_flow", _investor_flow()),
        ("short_flow", _short_flow()),
    ):
        with pytest.raises(CompanyAnalysisContractError, match="not pinned by usable evidence"):
            replace(base, **{field_name: payload})


def test_consensus_summary_uses_one_latest_opinion_per_firm() -> None:
    """같은 증권사의 갱신을 중복 계산하면 그 증권사 가중이 부풀어 컨센서스가 왜곡된다."""
    snapshot = _consensus(opinions=(
        ConsensusOpinion(
            date="2026-01-02", firm="한국투자", opinion="매수", change="NEW",
            target_price=50_000.0,
        ),
        ConsensusOpinion(
            date="2026-07-29", firm="한국투자", opinion="매수", change="MAINTAINED",
            prior_opinion="매수", target_price=95_000.0,
        ),
        ConsensusOpinion(
            date="2026-07-28", firm="삼성", opinion="BUY", change="CHANGED",
            prior_opinion="HOLD", target_price=105_000.0,
        ),
        ConsensusOpinion(date="2026-07-27", firm="목표가없음증권", opinion="중립", change="NEW"),
    ))

    assert snapshot.firm_count == 3
    assert snapshot.target_price_sample == 2  # 목표가 미제시 증권사는 표본에서 빠진다
    assert snapshot.target_price_avg == 100_000.0
    assert snapshot.target_price_low == 95_000.0 and snapshot.target_price_high == 105_000.0
    assert snapshot.changed_count == 1
    assert snapshot.latest_date == "2026-07-29"
    assert len(snapshot.opinions) == 4  # 요약이 원 행을 대체하지 않는다
    # 신선한 커버리지: 목표가 보유 증권사 수와 통계 표본이 일치하고 stale 이 아니다.
    assert snapshot.target_firm_count == 2 and snapshot.targets_stale is False
    assert snapshot.target_latest_date == "2026-07-29"
    assert snapshot.target_oldest_date == "2026-07-28"
    assert snapshot.recency_window_days == 180


def test_consensus_recommendation_only_snapshot_roundtrips() -> None:
    """미장(SU-2): 증권사별 목표가 원장이 무료 부재라 opinions 없이 의견 집계만 담는다.

    계약이 opinions=() 를 거부하지 않고(집계가 있으면 유효), 집계는 최신순을 강제하며,
    직렬화·역직렬화가 무손실이어야 한다(가짜 목표가를 지어내지 않는다).
    """
    snapshot = ConsensusSnapshot(
        as_of="2026-08-05T00:00:00+00:00",
        source_revision="finnhub_rec_x",
        window_start="2026-01-17", window_end="2026-08-05",
        opinions=(),
        sources=("finnhub_recommendation_trends",),
        latest_date="2026-08-01",
        recommendations=(
            RecommendationTrend(period="2026-08-01", strong_buy=13, buy=24,
                                hold=14, sell=3, strong_sell=0),
            RecommendationTrend(period="2026-07-01", strong_buy=13, buy=23,
                                hold=16, sell=2, strong_sell=0),
        ),
    )
    assert snapshot.opinions == ()  # 목표가 원장 없이도 유효
    assert snapshot.recommendations[0].total == 54
    restored = ConsensusSnapshot.from_dict(snapshot.to_dict())
    assert restored.recommendations == snapshot.recommendations
    assert restored.opinions == ()


def test_consensus_snapshot_rejects_empty_opinions_and_recommendations() -> None:
    """opinions 도 recommendations 도 없으면 빈 컨센서스라 거부한다(둘 중 하나는 있어야)."""
    with pytest.raises(CompanyAnalysisContractError, match="opinion or recommendation"):
        ConsensusSnapshot(
            as_of="2026-08-05T00:00:00+00:00", source_revision="x",
            window_start="2026-01-01", window_end="2026-08-05",
        )


def test_aggregate_consensus_roundtrips_without_fake_individual_opinions() -> None:
    snapshot = ConsensusSnapshot(
        as_of="2026-08-18T00:00:00+00:00", source_revision="fnspace_x",
        window_start="2025-08-18", window_end="2026-08-18", opinions=(),
        sources=("FnGuide FnSpace Consensus1Api",), latest_date="2026-08-18",
        firm_count=22, target_price_sample=20, target_price_avg=99_000,
        target_firm_count=20, target_latest_date="2026-08-18",
        target_oldest_date="2026-08-18", targets_stale=False,
        recency_window_days=180, aggregate_opinion_score=4.2,
    )
    restored = ConsensusSnapshot.from_dict(snapshot.to_dict())
    assert restored == snapshot
    assert restored.opinions == ()


def test_recommendation_trend_must_be_newest_first_and_nonnegative() -> None:
    with pytest.raises(CompanyAnalysisContractError, match="newest-first"):
        ConsensusSnapshot(
            as_of="2026-08-05T00:00:00+00:00", source_revision="x",
            window_start="2026-01-01", window_end="2026-08-05", opinions=(),
            recommendations=(
                RecommendationTrend(period="2026-06-01", strong_buy=1, buy=1,
                                    hold=1, sell=0, strong_sell=0),
                RecommendationTrend(period="2026-08-01", strong_buy=1, buy=1,
                                    hold=1, sell=0, strong_sell=0),
            ),
        )
    with pytest.raises(CompanyAnalysisContractError, match="non-negative"):
        RecommendationTrend(period="2026-08-01", strong_buy=-1, buy=0,
                            hold=0, sell=0, strong_sell=0)


def test_consensus_summary_refuses_to_average_stale_target_prices() -> None:
    """현대무벡스(319400) 실사고 형태 — NotRated 다수 + 낡은 목표가 2건.

    실측(2026-08-02): 의견 6개사 10건 중 목표가는 NH 13,000(2025-11-05 · 당시 주가 10,340)과
    신한 7,000(2025-09-02 · 당시 주가 4,655) 둘뿐인데, 그 평균 10,000 이 "6개사 컨센서스"로
    표시됐다(주가는 그 사이 2~4배 움직였다).  요약이 표본 수와 최신성을 숨긴 결과다.
    """
    snapshot = _consensus(
        window_start="2025-08-02", window_end="2026-08-02",
        opinions=(
            ConsensusOpinion(date="2026-04-20", firm="한국투자", opinion="NotRated", change="NEW"),
            ConsensusOpinion(date="2026-03-09", firm="부국", opinion="NotRated", change="NEW"),
            ConsensusOpinion(date="2025-12-02", firm="하나증권", opinion="NotRated", change="NEW"),
            ConsensusOpinion(
                date="2025-11-05", firm="NH투자", opinion="BUY", change="NEW",
                target_price=13_000.0, close_price=10_340.0,
            ),
            ConsensusOpinion(
                date="2025-09-02", firm="신한투자증권", opinion="매수", change="NEW",
                target_price=7_000.0, close_price=4_655.0,
            ),
        ),
    )

    # 낡은 2건의 평균(10,000)을 "컨센서스"로 내보내지 않는다 — 통계 자체가 없다.
    assert snapshot.targets_stale is True
    assert snapshot.target_price_sample == 0
    assert snapshot.target_price_avg is None and snapshot.target_price_median is None
    assert snapshot.target_price_high is None and snapshot.target_price_low is None
    # 대신 표본과 나이를 정직하게 말한다: 의견 5개사 중 목표가는 2개사, 마지막이 2025-11-05.
    assert snapshot.firm_count == 5 and snapshot.target_firm_count == 2
    assert snapshot.target_latest_date == "2025-11-05"
    assert snapshot.target_oldest_date == "2025-09-02"
    assert snapshot.recency_window_days == 180
    assert len(snapshot.opinions) == 5  # 원 행은 그대로 남아 화면이 시계열을 그린다


def test_consensus_target_summary_uses_only_in_window_firms() -> None:
    """창 안 목표가만 통계에 들어가고, 창 밖 목표가는 표본에서 빠진다(부분 신선 케이스)."""
    summary = summarize_consensus_targets(
        (
            ConsensusOpinion(
                date="2026-07-01", firm="가", opinion="매수", change="NEW", target_price=90_000.0,
            ),
            ConsensusOpinion(
                date="2025-06-01", firm="나", opinion="매수", change="NEW", target_price=10_000.0,
            ),
        ),
        window_end="2026-07-30",
    )

    assert summary.stale is False
    assert summary.sample == 1 and summary.target_firm_count == 2
    assert summary.adopted_target_firm_count == 1 and summary.history_target_firm_count == 2
    assert summary.avg == 90_000.0  # 1년 전 목표가 10,000 은 평균을 끌어내리지 못한다
    assert summary.latest_date == "2026-07-01" and summary.oldest_date == "2026-07-01"


def test_stale_consensus_snapshot_cannot_carry_target_statistics() -> None:
    """stale 과 통계가 공존하면 화면이 낡은 평균을 그린다 — 계약이 그 조합을 막는다."""
    opinion = ConsensusOpinion(
        date="2025-01-02", firm="가", opinion="매수", change="NEW", target_price=90_000.0,
    )

    with pytest.raises(CompanyAnalysisContractError, match="targets_stale"):
        ConsensusSnapshot(
            as_of="2026-07-30T00:00:00+00:00", source_revision="rev:consensus",
            window_start="2025-07-30", window_end="2026-07-30", opinions=(opinion,),
            target_price_avg=90_000.0, targets_stale=True,
        )


def test_legacy_consensus_document_parses_with_unjudged_recency_fields() -> None:
    """구 저장본(최신성 키 없음)은 ``None``(미판정)으로 읽힌다 — False/0 이라는 거짓 사실 금지."""
    document = _consensus().to_dict()
    for key in (
        "target_firm_count", "target_latest_date", "target_oldest_date",
        "targets_stale", "recency_window_days",
    ):
        document.pop(key)

    restored = ConsensusSnapshot.from_dict(document)

    assert restored.targets_stale is None and restored.target_firm_count is None
    assert restored.recency_window_days is None
    assert restored.target_price_avg == 100_000.0  # 기존 필드 의미는 그대로


def test_consensus_adoption_excludes_future_and_old_firms_without_erasing_history() -> None:
    opinions = (
        ConsensusOpinion(date="2026-08-01", firm="미래", opinion="매수", change="NEW", target_price=500_000.0),
        ConsensusOpinion(date="2026-07-29", firm="최근", opinion="매수", change="NEW", target_price=380_000.0),
        ConsensusOpinion(date="2026-07-01", firm="최근", opinion="매수", change="NEW", target_price=350_000.0),
        ConsensusOpinion(date="2025-12-01", firm="과거1", opinion="매수", change="NEW", target_price=200_000.0),
        ConsensusOpinion(date="2025-11-01", firm="과거2", opinion="매수", change="NEW", target_price=100_000.0),
    )
    summary = summarize_consensus_targets(opinions, window_end="2026-07-30")
    assert summary.avg == 380_000.0 and summary.sample == 1
    assert summary.adopted_target_firm_count == 1
    assert summary.history_target_firm_count == 3 and summary.firm_count == 3
    assert summary.latest_date == summary.oldest_date == "2026-07-29"
    snapshot = build_consensus_snapshot(
        opinions, as_of="2026-07-30T00:00:00+00:00", source_revision="consensus:test-pit",
        window_start="2025-07-30", window_end="2026-07-30",
    )
    assert len(snapshot.opinions) == 4 and snapshot.target_summary_revision == "consensus_targets.v2"
    assert snapshot.adopted_target_firm_count == 1
    assert snapshot.history_target_firm_count == 3
    assert ConsensusSnapshot.from_dict(snapshot.to_dict()) == snapshot


def test_aggregate_consensus_missing_sample_count_stays_unknown_not_zero() -> None:
    snapshot = ConsensusSnapshot(
        as_of="2026-07-30T00:00:00+00:00", source_revision="aggregate:unknown-count",
        window_start="2026-07-01", window_end="2026-07-30", target_price_avg=380_000.0,
        aggregate_opinion_score=4.0,
    )
    restored = ConsensusSnapshot.from_dict(snapshot.to_dict())
    assert restored.target_price_sample is None and restored.firm_count is None
    assert restored.adopted_target_firm_count is None
    assert restored.history_target_firm_count is None and restored.targets_stale is None
    assert not ({"adopted_target_firm_count", "history_target_firm_count", "target_summary_revision"}
                & snapshot.to_dict().keys())  # preserve legacy absence/content address


def test_consensus_opinion_change_must_match_the_prior_opinion() -> None:
    def _opinion(**kwargs) -> ConsensusOpinion:
        base = {"date": "2026-07-29", "firm": "한국투자", "opinion": "매수"}
        return ConsensusOpinion(**{**base, **kwargs})

    with pytest.raises(CompanyAnalysisContractError, match="NEW consensus"):
        _opinion(change="NEW", prior_opinion="중립")
    with pytest.raises(CompanyAnalysisContractError, match="requires a prior opinion"):
        _opinion(change="CHANGED")
    with pytest.raises(CompanyAnalysisContractError, match="MAINTAINED requires"):
        _opinion(change="MAINTAINED", prior_opinion="중립")
    with pytest.raises(CompanyAnalysisContractError, match="CHANGED requires"):
        _opinion(change="CHANGED", prior_opinion="매수")
    with pytest.raises(CompanyAnalysisContractError, match="change must be one of"):
        _opinion(change="UPGRADE", prior_opinion="중립")


def test_investor_flow_rows_must_be_ascending_and_unique() -> None:
    rows = (InvestorFlowRow(date="2026-07-30"), InvestorFlowRow(date="2026-07-29"))

    with pytest.raises(CompanyAnalysisContractError, match="strictly ascending"):
        InvestorFlowSeries(
            as_of="2026-07-30T00:00:00+00:00", source_revision="rev:investor_flow",
            source="FHPTJ04160001", rows=rows,
        )
    with pytest.raises(CompanyAnalysisContractError, match="at least one row"):
        InvestorFlowSeries(
            as_of="2026-07-30T00:00:00+00:00", source_revision="rev:investor_flow",
            source="FHPTJ04160001", rows=(),
        )


def test_short_flow_rejects_negative_stock_measures_and_empty_series() -> None:
    with pytest.raises(CompanyAnalysisContractError, match="short_qty must be non-negative"):
        ShortSaleRow(date="2026-07-30", short_qty=-1.0)
    with pytest.raises(CompanyAnalysisContractError, match="balance_qty must be non-negative"):
        LoanBalanceRow(date="2026-07-30", balance_qty=-1.0)
    with pytest.raises(CompanyAnalysisContractError, match="at least one row"):
        ShortFlowSeries(as_of="2026-07-30T00:00:00+00:00", source_revision="rev:short_flow")
    # 대차잔고 전일대비는 감소가 정상이라 음수를 허용한다.
    assert LoanBalanceRow(date="2026-07-30", balance_change_qty=-5.0).balance_change_qty == -5.0


def test_consensus_opinions_must_be_stored_newest_first() -> None:
    """표면이 정렬을 다시 하지 않도록 순서를 계약이 강제한다(뒤섞인 저장 자체가 불가)."""
    ascending = (
        ConsensusOpinion(date="2026-07-01", firm="가", opinion="매수", change="NEW"),
        ConsensusOpinion(date="2026-07-29", firm="나", opinion="매수", change="NEW"),
    )

    with pytest.raises(CompanyAnalysisContractError, match="newest-first"):
        ConsensusSnapshot(
            as_of="2026-07-30T00:00:00+00:00", source_revision="rev:consensus",
            window_start="2025-07-30", window_end="2026-07-30", opinions=ascending,
        )
    assert build_consensus_snapshot(
        ascending, as_of="2026-07-30T00:00:00+00:00", source_revision="rev:consensus",
        window_start="2025-07-30", window_end="2026-07-30",
    ).opinions[0].date == "2026-07-29"


# ---------------------------------------------------------------------------
# 파생 비교 지표(전고 낙폭 · 우선주 괴리 · 시총) — Wave 3
# ---------------------------------------------------------------------------


def _drawdown(**overrides) -> DrawdownFromHigh:
    return DrawdownFromHigh(**{
        "lookback_bars": 750,
        "window_start_date": "2023-07-31",
        "window_end_date": "2026-07-30",
        "price": 70_100.0,
        "peak_close": 88_000.0,
        "peak_close_date": "2025-11-04",
        "peak_high": 88_800.0,
        "peak_high_date": "2025-11-04",
        "drawdown_from_close_pct": 20.34,
        "drawdown_from_high_pct": 21.06,
        **overrides,
    })


def _preferred(**overrides) -> PreferredSpread:
    return PreferredSpread(**{
        "common_symbol": "005930",
        "common_price": 70_100.0,
        "preferred_symbol": "005935",
        "preferred_name": "삼성전자우",
        "preferred_price": 56_080.0,
        "preferred_price_as_of": "2026-07-30T00:00:00+00:00",
        "discount_pct": 20.0,
        "candidate_count": 1,
        "source": "kis_inquire_price+kis_sector_master",
        **overrides,
    })


def _market_cap(**overrides) -> MarketCapStanding:
    return MarketCapStanding(**{
        "market_cap_krw": 400_000_000_000_000.0,
        "market_cap_revision": "kis_market_cap_1",
        "sector": "전기·전자",
        "rank_blank_reason": "섹터 내 시총 순위 미지원 — 마스터에 금액 필드 없음",
        **overrides,
    })


def _derived_section() -> SourceEvidence:
    return SourceEvidence(
        section="derived_metrics",
        source="derived_from_pinned_bars",
        revision="derived:005930:1",
        member_revisions=("derived:005930:1", "krx:005930:2026-07-29"),
        as_of="2026-07-30T00:00:00+00:00",
        health=EvidenceHealth.LIVE,
        coverage=1.0,
    )


def _derived(**overrides) -> DerivedMetrics:
    return DerivedMetrics(**{
        "as_of": "2026-07-30T00:00:00+00:00",
        "source_revision": "derived:005930:1",
        "bar_revision": "krx:005930:2026-07-29",
        "drawdown": _drawdown(),
        "preferred_spread": _preferred(),
        "market_cap": _market_cap(),
        **overrides,
    })


def _analysis_with_derived_metrics(**overrides) -> CompanyAnalysis:
    base = _analysis()
    return replace(
        base,
        evidence=replace(base.evidence, sections=(*base.evidence.sections, _derived_section())),
        derived_metrics=_derived(**overrides),
    )


def test_derived_metrics_survive_a_serialization_roundtrip() -> None:
    analysis = _analysis_with_derived_metrics()

    restored = parse_company_analysis(json.loads(json.dumps(analysis.to_dict())))

    assert restored == analysis
    assert restored.derived_metrics.drawdown.peak_scope == "LOOKBACK_WINDOW"
    assert restored.derived_metrics.drawdown.lookback_bars == 750
    assert restored.derived_metrics.preferred_spread.preferred_symbol == "005935"
    assert restored.derived_metrics.market_cap.sector_rank is None


def test_stored_analysis_without_derived_metrics_still_parses() -> None:
    document = _analysis().to_dict()
    document.pop("derived_metrics", None)

    assert parse_company_analysis(document).derived_metrics is None


def test_derived_metrics_require_evidence_pinned_revisions() -> None:
    base = _analysis()

    with pytest.raises(CompanyAnalysisContractError, match="not pinned by usable evidence"):
        replace(base, derived_metrics=_derived())

    pinned = replace(
        base, evidence=replace(base.evidence, sections=(*base.evidence.sections, _derived_section()))
    )
    with pytest.raises(CompanyAnalysisContractError, match="not pinned by usable evidence"):
        # 봉 revision 이 price_bars 로 pin 되지 않은 파생값은 거부한다.
        replace(pinned, derived_metrics=_derived(bar_revision="bars_unpinned"))


def test_absent_derived_block_requires_a_stated_reason() -> None:
    with pytest.raises(CompanyAnalysisContractError, match="without a blank_reason"):
        _derived(preferred_spread=None)

    ok = _derived(
        preferred_spread=None,
        blank_reasons=(("preferred_spread", "우선주 괴리: 이 종목의 우선주가 마스터에 없음"),),
    )
    assert ok.preferred_spread is None

    with pytest.raises(CompanyAnalysisContractError, match="also carries a blank_reason"):
        _derived(blank_reasons=(("market_cap", "있는데 사유까지 붙였다"),))


def test_drawdown_window_and_peak_ordering_are_enforced() -> None:
    with pytest.raises(CompanyAnalysisContractError):
        _drawdown(peak_close_date="2026-08-01")          # 창 밖 고점일
    with pytest.raises(CompanyAnalysisContractError):
        _drawdown(peak_high=80_000.0, peak_close=88_000.0)  # 고가 < 종가 고점
    with pytest.raises(CompanyAnalysisContractError):
        _drawdown(peak_scope="ALL_TIME")                  # 검증 불가한 범위 라벨 금지
    # 신고가 구간은 음수 낙폭으로 정직하게 남는다(0 으로 깎지 않는다).
    assert _drawdown(drawdown_from_close_pct=-1.5).drawdown_from_close_pct == -1.5


def test_market_cap_rank_is_all_or_nothing_and_absence_needs_a_reason() -> None:
    with pytest.raises(CompanyAnalysisContractError, match="all present or absent"):
        _market_cap(sector_rank=3, rank_blank_reason=None)
    with pytest.raises(CompanyAnalysisContractError, match="must not exceed"):
        _market_cap(sector_rank=9, sector_peer_count=3, rank_blank_reason=None)
    with pytest.raises(CompanyAnalysisContractError, match="requires rank_blank_reason"):
        _market_cap(rank_blank_reason=None)
    # SC-4: 순위는 모집단 as-of 없이 존재할 수 없다(언제 기준의 몇 위인지 모르면 해석 불가).
    with pytest.raises(CompanyAnalysisContractError, match="requires rank_asof"):
        _market_cap(sector_rank=2, sector_peer_count=115, rank_blank_reason=None)
    assert _market_cap(
        sector_rank=2, sector_peer_count=115, rank_blank_reason=None, rank_asof="20260804"
    ).sector_rank == 2


def test_intraday_bar_pin_is_paired_and_must_be_pinned_by_price_evidence() -> None:
    with pytest.raises(CompanyAnalysisContractError, match="all present or absent"):
        MarketSnapshot(
            price=70100.0, price_as_of="2026-07-30T00:00:00+00:00",
            bar_revision="krx:005930:2026-07-29", intraday_bar_revision="bars_intraday",
        )
    base = _analysis()
    with pytest.raises(CompanyAnalysisContractError, match="not pinned by usable evidence"):
        replace(base, market_snapshot=replace(
            base.market_snapshot,
            intraday_bar_revision="bars_intraday", intraday_interval="15m",
        ))


def test_market_snapshot_round_trips_canonical_multi_interval_intraday_pins() -> None:
    snapshot = MarketSnapshot(
        price=70100.0, price_as_of="2026-07-30T00:00:00+00:00",
        bar_revision="bars_daily",
        intraday_bar_revision="bars_15m", intraday_interval="15m",
        intraday_bar_revisions=(("1m", "bars_1m"), ("5m", "bars_5m"), ("15m", "bars_15m")),
    )

    raw = snapshot.to_dict()
    assert raw["intraday_bar_revisions"] == {
        "1m": "bars_1m", "5m": "bars_5m", "15m": "bars_15m",
    }
    assert MarketSnapshot.from_dict(raw) == snapshot


def test_market_snapshot_keeps_legacy_single_intraday_pin_compatible() -> None:
    raw = {
        "price": 70100.0, "price_as_of": "2026-07-30T00:00:00+00:00",
        "bar_revision": "bars_daily",
        "intraday_bar_revision": "bars_15m", "intraday_interval": "15m",
    }

    parsed = MarketSnapshot.from_dict(raw)

    assert parsed.intraday_bar_revisions == ()
    assert parsed.to_dict()["intraday_bar_revisions"] == {"15m": "bars_15m"}


def test_market_snapshot_rejects_noncanonical_or_conflicting_intraday_pins() -> None:
    base = {
        "price": 70100.0, "price_as_of": "2026-07-30T00:00:00+00:00",
        "bar_revision": "bars_daily",
    }
    with pytest.raises(CompanyAnalysisContractError, match="canonical order"):
        MarketSnapshot(**base, intraday_bar_revisions=(("5m", "b5"), ("1m", "b1")))
    with pytest.raises(CompanyAnalysisContractError, match="supported intervals"):
        MarketSnapshot(**base, intraday_bar_revisions=(("2m", "b2"),))
    with pytest.raises(CompanyAnalysisContractError, match="must match"):
        MarketSnapshot(
            **base, intraday_bar_revision="legacy", intraday_interval="15m",
            intraday_bar_revisions=(("15m", "different"),),
        )


def test_every_multi_interval_intraday_pin_must_be_in_usable_price_evidence() -> None:
    base = _analysis()
    with pytest.raises(CompanyAnalysisContractError, match="not pinned by usable evidence"):
        replace(base, market_snapshot=replace(
            base.market_snapshot,
            intraday_bar_revisions=(("1m", "bars_unpinned"),),
        ))


# ---------------------------------------------------------------------------
# 심화축 계약 — PBR/BPS · Piotroski · 지배구조 이벤트 · 신용잔고 · 시장 리스크
# ---------------------------------------------------------------------------


def _market_with_shares(**overrides) -> MarketSnapshot:
    return MarketSnapshot(
        price=70_100.0,
        price_as_of="2026-07-30T00:00:00+00:00",
        bar_revision="krx:005930:2026-07-29",
        **{
            "listed_shares": 5_000_000_000.0,
            "shares_basis": "COMMON_LISTED",
            "reference_pbr": 1.0,
            "price_currency": "KRW",  # BPS/PBR 통화 게이트 기준(재무 통화 == 가격 통화)
            **overrides,
        },
    )


def test_market_snapshot_requires_a_basis_with_the_share_count():
    with pytest.raises(CompanyAnalysisContractError):
        _market_with_shares(shares_basis=None)
    with pytest.raises(CompanyAnalysisContractError):
        _market_with_shares(listed_shares=None)
    with pytest.raises(CompanyAnalysisContractError):
        _market_with_shares(shares_basis="TOTAL_ISSUED")   # 미정의 정의는 거부


def test_valuation_pbr_is_the_basis_and_kis_pbr_only_a_reference():
    """G4: PBR = 완료 종가 ÷ (최근 재무상태표 자본 ÷ 상장주식수). KIS 통상 PBR 은 참고 값과 괴리만."""
    analysis = _analysis()
    periods = analysis.financial_periods
    valuation = compute_valuation(_completed(_market_with_shares()), periods)

    annual = next(p for p in periods if p.period_type == "ANNUAL")
    assert annual.unit == 1_000_000
    own_pbr = 70_100.0 / (380_000_000 * 1_000_000 / 5_000_000_000)   # ≈0.922
    assert valuation.bps == pytest.approx(76_000.0)
    assert valuation.pbr == pytest.approx(own_pbr)
    assert valuation.pbr_source == "self" and valuation.bps_source == "self"
    assert valuation.shares_basis == "COMMON_LISTED"
    # 참고 = KIS 통상(reference_pbr=1.0), 괴리 = 이 PBR 대비. 10% 안 → mismatch False.
    assert valuation.kis_reference_pbr == pytest.approx(1.0)
    assert valuation.pbr_reference_deviation_pct == pytest.approx((own_pbr - 1.0) * 100)
    assert valuation.pbr_reference_mismatch is False


def test_valuation_without_kis_pbr_has_no_reference():
    analysis = _analysis()
    periods = analysis.financial_periods
    valuation = compute_valuation(
        _completed(_market_with_shares(reference_pbr=None)), periods
    )
    assert valuation.pbr == pytest.approx(70_100.0 / 76_000.0)
    assert valuation.bps == pytest.approx(76_000.0)
    assert valuation.pbr_source == "self" and valuation.bps_source == "self"
    assert valuation.kis_reference_pbr is None
    assert valuation.pbr_reference_mismatch is None


def test_valuation_refuses_a_foreign_currency_denominator_without_kis_pbr():
    analysis = _analysis()
    periods = tuple(
        replace(period, currency="USD") for period in analysis.financial_periods
    )

    # 통화 불일치 → EPS·BPS 모두 기준이 거부(환산 근거 없음) → 밸류에이션 없음.
    assert compute_valuation(
        _completed(_market_with_shares(reference_pbr=None)), periods
    ) is None


def test_kis_pbr_never_stands_in_for_the_basis():
    """G4 가 2026-08-07 'KIS 주값'을 뒤집음: 기준이 못 내면 KIS PBR 이 대신 서지 않는다."""
    analysis = _analysis()
    periods = tuple(
        replace(period, currency="USD") for period in analysis.financial_periods
    )
    assert compute_valuation(
        _completed(_market_with_shares(reference_pbr=1.2)), periods
    ) is None


def test_su4_kr_005930_and_005380_economic_metrics_do_not_regress() -> None:
    """실 durable에서 고정한 경제 입력을 fixture로 재현한다(테스트가 live data를 읽지 않음).

    additive schema key 때문에 JSON byte identity를 요구하지 않는다. PER·순차입금·이자보상배율·
    KIS 참고 괴리는 SU-4 값 그대로이고, BPS·PBR 은 G4(2026-10-14) 기준 하나 — 재무 자본 ÷ 상장주식수와
    완료 종가 ÷ 그것(구 값 = KIS 통상 PBR 주값).
    """
    cases = json.loads(
        (Path(__file__).resolve().parents[1] / "fixtures" /
         "kr_su4_no_regression_cases.json").read_text(encoding="utf-8")
    )
    base = _analysis()
    template = next(p for p in base.financial_periods if p.period_type == "ANNUAL")

    for case in cases:
        annual = replace(template, **case["annual"])
        market = _completed(replace(
            base.market_snapshot,
            price=case["price"],
            listed_shares=case["listed_shares"],
            shares_basis="COMMON_LISTED",
            reference_pbr=case["reference_pbr"],
            price_currency="KRW",
        ))
        valuation = compute_valuation(market, (annual,))
        expected = case["expected"]
        for field in (
            "per", "bps", "pbr", "net_debt", "interest_coverage",
            "pbr_reference_deviation_pct",
        ):
            assert getattr(valuation, field) == pytest.approx(expected[field]), (
                case["symbol"], field
            )
        assert valuation.pbr_reference_mismatch is expected["pbr_reference_mismatch"]
        # G4: PBR·BPS = 기준(재무 자본 ÷ 상장주식수), KIS 통상 PBR 은 참고 값.
        assert valuation.bps_source == "self" and valuation.pbr_source == "self"
        assert valuation.kis_reference_pbr == pytest.approx(case["reference_pbr"])


def test_valuation_cross_check_fields_travel_together():
    base = {
        "as_of": "2026-07-30T00:00:00+00:00", "price": 70_100.0,
        "price_revision": "krx:005930:2026-07-29", "fundamentals_revision": "kis:005930:202512",
    }
    # 참고 값은 혼자 선다(이 PBR 이 비어도).
    assert ValuationSnapshot(**base, kis_reference_pbr=1.0).kis_reference_pbr == 1.0
    with pytest.raises(CompanyAnalysisContractError):
        ValuationSnapshot(**base, pbr=0.9, kis_reference_pbr=1.0,
                          pbr_reference_deviation_pct=-10.0)   # 판정이 없다
    with pytest.raises(CompanyAnalysisContractError):
        ValuationSnapshot(**base, kis_reference_pbr=1.0, pbr_reference_deviation_pct=-10.0,
                          pbr_reference_mismatch=False)       # 이 PBR 없이 괴리
    with pytest.raises(CompanyAnalysisContractError):
        ValuationSnapshot(**base, per=10.0, basis_gaps=(("per", "X", "값과 원인이 함께"),))


def test_kis_reference_pbr_travels_without_this_pbr():
    analysis = _analysis()
    valuation = compute_valuation(
        _completed(_market_with_shares(listed_shares=None, shares_basis=None, reference_pbr=1.3)),
        analysis.financial_periods,
    )
    assert valuation.pbr is None and valuation.kis_reference_pbr == pytest.approx(1.3)
    assert valuation.pbr_reference_deviation_pct is None
    assert {m: c for m, c, _ in valuation.basis_gaps}["pbr"] == "SHARES_MISSING"
    assert parse_company_analysis(replace(analysis, valuation=valuation).to_dict()).valuation == valuation


def test_valuation_bps_requires_shares():
    with pytest.raises(CompanyAnalysisContractError):
        ValuationSnapshot(
            as_of="2026-07-30T00:00:00+00:00", price=70_100.0,
            price_revision="krx:005930:2026-07-29",
            fundamentals_revision="kis:005930:202512",
            bps=70_000.0,
        )


def _piotroski(**overrides) -> PiotroskiSnapshot:
    return PiotroskiSnapshot(**{
        "f_score": 6,
        "coverage": 9,
        "source": "dart_annual_pair",
        "fundamentals_revision": "kis:005930:202512",
        "current_period": "2025FY",
        "prior_period": "2024FY",
        **overrides,
    })


def test_piotroski_score_cannot_exceed_its_coverage():
    with pytest.raises(CompanyAnalysisContractError):
        _piotroski(f_score=8, coverage=5)


def test_piotroski_components_must_add_up_to_the_score():
    with pytest.raises(CompanyAnalysisContractError):
        _piotroski(f_score=2, components=(("ni_positive", True), ("cfo_positive", True),
                                          ("roa_increase", True)))
    ok = _piotroski(f_score=2, components=(("ni_positive", True), ("cfo_positive", True),
                                           ("roa_increase", False)))
    assert ok.f_score == 2


def test_piotroski_is_pinned_by_the_financial_revision():
    analysis = replace(_analysis(), piotroski=_piotroski())
    assert analysis.piotroski.coverage == 9
    with pytest.raises(CompanyAnalysisContractError):
        replace(_analysis(), piotroski=_piotroski(fundamentals_revision="not-pinned"))


def _insider(filed_date: str = "2026-07-31") -> InsiderTrade:
    return InsiderTrade(
        filed_date=filed_date, receipt_no="20260731000755", reporter="노태문",
    )


def test_insider_trade_sec_form4_fields_round_trip_without_changing_kr_rows():
    us = InsiderTrade(
        filed_date="2026-07-31",
        receipt_no="0000320193-26-000001",
        reporter="Example Officer",
        shares_after=99_000.0,
        shares_change=-1_000.0,
        transaction_date="2026-07-30",
        transaction_code="S",
        transaction_price=210.5,
        security_title="Common Stock",
        ownership_nature="DIRECT",
        derivative=False,
    )

    assert InsiderTrade.from_dict(us.to_dict()) == us
    assert _insider().transaction_code is None


def _governance(**overrides) -> GovernanceEvents:
    return GovernanceEvents(**{
        "as_of": "2026-07-30T00:00:00+00:00",
        "source_revision": "dart_governance_1",
        "insider_trades": (_insider(),),
        "blank_reasons": (
            ("major_holders", "조회창에 해당 공시 없음"),
            ("treasury_events", "조회창에 해당 공시 없음"),
            ("dilution_events", "조회창에 해당 공시 없음"),
        ),
        **overrides,
    })


def test_governance_empty_axis_must_state_a_reason():
    assert _governance().major_holders == ()
    with pytest.raises(CompanyAnalysisContractError):
        _governance(blank_reasons=(("major_holders", "없음"),))   # 나머지 두 축 사유 누락


def test_governance_rows_and_a_blank_reason_cannot_coexist():
    with pytest.raises(CompanyAnalysisContractError):
        _governance(blank_reasons=(
            ("insider_trades", "없음"),
            ("major_holders", "없음"),
            ("treasury_events", "없음"),
            ("dilution_events", "없음"),
        ))


def test_us_repurchase_and_dilution_proxy_round_trip_are_market_neutral():
    from stockbot.shared.contracts.company_analysis import DilutionProxy, RepurchasePeriod

    repurchase = RepurchasePeriod(
        period_start="2026-01-01", period_end="2026-03-31",
        filed_date="2026-04-30", accession_number="0000320193-26-000050",
        amount=23_000_000_000.0, shares=95_000_000.0, currency="USD",
        amount_tag="PaymentsForRepurchaseOfCommonStock",
        shares_tag="StockRepurchasedAndRetiredDuringPeriodShares",
    )
    dilution = DilutionProxy(
        period_start="2026-01-01", period_end="2026-03-31",
        filed_date="2026-04-30", accession_number="0000320193-26-000050",
        basic_weighted_average_shares=14_900_000_000.0,
        diluted_weighted_average_shares=14_950_000_000.0,
        incremental_dilutive_shares=50_000_000.0,
        dilution_pct=50_000_000 / 14_900_000_000 * 100,
    )

    assert RepurchasePeriod.from_dict(repurchase.to_dict()) == repurchase
    assert DilutionProxy.from_dict(dilution.to_dict()) == dilution


def test_governance_axes_must_be_newest_first():
    with pytest.raises(CompanyAnalysisContractError):
        _governance(insider_trades=(_insider("2024-08-07"), _insider("2026-07-31")))


def test_dilution_refix_floor_requires_the_refix_flag():
    with pytest.raises(CompanyAnalysisContractError):
        DilutionEvent(
            kind="CONVERTIBLE_BOND", filed_date="2024-05-02",
            receipt_no="20240502000387", refix=False, refix_floor_price=2_087.0,
        )


def _credit_rows() -> tuple[CreditBalanceRow, ...]:
    return (
        CreditBalanceRow(date="2026-07-28", loan_balance_qty=23_249_181.0),
        CreditBalanceRow(date="2026-07-29", loan_balance_qty=21_607_489.0),
    )


def test_credit_balance_series_must_be_ascending_and_unique():
    series = CreditBalanceSeries(
        as_of="2026-07-30T00:00:00+00:00", source_revision="kis_credit_1",
        source="FHPST04760000", rows=_credit_rows(),
    )
    assert series.rows[-1].date == "2026-07-29"
    with pytest.raises(CompanyAnalysisContractError):
        replace(series, rows=tuple(reversed(_credit_rows())))


def test_technical_beta_requires_its_window_and_benchmark():
    base = TechnicalSnapshot(
        as_of="2026-07-30T00:00:00+00:00", price=70_100.0,
        bar_revision="krx:005930:2026-07-29", bar_count=750,
    )
    with pytest.raises(CompanyAnalysisContractError):
        replace(base, beta=1.2)          # 창·표본·벤치마크 없이 베타만
    with pytest.raises(CompanyAnalysisContractError):
        replace(base, residual_vol_annual_pct=12.0)   # 잔차 변동성은 베타 없이는 정의 불가
    ok = replace(
        base, beta=1.2, beta_window_days=60, beta_sample=58, beta_benchmark="KOSPI",
        realized_vol_annual_pct=31.5, residual_vol_annual_pct=22.0,
    )
    assert ok.beta_sample == 58


def test_new_blocks_survive_a_persistence_round_trip():
    analysis = replace(
        _analysis(),
        piotroski=_piotroski(),
        governance=replace(
            _governance(),
            source_revision="dart_governance_round_trip",
        ),
        credit_balance=CreditBalanceSeries(
            as_of="2026-07-30T00:00:00+00:00",
            source_revision="kis_credit_round_trip",
            source="FHPST04760000", rows=_credit_rows(),
        ),
        evidence=InstrumentEvidence(
            evidence_set_id=_evidence().evidence_set_id,
            symbol="005930", market="KR", pit_cutoff="2026-07-30T00:00:00+00:00",
            sections=(
                *_evidence().sections,
                SourceEvidence(
                    section="governance", source="opendart_governance",
                    revision="dart_governance_round_trip",
                    as_of="2026-07-30T00:00:00+00:00", health=EvidenceHealth.LIVE,
                ),
                SourceEvidence(
                    section="credit_balance", source="kis_FHPST04760000",
                    revision="kis_credit_round_trip",
                    as_of="2026-07-30T00:00:00+00:00", health=EvidenceHealth.LIVE,
                ),
            ),
        ),
    )

    restored = parse_company_analysis(json.loads(json.dumps(analysis.to_dict())))

    assert restored.piotroski == analysis.piotroski
    assert restored.governance == analysis.governance
    assert restored.credit_balance == analysis.credit_balance


def test_old_revisions_without_the_new_blocks_still_parse():
    document = _analysis().to_dict()
    for key in ("piotroski", "governance", "credit_balance"):
        document.pop(key, None)

    restored = parse_company_analysis(json.loads(json.dumps(document)))

    assert restored.piotroski is None
    assert restored.governance is None
    assert restored.credit_balance is None


def test_us_filing_provenance_round_trips_without_weakening_dart_receipts() -> None:
    business = AnalysisFact(
        text="The Company designs and markets consumer technology products.",
        source_revision="sec_business_member_x",
        accession_number="0000320193-25-000079",
        form_type="10-K",
        filed_at="2025-10-31T10:01:26+00:00",
        source_url=(
            "https://www.sec.gov/Archives/edgar/data/320193/"
            "000032019325000079/aapl-20250927.htm"
        ),
    )
    disclosure = DisclosureFact(
        receipt_no="0000320193-26-000018",
        title="8-K · 2.02 영업실적 및 재무상태 · 9.01 재무제표·첨부자료",
        filed_at="2026-07-30T20:30:28+00:00",
        risk_level="INFO",
        source_revision="sec_filing_x",
        form_type="8-K",
        filing_items=("2.02", "9.01"),
        source_url=(
            "https://www.sec.gov/Archives/edgar/data/320193/"
            "000032019326000018/aapl-20260730.htm"
        ),
        document_status="PARSED",
        analysis_lenses=("유동성·계속기업", "희석"),
        findings=(FilingFinding(
            finding_id="F-000018-acde123456", category="liquidity",
            importance="HIGH", text="Cash and cash equivalents were $8 million.",
        ),),
    )

    assert AnalysisFact.from_dict(business.to_dict()) == business
    assert DisclosureFact.from_dict(disclosure.to_dict()) == disclosure
    assert AnalysisFact(
        text="DART fact", source_revision="dart:x", receipt_no="20260730000123"
    ).receipt_no == "20260730000123"


def _digest(**overrides) -> FilingDigest:
    fields = {
        "summary": "삼성디스플레이와 450억원 규모 공급계약을 체결했습니다.",
        "keywords": ("공급계약", "45,000백만원"),
        "model": "qwen2.5:14b",
        "prompt_revision": "filing_digest.v1",
        "source_doc_fingerprint": "0123456789abcdef",
        "created_at": "2026-08-16T02:00:00+00:00",
        "cited_finding_ids": ("F-000123-aabbccddee",),
    }
    fields.update(overrides)
    return FilingDigest(**fields)


def test_filing_digest_round_trips_inside_a_disclosure() -> None:
    digest = _digest()
    disclosure = DisclosureFact(
        receipt_no="20260812000123",
        title="단일판매ㆍ공급계약체결",
        filed_at="2026-08-12T00:00:00+09:00",
        risk_level="INFO",
        source_revision="dart:disclosure:20260812000123:0123456789abcdef",
        document_status="PARSED",
        llm_digest=digest,
    )

    assert FilingDigest.from_dict(digest.to_dict()) == digest
    assert DisclosureFact.from_dict(disclosure.to_dict()) == disclosure
    assert disclosure.to_dict()["llm_digest"]["keywords"] == ["공급계약", "45,000백만원"]


def test_disclosure_without_a_digest_omits_the_key_and_parses_old_records() -> None:
    """구 revision 저장본에는 ``llm_digest`` 키 자체가 없다 — 부재가 정상이어야 한다."""
    disclosure = DisclosureFact(
        receipt_no="20260812000123",
        title="정기보고서 제출",
        filed_at="2026-08-12T00:00:00+09:00",
        risk_level="INFO",
        source_revision="dart:disclosure:20260812000123",
    )

    assert "llm_digest" not in disclosure.to_dict()
    assert DisclosureFact.from_dict({
        "receipt_no": "20260812000123",
        "title": "정기보고서 제출",
        "filed_at": "2026-08-12T00:00:00+09:00",
        "risk_level": "INFO",
        "source_revision": "dart:disclosure:20260812000123",
    }).llm_digest is None


@pytest.mark.parametrize(
    ("overrides", "message"),
    [
        ({"summary": "  "}, "summary must be a non-empty string"),
        ({"summary": "가" * 601}, "summary must be <= 600 chars"),
        ({"keywords": ()}, "keywords must hold 1..8 items"),
        ({"keywords": tuple(f"kw{index}" for index in range(9))}, "1..8 items"),
        ({"keywords": ("가" * 41,)}, "keyword must be <= 40 chars"),
        ({"keywords": ("공급계약", "공급계약")}, "keywords must be unique"),
        ({"keywords": ("공급계약", "")}, "keywords must be a text tuple"),
        (
            {"cited_finding_ids": ("F-1", "F-1")},
            "cited_finding_ids must be unique",
        ),
        ({"created_at": "16/08/2026"}, "created_at must be ISO-8601"),
        ({"created_at": "2026-08-16T02:00:00"}, "created_at must include timezone"),
        ({"model": ""}, "model must be a non-empty string"),
    ],
)
def test_filing_digest_rejects_malformed_values(overrides, message) -> None:
    with pytest.raises(CompanyAnalysisContractError, match=message):
        _digest(**overrides)


def test_disclosure_rejects_a_digest_that_is_not_the_contract_type() -> None:
    with pytest.raises(CompanyAnalysisContractError, match="llm_digest must be"):
        DisclosureFact(
            receipt_no="20260812000123",
            title="단일판매ㆍ공급계약체결",
            filed_at="2026-08-12T00:00:00+09:00",
            risk_level="INFO",
            source_revision="dart:disclosure:20260812000123",
            llm_digest={"summary": "dict 는 계약이 아니다"},
        )
