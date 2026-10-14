"""The runner's HOT demand — ``stockbot_io.hot_demand``, the one reader ``poll_adverse_disclosures``,
``ingest_symbol_features`` (``kr_status_hot``) and ``scripts/ops/backfill_minute_bars.py`` (``--hot-demand``) share.

Documents in the runner's shape (``C:\\stock\\state\\hot_demand.v1.json`` read 2026-10-04 and 2026-10-14: bare venue
symbols, ``priority`` on candidate claims). What is pinned: ① the set = core claims (a lot, a working order, an
entry being decided) + ready candidates (``priority`` 1), never an observing one ② per market ③ a stale document
is followed, said, and its ``produced_at_ns`` kept as the as-of ④ an unreadable or foreign document is an
error naming its path, never an empty set.
"""

from __future__ import annotations

import json
from datetime import UTC, datetime
from pathlib import Path

import pytest
from stockbot_io.hot_demand import HotDemandError, core_targets_of, read_hot_demand, targets_of

RUN = int(datetime(2026, 10, 14, 1, 0, tzinfo=UTC).timestamp()) * 1_000_000_000


def _doc(produced_ns: int | None, *entries: dict) -> dict:
    doc = {"schema": "hot_demand.v1", "producer": "stock-runtime:30296", "entries": list(entries), "unplaced": []}
    if produced_ns is not None:
        doc["produced_at_ns"] = produced_ns
    return doc


def _entry(market: str, symbol: str, reason: str, priority: int | None = None) -> dict:
    entry = {"market": market, "instrument_id": symbol, "reason": reason, "strategy_id": "S04_SWING_BREAKOUT",
             "requested_at_ns": 1}
    if priority is not None:
        entry["priority"] = priority
    return entry


WORLD = (
    _entry("KR", "005930", "OPEN_POSITION"),
    _entry("KR", "000660", "ENTRY_NEAR_CANDIDATE", 1),
    _entry("KR", "035720", "ENTRY_NEAR_CANDIDATE", 2),     # observing: not in the set
    _entry("KR", "068270", "PENDING_ENTRY", 1),
    _entry("KR", "005380", "PENDING_ORDER"),
    _entry("US", "AAPL", "OPEN_POSITION"),
    _entry("US", "MSFT", "STARTER_ENTRY", 1),
)


def _write(path: Path, doc: dict) -> Path:
    path.write_text(json.dumps(doc), encoding="utf-8")
    return path


def test_the_set_is_the_core_claims_and_the_ready_candidates_per_market() -> None:
    doc = _doc(RUN, *WORLD)
    assert targets_of([doc], "KR") == ["000660", "005380", "005930", "068270"]
    assert core_targets_of([doc], "KR") == ["005380", "005930", "068270"]
    assert targets_of([doc], "US") == ["AAPL", "MSFT"]
    assert core_targets_of([doc], "US") == ["AAPL"]
    with pytest.raises(ValueError):
        targets_of([{"schema": "other"}], "KR")


def test_documents_are_read_with_their_as_of_and_a_stale_one_is_followed_and_said(tmp_path: Path) -> None:
    fresh = _write(tmp_path / "a.json", _doc(RUN - 10 * 1_000_000_000, *WORLD[:3]))
    stale = _write(tmp_path / "b.json", _doc(RUN - 3_600 * 1_000_000_000, *WORLD[3:]))
    demand = read_hot_demand([fresh, stale], now_ns=RUN)
    assert demand.sources == (str(fresh), str(stale))
    assert demand.produced_at_ns == (RUN - 10 * 1_000_000_000, RUN - 3_600 * 1_000_000_000)
    assert demand.as_of_ns == RUN - 10 * 1_000_000_000
    assert demand.as_of_utc == "2026-10-14T00:59:50+00:00"
    # The stale document's claims are still the set (open positions keep their protection).
    assert demand.targets("KR") == ["000660", "005380", "005930", "068270"]
    assert demand.core("US") == ["AAPL"]
    [note] = demand.notes
    assert str(stale) in note and "stale hot demand — following the last set" in note
    assert "2026-10-14T00:00:00+00:00" in note
    assert "produced_at 2026-10-14T00:59:50+00:00" in demand.describe()
    undated = read_hot_demand([_write(tmp_path / "c.json", _doc(None, *WORLD))], now_ns=RUN)
    assert undated.as_of_ns is None and len(undated.notes) == 1


def test_an_unreadable_or_foreign_document_is_an_error_naming_it(tmp_path: Path) -> None:
    missing = tmp_path / "absent.json"
    with pytest.raises(HotDemandError, match="hot demand unreadable"):
        read_hot_demand([missing], now_ns=RUN)
    foreign = _write(tmp_path / "other.json", {"schema": "stockbot_universe.v1", "members": []})
    with pytest.raises(HotDemandError, match=r"other\.json: not a hot_demand\.v1 document"):
        read_hot_demand([foreign], now_ns=RUN)
    assert read_hot_demand([], now_ns=RUN).targets("KR") == []
