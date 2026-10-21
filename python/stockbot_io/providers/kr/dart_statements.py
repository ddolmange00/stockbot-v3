"""DART 전체 재무제표(``fnlttSinglAcntAll``) → HIDDEN_GEM ① 입력(TTM · 대차 · 분기 EPS).

한 회사 = 최신 정기보고서 하나 + (그것이 분기·반기면) 직전 사업연도 사업보고서 하나. 보고서마다
연결(``CFS``)을 먼저, 자료가 없으면(``013``) 별도(``OFS``)를 부른다 — 두 보고서의 기준이 다르면 섞지 않고
``MISSING``.

금액 열의 뜻(DART 개발가이드 ``fnlttSinglAcntAll`` 응답 — **라이브 프로브로 확인할 가정**):

* 손익(``IS``·``CIS``): ``thstrm_amount`` = 당기(분기·반기 보고서는 **3개월**), ``thstrm_add_amount`` = 당기
  누적, ``frmtrm_q_amount`` = 전년 같은 3개월, ``frmtrm_add_amount`` = 전년 같은 누적. 1분기는 누적 = 3개월
  (누적 칸이 비면 3개월 칸).
* 현금흐름(``CF``): 분기·반기도 누적만 — ``thstrm_amount`` = 당기 누적. 전년 값의 칸은 **보고서 종류마다 다르다**
  (2026-10-21 캐시 실측: 반기 보고서 2,750건 중 2,719건이 ``frmtrm_q_amount`` 만 채우고 ``frmtrm_q_nm`` = "제 N 기
  반기", 3분기도 같음): 분기·반기 = ``frmtrm_q_amount``(전년 같은 누적), 사업보고서 = ``frmtrm_amount``(전기 연간).
* 재무상태(``BS``): ``thstrm_amount`` = 기말, ``frmtrm_amount`` = 전기 말(사업보고서면 1년 전).

TTM = 사업보고서면 그 연간 값, 분기·반기면 ``직전 연간 + 당기 누적 - 전년 누적``. 분기 EPS = 분기·반기
보고서의 3개월 ``기본주당이익``과 전년 같은 3개월(사업보고서만 있으면 분기 EPS 는 없다 — 4분기 EPS 를
연간에서 빼서 만들지 않는다: 주식 수가 달라 가법적이지 않다).

계정은 **표준 계정 id** 로만 찾는다(``-표준계정코드 미사용-`` 회사 고유 계정은 읽지 않는다 → 그 값은
``null``). 이자부 부채는 찾은 표준 차입금·사채 id 합 = 하한(하나도 없으면 0 = 여전히 올바른 하한).

2026-10-21 정의(정민님 위임 결정, ``rust/stock-strategy/src/accumulate.rs`` 모듈 문서 · ``STRATEGY.md`` §3-2):

* 순차입금 = 차입금·사채 + **리스부채**(K-IFRS 1116, 유동 + 비유동 — 비유동 id 가 없으면 ``LeaseLiabilities``
  를 비유동으로) − 현금 − 단기금융상품. 리스부채 표준 id 가 하나도 없으면 0.
* ROE = **지배주주** 순이익(TTM) / 평균 지배주주지분(기말 + 1년 전 같은 시점). 연결은
  ``…AttributableToOwnersOfParent`` id, 별도(OFS)는 비지배지분이 없어 전체 = 지배. 1년 전 = 사업보고서면 그
  ``frmtrm``(전기 말 = 1년 전), 분기·반기면 **전년 같은 정기보고서**의 기말(호출자가 넘긴다 — 기준이 다르면 섞지
  않고 ``null``).
"""

from __future__ import annotations

import re
from collections.abc import Callable
from dataclasses import dataclass
from datetime import date
from decimal import Decimal, InvalidOperation
from typing import Any

from ...acc_inputs import exact_eps, missing, present
from ..base import ProviderError
from .dart_client import DartClient
from .dart_index import REPRT_ANNUAL, REPRT_Q1

ACCOUNTS: dict[str, tuple[str, ...]] = {
    "operating_income": ("dart_OperatingIncomeLoss",),
    "net_income": ("ifrs-full_ProfitLoss",),
    "net_income_owners": ("ifrs-full_ProfitLossAttributableToOwnersOfParent",),
    "operating_cash_flow": ("ifrs-full_CashFlowsFromUsedInOperatingActivities",),
    "equity": ("ifrs-full_Equity",),
    "equity_owners": ("ifrs-full_EquityAttributableToOwnersOfParent",),
    "liabilities": ("ifrs-full_Liabilities",),
    "cash": ("ifrs-full_CashAndCashEquivalents",),
    "short_term_investments": (
        "dart_ShortTermDepositsNotClassifiedAsCashEquivalents",
        "ifrs-full_ShorttermDepositsNotClassifiedAsCashEquivalents",
        "ifrs-full_CurrentInvestments",
    ),
    "eps": ("ifrs-full_BasicEarningsLossPerShare",),
}
#: 표준 차입금·사채 계정(합 = 이자부 부채의 하한).
DEBT_ACCOUNTS = (
    "ifrs-full_ShorttermBorrowings",
    "ifrs-full_ShortTermBorrowings",
    "dart_ShortTermBorrowings",
    "ifrs-full_CurrentPortionOfLongtermBorrowings",
    "ifrs-full_LongtermBorrowings",
    "dart_LongTermBorrowingsGross",
    "ifrs-full_BondsIssued",
    "dart_BondsIssued",
    "ifrs-full_CurrentPortionOfBondsIssued",
    "dart_CurrentPortionOfBonds",
)
#: 표준 리스부채 계정(K-IFRS 1116): 유동 · 비유동 · 비유동이 없을 때 비유동 자리로 쓰는 합계 id.
LEASE_CURRENT = "ifrs-full_CurrentLeaseLiabilities"
LEASE_NONCURRENT = "ifrs-full_NoncurrentLeaseLiabilities"
LEASE_TOTAL = "ifrs-full_LeaseLiabilities"
_FLOW_STATEMENTS = ("IS", "CIS")


def _amount(text: Any) -> int | None:
    if not isinstance(text, str):
        return None
    raw = text.strip().replace(",", "")
    if raw in {"", "-"}:
        return None
    if re.fullmatch(r"[+-]?[0-9]+", raw):
        return int(raw)
    return None


def _decimal(text: Any) -> Decimal | None:
    if not isinstance(text, str):
        return None
    raw = text.strip().replace(",", "")
    if raw in {"", "-"}:
        return None
    try:
        value = Decimal(raw)
    except InvalidOperation:
        return None
    return value if value.is_finite() else None


@dataclass(frozen=True)
class Report:
    """한 정기보고서의 한 기준(연결·별도) 전체 재무제표."""

    rcept_no: str
    reprt_code: str
    year: int
    basis: str
    rows: tuple[dict[str, Any], ...]

    def find(self, accounts: tuple[str, ...], statements: tuple[str, ...]) -> dict[str, Any] | None:
        for statement in statements:
            for account in accounts:
                for row in self.rows:
                    if row.get("sj_div") == statement and row.get("account_id") == account:
                        return row
        return None

    def flow(self, metric: str, column: str) -> int | None:
        row = self.find(ACCOUNTS[metric], _FLOW_STATEMENTS)
        return None if row is None else _amount(row.get(column))

    def ytd(self, metric: str, *, prior: bool) -> int | None:
        """손익 누적(1분기는 누적 칸이 비면 3개월 칸)."""
        add = "frmtrm_add_amount" if prior else "thstrm_add_amount"
        quarter = "frmtrm_q_amount" if prior else "thstrm_amount"
        value = self.flow(metric, add)
        if value is None and self.reprt_code == REPRT_Q1:
            value = self.flow(metric, quarter)
        return value

    def cash_flow(self, *, prior: bool) -> int | None:
        """영업현금흐름 누적. ``prior`` = 전년 값 — 분기·반기는 ``frmtrm_q_amount``(전년 같은 누적), 사업보고서는
        ``frmtrm_amount``(전기 연간)(module doc)."""
        row = self.find(ACCOUNTS["operating_cash_flow"], ("CF",))
        if row is None:
            return None
        if not prior:
            return _amount(row.get("thstrm_amount"))
        return _amount(
            row.get("frmtrm_amount" if self.reprt_code == REPRT_ANNUAL else "frmtrm_q_amount")
        )

    def balance(self, metric: str, *, prior: bool = False) -> int | None:
        row = self.find(ACCOUNTS[metric], ("BS",))
        return (
            None if row is None else _amount(row.get("frmtrm_amount" if prior else "thstrm_amount"))
        )

    def debt_floor(self) -> int:
        total = 0
        for account in DEBT_ACCOUNTS:
            row = self.find((account,), ("BS",))
            value = None if row is None else _amount(row.get("thstrm_amount"))
            if value is not None and value > 0:
                total += value
        return total

    def lease(self) -> int:
        """리스부채 = 유동 + 비유동(비유동 id 가 없으면 ``LeaseLiabilities``), 표준 id 가 없으면 0."""

        def one(account: str) -> int | None:
            row = self.find((account,), ("BS",))
            value = None if row is None else _amount(row.get("thstrm_amount"))
            return value if value is not None and value > 0 else None

        current, noncurrent = one(LEASE_CURRENT), one(LEASE_NONCURRENT)
        if noncurrent is None:
            noncurrent = one(LEASE_TOTAL)
        return (current or 0) + (noncurrent or 0)

    def owners(self, metric: str, total: str) -> str:
        """지배주주 계정 이름 — 별도(OFS)는 비지배지분이 없어 전체 계정이 곧 지배."""
        return total if self.basis == "OFS" else metric

    def eps(self, *, prior: bool) -> Decimal | None:
        row = self.find(ACCOUNTS["eps"], _FLOW_STATEMENTS)
        if row is None:
            return None
        return _decimal(row.get("frmtrm_q_amount" if prior else "thstrm_amount"))


def fetch_report(
    client: DartClient,
    corp_code: str,
    rcept_no: str,
    year: int,
    reprt_code: str,
    cache_get: Callable[[str], dict[str, Any] | None],
    cache_put: Callable[[str, dict[str, Any]], None],
) -> Report | None:
    """연결 먼저, 없으면 별도. 둘 다 없으면 None. 캐시 = 접수번호(보고서는 바뀌지 않는다)."""
    cached = cache_get(rcept_no)
    if cached is not None:
        rows = cached.get("rows")
        basis = cached.get("basis")
        if isinstance(rows, list) and basis in {"CFS", "OFS"}:
            return Report(rcept_no, reprt_code, year, basis, tuple(rows))
    for basis in ("CFS", "OFS"):
        body, _, _ = client.get(
            "fnlttSinglAcntAll.json",
            {
                "corp_code": corp_code,
                "bsns_year": str(year),
                "reprt_code": reprt_code,
                "fs_div": basis,
            },
        )
        # The API answers the latest filing of (company, year, report) — a correction included;
        # the index's newest receipt of that report is what the caller asked for.
        rows = list(body.get("list", []))
        if rows:
            cache_put(rcept_no, {"basis": basis, "rows": rows})
            return Report(rcept_no, reprt_code, year, basis, tuple(rows))
    return None


def financials_input(
    latest: Report | None,
    annual: Report | None,
    *,
    period_end: date,
    available_date: str,
    filings: list[str],
    year_ago: Report | None = None,
) -> dict[str, Any]:
    """① 입력(``acc_inputs.v1`` ``financials``). ``year_ago`` = 분기·반기 ``latest`` 의 전년 같은 정기보고서(1년 전
    자본, module doc) — 없거나 기준이 다르면 1년 전 자본은 ``null``."""
    if latest is None:
        return missing("정기보고서 재무제표를 받지 못함(연결·별도 모두 자료 없음)")
    interim = latest.reprt_code != REPRT_ANNUAL
    if interim and annual is None:
        return missing("직전 사업연도 사업보고서가 없어 TTM 을 만들 수 없음")
    if interim and annual is not None and annual.basis != latest.basis:
        return missing(
            f"연결·별도 기준이 다름(사업 {annual.basis} · 최신 {latest.basis}) — 섞지 않음"
        )

    def ttm_flow(metric: str) -> int | None:
        if not interim:
            return latest.flow(metric, "thstrm_amount")
        assert annual is not None
        fy = annual.flow(metric, "thstrm_amount")
        now, then = latest.ytd(metric, prior=False), latest.ytd(metric, prior=True)
        if fy is None or now is None or then is None:
            return None
        return fy + now - then

    def ttm_cash() -> int | None:
        if not interim:
            return latest.cash_flow(prior=False)
        assert annual is not None
        fy = annual.cash_flow(prior=False)
        now, then = latest.cash_flow(prior=False), latest.cash_flow(prior=True)
        if fy is None or now is None or then is None:
            return None
        return fy + now - then

    def year_ago_balance(metric: str) -> int | None:
        if not interim:
            return latest.balance(metric, prior=True)
        if year_ago is None or year_ago.basis != latest.basis:
            return None
        return year_ago.balance(metric)

    equity_owners = latest.owners("equity_owners", "equity")
    currency = {row.get("currency") for row in latest.rows if row.get("currency")}
    if currency - {"KRW"}:
        return missing(f"통화가 KRW 가 아님({sorted(currency)})")
    return present(
        "HEALTHY",
        source_id=f"dart_openapi:fnlttSinglAcntAll:{latest.basis}",
        basis=latest.basis,
        currency="KRW",
        period_end=period_end.isoformat(),
        available_date=available_date,
        filings=filings,
        operating_income_ttm=ttm_flow("operating_income"),
        operating_cash_flow_ttm=ttm_cash(),
        net_income_ttm=ttm_flow("net_income"),
        net_income_owners_ttm=ttm_flow(latest.owners("net_income_owners", "net_income")),
        equity=latest.balance("equity"),
        equity_year_ago=year_ago_balance("equity"),
        equity_owners=latest.balance(equity_owners),
        equity_owners_year_ago=year_ago_balance(equity_owners),
        total_liabilities=latest.balance("liabilities"),
        cash=latest.balance("cash"),
        short_term_investments=latest.balance("short_term_investments"),
        interest_bearing_debt=latest.debt_floor(),
        lease_liabilities=latest.lease(),
        eps_quarter=exact_eps(latest.eps(prior=False)) if interim else None,
        eps_quarter_year_ago=exact_eps(latest.eps(prior=True)) if interim else None,
    )


def period_end_of(year: int, month: int) -> date:
    """결산 기준 월의 말일."""
    first_next = date(year + (month // 12), month % 12 + 1, 1)
    return date.fromordinal(first_next.toordinal() - 1)


def report_or_error(fetch: Callable[[], Report | None]) -> tuple[Report | None, str | None]:
    """원천 실패를 이 회사의 사유로(다른 회사는 계속)."""
    try:
        return fetch(), None
    except ProviderError as exc:
        return None, str(exc)


__all__ = [
    "ACCOUNTS",
    "DEBT_ACCOUNTS",
    "LEASE_CURRENT",
    "LEASE_NONCURRENT",
    "LEASE_TOTAL",
    "Report",
    "fetch_report",
    "financials_input",
    "period_end_of",
    "report_or_error",
]
