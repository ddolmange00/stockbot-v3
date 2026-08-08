"""SEC filing metadata disclosures and bounded 10-K Item 1 source excerpts."""
from __future__ import annotations

import hashlib
import re
from collections.abc import Callable
from html.parser import HTMLParser

from trade.shared.contracts.company_analysis import AnalysisFact, DisclosureFact

from us_trade.observe.providers.sec_edgar_client import fetch_sec_document
from us_trade.observe.providers.sec_submissions import SecFiling, SecSubmissionsClient

FetchFn = Callable[[str], object]
_DISCLOSURE_FORMS = frozenset({
    "8-K", "8-K/A", "10-Q", "10-Q/A", "10-K", "10-K/A",
    "20-F", "20-F/A", "6-K", "6-K/A", "DEF 14A",
})
_ITEM_LABELS = {
    "1.01": "중요계약 체결", "1.02": "중요계약 종료", "1.03": "파산·법정관리",
    "2.01": "자산 취득·처분", "2.02": "영업실적 및 재무상태",
    "2.03": "직접금융 의무", "2.04": "채무불이행·의무 촉발",
    "2.05": "구조조정 비용", "2.06": "중요 자산 손상",
    "3.01": "상장기준 미충족", "3.02": "미등록 주식 매각",
    "4.02": "기존 재무제표 신뢰 철회", "5.02": "이사·임원 변경",
    "5.03": "정관 변경", "5.07": "주주총회 표결", "7.01": "Regulation FD 공시",
    "8.01": "기타 중요사건", "9.01": "재무제표·첨부자료",
}
_FORM_LABELS = {
    "10-Q": "분기보고서", "10-Q/A": "분기보고서 정정",
    "10-K": "연차보고서", "10-K/A": "연차보고서 정정",
    "20-F": "외국기업 연차보고서", "20-F/A": "외국기업 연차보고서 정정",
    "6-K": "외국기업 수시보고", "6-K/A": "외국기업 수시보고 정정",
    "DEF 14A": "확정 위임장 권유서",
}
_CRITICAL_ITEMS = frozenset({"1.03"})
_RISK_ITEMS = frozenset({"2.04", "3.01", "4.02"})
_CAUTION_ITEMS = frozenset({
    "1.01", "1.02", "2.01", "2.03", "2.05", "2.06", "3.02", "5.02", "5.03",
})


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
    return re.sub(r"\s+", " ", " ".join(parser.parts)).strip()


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


def _risk_level(items: tuple[str, ...]) -> str:
    item_set = set(items)
    if item_set & _CRITICAL_ITEMS:
        return "CRITICAL"
    if item_set & _RISK_ITEMS:
        return "RISK"
    if item_set & _CAUTION_ITEMS:
        return "CAUTION"
    return "INFO"


def _filing_title(filing: SecFiling) -> str:
    if filing.form.startswith("8-K") and filing.items:
        details = " · ".join(
            f"{item} {_ITEM_LABELS.get(item, '미분류 항목')}" for item in filing.items
        )
        return f"{filing.form} · {details}"
    return f"{filing.form} · {_FORM_LABELS.get(filing.form, 'SEC 제출문서')}"


def build_sec_disclosures(
    filings: tuple[SecFiling, ...],
) -> tuple[DisclosureFact, ...]:
    return tuple(
        DisclosureFact(
            receipt_no=filing.accession_number,
            title=_filing_title(filing),
            filed_at=filing.accepted_at,
            risk_level=_risk_level(filing.items),
            source_revision=f"sec:filing:{filing.accession_number}",
            form_type=filing.form,
            filing_items=filing.items,
            source_url=filing.archive_url,
        )
        for filing in filings
        if filing.form in _DISCLOSURE_FORMS
    )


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

    def fetch_disclosures(
        self, cik: int, *, pit_cutoff: str, limit: int = 20
    ) -> tuple[DisclosureFact, ...]:
        filings = self._submissions.fetch_filings(
            cik, pit_cutoff=pit_cutoff, forms=_DISCLOSURE_FORMS, limit=limit
        )
        return build_sec_disclosures(filings)

    def fetch_business_facts(
        self, cik: int, *, pit_cutoff: str
    ) -> tuple[AnalysisFact, ...]:
        filings = self._submissions.fetch_filings(
            cik, pit_cutoff=pit_cutoff, forms={"10-K", "10-K/A"}, limit=1
        )
        if not filings:
            return ()
        filing = filings[0]
        document = self._fetch(filing.archive_url)
        if isinstance(document, bytes):
            document = document.decode("utf-8", "replace")
        if not isinstance(document, str):
            return ()
        return build_sec_business_facts(filing, document)


__all__ = [
    "SecCompanyFilingClient", "build_sec_business_facts", "build_sec_disclosures",
    "extract_item1_business",
]
