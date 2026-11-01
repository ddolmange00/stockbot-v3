"""`scripts/ops/bin/kr-morning-chain.cmd` — the KR morning chain (owner + lead 2026-10-06, STRATEGY §12).

Runs the real batch file with stub commands (``KR_CHAIN_TEST_BIN``) that log their arguments and return a chosen exit
code, and a scratch log (``KR_CHAIN_TEST_LOG``). Pinned:

* D1 exit 5 (S not yet published) or 1/2/3 (failed) → no dependent runs, the chain exits with the D1 code
* D1 exit 0 or 4 → the dependents run in order with their arguments, each exit logged, then the universe
  stage (C1-4)
* a failing dependent does not stop the others; the chain exits with the first failing dependent's code
* the universe stage's refusal is a chain failure; its memory skip (exit 7) is logged, not one
"""

from __future__ import annotations

import os
import subprocess
import sys
from pathlib import Path

import pytest

pytestmark = pytest.mark.skipif(sys.platform != "win32", reason="Windows batch file")

CHAIN = Path(__file__).resolve().parents[2] / "scripts" / "ops" / "bin" / "kr-morning-chain.cmd"
STUBS = (
    "ingest-daily.cmd",
    "data-job.cmd",
    "analysis-universe.cmd",
    "py-module.cmd",
    "universe-stage.cmd",
)


def stub_bin(tmp: Path, codes: dict[str, int]) -> Path:
    """Each stub appends `<name> <args>` to calls.txt and exits with codes[<name> <first arg>] (default 0)."""
    bin_dir = tmp / "bin"
    bin_dir.mkdir()
    for name in STUBS:
        lines = ["@echo off", f'>> "{tmp / "calls.txt"}" echo {name} %*']
        for key, code in codes.items():
            stub, first = key.split(" ", 1)
            if stub == name:
                lines.append(f'if "%1"=="{first}" exit /b {code}')
        lines.append("exit /b 0")
        (bin_dir / name).write_text("\r\n".join(lines) + "\r\n", encoding="ascii")
    return bin_dir


def run(tmp: Path, codes: dict[str, int]) -> tuple[int, list[str], str]:
    env = {**os.environ, "KR_CHAIN_TEST_BIN": str(stub_bin(tmp, codes)),
           "KR_CHAIN_TEST_LOG": str(tmp / "chain.log")}  # fmt: skip
    done = subprocess.run(["cmd", "/c", str(CHAIN)], env=env, capture_output=True, timeout=60)
    calls = (
        (tmp / "calls.txt").read_text(encoding="ascii").splitlines()
        if (tmp / "calls.txt").exists()
        else []
    )
    log = (tmp / "chain.log").read_text(encoding="utf-8", errors="replace")
    return done.returncode, [c.strip() for c in calls], log


DEPENDENTS = [
    # Before setup_facts, which reads it (owner decision 2026-10-12: the kernels' regular volume).
    "py-module.cmd scripts.ops.kr_regular_session_values --lake-root data\\lake\\canonical"
    " --state-dir data\\state",
    "data-job.cmd setup_facts --market KR",
    "data-job.cmd screen_inputs --market KR",
    "data-job.cmd market_context --phase krx",
    "data-job.cmd options_chain --mode daily",
    "analysis-universe.cmd KR",
    # The survivors' stock-grade records on S's board, before the 08:30 order pass (owner 2026-10-28).
    "data-job.cmd grade_inputs --market KR --runtime-state C:/stock/state --env-file env\\trade.env",
    "data-job.cmd core_screen --market KR --env-file env\\trade.env",
    "py-module.cmd scripts.ops.backfill_kr_values --lake-root data\\lake\\canonical --state-dir data\\state",
    # C1-4: the morning universe refresh, staged (universe-stage.ps1).
    "universe-stage.cmd -Caller kr-morning-chain",
]


def test_a_published_session_runs_every_dependent_in_order(tmp_path: Path) -> None:
    code, calls, log = run(tmp_path, {})
    assert code == 0
    assert calls == ["ingest-daily.cmd KR", *DEPENDENTS]
    assert (
        "1 ingest-daily KR exit 0" in log
        and "7 kr daily_values exit 0" in log
        and "8 universe stage exit 0" in log
        and "done exit 0" in log
    )


@pytest.mark.parametrize("d1", [5, 2, 3, 1])
def test_an_unpublished_or_failed_d1_runs_no_dependent(tmp_path: Path, d1: int) -> None:
    code, calls, log = run(tmp_path, {"ingest-daily.cmd KR": d1})
    assert code == d1
    assert calls == ["ingest-daily.cmd KR"]
    assert ("not yet published" in log) == (d1 == 5)


def test_a_partial_d1_goes_on_and_keeps_its_code(tmp_path: Path) -> None:
    code, calls, _ = run(tmp_path, {"ingest-daily.cmd KR": 4})
    assert code == 4 and calls == ["ingest-daily.cmd KR", *DEPENDENTS]


def test_a_failing_dependent_does_not_stop_the_rest_and_the_first_failure_is_the_exit(
    tmp_path: Path,
) -> None:
    code, calls, log = run(
        tmp_path, {"data-job.cmd screen_inputs": 3, "data-job.cmd core_screen": 1}
    )
    assert calls == ["ingest-daily.cmd KR", *DEPENDENTS]
    assert code == 3
    assert "3 screen_inputs KR exit 3" in log and "6 core_screen KR exit 1" in log


@pytest.mark.parametrize(("stage", "chain"), [(3, 3), (4, 4), (6, 6), (7, 0)])
def test_a_refused_stage_fails_the_chain_and_a_memory_skip_does_not(
    tmp_path: Path, stage: int, chain: int
) -> None:
    code, calls, log = run(tmp_path, {"universe-stage.cmd -Caller": stage})
    assert calls == ["ingest-daily.cmd KR", *DEPENDENTS]
    assert code == chain
    assert f"8 universe stage exit {stage}" in log
    assert ("skipped for memory" in log) == (stage == 7)

def test_a_clean_run_marks_the_day_and_a_retry_redoes_nothing(tmp_path: Path) -> None:
    code, calls, _ = run(tmp_path, {})
    assert code == 0 and calls == ["ingest-daily.cmd KR", *DEPENDENTS]
    assert (tmp_path / "chain.log.done").exists()
    env = {**os.environ, "KR_CHAIN_TEST_BIN": str(tmp_path / "bin"),
           "KR_CHAIN_TEST_LOG": str(tmp_path / "chain.log")}  # fmt: skip
    again = subprocess.run(["cmd", "/c", str(CHAIN)], env=env, capture_output=True, timeout=60)
    assert again.returncode == 0
    calls_after = (tmp_path / "calls.txt").read_text(encoding="ascii").splitlines()
    assert len(calls_after) == len(calls), "the retry ran nothing"
    assert "already done today" in (tmp_path / "chain.log").read_text(encoding="utf-8", errors="replace")


@pytest.mark.parametrize("codes", [{"ingest-daily.cmd KR": 4}, {"data-job.cmd screen_inputs": 3}, {"ingest-daily.cmd KR": 5}])
def test_a_partial_or_failed_run_leaves_no_mark(tmp_path: Path, codes: dict[str, int]) -> None:
    run(tmp_path, codes)
    assert not (tmp_path / "chain.log.done").exists()
