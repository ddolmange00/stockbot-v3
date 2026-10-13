"""The three partition reads that stopped turning whole partitions into Python dicts (lead 46 2026-10-13 memory
inventory #8) return what the originals returned — offline, temporary lakes, each original kept here verbatim as the
oracle:

* ``analysis_universe.lake_recent_instruments`` → ``stockcore.bars_instruments`` (the instrument set of the last two
  D1 month partitions; one stated difference: a month with a quarantined file is skipped whole);
* ``ingest_benchmarks._committed_view`` → ``stockcore.bars_benchmark_view`` (the benchmark rows' (ts, revision,
  source) and the other instruments' label ts — the session dates stay Python's);
* ``backfill_kr_values.held_values`` → ``stockcore.lake_rows_key_set`` (the (ticker, session ISO) key set).
"""

from __future__ import annotations

import importlib.util
import sys
from datetime import date, datetime, timedelta, timezone
from decimal import Decimal
from pathlib import Path

import pytest

_REPO = Path(__file__).resolve().parents[2]
for extra in (_REPO / "python", _REPO / "tests" / "unit"):
    if str(extra) not in sys.path:
        sys.path.insert(0, str(extra))

stockcore = pytest.importorskip("stockcore")

from _kr_lake import open_ns, seed_kr_d1  # noqa: E402
from stockbot_io.jobs import _open_commit as oc  # noqa: E402
from stockbot_io.jobs import ingest_bars  # noqa: E402
from stockbot_io.jobs import ingest_benchmarks as ib  # noqa: E402
from stockbot_io.normalize.bars import bars_row  # noqa: E402

KST = timezone(timedelta(hours=9))
#: The D1 rows' availability (after every seeded session).
PIT = int(datetime(2026, 10, 14, 18, 0, tzinfo=KST).timestamp()) * 1_000_000_000


def _load(name: str, path: Path):
    if str(path.parent) not in sys.path:
        sys.path.insert(0, str(path.parent))
    spec = importlib.util.spec_from_file_location(name, path)
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    sys.modules[name] = module
    spec.loader.exec_module(module)
    return module


def _bar(day: str, close: float) -> list:
    return [day, close, close, close, close, 1_000]


# ── (a) analysis_universe.lake_recent_instruments ──────────────────────────


def _original_lake_recent_instruments(lake_root: Path, market: str, today: date) -> set[str]:
    found: set[str] = set()
    for first in (today.replace(day=1), (today.replace(day=1) - timedelta(days=1)).replace(day=1)):
        try:
            outcome = stockcore.lake_read_bars(str(lake_root), market, "D1", first.isoformat())
        except (RuntimeError, ValueError, OSError):
            continue
        found.update(str(row["instrument_id"]) for row in outcome["rows"])
    return found


@pytest.mark.skipif(
    not hasattr(stockcore, "bars_instruments"),
    reason="stockcore without bars_instruments (an older wheel)",
)
def test_lake_recent_instruments(tmp_path: Path) -> None:
    au = _load(
        "analysis_universe_under_test",
        _REPO / "scripts" / "ops" / "data_jobs" / "analysis_universe.py",
    )
    lake = tmp_path / "lake" / "canonical"
    seed_kr_d1(lake, {
        "005930": [_bar("20260930", 70_000), _bar("20261001", 71_000)],
        "000660": [_bar("20260915", 200_000)],
        "0001": [_bar("20261002", 2_500)],
        "123456": [_bar("20260803", 1_000)],  # three months back: not read
    }, pit_ns=PIT)  # fmt: skip
    for today in (date(2026, 10, 14), date(2026, 9, 2), date(2026, 12, 5)):
        want = _original_lake_recent_instruments(lake, "KR", today)
        assert au.lake_recent_instruments(lake, "KR", today) == want, today
    assert _original_lake_recent_instruments(lake, "KR", date(2026, 10, 14)) == {
        "005930",
        "000660",
        "0001",
    }


# ── (b) ingest_benchmarks._committed_view ──────────────────────────────────


def _original_committed_view(
    lake_root: Path, market: str, partition: str, date_iso: str, instrument_id: str
):
    """The original `_committed_view` + `_CommittedView`, returning (held, labels)."""
    held: dict[str, str] = {}
    labels: dict[str, set[int]] = {}
    if stockcore.lake_current_generation(str(lake_root), "bars", partition) is None:
        return held, labels
    outcome = stockcore.lake_read_bars(str(lake_root), market, "D1", date_iso)
    assert not outcome["quarantined"]
    revision: dict[str, int] = {}
    for row in outcome["rows"]:
        day = ib._session_date(market, int(row["ts_ns"]))
        if row["instrument_id"] == instrument_id:
            if int(row["revision"]) >= revision.get(day, -1):
                revision[day] = int(row["revision"])
                held[day] = str(row["source_id"])
        else:
            labels.setdefault(day, set()).add(int(row["ts_ns"]))
    return held, labels


@pytest.mark.skipif(
    not hasattr(stockcore, "bars_benchmark_view"),
    reason="stockcore without bars_benchmark_view (an older wheel)",
)
def test_benchmark_committed_view(tmp_path: Path) -> None:
    lake = tmp_path / "lake" / "canonical"
    seed_kr_d1(lake, {
        "0001": [_bar("20260901", 2_500), _bar("20260902", 2_510)],
        "005930": [_bar("20260901", 70_000), _bar("20260903", 70_500)],
        "000660": [_bar("20260903", 200_000)],
    }, pit_ns=PIT)  # fmt: skip
    # the benchmark's 09-02 bar restated (the next revision of the same bar)
    seed_kr_d1(
        lake,
        {"0001": [_bar("20260902", 2_520)], "005930": [_bar("20260904", 71_000)]},
        pit_ns=PIT + 1,
    )
    # a benchmark session from another source (a different source never restates a committed bar)
    _commit_bar(lake, "0001", "20260907", Decimal("2530"), source_id="kis_index", pit_ns=PIT + 2)
    for date_iso in ("2026-09-15", "2026-10-15"):  # committed / not committed
        partition = ib.bars_partition("KR", "D1", date_iso)
        held, labels = _original_committed_view(lake, "KR", partition, date_iso, "0001")
        view = ib._committed_view(lake, "KR", partition, date_iso, "0001")
        assert view.held == held, date_iso
        assert view.labels == labels, date_iso
    held, _ = _original_committed_view(
        lake, "KR", ib.bars_partition("KR", "D1", "2026-09-15"), "2026-09-15", "0001"
    )
    assert held == {
        "2026-09-01": "krx_openapi",
        "2026-09-02": "krx_openapi",
        "2026-09-07": "kis_index",
    }


def _commit_bar(
    lake: Path, instrument: str, day: str, close: Decimal, *, source_id: str, pit_ns: int
) -> None:
    """One D1 bar of ``source_id`` into its month partition (``bars_snapshot`` merges it onto the committed rows)."""
    row = bars_row(
        instrument_id=instrument, market="KR", ts_ns=open_ns(day), prices=dict.fromkeys(("open", "high", "low", "close"), close),
        volume=1_000, turnover=None, pit_available_at_ns=pit_ns, quality="HEALTHY", source_id=source_id,
    )  # fmt: skip
    iso = f"{day[:4]}-{day[4:6]}-{day[6:]}"
    current = stockcore.lake_current_generation(
        str(lake), "bars", ib.bars_partition("KR", "D1", iso)
    )
    snapshot = stockcore.bars_snapshot(
        str(lake), "KR", "D1", iso, [row], [f"test:{source_id}:{day}"], current, day_ts=open_ns(day),
        id_scheme=ingest_bars.ID_SCHEME_RAW, coverage=None, statuses=[], extra_markers=[],
    )  # fmt: skip
    assert snapshot["expected_prev"] is not None
    stockcore.lake_commit_bars(
        str(lake), "KR", "D1", iso, snapshot["rows"], writer_id="tests.lake_key_reads",
        source_revisions=snapshot["source_revisions"], expected_prev=snapshot["expected_prev"],
    )  # fmt: skip


# ── (c) backfill_kr_values.held_values ─────────────────────────────────────


def _original_held_values(writer, lake_root: Path, days) -> set[tuple[str, str]]:
    held: set[tuple[str, str]] = set()
    for partition in sorted({writer.partition_of(day) for day in days}):
        current = stockcore.lake_current_generation(str(lake_root), writer.DATASET, partition)
        if current is None:
            continue
        read = stockcore.lake_read_rows(str(lake_root), writer.DATASET, partition)
        assert not read["quarantined"] and read["generation"] == current
        for row in read["rows"]:
            if row["metric_id"] == writer.METRIC:
                held.add((str(row["instrument_id"]), str(row["session_date"])))
    return held


def _value(
    writer, ticker: str, day: str, raw: int, *, revision: int = 0, supersedes: str | None = None
) -> dict:
    close = int(datetime.fromisoformat(f"{day}T15:30:00+09:00").timestamp()) * 1_000_000_000
    row = {
        "value_id": "", "market": "KR", "instrument_id": ticker, "id_scheme": writer.ID_SCHEME,
        "permanent_id": None, "session_date": day, "metric_id": writer.METRIC,
        "source_metric_id": writer.SOURCE_METRIC, "value_raw": raw, "value_scale": 0,
        "currency": writer.CURRENCY, "basis": writer.BASIS, "volume": 1_000, "source_id": "krx_openapi",
        "source_revision": f"test:{day}", "occurred_at_ns": close, "available_at_ns": close + 3_600 * 10**9,
        "ingested_at_ns": close + 3_600 * 10**9 + revision, "quality": "HEALTHY", "revision": revision,
        "supersedes": supersedes,
    }  # fmt: skip
    row["value_id"] = oc.daily_value_id(row)
    return row


@pytest.mark.skipif(
    not hasattr(stockcore, "lake_rows_key_set"),
    reason="stockcore without lake_rows_key_set (an older wheel)",
)
def test_held_values(tmp_path: Path) -> None:
    writer = _load(
        "backfill_kr_values_keys_under_test", _REPO / "scripts" / "ops" / "backfill_kr_values.py"
    )
    lake = tmp_path / "lake"
    first = _value(writer, "005930", "2026-08-28", 1_000)
    rows = [
        first,
        _value(writer, "005930", "2026-08-31", 2_000),
        _value(writer, "247540", "2026-08-31", 3_000),
        _value(writer, "000660", "2026-09-01", 4_000),
        _value(
            writer, "005930", "2026-08-28", 1_001, revision=1, supersedes=first["value_id"]
        ),  # same key twice
    ]
    partition = writer.partition_of("2026-08-31")
    stockcore.lake_commit_rows(str(lake), "daily_values", partition, rows, writer_id="test",
                               source_revisions=["test"], expected_prev=0)  # fmt: skip
    for days in (["2026-08-31"], ["2025-12-30"], ["2025-12-30", "2026-09-01"]):
        want = _original_held_values(writer, lake, days)
        assert writer.held_values(lake, days) == want, days
    assert _original_held_values(writer, lake, ["2026-08-31"]) == {
        ("005930", "2026-08-28"), ("005930", "2026-08-31"), ("247540", "2026-08-31"), ("000660", "2026-09-01"),
    }  # fmt: skip
