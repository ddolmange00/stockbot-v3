"""us_market_daily — the US market internals derived from the lake (no yfinance, no per-date JSON).

Offline: a ``tmp_path`` lake seeded like the daily ingest. Pinned:

* a recent completed session the lake holds as a cross-section gets one ``us_breadth_*`` set in
  ``features`` ``MKT:US`` (method 2.0.0); a re-run over the same D1 recomputes and writes nothing;
* when the session's D1 is revised (the after-hours provisional bars replaced by the final ones) the
  next run writes the set again as ``2.0.1`` (earlier rows kept, PIT), names the D1 generations it read
  in the lineage, and the reader takes the newer version; an unchanged re-run after that adds nothing;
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
    assert again.already == ["20260710"] and again.unchanged == ["20260710"]
    assert again.restated == {} and again.rows_added == 0 and again.generations == {}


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


def test_a_revised_session_is_restated_under_the_next_patch_version(tmp_path) -> None:
    from stockbot.analysis.session_brief_inputs import latest_features

    lake = tmp_path / "canonical"
    seed_us_d1(lake, _closes(DAYS), pit_ns=PIT)
    first = _run(tmp_path)
    assert list(first.computed) == ["20260710"] and first.restated == {}

    # The final pass: six of the risers actually closed lower — same source, later receipt = revision 1.
    later = datetime(2026, 7, 11, 11, 20, tzinfo=UTC)  # 20:20 KST
    final_pit = int(datetime(2026, 7, 11, 11, 10, tzinfo=UTC).timestamp()) * 10**9
    prior = DAYS[-2]
    closes = _closes(DAYS)
    seed_us_d1(lake, {f"U{i:02d}": {LATEST: closes[f"U{i:02d}"][prior] * 0.97} for i in range(6)}, pit_ns=final_pit)

    restated = _run(tmp_path, now=later)
    assert restated.restated["20260710"]["from"] == "2.0.0" and restated.restated["20260710"]["to"] == "2.0.1"
    assert "us_breadth_advances" in restated.restated["20260710"]["changed"]
    advances = _rows(tmp_path / "features", "us_breadth_advances")
    assert sorted((r["feature_version"], r["value_raw"]) for r in advances) == [("2.0.0", 13), ("2.0.1", 7)]
    assert {r["feature_version"]: r["available_at_ns"] for r in advances}["2.0.1"] == int(later.timestamp() * 1e9)

    partition = stockcore.market_features_partition("US", int(NOW.timestamp()) * 10**9)
    lineage = stockcore.lake_generation_lineage(str(tmp_path / "features"), "features", partition)
    (line,) = [r for r in lineage["source_revisions"] if r.startswith("us_breadth:20260710:2.0.1:d1:")]
    assert "market=US/tf=D1/period=2026-07@" in line

    rows = stockcore.lake_read_features(str(tmp_path / "features"), partition)["rows"]
    morning = latest_features(rows, int(NOW.timestamp() * 1e9))["us_breadth_advances"][0]
    evening = latest_features(rows, int(later.timestamp() * 1e9))["us_breadth_advances"][0]
    assert (morning["feature_version"], morning["value_raw"]) == ("2.0.0", 13), "PIT: the earlier reading stays"
    assert (evening["feature_version"], evening["value_raw"]) == ("2.0.1", 7)

    unchanged = _run(tmp_path, now=later.replace(minute=50))
    assert unchanged.restated == {} and unchanged.unchanged == ["20260710"] and unchanged.rows_added == 0


def test_the_reader_orders_versions_numerically() -> None:
    from stockbot.analysis.session_brief_inputs import latest_features

    row = {"feature_id": "us_breadth_advances", "ts_ns": 1, "available_at_ns": 1, "value_kind": "QTY"}
    rows = [{**row, "feature_version": "2.0.9", "value_raw": 9}, {**row, "feature_version": "2.0.10", "value_raw": 10}]
    assert latest_features(rows, 10)["us_breadth_advances"][0]["value_raw"] == 10
