"""Discover official report PDFs through Naver and hand each file to broker_report_intake.

What stays after a discovery is the publisher's PDF, the publisher's own URL (``source_url``) and
when it was received (``registered_at``) — never the Naver answer (its titles, summaries, link
list; terms K1, see ``naver_report_discovery``). The inbox file name is built from the publisher's
URL, not from a search title.
"""
from __future__ import annotations

import hashlib
import re
from collections.abc import Callable
from pathlib import Path, PurePosixPath
from urllib.parse import unquote, urlsplit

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


def _filename(symbol: str, host: str, url: str) -> str:
    """``<symbol>_<publisher host>_<publisher file stem>_<url digest>.pdf`` — from the publisher's
    URL only (the digest keeps two reports with the same stem apart)."""
    safe_host = re.sub(r"[^0-9A-Za-z.-]", "_", host)[:50]
    stem = PurePosixPath(unquote(urlsplit(url).path)).stem
    safe_stem = re.sub(r"[^0-9A-Za-z가-힣._-]", "_", stem).strip(" ._")[:60]
    digest = hashlib.sha256(url.encode("utf-8")).hexdigest()[:10]
    return f"{symbol}_{safe_host}_{safe_stem or 'report'}_{digest}.pdf"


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
        filename = _filename(symbol, candidate.host, candidate.url)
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
