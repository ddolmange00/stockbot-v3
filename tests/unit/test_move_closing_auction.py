"""SB-43b closing-auction move (`scripts/ops/move_closing_auction.py`) — offline, on a temporary lake.

Fixed contracts: a 15:32 `bars_ext` row of the minute history with no 15:30 regular bar becomes the 15:30 regular bar
(it closes at the raw daily close), the 15:32 row gets a volume-0 revision so the full day counts the auction once,
a row that disagrees with the daily close is left alone, and a second run finds nothing to do.
"""

from __future__ import annotations

import importlib.util
import json
import sys
from datetime import datetime
from pathlib import Path
from zoneinfo import ZoneInfo

import pytest

_REPO = Path(__file__).resolve().parents[2]
for extra in (_REPO / "python", _REPO / "scripts" / "ops"):
    if str(extra) not in sys.path:
        sys.path.insert(0, str(extra))

import stockcore  # noqa: E402

_SPEC = importlib.util.spec_from_file_location(
    "move_closing_auction_under_test", _REPO / "scripts" / "ops" / "move_closing_auction.py"
)
assert _SPEC is not None and _SPEC.loader is not None
job = importlib.util.module_from_spec(_SPEC)
sys.modules[_SPEC.name] = job
_SPEC.loader.exec_module(job)

KST = ZoneInfo("Asia/Seoul")
DAY = "2026-09-21"


def _ns(hhmm: str, day: str = DAY) -> int:
    return int(datetime.fromisoformat(f"{day}T{hhmm}:00").replace(tzinfo=KST).timestamp() * 1e9)


def _row(inst: str, hhmm: str, price: int, volume: int, source: str = job.SOURCE) -> dict:
    return {"instrument_id": inst, "market": "KR", "ts_ns": _ns(hhmm), "open": price, "high": price,
            "low": price, "close": price, "price_scale": 0, "volume": volume, "turnover": price * volume,
            "pit_available_at_ns": _ns("21:00"), "quality": "HEALTHY", "source_id": source, "revision": 0}  # fmt: skip


@pytest.fixture()
def lake(tmp_path: Path) -> Path:
    root = tmp_path / "lake"
    regular = [_row("293780", "15:19", 5990, 336), _row("111111", "15:19", 1000, 10)]
    stockcore.lake_commit_bars(str(root), "KR", "M1", DAY, regular, writer_id="test",
                               source_revisions=["id-scheme:raw", "t"], expected_prev=0)  # fmt: skip
    ext = [
        _row("293780", "15:32", 6800, 10001),
        _row("293780", "16:00", 6810, 5),
        _row("111111", "15:32", 1500, 10),  # disagrees with its daily close: left alone
    ]
    stockcore.lake_commit_bars(str(root), "KR", "M1", DAY, ext, writer_id="test",
                               source_revisions=["id-scheme:raw", "t"], expected_prev=0, extended=True)  # fmt: skip
    daily = [
        dict(_row(i, "09:00", c, 1000, "krx_openapi"), ts_ns=_ns("09:00"))
        for i, c in (("293780", 6800), ("111111", 1000))
    ]
    stockcore.lake_commit_bars(str(root), "KR", "D1", "2026-09-01", daily, writer_id="test",
                               source_revisions=["id-scheme:raw", "t"], expected_prev=0)  # fmt: skip
    return root


def test_the_auction_moves_to_the_close_and_the_after_market_counts_it_no_more(
    lake: Path, tmp_path: Path
) -> None:
    assert job.main(["--lake-root", str(lake), "--state-dir", str(tmp_path / "s")]) == job.EXIT_OK
    regular = stockcore.lake_read_bars(str(lake), "KR", "M1", DAY)
    close = [
        r for r in regular["rows"] if r["instrument_id"] == "293780" and r["ts_ns"] == _ns("15:30")
    ]
    assert [(r["close"], r["volume"]) for r in close] == [(6800, 10001)]
    assert f"auction-relabel:M1:{DAY}:293780:153200" in regular["source_revisions"]
    assert not any(
        r["instrument_id"] == "111111" and r["ts_ns"] == _ns("15:30") for r in regular["rows"]
    )
    ext = stockcore.lake_read_bars(str(lake), "KR", "M1", DAY, extended=True)
    latest = {}
    for r in ext["rows"]:
        k = (r["instrument_id"], r["ts_ns"])
        if k not in latest or r["revision"] > latest[k]["revision"]:
            latest[k] = r
    assert (
        latest[("293780", _ns("15:32"))]["volume"] == 0
        and latest[("293780", _ns("15:32"))]["revision"] == 1
    )
    assert latest[("111111", _ns("15:32"))]["volume"] == 10
    assert f"auction-moved:M1:{DAY}:293780:153200" in ext["source_revisions"]
    v = stockcore.bars_minute_volume(str(lake), "KR", DAY)["293780"]
    assert (v["regular"], v["after"], v["full_day"]) == (336 + 10001, 5, 336 + 10001 + 5)
    report = json.loads(
        next((tmp_path / "s" / "logs" / "move_closing_auction").glob("*.json")).read_text(
            encoding="utf-8"
        )
    )
    assert report["post_check"] == "ok" and len(report["skipped"]) == 1
    # a second run: the 15:32 row is at volume 0 already
    assert job.main(["--lake-root", str(lake), "--state-dir", str(tmp_path / "s2")]) == job.EXIT_OK
    again = json.loads(
        next((tmp_path / "s2" / "logs" / "move_closing_auction").glob("*.json")).read_text(
            encoding="utf-8"
        )
    )
    assert not again["moved"]
