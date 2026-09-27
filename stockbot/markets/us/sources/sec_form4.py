"""SEC Form 4 read-only discovery and open-market transaction normalization.

Issuer submissions identify Form 4 primary documents.  Ownership XML contains many event
codes; only non-derivative open-market purchase/sale codes ``P`` and ``S`` are projected into
the shared insider-trade view. Awards, option exercises, tax withholding and derivative rows
remain unclassified rather than being mislabeled as buys or sells.
"""
from __future__ import annotations

import json
import math
import xml.etree.ElementTree as ET
from collections.abc import Callable
from dataclasses import dataclass
from datetime import UTC, date, datetime

from stockbot.markets.us.sources.sec_edgar_client import fetch_sec_document
from stockbot.markets.us.sources.sec_submissions import SecSubmissionsClient
from stockbot.shared.contracts.company_analysis import InsiderTrade
from stockbot.shared.utils.concurrent_fetch import prefetch_in_order

_SUBMISSIONS_URL = "https://data.sec.gov/submissions/CIK{cik:010d}.json"
_ARCHIVE_URL = (
    "https://www.sec.gov/Archives/edgar/data/{cik}/{accession}/{primary_document}"
)
_OPEN_MARKET_CODES = frozenset({"P", "S"})

FetchFn = Callable[[str], object]


@dataclass(frozen=True)
class SecForm4Filing:
    accession_number: str
    filed_date: str
    form: str
    primary_document: str
    accepted_at: str | None = None


def _calendar_date(value: object) -> str | None:
    if not isinstance(value, str):
        return None
    try:
        return date.fromisoformat(value).isoformat()
    except ValueError:
        return None


def _number(value: object) -> float | None:
    try:
        number = float(value)
    except (TypeError, ValueError):
        return None
    return number if math.isfinite(number) else None


def _accepted(value: object) -> datetime | None:
    if not isinstance(value, str):
        return None
    try:
        parsed = datetime.fromisoformat(value.replace("Z", "+00:00"))
    except ValueError:
        return None
    return parsed.astimezone(UTC) if parsed.tzinfo is not None else None


def parse_form4_filings(
    payload: object, *, cutoff_date: str, pit_cutoff: str | None = None, limit: int = 20
) -> tuple[SecForm4Filing, ...]:
    """Select recent issuer Form 4/4-A primary documents at or before the PIT cutoff."""
    cutoff = _calendar_date(cutoff_date)
    if cutoff is None or not isinstance(payload, dict):
        return ()
    recent = ((payload.get("filings") or {}).get("recent") or {})
    if not isinstance(recent, dict):
        return ()
    accessions = recent.get("accessionNumber") or []
    dates = recent.get("filingDate") or []
    forms = recent.get("form") or []
    documents = recent.get("primaryDocument") or []
    acceptances = recent.get("acceptanceDateTime") or [None] * len(accessions)
    cutoff_at = _accepted(pit_cutoff) if pit_cutoff is not None else None
    if pit_cutoff is not None and cutoff_at is None:
        return ()
    rows: dict[str, SecForm4Filing] = {}
    for accession, filed, accepted, form, document in zip(
        accessions, dates, acceptances, forms, documents, strict=False
    ):
        filed_date = _calendar_date(filed)
        accepted_at = _accepted(accepted)
        form_text = str(form or "").strip().upper()
        accession_text = str(accession or "").strip()
        document_text = str(document or "").strip()
        if (
            filed_date is None
            or filed_date > cutoff
            or (cutoff_at is not None and (accepted_at is None or accepted_at > cutoff_at))
            or form_text not in {"4", "4/A"}
            or not accession_text
            or not document_text
        ):
            continue
        rows[accession_text] = SecForm4Filing(
            accession_number=accession_text,
            filed_date=filed_date,
            form=form_text,
            primary_document=document_text,
            accepted_at=accepted_at.isoformat() if accepted_at is not None else None,
        )
    return tuple(
        sorted(rows.values(), key=lambda item: item.filed_date, reverse=True)[:limit]
    )


def _find(node: ET.Element, path: str) -> ET.Element | None:
    current: ET.Element | None = node
    for part in path.split("/"):
        if current is None:
            return None
        current = next(
            (child for child in current if child.tag.rsplit("}", 1)[-1] == part), None
        )
    return current


def _text(node: ET.Element, path: str) -> str | None:
    found = _find(node, path)
    if found is None or found.text is None:
        return None
    value = found.text.strip()
    return value or None


def _children(node: ET.Element, name: str) -> tuple[ET.Element, ...]:
    return tuple(child for child in node.iter() if child.tag.rsplit("}", 1)[-1] == name)


def parse_form4_xml(
    text: str, *, accession_number: str, filed_date: str
) -> tuple[InsiderTrade, ...]:
    """Project only non-derivative open-market P/S transactions from one ownership XML."""
    if _calendar_date(filed_date) is None:
        return ()
    try:
        root = ET.fromstring(str(text or ""))
    except ET.ParseError:
        return ()
    if root.tag.rsplit("}", 1)[-1] != "ownershipDocument":
        return ()
    owner = next(iter(_children(root, "reportingOwner")), None)
    reporter = _text(owner, "reportingOwnerId/rptOwnerName") if owner is not None else None
    role = (
        _text(owner, "reportingOwnerRelationship/officerTitle")
        if owner is not None else None
    )
    ten_pct = (
        _text(owner, "reportingOwnerRelationship/isTenPercentOwner")
        if owner is not None else None
    )
    if reporter is None:
        return ()
    rows: list[InsiderTrade] = []
    for transaction in _children(root, "nonDerivativeTransaction"):
        code = (_text(transaction, "transactionCoding/transactionCode") or "").upper()
        acquired_disposed = (
            _text(transaction, "transactionAmounts/transactionAcquiredDisposedCode/value") or ""
        ).upper()
        quantity = _number(_text(transaction, "transactionAmounts/transactionShares/value"))
        transaction_date = _calendar_date(_text(transaction, "transactionDate/value"))
        if (
            code not in _OPEN_MARKET_CODES
            or acquired_disposed not in {"A", "D"}
            or quantity is None
            or quantity < 0
            or transaction_date is None
        ):
            continue
        direction = 1.0 if acquired_disposed == "A" else -1.0
        nature = (_text(transaction, "ownershipNature/directOrIndirectOwnership/value") or "")
        rows.append(InsiderTrade(
            filed_date=filed_date,
            receipt_no=accession_number,
            reporter=reporter,
            officer_role=role,
            major_shareholder="Y" if ten_pct in {"1", "true", "TRUE"} else None,
            shares_after=_number(_text(
                transaction,
                "postTransactionAmounts/sharesOwnedFollowingTransaction/value",
            )),
            shares_change=direction * quantity,
            transaction_date=transaction_date,
            transaction_code=code,
            transaction_price=_number(_text(
                transaction, "transactionAmounts/transactionPricePerShare/value"
            )),
            security_title=_text(transaction, "securityTitle/value"),
            ownership_nature={"D": "DIRECT", "I": "INDIRECT"}.get(nature.upper()),
            derivative=False,
        ))
    return tuple(rows)


def _default_fetch(url: str) -> object:
    raw = fetch_sec_document(url)
    if url.endswith(".json"):
        return json.loads(raw.decode("utf-8", "replace"))
    return raw.decode("utf-8", "replace")


class SecForm4Client:
    """Issuer submissions + ownership XML client, sharing the SEC process throttle."""

    def __init__(
        self, *, fetch_fn: FetchFn | None = None,
        submissions_client: SecSubmissionsClient | None = None,
    ) -> None:
        self._fetch = fetch_fn or _default_fetch
        self._submissions = submissions_client

    def fetch_transactions(
        self, cik: int, *, cutoff_date: str, pit_cutoff: str | None = None,
        max_filings: int = 20,
    ) -> tuple[InsiderTrade, ...]:
        payload = (
            self._submissions.fetch_payload(cik)
            if self._submissions is not None
            else self._fetch(_SUBMISSIONS_URL.format(cik=cik))
        )
        filings = parse_form4_filings(
            payload, cutoff_date=cutoff_date, pit_cutoff=pit_cutoff, limit=max_filings
        )
        rows: list[InsiderTrade] = []
        urls = [
            _ARCHIVE_URL.format(
                cik=int(cik), accession=filing.accession_number.replace("-", ""),
                # SEC submissions can expose an XSL render path such as
                # xslF345X06/form4.xml. The basename in the accession directory is the
                # raw ownership XML; the XSL path returns rendered XHTML.
                primary_document=filing.primary_document.rsplit("/", 1)[-1],
            )
            for filing in filings
        ]
        # The documents are independent: request them together (the SEC throttle still spaces
        # them) and read them in filing order, a failure raising where the loop reaches it.
        documents = prefetch_in_order(self._fetch, urls)
        for filing, fetched in zip(filings, documents, strict=True):
            document = fetched()
            if isinstance(document, bytes):
                document = document.decode("utf-8", "replace")
            if not isinstance(document, str):
                continue
            rows.extend(parse_form4_xml(
                document,
                accession_number=filing.accession_number,
                filed_date=filing.filed_date,
            ))
        return tuple(sorted(
            rows,
            key=lambda item: (item.filed_date, item.transaction_date or ""),
            reverse=True,
        ))


__all__ = [
    "SecForm4Client",
    "SecForm4Filing",
    "parse_form4_filings",
    "parse_form4_xml",
]
