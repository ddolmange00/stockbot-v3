"""us_open_reference (T4.12) — the US sector, cap and listing master from allowed sources, offline.

The cases are the measured ones of 2026-10-17/18 (``scripts/ops/us_reference_parity.py`` on the live data):
KIS master names that are not common stock, a company named for a security word, the share count's
defects that make an unchecked weighted average unusable, the share-class and depositary units, a
reverse split after the count's date, and a KIS listing that stopped trading. Lake fixtures are written
the way the lake writes them (``CURRENT`` → ``_manifests/gen-0000000001.json`` → ``gen-1/part-0000.parquet``).
"""
from __future__ import annotations

import json
from datetime import UTC, date, datetime
from pathlib import Path

import pyarrow as pa
import pyarrow.parquet as pq
import pytest

from stockbot.markets.us.sources import us_open_reference as o

_REPO = Path(__file__).resolve().parents[2]
NS = 1_000_000_000


def _ns(text: str) -> int:
    return int(datetime.fromisoformat(text).replace(tzinfo=UTC).timestamp() * NS)


def write_partition(partition: Path, table: pa.Table) -> None:
    (partition / "gen-1").mkdir(parents=True)
    (partition / "_manifests").mkdir()
    pq.write_table(table, partition / "gen-1" / "part-0000.parquet")
    (partition / "_manifests" / "gen-0000000001.json").write_text(
        json.dumps({"generation": 1, "files": [{"path": "part-0000.parquet"}]}), encoding="utf-8")
    (partition / "CURRENT").write_text("1", encoding="utf-8")


def _days(text: str) -> int:
    return (date.fromisoformat(text) - date(1970, 1, 1)).days


# ── the SIC table ────────────────────────────────────────────────────────────────────────────


@pytest.fixture(scope="module")
def table() -> o.SicTable:
    return o.load_sic_table(_REPO / o.SIC_TABLE_FILE, _REPO / o.TAXONOMY_FILE)


def test_the_declared_table_places_codes_by_the_narrowest_range_into_atlas_labels(table: o.SicTable) -> None:
    assert table.review_state == "REVIEWED"  # lead a2 + f1 check, 2026-10-18
    resolve = lambda sic: (lambda r: (table.label(r[0]) if r[0] else None, r[1]))(table.resolve(sic))  # noqa: E731
    assert resolve("2834") == ("Health Care", None)  # pharmaceutical preparations, inside 2800-2899 chemicals
    assert resolve("2860") == ("Basic Materials", None)
    assert resolve("3674") == ("Technology", None)
    assert resolve("3713") == ("Industrials", None)  # truck bodies, inside 3710-3716 motor vehicles
    assert resolve("3711") == ("Consumer Discretionary", None)
    assert resolve("6770") == ("Finance", None)  # blank checks
    assert resolve("6798") == ("Real Estate", None)
    assert resolve("4911") == ("Utilities", None)
    assert resolve("7372") == ("Technology", None)
    assert resolve("9995") == ("Miscellaneous", None)
    assert resolve("") == (None, o.CAUSE_SIC_NOT_STATED)
    assert resolve("0000") == (None, o.CAUSE_SIC_NOT_STATED)
    assert resolve("0050") == (None, "SIC_UNMAPPED:0050")
    assert resolve("12x") == (None, "SIC_UNMAPPED:12x")


@pytest.mark.parametrize(
    ("ranges", "message"),
    [
        ([{"from": "1000", "to": "1500", "sector": "ENERGY"}, {"from": "1400", "to": "1600", "sector": "ENERGY"}], "without nesting"),
        ([{"from": "1000", "to": "1500", "sector": "ENERGY"}, {"from": "1000", "to": "1500", "sector": "TECH"}], "twice"),
        ([{"from": "1000", "to": "1500", "sector": "OIL"}], "not an atlas id"),
        ([{"from": "100", "to": "1500", "sector": "ENERGY"}], "four-digit"),
    ],
)
def test_a_table_whose_narrowest_range_would_be_ambiguous_is_refused(tmp_path: Path, ranges, message) -> None:
    path = tmp_path / "t.json"
    path.write_text(json.dumps({"schema": o.SIC_TABLE_SCHEMA, "ranges": ranges}), encoding="utf-8")
    with pytest.raises(o.OpenReferenceError, match=message):
        o.load_sic_table(path, _REPO / o.TAXONOMY_FILE)


def test_a_sector_is_the_filers_latest_read_by_the_cutoff_and_unknown_with_a_cause_otherwise(tmp_path: Path, table: o.SicTable) -> None:
    rows = pa.table({
        "market": ["US"] * 3, "cik": pa.array([1, 1, 2], pa.int64()), "read_at_ns": pa.array([10, 30, 10], pa.int64()),
        "name": ["A", "A", "B"], "sic": ["3674", "2834", None], "sic_description": ["Semis", "Pharma", None],
        "tickers": [["AAA"], ["AAA"], ["BBB"]], "exchanges": [["Nasdaq"], ["Nasdaq"], ["NYSE"]],
    })
    write_partition(tmp_path / "sec_filers" / "market=US" / "bucket=01", rows)
    early = o.latest_filer_reads(tmp_path, 20)
    late = o.latest_filer_reads(tmp_path, 40)
    assert early[1].sic == "3674" and late[1].sic == "2834"
    cik_of = {"AAA": 1, "BBB": 2, "CCC": 3}
    got = o.sector_readings(["AAA", "BBB", "CCC", "DDD"], cik_of, late, table)
    assert (got["AAA"].sector, got["AAA"].sic, got["AAA"].read_at_ns) == ("Health Care", "2834", 30)
    assert (got["BBB"].sector, got["BBB"].cause) == (None, o.CAUSE_SIC_NOT_STATED)
    assert got["CCC"].cause == o.CAUSE_FILER_NOT_READ
    assert got["DDD"].cause == o.CAUSE_CIK_UNKNOWN
    rows_out = o.sector_reference_rows(got, as_of_date="2026-10-17", ingested_at_ns=99)
    assert sorted(r["instrument_id"] for r in rows_out) == ["AAA", "BBB"]  # a read, even of no code
    aaa = next(r for r in rows_out if r["instrument_id"] == "AAA")
    assert (aaa["source_id"], aaa["sector"], aaa["sector_code"], aaa["industry"], aaa["issuer_code"], aaa["available_at_ns"]) == (
        o.SRC_SECTOR, "Health Care", "2834", "Pharma", "1", 30)
    assert o.latest_filer_reads(tmp_path / "absent", 40) == {}


# ── the listing master ───────────────────────────────────────────────────────────────────────


@pytest.mark.parametrize(
    ("symbol", "name", "venue", "kind"),
    [
        ("AACIU", "ARMADA ACQUISITION CORPORATION III UNIT 1 CL A", "NASDAQ", "unit"),
        ("LOVIU", "LIVE OAK ACQUISITION CORPORATION VI UNITS CONSISTING 1 ORD S", "NASDAQ", "unit"),
        ("MACIU", "MELAR ACQUISITION CORP. I ONE CL A ORD SH & ONE-HALF OF", "NASDAQ", "unit"),
        ("AAC.UN", "ARES ACQUISITION CORPORATION III", "NYSE", "unit"),
        ("ACONW", "ACLARION INC C/WTS 21/04/2027 (TO PUR CO", "NASDAQ", "warrant"),
        ("PSNYW", "POLESTAR AUTOMOTIVE HOLDING UK PLC SPON ADS C-1 EA", "NASDAQ", "warrant"),
        ("BAC.O", "BANK OF AMERICA CORPORATION 4.375% DP SH RP 1/1000TH IN NON", "NYSE", "preferred"),
        ("RITM.F", "RITHM CAPITAL CORP 8.75 SER F FIXED-RATE RST CUM PF STK", "NYSE", "preferred"),
        ("ELC", "ENTERGY LOUISIANA LLC 4.875% BDS 01/09/66 USD25", "NYSE", "debt"),
        ("GJS", "STRATS TR GOLDMAN SACHS GROUP SECS PRF 15/02/2033 2006-2 STR", "NYSE", "structured"),
        ("BXSL", "BLACKSTONE SECD LENDING FD", "NYSE", "closed_end_fund"),
        ("NOVTU", "NOVANTA INC TANGIBLE EQUITY UNIT(01/11/2028)", "NASDAQ", "unit"),
        ("PRFX", "PRF TECHS LTD", "NASDAQ", None),
        ("PFBC", "PREFERRED BK LOS ANGELES CALIFORNIA", "NASDAQ", None),
        ("KRP", "KIMBELL ROYALTY PARTNERS LP UNIT LTD PARTNERSHIP INTEREST", "NYSE", None),
        ("BSRT", "BSR REAL ESTATE INVESTMENT TRUST TRUST UNITS (CAD)", "NASDAQ", None),
        ("AKO.A", "EMBOTELLADORA ANDINA SA SPON ADR-EACH REPR 6 SER A PRF NPV", "NYSE", None),
        ("FMX", "FOMENTO ECONOMICO MEXICANO SAB DE C SPON ADR RP 10 UTS(1B&3", "NYSE", None),
        ("BRK.B", "BERKSHIRE HATHAWAY INC CLASS B", "NYSE", None),
        ("GOOGL", "ALPHABET INC CLASS A", "NASDAQ", None),
        ("OBAI", "OUR BOND INC", "NASDAQ", None),
    ],
)
def test_a_kis_stock_listing_that_is_not_common_equity_is_named_by_its_kind(symbol, name, venue, kind) -> None:
    listed = frozenset({"AACI", "LOVI", "MACI", "ACON", "PSNY", "NOVT", "GOOG"})
    assert o.non_common_kind(symbol, name, venue=venue, listed=listed) == kind


def _listing(symbol: str, name: str, venue: str = "NASDAQ", kind: str = "2", ko: str = "") -> o.KisListing:
    return o.KisListing(symbol, name, ko, venue, kind)


def test_the_kis_master_keeps_the_readers_keys_and_drops_stopped_and_unconfirmed_listings() -> None:
    def close(day: str) -> o.Close:
        return o.Close(day, 10.0, 0, 0)

    sessions = [f"2026-10-{d:02d}" for d in range(1, 17)]
    closes = {"LIVE": {s: close(s) for s in sessions}, "GONE": {s: close(s) for s in sessions[:4]},
              "HALT": {s: close(s) for s in sessions[:10]}}
    for i in range(20):  # the market: enough names that every session is a market session
        closes[f"M{i:02d}"] = {s: close(s) for s in sessions}
    live = o.liveness(closes, ["LIVE", "GONE", "HALT", "NEWCO", "BRK-B"])
    built = o.build_open_master(
        [
            _listing("LIVE", "LIVE CORP", ko="라이브"), _listing("GONE", "GONE CORP"), _listing("HALT", "HALT CORP"),
            _listing("NEWCO", "NEW CO INC", venue="NYSE"), _listing("STALEX", "NO TICKER NO BAR INC"),
            _listing("BRK.B", "BERKSHIRE HATHAWAY INC CLASS B", venue="NYSE"),
            _listing("SPY", "SPDR S&P 500", venue="AMEX", kind="3"), _listing("LIVEW", "LIVE CORP C/WTS"),
        ],
        source_date="20261017", fetched_at=datetime(2026, 10, 17, 22, 40, tzinfo=UTC), cik_map={"LIVE": 1}, live=live,
    )
    doc = built.document
    # The keys stock-migrate's `deny_unknown_fields` structs accept — no more, no fewer.
    assert set(doc) == {"schema_version", "source", "source_date", "filter_revision", "fetched_at_utc", "counts", "korean_names", "symbols"}
    assert all(set(s) == {"symbol", "name", "name_ko", "name_en", "exchange"} for s in doc["symbols"])
    assert [s["symbol"] for s in doc["symbols"]] == ["BRK.B", "HALT", "LIVE", "NEWCO"]
    assert (doc["schema_version"], doc["source"], doc["filter_revision"]) == (o.MASTER_SCHEMA, o.MASTER_SOURCE, o.MASTER_FILTER_REVISION)
    assert built.dropped == {"stale": ["GONE"], "unverified": ["STALEX"], "warrant": ["LIVEW"]}
    assert doc["counts"]["dropped_etf"] == 1 and doc["counts"]["kept"] == 4 and doc["counts"]["with_cik"] == 1
    assert doc["korean_names"]["matched"] == 1
    etp = o.build_open_etp_master([_listing("SPY", "SPDR S&P 500", venue="AMEX", kind="3")], source_date="20261017",
                                  fetched_at=datetime(2026, 10, 17, tzinfo=UTC))
    assert [(s["symbol"], s["exchange"], s["instrument_class"]) for s in etp["symbols"]] == [("SPY", "AMEX", "ETP")]


def test_the_dictionary_block_is_the_same_kis_read() -> None:
    doc = {"markets": {"US": {"rows": {"AAPL": ["애플", "APPLE INC", "NASDAQ", "STOCK"], "SPY": [None, "SPDR", "AMEX", "ETP"],
                                       "BAD": ["x", "y", "OTC", "STOCK"]}}}}
    got = {x.symbol: (x.venue, x.security_type, x.name_ko) for x in o.kis_listings_from_dictionary(doc)}
    assert got == {"AAPL": ("NASDAQ", "2", "애플"), "SPY": ("AMEX", "3", "")}


# ── the share count ──────────────────────────────────────────────────────────────────────────


def _fact(value: float, as_of: str, basis: str = o.BASIS_OUTSTANDING, source: str = "sec_facts.dei") -> o.SharesFact:
    return o.SharesFact(source, value, basis, as_of, as_of, 1)


def test_the_count_is_the_fresh_cover_count_else_a_weighted_average_the_filers_eps_confirms() -> None:
    counts = o.ShareCounts(
        dei={"AAPL": [_fact(14.6e9, "2026-07-18"), _fact(14.9e9, "2026-04-18")], "OLD": [_fact(1.0e6, "2011-04-29")]},
        wavg={
            "GOOGL": [_fact(12.27e9, "2026-06-30", o.BASIS_WAVG, "sec_companyfacts_book")],
            "NTNX": [_fact(268_000.0, "2026-07-31", o.BASIS_WAVG, "sec_companyfacts_book")],  # a 1000x scale defect
            "NOEPS": [_fact(5e6, "2026-06-30", o.BASIS_WAVG, "sec_facts_compact")],
        },
        implied={"GOOGL": {"2026-06-30": 12.2e9}, "NTNX": {"2026-07-31": 268e6}},
        facts_read=True,
    )
    fact, cause = counts.pick("AAPL", "2026-10-15")
    assert (fact.value, fact.basis, cause) == (14.6e9, o.BASIS_OUTSTANDING, None)
    fact, cause = counts.pick("GOOGL", "2026-10-15")
    assert (fact.value, fact.basis, cause) == (12.27e9, o.BASIS_WAVG, None)
    assert counts.pick("NTNX", "2026-10-15") == (None, "SEC_WAVG_INCONSISTENT:0.001")
    assert counts.pick("NOEPS", "2026-10-15") == (None, o.CAUSE_WAVG_UNCHECKED)
    assert counts.pick("OLD", "2026-10-15") == (None, "SEC_SHARES_STALE:2011-04-29")
    assert counts.pick("NONE", "2026-10-15") == (None, o.CAUSE_SHARES_NOT_READ)
    assert o.ShareCounts().pick("AAPL", "2026-10-15") == (None, o.CAUSE_FACTS_NOT_READ)
    # A count dated after the session is not the session's.
    assert counts.pick("AAPL", "2026-05-01")[0].value == 14.9e9


def test_sec_facts_give_the_cover_count_and_the_net_income_per_diluted_share_by_period(tmp_path: Path) -> None:
    def row(symbol, taxonomy, tag, unit, start, end, value, filed, fetched):
        return {"instrument_id": symbol, "cik": 1, "taxonomy": taxonomy, "tag": tag, "unit": unit,
                "period_start": None if start is None else _days(start), "period_end": _days(end), "value": value,
                "fy": 2026, "fp": "Q2", "form": "10-Q", "filed": _days(filed), "accn": "a", "frame": None,
                "fetched_at_ns": fetched}

    t0 = _ns("2026-10-01T00:00:00")
    rows = [
        row("AAA", "dei", o.DEI_SHARES, "shares", None, "2026-07-20", 100e6, "2026-08-01", t0),
        row("AAA", "dei", o.DEI_SHARES, "shares", None, "2026-10-20", 90e6, "2026-10-25", t0),  # filed after the cutoff day
        row("GGG", "us-gaap", o.NI_TAG, "USD", "2026-01-01", "2026-06-30", 60e9, "2026-07-25", t0),
        row("GGG", "us-gaap", "EarningsPerShareDiluted", "USD/shares", "2026-01-01", "2026-06-30", 5.0, "2026-07-25", t0),
        row("GGG", "us-gaap", o.NI_TAG, "USD", "2026-04-01", "2026-06-30", 30e9, "2026-07-25", t0),
        row("GGG", "us-gaap", "EarningsPerShareDiluted", "USD/shares", "2026-04-01", "2026-06-30", 2.4, "2026-07-25", t0),
        row("PEN", "us-gaap", o.NI_TAG, "USD", "2026-01-01", "2026-06-30", 1e6, "2026-07-25", t0),
        row("PEN", "us-gaap", "EarningsPerShareDiluted", "USD/shares", "2026-01-01", "2026-06-30", 0.01, "2026-07-25", t0),
        row("LATE", "dei", o.DEI_SHARES, "shares", None, "2026-07-20", 5e6, "2026-08-01", t0 + 30 * 86_400 * NS),
    ]
    table = pa.Table.from_pylist(rows, schema=pa.schema([
        ("instrument_id", pa.string()), ("cik", pa.int64()), ("taxonomy", pa.string()), ("tag", pa.string()),
        ("unit", pa.string()), ("period_start", pa.date32()), ("period_end", pa.date32()), ("value", pa.float64()),
        ("fy", pa.int32()), ("fp", pa.string()), ("form", pa.string()), ("filed", pa.date32()), ("accn", pa.string()),
        ("frame", pa.string()), ("fetched_at_ns", pa.int64()),
    ]))
    write_partition(tmp_path / "sec_facts" / "market=US" / "bucket=07", table)
    cutoff = _ns("2026-10-17T12:00:00")
    counts = o.sec_facts_counts(tmp_path, cutoff)
    assert counts.facts_read
    assert [(f.value, f.as_of) for f in counts.dei["AAA"]] == [(100e6, "2026-07-20")]
    assert "LATE" not in counts.dei
    assert counts.implied["GGG"] == {"2026-06-30": 12e9}  # the six months, the longest period ending there
    assert "PEN" not in counts.implied  # an EPS of a cent is too coarse to check against
    assert not o.sec_facts_counts(tmp_path, t0 - 1).facts_read


def test_weighted_averages_come_with_their_kind_and_date_or_not_at_all() -> None:
    rows = [
        {"instrument_id": "A", "source_id": "sec_companyfacts_book", "listed_shares": 10.0, "shares_basis": o.BASIS_WAVG,
         "shares_as_of": "2026-06-30", "as_of_date": "2026-10-01", "available_at_ns": 5, "ingested_at_ns": 6},
        {"instrument_id": "B", "source_id": "sec_facts_compact", "listed_shares": 10.0, "shares_basis": None,
         "as_of_date": "2026-10-01", "ingested_at_ns": 6},
        {"instrument_id": "C", "source_id": "nasdaq_screener", "listed_shares": 10.0, "shares_basis": o.BASIS_WAVG,
         "as_of_date": "2026-10-01", "ingested_at_ns": 6},
    ]
    got = o.wavg_from_rows(rows, 10)
    assert list(got) == ["A"] and got["A"][0].as_of == "2026-06-30"
    assert o.wavg_from_rows(rows, 4) == {}
    docs = [{"schema": "us_sec_facts.v1", "symbol": "aapl", "shares_outstanding": 14.75e9, "shares_basis": o.BASIS_WAVG,
             "shares_asof": "20260627", "refresh_date": "2026-10-17", "fetched_at_utc": "2026-10-17T11:55:01+00:00"},
            {"schema": "us_sec_facts.v1", "symbol": "X", "shares_outstanding": 1.0, "shares_basis": "",
             "fetched_at_utc": "2026-10-17T11:55:01+00:00"}]
    got = o.wavg_from_compact_docs(docs, _ns("2026-10-18T00:00:00"))
    assert list(got) == ["AAPL"] and got["AAPL"][0].as_of == "2026-06-27"


# ── prices and caps ──────────────────────────────────────────────────────────────────────────


def test_a_close_is_the_highest_kis_revision_knowable_by_the_cutoff(tmp_path: Path) -> None:
    session_ns = _ns("2026-10-16T13:30:00")
    table = pa.table({
        "instrument_id": ["AAPL", "AAPL", "AAPL", "AAPL"],
        "market": ["US"] * 4,
        "ts_ns": pa.array([session_ns] * 4, pa.int64()),
        "close": pa.array([3432958, 3430000, 3434600, 9999999], pa.int64()),
        "price_scale": pa.array([4, 4, 4, 4], pa.uint8()),
        "pit_available_at_ns": pa.array([_ns("2026-10-16T22:00:04"), _ns("2026-10-16T22:15:05"),
                                         _ns("2026-10-17T11:20:02"), _ns("2026-10-16T22:00:00")], pa.int64()),
        "quality": ["HEALTHY"] * 4,
        "source_id": [o.KIS_DAILY_SOURCE] * 3 + ["yfinance_adjusted_history"],
        "revision": pa.array([0, 1, 2, 0], pa.uint32()),
    })
    write_partition(tmp_path / "bars" / "market=US" / "tf=D1" / "period=2026-10", table)
    late = o.kis_closes(tmp_path, _ns("2026-10-18T00:00:00"))
    early = o.kis_closes(tmp_path, _ns("2026-10-16T23:00:00"))
    assert late["AAPL"]["2026-10-16"].close == pytest.approx(343.46)
    assert early["AAPL"]["2026-10-16"].close == pytest.approx(343.0)


def _closes(prices: dict[str, float]) -> dict[str, o.Close]:
    return {day: o.Close(day, price, 7, 0) for day, price in prices.items()}


def test_a_cap_is_the_company_count_times_the_listings_close_or_unknown_with_its_cause() -> None:
    sessions = {"2026-10-13": 1.0, "2026-10-14": 1.0, "2026-10-15": 1.0}

    def series(price: float, **jumps: float) -> dict[str, o.Close]:
        out = dict.fromkeys(sessions, price)
        out.update({k.replace("_", "-"): v for k, v in jumps.items()})
        return _closes(out)

    closes = {
        "GOOGL": series(349.0), "GOOG": series(345.0), "BRK.A": series(789_000.0), "BRK.B": series(525.0),
        "TSM": series(200.0), "BABA": series(150.0), "CXAI": _closes({"2026-10-13": 0.04, "2026-10-14": 1.9, "2026-10-15": 1.92}),
        "GONE": series(5.0),
    }
    del closes["GONE"]["2026-10-15"]
    dei = {s: [_fact(v, "2026-07-20")] for s, v in
           {"GOOGL": 12.2e9, "GOOG": 12.2e9, "BRK.A": 1.44e6, "BRK.B": 1.44e6, "TSM": 25.9e9, "BABA": 19e9,
            "CXAI": 5e9, "GONE": 1e6}.items()}
    counts = o.ShareCounts(dei=dei, facts_read=True)
    names = {"TSM": "TAIWAN SEMICONDUCTOR MANUFACTURING SPON ADS EACH REP 5 ORD", "BABA": "ALIBABA GROUP HOLDING LTD SPON ADS"}
    cik_of = {"GOOGL": 1652044, "GOOG": 1652044, "BRK.A": 1067983, "BRK.B": 1067983}
    got = o.cap_readings(list(closes), "2026-10-15", closes, counts, cik_of=cik_of, names=names)
    assert got["GOOGL"].market_cap_usd == pytest.approx(12.2e9 * 349.0)
    assert got["GOOG"].market_cap_usd == pytest.approx(12.2e9 * 345.0)
    assert got["BRK.A"].cause == got["BRK.B"].cause == o.CAUSE_MULTI_CLASS
    assert got["TSM"].market_cap_usd == pytest.approx(25.9e9 / 5 * 200.0) and got["TSM"].depositary_ratio == 5
    assert got["BABA"].cause == o.CAUSE_ADR_RATIO
    assert got["CXAI"].cause == "SPLIT_SUSPECTED:2026-10-14"
    assert got["GONE"].cause == "KIS_CLOSE_MISSING:2026-10-15"
    rows = o.cap_reference_rows(got, ingested_at_ns=99)
    assert sorted(r["instrument_id"] for r in rows) == ["GOOG", "GOOGL", "TSM"]
    googl = next(r for r in rows if r["instrument_id"] == "GOOGL")
    assert (googl["source_id"], googl["as_of_date"], googl["shares_basis"], googl["shares_as_of"], googl["currency"]) == (
        o.SRC_CAP, "2026-10-15", o.BASIS_OUTSTANDING, "2026-07-20", "USD")
    assert googl["listed_shares"] is None  # readers that take any source's count keep the SEC rows'
    assert googl["available_at_ns"] == 7


def test_the_market_sessions_are_the_well_covered_ones() -> None:
    closes = {f"S{i}": _closes({"2026-10-14": 1.0, "2026-10-15": 1.0}) for i in range(10)}
    closes["S0"] = _closes({"2026-10-14": 1.0, "2026-10-15": 1.0, "2026-10-16": 1.0})  # one early collection
    assert o.market_sessions(closes) == ["2026-10-14", "2026-10-15"]
    assert o.latest_session(closes) == "2026-10-15"
    assert o.latest_session(closes, before="2026-10-15") == "2026-10-14"


def test_sec_withdrawals_are_the_latest_listing_end_filing_per_cik_accepted_by_the_instant(tmp_path: Path) -> None:
    def row(cik, accession, form, filed, accepted):
        return {"market": "US", "cik": cik, "accession": accession, "form": form, "filing_date": _days(filed),
                "accepted_at_ns": accepted, "first_seen_ns": _ns("2026-10-17T00:00:00")}

    rows = [
        row(1604778, "a-1", "25-NSE", "2026-10-06", _ns("2026-10-06T21:00:00")),
        row(1604778, "a-2", "15-12B", "2026-10-16", _ns("2026-10-16T21:00:00")),  # after the instant
        row(1604778, "a-3", "8-K", "2026-10-06", _ns("2026-10-06T20:00:00")),  # not a listing end
        row(2, "b-1", "25", "2026-07-01", _ns("2026-07-01T21:00:00")),  # before the lookback
        row(3, "c-1", "15-12G", "2026-10-07", None),  # no acceptance: its first sighting (after the instant)
    ]
    table = pa.Table.from_pylist(rows, schema=pa.schema([
        ("market", pa.string()), ("cik", pa.int64()), ("accession", pa.string()), ("form", pa.string()),
        ("filing_date", pa.date32()), ("accepted_at_ns", pa.int64()), ("first_seen_ns", pa.int64()),
    ]))
    write_partition(tmp_path / "sec_filings" / "market=US" / "bucket=18", table)
    got = o.sec_withdrawals(tmp_path, _ns("2026-10-08T22:40:00"), date(2026, 8, 9))
    assert got == {"0001604778": o.Withdrawal("25-NSE", "a-1", "2026-10-06", _ns("2026-10-06T21:00:00"))}
    assert o.sec_withdrawals(tmp_path / "none", 0, date(2026, 1, 1)) is None


def test_closed_end_funds_and_bdcs_leave_the_master_by_their_sec_signal(tmp_path: Path) -> None:
    """Lead D1: SIC 6726 of the filer's latest read, or a filing only a registered closed-end fund or a BDC
    files (N-2, N-54A, N-CSR ...), drops the listing with CLOSED_END_FUND_EXCLUDED and the signal."""
    write_partition(tmp_path / "sec_filers" / "market=US" / "bucket=01", pa.table({
        "market": ["US"] * 2, "cik": pa.array([1, 2], pa.int64()), "read_at_ns": pa.array([10, 10], pa.int64()),
        "name": ["Ares Capital", "Apple"], "sic": ["6726", "3571"], "sic_description": ["x", "y"],
        "tickers": [["ARCC"], ["AAPL"]], "exchanges": [["Nasdaq"], ["Nasdaq"]],
    }))
    write_partition(tmp_path / "sec_filings" / "market=US" / "bucket=03", pa.Table.from_pylist([
        {"market": "US", "cik": 3, "accession": "p-1", "form": "N-2", "filing_date": _days("2026-03-02"),
         "accepted_at_ns": 20, "first_seen_ns": 20},
        {"market": "US", "cik": 2, "accession": "q-1", "form": "10-Q", "filing_date": _days("2026-08-01"),
         "accepted_at_ns": 20, "first_seen_ns": 20},
        {"market": "US", "cik": 4, "accession": "r-1", "form": "N-CSR", "filing_date": _days("2026-09-01"),
         "accepted_at_ns": 99, "first_seen_ns": 99},  # after the cutoff
    ], schema=pa.schema([("market", pa.string()), ("cik", pa.int64()), ("accession", pa.string()),
                         ("form", pa.string()), ("filing_date", pa.date32()), ("accepted_at_ns", pa.int64()),
                         ("first_seen_ns", pa.int64())])))
    funds = o.fund_signals(tmp_path, 50)
    assert (funds.filers_read, funds.filings_read) == (True, True)
    assert funds.by_cik == {1: "SIC_6726", 3: "FORM_N-2"}
    built = o.build_open_master(
        [_listing("ARCC", "ARES CAPITAL CORP"), _listing("PSEC", "PROSPECT CAPITAL CORPORATION"),
         _listing("AAPL", "APPLE INC"), _listing("BXSL", "BLACKSTONE SECD LENDING FD", venue="NYSE"),
         _listing("LATE", "LATE CEF INC")],
        source_date="20261017", fetched_at=datetime(2026, 10, 17, tzinfo=UTC),
        cik_map={"ARCC": 1, "AAPL": 2, "PSEC": 3, "LATE": 4}, funds=funds,
    )
    assert [s["symbol"] for s in built.document["symbols"]] == ["AAPL", "LATE"]
    assert built.causes == {"ARCC": "CLOSED_END_FUND_EXCLUDED:SIC_6726", "PSEC": "CLOSED_END_FUND_EXCLUDED:FORM_N-2",
                            "BXSL": "CLOSED_END_FUND_EXCLUDED:KIS_NAME_FUND"}
    counts = built.document["counts"]
    assert counts["dropped_closed_end_fund"] == 3
    assert (counts["closed_end_fund_sec_filers_read"], counts["closed_end_fund_sec_filings_read"]) == (1, 1)
    unread = o.fund_signals(tmp_path / "none", 50)
    assert (unread.filers_read, unread.filings_read, dict(unread.by_cik)) == (False, False, {})
