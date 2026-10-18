"""전 종목 1단 분석(analysis_universe)의 입력 행 — 구 데스크 재고 + 일괄 원천을 lake 적재 행으로 정규화한다.

왜: 종목분석 정본(`company_analysis/<M>_<S>.json`)은 종목당 외부 호출 수십 번(KR DART 30+·KIS 40+, US Finnhub
5~6·SEC 여러 번)으로 만든 **심층** 문서라 9,000 종목을 매일 만들 수 없다(OpenDART 일 20,000건 · Finnhub 분당 60건).
1단은 종목 수에 비례해 호출이 늘지 않는 원천과 이미 모아 둔 재고로 전 종목의 기본 수치를 채우고, 계산은 Rust
(`rust/stock-analysis`)가 lake 에서 한 번에 한다. 이 모듈은 그 입력 두 데이터셋의 **행**만 만든다(네트워크·시계·
쓰기 0 — 호출부가 받은 원문을 넘긴다):

* ``instrument_reference.v1`` — 종목 하나 · 원천 하나 · 기준일 하나의 식별/시총/밸류 사실. 원천 = KIS 업종 마스터
  (이름·업종·보드) · KIS 밸류 마스터(시총·연환산 E/P·B/P 등 — 근사, 원 모듈 주석) · KRX Open API 일별(상장주식수·
  시가총액) · DART 고유번호 · NASDAQ 심볼 디렉터리(US 이름·거래소) · NASDAQ 스크리너(US 업종·시총) · SEC CIK 맵 ·
  SEC compact 재무(TTM·자본·주식수) · SEC companyfacts 최신 장부(자본·주식수).
* ``fundamental_periods.v1/v2`` — 종목 하나 · 기간 하나 · 원천 판본 하나의 정규화 재무(:class:`FinancialPeriod` 그대로).
  KR = 구 데스크가 받아 둔 OpenDART 전체 재무제표 캐시(``dart_analysis_cache/financial_*``)가 있으면 그것(심층 분석과
  같은 정규화), 없는 보고서만 OpenDART **다중회사 주요계정**(``fnlttMultiAcnt``, 호출 1번 = 100사)으로 채운다. 주요계정의
  계정명을 표준 계정 ID 로 옮긴 뒤 **같은 정규화 함수**(``normalize_dart_annual_report``·``..._quarterly_report``)를
  탄다 — 두 원천의 비율 정의가 갈리지 않는다. 주요계정에 없는 계정(현금흐름·EPS·매출총이익·차입금)은 None 이고
  period 의 ``coverage`` 가 그만큼 낮다(지어내지 않는다). US = SEC companyfacts → ``normalize_sec_financials``.

행은 수집기의 SQLite 스테이징(:func:`open_staging`)에 쌓이고 Rust `stock-analysis ingest` 가 lake 세대로 옮긴다
(JSON 파일로 저장하지 않는다). 피오트로스키·밸류에이션·기술지표·판정은 Rust 가 lake 에서 전 종목을 한 번에 계산한다.
"""
from __future__ import annotations

import hashlib
import json
import math
import re
import sqlite3
from collections import defaultdict
from collections.abc import Iterable, Mapping, Sequence
from dataclasses import dataclass, replace
from datetime import UTC, datetime
from pathlib import Path
from typing import Any
from zoneinfo import ZoneInfo

from stockbot.markets.kr.sources.dart_client import DartApiError
from stockbot.markets.kr.sources.dart_company_fundamentals import (
    DartFinancialAccount,
    DartFinancialReport,
    normalize_dart_annual_report,
    normalize_dart_quarterly_report,
    parse_full_financial_statements,
    resolve_quarterly_cash_flow_basis,
)
from stockbot.shared.analysis_lake import cached_json, cached_json_many
from stockbot.shared.contracts.company_analysis import (
    FINANCIAL_BALANCE_FIELDS,
    FINANCIAL_METRIC_FIELDS,
    CashFlowDerivation,
    FinancialFlowReceipt,
    FinancialPeriod,
    StatementScope,
)

REFERENCE_DATASET = "instrument_reference"
PERIODS_DATASET = "fundamental_periods"

# 원천 id(행의 ``source_id``). 소비자(Rust compute)가 열마다 이 순서로 고른다 — 이름이 곧 계약이다.
SRC_KIS_SECTOR = "kis_sector_master"
SRC_KIS_VALUE = "kis_value_master"
SRC_KRX_DAILY = "krx_openapi_daily"
SRC_DART_CORP = "opendart_corp_code"
SRC_US_MASTER = "nasdaq_symbol_directory"
#: The US listing master built from the KIS overseas masters (T4.12, ``symbol_dictionary --us-master kis``).
SRC_US_KIS_MASTER = "kis_overseas_master"
SRC_US_SCREENER = "nasdaq_screener"
SRC_SEC_CIK = "sec_company_tickers"
SRC_SEC_COMPACT = "sec_facts_compact"
SRC_SEC_BOOK = "sec_companyfacts_book"
SRC_DART_FULL = "opendart_full_financial"
SRC_DART_MULTI = "opendart_multi_account"
SRC_SEC_FACTS = "sec_edgar_companyfacts"

#: 참조 행의 값 열(전부 nullable). 문자열 열과 수 열을 나눠 Rust 스키마와 1:1 로 맞춘다.
REFERENCE_TEXT_FIELDS = (
    "name", "name_local", "sector", "sector_code", "industry", "board", "issuer_code",
    "currency", "fiscal_period_end",
)
REFERENCE_NUMBER_FIELDS = (
    "listed_shares", "market_cap", "earnings_yield", "sales_yield", "operating_yield",
    "book_to_price", "roe_pct", "book_equity", "ttm_net_income", "ttm_revenue",
)
REFERENCE_VALUATION_FIELDS = ("shares_basis", "shares_as_of", "equity_as_of")
#: 원천이 말하는 결산월(1~12, KIS 마스터) — ``instrument_reference.v3`` 의 정수 열, 1단 identity.fiscal_month.
REFERENCE_FISCAL_MONTH = "fiscal_month"
PERIOD_NUMBER_FIELDS = (*FINANCIAL_METRIC_FIELDS, *FINANCIAL_BALANCE_FIELDS)

# OpenDART 다중회사 주요계정(`fnlttMultiAcnt`)의 계정명 → 표준 계정 ID. 2026-09-27 실측 응답(100사 · 2025 사업보고서,
# 2사 · 2026 반기)의 계정명 전부 중 정규화가 쓰는 것만. 주요계정은 ``account_id`` 를 주지 않으므로 이름으로 옮기고,
# 옮긴 뒤에는 전체 재무제표와 같은 함수가 같은 ID 로 값을 찾는다. ``당기순이익(손실)`` 은 한 회사에 두 줄(ord 29·61,
# 같은 값)로 온다 — :func:`account_value` 가 같은 값 집합을 하나로 본다(값이 다르면 모호로 실패).
MULTI_ACCOUNT_IDS: Mapping[str, str] = {
    "유동자산": "ifrs-full_CurrentAssets",
    "비유동자산": "ifrs-full_NoncurrentAssets",
    "자산총계": "ifrs-full_Assets",
    "유동부채": "ifrs-full_CurrentLiabilities",
    "비유동부채": "ifrs-full_NoncurrentLiabilities",
    "부채총계": "ifrs-full_Liabilities",
    "자본금": "ifrs-full_IssuedCapital",
    "이익잉여금": "ifrs-full_RetainedEarnings",
    "자본총계": "ifrs-full_Equity",
    "매출액": "ifrs-full_Revenue",
    "영업이익": "dart_OperatingIncomeLoss",
    "영업이익(손실)": "dart_OperatingIncomeLoss",
    "법인세차감전 순이익": "ifrs-full_ProfitLossBeforeTax",
    "당기순이익": "ifrs-full_ProfitLoss",
    "당기순이익(손실)": "ifrs-full_ProfitLoss",
}
_QUARTERLY_CODES = frozenset({"11013", "11012", "11014"})
_ANNUAL_CODE = "11011"
_SCOPE_OF = {"CFS": StatementScope.CONSOLIDATED, "OFS": StatementScope.SEPARATE}


class UniverseInputError(ValueError):
    """입력 원문이 계약과 다르다(조용히 버리지 않고 호출부가 사유로 센다)."""


# ── 공통 ──────────────────────────────────────────────────────────────────────


def _digest(payload: object) -> str:
    encoded = json.dumps(payload, sort_keys=True, ensure_ascii=False, separators=(",", ":"))
    return hashlib.sha256(encoded.encode("utf-8")).hexdigest()[:24]


def _finite(value: object) -> float | None:
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        return None
    number = float(value)
    return number if math.isfinite(number) else None


def _iso_date(yyyymmdd: str | None) -> str | None:
    """``YYYYMMDD`` 또는 ``YYYY-MM-DD`` → ``YYYY-MM-DD`` (해석 불가 None)."""
    if not yyyymmdd:
        return None
    text = str(yyyymmdd).strip()
    if re.fullmatch(r"\d{8}", text):
        return f"{text[:4]}-{text[4:6]}-{text[6:8]}"
    if re.fullmatch(r"\d{4}-\d{2}-\d{2}", text):
        return text
    return None


def reference_row(
    *,
    symbol: str,
    market: str,
    as_of_date: str,
    source_id: str,
    values: Mapping[str, Any],
    ingested_at_ns: int,
    available_at_ns: int | None = None,
    quality: str = "HEALTHY",
) -> dict[str, Any]:
    """``instrument_reference.v1`` 한 행. ``values`` 에 없는 열은 None(원천이 주지 않은 사실)."""
    date = _iso_date(as_of_date)
    if date is None:
        raise UniverseInputError(f"{source_id} {symbol}: as_of_date {as_of_date!r} 해석 불가")
    unknown = (
        set(values) - set(REFERENCE_TEXT_FIELDS) - set(REFERENCE_NUMBER_FIELDS)
        - set(REFERENCE_VALUATION_FIELDS) - {REFERENCE_FISCAL_MONTH}
    )
    if unknown:
        raise UniverseInputError(f"{source_id}: 모르는 참조 열 {sorted(unknown)}")
    row: dict[str, Any] = {
        "instrument_id": symbol,
        "market": market,
        "as_of_date": date,
        "source_id": source_id,
    }
    for name in REFERENCE_TEXT_FIELDS:
        value = values.get(name)
        row[name] = str(value).strip() or None if value is not None else None
    for name in REFERENCE_NUMBER_FIELDS:
        row[name] = _finite(values.get(name))
    basis = values.get("shares_basis")
    if basis is not None and (not isinstance(basis, str) or basis not in {"COMMON_LISTED", "SEC_DILUTED_WAVG", "SEC_COMMON_OUTSTANDING"}):
        raise UniverseInputError(f"{source_id} {symbol}: unknown shares_basis")
    row["shares_basis"] = basis
    for name in ("shares_as_of", "equity_as_of"):
        raw = values.get(name)
        row[name] = _iso_date(raw)
        if raw is not None and row[name] is None:
            raise UniverseInputError(f"{source_id} {symbol}: invalid {name}")
        if row[name] is not None:
            try:
                datetime.strptime(row[name], "%Y-%m-%d")
            except ValueError as exc:
                raise UniverseInputError(f"{source_id} {symbol}: invalid {name}") from exc
    month = values.get(REFERENCE_FISCAL_MONTH)
    if month is not None and (isinstance(month, bool) or not isinstance(month, int) or not 1 <= month <= 12):
        raise UniverseInputError(f"{source_id} {symbol}: fiscal_month must be 1..12")
    row[REFERENCE_FISCAL_MONTH] = month
    digest_values = {k: row[k] for k in (*REFERENCE_TEXT_FIELDS, *REFERENCE_NUMBER_FIELDS)}
    # Legacy rows retain their exact revision; missing metadata is not a new observation.
    if any(row[name] is not None for name in REFERENCE_VALUATION_FIELDS):
        digest_values.update({name: row[name] for name in REFERENCE_VALUATION_FIELDS})
    if month is not None:
        digest_values[REFERENCE_FISCAL_MONTH] = month
    row["source_revision"] = f"{source_id}:{date}:" + _digest(digest_values)
    row["available_at_ns"] = available_at_ns
    row["ingested_at_ns"] = int(ingested_at_ns)
    row["quality"] = quality
    return row


def sec_book_reference_rows(conn: sqlite3.Connection, *, ingested_at_ns: int) -> list[dict[str, Any]]:
    """Export already recorded SEC book values with their original share kind and dates."""
    rows = []
    for symbol, equity, equity_asof, shares, basis, shares_asof, fetched_ns in conn.execute(
        "SELECT symbol, equity, equity_as_of, shares, shares_basis, shares_as_of, fetched_at_ns "
        "FROM sec_status WHERE status = 'OK' AND equity IS NOT NULL"
    ):
        observed = datetime.fromtimestamp(fetched_ns / 1e9, UTC).astimezone(ZoneInfo("America/New_York")).strftime("%Y%m%d")
        rows.append(reference_row(
            symbol=symbol, market="US", as_of_date=observed, source_id=SRC_SEC_BOOK,
            values={"book_equity": equity, "listed_shares": shares, "currency": "USD",
                    "shares_basis": basis, "shares_as_of": shares_asof, "equity_as_of": equity_asof,
                    "fiscal_period_end": (equity_asof or "").replace("-", "") or None},
            ingested_at_ns=ingested_at_ns, available_at_ns=int(fetched_ns),
        ))
    return rows


def period_row(
    *,
    symbol: str,
    market: str,
    period: FinancialPeriod,
    source_id: str,
    available_date: str | None,
    ingested_at_ns: int,
) -> dict[str, Any]:
    """재무 수치는 열로, 선택 입력 근거는 원 canonical bytes와 SHA로 보존한다.

    Rust는 근거가 있으면 v2 Parquet을 쓴다. 원 응답 전체나 종목별 JSON 파일을 복제하지 않는다.
    """
    row: dict[str, Any] = {
        "instrument_id": symbol,
        "market": market,
        "period": period.period,
        "period_type": period.period_type,
        "fiscal_year": period.fiscal_year,
        "fiscal_quarter": period.fiscal_quarter,
        "statement_scope": period.statement_scope.value,
        "currency": period.currency,
        "unit": period.unit,
        "income_basis": period.income_basis or None,
        "cash_flow_basis": period.cash_flow_basis or None,
        "coverage": period.coverage,
        "proxy_fields": ",".join(period.proxy_fields),
    }
    for name in PERIOD_NUMBER_FIELDS:
        row[name] = _finite(getattr(period, name))
    for name in ("flow_receipt", "cash_flow_derivation"):
        receipt = getattr(period, name)
        payload = (json.dumps(receipt.to_dict(), ensure_ascii=False, sort_keys=True,
                              separators=(",", ":"), allow_nan=False)
                   if receipt is not None else None)
        row[name] = payload
        row[name + "_sha256"] = hashlib.sha256(payload.encode("utf-8")).hexdigest() if payload is not None else None
    row.update(
        {
            "source_id": source_id,
            "source_revision": period.source_revision,
            "available_date": _iso_date(available_date),
            "ingested_at_ns": int(ingested_at_ns),
            # 공시일을 모르면 PIT 판정(접수일 ≤ 기준일)을 할 수 없다 — 값은 싣되 품질로 말한다.
            "quality": "HEALTHY" if _iso_date(available_date) else "DEGRADED",
        }
    )
    return row


def period_from_row(row: Mapping[str, Any]) -> FinancialPeriod:
    """:func:`period_row` 의 역 — 캐시된 행을 계약 객체로(계약 위반은 예외)."""
    values = {name: row.get(name) for name in PERIOD_NUMBER_FIELDS}
    receipts = {}
    for name, contract in (("flow_receipt", FinancialFlowReceipt), ("cash_flow_derivation", CashFlowDerivation)):
        payload, digest = row.get(name), row.get(name + "_sha256")
        if payload is None and digest is None:
            receipts[name] = None
        elif (not isinstance(payload, str) or not isinstance(digest, str)
              or hashlib.sha256(payload.encode("utf-8")).hexdigest() != digest):
            raise UniverseInputError(f"{name}: original receipt hash mismatch")
        else:
            receipts[name] = contract.from_dict(json.loads(payload))
    return FinancialPeriod(
        period=str(row["period"]),
        period_type=str(row["period_type"]),
        fiscal_year=int(row["fiscal_year"]),
        fiscal_quarter=int(row["fiscal_quarter"]) if row.get("fiscal_quarter") is not None else None,
        statement_scope=StatementScope(str(row["statement_scope"])),
        currency=str(row["currency"]),
        unit=int(row["unit"]),
        source_revision=str(row["source_revision"]),
        coverage=float(row["coverage"]),
        proxy_fields=tuple(x for x in str(row.get("proxy_fields") or "").split(",") if x),
        income_basis=str(row.get("income_basis") or ""),
        cash_flow_basis=str(row.get("cash_flow_basis") or ""),
        **receipts,
        **values,
    )


# ── KR: OpenDART ──────────────────────────────────────────────────────────────


def _amount(value: object) -> float | None:
    if value is None:
        return None
    text = str(value).strip()
    if not text or text in {"-", "—"}:
        return None
    negative = text.startswith("(") and text.endswith(")")
    body = text[1:-1] if negative else text
    try:
        number = float(body.replace(",", ""))
    except ValueError as exc:
        raise UniverseInputError(f"DART 금액 {text!r} 이 수가 아님") from exc
    if not math.isfinite(number):
        raise UniverseInputError(f"DART 금액 {text!r} 이 유한수가 아님")
    return -number if negative else number


@dataclass(frozen=True)
class MultiAccountSlot:
    """한 (사업연도, 보고서) 다중회사 주요계정 응답을 회사별 보고서로 옮긴 결과 + 건너뛴 사유."""

    reports: Mapping[str, DartFinancialReport]
    skipped: Mapping[str, str]


def multi_account_reports(
    rows: Iterable[Mapping[str, Any]],
    *,
    business_year: int,
    report_code: str,
) -> MultiAccountSlot:
    """``fnlttMultiAcnt`` 행들 → 종목코드별 :class:`DartFinancialReport` (연결 우선, 없으면 별도).

    기간 컬럼의 뜻은 전체 재무제표와 같다(2026-09-27 실측): 손익 ``thstrm_amount`` = 당기(분기면 그 분기 3개월) ·
    ``thstrm_add_amount`` = 누적, 재무상태표 ``frmtrm_amount`` = 직전 사업연도말. 단 분기 보고서의 손익 전기 값은
    주요계정에서는 ``frmtrm_amount`` 에 오고(전체 재무제표는 ``frmtrm_q_amount``) — 정규화기가 전년 동기 3개월을
    읽는 자리(``prior_quarter_amount``)로 옮긴다. 한 회사의 행이 서로 다른 접수번호를 섞으면 그 회사는 건너뛴다.
    """
    if report_code not in {_ANNUAL_CODE, *_QUARTERLY_CODES}:
        raise UniverseInputError(f"모르는 보고서 코드 {report_code!r}")
    quarterly = report_code in _QUARTERLY_CODES
    grouped: dict[str, dict[str, list[Mapping[str, Any]]]] = defaultdict(lambda: defaultdict(list))
    for row in rows:
        stock_code = str(row.get("stock_code") or "").strip()
        fs_div = str(row.get("fs_div") or "").strip()
        if not stock_code or fs_div not in _SCOPE_OF:
            continue
        if str(row.get("bsns_year") or "") != str(business_year) or str(row.get("reprt_code") or "") != report_code:
            continue  # 요청과 다른 보고서가 섞여 오면 쓰지 않는다(전체 재무제표 캐시의 _verified 와 같은 규칙)
        grouped[stock_code][fs_div].append(row)
    reports: dict[str, DartFinancialReport] = {}
    skipped: dict[str, str] = {}
    for stock_code, by_div in grouped.items():
        fs_div = "CFS" if by_div.get("CFS") else "OFS"
        chosen = by_div[fs_div]
        identities = {
            (str(r.get("rcept_no") or ""), str(r.get("corp_code") or ""), str(r.get("currency") or "KRW"))
            for r in chosen
        }
        if len(identities) != 1:
            skipped[stock_code] = "주요계정 행의 접수번호·고유번호·통화가 섞임"
            continue
        receipt_no, corp_code, currency = identities.pop()
        if not re.fullmatch(r"\d{14}", receipt_no) or not re.fullmatch(r"\d{8}", corp_code):
            skipped[stock_code] = "주요계정 행의 접수번호·고유번호 형식 위반"
            continue
        accounts: list[DartFinancialAccount] = []
        try:
            for row in chosen:
                name = str(row.get("account_nm") or "").strip()
                account_id = MULTI_ACCOUNT_IDS.get(name)
                division = str(row.get("sj_div") or "").strip()
                if account_id is None or division not in {"BS", "IS"}:
                    continue
                prior = _amount(row.get("frmtrm_amount"))
                income_quarter = quarterly and division == "IS"
                order_text = str(row.get("ord") or "").strip()
                accounts.append(
                    DartFinancialAccount(
                        statement_division=division,
                        statement_name=str(row.get("sj_nm") or division),
                        account_id=account_id,
                        account_name=name,
                        account_detail=None,
                        current_name=str(row.get("thstrm_nm") or "") or None,
                        current_amount=_amount(row.get("thstrm_amount")),
                        current_accumulated_amount=_amount(row.get("thstrm_add_amount")),
                        prior_name=str(row.get("frmtrm_nm") or "") or None,
                        prior_amount=None if income_quarter else prior,
                        prior_quarter_name=str(row.get("frmtrm_nm") or "") or None if income_quarter else None,
                        prior_quarter_amount=prior if income_quarter else None,
                        prior_accumulated_amount=_amount(row.get("frmtrm_add_amount")),
                        before_prior_name=str(row.get("bfefrmtrm_nm") or "") or None,
                        before_prior_amount=_amount(row.get("bfefrmtrm_amount")),
                        order=int(order_text) if order_text.isdigit() else None,
                    )
                )
        except UniverseInputError as exc:
            skipped[stock_code] = str(exc)
            continue
        if not accounts:
            skipped[stock_code] = "표준 계정으로 옮길 주요계정 없음(금융업 등 다른 계정 체계)"
            continue
        reports[stock_code] = DartFinancialReport(
            receipt_no=receipt_no,
            report_code=report_code,
            business_year=business_year,
            corp_code=corp_code,
            statement_scope=_SCOPE_OF[fs_div],
            currency=currency,
            accounts=tuple(accounts),
        )
    return MultiAccountSlot(reports=reports, skipped=skipped)


def _full_report_key(corp_code: str, business_year: int, report_code: str, fs_div: str) -> str:
    return f"financial_{corp_code}_{business_year}_{report_code}_{fs_div}"


def _full_report_of(
    cached: object, corp_code: str, business_year: int, report_code: str, fs_div: str
) -> DartFinancialReport | None:
    """한 캐시 항목 → 보고서(요청키가 다르거나 다른 보고서면 None)."""
    if not isinstance(cached, dict) or not isinstance(cached.get("payload"), dict):
        return None
    if cached.get("request") != {
        "corp_code": corp_code,
        "business_year": business_year,
        "report_code": report_code,
        "fs_div": fs_div,
    }:
        return None
    try:
        report = parse_full_financial_statements(cached["payload"], requested_fs_div=fs_div)
    except DartApiError:
        return None
    if report is not None and report.report_code == report_code and report.business_year == business_year:
        return report
    return None


def cached_full_report(
    cache_dir: Path, corp_code: str, business_year: int, report_code: str
) -> DartFinancialReport | None:
    """구 데스크가 받아 둔 OpenDART 전체 재무제표 캐시만 읽는다(연결 → 별도 순서, 네트워크 0).

    심층 분석(구 Python 생산자 `_load_report`, 지금은 Rust `stock-analysis company-kr`)과 같은 항목(분석 lake ``provider_cache`` 의
    ``financial_*`` 키)·같은 순서·같은 요청키 검증이다. 캐시가 없거나 요청과 다른 보고서면 None —
    받으러 가지 않는다(부족분은 다중회사 주요계정이 채운다).
    """
    for fs_div in ("CFS", "OFS"):
        key = _full_report_key(corp_code, business_year, report_code, fs_div)
        report = _full_report_of(
            cached_json(Path(cache_dir) / f"{key}.json"), corp_code, business_year, report_code, fs_div
        )
        if report is not None:
            return report
    return None


def cached_full_reports(
    cache_dir: Path, wanted: Iterable[tuple[str, int, str]]
) -> dict[tuple[str, int, str], DartFinancialReport]:
    """:func:`cached_full_report` 를 여러 ``(corp_code, business_year, report_code)`` 에 한 번에 —
    캐시 파티션마다 한 번 읽는다(전 종목 수집이 키마다 파티션을 다시 읽지 않게). 같은 선택 규칙
    (연결 우선, 없으면 별도)."""
    keys: dict[str, tuple[str, int, str, str]] = {}
    for corp_code, business_year, report_code in wanted:
        for fs_div in ("CFS", "OFS"):
            keys[_full_report_key(corp_code, business_year, report_code, fs_div)] = (
                corp_code, business_year, report_code, fs_div,
            )
    found: dict[tuple[str, int, str, str], DartFinancialReport] = {}
    for key, cached in cached_json_many(cache_dir, keys):
        corp_code, business_year, report_code, fs_div = keys[key]
        report = _full_report_of(cached, corp_code, business_year, report_code, fs_div)
        if report is not None:
            found[(corp_code, business_year, report_code, fs_div)] = report
    out: dict[tuple[str, int, str], DartFinancialReport] = {}
    for (corp_code, business_year, report_code, fs_div), report in found.items():
        slot = (corp_code, business_year, report_code)
        if fs_div == "CFS" or slot not in out:
            out[slot] = report
    return out


def dart_available_date(receipt_no: str) -> str | None:
    """OpenDART 접수번호 앞 8자리 = 접수일(한국 날짜)."""
    return _iso_date(receipt_no[:8]) if re.fullmatch(r"\d{14}", receipt_no or "") else None


def _normalize(report: DartFinancialReport, source_id: str) -> FinancialPeriod:
    if report.report_code == _ANNUAL_CODE:
        period = normalize_dart_annual_report(report, unit=1)
    else:
        period = normalize_dart_quarterly_report(report, unit=1)
    if source_id == SRC_DART_MULTI:
        period = replace(period, source_revision="dartmulti" + period.source_revision[len("dart"):])
    return period


def kr_periods(
    slots: Sequence[Sequence[tuple[DartFinancialReport, str]]],
    *,
    failures: dict[str, int] | None = None,
) -> tuple[tuple[FinancialPeriod, str, str | None], ...]:
    """보고서 슬롯마다 후보(선호 순 — 재무제표 캐시, 그다음 주요계정) → (기간, 원천 id, 접수일).

    심층 분석과 같은 정규화이고, 분기 현금흐름은 같은 사업연도 형제 분기로 차분된다. 한 후보가 정규화에서
    거부되면(예: 계정명 모호 ``DartApiError``) 그 슬롯의 다음 후보를 쓰고 사유를 ``failures`` 에 센다 — 한 보고서가
    회사 전체 재무를 지우지 않는다. 다중회사 주요계정에서 온 기간은 ``source_revision`` 을 ``dartmulti:`` 로 바꿔
    전체 재무제표 기간과 구분한다(같은 접수번호라도 담긴 계정 집합이 다르다).
    """
    normalized: list[FinancialPeriod] = []
    origin: dict[str, tuple[str, str | None]] = {}
    for candidates in slots:
        for report, source_id in candidates:
            try:
                period = _normalize(report, source_id)
            except Exception as exc:  # 정규화기의 거부 사유를 세고 다음 후보로
                if failures is not None:
                    key = f"{source_id} {type(exc).__name__}: {str(exc)[:60]}"
                    failures[key] = failures.get(key, 0) + 1
                continue
            if period.period not in origin:
                origin[period.period] = (source_id, dart_available_date(report.receipt_no))
                normalized.append(period)
            break
    resolved = resolve_quarterly_cash_flow_basis(tuple(normalized))
    return tuple((period, *origin[period.period]) for period in resolved)



# ── US: SEC ───────────────────────────────────────────────────────────────────

_SEC_FILED = re.compile(r":filed=(\d{4}-\d{2}-\d{2})")


def sec_available_date(source_revision: str) -> str | None:
    """SEC 기간 계보의 ``:filed=<날>``(그 기간 숫자가 모두 처음 공개된 날)."""
    match = _SEC_FILED.search(source_revision or "")
    return match.group(1) if match else None


def sec_period_rows(
    symbol: str, periods: Sequence[FinancialPeriod], *, ingested_at_ns: int
) -> list[dict[str, Any]]:
    return [
        period_row(
            symbol=symbol,
            market="US",
            period=period,
            source_id=SRC_SEC_FACTS,
            available_date=sec_available_date(period.source_revision),
            ingested_at_ns=ingested_at_ns,
        )
        for period in periods
    ]


# ── staging (SQLite) ──────────────────────────────────────────────────────────
#
# 수집기의 작업 상태 — 마지막 실행이 모으고 정규화한 행과 원천별 캐시. 기록 저장소가 아니다(lake 세대가
# 기록이다): `stock-analysis ingest` 가 읽어 lake 로 옮긴다. JSON 파일을 쓰지 않는다(대표님 원칙 2026-09-27).

_REFERENCE_COLUMNS = (
    "instrument_id", "market", "as_of_date", "source_id", "source_revision",
    *REFERENCE_TEXT_FIELDS, *REFERENCE_NUMBER_FIELDS, "available_at_ns", "ingested_at_ns", "quality",
    *REFERENCE_VALUATION_FIELDS, REFERENCE_FISCAL_MONTH,
)
_PERIOD_COLUMNS = (
    "instrument_id", "market", "period", "period_type", "fiscal_year", "fiscal_quarter",
    "statement_scope", "currency", "unit", "income_basis", "cash_flow_basis", "coverage",
    "proxy_fields", *PERIOD_NUMBER_FIELDS, "source_id", "source_revision", "available_date",
    "ingested_at_ns", "quality", "flow_receipt", "flow_receipt_sha256",
    "cash_flow_derivation", "cash_flow_derivation_sha256",
)
_MULTI_COLUMNS = (
    "bsns_year", "reprt_code", "stock_code", "corp_code", "fs_div", "sj_div", "sj_nm", "ord",
    "account_nm", "rcept_no", "currency", "thstrm_nm", "thstrm_amount", "thstrm_add_amount",
    "frmtrm_nm", "frmtrm_amount", "frmtrm_add_amount", "bfefrmtrm_nm", "bfefrmtrm_amount",
)


def _ddl() -> str:
    text = ", ".join(f"{c} TEXT" for c in REFERENCE_TEXT_FIELDS)
    num = ", ".join(f"{c} REAL" for c in REFERENCE_NUMBER_FIELDS)
    pnum = ", ".join(f"{c} REAL" for c in PERIOD_NUMBER_FIELDS)
    multi = ", ".join(f"{c} TEXT" for c in _MULTI_COLUMNS)
    return f"""
    CREATE TABLE IF NOT EXISTS reference_rows (
        instrument_id TEXT NOT NULL, market TEXT NOT NULL, as_of_date TEXT NOT NULL,
        source_id TEXT NOT NULL, source_revision TEXT NOT NULL, {text}, {num},
        available_at_ns INTEGER, ingested_at_ns INTEGER NOT NULL, quality TEXT NOT NULL,
        shares_basis TEXT, shares_as_of TEXT, equity_as_of TEXT, fiscal_month INTEGER,
        PRIMARY KEY (market, instrument_id, as_of_date, source_id));
    CREATE TABLE IF NOT EXISTS period_rows (
        instrument_id TEXT NOT NULL, market TEXT NOT NULL, period TEXT NOT NULL,
        period_type TEXT NOT NULL, fiscal_year INTEGER NOT NULL, fiscal_quarter INTEGER,
        statement_scope TEXT NOT NULL, currency TEXT NOT NULL, unit INTEGER NOT NULL,
        income_basis TEXT, cash_flow_basis TEXT, coverage REAL NOT NULL, proxy_fields TEXT, {pnum},
        source_id TEXT NOT NULL, source_revision TEXT NOT NULL, available_date TEXT,
        ingested_at_ns INTEGER NOT NULL, quality TEXT NOT NULL,
        flow_receipt TEXT, flow_receipt_sha256 TEXT,
        cash_flow_derivation TEXT, cash_flow_derivation_sha256 TEXT,
        PRIMARY KEY (market, instrument_id, period, source_revision));
    CREATE TABLE IF NOT EXISTS dart_multi_rows ({multi});
    CREATE INDEX IF NOT EXISTS dart_multi_slot ON dart_multi_rows (bsns_year, reprt_code);
    CREATE TABLE IF NOT EXISTS dart_multi_slots (
        bsns_year TEXT NOT NULL, reprt_code TEXT NOT NULL, fetched_at_ns INTEGER NOT NULL,
        companies INTEGER NOT NULL, rows INTEGER NOT NULL, calls INTEGER NOT NULL,
        PRIMARY KEY (bsns_year, reprt_code));
    CREATE TABLE IF NOT EXISTS sec_status (
        symbol TEXT PRIMARY KEY, cik INTEGER, fetched_at_ns INTEGER NOT NULL, status TEXT NOT NULL,
        reason TEXT, periods INTEGER NOT NULL, equity REAL, equity_as_of TEXT, shares REAL,
        shares_basis TEXT, shares_as_of TEXT, annual_depth INTEGER);
    CREATE TABLE IF NOT EXISTS krx_daily (
        bas_dd TEXT NOT NULL, isu_cd TEXT NOT NULL, name TEXT, board TEXT, market_cap REAL,
        listed_shares REAL, close REAL, fetched_at_ns INTEGER NOT NULL,
        PRIMARY KEY (bas_dd, isu_cd));
    CREATE TABLE IF NOT EXISTS run_counts (
        run_id TEXT NOT NULL, market TEXT NOT NULL, key TEXT NOT NULL, value INTEGER NOT NULL,
        PRIMARY KEY (run_id, key));
    """


def open_staging(path: Path) -> sqlite3.Connection:
    """스테이징 DB(없으면 만든다). WAL — Rust 적재기가 읽는 동안 쓰기가 막히지 않는다."""
    path.parent.mkdir(parents=True, exist_ok=True)
    conn = sqlite3.connect(str(path))
    conn.execute("PRAGMA journal_mode=WAL")
    conn.executescript(_ddl())
    # Additive migration: existing numbers, identities and historical rows are untouched.
    existing = {row[1] for row in conn.execute("PRAGMA table_info(period_rows)")}
    with conn:
        for name in ("flow_receipt", "flow_receipt_sha256", "cash_flow_derivation", "cash_flow_derivation_sha256"):
            if name not in existing:
                conn.execute(f"ALTER TABLE period_rows ADD COLUMN {name} TEXT")
        reference_columns = {row[1] for row in conn.execute("PRAGMA table_info(reference_rows)")}
        for name in REFERENCE_VALUATION_FIELDS:
            if name not in reference_columns:
                conn.execute(f"ALTER TABLE reference_rows ADD COLUMN {name} TEXT")
        if REFERENCE_FISCAL_MONTH not in reference_columns:
            conn.execute(f"ALTER TABLE reference_rows ADD COLUMN {REFERENCE_FISCAL_MONTH} INTEGER")
        # 연간 깊이(`analysis_universe.ANNUAL_YEARS`)로 받은 SEC 정규화 — 없으면(NULL) 그 전 깊이(3개년)로 받은 행.
        if "annual_depth" not in {row[1] for row in conn.execute("PRAGMA table_info(sec_status)")}:
            conn.execute("ALTER TABLE sec_status ADD COLUMN annual_depth INTEGER")
    return conn


def _insert(conn: sqlite3.Connection, table: str, columns: Sequence[str], rows: Iterable[Mapping[str, Any]]) -> int:
    marks = ", ".join("?" for _ in columns)
    cursor = conn.executemany(
        f"INSERT OR REPLACE INTO {table} ({', '.join(columns)}) VALUES ({marks})",
        ([row.get(c) for c in columns] for row in rows),
    )
    return cursor.rowcount


def replace_reference_rows(conn: sqlite3.Connection, market: str, rows: Sequence[Mapping[str, Any]]) -> int:
    """이 시장의 참조 행을 이번 실행이 만든 것으로 통째 교체(재고에서 매번 다시 만든다)."""
    with conn:
        conn.execute("DELETE FROM reference_rows WHERE market = ?", (market,))
        return _insert(conn, "reference_rows", _REFERENCE_COLUMNS, rows)


def replace_period_rows(
    conn: sqlite3.Connection,
    market: str,
    rows: Sequence[Mapping[str, Any]],
    *,
    instruments: Iterable[str] | None = None,
) -> int:
    """기간 행 교체 — ``instruments`` 가 None 이면 시장 전체, 아니면 그 종목들만(US 는 다시 받은 종목만)."""
    with conn:
        if instruments is None:
            conn.execute("DELETE FROM period_rows WHERE market = ?", (market,))
        else:
            conn.executemany(
                "DELETE FROM period_rows WHERE market = ? AND instrument_id = ?",
                ((market, symbol) for symbol in instruments),
            )
        return _insert(conn, "period_rows", _PERIOD_COLUMNS, rows)


def store_multi_slot(
    conn: sqlite3.Connection,
    business_year: int,
    report_code: str,
    rows: Sequence[Mapping[str, Any]],
    *,
    companies: int,
    calls: int,
    fetched_at_ns: int,
) -> None:
    """한 (사업연도, 보고서) 다중회사 주요계정 응답 원문 행을 교체 저장한다(값은 원문 문자열 그대로)."""
    year = str(business_year)
    with conn:
        conn.execute("DELETE FROM dart_multi_rows WHERE bsns_year = ? AND reprt_code = ?", (year, report_code))
        # 정규화가 읽는 것만 남긴다: 표준 계정으로 옮겨지는 행 · 연결이 있는 회사는 연결만(별도 행은
        # multi_account_reports 가 쓰지 않는다) · 기간 이름 열(``*_nm`` — 정규화 미사용)은 비운다. 2026-09-27
        # 실측: 전부 남기면 KR 11 슬롯 145MB.
        with_cfs = {str(r.get("stock_code")) for r in rows if r.get("fs_div") == "CFS"}
        unused = {"sj_nm", "thstrm_nm", "frmtrm_nm", "bfefrmtrm_nm"}
        kept = [
            {c: (None if c in unused or row.get(c) is None else str(row.get(c))) for c in _MULTI_COLUMNS}
            for row in rows
            if str(row.get("account_nm") or "").strip() in MULTI_ACCOUNT_IDS
            and (row.get("fs_div") == "CFS" or str(row.get("stock_code")) not in with_cfs)
        ]
        _insert(conn, "dart_multi_rows", _MULTI_COLUMNS, kept)
        conn.execute(
            "INSERT OR REPLACE INTO dart_multi_slots VALUES (?, ?, ?, ?, ?, ?)",
            (year, report_code, int(fetched_at_ns), int(companies), len(kept), int(calls)),
        )


def load_multi_slot(
    conn: sqlite3.Connection, business_year: int, report_code: str
) -> tuple[list[dict[str, Any]], int] | None:
    """저장된 슬롯의 행과 받은 시각(없으면 None)."""
    year = str(business_year)
    slot = conn.execute(
        "SELECT fetched_at_ns FROM dart_multi_slots WHERE bsns_year = ? AND reprt_code = ?",
        (year, report_code),
    ).fetchone()
    if slot is None:
        return None
    cursor = conn.execute(
        f"SELECT {', '.join(_MULTI_COLUMNS)} FROM dart_multi_rows WHERE bsns_year = ? AND reprt_code = ?",
        (year, report_code),
    )
    return [dict(zip(_MULTI_COLUMNS, row, strict=True)) for row in cursor], int(slot[0])


def record_counts(conn: sqlite3.Connection, run_id: str, market: str, counts: Mapping[str, int]) -> None:
    with conn:
        conn.executemany(
            "INSERT OR REPLACE INTO run_counts VALUES (?, ?, ?, ?)",
            ((run_id, market, key, int(value)) for key, value in counts.items()),
        )


__all__ = [
    "MULTI_ACCOUNT_IDS",
    "PERIODS_DATASET",
    "PERIOD_NUMBER_FIELDS",
    "REFERENCE_DATASET",
    "REFERENCE_NUMBER_FIELDS",
    "REFERENCE_TEXT_FIELDS",
    "SRC_DART_CORP",
    "SRC_DART_FULL",
    "SRC_DART_MULTI",
    "SRC_KIS_SECTOR",
    "SRC_KIS_VALUE",
    "SRC_KRX_DAILY",
    "SRC_SEC_BOOK",
    "SRC_SEC_CIK",
    "SRC_SEC_COMPACT",
    "SRC_SEC_FACTS",
    "SRC_US_KIS_MASTER",
    "SRC_US_MASTER",
    "SRC_US_SCREENER",
    "MultiAccountSlot",
    "UniverseInputError",
    "cached_full_report",
    "dart_available_date",
    "kr_periods",
    "load_multi_slot",
    "multi_account_reports",
    "open_staging",
    "period_from_row",
    "period_row",
    "record_counts",
    "reference_row",
    "replace_period_rows",
    "replace_reference_rows",
    "sec_available_date",
    "sec_period_rows",
    "store_multi_slot",
]
