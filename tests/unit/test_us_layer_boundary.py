"""US market boundary guard: US-specific code (``stockbot/markets/us/**`` and every ``us_*.py`` module in the
shared pipeline stages) may consume the market-neutral stages and the base kernel, but it must never
import KR-only code or the operator surfaces.

Design (``ARCHITECTURE.md`` §4 · ``PLAN.md`` S2-B): KR and US share the same pipeline stages
(scan → candidate → scenario → entry → position) while market-specific data, cost, calendar, tick and
session live under ``stockbot/markets/kr`` and ``stockbot/markets/us``. This guard forbids exactly the
three prefixes listed in ``_FORBIDDEN_PREFIXES`` below — no more, no less:

  - ``stockbot.markets.kr.kr_tick``   (KR tick grid)
  - ``stockbot.markets.kr.cost_model`` (KR cost model incl. 증권거래세)
  - ``stockbot.surface``              (dashboard/discord/telegram are read projections — never a
                                       dependency of a market pipeline)

Static AST scan only — no import side effects (mirrors ``test_layer_boundary.py``).
"""
from __future__ import annotations

import ast
from pathlib import Path

_REPO_ROOT = Path(__file__).resolve().parents[2]
_STOCKBOT = _REPO_ROOT / "stockbot"
_US_MARKET_ROOT = _STOCKBOT / "markets" / "us"

_FORBIDDEN_PREFIXES = (
    # KR-only kernel modules (silent-corruption traps): tick grid and cost model
    "stockbot.markets.kr.kr_tick",
    "stockbot.markets.kr.cost_model",
    # operator surfaces are read projections, never a pipeline dependency
    "stockbot.surface",
)


def _us_sources() -> list[Path]:
    files = set(_US_MARKET_ROOT.rglob("*.py"))
    files |= {p for p in _STOCKBOT.rglob("us_*.py") if _US_MARKET_ROOT not in p.parents}
    return sorted(files)


def _imported_modules(py: Path) -> list[str]:
    """Fully-qualified absolute names imported by ``py`` (``import x`` + ``from x import y``).

    ``from x import y`` 는 ``x`` 와 ``x.y`` 둘 다 수집한다 — 부모-모듈 경유 import 가 금지 leaf 를
    우회하는 AST 홀 폐쇄.
    """
    tree = ast.parse(py.read_text(encoding="utf-8"), filename=str(py))
    mods: list[str] = []
    for node in ast.walk(tree):
        if isinstance(node, ast.Import):
            mods += [a.name for a in node.names]
        elif isinstance(node, ast.ImportFrom) and node.level == 0 and node.module:
            mods.append(node.module)
            mods += [f"{node.module}.{a.name}" for a in node.names]
    return mods


def test_us_code_never_imports_kr_market_or_surfaces():
    offenders = {}
    for py in _us_sources():
        hits = [m for m in _imported_modules(py)
                if any(m == p or m.startswith(p + ".") for p in _FORBIDDEN_PREFIXES)]
        if hits:
            offenders[str(py.relative_to(_REPO_ROOT))] = hits
    assert not offenders, (
        f"US code may not import KR-only market code or operator surfaces: {offenders}"
    )


def test_us_boundary_scan_not_vacuous():
    # Guard against a silent no-op: a wrong root would make the scan trivially pass.
    files = _us_sources()
    assert _US_MARKET_ROOT.is_dir() and len(files) >= 30, f"only {len(files)} US sources found"
