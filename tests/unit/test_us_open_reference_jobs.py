"""The two producer switches of T4.12, offline — both default to the old source; the open path calls neither the
Nasdaq.com screener nor the nasdaqtrader directory.

* ``analysis_universe.py --us-reference open`` stages ``sec_sic_sector`` and ``sec_shares_kis_close`` rows from the
  lake (``sec_filers.v1``, ``sec_facts.v1``, the KIS daily bars) and counts each unknown by its cause; the default
  stages the screener's rows as before.
* ``symbol_dictionary.py --us-master kis`` writes ``us_universe_master.json`` and ``us_etp_master.json`` from the KIS
  overseas masters of the same download.
"""
from __future__ import annotations

import importlib.util
import json
import sqlite3
import sys
from datetime import UTC, date, datetime
from pathlib import Path

import pyarrow as pa
import pytest

from stockbot.markets.us.sources import us_sector_provider
from stockbot.markets.us.sources.kis_us_symbol_master import KisUsSymbolName
from tests.unit.test_us_open_reference import write_partition

_REPO = Path(__file__).resolve().parents[2]
_JOBS = _REPO / "scripts" / "ops" / "data_jobs"
NS = 1_000_000_000
NOW = datetime(2026, 10, 17, 23, 30, tzinfo=UTC)


def _load(name: str):
    if str(_JOBS) not in sys.path:
        sys.path.insert(0, str(_JOBS))
    spec = importlib.util.spec_from_file_location(f"open_reference_job_{name}", _JOBS / f"{name}.py")
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    return module


analysis_universe = _load("analysis_universe")
symbol_dictionary = _load("symbol_dictionary")


def _ns(text: str) -> int:
    return int(datetime.fromisoformat(text).replace(tzinfo=UTC).timestamp() * NS)


def _days(text: str) -> int:
    return (date.fromisoformat(text) - date(1970, 1, 1)).days


def _bars(root: Path, prices: dict[str, float]) -> None:
    rows = []
    for symbol, price in prices.items():
        for day in ("2026-10-14", "2026-10-15", "2026-10-16"):
            rows.append({"instrument_id": symbol, "market": "US", "ts_ns": _ns(f"{day}T13:30:00"), "close": int(price * 10_000),
                         "price_scale": 4, "pit_available_at_ns": _ns(f"{day}T23:00:00"), "quality": "HEALTHY",
                         "source_id": "kis_overseas_dailyprice", "revision": 0})
    write_partition(root / "lake" / "canonical" / "bars" / "market=US" / "tf=D1" / "period=2026-10", pa.Table.from_pylist(rows, schema=pa.schema([
        ("instrument_id", pa.string()), ("market", pa.string()), ("ts_ns", pa.int64()), ("close", pa.int64()),
        ("price_scale", pa.uint8()), ("pit_available_at_ns", pa.int64()), ("quality", pa.string()), ("source_id", pa.string()),
        ("revision", pa.uint32()),
    ])))


@pytest.fixture
def us_root(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> Path:
    state = tmp_path / "state"
    state.mkdir()
    (state / "us_universe_master.json").write_text(json.dumps({"source_date": "20261017", "fetched_at_utc": "2026-10-17T12:30:00+00:00",
        "symbols": [{"symbol": "AAA", "name": "AAA Inc. - Common Stock", "name_en": "AAA INC", "exchange": "NASDAQ"},
                    {"symbol": "BBB", "name": "BBB Corp. - Common Stock", "name_en": "BBB CORP", "exchange": "NYSE"}]}), encoding="utf-8")
    (state / "us_cik_map.json").write_text(json.dumps({"source_date": "20261017", "map": {"AAA": 1, "BBB": 2}}), encoding="utf-8")
    analysis = tmp_path / "lake" / "analysis"
    write_partition(analysis / "sec_filers" / "market=US" / "bucket=01", pa.table({
        "market": ["US"], "cik": pa.array([1], pa.int64()), "read_at_ns": pa.array([_ns("2026-10-10T00:00:00")], pa.int64()),
        "name": ["AAA"], "sic": ["3674"], "sic_description": ["Semiconductors & Related Devices"],
        "tickers": [["AAA"]], "exchanges": [["Nasdaq"]],
    }))
    write_partition(analysis / "sec_facts" / "market=US" / "bucket=02", pa.table({
        "instrument_id": ["AAA"], "cik": pa.array([1], pa.int64()), "taxonomy": ["dei"], "tag": ["EntityCommonStockSharesOutstanding"],
        "unit": ["shares"], "period_start": pa.array([None], pa.date32()), "period_end": pa.array([_days("2026-07-20")], pa.date32()),
        "value": [1e9], "fy": pa.array([2026], pa.int32()), "fp": ["Q2"], "form": ["10-Q"],
        "filed": pa.array([_days("2026-08-01")], pa.date32()), "accn": ["a"], "frame": pa.array([None], pa.string()),
        "fetched_at_ns": pa.array([_ns("2026-10-01T00:00:00")], pa.int64()),
    }))
    _bars(tmp_path, {"AAA": 12.5, "BBB": 40.0})
    # The deep documents' periods are another unit's input (and a binding the installed wheel may lack).
    from stockbot.shared import analysis_lake

    monkeypatch.setattr(analysis_lake, "deep_buckets", lambda: 0)
    return tmp_path


def _reference_rows(root: Path) -> list[tuple]:
    conn = sqlite3.connect(root / "state" / "analysis_universe" / "US.sqlite")
    try:
        return conn.execute(
            "SELECT instrument_id, source_id, as_of_date, sector, sector_code, industry, market_cap, listed_shares, "
            "shares_basis, shares_as_of FROM reference_rows WHERE source_id IN ('sec_sic_sector', 'sec_shares_kis_close', 'nasdaq_screener') "
            "ORDER BY instrument_id, source_id").fetchall()
    finally:
        conn.close()


def _counts(root: Path) -> dict[str, int]:
    conn = sqlite3.connect(root / "state" / "analysis_universe" / "US.sqlite")
    try:
        return dict(conn.execute("SELECT key, value FROM run_counts WHERE run_id LIKE 'US-%'"))
    finally:
        conn.close()


def test_the_open_reference_stages_sec_sector_and_cap_rows_and_never_calls_the_screener(us_root: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    def no_screener(**_: object):
        raise AssertionError("the open path must not call the Nasdaq.com screener")

    monkeypatch.setattr(us_sector_provider, "load_us_sectors", no_screener)
    code = analysis_universe.main(["--market", "US", "--data-root", str(us_root), "--no-compute", "--no-network",
                                   "--us-reference", "open"], now=NOW)
    assert code == analysis_universe.EXIT_OK
    assert _reference_rows(us_root) == [
        ("AAA", "sec_shares_kis_close", "2026-10-16", None, None, None, pytest.approx(1e9 * 12.5), None,
         "SEC_COMMON_OUTSTANDING", "2026-07-20"),
        ("AAA", "sec_sic_sector", "2026-10-17", "Technology", "3674", "Semiconductors & Related Devices", None, None, None, None),
    ]
    counts = _counts(us_root)
    assert counts["open_sector_known"] == 1 and counts["open_sector_unknown_sec_filer_not_read"] == 1
    assert counts["open_cap_known"] == 1 and counts["open_cap_unknown_sec_shares_not_read"] == 1


def test_the_default_still_stages_the_screener_and_no_open_row(us_root: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    rows = {"AAA": us_sector_provider.UsSectorRow("AAA", "Technology", 1.2e10, "Semiconductors")}
    monkeypatch.setattr(us_sector_provider, "load_us_sectors", lambda **_: us_sector_provider.UsSectorMap(rows=rows))
    assert analysis_universe.main(["--market", "US", "--data-root", str(us_root), "--no-compute", "--no-network"], now=NOW) == 0
    assert [(r[0], r[1]) for r in _reference_rows(us_root)] == [("AAA", "nasdaq_screener")]


def test_the_kis_master_replaces_the_directory_documents(tmp_path: Path) -> None:
    (tmp_path / "state").mkdir()
    (tmp_path / "state" / "us_cik_map.json").write_text(json.dumps({"map": {"AAPL": 320193, "NEWCO": 9}}), encoding="utf-8")
    _bars(tmp_path, {"AAPL": 342.0})
    names = {
        "AAPL": KisUsSymbolName("AAPL", "애플", "APPLE INC", "NASDAQ", "2"),
        "AAPLW": KisUsSymbolName("AAPLW", "x", "APPLE INC C/WTS", "NASDAQ", "2"),
        "NEWCO": KisUsSymbolName("NEWCO", "", "NEW CO INC", "NYSE", "2"),
        "DOMO": KisUsSymbolName("DOMO", "도모", "DOMO INC", "NASDAQ", "2"),  # no bar, no SEC ticker
        "SPY": KisUsSymbolName("SPY", "SPDR", "SPDR S&P 500 ETF TRUST", "AMEX", "3"),
    }

    def no_directory(url: str) -> str:
        raise AssertionError(f"the KIS path must not read the nasdaqtrader directory ({url})")

    deps = symbol_dictionary.Deps(
        get_bytes=lambda url: b"", us_names=lambda types: {s: i for s, i in names.items() if i.security_type in types},
        nasdaq_get=no_directory, now=lambda: NOW, runner_universe=lambda: (None, []),
    )
    assert symbol_dictionary.main(["--markets", "US", "--data-root", str(tmp_path), "--us-master", "kis"], deps=deps) == 0
    master = json.loads((tmp_path / "state" / "us_universe_master.json").read_text(encoding="utf-8"))
    assert (master["source"], master["filter_revision"]) == ("kis_overseas_master", "kis_common_stock.v1")
    assert [(s["symbol"], s["exchange"], s["name_ko"]) for s in master["symbols"]] == [("AAPL", "NASDAQ", "애플"), ("NEWCO", "NYSE", "")]
    assert master["counts"]["dropped_warrant"] == 1 and master["counts"]["dropped_unverified"] == 1
    etp = json.loads((tmp_path / "state" / "us_etp_master.json").read_text(encoding="utf-8"))
    assert [(s["symbol"], s["instrument_class"]) for s in etp["symbols"]] == [("SPY", "ETP")]


def test_a_kis_built_master_is_staged_under_its_own_source_id(us_root: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    path = us_root / "state" / "us_universe_master.json"
    master = json.loads(path.read_text(encoding="utf-8"))
    master["source"] = "kis_overseas_master"
    path.write_text(json.dumps(master), encoding="utf-8")
    monkeypatch.setattr(us_sector_provider, "load_us_sectors", lambda **_: us_sector_provider.UsSectorMap(rows={}))
    assert analysis_universe.main(["--market", "US", "--data-root", str(us_root), "--no-compute", "--no-network"], now=NOW) == 0
    conn = sqlite3.connect(us_root / "state" / "analysis_universe" / "US.sqlite")
    try:
        sources = {row[0] for row in conn.execute("SELECT source_id FROM reference_rows WHERE name IS NOT NULL")}
    finally:
        conn.close()
    assert sources == {"kis_overseas_master"}


def test_the_open_run_leaves_a_day_cache_the_screener_cache_readers_take(us_root: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    from stockbot.markets.us.sources import us_open_reference as uo

    monkeypatch.setattr(us_sector_provider, "load_us_sectors", lambda **_: pytest.fail("no screener"))
    assert analysis_universe.main(["--market", "US", "--data-root", str(us_root), "--no-compute", "--no-network",
                                   "--us-reference", "open"], now=NOW) == 0
    universe = us_root / "us" / "observe" / "universe"
    loaded = uo.load_open_us_sectors(universe, today_yyyymmdd="20261017")
    assert loaded.rows["AAA"].sector == "Technology" and loaded.rows["AAA"].market_cap_usd == pytest.approx(1.25e10)
    assert loaded.rows["BBB"].sector == "" and loaded.rows["BBB"].market_cap_usd is None
    assert loaded.counts["source"] == "sec_sic_sector+sec_shares_kis_close"
    with pytest.raises(ValueError, match="not 20261018"):
        uo.load_open_us_sectors(universe, today_yyyymmdd="20261018")
    investor_flow = _load("investor_flow")
    sectors, source, reason = investor_flow._screener_sectors(us_root, NOW, open_reference=True)
    assert (sectors, source, reason) == ({"AAA": "Technology"}, "us_open_reference.json(당일 캐시)", None)


def test_the_jobs_defaults_follow_the_one_python_switch(monkeypatch: pytest.MonkeyPatch) -> None:
    """``us_open_reference.US_REFERENCE`` is the mirror of the Rust switch constants; the switch commit
    flips it with them, and the jobs' flags default to it (no task argument to change at the switch)."""
    from stockbot.markets.us.sources import us_open_reference as uo

    assert uo.US_REFERENCE == "nasdaq"  # until the gated switch commit
    assert analysis_universe.build_parser().parse_args(["--market", "US"]).us_reference == "nasdaq"
    assert symbol_dictionary.build_parser().parse_args([]).us_master == "nasdaqtrader"
    assert uo.identity_source() == "nasdaq_symbol_directory+nasdaq_screener"
    monkeypatch.setattr(uo, "US_REFERENCE", "open")
    assert analysis_universe.build_parser().parse_args(["--market", "US"]).us_reference == "open"
    assert symbol_dictionary.build_parser().parse_args([]).us_master == "kis"
    assert _load("investor_flow").build_parser().parse_args(["--market", "US"]).us_reference == "open"
    assert _load("us_market_daily").build_parser().parse_args([]).us_reference == "open"
    assert uo.identity_source() == "kis_overseas_master+sec_sic_sector+sec_shares_kis_close"
