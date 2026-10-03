"""Restore missing SEC context periods from pinned bytes into a research-only child.

No source record, original analysis, price, scoring rule or original decision is rewritten.
The explicit retrospective receipt prevents candidate qualification even after restoration.
"""
from __future__ import annotations

import hashlib
import json
import sqlite3
from collections.abc import Callable, Sequence
from copy import deepcopy
from dataclasses import replace
from datetime import datetime
from pathlib import Path

from stockbot.analysis.build_company_analysis import content_analysis_id
from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
from stockbot.markets.us.sources.sec_document_cache import CACHE_FILENAME, read_pinned_document
from stockbot.markets.us.sources.sec_research import extract_segment_records
from stockbot.markets.us.sources.sec_submissions import SecFiling
from stockbot.shared.contracts.company_analysis import (
    AnalysisReprocessingReceipt,
    CompanyAnalysis,
    CompanyAnalysisContractError,
    parse_company_analysis,
)

POLICY_REVISION = "sec_dimension_context_restoration.v1"
_PERIOD_FIELDS = frozenset({"period_start", "period_end", "period_kind"})


class NoContextRestorationNeeded(ValueError):
    """No missing source period keys; do not treat a healthy legacy/complete row as repaired."""


def _digest(value: object) -> str:
    return hashlib.sha256(json.dumps(value, ensure_ascii=False, sort_keys=True,
        separators=(",", ":"), allow_nan=False).encode()).hexdigest()


def _instant(value: str) -> datetime:
    instant = datetime.fromisoformat(value.replace("Z", "+00:00"))
    if instant.tzinfo is None:
        raise CompanyAnalysisContractError("source restoration clock requires a timezone")
    return instant


def restore_sec_dimension_contexts(
    parent_text: str, *, fetch_bytes: Callable[[str], bytes], reprocessed_at: str,
) -> CompanyAnalysis:
    """Pure, strict restoration; bytes loader must be local/read-only in offline jobs.

    Only absent period keys are filled. Every other proof field, record identity and displayed
    period/value must agree with a fresh extraction from the original document SHA256.
    A missing/mismatched document or any other damaged field refuses the entire child.
    """
    raw = json.loads(parent_text)
    if not isinstance(raw, dict) or raw.get("identity", {}).get("market") != "US":
        raise CompanyAnalysisContractError("SEC context restoration requires a US analysis object")
    if _instant(reprocessed_at) < _instant(raw["pit_cutoff"]):
        raise CompanyAnalysisContractError("source restoration cannot predate the original cutoff")
    research = raw.get("us_research")
    if not isinstance(research, dict) or not isinstance(research.get("components"), list):
        raise CompanyAnalysisContractError("source restoration requires the preserved research bundle")
    components = [item for item in research["components"] if isinstance(item, dict) and item.get("key") == "segment_facts"]
    if len(components) != 1 or not isinstance(components[0].get("records"), list):
        raise CompanyAnalysisContractError("source restoration requires exactly one dimension component")
    component = components[0]
    original_revision = component["revision"]
    restored_ids: list[str] = []
    extracted: dict[tuple[str, str], dict[str, dict]] = {}
    for record in component["records"]:
        if not isinstance(record, dict) or not isinstance(record.get("xbrl_evidence"), dict):
            continue  # Legacy ungrounded rows remain ungrounded; they are never upgraded by guess.
        proof = record["xbrl_evidence"]
        missing = _PERIOD_FIELDS - proof.keys()
        if not missing:
            continue
        url, document_sha = record.get("source_url"), proof.get("document_sha256")
        if not isinstance(url, str) or not isinstance(document_sha, str):
            raise CompanyAnalysisContractError("source restoration requires pinned URL/document SHA256")
        key = (url, document_sha)
        if key not in extracted:
            filings = [item for item in raw.get("disclosures", []) if isinstance(item, dict)
                       and item.get("source_url") == url and item.get("receipt_no") == proof.get("accession_number")]
            if len(filings) != 1 or filings[0].get("form_type") not in {"10-Q", "10-Q/A", "10-K", "10-K/A"}:
                raise CompanyAnalysisContractError("source restoration requires matching original filing metadata")
            filing = filings[0]
            accepted = _instant(filing["filed_at"])
            if accepted != _instant(proof["accepted_at"]) or accepted > _instant(raw["pit_cutoff"]):
                raise CompanyAnalysisContractError("source restoration filing acceptance differs or follows original cutoff")
            body = fetch_bytes(url)
            if not isinstance(body, bytes) or hashlib.sha256(body).hexdigest() != document_sha:
                raise CompanyAnalysisContractError("source restoration document SHA256 differs from original proof")
            metadata = SecFiling(accession_number=filing["receipt_no"], filed_date=accepted.date().isoformat(),
                accepted_at=proof["accepted_at"], report_date=None, form=filing["form_type"],
                primary_document=url.rsplit("/", 1)[-1], items=(), archive_url=url)
            extracted[key] = {row.record_id: row.to_dict() for row in extract_segment_records(body, metadata)}
        fresh = extracted[key].get(record.get("record_id"))
        if fresh is None:
            raise CompanyAnalysisContractError("source restoration cannot locate the exact original fact within the extraction bound")
        fresh_proof = fresh["xbrl_evidence"]
        if _digest({k: v for k, v in proof.items() if k not in _PERIOD_FIELDS}) != _digest(
                {k: v for k, v in fresh_proof.items() if k not in _PERIOD_FIELDS}):
            raise CompanyAnalysisContractError("source restoration refuses changed non-period source evidence")
        if any(proof[k] != fresh_proof[k] for k in _PERIOD_FIELDS - missing):
            raise CompanyAnalysisContractError("source restoration refuses conflicting preserved period evidence")
        if any(record.get(k) != fresh.get(k) for k in ("record_id", "kind", "title", "period", "source_url", "metrics")):
            raise CompanyAnalysisContractError("source restoration refuses changed original record/value/period")
        proof.update({k: fresh_proof[k] for k in missing})
        restored_ids.append(record["record_id"])
    if not restored_ids:
        raise NoContextRestorationNeeded("source restoration found no missing context period keys")

    component["revision"] = "sec_context_restored_" + _digest(component)[:24]
    original_snapshot_revision = research["source_revision"]
    research["source_revision"] = "us_research_restored_" + _digest(research)[:24]
    evidence = raw.get("evidence")
    if not isinstance(evidence, dict) or not isinstance(evidence.get("sections"), list):
        raise CompanyAnalysisContractError("source restoration requires the original evidence manifest")
    manifests = [item for item in evidence["sections"] if isinstance(item, dict) and item.get("section") == "us_research"
                 and item.get("revision") == original_snapshot_revision]
    if len(manifests) != 1 or original_revision not in manifests[0].get("member_revisions", []):
        raise CompanyAnalysisContractError("source restoration research component is not pinned by the original manifest")
    manifest = manifests[0]
    manifest["revision"] = research["source_revision"]
    manifest["member_revisions"] = [component["revision"] if item == original_revision else item
                                     for item in manifest["member_revisions"]]
    evidence["evidence_set_id"] = "evidence_" + _digest(evidence["sections"])[:24]
    parent_id = raw["analysis_id"]
    raw["analysis_id"] = "pending_source_restoration"
    raw["revision"] += "+" + POLICY_REVISION
    raw["reprocessing"] = AnalysisReprocessingReceipt(
        parent_analysis_id=parent_id, reprocessed_at=reprocessed_at, policy_revision=POLICY_REVISION,
        basis_revision=research["source_revision"], schema_version="analysis_reprocessing.v2",
        parent_document_sha256=hashlib.sha256(parent_text.encode()).hexdigest(), corrected_section="us_research",
    ).to_dict()
    raw["missing_capabilities"] = list(dict.fromkeys([
        *raw.get("missing_capabilities", []), "retrospective_sec_source_restoration_not_strategy_input",
    ]))
    child = parse_company_analysis(deepcopy(raw))
    body = child.to_dict()
    body.pop("schema_version")
    body.pop("analysis_id")
    return replace(child, analysis_id=content_analysis_id(body))


def restore_stored_sec_dimension_contexts(
    observe_dir: str | Path, *, reprocessed_at: str, limit: int, dry_run: bool,
    symbols: Sequence[str] | None = None,
) -> dict[str, object]:
    """Existing analysis lake/cache batch; no provider requests, originals retained, Rust CAS writes."""
    if isinstance(limit, bool) or limit <= 0:
        raise ValueError("SEC source restoration limit must be positive")
    root = Path(observe_dir)
    store = CompanyAnalysisStore(root)
    result: dict[str, object] = {"policy": POLICY_REVISION, "dry_run": dry_run,
        "inspected": 0, "restored": 0, "saved": 0, "unchanged": 0, "errors": [], "skipped": []}
    targets = None if symbols is None else {symbol.strip().upper() for symbol in symbols}
    index = store.index("US")
    if targets is not None:
        absent = targets - {item["symbol"] for item in index}
        result["errors"].extend({"symbol": symbol, "reason": "ANALYSIS_MISSING"} for symbol in sorted(absent))
        index = [item for item in index if item["symbol"] in targets]
    for item in index[:limit]:
        symbol, parent_id = item["symbol"], item["analysis_id"]
        result["inspected"] += 1
        try:
            parent_text = store.load_text("US", symbol, analysis_id=parent_id)
            if parent_text is None:
                raise CompanyAnalysisContractError("pinned parent disappeared")
            raw = json.loads(parent_text)
            pins = {row["source_url"]: row["xbrl_evidence"]["document_sha256"]
                for component in (raw.get("us_research") or {}).get("components", []) if component.get("key") == "segment_facts"
                for row in component.get("records", []) if isinstance(row.get("xbrl_evidence"), dict)}
            child = restore_sec_dimension_contexts(parent_text,
                fetch_bytes=lambda url, pins=pins: read_pinned_document(root / CACHE_FILENAME, url, pins[url]),
                reprocessed_at=reprocessed_at)
            result["restored"] += 1
            if not dry_run:
                report = store.save_restoration_if_current(child)
                result["saved"] += report["added"]
                result["unchanged"] += report["unchanged"]
        except NoContextRestorationNeeded as exc:
            result["skipped"].append({"symbol": symbol, "parent_analysis_id": parent_id, "reason": str(exc)})
        except (OSError, ValueError, KeyError, TypeError, sqlite3.Error) as exc:
            result["errors"].append({"symbol": symbol, "parent_analysis_id": parent_id, "reason": str(exc)[:350]})
    return result
