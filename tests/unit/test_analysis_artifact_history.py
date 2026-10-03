"""Original judgments survive corrections and failed/concurrent publication."""
from __future__ import annotations

import hashlib
import json
from concurrent.futures import ThreadPoolExecutor
from dataclasses import replace
from threading import Barrier, Event

import pytest

from stockbot.analysis import analysis_artifact_history as history
from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
from stockbot.analysis.company_macro_context import (
    MacroInputPublicationUnavailable,
    read_company_macro_inputs,
)
from stockbot.market_data.macro_release_store import MacroReleaseStore
from stockbot.shared.analysis_lake import AnalysisSourceChanged
from stockbot.shared.paths import analysis_artifact_lake_dir, company_research_advice_path
from tests.unit.test_company_analysis import _analysis_with_contract_finding as _analysis
from tests.unit.test_company_macro_context import _retained_inputs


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


def _source(tmp_path):
    store = CompanyAnalysisStore(tmp_path / "observe")
    analysis = _analysis()
    store.save(analysis)
    return store, analysis, store.publication_pin(analysis)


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


def test_macro_callback_failure_releases_sqlite_and_company_source_guards(tmp_path):
    store, analysis, macro, _, pin = _macro_source(tmp_path)
    with pytest.raises(OSError, match="cache fixture failure"):
        pin.run(lambda: (_ for _ in ()).throw(OSError("cache fixture failure")))
    _correct_macro(macro)
    store.save(replace(analysis, analysis_id="source-after-macro-failure"))
    assert store.load("KR", "005930").analysis_id == "source-after-macro-failure"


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
