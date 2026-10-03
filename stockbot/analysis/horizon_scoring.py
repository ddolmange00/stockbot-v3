"""Deterministic, horizon-specific research scores for one ``CompanyAnalysis``.

The three horizons intentionally do not roll up into one number.  Intraday needs a fresh
session-aware quote and liquidity evidence, swing needs price structure and participation, while
long-term needs accounting quality and balance-sheet coverage.  Missing evidence reduces coverage;
it never becomes a neutral score.  These are transparent research priors and are not order inputs.
"""
from __future__ import annotations

from collections.abc import Mapping, Sequence
from datetime import UTC, date, datetime
from itertools import pairwise
from typing import Any
from zoneinfo import ZoneInfo

from stockbot.analysis.filing_intelligence import (
    FILING_DIGEST_PROMPT_REVISION,
    FILING_EXTRACTION_REVISION,
    deterministic_filing_gate,
    filing_finding_assessment,
    filing_finding_risk_rank,
    filing_sector_key,
)
from stockbot.shared.contracts.company_analysis import CompanyAnalysis, FinancialPeriod

SCHEMA_VERSION = "horizon_decision_scores.v2"
AUTHORITY = "RESEARCH_ONLY_THEORY_PRIOR_NOT_EXECUTION"

STATUS_SCORED = "SCORED"
STATUS_INSUFFICIENT_DATA = "INSUFFICIENT_DATA"
STATUS_BLOCKED = "BLOCKED"
STATUS_FUTURE_DATA_BLOCKED = "FUTURE_DATA_BLOCKED"

_GRADE_A = 80.0
_GRADE_B = 60.0


def _mapping(value: object) -> Mapping[str, Any]:
    return value if isinstance(value, Mapping) else {}


def _number(value: object) -> float | None:
    if isinstance(value, bool):
        return None
    if isinstance(value, str):
        normalized = value.strip().replace(",", "")
        if not normalized:
            return None
        try:
            number = float(normalized)
        except ValueError:
            return None
    elif isinstance(value, (int, float)):
        number = float(value)
    else:
        return None
    return number if number == number and abs(number) != float("inf") else None


def _positive_number(value: object) -> float | None:
    number = _number(value)
    return number if number is not None and number > 0 else None


def _utc(value: object) -> datetime | None:
    if not isinstance(value, str):
        return None
    try:
        parsed = datetime.fromisoformat(value.replace("Z", "+00:00"))
    except ValueError:
        return None
    if parsed.tzinfo is None or parsed.utcoffset() is None:
        return None
    return parsed.astimezone(UTC)


def _latest_periods(
    analysis: CompanyAnalysis, period_type: str,
) -> list[FinancialPeriod]:
    rows = [row for row in analysis.financial_periods if row.period_type == period_type]
    return sorted(
        rows,
        key=lambda row: (row.fiscal_year, row.fiscal_quarter or 0, row.period),
        reverse=True,
    )


def _axis(
    score: float | None,
    weight: float,
    *,
    evidence: Sequence[str] = (),
    missing: Sequence[str] = (),
) -> dict[str, Any]:
    return {
        "score": None if score is None else round(max(0.0, min(100.0, score)), 1),
        "weight": weight,
        "evidence": list(dict.fromkeys(str(item) for item in evidence if str(item))),
        "missing": list(dict.fromkeys(str(item) for item in missing if str(item))),
    }


def _grade(score: float) -> str:
    if score >= _GRADE_A:
        return "A"
    if score >= _GRADE_B:
        return "B"
    return "C"


def _finalize(
    *,
    horizon: str,
    axes: Mapping[str, Mapping[str, Any]],
    minimum_coverage: float,
    grade_a_coverage: float = 0.75,
    hard_gates: Sequence[str] = (),
    eligibility_gates: Sequence[str] = (),
    caps: Sequence[Mapping[str, Any]] = (),
    warnings: Sequence[str] = (),
) -> dict[str, Any]:
    total_weight = sum(float(row["weight"]) for row in axes.values())
    observed = [row for row in axes.values() if row.get("score") is not None]
    observed_weight = sum(float(row["weight"]) for row in observed)
    coverage = observed_weight / total_weight if total_weight else 0.0
    base_score = (
        sum(float(row["score"]) * float(row["weight"]) for row in observed)
        / observed_weight
        if observed_weight else None
    )
    normalized_caps = [
        {"max_score": float(row["max_score"]), "reason": str(row["reason"])}
        for row in caps
        if _number(row.get("max_score")) is not None and str(row.get("reason") or "")
    ]
    cap_value = min((row["max_score"] for row in normalized_caps), default=100.0)
    gates = list(dict.fromkeys(str(item) for item in hard_gates if str(item)))
    eligibility = list(dict.fromkeys(str(item) for item in eligibility_gates if str(item)))
    status = STATUS_SCORED
    score: float | None = base_score
    grade: str | None = None
    if gates:
        status = STATUS_BLOCKED
        score = None
    elif eligibility or base_score is None or coverage < minimum_coverage:
        status = STATUS_INSUFFICIENT_DATA
        score = None
    else:
        score = min(base_score, cap_value)
        if coverage < grade_a_coverage:
            score = min(score, _GRADE_A - 0.1)
            normalized_caps.append({
                "max_score": _GRADE_A - 0.1,
                "reason": "GRADE_A_REQUIRES_BROADER_INDEPENDENT_EVIDENCE",
            })
        score = round(score, 1)
        grade = _grade(score)
    missing = [
        item
        for row in axes.values()
        for item in row.get("missing", ())
        if isinstance(item, str) and item
    ]
    return {
        "horizon": horizon,
        "status": status,
        "score": score,
        "grade": grade,
        "coverage": round(coverage, 3),
        "minimum_coverage": minimum_coverage,
        "axes": dict(axes),
        "hard_gates": gates,
        "eligibility_gates": eligibility,
        "caps": normalized_caps,
        "warnings": list(dict.fromkeys(str(item) for item in warnings if str(item))),
        "missing_evidence": list(dict.fromkeys(missing)),
    }


def _price_receipt(
    analysis: CompanyAnalysis, context: Mapping[str, Any] | None,
) -> dict[str, Any]:
    raw = _mapping(context)
    receipt = _mapping(raw.get("price_receipt"))
    if not receipt:
        subject = _mapping(raw.get("subject_contract"))
        receipt = _mapping(subject.get("price_receipt"))
    if receipt:
        return dict(receipt)
    snapshot = analysis.market_snapshot
    if snapshot is None:
        return {}
    return {
        "value": snapshot.price,
        "as_of": snapshot.price_as_of,
        "source": snapshot.price_source or "company_analysis.market_snapshot",
        "session": snapshot.price_session,
        "expected_session": snapshot.expected_session,
        "status": snapshot.price_status or "ANALYSIS_SNAPSHOT",
        "stale": True,
    }


def _session_gap(
    analysis: CompanyAnalysis, receipt: Mapping[str, Any],
) -> float | None:
    current = _positive_number(receipt.get("value"))
    snapshot = analysis.market_snapshot
    if current is None or snapshot is None:
        return None
    reference = (
        _positive_number(receipt.get("regular_close"))
        or snapshot.regular_close
        or snapshot.price
    )
    if reference <= 0:
        return None
    return round((current / reference - 1.0) * 100.0, 2)


def _filing_risk(analysis: CompanyAnalysis) -> tuple[dict[str, Any], int | None, list[str]]:
    rows = [row.to_dict() for row in analysis.disclosures]
    gate = deterministic_filing_gate(rows, as_of=analysis.pit_cutoff)
    strongest: int | None = None
    evidence: list[str] = []
    for disclosure in analysis.disclosures:
        for finding in disclosure.findings:
            assessment = filing_finding_assessment(finding)
            rank = filing_finding_risk_rank(finding)
            if rank and (strongest is None or rank > strongest):
                strongest = rank
            elif strongest is None and assessment["confirmation_status"] == "RESOLVED":
                strongest = 1
            if rank >= 3:
                evidence.append(f"risk_rank={rank}:{finding.category}:{finding.finding_id}")
    return gate, strongest, evidence[:8]


def _filing_surface(analysis: CompanyAnalysis) -> dict[str, Any]:
    """Persist the producer's assessment, never rewrite the original filing or AI memo."""
    items: list[dict[str, Any]] = []
    for disclosure in analysis.disclosures:
        findings = [
            {**finding.to_dict(), "original_category": finding.category,
             **filing_finding_assessment(finding)}
            for finding in disclosure.findings
        ]
        ranked = [(filing_finding_risk_rank(finding), row["risk_level"])
                  for finding, row in zip(disclosure.findings, findings, strict=True)]
        adverse = max(ranked, default=(0, None), key=lambda pair: pair[0])
        digest = disclosure.llm_digest
        current = bool(
            digest is not None and digest.prompt_revision == FILING_DIGEST_PROMPT_REVISION
            and set(digest.cited_finding_ids) <= {finding.finding_id for finding in disclosure.findings}
        )
        items.append({
            "receipt_no": disclosure.receipt_no,
            "source_revision": disclosure.source_revision,
            "findings": findings,
            "risk_level": adverse[1] if adverse[0] else (
                disclosure.risk_level if disclosure.deterministic_block_reasons else None
            ),
            "original_risk_level": disclosure.risk_level,
            "deterministic_block_reasons": list(disclosure.deterministic_block_reasons),
            "summary_status": "CURRENT" if current else "STALE_FACTS_OR_POLICY" if digest else "NOT_GENERATED",
            "summary": digest.to_dict() if current and digest is not None else None,
        })
    return {"schema_version": "filing_surface.v1", "assessment_revision": FILING_EXTRACTION_REVISION,
            "digest_prompt_revision": FILING_DIGEST_PROMPT_REVISION,
            "analysis_id": analysis.analysis_id, "items": items}


def _trend_axis(
    analysis: CompanyAnalysis, decision_price: float | None,
) -> dict[str, Any]:
    tech = analysis.technicals
    if tech is None:
        return _axis(None, 0.30, missing=("technicals",))
    price = decision_price if decision_price is not None and decision_price > 0 else tech.price
    moving = [
        ("sma5", tech.sma5), ("sma20", tech.sma20), ("sma60", tech.sma60),
        ("sma120", tech.sma120), ("sma240", tech.sma240),
    ]
    observed = [(name, value) for name, value in moving if value is not None]
    if len(observed) < 2:
        return _axis(
            None, 0.30, evidence=(f"bar_count={tech.bar_count}",),
            missing=("at_least_two_moving_averages",),
        )
    above = sum(1 for _name, value in observed if price >= value)
    score = 20.0 + 75.0 * above / len(observed)
    ordered = [value for _name, value in observed]
    if len(ordered) >= 3 and all(a >= b for a, b in pairwise(ordered)):
        score += 5.0
    return _axis(
        score, 0.30,
        evidence=(
            f"decision_price={price:g}",
            f"above_moving_averages={above}/{len(observed)}",
            f"bar_count={tech.bar_count}",
        ),
        missing=(name for name, value in moving if value is None),
    )


def _intraday_axes(
    analysis: CompanyAnalysis,
    context: Mapping[str, Any] | None,
    receipt: Mapping[str, Any],
    filing_rank: int | None,
) -> tuple[dict[str, dict[str, Any]], list[str], list[dict[str, Any]], list[str]]:
    candidate = _mapping(_mapping(context).get("candidate_context"))
    price = _positive_number(receipt.get("value"))
    stale = receipt.get("stale") is not False
    session = str(receipt.get("session") or "UNKNOWN")
    expected = str(receipt.get("expected_session") or "")
    price_ok = price is not None and not stale
    price_axis = _axis(
        95.0 if price_ok and (not expected or session == expected) else (75.0 if price_ok else None),
        0.25,
        evidence=(
            f"price={price:g}" if price is not None else "",
            f"session={session}",
            f"expected_session={expected}" if expected else "",
            f"source={receipt.get('source')}" if receipt.get("source") else "",
        ),
        missing=(() if price_ok else ("fresh_session_aware_price",)),
    )

    trade_value = _positive_number(candidate.get("trade_value"))
    volume = _positive_number(candidate.get("volume"))
    capture_price = _positive_number(candidate.get("capture_price"))
    capture_volume = _positive_number(candidate.get("capture_volume"))
    if trade_value is None and capture_price is not None and capture_volume is not None:
        trade_value = capture_price * capture_volume
    if volume is None:
        volume = capture_volume
    market = analysis.identity.market.upper()
    if trade_value is not None and trade_value > 0:
        # Transparent priors, not universal exchange truth: KR is KRW, US is USD.
        thresholds = (20_000_000_000.0, 5_000_000_000.0, 1_000_000_000.0)
        if market == "US":
            thresholds = (20_000_000.0, 5_000_000.0, 1_000_000.0)
        liquidity_score = (
            95.0 if trade_value >= thresholds[0]
            else 80.0 if trade_value >= thresholds[1]
            else 60.0 if trade_value >= thresholds[2]
            else 35.0
        )
        liquidity = _axis(
            liquidity_score, 0.30,
            evidence=(f"trade_value={trade_value:g}", f"market={market}"),
        )
    elif volume is not None and volume > 0:
        liquidity = _axis(
            50.0, 0.30, evidence=(f"volume={volume:g}",),
            missing=("trade_value_for_comparable_liquidity",),
        )
    else:
        liquidity = _axis(None, 0.30, missing=("intraday_trade_value_or_volume",))

    tech = analysis.technicals
    if tech is None or price is None:
        timing = _axis(None, 0.25, missing=("technicals_and_fresh_price",))
    else:
        components: list[float] = []
        evidence: list[str] = []
        if tech.sma5 is not None:
            components.append(80.0 if price >= tech.sma5 else 35.0)
            evidence.append(f"price_vs_sma5_pct={(price / tech.sma5 - 1) * 100:.2f}")
        if tech.sma20 is not None:
            components.append(75.0 if price >= tech.sma20 else 35.0)
            evidence.append(f"price_vs_sma20_pct={(price / tech.sma20 - 1) * 100:.2f}")
        if tech.rsi14 is not None:
            rsi_score = 85.0 if 45 <= tech.rsi14 <= 68 else 60.0 if 30 <= tech.rsi14 <= 75 else 25.0
            components.append(rsi_score)
            evidence.append(f"rsi14={tech.rsi14:g}")
        approach = _mapping(candidate.get("approach_facts"))
        rvol = _positive_number(approach.get("rvol"))
        if rvol is not None:
            components.append(
                90.0 if rvol >= 2.0 else 75.0 if rvol >= 1.2 else 55.0 if rvol >= 0.8 else 25.0
            )
            evidence.append(f"candidate_rvol={rvol:g}")
        buy_strength = _number(approach.get("buy_strength_pct"))
        if buy_strength is not None and 0 <= buy_strength <= 100:
            components.append(
                85.0 if buy_strength >= 60 else 65.0 if buy_strength >= 50 else 35.0
            )
            evidence.append(f"buy_strength_pct={buy_strength:g}")
        timing = _axis(
            sum(components) / len(components) if components else None,
            0.25,
            evidence=evidence,
            missing=(() if components else ("sma5_sma20_or_rsi14",)),
        )

    candidate_score = _number(candidate.get("intraday_potential_score"))
    if candidate_score is None:
        candidate_score = _number(candidate.get("context_score"))
    if candidate_score is None:
        candidate_score = _number(candidate.get("score"))
    risk_score = None if filing_rank is None else (
        75.0 if filing_rank <= 1 else 55.0 if filing_rank == 2 else 30.0
    )
    if candidate_score is not None:
        event_score = max(0.0, min(100.0, candidate_score))
        if risk_score is not None:
            event_score = (event_score + risk_score) / 2.0
        event_evidence = (f"candidate_context_score={candidate_score:g}", f"filing_risk_rank={filing_rank}")
    elif analysis.news or analysis.disclosures:
        event_score = risk_score
        event_evidence = (f"filing_risk_rank={filing_rank}", f"news_count={len(analysis.news)}")
    else:
        event_score = None
        event_evidence = ()
    event_risk = _axis(
        event_score, 0.20, evidence=event_evidence,
        missing=(
            (() if event_score is not None else ("candidate_catalyst_or_filing_evidence",))
            + (() if filing_rank is not None else ("filing_risk_assessment",))
        ),
    )

    gates: list[str] = []
    caps: list[dict[str, Any]] = []
    warnings: list[str] = []
    if not price_ok:
        gates.append("FRESH_SESSION_PRICE_REQUIRED")
    if trade_value is None and volume is None:
        gates.append("INTRADAY_LIQUIDITY_EVIDENCE_REQUIRED")
    if timing.get("score") is None:
        gates.append("INTRADAY_TIMING_EVIDENCE_REQUIRED")
    risk_flags = {
        str(item) for item in (candidate.get("risk_flags") or ())
        if isinstance(item, str)
    }
    if risk_flags & {"low_liquidity", "wide_spread"}:
        caps.append({"max_score": 59.9, "reason": "CANDIDATE_LIQUIDITY_OR_SPREAD_RISK"})
    if "thin_float" in risk_flags:
        caps.append({"max_score": 79.9, "reason": "THIN_FLOAT_GAP_RISK"})
    if tech is not None and price is not None and tech.atr14 is not None:
        atr_pct = tech.atr14 / price * 100.0
        warnings.append(f"atr14_pct={atr_pct:.2f}")
        if atr_pct >= 12.0:
            caps.append({"max_score": 59.9, "reason": "EXTREME_ATR_RELATIVE_TO_PRICE"})
    return ({
        "price_integrity": price_axis,
        "liquidity": liquidity,
        "timing": timing,
        "event_and_filing_risk": event_risk,
    }, gates, caps, warnings)


def _swing_axes(
    analysis: CompanyAnalysis,
    context: Mapping[str, Any] | None,
    decision_price: float | None,
    filing_rank: int | None,
) -> dict[str, dict[str, Any]]:
    trend = _trend_axis(analysis, decision_price)
    tech = analysis.technicals
    if tech is None:
        momentum = _axis(None, 0.20, missing=("technicals",))
    else:
        components: list[float] = []
        evidence: list[str] = []
        if tech.rsi14 is not None:
            components.append(85.0 if 45 <= tech.rsi14 <= 68 else 60.0 if 30 <= tech.rsi14 <= 75 else 25.0)
            evidence.append(f"rsi14={tech.rsi14:g}")
        if tech.realized_vol_annual_pct is not None:
            components.append(
                85.0 if tech.realized_vol_annual_pct <= 35
                else 65.0 if tech.realized_vol_annual_pct <= 60 else 30.0
            )
            evidence.append(f"realized_vol_annual_pct={tech.realized_vol_annual_pct:g}")
        if decision_price is not None and tech.high_252 is not None and tech.low_252 is not None:
            span = tech.high_252 - tech.low_252
            if span > 0:
                position = (decision_price - tech.low_252) / span
                components.append(80.0 if 0.45 <= position <= 0.90 else 55.0 if 0.20 <= position <= 1.0 else 30.0)
                evidence.append(f"position_in_252d_range={position:.3f}")
        candidate = _mapping(_mapping(context).get("candidate_context"))
        swing_score = _number(candidate.get("swing_context_score"))
        if swing_score is not None:
            components.append(max(0.0, min(100.0, swing_score)))
            evidence.append(f"candidate_swing_context_score={swing_score:g}")
        momentum = _axis(
            sum(components) / len(components) if components else None,
            0.20, evidence=evidence,
            missing=(() if components else ("rsi_volatility_or_252d_range",)),
        )

    flow = analysis.investor_flow
    context_flow = _mapping(_mapping(_mapping(context).get("company_context")).get("flow"))
    flow_parts: list[float] = []
    flow_evidence: list[str] = []
    flow_missing: list[str] = []
    if flow is not None and flow.rows:
        flow_as_of = _utc(flow.as_of)
        analysis_cutoff = _utc(analysis.pit_cutoff)
        local_day = flow_as_of.astimezone(ZoneInfo("Asia/Seoul")).date().isoformat() if flow_as_of else None
        visible = [
            row for row in flow.rows
            if analysis.identity.market == "KR" and local_day is not None and row.date < local_day
            and analysis_cutoff is not None and flow_as_of is not None and flow_as_of <= analysis_cutoff
        ]
        recent = sorted(visible, key=lambda row: row.date, reverse=True)[:5]
        # Partial actors/dates are missing evidence, never a fabricated zero net purchase.
        quantities = [
            foreign + institution for row in recent
            if (foreign := row.foreign_net_qty) is not None
            and (institution := row.institution_net_qty) is not None
        ]
        if len(recent) == 5 and len(quantities) == 5:
            total = sum(quantities)
            flow_parts.append(80.0 if total > 0 else 35.0 if total < 0 else 50.0)
            flow_evidence.extend((
                f"recent5_observations_foreign_plus_institution_net_qty={total:g}",
                f"flow_source_revision={flow.source_revision}", f"flow_as_of={flow.as_of}",
                f"flow_window={recent[-1].date}/{recent[0].date}", "flow_qty_unit=SHARES",
                "flow_projection_revision=analysis_settled_flow.v1",
            ))
            flow_missing.append("trading_session_coverage_not_verified")
        else:
            flow_missing.append("five_complete_foreign_and_institution_observations")
    else:
        flow_missing.append("investor_flow")
    rs = _number(context_flow.get("rs"))
    if rs is not None:
        flow_parts.append(max(0.0, min(100.0, rs)))
        flow_evidence.append(f"sector_rs={rs:g}")
    else:
        flow_missing.append("sector_relative_strength")
    participation = _axis(
        sum(flow_parts) / len(flow_parts) if flow_parts else None,
        0.20, evidence=flow_evidence,
        missing=flow_missing,
    )

    annual = _latest_periods(analysis, "ANNUAL")
    latest = annual[0] if annual else None
    fundamental_parts: list[float] = []
    fundamental_evidence: list[str] = []
    if latest is not None and latest.revenue_yoy_pct is not None:
        fundamental_parts.append(max(10.0, min(95.0, 50.0 + latest.revenue_yoy_pct)))
        fundamental_evidence.append(f"annual_revenue_yoy_pct={latest.revenue_yoy_pct:g}")
    if latest is not None and latest.operating_profit_yoy_pct is not None:
        fundamental_parts.append(max(10.0, min(95.0, 50.0 + latest.operating_profit_yoy_pct / 2.0)))
        fundamental_evidence.append(f"annual_operating_profit_yoy_pct={latest.operating_profit_yoy_pct:g}")
    fundamentals = _axis(
        sum(fundamental_parts) / len(fundamental_parts) if fundamental_parts else None,
        0.15, evidence=fundamental_evidence,
        missing=(() if fundamental_parts else ("annual_growth_rates",)),
    )
    risk = _axis(
        None if filing_rank is None else (
            90.0 if filing_rank <= 1 else 65.0 if filing_rank == 2 else 25.0
        ),
        0.15, evidence=(f"filing_risk_rank={filing_rank}",),
        missing=(() if filing_rank is not None else ("filing_risk_assessment",)),
    )
    return {
        "trend_structure": trend,
        "momentum_and_volatility": momentum,
        "participation_and_relative_strength": participation,
        "fundamental_catalyst": fundamentals,
        "filing_risk_resilience": risk,
    }


def _long_term_axes(
    analysis: CompanyAnalysis, filing_rank: int | None,
) -> tuple[dict[str, dict[str, Any]], list[dict[str, Any]]]:
    annual = _latest_periods(analysis, "ANNUAL")
    latest = annual[0] if annual else None
    quality_parts: list[float] = []
    quality_evidence: list[str] = []
    quality_missing: list[str] = []
    if analysis.piotroski is not None and analysis.piotroski.coverage >= 6:
        # Coverage is not the denominator: 1/1 is a lower bound, not a perfect F-Score.
        quality_parts.append(analysis.piotroski.f_score / 9.0 * 100.0)
        quality_evidence.append(
            f"piotroski={analysis.piotroski.f_score}/{analysis.piotroski.coverage}"
        )
        if analysis.piotroski.coverage < 9:
            quality_missing.append("piotroski_unobserved_components")
    elif analysis.piotroski is not None:
        quality_missing.append("piotroski_coverage_below_6_of_9")
    if latest is not None and latest.free_cash_flow is not None:
        quality_parts.append(85.0 if latest.free_cash_flow > 0 else 20.0)
        quality_evidence.append(f"free_cash_flow={latest.free_cash_flow:g}")
    if latest is not None and latest.roa_pct is not None:
        quality_parts.append(max(10.0, min(95.0, 50.0 + latest.roa_pct * 5.0)))
        quality_evidence.append(f"roa_pct={latest.roa_pct:g}")
    if latest is not None and latest.operating_cash_flow is not None and latest.net_income not in {None, 0}:
        conversion = latest.operating_cash_flow / abs(latest.net_income)
        quality_parts.append(90.0 if conversion >= 1.0 else 65.0 if conversion >= 0.6 else 25.0)
        quality_evidence.append(f"ocf_to_abs_net_income={conversion:.3f}")
    quality = _axis(
        sum(quality_parts) / len(quality_parts) if quality_parts else None,
        0.25, evidence=quality_evidence,
        missing=(
            quality_missing
            if quality_parts else (*quality_missing, "piotroski_fcf_roa_or_cash_conversion")
        ),
    )

    growth_parts: list[float] = []
    growth_evidence: list[str] = []
    if latest is not None:
        for name, value in (
            ("revenue_yoy_pct", latest.revenue_yoy_pct),
            ("operating_profit_yoy_pct", latest.operating_profit_yoy_pct),
            ("net_income_yoy_pct", latest.net_income_yoy_pct),
        ):
            if value is not None:
                growth_parts.append(max(5.0, min(95.0, 50.0 + value / 2.0)))
                growth_evidence.append(f"{name}={value:g}")
    comparable_annual = [
        row for row in annual[:5]
        if latest is not None
        and row.statement_scope == latest.statement_scope
        and row.currency == latest.currency and row.unit == latest.unit
    ]
    revenue_rows = [
        row for row in comparable_annual
        if row.revenue is not None and row.revenue > 0
    ]
    if len(revenue_rows) >= 3:
        newest, oldest = revenue_rows[0], revenue_rows[-1]
        years = newest.fiscal_year - oldest.fiscal_year
        if years > 0 and newest.revenue is not None and oldest.revenue is not None:
            cagr = ((newest.revenue / oldest.revenue) ** (1.0 / years) - 1.0) * 100.0
            ordered = list(reversed(revenue_rows))
            positive_steps = sum(
                1 for left, right in pairwise(ordered)
                if right.revenue is not None and left.revenue is not None
                and right.revenue >= left.revenue
            )
            consistency = positive_steps / max(1, len(ordered) - 1)
            growth_parts.append(max(5.0, min(95.0, 50.0 + cagr * 1.5)))
            growth_parts.append(25.0 + 70.0 * consistency)
            growth_evidence.extend((
                f"annual_revenue_cagr_pct={cagr:.2f}",
                f"nondeclining_revenue_years={positive_steps}/{len(ordered) - 1}",
            ))
    growth = _axis(
        sum(growth_parts) / len(growth_parts) if growth_parts else None,
        0.20, evidence=growth_evidence,
        missing=(() if growth_parts else ("annual_growth_rates",)),
    )

    balance_parts: list[float] = []
    balance_evidence: list[str] = []
    sector_key = filing_sector_key(analysis.identity.sector, analysis.identity.industry)
    if sector_key == "FINANCE":
        if (
            latest is not None and latest.total_assets not in {None, 0}
            and latest.total_equity is not None
        ):
            equity_assets = latest.total_equity / latest.total_assets * 100.0
            balance_parts.append(85.0 if equity_assets >= 10 else 65.0 if equity_assets >= 7 else 30.0)
            balance_evidence.append(f"financial_equity_to_assets_pct={equity_assets:.2f}")
    else:
        if latest is not None and latest.debt_ratio_pct is not None:
            debt_score = 90.0 if latest.debt_ratio_pct <= 80 else 70.0 if latest.debt_ratio_pct <= 150 else 35.0
            balance_parts.append(debt_score)
            balance_evidence.append(f"debt_ratio_pct={latest.debt_ratio_pct:g}")
        if latest is not None and latest.current_ratio_pct is not None:
            current_score = 90.0 if latest.current_ratio_pct >= 150 else 70.0 if latest.current_ratio_pct >= 100 else 30.0
            balance_parts.append(current_score)
            balance_evidence.append(f"current_ratio_pct={latest.current_ratio_pct:g}")
        if latest is not None and latest.net_debt is not None:
            balance_parts.append(85.0 if latest.net_debt <= 0 else 55.0)
            balance_evidence.append(f"net_debt={latest.net_debt:g}")
    balance = _axis(
        sum(balance_parts) / len(balance_parts) if balance_parts else None,
        0.20, evidence=balance_evidence,
        missing=(() if balance_parts else ("debt_current_ratio_or_net_debt",)),
    )

    valuation_parts: list[float] = []
    valuation_evidence: list[str] = []
    if analysis.valuation is not None:
        per = analysis.valuation.per
        pbr = analysis.valuation.pbr
        if per is not None:
            valuation_parts.append(
                10.0 if per <= 0 else 90.0 if per <= 12 else 75.0 if per <= 20
                else 50.0 if per <= 35 else 25.0
            )
            valuation_evidence.append(f"per={per:g}")
        if pbr is not None:
            valuation_parts.append(
                10.0 if pbr <= 0 else 90.0 if pbr <= 1.2 else 75.0 if pbr <= 2.5
                else 45.0 if pbr <= 5 else 25.0
            )
            valuation_evidence.append(f"pbr={pbr:g}")
    valuation = _axis(
        sum(valuation_parts) / len(valuation_parts) if valuation_parts else None,
        0.15, evidence=valuation_evidence,
        missing=(() if valuation_parts else ("positive_per_or_pbr",)),
    )

    governance = analysis.governance
    cutoff = _utc(analysis.pit_cutoff)
    cutoff_date = cutoff.date() if cutoff is not None else None

    def recent(value: str, days: int = 730) -> bool:
        if cutoff_date is None:
            return False
        try:
            event_date = date.fromisoformat(value)
        except ValueError:
            return False
        age = (cutoff_date - event_date).days
        return 0 <= age <= days

    dilution = tuple(
        row for row in (governance.dilution_events if governance is not None else ())
        if recent(row.filed_date)
    )
    dilution_proxies = tuple(
        row for row in (governance.dilution_proxies if governance is not None else ())
        if recent(row.filed_date)
    )
    repurchases = tuple(
        row for row in (governance.repurchase_periods if governance is not None else ())
        if recent(row.filed_date)
    )
    material_dilution = any(
        row.refix or (row.shares_vs_total_pct or 0.0) >= 5.0 for row in dilution
    ) or any(row.dilution_pct >= 5.0 for row in dilution_proxies)
    dilution_present = bool(dilution or dilution_proxies)
    capital_score = None if governance is None else (
        20.0 if material_dilution else 40.0 if dilution_present else 85.0 if repurchases else 60.0
    )
    capital = _axis(
        capital_score, 0.10,
        evidence=(
            f"recent_dilution_events={len(dilution)}" if governance is not None else "",
            f"recent_dilution_proxies={len(dilution_proxies)}" if governance is not None else "",
            f"recent_repurchase_periods={len(repurchases)}" if governance is not None else "",
        ),
        missing=(() if governance is not None else ("governance_and_capital_events",)),
    )

    business_score = None
    business_evidence: list[str] = []
    if analysis.business_facts or filing_rank is not None:
        business_score = 65.0 if filing_rank is None or filing_rank <= 1 else 45.0 if filing_rank == 2 else 20.0
        business_evidence.extend((
            f"business_facts={len(analysis.business_facts)}",
            f"disclosures={len(analysis.disclosures)}",
            f"filing_risk_rank={filing_rank}",
        ))
    business = _axis(
        business_score, 0.10, evidence=business_evidence,
        missing=(() if business_score is not None else ("business_or_filing_evidence",)),
    )
    caps: list[dict[str, Any]] = []
    if material_dilution:
        caps.append({"max_score": 59.9, "reason": "RECENT_MATERIAL_DILUTION_OR_REFIX"})
    elif dilution_present:
        caps.append({"max_score": 79.9, "reason": "RECENT_DILUTION_REQUIRES_CAPITAL_RAISE_REVIEW"})
    if filing_rank is not None and filing_rank >= 4:
        caps.append({"max_score": 59.9, "reason": "CRITICAL_EXTRACTIVE_FILING_FINDING"})
    return ({
        "financial_quality": quality,
        "growth_durability": growth,
        "balance_sheet": balance,
        "valuation": valuation,
        "capital_allocation": capital,
        "business_and_filing_evidence": business,
    }, caps)


def build_horizon_decision_scores(
    analysis: CompanyAnalysis,
    *,
    context: Mapping[str, Any] | None = None,
    decision_cutoff: str | None = None,
) -> dict[str, Any]:
    """Return independent intraday, swing and long-term score receipts.

    A future point-in-time analysis is rejected as a whole.  Explicit deterministic filing blocks
    take precedence over weighted scores.  A large verified extended-session gap is treated as a
    current risk fact and caps short-horizon grades; it is not hidden behind the regular close.
    """
    cutoff = _utc(decision_cutoff) if decision_cutoff is not None else None
    analysis_cutoff = _utc(analysis.pit_cutoff)
    if decision_cutoff is not None and (
        cutoff is None or analysis_cutoff is None or analysis_cutoff > cutoff
    ):
        blocked = {
            horizon: {
                "horizon": horizon,
                "status": STATUS_FUTURE_DATA_BLOCKED,
                "score": None,
                "grade": None,
                "coverage": 0.0,
                "minimum_coverage": minimum,
                "axes": {},
                "hard_gates": ["ANALYSIS_PIT_AFTER_DECISION_CUTOFF"],
                "eligibility_gates": [],
                "caps": [],
                "warnings": [],
                "missing_evidence": [],
            }
            for horizon, minimum in (("INTRADAY", 0.75), ("SWING", 0.60), ("LONG_TERM", 0.60))
        }
        return {
            "schema_version": SCHEMA_VERSION,
            "analysis_id": analysis.analysis_id,
            "analysis_revision": analysis.revision,
            "pit_cutoff": analysis.pit_cutoff,
            "decision_cutoff": decision_cutoff,
            "scores": blocked,
            "aggregation_rule": "NO_CROSS_HORIZON_OVERALL_SCORE",
            "authority": AUTHORITY,
        }

    receipt = _price_receipt(analysis, context)
    decision_price = _number(receipt.get("value"))
    filing_gate, filing_rank, filing_evidence = _filing_risk(analysis)
    common_gates = list(filing_gate.get("reasons") or ()) if filing_gate.get("hard_block") else []
    intra_axes, intra_gates, intra_caps, intra_warnings = _intraday_axes(
        analysis, context, receipt, filing_rank,
    )
    swing_axes = _swing_axes(analysis, context, decision_price, filing_rank)
    long_axes, long_caps = _long_term_axes(analysis, filing_rank)

    gap = _session_gap(analysis, receipt)
    if gap is not None:
        intra_warnings.append(f"decision_price_vs_regular_reference_pct={gap:.2f}")
        if gap <= -8.0:
            intra_caps.append({"max_score": 39.9, "reason": "VERIFIED_EXTENDED_SESSION_GAP_DOWN_GTE_8PCT"})
            swing_caps = [{"max_score": 59.9, "reason": "VERIFIED_EXTENDED_SESSION_GAP_DOWN_GTE_8PCT"}]
        elif gap <= -4.0:
            intra_caps.append({"max_score": 59.9, "reason": "VERIFIED_EXTENDED_SESSION_GAP_DOWN_GTE_4PCT"})
            swing_caps = [{"max_score": 79.9, "reason": "VERIFIED_EXTENDED_SESSION_GAP_DOWN_GTE_4PCT"}]
        else:
            swing_caps = []
    else:
        swing_caps = []
    if filing_rank is not None and filing_rank >= 4 and not common_gates:
        intra_caps.append({"max_score": 39.9, "reason": "CRITICAL_EXTRACTIVE_FILING_FINDING"})
        swing_caps.append({"max_score": 59.9, "reason": "CRITICAL_EXTRACTIVE_FILING_FINDING"})

    scores = {
        "INTRADAY": _finalize(
            horizon="INTRADAY", axes=intra_axes, minimum_coverage=0.75,
            hard_gates=common_gates, eligibility_gates=intra_gates, caps=intra_caps,
            warnings=(*intra_warnings, *filing_evidence),
        ),
        "SWING": _finalize(
            horizon="SWING", axes=swing_axes, minimum_coverage=0.60,
            hard_gates=common_gates, caps=swing_caps,
            warnings=filing_evidence,
        ),
        "LONG_TERM": _finalize(
            horizon="LONG_TERM", axes=long_axes, minimum_coverage=0.60,
            hard_gates=common_gates, caps=long_caps,
            warnings=filing_evidence,
        ),
    }
    return {
        "schema_version": SCHEMA_VERSION,
        "analysis_id": analysis.analysis_id,
        "analysis_revision": analysis.revision,
        "pit_cutoff": analysis.pit_cutoff,
        "decision_cutoff": decision_cutoff,
        "price_receipt": dict(receipt),
        "daily_basis": analysis.market_snapshot.daily_basis.to_dict()
        if analysis.market_snapshot is not None and analysis.market_snapshot.daily_basis is not None else None,
        "analysis_reprocessing": analysis.reprocessing.to_dict() if analysis.reprocessing is not None else None,
        "filing_assessments": [
            {
                "receipt_no": disclosure.receipt_no,
                "source_revision": disclosure.source_revision,
                "finding_id": finding.finding_id,
                "source_locator": finding.source_locator,
                **filing_finding_assessment(finding),
            }
            for disclosure in analysis.disclosures for finding in disclosure.findings
        ],
        "filing_risk_status": "UNKNOWN" if filing_rank is None else "ASSESSED",
        "filing_surface": _filing_surface(analysis),
        "scores": scores,
        "aggregation_rule": "NO_CROSS_HORIZON_OVERALL_SCORE",
        "cutoffs": {"A": ">=80", "B": "60-79.9", "C": "<60"},
        "authority": AUTHORITY,
    }


def summarize_horizon_decision_scores(value: object) -> dict[str, Any]:
    """Return the decision-bearing projection without repeating every axis in batch prompts.

    The full score receipt remains persisted in the company facts.  This projection keeps the
    decision and eligibility fields while leaving reproducible axes, warnings and missing-evidence
    detail in the full receipt so the byte-budgeted LLM batches (DK-18 S10-d — batch width is
    decided by bytes, ``_MAX_SCENARIOS`` is only the ceiling) fit more scenarios per sheet.
    """
    horizon = value if isinstance(value, Mapping) else {}
    raw_scores = horizon.get("scores")
    scores = raw_scores if isinstance(raw_scores, Mapping) else {}
    return {
        "schema_version": horizon.get("schema_version"),
        "filing_risk_status": horizon.get("filing_risk_status"),
        "daily_basis": horizon.get("daily_basis"),
        "analysis_reprocessing": horizon.get("analysis_reprocessing"),
        "scores": {
            key: {
                field: row.get(field)
                for field in (
                    "status", "score", "grade", "coverage",
                    "hard_gates", "eligibility_gates", "caps",
                )
            }
            for key, row in scores.items() if isinstance(row, Mapping)
        },
        "aggregation_rule": horizon.get("aggregation_rule"),
        "authority": horizon.get("authority"),
        "projection": (
            "DECISION_FIELDS_ONLY_AXES_WARNINGS_MISSING_RETAINED_IN_FULL_COMPANY_FACTS"
        ),
    }


__all__ = [
    "AUTHORITY",
    "SCHEMA_VERSION",
    "STATUS_BLOCKED",
    "STATUS_FUTURE_DATA_BLOCKED",
    "STATUS_INSUFFICIENT_DATA",
    "STATUS_SCORED",
    "build_horizon_decision_scores",
    "summarize_horizon_decision_scores",
]
