"""No-key official sector adapters: ClinicalTrials.gov, openFDA and USAspending."""
from __future__ import annotations

import hashlib
import json
import re
from collections.abc import Callable
from datetime import UTC, datetime, timedelta
from typing import Any
from urllib.parse import urlencode
from urllib.request import Request, urlopen

import httpx

from stockbot.shared.contracts.us_research import (
    UsResearchComponent,
    UsResearchMetric,
    UsResearchRecord,
)

GetJson = Callable[[str, dict[str, str]], object]
PostJson = Callable[[str, dict[str, Any]], object]
_CT_URL = "https://clinicaltrials.gov/api/v2/studies"
_FDA_URL = "https://api.fda.gov/drug/drugsfda.json"
_SPENDING_URL = "https://api.usaspending.gov/api/v2/search/spending_by_award/"
_HEALTH_WORDS = ("health", "biotech", "biotechnology", "pharma", "pharmaceutical", "therapeutic", "medical")
_FEDERAL_WORDS = ("aerospace", "defense", "defence", "industrial", "government", "contractor")
_USER_AGENT = "Mozilla/5.0 (compatible; STOCKBOT/3.0; +mailto:ddolmange00@gmail.com)"


def _default_get(url: str, params: dict[str, str]) -> object:
    # ClinicalTrials.gov currently rejects httpx's TLS fingerprint with HTTP 403
    # while serving the same documented request over the stdlib HTTP stack.
    if url == _CT_URL:
        request = Request(
            f"{url}?{urlencode(params)}",
            headers={"Accept": "application/json", "User-Agent": _USER_AGENT},
        )
        with urlopen(request, timeout=20.0) as response:
            return json.loads(response.read())
    response = httpx.get(
        url, params=params, timeout=20.0,
        headers={"User-Agent": _USER_AGENT},
    )
    if response.status_code == 404 and url == _FDA_URL:
        return {"results": []}
    response.raise_for_status()
    return response.json()


def _default_post(url: str, payload: dict[str, Any]) -> object:
    response = httpx.post(
        url, json=payload, timeout=30.0,
        headers={"User-Agent": _USER_AGENT},
    )
    response.raise_for_status()
    return response.json()


def _normalized_name(value: object) -> str:
    text = re.sub(r"[^a-z0-9]+", " ", str(value or "").casefold()).strip()
    suffixes = {"inc", "incorporated", "corp", "corporation", "company", "co", "ltd", "limited", "plc", "holdings"}
    parts = text.split()
    security_suffixes = {
        "stock", "common", "share", "shares", "ordinary", "depositary", "american", "ads",
    }
    while parts:
        if parts[-1] in security_suffixes:
            parts.pop()
            continue
        if len(parts) >= 2 and parts[-2] == "class" and len(parts[-1]) == 1:
            del parts[-2:]
            continue
        break
    while parts and parts[-1] in suffixes:
        parts.pop()
    return " ".join(parts)


def _same_entity(left: object, right: object) -> bool:
    a, b = _normalized_name(left), _normalized_name(right)
    if not a or not b:
        return False
    if a == b:
        return True
    qualifiers = {
        "laboratories", "laboratory", "labs", "pharmaceuticals", "pharmaceutical",
        "pharma", "therapeutics", "therapeutic", "research", "division", "div",
        "usa", "us", "north", "america", "llc",
    }

    def qualified_extension(short: str, long: str) -> bool:
        if not long.startswith(short + " "):
            return False
        remainder = long[len(short):].split()
        return bool(remainder) and all(token in qualifiers or token in short.split() for token in remainder)

    return qualified_extension(a, b) or qualified_extension(b, a)


def _revision(records: list[UsResearchRecord]) -> str:
    raw = "|".join(
        f"{row.record_id}:{row.period}:" + ",".join(f"{metric.key}={metric.value}" for metric in row.metrics)
        for row in records
    )
    return "official_sector_" + hashlib.sha256(raw.encode()).hexdigest()[:24]


class OfficialSectorDataClient:
    def __init__(self, *, get_json: GetJson | None = None, post_json: PostJson | None = None) -> None:
        self._get = get_json or _default_get
        self._post = post_json or _default_post

    def fetch_component(
        self, *, company_name: str, sector: str | None, industry: str | None,
        pit_cutoff: str,
    ) -> UsResearchComponent:
        descriptor = f"{sector or ''} {industry or ''}".casefold()
        health = any(word in descriptor for word in _HEALTH_WORDS)
        federal = any(word in descriptor for word in _FEDERAL_WORDS)
        records: list[UsResearchRecord] = []
        failures: list[str] = []
        if health:
            try:
                records.extend(self._clinical_trials(company_name))
            except Exception as exc:
                failures.append(f"ClinicalTrials.gov:{type(exc).__name__}")
            try:
                records.extend(self._open_fda(company_name))
            except Exception as exc:
                failures.append(f"openFDA:{type(exc).__name__}")
        if federal:
            try:
                records.extend(self._usaspending(company_name, pit_cutoff=pit_cutoff))
            except Exception as exc:
                failures.append(f"USAspending:{type(exc).__name__}")
        if not health and not federal:
            return UsResearchComponent(
                key="sector_official", label="섹터 공식 데이터", source="US official sector APIs",
                cadence="source-specific", health="UNSUPPORTED", as_of=None, revision=None,
                blank_reason="현재 산업은 ClinicalTrials/openFDA/USAspending 적용 게이트 대상이 아닙니다.",
            )
        records.sort(key=lambda row: (row.period, row.record_id), reverse=True)
        return UsResearchComponent(
            key="sector_official", label="섹터 공식 데이터",
            source="ClinicalTrials.gov + openFDA + USAspending", cadence="daily / event-driven",
            health=("LIVE" if records or not failures else "BROKEN"),
            as_of=(pit_cutoff if records or not failures else None),
            revision=(_revision(records) if records or not failures else None),
            records=tuple(records[:30]),
            blank_reason=(
                "; ".join(failures) if failures and not records
                else "정규화 회사명이 정확히 일치하는 공식 행이 없습니다." if not records
                else "; ".join(failures) if failures else None
            ),
            coverage=(1.0 if not failures else 0.5 if records else 0.0),
        )

    def _clinical_trials(self, name: str) -> list[UsResearchRecord]:
        payload = self._get(_CT_URL, {
            "query.spons": _normalized_name(name),
            "pageSize": "20", "format": "json",
        })
        studies = payload.get("studies") if isinstance(payload, dict) else None
        if not isinstance(studies, list):
            raise ValueError("ClinicalTrials.gov response has no studies array")
        rows: list[UsResearchRecord] = []
        for study in studies:
            protocol = study.get("protocolSection") if isinstance(study, dict) else None
            if not isinstance(protocol, dict):
                continue
            sponsor = ((protocol.get("sponsorCollaboratorsModule") or {}).get("leadSponsor") or {})
            sponsor_name = sponsor.get("name") if isinstance(sponsor, dict) else None
            if not _same_entity(name, sponsor_name):
                continue
            identity = protocol.get("identificationModule") or {}
            status = protocol.get("statusModule") or {}
            design = protocol.get("designModule") or {}
            nct = str(identity.get("nctId") or "").strip()
            title = str(identity.get("briefTitle") or "").strip()
            updated = str(status.get("lastUpdatePostDateStruct", {}).get("date") or
                          status.get("studyFirstPostDateStruct", {}).get("date") or
                          status.get("startDateStruct", {}).get("date") or "").strip()[:10]
            if not nct or not title or len(updated) != 10:
                continue
            phases = design.get("phases") if isinstance(design.get("phases"), list) else []
            rows.append(UsResearchRecord(
                record_id=f"ctgov:{nct}", kind="CLINICAL_TRIAL", title=title,
                period=updated, source_url=f"https://clinicaltrials.gov/study/{nct}",
                metrics=tuple(metric for metric in (
                    UsResearchMetric("nct_id", "NCT", nct),
                    UsResearchMetric("status", "상태", str(status.get("overallStatus") or "미표기")),
                    UsResearchMetric("phases", "임상 단계", ", ".join(map(str, phases))) if phases else None,
                    UsResearchMetric("lead_sponsor", "책임 스폰서", str(sponsor_name)),
                ) if metric is not None),
                note="책임 스폰서 정규화명이 회사명과 정확히 일치한 공개 임상시험입니다.",
            ))
        return rows

    def _open_fda(self, name: str) -> list[UsResearchRecord]:
        payload = self._get(
            _FDA_URL,
            {"search": f'sponsor_name:"{_normalized_name(name).upper()}"', "limit": "20"},
        )
        results = payload.get("results") if isinstance(payload, dict) else None
        if not isinstance(results, list):
            raise ValueError("openFDA response has no results array")
        rows: list[UsResearchRecord] = []
        for item in results:
            if not isinstance(item, dict) or not _same_entity(name, item.get("sponsor_name")):
                continue
            application = str(item.get("application_number") or "").strip()
            submissions = item.get("submissions") if isinstance(item.get("submissions"), list) else []
            products = item.get("products") if isinstance(item.get("products"), list) else []
            latest = max(
                (str(row.get("submission_status_date") or "") for row in submissions if isinstance(row, dict)),
                default="",
            )[:8]
            if len(latest) != 8 or not latest.isdigit() or not application:
                continue
            period = f"{latest[:4]}-{latest[4:6]}-{latest[6:8]}"
            application_digits = re.sub(r"\D", "", application)
            names = sorted({
                str(product.get("brand_name") or product.get("generic_name") or "").strip()
                for product in products if isinstance(product, dict)
            } - {""})
            rows.append(UsResearchRecord(
                record_id=f"openfda:{application}", kind="FDA_APPLICATION",
                title=", ".join(names[:3]) or application, period=period,
                source_url=(
                    "https://www.accessdata.fda.gov/scripts/cder/daf/"
                    f"index.cfm?event=overview.process&ApplNo={application_digits}"
                ),
                metrics=(
                    UsResearchMetric("application_number", "신청번호", application),
                    UsResearchMetric("sponsor", "스폰서", str(item.get("sponsor_name"))),
                    UsResearchMetric("product_count", "제품 수", len(products)),
                ),
                note="openFDA Drugs@FDA 신청 기록이며 의료 판단 자료가 아닙니다.",
            ))
        return rows

    def _usaspending(self, name: str, *, pit_cutoff: str) -> list[UsResearchRecord]:
        cutoff = datetime.fromisoformat(pit_cutoff.replace("Z", "+00:00")).astimezone(UTC)
        payload = self._post(_SPENDING_URL, {
            "filters": {
                "time_period": [{"start_date": (cutoff.date() - timedelta(days=730)).isoformat(),
                                 "end_date": cutoff.date().isoformat()}],
                "recipient_search_text": [name],
                "award_type_codes": ["A", "B", "C", "D"],
            },
            "fields": ["Award ID", "Recipient Name", "Award Amount", "Start Date", "End Date",
                       "Awarding Agency", "Description"],
            "page": 1, "limit": 20, "subawards": False,
        })
        results = payload.get("results") if isinstance(payload, dict) else None
        if not isinstance(results, list):
            raise ValueError("USAspending response has no results array")
        rows: list[UsResearchRecord] = []
        for item in results:
            if not isinstance(item, dict) or not _same_entity(name, item.get("Recipient Name")):
                continue
            award = str(item.get("Award ID") or "").strip()
            start = str(item.get("Start Date") or "").strip()[:10]
            if not award or len(start) != 10:
                continue
            metrics = [
                UsResearchMetric("award_id", "Award ID", award),
                UsResearchMetric("recipient", "수령인", str(item.get("Recipient Name"))),
            ]
            amount = item.get("Award Amount")
            if isinstance(amount, (int, float)) and not isinstance(amount, bool):
                metrics.append(UsResearchMetric("award_amount", "Award 금액", float(amount), "USD"))
            if item.get("Awarding Agency"):
                metrics.append(UsResearchMetric("agency", "수여 기관", str(item["Awarding Agency"])))
            rows.append(UsResearchRecord(
                record_id=f"usaspending:{award}", kind="FEDERAL_AWARD",
                title=str(item.get("Description") or award)[:240], period=start,
                source_url=f"https://www.usaspending.gov/award/{award}", metrics=tuple(metrics),
                note="USAspending 수령인 정규화명이 회사명과 정확히 일치한 연방 Award입니다.",
            ))
        return rows


__all__ = ["OfficialSectorDataClient"]
