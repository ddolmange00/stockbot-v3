from __future__ import annotations

from pathlib import Path

from stockbot.markets.us.sources.sec_schedule13 import (
    SecSchedule13Client,
    parse_schedule13_filings,
    parse_schedule13_xml,
)

_FIXTURES = Path(__file__).resolve().parents[1] / "fixtures"


def test_schedule13_xml_preserves_beneficial_ownership_semantics() -> None:
    row = parse_schedule13_xml(
        (_FIXTURES / "sec_schedule13g_aapl.xml").read_text(encoding="utf-8"),
        accession_number="0002100119-26-000139",
        filed_date="2026-04-29",
        form="SCHEDULE 13G",
    )

    assert row is not None
    assert row.reporter == "Vanguard Capital Management"
    assert row.issuer_cik == 320193 and row.cusip == "037833100"
    assert row.security_title == "Common Stock"
    assert row.event_date == "2026-03-31"
    assert row.shares == 1_099_168_953
    assert row.holding_pct == 7.48
    assert row.sole_voting_power == 145_321_305
    assert row.sole_dispositive_power == 1_099_168_953
    assert row.rule == "Rule 13d-1(b)"


def test_schedule13_filings_fences_acceptance_timestamp_not_only_date() -> None:
    payload = {"filings": {"recent": {
        "accessionNumber": ["0001", "0002"],
        "filingDate": ["2026-04-29", "2026-04-29"],
        "acceptanceDateTime": ["2026-04-29T19:00:00.000Z", "2026-04-29T21:00:00.000Z"],
        "form": ["SCHEDULE 13G", "SCHEDULE 13G/A"],
        "primaryDocument": ["xslSCHEDULE_13G_X02/primary_doc.xml", "late.xml"],
    }}}

    rows = parse_schedule13_filings(payload, pit_cutoff="2026-04-29T20:00:00+00:00")

    assert [row.accession_number for row in rows] == ["0001"]
    assert rows[0].primary_document == "primary_doc.xml"


def test_schedule13_client_fetches_raw_xml_and_projects_major_holder() -> None:
    payload = {"filings": {"recent": {
        "accessionNumber": ["0002100119-26-000139"],
        "filingDate": ["2026-04-29"],
        "acceptanceDateTime": ["2026-04-29T20:40:10.000Z"],
        "form": ["SCHEDULE 13G"],
        "primaryDocument": ["xslSCHEDULE_13G_X02/primary_doc.xml"],
    }}}
    xml = (_FIXTURES / "sec_schedule13g_aapl.xml").read_text(encoding="utf-8")
    calls: list[str] = []

    def fetch(url: str):
        calls.append(url)
        return payload if url.endswith(".json") else xml

    rows = SecSchedule13Client(fetch_fn=fetch).fetch_major_holders(
        320193, pit_cutoff="2026-05-01T00:00:00+00:00"
    )

    assert len(rows) == 1 and rows[0].holding_pct == 7.48
    assert calls[-1].endswith("/000210011926000139/primary_doc.xml")


def test_schedule13_amendment_inherits_identity_before_state_keying() -> None:
    payload = {"filings": {"recent": {
        "accessionNumber": ["0002", "0001"],
        "filingDate": ["2026-04-30", "2026-04-29"],
        "acceptanceDateTime": [
            "2026-04-30T20:00:00.000Z", "2026-04-29T20:00:00.000Z",
        ],
        "form": ["SCHEDULE 13G/A", "SCHEDULE 13G"],
        "primaryDocument": ["amendment.xml", "initial.xml"],
    }}}
    initial = """<edgarSubmission><reportingPersonName>Holder LLC</reportingPersonName>
      <issuerCusipNumber>037833100</issuerCusipNumber>
      <securitiesClassTitle>Common Stock</securitiesClassTitle>
      <classPercent>7.0</classPercent></edgarSubmission>"""
    amendment = """<edgarSubmission><reportingPersonName>Holder LLC</reportingPersonName>
      <previousAccessionNumber>0001</previousAccessionNumber>
      <classPercent>7.5</classPercent></edgarSubmission>"""

    def fetch(url: str):
        if url.endswith(".json"):
            return payload
        return amendment if url.endswith("amendment.xml") else initial

    rows = SecSchedule13Client(fetch_fn=fetch).fetch_major_holders(
        320193, pit_cutoff="2026-05-01T00:00:00+00:00"
    )

    assert len(rows) == 1
    assert rows[0].receipt_no == "0002"
    assert rows[0].cusip == "037833100" and rows[0].security_title == "Common Stock"
    assert rows[0].holding_pct == 7.5


def test_schedule13_client_can_reuse_shared_submissions_payload() -> None:
    payload = {"filings": {"recent": {
        "accessionNumber": ["0002100119-26-000139"],
        "filingDate": ["2026-04-29"],
        "acceptanceDateTime": ["2026-04-29T20:40:10.000Z"],
        "form": ["SCHEDULE 13G"],
        "primaryDocument": ["primary_doc.xml"],
    }}}
    xml = (_FIXTURES / "sec_schedule13g_aapl.xml").read_text(encoding="utf-8")

    class Shared:
        calls = 0

        def fetch_payload(self, cik: int):
            assert cik == 320193
            self.calls += 1
            return payload

    shared = Shared()
    rows = SecSchedule13Client(
        fetch_fn=lambda _url: xml, submissions_client=shared
    ).fetch_major_holders(320193, pit_cutoff="2026-05-01T00:00:00+00:00")

    assert len(rows) == 1
    assert shared.calls == 1
