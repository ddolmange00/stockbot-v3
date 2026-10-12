"""SB-43 basis repair (`scripts/ops/repair_minute_basis.py`) — offline.

Fixed contracts:

* the factor snaps only to a merge (`n`) or a split (`1/n`); anything else needs persistence
* prices ÷ f, volume × f half to even, turnover kept; an integer factor whose prices divide is exact
* a day with its 15:30 auction is checked by close equality, a day without it by the raw day's range
* end to end on a temporary lake: the adjusted instrument gets `revision + 1` rows on the raw basis with
  the repair's lineage marker, the other instrument is untouched, and a second run finds nothing to do
"""

from __future__ import annotations

import importlib.util
import json
import sys
from datetime import datetime
from fractions import Fraction
from pathlib import Path
from zoneinfo import ZoneInfo

import pytest

_REPO = Path(__file__).resolve().parents[2]
for extra in (_REPO / "python", _REPO / "scripts" / "ops"):
    if str(extra) not in sys.path:
        sys.path.insert(0, str(extra))

import stockcore  # noqa: E402

_SPEC = importlib.util.spec_from_file_location(
    "repair_minute_basis_under_test", _REPO / "scripts" / "ops" / "repair_minute_basis.py"
)
assert _SPEC is not None and _SPEC.loader is not None
job = importlib.util.module_from_spec(_SPEC)
sys.modules[_SPEC.name] = job
_SPEC.loader.exec_module(job)

KST = ZoneInfo("Asia/Seoul")


def test_the_factor_snaps_to_a_merge_or_a_split_only() -> None:
    assert job.snap(10.0004) == Fraction(10)
    assert job.snap(0.20001) == Fraction(1, 5)
    assert job.snap(8 / 7) is None  # a rights-like factor is not snapped
    assert job.snap(0.9627) is None
    assert job.snap(5.2) is None


def test_restore_divides_prices_multiplies_volume_and_keeps_turnover() -> None:
    row = {
        "open": 9090,
        "high": 9110,
        "low": 9070,
        "close": 9070,
        "volume": 488,
        "turnover": 4431213,
        "pit_available_at_ns": 1,
        "revision": 0,
        "quality": "HEALTHY",
    }
    out, exact = job.restore_row(row, Fraction(10), 99)
    assert exact
    assert (out["open"], out["high"], out["low"], out["close"]) == (909, 911, 907, 907)
    assert out["volume"] == 4880 and out["turnover"] == 4431213
    assert out["pit_available_at_ns"] == 99 and out["revision"] == 0
    approx, exact = job.restore_row(dict(row, close=9075), Fraction(10), 99)
    assert not exact and approx["close"] == 908  # 907.5 → half to even


def test_a_day_is_checked_by_its_close_or_by_its_range() -> None:
    with_auction = job.DayObs(
        "2026-08-21", 9240.0, "15:30", (924.0, 940.0, 910.0), "creon_krx_daily", None, None
    )
    assert with_auction.accepts(924.0, exact=True)
    assert not with_auction.accepts(925.0, exact=True)
    assert with_auction.accepts(925.0, exact=False)  # within 0.5 %
    without = job.DayObs(
        "2026-08-21", 9240.0, "15:19", (924.0, 940.0, 910.0), "creon_krx_daily", None, None
    )
    assert without.accepts(915.0, exact=True)
    assert not without.accepts(905.0, exact=True)


def _ns(day: str, hhmm: str) -> int:
    return int(datetime.fromisoformat(f"{day}T{hhmm}:00").replace(tzinfo=KST).timestamp() * 1e9)


def _minute(inst: str, day: str, hhmm: str, price: int, volume: int) -> dict:
    return {
        "instrument_id": inst,
        "market": "KR",
        "ts_ns": _ns(day, hhmm),
        "open": price,
        "high": price,
        "low": price,
        "close": price,
        "price_scale": 0,
        "volume": volume,
        "turnover": price * volume,
        "pit_available_at_ns": _ns("2026-10-05", "20:00"),
        "quality": "HEALTHY",
        "source_id": job.SOURCE,
        "revision": 0,
    }


def _daily(inst: str, day: str, close: int) -> dict:
    return {
        "instrument_id": inst,
        "market": "KR",
        "ts_ns": _ns(day, "09:00"),
        "open": close,
        "high": close,
        "low": close,
        "close": close,
        "price_scale": 0,
        "volume": 1000,
        "turnover": close * 1000,
        "pit_available_at_ns": _ns(day, "18:30"),
        "quality": "HEALTHY",
        "source_id": job.RAW_D1_SOURCE,
        "revision": 0,
    }


@pytest.fixture()
def lake(tmp_path: Path) -> Path:
    root = tmp_path / "lake"
    days = ("2026-08-20", "2026-08-21")
    for day in days:
        rows = [
            _minute("004920", day, "09:00", 9200, 50),
            _minute("004920", day, "15:30", 9240, 30),
            _minute("005930", day, "09:00", 71000, 10),
            _minute("005930", day, "15:30", 71500, 20),
        ]
        stockcore.lake_commit_bars(
            str(root),
            "KR",
            "M1",
            day,
            rows,
            writer_id="test",
            source_revisions=["id-scheme:raw", f"test:{day}"],
            expected_prev=0,
        )
    d1 = [_daily(i, d, c) for d in days for i, c in (("004920", 924), ("005930", 71500))]
    stockcore.lake_commit_bars(
        str(root),
        "KR",
        "D1",
        "2026-08-01",
        d1,
        writer_id="test",
        source_revisions=["id-scheme:raw", "test:d1"],
        expected_prev=0,
    )
    return root


def test_end_to_end_the_adjusted_instrument_is_put_back_on_the_raw_basis(
    lake: Path, tmp_path: Path
) -> None:
    state = tmp_path / "state"
    assert job.main(["--lake-root", str(lake), "--state-dir", str(state)]) == job.EXIT_OK
    for day in ("2026-08-20", "2026-08-21"):
        got = stockcore.lake_read_bars(str(lake), "KR", "M1", day)
        latest: dict[tuple[str, int], dict] = {}
        for r in got["rows"]:
            k = (r["instrument_id"], r["ts_ns"])
            if k not in latest or r["revision"] > latest[k]["revision"]:
                latest[k] = r
        adj = sorted(
            (r for r in latest.values() if r["instrument_id"] == "004920"), key=lambda r: r["ts_ns"]
        )
        assert [(r["close"], r["volume"], r["revision"]) for r in adj] == [
            (920, 500, 1),
            (924, 300, 1),
        ]
        assert [r["turnover"] for r in adj] == [9200 * 50, 9240 * 30]
        other = [r for r in got["rows"] if r["instrument_id"] == "005930"]
        assert {(r["close"], r["revision"]) for r in other} == {(71000, 0), (71500, 0)}
        assert f"basis-repair:M1:{day}:004920:10/1:EXACT" in got["source_revisions"]
    report = json.loads(
        next((state / "logs" / "repair_minute_basis").glob("*.json")).read_text(encoding="utf-8")
    )
    assert report["post_check"] == "ok"
    # a second run finds the basis restored: nothing to do
    assert (
        job.main(["--lake-root", str(lake), "--state-dir", str(tmp_path / "state2")]) == job.EXIT_OK
    )
    again = json.loads(
        next((tmp_path / "state2" / "logs" / "repair_minute_basis").glob("*.json")).read_text(
            encoding="utf-8"
        )
    )
    assert "commits" not in again


def test_the_dry_run_commits_into_the_copy_and_leaves_the_lake_alone(
    lake: Path, tmp_path: Path
) -> None:
    before = stockcore.lake_current_generation(str(lake), "bars", "market=KR/tf=M1/date=2026-08-21")
    code = job.main(
        [
            "--lake-root",
            str(lake),
            "--state-dir",
            str(tmp_path / "s"),
            "--dry-run",
            "--scratch-root",
            str(tmp_path / "scratch"),
        ]
    )
    assert code == job.EXIT_OK
    assert (
        stockcore.lake_current_generation(str(lake), "bars", "market=KR/tf=M1/date=2026-08-21")
        == before
    )
    assert (
        stockcore.lake_current_generation(
            str(tmp_path / "scratch"), "bars", "market=KR/tf=M1/date=2026-08-21"
        )
        == before + 1
    )
