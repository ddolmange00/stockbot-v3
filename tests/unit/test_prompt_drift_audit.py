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
    # pin that the audit actually extracted a meaningful number of real file references
    # (21 on 2026-10-04: the spec-authority links of AGENTS/CLAUDE/PLAN/STRATEGY into plan/*.md,
    # aibrain/state/STATUS.md, rust/ and stockbot/ sources).
    refs = _load().referenced_paths(_REPO_ROOT)
    assert len(refs) >= 10, f"audit found only {len(refs)} refs — regex likely broken (vacuous pass)"
    # and that it really inspects the cross-references it is meant to protect. Since the 2026-09-26
    # instruction consolidation the agents/rules files are thin pointers (no doctrine/playbook
    # links of their own); what is left to guard is the spec-authority map AGENTS.md and PLAN.md carry.
    pairs = set(refs)
    assert ("AGENTS.md", "aibrain/state/STATUS.md") in pairs
    assert ("AGENTS.md", "plan/LIVE.md") in pairs
    assert ("PLAN.md", "plan/S8.md") in pairs
    assert any(p.startswith("rust/") for _, p in refs)
    sources = {src for src, _ in refs}
    assert {"AGENTS.md", "CLAUDE.md", "PLAN.md", "STRATEGY.md"} <= sources


def test_audit_catches_a_broken_reference(tmp_path):
    # synthesize a prompt file referencing a non-existent file under a real top-dir → must be flagged
    mod = _load()
    agents = tmp_path / ".claude" / "agents"
    agents.mkdir(parents=True)
    (agents / "bogus.md").write_text("see `engine/shared/does_not_exist_xyz.py` for details", encoding="utf-8")
    misses = mod.audit(tmp_path)
    assert (".claude/agents/bogus.md", "engine/shared/does_not_exist_xyz.py") in misses


def test_us_trade_path_is_not_truncated_to_trade_suffix(tmp_path):
    """A real us_trade path must be checked from its own root, not mid-token as trade/... ."""
    mod = _load()
    agents = tmp_path / ".claude" / "agents"
    agents.mkdir(parents=True)
    target = tmp_path / "stockbot" / "app" / "us_order_runner.py"
    target.parent.mkdir(parents=True)
    target.write_text("", encoding="utf-8")
    (agents / "us.md").write_text("see `stockbot/app/us_order_runner.py`", encoding="utf-8")

    refs = mod.referenced_paths(tmp_path)
    assert (".claude/agents/us.md", "stockbot/app/us_order_runner.py") in refs
    assert (".claude/agents/us.md", "bot/app/us_order_runner.py") not in refs
    assert mod.audit(tmp_path) == []


def test_paths_may_resolve_relative_to_prompt_file(tmp_path):
    mod = _load()
    rules = tmp_path / ".claude" / "rules"
    rules.mkdir(parents=True)
    (rules / "workflow.md").write_text("see `notes/detail.md`", encoding="utf-8")
    target = rules / "notes" / "detail.md"
    target.parent.mkdir()
    target.write_text("", encoding="utf-8")

    assert mod.audit(tmp_path) == []


def test_dotted_module_refs_resolve():
    # 2026-07-02 AI-OS 감사: /verdict 가 소멸한 v3_trader.runtime.* dotted 모듈경로를 참조했던
    # 드리프트 — 파일경로 검사만으론 못 잡음. 현재 prompt 파일들의 dotted 참조가 전부 해석돼야 함.
    mod = _load()
    dead = [(src, d) for src, d in mod.referenced_modules(_REPO_ROOT)
            if not mod._module_resolves(_REPO_ROOT, d)]
    assert not dead, "unresolvable dotted module refs in prompt files:\n" + "\n".join(
        f"  {src} → {d}" for src, d in dead
    )


def test_dotted_module_check_is_not_vacuous(tmp_path):
    # regex 가 깨져 0건이면 test_dotted_module_refs_resolve 가 공허 통과한다. 2026-09-26 지침 통합 이후
    # 실제 prompt 파일에는 dotted 모듈 참조가 0건이다(그때까지의 핀 ``stockbot.app.runner`` 는 지침
    # 문서에서 빠졌고 그 모듈도 STR-25 S1 에서 삭제) — 그래서 두 가지로 잠근다:
    # ① 같은 스캔 경로가 합성 prompt 의 실재 ``stockbot`` 모듈 참조를 실제로 추출한다.
    mod = _load()
    agents = tmp_path / ".claude" / "agents"
    agents.mkdir(parents=True)
    pkg = tmp_path / "stockbot" / "shared"
    pkg.mkdir(parents=True)
    (pkg / "legacy_retirement.py").write_text("", encoding="utf-8")
    (agents / "ok.md").write_text(
        "fence = `stockbot.shared.legacy_retirement.install_import_guard`", encoding="utf-8"
    )
    found = {d for _, d in mod.referenced_modules(tmp_path)}
    assert "stockbot.shared.legacy_retirement.install_import_guard" in found
    assert mod.audit(tmp_path) == []
    # ② 실제 prompt 파일에서 추출한 집합이 독립 정규식(최소 형태)이 찾는 집합을 빠짐없이 덮는다 —
    #    참조가 다시 생기면 그때부터 해석 검사가 실물을 본다.
    import re

    independent = set()
    for pat in mod._SCAN_GLOBS:
        for f in _REPO_ROOT.glob(pat):
            text = f.read_text(encoding="utf-8")
            independent |= set(re.findall(r"(?<![\w/~.])stockbot(?:\.[A-Za-z_]\w*)+", text))
    extracted = {d for _, d in mod.referenced_modules(_REPO_ROOT)}
    assert independent <= extracted


def test_dotted_module_check_catches_dead_module(tmp_path):
    # 소멸 모듈 dotted 참조(감사 사례와 동형: v3_trader.runtime.*) → audit 이 flag 해야 함.
    # 앵커는 _TOP_PKGS 에 실존하는 top-pkg 여야 매칭됨(engine 은 소멸 → trade 로 canary 갱신).
    mod = _load()
    agents = tmp_path / ".claude" / "agents"
    agents.mkdir(parents=True)
    (tmp_path / "stockbot").mkdir()  # top-pkg 는 존재하되 하위 모듈은 없음
    (agents / "bogus.md").write_text("run `trade.gone.dead_module` daily", encoding="utf-8")
    misses = mod.audit(tmp_path)
    assert (".claude/agents/bogus.md", "trade.gone.dead_module") in misses


def test_dotted_module_attr_tail_tolerated(tmp_path):
    # 모듈 + attr 꼬리(stockbot.shared.quant.risk_sizer.size_long 류)는 prefix 가 해석되므로 통과해야 함
    mod = _load()
    agents = tmp_path / ".claude" / "agents"
    agents.mkdir(parents=True)
    pkg = tmp_path / "stockbot" / "shared" / "quant"
    pkg.mkdir(parents=True)
    (pkg / "risk_sizer.py").write_text("def size_long(): ...", encoding="utf-8")
    (agents / "ok.md").write_text("use `stockbot.shared.quant.risk_sizer.size_long`", encoding="utf-8")
    assert mod.audit(tmp_path) == []
