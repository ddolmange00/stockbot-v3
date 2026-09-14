"""Point-in-time research sleeves inspired by three distinct investment lenses.

These classifications are watch-list research aids, never entry authority.  They deliberately do
not pretend that accounting growth proves innovation, that a low multiple proves value, or that a
Piotroski score proves a durable moat.  Every assessment therefore carries both the observed facts
and the capabilities that would still be needed for a real investment conclusion.
"""
from __future__ import annotations

from dataclasses import asdict, dataclass
from datetime import UTC, datetime

from stockbot.shared.contracts.company_analysis import CompanyAnalysis, FinancialPeriod

SLEEVE_BUFFETT_CORE = "BUFFETT_CORE"
SLEEVE_ARK_INNOVATION = "ARK_INNOVATION"
SLEEVE_BURRY_CONTRARIAN = "BURRY_CONTRARIAN"

STATUS_RESEARCH_WATCH = "RESEARCH_WATCH"
STATUS_NO_MATCH = "NO_MATCH"
STATUS_INSUFFICIENT_DATA = "INSUFFICIENT_DATA"
STATUS_FUTURE_DATA_BLOCKED = "FUTURE_DATA_BLOCKED"


@dataclass(frozen=True)
class InvestmentSleeveAssessment:
    sleeve: str
    status: str
    score: float | None
    observed_signals: tuple[str, ...]
    counter_evidence: tuple[str, ...]
    missing_capabilities: tuple[str, ...]
    source_analysis_revision: str
    source_pit_cutoff: str
    authority: str = "WATCH_ONLY"
    short_capability: bool = False

    def to_dict(self) -> dict[str, object]:
        return asdict(self)


def _as_utc(value: str) -> datetime:
    parsed = datetime.fromisoformat(value.replace("Z", "+00:00"))
    if parsed.tzinfo is None or parsed.utcoffset() is None:
        raise ValueError("investment sleeve cutoff must include timezone")
    return parsed.astimezone(UTC)


def _latest_annual(analysis: CompanyAnalysis) -> FinancialPeriod | None:
    annual = [row for row in analysis.financial_periods if row.period_type == "ANNUAL"]
    return max(annual, key=lambda row: row.fiscal_year, default=None)


def _score(hits: int, expected: int) -> float:
    return round(hits / expected * 100.0, 2)


def _future_blocked(analysis: CompanyAnalysis) -> tuple[InvestmentSleeveAssessment, ...]:
    return tuple(
        InvestmentSleeveAssessment(
            sleeve=sleeve,
            status=STATUS_FUTURE_DATA_BLOCKED,
            score=None,
            observed_signals=(),
            counter_evidence=("analysis_pit_cutoff_after_decision_cutoff",),
            missing_capabilities=(),
            source_analysis_revision=analysis.revision,
            source_pit_cutoff=analysis.pit_cutoff,
        )
        for sleeve in (
            SLEEVE_BUFFETT_CORE, SLEEVE_ARK_INNOVATION, SLEEVE_BURRY_CONTRARIAN,
        )
    )


def classify_investment_sleeves(
    analysis: CompanyAnalysis, *, decision_cutoff: str | None = None,
) -> tuple[InvestmentSleeveAssessment, ...]:
    """Classify one immutable analysis into watch-only sleeves.

    Thresholds are transparent research-shortlist priors, not trading gates.  Missing facts never
    count as zero or as negative evidence.  A future analysis revision is rejected as a whole.
    """
    if decision_cutoff is not None and _as_utc(analysis.pit_cutoff) > _as_utc(decision_cutoff):
        return _future_blocked(analysis)

    annual = _latest_annual(analysis)
    valuation = analysis.valuation
    technicals = analysis.technicals
    piotroski = analysis.piotroski
    drawdown = analysis.derived_metrics.drawdown if analysis.derived_metrics else None
    dilution = tuple(analysis.governance.dilution_events) if analysis.governance else ()
    severe_disclosure = any(row.risk_level in {"RISK", "CRITICAL"} for row in analysis.disclosures)
    capital_risk = bool(dilution or severe_disclosure)

    # Buffett lens: quality, cash conversion, conservative leverage and a non-extreme multiple.
    buffett_hits: list[str] = []
    buffett_missing: list[str] = []
    if piotroski is None or piotroski.coverage < 9:
        buffett_missing.append("full_piotroski_coverage")
    elif piotroski.f_score >= 7:
        buffett_hits.append("piotroski_f_score_gte_7_of_9")
    if annual is None:
        buffett_missing.extend(("annual_financials", "free_cash_flow", "return_on_assets"))
    else:
        if annual.free_cash_flow is None:
            buffett_missing.append("free_cash_flow")
        elif annual.free_cash_flow > 0:
            buffett_hits.append("positive_free_cash_flow")
        if annual.roa_pct is None:
            buffett_missing.append("return_on_assets")
        elif annual.roa_pct >= 5.0:
            buffett_hits.append("roa_gte_5pct")
        if annual.debt_ratio_pct is None:
            buffett_missing.append("debt_ratio")
        elif annual.debt_ratio_pct <= 100.0:
            buffett_hits.append("debt_ratio_lte_100pct")
    if valuation is None or valuation.per is None:
        buffett_missing.append("positive_earnings_multiple")
    elif 0 < valuation.per <= 25.0:
        buffett_hits.append("per_between_0_and_25")
    # These two capabilities are not in CompanyAnalysis today.  Keep them visible instead of
    # inferring a moat from margins or inferring management quality from one year's statements.
    buffett_missing.extend(("durable_moat_evidence", "capital_allocation_history"))
    buffett_counter = ("corporate_action_or_critical_disclosure_risk",) if capital_risk else ()
    buffett_status = (
        STATUS_INSUFFICIENT_DATA if annual is None and piotroski is None
        else STATUS_RESEARCH_WATCH if len(buffett_hits) >= 4 and not capital_risk
        else STATUS_NO_MATCH
    )

    # ARK lens: accounting growth plus price confirmation is only an innovation *proxy*.  Product
    # adoption, R&D intensity and TAM/unit economics remain mandatory missing capabilities.
    ark_hits: list[str] = []
    ark_missing: list[str] = []
    if annual is None or annual.revenue_yoy_pct is None:
        ark_missing.append("annual_revenue_growth")
    elif annual.revenue_yoy_pct >= 20.0:
        ark_hits.append("revenue_growth_gte_20pct")
    if technicals is None or technicals.sma60 is None:
        ark_missing.append("sma60_price_confirmation")
    elif technicals.price > technicals.sma60:
        ark_hits.append("price_above_sma60")
    if annual is None or annual.gross_margin_pct is None:
        ark_missing.append("gross_margin")
    elif annual.gross_margin_pct >= 30.0:
        ark_hits.append("gross_margin_gte_30pct")
    ark_missing.extend(("rd_intensity", "product_adoption", "tam_and_unit_economics"))
    ark_counter = ("corporate_action_or_critical_disclosure_risk",) if capital_risk else ()
    ark_status = (
        STATUS_INSUFFICIENT_DATA if annual is None and technicals is None
        else STATUS_RESEARCH_WATCH if len(ark_hits) >= 2 and not capital_risk
        else STATUS_NO_MATCH
    )

    # Burry lens: a real drawdown plus cheap valuation and surviving fundamentals.  This remains
    # long-only research; a short thesis or borrow availability is never inferred or enabled.
    burry_hits: list[str] = []
    burry_missing: list[str] = []
    if drawdown is None:
        burry_missing.append("lookback_drawdown")
    elif drawdown.drawdown_from_high_pct <= -25.0:
        burry_hits.append("drawdown_from_high_lte_minus_25pct")
    if valuation is None or (valuation.per is None and valuation.pbr is None):
        burry_missing.append("per_or_pbr")
    elif (
        (valuation.per is not None and 0 < valuation.per <= 12.0)
        or (valuation.pbr is not None and 0 < valuation.pbr <= 1.5)
    ):
        burry_hits.append("per_lte_12_or_pbr_lte_1_5")
    if annual is None or annual.free_cash_flow is None:
        burry_missing.append("free_cash_flow")
    elif annual.free_cash_flow > 0:
        burry_hits.append("positive_free_cash_flow")
    if piotroski is None or piotroski.coverage < 7:
        burry_missing.append("piotroski_survival_check")
    elif piotroski.f_score >= 5:
        burry_hits.append("piotroski_f_score_gte_5")
    burry_counter = ("corporate_action_or_critical_disclosure_risk",) if capital_risk else ()
    burry_status = (
        STATUS_INSUFFICIENT_DATA if drawdown is None and valuation is None
        else STATUS_RESEARCH_WATCH if len(burry_hits) >= 3 and not capital_risk
        else STATUS_NO_MATCH
    )

    def assessment(
        sleeve: str, status: str, hits: list[str], expected: int,
        counter: tuple[str, ...], missing: list[str],
    ) -> InvestmentSleeveAssessment:
        return InvestmentSleeveAssessment(
            sleeve=sleeve,
            status=status,
            score=_score(len(hits), expected),
            observed_signals=tuple(hits),
            counter_evidence=counter,
            missing_capabilities=tuple(dict.fromkeys(missing)),
            source_analysis_revision=analysis.revision,
            source_pit_cutoff=analysis.pit_cutoff,
        )

    return (
        assessment(SLEEVE_BUFFETT_CORE, buffett_status, buffett_hits, 5,
                   buffett_counter, buffett_missing),
        assessment(SLEEVE_ARK_INNOVATION, ark_status, ark_hits, 3,
                   ark_counter, ark_missing),
        assessment(SLEEVE_BURRY_CONTRARIAN, burry_status, burry_hits, 4,
                   burry_counter, burry_missing),
    )


__all__ = [
    "SLEEVE_ARK_INNOVATION",
    "SLEEVE_BUFFETT_CORE",
    "SLEEVE_BURRY_CONTRARIAN",
    "STATUS_FUTURE_DATA_BLOCKED",
    "STATUS_INSUFFICIENT_DATA",
    "STATUS_NO_MATCH",
    "STATUS_RESEARCH_WATCH",
    "InvestmentSleeveAssessment",
    "classify_investment_sleeves",
]
