"""nasdaq_universe — listing-file parse: footer/test/etf/special filters, symbol norm, cache."""
from __future__ import annotations

from stockbot.markets.us.sources.nasdaq_universe import (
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


def test_concatenated_warrants_rights_notes_and_closed_end_funds_are_not_stocks():
    nasdaq = _NASDAQ.replace(
        "AAPL|Apple Inc. - Common Stock|Q|N|N|100|N|N",
        "\n".join([
            "AAPL|Apple Inc. - Common Stock|Q|N|N|100|N|N",
            "AACIW|Armada Acquisition Corp. III - Warrant|Q|N|N|100|N|N",
            "AFJKR|Aimei Health Technology Co., Ltd - Right|Q|N|N|100|N|N",
            "GAING|Gladstone Investment Corporation - 7.125% Notes due 2031|Q|N|N|100|N|N",
            "BANX|ArrowMark Financial Corp. - Closed End Fund|Q|N|N|100|N|N",
        ]),
    )

    def http(url):
        return nasdaq if url == NASDAQ_LISTED_URL else _OTHER

    kept = {item.symbol for item in load_nasdaq_universe(UsUniverseParams(), http_get=http).symbols}
    assert "AAPL" in kept
    assert {"AACIW", "AFJKR", "GAING", "BANX"}.isdisjoint(kept)


def test_v4_drops_preferreds_baby_bonds_trust_certificates_and_funds_keeps_companies() -> None:
    """Real Security Names from the 2026-10-03 directory: each dropped kind, and the companies
    whose names carry the same words (Preferred Bank, an ADR of a fraction of a share, a
    Brazilian preferred-class ADR, a REIT named Trust, an asset manager) stay."""
    from stockbot.markets.us.sources.nasdaq_universe import _non_common_listing_kind as kind

    dropped = {
        "Alphabet Inc. - Depositary Shares representing a 1/20th Interest in a Share of Series A "
        "Mandatory Convertible Preferred Stock": "preferred",
        "Strategy Inc - Variable Rate Series A Perpetual Stretch Preferred Stock": "preferred",
        "Brookfield Property Partners L.P. - 6.50% Class A Cumulative Redeemable Perpetual "
        "Preferred Units": "preferred",
        "WaFd, Inc. - Depositary Shares": "preferred",
        "Abacus Global Management, Inc. 9.875% Fixed Rate Senior Notes due 2028": "debt",
        "Brighthouse Financial, Inc. - Junior Subordinated Debentures due 2058": "debt",
        "Tennessee Valley Authority Common Stock": "debt",
        "Dillard's Capital Trust I": "structured",
        "Lehman ABS 3.50 3.50% Adjustable Corp Backed Tr Certs GS Cap I": "structured",
        "Nuveen Preferred & Income Opportunities Fund": "fund",
        "Morgan Stanley Direct Lending Fund Common Stock": "fund",
        "BlackRock Science and Technology Trust Common Shares of Beneficial Interest": "fund",
        "Royce Micro-Cap Trust, Inc. Common Stock": "fund",
    }
    kept = [
        "Preferred Bank - Common Stock",
        "Takeda Pharmaceutical Company Limited American Depositary Shares (each representing 1/2 "
        "of a share of Common Stock)",
        "Itau Unibanco Banco Holding SA American Depositary Shares (Each repstg 500 Preferred "
        "shares)",
        "ATA Creativity Global - American Depositary Shares, each representing two common shares",
        "Essex Property Trust, Inc. Common Stock",
        "Blackstone Digital Infrastructure Trust Inc. Common Stock",
        "Omega Healthcare Investors, Inc. Common Stock",
        "BlackRock, Inc. Common Stock",
        "Cross Timbers Royalty Trust Common Stock",
        "Perpetuals.com Ltd - American Depositary Shares",
    ]
    assert {name: kind(name) for name in dropped} == dropped
    assert [name for name in kept if kind(name) is not None] == []


def test_operating_partnership_common_units_are_kept() -> None:
    nasdaq = _NASDAQ.replace(
        "AAPL|Apple Inc. - Common Stock|Q|N|N|100|N|N",
        "ARLP|Alliance Resource Partners, L.P. - Common Units Representing Limited Partnership "
        "Interests|Q|N|N|100|N|N",
    )

    def http(url):
        return nasdaq if url == NASDAQ_LISTED_URL else _OTHER

    kept = {item.symbol for item in load_nasdaq_universe(UsUniverseParams(), http_get=http).symbols}
    assert "ARLP" in kept


# ── SU-1 검색용 유니버스 마스터(producer) ────────────────────────────────────────────────


def test_universe_master_writes_search_rows_and_reuses_same_day(tmp_path):
    """마스터 = 데스크 검색이 읽는 정규화 산출물. 같은 날 재호출은 다운로드 0."""
    from datetime import UTC, datetime

    from stockbot.markets.us.sources.nasdaq_universe import (
        US_UNIVERSE_MASTER_SCHEMA,
        refresh_us_universe_master,
    )

    master_path = tmp_path / "state" / "us_universe_master.json"
    document = refresh_us_universe_master(
        master_path,
        cache_dir=tmp_path / "cache",
        http_get=_fake_http,
        korean_name_loader=lambda: {
            "AAPL": {"name_ko": "애플", "name_en": "APPLE INC", "venue": "NASDAQ"},
            "BRK.A": {
                "name_ko": "버크셔 해서웨이 A", "name_en": "BERKSHIRE HATHAWAY INC",
                "venue": "NYSE",
            },
        },
        today_yyyymmdd="20260713",
        now=datetime(2026, 7, 13, 12, 0, tzinfo=UTC),
    )

    assert document["schema_version"] == US_UNIVERSE_MASTER_SCHEMA
    assert document["source_date"] == "20260713"
    rows = {row["symbol"]: row for row in document["symbols"]}
    assert set(rows) == {"AAPL", "A", "BRK.A"}          # ETF/test/warrant 제외는 유니버스 규칙 그대로
    assert rows["AAPL"]["name"] == "Apple Inc. - Common Stock"
    assert rows["AAPL"]["name_ko"] == "애플"
    assert rows["AAPL"]["name_en"] == "APPLE INC"
    assert rows["AAPL"]["exchange"] == "NASDAQ"
    assert rows["BRK.A"]["exchange"] == "NYSE"
    assert master_path.exists()

    def boom(url):
        raise AssertionError("same-day master must not re-download")

    again = refresh_us_universe_master(
        master_path, cache_dir=tmp_path / "cache", http_get=boom,
        korean_name_loader=lambda: (_ for _ in ()).throw(
            AssertionError("same-day enriched master must not re-download KIS names")
        ),
        today_yyyymmdd="20260713",
    )
    assert again["symbols"] == document["symbols"]


def test_universe_master_rebuilds_on_a_new_day(tmp_path):
    from stockbot.markets.us.sources.nasdaq_universe import refresh_us_universe_master

    master_path = tmp_path / "us_universe_master.json"
    refresh_us_universe_master(
        master_path, cache_dir=tmp_path, http_get=_fake_http,
        korean_name_loader=lambda: {}, today_yyyymmdd="20260713"
    )
    calls: list[str] = []

    def http(url):
        calls.append(url)
        return _fake_http(url)

    document = refresh_us_universe_master(
        master_path, cache_dir=tmp_path, http_get=http,
        korean_name_loader=lambda: {}, today_yyyymmdd="20260714"
    )
    assert calls, "다른 날에는 목록 파일을 다시 받아 마스터를 재생성해야 한다"
    assert document["source_date"] == "20260714"


def test_same_day_legacy_master_without_korean_enrichment_is_rebuilt(tmp_path):
    from stockbot.markets.us.sources.nasdaq_universe import refresh_us_universe_master
    from stockbot.shared.utils.atomic_json import write_json

    master_path = tmp_path / "us_universe_master.json"
    write_json(master_path, {
        "schema_version": "us_universe_master.v1",
        "source_date": "20260713",
        "symbols": [{"symbol": "AAPL", "name": "Apple Inc.", "exchange": "NASDAQ"}],
    })

    rebuilt = refresh_us_universe_master(
        master_path, cache_dir=tmp_path / "cache", http_get=_fake_http,
        korean_name_loader=lambda: {
            "AAPL": {"name_ko": "애플", "name_en": "APPLE INC", "venue": "NASDAQ"},
        },
        today_yyyymmdd="20260713",
    )

    assert rebuilt["korean_names"]["status"] == "OBSERVED"
    assert next(row for row in rebuilt["symbols"] if row["symbol"] == "AAPL")["name_ko"] == "애플"


# ── 상장지수상품 마스터(symbol master 의 ETP 입력, 스캔 유니버스와 별개) ─────────────────


def test_etp_master_is_the_products_the_stock_universe_drops(tmp_path):
    """같은 목록 파일에서 ETF=Y 만 — 스캔 유니버스(보통주)와 한 심볼도 겹치지 않는다."""
    from datetime import UTC, datetime

    from stockbot.markets.us.sources.nasdaq_universe import (
        refresh_us_etp_master,
        refresh_us_universe_master,
    )

    now = datetime(2026, 7, 13, 12, 0, tzinfo=UTC)
    stocks = refresh_us_universe_master(
        tmp_path / "us_universe_master.json", cache_dir=tmp_path / "cache", http_get=_fake_http,
        korean_name_loader=lambda: {}, today_yyyymmdd="20260713", now=now,
    )

    def boom(url):
        raise AssertionError("same-day listing files are shared with the stock master")

    etps = refresh_us_etp_master(
        tmp_path / "us_etp_master.json", cache_dir=tmp_path / "cache", http_get=boom,
        today_yyyymmdd="20260713", now=now,
    )
    assert etps["schema_version"] == "etp_universe.v1"
    assert etps["market"] == "US"
    assert etps["source_date"] == "20260713"
    assert etps["symbols"] == [
        {"symbol": "GLD", "name": "SPDR Gold Shares", "exchange": "ARCA", "instrument_class": "ETP"},
        {"symbol": "SPY", "name": "SPDR S&P 500 ETF", "exchange": "NASDAQ", "instrument_class": "ETP"},
    ]
    assert etps["counts"]["etp_kept"] == 2
    scan = {row["symbol"] for row in stocks["symbols"]}
    assert "SPY" not in scan and "GLD" not in scan
    assert not scan & {row["symbol"] for row in etps["symbols"]}


def test_texas_stock_exchange_code_f_is_txse():
    """otherlisted 코드 F = 텍사스 증권거래소(2026-10-05 NYSE→TXSE 이전 5종목) — OTHER 로 빠지지 않는다."""
    other = """ACT Symbol|Security Name|Exchange|CQS Symbol|ETF|Round Lot Size|Test Issue|NASDAQ Symbol
ET|Energy Transfer LP Common Units|F|ET|N|100|N|ET
A|Agilent Technologies, Inc.|N|A|N|100|N|A
File Creation Time: 1009202608:46||||||
"""

    def http(url: str) -> str:
        return _NASDAQ if url == NASDAQ_LISTED_URL else other

    uni = {s.symbol: s for s in load_nasdaq_universe(UsUniverseParams(), http_get=http).symbols}
    assert uni["ET"].exchange == "TXSE"
    assert uni["A"].exchange == "NYSE"


def test_an_exchange_letter_outside_the_table_keeps_the_previous_masters_venue(tmp_path):
    """O-29: 10-29..11-01 the masters said OTHER for the TXSE names (10-28 and 11-03 TXSE) and the
    11-01 monthly build dropped them. A letter outside the table keeps the venue the previous
    master knew, listed with its letter; a symbol no master knew stays OTHER with its letter."""
    from stockbot.markets.us.sources.nasdaq_universe import refresh_us_universe_master

    def directory(letter: str):
        other = (
            "ACT Symbol|Security Name|Exchange|CQS Symbol|ETF|Round Lot Size|Test Issue|NASDAQ Symbol\n"
            f"IBOC|International Bancshares Corporation Common Stock|{letter}|IBOC|N|100|N|IBOC\n"
            f"NEWT|Newtexas Corp Common Stock|{letter}|NEWT|N|100|N|NEWT\n"
            "A|Agilent Technologies, Inc.|N|A|N|100|N|A\n"
            "File Creation Time: 0713202608:46||||||\n"
        )
        return lambda url: _NASDAQ if url == NASDAQ_LISTED_URL else other

    master_path = tmp_path / "us_universe_master.json"
    first = refresh_us_universe_master(
        master_path, cache_dir=None, http_get=directory("F"),
        korean_name_loader=lambda: {}, today_yyyymmdd="20261028",
    )
    rows = {row["symbol"]: row for row in first["symbols"]}
    assert rows["IBOC"]["exchange"] == "TXSE"
    assert "exchange_carried" not in first

    # 다음 날 같은 종목이 표 밖 글자(Q)로 오면: 앞 마스터의 TXSE 를 잇고 글자와 함께 남긴다.
    second = refresh_us_universe_master(
        master_path, cache_dir=None, http_get=directory("Q"),
        korean_name_loader=lambda: {}, today_yyyymmdd="20261029",
    )
    rows = {row["symbol"]: row for row in second["symbols"]}
    assert rows["IBOC"]["exchange"] == "TXSE"
    assert "exchange_code" not in rows["IBOC"]
    assert rows["A"]["exchange"] == "NYSE"
    assert second["exchange_carried"] == [
        {"symbol": "IBOC", "exchange_code": "Q", "exchange": "TXSE"},
        {"symbol": "NEWT", "exchange_code": "Q", "exchange": "TXSE"},
    ]


def test_an_unknown_letter_with_no_previous_venue_stays_other_with_its_letter(tmp_path):
    from stockbot.markets.us.sources.nasdaq_universe import refresh_us_universe_master

    other = (
        "ACT Symbol|Security Name|Exchange|CQS Symbol|ETF|Round Lot Size|Test Issue|NASDAQ Symbol\n"
        "NEWT|Newtexas Corp Common Stock|Q|NEWT|N|100|N|NEWT\n"
        "File Creation Time: 0713202608:46||||||\n"
    )
    document = refresh_us_universe_master(
        tmp_path / "us_universe_master.json", cache_dir=None,
        http_get=lambda url: _NASDAQ if url == NASDAQ_LISTED_URL else other,
        korean_name_loader=lambda: {}, today_yyyymmdd="20261029",
    )
    rows = {row["symbol"]: row for row in document["symbols"]}
    assert rows["NEWT"]["exchange"] == "OTHER"
    assert rows["NEWT"]["exchange_code"] == "Q"
    assert "exchange_carried" not in document
