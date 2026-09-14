"""SC-3 — 1층 스크린 상위의 **정본 재무 수집기**(공식 OpenDART · 캐시 우선 · 콜 예산 유한).

## 무엇을 만드나

한 종목의 :class:`DeepFinancials` — TTM 손익·현금흐름, 최신 총자산·**지배주주지분**, 연간 자산성장,
그리고 그 숫자가 **어느 공시의 어느 계정**에서 나왔는지. 1층(KIS 마스터 누적 손익 ×4 연환산)의
근사를 걷어내는 것이 목적이라, 근사로 대체하는 폴백은 두지 않는다(없으면 사유와 함께 ``None``).

## TTM 산식 (2026-08-04 실측 확정 — 캐시 48건 전수 대조)

DART ``fnlttSinglAcntAll`` 분기·반기보고서의 기간 basis 는 재무제표 구분마다 다르다. 실측 결과
(00125080·00126380 등 12개 법인 × 4개 분기 전수, ``data/observe/dart_analysis_cache``):

============  =======================================  ==========================================
구분           당기                                      전년 동기
============  =======================================  ==========================================
``IS``/``CIS``  ``thstrm_amount`` = **당분기 3개월**       ``frmtrm_q_amount`` = 전년 동분기 3개월
               ``thstrm_add_amount`` = **연초 누적**       ``frmtrm_add_amount`` = **전년 동기 누적**
``CF``          ``thstrm_amount`` = **연초 누적**           ``frmtrm_q_amount`` = 전년 동기 누적
               (``thstrm_add_amount`` 는 전 건 ``null``)
``BS``          ``thstrm_amount`` = 분기말 잔액             ``frmtrm_amount`` = 직전 사업연도말 잔액
============  =======================================  ==========================================

그래서 TTM = **당기 누적 + 직전 사업연도 전체 - 전년 동기 누적** 이고, 필요한 콜은
**분기보고서 1건 + 사업보고서 1건**뿐이다(분기 4건을 각각 받을 필요가 없다). 최신 보고서가
사업보고서면 그 자체가 12개월이라 TTM = 그 값이다.

## 콜 예산

``get_json`` 을 카운팅 래퍼로 감싸 **실제 네트워크 호출만** 센다(캐시 히트는 0). 예산이 소진되면
:class:`DeepBudgetExhausted` 로 즉시 멈추고 호출자가 **부분 수집 + 사유**로 마감한다 — 중단이
아니라 다음 실행이 남은 종목부터 이어받는 지점이다.

## point-in-time

``as_of`` 보다 뒤에 접수된 공시(``rcept_no[:8] > as_of``)는 쓰지 않는다. 이 스크립트는 최신
거래일에 대해서만 도는 것이 정상이므로 실무상 걸리지 않지만, 소급 실행이 생기면 그때 미래 재무가
과거 순위에 섞이는 것을 막는 가드다(``DartPiotroskiProvider`` 와 같은 규약).
"""
from __future__ import annotations

from collections.abc import Callable, Mapping
from dataclasses import dataclass, field
from pathlib import Path

from stockbot.markets.kr.sources.dart_client import DartApiError
from stockbot.markets.kr.sources.dart_company_fundamentals import (
    DartFinancialReport,
    account_value,
    load_full_financial_report_cached,
)
from stockbot.shared.utils.logging import get_logger

log = get_logger(__name__)

# ── 표준 XBRL 계정(전부 1차 출처 실측 확인 — 커버리지는 모듈 docstring 참조) ──────────
ACCOUNT_REVENUE = "ifrs-full_Revenue"
ACCOUNT_COST_OF_SALES = "ifrs-full_CostOfSales"
ACCOUNT_GROSS_PROFIT = "ifrs-full_GrossProfit"
ACCOUNT_NET_INCOME = "ifrs-full_ProfitLoss"
ACCOUNT_NET_INCOME_CONTROLLING = "ifrs-full_ProfitLossAttributableToOwnersOfParent"
ACCOUNT_NET_INCOME_MINORITY = "ifrs-full_ProfitLossAttributableToNoncontrollingInterests"
ACCOUNT_ASSETS = "ifrs-full_Assets"
ACCOUNT_EQUITY = "ifrs-full_Equity"
ACCOUNT_EQUITY_CONTROLLING = "ifrs-full_EquityAttributableToOwnersOfParent"
ACCOUNT_MINORITY_INTERESTS = "ifrs-full_NoncontrollingInterests"
ACCOUNT_OPERATING_CASH_FLOW = "ifrs-full_CashFlowsFromUsedInOperatingActivities"

# 손익 계정은 IS 와 CIS 어느 쪽에도 실린다(실측: ProfitLossAttributableToOwnersOfParent 는
# CIS 156건·IS 44건). 순서대로 찾고 먼저 나오는 것을 쓴다 — 두 구분에 같은 값이 실리므로
# 어느 쪽을 잡아도 같고, 구분을 지정하지 않으면 CF 의 다른 기간 basis 가 섞인다.
_INCOME_DIVISIONS: tuple[str, ...] = ("IS", "CIS")
_ANNUAL_REPORT_CODE = "11011"
# 분기 보고서 코드 → 연초 누적 개월(사업연도 결산월과 무관하게 1분기=3개월 누적이다).
QUARTERLY_MONTHS: Mapping[str, int] = {"11013": 3, "11012": 6, "11014": 9}
REPORT_MONTHS: Mapping[str, int] = {**QUARTERLY_MONTHS, _ANNUAL_REPORT_CODE: 12}
# 누적 개월 → 보고서 코드(1층 힌트[KIS 마스터 fiscal_period_end/months]에서 후보를 세울 때 쓴다).
MONTHS_TO_REPORT: Mapping[int, str] = {3: "11013", 6: "11012", 9: "11014", 12: _ANNUAL_REPORT_CODE}

# 재무제표 범위 우선순위 — 연결이 원칙이고, 연결을 내지 않는 회사만 별도로 내려간다.
SCOPE_CONSOLIDATED = "CFS"
SCOPE_SEPARATE = "OFS"

# 한 종목이 쓸 수 있는 최대 보고서 조회 수(연결/별도 폴백 포함). 넘으면 그 종목을 포기한다 —
# 한 종목이 예산을 다 먹고 나머지 99종목을 굶기는 것을 막는 종목 단위 상한이다.
MAX_REPORT_FETCHES_PER_SYMBOL = 8


class DeepBudgetExhausted(RuntimeError):
    """DART 콜 예산 소진. 수집을 멈추고 **부분 수집 + 사유**로 마감하라는 신호."""


# ══════════════════════════════════════════════════════════════════════════════════════
# 1. 값 추출 (순수 — 이미 받아 둔 보고서에서 숫자만 꺼낸다)
# ══════════════════════════════════════════════════════════════════════════════════════


def income_value(report: DartFinancialReport, account_id: str, attribute: str) -> float | None:
    """손익 계정 1개 — IS → CIS 순으로 찾는다(CF 의 다른 기간 basis 와 섞이지 않게 구분 한정)."""
    for division in _INCOME_DIVISIONS:
        value = account_value(report, account_id, attribute, statement_division=division)
        if value is not None:
            return value
    return None


def balance_value(report: DartFinancialReport, account_id: str, attribute: str) -> float | None:
    """재무상태표 계정 1개(BS 한정)."""
    return account_value(report, account_id, attribute, statement_division="BS")


def cash_flow_value(report: DartFinancialReport, account_id: str, attribute: str) -> float | None:
    """현금흐름표 계정 1개(CF 한정)."""
    return account_value(report, account_id, attribute, statement_division="CF")


def gross_profit(report: DartFinancialReport, attribute: str) -> tuple[float | None, str]:
    """매출총이익 — 표준계정이 있으면 그것, 없으면 **매출 - 매출원가**. (값, 산출근거) 반환.

    폴백을 두는 이유: 매출총이익 행을 따로 내지 않는 issuer 가 있다(실측 캐시 228건 중
    ``GrossProfit`` 89% · ``CostOfSales`` 87%). 매출과 매출원가가 둘 다 있으면 정의상 같은 값이라
    근사가 아니다 — 어느 경로였는지는 provenance 에 남긴다.
    """
    direct = income_value(report, ACCOUNT_GROSS_PROFIT, attribute)
    if direct is not None:
        return direct, ACCOUNT_GROSS_PROFIT
    revenue = income_value(report, ACCOUNT_REVENUE, attribute)
    cost = income_value(report, ACCOUNT_COST_OF_SALES, attribute)
    if revenue is None or cost is None:
        return None, ""
    return revenue - cost, f"{ACCOUNT_REVENUE}-{ACCOUNT_COST_OF_SALES}"


def controlling_net_income(
    report: DartFinancialReport, attribute: str
) -> tuple[float | None, str]:
    """지배주주 귀속 순이익. 없으면 ``순이익 - 비지배지분 귀속``, 비지배 항목 자체가 없으면 순이익.

    비지배지분 계정이 **아예 없는** 회사는 종속기업이 없거나 소수주주가 없는 회사라 순이익 전체가
    지배주주 몫이다(실측: 별도재무제표·단일법인 issuer). 그 경우에도 어느 경로였는지 남긴다.
    """
    direct = income_value(report, ACCOUNT_NET_INCOME_CONTROLLING, attribute)
    if direct is not None:
        return direct, ACCOUNT_NET_INCOME_CONTROLLING
    total = income_value(report, ACCOUNT_NET_INCOME, attribute)
    if total is None:
        return None, ""
    minority = income_value(report, ACCOUNT_NET_INCOME_MINORITY, attribute)
    if minority is not None:
        return total - minority, f"{ACCOUNT_NET_INCOME}-{ACCOUNT_NET_INCOME_MINORITY}"
    return total, f"{ACCOUNT_NET_INCOME}:no_minority_line"


def controlling_equity(report: DartFinancialReport, attribute: str) -> tuple[float | None, str]:
    """지배주주지분(장부가). 없으면 ``자본총계 - 비지배지분``, 비지배 항목이 없으면 자본총계."""
    direct = balance_value(report, ACCOUNT_EQUITY_CONTROLLING, attribute)
    if direct is not None:
        return direct, ACCOUNT_EQUITY_CONTROLLING
    total = balance_value(report, ACCOUNT_EQUITY, attribute)
    if total is None:
        return None, ""
    minority = balance_value(report, ACCOUNT_MINORITY_INTERESTS, attribute)
    if minority is not None:
        return total - minority, f"{ACCOUNT_EQUITY}-{ACCOUNT_MINORITY_INTERESTS}"
    return total, f"{ACCOUNT_EQUITY}:no_minority_line"


# ══════════════════════════════════════════════════════════════════════════════════════
# 2. TTM 조립
# ══════════════════════════════════════════════════════════════════════════════════════


def _ttm(current_ytd: float | None, prior_fy: float | None, prior_ytd: float | None) -> float | None:
    """TTM = 당기 누적 + 직전 사업연도 - 전년 동기 누적. 셋 중 하나라도 없으면 None(추정 금지)."""
    if current_ytd is None or prior_fy is None or prior_ytd is None:
        return None
    return current_ytd + prior_fy - prior_ytd


@dataclass(frozen=True)
class DeepFinancials:
    """한 종목의 정본 재무 + 근거. 값이 없으면 ``None`` 이고 사유는 :attr:`blank_reasons` 에 남는다.

    금액은 전부 **원(KRW) 단위 그대로**다(DART 응답 원값 — ``unit`` 배수를 곱하지 않는다).
    ``ttm_*`` 는 12개월 환산치이고 ``total_assets``·``controlling_equity`` 는 **최신 보고서 시점의
    잔액**이라 시점이 다르다 — 그래서 provenance 가 어느 보고서였는지 함께 싣는다.
    """

    symbol: str
    corp_code: str
    ttm_revenue: float | None = None
    ttm_gross_profit: float | None = None
    ttm_net_income: float | None = None
    ttm_net_income_controlling: float | None = None
    ttm_operating_cash_flow: float | None = None
    total_assets: float | None = None
    annual_total_assets: float | None = None
    prior_total_assets: float | None = None
    controlling_equity: float | None = None
    total_equity: float | None = None
    statement_scope: str = ""
    currency: str = ""
    latest_receipt_no: str = ""
    latest_report_code: str = ""
    latest_period_label: str = ""
    latest_months_accumulated: int | None = None
    annual_receipt_no: str = ""
    annual_fiscal_year: int | None = None
    ttm_method: str = ""
    account_ids: Mapping[str, str] = field(default_factory=dict)
    blank_reasons: tuple[str, ...] = ()

    @property
    def asset_growth(self) -> float | None:
        """**연간** 총자산 성장률 = 사업보고서의 당기말 ÷ 전기말 - 1. 분모가 0 이하면 None.

        분자·분모를 둘 다 사업보고서(같은 공시의 당기/전기 컬럼)에서 뽑는 이유: 최신 분기말
        잔액을 전기말과 비교하면 회사마다 경과 기간이 달라(1분기 vs 3분기) 성장률의 단위가 섞인다.
        Cooper-Gulen-Schill 의 자산성장 factor 도 **연간** 기준이다.
        """
        if self.annual_total_assets is None or self.prior_total_assets is None:
            return None
        if self.prior_total_assets <= 0:
            return None
        return self.annual_total_assets / self.prior_total_assets - 1.0

    @property
    def controlling_interest_ratio(self) -> float | None:
        """지배주주 귀속 순이익 / 총 순이익. 총 순이익이 0 이하면 None(부호가 뒤집혀 무의미)."""
        if self.ttm_net_income is None or self.ttm_net_income_controlling is None:
            return None
        if self.ttm_net_income <= 0:
            return None
        return self.ttm_net_income_controlling / self.ttm_net_income

    @property
    def receipt_date(self) -> str:
        """최신 보고서 접수일(YYYYMMDD) — 신선도 판정의 1차 사실."""
        head = self.latest_receipt_no[:8]
        return head if len(head) == 8 and head.isdigit() else ""


# ══════════════════════════════════════════════════════════════════════════════════════
# 3. 수집기
# ══════════════════════════════════════════════════════════════════════════════════════


@dataclass(frozen=True)
class ReportRequest:
    """조회할 보고서 1건의 신원(사업연도 × 보고서 코드)."""

    business_year: int
    report_code: str


def quarterly_candidates(
    *,
    as_of_yyyymmdd: str,
    hint_fiscal_year: int | None = None,
    hint_months: int | None = None,
) -> tuple[ReportRequest, ...]:
    """최신 분기·반기보고서 후보를 **최신 → 과거** 순으로. 최대 3건(불필요한 miss 콜 억제).

    1층 힌트(KIS 마스터의 ``fiscal_period_end``/누적 개월)가 있으면 그 분기와 **그 다음 분기**부터
    본다 — 마스터 스냅샷 이후에 새 분기가 접수됐을 수 있기 때문이다. 힌트가 없으면 달력에서
    **이미 끝난 분기**(12월 결산 가정)를 최신순으로 세운다. 12월 결산이 아닌 회사는 이 후보가
    빗나가고 그 사실은 "보고서 없음" 사유로 남는다(빗나간 값을 쓰지는 않는다).
    """
    if hint_fiscal_year is not None and hint_months in MONTHS_TO_REPORT:
        cycle = [(hint_fiscal_year, hint_months)]
        year, months = hint_fiscal_year, int(hint_months)
        nxt = (year + 1, 3) if months == 12 else (year, months + 3)
        prev = (year - 1, 12) if months == 3 else (year, months - 3)
        ordered = [nxt, *cycle, prev]
    else:
        year = int(as_of_yyyymmdd[:4])
        month = int(as_of_yyyymmdd[4:6])
        ended = [(year, m) for m in (9, 6, 3) if month > m]
        ordered = [*ended, (year - 1, 9), (year - 1, 6)][:3]
    out: list[ReportRequest] = []
    for candidate_year, months in ordered:
        code = MONTHS_TO_REPORT.get(int(months))
        if code is None or code == _ANNUAL_REPORT_CODE:
            continue
        request = ReportRequest(business_year=int(candidate_year), report_code=code)
        if request not in out:
            out.append(request)
    return tuple(out[:3])


class DartDeepFinancialCollector:
    """상위 N 종목의 정본 재무를 캐시 우선으로 모은다(run 단위 인스턴스).

    ``get_json`` 은 호출자가 주입한다(라이브 = httpx 바인딩 · 테스트 = fixture). 실제 호출 수는
    이 클래스가 세고, ``call_cap`` 을 넘기려는 순간 :class:`DeepBudgetExhausted` 를 던진다.
    """

    def __init__(
        self,
        *,
        api_key: str,
        get_json: Callable[[str, dict[str, str]], dict],
        cache_dir: str | Path,
        as_of_yyyymmdd: str,
        call_cap: int,
    ) -> None:
        if not isinstance(api_key, str) or not api_key.strip():
            raise ValueError("api_key is required")
        if len(as_of_yyyymmdd) != 8 or not as_of_yyyymmdd.isdigit():
            raise ValueError("as_of_yyyymmdd must be YYYYMMDD")
        if isinstance(call_cap, bool) or not isinstance(call_cap, int) or call_cap < 0:
            raise ValueError("call_cap must be a non-negative integer")
        self._api_key = api_key
        self._get_json = get_json
        self._cache_dir = Path(cache_dir)
        self._as_of = as_of_yyyymmdd
        self._call_cap = call_cap
        self._calls = 0

    @property
    def calls_used(self) -> int:
        return self._calls

    @property
    def call_cap(self) -> int:
        return self._call_cap

    @property
    def budget_left(self) -> int:
        return max(0, self._call_cap - self._calls)

    def _counted_get_json(self, url: str, params: dict[str, str]) -> dict:
        if self._calls >= self._call_cap:
            raise DeepBudgetExhausted(
                f"DART 콜 예산 {self._call_cap} 소진 — 남은 종목은 다음 실행이 이어받는다"
            )
        self._calls += 1
        return self._get_json(url, params)

    def _load(self, corp_code: str, request: ReportRequest, scope: str) -> DartFinancialReport | None:
        """보고서 1건 판독(캐시 우선). 접수일이 as-of 이후면 **없는 것으로 취급**(point-in-time)."""
        cache_path = (
            self._cache_dir
            / f"financial_{corp_code}_{request.business_year}_{request.report_code}_{scope}.json"
        )
        report = load_full_financial_report_cached(
            self._counted_get_json,
            self._api_key,
            corp_code,
            request.business_year,
            request.report_code,
            scope,
            cache_path,
        )
        if report is None:
            return None
        receipt_date = report.receipt_no[:8]
        if len(receipt_date) != 8 or not receipt_date.isdigit() or receipt_date > self._as_of:
            return None
        return report

    def collect(
        self,
        symbol: str,
        corp_code: str,
        *,
        hint_fiscal_year: int | None = None,
        hint_months: int | None = None,
    ) -> DeepFinancials:
        """한 종목의 정본 재무. 실패는 예외가 아니라 **사유가 달린 빈 값**으로 돌아온다.

        :class:`DeepBudgetExhausted` 만 그대로 올린다 — 그건 이 종목의 문제가 아니라 실행 전체를
        마감해야 한다는 신호이기 때문이다.
        """
        reasons: list[str] = []
        fetches = 0
        latest: DartFinancialReport | None = None
        scope_used = ""
        for scope in (SCOPE_CONSOLIDATED, SCOPE_SEPARATE):
            for request in quarterly_candidates(
                as_of_yyyymmdd=self._as_of,
                hint_fiscal_year=hint_fiscal_year,
                hint_months=hint_months,
            ):
                if fetches >= MAX_REPORT_FETCHES_PER_SYMBOL:
                    reasons.append("report_fetch_cap_reached")
                    break
                fetches += 1
                try:
                    report = self._load(corp_code, request, scope)
                except (DartApiError, OSError, ValueError, TypeError) as exc:
                    reasons.append(f"quarterly_fetch_failed:{type(exc).__name__}")
                    report = None
                if report is not None:
                    latest, scope_used = report, scope
                    break
            if latest is not None:
                break

        annual_year = (
            latest.business_year - 1 if latest is not None else int(self._as_of[:4]) - 1
        )
        annual: DartFinancialReport | None = None
        annual_scopes = (scope_used,) if scope_used else (SCOPE_CONSOLIDATED, SCOPE_SEPARATE)
        for scope in annual_scopes:
            for year in (annual_year, annual_year - 1):
                if fetches >= MAX_REPORT_FETCHES_PER_SYMBOL:
                    reasons.append("report_fetch_cap_reached")
                    break
                fetches += 1
                try:
                    report = self._load(
                        corp_code, ReportRequest(year, _ANNUAL_REPORT_CODE), scope
                    )
                except (DartApiError, OSError, ValueError, TypeError) as exc:
                    reasons.append(f"annual_fetch_failed:{type(exc).__name__}")
                    report = None
                if report is not None:
                    annual = report
                    if not scope_used:
                        scope_used = scope
                    break
            if annual is not None:
                break

        if latest is None and annual is None:
            reasons.append("no_dart_report_available")
            return DeepFinancials(
                symbol=symbol, corp_code=corp_code,
                blank_reasons=tuple(dict.fromkeys(reasons)),
            )
        return self._assemble(
            symbol=symbol,
            corp_code=corp_code,
            latest=latest,
            annual=annual,
            scope=scope_used,
            reasons=reasons,
        )

    def _assemble(
        self,
        *,
        symbol: str,
        corp_code: str,
        latest: DartFinancialReport | None,
        annual: DartFinancialReport | None,
        scope: str,
        reasons: list[str],
    ) -> DeepFinancials:
        """받아 둔 보고서 → :class:`DeepFinancials` (순수 조립 — 네트워크 없음)."""
        accounts: dict[str, str] = {}
        balance_source = latest if latest is not None else annual
        assert balance_source is not None  # 호출자가 둘 다 None 인 경우를 먼저 걸렀다

        assets = balance_value(balance_source, ACCOUNT_ASSETS, "current_amount")
        if assets is None:
            reasons.append("total_assets_missing")
        else:
            accounts["total_assets"] = ACCOUNT_ASSETS
        equity_total = balance_value(balance_source, ACCOUNT_EQUITY, "current_amount")
        equity_controlling, equity_source = controlling_equity(balance_source, "current_amount")
        if equity_controlling is None:
            reasons.append("controlling_equity_missing")
        else:
            accounts["controlling_equity"] = equity_source
            if equity_source != ACCOUNT_EQUITY_CONTROLLING:
                reasons.append(f"controlling_equity_derived:{equity_source}")

        prior_assets = (
            account_value(annual, ACCOUNT_ASSETS, "prior_amount", statement_division="BS")
            if annual is not None
            else None
        )
        annual_assets = (
            account_value(annual, ACCOUNT_ASSETS, "current_amount", statement_division="BS")
            if annual is not None
            else None
        )
        if annual is None:
            reasons.append("annual_report_unavailable")
        elif prior_assets is None or annual_assets is None:
            reasons.append("asset_growth_inputs_missing")

        if latest is None or latest.report_code == _ANNUAL_REPORT_CODE:
            source = annual if latest is None else latest
            assert source is not None
            revenue = income_value(source, ACCOUNT_REVENUE, "current_amount")
            gross, gross_source = gross_profit(source, "current_amount")
            net = income_value(source, ACCOUNT_NET_INCOME, "current_amount")
            net_controlling, net_source = controlling_net_income(source, "current_amount")
            cfo = cash_flow_value(source, ACCOUNT_OPERATING_CASH_FLOW, "current_amount")
            method = f"ANNUAL FY{source.business_year} (12M 실적 그대로)"
            months = 12
            report_code = source.report_code
            receipt_no = source.receipt_no
            period_label = _period_label(source, ACCOUNT_ASSETS, "BS")
        else:
            months = REPORT_MONTHS.get(latest.report_code, 0)
            if annual is None or annual.business_year != latest.business_year - 1:
                # 직전 사업연도 확정치가 없으면 TTM 을 만들 수 없다 — 누적치를 12개월로 늘리는
                # 외삽이 바로 1층의 결함이므로 여기서 되풀이하지 않는다.
                reasons.append("ttm_prior_annual_missing")
                revenue = gross = net = net_controlling = cfo = None
                gross_source = net_source = ""
                method = ""
            else:
                revenue = _ttm(
                    income_value(latest, ACCOUNT_REVENUE, "current_accumulated_amount"),
                    income_value(annual, ACCOUNT_REVENUE, "current_amount"),
                    income_value(latest, ACCOUNT_REVENUE, "prior_accumulated_amount"),
                )
                current_gross, gross_source = gross_profit(latest, "current_accumulated_amount")
                annual_gross, annual_gross_source = gross_profit(annual, "current_amount")
                prior_gross, _prior_gross_source = gross_profit(
                    latest, "prior_accumulated_amount"
                )
                gross = _ttm(current_gross, annual_gross, prior_gross)
                if gross is not None and annual_gross_source and gross_source != annual_gross_source:
                    # 분기와 연간이 서로 다른 경로(직접 계정 vs 매출-매출원가)로 나왔다는 사실은
                    # 숨기지 않는다. 두 값의 정의는 같지만 issuer 표기가 다른 것이므로 근거를 남긴다.
                    gross_source = f"{gross_source}|{annual_gross_source}"
                net = _ttm(
                    income_value(latest, ACCOUNT_NET_INCOME, "current_accumulated_amount"),
                    income_value(annual, ACCOUNT_NET_INCOME, "current_amount"),
                    income_value(latest, ACCOUNT_NET_INCOME, "prior_accumulated_amount"),
                )
                current_controlling, net_source = controlling_net_income(
                    latest, "current_accumulated_amount"
                )
                annual_controlling, _annual_net_source = controlling_net_income(
                    annual, "current_amount"
                )
                prior_controlling, _prior_net_source = controlling_net_income(
                    latest, "prior_accumulated_amount"
                )
                net_controlling = _ttm(
                    current_controlling, annual_controlling, prior_controlling
                )
                cfo = _ttm(
                    cash_flow_value(latest, ACCOUNT_OPERATING_CASH_FLOW, "current_amount"),
                    cash_flow_value(annual, ACCOUNT_OPERATING_CASH_FLOW, "current_amount"),
                    cash_flow_value(latest, ACCOUNT_OPERATING_CASH_FLOW, "prior_quarter_amount"),
                )
                method = (
                    f"YTD({latest.business_year} {latest.report_code}, {months}M)"
                    f" + FY{annual.business_year} - prior YTD({months}M)"
                )
            report_code = latest.report_code
            receipt_no = latest.receipt_no
            period_label = _period_label(latest, ACCOUNT_ASSETS, "BS")

        for value, name, source_id in (
            (revenue, "ttm_revenue", ACCOUNT_REVENUE),
            (gross, "ttm_gross_profit", gross_source),
            (net, "ttm_net_income", ACCOUNT_NET_INCOME),
            (net_controlling, "ttm_net_income_controlling", net_source),
            (cfo, "ttm_operating_cash_flow", ACCOUNT_OPERATING_CASH_FLOW),
        ):
            if value is None:
                reasons.append(f"{name}_missing")
            elif source_id:
                accounts[name] = source_id

        return DeepFinancials(
            symbol=symbol,
            corp_code=corp_code,
            ttm_revenue=revenue,
            ttm_gross_profit=gross,
            ttm_net_income=net,
            ttm_net_income_controlling=net_controlling,
            ttm_operating_cash_flow=cfo,
            total_assets=assets,
            annual_total_assets=annual_assets,
            prior_total_assets=prior_assets,
            controlling_equity=equity_controlling,
            total_equity=equity_total,
            statement_scope=scope,
            currency=balance_source.currency,
            latest_receipt_no=receipt_no,
            latest_report_code=report_code,
            latest_period_label=period_label,
            latest_months_accumulated=months or None,
            annual_receipt_no=annual.receipt_no if annual is not None else "",
            annual_fiscal_year=annual.business_year if annual is not None else None,
            ttm_method=method,
            account_ids=accounts,
            blank_reasons=tuple(dict.fromkeys(reasons)),
        )


def _period_label(report: DartFinancialReport, account_id: str, division: str) -> str:
    """DART 원문 기간 표기(예: ``제 57 기 3분기말``). 없으면 빈 문자열(날짜를 지어내지 않는다)."""
    for account in report.accounts:
        if (
            account.account_id == account_id
            and account.statement_division == division
            and account.current_name
        ):
            return account.current_name
    return ""


__all__ = [
    "ACCOUNT_ASSETS",
    "ACCOUNT_COST_OF_SALES",
    "ACCOUNT_EQUITY",
    "ACCOUNT_EQUITY_CONTROLLING",
    "ACCOUNT_GROSS_PROFIT",
    "ACCOUNT_MINORITY_INTERESTS",
    "ACCOUNT_NET_INCOME",
    "ACCOUNT_NET_INCOME_CONTROLLING",
    "ACCOUNT_NET_INCOME_MINORITY",
    "ACCOUNT_OPERATING_CASH_FLOW",
    "ACCOUNT_REVENUE",
    "MAX_REPORT_FETCHES_PER_SYMBOL",
    "MONTHS_TO_REPORT",
    "QUARTERLY_MONTHS",
    "REPORT_MONTHS",
    "SCOPE_CONSOLIDATED",
    "SCOPE_SEPARATE",
    "DartDeepFinancialCollector",
    "DeepBudgetExhausted",
    "DeepFinancials",
    "ReportRequest",
    "balance_value",
    "cash_flow_value",
    "controlling_equity",
    "controlling_net_income",
    "gross_profit",
    "income_value",
    "quarterly_candidates",
]
