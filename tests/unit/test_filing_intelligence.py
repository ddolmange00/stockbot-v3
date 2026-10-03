from __future__ import annotations

from stockbot.analysis.filing_intelligence import (
    FILING_DIGEST_PROMPT_REVISION,
    build_filing_capsule,
    build_filing_findings,
    filing_finding_risk_rank,
)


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


def test_capsule_projects_a_bounded_llm_digest_and_counts_digested_filings() -> None:
    """DK-3: 원문 다이제스트는 요약·키워드만 bounded 로 실린다(판정 축 불개입)."""
    capsule = build_filing_capsule(
        [
            {
                "receipt_no": "20260812000123",
                "form_type": "CATALYST",
                "filed_at": "2026-08-12T00:00:00+09:00",
                "risk_level": "CAUTION",
                "document_status": "PARSED",
                "findings": [],
                "filing_items": ["kind:CATALYST"],
                "llm_digest": {
                    "summary": "요약" * 400,
                    "keywords": [f"키워드{index}" for index in range(12)],
                    "model": "qwen2.5:14b",
                    "prompt_revision": FILING_DIGEST_PROMPT_REVISION,
                    "source_doc_fingerprint": "0123456789abcdef",
                    "created_at": "2026-08-16T02:00:00+00:00",
                },
            },
            {
                "receipt_no": "20260811000001",
                "form_type": "ROUTINE",
                "filed_at": "2026-08-11T00:00:00+09:00",
                "risk_level": "INFO",
                "document_status": "PARSED",
                "findings": [],
                "filing_items": ["kind:ROUTINE"],
            },
        ],
        as_of="2026-08-13T00:00:00+00:00",
    )

    digested = capsule["filings"][0]["llm_digest"]
    assert len(digested["summary"]) == 300
    assert len(digested["keywords"]) == 8
    assert set(digested) == {"summary", "keywords"}
    assert "llm_digest" not in capsule["filings"][1]
    assert capsule["coverage"]["digested_filings"] == 1
    assert capsule["deterministic_gate"]["hard_block"] is False


def test_capsule_without_usable_filings_still_reports_zero_digested() -> None:
    capsule = build_filing_capsule([], as_of="2026-08-13T00:00:00+00:00")

    assert capsule["coverage"]["digested_filings"] == 0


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


def test_audit_header_is_reference_but_the_actual_uncertainty_row_is_risk() -> None:
    header = (
        "사업연도 | 구분 | 감사인 | 감사의견 | 의견변형사유 | "
        "계속기업 관련중요한 불확실성 | 강조사항 | 핵심감사사항"
    )
    rows = build_filing_findings(header, receipt_no="20260814003665")
    concern = next(row for row in rows if row.category == "going_concern")
    assert concern.confirmation_status == "REFERENCE"
    assert concern.risk_level is None and filing_finding_risk_rank(concern) == 0
    actual = build_filing_findings(
        "<table><tr><td>계속기업 관련 중요한 불확실성</td>"
        "<td>존재합니다. 차입금 상환 재원 확보가 불확실합니다.</td></tr></table>",
        receipt_no="actual-audit-row",
    )
    risk = next(row for row in actual if row.category == "going_concern")
    assert risk.confirmation_status == "CONFIRMED" and risk.risk_level == "CRITICAL"
    assert filing_finding_risk_rank(risk) == 4 and risk.source_locator


def test_charter_restatement_and_financial_nonreliance_have_different_semantics() -> None:
    charter = build_filing_findings(
        "The amendment and restatement of our Charter requires a supermajority vote.",
        receipt_no="000104581026000036",
    )
    row = next(item for item in charter if item.category == "corporate_document_restatement")
    assert row.importance == "HIGH" and filing_finding_risk_rank(row) == 0
    assert row.risk_level is None and row.extraction_revision == "filing_semantics.v2"
    financial = build_filing_findings(
        "The previously issued financial statements should no longer be relied upon. "
        "The Company will restate those financial statements.", receipt_no="actual-4.02",
    )
    assert any(filing_finding_risk_rank(item) == 4 for item in financial)
    assert row.source_fingerprint != financial[0].source_fingerprint


def test_hypothetical_concern_and_contents_do_not_assert_an_active_event() -> None:
    hypothetical = build_filing_findings(
        "If demand deteriorates, substantial doubt about our ability to continue as a "
        "going concern may arise.", receipt_no="hypothetical",
    )
    assert hypothetical and all(row.risk_level is None for row in hypothetical)
    contents = build_filing_findings(
        "Going concern and substantial doubt .......... 42", receipt_no="contents",
    )
    assert contents[0].confirmation_status == "REFERENCE"
    actual = build_filing_findings(
        "Management identified substantial doubt about our ability to continue as a "
        "going concern.", receipt_no="actual",
    )
    assert filing_finding_risk_rank(actual[0]) == 4


def test_old_explanation_is_retained_in_input_but_not_published_under_new_policy() -> None:
    source = {
        "receipt_no": "20260814003665", "document_status": "PARSED", "findings": [],
        "llm_digest": {"summary": "과거 설명", "keywords": ["감사"], "prompt_revision": "filing_digest.v1"},
    }
    capsule = build_filing_capsule([source])
    assert source["llm_digest"]["summary"] == "과거 설명"
    assert capsule["filings"][0]["llm_digest_status"] == "STALE_FACTS_OR_POLICY"
    assert "llm_digest" not in capsule["filings"][0]


def test_control_absence_and_actual_weakness_or_issuance_are_not_mixed() -> None:
    absent = build_filing_findings("The Company has no material weaknesses in internal control over financial reporting.", receipt_no="absence")
    assert absent[0].confirmation_status == "NEGATED" and filing_finding_risk_rank(absent[0]) == 0
    active = build_filing_findings("The Company has identified a material weakness in internal control over financial reporting.", receipt_no="active")
    assert active[0].category == "internal_control" and filing_finding_risk_rank(active[0]) == 4
    issued = build_filing_findings("The Company issued convertible bonds in a financing offering this quarter.", receipt_no="issued")
    assert any(row.category == "dilution" and filing_finding_risk_rank(row) == 3 for row in issued)
