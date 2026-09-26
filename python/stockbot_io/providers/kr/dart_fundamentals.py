"""DART fundamentals.v1 adapter; amounts are exact integer KRW.

Calendar-year issuers only: FY Jan-Dec, H Jan-Jun, Q1 Jan-Mar, Q3 Jul-Sep.
Income uses thstrm_amount (current period, never thstrm_add_amount/YTD).
Balance-sheet facts are instants: fiscal_start=None. A supplied thstrm_dt
must agree with this rule; non-calendar fiscal periods are refused.

Only consolidated (CFS) statements are supported: v1 has no consolidation
dimension, so mixing OFS and CFS would alias different facts.

LIMITATION: fnlttSinglAcnt's documented response omits account_id/rcept_dt.
Both must be supplied by a verified upstream enrichment before normalization;
this slice refuses their absence, never infers taxonomy or dates from receipt IDs.
The synthetic fixture explicitly includes these enrichment fields.
"""

from __future__ import annotations

import re
import time
from collections.abc import Callable
from dataclasses import dataclass, field
from datetime import date, datetime
from typing import Any
from zoneinfo import ZoneInfo

import httpx
import stockcore

from ..base import (
    ProviderError,
    RawBatch,
    RawPayload,
    RawRequest,
    as_text,
    payload_sha256,
    require_rows,
)

ENDPOINT = "fnlttSinglAcnt"
#: DART 접수일(`rcept_dt`)의 달력 — 한국 날짜.
_KST = ZoneInfo("Asia/Seoul")
BASE_URL = "https://opendart.fss.or.kr/api/"
METRICS = {
    "매출액": "REVENUE",
    "영업이익": "OPERATING_INCOME",
    "당기순이익": "NET_INCOME",
    "자산총계": "TOTAL_ASSETS",
    "부채총계": "TOTAL_LIABILITIES",
    "자본총계": "TOTAL_EQUITY",
}
PERIODS = {
    "11011": ("FY", "01-01", "12-31"),
    "11012": ("H", "01-01", "06-30"),
    "11013": ("Q", "01-01", "03-31"),
    "11014": ("Q", "07-01", "09-30"),
}
# Must match stock_domain::canonical::fundamentals_logical_key, which excludes filing ID.
LOGICAL_COLUMNS = (
    "instrument_id",
    "source_id",
    "metric_id",
    "fiscal_start",
    "fiscal_end",
    "fiscal_kind",
    "unit",
)


def logical_key(row: dict[str, Any]) -> tuple[Any, ...]:
    return tuple(row[key] for key in LOGICAL_COLUMNS)


def fact_id(row: dict[str, Any]) -> str:
    """Immutable identity: source identity/content and canonical revision."""
    identity = {key: row[key] for key in LOGICAL_COLUMNS}
    for key in ("source_filing_id", "source_metric_id", "source_revision", "revision"):
        identity[key] = row[key]
    return f"dart:fact:{payload_sha256(identity)}"


@dataclass
class NormalizedFundamentals:
    rows: list[dict[str, Any]] = field(default_factory=list)
    unmapped_accounts: dict[str, int] = field(default_factory=dict)
    excluded_ofs_rows: int = 0

    @property
    def unmapped_count(self) -> int:
        return sum(self.unmapped_accounts.values())

    @property
    def degraded_rows(self) -> int:
        return sum(row["quality"] == "DEGRADED" for row in self.rows)


class DartFundamentalsProvider:
    """One request, one company/report; canonical IDs are mandatory."""

    provider_id = "dart_openapi"
    version = "1.0.0"

    def __init__(
        self,
        api_key: str,
        client: httpx.Client,
        *,
        corp_code: str,
        bsns_year: str,
        reprt_code: str,
        symbol_master: str,
        symbol_provider: str = "kis",
        now_ns: Callable[[], int] = time.time_ns,
    ) -> None:
        if not api_key:
            raise ProviderError("DART API key is missing")
        if not symbol_master:
            raise ProviderError("--symbol-master is required for canonical IDs")
        if not re.fullmatch(r"[0-9]{8}", corp_code):
            raise ProviderError("corp_code must contain eight digits")
        if not re.fullmatch(r"[0-9]{4}", str(bsns_year)) or int(bsns_year) < 2015:
            raise ProviderError("bsns_year must be a four-digit year >= 2015")
        if reprt_code not in PERIODS:
            raise ProviderError("unsupported reprt_code")
        self._api_key = api_key
        self._client = client
        self.params = {
            "corp_code": corp_code,
            "bsns_year": str(bsns_year),
            "reprt_code": reprt_code,
        }
        self.symbol_master = symbol_master
        self.symbol_provider = symbol_provider
        self._now_ns = now_ns

    def fetch(self, request: RawRequest) -> RawBatch:
        if request.market != "KR":
            raise ProviderError("DART requires market KR")
        try:
            response = self._client.get(
                BASE_URL + ENDPOINT + ".json",
                params={**self.params, "crtfc_key": self._api_key},
                timeout=30.0,
            )
        except httpx.HTTPError:
            # httpx exception strings contain the URL, including the secret query parameter.
            raise ProviderError("DART HTTP transport failed") from None
        completed = int(self._now_ns())
        if response.status_code != 200:
            raise ProviderError(f"DART HTTP status {response.status_code}")
        try:
            body = response.json()
        except ValueError:
            raise ProviderError("DART returned invalid JSON") from None
        if not isinstance(body, dict) or body.get("status") != "000":
            # Never echo the provider's free-form message (it may echo a credential).
            raise ProviderError("DART response status is not success")
        require_rows(body.get("list"), ENDPOINT)
        payload = RawPayload(ENDPOINT, self.params, body, payload_sha256(body), completed)
        return RawBatch(self.provider_id, self.version, request, (payload,))

    def normalize(self, raw: RawBatch) -> list[dict[str, Any]]:
        return self.normalize_report(raw).rows

    def normalize_report(self, raw: RawBatch) -> NormalizedFundamentals:
        if raw.provider_id != self.provider_id or raw.version != self.version:
            raise ValueError("DART raw batch provider/version mismatch")
        report = NormalizedFundamentals()
        resolved: dict[tuple[str, int], str] = {}
        seen: set[tuple[Any, ...]] = set()
        for payload in raw.payloads:
            if dict(payload.params) != self.params or payload.endpoint != ENDPOINT:
                raise ValueError("DART payload request mismatch")
            year = int(self.params["bsns_year"])
            code = self.params["reprt_code"]
            kind, start, end = PERIODS[code]
            revision = f"dart:{ENDPOINT}:{self.params['corp_code']}:{year}:{code}:{payload.sha256}"
            for index, source in enumerate(require_rows(payload.body.get("list"), ENDPOINT)):
                where = f"DART rows[{index}]"
                name = as_text(source.get("account_nm"))
                if name not in METRICS:
                    report.unmapped_accounts[name] = report.unmapped_accounts.get(name, 0) + 1
                    continue
                if source.get("fs_div") == "OFS":
                    report.excluded_ofs_rows += 1
                    continue
                required = ("account_id", "rcept_dt", "rcept_no", "stock_code", "fs_div", "sj_div")
                for key in required:
                    if not as_text(source.get(key)):
                        raise ValueError(
                            f"{where}: missing {key}; verified source enrichment required"
                        )
                    if not isinstance(source[key], str):
                        raise ValueError(f"{where}: {key} must be text")
                if source["fs_div"] != "CFS" or source["sj_div"] not in ("BS", "IS", "CIS"):
                    raise ValueError(f"{where}: unsupported statement basis")
                for key, expected in self.params.items():
                    if as_text(source.get(key)) and as_text(source[key]) != expected:
                        raise ValueError(f"{where}: {key} does not match request")
                if as_text(source.get("currency")) not in ("", "KRW"):
                    raise ValueError(f"{where}: currency must be KRW")
                receipt = as_text(source["rcept_dt"])
                if not re.fullmatch(r"[0-9]{8}|[0-9]{4}-[0-9]{2}-[0-9]{2}", receipt):
                    raise ValueError(f"{where}: invalid rcept_dt")
                available = date.fromisoformat(receipt).isoformat()
                # rcept_dt 는 한국 날짜다. 수신 시각도 한국 날짜로 읽어야 00:00~09:00 KST 수신분이
                # UTC 전날로 떨어져 오늘 접수 공시를 "수신 뒤 공개"로 거부하지 않는다(B-0026/B-0028).
                ingest_day = (
                    datetime.fromtimestamp(payload.fetched_at_ns // 1_000_000_000, _KST)
                    .date()
                    .isoformat()
                )
                if available > ingest_day:
                    raise ValueError(f"{where}: rcept_dt is after ingestion")
                amount = as_text(source.get("thstrm_amount"))
                if not re.fullmatch(r"[+-]?(?:[0-9]+|[0-9]{1,3}(?:,[0-9]{3})+)", amount):
                    raise ValueError(f"{where}: thstrm_amount must be integer KRW")
                value = int(amount.replace(",", ""))
                if not -(2**63) <= value < 2**63:
                    raise ValueError(f"{where}: amount exceeds Int64")
                fiscal_start = None if source["sj_div"] == "BS" else f"{year}-{start}"
                fiscal_end = f"{year}-{end}"
                period_text = as_text(source.get("thstrm_dt"))
                if period_text:
                    dates = re.findall(r"[0-9]{4}[.-][0-9]{2}[.-][0-9]{2}", period_text)
                    dates = [date.fromisoformat(day.replace(".", "-")).isoformat() for day in dates]
                    expected = [fiscal_end] if fiscal_start is None else [fiscal_start, fiscal_end]
                    if dates != expected:
                        raise ValueError(f"{where}: thstrm_dt differs from calendar report period")
                symbol = as_text(source["stock_code"])
                # Resolve source ticker at the real fetch instant; never manufacture a receipt time.
                cache_key = (symbol, payload.fetched_at_ns)
                if cache_key not in resolved:
                    verdicts = stockcore.symbol_resolve(
                        self.symbol_master,
                        "KR",
                        [symbol],
                        provider=self.symbol_provider,
                        at_ns=payload.fetched_at_ns,
                    )
                    if len(verdicts) != 1 or verdicts[0]["status"] != "RESOLVED":
                        raise ValueError(f"{where}: symbol master did not resolve stock_code")
                    instrument = verdicts[0]["instrument_id"]
                    if not isinstance(instrument, str) or not re.fullmatch(
                        r"KR-[0-9]{9}", instrument
                    ):
                        raise ValueError(f"{where}: symbol master returned a noncanonical ID")
                    resolved[cache_key] = instrument
                row = {
                    "fact_id": "",
                    "instrument_id": resolved[cache_key],
                    "fiscal_start": fiscal_start,
                    "fiscal_end": fiscal_end,
                    "fiscal_kind": kind,
                    "metric_id": METRICS[name],
                    "source_metric_id": source["account_id"],
                    "value_raw": value,
                    "value_scale": 0,
                    "unit": "KRW",
                    "currency": "KRW",
                    "source_id": self.provider_id,
                    "source_revision": revision,
                    "occurred_at_ns": None,
                    "available_at_ns": None,
                    "available_date": available,
                    "availability_policy": "NEXT_SESSION",
                    "ingested_at_ns": payload.fetched_at_ns,
                    "quality": "HEALTHY" if period_text and source.get("currency") else "DEGRADED",
                    "revision": 0,
                    "supersedes": None,
                    "source_filing_id": as_text(source["rcept_no"]),
                    "source_form": code,
                    "source_fy": year,
                    "source_fp": code,
                }
                row["fact_id"] = fact_id(row)
                key = logical_key(row)
                if key in seen:
                    raise ValueError(
                        f"{where}: duplicate logical metric (ambiguous account mapping)"
                    )
                seen.add(key)
                report.rows.append(row)
        return report
