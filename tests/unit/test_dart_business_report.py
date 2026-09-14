from __future__ import annotations

import io
import zipfile

import pytest

from stockbot.markets.kr.sources.dart_business_report import (
    load_business_document_cached,
    load_latest_business_report_receipt_cached,
    parse_business_document_zip,
    parse_latest_business_report_receipt,
)
from stockbot.markets.kr.sources.dart_client import DartApiError

_RECEIPT = "20260331000123"


def _document_zip(*paragraphs: str) -> bytes:
    xml = (
        "<DOCUMENT><SECTION-1><TITLE>II. 사업의 내용</TITLE>"
        "<SECTION-2><TITLE>1. 사업의 개요</TITLE>"
        + "".join(f"<P>{paragraph}</P>" for paragraph in paragraphs)
        + "</SECTION-2></SECTION-1>"
        "<SECTION-1><TITLE>III. 재무에 관한 사항</TITLE><P>재무 문장</P></SECTION-1>"
        "</DOCUMENT>"
    ).encode("utf-8")
    output = io.BytesIO()
    with zipfile.ZipFile(output, "w", zipfile.ZIP_DEFLATED) as archive:
        archive.writestr(f"{_RECEIPT}.xml", xml)
    return output.getvalue()


def test_parse_business_document_keeps_only_verbatim_business_sentences() -> None:
    sentences = parse_business_document_zip(
        _document_zip(
            "당사는 반도체 제품을 생산ㆍ판매합니다. 해외 생산법인을 운영합니다.",
            "☞ 자세한 사항은 다른 항목을 참고하시기 바랍니다.",
        ),
        receipt_no=_RECEIPT,
    )

    assert sentences == (
        "당사는 반도체 제품을 생산ㆍ판매합니다.",
        "해외 생산법인을 운영합니다.",
    )
    assert all("재무 문장" not in sentence for sentence in sentences)


def test_document_parser_distinguishes_dart_error_xml_and_zip_safety_limits() -> None:
    with pytest.raises(DartApiError, match="status=020"):
        parse_business_document_zip(
            b'<?xml version="1.0"?><result><status>020</status><message>limit</message></result>',
            receipt_no=_RECEIPT,
        )

    with pytest.raises(DartApiError, match="uncompressed size"):
        parse_business_document_zip(
            _document_zip("A" * 2000), receipt_no=_RECEIPT, max_uncompressed_bytes=500,
        )


def test_latest_business_report_receipt_requires_official_a001_identity() -> None:
    payload = {
        "status": "000", "message": "정상", "list": [
            {"report_nm": "사업보고서 (2025.12)", "rcept_no": _RECEIPT,
             "rcept_dt": "20260331", "pblntf_detail_ty": "A001"},
            {"report_nm": "분기보고서", "rcept_no": "20260515000123",
             "rcept_dt": "20260515", "pblntf_detail_ty": "A003"},
        ],
    }

    assert parse_latest_business_report_receipt(payload) == _RECEIPT
    assert parse_latest_business_report_receipt(
        {"status": "013", "message": "조회된 데이타가 없습니다."}
    ) is None
    with pytest.raises(DartApiError):
        parse_latest_business_report_receipt({"status": "020", "message": "limit"})


def test_latest_business_report_ignores_attachment_only_correction() -> None:
    payload = {
        "status": "000", "message": "정상", "list": [
            {"report_nm": "[첨부정정]사업보고서 (2025.12)",
             "rcept_no": "20260403000835", "rcept_dt": "20260403",
             "pblntf_detail_ty": "A001"},
            {"report_nm": "사업보고서 (2025.12)",
             "rcept_no": "20260318001570", "rcept_dt": "20260318",
             "pblntf_detail_ty": "A001"},
        ],
    }

    assert parse_latest_business_report_receipt(payload) == "20260318001570"


def test_business_report_list_and_document_caches_avoid_repeat_network(tmp_path) -> None:
    json_calls = []
    byte_calls = []

    def get_json(url, params):
        json_calls.append((url, params))
        return {"status": "000", "list": [{
            "report_nm": "사업보고서", "rcept_no": _RECEIPT,
            "rcept_dt": "20260331", "pblntf_detail_ty": "A001",
        }]}

    def get_bytes(url, params):
        byte_calls.append((url, params))
        return _document_zip("당사는 반도체 제품을 생산합니다.")

    first_receipt = load_latest_business_report_receipt_cached(
        get_json, "secret", "00126380", "20250101", "20260730",
        tmp_path / "latest_business.json",
    )
    second_receipt = load_latest_business_report_receipt_cached(
        get_json, "secret", "00126380", "20250101", "20260730",
        tmp_path / "latest_business.json",
    )
    first = load_business_document_cached(
        get_bytes, "secret", _RECEIPT, tmp_path / "business_document.json",
    )
    second = load_business_document_cached(
        get_bytes, "secret", _RECEIPT, tmp_path / "business_document.json",
    )

    assert first_receipt == second_receipt == _RECEIPT
    assert first == second == ("당사는 반도체 제품을 생산합니다.",)
    assert len(json_calls) == len(byte_calls) == 1
    assert json_calls[0][1]["pblntf_detail_ty"] == "A001"
    assert json_calls[0][1]["last_reprt_at"] == "N"
    assert byte_calls[0][1]["rcept_no"] == _RECEIPT


def test_empty_business_document_result_is_retried_instead_of_cached(tmp_path) -> None:
    calls = []
    responses = [
        b'<?xml version="1.0"?><result><status>014</status>'
        b'<message>file missing</message></result>',
        _document_zip("당사는 생활환경 에너지 제품을 생산합니다."),
    ]

    def get_bytes(url, params):
        calls.append((url, params))
        return responses.pop(0)

    cache_path = tmp_path / "business_document.json"
    first = load_business_document_cached(get_bytes, "secret", _RECEIPT, cache_path)
    second = load_business_document_cached(get_bytes, "secret", _RECEIPT, cache_path)

    assert first == ()
    assert second == ("당사는 생활환경 에너지 제품을 생산합니다.",)
    assert len(calls) == 2
