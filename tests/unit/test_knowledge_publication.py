"""Canonical reference changes cannot publish a mixed research explanation."""
from __future__ import annotations

from dataclasses import replace

import pytest

from stockbot.analysis.knowledge_base import register_knowledge
from stockbot.analysis.knowledge_publication import KnowledgePublicationPin
from stockbot.shared.contracts.knowledge_item import KnowledgeItem
from tests.unit.test_analysis_artifact_history import _source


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


def test_reference_callback_failure_releases_reference_and_company_ownership(tmp_path):
    root, args = _research(tmp_path)
    source = KnowledgePublicationPin.capture(root)
    pin = replace(args["publication_source"], knowledge_source=source.with_selection(source.items))
    with pytest.raises(OSError, match="fixture callback"):
        pin.run(lambda: (_ for _ in ()).throw(OSError("fixture callback")))
    assert register_knowledge(_item("after failed callback"), knowledge_root=root)[1] is None
    from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
    CompanyAnalysisStore(tmp_path / "observe").save(replace(args["analysis"], analysis_id="after-reference-callback"))
