from __future__ import annotations

from trade.application.filing_intelligence import build_filing_capsule, build_filing_findings


def test_resolved_going_concern_language_is_not_a_critical_risk() -> None:
    findings = build_filing_findings(
        "Management concluded that there is no substantial doubt about the company's "
        "ability to continue as a going concern for the next twelve months.",
        receipt_no="0000123456",
    )

    assert len(findings) == 1
    assert findings[0].category == "going_concern_resolved"
    assert findings[0].importance == "INFO"


def test_html_table_row_and_section_locator_survive_extraction() -> None:
    findings = build_filing_findings(
        "<h2>단일판매 공급계약</h2><table><tr><th>계약금액</th>"
        "<td>12,300백만원</td></tr><tr><th>해지권</th><td>상대방 귀책 시 행사</td></tr></table>",
        receipt_no="202608130001",
        sector="산업재",
    )

    assert findings
    assert any("계약금액 | 12,300백만원" in row.text for row in findings)
    assert all(row.source_locator for row in findings)
    assert any("section:단일판매 공급계약" in row.source_locator for row in findings)


def test_capsule_reports_selected_and_omitted_finding_coverage() -> None:
    findings = build_filing_findings(
        "The company entered a material agreement with a termination right. "
        "Inventory increased significantly and customer concentration remains elevated.",
        receipt_no="0000123456",
        sector="software",
        limit=8,
    )
    capsule = build_filing_capsule([{
        "receipt_no": "0000123456",
        "form_type": "8-K",
        "filed_at": "2026-08-12T00:00:00+00:00",
        "risk_level": "CAUTION",
        "document_status": "PARSED",
        "findings": [row.to_dict() for row in findings],
    }], max_filings=1, max_findings_per_filing=1, as_of="2026-08-13T00:00:00+00:00")

    coverage = capsule["coverage"]
    assert coverage["total_findings"] == len(findings)
    assert coverage["included_findings"] == 1
    assert coverage["omitted_findings"] == len(findings) - 1
    assert capsule["filings"][0]["findings"][0]["source_locator"]


def test_long_block_excerpt_keeps_the_phrase_that_triggered_the_finding() -> None:
    text = ("ordinary operating background " * 35) + (
        "Management identified substantial doubt about the company's ability to continue "
        "as a going concern."
    )

    findings = build_filing_findings(text, receipt_no="0000123456")

    going_concern = next(row for row in findings if row.category == "going_concern")
    assert "substantial doubt" in going_concern.text.lower()
    assert len(going_concern.text) <= 520


def test_category_diversity_prevents_repeated_liquidity_lines_from_hiding_dilution() -> None:
    paragraphs = "".join(
        f"<p>Liquidity discussion {index} states cash and cash equivalents were limited.</p>"
        for index in range(10)
    )
    paragraphs += "<p>The company may issue shares through an at-the-market facility.</p>"

    findings = build_filing_findings(paragraphs, receipt_no="0000123456", limit=8)

    assert len(findings) == 8
    assert any(row.category == "dilution" for row in findings)


def test_inline_xbrl_hidden_facts_are_not_treated_as_visible_narrative() -> None:
    findings = build_filing_findings(
        "<html><body><ix:hidden>substantial doubt about going concern</ix:hidden>"
        "<p>Ordinary visible company background with no risk phrase.</p></body></html>",
        receipt_no="0000123456",
    )

    assert findings == ()
