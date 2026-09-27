from __future__ import annotations

from pathlib import Path

from stockbot.markets.us.sources.sec_company_filing import (
    SecCompanyFilingClient,
    build_sec_business_facts,
    build_sec_disclosures,
    extract_8k_item_sections,
    extract_item1_business,
)
from stockbot.markets.us.sources.sec_submissions import SecFiling

_FIXTURES = Path(__file__).resolve().parents[1] / "fixtures"


def _filing(*, form: str, items: tuple[str, ...] = ()) -> SecFiling:
    return SecFiling(
        accession_number="0000320193-26-000018",
        filed_date="2026-07-30",
        accepted_at="2026-07-30T20:30:28+00:00",
        report_date="2026-07-30",
        form=form,
        primary_document="aapl-20260730.htm",
        items=items,
        archive_url=(
            "https://www.sec.gov/Archives/edgar/data/320193/"
            "000032019326000018/aapl-20260730.htm"
        ),
    )


def test_sec_disclosures_preserve_form_items_links_and_deterministic_risk() -> None:
    rows = build_sec_disclosures((
        _filing(form="8-K", items=("2.02", "9.01")),
        _filing(form="8-K", items=("1.03",)),
        _filing(form="10-Q"),
    ))

    assert rows[0].risk_level == "INFO"
    assert "영업실적" in rows[0].title
    assert rows[0].filing_items == ("2.02", "9.01")
    assert rows[0].source_url.endswith("aapl-20260730.htm")
    assert rows[1].risk_level == "CRITICAL" and "파산" in rows[1].title
    assert rows[2].title == "10-Q · 분기보고서"
    assert all(row.document_status == "METADATA_ONLY" for row in rows)


def test_sec_filing_body_extracts_contract_direction_and_microcap_risk_lenses() -> None:
    filing = _filing(form="8-K", items=("1.01", "7.01"))
    body = """
    <html><body><p>The Company entered into an AI development services agreement.
    The aggregate contract value is $3,000,000 and shall be paid by the Company in five
    milestone payments. The Company owns the intellectual property and may terminate the
    agreement for an uncured material breach.</p><p>Nasdaq notified the Company that it no
    longer complies with the minimum bid price listing requirement.</p></body></html>
    """

    rows = build_sec_disclosures(
        (filing,), documents={filing.accession_number: body},
        sector="Technology", industry="Software", market_cap_usd=50_000_000,
    )

    row = rows[0]
    assert row.document_status == "PARSED"
    assert any("마이크로캡" in lens for lens in row.analysis_lenses)
    assert any(item.category == "contract" and "회사의 지급" in item.text for item in row.findings)
    assert any(item.category == "listing" for item in row.findings)
    assert row.risk_level == "CRITICAL"
    assert row.summary_line and row.findings[0].finding_id in row.summary_line


def test_sec_client_fetches_event_filing_primary_and_attachment() -> None:
    filing = _filing(form="8-K", items=("2.02", "9.01"))

    class Submissions:
        def fetch_filings(self, *args, **kwargs):
            return (filing,)

    base = filing.archive_url.rsplit("/", 1)[0]
    index_url = f"{base}/{filing.accession_number}-index.html"
    pages = {
        filing.archive_url: "<p>Item 2.02 results were furnished in Exhibit 99.1.</p>",
        index_url: (
            '<a href="/index.htm">Home</a><a href="/edgar/searchedgar/companysearch.html">Search</a>'
            '<table class="tableFile" summary="Document Format Files">'
            '<tr><td>2</td><td>PRESS RELEASE</td><td><a href="ex99-1.htm">ex99-1.htm</a></td>'
            '<td>EX-99.1</td><td>100</td></tr></table>'
        ),
        f"{base}/ex99-1.htm": (
            "<p>Cash and cash equivalents were $8 million and the Company identified "
            "substantial doubt about its ability to continue as a going concern.</p>"
        ),
    }
    client = SecCompanyFilingClient(Submissions(), fetch_fn=lambda url: pages[url])

    row = client.fetch_disclosures(
        320193, pit_cutoff="2026-07-30T21:00:00+00:00", limit=1,
        sector="Technology", industry="Software", market_cap_usd=50_000_000,
    )[0]

    assert row.document_status == "PARSED"
    assert any(item.category == "going_concern" for item in row.findings)


def test_sec_client_preserves_html_table_row_locator_until_shared_extractor() -> None:
    filing = _filing(form="8-K", items=("1.01",))

    class Submissions:
        def fetch_filings(self, *args, **kwargs):
            return (filing,)

    base = filing.archive_url.rsplit("/", 1)[0]
    pages = {
        filing.archive_url: (
            "<h2>Item 1.01 Entry into Agreement</h2><table><tr><th>Contract value</th>"
            "<td>$3,000,000</td></tr><tr><th>Termination right</th>"
            "<td>Uncured material breach</td></tr></table>"
        ),
        f"{base}/{filing.accession_number}-index.html": "<html></html>",
    }
    client = SecCompanyFilingClient(Submissions(), fetch_fn=lambda url: pages[url])

    row = client.fetch_disclosures(
        320193, pit_cutoff="2026-07-30T21:00:00+00:00", limit=1,
    )[0]
    contracts = [item for item in row.findings if item.category == "contract"]

    contract_value = next(item for item in contracts if "Contract value" in item.text)
    assert "Contract value | $3,000,000" in contract_value.text
    assert contract_value.source_locator and "section:Item 1.01" in contract_value.source_locator


def test_8k_item_extraction_does_not_attribute_unheaded_exhibit_to_last_item() -> None:
    document = (
        "Item 2.02 Results of Operations\nThe Company reported annual recurring revenue.\n"
        "Item 9.01 Financial Statements and Exhibits\n"
        "The financial statements and related exhibit are furnished herewith for reference.\n"
        "[EXHIBIT ex99-1.htm]\nThe Company identified substantial doubt about its "
        "ability to continue as a going concern."
    )

    sections = extract_8k_item_sections(document)

    assert "annual recurring revenue" in sections["2.02"]
    assert "substantial doubt" not in sections["9.01"]


def test_item_and_whole_document_passes_do_not_duplicate_same_body_finding() -> None:
    filing = _filing(form="8-K", items=("1.01",))
    body = (
        "Item 1.01 Entry into a Material Definitive Agreement\n"
        "The Company entered into an agreement with a contract value of $3 million."
    )

    row = build_sec_disclosures((filing,), documents={filing.accession_number: body})[0]
    contracts = [finding for finding in row.findings if finding.category == "contract"]

    assert len(contracts) == 1
    assert contracts[0].filing_item == "1.01"


def test_item1_extractor_skips_table_of_contents_and_stops_before_item1a() -> None:
    html = (_FIXTURES / "sec_10k_item1_aapl.html").read_text(encoding="utf-8")

    section = extract_item1_business(html)

    assert section is not None
    assert "designs, manufactures and markets smartphones" in section
    assert "Table of Contents" not in section
    assert "global market risks" not in section


def test_business_facts_are_bounded_source_excerpts_with_sec_provenance() -> None:
    html = (_FIXTURES / "sec_10k_item1_aapl.html").read_text(encoding="utf-8")
    filing = _filing(form="10-K")

    rows = build_sec_business_facts(filing, html, max_excerpts=3, excerpt_chars=240)

    assert 1 <= len(rows) <= 3
    assert all(len(row.text) <= 280 for row in rows)
    assert all(row.accession_number == filing.accession_number for row in rows)
    assert all(row.form_type == "10-K" and row.source_url == filing.archive_url for row in rows)


def test_business_excerpts_cover_the_full_item1_span_not_only_its_opening() -> None:
    opening = " ".join(
        f"Product sentence {index} describes a sufficiently detailed operating fact."
        for index in range(18)
    )
    html = (
        "<h2>Item 1. Business</h2><p>" + opening + "</p>"
        "<h3>Human Capital</h3><p>Human capital includes employee development and retention.</p>"
        "<h2>Item 1A. Risk Factors</h2>"
    )

    rows = build_sec_business_facts(_filing(form="10-K"), html, max_excerpts=3, excerpt_chars=220)

    assert len(rows) == 3
    assert "Human capital" in rows[-1].text
