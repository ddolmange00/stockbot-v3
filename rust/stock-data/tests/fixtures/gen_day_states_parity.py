"""Regenerate ``day_states_parity.json`` — the two partition reads of the daily ingest jobs that
``stock_data::bars_ingest::scan`` must reproduce:

* ``scripts/ops/ingest_daily.py`` ``day_states`` — per session: are the stock bars in the lake (a row or a
  stock-source ``coverage:`` marker; the benchmark's row and marker do not count), which instruments to
  fetch again (``MISSING`` markers without a row, plus — with an explicit universe — members with neither a
  row nor ``NO_TRADE``), is the benchmark bar there;
* ``scripts/ops/backfill_krx_board.py`` ``held_bars`` — ``ts_ns`` → instrument → its highest revision row
  (the first read of equal revisions).

Run from the repository root with the project interpreter:

    .venv/Scripts/python.exe rust/stock-data/tests/fixtures/gen_day_states_parity.py

Every value comes from calling those Python functions on a temporary lake committed through
``stockcore.lake_commit_bars``; the rows (in the lake's read order) and the lineage of each partition
are recorded so the Rust side decides from the same committed state. Deterministic.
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

import backfill_krx_board as KB  # noqa: E402
import ingest_daily as ID  # noqa: E402
import stockcore  # noqa: E402
from stockbot_io.normalize.bars import session_open_ns  # noqa: E402
from stockbot_io.universe import Benchmark  # noqa: E402

OUT = Path(__file__).with_name("day_states_parity.json")
COLUMNS = (
    "instrument_id", "market", "ts_ns", "open", "high", "low", "close", "price_scale", "volume",
    "turnover", "pit_available_at_ns", "quality", "source_id", "revision",
)


def row(i, market, day, close, *, src, rev=0, scale=0):
    ts = session_open_ns(market, day)
    return dict(zip(COLUMNS, [i, market, ts, close, close, close, close, scale, 10, None, ts + 10**13,
                              "DEGRADED", src, rev], strict=True))


def read(lake: Path, market: str, day: str) -> dict[str, Any]:
    out = stockcore.lake_read_bars(str(lake), market, "D1", day)
    return {"rows": [[r[c] for c in COLUMNS] for r in out["rows"]], "source_revisions": out["source_revisions"]}


def main() -> int:
    out: dict[str, Any] = {}
    with tempfile.TemporaryDirectory(prefix="gen_day_states_") as tmp:
        lake = Path(tmp)
        kospi = Benchmark(market="KR", instrument_id="KOSPI", source="kis_index_daily", kis_index_code="0001",
                          kis_excd=None)
        spy = Benchmark(market="US", instrument_id="SPY", source="kis_overseas_dailyprice", kis_index_code=None,
                        kis_excd="AMS")
        kr_rows = [
            row("005930", "KR", "2026-09-01", 70000, src="krx_openapi"),
            row("000660", "KR", "2026-09-01", 200000, src="krx_openapi"),
            row("000660", "KR", "2026-09-01", 200500, src="krx_openapi", rev=1),
            row("000660", "KR", "2026-09-01", 199000, src="krx_openapi", rev=2),
            row("KOSPI", "KR", "2026-09-01", 25000, src="kis_index_daily", scale=1),
            row("KOSPI", "KR", "2026-09-02", 25100, src="kis_index_daily", scale=1),
            row("005930", "KR", "2026-09-03", 71000, src="kis_kr_daily_history"),
        ]
        kr_lineage = [
            "id-scheme:raw",
            "coverage:D1:2026-09-01:krx_openapi:ALL",
            "coverage:D1:2026-09-01:kis_index_daily:" + stockcore.bars_listed_scope(["KOSPI"]),
            "coverage:D1:2026-09-02:kis_index_daily:" + stockcore.bars_listed_scope(["KOSPI"]),
            "bar-status:D1:2026-09-01:MISSING:035420",
            "bar-status:D1:2026-09-01:MISSING:005930",
            "bar-status:D1:2026-09-04:MISSING:051910",
            "bar-status:D1:2026-09-04:NO_TRADE:068270",
            "coverage:D1:2026-09-04:krx_openapi:ALL",
        ]
        stockcore.lake_commit_bars(str(lake), "KR", "D1", "2026-09-01", kr_rows, writer_id="gen",
                                   source_revisions=sorted(kr_lineage), expected_prev=0)
        us_rows = [
            row("AAPL", "US", "2026-09-01", 2300000, src="kis_overseas_dailyprice", scale=4),
            row("SPY", "US", "2026-09-01", 6500000, src="kis_overseas_dailyprice", scale=4),
            row("MSFT", "US", "2026-09-02", 4100000, src="kis_us_daily_history", scale=4),
        ]
        us_lineage = [
            "id-scheme:raw",
            "coverage:D1:2026-09-01:kis_overseas_dailyprice:" + stockcore.bars_listed_scope(["AAPL", "MSFT", "NVDA"]),
            "coverage:D1:2026-09-01:kis_overseas_dailyprice:" + stockcore.bars_listed_scope(["SPY"]),
            "bar-status:D1:2026-09-01:NO_TRADE:NVDA",
            "bar-status:D1:2026-09-03:NO_TRADE:AAPL",
            "coverage:D1:2026-09-03:kis_overseas_dailyprice:" + stockcore.bars_listed_scope(["AAPL"]),
        ]
        stockcore.lake_commit_bars(str(lake), "US", "D1", "2026-09-01", us_rows, writer_id="gen",
                                   source_revisions=sorted(us_lineage), expected_prev=0)
        kr_days = [date(2026, 9, d) for d in (1, 2, 3, 4)] + [date(2026, 10, 1)]
        us_days = [date(2026, 9, d) for d in (1, 2, 3)] + [date(2026, 8, 31)]
        cases = []
        for market, days, expected, bench in (
            ("KR", kr_days, None, kospi),
            ("KR", kr_days, None, None),
            ("US", us_days, ["AAPL", "MSFT", "NVDA", "TSLA"], spy),
            ("US", us_days, None, spy),
            ("US", us_days, [], None),
        ):
            states = ID.day_states(lake, market, days, expected, bench)
            cases.append({
                "market": market,
                "days": [[d.isoformat(), session_open_ns(market, d.isoformat())] for d in days],
                "expected": expected,
                "benchmark": None if bench is None else [bench.instrument_id, bench.source,
                                                         stockcore.bars_listed_scope([bench.instrument_id])],
                "states": [[d.isoformat(), *states[d]] for d in days],
            })
        out["day_states"] = {
            "partitions": {"KR": read(lake, "KR", "2026-09-01"), "US": read(lake, "US", "2026-09-01")},
            "cases": cases,
        }
        held = KB.held_bars(stockcore.lake_read_bars(str(lake), "KR", "D1", "2026-09-01")["rows"])
        out["held_bars"] = {
            str(ts): {inst: [r["close"], r["price_scale"], r["revision"]] for inst, r in sorted(slot.items())}
            for ts, slot in sorted(held.items())
        }
    OUT.write_text(json.dumps(out, ensure_ascii=False, indent=1, sort_keys=True) + "\n", encoding="utf-8",
                   newline="\n")
    print(f"wrote {OUT}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
