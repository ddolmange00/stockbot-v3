"""A small US ``D1`` lake for the readers that replaced the per-date JSON ledgers (offline, ``tmp_path``).

``seed_us_d1`` commits KIS-style daily rows the way the daily ingest does — one cumulative snapshot
per month partition (``ingest_bars.snapshot_for_commit``) with a ``coverage:D1:<day>`` marker per
collected session — so the readers see the same lineage they see in production.
"""

from __future__ import annotations

import sys
from collections.abc import Iterable, Mapping
from datetime import date
from decimal import Decimal
from pathlib import Path

_REPO = Path(__file__).resolve().parents[2]
if str(_REPO / "python") not in sys.path:
    sys.path.insert(0, str(_REPO / "python"))

import stockcore  # noqa: E402
from stockbot_io.jobs import ingest_bars  # noqa: E402
from stockbot_io.normalize.bars import (  # noqa: E402
    bars_row,
    coverage_marker,
    listed_scope,
    session_open_ns,
)

KIS_SOURCE = "kis_overseas_dailyprice"


def _px(value: float) -> Decimal:
    return Decimal(f"{value:.4f}")


def seed_us_d1(
    lake_root: Path,
    closes: Mapping[str, Mapping[date, float]],
    *,
    pit_ns: int,
    source: str = KIS_SOURCE,
    covered: Iterable[date] | None = None,
    quality: str = "HEALTHY",
) -> None:
    """Commit ``{symbol: {day: close}}`` (open/high/low = close × 0.99/1.01/0.98) into US ``D1``.

    ``covered`` = the sessions that get a ``coverage:`` marker (default: every session with a row).
    """
    days = sorted({d for series in closes.values() for d in series})
    marked = set(days if covered is None else covered)
    by_month: dict[str, list[date]] = {}
    for day in days:
        by_month.setdefault(day.strftime("%Y-%m"), []).append(day)
    for group in by_month.values():
        rows = []
        markers = []
        for day in group:
            iso = day.isoformat()
            present = sorted(s for s, series in closes.items() if day in series)
            for symbol in present:
                c = closes[symbol][day]
                rows.append(
                    bars_row(
                        instrument_id=symbol,
                        market="US",
                        ts_ns=session_open_ns("US", iso),
                        prices={
                            "open": _px(c * 0.99),
                            "high": _px(c * 1.01),
                            "low": _px(c * 0.98),
                            "close": _px(c),
                        },
                        volume=1_500_000,
                        turnover=None,
                        pit_available_at_ns=pit_ns,
                        quality=quality,
                        source_id=source,
                    )
                )
            if day in marked:
                markers.append(coverage_marker("D1", iso, source, listed_scope(present)))
        partition = ingest_bars.bars_partition("US", "D1", group[0].isoformat())
        current = stockcore.lake_current_generation(str(lake_root), "bars", partition)
        snapshot = ingest_bars.snapshot_for_commit(
            lake_root, "US", "D1", group[-1].isoformat(), rows, [f"test:{source}:{group[0]}"],
            current, extra_markers=markers,
        )
        if snapshot.expected_prev is None:
            continue
        stockcore.lake_commit_bars(
            str(lake_root), "US", "D1", group[-1].isoformat(), snapshot.rows,
            writer_id="tests.us_lake", source_revisions=snapshot.source_revisions,
            expected_prev=snapshot.expected_prev,
        )
