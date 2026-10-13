"""`scripts/ops/data_jobs/mover_capture.py` — the §16 B job only runs `stock-analysis capture` (no numbers
of its own): the last N settled sessions, `--mode commit`, every runtime state directory; no binary = a
source failure, never a made-up result; the worst exit of the sessions is the job's."""
from __future__ import annotations

import importlib.util
import sys
import types
from datetime import UTC, datetime
from pathlib import Path

_REPO = Path(__file__).resolve().parents[2]
_JOBS = _REPO / "scripts" / "ops" / "data_jobs"


def _load():
    if str(_JOBS) not in sys.path:
        sys.path.insert(0, str(_JOBS))
    spec = importlib.util.spec_from_file_location("refdata_job_mover_capture", _JOBS / "mover_capture.py")
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    return module


job = _load()


def test_the_last_settled_sessions_are_captured_with_every_state_directory(tmp_path):
    binary = tmp_path / "stock-analysis.exe"
    binary.write_bytes(b"")
    calls: list[list[str]] = []

    def runner(command, **_):
        calls.append(command)
        return types.SimpleNamespace(returncode=0, stdout="[stock-analysis] capture KR ok\n", stderr="")

    # 2026-10-14 13:00 KST: 10-13 settled (closed 15:30 + 3 h), 10-14 not yet.
    now = datetime(2026, 10, 14, 4, 0, tzinfo=UTC)
    code = job.main(
        ["--market", "KR", "--data-root", str(tmp_path), "--sessions", "2", "--compute-bin", str(binary),
         "--runtime-state", "C:/a", "--runtime-state", "C:/b"],
        now=now, runner=runner,
    )
    assert code == 0
    assert [c[c.index("--as-of") + 1] for c in calls] == ["2026-10-12", "2026-10-13"]
    for command in calls:
        assert command[1] == "capture" and command[command.index("--mode") + 1] == "commit"
        assert [command[i + 1] for i, part in enumerate(command) if part == "--runtime-state"] == ["C:/a", "C:/b"]


def test_no_binary_is_a_source_failure_and_the_worst_exit_wins(tmp_path):
    now = datetime(2026, 10, 14, 4, 0, tzinfo=UTC)
    assert job.main(
        ["--market", "KR", "--data-root", str(tmp_path), "--compute-bin", str(tmp_path / "absent.exe")], now=now
    ) == 2
    binary = tmp_path / "stock-analysis.exe"
    binary.write_bytes(b"")
    codes = iter([0, 3])

    def runner(command, **_):
        return types.SimpleNamespace(returncode=next(codes), stdout="", stderr="")

    assert job.main(
        ["--market", "KR", "--data-root", str(tmp_path), "--sessions", "2", "--compute-bin", str(binary)],
        now=now, runner=runner,
    ) == 4, "a lake commit failure (3) maps to EXIT_WRITE"
