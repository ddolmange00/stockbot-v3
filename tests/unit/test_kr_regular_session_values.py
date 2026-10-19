"""`scripts/ops/kr_regular_session_values.py` — the KR kernels' regular-session day (owner decision 2026-10-12).

* the rule is Rust's (`stockcore.kr_kernel_day`): before 2026-09-14 the daily volume as it is, from it the regular
  minutes, else the daily less the after-close minutes, else no row;
* the rows the writer makes pass the dataset's own validator through a real commit (`regular_session_values.v1`) — a
  dry run would not run it (the 10-11 false green);
* a re-derivation of the same values is a re-observation, a different value the next revision;
* every commit's lag (manifest `committed_at_ns` - ingested) is logged and summed up; past the reader's 120 s grace
  less one 60 s runner probe it logs `REGULAR_VALUES_COMMIT_LATE:<ms>`, the exit unchanged (lead 46 2026-10-13).
"""

from __future__ import annotations

import json
import sys
from datetime import date
from pathlib import Path
from types import SimpleNamespace

import pytest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "scripts" / "ops"))

stockcore = pytest.importorskip("stockcore")
if not hasattr(stockcore, "kr_kernel_day"):
    pytest.skip("stockcore without kr_kernel_day (an older wheel)", allow_module_level=True)

import kr_regular_session_values as job  # noqa: E402
from stockbot_io.jobs._open_commit import commit_partition  # noqa: E402

#: 2026-09-14 15:30 KST and 2026-09-11 15:30 KST.
CLOSE_ON = 1_789_367_400_000_000_000
CLOSE_BEFORE = CLOSE_ON - 3 * 86_400_000_000_000
MADE = 1_791_803_400_000_000_000


def test_the_rule_is_the_rust_one() -> None:
    assert stockcore.kr_kernel_day("2026-09-11", None) is None, (
        "before the change the day IS the daily bar"
    )
    assert stockcore.kr_kernel_day("2026-09-11", 900, 800, 50) == {
        "volume": 900, "derivation": "PRE_AFTER_MARKET", "gap": None,
        "rule": "kr-kernel-day.2026-10-12.1",
    }  # fmt: skip
    assert stockcore.kr_kernel_day("2026-09-14", 1_034, 1_000, 34)["gap"] == 0
    assert (
        stockcore.kr_kernel_day("2026-09-14", 1_034, None, 34)["derivation"] == "DAILY_LESS_AFTER"
    )
    assert stockcore.kr_kernel_day("2026-09-14", 1_034, None, None) is None


def rows_of(day: str, close: int) -> tuple[list[dict], int]:
    daily = {"005930": 1_034, "000660": 2_000, "035720": 500}
    minutes = {
        "005930": {"regular": 1_000, "after": 34, "regular_minutes": 381, "extended_minutes": 240},
        "000660": {"regular": None, "after": 100, "regular_minutes": 0, "extended_minutes": 30},
    }
    return job.day_rows(day, daily, minutes, close_ns=close, made_ns=MADE, lineage="lineage")


def test_one_session_from_the_change_on() -> None:
    rows, unknown = rows_of("2026-09-14", CLOSE_ON)
    by = {row["instrument_id"]: row for row in rows}
    assert unknown == 1, "035720: no minute at all — no row, never the daily volume"
    assert by["005930"]["derivation"] == "REGULAR_MINUTES"
    assert (by["005930"]["regular_volume"], by["005930"]["parts_gap"]) == (1_000, 0)
    assert by["005930"]["regular_minutes"] == 381
    assert by["000660"]["derivation"] == "DAILY_LESS_AFTER"
    assert by["000660"]["regular_volume"] == 1_900
    assert by["000660"]["regular_minutes"] is None and by["000660"]["extended_minutes"] == 30
    assert all(row["regular_value"] is None for row in rows)


def test_a_session_before_the_change_keeps_the_daily_volume() -> None:
    rows, unknown = rows_of("2026-09-11", CLOSE_BEFORE)
    assert unknown == 0
    assert {(r["instrument_id"], r["regular_volume"], r["derivation"]) for r in rows} == {
        ("005930", 1_034, "PRE_AFTER_MARKET"),
        ("000660", 2_000, "PRE_AFTER_MARKET"),
        ("035720", 500, "PRE_AFTER_MARKET"),
    }
    assert all(r["parts_gap"] is None and r["regular_minutes"] is None for r in rows)


def test_the_evening_write_states_the_regular_minutes_alone() -> None:
    minutes = {
        "005930": {"regular": 1_000, "after": 34, "regular_minutes": 381, "extended_minutes": 240},
        "000660": {"regular": None, "after": 100, "regular_minutes": 0, "extended_minutes": 30},
    }
    rows, unknown = job.day_rows(
        "2026-09-14", {}, minutes, close_ns=CLOSE_ON, made_ns=MADE, lineage="lineage"
    )
    assert unknown == 0
    assert [(r["instrument_id"], r["derivation"], r["regular_volume"]) for r in rows] == [
        ("005930", "REGULAR_MINUTES", 1_000)
    ]
    assert rows[0]["daily_volume"] is None and rows[0]["parts_gap"] is None
    assert stockcore.kr_kernel_day("2026-09-14", None, 1_000, 34)["gap"] is None


def test_the_morning_restates_the_evening_day_as_its_next_revision(tmp_path: Path) -> None:
    lake = tmp_path / "lake"
    gc = SimpleNamespace(no_gc=True)
    minutes = {
        "005930": {"regular": 1_000, "after": 34, "regular_minutes": 381, "extended_minutes": 240}
    }
    evening, _ = job.day_rows(
        "2026-09-14", {}, minutes, close_ns=CLOSE_ON, made_ns=MADE, lineage="e"
    )
    morning, _ = job.day_rows(
        "2026-09-14",
        {"005930": 1_034},
        minutes,
        close_ns=CLOSE_ON,
        made_ns=MADE + 10**13,
        lineage="m",
    )

    def commit(batch: list[dict]) -> object:
        return commit_partition(
            lake, job.DATASET, "market=KR/period=2026", [dict(r) for r in batch],
            writer_id=job.WRITER_ID, dry_run=False, gc_args=gc, now_ns=lambda: MADE, label="test",
        )  # fmt: skip

    assert commit(evening).generation == 1
    restated = commit(morning)
    assert restated.generation == 2
    row = restated.added[0]
    assert (row["revision"], row["regular_volume"], row["daily_volume"], row["parts_gap"]) == (
        1,
        1_000,
        1_034,
        0,
    )


def test_the_rows_commit_through_the_datasets_validator_and_merge_by_value(tmp_path: Path) -> None:
    lake = tmp_path / "lake"
    gc = SimpleNamespace(no_gc=True)
    rows = rows_of("2026-09-14", CLOSE_ON)[0] + rows_of("2026-09-11", CLOSE_BEFORE)[0]
    partition = stockcore.canonical_partition(job.DATASET, "2026-09-14", market="KR")
    assert partition == "market=KR/period=2026"

    def commit(batch: list[dict]) -> object:
        return commit_partition(
            lake, job.DATASET, partition, [dict(r) for r in batch], writer_id=job.WRITER_ID,
            dry_run=False, gc_args=gc, now_ns=lambda: MADE, label="test",
        )  # fmt: skip

    first = commit(rows)
    assert first.generation == 1 and len(first.added) == len(rows) == 5
    # The same values again: a re-observation, no generation.
    again = commit(rows)
    assert again.generation is None and not again.added
    # A minute restated: the next revision, superseding the first.
    restated = [
        dict(r)
        for r in rows
        if r["instrument_id"] == "005930" and r["session_date"] == "2026-09-14"
    ]
    restated[0].update(
        regular_volume=1_001, parts_gap=1, available_at_ns=MADE + 1, ingested_at_ns=MADE + 1
    )
    third = commit(restated)
    assert third.generation == 2
    assert third.added[0]["revision"] == 1
    assert third.added[0]["supersedes"] == "kr_kernel_day:KR:005930:2026-09-14:0"


def test_a_row_the_validator_refuses_never_commits(tmp_path: Path) -> None:
    rows, _ = rows_of("2026-09-14", CLOSE_ON)
    bad = dict(rows[0], derivation="PRE_AFTER_MARKET")
    with pytest.raises((ValueError, RuntimeError)):
        commit_partition(
            tmp_path / "lake", job.DATASET, "market=KR/period=2026", [bad], writer_id=job.WRITER_ID,
            dry_run=False, gc_args=SimpleNamespace(no_gc=True), now_ns=lambda: MADE, label="test",
        )  # fmt: skip


def test_the_writers_grace_is_the_readers() -> None:
    """The writer's lag budget is sized from the reader's grace (lead 46 2026-10-13, C1-5): the same 120 s."""
    source = (ROOT / "rust" / "stock-lake" / "src" / "regular_session_values.rs").read_text(
        encoding="utf-8"
    )
    assert "pub const REGULAR_SESSION_ADMISSION_DELAY_NS: i64 = 120_000_000_000;" in source
    assert job.ADMISSION_GRACE_NS == 120_000_000_000
    assert job.RUNNER_PROBE_NS == 60_000_000_000
    assert job.COMMIT_LATE_AFTER_NS == job.ADMISSION_GRACE_NS - job.RUNNER_PROBE_NS


def evening_run(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, lag_ns: int
) -> tuple[int, str, list[int | None]]:
    """One evening write of 2026-09-14 into a scratch lake, the commit's manifest `committed_at_ns` set to the rows'
    ingested + `lag_ns` (the lake stamps it by the real clock). Returns the exit, the job's log and the real
    `committed_at_ns` the binding returned."""
    minutes = {
        "005930": {"regular": 1_000, "after": 34, "regular_minutes": 381, "extended_minutes": 240}
    }
    monkeypatch.setattr(job.stockcore, "bars_minute_volume", lambda *_args: minutes)
    monkeypatch.setattr(job, "minute_lineage", lambda *_args: "lineage")
    real: list[int | None] = []

    def commit(lake_root, dataset, partition, rows, **kwargs):
        ingested = min(int(row["ingested_at_ns"]) for row in rows)
        outcome = commit_partition(lake_root, dataset, partition, rows, **kwargs)
        real.append(outcome.committed_at_ns)
        outcome.committed_at_ns = ingested + lag_ns
        return outcome

    monkeypatch.setattr(job, "commit_partition", commit)
    state = tmp_path / "state"
    code = job.main(
        [
            "--evening", "--lake-root", str(tmp_path / "lake"), "--state-dir", str(state),
            "--sessions", "1", "--to", "2026-09-14", "--no-gc",
        ],
        sessions=lambda _market, start, end: [
            (d, c) for d, c in [(date(2026, 9, 14), CLOSE_ON)] if start <= d <= end
        ],
    )  # fmt: skip
    logs = sorted((state / "logs" / "kr_regular_session_values").glob("KR-*.log"))
    return code, "".join(p.read_text(encoding="utf-8") for p in logs), real


def done_summary(log: str) -> dict:
    line = next(x for x in log.splitlines() if "[kr_regular_session_values] done " in x)
    return json.loads(line.split("[kr_regular_session_values] done ", 1)[1])


def test_every_commit_records_its_lag_and_a_nominal_one_raises_no_alarm(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    code, log, real = evening_run(tmp_path, monkeypatch, lag_ns=4_000_000_000)
    assert code == job.EXIT_OK
    assert len(real) == 1 and real[0] is not None, "the manifest's committed_at_ns reaches the job"
    assert "commit_lag_ms=4000" in log
    assert job.LATE_CODE not in log
    summary = done_summary(log)
    assert summary["commit_lag_ms"] == {"market=KR/period=2026": 4000}
    assert (summary["commit_lag_max_ms"], summary["commit_late"]) == (4000, [])


def test_a_commit_later_than_grace_less_a_probe_logs_the_alarm_and_keeps_the_exit(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    code, log, _ = evening_run(tmp_path, monkeypatch, lag_ns=61_000_000_000)
    # The rows are committed and right: the exit stays the data outcome's (the chain would count a non-zero one
    # as this step failing and report it before a later step's real failure).
    assert code == job.EXIT_OK
    assert f"{job.LATE_CODE}:61000 market=KR/period=2026" in log
    summary = done_summary(log)
    assert summary["commit_lag_max_ms"] == 61000
    assert summary["commit_late"] == ["market=KR/period=2026"]


def test_a_dry_run_has_no_lag_never_zero(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    minutes = {
        "005930": {"regular": 1_000, "after": 34, "regular_minutes": 381, "extended_minutes": 240}
    }
    monkeypatch.setattr(job.stockcore, "bars_minute_volume", lambda *_args: minutes)
    monkeypatch.setattr(job, "minute_lineage", lambda *_args: "lineage")
    state = tmp_path / "state"
    code = job.main(
        [
            "--evening", "--dry-run", "--lake-root", str(tmp_path / "lake"), "--state-dir", str(state),
            "--sessions", "1", "--to", "2026-09-14", "--no-gc",
        ],
        sessions=lambda _market, start, end: [
            (d, c) for d, c in [(date(2026, 9, 14), CLOSE_ON)] if start <= d <= end
        ],
    )  # fmt: skip
    assert code == job.EXIT_OK
    log = "".join(
        p.read_text(encoding="utf-8")
        for p in (state / "logs" / "kr_regular_session_values").glob("KR-*.log")
    )
    summary = done_summary(log)
    assert summary["commit_lag_ms"] == {"market=KR/period=2026": None}
    assert summary["commit_lag_max_ms"] is None


def test_the_wrappers_env_file_is_accepted_and_unused() -> None:
    # py-module.cmd appends --env-file to every job; refusing it made every evening and morning write exit 2
    # before it logged (no regular_session_values partition was ever committed, lead a2 10-19).
    args = job.build_parser().parse_args(
        ["--lake-root", "lake", "--state-dir", "state", "--evening", "--env-file", r"env\trade.env"]
    )
    assert args.evening and args.env_file == r"env\trade.env"
