"""us_market_daily — the US market internals derived from the lake (no yfinance, no per-date JSON).

Offline: a ``tmp_path`` lake seeded like the daily ingest. Pinned:

* a recent completed session the lake holds as a cross-section gets one ``us_breadth_*`` set in
  ``features`` ``MKT:US`` (method 2.0.0), committed once — a re-run adds nothing;
* a session the atlas has not collected yet (only a few symbols that day) is not computed; the next
  run computes it once it is collected;
* a screener failure does not stop the breadth; a dry run commits nothing.
"""

from __future__ import annotations

from datetime import UTC, date, datetime
from pathlib import Path

import pytest

from stockbot.markets.us.calendar.us_calendar import UsTradingCalendar
from stockbot.markets.us.sources.us_market_daily import collect_us_market_daily
from stockbot.markets.us.sources.us_sector_provider import UsSectorScreenerError
from tests.unit._us_lake import seed_us_d1

stockcore = pytest.importorskip("stockcore")
if not hasattr(stockcore, "bars_breadth_internals"):
    pytest.skip("installed stockcore predates bars_breadth_internals", allow_module_level=True)

CAL = UsTradingCalendar()
LATEST = date(2026, 7, 10)
DAYS = CAL.trading_days_between(date(2025, 4, 1), LATEST)[-260:]
NOW = datetime(2026, 7, 10, 22, 0, tzinfo=UTC)  # Friday 18:00 ET
PIT = int(datetime(2026, 7, 10, 21, 0, tzinfo=UTC).timestamp()) * 10**9


def _closes(days) -> dict[str, dict[date, float]]:
    up = {f"U{i:02d}": {d: (10.0 + i) * 1.01 ** k for k, d in enumerate(days)} for i in range(13)}
    down = {f"D{i:02d}": {d: (500.0 + i) * 0.995 ** k for k, d in enumerate(days)} for i in range(12)}
    return {**up, **down}


def _rows(features: Path, feature: str) -> list[dict]:
    partition = stockcore.market_features_partition("US", int(NOW.timestamp()) * 10**9)
    if stockcore.lake_current_generation(str(features), "features", partition) is None:
        return []
    return [r for r in stockcore.lake_read_features(str(features), partition)["rows"] if r["feature_id"] == feature]


def _run(tmp_path: Path, *, now=NOW, catch_up=1, load_sectors=None, dry_run=False):
    return collect_us_market_daily(
        now=now, bars_root=tmp_path / "canonical", features_root=tmp_path / "features",
        load_sectors=load_sectors, calendar=CAL, catch_up=catch_up, dry_run=dry_run,
    )


def test_a_collected_session_gets_its_breadth_once(tmp_path) -> None:
    seed_us_d1(tmp_path / "canonical", _closes(DAYS), pit_ns=PIT)
    summary = _run(tmp_path)
    assert summary.session == LATEST and summary.available == ["20260710"]
    assert summary.computed["20260710"]["axis"] == 253
    advances = _rows(tmp_path / "features", "us_breadth_advances")
    assert [(r["value_raw"], r["feature_version"], r["available_at_ns"]) for r in advances] == [
        (13, "2.0.0", int(NOW.timestamp() * 1e9))]
    pct = _rows(tmp_path / "features", "us_breadth_above_ma50_pct")
    assert pct[0]["value_kind"] == "RATIO" and pct[0]["sample_n"] == 25

    again = _run(tmp_path)
    assert again.already == ["20260710"] and again.computed == {} and again.rows_added == 0


def test_a_session_the_atlas_has_not_collected_waits(tmp_path) -> None:
    lake = tmp_path / "canonical"
    seed_us_d1(lake, _closes(DAYS[:-1]), pit_ns=PIT)
    # the runner's daily ingest wrote three symbols for the last session — not a cross-section
    seed_us_d1(lake, {s: {LATEST: 20.0} for s in ("U00", "U01", "U02")}, pit_ns=PIT)
    summary = _run(tmp_path)
    assert summary.computed == {} and not _rows(tmp_path / "features", "us_breadth_advances")
    assert any("아틀라스 미수집" in note for note in summary.notes)

    early = {"U00", "U01", "U02"}
    seed_us_d1(lake, {s: {LATEST: v[LATEST]} for s, v in _closes(DAYS).items() if s not in early},
               pit_ns=PIT)
    later = _run(tmp_path)
    assert list(later.computed) == ["20260710"]


def test_a_screener_failure_does_not_stop_the_breadth_and_a_dry_run_writes_nothing(tmp_path) -> None:
    seed_us_d1(tmp_path / "canonical", _closes(DAYS), pit_ns=PIT)

    def broken():
        raise UsSectorScreenerError("HTTP 503")

    dry = _run(tmp_path, load_sectors=broken, dry_run=True)
    assert dry.drop_reasons["sector_screener_unavailable"] == 1
    assert list(dry.computed) == ["20260710"] and dry.rows_added > 0
    assert not (tmp_path / "features").exists() or not _rows(tmp_path / "features", "us_breadth_advances")
    real = _run(tmp_path, load_sectors=broken)
    assert real.rows_added == dry.rows_added and real.generations
