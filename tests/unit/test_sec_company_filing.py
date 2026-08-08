from __future__ import annotations

from pathlib import Path

from us_trade.observe.providers.sec_company_filing import (
    build_sec_business_facts,
    build_sec_disclosures,
    extract_item1_business,
)
from us_trade.observe.providers.sec_submissions import SecFiling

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
