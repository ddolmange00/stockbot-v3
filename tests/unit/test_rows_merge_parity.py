"""The collectors' row merges and daily-ingest reads through ``stockcore`` (CLEAN-4) — the Python wrappers
must hand back what the Python originals did on the recorded inputs.

The Rust kernels are pinned by ``rust/stock-data/tests/golden_rows_merge.rs`` / ``golden_day_states.rs``;
this checks the binding layer on the same fixtures: which rows are copies and which are the caller's own
objects, the replaced columns, the error classes and texts, and the partition reads against a lake
committed from the recorded rows and lineage.
"""
from __future__ import annotations

import importlib.util
import json
import math
import sys
from datetime import date
from pathlib import Path
from typing import Any

import pytest

stockcore = pytest.importorskip("stockcore")
if not hasattr(stockcore, "events_merge"):
    pytest.skip("installed stockcore predates the CLEAN-4 merge bindings", allow_module_level=True)

_REPO = Path(__file__).resolve().parents[2]
_FIXTURES = _REPO / "rust" / "stock-data" / "tests" / "fixtures"
sys.path.insert(0, str(_REPO / "scripts" / "ops"))

from stockbot_io.jobs import ingest_events, ingest_fundamentals  # noqa: E402
from stockbot_io.jobs import ingest_market_context as imc  # noqa: E402
from stockbot_io.normalize.events import merge_events  # noqa: E402
from stockbot_io.providers.kr import dart_major_reports  # noqa: E402
from stockbot_io.universe import Benchmark  # noqa: E402


def _load(path: Path) -> dict[str, Any]:
    return json.loads(path.read_text(encoding="utf-8"))


def _py(value: Any) -> Any:
    """Fixture JSON → Python values (``{"f": repr}`` → float)."""
    if isinstance(value, dict):
        if set(value) == {"f"}:
            return float(value["f"])
        return {k: _py(v) for k, v in value.items()}
    if isinstance(value, list):
        return [_py(v) for v in value]
    return value


def _same(got: list[dict], want: list[dict], label: str) -> None:
    def norm(rows):
        return [{k: (repr(v) if isinstance(v, float) else v) for k, v in r.items()} for r in rows]

    assert norm(got) == norm(want), label


MERGES = _load(_FIXTURES / "rows_merge_parity.json")


@pytest.mark.parametrize("case", MERGES["events"], ids=lambda c: c["name"])
def test_events_merge_matches_the_original(case) -> None:
    existing, incoming = _py(case["existing"]), _py(case["incoming"])
    regresses = dart_major_reports.regresses if case["policy"] == "dart" else None
    merged = merge_events(existing, incoming, regresses=regresses)
    _same(merged.snapshot, _py(case["snapshot"]), case["name"])
    assert [r["event_id"] for r in merged.added] == case["added"]
    assert (merged.reobserved, merged.revised, merged.held) == (case["reobserved"], case["revised"], case["held"])
    # the snapshot holds copies of the committed rows, and the added rows are the snapshot's own objects
    assert all(row is not orig for row, orig in zip(merged.snapshot, existing, strict=False))
    assert all(any(row is s for s in merged.snapshot) for row in merged.added)


def test_events_merge_refuses_an_arbitrary_callback() -> None:
    with pytest.raises(TypeError):
        merge_events([], [], regresses=lambda _o, _n: True)


@pytest.mark.parametrize("case", MERGES["features"], ids=lambda c: c["name"])
def test_features_merge_matches_the_original(case) -> None:
    existing, incoming = _py(case["existing"]), _py(case["incoming"])
    snapshot, added, reobserved, conflicts = imc.merge_rows(existing, incoming)
    _same(snapshot, _py(case["snapshot"]), case["name"])
    _same(added, _py(case["added"]), case["name"])
    assert (reobserved, conflicts) == (case["reobserved"], case["conflicts"])
    pool = existing + incoming
    assert all(any(row is p for p in pool) for row in snapshot)  # the caller's objects, not copies


@pytest.mark.parametrize("case", MERGES["sec_events"], ids=lambda c: c["name"])
def test_immutable_events_merge_matches_the_original(case) -> None:
    existing, incoming = _py(case["existing"]), _py(case["incoming"])
    if "error" in case:
        with pytest.raises(RuntimeError) as err:
            ingest_events.merge_rows(existing, incoming)
        assert [type(err.value).__name__, str(err.value)] == case["error"]
        return
    snapshot, added = ingest_events.merge_rows(existing, incoming)
    _same(snapshot, _py(case["snapshot"]), case["name"])
    assert added == case["added"]


@pytest.mark.parametrize("case", MERGES["fundamentals"], ids=lambda c: c["name"])
def test_fundamentals_merge_matches_the_original(case) -> None:
    existing, incoming = _py(case["existing"]), _py(case["incoming"])
    if "error" in case:
        with pytest.raises(RuntimeError) as err:
            ingest_fundamentals.merge_rows(existing, incoming)
        assert [type(err.value).__name__, str(err.value)] == case["error"]
        return
    snapshot, added = ingest_fundamentals.merge_rows(existing, incoming)
    _same(snapshot, _py(case["snapshot"]), case["name"])
    assert added == case["added"]
    assert not math.isnan(0.0)


# ── daily-ingest partition reads ───────────────────────────────────────────

DAYS = _load(_FIXTURES / "day_states_parity.json")
COLUMNS = ("instrument_id", "market", "ts_ns", "open", "high", "low", "close", "price_scale", "volume",
           "turnover", "pit_available_at_ns", "quality", "source_id", "revision")


def _ops(name: str):
    spec = importlib.util.spec_from_file_location(f"{name}_under_test", _REPO / "scripts" / "ops" / f"{name}.py")
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    return module


@pytest.fixture(scope="module")
def lake(tmp_path_factory) -> Path:
    root = tmp_path_factory.mktemp("day_states")
    for market, partition in DAYS["day_states"]["partitions"].items():
        rows = [dict(zip(COLUMNS, r, strict=True)) for r in partition["rows"]]
        stockcore.lake_commit_bars(str(root), market, "D1", "2026-09-01", rows, writer_id="t",
                                   source_revisions=partition["source_revisions"], expected_prev=0)
    return root


def test_day_states_match_the_original(lake) -> None:
    ingest_daily = _ops("ingest_daily")
    benches = {
        "KOSPI": Benchmark(market="KR", instrument_id="KOSPI", source="kis_index_daily", kis_index_code="0001", kis_excd=None),
        "SPY": Benchmark(market="US", instrument_id="SPY", source="kis_overseas_dailyprice", kis_index_code=None, kis_excd="AMS"),
    }
    for case in DAYS["day_states"]["cases"]:
        days = [date.fromisoformat(d) for d, _ts in case["days"]]
        bench = benches[case["benchmark"][0]] if case["benchmark"] else None
        states = ingest_daily.day_states(lake, case["market"], days, case["expected"], bench)
        want = [list(state) for state in case["states"]]
        if case["market"] == "KR" and bench is None:
            # The fixture's 2026-09-02 holds KOSPI's bar and marker only. The original read them as stock
            # evidence when no benchmark was named; the wrapper now hands every KR index (the board
            # benchmarks, the sector indexes) as index evidence, so the stock day is not present — the
            # 2026-10-20 skip (`scan::day_states`, "indexes"). The kernel parity keeps the original
            # (`golden_day_states.rs`, no indexes).
            want[1][1] = False
        assert [[d.isoformat(), *states[d]] for d in days] == want, case


def test_held_bars_read_matches_the_original(lake) -> None:
    read = stockcore.bars_held_bars(str(lake), "KR", "D1", "2026-09-01")
    assert read["quarantined"] == [] and read["generation"] == 1
    got = {
        str(ts): {inst: [b["close"], b["price_scale"], b["revision"]] for inst, b in sorted(slot.items())}
        for ts, slot in sorted(read["held"].items())
    }
    assert got == DAYS["held_bars"]
    assert stockcore.bars_held_bars(str(lake), "KR", "D1", "2026-10-01") is None
