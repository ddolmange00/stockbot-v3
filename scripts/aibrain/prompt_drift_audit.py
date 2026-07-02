#!/usr/bin/env python3
"""Prompt drift audit — subagent/command/rule prompts must not reference stale repo paths.

The subagent system is deliberately LEAN (few coded agents + a shared doctrine + role playbooks,
see .claude/agents/README.md), and leanness is only safe if the prompts stay current. A prompt that
points to a renamed/moved file silently misdirects every spawn that reads it. This audit is the CI
guard: every CONCRETE repo path referenced in the governance prompt files must exist.

Scope: .claude/agents/*.md, .claude/commands/*.md, .claude/rules/*.md, .claude/skills/*/SKILL.md.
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

# repo top-level dirs whose paths we treat as real file references
_TOP_DIRS = (
    "engine", "common", "v3_discord", "v3_trader", "shared", "scripts", "docs", "tests", "web", "dashboard",
    "aibrain", ".claude",
)
# a path token = <top-dir>/<rest>. The regex always STARTS at a top-dir, so the leading char is part
# of the path (e.g. the dot of ``.claude``) — only TRAILING markup is stripped, never leading.
_PATH_RE = re.compile(
    r"(?:" + "|".join(re.escape(d) for d in _TOP_DIRS) + r")/[\w./*{}§:,\-]+"
)
# trailing chars that are punctuation/markup, never part of a real path (rstrip-only). CJK fullwidth
# brackets/middot are intentional — prompts are Korean and wrap paths in them.
_TRAILING = "`).,;:'\"」』）·"  # noqa: RUF001  (ambiguous fullwidth chars are deliberate)
# only audit tokens that end in a real file extension — this targets the drift risk (renamed/moved
# FILES, e.g. the crypto BLOG_TEMPLATE_GUIDE bug) while skipping dir refs, prose dependency-diagram
# enumerations (``v3_discord/v3_trader/shared``), ellipsis patterns (``v3_trader/.../indicator``),
# and example-filename placeholders (``shared/verdict_reports/KR_...``) — near-zero false positives.
_EXTS = (".md", ".py", ".js", ".json", ".jsonl", ".yaml", ".yml", ".toml", ".txt", ".plist", ".sh")


def _normalize(token: str) -> str | None:
    """Return a concrete FILE path, or None if the token is a pattern/dir/placeholder to skip."""
    tok = re.split(r"[:§]", token, maxsplit=1)[0].rstrip(_TRAILING)  # drop :NNN/§ tail + trailing markup
    if not tok or any(c in tok for c in "{}*") or "..." in tok:      # brace/glob/ellipsis = pattern
        return None
    if not tok.endswith(_EXTS):                                      # concrete file refs only
        return None
    return tok


_SCAN_GLOBS = (".claude/agents/*.md", ".claude/commands/*.md", ".claude/rules/*.md",
               ".claude/skills/*/SKILL.md")


def referenced_paths(repo_root: Path) -> list[tuple[str, str]]:
    """Every concrete ``(source_file, file_path)`` reference found in the scanned prompt files (deduped,
    whether the target exists or not). Exposed so a test can assert non-vacuity (a broken regex that
    finds nothing would otherwise make ``audit`` trivially pass)."""
    refs: list[tuple[str, str]] = []
    seen: set[tuple[str, str]] = set()
    for pat in _SCAN_GLOBS:
        for f in sorted(repo_root.glob(pat)):
            rel = str(f.relative_to(repo_root))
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
    """Return ``(source_file, missing_path)`` for every concrete referenced path that does not exist."""
    return [(src, p) for src, p in referenced_paths(repo_root) if not (repo_root / p).exists()]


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
