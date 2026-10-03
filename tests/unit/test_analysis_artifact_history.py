"""Original judgments survive corrections and failed/concurrent publication."""
from __future__ import annotations

import hashlib
import json
from concurrent.futures import ThreadPoolExecutor
from dataclasses import replace
from threading import Barrier, Event

import pytest
from starlette.testclient import TestClient

from stockbot.analysis import analysis_artifact_history as history
from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
from stockbot.analysis.company_decision_packet import (
    build_company_decision_packet,
    persist_company_decision_packet,
)
from stockbot.analysis.company_macro_context import (
    MacroInputPublicationUnavailable,
    macro_input_receipt,
    read_company_macro_inputs,
)
from stockbot.analysis.company_research_advisor import generate_company_research_advice
from stockbot.market_data.macro_release_store import MacroReleaseStore
from stockbot.shared.analysis_lake import AnalysisLakeUnavailable, AnalysisSourceChanged
from stockbot.shared.paths import analysis_artifact_lake_dir, company_research_advice_path
from stockbot.surface.dashboard.app import create_app
from tests.unit.test_company_macro_context import _retained_inputs
from tests.unit.test_company_research_advisor import _analysis, _valid_output


def _document(title="original"):
    return {"schema_version": "company_research_advice.v1", "market": "KR", "symbol": "005930",
        "source_analysis_id": "original-source", "source_analysis_revision": "original-policy",
        "source_pit_cutoff": "2026-08-13T00:00:00Z", "execution_authority": "RESEARCH_ONLY",
        "eligible_for_live": False, "order_calls": 0, "headline": title,
        "fact_sheet": {"original_amounts": [0, None, False, 0.0, -0.0], "excluded": ["original exclusion"]}}


def _publish(state, doc, expected=Ellipsis):
    path = company_research_advice_path(state, "KR", "005930")
    return history.publish_analysis_artifact(path, doc, state_dir=state, market="KR", symbol="005930",
        kind="COMPANY_RESEARCH", expected_prior_sha256=expected)


def test_legacy_and_corrected_bytes_are_retained_and_capture_clock_is_not_backdated(tmp_path):
    path = company_research_advice_path(tmp_path, "KR", "005930")
    path.parent.mkdir(parents=True)
    original = (json.dumps(_document(), ensure_ascii=False, indent="\t") + "\r\n").encode()
    path.write_bytes(original)
    assert history.captured_artifact_history(tmp_path, "KR", "005930") == []
    _publish(tmp_path, _document("corrected"), hashlib.sha256(original).hexdigest())
    rows = history.captured_artifact_history(tmp_path, "KR", "005930")
    assert len(rows) == 2
    old = next(row for row in rows if row["capture_mode"] == "LATEST_BEFORE_REPLACEMENT")
    assert old["document"].encode() == original
    assert json.loads(old["document"])["fact_sheet"] == _document()["fact_sheet"]
    first_clocks = {row["document_sha256"]: row["archived_at_ns"] for row in rows}
    _publish(tmp_path, _document("corrected"))
    repeated = history.captured_artifact_history(tmp_path, "KR", "005930")
    assert {row["document_sha256"]: row["archived_at_ns"] for row in repeated} == first_clocks
    retry = history.artifact_documents_put(analysis_artifact_lake_dir(tmp_path), "KR", "005930",
        [("COMPANY_RESEARCH", "GENERATED_BEFORE_PUBLICATION", old["document"])], writer="retry-fixture")
    assert retry["added"] == 0 and retry["unchanged"] == 1
    assert retry["capture_attempt_ns"] >= old["archived_at_ns"]
    assert "archived_at_ns" not in retry  # An attempt is not a new first capture or publication.
    assert history.captured_artifact_history(tmp_path, "KR", "005930", as_of_ns=min(first_clocks.values()) - 1) == []
    assert history.captured_artifact_history(tmp_path, "US", "005930") == []


@pytest.mark.parametrize("broken", [b'{"broken":', b'{"duplicate":0,"duplicate":1}', b'{"v":NaN}', b'{"v":1e1000}'])
def test_corrupt_original_is_not_permission_to_generate_and_overwrite_it(tmp_path, broken):
    path = company_research_advice_path(tmp_path, "KR", "005930")
    path.parent.mkdir(parents=True)
    path.write_bytes(broken)
    calls = []
    with pytest.raises(history.AnalysisArtifactHistoryUnavailable):
        generate_company_research_advice(_analysis(), state_dir=tmp_path, knowledge_root=tmp_path / "knowledge",
            generate_fn=lambda *_: calls.append("LLM"))
    assert calls == []
    assert path.read_bytes() == broken


def test_failed_archive_commit_never_replaces_current_judgment(tmp_path, monkeypatch):
    path = _publish(tmp_path, _document())
    original = path.read_bytes()
    monkeypatch.setattr(history, "artifact_documents_put", lambda *_a, **_k: (_ for _ in ()).throw(RuntimeError("archive unavailable")))
    with pytest.raises(history.AnalysisArtifactHistoryUnavailable, match="이력 보존 실패"):
        _publish(tmp_path, _document("new"))
    assert path.read_bytes() == original


def test_caller_mutation_during_archive_io_cannot_change_the_published_snapshot(tmp_path, monkeypatch):
    candidate = _document()
    put = history.artifact_documents_put

    def archive_then_mutate(*args, **kwargs):
        result = put(*args, **kwargs)
        candidate["fact_sheet"]["original_amounts"][0] = 999
        return result

    monkeypatch.setattr(history, "artifact_documents_put", archive_then_mutate)
    path = _publish(tmp_path, candidate)
    rows = history.captured_artifact_history(tmp_path, "KR", "005930")
    assert len(rows) == 1 and rows[0]["document"].encode() == path.read_bytes()
    assert json.loads(path.read_bytes())["fact_sheet"]["original_amounts"][0] == 0
    assert candidate["fact_sheet"]["original_amounts"][0] == 999


def test_generation_cas_conflict_keeps_current_and_archives_unpublished_result(tmp_path):
    path = _publish(tmp_path, _document("newer-current"))
    original = path.read_bytes()
    with pytest.raises(history.AnalysisArtifactPublicationConflict):
        _publish(tmp_path, _document("slow-result"), expected=None)
    assert path.read_bytes() == original
    rows = history.captured_artifact_history(tmp_path, "KR", "005930")
    assert {json.loads(row["document"])["headline"] for row in rows} == {"newer-current", "slow-result"}


def test_two_publishers_keep_both_outputs_and_publish_at_most_one_predecessor(tmp_path):
    barrier = Barrier(2)
    def publish(title):
        barrier.wait()
        try:
            _publish(tmp_path, _document(title), expected=None)
            return title
        except history.AnalysisArtifactHistoryUnavailable as exc:
            return exc
    with ThreadPoolExecutor(max_workers=2) as pool:
        results = list(pool.map(publish, ["first", "second"]))
    assert sum(isinstance(value, str) for value in results) == 1, results
    current = json.loads(company_research_advice_path(tmp_path, "KR", "005930").read_text(encoding="utf-8"))
    assert current["headline"] in results
    rows = history.captured_artifact_history(tmp_path, "KR", "005930")
    assert {json.loads(row["document"])["headline"] for row in rows} == {"first", "second"}, results


def test_missing_archive_binding_refuses_before_llm_and_cache_write(tmp_path, monkeypatch):
    def unavailable(*_):
        raise AnalysisLakeUnavailable("missing archive binding")
    monkeypatch.setattr(history, "core", unavailable)
    calls = []
    with pytest.raises(history.AnalysisArtifactHistoryUnavailable, match="missing archive"):
        generate_company_research_advice(_analysis(), state_dir=tmp_path, knowledge_root=tmp_path / "knowledge",
            generate_fn=lambda *_: calls.append("LLM"))
    assert calls == []
    assert not company_research_advice_path(tmp_path, "KR", "005930").exists()


def test_source_research_generation_archives_each_actual_output_and_reuses_without_rewriting(tmp_path):
    kwargs = {"state_dir": tmp_path, "knowledge_root": tmp_path / "knowledge",
        "generate_fn": lambda *_: _valid_output()}
    first, used = generate_company_research_advice(_analysis(), **kwargs)
    path = company_research_advice_path(tmp_path, "KR", "005930")
    initial = path.read_bytes()
    repeat, reused = generate_company_research_advice(_analysis(), **kwargs)
    assert not used and reused and repeat == first
    assert path.read_bytes() == initial
    rows = history.captured_artifact_history(tmp_path, "KR", "005930", kind="COMPANY_RESEARCH")
    assert len(rows) == 1 and rows[0]["document"].encode() == initial


def test_actual_generator_preserves_competing_publication_and_its_unpublished_explanation(tmp_path):
    def delayed_generate(*_):
        _publish(tmp_path, _document("competing-current"), expected=None)
        return _valid_output()

    with pytest.raises(history.AnalysisArtifactPublicationConflict):
        generate_company_research_advice(_analysis(), state_dir=tmp_path, knowledge_root=tmp_path / "knowledge",
            generate_fn=delayed_generate)
    current = json.loads(company_research_advice_path(tmp_path, "KR", "005930").read_bytes())
    assert current["headline"] == "competing-current"
    rows = history.captured_artifact_history(tmp_path, "KR", "005930", kind="COMPANY_RESEARCH")
    assert len(rows) == 2
    generated = next(json.loads(row["document"]) for row in rows
                     if json.loads(row["document"])["headline"] != "competing-current")
    assert generated["fact_sheet"] and generated["research_basis_receipt"]
    assert generated["execution_authority"] == "RESEARCH_ONLY" and generated["order_calls"] == 0


def test_actual_packet_publisher_keeps_each_input_and_quote_context_separate(tmp_path):
    analysis = _analysis()
    first = build_company_decision_packet(analysis, context={"price_receipt": {"value": 0, "stale": False}})
    second = build_company_decision_packet(analysis, context={"price_receipt": {"value": None, "stale": True}})
    path = persist_company_decision_packet(first, state_dir=tmp_path)
    original = path.read_bytes()
    persist_company_decision_packet(second, state_dir=tmp_path)
    rows = history.captured_artifact_history(tmp_path, "KR", "005930", kind="COMPANY_DECISION_PACKET")
    assert len(rows) == 2
    captured = {json.loads(row["document"])["packet_id"]: row["document"].encode() for row in rows}
    assert captured[first["packet_id"]] == original
    assert captured[second["packet_id"]] == path.read_bytes()
    assert {key: json.loads(raw) for key, raw in captured.items()} == {
        first["packet_id"]: first, second["packet_id"]: second,
    }
    assert history.captured_artifact_history(tmp_path, "KR", "005930", kind="COMPANY_RESEARCH") == []


def test_actual_packet_publisher_retains_competing_packet_after_predecessor_read(tmp_path, monkeypatch):
    analysis = _analysis()
    packets = [build_company_decision_packet(analysis, context={"price_receipt": {"value": value}})
               for value in (10, 20, 30)]
    path = persist_company_decision_packet(packets[0], state_dir=tmp_path)
    put, competed = history.artifact_documents_put, False

    def archive_then_compete(*args, **kwargs):
        nonlocal competed
        result = put(*args, **kwargs)
        if not competed:
            competed = True
            persist_company_decision_packet(packets[2], state_dir=tmp_path)
        return result

    monkeypatch.setattr(history, "artifact_documents_put", archive_then_compete)
    with pytest.raises(history.AnalysisArtifactPublicationConflict):
        persist_company_decision_packet(packets[1], state_dir=tmp_path)
    assert json.loads(path.read_bytes()) == packets[2]
    rows = history.captured_artifact_history(tmp_path, "KR", "005930", kind="COMPANY_DECISION_PACKET")
    assert {json.loads(row["document"])["packet_id"] for row in rows} == {row["packet_id"] for row in packets}


def test_history_api_reads_original_without_current_analysis_and_never_exposes_private_facts(tmp_path):
    state = tmp_path / "state"
    _publish(state, _document("old"))
    _publish(state, _document("new"))
    rows = history.captured_artifact_history(state, "KR", "005930")
    revision = next(row["document_sha256"] for row in rows if json.loads(row["document"])["headline"] == "old")
    with TestClient(create_app(state, tmp_path / "ledger", observe_dir=tmp_path / "observe",
        surface_snapshot_path=tmp_path / "no_surface.json")) as client:
        index = client.get("/api/stock/research/history?symbol=005930&limit=1")
        assert index.status_code == 200
        assert (index.json()["total"], index.json()["shown"], index.json()["omitted"]) == (2, 1, 1)
        selected = client.get(f"/api/stock/research/history?symbol=005930&revision={revision}")
        assert selected.status_code == 200
        body = selected.json()
        assert body["advice"]["headline"] == "old"
        assert "fact_sheet" not in body["advice"]
        assert body["macro_review_status"] == "NOT_CAPTURED"
        assert body["publication_status"] == "NOT_ESTABLISHED_BY_ARCHIVE_CAPTURE"
        assert body["as_of_scope"] == "ARCHIVER_CAPTURE_CLOCK_NOT_COMMIT_OR_PUBLICATION_AVAILABILITY"
        assert client.get("/api/stock/research/history?symbol=005930&revision=" + "0" * 64).status_code == 404
        assert client.get("/api/stock/research/history?symbol=005930&as_of_ns=0").json()["total"] == 0
        assert client.get("/api/stock/research/history?symbol=..invalid").status_code == 400
        assert client.get("/api/stock/research/history?symbol=005930&as_of_ns=-1").status_code == 400
    assert analysis_artifact_lake_dir(state).is_dir()


def test_history_api_missing_binding_is_not_an_empty_history(tmp_path, monkeypatch):
    monkeypatch.setattr(history, "artifact_history", lambda *_a, **_k:
        (_ for _ in ()).throw(AnalysisLakeUnavailable("missing archive reader")))
    with TestClient(create_app(tmp_path / "state", tmp_path / "ledger", observe_dir=tmp_path / "observe",
        surface_snapshot_path=tmp_path / "no_surface.json")) as client:
        response = client.get("/api/stock/research/history?symbol=005930")
        assert response.status_code == 503
        assert response.json()["error_code"] == "ANALYSIS_HISTORY_NOT_READY"
        assert "records" not in response.json()


def _source(tmp_path):
    store = CompanyAnalysisStore(tmp_path / "observe")
    analysis = _analysis()
    store.save(analysis)
    return store, analysis, store.publication_pin(analysis)


def test_source_changed_during_model_call_keeps_previous_explanation_and_captures_new_result(tmp_path):
    store, analysis, pin = _source(tmp_path)
    common = {"state_dir": tmp_path / "state", "knowledge_root": tmp_path / "knowledge", "publication_source": pin}
    generate_company_research_advice(analysis, generate_fn=lambda *_: _valid_output(), **common)
    path = company_research_advice_path(tmp_path / "state", "KR", "005930")
    previous = path.read_bytes()

    def generate_after_correction(*_):
        # A native writer must be able to complete during generation: no model-time source lock.
        store.save(replace(analysis, analysis_id="source-correction-during-generation"))
        return _valid_output()

    with pytest.raises(history.AnalysisArtifactPublicationConflict, match="원천 분석이 바뀌어"):
        generate_company_research_advice(analysis, force=True, generate_fn=generate_after_correction, **common)
    assert path.read_bytes() == previous
    rows = history.captured_artifact_history(tmp_path / "state", "KR", "005930", kind="COMPANY_RESEARCH")
    assert len(rows) == 2
    assert all(json.loads(row["document"])["source_analysis_id"] == analysis.analysis_id for row in rows)
    for row in rows:
        requirement = json.loads(row["document"])["publication_source_requirement"]
        assert requirement == pin.requirement()
        assert requirement["retained_document_sha256"] == hashlib.sha256(
            store.load_text("KR", "005930", analysis_id=analysis.analysis_id).encode("utf-8")).hexdigest()
        assert requirement["status"] == "REQUIRED_AT_CACHE_WRITE_NOT_A_SUCCESS_OR_AVAILABILITY_RECEIPT"
    assert store.load("KR", "005930").analysis_id == "source-correction-during-generation"


def test_packet_source_correction_after_archive_refuses_latest_and_keeps_both_originals(tmp_path, monkeypatch):
    store, analysis, pin = _source(tmp_path)
    state = tmp_path / "state"
    original = build_company_decision_packet(analysis)
    path = persist_company_decision_packet(original, state_dir=state, publication_source=pin)
    previous = path.read_bytes()
    next_packet = build_company_decision_packet(analysis, context={"price_receipt": {"value": 20}})
    put = history.artifact_documents_put

    def archive_then_correct(*args, **kwargs):
        result = put(*args, **kwargs)
        store.save(replace(analysis, analysis_id="packet-source-correction"))
        return result

    monkeypatch.setattr(history, "artifact_documents_put", archive_then_correct)
    with pytest.raises(history.AnalysisArtifactPublicationConflict):
        persist_company_decision_packet(next_packet, state_dir=state, publication_source=pin)
    assert path.read_bytes() == previous
    rows = history.captured_artifact_history(state, "KR", "005930", kind="COMPANY_DECISION_PACKET")
    assert {json.loads(row["document"])["packet_id"] for row in rows} == {original["packet_id"], next_packet["packet_id"]}


def test_source_writer_waits_for_actual_atomic_cache_write_then_can_advance(tmp_path, monkeypatch):
    store, analysis, pin = _source(tmp_path)
    state = tmp_path / "state"
    packet = build_company_decision_packet(analysis)
    native_put = store.save
    write = history.write_json
    started, done = Event(), Event()
    future = None

    def advance_source():
        started.set()
        try:
            native_put(replace(analysis, analysis_id="source-after-cache-write"))
        finally:
            done.set()

    with ThreadPoolExecutor(max_workers=1) as pool:
        def cache_write(path, value):
            nonlocal future
            future = pool.submit(advance_source)
            assert started.wait(2)
            assert not done.wait(.15), "source writer bypassed the publication source lock"
            assert store.load("KR", "005930").analysis_id == analysis.analysis_id
            write(path, value)
        monkeypatch.setattr(history, "write_json", cache_write)
        path = persist_company_decision_packet(packet, state_dir=state, publication_source=pin)
        future.result(timeout=10)
    assert json.loads(path.read_bytes()) == packet
    assert store.load("KR", "005930").analysis_id == "source-after-cache-write"


def test_failed_publication_callback_releases_native_source_lock(tmp_path):
    store, analysis, pin = _source(tmp_path)
    def failed_write():
        raise OSError("fixture fsync refused")
    with pytest.raises(OSError, match="fixture fsync refused"):
        pin.run(failed_write)
    store.save(replace(analysis, analysis_id="source-after-failed-callback"))
    assert store.load("KR", "005930").analysis_id == "source-after-failed-callback"


def test_publication_pin_refuses_absent_or_same_id_changed_content(tmp_path):
    store = CompanyAnalysisStore(tmp_path / "observe")
    analysis = _analysis()
    with pytest.raises(AnalysisSourceChanged, match="absent"):
        store.publication_pin(analysis)
    store.save(analysis)
    with pytest.raises(AnalysisSourceChanged, match="differs"):
        store.publication_pin(replace(analysis, revision="same-id-different-source"))
    pin = store.publication_pin(analysis)
    with pytest.raises(AnalysisSourceChanged):
        pin.validate_analysis(replace(analysis, revision="same-id-different-producer"))


def test_cached_research_refuses_source_changed_after_its_pin_without_model_call(tmp_path):
    store, analysis, pin = _source(tmp_path)
    common = {"state_dir": tmp_path / "state", "knowledge_root": tmp_path / "knowledge", "publication_source": pin}
    generate_company_research_advice(analysis, generate_fn=lambda *_: _valid_output(), **common)
    path = company_research_advice_path(tmp_path / "state", "KR", "005930")
    previous = path.read_bytes()
    store.save(replace(analysis, analysis_id="source-after-research-capture"))
    calls = []
    with pytest.raises(history.AnalysisArtifactPublicationConflict, match="재사용하지 않았습니다"):
        generate_company_research_advice(analysis, generate_fn=lambda *_: calls.append("LLM"), **common)
    assert calls == [] and path.read_bytes() == previous


def test_real_research_post_reports_source_race_as_conflict_and_keeps_original(tmp_path, monkeypatch):
    from stockbot.analysis import company_research_advisor as research
    store, analysis, pin = _source(tmp_path)
    state = tmp_path / "state"
    generate_company_research_advice(analysis, state_dir=state, knowledge_root=tmp_path / "knowledge",
        publication_source=pin, generate_fn=lambda *_: _valid_output())
    path = company_research_advice_path(state, "KR", "005930")
    previous = path.read_bytes()
    def generate_with_source_race(*_):
        store.save(replace(analysis, analysis_id="source-during-real-post"))
        return _valid_output()
    monkeypatch.setattr(research, "_default_generate", generate_with_source_race)
    with TestClient(create_app(state, tmp_path / "ledger", observe_dir=tmp_path / "observe",
            knowledge_root=tmp_path / "knowledge", surface_snapshot_path=tmp_path / "missing_surface.json")) as client:
        response = client.post("/api/stock/research", json={"symbol":"005930", "market":"KR", "force":True})
    assert response.status_code == 409, response.json()
    assert response.json()["error_code"] == "RESEARCH_PUBLICATION_CONFLICT"
    assert path.read_bytes() == previous


def test_research_post_missing_native_source_guard_refuses_before_model_and_packet_write(tmp_path, monkeypatch):
    from stockbot.analysis import company_research_advisor as research
    from stockbot.shared import analysis_lake
    store, analysis, _pin = _source(tmp_path)
    original_core = analysis_lake.core
    calls = []
    def old_core(required="analysis_deep_put"):
        if required == "analysis_deep_with_current":
            raise AnalysisLakeUnavailable("fixture source guard not installed")
        return original_core(required)
    monkeypatch.setattr(analysis_lake, "core", old_core)
    monkeypatch.setattr(research, "_default_generate", lambda *_: calls.append("LLM"))
    with TestClient(create_app(tmp_path / "state", tmp_path / "ledger", observe_dir=tmp_path / "observe",
            knowledge_root=tmp_path / "knowledge", surface_snapshot_path=tmp_path / "missing_surface.json")) as client:
        response = client.post("/api/stock/research", json={"symbol":"005930", "market":"KR"})
    assert response.status_code == 503, response.json()
    assert response.json()["error_code"] == "ANALYSIS_HISTORY_NOT_READY"
    assert calls == []
    assert not company_research_advice_path(tmp_path / "state", "KR", "005930").exists()
    assert not (tmp_path / "state" / "company_decision_packets").exists()
    assert store.load("KR", "005930").analysis_id == analysis.analysis_id


def test_source_corruption_during_generation_is_not_a_current_source_conflict_or_fallback(tmp_path):
    store, analysis, pin = _source(tmp_path)
    state = tmp_path / "state"
    common = {"state_dir":state, "knowledge_root":tmp_path / "knowledge", "publication_source":pin}
    generate_company_research_advice(analysis, generate_fn=lambda *_: _valid_output(), **common)
    path = company_research_advice_path(state, "KR", "005930")
    previous = path.read_bytes()
    def generate_with_corrupt_source(*_):
        source_current, = (store.lake_dir / "analysis_deep" / "market=KR").glob("bucket=*/CURRENT")
        source_current.write_bytes(b"corrupt")
        return _valid_output()
    with pytest.raises(history.AnalysisArtifactHistoryUnavailable) as failure:
        generate_company_research_advice(analysis, force=True, generate_fn=generate_with_corrupt_source, **common)
    assert not isinstance(failure.value, history.AnalysisArtifactPublicationConflict)
    assert path.read_bytes() == previous
    assert len(history.captured_artifact_history(state, "KR", "005930", kind="COMPANY_RESEARCH")) == 2


def test_old_unchecked_cache_is_preserved_and_gets_a_new_source_required_revision(tmp_path):
    _store, analysis, pin = _source(tmp_path)
    state = tmp_path / "state"
    common = {"state_dir":state, "knowledge_root":tmp_path / "knowledge"}
    old, _ = generate_company_research_advice(analysis, generate_fn=lambda *_: _valid_output(), **common)
    path = company_research_advice_path(state, "KR", "005930")
    original = path.read_bytes()
    assert "publication_source_requirement" not in old
    calls = []
    def generate(*_):
        calls.append("LLM")
        return _valid_output()
    guarded, reused = generate_company_research_advice(analysis, publication_source=pin, generate_fn=generate, **common)
    assert not reused and calls == ["LLM"]
    assert guarded["publication_source_requirement"] == pin.requirement()
    repeat, reused = generate_company_research_advice(analysis, publication_source=pin, generate_fn=generate, **common)
    assert reused and repeat == guarded and calls == ["LLM"]
    rows = history.captured_artifact_history(state, "KR", "005930", kind="COMPANY_RESEARCH")
    assert len(rows) == 2 and any(row["document"].encode("utf-8") == original for row in rows)


def test_forged_expected_source_requirement_never_replaces_valid_current(tmp_path):
    _store, analysis, pin = _source(tmp_path)
    state = tmp_path / "state"
    advice, _ = generate_company_research_advice(analysis, state_dir=state, knowledge_root=tmp_path / "knowledge",
        publication_source=pin, generate_fn=lambda *_: _valid_output())
    path = company_research_advice_path(state, "KR", "005930")
    previous = path.read_bytes()
    forged = {**advice, "publication_source_requirement": {**advice["publication_source_requirement"],
        "retained_document_sha256": "0"*64}}
    with pytest.raises(history.AnalysisArtifactPublicationConflict, match="expected-source receipt differs"):
        history.publish_analysis_artifact(path, forged, state_dir=state, market="KR", symbol="005930",
            kind="COMPANY_RESEARCH", publication_source=pin)
    assert path.read_bytes() == previous


def _macro_source(tmp_path):
    store, analysis, _ = _source(tmp_path)
    cutoff = "2026-08-13T00:00:00Z"
    analysis = replace(analysis, analysis_id="macro-pinned-company-source", pit_cutoff=cutoff,
                       evidence=replace(analysis.evidence, pit_cutoff=cutoff))
    store.save(analysis)
    state = tmp_path / "state"
    inputs = _retained_inputs(state, as_of=analysis.pit_cutoff)
    macro = MacroReleaseStore(state / "macro_releases.sqlite3")
    pin = store.publication_pin(analysis, macro_inputs=inputs, macro_path=macro.path)
    return store, analysis, macro, {"macro_inputs": inputs, "macro_publication_source_requirement": pin.macro_requirement()}, pin


def _correct_macro(macro, *, captured="2026-08-12T13:11:00Z"):
    [event] = [row for row in macro.latest(None, None) if row["kind"] == "CPI"]
    values = dict(event["actual_receipt"]["values"])
    values["actual"] = .5
    macro.capture([values], [{"event_id": values["event_id"], "captured_at_utc": captured,
                             "source_type": "FACT", "raw_sha256": "c" * 64}])


def test_macro_correction_during_model_keeps_previous_and_archives_exact_original_inputs(tmp_path):
    _, analysis, macro, context, pin = _macro_source(tmp_path)
    common = {"state_dir": tmp_path / "state", "knowledge_root": tmp_path / "knowledge",
              "context": context, "publication_source": pin}
    first, _ = generate_company_research_advice(analysis, generate_fn=lambda *_: _valid_output(), **common)
    path = company_research_advice_path(tmp_path / "state", "KR", "005930")
    previous = path.read_bytes()

    def generate(*_):
        _correct_macro(macro)  # No SQLite reservation while generating.
        return _valid_output()

    with pytest.raises(history.AnalysisArtifactPublicationConflict):
        generate_company_research_advice(analysis, force=True, generate_fn=generate, **common)
    assert path.read_bytes() == previous
    captured = [json.loads(row["document"]) for row in history.captured_artifact_history(
        common["state_dir"], "KR", "005930", kind="COMPANY_RESEARCH")]
    assert len(captured) == 2
    expected = macro_input_receipt(context["macro_inputs"])
    assert all(row["macro_input_receipt"] == expected for row in captured)
    assert all(row["macro_publication_source_requirement"] == pin.macro_requirement() for row in captured)
    assert pin.macro_requirement()["status"].startswith("REQUIRED_AT_CACHE_WRITE_NOT_A_SUCCESS")
    assert first["macro_review"]["input_sha256"] == expected["input_sha256"]
    assert read_company_macro_inputs(macro.path, as_of=analysis.pit_cutoff) != context["macro_inputs"]


def test_macro_correction_after_packet_archive_refuses_cache_and_preserves_complete_fold(tmp_path, monkeypatch):
    _, analysis, macro, context, pin = _macro_source(tmp_path)
    state = tmp_path / "state"
    first = build_company_decision_packet(analysis, context=context)
    path = persist_company_decision_packet(first, state_dir=state, publication_source=pin)
    previous = path.read_bytes()
    next_packet = build_company_decision_packet(analysis, context={**context, "price_receipt": {"value": 20}})
    archive = history.artifact_documents_put

    def archive_then_correct(*args, **kwargs):
        result = archive(*args, **kwargs)
        _correct_macro(macro)
        return result

    monkeypatch.setattr(history, "artifact_documents_put", archive_then_correct)
    with pytest.raises(history.AnalysisArtifactPublicationConflict):
        persist_company_decision_packet(next_packet, state_dir=state, publication_source=pin)
    assert path.read_bytes() == previous
    captured = [json.loads(row["document"]) for row in history.captured_artifact_history(
        state, "KR", "005930", kind="COMPANY_DECISION_PACKET")]
    assert {row["packet_id"] for row in captured} == {first["packet_id"], next_packet["packet_id"]}
    assert all(row["macro_input_receipt"] == macro_input_receipt(context["macro_inputs"]) for row in captured)


def test_macro_writer_waits_for_atomic_publication_then_advances(tmp_path, monkeypatch):
    _, analysis, macro, context, pin = _macro_source(tmp_path)
    started, done = Event(), Event()
    write = history.write_json
    future = None

    def correct():
        started.set()
        try:
            _correct_macro(macro)
        finally:
            done.set()

    with ThreadPoolExecutor(max_workers=1) as pool:
        def write_under_guard(path, value):
            nonlocal future
            future = pool.submit(correct)
            assert started.wait(2)
            assert not done.wait(.15), "macro writer committed during atomic publication"
            assert read_company_macro_inputs(macro.path, as_of=analysis.pit_cutoff) == context["macro_inputs"]
            write(path, value)
        monkeypatch.setattr(history, "write_json", write_under_guard)
        packet = build_company_decision_packet(analysis, context=context)
        path = persist_company_decision_packet(packet, state_dir=tmp_path / "state", publication_source=pin)
        future.result(timeout=10)
    assert json.loads(path.read_bytes()) == packet
    assert read_company_macro_inputs(macro.path, as_of=analysis.pit_cutoff) != context["macro_inputs"]


def test_macro_callback_failure_releases_sqlite_and_company_source_guards(tmp_path):
    store, analysis, macro, _, pin = _macro_source(tmp_path)
    with pytest.raises(OSError, match="cache fixture failure"):
        pin.run(lambda: (_ for _ in ()).throw(OSError("cache fixture failure")))
    _correct_macro(macro)
    store.save(replace(analysis, analysis_id="source-after-macro-failure"))
    assert store.load("KR", "005930").analysis_id == "source-after-macro-failure"


def test_future_macro_correction_does_not_change_pit_input_or_backdate_research(tmp_path):
    _, analysis, macro, context, pin = _macro_source(tmp_path)
    common = {"state_dir": tmp_path / "state", "knowledge_root": tmp_path / "knowledge",
              "context": context, "publication_source": pin}
    first, _ = generate_company_research_advice(analysis, generate_fn=lambda *_: _valid_output(), **common)
    path = company_research_advice_path(tmp_path / "state", "KR", "005930")
    previous = path.read_bytes()
    _correct_macro(macro, captured="2026-08-14T13:11:00Z")
    calls = []
    repeat, cached = generate_company_research_advice(analysis, generate_fn=lambda *_: calls.append(1), **common)
    assert cached and repeat == first and not calls
    assert path.read_bytes() == previous
    assert read_company_macro_inputs(macro.path, as_of=analysis.pit_cutoff) == context["macro_inputs"]
    assert any(event.get("actual") == .5 for event in macro.latest(None, None))


def test_real_api_same_capture_refresh_keeps_old_research_and_current_unknown_prior(tmp_path, monkeypatch):
    from datetime import datetime

    from stockbot.analysis import company_research_advisor as adviser
    from stockbot.markets.us.sources.official_macro_releases import attach_bls_actuals

    _, analysis, macro, _, _ = _macro_source(tmp_path)
    state = tmp_path / "state"
    calls = []
    monkeypatch.setattr(adviser, "_default_generate", lambda *_: calls.append(1) or _valid_output())
    with TestClient(create_app(state, tmp_path / "ledger", observe_dir=tmp_path / "observe",
        surface_snapshot_path=tmp_path / "no_surface.json", knowledge_root=tmp_path / "knowledge")) as client:
        first = client.post("/api/stock/research", json={"symbol": "005930", "market": "KR"})
        assert first.status_code == 200, first.text
        cache = company_research_advice_path(state, "KR", "005930")
        previous = cache.read_bytes()
        [refreshed] = attach_bls_actuals([{"event_id": "US:BLS:CPI:2026-08-12", "country": "US", "kind": "CPI",
            "scheduled_at_utc": "2026-08-12T12:30:00Z"}],
            {"CUSR0000SA0": {"2026-06": 100., "2026-07": 100.3}},
            now=datetime.fromisoformat("2026-08-12T13:12:00+00:00"))
        macro.capture([refreshed], [{"event_id": refreshed["event_id"], "captured_at_utc": "2026-08-12T13:12:00Z",
            "source_type": "FACT", "raw_sha256": "d" * 64}])
        second = client.post("/api/stock/research", json={"symbol": "005930", "market": "KR"})
        assert second.status_code == 200, second.text
        assert len(calls) == 2
        factor = next(row for row in second.json()["advice"]["macro_review"]["factors"] if row["kind"] == "CPI")
        assert factor["economic_reading"]["status"] == "OBSERVED_FACTOR"
        assert factor["economic_reading"]["observation"]["value"] == .3
        assert factor["economic_reading"]["observation"]["previous_current_series"] is None
        assert factor["economic_reading"]["observation"]["pace"] == "UNKNOWN"
        assert all(path["observed_conditions"]["inflation_pace_lower"] is None
                   for path in second.json()["advice"]["macro_review"]["conditional_paths"])
        assert first.json()["advice"]["decision_packet_id"] != second.json()["advice"]["decision_packet_id"]
        sha = hashlib.sha256(previous).hexdigest()
        old = client.get(f"/api/stock/research/history?symbol=005930&revision={sha}")
        assert old.status_code == 200
        assert old.json()["advice"] == first.json()["advice"]
    rows = history.captured_artifact_history(state, "KR", "005930", kind="COMPANY_RESEARCH")
    assert len(rows) == 2 and any(row["document"].encode() == previous for row in rows)
    current = json.loads(cache.read_bytes())
    source = next(event for event in current["macro_input_receipt"]["input_document"]["events"] if event["kind"] == "CPI")
    assert source["fold_policy_version"] == "macro-fold.v2.same_capture_measurements"
    assert source["actual_previous_current_series"] is None and source["actual_receipt"]["raw_sha256"] == "d" * 64
    assert current["source_pit_cutoff"] == analysis.pit_cutoff


def test_old_fold_cache_keeps_exact_bytes_and_gets_a_separate_new_policy_research(tmp_path):
    from pathlib import Path

    from stockbot.analysis.company_research_advisor import cached_company_macro_review

    fixture = json.loads(Path("rust/stock-host/tests/fixtures/analysis/sources/company_macro_source_state_cases.json").read_bytes())
    legacy = next(row["research_document"] for row in fixture["cases"] if row["name"] == "READABLE")
    assert all("fold_policy_version" not in event for event in legacy["macro_input_receipt"]["input_document"]["events"])
    review, status = cached_company_macro_review(legacy)
    assert status == "CAPTURED_RESEARCH_INPUT" and review == legacy["macro_review"]
    _, analysis, _, context, pin = _macro_source(tmp_path)
    path = company_research_advice_path(tmp_path / "state", "KR", "005930")
    path.parent.mkdir(parents=True, exist_ok=True)
    original = (json.dumps(legacy, ensure_ascii=False, indent="\t") + "\r\n").encode()
    path.write_bytes(original)
    generated, cached = generate_company_research_advice(analysis, state_dir=tmp_path / "state",
        knowledge_root=tmp_path / "knowledge", context=context, publication_source=pin,
        generate_fn=lambda *_: _valid_output())
    assert not cached
    assert all(event["fold_policy_version"] == "macro-fold.v2.same_capture_measurements"
               for event in generated["macro_input_receipt"]["input_document"]["events"])
    rows = history.captured_artifact_history(tmp_path / "state", "KR", "005930", kind="COMPANY_RESEARCH")
    assert len(rows) == 2 and any(row["document"].encode() == original for row in rows)
    old = next(row for row in rows if row["document"].encode() == original)
    assert json.loads(old["document"])["macro_review"] == legacy["macro_review"]


def test_old_macro_pin_cannot_reuse_cache_after_in_cutoff_correction(tmp_path):
    _, analysis, macro, context, pin = _macro_source(tmp_path)
    common = {"state_dir": tmp_path / "state", "knowledge_root": tmp_path / "knowledge",
              "context": context, "publication_source": pin}
    generate_company_research_advice(analysis, generate_fn=lambda *_: _valid_output(), **common)
    path = company_research_advice_path(tmp_path / "state", "KR", "005930")
    previous = path.read_bytes()
    _correct_macro(macro)
    with pytest.raises(history.AnalysisArtifactPublicationConflict):
        generate_company_research_advice(analysis, generate_fn=lambda *_: pytest.fail("old source used model"), **common)
    assert path.read_bytes() == previous


def test_corrupt_macro_source_is_unavailable_and_preserves_latest_after_generation(tmp_path):
    import sqlite3

    _, analysis, macro, context, pin = _macro_source(tmp_path)
    common = {"state_dir": tmp_path / "state", "knowledge_root": tmp_path / "knowledge",
              "context": context, "publication_source": pin}
    generate_company_research_advice(analysis, generate_fn=lambda *_: _valid_output(), **common)
    path = company_research_advice_path(tmp_path / "state", "KR", "005930")
    previous = path.read_bytes()

    def generate(*_):
        with sqlite3.connect(macro.path) as connection:
            connection.execute("UPDATE macro_release_snapshots SET payload_json='not-json'")
        return _valid_output()

    with pytest.raises(history.AnalysisArtifactHistoryUnavailable) as error:
        generate_company_research_advice(analysis, force=True, generate_fn=generate, **common)
    assert not isinstance(error.value, history.AnalysisArtifactPublicationConflict)
    assert path.read_bytes() == previous
    assert len(history.captured_artifact_history(common["state_dir"], "KR", "005930", kind="COMPANY_RESEARCH")) == 2


def test_readable_macro_factory_requires_actual_retained_source_and_exact_fold(tmp_path):
    store, analysis, macro, context, pin = _macro_source(tmp_path)
    with pytest.raises(MacroInputPublicationUnavailable):
        store.publication_pin(analysis, macro_inputs=context["macro_inputs"], macro_path=tmp_path / "missing.sqlite3")
    assert not (tmp_path / "missing.sqlite3").exists()
    forged = json.loads(json.dumps(context["macro_inputs"]))
    forged["events"][0]["actual"] = 0
    with pytest.raises(AnalysisSourceChanged):
        store.publication_pin(analysis, macro_inputs=forged, macro_path=macro.path)
    with pytest.raises(AnalysisSourceChanged):
        pin.validate_context({"macro_inputs": forged})
    assert read_company_macro_inputs(macro.path, as_of=analysis.pit_cutoff) == context["macro_inputs"]


def test_missing_macro_input_is_preserved_as_unknown_with_explicit_source_state_guard(tmp_path):
    store, analysis, _ = _source(tmp_path)
    missing = tmp_path / "no_macro.sqlite3"
    inputs = read_company_macro_inputs(missing, as_of=analysis.pit_cutoff)
    pin = store.publication_pin(analysis, macro_inputs=inputs, macro_path=missing)
    advice, _ = generate_company_research_advice(analysis, context={"macro_inputs": inputs},
        state_dir=tmp_path / "state", knowledge_root=tmp_path / "knowledge", publication_source=pin,
        generate_fn=lambda *_: _valid_output())
    assert inputs["status"] == "NOT_READY" and inputs["reason"] == "MACRO_LEDGER_MISSING"
    assert advice["macro_input_receipt"]["input_document"] == inputs
    assert advice["macro_review"]["status"] == "NOT_READY"
    assert advice["macro_publication_source_requirement"]["schema"] == "company_macro_publication_source.v2"
    assert pin.macro_source is not None and pin.macro_source.source_state()["path_kind"] == "ABSENT"
    assert not missing.exists()


def test_real_research_api_macro_correction_returns_conflict_and_keeps_original(tmp_path, monkeypatch):
    from stockbot.analysis import company_research_advisor as adviser

    _, analysis, macro, _, _ = _macro_source(tmp_path)
    state = tmp_path / "state"
    monkeypatch.setattr(adviser, "_default_generate", lambda *_: _valid_output())
    with TestClient(create_app(state, tmp_path / "ledger", observe_dir=tmp_path / "observe",
        surface_snapshot_path=tmp_path / "no_surface.json", knowledge_root=tmp_path / "knowledge")) as client:
        first = client.post("/api/stock/research", json={"symbol": "005930", "market": "KR"})
        assert first.status_code == 200, first.text
        assert "macro_input_receipt" not in first.json()["advice"]
        requirement = first.json()["advice"]["macro_publication_source_requirement"]
        assert "input_document" not in requirement["source_receipt"]
        path = company_research_advice_path(state, "KR", "005930")
        previous = path.read_bytes()

        def generate(*_):
            _correct_macro(macro)
            return _valid_output()

        monkeypatch.setattr(adviser, "_default_generate", generate)
        changed = client.post("/api/stock/research", json={"symbol": "005930", "market": "KR", "force": True})
        assert changed.status_code == 409 and changed.json()["error_code"] == "RESEARCH_PUBLICATION_CONFLICT"
        assert path.read_bytes() == previous
        cached = client.get("/api/stock/research/cached?symbol=005930&market=KR")
        assert cached.status_code == 200 and "macro_input_receipt" not in cached.json()["advice"]
        revision = hashlib.sha256(previous).hexdigest()
        selected = client.get(f"/api/stock/research/history?symbol=005930&revision={revision}")
        assert selected.status_code == 200 and "macro_input_receipt" not in selected.json()["advice"]
    documents = [json.loads(row["document"]) for row in history.captured_artifact_history(
        state, "KR", "005930", kind="COMPANY_RESEARCH")]
    assert len(documents) == 2
    assert all(row["macro_input_receipt"]["input_document"]["pit_cutoff"] == analysis.pit_cutoff for row in documents)


def test_real_research_api_readable_context_without_retained_macro_is_unavailable_before_model(tmp_path, monkeypatch):
    from stockbot.analysis import company_research_advisor as adviser
    from stockbot.surface.dashboard import app as dashboard

    _, analysis, _, context, _ = _macro_source(tmp_path / "sources")
    observe, state = tmp_path / "observe", tmp_path / "state"
    CompanyAnalysisStore(observe).save(analysis)
    monkeypatch.setattr(dashboard, "_company_research_context", lambda *_a, **_k: context)
    calls = []
    monkeypatch.setattr(adviser, "_default_generate", lambda *_: calls.append(1))
    with TestClient(create_app(state, tmp_path / "ledger", observe_dir=observe,
        surface_snapshot_path=tmp_path / "no_surface.json", knowledge_root=tmp_path / "knowledge")) as client:
        response = client.post("/api/stock/research", json={"symbol": "005930", "market": "KR"})
    assert response.status_code == 503 and response.json()["error_code"] == "ANALYSIS_HISTORY_NOT_READY"
    assert not calls and not (state / "macro_releases.sqlite3").exists()
    assert not company_research_advice_path(state, "KR", "005930").exists()
    assert history.captured_artifact_history(state, "KR", "005930") == []


def test_macro_raw_fold_tampering_is_rejected_before_any_replacement(tmp_path):
    _, analysis, _, context, pin = _macro_source(tmp_path)
    packet = build_company_decision_packet(analysis, context=context)
    path = persist_company_decision_packet(packet, state_dir=tmp_path / "state", publication_source=pin)
    previous = path.read_bytes()
    packet["macro_input_receipt"]["input_document"]["events"][0]["actual"] = 0
    with pytest.raises(history.AnalysisArtifactPublicationConflict):
        persist_company_decision_packet(packet, state_dir=tmp_path / "state", publication_source=pin)
    assert path.read_bytes() == previous
    assert len(history.captured_artifact_history(tmp_path / "state", "KR", "005930", kind="COMPANY_DECISION_PACKET")) == 1


def test_equivalent_macro_cutoff_spelling_preserves_source_clock_and_remains_captured(tmp_path):
    from stockbot.analysis.company_research_advisor import cached_company_macro_review

    store, analysis, macro, _, _ = _macro_source(tmp_path)
    inputs = read_company_macro_inputs(macro.path, as_of=analysis.pit_cutoff.replace("Z", "+00:00"))
    pin = store.publication_pin(analysis, macro_inputs=inputs, macro_path=macro.path)
    advice, _ = generate_company_research_advice(analysis, context={"macro_inputs": inputs},
        state_dir=tmp_path / "state", knowledge_root=tmp_path / "knowledge", publication_source=pin,
        generate_fn=lambda *_: _valid_output())
    assert advice["macro_input_receipt"]["input_document"]["pit_cutoff"].endswith("+00:00")
    assert cached_company_macro_review(advice)[1] == "CAPTURED_RESEARCH_INPUT"


def test_sqlite_macro_failure_is_unavailable_after_archive_and_releases_source_guard(tmp_path):
    import sqlite3

    store, analysis, macro, context, pin = _macro_source(tmp_path)
    common = {"state_dir": tmp_path / "state", "knowledge_root": tmp_path / "knowledge",
              "context": context, "publication_source": pin}
    generate_company_research_advice(analysis, generate_fn=lambda *_: _valid_output(), **common)
    path = company_research_advice_path(tmp_path / "state", "KR", "005930")
    previous = path.read_bytes()

    def generate(*_):
        with sqlite3.connect(macro.path) as connection:
            connection.execute("ALTER TABLE macro_release_snapshots RENAME TO fixture_unavailable_snapshots")
        return _valid_output()

    with pytest.raises(history.AnalysisArtifactHistoryUnavailable) as error:
        generate_company_research_advice(analysis, force=True, generate_fn=generate, **common)
    assert not isinstance(error.value, history.AnalysisArtifactPublicationConflict)
    assert isinstance(error.value.__cause__, MacroInputPublicationUnavailable)
    assert path.read_bytes() == previous
    store.save(replace(analysis, analysis_id="source-after-sqlite-failure"))
    assert store.load("KR", "005930").analysis_id == "source-after-sqlite-failure"


def test_old_macro_cache_without_full_input_is_preserved_and_replaced_only_by_new_revision(tmp_path):
    from stockbot.shared.utils.atomic_json import write_json

    _, analysis, _, context, pin = _macro_source(tmp_path)
    common = {"state_dir": tmp_path / "state", "knowledge_root": tmp_path / "knowledge",
              "context": context, "publication_source": pin}
    checked, _ = generate_company_research_advice(analysis, generate_fn=lambda *_: _valid_output(), **common)
    path = company_research_advice_path(tmp_path / "state", "KR", "005930")
    legacy = {key: value for key, value in checked.items()
              if key not in {"macro_input_receipt", "macro_publication_source_requirement"}}
    write_json(path, legacy)
    original = path.read_bytes()
    calls = []

    def generate(*_):
        calls.append(1)
        return _valid_output()

    upgraded, reused = generate_company_research_advice(analysis, generate_fn=generate, **common)
    repeat, cached = generate_company_research_advice(analysis, generate_fn=generate, **common)
    assert not reused and cached and repeat == upgraded and calls == [1]
    assert upgraded["macro_input_receipt"] == macro_input_receipt(context["macro_inputs"])
    records = history.captured_artifact_history(tmp_path / "state", "KR", "005930", kind="COMPANY_RESEARCH")
    old = next(row for row in records if row["document_sha256"] == hashlib.sha256(original).hexdigest())
    assert old["document"].encode('utf-8') == original
    assert "macro_input_receipt" not in json.loads(old["document"])
    assert "macro_publication_source_requirement" not in json.loads(old["document"])


def _unavailable_macro_source(tmp_path, *, broken=False):
    import sqlite3

    store, analysis, _ = _source(tmp_path)
    path = tmp_path / "state" / "macro_releases.sqlite3"
    if broken:
        path.parent.mkdir(parents=True)
        with sqlite3.connect(path) as connection:
            connection.execute("CREATE TABLE fixture_other(value TEXT)")
    inputs = read_company_macro_inputs(path, as_of=analysis.pit_cutoff)
    pin = store.publication_pin(analysis, macro_inputs=inputs, macro_path=path)
    return analysis, path, {"macro_inputs": inputs, "macro_publication_source_requirement": pin.macro_requirement()}, pin


@pytest.mark.parametrize("broken", [False, True])
def test_macro_creation_or_schema_recovery_during_model_refuses_stale_source_state(tmp_path, broken):
    analysis, source, context, pin = _unavailable_macro_source(tmp_path, broken=broken)
    common = {"state_dir": tmp_path / "state", "knowledge_root": tmp_path / "knowledge",
              "context": context, "publication_source": pin}
    generate_company_research_advice(analysis, generate_fn=lambda *_: _valid_output(), **common)
    cache = company_research_advice_path(tmp_path / "state", "KR", "005930")
    before = cache.read_bytes()

    def generate(*_):
        MacroReleaseStore(source)  # Completes during model generation; never model-time lock.
        return _valid_output()

    with pytest.raises(history.AnalysisArtifactPublicationConflict):
        generate_company_research_advice(analysis, force=True, generate_fn=generate, **common)
    assert cache.read_bytes() == before
    rows = history.captured_artifact_history(tmp_path / "state", "KR", "005930", kind="COMPANY_RESEARCH")
    assert len(rows) == 2
    assert all(json.loads(row["document"])["macro_input_receipt"]["input_document"] == context["macro_inputs"] for row in rows)
    assert read_company_macro_inputs(source, as_of=analysis.pit_cutoff)["status"] == "READABLE"


@pytest.mark.parametrize("broken", [False, True])
def test_macro_creator_waits_for_atomic_publication_of_unavailable_state(tmp_path, monkeypatch, broken):
    analysis, source, context, pin = _unavailable_macro_source(tmp_path, broken=broken)
    started, done = Event(), Event()
    write = history.write_json
    future = None

    def create():
        started.set()
        try:
            MacroReleaseStore(source)
        finally:
            done.set()

    with ThreadPoolExecutor(max_workers=1) as pool:
        def write_under_guard(path, value):
            nonlocal future
            future = pool.submit(create)
            assert started.wait(2) and not done.wait(.15)
            assert read_company_macro_inputs(source, as_of=analysis.pit_cutoff) == context["macro_inputs"]
            write(path, value)
        monkeypatch.setattr(history, "write_json", write_under_guard)
        packet = build_company_decision_packet(analysis, context=context)
        path = persist_company_decision_packet(packet, state_dir=tmp_path / "state", publication_source=pin)
        future.result(timeout=10)
    assert json.loads(path.read_bytes()) == packet
    assert read_company_macro_inputs(source, as_of=analysis.pit_cutoff)["status"] == "READABLE"


def test_changed_corrupt_bytes_are_not_the_same_broken_macro_source(tmp_path):
    store, analysis, _ = _source(tmp_path)
    source = tmp_path / "state" / "macro_releases.sqlite3"
    source.parent.mkdir(parents=True)
    source.write_bytes(b"original unreadable macro fixture")
    inputs = read_company_macro_inputs(source, as_of=analysis.pit_cutoff)
    pin = store.publication_pin(analysis, macro_inputs=inputs, macro_path=source)
    expected = pin.macro_source.source_state()
    assert expected["files"]["database"]["sha256"] == hashlib.sha256(source.read_bytes()).hexdigest()
    assert expected["files"]["database"]["size_bytes"] == source.stat().st_size
    source.write_bytes(b"different unreadable macro fixture")
    assert read_company_macro_inputs(source, as_of=analysis.pit_cutoff) == inputs
    with pytest.raises(AnalysisSourceChanged):
        pin.run(lambda: pytest.fail("changed corrupt source was published"))


def test_old_absent_pin_cannot_reuse_research_cache_after_macro_creation(tmp_path):
    analysis, source, context, pin = _unavailable_macro_source(tmp_path)
    common = {"state_dir": tmp_path / "state", "knowledge_root": tmp_path / "knowledge",
              "context": context, "publication_source": pin}
    generate_company_research_advice(analysis, generate_fn=lambda *_: _valid_output(), **common)
    cache = company_research_advice_path(tmp_path / "state", "KR", "005930")
    before = cache.read_bytes()
    MacroReleaseStore(source)
    with pytest.raises(history.AnalysisArtifactPublicationConflict):
        generate_company_research_advice(analysis, generate_fn=lambda *_: pytest.fail("old input used model"), **common)
    assert cache.read_bytes() == before


def test_failed_unavailable_state_callback_releases_creator_and_company_guards(tmp_path):
    analysis, source, _, pin = _unavailable_macro_source(tmp_path)
    with pytest.raises(OSError, match="unavailable-state cache failure"):
        pin.run(lambda: (_ for _ in ()).throw(OSError("unavailable-state cache failure")))
    MacroReleaseStore(source)
    CompanyAnalysisStore(tmp_path / "observe").save(replace(analysis, analysis_id="after-state-callback-failure"))


def test_source_ownership_is_cross_process_and_crash_releases_it(tmp_path):
    import subprocess
    import sys

    source = tmp_path / "state" / "macro_releases.sqlite3"
    code = """import os,sys
from pathlib import Path
from stockbot.market_data.macro_release_store import macro_source_guard
with macro_source_guard(Path(sys.argv[1])):
    print('HELD', flush=True)
    sys.stdin.readline()
    os._exit(0)
"""
    child = subprocess.Popen([sys.executable, "-c", code, str(source)], stdin=subprocess.PIPE,
                             stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    started, done = Event(), Event()
    def create():
        started.set()
        try:
            MacroReleaseStore(source)
        finally:
            done.set()
    try:
        with ThreadPoolExecutor(max_workers=2) as pool:
            assert pool.submit(child.stdout.readline).result(timeout=10).strip() == "HELD"
            future = pool.submit(create)
            assert started.wait(2) and not done.wait(.15)
            assert not source.exists()
            output, error = child.communicate(input="\n", timeout=10)
            assert child.returncode == 0, (output, error)
            future.result(timeout=10)
        assert read_company_macro_inputs(source, as_of="2026-07-30T00:00:00Z")["status"] == "READABLE"
    finally:
        if child.poll() is None:
            child.kill()
            child.wait(timeout=10)


def test_source_state_fingerprint_failure_is_unavailable_before_model(tmp_path, monkeypatch):
    from stockbot.analysis import company_macro_context as macro_context

    store, analysis, _ = _source(tmp_path)
    source = tmp_path / "state" / "macro_releases.sqlite3"
    source.parent.mkdir(parents=True)
    source.write_bytes(b"unreadable fixture")
    inputs = read_company_macro_inputs(source, as_of=analysis.pit_cutoff)
    monkeypatch.setattr(macro_context, "_macro_source_state", lambda *_:
                        (_ for _ in ()).throw(PermissionError("fixture source fingerprint denied")))
    with pytest.raises(MacroInputPublicationUnavailable):
        store.publication_pin(analysis, macro_inputs=inputs, macro_path=source)
    assert source.read_bytes() == b"unreadable fixture"


def test_distinct_broken_sources_keep_distinct_packet_versions_and_source_fingerprints(tmp_path):
    store, analysis, _ = _source(tmp_path)
    source = tmp_path / "state" / "macro_releases.sqlite3"
    source.parent.mkdir(parents=True)
    packets, fingerprints = [], []
    for blob in (b"first corrupt source fixture", b"second corrupt source fixture"):
        source.write_bytes(blob)
        inputs = read_company_macro_inputs(source, as_of=analysis.pit_cutoff)
        pin = store.publication_pin(analysis, macro_inputs=inputs, macro_path=source)
        context = {"macro_inputs": inputs, "macro_publication_source_requirement": pin.macro_requirement()}
        packet = build_company_decision_packet(analysis, context=context)
        persist_company_decision_packet(packet, state_dir=tmp_path / "state", publication_source=pin)
        packets.append(packet)
        fingerprints.append(hashlib.sha256(blob).hexdigest())
    assert packets[0]["macro_input_receipt"] == packets[1]["macro_input_receipt"]
    assert packets[0]["packet_id"] != packets[1]["packet_id"]
    records = history.captured_artifact_history(tmp_path / "state", "KR", "005930", kind="COMPANY_DECISION_PACKET")
    assert len(records) == 2
    assert {json.loads(row["document"])["macro_publication_source_requirement"]["source_state"]["files"]["database"]["sha256"]
            for row in records} == set(fingerprints)


def test_real_research_api_macro_creation_returns_state_conflict_and_preserves_original(tmp_path, monkeypatch):
    from stockbot.analysis import company_research_advisor as adviser

    _source(tmp_path)
    state = tmp_path / "state"
    source = state / "macro_releases.sqlite3"
    monkeypatch.setattr(adviser, "_default_generate", lambda *_: _valid_output())
    with TestClient(create_app(state, tmp_path / "ledger", observe_dir=tmp_path / "observe",
        surface_snapshot_path=tmp_path / "no_surface.json", knowledge_root=tmp_path / "knowledge")) as client:
        first = client.post("/api/stock/research", json={"symbol": "005930", "market": "KR"})
        assert first.status_code == 200, first.text
        assert first.json()["advice"]["macro_publication_source_requirement"]["source_state"]["path_kind"] == "ABSENT"
        path = company_research_advice_path(state, "KR", "005930")
        previous = path.read_bytes()

        def generate(*_):
            MacroReleaseStore(source)
            return _valid_output()

        monkeypatch.setattr(adviser, "_default_generate", generate)
        changed = client.post("/api/stock/research", json={"symbol": "005930", "market": "KR", "force": True})
    assert changed.status_code == 409 and changed.json()["error_code"] == "RESEARCH_PUBLICATION_CONFLICT"
    assert path.read_bytes() == previous
    assert len(history.captured_artifact_history(state, "KR", "005930", kind="COMPANY_RESEARCH")) == 2
