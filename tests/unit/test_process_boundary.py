"""Architecture boundary guard: v3_trader MUST NOT import v3_discord.

architecture.md: "v3_trader는 v3_discord 모듈을 import하지 않는다" — the only cross-process channel is
shared/candidates (a file). This is also the W3 "trader ↛ thesis" guard: the watchlist thesis store
lives under v3_discord/scanner (thesis_store.py / thesis_tracker.py), so a static proof that v3_trader
imports no v3_discord module covers thesis specifically AND the one-way dependency generally.

Static AST scan — no import side effects, catches both `import v3_discord...` and `from v3_discord...`.
"""
from __future__ import annotations

import ast
from pathlib import Path

_REPO_ROOT = Path(__file__).resolve().parents[2]
_TRADER_ROOT = _REPO_ROOT / "v3_trader"


def _v3_discord_imports(py: Path) -> list[str]:
    tree = ast.parse(py.read_text(encoding="utf-8"), filename=str(py))
    hits: list[str] = []
    for node in ast.walk(tree):
        if isinstance(node, ast.Import):
            hits += [a.name for a in node.names
                     if a.name == "v3_discord" or a.name.startswith("v3_discord.")]
        elif isinstance(node, ast.ImportFrom):
            mod = node.module or ""
            if mod == "v3_discord" or mod.startswith("v3_discord."):
                hits.append(mod)
    return hits


def test_v3_trader_never_imports_v3_discord():
    offenders = {}
    for py in _TRADER_ROOT.rglob("*.py"):
        hits = _v3_discord_imports(py)
        if hits:
            offenders[str(py.relative_to(_REPO_ROOT))] = hits
    assert not offenders, (
        f"v3_trader must not import v3_discord (incl. thesis_store/thesis_tracker): {offenders}"
    )


def test_scan_covers_real_trader_sources():
    # guard against a silent no-op: a wrong path would make rglob empty → the boundary test would
    # trivially pass. Pin that the scan actually inspected the trader package.
    assert _TRADER_ROOT.is_dir()
    assert any(_TRADER_ROOT.rglob("*.py")), "no v3_trader/*.py found — boundary scan would be vacuous"
