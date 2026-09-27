"""US 지분 공시 → ``ownership_events.v1`` 행 (SEC EDGAR, 유니버스 종목별).

1. 유니버스 티커 → CIK (``company_tickers.json``; ``BRK.B`` → ``BRK-B``).
2. 종목(발행사)마다 ``submissions/CIK##########.json`` 의 최근 제출 — 창 안의 ``4``·``4/A`` 와
   대량보유 보고(``SC 13D``·``SC 13G``·``SCHEDULE 13D``·``SCHEDULE 13G`` 와 각 ``/A``).
   Form 4 와 13D/13G 는 발행사 제출 목록에도 올라온다(EDGAR 는 제출을 보고자와 대상 회사 둘 다에 색인).
3. Form 4 세부 = 원본 XML(``primaryDocument`` 에서 ``xslF345X0n/`` 표시용 접두를 뗀 이름):
   보고자 이름·관계(director·officer 직함·10% owner·other), 비파생 거래 행마다 코드·수량·A/D·가격·
   거래 뒤 보유. 행 = 제출 하나:

   * ``shares_change`` = 비파생 행들의 A(+)·D(-) 합, ``shares_after`` = 문서 순서 마지막 비파생 행의
     거래 뒤 보유, ``transaction_codes`` = 비파생 행 코드(순서대로), ``transaction_price`` = 첫 P·S 행
     가격. 비율은 Form 4 에 없다(``null``). 비파생 행이 없는 제출(파생만)은 코드 없이 남는다.

4. 13D/13G 세부 = 2024-12 이후 XML 형식의 보고자 이름·보유 수·비율(요소 이름을 알려진 표기로 찾는다).
   구 형식(텍스트·HTML 본문)이거나 요소를 찾지 못하면 ``LIST_ONLY`` + 사유.

``filed_at`` = ``acceptanceDateTime`` 원문, ``filed_date`` = ``filingDate``(미국 동부 날짜).
"""

from __future__ import annotations

import xml.etree.ElementTree as ET
from collections.abc import Callable
from decimal import Decimal
from typing import Any

from ...ownership import event, exact_decimal, us_importance
from ..base import ProviderError
from .sec_client import SecClient, index_url

FORM4 = {"4", "4/A"}
LARGE_HOLDER = {
    "SC 13D": "SC13D",
    "SC 13D/A": "SC13D",
    "SCHEDULE 13D": "SC13D",
    "SCHEDULE 13D/A": "SC13D",
    "SC 13G": "SC13G",
    "SC 13G/A": "SC13G",
    "SCHEDULE 13G": "SC13G",
    "SCHEDULE 13G/A": "SC13G",
}
_NAME_TAGS = ("reportingPersonName", "nameOfReportingPerson", "filerName")
_AMOUNT_TAGS = (
    "aggregateAmountOwned",
    "aggregateAmountBeneficiallyOwned",
    "amountBeneficiallyOwned",
)
_PERCENT_TAGS = ("percentOfClass", "classPercent", "percentOfClassRepresented")


def sec_symbol(symbol: str) -> str:
    return symbol.upper().replace(".", "-")


def raw_document(primary: str) -> str:
    """``xslF345X05/doc.xml`` → ``doc.xml`` (표시용 XSL 경로 → 원본 XML)."""
    head, _, tail = primary.partition("/")
    return tail if tail and head.lower().startswith("xsl") else primary


def _local(tag: str) -> str:
    return tag.rsplit("}", 1)[-1]


def _find_text(node: ET.Element, *path: str) -> str | None:
    current: ET.Element | None = node
    for name in path:
        if current is None:
            return None
        current = next((child for child in current if _local(child.tag) == name), None)
    if current is None or current.text is None:
        return None
    text = current.text.strip()
    return text or None


def _value(node: ET.Element, *path: str) -> str | None:
    """``<x><value>…</value></x>`` 또는 ``<x>…</x>``."""
    return _find_text(node, *path, "value") or _find_text(node, *path)


def _flag(text: str | None) -> bool:
    return (text or "").strip().lower() in {"1", "true"}


def parse_form4(xml: bytes) -> dict[str, Any]:
    """Form 4 원본 XML → 행에 들어갈 사실. 형식이 아니면 ``ValueError``."""
    try:
        root = ET.fromstring(xml)
    except ET.ParseError as exc:
        raise ValueError(f"Form 4 XML does not parse: {exc}") from None
    if _local(root.tag) != "ownershipDocument":
        raise ValueError("not an ownershipDocument")
    owners: list[str] = []
    relations: list[str] = []
    for owner in (child for child in root if _local(child.tag) == "reportingOwner"):
        name = _find_text(owner, "reportingOwnerId", "rptOwnerName")
        if name:
            owners.append(name)
        rel = next((c for c in owner if _local(c.tag) == "reportingOwnerRelationship"), None)
        if rel is None:
            continue
        parts: list[str] = []
        if _flag(_find_text(rel, "isDirector")):
            parts.append("director")
        if _flag(_find_text(rel, "isOfficer")):
            title = _find_text(rel, "officerTitle")
            parts.append(f"officer ({title})" if title else "officer")
        if _flag(_find_text(rel, "isTenPercentOwner")):
            parts.append("10% owner")
        if _flag(_find_text(rel, "isOther")):
            other = _find_text(rel, "otherText")
            parts.append(f"other ({other})" if other else "other")
        if parts:
            relations.append(", ".join(parts))
    table = next((c for c in root if _local(c.tag) == "nonDerivativeTable"), None)
    rows = (
        [c for c in table if _local(c.tag) == "nonDerivativeTransaction"]
        if table is not None
        else []
    )
    codes: list[str] = []
    change = Decimal(0)
    change_known = bool(rows)
    after: str | None = None
    price: str | None = None
    for row in rows:
        code = _find_text(row, "transactionCoding", "transactionCode")
        if code:
            codes.append(code)
        shares = exact_decimal(_value(row, "transactionAmounts", "transactionShares"))
        side = _value(row, "transactionAmounts", "transactionAcquiredDisposedCode")
        if shares is None or side not in {"A", "D"}:
            change_known = False
        elif change_known:
            change += Decimal(shares) if side == "A" else -Decimal(shares)
        following = exact_decimal(
            _value(row, "postTransactionAmounts", "sharesOwnedFollowingTransaction")
        )
        after = following
        if price is None and code in {"P", "S"}:
            price = exact_decimal(_value(row, "transactionAmounts", "transactionPricePerShare"))
    return {
        "filer": " · ".join(owners) or None,
        "relation": " · ".join(relations) or None,
        "transaction_codes": codes,
        "shares_change": exact_decimal(change) if change_known else None,
        "shares_after": after,
        "transaction_price": price,
    }


def parse_large_holder(xml: bytes) -> dict[str, Any]:
    """13D/13G XML → 보고자·보유 수·비율. 요소를 하나도 찾지 못하면 ``ValueError``."""
    try:
        root = ET.fromstring(xml)
    except ET.ParseError as exc:
        raise ValueError(f"13D/13G document is not XML: {exc}") from None
    found: dict[str, str] = {}
    for node in root.iter():
        name = _local(node.tag)
        text = (node.text or "").strip()
        if not text:
            continue
        if name in _NAME_TAGS:
            found.setdefault("filer", text)
        elif name in _AMOUNT_TAGS:
            found.setdefault("shares_after", text)
        elif name in _PERCENT_TAGS:
            found.setdefault("pct_after", text)
    if not found:
        raise ValueError("no reporting person, amount or percent element found")
    return {
        "filer": found.get("filer"),
        "shares_after": exact_decimal(found.get("shares_after")),
        "pct_after": exact_decimal(found.get("pct_after")),
    }


def us_events(
    client: SecClient,
    symbol: str,
    cik: int,
    name: str | None,
    start: str,
    end: str,
    cache_get: Callable[[str], dict[str, Any] | None],
    cache_put: Callable[[str, dict[str, Any]], None],
) -> tuple[list[dict[str, Any]], str]:
    """한 종목의 창 안 지분 제출 → 행 목록, 제출 목록 계보.

    캐시 = 접수번호 → 파싱한 세부(제출은 바뀌지 않는다 — 한 번 받은 세부를 다시 받지 않는다).
    """
    filings, sha = client.submissions(cik)
    out: list[dict[str, Any]] = []
    for row in filings:
        form_text = str(row.get("form") or "")
        filed = str(row.get("filingDate") or "")[:10]
        if not (start <= filed <= end):
            continue
        if form_text in FORM4:
            form = "FORM4"
        elif form_text in LARGE_HOLDER:
            form = LARGE_HOLDER[form_text]
        else:
            continue
        accession = str(row["accessionNumber"])
        primary = str(row.get("primaryDocument") or "")
        common = {
            "event_id": f"SEC:{accession}",
            "market": "US",
            "instrument_id": symbol,
            "name": name,
            "form": form,
            "form_label": form_text,
            "amendment": form_text.endswith("/A"),
            "filed_date": filed,
            "filed_at": row.get("acceptanceDateTime") or None,
            "url": index_url(cik, accession),
        }
        detail = cache_get(accession)
        reason: str | None = None
        if detail is None:
            if form == "FORM4" and not primary.lower().endswith(".xml"):
                reason = "Form 4 원본이 XML 이 아님"
            elif form != "FORM4" and not primary.lower().endswith(".xml"):
                reason = "구 형식 13D/13G 본문(텍스트·HTML) — 수치 파싱 안 함"
            else:
                try:
                    body = client.document(cik, accession, raw_document(primary))
                    detail = parse_form4(body) if form == "FORM4" else parse_large_holder(body)
                    cache_put(accession, detail)
                except (ProviderError, ValueError) as exc:
                    reason = f"세부 문서 실패: {exc}"
        if detail is None:
            out.append(
                event(
                    **common,
                    filer=None,
                    relation=None,
                    detail_status="LIST_ONLY",
                    detail_reason=reason or "세부 없음",
                    importance=None,
                    importance_basis="세부 수치 없음 — 중요도 없음",
                )
            )
            continue
        codes = list(detail.get("transaction_codes") or [])
        importance, basis = us_importance(form, codes)
        out.append(
            event(
                **common,
                filer=detail.get("filer"),
                relation=detail.get("relation")
                or (
                    "large holder (13D)"
                    if form == "SC13D"
                    else "large holder (13G)"
                    if form == "SC13G"
                    else None
                ),
                shares_after=detail.get("shares_after"),
                shares_change=detail.get("shares_change"),
                pct_after=detail.get("pct_after"),
                pct_change=None,
                transaction_codes=codes,
                transaction_price=detail.get("transaction_price"),
                importance=importance,
                importance_basis=basis,
                detail_status="PARSED",
                detail_reason=None,
            )
        )
    return out, sha


__all__ = ["parse_form4", "parse_large_holder", "raw_document", "sec_symbol", "us_events"]
