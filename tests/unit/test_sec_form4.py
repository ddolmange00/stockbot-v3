from __future__ import annotations

import json
from pathlib import Path

from stockbot.markets.us.sources.sec_form4 import (
    SecForm4Client,
    parse_form4_filings,
    parse_form4_xml,
)

_FIXTURES = Path(__file__).resolve().parents[1] / "fixtures"


def test_submissions_parser_keeps_form4_before_cutoff_newest_first() -> None:
    payload = json.loads(
        (_FIXTURES / "sec_submissions_aapl_form4.json").read_text(encoding="utf-8")
    )

    rows = parse_form4_filings(payload, cutoff_date="2026-01-29")

    assert [row.accession_number for row in rows] == ["0000320193-26-000009"]
    assert rows[0].primary_document == "older.xml"


def test_submissions_parser_excludes_form4_accepted_after_intraday_pit_cutoff() -> None:
    payload = {
        "filings": {"recent": {
            "accessionNumber": ["before", "after"],
            "filingDate": ["2026-01-30", "2026-01-30"],
            "acceptanceDateTime": [
                "2026-01-30T14:59:59.000Z",
                "2026-01-30T15:00:01.000Z",
            ],
            "form": ["4", "4"],
            "primaryDocument": ["before.xml", "after.xml"],
        }}
    }

    rows = parse_form4_filings(
        payload,
        cutoff_date="2026-01-30",
        pit_cutoff="2026-01-30T15:00:00+00:00",
    )

    assert [row.accession_number for row in rows] == ["before"]
    assert rows[0].accepted_at == "2026-01-30T14:59:59+00:00"


def test_form4_parser_maps_only_open_market_purchase_or_sale_without_relabeling_awards() -> None:
    text = (_FIXTURES / "sec_form4_aapl.xml").read_text(encoding="utf-8")

    rows = parse_form4_xml(
        text,
        accession_number="0000320193-26-000010",
        filed_date="2026-01-30",
    )

    assert len(rows) == 1
    row = rows[0]
    assert row.reporter == "DOE JOHN"
    assert row.officer_role == "Chief Executive Officer"
    assert row.transaction_date == "2026-01-29"
    assert row.transaction_code == "S"
    assert row.shares_change == -1000
    assert row.shares_after == 5000
    assert row.transaction_price == 237.50
    assert row.security_title == "Common Stock"
    assert row.ownership_nature == "DIRECT"
    assert row.derivative is False


def test_form4_client_uses_issuer_submissions_and_archive_primary_document() -> None:
    submissions = json.loads(
        (_FIXTURES / "sec_submissions_aapl_form4.json").read_text(encoding="utf-8")
    )
    xml = (_FIXTURES / "sec_form4_aapl.xml").read_text(encoding="utf-8")
    calls: list[str] = []

    def fetch(url: str) -> object:
        calls.append(url)
        return submissions if url.endswith("CIK0000320193.json") else xml

    rows = SecForm4Client(fetch_fn=fetch).fetch_transactions(
        320193, cutoff_date="2026-01-30", max_filings=1
    )

    assert len(rows) == 1 and rows[0].transaction_code == "S"
    assert calls == [
        "https://data.sec.gov/submissions/CIK0000320193.json",
        "https://www.sec.gov/Archives/edgar/data/320193/000032019326000010/ownership.xml",
    ]


def test_form4_client_strips_sec_xsl_render_path_to_fetch_raw_ownership_xml() -> None:
    submissions = {
        "filings": {"recent": {
            "accessionNumber": ["0000320193-26-000010"],
            "filingDate": ["2026-01-30"],
            "form": ["4"],
            "primaryDocument": ["xslF345X06/form4.xml"],
        }}
    }
    xml = (_FIXTURES / "sec_form4_aapl.xml").read_text(encoding="utf-8")
    calls: list[str] = []

    def fetch(url: str) -> object:
        calls.append(url)
        return submissions if url.endswith(".json") else xml

    rows = SecForm4Client(fetch_fn=fetch).fetch_transactions(
        320193, cutoff_date="2026-01-30", max_filings=1
    )

    assert len(rows) == 1
    assert calls[-1].endswith("/000032019326000010/form4.xml")
    assert "xslF345" not in calls[-1]


def test_form4_client_can_reuse_shared_submissions_payload() -> None:
    submissions = json.loads(
        (_FIXTURES / "sec_submissions_aapl_form4.json").read_text(encoding="utf-8")
    )
    submissions["filings"]["recent"]["acceptanceDateTime"] = [
        "2026-01-30T20:00:00.000Z", "2026-01-29T20:00:00.000Z",
        "2026-01-28T20:00:00.000Z",
    ]
    xml = (_FIXTURES / "sec_form4_aapl.xml").read_text(encoding="utf-8")

    class Shared:
        calls = 0

        def fetch_payload(self, cik: int):
            assert cik == 320193
            self.calls += 1
            return submissions

    shared = Shared()
    rows = SecForm4Client(
        fetch_fn=lambda _url: xml, submissions_client=shared
    ).fetch_transactions(
        320193, cutoff_date="2026-01-30",
        pit_cutoff="2026-01-30T21:00:00+00:00", max_filings=1,
    )

    assert len(rows) == 1
    assert shared.calls == 1
