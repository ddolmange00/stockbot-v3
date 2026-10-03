"""Actual native registration -> retained research -> publication fence evidence."""
from __future__ import annotations

import copy
import json
from dataclasses import replace

import pytest
from starlette.testclient import TestClient

from stockbot.analysis import knowledge_history
from stockbot.analysis.analysis_artifact_history import (
    AnalysisArtifactHistoryUnavailable,
    AnalysisArtifactPublicationConflict,
)
from stockbot.analysis.company_research_advisor import (
    cached_company_macro_review,
    generate_company_research_advice,
)
from stockbot.analysis.knowledge_base import register_knowledge
from stockbot.analysis.knowledge_publication import _hash, valid_knowledge_receipt
from stockbot.shared.paths import (
    company_research_advice_path,
    knowledge_history_lake_dir,
    knowledge_item_path,
)
from stockbot.shared.utils.atomic_json import write_json
from stockbot.surface.dashboard.app import create_app
from tests.unit.test_analysis_artifact_history import _macro_source
from tests.unit.test_company_research_advisor import _valid_output
from tests.unit.test_knowledge_publication import _item, _research


def _registration_source(tmp_path, monkeypatch):
    _, analysis, _, context, pin = _macro_source(tmp_path)
    root = tmp_path / "knowledge"
    normal = _item()
    stale = replace(normal, item_id="b" * 32, content="previous locally published reference")
    legacy = replace(normal, item_id="e" * 32, registered_at="unknown", content="legacy original reference")
    pending = replace(normal, item_id="f" * 32, content="current bytes without confirmed publication")
    for item in (normal, stale):
        assert register_knowledge(item, knowledge_root=root)[1] is None
    write_json(knowledge_item_path(root, legacy.kind, legacy.item_id), legacy.to_dict())
    write_json(knowledge_item_path(root, stale.kind, stale.item_id), replace(stale, content="uncoordinated reference correction").to_dict())
    put = knowledge_history._put
    def fail_receipt(root, rows):
        if rows[0][1] == knowledge_history.PUBLISHED:
            raise OSError("fixture publication confirmation failure")
        return put(root, rows)
    with monkeypatch.context() as patch:
        patch.setattr(knowledge_history, "_put", fail_receipt)
        saved, reason = register_knowledge(pending, knowledge_root=root)
        assert saved is None and "되돌리지" in reason
    return root, {"analysis": analysis, "state_dir": tmp_path / "state", "knowledge_root": root,
                  "context": context, "publication_source": pin}


def test_real_links_distinguish_confirmed_legacy_failed_and_uncoordinated_source_before_model(tmp_path, monkeypatch):
    _, args = _registration_source(tmp_path, monkeypatch)
    seen = []
    def generate(_model, facts):
        encoded = json.dumps(facts, ensure_ascii=False)
        assert all(value in encoded for value in ("로컬_등록_연결", "MATCHED_LOCAL_PUBLICATION",
            "LATEST_ATTEMPT_NOT_CONFIRMED_PUBLISHED", "CURRENT_BYTES_DIFFER_FROM_LATEST_PUBLICATION"))
        seen.append(encoded)
        return _valid_output()
    advice, hit = generate_company_research_advice(generate_fn=generate, **args)
    assert not hit
    assert len(seen) == 1
    receipt = advice["knowledge_input_receipt"]
    assert receipt["schema"] == "company_knowledge_input_receipt.v3"
    links = receipt["input_document"]["registration_capture"]
    by_id = {row["path"].split("/")[1].removesuffix(".json"): row for row in links["items"]}
    assert by_id["a" * 32]["status"] == "MATCHED_LOCAL_PUBLICATION"
    assert by_id["e" * 32]["reason"] == "NO_VISIBLE_OBSERVATION_NOT_A_PAST_ABSENCE_RECEIPT"
    assert by_id["f" * 32]["reason"] == "LATEST_ATTEMPT_NOT_CONFIRMED_PUBLISHED"
    assert by_id["b" * 32]["reason"] == "CURRENT_BYTES_DIFFER_FROM_LATEST_PUBLICATION"
    assert "current_items" not in json.dumps(receipt) and "registration_head_text" not in advice
    assert len(receipt["input_document"]["selected_items"]) == 3
    assert len(advice["fact_sheet"]["참고_자료"]["로컬_등록_연결"]) == 3
    assert valid_knowledge_receipt(receipt, advice["research_basis_receipt"], generated_at_utc=advice["generated_at_utc"])
    assert cached_company_macro_review(advice)[1] == "CAPTURED_RESEARCH_INPUT"
    same, hit = generate_company_research_advice(generate_fn=lambda *_: pytest.fail("unchanged local observations called model"), **args)
    assert hit and same == advice


def test_registration_A_B_A_during_model_is_not_hidden_by_identical_final_source_bytes(tmp_path):
    root, args = _research(tmp_path)
    generate_company_research_advice(generate_fn=lambda *_: _valid_output(), **args)
    cache = company_research_advice_path(args["state_dir"], "KR", "005930")
    before, source = cache.read_bytes(), knowledge_item_path(root, _item().kind, _item().item_id).read_bytes()
    def generate(*_):
        for item in (_item("intermediate B"), _item()):
            assert register_knowledge(item, knowledge_root=root)[1] is None
        assert knowledge_item_path(root, _item().kind, _item().item_id).read_bytes() == source
        return _valid_output()
    with pytest.raises(AnalysisArtifactPublicationConflict):
        generate_company_research_advice(generate_fn=generate, force=True, **args)
    assert cache.read_bytes() == before


def test_registration_A_B_A_after_publication_returns_api_conflict_and_keeps_published_original(tmp_path):
    _macro_source(tmp_path)
    state, root = tmp_path / "state", tmp_path / "knowledge"
    assert register_knowledge(_item(), knowledge_root=root)[1] is None
    def research(*args, **kwargs):
        advice, hit = generate_company_research_advice(*args, generate_fn=lambda *_: _valid_output(), **kwargs)
        for item in (_item("intermediate B"), _item()):
            assert register_knowledge(item, knowledge_root=root)[1] is None
        return advice, hit
    with TestClient(create_app(state, tmp_path / "ledger", observe_dir=tmp_path / "observe",
                              surface_snapshot_path=tmp_path / "none.json", knowledge_root=root,
                              company_research_fn=research)) as client:
        response = client.post("/api/stock/research", json={"market": "KR", "symbol": "005930"})
        assert response.status_code == 409 and response.json()["error_code"] == "RESEARCH_PUBLICATION_CONFLICT"
    path = company_research_advice_path(state, "KR", "005930")
    original = json.loads(path.read_bytes())
    published = original["knowledge_input_receipt"]["input_document"]["registration_capture"]["items"][0]["latest_events"][0]
    current = knowledge_history.knowledge_registration_history(root, _item().kind, _item().item_id)[-1]
    assert current["document_sha256"] == published["document_sha256"] and current["event_id"] != published["event_id"]


def test_corrupt_registration_archive_is_not_empty_legacy_input_or_permission_to_call_model(tmp_path):
    root, args = _research(tmp_path)
    generate_company_research_advice(generate_fn=lambda *_: _valid_output(), **args)
    path = company_research_advice_path(args["state_dir"], "KR", "005930")
    before = path.read_bytes()
    pointer = next((knowledge_history_lake_dir(root) / "knowledge_events").rglob("CURRENT"))
    pointer.write_text("broken generation")
    with pytest.raises(AnalysisArtifactHistoryUnavailable):
        generate_company_research_advice(generate_fn=lambda *_: pytest.fail("corrupt history called model"), **args)
    assert path.read_bytes() == before


def test_offline_registration_link_rejects_rehashed_foreign_parent_future_and_downgrade(tmp_path):
    _, args = _research(tmp_path)
    advice, _ = generate_company_research_advice(generate_fn=lambda *_: _valid_output(), **args)
    for operation in ("future", "parent", "identity", "state", "downgrade", "null_date_policy"):
        bad = copy.deepcopy(advice)
        receipt = bad["knowledge_input_receipt"]
        doc = receipt["input_document"]
        row = doc["registration_capture"]["items"][0]
        if operation == "future":
            row["latest_events"][0]["observed_at_ns"] = 2**63 - 1
        elif operation == "parent":
            row["preparations"] = []
        elif operation == "identity":
            row["latest_events"][0]["item_id"] = "f" * 32
        elif operation == "state":
            row.update(status="UNCONFIRMED_LOCAL_PUBLICATION", reason="LATEST_ATTEMPT_NOT_CONFIRMED_PUBLISHED")
        elif operation == "downgrade":
            receipt["schema"] = "company_knowledge_input_receipt.v2"
        else:
            doc["retrieval_receipt"]["request"]["publication_date_policy"] = None
        receipt["input_document_sha256"] = _hash(doc)
        receipt["registration_input_sha256"] = _hash(doc["registration_capture"])
        bad["research_basis_receipt"]["knowledge_registration_sha256"] = receipt["registration_input_sha256"]
        bad["research_basis_fingerprint"] = _hash(bad["research_basis_receipt"])
        bad["knowledge_publication_source_requirement"]["source_receipt"] = {k: v for k, v in receipt.items() if k != "input_document"}
        assert not valid_knowledge_receipt(receipt, bad["research_basis_receipt"], generated_at_utc=bad["generated_at_utc"]), operation
        assert cached_company_macro_review(bad)[1] == "NOT_READY_REFERENCE_RECEIPT", operation


def test_future_local_observations_do_not_enter_retained_reference_or_borrow_cache_clock(tmp_path, monkeypatch):
    from stockbot.analysis import knowledge_publication
    _, args = _research(tmp_path)
    monkeypatch.setattr(knowledge_publication, "utc_now_iso", lambda: "2026-08-05T00:00:00Z")
    first, _ = generate_company_research_advice(generate_fn=lambda *_: _valid_output(), **args)
    row = first["knowledge_input_receipt"]["input_document"]["registration_capture"]["items"][0]
    assert row["latest_events"] == [] and row["preparations"] == []
    assert row["reason"] == "NO_VISIBLE_OBSERVATION_NOT_A_PAST_ABSENCE_RECEIPT"
    monkeypatch.setattr(knowledge_publication, "utc_now_iso", lambda: "2026-08-05T00:00:00.500000Z")
    second, hit = generate_company_research_advice(generate_fn=lambda *_: _valid_output(), **args)
    assert not hit and second["knowledge_input_receipt"]["captured_at_utc"] != first["knowledge_input_receipt"]["captured_at_utc"]
