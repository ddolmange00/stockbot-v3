"""Layer boundary guard: ``trade/shared`` is the BASE layer — it must never import a CORE-layer
package.

The architecture (``.claude/rules/architecture.md`` 의존성 방향) is single-directional:

    trade/shared  (base — zero project-internal upper-layer deps; third-party like httpx is fine)
        ↑
    stockbot/{market_data,structure,strategies,scenario,entry,risk,execution,position,learning,app}  (core)

A ``trade.shared.*`` module that imports any core package would invert the arrow and create a
latent import cycle (the exact failure this guard was born from: strategy_catalog / daily_bar /
market_session were pure-vocabulary modules mis-housed in core layers, so contracts imported UP into
strategy/observe — 6 reverse-dependency violations, 2026-07-12). Moving them into ``trade/shared``
resolved the arrow; this static AST scan pins it so it cannot silently regress.

Static scan only — no import side effects (mirrors ``test_process_boundary.py``).
"""
from __future__ import annotations

import ast
from pathlib import Path

_REPO_ROOT = Path(__file__).resolve().parents[2]
_SHARED_ROOT = _REPO_ROOT / "stockbot" / "shared"

# CORE-layer package prefixes the base layer must never import. ``stockbot.shared`` itself is excluded
# (intra-base imports are allowed) — only the upper (core) siblings are forbidden.
_CORE_PREFIXES = (
    "stockbot.app.scan",
    "stockbot.structure",
    "stockbot.strategies",
    "stockbot.entry",
    "stockbot.risk",
    "stockbot.execution",
    "stockbot.position",
    "stockbot.learning",
    "stockbot.app",
)


def _imported_modules(py: Path) -> list[str]:
    """Fully-qualified absolute module names imported by ``py`` (``import x`` + ``from x import``)."""
    tree = ast.parse(py.read_text(encoding="utf-8"), filename=str(py))
    mods: list[str] = []
    for node in ast.walk(tree):
        if isinstance(node, ast.Import):
            mods += [a.name for a in node.names]
        elif isinstance(node, ast.ImportFrom) and node.level == 0 and node.module:
            mods.append(node.module)
    return mods


def test_shared_never_imports_core():
    offenders = {}
    for py in _SHARED_ROOT.rglob("*.py"):
        hits = [m for m in _imported_modules(py)
                if any(m == p or m.startswith(p + ".") for p in _CORE_PREFIXES)]
        if hits:
            offenders[str(py.relative_to(_REPO_ROOT))] = hits
    assert not offenders, (
        f"stockbot/shared is the BASE layer — it must not import CORE packages "
        f"({', '.join(_CORE_PREFIXES)}): {offenders}"
    )


def test_boundary_scan_not_vacuous():
    # Guard against a silent no-op: a wrong root would make rglob empty → the scan would trivially
    # pass. Pin that the base layer actually contains sources to inspect.
    assert _SHARED_ROOT.is_dir() and any(_SHARED_ROOT.rglob("*.py")), "no stockbot/shared/*.py found"
