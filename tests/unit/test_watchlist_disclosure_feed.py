from __future__ import annotations

import io
import json
import zipfile
from datetime import UTC, datetime

import pytest

from stockbot.analysis.filing_digest import document_fingerprint, produce_filing_digest
from stockbot.analysis.watchlist_disclosure_feed import (
    WATCHLIST_DISCLOSURE_SCHEMA,
    fetch_dart_watchlist_filings,
    parse_dart_market_page,
    refresh_watchlist_disclosures,
)
from stockbot.markets.kr.sources.dart_client import DartApiError
from stockbot.shared.paths import watchlist_disclosures_path
from stockbot.shared.utils.atomic_json import write_json
from stockbot.surface.surface_export import _read_watchlist_disclosures
from tests.unit._analysis_lake import store_raw_filing_document


def _dart_row(
    receipt: str,
    *,
    symbol: str = "005930",
    name: str = "삼성전자",
    title: str = "단일판매ㆍ공급계약체결",
    filed: str = "20260821",
) -> dict:
    return {
        "corp_cls": "Y",
        "corp_name": name,
        "corp_code": "00126380",
        "stock_code": symbol,
        "report_nm": title,
        "rcept_no": receipt,
        "flr_nm": name,
        "rcept_dt": filed,
        "rm": "유",
    }


def _page(rows: list[dict], *, page_no: int = 1, total_page: int = 1) -> dict:
    return {
        "status": "000",
        "message": "정상",
        "page_no": page_no,
        "page_count": 100,
        "total_count": len(rows),
        "total_page": total_page,
        "list": rows,
    }


def _document_zip(receipt: str) -> bytes:
    stream = io.BytesIO()
    with zipfile.ZipFile(stream, "w") as archive:
        archive.writestr(
            f"{receipt}.xml",
            "<html><body><h1>공급계약</h1><table><tr><td>계약금액</td>"
            "<td>1,000억원</td></tr></table></body></html>",
        )
    return stream.getvalue()


def test_parse_dart_market_page_preserves_identity_and_rejects_api_errors() -> None:
    parsed, pages = parse_dart_market_page(_page([_dart_row("20260821000001")]))

    assert pages == 1
    assert len(parsed) == 1
    assert parsed[0].symbol == "005930"
    assert parsed[0].receipt_no == "20260821000001"
    assert parsed[0].filed_date == "2026-08-21"

    with pytest.raises(DartApiError):
        parse_dart_market_page({"status": "020", "message": "한도 초과"})


def test_market_fetch_filters_watchlist_and_stops_after_known_tail() -> None:
    calls: list[int] = []
    known = {f"2026082101{i:04d}" for i in range(100)}

    def get_json(_url: str, params: dict[str, str]) -> dict:
        page_no = int(params["page_no"])
        calls.append(page_no)
        if page_no == 1:
            return _page([
                _dart_row("20260821029999"),
                _dart_row("20260821029998", symbol="000660", name="SK하이닉스"),
            ], page_no=1, total_page=3)
        if page_no == 2:
            return _page([
                _dart_row(receipt, symbol="999999", name="비관심")
                for receipt in sorted(known, reverse=True)
            ], page_no=2, total_page=3)
        raise AssertionError("known tail 뒤 페이지를 더 조회하면 안 됩니다")

    rows, meta = fetch_dart_watchlist_filings(
        get_json,
        "x" * 40,
        symbols={"005930"},
        begin_date="2026-08-21",
        end_date="2026-08-21",
        known_market_receipts=known,
    )

    assert calls == [1, 2]
    assert [row.symbol for row in rows] == ["005930"]
    assert meta["stopped_on_known_tail"] is True
    assert meta["truncated"] is False


def test_refresh_builds_fast_dart_and_sec_feed_with_bounded_document_fetch(
    tmp_path,
) -> None:
    output = tmp_path / "watchlist_disclosures.json"
    cache = tmp_path / "dart_analysis_cache"
    receipts = ["20260821000003", "20260821000002", "20260821000001"]
    document_calls: list[str] = []

    def get_json(_url: str, _params: dict[str, str]) -> dict:
        return _page([
            _dart_row(receipts[0], title="단일판매ㆍ공급계약체결"),
            _dart_row(receipts[1], title="영업(잠정)실적(공정공시)"),
            _dart_row(receipts[2], title="임원ㆍ주요주주특정증권등소유상황보고서"),
            _dart_row("20260821000999", symbol="999999", name="비관심"),
        ])

    def get_bytes(_url: str, params: dict[str, str]) -> bytes:
        receipt = params["rcept_no"]
        document_calls.append(receipt)
        return _document_zip(receipt)

    def sec_fetch(symbol: str, _cutoff: str):
        assert symbol == "AAPL"
        return [{
            "accession_number": "0000320193-26-000001",
            "filed_date": "2026-08-21",
            "accepted_at": "2026-08-21T12:00:00+00:00",
            "form": "8-K",
            "archive_url": "https://www.sec.gov/Archives/example.htm",
            "items": ["2.02"],
        }]

    watchlist = [
        {"symbol": "005930", "name": "삼성전자", "market": "KR", "active": True},
        {"symbol": "AAPL", "name": "Apple", "market": "US", "active": True},
        {"symbol": "000660", "name": "SK하이닉스", "market": "KR", "active": False},
    ]
    now = datetime(2026, 8, 21, 13, 0, tzinfo=UTC)
    first = refresh_watchlist_disclosures(
        watchlist_rows=watchlist,
        output_path=output,
        document_cache_dir=cache,
        dart_api_key="x" * 40,
        dart_get_json=get_json,
        dart_get_bytes=get_bytes,
        sec_fetch_filings=sec_fetch,
        now=now,
        max_document_fetches=1,
    )

    assert first["schema_version"] == WATCHLIST_DISCLOSURE_SCHEMA
    assert first["status"] == "LIVE"
    assert first["watchlist_coverage"] == {
        "kr_active": 1, "us_active": 1, "total_active": 2,
    }
    assert first["new_in_this_poll"] == 4
    assert len(first["rows"]) == 4
    assert len(document_calls) == 1
    assert sum(row["document_status"] == "PARSED" for row in first["rows"]) == 1
    routine = next(row for row in first["rows"] if row["receipt_no"] == receipts[2])
    assert routine["form_type"] == "ROUTINE"
    assert routine["document_status"] == "NOT_REQUESTED"
    sec = next(row for row in first["rows"] if row["market"] == "US")
    assert sec["summary_line"].startswith("SEC 8-K")
    assert sec["why_it_matters"]

    second = refresh_watchlist_disclosures(
        watchlist_rows=watchlist,
        output_path=output,
        document_cache_dir=cache,
        dart_api_key="x" * 40,
        dart_get_json=get_json,
        dart_get_bytes=get_bytes,
        sec_fetch_filings=sec_fetch,
        now=datetime(2026, 8, 21, 13, 5, tzinfo=UTC),
        max_document_fetches=0,
    )
    assert second["new_in_this_poll"] == 0
    assert {
        row["event_id"]: row["first_seen_at_utc"] for row in second["rows"]
    } == {
        row["event_id"]: row["first_seen_at_utc"] for row in first["rows"]
    }


def test_refresh_reports_unconfigured_sources_without_inventing_empty_success(tmp_path) -> None:
    record = refresh_watchlist_disclosures(
        watchlist_rows=[
            {"symbol": "005930", "name": "삼성전자", "market": "KR", "active": True},
        ],
        output_path=tmp_path / "feed.json",
        document_cache_dir=tmp_path / "cache",
        now=datetime(2026, 8, 21, 13, 0, tzinfo=UTC),
    )

    assert record["status"] == "NOT_CONFIGURED"
    assert record["rows"] == []
    assert record["source_status"]["opendart"]["status"] == "NOT_CONFIGURED"
    assert "설정되지" in record["blank_reason"]


def test_failed_dart_poll_keeps_the_bootstrap_window_for_the_next_poll(tmp_path) -> None:
    """실패한 폴이 오늘 커서를 전진시키면 전일 장마감 후 공시가 하루 종일 미수집된다."""
    output = tmp_path / "feed.json"
    watchlist = [{"symbol": "005930", "name": "삼성전자", "market": "KR", "active": True}]
    windows: list[tuple[str, str]] = []

    def failing(_url: str, params: dict[str, str]) -> dict:
        windows.append((params["bgn_de"], params["end_de"]))
        raise DartApiError("DART market disclosure status=020")

    first = refresh_watchlist_disclosures(
        watchlist_rows=watchlist,
        output_path=output,
        document_cache_dir=tmp_path / "cache",
        dart_api_key="x" * 40,
        dart_get_json=failing,
        now=datetime(2026, 8, 21, 0, 30, tzinfo=UTC),  # KST 2026-08-21 09:30
        bootstrap_days=2,
    )

    assert first["source_status"]["opendart"]["status"] == "FAILED"
    assert first["dart_poll_date"] == ""
    assert windows[0] == ("20260820", "20260821")

    def recovered(_url: str, params: dict[str, str]) -> dict:
        windows.append((params["bgn_de"], params["end_de"]))
        return _page([_dart_row("20260820000001", filed="20260820")])

    second = refresh_watchlist_disclosures(
        watchlist_rows=watchlist,
        output_path=output,
        document_cache_dir=tmp_path / "cache",
        dart_api_key="x" * 40,
        dart_get_json=recovered,
        now=datetime(2026, 8, 21, 1, 0, tzinfo=UTC),
        bootstrap_days=2,
    )

    assert windows[1] == ("20260820", "20260821")  # 전일 창을 다시 훑어 결손을 복구
    assert [row["receipt_no"] for row in second["rows"]] == ["20260820000001"]
    assert second["dart_poll_date"] == "2026-08-21"
    assert second["dart_seen_market_receipts"] == ["20260820000001"]


def test_truncated_dart_poll_does_not_narrow_tomorrow_window(tmp_path) -> None:
    def partial(_url: str, _params: dict[str, str]) -> dict:
        return _page([_dart_row("20260821000005")], page_no=1, total_page=3)

    record = refresh_watchlist_disclosures(
        watchlist_rows=[{"symbol": "005930", "name": "삼성전자", "market": "KR", "active": True}],
        output_path=tmp_path / "feed.json",
        document_cache_dir=tmp_path / "cache",
        dart_api_key="x" * 40,
        dart_get_json=partial,
        now=datetime(2026, 8, 21, 1, 0, tzinfo=UTC),
        max_pages=1,
    )

    assert record["source_status"]["opendart"]["status"] == "PARTIAL"
    assert record["dart_poll_date"] == ""
    assert record["dart_seen_market_receipts"] == []


def test_undated_row_is_isolated_instead_of_killing_the_refresh(tmp_path) -> None:
    """보존 시각을 못 읽는 행 1건이 refresh 전체를 죽이면 그날 공시가 통째로 사라진다."""
    output = tmp_path / "feed.json"
    write_json(output, {
        "schema_version": WATCHLIST_DISCLOSURE_SCHEMA,
        "status": "LIVE",
        "dart_poll_date": "2026-08-20",
        "rows": [
            {
                "event_id": "DART:20260821000001", "source": "OpenDART", "market": "KR",
                "symbol": "005930", "receipt_no": "20260821000001", "title": "손상 행",
                "filed_date": None, "accepted_at": None, "first_seen_at_utc": None,
            },
            {
                "event_id": "DART:20260821000002", "source": "OpenDART", "market": "KR",
                "symbol": "005930", "receipt_no": "20260821000002", "title": "정상 행",
                "filed_date": "2026-08-21",
                "first_seen_at_utc": "2026-08-21T00:00:00+00:00",
            },
        ],
    })

    record = refresh_watchlist_disclosures(
        watchlist_rows=[{"symbol": "005930", "name": "삼성전자", "market": "KR", "active": True}],
        output_path=output,
        document_cache_dir=tmp_path / "cache",
        now=datetime(2026, 8, 21, 13, 0, tzinfo=UTC),
    )

    assert {row["event_id"] for row in record["rows"]} == {
        "DART:20260821000001", "DART:20260821000002",
    }
    damaged = next(row for row in record["rows"] if row["receipt_no"] == "20260821000001")
    assert damaged["retention_status"] == "UNDATED"
    assert "판독 불가" in damaged["data_issue"]
    assert record["undated_rows"] == 1
    assert "FEED:1_rows_undated" in record["errors"]
    assert record["status"] == "PARTIAL"


def test_sec_form_families_are_not_confused_by_a_leading_digit(tmp_path) -> None:
    def sec_fetch(_symbol: str, _cutoff: str):
        return [
            {
                "accession_number": f"0000000000-26-00000{index}",
                "filed_date": "2026-08-21",
                "form": form,
                "archive_url": "https://www.sec.gov/Archives/example.htm",
            }
            for index, form in enumerate(("4", "4/A", "40-F", "424B3"), start=1)
        ]

    record = refresh_watchlist_disclosures(
        watchlist_rows=[{"symbol": "SHOP", "name": "Shopify", "market": "US", "active": True}],
        output_path=tmp_path / "feed.json",
        document_cache_dir=tmp_path / "cache",
        sec_fetch_filings=sec_fetch,
        now=datetime(2026, 8, 21, 13, 0, tzinfo=UTC),
    )

    labels = {row["form_type"]: row["form_label"] for row in record["rows"]}
    assert labels["4"] == "내부자 거래"
    assert labels["4/A"] == "내부자 거래"
    assert labels["40-F"] == "기타 공시"  # 외국기업 연차보고를 내부자 거래로 읽지 않는다
    assert labels["424B3"] == "자본조달"


def test_surface_projection_attaches_only_matching_cached_llm_digest(tmp_path) -> None:
    receipt = "20260821000001"
    html = "<html><body><p>계약금액 1,000억원의 공급계약입니다.</p></body></html>"
    fingerprint = document_fingerprint(html)
    cache = tmp_path / "dart_analysis_cache"
    store_raw_filing_document(cache, receipt, html)
    produce_filing_digest(
        receipt_no=receipt,
        document_html=html,
        title="단일판매ㆍ공급계약체결",
        document_cache_dir=cache,
        chat_fn=lambda _model, _messages, _schema: {
            "prompt_eval_count": 100,
            "message": {"content": json.dumps({
                "summary": "계약금액 1,000억원의 공급계약 공시입니다.",
                "keywords": ["공급계약", "1,000억원"],
                "cited_finding_ids": [],
            }, ensure_ascii=False)},
        },
        now="2026-08-21T13:00:00+00:00",
    )
    write_json(watchlist_disclosures_path(tmp_path), {
        "schema_version": WATCHLIST_DISCLOSURE_SCHEMA,
        "status": "LIVE",
        "fetched_at_utc": "2026-08-21T13:00:00+00:00",
        "recent_24h_count": 1,
        "new_in_this_poll": 1,
        "watchlist_coverage": {"kr_active": 1, "us_active": 0, "total_active": 1},
        "source_status": {"opendart": {"status": "LIVE"}},
        "dart_seen_market_receipts": ["secret-internal-cursor"],
        "rows": [{
            "event_id": f"DART:{receipt}", "source": "OpenDART", "market": "KR",
            "symbol": "005930", "name": "삼성전자", "receipt_no": receipt,
            "title": "단일판매ㆍ공급계약체결", "filed_date": "2026-08-21",
            "document_status": "PARSED", "source_doc_fingerprint": fingerprint,
            "findings": [], "first_seen_at_utc": "2026-08-21T13:00:00+00:00",
        }],
    })

    projected = _read_watchlist_disclosures(tmp_path)

    assert projected["status"] == "LIVE"
    assert projected["rows"][0]["llm_status"] == "PRODUCED"
    assert projected["rows"][0]["llm_digest"]["summary"].startswith("계약금액")
    assert "dart_seen_market_receipts" not in projected
