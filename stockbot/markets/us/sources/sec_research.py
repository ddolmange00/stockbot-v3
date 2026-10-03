"""Additional SEC issuer facts for the US research bundle."""
from __future__ import annotations

import hashlib
import json
import math
import re
from collections.abc import Callable
from datetime import date, datetime
from html.parser import HTMLParser
from typing import Any

from stockbot.markets.us.sources.inline_xbrl_numbers import decode_inline_number
from stockbot.markets.us.sources.sec_edgar_client import (
    SecCompanyFacts,
    SecFact,
    sec_financial_period_end,
)
from stockbot.markets.us.sources.sec_submissions import SecFiling, SecSubmissionsClient
from stockbot.shared.contracts.company_analysis import FinancialPeriod
from stockbot.shared.contracts.us_research import (
    UsResearchComponent,
    UsResearchMetric,
    UsResearchRecord,
)
from stockbot.shared.contracts.xbrl_dimension import XbrlDimensionEvidence, expanded_name
from stockbot.shared.utils.concurrent_fetch import prefetch_in_order

FetchBytes = Callable[[str], bytes]
_COMPANYFACTS = "https://data.sec.gov/api/xbrl/companyfacts/CIK{cik:010d}.json"

_RD_TAGS = ("ResearchAndDevelopmentExpense",)
_SBC_TAGS = ("ShareBasedCompensation", "AllocatedShareBasedCompensationExpense")
_DIVIDEND_TAGS = ("PaymentsOfDividendsCommonStock", "PaymentsOfDividends")
_CAPEX_TAGS = ("PaymentsToAcquirePropertyPlantAndEquipment", "PaymentsToAcquireProductiveAssets")
_REPURCHASE_TAGS = ("PaymentsForRepurchaseOfCommonStock",)
_DILUTED_SHARES_TAGS = (
    "WeightedAverageNumberOfDilutedSharesOutstanding",
    "WeightedAverageNumberOfShareOutstandingBasicAndDiluted",
)
_SUPPLY_FORMS = frozenset({"S-1", "S-1/A", "S-3", "S-3/A", "424B3", "424B5", "144", "144/A"})
_INLINE_NAMESPACES = frozenset({"http://www.xbrl.org/2008/inlineXBRL", "http://www.xbrl.org/2013/inlineXBRL"})
_XBRL_TAG_NAMESPACES = {
    "nonfraction": _INLINE_NAMESPACES, "exclude": _INLINE_NAMESPACES,
    "explicitmember": frozenset({"http://xbrl.org/2006/xbrldi"}),
    "typedmember": frozenset({"http://xbrl.org/2006/xbrldi"}),
    **{key: frozenset({"http://www.xbrl.org/2003/instance"}) for key in (
        "context", "unit", "measure", "divide", "identifier", "startdate", "enddate", "instant",
    )},
}


def _revision(prefix: str, *parts: object) -> str:
    return prefix + hashlib.sha256("|".join(str(part) for part in parts).encode()).hexdigest()[:24]


def _facts(facts: SecCompanyFacts, tags: tuple[str, ...], unit: str) -> tuple[SecFact, ...]:
    merged: list[SecFact] = []
    for tag in tags:
        merged.extend(facts.us_gaap.get(tag, {}).get(unit, ()))
    return tuple(merged)


def filter_companyfacts_pit(facts: SecCompanyFacts, pit_cutoff: str) -> SecCompanyFacts:
    """Conservatively exclude facts first filed on/after the cutoff UTC date."""
    cutoff = datetime.fromisoformat(pit_cutoff.replace("Z", "+00:00")).date()

    def taxonomy(source: dict[str, dict[str, tuple[SecFact, ...]]]):
        return {
            tag: {
                unit: tuple(row for row in rows if row.filed and row.filed < cutoff.isoformat())
                for unit, rows in units.items()
                if any(row.filed and row.filed < cutoff.isoformat() for row in rows)
            }
            for tag, units in source.items()
            if any(row.filed and row.filed < cutoff.isoformat() for rows in units.values() for row in rows)
        }
    return SecCompanyFacts(
        cik=facts.cik, entity_name=facts.entity_name,
        us_gaap=taxonomy(facts.us_gaap), dei=taxonomy(facts.dei),
    )


def _period_fact(
    rows: tuple[SecFact, ...], *, period_end, period_type: str,
) -> SecFact | None:
    candidates = [row for row in rows if row.end == period_end]
    if not candidates:
        return None
    low, high, target = (350, 385, 365) if period_type == "ANNUAL" else (80, 100, 91)
    duration_rows = [
        row for row in candidates
        if row.duration_days is not None and low <= row.duration_days <= high
    ]
    if not duration_rows:
        return None
    return min(
        duration_rows,
        key=lambda row: (abs((row.duration_days or target) - target), -(int((row.filed or "1900-01-01").replace("-", ""))))
    )


def _metric(key: str, label: str, value: float | None, unit: str) -> UsResearchMetric | None:
    if value is None or not math.isfinite(float(value)):
        return None
    return UsResearchMetric(key, label, float(value), unit)


def build_capital_quality_component(
    facts: SecCompanyFacts, periods: tuple[FinancialPeriod, ...], *, observed_at: str,
) -> UsResearchComponent:
    records: list[UsResearchRecord] = []
    for period in periods[:8]:
        period_end = sec_financial_period_end(
            facts, fiscal_year=period.fiscal_year, fiscal_quarter=period.fiscal_quarter,
        )
        if period_end is None:
            continue
        fact_args = {"period_end": period_end, "period_type": period.period_type}
        rd = _period_fact(_facts(facts, _RD_TAGS, "USD"), **fact_args)
        sbc = _period_fact(_facts(facts, _SBC_TAGS, "USD"), **fact_args)
        capex = _period_fact(_facts(facts, _CAPEX_TAGS, "USD"), **fact_args)
        dividends = _period_fact(_facts(facts, _DIVIDEND_TAGS, "USD"), **fact_args)
        repurchase = _period_fact(_facts(facts, _REPURCHASE_TAGS, "USD"), **fact_args)
        shares = _period_fact(_facts(facts, _DILUTED_SHARES_TAGS, "shares"), **fact_args)
        revenue = period.revenue
        values = {
            "rd": rd.val if rd else None, "sbc": sbc.val if sbc else None,
            "capex": capex.val if capex else None, "dividends": dividends.val if dividends else None,
            "repurchases": repurchase.val if repurchase else None,
            "diluted_shares": shares.val if shares else None,
        }
        metrics = [
            _metric("operating_cash_flow", "영업현금흐름", period.operating_cash_flow, "USD"),
            _metric("net_income", "순이익", period.net_income, "USD"),
            _metric("free_cash_flow", "잉여현금흐름", period.free_cash_flow, "USD"),
            *(_metric(key, label, values[key], unit) for key, label, unit in (
                ("rd", "R&D", "USD"), ("sbc", "주식보상비용", "USD"),
                ("capex", "설비투자", "USD"), ("dividends", "현금배당", "USD"),
                ("repurchases", "자사주 매입", "USD"),
                ("diluted_shares", "희석 가중평균 주식수", "shares"),
            )),
        ]
        for key, label in (("rd", "R&D/매출"), ("sbc", "SBC/매출"),
                           ("capex", "CapEx/매출"), ("repurchases", "자사주매입/매출")):
            value = values[key]
            if value is not None and revenue not in {None, 0}:
                metrics.append(_metric(f"{key}_to_revenue_pct", label, value / revenue * 100.0, "%"))
        if period.operating_cash_flow is not None and period.net_income not in {None, 0}:
            metrics.append(_metric(
                "cash_conversion_pct", "영업현금/순이익", period.operating_cash_flow / period.net_income * 100.0, "%"
            ))
        clean = tuple(item for item in metrics if item is not None)
        if clean:
            records.append(UsResearchRecord(
                record_id=f"capital:{facts.cik}:{period_end.isoformat()}:{period.period_type}",
                kind=period.period_type, title=f"{period.period} 자본배분·현금전환",
                period=period_end.isoformat(), source_url=_COMPANYFACTS.format(cik=facts.cik),
                metrics=clean,
                note=f"손익 basis={period.income_basis or '미표기'}, 현금흐름 basis={period.cash_flow_basis or '미표기'}",
            ))
    revision = _revision("sec_capital_", facts.cik, *(row.record_id for row in records),
                         *(metric.value for row in records for metric in row.metrics))
    return UsResearchComponent(
        key="capital_quality", label="자본배분·이익의 질", source="SEC EDGAR companyfacts",
        cadence="10-Q / 10-K", health="LIVE", as_of=observed_at, revision=revision,
        records=tuple(records), blank_reason=(None if records else "정규화 가능한 자본배분 계정이 없습니다."),
        coverage=min(1.0, len(records) / 4),
    )


def _plain(document: bytes) -> str:
    return document.decode("utf-8", "replace")


def _xml_fields(text: str) -> dict[str, list[str]]:
    fields: dict[str, list[str]] = {}
    for match in re.finditer(r"<(?P<tag>[A-Za-z0-9:_-]+)(?:\s[^>]*)?>(?P<value>[^<>]+)</(?P=tag)>", text):
        key = match.group("tag").rsplit(":", 1)[-1].casefold()
        value = re.sub(r"\s+", " ", match.group("value")).strip()
        if value:
            fields.setdefault(key, []).append(value)
    return fields


def build_equity_supply_component(
    submissions: SecSubmissionsClient, *, cik: int, pit_cutoff: str,
    fetch_bytes: FetchBytes, limit: int = 18,
) -> UsResearchComponent:
    filings = submissions.fetch_filings(
        cik, pit_cutoff=pit_cutoff, forms=_SUPPLY_FORMS, limit=limit,
    )
    records: list[UsResearchRecord] = []
    documents = prefetch_in_order(fetch_bytes, [filing.archive_url for filing in filings])
    for filing, fetched in zip(filings, documents, strict=True):
        try:
            document = _plain(fetched())
        except Exception:
            document = ""
        lower = re.sub(r"\s+", " ", document).casefold()
        fields = _xml_fields(document) if filing.form.startswith("144") else {}
        metrics: list[UsResearchMetric] = [
            UsResearchMetric("form", "양식", filing.form),
            UsResearchMetric("accepted_at", "SEC 접수", filing.accepted_at),
        ]
        kind = "FORM_144_PROPOSED_SALE" if filing.form.startswith("144") else "SEC_OFFERING_FILING"
        if "at-the-market" in lower or "at the market offering" in lower:
            kind = "ATM_OFFERING"
            metrics.append(UsResearchMetric("atm_text_present", "ATM 문구", "present"))
        for source_key, key, label, unit in (
            ("noofunitssold", "units_to_be_sold", "매각 예정 수량", "shares"),
            ("noofunitsoutstanding", "units_outstanding", "발행 주식수", "shares"),
            ("aggregatemarketvalue", "aggregate_market_value", "예정 시장가치", "USD"),
            ("approxsaledate", "approx_sale_date", "예정 매각일", None),
            ("planadoptiondate", "plan_adoption_date", "10b5-1 채택일", None),
            ("nameofpersonforwhoseaccountthesecuritiesaretobesold", "seller", "매각 예정자", None),
            ("securitiesexchangename", "exchange", "거래소", None),
        ):
            values = fields.get(source_key, ())
            if values:
                raw = values[0]
                number = re.sub(r"[^0-9.-]", "", raw)
                value: str | float = raw
                if unit and number:
                    try:
                        value = float(number)
                    except ValueError:
                        value = raw
                metrics.append(UsResearchMetric(key, label, value, unit))
        if any("planadoption" in key for key in fields) or "10b5-1" in lower:
            metrics.append(UsResearchMetric("rule_10b5_1", "10b5-1 계획 표식", "present"))
        records.append(UsResearchRecord(
            record_id=f"supply:{filing.accession_number}", kind=kind,
            title=f"{filing.form} · {filing.filed_date}", period=filing.filed_date,
            source_url=filing.archive_url, metrics=tuple(metrics),
            note=("제출·매각예정 고지이며 실제 발행·실제 매도 완료를 뜻하지 않습니다."),
        ))
    revision = _revision("sec_supply_", cik, *(row.record_id for row in records))
    return UsResearchComponent(
        key="equity_supply", label="희석·주식 공급 파이프라인", source="SEC submissions + filing documents",
        cadence="event-driven", health="LIVE", as_of=pit_cutoff, revision=revision,
        records=tuple(records), blank_reason=(None if records else "PIT 이전 관련 SEC 제출이 없습니다."),
        coverage=1.0,
    )


class _InlineXbrl(HTMLParser):
    def __init__(self) -> None:
        super().__init__(convert_charrefs=True)
        self.contexts: dict[str, dict[str, Any]] = {}
        self.facts: list[dict[str, Any]] = []
        self.units: dict[str, dict[str, Any]] = {}
        self.namespaces: dict[str, str] = {}
        self.ambiguous_namespaces: set[str] = set()
        self.invalid_structural_namespace = False
        self._namespace_stack: list[tuple[str, dict[str, str]]] = []
        self._unit: dict[str, Any] | None = None
        self._context: dict[str, Any] | None = None
        self._capture: tuple[str, list[str]] | None = None
        self._facts: list[tuple[dict[str, Any], list[str]]] = []
        self._excluded = 0

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        name = tag.casefold()
        attributes = {key.casefold(): str(value or "") for key, value in attrs}
        scope = dict(self._namespace_stack[-1][1]) if self._namespace_stack else {}
        for key, value in attrs:
            if key.startswith("xmlns:"):
                scope[key.split(":", 1)[1]] = str(value or "")
        # HTML void elements have no closing tag and cannot own following XBRL scopes.
        if name not in {"area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source", "track", "wbr"}:
            self._namespace_stack.append((name, scope))
        for key, value in attributes.items():
            if key.startswith("xmlns:"):
                prefix = key.split(":", 1)[1]
                if prefix in self.namespaces and self.namespaces[prefix] != value:
                    self.ambiguous_namespaces.add(prefix)
                self.namespaces[prefix] = value
        prefix, separator, local = name.partition(":")
        expected = _XBRL_TAG_NAMESPACES.get(local)
        if separator and expected and self.namespaces.get(prefix) not in expected:
            self.invalid_structural_namespace = True
        if name.endswith(":context"):
            self._context = {"id": attributes.get("id", ""), "members": [], "axes": [], "pairs": []}
        elif self._context is not None and name.endswith(":explicitmember"):
            self._capture = ("member", [])
            axis = attributes.get("dimension", "")
            self._context["axes"].append(axis)
            self._context.setdefault("qname_bindings", []).append(dict(scope))
        elif self._context is not None and name.endswith(":typedmember"):
            self._context["unsupported_typed_dimension"] = True
        elif self._context is not None and name.endswith((":startdate", ":enddate", ":instant")):
            self._capture = (name.rsplit(":", 1)[-1], [])
        elif self._context is not None and name.endswith(":identifier"):
            self._context["entity_scheme"] = attributes.get("scheme")
            self._capture = ("identifier", [])
        elif name.endswith(":nonfraction"):
            line, column = self.getpos()
            attributes["locator"] = f"line:{line}|column:{column}"
            attributes["qname_scope"] = dict(scope)
            self._facts.append((attributes, []))
        elif name.endswith(":unit"):
            self._unit = {"id": attributes.get("id", ""), "measures": [], "divided": False}
        elif self._unit is not None and name.endswith(":measure"):
            self._capture = ("measure", [])
        elif self._unit is not None and name.endswith(":divide"):
            self._unit["divided"] = True
        elif name.endswith(":exclude"):
            self._excluded += 1

    def handle_data(self, data: str) -> None:
        if self._capture is not None:
            self._capture[1].append(data)
        if not self._excluded:
            for _attrs, parts in self._facts:
                parts.append(data)

    def handle_endtag(self, tag: str) -> None:
        for index in range(len(self._namespace_stack) - 1, -1, -1):
            if self._namespace_stack[index][0] == tag.casefold():
                del self._namespace_stack[index:]
                break
        name = tag.casefold()
        if self._capture is not None:
            capture_name, parts = self._capture
            if name.endswith(f":{capture_name}") or (capture_name == "member" and name.endswith(":explicitmember")):
                value = "".join(parts).strip()
                if capture_name == "measure" and self._unit is not None:
                    prefix, separator, local = value.partition(":")
                    namespace = self.namespaces.get(prefix.casefold()) if separator else None
                    self._unit["measures"].append(f"{{{namespace}}}{local}" if namespace else value)
                elif self._context is not None:
                    if capture_name == "member":
                        self._context["members"].append(value)
                        self._context["pairs"].append((self._context["axes"][-1], value))
                    else:
                        if capture_name in self._context:
                            self._context["duplicate_fields"] = True
                        self._context[capture_name] = value
                self._capture = None
        if self._facts and name.endswith(":nonfraction"):
            attrs, parts = self._facts.pop()
            attrs["text"] = "".join(parts).strip()
            self.facts.append(attrs)
        if name.endswith(":exclude"):
            self._excluded = max(0, self._excluded - 1)
        if self._context is not None and name.endswith(":context"):
            if self._context.get("id"):
                context_id = self._context["id"]
                if context_id in self.contexts:
                    self._context["duplicate"] = True
                self.contexts[context_id] = self._context
            self._context = None
        if self._unit is not None and name.endswith(":unit"):
            unit_id = self._unit["id"]
            if unit_id in self.units:
                self._unit["duplicate"] = True
            if unit_id:
                self.units[unit_id] = self._unit
            self._unit = None


def extract_segment_records(document: bytes, filing: SecFiling, *, limit: int = 30) -> tuple[UsResearchRecord, ...]:
    parser = _InlineXbrl()
    parser.feed(document.decode("utf-8", "replace"))
    parser.close()
    document_sha = hashlib.sha256(document).hexdigest()
    rows: list[UsResearchRecord] = []
    for fact in sorted(parser.facts, key=lambda item: tuple(int(part.split(":")[1]) for part in item["locator"].split("|"))):
        concept = fact.get("name", "")
        lowered = concept.casefold()
        if not any(word in lowered for word in (
            "revenue", "sales", "operatingincome", "backlog", "orderbook",
            "remainingperformance", "subscriber", "activeuser", "shipment", "installedbase",
        )):
            continue
        context = parser.contexts.get(fact.get("contextref", ""), {})
        axes = tuple(str(axis) for axis in context.get("axes", ()) if axis)
        if not any(word in axis.casefold() for axis in axes for word in (
            "product", "segment", "geograph", "customer", "businessunit",
        )):
            continue
        axis = ", ".join(axes)
        dimensions = tuple(context.get("pairs", ()))
        if not dimensions or any(not axis or not member for axis, member in dimensions):
            continue
        end = context.get("enddate") or context.get("instant")
        start = str(context.get("startdate") or "")
        try:
            end_date = date.fromisoformat(end)
            if end_date > date.fromisoformat(filing.filed_date) or (start and date.fromisoformat(start) > end_date):
                raise ValueError("invalid reporting period")
        except (TypeError, ValueError):
            continue
        value, reason = decode_inline_number(fact.get("text", ""), scale=fact.get("scale", "0"),
            sign=fact.get("sign", ""), format_name=fact.get("format", ""), namespaces=parser.namespaces,
            nil=any(key.endswith(":nil") and item.casefold() in {"true", "1"} for key, item in fact.items()))
        reason = reason or ("INVALID_EMPTY_TRANSFORMATION_ATTRIBUTE" if "format" in fact and not fact["format"] else None)
        unit_ref = fact.get("unitref")
        unit = parser.units.get(unit_ref, {})
        measures = tuple(unit.get("measures", ()))
        resolved_unit = None
        if len(measures) == 1 and not unit.get("divided") and not unit.get("duplicate"):
            measure = measures[0]
            if (re.fullmatch(r"\{http://www.xbrl.org/2003/iso4217\}[A-Z]{3}", measure)
                    or measure in {"{http://www.xbrl.org/2003/instance}shares", "{http://www.xbrl.org/2003/instance}pure"}):
                resolved_unit = measure.rsplit("}", 1)[1]
        reason = reason or ("DUPLICATE_CONTEXT" if context.get("duplicate") else None)
        reason = reason or ("UNSUPPORTED_TYPED_DIMENSION" if context.get("unsupported_typed_dimension") else None)
        reason = reason or ("DUPLICATE_CONTEXT_FIELDS" if context.get("duplicate_fields") else None)
        reason = reason or ("MIXED_PERIOD_CONTEXT" if context.get("instant") and (context.get("startdate") or context.get("enddate")) else None)
        reason = reason or ("UNVERIFIED_XBRL_TAG_NAMESPACE" if parser.invalid_structural_namespace else None)
        reason = reason or ("AMBIGUOUS_NAMESPACE_BINDING" if parser.ambiguous_namespaces else None)
        reason = reason or ("UNRESOLVED_OR_COMPOUND_UNIT" if resolved_unit is None else None)
        cik = re.search(r"/Archives/edgar/data/([0-9]+)/", filing.archive_url)
        entity = str(context.get("identifier") or "")
        if (not cik or not entity.isdigit() or context.get("entity_scheme") != "http://www.sec.gov/CIK"
                or int(entity) != int(cik[1])):
            reason = reason or "CONTEXT_ENTITY_NOT_VERIFIED"
        qname_bindings = {}
        qname_ok = not parser.ambiguous_namespaces
        names_and_scopes = [(concept, fact.get("qname_scope", {}))]
        for pair, scope in zip(dimensions, context.get("qname_bindings", ()), strict=True):
            names_and_scopes.extend((name, scope) for name in pair)
        for name, scope in names_and_scopes:
            if expanded_name(name, scope) is None:
                qname_ok = False
                continue
            prefix = name.split(":", 1)[0]
            if prefix in qname_bindings and qname_bindings[prefix] != scope[prefix]:
                qname_ok = False
            qname_bindings[prefix] = scope[prefix]
        evidence = XbrlDimensionEvidence(document_sha256=document_sha, accession_number=filing.accession_number,
            accepted_at=filing.accepted_at, context_id=fact.get("contextref", ""),
            period_start=start or None, period_end=end, period_kind="DURATION" if start else "INSTANT",
            entity_identifier=context.get("identifier"), entity_scheme=context.get("entity_scheme"), fact_id=fact.get("id") or None,
            locator=fact["locator"], concept=concept, dimensions=dimensions,
            unit_ref=unit_ref, unit_measures=measures, raw_text=fact.get("text", ""),
            scale=fact.get("scale", "0"), sign=fact.get("sign", ""),
            format=fact.get("format"), decimals=fact.get("decimals"),
            value_status="NOT_READY" if reason else "OBSERVED", exclusion_reason=reason, decoded_value=value,
            qname_bindings=tuple(sorted(qname_bindings.items())) if qname_ok else None)
        record_key = hashlib.sha256(f"{document_sha}|{fact['locator']}|{fact.get('contextref')}|{concept}".encode()).hexdigest()[:24]
        member = " / ".join(member for _, member in dimensions)
        rows.append(UsResearchRecord(
            record_id=f"segment:{filing.accession_number}:{record_key}", kind="XBRL_DIMENSION_FACT",
            title=member, period=end, source_url=filing.archive_url,
            metrics=(
                UsResearchMetric("concept", "XBRL 계정", concept),
                UsResearchMetric("axis", "구분 축", axis),
                *(
                    (UsResearchMetric("period_start", "기간 시작", start[:10]),)
                    if len(start) >= 10 else ()
                ),
                *((UsResearchMetric("value" if not reason else "decoded_unusable_number",
                    "보고 값" if not reason else "해독한 숫자 — 비교 부적격", value, resolved_unit),)
                  if value is not None else ()),
                UsResearchMetric("form", "양식", filing.form),
            ),
            xbrl_evidence=evidence,
            note=("공시 지문·축/구성원·기간·단위 정의를 보존합니다. 지역 매출은 회사 정의이며 환노출·최종 수요·순효과를 단독 확정하지 않습니다."
                  if not reason else f"숫자 비교 제외: {reason}; 원문 표기와 근거는 보존합니다."),
        ))
        if len(rows) >= limit:
            break
    return tuple(rows)


def build_segment_component(
    submissions: SecSubmissionsClient, *, cik: int, pit_cutoff: str,
    fetch_bytes: FetchBytes, filing_limit: int = 4,
) -> UsResearchComponent:
    filings = submissions.fetch_filings(
        cik, pit_cutoff=pit_cutoff, forms={"10-K", "10-K/A", "10-Q", "10-Q/A"},
        limit=filing_limit,
    )
    records: list[UsResearchRecord] = []
    document_hashes: list[str] = []
    fetched_count = 0
    failures = 0
    documents = prefetch_in_order(fetch_bytes, [filing.archive_url for filing in filings])
    for filing, fetched in zip(filings, documents, strict=True):
        try:
            body = fetched()
            document_hashes.append(hashlib.sha256(body).hexdigest())
            records.extend(extract_segment_records(body, filing))
            fetched_count += 1
        except Exception:
            failures += 1
            continue
    records = records[:40]
    revision = _revision("sec_segment_v2_", cik, failures, *document_hashes,
        *(f"{filing.accession_number}|{filing.accepted_at}|{filing.archive_url}" for filing in filings),
        *(json.dumps(row.to_dict(), ensure_ascii=False, sort_keys=True, separators=(",", ":")) for row in records))
    unavailable = sum(row.xbrl_evidence is not None and row.xbrl_evidence.value_status == "NOT_READY" for row in records)
    issues = []
    if failures:
        issues.append(f"원문 수집/해석 실패 {failures}/{len(filings)}건")
    if unavailable:
        issues.append(f"단위/숫자/문맥 비교 부적격 {unavailable}/{len(records)}건 — 원문·이유 보존")
    if not records:
        issues.append("최근 공시에서 지원 가능한 dimension 매출/영업이익 자료가 없습니다")
    issues.append("coverage는 원문 처리 비율; 지원 계정·명시 차원만 문서당 최대30/전체40건이며 전체 기업 노출 커버리지가 아닙니다")
    health = "BROKEN" if filings and failures == len(filings) else "LIVE"
    return UsResearchComponent(
        key="segment_facts", label="사업부·지역·제품 공시", source="SEC inline XBRL",
        cadence="10-Q / 10-K", health=health, as_of=pit_cutoff if health == "LIVE" else None,
        revision=revision,
        records=tuple(records),
        blank_reason=" · ".join(issues) or None,
        coverage=min(1.0, fetched_count / filing_limit) if filing_limit > 0 else None,
    )


__all__ = [
    "build_capital_quality_component", "build_equity_supply_component",
    "build_segment_component", "extract_segment_records", "filter_companyfacts_pit",
]
