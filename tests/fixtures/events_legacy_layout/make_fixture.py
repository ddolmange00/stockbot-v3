"""Regenerates ``lake/canonical/events`` in this folder: an ``events.v1`` lake in the layout **before DAT-24c**
(``market=<M>/period=<YYYY>``, every source of a market-year in one partition).

The current ``stockcore`` refuses that layout at commit (``validate_partition`` wants ``market/source/period``), so
this only runs against a stockcore built before DAT-24c — it is how the committed fixture was made (2026-10-03,
the .venv binary of 455db058), kept so the bytes can be explained, not something the tests call. Rows are fictional.

    .venv/Scripts/python.exe tests/fixtures/events_legacy_layout/make_fixture.py
"""

from __future__ import annotations

import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parents[2] / "python"))

import stockcore  # noqa: E402
from stockbot_io.normalize.events import event_id_of, event_row  # noqa: E402

ROOT = HERE / "lake" / "canonical"
NS = 1_000_000_000


def row(source, event_id, kind, instrument, payload, *, at_ns=None, day=None):
    return event_row(
        source_id=source,
        source_event_id=event_id,
        event_kind=kind,
        source_event_kind=f"FIXTURE:{kind}",
        instrument_id=instrument,
        payload=payload,
        ingested_at_ns=(at_ns or 1_791_000_000 * NS) + NS,
        available_at_ns=at_ns,
        available_date=day,
    )


def commit(partition, rows, prev=0):
    stockcore.lake_commit_rows(
        str(ROOT),
        "events",
        partition,
        rows,
        writer_id="fixture.events_legacy_layout",
        source_revisions=[f"fixture:{partition}"],
        expected_prev=prev,
    )


def main() -> None:
    if stockcore.lake_current_generation(str(ROOT), "events", "market=US/period=2025") is not None:
        raise SystemExit(f"{ROOT} already has the fixture — remove it first")
    original = row(
        "massive_ca", "split:FICT1", "CORPORATE_ACTION", "US-000000015", {"ratio": "4:1"},
        at_ns=1_767_052_800 * NS,  # 2025-12-30
    )  # fmt: skip
    commit("market=US/period=2025", [original])
    corrected = row(
        "massive_ca", "split:FICT1", "CORPORATE_ACTION", "US-000000015", {"ratio": "5:1"},
        at_ns=1_767_571_200 * NS,  # 2026-01-05 — a correction filed in the next year's partition
    )  # fmt: skip
    corrected.update(
        revision=1,
        supersedes=original["event_id"],
        event_id=event_id_of("massive_ca", "split:FICT1", "CORPORATE_ACTION", 1),
    )
    estimate = row(
        "alpha_vantage", "EARNINGS_ESTIMATES:AAPL", "EARNINGS_ESTIMATE_SNAPSHOT", "US-000000015",
        {"symbol": "AAPL", "eps": "2.10"}, at_ns=1_791_000_000 * NS,
    )  # fmt: skip
    insider = row(
        "luxalgo_mt", "form4:FICT", "INSIDER_TRANSACTION", "US-000000016", {"code": "P"},
        at_ns=1_790_900_000 * NS,
    )  # fmt: skip
    commit("market=US/period=2026", [corrected, estimate, insider])
    fed = row(
        "luxalgo_mt", "fed:FICT", "FED_COMMUNICATION", "US-000000016", {"type": "speech"},
        at_ns=1_790_800_000 * NS,
    )  # fmt: skip
    fed["instrument_id"] = None
    commit("market=GLOBAL/period=2026", [fed])
    dart = row(
        "dart_ds005", "20260310000123", "MAJOR_REPORT", "KR-000000335", {"report_nm": "무상증자결정"},
        day="2026-03-10",
    )  # fmt: skip
    vi = row(
        "kis_vi", "FHPST01390000:fict", "VI_TRIGGER", "KR-000000044", {"vi_kind": "1"},
        at_ns=1_788_220_800 * NS,
    )  # fmt: skip
    commit("market=KR/period=2026", [dart, vi])


if __name__ == "__main__":
    main()
