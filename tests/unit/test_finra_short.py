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


def test_finra_client_posts_a_symbol_filter_and_uses_the_fixed_regsho_path() -> None:
    calls: list[tuple[str, object | None]] = []
    short_csv = (_FIXTURES / "finra_consolidated_short_interest_aapl.csv").read_text(
        encoding="utf-8"
    )
    regsho = (_FIXTURES / "finra_regsho_aapl.txt").read_text(encoding="utf-8")

    def fetch(url: str, payload: object | None = None) -> str:
        calls.append((url, payload))
        return short_csv if payload is not None else regsho

    client = FinraShortClient(fetch_fn=fetch)

    assert len(client.fetch_short_interest("aapl")) == 2
    assert len(client.fetch_regsho("AAPL", "2026-01-30")) == 1
    assert calls[0][0].endswith("/otcMarket/name/consolidatedShortInterest")
    assert calls[0][1] == {
        "compareFilters": [{
            "compareType": "EQUAL", "fieldName": "symbolCode", "fieldValue": "AAPL",
        }],
        "limit": 500,
    }
    assert calls[1][0].endswith("/CNMSshvol20260130.txt")
    assert calls[1][1] is None


def test_finra_client_keeps_transport_failure_distinct_from_empty_data() -> None:
    def broken(_url: str, _payload: object | None = None) -> str:
        raise OSError("offline")

    client = FinraShortClient(fetch_fn=broken)

    with pytest.raises(OSError, match="offline"):
        client.fetch_short_interest("AAPL")
