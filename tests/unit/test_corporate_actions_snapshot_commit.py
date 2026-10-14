"""`stockcore.corporate_actions_snapshot_commit` writes what `normalize.corporate_actions.merge_actions` + one
`lake_commit_rows` per changed partition wrote — offline, two temporary lakes, the Python rule as the oracle
(memory inventory §2 #20).

Fixed contracts, per step (new facts, a resend, a restatement, a restatement that learns its ex-date and moves to
another year, a fact-check correction, a source resend the correction holds): the same appended rows per partition,
the same counts (unchanged, revised, held by the fact check, not reproduced), the same partitions read back row for row
(rows, generation, lineage), and the same refusal text for a fact twice. The fact-check job's gate
(`commit_fact_check_actions.plan`) the same way: refused corrections, terms already in the ledger, the rows merged.
"""

from __future__ import annotations

import sys
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

import pytest

_REPO = Path(__file__).resolve().parents[2]
if str(_REPO / "python") not in sys.path:
    sys.path.insert(0, str(_REPO / "python"))

stockcore = pytest.importorskip("stockcore")
if not hasattr(stockcore, "corporate_actions_snapshot_commit"):
    pytest.skip(
        "stockcore without corporate_actions_snapshot_commit (an older wheel)",
        allow_module_level=True,
    )

from stockbot_io.jobs import commit_fact_check_actions as fact_check_job  # noqa: E402
from stockbot_io.jobs.commit_corporate_actions import planned_partition  # noqa: E402
from stockbot_io.normalize.corporate_actions import (  # noqa: E402
    corporate_action_row,
    merge_actions,
)

DATASET = "corporate_actions"
MARKET = "US"
INSTRUMENT = "US-000001553"
#: 2026-10-03 00:00 UTC — every row's receipt (no ex-date = this year's partition).
AT = int(datetime(2026, 10, 3, tzinfo=UTC).timestamp()) * 1_000_000_000


def _action(
    action_id: str,
    kind: str,
    *,
    ratio: tuple[int, int],
    ex: str | None = None,
    source: str = "massive_ca",
    at: int = 0,
) -> dict[str, Any]:
    return corporate_action_row(
        action_id=action_id, instrument_id=INSTRUMENT, action_kind=kind, source_id=source,
        source_revision=f"{source}:{action_id}", ingested_at_ns=AT + at, available_at_ns=AT + at,
        ex_date=ex, ratio=ratio, quality="DEGRADED",
    )  # fmt: skip


def _partition_of(row: dict[str, Any]) -> str:
    partition = planned_partition(row, MARKET)
    assert partition is not None
    return partition


def _committed(lake: Path) -> list[str]:
    base = lake / DATASET / f"market={MARKET}"
    if not base.is_dir():
        return []
    return [
        f"market={MARKET}/{child.name}"
        for child in sorted(base.iterdir())
        if child.is_dir()
        and stockcore.lake_current_generation(str(lake), DATASET, f"market={MARKET}/{child.name}")
        is not None
    ]


def _existing(lake: Path) -> tuple[dict[str, list[dict]], dict[str, list[str]]]:
    existing, held = {}, {}
    for partition in _committed(lake):
        read = stockcore.lake_read_rows(str(lake), DATASET, partition)
        assert not read["quarantined"]
        existing[partition], held[partition] = read["rows"], list(read["source_revisions"])
    return existing, held


def _oracle(lake: Path, incoming: list[dict], revisions: list[str]):
    """The original path: every partition into dicts → `merge_actions` → `lake_commit_rows` per changed partition."""
    existing, held = _existing(lake)
    merged = merge_actions(existing, [dict(r) for r in incoming], partition_of=_partition_of)
    for partition, snapshot in sorted(merged.snapshots.items()):
        current = stockcore.lake_current_generation(str(lake), DATASET, partition)
        stockcore.lake_commit_rows(str(lake), DATASET, partition, snapshot, writer_id="test",
                                   source_revisions=sorted(set(revisions) | set(held.get(partition, []))),
                                   expected_prev=current or 0)  # fmt: skip
    return merged


def _binding(lake: Path, incoming: list[dict], revisions: list[str], **kw):
    rows = [dict(r) for r in incoming]
    return stockcore.corporate_actions_snapshot_commit(
        str(lake),
        MARKET,
        rows,
        [planned_partition(r, MARKET) for r in rows],
        revisions,
        writer_id="test",
        **kw,
    )


def _same_ledger(tmp_path: Path, n: int) -> None:
    a, b = tmp_path / "a", tmp_path / "b"
    assert _committed(b) == _committed(a), n
    for partition in _committed(a):
        read_a = stockcore.lake_read_rows(str(a), DATASET, partition)
        read_b = stockcore.lake_read_rows(str(b), DATASET, partition)
        assert read_b["rows"] == read_a["rows"], (n, partition)
        assert read_b["generation"] == read_a["generation"], (n, partition)
        assert read_b["source_revisions"] == read_a["source_revisions"], (n, partition)


A = _action("massive_ca:split:A:e0", "SPLIT", ratio=(2, 1), ex="2025-11-03")
B = _action("massive_ca:split:B:e0", "SPLIT", ratio=(3, 1))  # no ex-date: the receipt's year (2026)
C = _action("massive_ca:split:C:e0", "SPLIT", ratio=(4, 1), ex="2024-06-03")


def test_corporate_actions_merge(tmp_path: Path) -> None:
    steps = [
        [A, B],
        [A, B, C],                                                     # resend + a new fact
        [dict(A, ratio_num=5, ratio_den=2), dict(B, ex_date="2024-03-18")],  # restated; B moves 2026 → 2024
        [_action(C["action_id"], "SPLIT", ratio=(5, 1), ex="2024-06-03", source="fact_check", at=1)],  # correction
        [dict(C, ratio_num=6, ratio_den=1)],                           # the source again: held by the correction
    ]  # fmt: skip
    for n, incoming in enumerate(steps):
        revisions = [f"step-{n}"]
        merged = _oracle(tmp_path / "a", incoming, revisions)
        done = _binding(tmp_path / "b", incoming, revisions)
        assert done["added"] == merged.added, n
        assert done["unchanged"] == merged.unchanged, n
        assert list(done["revised"]) == merged.revised, n
        assert list(done["held_by_fact_check"]) == merged.held_by_fact_check, n
        assert done["not_reproduced"] == merged.not_reproduced, n
        assert sorted(done["commits"]) == sorted(merged.snapshots), n
        assert done["failed"] is None, n
        _same_ledger(tmp_path, n)
    assert done["held_by_fact_check"] == [f"{C['action_id']}:SPLIT:r1"]
    moved = stockcore.lake_read_rows(str(tmp_path / "b"), DATASET, "market=US/period=2024")["rows"]
    assert any(r["supersedes"] == B["action_row_id"] for r in moved), (
        "a restatement in its own year"
    )

    twice = [A, dict(A, ratio_num=9, ratio_den=1)]
    with pytest.raises(ValueError) as old:
        _oracle(tmp_path / "a", twice, ["x"])
    with pytest.raises(ValueError) as new:
        _binding(tmp_path / "b", twice, ["x"])
    assert str(new.value) == str(old.value)
    _same_ledger(tmp_path, len(steps))


def test_dry_run_writes_nothing_and_a_row_without_a_date_is_refused_only_when_placed(
    tmp_path: Path,
) -> None:
    done = _binding(tmp_path / "b", [A, B], ["r"], write=False)
    assert sorted(done["added"]) == ["market=US/period=2025", "market=US/period=2026"]
    assert done["commits"] == {} and not (tmp_path / "b" / DATASET).exists()
    undated = dict(B, available_at_ns=None, available_date=None)
    with pytest.raises(ValueError, match="파티션 없음"):
        stockcore.corporate_actions_snapshot_commit(
            str(tmp_path / "b"), MARKET, [undated], [None], ["r"], writer_id="test", write=False
        )


def test_the_fact_check_gate(tmp_path: Path) -> None:
    for lake in (tmp_path / "a", tmp_path / "b"):
        _binding(lake, [A, B], ["seed"])
    new = _action(
        "fact_check:US-000001553:SPLIT:2025-12-01",
        "SPLIT",
        ratio=(7, 1),
        ex="2025-12-01",
        source="fact_check",
    )
    orphan = _action(
        "massive_ca:split:Z:e0", "SPLIT", ratio=(2, 1), ex="2025-01-02", source="fact_check"
    )
    same_terms = _action(
        "fact_check:US-000001553:SPLIT:2025-11-03",
        "SPLIT",
        ratio=(2, 1),
        ex="2025-11-03",
        source="fact_check",
    )
    correction = _action(
        A["action_id"], "SPLIT", ratio=(3, 1), ex="2025-11-03", source="fact_check", at=1
    )
    candidates = [new, orphan, same_terms, correction]
    existing, _ = _existing(tmp_path / "a")
    merged, already, refused = fact_check_job.plan(existing, [dict(r) for r in candidates], MARKET)
    done = _binding(tmp_path / "b", candidates, ["fc"], gate="fact_check", write=False)
    assert list(done["refused"]) == refused and len(refused) == 1
    assert list(done["already"]) == already and len(already) == 1
    assert done["added"] == merged.added
    assert done["unchanged"] == merged.unchanged
    assert list(done["revised"]) == merged.revised == [f"{A['action_id']}:SPLIT:r1"]
