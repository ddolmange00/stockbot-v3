"""Discover official report PDFs through Naver and hand each file to broker_report_intake."""
from __future__ import annotations

import re
from collections.abc import Callable
from pathlib import Path

from stockbot.analysis.broker_report_intake import (
    ReportIntakeOutcome,
    process_report_file,
    save_inbox_upload,
)
from stockbot.markets.kr.sources.naver_report_discovery import (
    DownloadFetchFn,
    SearchFetchFn,
    discover_report_pdfs,
    download_report_pdf,
)


def _filename(symbol: str, host: str, title: str) -> str:
    safe_host = re.sub(r"[^0-9A-Za-z.-]", "_", host)[:50]
    safe_title = re.sub(r"[^0-9A-Za-z가-힣._ -]", "_", title).strip(" ._")[:70]
    return f"{symbol}_{safe_host}_{safe_title or 'broker_report'}.pdf"


def discover_and_intake_naver_reports(
    symbol: str,
    company_name: str,
    *,
    client_id: str,
    client_secret: str,
    inbox_dir: str | Path,
    observe_dir: str | Path,
    master_names: dict[str, str],
    limit: int = 2,
    search_fetch_fn: SearchFetchFn | None = None,
    download_fetch_fn: DownloadFetchFn | None = None,
    intake_fn: Callable[..., ReportIntakeOutcome] = process_report_file,
) -> tuple[ReportIntakeOutcome, ...]:
    """Bounded discovery → validated download → existing intake, preserving per-report identity."""
    candidates = discover_report_pdfs(
        symbol, company_name,
        client_id=client_id, client_secret=client_secret, fetch_fn=search_fetch_fn,
    )
    outcomes: list[ReportIntakeOutcome] = []
    for candidate in candidates[: max(0, limit)]:
        filename = _filename(symbol, candidate.host, candidate.title)
        try:
            body = download_report_pdf(candidate, fetch_fn=download_fetch_fn)
            source = save_inbox_upload(body, filename, inbox_dir=inbox_dir)
            outcomes.append(intake_fn(
                source,
                inbox_dir=inbox_dir,
                observe_dir=observe_dir,
                master_names=master_names,
                llm_enabled=False,
                source_url=candidate.url,
                discovery_source=f"NAVER_SEARCH_{candidate.search_kind.upper()}",
            ))
        except Exception as exc:
            outcomes.append(ReportIntakeOutcome(
                "FAILED", filename, None, f"공식 PDF 수집 실패: {type(exc).__name__}",
            ))
    return tuple(outcomes)


__all__ = ["discover_and_intake_naver_reports"]
