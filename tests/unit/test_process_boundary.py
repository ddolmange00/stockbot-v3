"""Architecture boundary guards: v3_trader must not couple to v3_discord — neither by IMPORT nor by a
file-path READ of the scanner-private thesis store.

architecture.md: "v3_trader는 v3_discord 모듈을 import하지 않는다" — the only cross-process channel is
shared/candidates (a file). Two distinct leak vectors, two distinct guards:
  - IMPORT vector → ``test_v3_trader_never_imports_v3_discord`` (AST scan). Since thesis_store.py /
    thesis_tracker.py live under v3_discord/scanner, this also catches any trader `import` of thesis.
  - PATH-READ vector → ``test_v3_trader_never_references_thesis_store`` (text scan). A trader could read
    the thesis JSON by path with NO v3_discord import (it already reads shared/candidates by path), so
    the import scan ALONE does NOT prove "never reads the store" — this string scan pins the W3
    trader↛thesis READ invariant directly.

Static scans — no import side effects.
"""
from __future__ import annotations

import ast
from pathlib import Path

_REPO_ROOT = Path(__file__).resolve().parents[2]
_TRADER_ROOT = _REPO_ROOT / "v3_trader"

# scanner-private thesis store identifiers (thesis_store._THESIS_FILENAME, scan_runner SHARED_THESIS_DIR
# default + env key, the store class/modules) — a trader reference to ANY of these breaches invariant 4.
_THESIS_STORE_TOKENS = (
    "thesis_by_symbol",
    "watchlist_thesis",
    "SHARED_THESIS_DIR",
    "WatchlistStore",
    "thesis_store",
    "thesis_tracker",
)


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


def test_v3_trader_never_references_thesis_store():
    # PATH-READ vector: a trader reading shared/watchlist_thesis/thesis_by_symbol.json by path needs no
    # v3_discord import, so the import scan would miss it. Pin that no trader source names the store.
    offenders = {}
    for py in _TRADER_ROOT.rglob("*.py"):
        text = py.read_text(encoding="utf-8")
        hits = [tok for tok in _THESIS_STORE_TOKENS if tok in text]
        if hits:
            offenders[str(py.relative_to(_REPO_ROOT))] = hits
    assert not offenders, (
        f"v3_trader must not read the scanner-private thesis store by path/name (invariant 4): {offenders}"
    )


def test_scan_covers_real_trader_sources():
    # guard against a silent no-op: a wrong path would make rglob empty → the boundary tests would
    # trivially pass. Pin that the scan actually inspected the trader package.
    assert _TRADER_ROOT.is_dir()
    assert any(_TRADER_ROOT.rglob("*.py")), "no v3_trader/*.py found — boundary scan would be vacuous"
