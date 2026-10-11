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

    assert "stockbot/" in guard._CODE_SCOPE
    assert "scripts/" in guard._CODE_SCOPE


def test_live_guard_does_not_treat_deleted_engine_as_current_scope() -> None:
    guard = _load_live_guard()

    assert "engine/" not in guard._CODE_SCOPE


def _load_venv_guard():
    path = ROOT / ".claude" / "hooks" / "guard_repo_venv.py"
    spec = importlib.util.spec_from_file_location("guard_repo_venv", path)
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def test_venv_guard_blocks_repo_interpreters() -> None:
    # 정민님 2026-10-11 (AGENTS §5): a repo-venv interpreter is counted by the runner's cutover guard as
    # the legacy trading daemon, so sessions run C:\stock\venv-dev instead.
    guard = _load_venv_guard()
    for cmd in (
        ".venv/Scripts/python.exe -m pytest tests/unit -q",
        "cd C:/x && C:/Users/ddolm/orca/stockbot-v3/.venv/Scripts/python.exe scripts/run.py",
        r"& .\.venv\Scripts\python.exe -m ruff check stockbot/",
        r'"C:\Users\ddolm\orca\stockbot-v3\.venv\Scripts\pytest.exe" -q',
        "PYTHONPATH=python .venv/Scripts/python -c 'print(1)'",
        "/c/Users/ddolm/orca/stockbot-v3/.venv/Scripts/python.exe -V",
        "uv run pytest -q",
    ):
        assert guard.violation(cmd), cmd


def _load_kill_release_guard():
    path = ROOT / ".claude" / "hooks" / "guard_kill_release.py"
    spec = importlib.util.spec_from_file_location("guard_kill_release", path)
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def test_kill_release_guard_blocks_release_and_resume() -> None:
    # AGENTS §2: releasing a kill is 정민님's call; an agent session must not run it non-interactively.
    guard = _load_kill_release_guard()
    for cmd in (
        r"C:\stock\bin\stockctl.exe release --account KR-PAPER-1 --expected-revision 7 --confirm",
        "stockctl resume --account KR-SHADOW-1 --expected-revision 3 --confirm",
        r"& 'C:\stock\bin\stockctl.exe' release --account KR-PAPER-1",
        "cd C:/stock && ./bin/stockctl.exe --namespace stockbot-shadow release --account KR-SHADOW-1",
    ):
        assert guard.violation(cmd), cmd


def test_kill_release_guard_passes_kill_pause_and_mentions() -> None:
    guard = _load_kill_release_guard()
    for cmd in (
        r"C:\stock\bin\stockctl.exe kill --account KR-PAPER-1 --reason test",
        "stockctl pause --account KR-SHADOW-1",
        "stockctl status",
        'grep -rn "stockctl release" docs/research',
        "git log --oneline -- rust/stock-host/src/bin/stockctl.rs",
    ):
        assert not guard.violation(cmd), cmd


def test_venv_guard_passes_venv_dev_and_mentions() -> None:
    guard = _load_venv_guard()
    for cmd in (
        "C:/stock/venv-dev/Scripts/python.exe -m pytest tests/unit -q",
        r"& C:\stock\venv-desk\Scripts\python.exe scripts\ops\data_jobs\x.py",
        'grep -rn ".venv/Scripts/python" DEVELOPMENT.md',
        "ls .venv/Scripts",
        "git diff -- AGENTS.md",
        r"C:\Users\ddolm\orca\crypto\.venv-win\Scripts\python.exe -V",
        "C:/Users/ddolm/orca/crypto/python/.venv/Scripts/python.exe -V",
    ):
        assert not guard.violation(cmd), cmd
