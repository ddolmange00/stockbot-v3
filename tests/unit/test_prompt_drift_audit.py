"""The subagent/command/rule prompts must not reference stale repo file paths.

Guards the LEAN subagent system (.claude/agents/README.md): few coded agents + a shared doctrine +
role playbooks is only safe if the prompts stay current. A renamed/moved file referenced in a prompt
silently misdirects every spawn that reads it — this catches that in CI.
"""
from __future__ import annotations

import importlib.util
from pathlib import Path

_REPO_ROOT = Path(__file__).resolve().parents[2]
_AUDIT_PY = _REPO_ROOT / "scripts" / "aibrain" / "prompt_drift_audit.py"


def _load():
    spec = importlib.util.spec_from_file_location("prompt_drift_audit", _AUDIT_PY)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def test_no_stale_path_references():
    misses = _load().audit(_REPO_ROOT)
    assert not misses, "stale path references in prompt files:\n" + "\n".join(
        f"  {src} → MISSING {p}" for src, p in misses
    )


def test_audit_is_not_vacuous():
    # a broken regex that finds nothing would make test_no_stale_path_references trivially pass —
    # pin that the audit actually extracted a meaningful number of real file references.
    refs = _load().referenced_paths(_REPO_ROOT)
    assert len(refs) >= 10, f"audit found only {len(refs)} refs — regex likely broken (vacuous pass)"
    # and that it really inspects the doctrine/playbook cross-references it is meant to protect
    paths = {p for _, p in refs}
    assert ".claude/agents/_SHARED_DOCTRINE.md" in paths
    assert ".claude/workflows/deep-review.js" in paths


def test_audit_catches_a_broken_reference(tmp_path):
    # synthesize a prompt file referencing a non-existent file under a real top-dir → must be flagged
    mod = _load()
    agents = tmp_path / ".claude" / "agents"
    agents.mkdir(parents=True)
    (agents / "bogus.md").write_text("see `engine/shared/does_not_exist_xyz.py` for details", encoding="utf-8")
    misses = mod.audit(tmp_path)
    assert (".claude/agents/bogus.md", "engine/shared/does_not_exist_xyz.py") in misses
