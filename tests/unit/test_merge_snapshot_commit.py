"""`stockcore.merge_snapshot_commit` writes what the original commit paths wrote — offline, two temporary lakes, the
original path as the oracle: `lake_read_rows` → the kernel merge binding over dicts (`normalize.events.merge_events`,
`ingest_events.merge_rows`, `ingest_fundamentals.merge_rows`) → `lake_commit_rows`.

Fixed contracts, per rule and step (new rows, a resend, a restatement, a held regression, a replay with conflicting
content, an older filing): the same next generation read back row for row (rows, generation, lineage), the same
appended rows, the same merge counts and lines, the same refusal (class and text), and no generation when nothing is
appended — except the DART rule's unchanged replay, which both paths commit as the retry of the current generation.
"""

from __future__ import annotations

import json
import sys
from datetime import datetime, timedelta, timezone
from operator import itemgetter
from pathlib import Path
from typing import Any

import httpx
import pytest

_REPO = Path(__file__).resolve().parents[2]
if str(_REPO / "python") not in sys.path:
    sys.path.insert(0, str(_REPO / "python"))

stockcore = pytest.importorskip("stockcore")
if not hasattr(stockcore, "merge_snapshot_commit"):
    pytest.skip("stockcore without merge_snapshot_commit (an older wheel)", allow_module_level=True)

from stockbot_io import events_layout  # noqa: E402
from stockbot_io.jobs import ingest_events, ingest_fundamentals  # noqa: E402
from stockbot_io.jobs import migrate_events_layout as migrate  # noqa: E402
from stockbot_io.normalize.events import event_row, merge_events, regress_policy  # noqa: E402
from stockbot_io.providers.base import RawRequest  # noqa: E402
from stockbot_io.providers.kr import dart_major_reports as dart  # noqa: E402
from stockbot_io.providers.kr.dart_fundamentals import DartFundamentalsProvider  # noqa: E402

KST = timezone(timedelta(hours=9))
#: 2026-10-02 19:30 KST — after the DART receipt day's session (the kr_events tests' run instant).
RUN = int(datetime(2026, 10, 2, 19, 30, tzinfo=KST).timestamp()) * 1_000_000_000


def _read(lake: Path, dataset: str, partition: str) -> dict[str, Any] | None:
    if stockcore.lake_current_generation(str(lake), dataset, partition) is None:
        return None
    read = stockcore.lake_read_rows(str(lake), dataset, partition)
    assert not read["quarantined"]
    return {
        "rows": read["rows"],
        "generation": read["generation"],
        "source_revisions": read["source_revisions"],
    }


def _oracle(lake: Path, dataset: str, partition: str, incoming: list[dict], revisions: list[str], merge,
            *, verify_unchanged: bool = False):  # fmt: skip
    """The original path. ``merge(existing, incoming) -> (snapshot, added rows, extra)``."""
    current = stockcore.lake_current_generation(str(lake), dataset, partition)
    existing, held = [], []
    if current is not None:
        read = stockcore.lake_read_rows(str(lake), dataset, partition)
        assert not read["quarantined"] and read["generation"] == current
        existing, held = read["rows"], list(read["source_revisions"])
    snapshot, added, extra = merge(existing, [dict(r) for r in incoming])
    generation = None
    if added or verify_unchanged:
        expected = (current or 0) if added else (current or 1) - 1
        result = stockcore.lake_commit_rows(str(lake), dataset, partition, snapshot, writer_id="test",
                                            source_revisions=sorted(set(revisions) | set(held)),
                                            expected_prev=expected)  # fmt: skip
        generation = int(result["generation"])
    return added, extra, generation


def _binding(
    lake: Path,
    dataset: str,
    partition: str,
    incoming: list[dict],
    revisions: list[str],
    rule: str,
    **kw,
):
    done = stockcore.merge_snapshot_commit(str(lake), dataset, partition, [dict(r) for r in incoming], revisions,
                                           rule=rule, writer_id="test", **kw)  # fmt: skip
    commit = done["commit"]
    return done, None if commit is None else int(commit["generation"])


def _same_outcome(tmp_path: Path, dataset: str, partition: str, n: int) -> None:
    a = _read(tmp_path / "a", dataset, partition)
    b = _read(tmp_path / "b", dataset, partition)
    assert b == a, (dataset, n)


# ── events (normalize.events.merge_events) ─────────────────────────────────


def _dart_event(event: str, detail: list | None, *, at: int = RUN) -> dict[str, Any]:
    return event_row(
        source_id="dart_ds005", source_event_id=event, event_kind="MAJOR_REPORT", source_event_kind="DS005:piicDecsn",
        instrument_id="KR-000000001", payload={"detail": detail, "detail_status": "PRESENT" if detail else "MISSING"},
        ingested_at_ns=at, available_date="2026-10-02",
    )  # fmt: skip


def _events_parity(tmp_path: Path, steps: list[list[dict]], regresses) -> None:
    partition = events_layout.partition_of(steps[0][0])
    policy = regress_policy(regresses)

    def merge(existing, rows):
        merged = merge_events(existing, rows, regresses=regresses)
        return merged.snapshot, merged.added, (merged.reobserved, merged.revised, merged.held)

    for n, incoming in enumerate(steps):
        assert all(events_layout.partition_of(r) == partition for r in incoming)
        revisions = [f"step-{n}"]
        added_py, extra_py, generation_py = _oracle(
            tmp_path / "a", "events", partition, incoming, revisions, merge
        )
        done, generation_rs = _binding(tmp_path / "b", "events", partition, incoming, revisions, "events",
                                       regress=policy)  # fmt: skip
        assert list(done["added"]) == added_py, n
        assert (done["reobserved"], list(done["revised"]), list(done["held"])) == extra_py, n
        assert generation_rs == generation_py, n
        _same_outcome(tmp_path, "events", partition, n)


def test_events_with_the_dart_regress_policy(tmp_path: Path) -> None:
    _events_parity(tmp_path, [
        [_dart_event("20261002000101", None), _dart_event("20261002000202", None)],
        [_dart_event("20261002000101", None, at=RUN + 1)],                     # resend
        [_dart_event("20261002000101", [{"x": "1"}], at=RUN + 2)],             # details arrive: revision 1
        [_dart_event("20261002000101", None, at=RUN + 3),                      # details gone: held
         _dart_event("20261002000303", [{"y": "2"}], at=RUN + 3)],             # + new
    ], dart.regresses)  # fmt: skip


def test_events_without_a_policy(tmp_path: Path) -> None:
    _events_parity(tmp_path, [
        [_dart_event("20261002000101", None)],
        [_dart_event("20261002000101", [{"x": "1"}], at=RUN + 1)],             # revision 1
        [_dart_event("20261002000101", None, at=RUN + 2)],                     # no policy: revision 2
        [_dart_event("20261002000101", None, at=RUN + 3)],                     # resend of revision 2
    ], None)  # fmt: skip


def test_events_dry_run_writes_nothing(tmp_path: Path) -> None:
    row = _dart_event("20261002000101", None)
    partition = events_layout.partition_of(row)
    done = stockcore.merge_snapshot_commit(str(tmp_path / "b"), "events", partition, [row], ["r"], rule="events",
                                           writer_id="test", write=False)  # fmt: skip
    assert done["commit"] is None and [r["event_id"] for r in done["added"]] == [row["event_id"]]
    assert stockcore.lake_current_generation(str(tmp_path / "b"), "events", partition) is None


# ── SEC events (ingest_events.merge_rows — immutable) ──────────────────────

#: 2026-04-03 16:05 UTC.
SEC_AT = 1_775_232_300_000_000_000


def _sec_event(
    accession: str, *, at: int = SEC_AT, ingested: int | None = None, item: str = "2.02"
) -> dict:
    return event_row(
        source_id="sec_edgar", source_event_id=accession, event_kind="MATERIAL_EVENT", source_event_kind=f"8-K:{item}",
        instrument_id="US-000000123", payload={"form": "8-K", "items": [item], "accession": accession},
        ingested_at_ns=at + 60_000_000_000 if ingested is None else ingested, available_at_ns=at,
    )  # fmt: skip


def _immutable_merge(existing, rows):
    snapshot, count = ingest_events.merge_rows(existing, rows)
    added = [
        row for row in rows if any(row is kept for kept in snapshot)
    ]  # the caller's own objects
    assert len(added) == count
    return snapshot, added, None


def test_sec_events_immutable(tmp_path: Path) -> None:
    first = [_sec_event("0099999999-26-000001"), _sec_event("0099999999-26-000002", at=SEC_AT - 5)]
    partition = events_layout.partition_of(first[0])
    steps = [
        first,
        [
            _sec_event("0099999999-26-000001", ingested=SEC_AT + 120_000_000_000)
        ],  # replay: receipt time differs only
        [_sec_event("0099999999-26-000003", at=SEC_AT + 7), _sec_event("0099999999-26-000001")],
    ]
    for n, incoming in enumerate(steps):
        revisions = [f"sec:submissions:{n}"]
        added_py, _, generation_py = _oracle(tmp_path / "a", "events", partition, incoming, revisions,
                                             _immutable_merge)  # fmt: skip
        done, generation_rs = _binding(
            tmp_path / "b", "events", partition, incoming, revisions, "immutable_events"
        )
        assert list(done["added"]) == added_py, n
        assert generation_rs == generation_py, n
        _same_outcome(tmp_path, "events", partition, n)
    conflicting = [_sec_event("0099999999-26-000002", at=SEC_AT - 5, item="8.01")]
    with pytest.raises(RuntimeError) as old:
        _oracle(tmp_path / "a", "events", partition, conflicting, ["x"], _immutable_merge)
    with pytest.raises(RuntimeError) as new:
        _binding(tmp_path / "b", "events", partition, conflicting, ["x"], "immutable_events")
    assert str(new.value) == str(old.value)
    _same_outcome(tmp_path, "events", partition, len(steps))


# ── the events layout migration (migrate_events_layout.plan_target) ────────


def _relayout_merge(existing, rows):
    add = migrate.plan_target(existing, rows)
    return sorted([*existing, *add], key=migrate.snapshot_order), add, None


def test_events_relayout(tmp_path: Path) -> None:
    """Rows move verbatim keyed by ``event_id``: a revision 1 of an event already moved is a new row (the immutable
    rule would refuse it), a row already there is skipped, another row under a held id is the original's refusal."""
    first = [_dart_event("20261002000101", None), _dart_event("20261002000202", None)]
    revised = merge_events(
        [first[0]], [_dart_event("20261002000101", [{"x": "1"}], at=RUN + 1)]
    ).added
    assert [r["revision"] for r in revised] == [1]
    later = _dart_event("20261002000303", None, at=RUN + 2)
    partition = events_layout.partition_of(first[0])
    # The migration's input is a legacy partition's rows as `lake_read_rows` hands them.
    legacy = tmp_path / "legacy"
    stockcore.lake_commit_rows(str(legacy), "events", partition, [*first, *revised, later], writer_id="test",
                               source_revisions=["legacy"], expected_prev=0)  # fmt: skip
    read = {
        r["event_id"]: r for r in stockcore.lake_read_rows(str(legacy), "events", partition)["rows"]
    }
    first, revised, later = (
        [read[r["event_id"]] for r in first],
        [read[revised[0]["event_id"]]],
        read[later["event_id"]],
    )
    steps = [
        first,
        [*first, *revised],   # the legacy partition grew by r1
        [*revised, later],    # r1 there already + a new event
    ]  # fmt: skip
    for n, incoming in enumerate(steps):
        assert all(events_layout.partition_of(r) == partition for r in incoming)
        revisions = [f"events_layout_migration:v1:step-{n}"]
        added_py, _, generation_py = _oracle(tmp_path / "a", "events", partition, incoming, revisions,
                                             _relayout_merge)  # fmt: skip
        done, generation_rs = _binding(
            tmp_path / "b", "events", partition, incoming, revisions, "events_relayout"
        )
        assert list(done["added"]) == added_py, n
        assert generation_rs == generation_py, n
        _same_outcome(tmp_path, "events", partition, n)
    conflicting = [
        dict(first[1], ingested_at_ns=RUN + 9)
    ]  # the same event_id, another receipt instant
    with pytest.raises(ValueError) as old:
        _oracle(tmp_path / "a", "events", partition, conflicting, ["x"], _relayout_merge)
    with pytest.raises(ValueError) as new:
        _binding(tmp_path / "b", "events", partition, conflicting, ["x"], "events_relayout")
    assert str(new.value) == str(old.value)
    assert "다른 내용으로 있다" in str(new.value)
    _same_outcome(tmp_path, "events", partition, len(steps))


# ── DART fundamentals (ingest_fundamentals.merge_rows) ─────────────────────

DART_NOW = 1_800_000_000_000_000_000
DART_BODY = Path(__file__).parent / "fixtures/stockbot_io/dart_fnltt_sample.json"


@pytest.fixture
def dart_rows(monkeypatch):
    def resolve(root, market, symbols, *, provider, at_ns):
        return [{"symbol": "999999", "status": "RESOLVED", "instrument_id": "KR-000000123"}]

    monkeypatch.setattr(stockcore, "symbol_resolve", resolve)

    def rows(body: dict, at: int) -> list[dict]:
        def respond(request):
            return httpx.Response(200, json=body)

        with httpx.Client(transport=httpx.MockTransport(respond)) as client:
            provider = DartFundamentalsProvider(
                "fictional-secret-key", client, corp_code="00999999", bsns_year="2025", reprt_code="11011",
                symbol_master="fictional-symbol-master", now_ns=lambda: at,
            )  # fmt: skip
            return provider.normalize(provider.fetch(RawRequest("KR", "2025-12-31")))

    return rows


def _dart_merge(existing, rows):
    snapshot, count = ingest_fundamentals.merge_rows(existing, rows)
    held = {id(row) for row in existing}
    added = [row for row in snapshot if id(row) not in held]  # copies, in snapshot order
    assert len(added) == count
    return snapshot, added, None


def test_dart_fundamentals(tmp_path: Path, dart_rows) -> None:
    body = json.loads(DART_BODY.read_text(encoding="utf-8"))
    changed = json.loads(json.dumps(body))
    changed["list"][0]["thstrm_amount"] = "123,456,790"
    partition = stockcore.canonical_partition("fundamentals", "2025-12-31", market="KR")
    steps = [
        dart_rows(body, DART_NOW),
        dart_rows(body, DART_NOW + 1),  # replay: nothing new, the current generation verified
        dart_rows(changed, DART_NOW + 2),  # a new filing payload: every fact's next revision
        dart_rows(body, DART_NOW + 3),  # the first payload again: replays, verified
    ]
    for n, incoming in enumerate(steps):
        revisions = sorted({row["source_revision"] for row in incoming})
        added_py, _, generation_py = _oracle(tmp_path / "a", "fundamentals", partition, incoming, revisions,
                                             _dart_merge, verify_unchanged=True)  # fmt: skip
        done, generation_rs = _binding(tmp_path / "b", "fundamentals", partition, incoming, revisions,
                                       "dart_fundamentals", verify_unchanged=True)  # fmt: skip
        assert sorted(done["added"], key=itemgetter("fact_id")) == sorted(
            added_py, key=itemgetter("fact_id")
        ), n
        assert generation_rs == generation_py, n
        _same_outcome(tmp_path, "fundamentals", partition, n)

    conflicting = [dict(row) for row in steps[0]]
    conflicting[0]["value_raw"] += 1  # same source revision, other content
    older = [
        dict(row, source_revision="dart:older", available_date="2026-01-02") for row in steps[0][:1]
    ]
    for rows, text in ((conflicting, "conflicting content"), (older, "older filing")):
        revisions = sorted({row["source_revision"] for row in rows})
        with pytest.raises(RuntimeError, match=text) as old:
            _oracle(
                tmp_path / "a",
                "fundamentals",
                partition,
                rows,
                revisions,
                _dart_merge,
                verify_unchanged=True,
            )
        with pytest.raises(RuntimeError) as new:
            _binding(tmp_path / "b", "fundamentals", partition, rows, revisions, "dart_fundamentals",
                     verify_unchanged=True)  # fmt: skip
        assert str(new.value) == str(old.value)
    _same_outcome(tmp_path, "fundamentals", partition, len(steps))


def test_rule_and_dataset_must_agree(tmp_path: Path) -> None:
    partition = stockcore.canonical_partition("fundamentals", "2025-12-31", market="KR")
    with pytest.raises(ValueError):
        stockcore.merge_snapshot_commit(str(tmp_path), "fundamentals", partition, [], [], rule="events",
                                        writer_id="test")  # fmt: skip
    with pytest.raises(ValueError):
        stockcore.merge_snapshot_commit(str(tmp_path), "fundamentals", partition, [], [], rule="dart_fundamentals",
                                        writer_id="test", regress="dart_detail_status")  # fmt: skip
