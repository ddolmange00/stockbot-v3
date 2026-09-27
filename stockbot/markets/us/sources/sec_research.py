"""Additional SEC issuer facts for the US research bundle."""
from __future__ import annotations

import hashlib
import math
import re
from collections.abc import Callable
from datetime import datetime
from html.parser import HTMLParser
from typing import Any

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
        self.facts: list[dict[str, str]] = []
        self._context: dict[str, Any] | None = None
        self._capture: tuple[str, list[str]] | None = None
        self._fact: tuple[dict[str, str], list[str]] | None = None

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        name = tag.casefold()
        attributes = {key.casefold(): str(value or "") for key, value in attrs}
        if name.endswith(":context"):
            self._context = {"id": attributes.get("id", ""), "members": [], "axes": []}
        elif self._context is not None and name.endswith(":explicitmember"):
            self._capture = ("member", [])
            axis = attributes.get("dimension", "")
            if axis:
                self._context["axes"].append(axis)
        elif self._context is not None and name.endswith((":startdate", ":enddate", ":instant")):
            self._capture = (name.rsplit(":", 1)[-1], [])
        elif name.endswith(":nonfraction"):
            self._fact = (attributes, [])

    def handle_data(self, data: str) -> None:
        if self._capture is not None:
            self._capture[1].append(data)
        if self._fact is not None:
            self._fact[1].append(data)

    def handle_endtag(self, tag: str) -> None:
        name = tag.casefold()
        if self._capture is not None:
            capture_name, parts = self._capture
            if name.endswith(f":{capture_name}") or (capture_name == "member" and name.endswith(":explicitmember")):
                value = "".join(parts).strip()
                if self._context is not None:
                    if capture_name == "member":
                        self._context["members"].append(value)
                    else:
                        self._context[capture_name] = value
                self._capture = None
        if self._fact is not None and name.endswith(":nonfraction"):
            attrs, parts = self._fact
            attrs["text"] = "".join(parts).strip()
            self.facts.append(attrs)
            self._fact = None
        if self._context is not None and name.endswith(":context"):
            if self._context.get("id"):
                self.contexts[self._context["id"]] = self._context
            self._context = None


def _ix_number(raw: str, scale: str, sign: str) -> float | None:
    text = raw.replace(",", "").replace("$", "").strip()
    negative = text.startswith("(") and text.endswith(")")
    text = text.strip("()")
    try:
        value = float(text) * (10 ** int(scale or "0"))
    except ValueError:
        return None
    return -value if negative or sign == "-" else value


def extract_segment_records(document: bytes, filing: SecFiling, *, limit: int = 30) -> tuple[UsResearchRecord, ...]:
    parser = _InlineXbrl()
    parser.feed(document.decode("utf-8", "replace"))
    rows: list[UsResearchRecord] = []
    seen: set[tuple[str, str, str, str, float]] = set()
    for fact in parser.facts:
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
        members = tuple(member for member in context.get("members", ()) if member)
        if not members:
            continue
        end = context.get("enddate") or context.get("instant")
        if not isinstance(end, str) or len(end) < 10:
            continue
        start = str(context.get("startdate") or "")
        value = _ix_number(fact.get("text", ""), fact.get("scale", "0"), fact.get("sign", ""))
        if value is None or not math.isfinite(value):
            continue
        member = " / ".join(members)
        key = (concept, member, start, end, value)
        if key in seen:
            continue
        seen.add(key)
        index = len(rows)
        rows.append(UsResearchRecord(
            record_id=f"segment:{filing.accession_number}:{index}", kind="XBRL_DIMENSION_FACT",
            title=member, period=end, source_url=filing.archive_url,
            metrics=(
                UsResearchMetric("concept", "XBRL 계정", concept),
                UsResearchMetric("axis", "구분 축", axis),
                *(
                    (UsResearchMetric("period_start", "기간 시작", start[:10]),)
                    if len(start) >= 10 else ()
                ),
                UsResearchMetric("value", "보고 값", value, fact.get("unitref") or "reported-unit"),
                UsResearchMetric("form", "양식", filing.form),
            ),
            note="회사 공시의 XBRL explicitMember 차원값이며 회사별 custom taxonomy 명칭을 그대로 보존합니다.",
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
    documents = prefetch_in_order(fetch_bytes, [filing.archive_url for filing in filings])
    for filing, fetched in zip(filings, documents, strict=True):
        try:
            records.extend(extract_segment_records(fetched(), filing))
        except Exception:
            continue
    records = records[:40]
    revision = _revision("sec_segment_", cik, *(row.record_id for row in records),
                         *(metric.value for row in records for metric in row.metrics))
    return UsResearchComponent(
        key="segment_facts", label="사업부·지역·제품 공시", source="SEC inline XBRL",
        cadence="10-Q / 10-K", health="LIVE", as_of=pit_cutoff, revision=revision,
        records=tuple(records),
        blank_reason=(None if records else "최근 공시에서 dimension이 있는 매출/영업이익 fact를 찾지 못했습니다."),
        coverage=min(1.0, len(filings) / filing_limit),
    )


__all__ = [
    "build_capital_quality_component", "build_equity_supply_component",
    "build_segment_component", "extract_segment_records", "filter_companyfacts_pit",
]
