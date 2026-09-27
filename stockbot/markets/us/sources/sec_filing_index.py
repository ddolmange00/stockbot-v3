"""An EDGAR filing index page → the filing's exhibit documents, chosen by their declared type.

The one rule both readers of 8-K/6-K attachments use — the instrument analysis
(``sec_company_filing.SecCompanyFilingClient``) and the disclosure semantics producer
(``analysis.semantic.disclosures``).

The index page (``<filing folder>/<accession>-index.html``) lists the filing's files in its
``tableFile`` tables, one row per file: ``Seq | Description | Document (link) | Type | Size``.
``Type`` is what the filer declared to EDGAR. An exhibit is read when its type is **EX-99.x** —
Item 9.01 / 6-K "additional exhibits": the press release, the earnings release and slides, the
shareholder letter. Contracts (EX-10), instruments (EX-4), underwriting (EX-1), legal opinions
(EX-5), XBRL (EX-101) and graphics are not read.

The page's other links are not documents of the filing: it opens with the EDGAR site navigation
(``/index.htm``, ``/edgar/searchedgar/companysearch.html``, ``/cgi-bin/browse-edgar``…). The former
rule took "the first two links ending in .htm" and so always took those two — they are outside the
filing folder and answered 404, so no exhibit was ever read (found 2026-09-28 on every AMD 8-K).

Only files inside the filing folder, in table order, primary document excluded, ``.htm``/``.html``/
``.txt``; an inline-XBRL viewer link (``/ix?doc=/Archives/...``) is taken as the document it names.
"""
from __future__ import annotations

import html
import re
from urllib.parse import parse_qs, urlsplit

#: Declared exhibit types that are read (prefix match on the index page's ``Type`` column).
EXHIBIT_TYPE_PREFIXES: tuple[str, ...] = ("EX-99",)

_TABLE = re.compile(r"<table[^>]*class=[\"']?tableFile[\"']?[^>]*>(.*?)</table>", re.I | re.S)
_ROW = re.compile(r"<tr[^>]*>(.*?)</tr>", re.I | re.S)
_CELL = re.compile(r"<td[^>]*>(.*?)</td>", re.I | re.S)
_HREF = re.compile(r"href=[\"']([^\"']+)[\"']", re.I)
_TAG = re.compile(r"<[^>]+>")
_DOCUMENT_SUFFIXES = (".htm", ".html", ".txt")


def filing_index_url(primary_url: str, accession: str) -> str:
    """``<filing folder>/<accession>-index.html`` beside the primary document."""
    return f"{primary_url.rsplit('/', 1)[0]}/{accession}-index.html"


def _text(cell: str) -> str:
    return html.unescape(_TAG.sub("", cell)).strip()


def _document_path(href: str) -> str:
    parts = urlsplit(html.unescape(href))
    if parts.path == "/ix":
        return (parse_qs(parts.query).get("doc") or [""])[0]
    return parts.path


def exhibit_urls(
    index_html: str | None,
    *,
    primary_url: str,
    limit: int,
    type_prefixes: tuple[str, ...] = EXHIBIT_TYPE_PREFIXES,
) -> list[str]:
    """The first ``limit`` exhibits of the declared ``type_prefixes``, as absolute URLs."""
    if not index_html or limit <= 0:
        return []
    split = urlsplit(primary_url)
    folder = split.path.rsplit("/", 1)[0]
    primary_name = split.path.rsplit("/", 1)[-1]
    origin = f"{split.scheme}://{split.netloc}"
    urls: list[str] = []
    for table in _TABLE.findall(index_html):
        for row in _ROW.findall(table):
            cells = _CELL.findall(row)
            if len(cells) < 4:
                continue
            declared = _text(cells[3]).upper()
            if not declared.startswith(type_prefixes):
                continue
            href = _HREF.search(cells[2])
            if href is None:
                continue
            path = _document_path(href.group(1))
            if "/" not in path:
                path = f"{folder}/{path}"
            name = path.rsplit("/", 1)[-1]
            if (
                path.rsplit("/", 1)[0] != folder
                or name == primary_name
                or not name.lower().endswith(_DOCUMENT_SUFFIXES)
            ):
                continue
            url = f"{origin}{path}"
            if url not in urls:
                urls.append(url)
            if len(urls) >= limit:
                return urls
    return urls


__all__ = ["EXHIBIT_TYPE_PREFIXES", "exhibit_urls", "filing_index_url"]
