"""aibrain 인테이크 인덱스 생성기·lint 테스트 (N2, 2026-06-14)."""
from __future__ import annotations

import importlib

import pytest

mod = importlib.import_module("scripts.aibrain.intake_index")


# ── frontmatter 파서 (독립 복제) ──────────────────────────────────────────────────────

def test_parse_frontmatter_scalars_and_lists():
    text = (
        "---\n"
        "id: IN-0001\n"
        "summary: hello world\n"
        "target_modules: [a/b.py, c/d.py]\n"
        "tags: []\n"
        "---\n"
        "body here\n"
    )
    fm = mod.parse_frontmatter(text)
    assert fm["id"] == "IN-0001"
    assert fm["summary"] == "hello world"
    assert fm["target_modules"] == ["a/b.py", "c/d.py"]
    assert fm["tags"] == []


def test_parse_frontmatter_missing_block_is_empty():
    assert mod.parse_frontmatter("no frontmatter here") == {}
    assert mod.parse_frontmatter("") == {}


# ── lint ──────────────────────────────────────────────────────────────────────────────

_VOCAB = {"status": {"new", "triaged", "applied"}, "systems": {"trader.entry", "trader.risk"}}


def _item(**over):
    base = {"_file": "IN-0001.md", "id": "IN-0001", "source_ref": "r#1", "summary": "s",
            "target_modules": ["x"], "status": "new"}
    base.update(over)
    return base


def test_lint_clean():
    assert mod.lint([_item()], _VOCAB) == []


def test_lint_missing_required_field():
    errs = mod.lint([_item(summary="")], _VOCAB)
    assert any("summary" in e for e in errs)


def test_lint_bad_status_and_system():
    errs = mod.lint([_item(status="bogus", applies_to_systems=["nope.system"])], _VOCAB)
    assert any("status 'bogus'" in e for e in errs)
    assert any("nope.system" in e for e in errs)


def test_lint_duplicate_and_malformed_id():
    errs = mod.lint([_item(id="IN-0001"), _item(id="IN-0001")], _VOCAB)
    assert any("중복 id" in e for e in errs)
    errs2 = mod.lint([_item(id="IN-1")], _VOCAB)
    assert any("형식" in e for e in errs2)


# ── render_index ──────────────────────────────────────────────────────────────────────

def test_render_active_and_autogen_header():
    out = mod.render_index([_item(summary="alpha")])
    assert mod._AUTOGEN in out
    assert "alpha" in out
    assert "Active" in out


def test_render_terminal_folds_to_details():
    out = mod.render_index([_item(status="applied", linked_backlog=["AB-0003"])])
    assert "<details>" in out
    assert "AB-0003" in out
    # applied item must NOT appear in the active table region (only in folded section)
    active_region = out.split("Terminal")[0]
    assert "AB-0003" not in active_region


def test_render_grouping_only_above_threshold():
    few = [_item(id=f"IN-{i:04d}", applies_to_systems=["trader.entry"]) for i in range(3)]
    assert "시스템별 라우팅" not in mod.render_index(few)
    many = [_item(id=f"IN-{i:04d}", applies_to_systems=["trader.entry"])
            for i in range(mod.GROUPING_THRESHOLD + 2)]
    assert "시스템별 라우팅" in mod.render_index(many)


# ── 파일 기반 (--check drift) ─────────────────────────────────────────────────────────

def _write_intake(tmp_path, monkeypatch):
    intake = tmp_path / "intake"
    intake.mkdir()
    (intake / "_schema.md").write_text(
        "```vocab\nstatus: new, triaged, applied\nsystems: trader.entry\n```\n", encoding="utf-8")
    (intake / "IN-0001.md").write_text(
        "---\nid: IN-0001\nsource_ref: r#1\nsummary: s\ntarget_modules: [x]\nstatus: new\n---\nb\n",
        encoding="utf-8")
    monkeypatch.setattr(mod, "INTAKE", intake)
    monkeypatch.setattr(mod, "INDEX", intake / "INDEX.md")
    monkeypatch.setattr(mod, "SCHEMA", intake / "_schema.md")
    return intake


def test_check_detects_drift(tmp_path, monkeypatch):
    _write_intake(tmp_path, monkeypatch)
    # no INDEX yet → drift → exit 1
    assert mod.main(["--check"]) == 1
    # generate → check clean
    assert mod.main(["--generate"]) == 0
    assert mod.main(["--check"]) == 0
    # mutate an IN file without regenerating → drift again
    (tmp_path / "intake" / "IN-0002.md").write_text(
        "---\nid: IN-0002\nsource_ref: r#2\nsummary: s2\ntarget_modules: [y]\nstatus: new\n---\nb\n",
        encoding="utf-8")
    assert mod.main(["--check"]) == 1


def test_check_catches_schema_violation(tmp_path, monkeypatch):
    intake = _write_intake(tmp_path, monkeypatch)
    mod.main(["--generate"])
    (intake / "IN-0003.md").write_text(  # missing required target_modules + bad status
        "---\nid: IN-0003\nsource_ref: r#3\nsummary: s3\nstatus: bogus\n---\nb\n", encoding="utf-8")
    mod.main(["--generate"])  # regen so drift isn't the trigger
    assert mod.main(["--check"]) == 1


def test_requires_a_mode():
    with pytest.raises(SystemExit):
        mod.main([])
