"""Canonical reference changes cannot publish a mixed research explanation."""
from __future__ import annotations

import hashlib
import json
from concurrent.futures import ThreadPoolExecutor
from dataclasses import replace
from threading import Event

import pytest
from starlette.testclient import TestClient

from stockbot.analysis import analysis_artifact_history as history
from stockbot.analysis.company_research_advisor import (
    cached_company_macro_review,
    generate_company_research_advice,
)
from stockbot.analysis.knowledge_base import register_knowledge
from stockbot.analysis.knowledge_publication import KnowledgePublicationPin
from stockbot.shared.contracts.knowledge_item import KnowledgeItem
from stockbot.shared.paths import company_research_advice_path, knowledge_item_path
from stockbot.surface.dashboard.app import create_app
from tests.unit.test_analysis_artifact_history import _macro_source, _source
from tests.unit.test_company_research_advisor import _valid_output


def _item(content="original reference"):
    return KnowledgeItem(item_id="a" * 32, kind="SYMBOL_THESIS", title="company evidence",
        content=content, source="b" * 64, registered_at="2026-08-05T00:00:00Z", symbol="005930")


def _research(tmp_path, *, source=True):
    _, analysis, pin = _source(tmp_path)
    root = tmp_path / "knowledge"
    if source:
        assert register_knowledge(_item(), knowledge_root=root)[1] is None
    return root, {"analysis": analysis, "state_dir": tmp_path / "state", "knowledge_root": root,
                  "publication_source": pin}


@pytest.mark.parametrize("existing", [False, True])
def test_registration_or_replacement_during_model_rejects_publication_and_keeps_original(tmp_path, existing):
    root, args = _research(tmp_path, source=existing)
    generate_company_research_advice(generate_fn=lambda *_: _valid_output(), **args)
    path = company_research_advice_path(args["state_dir"], "KR", "005930")
    previous = path.read_bytes()

    def generate(*_):
        assert register_knowledge(_item("changed during model"), knowledge_root=root)[1] is None
        return _valid_output()

    with pytest.raises(history.AnalysisArtifactPublicationConflict):
        generate_company_research_advice(force=True, generate_fn=generate, **args)
    assert path.read_bytes() == previous
    rows = history.captured_artifact_history(args["state_dir"], "KR", "005930", kind="COMPANY_RESEARCH")
    assert len(rows) == 2
    assert all(json.loads(row["document"])["knowledge_input_receipt"]["input_document"]["selected_items"]
               == ([_item().to_dict()] if existing else []) for row in rows)


def test_unchanged_reference_cache_keeps_original_capture_clock_and_exact_bytes(tmp_path):
    _, args = _research(tmp_path)
    first, cached = generate_company_research_advice(generate_fn=lambda *_: _valid_output(), **args)
    assert not cached
    path = company_research_advice_path(args["state_dir"], "KR", "005930")
    previous = path.read_bytes()
    second, cached = generate_company_research_advice(generate_fn=lambda *_: pytest.fail("unchanged source called model"), **args)
    assert cached and second == first and path.read_bytes() == previous
    assert second["knowledge_input_receipt"]["captured_at_utc"] == first["knowledge_input_receipt"]["captured_at_utc"]


def test_reference_writer_waits_during_real_atomic_cache_write_and_then_advances(tmp_path, monkeypatch):
    root, args = _research(tmp_path)
    started, done = Event(), Event()
    write = history.write_json
    future = None

    def register():
        started.set()
        try:
            return register_knowledge(_item("after atomic write"), knowledge_root=root)
        finally:
            done.set()

    with ThreadPoolExecutor(max_workers=1) as pool:
        def guarded_write(path, value):
            nonlocal future
            future = pool.submit(register)
            assert started.wait(2) and not done.wait(.15)
            write(path, value)
        monkeypatch.setattr(history, "write_json", guarded_write)
        generate_company_research_advice(generate_fn=lambda *_: _valid_output(), **args)
        assert future.result(timeout=10)[1] is None
    assert done.is_set()
    path = company_research_advice_path(args["state_dir"], "KR", "005930")
    advice = json.loads(path.read_bytes())
    assert advice["knowledge_input_receipt"]["input_document"]["selected_items"][0]["content"] == "original reference"


def test_reference_callback_failure_releases_reference_and_company_ownership(tmp_path):
    root, args = _research(tmp_path)
    source = KnowledgePublicationPin.capture(root)
    pin = replace(args["publication_source"], knowledge_source=source.with_selection(source.items))
    with pytest.raises(OSError, match="fixture callback"):
        pin.run(lambda: (_ for _ in ()).throw(OSError("fixture callback")))
    assert register_knowledge(_item("after failed callback"), knowledge_root=root)[1] is None
    from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
    CompanyAnalysisStore(tmp_path / "observe").save(replace(args["analysis"], analysis_id="after-reference-callback"))


def test_corrupt_reference_is_not_empty_and_fails_before_model_with_bytes_preserved(tmp_path):
    root, args = _research(tmp_path)
    path = knowledge_item_path(root, _item().kind, _item().item_id)
    path.write_bytes(b"not-json original corrupted material")
    previous = path.read_bytes()
    with pytest.raises(history.AnalysisArtifactHistoryUnavailable):
        generate_company_research_advice(generate_fn=lambda *_: pytest.fail("corrupt source called model"), **args)
    assert path.read_bytes() == previous


def test_source_raw_text_is_preserved_and_cached_receipt_tampering_is_not_ready(tmp_path):
    _, analysis, _, context, pin = _macro_source(tmp_path)
    root = tmp_path / "knowledge"
    assert register_knowledge(_item(), knowledge_root=root)[1] is None
    source = knowledge_item_path(root, _item().kind, _item().item_id)
    raw = (json.dumps(_item().to_dict(), ensure_ascii=False, indent="\t") + "\r\n").encode()
    source.write_bytes(raw)
    advice, _ = generate_company_research_advice(analysis, state_dir=tmp_path / "state",
        knowledge_root=root, context=context, publication_source=pin, generate_fn=lambda *_: _valid_output())
    receipt = advice["knowledge_input_receipt"]
    assert receipt["input_document"]["selected_source_documents"][0]["document_text"].encode() == raw
    assert receipt["input_document"]["corpus_manifest"][0]["raw_sha256"] == hashlib.sha256(raw).hexdigest()
    assert cached_company_macro_review(advice)[1] == "CAPTURED_RESEARCH_INPUT"
    broken = json.loads(json.dumps(advice))
    broken["knowledge_input_receipt"]["input_document"]["selected_items"][0]["content"] = "forged"
    assert cached_company_macro_review(broken)[1] == "NOT_READY_REFERENCE_RECEIPT"
    future = json.loads(json.dumps(advice))
    future["knowledge_input_receipt"]["captured_at_utc"] = "2099-01-01T00:00:00Z"
    assert cached_company_macro_review(future)[1] == "NOT_READY_REFERENCE_RECEIPT"
    missing_clock = json.loads(json.dumps(advice))
    missing_clock["generated_at_utc"] = None
    assert cached_company_macro_review(missing_clock)[1] == "NOT_READY_REFERENCE_RECEIPT"


def test_real_api_reference_creation_returns_409_and_never_exposes_private_input(tmp_path, monkeypatch):
    from stockbot.analysis import company_research_advisor as adviser

    _macro_source(tmp_path)
    state, root = tmp_path / "state", tmp_path / "knowledge"
    monkeypatch.setattr(adviser, "_default_generate", lambda *_: _valid_output())
    with TestClient(create_app(state, tmp_path / "ledger", observe_dir=tmp_path / "observe",
        surface_snapshot_path=tmp_path / "none.json", knowledge_root=root)) as client:
        first = client.post("/api/stock/research", json={"market": "KR", "symbol": "005930"})
        assert first.status_code == 200, first.text
        assert "knowledge_input_receipt" not in first.json()["advice"]
        path = company_research_advice_path(state, "KR", "005930")
        previous = path.read_bytes()

        def generate(*_):
            assert register_knowledge(_item(), knowledge_root=root)[1] is None
            return _valid_output()
        monkeypatch.setattr(adviser, "_default_generate", generate)
        changed = client.post("/api/stock/research", json={"market": "KR", "symbol": "005930", "force": True})
        assert changed.status_code == 409 and changed.json()["error_code"] == "RESEARCH_PUBLICATION_CONFLICT"
        assert path.read_bytes() == previous
        old = client.get(f"/api/stock/research/history?market=KR&symbol=005930&revision={hashlib.sha256(previous).hexdigest()}")
        assert old.status_code == 200
        assert "knowledge_input_receipt" not in old.json()["advice"]


def test_actual_response_rejects_source_change_after_publication_without_claiming_cache_absence(tmp_path):
    _macro_source(tmp_path)
    state, root = tmp_path / "state", tmp_path / "knowledge"

    def research(*args, **kwargs):
        advice, cached = generate_company_research_advice(*args, generate_fn=lambda *_: _valid_output(), **kwargs)
        assert register_knowledge(_item("after publication before response"), knowledge_root=root)[1] is None
        return advice, cached

    with TestClient(create_app(state, tmp_path / "ledger", observe_dir=tmp_path / "observe",
        surface_snapshot_path=tmp_path / "none.json", knowledge_root=root, company_research_fn=research)) as client:
        result = client.post("/api/stock/research", json={"market": "KR", "symbol": "005930"})
        assert result.status_code == 409 and result.json()["error_code"] == "RESEARCH_PUBLICATION_CONFLICT"
    # Publication already happened. A response failure is not a rollback receipt.
    path = company_research_advice_path(state, "KR", "005930")
    original = json.loads(path.read_bytes())
    assert original["knowledge_input_receipt"]["input_document"]["selected_items"] == []
    rows = history.captured_artifact_history(state, "KR", "005930", kind="COMPANY_RESEARCH")
    assert len(rows) == 1 and json.loads(rows[0]["document"]) == original


def test_reference_v2_keeps_excluded_originals_and_rejects_forged_disposition(tmp_path):
    _, analysis, _, context, pin = _macro_source(tmp_path)
    root = tmp_path / "knowledge"
    normal = _item()
    future = replace(normal, item_id="f" * 32, registered_at="2099-01-01T00:00:00Z", content="excluded original reference")
    unknown = replace(normal, item_id="e" * 32, registered_at="unknown")
    for item in (normal, future, unknown):
        assert register_knowledge(item, knowledge_root=root)[1] is None
    advice, _ = generate_company_research_advice(analysis, state_dir=tmp_path / "state", knowledge_root=root,
        context=context, publication_source=pin, generate_fn=lambda *_: _valid_output())
    receipt = advice["knowledge_input_receipt"]
    assert receipt["schema"] == "company_knowledge_input_receipt.v3"
    doc = receipt["input_document"]
    assert doc["selected_items"] == [normal.to_dict()] and len(doc["corpus_items"]) == 3
    assert any("excluded original reference" in row["document_text"] for row in doc["corpus_source_documents"])
    states = {row["item_id"]: row["status"] for row in doc["retrieval_receipt"]["decisions"]}
    assert states[future.item_id] == "REGISTERED_AFTER_REFERENCE_CLOCK" and states[unknown.item_id] == "REGISTRATION_CLOCK_UNKNOWN"
    assert cached_company_macro_review(advice)[1] == "CAPTURED_RESEARCH_INPUT"
    # Recompute content hashes: policy replay still rejects a forged decision.
    from stockbot.analysis.knowledge_publication import _hash
    broken = json.loads(json.dumps(advice))
    bad = broken["knowledge_input_receipt"]
    bad["input_document"]["retrieval_receipt"]["decisions"][0]["status"] = "TOP_N_LIMIT"
    bad["input_document_sha256"] = _hash(bad["input_document"])
    broken["knowledge_publication_source_requirement"]["source_receipt"]["input_document_sha256"] = bad["input_document_sha256"]
    assert cached_company_macro_review(broken)[1] == "NOT_READY_REFERENCE_RECEIPT"


def test_unchanged_corpus_cache_expires_when_future_declared_reference_clock_becomes_eligible(tmp_path, monkeypatch):
    from stockbot.analysis import knowledge_publication as publication

    # Isolate the declared-clock boundary on legacy inputs. Actual registration
    # observations use the real native clock and cannot be backdated to August.
    root, args = _research(tmp_path, source=False)
    future = replace(_item(), item_id="f" * 32, registered_at="2026-08-05T00:00:01Z")
    from stockbot.shared.utils.atomic_json import write_json
    for item in (_item(), future):
        write_json(knowledge_item_path(root, item.kind, item.item_id), item.to_dict())
    monkeypatch.setattr(publication, "utc_now_iso", lambda: "2026-08-05T00:00:00Z")
    first, hit = generate_company_research_advice(generate_fn=lambda *_: _valid_output(), **args)
    assert not hit and len(first["knowledge_input_receipt"]["input_document"]["selected_items"]) == 1
    monkeypatch.setattr(publication, "utc_now_iso", lambda: "2026-08-05T00:00:00.500000Z")
    same, hit = generate_company_research_advice(generate_fn=lambda *_: pytest.fail("same eligibility called model"), **args)
    assert hit and same == first
    monkeypatch.setattr(publication, "utc_now_iso", lambda: "2026-08-05T00:00:02Z")
    later, hit = generate_company_research_advice(generate_fn=lambda *_: _valid_output(), **args)
    assert not hit and len(later["knowledge_input_receipt"]["input_document"]["selected_items"]) == 2
    assert later["knowledge_input_receipt"]["captured_at_utc"] != first["knowledge_input_receipt"]["captured_at_utc"]
    rows = history.captured_artifact_history(args["state_dir"], "KR", "005930", kind="COMPANY_RESEARCH")
    assert len(rows) == 2 and any(json.loads(row["document"]) == first for row in rows)


def test_current_reference_keeps_unzoned_korean_today_and_exact_date_policy(tmp_path, monkeypatch):
    from stockbot.analysis import knowledge_publication as publication

    _, analysis, _, context, pin = _macro_source(tmp_path)
    root = tmp_path / "knowledge"
    today = replace(_item(), registered_at="2026-08-13T15:00:00Z", published_date="2026-08-14")
    future = replace(today, item_id="f" * 32, published_date="2026-08-15")
    for item in (today, future):
        assert register_knowledge(item, knowledge_root=root)[1] is None
    monkeypatch.setattr(publication, "utc_now_iso", lambda: "2026-08-13T15:01:00Z")
    advice, _ = generate_company_research_advice(analysis, state_dir=tmp_path / "state", knowledge_root=root,
        context=context, publication_source=pin, generate_fn=lambda *_: _valid_output())
    doc = advice["knowledge_input_receipt"]["input_document"]
    assert doc["selected_items"] == [today.to_dict()]
    assert doc["retrieval_receipt"]["request"]["publication_date_policy"] == "UNZONED_DATE_24H_OFFSET_BOUND.v1"
    assert doc["retrieval_receipt"]["decisions"][1]["status"] == "PUBLICATION_DATE_DEFINITELY_AFTER_REFERENCE_CLOCK"
    assert cached_company_macro_review(advice)[1] == "CAPTURED_RESEARCH_INPUT"
