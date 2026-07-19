"""Architecture boundary guards (S6): the trade CORE must stay decoupled from the discord SURFACE,
and the keyless discord surface must hold NO order capability.

Four one-way invariants, static AST guards:
  - CORE ↛ discord surface → ``test_trade_core_never_imports_discord_surface``. The discord bot runs
    as a SEPARATE keyless process (``surface.discord.main``); the trade daemon must never import it so
    it can run headless. (``surface.telegram`` is an in-process alert SINK the core DOES use — telegram
    is not a separate process, so core→telegram is deliberately NOT part of this boundary.)
  - discord surface ↛ order path → ``test_discord_surface_holds_no_order_capability``. The keyless
    surface (no KIS key — SurfaceEnvGuard) must never import the execution/risk modules
    (``trade.execute`` / ``trade.risk``, incl. ``trade.risk.kill_switch``): it reads shared
    contracts/measurement and drops request markers, but it structurally cannot place, size, or gate
    an order.
  - dashboard ↛ order path → ``test_dashboard_holds_no_order_capability`` (O-8 2026-07-19 — 감사가
    찾은 가드 사각). read-only 표면은 export 스냅샷 직독 + trade.shared/trade.learn 판독층만 소비.
  - telegram sink ↛ order path (RUNTIME) → ``test_telegram_sink_holds_no_runtime_order_capability``
    (O-8). telegram 은 in-process sink 라 코어가 그것을 import 하지만 역방향(sink 가 order-path 를
    런타임 import)은 금지 — 단 ``if TYPE_CHECKING:`` 블록의 타입 전용 import(순환 회피)는 런타임
    능력이 아니므로 제외하고 스캔한다.

This replaces the pre-S6 v3_trader↛v3_discord + trader↛thesis-store guards: the scanner and trader
are now ONE process (trade core), so those cross-process boundaries no longer exist — the meaningful
boundary is now core ↛ (separate) discord surface. Static scans — no import side effects.
"""
from __future__ import annotations

import ast
from pathlib import Path

_REPO_ROOT = Path(__file__).resolve().parents[2]
_TRADE_CORE_ROOT = _REPO_ROOT / "trade"
_DISCORD_SURFACE_ROOT = _REPO_ROOT / "surface" / "discord"
_DASHBOARD_ROOT = _REPO_ROOT / "dashboard"
_TELEGRAM_SINK_ROOT = _REPO_ROOT / "surface" / "telegram"

# order-path package prefixes the keyless surface must never import (execution + risk, incl.
# ``trade.risk.kill_switch``). A surface import of any of these would breach the no-order-capability floor.
# The runtime loops / runner / scan entry-point + orchestration are included too: they transitively pull
# the whole order graph (and the runner holds the KIS-keyed env), so a surface import of any of them would
# smuggle order/KIS-scan capability past the two direct prefixes (§3-J latent-coupling guard). W5-I2 split
# scan_runner into a thin CLI (scan_runner) + the live/measurement scan assembly (scan_orchestration): the
# KIS-scan capability now lives in scan_orchestration, so it must be forbidden here too (scan_profile_resolver
# is pure enum mapping — no KIS/order capability — so it is deliberately NOT listed).
_ORDER_PATH_PREFIXES = (
    "trade.execute",
    "trade.risk",
    "trade.infra.runtime",
    "trade.infra.runner",
    "trade.infra.scan_runner",
    "trade.infra.scan_orchestration",
)


def _is_type_checking_if(node: ast.AST) -> bool:
    """``if TYPE_CHECKING:`` / ``if typing.TYPE_CHECKING:`` 분기 판별(런타임 미실행 블록)."""
    if not isinstance(node, ast.If):
        return False
    t = node.test
    return (isinstance(t, ast.Name) and t.id == "TYPE_CHECKING") or (
        isinstance(t, ast.Attribute) and t.attr == "TYPE_CHECKING"
    )


def _imported_modules(py: Path, *, runtime_only: bool = False) -> list[str]:
    """Fully-qualified absolute module names imported by ``py`` (``import x`` + ``from x import``).

    ``runtime_only=True`` 는 ``if TYPE_CHECKING:`` 분기의 body 를 스캔에서 제외한다(타입 전용
    import = 런타임 능력 아님 — telegram sink 가드가 사용). else 분기는 런타임 실행이므로 포함.
    """
    tree = ast.parse(py.read_text(encoding="utf-8"), filename=str(py))
    mods: list[str] = []

    def _visit(node: ast.AST) -> None:
        for child in ast.iter_child_nodes(node):
            if runtime_only and _is_type_checking_if(child):
                for orelse in child.orelse:  # else 분기 = 런타임 — 포함
                    _visit(orelse)
                continue
            if isinstance(child, ast.Import):
                mods.extend(a.name for a in child.names)
            elif isinstance(child, ast.ImportFrom) and child.level == 0 and child.module:
                mods.append(child.module)
            _visit(child)

    _visit(tree)
    return mods


def test_trade_core_never_imports_discord_surface():
    offenders = {}
    for py in _TRADE_CORE_ROOT.rglob("*.py"):
        hits = [m for m in _imported_modules(py)
                if m == "surface.discord" or m.startswith("surface.discord.")]
        if hits:
            offenders[str(py.relative_to(_REPO_ROOT))] = hits
    assert not offenders, (
        f"trade core must not import the separate keyless discord surface (headless boundary): {offenders}"
    )


def test_discord_surface_holds_no_order_capability():
    offenders = {}
    for py in _DISCORD_SURFACE_ROOT.rglob("*.py"):
        hits = [m for m in _imported_modules(py)
                if any(m == p or m.startswith(p + ".") for p in _ORDER_PATH_PREFIXES)]
        if hits:
            offenders[str(py.relative_to(_REPO_ROOT))] = hits
    assert not offenders, (
        f"keyless discord surface must not import the order path (trade.execute / trade.risk): {offenders}"
    )


def test_dashboard_holds_no_order_capability():
    """O-8: read-only 대시보드는 order-path 를 절대 import 하지 않는다(export 직독 + shared/learn 만)."""
    offenders = {}
    for py in _DASHBOARD_ROOT.rglob("*.py"):
        hits = [m for m in _imported_modules(py)
                if any(m == p or m.startswith(p + ".") for p in _ORDER_PATH_PREFIXES)]
        if hits:
            offenders[str(py.relative_to(_REPO_ROOT))] = hits
    assert not offenders, (
        f"read-only dashboard must not import the order path: {offenders}"
    )


def test_telegram_sink_holds_no_runtime_order_capability():
    """O-8: in-process sink 의 역방향 런타임 import 금지 — TYPE_CHECKING 타입 전용 import 는 허용."""
    offenders = {}
    for py in _TELEGRAM_SINK_ROOT.rglob("*.py"):
        hits = [m for m in _imported_modules(py, runtime_only=True)
                if any(m == p or m.startswith(p + ".") for p in _ORDER_PATH_PREFIXES)]
        if hits:
            offenders[str(py.relative_to(_REPO_ROOT))] = hits
    assert not offenders, (
        f"telegram sink must not runtime-import the order path (TYPE_CHECKING-only allowed): {offenders}"
    )


def test_type_checking_exclusion_is_not_vacuous():
    """가드 자기 검증: notifier.py 의 TYPE_CHECKING import 가 실재하고(전체 스캔에는 잡힘),
    runtime_only 스캔에서만 제외됨 — 제외 로직이 죽으면(전부 제외/전부 포함) 여기서 red."""
    notifier = _TELEGRAM_SINK_ROOT / "notifier.py"
    full = _imported_modules(notifier)
    runtime = _imported_modules(notifier, runtime_only=True)
    assert any(m.startswith("trade.infra.runtime") for m in full), (
        "expected the known TYPE_CHECKING-only import in notifier.py (fixture drift — update this test)"
    )
    assert not any(m.startswith("trade.infra.runtime") for m in runtime)


def test_boundary_scans_are_not_vacuous():
    # guard against a silent no-op: a wrong root would make rglob empty → the boundary tests would
    # trivially pass. Pin that all roots actually contain sources to inspect.
    assert _TRADE_CORE_ROOT.is_dir() and any(_TRADE_CORE_ROOT.rglob("*.py")), "no trade/*.py found"
    assert _DISCORD_SURFACE_ROOT.is_dir() and any(_DISCORD_SURFACE_ROOT.rglob("*.py")), (
        "no surface/discord/*.py found"
    )
    assert _DASHBOARD_ROOT.is_dir() and any(_DASHBOARD_ROOT.rglob("*.py")), "no dashboard/*.py found"
    assert _TELEGRAM_SINK_ROOT.is_dir() and any(_TELEGRAM_SINK_ROOT.rglob("*.py")), (
        "no surface/telegram/*.py found"
    )
