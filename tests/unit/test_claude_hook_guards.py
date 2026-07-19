"""Project instruction hooks must protect the current source tree, not deleted V3 paths."""

from __future__ import annotations

import importlib.util
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


def _load_live_guard():
    path = ROOT / ".claude" / "hooks" / "guard_live_trading_code.py"
    spec = importlib.util.spec_from_file_location("guard_live_trading_code", path)
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def test_live_guard_scans_current_python_source_roots() -> None:
    guard = _load_live_guard()

    assert "trade/" in guard._CODE_SCOPE
    assert "us_trade/" in guard._CODE_SCOPE
    assert "scripts/" in guard._CODE_SCOPE


def test_live_guard_does_not_treat_deleted_engine_as_current_scope() -> None:
    guard = _load_live_guard()

    assert "engine/" not in guard._CODE_SCOPE
