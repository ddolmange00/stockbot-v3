"""document.xml 기반 공급계약·잠정실적 숫자 파서 (라이브 fixture)."""
from __future__ import annotations

from pathlib import Path

from stockbot.markets.kr.sources.dart_document_metrics import (
    extract_document_html,
    parse_preliminary_earnings_html,
    parse_supply_contract_html,
    title_wants_earnings_metrics,
    title_wants_supply_metrics,
)

_FIX = Path(__file__).resolve().parents[1] / "fixtures"


def test_title_gates() -> None:
    assert title_wants_supply_metrics("단일판매ㆍ공급계약체결")
    assert title_wants_supply_metrics("단일판매ㆍ공급계약체결(자율공시)")
    assert not title_wants_supply_metrics("분기보고서")
    assert title_wants_earnings_metrics("연결재무제표기준영업(잠정)실적(공정공시)")
    assert title_wants_earnings_metrics("영업(잠정)실적(공정공시)")
    assert not title_wants_earnings_metrics("단일판매ㆍ공급계약체결")


def test_parse_supply_contract_with_counterparty() -> None:
    html = (_FIX / "dart_supply_contract_samsung_display.html").read_text(encoding="utf-8")
    facts = parse_supply_contract_html(html)
    assert facts is not None
    assert facts.contract_amount_krw == 4_500_000_000
    assert facts.recent_sales_krw == 80_504_197_379
    assert facts.sales_ratio_pct == 5.59
    assert facts.counterparty == "삼성디스플레이(주)"
    assert facts.region == "대한민국"
    assert facts.start_date == "2026-06-25"
    assert facts.end_date == "2026-11-30"
    assert "45.0억원" in facts.summary_line()
    assert any(t.startswith("amount_krw:4500000000") for t in facts.filing_tags())


def test_parse_supply_contract_usd_note_and_hidden_counterparty() -> None:
    html = (_FIX / "dart_supply_contract_drgem.html").read_text(encoding="utf-8")
    facts = parse_supply_contract_html(html)
    assert facts is not None
    assert facts.contract_amount_krw == 19_259_280_612
    assert facts.sales_ratio_pct == 18.74
    assert facts.counterparty is None  # 공시 상 '-'
    assert facts.region == "터키"
    assert facts.currency_note and "USD" in facts.currency_note
    assert "18.74" in facts.summary_line()


def test_parse_preliminary_earnings_samsung_fixture() -> None:
    html = (_FIX / "dart_prelim_earnings_samsung.html").read_text(encoding="utf-8")
    facts = parse_preliminary_earnings_html(html)
    assert facts is not None
    assert facts.unit == "억원"
    assert facts.revenue == 1_714_995
    assert facts.operating_income == 894_924
    assert facts.net_income == 716_245
    assert facts.revenue_yoy_pct == 130.0
    assert facts.period_start == "2026-04-01"
    assert facts.period_end == "2026-06-30"
    line = facts.summary_line()
    assert "잠정실적" in line and "매출" in line and "영업이익" in line


def test_extract_document_html_from_zip_bytes() -> None:
    import io
    import zipfile

    body = "<html><body>계약금액</body></html>".encode()
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w") as zf:
        zf.writestr("20260101000001.xml", body)
    html = extract_document_html(buf.getvalue(), receipt_no="20260101000001")
    assert "계약금액" in html


def test_receipt_named_primary_document_wins_over_larger_attachment() -> None:
    import io
    import zipfile

    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w") as zf:
        zf.writestr(
            "20260101000001.xml",
            "<html><body>주요사항보고서 계약금액 50억원</body></html>",
        )
        zf.writestr(
            "audit_attachment.xml",
            "<html><body>첨부 감사자료 " + ("반복 " * 500) + "</body></html>",
        )

    html = extract_document_html(buf.getvalue(), receipt_no="20260101000001")

    assert "계약금액 50억원" in html
    assert "첨부 감사자료" not in html
