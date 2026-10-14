"""Pure parsers for official OpenDART company and full-financial APIs.

Official endpoints:
- ``company.json``
- ``fnlttSinglAcntAll.json``

Status ``000`` is success and ``013`` is a genuine no-data result.  Every other status
is an API failure and remains distinct from an empty company or financial statement.
"""
from __future__ import annotations

import hashlib
import json
import math
from collections.abc import Callable
from dataclasses import dataclass, replace
from pathlib import Path

from stockbot.markets.kr.sources.dart_client import DartApiError
from stockbot.shared.analysis_lake import cached_json, store_cached_json
from stockbot.shared.contracts.company_analysis import (
    FINANCIAL_METRIC_FIELDS,
    PERIOD_BASIS_ANNUAL,
    PERIOD_BASIS_QUARTER_3M,
    PERIOD_BASIS_YTD,
    CashFlowDerivation,
    CashFlowInput,
    FinancialPeriod,
    StatementScope,
)

_STATUS_OK = "000"
_STATUS_NO_DATA = "013"
_CORP_CLASSES = frozenset({"Y", "K", "N", "E"})
_REPORT_CODES = frozenset({"11013", "11012", "11014", "11011"})
_STATEMENT_DIVISIONS = frozenset({"BS", "IS", "CIS", "CF", "SCE"})
_FS_SCOPE = {"CFS": StatementScope.CONSOLIDATED, "OFS": StatementScope.SEPARATE}
_COMPANY_URL = "https://opendart.fss.or.kr/api/company.json"
_FULL_FINANCIAL_URL = "https://opendart.fss.or.kr/api/fnlttSinglAcntAll.json"


def _required_text(value: object, name: str) -> str:
    if not isinstance(value, str) or not value.strip():
        raise DartApiError(f"DART {name} missing or invalid")
    return value.strip()


def _optional_text(value: object) -> str | None:
    if value is None:
        return None
    text = str(value).strip()
    return text or None


def _status(payload: object) -> dict:
    if not isinstance(payload, dict):
        raise DartApiError("DART payload is not an object")
    status = payload.get("status")
    if status not in {_STATUS_OK, _STATUS_NO_DATA}:
        raise DartApiError(f"DART status={status}: {payload.get('message')}")
    return payload


def _yyyymmdd(value: object, name: str) -> str | None:
    text = _optional_text(value)
    if text is None:
        return None
    if len(text) != 8 or not text.isdigit():
        raise DartApiError(f"DART {name} must be YYYYMMDD")
    return text


def _amount(value: object, name: str) -> float | None:
    text = _optional_text(value)
    if text is None or text in {"-", "—"}:
        return None
    negative = text.startswith("(") and text.endswith(")")
    normalized = text[1:-1] if negative else text
    try:
        number = float(normalized.replace(",", ""))
    except ValueError as exc:
        raise DartApiError(f"DART {name} is not numeric") from exc
    if not math.isfinite(number):
        raise DartApiError(f"DART {name} is not finite")
    return -number if negative else number


@dataclass(frozen=True)
class DartCompanyProfile:
    corp_name: str
    corp_name_eng: str | None
    stock_name: str
    stock_code: str
    ceo_name: str | None
    corp_class: str
    corporate_registration_no: str | None
    business_registration_no: str | None
    address: str | None
    homepage_url: str | None
    ir_url: str | None
    phone_no: str | None
    fax_no: str | None
    industry_code: str | None
    established_date: str | None
    fiscal_month: int | None


@dataclass(frozen=True)
class DartFinancialAccount:
    statement_division: str
    statement_name: str
    account_id: str
    account_name: str
    account_detail: str | None
    current_name: str | None
    current_amount: float | None
    current_accumulated_amount: float | None
    prior_name: str | None
    prior_amount: float | None
    prior_quarter_name: str | None
    prior_quarter_amount: float | None
    prior_accumulated_amount: float | None
    before_prior_name: str | None
    before_prior_amount: float | None
    order: int | None


@dataclass(frozen=True)
class DartFinancialReport:
    receipt_no: str
    report_code: str
    business_year: int
    corp_code: str
    statement_scope: StatementScope
    currency: str
    accounts: tuple[DartFinancialAccount, ...]


def parse_company_profile(payload: object) -> DartCompanyProfile | None:
    doc = _status(payload)
    if doc["status"] == _STATUS_NO_DATA:
        return None
    corp_class = _required_text(doc.get("corp_cls"), "corp_cls")
    if corp_class not in _CORP_CLASSES:
        raise DartApiError(f"DART unknown corp_cls={corp_class}")
    stock_code = _required_text(doc.get("stock_code"), "stock_code")
    if len(stock_code) != 6 or not stock_code.isdigit():
        raise DartApiError("DART stock_code must be six digits")
    month_text = _optional_text(doc.get("acc_mt"))
    fiscal_month = int(month_text) if month_text and month_text.isdigit() else None
    if fiscal_month is not None and not 1 <= fiscal_month <= 12:
        raise DartApiError("DART acc_mt must be month 01..12")
    return DartCompanyProfile(
        corp_name=_required_text(doc.get("corp_name"), "corp_name"),
        corp_name_eng=_optional_text(doc.get("corp_name_eng")),
        stock_name=_required_text(doc.get("stock_name"), "stock_name"),
        stock_code=stock_code,
        ceo_name=_optional_text(doc.get("ceo_nm")),
        corp_class=corp_class,
        corporate_registration_no=_optional_text(doc.get("jurir_no")),
        business_registration_no=_optional_text(doc.get("bizr_no")),
        address=_optional_text(doc.get("adres")),
        homepage_url=_optional_text(doc.get("hm_url")),
        ir_url=_optional_text(doc.get("ir_url")),
        phone_no=_optional_text(doc.get("phn_no")),
        fax_no=_optional_text(doc.get("fax_no")),
        industry_code=_optional_text(doc.get("induty_code")),
        established_date=_yyyymmdd(doc.get("est_dt"), "est_dt"),
        fiscal_month=fiscal_month,
    )


def _account(row: dict) -> DartFinancialAccount:
    division = _required_text(row.get("sj_div"), "sj_div")
    if division not in _STATEMENT_DIVISIONS:
        raise DartApiError(f"DART unknown sj_div={division}")
    order_text = _optional_text(row.get("ord"))
    try:
        order = int(order_text) if order_text is not None else None
    except ValueError as exc:
        raise DartApiError("DART ord is not an integer") from exc
    return DartFinancialAccount(
        statement_division=division,
        statement_name=_required_text(row.get("sj_nm"), "sj_nm"),
        account_id=_required_text(row.get("account_id"), "account_id"),
        account_name=_required_text(row.get("account_nm"), "account_nm"),
        account_detail=_optional_text(row.get("account_detail")),
        current_name=_optional_text(row.get("thstrm_nm")),
        current_amount=_amount(row.get("thstrm_amount"), "thstrm_amount"),
        current_accumulated_amount=_amount(row.get("thstrm_add_amount"), "thstrm_add_amount"),
        prior_name=_optional_text(row.get("frmtrm_nm")),
        prior_amount=_amount(row.get("frmtrm_amount"), "frmtrm_amount"),
        prior_quarter_name=_optional_text(row.get("frmtrm_q_nm")),
        prior_quarter_amount=_amount(row.get("frmtrm_q_amount"), "frmtrm_q_amount"),
        prior_accumulated_amount=_amount(row.get("frmtrm_add_amount"), "frmtrm_add_amount"),
        before_prior_name=_optional_text(row.get("bfefrmtrm_nm")),
        before_prior_amount=_amount(row.get("bfefrmtrm_amount"), "bfefrmtrm_amount"),
        order=order,
    )


def parse_full_financial_statements(
    payload: object,
    *,
    requested_fs_div: str,
) -> DartFinancialReport | None:
    doc = _status(payload)
    if requested_fs_div not in _FS_SCOPE:
        raise DartApiError("requested_fs_div must be CFS or OFS")
    if doc["status"] == _STATUS_NO_DATA:
        return None
    rows = doc.get("list")
    if not isinstance(rows, list) or not rows or not all(isinstance(row, dict) for row in rows):
        raise DartApiError("DART status=000 but financial list missing or invalid")

    identities = {
        (
            _required_text(row.get("rcept_no"), "rcept_no"),
            _required_text(row.get("reprt_code"), "reprt_code"),
            _required_text(row.get("bsns_year"), "bsns_year"),
            _required_text(row.get("corp_code"), "corp_code"),
            _required_text(row.get("currency"), "currency"),
        )
        for row in rows
    }
    if len(identities) != 1:
        raise DartApiError("DART financial rows contain mixed report identity")
    receipt_no, report_code, business_year_text, corp_code, currency = identities.pop()
    if report_code not in _REPORT_CODES:
        raise DartApiError(f"DART unknown reprt_code={report_code}")
    if len(business_year_text) != 4 or not business_year_text.isdigit():
        raise DartApiError("DART bsns_year must be four digits")
    return DartFinancialReport(
        receipt_no=receipt_no,
        report_code=report_code,
        business_year=int(business_year_text),
        corp_code=corp_code,
        statement_scope=_FS_SCOPE[requested_fs_div],
        currency=currency,
        accounts=tuple(_account(row) for row in rows),
    )


def load_company_profile_cached(
    get_json: Callable[[str, dict[str, str]], dict],
    api_key: str,
    corp_code: str,
    cache_path: str | Path,
    cache_date: str,
) -> DartCompanyProfile | None:
    """Read one daily company-profile cache or fetch and atomically replace it."""
    _required_text(api_key, "api_key")
    _required_text(corp_code, "corp_code")
    if len(cache_date) != 8 or not cache_date.isdigit():
        raise ValueError("cache_date must be YYYYMMDD")
    cached = cached_json(cache_path)
    if (
        isinstance(cached, dict)
        and cached.get("cache_date") == cache_date
        and cached.get("corp_code") == corp_code
        and isinstance(cached.get("payload"), dict)
    ):
        try:
            return parse_company_profile(cached["payload"])
        except DartApiError:
            pass
    payload = get_json(_COMPANY_URL, {"crtfc_key": api_key, "corp_code": corp_code})
    profile = parse_company_profile(payload)
    store_cached_json(cache_path, {
        "cache_date": cache_date,
        "corp_code": corp_code,
        "payload": payload,
    })
    return profile


def load_full_financial_report_cached(
    get_json: Callable[[str, dict[str, str]], dict],
    api_key: str,
    corp_code: str,
    business_year: int,
    report_code: str,
    fs_div: str,
    cache_path: str | Path,
) -> DartFinancialReport | None:
    """Read an immutable request-keyed financial cache or fetch it once."""
    _required_text(api_key, "api_key")
    _required_text(corp_code, "corp_code")
    if isinstance(business_year, bool) or not isinstance(business_year, int):
        raise ValueError("business_year must be an integer")
    if report_code not in _REPORT_CODES:
        raise ValueError("report_code is unsupported")
    if fs_div not in _FS_SCOPE:
        raise ValueError("fs_div must be CFS or OFS")
    request_key = {
        "corp_code": corp_code,
        "business_year": business_year,
        "report_code": report_code,
        "fs_div": fs_div,
    }
    def _verified(report: DartFinancialReport | None) -> DartFinancialReport | None:
        # DART 가 요청과 다른 reprt_code/bsns_year 의 리포트를 돌려주면(예: 해당 분기 미제출 시
        # 다른 보고서로 폴백) 그대로 신뢰하면 오분류된다 — 요청과 어긋나면 "그 리포트 없음"(None)으로
        # 처리한다. 분기 요청이 연간 리포트로 둔갑해 중복 period 를 만드는 것을 원천 차단.
        if report is not None and (
            report.report_code != report_code or report.business_year != business_year
        ):
            return None
        return report

    cached = cached_json(cache_path)
    if (
        isinstance(cached, dict)
        and cached.get("request") == request_key
        and isinstance(cached.get("payload"), dict)
    ):
        try:
            return _verified(parse_full_financial_statements(
                cached["payload"], requested_fs_div=fs_div
            ))
        except DartApiError:
            pass
    payload = get_json(_FULL_FINANCIAL_URL, {
        "crtfc_key": api_key,
        "corp_code": corp_code,
        "bsns_year": str(business_year),
        "reprt_code": report_code,
        "fs_div": fs_div,
    })
    report = _verified(parse_full_financial_statements(payload, requested_fs_div=fs_div))
    # no-data(013)·code mismatch(None)는 캐시하지 않는다 — 당해연도 분기는 아직 미제출일 뿐 곧 나온다.
    # 영구 캐시하면 이후 실제 제출된 분기가 stale no-data 로 영영 가려진다(신선도 정직성 §D).
    if report is not None:
        store_cached_json(cache_path, {"request": request_key, "payload": payload})
    return report


def account_value(
    report: DartFinancialReport,
    account_id: str | None,
    attribute: str,
    *,
    account_names: tuple[str, ...] = (),
    statement_division: str | None = None,
    name_sections: tuple[str, ...] = (),
) -> float | None:
    """표준 XBRL 계정코드로 한 값을 뽑고, **코드가 없는 계정만** 계정명으로 폴백한다.

    ``name_sections`` = 같은 이름의 행이 서로 다른 값으로 여럿일 때 고를 재무제표 구역(선호 순 — DART 의
    ``ord`` 순서와 구역 머리 행, :func:`_disambiguate_named`). 이름이 한 값뿐이면 쓰지 않는다(종전과 같음).

    ⚠️ 폴백이 필요한 이유(2026-08-02 실측 · 005930 2025 CFS): 단기차입금 행의 ``account_id`` 는
    ``"-표준계정코드 미사용-"`` 이다. 이 문자열은 **여러 계정이 공유**하므로(같은 보고서의 CF
    "단기금융상품의 순감소(증가)" 도 동일) 코드로 조회하면 서로 다른 계정이 섞인다. 그래서
    폴백은 ``account_nm`` **완전일치** + 재무제표 구분(BS/CF) 한정으로만 한다.

    ``statement_division`` 은 코드 조회에도 걸린다(2026-08-04 SC-3): 같은 표준코드가 여러
    재무제표에 실리기 때문이다 — 예를 들어 ``ifrs-full_ProfitLoss`` 는 IS·CIS·CF 에 모두 있고,
    분기보고서에서는 **구분마다 기간 basis 가 다르다**(IS 는 3개월/누적 컬럼이 나뉘고 CF 는
    ``thstrm_amount`` 자체가 누적). 구분을 지정하지 않으면 그 차이가 값 집합에 섞여 들어온다.
    지정하지 않으면(``None``) 종전대로 전 구분에서 찾는다.

    **중복 방지**: 코드 조회가 값을 찾으면 이름 조회는 하지 않는다 — 같은 계정을 두 번 세지 않는다.
    코드·이름 어느 쪽이든 서로 다른 값이 둘 이상이면 임의 선택 대신 실패한다(순서 의존 금지).
    """
    values = {
        getattr(account, attribute)
        for account in report.accounts
        if account_id is not None
        and account.account_id == account_id
        and account.account_detail in {None, "-"}
        and (
            statement_division is None
            or account.statement_division == statement_division
        )
        and getattr(account, attribute) is not None
    }
    if len(values) > 1:
        raise DartApiError(f"DART ambiguous standard account: {account_id}")
    value = next(iter(values), None)
    if value is not None:
        return value
    for name in account_names:
        rows = [
            account
            for account in report.accounts
            if account.account_name.strip() == name
            and account.account_detail in {None, "-"}
            and (
                statement_division is None
                or account.statement_division == statement_division
            )
            and getattr(account, attribute) is not None
        ]
        if len({getattr(account, attribute) for account in rows}) > 1:
            rows = _disambiguate_named(report, rows, attribute, name_sections)
        named = {getattr(account, attribute) for account in rows}
        if len(named) > 1:
            raise DartApiError(f"DART ambiguous account name: {name}")
        if named:
            return next(iter(named))
    return None


#: ``account_id`` of a DART row that carries no taxonomy concept (the filer's own line).
_NO_STANDARD_CODE = "-표준계정코드 미사용-"

#: Section header rows of ``fnlttSinglAcntAll``: the IFRS id of a section's total, listed (``ord``)
#: before that section's lines. A total that closes a block (assets · liabilities · equity and
#: liabilities) ends the current section. Measured 2026-10-04 on the 29 failing reports of the
#: analysis-universe cache (BS: ``ifrs-full_CurrentLiabilities`` ord 32 → lines 33…, ``ifrs-full_Liabilities``
#: ord 41, ``ifrs-full_NoncurrentLiabilities`` ord 42 → lines 43…; CF: ``…FinancingActivities`` ord 8 →
#: lines 9–19, ``…InvestingActivities`` ord 20 → lines 21…).
_SECTION_HEADERS: dict[str, str | None] = {
    "ifrs-full_CurrentAssets": "CURRENT_ASSETS",
    "ifrs-full_NoncurrentAssets": "NONCURRENT_ASSETS",
    "ifrs-full_Assets": None,
    "ifrs-full_CurrentLiabilities": "CURRENT_LIABILITIES",
    "ifrs-full_NoncurrentLiabilities": "NONCURRENT_LIABILITIES",
    "ifrs-full_Liabilities": None,
    "ifrs-full_EquityAndLiabilities": None,
    "ifrs-full_CashFlowsFromUsedInOperatingActivities": "OPERATING",
    "ifrs-full_CashFlowsFromUsedInInvestingActivities": "INVESTING",
    "ifrs-full_CashFlowsFromUsedInFinancingActivities": "FINANCING",
}


def _row_sections(
    report: DartFinancialReport, statement_division: str | None
) -> dict[int, str | None]:
    """``id(row)`` → the section it is listed under (``ord`` order), ``None`` when outside every
    known section or without an order."""
    rows = sorted(
        (
            account for account in report.accounts
            if account.order is not None
            and (statement_division is None or account.statement_division == statement_division)
        ),
        key=lambda account: (account.statement_division, account.order),
    )
    sections: dict[int, str | None] = {}
    current: dict[str, str | None] = {}
    for account in rows:
        if account.account_id in _SECTION_HEADERS:
            current[account.statement_division] = _SECTION_HEADERS[account.account_id]
            continue
        sections[id(account)] = current.get(account.statement_division)
    return sections


def _disambiguate_named(
    report: DartFinancialReport,
    rows: list[DartFinancialAccount],
    attribute: str,
    name_sections: tuple[str, ...],
) -> list[DartFinancialAccount]:
    """Several same-named lines with different values (the 29 reports that failed daily since
    2026-09-27): keep the one DART's own structure names, never pick by list position.

    1. Section (``name_sections``, preference order): the line listed under the field's IFRS
       section — ``사채`` under 비유동부채 (not the current portion under 유동부채), ``이자의 지급`` under
       operating, else financing activities (IAS 7.33; an investing-classified one is capitalised
       interest, as SEC ``InterestPaidNet`` excludes it), ``현금및현금성자산`` under 유동자산 (not a
       financial-business block listed before the asset sections).
    2. Still more than one value: the line without a taxonomy concept (``-표준계정코드 미사용-``) —
       a same-named line the filer tagged with another concept (``dart_LongTermOtherPayablesGross``
       labelled 장기차입금) is that other account.

    Lines it cannot separate stay together and the caller still refuses them (no arbitrary pick).
    """
    if name_sections:
        sections = _row_sections(report, rows[0].statement_division if rows else None)
        for wanted in name_sections:
            inside = [account for account in rows if sections.get(id(account)) == wanted]
            if inside:
                rows = inside
                break
    if len({getattr(account, attribute) for account in rows}) > 1:
        codeless = [account for account in rows if account.account_id == _NO_STANDARD_CODE]
        if codeless:
            rows = codeless
    return rows


def _ratio(numerator: float | None, denominator: float | None) -> float | None:
    if numerator is None or denominator is None or denominator == 0:
        return None
    return numerator / denominator * 100.0


def _report_yoy(report: DartFinancialReport, account_id: str) -> float | None:
    current = account_value(report, account_id, "current_amount")
    prior = account_value(report, account_id, "prior_amount")
    if current is None or prior is None or prior <= 0:
        return None
    return (current - prior) / prior * 100.0


def _amount_yoy(current: float | None, prior: float | None) -> float | None:
    if current is None or prior is None or prior <= 0:
        return None
    return (current - prior) / prior * 100.0


@dataclass(frozen=True)
class _BalanceAccount:
    """순차입금 축 계정 1개의 조회 규약(표준코드 우선 · 계정명 폴백 · 재무제표 구분 한정)."""

    account_id: str | None
    account_names: tuple[str, ...]
    statement_division: str
    #: 같은 이름 행이 서로 다른 값으로 여럿일 때 고를 구역(선호 순 — :func:`_disambiguate_named`).
    sections: tuple[str, ...] = ()


# 2026-08-02 실측(005930 2025 CFS 229행)으로 확정한 계정 매핑. 단기차입금만 표준코드가 없어
# ``-표준계정코드 미사용-`` 이므로 계정명 폴백을 쓴다(위 account_value docstring 참조).
# 구역 = 표준코드가 뜻하는 IFRS 구역(사채·장기차입금 = 비유동부채 — 표준코드가 NoncurrentPortion…).
_NET_DEBT_ACCOUNTS: dict[str, _BalanceAccount] = {
    "cash_and_equivalents": _BalanceAccount(
        "ifrs-full_CashAndCashEquivalents", ("현금및현금성자산",), "BS", ("CURRENT_ASSETS",)
    ),
    "short_term_financial_assets": _BalanceAccount(
        "ifrs-full_ShorttermDepositsNotClassifiedAsCashEquivalents",
        ("단기금융상품",),
        "BS",
        ("CURRENT_ASSETS",),
    ),
    "short_term_borrowings": _BalanceAccount(
        "ifrs-full_ShorttermBorrowings", ("단기차입금",), "BS", ("CURRENT_LIABILITIES",)
    ),
    "bonds_payable": _BalanceAccount(
        "ifrs-full_NoncurrentPortionOfNoncurrentBondsIssued", ("사채",), "BS",
        ("NONCURRENT_LIABILITIES",),
    ),
    "long_term_borrowings": _BalanceAccount(
        "ifrs-full_NoncurrentPortionOfNoncurrentLoansReceived", ("장기차입금",), "BS",
        ("NONCURRENT_LIABILITIES",),
    ),
    "interest_paid": _BalanceAccount(
        "ifrs-full_InterestPaidClassifiedAsOperatingActivities", ("이자의 지급", "이자지급"), "CF",
        ("OPERATING", "FINANCING"),
    ),
}
_DEBT_COMPONENTS = ("short_term_borrowings", "bonds_payable", "long_term_borrowings")
_CASH_COMPONENTS = ("cash_and_equivalents", "short_term_financial_assets")


def _net_debt(values: dict[str, float | None]) -> float | None:
    """순차입금 = 차입성 부채 합 - 현금성 자산 합.

    차입 라인이 **하나도 없으면 None** 이다 — 재무제표에 그 계정이 없는 것은 "무차입"일 수도
    "이 보고서에 그 이름으로 안 실림"일 수도 있어 0 으로 단정할 수 없다(원칙 D). 현금 라인이
    없어도 마찬가지로 None: 현금을 0 으로 두면 순차입금이 실제보다 크게 나와 레버리지를 과대
    표시한다. 존재하는 항목만 더하므로(예: 사채 없음 + 차입금 있음) 부분 구성은 허용한다.
    """
    debts = [values[name] for name in _DEBT_COMPONENTS if values.get(name) is not None]
    cash = [values[name] for name in _CASH_COMPONENTS if values.get(name) is not None]
    if not debts or not cash:
        return None
    return sum(debts) - sum(cash)


def _normalize_dart_period(
    report: DartFinancialReport,
    *,
    unit: int,
    fiscal_year: int,
    amount_attribute: str,
    preceding_attribute: str,
    source_revision: str,
    period_label: str | None = None,
    period_type: str = "ANNUAL",
    fiscal_quarter: int | None = None,
    income_yoy_attribute: str | None = None,
    income_basis: str = PERIOD_BASIS_ANNUAL,
    cash_flow_basis: str = PERIOD_BASIS_ANNUAL,
) -> FinancialPeriod:
    """Normalize one member of a single filing's current/prior bundle.

    Annual callers keep the defaults and get the unchanged ``{year}FY`` annual period.

    Quarterly callers pass ``period_type="QUARTERLY"``, the fiscal quarter, and the basis of
    each account group (실측: 손익 ``thstrm_amount`` = 당분기 3개월 · 현금흐름 ``thstrm_amount``
    = 연초 누적). ``income_yoy_attribute`` 는 손익 YoY 의 비교 대상 컬럼이다 — 분기보고서의
    손익 ``frmtrm_amount`` 는 **전 건 null** 이고 전년 동기 3개월은 ``frmtrm_q_amount``
    (``prior_quarter_amount``) 에 있다(005930 2026 1Q 실측: 79,140,503백만 = 2025 1Q 매출과 일치).
    그래서 이 인자 없이 분기 YoY 를 만들면 전부 None 이 된다. 재무상태표의 ``preceding_attribute``
    는 그대로 직전 사업연도말 잔액이라 평균자산(ROA) 계산에 계속 쓰인다.

    ⚠️ QUARTERLY 의 ``roa_pct`` 는 **3개월 순이익 / 평균자산**이다(연율화하지 않는다 — 없는
    연환산을 몰래 넣지 않는다). 연간과 나란히 볼 때는 :attr:`FinancialPeriod.income_basis` 를
    함께 읽어야 한다."""
    revenue_id = "ifrs-full_Revenue"
    operating_profit_id = "dart_OperatingIncomeLoss"
    net_income_id = "ifrs-full_ProfitLoss"
    assets_id = "ifrs-full_Assets"
    liabilities_id = "ifrs-full_Liabilities"
    equity_id = "ifrs-full_Equity"
    capital_stock_id = "ifrs-full_IssuedCapital"
    current_assets_id = "ifrs-full_CurrentAssets"
    current_liabilities_id = "ifrs-full_CurrentLiabilities"
    gross_profit_id = "ifrs-full_GrossProfit"
    cfo_id = "ifrs-full_CashFlowsFromUsedInOperatingActivities"
    # 설비투자 계정은 DART 가 투자활동 꼬리를 붙여 싣는다(2026-10-14 실측, 2025 사업보고서 336건:
    # ``…ClassifiedAsInvestingActivities`` 유형 294·무형 273, ``dart_…OtherThanGoodwill`` 무형 13,
    # 꼬리 없는 id 0). 꼬리 없는 id 만 읽어 KR FCF 가 전 행 비어 있었다 — 앞에서부터 처음 값이 있는 것.
    ppe_capex_ids = (
        "ifrs-full_PurchaseOfPropertyPlantAndEquipmentClassifiedAsInvestingActivities",
        "ifrs-full_PurchaseOfPropertyPlantAndEquipment",
    )
    intangible_capex_ids = (
        "ifrs-full_PurchaseOfIntangibleAssetsClassifiedAsInvestingActivities",
        "dart_PurchaseOfIntangibleAssetsOtherThanGoodwill",
        "ifrs-full_PurchaseOfIntangibleAssets",
    )
    eps_id = "ifrs-full_BasicEarningsLossPerShare"

    def value(account_id: str) -> float | None:
        return account_value(report, account_id, amount_attribute)

    def first_value(account_ids: tuple[str, ...]) -> float | None:
        for account_id in account_ids:
            found = value(account_id)
            if found is not None:
                return found
        return None

    def preceding(account_id: str) -> float | None:
        return account_value(report, account_id, preceding_attribute)

    def income_preceding(account_id: str) -> float | None:
        """손익 YoY 의 비교 대상. 분기 호출자만 별도 컬럼(전년 동기 3개월)을 지정한다."""
        return account_value(
            report, account_id, income_yoy_attribute or preceding_attribute
        )

    def balance_value(spec: _BalanceAccount) -> float | None:
        return account_value(
            report,
            spec.account_id,
            amount_attribute,
            account_names=spec.account_names,
            statement_division=spec.statement_division,
            name_sections=spec.sections,
        )
    revenue = value(revenue_id)
    operating_profit = value(operating_profit_id)
    net_income = value(net_income_id)
    assets = value(assets_id)
    preceding_assets = preceding(assets_id)
    liabilities = value(liabilities_id)
    equity = value(equity_id)
    current_assets = value(current_assets_id)
    current_liabilities = value(current_liabilities_id)
    gross_profit = value(gross_profit_id)
    operating_cash_flow = value(cfo_id)
    ppe_capex = first_value(ppe_capex_ids)
    intangible_capex = first_value(intangible_capex_ids)
    free_cash_flow = None
    if operating_cash_flow is not None and ppe_capex is not None and intangible_capex is not None:
        free_cash_flow = operating_cash_flow - abs(ppe_capex) - abs(intangible_capex)
    average_assets = (
        (assets + preceding_assets) / 2.0
        if assets is not None and preceding_assets is not None
        else None
    )
    values = {
        "revenue": revenue,
        "operating_profit": operating_profit,
        "net_income": net_income,
        "total_assets": assets,
        "total_liabilities": liabilities,
        "total_equity": equity,
        "capital_stock": value(capital_stock_id),
        "operating_cash_flow": operating_cash_flow,
        "free_cash_flow": free_cash_flow,
        "eps": value(eps_id),
        "roa_pct": _ratio(net_income, average_assets),
        "debt_ratio_pct": _ratio(liabilities, equity),
        "current_ratio_pct": _ratio(current_assets, current_liabilities),
        "gross_margin_pct": _ratio(gross_profit, revenue),
        "revenue_yoy_pct": _amount_yoy(revenue, income_preceding(revenue_id)),
        "operating_profit_yoy_pct": _amount_yoy(
            operating_profit, income_preceding(operating_profit_id)
        ),
        "net_income_yoy_pct": _amount_yoy(net_income, income_preceding(net_income_id)),
    }
    # 순차입금 축(FINANCIAL_BALANCE_FIELDS)은 coverage 분모에 넣지 않는다 — 차입 계정이 없는
    # 무차입 회사가 '재무 결손'으로 보이면 안 된다(계약 주석 참조).
    balance_values: dict[str, float | None] = {
        name: balance_value(spec) for name, spec in _NET_DEBT_ACCOUNTS.items()
    }
    balance_values["net_debt"] = _net_debt(balance_values)
    # 이자보상배율 = 영업이익 / 이자지급액. 두 축의 기간 basis 가 같을 때만 낸다(3개월 영업이익을
    # 9개월 누적 이자로 나누면 배율이 3분의 1로 축소된다 — 없는 값을 지어내는 것보다 나쁘다).
    interest_paid = balance_values.get("interest_paid")
    balance_values["interest_coverage"] = (
        operating_profit / abs(interest_paid)
        if operating_profit is not None
        and interest_paid is not None
        and interest_paid != 0
        and income_basis == cash_flow_basis
        else None
    )
    coverage = sum(values.get(name) is not None for name in FINANCIAL_METRIC_FIELDS) / len(
        FINANCIAL_METRIC_FIELDS
    )
    return FinancialPeriod(
        period=period_label if period_label is not None else f"{fiscal_year}FY",
        period_type=period_type,
        fiscal_year=fiscal_year,
        fiscal_quarter=fiscal_quarter,
        statement_scope=report.statement_scope,
        currency=report.currency,
        unit=unit,
        source_revision=source_revision,
        coverage=coverage,
        proxy_fields=(),
        income_basis=income_basis,
        cash_flow_basis=cash_flow_basis,
        **values,
        **balance_values,
    )


def normalize_dart_annual_report(
    report: DartFinancialReport,
    *,
    unit: int,
) -> FinancialPeriod:
    """Map conservative standard XBRL account IDs into one annual period.

    Account names are deliberately ignored because issuer-specific Korean labels are not stable.
    Missing or dimensional accounts remain ``None``; conflicting values for one standard ID are
    rejected rather than selected by order.
    """
    if report.report_code != "11011":
        raise ValueError("only annual DART reports can use annual normalization")
    if isinstance(unit, bool) or not isinstance(unit, int) or unit <= 0:
        raise ValueError("unit must be explicitly supplied as a positive integer")

    return _normalize_dart_period(
        report,
        unit=unit,
        fiscal_year=report.business_year,
        amount_attribute="current_amount",
        preceding_attribute="prior_amount",
        source_revision=f"dart:{report.receipt_no}:{report.report_code}:{report.statement_scope.value}",
    )


def normalize_dart_annual_report_pair(
    report: DartFinancialReport,
    *,
    unit: int,
) -> tuple[FinancialPeriod, FinancialPeriod]:
    """Return current/prior annual periods from one immutable DART filing.

    Both periods therefore share receipt, statement scope, currency and unit.  This avoids the
    scanner's former temptation to overlay one DART cash-flow number on a KIS ratio bundle whose
    period/scope/unit metadata cannot be proven equivalent.
    """
    if report.report_code != "11011":
        raise ValueError("only annual DART reports can use annual normalization")
    if isinstance(unit, bool) or not isinstance(unit, int) or unit <= 0:
        raise ValueError("unit must be explicitly supplied as a positive integer")
    base = f"dart:{report.receipt_no}:{report.report_code}:{report.statement_scope.value}"
    current = _normalize_dart_period(
        report,
        unit=unit,
        fiscal_year=report.business_year,
        amount_attribute="current_amount",
        preceding_attribute="prior_amount",
        source_revision=f"{base}:{report.business_year}FY",
    )
    prior = _normalize_dart_period(
        report,
        unit=unit,
        fiscal_year=report.business_year - 1,
        amount_attribute="prior_amount",
        preceding_attribute="before_prior_amount",
        source_revision=f"{base}:{report.business_year - 1}FY",
    )
    return current, prior


# DART 분기/반기 보고서 코드 → (fiscal_quarter, 중립 기간 라벨). 연간(11011)은 여기 없다.
#
# ✅ 기간 basis 확정(2026-08-04 실측 — 캐시된 분기보고서 48건[12개 법인 × 4개 분기] 전수 대조,
#    ``data/observe/dart_analysis_cache``). 구 주석의 "미검증"은 해소됐다:
#      · ``IS``/``CIS`` — ``thstrm_amount`` = **당분기 3개월** · ``thstrm_add_amount`` = 연초 누적
#      · ``CF``         — ``thstrm_amount`` 자체가 **연초 누적**(``thstrm_add_amount`` 는 전 건 null)
#      · ``BS``         — ``thstrm_amount`` = 분기말 잔액 · ``frmtrm_amount`` = 직전 사업연도말
#      · 손익 ``frmtrm_amount`` 는 **전 건 null** · 전년 동기 3개월은 ``frmtrm_q_amount``
#
# ✅ SC-4 수리 완료(2026-08-04): ①손익 YoY 를 ``prior_quarter_amount`` 로 배선(그 전에는 분기
#    YoY 가 전부 None 이었다 — 005930 durable 분석 4개 분기 실측) ②현금흐름 누적은
#    :func:`resolve_quarterly_cash_flow_basis` 가 형제 분기와 차분해 3개월로 정정하고, 형제가
#    없으면 누적인 채로 ``cash_flow_basis`` 라벨을 남긴다 ③``income_basis``/``cash_flow_basis``
#    를 period 에 각인해 표시 계층이 두 축의 기간을 구분한다. 12개월 정본이 필요한 곳(SC-3 2층
#    스크린)은 계속 ``dart_deep_financials`` 의 TTM 을 쓴다(이 함수와 이원화 아님 — 목적이 다름).
_QUARTERLY_REPORT_META: dict[str, tuple[int, str]] = {
    "11013": (1, "1Q"),
    "11012": (2, "반기"),
    "11014": (3, "3Q"),
}

# 현금흐름 3개월 정정에 쓰는 누적 계정(CF 표에서 오는 flow 축). 재무상태표 잔액은 대상이 아니다.
_CUMULATIVE_CASH_FLOW_FIELDS: tuple[str, ...] = (
    "operating_cash_flow", "free_cash_flow", "interest_paid",
)


def normalize_dart_quarterly_report(
    report: DartFinancialReport,
    *,
    unit: int,
) -> FinancialPeriod:
    """Map one DART quarterly/half filing into a QUARTERLY FinancialPeriod.

    Reuses the shared annual account mapping (``_normalize_dart_period``) so the scanner,
    backtest and report read one implementation.

    이 함수가 내는 period 의 basis = 손익 **3개월**(``thstrm_amount``) · 현금흐름 **연초 누적**
    (CF 표에는 3개월 컬럼이 없다). 두 축의 라벨을 값과 함께 실어 보내고, 현금흐름의 3개월 정정은
    형제 분기가 필요하므로 :func:`resolve_quarterly_cash_flow_basis` 가 담당한다(한 보고서만으로는
    불가능 — 이 함수는 순수하게 한 filing 만 본다)."""
    meta = _QUARTERLY_REPORT_META.get(report.report_code)
    if meta is None:
        raise ValueError("only DART quarterly/half reports can use quarterly normalization")
    if isinstance(unit, bool) or not isinstance(unit, int) or unit <= 0:
        raise ValueError("unit must be explicitly supplied as a positive integer")
    fiscal_quarter, span = meta
    return _normalize_dart_period(
        report,
        unit=unit,
        fiscal_year=report.business_year,
        amount_attribute="current_amount",
        preceding_attribute="prior_amount",
        # 손익 YoY 만 전년 **동기 3개월** 컬럼과 비교한다(BS 평균자산은 계속 전기말 잔액).
        income_yoy_attribute="prior_quarter_amount",
        income_basis=PERIOD_BASIS_QUARTER_3M,
        cash_flow_basis=PERIOD_BASIS_YTD,
        source_revision=f"dart:{report.receipt_no}:{report.report_code}:{report.statement_scope.value}",
        period_label=f"{report.business_year} {span}",
        period_type="QUARTERLY",
        fiscal_quarter=fiscal_quarter,
    )


def resolve_quarterly_cash_flow_basis(
    periods: tuple[FinancialPeriod, ...],
) -> tuple[FinancialPeriod, ...]:
    """분기 period 들의 **누적 현금흐름을 3개월로 차분**한다(SC-4 basis 통일).

    DART 현금흐름표는 3개월 컬럼을 발행하지 않으므로(``thstrm_add_amount`` 전 건 null) 한
    보고서만으로는 분기 현금흐름을 알 수 없다. 같은 사업연도의 **직전 분기 누적**을 빼면
    나온다: ``3Q 3개월 = 3Q 누적(9M) - 반기 누적(6M)``. 1분기는 누적 = 3개월이라 그대로다.

    직전 분기 보고서가 이 묶음에 없으면 **차분하지 않고 누적인 채로 둔다** — 그 경우
    ``cash_flow_basis`` 가 ``YTD_CUMULATIVE`` 로 남아 화면이 "누적"이라고 말한다(3개월인 척
    라벨만 바꾸는 것이 가장 나쁘다). 연간 period 와 이미 3개월인 period 는 그대로 통과한다.
    """
    cumulative: dict[tuple[object, ...], list[FinancialPeriod]] = {}
    def key(period: FinancialPeriod, quarter: int) -> tuple[object, ...]:
        return period.fiscal_year, quarter, period.statement_scope, period.currency, period.unit

    for period in periods:
        if period.period_type == "QUARTERLY" and period.fiscal_quarter is not None and period.cash_flow_basis == PERIOD_BASIS_YTD:
            cumulative.setdefault(key(period, period.fiscal_quarter), []).append(period)

    def original(period: FinancialPeriod) -> CashFlowInput:
        encoded = json.dumps(period.to_dict(), sort_keys=True, separators=(",", ":"), ensure_ascii=False).encode()
        return CashFlowInput(original_period_sha256=hashlib.sha256(encoded).hexdigest(),
            **{name: getattr(period, name) for name in CashFlowInput.__dataclass_fields__
               if name != "original_period_sha256"})

    def converted(period: FinancialPeriod, previous: FinancialPeriod | None = None) -> FinancialPeriod:
        receipt = CashFlowDerivation((original(period),) if previous is None else (original(period), original(previous)))
        values = {name: receipt.value(name) for name in _CUMULATIVE_CASH_FLOW_FIELDS}
        proxies = set(period.proxy_fields)
        if previous is not None:
            proxies.update(name for name in previous.proxy_fields if name in _CUMULATIVE_CASH_FLOW_FIELDS)
        return _with_interest_coverage(replace(period, cash_flow_basis=PERIOD_BASIS_QUARTER_3M,
            source_revision=receipt.revision, cash_flow_derivation=receipt,
            proxy_fields=tuple(sorted(proxies)), **values))
    def _with_interest_coverage(period: FinancialPeriod) -> FinancialPeriod:
        """두 축 basis 가 같아진 뒤에만 이자보상배율을 낸다(정규화 시점엔 어긋나 있어 불가였다)."""
        interest = period.interest_paid
        updated = replace(
            period,
            interest_coverage=(
                period.operating_profit / abs(interest)
                if period.income_basis == period.cash_flow_basis
                and period.operating_profit is not None and interest not in (None, 0)
                and math.isfinite(period.operating_profit / abs(interest))
                else None
            ),
        )
        return replace(updated, coverage=sum(getattr(updated, name) is not None
            for name in FINANCIAL_METRIC_FIELDS) / len(FINANCIAL_METRIC_FIELDS))

    out: list[FinancialPeriod] = []
    for period in periods:
        if (
            period.period_type != "QUARTERLY"
            or period.cash_flow_basis != PERIOD_BASIS_YTD
            or period.fiscal_quarter is None
        ):
            out.append(period)
            continue
        if period.fiscal_quarter == 1:
            # 1분기 누적 = 그 분기 3개월(항등) — 값 변경 없이 라벨만 정확해진다.
            out.append(converted(period))
            continue
        previous_rows = cumulative.get(key(period, period.fiscal_quarter - 1), [])
        if (len(previous_rows) != 1 or period.statement_scope is StatementScope.UNKNOWN
                or len(cumulative.get(key(period, period.fiscal_quarter), [])) != 1):
            out.append(period)
            continue
        out.append(converted(period, previous_rows[0]))
    return tuple(out)
