"""`ingest_bars.commit_snapshot` (`stockcore.bars_snapshot_commit`) writes what `snapshot_for_commit` +
`stockcore.lake_commit_bars` write — offline, two temporary lakes seeded alike.

Fixed contracts: the same next generation (rows read back, carried first-seen `pit_available_at_ns`, a correction
at its new revision), the same plan counts and lineage, nothing written when the plan writes nothing, the regular
and the extended partition alike, and a fetched row the parser refuses is refused the same way.
"""

from __future__ import annotations

import sys
from datetime import datetime
from pathlib import Path
from zoneinfo import ZoneInfo

import pytest

_REPO = Path(__file__).resolve().parents[2]
if str(_REPO / "python") not in sys.path:
    sys.path.insert(0, str(_REPO / "python"))

import stockcore  # noqa: E402
from stockbot_io.jobs import ingest_bars  # noqa: E402

KST = ZoneInfo("Asia/Seoul")
DAY = "2026-09-21"
REVS = [f"{ingest_bars.ID_SCHEME_MARKER_PREFIX}{ingest_bars.ID_SCHEME_RAW}", "seed"]


def _ns(hhmm: str) -> int:
    return int(datetime.fromisoformat(f"{DAY}T{hhmm}:00").replace(tzinfo=KST).timestamp() * 1e9)


def _row(inst: str, hhmm: str, price: int, volume: int, pit: str = "15:40") -> dict:
    return {"instrument_id": inst, "market": "KR", "ts_ns": _ns(hhmm), "open": price, "high": price,
            "low": price, "close": price, "price_scale": 0, "volume": volume, "turnover": price * volume,
            "pit_available_at_ns": _ns(pit), "quality": "HEALTHY", "source_id": "kis_domestic_minute_history",
            "revision": 0}  # fmt: skip


def _seed(root: Path, extended: bool) -> None:
    hh = "16:01" if extended else "09:01"
    rows = [_row("005930", hh, 70000, 10), _row("000660", hh, 120000, 5)]
    stockcore.lake_commit_bars(str(root), "KR", "M1", DAY, rows, writer_id="test", source_revisions=REVS,
                               expected_prev=0, extended=extended)  # fmt: skip


def _read(root: Path, extended: bool) -> list[dict]:
    got = stockcore.lake_read_bars(str(root), "KR", "M1", DAY, extended=extended)
    return sorted(got["rows"], key=lambda r: (r["instrument_id"], r["ts_ns"], r["revision"]))


def _current(root: Path, extended: bool) -> int | None:
    dataset = ingest_bars.EXT_DATASET if extended else ingest_bars.DATASET
    part = (ingest_bars.bars_ext_partition if extended else ingest_bars.bars_partition)("KR", "M1", DAY)
    return stockcore.lake_current_generation(str(root), dataset, part)


def _two_step(root: Path, rows: list[dict], revs: list[str], extended: bool):
    snap = ingest_bars.snapshot_for_commit(root, "KR", "M1", DAY, rows, revs, _current(root, extended),
                                           extended=extended)  # fmt: skip
    if snap.expected_prev is None:
        return snap, None
    return snap, stockcore.lake_commit_bars(str(root), "KR", "M1", DAY, snap.rows, writer_id="test",
                                            source_revisions=snap.source_revisions,
                                            expected_prev=snap.expected_prev, extended=extended)  # fmt: skip


def _one_call(root: Path, rows: list[dict], revs: list[str], extended: bool):
    return ingest_bars.commit_snapshot(root, "KR", "M1", DAY, rows, revs, _current(root, extended),
                                       writer_id="test", extended=extended)  # fmt: skip


@pytest.mark.parametrize("extended", [False, True])
def test_one_call_writes_the_two_step_generation(tmp_path: Path, extended: bool) -> None:
    a, b = tmp_path / "a", tmp_path / "b"
    _seed(a, extended)
    _seed(b, extended)
    hh, nxt = ("16:01", "16:02") if extended else ("09:01", "09:02")
    fetched = [
        _row("005930", hh, 70000, 10, pit="20:10"),  # unchanged: first-seen pit carried
        _row("000660", hh, 121000, 6, pit="20:10"),  # corrected: revision 1
        _row("005930", nxt, 70100, 3, pit="20:10"),  # new bar
    ]
    revs = [*REVS[:1], "fetch-2"]
    snap, summary = _two_step(a, fetched, revs, extended)
    out = _one_call(b, fetched, revs, extended)
    assert summary is not None and out.commit is not None
    assert out.commit["generation"] == summary["generation"] == 2
    assert _read(a, extended) == _read(b, extended)
    assert out.partition_rows == len(snap.rows) == 4
    assert (out.added_rows, out.carried_pit_rows, out.revised, out.source_revisions) == (
        snap.added_rows, snap.carried_pit_rows, snap.revised, snap.source_revisions,
    )  # fmt: skip
    corrected = [r for r in _read(b, extended) if r["instrument_id"] == "000660"]
    assert [r["revision"] for r in corrected] == [0, 1]
    carried = [r for r in _read(b, extended) if r["instrument_id"] == "005930" and r["ts_ns"] == _ns(hh)]
    assert [r["pit_available_at_ns"] for r in carried] == [_ns("15:40")]

    # The same fetch again, lineage already held: nothing new, both paths agree on what they do.
    snap2, summary2 = _two_step(a, fetched, revs, extended)
    out2 = _one_call(b, fetched, revs, extended)
    assert out2.expected_prev == snap2.expected_prev
    assert (out2.commit is None) == (summary2 is None)
    if summary2 is not None:
        assert out2.commit["generation"] == summary2["generation"] == 2
    assert _read(a, extended) == _read(b, extended)


def test_a_fetched_row_the_parser_refuses_is_refused(tmp_path: Path) -> None:
    root = tmp_path / "lake"
    _seed(root, False)
    bad = _row("005930", "09:03", 70000, 1)
    bad["volume"] = True  # a bool is not an integer (lake_commit_bars' parse)
    with pytest.raises(ValueError, match="bool"):
        _one_call(root, [bad], [*REVS[:1], "fetch-bad"], False)
    assert _current(root, False) == 1


def test_write_false_plans_without_writing_and_idempotent_retry_false_reobserves(tmp_path: Path) -> None:
    root = tmp_path / "lake"
    _seed(root, False)
    fetched = [_row("005930", "09:02", 70100, 3, pit="20:10")]
    revs = [*REVS[:1], "fetch-plan"]
    planned = ingest_bars.commit_snapshot(root, "KR", "M1", DAY, fetched, revs, _current(root, False),
                                          writer_id="test", write=False)  # fmt: skip
    assert planned.commit is None and planned.expected_prev == 1 and planned.added_rows == 1
    assert _current(root, False) == 1  # nothing written

    written = _one_call(root, fetched, revs, False)
    assert written.commit is not None and written.commit["generation"] == 2
    # The same fetch again: the lake's idempotent retry (CURRENT - 1); not written when the caller says so.
    again = ingest_bars.commit_snapshot(root, "KR", "M1", DAY, fetched, revs, _current(root, False),
                                        writer_id="test", idempotent_retry=False)  # fmt: skip
    assert again.expected_prev == 1 and again.commit is None
    assert _current(root, False) == 2
