"""SEC XBRL ``companyfacts`` → HIDDEN_GEM ① 입력(US-GAAP · TTM · 대차 · 분기 EPS).

``https://data.sec.gov/api/xbrl/companyfacts/CIK##########.json`` — 태그마다 단위별 사실 목록
``{start?, end, val, accn, fy, fp, form, filed, frame?}``. 쓰는 것은 ``filed`` 가 as-of 날짜 이하인 사실뿐이고
(발표 뒤 정정은 같은 기간의 더 늦은 ``filed`` 로 들어온다 — 같은 기간은 가장 늦게 제출된 값), 10-K·10-Q
(및 ``/A``)가 낸 사실만 쓴다.

* 기간 사실(손익·현금흐름): 최신 연간(10-K, 기간 350~380일) = FY. 그 뒤 10-Q 가 있으면 그 누적(FY 끝 다음
  날부터) = YTD 와 1년 전 같은 누적 = 전년 YTD → TTM = FY + YTD - 전년 YTD. 10-Q 가 없으면 TTM = FY.
* 시점 사실(대차): 최신 기간 끝의 값, 1년 전(±7일) 값은 ``equity_year_ago``.
* 분기 EPS: 최신 기간이 분기(10-Q)면 그 3개월(80~100일) ``EarningsPerShareBasic`` 과 1년 전 같은 3개월.
* 이자부 부채 하한 = 찾은 ``LongTermDebtNoncurrent``·``LongTermDebtCurrent``·``ShortTermBorrowings``·
  ``CommercialPaper`` 합(없으면 ``LongTermDebt``), 하나도 없으면 0.
* 2026-10-21 정의(정민님 위임 결정, ``rust/stock-strategy/src/accumulate.rs`` 모듈 문서 · ``STRATEGY.md`` §3-2 —
  국장과 같은 깊이): 리스부채(ASC 842) = 운용·금융 리스 각각 유동 + 비유동(둘 다 없으면 그 합계 태그), 없으면 0.
  지배주주 = US-GAAP ``NetIncomeLoss``·``StockholdersEquity`` 가 이미 모회사 귀속분이라 같은 값.
"""

from __future__ import annotations

from collections.abc import Mapping
from datetime import date, timedelta
from decimal import Decimal
from typing import Any

from ...acc_inputs import exact_eps, missing, present
from ..base import ProviderError
from .sec_client import SecClient

FACTS_URL = "https://data.sec.gov/api/xbrl/companyfacts/CIK{cik:010d}.json"
FORMS = {"10-K", "10-K/A", "10-Q", "10-Q/A"}
TAGS = {
    "operating_income": ("OperatingIncomeLoss",),
    "net_income": ("NetIncomeLoss",),
    "operating_cash_flow": (
        "NetCashProvidedByUsedInOperatingActivities",
        "NetCashProvidedByUsedInOperatingActivitiesContinuingOperations",
    ),
    "equity": ("StockholdersEquity",),
    "liabilities": ("Liabilities",),
    "cash": ("CashAndCashEquivalentsAtCarryingValue",),
    "short_term_investments": ("ShortTermInvestments", "MarketableSecuritiesCurrent"),
    "eps": ("EarningsPerShareBasic",),
}
#: (current, noncurrent, total) per lease kind (ASC 842).
LEASE_TAGS = (
    (
        "OperatingLeaseLiabilityCurrent",
        "OperatingLeaseLiabilityNoncurrent",
        "OperatingLeaseLiability",
    ),
    (
        "FinanceLeaseLiabilityCurrent",
        "FinanceLeaseLiabilityNoncurrent",
        "FinanceLeaseLiability",
    ),
)
DEBT_TAGS = (
    "LongTermDebtNoncurrent",
    "LongTermDebtCurrent",
    "ShortTermBorrowings",
    "CommercialPaper",
)


def _day(text: Any) -> date | None:
    try:
        return date.fromisoformat(str(text)[:10])
    except ValueError:
        return None


def _facts(
    body: Mapping[str, Any], tags: tuple[str, ...], unit: str, as_of: date
) -> list[dict[str, Any]]:
    """첫 태그의(있는 것 중) 사실, ``filed <= as_of``·10-K/10-Q 만."""
    gaap = (body.get("facts") or {}).get("us-gaap") or {}
    for tag in tags:
        entry = gaap.get(tag)
        units = entry.get("units") if isinstance(entry, Mapping) else None
        rows = units.get(unit) if isinstance(units, Mapping) else None
        if not isinstance(rows, list):
            continue
        kept = []
        for row in rows:
            if not isinstance(row, Mapping) or row.get("form") not in FORMS:
                continue
            filed, end = _day(row.get("filed")), _day(row.get("end"))
            if (
                filed is None
                or end is None
                or filed > as_of
                or not isinstance(row.get("val"), (int, float))
            ):
                continue
            kept.append(
                dict(row) | {"_filed": filed, "_end": end, "_start": _day(row.get("start"))}
            )
        if kept:
            return kept
    return []


def _latest_by_period(rows: list[dict[str, Any]]) -> dict[tuple[date | None, date], dict[str, Any]]:
    """같은 (start, end) = 가장 늦게 제출된 값."""
    out: dict[tuple[date | None, date], dict[str, Any]] = {}
    for row in rows:
        key = (row["_start"], row["_end"])
        if key not in out or row["_filed"] > out[key]["_filed"]:
            out[key] = row
    return out


def _duration(row: dict[str, Any]) -> int | None:
    if row["_start"] is None:
        return None
    return (row["_end"] - row["_start"]).days


def _int(value: Any) -> int | None:
    if isinstance(value, bool):
        return None
    if isinstance(value, int):
        return value
    if isinstance(value, float) and value.is_integer():
        return int(value)
    return None


def financials_input(body: Mapping[str, Any], as_of: date) -> dict[str, Any]:
    """① 입력(``acc_inputs.v1`` ``financials``) — US-GAAP 기준."""
    income = _latest_by_period(_facts(body, TAGS["operating_income"], "USD", as_of))
    annual = [
        row
        for row in income.values()
        if row.get("form", "").startswith("10-K") and (_duration(row) or 0) in range(350, 381)
    ]
    if not annual:
        return missing("as-of 이전 10-K 연간 영업이익 사실 없음")
    fy = max(annual, key=lambda row: row["_end"])
    fy_start, fy_end = fy["_start"], fy["_end"]
    ytd_rows = [
        row
        for row in income.values()
        if row["_start"] == fy_end + timedelta(days=1) and row["_end"] > fy_end
    ]
    latest_end = max((row["_end"] for row in ytd_rows), default=fy_end)
    interim = latest_end > fy_end

    def ttm(tags: tuple[str, ...]) -> int | None:
        periods = _latest_by_period(_facts(body, tags, "USD", as_of))
        fy_row = periods.get((fy_start, fy_end))
        if fy_row is None:
            return None
        fy_val = _int(fy_row["val"])
        if not interim:
            return fy_val
        now = periods.get((fy_end + timedelta(days=1), latest_end))
        prior_start = _year_back(fy_end + timedelta(days=1))
        then = periods.get((prior_start, _year_back(latest_end)))
        if fy_val is None or now is None or then is None:
            return None
        a, b = _int(now["val"]), _int(then["val"])
        return None if a is None or b is None else fy_val + a - b

    def instant(tags: tuple[str, ...], end: date) -> int | None:
        rows = [row for row in _facts(body, tags, "USD", as_of) if row["_start"] is None]
        close = [row for row in rows if abs((row["_end"] - end).days) <= 7]
        if not close:
            return None
        return _int(max(close, key=lambda row: (row["_filed"], row["_end"]))["val"])

    debt_parts = [instant((tag,), latest_end) for tag in DEBT_TAGS]
    if all(part is None for part in debt_parts):
        whole = instant(("LongTermDebt",), latest_end)
        debt_floor = whole if whole is not None and whole > 0 else 0
    else:
        debt_floor = sum(part for part in debt_parts if part is not None and part > 0)

    lease = 0
    for current_tag, noncurrent_tag, total_tag in LEASE_TAGS:
        current = instant((current_tag,), latest_end)
        noncurrent = instant((noncurrent_tag,), latest_end)
        if current is None and noncurrent is None:
            total = instant((total_tag,), latest_end)
            lease += total if total is not None and total > 0 else 0
        else:
            lease += sum(part for part in (current, noncurrent) if part is not None and part > 0)

    eps_now = eps_then = None
    if interim:
        eps_rows = _latest_by_period(_facts(body, TAGS["eps"], "USD/shares", as_of))
        quarter = [
            row
            for row in eps_rows.values()
            if row["_end"] == latest_end and (_duration(row) or 0) in range(80, 101)
        ]
        if quarter:
            q = quarter[0]
            eps_now = Decimal(str(q["val"]))
            prior = eps_rows.get((_year_back(q["_start"]), _year_back(latest_end)))
            if prior is None:
                prior = next(
                    (
                        row
                        for row in eps_rows.values()
                        if abs((row["_end"] - _year_back(latest_end)).days) <= 7
                        and (_duration(row) or 0) in range(80, 101)
                    ),
                    None,
                )
            eps_then = None if prior is None else Decimal(str(prior["val"]))
    filings = sorted({str(row.get("accn")) for row in [fy, *ytd_rows] if row.get("accn")})
    available = max(
        [fy["_filed"], *[row["_filed"] for row in ytd_rows if row["_end"] == latest_end]]
    )
    return present(
        "HEALTHY",
        source_id="sec_edgar:companyfacts:us-gaap",
        basis="US_GAAP",
        currency="USD",
        period_end=latest_end.isoformat(),
        available_date=available.isoformat(),
        filings=filings,
        operating_income_ttm=ttm(TAGS["operating_income"]),
        operating_cash_flow_ttm=ttm(TAGS["operating_cash_flow"]),
        net_income_ttm=ttm(TAGS["net_income"]),
        net_income_owners_ttm=ttm(TAGS["net_income"]),
        equity=instant(TAGS["equity"], latest_end),
        equity_year_ago=instant(TAGS["equity"], _year_back(latest_end)),
        equity_owners=instant(TAGS["equity"], latest_end),
        equity_owners_year_ago=instant(TAGS["equity"], _year_back(latest_end)),
        total_liabilities=instant(TAGS["liabilities"], latest_end),
        cash=instant(TAGS["cash"], latest_end),
        short_term_investments=instant(TAGS["short_term_investments"], latest_end),
        interest_bearing_debt=debt_floor,
        lease_liabilities=lease,
        eps_quarter=exact_eps(eps_now),
        eps_quarter_year_ago=exact_eps(eps_then),
    )


def _year_back(day: date) -> date:
    try:
        return day.replace(year=day.year - 1)
    except ValueError:  # 2월 29일
        return day.replace(year=day.year - 1, day=28)


def fetch_facts(client: SecClient, cik: int) -> tuple[Mapping[str, Any], str]:
    body, sha = client.get_json(FACTS_URL.format(cik=cik))
    if not isinstance(body, Mapping) or not isinstance(body.get("facts"), Mapping):
        raise ProviderError("SEC companyfacts: no facts object")
    return body, sha


__all__ = ["FACTS_URL", "fetch_facts", "financials_input"]
