"""Fail-closed S8-H boundary. No credentials, broker access or state writes.

``STOCKBOT_TRADING_AUTHORITY=rust`` selects Rust. Selection is sticky for the process.
The durable selection lives in exactly ONE place: the state root that
:func:`stockbot.shared.paths.resolve_state_dir` defines (``DATA_STATE_DIR``, default
``<repo>/data/state``). The Rust host writes its marker there — ``stock-runtime.exe
--authority-root`` — so a Rust service with a different ``state-directory`` cannot leave
this fence open. The absent selector preserves pre-cutover parity fixtures only; it
cannot undo a durable cutover. Providers, ETL and pure research helpers stay importable.
"""
from __future__ import annotations

import importlib.abc
import os
import sys
import time
from collections.abc import Mapping
from dataclasses import dataclass
from pathlib import Path

from stockbot.shared import paths

AUTHORITY_ENV = "STOCKBOT_TRADING_AUTHORITY"
STATE_ROOT_ENV = "DATA_STATE_DIR"
RUST_MARKER = "rust-authority.v1"

# The single repository anchor. A relative ``DATA_STATE_DIR`` is resolved against it, so
# the fence cannot be dodged by launching the legacy process from another directory.
_REPO_ROOT = Path(__file__).resolve().parents[2]
_MODES = frozenset({"rust", "python-legacy"})
_AUTHORITY_ARTIFACTS = (RUST_MARKER, "runtime.sqlite", "execution.sqlite")
_RETIRED = "Python trading authority retired; use Rust runtime.sqlite and stock-execd"
# The hot order/manage loops call the boundary on every record. One filesystem probe per
# second is enough to notice a cutover while a tick stays free of repeated lstat calls;
# a positive observation latches permanently and is never re-probed.
_PROBE_TTL_SEC = 1.0

# Executable authority whose *import* is refused after cutover: process entry points,
# trading loops and broker order clients. Nothing read-only lives in these modules, so
# no surface, measurement or research path loses an import by their retirement. Most of
# them are deleted from the tree (STR-25 S1); the names stay so a revived file is refused.
RETIRED_MODULES = frozenset({
    "stockbot.app.runner",
    "stockbot.app.runtime.main",
    "stockbot.app.runtime.live_boot",
    "stockbot.app.runtime.order_loop",
    "stockbot.app.runtime.observe_loop",
    "stockbot.app.runtime.runtime_watchdog",
    "stockbot.app.runtime.supervisor",
    "stockbot.app.runtime.control_requests",
    "stockbot.app.us_order_runner",
    "stockbot.app.us_shadow_runner",
    "stockbot.app.runtime.shadow_approval",
    "stockbot.app.us_shadow_approval",
    "stockbot.app.scan.scan_runner",
    "stockbot.app.scan.scan_orchestration",
    "stockbot.app.scan.live_providers",
    "stockbot.execution.brokers.broker_order_client",
    "stockbot.execution.brokers.broker_order_view",
    "stockbot.execution.brokers.kis_holding_view",
    "stockbot.execution.brokers.kis_order_client",
    "stockbot.execution.us_kis_order_client",
    "stockbot.execution.brokers.shadow_broker",
    "stockbot.execution.order_sidecar",
    "stockbot.execution.order_reconciler",
    "stockbot.execution.order_state_machine",
    "stockbot.execution.position_ownership",
    "stockbot.execution.us_fill_reconcile",
    "stockbot.execution.us_order_churn",
    "stockbot.execution.us_order_query",
    "stockbot.execution.us_order_state",
    "stockbot.execution.us_shadow_book",
    "stockbot.portfolio.core_rebalance",
    "stockbot.portfolio.us_core_rebalance",
})

# Modules that carry both read-only accessors (dashboard export, measurement, research)
# and write/decision boundaries. They stay importable; every writing or deciding function
# in them calls :func:`require_legacy_authority` (or the protective variant) itself, which
# ``tests/unit/test_legacy_retirement.py`` proves by AST scan. Listed so the two halves of
# the boundary are one inventory, not a convention.
FENCED_MODULES = frozenset({
    "stockbot.app.runtime.shadow_lifecycle",
    "stockbot.position.position_manager",
    "stockbot.position.position_store",
    "stockbot.risk.risk_engine",
    "stockbot.risk.kill_switch",
    "stockbot.risk.trading_arm",
    "stockbot.portfolio.us_cash_ledger",
    "stockbot.scenario.scenario_queue",
    "stockbot.scenario.scenario_intake",
    "stockbot.scenario.thesis_store",
})

_rust_selected = False
_probe_at_mono: float | None = None


class LegacyAuthorityRetired(RuntimeError):
    """Legacy execution was refused before side effects. Never retry in Python."""


class AuthorityProbeError(RuntimeError):
    """The authority marker could not be read: cutover is neither proven nor disproven.

    Distinct from :class:`LegacyAuthorityRetired` so a caller cannot read "retired" out of
    an unreadable directory, and an operator cannot read "filesystem broken" out of a real
    cutover. Both outcomes refuse the action.
    """


def authority_root(settings: Mapping[str, str] | None = None) -> Path:
    """The ONE durable authority location — no env list, no cwd-relative default.

    Resolution order: the explicitly loaded settings, then the process environment, then
    :data:`stockbot.shared.paths.DATA_STATE_DIR`. A relative value is anchored at the
    repository root; the previous cwd-relative fallback let two processes in different
    working directories disagree about which root carries the cutover.
    """
    declared = None
    for source in (settings or {}, os.environ):
        value = source.get(STATE_ROOT_ENV)
        if value:
            declared = value
            break
    root = Path(declared) if declared else Path(paths.DATA_STATE_DIR)
    return root if root.is_absolute() else _REPO_ROOT / root


def _artifact_present(root: Path) -> bool:
    """True when the authority root already carries a Rust artifact. Never repairs one."""
    for name in _AUTHORITY_ARTIFACTS:
        try:
            (root / name).lstat()
        except FileNotFoundError:
            continue
        except OSError:
            raise AuthorityProbeError("authority state cannot be verified") from None
        return True
    return False


def rust_selected(settings: Mapping[str, str] | None = None) -> bool:
    """Only inspect authority/path declarations, never load an env/secret file.

    Settings may be the existing duck-typed Settings object. A ``rust`` selection or an
    observed artifact latches for the process: changing env/cwd later cannot revive an
    imported legacy client. Unknown mode tokens fail closed without echoing values, and an
    unreadable root raises :class:`AuthorityProbeError` instead of claiming retirement.
    """
    global _rust_selected, _probe_at_mono
    if _rust_selected:
        return True
    for source in (settings or {}, os.environ):
        mode = source.get(AUTHORITY_ENV)
        if mode is not None:
            if mode not in _MODES:
                raise LegacyAuthorityRetired("invalid trading authority selector")
            if mode == "rust":
                _rust_selected = True
                return True
    now = time.monotonic()
    if _probe_at_mono is not None and now - _probe_at_mono < _PROBE_TTL_SEC:
        return False
    if _artifact_present(authority_root(settings)):
        _rust_selected = True
        return True
    _probe_at_mono = now
    return False


def require_legacy_authority(settings: Mapping[str, str] | None = None) -> None:
    """Order/decision boundary: call at boot AND at every such boundary, cached objects too.

    A probe failure refuses here rather than retrying — a new order is never worth a
    second attempt at an unverifiable authority.
    """
    if rust_selected(settings):
        raise LegacyAuthorityRetired(_RETIRED)


def require_legacy_authority_for_protective_write(
    settings: Mapping[str, str] | None = None,
) -> None:
    """Protective-exit / durable-persist boundary: probe once more, then refuse.

    Abandoning a protective SELL, a cancel or a position persist on a single transient
    filesystem error would leave real holdings unmanaged, so the probe is retried once.
    A second failure still refuses: an unverified authority never writes.
    """
    try:
        selected = rust_selected(settings)
    except AuthorityProbeError:
        selected = rust_selected(settings)
    if selected:
        raise LegacyAuthorityRetired(_RETIRED)


class _RetiredImportGuard(importlib.abc.MetaPathFinder):
    def find_spec(self, fullname: str, path=None, target=None):
        if fullname in RETIRED_MODULES:
            require_legacy_authority()
        return None


def install_import_guard() -> None:
    """Installed by stockbot itself; process launches cannot forget the guard."""
    if not any(isinstance(finder, _RetiredImportGuard) for finder in sys.meta_path):
        sys.meta_path.insert(0, _RetiredImportGuard())


@dataclass(frozen=True)
class LegacyKillSnapshot:
    """Archive/display compatibility only. Never a Rust kill decision."""

    active: bool
    legacy_only: bool = True
    runtime_authority: bool = False


def read_legacy_kill(path: Path, *, now=None) -> LegacyKillSnapshot:
    """Explicit legacy reader; does not load or mutate the Rust state/kill."""
    from stockbot.shared.contracts.operator_control import kill_active_from_state
    from stockbot.shared.utils.atomic_json import JsonStateRead, read_json_state

    raw = read_json_state(path)
    return LegacyKillSnapshot(kill_active_from_state(
        raw, file_exists=raw is not JsonStateRead.MISSING, now=now,
    ))


def read_legacy_pause(path: Path) -> LegacyKillSnapshot:
    """Display-only mirror of ``kill_switch.read_pause_active`` without the authority gate.

    Same fail-safe reading (missing = not paused; unreadable/damaged = paused) so a
    dashboard shows the legacy control as the legacy runner saw it, never as a Rust fact.
    """
    from stockbot.shared.utils.atomic_json import JsonStateRead, read_json_state

    state = read_json_state(path)
    if state is JsonStateRead.MISSING:
        return LegacyKillSnapshot(False)
    if state is JsonStateRead.UNREADABLE or not isinstance(state, dict):
        return LegacyKillSnapshot(True)
    active = state.get("active")
    return LegacyKillSnapshot(active if isinstance(active, bool) else True)
