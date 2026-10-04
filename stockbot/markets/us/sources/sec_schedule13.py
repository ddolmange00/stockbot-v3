"""SEC structured Schedule 13D/G read-only discovery and normalization."""
from __future__ import annotations

import json
import math
import xml.etree.ElementTree as ET
from collections.abc import Callable
from dataclasses import dataclass, replace
from datetime import UTC, date, datetime

from stockbot.markets.us.sources.sec_edgar_client import fetch_sec_document
from stockbot.markets.us.sources.sec_submissions import SecSubmissionsClient
from stockbot.shared.contracts.company_analysis import MajorHolderChange
from stockbot.shared.utils.concurrent_fetch import prefetch_in_order

_SUBMISSIONS_URL = "https://data.sec.gov/submissions/CIK{cik:010d}.json"
_ARCHIVE_URL = "https://www.sec.gov/Archives/edgar/data/{cik}/{accession}/{document}"
_FORMS = frozenset({"SCHEDULE 13D", "SCHEDULE 13D/A", "SCHEDULE 13G", "SCHEDULE 13G/A"})
FetchFn = Callable[[str], object]


@dataclass(frozen=True)
class SecSchedule13Filing:
    accession_number: str
    filed_date: str
    accepted_at: str
    form: str
    primary_document: str


@dataclass(frozen=True)
class Schedule13Holding:
    accession_number: str
    filed_date: str
    form: str
    reporter: str
    issuer_cik: int | None = None
    cusip: str | None = None
    security_title: str | None = None
    event_date: str | None = None
    shares: float | None = None
    holding_pct: float | None = None
    previous_accession: str | None = None
    rule: str | None = None
    sole_voting_power: float | None = None
    shared_voting_power: float | None = None
    sole_dispositive_power: float | None = None
    shared_dispositive_power: float | None = None

    def to_major_holder(self) -> MajorHolderChange:
        return MajorHolderChange(
            filed_date=self.filed_date, receipt_no=self.accession_number,
            reporter=self.reporter, report_type=self.form, shares=self.shares,
            holding_pct=self.holding_pct, event_date=self.event_date,
            issuer_cik=self.issuer_cik, cusip=self.cusip,
            security_title=self.security_title, previous_accession=self.previous_accession,
            rule=self.rule, sole_voting_power=self.sole_voting_power,
            shared_voting_power=self.shared_voting_power,
            sole_dispositive_power=self.sole_dispositive_power,
            shared_dispositive_power=self.shared_dispositive_power,
        )


def _accepted(value: object) -> datetime | None:
    if not isinstance(value, str):
        return None
    try:
        parsed = datetime.fromisoformat(value.replace("Z", "+00:00"))
    except ValueError:
        return None
    return parsed.astimezone(UTC) if parsed.tzinfo is not None else None


def parse_schedule13_filings(
    payload: object, *, pit_cutoff: str, limit: int = 40
) -> tuple[SecSchedule13Filing, ...]:
    cutoff = _accepted(pit_cutoff)
    if cutoff is None or not isinstance(payload, dict):
        return ()
    recent = ((payload.get("filings") or {}).get("recent") or {})
    if not isinstance(recent, dict):
        return ()
    keys = ("accessionNumber", "filingDate", "acceptanceDateTime", "form", "primaryDocument")
    columns = [recent.get(key) or [] for key in keys]
    rows: list[SecSchedule13Filing] = []
    for accession, filed, accepted, form, document in zip(*columns, strict=False):
        accepted_dt = _accepted(accepted)
        form_text = str(form or "").strip().upper()
        try:
            filed_date = date.fromisoformat(str(filed)).isoformat()
        except ValueError:
            continue
        if accepted_dt is None or accepted_dt > cutoff or form_text not in _FORMS:
            continue
        accession_text = str(accession or "").strip()
        document_text = str(document or "").strip().rsplit("/", 1)[-1]
        if not accession_text or not document_text:
            continue
        rows.append(SecSchedule13Filing(
            accession_number=accession_text, filed_date=filed_date,
            accepted_at=accepted_dt.isoformat(), form=form_text,
            primary_document=document_text,
        ))
    return tuple(sorted(rows, key=lambda row: row.accepted_at, reverse=True)[:limit])


def _local(element: ET.Element) -> str:
    return element.tag.rsplit("}", 1)[-1]


def _first_text(root: ET.Element, *names: str) -> str | None:
    wanted = set(names)
    for element in root.iter():
        if _local(element) in wanted and element.text and element.text.strip():
            return element.text.strip()
    return None


def _number(value: str | None) -> float | None:
    try:
        number = float(value)
    except (TypeError, ValueError):
        return None
    return number if math.isfinite(number) else None


def _event_date(value: str | None) -> str | None:
    if value is None:
        return None
    for fmt in ("%m/%d/%Y", "%Y-%m-%d"):
        try:
            return datetime.strptime(value, fmt).date().isoformat()
        except ValueError:
            pass
    return None


#: Element names of the two EDGAR schedules, read from the cached filings (2026-10-04, 381 13G and
#: 60 13D primary documents in ``observe/sec_documents.sqlite3``): 13G ``issuerCik`` · ``issuerCusip``
#: (225) or ``issuerCusips/issuerCusipNumber`` (156) · ``eventDateRequiresFilingThisStatement`` ·
#: ``reportingPersonBeneficiallyOwnedAggregateNumberOfShares`` · ``classPercent``; 13D ``issuerCIK`` ·
#: ``issuerCUSIP`` (45) or ``issuerCusips/issuerCusipNumber`` (15) · ``dateOfEvent`` ·
#: ``aggregateAmountOwned`` · ``percentOfClass``. Reading only the 13G spellings left every 13D
#: without issuer, shares and percent, and 279 of 13G rows without CUSIP.
_ISSUER_CIK_TAGS = ("issuerCik", "issuerCIK")
_CUSIP_TAGS = frozenset({"issuerCusipNumber", "issuerCusip", "issuerCUSIP"})


def _cusip(root: ET.Element) -> str | None:
    """The filing's one CUSIP; ``None`` when absent or when it names several (a multi-class filing
    is not attributable to one security)."""
    found = {
        element.text.strip().upper()
        for element in root.iter()
        if _local(element) in _CUSIP_TAGS and element.text and element.text.strip()
    }
    return next(iter(found)) if len(found) == 1 else None


def parse_schedule13_xml(
    text: str, *, accession_number: str, filed_date: str, form: str
) -> Schedule13Holding | None:
    try:
        root = ET.fromstring(str(text or ""))
    except ET.ParseError:
        return None
    if _local(root) != "edgarSubmission":
        return None
    reporter = _first_text(root, "reportingPersonName", "filingPersonName")
    if reporter is None:
        return None
    cik_text = _first_text(root, *_ISSUER_CIK_TAGS)
    try:
        issuer_cik = int(cik_text) if cik_text is not None else None
    except ValueError:
        issuer_cik = None
    return Schedule13Holding(
        accession_number=accession_number, filed_date=filed_date, form=form,
        reporter=reporter, issuer_cik=issuer_cik if issuer_cik and issuer_cik > 0 else None,
        cusip=_cusip(root),
        security_title=_first_text(root, "securitiesClassTitle"),
        event_date=_event_date(_first_text(root, "eventDateRequiresFilingThisStatement", "dateOfEvent")),
        shares=_number(_first_text(
            root, "reportingPersonBeneficiallyOwnedAggregateNumberOfShares", "amountBeneficiallyOwned",
            "aggregateAmountOwned",
        )),
        holding_pct=_number(_first_text(root, "classPercent", "percentOfClass")),
        previous_accession=_first_text(root, "previousAccessionNumber"),
        rule=_first_text(root, "designateRulePursuantThisScheduleFiled"),
        sole_voting_power=_number(_first_text(root, "soleVotingPower", "solePowerOrDirectToVote")),
        shared_voting_power=_number(_first_text(root, "sharedVotingPower", "sharedPowerOrDirectToVote")),
        sole_dispositive_power=_number(_first_text(root, "soleDispositivePower", "solePowerOrDirectToDispose")),
        shared_dispositive_power=_number(_first_text(root, "sharedDispositivePower", "sharedPowerOrDirectToDispose")),
    )


def _default_fetch(url: str) -> object:
    raw = fetch_sec_document(url)
    return json.loads(raw.decode("utf-8", "replace")) if url.endswith(".json") else raw.decode("utf-8", "replace")


class SecSchedule13Client:
    def __init__(
        self, *, fetch_fn: FetchFn | None = None,
        submissions_client: SecSubmissionsClient | None = None,
    ) -> None:
        self._fetch = fetch_fn or _default_fetch
        self._submissions = submissions_client

    def fetch_major_holders(
        self, cik: int, *, pit_cutoff: str, max_filings: int = 40
    ) -> tuple[MajorHolderChange, ...]:
        payload = (
            self._submissions.fetch_payload(cik)
            if self._submissions is not None
            else self._fetch(_SUBMISSIONS_URL.format(cik=cik))
        )
        filings = parse_schedule13_filings(payload, pit_cutoff=pit_cutoff, limit=max_filings)
        states: dict[tuple[str, str | None, str | None], Schedule13Holding] = {}
        by_accession: dict[str, Schedule13Holding] = {}
        ordered = tuple(reversed(filings))
        # Independent documents: requested together (the SEC throttle still spaces them), read
        # oldest-first as before — the amendment chaining below depends on that order.
        documents = prefetch_in_order(self._fetch, [
            _ARCHIVE_URL.format(
                cik=int(cik), accession=filing.accession_number.replace("-", ""),
                document=filing.primary_document,
            )
            for filing in ordered
        ])
        for filing, fetched in zip(ordered, documents, strict=True):
            document = fetched()
            if isinstance(document, bytes):
                document = document.decode("utf-8", "replace")
            if not isinstance(document, str):
                continue
            row = parse_schedule13_xml(
                document, accession_number=filing.accession_number,
                filed_date=filing.filed_date, form=filing.form,
            )
            if row is None:
                continue
            if row.issuer_cik is not None and row.issuer_cik != int(cik):
                # EDGAR indexes a schedule under the filer's CIK as well as the subject's: a company
                # that itself files 13D/G (a bank, an asset manager, a corporate holder — TCI on CNI,
                # NVIDIA on its own stakes) lists its holdings *in other issuers* here. Those are not
                # holders of this company.
                continue
            previous = by_accession.get(row.previous_accession or "")
            if previous is None and filing.form.endswith("/A"):
                reporter_matches = tuple(
                    state for state in states.values() if state.reporter == row.reporter
                )
                previous = reporter_matches[0] if len(reporter_matches) == 1 else None
            if previous is not None and filing.form.endswith("/A"):
                row = replace(row, **{
                    name: getattr(row, name) if getattr(row, name) is not None else getattr(previous, name)
                    for name in (
                        "issuer_cik", "cusip", "security_title", "event_date", "shares",
                        "holding_pct", "rule", "sole_voting_power", "shared_voting_power",
                        "sole_dispositive_power", "shared_dispositive_power",
                    )
                })
                states.pop(
                    (previous.reporter, previous.cusip, previous.security_title), None
                )
            key = (row.reporter, row.cusip, row.security_title)
            states[key] = row
            by_accession[row.accession_number] = row
        # A row whose subject is still unknown after amendment chaining cannot be attributed to
        # this company (its own filing as a holder of another issuer looks the same) — not shown.
        return tuple(sorted(
            (row.to_major_holder() for row in states.values() if row.issuer_cik == int(cik)),
            key=lambda row: row.filed_date, reverse=True,
        ))


__all__ = [
    "Schedule13Holding", "SecSchedule13Client", "SecSchedule13Filing",
    "parse_schedule13_filings", "parse_schedule13_xml",
]
