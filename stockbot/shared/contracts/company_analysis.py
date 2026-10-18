"""Point-in-time company research contract shared by every read surface.

The contract contains company research facts only.  Trading scenarios, entry/stop/target
coordinates, order state, and position management remain in their own contracts.
"""
from __future__ import annotations

import hashlib
import json
import math
import re
from collections.abc import Callable, Sequence
from dataclasses import dataclass, field
from datetime import date, datetime, timedelta
from enum import StrEnum
from typing import Any, cast

from stockbot.market_data.indicators import (
    bollinger_bands,
    simple_moving_average,
    wilder_atr,
    wilder_rsi,
)
from stockbot.shared.contracts.chart_series import ChartSeries
from stockbot.shared.contracts.daily_analysis_basis import DailyAnalysisBasis
from stockbot.shared.contracts.instrument_evidence import (
    EvidenceContractError,
    InstrumentEvidence,
    parse_instrument_evidence,
)
from stockbot.shared.contracts.us_research import UsResearchSnapshot

COMPANY_ANALYSIS_SCHEMA_VERSION = "company_analysis.v1"
#: Revision suffix of a stored analysis whose ``technicals`` block alone was derived afterwards from
#: the bar revision it already pinned (``stockbot.analysis.refill_company_technicals``): same evidence
#: set and ``pit_cutoff`` as ``<revision without the suffix>``, new ``analysis_id``.
TECHNICALS_REFILL_MARK = "+technicals_refill.v1"
_MARKETS = frozenset({"KR", "US", "CRYPTO"})
_PERIOD_TYPES = frozenset({"ANNUAL", "QUARTERLY"})
_RISK_LEVELS = frozenset({"INFO", "CAUTION", "RISK", "CRITICAL", "UNKNOWN"})
FINANCIAL_METRIC_FIELDS = (
    "revenue", "operating_profit", "net_income", "total_assets", "total_liabilities",
    "total_equity", "capital_stock", "operating_cash_flow", "free_cash_flow", "eps", "roa_pct",
    "debt_ratio_pct", "current_ratio_pct", "gross_margin_pct", "revenue_yoy_pct",
    "operating_profit_yoy_pct", "net_income_yoy_pct",
)
# 순차입금·이자보상 축(additive). ``coverage`` 분모인 위 핵심 지표 집합과 **분리**한다 — 여기에
# 합치면 같은 필터링에서 나온 옛 period 의 coverage 와 새 period 의 coverage 가 다른 척도가 된다
# (분모가 바뀌므로). 차입/현금 라인은 회사에 따라 애초에 존재하지 않는 것이 정상이라 coverage 를
# 떨어뜨리는 것도 부정확하다.
FINANCIAL_BALANCE_FIELDS = (
    "cash_and_equivalents", "short_term_financial_assets", "short_term_borrowings",
    "bonds_payable", "long_term_borrowings", "interest_paid", "interest_coverage", "net_debt",
)
# 주식수 정의(분모의 신원). ``COMMON_LISTED`` = KR KIS ``lstn_stcn`` 보통주 상장주식수.
# ``SEC_DILUTED_WAVG``/``SEC_COMMON_OUTSTANDING`` = 미장 SEC 정본 주식수(SU-4): 각각
# ``WeightedAverageNumberOfDilutedSharesOutstanding``(us-gaap)·``EntityCommonStockSharesOutstanding``(dei).
_SHARES_BASES = frozenset({"COMMON_LISTED", "SEC_DILUTED_WAVG", "SEC_COMMON_OUTSTANDING"})
# 가격 통화 축(SU-4). BPS/PBR 은 **재무 통화 == 가격 통화**일 때만 산출한다 — 원화 주가를 달러
# 자본으로 나누면 숫자는 나오지만 뜻이 없다. KR KIS 국내 시세 = KRW · US KIS/SEC = USD.
_PRICE_CURRENCIES = frozenset({"KRW", "USD"})
_PRICE_STATUSES = frozenset({"LIVE", "CLOSE", "REFERENCE"})
_INTRADAY_PIN_INTERVALS = ("1m", "5m", "15m")
# 밸류 파생값의 소스 신원(SU-4 provenance). 화면이 "PBR 을 무엇으로 냈나"를 그대로 말한다.
#   ``self`` = 원 재무로 자체 계산(1단 ``stock_analysis::valuation::basis`` — 지금 쓰이는 유일한 값) ·
#   ``sec`` = 미장 SEC companyfacts 정본(구 저장본) ·
#   ``finnhub`` = Finnhub 사전계산 연간 비율 스탬프(구 저장본 — 심층 생산자가 밸류에이션을 내던 때).
# kis = KIS inquire-price ``pbr``(구 저장본의 주값, G4 전).
_VALUATION_SOURCES = frozenset({"self", "sec", "finnhub", "kis"})

# 기간 basis(SC-4) — **한 period 안에서도 계정군마다 기간이 다르다**는 실측 사실을 값과 함께 싣는다.
# DART 분기보고서 실측(2026-08-04, 캐시 48건 전수): 손익계산서 ``thstrm_amount`` = 당분기 3개월 ·
# 현금흐름표 ``thstrm_amount`` = 연초 누적 · 재무상태표 = 분기말 잔액. 라벨 없이 두 축을 나란히
# 놓으면 "3개월 매출 vs 9개월 영업현금"을 같은 분기 실적으로 읽게 된다(005930 2025 3Q 실측:
# 매출 86.1조[3개월] · 영업현금 56.5조[9개월 누적]).
PERIOD_BASIS_ANNUAL = "ANNUAL"            # 사업연도 12개월
PERIOD_BASIS_QUARTER_3M = "QUARTER_3M"    # 그 분기 3개월(반기보고서 = 2분기 3개월)
PERIOD_BASIS_YTD = "YTD_CUMULATIVE"       # 연초부터 누적(3·6·9개월)
PERIOD_BASES = frozenset({PERIOD_BASIS_ANNUAL, PERIOD_BASIS_QUARTER_3M, PERIOD_BASIS_YTD})


class CompanyAnalysisContractError(ValueError):
    """Company analysis is ambiguous, contradictory, or not safely parseable."""


class StatementScope(StrEnum):
    CONSOLIDATED = "CONSOLIDATED"
    SEPARATE = "SEPARATE"
    UNKNOWN = "UNKNOWN"


def _text(value: object, name: str) -> str:
    if not isinstance(value, str) or not value.strip():
        raise CompanyAnalysisContractError(f"{name} must be a non-empty string")
    return value


def _optional_text(value: object, name: str) -> str | None:
    if value is None:
        return None
    return _text(value, name)


def _iso_currency(value: object) -> bool:
    """An ISO 4217-shaped code (three uppercase letters), not the unknown/test ``XXX``."""
    return (isinstance(value, str) and len(value) == 3 and value.isascii() and value.isalpha()
            and value.isupper() and value != "XXX")


def _iso(value: object, name: str) -> str:
    text = _text(value, name)
    try:
        parsed = datetime.fromisoformat(text.replace("Z", "+00:00"))
    except ValueError as exc:
        raise CompanyAnalysisContractError(f"{name} must be ISO-8601") from exc
    if parsed.tzinfo is None or parsed.utcoffset() is None:
        raise CompanyAnalysisContractError(f"{name} must include timezone")
    return text


def _finite(value: object, name: str, *, positive: bool = False) -> float | None:
    if value is None:
        return None
    if isinstance(value, bool) or not isinstance(value, (int, float)) or not math.isfinite(value):
        raise CompanyAnalysisContractError(f"{name} must be finite when present")
    number = float(value)
    if positive and number <= 0:
        raise CompanyAnalysisContractError(f"{name} must be positive")
    return number


def _array(raw: dict[str, Any], name: str) -> list[Any]:
    value = raw.get(name)
    if not isinstance(value, list):
        raise CompanyAnalysisContractError(f"{name} must be an array")
    return value


def _calendar_date(value: object, name: str) -> str:
    """Canonical ``YYYY-MM-DD``. 문자열 조작으로 만든 날짜가 실제 달력일인지까지 검사한다."""
    text = _text(value, name)
    try:
        parsed = datetime.strptime(text, "%Y-%m-%d")
    except ValueError as exc:
        raise CompanyAnalysisContractError(f"{name} must be YYYY-MM-DD") from exc
    if parsed.strftime("%Y-%m-%d") != text:
        raise CompanyAnalysisContractError(f"{name} must be canonical")
    return text


@dataclass(frozen=True)
class CompanyIdentity:
    symbol: str
    market: str
    name: str
    corp_code: str | None = None
    sector: str | None = None
    industry: str | None = None
    market_cap_krw: float | None = None
    # 시가총액(USD, 사실값) — market_cap_krw 와 **별 축**이다. 통화를 한 슬롯에 섞으면 KRW 포맷터가
    # 달러 값을 원으로 렌더하는 침묵 오염이 난다(candidate_schema.market_cap_usd 와 동일 규율).
    # 미장 분석(produce_us_company_analysis)이 NASDAQ 스크리너 캐시 값을 그대로 스탬프한다.
    market_cap_usd: float | None = None
    industry_code: str | None = None
    ceo_name: str | None = None
    corp_class: str | None = None
    address: str | None = None
    established_date: str | None = None
    fiscal_month: int | None = None
    homepage_url: str | None = None
    ir_url: str | None = None

    def __post_init__(self) -> None:
        _text(self.symbol, "symbol")
        if self.market not in _MARKETS:
            raise CompanyAnalysisContractError(f"unsupported market: {self.market!r}")
        _text(self.name, "name")
        for name in (
            "corp_code", "sector", "industry", "industry_code", "ceo_name",
            "corp_class", "address",
        ):
            _optional_text(getattr(self, name), name)
        _finite(self.market_cap_krw, "market_cap_krw", positive=True)
        _finite(self.market_cap_usd, "market_cap_usd", positive=True)
        if self.established_date is not None:
            try:
                parsed = datetime.strptime(
                    _text(self.established_date, "established_date"), "%Y-%m-%d"
                )
            except ValueError as exc:
                raise CompanyAnalysisContractError(
                    "established_date must be YYYY-MM-DD"
                ) from exc
            if parsed.strftime("%Y-%m-%d") != self.established_date:
                raise CompanyAnalysisContractError("established_date must be canonical")
        if self.fiscal_month is not None and (
            isinstance(self.fiscal_month, bool)
            or not isinstance(self.fiscal_month, int)
            or not 1 <= self.fiscal_month <= 12
        ):
            raise CompanyAnalysisContractError("fiscal_month must be 1..12")
        for name in ("homepage_url", "ir_url"):
            value = getattr(self, name)
            if value is not None and not _text(value, name).startswith(("https://", "http://")):
                raise CompanyAnalysisContractError(f"{name} must be HTTP(S)")

    def to_dict(self) -> dict[str, Any]:
        return {
            "symbol": self.symbol,
            "market": self.market,
            "name": self.name,
            "corp_code": self.corp_code,
            "sector": self.sector,
            "industry": self.industry,
            "market_cap_krw": self.market_cap_krw,
            "market_cap_usd": self.market_cap_usd,
            "industry_code": self.industry_code,
            "ceo_name": self.ceo_name,
            "corp_class": self.corp_class,
            "address": self.address,
            "established_date": self.established_date,
            "fiscal_month": self.fiscal_month,
            "homepage_url": self.homepage_url,
            "ir_url": self.ir_url,
        }

    @classmethod
    def from_dict(cls, raw: object) -> CompanyIdentity:
        if not isinstance(raw, dict):
            raise CompanyAnalysisContractError("identity must be an object")
        return cls(
            symbol=cast('str', raw.get("symbol")),
            market=cast('str', raw.get("market")),
            name=cast('str', raw.get("name")),
            corp_code=raw.get("corp_code"),
            sector=raw.get("sector"),
            industry=raw.get("industry"),
            market_cap_krw=raw.get("market_cap_krw"),
            market_cap_usd=raw.get("market_cap_usd"),
            industry_code=raw.get("industry_code"),
            ceo_name=raw.get("ceo_name"),
            corp_class=raw.get("corp_class"),
            address=raw.get("address"),
            established_date=raw.get("established_date"),
            fiscal_month=raw.get("fiscal_month"),
            homepage_url=raw.get("homepage_url"),
            ir_url=raw.get("ir_url"),
        )


@dataclass(frozen=True)
class AnalysisFact:
    text: str
    source_revision: str
    receipt_no: str | None = None
    accession_number: str | None = None
    form_type: str | None = None
    filed_at: str | None = None
    source_url: str | None = None

    def __post_init__(self) -> None:
        _text(self.text, "fact text")
        _text(self.source_revision, "fact source_revision")
        if self.receipt_no is not None and (
            len(self.receipt_no) != 14 or not self.receipt_no.isdigit()
        ):
            raise CompanyAnalysisContractError("fact receipt_no must be fourteen digits")
        if self.accession_number is not None and not (
            len(self.accession_number) == 20
            and self.accession_number[10] == "-"
            and self.accession_number[13] == "-"
            and self.accession_number.replace("-", "").isdigit()
        ):
            raise CompanyAnalysisContractError("fact accession_number must use SEC syntax")
        _optional_text(self.form_type, "fact form_type")
        if self.filed_at is not None:
            _iso(self.filed_at, "fact filed_at")
        if self.source_url is not None and not _text(
            self.source_url, "fact source_url"
        ).startswith(("https://", "http://")):
            raise CompanyAnalysisContractError("fact source_url must be HTTP(S)")

    def to_dict(self) -> dict[str, str]:
        doc = {"text": self.text, "source_revision": self.source_revision}
        if self.receipt_no is not None:
            doc["receipt_no"] = self.receipt_no
        for name in ("accession_number", "form_type", "filed_at", "source_url"):
            value = getattr(self, name)
            if value is not None:
                doc[name] = value
        return doc

    @classmethod
    def from_dict(cls, raw: object) -> AnalysisFact:
        if not isinstance(raw, dict):
            raise CompanyAnalysisContractError("business fact must be an object")
        return cls(
            text=cast('str', raw.get("text")), source_revision=cast('str', raw.get("source_revision")),
            receipt_no=raw.get("receipt_no"),
            accession_number=raw.get("accession_number"),
            form_type=raw.get("form_type"), filed_at=raw.get("filed_at"),
            source_url=raw.get("source_url"),
        )


@dataclass(frozen=True)
class CashFlowInput:
    """Original amounts used in a quarterly difference; no publication clock is inferred."""

    source_revision: str
    original_period_sha256: str
    period: str
    fiscal_year: int
    fiscal_quarter: int
    statement_scope: StatementScope
    currency: str
    unit: int
    income_basis: str
    cash_flow_basis: str
    operating_profit: float | None
    operating_cash_flow: float | None
    free_cash_flow: float | None
    interest_paid: float | None

    def __post_init__(self) -> None:
        _text(self.source_revision, "cash flow input revision")
        if (not isinstance(self.original_period_sha256, str) or len(self.original_period_sha256) != 64
                or any(char not in "0123456789abcdef" for char in self.original_period_sha256)):
            raise CompanyAnalysisContractError("cash flow input requires the original period SHA256")
        _text(self.period, "cash flow input period")
        _text(self.currency, "cash flow input currency")
        if type(self.fiscal_year) is not int or self.fiscal_year < 1900:
            raise CompanyAnalysisContractError("cash flow input fiscal year is invalid")
        if type(self.fiscal_quarter) is not int or self.fiscal_quarter not in {1, 2, 3, 4}:
            raise CompanyAnalysisContractError("cash flow input fiscal quarter is invalid")
        if type(self.unit) is not int or self.unit <= 0 or not isinstance(self.statement_scope, StatementScope):
            raise CompanyAnalysisContractError("cash flow input scope/unit is invalid")
        if self.cash_flow_basis != PERIOD_BASIS_YTD or self.income_basis not in {*PERIOD_BASES, ""}:
            raise CompanyAnalysisContractError("cash flow derivation input must declare cumulative basis")
        for name in ("operating_profit", "operating_cash_flow", "free_cash_flow", "interest_paid"):
            _finite(getattr(self, name), f"cash flow input {name}")

    def to_dict(self) -> dict[str, Any]:
        return {name: (value.value if isinstance(value, StatementScope) else value)
                for name, value in vars(self).items()}

    @classmethod
    def from_dict(cls, raw: object) -> CashFlowInput:
        if not isinstance(raw, dict):
            raise CompanyAnalysisContractError("cash flow input must be an object")
        try:
            return cls(**{name: StatementScope(raw.get(name)) if name == "statement_scope" else raw.get(name)
                          for name in cls.__dataclass_fields__})
        except (TypeError, ValueError) as exc:
            raise CompanyAnalysisContractError("invalid cash flow input") from exc


@dataclass(frozen=True)
class CashFlowDerivation:
    inputs: tuple[CashFlowInput, ...]
    rule_version: str = "quarterly-cash-flow.v2.scope_basis"

    def __post_init__(self) -> None:
        if not isinstance(self.inputs, tuple) or any(not isinstance(row, CashFlowInput) for row in self.inputs):
            raise CompanyAnalysisContractError("cash flow derivation inputs must be immutable")
        if self.rule_version != "quarterly-cash-flow.v2.scope_basis" or len(self.inputs) not in {1, 2}:
            raise CompanyAnalysisContractError("unsupported cash flow derivation")
        current = self.inputs[0]
        if len(self.inputs) == 1:
            if current.fiscal_quarter != 1:
                raise CompanyAnalysisContractError("only Q1 cumulative has quarterly identity")
        else:
            prior = self.inputs[1]
            if (current.fiscal_year != prior.fiscal_year or current.fiscal_quarter != prior.fiscal_quarter + 1
                    or current.statement_scope is StatementScope.UNKNOWN
                    or (current.statement_scope, current.currency, current.unit) !=
                       (prior.statement_scope, prior.currency, prior.unit)):
                raise CompanyAnalysisContractError("cash flow difference must use compatible consecutive inputs")

    def value(self, name: str) -> float | None:
        current = getattr(self.inputs[0], name)
        prior = getattr(self.inputs[1], name) if len(self.inputs) == 2 else 0.0
        if current is None or prior is None:
            return None
        result = current - prior
        return result if math.isfinite(result) else None

    def to_dict(self) -> dict[str, Any]:
        return {"schema": "financial_cash_flow_derivation.v1", "rule_version": self.rule_version,
                "method": "Q1_IDENTITY" if len(self.inputs) == 1 else "YTD_DIFFERENCE",
                "inputs": [row.to_dict() for row in self.inputs],
                "input_publication_clocks": "NOT_RECONSTRUCTED_FROM_ANALYSIS_CUTOFF"}

    @property
    def revision(self) -> str:
        content = json.dumps(self.to_dict(), sort_keys=True, separators=(",", ":"), ensure_ascii=False)
        return "cashflow_v2_" + hashlib.sha256(content.encode()).hexdigest()[:24]

    @classmethod
    def from_dict(cls, raw: object) -> CashFlowDerivation:
        if not isinstance(raw, dict) or raw.get("schema") != "financial_cash_flow_derivation.v1":
            raise CompanyAnalysisContractError("invalid cash flow derivation receipt")
        rows = raw.get("inputs")
        if not isinstance(rows, list):
            raise CompanyAnalysisContractError("cash flow derivation inputs must be an array")
        result = cls(tuple(CashFlowInput.from_dict(row) for row in rows), raw.get("rule_version"))
        if raw != result.to_dict():
            raise CompanyAnalysisContractError("cash flow derivation receipt is inconsistent")
        return result


#: A YoY whose prior-year comparative lies exactly one calendar year earlier.
PRIOR_YEAR_SAME_DURATION = "SAME_FLOW_DURATION_PRIOR_YEAR"
#: A YoY over a 52/53-week fiscal calendar's prior year (receipt rule v3, G9 2026-10-14).
PRIOR_YEAR_FISCAL_CALENDAR = "FISCAL_CALENDAR_PRIOR_YEAR"
#: How far a 52/53-week fiscal calendar moves a year's boundaries and its length, in days.
FISCAL_CALENDAR_TOLERANCE_DAYS = 7


def prior_year_match(current: dict[str, Any], prior: dict[str, Any], rule: str) -> str | None:
    """How a flow's prior-year comparative lines up under receipt ``rule``, or None.

    ``PRIOR_YEAR_SAME_DURATION`` when each boundary is exactly one calendar year earlier. Under
    v3 also ``PRIOR_YEAR_FISCAL_CALENDAR`` when a 52/53-week fiscal calendar moves them: each
    boundary within ``FISCAL_CALENDAR_TOLERANCE_DAYS`` of one year earlier and the two lengths
    within as many days (NVDA FY2026 2025-01-27..2026-01-25 against FY2025 2024-01-29..2025-01-26;
    a 53-week year is 371 days against 364). The fiscal slot itself is the selection's (fy - 1,
    same quarter) — this checks only that the filed periods are that slot.
    """
    if any(side.get(key) is None for side in (current, prior) for key in ("start", "end")):
        return None
    pairs = []
    for boundary in ("start", "end"):
        day = date.fromisoformat(current[boundary])
        try:
            expected = day.replace(year=day.year - 1)
        except ValueError:
            expected = day.replace(year=day.year - 1, day=28)
        pairs.append((expected, date.fromisoformat(prior[boundary])))
    if all(expected == actual for expected, actual in pairs):
        return PRIOR_YEAR_SAME_DURATION
    if rule != FinancialFlowReceipt.RULE:
        return None
    lengths = [
        (date.fromisoformat(side["end"]) - date.fromisoformat(side["start"])).days
        for side in (current, prior)
    ]
    within = all(abs((actual - expected).days) <= FISCAL_CALENDAR_TOLERANCE_DAYS
                 for expected, actual in pairs)
    if within and abs(lengths[0] - lengths[1]) <= FISCAL_CALENDAR_TOLERANCE_DAYS:
        return PRIOR_YEAR_FISCAL_CALENDAR
    return None


@dataclass(frozen=True)
class FinancialFlowReceipt:
    """Immutable selected SEC duration inputs, before derived ratios are calculated.

    Canonical JSON keeps nested inputs immutable. Filing dates describe the source, not
    the instant at which this system could read it. This receipt is not an execution input.
    """

    canonical_json: str

    FIELDS = ("revenue", "operating_profit", "net_income", "gross_profit",
              "operating_cash_flow", "capital_expenditure", "eps", "interest_paid")
    RULE = "sec-financial-flow.v3.fiscal_calendar_yoy"
    #: The rules a stored receipt may name, each verified by its own YoY matching
    #: (``prior_year_match``): v2 exact calendar-year boundaries, v3 also a 52/53-week calendar.
    RULES = ("sec-financial-flow.v2.exact_duration", RULE)

    def __post_init__(self) -> None:
        try:
            raw = json.loads(self.canonical_json)
            if (not isinstance(raw, dict) or raw.get("schema") != "financial_flow_receipt.v1"
                    or set(raw) != {"schema", "rule_version", "publication_clock", "cik", "fiscal_year", "fiscal_quarter", "currency", "unit", "fields", "prior_year_fields", "derived_fields"}
                    or raw.get("rule_version") not in self.RULES
                    or raw.get("publication_clock") != "SEC_FILED_DATE_NOT_SYSTEM_AVAILABILITY"
                    or type(raw.get("cik")) is not int or raw["cik"] <= 0
                    or type(raw.get("fiscal_year")) is not int or raw["fiscal_year"] < 1900
                    or raw.get("fiscal_quarter") not in (None, 1, 2, 3, 4)
                    or (raw.get("fiscal_quarter") is not None and type(raw["fiscal_quarter"]) is not int)
                    or not _iso_currency(raw.get("currency"))
                    or type(raw.get("unit")) is not int or raw["unit"] != 1
                    or not isinstance(raw.get("fields"), dict) or set(raw["fields"]) != set(self.FIELDS)
                    or not isinstance(raw.get("prior_year_fields"), dict)
                    or set(raw["prior_year_fields"]) != {"revenue", "operating_profit", "net_income"}):
                raise ValueError("invalid identity")
            for name, row in (*raw["fields"].items(), *raw["prior_year_fields"].items()):
                if not isinstance(row, dict) or set(row) != {"value", "basis", "start", "end", "method", "reason", "inputs", "excluded_predecessor"}:
                    raise ValueError("invalid flow shape")
                value = _finite(row["value"], f"flow receipt {name}")
                inputs = row["inputs"]
                if not isinstance(inputs, list) or len(inputs) > 2:
                    raise ValueError("invalid selected sources")
                excluded = row["excluded_predecessor"]
                for source in [*inputs, *([excluded] if excluded is not None else [])]:
                    if not isinstance(source, dict) or set(source) != {"start", "end", "val", "fy", "fp", "form", "filed", "frame", "accn", "first_filed", "amended", "taxonomy", "concept", "unit"}:
                        raise ValueError("invalid SEC source fact")
                    # us-gaap (USD) or ifrs-full (the IFRS filer's reporting currency); every amount
                    # is in the receipt's one currency — a receipt never mixes units.
                    currency = raw["currency"]
                    if (source["taxonomy"] not in ("us-gaap", "ifrs-full")
                            or not isinstance(source["concept"], str) or not source["concept"].strip()
                            or source["unit"] != (f"{currency}/shares" if name == "eps" else currency)):
                        raise ValueError("unverified SEC source concept/unit")
                    if _finite(source["val"], "SEC source value") is None:
                        raise ValueError("missing SEC source value")
                    if date.fromisoformat(source["start"]) >= date.fromisoformat(source["end"]):
                        raise ValueError("invalid SEC source duration")
                    for clock in ("filed", "first_filed"):
                        if source[clock] not in (None, ""):
                            date.fromisoformat(source[clock])
                    if type(source["amended"]) is not bool:
                        raise ValueError("invalid SEC amendment")
                method = row["method"]
                if excluded is not None and (method != "YTD_UNRESOLVED" or name == "eps"):
                    raise ValueError("invalid excluded predecessor")
                if method == "YTD_UNRESOLVED":
                    if not inputs:
                        raise ValueError("unresolved YTD requires its retained source")
                    current = inputs[0]
                    rejection = ("COMPATIBLE_PREDECESSOR_YTD_MISSING" if excluded is None
                                 else "YTD_START_MISMATCH" if excluded["start"] != current["start"]
                                 else "YTD_DURATION_MISMATCH" if not 80 <= (date.fromisoformat(current["end"]) - date.fromisoformat(excluded["end"])).days <= 100
                                 else "NONFINITE_ARITHMETIC" if not math.isfinite(current["val"] - excluded["val"]) else None)
                    if rejection is None or row["reason"] != rejection:
                        raise ValueError("invalid YTD exclusion reason")
                if method == "INPUT_MISSING":
                    if inputs or value is not None or any(row[key] is not None for key in ("basis", "start", "end")) or row["reason"] != "INPUT_MISSING":
                        raise ValueError("missing input was normalised")
                    continue
                if not inputs or row["basis"] not in PERIOD_BASES:
                    raise ValueError("flow basis is missing")
                current = inputs[0]
                expected_start, expected_end = current["start"], current["end"]
                expected_value = current["val"]
                if method == "YTD_DIFFERENCE":
                    if (name == "eps" or len(inputs) != 2 or current["start"] != inputs[1]["start"]
                            or inputs[1]["end"] >= current["end"] or row["basis"] != PERIOD_BASIS_QUARTER_3M):
                        raise ValueError("incompatible YTD difference")
                    expected_start = (date.fromisoformat(inputs[1]["end"]) + timedelta(days=1)).isoformat()
                    expected_value -= inputs[1]["val"]
                elif method not in {"DIRECT_ANNUAL", "DIRECT_QUARTER", "YTD_UNRESOLVED", "NON_ADDITIVE_EPS"} or len(inputs) != 1:
                    raise ValueError("unsupported flow method")
                expected_basis = {"DIRECT_ANNUAL": PERIOD_BASIS_ANNUAL, "DIRECT_QUARTER": PERIOD_BASIS_QUARTER_3M,
                                  "YTD_UNRESOLVED": PERIOD_BASIS_YTD, "NON_ADDITIVE_EPS": PERIOD_BASIS_YTD}.get(method, PERIOD_BASIS_QUARTER_3M)
                if row["basis"] != expected_basis or (row["start"], row["end"]) != (expected_start, expected_end):
                    raise ValueError("flow duration differs from sources")
                duration = (date.fromisoformat(expected_end) - date.fromisoformat(expected_start)).days
                if ((method == "DIRECT_ANNUAL" and (raw["fiscal_quarter"] is not None or not 350 <= duration <= 385))
                        or (method in {"DIRECT_QUARTER", "YTD_DIFFERENCE"} and (raw["fiscal_quarter"] is None or not 79 <= duration <= 100))
                        or (method in {"YTD_UNRESOLVED", "NON_ADDITIVE_EPS"} and (raw["fiscal_quarter"] not in (2, 3) or not (165 <= duration <= 200 or 255 <= duration <= 295)))):
                    raise ValueError("flow basis contradicts duration")
                if method == "NON_ADDITIVE_EPS":
                    if name != "eps" or value is not None or row["reason"] != "EPS_DENOMINATOR_NOT_ADDITIVE":
                        raise ValueError("invalid EPS exclusion")
                elif value != expected_value or not math.isfinite(expected_value):
                    raise ValueError("flow value differs from selected sources")
                elif (method == "YTD_UNRESOLVED" and not isinstance(row["reason"], str)) or (method not in {"YTD_UNRESOLVED"} and row["reason"] is not None):
                    raise ValueError("flow explanation is inconsistent")
            fields, derived = raw["fields"], raw["derived_fields"]
            names = {"free_cash_flow", "interest_coverage", "gross_margin_pct", "revenue_yoy_pct", "operating_profit_yoy_pct", "net_income_yoy_pct"}
            if not isinstance(derived, dict) or set(derived) != names:
                raise ValueError("invalid derived flow fields")
            for name, row in derived.items():
                if not isinstance(row, dict) or set(row) != {"value", "reason", "method", "input_fields"}:
                    raise ValueError("invalid derived field shape")
                value = _finite(row["value"], f"derived flow {name}")
                if value is None:
                    if row["reason"] not in {"INPUT_MISSING", "FLOW_DURATION_MISMATCH", "FLOW_BASIS_MISMATCH", "ZERO_DENOMINATOR", "NON_POSITIVE_DENOMINATOR", "PRIOR_YEAR_DURATION_MISMATCH", "NONFINITE_ARITHMETIC"}:
                        raise ValueError("derived flow needs exclusion reason")
                elif row["reason"] is not None:
                    raise ValueError("derived value contradicts exclusion")
                if name.endswith("_yoy_pct"):
                    field_name = name.removesuffix("_yoy_pct")
                    top, bottom = fields[field_name], raw["prior_year_fields"][field_name]
                    matched = prior_year_match(top, bottom, raw["rule_version"])
                    method = matched or PRIOR_YEAR_SAME_DURATION
                    input_fields = [field_name, "prior_year_fields/" + field_name]
                    compatible = top["basis"] == bottom["basis"] and matched is not None
                    valid_denominator = bottom["value"] is not None and bottom["value"] > 0
                else:
                    numerator, denominator, method = {
                        "free_cash_flow": ("operating_cash_flow", "capital_expenditure", "OCF_MINUS_ABSOLUTE_CAPEX"),
                        "interest_coverage": ("operating_profit", "interest_paid", "OPERATING_PROFIT_OVER_CASH_INTEREST_PAID_PROXY"),
                        "gross_margin_pct": ("gross_profit", "revenue", "SAME_FLOW_DURATION_GROSS_MARGIN"),
                    }[name]
                    top, bottom = fields[numerator], fields[denominator]
                    input_fields = [numerator, denominator]
                    compatible = top["basis"] is not None and all(top[key] == bottom[key] for key in ("basis", "start", "end"))
                    valid_denominator = name == "free_cash_flow" or bottom["value"] not in (None, 0)
                expected = None
                if compatible and top["value"] is not None and bottom["value"] is not None and valid_denominator:
                    a, b = top["value"], bottom["value"]
                    expected = ((a - b) / b * 100 if name.endswith("_yoy_pct") else a - abs(b)
                                if name == "free_cash_flow" else a / abs(b) if name == "interest_coverage" else a / b * 100)
                    if not math.isfinite(expected):
                        expected = None
                if value != expected or row["method"] != method or row["input_fields"] != input_fields:
                    raise ValueError("derived flow differs from original inputs")
            if self.canonical_json != json.dumps(raw, sort_keys=True, ensure_ascii=False, separators=(",", ":"), allow_nan=False):
                raise ValueError("noncanonical receipt")
        except (TypeError, KeyError, ValueError, OverflowError) as exc:
            raise CompanyAnalysisContractError(f"invalid financial flow receipt: {exc}") from exc

    def to_dict(self) -> dict[str, Any]:
        return json.loads(self.canonical_json)

    @classmethod
    def from_dict(cls, raw: object) -> FinancialFlowReceipt:
        try:
            return cls(json.dumps(raw, sort_keys=True, ensure_ascii=False, separators=(",", ":"), allow_nan=False))
        except CompanyAnalysisContractError:
            raise
        except (TypeError, ValueError) as exc:
            raise CompanyAnalysisContractError("invalid financial flow receipt") from exc

    @property
    def sha256(self) -> str:
        return hashlib.sha256(self.canonical_json.encode()).hexdigest()

    def field(self, name: str) -> dict[str, Any]:
        return self.to_dict()["fields"][name]

    def basis(self, name: str) -> str:
        if name == "free_cash_flow":
            ocf, capex = self.field("operating_cash_flow"), self.field("capital_expenditure")
            return (ocf["basis"] or "") if all(ocf[key] == capex[key] for key in ("basis", "start", "end")) else ""
        return self.field(name)["basis"] or ""


@dataclass(frozen=True)
class FinancialPeriod:
    """한 보고 기간의 정규화 재무. **기간 basis 는 계정군마다 다르므로 따로 각인한다**(SC-4).

    :attr:`income_basis` = 손익 계정(매출·영업이익·순이익·매출총이익률·EPS·YoY)의 기간,
    :attr:`cash_flow_basis` = 현금흐름 계정(영업현금·FCF·이자지급)의 기간이다. 두 값이 다르면
    화면은 그 사실을 그대로 말해야 한다 — 같은 행에 3개월 매출과 9개월 영업현금을 라벨 없이
    나란히 두면 분기 실적을 오독한다. 재무상태표 계정(자산·부채·자본·차입/현금)은 언제나
    기간 말 **잔액**이라 basis 축이 없다.

    새 ``flow_receipt``가 있으면 계정별 실제 기간이 정본이며 두 묶음 라벨보다 우선한다.
    빈 문자열은 basis 미표기 구 저장본 또는 새 계정군의 혼합/미확인이다. 소비자는 그것을
    특정 basis 로 가정하지 말고 "기간 미확인"으로 표시한다.
    """

    period: str
    period_type: str
    fiscal_year: int
    fiscal_quarter: int | None
    statement_scope: StatementScope
    currency: str
    unit: int
    source_revision: str
    coverage: float
    proxy_fields: tuple[str, ...]
    revenue: float | None = None
    operating_profit: float | None = None
    net_income: float | None = None
    total_assets: float | None = None
    total_liabilities: float | None = None
    total_equity: float | None = None
    capital_stock: float | None = None
    operating_cash_flow: float | None = None
    free_cash_flow: float | None = None
    eps: float | None = None
    roa_pct: float | None = None
    debt_ratio_pct: float | None = None
    current_ratio_pct: float | None = None
    gross_margin_pct: float | None = None
    revenue_yoy_pct: float | None = None
    operating_profit_yoy_pct: float | None = None
    net_income_yoy_pct: float | None = None
    # 순차입금 축(additive · FINANCIAL_BALANCE_FIELDS). 차입 라인이 하나도 없는 회사는 재무제표에
    # 그 계정 자체가 없다 — 그때 ``net_debt`` 은 0 이 아니라 None 이다("무차입"과 "미수집"을
    # 구분할 수 없으므로 지어내지 않는다). 산출식은 정규화 producer 가 소유한다.
    cash_and_equivalents: float | None = None
    short_term_financial_assets: float | None = None
    short_term_borrowings: float | None = None
    bonds_payable: float | None = None
    long_term_borrowings: float | None = None
    interest_paid: float | None = None
    interest_coverage: float | None = None
    net_debt: float | None = None
    # 기간 basis(SC-4 · additive). ""=구 저장본 미표기. 값 목록 = :data:`PERIOD_BASES`.
    income_basis: str = ""
    cash_flow_basis: str = ""
    cash_flow_derivation: CashFlowDerivation | None = None
    flow_receipt: FinancialFlowReceipt | None = None

    def __post_init__(self) -> None:
        _text(self.period, "period")
        if self.period_type not in _PERIOD_TYPES:
            raise CompanyAnalysisContractError("period_type must be ANNUAL or QUARTERLY")
        if isinstance(self.fiscal_year, bool) or not isinstance(self.fiscal_year, int) or self.fiscal_year < 1900:
            raise CompanyAnalysisContractError("fiscal_year must be a valid year")
        if self.period_type == "ANNUAL" and self.fiscal_quarter is not None:
            raise CompanyAnalysisContractError("annual period cannot have fiscal_quarter")
        if self.period_type == "QUARTERLY" and (
            type(self.fiscal_quarter) is not int or self.fiscal_quarter not in {1, 2, 3, 4}
        ):
            raise CompanyAnalysisContractError("quarterly period requires fiscal_quarter 1..4")
        if not isinstance(self.statement_scope, StatementScope):
            raise CompanyAnalysisContractError("statement_scope must be StatementScope")
        _text(self.currency, "currency")
        if isinstance(self.unit, bool) or not isinstance(self.unit, int) or self.unit <= 0:
            raise CompanyAnalysisContractError("unit must be a positive integer")
        _text(self.source_revision, "source_revision")
        if (
            isinstance(self.coverage, bool)
            or not isinstance(self.coverage, (int, float))
            or not math.isfinite(self.coverage)
            or not 0 <= self.coverage <= 1
        ):
            raise CompanyAnalysisContractError("coverage must be finite and between 0 and 1")
        if (
            not isinstance(self.proxy_fields, tuple)
            or len(set(self.proxy_fields)) != len(self.proxy_fields)
            or any(name not in FINANCIAL_METRIC_FIELDS for name in self.proxy_fields)
        ):
            raise CompanyAnalysisContractError(
                "proxy_fields must be a unique tuple of known financial metric names"
            )
        for name in (*FINANCIAL_METRIC_FIELDS, *FINANCIAL_BALANCE_FIELDS):
            _finite(getattr(self, name), name)
        if self.flow_receipt is not None:
            if not isinstance(self.flow_receipt, FinancialFlowReceipt):
                raise CompanyAnalysisContractError("flow receipt must be immutable and typed")
            receipt = self.flow_receipt.to_dict()
            if ((receipt["fiscal_year"], receipt["fiscal_quarter"], receipt["currency"], receipt["unit"]) !=
                    (self.fiscal_year, self.fiscal_quarter, self.currency, self.unit)
                    or self.statement_scope is not StatementScope.CONSOLIDATED
                    or not self.source_revision.startswith(f"sec:{receipt['cik']}:{self.fiscal_year}:{'FY' if self.fiscal_quarter is None else 'Q' + str(self.fiscal_quarter)}:")
                    or not self.source_revision.endswith(":flow_v2=" + self.flow_receipt.sha256)):
                raise CompanyAnalysisContractError("flow receipt identity differs from financial period")
            for name in set(FinancialFlowReceipt.FIELDS) & {*FINANCIAL_METRIC_FIELDS, *FINANCIAL_BALANCE_FIELDS}:
                if getattr(self, name) != receipt["fields"][name]["value"]:
                    raise CompanyAnalysisContractError("financial flow value differs from original receipt")
            for name, row in receipt["derived_fields"].items():
                if getattr(self, name) != row["value"]:
                    raise CompanyAnalysisContractError("derived financial value differs from flow receipt")
        for name in ("income_basis", "cash_flow_basis"):
            value = getattr(self, name)
            if not isinstance(value, str) or (value and value not in PERIOD_BASES):
                raise CompanyAnalysisContractError(
                    f"{name} must be '' (unlabelled) or one of {sorted(PERIOD_BASES)}"
                )
        if self.period_type == "ANNUAL" and PERIOD_BASIS_QUARTER_3M in {
            self.income_basis, self.cash_flow_basis
        }:
            raise CompanyAnalysisContractError("annual period cannot carry a quarterly basis")
        if self.cash_flow_derivation is not None:
            receipt = self.cash_flow_derivation
            if not isinstance(receipt, CashFlowDerivation):
                raise CompanyAnalysisContractError("cash flow derivation must be typed")
            current = receipt.inputs[0]
            if (self.period_type != "QUARTERLY" or self.cash_flow_basis != PERIOD_BASIS_QUARTER_3M
                    or (self.period, self.income_basis, self.operating_profit) !=
                       (current.period, current.income_basis, current.operating_profit)
                    or (self.fiscal_year, self.fiscal_quarter, self.statement_scope, self.currency, self.unit) !=
                       (current.fiscal_year, current.fiscal_quarter, current.statement_scope, current.currency, current.unit)
                    or self.source_revision != receipt.revision):
                raise CompanyAnalysisContractError("cash flow derivation does not match the period")
            if any(getattr(self, name) != receipt.value(name)
                   for name in ("operating_cash_flow", "free_cash_flow", "interest_paid")):
                raise CompanyAnalysisContractError("cash flow amounts do not match original inputs")

    def to_dict(self) -> dict[str, Any]:
        return {
            "period": self.period,
            "period_type": self.period_type,
            "fiscal_year": self.fiscal_year,
            "fiscal_quarter": self.fiscal_quarter,
            "statement_scope": self.statement_scope.value,
            "currency": self.currency,
            "unit": self.unit,
            "source_revision": self.source_revision,
            "coverage": self.coverage,
            "proxy_fields": list(self.proxy_fields),
            "income_basis": self.income_basis,
            "cash_flow_basis": self.cash_flow_basis,
            **({"cash_flow_derivation": self.cash_flow_derivation.to_dict()} if self.cash_flow_derivation is not None else {}),
            **({"flow_receipt": self.flow_receipt.to_dict()} if self.flow_receipt is not None else {}),
            **{
                name: getattr(self, name)
                for name in (*FINANCIAL_METRIC_FIELDS, *FINANCIAL_BALANCE_FIELDS)
            },
        }

    @classmethod
    def from_dict(cls, raw: object) -> FinancialPeriod:
        if not isinstance(raw, dict):
            raise CompanyAnalysisContractError("financial period must be an object")
        try:
            scope = StatementScope(cast(str, raw.get("statement_scope")))
        except (TypeError, ValueError) as exc:
            raise CompanyAnalysisContractError("unknown statement_scope") from exc
        return cls(
            period=cast(str, raw.get("period")), period_type=cast(str, raw.get("period_type")),
            fiscal_year=cast(int, raw.get("fiscal_year")),
            fiscal_quarter=cast("int | None", raw.get("fiscal_quarter")),
            statement_scope=scope, currency=cast(str, raw.get("currency")),
            unit=cast(int, raw.get("unit")),
            source_revision=cast(str, raw.get("source_revision")),
            cash_flow_derivation=(CashFlowDerivation.from_dict(raw["cash_flow_derivation"])
                                  if raw.get("cash_flow_derivation") is not None else None),
            flow_receipt=(FinancialFlowReceipt.from_dict(raw["flow_receipt"])
                          if raw.get("flow_receipt") is not None else None),
            coverage=cast(float, raw.get("coverage")),
            proxy_fields=(
                tuple(raw.get("proxy_fields", ()))
                if isinstance(raw.get("proxy_fields"), list)
                else cast("tuple[str, ...]", raw.get("proxy_fields"))
            ),
            # 구 저장본에는 basis 키가 없다 — "" 로 남겨 "미표기"임을 소비자가 알게 한다.
            income_basis=raw.get("income_basis") or "",
            cash_flow_basis=raw.get("cash_flow_basis") or "",
            **{
                name: raw.get(name)
                for name in (*FINANCIAL_METRIC_FIELDS, *FINANCIAL_BALANCE_FIELDS)
            },
        )


@dataclass(frozen=True)
class FilingFinding:
    finding_id: str
    category: str
    importance: str
    text: str
    filing_item: str | None = None
    evidence_basis: str | None = None
    # Best-effort structural address inside the fetched source (section/table row/block).  This is
    # not a byte offset: HTML/XHTML normalization changes offsets, while the section+block locator
    # remains readable in cached audit artifacts.  Legacy records omit it.
    source_locator: str | None = None
    # Importance describes the fact's relevance, never its adverse direction. Legacy rows
    # omit this assessment and must be re-assessed from evidence before risk consumption.
    risk_level: str | None = None
    confirmation_status: str | None = None
    impact_direction: str | None = None
    extraction_revision: str | None = None
    source_fingerprint: str | None = None

    def __post_init__(self) -> None:
        _text(self.finding_id, "filing finding_id")
        if not self.finding_id.startswith("F-"):
            raise CompanyAnalysisContractError("filing finding_id must start with F-")
        _text(self.category, "filing finding category")
        if self.importance not in {"CRITICAL", "HIGH", "MEDIUM", "INFO"}:
            raise CompanyAnalysisContractError("unknown filing finding importance")
        _text(self.text, "filing finding text")
        _optional_text(self.filing_item, "filing finding item")
        _optional_text(self.source_locator, "filing finding source_locator")
        if self.risk_level is not None and self.risk_level not in _RISK_LEVELS:
            raise CompanyAnalysisContractError("unknown filing finding risk_level")
        if self.confirmation_status is not None and self.confirmation_status not in {
            "CONFIRMED", "REFERENCE", "RESOLVED", "NEGATED", "UNKNOWN",
        }:
            raise CompanyAnalysisContractError("unknown filing finding confirmation_status")
        if self.impact_direction is not None and self.impact_direction not in {
            "ADVERSE", "FAVORABLE", "MIXED", "UNKNOWN",
        }:
            raise CompanyAnalysisContractError("unknown filing finding impact_direction")
        if self.risk_level in {"CRITICAL", "RISK", "CAUTION"} and (
            self.confirmation_status != "CONFIRMED" or self.impact_direction not in {"ADVERSE", "MIXED"}
        ):
            raise CompanyAnalysisContractError("adverse filing risk requires confirmed adverse evidence")
        for name in ("extraction_revision", "source_fingerprint"):
            _optional_text(getattr(self, name), f"filing finding {name}")
        if self.evidence_basis is not None and self.evidence_basis not in {
            "BODY", "METADATA", "STRUCTURED",
        }:
            raise CompanyAnalysisContractError("unknown filing finding evidence_basis")

    def to_dict(self) -> dict[str, str]:
        doc = {
            "finding_id": self.finding_id,
            "category": self.category,
            "importance": self.importance,
            "text": self.text,
        }
        if self.filing_item is not None:
            doc["filing_item"] = self.filing_item
        if self.evidence_basis is not None:
            doc["evidence_basis"] = self.evidence_basis
        if self.source_locator is not None:
            doc["source_locator"] = self.source_locator
        for name in (
            "risk_level", "confirmation_status", "impact_direction",
            "extraction_revision", "source_fingerprint",
        ):
            value = getattr(self, name)
            if value is not None:
                doc[name] = value
        return doc

    @classmethod
    def from_dict(cls, raw: object) -> FilingFinding:
        if not isinstance(raw, dict):
            raise CompanyAnalysisContractError("filing finding must be an object")
        return cls(
            finding_id=cast('str', raw.get("finding_id")), category=cast('str', raw.get("category")),
            importance=cast('str', raw.get("importance")), text=cast('str', raw.get("text")),
            filing_item=raw.get("filing_item"),
            evidence_basis=raw.get("evidence_basis"),
            source_locator=raw.get("source_locator"),
            risk_level=raw.get("risk_level"),
            confirmation_status=raw.get("confirmation_status"),
            impact_direction=raw.get("impact_direction"),
            extraction_revision=raw.get("extraction_revision"),
            source_fingerprint=raw.get("source_fingerprint"),
        )


@dataclass(frozen=True)
class FilingDigest:
    """공시 원문을 로컬 LLM 이 읽어 만든 **서술 메타데이터**(DK-3).

    권한 경계: 이 값은 사람이 원문을 빨리 훑기 위한 요약·키워드일 뿐이다. ``risk_level``·
    ``deterministic_block_reasons``·``findings`` 같은 **판정 축을 만들거나 덮지 않는다**
    (LLM = Advisor 불변). 소비자는 표시·프롬프트 투영에만 쓴다.

    ``source_doc_fingerprint`` 는 요약이 읽은 원문의 신원(sha256 앞 16)이라, 원문이 바뀌면
    옛 요약이 새 공시에 붙지 않는다. ``model``·``prompt_revision`` 도 같은 이유로 함께 각인한다.
    """

    summary: str
    keywords: tuple[str, ...]
    model: str
    prompt_revision: str
    source_doc_fingerprint: str
    created_at: str
    cited_finding_ids: tuple[str, ...] = field(default_factory=tuple)

    def __post_init__(self) -> None:
        _text(self.summary, "filing digest summary")
        if len(self.summary) > 600:
            raise CompanyAnalysisContractError("filing digest summary must be <= 600 chars")
        if not isinstance(self.keywords, tuple) or any(
            not isinstance(item, str) or not item.strip() for item in self.keywords
        ):
            raise CompanyAnalysisContractError("filing digest keywords must be a text tuple")
        if not 1 <= len(self.keywords) <= 8:
            raise CompanyAnalysisContractError("filing digest keywords must hold 1..8 items")
        if any(len(item) > 40 for item in self.keywords):
            raise CompanyAnalysisContractError("filing digest keyword must be <= 40 chars")
        if len(set(self.keywords)) != len(self.keywords):
            raise CompanyAnalysisContractError("filing digest keywords must be unique")
        if not isinstance(self.cited_finding_ids, tuple) or any(
            not isinstance(item, str) or not item.strip() for item in self.cited_finding_ids
        ):
            raise CompanyAnalysisContractError(
                "filing digest cited_finding_ids must be a text tuple"
            )
        if len(set(self.cited_finding_ids)) != len(self.cited_finding_ids):
            raise CompanyAnalysisContractError("filing digest cited_finding_ids must be unique")
        _text(self.model, "filing digest model")
        _text(self.prompt_revision, "filing digest prompt_revision")
        _text(self.source_doc_fingerprint, "filing digest source_doc_fingerprint")
        _iso(self.created_at, "filing digest created_at")

    def to_dict(self) -> dict[str, Any]:
        doc: dict[str, Any] = {
            "summary": self.summary,
            "keywords": list(self.keywords),
            "model": self.model,
            "prompt_revision": self.prompt_revision,
            "source_doc_fingerprint": self.source_doc_fingerprint,
            "created_at": self.created_at,
        }
        if self.cited_finding_ids:
            doc["cited_finding_ids"] = list(self.cited_finding_ids)
        return doc

    @classmethod
    def from_dict(cls, raw: object) -> FilingDigest:
        if not isinstance(raw, dict):
            raise CompanyAnalysisContractError("filing digest must be an object")
        return cls(
            summary=cast('str', raw.get("summary")),
            keywords=(
                tuple(raw.get("keywords", ()))
                if isinstance(raw.get("keywords", ()), list)
                else raw.get("keywords", ())
            ),
            model=cast('str', raw.get("model")),
            prompt_revision=cast('str', raw.get("prompt_revision")),
            source_doc_fingerprint=cast('str', raw.get("source_doc_fingerprint")),
            created_at=cast('str', raw.get("created_at")),
            cited_finding_ids=(
                tuple(raw.get("cited_finding_ids", ()))
                if isinstance(raw.get("cited_finding_ids", ()), list)
                else raw.get("cited_finding_ids", ())
            ),
        )


@dataclass(frozen=True)
class DisclosureFact:
    receipt_no: str
    title: str
    filed_at: str
    risk_level: str
    source_revision: str
    form_type: str | None = None
    filing_items: tuple[str, ...] = field(default_factory=tuple)
    source_url: str | None = None
    # KR DART: 표제 기반 한 줄 해석(추정 숫자 없음). 구 revision 은 키 자체가 없을 수 있다.
    summary_line: str | None = None
    document_status: str | None = None
    analysis_lenses: tuple[str, ...] = field(default_factory=tuple)
    findings: tuple[FilingFinding, ...] = field(default_factory=tuple)
    deterministic_block_reasons: tuple[str, ...] = field(default_factory=tuple)
    # DK-3: 원문을 읽은 로컬 LLM 다이제스트(서술 전용 · 판정 축 무관). 구 revision 은 키가 없다.
    llm_digest: FilingDigest | None = None

    def __post_init__(self) -> None:
        _text(self.receipt_no, "receipt_no")
        _text(self.title, "disclosure title")
        _iso(self.filed_at, "filed_at")
        if self.risk_level not in _RISK_LEVELS:
            raise CompanyAnalysisContractError("unknown disclosure risk_level")
        _text(self.source_revision, "disclosure source_revision")
        _optional_text(self.form_type, "disclosure form_type")
        if not isinstance(self.filing_items, tuple) or any(
            not isinstance(item, str) or not item.strip() for item in self.filing_items
        ):
            raise CompanyAnalysisContractError("disclosure filing_items must be a text tuple")
        if len(set(self.filing_items)) != len(self.filing_items):
            raise CompanyAnalysisContractError("disclosure filing_items must be unique")
        if self.source_url is not None and not _text(
            self.source_url, "disclosure source_url"
        ).startswith(("https://", "http://")):
            raise CompanyAnalysisContractError("disclosure source_url must be HTTP(S)")
        _optional_text(self.summary_line, "disclosure summary_line")
        if self.document_status is not None and self.document_status not in {
            "PARSED", "STRUCTURED", "METADATA_ONLY", "FETCH_FAILED", "NOT_REQUESTED",
        }:
            raise CompanyAnalysisContractError("unknown disclosure document_status")
        if not isinstance(self.analysis_lenses, tuple) or any(
            not isinstance(item, str) or not item.strip() for item in self.analysis_lenses
        ):
            raise CompanyAnalysisContractError("analysis_lenses must be a text tuple")
        if len(set(self.analysis_lenses)) != len(self.analysis_lenses):
            raise CompanyAnalysisContractError("analysis_lenses must be unique")
        if not isinstance(self.findings, tuple) or any(
            not isinstance(item, FilingFinding) for item in self.findings
        ):
            raise CompanyAnalysisContractError("findings must be a FilingFinding tuple")
        finding_ids = tuple(item.finding_id for item in self.findings)
        if len(set(finding_ids)) != len(finding_ids):
            raise CompanyAnalysisContractError("filing finding ids must be unique")
        if not isinstance(self.deterministic_block_reasons, tuple) or any(
            not isinstance(item, str) or not item.strip()
            for item in self.deterministic_block_reasons
        ):
            raise CompanyAnalysisContractError(
                "deterministic_block_reasons must be a text tuple"
            )
        if len(set(self.deterministic_block_reasons)) != len(
            self.deterministic_block_reasons
        ):
            raise CompanyAnalysisContractError(
                "deterministic_block_reasons must be unique"
            )
        if self.llm_digest is not None and not isinstance(self.llm_digest, FilingDigest):
            raise CompanyAnalysisContractError("llm_digest must be a FilingDigest")

    def to_dict(self) -> dict[str, Any]:
        doc: dict[str, Any] = {
            "receipt_no": self.receipt_no,
            "title": self.title,
            "filed_at": self.filed_at,
            "risk_level": self.risk_level,
            "source_revision": self.source_revision,
        }
        if self.form_type is not None:
            doc["form_type"] = self.form_type
        if self.filing_items:
            doc["filing_items"] = list(self.filing_items)
        if self.source_url is not None:
            doc["source_url"] = self.source_url
        if self.summary_line is not None:
            doc["summary_line"] = self.summary_line
        if self.document_status is not None:
            doc["document_status"] = self.document_status
        if self.analysis_lenses:
            doc["analysis_lenses"] = list(self.analysis_lenses)
        if self.findings:
            doc["findings"] = [item.to_dict() for item in self.findings]
        if self.deterministic_block_reasons:
            doc["deterministic_block_reasons"] = list(
                self.deterministic_block_reasons
            )
        if self.llm_digest is not None:
            doc["llm_digest"] = self.llm_digest.to_dict()
        return doc

    @classmethod
    def from_dict(cls, raw: object) -> DisclosureFact:
        if not isinstance(raw, dict):
            raise CompanyAnalysisContractError("disclosure must be an object")
        return cls(
            receipt_no=cast('str', raw.get("receipt_no")), title=cast('str', raw.get("title")),
            filed_at=cast('str', raw.get("filed_at")), risk_level=cast('str', raw.get("risk_level")),
            source_revision=cast('str', raw.get("source_revision")),
            form_type=raw.get("form_type"),
            filing_items=(
                tuple(raw.get("filing_items", ()))
                if isinstance(raw.get("filing_items", ()), list)
                else raw.get("filing_items", ())
            ),
            source_url=raw.get("source_url"),
            summary_line=raw.get("summary_line"),
            document_status=raw.get("document_status"),
            analysis_lenses=(
                tuple(raw.get("analysis_lenses", ()))
                if isinstance(raw.get("analysis_lenses", ()), list)
                else raw.get("analysis_lenses", ())
            ),
            findings=tuple(
                FilingFinding.from_dict(item)
                for item in raw.get("findings", ())
            ) if isinstance(raw.get("findings", ()), list) else raw.get("findings", ()),
            deterministic_block_reasons=(
                tuple(raw.get("deterministic_block_reasons", ()))
                if isinstance(raw.get("deterministic_block_reasons", ()), list)
                else raw.get("deterministic_block_reasons", ())
            ),
            # 키 부재(구 revision) = 다이제스트 없음. 있으면 계약으로 파싱해 형태를 검증한다.
            llm_digest=(
                FilingDigest.from_dict(raw["llm_digest"])
                if raw.get("llm_digest") is not None
                else None
            ),
        )


@dataclass(frozen=True)
class CandidateAnalysisSource:
    """Candidate input identity, distinct from the later research observation clock."""

    candidate_id: str
    scan_run_id: str
    candidate_pit_cutoff: str
    input_revision: str
    interpretation: str = "LATER_RESEARCH_FROM_CANDIDATE_INPUTS"
    schema_version: str = "candidate_analysis_source.v1"
    input_document: str | None = None

    def __post_init__(self) -> None:
        for name in ("candidate_id", "scan_run_id", "input_revision"):
            _text(getattr(self, name), name)
        _iso(self.candidate_pit_cutoff, "candidate_pit_cutoff")
        if (self.schema_version not in {"candidate_analysis_source.v1", "candidate_analysis_source.v2"}
                or self.interpretation != "LATER_RESEARCH_FROM_CANDIDATE_INPUTS"):
            raise CompanyAnalysisContractError("unsupported candidate analysis source")
        if self.schema_version == "candidate_analysis_source.v1":
            if self.input_document is not None:
                raise CompanyAnalysisContractError("v1 candidate source cannot claim a preserved input document")
            return
        _text(self.input_document, "candidate input_document")
        try:
            document = json.loads(self.input_document)
            canonical = json.dumps(document, sort_keys=True, ensure_ascii=False, separators=(",", ":"), allow_nan=False)
        except (TypeError, ValueError) as exc:
            raise CompanyAnalysisContractError("invalid candidate input document") from exc
        if not isinstance(document, dict) or canonical != self.input_document:
            raise CompanyAnalysisContractError("candidate input document must be a canonical object")
        expected = "candidate_pin_" + hashlib.sha256(canonical.encode()).hexdigest()[:24]
        if self.input_revision != expected:
            raise CompanyAnalysisContractError("candidate input document fingerprint mismatch")
        if any(document.get(name) != getattr(self, name)
               for name in ("candidate_id", "scan_run_id", "candidate_pit_cutoff")):
            raise CompanyAnalysisContractError("candidate input document identity mismatch")
        if set(document) != {
            "candidate_id", "scan_run_id", "candidate_pit_cutoff", "bar_revision",
            "current_price", "current_price_asof", "market_cap_krw", "supply_snapshot",
        }:
            raise CompanyAnalysisContractError("candidate input document pin fields are incomplete or unknown")
        _text(document["bar_revision"], "candidate original bar_revision")
        _iso(document["current_price_asof"], "candidate original price clock")
        _finite(document["current_price"], "candidate original price", positive=True)
        if document["current_price"] is None:
            raise CompanyAnalysisContractError("candidate original price is required")
        if document["market_cap_krw"] is not None:
            _finite(document["market_cap_krw"], "candidate original market cap", positive=True)
        if document["supply_snapshot"] is not None:
            SupplySnapshot.from_dict(document["supply_snapshot"])

    def to_dict(self) -> dict[str, str]:
        return {name: getattr(self, name) for name in self.__dataclass_fields__
                if name != "input_document" or self.input_document is not None}

    @classmethod
    def from_dict(cls, raw: object) -> CandidateAnalysisSource:
        if not isinstance(raw, dict):
            raise CompanyAnalysisContractError("candidate source must be an object")
        if not all(name in raw for name in cls.__dataclass_fields__ if name != "input_document"):
            raise CompanyAnalysisContractError("candidate source receipt is incomplete")
        return cls(**{name: raw[name] for name in cls.__dataclass_fields__ if name in raw})


@dataclass(frozen=True)
class MarketSnapshot:
    """현재가 + 이 분석이 pin 한 봉 시계열 식별자.

    ``intraday_bar_revision``/``intraday_interval`` 은 같은 revision 이 함께 저장한 **장중 봉**
    (예: 15분봉 ChartSeries)을 가리키는 additive optional pin 이다. 일봉(``bar_revision``)과
    별도 시계열이며, 없으면(장중 봉 수집 실패·미지원) 둘 다 None 으로 남는다 — 빈 시계열을
    만들지 않는다. 두 필드는 함께 있거나 함께 없어야 한다(반쪽 pin 금지).

    **주식수 블록**(``listed_shares``·``shares_basis``·``paid_in_capital_raw``·``face_value``)은
    이미 호출하고 있는 KIS ``inquire-price`` 응답에 들어 있는 값이다(추가 콜 0). BPS/PBR 의
    분모라 현재가와 **같은 스냅샷**에 실어야 시점이 어긋나지 않는다.
    ⚠️ ``listed_shares``(KIS ``lstn_stcn``)는 **보통주 상장주식수**다 — 우선주는 포함되지 않으므로
    총자본을 이 수로 나눈 BPS 는 '보통주 1주당 순자산'의 상한 근사다(우선주 자본이 분자에 남아
    있다). 그 한계를 값으로 노출하려고 ``shares_basis="COMMON_LISTED"`` 를 함께 저장한다.
    ⚠️ ``paid_in_capital_raw``(KIS ``cpfn``)는 **단위가 확정되지 않은 원값**이다 — 005930 실측이
    7,780 인데 같은 회사의 DART 자본금(``ifrs-full_IssuedCapital``)은 897,514백만원이라 자릿수가
    맞지 않는다(억원 단위 보통주 자본금으로 보이나 확정하지 않았다). **금액으로 표시하지 말 것**:
    원 단위가 확실한 자본금은 ``FinancialPeriod.capital_stock``(DART · unit 명시)이다.
    ``face_value``(``stck_fcam``)는 액면가로 원 단위다(실측 100).
    ``reference_pbr``(KIS ``pbr``)은 종목검색·HTS 에 나오는 시장 통상 PBR 이다 — G4(2026-10-14)
    부터 **참고 행**(``ValuationSnapshot.kis_reference_pbr`` 와 괴리)만 되고 주값이 아니다(2026-08-07
    'KIS 주값' 결정을 뒤집음 — PBR 은 1단 분석이 내는 정의 하나, Rust ``stock_analysis::valuation::basis``).
    ``completed_close`` = 완료 일봉 시계열(``daily_basis.completed_bar_revision``)의 마지막 봉 종가 —
    1단 밸류에이션 배수가 나누는 것과 같은 가격 기준(장중 ``price`` 가 아님). 완료 봉이 없으면 None.
    """

    price: float
    price_as_of: str
    bar_revision: str
    foreign_net_buy_krw: float | None = None
    institution_net_buy_krw: float | None = None
    intraday_bar_revision: str | None = None
    intraday_interval: str | None = None
    # Additive exact pins for every persisted minute timeframe.  Tuple keeps the frozen
    # contract hashable/deterministic; JSON projects it as {interval: bar_set_id} for readers.
    intraday_bar_revisions: tuple[tuple[str, str], ...] = field(default_factory=tuple)
    listed_shares: float | None = None
    shares_basis: str | None = None
    paid_in_capital_raw: float | None = None
    face_value: float | None = None
    reference_pbr: float | None = None
    # 가격 통화(SU-4 · additive) = KRW | USD. 구 저장본에는 키가 없어 ``None``.
    price_currency: str | None = None
    # US session-aware quote provenance. Legacy/KR records omit these additive fields.
    price_session: str | None = None
    expected_session: str | None = None
    price_status: str | None = None
    price_source: str | None = None
    provider_asof: str | None = None
    regular_close: float | None = None
    daily_basis: DailyAnalysisBasis | None = None
    completed_close: float | None = None

    candidate_source: CandidateAnalysisSource | None = None

    def __post_init__(self) -> None:
        _finite(self.price, "price", positive=True)
        _iso(self.price_as_of, "price_as_of")
        _text(self.bar_revision, "bar_revision")
        if self.candidate_source is not None:
            if not isinstance(self.candidate_source, CandidateAnalysisSource):
                raise CompanyAnalysisContractError("candidate source must be CandidateAnalysisSource")
            if self.daily_basis is None:
                raise CompanyAnalysisContractError("candidate source requires a completed daily basis receipt")
            if (datetime.fromisoformat(self.candidate_source.candidate_pit_cutoff.replace("Z", "+00:00"))
                    > datetime.fromisoformat(self.price_as_of.replace("Z", "+00:00"))):
                raise CompanyAnalysisContractError("candidate cutoff cannot follow its price observation")
            if self.candidate_source.input_document is not None:
                if self.daily_basis.market != "KR":
                    raise CompanyAnalysisContractError("candidate original input pin is KR-only")
                original = json.loads(self.candidate_source.input_document)
                if (original.get("bar_revision") != self.daily_basis.source_bar_revision
                        or original.get("current_price_asof") != self.price_as_of
                        or original.get("current_price") != self.price):
                    raise CompanyAnalysisContractError("candidate original input differs from market/basis pin")
                if (datetime.fromisoformat(self.daily_basis.cutoff.replace("Z", "+00:00"))
                        > datetime.fromisoformat(self.candidate_source.candidate_pit_cutoff.replace("Z", "+00:00"))):
                    raise CompanyAnalysisContractError("candidate chart input follows original candidate cutoff")
        if self.daily_basis is not None:
            basis = self.daily_basis
            if not isinstance(basis, DailyAnalysisBasis):
                raise CompanyAnalysisContractError("market daily_basis must be a DailyAnalysisBasis")
            expected = basis.completed_bar_revision or basis.source_bar_revision
            if self.bar_revision != expected:
                raise CompanyAnalysisContractError("market bar revision differs from daily analysis basis")
            if datetime.fromisoformat(basis.cutoff) > datetime.fromisoformat(self.price_as_of):
                raise CompanyAnalysisContractError("market daily basis is after price snapshot cutoff")
        _finite(self.foreign_net_buy_krw, "foreign_net_buy_krw")
        _finite(self.institution_net_buy_krw, "institution_net_buy_krw")
        intraday = (self.intraday_bar_revision, self.intraday_interval)
        if any(value is not None for value in intraday):
            if any(value is None for value in intraday):
                raise CompanyAnalysisContractError(
                    "intraday bar revision and interval must be all present or absent"
                )
            _text(self.intraday_bar_revision, "intraday_bar_revision")
            _text(self.intraday_interval, "intraday_interval")
        if not isinstance(self.intraday_bar_revisions, tuple) or any(
            not isinstance(pin, tuple) or len(pin) != 2 for pin in self.intraday_bar_revisions
        ):
            raise CompanyAnalysisContractError(
                "intraday_bar_revisions must be a tuple of (interval, revision) pairs"
            )
        pin_intervals: list[str] = []
        pin_map: dict[str, str] = {}
        for interval, revision in self.intraday_bar_revisions:
            _text(interval, "intraday pin interval")
            _text(revision, "intraday pin revision")
            if interval not in _INTRADAY_PIN_INTERVALS:
                raise CompanyAnalysisContractError(
                    f"intraday pins support only supported intervals {_INTRADAY_PIN_INTERVALS}"
                )
            if interval in pin_map:
                raise CompanyAnalysisContractError("intraday pin intervals must be unique")
            pin_intervals.append(interval)
            pin_map[interval] = revision
        expected_order = [value for value in _INTRADAY_PIN_INTERVALS if value in pin_map]
        if pin_intervals != expected_order:
            raise CompanyAnalysisContractError("intraday pins must use canonical order")
        if (
            self.intraday_interval is not None
            and self.intraday_interval in pin_map
            and pin_map[self.intraday_interval] != self.intraday_bar_revision
        ):
            raise CompanyAnalysisContractError(
                "legacy intraday pin must match the multi-interval pin"
            )
        _finite(self.listed_shares, "listed_shares", positive=True)
        _finite(self.paid_in_capital_raw, "paid_in_capital_raw", positive=True)
        _finite(self.face_value, "face_value", positive=True)
        _finite(self.reference_pbr, "reference_pbr")
        if self.shares_basis is not None and self.shares_basis not in _SHARES_BASES:
            raise CompanyAnalysisContractError(
                f"shares_basis must be one of {sorted(_SHARES_BASES)}"
            )
        if self.price_currency is not None and self.price_currency not in _PRICE_CURRENCIES:
            raise CompanyAnalysisContractError(
                f"price_currency must be one of {sorted(_PRICE_CURRENCIES)}"
            )
        if self.price_session is not None:
            _text(self.price_session, "price_session")
        if self.expected_session is not None:
            _text(self.expected_session, "expected_session")
        if self.price_status is not None and self.price_status not in _PRICE_STATUSES:
            raise CompanyAnalysisContractError(
                f"price_status must be one of {sorted(_PRICE_STATUSES)}"
            )
        if self.price_source is not None:
            _text(self.price_source, "price_source")
        if self.provider_asof is not None:
            _iso(self.provider_asof, "provider_asof")
        _finite(self.regular_close, "regular_close", positive=True)
        _finite(self.completed_close, "completed_close", positive=True)
        # 완료 종가는 완료 일봉 시계열의 마지막 봉이다 — 그 시계열·날짜·시각 없이 서지 않는다.
        if self.completed_close is not None and (
            self.daily_basis is None
            or self.daily_basis.completed_bar_revision is None
            or self.daily_basis.completed_through is None
            or self.daily_basis.completed_at is None
        ):
            raise CompanyAnalysisContractError(
                "completed_close requires the completed daily series, its session and its instant"
            )
        # 주식수와 그 정의는 항상 함께 간다 — 정의 없는 주식수는 소비자가 무엇으로 나눴는지
        # 모른 채 BPS 를 그린다(원칙 D: 근거 없는 값 금지).
        if (self.listed_shares is None) != (self.shares_basis is None):
            raise CompanyAnalysisContractError(
                "listed_shares and shares_basis must be all present or absent"
            )

    def to_dict(self) -> dict[str, Any]:
        intraday_pins = dict(self.intraday_bar_revisions)
        # Re-serializing a legacy record makes its one exact pin visible to new clients while
        # preserving the old fields byte-semantically.
        if self.intraday_interval is not None and self.intraday_bar_revision is not None:
            intraday_pins.setdefault(self.intraday_interval, self.intraday_bar_revision)
        return {
            "price": self.price,
            "price_as_of": self.price_as_of,
            "bar_revision": self.bar_revision,
            "foreign_net_buy_krw": self.foreign_net_buy_krw,
            "institution_net_buy_krw": self.institution_net_buy_krw,
            "intraday_bar_revision": self.intraday_bar_revision,
            "intraday_interval": self.intraday_interval,
            "intraday_bar_revisions": intraday_pins,
            "listed_shares": self.listed_shares,
            "shares_basis": self.shares_basis,
            "paid_in_capital_raw": self.paid_in_capital_raw,
            "face_value": self.face_value,
            "reference_pbr": self.reference_pbr,
            "price_currency": self.price_currency,
            "price_session": self.price_session,
            "expected_session": self.expected_session,
            "price_status": self.price_status,
            "price_source": self.price_source,
            "provider_asof": self.provider_asof,
            "regular_close": self.regular_close,
            **({"candidate_source": self.candidate_source.to_dict()} if self.candidate_source is not None else {}),
            **({"daily_basis": self.daily_basis.to_dict()} if self.daily_basis is not None else {}),
            **({"completed_close": self.completed_close} if self.completed_close is not None else {}),
        }

    @classmethod
    def from_dict(cls, raw: object) -> MarketSnapshot:
        if not isinstance(raw, dict):
            raise CompanyAnalysisContractError("market_snapshot must be an object")
        raw_pins = raw.get("intraday_bar_revisions", {})
        if raw_pins is None:
            raw_pins = {}
        if not isinstance(raw_pins, dict):
            raise CompanyAnalysisContractError("intraday_bar_revisions must be an object")
        ordered_pins = tuple(
            (interval, raw_pins[interval])
            for interval in (*_INTRADAY_PIN_INTERVALS, *sorted(set(raw_pins) - set(_INTRADAY_PIN_INTERVALS)))
            if interval in raw_pins
        )
        return cls(
            price=cast('float', raw.get("price")), price_as_of=cast('str', raw.get("price_as_of")),
            bar_revision=cast('str', raw.get("bar_revision")),
            foreign_net_buy_krw=raw.get("foreign_net_buy_krw"),
            institution_net_buy_krw=raw.get("institution_net_buy_krw"),
            intraday_bar_revision=raw.get("intraday_bar_revision"),
            intraday_interval=raw.get("intraday_interval"),
            intraday_bar_revisions=ordered_pins,
            listed_shares=raw.get("listed_shares"),
            shares_basis=raw.get("shares_basis"),
            paid_in_capital_raw=raw.get("paid_in_capital_raw"),
            face_value=raw.get("face_value"),
            reference_pbr=raw.get("reference_pbr"),
            # 구 저장본에는 키가 없다 — None(통화 미표기)이지 KRW 를 가정하지 않는다.
            price_currency=raw.get("price_currency"),
            price_session=raw.get("price_session"),
            expected_session=raw.get("expected_session"),
            price_status=raw.get("price_status"),
            price_source=raw.get("price_source"),
            provider_asof=raw.get("provider_asof"),
            regular_close=raw.get("regular_close"),
            candidate_source=(CandidateAnalysisSource.from_dict(raw["candidate_source"])
                              if raw.get("candidate_source") is not None else None),
            daily_basis=DailyAnalysisBasis.from_dict(raw["daily_basis"]) if raw.get("daily_basis") is not None else None,
            completed_close=raw.get("completed_close"),
        )


@dataclass(frozen=True)
class SupplySnapshot:
    data_date: str
    observed_at: str
    source_unit: str
    source_revision: str
    foreign_net_buy: float | None = None
    institution_net_buy: float | None = None

    def __post_init__(self) -> None:
        try:
            parsed = datetime.strptime(_text(self.data_date, "supply data_date"), "%Y-%m-%d")
        except ValueError as exc:
            raise CompanyAnalysisContractError("supply data_date must be YYYY-MM-DD") from exc
        if parsed.strftime("%Y-%m-%d") != self.data_date:
            raise CompanyAnalysisContractError("supply data_date must be canonical")
        _iso(self.observed_at, "supply observed_at")
        if self.source_unit not in {"KIS_TR_PBMN", "KRW"}:
            raise CompanyAnalysisContractError("unsupported supply source_unit")
        _text(self.source_revision, "supply source_revision")
        foreign = _finite(self.foreign_net_buy, "foreign_net_buy")
        institution = _finite(self.institution_net_buy, "institution_net_buy")
        if foreign is None and institution is None:
            raise CompanyAnalysisContractError("supply snapshot requires at least one net value")

    def to_dict(self) -> dict[str, Any]:
        return {
            "data_date": self.data_date,
            "observed_at": self.observed_at,
            "source_unit": self.source_unit,
            "source_revision": self.source_revision,
            "foreign_net_buy": self.foreign_net_buy,
            "institution_net_buy": self.institution_net_buy,
        }

    @classmethod
    def from_dict(cls, raw: object) -> SupplySnapshot:
        if not isinstance(raw, dict):
            raise CompanyAnalysisContractError("supply_snapshot must be an object")
        return cls(
            data_date=cast('str', raw.get("data_date")),
            observed_at=cast('str', raw.get("observed_at")),
            source_unit=cast('str', raw.get("source_unit")),
            source_revision=cast('str', raw.get("source_revision")),
            foreign_net_buy=raw.get("foreign_net_buy"),
            institution_net_buy=raw.get("institution_net_buy"),
        )


@dataclass(frozen=True)
class ShortInterestSnapshot:
    """공매도 잔고 스냅샷(KRX authed 소스, T+6 공시지연). 리포트·자동매매 공용 저장.

    지표 계산은 정본 ``compute_short_signal``(strategy 계층)을 재사용하므로 스캐너·리포트가 동일
    계산식을 본다(이원화 0). short_ratio_pct = 공매도잔고/상장주식수(%). rel_change_pct = lookback
    상대 변화(+급증=리스크, -급감=커버). 데이터 부족(<2일)·비유한 지표는 지어내지 않고 None. 순수
    dataclass 로 두어 base 계층(trade/shared)이 strategy 를 import 하지 않는다(단방향 의존)."""

    data_date: str
    observed_at: str
    source_revision: str
    short_ratio_pct: float
    balance_qty: float | None = None
    rel_change_pct: float | None = None
    cover_signal: bool = False
    surge_risk: bool = False
    # Cross-source denominator provenance (US FINRA balance / SEC shares). KR KRX rows do not
    # need it because their provider already emits the ratio, so legacy values remain None.
    ratio_denominator_qty: float | None = None
    ratio_denominator_date: str | None = None
    ratio_denominator_basis: str | None = None
    change_basis: str | None = None

    def __post_init__(self) -> None:
        try:
            parsed = datetime.strptime(_text(self.data_date, "short data_date"), "%Y-%m-%d")
        except ValueError as exc:
            raise CompanyAnalysisContractError("short data_date must be YYYY-MM-DD") from exc
        if parsed.strftime("%Y-%m-%d") != self.data_date:
            raise CompanyAnalysisContractError("short data_date must be canonical")
        _iso(self.observed_at, "short observed_at")
        _text(self.source_revision, "short source_revision")
        ratio = _finite(self.short_ratio_pct, "short_ratio_pct")
        if ratio is None or ratio < 0:
            raise CompanyAnalysisContractError("short_ratio_pct must be a finite non-negative number")
        balance = _finite(self.balance_qty, "short balance_qty")
        if balance is not None and balance < 0:
            raise CompanyAnalysisContractError("short balance_qty must be non-negative when present")
        _finite(self.rel_change_pct, "short rel_change_pct")
        denominator = _finite(self.ratio_denominator_qty, "short ratio_denominator_qty")
        if denominator is not None and denominator <= 0:
            raise CompanyAnalysisContractError(
                "short ratio_denominator_qty must be positive when present"
            )
        if self.ratio_denominator_date is not None:
            _calendar_date(self.ratio_denominator_date, "short ratio_denominator_date")
        for name in ("ratio_denominator_basis", "change_basis"):
            _optional_text(getattr(self, name), f"short {name}")
        denominator_fields = (
            self.ratio_denominator_qty,
            self.ratio_denominator_date,
            self.ratio_denominator_basis,
        )
        if any(value is not None for value in denominator_fields) and not all(
            value is not None for value in denominator_fields
        ):
            raise CompanyAnalysisContractError(
                "short ratio denominator qty/date/basis must travel together"
            )
        for name in ("cover_signal", "surge_risk"):
            if not isinstance(getattr(self, name), bool):
                raise CompanyAnalysisContractError(f"short {name} must be boolean")

    def to_dict(self) -> dict[str, Any]:
        return {
            "data_date": self.data_date,
            "observed_at": self.observed_at,
            "source_revision": self.source_revision,
            "short_ratio_pct": self.short_ratio_pct,
            "balance_qty": self.balance_qty,
            "rel_change_pct": self.rel_change_pct,
            "cover_signal": self.cover_signal,
            "surge_risk": self.surge_risk,
            "ratio_denominator_qty": self.ratio_denominator_qty,
            "ratio_denominator_date": self.ratio_denominator_date,
            "ratio_denominator_basis": self.ratio_denominator_basis,
            "change_basis": self.change_basis,
        }

    @classmethod
    def from_dict(cls, raw: object) -> ShortInterestSnapshot:
        if not isinstance(raw, dict):
            raise CompanyAnalysisContractError("short_interest must be an object")
        return cls(
            data_date=cast('str', raw.get("data_date")), observed_at=cast('str', raw.get("observed_at")),
            source_revision=cast('str', raw.get("source_revision")),
            short_ratio_pct=cast('float', raw.get("short_ratio_pct")), balance_qty=raw.get("balance_qty"),
            rel_change_pct=raw.get("rel_change_pct"),
            cover_signal=bool(raw.get("cover_signal", False)),
            surge_risk=bool(raw.get("surge_risk", False)),
            ratio_denominator_qty=raw.get("ratio_denominator_qty"),
            ratio_denominator_date=raw.get("ratio_denominator_date"),
            ratio_denominator_basis=raw.get("ratio_denominator_basis"),
            change_basis=raw.get("change_basis"),
        )


_OPINION_CHANGES = frozenset({"NEW", "MAINTAINED", "CHANGED"})


@dataclass(frozen=True)
class ConsensusOpinion:
    """증권사 1건의 투자의견·목표주가 원장 행(KIS ``invest-opinion`` / ``invest-opbysec``).

    실응답 확정(2026-08-02 · ``scripts/probe_kis_research_axes.py`` · 005930)::

        {'stck_bsop_date': '20260731', 'invt_opnn': 'BUY', 'invt_opnn_cls_code': '2',
         'rgbf_invt_opnn': 'BUY', 'rgbf_invt_opnn_cls_code': '3', 'mbcr_name': '삼성',
         'hts_goal_prc': '400000', 'stck_prdy_clpr': '207000', 'stck_nday_esdg': '-193000',
         'nday_dprt': '-48.25', 'stft_esdg': '-137500', 'dprt': '-34.38'}

    ``change`` 는 **의견 문자열 비교로만** 판정한다(NEW/MAINTAINED/CHANGED). 상향·하향 방향을
    만들지 않는 이유: 005930 실응답 100행에서 ``invt_opnn`` 과 ``rgbf_invt_opnn`` 의 문자열은
    100행 모두 동일한데 코드쌍은 ('2','3') 93행 / ('3','3') 7행으로 갈렸다 — 같은 'BUY' 가 두
    코드쌍에 걸쳐 있으므로 두 코드 필드가 같은 순서 척도라는 근거가 없다. 근거 없는 순위를
    붙이면 "상향"이라 표시된 화면이 거짓이 된다(원칙 A). 원문 두 개(현재·직전)를 그대로 보관해
    표면이 나란히 보여주면 사람은 방향을 즉시 읽는다.

    **두 괴리율의 기준 시점이 다르다**(2026-08-02 실측 산술 대조로 확정):
      · ``divergence_pct``(KIS ``dprt``) = (**조회 시점 현재가** - 목표가) / 목표가.
        하나증권 행 검산: (262,500 - 222,000) / 222,000 = +18.24% = 필드값.
        같은 행이라도 **조회할 때마다 값이 바뀐다** — 표면은 "지금 주가 기준"이라 표기해야 한다.
      · ``nday_divergence_pct``(KIS ``nday_dprt``) = (**발표일 종가** - 목표가) / 목표가.
        같은 행 검산: (160,700 - 222,000) / 222,000 = -27.61% = 필드값. 발표 시점 고정값이다.
    ``close_price``(``stck_prdy_clpr``)는 nday 쪽의 분자 종가이지 현재가가 아니다.
    """

    date: str
    firm: str
    opinion: str
    change: str
    opinion_code: str | None = None
    prior_opinion: str | None = None
    prior_opinion_code: str | None = None
    target_price: float | None = None
    close_price: float | None = None
    divergence_pct: float | None = None
    nday_divergence_pct: float | None = None
    source_tr: str | None = None

    def __post_init__(self) -> None:
        _calendar_date(self.date, "consensus opinion date")
        _text(self.firm, "consensus opinion firm")
        _text(self.opinion, "consensus opinion")
        if self.change not in _OPINION_CHANGES:
            raise CompanyAnalysisContractError(
                f"consensus opinion change must be one of {sorted(_OPINION_CHANGES)}"
            )
        for name in ("opinion_code", "prior_opinion", "prior_opinion_code", "source_tr"):
            _optional_text(getattr(self, name), f"consensus opinion {name}")
        if self.change == "NEW" and self.prior_opinion is not None:
            raise CompanyAnalysisContractError("NEW consensus opinion cannot carry a prior opinion")
        if self.change != "NEW" and self.prior_opinion is None:
            raise CompanyAnalysisContractError(
                "MAINTAINED/CHANGED consensus opinion requires a prior opinion"
            )
        if self.change == "MAINTAINED" and self.prior_opinion != self.opinion:
            raise CompanyAnalysisContractError("MAINTAINED requires an identical prior opinion")
        if self.change == "CHANGED" and self.prior_opinion == self.opinion:
            raise CompanyAnalysisContractError("CHANGED requires a different prior opinion")
        _finite(self.target_price, "consensus target_price", positive=True)
        _finite(self.close_price, "consensus close_price", positive=True)
        _finite(self.divergence_pct, "consensus divergence_pct")
        _finite(self.nday_divergence_pct, "consensus nday_divergence_pct")

    def to_dict(self) -> dict[str, Any]:
        return {
            "date": self.date,
            "firm": self.firm,
            "opinion": self.opinion,
            "change": self.change,
            "opinion_code": self.opinion_code,
            "prior_opinion": self.prior_opinion,
            "prior_opinion_code": self.prior_opinion_code,
            "target_price": self.target_price,
            "close_price": self.close_price,
            "divergence_pct": self.divergence_pct,
            "nday_divergence_pct": self.nday_divergence_pct,
            "source_tr": self.source_tr,
        }

    @classmethod
    def from_dict(cls, raw: object) -> ConsensusOpinion:
        if not isinstance(raw, dict):
            raise CompanyAnalysisContractError("consensus opinion must be an object")
        return cls(
            date=cast('str', raw.get("date")), firm=cast('str', raw.get("firm")), opinion=cast('str', raw.get("opinion")),
            change=cast('str', raw.get("change")), opinion_code=raw.get("opinion_code"),
            prior_opinion=raw.get("prior_opinion"),
            prior_opinion_code=raw.get("prior_opinion_code"),
            target_price=raw.get("target_price"), close_price=raw.get("close_price"),
            divergence_pct=raw.get("divergence_pct"),
            nday_divergence_pct=raw.get("nday_divergence_pct"),
            source_tr=raw.get("source_tr"),
        )


# 목표주가 요약의 **최신성 창**(일). 창 밖 목표가는 요약 통계에서 빼고 ``targets_stale`` 로 표기한다.
# 근거(실측 2026-08-02 · 319400 현대무벡스): 의견 10건 중 목표가를 담은 것은 2건뿐이고 그 2건은
# NH 13,000(2025-11-05 · 당시 주가 10,340) · 신한 7,000(2025-09-02 · 당시 주가 4,655)로, 주가가 그
# 사이 2~4배 움직인 뒤였다.  둘의 평균 10,000 이 "6개사 컨센서스"로 표시되면서 낡은 2건이 최신
# 커버리지로 위장됐다.  6개월 = 국내 리서치의 통상 목표가 갱신 주기(분기 실적 2회분)로, 이보다
# 오래된 목표가는 "지금의 컨센서스"가 아니라 "그때의 기록"이다.
CONSENSUS_TARGET_RECENCY_WINDOW_DAYS = 180


@dataclass(frozen=True)
class ConsensusTargetSummary:
    """목표주가 요약의 순수 파생 결과 — 통계 + **그 통계가 무엇을 근거로 했는지**.

    통계(avg/median/high/low)는 ``sample`` 이 0 보다 클 때만 존재한다.  ``firm_count``(의견을 낸
    증권사 수)와 ``target_firm_count``(목표가를 실제로 제시한 증권사 수)를 분리해, 목표가 2건짜리
    평균이 "N개사 컨센서스"로 읽히는 경로 자체를 없앤다.
    """

    firm_count: int
    target_firm_count: int
    sample: int
    avg: float | None
    median: float | None
    high: float | None
    low: float | None
    latest_date: str | None
    oldest_date: str | None
    stale: bool
    recency_window_days: int
    changed_count: int
    adopted_target_firm_count: int
    history_target_firm_count: int


def summarize_consensus_targets(
    opinions: Sequence[ConsensusOpinion],
    *,
    window_end: str,
    recency_window_days: int = CONSENSUS_TARGET_RECENCY_WINDOW_DAYS,
) -> ConsensusTargetSummary:
    """의견 행 → 목표주가 요약(순수 함수 · 증권사별 최신 1건 · 최신성 창 필터).

    2단 접기다.  ①같은 증권사의 중복 갱신을 **최신 1건**으로 접는다(세 번 고친 증권사가 3표를
    갖는 가짜 컨센서스 제거).  ②그중 목표가를 담은 의견만 남기고, 다시 ``window_end`` 로부터
    ``recency_window_days`` 안의 것만 통계 표본으로 쓴다.

    창 안에 하나도 없으면 통계는 **전부 None** 이고 ``stale=True`` 다 — 낡은 목표가로 평균을 내서
    "지금의 컨센서스"인 척하지 않는다(원칙 D: 없는 값을 그럴듯한 값으로 강등 금지).  이때
    ``latest_date``/``oldest_date`` 는 **마지막으로 존재했던** 목표가 의견의 날짜 범위를 가리켜
    화면이 "언제 것인가"를 그대로 말할 수 있게 한다(통계가 있을 때는 채택 표본의 범위).

    기준 시각은 호출 시점의 시계가 아니라 ``window_end``(조회 창의 끝 = 분석 커토프 날짜)다 —
    같은 입력이면 언제 다시 계산해도 같은 결과가 나온다(재현 가능·PIT 안전).
    """
    if recency_window_days <= 0:
        raise CompanyAnalysisContractError("consensus recency_window_days must be positive")
    _calendar_date(window_end, "consensus window_end")
    visible = [item for item in opinions if item.date <= window_end]
    latest_by_firm: dict[str, ConsensusOpinion] = {}
    for item in sorted(visible, key=lambda row: row.date, reverse=True):
        latest_by_firm.setdefault(item.firm, item)
    dated_targets = sorted(
        (item for item in latest_by_firm.values() if item.target_price is not None),
        key=lambda item: item.date,
    )
    cutoff = (
        datetime.strptime(_calendar_date(window_end, "consensus window_end"), "%Y-%m-%d").date()
        - timedelta(days=recency_window_days)
    ).strftime("%Y-%m-%d")
    fresh = [item for item in dated_targets if item.date >= cutoff]
    adopted = fresh or dated_targets  # 통계 없음 → 날짜는 '마지막으로 존재했던' 목표가를 가리킨다
    # dated_targets (fresh's source) is already filtered to target_price is not None above;
    # the walrus + None-check re-narrows for mypy without changing which prices are included.
    prices = sorted(tp for item in fresh if (tp := item.target_price) is not None)
    median = None
    if prices:
        middle = len(prices) // 2
        median = (
            prices[middle]
            if len(prices) % 2 == 1
            else (prices[middle - 1] + prices[middle]) / 2
        )
    return ConsensusTargetSummary(
        firm_count=len(latest_by_firm),
        target_firm_count=len(dated_targets),
        sample=len(prices),
        avg=(sum(prices) / len(prices)) if prices else None,
        median=median,
        high=prices[-1] if prices else None,
        low=prices[0] if prices else None,
        latest_date=adopted[-1].date if adopted else None,
        oldest_date=adopted[0].date if adopted else None,
        stale=not fresh,
        recency_window_days=recency_window_days,
        changed_count=sum(1 for item in latest_by_firm.values() if item.change == "CHANGED"),
        adopted_target_firm_count=len(fresh),
        history_target_firm_count=len({item.firm for item in visible if item.target_price is not None}),
    )


@dataclass(frozen=True)
class RecommendationTrend:
    """애널리스트 의견 **집계 카운트** 한 달치(미장 Finnhub · SU-2).

    국장 컨센서스(:class:`ConsensusOpinion`)는 증권사별 목표가·의견 원장을 담지만, 미장 무료
    티어는 증권사별 개별 의견·목표가를 주지 않는다(Finnhub ``/stock/price-target`` = 403 프리미엄).
    집계 5분류 카운트만 있으므로 이 축은 국장보다 **밀도가 낮다** — 소비 표면이 그 사실을 라벨로
    정직 표기한다(가짜 목표가를 지어내지 않는다 · 원칙 A). ``ConsensusOpinion`` 과 **별 축**이라
    같은 :class:`ConsensusSnapshot` 안에 둘이 공존할 수 있으나(현재는 시장별 배타 사용), 어느 쪽도
    다른 쪽을 대체하지 않는다.

    원문에 없는 카운트는 0 이 아니라 ``None`` 이고, 그때 ``blank_reason`` 이 이유를 적는다(G2-T4
    LOW 10 2026-10-19 — 0 으로 채우면 "그 분류 의견 없음"이라는 거짓 사실이 된다).
    """

    period: str            # YYYY-MM-DD (집계 월)
    strong_buy: int | None
    buy: int | None
    hold: int | None
    sell: int | None
    strong_sell: int | None
    blank_reason: str | None = None  # null 카운트가 있으면 필수, 없으면 None

    def __post_init__(self) -> None:
        _calendar_date(self.period, "recommendation period")
        missing = False
        for name in ("strong_buy", "buy", "hold", "sell", "strong_sell"):
            value = getattr(self, name)
            if value is None:
                missing = True
                continue
            if isinstance(value, bool) or not isinstance(value, int) or value < 0:
                raise CompanyAnalysisContractError(
                    f"recommendation {name} must be a non-negative integer"
                )
        _optional_text(self.blank_reason, "recommendation blank_reason")
        if missing and self.blank_reason is None:
            raise CompanyAnalysisContractError(
                "recommendation counts left null need a blank_reason"
            )
        if not missing and self.blank_reason is not None:
            raise CompanyAnalysisContractError(
                "recommendation blank_reason requires a null count"
            )

    @property
    def total(self) -> int | None:
        counts = (self.strong_buy, self.buy, self.hold, self.sell, self.strong_sell)
        if any(count is None for count in counts):
            return None
        return sum(cast('int', count) for count in counts)

    def to_dict(self) -> dict[str, Any]:
        return {
            "period": self.period,
            "strong_buy": self.strong_buy,
            "buy": self.buy,
            "hold": self.hold,
            "sell": self.sell,
            "strong_sell": self.strong_sell,
            "blank_reason": self.blank_reason,
        }

    @classmethod
    def from_dict(cls, raw: object) -> RecommendationTrend:
        if not isinstance(raw, dict):
            raise CompanyAnalysisContractError("recommendation trend must be an object")
        return cls(
            period=cast('str', raw.get("period")),
            strong_buy=cast('int', raw.get("strong_buy")), buy=cast('int', raw.get("buy")), hold=cast('int', raw.get("hold")),
            sell=cast('int', raw.get("sell")), strong_sell=cast('int', raw.get("strong_sell")),
            blank_reason=cast('str | None', raw.get("blank_reason")),
        )


@dataclass(frozen=True)
class ConsensusSnapshot:
    """애널리스트 컨센서스 섹션 — 요약 + **의견 행 전량**(목표가 산점도 원료).

    요약값(평균·중앙·최고·최저 목표주가)은 :func:`summarize_consensus_targets` 가 **증권사별 최신
    1건 · 최신성 창(기본 180일) 안**의 목표가로만 계산한다.  같은 증권사가 창 안에서 목표가를 세 번
    고치면 세 번 다 세는 평균은 그 증권사 가중이 3배가 된 가짜 컨센서스이고, 1년 전 목표가로 낸
    평균은 "지금의 컨센서스"가 아니다.  원 행(``opinions``)은 전량 보관하므로 표면은 시계열·산점도를
    그대로 그릴 수 있다(요약이 원본을 대체하지 않는다).

    표본을 숨기지 않기 위한 4개 필드가 요약과 **함께** 간다(전부 additive · 구 저장본은 ``None``):

    * ``target_firm_count`` — 목표가를 실제로 제시한 증권사 수. ``firm_count``(의견을 낸 증권사 수)와
      분리한다: 의견 6개사 중 목표가 2개사인 종목의 평균을 "6개사 컨센서스"로 읽으면 거짓이다.
    * ``target_latest_date`` / ``target_oldest_date`` — 요약이 근거로 삼은 목표가 의견의 날짜 범위
      (통계가 없으면 마지막으로 존재했던 목표가의 범위).
    * ``targets_stale`` — 최신성 창 밖이라 통계를 내지 않았다는 사실. ``True`` 면 avg/median/high/low 는
      전부 ``None`` 이다.
    * ``recency_window_days`` — 그 창의 길이(판정 기준을 화면이 그대로 인용할 수 있게).

    ``row_cap_reached`` = provider 페이지 상한(실측 100행)에 걸려 **창의 과거 구간이 잘렸을 수
    있음**을 뜻한다. 잘린 것을 조용히 '전량'으로 표시하지 않기 위한 정직 플래그다.

    ``opinions`` 는 **최신순(NEWEST-FIRST)** 이며 계약이 그 순서를 강제한다 — 표면(목록·산점도)이
    정렬을 다시 하지 않아도 되고, 어떤 producer 도 뒤섞인 순서를 저장할 수 없다.
    """

    as_of: str
    source_revision: str
    window_start: str
    window_end: str
    opinions: tuple[ConsensusOpinion, ...] = field(default_factory=tuple)
    sources: tuple[str, ...] = field(default_factory=tuple)
    latest_date: str | None = None
    firm_count: int | None = None
    target_price_sample: int | None = None
    target_price_avg: float | None = None
    target_price_median: float | None = None
    target_price_high: float | None = None
    target_price_low: float | None = None
    changed_count: int = 0
    row_cap_reached: bool = False
    # 아래 5개는 additive — 구 저장본에는 키 자체가 없으므로 기본값이 ``None`` 이다.  ``False``/``0``
    # 을 기본으로 두면 "판정한 적 없음"이 "신선함/0개사"라는 거짓 사실로 읽힌다(원칙 D).
    target_firm_count: int | None = None
    target_latest_date: str | None = None
    target_oldest_date: str | None = None
    targets_stale: bool | None = None
    recency_window_days: int | None = None
    # 미장 집계 의견(additive · SU-2). 국장은 증권사별 목표가 원장(``opinions``)을, 미장 무료 티어는
    # 집계 카운트만 준다(목표가 API 403). 둘은 별 축이며, 미장 스냅샷은 ``opinions=()`` 로 두고 이
    # 축만 채운다 — 그래서 한쪽만 있어도 유효한 스냅샷이다(아래 검증에서 둘 다 비면 거부).
    recommendations: tuple[RecommendationTrend, ...] = field(default_factory=tuple)
    # FnSpace 같은 유료 공급자가 주는 **집계값**. 증권사별 행이 없으므로 opinions 를 꾸며내지
    # 않고 원점수를 이 축에 그대로 둔다. 구 저장본에는 키가 없어 None 이다.
    aggregate_opinion_score: float | None = None
    adopted_target_firm_count: int | None = None
    history_target_firm_count: int | None = None
    target_summary_revision: str | None = None

    def __post_init__(self) -> None:
        _iso(self.as_of, "consensus as_of")
        _text(self.source_revision, "consensus source_revision")
        _calendar_date(self.window_start, "consensus window_start")
        _calendar_date(self.window_end, "consensus window_end")
        if self.window_start > self.window_end:
            raise CompanyAnalysisContractError("consensus window_start must not follow window_end")
        if not isinstance(self.opinions, tuple) or any(
            not isinstance(item, ConsensusOpinion) for item in self.opinions
        ):
            raise CompanyAnalysisContractError("consensus opinions must be a ConsensusOpinion tuple")
        if not isinstance(self.recommendations, tuple) or any(
            not isinstance(item, RecommendationTrend) for item in self.recommendations
        ):
            raise CompanyAnalysisContractError(
                "consensus recommendations must be a RecommendationTrend tuple"
            )
        if (
            not self.opinions
            and not self.recommendations
            and self.aggregate_opinion_score is None
            and self.target_price_avg is None
        ):
            raise CompanyAnalysisContractError(
                "consensus snapshot requires at least one opinion or recommendation trend "
                "or aggregate consensus data"
            )
        dates = [item.date for item in self.opinions]
        if dates != sorted(dates, reverse=True):
            raise CompanyAnalysisContractError("consensus opinions must be newest-first")
        rec_periods = [item.period for item in self.recommendations]
        if rec_periods != sorted(rec_periods, reverse=True):
            raise CompanyAnalysisContractError("consensus recommendations must be newest-first")
        if any(
            not isinstance(value, str) or not value.strip() for value in self.sources
        ) or len(set(self.sources)) != len(self.sources):
            raise CompanyAnalysisContractError("consensus sources must be unique non-empty strings")
        for name in ("latest_date", "target_latest_date", "target_oldest_date"):
            value = getattr(self, name)
            if value is not None:
                _calendar_date(value, f"consensus {name}")
        for name in ("changed_count",):
            value = getattr(self, name)
            if isinstance(value, bool) or not isinstance(value, int) or value < 0:
                raise CompanyAnalysisContractError(f"consensus {name} must be a non-negative integer")
        for name in (
            "target_firm_count", "recency_window_days",
            "adopted_target_firm_count", "history_target_firm_count",
            "firm_count", "target_price_sample",
        ):
            value = getattr(self, name)
            if value is not None and (
                isinstance(value, bool) or not isinstance(value, int) or value < 0
            ):
                raise CompanyAnalysisContractError(f"consensus {name} must be a non-negative integer")
        _optional_text(self.target_summary_revision, "consensus target_summary_revision")
        if (
            self.adopted_target_firm_count is not None
            and (self.target_price_sample is None or self.adopted_target_firm_count > self.target_price_sample)
        ):
            raise CompanyAnalysisContractError("adopted target firms must not exceed adopted samples")
        for name in (
            "target_price_avg", "target_price_median", "target_price_high", "target_price_low",
        ):
            _finite(getattr(self, name), f"consensus {name}", positive=True)
        _finite(self.aggregate_opinion_score, "consensus aggregate_opinion_score")
        if (
            self.target_price_low is not None
            and self.target_price_high is not None
            and self.target_price_low > self.target_price_high
        ):
            raise CompanyAnalysisContractError("consensus target_price_low must not exceed high")
        if not isinstance(self.row_cap_reached, bool):
            raise CompanyAnalysisContractError("consensus row_cap_reached must be boolean")
        if self.targets_stale is not None and not isinstance(self.targets_stale, bool):
            raise CompanyAnalysisContractError("consensus targets_stale must be boolean")
        # stale 이면 통계가 남아 있으면 안 된다 — 둘이 공존하면 화면이 낡은 평균을 그대로 그린다.
        if self.targets_stale and self.target_price_avg is not None:
            raise CompanyAnalysisContractError(
                "consensus targets_stale must not carry target price statistics"
            )

    def to_dict(self) -> dict[str, Any]:
        return {
            "as_of": self.as_of,
            "source_revision": self.source_revision,
            "window_start": self.window_start,
            "window_end": self.window_end,
            "opinions": [item.to_dict() for item in self.opinions],
            "sources": list(self.sources),
            "latest_date": self.latest_date,
            "firm_count": self.firm_count,
            "target_price_sample": self.target_price_sample,
            "target_price_avg": self.target_price_avg,
            "target_price_median": self.target_price_median,
            "target_price_high": self.target_price_high,
            "target_price_low": self.target_price_low,
            "changed_count": self.changed_count,
            "row_cap_reached": self.row_cap_reached,
            "target_firm_count": self.target_firm_count,
            "target_latest_date": self.target_latest_date,
            "target_oldest_date": self.target_oldest_date,
            "targets_stale": self.targets_stale,
            "recency_window_days": self.recency_window_days,
            "recommendations": [item.to_dict() for item in self.recommendations],
            "aggregate_opinion_score": self.aggregate_opinion_score,
            **{name: value for name in (
                "adopted_target_firm_count", "history_target_firm_count", "target_summary_revision"
            ) if (value := getattr(self, name)) is not None},
        }

    @classmethod
    def from_dict(cls, raw: object) -> ConsensusSnapshot:
        if not isinstance(raw, dict):
            raise CompanyAnalysisContractError("consensus must be an object")
        opinions = raw.get("opinions")
        if not isinstance(opinions, list):
            raise CompanyAnalysisContractError("consensus opinions must be an array")
        recommendations = raw.get("recommendations", [])
        if not isinstance(recommendations, list):
            raise CompanyAnalysisContractError("consensus recommendations must be an array")
        stale = raw.get("targets_stale")
        return cls(
            as_of=cast('str', raw.get("as_of")), source_revision=cast('str', raw.get("source_revision")),
            window_start=cast('str', raw.get("window_start")), window_end=cast('str', raw.get("window_end")),
            opinions=tuple(ConsensusOpinion.from_dict(item) for item in opinions),
            sources=tuple(raw.get("sources", ())),
            latest_date=raw.get("latest_date"),
            firm_count=raw.get("firm_count"),
            target_price_sample=raw.get("target_price_sample"),
            target_price_avg=raw.get("target_price_avg"),
            target_price_median=raw.get("target_price_median"),
            target_price_high=raw.get("target_price_high"),
            target_price_low=raw.get("target_price_low"),
            changed_count=raw.get("changed_count", 0),
            row_cap_reached=bool(raw.get("row_cap_reached", False)),
            # 구 저장본은 이 키들이 없다 — 없으면 ``None``(미판정)이지 False/0 이 아니다.
            target_firm_count=raw.get("target_firm_count"),
            target_latest_date=raw.get("target_latest_date"),
            target_oldest_date=raw.get("target_oldest_date"),
            targets_stale=None if stale is None else bool(stale),
            recency_window_days=raw.get("recency_window_days"),
            recommendations=tuple(
                RecommendationTrend.from_dict(item) for item in recommendations
            ),
            aggregate_opinion_score=raw.get("aggregate_opinion_score"),
            adopted_target_firm_count=raw.get("adopted_target_firm_count"),
            history_target_firm_count=raw.get("history_target_firm_count"),
            target_summary_revision=raw.get("target_summary_revision"),
        )


def build_consensus_snapshot(
    opinions: tuple[ConsensusOpinion, ...],
    *,
    as_of: str,
    source_revision: str,
    window_start: str,
    window_end: str,
    sources: tuple[str, ...] = (),
    row_cap_reached: bool = False,
    recency_window_days: int = CONSENSUS_TARGET_RECENCY_WINDOW_DAYS,
) -> ConsensusSnapshot:
    """행 전량에서 컨센서스 요약을 파생한다(순수 함수).

    요약 산출은 :func:`summarize_consensus_targets` 단독 소유다 — 이 함수는 그 결과를 스냅샷 필드에
    옮겨 담을 뿐이라, 저장된 요약과 **소비자가 원 행에서 다시 계산한 요약**이 갈라질 수 없다
    (구 저장본을 읽는 표면·조언 엔진이 같은 함수를 부른다).
    """
    if not opinions:
        raise CompanyAnalysisContractError("consensus snapshot requires at least one opinion")
    ordered = tuple(sorted(
        (item for item in opinions if item.date <= window_end), key=lambda item: item.date, reverse=True,
    ))
    if not ordered:
        raise CompanyAnalysisContractError("consensus has no opinions available by window_end")
    summary = summarize_consensus_targets(
        ordered, window_end=window_end, recency_window_days=recency_window_days
    )
    return ConsensusSnapshot(
        as_of=as_of,
        source_revision=source_revision,
        window_start=window_start,
        window_end=window_end,
        opinions=ordered,
        sources=sources,
        latest_date=ordered[0].date,
        firm_count=summary.firm_count,
        target_price_sample=summary.sample,
        target_price_avg=summary.avg,
        target_price_median=summary.median,
        target_price_high=summary.high,
        target_price_low=summary.low,
        changed_count=summary.changed_count,
        row_cap_reached=row_cap_reached,
        target_firm_count=summary.target_firm_count,
        target_latest_date=summary.latest_date,
        target_oldest_date=summary.oldest_date,
        targets_stale=summary.stale,
        recency_window_days=summary.recency_window_days,
        adopted_target_firm_count=summary.adopted_target_firm_count,
        history_target_firm_count=summary.history_target_firm_count,
        target_summary_revision="consensus_targets.v2",
    )


# 일별 투자자 순매수 지표(수량 = 주, 금액 = KIS ``_tr_pbmn`` 백만원). 이름은 KIS 원 필드에 1:1
# 대응하며 매핑은 어댑터(stockbot/observe/providers/kis_investor_daily.py)가 소유한다.
INVESTOR_FLOW_METRIC_FIELDS = (
    "foreign_net_qty", "foreign_net_value",
    "foreign_registered_net_qty", "foreign_registered_net_value",
    "foreign_unregistered_net_qty", "foreign_unregistered_net_value",
    "individual_net_qty", "individual_net_value",
    "institution_net_qty", "institution_net_value",
    "securities_net_qty", "securities_net_value",
    "investment_trust_net_qty", "investment_trust_net_value",
    "private_fund_net_qty", "private_fund_net_value",
    "bank_net_qty", "bank_net_value",
    "insurance_net_qty", "insurance_net_value",
    "merchant_bank_net_qty", "merchant_bank_net_value",
    "pension_net_qty", "pension_net_value",
    "other_corporation_net_qty", "other_corporation_net_value",
    "other_financial_net_qty", "other_financial_net_value",
)


@dataclass(frozen=True)
class InvestorFlowRow:
    """하루치 투자자별 순매수. 결측은 0 이 아니라 None 이다(원칙 D — 0 은 '중립'이라는 거짓말)."""

    date: str
    close: float | None = None
    volume: float | None = None
    trade_value: float | None = None
    foreign_net_qty: float | None = None
    foreign_net_value: float | None = None
    foreign_registered_net_qty: float | None = None
    foreign_registered_net_value: float | None = None
    foreign_unregistered_net_qty: float | None = None
    foreign_unregistered_net_value: float | None = None
    individual_net_qty: float | None = None
    individual_net_value: float | None = None
    institution_net_qty: float | None = None
    institution_net_value: float | None = None
    securities_net_qty: float | None = None
    securities_net_value: float | None = None
    investment_trust_net_qty: float | None = None
    investment_trust_net_value: float | None = None
    private_fund_net_qty: float | None = None
    private_fund_net_value: float | None = None
    bank_net_qty: float | None = None
    bank_net_value: float | None = None
    insurance_net_qty: float | None = None
    insurance_net_value: float | None = None
    merchant_bank_net_qty: float | None = None
    merchant_bank_net_value: float | None = None
    pension_net_qty: float | None = None
    pension_net_value: float | None = None
    other_corporation_net_qty: float | None = None
    other_corporation_net_value: float | None = None
    other_financial_net_qty: float | None = None
    other_financial_net_value: float | None = None

    def __post_init__(self) -> None:
        _calendar_date(self.date, "investor flow date")
        _finite(self.close, "investor flow close", positive=True)
        _finite(self.volume, "investor flow volume")
        _finite(self.trade_value, "investor flow trade_value")
        for name in INVESTOR_FLOW_METRIC_FIELDS:
            _finite(getattr(self, name), f"investor flow {name}")

    def to_dict(self) -> dict[str, Any]:
        return {
            "date": self.date,
            "close": self.close,
            "volume": self.volume,
            "trade_value": self.trade_value,
            **{name: getattr(self, name) for name in INVESTOR_FLOW_METRIC_FIELDS},
        }

    @classmethod
    def from_dict(cls, raw: object) -> InvestorFlowRow:
        if not isinstance(raw, dict):
            raise CompanyAnalysisContractError("investor flow row must be an object")
        return cls(
            date=cast('str', raw.get("date")), close=raw.get("close"), volume=raw.get("volume"),
            trade_value=raw.get("trade_value"),
            **{name: raw.get(name) for name in INVESTOR_FLOW_METRIC_FIELDS},
        )


if set(INVESTOR_FLOW_METRIC_FIELDS) - set(InvestorFlowRow.__dataclass_fields__):  # pragma: no cover
    raise RuntimeError(
        "INVESTOR_FLOW_METRIC_FIELDS lists a metric that InvestorFlowRow does not declare"
    )


@dataclass(frozen=True)
class InvestorFlowSeries:
    """일별 수급 시계열(오름차순). ``ownership`` 1일 스냅샷과 달리 리포트용 원장이다.

    ``decomposed=True`` 면 기관 분해(투신·연기금·은행·보험·사모·증권)와 외국인 등록/비등록이
    실린 ``FHPTJ04160001`` 산출이고, False 면 외국인·기관·개인 3분류뿐인 ``FHKST01010900``
    폴백이다. 어느 쪽인지 감추지 않는다 — 표면이 "분해 없음"을 사유와 함께 표시할 수 있어야 한다.
    """

    as_of: str
    source_revision: str
    source: str
    rows: tuple[InvestorFlowRow, ...]
    decomposed: bool = False
    value_unit: str = "KIS_TR_PBMN"
    qty_unit: str = "SHARES"

    def __post_init__(self) -> None:
        _iso(self.as_of, "investor flow as_of")
        _text(self.source_revision, "investor flow source_revision")
        _text(self.source, "investor flow source")
        if not isinstance(self.rows, tuple) or any(
            not isinstance(item, InvestorFlowRow) for item in self.rows
        ):
            raise CompanyAnalysisContractError("investor flow rows must be an InvestorFlowRow tuple")
        if not self.rows:
            raise CompanyAnalysisContractError("investor flow series requires at least one row")
        dates = [item.date for item in self.rows]
        if dates != sorted(dates) or len(set(dates)) != len(dates):
            raise CompanyAnalysisContractError(
                "investor flow rows must be strictly ascending unique dates"
            )
        if not isinstance(self.decomposed, bool):
            raise CompanyAnalysisContractError("investor flow decomposed must be boolean")
        if self.value_unit not in {"KIS_TR_PBMN", "KRW"}:
            raise CompanyAnalysisContractError("unsupported investor flow value_unit")
        if self.qty_unit != "SHARES":
            raise CompanyAnalysisContractError("unsupported investor flow qty_unit")

    def to_dict(self) -> dict[str, Any]:
        return {
            "as_of": self.as_of,
            "source_revision": self.source_revision,
            "source": self.source,
            "decomposed": self.decomposed,
            "value_unit": self.value_unit,
            "qty_unit": self.qty_unit,
            "rows": [item.to_dict() for item in self.rows],
        }

    @classmethod
    def from_dict(cls, raw: object) -> InvestorFlowSeries:
        if not isinstance(raw, dict):
            raise CompanyAnalysisContractError("investor_flow must be an object")
        rows = raw.get("rows")
        if not isinstance(rows, list):
            raise CompanyAnalysisContractError("investor flow rows must be an array")
        return cls(
            as_of=cast('str', raw.get("as_of")), source_revision=cast('str', raw.get("source_revision")),
            source=cast('str', raw.get("source")),
            rows=tuple(InvestorFlowRow.from_dict(item) for item in rows),
            decomposed=bool(raw.get("decomposed", False)),
            value_unit=raw.get("value_unit", "KIS_TR_PBMN"),
            qty_unit=raw.get("qty_unit", "SHARES"),
        )


@dataclass(frozen=True)
class ShortSaleRow:
    """하루치 공매도 **거래**(체결). KRX 공매도 *잔고*(``ShortInterestSnapshot``)와 다른 지표다.

    금액(``short_value``·``trade_value``)은 KIS ``ssts_tr_pbmn``·``acml_tr_pbmn`` 그대로 **원**
    단위다(실측 대조: 1,700,722주 x 252,221원 = 428,959,384,500 = 필드값 일치). 투자자 순매수의
    ``_ntby_tr_pbmn``(백만원)과 단위가 다르므로 섞어 쓰지 않는다.
    """

    date: str
    close: float | None = None
    short_qty: float | None = None
    short_value: float | None = None
    short_volume_ratio_pct: float | None = None
    short_value_ratio_pct: float | None = None
    short_avg_price: float | None = None
    accum_short_qty: float | None = None
    accum_short_ratio_pct: float | None = None
    volume: float | None = None
    trade_value: float | None = None

    def __post_init__(self) -> None:
        _calendar_date(self.date, "short sale date")
        _finite(self.close, "short sale close", positive=True)
        _finite(self.short_avg_price, "short sale short_avg_price", positive=True)
        for name in (
            "short_qty", "short_value", "short_volume_ratio_pct", "short_value_ratio_pct",
            "accum_short_qty", "accum_short_ratio_pct", "volume", "trade_value",
        ):
            value = _finite(getattr(self, name), f"short sale {name}")
            if value is not None and value < 0:
                raise CompanyAnalysisContractError(f"short sale {name} must be non-negative")

    def to_dict(self) -> dict[str, Any]:
        return {
            "date": self.date,
            "close": self.close,
            "short_qty": self.short_qty,
            "short_value": self.short_value,
            "short_volume_ratio_pct": self.short_volume_ratio_pct,
            "short_value_ratio_pct": self.short_value_ratio_pct,
            "short_avg_price": self.short_avg_price,
            "accum_short_qty": self.accum_short_qty,
            "accum_short_ratio_pct": self.accum_short_ratio_pct,
            "volume": self.volume,
            "trade_value": self.trade_value,
        }

    @classmethod
    def from_dict(cls, raw: object) -> ShortSaleRow:
        if not isinstance(raw, dict):
            raise CompanyAnalysisContractError("short sale row must be an object")
        return cls(
            date=cast('str', raw.get("date")), close=raw.get("close"), short_qty=raw.get("short_qty"),
            short_value=raw.get("short_value"),
            short_volume_ratio_pct=raw.get("short_volume_ratio_pct"),
            short_value_ratio_pct=raw.get("short_value_ratio_pct"),
            short_avg_price=raw.get("short_avg_price"),
            accum_short_qty=raw.get("accum_short_qty"),
            accum_short_ratio_pct=raw.get("accum_short_ratio_pct"),
            volume=raw.get("volume"), trade_value=raw.get("trade_value"),
        )


@dataclass(frozen=True)
class LoanBalanceRow:
    """하루치 대차거래(신규·상환·잔고). 대차잔고는 공매도의 **재고**라 잔고 자체가 압력 지표다.

    ``balance_value`` 는 KIS ``rmnd_amt`` 그대로 **백만원**이다(실측 대조: 94,663,584주 x
    262,500원 = 24,849,190백만원 = 필드값 일치).
    """

    date: str
    new_qty: float | None = None
    redeem_qty: float | None = None
    balance_qty: float | None = None
    balance_change_qty: float | None = None
    balance_value: float | None = None
    close: float | None = None

    def __post_init__(self) -> None:
        _calendar_date(self.date, "loan balance date")
        _finite(self.close, "loan balance close", positive=True)
        _finite(self.balance_change_qty, "loan balance balance_change_qty")
        for name in ("new_qty", "redeem_qty", "balance_qty", "balance_value"):
            value = _finite(getattr(self, name), f"loan balance {name}")
            if value is not None and value < 0:
                raise CompanyAnalysisContractError(f"loan balance {name} must be non-negative")

    def to_dict(self) -> dict[str, Any]:
        return {
            "date": self.date,
            "new_qty": self.new_qty,
            "redeem_qty": self.redeem_qty,
            "balance_qty": self.balance_qty,
            "balance_change_qty": self.balance_change_qty,
            "balance_value": self.balance_value,
            "close": self.close,
        }

    @classmethod
    def from_dict(cls, raw: object) -> LoanBalanceRow:
        if not isinstance(raw, dict):
            raise CompanyAnalysisContractError("loan balance row must be an object")
        return cls(
            date=cast('str', raw.get("date")), new_qty=raw.get("new_qty"), redeem_qty=raw.get("redeem_qty"),
            balance_qty=raw.get("balance_qty"),
            balance_change_qty=raw.get("balance_change_qty"),
            balance_value=raw.get("balance_value"), close=raw.get("close"),
        )


@dataclass(frozen=True)
class ShortFlowSeries:
    """공매도 거래 + 대차거래 시계열(각각 오름차순). 두 축은 서로를 대체하지 않는다.

    공매도 *거래* = 그날 얼마나 팔았나(유량), 대차 *잔고* = 갚지 않은 재고(저량). KRX 공매도
    잔고(``ShortInterestSnapshot``)는 T+6 공시지연이라 세 축이 서로 다른 시점을 본다 — 하나로
    합치지 않고 각각 보관해 표면이 시점을 밝히고 보여준다.
    """

    as_of: str
    source_revision: str
    sale_rows: tuple[ShortSaleRow, ...] = field(default_factory=tuple)
    loan_rows: tuple[LoanBalanceRow, ...] = field(default_factory=tuple)
    sources: tuple[str, ...] = field(default_factory=tuple)

    def __post_init__(self) -> None:
        _iso(self.as_of, "short flow as_of")
        _text(self.source_revision, "short flow source_revision")
        if not isinstance(self.sale_rows, tuple) or any(
            not isinstance(item, ShortSaleRow) for item in self.sale_rows
        ):
            raise CompanyAnalysisContractError("short flow sale_rows must be a ShortSaleRow tuple")
        if not isinstance(self.loan_rows, tuple) or any(
            not isinstance(item, LoanBalanceRow) for item in self.loan_rows
        ):
            raise CompanyAnalysisContractError("short flow loan_rows must be a LoanBalanceRow tuple")
        if not self.sale_rows and not self.loan_rows:
            raise CompanyAnalysisContractError("short flow series requires at least one row")
        for label, rows in (("sale", self.sale_rows), ("loan", self.loan_rows)):
            dates = [item.date for item in rows]
            if dates != sorted(dates) or len(set(dates)) != len(dates):
                raise CompanyAnalysisContractError(
                    f"short flow {label}_rows must be strictly ascending unique dates"
                )
        if any(
            not isinstance(value, str) or not value.strip() for value in self.sources
        ) or len(set(self.sources)) != len(self.sources):
            raise CompanyAnalysisContractError("short flow sources must be unique non-empty strings")

    def to_dict(self) -> dict[str, Any]:
        return {
            "as_of": self.as_of,
            "source_revision": self.source_revision,
            "sale_rows": [item.to_dict() for item in self.sale_rows],
            "loan_rows": [item.to_dict() for item in self.loan_rows],
            "sources": list(self.sources),
        }

    @classmethod
    def from_dict(cls, raw: object) -> ShortFlowSeries:
        if not isinstance(raw, dict):
            raise CompanyAnalysisContractError("short_flow must be an object")
        sale_rows = raw.get("sale_rows", [])
        loan_rows = raw.get("loan_rows", [])
        if not isinstance(sale_rows, list) or not isinstance(loan_rows, list):
            raise CompanyAnalysisContractError("short flow rows must be arrays")
        return cls(
            as_of=cast('str', raw.get("as_of")), source_revision=cast('str', raw.get("source_revision")),
            sale_rows=tuple(ShortSaleRow.from_dict(item) for item in sale_rows),
            loan_rows=tuple(LoanBalanceRow.from_dict(item) for item in loan_rows),
            sources=tuple(raw.get("sources", ())),
        )


@dataclass(frozen=True)
class NewsFact:
    title: str
    published_at: str
    source: str
    url: str
    source_revision: str

    def __post_init__(self) -> None:
        _text(self.title, "news title")
        _iso(self.published_at, "published_at")
        _text(self.source, "news source")
        url = _text(self.url, "news url")
        if not url.startswith(("https://", "http://")):
            raise CompanyAnalysisContractError("news url must be HTTP(S)")
        _text(self.source_revision, "news source_revision")

    def to_dict(self) -> dict[str, str]:
        return {
            "title": self.title,
            "published_at": self.published_at,
            "source": self.source,
            "url": self.url,
            "source_revision": self.source_revision,
        }

    @classmethod
    def from_dict(cls, raw: object) -> NewsFact:
        if not isinstance(raw, dict):
            raise CompanyAnalysisContractError("news fact must be an object")
        return cls(
            title=cast('str', raw.get("title")), published_at=cast('str', raw.get("published_at")),
            source=cast('str', raw.get("source")), url=cast('str', raw.get("url")),
            source_revision=cast('str', raw.get("source_revision")),
        )


@dataclass(frozen=True)
class NewsDayCount:
    """하루치 기사 수와 제목 어조별 수(호재·악재·중립 — ``stock_analysis::news_tone`` 규칙).

    두 시장 모두 그 실행이 보유한 항목에서 센다 — 국장은 네이버 약관 K1(2.3 가공·파생물 포함)으로 항목의 21 일이
    지나면 수·어조도 남기지 않으므로 보유한 온전한 20 일 안의 날만(G2-T4 2026-10-19). 어조 셋(``good``·``bad``·
    ``neutral``)은 함께 있거나 함께 없다 — 없음의 원인은 상위 ``blank_reason``.
    """

    date: str
    items: int
    good: int | None = None
    bad: int | None = None
    neutral: int | None = None

    def __post_init__(self) -> None:
        _calendar_date(self.date, "news day date")
        _news_count(self.items, "news day items", optional=False)
        _news_tone_triple((self.good, self.bad, self.neutral), "news day tone")

    def to_dict(self) -> dict[str, Any]:
        return {
            "date": self.date,
            "items": self.items,
            "good": self.good,
            "bad": self.bad,
            "neutral": self.neutral,
        }

    @classmethod
    def from_dict(cls, raw: object) -> NewsDayCount:
        if not isinstance(raw, dict):
            raise CompanyAnalysisContractError("news day count must be an object")
        return cls(
            date=cast('str', raw.get("date")), items=cast('int', raw.get("items")),
            good=raw.get("good"), bad=raw.get("bad"), neutral=raw.get("neutral"),
        )


NEWS_TONES = frozenset({"GOOD", "BAD", "NEUTRAL"})


def _news_count(value: object, name: str, *, optional: bool = True) -> None:
    if value is None and optional:
        return
    if isinstance(value, bool) or not isinstance(value, int) or value < 0:
        raise CompanyAnalysisContractError(f"{name} must be a non-negative integer")


def _news_tone_triple(values: tuple[object, object, object], name: str) -> bool:
    """호재·악재·중립 수 셋 — 함께 있거나(``True``) 함께 없다(``False``)."""
    known = [value is not None for value in values]
    if any(known) and not all(known):
        raise CompanyAnalysisContractError(f"{name} counts travel together")
    for value in values:
        _news_count(value, name)
    return all(known)


def _news_tone_of(good: int, bad: int) -> str:
    return "GOOD" if good > bad else "BAD" if bad > good else "NEUTRAL"


@dataclass(frozen=True)
class NewsToneItem:
    """보관 중인 항목 하나의 제목 어조 — 항목 키와 판정, 판정한 사전 낱말(``terms`` — 이 시스템 사전의 낱말이지
    기사 글이 아니다). 제목·링크는 데스크가 볼 때 원천(국장 ``company_news.v1`` 21 일 창)에서 키로 읽는다."""

    item_id: str
    tone: str
    terms: tuple[str, ...] = field(default_factory=tuple)

    def __post_init__(self) -> None:
        _text(self.item_id, "news item id")
        if self.tone not in NEWS_TONES:
            raise CompanyAnalysisContractError("news item tone must be GOOD, BAD or NEUTRAL")
        if not isinstance(self.terms, tuple) or any(
            not isinstance(term, str) or not term.strip() for term in self.terms
        ):
            raise CompanyAnalysisContractError("news item terms must be non-empty strings")

    def to_dict(self) -> dict[str, Any]:
        return {"id": self.item_id, "tone": self.tone, "terms": list(self.terms)}

    @classmethod
    def from_dict(cls, raw: object) -> NewsToneItem:
        if not isinstance(raw, dict):
            raise CompanyAnalysisContractError("news tone item must be an object")
        return cls(
            item_id=cast('str', raw.get("id")), tone=cast('str', raw.get("tone")),
            terms=tuple(raw.get("terms", ())),
        )


@dataclass(frozen=True)
class NewsActivity:
    """뉴스 활동 — 건수가 아니라 내용(정민님 2026-10-18 저녁 ②): 기사 **제목**을 코드 규칙 사전(``tone_rule``,
    ``stock_analysis::news_tone`` — LLM 아님)으로 호재·악재·중립으로 나눈 수. 국장·미장 같은 규칙(사전은 언어별).

    * 국장: 저장 문서에 기사 글이 없다(네이버 검색 API 약관 K1 — 21 일 보관 뒤 삭제, AI 입력 금지, 2.3 가공·
      파생물 포함). 일별 수·어조는 분석 시점에 보유한 항목에서 센다(따로 저장한 수 없음, G2-T4 2026-10-19 — 창이
      보유한 온전한 20 일 안), ``items`` 는 그 시점에 보관 가능한 항목만이고, 제목·링크는 데스크가
      ``company_news.v1`` KR 에서 ``items`` 의 키로 읽는다. 미장: 같은 수를 보유 항목(Finnhub)에서 센다 — 제목은
      ``news``.
    * 창 = 스토리 news 항목과 같은 두 창: 최신 완료 수집 직전 ``recent_days`` 일(``recent_*``)과 그 앞
      ``base_days`` 일(``base_*``). ``tone`` = 최근 창 판정(호재 수 > 악재 수 → GOOD, 반대 → BAD, 같으면
      NEUTRAL). 건수 급증 배수만으로 판정하는 칸은 없다.
    * 셀 수 없는 값(이력 짧음·읽기 공백·어조 저장 이전·수집 정체)은 None 이고 ``blank_reason`` 이 원인 코드를 말한다
      (최근 창 원인이 먼저, 없으면 기준 창 원인).
    * ``items`` = 지금 보관 중인 항목의 키·어조(최신순) — 글이 아니다.
    """

    as_of: str
    source_revision: str
    tone_rule: str
    window_start: str | None
    window_end: str | None
    daily_counts: tuple[NewsDayCount, ...] = field(default_factory=tuple)
    recent_days: int = 3
    base_days: int = 15
    recent_items: int | None = None
    recent_good: int | None = None
    recent_bad: int | None = None
    recent_neutral: int | None = None
    base_items: int | None = None
    base_good: int | None = None
    base_bad: int | None = None
    base_neutral: int | None = None
    tone: str | None = None
    blank_reason: str | None = None
    items: tuple[NewsToneItem, ...] = field(default_factory=tuple)
    sources: tuple[str, ...] = field(default_factory=tuple)

    def __post_init__(self) -> None:
        _iso(self.as_of, "news activity as_of")
        _text(self.source_revision, "news activity source_revision")
        _text(self.tone_rule, "news activity tone_rule")
        for name in ("window_start", "window_end"):
            value = getattr(self, name)
            if value is not None:
                _calendar_date(value, f"news activity {name}")
        if not isinstance(self.daily_counts, tuple) or any(
            not isinstance(item, NewsDayCount) for item in self.daily_counts
        ):
            raise CompanyAnalysisContractError("news activity daily_counts must be a NewsDayCount tuple")
        dates = [item.date for item in self.daily_counts]
        if dates != sorted(dates) or len(set(dates)) != len(dates):
            raise CompanyAnalysisContractError("news activity daily_counts must be ascending unique dates")
        for name in ("recent_days", "base_days"):
            value = getattr(self, name)
            if isinstance(value, bool) or not isinstance(value, int) or value < 1:
                raise CompanyAnalysisContractError(f"news activity {name} must be a positive integer")
        _news_count(self.recent_items, "news activity recent_items")
        _news_count(self.base_items, "news activity base_items")
        recent = _news_tone_triple(
            (self.recent_good, self.recent_bad, self.recent_neutral), "news activity recent tone",
        )
        base = _news_tone_triple(
            (self.base_good, self.base_bad, self.base_neutral), "news activity base tone",
        )
        if recent:
            expected = _news_tone_of(cast('int', self.recent_good), cast('int', self.recent_bad))
            if self.tone != expected:
                raise CompanyAnalysisContractError(
                    f"news activity tone must be {expected} for its recent counts"
                )
        elif self.tone is not None:
            raise CompanyAnalysisContractError("news activity tone requires the recent tone counts")
        _optional_text(self.blank_reason, "news activity blank_reason")
        complete = recent and base and self.recent_items is not None and self.base_items is not None
        if not complete and not self.blank_reason:
            raise CompanyAnalysisContractError("news activity with a count missing requires blank_reason")
        if not isinstance(self.items, tuple) or any(
            not isinstance(item, NewsToneItem) for item in self.items
        ):
            raise CompanyAnalysisContractError("news activity items must be a NewsToneItem tuple")
        ids = [item.item_id for item in self.items]
        if len(set(ids)) != len(ids):
            raise CompanyAnalysisContractError("news activity item ids must be unique")
        if any(not isinstance(v, str) or not v.strip() for v in self.sources) or len(
            set(self.sources)
        ) != len(self.sources):
            raise CompanyAnalysisContractError("news activity sources must be unique non-empty strings")

    def to_dict(self) -> dict[str, Any]:
        return {
            "as_of": self.as_of,
            "source_revision": self.source_revision,
            "tone_rule": self.tone_rule,
            "window_start": self.window_start,
            "window_end": self.window_end,
            "daily_counts": [item.to_dict() for item in self.daily_counts],
            "recent_days": self.recent_days,
            "base_days": self.base_days,
            "recent_items": self.recent_items,
            "recent_good": self.recent_good,
            "recent_bad": self.recent_bad,
            "recent_neutral": self.recent_neutral,
            "base_items": self.base_items,
            "base_good": self.base_good,
            "base_bad": self.base_bad,
            "base_neutral": self.base_neutral,
            "tone": self.tone,
            "blank_reason": self.blank_reason,
            "items": [item.to_dict() for item in self.items],
            "sources": list(self.sources),
        }

    @classmethod
    def from_dict(cls, raw: object) -> NewsActivity:
        if not isinstance(raw, dict):
            raise CompanyAnalysisContractError("news_activity must be an object")
        counts = raw.get("daily_counts", [])
        items = raw.get("items", [])
        if not isinstance(counts, list) or not isinstance(items, list):
            raise CompanyAnalysisContractError("news activity daily_counts and items must be arrays")
        return cls(
            as_of=cast('str', raw.get("as_of")),
            source_revision=cast('str', raw.get("source_revision")),
            tone_rule=cast('str', raw.get("tone_rule")),
            window_start=raw.get("window_start"),
            window_end=raw.get("window_end"),
            daily_counts=tuple(NewsDayCount.from_dict(item) for item in counts),
            recent_days=raw.get("recent_days", 3),
            base_days=raw.get("base_days", 60),
            recent_items=raw.get("recent_items"),
            recent_good=raw.get("recent_good"),
            recent_bad=raw.get("recent_bad"),
            recent_neutral=raw.get("recent_neutral"),
            base_items=raw.get("base_items"),
            base_good=raw.get("base_good"),
            base_bad=raw.get("base_bad"),
            base_neutral=raw.get("base_neutral"),
            tone=raw.get("tone"),
            blank_reason=raw.get("blank_reason"),
            items=tuple(NewsToneItem.from_dict(item) for item in items),
            sources=tuple(raw.get("sources", ())),
        )


@dataclass(frozen=True)
class ValuationInputReceipt:
    """Exact native calculation inputs; source clocks are not historical availability proof."""

    source_utf8: str
    sha256: str

    def __post_init__(self) -> None:
        if (not isinstance(self.source_utf8, str) or not isinstance(self.sha256, str)
                or hashlib.sha256(self.source_utf8.encode("utf-8")).hexdigest() != self.sha256):
            raise CompanyAnalysisContractError("valuation input receipt hash mismatch")
        try:
            raw = json.loads(self.source_utf8)
        except (TypeError, ValueError) as exc:
            raise CompanyAnalysisContractError("invalid valuation input receipt JSON") from exc
        if (not isinstance(raw, dict) or raw.get("schema") != "valuation_input_receipt.v1"
                or raw.get("rule_version") != "valuation-inputs.v1.native_periods"
                or raw.get("market") not in {"KR", "US"}
                or not isinstance(raw.get("instrument_id"), str) or not raw["instrument_id"]
                or not isinstance(raw.get("quote"), dict)
                or not isinstance(raw.get("metrics"), dict)
                or set(raw["metrics"]) != {"per", "pbr", "bps", "eps"}):
            raise CompanyAnalysisContractError("unsupported valuation input receipt")
        for name, row in raw["metrics"].items():
            if not isinstance(row, dict) or "value" not in row:
                raise CompanyAnalysisContractError("valuation metric receipt missing")
            _finite(row["value"], f"valuation receipt {name}")
            if (row.get("state") != ("OBSERVED" if row["value"] is not None else "NOT_READY")
                    or not isinstance(row.get("method"), str) or not row["method"]
                    or not isinstance(row.get("inputs"), list)
                    or (row.get("reason") is not None and not isinstance(row["reason"], str))):
                raise CompanyAnalysisContractError("valuation metric receipt inconsistent")

    def value(self) -> dict[str, Any]:
        return json.loads(self.source_utf8)

    def to_dict(self) -> dict[str, Any]:
        return {"source_utf8": self.source_utf8, "sha256": self.sha256, "receipt": self.value()}

    @classmethod
    def from_dict(cls, raw: object) -> ValuationInputReceipt:
        if not isinstance(raw, dict):
            raise CompanyAnalysisContractError("valuation receipt must be an object")
        result = cls(raw.get("source_utf8"), raw.get("sha256"))
        if (set(raw) != {"source_utf8", "sha256", "receipt"}
                or json.dumps(raw["receipt"], sort_keys=True, ensure_ascii=False, allow_nan=False)
                != json.dumps(result.value(), sort_keys=True, ensure_ascii=False, allow_nan=False)):
            raise CompanyAnalysisContractError("valuation receipt view differs from original input")
        return result


@dataclass(frozen=True)
class ValuationSnapshot:
    """가격과 재무에서 파생한 밸류에이션(자동매매·리포트 공용 저장 — UI 재계산 아님).

    파생 지표이므로 독립 evidence 를 만들지 않고, 계산에 쓴 입력의 revision(가격 bar·재무)을
    함께 보관한다. 유효성은 CompanyAnalysis.__post_init__ 이 그 두 revision 이 usable evidence 로
    pin 됐는지 검사해 보장한다(파생값의 provenance 정직성). 산출 불가한 지표는 지어내지 않고
    None 으로 남긴다.

    **생산자는 1단 하나(G4 · 리드 6e 2026-10-14)**: 가격 = 마지막 완료 일봉 종가, EPS = 최근 4분기
    TTM(지배) 또는 최근 회계연도 EPS, BPS = 지배주주 자본 ÷ (상장주식수 - 자기주식수), PER·PBR = 가격 ÷
    각 값 — Rust ``stock_analysis::valuation::basis`` 를 1단 분석(``analysis_universe``)이 부르고,
    데스크·점수·리포트는 심층 문서를 1단 위에 겹친 문서(``read::merge_deep``)에서 읽는다. 심층 생산자는
    밸류에이션을 내지 않는다(이 클래스는 1단 밸류에이션과 구 저장본을 읽는다). ``kis_reference_pbr`` =
    KIS 통상 PBR(참고)이고 괴리·mismatch 는 그것과 이 PBR 의 차이다(2026-08-07 'KIS 주값' 결정은 G4 가
    뒤집음 — 구 저장본의 ``pbr_source="kis"``·``"finnhub"`` 행은 그때의 정의 그대로 읽힌다).
    ⚠️ ``shares_basis="COMMON_LISTED"`` = 분모가 **보통주** 상장주식수.

    ``net_debt``/``interest_coverage`` 는 같은 최신 연간 재무에서 온 레버리지 축이다(가격 무관).
    ``interest_coverage`` = 영업이익 / 현금이자지급액 — 이자비용(손익)이 아니라 현금흐름표의
    이자지급액이라 조달구조가 같은 회사끼리 비교할 때만 의미가 있다.

    Native 1단 계산은 지표별 원 입력을 ``input_receipt``에 보존한다. 그 경로의 연간
    PER와 최신 보고 자본 PBR는 각각 다른 기간/판본을 쓸 수 있고 receipt SHA가 묶음을
    가리킨다. Reference v1의 미보존 주식 종류를 이 계약의 검증된 shares_basis로
    추정해 채우지 않는다(그때 shares_basis 는 원천 id). 원 입력 보존은 provider 진위/당시
    가용성 증명이 아니다.

    **영수증 있는 밸류에이션 = 1단 것, 검사는 Rust 한 곳(리드 6e 2026-10-14)**: 밸류에이션 수치의
    생산자는 1단 하나이고 Python 은 그것을 만들지 않는다(심층 문서에 겹치는 것은 Rust ``read::merge_deep``,
    점수 작업 ``stock-analysis scores`` 는 ``read::lay_over``).
    영수증의 해시·식별·네 지표·지표값, 시세(가격·bar 판본·통화), ``fundamentals_revision`` =
    ``valuation_inputs:<sha>``, BPS 분모(입력 [자본, 상장주식수(, 자기주식수)] 모양·주식 종류 열거·
    ``COMMON_LISTED_LESS_TREASURY``)는 Rust ``stock_analysis::read::document`` 가 문서를 낼 때
    (``valuation_inputs::decode`` · ``bps_denominator``) 검사하고, 1단 문서는 두 판본을 자기 근거
    구획에 pin 한다. 여기서는 영수증과 표시 값의 묶음(해시·시세·판본 이름·지표값)만 다시 보고,
    주식 종류 열거·분모 입력 모양·근거 구획 pin 은 영수증 없는 구 저장본에만 적용한다 — 심층 문서에
    겹친 1단 밸류에이션의 출처는 영수증이지 심층 문서의 근거 구획이 아니다.
    """

    as_of: str
    price: float
    price_revision: str
    fundamentals_revision: str
    eps: float | None = None
    per: float | None = None
    pbr: float | None = None
    bps: float | None = None
    shares_outstanding: float | None = None
    shares_basis: str | None = None
    kis_reference_pbr: float | None = None
    pbr_reference_deviation_pct: float | None = None
    pbr_reference_mismatch: bool | None = None
    net_debt: float | None = None
    interest_coverage: float | None = None
    # 파생 소스 provenance(SU-4 · additive). 화면이 PBR/BPS 를 어느 소스로 냈는지 표시한다.
    # ``self`` = 원 재무로 자체 계산(KR KIS·US SEC) · ``finnhub`` = Finnhub 연간 비율 스탬프.
    # 구 저장본은 키가 없어 None(미표기) — 값이 있으면 :data:`_VALUATION_SOURCES` 중 하나다.
    pbr_source: str | None = None
    bps_source: str | None = None
    input_receipt: ValuationInputReceipt | None = None
    # 기준이 비운 지표마다 (지표, 원인 코드, 원인 문장) — Rust ``valuation::basis`` 의 Gap 그대로
    # (G4 · 84 데스크가 칸 원인으로 옮김, 다시 추리하지 않음). 구 저장본은 비어 있다.
    basis_gaps: tuple[tuple[str, str, str], ...] = ()

    def __post_init__(self) -> None:
        _iso(self.as_of, "valuation as_of")
        _finite(self.price, "valuation price", positive=True)
        _text(self.price_revision, "valuation price_revision")
        _text(self.fundamentals_revision, "valuation fundamentals_revision")
        _finite(self.eps, "valuation eps")
        _finite(self.per, "valuation per")
        _finite(self.pbr, "valuation pbr")
        _finite(self.bps, "valuation bps")
        _finite(self.shares_outstanding, "valuation shares_outstanding", positive=True)
        _finite(self.kis_reference_pbr, "valuation kis_reference_pbr")
        _finite(self.pbr_reference_deviation_pct, "valuation pbr_reference_deviation_pct")
        _finite(self.net_debt, "valuation net_debt")
        _finite(self.interest_coverage, "valuation interest_coverage")
        # 영수증 있는 1단 밸류에이션의 분모 종류는 Rust 가 영수증으로 검사한다(클래스 설명).
        if (self.input_receipt is None and self.shares_basis is not None
                and self.shares_basis not in _SHARES_BASES):
            raise CompanyAnalysisContractError(
                f"valuation shares_basis must be one of {sorted(_SHARES_BASES)}"
            )
        if self.shares_basis is not None and (not isinstance(self.shares_basis, str)
                                              or not self.shares_basis.strip()):
            raise CompanyAnalysisContractError("valuation shares_basis must be non-empty text")
        if (self.shares_outstanding is None) != (self.shares_basis is None):
            raise CompanyAnalysisContractError(
                "valuation shares_outstanding and shares_basis must be all present or absent"
            )
        # KIS 통상 PBR 경로의 BPS 는 가격/PBR 이라 주식수 없이도 성립한다.
        if (
            self.bps is not None
            and self.shares_outstanding is None
            and self.bps_source != "kis"
        ):
            raise CompanyAnalysisContractError("valuation bps requires shares_outstanding")
        if self.pbr_reference_mismatch is not None and not isinstance(
            self.pbr_reference_mismatch, bool
        ):
            raise CompanyAnalysisContractError(
                "valuation pbr_reference_mismatch must be boolean"
            )
        # KIS 참고 PBR 은 혼자 설 수 있다(이 PBR 이 비어도 참고 값은 사실이다). 괴리와 판정은 한 덩어리 —
        # 판정만 있고 근거(괴리율)가 없으면 화면이 사유를 말할 수 없다 — 이고, 참고 값과 이 PBR 이 있을 때만.
        if (self.pbr_reference_deviation_pct is None) != (self.pbr_reference_mismatch is None):
            raise CompanyAnalysisContractError(
                "valuation PBR deviation and mismatch must be both present or absent"
            )
        if self.pbr_reference_deviation_pct is not None and (
            self.kis_reference_pbr is None or self.pbr is None
        ):
            raise CompanyAnalysisContractError(
                "valuation PBR deviation requires the KIS reference and this PBR"
            )
        if not isinstance(self.basis_gaps, tuple):
            raise CompanyAnalysisContractError("valuation basis gaps must be immutable")
        seen: set[str] = set()
        for gap in self.basis_gaps:
            if (not isinstance(gap, tuple) or len(gap) != 3
                    or gap[0] not in ("eps", "per", "pbr", "bps") or gap[0] in seen):
                raise CompanyAnalysisContractError("valuation basis gap must name one figure once")
            _text(gap[1], "valuation basis gap code")
            _text(gap[2], "valuation basis gap detail")
            if getattr(self, gap[0]) is not None:
                raise CompanyAnalysisContractError(f"valuation {gap[0]} has a value and a gap")
            seen.add(gap[0])
        for name in ("pbr_source", "bps_source"):
            value = getattr(self, name)
            if value is not None and value not in _VALUATION_SOURCES:
                raise CompanyAnalysisContractError(
                    f"valuation {name} must be one of {sorted(_VALUATION_SOURCES)}"
                )
        if self.input_receipt is not None:
            if not isinstance(self.input_receipt, ValuationInputReceipt):
                raise CompanyAnalysisContractError("valuation input receipt must be immutable and typed")
            raw = self.input_receipt.value()
            if (raw["quote"].get("price") != self.price
                    or raw["quote"].get("bar_revision") != self.price_revision
                    or self.fundamentals_revision != "valuation_inputs:" + self.input_receipt.sha256
                    or any(raw["metrics"][name]["value"] != getattr(self, name)
                           for name in ("per", "pbr", "bps", "eps"))):
                raise CompanyAnalysisContractError("valuation outcome differs from original receipt")
            # BPS 분모(입력 모양·자기주식 차감·종류)는 Rust ``valuation_inputs::bps_denominator``.
            if self.bps is None and (self.shares_outstanding is not None
                                     or self.shares_basis is not None):
                raise CompanyAnalysisContractError("valuation receipt has no BPS share denominator")
        # 소스 라벨은 그 지표가 있을 때만 의미를 가진다 — 값 없이 라벨만 남기면 거짓 provenance 다.
        if self.bps_source is not None and self.bps is None:
            raise CompanyAnalysisContractError("valuation bps_source requires a bps value")
        if self.pbr_source is not None and self.pbr is None:
            raise CompanyAnalysisContractError("valuation pbr_source requires a pbr value")

    def to_dict(self) -> dict[str, Any]:
        return {
            "as_of": self.as_of,
            "price": self.price,
            "price_revision": self.price_revision,
            "fundamentals_revision": self.fundamentals_revision,
            "eps": self.eps,
            "per": self.per,
            "pbr": self.pbr,
            "bps": self.bps,
            "shares_outstanding": self.shares_outstanding,
            "shares_basis": self.shares_basis,
            "kis_reference_pbr": self.kis_reference_pbr,
            "pbr_reference_deviation_pct": self.pbr_reference_deviation_pct,
            "pbr_reference_mismatch": self.pbr_reference_mismatch,
            "net_debt": self.net_debt,
            "interest_coverage": self.interest_coverage,
            "pbr_source": self.pbr_source,
            "bps_source": self.bps_source,
            **({"input_receipt": self.input_receipt.to_dict()} if self.input_receipt is not None else {}),
            **({"basis_gaps": {metric: {"code": code, "detail": detail}
                               for metric, code, detail in self.basis_gaps}}
               if self.basis_gaps else {}),
        }

    @classmethod
    def from_dict(cls, raw: object) -> ValuationSnapshot:
        if not isinstance(raw, dict):
            raise CompanyAnalysisContractError("valuation must be an object")
        mismatch = raw.get("pbr_reference_mismatch")
        return cls(
            as_of=cast('str', raw.get("as_of")), price=cast('float', raw.get("price")),
            price_revision=cast('str', raw.get("price_revision")),
            fundamentals_revision=cast('str', raw.get("fundamentals_revision")),
            eps=raw.get("eps"), per=raw.get("per"), pbr=raw.get("pbr"), bps=raw.get("bps"),
            shares_outstanding=raw.get("shares_outstanding"),
            shares_basis=raw.get("shares_basis"),
            kis_reference_pbr=raw.get("kis_reference_pbr"),
            pbr_reference_deviation_pct=raw.get("pbr_reference_deviation_pct"),
            pbr_reference_mismatch=None if mismatch is None else bool(mismatch),
            net_debt=raw.get("net_debt"),
            interest_coverage=raw.get("interest_coverage"),
            # 구 저장본은 키가 없다 — None(미표기).
            pbr_source=raw.get("pbr_source"),
            bps_source=raw.get("bps_source"),
            input_receipt=(ValuationInputReceipt.from_dict(raw["input_receipt"])
                           if raw.get("input_receipt") is not None else None),
            basis_gaps=tuple(
                (str(metric), cast('str', gap.get("code")), cast('str', gap.get("detail")))
                for metric, gap in cast('dict[str, Any]', raw.get("basis_gaps") or {}).items()
                if isinstance(gap, dict)
            ),
        )


_MA_WINDOWS = (5, 20, 60, 120, 240)  # KR chart convention (5/20/60/120/240-day)
_BOLLINGER_WINDOW = 20
_BOLLINGER_NUM_STD = 2.0
_RANGE_WINDOW = 252  # ~52 trading weeks
# 매물대 버킷 라벨 — 값의 SSOT 는 stockbot/structure/producers/overhead_supply.py 의 OVERHEAD_SUPPLY_*
# 상수이고, 그 접두어를 벗긴 짧은 라벨만 저장한다. 이 기저 계약은 CORE 레이어(stockbot.structure)를
# import 할 수 없으므로(tests/unit/test_layer_boundary.py) 문자열을 여기에 못박고, 실제 매핑
# drift 는 producer 상수를 직접 import 하는 조립부(stockbot/analysis/build_company_analysis.py)가
# import 시점에 검사한다.
_SUPPLY_BUCKETS = frozenset({"HEAVY", "LIGHT", "CLEAR"})


@dataclass(frozen=True)
class TechnicalSnapshot:
    """가격 봉에서 파생한 기술적 지표(리포트·자동매매 공용 저장 — UI 재계산 아님).

    valuation 과 같은 파생 계약이다: 독립 evidence 를 만들지 않고 계산에 쓴 가격 bar 의 revision
    (bar_set_id)을 함께 보관하며, CompanyAnalysis.__post_init__ 이 그 revision 이 usable price
    evidence 로 pin 됐는지 검사한다. 모든 값은 정본 `trade.shared.indicators` 함수로 계산하므로
    스캐너·백테스트·리포트가 **동일한 계산식**을 쓴다(계산식 이원화 0). 단 완성봉 집합이 같아야 값도
    같으므로, 이 producer 는 스캐너와 동일한 완성봉 규율을 따라야 한다(당일 미완성봉 유입 여부는 라이브
    probe 로 확정 — 아직 미검증). 봉이 부족한 지표(예: 240일선·52주 고저)는 지어내지 않고 None 으로
    남기며 bar_count 로 커버리지를 정직 표기한다(원칙 A/D).

    레벨 블록(prior_high/low·supply_*·vp_*·swing_*)은 **스캔 후보가 아닌 임의 검색 종목도** 매물대·
    주요 지지/저항을 갖게 하는 additive optional 필드다. 값은 스캔 파이프라인과 **같은 producer**
    (trade/levels/producers/overhead_supply.py · _swings.py)가 산출하며, 이 기저 계약은 CORE 레이어를
    import 할 수 없으므로(test_layer_boundary) 계산·부착은 조립부
    (trade/application/build_company_analysis.py)가 한다 — 여기서는 계약(범위·순서·all-or-nothing)만
    강제한다. 전부 None 기본값이라 이 블록이 없던 저장본도 그대로 파싱된다(하위호환).
    """

    as_of: str
    price: float
    bar_revision: str
    bar_count: int
    atr14: float | None = None
    rsi14: float | None = None
    sma5: float | None = None
    sma20: float | None = None
    sma60: float | None = None
    sma120: float | None = None
    sma240: float | None = None
    bb_lower: float | None = None
    bb_mid: float | None = None
    bb_upper: float | None = None
    high_252: float | None = None
    low_252: float | None = None
    # 직전 거래일(as_of 세션 이전 최근접 완료봉) 고저 — 당일 미완성봉을 쓰지 않는다.
    prior_high: float | None = None
    prior_low: float | None = None
    # 현재가 위 최근접 매물벽(daily-OHLCV imputed VAP). CLEAR 면 zone 3종은 없다(날조 금지).
    supply_bucket: str | None = None          # HEAVY / LIGHT / CLEAR
    supply_zone_lo: float | None = None
    supply_zone_hi: float | None = None
    supply_zone_strength: float | None = None  # zone 거래량 / 윈도우 총거래량 ∈ (0, 1]
    # 정식 Value Area(시장 프로파일 POC/VAH/VAL) — 전체 분포의 정적 S/R 축.
    vp_poc: float | None = None
    vp_vah: float | None = None
    vp_val: float | None = None
    # 확정 일봉 zigzag 스윙 기준 현재가 아래/위 최근접 1개(없으면 각각 None).
    swing_support: float | None = None
    swing_resistance: float | None = None
    # 시장 리스크 블록(additive) — 종목 일봉 x 소속 보드 지수 일봉. 정본 계산은
    # stockbot.market_data.factor_momentum(rolling_beta·annualized_std)이 소유하고,
    # 부착은 조립부(stockbot/analysis/build_company_analysis.py)가 한다(기저 계약 → CORE import 금지).
    # 창을 다 채우지 못하면(상장 직후 등) 전부 None — 짧은 표본으로 베타를 지어내지 않는다.
    beta: float | None = None
    beta_window_days: int | None = None
    beta_sample: int | None = None
    beta_benchmark: str | None = None
    realized_vol_annual_pct: float | None = None
    residual_vol_annual_pct: float | None = None
    daily_basis: DailyAnalysisBasis | None = None

    def __post_init__(self) -> None:
        _iso(self.as_of, "technical as_of")
        _finite(self.price, "technical price", positive=True)
        _text(self.bar_revision, "technical bar_revision")
        if self.daily_basis is not None:
            basis = self.daily_basis
            if (not isinstance(basis, DailyAnalysisBasis) or basis.status == "NOT_READY"
                    or basis.completed_bar_revision != self.bar_revision or basis.included_count != self.bar_count):
                raise CompanyAnalysisContractError("technicals differ from completed daily basis")
            if datetime.fromisoformat(basis.cutoff) > datetime.fromisoformat(self.as_of):
                raise CompanyAnalysisContractError("technical daily basis is after technical cutoff")
        if isinstance(self.bar_count, bool) or not isinstance(self.bar_count, int) or self.bar_count < 1:
            raise CompanyAnalysisContractError("technical bar_count must be a positive integer")
        _finite(self.atr14, "technical atr14", positive=True)
        rsi = _finite(self.rsi14, "technical rsi14")
        if rsi is not None and not 0.0 <= rsi <= 100.0:
            raise CompanyAnalysisContractError("technical rsi14 must be within [0, 100]")
        for name in (
            "sma5", "sma20", "sma60", "sma120", "sma240",
            "bb_mid", "bb_upper", "high_252", "low_252",
        ):
            _finite(getattr(self, name), f"technical {name}", positive=True)
        # bb_lower = mid - k*std 는 고변동 구간에서 합법적으로 0 이하가 될 수 있다(가격이 아니라 밴드
        # 경계값). positive 를 강제하면 급등·급락주에서 계약이 던지고 CompanyAnalysis 생산 전체가
        # abort 된다 — finite 만 요구하고 정합성은 아래 순서 불변식(lower<=mid<=upper)으로 잡는다.
        _finite(self.bb_lower, "technical bb_lower")
        band = (self.bb_lower, self.bb_mid, self.bb_upper)
        if any(value is not None for value in band):
            if any(value is None for value in band):
                raise CompanyAnalysisContractError("bollinger bands must be all present or all absent")
            assert self.bb_lower is not None and self.bb_mid is not None and self.bb_upper is not None
            if not self.bb_lower <= self.bb_mid <= self.bb_upper:
                raise CompanyAnalysisContractError("bollinger bands must be ordered lower<=mid<=upper")
        if self.high_252 is not None and self.low_252 is not None and self.low_252 > self.high_252:
            raise CompanyAnalysisContractError("high_252 must not be below low_252")
        self._check_levels()
        self._check_market_risk()

    def _check_market_risk(self) -> None:
        """베타·변동성 블록의 범위와 all-or-nothing 불변식.

        베타는 '무엇에 대한 베타인지'(벤치마크)와 '몇 개 표본으로 쟀는지'가 없으면 해석 불가라
        네 필드를 한 덩어리로 강제한다. 변동성 두 축은 베타 없이도 성립하지만(잔차 변동성만 베타
        의존) 음수는 있을 수 없다.
        """
        _finite(self.beta, "technical beta")
        for name in ("realized_vol_annual_pct", "residual_vol_annual_pct"):
            value = _finite(getattr(self, name), f"technical {name}")
            if value is not None and value < 0:
                raise CompanyAnalysisContractError(f"technical {name} must be non-negative")
        for name in ("beta_window_days", "beta_sample"):
            value = getattr(self, name)
            if value is not None and (
                isinstance(value, bool) or not isinstance(value, int) or value < 1
            ):
                raise CompanyAnalysisContractError(f"technical {name} must be a positive integer")
        _optional_text(self.beta_benchmark, "technical beta_benchmark")
        beta_block = (
            self.beta, self.beta_window_days, self.beta_sample, self.beta_benchmark,
        )
        if any(value is not None for value in beta_block) and any(
            value is None for value in beta_block
        ):
            raise CompanyAnalysisContractError(
                "technical beta requires window, sample and benchmark together"
            )
        if self.residual_vol_annual_pct is not None and self.beta is None:
            raise CompanyAnalysisContractError(
                "technical residual volatility requires a beta"
            )
        if self.beta_sample is not None and self.beta_window_days is not None and (
            self.beta_sample > self.beta_window_days
        ):
            raise CompanyAnalysisContractError(
                "technical beta_sample must not exceed beta_window_days"
            )

    def _check_levels(self) -> None:
        """레벨 블록(전일 고저·매물대·Value Area·스윙 S/R)의 범위·순서·all-or-nothing 불변식.

        부분 방출(예: zone_lo 만 있고 zone_hi 없음)은 producer 상 불가능하므로 계약이 fail-loud 로
        막는다 — 조용히 반쪽 레벨을 표면에 흘리면 차트에 존재하지 않는 벽이 그려진다.
        """
        for name in (
            "prior_high", "prior_low", "supply_zone_lo", "supply_zone_hi",
            "vp_poc", "vp_vah", "vp_val", "swing_support", "swing_resistance",
        ):
            _finite(getattr(self, name), f"technical {name}", positive=True)
        prior = (self.prior_high, self.prior_low)
        if any(value is not None for value in prior):
            if any(value is None for value in prior):
                raise CompanyAnalysisContractError("prior day high/low must be all present or absent")
            assert self.prior_low is not None and self.prior_high is not None
            if self.prior_low > self.prior_high:
                raise CompanyAnalysisContractError("prior_low must not be above prior_high")
        if self.supply_bucket is not None and self.supply_bucket not in _SUPPLY_BUCKETS:
            raise CompanyAnalysisContractError(
                f"technical supply_bucket must be one of {sorted(_SUPPLY_BUCKETS)}"
            )
        strength = _finite(self.supply_zone_strength, "technical supply_zone_strength")
        if strength is not None and not 0.0 < strength <= 1.0:
            raise CompanyAnalysisContractError("technical supply_zone_strength must be within (0, 1]")
        zone = (self.supply_zone_lo, self.supply_zone_hi, self.supply_zone_strength)
        if any(value is not None for value in zone):
            if any(value is None for value in zone):
                raise CompanyAnalysisContractError("supply zone lo/hi/strength must be all present or absent")
            assert self.supply_zone_lo is not None and self.supply_zone_hi is not None
            if self.supply_zone_lo > self.supply_zone_hi:
                raise CompanyAnalysisContractError("supply_zone_lo must not be above supply_zone_hi")
            if self.supply_bucket not in {"HEAVY", "LIGHT"}:
                raise CompanyAnalysisContractError("supply zone requires a HEAVY or LIGHT bucket")
        elif self.supply_bucket in {"HEAVY", "LIGHT"}:
            raise CompanyAnalysisContractError("HEAVY/LIGHT supply bucket requires a zone")
        value_area = (self.vp_poc, self.vp_vah, self.vp_val)
        if any(value is not None for value in value_area):
            if any(value is None for value in value_area):
                raise CompanyAnalysisContractError("value area poc/vah/val must be all present or absent")
            assert (
                self.vp_val is not None and self.vp_poc is not None and self.vp_vah is not None
            )
            if not self.vp_val <= self.vp_poc <= self.vp_vah:
                raise CompanyAnalysisContractError("value area must be ordered val<=poc<=vah")
        if (
            self.swing_support is not None
            and self.swing_resistance is not None
            and self.swing_support > self.swing_resistance
        ):
            raise CompanyAnalysisContractError("swing_support must not be above swing_resistance")

    def to_dict(self) -> dict[str, Any]:
        return {
            "as_of": self.as_of,
            "price": self.price,
            "bar_revision": self.bar_revision,
            "bar_count": self.bar_count,
            "atr14": self.atr14,
            "rsi14": self.rsi14,
            "sma5": self.sma5,
            "sma20": self.sma20,
            "sma60": self.sma60,
            "sma120": self.sma120,
            "sma240": self.sma240,
            "bb_lower": self.bb_lower,
            "bb_mid": self.bb_mid,
            "bb_upper": self.bb_upper,
            "high_252": self.high_252,
            "low_252": self.low_252,
            "prior_high": self.prior_high,
            "prior_low": self.prior_low,
            "supply_bucket": self.supply_bucket,
            "supply_zone_lo": self.supply_zone_lo,
            "supply_zone_hi": self.supply_zone_hi,
            "supply_zone_strength": self.supply_zone_strength,
            "vp_poc": self.vp_poc,
            "vp_vah": self.vp_vah,
            "vp_val": self.vp_val,
            "swing_support": self.swing_support,
            "swing_resistance": self.swing_resistance,
            "beta": self.beta,
            "beta_window_days": self.beta_window_days,
            "beta_sample": self.beta_sample,
            "beta_benchmark": self.beta_benchmark,
            "realized_vol_annual_pct": self.realized_vol_annual_pct,
            "residual_vol_annual_pct": self.residual_vol_annual_pct,
            **({"daily_basis": self.daily_basis.to_dict()} if self.daily_basis is not None else {}),
        }

    @classmethod
    def from_dict(cls, raw: object) -> TechnicalSnapshot:
        """레벨 블록 키가 없는 구 저장본도 그대로 읽는다(``raw.get`` → None → 필드 기본값)."""
        if not isinstance(raw, dict):
            raise CompanyAnalysisContractError("technicals must be an object")
        return cls(
            as_of=cast('str', raw.get("as_of")), price=cast('float', raw.get("price")),
            bar_revision=cast('str', raw.get("bar_revision")), bar_count=cast('int', raw.get("bar_count")),
            atr14=raw.get("atr14"), rsi14=raw.get("rsi14"),
            sma5=raw.get("sma5"), sma20=raw.get("sma20"), sma60=raw.get("sma60"),
            sma120=raw.get("sma120"), sma240=raw.get("sma240"),
            bb_lower=raw.get("bb_lower"), bb_mid=raw.get("bb_mid"), bb_upper=raw.get("bb_upper"),
            high_252=raw.get("high_252"), low_252=raw.get("low_252"),
            prior_high=raw.get("prior_high"), prior_low=raw.get("prior_low"),
            supply_bucket=raw.get("supply_bucket"),
            supply_zone_lo=raw.get("supply_zone_lo"), supply_zone_hi=raw.get("supply_zone_hi"),
            supply_zone_strength=raw.get("supply_zone_strength"),
            vp_poc=raw.get("vp_poc"), vp_vah=raw.get("vp_vah"), vp_val=raw.get("vp_val"),
            swing_support=raw.get("swing_support"),
            swing_resistance=raw.get("swing_resistance"),
            beta=raw.get("beta"),
            beta_window_days=raw.get("beta_window_days"),
            beta_sample=raw.get("beta_sample"),
            beta_benchmark=raw.get("beta_benchmark"),
            realized_vol_annual_pct=raw.get("realized_vol_annual_pct"),
            residual_vol_annual_pct=raw.get("residual_vol_annual_pct"),
            daily_basis=DailyAnalysisBasis.from_dict(raw["daily_basis"]) if raw.get("daily_basis") is not None else None,
        )


def compute_technicals(
    chart_series: ChartSeries | None,
    market_snapshot: MarketSnapshot | None,
) -> TechnicalSnapshot | None:
    """가격 봉 + 현재가에서 기술적 지표를 파생한다(순수 함수·look-ahead 없음).

    봉은 ChartSeries 계약이 strictly chronological(oldest-first)을 보장하므로 그대로
    정본 indicator 함수에 넘긴다. 산출 불가한 지표는 지어내지 않고 None(원칙 A/D). 봉 또는
    현재가가 없으면 None. bar_revision 은 계산 입력인 bar_set_id 로, price_bars evidence 가 이를
    pin 하고 있어야 CompanyAnalysis 가 통과시킨다.

    레벨 블록(prior_high/low·supply_*·vp_*·swing_*)은 여기서 채우지 않는다 — producer 가 CORE
    레이어(trade.levels)에 있어 기저 계약이 import 할 수 없다(test_layer_boundary). 조립부
    ``trade.application.build_company_analysis.attach_price_levels`` 가 같은 ChartSeries·atr14 로
    계산해 부착한다.
    """
    if chart_series is None or market_snapshot is None:
        return None
    bars = chart_series.bars
    if not bars:
        return None
    basis = market_snapshot.daily_basis
    if basis is not None and (basis.status == "NOT_READY" or basis.completed_bar_revision != chart_series.bar_set_id
                              or basis.included_count != len(bars) or basis.completed_through != bars[-1].date):
        raise CompanyAnalysisContractError("technical input bars differ from completed daily basis")
    closes = [bar.close for bar in bars]
    sma = {window: simple_moving_average(closes, window) for window in _MA_WINDOWS}
    band = bollinger_bands(closes, _BOLLINGER_WINDOW, _BOLLINGER_NUM_STD)
    bb_lower, bb_mid, bb_upper = band if band is not None else (None, None, None)
    high_252 = low_252 = None
    if len(bars) >= _RANGE_WINDOW:
        window_bars = bars[-_RANGE_WINDOW:]
        high_252 = max(bar.high for bar in window_bars)
        low_252 = min(bar.low for bar in window_bars)
    return TechnicalSnapshot(
        as_of=market_snapshot.price_as_of,
        price=market_snapshot.price,
        bar_revision=chart_series.bar_set_id,
        bar_count=len(bars),
        daily_basis=basis,
        # ChartBar (frozen dataclass, read-only fields) structurally satisfies wilder_atr's
        # _BarLike Protocol (high/low/close/volume) but mypy requires settable Protocol
        # members to match frozen attributes exactly — same limitation as gate_funnel._EvalLike.
        atr14=wilder_atr(cast("Sequence[Any]", bars), 14),
        rsi14=wilder_rsi(closes, 14),
        sma5=sma[5],
        sma20=sma[20],
        sma60=sma[60],
        sma120=sma[120],
        sma240=sma[240],
        bb_lower=bb_lower,
        bb_mid=bb_mid,
        bb_upper=bb_upper,
        high_252=high_252,
        low_252=low_252,
    )


PEAK_SCOPE_LOOKBACK_WINDOW = "LOOKBACK_WINDOW"
_PEAK_SCOPES = frozenset({PEAK_SCOPE_LOOKBACK_WINDOW})


@dataclass(frozen=True)
class DrawdownFromHigh:
    """보관 중인 일봉 창 안의 고점 대비 현재가 낙폭.

    ⚠️ **'사상 최고' 가 아니다.** 계산 창은 이 분석이 pin 한 일봉 시계열(현재 750 거래일 ≈ 3년)
    뿐이고, 그보다 오래된 고점은 애초에 보유하지 않는다. 그래서 :attr:`peak_scope` 를
    ``LOOKBACK_WINDOW`` 로 못박고 :attr:`lookback_bars` · 창 시작/종료일을 함께 실어, 표면이
    "3년 내 고점 대비"라고 말할 수 있게 한다(이력 한계를 값으로 노출 — 원칙 A/D).

    낙폭은 종가 고점 기준과 장중 고가 기준 **둘 다** 보관한다(같은 종목도 기준에 따라 다르다).
    현재가가 창 안 고점을 넘어선 신고가 구간에서는 값이 음수가 된다 — 0 으로 깎지 않는다.
    """

    lookback_bars: int
    window_start_date: str
    window_end_date: str
    price: float
    peak_close: float
    peak_close_date: str
    peak_high: float
    peak_high_date: str
    drawdown_from_close_pct: float
    drawdown_from_high_pct: float
    peak_scope: str = PEAK_SCOPE_LOOKBACK_WINDOW

    def __post_init__(self) -> None:
        if isinstance(self.lookback_bars, bool) or not isinstance(self.lookback_bars, int) or self.lookback_bars < 1:
            raise CompanyAnalysisContractError("lookback_bars must be a positive integer")
        for name in ("window_start_date", "window_end_date", "peak_close_date", "peak_high_date"):
            _calendar_date(getattr(self, name), f"drawdown {name}")
        if self.window_start_date > self.window_end_date:
            raise CompanyAnalysisContractError("drawdown window_start_date must not follow window_end_date")
        for name in ("peak_close_date", "peak_high_date"):
            value = getattr(self, name)
            if not self.window_start_date <= value <= self.window_end_date:
                raise CompanyAnalysisContractError(f"drawdown {name} must fall inside the window")
        for name in ("price", "peak_close", "peak_high"):
            _finite(getattr(self, name), f"drawdown {name}", positive=True)
        if self.peak_high < self.peak_close:
            raise CompanyAnalysisContractError("peak_high must not be below peak_close")
        for name in ("drawdown_from_close_pct", "drawdown_from_high_pct"):
            _finite(getattr(self, name), f"drawdown {name}")
        if self.peak_scope not in _PEAK_SCOPES:
            raise CompanyAnalysisContractError(
                f"drawdown peak_scope must be one of {sorted(_PEAK_SCOPES)}"
            )

    def to_dict(self) -> dict[str, Any]:
        return {
            "lookback_bars": self.lookback_bars,
            "window_start_date": self.window_start_date,
            "window_end_date": self.window_end_date,
            "price": self.price,
            "peak_close": self.peak_close,
            "peak_close_date": self.peak_close_date,
            "peak_high": self.peak_high,
            "peak_high_date": self.peak_high_date,
            "drawdown_from_close_pct": self.drawdown_from_close_pct,
            "drawdown_from_high_pct": self.drawdown_from_high_pct,
            "peak_scope": self.peak_scope,
        }

    @classmethod
    def from_dict(cls, raw: object) -> DrawdownFromHigh:
        if not isinstance(raw, dict):
            raise CompanyAnalysisContractError("drawdown must be an object")
        return cls(
            lookback_bars=cast('int', raw.get("lookback_bars")),
            window_start_date=cast('str', raw.get("window_start_date")),
            window_end_date=cast('str', raw.get("window_end_date")),
            price=cast('float', raw.get("price")),
            peak_close=cast('float', raw.get("peak_close")),
            peak_close_date=cast('str', raw.get("peak_close_date")),
            peak_high=cast('float', raw.get("peak_high")),
            peak_high_date=cast('str', raw.get("peak_high_date")),
            drawdown_from_close_pct=cast('float', raw.get("drawdown_from_close_pct")),
            drawdown_from_high_pct=cast('float', raw.get("drawdown_from_high_pct")),
            peak_scope=raw.get("peak_scope", PEAK_SCOPE_LOOKBACK_WINDOW),
        )


@dataclass(frozen=True)
class PreferredSpread:
    """보통주 대비 우선주 괴리율. 우선주가 없는 종목은 이 블록 자체가 없다(0 으로 만들지 않는다).

    ``discount_pct`` = (보통주 - 우선주) / 보통주 * 100. 국장 우선주는 통상 보통주보다 싸서
    양수지만, 배당·유동성 사정으로 역전(음수)될 수 있으므로 부호를 강제하지 않는다.
    ``candidate_count`` 는 마스터에서 탐지된 우선주 종목 수이고, 값이 2 이상이면 대표 1종목
    (아래 ``preferred_symbol``)만 조회했다는 뜻이다.
    """

    common_symbol: str
    common_price: float
    preferred_symbol: str
    preferred_name: str
    preferred_price: float
    preferred_price_as_of: str
    discount_pct: float
    candidate_count: int
    source: str

    def __post_init__(self) -> None:
        for name in ("common_symbol", "preferred_symbol", "preferred_name", "source"):
            _text(getattr(self, name), f"preferred spread {name}")
        if self.common_symbol == self.preferred_symbol:
            raise CompanyAnalysisContractError("preferred symbol must differ from the common symbol")
        _finite(self.common_price, "preferred spread common_price", positive=True)
        _finite(self.preferred_price, "preferred spread preferred_price", positive=True)
        _iso(self.preferred_price_as_of, "preferred spread preferred_price_as_of")
        _finite(self.discount_pct, "preferred spread discount_pct")
        if (
            isinstance(self.candidate_count, bool)
            or not isinstance(self.candidate_count, int)
            or self.candidate_count < 1
        ):
            raise CompanyAnalysisContractError("preferred spread candidate_count must be positive")

    def to_dict(self) -> dict[str, Any]:
        return {
            "common_symbol": self.common_symbol,
            "common_price": self.common_price,
            "preferred_symbol": self.preferred_symbol,
            "preferred_name": self.preferred_name,
            "preferred_price": self.preferred_price,
            "preferred_price_as_of": self.preferred_price_as_of,
            "discount_pct": self.discount_pct,
            "candidate_count": self.candidate_count,
            "source": self.source,
        }

    @classmethod
    def from_dict(cls, raw: object) -> PreferredSpread:
        if not isinstance(raw, dict):
            raise CompanyAnalysisContractError("preferred_spread must be an object")
        return cls(
            common_symbol=cast('str', raw.get("common_symbol")), common_price=cast('float', raw.get("common_price")),
            preferred_symbol=cast('str', raw.get("preferred_symbol")),
            preferred_name=cast('str', raw.get("preferred_name")),
            preferred_price=cast('float', raw.get("preferred_price")),
            preferred_price_as_of=cast('str', raw.get("preferred_price_as_of")),
            discount_pct=cast('float', raw.get("discount_pct")),
            candidate_count=cast('int', raw.get("candidate_count")), source=cast('str', raw.get("source")),
        )


@dataclass(frozen=True)
class MarketCapStanding:
    """시가총액과 동종 섹터(중분류) 내 시총 순위.

    순위 모집단 = **밸류 마스터**(``data/state/kis_value_master.json`` — SC-1② 가 같은 마스터 zip
    꼬리에서 전 유니버스 시총을 파싱해 영속) 중 이 종목과 같은 업종코드를 가진 종목들이다.
    업종 그룹 키는 스크린(:mod:`trade.strategy.ranking.core_screen`)과 같은 중분류-우선 축이라
    "산업 내 몇 위"가 두 화면에서 갈리지 않는다. 산출은 :func:`trade.strategy.ranking.sector_peers.
    build_sector_peer_standing` 단독 소유(추가 조회 0콜).

    순위를 못 낸 경우(업종 미부여·밸류 마스터에 없음·마스터가 분석 PIT 보다 최신)만
    :attr:`rank_blank_reason` 에 사유를 남긴다 — 근사 순위를 지어내지 않는다.
    """

    market_cap_krw: float
    market_cap_revision: str
    sector: str | None = None
    sector_rank: int | None = None
    sector_peer_count: int | None = None
    rank_blank_reason: str | None = None
    # 순위를 잰 모집단의 as-of(밸류 마스터 취득일 YYYYMMDD). 순위와 기준일은 항상 함께 다닌다.
    rank_asof: str | None = None

    def __post_init__(self) -> None:
        _finite(self.market_cap_krw, "market cap market_cap_krw", positive=True)
        _text(self.market_cap_revision, "market cap market_cap_revision")
        _optional_text(self.sector, "market cap sector")
        _optional_text(self.rank_blank_reason, "market cap rank_blank_reason")
        _optional_text(self.rank_asof, "market cap rank_asof")
        for name in ("sector_rank", "sector_peer_count"):
            value = getattr(self, name)
            if value is not None and (
                isinstance(value, bool) or not isinstance(value, int) or value < 1
            ):
                raise CompanyAnalysisContractError(f"market cap {name} must be a positive integer")
        rank = (self.sector_rank, self.sector_peer_count)
        if any(value is not None for value in rank):
            if any(value is None for value in rank):
                raise CompanyAnalysisContractError("sector rank and peer count must be all present or absent")
            assert self.sector_rank is not None and self.sector_peer_count is not None
            if self.sector_rank > self.sector_peer_count:
                raise CompanyAnalysisContractError("sector_rank must not exceed sector_peer_count")
            # 순위는 모집단 as-of 없이 존재할 수 없다 — 언제 기준의 몇 위인지 모르면 해석 불가.
            if not self.rank_asof:
                raise CompanyAnalysisContractError("sector rank requires rank_asof")
        elif self.rank_blank_reason is None:
            raise CompanyAnalysisContractError("missing sector rank requires rank_blank_reason")

    def to_dict(self) -> dict[str, Any]:
        return {
            "market_cap_krw": self.market_cap_krw,
            "market_cap_revision": self.market_cap_revision,
            "sector": self.sector,
            "sector_rank": self.sector_rank,
            "sector_peer_count": self.sector_peer_count,
            "rank_blank_reason": self.rank_blank_reason,
            "rank_asof": self.rank_asof,
        }

    @classmethod
    def from_dict(cls, raw: object) -> MarketCapStanding:
        if not isinstance(raw, dict):
            raise CompanyAnalysisContractError("market_cap must be an object")
        return cls(
            market_cap_krw=cast('float', raw.get("market_cap_krw")),
            market_cap_revision=cast('str', raw.get("market_cap_revision")),
            sector=raw.get("sector"), sector_rank=raw.get("sector_rank"),
            sector_peer_count=raw.get("sector_peer_count"),
            rank_blank_reason=raw.get("rank_blank_reason"),
            rank_asof=raw.get("rank_asof"),
        )


@dataclass(frozen=True)
class DerivedMetrics:
    """신규 소스 없이 이미 pin 된 일봉·현재가에서 파생한 비교 지표 묶음(우선주 시세 1콜 제외).

    세 블록은 서로 독립이라 하나가 없어도 나머지는 남는다. 없는 블록은 반드시
    :attr:`blank_reasons` 에 (블록, 사유) 로 남긴다 — 빈 블록을 이유 없이 지우면 화면이
    "해당 없음"과 "수집 실패"를 구별하지 못한다.
    """

    as_of: str
    source_revision: str
    bar_revision: str
    drawdown: DrawdownFromHigh | None = None
    preferred_spread: PreferredSpread | None = None
    market_cap: MarketCapStanding | None = None
    blank_reasons: tuple[tuple[str, str], ...] = field(default_factory=tuple)

    def __post_init__(self) -> None:
        _iso(self.as_of, "derived metrics as_of")
        _text(self.source_revision, "derived metrics source_revision")
        _text(self.bar_revision, "derived metrics bar_revision")
        for name, expected in (
            ("drawdown", DrawdownFromHigh),
            ("preferred_spread", PreferredSpread),
            ("market_cap", MarketCapStanding),
        ):
            value = getattr(self, name)
            if value is not None and not isinstance(value, expected):
                raise CompanyAnalysisContractError(
                    f"derived metrics {name} must be {expected.__name__}"
                )
        if not isinstance(self.blank_reasons, tuple) or any(
            not isinstance(item, tuple)
            or len(item) != 2
            or any(not isinstance(part, str) or not part.strip() for part in item)
            for item in self.blank_reasons
        ):
            raise CompanyAnalysisContractError(
                "derived metrics blank_reasons must be (block, reason) string pairs"
            )
        blocks = [item[0] for item in self.blank_reasons]
        if len(set(blocks)) != len(blocks):
            raise CompanyAnalysisContractError("derived metrics blank_reasons blocks must be unique")
        for name in ("drawdown", "preferred_spread", "market_cap"):
            if getattr(self, name) is None and name not in blocks:
                raise CompanyAnalysisContractError(
                    f"derived metrics {name} is absent without a blank_reason"
                )
            if getattr(self, name) is not None and name in blocks:
                raise CompanyAnalysisContractError(
                    f"derived metrics {name} is present but also carries a blank_reason"
                )

    def to_dict(self) -> dict[str, Any]:
        return {
            "as_of": self.as_of,
            "source_revision": self.source_revision,
            "bar_revision": self.bar_revision,
            "drawdown": self.drawdown.to_dict() if self.drawdown else None,
            "preferred_spread": (
                self.preferred_spread.to_dict() if self.preferred_spread else None
            ),
            "market_cap": self.market_cap.to_dict() if self.market_cap else None,
            "blank_reasons": [list(item) for item in self.blank_reasons],
        }

    @classmethod
    def from_dict(cls, raw: object) -> DerivedMetrics:
        if not isinstance(raw, dict):
            raise CompanyAnalysisContractError("derived_metrics must be an object")
        drawdown_raw = raw.get("drawdown")
        preferred_raw = raw.get("preferred_spread")
        market_cap_raw = raw.get("market_cap")
        blank_raw = raw.get("blank_reasons") or []
        if not isinstance(blank_raw, list):
            raise CompanyAnalysisContractError("derived metrics blank_reasons must be an array")
        return cls(
            as_of=cast('str', raw.get("as_of")), source_revision=cast('str', raw.get("source_revision")),
            bar_revision=cast('str', raw.get("bar_revision")),
            drawdown=DrawdownFromHigh.from_dict(drawdown_raw) if drawdown_raw is not None else None,
            preferred_spread=(
                PreferredSpread.from_dict(preferred_raw) if preferred_raw is not None else None
            ),
            market_cap=(
                MarketCapStanding.from_dict(market_cap_raw) if market_cap_raw is not None else None
            ),
            blank_reasons=tuple(
                tuple(item) if isinstance(item, (list, tuple)) else item for item in blank_raw
            ),
        )


PIOTROSKI_MAX_SCORE = 9


@dataclass(frozen=True)
class PiotroskiSnapshot:
    """Piotroski F-Score 9항목 결과의 리포트 투영(스캐너와 **같은 순수 함수** 산출).

    계산은 ``trade.strategy.signals.fundamentals.piotroski.compute_piotroski_f_score`` 단독 소유이고,
    입력 쌍은 스캐너가 쓰는 것과 **같은 게이트**(연속 2개년 연간 · 동일 scope/currency/unit)를 통과한
    DART 재무다 — 리포트와 스캐너가 다른 F-Score 를 말할 수 없다.

    ``coverage`` = 데이터가 있어 **실제로 평가된** 항목 수(0~9). ``f_score`` 는 그중 충족한 수라
    항상 ``f_score <= coverage`` 다. coverage 가 낮은 f_score 는 품질 점수가 아니라 하한이므로 두
    값을 절대 분리해 표시하지 않는다(원본 모듈 경고).
    ``cfo_proxy_used=True`` 면 영업현금흐름 대신 영업이익 proxy 로 ②④를 평가했다는 뜻이다.
    """

    f_score: int
    coverage: int
    source: str
    fundamentals_revision: str
    current_period: str
    prior_period: str
    cfo_proxy_used: bool = False
    components: tuple[tuple[str, bool], ...] = field(default_factory=tuple)
    missing_components: tuple[str, ...] = field(default_factory=tuple)
    prior_fundamentals_revision: str | None = None
    rule_version: str | None = None
    period_basis: str | None = None
    component_reasons: tuple[tuple[str, str], ...] = field(default_factory=tuple)

    def __post_init__(self) -> None:
        for name in ("f_score", "coverage"):
            value = getattr(self, name)
            if (
                isinstance(value, bool)
                or not isinstance(value, int)
                or not 0 <= value <= PIOTROSKI_MAX_SCORE
            ):
                raise CompanyAnalysisContractError(
                    f"piotroski {name} must be an integer within [0, {PIOTROSKI_MAX_SCORE}]"
                )
        if self.f_score > self.coverage:
            raise CompanyAnalysisContractError("piotroski f_score cannot exceed coverage")
        for name in ("source", "fundamentals_revision", "current_period", "prior_period"):
            _text(getattr(self, name), f"piotroski {name}")
        if self.current_period == self.prior_period:
            raise CompanyAnalysisContractError("piotroski periods must differ")
        if not isinstance(self.cfo_proxy_used, bool):
            raise CompanyAnalysisContractError("piotroski cfo_proxy_used must be boolean")
        if not isinstance(self.components, tuple) or any(
            not isinstance(item, tuple)
            or len(item) != 2
            or not isinstance(item[0], str)
            or not item[0].strip()
            or not isinstance(item[1], bool)
            for item in self.components
        ):
            raise CompanyAnalysisContractError(
                "piotroski components must be (name, bool) pairs"
            )
        names = [item[0] for item in self.components]
        if len(set(names)) != len(names):
            raise CompanyAnalysisContractError("piotroski component names must be unique")
        if any(
            not isinstance(item, str) or not item.strip() for item in self.missing_components
        ) or len(set(self.missing_components)) != len(self.missing_components):
            raise CompanyAnalysisContractError(
                "piotroski missing_components must be unique non-empty strings"
            )
        if self.components and sum(1 for _, ok in self.components if ok) != self.f_score:
            raise CompanyAnalysisContractError(
                "piotroski components do not add up to f_score"
            )
        if self.prior_fundamentals_revision is not None:
            _text(self.prior_fundamentals_revision, "piotroski prior_fundamentals_revision")
        if self.rule_version is not None:
            from stockbot.shared.quant.piotroski_rule import CRITERIA, RULE_VERSION
            if self.rule_version != RULE_VERSION or self.prior_fundamentals_revision is None or self.period_basis not in {
                "REPORTED_ACCOUNT_DURATIONS", "PARTIAL_ACCOUNT_DURATIONS", "LEGACY_UNVERIFIED_ACCOUNT_PERIODS"}:
                raise CompanyAnalysisContractError("unsupported piotroski period validation")
            if (set(names) != set(CRITERIA) or not set(self.missing_components) <= set(names)
                    or self.coverage != len(names) - len(self.missing_components)
                    or any(ok for name, ok in self.components if name in self.missing_components)):
                raise CompanyAnalysisContractError("piotroski availability differs from component coverage")
        elif self.period_basis is not None or self.component_reasons or self.prior_fundamentals_revision is not None:
            raise CompanyAnalysisContractError("piotroski period metadata requires a rule version")
        if (not isinstance(self.component_reasons, tuple) or any(not isinstance(item, tuple) or len(item) != 2
                or not isinstance(item[0], str) or not isinstance(item[1], str) or not item[1].strip()
                for item in self.component_reasons)
                or len({name for name, _ in self.component_reasons}) != len(self.component_reasons)
                or (self.rule_version is not None and {name for name, _ in self.component_reasons} != set(self.missing_components))):
            raise CompanyAnalysisContractError("piotroski component reasons differ from exclusions")

    def to_dict(self) -> dict[str, Any]:
        result = {
            "f_score": self.f_score,
            "coverage": self.coverage,
            "source": self.source,
            "fundamentals_revision": self.fundamentals_revision,
            "current_period": self.current_period,
            "prior_period": self.prior_period,
            "cfo_proxy_used": self.cfo_proxy_used,
            "components": [list(item) for item in self.components],
            "missing_components": list(self.missing_components),
        }
        if self.rule_version is not None:
            result.update(rule_version=self.rule_version, period_basis=self.period_basis,
                component_reasons=[list(item) for item in self.component_reasons],
                prior_fundamentals_revision=self.prior_fundamentals_revision)
        return result

    @classmethod
    def from_dict(cls, raw: object) -> PiotroskiSnapshot:
        if not isinstance(raw, dict):
            raise CompanyAnalysisContractError("piotroski must be an object")
        components = raw.get("components", [])
        if not isinstance(components, list):
            raise CompanyAnalysisContractError("piotroski components must be an array")
        for name in ("missing_components", "component_reasons"):
            if name in raw and not isinstance(raw[name], (list, tuple)):
                raise CompanyAnalysisContractError(f"piotroski {name} must be an array")
        return cls(
            f_score=cast('int', raw.get("f_score")), coverage=cast('int', raw.get("coverage")),
            source=cast('str', raw.get("source")),
            fundamentals_revision=cast('str', raw.get("fundamentals_revision")),
            current_period=cast('str', raw.get("current_period")), prior_period=cast('str', raw.get("prior_period")),
            cfo_proxy_used=raw.get("cfo_proxy_used", False),
            components=tuple(
                (item[0], item[1]) if isinstance(item, (list, tuple)) and len(item) == 2
                else item
                for item in components
            ),
            missing_components=tuple(raw.get("missing_components", ())),
            prior_fundamentals_revision=raw.get("prior_fundamentals_revision"),
            rule_version=raw.get("rule_version"), period_basis=raw.get("period_basis"),
            component_reasons=tuple(tuple(item) if isinstance(item, list) else item for item in raw.get("component_reasons", ())),
        )


_TREASURY_KINDS = frozenset({"ACQUISITION", "DISPOSAL"})
_DILUTION_KINDS = frozenset({"CONVERTIBLE_BOND", "WARRANT_BOND", "RIGHTS_OFFERING"})


@dataclass(frozen=True)
class InsiderTrade:
    """임원·주요주주 특정증권등 소유상황보고 1건(OpenDART ``elestock``).

    ⚠️ ``filed_date`` 는 원문 ``rcept_dt`` 그대로 **YYYY-MM-DD**다(2026-08-02 실측 3371행 100%).
    ``shares_change`` 는 증감 주식수(음수 = 매도), ``ownership_pct`` 는 소유비율(%)이다 — 대형주는
    임원 지분이 0.00% 로 반올림돼 나오므로 비율만 보고 '변동 없음'이라 읽으면 안 된다(주식수를 본다).
    """

    filed_date: str
    receipt_no: str
    reporter: str
    officer_role: str | None = None
    registration: str | None = None
    major_shareholder: str | None = None
    shares_after: float | None = None
    shares_change: float | None = None
    ownership_pct: float | None = None
    ownership_change_pct: float | None = None
    # SEC Form 4 additive fields. KR OpenDART rows keep these None, so the shared contract
    # remains backward compatible while US transactions preserve their actual semantics.
    transaction_date: str | None = None
    transaction_code: str | None = None
    transaction_price: float | None = None
    security_title: str | None = None
    ownership_nature: str | None = None
    derivative: bool | None = None

    def __post_init__(self) -> None:
        _calendar_date(self.filed_date, "insider trade filed_date")
        _text(self.receipt_no, "insider trade receipt_no")
        _text(self.reporter, "insider trade reporter")
        for name in ("officer_role", "registration", "major_shareholder"):
            _optional_text(getattr(self, name), f"insider trade {name}")
        for name in (
            "shares_after", "shares_change", "ownership_pct", "ownership_change_pct",
            "transaction_price",
        ):
            _finite(getattr(self, name), f"insider trade {name}")
        if self.transaction_date is not None:
            _calendar_date(self.transaction_date, "insider trade transaction_date")
        for name in ("transaction_code", "security_title"):
            _optional_text(getattr(self, name), f"insider trade {name}")
        if self.ownership_nature not in {None, "DIRECT", "INDIRECT"}:
            raise CompanyAnalysisContractError(
                "insider trade ownership_nature must be DIRECT or INDIRECT"
            )
        if self.derivative is not None and not isinstance(self.derivative, bool):
            raise CompanyAnalysisContractError("insider trade derivative must be boolean")

    def to_dict(self) -> dict[str, Any]:
        return {
            "filed_date": self.filed_date,
            "receipt_no": self.receipt_no,
            "reporter": self.reporter,
            "officer_role": self.officer_role,
            "registration": self.registration,
            "major_shareholder": self.major_shareholder,
            "shares_after": self.shares_after,
            "shares_change": self.shares_change,
            "ownership_pct": self.ownership_pct,
            "ownership_change_pct": self.ownership_change_pct,
            "transaction_date": self.transaction_date,
            "transaction_code": self.transaction_code,
            "transaction_price": self.transaction_price,
            "security_title": self.security_title,
            "ownership_nature": self.ownership_nature,
            "derivative": self.derivative,
        }

    @classmethod
    def from_dict(cls, raw: object) -> InsiderTrade:
        if not isinstance(raw, dict):
            raise CompanyAnalysisContractError("insider trade must be an object")
        return cls(
            filed_date=cast('str', raw.get("filed_date")), receipt_no=cast('str', raw.get("receipt_no")),
            reporter=cast('str', raw.get("reporter")), officer_role=raw.get("officer_role"),
            registration=raw.get("registration"),
            major_shareholder=raw.get("major_shareholder"),
            shares_after=raw.get("shares_after"), shares_change=raw.get("shares_change"),
            ownership_pct=raw.get("ownership_pct"),
            ownership_change_pct=raw.get("ownership_change_pct"),
            transaction_date=raw.get("transaction_date"),
            transaction_code=raw.get("transaction_code"),
            transaction_price=raw.get("transaction_price"),
            security_title=raw.get("security_title"),
            ownership_nature=raw.get("ownership_nature"),
            derivative=raw.get("derivative"),
        )


@dataclass(frozen=True)
class MajorHolderChange:
    """주식등의 대량보유상황보고(5% 룰) 1건(OpenDART ``majorstock``).

    ⚠️ ``filed_date`` 도 **YYYY-MM-DD**다(2026-08-02 실측 40행 100%). 조사 메모에 있던
    "majorstock 은 YYYYMMDD 로 다르다"는 서술은 실응답과 어긋난다 — 실측이 이긴다(원칙 A).
    """

    filed_date: str
    receipt_no: str
    reporter: str
    report_type: str | None = None
    shares: float | None = None
    shares_change: float | None = None
    holding_pct: float | None = None
    holding_pct_change: float | None = None
    contract_shares: float | None = None
    contract_pct: float | None = None
    reason: str | None = None
    # SEC structured Schedule 13D/G additive provenance. KR OpenDART rows keep None.
    event_date: str | None = None
    issuer_cik: int | None = None
    cusip: str | None = None
    security_title: str | None = None
    previous_accession: str | None = None
    rule: str | None = None
    sole_voting_power: float | None = None
    shared_voting_power: float | None = None
    sole_dispositive_power: float | None = None
    shared_dispositive_power: float | None = None

    def __post_init__(self) -> None:
        _calendar_date(self.filed_date, "major holder filed_date")
        _text(self.receipt_no, "major holder receipt_no")
        _text(self.reporter, "major holder reporter")
        for name in (
            "report_type", "reason", "cusip", "security_title", "previous_accession", "rule",
        ):
            _optional_text(getattr(self, name), f"major holder {name}")
        for name in (
            "shares", "shares_change", "holding_pct", "holding_pct_change",
            "contract_shares", "contract_pct", "sole_voting_power", "shared_voting_power",
            "sole_dispositive_power", "shared_dispositive_power",
        ):
            _finite(getattr(self, name), f"major holder {name}")
        if self.event_date is not None:
            _calendar_date(self.event_date, "major holder event_date")
        if self.issuer_cik is not None and (
            not isinstance(self.issuer_cik, int) or self.issuer_cik <= 0
        ):
            raise CompanyAnalysisContractError("major holder issuer_cik must be positive integer")

    def to_dict(self) -> dict[str, Any]:
        return {
            "filed_date": self.filed_date,
            "receipt_no": self.receipt_no,
            "reporter": self.reporter,
            "report_type": self.report_type,
            "shares": self.shares,
            "shares_change": self.shares_change,
            "holding_pct": self.holding_pct,
            "holding_pct_change": self.holding_pct_change,
            "contract_shares": self.contract_shares,
            "contract_pct": self.contract_pct,
            "reason": self.reason,
            "event_date": self.event_date,
            "issuer_cik": self.issuer_cik,
            "cusip": self.cusip,
            "security_title": self.security_title,
            "previous_accession": self.previous_accession,
            "rule": self.rule,
            "sole_voting_power": self.sole_voting_power,
            "shared_voting_power": self.shared_voting_power,
            "sole_dispositive_power": self.sole_dispositive_power,
            "shared_dispositive_power": self.shared_dispositive_power,
        }

    @classmethod
    def from_dict(cls, raw: object) -> MajorHolderChange:
        if not isinstance(raw, dict):
            raise CompanyAnalysisContractError("major holder change must be an object")
        return cls(
            filed_date=cast('str', raw.get("filed_date")), receipt_no=cast('str', raw.get("receipt_no")),
            reporter=cast('str', raw.get("reporter")), report_type=raw.get("report_type"),
            shares=raw.get("shares"), shares_change=raw.get("shares_change"),
            holding_pct=raw.get("holding_pct"),
            holding_pct_change=raw.get("holding_pct_change"),
            contract_shares=raw.get("contract_shares"), contract_pct=raw.get("contract_pct"),
            reason=raw.get("reason"),
            event_date=raw.get("event_date"), issuer_cik=raw.get("issuer_cik"),
            cusip=raw.get("cusip"), security_title=raw.get("security_title"),
            previous_accession=raw.get("previous_accession"), rule=raw.get("rule"),
            sole_voting_power=raw.get("sole_voting_power"),
            shared_voting_power=raw.get("shared_voting_power"),
            sole_dispositive_power=raw.get("sole_dispositive_power"),
            shared_dispositive_power=raw.get("shared_dispositive_power"),
        )


@dataclass(frozen=True)
class TreasuryEvent:
    """자기주식 취득/처분 **결정** 1건(OpenDART ``tsstkAqDecsn``/``tsstkDpDecsn``).

    ⚠️ 이 두 API 에는 ``rcept_dt`` 필드가 **없다**(2026-08-02 실측 keys 29/32개). 접수일은
    ``rcept_no`` 앞 8자리에서 오고, ``decided_date``(이사회 결의일)는 원문이 "2026년 01월 28일"
    한글 표기라 파서가 ISO 로 정규화한다.
    ``amount_krw`` 는 취득/처분 **예정** 금액이다 — 결정이지 체결이 아니다(집행 여부는 별건).
    """

    kind: str
    filed_date: str
    receipt_no: str
    common_shares: float | None = None
    preferred_shares: float | None = None
    amount_krw: float | None = None
    decided_date: str | None = None
    period_start: str | None = None
    period_end: str | None = None
    purpose: str | None = None
    method: str | None = None

    def __post_init__(self) -> None:
        if self.kind not in _TREASURY_KINDS:
            raise CompanyAnalysisContractError(
                f"treasury kind must be one of {sorted(_TREASURY_KINDS)}"
            )
        _calendar_date(self.filed_date, "treasury filed_date")
        _text(self.receipt_no, "treasury receipt_no")
        for name in ("common_shares", "preferred_shares", "amount_krw"):
            value = _finite(getattr(self, name), f"treasury {name}")
            if value is not None and value < 0:
                raise CompanyAnalysisContractError(f"treasury {name} must be non-negative")
        for name in ("decided_date", "period_start", "period_end"):
            value = getattr(self, name)
            if value is not None:
                _calendar_date(value, f"treasury {name}")
        for name in ("purpose", "method"):
            _optional_text(getattr(self, name), f"treasury {name}")

    def to_dict(self) -> dict[str, Any]:
        return {
            "kind": self.kind,
            "filed_date": self.filed_date,
            "receipt_no": self.receipt_no,
            "common_shares": self.common_shares,
            "preferred_shares": self.preferred_shares,
            "amount_krw": self.amount_krw,
            "decided_date": self.decided_date,
            "period_start": self.period_start,
            "period_end": self.period_end,
            "purpose": self.purpose,
            "method": self.method,
        }

    @classmethod
    def from_dict(cls, raw: object) -> TreasuryEvent:
        if not isinstance(raw, dict):
            raise CompanyAnalysisContractError("treasury event must be an object")
        return cls(
            kind=cast('str', raw.get("kind")), filed_date=cast('str', raw.get("filed_date")),
            receipt_no=cast('str', raw.get("receipt_no")),
            common_shares=raw.get("common_shares"),
            preferred_shares=raw.get("preferred_shares"),
            amount_krw=raw.get("amount_krw"), decided_date=raw.get("decided_date"),
            period_start=raw.get("period_start"), period_end=raw.get("period_end"),
            purpose=raw.get("purpose"), method=raw.get("method"),
        )


@dataclass(frozen=True)
class DilutionEvent:
    """희석 결정 1건 — 전환사채(CB)·신주인수권부사채(BW)·유상증자(OpenDART 주요사항보고 3종).

    ``new_shares`` = 전환/행사 시 발행될 주식수(유증은 신주 발행수), ``shares_vs_total_pct`` =
    발행주식총수 대비 비율(CB/BW 는 원문 ``cvisstk_tisstk_vs`` 그대로, 유증은 신주/증자전 총수).
    ``conversion_price`` = 전환가액(CB) 또는 행사가액(BW)이고, **유상증자는 발행가액 필드가 응답에
    없어 항상 None** 이다(2026-08-02 실측 19키 — ``fv_ps``[액면가]만 있고 발행가는 없다).
    ``refix_floor_price`` 는 시가하락에 따른 전환가액 하향조정의 **최저 한도**로, 존재 자체가
    리픽싱 조항이 있다는 뜻이라 ``refix=True`` 와 함께 간다(추가 희석 위험의 표지).
    """

    kind: str
    filed_date: str
    receipt_no: str
    new_shares: float | None = None
    shares_vs_total_pct: float | None = None
    conversion_price: float | None = None
    refix: bool = False
    refix_floor_price: float | None = None
    face_amount_krw: float | None = None
    decided_date: str | None = None
    issue_method: str | None = None
    security_kind: str | None = None
    funding_purpose: str | None = None

    def __post_init__(self) -> None:
        if self.kind not in _DILUTION_KINDS:
            raise CompanyAnalysisContractError(
                f"dilution kind must be one of {sorted(_DILUTION_KINDS)}"
            )
        _calendar_date(self.filed_date, "dilution filed_date")
        _text(self.receipt_no, "dilution receipt_no")
        for name in (
            "new_shares", "shares_vs_total_pct", "conversion_price", "refix_floor_price",
            "face_amount_krw",
        ):
            value = _finite(getattr(self, name), f"dilution {name}")
            if value is not None and value < 0:
                raise CompanyAnalysisContractError(f"dilution {name} must be non-negative")
        if not isinstance(self.refix, bool):
            raise CompanyAnalysisContractError("dilution refix must be boolean")
        if self.refix_floor_price is not None and not self.refix:
            raise CompanyAnalysisContractError(
                "dilution refix_floor_price requires refix=True"
            )
        if self.decided_date is not None:
            _calendar_date(self.decided_date, "dilution decided_date")
        for name in ("issue_method", "security_kind", "funding_purpose"):
            _optional_text(getattr(self, name), f"dilution {name}")

    def to_dict(self) -> dict[str, Any]:
        return {
            "kind": self.kind,
            "filed_date": self.filed_date,
            "receipt_no": self.receipt_no,
            "new_shares": self.new_shares,
            "shares_vs_total_pct": self.shares_vs_total_pct,
            "conversion_price": self.conversion_price,
            "refix": self.refix,
            "refix_floor_price": self.refix_floor_price,
            "face_amount_krw": self.face_amount_krw,
            "decided_date": self.decided_date,
            "issue_method": self.issue_method,
            "security_kind": self.security_kind,
            "funding_purpose": self.funding_purpose,
        }

    @classmethod
    def from_dict(cls, raw: object) -> DilutionEvent:
        if not isinstance(raw, dict):
            raise CompanyAnalysisContractError("dilution event must be an object")
        return cls(
            kind=cast('str', raw.get("kind")), filed_date=cast('str', raw.get("filed_date")),
            receipt_no=cast('str', raw.get("receipt_no")), new_shares=raw.get("new_shares"),
            shares_vs_total_pct=raw.get("shares_vs_total_pct"),
            conversion_price=raw.get("conversion_price"),
            refix=bool(raw.get("refix", False)),
            refix_floor_price=raw.get("refix_floor_price"),
            face_amount_krw=raw.get("face_amount_krw"),
            decided_date=raw.get("decided_date"), issue_method=raw.get("issue_method"),
            security_kind=raw.get("security_kind"),
            funding_purpose=raw.get("funding_purpose"),
        )


@dataclass(frozen=True)
class RepurchasePeriod:
    """SEC companyfacts actual repurchase aggregate; not a board authorization event."""

    period_start: str
    period_end: str
    filed_date: str
    accession_number: str
    amount: float | None = None
    shares: float | None = None
    currency: str = "USD"
    amount_tag: str | None = None
    shares_tag: str | None = None

    def __post_init__(self) -> None:
        for name in ("period_start", "period_end", "filed_date"):
            _calendar_date(getattr(self, name), f"repurchase {name}")
        if self.period_start > self.period_end:
            raise CompanyAnalysisContractError("repurchase period_start must not follow end")
        _text(self.accession_number, "repurchase accession_number")
        _text(self.currency, "repurchase currency")
        for name in ("amount", "shares"):
            value = _finite(getattr(self, name), f"repurchase {name}")
            if value is not None and value < 0:
                raise CompanyAnalysisContractError(f"repurchase {name} must be non-negative")
        if self.amount is None and self.shares is None:
            raise CompanyAnalysisContractError("repurchase requires amount or shares")
        for name in ("amount_tag", "shares_tag"):
            _optional_text(getattr(self, name), f"repurchase {name}")

    def to_dict(self) -> dict[str, Any]:
        return {name: getattr(self, name) for name in self.__dataclass_fields__}

    @classmethod
    def from_dict(cls, raw: object) -> RepurchasePeriod:
        if not isinstance(raw, dict):
            raise CompanyAnalysisContractError("repurchase period must be an object")
        # raw.get(name) (single-arg, on an untyped dict) resolves to `Any | None` under mypy's
        # dict.get() overload — the reflective **kwargs unpack needs plain Any (byte-identical
        # at runtime; __post_init__ still validates each field).
        return cls(**cast("dict[str, Any]", {name: raw.get(name) for name in cls.__dataclass_fields__}))


@dataclass(frozen=True)
class DilutionProxy:
    """Observed EPS denominator dilution; not total CB/warrant/RSU potential dilution."""

    period_start: str
    period_end: str
    filed_date: str
    accession_number: str
    basic_weighted_average_shares: float
    diluted_weighted_average_shares: float
    incremental_dilutive_shares: float
    dilution_pct: float
    antidilutive_excluded_shares: float | None = None

    def __post_init__(self) -> None:
        for name in ("period_start", "period_end", "filed_date"):
            _calendar_date(getattr(self, name), f"dilution proxy {name}")
        if self.period_start > self.period_end:
            raise CompanyAnalysisContractError("dilution proxy start must not follow end")
        _text(self.accession_number, "dilution proxy accession_number")
        for name in (
            "basic_weighted_average_shares", "diluted_weighted_average_shares",
            "incremental_dilutive_shares", "dilution_pct", "antidilutive_excluded_shares",
        ):
            value = _finite(getattr(self, name), f"dilution proxy {name}")
            if value is not None and value < 0:
                raise CompanyAnalysisContractError(f"dilution proxy {name} must be non-negative")
        if self.diluted_weighted_average_shares < self.basic_weighted_average_shares:
            raise CompanyAnalysisContractError("diluted shares must not be below basic shares")

    def to_dict(self) -> dict[str, Any]:
        return {name: getattr(self, name) for name in self.__dataclass_fields__}

    @classmethod
    def from_dict(cls, raw: object) -> DilutionProxy:
        if not isinstance(raw, dict):
            raise CompanyAnalysisContractError("dilution proxy must be an object")
        return cls(**cast("dict[str, Any]", {name: raw.get(name) for name in cls.__dataclass_fields__}))


@dataclass(frozen=True)
class GovernanceEvents:
    """지배구조·자본거래 이벤트 4축(OpenDART per-symbol typed API 7종의 정규화 결과).

    네 축은 서로 독립이라 하나가 실패해도 나머지는 남는다. 어떤 축이 왜 비었는지는
    :attr:`blank_reasons` 가 (축, 사유)로 말한다 — "이벤트 없음"과 "조회 실패"를 화면이 구분할 수
    있어야 한다(§O-② 조용한 폴백 금지). 각 축은 **최신순(NEWEST-FIRST)** 이며 계약이 강제한다.
    """

    as_of: str
    source_revision: str
    insider_trades: tuple[InsiderTrade, ...] = field(default_factory=tuple)
    major_holders: tuple[MajorHolderChange, ...] = field(default_factory=tuple)
    treasury_events: tuple[TreasuryEvent, ...] = field(default_factory=tuple)
    dilution_events: tuple[DilutionEvent, ...] = field(default_factory=tuple)
    repurchase_periods: tuple[RepurchasePeriod, ...] = field(default_factory=tuple)
    dilution_proxies: tuple[DilutionProxy, ...] = field(default_factory=tuple)
    window_start: str | None = None
    window_end: str | None = None
    sources: tuple[str, ...] = field(default_factory=tuple)
    blank_reasons: tuple[tuple[str, str], ...] = field(default_factory=tuple)

    _AXES = ("insider_trades", "major_holders", "treasury_events", "dilution_events")

    def __post_init__(self) -> None:
        _iso(self.as_of, "governance as_of")
        _text(self.source_revision, "governance source_revision")
        for name, expected in (
            ("insider_trades", InsiderTrade),
            ("major_holders", MajorHolderChange),
            ("treasury_events", TreasuryEvent),
            ("dilution_events", DilutionEvent),
            ("repurchase_periods", RepurchasePeriod),
            ("dilution_proxies", DilutionProxy),
        ):
            rows = getattr(self, name)
            if not isinstance(rows, tuple) or any(
                not isinstance(item, expected) for item in rows
            ):
                raise CompanyAnalysisContractError(
                    f"governance {name} must be a {expected.__name__} tuple"
                )
            dates = [item.filed_date for item in rows]
            if dates != sorted(dates, reverse=True):
                raise CompanyAnalysisContractError(f"governance {name} must be newest-first")
        for name in ("window_start", "window_end"):
            value = getattr(self, name)
            if value is not None:
                _calendar_date(value, f"governance {name}")
        if (
            self.window_start is not None
            and self.window_end is not None
            and self.window_start > self.window_end
        ):
            raise CompanyAnalysisContractError(
                "governance window_start must not follow window_end"
            )
        if any(
            not isinstance(value, str) or not value.strip() for value in self.sources
        ) or len(set(self.sources)) != len(self.sources):
            raise CompanyAnalysisContractError("governance sources must be unique non-empty")
        if not isinstance(self.blank_reasons, tuple) or any(
            not isinstance(item, tuple)
            or len(item) != 2
            or any(not isinstance(part, str) or not part.strip() for part in item)
            for item in self.blank_reasons
        ):
            raise CompanyAnalysisContractError(
                "governance blank_reasons must be (axis, reason) string pairs"
            )
        axes = [item[0] for item in self.blank_reasons]
        if len(set(axes)) != len(axes):
            raise CompanyAnalysisContractError("governance blank_reasons axes must be unique")
        if any(axis not in self._AXES for axis in axes):
            raise CompanyAnalysisContractError(
                f"governance blank_reasons axis must be one of {list(self._AXES)}"
            )
        for axis in self._AXES:
            rows = getattr(self, axis)
            if rows and axis in axes:
                raise CompanyAnalysisContractError(
                    f"governance {axis} has rows but also carries a blank_reason"
                )
            # 빈 축은 반드시 사유를 갖는다 — "이 기간에 없음"과 "조회 실패"는 다른 사실이고,
            # 사유 없는 빈 배열은 화면에서 둘을 구분할 수 없게 만든다(§O-② 조용한 폴백 금지).
            if not rows and axis not in axes:
                raise CompanyAnalysisContractError(
                    f"governance {axis} is empty without a blank_reason"
                )

    def to_dict(self) -> dict[str, Any]:
        return {
            "as_of": self.as_of,
            "source_revision": self.source_revision,
            "insider_trades": [item.to_dict() for item in self.insider_trades],
            "major_holders": [item.to_dict() for item in self.major_holders],
            "treasury_events": [item.to_dict() for item in self.treasury_events],
            "dilution_events": [item.to_dict() for item in self.dilution_events],
            "repurchase_periods": [item.to_dict() for item in self.repurchase_periods],
            "dilution_proxies": [item.to_dict() for item in self.dilution_proxies],
            "window_start": self.window_start,
            "window_end": self.window_end,
            "sources": list(self.sources),
            "blank_reasons": [list(item) for item in self.blank_reasons],
        }

    @classmethod
    def from_dict(cls, raw: object) -> GovernanceEvents:
        if not isinstance(raw, dict):
            raise CompanyAnalysisContractError("governance must be an object")
        blank_raw = raw.get("blank_reasons") or []
        if not isinstance(blank_raw, list):
            raise CompanyAnalysisContractError("governance blank_reasons must be an array")

        def rows(name: str, parser: Callable[[object], Any]) -> tuple:
            value = raw.get(name) or []
            if not isinstance(value, list):
                raise CompanyAnalysisContractError(f"governance {name} must be an array")
            return tuple(parser(item) for item in value)

        return cls(
            as_of=cast('str', raw.get("as_of")), source_revision=cast('str', raw.get("source_revision")),
            insider_trades=rows("insider_trades", InsiderTrade.from_dict),
            major_holders=rows("major_holders", MajorHolderChange.from_dict),
            treasury_events=rows("treasury_events", TreasuryEvent.from_dict),
            dilution_events=rows("dilution_events", DilutionEvent.from_dict),
            repurchase_periods=rows("repurchase_periods", RepurchasePeriod.from_dict),
            dilution_proxies=rows("dilution_proxies", DilutionProxy.from_dict),
            window_start=raw.get("window_start"), window_end=raw.get("window_end"),
            sources=tuple(raw.get("sources", ())),
            blank_reasons=tuple(
                tuple(item) if isinstance(item, (list, tuple)) else item for item in blank_raw
            ),
        )


@dataclass(frozen=True)
class CreditBalanceRow:
    """하루치 신용거래(융자·대주) 잔고 — KIS ``daily-credit-balance`` 1행.

    2026-08-02 실측(005930 · ``FID_INPUT_DATE_1=20260731``)으로 확정한 의미::

        whol_loan_rmnd_stcn 21,607,489 / 상장주식수 5,919,637,922 = 0.365% = whol_loan_rmnd_rate 0.36
        whol_loan_new_stcn   6,625,909 / acml_vol   65,555,523     = 10.11% = whol_loan_gvrt      10.09

    즉 ``balance_ratio_pct``(rmnd_rate)가 **잔고율**이고, ``offer_ratio_pct``(gvrt)는 그날 신규
    신용매수/거래량 = **공여율**(잔고가 아니라 유량)이다. 둘을 바꿔 읽으면 "잔고 급감"이 사실은
    "신규 신용매수 감소"가 된다.
    ⚠️ ``*_amount`` 는 KIS 원값 그대로다(``amount_unit="KIS_RAW"``). 주식수 x 종가와 배수가
    일정하지 않아(실측 10,092 / 10,314 / 11,770) 단위 배수를 확정하지 못했다 — 지어내지 않고
    원값과 그 사실을 함께 보관한다. 비교·추세는 같은 열 안에서만 한다.
    ``settlement_date`` = 결제일(T+2). 조회 파라미터가 결제일 기준이라 최신 행의 거래일은 조회일보다
    통상 2 거래일 이르다.
    """

    date: str
    settlement_date: str | None = None
    close: float | None = None
    loan_new_qty: float | None = None
    loan_redeem_qty: float | None = None
    loan_balance_qty: float | None = None
    loan_new_amount: float | None = None
    loan_redeem_amount: float | None = None
    loan_balance_amount: float | None = None
    loan_balance_ratio_pct: float | None = None
    loan_offer_ratio_pct: float | None = None
    short_loan_new_qty: float | None = None
    short_loan_redeem_qty: float | None = None
    short_loan_balance_qty: float | None = None
    short_loan_balance_ratio_pct: float | None = None
    short_loan_offer_ratio_pct: float | None = None

    def __post_init__(self) -> None:
        _calendar_date(self.date, "credit balance date")
        if self.settlement_date is not None:
            _calendar_date(self.settlement_date, "credit balance settlement_date")
        _finite(self.close, "credit balance close", positive=True)
        for name in (
            "loan_new_qty", "loan_redeem_qty", "loan_balance_qty", "loan_new_amount",
            "loan_redeem_amount", "loan_balance_amount", "loan_balance_ratio_pct",
            "loan_offer_ratio_pct", "short_loan_new_qty", "short_loan_redeem_qty",
            "short_loan_balance_qty", "short_loan_balance_ratio_pct",
            "short_loan_offer_ratio_pct",
        ):
            value = _finite(getattr(self, name), f"credit balance {name}")
            if value is not None and value < 0:
                raise CompanyAnalysisContractError(f"credit balance {name} must be non-negative")

    def to_dict(self) -> dict[str, Any]:
        return {
            "date": self.date,
            "settlement_date": self.settlement_date,
            "close": self.close,
            "loan_new_qty": self.loan_new_qty,
            "loan_redeem_qty": self.loan_redeem_qty,
            "loan_balance_qty": self.loan_balance_qty,
            "loan_new_amount": self.loan_new_amount,
            "loan_redeem_amount": self.loan_redeem_amount,
            "loan_balance_amount": self.loan_balance_amount,
            "loan_balance_ratio_pct": self.loan_balance_ratio_pct,
            "loan_offer_ratio_pct": self.loan_offer_ratio_pct,
            "short_loan_new_qty": self.short_loan_new_qty,
            "short_loan_redeem_qty": self.short_loan_redeem_qty,
            "short_loan_balance_qty": self.short_loan_balance_qty,
            "short_loan_balance_ratio_pct": self.short_loan_balance_ratio_pct,
            "short_loan_offer_ratio_pct": self.short_loan_offer_ratio_pct,
        }

    @classmethod
    def from_dict(cls, raw: object) -> CreditBalanceRow:
        if not isinstance(raw, dict):
            raise CompanyAnalysisContractError("credit balance row must be an object")
        return cls(
            date=cast('str', raw.get("date")), settlement_date=raw.get("settlement_date"),
            close=raw.get("close"),
            loan_new_qty=raw.get("loan_new_qty"),
            loan_redeem_qty=raw.get("loan_redeem_qty"),
            loan_balance_qty=raw.get("loan_balance_qty"),
            loan_new_amount=raw.get("loan_new_amount"),
            loan_redeem_amount=raw.get("loan_redeem_amount"),
            loan_balance_amount=raw.get("loan_balance_amount"),
            loan_balance_ratio_pct=raw.get("loan_balance_ratio_pct"),
            loan_offer_ratio_pct=raw.get("loan_offer_ratio_pct"),
            short_loan_new_qty=raw.get("short_loan_new_qty"),
            short_loan_redeem_qty=raw.get("short_loan_redeem_qty"),
            short_loan_balance_qty=raw.get("short_loan_balance_qty"),
            short_loan_balance_ratio_pct=raw.get("short_loan_balance_ratio_pct"),
            short_loan_offer_ratio_pct=raw.get("short_loan_offer_ratio_pct"),
        )


@dataclass(frozen=True)
class CreditBalanceSeries:
    """일별 신용잔고 시계열(오름차순 · KIS 1콜 30행). 공매도/대차와 다른 축이다.

    신용융자 잔고 = 개인 레버리지의 저량이고, 급감은 반대매매·강제청산이 지나간 흔적일 수 있다.
    ``amount_unit`` 은 금액 열의 단위 라벨이며 현재 유일한 값은 ``KIS_RAW``(배수 미확정 — 행
    docstring 참조)다.
    """

    as_of: str
    source_revision: str
    source: str
    rows: tuple[CreditBalanceRow, ...]
    amount_unit: str = "KIS_RAW"

    def __post_init__(self) -> None:
        _iso(self.as_of, "credit balance as_of")
        _text(self.source_revision, "credit balance source_revision")
        _text(self.source, "credit balance source")
        if not isinstance(self.rows, tuple) or any(
            not isinstance(item, CreditBalanceRow) for item in self.rows
        ):
            raise CompanyAnalysisContractError(
                "credit balance rows must be a CreditBalanceRow tuple"
            )
        if not self.rows:
            raise CompanyAnalysisContractError("credit balance series requires at least one row")
        dates = [item.date for item in self.rows]
        if dates != sorted(dates) or len(set(dates)) != len(dates):
            raise CompanyAnalysisContractError(
                "credit balance rows must be strictly ascending unique dates"
            )
        if self.amount_unit != "KIS_RAW":
            raise CompanyAnalysisContractError("unsupported credit balance amount_unit")

    def to_dict(self) -> dict[str, Any]:
        return {
            "as_of": self.as_of,
            "source_revision": self.source_revision,
            "source": self.source,
            "amount_unit": self.amount_unit,
            "rows": [item.to_dict() for item in self.rows],
        }

    @classmethod
    def from_dict(cls, raw: object) -> CreditBalanceSeries:
        if not isinstance(raw, dict):
            raise CompanyAnalysisContractError("credit_balance must be an object")
        rows = raw.get("rows")
        if not isinstance(rows, list):
            raise CompanyAnalysisContractError("credit balance rows must be an array")
        return cls(
            as_of=cast('str', raw.get("as_of")), source_revision=cast('str', raw.get("source_revision")),
            source=cast('str', raw.get("source")),
            rows=tuple(CreditBalanceRow.from_dict(item) for item in rows),
            amount_unit=raw.get("amount_unit", "KIS_RAW"),
        )


@dataclass(frozen=True)
class InstitutionalManagerHolding:
    manager_cik: int
    manager_name: str
    reported_shares: float
    reported_value_usd: float | None = None

    def __post_init__(self) -> None:
        if not isinstance(self.manager_cik, int) or self.manager_cik <= 0:
            raise CompanyAnalysisContractError("institutional manager_cik must be positive")
        _text(self.manager_name, "institutional manager_name")
        for name in ("reported_shares", "reported_value_usd"):
            value = _finite(getattr(self, name), f"institutional {name}")
            if value is not None and value < 0:
                raise CompanyAnalysisContractError(f"institutional {name} must be non-negative")

    def to_dict(self) -> dict[str, Any]:
        return {name: getattr(self, name) for name in self.__dataclass_fields__}

    @classmethod
    def from_dict(cls, raw: object) -> InstitutionalManagerHolding:
        if not isinstance(raw, dict):
            raise CompanyAnalysisContractError("institutional manager must be an object")
        return cls(**cast("dict[str, Any]", {name: raw.get(name) for name in cls.__dataclass_fields__}))


@dataclass(frozen=True)
class InstitutionalManagerChange:
    """One manager's comparable 13F position change across two report periods."""

    manager_cik: int
    manager_name: str
    current_shares: float
    previous_shares: float
    shares_change: float
    shares_change_pct: float | None
    status: str

    def __post_init__(self) -> None:
        if not isinstance(self.manager_cik, int) or self.manager_cik <= 0:
            raise CompanyAnalysisContractError(
                "institutional change manager_cik must be positive"
            )
        _text(self.manager_name, "institutional change manager_name")
        current = _finite(self.current_shares, "institutional change current_shares")
        previous = _finite(self.previous_shares, "institutional change previous_shares")
        change = _finite(self.shares_change, "institutional change shares_change")
        pct = _finite(self.shares_change_pct, "institutional change shares_change_pct")
        if current is None or previous is None or change is None:
            raise CompanyAnalysisContractError("institutional change shares are required")
        if current < 0 or previous < 0:
            raise CompanyAnalysisContractError(
                "institutional change position shares must be non-negative"
            )
        if not math.isclose(change, current - previous, rel_tol=1e-9, abs_tol=1e-6):
            raise CompanyAnalysisContractError(
                "institutional shares_change must equal current minus previous"
            )
        if self.status not in {"NEW", "INCREASED", "REDUCED", "EXITED"}:
            raise CompanyAnalysisContractError("unknown institutional change status")
        expected = (
            "NEW" if previous == 0 and current > 0
            else "EXITED" if previous > 0 and current == 0
            else "INCREASED" if change > 0
            else "REDUCED"
        )
        if self.status != expected or change == 0:
            raise CompanyAnalysisContractError(
                "institutional change status does not match position change"
            )
        if previous == 0 and pct is not None:
            raise CompanyAnalysisContractError(
                "new institutional positions must not fabricate a percentage change"
            )
        if previous > 0:
            expected_pct = change / previous * 100.0
            if pct is None or not math.isclose(
                pct, expected_pct, rel_tol=1e-9, abs_tol=1e-6
            ):
                raise CompanyAnalysisContractError(
                    "institutional shares_change_pct does not match prior shares"
                )

    def to_dict(self) -> dict[str, Any]:
        return {name: getattr(self, name) for name in self.__dataclass_fields__}

    @classmethod
    def from_dict(cls, raw: object) -> InstitutionalManagerChange:
        if not isinstance(raw, dict):
            raise CompanyAnalysisContractError(
                "institutional manager change must be an object"
            )
        return cls(**cast("dict[str, Any]", {name: raw.get(name) for name in cls.__dataclass_fields__}))


@dataclass(frozen=True)
class InstitutionalOwnershipSnapshot:
    """Quarterly SEC Form 13F reported holdings; never an investor-flow series."""

    report_period: str
    published_through: str
    cusip: str
    source_revision: str
    manager_count: int
    reported_shares: float
    reported_value_usd: float | None = None
    top_managers: tuple[InstitutionalManagerHolding, ...] = field(default_factory=tuple)
    quality_note: str | None = None
    cadence: str = "QUARTERLY"
    previous_report_period: str | None = None
    previous_published_through: str | None = None
    previous_manager_count: int | None = None
    comparison_manager_count: int | None = None
    comparison_coverage_pct: float | None = None
    comparable_current_shares: float | None = None
    comparable_previous_shares: float | None = None
    comparable_shares_change: float | None = None
    comparable_shares_change_pct: float | None = None
    top_increases: tuple[InstitutionalManagerChange, ...] = field(default_factory=tuple)
    top_decreases: tuple[InstitutionalManagerChange, ...] = field(default_factory=tuple)
    #: Report periods not counted because the 13F filing windows read do not cover their whole
    #: filing deadline (period end + 1 … + 45 days) — of the two latest periods past the 48-day
    #: delay (``stock_analysis::sec_13f``). A missing previous quarter is stated, never blank.
    withheld_periods: tuple[str, ...] = field(default_factory=tuple)

    def __post_init__(self) -> None:
        _calendar_date(self.report_period, "institutional report_period")
        if not isinstance(self.withheld_periods, tuple):
            raise CompanyAnalysisContractError("institutional withheld_periods must be a tuple")
        for period in self.withheld_periods:
            _calendar_date(period, "institutional withheld_period")
        _iso(self.published_through, "institutional published_through")
        _text(self.cusip, "institutional cusip")
        _text(self.source_revision, "institutional source_revision")
        if not isinstance(self.manager_count, int) or self.manager_count < 0:
            raise CompanyAnalysisContractError("institutional manager_count must be non-negative")
        shares = _finite(self.reported_shares, "institutional reported_shares")
        value = _finite(self.reported_value_usd, "institutional reported_value_usd")
        if shares is None or shares < 0 or (value is not None and value < 0):
            raise CompanyAnalysisContractError("institutional totals must be non-negative")
        if any(not isinstance(row, InstitutionalManagerHolding) for row in self.top_managers):
            raise CompanyAnalysisContractError("institutional top_managers has invalid row")
        if list(self.top_managers) != sorted(
            self.top_managers, key=lambda row: row.reported_shares, reverse=True
        ):
            raise CompanyAnalysisContractError("institutional top_managers must be shares-desc")
        _optional_text(self.quality_note, "institutional quality_note")
        if self.cadence != "QUARTERLY":
            raise CompanyAnalysisContractError("institutional cadence must be QUARTERLY")
        if self.previous_report_period is not None:
            _calendar_date(
                self.previous_report_period, "institutional previous_report_period"
            )
            if self.previous_report_period >= self.report_period:
                raise CompanyAnalysisContractError(
                    "institutional previous period must precede current period"
                )
        if self.previous_published_through is not None:
            _iso(
                self.previous_published_through,
                "institutional previous_published_through",
            )
        for name in (
            "previous_manager_count", "comparison_manager_count",
        ):
            count = getattr(self, name)
            if count is not None and (not isinstance(count, int) or count < 0):
                raise CompanyAnalysisContractError(
                    f"institutional {name} must be a non-negative integer"
                )
        coverage = _finite(
            self.comparison_coverage_pct, "institutional comparison_coverage_pct"
        )
        if coverage is not None and not 0 <= coverage <= 100:
            raise CompanyAnalysisContractError(
                "institutional comparison coverage must be between 0 and 100"
            )
        current_comparable = _finite(
            self.comparable_current_shares,
            "institutional comparable_current_shares",
        )
        previous_comparable = _finite(
            self.comparable_previous_shares,
            "institutional comparable_previous_shares",
        )
        comparable_change = _finite(
            self.comparable_shares_change,
            "institutional comparable_shares_change",
        )
        comparable_pct = _finite(
            self.comparable_shares_change_pct,
            "institutional comparable_shares_change_pct",
        )
        if any(value is not None for value in (
            current_comparable, previous_comparable, comparable_change, comparable_pct,
        )):
            if current_comparable is None or previous_comparable is None or comparable_change is None:
                raise CompanyAnalysisContractError(
                    "institutional comparable totals must be supplied together"
                )
            if current_comparable < 0 or previous_comparable < 0:
                raise CompanyAnalysisContractError(
                    "institutional comparable totals must be non-negative"
                )
            if not math.isclose(
                comparable_change,
                current_comparable - previous_comparable,
                rel_tol=1e-9,
                abs_tol=1e-6,
            ):
                raise CompanyAnalysisContractError(
                    "institutional comparable change must equal current minus previous"
                )
            if previous_comparable == 0 and comparable_pct is not None:
                raise CompanyAnalysisContractError(
                    "institutional comparable percentage needs a non-zero prior total"
                )
            if previous_comparable > 0 and (
                comparable_pct is None or not math.isclose(
                    comparable_pct,
                    comparable_change / previous_comparable * 100.0,
                    rel_tol=1e-9,
                    abs_tol=1e-6,
                )
            ):
                raise CompanyAnalysisContractError(
                    "institutional comparable percentage does not match totals"
                )
        if any(not isinstance(row, InstitutionalManagerChange) for row in (
            *self.top_increases, *self.top_decreases,
        )):
            raise CompanyAnalysisContractError(
                "institutional top changes have an invalid row"
            )
        if any(row.shares_change <= 0 for row in self.top_increases):
            raise CompanyAnalysisContractError("institutional increases must be positive")
        if any(row.shares_change >= 0 for row in self.top_decreases):
            raise CompanyAnalysisContractError("institutional decreases must be negative")
        if list(self.top_increases) != sorted(
            self.top_increases, key=lambda row: row.shares_change, reverse=True
        ):
            raise CompanyAnalysisContractError("institutional increases must be change-desc")
        if list(self.top_decreases) != sorted(
            self.top_decreases, key=lambda row: row.shares_change
        ):
            raise CompanyAnalysisContractError("institutional decreases must be change-asc")

    def to_dict(self) -> dict[str, Any]:
        return {
            "report_period": self.report_period, "published_through": self.published_through,
            "cusip": self.cusip, "source_revision": self.source_revision,
            "manager_count": self.manager_count, "reported_shares": self.reported_shares,
            "reported_value_usd": self.reported_value_usd,
            "top_managers": [row.to_dict() for row in self.top_managers],
            "quality_note": self.quality_note,
            "cadence": self.cadence,
            "previous_report_period": self.previous_report_period,
            "previous_published_through": self.previous_published_through,
            "previous_manager_count": self.previous_manager_count,
            "comparison_manager_count": self.comparison_manager_count,
            "comparison_coverage_pct": self.comparison_coverage_pct,
            "comparable_current_shares": self.comparable_current_shares,
            "comparable_previous_shares": self.comparable_previous_shares,
            "comparable_shares_change": self.comparable_shares_change,
            "comparable_shares_change_pct": self.comparable_shares_change_pct,
            "top_increases": [row.to_dict() for row in self.top_increases],
            "top_decreases": [row.to_dict() for row in self.top_decreases],
            "withheld_periods": list(self.withheld_periods),
        }

    @classmethod
    def from_dict(cls, raw: object) -> InstitutionalOwnershipSnapshot:
        if not isinstance(raw, dict):
            raise CompanyAnalysisContractError("institutional ownership must be an object")
        rows = raw.get("top_managers") or []
        increases = raw.get("top_increases") or []
        decreases = raw.get("top_decreases") or []
        if not all(isinstance(value, list) for value in (rows, increases, decreases)):
            raise CompanyAnalysisContractError("institutional manager rows must be arrays")
        return cls(
            report_period=cast('str', raw.get("report_period")),
            published_through=cast('str', raw.get("published_through")), cusip=cast('str', raw.get("cusip")),
            source_revision=cast('str', raw.get("source_revision")), manager_count=cast('int', raw.get("manager_count")),
            reported_shares=cast('float', raw.get("reported_shares")),
            reported_value_usd=raw.get("reported_value_usd"),
            top_managers=tuple(InstitutionalManagerHolding.from_dict(row) for row in rows),
            quality_note=raw.get("quality_note"),
            cadence=raw.get("cadence", "QUARTERLY"),
            previous_report_period=raw.get("previous_report_period"),
            previous_published_through=raw.get("previous_published_through"),
            previous_manager_count=raw.get("previous_manager_count"),
            comparison_manager_count=raw.get("comparison_manager_count"),
            comparison_coverage_pct=raw.get("comparison_coverage_pct"),
            comparable_current_shares=raw.get("comparable_current_shares"),
            comparable_previous_shares=raw.get("comparable_previous_shares"),
            comparable_shares_change=raw.get("comparable_shares_change"),
            comparable_shares_change_pct=raw.get("comparable_shares_change_pct"),
            top_increases=tuple(
                InstitutionalManagerChange.from_dict(row) for row in increases
            ),
            top_decreases=tuple(
                InstitutionalManagerChange.from_dict(row) for row in decreases
            ),
            withheld_periods=tuple(str(period) for period in raw.get("withheld_periods") or ()),
        )


@dataclass(frozen=True)
class UpcomingEarningsEvent:
    """Next known company earnings-calendar event as observed at the analysis PIT."""

    event_date: str
    observed_at: str
    source_revision: str
    hour: str | None = None
    eps_estimate: float | None = None
    revenue_estimate: float | None = None

    def __post_init__(self) -> None:
        _calendar_date(self.event_date, "earnings event_date")
        _iso(self.observed_at, "earnings observed_at")
        _text(self.source_revision, "earnings source_revision")
        if self.hour is not None and self.hour not in {"bmo", "amc", "dmh"}:
            raise CompanyAnalysisContractError("unknown earnings event hour")
        for name in ("eps_estimate", "revenue_estimate"):
            value = _finite(getattr(self, name), f"earnings {name}")
            if name == "revenue_estimate" and value is not None and value < 0:
                raise CompanyAnalysisContractError(
                    "earnings revenue_estimate must be non-negative"
                )

    def to_dict(self) -> dict[str, Any]:
        return {name: getattr(self, name) for name in self.__dataclass_fields__}

    @classmethod
    def from_dict(cls, raw: object) -> UpcomingEarningsEvent:
        if not isinstance(raw, dict):
            raise CompanyAnalysisContractError("upcoming earnings must be an object")
        return cls(**cast("dict[str, Any]", {name: raw.get(name) for name in cls.__dataclass_fields__}))


@dataclass(frozen=True)
class AnalysisReprocessingReceipt:
    """A retrospective research correction; never the decision observed at the old cutoff."""

    parent_analysis_id: str
    reprocessed_at: str
    policy_revision: str
    basis_revision: str
    benchmark_status: str = "NOT_REPROCESSED_NO_PIT_RECEIPT"
    interpretation: str = "RETROSPECTIVE_CORRECTION"
    schema_version: str = "analysis_reprocessing.v1"
    parent_document_sha256: str | None = None
    corrected_section: str | None = None

    def __post_init__(self) -> None:
        for name in ("parent_analysis_id", "policy_revision", "basis_revision"):
            _text(getattr(self, name), name)
        _iso(self.reprocessed_at, "reprocessed_at")
        if (self.schema_version not in {"analysis_reprocessing.v1", "analysis_reprocessing.v2"}
                or self.interpretation != "RETROSPECTIVE_CORRECTION"
                or self.benchmark_status != "NOT_REPROCESSED_NO_PIT_RECEIPT"):
            raise CompanyAnalysisContractError("unsupported analysis reprocessing receipt")
        if self.schema_version == "analysis_reprocessing.v1":
            if self.parent_document_sha256 is not None or self.corrected_section is not None:
                raise CompanyAnalysisContractError("v1 reprocessing cannot claim source restoration metadata")
        elif (self.policy_revision != "sec_dimension_context_restoration.v1"
                or self.corrected_section != "us_research"
                or not isinstance(self.parent_document_sha256, str)
                or re.fullmatch(r"[0-9a-f]{64}", self.parent_document_sha256) is None):
            raise CompanyAnalysisContractError("source restoration requires exact policy/section/parent SHA256")

    def to_dict(self) -> dict[str, str]:
        return {name: getattr(self, name) for name in self.__dataclass_fields__ if getattr(self, name) is not None}

    @classmethod
    def from_dict(cls, raw: object) -> AnalysisReprocessingReceipt:
        if not isinstance(raw, dict):
            raise CompanyAnalysisContractError("reprocessing must be an object")
        try:
            fields = {name: raw[name] for name in cls.__dataclass_fields__
                      if name not in {"parent_document_sha256", "corrected_section"}}
            fields.update({name: raw.get(name) for name in ("parent_document_sha256", "corrected_section")})
            return cls(**fields)
        except KeyError as exc:
            raise CompanyAnalysisContractError(f"reprocessing requires {exc.args[0]}") from exc


@dataclass(frozen=True)
class CompanyAnalysis:
    analysis_id: str
    revision: str
    pit_cutoff: str
    evidence: InstrumentEvidence
    identity: CompanyIdentity
    business_facts: tuple[AnalysisFact, ...] = field(default_factory=tuple)
    financial_periods: tuple[FinancialPeriod, ...] = field(default_factory=tuple)
    disclosures: tuple[DisclosureFact, ...] = field(default_factory=tuple)
    market_snapshot: MarketSnapshot | None = None
    supply_snapshot: SupplySnapshot | None = None
    short_interest: ShortInterestSnapshot | None = None
    news: tuple[NewsFact, ...] = field(default_factory=tuple)
    valuation: ValuationSnapshot | None = None
    technicals: TechnicalSnapshot | None = None
    # 리포트 심화 3축(additive · 전부 optional 이라 구 저장본도 그대로 파싱된다).
    consensus: ConsensusSnapshot | None = None
    investor_flow: InvestorFlowSeries | None = None
    short_flow: ShortFlowSeries | None = None
    # 파생 비교 지표(전고 낙폭·우선주 괴리·시총) — 역시 additive optional.
    derived_metrics: DerivedMetrics | None = None
    # 헤지펀드급 심화 3축(2026-08-02 · 전부 additive optional): 회계품질 F-Score(파생) ·
    # 지배구조/자본거래 이벤트(DART) · 신용잔고 시계열(KIS).
    piotroski: PiotroskiSnapshot | None = None
    governance: GovernanceEvents | None = None
    credit_balance: CreditBalanceSeries | None = None
    institutional_ownership: InstitutionalOwnershipSnapshot | None = None
    upcoming_earnings: UpcomingEarningsEvent | None = None
    us_research: UsResearchSnapshot | None = None
    missing_capabilities: tuple[str, ...] = field(default_factory=tuple)
    reprocessing: AnalysisReprocessingReceipt | None = None
    schema_version: str = COMPANY_ANALYSIS_SCHEMA_VERSION
    # 뉴스 활동(정민님 2026-10-18 저녁 ② · additive optional): 제목 어조별 수(호재·악재·중립) — 국장·미장
    # 같은 규칙. 국장 기사 글은 저장 문서에 두지 않는다(네이버 약관 K1).
    news_activity: NewsActivity | None = None

    def __post_init__(self) -> None:
        _text(self.analysis_id, "analysis_id")
        _text(self.revision, "revision")
        _iso(self.pit_cutoff, "pit_cutoff")
        if not isinstance(self.evidence, InstrumentEvidence):
            raise CompanyAnalysisContractError("evidence must be InstrumentEvidence")
        if not isinstance(self.identity, CompanyIdentity):
            raise CompanyAnalysisContractError("identity must be CompanyIdentity")
        if self.identity.symbol != self.evidence.symbol or self.identity.market != self.evidence.market:
            raise CompanyAnalysisContractError("identity must match instrument evidence")
        if self.pit_cutoff != self.evidence.pit_cutoff:
            raise CompanyAnalysisContractError("pit_cutoff must match instrument evidence")
        if self.schema_version != COMPANY_ANALYSIS_SCHEMA_VERSION:
            raise CompanyAnalysisContractError("unsupported company analysis schema")
        if self.reprocessing is not None:
            receipt = self.reprocessing
            if not isinstance(receipt, AnalysisReprocessingReceipt):
                raise CompanyAnalysisContractError("reprocessing must be AnalysisReprocessingReceipt")
            if (receipt.parent_analysis_id == self.analysis_id
                    or datetime.fromisoformat(receipt.reprocessed_at.replace("Z", "+00:00"))
                    < datetime.fromisoformat(self.pit_cutoff.replace("Z", "+00:00"))):
                raise CompanyAnalysisContractError("reprocessing must preserve a distinct prior analysis and clock")
            if receipt.schema_version == "analysis_reprocessing.v2":
                if self.us_research is None or receipt.basis_revision != self.us_research.source_revision:
                    raise CompanyAnalysisContractError("source restoration basis differs from US research")
            elif (self.market_snapshot is None or self.market_snapshot.daily_basis is None
                    or receipt.basis_revision != self.market_snapshot.daily_basis.revision):
                raise CompanyAnalysisContractError("reprocessing basis differs from market basis")
        periods = [item.period for item in self.financial_periods]
        if len(periods) != len(set(periods)):
            raise CompanyAnalysisContractError("financial periods must be unique")
        if any(not isinstance(value, str) or not value.strip() for value in self.missing_capabilities):
            raise CompanyAnalysisContractError("missing_capabilities must contain non-empty strings")
        if len(set(self.missing_capabilities)) != len(self.missing_capabilities):
            raise CompanyAnalysisContractError("missing_capabilities must be unique")
        usable_revisions: dict[str, set[str]] = {}
        for item in self.evidence.sections:
            if item.revision is None or item.health.value not in {"LIVE", "STALE"}:
                continue
            section = item.section or item.source
            usable_revisions.setdefault(section, set()).update(
                (item.revision, *item.member_revisions)
            )

        def _require_revision(revision: str, sections: tuple[str, ...], payload: str) -> None:
            allowed = set().union(*(usable_revisions.get(section, set()) for section in sections))
            if revision not in allowed:
                raise CompanyAnalysisContractError(
                    f"{payload} revision is not pinned by usable evidence"
                )

        for fact in self.business_facts:
            _require_revision(fact.source_revision, ("business",), "business fact")
        for period in self.financial_periods:
            _require_revision(period.source_revision, ("fundamentals",), "financial period")
        for disclosure in self.disclosures:
            _require_revision(disclosure.source_revision, ("disclosures",), "disclosure")
        if self.market_snapshot is not None:
            _require_revision(
                self.market_snapshot.bar_revision,
                ("price_supply", "price_bars"),
                "market snapshot",
            )
            if self.market_snapshot.intraday_bar_revision is not None:
                _require_revision(
                    self.market_snapshot.intraday_bar_revision,
                    ("price_supply", "price_bars"),
                    "market snapshot intraday bars",
                )
            for _interval, revision in self.market_snapshot.intraday_bar_revisions:
                _require_revision(
                    revision,
                    ("price_supply", "price_bars"),
                    "market snapshot intraday bars",
                )
        if self.supply_snapshot is not None:
            _require_revision(
                self.supply_snapshot.source_revision,
                ("ownership",),
                "supply snapshot",
            )
        if self.short_interest is not None:
            _require_revision(
                self.short_interest.source_revision,
                ("short",),
                "short interest",
            )
        if self.valuation is not None:
            if self.valuation.input_receipt is not None:
                valuation_input = self.valuation.input_receipt.value()
                if (valuation_input["market"] != self.identity.market
                        or valuation_input["instrument_id"] != self.identity.symbol):
                    raise CompanyAnalysisContractError("valuation input receipt belongs to another instrument")
            else:
                # 파생값도 입력 provenance 로 잠근다 — pin 안 된 가격/재무에서 나온 PER 은 거부.
                # 영수증 있는 1단 밸류에이션의 provenance 는 영수증이다(ValuationSnapshot 설명).
                _require_revision(
                    self.valuation.price_revision, ("price_supply", "price_bars"), "valuation price"
                )
                _require_revision(
                    self.valuation.fundamentals_revision, ("fundamentals",),
                    "valuation fundamentals",
                )
        if self.technicals is not None:
            # 파생 지표도 입력 provenance 로 잠근다 — pin 안 된 가격 bar 에서 나온 ATR/RSI 는 거부.
            _require_revision(
                self.technicals.bar_revision, ("price_supply", "price_bars"), "technicals price"
            )
            if self.technicals.daily_basis is not None and (
                self.market_snapshot is None or self.market_snapshot.daily_basis != self.technicals.daily_basis
            ):
                raise CompanyAnalysisContractError("technical completed basis requires matching market receipt")
        if self.market_snapshot is not None and self.market_snapshot.daily_basis is not None:
            basis = self.market_snapshot.daily_basis
            if basis.market != self.identity.market or datetime.fromisoformat(basis.cutoff) > datetime.fromisoformat(self.pit_cutoff):
                raise CompanyAnalysisContractError("daily analysis basis market/cutoff mismatch")
            for pin in (basis.source_bar_revision, basis.calendar_revision, basis.revision):
                _require_revision(pin, ("price_supply", "price_bars"), "daily analysis basis")
            if self.technicals is not None and self.technicals.daily_basis != basis:
                raise CompanyAnalysisContractError("market and technical daily analysis bases differ")
        if self.market_snapshot is not None and self.market_snapshot.candidate_source is not None:
            source = self.market_snapshot.candidate_source
            for pin in (source.input_revision, source.candidate_id, source.scan_run_id):
                _require_revision(pin, ("price_supply", "price_bars"), "candidate analysis source")
        if self.consensus is not None:
            _require_revision(self.consensus.source_revision, ("consensus",), "consensus")
        if self.investor_flow is not None:
            _require_revision(
                self.investor_flow.source_revision, ("investor_flow",), "investor flow"
            )
        if self.short_flow is not None:
            _require_revision(self.short_flow.source_revision, ("short_flow",), "short flow")
        if self.piotroski is not None:
            # 파생값이라 자기 evidence 를 만들지 않는다 — 계산에 쓴 재무 revision 으로 잠근다.
            _require_revision(
                self.piotroski.fundamentals_revision, ("fundamentals",), "piotroski"
            )
            if self.piotroski.prior_fundamentals_revision is not None:
                _require_revision(self.piotroski.prior_fundamentals_revision, ("fundamentals",), "piotroski prior")
                pair = []
                for label, pin in ((self.piotroski.current_period, self.piotroski.fundamentals_revision),
                                   (self.piotroski.prior_period, self.piotroski.prior_fundamentals_revision)):
                    matches = [p for p in self.financial_periods if p.period == label and p.source_revision == pin and p.period_type == "ANNUAL"]
                    if len(matches) != 1:
                        raise CompanyAnalysisContractError("piotroski original annual pair is not preserved")
                    pair.append(matches[0])
                count = sum(p.flow_receipt is not None for p in pair)
                expected_basis = ("REPORTED_ACCOUNT_DURATIONS" if count == 2 else "PARTIAL_ACCOUNT_DURATIONS" if count == 1 else "LEGACY_UNVERIFIED_ACCOUNT_PERIODS")
                if self.piotroski.period_basis != expected_basis:
                    raise CompanyAnalysisContractError("piotroski basis differs from original annual pair")
        if self.governance is not None:
            _require_revision(self.governance.source_revision, ("governance",), "governance")
        if self.credit_balance is not None:
            _require_revision(
                self.credit_balance.source_revision, ("credit_balance",), "credit balance"
            )
        if self.institutional_ownership is not None:
            _require_revision(
                self.institutional_ownership.source_revision,
                ("institutional_ownership",), "institutional ownership",
            )
        if self.upcoming_earnings is not None:
            _require_revision(
                self.upcoming_earnings.source_revision,
                ("earnings_event",),
                "upcoming earnings",
            )
        if self.us_research is not None:
            if self.identity.market != "US":
                raise CompanyAnalysisContractError("us_research is valid only for US instruments")
            _require_revision(
                self.us_research.source_revision,
                ("us_research",),
                "US research snapshot",
            )
            for component in self.us_research.components:
                if component.health in {"LIVE", "STALE"} and component.revision is not None:
                    _require_revision(
                        component.revision,
                        ("us_research",),
                        f"US research component {component.key}",
                    )
        if self.derived_metrics is not None:
            basis = self.market_snapshot.daily_basis if self.market_snapshot is not None else None
            if basis is not None:
                expected = basis.completed_bar_revision or basis.source_bar_revision
                drawdown = self.derived_metrics.drawdown
                if (self.derived_metrics.bar_revision != expected
                        or (drawdown is not None and (
                            basis.status == "NOT_READY" or drawdown.lookback_bars != basis.included_count
                            or drawdown.window_end_date != basis.completed_through
                        ))):
                    raise CompanyAnalysisContractError("derived metrics differ from completed daily basis")
            _require_revision(
                self.derived_metrics.source_revision, ("derived_metrics",), "derived metrics"
            )
            # 파생값의 입력 봉도 잠근다 — pin 안 된 봉에서 나온 전고 낙폭은 거부.
            _require_revision(
                self.derived_metrics.bar_revision,
                ("price_supply", "price_bars"),
                "derived metrics bars",
            )
        for news_item in self.news:
            _require_revision(news_item.source_revision, ("news",), "news fact")
        if self.news_activity is not None:
            if not isinstance(self.news_activity, NewsActivity):
                raise CompanyAnalysisContractError("news_activity must be NewsActivity")
            _require_revision(self.news_activity.source_revision, ("news",), "news activity")

    def to_dict(self) -> dict[str, Any]:
        return {
            "schema_version": self.schema_version,
            "analysis_id": self.analysis_id,
            "revision": self.revision,
            "pit_cutoff": self.pit_cutoff,
            "evidence": self.evidence.to_dict(),
            "identity": self.identity.to_dict(),
            "business_facts": [item.to_dict() for item in self.business_facts],
            "financial_periods": [item.to_dict() for item in self.financial_periods],
            "disclosures": [item.to_dict() for item in self.disclosures],
            "market_snapshot": self.market_snapshot.to_dict() if self.market_snapshot else None,
            "supply_snapshot": self.supply_snapshot.to_dict() if self.supply_snapshot else None,
            "short_interest": self.short_interest.to_dict() if self.short_interest else None,
            "news": [item.to_dict() for item in self.news],
            **({"news_activity": self.news_activity.to_dict()} if self.news_activity is not None else {}),
            "valuation": self.valuation.to_dict() if self.valuation else None,
            "technicals": self.technicals.to_dict() if self.technicals else None,
            "consensus": self.consensus.to_dict() if self.consensus else None,
            "investor_flow": self.investor_flow.to_dict() if self.investor_flow else None,
            "short_flow": self.short_flow.to_dict() if self.short_flow else None,
            "derived_metrics": (
                self.derived_metrics.to_dict() if self.derived_metrics else None
            ),
            "piotroski": self.piotroski.to_dict() if self.piotroski else None,
            "governance": self.governance.to_dict() if self.governance else None,
            "credit_balance": (
                self.credit_balance.to_dict() if self.credit_balance else None
            ),
            "institutional_ownership": (
                self.institutional_ownership.to_dict() if self.institutional_ownership else None
            ),
            "upcoming_earnings": (
                self.upcoming_earnings.to_dict() if self.upcoming_earnings else None
            ),
            "us_research": self.us_research.to_dict() if self.us_research else None,
            "missing_capabilities": list(self.missing_capabilities),
            **({"reprocessing": self.reprocessing.to_dict()} if self.reprocessing is not None else {}),
        }


def parse_company_analysis(raw: object) -> CompanyAnalysis:
    if not isinstance(raw, dict):
        raise CompanyAnalysisContractError("company analysis must be an object")
    try:
        evidence = parse_instrument_evidence(raw.get("evidence"))
    except EvidenceContractError as exc:
        raise CompanyAnalysisContractError(str(exc)) from exc
    market_raw = raw.get("market_snapshot")
    supply_raw = raw.get("supply_snapshot")
    short_raw = raw.get("short_interest")
    valuation_raw = raw.get("valuation")
    technicals_raw = raw.get("technicals")
    # 심화 3축은 구 저장본에 아예 키가 없다 — ``raw.get`` → None → 필드 기본값(하위호환).
    consensus_raw = raw.get("consensus")
    investor_flow_raw = raw.get("investor_flow")
    short_flow_raw = raw.get("short_flow")
    derived_metrics_raw = raw.get("derived_metrics")
    piotroski_raw = raw.get("piotroski")
    governance_raw = raw.get("governance")
    credit_balance_raw = raw.get("credit_balance")
    institutional_ownership_raw = raw.get("institutional_ownership")
    upcoming_earnings_raw = raw.get("upcoming_earnings")
    us_research_raw = raw.get("us_research")
    try:
        us_research = UsResearchSnapshot.from_dict(us_research_raw) if us_research_raw is not None else None
    except ValueError as exc:
        raise CompanyAnalysisContractError(f"US research source evidence is invalid: {exc}") from exc
    return CompanyAnalysis(
        schema_version=cast('str', raw.get("schema_version")),
        analysis_id=cast('str', raw.get("analysis_id")),
        revision=cast('str', raw.get("revision")),
        pit_cutoff=cast('str', raw.get("pit_cutoff")),
        evidence=evidence,
        reprocessing=(AnalysisReprocessingReceipt.from_dict(raw["reprocessing"])
                      if raw.get("reprocessing") is not None else None),
        identity=CompanyIdentity.from_dict(raw.get("identity")),
        business_facts=tuple(AnalysisFact.from_dict(item) for item in _array(raw, "business_facts")),
        financial_periods=tuple(
            FinancialPeriod.from_dict(item) for item in _array(raw, "financial_periods")
        ),
        disclosures=tuple(DisclosureFact.from_dict(item) for item in _array(raw, "disclosures")),
        market_snapshot=MarketSnapshot.from_dict(market_raw) if market_raw is not None else None,
        supply_snapshot=SupplySnapshot.from_dict(supply_raw) if supply_raw is not None else None,
        short_interest=(
            ShortInterestSnapshot.from_dict(short_raw) if short_raw is not None else None
        ),
        news=tuple(NewsFact.from_dict(item) for item in _array(raw, "news")),
        news_activity=(
            NewsActivity.from_dict(raw["news_activity"]) if raw.get("news_activity") is not None else None
        ),
        valuation=ValuationSnapshot.from_dict(valuation_raw) if valuation_raw is not None else None,
        technicals=TechnicalSnapshot.from_dict(technicals_raw) if technicals_raw is not None else None,
        consensus=ConsensusSnapshot.from_dict(consensus_raw) if consensus_raw is not None else None,
        investor_flow=(
            InvestorFlowSeries.from_dict(investor_flow_raw)
            if investor_flow_raw is not None
            else None
        ),
        short_flow=ShortFlowSeries.from_dict(short_flow_raw) if short_flow_raw is not None else None,
        derived_metrics=(
            DerivedMetrics.from_dict(derived_metrics_raw)
            if derived_metrics_raw is not None
            else None
        ),
        piotroski=(
            PiotroskiSnapshot.from_dict(piotroski_raw) if piotroski_raw is not None else None
        ),
        governance=(
            GovernanceEvents.from_dict(governance_raw) if governance_raw is not None else None
        ),
        credit_balance=(
            CreditBalanceSeries.from_dict(credit_balance_raw)
            if credit_balance_raw is not None
            else None
        ),
        institutional_ownership=(
            InstitutionalOwnershipSnapshot.from_dict(institutional_ownership_raw)
            if institutional_ownership_raw is not None else None
        ),
        upcoming_earnings=(
            UpcomingEarningsEvent.from_dict(upcoming_earnings_raw)
            if upcoming_earnings_raw is not None else None
        ),
        us_research=us_research,
        missing_capabilities=tuple(_array(raw, "missing_capabilities")),
    )
