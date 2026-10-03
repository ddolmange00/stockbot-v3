#!/usr/bin/env python3
"""Prompt drift audit — subagent/command/rule prompts must not reference stale repo paths.

The subagent system is deliberately LEAN (few coded agents + a shared doctrine + role playbooks,
see .claude/agents/README.md), and leanness is only safe if the prompts stay current. A prompt that
points to a renamed/moved file silently misdirects every spawn that reads it. This audit is the CI
guard: every CONCRETE repo path referenced in the governance prompt files must exist.

Scope: AGENTS.md, CLAUDE.md, PLAN.md, STRATEGY.md, .claude/agents/*.md,
.claude/commands/*.md, .claude/rules/*.md, .claude/skills/*/SKILL.md.
Checks CONCRETE, REPO-RELATIVE paths only — brace-expansions (``a/{x,y}``), globs (``a/*.py``), and
bare top-level dir refs are skipped (they are patterns, not literal files), keeping false positives
near zero. ABSOLUTE / home-anchored refs (``/abs/...``, ``~/aibrain/main/...``) are also skipped: they
point OUTSIDE this repo (e.g. the shared ~/aibrain kit) and cannot be validated here.
Run before committing prompt changes; ``test_prompt_drift_audit`` enforces it in the suite.
"""
from __future__ import annotations

import re
import sys
from pathlib import Path

# repo top-level dirs whose paths we treat as real file references. The current layout's dirs
# (``plan``·``rust``·``python``·``ui``·``strategies``·``research``·``config``) are listed too: after the
# 2026-09-26 instruction consolidation the prompts' remaining cross-references point mostly at
# ``plan/*.md`` and Rust sources, which a list of the pre-Rust dirs alone never saw (2026-10-04).
_TOP_DIRS = (
    "engine", "common", "v3_discord", "v3_trader", "shared", "scripts", "docs", "tests", "web", "dashboard",
    "aibrain", ".claude", "trade", "us_trade", "surface", "stockbot", "out_discord", "out_telegram",
    "plan", "rust", "python", "ui", "strategies", "research", "config",
)
# a path token = <top-dir>/<rest>. The regex always STARTS at a top-dir, so the leading char is part
# of the path (e.g. the dot of ``.claude``) — only TRAILING markup is stripped, never leading.
# ``-`` 도 lookbehind 에 포함한다(2026-08-16 오탐 수리): 하이픈으로 붙은 토큰은 더 큰 이름의
# 꼬리다 — 외부 URL ``.../openapi-docs/latest/openapi.json`` 의 ``docs/...`` 부분 문자열이
# 저장소 경로로 오인되던 실사고.
_PATH_RE = re.compile(
    r"(?<![\w./-])(?:" + "|".join(re.escape(d) for d in _TOP_DIRS) + r")/[\w./*{}§:,\-]+"
)
# trailing chars that are punctuation/markup, never part of a real path (rstrip-only). CJK fullwidth
# brackets/middot are intentional — prompts are Korean and wrap paths in them.
_TRAILING = "`).,;:'\"」』）·"  # noqa: RUF001
# only audit tokens that end in a real file extension — this targets the drift risk (renamed/moved
# FILES, e.g. the crypto BLOG_TEMPLATE_GUIDE bug) while skipping dir refs, prose dependency-diagram
# enumerations (``v3_discord/v3_trader/shared``), ellipsis patterns (``v3_trader/.../indicator``),
# and example-filename placeholders (``shared/verdict_reports/KR_...``) — near-zero false positives.
_EXTS = (
    ".md", ".py", ".js", ".json", ".jsonl", ".yaml", ".yml", ".toml", ".txt", ".plist", ".sh",
    ".rs", ".svelte", ".ts", ".ps1", ".cmd",
)


def _normalize(token: str) -> str | None:
    """Return a concrete FILE path, or None if the token is a pattern/dir/placeholder to skip."""
    tok = re.split(r"[:§]", token, maxsplit=1)[0].rstrip(_TRAILING)  # drop :NNN/§ tail + trailing markup
    if not tok or any(c in tok for c in "{}*") or "..." in tok:      # brace/glob/ellipsis = pattern
        return None
    if not tok.endswith(_EXTS):                                      # concrete file refs only
        return None
    return tok


_SCAN_GLOBS = (
    "AGENTS.md",
    "CLAUDE.md",
    "PLAN.md",
    "STRATEGY.md",
    ".claude/agents/*.md",
    ".claude/commands/*.md",
    ".claude/rules/*.md",
    ".claude/skills/*/SKILL.md",
)

# dotted MODULE refs (2026-07-02 AI-OS 감사: /verdict 커맨드가 소멸한 ``v3_trader.runtime.*``
# 모듈경로를 참조 — 파일경로 검사만으론 못 잡는 드리프트). top-level 패키지에 앵커된 2+ 세그먼트
# dotted 토큰만 검사한다. 꼬리 세그먼트는 함수/클래스 attr 일 수 있으므로, **어느 prefix 든**
# .py 파일 또는 디렉토리로 해석되면 통과(미해석 = 루트부터 죽은 모듈 = 드리프트).
# 사멸 네임스페이스(engine/v3_discord/out_*)를 일부러 유지 — 프롬프트에 남은 죽은 dotted 참조는
# _module_resolves 가 False 를 돌려 드리프트로 적발된다(빼면 영구 미탐지).
_TOP_PKGS = (
    "stockbot", "trade", "us_trade", "surface", "v3_trader", "dashboard",
    "engine", "v3_discord", "out_discord", "out_telegram",
)
_MODULE_RE = re.compile(
    r"\b(?:" + "|".join(re.escape(p) for p in _TOP_PKGS) + r")(?:\.[A-Za-z_]\w*)+"
)


def _module_resolves(repo_root: Path, dotted: str) -> bool:
    parts = dotted.split(".")
    for i in range(len(parts), 1, -1):  # prefix 2+ 세그먼트만 (top-pkg 단독은 항상 존재 → 무의미)
        base = repo_root.joinpath(*parts[:i])
        if base.with_suffix(".py").exists() or base.is_dir():
            return True
    return False


def referenced_modules(repo_root: Path) -> list[tuple[str, str]]:
    """Every top-package-anchored dotted module reference ``(source_file, dotted)`` in the scanned
    prompt files (deduped). Same non-vacuity contract as ``referenced_paths``."""
    refs: list[tuple[str, str]] = []
    seen: set[tuple[str, str]] = set()
    for pat in _SCAN_GLOBS:
        for f in sorted(repo_root.glob(pat)):
            rel = f.relative_to(repo_root).as_posix()
            text = f.read_text(encoding="utf-8")
            for m in _MODULE_RE.finditer(text):
                # 앞 문자가 경로/모듈 구분자면 더 긴 토큰의 꼬리(외부/중첩 참조) → 스킵
                if m.start() > 0 and text[m.start() - 1] in "/~.":
                    continue
                key = (rel, m.group())
                if key not in seen:
                    seen.add(key)
                    refs.append(key)
    return refs


def referenced_paths(repo_root: Path) -> list[tuple[str, str]]:
    """Every concrete ``(source_file, file_path)`` reference found in the scanned prompt files (deduped,
    whether the target exists or not). Exposed so a test can assert non-vacuity (a broken regex that
    finds nothing would otherwise make ``audit`` trivially pass)."""
    refs: list[tuple[str, str]] = []
    seen: set[tuple[str, str]] = set()
    for pat in _SCAN_GLOBS:
        for f in sorted(repo_root.glob(pat)):
            rel = f.relative_to(repo_root).as_posix()
            text = f.read_text(encoding="utf-8")
            for m in _PATH_RE.finditer(text):
                # skip absolute/home-anchored refs (``/...``, ``~/...``): the char right before the
                # top-dir match is a path separator → the token is external, not repo-relative.
                if m.start() > 0 and text[m.start() - 1] in "/~":
                    continue
                path = _normalize(m.group())
                if path is None:
                    continue
                key = (rel, path)
                if key not in seen:
                    seen.add(key)
                    refs.append(key)
    return refs


def audit(repo_root: Path) -> list[tuple[str, str]]:
    """Return ``(source_file, missing_ref)`` — 실존하지 않는 파일경로 참조 + 해석 불가 dotted 모듈 참조."""
    def _path_exists(src: str, path: str) -> bool:
        return (repo_root / path).exists() or (repo_root / src).parent.joinpath(path).exists()

    misses = [(src, p) for src, p in referenced_paths(repo_root) if not _path_exists(src, p)]
    misses += [(src, d) for src, d in referenced_modules(repo_root)
               if not _module_resolves(repo_root, d)]
    return misses


def main() -> int:
    repo_root = Path(__file__).resolve().parents[2]
    misses = audit(repo_root)
    if not misses:
        print("✅ prompt drift audit: 모든 참조 경로 실재")
        return 0
    print(f"❌ prompt drift audit: {len(misses)}개 stale 경로 참조")
    for src, path in misses:
        print(f"  {src} → MISSING {path}")
    return 1


if __name__ == "__main__":
    sys.exit(main())
