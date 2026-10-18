import pytest

from stockbot.analysis.broker_report_intake import ReportIntakeOutcome
from stockbot.analysis.discover_broker_reports import discover_and_intake_naver_reports
from stockbot.markets.kr.sources.naver_report_discovery import (
    NaverReportDiscoveryError,
    ReportPdfCandidate,
    discover_report_pdfs,
    download_report_pdf,
)


def test_discovery_accepts_only_allowlisted_https_direct_pdfs() -> None:
    def fetch(_url, _params, _headers):
        return {"items": [
            {"title": "<b>삼성전자</b> 공식 리포트", "link": "https://research.kirs.or.kr/a.pdf"},
            {"title": "블로그", "link": "https://blog.naver.com/a.pdf"},
            {"title": "HTML", "link": "https://www.kirs.or.kr/report/view?id=1"},
            {"title": "HTTP", "link": "http://www.kirs.or.kr/a.pdf"},
        ]}

    rows = discover_report_pdfs(
        "005930", "삼성전자", client_id="id", client_secret="secret", fetch_fn=fetch,
    )
    assert len(rows) == 1
    assert rows[0].host == "research.kirs.or.kr"
    assert rows[0].url == "https://research.kirs.or.kr/a.pdf"
    # K1: the search title is read for relevance only - a candidate carries no Naver text.
    assert not hasattr(rows[0], "title")


def test_download_rejects_redirect_outside_allowlist_and_non_pdf() -> None:
    candidate = ReportPdfCandidate(
        url="https://www.kirs.or.kr/x.pdf", host="www.kirs.or.kr", search_kind="webkr",
    )
    with pytest.raises(NaverReportDiscoveryError, match="allowlist"):
        download_report_pdf(
            candidate,
            fetch_fn=lambda _url, _limit: (
                "https://evil.example/x.pdf", {"content-type": "application/pdf"}, b"%PDF-x",
            ),
        )
    with pytest.raises(NaverReportDiscoveryError, match="not a PDF"):
        download_report_pdf(
            candidate,
            fetch_fn=lambda _url, _limit: (
                candidate.url, {"content-type": "text/html"}, b"<html>",
            ),
        )


def test_discovered_pdf_is_handed_to_existing_intake_with_provenance(tmp_path) -> None:
    seen = {}

    def search(_url, _params, _headers):
        return {"items": [{
            "title": "삼성전자 리포트",
            "link": "https://www.kirs.or.kr/005930.pdf",
        }]}

    def intake(path, **kwargs):
        seen.update(kwargs)
        assert path.read_bytes().startswith(b"%PDF-")
        return ReportIntakeOutcome("REGISTERED", path.name, None, None)

    outcomes = discover_and_intake_naver_reports(
        "005930", "삼성전자", client_id="id", client_secret="secret",
        inbox_dir=tmp_path / "inbox", observe_dir=tmp_path / "observe",
        master_names={"005930": "삼성전자"}, search_fetch_fn=search,
        download_fetch_fn=lambda url, _limit: (
            url, {"content-type": "application/pdf"}, b"%PDF-test",
        ),
        intake_fn=intake,
    )
    assert [item.status for item in outcomes] == ["REGISTERED"]
    # K1: the inbox file is named from the publisher's URL, never from the search title.
    assert "리포트" not in outcomes[0].source_file
    assert outcomes[0].source_file.startswith("005930_www.kirs.or.kr_005930_")
    assert seen["source_url"] == "https://www.kirs.or.kr/005930.pdf"
    assert seen["discovery_source"] == "NAVER_SEARCH_WEBKR"
    assert seen["llm_enabled"] is False
