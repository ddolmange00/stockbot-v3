"""Exact retained scan/scenario observations beside a company, without trade authority."""
from __future__ import annotations

import copy
import hashlib
import json
import math
from collections.abc import Mapping
from datetime import datetime
from typing import Any

from stockbot.shared.contracts.company_analysis import CompanyAnalysis, parse_company_analysis
from stockbot.shared.contracts.scenario_match import parse_scenario_match_set

RULE_VERSION = "company-candidate.v1.exact_source_conditions"


def _hash(value: object) -> str:
    return hashlib.sha256(json.dumps(value, sort_keys=True, ensure_ascii=False,
        separators=(",", ":"), allow_nan=False).encode()).hexdigest()


def _clock(value: object) -> datetime | None:
    if not isinstance(value, str):
        return None
    try:
        result = datetime.fromisoformat(value.replace("Z", "+00:00"))
        return result if result.tzinfo is not None else None
    except ValueError:
        return None


def _positive(value: object) -> float | None:
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        return None
    try:
        number = float(value)
        return number if math.isfinite(number) and number > 0 else None
    except OverflowError:
        return None


def company_candidate_source(analysis: CompanyAnalysis, inputs: Mapping[str, Any]) -> dict[str, Any]:
    return {"company_document": analysis.to_dict(),
        "candidate_inputs": copy.deepcopy(dict(inputs))}


def review_candidate_source(source: Mapping[str, Any]) -> dict[str, Any]:
    """Reproducible display arithmetic over retained originals, never scenario evaluation."""
    analysis = parse_company_analysis(source["company_document"])
    if not isinstance(source.get("candidate_inputs"), Mapping):
        raise ValueError("candidate input must be an object")
    inputs = source["candidate_inputs"]
    snapshot = analysis.market_snapshot
    company = {"market": analysis.identity.market, "symbol": analysis.identity.symbol,
        "pit_cutoff": analysis.pit_cutoff, "price": snapshot.price if snapshot else None,
        "price_as_of": snapshot.price_as_of if snapshot else None,
        "daily_basis": snapshot.daily_basis.to_dict() if snapshot and snapshot.daily_basis else None,
        "candidate_source": snapshot.candidate_source.to_dict() if snapshot and snapshot.candidate_source else None,
        "reprocessing": analysis.reprocessing.to_dict() if analysis.reprocessing else None}
    result = {"schema": "company_candidate_review.v1", "rule_version": RULE_VERSION,
        "authority": "OBSERVATION_ONLY_NOT_SELECTION_OR_ENTRY", "trade_weight": 0,
        "source_input_sha256": _hash(source), "source_inputs": copy.deepcopy(dict(source)),
        "subject": {"market": analysis.identity.market, "symbol": analysis.identity.symbol, "name": analysis.identity.name},
        "analysis_reference": {"analysis_id": analysis.analysis_id, "revision": analysis.revision,
            "pit_cutoff": analysis.pit_cutoff, "evidence_set_id": analysis.evidence.evidence_set_id},
        "price_reference": {"value": snapshot.price if snapshot else None,
            "as_of": snapshot.price_as_of if snapshot else None,
            "bar_revision": snapshot.bar_revision if snapshot else None,
            "source_bar_revision": snapshot.daily_basis.source_bar_revision if snapshot and snapshot.daily_basis else None},
        "status": "HELD", "reason": None, "candidate_id": None, "scan_run_id": None,
        "strategy_eligibility": "NOT_EVALUATED_RUNTIME_CAPABILITIES_AND_ACTIVATION_REQUIRED",
        "macro_suitability": "NOT_EVALUATED_COMPANY_EXPOSURES_REQUIRED",
        "coverage": {"supplied_rows": 0, "exact_rows": 0, "shown_outcomes": 0},
        "dispositions": [], "outcomes": [],
        "limits": ["원 스캔 가설의 SUPPORTED는 관찰 셋업이며 진입 가능/매크로 수혜가 아닙니다.",
            "가격거리는 원 분석 가격 기준이며 현재 호가·체결 가능성·예상 수익률이 아닙니다.",
            "스캔 작성시각은 선언 metadata이며 당시 시스템 가용성/commit 증명이 아닙니다."]}
    def hold(reason: str):
        result["reason"] = reason
        return result
    if inputs.get("schema") != "company_candidate_inputs.v1" or inputs.get("status") != "READABLE":
        return hold(inputs.get("reason") or "CANDIDATE_SOURCE_NOT_CAPTURED")
    if inputs.get("source_kind") != "LEGACY_SCAN_SURFACE_OBSERVATIONS_NOT_RUNTIME_ELIGIBILITY":
        return hold("CANDIDATE_SOURCE_KIND_UNSUPPORTED")
    if (inputs.get("market"), inputs.get("symbol")) != (company["market"], company["symbol"]):
        return hold("CANDIDATE_SOURCE_SUBJECT_MISMATCH")
    rows = inputs.get("rows")
    if not isinstance(rows, list) or any(not isinstance(row, dict) for row in rows):
        return hold("CANDIDATE_SOURCE_ROWS_INVALID")
    result["coverage"]["supplied_rows"] = len(rows)
    pin = company.get("candidate_source")
    if not isinstance(pin, Mapping):
        return hold("ORIGINAL_ANALYSIS_CANDIDATE_PIN_MISSING")
    result.update(candidate_id=pin["candidate_id"], scan_run_id=pin["scan_run_id"])
    cutoff, created = _clock(company["pit_cutoff"]), _clock(inputs.get("created_at_utc"))
    if created is None or cutoff is None:
        return hold("CANDIDATE_SOURCE_CLOCK_UNKNOWN")
    if created > cutoff:
        return hold("CANDIDATE_SOURCE_AFTER_ANALYSIS_CUTOFF")
    if created < _clock(pin["candidate_pit_cutoff"]):
        return hold("CANDIDATE_SOURCE_BEFORE_CANDIDATE_CUTOFF")
    exact = []
    for index, row in enumerate(rows):
        matches = all(row.get(key) == value for key, value in (
            ("symbol", company["symbol"]), ("candidate_id", pin["candidate_id"]), ("scan_run_id", pin["scan_run_id"])))
        result["dispositions"].append({"source_row_index": index, "source_row_sha256": _hash(row),
            "reason": None if matches else "EXACT_CANDIDATE_IDENTITY_MISMATCH"})
        if matches:
            exact.append((index, row))
    result["coverage"]["exact_rows"] = len(exact)
    if len(exact) != 1:
        return hold("EXACT_CANDIDATE_AMBIGUOUS" if exact else "EXACT_CANDIDATE_NOT_IN_CAPTURED_SNAPSHOT")
    index, row = exact[0]
    if company.get("reprocessing") is not None:
        return hold("REPROCESSED_ANALYSIS_RESEARCH_ONLY")
    if pin.get("schema_version") != "candidate_analysis_source.v2":
        return hold("ORIGINAL_CANDIDATE_INPUT_DOCUMENT_NOT_PRESERVED")
    basis = company.get("daily_basis")
    source_bar = basis.get("source_bar_revision") if isinstance(basis, Mapping) else None
    if row.get("bar_revision") != source_bar or not source_bar:
        return hold("CANDIDATE_ORIGINAL_BAR_INPUT_MISMATCH")
    if _clock(row.get("scan_price_as_of")) != _clock(pin["candidate_pit_cutoff"]):
        return hold("CANDIDATE_ORIGINAL_CUTOFF_MISMATCH")
    original_pin = json.loads(pin["input_document"])
    if _positive(row.get("scan_price")) != _positive(original_pin["current_price"]):
        return hold("CANDIDATE_ORIGINAL_PRICE_MISMATCH")
    if row.get("evidence_status") != "VALID" or not isinstance(row.get("feature_revision"), str) or not row["feature_revision"].strip():
        return hold("CANDIDATE_EVIDENCE_NOT_VALID")
    if row.get("scenario_match_status") != "VALID":
        return hold("SCENARIO_MATCH_NOT_VALID")
    try:
        match = parse_scenario_match_set(row.get("scenario_match_set"))
    except (ValueError, TypeError, KeyError):
        return hold("SCENARIO_MATCH_CONTRACT_BROKEN")
    if (match.candidate_id, match.scan_run_id, match.symbol) != (pin["candidate_id"], pin["scan_run_id"], company["symbol"]):
        return hold("SCENARIO_MATCH_IDENTITY_MISMATCH")
    if not match.outcomes:
        return hold("NO_SCENARIO_OUTCOMES_IN_CAPTURED_CANDIDATE")
    price = _positive(company.get("price"))
    price_clock = _clock(company.get("price_as_of"))
    if price is None or price_clock is None or price_clock > cutoff:
        return hold("ANALYSIS_PRICE_MISSING_OR_AFTER_CUTOFF")
    observations = []
    for outcome in match.outcomes:
        original = outcome.to_dict()
        when = _clock(outcome.pit_cutoff)
        reason = ("SCENARIO_CUTOFF_DIFFERS_FROM_CANDIDATE" if when != _clock(pin["candidate_pit_cutoff"])
                  else "SCENARIO_AFTER_ANALYSIS_CUTOFF" if when > cutoff
                  else "SCENARIO_EXPIRED_AT_ANALYSIS_CUTOFF" if _clock(outcome.valid_until) <= cutoff
                  else "SCENARIO_REJECTED_BY_PRODUCER" if outcome.status.value == "REJECTED" else None)
        distance = None
        if reason is None:
            distance = (outcome.entry / price - 1.0) * 100.0
            if not math.isfinite(distance):
                reason, distance = "PRICE_DISTANCE_NUMERIC_RANGE", None
        observations.append({"source_row_index": index, "source_outcome_sha256": _hash(original),
            "scenario": original, "status": "HELD" if reason else "CONDITIONAL_SETUP_OBSERVED",
            "reason": reason, "price_distance_pct": distance,
            "price_distance_basis": "(ORIGINAL_SCENARIO_ENTRY / ORIGINAL_ANALYSIS_PRICE - 1) * 100",
            "confirmation_evaluation": "NOT_EVALUATED_RUNTIME_OWNED",
            "invalidation_evaluation": "NOT_EVALUATED_RUNTIME_OWNED"})
    result.update(status="RECORDED_SCENARIO_CONDITIONS", reason=None, outcomes=observations)
    result["coverage"]["shown_outcomes"] = len(observations)
    return result


def build_company_candidate_review(analysis: CompanyAnalysis, inputs: Mapping[str, Any]) -> dict[str, Any]:
    return review_candidate_source(company_candidate_source(analysis, inputs))


def valid_company_candidate_review(review: object, *, analysis_sha256: str, market: str, symbol: str) -> bool:
    """Replay preserved producer inputs; cache hashes alone do not validate arithmetic."""
    if not isinstance(review, Mapping) or not isinstance(review.get("source_inputs"), Mapping):
        return False
    source = review["source_inputs"]
    try:
        original = parse_company_analysis(source["company_document"])
        return (original.identity.market == market and original.identity.symbol == symbol
            and _hash(source["company_document"]) == analysis_sha256
            and review_candidate_source(source) == review)
    except (ValueError, TypeError, KeyError, OverflowError):
        return False
