"""Actual registration/Parquet path: immutable revisions and honest publication failures."""
import hashlib
import json
from dataclasses import replace

import pytest

from stockbot.analysis import knowledge_base, knowledge_history
from stockbot.analysis.knowledge_base import register_knowledge
from stockbot.analysis.knowledge_history import (
    EXISTING,
    PREPARED,
    PUBLISHED,
    knowledge_registration_history,
)
from stockbot.shared.analysis_lake import AnalysisLakeUnavailable
from stockbot.shared.contracts.knowledge_item import KnowledgeItem
from stockbot.shared.paths import knowledge_history_lake_dir, knowledge_item_path


def _item(content="original"):
    return KnowledgeItem(item_id="a" * 32, kind="SYMBOL_THESIS", title="회사 참고자료",
        content=content, source="fixture", registered_at="2000-01-01T00:00:00Z", symbol="NVDA")


def _path(root):
    item = _item()
    return knowledge_item_path(root, item.kind, item.item_id)


def _history(root, **kwargs):
    item = _item()
    return knowledge_registration_history(root, item.kind, item.item_id, **kwargs)


def test_real_registration_preserves_raw_previous_unknown_and_repeated_revision(tmp_path):
    root = tmp_path / "knowledge"
    path = _path(root)
    path.parent.mkdir(parents=True)
    original = replace(_item(), registered_at="unknown")
    raw = (json.dumps(original.to_dict(), ensure_ascii=False, indent="\t") + "\r\n").encode()
    path.write_bytes(raw)  # Existing legacy bytes, not retroactively registered by this feature.
    assert register_knowledge(_item("corrected"), knowledge_root=root)[1] is None
    rows = _history(root)
    assert len(rows) == 3
    old = next(row for row in rows if row["phase"] == EXISTING)
    published = next(row for row in rows if row["phase"] == PUBLISHED)
    assert old["document"].encode() == raw and old["declared_registered_at"] == "unknown"
    assert old["document_sha256"] == hashlib.sha256(raw).hexdigest()
    assert published["document"].encode() == path.read_bytes()
    assert _history(root, as_of_ns=old["observed_at_ns"] - 1) == []
    assert not any(row["phase"] == PUBLISHED for row in _history(root, as_of_ns=old["observed_at_ns"]))
    # Declared 2000 registration cannot backdate today's observed publication.
    assert published["observed_at_ns"] > old["observed_at_ns"]
    assert register_knowledge(_item(), knowledge_root=root)[1] is None
    assert register_knowledge(_item("corrected"), knowledge_root=root)[1] is None
    after = _history(root)
    assert after[:3] == rows
    versions = [row for row in after if row["phase"] == PUBLISHED]
    assert len(versions) == 3 and len({row["event_id"] for row in versions}) == 3
    assert versions[0]["document_sha256"] == versions[2]["document_sha256"]
    lake = knowledge_history_lake_dir(root)
    assert list((lake / "knowledge_events").rglob("*.parquet"))
    # Lake manifest JSON is required; individual revision JSON sidecars are not produced.
    assert all(path.parent.name == "_manifests" for path in (lake / "knowledge_events").rglob("*.json"))


def test_identical_typed_retry_keeps_original_whitespace_and_observes_only_now(tmp_path):
    root = tmp_path / "knowledge"
    path = _path(root)
    path.parent.mkdir(parents=True)
    raw = (json.dumps(_item().to_dict(), indent="\t", ensure_ascii=False) + "\r\n").encode()
    path.write_bytes(raw)
    assert register_knowledge(_item(), knowledge_root=root)[1] is None
    assert path.read_bytes() == raw
    rows = _history(root)
    assert {row["phase"] for row in rows} == {EXISTING, PREPARED, PUBLISHED}
    assert all(row["document"].encode() == raw for row in rows)
    assert register_knowledge(_item(), knowledge_root=root)[1] is None
    assert _path(root).read_bytes() == raw and _history(root) == rows


def test_missing_native_history_cannot_overwrite_current_source(tmp_path, monkeypatch):
    root = tmp_path / "knowledge"
    assert register_knowledge(_item(), knowledge_root=root)[1] is None
    prior = _path(root).read_bytes()
    def missing(*_):
        raise AnalysisLakeUnavailable("fixture missing capability")
    monkeypatch.setattr(knowledge_history, "core", missing)
    item, reason = register_knowledge(_item("replacement"), knowledge_root=root)
    assert item is None and "AnalysisLakeUnavailable" in reason and "교체하지" in reason
    assert _path(root).read_bytes() == prior


def test_atomic_write_failure_keeps_old_and_prepared_but_never_marks_published(tmp_path, monkeypatch):
    root = tmp_path / "knowledge"
    assert register_knowledge(_item(), knowledge_root=root)[1] is None
    prior, before = _path(root).read_bytes(), _history(root)
    def refused(*_):
        raise OSError("fixture atomic write failure")
    monkeypatch.setattr(knowledge_base, "write_json", refused)
    item, reason = register_knowledge(_item("replacement"), knowledge_root=root)
    assert item is None and "되돌리지" in reason
    assert _path(root).read_bytes() == prior
    after = _history(root)
    assert after[:len(before)] == before
    new = after[len(before):]
    assert {row["phase"] for row in new} == {EXISTING, PREPARED}
    assert json.loads(next(row["document"] for row in new if row["phase"] == PREPARED))["content"] == "replacement"


def test_postwrite_archive_failure_is_not_reported_as_rollback_and_retry_is_new_observation(tmp_path, monkeypatch):
    root = tmp_path / "knowledge"
    assert register_knowledge(_item(), knowledge_root=root)[1] is None
    assert register_knowledge(_item("intermediate B"), knowledge_root=root)[1] is None
    put = knowledge_history._put
    def fail_confirmation(root, rows):
        if rows[0][1] == PUBLISHED:
            raise OSError("fixture failed publication receipt")
        return put(root, rows)
    monkeypatch.setattr(knowledge_history, "_put", fail_confirmation)
    item, reason = register_knowledge(_item(), knowledge_root=root)
    assert item is None and "되돌리지" in reason
    assert json.loads(_path(root).read_bytes())["content"] == "original"
    unconfirmed = next(row for row in _history(root) if row["phase"] == PREPARED
                       and json.loads(row["document"])["content"] == "original"
                       and row["event_id"] != _history(root)[0]["event_id"])
    assert not any(row["phase"] == PUBLISHED and row["event_id"] == unconfirmed["event_id"] for row in _history(root))
    monkeypatch.setattr(knowledge_history, "_put", put)
    assert register_knowledge(_item(), knowledge_root=root)[1] is None
    confirmed = _history(root)[-1]
    assert confirmed["phase"] == PUBLISHED and confirmed["event_id"] != unconfirmed["event_id"]
    assert confirmed["observed_at_ns"] > unconfirmed["observed_at_ns"]


def test_corrupt_original_and_corrupt_archive_each_refuse_replacement(tmp_path):
    root = tmp_path / "knowledge"
    assert register_knowledge(_item(), knowledge_root=root)[1] is None
    current = _path(root)
    raw = current.read_bytes()
    current.write_bytes(b'{"item_id":"one","item_id":"two"}')
    assert register_knowledge(_item("replacement"), knowledge_root=root)[0] is None
    assert current.read_bytes() == b'{"item_id":"one","item_id":"two"}'
    current.write_bytes(raw)
    archive = knowledge_history_lake_dir(root) / "knowledge_events"
    pointer = next(archive.rglob("CURRENT"))
    pointer.write_text("corrupted generation")
    assert register_knowledge(_item("replacement"), knowledge_root=root)[0] is None
    assert current.read_bytes() == raw
    with pytest.raises(knowledge_history.KnowledgeSourceUnavailable):
        _history(root)


def test_kind_collision_and_wrong_readback_never_get_publication_receipts(tmp_path, monkeypatch):
    root = tmp_path / "knowledge"
    assert register_knowledge(_item(), knowledge_root=root)[1] is None
    other = replace(_item(), kind="STRATEGY_NOTE", symbol=None)
    assert register_knowledge(other, knowledge_root=root)[0] is None
    assert not knowledge_item_path(root, other.kind, other.item_id).exists()
    before = _history(root)
    write = knowledge_base.write_json
    def changed(path, value):
        write(path, {**value, "content": "different bytes"})
    monkeypatch.setattr(knowledge_base, "write_json", changed)
    item, reason = register_knowledge(_item("expected bytes"), knowledge_root=root)
    assert item is None and "불일치" in reason
    assert not any(row["phase"] == PUBLISHED for row in _history(root)[len(before):])


@pytest.mark.parametrize("cutoff", [-1, True, "unknown"])
def test_invalid_observation_clock_is_not_coerced_to_an_empty_historical_result(tmp_path, cutoff):
    with pytest.raises(knowledge_history.KnowledgeSourceUnavailable):
        _history(tmp_path / "absent", as_of_ns=cutoff)
