from __future__ import annotations

from stockbot.markets.us.sources.sec_research import extract_segment_records
from stockbot.markets.us.sources.sec_submissions import SecFiling


def test_inline_xbrl_segment_fact_requires_explicit_member() -> None:
    filing = SecFiling(
        accession_number="0001-26-000001", filed_date="2026-05-01",
        accepted_at="2026-05-01T12:00:00+00:00", report_date="2026-03-31", form="10-Q",
        primary_document="x.htm", items=(),
        archive_url="https://www.sec.gov/Archives/edgar/data/1/x.htm",
    )
    document = b"""
      <html><body>
      <xbrli:context id="C1"><xbrli:period><xbrli:startDate>2026-01-01</xbrli:startDate><xbrli:endDate>2026-03-31</xbrli:endDate></xbrli:period>
      <xbrli:scenario><xbrldi:explicitMember dimension="aapl:ProductAxis">aapl:IPhoneMember</xbrldi:explicitMember></xbrli:scenario></xbrli:context>
      <ix:nonFraction name="us-gaap:RevenueFromContractWithCustomerExcludingAssessedTax" contextRef="C1" unitRef="USD" scale="6">10,000</ix:nonFraction>
      <ix:nonFraction name="us-gaap:RevenueFromContractWithCustomerExcludingAssessedTax" contextRef="NO_DIM" unitRef="USD">20</ix:nonFraction>
      </body></html>
    """
    rows = extract_segment_records(document, filing)
    assert len(rows) == 1
    assert rows[0].title == "aapl:IPhoneMember"
    assert next(m.value for m in rows[0].metrics if m.key == "value") == 10_000_000_000
