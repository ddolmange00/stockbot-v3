"""Exact reported business dimensions; no FX, demand, peer or trade eligibility inference."""
from __future__ import annotations

import calendar
import hashlib
import json
import math
import re
from collections import defaultdict
from datetime import date
from urllib.parse import urlsplit

from stockbot.analysis.macro_interpretation import _instant
from stockbot.shared.contracts.company_analysis import CompanyAnalysis
from stockbot.shared.contracts.us_research import UsResearchComponent


def _hash(value):
    return hashlib.sha256(json.dumps(value, sort_keys=True, ensure_ascii=False,
                                    separators=(",", ":"), allow_nan=False).encode()).hexdigest()


def _prior_year(value):
    if value is None:
        return None
    day = date.fromisoformat(value)
    if day.year <= 1:
        return None
    return day.replace(year=day.year - 1,
                       day=min(day.day, calendar.monthrange(day.year - 1, day.month)[1])).isoformat()


def compare_business_inputs(source: dict) -> dict:
    """Pure replay of the complete retained source projection, including rejected rows."""
    result = {"schema": "company_business_comparison.v1", "rule_version": "business-dimensions.v1.exact_yoy",
        "authority": "EXPLANATION_ONLY", "trade_weight": 0, "source_inputs": source,
        "source_input_sha256": _hash(source), "status": "NOT_READY", "reason": None,
        "rows": [], "dispositions": [], "limits": [
            "자료는 원 분석에 보존된 사업 구성 값입니다. 전체/최신 기업 노출 커버리지가 아닙니다.",
            "지역 매출·보고 통화는 원가/결제 통화·환헤지·최종 고객 수요·기업 순효과의 증명이 아닙니다.",
            "SEC 접수 시각은 원자료의 시스템 수신/당시 가용 시각 영수증이 아닙니다.",
            "다른 사업/기간/단위/차원을 합산해 비중·사업모델 비교군·전략 자격을 만들지 않습니다.",
        ]}
    cutoff = _instant(source["pit_cutoff"])
    snapshot = source["snapshot"]
    component = source["component"]
    if snapshot is None or component is None:
        return {**result, "reason": "BUSINESS_DIMENSION_SOURCE_MISSING"}
    if UsResearchComponent.from_dict(component).to_dict() != component:
        raise ValueError("Retained business component differs from its typed source contract")
    owner_reason = ("INVALID_COMPANY_CUTOFF" if cutoff is None else
        "BUSINESS_SOURCE_CLOCK_UNKNOWN_OR_FUTURE" if any(_instant(clock) is None or _instant(clock) > cutoff
            for clock in (snapshot["observed_at"], component["as_of"])) else
        "BUSINESS_COMPONENT_NOT_LIVE" if component["health"] != "LIVE" else None)
    domains = defaultdict(lambda: defaultdict(list))
    for row in component["records"]:
        proof = row.get("xbrl_evidence")
        resolution = proof.get("qname_resolution") if proof else None
        reason = owner_reason or ("XBRL_EVIDENCE_MISSING" if proof is None else
            "QNAME_SOURCE_DECLARATIONS_NOT_CAPTURED" if resolution is None else
            "FILING_CLOCK_AFTER_COMPANY_CUTOFF" if _instant(proof["accepted_at"]) > cutoff else None)
        if not reason:
            url = urlsplit(row["source_url"])
            entity = proof["entity_identifier"]
            cik = re.match(r"/Archives/edgar/data/([0-9]+)/", url.path)
            if (url.hostname not in {"sec.gov", "www.sec.gov"} or url.scheme != "https" or not cik
                    or proof["entity_scheme"] != "http://www.sec.gov/CIK"
                    or not isinstance(entity, str) or not entity.isdigit() or int(entity) != int(cik[1])):
                reason = "SOURCE_ENTITY_OR_ARCHIVE_URL_MISMATCH"
            dimensions = resolution["dimensions"]
            if len({pair["axis"] for pair in dimensions}) != len(dimensions):
                reason = reason or "AMBIGUOUS_DIMENSION_AXES"
        state = {"record_id": row["record_id"], "record_sha256": _hash(row), "reason": reason,
                 "status": "EXCLUDED" if reason else "RETAINED_COMPARISON_DOMAIN"}
        result["dispositions"].append(state)
        if reason:
            continue
        domain = (proof["entity_scheme"], str(int(entity)), resolution["concept"],
                  tuple(sorted((p["axis"], p["member"]) for p in dimensions)),
                  tuple(proof["unit_measures"]), proof["period_kind"],
                  tuple(day[5:].replace('02-29', '02-28') if day else ''
                        for day in (proof["period_start"], proof["period_end"])))
        interval = (proof["period_start"], proof["period_end"])
        domains[domain][interval].append(row)
    for domain, intervals in sorted(domains.items()):
        current_interval = max(intervals, key=lambda p: (p[1], p[0] or ""))
        current = intervals[current_interval]
        prior_interval = tuple(_prior_year(day) for day in current_interval)
        previous = intervals.get(prior_interval, [])
        out = {"domain": {"entity_scheme": domain[0], "entity_identifier": domain[1], "concept": domain[2],
                "dimensions": [{"axis": a, "member": m} for a, m in domain[3]],
                "unit_measures": list(domain[4]), "period_kind": domain[5], "calendar_boundaries": list(domain[6])},
            "current_interval": list(current_interval), "prior_interval": list(prior_interval),
            "current_record_ids": [r["record_id"] for r in current], "prior_record_ids": [r["record_id"] for r in previous],
            "selection": "LATEST_RETAINED_PERIOD_PER_EXACT_DOMAIN_NOT_COMPANY_LATEST",
            "comparison": "YOY_SAME_CALENDAR_BOUNDARIES_LEAP_DAY_CLAMP",
            "status": "NOT_READY", "reason": None, "current_value": None, "prior_value": None,
            "change": None, "yoy_pct": None, "yoy_blank_reason": None}
        def value(rows):
            if not rows:
                return None, "EXACT_PRIOR_INTERVAL_MISSING"
            if any(r["xbrl_evidence"]["value_status"] != "OBSERVED" for r in rows):
                return None, "RETAINED_INTERVAL_HAS_UNUSABLE_OBSERVATION"
            values = {r["xbrl_evidence"]["decoded_value"] for r in rows}
            if len(values) != 1:
                return None, "CONFLICTING_REPORTS_REQUIRE_REVISION_POLICY"
            return next(iter(values)), None
        out["current_value"], current_reason = value(current)
        out["prior_value"], prior_reason = value(previous)
        out["reason"] = current_reason or prior_reason
        if out["reason"] is None:
            change = out["current_value"] - out["prior_value"]
            if not math.isfinite(change):
                out["reason"] = "NONFINITE_DIFFERENCE"
            else:
                out["change"] = change
                out["status"] = "COMPARABLE_REPORTED_VALUES"
                if out["prior_value"] <= 0:
                    out["yoy_blank_reason"] = "NONPOSITIVE_PRIOR_DENOMINATOR"
                else:
                    pct = (change / out["prior_value"]) * 100
                    if math.isfinite(pct):
                        out["yoy_pct"] = pct
                    else:
                        out["yoy_blank_reason"] = "NONFINITE_PERCENT_CHANGE"
        result["rows"].append(out)
    comparable = sum(row["status"] == "COMPARABLE_REPORTED_VALUES" for row in result["rows"])
    excluded = sum(row["status"] == "EXCLUDED" for row in result["dispositions"])
    result["coverage"] = {"source_records": len(component["records"]), "excluded_records": excluded,
                          "comparison_domains": len(result["rows"]), "comparable_domains": comparable,
                          "component_document_processing_coverage": component["coverage"]}
    result["status"] = "PARTIAL_REPORTED_COMPARISONS" if comparable else "NOT_READY"
    result["reason"] = owner_reason or (None if comparable else "NO_COMPARABLE_RETAINED_BUSINESS_DOMAIN")
    return result


def build_business_comparison(analysis: CompanyAnalysis) -> dict:
    snapshot = analysis.us_research
    component = next((c for c in snapshot.components if c.key == "segment_facts"), None) if snapshot else None
    source = {"analysis_id": analysis.analysis_id, "analysis_revision": analysis.revision,
              "analysis_document_sha256": _hash(analysis.to_dict()), "evidence_set_id": analysis.evidence.evidence_set_id,
              "pit_cutoff": analysis.pit_cutoff, "subject": analysis.identity.to_dict(),
              "snapshot": {"observed_at": snapshot.observed_at, "source_revision": snapshot.source_revision} if snapshot else None,
              "component": component.to_dict() if component else None}
    return compare_business_inputs(source)


def valid_business_comparison(document) -> bool:
    try:
        return isinstance(document, dict) and compare_business_inputs(document["source_inputs"]) == document
    except (ValueError, TypeError, KeyError, AttributeError, OverflowError):
        return False
