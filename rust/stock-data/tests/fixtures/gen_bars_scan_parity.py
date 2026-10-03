"""Regenerate ``bars_scan_parity.json`` — the partition scans the backfill jobs plan with, which
``stock_data::bars_ingest::scan`` must reproduce: ``scripts/ops/backfill_minute_bars.py``
``top_turnover`` and ``held_symbols``, ``scripts/ops/backfill_us_daily.py`` ``other_source_last``
and the held-bar map its commit builds (``(instrument_id, ts_ns) → source_id``).

Run from the repository root with the project interpreter:

    .venv/Scripts/python.exe rust/stock-data/tests/fixtures/gen_bars_scan_parity.py

Every value comes from calling the real Python functions on a temporary lake committed through
``stockcore.lake_commit_bars`` (several sources, revisions, qualities, a missing turnover, a
non-symbol id); the rows the lake reads back are recorded in read order, because read order decides
the ties (the first of equal revisions, the last row of a bar). Floats are recorded as ``repr``
text. Deterministic: re-running on an unchanged tree rewrites the same bytes.
"""
from __future__ import annotations

import json
import sys
import tempfile
from datetime import date
from pathlib import Path
from typing import Any

ROOT = Path(__file__).resolve().parents[4]
sys.path[:0] = [str(ROOT / "python"), str(ROOT), str(ROOT / "scripts" / "ops")]

import backfill_minute_bars as MB  # noqa: E402
import backfill_us_daily as UD  # noqa: E402
import stockcore  # noqa: E402
from stockbot_io.jobs import ingest_bars  # noqa: E402

OUT = Path(__file__).with_name("bars_scan_parity.json")
COLUMNS = (
    "instrument_id", "market", "ts_ns", "open", "high", "low", "close", "price_scale", "volume",
    "turnover", "pit_available_at_ns", "quality", "source_id", "revision",
)


def row(i, ts, close, *, scale=0, turn=None, q="HEALTHY", src="krx_openapi", rev=0, market="KR"):
    return dict(zip(COLUMNS, [i, market, ts, close, close, close, close, scale, 10, turn, ts + 1, q, src, rev], strict=True))


def read_rows(lake: Path, market: str, tf: str, day: str) -> list[list[Any]]:
    return [[r[c] for c in COLUMNS] for r in stockcore.lake_read_bars(str(lake), market, tf, day)["rows"]]


def main() -> int:
    out: dict[str, Any] = {}
    with tempfile.TemporaryDirectory(prefix="gen_bars_scan_") as tmp:
        lake = Path(tmp)
        # KR D1 2026-09: three sessions; the last at or before the limit is 09-02.
        t1, t2, t3 = 1_788_220_800_000_000_000, 1_788_307_200_000_000_000, 1_788_393_600_000_000_000
        kr = [
            row("005930", t1, 70000, turn=9_000_000),
            row("005930", t2, 71000, turn=5_000_000),
            row("005930", t2, 71000, turn=7_000_000, rev=1),
            row("000660", t2, 2000005, scale=1, turn=600_000_000_005, src="kis"),
            row("000660", t2, 200000, turn=1, src="krx_openapi", rev=1),
            row("035420", t2, 100000, turn=5_000_000),
            row("035720", t2, 50000, turn=5_000_000),
            row("051910", t2, 1, turn=None),
            row("068270", t2, 1, turn=10**12, q="DEGRADED"),
            row("KOSPI", t2, 2500, turn=10**15),
            row("373220", t3, 1, turn=10**16),
        ]
        stockcore.lake_commit_bars(str(lake), "KR", "D1", "2026-09-01", kr, writer_id="gen", source_revisions=["x"], expected_prev=0)
        out["turnover_ranking"] = {
            "rows": read_rows(lake, "KR", "D1", "2026-09-01"),
            "top_turnover": [
                {"count": count, "end": end, "picked": MB.top_turnover(lake, "KR", count, date.fromisoformat(end))}
                for count, end in ((3, "2026-09-02"), (10, "2026-09-02"), (2, "2026-09-01"), (5, "2026-09-03"), (5, "2026-11-30"))
            ],
        }
        # US M1 day partitions: held symbols.
        m1 = [row("AAPL", 1_788_270_000_000_000_000, 2300, market="US", src="kis_overseas_minute"),
              row("MSFT", 1_788_270_060_000_000_000, 4100, market="US", src="kis_overseas_minute")]
        stockcore.lake_commit_bars(str(lake), "US", "M1", "2026-09-01", m1, writer_id="gen", source_revisions=["x"], expected_prev=0)
        out["held_symbols"] = {
            "rows": read_rows(lake, "US", "M1", "2026-09-01"),
            "held": sorted(MB.held_symbols(lake, "US", date(2026, 9, 1))),
            "empty": sorted(MB.held_symbols(lake, "US", date(2026, 9, 2))),
        }
        # US D1: other sources' last bar + the commit's held map.
        us_aug = [
            row("AAPL", 1_785_000_000_000_000_000, 100, market="US", src="kis_us_daily_history"),
            row("AAPL", 1_785_500_000_000_000_000, 100, market="US", src="kis_overseas_dailyprice"),
            row("MSFT", 1_785_100_000_000_000_000, 100, market="US", src="kis_us_daily_history"),
            row("MSFT", 1_785_100_000_000_000_000, 101, market="US", src="kis_us_daily_history", rev=1),
        ]
        us_sep = [
            row("AAPL", 1_788_000_000_000_000_000, 100, market="US", src="kis_overseas_dailyprice"),
            row("SPY", 1_788_100_000_000_000_000, 100, market="US", src="kis_index"),
            row("SPY", 1_788_100_000_000_000_000, 101, market="US", src="kis_overseas_dailyprice", rev=1),
        ]
        stockcore.lake_commit_bars(str(lake), "US", "D1", "2026-08-01", us_aug, writer_id="gen", source_revisions=["x"], expected_prev=0)
        stockcore.lake_commit_bars(str(lake), "US", "D1", "2026-09-01", us_sep, writer_id="gen", source_revisions=["x"], expected_prev=0)
        partitions = {
            ingest_bars.bars_partition("US", "D1", day): [date.fromisoformat(day)]
            for day in ("2026-07-01", "2026-08-01", "2026-09-01")
        }
        other = UD.other_source_last(lake, partitions)
        held: dict[tuple[str, int], str] = {}
        for r in stockcore.lake_read_bars(str(lake), "US", "D1", "2026-09-01")["rows"]:
            held[(str(r["instrument_id"]), int(r["ts_ns"]))] = str(r["source_id"])
        out["other_sources"] = {
            "partitions": {
                day: (read_rows(lake, "US", "D1", day) if day != "2026-07-01" else None)
                for day in ("2026-07-01", "2026-08-01", "2026-09-01")
            },
            "date_order": [partitions[p][0].isoformat() for p in sorted(partitions)],
            "source_id": UD.PROVIDER_ID,
            "last": dict(sorted(other.items())),
            "held_sep": sorted([k[0], k[1], v] for k, v in held.items()),
        }
    for item in out["turnover_ranking"]["top_turnover"]:
        item["picked"] = list(item["picked"])
    OUT.write_text(json.dumps(out, ensure_ascii=False, indent=1, sort_keys=True) + "\n", encoding="utf-8", newline="\n")
    print(f"wrote {OUT}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
