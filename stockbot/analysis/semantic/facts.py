"""Deterministic structured facts from an original document, each with its source span.

The evidence units are the shared structural extractor's (``filing_intelligence._evidence_units``
— headings, table rows kept whole as ``label | value | …``, prose split into sentences), so a
fact's ``locator`` is the same ``section:…|block:N`` address the filing findings use. Inside a
unit the fact carries the character ``span`` ``[start, end)`` of the matched text and a bounded
``quote`` around it — enough to find the words again in the cached source.

Kinds: ``AMOUNT`` (KRW/USD, with the multiplier applied from a suffix or the row label's unit) ·
``RATIO`` (percent) · ``DATE`` (ISO) · ``SHARES`` · ``PARTY`` (a labelled counterparty/allottee
cell) · ``NUMBER`` (a labelled number whose unit the row does not state — never guessed).

Nothing is inferred: a value appears only when the text states it. No LLM is involved.
"""
from __future__ import annotations

import hashlib
import re
from datetime import date
from typing import Any

from stockbot.analysis.filing_intelligence import (
    _evidence_units,  # 구조 보존 증거 단위 SSOT(표 행·섹션 locator) — 사본 금지
    _StructuralTextExtractor,  # 원문 구조 보존 추출 SSOT(filing_digest 와 같은 재사용)
)

_HTML_HINT = re.compile(r"<\s*(?:html|body|div|p|table|tr|td|h[1-6]|article)\b", re.IGNORECASE)


def structural_text(raw: str, limit: int) -> tuple[str, int]:
    """(excerpt, full length) of a document's text — HTML keeps headings and table rows.

    The full length travels so a truncated excerpt is recorded as truncated (the digest must
    not look like it read what it did not)."""
    text = str(raw or "")
    if _HTML_HINT.search(text):
        parser = _StructuralTextExtractor()
        parser.feed(text)
        parser.close()
        text = "\n".join(block for _section, block in parser.blocks if block)
    return text[:limit], len(text)

FACT_EXTRACTOR_REVISION = "semantic_facts.v1"
MAX_FACTS = 40
_QUOTE_MARGIN = 60
_QUOTE_MAX = 240
_LABEL_MAX = 80
_PARTY_MAX = 120

_NUM = r"(?:\d{1,3}(?:,\d{3})+|\d+)(?:\.\d+)?"
# "원" followed by a particle (원을·원의·원으로) is still an amount; 원칙·원인·원료·원자재 are words.
_KRW_RE = re.compile(
    rf"(?<![\d,.])([-△]?{_NUM})\s*(조|억|만|천)?\s*원(?!칙|인|료|자재|문|리|장|가)"
)
_USD_RE = re.compile(
    rf"(?:(?:US\s?)?\$\s?|\bUSD\s?)({_NUM})(?![\d,])(?:\s*(million|billion|thousand|mn|bn)\b)?",
    re.IGNORECASE,
)
_RATIO_RE = re.compile(r"(?<![\d,.])([-△]?\d+(?:\.\d+)?)\s*(%|퍼센트|percent\b)", re.IGNORECASE)
_KR_SHARES_RE = re.compile(rf"(?<![\d,.])({_NUM})\s*주(?![가-힣])")
_EN_SHARES_RE = re.compile(rf"(?<![\d,.])({_NUM})\s+shares\b", re.IGNORECASE)
_ISO_DATE_RE = re.compile(r"(?<!\d)((?:19|20)\d{2})\s*[-./년]\s*(\d{1,2})\s*[-./월]\s*(\d{1,2})\s*일?(?!\d)")
_MONTHS = {
    "january": 1, "february": 2, "march": 3, "april": 4, "may": 5, "june": 6, "july": 7,
    "august": 8, "september": 9, "october": 10, "november": 11, "december": 12,
}
_EN_DATE_RE = re.compile(
    r"\b(" + "|".join(_MONTHS) + r")\s+(\d{1,2}),\s*((?:19|20)\d{2})\b", re.IGNORECASE,
)
_PLAIN_NUMBER_RE = re.compile(rf"^\s*([-△]?{_NUM})\s*$")

_KR_SUFFIX = {"조": 1e12, "억": 1e8, "만": 1e4, "천": 1e3}
_USD_SUFFIX = {"thousand": 1e3, "million": 1e6, "mn": 1e6, "billion": 1e9, "bn": 1e9}
# A table row label's unit: "(원)", "(백만원)", "(단위 : 천원)", "(%)", "(주)", "(USD)".
_LABEL_UNITS: tuple[tuple[str, str, float], ...] = (
    ("백만원", "KRW", 1e6),
    ("천원", "KRW", 1e3),
    ("억원", "KRW", 1e8),
    ("원", "KRW", 1.0),
    ("%", "PERCENT", 1.0),
    ("주", "SHARES", 1.0),
    ("USD", "USD", 1.0),
    ("달러", "USD", 1.0),
)
# DART tables also write the unit colon full-width (U+FF1A).
_LABEL_UNIT_RE = re.compile(r"\(\s*(?:단위\s*[:：]?\s*)?([^()]{1,12})\s*\)")  # noqa: RUF001
_PARTY_LABELS: tuple[str, ...] = (
    "계약상대", "계약 상대", "상대방", "거래상대", "인수인", "발행대상", "배정대상", "양수인",
    "양도인", "합병상대", "대상회사", "최대주주", "counterparty", "purchaser", "buyer", "seller",
    "lender", "underwriter", "acquirer",
)


def _number(text: str) -> float | None:
    cleaned = text.replace(",", "").replace("△", "-").strip()
    try:
        return float(cleaned)
    except ValueError:
        return None


def _iso(year: str, month: str, day: str) -> str | None:
    try:
        return date(int(year), int(month), int(day)).isoformat()
    except ValueError:
        return None


def _label_unit(label: str) -> tuple[str, float] | None:
    for match in _LABEL_UNIT_RE.finditer(label):
        inner = match.group(1).strip()
        for token, unit, multiplier in _LABEL_UNITS:
            if inner == token or inner.endswith(token):
                return unit, multiplier
    return None


def _quote(text: str, start: int, end: int) -> str:
    lo = max(0, start - _QUOTE_MARGIN)
    hi = min(len(text), end + _QUOTE_MARGIN)
    quoted = text[lo:hi]
    if len(quoted) > _QUOTE_MAX:
        quoted = quoted[:_QUOTE_MAX]
    return ("…" if lo > 0 else "") + quoted + ("…" if hi < len(text) else "")


def _fact(
    *, doc_key: str, kind: str, label: str | None, matched: str, value: Any, unit: str | None,
    locator: str, text: str, start: int, end: int,
) -> dict[str, Any]:
    digest = hashlib.sha256(
        f"{doc_key}|{kind}|{label or ''}|{locator}|{start}|{matched}".encode()
    ).hexdigest()[:10]
    return {
        "fact_id": f"X-{digest}",
        "kind": kind,
        "label": label,
        "text": matched,
        "value": value,
        "unit": unit,
        "locator": locator,
        "span": [start, end],
        "quote": _quote(text, start, end),
    }


def _prose_facts(text: str, *, doc_key: str, locator: str, label: str | None,
                 offset: int = 0, segment: str | None = None) -> list[dict[str, Any]]:
    """Every regex fact in ``segment`` (default = the whole unit); spans are unit offsets."""
    body = text if segment is None else segment
    out: list[dict[str, Any]] = []
    taken: list[tuple[int, int]] = []

    def free(start: int, end: int) -> bool:
        return all(end <= s or start >= e for s, e in taken)

    def add(kind: str, match: re.Match[str], value: Any, unit: str | None) -> None:
        start, end = match.start() + offset, match.end() + offset
        if not free(start, end):
            return
        taken.append((start, end))
        out.append(_fact(
            doc_key=doc_key, kind=kind, label=label, matched=match.group(0).strip(),
            value=value, unit=unit, locator=locator, text=text, start=start, end=end,
        ))

    for match in _ISO_DATE_RE.finditer(body):
        iso = _iso(*match.groups())
        if iso is not None:
            add("DATE", match, iso, None)
    for match in _EN_DATE_RE.finditer(body):
        iso = _iso(match.group(3), str(_MONTHS[match.group(1).lower()]), match.group(2))
        if iso is not None:
            add("DATE", match, iso, None)
    for match in _KRW_RE.finditer(body):
        number = _number(match.group(1))
        if number is not None:
            add("AMOUNT", match, number * _KR_SUFFIX.get(match.group(2) or "", 1.0), "KRW")
    for match in _USD_RE.finditer(body):
        number = _number(match.group(1))
        if number is not None:
            suffix = (match.group(2) or "").lower()
            add("AMOUNT", match, number * _USD_SUFFIX.get(suffix, 1.0), "USD")
    for match in _RATIO_RE.finditer(body):
        number = _number(match.group(1))
        if number is not None:
            add("RATIO", match, number, "PERCENT")
    for pattern in (_KR_SHARES_RE, _EN_SHARES_RE):
        for match in pattern.finditer(body):
            number = _number(match.group(1))
            if number is not None:
                add("SHARES", match, int(number), "SHARES")
    return out


def _cell_facts(text: str, *, doc_key: str, locator: str) -> list[dict[str, Any]]:
    """A table row ``label | v1 | v2 …``: each value cell as a labelled fact."""
    cells = text.split(" | ")
    label = cells[0].strip()[:_LABEL_MAX] or None
    if label is None or len(cells) < 2:
        return []
    unit_hint = _label_unit(label)
    lowered_label = label.lower()
    is_party = any(token in lowered_label for token in _PARTY_LABELS)
    out: list[dict[str, Any]] = []
    cursor = len(cells[0]) + 3
    for cell in cells[1:]:
        start = cursor + (len(cell) - len(cell.lstrip()))
        stripped = cell.strip()
        end = start + len(stripped)
        cursor += len(cell) + 3
        if not stripped or stripped in {"-", "—", "해당사항 없음", "해당없음", "N/A"}:
            continue
        plain = _PLAIN_NUMBER_RE.match(stripped)
        if plain is not None:
            number = _number(plain.group(1))
            if number is None:
                continue
            if unit_hint is not None:
                unit, multiplier = unit_hint
                kind = {"KRW": "AMOUNT", "USD": "AMOUNT", "PERCENT": "RATIO",
                        "SHARES": "SHARES"}[unit]
                value: Any = int(number) if unit == "SHARES" else number * multiplier
                out.append(_fact(
                    doc_key=doc_key, kind=kind, label=label, matched=stripped, value=value,
                    unit=unit, locator=locator, text=text, start=start, end=end,
                ))
            else:
                out.append(_fact(
                    doc_key=doc_key, kind="NUMBER", label=label, matched=stripped,
                    value=number, unit=None, locator=locator, text=text, start=start, end=end,
                ))
            continue
        found = _prose_facts(text, doc_key=doc_key, locator=locator, label=label,
                             offset=start, segment=stripped)
        if found:
            out.extend(found)
        elif is_party and len(stripped) <= _PARTY_MAX:
            out.append(_fact(
                doc_key=doc_key, kind="PARTY", label=label, matched=stripped, value=stripped,
                unit=None, locator=locator, text=text, start=start, end=end,
            ))
        elif len(stripped) <= 40 and cell is not cells[-1]:
            # "5. 계약기간 | 시작일 | 2026-07-21": a short text cell before the last one is a
            # sub-label of the cells after it.
            label = f"{label} · {stripped}"[:_LABEL_MAX]
            unit_hint = _label_unit(label) or unit_hint
            is_party = is_party or any(token in stripped.lower() for token in _PARTY_LABELS)
    return out


def extract_facts(document: str, *, doc_key: str, limit: int = MAX_FACTS) -> list[dict[str, Any]]:
    """Labelled table facts first (document order), then prose facts, de-duplicated.

    ``doc_key`` (the receipt/accession or the article key) salts the ``fact_id`` so two documents
    never share an id; the same document always yields the same ids (the LLM cites them).
    """
    if limit <= 0 or not isinstance(document, str) or not document.strip():
        return []
    labelled: list[dict[str, Any]] = []
    prose: list[dict[str, Any]] = []
    for unit in _evidence_units(document):
        if " | " in unit.text:
            labelled.extend(_cell_facts(unit.text, doc_key=doc_key, locator=unit.locator))
        else:
            prose.extend(_prose_facts(unit.text, doc_key=doc_key, locator=unit.locator, label=None))
    out: list[dict[str, Any]] = []
    seen: set[tuple[Any, ...]] = set()
    for fact in (*labelled, *prose):
        key = (fact["kind"], fact["label"], repr(fact["value"]), fact["unit"])
        if key in seen:
            continue
        seen.add(key)
        out.append(fact)
        if len(out) >= limit:
            break
    return out


__all__ = ["FACT_EXTRACTOR_REVISION", "MAX_FACTS", "extract_facts", "structural_text"]
