from __future__ import annotations

import pytest

from stockbot.markets.kr.sources.dart_client import DartApiError
from stockbot.markets.kr.sources.dart_company_fundamentals import (
    load_company_profile_cached,
    load_full_financial_report_cached,
    normalize_dart_annual_report,
    normalize_dart_annual_report_pair,
    normalize_dart_quarterly_report,
    parse_company_profile,
    parse_full_financial_statements,
    resolve_quarterly_cash_flow_basis,
)
from stockbot.shared.contracts.company_analysis import StatementScope


def test_parse_company_profile_preserves_official_identity_fields() -> None:
    profile = parse_company_profile({
        "status": "000",
        "message": "정상",
        "corp_name": "삼성전자주식회사",
        "corp_name_eng": "SAMSUNG ELECTRONICS CO.,LTD.",
        "stock_name": "삼성전자",
        "stock_code": "005930",
        "ceo_nm": "대표자",
        "corp_cls": "Y",
        "jurir_no": "1301110006246",
        "bizr_no": "1248100998",
        "adres": "경기도 수원시",
        "hm_url": "www.samsung.com",
        "ir_url": "",
        "phn_no": "031-200-1114",
        "fax_no": "031-200-7538",
        "induty_code": "264",
        "est_dt": "19690113",
        "acc_mt": "12",
    })

    assert profile is not None
    assert profile.stock_code == "005930"
    assert profile.corp_name == "삼성전자주식회사"
    assert profile.corp_class == "Y"
    assert profile.industry_code == "264"
    assert profile.fiscal_month == 12


def test_company_profile_no_data_is_distinct_from_api_error() -> None:
    assert parse_company_profile({"status": "013", "message": "조회된 데이타가 없습니다."}) is None

    with pytest.raises(DartApiError):
        parse_company_profile({"status": "020", "message": "요청 제한 초과"})


def test_parse_full_financials_preserves_report_and_account_provenance() -> None:
    report = parse_full_financial_statements(
        {
            "status": "000",
            "message": "정상",
            "list": [
                {
                    "rcept_no": "20260331000123",
                    "reprt_code": "11011",
                    "bsns_year": "2025",
                    "corp_code": "00126380",
                    "sj_div": "IS",
                    "sj_nm": "손익계산서",
                    "account_id": "ifrs-full_Revenue",
                    "account_nm": "수익(매출액)",
                    "account_detail": "-",
                    "thstrm_nm": "제 57 기",
                    "thstrm_amount": "300,000,000",
                    "thstrm_add_amount": "",
                    "frmtrm_nm": "제 56 기",
                    "frmtrm_amount": "280,000,000",
                    "frmtrm_q_nm": "",
                    "frmtrm_q_amount": "",
                    "frmtrm_add_amount": "",
                    "bfefrmtrm_nm": "제 55 기",
                    "bfefrmtrm_amount": "260,000,000",
                    "ord": "1",
                    "currency": "KRW",
                },
                {
                    "rcept_no": "20260331000123",
                    "reprt_code": "11011",
                    "bsns_year": "2025",
                    "corp_code": "00126380",
                    "sj_div": "CF",
                    "sj_nm": "현금흐름표",
                    "account_id": "ifrs-full_CashFlowsFromUsedInOperatingActivities",
                    "account_nm": "영업활동현금흐름",
                    "account_detail": "-",
                    "thstrm_nm": "제 57 기",
                    "thstrm_amount": "(45,000,000)",
                    "thstrm_add_amount": "",
                    "frmtrm_nm": "제 56 기",
                    "frmtrm_amount": "40,000,000",
                    "frmtrm_q_nm": "",
                    "frmtrm_q_amount": "",
                    "frmtrm_add_amount": "",
                    "bfefrmtrm_nm": "제 55 기",
                    "bfefrmtrm_amount": "35,000,000",
                    "ord": "2",
                    "currency": "KRW",
                },
            ],
        },
        requested_fs_div="CFS",
    )

    assert report is not None
    assert report.receipt_no == "20260331000123"
    assert report.report_code == "11011"
    assert report.business_year == 2025
    assert report.statement_scope is StatementScope.CONSOLIDATED
    assert report.currency == "KRW"
    assert report.accounts[0].current_amount == 300_000_000.0
    assert report.accounts[1].current_amount == -45_000_000.0
    assert report.accounts[1].statement_division == "CF"


def test_full_financials_rejects_mixed_report_identity_and_malformed_success() -> None:
    row = {
        "rcept_no": "A", "reprt_code": "11011", "bsns_year": "2025",
        "corp_code": "00126380", "sj_div": "BS", "sj_nm": "재무상태표",
        "account_id": "ifrs-full_Assets", "account_nm": "자산총계",
        "thstrm_amount": "100", "ord": "1", "currency": "KRW",
    }
    mixed = dict(row, corp_code="00999999")

    with pytest.raises(DartApiError):
        parse_full_financial_statements(
            {"status": "000", "message": "정상", "list": [row, mixed]},
            requested_fs_div="CFS",
        )

    with pytest.raises(DartApiError):
        parse_full_financial_statements(
            {"status": "000", "message": "정상"}, requested_fs_div="CFS"
        )


def test_company_profile_cache_is_daily_and_keyed_by_corp_code(tmp_path) -> None:
    calls = []

    def get_json(url, params):
        calls.append((url, params))
        return {
            "status": "000", "message": "정상", "corp_name": "삼성전자주식회사",
            "stock_name": "삼성전자", "stock_code": "005930", "corp_cls": "Y",
            "induty_code": "264", "est_dt": "19690113", "acc_mt": "12",
        }

    first = load_company_profile_cached(
        get_json, "secret", "00126380", tmp_path / "company.json", "20260730"
    )
    second = load_company_profile_cached(
        get_json, "secret", "00126380", tmp_path / "company.json", "20260730"
    )

    assert first == second
    assert len(calls) == 1
    assert calls[0][1]["corp_code"] == "00126380"


def test_financial_report_cache_is_keyed_by_report_request(tmp_path) -> None:
    calls = []
    payload = {
        "status": "000",
        "message": "정상",
        "list": [{
            "rcept_no": "20260331000123", "reprt_code": "11011", "bsns_year": "2025",
            "corp_code": "00126380", "sj_div": "BS", "sj_nm": "재무상태표",
            "account_id": "ifrs-full_Assets", "account_nm": "자산총계",
            "thstrm_amount": "100", "ord": "1", "currency": "KRW",
        }],
    }

    def get_json(url, params):
        calls.append((url, params))
        return payload

    first = load_full_financial_report_cached(
        get_json, "secret", "00126380", 2025, "11011", "CFS",
        tmp_path / "financial.json",
    )
    second = load_full_financial_report_cached(
        get_json, "secret", "00126380", 2025, "11011", "CFS",
        tmp_path / "financial.json",
    )

    assert first == second
    assert len(calls) == 1
    assert calls[0][1]["fs_div"] == "CFS"


def test_no_data_quarter_is_not_permanently_cached(tmp_path) -> None:
    """당해연도 분기가 아직 미제출(013)이면 캐시하지 않고, 이후 제출되면 재fetch 로 최신을 읽는다."""
    filed = {
        "status": "000", "message": "정상", "list": [{
            "rcept_no": "20251114000456", "reprt_code": "11014", "bsns_year": "2025",
            "corp_code": "00126380", "sj_div": "IS", "sj_nm": "손익계산서",
            "account_id": "ifrs-full_Revenue", "account_nm": "매출액",
            "thstrm_amount": "9000", "ord": "1", "currency": "KRW",
        }],
    }
    responses = [{"status": "013", "message": "no data"}, filed]

    def get_json(url, params):
        return responses.pop(0)

    cache = tmp_path / "q3.json"
    first = load_full_financial_report_cached(
        get_json, "secret", "00126380", 2025, "11014", "CFS", cache,
    )
    assert first is None  # 미제출 — 그리고 캐시에 남지 않아야 한다
    assert not cache.exists()
    second = load_full_financial_report_cached(
        get_json, "secret", "00126380", 2025, "11014", "CFS", cache,
    )
    assert second is not None and second.report_code == "11014"  # 제출 후 재fetch 로 최신 획득


def test_normalize_dart_annual_report_maps_three_statements_without_text_matching() -> None:
    def row(account_id, name, current, prior, sj_div):
        return {
            "rcept_no": "20260331000123", "reprt_code": "11011", "bsns_year": "2025",
            "corp_code": "00126380", "sj_div": sj_div, "sj_nm": sj_div,
            "account_id": account_id, "account_nm": name, "account_detail": "-",
            "thstrm_amount": str(current), "frmtrm_amount": str(prior),
            "ord": "1", "currency": "KRW",
        }

    payload = {"status": "000", "message": "정상", "list": [
        row("ifrs-full_Revenue", "매출액", 5000, 4000, "IS"),
        row("dart_OperatingIncomeLoss", "영업이익", 600, 450, "IS"),
        row("ifrs-full_ProfitLoss", "당기순이익", 500, 400, "IS"),
        row("ifrs-full_Assets", "자산총계", 10000, 9000, "BS"),
        row("ifrs-full_Liabilities", "부채총계", 4000, 3800, "BS"),
        row("ifrs-full_Equity", "자본총계", 6000, 5200, "BS"),
        row("ifrs-full_IssuedCapital", "자본금", 900, 900, "BS"),
        row("ifrs-full_CurrentAssets", "유동자산", 3000, 2800, "BS"),
        row("ifrs-full_CurrentLiabilities", "유동부채", 1500, 1400, "BS"),
        row("ifrs-full_GrossProfit", "매출총이익", 2000, 1600, "IS"),
        row("ifrs-full_CashFlowsFromUsedInOperatingActivities", "영업현금흐름", 800, 700, "CF"),
        row("ifrs-full_PurchaseOfPropertyPlantAndEquipment", "유형자산 취득", 200, 180, "CF"),
        row("ifrs-full_PurchaseOfIntangibleAssets", "무형자산 취득", 50, 40, "CF"),
        row("ifrs-full_BasicEarningsLossPerShare", "기본주당이익", 5500, 4400, "IS"),
    ]}
    report = parse_full_financial_statements(payload, requested_fs_div="CFS")
    assert report is not None

    period = normalize_dart_annual_report(report, unit=1)

    assert period.period == "2025FY"
    assert period.revenue == 5000.0
    assert period.operating_profit == 600.0
    assert period.net_income == 500.0
    assert period.total_assets == 10000.0
    assert period.total_liabilities == 4000.0
    assert period.total_equity == 6000.0
    assert period.capital_stock == 900.0
    assert period.operating_cash_flow == 800.0
    assert period.free_cash_flow == 550.0
    assert period.debt_ratio_pct == pytest.approx(66.6666667)
    assert period.current_ratio_pct == 200.0
    assert period.gross_margin_pct == 40.0
    assert period.roa_pct == pytest.approx(500 / 9500 * 100)
    assert period.revenue_yoy_pct == 25.0
    assert period.coverage == 1.0
    assert period.proxy_fields == ()


def test_normalize_dart_annual_report_pair_uses_one_filing_bundle() -> None:
    def row(account_id, current, prior, before_prior, sj_div):
        return {
            "rcept_no": "20260331000123", "reprt_code": "11011", "bsns_year": "2025",
            "corp_code": "00126380", "sj_div": sj_div, "sj_nm": sj_div,
            "account_id": account_id, "account_nm": account_id, "account_detail": "-",
            "thstrm_amount": str(current), "frmtrm_amount": str(prior),
            "bfefrmtrm_amount": str(before_prior), "ord": "1", "currency": "KRW",
        }

    report = parse_full_financial_statements({"status": "000", "list": [
        row("ifrs-full_Revenue", 5000, 4000, 3000, "IS"),
        row("dart_OperatingIncomeLoss", 600, 450, 300, "IS"),
        row("ifrs-full_ProfitLoss", 500, 400, 300, "IS"),
        row("ifrs-full_Assets", 10000, 9000, 8000, "BS"),
        row("ifrs-full_Liabilities", 4000, 3800, 3500, "BS"),
        row("ifrs-full_Equity", 6000, 5200, 4500, "BS"),
        row("ifrs-full_IssuedCapital", 900, 900, 850, "BS"),
        row("ifrs-full_CurrentAssets", 3000, 2800, 2500, "BS"),
        row("ifrs-full_CurrentLiabilities", 1500, 1400, 1300, "BS"),
        row("ifrs-full_GrossProfit", 2000, 1600, 1200, "IS"),
        row("ifrs-full_CashFlowsFromUsedInOperatingActivities", 800, 700, 600, "CF"),
        row("ifrs-full_PurchaseOfPropertyPlantAndEquipment", 200, 180, 160, "CF"),
        row("ifrs-full_PurchaseOfIntangibleAssets", 50, 40, 30, "CF"),
        row("ifrs-full_BasicEarningsLossPerShare", 5500, 4400, 3300, "IS"),
    ]}, requested_fs_div="CFS")

    assert report is not None
    current, prior = normalize_dart_annual_report_pair(report, unit=1)

    assert (current.fiscal_year, prior.fiscal_year) == (2025, 2024)
    assert current.operating_cash_flow == 800.0
    assert prior.operating_cash_flow == 700.0
    assert prior.roa_pct == pytest.approx(400 / 8500 * 100)
    assert prior.current_ratio_pct == 200.0
    assert current.statement_scope is prior.statement_scope is StatementScope.CONSOLIDATED
    assert current.currency == prior.currency == "KRW"
    assert current.unit == prior.unit == 1
    assert current.source_revision != prior.source_revision
    assert "20260331000123" in current.source_revision


def test_dart_normalizer_does_not_invent_free_cash_flow_when_capex_is_missing() -> None:
    def row(account_id, current, prior, sj_div):
        return {
            "rcept_no": "20260331000123", "reprt_code": "11011", "bsns_year": "2025",
            "corp_code": "00126380", "sj_div": sj_div, "sj_nm": sj_div,
            "account_id": account_id, "account_nm": account_id, "account_detail": "-",
            "thstrm_amount": str(current), "frmtrm_amount": str(prior),
            "ord": "1", "currency": "KRW",
        }

    report = parse_full_financial_statements({"status": "000", "list": [
        row("ifrs-full_CashFlowsFromUsedInOperatingActivities", 800, 700, "CF"),
        row("ifrs-full_PurchaseOfPropertyPlantAndEquipment", 200, 180, "CF"),
    ]}, requested_fs_div="CFS")

    assert report is not None
    assert normalize_dart_annual_report(report, unit=1).free_cash_flow is None


def _quarterly_report(reprt_code: str, *, cumulative_cfo: float = 5400):
    """실측 컬럼 배치를 그대로 흉내낸 분기보고서(2026-08-04 캐시 48건 전수 대조).

    손익(IS): ``thstrm_amount`` = 당분기 **3개월** · ``frmtrm_amount`` = **null**(DART 가 안 준다)
    · 전년 동기 3개월 = ``frmtrm_q_amount``. 현금흐름(CF): ``thstrm_amount`` = **연초 누적**.
    """

    def row(account_id, current, prior_quarter, sj_div, *, prior=None):
        return {
            "rcept_no": "20251114000456", "reprt_code": reprt_code, "bsns_year": "2025",
            "corp_code": "00126380", "sj_div": sj_div, "sj_nm": sj_div,
            "account_id": account_id, "account_nm": account_id, "account_detail": "-",
            "thstrm_amount": str(current),
            "frmtrm_amount": None if prior is None else str(prior),
            "frmtrm_q_amount": None if prior_quarter is None else str(prior_quarter),
            "ord": "1", "currency": "KRW",
        }

    return parse_full_financial_statements({"status": "000", "list": [
        row("ifrs-full_Revenue", 9000, 7500, "IS"),
        row("dart_OperatingIncomeLoss", 1200, 900, "IS"),
        row("ifrs-full_ProfitLoss", 1000, 800, "IS"),
        # 재무상태표는 잔액이라 전기말(frmtrm_amount)이 그대로 온다.
        row("ifrs-full_Assets", 10000, None, "BS", prior=9000),
        row("ifrs-full_Equity", 6000, None, "BS", prior=5200),
        row("ifrs-full_BasicEarningsLossPerShare", 3000, 2400, "IS"),
        row(
            "ifrs-full_CashFlowsFromUsedInOperatingActivities",
            cumulative_cfo, 4800, "CF",
        ),
    ]}, requested_fs_div="CFS")


@pytest.mark.parametrize(
    ("reprt_code", "quarter", "span"),
    [("11013", 1, "1Q"), ("11012", 2, "반기"), ("11014", 3, "3Q")],
)
def test_normalize_dart_quarterly_report_labels_period_basis(reprt_code, quarter, span) -> None:
    report = _quarterly_report(reprt_code)
    assert report is not None
    period = normalize_dart_quarterly_report(report, unit=1)
    assert period.period_type == "QUARTERLY"
    assert period.fiscal_quarter == quarter
    assert period.fiscal_year == 2025
    assert period.period == f"2025 {span}"
    assert period.revenue == 9000.0  # DART 손익 thstrm = 당분기 3개월
    # SC-4: 분기 YoY 는 전년 **동기 3개월**(frmtrm_q_amount) 과 비교한다. 이 배선 전에는
    # frmtrm_amount 가 null 이라 분기 YoY 가 전부 None 이었다.
    assert period.revenue_yoy_pct == pytest.approx((9000 - 7500) / 7500 * 100)
    assert period.eps == 3000.0
    # 한 period 안에서 손익과 현금흐름의 기간이 다르다는 사실이 값과 함께 나간다.
    assert period.income_basis == "QUARTER_3M"
    assert period.cash_flow_basis == "YTD_CUMULATIVE"
    assert period.operating_cash_flow == 5400.0
    # basis 가 어긋난 동안에는 이자보상배율을 만들지 않는다(3개월 이익 ÷ 누적 이자 금지).
    assert period.interest_coverage is None


def test_resolve_quarterly_cash_flow_basis_differences_sibling_cumulatives() -> None:
    half = normalize_dart_quarterly_report(
        _quarterly_report("11012", cumulative_cfo=3600), unit=1
    )
    third = normalize_dart_quarterly_report(
        _quarterly_report("11014", cumulative_cfo=5400), unit=1
    )
    first = normalize_dart_quarterly_report(
        _quarterly_report("11013", cumulative_cfo=1500), unit=1
    )
    resolved = {
        period.fiscal_quarter: period
        for period in resolve_quarterly_cash_flow_basis((third, half, first))
    }
    # 1분기는 누적 = 3개월(항등) — 값은 그대로이고 라벨만 정확해진다.
    assert resolved[1].operating_cash_flow == 1500.0
    assert resolved[1].cash_flow_basis == "QUARTER_3M"
    # 2·3분기는 직전 분기 누적을 뺀 3개월 값으로 정정된다.
    assert resolved[2].operating_cash_flow == pytest.approx(3600 - 1500)
    assert resolved[3].operating_cash_flow == pytest.approx(5400 - 3600)
    assert resolved[3].cash_flow_basis == "QUARTER_3M"


def test_resolve_quarterly_cash_flow_basis_keeps_cumulative_without_sibling() -> None:
    third = normalize_dart_quarterly_report(
        _quarterly_report("11014", cumulative_cfo=5400), unit=1
    )
    (kept,) = resolve_quarterly_cash_flow_basis((third,))
    # 형제 분기가 없으면 **3개월인 척 라벨만 바꾸지 않는다** — 누적인 채로 정직하게 남는다.
    assert kept.operating_cash_flow == 5400.0
    assert kept.cash_flow_basis == "YTD_CUMULATIVE"


@pytest.mark.parametrize("mismatch", ["scope", "currency", "unit", "unknown_scope"])
def test_quarterly_cash_flow_never_subtracts_incompatible_statement_inputs(mismatch):
    from dataclasses import replace

    from stockbot.shared.contracts.company_analysis import StatementScope

    half = normalize_dart_quarterly_report(_quarterly_report("11012", cumulative_cfo=3600), unit=1)
    first = normalize_dart_quarterly_report(_quarterly_report("11013", cumulative_cfo=1500), unit=1)
    changes = {"scope": {"statement_scope": StatementScope.SEPARATE},
        "currency": {"currency": "USD"}, "unit": {"unit": 1000},
        "unknown_scope": {"statement_scope": StatementScope.UNKNOWN}}
    first = replace(first, **changes[mismatch])
    if mismatch == "unknown_scope":
        half = replace(half, statement_scope=StatementScope.UNKNOWN)
    result, _ = resolve_quarterly_cash_flow_basis((half, first))
    assert result.operating_cash_flow == 3600
    assert result.cash_flow_basis == "YTD_CUMULATIVE" and result.cash_flow_derivation is None


def test_quarterly_cash_flow_preserves_original_inputs_and_rejects_receipt_tampering():
    from stockbot.shared.contracts.company_analysis import (
        CompanyAnalysisContractError,
        FinancialPeriod,
    )

    half = normalize_dart_quarterly_report(_quarterly_report("11012", cumulative_cfo=3600), unit=1)
    first = normalize_dart_quarterly_report(_quarterly_report("11013", cumulative_cfo=1500), unit=1)
    before = half.to_dict()
    result, _ = resolve_quarterly_cash_flow_basis((half, first))
    assert half.to_dict() == before and result.source_revision != half.source_revision
    assert result.cash_flow_derivation.inputs[0].operating_cash_flow == 3600
    assert result.cash_flow_derivation.inputs[1].operating_cash_flow == 1500
    assert FinancialPeriod.from_dict(result.to_dict()) == result
    changed = result.to_dict()
    changed["cash_flow_derivation"]["inputs"][1]["operating_cash_flow"] = 1400
    with pytest.raises(CompanyAnalysisContractError, match=r"does not match|amounts do not match"):
        FinancialPeriod.from_dict(changed)


def test_duplicate_predecessor_does_not_pick_a_statement_by_input_order():
    half = normalize_dart_quarterly_report(_quarterly_report("11012", cumulative_cfo=3600), unit=1)
    first = normalize_dart_quarterly_report(_quarterly_report("11013", cumulative_cfo=1500), unit=1)
    result, *_ = resolve_quarterly_cash_flow_basis((half, first, first))
    assert result.operating_cash_flow == 3600 and result.cash_flow_basis == "YTD_CUMULATIVE"


def test_cash_derivation_revision_also_pins_the_original_non_cash_financial_facts():
    from dataclasses import replace

    half = normalize_dart_quarterly_report(_quarterly_report("11012", cumulative_cfo=3600), unit=1)
    first = normalize_dart_quarterly_report(_quarterly_report("11013", cumulative_cfo=1500), unit=1)
    old, _ = resolve_quarterly_cash_flow_basis((half, first))
    new, _ = resolve_quarterly_cash_flow_basis((replace(half, revenue=9100), first))
    assert old.operating_cash_flow == new.operating_cash_flow == 2100
    assert old.source_revision != new.source_revision
    assert old.cash_flow_derivation.inputs[0].original_period_sha256 != new.cash_flow_derivation.inputs[0].original_period_sha256


def test_interest_coverage_does_not_mix_cumulative_income_and_quarterly_interest():
    from dataclasses import replace

    first = normalize_dart_quarterly_report(_quarterly_report("11013", cumulative_cfo=1500), unit=1)
    first = replace(first, income_basis="YTD_CUMULATIVE")
    result, = resolve_quarterly_cash_flow_basis((first,))
    assert result.cash_flow_basis == "QUARTER_3M" and result.interest_coverage is None


def test_missing_predecessor_cash_amount_reduces_coverage_instead_of_becoming_zero():
    from dataclasses import replace

    from stockbot.shared.contracts.company_analysis import FINANCIAL_METRIC_FIELDS

    half = normalize_dart_quarterly_report(_quarterly_report("11012", cumulative_cfo=3600), unit=1)
    first = normalize_dart_quarterly_report(_quarterly_report("11013", cumulative_cfo=1500), unit=1)
    first = replace(first, operating_cash_flow=None)
    result, _ = resolve_quarterly_cash_flow_basis((half, first))
    assert result.operating_cash_flow is None and result.coverage < half.coverage
    assert result.coverage == sum(getattr(result, name) is not None
                                  for name in FINANCIAL_METRIC_FIELDS) / len(FINANCIAL_METRIC_FIELDS)


def test_normalize_dart_quarterly_report_rejects_annual_code() -> None:
    annual = _quarterly_report("11011")  # 연간 코드로 파싱은 되지만 분기 정규화는 거부
    assert annual is not None
    with pytest.raises(ValueError, match="quarterly"):
        normalize_dart_quarterly_report(annual, unit=1)


# ── 같은 이름 계정 행이 여럿(2026-09-27 이후 매일 29개 보고서 정규화 실패) ─────────────────────────────
# 행 = OpenDART fnlttSinglAcntAll 원형(구역 머리 행 · ord · 표준코드). 값과 순서는 분석 유니버스 캐시의 실제
# 보고서에서 옮겼다(00958664 2023 사업보고서 사채 · 00144164 2025 이자의 지급 · 01080252 2025 3분기 장기차입금 ·
# 00258801 2023 현금및현금성자산 — 금융업 구획이 자산 구역보다 먼저 나오는 연결 BS).

_NO_CODE = "-표준계정코드 미사용-"


def _row(sj_div, order, account_id, name, current):
    return {
        "rcept_no": "20240320000784", "reprt_code": "11011", "bsns_year": "2023",
        "corp_code": "00958664", "sj_div": sj_div, "sj_nm": sj_div, "account_id": account_id,
        "account_nm": name, "account_detail": "-", "thstrm_amount": str(current),
        "frmtrm_amount": "", "ord": str(order), "currency": "KRW",
    }


def _core_rows():
    return [
        _row("IS", 1, "ifrs-full_Revenue", "매출액", 5000),
        _row("IS", 2, "dart_OperatingIncomeLoss", "영업이익", 600),
        _row("IS", 3, "ifrs-full_ProfitLoss", "당기순이익", 500),
        _row("BS", 1, "ifrs-full_Assets", "자산총계", 10000),
        _row("BS", 90, "ifrs-full_Equity", "자본총계", 6000),
    ]


def _annual(rows):
    report = parse_full_financial_statements(
        {"status": "000", "message": "정상", "list": [*_core_rows(), *rows]}, requested_fs_div="CFS"
    )
    assert report is not None
    return normalize_dart_annual_report(report, unit=1)


def test_bonds_named_twice_take_the_noncurrent_line_not_the_current_portion() -> None:
    period = _annual([
        _row("BS", 30, "ifrs-full_EquityAndLiabilities", "자본과부채총계", 184968396469),
        _row("BS", 32, "ifrs-full_CurrentLiabilities", "유동부채", 76041646431),
        _row("BS", 33, "dart_CurrentPortionOfBonds", "사채", 600000000),
        _row("BS", 34, "dart_CurrentPortionOfConvertibleBonds", "전환사채", 0),
        _row("BS", 41, "ifrs-full_Liabilities", "부채총계", 113579121984),
        _row("BS", 42, "ifrs-full_NoncurrentLiabilities", "비유동부채", 37537475553),
        _row("BS", 43, "dart_BondsIssuedNominalValue", "사채", 2000000000),
        _row("BS", 44, "dart_ConvertibleBonds", "전환사채", 10994309183),
    ])
    assert period.bonds_payable == 2000000000
    assert period.revenue == 5000  # the rest of the period is no longer lost with it


def test_interest_paid_named_twice_takes_the_financing_line_not_capitalised_interest() -> None:
    period = _annual([
        _row("CF", 8, "ifrs-full_CashFlowsFromUsedInFinancingActivities", "재무활동으로 인한 현금흐름", -81132542740),
        _row("CF", 16, "ifrs-full_DividendsPaidClassifiedAsFinancingActivities", "배당금의 지급", 72471052931),
        _row("CF", 17, "ifrs-full_InterestPaidClassifiedAsFinancingActivities", "이자의 지급", 137004457193),
        _row("CF", 20, "ifrs-full_CashFlowsFromUsedInInvestingActivities", "투자활동으로 인한 현금흐름", -547214328280),
        _row("CF", 33, "ifrs-full_InterestPaidClassifiedAsInvestingActivities", "이자의 지급", 5902562362),
        _row("CF", 41, "ifrs-full_CashFlowsFromUsedInOperatingActivities", "영업활동현금흐름", 900000000000),
    ])
    assert period.interest_paid == 137004457193
    assert period.interest_coverage == pytest.approx(600 / 137004457193)


def test_interest_paid_prefers_the_operating_line_over_the_financing_one() -> None:
    period = _annual([
        _row("CF", 1, "ifrs-full_CashFlowsFromUsedInOperatingActivities", "영업활동현금흐름", 900),
        _row("CF", 5, _NO_CODE, "이자의 지급", 30),
        _row("CF", 8, "ifrs-full_CashFlowsFromUsedInFinancingActivities", "재무활동현금흐름", -50),
        _row("CF", 12, "ifrs-full_InterestPaidClassifiedAsFinancingActivities", "이자의 지급", 12),
    ])
    assert period.interest_paid == 30


def test_a_line_tagged_with_another_concept_loses_to_the_untagged_one_in_the_same_section() -> None:
    period = _annual([
        _row("BS", 50, "ifrs-full_NoncurrentLiabilities", "비유동부채", 13398310364),
        _row("BS", 52, "dart_LongTermOtherPayablesGross", "장기차입금", 365789474),
        _row("BS", 53, "ifrs-full_NoncurrentLeaseLiabilities", "비유동 리스부채", 674523474),
        _row("BS", 54, _NO_CODE, "장기차입금", 9954514701),
    ])
    assert period.long_term_borrowings == 9954514701


def test_cash_in_a_financial_business_block_before_the_asset_sections_is_not_current_assets() -> None:
    period = _annual([
        _row("BS", 7, _NO_CODE, "금융업자산", 1146522378254),
        _row("BS", 8, _NO_CODE, "현금및현금성자산", 120412073981),
        _row("BS", 19, "ifrs-full_Assets", "자산총계", 10000),  # the total closes the block (same total as _core_rows)
        _row("BS", 20, "ifrs-full_CurrentAssets", "유동자산", 8943259940386),
        _row("BS", 24, _NO_CODE, "현금및현금성자산", 5268778560460),
    ])
    assert period.cash_and_equivalents == 5268778560460


def test_same_named_lines_it_cannot_separate_still_refuse_the_period() -> None:
    with pytest.raises(DartApiError, match="ambiguous account name: 사채"):
        _annual([
            _row("BS", 42, "ifrs-full_NoncurrentLiabilities", "비유동부채", 100),
            _row("BS", 43, _NO_CODE, "사채", 10),
            _row("BS", 44, _NO_CODE, "사채", 20),
        ])


def test_dart_normalizer_reads_capex_under_the_investing_activities_ids_dart_files() -> None:
    """DART files capex as ``…ClassifiedAsInvestingActivities`` (2026-10-14, 2025 annual sample:
    294 PP&E · 273 intangible, the bare ids 0) — read those first, or every KR FCF stays empty."""

    def row(account_id, current, prior, sj_div):
        return {
            "rcept_no": "20260331000123", "reprt_code": "11011", "bsns_year": "2025",
            "corp_code": "00126380", "sj_div": sj_div, "sj_nm": sj_div,
            "account_id": account_id, "account_nm": account_id, "account_detail": "-",
            "thstrm_amount": str(current), "frmtrm_amount": str(prior),
            "ord": "1", "currency": "KRW",
        }

    report = parse_full_financial_statements({"status": "000", "list": [
        row("ifrs-full_CashFlowsFromUsedInOperatingActivities", 800, 700, "CF"),
        row("ifrs-full_PurchaseOfPropertyPlantAndEquipmentClassifiedAsInvestingActivities",
            200, 180, "CF"),
        row("dart_PurchaseOfIntangibleAssetsOtherThanGoodwill", 50, 40, "CF"),
    ]}, requested_fs_div="CFS")

    assert report is not None
    assert normalize_dart_annual_report(report, unit=1).free_cash_flow == 550.0
