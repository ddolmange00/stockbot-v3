"""Revision-pinned fiscal-quarter/TTM research, without changing stored financial facts.

Amounts use declared currency units. Balances, EPS and reported ratios are not additive flows.
The calculation receipt references the complete analysis, not the prompt's selected rows.
"""
from __future__ import annotations

import math
from collections import defaultdict
from typing import Any

from stockbot.shared.contracts.company_analysis import (
    PERIOD_BASIS_ANNUAL,
    PERIOD_BASIS_QUARTER_3M,
    PERIOD_BASIS_YTD,
    CompanyAnalysis,
    FinancialPeriod,
    StatementScope,
)

RULE_VERSION = "financial-comparison.v1.fiscal_flow_receipts"
FIELD_RULE_VERSION = "financial-comparison.v2.exact_flow_duration"
INCOME_FIELDS = ("revenue", "operating_profit", "net_income")
CASH_FIELDS = ("operating_cash_flow", "free_cash_flow", "interest_paid")
FLOW_FIELDS = (*INCOME_FIELDS, *CASH_FIELDS)


def build_financial_comparison(analysis: CompanyAnalysis) -> dict[str, Any]:
    periods = analysis.financial_periods
    flows = [period.flow_receipt.to_dict() if period.flow_receipt is not None else None for period in periods]
    flow_by_period = {id(period): flow for period, flow in zip(periods, flows, strict=True)}
    grouped: dict[tuple[StatementScope, str], list[int]] = defaultdict(list)
    for index, period in enumerate(periods):
        grouped[(period.statement_scope, period.currency)].append(index)

    def failed(reason: str, *, inputs: list[dict[str, Any]] | None = None) -> dict[str, Any]:
        return {"value": None, "status": "NOT_READY", "reason": reason,
                "method": None, "inputs": inputs or []}

    def combined(field: str, terms: list[dict[str, Any]], method: str) -> dict[str, Any]:
        values = []
        proxy = False
        for term in terms:
            period = periods[term["period_index"]]
            value = getattr(period, field)
            if value is None:
                return failed("INPUT_FIELD_MISSING", inputs=terms)
            proxy |= field in period.proxy_fields
            try:
                scaled = value * period.unit * term["coefficient"]
            except OverflowError:
                return failed("NONFINITE_ARITHMETIC", inputs=terms)
            if not math.isfinite(scaled):
                return failed("NONFINITE_ARITHMETIC", inputs=terms)
            values.append(scaled)
        try:
            value = math.fsum(values)
        except OverflowError:
            return failed("NONFINITE_ARITHMETIC", inputs=terms)
        if not math.isfinite(value):
            return failed("NONFINITE_ARITHMETIC", inputs=terms)
        return {"value": value, "status": "PROXY_INPUT" if proxy else "READY", "reason": None,
                "method": method, "inputs": terms}

    def group_view(scope: StatementScope, currency: str, indices: list[int]) -> dict[str, Any]:
        slots: dict[tuple[int, int, str], list[int]] = defaultdict(list)
        for index in indices:
            period = periods[index]
            slots[(period.fiscal_year, period.fiscal_quarter or 4, period.period_type)].append(index)
        anchor = max((periods[index].fiscal_year, periods[index].fiscal_quarter or 4) for index in indices)
        cache: dict[tuple[int, int, str], dict[str, Any]] = {}

        def unique(year: int, quarter: int, kind: str) -> int | None:
            rows = slots.get((year, quarter, kind), [])
            return rows[0] if len(rows) == 1 else None

        def term(index: int, coefficient: int = 1) -> dict[str, Any]:
            return {"period_index": index, "coefficient": coefficient}

        def basis(period: FinancialPeriod, field: str) -> str:
            if period.flow_receipt is not None:
                source = flow_by_period[id(period)]["fields"]
                if field == "free_cash_flow":
                    left, right = source["operating_cash_flow"], source["capital_expenditure"]
                    return (left["basis"] or "") if all(left[key] == right[key] for key in ("basis", "start", "end")) else ""
                return source[field]["basis"] or ""
            return period.income_basis if field in INCOME_FIELDS else period.cash_flow_basis

        def prefix_compatible(current: int, previous: int, field: str) -> bool:
            if flows[current] is None and flows[previous] is None:
                return True  # Legacy declared-basis contract remains unchanged, not backfilled.
            if flows[current] is None or flows[previous] is None:
                return False
            name = "operating_cash_flow" if field == "free_cash_flow" else field
            left, right = flows[current]["fields"][name], flows[previous]["fields"][name]
            return left["start"] is not None and left["start"] == right["start"] and right["end"] < left["end"]

        def quarter_value(year: int, quarter: int, field: str) -> dict[str, Any]:
            key = year, quarter, field
            if key in cache:
                return cache[key]
            if scope is StatementScope.UNKNOWN:
                result = failed("STATEMENT_SCOPE_UNKNOWN")
            elif len(slots.get((year, quarter, "QUARTERLY"), [])) > 1:
                result = failed("DUPLICATE_FISCAL_PERIOD")
            elif (index := unique(year, quarter, "QUARTERLY")) is not None:
                declared = basis(periods[index], field)
                if declared == PERIOD_BASIS_QUARTER_3M:
                    result = combined(field, [term(index)], "DECLARED_QUARTER")
                elif declared == PERIOD_BASIS_YTD and quarter == 1:
                    result = combined(field, [term(index)], "Q1_YTD_IDENTITY")
                elif declared == PERIOD_BASIS_YTD:
                    previous = unique(year, quarter - 1, "QUARTERLY")
                    source = flows[index]
                    source_reason = (source["fields"][field]["reason"] if source is not None and field != "free_cash_flow" else None)
                    result = (combined(field, [term(index), term(previous, -1)], "YTD_DIFFERENCE")
                        if previous is not None and basis(periods[previous], field) == PERIOD_BASIS_YTD and prefix_compatible(index, previous, field)
                        else failed(source_reason or "COMPATIBLE_PREDECESSOR_YTD_MISSING"))
                else:
                    source = flows[index]
                    reason = (source["derived_fields"]["free_cash_flow"]["reason"] if source is not None and field == "free_cash_flow" else None)
                    result = failed(reason or "QUARTER_BASIS_UNVERIFIED")
            elif quarter == 4:
                annual = unique(year, 4, "ANNUAL")
                if len(slots.get((year, 4, "ANNUAL"), [])) > 1:
                    result = failed("DUPLICATE_FISCAL_PERIOD")
                elif annual is None or basis(periods[annual], field) != PERIOD_BASIS_ANNUAL:
                    result = failed("DECLARED_ANNUAL_MISSING")
                else:
                    third = unique(year, 3, "QUARTERLY")
                    if third is not None and basis(periods[third], field) == PERIOD_BASIS_YTD and prefix_compatible(annual, third, field):
                        result = combined(field, [term(annual), term(third, -1)], "ANNUAL_MINUS_Q3_YTD")
                    else:
                        earlier = [quarter_value(year, q, field) for q in (1, 2, 3)]
                        if any(row["value"] is None for row in earlier):
                            result = failed("Q4_QUARTER_INPUTS_MISSING")
                        else:
                            terms = [term(annual)] + [{**input_, "coefficient": -input_["coefficient"]}
                                for row in earlier for input_ in row["inputs"]]
                            result = combined(field, terms, "ANNUAL_MINUS_FIRST_THREE_QUARTERS")
            else:
                result = failed("FISCAL_QUARTER_MISSING")
            cache[key] = result
            return result

        year, q = anchor
        ordinal = year * 4 + q - 1
        window = [divmod(position, 4) for position in range(ordinal - 3, ordinal + 1)]
        quarters = [{"fiscal_year": y, "fiscal_quarter": q0 + 1,
                     "metrics": {field: quarter_value(y, q0 + 1, field) for field in FLOW_FIELDS}}
                    for y, q0 in window]
        ttm = {}
        for field in FLOW_FIELDS:
            rows = [quarter["metrics"][field] for quarter in quarters]
            if scope is StatementScope.UNKNOWN:
                ttm[field] = failed("STATEMENT_SCOPE_UNKNOWN")
            elif any(row["value"] is None for row in rows):
                ttm[field] = failed("FOUR_CONSECUTIVE_FISCAL_QUARTERS_REQUIRED")
            else:
                ttm[field] = combined(field, [input_ for row in rows for input_ in row["inputs"]],
                    "FOUR_CONSECUTIVE_FISCAL_QUARTERS")
            # The exact terms remain in each quarter's same-named metric. Repeating that graph
            # in every TTM cell inflates the protected prompt core without adding evidence.
            ttm[field].pop("inputs")

        def ratio(numerator: str, denominator: str, scale: int = 1) -> dict[str, Any]:
            top, bottom = ttm[numerator], ttm[denominator]
            if top["value"] is None or bottom["value"] is None:
                return failed("COMPARABLE_TTM_INPUTS_MISSING")
            if bottom["value"] <= 0:
                return failed("NON_POSITIVE_DENOMINATOR")
            result = top["value"] / bottom["value"] * scale
            if not math.isfinite(result):
                return failed("NONFINITE_ARITHMETIC")
            return {"value": result, "status": "PROXY_INPUT" if "PROXY_INPUT" in (top["status"], bottom["status"]) else "READY",
                    "reason": None, "numerator": numerator, "denominator": denominator,
                    "scale": scale, "basis": "SAME_FISCAL_TTM"}

        return {"statement_scope": scope.value, "currency": currency, "output_unit": 1,
            "anchor": {"fiscal_year": year, "fiscal_quarter": q}, "quarters": quarters, "ttm": ttm,
            "ttm_input_basis": "SAME_NAMED_METRIC_IN_ALL_FOUR_QUARTERS",
            "ratios": {"cash_conversion": ratio("operating_cash_flow", "net_income"),
                       "free_cash_flow_margin_pct": ratio("free_cash_flow", "revenue", 100),
                       "operating_margin_pct": ratio("operating_profit", "revenue", 100)}}

    groups = [group_view(scope, currency, indices)
              for (scope, currency), indices in sorted(grouped.items(), key=lambda row: (row[0][0].value, row[0][1]))]
    metric_states = [row["status"] for group in groups for row in group["ttm"].values()]
    status = ("READY" if metric_states and all(state == "READY" for state in metric_states)
              else "PARTIAL" if any(state in {"READY", "PROXY_INPUT"} for state in metric_states) else "NOT_READY")

    return {"schema": "financial_comparison.v1", "rule_version": FIELD_RULE_VERSION if any(flows) else RULE_VERSION,
            "authority": "RESEARCH_ONLY_NOT_EXECUTION", "analysis_id": analysis.analysis_id,
            "evidence_set_id": analysis.evidence.evidence_set_id, "pit_cutoff": analysis.pit_cutoff,
            "status": status, "status_basis": "TTM_ARITHMETIC_COMPLETENESS_ONLY", "groups": groups,
            "source_evidence": [{"revision": source.revision, "member_revisions": list(source.member_revisions),
                "as_of": source.as_of, "health": source.health.value}
                for source in analysis.evidence.sections if source.section == "fundamentals"],
            "input_receipts": [{"period_index": i, "path": f"/financial_periods/{i}",
                "source_revision": period.source_revision, "period": period.period,
                "fiscal_year": period.fiscal_year, "fiscal_quarter": period.fiscal_quarter,
                "statement_scope": period.statement_scope.value, "currency": period.currency, "unit": period.unit,
                "income_basis": period.income_basis, "cash_flow_basis": period.cash_flow_basis,
                "proxy_fields": list(period.proxy_fields),
                "values": {field: getattr(period, field) for field in FLOW_FIELDS},
                **({"cash_flow_derivation": period.cash_flow_derivation.to_dict()}
                   if period.cash_flow_derivation is not None else {}),
                **flow_receipt_projection(period, i)} for i, period in enumerate(periods)],
            "limits": ["INPUT_PUBLICATION_CLOCKS_NOT_RECONSTRUCTED", "NO_FX_CONVERSION",
                       "SCOPES_AND_CURRENCIES_NOT_MERGED", "NO_EPS_BALANCE_OR_RATIO_SUM",
                       "NO_VALUATION_OR_STRATEGY_WEIGHT_CHANGE"]}


def flow_receipt_projection(period: FinancialPeriod, index: int) -> dict[str, Any]:
    """Exact metadata plus immutable source reference; raw source facts stay in the packet."""
    receipt = period.flow_receipt
    if receipt is None:
        return {}
    raw = receipt.to_dict()
    return {"flow_receipt_source": {"path": f"/financial_periods/{index}/flow_receipt",
                "sha256": receipt.sha256, "rule_version": raw["rule_version"], "publication_clock": raw["publication_clock"]},
            "flow_periods": {name: {key: value for key, value in field.items() if key not in {"inputs", "excluded_predecessor"}}
                             for name, field in raw["fields"].items()},
            "flow_derivations": raw["derived_fields"]}
