"""``scripts/ops/data_jobs/finnhub.py`` — the surprise fetch first on its own budget, then the pass (lead 2026-10-29 ①)."""

from __future__ import annotations

import sys
from datetime import UTC, datetime
from pathlib import Path

_JOBS = Path(__file__).resolve().parents[2] / "scripts" / "ops" / "data_jobs"
sys.path.insert(0, str(_JOBS))

import _refdata as rd  # noqa: E402
import finnhub  # noqa: E402

#: 07:00 KST on 2026-10-29 — the registered slot; the window closes at the 08:25 KST session start.
_START = datetime(2026, 10, 28, 22, 0, tzinfo=UTC)
_NS = 1_000_000_000


def _bins(tmp_path: Path) -> list[str]:
    out = []
    for name in ("surface", "filings", "compute"):
        path = tmp_path / f"{name}.exe"
        path.write_bytes(b"")
        out += [f"--{name}-bin", str(path)]
    return out


def _run(tmp_path: Path, *extra: str) -> list[list[str]]:
    seen: list[list[str]] = []

    def step(command: list[str], name: str, log) -> int:
        seen.append(command)
        return 0

    code = finnhub.main(
        ["--env-file", "env", "--data-root", str(tmp_path / "data"), *_bins(tmp_path), *extra],
        clock=lambda: _START,
        step=step,
    )
    assert code == rd.EXIT_OK
    return seen


def _flag(command: list[str], name: str) -> str:
    return command[command.index(name) + 1]


def test_the_surprise_fetch_runs_first_on_its_own_budget_with_the_priority_names(tmp_path: Path) -> None:
    seen = _run(tmp_path, "--runtime-state", "state", "--shadow-config", "config.json")
    scope, earnings, passing, produce = seen
    priority = str(tmp_path / "data" / "state" / "finnhub" / "priority_US.txt")
    assert scope[1] == "interest-symbols" and _flag(scope, "--priority-out") == priority
    assert earnings[1] == "finnhub-earnings" and passing[1] == "finnhub-pass" and produce[1] == "consensus"
    start_ns = int(_START.timestamp()) * _NS
    # Its own budget: 20 minutes from its start and the requests that fit them at the shared pace.
    assert int(_flag(earnings, "--deadline-ns")) == start_ns + finnhub.EARNINGS_BUDGET_S * _NS
    assert _flag(earnings, "--max-calls") == str(finnhub.EARNINGS_MAX_CALLS) == "960"
    assert _flag(earnings, "--priority-file") == priority
    assert "--symbols-file" not in earnings
    # The pass keeps the rest of the window: the 08:25 KST session start less the produce margin.
    session_ns = int(datetime(2026, 10, 28, 23, 25, tzinfo=UTC).timestamp()) * _NS
    assert int(_flag(passing, "--deadline-ns")) == session_ns - finnhub.PRODUCE_MARGIN_S * _NS
    assert _flag(passing, "--symbols-file").endswith("scope_US.txt")
    assert "--priority-file" not in passing and "--max-calls" not in passing


def test_without_the_runner_pair_there_is_no_priority_file_and_a_given_cap_holds(tmp_path: Path) -> None:
    earnings, passing, _ = _run(tmp_path, "--max-calls", "50")
    assert earnings[1] == "finnhub-earnings" and "--priority-file" not in earnings
    assert _flag(earnings, "--max-calls") == "50" and _flag(passing, "--max-calls") == "50"
