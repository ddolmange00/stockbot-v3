"""AB-0006: validate_state pytest-attestation 강화 (강제기 자가테스트).

scripts/aibrain/validate_state.py는 importable 패키지가 아니라 importlib로 로드 후 모듈 globals를
tmp aibrain 디렉터리로 monkeypatch해 검증한다. 핵심: 코드검증 done item은 evidence 저널에 실제
pytest 결과 라인('N passed')이 있어야 통과(선언≠실행 attestation).
"""
from __future__ import annotations

import importlib.util
from pathlib import Path

_VALIDATE_PATH = Path(__file__).resolve().parents[2] / "scripts" / "aibrain" / "validate_state.py"


def _load_module():
    spec = importlib.util.spec_from_file_location("aibrain_validate_state_test", _VALIDATE_PATH)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def _point_at(mod, root: Path):
    brain = root / "aibrain"
    mod.ROOT = root
    mod.BRAIN = brain
    mod.BACKLOG = brain / "state" / "backlog"
    mod.LOCK = brain / "state" / "locks" / "project.lock"
    mod.STATUS = brain / "state" / "STATUS.md"
    mod.EVENTS = brain / "state" / "META_LOG" / "events.jsonl"


def _scaffold(root: Path):
    brain = root / "aibrain"
    for d in ("state/backlog", "state/JOURNAL", "state/META_LOG", "state/locks"):
        (brain / d).mkdir(parents=True, exist_ok=True)
    (brain / "state" / "META_LOG" / "events.jsonl").write_text("", encoding="utf-8")
    (brain / "state" / "STATUS.md").write_text(
        "# STATUS\n\n## backlog 요약\n> generated\n\n", encoding="utf-8"
    )
    return brain


_DONE_ITEM = """---
id: AB-9001
title: code-change done item
status: done
priority: P2
impact_scope: [code-quality]
tags: [migration]
claimed_by: null
lease_until: null
depends_on: []
touched_paths: [v3_discord/scanner/foo.py]
approval_required: false
verification_required: [internal-logic]
rollback: revert
evidence_links: [aibrain/state/JOURNAL/cycle.md]
created_at: 2026-06-08
updated_at: 2026-06-08
---
"""


def _write_item(brain: Path, body: str, name: str = "AB-9001.md"):
    (brain / "state" / "backlog" / name).write_text(body, encoding="utf-8")


def _write_journal(brain: Path, text: str):
    (brain / "state" / "JOURNAL" / "cycle.md").write_text(text, encoding="utf-8")


def test_code_done_without_pytest_line_fails(tmp_path):
    mod = _load_module()
    brain = _scaffold(tmp_path)
    _point_at(mod, tmp_path)
    _write_item(brain, _DONE_ITEM)
    _write_journal(brain, "AB-9001 work done and verified manually.")  # no pytest result line
    errs = mod.validate(mod._items())
    assert any("clean pytest" in e for e in errs), errs


def test_code_done_with_pytest_line_passes(tmp_path):
    mod = _load_module()
    brain = _scaffold(tmp_path)
    _point_at(mod, tmp_path)
    _write_item(brain, _DONE_ITEM)
    _write_journal(brain, "AB-9001 verified. ran tests: 1234 passed in 5s. ruff clean.")
    errs = mod.validate(mod._items())
    assert not any("AB-9001" in e for e in errs), errs


def test_prose_passed_does_not_satisfy(tmp_path):
    # "passed review" prose must NOT count — only the pytest summary format (digits + passed).
    mod = _load_module()
    brain = _scaffold(tmp_path)
    _point_at(mod, tmp_path)
    _write_item(brain, _DONE_ITEM)
    _write_journal(brain, "AB-9001 verified. it passed review.")  # no "N passed"
    errs = mod.validate(mod._items())
    assert any("clean pytest" in e for e in errs), errs


def test_docs_only_done_exempt_from_pytest(tmp_path):
    mod = _load_module()
    brain = _scaffold(tmp_path)
    _point_at(mod, tmp_path)
    docs_item = _DONE_ITEM.replace("verification_required: [internal-logic]",
                                   "verification_required: [docs-only]")
    _write_item(brain, docs_item)
    _write_journal(brain, "AB-9001 verified (docs only).")  # no pytest line, but docs-only
    errs = mod.validate(mod._items())
    assert not any("clean pytest" in e for e in errs), errs


def test_zero_passed_rejected(tmp_path):
    # "0 passed" must NOT attest (Codex: a failing/empty run isn't evidence of work).
    mod = _load_module()
    brain = _scaffold(tmp_path)
    _point_at(mod, tmp_path)
    _write_item(brain, _DONE_ITEM)
    _write_journal(brain, "AB-9001 verified. 0 passed in 0.1s.")
    errs = mod.validate(mod._items())
    assert any("clean pytest" in e for e in errs), errs


def test_failed_in_summary_rejected(tmp_path):
    # "1 failed, 2 passed" on the summary line must NOT attest.
    mod = _load_module()
    brain = _scaffold(tmp_path)
    _point_at(mod, tmp_path)
    _write_item(brain, _DONE_ITEM)
    _write_journal(brain, "AB-9001 verified. 1 failed, 2 passed in 3s.")
    errs = mod.validate(mod._items())
    assert any("clean pytest" in e for e in errs), errs


def test_errors_in_summary_rejected(tmp_path):
    mod = _load_module()
    brain = _scaffold(tmp_path)
    _point_at(mod, tmp_path)
    _write_item(brain, _DONE_ITEM)
    _write_journal(brain, "AB-9001 verified. 2 errors, 3 passed.")
    errs = mod.validate(mod._items())
    assert any("clean pytest" in e for e in errs), errs


def test_prior_failure_prose_does_not_break_clean_summary(tmp_path):
    # A separate line mentioning earlier failures must NOT invalidate the clean final summary line.
    mod = _load_module()
    brain = _scaffold(tmp_path)
    _point_at(mod, tmp_path)
    _write_item(brain, _DONE_ITEM)
    _write_journal(brain, "AB-9001 verified.\nfirst 3 failed, fixed them.\n1900 passed in 5s.\n")
    errs = mod.validate(mod._items())
    assert not any("AB-9001" in e for e in errs), errs


def test_verified_and_pytest_must_be_same_journal(tmp_path):
    # verified in one evidence file, pytest summary in ANOTHER → must NOT pass (same-journal rule).
    mod = _load_module()
    brain = _scaffold(tmp_path)
    _point_at(mod, tmp_path)
    item = _DONE_ITEM.replace(
        "evidence_links: [aibrain/state/JOURNAL/cycle.md]",
        "evidence_links: [aibrain/state/JOURNAL/a.md, aibrain/state/JOURNAL/b.md]",
    )
    _write_item(brain, item)
    (brain / "state" / "JOURNAL" / "a.md").write_text("AB-9001 verified manually.", encoding="utf-8")
    (brain / "state" / "JOURNAL" / "b.md").write_text("AB-9001 1900 passed in 5s.", encoding="utf-8")
    errs = mod.validate(mod._items())
    assert any("clean pytest" in e for e in errs), errs  # verified journal lacks the pytest line


def test_pytest_summary_ok_unit():
    mod = _load_module()
    ok = mod._pytest_summary_ok
    assert ok("1900 passed in 5.2s")
    assert ok("12 passed, 1 skipped in 3.2s")
    assert not ok("0 passed")
    assert not ok("1 failed, 2 passed in 3s")
    assert not ok("2 errors, 3 passed")
    assert not ok("the change passed review")
    assert not ok("all tests passed")  # no count
