"""One-shot US ledger migration (``scripts/ops/migrate_us_ledgers.py``) — offline, ``tmp_path`` lake.

Pinned:

* ledger bars go in only **before** a symbol's first lake row of another source, as
  ``yfinance_adjusted_history`` at 1/10,000 USD, ``DEGRADED``, received at the file's ``fetched_at``;
* a month whose partition holds KIS exchange prints is migrated too: the prints are carried unchanged
  (the lake's lineage reader counts as migrated only the sources a migration generation introduced);
* each committed generation adds exactly one ``legacy-chart-series:`` lineage line (+ the id scheme);
* a dry run writes nothing, a re-run adds nothing, the JSON files are untouched;
* the breadth ledger becomes ``us_breadth_*`` features at method 1.0.0.
"""

from __future__ import annotations

import hashlib
import importlib.util
import json
import sys
from datetime import UTC, date, datetime
from pathlib import Path

import pytest

from tests.unit._us_lake import seed_us_d1

stockcore = pytest.importorskip("stockcore")
if not hasattr(stockcore, "bars_first_ts_of_other_sources"):
    pytest.skip("installed stockcore predates bars_first_ts_of_other_sources", allow_module_level=True)

_REPO = Path(__file__).resolve().parents[2]
_SPEC = importlib.util.spec_from_file_location("migrate_us_ledgers_under_test", _REPO / "scripts" / "ops" / "migrate_us_ledgers.py")
assert _SPEC is not None and _SPEC.loader is not None
migrate = importlib.util.module_from_spec(_SPEC)
sys.modules[_SPEC.name] = migrate
_SPEC.loader.exec_module(migrate)

FETCHED = "2026-09-05T18:22:54.563592+00:00"
FETCHED_NS = 1_788_632_574_563_592_000


def _ledger(state: Path, day: str, bars: dict[str, list[float]]) -> Path:
    path = state / "us_market_ohlcv_history" / f"US_{day}.json"
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps({
        "version": 2, "market": "US", "date": day, "source": "yfinance", "fetched_at": FETCHED,
        "price_basis": "adjusted", "symbol_count": len(bars), "requested_symbol_count": len(bars),
        "bars": bars,
    }), encoding="utf-8")
    return path


def _digest(paths: list[Path]) -> dict[str, str]:
    return {p.name: hashlib.sha256(p.read_bytes()).hexdigest() for p in paths}


def _rows(lake: Path, day: str) -> list[dict]:
    return stockcore.lake_read_bars(str(lake), "US", "D1", day)["rows"]


def test_ledger_history_goes_in_front_of_the_lake_rows_once(tmp_path, capsys) -> None:
    state, lake = tmp_path / "us_state", tmp_path / "canonical"
    files = [
        _ledger(state, "20160906", {"AAA": [10.123449, 10.5, 9.9, 10.25, 1000.0], "KEEP": [5.0, 5.0, 5.0, 5.0, 10.0]}),
        _ledger(state, "20160907", {"AAA": [10.25, 10.6, 10.0, 10.5, 1200.4], "KEEP": [5.0, 5.0, 5.0, 5.0, 10.0],
                                    "BAD": [10.0, 9.0, 11.0, 10.0, 1.0]}),
        _ledger(state, "20240903", {"AAA": [100.0, 101.0, 99.0, 100.5, 1.0]}),
    ]
    before = _digest(files)
    # KEEP already has a migrated chart-series row on 2016-09-07; September 2024 has KIS prints (ZZZ,
    # and AAA from 2024-09-04 — AAA's 2024-09-03 ledger bar is in front of it, so it goes in).
    seed_us_d1(lake, {"KEEP": {date(2016, 9, 7): 5.5}}, pit_ns=FETCHED_NS, source="kis_us_daily_history",
               covered=())
    seed_us_d1(lake, {"ZZZ": {date(2024, 9, 3): 50.0}, "AAA": {date(2024, 9, 4): 101.0}}, pit_ns=FETCHED_NS)
    kis_before = {(r["instrument_id"], r["ts_ns"]): r for r in _rows(lake, "2024-09-03")}
    sept_partition = "market=US/tf=D1/period=2024-09"
    sept_lineage_before = set(stockcore.lake_generation_lineage(str(lake), "bars", sept_partition)["source_revisions"])
    argv = ["--lake-root", str(lake), "--us-state-dir", str(state), "--part", "ohlcv"]

    assert migrate.main(argv) == 0  # dry run
    assert len(_rows(lake, "2016-09-06")) == 1
    out = capsys.readouterr().out
    assert "2016-09 dry-run 새 행 3" in out and "2024-09 dry-run 새 행 1" in out
    assert "건너뜀" not in out

    assert migrate.main([*argv, "--commit", "--no-gc"]) == 0
    rows = {(r["instrument_id"], r["ts_ns"]): r for r in _rows(lake, "2016-09-06")}
    aaa = sorted((r for (s, _), r in rows.items() if s == "AAA"), key=lambda r: r["ts_ns"])
    assert [(r["open"], r["close"], r["price_scale"], r["volume"]) for r in aaa] == [
        (101234, 102500, 4, 1000), (102500, 105000, 4, 1200)]
    assert {r["source_id"] for r in aaa} == {"yfinance_adjusted_history"}
    assert {(r["quality"], r["pit_available_at_ns"], r["turnover"]) for r in aaa} == {("DEGRADED", FETCHED_NS, None)}
    keep = sorted((r for (s, _), r in rows.items() if s == "KEEP"), key=lambda r: r["ts_ns"])
    assert [r["source_id"] for r in keep] == ["yfinance_adjusted_history", "kis_us_daily_history"]
    assert not any(s == "BAD" for s, _ in rows)  # inverted bar left out
    lineage = stockcore.lake_generation_lineage(str(lake), "bars", "market=US/tf=D1/period=2016-09")
    added = [e for e in lineage["source_revisions"] if not e.startswith("test:")]
    assert len([e for e in added if e.startswith("legacy-chart-series:us_market_ohlcv_history:2016-09:")]) == 1
    assert all(e.startswith(("legacy-chart-series:", "id-scheme:")) for e in added)
    # September 2024: AAA's ledger bar in front of its first KIS print, the KIS rows carried unchanged.
    september = {(r["instrument_id"], r["ts_ns"]): r for r in _rows(lake, "2024-09-03")}
    assert {k: september[k] for k in kis_before} == kis_before
    added_sept = [r for k, r in september.items() if k not in kis_before]
    assert [(r["instrument_id"], r["source_id"], r["close"]) for r in added_sept] == [
        ("AAA", "yfinance_adjusted_history", 1_005_000)]
    sept_lineage = stockcore.lake_generation_lineage(str(lake), "bars", sept_partition)["source_revisions"]
    sept_added = sorted(set(sept_lineage) - sept_lineage_before)
    assert len(sept_added) == 1 and sept_added[0].startswith("legacy-chart-series:us_market_ohlcv_history:2024-09:")

    generation = lineage["generation"]
    assert migrate.main([*argv, "--commit", "--no-gc"]) == 0
    assert stockcore.lake_current_generation(str(lake), "bars", "market=US/tf=D1/period=2016-09") == generation
    assert "이미 이관됨" in capsys.readouterr().out
    assert _digest(files) == before


def test_the_breadth_ledger_becomes_method_one_features(tmp_path) -> None:
    state, features = tmp_path / "us_state", tmp_path / "features"
    state.mkdir()
    (state / "us_breadth_daily.json").write_text(json.dumps({"sessions": {
        "20261001": {"session": "20261001", "member_count": 5744, "advances": 2802, "declines": 2758,
                     "above_ma50_pct": 25.642, "above_ma50_counted": 5298, "nh_nl_ratio": None,
                     "blank_reasons": ["AD_NO_PRIOR_SESSION:3"], "computed_at_utc": "2026-10-01T20:06:00+00:00"},
    }}), encoding="utf-8")
    argv = ["--lake-root", str(tmp_path / "canonical"), "--features-root", str(features),
            "--us-state-dir", str(state), "--part", "breadth", "--commit", "--no-gc"]
    assert migrate.main(argv) == 0
    partition = stockcore.market_features_partition("US", int(datetime(2026, 10, 1, tzinfo=UTC).timestamp()) * 10**9)
    rows = {r["feature_id"]: r for r in stockcore.lake_read_features(str(features), partition)["rows"]}
    assert rows["us_breadth_advances"]["value_raw"] == 2802
    assert rows["us_breadth_above_ma50_pct"]["value"] == 25.642
    assert rows["us_breadth_above_ma50_pct"]["sample_n"] == 5298
    assert {r["feature_version"] for r in rows.values()} == {"1.0.0"}
    assert "us_breadth_nh_nl_ratio" not in rows  # blank = no row
    generation = stockcore.lake_current_generation(str(features), "features", partition)
    assert migrate.main(argv) == 0
    assert stockcore.lake_current_generation(str(features), "features", partition) == generation
