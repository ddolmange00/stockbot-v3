from __future__ import annotations

from stockbot.analysis.filing_intelligence import (
    build_filing_capsule,
    build_filing_findings,
)
from stockbot.markets.us.sources.sec_8k_items import SEC_8K_ITEMS, normalize_8k_items
from stockbot.markets.us.sources.sec_company_filing import (
    build_sec_disclosures,
    extract_8k_item_sections,
)
from stockbot.markets.us.sources.sec_submissions import SecFiling


def _filing(items: tuple[str, ...], *, accepted_at: str = "2026-08-01T12:00:00+00:00") -> SecFiling:
    return SecFiling(
        accession_number="0000000001-26-000001",
        filed_date="2026-08-01",
        accepted_at=accepted_at,
        report_date="2026-08-01",
        form="8-K",
        primary_document="event.htm",
        items=items,
        archive_url="https://www.sec.gov/Archives/edgar/data/1/000000000126000001/event.htm",
    )


def test_registry_is_the_complete_32_item_contract() -> None:
    assert len(SEC_8K_ITEMS) == 32
    assert {spec.section for spec in SEC_8K_ITEMS.values()} == set(range(1, 10))
    assert {
        code for code, spec in SEC_8K_ITEMS.items() if spec.deterministic_block
    } == {"1.03", "3.01", "4.02"}
    assert normalize_8k_items("Item 1.5, 4.02; 12.34") == ("1.05", "4.02", "12.34")


def test_item_section_extractor_rejects_short_toc_and_keeps_substantive_body() -> None:
    document = (
        "Table of Contents Item 1.01 Agreement Item 4.02 Non-Reliance "
        "Item 1.01 Entry into a Material Definitive Agreement. "
        "The Company entered an agreement under which the Company shall pay $5 million "
        "in milestone payments and may terminate for uncured breach. "
        "Item 4.02 Non-Reliance on Previously Issued Financial Statements. "
        "The audit committee concluded that the financial statements should no longer be relied upon."
    )

    sections = extract_8k_item_sections(document)

    assert "shall pay $5 million" in sections["1.01"]
    assert "should no longer be relied upon" in sections["4.02"]


def test_metadata_item_is_citable_but_explicitly_not_body_evidence() -> None:
    row = build_sec_disclosures((_filing(("4.02",)),))[0]

    assert row.risk_level == "CRITICAL"
    assert row.document_status == "METADATA_ONLY"
    assert row.findings[0].filing_item == "4.02"
    assert row.findings[0].evidence_basis == "METADATA"
    assert "Item 존재만 증명" in row.findings[0].text


def test_capsule_hard_gate_is_recent_and_surfaces_unknown_items() -> None:
    rows = build_sec_disclosures((_filing(("3.01", "12.34")),))
    capsule = build_filing_capsule(
        [row.to_dict() for row in rows], as_of="2026-08-12T00:00:00+00:00",
    )

    gate = capsule["deterministic_gate"]
    assert gate["hard_block"] is True
    assert gate["reasons"] == ["SEC_8K_ITEM_3.01"]
    assert gate["unknown_items"] == ["12.34"]
    assert capsule["filings"][0]["filing_items"] == ["3.01", "12.34"]

    stale = build_filing_capsule(
        [row.to_dict() for row in rows], as_of="2027-01-15T00:00:00+00:00",
    )["deterministic_gate"]
    assert stale["hard_block"] is False
    assert stale["stale_reasons"] == ["SEC_8K_ITEM_3.01"]


def test_sector_specific_rules_change_actual_extraction_not_only_lenses() -> None:
    sentence = (
        "Annual recurring revenue grew while net retention remained stable and deferred "
        "revenue increased during the reported period."
    )

    software = build_filing_findings(
        sentence, receipt_no="0000000001-26-000001", sector="Technology", industry="Software",
    )
    general = build_filing_findings(
        sentence, receipt_no="0000000001-26-000001", sector="Diversified", industry="Other",
    )

    assert any(finding.category == "operating_metrics" for finding in software)
    assert general == ()
