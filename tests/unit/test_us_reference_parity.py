"""us_reference_parity (T4.12) — the switch gate, on a small data root written the way the jobs and the lake write it.

* Three listings both sides agree on: CLEAN once the SIC table is REVIEWED, NOT_CLEAN (sector) while it is
  PROPOSED — the gate does not open on an unreviewed table (the repository's is REVIEWED since 2026-10-18).
* The KIS session is found by matching the screener's ``lastsale``, not by its fetch date.
* A data root without ``sec_facts.v1`` reads every cap as ``SEC_FACTS_NOT_READ`` — never a pass.
* Low free memory stops the run with what it has (exit 4); nothing is written under the data root.
"""
from __future__ import annotations

import importlib.util
import json
import shutil
import sys
from datetime import UTC, date, datetime
from pathlib import Path

import pyarrow as pa
import pytest

from tests.unit.test_us_open_reference import write_partition

_REPO = Path(__file__).resolve().parents[2]
NS = 1_000_000_000
NOW = datetime(2026, 10, 18, 0, 30, tzinfo=UTC)


def _load():
    spec = importlib.util.spec_from_file_location("us_reference_parity_under_test", _REPO / "scripts" / "ops" / "us_reference_parity.py")
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    return module


parity = _load()


def _ns(text: str) -> int:
    return int(datetime.fromisoformat(text).replace(tzinfo=UTC).timestamp() * NS)


def _days(text: str) -> int:
    return (date.fromisoformat(text) - date(1970, 1, 1)).days


LISTINGS = {  # symbol: (exchange, cik, sic, screener sector, shares, closes by session)
    "AAA": ("NASDAQ", 1, "3674", "Technology", 1e9, {"2026-10-13": 10.0, "2026-10-14": 11.0, "2026-10-15": 12.0, "2026-10-16": 13.0}),
    "BBB": ("NYSE", 2, "2834", "Health Care", 2e9, {"2026-10-13": 20.0, "2026-10-14": 21.0, "2026-10-15": 22.0, "2026-10-16": 23.0}),
    "CCC": ("NASDAQ", 3, "6022", "Finance", 5e8, {"2026-10-13": 30.0, "2026-10-14": 31.0, "2026-10-15": 32.0, "2026-10-16": 33.0}),
}


def data_root(tmp: Path, *, sec_facts: bool = True) -> Path:
    root = tmp / "data"
    state = root / "state"
    (state / "us_universe").mkdir(parents=True)
    master = {"schema_version": "us_universe_master.v1", "source": "nasdaqtrader_symbol_directory", "source_date": "20261017",
              "filter_revision": "common_stock_name_markers.v4", "fetched_at_utc": "2026-10-17T12:30:01+00:00", "counts": {},
              "korean_names": {}, "symbols": [{"symbol": s, "name": f"{s} Inc. - Common Stock", "name_ko": "", "name_en": "",
                                               "exchange": v[0]} for s, v in LISTINGS.items()]}
    (state / "us_universe_master.json").write_text(json.dumps(master), encoding="utf-8")
    dictionary = {"schema": "symbol_dictionary.v1", "markets": {"US": {"as_of": "2026-10-17", "rows": {
        s: ["", f"{s} INC", v[0], "STOCK"] for s, v in LISTINGS.items()}}}}
    (state / "symbol_dictionary.json").write_text(json.dumps(dictionary), encoding="utf-8")
    (state / "us_cik_map.json").write_text(json.dumps({"map": {s: v[1] for s, v in LISTINGS.items()}}), encoding="utf-8")

    universe = root / "us" / "observe" / "universe"
    universe.mkdir(parents=True)
    rows = [{"symbol": s, "lastsale": f"${v[5]['2026-10-15']}", "marketCap": str(v[4] * v[5]["2026-10-15"]),
             "sector": v[3], "industry": "x"} for s, v in LISTINGS.items()]
    (universe / "nasdaq_screener.json").write_text(json.dumps({"fetched_date": "20261017", "rows": rows}), encoding="utf-8")
    (universe / "nasdaqlisted.txt").write_text(
        "Symbol|Security Name|Market Category|Test Issue|Financial Status|Round Lot Size|ETF|NextShares\n"
        + "".join(f"{s}|{s} Inc. - Common Stock|Q|N|N|100|N|N\n" for s, v in LISTINGS.items() if v[0] == "NASDAQ")
        + "File Creation Time: 1017202608:46|||||||\n", encoding="utf-8")
    (root / "us" / "observe" / "sec_facts").mkdir(parents=True)

    analysis = root / "lake" / "analysis"
    ref = [{"instrument_id": s, "market": "US", "as_of_date": _days("2026-10-17"), "source_id": "nasdaq_screener",
            "sector": v[3], "industry": "x", "market_cap": v[4] * v[5]["2026-10-15"], "listed_shares": None,
            "shares_basis": None, "shares_as_of": None, "issuer_code": None, "available_at_ns": None,
            "ingested_at_ns": _ns("2026-10-17T00:00:00"), "quality": "HEALTHY", "revision": 0} for s, v in LISTINGS.items()]
    write_partition(analysis / "instrument_reference" / "market=US" / "period=2026-10", pa.Table.from_pylist(ref, schema=pa.schema([
        ("instrument_id", pa.string()), ("market", pa.string()), ("as_of_date", pa.date32()), ("source_id", pa.string()),
        ("sector", pa.string()), ("industry", pa.string()), ("market_cap", pa.float64()), ("listed_shares", pa.float64()),
        ("shares_basis", pa.string()), ("shares_as_of", pa.date32()), ("issuer_code", pa.string()),
        ("available_at_ns", pa.int64()), ("ingested_at_ns", pa.int64()), ("quality", pa.string()), ("revision", pa.uint32()),
    ])))
    write_partition(analysis / "sec_filers" / "market=US" / "bucket=00", pa.table({
        "market": ["US"] * 3, "cik": pa.array([v[1] for v in LISTINGS.values()], pa.int64()),
        "read_at_ns": pa.array([_ns("2026-10-10T00:00:00")] * 3, pa.int64()), "name": list(LISTINGS),
        "sic": [v[2] for v in LISTINGS.values()], "sic_description": ["a", "b", "c"],
        "tickers": [[s] for s in LISTINGS], "exchanges": [["Nasdaq"]] * 3,
    }))
    # The filings list read (the closed-end fund signals' forms; none of these files one).
    write_partition(analysis / "sec_filings" / "market=US" / "bucket=00", pa.table({
        "market": ["US"], "cik": pa.array([1], pa.int64()), "accession": ["q-1"], "form": ["10-Q"],
        "filing_date": pa.array([_days("2026-08-01")], pa.date32()), "accepted_at_ns": pa.array([_ns("2026-08-01T20:00:00")], pa.int64()),
        "first_seen_ns": pa.array([_ns("2026-10-01T00:00:00")], pa.int64()),
    }))
    if sec_facts:
        write_partition(analysis / "sec_facts" / "market=US" / "bucket=00", pa.table({
            "instrument_id": list(LISTINGS), "cik": pa.array([v[1] for v in LISTINGS.values()], pa.int64()),
            "taxonomy": ["dei"] * 3, "tag": ["EntityCommonStockSharesOutstanding"] * 3, "unit": ["shares"] * 3,
            "period_start": pa.array([None] * 3, pa.date32()), "period_end": pa.array([_days("2026-07-20")] * 3, pa.date32()),
            "value": [v[4] for v in LISTINGS.values()], "fy": pa.array([2026] * 3, pa.int32()), "fp": ["Q2"] * 3,
            "form": ["10-Q"] * 3, "filed": pa.array([_days("2026-08-01")] * 3, pa.date32()), "accn": ["a"] * 3,
            "frame": pa.array([None] * 3, pa.string()), "fetched_at_ns": pa.array([_ns("2026-10-01T00:00:00")] * 3, pa.int64()),
        }))

    bars = []
    for s, v in LISTINGS.items():
        for day, price in v[5].items():
            bars.append({"instrument_id": s, "market": "US", "ts_ns": _ns(f"{day}T13:30:00"), "close": int(price * 10_000),
                         "price_scale": 4, "pit_available_at_ns": _ns(f"{day}T23:00:00"), "quality": "HEALTHY",
                         "source_id": "kis_overseas_dailyprice", "revision": 0})
    write_partition(root / "lake" / "canonical" / "bars" / "market=US" / "tf=D1" / "period=2026-10", pa.Table.from_pylist(bars, schema=pa.schema([
        ("instrument_id", pa.string()), ("market", pa.string()), ("ts_ns", pa.int64()), ("close", pa.int64()),
        ("price_scale", pa.uint8()), ("pit_available_at_ns", pa.int64()), ("quality", pa.string()), ("source_id", pa.string()),
        ("revision", pa.uint32()),
    ])))

    version = {"version": "2026-10-16", "as_of": "2026-10-15", "known_at": "2026-10-16T22:40:00Z", "rule": "us_liquidity_floor.v2"}
    (state / "us_universe" / "US_LIQUIDITY_FLOOR@2026-10-16.json").write_text(json.dumps(version), encoding="utf-8")
    import pyarrow.parquet as pq

    pq.write_table(pa.table({
        "instrument_id": list(LISTINGS), "verdict": ["MEMBER"] * 3, "adv20_usd": [5e7] * 3,
        "market_cap_usd": [v[4] * v[5]["2026-10-15"] for v in LISTINGS.values()],
    }), state / "us_universe" / "US_LIQUIDITY_FLOOR@2026-10-16.0123456789abcdef.evidence.parquet")
    return root


def table_config(tmp: Path, state: str) -> Path:
    config = tmp / f"cfg-{state}" / "config"
    config.mkdir(parents=True)
    shutil.copy(_REPO / "config" / "atlas_taxonomy.v1.json", config)
    table = json.loads((_REPO / "config" / "us_sic_sector.v1.json").read_text(encoding="utf-8"))
    table["review"]["state"] = state
    (config / "us_sic_sector.v1.json").write_text(json.dumps(table), encoding="utf-8")
    return config.parent


def reviewed_config(tmp: Path) -> Path:
    return table_config(tmp, "REVIEWED")


def _snapshot(root: Path) -> dict[str, int]:
    return {str(p.relative_to(root)): p.stat().st_mtime_ns for p in root.rglob("*") if p.is_file()}


def test_listings_both_sides_agree_on_pass_the_gate_only_with_a_reviewed_table(tmp_path: Path) -> None:
    root = data_root(tmp_path)
    before = _snapshot(root)
    out = tmp_path / "out" / "parity.json"
    assert parity.main(["--data-root", str(root), "--out", str(out), "--config-root", str(reviewed_config(tmp_path)), "--gate"], now=NOW) == 0
    report = json.loads(out.read_text(encoding="utf-8"))
    assert report["verdict"] == "CLEAN", report["failing_sections"]
    assert report["cap"]["session"] == "2026-10-15" and report["cap"]["session_match_share"] == 1.0
    assert report["cap"]["tally"] == {"within": 3}
    assert report["sector"]["tally"] == {"same": 3}
    assert report["universe"]["member_flips"] == 0
    assert report["master"]["both"] == 3
    assert _snapshot(root) == before  # read-only

    # An unreviewed table keeps the gate shut on the sector section alone.
    assert parity.main(["--data-root", str(root), "--out", str(out), "--config-root", str(table_config(tmp_path, "PROPOSED")),
                        "--gate"], now=NOW) == 6
    report = json.loads(out.read_text(encoding="utf-8"))
    assert report["failing_sections"] == ["sector"]
    assert report["sector"]["blockers"] == ["SIC table review state PROPOSED"]


def test_without_sec_facts_every_cap_is_unknown_and_the_gate_stays_shut(tmp_path: Path) -> None:
    root = data_root(tmp_path, sec_facts=False)
    out = tmp_path / "parity.json"
    assert parity.main(["--data-root", str(root), "--out", str(out), "--config-root", str(reviewed_config(tmp_path)), "--gate"], now=NOW) == 6
    report = json.loads(out.read_text(encoding="utf-8"))
    assert report["cap"]["new_unknown_by_cause"] == {"SEC_FACTS_NOT_READ": 3}
    assert set(report["failing_sections"]) == {"cap", "universe"}
    assert report["universe"]["availability"].startswith("SEC_FACTS_NOT_READ")


def test_low_free_memory_stops_the_run(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    root = data_root(tmp_path)
    monkeypatch.setattr(parity, "FREE_GB", lambda: 1.0)
    out = tmp_path / "parity.json"
    assert parity.main(["--data-root", str(root), "--out", str(out), "--config-root", str(_REPO)], now=NOW) == 4
    report = json.loads(out.read_text(encoding="utf-8"))
    assert report["stopped"].startswith("LOW_MEMORY") and report["verdict"] == "NOT_CLEAN"


def test_the_report_may_not_be_written_into_the_lake(tmp_path: Path) -> None:
    root = data_root(tmp_path)
    assert parity.main(["--data-root", str(root), "--out", str(root / "lake" / "x.json")], now=NOW) == 1


def test_the_delisting_section_shows_each_massive_close_against_the_allowed_evidence(tmp_path: Path) -> None:
    import gzip

    root = data_root(tmp_path)
    state = root / "state"
    folder = state / "us_identity" / "archive" / "date=2026-10-16"
    folder.mkdir(parents=True)
    (folder / "manifest.json").write_text(json.dumps({"sources": [{"name": "company_tickers.json",
                                                                   "received_at_ns": _ns("2026-10-16T22:40:00")}]}), encoding="utf-8")
    (folder / "company_tickers.json.gz").write_bytes(gzip.compress(json.dumps(
        {"0": {"cik_str": 1604778, "ticker": "QRVO", "title": "Qorvo"}, "1": {"cik_str": 7, "ticker": "GONE", "title": "Gone"}}).encode()))
    reports = state / "symbol_master" / "us_daily"
    reports.mkdir(parents=True)
    (reports / "2026-10-16.json").write_text(json.dumps({"date": "2026-10-16", "inactive_source": "lists/date=2026-10-16/inactive.parquet",
        "pending_absence": [], "items": [
            {"kind": "DELISTED", "ticker": "QRVO", "basis": "MASSIVE", "evidence": "massive:2026-10-15", "closes_window": True},
            {"kind": "DELISTED", "ticker": "GONE", "basis": "MASSIVE", "evidence": "massive:2026-10-15", "closes_window": True},
            {"kind": "LISTED", "ticker": "NEWCO", "basis": "ROSTER", "evidence": "roster", "closes_window": False}]}), encoding="utf-8")
    write_partition(root / "lake" / "analysis" / "sec_filings" / "market=US" / "bucket=02", pa.table({
        "market": ["US"], "cik": pa.array([1604778], pa.int64()), "accession": ["0001193125-26-400001"], "form": ["25-NSE"],
        "filing_date": pa.array([_days("2026-10-15")], pa.date32()), "accepted_at_ns": pa.array([_ns("2026-10-15T21:00:00")], pa.int64()),
        "first_seen_ns": pa.array([_ns("2026-10-16T01:00:00")], pa.int64()),
    }))
    out = tmp_path / "parity.json"
    assert parity.main(["--data-root", str(root), "--out", str(out), "--config-root", str(_REPO)], now=NOW) == 0
    section = json.loads(out.read_text(encoding="utf-8"))["delisting"]
    closes = {c["ticker"]: (c["after_sec"], c["after_kis_now"]) for c in section["days"][0]["closes"]}
    assert closes == {"QRVO": ("SEC_FILING", "ABSENT"), "GONE": ("NO_SEC_FILING", "ABSENT")}
    assert section["totals"]["massive_closes_after_sec:SEC_FILING"] == 1


def test_a_bdc_the_directory_names_is_excluded_by_its_sic_and_counted_by_the_master_check(tmp_path: Path) -> None:
    root = data_root(tmp_path)
    state = root / "state"
    # ARCC: in KIS as a stock, in the directory as a closed-end fund; its filer's SIC is 6726.
    dictionary = json.loads((state / "symbol_dictionary.json").read_text(encoding="utf-8"))
    dictionary["markets"]["US"]["rows"]["ARCC"] = ["", "ARES CAPITAL CORP", "NASDAQ", "STOCK"]
    (state / "symbol_dictionary.json").write_text(json.dumps(dictionary), encoding="utf-8")
    cik = json.loads((state / "us_cik_map.json").read_text(encoding="utf-8"))
    cik["map"]["ARCC"] = 1287750
    (state / "us_cik_map.json").write_text(json.dumps(cik), encoding="utf-8")
    listed = root / "us" / "observe" / "universe" / "nasdaqlisted.txt"
    listed.write_text(listed.read_text(encoding="utf-8").replace(
        "File Creation Time", "ARCC|Ares Capital Corporation - Closed End Fund|Q|N|N|100|N|N\nFile Creation Time"), encoding="utf-8")
    write_partition(root / "lake" / "analysis" / "sec_filers" / "market=US" / "bucket=06", pa.table({
        "market": ["US"], "cik": pa.array([1287750], pa.int64()), "read_at_ns": pa.array([_ns("2026-10-10T00:00:00")], pa.int64()),
        "name": ["ARES CAPITAL CORP"], "sic": ["6726"], "sic_description": ["x"], "tickers": [["ARCC"]], "exchanges": [["Nasdaq"]],
    }))
    out = tmp_path / "parity.json"
    assert parity.main(["--data-root", str(root), "--out", str(out), "--config-root", str(reviewed_config(tmp_path)), "--gate"], now=NOW) == 0
    master = json.loads(out.read_text(encoding="utf-8"))["master"]
    assert master["closed_end_fund_excluded"] == {"count": 1, "by_signal": {"SIC_6726": 1}, "sec_filers_read": True,
                                                  "sec_filings_read": True}
    assert master["descriptor_admitted"] == 0 and master["passes"]
