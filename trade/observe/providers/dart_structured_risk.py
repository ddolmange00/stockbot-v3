"""Point-in-time OpenDART structured disclosure risk facts.

The generic ``list.json`` title feed is useful for recall, but it cannot prove an
auditor's opinion or the contents of default/bankruptcy/suspension/dissolution
events.  This module reads the corresponding structured endpoints, preserves the
request identity in the cache, and returns an explicit COMPLETE/PARTIAL receipt.
"""
from __future__ import annotations

import hashlib
import re
from collections.abc import Callable, Mapping, Sequence
from dataclasses import dataclass, field
from pathlib import Path

from trade.shared.utils.atomic_json import JsonStateRead, read_json_state, write_json
from trade.strategy.signals.fundamentals.dart_disclosure import DisclosureRecord

_BASE_URL = "https://opendart.fss.or.kr/api"
_STATUS_OK = "000"
_STATUS_NO_DATA = "013"

AUDIT_OPINION_ENDPOINT = "accnutAdtorNmNdAdtOpinion"
HARD_EVENT_ENDPOINTS = ("dfOcr", "ctrcvsBgrq", "bsnSp", "dsRsOcr")

_PERIODIC_RE = re.compile(
    r"(?P<kind>사업|반기|분기)보고서\s*\(\s*(?P<year>\d{4})\.(?P<month>\d{2})\s*\)"
)
_REPORT_CODES = {
    ("사업", "12"): "11011",
    ("반기", "06"): "11012",
    ("분기", "03"): "11013",
    ("분기", "09"): "11014",
}

_EVENT_SPECS: dict[str, tuple[str, str, tuple[tuple[str, str], ...]]] = {
    "dfOcr": (
        "default_occurrence", "채무불이행 발생",
        (("df_cn", "내용"), ("df_amt", "금액"), ("df_bnk", "금융기관"),
         ("dfd", "발생일"), ("df_rs", "사유")),
    ),
    "ctrcvsBgrq": (
        "bankruptcy_receivership", "회생·파산 신청",
        (("apcnt", "신청인"), ("cpct", "관할법원"), ("rq_rs", "신청사유"),
         ("rqd", "신청일"), ("ft_ctp_sc", "향후대책")),
    ),
    "bsnSp": (
        "business_suspension", "영업정지",
        (("bsnsp_rm", "영업정지분야"), ("bsnsp_amt", "영업정지금액"),
         ("sl_vs", "매출액대비"), ("bsnsp_cn", "영향"),
         ("bsnsp_rs", "사유"), ("ft_ctp", "향후대책"), ("bsnspd", "정지일")),
    ),
    "dsRsOcr": (
        "dissolution", "해산사유 발생",
        (("ds_rs", "해산사유"), ("ds_rsd", "발생일")),
    ),
}


class DartStructuredApiError(RuntimeError):
    """A structured endpoint failed; never reinterpret this as a clean result."""


@dataclass(frozen=True)
class PeriodicReportRef:
    receipt_no: str
    filed_date: str
    business_year: str
    report_code: str
    report_name: str


@dataclass(frozen=True)
class DartStructuredRiskFact:
    endpoint: str
    receipt_no: str
    filed_date: str
    category: str
    title: str
    risk_level: str
    severity: int
    block_entry: bool
    summary: str
    filing_items: tuple[str, ...] = field(default_factory=tuple)


@dataclass(frozen=True)
class DartStructuredRiskLoad:
    facts: tuple[DartStructuredRiskFact, ...]
    source_statuses: tuple[tuple[str, str], ...]
    errors: tuple[str, ...] = field(default_factory=tuple)

    @property
    def evaluation_status(self) -> str:
        statuses = dict(self.source_statuses)
        audit = statuses.get(AUDIT_OPINION_ENDPOINT)
        other_ok = all(
            status in {"OK", "NO_DATA"}
            for endpoint, status in self.source_statuses
            if endpoint != AUDIT_OPINION_ENDPOINT
        )
        return "COMPLETE" if audit == "OK" and other_ok else "PARTIAL"

    @property
    def coverage(self) -> float:
        if not self.source_statuses:
            return 0.0
        usable = sum(
            status == "OK" if endpoint == AUDIT_OPINION_ENDPOINT
            else status in {"OK", "NO_DATA"}
            for endpoint, status in self.source_statuses
        )
        return usable / len(self.source_statuses)


def latest_periodic_report(
    records: Sequence[DisclosureRecord], *, as_of: str,
) -> PeriodicReportRef | None:
    """Return the latest PIT-valid annual/half/quarter report represented by list.json."""
    rows: list[PeriodicReportRef] = []
    for record in records:
        if (
            len(record.rcept_no) != 14 or not record.rcept_no.isdigit()
            or len(record.rcept_dt) != 8 or not record.rcept_dt.isdigit()
            or record.rcept_dt > as_of
        ):
            continue
        match = _PERIODIC_RE.search(record.report_nm)
        if match is None:
            continue
        report_code = _REPORT_CODES.get((match.group("kind"), match.group("month")))
        if report_code is None:
            continue
        rows.append(PeriodicReportRef(
            receipt_no=record.rcept_no,
            filed_date=record.rcept_dt,
            business_year=match.group("year"),
            report_code=report_code,
            report_name=record.report_nm,
        ))
    return max(rows, key=lambda row: (row.filed_date, row.receipt_no)) if rows else None


def _request_payload(
    get_json: Callable[[str, dict[str, str]], dict],
    api_key: str,
    endpoint: str,
    params: Mapping[str, str],
    *,
    cache_dir: str | Path | None,
) -> tuple[list[dict], str]:
    request = {str(key): str(value) for key, value in sorted(params.items())}
    cache_path: Path | None = None
    payload: object = None
    if cache_dir is not None:
        digest = hashlib.sha256(
            f"{endpoint}|{request}".encode()
        ).hexdigest()[:24]
        cache_path = Path(cache_dir) / f"structured_{endpoint}_{digest}.json"
        cached = read_json_state(cache_path)
        if (
            cached is not JsonStateRead.MISSING
            and cached is not JsonStateRead.UNREADABLE
            and isinstance(cached, dict)
            and cached.get("endpoint") == endpoint
            and cached.get("request") == request
            and isinstance(cached.get("payload"), dict)
        ):
            payload = cached["payload"]
    if payload is None:
        payload = get_json(
            f"{_BASE_URL}/{endpoint}.json",
            {"crtfc_key": api_key, **request},
        )
        if not isinstance(payload, dict):
            raise DartStructuredApiError(f"{endpoint}: payload is not an object")
        if cache_path is not None:
            write_json(cache_path, {
                "endpoint": endpoint, "request": request, "payload": payload,
            })
    status = payload.get("status")
    if status == _STATUS_NO_DATA:
        return [], "NO_DATA"
    if status != _STATUS_OK:
        raise DartStructuredApiError(f"{endpoint}: DART status={status}")
    rows = payload.get("list")
    if not isinstance(rows, list):
        raise DartStructuredApiError(f"{endpoint}: status=000 without list")
    return [row for row in rows if isinstance(row, dict)], "OK"


def _valid_receipt(value: object, *, fallback: str = "") -> str:
    text = str(value or "").strip()
    if len(text) == 14 and text.isdigit():
        return text
    return fallback if len(fallback) == 14 and fallback.isdigit() else ""


def _bounded(value: object, *, limit: int = 180) -> str:
    text = re.sub(r"\s+", " ", str(value or "")).strip()
    return text if len(text) <= limit else text[:limit - 1].rstrip() + "…"


def _audit_facts(
    rows: Sequence[Mapping[str, object]], report: PeriodicReportRef, *, as_of: str,
) -> tuple[DartStructuredRiskFact, ...]:
    facts: list[DartStructuredRiskFact] = []
    for row in rows:
        if str(row.get("bsns_year") or report.business_year) != report.business_year:
            continue
        receipt = _valid_receipt(row.get("rcept_no"), fallback=report.receipt_no)
        filed_date = receipt[:8] if receipt else report.filed_date
        if not receipt or filed_date > as_of:
            continue
        opinion = _bounded(row.get("adt_opinion"))
        auditor = _bounded(row.get("adtor"))
        normalized = re.sub(r"\s+", "", opinion)
        if "의견거절" in normalized or "부적정" in normalized:
            severity, risk, block = -100, "CRITICAL", True
        elif "한정" in normalized:
            severity, risk, block = -80, "CRITICAL", True
        elif "적정" in normalized:
            severity, risk, block = 0, "INFO", False
        else:
            severity, risk, block = -40, "CAUTION", False
        details = []
        for field_name, label in (
            ("adt_reprt_spcmnt_matter", "감사보고서 특기사항"),
            ("emphs_matter", "강조사항"),
            ("core_adt_matter", "핵심감사사항"),
        ):
            value = _bounded(row.get(field_name), limit=220)
            if value:
                details.append(f"{label}: {value}")
        summary = f"감사의견: {opinion or '미표기'}"
        if auditor:
            summary += f" / 감사인: {auditor}"
        if details:
            summary += " / " + " / ".join(details)
        facts.append(DartStructuredRiskFact(
            endpoint=AUDIT_OPINION_ENDPOINT,
            receipt_no=receipt,
            filed_date=filed_date,
            category="audit_opinion",
            title=f"{report.report_name} 감사의견",
            risk_level=risk,
            severity=severity,
            block_entry=block,
            summary=summary[:900],
            filing_items=(
                f"structured_endpoint:{AUDIT_OPINION_ENDPOINT}",
                f"audit_opinion:{opinion or 'UNKNOWN'}",
                *(("deterministic_block:audit_opinion",) if block else ()),
            ),
        ))
    return tuple(facts)


def _event_facts(
    endpoint: str,
    rows: Sequence[Mapping[str, object]],
    *,
    begin: str,
    as_of: str,
) -> tuple[DartStructuredRiskFact, ...]:
    category, title, fields = _EVENT_SPECS[endpoint]
    facts: list[DartStructuredRiskFact] = []
    for row in rows:
        receipt = _valid_receipt(row.get("rcept_no"))
        filed_date = receipt[:8] if receipt else ""
        if not receipt or not begin <= filed_date <= as_of:
            continue
        parts = [
            f"{label}: {value}"
            for key, label in fields
            if (value := _bounded(row.get(key), limit=220))
        ]
        summary = " / ".join(parts) or f"{title} 구조화 공시(상세 필드 미표기)"
        facts.append(DartStructuredRiskFact(
            endpoint=endpoint,
            receipt_no=receipt,
            filed_date=filed_date,
            category=category,
            title=title,
            risk_level="CRITICAL",
            severity=-95,
            block_entry=True,
            summary=summary[:900],
            filing_items=(
                f"structured_endpoint:{endpoint}",
                f"deterministic_block:{category}",
            ),
        ))
    return tuple(facts)


def load_dart_structured_risk(
    get_json: Callable[[str, dict[str, str]], dict],
    api_key: str,
    corp_code: str,
    records: Sequence[DisclosureRecord],
    *,
    begin: str,
    as_of: str,
    include_events: bool,
    cache_dir: str | Path | None = None,
) -> DartStructuredRiskLoad:
    """Load the latest audit state and, for deep analysis, four hard-event endpoints."""
    if len(corp_code) != 8 or not corp_code.isdigit():
        raise ValueError("corp_code must be eight digits")
    # 감사 hard gate의 제도 기준은 최근 *사업연도* 의견이다. 반기/분기 보고서가 더 최근이어도
    # 그것 때문에 annual opinion을 가리면 안 된다. 사업보고서가 전혀 없는 신규 상장사만 최신
    # 반기/분기를 보조 조회하고 그 사실은 endpoint 결과로 정직하게 판정한다.
    annual_records = tuple(
        record for record in records
        if (match := _PERIODIC_RE.search(record.report_nm)) is not None
        and match.group("kind") == "사업"
    )
    report = (
        latest_periodic_report(annual_records, as_of=as_of)
        or latest_periodic_report(records, as_of=as_of)
    )
    statuses: list[tuple[str, str]] = []
    errors: list[str] = []
    facts: list[DartStructuredRiskFact] = []
    if report is None:
        statuses.append((AUDIT_OPINION_ENDPOINT, "UNAVAILABLE"))
        errors.append("latest_periodic_report_not_found")
    else:
        try:
            rows, status = _request_payload(
                get_json, api_key, AUDIT_OPINION_ENDPOINT,
                {"corp_code": corp_code, "bsns_year": report.business_year,
                 "reprt_code": report.report_code},
                cache_dir=cache_dir,
            )
            audit = _audit_facts(rows, report, as_of=as_of)
            if status == "OK" and not audit:
                status = "UNAVAILABLE"
                errors.append("audit_opinion_rows_unusable")
            statuses.append((AUDIT_OPINION_ENDPOINT, status))
            facts.extend(audit)
        except Exception as exc:
            statuses.append((AUDIT_OPINION_ENDPOINT, "ERROR"))
            errors.append(f"{AUDIT_OPINION_ENDPOINT}:{type(exc).__name__}:{exc}"[:300])
    if include_events:
        for endpoint in HARD_EVENT_ENDPOINTS:
            try:
                rows, status = _request_payload(
                    get_json, api_key, endpoint,
                    {"corp_code": corp_code, "bgn_de": begin, "end_de": as_of},
                    cache_dir=cache_dir,
                )
                statuses.append((endpoint, status))
                facts.extend(_event_facts(endpoint, rows, begin=begin, as_of=as_of))
            except Exception as exc:
                statuses.append((endpoint, "ERROR"))
                errors.append(f"{endpoint}:{type(exc).__name__}:{exc}"[:300])
    facts.sort(key=lambda fact: (fact.filed_date, fact.receipt_no, fact.endpoint), reverse=True)
    return DartStructuredRiskLoad(
        facts=tuple(facts), source_statuses=tuple(statuses), errors=tuple(errors),
    )


__all__ = [
    "AUDIT_OPINION_ENDPOINT", "HARD_EVENT_ENDPOINTS", "DartStructuredApiError",
    "DartStructuredRiskFact", "DartStructuredRiskLoad", "PeriodicReportRef",
    "latest_periodic_report", "load_dart_structured_risk",
]
