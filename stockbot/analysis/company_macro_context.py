"""PIT macro facts alongside one immutable company; no selection or execution authority."""
from __future__ import annotations

import copy
import hashlib
import json
import sqlite3
from collections import Counter
from collections.abc import Mapping
from contextlib import ExitStack, contextmanager
from dataclasses import dataclass
from datetime import timedelta
from pathlib import Path
from typing import Any

from stockbot.analysis.business_comparison import build_business_comparison
from stockbot.analysis.company_candidate_review import build_company_candidate_review
from stockbot.analysis.financial_comparison import build_financial_comparison
from stockbot.analysis.macro_economic_reading import _receipt_view
from stockbot.analysis.macro_interpretation import _instant, interpret_macro_release
from stockbot.market_data.macro_release_store import (
    MacroReleaseStore,
    MacroSourceOwnershipUnavailable,
    macro_source_guard,
)
from stockbot.shared.analysis_lake import AnalysisSourceChanged
from stockbot.shared.contracts.company_analysis import CompanyAnalysis

RULE_VERSION = "company-macro.v1.pit_conditional_review"
_KINDS = ("CPI", "CORE_CPI", "PPI", "NFP")


class MacroInputPublicationUnavailable(RuntimeError):
    """The required retained macro source cannot be compared or held."""


def _hash(value: Any) -> str:
    return hashlib.sha256(json.dumps(_receipt_view(value), ensure_ascii=False, sort_keys=True,
        separators=(",", ":"), allow_nan=False).encode()).hexdigest()


def read_company_macro_inputs(path: Path, *, as_of: str) -> dict[str, Any]:
    """Read the original ledger at the company cutoff; never initialise a production database."""
    cutoff = _instant(as_of)
    base = {"schema": "company_macro_inputs.v1", "pit_cutoff": as_of,
            "source": "macro_releases.sqlite3", "status": "NOT_READY", "reason": None, "events": []}
    if cutoff is None:
        return {**base, "reason": "INVALID_ANALYSIS_CUTOFF"}
    if not path.is_file():
        return {**base, "reason": "MACRO_LEDGER_MISSING"}
    try:
        events = MacroReleaseStore(path, read_only=True).latest(
            (cutoff - timedelta(days=90)).isoformat(), cutoff.isoformat(), as_of_utc=as_of)
    except (OSError, ValueError, TypeError, sqlite3.Error):
        return {**base, "status": "BROKEN", "reason": "MACRO_LEDGER_UNREADABLE"}
    return {**base, "status": "READABLE", "events": events}


def macro_input_receipt(inputs: Mapping[str, Any]) -> dict[str, Any]:
    """Preserve the complete typed PIT fold, including omissions, zero and unknown.

    This is neither the raw SQLite payload bytes nor proof of commit visibility.
    Its exact JSON hash is linked to the existing review input hash.
    """
    text = json.dumps(dict(inputs), ensure_ascii=False, sort_keys=True, separators=(",", ":"), allow_nan=False)
    return {"schema": "company_macro_input_receipt.v1",
            "status": "CAPTURED_TYPED_FOLD_NOT_RAW_LEDGER_BYTES_OR_COMMIT_AVAILABILITY",
            "input_sha256": _hash(inputs), "input_document_sha256": hashlib.sha256(text.encode()).hexdigest(),
            "input_document": json.loads(text)}


def _macro_source_state(path: Path, inputs: Mapping[str, Any]) -> dict[str, Any]:
    state = {"schema": "macro_source_state.v1", "status": inputs["status"]}
    if inputs["status"] == "NOT_READY":
        return {**state, "reason": inputs.get("reason"), "path_kind":
                "DIRECTORY" if path.is_dir() else "OTHER" if path.exists() else "ABSENT"}
    if inputs["status"] != "BROKEN":
        return state

    def file_receipt(source: Path):
        try:
            handle = source.open("rb")
        except FileNotFoundError:
            return None
        digest, size = hashlib.sha256(), 0
        with handle:
            while chunk := handle.read(1024 * 1024):
                digest.update(chunk)
                size += len(chunk)
        return {"sha256": digest.hexdigest(), "size_bytes": size}

    return {**state, "reason": inputs.get("reason"),
            "files": {"database": file_receipt(path), "wal": file_receipt(Path(str(path) + "-wal"))}}


def valid_macro_publication_requirement(requirement: Any, receipt: Mapping[str, Any]) -> bool:
    """Verify old readable-only and new state-aware expectations without a live rejoin."""
    if not isinstance(requirement, Mapping):
        return False
    common = {"status": "REQUIRED_AT_CACHE_WRITE_NOT_A_SUCCESS_OR_AVAILABILITY_RECEIPT",
              "source_receipt": {key: value for key, value in receipt.items() if key != "input_document"},
              "input_document_path": "/macro_input_receipt/input_document"}
    inputs = receipt["input_document"]
    if requirement.get("schema") == "company_macro_publication_source.v1":
        return inputs.get("status") == "READABLE" and requirement == {**common,
            "schema": "company_macro_publication_source.v1", "scope": "READABLE_MACRO_PIT_FOLD_ONLY_NOT_WHOLE_INPUT_GRAPH"}
    state = requirement.get("source_state")
    if not isinstance(state, Mapping) or state.get("schema") != "macro_source_state.v1" or state.get("status") != inputs.get("status"):
        return False
    if state["status"] == "READABLE":
        valid = state == {"schema": "macro_source_state.v1", "status": "READABLE"}
    elif state["status"] == "NOT_READY":
        valid = (state.get("reason") == inputs.get("reason") == "MACRO_LEDGER_MISSING"
                 and state.get("path_kind") in {"ABSENT", "DIRECTORY", "OTHER"}
                 and set(state) == {"schema", "status", "reason", "path_kind"})
    elif state["status"] == "BROKEN":
        files = state.get("files")
        valid = (state.get("reason") == inputs.get("reason") and isinstance(files, Mapping)
                 and set(state) == {"schema", "status", "reason", "files"}
                 and set(files) == {"database", "wal"} and isinstance(files.get("database"), Mapping))
        if valid:
            for value in files.values():
                if value is None:
                    continue
                valid = valid and (isinstance(value, Mapping) and set(value) == {"sha256", "size_bytes"}
                    and isinstance(value.get("sha256"), str) and len(value["sha256"]) == 64
                    and all(ch in "0123456789abcdef" for ch in value["sha256"])
                    and type(value.get("size_bytes")) is int and value["size_bytes"] >= 0)
    else:
        valid = False
    return valid and requirement == {**common, "schema": "company_macro_publication_source.v2",
        "scope": "MACRO_PIT_INPUT_AND_COOPERATING_SOURCE_STATE_NOT_WHOLE_INPUT_GRAPH", "source_state": state}


@dataclass(frozen=True)
class MacroInputPublicationPin:
    """Exact PIT fold and unavailable source state, held against cooperating creators."""
    path: Path
    input_text: str
    state_text: str

    def __post_init__(self):
        receipt = self.receipt()
        inputs = receipt.get("input_document")
        if (not isinstance(inputs, Mapping) or inputs.get("schema") != "company_macro_inputs.v1"
                or inputs.get("status") not in {"READABLE", "NOT_READY", "BROKEN"} or _instant(inputs.get("pit_cutoff")) is None
                or macro_input_receipt(inputs) != receipt):
            raise ValueError("invalid exact macro publication pin")
        state = self.source_state()
        if state.get("schema") != "macro_source_state.v1" or state.get("status") != inputs["status"]:
            raise ValueError("invalid macro publication source state")
        if not valid_macro_publication_requirement(self.requirement(), receipt):
            raise ValueError("invalid complete macro publication requirement")

    @classmethod
    def capture(cls, path: Path, inputs: Mapping[str, Any]):
        if inputs.get("schema") != "company_macro_inputs.v1" or inputs.get("status") not in {"READABLE", "NOT_READY", "BROKEN"}:
            raise ValueError("macro publication pin requires declared PIT input/source state")
        supplied = macro_input_receipt(inputs)
        try:
            with macro_source_guard(path):
                current = read_company_macro_inputs(path, as_of=str(inputs.get("pit_cutoff") or ""))
                state = _macro_source_state(path, current)
        except (OSError, MacroSourceOwnershipUnavailable) as exc:
            raise MacroInputPublicationUnavailable("macro publication source state cannot be captured") from exc
        if inputs["status"] == "READABLE" and current.get("status") != "READABLE":
            raise MacroInputPublicationUnavailable("macro publication source is unavailable: " + str(current.get("reason")))
        if macro_input_receipt(current) != supplied:
            raise AnalysisSourceChanged("macro publication input differs from the retained PIT fold")
        return cls(path, json.dumps(supplied, ensure_ascii=False, sort_keys=True, separators=(",", ":"), allow_nan=False),
                   json.dumps(state, sort_keys=True, separators=(",", ":")))

    def receipt(self) -> dict[str, Any]:
        return json.loads(self.input_text)

    def source_state(self) -> dict[str, Any]:
        return json.loads(self.state_text)

    def requirement(self) -> dict[str, Any]:
        return {"schema": "company_macro_publication_source.v2",
                "scope": "MACRO_PIT_INPUT_AND_COOPERATING_SOURCE_STATE_NOT_WHOLE_INPUT_GRAPH",
                "status": "REQUIRED_AT_CACHE_WRITE_NOT_A_SUCCESS_OR_AVAILABILITY_RECEIPT",
                "source_receipt": {key: value for key, value in self.receipt().items() if key != "input_document"},
                "input_document_path": "/macro_input_receipt/input_document", "source_state": self.source_state()}

    def validate_inputs(self, inputs: Mapping[str, Any]) -> None:
        if macro_input_receipt(inputs) != self.receipt():
            raise AnalysisSourceChanged("macro publication pin differs from producer inputs")

    @contextmanager
    def hold_current(self):
        expected = self.receipt()
        original = expected["input_document"]
        as_of = original["pit_cutoff"]
        cutoff = _instant(as_of)
        try:
            with ExitStack() as stack:
                try:
                    stack.enter_context(macro_source_guard(self.path))
                    if original["status"] == "READABLE":
                        events = stack.enter_context(MacroReleaseStore(self.path, read_only=True)._publication_read(
                            (cutoff - timedelta(days=90)).isoformat(), cutoff.isoformat(), as_of_utc=as_of))
                        current = {**original, "events": events}
                        if macro_input_receipt(current) != expected:
                            raise AnalysisSourceChanged("macro publication source changed within the analysis cutoff")
                    else:
                        current = read_company_macro_inputs(self.path, as_of=as_of)
                        if (macro_input_receipt(current) != expected or _macro_source_state(self.path, current) != self.source_state()):
                            raise AnalysisSourceChanged("macro publication source availability/content changed")
                except (OSError, MacroSourceOwnershipUnavailable) as exc:
                    raise MacroInputPublicationUnavailable("macro publication source ownership/state cannot be held") from exc
                yield
        except sqlite3.Error as exc:
            raise MacroInputPublicationUnavailable("macro publication source cannot be read or held") from exc


def build_company_macro_context(analysis: CompanyAnalysis, inputs: Mapping[str, Any], *, candidate_inputs: Mapping[str, Any] | None = None) -> dict[str, Any]:
    """Pair observed factors with company input coverage, preserving conditional alternatives."""
    base: dict[str, Any] = {
        "schema": "company_macro_context.v1", "rule_version": RULE_VERSION,
        "authority": "EXPLANATION_ONLY", "trade_weight": 0,
        "analysis_id": analysis.analysis_id, "evidence_set_id": analysis.evidence.evidence_set_id,
        "company_document_sha256": _hash(analysis.to_dict()), "pit_cutoff": analysis.pit_cutoff,
        "subject": {"market": analysis.identity.market, "symbol": analysis.identity.symbol,
                    "name": analysis.identity.name},
        "status": "NOT_READY", "reason": None, "source_status": inputs.get("status"),
        "input_sha256": _hash(inputs), "source": inputs.get("source"),
        "factors": [], "excluded_events": [], "conditional_paths": [],
        "company_effect_status": "NOT_EVALUATED_EXPOSURES_REQUIRED",
        "candidate_status": "NOT_EVALUATED_STRATEGY_JOIN_REQUIRED",
        "limits": ["관측된 지표 조건은 경제 국면·기업 순효과·진입 자격의 확인이 아닙니다.",
                   "US2Y는 기록된 수익률 방향 대리이며 실제 금리 bp·신용·원/달러로 대체하지 않습니다.",
                   "회사 사실은 원 분석 기준시점; 현재 시세나 새 재무를 섞어 당시 조건을 바꾸지 않습니다."],
    }
    if candidate_inputs is not None:
        base["candidate_review"] = build_company_candidate_review(analysis, candidate_inputs)
    if (inputs.get("schema") != "company_macro_inputs.v1"
            or _instant(inputs.get("pit_cutoff")) != _instant(analysis.pit_cutoff)
            or inputs.get("status") != "READABLE"):
        return {**base, "reason": inputs.get("reason") or "MACRO_INPUT_CUTOFF_OR_SOURCE_MISMATCH"}
    events = inputs.get("events")
    if not isinstance(events, list):
        return {**base, "reason": "MACRO_EVENTS_NOT_AN_ARRAY"}
    selected: dict[str, tuple[Any, Any, str, dict[str, Any]]] = {}
    excluded: list[dict[str, Any]] = []
    newest: dict[str, Mapping[str, Any]] = {}
    ambiguous: set[str] = set()
    unknown_clock: set[str] = set()
    for event in events:
        if not isinstance(event, Mapping) or event.get("kind") not in _KINDS:
            continue
        if event.get("actual") is None and not isinstance(event.get("actual_receipt"), Mapping):
            continue
        kind = event["kind"]
        released = _instant(event.get("released_at_utc"))
        if released is None:
            unknown_clock.add(kind)
            continue
        previous = newest.get(kind)
        if previous is None or released > _instant(previous.get("released_at_utc")):
            newest[kind] = event
            ambiguous.discard(kind)
        elif released == _instant(previous.get("released_at_utc")) and _hash(event) != _hash(previous):
            # One folded ledger row per event is expected. Conflicting simultaneous inputs
            # cannot be ordered by event_id or silently merged.
            ambiguous.add(kind)
    ambiguous.update(unknown_clock)
    for event in events:
        if not isinstance(event, Mapping):
            excluded.append({"event_id": None, "input_sha256": _hash(event), "reason": "INVALID_EVENT"})
            continue
        kind = event.get("kind")
        if kind in _KINDS and event.get("actual") is None and not isinstance(event.get("actual_receipt"), Mapping):
            excluded.append({"event_id": event.get("event_id"), "kind": kind, "input_sha256": _hash(event),
                             "reason": "NO_ACTUAL_SNAPSHOT"})
            continue
        if kind in _KINDS and (kind in ambiguous or event is not newest.get(kind)):
            excluded.append({"event_id": event.get("event_id"), "kind": kind, "input_sha256": _hash(event),
                             "source_receipt": _receipt_view(event.get("actual_receipt")),
                             "reason": "AMBIGUOUS_FACTOR_CLOCK_OR_INPUT" if kind in ambiguous else "OLDER_FACTOR_SNAPSHOT"})
            continue
        interpretation = interpret_macro_release(event, event.get("reactions") if isinstance(event.get("reactions"), Mapping) else {},
                                               as_of=analysis.pit_cutoff)
        economic = interpretation["economic_reading"]
        reason = ("UNSUPPORTED_FACTOR" if kind not in _KINDS else economic.get("reason")
                  if economic.get("status") != "OBSERVED_FACTOR" else None)
        released = _instant(event.get("released_at_utc"))
        captured = _instant(economic.get("source_receipt", {}).get("captured_at_utc")) if isinstance(economic.get("source_receipt"), Mapping) else None
        if not isinstance(event.get("event_id"), str) or not event["event_id"].strip():
            reason = reason or "MISSING_EVENT_ID"
        if reason or released is None or captured is None:
            excluded.append({"event_id": event.get("event_id"), "kind": kind, "input_sha256": _hash(event),
                             "source_receipt": economic.get("source_receipt"), "reason": reason or "MISSING_EVENT_CLOCK"})
            continue
        event_id = str(event.get("event_id") or "")
        factor = {
            "event_id": event_id, "kind": kind, "released_at_utc": event.get("released_at_utc"),
            "event_input_sha256": _hash(event), "economic_reading": economic,
            "reaction": {key: interpretation[key] for key in (
                "transmission", "raw_transmission", "reaction_validation", "confirmation", "counter_case",
            )},
            "reaction_source_receipt": {key: _receipt_view(event.get(key)) for key in (
                "reaction_policy_version", "reaction_captured_at_utc", "reaction_timeline", "reaction_baselines",
            )},
            "invalidates_at": interpretation["invalidates_at"],
        }
        expiry = _instant(factor["invalidates_at"])
        factor["condition_validity"] = ("UNKNOWN_INVALID_EXPIRY" if factor["invalidates_at"] is not None and expiry is None
                                        else "EXPIRED" if expiry is not None and expiry <= _instant(analysis.pit_cutoff)
                                        else "WITHIN_DECLARED_WINDOW" if expiry is not None else "NO_DECLARED_EXPIRY")
        candidate = (released, captured, event_id, factor)
        previous = selected.get(kind)
        if previous is not None:
            omitted = previous if candidate[:3] > previous[:3] else candidate
            excluded.append({"event_id": omitted[2], "kind": kind,
                             "input_sha256": omitted[3]["event_input_sha256"], "reason": "OLDER_FACTOR_SNAPSHOT"})
        if previous is None or candidate[:3] > previous[:3]:
            selected[kind] = candidate
    factors = [selected[kind][3] for kind in _KINDS if kind in selected]
    shown_exclusions = sorted(excluded, key=lambda row: row["reason"] == "OLDER_FACTOR_SNAPSHOT")[:12]
    base.update({"factors": factors, "excluded_events": shown_exclusions,
                 "coverage": {"input_events": len(events), "selected_events": len(factors),
                              "excluded_events": len(excluded), "excluded_details_shown": len(shown_exclusions),
                              "excluded_details_omitted": len(excluded) - len(shown_exclusions),
                              "excluded_reason_counts": dict(Counter(row["reason"] for row in excluded)),
                              "selection": "latest_release_per_kind_no_invalid_latest_fallback"}})
    if not factors:
        return {**base, "reason": "NO_USABLE_OFFICIAL_FACTOR"}

    cpi = selected.get("CPI")
    payroll = selected.get("NFP")
    price = cpi[3]["economic_reading"]["observation"] if cpi else None
    jobs = payroll[3]["economic_reading"]["observation"] if payroll else None
    aligned = price is not None and jobs is not None and price["data_period"] == jobs["data_period"]
    yield_proxy = cpi[3]["reaction"]["transmission"].get("US2Y") if cpi else None
    checks = {
        "inflation_pace_lower": (False if price["value"] < 0 else None if price["pace"] == "UNKNOWN"
                                 else price["pace"] == "LOWER") if price else None,
        "payroll_increased": jobs["value"] > 0 if jobs else None,
        "payroll_decreased": jobs["value"] < 0 if jobs else None,
        "same_month": aligned if price is not None and jobs is not None else None,
        "yield_direction_proxy_negative": yield_proxy < 0 if yield_proxy is not None else None,
        "basis_not_expired": (all(item[3]["condition_validity"] not in {"EXPIRED", "UNKNOWN_INVALID_EXPIRY"}
                                  for item in (cpi, payroll)) if cpi and payroll else None),
    }
    paths = []
    for key, title, payroll_check, favorable, opposite in (
        ("INFLATION_SOFTENING_DEMAND_HELD", "물가 압력 완화·수요 유지 조건", "payroll_increased",
         "기업 수요가 유지되고 실제 자금조달/통화 노출이 맞으면 할인율·조달비용 경로를 검토",
         "고용 증가만으로 소비·GDP·기업 주문 유지를 확정할 수 없고 신용 악화·가격 부담이 상쇄할 수 있음"),
        ("INFLATION_SOFTENING_DEMAND_WEAK", "물가 압력 완화·수요 약화 조건", "payroll_decreased",
         "조달비용 개선 가능성과 함께 기업 수요/이익 감소를 대조",
         "공급 정상화·노동공급·CES/CPS 구성/정정이 다른 해석을 만들며 금리 하락을 매수 근거로 단정하지 않음"),
    ):
        required = {name: checks[name] for name in (
            "inflation_pace_lower", payroll_check, "same_month", "yield_direction_proxy_negative", "basis_not_expired",
        )}
        status = "CONTRADICTED_INPUTS" if any(value is False for value in required.values()) else (
            "PARTIAL_SUPPORT" if all(value is True for value in required.values()) else "INSUFFICIENT_INPUTS")
        if required["basis_not_expired"] is False:
            status = "INVALIDATED_OR_UNKNOWN_EXPIRY"
        paths.append({"key": key, "title": title, "status": status, "observed_conditions": required,
                      "favorable_if_confirmed": favorable, "opposite_case": opposite,
                      "still_required": ["GDP·소비·주문 구성", "실제 금리·신용·DXY/USDKRW 대조",
                                         "기업별 매출/원가 통화·헤지·변동금리/만기·현금흐름·이익 변화",
                                         "가격 부담·상대강도·정산 수급·유동성·전략 자격·무효화/만료"],
                      "basis_event_ids": [factor["event_id"] for factor in factors if factor["kind"] in {"CPI", "NFP"}]})
    comparison = build_financial_comparison(analysis)
    dimensions = [row for component in (analysis.us_research.components if analysis.us_research else ())
                  if component.key == "segment_facts" for row in component.records]
    base.update({"status": "OBSERVED_INPUTS_CONDITIONAL_REVIEW", "conditional_paths": paths,
                 "company_inputs": {
                     "financial_comparison_status": comparison["status"],
                     "financial_comparison_sha256": _hash(comparison),
                     "financial_comparison_path": "/company_facts/financial_comparison",
                     "business_comparison": build_business_comparison(analysis),
                     "business_fact_count": len(analysis.business_facts),
                     "dimension_fact_count": len(dimensions),
                     "verified_quantity_count": sum(row.xbrl_evidence is not None and row.xbrl_evidence.value_status == "OBSERVED" for row in dimensions),
                     "exposure_effect_status": "NOT_EVALUATED_CURRENCY_HEDGE_CUSTOMERS_FINANCING_REQUIRED",
                     "business_source_path": "/business_facts",
                     "dimension_source_path": "/us_research/components/segment_facts",
                     "price_and_strategy_status": "NOT_EVALUATED_NO_NEW_ELIGIBILITY",
                 }})
    return base


def project_company_macro_context(review: Mapping[str, Any]) -> dict[str, Any]:
    """Exact results with full source in the original packet, not duplicated in model transport."""
    projected = copy.deepcopy(dict(review))
    candidate = projected.get("candidate_review")
    if isinstance(candidate, dict) and "source_inputs" in candidate:
        candidate.pop("source_inputs")
        candidate["source_input_reference"] = {"source_input_sha256": candidate["source_input_sha256"],
            "source_path": "/macro_review/candidate_review/source_inputs"}
    company = projected.get("company_inputs")
    comparison = company.get("business_comparison") if isinstance(company, Mapping) else None
    if not isinstance(comparison, dict) or "source_inputs" not in comparison:
        return projected
    source = comparison.pop("source_inputs")
    component = source.get("component")
    rows = component.get("records", []) if isinstance(component, Mapping) else []
    comparison["source_input_reference"] = {
        "schema": "company_business_source_reference.v1", "source_input_sha256": comparison["source_input_sha256"],
        "source_path": "/macro_review/company_inputs/business_comparison/source_inputs",
        "source_metadata": {**{k: v for k, v in source.items() if k != "component"},
                            "component": {k: v for k, v in component.items() if k != "records"} if isinstance(component, Mapping) else None},
    }
    documents: list[dict[str, Any]] = []
    document_indices = {}
    records = []
    for row in rows:
        proof = row.get("xbrl_evidence") or {}
        document = {"source_url": row["source_url"], **{key: proof.get(key) for key in (
            "document_sha256", "accepted_at", "publication_clock_basis", "document_capture_status",
        )}}
        document_key = tuple(document.values())
        if document_key not in document_indices:
            document_indices[document_key] = len(documents)
            documents.append(document)
        records.append([row["record_id"], _hash(row), document_indices[document_key],
                        proof.get("context_id"), proof.get("locator")])
    # Table columns and document indexes compress repetition, never select/truncate observations.
    from stockbot.analysis.llm_prompt_budget import compact_tabular_json

    packed_documents = compact_tabular_json(documents, share_constants=True)
    comparison["source_documents"] = ({key.removeprefix("$"): value for key, value in packed_documents.items()}
        if isinstance(packed_documents, dict) else packed_documents)
    comparison["source_records"] = {"columns": ["record_id", "record_sha256",
        "source_document_index", "context_id", "locator"], "rows": records}
    indices = {row[0]: index for index, row in enumerate(records)}
    comparison["dispositions"] = {"columns": ["source_record_index", "status", "reason"],
        "rows": [[indices[row["record_id"]], row["status"], row["reason"]] for row in comparison["dispositions"]]}
    if comparison["rows"]:
        comparison["selection"] = comparison["rows"][0]["selection"]
        comparison["comparison"] = comparison["rows"][0]["comparison"]
        bases = []
        domains = []
        for row in comparison["rows"]:
            row.pop("selection")
            row.pop("comparison")
            domain = row.pop("domain")
            base = {key: value for key, value in domain.items() if key != "dimensions"}
            if base not in bases:
                bases.append(base)
            domains.append({"base_index": bases.index(base), "dimensions": domain["dimensions"]})
            row["domain_index"] = len(domains) - 1
            for key in ("current", "prior"):
                row[f"{key}_record_indices"] = [indices[item] for item in row.pop(f"{key}_record_ids")]
        comparison["domain_bases"] = bases
        comparison["domains"] = domains
        packed = compact_tabular_json(comparison["rows"], share_constants=True)
        if isinstance(packed, dict):
            comparison["rows"] = {key.removeprefix("$"): value for key, value in packed.items()}
        else:
            columns = list(comparison["rows"][0])
            comparison["rows"] = {"columns": columns, "rows": [[row[key] for key in columns] for row in comparison["rows"]]}
    else:
        comparison["rows"] = {"columns": [], "rows": []}
    for index, factor in enumerate(projected.get("factors", [])):
        # Numeric observations, units, windows and conditions stay exact; duplicate original
        # transport receipts are referenced in the immutable full macro block.
        for key in ("reaction_source_receipt",):
            if key in factor:
                body = factor.pop(key)
                factor[f"{key}_reference"] = {"sha256": _hash(body),
                    "source_path": f"/macro_review/factors/{index}/{key}"}
        economic = factor.get("economic_reading", {})
        if "source_receipt" in economic:
            body = economic.pop("source_receipt")
            economic["source_receipt_reference"] = {"sha256": _hash(body),
                "source_path": f"/macro_review/factors/{index}/economic_reading/source_receipt"}
        reaction = factor.get("reaction", {})
        validation = reaction.get("reaction_validation", {})
        for axis_index, axis in enumerate(validation.get("axes", [])):
            axis["measurement_source_reference"] = {"sha256": _hash(axis),
                "source_path": f"/macro_review/factors/{index}/reaction/reaction_validation/axes/{axis_index}"}
            for key in ("baseline_close", "baseline_bar_end_epoch", "raw_sha256"):
                axis.pop(key, None)
            for window in axis.get("windows", []):
                for key in ("raw_value", "bar_end_epoch", "endpoint_close"):
                    window.pop(key, None)
    projected["prompt_projection"] = {"schema": "company_macro_prompt.v1",
        "mode": "EXACT_RESULTS_WITH_FULL_BUSINESS_SOURCE_REFERENCE", "source_block_sha256": _hash(review),
        "source_path": "/macro_review"}
    return projected
