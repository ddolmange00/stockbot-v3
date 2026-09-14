from __future__ import annotations

from stockbot.markets.us.sources.sec_submissions import (
    SecSubmissionsClient,
    parse_sec_filings,
)


def _payload() -> dict[str, object]:
    return {"filings": {"recent": {
        "accessionNumber": ["0000320193-26-000018", "0000320193-26-000020"],
        "filingDate": ["2026-07-30", "2026-07-31"],
        "acceptanceDateTime": [
            "2026-07-30T20:30:28.000Z", "2026-07-31T10:01:02.000Z",
        ],
        "reportDate": ["2026-07-30", "2026-06-27"],
        "form": ["8-K", "10-Q"],
        "primaryDocument": ["xslInline/aapl-20260730.htm", "aapl-20260627.htm"],
        "items": ["2.02,9.01", ""],
    }}}


def test_sec_filings_are_pit_fenced_and_preserve_items_and_archive_url() -> None:
    rows = parse_sec_filings(
        _payload(), cik=320193, pit_cutoff="2026-07-30T21:00:00+00:00"
    )

    assert len(rows) == 1
    assert rows[0].form == "8-K"
    assert rows[0].items == ("2.02", "9.01")
    assert rows[0].primary_document == "aapl-20260730.htm"
    assert rows[0].archive_url == (
        "https://www.sec.gov/Archives/edgar/data/320193/"
        "000032019326000018/aapl-20260730.htm"
    )


def test_sec_submissions_client_fetches_once_and_filters_from_shared_payload() -> None:
    calls: list[str] = []

    def fetch(url: str):
        calls.append(url)
        return _payload()

    client = SecSubmissionsClient(fetch_fn=fetch)
    all_rows = client.fetch_filings(
        320193, pit_cutoff="2026-08-01T00:00:00+00:00"
    )
    periodic = client.fetch_filings(
        320193, pit_cutoff="2026-08-01T00:00:00+00:00", forms={"10-Q"}
    )

    assert [row.form for row in all_rows] == ["10-Q", "8-K"]
    assert [row.form for row in periodic] == ["10-Q"]
    assert len(calls) == 1
