"""Shared, auditable decision packet for company research and position advice.

``CompanyAnalysis`` remains the immutable source of truth.  The packet is a bounded projection for
LLMs: every selected row and every intentional omission has a receipt, and a content hash pins the
exact facts plus the live price overlay.  Order and scenario code never consumes this artifact.
"""
from __future__ import annotations

import hashlib
import json
from collections.abc import Mapping
from pathlib import Path
from typing import TYPE_CHECKING, Any

from stockbot.analysis.analysis_artifact_history import (
    publish_analysis_artifact,
    read_artifact_cache,
)
from stockbot.analysis.company_macro_context import (
    build_company_macro_context,
    macro_input_receipt,
    project_company_macro_context,
    valid_macro_publication_requirement,
)
from stockbot.analysis.company_research_advisor import build_company_research_facts
from stockbot.analysis.financial_comparison import (
    build_financial_comparison,
    flow_receipt_projection,
)
from stockbot.analysis.horizon_scoring import summarize_horizon_decision_scores
from stockbot.shared.contracts.company_analysis import CompanyAnalysis
from stockbot.shared.paths import company_decision_packet_path

if TYPE_CHECKING:
    from stockbot.analysis.company_analysis_store import CompanyAnalysisPublicationPin

SCHEMA_VERSION = "company_decision_packet.v1"
AUTHORITY = "RESEARCH_AND_ADVISORY_ONLY_NOT_EXECUTION"


def _canonical(value: object) -> bytes:
    return json.dumps(
        value, ensure_ascii=False, sort_keys=True, separators=(",", ":"), allow_nan=False,
    ).encode("utf-8")


def _count(value: object) -> int:
    return len(value) if isinstance(value, (list, tuple)) else 0


def _section_receipt(
    name: str,
    value: object,
    *,
    source_count: int | None = None,
    included_count: int | None = None,
    selection: str = "bounded_projection",
) -> dict[str, Any]:
    encoded = _canonical(value)
    included = included_count if included_count is not None else _count(value)
    omitted = None if source_count is None else max(0, source_count - included)
    return {
        "section": name,
        "source_count": source_count,
        "included_count": included,
        "omitted_count": omitted,
        "selection": selection,
        "bytes": len(encoded),
        "sha256": hashlib.sha256(encoded).hexdigest(),
    }


def _position_horizon_view(value: object) -> object:
    return summarize_horizon_decision_scores(value)


def _position_market_flow_view(value: object) -> object:
    flows = value if isinstance(value, Mapping) else {}
    investor = flows.get("investor_flow")
    investor = investor if isinstance(investor, Mapping) else {}
    short = flows.get("short_flow")
    short = short if isinstance(short, Mapping) else {}
    windows = investor.get("window_net_sums")
    windows = windows if isinstance(windows, Mapping) else {}

    def pick(row: object, fields: tuple[str, ...]) -> object:
        return (
            {key: row.get(key) for key in fields if key in row}
            if isinstance(row, Mapping) else None
        )

    latest_investor = (investor.get("rows") or [None])[0]
    latest_sale = (short.get("sale_rows") or [None])[0]
    latest_loan = (short.get("loan_rows") or [None])[0]
    credit = flows.get("credit_balance")
    credit = credit if isinstance(credit, Mapping) else {}
    latest_credit = (credit.get("rows") or [None])[-1]
    result = {
        "investor_flow": {
            "as_of": investor.get("as_of"),
            "window_net_sums": {
                key: pick(value, ("from", "to", "available_rows", "sums"))
                for key, value in windows.items()
            },
            "latest_row": pick(latest_investor, (
                "date", "foreign_net_qty", "individual_net_qty", "institution_net_qty",
                "pension_net_qty",
            )),
        } if investor else None,
        "short_flow": {
            "as_of": short.get("as_of"),
            "latest_sale_row": pick(latest_sale, (
                "date", "short_qty", "short_value", "short_volume_ratio_pct",
                "short_value_ratio_pct", "accum_short_ratio_pct",
            )),
            "latest_loan_row": pick(latest_loan, (
                "date", "new_qty", "redeem_qty", "balance_qty", "balance_change_qty",
                "balance_value",
            )),
        } if short else None,
        "credit_balance": ({
            "as_of": credit.get("as_of"),
            "latest_row": pick(latest_credit, (
                "date", "close", "loan_balance_qty", "loan_balance_amount",
                "loan_balance_ratio_pct", "short_loan_balance_qty",
                "short_loan_balance_ratio_pct",
            )),
            "rows_coverage": {
                "total_rows": len(credit.get("rows") or []),
                "included_rows": 1 if latest_credit is not None else 0,
                "selection": "latest_only_for_position_llm",
            },
        } if credit else None),
    }
    supply = pick(
        flows.get("supply_snapshot"),
        ("as_of", "foreign_ownership_pct", "foreign_limit_exhaustion_pct", "source_revision"),
    )
    short_interest = pick(
        flows.get("short_interest"),
        ("as_of", "short_interest", "short_ratio_pct", "days_to_cover", "source_revision"),
    )
    if supply is not None:
        result["supply_snapshot"] = supply
    if short_interest is not None:
        result["short_interest"] = short_interest
    return {key: child for key, child in result.items() if child is not None}


def _position_company_view(facts: Mapping[str, Any]) -> dict[str, Any]:
    """Use-case projection: same facts, less repeated row detail for the action LLM."""
    consensus = facts.get("consensus")
    consensus = consensus if isinstance(consensus, Mapping) else None
    quality = facts.get("data_quality")
    quality = quality if isinstance(quality, Mapping) else {}
    raw_periods = facts.get("financial_periods")
    periods = raw_periods if isinstance(raw_periods, list) else []
    flow_receipts = facts.get("financial_comparison")
    flow_receipts = flow_receipts.get("input_receipts", []) if isinstance(flow_receipts, Mapping) else []
    periods = [{**row, **flow_receipts[row["comparison_input_index"]]["values"],
                **{key: flow_receipts[row["comparison_input_index"]][key] for key in
                   ("flow_receipt_source", "flow_periods", "flow_derivations") if key in flow_receipts[row["comparison_input_index"]]}}
               if isinstance(row, Mapping) and "comparison_input_index" in row else row for row in periods]
    selected_periods = [next((row for row in periods if isinstance(row, Mapping) and row.get("period_type") == kind), None)
                        for kind in ("ANNUAL", "QUARTERLY")]
    compact_periods = [
        {
            key: row.get(key)
            for key in (
                "period", "period_type", "fiscal_year", "fiscal_quarter", "statement_scope",
                "currency", "unit", "coverage", "income_basis", "cash_flow_basis", "revenue",
                "operating_profit", "net_income", "operating_cash_flow", "free_cash_flow",
                "eps", "roa_pct", "debt_ratio_pct",
                "revenue_yoy_pct", "operating_profit_yoy_pct", "net_income_yoy_pct",
                "flow_receipt_source", "flow_periods", "flow_derivations",
            )
            if row.get(key) is not None
        }
        for row in selected_periods if isinstance(row, Mapping)
    ]
    snapshot = facts.get("market_snapshot")
    snapshot = snapshot if isinstance(snapshot, Mapping) else {}
    filing = facts.get("filing_intelligence")
    filing = filing if isinstance(filing, Mapping) else {}
    filing_rows = filing.get("filings") if isinstance(filing.get("filings"), list) else []
    compact_filings = []
    for row in filing_rows[:3]:
        if not isinstance(row, Mapping):
            continue
        findings = row.get("findings") if isinstance(row.get("findings"), list) else []
        compact_filings.append({
            key: row.get(key)
            for key in (
                "receipt_no", "form_type", "filed_at", "risk_level", "document_status", "title",
            )
            if row.get(key) is not None
        } | {
            "findings": [
                {
                    key: finding.get(key)
                    for key in (
                        "finding_id", "category", "importance", "text", "filing_item",
                        "evidence_basis",
                    )
                    if finding.get(key) is not None
                }
                for finding in findings[:2] if isinstance(finding, Mapping)
            ],
        })
    coverage = filing.get("coverage")
    coverage = coverage if isinstance(coverage, Mapping) else {}
    compact_filing = {
        "coverage": {
            key: coverage.get(key)
            for key in (
                "total_filings", "included_filings", "total_findings", "included_findings",
                "omitted_findings", "selection",
            )
            if coverage.get(key) is not None
        },
        "filings": compact_filings,
        "deterministic_gate": filing.get("deterministic_gate"),
    }
    comparison = facts.get("financial_comparison")
    comparison = comparison if isinstance(comparison, Mapping) else {}
    compact_comparison = {key: comparison.get(key) for key in
        ("schema", "rule_version", "authority", "analysis_id", "pit_cutoff", "status", "status_basis", "limits")}
    compact_comparison["groups"] = [{
        key: group.get(key) for key in ("statement_scope", "currency", "output_unit", "anchor", "ratios", "ttm_input_basis")
    } | {"ttm": {metric: {key: row.get(key) for key in ("value", "status", "reason", "method")}
                 for metric, row in group.get("ttm", {}).items() if isinstance(row, Mapping)}}
        for group in comparison.get("groups", []) if isinstance(group, Mapping)]
    return {
        "financial_comparison": compact_comparison,
        "analysis_lineage": facts.get("analysis_lineage"),
        "identity": {
            key: value
            for key in ("symbol", "market", "name", "sector", "industry")
            if (value := (facts.get("identity") or {}).get(key)) is not None
        } if isinstance(facts.get("identity"), Mapping) else None,
        "financial_periods": compact_periods,
        "market_snapshot": {
            key: snapshot.get(key)
            for key in (
                "price", "price_as_of", "price_currency", "price_session", "expected_session",
                "price_status", "price_source", "regular_close", "bar_revision", "daily_basis", "candidate_source",
            )
            if snapshot.get(key) is not None
        },
        "valuation": facts.get("valuation"),
        "derived_metrics": facts.get("derived_metrics"),
        "piotroski": facts.get("piotroski"),
        "consensus": ({
            key: consensus.get(key)
            for key in (
                "as_of", "window_start", "window_end", "firm_count", "target_price_sample",
                "target_price_avg", "target_price_low", "target_price_high", "latest_date",
                "recommendations", "targets_stale", "target_latest_date",
                "adopted_target_firm_count", "history_target_firm_count",
                "target_oldest_date", "recency_window_days", "target_summary_revision",
            )
        } if consensus else None),
        "ownership_and_capital": facts.get("ownership_and_capital"),
        "market_flows": _position_market_flow_view(facts.get("market_flows")),
        "filing_intelligence": compact_filing,
        "horizon_decision_scores": _position_horizon_view(
            facts.get("horizon_decision_scores")
        ),
        "missing_capabilities": quality.get("missing_capabilities"),
    }


def build_company_decision_packet(
    analysis: CompanyAnalysis,
    *,
    context: Mapping[str, Any] | None = None,
    company_facts: Mapping[str, Any] | None = None,
) -> dict[str, Any]:
    """Build the one packet both LLM advisers must use for company-level evidence."""
    facts = dict(company_facts) if company_facts is not None else build_company_research_facts(
        analysis, context=context,
    )
    lineage = facts.get("analysis_lineage")
    if not isinstance(lineage, Mapping) or lineage.get("analysis_id") != analysis.analysis_id:
        raise ValueError("company decision packet facts must match the exact analysis_id")
    comparison = facts.get("financial_comparison")
    if comparison is not None and _canonical(comparison) != _canonical(build_financial_comparison(analysis)):
        raise ValueError("financial comparison must match the complete immutable analysis inputs")
    for row in facts.get("financial_periods", []):
        if isinstance(row, Mapping) and any(key in row for key in ("flow_receipt_source", "flow_periods", "flow_derivations")):
            matching = [(i, period) for i, period in enumerate(analysis.financial_periods)
                        if all(row.get(key) == getattr(period, key) for key in
                               ("period", "fiscal_year", "fiscal_quarter", "statement_scope", "currency", "unit"))]
            if len(matching) != 1:
                raise ValueError("financial duration reference requires its exact original period")
            i, period = matching[0]
            expected = flow_receipt_projection(period, i)
            if any(row.get(key) != expected.get(key) for key in ("flow_receipt_source", "flow_periods", "flow_derivations")):
                raise ValueError("financial duration metadata differs from immutable source receipt")
        if not isinstance(row, Mapping) or "comparison_input_index" not in row:
            continue
        index = row["comparison_input_index"]
        if (comparison is None or isinstance(index, bool) or not isinstance(index, int)
                or not 0 <= index < len(analysis.financial_periods)):
            raise ValueError("financial flow reference requires its complete immutable input")
        if any(key in row for key in ("revenue", "operating_profit", "net_income", "operating_cash_flow", "free_cash_flow", "interest_paid", "cash_flow_derivation")):
            raise ValueError("financial flow reference cannot also supply replacement flow values")
        source = analysis.financial_periods[index].to_dict()
        if any(row.get(key) != source.get(key) for key in (
            "period", "period_type", "fiscal_year", "fiscal_quarter", "statement_scope", "currency", "unit", "income_basis", "cash_flow_basis",
        )):
            raise ValueError("financial flow reference differs from immutable fiscal input")
    macro = facts.get("company_macro_context")
    original_macro = None
    if isinstance(macro, Mapping):
        inputs = context.get("macro_inputs") if isinstance(context, Mapping) else None
        if not isinstance(inputs, Mapping):
            raise ValueError("company macro review must match the immutable company and PIT macro inputs")
        original_macro = build_company_macro_context(analysis, inputs, candidate_inputs=context.get("candidate_inputs"))
        if macro.get("status") == "OMITTED_PROMPT_BUDGET":
            if (macro.get("source_block_sha256") != hashlib.sha256(_canonical(original_macro)).hexdigest()
                    or any(macro.get(key) != original_macro.get(key) for key in (
                        "analysis_id", "evidence_set_id", "pit_cutoff", "rule_version", "input_sha256", "coverage",
                    ))):
                raise ValueError("omitted macro receipt must match the immutable company and PIT macro inputs")
        elif _canonical(macro) not in (_canonical(original_macro), _canonical(project_company_macro_context(original_macro))):
            raise ValueError("company macro review must match the immutable company and PIT macro inputs")
    official = facts.get("official_us_research")
    if isinstance(official, Mapping):
        snapshot = analysis.us_research
        if snapshot is None or official.get("source_revision") != snapshot.source_revision or official.get("observed_at") != snapshot.observed_at:
            raise ValueError("official research snapshot must match the immutable analysis inputs")
        if ((official.get("status") == "OMITTED_PROMPT_BUDGET" or official.get("source_snapshot_sha256") is not None)
                and official.get("source_snapshot_sha256") != hashlib.sha256(_canonical(snapshot.to_dict())).hexdigest()):
            raise ValueError("official research source hash must match the immutable analysis inputs")
        source_components = {component.key: component for component in snapshot.components}
        for component in official.get("components", []):
            if not isinstance(component, Mapping):
                raise ValueError("official research component requires source metadata")
            source = source_components.get(component.get("key"))
            if source is None or any(component.get(field) != getattr(source, field) for field in (
                "label", "source", "cadence", "health", "as_of", "revision", "blank_reason", "coverage",
            )):
                raise ValueError("official research component must match the immutable analysis inputs")
            source_rows = {row.record_id: row for row in source.records} if source else {}
            for record in component.get("records", []):
                if not isinstance(record, Mapping):
                    raise ValueError("official research record requires source metadata")
                original = source_rows.get(record.get("record_id"))
                if original is None:
                    raise ValueError("official research record must match the immutable analysis inputs")
                proof = original.xbrl_evidence if original else None
                if record.get("xbrl_evidence") is not None or proof is not None:
                    if (original is None or proof is None or component.get("revision") != source.revision
                            or record.get("source_url") != original.source_url or record.get("period") != original.period
                            or record.get("title") != original.title or record.get("kind") != original.kind
                            or _canonical(record.get("xbrl_evidence")) != _canonical(proof.to_dict())):
                        raise ValueError("XBRL source evidence must match the immutable analysis inputs")
                    source_metrics = {metric.key: metric.to_dict() for metric in original.metrics}
                    metrics = record.get("metrics")
                    if (not isinstance(metrics, list) or len(metrics) != len(source_metrics)
                            or {metric.get("key") for metric in metrics if isinstance(metric, Mapping)} != set(source_metrics)
                            or any(not isinstance(metric, Mapping) or any(
                                metric.get(field) != source_metrics[metric["key"]].get(field)
                                for field in ("value", "unit")
                            ) for metric in metrics)):
                        raise ValueError("XBRL projected values must match the immutable analysis inputs")
    identity = facts.get("identity")
    if not isinstance(identity, Mapping):
        raise ValueError("company decision packet requires identity facts")

    filing = facts.get("filing_intelligence")
    filing = filing if isinstance(filing, Mapping) else {}
    filing_coverage = filing.get("coverage")
    filing_coverage = filing_coverage if isinstance(filing_coverage, Mapping) else {}
    financial_coverage = facts.get("financial_period_coverage")
    financial_coverage = (
        financial_coverage if isinstance(financial_coverage, Mapping) else {}
    )
    selected_financials = _count(facts.get("financial_periods"))
    source_findings = sum(len(row.findings) for row in analysis.disclosures)
    macro_inputs = context.get("macro_inputs") if isinstance(context, Mapping) else None
    macro_source = context.get("macro_publication_source_requirement") if isinstance(context, Mapping) else None
    if macro_source is not None and (not isinstance(macro_inputs, Mapping)
            or not valid_macro_publication_requirement(macro_source, macro_input_receipt(macro_inputs))):
        raise ValueError("packet macro source requirement differs from captured inputs")
    macro_events = macro_inputs.get("events") if isinstance(macro_inputs, Mapping) else None
    section_receipts = [
        _section_receipt(
            "business_facts", facts.get("business_facts"),
            source_count=len(analysis.business_facts),
            selection="source_order_bounded",
        ),
        _section_receipt(
            "financial_periods", facts.get("financial_periods"),
            source_count=len(analysis.financial_periods), included_count=selected_financials,
            selection=str(financial_coverage.get("selection") or "latest_annual_and_quarterly"),
        ),
        _section_receipt("financial_comparison", facts.get("financial_comparison"),
                         source_count=len(analysis.financial_periods),
                         included_count=len(analysis.financial_periods) if comparison is not None else 0,
                         selection="complete_immutable_financial_bundle_before_prompt_projection"),
        _section_receipt("company_macro_context", macro,
                         source_count=_count(macro_events),
                         included_count=_count(macro.get("factors")) if isinstance(macro, Mapping) else 0,
                         selection="PIT_latest_release_per_kind_conditional_only_whole_block_budget_omission"),
        _section_receipt(
            "filing_intelligence", filing,
            source_count=source_findings,
            included_count=int(filing_coverage.get("included_findings") or 0),
            selection=str(filing_coverage.get("selection") or "risk_then_recency"),
        ),
        _section_receipt(
            "news", facts.get("news"), source_count=len(analysis.news),
            selection="latest_bounded",
        ),
        _section_receipt("technicals", facts.get("technicals"), selection="derived_summary"),
        _section_receipt("market_flows", facts.get("market_flows"), selection="window_summaries"),
        _section_receipt(
            "cross_section_and_market_context",
            facts.get("cross_section_and_market_context"),
            selection="subject_only_live_overlay",
        ),
        _section_receipt(
            "horizon_decision_scores", facts.get("horizon_decision_scores"),
            selection="deterministic_all_three_horizons",
        ),
    ]
    fact_bytes = len(_canonical(facts))
    core = {
        "schema_version": SCHEMA_VERSION,
        "analysis_lineage": dict(lineage),
        "subject": {
            key: identity.get(key) for key in (
                "symbol", "name", "market", "sector", "industry",
            )
        },
        "company_facts": facts,
        **({"macro_review": original_macro} if original_macro is not None else {}),
        **({"macro_input_receipt": macro_input_receipt(macro_inputs)} if isinstance(macro_inputs, Mapping) else {}),
        **({"macro_publication_source_requirement": json.loads(_canonical(macro_source))} if macro_source is not None else {}),
        "position_llm_view": {
            "schema_version": "company_decision_packet.position_view.v1",
            "facts": _position_company_view(facts),
            "selection": (
                "position math/current levels remain top-level; company rows use latest/window "
                "summaries; full selected company facts remain in company_facts"
            ),
            "omitted_sections": [
                "investment_sleeves_use_company_research_only",
                "business_and_news_narrative_use_company_research_only",
                "company_macro_context_uses_research_only",
                "full_consensus_opinion_rows_use_consensus_summary",
                "full_flow_rows_use_latest_and_5d_20d_windows",
                "full_financial_fields_use_decision_metrics_only",
                "quarterly_derivation_inputs_use_company_facts_financial_comparison",
                "cross_section_context_use_company_research_only",
                "horizon_axis_details_use_score_gate_cap_summary",
            ],
        },
        "coverage_receipt": {
            "sections": section_receipts,
            "source_analysis_preserved_at": "CompanyAnalysis durable revision",
            "silent_omission_allowed": False,
            "intentional_non_prompt_data": [
                "raw_price_bars_use_revision_pinned_technicals",
                "raw_filing_bodies_use_source_addressable_findings",
                "unselected_rows_remain_in_immutable_CompanyAnalysis",
            ],
        },
        "prompt_budget": {
            "company_facts_bytes": fact_bytes,
            "projection_contract": "bounded_with_section_coverage_and_omission_receipts",
        },
        "authority": {
            "mode": AUTHORITY,
            "may_place_order": False,
            "may_create_scenario": False,
            "may_override_risk_gate": False,
            "cross_horizon_total_score": False,
        },
    }
    packet_id = "CDP-" + hashlib.sha256(_canonical(core)).hexdigest()[:24]
    return {**core, "packet_id": packet_id}


def validate_company_decision_packet(
    packet: Mapping[str, Any], analysis: CompanyAnalysis, *, context: Mapping[str, Any] | None = None,
) -> dict[str, Any]:
    """Rebuild the producer's exact packet before a consumer uses its facts or macro review."""
    expected = build_company_decision_packet(analysis, context=context)
    if _canonical(packet) != _canonical(expected):
        raise ValueError("company decision packet differs from its exact analysis/context producer inputs")
    return expected


def persist_company_decision_packet(
    packet: Mapping[str, Any], *, state_dir: str | Path | None = None,
    publication_source: CompanyAnalysisPublicationPin | None = None,
) -> Path:
    subject = packet.get("subject")
    if not isinstance(subject, Mapping):
        raise ValueError("company decision packet requires subject")
    path = company_decision_packet_path(
        state_dir, str(subject.get("market") or ""), str(subject.get("symbol") or ""),
    )
    _, prior_sha256 = read_artifact_cache(path)
    return publish_analysis_artifact(path, packet, state_dir=state_dir,
        market=str(subject.get("market") or ""), symbol=str(subject.get("symbol") or ""),
        kind="COMPANY_DECISION_PACKET", expected_prior_sha256=prior_sha256,
        publication_source=publication_source)


__all__ = [
    "AUTHORITY",
    "SCHEMA_VERSION",
    "build_company_decision_packet",
    "persist_company_decision_packet",
    "validate_company_decision_packet",
]
