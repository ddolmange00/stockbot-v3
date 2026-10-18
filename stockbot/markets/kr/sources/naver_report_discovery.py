"""Naver Search API discovery for official KR research-report PDFs.

Naver is only the index.  A result becomes ingestible only when its HTTPS URL belongs to an
explicit official-domain allowlist and the downloaded body is a bounded PDF.  Naver Finance pages,
blogs, news articles, and HTML search results are never scraped or treated as reports.

Nothing of the Naver answer outlives the call (NAVER API terms 2.3/2.4, K1 in
``docs/research/2026-10-18-source-terms-addendum.md``: search data and anything derived from it
may be cached at most 21 days, never fed to AI).  A result's title is read only in memory to judge
relevance; a candidate carries the publisher's own PDF URL and its host — what the caller keeps is
the publisher's PDF, that URL and when it was received.  No search title, summary or link list is
returned, stored or logged.
"""
from __future__ import annotations

import html
import re
import shutil
import subprocess
import tempfile
from collections.abc import Callable, Iterable
from dataclasses import dataclass
from pathlib import Path, PurePosixPath
from typing import Any
from urllib.parse import unquote, urlsplit

import httpx

_SEARCH_BASE = "https://openapi.naver.com/v1/search"
MAX_PDF_BYTES = 20 * 1024 * 1024

# Official research publishers only.  Subdomains are accepted by ``official_host``.  This list is
# deliberately conservative; an unknown domain may still appear in search but is not downloaded.
OFFICIAL_REPORT_HOSTS = frozenset({
    "kirs.or.kr",
    "kbsec.com",
    "samsungpop.com",
    "kiwoom.com",
    "myasset.com",
    "miraeasset.com",
    "nhqv.com",
    "shinhansec.com",
    "daishin.com",
    "hanaw.com",
    "ibks.com",
    "imfnsec.com",
    "bnkfn.co.kr",
})

SearchFetchFn = Callable[[str, dict[str, Any], dict[str, str]], dict[str, Any]]
DownloadFetchFn = Callable[[str, int], tuple[str, dict[str, str], bytes]]


class NaverReportDiscoveryError(RuntimeError):
    ...


@dataclass(frozen=True)
class ReportPdfCandidate:
    """One publisher PDF a search pointed at: the publisher's own HTTPS URL and host (no search
    title — module doc)."""

    url: str
    host: str
    search_kind: str


def _download_with_system_curl(url: str, max_bytes: int) -> tuple[str, dict[str, str], bytes]:
    """TLS-verified fallback using the OS curl trust backend (not ``-k``/``--insecure``)."""
    executable = shutil.which("curl.exe") or shutil.which("curl")
    if executable is None:
        raise NaverReportDiscoveryError("system curl is unavailable for TLS trust fallback")
    with tempfile.TemporaryDirectory(prefix="stockbot-report-") as temp:
        target = Path(temp) / "report.pdf"
        completed = subprocess.run(
            [
                executable, "--fail", "--silent", "--show-error", "--location",
                "--proto", "=https", "--proto-redir", "=https", "--max-redirs", "5",
                "--connect-timeout", "10", "--max-time", "30",
                "--max-filesize", str(max_bytes), "--output", str(target),
                "--write-out", "%{url_effective}\n%{content_type}", url,
            ],
            capture_output=True,
            text=True,
            timeout=35,
            check=False,
        )
        if completed.returncode != 0 or not target.is_file():
            raise NaverReportDiscoveryError("system curl could not verify/download report PDF")
        if target.stat().st_size > max_bytes:
            raise NaverReportDiscoveryError("report PDF exceeds size limit")
        lines = completed.stdout.splitlines()
        final_url = lines[0].strip() if lines else url
        content_type = lines[1].strip() if len(lines) > 1 else ""
        return final_url, {"content-type": content_type}, target.read_bytes()


def official_host(host: str, allowed_hosts: Iterable[str] = OFFICIAL_REPORT_HOSTS) -> bool:
    normalized = host.strip().lower().rstrip(".")
    return any(normalized == item or normalized.endswith(f".{item}") for item in allowed_hosts)


def _candidate(
    item: object, kind: str, allowed_hosts: Iterable[str], *, symbol: str, company_name: str,
) -> ReportPdfCandidate | None:
    """An allowlisted direct-PDF result that names the company (in its title or URL), else
    ``None``. The title is read here and dropped (module doc)."""
    if not isinstance(item, dict):
        return None
    url = item.get("link")
    if not isinstance(url, str):
        return None
    parsed = urlsplit(html.unescape(url).strip())
    if parsed.scheme != "https" or not parsed.hostname or not official_host(
        parsed.hostname, allowed_hosts
    ):
        return None
    if PurePosixPath(parsed.path).suffix.lower() != ".pdf":
        return None
    raw_title = item.get("title") if isinstance(item.get("title"), str) else ""
    title = re.sub(r"<[^>]+>", "", html.unescape(raw_title)).strip()
    if not _relevant(title, parsed.geturl(), symbol, company_name):
        return None
    return ReportPdfCandidate(url=parsed.geturl(), host=parsed.hostname, search_kind=kind)


def _relevant(title: str, url: str, symbol: str, company_name: str) -> bool:
    haystack = re.sub(r"\s+", "", f"{title} {unquote(url)}").casefold()
    normalized_name = re.sub(r"\s+", "", company_name).casefold()
    return symbol in haystack or (bool(normalized_name) and normalized_name in haystack)


def discover_report_pdfs(
    symbol: str,
    company_name: str,
    *,
    client_id: str,
    client_secret: str,
    display: int = 30,
    allowed_hosts: Iterable[str] = OFFICIAL_REPORT_HOSTS,
    fetch_fn: SearchFetchFn | None = None,
) -> tuple[ReportPdfCandidate, ...]:
    """Search Naver web documents and return allowlisted direct-PDF candidates."""
    queries = (
        f'"{company_name}" 한국IR협의회 기업분석 PDF',
        f'"{company_name}" {symbol} 증권사 리포트 PDF',
    )
    headers = {
        "X-Naver-Client-Id": client_id,
        "X-Naver-Client-Secret": client_secret,
    }
    found: dict[str, ReportPdfCandidate] = {}
    successful_searches = 0
    last_error: Exception | None = None
    for query in queries:
        # ``doc`` is documented but returned SE05/404 for the configured application in the live
        # probe (2026-08-18).  Web-document search found the same direct KIR PDFs, so avoid two
        # guaranteed error calls per analysis.
        for kind in ("webkr",):
            url = f"{_SEARCH_BASE}/{kind}.json"
            params: dict[str, Any] = {
                "query": query, "display": min(max(display, 1), 100), "start": 1,
            }
            try:
                if fetch_fn is None:
                    response = httpx.get(url, params=params, headers=headers, timeout=10.0)
                    response.raise_for_status()
                    raw = response.json()
                else:
                    raw = fetch_fn(url, params, headers)
            except Exception as exc:
                last_error = exc
                continue
            items = raw.get("items") if isinstance(raw, dict) else None
            if not isinstance(items, list):
                last_error = NaverReportDiscoveryError(f"Naver {kind} items must be an array")
                continue
            successful_searches += 1
            for item in items:
                candidate = _candidate(
                    item, kind, allowed_hosts, symbol=symbol, company_name=company_name,
                )
                if candidate is not None:
                    found.setdefault(candidate.url, candidate)
    if successful_searches == 0:
        raise NaverReportDiscoveryError(
            f"all Naver report searches failed: {type(last_error).__name__}"
        ) from last_error
    return tuple(found.values())


def download_report_pdf(
    candidate: ReportPdfCandidate,
    *,
    allowed_hosts: Iterable[str] = OFFICIAL_REPORT_HOSTS,
    max_bytes: int = MAX_PDF_BYTES,
    fetch_fn: DownloadFetchFn | None = None,
) -> bytes:
    """Download one candidate with redirect-domain, size, and PDF-magic validation."""
    if fetch_fn is not None:
        final_url, headers, body = fetch_fn(candidate.url, max_bytes)
    else:
        try:
            with (
                httpx.Client(follow_redirects=True, timeout=20.0) as client,
                client.stream("GET", candidate.url) as response,
            ):
                response.raise_for_status()
                final_url = str(response.url)
                headers = dict(response.headers)
                chunks: list[bytes] = []
                total = 0
                for chunk in response.iter_bytes():
                    total += len(chunk)
                    if total > max_bytes:
                        raise NaverReportDiscoveryError("report PDF exceeds size limit")
                    chunks.append(chunk)
                body = b"".join(chunks)
        except NaverReportDiscoveryError:
            raise
        except Exception as exc:
            # Some official KR sites serve an incomplete intermediate chain that Windows Schannel
            # can validate via the OS store/AIA while Python's bundled CA path cannot.  Keep TLS
            # verification on and retry only that certificate-chain case through system curl.
            if "certificate verify failed" in str(exc).lower():
                final_url, headers, body = _download_with_system_curl(candidate.url, max_bytes)
            else:
                raise NaverReportDiscoveryError(
                    f"report PDF download failed: {type(exc).__name__}"
                ) from exc
    parsed = urlsplit(final_url)
    if parsed.scheme != "https" or not parsed.hostname or not official_host(
        parsed.hostname, allowed_hosts
    ):
        raise NaverReportDiscoveryError("report redirect left the official-domain allowlist")
    if len(body) > max_bytes:
        raise NaverReportDiscoveryError("report PDF exceeds size limit")
    if not body.startswith(b"%PDF-"):
        raise NaverReportDiscoveryError("downloaded report is not a PDF")
    content_type = str(headers.get("content-type") or headers.get("Content-Type") or "").lower()
    if content_type and "pdf" not in content_type and "octet-stream" not in content_type:
        raise NaverReportDiscoveryError("report response content-type is not PDF")
    return body


__all__ = [
    "MAX_PDF_BYTES", "OFFICIAL_REPORT_HOSTS", "NaverReportDiscoveryError",
    "ReportPdfCandidate", "discover_report_pdfs", "download_report_pdf", "official_host",
]
