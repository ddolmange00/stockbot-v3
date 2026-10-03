from __future__ import annotations

from pathlib import Path

import pytest

from stockbot.markets.us.sources.finra_short import (
    FinraShortClient,
    parse_consolidated_short_interest,
    parse_regsho_daily,
)

_FIXTURES = Path(__file__).resolve().parents[1] / "fixtures"


def test_parse_regsho_daily_filters_symbol_and_preserves_fractional_volume() -> None:
    rows = parse_regsho_daily(
        (_FIXTURES / "finra_regsho_aapl.txt").read_text(encoding="utf-8"),
        symbol="MSFT",
    )

    assert len(rows) == 1
    assert rows[0].trade_date == "2026-01-30"
    assert rows[0].symbol == "MSFT"
    assert rows[0].short_volume == pytest.approx(100.5)
    assert rows[0].short_exempt_volume == pytest.approx(0.25)
    assert rows[0].total_volume == pytest.approx(500.75)
    assert rows[0].market == "B,Q,N"


def test_parse_regsho_daily_skips_header_trailer_and_rejects_impossible_denominator() -> None:
    text = "\n".join((
        "Date|Symbol|ShortVolume|ShortExemptVolume|TotalVolume|Market",
        "20260130|AAPL|10|1|0|Q",
        "20260130|AAPL|nan|1|100|Q",
        "20260130|2",
    ))

    assert parse_regsho_daily(text, symbol="AAPL") == ()


def test_parse_consolidated_short_interest_returns_ascending_symbol_rows() -> None:
    rows = parse_consolidated_short_interest(
        (_FIXTURES / "finra_consolidated_short_interest_aapl.csv").read_text(
            encoding="utf-8"
        ),
        symbol="aapl",
    )

    assert [row.settlement_date for row in rows] == ["2026-01-15", "2026-01-30"]
    assert rows[-1].current_short_qty == 121_500_000
    assert rows[-1].previous_short_qty == 120_000_000
    assert rows[-1].change_pct == pytest.approx(1.25)
    assert rows[-1].days_to_cover == pytest.approx(2.59)


def test_parse_consolidated_short_interest_preserves_a_negative_change_percent() -> None:
    text = (
        "settlementDate,symbolCode,currentShortPositionQuantity,"
        "previousShortPositionQuantity,changePercent\n"
        "2026-02-13,AAPL,900,1000,-10.0\n"
    )

    rows = parse_consolidated_short_interest(text, symbol="AAPL")

    assert rows[0].change_pct == pytest.approx(-10.0)


def test_parse_consolidated_short_interest_accepts_finra_query_api_json() -> None:
    text = (
        '[{"settlementDate":"2026-02-13","symbolCode":"AAPL",'
        '"currentShortPositionQuantity":900,"previousShortPositionQuantity":1000,'
        '"changePercent":-10.0,"averageDailyVolumeQuantity":450,'
        '"daysToCoverQuantity":2.0,"revisionFlag":null}]'
    )

    rows = parse_consolidated_short_interest(text, symbol="AAPL")

    assert len(rows) == 1
    assert rows[0].current_short_qty == 900
    assert rows[0].change_pct == pytest.approx(-10.0)


#: FINRA public settlement-date file header (``shrt20260915.csv``, measured 2026-10-03 in DAT-24c).
_SHRT_HEADER = (
    '"accountingYearMonthNumber"|"symbolCode"|"issueName"|"issuerServicesGroupExchangeCode"|'
    '"marketClassCode"|"currentShortPositionQuantity"|"previousShortPositionQuantity"|'
    '"stockSplitFlag"|"averageDailyVolumeQuantity"|"daysToCoverQuantity"|"revisionFlag"|'
    '"changePercent"|"changePreviousNumber"|"settlementDate"'
)


def _shrt(day: str, current: str, previous: str, change: str) -> str:
    return "\n".join((
        _SHRT_HEADER,
        f'"{day[:6]}"|"AAPL"|"Apple Inc."|"A"|"NMS"|"{current}"|"{previous}"||"45000000"|'
        f'"2.67"||"{change}"|"0"|"{day[:4]}-{day[4:6]}-{day[6:]}"',
        f'"{day[:6]}"|"MSFT"|"Microsoft"|"A"|"NMS"|"5"|"4"||"1"|"1.00"||"25.00"|"1"|'
        f'"{day[:4]}-{day[4:6]}-{day[6:]}"',
    )) + "\n"


def test_finra_client_reads_the_public_settlement_files_not_the_query_api() -> None:
    """The Query API needs a Bearer token for data (DAT-24c: unauthenticated POST = HTTP 400). The
    client lists settlement dates from the public partition list and reads the newest posted files;
    a listed date whose file is not posted yet (404) is skipped, not an error."""
    import urllib.error

    calls: list[tuple[str, object | None]] = []
    files = {
        "shrt20260915.csv": _shrt("20260915", "121500000", "120000000", "1.25"),
        "shrt20260829.csv": _shrt("20260829", "120000000", "118000000", "1.6949"),
        "shrt20260814.csv": _shrt("20260814", "1", "1", "0"),
    }
    regsho = (_FIXTURES / "finra_regsho_aapl.txt").read_text(encoding="utf-8")
    partitions = (
        '{"availablePartitions": [{"partitions": ["2026-09-30"]}, {"partitions": ["2026-09-15"]},'
        ' {"partitions": ["2026-08-29"]}, {"partitions": ["2026-08-14"]}]}'
    )

    def fetch(url: str, payload: object | None = None) -> str:
        calls.append((url, payload))
        if url.endswith("/partitions/group/otcMarket/name/consolidatedShortInterest"):
            return partitions
        name = url.rsplit("/", 1)[1]
        if name.startswith("shrt"):
            if name not in files:
                raise urllib.error.HTTPError(url, 404, "Not Found", None, None)
            return files[name]
        return regsho

    client = FinraShortClient(fetch_fn=fetch)

    rows = client.fetch_short_interest("aapl")
    assert [row.settlement_date for row in rows] == ["2026-08-29", "2026-09-15"]
    assert rows[-1].current_short_qty == 121_500_000
    assert rows[-1].previous_short_qty == 120_000_000
    assert rows[-1].change_pct == pytest.approx(1.25)
    assert client.fetch_short_interest("MSFT")[-1].change_pct == pytest.approx(25.0)
    assert all(payload is None for _url, payload in calls)  # no POST, no data API
    assert not any("/data/group/" in url for url, _payload in calls)
    fetched = [url.rsplit("/", 1)[1] for url, _payload in calls]
    # one listing + newest two posted files (09-30 listed but 404) — read once for both symbols
    assert fetched == [
        "consolidatedShortInterest", "shrt20260930.csv", "shrt20260915.csv", "shrt20260829.csv",
    ]
    assert len(client.fetch_regsho("AAPL", "2026-01-30")) == 1
    assert calls[-1][0].endswith("/CNMSshvol20260130.txt")


def test_finra_client_keeps_transport_failure_distinct_from_empty_data() -> None:
    def broken(_url: str, _payload: object | None = None) -> str:
        raise OSError("offline")

    client = FinraShortClient(fetch_fn=broken)

    with pytest.raises(OSError, match="offline"):
        client.fetch_short_interest("AAPL")
