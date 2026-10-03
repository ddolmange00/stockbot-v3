from __future__ import annotations

import hashlib
import json
import sqlite3
from copy import deepcopy
from dataclasses import replace

import pytest

from stockbot.analysis.analyze_symbol import build_full_analysis_view, build_quick_analysis_view
from stockbot.analysis.company_analysis_store import CompanyAnalysisStore, document_text
from stockbot.analysis.company_decision_packet import build_company_decision_packet
from stockbot.analysis.company_research_advisor import (
    _deduplicate_financial_flows,
    build_company_research_facts,
)
from stockbot.analysis.nominate_candidate import check_analysis_candidate_consistency
from stockbot.analysis.restore_sec_dimension_contexts import (
    restore_sec_dimension_contexts,
    restore_stored_sec_dimension_contexts,
)
from stockbot.markets.us.sources.sec_document_cache import SecDocumentCache, read_pinned_document
from stockbot.shared.contracts.company_analysis import (
    CompanyAnalysisContractError,
    parse_company_analysis,
)
from tests.unit.test_data_jobs import in_process as in_process
from tests.unit.test_nominate_candidate import NOW, _analysis
from tests.unit.test_sec_research import _dimension_analysis, _document, _fact, _filing

RESTORED_AT = "2026-05-03T00:00:00Z"


def _parent():
    raw = _dimension_analysis().to_dict()
    filing = _filing()
    # The fixture URL follows the same accession folder contract as production.
    url = "https://www.sec.gov/Archives/edgar/data/1/000000000126000001/x.htm"
    for row in raw["us_research"]["components"][0]["records"]:
        row["source_url"] = url
        for key in ("period_start", "period_end", "period_kind"):
            del row["xbrl_evidence"][key]
    raw["disclosures"] = [{"receipt_no": filing.accession_number, "title": "fixture filing",
        "filed_at": filing.accepted_at, "risk_level": "INFO", "source_revision": "fixture-filing",
        "form_type": filing.form, "source_url": url}]
    raw["evidence"]["sections"].append({"source": "fixture", "section": "disclosures", "revision": "fixture-filing",
        "as_of": filing.accepted_at, "health": "LIVE"})
    return raw


def test_pinned_context_restore_produces_distinct_durable_child_and_preserves_parent(tmp_path):
    raw = _parent()
    parent_text = json.dumps(raw, ensure_ascii=False)
    before = deepcopy(raw)
    child = restore_sec_dimension_contexts(parent_text, fetch_bytes=lambda url: _document(_fact()), reprocessed_at=RESTORED_AT)
    assert raw == before
    proof = child.us_research.components[0].records[0].xbrl_evidence
    assert (proof.period_start, proof.period_end, proof.period_kind) == ("2026-01-01", "2026-03-31", "DURATION")
    assert child.analysis_id != raw["analysis_id"] and child.pit_cutoff == raw["pit_cutoff"]
    assert child.reprocessing.parent_analysis_id == raw["analysis_id"]
    assert child.reprocessing.parent_document_sha256 == hashlib.sha256(parent_text.encode()).hexdigest()
    assert child.reprocessing.basis_revision == child.us_research.source_revision
    assert child.reprocessing.schema_version == "analysis_reprocessing.v2"
    assert parse_company_analysis(child.to_dict()) == child
    for builder in (build_quick_analysis_view, build_full_analysis_view):
        assert builder(child).to_dict()["reprocessing"] == child.reprocessing.to_dict()
    store = CompanyAnalysisStore(tmp_path / "observe")
    # The legacy invalid parent is retained verbatim by the lake; typed reads report it.
    from stockbot.shared.analysis_lake import deep_put
    deep_put(store.lake_dir, "US", [parent_text], writer="fixture-legacy-context")
    store.save(child)
    assert store.load("US", "FIX") == child
    assert store.load_text("US", "FIX", analysis_id=raw["analysis_id"]) == parent_text
    with pytest.raises(CompanyAnalysisContractError):
        store.load("US", "FIX", analysis_id=raw["analysis_id"])


@pytest.mark.parametrize("damage", ["body", "value", "unit", "context", "record", "partial_period", "metadata", "future", "basis"])
def test_restore_refuses_to_reinterpret_a_changed_or_unproven_fact(damage):
    raw = _parent()
    row = raw["us_research"]["components"][0]["records"][0]
    body = _document(_fact())
    at = RESTORED_AT
    if damage == "body":
        body += b"changed"
    elif damage == "value":
        row["xbrl_evidence"]["decoded_value"] = 0
    elif damage == "unit":
        row["xbrl_evidence"]["unit_measures"] = ["{http://www.xbrl.org/2003/iso4217}EUR"]
    elif damage == "context":
        row["xbrl_evidence"]["context_id"] = "other"
    elif damage == "record":
        row["record_id"] = "unretained"
    elif damage == "partial_period":
        row["xbrl_evidence"]["period_end"] = "2025-12-31"
    elif damage == "metadata":
        raw["disclosures"] = []
    elif damage == "future":
        at = "2026-05-01T00:00:00Z"
    else:
        raw["evidence"]["sections"][0]["member_revisions"] = ["unrelated"]
    with pytest.raises(ValueError):
        restore_sec_dimension_contexts(json.dumps(raw), fetch_bytes=lambda url: body, reprocessed_at=at)


def test_source_restoration_never_qualifies_a_candidate_even_after_it_is_available():
    child = restore_sec_dimension_contexts(json.dumps(_parent()), fetch_bytes=lambda url: _document(_fact()), reprocessed_at=RESTORED_AT)
    document = _analysis()
    document["quick"]["reprocessing"] = child.reprocessing.to_dict()
    verdict = check_analysis_candidate_consistency(document, candidate_bar_revision="bars.rev1", candidate_asof=NOW.isoformat())
    assert not verdict.ok and verdict.code == "ANALYSIS_SOURCE_RESTORATION_RESEARCH_ONLY"


def test_restoration_clock_section_and_source_basis_are_not_optional():
    child = restore_sec_dimension_contexts(json.dumps(_parent()), fetch_bytes=lambda url: _document(_fact()), reprocessed_at=RESTORED_AT)
    for changes in ({"parent_document_sha256": None}, {"corrected_section": "technicals"}, {"schema_version": "analysis_reprocessing.v1"}):
        with pytest.raises(CompanyAnalysisContractError):
            replace(child.reprocessing, **changes)
    with pytest.raises(CompanyAnalysisContractError, match="basis differs"):
        replace(child, reprocessing=replace(child.reprocessing, basis_revision="unrelated"))


def test_read_only_pinned_cache_never_initializes_evicts_or_refetches(tmp_path):
    path = tmp_path / "sec_documents.sqlite3"
    url = "https://www.sec.gov/Archives/edgar/data/1/000000000126000001/x.htm"
    body = _document(_fact())
    digest = hashlib.sha256(body).hexdigest()
    with pytest.raises(FileNotFoundError):
        read_pinned_document(path, url, digest)
    assert not path.exists()
    cache = SecDocumentCache(path)
    cache.put(url, body)
    cache.close()
    assert read_pinned_document(path, url, digest) == body
    with sqlite3.connect(path) as conn:
        conn.execute("UPDATE documents SET raw_bytes=raw_bytes+1")
    with pytest.raises(ValueError, match="length/hash"):
        read_pinned_document(path, url, digest)
    with sqlite3.connect(path) as conn:
        assert conn.execute("SELECT count(*) FROM documents").fetchone()[0] == 1


def test_batch_preview_and_atomic_write_use_local_bytes_and_keep_the_original(tmp_path):
    observe = tmp_path / "observe"
    observe.mkdir()
    store = CompanyAnalysisStore(observe)
    parent = _parent()
    parent_text = json.dumps(parent)
    from stockbot.shared.analysis_lake import deep_put
    deep_put(store.lake_dir, "US", [parent_text], writer="fixture-parent")
    cache = SecDocumentCache(observe / "sec_documents.sqlite3")
    cache.put(parent["disclosures"][0]["source_url"], _document(_fact()))
    cache.close()
    before = store.load_text("US", "FIX")
    preview = restore_stored_sec_dimension_contexts(observe, reprocessed_at=RESTORED_AT, limit=1, dry_run=True, symbols=["FIX"])
    assert preview["restored"] == 1 and preview["saved"] == 0 and not preview["errors"]
    assert store.load_text("US", "FIX") == before
    written = restore_stored_sec_dimension_contexts(observe, reprocessed_at=RESTORED_AT, limit=1, dry_run=False, symbols=["FIX"])
    assert written["saved"] == 1 and not written["errors"]
    child = store.load("US", "FIX")
    assert child.reprocessing.parent_analysis_id == parent["analysis_id"]
    assert store.load_text("US", "FIX", analysis_id=parent["analysis_id"]) == parent_text
    assert store.save_restoration_if_current(child)["unchanged"] == 1
    repeat = restore_stored_sec_dimension_contexts(observe, reprocessed_at=RESTORED_AT, limit=1, dry_run=False, symbols=["FIX"])
    assert repeat["restored"] == 0 and len(repeat["skipped"]) == 1
    absent = restore_stored_sec_dimension_contexts(observe, reprocessed_at=RESTORED_AT, limit=1, dry_run=True, symbols=["ABSENT"])
    assert absent["errors"][0]["reason"] == "ANALYSIS_MISSING"


def test_conditional_store_refuses_a_competing_parent_instead_of_overwriting_its_inputs(tmp_path):
    parent_text = json.dumps(_parent())
    child = restore_sec_dimension_contexts(parent_text, fetch_bytes=lambda url: _document(_fact()), reprocessed_at=RESTORED_AT)
    store = CompanyAnalysisStore(tmp_path / "observe")
    from stockbot.shared.analysis_lake import deep_put
    deep_put(store.lake_dir, "US", [parent_text], writer="fixture-parent")
    competitor = replace(child, analysis_id="analysis-competitor", revision="competitor")
    store.save(competitor)
    before = store.load_text("US", "FIX")
    with pytest.raises(ValueError, match="ANALYSIS_PARENT_CHANGED"):
        store.save_restoration_if_current(child)
    assert store.load_text("US", "FIX") == before == document_text(competitor)
    assert store.load_text("US", "FIX", analysis_id=child.analysis_id) is None


def test_exact_financial_flow_references_preserve_zero_missing_and_position_values():
    from tests.unit.test_company_research_advisor import _analysis as company_fixture

    base = company_fixture()
    financial = replace(base.financial_periods[0], operating_cash_flow=0., free_cash_flow=None)
    company = replace(base, financial_periods=(financial,))
    facts = build_company_research_facts(company)
    original = build_company_decision_packet(company, company_facts=facts)
    referenced = deepcopy(facts)
    referenced["financial_periods"] = _deduplicate_financial_flows(referenced)
    assert referenced["financial_periods"][0]["comparison_input_index"] == 0
    packet = build_company_decision_packet(company, company_facts=referenced)
    assert packet["position_llm_view"] == original["position_llm_view"]
    inputs = packet["company_facts"]["financial_comparison"]["input_receipts"]
    assert inputs[0]["values"]["operating_cash_flow"] == 0 and inputs[0]["values"]["free_cash_flow"] is None
    for index in (True, 99):
        referenced["financial_periods"][0]["comparison_input_index"] = index
        with pytest.raises(ValueError, match="complete immutable input"):
            build_company_decision_packet(company, company_facts=referenced)
    referenced["financial_periods"][0]["comparison_input_index"] = 0
    referenced["financial_periods"][0]["revenue"] = 0
    with pytest.raises(ValueError, match="replacement flow values"):
        build_company_decision_packet(company, company_facts=referenced)


def test_existing_company_job_restoration_mode_uses_no_analysis_or_provider_runner(in_process):
    from stockbot.shared.analysis_lake import deep_put
    from tests.unit.test_data_jobs import _env_file, _load

    tmp_path = in_process
    observe = tmp_path / "observe"
    observe.mkdir()
    parent = _parent()
    store = CompanyAnalysisStore(observe)
    parent_text = json.dumps(parent)
    deep_put(store.lake_dir, "US", [parent_text], writer="fixture-parent")
    cache = SecDocumentCache(observe / "sec_documents.sqlite3")
    cache.put(parent["disclosures"][0]["source_url"], _document(_fact()))
    cache.close()
    env = _env_file(tmp_path / "producer.env", {"DATA_STATE_DIR": str(tmp_path / "state"), "DATA_OBSERVE_DIR": str(observe)})
    module = _load("company_analysis")

    def never(*args, **kwargs):
        raise AssertionError("context restoration must not run a provider/analysis worker")

    argv = ["--market", "US", "--cwd", str(tmp_path), "--env-file", str(env),
            "--sec-context-restore", "--sec-context-symbol", "FIX"]
    assert module.main([*argv, "--dry-run"], runner=never) == 0
    assert store.load_text("US", "FIX") == parent_text
    assert module.main(argv, runner=never) == 0
    assert store.load("US", "FIX").reprocessing.schema_version == "analysis_reprocessing.v2"
    assert module.main([*argv, "--sec-context-symbol", "ABSENT", "--dry-run"], runner=never) != 0
