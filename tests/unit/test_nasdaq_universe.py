"""nasdaq_universe — listing-file parse: footer/test/etf/special filters, symbol norm, cache."""
from __future__ import annotations

from us_trade.observe.providers.nasdaq_universe import (
    NASDAQ_LISTED_URL,
    OTHER_LISTED_URL,
    UsUniverseParams,
    load_nasdaq_universe,
)

_NASDAQ = """Symbol|Security Name|Market Category|Test Issue|Financial Status|Round Lot Size|ETF|NextShares
AAPL|Apple Inc. - Common Stock|Q|N|N|100|N|N
SPY|SPDR S&P 500 ETF|Q|N|N|100|Y|N
TESTX|NASDAQ TEST|Q|Y|N|100|N|N
File Creation Time: 0713202608:46|||||||
"""

_OTHER = """ACT Symbol|Security Name|Exchange|CQS Symbol|ETF|Round Lot Size|Test Issue|NASDAQ Symbol
A|Agilent Technologies, Inc.|N|A|N|100|N|A
BRK.A|Berkshire Hathaway Class A|N|BRK.A|N|1|N|BRK.A
GLD|SPDR Gold Shares|P|GLD|Y|100|N|GLD
ACHR.W|Archer Warrant|N|ACHR.W|N|100|N|ACHR.W
AAC.U|Ares Units|N|AAC.U|N|100|N|AAC.U
ABR$D|Arbor Preferred|N|ABR$D|N|100|N|ABR$D
TSTX|NYSE TEST|A|TSTX|N|100|Y|TSTX
File Creation Time: 0713202608:46||||||
"""


def _fake_http(url: str) -> str:
    if url == NASDAQ_LISTED_URL:
        return _NASDAQ
    if url == OTHER_LISTED_URL:
        return _OTHER
    raise AssertionError(f"unexpected url {url}")


def test_filters_footer_test_etf_special_keeps_commons():
    uni = load_nasdaq_universe(UsUniverseParams(), http_get=_fake_http)
    kept = {s.symbol: s for s in uni.symbols}
    assert set(kept) == {"AAPL", "A", "BRK.A"}       # footer/test/etf/warrant/unit/pref all gone
    assert uni.counts["raw"] == 10
    assert uni.counts["dropped_test"] == 2           # TESTX + TSTX
    assert uni.counts["dropped_etf"] == 2            # SPY + GLD
    assert uni.counts["dropped_special"] == 3        # ACHR.W + AAC.U + ABR$D
    assert uni.counts["kept"] == 3


def test_symbol_normalization_and_exchange_mapping():
    uni = {s.symbol: s for s in load_nasdaq_universe(UsUniverseParams(), http_get=_fake_http).symbols}
    assert uni["BRK.A"].yf_symbol == "BRK-A"         # class share dot → hyphen for yfinance
    assert uni["AAPL"].yf_symbol == "AAPL"           # plain passthrough
    assert uni["AAPL"].exchange == "NASDAQ"
    assert uni["A"].exchange == "NYSE"               # otherlisted code N
    assert uni["A"].is_etf is False


def test_exclude_etf_false_keeps_etfs():
    uni = load_nasdaq_universe(
        UsUniverseParams(exclude_etf=False), http_get=_fake_http
    )
    kept = {s.symbol for s in uni.symbols}
    assert {"SPY", "GLD"} <= kept
    assert next(s for s in uni.symbols if s.symbol == "SPY").is_etf is True


def test_dedupe_cross_listed_symbol():
    # same yf_symbol in both files → appears once (Nasdaq-primary kept first)
    nasdaq = _NASDAQ.replace("TESTX|NASDAQ TEST|Q|Y|N|100|N|N", "DUP|Dual Listed|Q|N|N|100|N|N")
    other = _OTHER.replace("A|Agilent Technologies, Inc.|N|A|N|100|N|A",
                           "DUP|Dual Listed NYSE|N|DUP|N|100|N|DUP")

    def http(url):
        return nasdaq if url == NASDAQ_LISTED_URL else other

    syms = [s for s in load_nasdaq_universe(UsUniverseParams(), http_get=http).symbols if s.symbol == "DUP"]
    assert len(syms) == 1 and syms[0].exchange == "NASDAQ"


def test_same_day_cache_avoids_http(tmp_path):
    (tmp_path / "nasdaqlisted.txt").write_text(_NASDAQ, encoding="utf-8")
    (tmp_path / "otherlisted.txt").write_text(_OTHER, encoding="utf-8")

    def boom(url):
        raise AssertionError("http_get must not be called on a same-day cache hit")

    uni = load_nasdaq_universe(
        UsUniverseParams(), cache_dir=tmp_path, http_get=boom, today_yyyymmdd="20260713"
    )
    assert uni.counts["kept"] == 3


def test_stale_cache_refetches(tmp_path):
    (tmp_path / "nasdaqlisted.txt").write_text(_NASDAQ, encoding="utf-8")
    (tmp_path / "otherlisted.txt").write_text(_OTHER, encoding="utf-8")
    calls: list[str] = []

    def http(url):
        calls.append(url)
        return _fake_http(url)

    # cache footer date = 20260713; today is a different day → must refetch both
    load_nasdaq_universe(
        UsUniverseParams(), cache_dir=tmp_path, http_get=http, today_yyyymmdd="20260714"
    )
    assert set(calls) == {NASDAQ_LISTED_URL, OTHER_LISTED_URL}


def test_malformed_footer_symbols_excluded():
    # a raw token with '=' (when-issued) or '/' is not a common stock
    other = _OTHER.replace("A|Agilent Technologies, Inc.|N|A|N|100|N|A",
                           "A|Agilent|N|A|N|100|N|A\nWXYZ=|When Issued|N|WXYZ=|N|100|N|WXYZ=")

    def http(url):
        return _NASDAQ if url == NASDAQ_LISTED_URL else other

    kept = {s.symbol for s in load_nasdaq_universe(UsUniverseParams(), http_get=http).symbols}
    assert "WXYZ=" not in kept and "A" in kept
