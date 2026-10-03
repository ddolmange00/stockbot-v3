"""A small KR lake for the readers that replaced the per-date JSON ledger (offline, ``tmp_path``).

``seed_kr_d1`` commits KRX-board-style daily rows the way the board ingest does — one cumulative snapshot
per month partition (``ingest_bars.snapshot_for_commit``) with a ``coverage:D1:<day>:krx_openapi:ALL``
marker per collected session. ``seed_kr_reference`` stages ``instrument_reference`` rows in the collector's
SQLite file and commits them through ``stockcore.analysis_reference_ingest`` (the ``stock-analysis ingest``
reference half). ``fixture`` loads ``rust/stock-data/tests/fixtures/kr_breadth_parity.json`` — the KR
breadth of the JSON-ledger path recorded from the Python originals (``gen_kr_breadth_parity.py``, FROZEN).
"""

from __future__ import annotations

import json
import sys
from collections.abc import Iterable, Mapping
from datetime import UTC, datetime
from decimal import Decimal
from pathlib import Path
from typing import Any

_REPO = Path(__file__).resolve().parents[2]
if str(_REPO / "python") not in sys.path:
    sys.path.insert(0, str(_REPO / "python"))

import stockcore  # noqa: E402
from stockbot_io.jobs import ingest_bars  # noqa: E402
from stockbot_io.normalize.bars import (  # noqa: E402
    COVERAGE_SCOPE_ALL,
    bars_row,
    coverage_marker,
)

KRX_SOURCE = "krx_openapi"
FIXTURE = _REPO / "rust" / "stock-data" / "tests" / "fixtures" / "kr_breadth_parity.json"


def fixture() -> dict[str, Any]:
    return json.loads(FIXTURE.read_text(encoding="utf-8"))


def iso(day: str) -> str:
    return f"{day[:4]}-{day[4:6]}-{day[6:]}"


def _px(value: float | Decimal) -> Decimal:
    """A price as the exact decimal it is written with, to 4 places (whole won stays whole)."""
    d = value if isinstance(value, Decimal) else Decimal(repr(round(float(value), 4)))
    return d.quantize(Decimal(1)) if d == d.to_integral_value() else d.normalize()


def open_ns(day: str) -> int:
    """09:00 KST of ``YYYYMMDD`` (the regular open) — computed, not looked up: the parity fixture's
    sessions are weekdays, and one of them (2026-06-03, a local election) is no XKRX session."""
    return int(datetime(int(day[:4]), int(day[4:6]), int(day[6:]), tzinfo=UTC).timestamp()) * 1_000_000_000


def seed_kr_d1(
    lake_root: Path,
    bars: Mapping[str, Iterable[list]],
    *,
    pit_ns: int,
    covered: Iterable[str] | None = None,
    turnover: bool = True,
) -> None:
    """Commit ``{symbol: [[YYYYMMDD, o, h, l, c, v(, traded value)], ...]}`` into KR ``D1`` (prices to 4
    decimals).

    ``covered`` = the sessions (``YYYYMMDD``) that get a board ``coverage:`` marker (default: every session
    with a row). ``turnover`` = store ``close × volume`` as the traded value (else NULL) when a row does
    not state its own (a 7th element; ``None`` = NULL).
    """
    by_day: dict[str, list[tuple[str, list]]] = {}
    for symbol, rows in bars.items():
        for row in rows:
            by_day.setdefault(row[0], []).append((symbol, row))
    days = sorted(by_day)
    marked = set(days if covered is None else covered)
    by_month: dict[str, list[str]] = {}
    for day in days:
        by_month.setdefault(day[:6], []).append(day)
    for group in by_month.values():
        rows_out = []
        markers = []
        for day in group:
            for symbol, row in sorted(by_day[day]):
                _, o, h, low, c, v = row[:6]
                explicit = len(row) > 6
                rows_out.append(
                    bars_row(
                        instrument_id=symbol,
                        market="KR",
                        ts_ns=open_ns(day),
                        prices={
                            "open": _px(o),
                            "high": _px(h),
                            "low": _px(low),
                            "close": _px(c),
                        },
                        volume=int(v),
                        turnover=(
                            (None if row[6] is None else _px(row[6])) if explicit
                            else (_px(_px(c) * int(v)) if turnover else None)
                        ),
                        pit_available_at_ns=pit_ns,
                        quality="HEALTHY",
                        source_id=KRX_SOURCE,
                    )
                )
            if day in marked:
                markers.append(coverage_marker("D1", iso(day), KRX_SOURCE, COVERAGE_SCOPE_ALL))
        partition = ingest_bars.bars_partition("KR", "D1", iso(group[0]))
        current = stockcore.lake_current_generation(str(lake_root), "bars", partition)
        # ``ingest_bars.snapshot_for_commit`` without its calendar lookup: fixture days are not all
        # XKRX sessions (the breadth parity fixture's 2026-06-03; synthetic weekend days).
        snapshot = stockcore.bars_snapshot(
            str(lake_root), "KR", "D1", iso(group[-1]), rows_out,
            [f"test:{KRX_SOURCE}:{group[0]}"], current, day_ts=open_ns(group[-1]),
            id_scheme=ingest_bars.ID_SCHEME_RAW, coverage=None, statuses=[], extra_markers=markers,
        )
        if snapshot["expected_prev"] is None:
            continue
        stockcore.lake_commit_bars(
            str(lake_root), "KR", "D1", iso(group[-1]), snapshot["rows"],
            writer_id="tests.kr_lake", source_revisions=snapshot["source_revisions"],
            expected_prev=snapshot["expected_prev"],
        )


def seed_kr_reference(
    analysis_root: Path,
    staging: Path,
    symbols: Mapping[str, Mapping[str, Any]],
    *,
    board_as_of: str,
    cap_as_of: str,
    master_as_of: str,
    ingested_at_ns: int,
) -> None:
    """Stage and commit the fixture's membership and caps: ``kis_sector_master`` (board) as of
    ``board_as_of``, ``krx_openapi_daily`` (the official cap, where the fixture has one) as of ``cap_as_of``,
    ``kis_value_master`` (``cap_100m`` × 1e8) as of ``master_as_of`` (all ``YYYYMMDD``)."""
    from stockbot.analysis import universe_inputs as ui

    rows = []
    for symbol, spec in symbols.items():
        rows.append(ui.reference_row(
            symbol=symbol, market="KR", as_of_date=board_as_of, source_id=ui.SRC_KIS_SECTOR,
            values={"board": spec["board"], "name": symbol}, ingested_at_ns=ingested_at_ns,
        ))
        rows.append(ui.reference_row(
            symbol=symbol, market="KR", as_of_date=master_as_of, source_id=ui.SRC_KIS_VALUE,
            values={"market_cap": float(spec["cap_100m"]) * 1e8}, ingested_at_ns=ingested_at_ns,
        ))
        if spec.get("official_cap") is not None:
            rows.append(ui.reference_row(
                symbol=symbol, market="KR", as_of_date=cap_as_of, source_id=ui.SRC_KRX_DAILY,
                values={"market_cap": float(spec["official_cap"]), "board": spec["board"]},
                ingested_at_ns=ingested_at_ns,
            ))
    seed_reference(analysis_root, staging, rows)


def seed_reference(analysis_root: Path, staging: Path, rows: list[dict[str, Any]]) -> None:
    """Stage ``instrument_reference`` rows (``universe_inputs.reference_row`` dicts) and commit them."""
    from stockbot.analysis import universe_inputs as ui

    conn = ui.open_staging(staging)
    try:
        ui.replace_reference_rows(conn, "KR", rows)
    finally:
        conn.close()
    stockcore.analysis_reference_ingest(str(analysis_root), str(staging), "KR")
