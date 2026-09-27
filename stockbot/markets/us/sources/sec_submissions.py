"""PIT-safe SEC issuer filing metadata over the public submissions JSON API."""
from __future__ import annotations

import json
from collections.abc import Callable, Collection
from dataclasses import dataclass
from datetime import UTC, date, datetime

from stockbot.markets.us.sources.sec_8k_items import normalize_8k_items
from stockbot.markets.us.sources.sec_edgar_client import fetch_sec_document
from stockbot.shared.utils.keyed_once import KeyedOnce

_SUBMISSIONS_URL = "https://data.sec.gov/submissions/CIK{cik:010d}.json"
_ARCHIVE_URL = "https://www.sec.gov/Archives/edgar/data/{cik}/{accession}/{document}"
FetchFn = Callable[[str], object]


@dataclass(frozen=True)
class SecFiling:
    accession_number: str
    filed_date: str
    accepted_at: str
    report_date: str | None
    form: str
    primary_document: str
    items: tuple[str, ...]
    archive_url: str


def _timestamp(value: object) -> datetime | None:
    if not isinstance(value, str):
        return None
    try:
        parsed = datetime.fromisoformat(value.replace("Z", "+00:00"))
    except ValueError:
        return None
    return parsed.astimezone(UTC) if parsed.tzinfo is not None else None


def _date(value: object) -> str | None:
    try:
        return date.fromisoformat(str(value)).isoformat()
    except ValueError:
        return None


def parse_sec_filings(
    payload: object,
    *,
    cik: int,
    pit_cutoff: str,
    forms: Collection[str] | None = None,
    limit: int = 1000,
) -> tuple[SecFiling, ...]:
    """Parse recent filings whose SEC acceptance timestamp is not after the PIT cutoff."""
    cutoff = _timestamp(pit_cutoff)
    if cutoff is None or not isinstance(payload, dict) or limit <= 0:
        return ()
    recent = ((payload.get("filings") or {}).get("recent") or {})
    if not isinstance(recent, dict):
        return ()
    wanted = {str(form).strip().upper() for form in forms} if forms is not None else None
    keys = (
        "accessionNumber", "filingDate", "acceptanceDateTime", "reportDate",
        "form", "primaryDocument", "items",
    )
    columns = [recent.get(key) or [] for key in keys]
    rows: dict[str, SecFiling] = {}
    for accession, filed, accepted, reported, form, document, items in zip(
        *columns, strict=False
    ):
        accepted_at = _timestamp(accepted)
        filed_date = _date(filed)
        accession_text = str(accession or "").strip()
        form_text = str(form or "").strip().upper()
        document_text = str(document or "").strip().rsplit("/", 1)[-1]
        if (
            accepted_at is None or accepted_at > cutoff or filed_date is None
            or not accession_text or not document_text or not form_text
            or (wanted is not None and form_text not in wanted)
        ):
            continue
        accession_path = accession_text.replace("-", "")
        rows[accession_text] = SecFiling(
            accession_number=accession_text,
            filed_date=filed_date,
            accepted_at=accepted_at.isoformat(),
            report_date=_date(reported),
            form=form_text,
            primary_document=document_text,
            items=normalize_8k_items(items),
            archive_url=_ARCHIVE_URL.format(
                cik=int(cik), accession=accession_path, document=document_text
            ),
        )
    return tuple(
        sorted(rows.values(), key=lambda row: row.accepted_at, reverse=True)[:limit]
    )


def _default_fetch(url: str) -> object:
    return json.loads(fetch_sec_document(url).decode("utf-8", "replace"))


class SecSubmissionsClient:
    """Fetch an issuer submissions document once and derive multiple filing views from it."""

    def __init__(self, *, fetch_fn: FetchFn | None = None) -> None:
        self._fetch = fetch_fn or _default_fetch
        # Loaders of one analysis read this at the same time (business·disclosures·Form 4·13D/G·
        # research): the first one fetches, the others wait for its payload.
        self._payloads: KeyedOnce[int, object] = KeyedOnce()

    def fetch_payload(self, cik: int) -> object:
        normalized = int(cik)
        return self._payloads.get(
            normalized, lambda: self._fetch(_SUBMISSIONS_URL.format(cik=normalized))
        )

    def fetch_filings(
        self,
        cik: int,
        *,
        pit_cutoff: str,
        forms: Collection[str] | None = None,
        limit: int = 1000,
    ) -> tuple[SecFiling, ...]:
        return parse_sec_filings(
            self.fetch_payload(cik), cik=int(cik), pit_cutoff=pit_cutoff,
            forms=forms, limit=limit,
        )


__all__ = ["SecFiling", "SecSubmissionsClient", "parse_sec_filings"]
