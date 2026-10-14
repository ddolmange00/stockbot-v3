"""`stockcore.rows_snapshot_commit` writes what the Python merge (`_open_commit.MERGES[dataset]`) + `lake_commit_rows`
write — offline, two temporary lakes, the Python rule as the oracle.

Fixed contracts, per dataset and step (new rows, a resend, a restatement, a late earlier observation, a coarser
source): the same next generation read back row for row, the same notes, the same appended rows (ids, revisions,
supersedes), and no generation when nothing is appended.
"""

from __future__ import annotations

import importlib.util
import sys
from pathlib import Path

import pytest

_REPO = Path(__file__).resolve().parents[2]
for extra in (_REPO / "python", _REPO / "scripts" / "ops"):
    if str(extra) not in sys.path:
        sys.path.insert(0, str(extra))

stockcore = pytest.importorskip("stockcore")
if not hasattr(stockcore, "rows_snapshot_commit"):
    pytest.skip("stockcore without rows_snapshot_commit (an older wheel)", allow_module_level=True)

from stockbot_io.jobs import _open_commit as oc  # noqa: E402
from stockbot_io.normalize.relations import node, relation_row  # noqa: E402


def _load(name: str, path: Path):
    spec = importlib.util.spec_from_file_location(name, path)
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    sys.modules[name] = module
    spec.loader.exec_module(module)
    return module


def _python_step(lake: Path, dataset: str, partition: str, incoming: list[dict], revisions: list[str]):
    current = stockcore.lake_current_generation(str(lake), dataset, partition)
    existing, held = [], []
    if current is not None:
        read = stockcore.lake_read_rows(str(lake), dataset, partition)
        existing, held = read["rows"], list(read["source_revisions"])
    snapshot, added, notes = oc.MERGES[dataset](existing, [dict(r) for r in incoming])
    if added:
        stockcore.lake_commit_rows(str(lake), dataset, partition, snapshot, writer_id="test",
                                   source_revisions=sorted(set(revisions) | set(held)), expected_prev=current or 0)  # fmt: skip
    return added, notes


def _rust_step(lake: Path, dataset: str, partition: str, incoming: list[dict], revisions: list[str]):
    out = stockcore.rows_snapshot_commit(str(lake), dataset, partition, [dict(r) for r in incoming],
                                         sorted(set(revisions)), writer_id="test")  # fmt: skip
    return list(out["added"]), list(out["notes"]), out["commit"]


def _parity(tmp_path: Path, dataset: str, partition: str, steps: list[list[dict]]) -> None:
    a, b = tmp_path / "a", tmp_path / "b"
    for n, raw in enumerate(steps):
        incoming = [{k: v for k, v in r.items() if k != oc.REV_KEY} for r in raw]  # commit_partition's split
        revisions = [f"step-{n}"]
        added_py, notes_py = _python_step(a, dataset, partition, incoming, revisions)
        added_rs, notes_rs, commit = _rust_step(b, dataset, partition, incoming, revisions)
        assert notes_rs == notes_py, (dataset, n)
        assert added_rs == added_py, (dataset, n)
        assert (commit is None) == (not added_py), (dataset, n)
        read_a = stockcore.lake_read_rows(str(a), dataset, partition)
        read_b = stockcore.lake_read_rows(str(b), dataset, partition)
        assert read_b["rows"] == read_a["rows"], (dataset, n)
        assert read_b["generation"] == read_a["generation"], (dataset, n)
        assert read_b["source_revisions"] == read_a["source_revisions"], (dataset, n)


#: 2026-09-14 09:00 and 15:29 KST — the session's first and last bar.
FIRST_BAR = 1_789_344_000_000_000_000
LAST_BAR = 1_789_367_340_000_000_000


def _profile(ticker: str, volumes: list[int], *, source: str = "M1", available: int = 100) -> dict:
    return {
        "profile_id": "", "market": "KR", "instrument_id": ticker, "id_scheme": "TICKER",
        "session_date": "2026-09-14", "bar_source": source, "price_scale": 0, "bin_width": 100,
        "first_bin": 710, "volumes": volumes, "total_volume": sum(volumes), "session_bars": 381,
        "first_bar_ns": FIRST_BAR, "last_bar_ns": LAST_BAR, "source_id": "lake_m1", "source_revision": "x",
        "available_at_ns": LAST_BAR + available, "ingested_at_ns": LAST_BAR + available, "quality": "HEALTHY",
        "revision": 0, "supersedes": None,
    }  # fmt: skip


def test_volume_profiles(tmp_path: Path) -> None:
    partition = stockcore.canonical_partition("volume_profiles", "2026-09-14", market="KR")
    _parity(tmp_path, "volume_profiles", partition, [
        [_profile("005930", [2, 3]), _profile("000660", [5], source="M5")],
        [_profile("005930", [2, 3], available=200)],                      # resend
        [_profile("005930", [2, 4], available=300),                       # restated
         _profile("000660", [5, 1], available=300)],                      # M1 corrects M5
        [_profile("005930", [9], source="M5", available=400)],            # coarser: refused
        [_profile("005930", [7, 7], available=150)],                      # earlier: held
    ])  # fmt: skip


def test_regular_session_values(tmp_path: Path) -> None:
    rv = _load("rsv_test_module", _REPO / "tests" / "unit" / "test_kr_regular_session_values.py")
    rows = rv.rows_of("2026-09-14", rv.CLOSE_ON)[0] + rv.rows_of("2026-09-11", rv.CLOSE_BEFORE)[0]
    partition = stockcore.canonical_partition("regular_session_values", "2026-09-14", market="KR")
    restated = [dict(r) for r in rows if r["instrument_id"] == "005930" and r["session_date"] == "2026-09-14"]
    restated[0].update(regular_volume=1_001, parts_gap=1, available_at_ns=rv.MADE + 1, ingested_at_ns=rv.MADE + 1)
    late = [dict(restated[0], regular_volume=1_002, available_at_ns=rv.MADE - 1)]
    _parity(tmp_path, "regular_session_values", partition, [rows, rows, restated, late])


def _edge(edge: str, weight: int, *, at: int) -> dict:
    # A year-partitioned source (sec_nport is filed by quarter, ``QUARTERLY_RELATION_SOURCES``).
    return relation_row(
        source_id="hp_tnic3", source_edge_id=edge, relation_kind="STAKE", source_relation_kind="NPORT_HOLDING",
        src_node=node("sec_series", "S000001"), dst_node=node("ticker", "AAPL"), period="2026", attrs={"n": 1},
        ingested_at_ns=at, available_at_ns=at, dst_instrument_id="US-000000001", weight=(weight, 2),
    )  # fmt: skip


def test_relations(tmp_path: Path) -> None:
    partition = stockcore.relations_partition("hp_tnic3", "2026")
    t0 = 1_790_000_000_000_000_000
    _parity(tmp_path, "relations", partition, [
        [_edge("e1", 100, at=t0), _edge("e2", 200, at=t0)],
        [_edge("e1", 100, at=t0 + 1)],                       # resend
        [_edge("e2", 250, at=t0 + 2), _edge("e3", 1, at=t0 + 2)],  # restated + new
        [_edge("e2", 300, at=t0 + 3)],                       # restated again (revision 2)
    ])  # fmt: skip
