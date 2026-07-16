"""Architecture boundary guards (S6): the trade CORE must stay decoupled from the discord SURFACE,
and the keyless discord surface must hold NO order capability.

Two one-way invariants, two static AST guards:
  - CORE ↛ discord surface → ``test_trade_core_never_imports_discord_surface``. The discord bot runs
    as a SEPARATE keyless process (``surface.discord.main``); the trade daemon must never import it so
    it can run headless. (``surface.telegram`` is an in-process alert SINK the core DOES use — telegram
    is not a separate process, so it is deliberately NOT part of this boundary.)
  - discord surface ↛ order path → ``test_discord_surface_holds_no_order_capability``. The keyless
    surface (no KIS key — SurfaceEnvGuard) must never import the execution/risk modules
    (``trade.execute`` / ``trade.risk``, incl. ``trade.risk.kill_switch``): it reads shared
    contracts/measurement and drops request markers, but it structurally cannot place, size, or gate
    an order.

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


def test_boundary_scans_are_not_vacuous():
    # guard against a silent no-op: a wrong root would make rglob empty → the boundary tests would
    # trivially pass. Pin that both roots actually contain sources to inspect.
    assert _TRADE_CORE_ROOT.is_dir() and any(_TRADE_CORE_ROOT.rglob("*.py")), "no trade/*.py found"
    assert _DISCORD_SURFACE_ROOT.is_dir() and any(_DISCORD_SURFACE_ROOT.rglob("*.py")), (
        "no surface/discord/*.py found"
    )
