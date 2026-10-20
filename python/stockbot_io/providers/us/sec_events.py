"""SEC recent submissions -> events.v1; no dependency on the legacy stockbot package.

Source revisions belong to manifests: events.v1 has exactly 16 columns and no
source_revision column. Linked amendments retain the requested accession link,
but the current Rust revision-zero contract rejects their commit (not bypassed).
"""

from __future__ import annotations

import hashlib
import json
import os
import re
import time
from collections.abc import Callable
from dataclasses import dataclass, field
from datetime import UTC, date, datetime
from typing import Any

import httpx
import stockcore

from ..base import ProviderError, RawBatch, RawPayload, RawRequest

BASE_URL = "https://data.sec.gov/submissions/"
FORM_KINDS = {
    "8-K": "FILING_8K",
    "10-K": "FILING_10K",
    "10-Q": "FILING_10Q",
    "4": "INSIDER_FORM4",
    "8-K/A": "FILING_8K",
    "10-K/A": "FILING_10K",
    "10-Q/A": "FILING_10Q",
    "4/A": "INSIDER_FORM4",
}
_TIMESTAMP = re.compile(
    r"([0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2})"
    r"(?:\.([0-9]{1,9}))?(Z|[+-][0-9]{2}:[0-9]{2})"
)


def exact_ns(value: Any) -> int:
    """Timezone-required ISO timestamp, preserving up to nine fractional digits."""
    match = _TIMESTAMP.fullmatch(value) if isinstance(value, str) else None
    if match is None:
        raise ValueError("SEC timestamp requires an exact ISO datetime with timezone")
    whole, fraction, zone = match.groups()
    instant = datetime.fromisoformat(whole + zone.replace("Z", "+00:00"))
    delta = instant.astimezone(UTC) - datetime(1970, 1, 1, tzinfo=UTC)
    result = (delta.days * 86400 + delta.seconds) * 1_000_000_000
    result += int((fraction or "").ljust(9, "0"))
    if not -(2**63) <= result < 2**63:
        raise ValueError("SEC timestamp exceeds Int64")
    return result


def filing_day(value: Any) -> str:
    if not isinstance(value, str):
        raise ValueError("SEC filingDate must be ISO text")
    day = value if len(value) == 10 else value[:10]
    if not re.fullmatch(r"[0-9]{4}-[0-9]{2}-[0-9]{2}", day):
        raise ValueError("SEC filingDate must be an ISO date")
    date.fromisoformat(day)
    if len(value) != 10:
        exact_ns(value)
    return day


def filing_records(body: dict[str, Any]) -> list[dict[str, Any]]:
    filings = body.get("filings")
    recent = filings.get("recent") if isinstance(filings, dict) else None
    required = {"accessionNumber", "filingDate", "acceptanceDateTime", "form", "items"}
    if not isinstance(recent, dict) or not required <= recent.keys():
        raise ValueError("SEC filings.recent is missing required arrays")
    if any(not isinstance(values, list) for values in recent.values()):
        raise ValueError("SEC filings.recent fields must be arrays")
    size = len(recent["accessionNumber"])
    if any(len(values) != size for values in recent.values()):
        raise ValueError("SEC filings.recent arrays have unequal lengths")
    return [{key: values[index] for key, values in recent.items()} for index in range(size)]


#: Provider the US symbol master registers SEC CIK windows under (`stock-migrate symbols us-history`).
CIK_PROVIDER = "sec"


@dataclass
class NormalizedEvents:
    rows: list[dict[str, Any]] = field(default_factory=list)
    source_revisions: list[str] = field(default_factory=list)
    unmapped_forms: dict[str, int] = field(default_factory=dict)
    unresolved_symbols: list[str] = field(default_factory=list)
    unresolved_rows: int = 0
    excluded_since_rows: int = 0
    linked_amendments: int = 0
    #: 공시 시각의 CIK 창으로 판정한 행 · CIK 창이 없어 오늘의 티커 배열로 판정한 행(DAT-30 — 이력 승격 뒤엔 0 에 가까워야).
    resolved_by_cik: int = 0
    resolved_by_tickers: int = 0

    @property
    def unmapped_count(self) -> int:
        return sum(self.unmapped_forms.values())

    @property
    def degraded_rows(self) -> int:
        return sum(row["quality"] == "DEGRADED" for row in self.rows)


class SecEventsProvider:
    provider_id = "sec_edgar"
    version = "1.0.0"

    def __init__(
        self,
        client: httpx.Client,
        *,
        cik: str | int,
        symbol_master: str | None = None,
        user_agent_env: str = "SEC_USER_AGENT",
        since: str | None = None,
        now_ns: Callable[[], int] = time.time_ns,
    ) -> None:
        user_agent = os.environ.get(user_agent_env, "")
        if not user_agent.strip() or "\n" in user_agent or "\r" in user_agent:
            raise ProviderError("SEC User-Agent environment variable is missing or invalid")
        if not re.fullmatch(r"[0-9]{1,10}", str(cik)) or int(cik) == 0:
            raise ProviderError("CIK must contain one to ten digits and be positive")
        if since is not None and (len(since) != 10 or filing_day(since) != since):
            raise ValueError("--since must be YYYY-MM-DD")
        self.cik = int(cik)
        self.symbol_master = symbol_master
        self.since = since
        self._user_agent = user_agent
        self._client = client
        self._now_ns = now_ns
        self.endpoint = f"CIK{self.cik:010d}.json"

    def fetch(self, request: RawRequest) -> RawBatch:
        if request.market != "US":
            raise ProviderError("SEC requires market US")
        try:
            response = self._client.get(
                BASE_URL + self.endpoint,
                headers={"User-Agent": self._user_agent},
                timeout=30.0,
            )
        except (httpx.HTTPError, ValueError):
            raise ProviderError("SEC HTTP transport failed") from None
        completed = self._now_ns()
        if response.status_code != 200:
            raise ProviderError(f"SEC HTTP status {response.status_code}")
        try:
            body = response.json()
        except ValueError:
            raise ProviderError("SEC returned invalid JSON") from None
        if not isinstance(body, dict) or str(body.get("cik", "")).lstrip("0") != str(self.cik):
            raise ProviderError("SEC response CIK does not match request")
        filing_records(body)
        payload = RawPayload(
            self.endpoint,
            {"cik": str(self.cik)},
            body,
            hashlib.sha256(response.content).hexdigest(),
            completed,
        )
        return RawBatch(self.provider_id, self.version, request, (payload,))

    def normalize(self, raw: RawBatch) -> list[dict[str, Any]]:
        return self.normalize_report(raw).rows

    def normalize_report(self, raw: RawBatch) -> NormalizedEvents:
        if (raw.provider_id, raw.version, raw.request.market) != (
            self.provider_id,
            self.version,
            "US",
        ):
            raise ValueError("SEC raw batch provider/version/market mismatch")
        report = NormalizedEvents()
        seen: dict[tuple[str, str, str], dict[str, Any]] = {}
        for payload in raw.payloads:
            if payload.endpoint != self.endpoint or dict(payload.params) != {"cik": str(self.cik)}:
                raise ValueError("SEC payload request mismatch")
            report.source_revisions.append(f"sec:submissions:{self.cik}:{payload.sha256}")
            records = []
            for record in filing_records(dict(payload.body)):
                if self.since and filing_day(record["filingDate"]) < self.since:
                    report.excluded_since_rows += 1
                    continue
                records.append(record)
            tickers = payload.body.get("tickers")
            if not isinstance(tickers, list) or any(
                not isinstance(ticker, str) or not ticker.strip() for ticker in tickers
            ):
                raise ValueError("SEC tickers must be an array of nonblank strings")
            resolved: dict[int, str | None] = {}
            for record in records:
                form = record["form"]
                if not isinstance(form, str) or not form.strip():
                    raise ValueError("SEC form must be nonblank text")
                if form not in FORM_KINDS:
                    report.unmapped_forms[form] = report.unmapped_forms.get(form, 0) + 1
                    continue
                accession = record["accessionNumber"]
                if not isinstance(accession, str) or not accession.strip():
                    raise ValueError("SEC accessionNumber must be nonblank text")
                if not isinstance(record["items"], str):
                    raise ValueError("SEC items must be text")
                available = exact_ns(record["acceptanceDateTime"])
                if available > payload.fetched_at_ns:
                    raise ValueError("SEC acceptanceDateTime is after ingestion")
                filing_day(record["filingDate"])
                occurred = (
                    None if len(record["filingDate"]) == 10 else exact_ns(record["filingDate"])
                )
                if occurred is not None and occurred > available:
                    raise ValueError("SEC filingDate time is after acceptance")
                if available not in resolved:
                    resolved[available] = self._resolve(tickers, available, report)
                instrument = resolved[available]
                if instrument is None:
                    report.unresolved_rows += 1
                    continue
                # An amendment is its own filing (its own accession, revision 0): the original it
                # amends goes in the payload as ``amends`` — ``supersedes`` is the revision lineage of
                # one logical fact (Rust ``validate_revision``: revision 0 supersedes nothing). Putting
                # the original's accession there made the whole batch refuse to commit (2026-10-20
                # 22:35 on: every runner_inputs disclosures_us run exit 3, no sec_fetch_receipts, every
                # US candidate held DATA_NOT_READY DISCLOSURE_UNKNOWN).
                amends = None
                if form.endswith("/A"):
                    # A matching report period is evidence; proximity alone is not.
                    originals = {
                        candidate["accessionNumber"]
                        for candidate in records
                        if candidate["form"] == form[:-2]
                        and record.get("reportDate")
                        and candidate.get("reportDate") == record["reportDate"]
                        and exact_ns(candidate["acceptanceDateTime"]) < available
                    }
                    if len(originals) == 1:
                        amends = originals.pop()
                        report.linked_amendments += 1
                stored = record if amends is None else {**record, "amends": amends}
                encoded = json.dumps(stored, sort_keys=True, separators=(",", ":"))
                kind = FORM_KINDS[form]
                row = {
                    "event_id": f"sec_edgar:{accession}:{kind}:0",
                    "instrument_id": instrument,
                    "source_id": self.provider_id,
                    "source_event_id": accession,
                    "event_kind": kind,
                    "source_event_kind": form + (":" + record["items"] if record["items"] else ""),
                    "occurred_at_ns": occurred,
                    "available_at_ns": available,
                    "available_date": None,
                    "availability_policy": "EXACT",
                    "ingested_at_ns": payload.fetched_at_ns,
                    "revision": 0,
                    "supersedes": None,
                    "payload_json": encoded,
                    "payload_sha256": hashlib.sha256(encoded.encode("utf-8")).hexdigest(),
                    "quality": "DEGRADED"
                    if form.endswith("/A") and amends is None
                    else "HEALTHY",
                }
                key = (self.provider_id, accession, kind)
                if key in seen:
                    if seen[key] != row:
                        raise ValueError("SEC duplicate event identity has conflicting content")
                    continue
                seen[key] = row
                report.rows.append(row)
        report.source_revisions = sorted(set(report.source_revisions))
        report.unresolved_symbols = sorted(set(report.unresolved_symbols))
        return report

    def _resolve(self, tickers: list[str], at_ns: int, report: NormalizedEvents) -> str | None:
        """공시 한 건의 종목 — 접수 시각의 **CIK** 로 먼저(SEC 제출자 = 발행자, 원장 `SEC_CIK` 별칭, DAT-30).

        CIK 가 그 순간 증권 하나를 덮으면 그것. 여럿(보통주·종류주)이면 그 순간의 티커로 가른 하나만. CIK 창이 없으면
        (원장이 아직 모르는 발행자, 이력 승격 전) 티커 배열 경로 — 제출자의 **오늘** 티커를 접수 시각에 물으므로 개명·
        재사용 티커에는 틀릴 수 있어 따로 센다(``resolved_by_tickers``).
        """
        if not self.symbol_master:
            report.unresolved_symbols.append("SEC issuer: missing symbol master")
            return None
        by_cik = self._by_cik(at_ns)
        if len(by_cik) == 1:
            report.resolved_by_cik += 1
            return by_cik[0]
        if not tickers:
            report.unresolved_symbols.append("SEC issuer: no CIK window and no tickers")
            return None
        verdicts = stockcore.symbol_resolve(
            self.symbol_master, "US", tickers, provider=self.provider_id, at_ns=at_ns
        )
        ids = set()
        unresolved = len(verdicts) != len(tickers)
        for verdict in verdicts:
            instrument = verdict.get("instrument_id")
            if verdict.get("status") != "RESOLVED":
                report.unresolved_symbols.append(
                    f"{verdict.get('symbol', '?')}:{verdict.get('status', 'MISSING')}"
                )
                unresolved = True
            elif not isinstance(instrument, str) or not re.fullmatch(r"US-[0-9]{9}", instrument):
                raise ValueError("SEC symbol master returned a noncanonical US ID")
            else:
                ids.add(instrument)
        if by_cik:
            # Several classes of one filer: the tickers pick the class, inside the CIK's set only.
            ids &= set(by_cik)
            unresolved = len(ids) != 1
        if unresolved or len(ids) != 1:
            report.unresolved_symbols.append("SEC issuer: unresolved or ambiguous instrument")
            return None
        if by_cik:
            report.resolved_by_cik += 1
        else:
            report.resolved_by_tickers += 1
        return ids.pop()

    def _by_cik(self, at_ns: int) -> list[str]:
        """``SEC_CIK`` 창이 ``at_ns`` 에 덮은 종목들(바인딩이 없는 구 wheel 이면 빈 목록 → 티커 경로)."""
        lookup = getattr(stockcore, "symbol_issuer_instruments", None)
        if lookup is None:
            return []
        [answer] = lookup(
            self.symbol_master, "US", "SEC_CIK", [f"{self.cik:010d}"], provider=CIK_PROVIDER, at_ns=at_ns
        )
        found = [str(i) for i in answer.get("instruments") or []]
        if any(not re.fullmatch(r"US-[0-9]{9}", i) for i in found):
            raise ValueError("SEC symbol master returned a noncanonical US ID")
        return found
