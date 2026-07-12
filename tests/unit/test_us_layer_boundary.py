"""US layer boundary guard: ``us_trade/`` is an ISOLATED execution layer — it may import the
base kernel (``trade.shared``) and NOTHING else project-internal.

Architecture (``us_flow/plan.md §0``): US 실행 계층은 KR trade 코어 9계층과 상호 import 0,
표면(surface/dashboard)과도 무연결. 추가로 KR **전용** 커널 모듈 2종은 커널이어도 금지한다 —
$ 가격이 KR 원 호가 격자/증권거래세 산식으로 침묵 오염되는 함정(us_flow/shared/research.md
I절 함정 2·3)을 기계 강제로 차단:

  - ``trade.shared.utils.kr_tick``   → ``trade.shared.utils.us_tick`` 를 쓸 것
  - ``trade.shared.quant.cost_model`` → ``trade.shared.quant.us_cost_model`` 를 쓸 것

Static AST scan only — no import side effects (mirrors ``test_layer_boundary.py``).
"""
from __future__ import annotations

import ast
from pathlib import Path

_REPO_ROOT = Path(__file__).resolve().parents[2]
_US_ROOT = _REPO_ROOT / "us_trade"

# Everything project-internal that us_trade must never import. ``trade.shared`` is allowed
# (kernel consumption is the design) — EXCEPT the KR-only modules listed explicitly.
_FORBIDDEN_PREFIXES = (
    "trade.observe",
    "trade.levels",
    "trade.strategy",
    "trade.entry",
    "trade.risk",
    "trade.execute",
    "trade.manage",
    "trade.learn",
    "trade.infra",
    "surface",
    "dashboard",
    # KR-only kernel modules (silent-corruption traps — see module docstring):
    "trade.shared.utils.kr_tick",
    "trade.shared.quant.cost_model",
)


def _imported_modules(py: Path) -> list[str]:
    """Fully-qualified absolute names imported by ``py`` (``import x`` + ``from x import y``).

    ``from x import y`` 는 ``x`` 와 ``x.y`` 둘 다 수집한다 — ``from trade.shared.utils import
    kr_tick`` 처럼 부모-모듈 경유 import 가 금지 leaf 를 우회하는 AST 홀 폐쇄(검수 2026-07-12).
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


def test_us_trade_imports_kernel_only():
    offenders = {}
    for py in _US_ROOT.rglob("*.py"):
        hits = [m for m in _imported_modules(py)
                if any(m == p or m.startswith(p + ".") for p in _FORBIDDEN_PREFIXES)]
        if hits:
            offenders[str(py.relative_to(_REPO_ROOT))] = hits
    assert not offenders, (
        f"us_trade may import trade.shared kernel only — KR core/surface/KR-only modules are "
        f"forbidden: {offenders}"
    )


def test_us_boundary_scan_not_vacuous():
    # Guard against a silent no-op: a wrong root would make rglob empty → the scan would
    # trivially pass. Pin that us_trade actually contains sources to inspect.
    assert _US_ROOT.is_dir() and any(_US_ROOT.rglob("*.py")), "no us_trade/*.py found"
