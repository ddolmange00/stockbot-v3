"""The linked-asset registry guard.

The external-context decision-feature bundle and its shrink-only entry/exit decisions (and the
deployed policy file's Shadow-only lock) moved to Rust with their Python originals in STR-25 (C)
(``rust/stock-strategy`` ``external_context``, ``tests/golden_external_context.rs``). The
registry's reader (``linked_ideas``) is Rust's too (``stock-surface desk-collect``).
"""
from __future__ import annotations

import json
from pathlib import Path

_PROJECT_ROOT = Path(__file__).resolve().parents[2]
_REGISTRY_PATH = _PROJECT_ROOT / "config" / "linked_asset_registry.json"


def test_deployed_linked_asset_registry_never_activates_without_primary_evidence() -> None:
    registry = json.loads(_REGISTRY_PATH.read_text(encoding="utf-8"))

    assert registry["schema"] == "linked_asset_registry.v1"
    assert registry["relations"]
    for relation in registry["relations"]:
        evidence_url = str(relation.get("evidence_url") or "")
        verified_at = str(relation.get("verified_at") or "")
        if not evidence_url.startswith("https://") or not verified_at:
            assert relation.get("status") != "ACTIVE", relation.get("relation_id")
