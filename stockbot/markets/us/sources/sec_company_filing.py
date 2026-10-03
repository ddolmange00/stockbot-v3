"""SEC filing metadata disclosures and bounded 10-K Item 1 source excerpts."""
from __future__ import annotations

import hashlib
import re
from collections.abc import Callable
from html.parser import HTMLParser

from stockbot.analysis.filing_intelligence import (
    build_filing_findings,
    filing_analysis_lenses,
    filing_finding_risk_rank,
    findings_summary,
)
from stockbot.markets.us.sources.sec_8k_items import item_spec, normalize_8k_item
from stockbot.markets.us.sources.sec_edgar_client import fetch_sec_document
from stockbot.markets.us.sources.sec_filing_index import exhibit_urls, filing_index_url
from stockbot.markets.us.sources.sec_submissions import SecFiling, SecSubmissionsClient
from stockbot.shared.contracts.company_analysis import AnalysisFact, DisclosureFact, FilingFinding
from stockbot.shared.utils.concurrent_fetch import prefetch_in_order
from stockbot.shared.utils.keyed_once import KeyedOnce

FetchFn = Callable[[str], object]
_DISCLOSURE_FORMS = frozenset({
    "8-K", "8-K/A", "10-Q", "10-Q/A", "10-K", "10-K/A",
    "20-F", "20-F/A", "6-K", "6-K/A", "DEF 14A",
})
_FORM_LABELS = {
    "10-Q": "분기보고서", "10-Q/A": "분기보고서 정정",
    "10-K": "연차보고서", "10-K/A": "연차보고서 정정",
    "20-F": "외국기업 연차보고서", "20-F/A": "외국기업 연차보고서 정정",
    "6-K": "외국기업 수시보고", "6-K/A": "외국기업 수시보고 정정",
    "DEF 14A": "확정 위임장 권유서",
}


class _TextExtractor(HTMLParser):
    _BREAK_TAGS = frozenset({
        "address", "article", "br", "div", "h1", "h2", "h3", "h4", "h5", "h6",
        "li", "p", "section", "table", "td", "th", "tr",
    })

    def __init__(self) -> None:
        super().__init__(convert_charrefs=True)
        self.parts: list[str] = []
        self._hidden = 0

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        del attrs
        if tag in {"script", "style"}:
            self._hidden += 1
        elif tag in self._BREAK_TAGS:
            self.parts.append("\n")

    def handle_endtag(self, tag: str) -> None:
        if tag in {"script", "style"} and self._hidden:
            self._hidden -= 1
        elif tag in self._BREAK_TAGS:
            self.parts.append("\n")

    def handle_data(self, data: str) -> None:
        if not self._hidden:
            self.parts.append(data)


def _plain_text(html: str) -> str:
    parser = _TextExtractor()
    parser.feed(str(html or ""))
    # Preserve structural line boundaries.  Item headings, paragraph negations and table rows are
    # evidence locators downstream; flattening the whole filing into one line made unrelated cells
    # and attachments look like one sentence.
    text = "".join(parser.parts)
    lines = [re.sub(r"[ \t\f\v]+", " ", line).strip() for line in text.splitlines()]
    return "\n".join(line for line in lines if line)


def extract_item1_business(html: str) -> str | None:
    """Return the substantive 10-K Item 1 section, rejecting the short TOC occurrence."""
    text = _plain_text(html)
    starts = tuple(re.finditer(r"\bItem\s+1\.\s*Business\b", text, flags=re.I))
    candidates: list[str] = []
    for start in starts:
        end = re.search(r"\bItem\s+1A\.\s*Risk\s+Factors\b", text[start.end():], re.I)
        if end is None:
            continue
        section = text[start.end():start.end() + end.start()].strip(" .:-")
        if len(section) >= 100:
            candidates.append(section)
    return max(candidates, key=len) if candidates else None


def extract_8k_item_sections(document: str) -> dict[str, str]:
    """Extract the longest substantive occurrence of each 8-K Item heading.

    8-K documents often repeat the full item list in a table of contents.  Choosing the
    longest bounded span for each code rejects those short TOC occurrences without
    pretending that an attachment lacking an Item heading belongs to a specific item.
    """
    raw = str(document or "")
    if "<" in raw:
        text = _plain_text(raw)
    else:
        lines = [re.sub(r"[ \t\f\v]+", " ", line).strip() for line in raw.splitlines()]
        text = "\n".join(line for line in lines if line)
    # fetch_disclosures appends exhibits behind an explicit marker.  They are scanned by the
    # whole-document extractor below, but must not inherit the last primary-document Item code.
    primary_text = re.split(r"(?im)^\[EXHIBIT\s+[^\]]+\]\s*$", text, maxsplit=1)[0]
    headings = tuple(re.finditer(r"\bItem\s+(\d+\.\d{1,2})\b", primary_text, flags=re.I))
    candidates: dict[str, list[str]] = {}
    for index, heading in enumerate(headings):
        code = normalize_8k_item(heading.group(1))
        if code is None:
            continue
        end = headings[index + 1].start() if index + 1 < len(headings) else len(primary_text)
        raw_section = primary_text[heading.end():end].lstrip(" .:-")
        # The remainder of an Item heading (for example "Entry into a Material Definitive
        # Agreement") is a label, not body evidence.  Drop only a short first line when a
        # separate body line exists; one-line filings keep their text intact.
        heading_title, separator, body = raw_section.partition("\n")
        if separator and len(heading_title.strip()) <= 240:
            raw_section = body
        section = raw_section.strip(" .:-")
        if len(section) >= 40:
            candidates.setdefault(code, []).append(section)
    return {
        code: max(sections, key=len)
        for code, sections in candidates.items()
        if sections
    }


def _risk_level(items: tuple[str, ...]) -> str:
    rank = {"INFO": 1, "CAUTION": 2, "RISK": 3, "CRITICAL": 4}
    levels = [
        spec.risk_level if (spec := item_spec(item)) is not None else "CAUTION"
        for item in items
    ]
    return max(levels, key=rank.get) if levels else "INFO"


def _filing_title(filing: SecFiling) -> str:
    if filing.form.startswith("8-K") and filing.items:
        details = " · ".join(
            f"{item} {(spec.label if (spec := item_spec(item)) else '미등록 SEC Item')}"
            for item in filing.items
        )
        return f"{filing.form} · {details}"
    return f"{filing.form} · {_FORM_LABELS.get(filing.form, 'SEC 제출문서')}"


def _metadata_findings(filing: SecFiling) -> tuple[FilingFinding, ...]:
    if not filing.form.startswith("8-K"):
        return ()
    findings: list[FilingFinding] = []
    importance = {"CRITICAL": "CRITICAL", "RISK": "HIGH", "CAUTION": "MEDIUM", "INFO": "INFO"}
    for code in filing.items:
        spec = item_spec(code)
        risk = spec.risk_level if spec is not None else "CAUTION"
        label = spec.label if spec is not None else "현재 32개 레지스트리에 없는 Item"
        digest = hashlib.sha256(
            f"{filing.accession_number}|METADATA|{code}|{label}".encode()
        ).hexdigest()[:10]
        findings.append(FilingFinding(
            finding_id=f"F-{filing.accession_number[-6:]}-{digest}",
            category="sec_8k_item" if spec is not None else "sec_8k_unknown_item",
            importance=importance[risk],
            text=(
                f"SEC submissions metadata에 8-K Item {code} ({label})가 기재됨. "
                "이 근거는 Item 존재만 증명하며 본문 내용·금액·방향은 증명하지 않음."
            ),
            filing_item=code,
            evidence_basis="METADATA",
            confirmation_status="REFERENCE",
            impact_direction="UNKNOWN",
            extraction_revision="sec_item_metadata.v1",
        ))
    return tuple(findings)


def _deduplicate_findings(findings: list[FilingFinding]) -> list[FilingFinding]:
    """Remove semantic duplicates while retaining the strongest source attribution.

    An 8-K primary document is intentionally read twice: once inside the registered Item
    boundary and once as a whole document so unheaded exhibits remain discoverable.  The
    second pass must not create a second evidence vote for the same category and sentence.
    """
    rank = {"METADATA": 0, "BODY": 1, "STRUCTURED": 2}
    selected: dict[tuple[str, str], FilingFinding] = {}
    order: list[tuple[str, str]] = []
    for finding in findings:
        normalized = re.sub(r"\W+", "", finding.text.casefold())
        key = (finding.category, normalized)
        current = selected.get(key)
        if current is None:
            selected[key] = finding
            order.append(key)
            continue
        candidate_priority = (
            rank.get(finding.evidence_basis, -1),
            finding.filing_item is not None,
            finding.source_locator is not None,
        )
        current_priority = (
            rank.get(current.evidence_basis, -1),
            current.filing_item is not None,
            current.source_locator is not None,
        )
        if candidate_priority > current_priority:
            selected[key] = finding
    return [selected[key] for key in order]


def build_sec_disclosures(
    filings: tuple[SecFiling, ...],
    *,
    documents: dict[str, str] | None = None,
    document_statuses: dict[str, str] | None = None,
    sector: str | None = None,
    industry: str | None = None,
    market_cap_usd: float | None = None,
) -> tuple[DisclosureFact, ...]:
    docs = documents or {}
    statuses = document_statuses or {}
    lenses = filing_analysis_lenses(
        sector, industry, market_cap_usd=market_cap_usd,
    )
    rows: list[DisclosureFact] = []
    for filing in filings:
        if filing.form not in _DISCLOSURE_FORMS:
            continue
        document = docs.get(filing.accession_number)
        findings: list[FilingFinding] = []
        if document:
            sections = extract_8k_item_sections(document) if filing.form.startswith("8-K") else {}
            for code in filing.items:
                section = sections.get(code)
                if section:
                    findings.extend(build_filing_findings(
                        section,
                        receipt_no=filing.accession_number,
                        sector=sector,
                        industry=industry,
                        market_cap_usd=market_cap_usd,
                        limit=5,
                        filing_item=code,
                        evidence_basis="BODY",
                    ))
            # Attachments and older forms may have no Item heading. Preserve their extractive
            # findings, but do not falsely attribute them to one item.
            findings.extend(build_filing_findings(
                document,
                receipt_no=filing.accession_number,
                sector=sector,
                industry=industry,
                market_cap_usd=market_cap_usd,
                limit=8,
                evidence_basis="BODY",
            ))
            findings = [
                finding for finding in findings
                if not (
                    finding.filing_item is None
                    and re.match(r"^Item\s+\d+\.\d{1,2}\b", finding.text, re.I)
                )
            ]
        findings.extend(_metadata_findings(filing))
        findings = _deduplicate_findings(findings)
        findings.sort(
            key=lambda finding: (
                {"CRITICAL": 4, "HIGH": 3, "MEDIUM": 2, "INFO": 1}[finding.importance],
                finding.evidence_basis == "BODY",
                finding.finding_id,
            ),
            reverse=True,
        )
        risk = _risk_level(filing.items)
        rank = {"INFO": 1, "CAUTION": 2, "RISK": 3, "CRITICAL": 4}
        body_rank = max((filing_finding_risk_rank(item) for item in findings), default=0)
        if body_rank > rank[risk]:
            risk = next(level for level, value in rank.items() if value == body_rank)
        item_lenses = tuple(
            lens
            for code in filing.items
            if (spec := item_spec(code)) is not None
            for lens in spec.lenses
        )
        row_lenses = tuple(dict.fromkeys((*lenses, *item_lenses)))
        deterministic_block_reasons = tuple(
            f"SEC_8K_ITEM_{code}"
            for code in filing.items
            if (spec := item_spec(code)) is not None and spec.deterministic_block
        )
        document_digest = hashlib.sha256((document or "").encode()).hexdigest()[:16]
        rows.append(DisclosureFact(
            receipt_no=filing.accession_number,
            title=_filing_title(filing),
            filed_at=filing.accepted_at,
            risk_level=risk,
            source_revision=(
                f"sec:filing:{filing.accession_number}:{document_digest}"
                if document else f"sec:filing:{filing.accession_number}"
            ),
            form_type=filing.form,
            filing_items=filing.items,
            source_url=filing.archive_url,
            summary_line=findings_summary(tuple(findings)),
            document_status=statuses.get(
                filing.accession_number, "PARSED" if document else "METADATA_ONLY"
            ),
            analysis_lenses=row_lenses,
            findings=tuple(findings),
            deterministic_block_reasons=deterministic_block_reasons,
        ))
    return tuple(rows)


def _bounded_excerpts(section: str, *, limit: int, chars: int) -> tuple[str, ...]:
    sentences = tuple(
        sentence.strip() for sentence in re.split(r"(?<=[.!?])\s+", section)
        if sentence.strip()
    )
    excerpts: list[str] = []
    current = ""
    for sentence in sentences:
        if len(sentence) > chars:
            sentence = sentence[:chars - 1].rstrip() + "…"
        candidate = f"{current} {sentence}".strip()
        if current and len(candidate) > chars:
            excerpts.append(current)
            current = sentence
        else:
            current = candidate
    if current:
        excerpts.append(current)
    if len(excerpts) <= limit:
        return tuple(excerpts)
    if limit == 1:
        return (excerpts[0],)
    # Item 1 can be long. Keeping only its opening silently drops distribution,
    # competition, supply and human-capital facts, so sample the complete section span.
    indices = tuple(round(index * (len(excerpts) - 1) / (limit - 1)) for index in range(limit))
    return tuple(excerpts[index] for index in indices)


def build_sec_business_facts(
    filing: SecFiling,
    html: str,
    *,
    max_excerpts: int = 4,
    excerpt_chars: int = 900,
) -> tuple[AnalysisFact, ...]:
    section = extract_item1_business(html)
    if section is None or max_excerpts <= 0 or excerpt_chars < 120:
        return ()
    rows: list[AnalysisFact] = []
    for index, excerpt in enumerate(
        _bounded_excerpts(section, limit=max_excerpts, chars=excerpt_chars), start=1
    ):
        text = f"SEC 10-K Item 1 원문 발췌 {index}: {excerpt}"
        revision = "sec_business_" + hashlib.sha256(
            f"{filing.accession_number}|{index}|{excerpt}".encode()
        ).hexdigest()[:24]
        rows.append(AnalysisFact(
            text=text,
            source_revision=revision,
            accession_number=filing.accession_number,
            form_type=filing.form,
            filed_at=filing.accepted_at,
            source_url=filing.archive_url,
        ))
    return tuple(rows)


def _default_fetch(url: str) -> object:
    return fetch_sec_document(url).decode("utf-8", "replace")


class SecCompanyFilingClient:
    """Read recent filing metadata and the latest PIT-valid 10-K primary document."""

    def __init__(
        self,
        submissions_client: SecSubmissionsClient,
        *,
        fetch_fn: FetchFn | None = None,
    ) -> None:
        self._submissions = submissions_client
        self._fetch = fetch_fn or _default_fetch
        self._document_cache: KeyedOnce[str, object] = KeyedOnce()

    def _get(self, url: str) -> object:
        return self._document_cache.get(url, lambda: self._fetch(url))

    def fetch_disclosures(
        self,
        cik: int,
        *,
        pit_cutoff: str,
        limit: int = 20,
        sector: str | None = None,
        industry: str | None = None,
        market_cap_usd: float | None = None,
        max_document_fetches: int = 12,
        max_attachments_per_filing: int = 2,
    ) -> tuple[DisclosureFact, ...]:
        filings = self._submissions.fetch_filings(
            cik, pit_cutoff=pit_cutoff, forms=_DISCLOSURE_FORMS, limit=limit
        )
        budget = max(0, int(max_document_fetches))
        requested = filings[:budget]
        wants_attachments = max_attachments_per_filing > 0
        # The documents are independent: request each budgeted primary document and each event
        # filing's index page together, then the exhibits those index pages name, and read every
        # outcome in the loop below exactly as a sequential fetch would have met it (the SEC
        # throttle, not this, sets the request rate).
        first_urls = [filing.archive_url for filing in requested] + [
            self._index_url(filing) for filing in requested
            if wants_attachments and filing.form.startswith(("8-K", "6-K"))
        ]
        fetched = dict(zip(first_urls, prefetch_in_order(self._get, first_urls), strict=True))
        attachments: list[str] = []
        for filing in requested:
            index_url = self._index_url(filing)
            if index_url not in fetched:
                continue
            try:
                index = self._as_text(fetched[index_url]())
            except Exception:
                continue
            attachments.extend(
                url for url in self._exhibit_urls(
                    filing, index, limit=max_attachments_per_filing
                ) if url not in fetched
            )
        attachments = list(dict.fromkeys(attachments))
        fetched.update(zip(attachments, prefetch_in_order(self._get, attachments), strict=True))

        def get(url: str) -> object:
            outcome = fetched.get(url)
            return outcome() if outcome is not None else self._get(url)

        documents: dict[str, str] = {}
        statuses: dict[str, str] = {}
        for index_number, filing in enumerate(filings):
            if index_number >= budget:
                statuses[filing.accession_number] = "NOT_REQUESTED"
                continue
            try:
                primary = get(filing.archive_url)
                text = self._as_text(primary)
                if text is None:
                    statuses[filing.accession_number] = "FETCH_FAILED"
                    continue
                # Preserve primary HTML/XHTML until the shared structural extractor consumes it.
                # Pre-flattening here destroyed table row/heading locators even though the parser
                # below was capable of retaining them.
                parts = [text]
                if filing.form.startswith(("8-K", "6-K")) and max_attachments_per_filing > 0:
                    parts.extend(self._fetch_attachments(
                        filing, limit=max_attachments_per_filing, get=get,
                    ))
                combined = "\n".join(part for part in parts if part).strip()
                if combined:
                    documents[filing.accession_number] = combined
                    statuses[filing.accession_number] = "PARSED"
                else:
                    statuses[filing.accession_number] = "FETCH_FAILED"
            except Exception:
                statuses[filing.accession_number] = "FETCH_FAILED"
        return build_sec_disclosures(
            filings, documents=documents, document_statuses=statuses,
            sector=sector, industry=industry, market_cap_usd=market_cap_usd,
        )

    @staticmethod
    def _as_text(document: object) -> str | None:
        if isinstance(document, bytes):
            return document.decode("utf-8", "replace")
        return document if isinstance(document, str) else None

    @staticmethod
    def _index_url(filing: SecFiling) -> str:
        return filing_index_url(filing.archive_url, filing.accession_number)

    @staticmethod
    def _exhibit_urls(filing: SecFiling, index: str | None, *, limit: int) -> list[str]:
        """The filing's first ``limit`` EX-99 exhibits the index page declares
        (``sec_filing_index.exhibit_urls`` — the rule the disclosure semantics producer uses)."""
        return exhibit_urls(index, primary_url=filing.archive_url, limit=limit)

    def _fetch_attachments(
        self, filing: SecFiling, *, limit: int, get: Callable[[str], object] | None = None,
    ) -> list[str]:
        """Best-effort same-directory HTML/text exhibits for event filings."""
        fetch = get or self._get
        index = self._as_text(fetch(self._index_url(filing)))
        if not index:
            return []
        excerpts: list[str] = []
        for url in self._exhibit_urls(filing, index, limit=limit):
            try:
                attachment = self._as_text(fetch(url))
            except Exception:
                continue
            if attachment and attachment.strip():
                name = url.rsplit("/", 1)[-1]
                excerpts.append(
                    f"<h6>[EXHIBIT {name}]</h6>\n{attachment[:200_000]}"
                )
        return excerpts

    def fetch_business_facts(
        self, cik: int, *, pit_cutoff: str
    ) -> tuple[AnalysisFact, ...]:
        filings = self._submissions.fetch_filings(
            cik, pit_cutoff=pit_cutoff, forms={"10-K", "10-K/A"}, limit=1
        )
        if not filings:
            return ()
        filing = filings[0]
        document = self._get(filing.archive_url)
        if isinstance(document, bytes):
            document = document.decode("utf-8", "replace")
        if not isinstance(document, str):
            return ()
        return build_sec_business_facts(filing, document)


__all__ = [
    "SecCompanyFilingClient", "build_sec_business_facts", "build_sec_disclosures",
    "extract_8k_item_sections", "extract_item1_business",
]
