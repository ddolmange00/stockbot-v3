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
      <issuerCik>0000320193</issuerCik>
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


# ── EDGAR 13D spellings · 13G issuerCusip · filings the company made about other issuers ──────────
# Fixtures = trimmed primary documents from observe/sec_documents.sqlite3 (cached 2025-2026 filings).


def test_schedule13d_reads_the_13d_element_names() -> None:
    row = parse_schedule13_xml(
        (_FIXTURES / "sec_schedule13d_cni.xml").read_text(encoding="utf-8"),
        accession_number="0000902664-25-002033", filed_date="2025-04-30", form="SCHEDULE 13D/A",
    )
    assert row is not None
    assert row.reporter == "TCI Fund Management Limited"
    # 13D says issuerCIK / issuerCUSIP / dateOfEvent / aggregateAmountOwned / percentOfClass: all of
    # them were None before (every stored 13D row had no issuer, shares or percent).
    assert row.issuer_cik == 16868 and row.cusip == "136375102"
    assert row.event_date == "2025-04-28"
    assert row.shares == 26_166_798 and row.holding_pct == 4.2
    assert row.previous_accession == "0000902664-21-004063"


def test_schedule13g_reads_the_issuer_cusip_spelling() -> None:
    row = parse_schedule13_xml(
        (_FIXTURES / "sec_schedule13g_intc.xml").read_text(encoding="utf-8"),
        accession_number="0000102909-26-000197", filed_date="2026-01-29", form="SCHEDULE 13G/A",
    )
    assert row is not None
    assert row.issuer_cik == 50863 and row.cusip == "458140100"
    assert row.shares == 404_520_480 and row.holding_pct == 8.11


def test_a_filing_naming_several_cusips_is_not_attributed_to_one() -> None:
    xml = """<edgarSubmission xmlns="http://www.sec.gov/edgar/schedule13g"><formData><coverPageHeader>
      <issuerInfo><issuerCik>0000050863</issuerCik><issuerCusips>
        <issuerCusipNumber>458140100</issuerCusipNumber><issuerCusipNumber>458140209</issuerCusipNumber>
      </issuerCusips></issuerInfo></coverPageHeader>
      <coverPageHeaderReportingPersonDetails><reportingPersonName>Holder</reportingPersonName>
      </coverPageHeaderReportingPersonDetails></formData></edgarSubmission>"""
    row = parse_schedule13_xml(xml, accession_number="x", filed_date="2026-01-01", form="SCHEDULE 13G")
    assert row is not None and row.issuer_cik == 50863 and row.cusip is None


_INTEL_ON_MOBILEYE = """<?xml version="1.0" encoding="UTF-8"?><edgarSubmission xmlns="http://www.sec.gov/edgar/schedule13g">
  <formData><coverPageHeader>
    <securitiesClassTitle>Class A Common Stock, $0.01 par value per share</securitiesClassTitle>
    <eventDateRequiresFilingThisStatement>09/30/2025</eventDateRequiresFilingThisStatement>
    <issuerInfo><issuerCik>0001910139</issuerCik><issuerName>Mobileye Global Inc.</issuerName>
      <issuerCusip>60741F104</issuerCusip></issuerInfo>
  </coverPageHeader>
  <coverPageHeaderReportingPersonDetails>
    <reportingPersonName>INTEL CORP</reportingPersonName>
    <reportingPersonBeneficiallyOwnedAggregateNumberOfShares>655268015.00</reportingPersonBeneficiallyOwnedAggregateNumberOfShares>
    <classPercent>79.8</classPercent>
  </coverPageHeaderReportingPersonDetails></formData></edgarSubmission>"""


def test_the_companys_own_filings_about_other_issuers_are_not_its_holders() -> None:
    # EDGAR lists a schedule under the filer's CIK too: Intel's submissions carry Intel's 13G on
    # Mobileye beside Vanguard's 13G on Intel. Before: both became "major holders of Intel" and the
    # 13F link saw two CUSIPs (52 stored US analyses refused, BMO/RY/STT/TD/NVDA/PFE/JNJ/PLTR among them).
    payload = {"filings": {"recent": {
        "accessionNumber": ["0000102909-26-000197", "0000050863-25-000190"],
        "filingDate": ["2026-01-29", "2025-11-13"],
        "acceptanceDateTime": ["2026-01-29T15:00:00.000Z", "2025-11-13T15:00:00.000Z"],
        "form": ["SCHEDULE 13G/A", "SCHEDULE 13G/A"],
        "primaryDocument": ["primary_doc.xml", "primary_doc.xml"],
    }}}
    vanguard = (_FIXTURES / "sec_schedule13g_intc.xml").read_text(encoding="utf-8")

    def fetch(url: str):
        if url.endswith(".json"):
            return payload
        return vanguard if "000010290926000197" in url else _INTEL_ON_MOBILEYE

    rows = SecSchedule13Client(fetch_fn=fetch).fetch_major_holders(
        50863, pit_cutoff="2026-05-01T00:00:00+00:00"
    )
    assert [(row.reporter, row.cusip) for row in rows] == [("The Vanguard Group", "458140100")]
